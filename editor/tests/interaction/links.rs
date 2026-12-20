//! The box of the hyperlink at the caret, where the chrome anchors its link chip.

use std::cell::RefCell;
use std::rc::Rc;

use f_office_editor::contract::HostAction;
use gpui::{Modifiers, TestAppContext};

use crate::support::{caret_point, linked, open, place_caret, secondary_modifiers, selection};

/// A caret inside a link, or at either of its ends, has the link's box on its line, and a caret
/// away from it has none.
#[gpui::test]
fn link_bounds_follow_the_caret_into_a_link(cx: &mut TestAppContext) {
    let (view, cx) = open(
        cx,
        &linked("see example here", 4..11, "https://example.com/"),
    );
    let bounds_at = |cx: &mut gpui::VisualTestContext, at: usize| {
        place_caret(&view, cx, at);
        view.read_with(cx, |view, _| view.active_link_bounds())
    };
    let inside = bounds_at(cx, 6).expect("a caret inside the link has its box");
    assert!(f32::from(inside.size.width) > 0.0 && f32::from(inside.size.height) > 0.0);
    let page = view
        .read_with(cx, |view, _| view.page_window_bounds(0))
        .expect("the page lies in the viewport");
    assert!(
        page.contains(&inside.origin) && page.contains(&inside.bottom_right()),
        "the link's box {inside:?} lies on its page {page:?}"
    );
    let caret_x = |cx: &mut gpui::VisualTestContext, at: usize| {
        place_caret(&view, cx, at);
        view.read_with(cx, |view, _| {
            let caret = view
                .viewport()
                .caret_box()
                .expect("a caret near the viewport");
            f32::from(view.canvas_bounds().origin.x) + caret.left as f32
        })
    };
    let (start, end) = (caret_x(cx, 4), caret_x(cx, 11));
    let (left, right) = (f32::from(inside.left()), f32::from(inside.right()));
    assert!(
        (left - start).abs() <= 1.0 && (right - end).abs() <= 1.0,
        "the box {left}..{right} spans the link's text {start}..{end}"
    );
    assert_eq!(bounds_at(cx, 4), Some(inside), "at the link's start");
    assert_eq!(bounds_at(cx, 11), Some(inside), "at the link's end");
    assert_eq!(bounds_at(cx, 2), None, "before the link");
    assert_eq!(bounds_at(cx, 14), None, "after the link");
}

/// Ctrl+click on a link hands the host the link's address and leaves the selection; a plain
/// click on the link and a Ctrl+click away from it only place the caret.
#[gpui::test]
fn ctrl_click_on_a_link_opens_its_address(cx: &mut TestAppContext) {
    let (view, cx) = open(
        cx,
        &linked("see example here", 4..11, "https://example.com/"),
    );
    let opened = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&opened);
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, action: &HostAction, _| {
            sink.borrow_mut().push(action.clone());
        })
        .detach();
    });
    let on_link = caret_point(&view, cx, 6);
    let away = caret_point(&view, cx, 13);
    place_caret(&view, cx, 0);

    let secondary = secondary_modifiers(cx);
    cx.simulate_click(on_link, secondary);
    assert_eq!(
        *opened.borrow(),
        [HostAction::OpenUrl {
            url: "https://example.com/".to_owned()
        }]
    );
    assert_eq!(selection(&view, cx), 0..0, "the selection stays");

    cx.simulate_click(away, secondary);
    assert_eq!(opened.borrow().len(), 1, "no link there");
    assert_eq!(
        selection(&view, cx),
        0..16,
        "away from the link, the sentence (E30)"
    );

    cx.simulate_click(on_link, Modifiers::none());
    assert_eq!(opened.borrow().len(), 1, "a plain click follows no link");
    assert_eq!(selection(&view, cx), 6..6);
}
