//! User-only local Unix domain socket server bridging `foffice mcp` (and one-shot `foffice edit`
//! / `foffice redline` pings) into the running F-Office desktop GUI on both Linux and macOS.
//!
//! Security model (zero daemon, zero password, local user only — shared with [`super::ipc`] via
//! [`super::local_socket`]):
//! - Socket lives inside a strictly `0700` user-owned directory (`$XDG_RUNTIME_DIR/f-office` on
//!   Linux, `~/Library/Application Support/F-Office` on macOS, or a `0700` uid-scoped fallback in
//!   `std::env::temp_dir()`). Symlinks and foreign-owned directories are always refused.
//! - Socket file is chmod `0600` (errors propagated).
//! - Every accepted connection is verified via kernel peer credentials (`SO_PEERCRED` on Linux,
//!   `getpeereid` on macOS/BSD) and rejected immediately if `peer_uid != geteuid()`.
//!
//! Wire protocol (newline-delimited JSON on one persistent stream per MCP client, or a one-shot
//! `Activity { state: "done" }` ping from `foffice edit` / `foffice redline`):
//! - `{"type":"hello","agent_id":"...","name":"...","version":"...","pid":1234}`
//! - `{"type":"activity","agent_id":"...","tool":"edit","path":"/abs/a.docx","state":"running"|"done"}`
//! - Stream EOF removes a previously registered agent instantaneously (zero ghost agents).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::io::{self, BufReader};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(unix)]
use futures::channel::mpsc;
use serde::{Deserialize, Serialize};

use super::DesktopOs;
use super::local_socket;
#[cfg(unix)]
use super::local_socket::{LocalSocketServer, read_bounded_line};
use crate::channel::Channel;

pub use super::local_socket::{check_peer_uid, current_euid};
#[cfg(unix)]
pub use super::local_socket::{ensure_private_socket_dir, peer_uid_of, verify_peer_uid};

/// Optional environment variable overriding the default agent bridge socket path (used by tests).
pub const AGENT_SOCKET_ENV: &str = "F_OFFICE_AGENT_SOCKET";

/// Maximum single wire JSON line length (16 KiB) to bound memory per connection.
#[cfg(unix)]
const MAX_AGENT_LINE_BYTES: usize = 16 * 1024;

/// Lifecycle state of an MCP/CLI tool call reported over the agent bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentActivityState {
    Running,
    Done,
}

/// Wire message sent by `foffice mcp` or `foffice edit`/`redline` over `agent.sock`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentWireMessage {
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
        state: AgentActivityState,
    },
}

/// Event delivered from [`AgentBridgeServer`] to the GPUI desktop foreground loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentBridgeEvent {
    Connected {
        agent_id: String,
        name: String,
        version: String,
        pid: u32,
    },
    Activity {
        agent_id: String,
        tool: String,
        path: Option<String>,
        state: AgentActivityState,
    },
    Disconnected {
        agent_id: String,
    },
}

/// Computes the agent bridge socket path for `os`, `euid`, `temp_dir`, and environment lookup `env`.
#[must_use]
pub fn socket_path_for(
    os: DesktopOs,
    euid: u32,
    temp_dir: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    if let Some(override_path) = env(AGENT_SOCKET_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(override_path);
    }
    local_socket::socket_dir_for(os, euid, temp_dir, env).join("agent.sock")
}

/// Default agent bridge socket path for the current user and platform.
#[must_use]
pub fn default_socket_path() -> PathBuf {
    socket_path_for(
        DesktopOs::current(),
        current_euid(),
        &std::env::temp_dir(),
        |k| std::env::var(k).ok(),
    )
}

/// Resolves the `foffice` CLI command for copyable MCP and terminal setup snippets:
/// 1. If `foffice` is found on `PATH`, returns `"foffice"`.
/// 2. Else if a sibling `foffice` binary exists next to `std::env::current_exe()` (for example
///    `/Applications/F-Office.app/Contents/MacOS/foffice`), returns that path.
/// 3. Otherwise defaults cleanly to `"foffice"`.
#[must_use]
pub fn resolve_foffice_command() -> String {
    resolve_foffice_command_with(
        std::env::var_os("PATH").as_deref(),
        std::env::current_exe().ok().as_deref(),
    )
}

