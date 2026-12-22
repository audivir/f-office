//! Shared user-private Unix domain socket helper for the desktop app's local IPC endpoints
//! (`instance.sock` for single-instance forwarding and `agent.sock` for local MCP/CLI bridges).
//!
//! Security invariants enforced identically for every desktop local socket:
//! - Lives inside a strictly `0700`, non-symlink, user-owned directory (`$XDG_RUNTIME_DIR/f-office`
//!   on Linux/Unix, `~/Library/Application Support/F-Office` on macOS, or `<temp>/f-office-uid-<uid>`
//!   when neither is set).
//! - Stale socket cleanup refuses symlinks, regular files, and sockets owned by any other user.
//! - Socket file permissions are tightened to `0600`, propagating chmod errors instead of ignoring.
//! - Every accepted peer connection is verified via kernel credentials (`SO_PEERCRED` on Linux,
//!   `getpeereid` on macOS/BSD) and dropped immediately if `peer_uid != expected_uid`.

use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{
    DirBuilderExt as _, FileTypeExt as _, MetadataExt as _, PermissionsExt as _,
};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};

use super::DesktopOs;
use crate::channel::Channel;

/// Computes the private user-owned directory holding `channel`'s local Unix sockets.
#[must_use]
pub fn socket_dir_for_channel(
    channel: Channel,
    os: DesktopOs,
    euid: u32,
    temp_dir: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    let meta = channel.meta();
    match os {
        DesktopOs::MacOs => {
            if let Some(home) = env("HOME").filter(|v| !v.is_empty()) {
                return PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join(meta.socket_dir_macos);
            }
        }
        DesktopOs::Unix => {
            if let Some(runtime) = env("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
                return PathBuf::from(runtime).join(meta.socket_dir_unix);
            }
        }
        DesktopOs::Windows => {}
    }
    temp_dir.join(format!("{}{euid}", meta.socket_dir_temp_prefix))
}

/// Computes the private user-owned directory holding [`Channel::CURRENT`]'s local Unix sockets.
#[must_use]
pub fn socket_dir_for(
    os: DesktopOs,
    euid: u32,
    temp_dir: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    socket_dir_for_channel(Channel::CURRENT, os, euid, temp_dir, env)
}

/// Returns the current process effective UID on Unix (`0` on non-Unix).
#[must_use]
pub fn current_euid() -> u32 {
    #[cfg(unix)]
    {
        nix::unistd::geteuid().as_raw()
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// Validates that `peer_uid` matches `expected_uid`.
pub fn check_peer_uid(peer_uid: u32, expected_uid: u32) -> io::Result<()> {
    if peer_uid == expected_uid {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("rejected local socket peer uid {peer_uid} (expected {expected_uid})"),
        ))
    }
}

/// Reads the kernel-verified peer UID of a connected Unix domain socket (`SO_PEERCRED` on Linux,
/// `getpeereid` on macOS/BSD).
#[cfg(unix)]
pub fn peer_uid_of(stream: &UnixStream) -> io::Result<u32> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        nix::sys::socket::getsockopt(stream, nix::sys::socket::sockopt::PeerCredentials)
            .map(|cred| cred.uid())
            .map_err(|err| io::Error::from_raw_os_error(err as i32))
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        nix::unistd::getpeereid(stream)
            .map(|(uid, _gid)| uid.as_raw())
            .map_err(|err| io::Error::from_raw_os_error(err as i32))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    {
        let _ = stream;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "peer credential lookup unsupported on this Unix platform",
        ))
    }
}

/// Verifies that the peer of `stream` matches `expected_uid`.
#[cfg(unix)]
pub fn verify_peer_uid_matches(stream: &UnixStream, expected_uid: u32) -> io::Result<u32> {
    let actual = peer_uid_of(stream)?;
    check_peer_uid(actual, expected_uid)?;
    Ok(actual)
}

/// Verifies that the peer of `stream` belongs to the current effective user.
#[cfg(unix)]
pub fn verify_peer_uid(stream: &UnixStream) -> io::Result<u32> {
    verify_peer_uid_matches(stream, current_euid())
}

