//! The view's zoom, which the chrome's zoom list and View > Zoom set and show, and the place of
//! the pages in the view.

use std::time::Duration;

use f_office_editor::contract::ZoomLevel;
use f_office_editor::view::EditorView;
use f_office_editor::viewport::GESTURE_PAUSE_MS;
use gpui::{
    Entity, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext,
    point, px,
};

use crate::support::{open, plain};

/// The view's zoom factor and the zoom level that its session keeps.
fn zoom(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> (f32, ZoomLevel) {
    view.read_with(cx, |view, _| {
        (view.zoom(), view.session().view_state().zoom)
    })
}

/// The pages start at the top of the view: the view draws no toolbar of its own, so that the
/// chrome's rows lie right above the pages.
#[gpui::test]
fn the_pages_start_at_the_top_of_the_view(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["text"]));
    let origin = view.read_with(cx, |view, _| view.canvas_bounds().origin);
    assert_eq!(origin, point(px(0.0), px(0.0)));
}

/// A zoom level of the chrome sets the pages' zoom, and the session keeps the level.
#[gpui::test]
fn set_zoom_takes_a_zoom_level(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["text"]));
    view.update(cx, |view, cx| view.set_zoom(ZoomLevel::Percent(150), cx));
    let (factor, level) = zoom(&view, cx);
    assert!((factor - 1.5).abs() < 1e-4, "150% is {factor}");
    assert_eq!(level, ZoomLevel::Percent(150));

    view.update(cx, |view, cx| view.set_zoom(ZoomLevel::FitWidth, cx));
    let (fitted, level) = zoom(&view, cx);
    assert_eq!(level, ZoomLevel::FitWidth);
    assert!((fitted - 1.5).abs() > 1e-3, "the width fits at {fitted}");

    view.update(cx, |view, cx| view.set_zoom(ZoomLevel::Actual, cx));
    let (factor, level) = zoom(&view, cx);
    assert!((factor - 1.0).abs() < 1e-4, "100% is {factor}");
    assert_eq!(level, ZoomLevel::Actual);
}

/// After a zoom gesture of Ctrl and the wheel ends, the session keeps the zoom that the pages
/// have, as a whole percentage.
#[gpui::test]
fn a_wheel_zoom_gives_the_session_its_zoom(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["text"]));
    let middle = view.read_with(cx, |view, _| view.canvas_bounds().center());
    cx.simulate_event(ScrollEvent {
        position: middle,
        delta: ScrollDelta::Pixels(point(px(0.0), px(40.0))),
        modifiers: Modifiers::control(),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    let (factor, level) = zoom(&view, cx);
    assert!((factor - 1.0).abs() > 1e-3, "the wheel zoomed to {factor}");
    assert_eq!(level, ZoomLevel::Actual, "the gesture goes on");

    cx.executor()
        .advance_clock(Duration::from_millis(GESTURE_PAUSE_MS + 1));
    cx.run_until_parked();
    let (factor, level) = zoom(&view, cx);
    assert_eq!(
        level,
        ZoomLevel::Percent((factor * 100.0).round() as u16),
        "the session keeps the zoom of {factor}"
    );
}
