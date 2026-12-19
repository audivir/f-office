//! GPUI integration tests for editor chrome i18n:
//! - English compiled-in defaults (zero non-English bytes compiled into the binary)
//! - Localized catalog overrides (`ja`, `zh-Hans`, `ar`) with missing-key fallback to English
//! - Bilingual menu search (`Alt+/`) and shortcut search matching both localized and English labels
//! - Live `setLocale` refresh on a mounted `EditorShell` keeping UI fallback fonts out of `FontDb`
//!   and leaving an opened DOCX's `w:lang` untouched.

use std::borrow::Cow;
use std::path::PathBuf;

use f_office_editor::chrome::command::Command;
use f_office_editor::chrome::command_table::TopMenu;
use f_office_editor::chrome::dialogs::{menu_matches_for, shortcut_sections_for};
use f_office_editor::chrome::toolbar::ToolbarGroup;
use f_office_editor::chrome::{ChromeConfig, EditorShell, bind_keys};
use f_office_editor::contract::{DocHost, EditorCommand, HostAction, HostCapabilities, SyncStatus};
use f_office_editor::doc::load_native_system_fonts;
use f_office_editor::host::{AppHost, font_families, hosted_view, open_document};
use f_office_editor::i18n::{Arg, Catalog, MessageKey, t, t_fmt};
use f_office_editor::theme::{
    KBD_SYMBOLS_FONT_BYTES, KBD_SYMBOLS_FONT_FAMILY, register_ui_fonts, ui_font_fallbacks_for,
};
use gpui::{Focusable as _, TestAppContext, px, size};
use gpui_base::actions::{SelectLeft, SelectRight};

use crate::support::{open_shell, plain};

