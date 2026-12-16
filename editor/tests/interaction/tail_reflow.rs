//! The layout of the paragraphs that wait: an Enter at the start of a long document lays out the
//! pages that the window shows and the page after them in the frame of the edit, and the idle
//! slices after it lay out the rest, a page at a time for at most the time of a slice.

use std::time::Duration;

use f_office_editor::contract::{Affinity, EditPosition, EditorCommand, Selection};
use f_office_editor::doc::{DocSession, load_native_system_fonts};
use f_office_editor::view::EditorView;
use f_office_editor::viewport::Viewport;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::support::{open, place_caret, plain};

/// A document of 400 short paragraphs, more than ten pages.
fn long_document() -> Vec<u8> {
    let lines: Vec<String> = (0..400)
        .map(|line| format!("Line {line}: words to fill the pages."))
        .collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    plain(&lines)
}

/// Checks that the editor's pages are those of the document opened again.
fn assert_pages_of_document(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    view.read_with(cx, |view, _| {
        let bytes = view.session().to_docx_bytes().expect("a DOCX file");
        let (fonts, face_count) = load_native_system_fonts();
        let fresh = DocSession::open_docx_bytes(fonts, face_count, &bytes, None)
            .expect("the document opens");
        let doc = view.doc();
        assert_eq!(doc.layout_pages_count(), fresh.layout_pages_count());
        for page in 0..fresh.layout_pages_count() {
            assert_eq!(
                doc.engine_page(page).map(|page| page.items()),
                fresh.engine_page(page).map(|page| page.items()),
                "page {page}"
            );
        }
    });
}

#[gpui::test]
fn enter_lays_out_the_shown_pages_first_and_the_rest_in_idle_slices(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &long_document());
    place_caret(&view, cx, 0);
    let (waiting, reflowed) = view.update(cx, |view, cx| {
        view.dispatch(EditorCommand::SplitParagraph, cx)
            .expect("the Enter");
        let doc = view.doc();
        let reflowed = doc.last_update().map(|update| update.reflowed_pages);
        (doc.pending_tail_page(), reflowed)
    });
    assert!(waiting.is_some(), "paragraphs wait after the Enter");
    assert!(
        reflowed.is_some_and(|pages| pages <= 3),
        "the Enter laid out the shown pages and the page after them, not {reflowed:?}"
    );
    cx.run_until_parked();
    let waiting = view.read_with(cx, |view, _| view.doc().pending_tail_page());
    assert_eq!(waiting, None, "the idle slices laid out every paragraph");
    assert_pages_of_document(&view, cx);
}

/// Go To of the last page of the long document, opened in steps from its first page before an
/// idle slice ran, lays out the pages through it first and scrolls where it scrolls in the
/// document opened whole, and the idle slices then leave the pages of the document opened whole.
#[gpui::test]
fn go_to_a_page_past_the_pages_of_a_progressive_open_lays_them_out_first(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (fonts, face_count) = load_native_system_fonts();
    let mut whole = DocSession::open_docx_bytes(fonts.clone(), face_count, &long_document(), None)
        .expect("the document opens");
    let last = whole.layout_pages_count() - 1;
    let mut doc = DocSession::open_docx_bytes(fonts, face_count, &long_document(), Some(0))
        .expect("the document opens in steps");
    assert!(
        doc.layout_pages_count() <= last,
        "the open laid out its first pages"
    );
    // The window's first frame gives both viewports the same size, none, before an idle slice
    // can run.
    let mut shown_whole = Viewport::open(&mut whole);
    shown_whole.go_to_page(last);
    let viewport = Viewport::open(&mut doc);
    let (view, cx) = cx.add_window_view(|_, cx| EditorView::new(doc, viewport, cx));
    view.update(cx, |view, cx| {
        assert!(
            view.doc()
                .pending_tail_page()
                .is_some_and(|page| page <= last),
            "the last page waits"
        );
        view.dispatch(EditorCommand::GoToPage(last), cx)
            .expect("Go To");
        assert_eq!(
            view.doc().layout_pages_count(),
            last + 1,
            "Go To laid out the pages"
        );
        assert_eq!(
            (view.viewport().scroll(), view.viewport().current_page()),
            (shown_whole.scroll(), shown_whole.current_page()),
            "Go To scrolls to the last page"
        );
    });
    cx.run_until_parked();
    assert_pages_of_document(&view, cx);
}

