//! The rows "Pointer and caret moves" of the contract's edge-case table.

use gpui::{Modifiers, MouseButton, TestAppContext};

use crate::support::{
    caret_point, character_point, open, place_caret, plain, secondary_modifiers, selection, text,
    word_key,
};

/// E27.
#[gpui::test]
fn double_click_selects_word_and_trailing_space(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    let on_two = character_point(&view, cx, 5);
    place_caret(&view, cx, 0);
    cx.simulate_click(on_two, Modifiers::none());
    cx.simulate_click(on_two, Modifiers::none());
    assert_eq!(selection(&view, cx), 4..8, "`two ` with its space");
}

/// E29.
#[gpui::test]
fn triple_click_selects_paragraph(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three", "next"]));
    let on_two = character_point(&view, cx, 5);
    place_caret(&view, cx, 0);
    for _ in 0..3 {
        cx.simulate_click(on_two, Modifiers::none());
    }
    assert_eq!(
        selection(&view, cx),
        0..14,
        "the paragraph with its paragraph mark"
    );
}

/// E31.
#[gpui::test]
fn shift_click_extends_selection(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    let first = caret_point(&view, cx, 1);
    let further = caret_point(&view, cx, 9);
    place_caret(&view, cx, 0);
    cx.simulate_click(first, Modifiers::none());
    assert_eq!(selection(&view, cx), 1..1);
    cx.simulate_click(further, Modifiers::shift());
    assert_eq!(selection(&view, cx), 1..9);
}

/// E32.
#[gpui::test]
fn double_click_drag_extends_by_word(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    let on_one = character_point(&view, cx, 1);
    let on_three = character_point(&view, cx, 9);
    place_caret(&view, cx, 0);
    cx.simulate_click(on_one, Modifiers::none());
    cx.simulate_mouse_down(on_one, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(on_three, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(on_three, MouseButton::Left, Modifiers::none());
    assert_eq!(
        selection(&view, cx),
        0..13,
        "whole words from `one` to `three`"
    );
}

/// E33.
#[gpui::test]
fn ctrl_right_moves_by_word(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two, three"]));
    place_caret(&view, cx, 3);
    let mut stops = Vec::new();
    for _ in 0..3 {
        cx.simulate_keystrokes(&word_key("word-right"));
        stops.push(selection(&view, cx).start);
    }
    assert_eq!(stops, [4, 7, 9], "`two`, then `,`, then `three`");
}

/// E34.
#[gpui::test]
fn ctrl_left_moves_by_word(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    place_caret(&view, cx, 8);
    cx.simulate_keystrokes(&word_key("word-left"));
    assert_eq!(selection(&view, cx), 4..4);
    cx.simulate_keystrokes(&word_key("word-left"));
    assert_eq!(selection(&view, cx), 0..0);
}

/// E35.
#[gpui::test]
fn ctrl_up_down_move_by_paragraph(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one", "two two", "three"]));
    place_caret(&view, cx, 6);
    cx.simulate_keystrokes(&word_key("word-down"));
    assert_eq!(
        selection(&view, cx),
        12..12,
        "the start of the next paragraph"
    );
    place_caret(&view, cx, 6);
    cx.simulate_keystrokes(&word_key("word-up"));
    assert_eq!(
        selection(&view, cx),
        4..4,
        "the start of the current paragraph"
    );
    cx.simulate_keystrokes(&word_key("word-up"));
    assert_eq!(
        selection(&view, cx),
        0..0,
        "the start of the previous paragraph"
    );
}

/// E36.
#[gpui::test]
fn home_end_move_to_line_edges(cx: &mut TestAppContext) {
    let paragraph = "The editor moves the caret to the edges of the line on the page. ".repeat(10);
    let (view, cx) = open(cx, &plain(&[paragraph.trim_end()]));
    let middle = paragraph.len() / 2;
    let middle = middle + paragraph[middle..].find(' ').expect("a space") + 1;
    place_caret(&view, cx, middle);
    cx.simulate_keystrokes("home");
    let home = selection(&view, cx).start;
    place_caret(&view, cx, middle);
    cx.simulate_keystrokes("end");
    let end = selection(&view, cx).start;
    let length = text(&view, cx).len();
    assert!(
        0 < home && home <= middle,
        "Home goes to the start of the caret's line, not of the paragraph: {home}"
    );
    assert!(
        middle < end && end < length,
        "End goes to the end of the caret's line, not of the paragraph: {end} of {length}"
    );
    assert_eq!(
        &paragraph[home - 1..home],
        " ",
        "a line starts after a space"
    );
}

/// E37.
#[gpui::test]
fn up_down_keep_goal_x(cx: &mut TestAppContext) {
    let long = "the quick brown fox jumps over the lazy";
    let (view, cx) = open(cx, &plain(&[long, "ab", long]));
    place_caret(&view, cx, 20);
    cx.simulate_keystrokes("down");
    assert_eq!(selection(&view, cx), 42..42, "the end of the short line");
    cx.simulate_keystrokes("down");
    let third = long.len() + 1 + 2 + 1;
    assert_eq!(
        selection(&view, cx),
        third + 20..third + 20,
        "back at the goal x"
    );
}

/// E30: Ctrl+click away from a link selects the sentence under the pointer with the space after
/// it.
#[gpui::test]
fn ctrl_click_selects_sentence(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["First one. Second one. Third."]));
    let on_second = character_point(&view, cx, 13);
    place_caret(&view, cx, 0);
    let secondary = secondary_modifiers(cx);
    cx.simulate_click(on_second, secondary);
    assert_eq!(
        selection(&view, cx),
        11..23,
        "`Second one. ` with its space"
    );
}
