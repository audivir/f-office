//! Proof tests for the embedded Mac keycap symbol fallback font (`editor/assets/fonts/kbd-symbols.ttf`).
//!
//! Verifies:
//! 1. The subsetted TTF stays tiny (< 10 KB) and maps every macOS/iOS shortcut symbol emitted by
//!    `gpui_component::kbd::Kbd::format_for_os` to a real non-zero glyph ID with vector outlines.
//! 2. The UI symbol font is never exposed in `font_families()` (the document font picker).
//! 3. GPUI's real `CosmicTextSystem` (`gpui_platform::current_text_system()`) shapes `"⌘O"`,
//!    `"⇧⌘E"`, `"⌥⌘⌫"`, `"⌃⌘⏎"`, and `"⎋"` with zero `.notdef` glyphs, routing Mac symbols
//!    specifically to `F-Office Kbd Symbols` via `theme::ui_font_fallbacks()` while keeping
//!    ASCII letters on the primary UI font.

use std::borrow::Cow;
use std::sync::Arc;

use f_office_editor::chrome::icons::IconAssets;
use f_office_editor::doc::{BUNDLED_UI_FONT_FAMILY, bundled_ui_font_faces};
use f_office_editor::host::font_families;
use f_office_editor::theme::{
    KBD_SYMBOL_CHARS, KBD_SYMBOLS_FONT_BYTES, KBD_SYMBOLS_FONT_FAMILY, register_kbd_symbol_font,
    ui_font_fallbacks,
};
use f_office_fonts::FontDb;
use gpui::{Font, FontRun, HeadlessAppContext, Keystroke, OperatingSystem, SharedString, px};
use gpui_component::kbd::Kbd;

#[test]
fn embedded_kbd_symbols_ttf_maps_every_mac_symbol_and_stays_out_of_picker() {
    assert!(
        KBD_SYMBOLS_FONT_BYTES.len() < 10_240,
        "expected tiny subset < 10 KB, got {} bytes",
        KBD_SYMBOLS_FONT_BYTES.len()
    );

    let mut symbol_db = FontDb::new();
    let faces = symbol_db
        .add_font(KBD_SYMBOLS_FONT_BYTES.to_vec())
        .expect("embedded kbd-symbols.ttf parses cleanly");
    assert_eq!(faces.len(), 1);
    let font_id = faces[0];
    let info = symbol_db.info(font_id).expect("face info");
    assert_eq!(info.family, KBD_SYMBOLS_FONT_FAMILY);

    // Every advertised symbol code point maps to a non-.notdef glyph with real outlines.
    for ch in KBD_SYMBOL_CHARS {
        let gid = symbol_db.glyph_id(font_id, ch);
        assert!(
            matches!(gid, Some(id) if id != 0),
            "symbol {ch:?} (U+{:04X}) missing or .notdef: {gid:?}",
            ch as u32
        );
        let outline = symbol_db
            .outline(font_id, gid.unwrap())
            .expect("outline parses");
        assert!(
            !outline.is_empty(),
            "symbol {ch:?} (U+{:04X}) has empty vector outline",
            ch as u32
        );
    }

    // Every non-ASCII symbol emitted by gpui-component's Kbd::format_for_os on macOS is covered.
    for key in [
        "cmd-o",
        "cmd-p",
        "cmd-ctrl-alt-shift-e",
        "backspace",
        "delete",
        "escape",
        "enter",
        "left",
        "right",
        "up",
        "down",
    ] {
        let formatted = Kbd::format_for_os(&Keystroke::parse(key).unwrap(), OperatingSystem::Mac);
        for ch in formatted.chars().filter(|c| !c.is_ascii()) {
            let gid = symbol_db.glyph_id(font_id, ch);
            assert!(
                matches!(gid, Some(id) if id != 0),
                "Kbd::format_for_os({key:?}, Mac) emitted uncovered symbol {ch:?} (U+{:04X})",
                ch as u32
            );
        }
    }

    // Normal document FontDb (never given KBD_SYMBOLS_FONT_BYTES) never lists it in the picker.
    let doc_fonts = FontDb::new();
    let picker = font_families(&doc_fonts);
    assert!(
        picker
            .iter()
            .all(|name| name.as_ref() != KBD_SYMBOLS_FONT_FAMILY),
        "UI symbol font leaked into document font picker"
    );
}

#[test]
fn gpui_text_system_resolves_mac_shortcuts_via_embedded_fallback() {
    let platform_ts = gpui_platform::current_text_system();
    let mut cx = HeadlessAppContext::with_platform(
        platform_ts.clone(),
        Arc::new(IconAssets),
        gpui_platform::current_headless_renderer,
    );
    let primary_bytes = bundled_ui_font_faces()
        .into_iter()
        .next()
        .expect("bundled Arimo CF Regular TTF present");
    cx.text_system()
        .add_fonts(vec![Cow::Borrowed(primary_bytes)])
        .expect("primary UI font registers");
    cx.update(|cx| {
        register_kbd_symbol_font(cx).expect("embedded kbd symbol font registers");
        // Idempotent second registration succeeds.
        register_kbd_symbol_font(cx).expect("idempotent re-registration");
    });

    let primary_font = Font {
        family: SharedString::from(BUNDLED_UI_FONT_FAMILY),
        fallbacks: Some(ui_font_fallbacks()),
        ..Font::default()
    };
    let symbol_font = Font {
        family: SharedString::from(KBD_SYMBOLS_FONT_FAMILY),
        ..Font::default()
    };

    let primary_id = cx.text_system().resolve_font(&primary_font);
    let symbol_id = cx.text_system().resolve_font(&symbol_font);
    assert_ne!(primary_id, symbol_id);

    // Primary bundled UI font lacks ⌘; GPUI must resolve it via our embedded fallback font while
    // keeping ASCII letters on the primary UI font.
    assert!(
        platform_ts.glyph_for_char(primary_id, '⌘').is_none(),
        "test premise: primary UI font lacks ⌘"
    );

    for sample in ["⌘O", "⌘P", "⌘m", "⇧⌘E", "⌥⌘⌫", "⌃⌘⏎", "⎋", "←→↑↓"]
    {
        let layout = platform_ts.layout_line(
            sample,
            px(12.0),
            &[FontRun {
                len: sample.len(),
                font_id: primary_id,
            }],
        );
        let glyphs: Vec<_> = layout
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(move |g| (run.font_id, g)))
            .collect();
        assert_eq!(
            glyphs.len(),
            sample.chars().count(),
            "unexpected glyph count for {sample:?}"
        );
        for (font_id, glyph) in glyphs {
            let ch = sample[glyph.index..].chars().next().expect("char at index");
            assert_ne!(
                glyph.id.0, 0,
                "rendered .notdef box for {ch:?} in {sample:?}"
            );
            if platform_ts.glyph_for_char(primary_id, ch).is_some() {
                assert_eq!(
                    font_id, primary_id,
                    "char {ch:?} in {sample:?} should stay on primary UI font"
                );
            } else {
                assert_eq!(
                    font_id, symbol_id,
                    "Mac symbol {ch:?} in {sample:?} must resolve to {KBD_SYMBOLS_FONT_FAMILY}"
                );
            }
        }
    }
}
