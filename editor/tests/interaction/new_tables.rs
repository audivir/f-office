//! A table that the editor inserts takes what a person types into its cells: right after the
//! insert, after a click in a cell, also in the bottom edge of the view where a drag scrolls it,
//! after Tab, and through Enter and Backspace; and the file that the editor writes holds the
//! cells' text when it opens again.

use std::time::Duration;

use f_office_editor::contract::EditorCommand;
use f_office_editor::doc::{DocSession, load_native_system_fonts};
use gpui::{Modifiers, MouseButton, TestAppContext, point, px};

use crate::support::{
    assert_caret_is_session_selection, caret_point, dispatch, open, place_caret, plain, selection,
    text,
};

/// How long a press lasts before its release: several frames of the moves that the editor
/// sends while a press lasts.
const PRESS: Duration = Duration::from_millis(120);

/// How far right of an empty cell's caret a click lands: in the right part of the cell, away from
/// its empty line.
const RIGHT_PART: f32 = 150.0;

#[gpui::test]
fn a_new_table_takes_typing_clicks_at_the_bottom_edge_tab_and_keeps_its_cells(
    cx: &mut TestAppContext,
) {
    let lines: Vec<String> = (1..=40).map(|line| format!("Line {line}")).collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (view, cx) = open(cx, &plain(&lines));
    let after = text(&view, cx).find("Line 36").expect("line 36") + "Line 36".len();
    place_caret(&view, cx, after);
    dispatch(&view, cx, EditorCommand::InsertTable { rows: 2, cols: 2 });
    cx.simulate_input("Alpha");
    let start = text(&view, cx)
        .find("Alpha\n")
        .expect("the first cell takes the typing");
    // The cells after the first: row 1 column 2, row 2 column 1 and row 2 column 2.
    let (high_right, low_left, low_right) = (start + 6, start + 7, start + 8);
    assert_eq!(&text(&view, cx)[start..low_right + 1], "Alpha\n\n\n\n");

    // Row 2 in the bottom 40 pixels of the view, where a press that drags scrolls it.
    let bottom = view.read_with(cx, |view, _| view.canvas_bounds().bottom());
    let low = caret_point(&view, cx, low_right);
    let by = f32::from(low.y - (bottom - px(15.0)));
    view.update(cx, |view, cx| view.scroll_by(by, cx));
    cx.run_until_parked();
    let low = caret_point(&view, cx, low_right);
    assert!(
        low.y > bottom - px(40.0) && low.y < bottom,
        "row 2 lies at the bottom edge: {low:?} above {bottom:?}"
    );
    place_caret(&view, cx, start + 5);
    let scroll = view.read_with(cx, |view, _| view.scroll_y());
    let press = point(low.x + px(RIGHT_PART), low.y);
    cx.simulate_mouse_down(press, MouseButton::Left, Modifiers::none());
    cx.executor().advance_clock(PRESS);
    cx.run_until_parked();
    cx.simulate_mouse_up(press, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |view, _| view.scroll_y()),
        scroll,
        "a press that stays still does not scroll"
    );
    assert_eq!(
        selection(&view, cx),
        low_right..low_right,
        "the caret in the clicked cell"
    );
    assert_caret_is_session_selection(&view, cx);
    cx.simulate_input("Delta");

    // The cell above it, then Tab to row 2's first cell.
    let high = caret_point(&view, cx, high_right);
    place_caret(&view, cx, start + 5);
    cx.simulate_click(point(high.x + px(RIGHT_PART), high.y), Modifiers::none());
    assert_eq!(selection(&view, cx), high_right..high_right);
    cx.simulate_input("Beta");
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert_eq!(selection(&view, cx), low_left + 4..low_left + 4);
    cx.simulate_input("Gamma");
    let cells = "Alpha\nBeta\nGamma\nDelta\n";
    assert!(text(&view, cx).contains(cells), "{:?}", text(&view, cx));

    // Enter splits the cell's paragraph, and Backspace joins it again.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(text(&view, cx).contains("Gamma\n\nDelta\n"));
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    let edited = text(&view, cx);
    assert!(edited.contains(cells), "{edited:?}");

    // The file that the editor writes opens with the same text in the same cells.
    let bytes = view
        .read_with(cx, |view, _| view.doc().build_docx_bytes())
        .expect("the editor writes the document");
    let (fonts, face_count) = load_native_system_fonts();
    let reopened =
        DocSession::open_docx_bytes(fonts, face_count, &bytes, None).expect("the file opens again");
    assert_eq!(reopened.flat_text().to_string(), edited);
}
