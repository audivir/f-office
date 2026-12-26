//! Lightweight stdlib-only Unix domain socket bridge client notifying a running F-Office desktop
//! GUI of live `foffice mcp` sessions and one-shot `foffice edit` / `foffice redline` file writes.
//!
//! Zero external crates, zero daemon, zero passwords, and silent no-op whenever no desktop GUI
//! is running. Matches the user-only socket path and JSON-line protocol bound by the desktop app:
//! - Linux: `$XDG_RUNTIME_DIR/f-office/agent.sock`
//! - macOS: `~/Library/Application Support/F-Office/agent.sock`
//! - Fallback: `<temp_dir>/f-office-uid-<uid>/agent.sock`
//!
//! Before connecting, verifies the socket's parent directory is a real (non-symlink) `0700`
//! directory owned by the current user so a foreign local user can never redirect traffic.

use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::io::{self, Write as _};
#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(unix)]
use std::sync::{Arc, Condvar, Mutex};
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use serde::Serialize;

#[cfg(unix)]
use crate::channel::Channel;

/// Optional environment variable overriding the desktop agent socket path (used by tests).
#[cfg(unix)]
pub(crate) const AGENT_SOCKET_ENV: &str = "F_OFFICE_AGENT_SOCKET";

/// Retry interval for `foffice mcp` when the desktop GUI is not open yet (or restarts later).
#[cfg(all(unix, feature = "mcp"))]
pub(crate) const DEFAULT_RETRY_INTERVAL: Duration = Duration::from_secs(2);

/// Short write timeout for persistent MCP bridge sends so tool calls never block on a paused GUI.
#[cfg(all(unix, feature = "mcp"))]
const PERSISTENT_WRITE_TIMEOUT: Duration = Duration::from_millis(200);

/// Tight timeout for one-shot `foffice edit` / `foffice redline` reload pings.
#[cfg(unix)]
const ONE_SHOT_TIMEOUT: Duration = Duration::from_millis(50);

/// Maximum buffered activity messages while disconnected before dropping oldest entries.
#[cfg(all(unix, feature = "mcp"))]
const MAX_PENDING_ACTIVITIES: usize = 32;

/// Lifecycle state of an MCP/CLI tool action sent to the desktop GUI.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ActivityState {
    #[cfg(feature = "mcp")]
    Running,
    Done,
}

/// Wire JSON-line message sent to the desktop GUI over `agent.sock`.
#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WireMessage {
    #[cfg(feature = "mcp")]
    Hello {
        agent_id: String,
        name: String,
        version: String,
        pid: u32,
    },
    Activity {
        agent_id: String,
        tool: String,
        path: Option<String>,
        state: ActivityState,
    },
}

/// Resolves the current user's effective UID on Unix using stdlib only (no external crates).
#[cfg(unix)]
fn current_uid_hint() -> Option<u32> {
    #[cfg(target_os = "linux")]
    if let Ok(meta) = fs::metadata("/proc/self") {
        return Some(meta.uid());
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
        && let Ok(meta) = fs::metadata(&home)
    {
        return Some(meta.uid());
    }
    std::env::var("UID")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
}

/// Computes the user-only desktop agent socket path for `channel` from platform & env lookup `env`.
#[cfg(unix)]
pub(crate) fn socket_path_for_channel(
    channel: Channel,
    is_macos: bool,
    uid_hint: Option<u32>,
    temp_dir: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    if let Some(override_path) = env(AGENT_SOCKET_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(override_path);
    }
    if is_macos {
        if let Some(home) = env("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(channel.app_name())
                .join("agent.sock");
        }
    } else if let Some(runtime) = env("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(runtime)
            .join(channel.socket_dir_unix())
            .join("agent.sock");
    }
    let suffix = uid_hint.map_or_else(|| "user".to_owned(), |uid| uid.to_string());
    temp_dir
        .join(format!("{}{suffix}", channel.socket_dir_temp_prefix()))
        .join("agent.sock")
}

/// Computes the user-only desktop agent socket path for [`Channel::CURRENT`].
#[cfg(unix)]
pub(crate) fn socket_path_with(
    is_macos: bool,
    uid_hint: Option<u32>,
    temp_dir: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    socket_path_for_channel(Channel::CURRENT, is_macos, uid_hint, temp_dir, env)
}

/// Default desktop agent socket path for the current user and platform.
#[cfg(unix)]
pub(crate) fn default_socket_path() -> PathBuf {
    socket_path_with(
        cfg!(target_os = "macos"),
        current_uid_hint(),
        &std::env::temp_dir(),
        |key| std::env::var(key).ok(),
    )
}

/// Verifies that `socket_path` is a real Unix socket inside a non-symlink `0700` directory
/// owned by `expected_uid`, then connects to it.
#[cfg(unix)]
fn connect_verified(socket_path: &Path, timeout: Duration) -> io::Result<UnixStream> {
    let expected_uid = current_uid_hint().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "cannot determine current user UID for agent socket verification",
        )
    })?;
    verify_connect_target(socket_path, expected_uid)?;

    let stream = UnixStream::connect(socket_path)?;
    let _ = stream.set_write_timeout(Some(timeout));
    let _ = stream.set_read_timeout(Some(timeout));
    Ok(stream)
}

