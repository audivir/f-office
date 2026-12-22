//! The desktop app: `f-office-editor [FILE.docx ...]` opens each DOCX file in a window, or a new
//! document when it names none; `f-office-editor --smoke FILE.docx` opens the file, waits for its
//! first page to draw, and quits with exit code 0; `f-office-editor --screenshot PATH.png` draws
//! the window of the sample document headlessly on Mesa Lavapipe and saves the picture.
//!
//! On Linux/Unix, a second launch forwards its file paths over a user-scoped Unix domain socket
//! to the already-running instance so new documents open immediately without cold-loading system
//! fonts. On macOS, `on_open_urls` handles Finder double-clicks and Dock drops, and `on_reopen`
//! opens a fresh window when the Dock icon is clicked with no windows open.

#[cfg(not(target_family = "wasm"))]
fn main() -> anyhow::Result<()> {
    use std::path::PathBuf;

    #[cfg(unix)]
    use f_office_editor::host::desktop::agent_ipc;
    use f_office_editor::host::desktop::config::DesktopConfigStore;
    use f_office_editor::host::desktop::ipc;
    #[cfg(unix)]
    use futures::StreamExt as _;

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("f-office {}", f_office_editor::channel::APP_VERSION);
        return Ok(());
    }
    if args.iter().any(|a| a == "--self-check") {
        println!("ok {}", f_office_editor::channel::APP_VERSION);
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--screenshot") {
        return screenshot(args.get(pos + 1));
    }
    let smoke_update_check = args.iter().any(|a| a == "--smoke-update-check");
    if let Some(smoke_path) = parse_smoke_arg(&args)? {
        return run_smoke(&smoke_path, smoke_update_check);
    }
    if smoke_update_check {
        return run_standalone_update_smoke();
    }

    // Repair any interrupted desktop update staging/swap artifacts before opening windows.
    let _ = f_office_editor::host::desktop::updater::recover_current_install_on_startup();

    let cwd = std::env::current_dir().unwrap_or_default();
    let cli_paths = ipc::resolve_cli_paths(&args, &cwd);

    // On Linux/BSD, forward to an already-running instance before loading system fonts.
    #[cfg(all(unix, not(target_os = "macos")))]
    let ipc_server = {
        let sock = ipc::default_socket_path();
        if ipc::try_forward_to_running_instance(&sock, &cli_paths) == ipc::ForwardResult::Forwarded
        {
            return Ok(());
        }
        match ipc::SingleInstanceServer::bind(sock) {
            Ok((server, rx)) => Some((server, rx)),
            Err(error) => {
                f_office_editor::host::log_error(&format!(
                    "single-instance socket unavailable: {error}"
                ));
                None
            }
        }
    };

    // Bind the user-only local MCP agent bridge socket on both Linux and macOS.
    #[cfg(unix)]
    let agent_server = match agent_ipc::AgentBridgeServer::bind(agent_ipc::default_socket_path()) {
        Ok((server, rx)) => Some((server, rx)),
        Err(error) => {
            f_office_editor::host::log_error(&format!("agent bridge socket unavailable: {error}"));
            None
        }
    };

    let (fonts, face_count) = f_office_editor::doc::load_native_system_fonts();
    let config = DesktopConfigStore::open_default();

    let (url_tx, mut url_rx) = futures::channel::mpsc::unbounded::<Vec<PathBuf>>();

    let app = gpui_platform::application().with_assets(f_office_editor::chrome::icons::IconAssets);

    app.on_open_urls(move |urls| {
        let paths: Vec<PathBuf> = urls
            .iter()
            .filter_map(|url| ipc::parse_open_url(url))
            .collect();
        if !paths.is_empty() {
            let _ = url_tx.unbounded_send(paths);
        }
    });

    let reopen_fonts = fonts.clone();
    let reopen_config = config.clone();
    app.on_reopen(move |cx| {
        if cx.windows().is_empty() {
            f_office_editor::host::desktop::open_window_with_config(
                &reopen_fonts,
                face_count,
                None,
                reopen_config.clone(),
                cx,
            );
        }
    });

    app.run(move |cx| {
        f_office_editor::host::desktop::init_desktop_app(cx);
        f_office_editor::host::desktop::update_controller::start_background_update_scheduler(
            config.clone(),
            std::sync::Arc::new(f_office_editor::host::desktop::platform::SystemDesktopPlatform),
            cx,
        );

        // Drain any files delivered by macOS `on_open_urls` during cold launch before deciding
        // whether to open a default blank Document1.
        let mut initial_paths = cli_paths;
        while let Ok(batch) = url_rx.try_recv() {
            initial_paths.extend(batch);
        }

        if initial_paths.is_empty() {
            // Word opens a new document when it starts with no file.
            f_office_editor::host::desktop::open_window_with_config(
                &fonts,
                face_count,
                None,
                config.clone(),
                cx,
            );
        } else {
            f_office_editor::host::desktop::open_paths_with_config(
                &fonts,
                face_count,
                initial_paths,
                config.clone(),
                cx,
            );
        }

        // Listen for subsequent OS open-URL events (Finder double-click / Dock drop).
        let url_fonts = fonts.clone();
        let url_config = config.clone();
        cx.spawn(async move |cx| {
            while let Some(batch) = url_rx.next().await {
                let fonts = url_fonts.clone();
                let config = url_config.clone();
                cx.update(|cx| {
                    f_office_editor::host::desktop::open_paths_with_config(
                        &fonts, face_count, batch, config, cx,
                    );
                });
            }
        })
        .detach();

        // Listen for forwarded CLI launches from other processes on Unix.
        #[cfg(all(unix, not(target_os = "macos")))]
        if let Some((server, mut rx)) = ipc_server {
            let ipc_fonts = fonts.clone();
            let ipc_config = config.clone();
            cx.spawn(async move |cx| {
                // Keep `_server` alive for the lifetime of the running application.
                let _server = server;
                while let Some(batch) = rx.next().await {
                    let fonts = ipc_fonts.clone();
                    let config = ipc_config.clone();
                    cx.update(|cx| {
                        if batch.is_empty() {
                            f_office_editor::host::desktop::open_window_with_config(
                                &fonts, face_count, None, config, cx,
                            );
                        } else {
                            f_office_editor::host::desktop::open_paths_with_config(
                                &fonts, face_count, batch, config, cx,
                            );
                        }
                    });
                }
            })
            .detach();
        }
        // Listen for live MCP agent presence & tool-completion events on Linux and macOS.
        #[cfg(unix)]
        if let Some((server, mut rx)) = agent_server {
            cx.spawn(async move |cx| {
                let _server = server;
                while let Some(event) = rx.next().await {
                    cx.update(|cx| {
                        f_office_editor::host::desktop::apply_agent_bridge_event(event, cx);
                    });
                }
            })
            .detach();
        }
    });
    Ok(())
}

