//! OS file-open URL and `f-office://` deep-link parsing, and single-instance Unix domain socket
//! IPC.
//!
//! On Linux, launching `f-office-desktop foo.docx` (or `foffice foo.docx`, or the browser's
//! `f-office://` link through `xdg-open`) while another instance is already running forwards the
//! resolved file path(s) and deep links over a user-private Unix domain socket
//! (`<private_socket_dir>/instance.sock`, inside `$XDG_RUNTIME_DIR/f-office` or a `0700`
//! uid-scoped fallback in `std::env::temp_dir()`) so the running instance opens a new window
//! immediately without cold-loading system fonts.
//!
//! A deep link is one of two `f-office://` URLs: `f-office://auth/callback?code=…&state=…`, which
//! ends a browser sign-in, and `f-office://open/<handle>`, which opens a file of the user's
//! f-office.org Drive. Every other `f-office://` URL is ignored.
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
/// or a raw filesystem path) into a [`PathBuf`]. Non-file URLs (`http://`, `https://`, etc.),
/// every text of the `f-office:` scheme, which only [`parse_deep_link`] reads, and empty strings
/// return `None`.
#[must_use]
pub fn parse_open_url(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .split_once(':')
            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case(DEEP_LINK_SCHEME))
    {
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

/// The scheme of the desktop app's deep links, as the system and the browser hand them over.
pub const DEEP_LINK_SCHEME: &str = "f-office";

/// The number of characters of the handle of a Drive file (`^[A-Za-z0-9_-]{22}$`).
const CLOUD_HANDLE_LEN: usize = 22;

/// The fewest and most characters of a sign-in's `state` in a callback link.
const STATE_LEN: std::ops::RangeInclusive<usize> = 22..=128;

/// Whether `value` holds only the characters of base64url without padding.
pub(crate) fn is_base64url(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The handle of a file of the user's f-office.org Drive, as in `f-office.org/docs/<handle>`:
/// exactly 22 base64url characters.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CloudHandle(String);

impl CloudHandle {
    /// Takes `raw` as a handle when it is exactly 22 base64url characters.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        (raw.len() == CLOUD_HANDLE_LEN && is_base64url(raw)).then(|| Self(raw.to_owned()))
    }

    /// The handle's characters.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A `f-office://` link that the system or the browser handed to the desktop app.
#[derive(Clone, PartialEq, Eq)]
pub enum DeepLink {
    /// `f-office://auth/callback?code=<code>&state=<state>`: the browser's half of a sign-in,
    /// with the one-time sign-in code and the `state` that the app sent.
    AuthCallback {
        /// The one-time sign-in code (`fo_dcode_…`).
        code: String,
        /// The `state` of the sign-in that the code belongs to.
        state: String,
    },
    /// `f-office://open/<handle>`: open a file of the user's Drive.
    OpenCloudFile(CloudHandle),
}

impl std::fmt::Debug for DeepLink {
    /// Leaves the one-time code and the state out, so that no log line holds them.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthCallback { .. } => f.write_str("AuthCallback { .. }"),
            Self::OpenCloudFile(handle) => f.debug_tuple("OpenCloudFile").field(handle).finish(),
        }
    }
}

impl DeepLink {
    /// The link as a `f-office://` URL, which [`parse_deep_link`] reads back unchanged.
    #[must_use]
    pub fn to_url(&self) -> String {
        match self {
            Self::AuthCallback { code, state } => {
                format!("{DEEP_LINK_SCHEME}://auth/callback?code={code}&state={state}")
            }
            Self::OpenCloudFile(handle) => {
                format!("{DEEP_LINK_SCHEME}://open/{}", handle.as_str())
            }
        }
    }
}

/// Reads `raw` as one of the desktop app's deep links. Returns `None` for any other text: a
/// path, a `file://` or web URL, a `f-office://` URL of another form, a callback without exactly
/// one `code` and one `state` of the allowed characters and lengths, or a handle that is not
/// exactly 22 base64url characters. Nothing here touches the network.
#[must_use]
pub fn parse_deep_link(raw: &str) -> Option<DeepLink> {
    let trimmed = raw.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    if !scheme.eq_ignore_ascii_case(DEEP_LINK_SCHEME) {
        return None;
    }
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let (path, query) = match rest.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (rest, None),
    };
    if path == "auth/callback" {
        return parse_auth_callback(query?);
    }
    if let Some(handle) = path.strip_prefix("open/")
        && query.is_none()
    {
        return CloudHandle::parse(handle).map(DeepLink::OpenCloudFile);
    }
    None
}

