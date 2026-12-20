//! The clipboard rows of the edge-case table (E46 to E51): copy, cut and paste through the
//! clipboard router. The desktop clipboard of GPUI's test platform holds the plain text and the
//! internal fragment; the browser's paste event gives the router every format, which
//! `EditorView::paste_payload` takes as the browser's paste listener does.

use f_office_editor::clipboard::{self, PasteKind};
use f_office_editor::contract::{CommandOutcome, EditorCommand, Fragment};
use f_office_editor::view::EditorView;
use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext};

use crate::support::{
    bold_runs, can_undo, dispatch, open, paste_payload, plain, secondary_key, select, text,
};

/// A document of `one two` and `end` whose `two` is bold, with the caret at the end of `end`.
fn bold_two(cx: &mut TestAppContext) -> (Entity<EditorView>, &mut VisualTestContext) {
    let (view, cx) = open(cx, &plain(&["one two", "end"]));
    select(&view, cx, 4, 7);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    select(&view, cx, 11, 11);
    (view, cx)
}

/// The internal fragment of a copy of `two`, bold, from the document of [`bold_two`].
fn fragment_of_bold_two(cx: &mut TestAppContext) -> String {
    let (view, cx) = bold_two(cx);
    select(&view, cx, 4, 7);
    dispatch(&view, cx, EditorCommand::Copy);
    let item = cx
        .read_from_clipboard()
        .expect("the copy is on the clipboard");
    let fragment = clipboard::payload_of_item(&item).ooxml;
    assert!(!fragment.is_empty(), "the copy has an internal fragment");
    fragment
}

/// E46: the internal fragment is pasted with its formatting, before the HTML and the plain text:
/// from the desktop clipboard by Ctrl+V, and from all three formats of the browser's paste event.
#[gpui::test]
fn paste_prefers_internal_fragment(cx: &mut TestAppContext) {
    let fragment = fragment_of_bold_two(cx);
    let (view, cx) = bold_two(cx);
    cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
        "plain".to_owned(),
        fragment.clone(),
    ));
    cx.simulate_keystrokes(&secondary_key("secondary-v"));
    assert_eq!(text(&view, cx), "one two\nendtwo");
    assert_eq!(bold_runs(&view, cx), ["two", "two"]);

    let payload = Fragment::new(fragment, "<p>html</p>".to_owned(), "plain".to_owned());
    paste_payload(&view, cx, payload, PasteKind::Formatted);
    assert_eq!(text(&view, cx), "one two\nendtwotwo");
    assert_eq!(bold_runs(&view, cx), ["two", "twotwo"]);
}

/// E47: without an internal fragment, the sanitized HTML from another app is pasted with its
/// formatting, not the plain text.
#[gpui::test]
fn paste_uses_html_without_fragment(cx: &mut TestAppContext) {
    let (view, cx) = bold_two(cx);
    let payload = Fragment::new(
        String::new(),
        "<p><b>bold</b> text</p>".to_owned(),
        "plain".to_owned(),
    );
    paste_payload(&view, cx, payload, PasteKind::Formatted);
    assert_eq!(text(&view, cx), "one two\nendbold text");
    assert_eq!(bold_runs(&view, cx), ["two", "bold"]);
}

/// E48: plain text with two line ends and a tab, pasted by Ctrl+V at a bold caret, makes three
/// paragraphs with the formatting at the caret, and the tab stays a tab.
#[gpui::test]
fn paste_plain_text_splits_paragraphs(cx: &mut TestAppContext) {
    let (view, cx) = bold_two(cx);
    select(&view, cx, 7, 7);
    cx.write_to_clipboard(ClipboardItem::new_string(
        "a\tb\r\nsecond\r\nthird".to_owned(),
    ));
    cx.simulate_keystrokes(&secondary_key("secondary-v"));
    assert_eq!(text(&view, cx), "one twoa\tb\nsecond\nthird\nend");
    assert_eq!(bold_runs(&view, cx), ["twoa\tb", "second", "third"]);
}

/// E49: Ctrl+Shift+V pastes the plain text only, with the formatting at the caret, also when the
/// clipboard holds an internal fragment.
#[gpui::test]
fn paste_text_only_ignores_formats(cx: &mut TestAppContext) {
    let fragment = fragment_of_bold_two(cx);
    let (view, cx) = bold_two(cx);
    cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
        "plain".to_owned(),
        fragment,
    ));
    cx.simulate_keystrokes(&secondary_key("secondary-shift-v"));
    assert_eq!(text(&view, cx), "one two\nendplain");
    assert_eq!(bold_runs(&view, cx), ["two"]);
}

/// E50: a copy writes its formats in one write: the session gives all three, and the desktop
/// clipboard gets the plain text, its lines ending with CR LF, and the internal fragment.
#[gpui::test]
fn copy_writes_all_formats(cx: &mut TestAppContext) {
    let (view, cx) = bold_two(cx);
    select(&view, cx, 4, 11);
    let outcome = view
        .update(cx, |view, cx| view.dispatch(EditorCommand::Copy, cx))
        .expect("the session copies the selection");
    let CommandOutcome::Clipboard { payload, mutated } = outcome else {
        panic!("a copy gives the clipboard's formats, not {outcome:?}");
    };
    assert!(!mutated, "a copy changes nothing");
    let kinds: Vec<&str> = clipboard::typed_formats(&payload)
        .iter()
        .map(|(kind, _)| *kind)
        .collect();
    assert_eq!(
        kinds,
        [
            clipboard::FRAGMENT_TYPE,
            clipboard::HTML_TYPE,
            clipboard::TEXT_TYPE
        ]
    );
    let item = cx
        .read_from_clipboard()
        .expect("the copy is on the clipboard");
    assert_eq!(item.text().as_deref(), Some("two\r\nend"));
    assert_eq!(clipboard::payload_of_item(&item).ooxml, payload.ooxml);
    assert_eq!(text(&view, cx), "one two\nend");
}

/// E51: a cut puts the copy of E50 on the clipboard and deletes the selection in one undo step.
#[gpui::test]
fn cut_is_one_undo_step(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two", "end"]));
    select(&view, cx, 4, 11);
    dispatch(&view, cx, EditorCommand::Cut);
    assert_eq!(text(&view, cx), "one ");
    let item = cx
        .read_from_clipboard()
        .expect("the cut is on the clipboard");
    assert_eq!(item.text().as_deref(), Some("two\r\nend"));
    dispatch(&view, cx, EditorCommand::Undo);
    assert_eq!(text(&view, cx), "one two\nend");
    assert!(!can_undo(&view, cx), "the cut was one step");
}