#[cfg(unix)]
fn verify_connect_target(socket_path: &Path, expected_uid: u32) -> io::Result<()> {
    let parent = socket_path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "socket path has no parent"))?;
    let dir_meta = fs::symlink_metadata(parent)?;
    if dir_meta.file_type().is_symlink()
        || !dir_meta.is_dir()
        || (dir_meta.mode() & 0o777) != 0o700
        || dir_meta.uid() != expected_uid
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing insecure or foreign-owned socket directory",
        ));
    }
    let sock_meta = fs::symlink_metadata(socket_path)?;
    if sock_meta.file_type().is_symlink()
        || !sock_meta.file_type().is_socket()
        || sock_meta.uid() != expected_uid
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing insecure or foreign-owned agent socket",
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn write_line(stream: &mut UnixStream, message: &WireMessage) -> io::Result<()> {
    let mut encoded = serde_json::to_string(message)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    encoded.push('\n');
    stream.write_all(encoded.as_bytes())?;
    stream.flush()
}

/// Sends a best-effort one-shot `Activity { state: "done", path }` ping to a running F-Office
/// desktop GUI so an open window showing `path` reloads immediately instead of waiting for its
/// 2-second poll timer. Silent no-op (`<1ms`) when no GUI is running or on non-Unix platforms.
pub(crate) fn notify_file_written(tool: &str, path: &Path) {
    #[cfg(unix)]
    {
        notify_file_written_at(&default_socket_path(), tool, path);
    }
    #[cfg(not(unix))]
    {
        let _ = (tool, path);
    }
}

#[cfg(unix)]
pub(crate) fn notify_file_written_at(socket_path: &Path, tool: &str, path: &Path) {
    let Ok(mut stream) = connect_verified(socket_path, ONE_SHOT_TIMEOUT) else {
        return;
    };
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let message = WireMessage::Activity {
        agent_id: format!("cli-{}", std::process::id()),
        tool: tool.to_owned(),
        path: Some(canonical.to_string_lossy().into_owned()),
        state: ActivityState::Done,
    };
    let _ = write_line(&mut stream, &message);
}

/// Shared state between `foffice mcp` callbacks and the background socket writer thread.
#[cfg(all(unix, feature = "mcp"))]
#[derive(Default)]
struct SharedBridgeState {
    hello: Option<WireMessage>,
    hello_dirty: bool,
    pending_activities: Vec<WireMessage>,
    shutdown: bool,
}

/// Persistent background bridge client for `foffice mcp`.
///
/// Always active on Unix; silently retries every ~2s when the desktop GUI is closed so opening
/// F-Office later automatically attaches and displays live agent presence. Drops cleanly on EOF.
#[cfg(feature = "mcp")]
pub(crate) struct DesktopBridgeClient {
    #[cfg(unix)]
    agent_id: String,
    #[cfg(unix)]
    pid: u32,
    #[cfg(unix)]
    shared: Arc<(Mutex<SharedBridgeState>, Condvar)>,
    #[cfg(unix)]
    worker: Option<std::thread::JoinHandle<()>>,
}

