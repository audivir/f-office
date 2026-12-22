//! OS file-open URL parsing and single-instance Unix domain socket IPC.
//!
//! On Linux, launching `f-office-desktop foo.docx` (or `foffice foo.docx`) while another instance
//! is already running forwards the resolved file path(s) over a user-private Unix domain socket
//! (`<private_socket_dir>/instance.sock`, inside `$XDG_RUNTIME_DIR/f-office` or a `0700`
//! uid-scoped fallback in `std::env::temp_dir()`) so the running instance opens a new window
//! immediately without cold-loading system fonts.
//!
//! Shares the exact same `0700` directory, `0600` socket, symlink/owner checks, and kernel
//! peer-UID verification as [`super::agent_ipc`] via [`super::local_socket`].

use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::io::{self, BufRead as _, BufReader, Write as _};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use futures::channel::mpsc;
#[cfg(unix)]
use serde::{Deserialize, Serialize};

#[cfg(unix)]
use super::DesktopOs;
#[cfg(unix)]
use super::local_socket::{
    self, LocalSocketServer, current_euid, read_bounded_line, remove_owned_socket,
    verify_peer_uid_matches, verify_socket_for_connect,
};

/// Timeout for client-to-server IPC connect/read/write handshakes.
#[cfg(unix)]
const IPC_TIMEOUT: Duration = Duration::from_millis(500);

/// Maximum single IPC request line length (64 KiB) to bound memory on untrusted socket writes.
#[cfg(unix)]
const MAX_IPC_LINE_BYTES: usize = 64 * 1024;

/// Parses a platform open-URL string (such as `file:///Users/a/My%20Doc.docx` from macOS Finder
/// or a raw filesystem path) into a [`PathBuf`]. Non-file URLs (`http://`, `https://`, etc.) and
/// empty strings return `None`.
#[must_use]
pub fn parse_open_url(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("file://") {
        let path_part = rest.strip_prefix("localhost").unwrap_or(rest);
        if !path_part.starts_with('/') {
            return None;
        }
        let decoded = percent_decode(path_part)?;
        if decoded.is_empty() {
            return None;
        }
        return Some(PathBuf::from(decoded));
    }
    if trimmed.contains("://") {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

/// Percent-decodes a UTF-8 `file://` path component (such as `%20` -> space, `%C3%A9` -> `é`).
fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hi = u8::try_from(char::from(*bytes.get(i + 1)?).to_digit(16)?).ok()?;
            let lo = u8::try_from(char::from(*bytes.get(i + 2)?).to_digit(16)?).ok()?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Resolves CLI path arguments relative to `cwd` so another process can open them unambiguously.
#[must_use]
pub fn resolve_cli_paths(args: &[String], cwd: &Path) -> Vec<PathBuf> {
    args.iter()
        .filter_map(|arg| parse_open_url(arg))
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            }
        })
        .collect()
}

/// Wire message sent over the single-instance Unix socket.
#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct IpcOpenRequest {
    paths: Vec<String>,
}

/// Result of attempting to forward open requests to an already-running desktop instance.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardResult {
    /// A running instance accepted the request; the caller should exit immediately.
    Forwarded,
    /// No live instance responded (any stale owned socket file was cleaned up).
    NotRunning,
}

/// Computes the user-private single-instance socket path (`<socket_dir>/instance.sock`) for `os`,
/// `euid`, `temp_dir`, and environment lookup `env`.
#[cfg(unix)]
#[must_use]
pub fn socket_path_for(
    os: DesktopOs,
    euid: u32,
    temp_dir: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    local_socket::socket_dir_for(os, euid, temp_dir, env).join("instance.sock")
}

/// Default single-instance socket path for the current user and platform.
#[cfg(unix)]
#[must_use]
pub fn default_socket_path() -> PathBuf {
    socket_path_for(
        DesktopOs::current(),
        current_euid(),
        &std::env::temp_dir(),
        |key| std::env::var(key).ok(),
    )
}

/// Attempts to forward `paths` (empty slice means "open a new blank window") to an already-running
/// instance listening at `socket_path`. Verifies directory (`0700`, non-symlink, same UID), socket
/// file ownership, and server peer UID; removes stale sockets only when owned by the current user.
#[cfg(unix)]
#[must_use]
pub fn try_forward_to_running_instance(socket_path: &Path, paths: &[PathBuf]) -> ForwardResult {
    try_forward_to_running_instance_with_uid(socket_path, paths, current_euid())
}

