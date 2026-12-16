//! The rows "Typing, formatting, IME and undo" of the contract's edge-case table, with the typing
//! that they rest on.

use std::ops::Range;

use f_office::TextStory;
use f_office_editor::contract::EditorCommand;
use f_office_editor::view::EditorView;
use gpui::{Entity, EntityInputHandler as _, Modifiers, TestAppContext, VisualTestContext, px};

use crate::support::{
    bold_runs, can_undo, caret_point, dispatch, open, place_caret, plain, select, selection, text,
};

/// Typed text goes in at the caret, which follows it.
#[gpui::test]
fn typing_inserts_at_the_caret(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ad"]));
    place_caret(&view, cx, 1);
    cx.simulate_input("bc");
    assert_eq!(text(&view, cx), "abcd");
    assert_eq!(selection(&view, cx), 3..3);
}

/// E43.
#[gpui::test]
fn typing_joins_into_one_undo_step(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&[""]));
    place_caret(&view, cx, 0);
    cx.simulate_input("hello world");
    assert_eq!(text(&view, cx), "hello world");
    dispatch(&view, cx, EditorCommand::Undo);
    assert_eq!(text(&view, cx), "");
    assert!(!can_undo(&view, cx), "the typing was one step");
}

/// E39: Ctrl+B runs the chrome's Bold, which the test dispatches.
#[gpui::test]
fn typing_over_selection_takes_first_character_format(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["abcd"]));
    select(&view, cx, 1, 2);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    select(&view, cx, 1, 3);
    cx.simulate_input("x");
    assert_eq!(text(&view, cx), "axd");
    assert_eq!(bold_runs(&view, cx), ["x"]);
}

/// E40: Ctrl+B runs the chrome's Bold, which the test dispatches.
#[gpui::test]
fn bold_without_selection_formats_whole_word(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two"]));
    place_caret(&view, cx, 5);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    assert_eq!(bold_runs(&view, cx), ["two"]);
}

/// E41: Ctrl+B runs the chrome's Bold, which the test dispatches.
#[gpui::test]
fn bold_at_word_boundary_formats_next_typing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two"]));
    place_caret(&view, cx, 4);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    cx.simulate_input("x");
    assert_eq!(text(&view, cx), "one xtwo");
    assert_eq!(bold_runs(&view, cx), ["x"]);
}

/// E42: Ctrl+B runs the chrome's Bold, which the test dispatches.
#[gpui::test]
fn bold_on_mixed_selection(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["abcd"]));
    select(&view, cx, 1, 2);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    select(&view, cx, 0, 4);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    assert_eq!(bold_runs(&view, cx), ["abcd"]);
}

/// E44: the input method composes three characters; the pages and the source show them, and
/// the composition and its commit go in as one undo step.
#[gpui::test]
fn ime_commit_is_one_undo_step(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ab"]));
    place_caret(&view, cx, 1);
    for composed in ["に", "にほ", "にほん"] {
        compose(&view, cx, composed);
    }
    assert_eq!(
        shown_text(&view, cx),
        "aにほんb",
        "the pages show the composition"
    );
    assert_eq!(
        platform_text(&view, cx),
        ("aにほんb".to_owned(), Some(1..4)),
        "the platform reads the composition in the text"
    );
    assert_eq!(
        text(&view, cx),
        "aにほんb",
        "the composition stands in the source"
    );
    commit(&view, cx, "日本語");
    assert_eq!(text(&view, cx), "a日本語b");
    assert_eq!(selection(&view, cx), 10..10);
    assert_eq!(platform_text(&view, cx).1, None, "the composition ended");
    dispatch(&view, cx, EditorCommand::Undo);
    assert_eq!(text(&view, cx), "ab");
    assert!(!can_undo(&view, cx), "the commit was one step");
}

/// E45: the input method's Escape takes its composition back, as an empty composition; the
/// pages lose it, and the document, the selection and the undo list do not change.
#[gpui::test]
fn ime_cancel_leaves_no_change(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ab"]));
    place_caret(&view, cx, 1);
    compose(&view, cx, "にほ");
    compose(&view, cx, "");
    assert_eq!(shown_text(&view, cx), "ab", "the pages show no composition");
    assert_eq!(platform_text(&view, cx), ("ab".to_owned(), None));
    assert_eq!(text(&view, cx), "ab");
    assert_eq!(selection(&view, cx), 1..1);
    assert!(!can_undo(&view, cx));
}