/// Reads the query of a callback link: exactly one `code` and one `state`, each percent-decoded
/// and checked; other names are ignored.
fn parse_auth_callback(query: &str) -> Option<DeepLink> {
    let mut code = None;
    let mut state = None;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=')?;
        let slot = match name {
            "code" => &mut code,
            "state" => &mut state,
            _ => continue,
        };
        if slot.is_some() {
            return None;
        }
        *slot = Some(percent_decode(value)?);
    }
    let (code, state) = (code?, state?);
    let code_ok = !code.is_empty()
        && code.len() <= crate::chrome::MAX_SIGN_IN_CODE_LEN
        && is_base64url(&code);
    let state_ok = STATE_LEN.contains(&state.len()) && is_base64url(&state);
    (code_ok && state_ok).then_some(DeepLink::AuthCallback { code, state })
}

/// What one launch of the app, or one batch of the system's open events, asks the app to open:
/// files and deep links. Both empty asks for a new blank window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchRequest {
    /// The files to open, as absolute paths where the launch gave a folder to resolve them in.
    pub paths: Vec<PathBuf>,
    /// The deep links to carry out, in the order given.
    pub links: Vec<DeepLink>,
}

impl LaunchRequest {
    /// Reads command-line arguments: each deep link, and each file path or `file://` URL resolved
    /// against `cwd`, so that another process can open it unambiguously. Other URLs are dropped.
    #[must_use]
    pub fn from_args(args: &[String], cwd: &Path) -> Self {
        let mut request = Self::default();
        for arg in args {
            request.push(arg, Some(cwd));
        }
        request
    }

    /// Reads the URLs of the system's open event (macOS `on_open_urls`).
    #[must_use]
    pub fn from_urls(urls: &[String]) -> Self {
        let mut request = Self::default();
        for url in urls {
            request.push(url, None);
        }
        request
    }

    /// Whether the request names nothing to open.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.links.is_empty()
    }

    /// Adds the files and links of `other` after this request's own.
    pub fn extend(&mut self, other: Self) {
        self.paths.extend(other.paths);
        self.links.extend(other.links);
    }

    fn push(&mut self, raw: &str, cwd: Option<&Path>) {
        if let Some(link) = parse_deep_link(raw) {
            self.links.push(link);
            return;
        }
        let Some(path) = parse_open_url(raw) else {
            return;
        };
        let path = match cwd {
            Some(cwd) if !path.is_absolute() => cwd.join(path),
            _ => path,
        };
        self.paths.push(path);
    }
}

/// Wire message sent over the single-instance Unix socket: the files as paths and the deep links
/// as their URLs, which the running instance reads again with [`parse_deep_link`].
#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct IpcOpenRequest {
    paths: Vec<String>,
    /// Absent from the message of a launch that carries no deep link.
    #[serde(default)]
    links: Vec<String>,
}

#[cfg(unix)]
impl IpcOpenRequest {
    fn of(request: &LaunchRequest) -> Self {
        Self {
            paths: request
                .paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            links: request.links.iter().map(DeepLink::to_url).collect(),
        }
    }

