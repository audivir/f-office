//! The desktop app: `f-office-editor [FILE.docx ...]` opens each DOCX file in a window, or a new
//! document when it names none; `f-office-editor --screenshot PATH.png` draws the window of the
//! sample document headlessly on Mesa Lavapipe and saves the picture.
//!
//! On Linux/Unix, a second launch forwards its file paths over a user-scoped Unix domain socket
//! to the already-running instance so new documents open immediately without cold-loading system
//! fonts. On macOS, `on_open_urls` handles Finder double-clicks and Dock drops, and `on_reopen`
//! opens a fresh window when the Dock icon is clicked with no windows open.

#[cfg(not(target_family = "wasm"))]
fn main() -> anyhow::Result<()> {
    use std::path::PathBuf;

    use f_office_editor::host::desktop::config::DesktopConfigStore;
    use f_office_editor::host::desktop::ipc;
    use futures::StreamExt as _;

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("f-office {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--self-check") {
        println!("ok {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--screenshot") {
        return screenshot(args.get(pos + 1));
    }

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
        gpui_component::init(cx);
        let _ = f_office_editor::theme::register_kbd_symbol_font(cx);

        cx.on_action(|_: &f_office_editor::host::desktop::Quit, cx| {
            f_office_editor::host::desktop::request_quit(cx);
        });
        cx.bind_keys([gpui::KeyBinding::new(
            "secondary-q",
            f_office_editor::host::desktop::Quit,
            None,
        )]);
        cx.set_menus([gpui::Menu::new("F-Office").items([gpui::MenuItem::action(
            "Quit F-Office",
            f_office_editor::host::desktop::Quit,
        )])]);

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
            for path in initial_paths {
                f_office_editor::host::desktop::open_window_with_config(
                    &fonts,
                    face_count,
                    Some(path),
                    config.clone(),
                    cx,
                );
            }
        }

        // Listen for subsequent OS open-URL events (Finder double-click / Dock drop).
        let url_fonts = fonts.clone();
        let url_config = config.clone();
        cx.spawn(async move |cx| {
            while let Some(batch) = url_rx.next().await {
                let fonts = url_fonts.clone();
                let config = url_config.clone();
                cx.update(|cx| {
                    for path in batch {
                        f_office_editor::host::desktop::open_window_with_config(
                            &fonts,
                            face_count,
                            Some(path),
                            config.clone(),
                            cx,
                        );
                    }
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
                                &fonts,
                                face_count,
                                None,
                                config.clone(),
                                cx,
                            );
                        } else {
                            for path in batch {
                                f_office_editor::host::desktop::open_window_with_config(
                                    &fonts,
                                    face_count,
                                    Some(path),
                                    config.clone(),
                                    cx,
                                );
                            }
                        }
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

#[cfg(target_family = "wasm")]
fn main() {}
