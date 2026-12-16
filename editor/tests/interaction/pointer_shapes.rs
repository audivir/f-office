//! The pointer's shape over the document view: the I-beam over the text of the pages, the
//! pointing hand over a hyperlink while Ctrl is held, the arrow over the desk, the margins and the
//! blank space of a page, the I-beam over the whole window while a press selects, and the arrow
//! over the whole window while the editor page menu is open. Each test reads the shape that the
//! view's last frame set.

use f_office_editor::view::{EditorView, PointerShape};
use gpui::{
    CursorStyle, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px,
};

use crate::support::{caret_point, character_point, linked, open, plain};

/// The shape that the view's last frame set.
fn shape(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> PointerShape {
    view.read_with(cx, |view, _| view.pointer_shape())
}

/// `style` over the document view alone.
const fn over_view(style: CursorStyle) -> PointerShape {
    PointerShape {
        style,
        whole_window: false,
    }
}

/// `style` over the whole window.
const fn over_window(style: CursorStyle) -> PointerShape {
    PointerShape {
        style,
        whole_window: true,
    }
}

/// Moves the pointer to `at` with no button held and with `modifiers`.
fn hover(cx: &mut VisualTestContext, at: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_mouse_move(at, None, modifiers);
    cx.run_until_parked();
}

/// A point on the desk left of the first page, halfway between the view's left edge and the
/// page's, level with the page's first line.
fn desk_point(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Point<Pixels> {
    view.read_with(cx, |view, _| {
        let page = view
            .page_window_bounds(0)
            .expect("the first page is placed");
        let canvas = view.canvas_bounds();
        assert!(
            page.origin.x - canvas.origin.x > px(4.0),
            "the desk shows left of the page"
        );
        point(
            (canvas.origin.x + page.origin.x) / 2.0,
            page.origin.y + px(100.0),
        )
    })
}

/// Ctrl, or Cmd on a Mac: the key that follows a link with a click.
fn follow_key(cx: &mut VisualTestContext) -> Modifiers {
    cx.update(|_, cx| Modifiers::secondary_key(cx))
}

#[gpui::test]
fn the_i_beam_over_text_and_the_arrow_over_the_margins_and_blank_space(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    let on_two = character_point(&view, cx, 5);
    let after_three = caret_point(&view, cx, 13);
    let page = view.read_with(cx, |view, _| {
        view.page_window_bounds(0)
            .expect("the first page is placed")
    });
    let places = [
        ("the desk", desk_point(&view, cx)),
        (
            "the left margin, level with the line",
            point(page.origin.x + px(20.0), on_two.y),
        ),
        (
            "beside the end of the line",
            point(after_three.x + px(40.0), on_two.y),
        ),
        (
            "the blank space under the text",
            point(on_two.x, page.origin.y + page.size.height / 2.0),
        ),
    ];

    hover(cx, on_two, Modifiers::none());
    assert_eq!(shape(&view, cx), over_view(CursorStyle::IBeam), "on a word");
    for (name, at) in places {
        hover(cx, at, Modifiers::none());
        assert_eq!(shape(&view, cx), over_view(CursorStyle::Arrow), "{name}");
        hover(cx, on_two, Modifiers::none());
        assert_eq!(
            shape(&view, cx),
            over_view(CursorStyle::IBeam),
            "back on the word from {name}"
        );
    }
}

#[gpui::test]
fn ctrl_over_a_link_shows_the_pointing_hand(cx: &mut TestAppContext) {
    let (view, cx) = open(
        cx,
        &linked("see example here", 4..11, "https://example.com/"),
    );
    let on_link = caret_point(&view, cx, 6);
    let on_here = character_point(&view, cx, 13);
    let follow = follow_key(cx);

    hover(cx, on_link, Modifiers::none());
    assert_eq!(
        shape(&view, cx),
        over_view(CursorStyle::IBeam),
        "a plain click on a link places the caret"
    );

    cx.simulate_modifiers_change(follow);
    cx.run_until_parked();
    assert_eq!(
        shape(&view, cx),
        over_view(CursorStyle::PointingHand),
        "Ctrl pressed over the link, the pointer still"
    );

    let with_shift = Modifiers {
        shift: true,
        ..follow
    };
    cx.simulate_modifiers_change(with_shift);
    cx.run_until_parked();
    assert_eq!(
        shape(&view, cx),
        over_view(CursorStyle::IBeam),
        "Ctrl+Shift+click extends the selection instead"
    );

    hover(cx, on_here, follow);
    assert_eq!(
        shape(&view, cx),
        over_view(CursorStyle::IBeam),
        "Ctrl held over plain text"
    );
    hover(cx, on_link, follow);
    assert_eq!(shape(&view, cx), over_view(CursorStyle::PointingHand));

    cx.simulate_modifiers_change(Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shape(&view, cx),
        over_view(CursorStyle::IBeam),
        "Ctrl released"
    );
}

#[gpui::test]
fn a_press_that_selects_keeps_the_i_beam_over_the_whole_window(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    let on_two = character_point(&view, cx, 5);
    let desk = desk_point(&view, cx);

    cx.simulate_mouse_down(on_two, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(shape(&view, cx), over_window(CursorStyle::IBeam));
    cx.simulate_mouse_move(desk, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shape(&view, cx),
        over_window(CursorStyle::IBeam),
        "the drag goes on over the desk"
    );
    cx.simulate_mouse_up(desk, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shape(&view, cx),
        over_view(CursorStyle::Arrow),
        "the release over the desk"
    );

    cx.simulate_mouse_down(desk, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shape(&view, cx),
        over_view(CursorStyle::Arrow),
        "a press on the desk selects nothing"
    );
    cx.simulate_mouse_up(desk, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_open_page_menu_shows_the_arrow_over_the_whole_window(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    let on_two = character_point(&view, cx, 5);

    for close in ["escape", "enter"] {
        cx.simulate_mouse_down(on_two, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(on_two, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(
            shape(&view, cx),
            over_window(CursorStyle::Arrow),
            "the menu is open"
        );
        // Enter runs the first enabled item, Paste, which closes the menu too.
        if close == "enter" {
            cx.simulate_keystrokes("down");
        }
        cx.simulate_keystrokes(close);
        cx.run_until_parked();
        assert_eq!(
            shape(&view, cx),
            over_view(CursorStyle::IBeam),
            "{close} closed the menu over the page"
        );
    }
}