/// Ensures `dir` exists as a real (non-symlink) directory owned by `expected_uid` with exact
/// `0o700` permissions. Refuses symlinks, non-directories, and foreign-owned directories.
#[cfg(unix)]
pub fn ensure_private_socket_dir(dir: &Path, expected_uid: u32) -> io::Result<()> {
    if dir.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket directory must not be empty",
        ));
    }

    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            verify_dir_metadata(dir, &meta, expected_uid)?;
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = dir.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            match fs::DirBuilder::new().mode(0o700).create(dir) {
                Ok(()) => {}
                Err(create_err) if create_err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(create_err) => return Err(create_err),
            }
            let meta = fs::symlink_metadata(dir)?;
            verify_dir_metadata(dir, &meta, expected_uid)?;
        }
        Err(err) => return Err(err),
    }

    let meta = fs::symlink_metadata(dir)?;
    if (meta.mode() & 0o777) != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    let final_meta = fs::symlink_metadata(dir)?;
    verify_dir_metadata(dir, &final_meta, expected_uid)?;
    if (final_meta.mode() & 0o777) != 0o700 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "socket directory {} does not have mode 0700 (got {:04o})",
                dir.display(),
                final_meta.mode() & 0o777
            ),
        ));
    }
    Ok(())
}

/// Verifies that an existing `socket_path` and its parent directory are safe to connect to for
/// `expected_uid`: non-symlink `0700` owner-verified directory and non-symlink owner-verified Unix
/// socket file.
#[cfg(unix)]
pub fn verify_socket_for_connect(socket_path: &Path, expected_uid: u32) -> io::Result<()> {
    let Some(parent) = socket_path.parent() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket path must have a parent directory",
        ));
    };
    let dir_meta = fs::symlink_metadata(parent)?;
    verify_dir_metadata(parent, &dir_meta, expected_uid)?;
    if (dir_meta.mode() & 0o777) != 0o700 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing non-0700 socket directory {} (mode {:04o})",
                parent.display(),
                dir_meta.mode() & 0o777
            ),
        ));
    }
    let sock_meta = fs::symlink_metadata(socket_path)?;
    verify_socket_metadata(socket_path, &sock_meta, expected_uid)
}

#[cfg(unix)]
fn verify_dir_metadata(dir: &Path, meta: &fs::Metadata, expected_uid: u32) -> io::Result<()> {
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing symlink socket directory {}", dir.display()),
        ));
    }
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("socket parent {} is not a directory", dir.display()),
        ));
    }
    if meta.uid() != expected_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing foreign-owned socket directory {} (uid {}, expected {expected_uid})",
                dir.display(),
                meta.uid()
            ),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn verify_socket_metadata(path: &Path, meta: &fs::Metadata, expected_uid: u32) -> io::Result<()> {
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing symlink at socket path {}", path.display()),
        ));
    }
    if !meta.file_type().is_socket() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing non-socket file at {}", path.display()),
        ));
    }
    if meta.uid() != expected_uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing foreign-owned socket at {} (uid {}, expected {expected_uid})",
                path.display(),
                meta.uid()
            ),
        ));
    }
    Ok(())
}

/// Removes `path` only if it is a real, non-symlink Unix domain socket owned by `expected_uid`.
#[cfg(unix)]
pub fn remove_owned_socket(path: &Path, expected_uid: u32) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            verify_socket_metadata(path, &meta, expected_uid)?;
            fs::remove_file(path)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Background user-private Unix domain socket server with kernel peer-UID filtering and owned
/// socket cleanup on drop.
#[cfg(unix)]
pub struct LocalSocketServer {
    socket_path: PathBuf,
    expected_uid: u32,
    stopped: Arc<AtomicBool>,
}

#[cfg(unix)]
impl LocalSocketServer {
    /// Binds `socket_path` for the current effective user and spawns a background accept thread
    /// invoking `on_client` only for connections whose kernel peer UID matches `current_euid()`.
    pub fn bind<F>(socket_path: PathBuf, thread_name: &str, on_client: F) -> io::Result<Self>
    where
        F: Fn(UnixStream, Arc<AtomicBool>) + Send + 'static,
    {
        Self::bind_with_uid(socket_path, current_euid(), thread_name, on_client)
    }

    /// Binds `socket_path` checking directory ownership, stale socket ownership, and peer UID
    /// against `expected_uid` (explicitly parameterized for deterministic security tests).
    pub fn bind_with_uid<F>(
        socket_path: PathBuf,
        expected_uid: u32,
        thread_name: &str,
        on_client: F,
    ) -> io::Result<Self>
    where
        F: Fn(UnixStream, Arc<AtomicBool>) + Send + 'static,
    {
        Self::bind_with_uids(
            socket_path,
            expected_uid,
            expected_uid,
            thread_name,
            on_client,
        )
    }

