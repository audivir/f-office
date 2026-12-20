//! The rows "Delete and Backspace" of the contract's edge-case table.

use f_office_editor::contract::{Alignment, BuiltInStyle, EditorCommand};
use gpui::TestAppContext;

use crate::support::{
    alignments, built, can_undo, document, open, paragraphs, place_caret, plain, select, selection,
    text, typed, word_key,
};

/// E01.
#[gpui::test]
fn backspace_at_paragraph_start_joins_previous(cx: &mut TestAppContext) {
    let docx = document(&[("ab", Alignment::Center), ("cd", Alignment::End)]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 3);
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&view, cx), "abcd");
    assert_eq!(selection(&view, cx), 2..2);
    assert_eq!(alignments(&view, cx), [Some(Alignment::Center)]);
}

/// E02.
#[gpui::test]
fn backspace_after_empty_paragraph_keeps_heading(cx: &mut TestAppContext) {
    let docx = built(&[
        EditorCommand::SplitParagraph,
        EditorCommand::ApplyStyle(BuiltInStyle::Heading(1)),
        typed("Head"),
    ]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 1);
    cx.simulate_keystrokes("backspace");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(paragraphs.len(), 1, "the empty paragraph goes");
    assert_eq!(paragraphs[0].0, "Head");
    assert_eq!(
        paragraphs[0].1.style_id.as_deref(),
        Some("Heading1"),
        "Heading 1 stays"
    );
    assert_eq!(selection(&view, cx), 0..0);
}

/// E03.
#[gpui::test]
fn backspace_at_story_start_does_nothing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ab", "cd"]));
    place_caret(&view, cx, 0);
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&view, cx), "ab\ncd");
    assert_eq!(selection(&view, cx), 0..0);
    assert!(!can_undo(&view, cx), "no undo step");
}

/// E07.
#[gpui::test]
fn delete_at_paragraph_end_joins_next(cx: &mut TestAppContext) {
    let docx = document(&[("ab", Alignment::Center), ("cd", Alignment::End)]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 2);
    cx.simulate_keystrokes("delete");
    assert_eq!(text(&view, cx), "abcd");
    assert_eq!(selection(&view, cx), 2..2);
    assert_eq!(alignments(&view, cx), [Some(Alignment::Center)]);
}

/// E08.
#[gpui::test]
fn delete_at_story_end_does_nothing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ab", "cd"]));
    place_caret(&view, cx, 5);
    cx.simulate_keystrokes("delete");
    assert_eq!(text(&view, cx), "ab\ncd");
    assert_eq!(selection(&view, cx), 5..5);
    assert!(!can_undo(&view, cx), "no undo step");
}

/// E10.
#[gpui::test]
fn delete_selection_across_paragraphs_keeps_first_properties(cx: &mut TestAppContext) {
    let docx = document(&[("ab", Alignment::Center), ("cd", Alignment::End)]);
    let (view, cx) = open(cx, &docx);
    select(&view, cx, 1, 4);
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&view, cx), "ad");
    assert_eq!(selection(&view, cx), 1..1);
    assert_eq!(alignments(&view, cx), [Some(Alignment::Center)]);
}

/// E11.
#[gpui::test]
fn ctrl_backspace_deletes_previous_word(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ab cd"]));
    place_caret(&view, cx, 3);
    cx.simulate_keystrokes(&word_key("word-backspace"));
    assert_eq!(text(&view, cx), "cd");
    assert_eq!(selection(&view, cx), 0..0);
}

/// E12.
#[gpui::test]
fn ctrl_delete_deletes_to_next_word(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ab cd"]));
    place_caret(&view, cx, 2);
    cx.simulate_keystrokes(&word_key("word-delete"));
    assert_eq!(text(&view, cx), "abcd");
    assert_eq!(selection(&view, cx), 2..2);
}

/// E04.
#[gpui::test]
fn backspace_removes_first_line_indent(cx: &mut TestAppContext) {
    let docx = built(&[
        typed("one"),
        EditorCommand::SplitParagraph,
        EditorCommand::SetIndents {
            left_twips: None,
            right_twips: None,
            first_line_twips: Some(720),
        },
        typed("two"),
    ]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 4);
    cx.simulate_keystrokes("backspace");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(paragraphs.len(), 2, "the text does not join");
    assert_eq!(paragraphs[1].0, "two");
    assert_eq!(paragraphs[1].1.indent_first_line_twips.unwrap_or(0), 0);
}

/// A document of `one` and the list item `two`.
fn item_after_body() -> Vec<u8> {
    built(&[
        typed("one"),
        EditorCommand::SplitParagraph,
        typed("two"),
        EditorCommand::ToggleBulletedList,
    ])
}

/// E05.
#[gpui::test]
fn backspace_at_list_item_start_removes_number(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &item_after_body());
    assert!(paragraphs(&view, cx)[1].1.num_id.is_some(), "a list item");
    place_caret(&view, cx, 4);
    cx.simulate_keystrokes("backspace");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(text(&view, cx), "one\ntwo");
    assert_eq!(
        paragraphs[1].1.num_id, None,
        "the paragraph leaves the list"
    );
    assert!(
        paragraphs[1]
            .1
            .indent_left_twips
            .is_some_and(|left| left > 0),
        "its text stays at the same place"
    );
}

/// E06.
#[gpui::test]
fn backspace_after_number_removal_outdents_then_joins(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &item_after_body());
    place_caret(&view, cx, 4);
    cx.simulate_keystrokes("backspace backspace");
    let after_two = paragraphs(&view, cx);
    assert_eq!(after_two.len(), 2);
    assert_eq!(
        after_two[1].1.indent_left_twips.unwrap_or(0),
        0,
        "the indent goes"
    );
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&view, cx), "onetwo");
}

/// E09.
#[gpui::test]
fn delete_at_list_item_end_joins_next_item(cx: &mut TestAppContext) {
    let docx = built(&[
        typed("one"),
        EditorCommand::SplitParagraph,
        typed("two"),
        EditorCommand::SelectAll,
        EditorCommand::ToggleBulletedList,
    ]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 3);
    cx.simulate_keystrokes("delete");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(paragraphs.len(), 1);
    assert_eq!(paragraphs[0].0, "onetwo");
    assert!(
        paragraphs[0].1.num_id.is_some(),
        "the first item stays an item"
    );
}