/// A session of the long document after an Enter at its start, with the first page as the last
/// page shown, so that paragraphs wait.
fn session_with_waiting_paragraphs() -> DocSession {
    let (fonts, face_count) = load_native_system_fonts();
    let mut doc = DocSession::open_docx_bytes(fonts, face_count, &long_document(), None)
        .expect("the document opens");
    doc.set_viewport_horizon(Some(0));
    let first = doc.source().paragraphs()[0];
    let start = EditPosition::new(first, 0, Affinity::After);
    doc.dispatch(EditorCommand::SetSelection(Selection::caret(start)))
        .expect("the caret at the start");
    doc.dispatch(EditorCommand::SplitParagraph)
        .expect("the Enter");
    assert!(
        doc.pending_tail_page().is_some(),
        "paragraphs wait after the Enter"
    );
    doc
}

#[test]
fn an_idle_slice_lays_out_one_page_at_least_and_more_while_its_time_lasts() {
    let mut doc = session_with_waiting_paragraphs();
    let waiting = doc.pending_tail_page().expect("a page waits");
    assert_eq!(
        doc.step_tail_reflow(Duration::ZERO),
        1,
        "a slice without time lays out one page"
    );
    assert!(
        doc.pending_tail_page().is_some_and(|page| page > waiting),
        "the next page waits"
    );
    let pages = doc.step_tail_reflow(Duration::from_secs(3600));
    assert!(
        pages > 1,
        "a slice with time lays out every page, not {pages}"
    );
    assert_eq!(doc.pending_tail_page(), None, "no paragraph waits");
    assert_eq!(
        doc.step_tail_reflow(Duration::from_secs(3600)),
        0,
        "a slice lays out nothing when no paragraph waits"
    );
}

#[gpui::test]
fn a_change_of_look_keeps_the_view_and_an_edit_at_the_caret_scrolls_back_to_it(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, &long_document());
    place_caret(&view, cx, 0);
    let top = view.read_with(cx, |view, _| view.scroll_y());
    view.update(cx, |view, cx| {
        view.dispatch(EditorCommand::SelectAll, cx)
            .expect("Select All");
        assert_eq!(view.scroll_y(), top, "Select All keeps the view");
        view.dispatch(EditorCommand::ToggleBold, cx)
            .expect("the bold");
        assert_eq!(view.scroll_y(), top, "the bold keeps the view");
        assert!(
            view.doc().pending_tail_page().is_some(),
            "the bold of the whole document laid out no page far past the viewport"
        );
        view.dispatch(EditorCommand::Undo, cx).expect("the undo");
        assert_eq!(view.scroll_y(), top, "the undo of the bold keeps the view");
        view.dispatch(EditorCommand::Redo, cx).expect("the redo");
        assert_eq!(view.scroll_y(), top, "the redo of the bold keeps the view");
    });
    cx.run_until_parked();
    assert_pages_of_document(&view, cx);

    place_caret(&view, cx, 0);
    view.update(cx, |view, cx| {
        view.scroll_by(2_000.0, cx);
        let away = view.scroll_y();
        assert!(away > top, "the scroll moved the view");
        view.dispatch(EditorCommand::DeleteForward, cx)
            .expect("the delete");
        assert!(
            view.scroll_y() < away,
            "the delete scrolled back to the caret"
        );
        view.scroll_by(2_000.0, cx);
        let away = view.scroll_y();
        view.dispatch(EditorCommand::Undo, cx).expect("the undo");
        assert!(
            view.scroll_y() < away,
            "the undo of the delete scrolled back to the caret"
        );
    });
}
