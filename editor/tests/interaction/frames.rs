//! What the frame of an edit shows: a keystroke or a Bold that changes a small band of a drawn
//! page draws that band at once, in the frame of the edit, and the page previews wait for the
//! edits' pause.

use std::time::Duration;

use f_office_editor::contract::EditorCommand;
use f_office_editor::view::EditorView;
use f_office_editor::viewport::EDIT_PAUSE_MS;
use f_office_editor::viewport::Strips;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::support::{open, place_caret, plain, select};

/// The strips of the first page's drawing.
fn first_page_image(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Strips {
    view.read_with(cx, |view, _| {
        view.viewport()
            .drawings()
            .drawing(0)
            .expect("the first page is drawn")
            .strips()
            .clone()
    })
}

/// Runs `command` and reads, before any later frame or raster response, whether the first page's
/// drawing changed from `before` and whether a drawing waits for the raster worker.
fn edit_in_one_frame(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    command: EditorCommand,
    before: &Strips,
) -> (bool, bool) {
    view.update(cx, |view, cx| {
        view.dispatch(command, cx).expect("the edit");
        let now = view
            .viewport()
            .drawings()
            .drawing(0)
            .expect("the first page is drawn")
            .strips();
        (!now.same_as(before), view.viewport().is_drawing())
    })
}

#[gpui::test]
fn a_keystroke_draws_its_band_in_its_own_frame(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["The quick brown fox", "jumps over"]));
    place_caret(&view, cx, 3);
    let before = first_page_image(&view, cx);
    let (redrawn, waiting) = edit_in_one_frame(
        &view,
        cx,
        EditorCommand::InsertText("x".to_owned()),
        &before,
    );
    assert!(redrawn, "the keystroke's band is drawn with the keystroke");
    assert!(!waiting, "no drawing waits for a later frame");
}

#[gpui::test]
fn a_bold_word_is_drawn_in_its_own_frame(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three", "end"]));
    select(&view, cx, 4, 7);
    let before = first_page_image(&view, cx);
    let (redrawn, waiting) = edit_in_one_frame(&view, cx, EditorCommand::ToggleBold, &before);
    assert!(redrawn, "the bold word is drawn with the command");
    assert!(!waiting, "no drawing waits for a later frame");
}

#[gpui::test]
fn page_previews_wait_for_the_pause_of_the_edits(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["The quick brown fox"]));
    let has_preview = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| view.viewport().drawings().has_preview(0))
    };
    assert!(
        has_preview(&view, cx),
        "the opening draws the page's preview"
    );
    place_caret(&view, cx, 3);
    cx.simulate_input("x");
    cx.run_until_parked();
    assert!(
        !has_preview(&view, cx),
        "the keystroke puts the preview off"
    );
    cx.executor()
        .advance_clock(Duration::from_millis(EDIT_PAUSE_MS));
    cx.run_until_parked();
    assert!(has_preview(&view, cx), "the pause of the edits draws it");
}

#[gpui::test]
fn the_frame_of_a_typed_letter_and_of_a_caret_key_shows_each_input(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["The quick brown fox", "jumps over"]));
    place_caret(&view, cx, 3);
    let report = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| view.latency_report())
    };
    assert!(report(&view, cx).records.is_empty(), "no input yet");
    cx.simulate_input("x");
    cx.simulate_keystrokes("left");
    let shown = report(&view, cx);
    assert_eq!(
        (
            shown.summary.waiting,
            shown.summary.shown,
            shown.summary.unpresented
        ),
        (0, 2, 0),
        "the canvas update of each input's frame showed it: {shown:?}"
    );
    let [typed, moved] = shown.records.as_slice() else {
        panic!("two inputs: {shown:?}");
    };
    assert_eq!(typed.command.as_deref(), Some("InsertText"));
    assert!(typed.changed_pages(), "the letter changed its page");
    let drawing = typed.presented_by.expect("a drawing of the page showed it");
    assert!(
        typed.stamps.layout_ready_at.is_some() && typed.stamps.raster_ready_at.is_some(),
        "{typed:?}"
    );
    let generation = view.read_with(cx, |view, _| view.viewport().viewport_generation());
    assert_eq!(drawing.viewport_generation, generation);
    assert_eq!(
        moved.command, None,
        "a caret key gives the session no command"
    );
    assert!(!moved.changed_pages(), "{moved:?}");
    assert!(moved.stamps.canvas_updated_at.is_some(), "{moved:?}");
}