/// Draws the window of the sample document headlessly and saves the picture at `out`.
#[cfg(all(not(target_family = "wasm"), feature = "screenshot"))]
fn screenshot(out: Option<&String>) -> anyhow::Result<()> {
    let out = out.map_or_else(
        || std::env::temp_dir().join("f-office-editor.png"),
        std::path::PathBuf::from,
    );
    let img = f_office_editor::capture_headless_screenshot(&out, 1280.0, 800.0)?;
    println!(
        "Captured {}x{} headless GPUI screenshot to {}",
        img.width(),
        img.height(),
        out.display()
    );
    Ok(())
}

/// Says that this build draws no screenshot.
#[cfg(all(not(target_family = "wasm"), not(feature = "screenshot")))]
fn screenshot(_: Option<&String>) -> anyhow::Result<()> {
    anyhow::bail!("this build draws no screenshot: build it with `--features screenshot`")
}

/// Parses `--smoke <file.docx>` or `--smoke=<file.docx>` from CLI arguments.
#[cfg(not(target_family = "wasm"))]
fn parse_smoke_arg(args: &[String]) -> anyhow::Result<Option<std::path::PathBuf>> {
    for (index, arg) in args.iter().enumerate() {
        if arg == "--smoke" {
            let Some(next) = args.get(index + 1) else {
                anyhow::bail!("--smoke requires a path to a .docx file");
            };
            if next.is_empty() || next.starts_with('-') {
                anyhow::bail!("--smoke requires a path to a .docx file, got {next:?}");
            }
            return Ok(Some(std::path::PathBuf::from(next)));
        }
        if let Some(rest) = arg.strip_prefix("--smoke=") {
            if rest.is_empty() {
                anyhow::bail!("--smoke= requires a path to a .docx file");
            }
            return Ok(Some(std::path::PathBuf::from(rest)));
        }
    }
    Ok(None)
}

/// Whether the current session has a graphical display server available.
#[cfg(not(target_family = "wasm"))]
fn has_display() -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty())
            || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        true
    }
}