/// Deterministic helper for [`resolve_foffice_command`] scoped to `channel`.
///
/// On `preview`, prefers a sibling bundled `foffice` next to `current_exe` (for example inside
/// `F-Office Preview.app/Contents/MacOS/foffice`) before checking `PATH` for `foffice-preview`
/// so preview Connect Agent snippets never route into a co-installed Stable `foffice` on `PATH`.
#[must_use]
pub fn resolve_foffice_command_for_channel(
    channel: Channel,
    path_env: Option<&OsStr>,
    current_exe: Option<&Path>,
) -> String {
    let meta = channel.meta();
    let path_bin_name = if cfg!(windows) {
        meta.windows_cli_executable
    } else if channel.is_preview() {
        Path::new(meta.linux_cli_bin)
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("foffice-preview")
    } else {
        "foffice"
    };
    let sibling_bin_name = if cfg!(windows) {
        meta.windows_cli_executable
    } else {
        meta.macos_cli_executable
    };

    if channel.is_preview()
        && let Some(sibling) = current_exe
            .and_then(Path::parent)
            .map(|dir| dir.join(sibling_bin_name))
        && is_executable_file(&sibling)
    {
        return sibling.to_string_lossy().into_owned();
    }

    if let Some(paths) = path_env {
        for dir in std::env::split_paths(paths) {
            let candidate = dir.join(path_bin_name);
            if is_executable_file(&candidate) {
                return path_bin_name.to_owned();
            }
        }
    }
    if let Some(sibling) = current_exe
        .and_then(Path::parent)
        .map(|dir| dir.join(sibling_bin_name))
        && is_executable_file(&sibling)
    {
        return sibling.to_string_lossy().into_owned();
    }
    path_bin_name.to_owned()
}

