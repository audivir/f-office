//! F-Office's document editor in GPUI, for the desktop and the browser.
//!
//! A standalone workspace outside `crates/`:
//! - The viewport ([`viewport`]) is a viewer shell of the viewer core (`f-office-docs`): page
//!   places, scroll, zoom and zoom gestures, and the drawings of the pages near the viewport,
//!   made away from the UI thread, with page previews for the pages that scroll away.
//! - The raster worker ([`raster_worker`]) draws the viewport's raster requests: a thread of the
//!   desktop, or a Web Worker of the editor's own module in the browser.
//! - The overlays ([`overlays`]) paint the marks of the selection and of the search under the
//!   text, the composition's underline and the caret over the pages in the same frame.
//! - The input (`input`) gives GPUI's `EntityInputHandler` the caret, drag selection and the
//!   input method's composition, placed through the viewport.
//! - The clipboard router ([`clipboard`]) carries a copy's formats to the platform's clipboard
//!   and a paste's formats back to the edit session, or the clipboard's picture, and in the
//!   browser takes a picture file dropped on the pages.
//! - The picture files ([`pictures`]) are the files that Insert > Image, a paste and a drop
//!   insert as pictures.
//! - The editor chrome ([`chrome`]) puts Word's header, menus, toolbar, rulers, find bar,
//!   dialogs and status parts around the view.
//! - The hosts ([`host`]) join the view to the app: the desktop app's files and dialogs, or the
//!   web page's JavaScript.
//! - The exports ([`export`]) save and export one committed revision of the document each,
//!   with the PDF layout away from the UI thread and from the drawing of the pages.
//! - The input ledger ([`latency`]) follows each input from its event to the first canvas update
//!   that shows its result, by the frame identity of each page drawing.
//! - The work counters ([`work`]) count the view's text, renders and images and the bytes of the
//!   saves, in a build with the feature `work-counters` only.
//! - Layer 2 (`#[gpui::test]`) and Layer 3 (headless offscreen Mesa Lavapipe PNG capture).

pub mod chrome;
pub mod clipboard;
pub mod contract;
pub mod doc;
pub mod export;
mod flat_json;
pub mod flat_text;
pub mod host;
pub mod i18n;
mod input;
pub mod latency;
pub mod overlays;
pub mod perf;
pub mod pictures;
pub mod raster_worker;
mod table_drag;
pub mod theme;
pub mod view;
pub mod viewport;
#[cfg(target_family = "wasm")]
pub mod web;
pub mod work;