/// A composition over a selection stands in place of the selected text, and the commit goes in
/// the same undo step.
#[gpui::test]
fn ime_composition_over_a_selection(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["abcd"]));
    select(&view, cx, 1, 3);
    compose(&view, cx, "に");
    assert_eq!(shown_text(&view, cx), "aにd");
    assert_eq!(platform_text(&view, cx), ("aにd".to_owned(), Some(1..2)));
    assert_eq!(text(&view, cx), "aにd");
    commit(&view, cx, "に");
    assert_eq!(text(&view, cx), "aにd");
    dispatch(&view, cx, EditorCommand::Undo);
    assert_eq!(text(&view, cx), "abcd");
}

/// The input method's candidate window anchors at the composed text, whose box the pages give,
/// and the caret stands at the composition's cursor, after the composed text.
#[gpui::test]
fn ime_window_anchors_at_the_composition(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ab"]));
    let start = caret_point(&view, cx, 1);
    compose(&view, cx, "にほ");
    let (composed, caret) = view.update_in(cx, |view, window, cx| {
        let marked = view.marked_text_range(window, cx).expect("a composition");
        let canvas = view.canvas_bounds();
        let composed = view
            .bounds_for_range(marked, canvas, window, cx)
            .expect("the composition's box");
        let caret = view.viewport().caret_box().expect("the caret");
        (composed, canvas.origin.x + px(caret.left as f32))
    });
    assert!(
        (composed.origin.x - (start.x - px(0.5))).abs() < px(0.5),
        "the box starts at the composition's start: {composed:?} against {start:?}"
    );
    assert!(
        composed.size.width > px(10.0),
        "the box holds both characters"
    );
    assert!(
        (caret - composed.right()).abs() < px(0.5),
        "the caret stands after the composed text: {caret:?} against {composed:?}"
    );
}

/// A press of the pointer during a composition commits it, as Word does when the caret moves,
/// and then places the caret.
#[gpui::test]
fn a_press_commits_the_composition(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["ab"]));
    let between = caret_point(&view, cx, 1);
    place_caret(&view, cx, 2);
    compose(&view, cx, "に");
    cx.simulate_click(between, Modifiers::none());
    assert_eq!(text(&view, cx), "abに");
    assert_eq!(selection(&view, cx), 1..1);
    assert_eq!(platform_text(&view, cx).1, None, "the composition ended");
}

/// Inserting a table lays out the pages cleanly, places the caret in cell (0, 0) ready to type,
/// and supports full Undo and Redo of both typing and table insertion.
#[gpui::test]
fn insert_table_lays_out_and_accepts_typing_and_undo_redo(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["After"]));
    place_caret(&view, cx, 0);

    dispatch(&view, cx, EditorCommand::InsertTable { rows: 2, cols: 3 });

    let (layout_err, has_caret, story_len) = view.read_with(cx, |view, _| {
        (
            view.doc().layout_error().map(str::to_owned),
            view.viewport().caret_box().is_some(),
            view.doc().story_text(TextStory::Body).len(),
        )
    });
    assert_eq!(layout_err, None);
    assert!(has_caret, "caret box renders inside cell (0, 0)");
    assert_eq!(story_len, 7, "6 table cells + 1 trailing paragraph");

    cx.simulate_input("Cell A1");
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |view, _| view.doc().story_text(TextStory::Body)[0]
            .text
            .clone()),
        "Cell A1"
    );

    // Undo typing, then undo table insertion, then redo both.
    dispatch(&view, cx, EditorCommand::Undo);
    dispatch(&view, cx, EditorCommand::Undo);
    assert_eq!(shown_text(&view, cx), "After");

    dispatch(&view, cx, EditorCommand::Redo);
    dispatch(&view, cx, EditorCommand::Redo);
    assert_eq!(
        view.read_with(cx, |view, _| view.doc().story_text(TextStory::Body)[0]
            .text
            .clone()),
        "Cell A1"
    );
}