    fn into_request(self) -> LaunchRequest {
        LaunchRequest {
            paths: self.paths.into_iter().map(PathBuf::from).collect(),
            links: self
                .links
                .iter()
                .filter_map(|url| parse_deep_link(url))
                .collect(),
        }
    }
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

/// Attempts to forward `request` (an empty request means "open a new blank window") to an
/// already-running instance listening at `socket_path`. Verifies directory (`0700`, non-symlink,
/// same UID), socket file ownership, and server peer UID; removes stale sockets only when owned
/// by the current user.
#[cfg(unix)]
#[must_use]
pub fn try_forward_to_running_instance(
    socket_path: &Path,
    request: &LaunchRequest,
) -> ForwardResult {
    try_forward_to_running_instance_with_uid(socket_path, request, current_euid())
}

#[cfg(unix)]
fn try_forward_to_running_instance_with_uid(
    socket_path: &Path,
    request: &LaunchRequest,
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

    let payload = IpcOpenRequest::of(request);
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
    /// and returns a receiver of incoming launch requests (an empty request asks for a new blank
    /// window).
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if the socket parent directory fails security checks or cannot be
    /// created, if an existing entry at `socket_path` is a symlink/non-socket/foreign-owned, or if
    /// binding / `chmod 0600` fails.
    pub fn bind(
        socket_path: PathBuf,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<LaunchRequest>)> {
        Self::bind_with_uids(socket_path, current_euid(), current_euid())
    }

    fn bind_with_uids(
        socket_path: PathBuf,
        owner_uid: u32,
        peer_uid: u32,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<LaunchRequest>)> {
        let (tx, rx) = mpsc::unbounded();
        let server = LocalSocketServer::bind_with_uids(
            socket_path,
            owner_uid,
            peer_uid,
            "f-office-ipc",
            move |stream, _stop| {
                if let Some(request) = handle_ipc_connection(stream) {
                    let _ = tx.unbounded_send(request);
                }
            },
        )?;
        Ok((Self { _server: server }, rx))
    }
}

#[cfg(unix)]
fn handle_ipc_connection(mut stream: UnixStream) -> Option<LaunchRequest> {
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
    Some(req.into_request())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{CloudHandle, DeepLink, LaunchRequest, parse_deep_link, parse_open_url};

    /// A state of 43 base64url characters, as the app makes them.
    const STATE: &str = "s0me-State_of-43-chars-AAAAAAAAAAAAAAAAAAAA";

    /// A handle of 22 base64url characters.
    const HANDLE: &str = "AbCdEfGhIjKlMnOpQr_-12";

    fn paths(items: &[&str]) -> LaunchRequest {
        LaunchRequest {
            paths: items.iter().map(PathBuf::from).collect(),
            links: Vec::new(),
        }
    }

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
    fn resolves_relative_cli_paths_against_caller_cwd_and_keeps_deep_links_apart() {
        let callback = format!("f-office://auth/callback?code=fo_dcode_abc&state={STATE}");
        let open = format!("f-office://open/{HANDLE}");
        let args = vec![
            "draft.docx".to_owned(),
            callback.clone(),
            "file:///abs/path.docx".to_owned(),
            "/opt/report.docx".to_owned(),
            "f-office://settings".to_owned(),
            "https://f-office.org/docs".to_owned(),
            open.clone(),
        ];
        let request = LaunchRequest::from_args(&args, Path::new("/work/case"));
        assert_eq!(
            request.paths,
            vec![
                PathBuf::from("/work/case/draft.docx"),
                PathBuf::from("/abs/path.docx"),
                PathBuf::from("/opt/report.docx"),
            ]
        );
        assert_eq!(
            request.links,
            vec![
                parse_deep_link(&callback).expect("callback link"),
                parse_deep_link(&open).expect("open link"),
            ]
        );
        assert!(LaunchRequest::from_args(&[], Path::new("/w")).is_empty());
        assert!(
            LaunchRequest::from_urls(&["f-office://open/short".to_owned()]).is_empty(),
            "an invalid link opens nothing, not even a blank window's worth of paths"
        );
    }

    #[test]
    fn parses_the_two_deep_links_strictly() {
        assert_eq!(
            parse_deep_link(&format!(
                "f-office://auth/callback?code=fo_dcode_Ab-9_x&state={STATE}"
            )),
            Some(DeepLink::AuthCallback {
                code: "fo_dcode_Ab-9_x".to_owned(),
                state: STATE.to_owned(),
            })
        );
        // The order of the names, other names, a fragment, the scheme's case and percent-encoding
        // do not matter.
        assert_eq!(
            parse_deep_link(&format!(
                " F-Office://auth/callback?state={STATE}&extra=1&code=fo%5Fdcode%5Fz#x "
            )),
            Some(DeepLink::AuthCallback {
                code: "fo_dcode_z".to_owned(),
                state: STATE.to_owned(),
            })
        );
        assert_eq!(
            parse_deep_link(&format!("f-office://open/{HANDLE}")),
            Some(DeepLink::OpenCloudFile(
                CloudHandle::parse(HANDLE).expect("handle")
            ))
        );

        let rejected = [
            // Not a deep link at all.
            String::new(),
            "/home/alice/a.docx".to_owned(),
            "file:///tmp/a.docx".to_owned(),
            format!("https://f-office.org/open/{HANDLE}"),
            format!("f-office:open/{HANDLE}"),
            // Unknown paths of the scheme.
            "f-office://".to_owned(),
            "f-office://settings".to_owned(),
            format!("f-office://auth/callback/?code=c&state={STATE}"),
            format!("f-office://auth/logout?code=c&state={STATE}"),
            // Callbacks without exactly one code and one state, or with bad values.
            "f-office://auth/callback".to_owned(),
            format!("f-office://auth/callback?state={STATE}"),
            "f-office://auth/callback?code=fo_dcode_a".to_owned(),
            format!("f-office://auth/callback?code=a&code=b&state={STATE}"),
            format!("f-office://auth/callback?code=a&state={STATE}&state={STATE}"),
            format!("f-office://auth/callback?code=&state={STATE}"),
            format!("f-office://auth/callback?code=a%20b&state={STATE}"),
            format!("f-office://auth/callback?code=a%ZZ&state={STATE}"),
            format!(
                "f-office://auth/callback?code={}&state={STATE}",
                "a".repeat(257)
            ),
            "f-office://auth/callback?code=a&state=tooShortState".to_owned(),
            format!("f-office://auth/callback?code=a&state={}", "s".repeat(129)),
            format!("f-office://auth/callback?code=a&state={STATE}!"),
            format!("f-office://auth/callback?code&state={STATE}"),
            // Handles that are not exactly 22 base64url characters, or carry more.
            "f-office://open/".to_owned(),
            "f-office://open/AbCdEfGhIjKlMnOpQr_-1".to_owned(),
            "f-office://open/AbCdEfGhIjKlMnOpQr_-123".to_owned(),
            "f-office://open/AbCdEfGhIjKlMnOpQr_+12".to_owned(),
            "f-office://open/AbCdEfGhIjKlMnOpQr%2F12".to_owned(),
            format!("f-office://open/{HANDLE}/content"),
            format!("f-office://open/{HANDLE}?download=1"),
            format!("f-office://open/../{HANDLE}"),
        ];
        for raw in rejected {
            assert_eq!(parse_deep_link(&raw), None, "{raw:?} must be ignored");
            if raw.starts_with("f-office") {
                assert_eq!(
                    parse_open_url(&raw),
                    None,
                    "{raw:?} must never become a file path"
                );
            }
        }
    }

    #[test]
    fn deep_links_print_their_url_back_and_hide_the_code_from_logs() {
        let callback = DeepLink::AuthCallback {
            code: "fo_dcode_secret".to_owned(),
            state: STATE.to_owned(),
        };
        let open = DeepLink::OpenCloudFile(CloudHandle::parse(HANDLE).expect("handle"));
        for link in [&callback, &open] {
            assert_eq!(parse_deep_link(&link.to_url()).as_ref(), Some(link));
        }
        let debug = format!("{callback:?}");
        assert!(
            !debug.contains("secret") && !debug.contains(STATE),
            "{debug}"
        );
        assert!(format!("{open:?}").contains(HANDLE));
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
            try_forward_to_running_instance(&sock, &paths(&["/tmp/a.docx"])),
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
        let sent = paths(&["/tmp/first.docx", "/tmp/second.docx"]);
        assert_eq!(
            try_forward_to_running_instance(&sock, &sent),
            ForwardResult::Forwarded
        );
        let received = block_on(rx.next()).expect("server received forwarded paths");
        assert_eq!(received, sent);

        // 4. Deep links travel as their URLs, alone or beside paths, and come back the same.
        let links = vec![
            DeepLink::AuthCallback {
                code: "fo_dcode_xyz".to_owned(),
                state: STATE.to_owned(),
            },
            DeepLink::OpenCloudFile(CloudHandle::parse(HANDLE).expect("handle")),
        ];
        let only_links = LaunchRequest {
            paths: Vec::new(),
            links: links.clone(),
        };
        assert_eq!(
            try_forward_to_running_instance(&sock, &only_links),
            ForwardResult::Forwarded
        );
        let received = block_on(rx.next()).expect("server received forwarded links");
        assert_eq!(received, only_links);
        assert!(
            !received.is_empty(),
            "links alone never ask for a blank window"
        );

        // 5. The running instance reads each link again and drops one that is not a deep link,
        // and the message of a launch without links still reads.
        for (line, expected) in [
            (
                format!(
                    "{{\"paths\":[\"/tmp/p.docx\"],\"links\":[\"f-office://open/x\",\"{}\"]}}\n",
                    links[1].to_url()
                ),
                LaunchRequest {
                    paths: vec![PathBuf::from("/tmp/p.docx")],
                    links: vec![links[1].clone()],
                },
            ),
            ("{\"paths\":[]}\n".to_owned(), LaunchRequest::default()),
        ] {
            let mut raw = std::os::unix::net::UnixStream::connect(&sock).expect("raw connect");
            std::io::Write::write_all(&mut raw, line.as_bytes()).expect("write raw request");
            let received = block_on(rx.next()).expect("server received raw request");
            assert_eq!(received, expected);
        }

        // 6. Dropping the server cleans up the socket file.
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
                &paths(&["/tmp/secret.docx"]),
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
                &paths(&["/tmp/secret.docx"]),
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
                &paths(&["/tmp/rejected.docx"]),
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