fn locale_json(code: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("locales")
        .join(format!("{code}.json"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

#[gpui::test]
fn english_default_uses_compiled_en_json_with_zero_overrides(cx: &mut TestAppContext) {
    cx.update(|cx| {
        assert_eq!(Catalog::global(cx).locale(), "en");
        assert_eq!(TopMenu::File.localized_label(cx).as_ref(), "File");
        assert_eq!(
            t(cx, MessageKey::EditorDialogPageSetupTitle).as_ref(),
            "Page setup"
        );
        assert_eq!(
            t_fmt(
                cx,
                MessageKey::CommonPageOfTotal,
                &[("current", Arg::Uint(2)), ("total", Arg::Uint(5))],
            )
            .as_ref(),
            "Page 2 of 5"
        );
        assert_eq!(
            MessageKey::from_key("common.file"),
            Some(MessageKey::CommonFile)
        );
    });
}

#[gpui::test]
fn localized_catalogs_ja_zh_ar_override_and_fallback_to_english(cx: &mut TestAppContext) {
    let ja = Catalog::from_json(
        "ja",
        &locale_json("ja"),
        vec!["Noto Sans CJK JP".to_owned()],
    )
    .expect("ja.json parses");
    let zh = Catalog::from_json(
        "zh-Hans",
        &locale_json("zh-Hans"),
        vec!["Noto Sans CJK SC".to_owned()],
    )
    .expect("zh-Hans.json parses");
    let ar = Catalog::from_json("ar", &locale_json("ar"), Vec::new()).expect("ar.json parses");

    cx.update(|cx| {
        Catalog::set(cx, ja);
        assert_eq!(TopMenu::File.localized_label(cx).as_ref(), "ファイル");
        assert_eq!(
            t(cx, MessageKey::EditorDialogPageSetupTitle).as_ref(),
            "ページ設定"
        );

        Catalog::set(cx, zh);
        assert_eq!(TopMenu::File.localized_label(cx).as_ref(), "文件");
        assert_eq!(
            t(cx, MessageKey::EditorDialogPageSetupTitle).as_ref(),
            "页面设置"
        );

        Catalog::set(cx, ar);
        assert_eq!(TopMenu::File.localized_label(cx).as_ref(), "ملف");
        assert_eq!(
            t(cx, MessageKey::EditorDialogPageSetupTitle).as_ref(),
            "إعداد الصفحة"
        );
        // Arabic CLDR 6-category plural check on editor.pill.words.
        let one = t_fmt(cx, MessageKey::EditorPillWords, &[("count", Arg::Uint(1))]);
        let two = t_fmt(cx, MessageKey::EditorPillWords, &[("count", Arg::Uint(2))]);
        let few = t_fmt(cx, MessageKey::EditorPillWords, &[("count", Arg::Uint(5))]);
        assert_ne!(one, two);
        assert_ne!(two, few);

        // Partial catalog falls back to compiled English for any missing key.
        let partial = Catalog::new(
            "fr",
            vec![("common.file".to_owned(), "Fichier".to_owned())],
            Vec::new(),
        );
        Catalog::set(cx, partial);
        assert_eq!(TopMenu::File.localized_label(cx).as_ref(), "Fichier");
        assert_eq!(TopMenu::Edit.localized_label(cx).as_ref(), "Edit");
    });
}

#[gpui::test]
fn bilingual_menu_search_matches_both_localized_and_english_canonical_labels(
    cx: &mut TestAppContext,
) {
    let ja = Catalog::from_json("ja", &locale_json("ja"), Vec::new()).expect("ja.json parses");
    let zh =
        Catalog::from_json("zh-Hans", &locale_json("zh-Hans"), Vec::new()).expect("zh-Hans parses");

    cx.update(|cx| {
        Catalog::set(cx, ja);
        let ja_native = menu_matches_for("ページ設定", &|_| true, cx);
        assert!(
            ja_native
                .iter()
                .any(|row| row.command == Command::Editor(EditorCommand::OpenPageSetup)),
            "Japanese query should match Page setup"
        );
        let ja_english = menu_matches_for("Page setup", &|_| true, cx);
        assert!(
            ja_english
                .iter()
                .any(|row| row.command == Command::Editor(EditorCommand::OpenPageSetup)),
            "English canonical query should still match Page setup while UI is Japanese"
        );

        Catalog::set(cx, zh);
        let zh_native = menu_matches_for("页面设置", &|_| true, cx);
        assert!(
            zh_native
                .iter()
                .any(|row| row.command == Command::Editor(EditorCommand::OpenPageSetup)),
            "Chinese query should match Page setup"
        );
        let zh_english = menu_matches_for("Increase indent", &|_| true, cx);
        assert!(
            zh_english
                .iter()
                .any(|row| row.command == Command::Editor(EditorCommand::IncreaseIndent)),
            "English canonical query should still match Increase indent while UI is Chinese"
        );

        // Shortcut search also stays bilingual.
        let host = f_office_editor::chrome::browser_keys::KeyHost::current(cx);
        let zh_shortcuts_en = shortcut_sections_for("Bold", host, &|_| true, cx);
        assert!(
            !zh_shortcuts_en.is_empty(),
            "English shortcut query should match under Chinese locale"
        );
        let zh_shortcuts_zh = shortcut_sections_for("加粗", host, &|_| true, cx);
        assert!(
            !zh_shortcuts_zh.is_empty(),
            "Chinese shortcut query should match under Chinese locale"
        );
    });
}

#[gpui::test]
fn live_set_locale_refreshes_mounted_shell_and_keeps_ui_fonts_and_doc_lang_isolated(
    cx: &mut TestAppContext,
) {
    let (rig, cx) = open_shell(cx, &plain(&["Hello world"]));

    let before_bytes = rig.view.read_with(cx, |view, _| {
        view.doc().session().to_docx_bytes().expect("docx bytes")
    });
    let before_fonts = rig
        .shell
        .read_with(cx, |shell, cx| shell.state(cx).fonts.all);
    rig.take_shell_notifies();

    // Switch live to Japanese with a script-specific UI fallback family + UI-only font bytes.
    let ja = Catalog::from_json(
        "ja",
        &locale_json("ja"),
        vec!["Noto Sans CJK JP".to_owned()],
    )
    .expect("ja.json parses");
    cx.update(|window, cx| {
        register_ui_fonts(cx, vec![Cow::Borrowed(KBD_SYMBOLS_FONT_BYTES)])
            .expect("UI font registers in text_system");
        Catalog::set(cx, ja);
        rig.shell
            .update(cx, |shell, cx| shell.refresh_locale(window, cx));
        cx.refresh_windows();
    });
    cx.run_until_parked();

    assert!(
        rig.take_shell_notifies() > 0,
        "live setLocale must notify the mounted EditorShell"
    );
    cx.update(|_, cx| {
        assert_eq!(TopMenu::File.localized_label(cx).as_ref(), "ファイル");
        let fallbacks = ui_font_fallbacks_for(cx);
        let list = fallbacks.fallback_list();
        assert_eq!(list.first().map(String::as_str), Some("Noto Sans CJK JP"));
        assert!(
            list.iter().any(|name| name == KBD_SYMBOLS_FONT_FAMILY),
            "Mac keycap symbol fallback must remain after script UI fallback"
        );
    });

    // UI fallback font bytes must never leak into the document font picker / FontDb.
    let after_fonts = rig
        .shell
        .read_with(cx, |shell, cx| shell.state(cx).fonts.all);
    assert_eq!(after_fonts, before_fonts);
    assert!(
        after_fonts
            .iter()
            .all(|name| name.as_ref() != KBD_SYMBOLS_FONT_FAMILY),
        "UI-only fallback font leaked into document font picker"
    );

    // Switching UI locale must never mutate an existing opened document's XML / w:lang.
    let after_bytes = rig.view.read_with(cx, |view, _| {
        view.doc().session().to_docx_bytes().expect("docx bytes")
    });
    assert_eq!(
        after_bytes, before_bytes,
        "switching UI locale must not modify an existing opened DOCX"
    );

    // Switch live to zh-Hans and back to English cleanly.
    let zh = Catalog::from_json(
        "zh-Hans",
        &locale_json("zh-Hans"),
        vec!["Noto Sans CJK SC".to_owned()],
    )
    .expect("zh-Hans.json parses");
    cx.update(|window, cx| {
        Catalog::set(cx, zh);
        rig.shell
            .update(cx, |shell, cx| shell.refresh_locale(window, cx));
        cx.refresh_windows();
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(TopMenu::File.localized_label(cx).as_ref(), "文件");
    });

    cx.update(|window, cx| {
        Catalog::set(cx, Catalog::english());
        rig.shell
            .update(cx, |shell, cx| shell.refresh_locale(window, cx));
        cx.refresh_windows();
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(TopMenu::File.localized_label(cx).as_ref(), "File");
    });
}

struct EmbeddedHost {
    chrome: ChromeConfig,
}

impl Default for EmbeddedHost {
    fn default() -> Self {
        let mut chrome = ChromeConfig::full();
        chrome.header = false;
        Self { chrome }
    }
}

impl DocHost for EmbeddedHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities::default()
    }

    fn document_title(&self) -> &str {
        "Document1"
    }

    fn sync_status(&self) -> SyncStatus {
        SyncStatus::Saved
    }

    fn send_action(&mut self, _: HostAction) {}

    fn save_docx(&mut self, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

impl AppHost for EmbeddedHost {
    fn chrome_config(&self) -> &ChromeConfig {
        &self.chrome
    }
}

#[gpui::test]
fn rtl_arabic_mirrors_menu_bar_popups_toolbar_and_pills_and_keeps_ltr_unchanged(
    cx: &mut TestAppContext,
) {
    let (rig, cx) = open_shell(cx, &plain(&[""]));

    // Baseline LTR checks: menu bar left-aligned (File < Edit < ... < Help),
    // word-count pill on the bottom-left and page-zoom pill on the bottom-right.
    let ltr_menu_bar = cx.debug_bounds("menu-bar").expect("LTR menu-bar");
    let ltr_file = cx.debug_bounds("menu-File").expect("LTR File");
    let ltr_edit = cx.debug_bounds("menu-Edit").expect("LTR Edit");
    let ltr_help = cx.debug_bounds("menu-Help").expect("LTR Help");
    assert!(
        ltr_file.origin.x < ltr_edit.origin.x && ltr_edit.origin.x < ltr_help.origin.x,
        "LTR menus must read left-to-right: File={ltr_file:?} Edit={ltr_edit:?} Help={ltr_help:?}"
    );
    assert!(
        ltr_menu_bar.origin.x < px(100.0),
        "LTR menu bar must sit near the left edge: {ltr_menu_bar:?}"
    );
    let ltr_words = cx
        .debug_bounds("word-count-pill")
        .expect("LTR word-count-pill");
    let ltr_page_zoom = cx
        .debug_bounds("page-zoom-pill")
        .expect("LTR page-zoom-pill");
    assert!(
        ltr_words.right() < ltr_page_zoom.left(),
        "LTR word-count pill must sit left of page-zoom pill: words={ltr_words:?} zoom={ltr_page_zoom:?}"
    );

    // Switch live to Arabic (RTL).
    let ar = Catalog::from_json(
        "ar",
        &locale_json("ar"),
        vec!["Noto Sans Arabic".to_owned()],
    )
    .expect("ar.json parses");
    cx.update(|window, cx| {
        Catalog::set(cx, ar);
        rig.shell
            .update(cx, |shell, cx| shell.refresh_locale(window, cx));
        cx.refresh_windows();
    });
    cx.run_until_parked();

    // Standalone RTL: menu bar right-aligned (File rightmost -> Help leftmost).
    let rtl_menu_bar = cx.debug_bounds("menu-bar").expect("RTL menu-bar");
    let rtl_file = cx.debug_bounds("menu-File").expect("RTL File");
    let rtl_edit = cx.debug_bounds("menu-Edit").expect("RTL Edit");
    let rtl_view = cx.debug_bounds("menu-View").expect("RTL View");
    let rtl_insert = cx.debug_bounds("menu-Insert").expect("RTL Insert");
    let rtl_format = cx.debug_bounds("menu-Format").expect("RTL Format");
    let rtl_tools = cx.debug_bounds("menu-Tools").expect("RTL Tools");
    let rtl_help = cx.debug_bounds("menu-Help").expect("RTL Help");
    for pair in [
        ("File", rtl_file, "Edit", rtl_edit),
        ("Edit", rtl_edit, "View", rtl_view),
        ("View", rtl_view, "Insert", rtl_insert),
        ("Insert", rtl_insert, "Format", rtl_format),
        ("Format", rtl_format, "Tools", rtl_tools),
        ("Tools", rtl_tools, "Help", rtl_help),
    ] {
        assert!(
            pair.1.origin.x > pair.3.origin.x,
            "RTL menu {} ({:?}) must sit to the right of {} ({:?})",
            pair.0,
            pair.1,
            pair.2,
            pair.3
        );
    }
    assert!(
        rtl_menu_bar.right() > px(1400.0),
        "RTL menu bar must align to the right side under the RTL title: {rtl_menu_bar:?}"
    );

    // RTL toolbar mirrors: History sits on the right, RightEnd collapse chevron on the left.
    let rtl_history = cx
        .debug_bounds(ToolbarGroup::History.selector())
        .expect("RTL toolbar-history");
    let rtl_end = cx
        .debug_bounds(ToolbarGroup::RightEnd.selector())
        .expect("RTL toolbar-right-end");
    assert!(
        rtl_history.left() > rtl_end.right(),
        "RTL toolbar History must sit right of RightEnd: history={rtl_history:?} end={rtl_end:?}"
    );

    // RTL status pills mirror: word count on bottom-right, page/zoom on bottom-left, zero overlap.
    let rtl_words = cx
        .debug_bounds("word-count-pill")
        .expect("RTL word-count-pill");
    let rtl_page_zoom = cx
        .debug_bounds("page-zoom-pill")
        .expect("RTL page-zoom-pill");
    assert!(
        rtl_page_zoom.right() < rtl_words.left(),
        "RTL page-zoom pill must sit left of word-count pill: zoom={rtl_page_zoom:?} words={rtl_words:?}"
    );
    assert!(
        rtl_words.right() == ltr_page_zoom.right(),
        "RTL word-count pill right edge must match LTR page-zoom pill right edge: rtl={rtl_words:?} ltr={ltr_page_zoom:?}"
    );
    assert!(
        rtl_page_zoom.left() == ltr_words.left(),
        "RTL page-zoom pill left edge must match LTR word-count pill left edge: rtl={rtl_page_zoom:?} ltr={ltr_words:?}"
    );

    // Open File menu in RTL: popup anchors cleanly under File's right edge inside the window,
    // and SelectLeft steps visually left to Edit while SelectRight steps visually right to File.
    rig.shell.update_in(cx, |shell, window, cx| {
        shell.open_menu(TopMenu::File, window, cx)
    });
    cx.run_until_parked();
    let popup = cx.debug_bounds("menu-popup").expect("RTL File menu popup");
    assert!(
        popup.right() <= rtl_file.right() + px(2.0),
        "RTL File popup must anchor to File's right edge instead of overflowing right: popup={popup:?} file={rtl_file:?}"
    );
    assert!(
        popup.left() >= px(8.0) && popup.right() <= px(1600.0 - 8.0),
        "RTL File popup must stay inside viewport bounds: {popup:?}"
    );

    cx.dispatch_action(SelectLeft);
    cx.run_until_parked();
    assert_eq!(
        rig.shell.read_with(cx, |shell, _| shell.open_menu_title()),
        Some(TopMenu::Edit),
        "Pressing Left in RTL menu bar moves visually left from File to Edit"
    );
    cx.dispatch_action(SelectRight);
    cx.run_until_parked();
    assert_eq!(
        rig.shell.read_with(cx, |shell, _| shell.open_menu_title()),
        Some(TopMenu::File),
        "Pressing Right in RTL menu bar moves visually right from Edit back to File"
    );

    // Zero-word document formats Arabic "0 كلمة" with the RLM guard so cosmic-text preserves '0'.
    cx.update(|_, cx| {
        let label = t_fmt(cx, MessageKey::EditorPillWords, &[("count", Arg::Uint(0))]);
        assert_eq!(label.as_ref(), "\u{200F}0 كلمة");
    });

    // Switch back to English and verify LTR layout is restored identically.
    cx.update(|window, cx| {
        Catalog::set(cx, Catalog::english());
        rig.shell
            .update(cx, |shell, cx| shell.refresh_locale(window, cx));
        cx.refresh_windows();
    });
    cx.run_until_parked();
    let restored_file = cx.debug_bounds("menu-File").expect("restored LTR File");
    let restored_help = cx.debug_bounds("menu-Help").expect("restored LTR Help");
    assert!(restored_file.origin.x < restored_help.origin.x);
    assert_eq!(restored_file.origin.x, ltr_file.origin.x);
}

#[gpui::test]
fn embedded_header_off_rtl_menu_bar_aligns_right_away_from_top_left_host_buttons(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_component::init);
    let ar = Catalog::from_json(
        "ar",
        &locale_json("ar"),
        vec!["Noto Sans Arabic".to_owned()],
    )
    .expect("ar.json parses");
    cx.update(|cx| Catalog::set(cx, ar));

    let (fonts, face_count) = load_native_system_fonts();
    let families = font_families(&fonts);
    let (doc, viewport) = open_document(&plain(&[""]), fonts, face_count).expect("doc opens");
    let (_shell, cx) = cx.add_window_view(move |window, cx| {
        let hosted = hosted_view(doc, viewport, EmbeddedHost::default(), families, window, cx);
        let _ = bind_keys(&hosted, cx);
        let focus = hosted.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        EditorShell::new(hosted, window, cx)
    });
    cx.simulate_resize(size(px(1280.0), px(800.0)));
    cx.run_until_parked();

    let header_area = cx
        .debug_bounds("header-area")
        .expect("embedded header-area");
    let menu_bar = cx.debug_bounds("menu-bar").expect("embedded RTL menu-bar");
    let file = cx.debug_bounds("menu-File").expect("embedded RTL File");
    let help = cx.debug_bounds("menu-Help").expect("embedded RTL Help");

    // In embedded mode (`header: false`, like /docs?lang=ar), the 40px mark spacer sits on the far
    // right (`16 + 40 + 12 = 68px` from right edge, minus 6px text inset -> `62px` from right edge),
    // leaving the entire left half free for React host buttons (`فتح ملف DOCX`, theme, globe).
    assert!(
        file.origin.x > help.origin.x,
        "Embedded RTL menus must read right-to-left: File={file:?} Help={help:?}"
    );
    let right_inset = header_area.right() - menu_bar.right();
    assert!(
        (right_inset - px(62.0)).abs() < px(1.0),
        "Embedded RTL menu bar right inset must mirror LTR's 62px left inset (got {right_inset:?}, header={header_area:?}, menu_bar={menu_bar:?})"
    );
    assert!(
        menu_bar.left() > px(640.0),
        "Embedded RTL menu bar must stay clear of top-left React host buttons: {menu_bar:?}"
    );
}