/// Runs `--smoke <file.docx>` (and optional `--smoke-update-check`): opens the file on the real
/// desktop startup path, waits for the first page to draw, optionally exercises the real
/// `Check for updates…` menu dispatch inside `HostedView` (against `F_OFFICE_UPDATE_MANIFEST_URL`
/// / `F_OFFICE_UPDATE_PUBKEY_HEX`), and quits cleanly with exit code 0.
#[cfg(not(target_family = "wasm"))]
fn run_smoke(path: &std::path::Path, smoke_update_check: bool) -> anyhow::Result<()> {
    if !has_display() {
        let pages = run_smoke_headless(path)?;
        if smoke_update_check {
            run_standalone_update_smoke()?;
        }
        println!("smoke ok: {} ({pages} page(s))", path.display());
        return Ok(());
    }
    let pages = run_smoke_desktop(path, smoke_update_check)?;
    println!("smoke ok: {} ({pages} page(s))", path.display());
    Ok(())
}

/// Exercises the real desktop signed-manifest update check (`SystemDesktopPlatform`) without
/// requiring a graphical display server (used by headless Linux pre-release smoke gates).
#[cfg(not(target_family = "wasm"))]
fn run_standalone_update_smoke() -> anyhow::Result<()> {
    use f_office_editor::channel::APP_VERSION;
    use f_office_editor::host::desktop::platform::{
        DesktopPlatform as _, DesktopUpdateCheck, SystemDesktopPlatform,
    };
    use f_office_editor::host::desktop::updater::current_platform_target;

    let target = current_platform_target();
    let result = SystemDesktopPlatform.check_for_update(APP_VERSION, &target);
    match result {
        DesktopUpdateCheck::Checked { outcome, .. } => {
            println!("smoke update check ok ({target}): {outcome:?}");
            Ok(())
        }
        DesktopUpdateCheck::ManagedByPackageManager {
            manager,
            latest_version,
            ..
        } => {
            println!(
                "smoke update check ok ({target}, managed by {manager}, latest={latest_version:?})"
            );
            Ok(())
        }
        DesktopUpdateCheck::MissingInstall => {
            anyhow::bail!("smoke update check failed: could not locate running executable")
        }
        DesktopUpdateCheck::Error(err) => {
            anyhow::bail!("smoke update check failed: {err}")
        }
    }
}

/// Runs the headless smoke check using GPUI's software/headless renderer.
#[cfg(all(not(target_family = "wasm"), feature = "screenshot"))]
fn run_smoke_headless(path: &std::path::Path) -> anyhow::Result<usize> {
    f_office_editor::run_headless_smoke(path)
}

/// Reports that headless `--smoke` needs the `screenshot` feature when no display is available.
#[cfg(all(not(target_family = "wasm"), not(feature = "screenshot")))]
fn run_smoke_headless(_: &std::path::Path) -> anyhow::Result<usize> {
    anyhow::bail!(
        "--smoke without DISPLAY/WAYLAND_DISPLAY requires building with `--features screenshot`"
    )
}

/// Runs `--smoke <file.docx>` on the real native desktop GPUI application loop.
#[cfg(not(target_family = "wasm"))]
fn run_smoke_desktop(path: &std::path::Path, smoke_update_check: bool) -> anyhow::Result<usize> {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use anyhow::Context as _;
    use f_office_editor::host::desktop::config::DesktopConfigStore;
    use f_office_editor::host::desktop::platform::SystemDesktopPlatform;
    use f_office_editor::host::desktop::update_controller::ensure_update_global;
    use futures::future::{Either, select};

    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let (fonts, face_count) = f_office_editor::doc::load_native_system_fonts();
    let smoke_path = path.to_path_buf();
    let outcome: Arc<Mutex<Option<anyhow::Result<usize>>>> = Arc::new(Mutex::new(None));
    let outcome_in_app = Arc::clone(&outcome);

    let app = gpui_platform::application().with_assets(f_office_editor::chrome::icons::IconAssets);
    app.run(move |cx| {
        f_office_editor::host::desktop::init_desktop_app(cx);
        if smoke_update_check {
            ensure_update_global(
                DesktopConfigStore::ephemeral(),
                Arc::new(SystemDesktopPlatform),
                false,
                cx,
            );
        }
        let (first_frame_tx, first_frame_rx) = futures::channel::oneshot::channel::<()>();
        let opened = f_office_editor::host::desktop::open_smoke_window(
            &fonts,
            face_count,
            smoke_path.clone(),
            bytes,
            move || {
                let _ = first_frame_tx.send(());
            },
            cx,
        );
        match opened {
            Ok((pages, window_task)) => {
                let outcome = Arc::clone(&outcome_in_app);
                cx.spawn(async move |cx| {
                    let result = match window_task.await {
                        Ok(window_handle) => {
                            let timer = cx.background_executor().timer(Duration::from_secs(30));
                            match select(first_frame_rx, timer).await {
                                Either::Left((Ok(()), _)) if smoke_update_check => {
                                    smoke_check_updates_in_window(window_handle, pages, cx).await
                                }
                                Either::Left((Ok(()), _)) => Ok(pages),
                                Either::Left((Err(_), _)) => Err(anyhow::anyhow!(
                                    "smoke window closed before first page drew"
                                )),
                                Either::Right((_, _)) => Err(anyhow::anyhow!(
                                    "timed out waiting for first page of {} to draw",
                                    smoke_path.display()
                                )),
                            }
                        }
                        Err(error) => Err(error),
                    };
                    if let Ok(mut slot) = outcome.lock() {
                        *slot = Some(result);
                    }
                    cx.update(|cx| cx.quit());
                })
                .detach();
            }
            Err(error) => {
                if let Ok(mut slot) = outcome_in_app.lock() {
                    *slot = Some(Err(error));
                }
                cx.quit();
            }
        }
    });

    let result = outcome
        .lock()
        .map_err(|_| anyhow::anyhow!("smoke outcome lock poisoned"))?
        .take();
    result.unwrap_or_else(|| Err(anyhow::anyhow!("smoke check exited without completing")))
}

