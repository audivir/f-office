//! The caret that the editor draws is where the next edit goes, in a document that Word 2013 and
//! later wrote: after a click in a table cell; after a click below a table, whose paragraphs the
//! session numbers as the pages do; and after arrow keys that go into a table and out of it.

use f_office_docx::testing::{word_2013_paragraph, word_2013_table};
use gpui::{Modifiers, TestAppContext};

use crate::support::{
    assert_caret_is_session_selection, open, place_caret, shown_caret_point, shown_paragraph,
    shown_point, text, with_word_body,
};

/// "Before", a table whose second cell holds a table and markup compatibility with a shown branch
/// of one paragraph and a fallback of two, then "Alpha beta" and "Last".
fn body() -> String {
    let nested = word_2013_table(0xB001, &[word_2013_paragraph(0xB002, "Inner")]);
    let alternate = format!(
        r#"<mc:AlternateContent><mc:Choice Requires="w14">{}</mc:Choice><mc:Fallback>{}{}</mc:Fallback></mc:AlternateContent>"#,
        word_2013_paragraph(0xC001, "Shown"),
        word_2013_paragraph(0xC002, "Fallback one"),
        word_2013_paragraph(0xC003, "Fallback two"),
    );
    let table = word_2013_table(
        0xA001,
        &[
            word_2013_paragraph(0xA002, "Cell one"),
            format!(
                "{nested}{alternate}{}",
                word_2013_paragraph(0xA003, "Cell end")
            ),
        ],
    );
    [
        word_2013_paragraph(0x0001, "Before"),
        table,
        word_2013_paragraph(0x0002, "Alpha beta"),
        word_2013_paragraph(0x0003, "Last"),
    ]
    .concat()
}

/// A click in a table cell puts the caret and the session's selection there, so Enter splits
/// the cell's paragraph where the caret blinks, as in Word.
#[gpui::test]
fn a_click_in_a_word_table_cell_keeps_the_caret_where_the_next_edit_goes(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &with_word_body(&body()));
    place_caret(&view, cx, 2);
    let cell = shown_paragraph(&view, cx, "Cell one");
    let in_cell = shown_point(&view, cx, cell, "Cell one", 2);
    cx.simulate_click(in_cell, Modifiers::none());
    assert_caret_is_session_selection(&view, cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_caret_is_session_selection(&view, cx);
    assert!(
        text(&view, cx).starts_with("Before\nCe\nll one\n"),
        "Enter splits the paragraph of the drawn caret"
    );
}

/// A click below a table and Enter split the clicked paragraph at the clicked place, and the
/// caret blinks at the start of its second part.
#[gpui::test]
fn a_click_below_a_word_table_and_enter_split_the_clicked_paragraph(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &with_word_body(&body()));
    let after = shown_paragraph(&view, cx, "Alpha beta");
    let below = shown_caret_point(&view, cx, after, "Alpha beta", 5);
    cx.simulate_click(below, Modifiers::none());
    assert_caret_is_session_selection(&view, cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let shown: Vec<String> = view.read_with(cx, |view, _| {
        view.doc()
            .story_text(f_office::TextStory::Body)
            .into_iter()
            .map(|paragraph| paragraph.text)
            .collect()
    });
    assert_eq!(
        (
            shown.get(after).map(String::as_str),
            shown.get(after + 1).map(String::as_str)
        ),
        (Some("Alpha"), Some(" beta")),
        "the pages show the clicked paragraph split at the click"
    );
    assert_caret_is_session_selection(&view, cx);
    let focus = view.read_with(cx, |view, _| {
        view.viewport().selection().map(|(_, focus)| focus.at)
    });
    assert_eq!(
        focus.map(|at| (at.paragraph, at.offset)),
        Some((after + 1, 0)),
        "the caret blinks at the start of the second part"
    );
}

/// Down from the paragraph above a table moves the caret into the table's first row, as in Word,
/// and Up moves it back above the table.
#[gpui::test]
fn arrow_keys_move_the_caret_past_a_word_2013_table(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &with_word_body(&body()));
    let cell = shown_paragraph(&view, cx, "Cell one");
    place_caret(&view, cx, 6);
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_caret_is_session_selection(&view, cx);
    let paragraph = |cx: &mut gpui::VisualTestContext| {
        view.read_with(cx, |view, _| {
            view.viewport()
                .selection()
                .map(|(_, focus)| focus.at.paragraph)
        })
    };
    assert_eq!(paragraph(cx), Some(cell), "Down lands in the first cell");
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_caret_is_session_selection(&view, cx);
    assert_eq!(paragraph(cx), Some(0), "Up lands above the table");
}
