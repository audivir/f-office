//! An editor of a document in a test window, which the interaction tests and the tests of the
//! view's work share.

use f_office_editor::doc::DocSession;
use f_office_editor::view::EditorView;
use f_office_editor::viewport::Viewport;
use f_office_fonts::FontDb;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

/// An editor of `docx` with the fonts `fonts`, the database and its count of faces, in a focused
/// window of `cx`, with the pages near its viewport drawn.
pub fn open<'a>(
    cx: &'a mut TestAppContext,
    docx: &[u8],
    (fonts, face_count): (FontDb, usize),
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    assert!(face_count > 0, "the tests need fonts");
    let doc = DocSession::open_docx_bytes(fonts, face_count, docx, None)
        .expect("the edit session opens the document");
    open_session(cx, doc)
}

/// An editor of the edit session `doc` in a focused window of `cx`, with the pages near its
/// viewport drawn.
pub fn open_session(
    cx: &mut TestAppContext,
    mut doc: DocSession,
) -> (Entity<EditorView>, &mut VisualTestContext) {
    cx.update(gpui_component::init);
    let viewport = Viewport::open(&mut doc);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let view = EditorView::new(doc, viewport, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    cx.run_until_parked();
    // The first paint gives the viewport its size; the frame after it places the pages.
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    (view, cx)
}