    /// Binds `socket_path` checking directory/socket ownership against `owner_uid` and incoming
    /// kernel peer credentials against `peer_uid`.
    pub(crate) fn bind_with_uids<F>(
        socket_path: PathBuf,
        owner_uid: u32,
        peer_uid: u32,
        thread_name: &str,
        on_client: F,
    ) -> io::Result<Self>
    where
        F: Fn(UnixStream, Arc<AtomicBool>) + Send + 'static,
    {
        let Some(parent) = socket_path.parent() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "socket path must have a parent directory",
            ));
        };
        ensure_private_socket_dir(parent, owner_uid)?;

        // Only replace an existing entry when no live process is actively listening on it;
        // symlinks, non-sockets, and foreign-owned sockets are always refused.
        if fs::symlink_metadata(&socket_path).is_ok() && UnixStream::connect(&socket_path).is_err()
        {
            remove_owned_socket(&socket_path, owner_uid)?;
        }

        let listener = UnixListener::bind(&socket_path)?;
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))?;
        let _ = listener.set_nonblocking(false);

        let stopped = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stopped);

        std::thread::Builder::new()
            .name(thread_name.to_owned())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    if verify_peer_uid_matches(&stream, peer_uid).is_err() {
                        continue;
                    }
                    on_client(stream, Arc::clone(&stop_flag));
                }
            })?;

        Ok(Self {
            socket_path,
            expected_uid: owner_uid,
            stopped,
        })
    }

    /// Socket path this server is bound to.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

#[cfg(unix)]
impl Drop for LocalSocketServer {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        let _ = UnixStream::connect(&self.socket_path);
        let _ = remove_owned_socket(&self.socket_path, self.expected_uid);
    }
}

/// Reads one newline-terminated line into `out`, failing if the line exceeds `max_bytes`.
#[cfg(unix)]
pub fn read_bounded_line<R: io::BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<usize> {
    let mut total = 0usize;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(total);
        }
        if let Some(newline_pos) = available.iter().position(|&b| b == b'\n') {
            let chunk = available.get(..newline_pos).unwrap_or_default();
            if out.len().saturating_add(chunk.len()) > max_bytes {
                reader.consume(newline_pos + 1);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "local socket wire line exceeded maximum length",
                ));
            }
            out.extend_from_slice(chunk);
            reader.consume(newline_pos + 1);
            return Ok(total + newline_pos + 1);
        }
        let len = available.len();
        if out.len().saturating_add(len) > max_bytes {
            reader.consume(len);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "local socket wire line exceeded maximum length",
            ));
        }
        out.extend_from_slice(available);
        reader.consume(len);
        total += len;
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{DesktopOs, socket_dir_for_channel};
    use crate::channel::Channel;

    #[test]
    fn stable_and_preview_socket_dirs_are_isolated_on_every_platform() {
        let tmp = Path::new("/tmp");

        assert_eq!(
            socket_dir_for_channel(Channel::Stable, DesktopOs::Unix, 1000, tmp, |k| {
                (k == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned())
            }),
            PathBuf::from("/run/user/1000/f-office")
        );
        assert_eq!(
            socket_dir_for_channel(Channel::Preview, DesktopOs::Unix, 1000, tmp, |k| {
                (k == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned())
            }),
            PathBuf::from("/run/user/1000/f-office-preview")
        );
        assert_eq!(
            socket_dir_for_channel(Channel::Stable, DesktopOs::MacOs, 501, tmp, |k| {
                (k == "HOME").then(|| "/Users/alice".to_owned())
            }),
            PathBuf::from("/Users/alice/Library/Application Support/F-Office")
        );
        assert_eq!(
            socket_dir_for_channel(Channel::Preview, DesktopOs::MacOs, 501, tmp, |k| {
                (k == "HOME").then(|| "/Users/alice".to_owned())
            }),
            PathBuf::from("/Users/alice/Library/Application Support/F-Office Preview")
        );
        assert_eq!(
            socket_dir_for_channel(Channel::Stable, DesktopOs::Unix, 1000, tmp, |_| None),
            PathBuf::from("/tmp/f-office-uid-1000")
        );
        assert_eq!(
            socket_dir_for_channel(Channel::Preview, DesktopOs::Unix, 1000, tmp, |_| None),
            PathBuf::from("/tmp/f-office-preview-uid-1000")
        );
    }
}