/// Deterministic helper for [`resolve_foffice_command`].
#[must_use]
pub fn resolve_foffice_command_with(
    path_env: Option<&OsStr>,
    current_exe: Option<&Path>,
) -> String {
    resolve_foffice_command_for_channel(Channel::CURRENT, path_env, current_exe)
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        meta.is_file() && (meta.mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// Background user-only Unix socket server owned by the desktop GUI process.
///
/// Enforces a `0700` owner-verified directory, `0600` socket permissions, safe owned-socket
/// cleanup, and kernel peer-UID verification via [`LocalSocketServer`].
#[cfg(unix)]
pub struct AgentBridgeServer {
    server: LocalSocketServer,
}

#[cfg(unix)]
impl AgentBridgeServer {
    /// Binds `socket_path` inside a verified `0700` user-owned directory, sets socket permissions
    /// to `0600`, verifies kernel peer UID on every accepted connection, and streams live agent
    /// connect/activity/disconnect events over the returned unbounded channel.
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if the parent directory fails security checks or cannot be created,
    /// or if the Unix socket cannot be bound.
    pub fn bind(
        socket_path: PathBuf,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<AgentBridgeEvent>)> {
        let (tx, rx) = mpsc::unbounded();
        let server =
            LocalSocketServer::bind(socket_path, "f-office-agent-ipc", move |stream, stop| {
                let conn_tx = tx.clone();
                let _ = std::thread::Builder::new()
                    .name("f-office-agent-conn".to_owned())
                    .spawn(move || handle_agent_connection(stream, conn_tx, stop));
            })?;
        Ok((Self { server }, rx))
    }

    /// Socket path this server is bound to.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        self.server.socket_path()
    }
}

#[cfg(unix)]
fn handle_agent_connection(
    stream: UnixStream,
    tx: mpsc::UnboundedSender<AgentBridgeEvent>,
    stopped: Arc<AtomicBool>,
) {
    struct DisconnectGuard {
        registered_agent_id: Option<String>,
        tx: mpsc::UnboundedSender<AgentBridgeEvent>,
    }
    impl Drop for DisconnectGuard {
        fn drop(&mut self) {
            if let Some(agent_id) = self.registered_agent_id.take() {
                let _ = self
                    .tx
                    .unbounded_send(AgentBridgeEvent::Disconnected { agent_id });
            }
        }
    }

    let mut guard = DisconnectGuard {
        registered_agent_id: None,
        tx: tx.clone(),
    };
    let mut reader = BufReader::new(stream);
    let mut line = Vec::with_capacity(256);

    loop {
        if stopped.load(Ordering::Relaxed) {
            break;
        }
        line.clear();
        match read_bounded_line(&mut reader, &mut line, MAX_AGENT_LINE_BYTES) {
            Ok(0) => break,
            Ok(_) => {
                let Ok(message) = serde_json::from_slice::<AgentWireMessage>(&line) else {
                    continue;
                };
                match message {
                    AgentWireMessage::Hello {
                        agent_id,
                        name,
                        version,
                        pid,
                    } => {
                        if agent_id.is_empty() {
                            continue;
                        }
                        guard.registered_agent_id = Some(agent_id.clone());
                        if tx
                            .unbounded_send(AgentBridgeEvent::Connected {
                                agent_id,
                                name,
                                version,
                                pid,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    AgentWireMessage::Activity {
                        agent_id,
                        tool,
                        path,
                        state,
                    } => {
                        if agent_id.is_empty() {
                            continue;
                        }
                        if tx
                            .unbounded_send(AgentBridgeEvent::Activity {
                                agent_id,
                                tool,
                                path,
                                state,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    #[cfg(unix)]
    use super::resolve_foffice_command_with;
    use super::{DesktopOs, check_peer_uid, socket_path_for};

    #[test]
    fn socket_path_follows_platform_conventions_and_env_override() {
        let tmp = Path::new("/tmp");
        assert_eq!(
            socket_path_for(DesktopOs::Unix, 1000, tmp, |k| {
                (k == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".to_owned())
            }),
            PathBuf::from("/run/user/1000/f-office/agent.sock")
        );
        assert_eq!(
            socket_path_for(DesktopOs::MacOs, 501, tmp, |k| {
                (k == "HOME").then(|| "/Users/alice".to_owned())
            }),
            PathBuf::from("/Users/alice/Library/Application Support/F-Office/agent.sock")
        );
        assert_eq!(
            socket_path_for(DesktopOs::Unix, 1000, tmp, |_| None),
            PathBuf::from("/tmp/f-office-uid-1000/agent.sock")
        );
        assert_eq!(
            socket_path_for(DesktopOs::MacOs, 501, tmp, |k| {
                (k == "F_OFFICE_AGENT_SOCKET").then(|| "/tmp/custom.sock".to_owned())
            }),
            PathBuf::from("/tmp/custom.sock")
        );
    }

    #[test]
    fn peer_uid_check_accepts_same_uid_and_rejects_foreign_uid() {
        assert!(check_peer_uid(1000, 1000).is_ok());
        assert!(check_peer_uid(1001, 1000).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn foffice_command_prefers_path_then_sibling_then_default() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;
        use std::sync::atomic::{AtomicU64, Ordering};

        static ID: AtomicU64 = AtomicU64::new(1);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("f-office-resolve-cmd-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let path_dir = root.join("path-bin");
        let app_dir = root.join("F-Office.app/Contents/MacOS");
        let libexec_dir = root.join("usr/libexec");
        fs::create_dir_all(&path_dir).expect("create path_dir");
        fs::create_dir_all(&app_dir).expect("create app_dir");
        fs::create_dir_all(&libexec_dir).expect("create libexec_dir");
        let macos_gui = app_dir.join("f-office-desktop");
        let linux_gui = libexec_dir.join("f-office-desktop");
        fs::write(&macos_gui, b"#!/bin/sh\n").expect("write macos gui");
        fs::write(&linux_gui, b"#!/bin/sh\n").expect("write linux gui");

        // 1. Neither PATH nor sibling has `foffice` -> defaults cleanly to `"foffice"`.
        assert_eq!(
            resolve_foffice_command_with(Some(path_dir.as_os_str()), Some(&macos_gui)),
            "foffice"
        );
        assert_eq!(
            resolve_foffice_command_with(Some(path_dir.as_os_str()), Some(&linux_gui)),
            "foffice"
        );

        // 2. Sibling `foffice` next to macOS `Contents/MacOS/f-office-desktop` -> full sibling path.
        let sibling = app_dir.join("foffice");
        fs::write(&sibling, b"#!/bin/sh\n").expect("write sibling");
        fs::set_permissions(&sibling, fs::Permissions::from_mode(0o755)).expect("chmod");
        assert_eq!(
            resolve_foffice_command_with(Some(path_dir.as_os_str()), Some(&macos_gui)),
            sibling.to_string_lossy()
        );

        // 3. `foffice` on PATH -> prefers bare `"foffice"` for both macOS and Linux libexec installs.
        let on_path = path_dir.join("foffice");
        fs::write(&on_path, b"#!/bin/sh\n").expect("write on_path");
        fs::set_permissions(&on_path, fs::Permissions::from_mode(0o755)).expect("chmod");
        assert_eq!(
            resolve_foffice_command_with(Some(OsStr::new(&path_dir)), Some(&macos_gui)),
            "foffice"
        );
        assert_eq!(
            resolve_foffice_command_with(Some(OsStr::new(&path_dir)), Some(&linux_gui)),
            "foffice"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn socket_dir_enforces_0700_rejects_symlinks_and_socket_is_0600() {
        use std::fs;
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
        use std::os::unix::net::UnixStream;
        use std::sync::atomic::{AtomicU64, Ordering};

        use super::{AgentBridgeServer, current_euid, ensure_private_socket_dir, verify_peer_uid};

        static ID: AtomicU64 = AtomicU64::new(1);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("f-office-agent-sec-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create root");

        // 1. Symlink directory is rejected.
        let real_target = root.join("real");
        fs::create_dir_all(&real_target).expect("create target");
        let link_dir = root.join("symlinked");
        symlink(&real_target, &link_dir).expect("create symlink");
        let err = ensure_private_socket_dir(&link_dir, current_euid())
            .expect_err("symlink directory must be rejected");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        // 2. Foreign UID check fails cleanly.
        let own_dir = root.join("owned");
        fs::create_dir_all(&own_dir).expect("create own_dir");
        let foreign_uid = current_euid().wrapping_add(1);
        let err = ensure_private_socket_dir(&own_dir, foreign_uid)
            .expect_err("foreign-owned directory must be rejected");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        // 3. Binding tightens dir to 0700 and socket to 0600, and peer UID verifies cleanly.
        fs::set_permissions(&own_dir, fs::Permissions::from_mode(0o755)).expect("set 0755");
        let sock = own_dir.join("agent.sock");
        let (server, _rx) = AgentBridgeServer::bind(sock.clone()).expect("bind server");
        let dir_mode = fs::symlink_metadata(&own_dir).expect("stat dir").mode() & 0o777;
        let sock_mode = fs::symlink_metadata(&sock).expect("stat sock").mode() & 0o777;
        assert_eq!(
            dir_mode, 0o700,
            "socket directory must be tightened to 0700"
        );
        assert_eq!(sock_mode, 0o600, "socket file must be 0600");

        let client = UnixStream::connect(&sock).expect("connect");
        assert_eq!(verify_peer_uid(&client).expect("peer uid"), current_euid());

        drop(client);
        drop(server);
        assert!(!sock.exists(), "socket file must be removed on drop");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn server_streams_hello_activity_oneshot_and_disconnect_eof() {
        use std::fs;
        use std::io::Write as _;
        use std::os::unix::net::UnixStream;
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{Duration, Instant};

        use super::{AgentActivityState, AgentBridgeEvent, AgentBridgeServer, AgentWireMessage};

        static ID: AtomicU64 = AtomicU64::new(1);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("f-office-agent-live-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let sock = dir.join("agent.sock");

        fn recv_until(
            rx: &mut futures::channel::mpsc::UnboundedReceiver<AgentBridgeEvent>,
            timeout: Duration,
        ) -> Option<AgentBridgeEvent> {
            let deadline = Instant::now() + timeout;
            loop {
                if let Ok(event) = rx.try_recv() {
                    return Some(event);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        let (server, mut rx) = AgentBridgeServer::bind(sock.clone()).expect("bind server");

        // 1. Persistent MCP client sends Hello + Activity Running + Activity Done + EOF.
        let mut mcp = UnixStream::connect(&sock).expect("connect mcp");
        for msg in [
            AgentWireMessage::Hello {
                agent_id: "mcp-1".to_owned(),
                name: "local-agent".to_owned(),
                version: "2.1.0".to_owned(),
                pid: 4242,
            },
            AgentWireMessage::Activity {
                agent_id: "mcp-1".to_owned(),
                tool: "edit".to_owned(),
                path: Some("/tmp/contract.docx".to_owned()),
                state: AgentActivityState::Running,
            },
            AgentWireMessage::Activity {
                agent_id: "mcp-1".to_owned(),
                tool: "edit".to_owned(),
                path: Some("/tmp/contract.docx".to_owned()),
                state: AgentActivityState::Done,
            },
        ] {
            let mut line = serde_json::to_string(&msg).expect("json");
            line.push('\n');
            mcp.write_all(line.as_bytes()).expect("write");
            mcp.flush().expect("flush");
        }

        assert_eq!(
            recv_until(&mut rx, Duration::from_secs(2)),
            Some(AgentBridgeEvent::Connected {
                agent_id: "mcp-1".to_owned(),
                name: "local-agent".to_owned(),
                version: "2.1.0".to_owned(),
                pid: 4242,
            })
        );
        assert_eq!(
            recv_until(&mut rx, Duration::from_secs(2)),
            Some(AgentBridgeEvent::Activity {
                agent_id: "mcp-1".to_owned(),
                tool: "edit".to_owned(),
                path: Some("/tmp/contract.docx".to_owned()),
                state: AgentActivityState::Running,
            })
        );
        assert_eq!(
            recv_until(&mut rx, Duration::from_secs(2)),
            Some(AgentBridgeEvent::Activity {
                agent_id: "mcp-1".to_owned(),
                tool: "edit".to_owned(),
                path: Some("/tmp/contract.docx".to_owned()),
                state: AgentActivityState::Done,
            })
        );

        drop(mcp);
        assert_eq!(
            recv_until(&mut rx, Duration::from_secs(2)),
            Some(AgentBridgeEvent::Disconnected {
                agent_id: "mcp-1".to_owned(),
            })
        );

        // 2. One-shot CLI ping (Activity without Hello) delivers Activity::Done and no phantom
        //    Disconnected event.
        {
            let mut cli = UnixStream::connect(&sock).expect("connect cli");
            let mut line = serde_json::to_string(&AgentWireMessage::Activity {
                agent_id: "cli-99".to_owned(),
                tool: "redline".to_owned(),
                path: Some("/tmp/redline.docx".to_owned()),
                state: AgentActivityState::Done,
            })
            .expect("json");
            line.push('\n');
            cli.write_all(line.as_bytes()).expect("write cli");
            cli.flush().expect("flush cli");
        }
        assert_eq!(
            recv_until(&mut rx, Duration::from_secs(2)),
            Some(AgentBridgeEvent::Activity {
                agent_id: "cli-99".to_owned(),
                tool: "redline".to_owned(),
                path: Some("/tmp/redline.docx".to_owned()),
                state: AgentActivityState::Done,
            })
        );
        assert_eq!(recv_until(&mut rx, Duration::from_millis(80)), None);

        drop(server);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wire_json_contract_parses_canonical_cli_frames() {
        use super::{AgentActivityState, AgentWireMessage};

        // Mirrors the exact serialized JSON frames pinned in
        // `crates/f-office-cli/src/desktop_bridge.rs::tests::wire_json_contract_matches_desktop_agent_ipc`.
        let hello: AgentWireMessage = serde_json::from_str(
            r#"{"type":"hello","agent_id":"mcp-1","name":"local-agent","version":"1.0.0","pid":4242}"#,
        )
        .expect("parse hello");
        assert_eq!(
            hello,
            AgentWireMessage::Hello {
                agent_id: "mcp-1".to_owned(),
                name: "local-agent".to_owned(),
                version: "1.0.0".to_owned(),
                pid: 4242,
            }
        );

        let running: AgentWireMessage = serde_json::from_str(
            r#"{"type":"activity","agent_id":"mcp-1","tool":"edit","path":"/tmp/a.docx","state":"running"}"#,
        )
        .expect("parse activity running");
        assert_eq!(
            running,
            AgentWireMessage::Activity {
                agent_id: "mcp-1".to_owned(),
                tool: "edit".to_owned(),
                path: Some("/tmp/a.docx".to_owned()),
                state: AgentActivityState::Running,
            }
        );

        let done: AgentWireMessage = serde_json::from_str(
            r#"{"type":"activity","agent_id":"cli-7","tool":"redline","path":null,"state":"done"}"#,
        )
        .expect("parse activity done");
        assert_eq!(
            done,
            AgentWireMessage::Activity {
                agent_id: "cli-7".to_owned(),
                tool: "redline".to_owned(),
                path: None,
                state: AgentActivityState::Done,
            }
        );
    }
}