#[cfg(unix)]
fn try_forward_to_running_instance_with_uid(
    socket_path: &Path,
    paths: &[PathBuf],
    expected_uid: u32,
) -> ForwardResult {
    if verify_socket_for_connect(socket_path, expected_uid).is_err() {
        return ForwardResult::NotRunning;
    }

    let mut stream = match UnixStream::connect(socket_path) {
        Ok(stream) => stream,
        Err(_) => {
            let _ = remove_owned_socket(socket_path, expected_uid);
            return ForwardResult::NotRunning;
        }
    };
    if verify_peer_uid_matches(&stream, expected_uid).is_err() {
        return ForwardResult::NotRunning;
    }
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));

    let payload = IpcOpenRequest {
        paths: paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
    };
    let Ok(mut line) = serde_json::to_string(&payload) else {
        return ForwardResult::NotRunning;
    };
    line.push('\n');
    if stream.write_all(line.as_bytes()).is_err() || stream.flush().is_err() {
        return ForwardResult::NotRunning;
    }

    let mut reader = BufReader::new(stream);
    let mut ack = String::new();
    match reader.read_line(&mut ack) {
        Ok(n) if n > 0 && ack.trim() == "OK" => ForwardResult::Forwarded,
        _ => ForwardResult::NotRunning,
    }
}

/// Background single-instance Unix socket server owned by the primary desktop process.
///
/// Enforces a `0700` owner-verified directory, `0600` socket permissions, safe owned-socket
/// cleanup, and kernel peer-UID verification via [`LocalSocketServer`].
#[cfg(unix)]
pub struct SingleInstanceServer {
    _server: LocalSocketServer,
}

#[cfg(unix)]
impl SingleInstanceServer {
    /// Binds a user-private (`0o600`) Unix socket at `socket_path` inside a verified `0o700`
    /// directory, recovering cleanly from any stale owned socket left by a previous crashed run,
    /// and returns a receiver of incoming open-path batches (an empty `Vec` requests a new blank
    /// window).
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if the socket parent directory fails security checks or cannot be
    /// created, if an existing entry at `socket_path` is a symlink/non-socket/foreign-owned, or if
    /// binding / `chmod 0600` fails.
    pub fn bind(socket_path: PathBuf) -> io::Result<(Self, mpsc::UnboundedReceiver<Vec<PathBuf>>)> {
        Self::bind_with_uids(socket_path, current_euid(), current_euid())
    }

    fn bind_with_uids(
        socket_path: PathBuf,
        owner_uid: u32,
        peer_uid: u32,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<Vec<PathBuf>>)> {
        let (tx, rx) = mpsc::unbounded();
        let server = LocalSocketServer::bind_with_uids(
            socket_path,
            owner_uid,
            peer_uid,
            "f-office-ipc",
            move |stream, _stop| {
                if let Some(paths) = handle_ipc_connection(stream) {
                    let _ = tx.unbounded_send(paths);
                }
            },
        )?;
        Ok((Self { _server: server }, rx))
    }
}

