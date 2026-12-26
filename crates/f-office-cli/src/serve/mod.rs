//! Local live server (`foffice serve`) and ergonomic launcher (`foffice open`).

pub(crate) mod discovery;
pub(crate) mod docs_pool;
pub(crate) mod error;
pub(crate) mod inspect;
pub(crate) mod lru_cache;
pub(crate) mod mcp_bridge;
pub(crate) mod mcp_proxy;
pub(crate) mod patch;
pub(crate) mod routes;
pub(crate) mod security;
pub(crate) mod sessions;
pub(crate) mod state;
pub(crate) mod ui_assets;
pub(crate) mod watcher;

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::args::{LinkArgs, OpenArgs, ServeArgs};
use crate::context::Context;
use crate::failure::{ErrorKind, Failure};
use crate::output::{Format, Out};

use discovery::{
    DEFAULT_PORT, PROTOCOL_VERSION, ProbeResult, ServerRecord, SessionGuard, now_rfc3339,
    open_in_browser, post_json, probe_session, resolve_session_name, session_dir,
    session_state_dir, spawn_detached_serve, undo_cache_root, wait_for_server,
};
use docs_pool::DocPool;
use routes::{HttpState, build_router};
use security::{BOOTSTRAP_TTL_SECS, SecurityContext};
use sessions::BROWSER_SESSIONS_FILENAME;
use state::{AppState, ServerMeta, StateStore};

/// Reply printed by `foffice link`.
#[derive(Debug, Serialize)]
struct LinkCommandReply {
    url: String,
    session: String,
    expires_in_seconds: u64,
}

/// Reply printed by `foffice open`.
#[derive(Debug, Serialize)]
struct OpenCommandReply {
    url: String,
    mcp_url: String,
    session: String,
    opened: Vec<String>,
    folders: Vec<String>,
    reused_server: bool,
}

/// Runs `foffice serve`.
///
/// # Errors
///
/// Returns a failure when bind address/allow rules fail, session lock is held, or I/O fails.
pub(crate) fn run_serve(
    args: &ServeArgs,
    context: Context,
    out: &mut Out<'_>,
) -> Result<(), Failure> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(crate::WORK_STACK)
        .build()
        .map_err(|err| {
            Failure::new(
                ErrorKind::OutputUnwritable,
                format!("cannot start async runtime: {err}"),
            )
        })?;
    runtime.block_on(serve_async(args, Arc::new(context), out))
}

/// Runs `foffice link`: mints and prints a single-use browser pairing URL for a running server.
///
/// # Errors
///
/// Returns a failure when no compatible `foffice serve` is running for the named session.
pub(crate) fn run_link(args: &LinkArgs, out: &mut Out<'_>) -> Result<(), Failure> {
    let session = resolve_session_name(args.session.as_deref())?;
    let record = match probe_session(&session)? {
        ProbeResult::Running(record) => record,
        ProbeResult::ProtocolMismatch {
            running_version,
            running_protocol,
            pid,
        } => {
            return Err(Failure::new(
                ErrorKind::Usage,
                format!(
                    "running foffice serve (pid {pid}, v{running_version}, protocol \
                     {running_protocol}) is incompatible with this binary (protocol \
                     {PROTOCOL_VERSION}): stop it or pass --session <name>"
                ),
            ));
        }
        ProbeResult::NotRunning => {
            return Err(Failure::new(
                ErrorKind::Usage,
                format!(
                    "no running foffice serve found for session '{session}': start one with \
                     `foffice serve` or `foffice open`"
                ),
            ));
        }
    };
    let bootstrap: BootReply = post_json(&record, "/api/auth/bootstrap", &serde_json::json!({}))?;
    let url = format!("{}/#bootstrap={}", record.url, bootstrap.token);
    if out.format == Format::Json {
        out.reply(&LinkCommandReply {
            url,
            session,
            expires_in_seconds: BOOTSTRAP_TTL_SECS,
        });
    } else {
        out.data(url);
    }
    Ok(())
}

