//! The painter of the visual tests: an app of GPUI that draws offscreen through its headless
//! renderer, Mesa's software Vulkan (Lavapipe) on Linux, so that a scene gives the same pixels on
//! every run.

use std::sync::Arc;

use f_office_editor::contract::ThemeMode;
use f_office_editor::doc::{
    BUNDLED_UI_FONT_FAMILY, DocSession, bundled_ui_font_faces, load_native_system_fonts,
};
use f_office_editor::theme;
use f_office_editor::view::EditorView;
use f_office_editor::viewport::Viewport;
use f_office_fonts::FontDb;
use gpui::{
    AnyWindowHandle, AppContext as _, Focusable as _, HeadlessAppContext, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point, Render, Size, WindowAppearance,
    WindowHandle, point, px,
};
use image::RgbaImage;

use crate::drawings::ShownDrawings;
use crate::scenes::Scene;

/// The size of a scene's window, in logical pixels: room for a Letter or an A4 page at 100%.
pub const SCENE_WINDOW: Size<Pixels> = Size {
    width: px(900.0),
    height: px(700.0),
};

/// The scale factor of a scene's window: one device pixel to the logical pixel keeps the golden
/// images small.
const SCENE_SCALE: f32 = 1.0;

/// The face that the contact sheet's labels take, bundled with the native editor build.
pub const LABEL_FONT: &str = BUNDLED_UI_FONT_FAMILY;

/// An app that draws windows offscreen, with the system's open fonts for the pages.
pub struct Painter {
    cx: HeadlessAppContext,
    fonts: FontDb,
    face_count: usize,
}

impl Painter {
    /// A painter on the platform's headless renderer; it panics where the platform has none.
    pub fn new() -> Self {
        gpui_platform::current_headless_renderer()
            .expect("the headless renderer starts")
            .expect("the platform has a headless renderer, such as Mesa's Lavapipe");
        let mut cx = HeadlessAppContext::with_platform(
            gpui_platform::current_text_system(),
            Arc::new(()),
            gpui_platform::current_headless_renderer,
        );
        let label_fonts: Vec<std::borrow::Cow<'static, [u8]>> = bundled_ui_font_faces()
            .into_iter()
            .map(std::borrow::Cow::Borrowed)
            .collect();
        assert!(
            !label_fonts.is_empty(),
            "bundled label font must be compiled into native builds"
        );
        cx.text_system()
            .add_fonts(label_fonts)
            .expect("the text system takes the label font");
        cx.update(gpui_component::init);
        let (fonts, face_count) = load_native_system_fonts();
        assert!(face_count > 0, "the tests need the system's open fonts");
        Self {
            cx,
            fonts,
            face_count,
        }
    }

    /// The picture of `scene`: its document in an editor, with its pages drawn, after the
    /// scene's acts.
    pub fn scene(&mut self, scene: &Scene) -> RgbaImage {
        let window = self.open_scene(scene);
        self.capture(window)
    }

    /// The picture of `scene` with what its window shows of the pages' drawings.
    pub fn scene_and_drawings(&mut self, scene: &Scene) -> (RgbaImage, ShownDrawings) {
        let window = self.open_scene(scene);
        let shown = self
            .cx
            .update(|cx| window.read_with(cx, |view, _| ShownDrawings::of(view)))
            .expect("the window is open");
        (self.capture(window), shown)
    }

    /// A window with `scene`'s document in an editor, with its pages drawn, after the scene's
    /// acts. Each scene starts in the light theme, since a scene's act may change the theme,
    /// which is the app's.
    fn open_scene(&mut self, scene: &Scene) -> WindowHandle<EditorView> {
        self.cx
            .update(|cx| theme::apply(ThemeMode::Light, WindowAppearance::Light, cx));
        let docx = (scene.document)();
        let mut doc = DocSession::open_docx_bytes(self.fonts.clone(), self.face_count, &docx, None)
            .expect("the edit session opens the scene's document");
        let viewport = Viewport::open(&mut doc);
        let window = self
            .cx
            .open_window(SCENE_WINDOW, move |window, cx| {
                let view = cx.new(|cx| EditorView::new(doc, viewport, cx));
                window.focus(&view.focus_handle(cx), cx);
                view
            })
            .expect("a window for the scene");
        self.cx
            .simulate_window_scale_factor_change(window.into(), SCENE_SCALE);
        self.settle(window);
        self.cx
            .update(|cx| window.update(cx, |view, window, cx| (scene.act)(view, window, cx)))
            .expect("the scene's acts run");
        self.settle(window);
        if scene.menu {
            self.right_click(window);
        }
        window
    }

    /// A right click in the middle of the selection's first box, or on the caret, as a press
    /// and a release of the secondary button; the editor page menu opens at it.
    fn right_click(&mut self, window: WindowHandle<EditorView>) {
        let at: Point<Pixels> = self
            .cx
            .update(|cx| {
                window.read_with(cx, |view, _| {
                    let viewport = view.viewport();
                    let target = viewport
                        .selection_boxes()
                        .first()
                        .copied()
                        .or_else(|| viewport.caret_box())
                        .expect("a selection or a caret near the viewport");
                    let origin = view.canvas_bounds().origin;
                    point(
                        origin.x + px((target.left + target.width / 2.0) as f32),
                        origin.y + px((target.top + target.height / 2.0) as f32),
                    )
                })
            })
            .expect("the window is open");
        let handle: AnyWindowHandle = window.into();
        self.cx
            .update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Right,
                        position: at,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Right,
                        position: at,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    }),
                    cx,
                );
            })
            .expect("the window is open");
        self.settle(window);
    }

    /// The picture of a window of `size` whose root view `build` makes.
    pub fn view<V: Render + 'static>(
        &mut self,
        size: Size<Pixels>,
        build: impl FnOnce() -> V + 'static,
    ) -> RgbaImage {
        let window = self
            .cx
            .open_window(size, move |_, cx| cx.new(|_| build()))
            .expect("a window for the view");
        self.settle(window);
        self.capture(window)
    }

    /// Runs the window's tasks, then draws a frame after them: the first frame gives the
    /// editor's viewport its size, and the frame after it places and draws the pages.
    fn settle<V: Render + 'static>(&mut self, window: WindowHandle<V>) {
        self.cx.run_until_parked();
        self.cx
            .update(|cx| window.update(cx, |_, _, cx| cx.notify()))
            .expect("the window is open");
        self.cx.run_until_parked();
    }

    /// The window's last frame, after which the window closes.
    fn capture<V: Render + 'static>(&mut self, window: WindowHandle<V>) -> RgbaImage {
        let handle: AnyWindowHandle = window.into();
        let image = self
            .cx
            .capture_screenshot(handle)
            .expect("the headless renderer draws the window");
        self.cx
            .update_window(handle, |_, window, _| window.remove_window())
            .expect("the window closes");
        self.cx.run_until_parked();
        image
    }
}