#[cfg(unix)]
fn handle_ipc_connection(mut stream: UnixStream) -> Option<Vec<PathBuf>> {
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));

    let mut buf = Vec::new();
    let mut reader = BufReader::new(&stream);
    let n = read_bounded_line(&mut reader, &mut buf, MAX_IPC_LINE_BYTES).ok()?;
    if n == 0 {
        return None;
    }

    let req: IpcOpenRequest = serde_json::from_slice(&buf).ok()?;
    let _ = stream.write_all(b"OK\n");
    let _ = stream.flush();
    Some(req.paths.into_iter().map(PathBuf::from).collect())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{parse_open_url, resolve_cli_paths};

    #[test]
    fn parses_file_urls_with_percent_encoding_and_rejects_web_urls() {
        assert_eq!(
            parse_open_url("file:///Users/alice/My%20Brief.docx"),
            Some(PathBuf::from("/Users/alice/My Brief.docx"))
        );
        assert_eq!(
            parse_open_url("file://localhost/tmp/caf%C3%A9.docx"),
            Some(PathBuf::from("/tmp/café.docx"))
        );
        assert_eq!(
            parse_open_url("/home/alice/contract.docx"),
            Some(PathBuf::from("/home/alice/contract.docx"))
        );
        assert_eq!(parse_open_url("https://f-office.org/docs"), None);
        assert_eq!(parse_open_url("   "), None);
        assert_eq!(parse_open_url("file:///bad%ZZ.docx"), None);
    }

    #[test]
    fn resolves_relative_cli_paths_against_caller_cwd() {
        let args = vec![
            "draft.docx".to_owned(),
            "file:///abs/path.docx".to_owned(),
            "/opt/report.docx".to_owned(),
        ];
        assert_eq!(
            resolve_cli_paths(&args, Path::new("/work/case")),
            vec![
                PathBuf::from("/work/case/draft.docx"),
                PathBuf::from("/abs/path.docx"),
                PathBuf::from("/opt/report.docx"),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_single_instance_forwards_paths_and_recovers_from_stale_socket() {
        use std::fs;
        use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};
        use std::os::unix::net::UnixListener;
        use std::sync::atomic::{AtomicU64, Ordering};

        use futures::StreamExt as _;
        use futures::executor::block_on;

        use super::super::DesktopOs;
        use super::{
            ForwardResult, SingleInstanceServer, socket_path_for, try_forward_to_running_instance,
        };

        static SOCK_ID: AtomicU64 = AtomicU64::new(0);
        let id = SOCK_ID.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("f-office-ipc-test-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("create 0700 test dir");
        let sock = dir.join("instance.sock");

        // 1. Socket path lives inside the private socket folder (never flat /tmp/f-office-editor-USER.sock).
        let tmp = Path::new("/tmp");
        assert_eq!(
            socket_path_for(DesktopOs::Unix, 1000, tmp, |k| {
                (k == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned())
            }),
            PathBuf::from("/run/user/1000/f-office/instance.sock")
        );
        assert_eq!(
            socket_path_for(DesktopOs::Unix, 1000, tmp, |_| None),
            PathBuf::from("/tmp/f-office-uid-1000/instance.sock")
        );
        assert_eq!(
            socket_path_for(DesktopOs::MacOs, 501, tmp, |k| {
                (k == "HOME").then(|| "/Users/alice".to_owned())
            }),
            PathBuf::from("/Users/alice/Library/Application Support/F-Office/instance.sock")
        );

        // 2. Stale owned socket left behind by a dead listener is cleaned up cleanly.
        {
            let _dead = UnixListener::bind(&sock).expect("bind dead socket");
        }
        assert!(sock.exists());
        assert_eq!(
            try_forward_to_running_instance(&sock, &[PathBuf::from("/tmp/a.docx")]),
            ForwardResult::NotRunning
        );
        assert!(!sock.exists(), "stale socket must be removed");

        // 3. Live server tightens dir to 0700, socket to 0600, receives forwarded paths, and acks OK.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("loosen dir");
        let (server, mut rx) = SingleInstanceServer::bind(sock.clone()).expect("bind server");
        assert_eq!(
            fs::symlink_metadata(&dir).expect("stat dir").mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::symlink_metadata(&sock).expect("stat sock").mode() & 0o777,
            0o600
        );
        let sent = vec![
            PathBuf::from("/tmp/first.docx"),
            PathBuf::from("/tmp/second.docx"),
        ];
        assert_eq!(
            try_forward_to_running_instance(&sock, &sent),
            ForwardResult::Forwarded
        );
        let received = block_on(rx.next()).expect("server received forwarded paths");
        assert_eq!(received, sent);

        // 4. Dropping the server cleans up the socket file.
        drop(server);
        assert!(!sock.exists(), "socket removed on server drop");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn single_instance_refuses_foreign_owner_dir_symlinks_non_0700_and_wrong_uid_peers() {
        use std::fs;
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _, symlink};
        use std::os::unix::net::{UnixListener, UnixStream};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::Duration;

        use super::super::local_socket::{
            current_euid, verify_peer_uid_matches, verify_socket_for_connect,
        };
        use super::{
            ForwardResult, SingleInstanceServer, try_forward_to_running_instance_with_uid,
        };

        static ID: AtomicU64 = AtomicU64::new(1);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("f-office-ipc-sec-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create root");
        let own_uid = current_euid();
        let foreign_uid = own_uid.wrapping_add(1);

        // 1. Bind refuses symlinked parent directory.
        let real_dir = root.join("real");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&real_dir)
            .expect("create real_dir");
        let link_dir = root.join("link-dir");
        symlink(&real_dir, &link_dir).expect("symlink dir");
        let err = SingleInstanceServer::bind(link_dir.join("instance.sock"))
            .err()
            .expect("symlink parent must be refused");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        // 2. Bind refuses symlink at the socket path itself (without deleting the symlink target).
        let decoy_file = root.join("decoy.txt");
        fs::write(&decoy_file, b"keep").expect("write decoy");
        let link_sock = real_dir.join("instance.sock");
        symlink(&decoy_file, &link_sock).expect("symlink socket");
        let err = SingleInstanceServer::bind(link_sock.clone())
            .err()
            .expect("symlink socket path must be refused");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(decoy_file.exists(), "decoy target must not be deleted");
        fs::remove_file(&link_sock).expect("clean symlink");

        // 3. Bind refuses foreign-owned directory.
        let err = SingleInstanceServer::bind_with_uids(
            real_dir.join("instance.sock"),
            foreign_uid,
            foreign_uid,
        )
        .err()
        .expect("foreign-owned directory must be refused");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        // 4. Client forwarding refuses a non-0700 directory and does NOT connect or delete sockets.
        let loose_dir = root.join("loose");
        fs::create_dir_all(&loose_dir).expect("create loose");
        fs::set_permissions(&loose_dir, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
        let loose_sock = loose_dir.join("instance.sock");
        let _loose_listener = UnixListener::bind(&loose_sock).expect("bind loose");
        assert_eq!(
            verify_socket_for_connect(&loose_sock, own_uid)
                .expect_err("non-0700 dir must be refused")
                .kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            try_forward_to_running_instance_with_uid(
                &loose_sock,
                &[PathBuf::from("/tmp/secret.docx")],
                own_uid
            ),
            ForwardResult::NotRunning
        );
        assert!(
            loose_sock.exists(),
            "refused socket in non-0700 dir must not be deleted"
        );

        // 5. Client forwarding refuses a foreign-owned server socket (UID mismatch).
        let (server, mut rx) =
            SingleInstanceServer::bind(real_dir.join("instance.sock")).expect("bind own server");
        assert_eq!(
            try_forward_to_running_instance_with_uid(
                &real_dir.join("instance.sock"),
                &[PathBuf::from("/tmp/secret.docx")],
                foreign_uid
            ),
            ForwardResult::NotRunning
        );
        assert!(
            rx.try_recv().is_err(),
            "foreign-UID forward must never reach server"
        );

        // 6. Live server accept loop rejects wrong-UID peers (drops stream without OK or forwarding).
        drop(server);
        let peer_sock = real_dir.join("instance.sock");
        let (strict_server, mut strict_rx) =
            SingleInstanceServer::bind_with_uids(peer_sock.clone(), own_uid, foreign_uid)
                .expect("bind server expecting foreign peer uid");
        assert_eq!(
            try_forward_to_running_instance_with_uid(
                &peer_sock,
                &[PathBuf::from("/tmp/rejected.docx")],
                own_uid
            ),
            ForwardResult::NotRunning
        );
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            strict_rx.try_recv().is_err(),
            "wrong-UID peer must never deliver paths to SingleInstanceServer"
        );
        // Direct raw connection also gets EOF with zero OK acknowledgement.
        let mut raw_client = UnixStream::connect(&peer_sock).expect("raw connect");
        let _ = raw_client.set_read_timeout(Some(Duration::from_millis(200)));
        let _ = raw_client.write_all(b"{\"paths\":[\"/tmp/p.docx\"]}\n");
        let _ = raw_client.flush();
        let mut ack = String::new();
        let read_res = BufReader::new(raw_client).read_line(&mut ack);
        let rejected = matches!(read_res, Ok(0))
            || matches!(
                read_res,
                Err(ref err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe
                    )
            );
        assert!(
            ack.is_empty() && rejected,
            "rejected peer must receive EOF or reset, never OK (res={read_res:?}, ack={ack:?})"
        );
        assert!(
            verify_peer_uid_matches(&UnixStream::connect(&peer_sock).expect("connect"), own_uid)
                .is_ok()
        );

        drop(strict_server);
        let _ = fs::remove_dir_all(&root);
    }
}