/// Draws the desktop app's window, the editor chrome around the sample document with the first
/// words selected, headlessly with GPUI's software Vulkan (`WgpuHeadlessRenderer` on Mesa
/// Lavapipe), and saves the picture as an RGBA PNG file at `out_path`. The feature `screenshot`
/// builds it outside the tests.
///
/// # Errors
///
/// No headless renderer, the sample document, the window or the PNG file failed.
#[cfg(all(not(target_family = "wasm"), any(test, feature = "screenshot")))]
pub fn capture_headless_screenshot(
    out_path: &std::path::Path,
    width: f32,
    height: f32,
) -> anyhow::Result<image::RgbaImage> {
    use std::sync::Arc;

    use anyhow::Context as _;
    use gpui::{AnyWindowHandle, AppContext as _, HeadlessAppContext, px, size};

    use crate::chrome::EditorShell;
    use crate::chrome::icons::IconAssets;
    use crate::doc::load_native_system_fonts;
    use crate::export::DocumentRevision;
    use crate::host::desktop::DesktopHost;
    use crate::host::{font_families, hosted_view};
    use crate::view::sample_editor;

    gpui_platform::current_headless_renderer()?
        .context("no headless GPU renderer available on this platform")?;

    let (fonts, face_count) = load_native_system_fonts();
    let families = font_families(&fonts);
    let (doc, viewport) = sample_editor(fonts.clone(), face_count)?;
    let host = DesktopHost::new(fonts, face_count, None, DocumentRevision::of(doc.session()));

    let mut cx = HeadlessAppContext::with_platform(
        gpui_platform::current_text_system(),
        Arc::new(IconAssets),
        gpui_platform::current_headless_renderer,
    );

    // The chrome's text takes an open font of the system; the editor holds no font.
    if let Ok(bytes) =
        std::fs::read("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf")
    {
        let _ = cx
            .text_system()
            .add_fonts(vec![std::borrow::Cow::Owned(bytes)]);
    }

    cx.update(gpui_component::init);

    let window = cx.open_window(size(px(width), px(height)), move |window, cx| {
        let hosted = hosted_view(doc, viewport, host, families, window, cx);
        // Selected words show the selection's and the caret's overlays.
        let view = hosted.read(cx).view().clone();
        view.update(cx, |view, cx| view.set_selection(0, 14, cx));
        cx.new(|cx| EditorShell::new(hosted, window, cx))
    })?;
    let window_handle: AnyWindowHandle = window.into();
    cx.run_until_parked();
    let img = cx.capture_screenshot(window_handle)?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    img.save(out_path)?;
    cx.update_window(window_handle, |_, window, _| window.remove_window())?;
    cx.run_until_parked();
    Ok(img)
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use gpui::{
        AppContext as _, EntityInputHandler as _, Focusable as _, Modifiers, MouseButton,
        TestAppContext, VisualContext as _, VisualTestContext, point, px,
    };

    use crate::doc::load_native_system_fonts;
    use crate::view::{EditorView, sample_editor};

    /// Layer 2 headless GPUI interaction test (`#[gpui::test]` + `TestAppContext` /
    /// `VisualTestContext`): proves DOCX RenderImage upload, TextMap drag selection,
    /// `EntityInputHandler` typing, Japanese IME composition + `bounds_for_range` anchoring,
    /// and zoom/scroll interaction.
    #[gpui::test]
    fn layer2_selection_typing_japanese_ime_and_zoom(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);

        let (fonts, face_count) = load_native_system_fonts();
        assert!(face_count > 0, "expected host open-source system fonts");
        let (doc, viewport) =
            sample_editor(fonts, face_count).expect("sample DOCX lays out and rasterizes");
        assert_eq!(doc.layout_pages_count(), 1);
        assert_eq!(viewport.page_count(), 1);

        let (view, cx) = cx.add_window_view(|window, cx| {
            let view = EditorView::new(doc, viewport, cx);
            let focus = view.focus_handle(cx);
            window.focus(&focus, cx);
            view
        });
        let cx: &mut VisualTestContext = cx;
        cx.run_until_parked();

        // The first paint gives the viewport its size; the frame after it places the pages and
        // draws them away from the UI thread.
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let drawn = view.read_with(cx, |v, _| v.viewport().drawings().drawing(0).is_some());
        assert!(drawn, "the viewport draws the page near it");

        // 1. Test mouse click + drag selection driven by TextMap hit-testing on the canvas.
        let (canvas_bounds, page_bounds) = view.read_with(cx, |v, _| {
            let cb = v.canvas_bounds();
            let pb = v.page_window_bounds(0).expect("page 0 bounds");
            (cb, pb)
        });
        let start_pt = point(
            page_bounds.origin.x + px(96.0),
            page_bounds.origin.y + px(110.0),
        );
        let end_pt = point(
            page_bounds.origin.x + px(280.0),
            page_bounds.origin.y + px(110.0),
        );
        cx.simulate_mouse_down(start_pt, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end_pt, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(end_pt, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        let after_drag = view.read_with(cx, |v, _| v.snapshot());
        assert!(
            after_drag.selection.end > after_drag.selection.start,
            "drag across TextMap line must select non-empty range, got {:?}",
            after_drag.selection
        );

        // 2. Test EntityInputHandler plain typing + Japanese IME pre-edit composition + commit.
        let window_handle = cx.window_handle();
        cx.update_window(window_handle, |_, window, cx| {
            view.update(cx, |v, cx| {
                // Place caret at end of document and type ASCII via EntityInputHandler.
                let end_len = v.snapshot().text.len();
                v.set_selection(end_len, end_len, cx);
                v.replace_text_in_range(None, " ", window, cx);

                // Begin Japanese IME composition ("にほんご").
                v.replace_and_mark_text_in_range(None, "にほんご", None, window, cx);
                let marked = v
                    .marked_text_range(window, cx)
                    .expect("IME marked range active");
                let ime_bounds = v
                    .bounds_for_range(marked.clone(), canvas_bounds, window, cx)
                    .expect("bounds_for_range returns IME popup anchor");
                assert!(f32::from(ime_bounds.size.width) > 0.0);
                assert!(f32::from(ime_bounds.size.height) > 0.0);

                // Commit Japanese IME composition ("日本語").
                v.replace_text_in_range(None, "日本語", window, cx);
                assert!(v.marked_text_range(window, cx).is_none());

                // Verify character_index_for_point round-trip.
                let idx = v.character_index_for_point(start_pt, window, cx);
                assert!(idx.is_some());
            });
        })
        .expect("update window");
        cx.run_until_parked();

        let snap = view.read_with(cx, |v, _| v.snapshot());
        assert!(
            snap.text.to_string().ends_with(" 日本語"),
            "expected committed Japanese IME text, got {:?}",
            snap.text
        );
        assert!(snap.ime_events_seen >= 3);
        assert!(snap.last_ime_bounds.is_some());

        // 3. Test zoom and smooth scroll.
        view.update(cx, |v, cx| {
            v.set_zoom(crate::contract::ZoomLevel::Percent(150), cx);
            v.scroll_by(120.0, cx);
        });
        cx.run_until_parked();
        let zoomed = view.read_with(cx, |v, _| v.snapshot());
        assert!((zoomed.zoom - 1.5).abs() < 0.01);
        assert!(zoomed.scroll_y > 0.0);
    }

    /// Layer 3 headless offscreen screenshot capture on Mesa Lavapipe (`WgpuHeadlessRenderer`).
    #[test]
    fn layer3_headless_lavapipe_offscreen_png() {
        let out = std::env::temp_dir().join("f-office-gpui-phase0-lavapipe.png");
        let img = crate::capture_headless_screenshot(&out, 1100.0, 800.0)
            .expect("headless Lavapipe PNG capture succeeds");
        // HeadlessAppContext defaults to 2x HiDPI scale (2200x1600 physical pixels).
        assert!(img.width() >= 1100 && img.height() >= 800);

        // Verify the rendered PNG contains white page paper, dark rasterized glyph pixels,
        // and blue selection/caret overlay pixels (not a blank or flat surface).
        let mut white_px = 0usize;
        let mut dark_ink_px = 0usize;
        let mut blue_overlay_px = 0usize;
        for px in img.pixels() {
            let [r, g, b, a] = px.0;
            if a == 255 && r > 250 && g > 250 && b > 250 {
                white_px += 1;
            }
            if a == 255 && r < 90 && g < 90 && b < 110 {
                dark_ink_px += 1;
            }
            if a == 255 && b > r.saturating_add(25) && b > 180 {
                blue_overlay_px += 1;
            }
        }
        assert!(
            white_px > 50_000,
            "expected white DOCX page paper, got {white_px}"
        );
        assert!(
            dark_ink_px > 500,
            "expected rendered DOCX glyphs, got {dark_ink_px}"
        );
        assert!(
            blue_overlay_px > 50,
            "expected GPUI blue selection/caret overlay pixels, got {blue_overlay_px}"
        );
    }
}
