//! The rows of the contract's "Clipboard and refusals" table on the constructs that the editor
//! keeps but does not edit (E52, E54 to E56): a content control with a content lock, and an
//! inline drawing. The text of a locked content control is text of its paragraph, which no edit
//! may change; a drawing in its text line is one place of that text, the object replacement
//! character, and the pages show its picture.

use f_office_editor::clipboard::PasteKind;
use f_office_editor::contract::{EditRefusal, EditorCommand, Fragment, Refusal};
use f_office_editor::view::EditorView;
use f_office_opc::{Limits, Package};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use crate::support::{
    bold_runs, can_undo, dispatch, open, paste_payload, select, selection, shown_caret_point,
    shown_point, text, with_body,
};

/// "Name: ", a content control with a content lock that holds "Locked", and " end".
const LOCKED: &str = r#"<w:p><w:r><w:t xml:space="preserve">Name: </w:t></w:r><w:sdt><w:sdtPr><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent><w:r><w:t>Locked</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>"#;

/// "See ", a VML rectangle of 24 by 12 points, and " end".
const DRAWING: &str = r##"<w:p><w:r><w:t xml:space="preserve">See </w:t></w:r><w:r><w:pict><v:rect style="width:24pt;height:12pt" fillcolor="#4472C4"/></w:pict></w:r><w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>"##;

/// The character that stands for an inline object in the source's text and in the text that
/// the pages show.
const OBJECT: &str = "\u{FFFC}";

/// E52: typing, Delete and a paste in a content control with a content lock change nothing and
/// add no undo step; the view keeps the session's refusal for the chrome's toast.
#[gpui::test]
fn locked_content_control_refuses_edit(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &with_body(LOCKED));
    let before = "Name: Locked end";
    assert_eq!(text(&view, cx), before);
    let inside = shown_point(&view, cx, 0, "Locked", 2);
    cx.simulate_click(inside, Modifiers::none());
    let locked = EditRefusal::Refused(Refusal::Locked);
    cx.simulate_input("x");
    assert_refused(&view, cx, before, &locked);
    cx.simulate_keystrokes("delete");
    assert_refused(&view, cx, before, &locked);
    paste_payload(&view, cx, Fragment::plain("pasted"), PasteKind::Formatted);
    assert_refused(&view, cx, before, &locked);
    assert_eq!(
        locked.user_message(),
        "This change is not allowed because the selection is locked."
    );
}

/// E54: Backspace just after a drawing takes the whole drawing in one undo step.
#[gpui::test]
fn backspace_deletes_opaque_node_whole(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &with_body(DRAWING));
    assert_eq!(
        text(&view, cx),
        format!("See {OBJECT} end"),
        "the drawing is one place"
    );
    let before = drawings(&view, cx);
    assert_eq!(before.len(), 1);
    let after_drawing = shown_caret_point(&view, cx, 0, " end", 0);
    cx.simulate_click(after_drawing, Modifiers::none());
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&view, cx), "See  end", "the text stays");
    assert!(drawings(&view, cx).is_empty(), "the drawing goes");
    assert_eq!(selection(&view, cx), 4..4);
    dispatch(&view, cx, EditorCommand::Undo);
    assert_eq!(drawings(&view, cx), before, "the drawing comes back");
    assert!(!can_undo(&view, cx), "the drawing went in one step");
}

/// E55: Right before a drawing moves the caret over it as one place.
#[gpui::test]
fn caret_moves_over_opaque_node_as_one_place(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &with_body(DRAWING));
    let before_drawing = shown_caret_point(&view, cx, 0, OBJECT, 0);
    let after_drawing = shown_caret_point(&view, cx, 0, " end", 0);
    cx.simulate_click(before_drawing, Modifiers::none());
    cx.simulate_keystrokes("right");
    let caret_left = view.read_with(cx, |view, _| {
        view.viewport()
            .caret_box()
            .expect("the caret lies on a page near the viewport")
            .left
    });
    let origin = view.read_with(cx, |view, _| view.canvas_bounds().origin);
    let expected = f64::from(f32::from(after_drawing.x - origin.x)) - 0.5;
    assert!(
        (caret_left - expected).abs() < 0.5,
        "the caret stands just after the drawing: {caret_left} against {expected}"
    );
    let after = "See ".len() + OBJECT.len();
    assert_eq!(selection(&view, cx), after..after);
}

/// E56: Bold over text and a drawing makes the text bold, keeps the drawing and refuses
/// nothing. As in Word, the run that holds the drawing takes the format too, so its place is
/// bold with the text around it.
#[gpui::test]
fn formatting_skips_opaque_node(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &with_body(DRAWING));
    let drawing = drawings(&view, cx);
    assert_eq!(drawing.len(), 1);
    let all = text(&view, cx).len();
    select(&view, cx, 0, all);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    assert_eq!(bold_runs(&view, cx), [format!("See {OBJECT} end")]);
    assert_eq!(drawings(&view, cx), drawing, "the drawing does not change");
    assert_eq!(view.read_with(cx, |view, _| view.refusal().cloned()), None);
}

/// The document, the undo list and the view's refusal after a refused edit.
fn assert_refused(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    before: &str,
    refusal: &EditRefusal,
) {
    assert_eq!(text(view, cx), before, "the edit changes nothing");
    assert!(!can_undo(view, cx), "the edit adds no undo step");
    assert_eq!(
        view.read_with(cx, |view, _| view.refusal().cloned())
            .as_ref(),
        Some(refusal),
        "the view keeps the session's refusal for the toast"
    );
}

/// The markup of each VML picture (`w:pict`) of the main document that the session saves, in
/// order.
fn drawings(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<String> {
    let saved = view.read_with(cx, |view, _| {
        view.doc()
            .session()
            .to_docx_bytes()
            .expect("the session saves the document")
    });
    let package = Package::open(&saved, &Limits::default()).expect("the save is a package");
    let xml = String::from_utf8(
        package
            .part("word/document.xml")
            .expect("the main document")
            .to_vec(),
    )
    .expect("UTF-8 markup");
    xml.split("<w:pict>")
        .skip(1)
        .filter_map(|rest| {
            rest.split_once("</w:pict>")
                .map(|(inside, _)| inside.to_owned())
        })
        .collect()
}