/// Stepping font size by +1 pt / -1 pt (`GrowFontOnePoint` / `ShrinkFontOnePoint`) works on a
/// collapsed caret (both inside a word and at a word boundary via pending format), across
/// multi-run selections, clamps to Word's 1..=1638 pt bounds, and cleanly supports Undo and Redo.
#[gpui::test]
fn grow_and_shrink_font_one_point_on_caret_multirun_clamp_and_undo(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["hello world"]));

    // Collapsed caret inside "hello": +1 pt grows the whole word from 11 pt (22) to 12 pt (24).
    place_caret(&view, cx, 2);
    dispatch(&view, cx, EditorCommand::GrowFontOnePoint);
    assert_eq!(
        view.read_with(cx, |view, _| view
            .session()
            .selection_format()
            .font_size_half_pt),
        Some(24)
    );

    // Caret at word boundary (end of paragraph): +1 pt sets pending format for newly typed text.
    place_caret(&view, cx, 11);
    dispatch(&view, cx, EditorCommand::GrowFontOnePoint);
    cx.simulate_input("!");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "hello world!");
    assert_eq!(
        view.read_with(cx, |view, _| view
            .session()
            .selection_format()
            .font_size_half_pt),
        Some(24)
    );

    // Multi-run selection ("hello" 12 pt bold + " world" 12 pt plain): +1 pt -> 13 pt, -1 pt -> 12 pt.
    select(&view, cx, 0, 5);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    select(&view, cx, 0, 11);
    dispatch(&view, cx, EditorCommand::SetFontSize(24));
    dispatch(&view, cx, EditorCommand::GrowFontOnePoint);
    assert_eq!(
        view.read_with(cx, |view, _| view
            .session()
            .selection_format()
            .font_size_half_pt),
        Some(26)
    );
    dispatch(&view, cx, EditorCommand::ShrinkFontOnePoint);
    assert_eq!(
        view.read_with(cx, |view, _| view
            .session()
            .selection_format()
            .font_size_half_pt),
        Some(24)
    );

    // Undo restores 13 pt; Redo restores 12 pt.
    dispatch(&view, cx, EditorCommand::Undo);
    assert_eq!(
        view.read_with(cx, |view, _| view
            .session()
            .selection_format()
            .font_size_half_pt),
        Some(26)
    );
    dispatch(&view, cx, EditorCommand::Redo);
    assert_eq!(
        view.read_with(cx, |view, _| view
            .session()
            .selection_format()
            .font_size_half_pt),
        Some(24)
    );

    // Clamping at 1 pt (2 half-pt) and 1638 pt (3276 half-pt).
    dispatch(&view, cx, EditorCommand::SetFontSize(2));
    dispatch(&view, cx, EditorCommand::ShrinkFontOnePoint);
    assert_eq!(
        view.read_with(cx, |view, _| view
            .session()
            .selection_format()
            .font_size_half_pt),
        Some(2)
    );
    dispatch(&view, cx, EditorCommand::SetFontSize(3_276));
    dispatch(&view, cx, EditorCommand::GrowFontOnePoint);
    assert_eq!(
        view.read_with(cx, |view, _| view
            .session()
            .selection_format()
            .font_size_half_pt),
        Some(3_276)
    );
}

/// The input method shows `composed` as its composition, its cursor at the end, as the
/// platform's text input does at each key of a composition.
fn compose(view: &Entity<EditorView>, cx: &mut VisualTestContext, composed: &str) {
    view.update_in(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, composed, None, window, cx);
    });
    cx.run_until_parked();
}

/// The input method commits `committed`.
fn commit(view: &Entity<EditorView>, cx: &mut VisualTestContext, committed: &str) {
    view.update_in(cx, |view, window, cx| {
        view.replace_text_in_range(None, committed, window, cx);
    });
    cx.run_until_parked();
}

/// The text that the platform's text input reads, and the composition's UTF-16 range in it.
fn platform_text(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> (String, Option<Range<usize>>) {
    view.update_in(cx, |view, window, cx| {
        let length = view.text_length_utf16(window, cx).expect("its length");
        let text = view
            .text_for_range(0..length, &mut None, window, cx)
            .expect("its text");
        (text, view.marked_text_range(window, cx))
    })
}

/// The body text that the pages show, its paragraphs joined by line ends.
fn shown_text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| {
        let paragraphs = view.doc().story_text(TextStory::Body);
        let texts: Vec<&str> = paragraphs
            .iter()
            .map(|paragraph| paragraph.text.as_str())
            .collect();
        texts.join("\n")
    })
}