/// Runs `foffice open`: reuses a live session or auto-spawns a detached `foffice serve`,
/// registers files/folders, and opens the workspace in the default browser.
///
/// # Errors
///
/// Returns a failure on invalid targets, incompatible running protocol version, or launch failure.
pub(crate) fn run_open(
    args: &OpenArgs,
    context: &Context,
    out: &mut Out<'_>,
) -> Result<(), Failure> {
    let session = resolve_session_name(args.session.as_deref())?;
    let (record, reused_server) = ensure_running_server(&session, args, context)?;

    let mut opened = Vec::new();
    let mut folders = Vec::new();
    for target in &args.targets {
        let canonical = std::fs::canonicalize(target).map_err(|err| {
            Failure::new(
                ErrorKind::InputUnreadable,
                format!("{} cannot be read: {err}", target.display()),
            )
        })?;
        if canonical.is_dir() {
            let reply: MountReply = post_json(
                &record,
                "/api/workspace/folders",
                &serde_json::json!({ "path": canonical }),
            )?;
            folders.push(reply.folder_id);
        } else {
            let reply: OpenReply = post_json(
                &record,
                "/api/workspace/open",
                &serde_json::json!({ "path": canonical, "focus": true }),
            )?;
            opened.push(reply.doc_id);
        }
    }

    let bootstrap: BootReply = post_json(&record, "/api/auth/bootstrap", &serde_json::json!({}))?;
    let browser_url = format!("{}/#bootstrap={}", record.url, bootstrap.token);
    if !args.no_browser
        && let Err(err) = open_in_browser(&browser_url)
    {
        let p = out.palette();
        out.data(format!("{} {err}", p.warning("warning:")));
    }

    let reply = OpenCommandReply {
        url: record.url.clone(),
        mcp_url: record.mcp_url.clone(),
        session,
        opened,
        folders,
        reused_server,
    };
    if out.format == Format::Json {
        out.reply(&reply);
    } else if out.format == Format::Quiet {
        out.data(&record.url);
    } else {
        let p = out.palette();
        out.data(format!(
            "{} {}",
            p.dim("F-Office workspace:"),
            p.success(&record.url)
        ));
        out.data(format!(
            "{} {}",
            p.dim("MCP endpoint:      "),
            p.accent(&record.mcp_url)
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct OpenReply {
    doc_id: String,
}

#[derive(Deserialize)]
struct MountReply {
    folder_id: String,
}

#[derive(Deserialize)]
struct BootReply {
    token: String,
}

fn ensure_running_server(
    session: &str,
    args: &OpenArgs,
    context: &Context,
) -> Result<(ServerRecord, bool), Failure> {
    match probe_session(session)? {
        ProbeResult::Running(record) => Ok((record, true)),
        ProbeResult::ProtocolMismatch {
            running_version,
            running_protocol,
            pid,
        } => Err(Failure::new(
            ErrorKind::Usage,
            format!(
                "running foffice serve (pid {pid}, v{running_version}, protocol \
                 {running_protocol}) is incompatible with this binary (protocol \
                 {PROTOCOL_VERSION}): stop it or pass --session <name>"
            ),
        )),
        ProbeResult::NotRunning => {
            spawn_detached_serve(
                session,
                args.port,
                &context.options.allow,
                &context.options.fonts,
                context.options.no_system_fonts,
            )?;
            let record = wait_for_server(session, Duration::from_secs(10))?;
            Ok((record, false))
        }
    }
}

fn build_serve_security(
    local_addr: SocketAddr,
    allowed_roots: Vec<PathBuf>,
    session: &str,
    args: &ServeArgs,
) -> Result<SecurityContext, Failure> {
    let sessions_path = if args.ephemeral {
        None
    } else {
        Some(session_state_dir(session)?.join(BROWSER_SESSIONS_FILENAME))
    };
    SecurityContext::new_with_sessions(
        local_addr.ip(),
        local_addr.port(),
        allowed_roots,
        None,
        sessions_path,
        args.reset_sessions,
    )
    .map_err(|msg| Failure::new(ErrorKind::Usage, msg))
}

async fn serve_async(
    args: &ServeArgs,
    context: Arc<Context>,
    out: &mut Out<'_>,
) -> Result<(), Failure> {
    let session = resolve_session_name(args.session.as_deref())?;
    let bind_ip: IpAddr = args.bind.parse().map_err(|err| {
        Failure::new(
            ErrorKind::Usage,
            format!("--bind {}: invalid IP address: {err}", args.bind),
        )
    })?;
    let idle_exit = parse_duration_arg(&args.idle_exit)?;
    let allowed_roots = canonical_allow_roots(&context.options.allow)?;
    let listener = bind_listener(bind_ip, args.port).await?;
    let local_addr = listener.local_addr().map_err(|err| {
        Failure::new(
            ErrorKind::OutputUnwritable,
            format!("cannot read bound socket address: {err}"),
        )
    })?;

    let security = build_serve_security(local_addr, allowed_roots.clone(), &session, args)?;
    let url = format_base_url(local_addr);
    let mcp_url = format!("{url}/mcp");

    let record = ServerRecord {
        protocol_version: PROTOCOL_VERSION,
        version: crate::channel::BUILD_VERSION.to_owned(),
        session: session.clone(),
        pid: std::process::id(),
        url: url.clone(),
        mcp_url: mcp_url.clone(),
        token: security.bearer_token().to_owned(),
        started_at: now_rfc3339(),
    };
    let sdir = session_dir(&session)?;
    let _session_guard = SessionGuard::acquire(&sdir, &record)?;
    let undo_root = undo_cache_root()?;

    let initial_state = AppState {
        server: ServerMeta {
            version: crate::channel::BUILD_VERSION.to_owned(),
            protocol_version: PROTOCOL_VERSION,
            session: session.clone(),
            pid: std::process::id(),
            base_url: url.clone(),
            mcp_url: mcp_url.clone(),
            discovery_label: sdir.join("server.json").display().to_string(),
            network_mode: network_mode_label(local_addr.ip()).to_owned(),
            allowed_roots: allowed_roots
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
        },
        ..AppState::default()
    };
    let store = StateStore::new(initial_state);
    let pool = DocPool::new(context, security.clone(), store.clone(), undo_root);
    open_initial_targets(&pool, &args.targets).await?;

    let sse_clients = Arc::new(AtomicUsize::new(0));
    let last_activity = Arc::new(Mutex::new(Instant::now()));
    let http_state = HttpState {
        pool: pool.clone(),
        store: store.clone(),
        security: security.clone(),
        sse_clients: sse_clients.clone(),
        last_activity: last_activity.clone(),
    };
    let app = build_router(http_state)?;

    let boot_url = security
        .mint_bootstrap_token()
        .map_or_else(|_| url.clone(), |tok| format!("{url}/#bootstrap={tok}"));
    announce_server(out, &url, &mcp_url, &session);
    if !args.no_open {
        let _ = open_in_browser(&boot_url);
    }

    let shutdown = CancellationToken::new();
    let watcher_handle = tokio::spawn(watcher::run_watcher(pool, shutdown.clone()));
    let idle_handle = spawn_idle_watchdog(idle_exit, sse_clients, last_activity, shutdown.clone());
    let signal_token = shutdown.clone();
    tokio::spawn(async move {
        wait_for_shutdown_signal().await;
        signal_token.cancel();
    });

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown.clone().cancelled_owned())
        .await
        .map_err(|err| Failure::new(ErrorKind::Network, format!("HTTP server error: {err}")))?;

    shutdown.cancel();
    let _ = watcher_handle.await;
    if let Some(handle) = idle_handle {
        handle.abort();
    }
    Ok(())
}

async fn bind_listener(
    bind_ip: IpAddr,
    requested_port: Option<u16>,
) -> Result<TcpListener, Failure> {
    if let Some(port) = requested_port {
        return TcpListener::bind(SocketAddr::new(bind_ip, port))
            .await
            .map_err(|err| {
                Failure::new(
                    ErrorKind::OutputUnwritable,
                    format!("cannot bind {bind_ip}:{port}: {err}"),
                )
            });
    }
    if let Ok(listener) = TcpListener::bind(SocketAddr::new(bind_ip, DEFAULT_PORT)).await {
        return Ok(listener);
    }
    TcpListener::bind(SocketAddr::new(bind_ip, 0))
        .await
        .map_err(|err| {
            Failure::new(
                ErrorKind::OutputUnwritable,
                format!("cannot bind {bind_ip}:0: {err}"),
            )
        })
}

async fn open_initial_targets(pool: &DocPool, targets: &[PathBuf]) -> Result<(), Failure> {
    for target in targets {
        let canonical = std::fs::canonicalize(target).map_err(|err| {
            Failure::new(
                ErrorKind::InputUnreadable,
                format!("{} cannot be read: {err}", target.display()),
            )
        })?;
        let res = if canonical.is_dir() {
            pool.mount_folder(&canonical).map(|_| ())
        } else {
            pool.open_path(&canonical, true).await.map(|_| ())
        };
        if let Err(error) = res {
            return Err(Failure::new(ErrorKind::Usage, error.into_message()));
        }
    }
    Ok(())
}

fn canonical_allow_roots(raw: &[PathBuf]) -> Result<Vec<PathBuf>, Failure> {
    raw.iter()
        .map(|dir| {
            std::fs::canonicalize(dir).map_err(|err| {
                Failure::new(
                    ErrorKind::Usage,
                    format!("--allow {}: {err}", dir.display()),
                )
            })
        })
        .collect()
}

fn spawn_idle_watchdog(
    idle_exit: Option<Duration>,
    sse_clients: Arc<AtomicUsize>,
    last_activity: Arc<Mutex<Instant>>,
    shutdown: CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    let limit = idle_exit?;
    Some(tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        loop {
            tokio::select! {
                () = shutdown.cancelled() => break,
                _ = interval.tick() => {
                    let active = sse_clients.load(Ordering::SeqCst);
                    let elapsed = last_activity.lock().await.elapsed();
                    if active == 0 && elapsed >= limit {
                        shutdown.cancel();
                        break;
                    }
                }
            }
        }
    }))
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        let ctrl_c = tokio::signal::ctrl_c();
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate());
        match term {
            Ok(ref mut stream) => {
                tokio::select! {
                    _ = ctrl_c => {}
                    _ = stream.recv() => {}
                }
            }
            Err(_) => {
                let _ = ctrl_c.await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn announce_server(out: &mut Out<'_>, url: &str, mcp_url: &str, session: &str) {
    if out.format == Format::Json {
        out.reply(&serde_json::json!({
            "url": url,
            "mcp_url": mcp_url,
            "session": session,
            "protocol_version": PROTOCOL_VERSION,
        }));
    } else if out.format == Format::Quiet {
        out.data(url);
    } else {
        let p = out.palette();
        out.data(format!(
            "{} {} {}",
            p.bold("F-Office live server listening on"),
            p.success(url),
            p.dim(format_args!("(session: {session})"))
        ));
        out.data(format!(
            "{} {}",
            p.dim("Streamable HTTP MCP endpoint:     "),
            p.accent(mcp_url)
        ));
    }
}

fn format_base_url(addr: SocketAddr) -> String {
    match addr.ip() {
        IpAddr::V6(v6) => format!("http://[{v6}]:{}", addr.port()),
        IpAddr::V4(v4) => format!("http://{v4}:{}", addr.port()),
    }
}

fn network_mode_label(ip: IpAddr) -> &'static str {
    if ip.is_loopback() {
        return "localhost";
    }
    if let IpAddr::V4(v4) = ip
        && v4.octets()[0] == 100
        && (64..=127).contains(&v4.octets()[1])
    {
        return "tailscale";
    }
    "lan"
}

/// The default of a `focus` field of a request that opens a document: the document becomes the
/// active tab.
const fn default_true() -> bool {
    true
}

/// Parses `--idle-exit` strings such as `"0"`, `"30m"`, `"2h"`, `"90s"`.
pub(crate) fn parse_duration_arg(raw: &str) -> Result<Option<Duration>, Failure> {
    let trimmed = raw.trim();
    if trimmed == "0" || trimmed == "0s" || trimmed == "0m" {
        return Ok(None);
    }
    let (digits, mult) = if let Some(s) = trimmed.strip_suffix('h') {
        (s, 3600u64)
    } else if let Some(s) = trimmed.strip_suffix('m') {
        (s, 60u64)
    } else if let Some(s) = trimmed.strip_suffix('s') {
        (s, 1u64)
    } else {
        (trimmed, 1u64)
    };
    let n: u64 = digits.parse().map_err(|_| {
        Failure::new(
            ErrorKind::Usage,
            format!("invalid --idle-exit duration '{raw}': use e.g. 0, 30s, 30m, or 2h"),
        )
    })?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(Duration::from_secs(n.saturating_mul(mult))))
}

/// Starts an ephemeral in-process `foffice serve` on `127.0.0.1:0` for integration tests.
#[cfg(test)]
pub(crate) struct TestServerHandle {
    pub(crate) base_url: String,
    pub(crate) bearer_token: String,
    pub(crate) pool: DocPool,
    pub(crate) store: StateStore,
    pub(crate) shutdown: CancellationToken,
    join: tokio::task::JoinHandle<()>,
}

#[cfg(test)]
impl TestServerHandle {
    pub(crate) async fn start(allowed_roots: Vec<PathBuf>, undo_root: PathBuf) -> Self {
        Self::start_with_sessions(allowed_roots, undo_root, None, false).await
    }

    pub(crate) async fn start_with_sessions(
        allowed_roots: Vec<PathBuf>,
        undo_root: PathBuf,
        sessions_path: Option<PathBuf>,
        reset_sessions: bool,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let security = SecurityContext::new_with_sessions(
            addr.ip(),
            addr.port(),
            allowed_roots.clone(),
            None,
            sessions_path,
            reset_sessions,
        )
        .expect("sec");
        let bearer_token = security.bearer_token().to_owned();
        let base_url = format!("http://{addr}");
        let initial = AppState {
            server: ServerMeta {
                version: crate::channel::BUILD_VERSION.to_owned(),
                protocol_version: PROTOCOL_VERSION,
                session: "test".to_owned(),
                pid: std::process::id(),
                base_url: base_url.clone(),
                mcp_url: format!("{base_url}/mcp"),
                discovery_label: "test/server.json".to_owned(),
                network_mode: "localhost".to_owned(),
                allowed_roots: allowed_roots
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect(),
            },
            ..AppState::default()
        };
        let store = StateStore::new(initial);
        let opts = crate::context::GlobalOptions {
            allow: allowed_roots,
            ..Default::default()
        };
        let ctx = Arc::new(Context::new(opts, &crate::Environment::empty()).expect("ctx"));
        let pool = DocPool::new(ctx, security.clone(), store.clone(), undo_root);
        let http_state = HttpState {
            pool: pool.clone(),
            store: store.clone(),
            security,
            sse_clients: Arc::new(AtomicUsize::new(0)),
            last_activity: Arc::new(Mutex::new(Instant::now())),
        };
        let router = build_router(http_state).expect("router");
        let shutdown = CancellationToken::new();
        let watcher_tok = shutdown.clone();
        let watcher_pool = pool.clone();
        tokio::spawn(watcher::run_watcher(watcher_pool, watcher_tok));
        let srv_tok = shutdown.clone();
        let join = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(srv_tok.cancelled_owned())
                .await;
        });
        Self {
            base_url: format!("http://{addr}"),
            bearer_token,
            pool,
            store,
            shutdown,
            join,
        }
    }

    pub(crate) async fn stop(self) {
        self.shutdown.cancel();
        let _ = self.join.await;
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn parses_idle_exit_durations() {
        assert_eq!(parse_duration_arg("0").expect("0"), None);
        assert_eq!(parse_duration_arg("0m").expect("0m"), None);
        assert_eq!(
            parse_duration_arg("30m").expect("30m"),
            Some(Duration::from_mins(30))
        );
        assert_eq!(
            parse_duration_arg("2h").expect("2h"),
            Some(Duration::from_hours(2))
        );
        assert_eq!(
            parse_duration_arg("45s").expect("45s"),
            Some(Duration::from_secs(45))
        );
        assert!(parse_duration_arg("nope").is_err());
    }
}
