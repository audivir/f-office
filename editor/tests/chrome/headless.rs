//! The headless app of the picture tests: GPUI's offscreen app on Mesa's software Vulkan driver
//! (Lavapipe), with the chrome's icons and the open fonts of its words, a click of the main button
//! and the capture of a window. The chrome's pictures and the whole app's contact sheet share it.

use std::sync::Arc;

use f_office_editor::chrome::icons::IconAssets;
use f_office_editor::doc::bundled_ui_font_faces;
use gpui::{
    AnyWindowHandle, HeadlessAppContext, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    PlatformInput, point, px,
};

/// An app that draws offscreen on the headless renderer, with the chrome's icons and bundled UI
/// fonts.
pub(crate) fn app() -> HeadlessAppContext {
    let renderer = gpui_platform::current_headless_renderer();
    assert!(
        matches!(renderer, Ok(Some(_))),
        "no headless renderer: set VK_ICD_FILENAMES to Lavapipe's driver"
    );
    let mut cx = HeadlessAppContext::with_platform(
        gpui_platform::current_text_system(),
        Arc::new(IconAssets),
        gpui_platform::current_headless_renderer,
    );
    let fonts: Vec<std::borrow::Cow<'static, [u8]>> = bundled_ui_font_faces()
        .into_iter()
        .map(std::borrow::Cow::Borrowed)
        .collect();
    assert!(
        !fonts.is_empty(),
        "bundled Arimo CF UI fonts must be compiled into native builds"
    );
    cx.text_system()
        .add_fonts(fonts)
        .expect("the UI fonts load");
    cx.update(gpui_component::init);
    cx
}

/// The window's frame, after which the window closes; the picture must show something.
pub(crate) fn capture(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> image::RgbaImage {
    cx.run_until_parked();
    let image = cx.capture_screenshot(handle).expect("a picture");
    cx.update_window(handle, |_, window, _| window.remove_window())
        .expect("the window closes");
    cx.run_until_parked();
    let first = *image.get_pixel(0, 0);
    assert!(
        image.pixels().any(|pixel| *pixel != first),
        "the picture shows something"
    );
    image
}

/// A press and a release of the main button at (`x`, `y`) in the window.
pub(crate) fn click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, x: f32, y: f32) {
    let position = point(px(x), px(y));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::none(),
                click_count: 1,
            }),
            cx,
        );
    })
    .expect("the window takes the click");
    cx.run_until_parked();
}