#[cfg(feature = "mcp")]
impl DesktopBridgeClient {
    /// Spawns a bridge client targeting the default user-only desktop socket.
    pub(crate) fn spawn_default() -> Self {
        #[cfg(unix)]
        {
            Self::spawn(default_socket_path(), DEFAULT_RETRY_INTERVAL)
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }

    /// Spawns a bridge client targeting `socket_path` with reconnect cadence `retry_interval`.
    #[cfg(unix)]
    pub(crate) fn spawn(socket_path: PathBuf, retry_interval: Duration) -> Self {
        static NEXT_SEQ: AtomicU64 = AtomicU64::new(1);
        let pid = std::process::id();
        let seq = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
        let agent_id = format!("mcp-{pid}-{seq}");
        let shared = Arc::new((Mutex::new(SharedBridgeState::default()), Condvar::new()));
        let thread_shared = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("foffice-desktop-bridge".to_owned())
            .spawn(move || run_client_loop(&socket_path, retry_interval, &thread_shared))
            .ok();
        Self {
            agent_id,
            pid,
            shared,
            worker,
        }
    }

    #[cfg(unix)]
    fn build_hello(&self, client_name: &str, client_version: &str) -> WireMessage {
        let name = if client_name.trim().is_empty() {
            "MCP Agent".to_owned()
        } else {
            client_name.trim().to_owned()
        };
        WireMessage::Hello {
            agent_id: self.agent_id.clone(),
            name,
            version: client_version.trim().to_owned(),
            pid: self.pid,
        }
    }

    /// Reports MCP client identity from `initialize` or MCP 2026-07-28 inline `clientInfo`.
    ///
    /// Idempotent for identical client identity so repeated per-request metadata does not emit
    /// duplicate `Hello` frames, while still upgrading a fallback `"MCP Agent"` identity once
    /// real `clientInfo` arrives.
    pub(crate) fn on_initialize(&self, client_name: &str, client_version: &str) {
        #[cfg(unix)]
        {
            let hello = self.build_hello(client_name, client_version);
            let (lock, cvar) = &*self.shared;
            if let Ok(mut guard) = lock.lock()
                && guard.hello.as_ref() != Some(&hello)
            {
                guard.hello = Some(hello);
                guard.hello_dirty = true;
                cvar.notify_all();
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (client_name, client_version);
        }
    }

    /// Ensures the bridge has at least a fallback `"MCP Agent"` `Hello` identity queued so
    /// clients that omit `clientInfo` still register cleanly with the desktop GUI.
    pub(crate) fn ensure_default_identity(&self) {
        #[cfg(unix)]
        {
            let (lock, cvar) = &*self.shared;
            if let Ok(mut guard) = lock.lock()
                && guard.hello.is_none()
            {
                guard.hello = Some(self.build_hello("", ""));
                guard.hello_dirty = true;
                cvar.notify_all();
            }
        }
    }

    /// Reports tool start or completion over the persistent desktop socket.
    ///
    /// Seeds a fallback `"MCP Agent"` `Hello` if no client identity has been registered yet so
    /// `Hello` is guaranteed to precede `Activity` on a fresh connection.
    pub(crate) fn on_activity(&self, tool: &str, path: Option<&Path>, running: bool) {
        #[cfg(unix)]
        {
            let message = WireMessage::Activity {
                agent_id: self.agent_id.clone(),
                tool: tool.to_owned(),
                path: path.map(|p| p.to_string_lossy().into_owned()),
                state: if running {
                    ActivityState::Running
                } else {
                    ActivityState::Done
                },
            };
            let (lock, cvar) = &*self.shared;
            if let Ok(mut guard) = lock.lock() {
                if guard.hello.is_none() {
                    guard.hello = Some(self.build_hello("", ""));
                    guard.hello_dirty = true;
                }
                if guard.pending_activities.len() >= MAX_PENDING_ACTIVITIES {
                    guard.pending_activities.remove(0);
                }
                guard.pending_activities.push(message);
                cvar.notify_all();
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (tool, path, running);
        }
    }
}

#[cfg(all(unix, feature = "mcp"))]
impl Drop for DesktopBridgeClient {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.shutdown = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(all(unix, feature = "mcp"))]
struct PendingBatch {
    has_identity: bool,
    hello: Option<WireMessage>,
    activities: Vec<WireMessage>,
}

#[cfg(all(unix, feature = "mcp"))]
fn take_pending_batch(
    connected: bool,
    retry_interval: Duration,
    shared: &(Mutex<SharedBridgeState>, Condvar),
) -> Option<PendingBatch> {
    let (lock, cvar) = shared;
    let mut guard = lock.lock().ok()?;
    if guard.shutdown {
        return None;
    }
    if !connected && guard.hello.is_none() && guard.pending_activities.is_empty() {
        guard = cvar.wait_timeout(guard, retry_interval).ok()?.0;
        if guard.shutdown {
            return None;
        }
    }
    let has_identity = guard.hello.is_some() || !guard.pending_activities.is_empty();
    let hello = (guard.hello_dirty || (!connected && guard.hello.is_some()))
        .then(|| guard.hello.clone())
        .flatten();
    let activities = if connected || has_identity {
        std::mem::take(&mut guard.pending_activities)
    } else {
        Vec::new()
    };
    if connected {
        guard.hello_dirty = false;
    }
    Some(PendingBatch {
        has_identity,
        hello,
        activities,
    })
}

#[cfg(all(unix, feature = "mcp"))]
fn wait_until_activity_or_retry(
    retry_interval: Duration,
    shared: &(Mutex<SharedBridgeState>, Condvar),
    ignore_pending: bool,
) -> bool {
    let (lock, cvar) = shared;
    let Ok(guard) = lock.lock() else {
        return false;
    };
    if guard.shutdown {
        return false;
    }
    if !ignore_pending && (guard.hello_dirty || !guard.pending_activities.is_empty()) {
        return true;
    }
    let _ = cvar.wait_timeout(guard, retry_interval);
    true
}

#[cfg(all(unix, feature = "mcp"))]
fn flush_batch(stream: &mut UnixStream, batch: &PendingBatch) -> bool {
    if let Some(hello) = &batch.hello
        && write_line(stream, hello).is_err()
    {
        return false;
    }
    for message in &batch.activities {
        if write_line(stream, message).is_err() {
            return false;
        }
    }
    true
}

#[cfg(all(unix, feature = "mcp"))]
fn run_client_loop(
    socket_path: &Path,
    retry_interval: Duration,
    shared: &(Mutex<SharedBridgeState>, Condvar),
) {
    let mut stream: Option<UnixStream> = None;

    while let Some(batch) = take_pending_batch(stream.is_some(), retry_interval, shared) {
        if stream.is_none() && batch.has_identity {
            if let Ok(connected) = connect_verified(socket_path, PERSISTENT_WRITE_TIMEOUT) {
                stream = Some(connected);
                if let Ok(mut guard) = shared.0.lock()
                    && guard.hello == batch.hello
                {
                    guard.hello_dirty = false;
                }
            } else {
                if !wait_until_activity_or_retry(retry_interval, shared, true) {
                    return;
                }
                continue;
            }
        }

        if let Some(active) = stream.as_mut()
            && !flush_batch(active, &batch)
        {
            stream = None;
            if !wait_until_activity_or_retry(retry_interval, shared, true) {
                return;
            }
            continue;
        }

        if !wait_until_activity_or_retry(retry_interval, shared, false) {
            return;
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::io::{self, BufRead as _, BufReader};
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    #[cfg(feature = "mcp")]
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use serde_json::Value;

    use super::{
        AGENT_SOCKET_ENV, ActivityState, WireMessage, notify_file_written_at, socket_path_with,
        verify_connect_target,
    };

    const TEST_IO_TIMEOUT: Duration = Duration::from_secs(5);
    const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(10);

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn accept_with_timeout(listener: &UnixListener, timeout: Duration) -> io::Result<UnixStream> {
        listener.set_nonblocking(true)?;
        let deadline = Instant::now() + timeout;
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    stream.set_read_timeout(Some(timeout))?;
                    return Ok(stream);
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!("timed out waiting for bridge connection after {timeout:?}"),
                        ));
                    }
                    std::thread::sleep(ACCEPT_POLL_INTERVAL);
                }
                Err(err) => return Err(err),
            }
        }
    }

    fn private_temp_dir(label: &str) -> Result<PathBuf, Box<dyn Error>> {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "foffice-cli-bridge-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(dir)
    }

    #[cfg(feature = "mcp")]
    fn read_json_lines_with_timeout(
        listener: &UnixListener,
        timeout: Duration,
        on_line: Option<&mpsc::Sender<Value>>,
    ) -> Result<Vec<Value>, Box<dyn Error + Send + Sync>> {
        let stream = accept_with_timeout(listener, timeout)?;
        let mut lines = Vec::new();
        let mut reader = BufReader::new(stream);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                break;
            }
            let value = serde_json::from_str::<Value>(line.trim())?;
            if let Some(tx) = on_line {
                let _ = tx.send(value.clone());
            }
            lines.push(value);
        }
        Ok(lines)
    }

    #[cfg(feature = "mcp")]
    fn wait_for_field(
        rx: &mpsc::Receiver<Value>,
        label: &str,
        key: &str,
        expected: &str,
    ) -> Result<(), Box<dyn Error>> {
        let value = rx
            .recv_timeout(TEST_IO_TIMEOUT)
            .map_err(|err| format!("timed out waiting for {label}: {err}"))?;
        assert_eq!(
            value.get(key).and_then(Value::as_str),
            Some(expected),
            "unexpected {label}: {value}"
        );
        Ok(())
    }

    #[test]
    fn socket_path_matches_desktop_conventions_on_linux_and_macos() {
        use super::socket_path_for_channel;
        use crate::channel::Channel;

        let tmp = Path::new("/tmp");
        assert_eq!(
            socket_path_with(false, Some(1000), tmp, |k| {
                (k == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned())
            }),
            PathBuf::from("/run/user/1000/f-office/agent.sock")
        );
        assert_eq!(
            socket_path_with(true, Some(501), tmp, |k| {
                (k == "HOME").then(|| "/Users/alice".to_owned())
            }),
            PathBuf::from("/Users/alice/Library/Application Support/F-Office/agent.sock")
        );
        assert_eq!(
            socket_path_with(false, Some(1000), tmp, |_| None),
            PathBuf::from("/tmp/f-office-uid-1000/agent.sock")
        );
        assert_eq!(
            socket_path_with(false, Some(1000), tmp, |k| {
                (k == AGENT_SOCKET_ENV).then(|| "/tmp/override.sock".to_owned())
            }),
            PathBuf::from("/tmp/override.sock")
        );

        // Preview channel sockets are completely isolated from Stable on Linux, macOS, and fallback.
        assert_eq!(
            socket_path_for_channel(Channel::Preview, false, Some(1000), tmp, |k| {
                (k == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned())
            }),
            PathBuf::from("/run/user/1000/f-office-preview/agent.sock")
        );
        assert_eq!(
            socket_path_for_channel(Channel::Preview, true, Some(501), tmp, |k| {
                (k == "HOME").then(|| "/Users/alice".to_owned())
            }),
            PathBuf::from("/Users/alice/Library/Application Support/F-Office Preview/agent.sock")
        );
        assert_eq!(
            socket_path_for_channel(Channel::Preview, false, Some(1000), tmp, |_| None),
            PathBuf::from("/tmp/f-office-preview-uid-1000/agent.sock")
        );
    }

    #[test]
    fn one_shot_notify_pings_verified_socket_and_ignores_insecure_or_absent_sockets()
    -> Result<(), Box<dyn Error>> {
        let dir = private_temp_dir("oneshot")?;
        let sock = dir.join("agent.sock");
        let target = dir.join("doc.docx");
        fs::write(&target, b"dummy")?;

        // Absent socket is a silent no-op.
        notify_file_written_at(&sock, "edit", &target);

        // Live 0700/0600 socket receives the JSON-line Activity::Done ping.
        let listener = UnixListener::bind(&sock)?;
        fs::set_permissions(&sock, fs::Permissions::from_mode(0o600))?;

        let accept = std::thread::spawn(move || -> std::io::Result<String> {
            let stream = accept_with_timeout(&listener, TEST_IO_TIMEOUT)?;
            let mut line = String::new();
            let mut reader = BufReader::new(stream);
            reader.read_line(&mut line)?;
            Ok(line)
        });

        notify_file_written_at(&sock, "edit", &target);
        let line = accept
            .join()
            .map_err(|_| std::io::Error::other("accept thread failed"))??;
        let msg: Value = serde_json::from_str(line.trim())?;
        assert_eq!(msg["type"], "activity");
        assert_eq!(msg["tool"], "edit");
        assert_eq!(msg["state"], "done");
        let canonical = fs::canonicalize(&target)?;
        assert_eq!(
            msg["path"].as_str(),
            Some(canonical.to_string_lossy().as_ref())
        );

        // Non-0700 directory (0755) is refused silently.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))?;
        let listener2 = UnixListener::bind(dir.join("agent2.sock"))?;
        listener2.set_nonblocking(true)?;
        notify_file_written_at(&dir.join("agent2.sock"), "redline", &target);
        assert!(listener2.accept().is_err(), "must refuse non-0700 dir");

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn persistent_client_attaches_when_gui_starts_later_and_closes_cleanly_on_drop()
    -> Result<(), Box<dyn Error>> {
        use super::DesktopBridgeClient;

        let dir = private_temp_dir("late-gui")?;
        let sock = dir.join("agent.sock");

        // Start client while GUI is still closed.
        let client = DesktopBridgeClient::spawn(sock.clone(), Duration::from_millis(30));
        client.on_initialize("claude-code", "2.1.0");
        std::thread::sleep(Duration::from_millis(50));

        // Now GUI binds socket -> client auto-attaches and sends Hello, then Activity, then EOF.
        let listener = UnixListener::bind(&sock)?;
        fs::set_permissions(&sock, fs::Permissions::from_mode(0o600))?;
        let (line_tx, line_rx) = mpsc::channel();
        let reader_thread = std::thread::spawn(move || {
            read_json_lines_with_timeout(&listener, TEST_IO_TIMEOUT, Some(&line_tx))
        });

        // Wait for the client to actually attach and send Hello before sending activity.
        wait_for_field(&line_rx, "hello", "type", "hello")?;
        client.on_activity("edit", Some(Path::new("/tmp/a.docx")), true);
        wait_for_field(&line_rx, "running activity", "state", "running")?;
        client.on_activity("edit", Some(Path::new("/tmp/a.docx")), false);
        wait_for_field(&line_rx, "done activity", "state", "done")?;
        drop(client);

        let lines = reader_thread
            .join()
            .map_err(|_| std::io::Error::other("reader thread failed"))?
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        assert!(
            lines.len() >= 3,
            "expected hello + running + done, got {lines:?}"
        );
        assert_eq!(
            lines.first().map(|v| &v["type"]),
            Some(&Value::from("hello"))
        );
        assert_eq!(
            lines.first().map(|v| &v["name"]),
            Some(&Value::from("claude-code"))
        );
        assert_eq!(
            lines.get(1).map(|v| (&v["tool"], &v["state"])),
            Some((&Value::from("edit"), &Value::from("running")))
        );
        assert_eq!(
            lines.get(2).map(|v| (&v["tool"], &v["state"])),
            Some((&Value::from("edit"), &Value::from("done")))
        );

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn activity_without_init_seeds_default_hello_and_initialize_is_idempotent_until_changed()
    -> Result<(), Box<dyn Error>> {
        use super::DesktopBridgeClient;

        let dir = private_temp_dir("fallback-upgrade")?;
        let sock = dir.join("agent.sock");
        let listener = UnixListener::bind(&sock)?;
        fs::set_permissions(&sock, fs::Permissions::from_mode(0o600))?;
        let (line_tx, line_rx) = mpsc::channel();
        let reader_thread = std::thread::spawn(move || {
            read_json_lines_with_timeout(&listener, TEST_IO_TIMEOUT, Some(&line_tx))
        });

        let client = DesktopBridgeClient::spawn(sock, Duration::from_millis(20));
        // Activity with no prior initialize seeds fallback "MCP Agent" Hello first.
        client.on_activity("new", Some(Path::new("/tmp/a.docx")), true);
        wait_for_field(&line_rx, "fallback hello", "type", "hello")?;
        wait_for_field(&line_rx, "running activity", "state", "running")?;
        // Calling ensure_default_identity after identity exists does not emit another Hello.
        client.ensure_default_identity();
        // Real clientInfo upgrades the fallback identity once; repeating it is idempotent.
        client.on_initialize("claude-code", "2.1.76");
        wait_for_field(&line_rx, "upgraded hello", "name", "claude-code")?;
        client.on_initialize("claude-code", "2.1.76");
        client.on_activity("new", Some(Path::new("/tmp/a.docx")), false);
        wait_for_field(&line_rx, "done activity", "state", "done")?;
        drop(client);

        let lines = reader_thread
            .join()
            .map_err(|_| std::io::Error::other("reader thread failed"))?
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        let hellos: Vec<&Value> = lines.iter().filter(|v| v["type"] == "hello").collect();
        assert_eq!(
            hellos.len(),
            2,
            "expected fallback + upgraded hello: {lines:?}"
        );
        assert_eq!(
            lines
                .first()
                .map(|v| (&v["type"], &v["name"], &v["version"])),
            Some((
                &Value::from("hello"),
                &Value::from("MCP Agent"),
                &Value::from("")
            ))
        );
        assert_eq!(
            lines.get(1).map(|v| (&v["type"], &v["state"])),
            Some((&Value::from("activity"), &Value::from("running")))
        );
        assert_eq!(
            lines
                .get(2)
                .map(|v| (&v["type"], &v["name"], &v["version"])),
            Some((
                &Value::from("hello"),
                &Value::from("claude-code"),
                &Value::from("2.1.76")
            ))
        );
        assert_eq!(
            lines.get(3).map(|v| (&v["type"], &v["state"])),
            Some((&Value::from("activity"), &Value::from("done")))
        );

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[cfg(feature = "mcp")]
    #[test]
    fn test_reader_times_out_when_client_never_connects() -> Result<(), Box<dyn Error>> {
        let dir = private_temp_dir("never-connects")?;
        let sock = dir.join("agent.sock");
        let listener = UnixListener::bind(&sock)?;
        let started = Instant::now();
        let err = read_json_lines_with_timeout(&listener, Duration::from_millis(200), None)
            .expect_err("expected accept timeout when no client connects");
        let elapsed = started.elapsed();
        assert!(
            err.to_string().contains("timed out"),
            "unexpected timeout error: {err}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "accept timeout took too long: {elapsed:?}"
        );
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn wire_json_contract_matches_desktop_agent_ipc() -> Result<(), Box<dyn Error>> {
        #[cfg(feature = "mcp")]
        {
            let hello = WireMessage::Hello {
                agent_id: "mcp-1".to_owned(),
                name: "local-agent".to_owned(),
                version: "1.0.0".to_owned(),
                pid: 4242,
            };
            assert_eq!(
                serde_json::to_string(&hello)?,
                r#"{"type":"hello","agent_id":"mcp-1","name":"local-agent","version":"1.0.0","pid":4242}"#
            );
            let running = WireMessage::Activity {
                agent_id: "mcp-1".to_owned(),
                tool: "edit".to_owned(),
                path: Some("/tmp/a.docx".to_owned()),
                state: ActivityState::Running,
            };
            assert_eq!(
                serde_json::to_string(&running)?,
                r#"{"type":"activity","agent_id":"mcp-1","tool":"edit","path":"/tmp/a.docx","state":"running"}"#
            );
        }
        let done = WireMessage::Activity {
            agent_id: "cli-7".to_owned(),
            tool: "redline".to_owned(),
            path: None,
            state: ActivityState::Done,
        };
        assert_eq!(
            serde_json::to_string(&done)?,
            r#"{"type":"activity","agent_id":"cli-7","tool":"redline","path":null,"state":"done"}"#
        );

        let dir = private_temp_dir("uid-check")?;
        let sock = dir.join("agent.sock");
        let _listener = UnixListener::bind(&sock)?;
        let foreign_uid = super::current_uid_hint().unwrap_or(0).wrapping_add(1);
        assert_eq!(
            verify_connect_target(&sock, foreign_uid)
                .err()
                .map(|err| err.kind()),
            Some(std::io::ErrorKind::PermissionDenied)
        );
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
