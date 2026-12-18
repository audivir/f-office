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
use f_office_editor::contract::EditorCommand;
use f_office_editor::i18n::{Arg, Catalog, MessageKey, t, t_fmt};
use f_office_editor::theme::{
    KBD_SYMBOLS_FONT_BYTES, KBD_SYMBOLS_FONT_FAMILY, register_ui_fonts, ui_font_fallbacks_for,
};
use gpui::TestAppContext;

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