/// Dispatches `Help -> Check for updates…` inside the open smoke window's `EditorShell` /
/// `HostedView` lease and waits for the check to complete cleanly without crashing or erroring.
#[cfg(not(target_family = "wasm"))]
async fn smoke_check_updates_in_window(
    window_handle: gpui::WindowHandle<f_office_editor::chrome::EditorShell>,
    pages: usize,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<usize> {
    use std::time::{Duration, Instant};

    use f_office_editor::chrome::UpdateStatus;
    use f_office_editor::chrome::command::Command as ChromeCommand;
    use f_office_editor::host::desktop::update_controller::DesktopUpdateGlobal;
    use f_office_editor::host::desktop::updater::CHECK_FOR_UPDATES_ITEM_ID;

    window_handle
        .update(cx, |shell, window, cx| {
            shell.run(
                ChromeCommand::Custom(gpui::SharedString::new_static(CHECK_FOR_UPDATES_ITEM_ID)),
                window,
                cx,
            );
        })
        .map_err(|err| anyhow::anyhow!("failed to dispatch Check for updates: {err}"))?;

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (in_flight, status) = cx.update(|cx| {
            let global = cx.global::<DesktopUpdateGlobal>();
            (global.is_in_flight(), global.status().clone())
        });
        if !in_flight {
            return match status {
                UpdateStatus::Error { message } => {
                    Err(anyhow::anyhow!("smoke update check failed: {message}"))
                }
                status => {
                    println!("smoke update check ok: {status:?}");
                    Ok(pages)
                }
            };
        }
        if Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for smoke update check");
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use std::path::PathBuf;

    use super::parse_smoke_arg;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    #[test]
    fn parse_smoke_arg_handles_valid_and_invalid_forms() {
        assert_eq!(parse_smoke_arg(&args(&[])).unwrap(), None);
        assert_eq!(parse_smoke_arg(&args(&["doc.docx"])).unwrap(), None);
        assert_eq!(
            parse_smoke_arg(&args(&["--smoke", "sample.docx"])).unwrap(),
            Some(PathBuf::from("sample.docx"))
        );
        assert_eq!(
            parse_smoke_arg(&args(&["--smoke=sample.docx"])).unwrap(),
            Some(PathBuf::from("sample.docx"))
        );
        assert!(parse_smoke_arg(&args(&["--smoke"])).is_err());
        assert!(parse_smoke_arg(&args(&["--smoke="])).is_err());
        assert!(parse_smoke_arg(&args(&["--smoke", "--version"])).is_err());
    }

    #[test]
    fn package_version_is_aligned_semver() {
        let ver = env!("CARGO_PKG_VERSION");
        let parts: Vec<&str> = ver.split('.').collect();
        assert_eq!(parts.len(), 3, "expected major.minor.patch, got {ver:?}");
        for part in parts {
            assert!(
                part.parse::<u64>().is_ok(),
                "non-numeric version component in {ver:?}"
            );
        }
        assert_ne!(
            ver, "0.1.0",
            "editor package version must stay aligned with workspace version"
        );
    }
}

#[cfg(target_family = "wasm")]
fn main() {}
