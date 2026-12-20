//! OS file-open URL parsing and single-instance Unix domain socket IPC.
//!
//! On Linux, launching `f-office-editor foo.docx` while another instance is already running
//! forwards the resolved file path(s) over a user-scoped Unix domain socket
//! (`$XDG_RUNTIME_DIR/f-office-editor.sock`, falling back to `/tmp/f-office-editor-<user>.sock`)
//! so the running instance opens a new window immediately without cold-loading system fonts.

use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::io::{self, BufRead as _, BufReader, Write as _};
#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use futures::channel::mpsc;
#[cfg(unix)]
use serde::{Deserialize, Serialize};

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
    /// No live instance responded (any stale socket file was cleaned up).
    NotRunning,
}

/// Computes the user-scoped single-instance socket path from environment lookup `env`.
#[cfg(unix)]
#[must_use]
pub fn socket_path_with(env: impl Fn(&str) -> Option<String>) -> PathBuf {
    if let Some(runtime) = env("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        return PathBuf::from(runtime).join("f-office-editor.sock");
    }
    let user = env("USER")
        .or_else(|| env("LOGNAME"))
        .filter(|u| {
            !u.is_empty()
                && u.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
        .unwrap_or_else(|| "user".to_owned());
    std::env::temp_dir().join(format!("f-office-editor-{user}.sock"))
}

/// Default single-instance socket path for the current user.
#[cfg(unix)]
#[must_use]
pub fn default_socket_path() -> PathBuf {
    socket_path_with(|key| std::env::var(key).ok())
}

/// Attempts to forward `paths` (empty slice means "open a new blank window") to an already-running
/// instance listening at `socket_path`. Removes stale socket files left by crashed processes.
#[cfg(unix)]
#[must_use]
pub fn try_forward_to_running_instance(socket_path: &Path, paths: &[PathBuf]) -> ForwardResult {
    let mut stream = match UnixStream::connect(socket_path) {
        Ok(stream) => stream,
        Err(_) => {
            remove_stale_socket(socket_path);
            return ForwardResult::NotRunning;
        }
    };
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

/// Removes `path` only if it exists and is a Unix domain socket (never deletes regular files).
#[cfg(unix)]
fn remove_stale_socket(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_socket()
    {
        let _ = fs::remove_file(path);
    }
}

/// Background single-instance Unix socket server owned by the primary desktop process.
///
/// Removes its socket file when dropped.
#[cfg(unix)]
pub struct SingleInstanceServer {
    socket_path: PathBuf,
    stopped: Arc<AtomicBool>,
}

#[cfg(unix)]
impl SingleInstanceServer {
    /// Binds a user-private (`0o600`) Unix socket at `socket_path`, recovering cleanly from any
    /// stale socket left by a previous crashed run, and returns a receiver of incoming open-path
    /// batches (an empty `Vec` requests a new blank window).
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if the socket parent directory cannot be created or the socket
    /// cannot be bound.
    pub fn bind(socket_path: PathBuf) -> io::Result<(Self, mpsc::UnboundedReceiver<Vec<PathBuf>>)> {
        if let Some(parent) = socket_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        // Only remove an existing socket if nobody is actively listening on it.
        if UnixStream::connect(&socket_path).is_err() {
            remove_stale_socket(&socket_path);
        }
        let listener = UnixListener::bind(&socket_path)?;
        let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));
        let _ = listener.set_nonblocking(false);

        let (tx, rx) = mpsc::unbounded();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stopped);

        std::thread::Builder::new()
            .name("f-office-ipc".to_owned())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    if let Some(paths) = handle_ipc_connection(stream)
                        && tx.unbounded_send(paths).is_err()
                    {
                        break;
                    }
                }
            })?;

        Ok((
            Self {
                socket_path,
                stopped,
            },
            rx,
        ))
    }
}

#[cfg(unix)]
fn handle_ipc_connection(mut stream: UnixStream) -> Option<Vec<PathBuf>> {
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));

    let mut buf = Vec::new();
    let mut reader = BufReader::new(&stream);
    let mut chunk = [0u8; 1024];
    loop {
        match io::Read::read(&mut reader, &mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let slice = chunk.get(..n).unwrap_or_default();
                if let Some(pos) = slice.iter().position(|&b| b == b'\n') {
                    buf.extend_from_slice(slice.get(..pos).unwrap_or_default());
                    break;
                }
                buf.extend_from_slice(slice);
                if buf.len() > MAX_IPC_LINE_BYTES {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }

    let req: IpcOpenRequest = serde_json::from_slice(&buf).ok()?;
    let _ = stream.write_all(b"OK\n");
    let _ = stream.flush();
    Some(req.paths.into_iter().map(PathBuf::from).collect())
}

#[cfg(unix)]
impl Drop for SingleInstanceServer {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        // Poke the blocking listener so the accept thread wakes and exits promptly.
        let _ = UnixStream::connect(&self.socket_path);
        remove_stale_socket(&self.socket_path);
    }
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
        use std::os::unix::net::UnixListener;
        use std::sync::atomic::{AtomicU64, Ordering};

        use futures::StreamExt as _;
        use futures::executor::block_on;

        use super::{
            ForwardResult, SingleInstanceServer, socket_path_with, try_forward_to_running_instance,
        };

        static SOCK_ID: AtomicU64 = AtomicU64::new(0);
        let id = SOCK_ID.fetch_add(1, Ordering::Relaxed);
        let sock = std::env::temp_dir().join(format!(
            "f-office-ipc-test-{}-{id}.sock",
            std::process::id()
        ));

        // 1. Socket path resolution prefers XDG_RUNTIME_DIR, falls back to user-scoped /tmp.
        assert_eq!(
            socket_path_with(|k| (k == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned())),
            PathBuf::from("/run/user/1000/f-office-editor.sock")
        );
        assert!(
            socket_path_with(|k| (k == "USER").then(|| "alice".to_owned()))
                .ends_with("f-office-editor-alice.sock")
        );

        // 2. Stale socket left behind by a dead listener is cleaned up cleanly.
        {
            let _dead = UnixListener::bind(&sock).expect("bind dead socket");
        }
        assert!(sock.exists());
        assert_eq!(
            try_forward_to_running_instance(&sock, &[PathBuf::from("/tmp/a.docx")]),
            ForwardResult::NotRunning
        );
        assert!(!sock.exists(), "stale socket must be removed");

        // 3. Live server receives forwarded paths and acknowledges with OK.
        let (server, mut rx) = SingleInstanceServer::bind(sock.clone()).expect("bind server");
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
    }
}
