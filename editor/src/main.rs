//! The desktop app: `f-office-editor [FILE.docx ...]` opens each DOCX file in a window, or a new
//! document when it names none; `f-office-editor --screenshot PATH.png` draws the window of the
//! sample document headlessly on Mesa Lavapipe and saves the picture.

#[cfg(not(target_family = "wasm"))]
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(pos) = args.iter().position(|a| a == "--screenshot") {
        return screenshot(args.get(pos + 1));
    }

    let (fonts, face_count) = f_office_editor::doc::load_native_system_fonts();
    let mut paths: Vec<Option<std::path::PathBuf>> =
        args.into_iter().map(|arg| Some(arg.into())).collect();
    if paths.is_empty() {
        // Word opens a new document when it starts with no file.
        paths.push(None);
    }
    gpui_platform::application()
        .with_assets(f_office_editor::chrome::icons::IconAssets)
        .run(move |cx| {
            gpui_component::init(cx);
            let _ = f_office_editor::theme::register_kbd_symbol_font(cx);
            for path in paths.drain(..) {
                f_office_editor::host::desktop::open_window(&fonts, face_count, path, cx);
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
