//! The toolbar's font list in a window whose text system holds only the face of the editor's
//! controls, as in the browser, where GPUI holds only the faces that the page gave the editor
//! (Layer 2).

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use f_office_editor::chrome::command::Command;
use f_office_editor::chrome::{ChromeState, EditorShell, FontChoices};
use f_office_editor::contract::{
    Affinity, EditPosition, EditorCommand, EditorSession, NullHost, Selection, TriState,
};
use f_office_editor::host::{HostedView, font_families, hosted_view, open_document};
use f_office_fonts::FontDb;
use gpui::{
    Bounds, DevicePixels, Entity, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout,
    Modifiers, NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Size, TestAppContext,
    TestDispatcher, TextRenderingMode,
};
use gpui_component::theme::Theme;

use super::{ALL_HOST, key, log, open};

/// The face of the editor's controls, which the page gives the editor when it starts.
const UI_FACE: &str = "Arimo CF";

/// A text system that holds only the families `held` and, once [`HeldFamilies::refuse_others`]
/// is called, refuses every other family, as the browser's does. GPUI's test platform gives a
/// face for every family (`NoopTextSystem`), so a test on it cannot show text in a family that
/// the window does not hold. Before that call it gives a face for every family too: on this
/// platform the kit looks for the system's monospace font when it starts, which it does not do
/// in the browser, where it starts while GPUI holds no font, before the page gives GPUI its
/// faces. It keeps the name of each family that it refused and the count of the font files that
/// it was given, and draws as `NoopTextSystem` does.
struct HeldFamilies {
    held: Vec<String>,
    refuses: AtomicBool,
    refused: Mutex<Vec<String>>,
    given: Mutex<usize>,
    faces: NoopTextSystem,
}

impl HeldFamilies {
    fn new(held: &[&str]) -> HeldFamilies {
        HeldFamilies {
            held: held.iter().map(|family| (*family).to_owned()).collect(),
            refuses: AtomicBool::new(false),
            refused: Mutex::default(),
            given: Mutex::default(),
            faces: NoopTextSystem,
        }
    }

    /// From now on, refuses every family that it does not hold.
    fn refuse_others(&self) {
        self.refuses.store(true, Ordering::SeqCst);
    }

    /// The families that the window asked for and the text system does not hold.
    fn refused(&self) -> Vec<String> {
        self.refused.lock().expect("no test panicked").clone()
    }

    /// The count of the font files that the window gave the text system.
    fn given(&self) -> usize {
        *self.given.lock().expect("no test panicked")
    }
}

impl PlatformTextSystem for HeldFamilies {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> gpui::Result<()> {
        *self.given.lock().expect("no test panicked") += fonts.len();
        self.faces.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.held.clone()
    }

    fn font_id(&self, descriptor: &Font) -> gpui::Result<FontId> {
        let family = descriptor.family.as_ref();
        if !self.refuses.load(Ordering::SeqCst)
            || self
                .held
                .iter()
                .any(|held| held.eq_ignore_ascii_case(family))
        {
            return self.faces.font_id(descriptor);
        }
        self.refused
            .lock()
            .expect("no test panicked")
            .push(family.to_owned());
        Err(anyhow::anyhow!("no face of {family}"))
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.faces.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> gpui::Result<Bounds<f32>> {
        self.faces.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> gpui::Result<Size<f32>> {
        self.faces.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.faces.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &RenderGlyphParams,
    ) -> gpui::Result<Bounds<DevicePixels>> {
        self.faces.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> gpui::Result<(Size<DevicePixels>, Vec<u8>)> {
        self.faces.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.faces.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.faces.recommended_rendering_mode(font_id, font_size)
    }
}

/// A test's context with the text system `text`, in which the kit draws its controls in
/// [`UI_FACE`]: the page names that face right after the kit starts, as `web.rs` does, and from
/// then on the text system refuses every family that it does not hold.
fn held_context(text: &Arc<HeldFamilies>, name: &'static str) -> TestAppContext {
    let cx =
        TestAppContext::build_with_text_system(TestDispatcher::new(0), Some(name), text.clone());
    cx.update(|cx| {
        gpui_component::init(cx);
        Theme::update(cx, |theme| {
            theme.font_family = UI_FACE.into();
            theme.mono_font_family = UI_FACE.into();
        });
    });
    text.refuse_others();
    cx
}

/// Ends the context `cx` as `#[gpui::test]` ends its own.
fn end(cx: TestAppContext) {
    cx.run_until_parked();
    cx.update(|cx| {
        cx.background_executor().forbid_parking();
        cx.quit();
    });
    cx.run_until_parked();
}

/// The font list opens in a window whose text system holds only the face of the editor's
/// controls, and asks it for no other family: Arial shows in the face of its stand-in, which the
/// window holds; Georgia, whose stand-in the window does not hold, and Wingdings, which no face
/// draws, show in the list's own face. A choice still names the font, not its stand-in. Before,
/// the list drew each name in a family of that name, and GPUI, which held neither that family
/// nor one of its fallbacks, stopped the editor as the list opened. A `#[gpui::test]` cannot
/// show this, as its text system gives a face for every family; this test builds its context
/// with `HeldFamilies` and ends it as `#[gpui::test]` does.
#[test]
fn the_font_list_asks_the_window_for_no_family_that_it_does_not_hold() {
    let text = Arc::new(HeldFamilies::new(&[UI_FACE]));
    let mut cx = held_context(
        &text,
        "the_font_list_asks_the_window_for_no_family_that_it_does_not_hold",
    );
    {
        let (_, doc, cx) = open(&mut cx, 1600.0, ALL_HOST);
        doc.update(cx, |doc, cx| {
            doc.state.fonts = FontChoices {
                recent: Vec::new(),
                all: vec!["Arial".into(), "Georgia".into(), "Wingdings".into()],
                faces: [
                    ("Arial".into(), "Arimo CF".into()),
                    ("Georgia".into(), "Gelasio CF".into()),
                ]
                .into(),
                ..doc.state.fonts.clone()
            };
            cx.notify();
        });
        cx.run_until_parked();
        let list = cx
            .debug_bounds("toolbar-font")
            .expect("the font list is drawn");
        cx.simulate_click(list.center(), Modifiers::none());
        // The list opens with no font chosen: Up chooses its last font, and Up again Georgia.
        cx.simulate_keystrokes("up up enter");
        assert_eq!(
            log(&doc, cx),
            vec![Command::Editor(EditorCommand::SetFontFamily(
                "Georgia".to_owned()
            ))]
        );
    }
    assert_eq!(
        text.refused(),
        Vec::<String>::new(),
        "the window drew text in a family that it does not hold"
    );
    end(cx);
}

/// A face that the page adds while the editor runs goes to the window's text system too, as the
/// page's faces at the start do, so that the font list can show a font in its face.
#[test]
fn a_face_added_while_the_editor_runs_reaches_the_window() {
    let text = Arc::new(HeldFamilies::new(&[UI_FACE]));
    let mut cx = held_context(
        &text,
        "a_face_added_while_the_editor_runs_reaches_the_window",
    );
    let face = |style: &str| {
        std::fs::read(format!(
            "/usr/share/fonts/truetype/liberation/LiberationSans-{style}.ttf"
        ))
        .expect("the system's Liberation Sans")
    };
    let mut fonts = FontDb::new();
    let face_count = fonts.add_font(face("Regular")).expect("a face").len();
    let families = font_families(&fonts);
    let blank = EditorSession::blank()
        .expect("a blank document")
        .to_docx_bytes()
        .expect("the blank document's file");
    let (doc, viewport) = open_document(&blank, fonts, face_count).expect("the document opens");
    let slot: Rc<RefCell<Option<Entity<HostedView<NullHost>>>>> = Rc::default();
    let kept = slot.clone();
    cx.add_window(move |window, cx| {
        let hosted = hosted_view(doc, viewport, NullHost::default(), families, window, cx);
        *kept.borrow_mut() = Some(hosted.clone());
        EditorShell::new(hosted, window, cx)
    });
    cx.run_until_parked();
    let hosted = slot.borrow().clone().expect("the window made the view");
    assert_eq!(text.given(), 0);
    let added = hosted
        .update(&mut cx, |hosted, cx| hosted.add_fonts(&[face("Bold")], cx))
        .expect("the document lays out with the added face");
    assert_eq!(added, 1);
    assert_eq!(
        text.given(),
        1,
        "the window's text system has the added file"
    );
    end(cx);
}

/// The debug selector `text`, which the window's lookup keeps for the whole test.
fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// A document of three paragraphs, the second empty, built through the edit session's commands.
fn three_paragraphs() -> Vec<u8> {
    let mut session = EditorSession::blank().expect("a blank document");
    for (index, text) in ["One two", "", "Three four"].into_iter().enumerate() {
        if index > 0 {
            session
                .dispatch(EditorCommand::SplitParagraph)
                .expect("a new paragraph");
        }
        if !text.is_empty() {
            session
                .dispatch(EditorCommand::InsertText(text.to_owned()))
                .expect("the paragraph's text");
        }
    }
    session.to_docx_bytes().expect("a DOCX file")
}

/// A font chosen from the toolbar's list for a selection over paragraph ends shows in the font
/// box afterward, and the selection stays: for a selection that ends at the start of the next
/// paragraph, and for one that holds an empty paragraph. Bold and the next larger size of
/// Word's list of sizes, by their keys right after the list closes, show too, as the keys reach
/// the document again.
/// Before, the font box showed nothing after the choice, as if the selection had more than one
/// font.
#[test]
fn a_font_chosen_from_the_list_for_a_selection_over_paragraph_ends_shows_in_the_font_box() {
    let text = Arc::new(HeldFamilies::new(&[UI_FACE]));
    let mut cx = held_context(
        &text,
        "a_font_chosen_from_the_list_for_a_selection_over_paragraph_ends_shows_in_the_font_box",
    );
    let face = std::fs::read("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf")
        .expect("the system's Liberation Sans");
    let docx = three_paragraphs();
    for ((a, from), (b, to)) in [((0, 4), (1, 0)), ((0, 4), (2, 5))] {
        let mut fonts = FontDb::new();
        let face_count = fonts.add_font(face.clone()).expect("a face").len();
        let families = font_families(&fonts);
        let (doc, viewport) = open_document(&docx, fonts, face_count).expect("the document opens");
        let slot: Rc<RefCell<Option<Entity<HostedView<NullHost>>>>> = Rc::default();
        let kept = slot.clone();
        let (shell, window) = cx.add_window_view(move |window, cx| {
            let hosted = hosted_view(doc, viewport, NullHost::default(), families, window, cx);
            *kept.borrow_mut() = Some(hosted.clone());
            EditorShell::new(hosted, window, cx)
        });
        window.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(900.0)));
        window.run_until_parked();
        let hosted = slot.borrow().clone().expect("the window made the view");
        let view = hosted.read_with(window, |hosted, _| hosted.view().clone());
        let range = view.update(window, |view, cx| {
            let paragraphs = view.session().source().paragraphs();
            let range = Selection::new(
                EditPosition::new(paragraphs[a], from, Affinity::After),
                EditPosition::new(paragraphs[b], to, Affinity::After),
            );
            view.dispatch(EditorCommand::SetSelection(range), cx)
                .expect("the selection");
            range
        });
        window.run_until_parked();
        let before = shell.read_with(window, |shell, cx| shell.state(cx));
        let all = &before.fonts.all;
        // The list opens with no font chosen: Up chooses its last font, and Up again the one
        // before it.
        let chosen = all
            .iter()
            .rev()
            .nth(1)
            .expect("the list has two fonts")
            .to_string();
        let list = window
            .debug_bounds("toolbar-font")
            .expect("the font list is drawn");
        window.simulate_click(list.center(), Modifiers::none());
        window.simulate_keystrokes("up up enter");
        window.run_until_parked();
        window.simulate_keystrokes(&key("secondary-b secondary-shift-."));
        window.run_until_parked();
        let (selection, state) = shell.read_with(window, |shell, cx| {
            (view.read(cx).session().selection(), shell.state(cx))
        });
        assert_eq!(selection, range);
        // The font list names the stand-in of a font whose own face the fonts lack, and none
        // for a font that its own face draws.
        assert_eq!(
            state
                .fonts
                .stand_ins
                .get("Times New Roman")
                .map(AsRef::as_ref),
            Some("Tinos CF")
        );
        assert_eq!(state.fonts.stand_ins.get("Liberation Sans"), None);
        assert_eq!(state.format.font_family.as_deref(), Some(chosen.as_str()));
        assert_eq!(state.format.bold, TriState::On);
        let size = |state: &ChromeState| {
            state
                .format
                .font_size_half_pt
                .expect("the selection has one size")
        };
        assert!(size(&state) > size(&before), "{range:?}");
    }
    assert_eq!(
        text.refused(),
        Vec::<String>::new(),
        "the window drew text in a family that it does not hold"
    );
    end(cx);
}

/// The font list names, on the right of each font that another family draws in its place, that
/// family in parentheses: for the theme's fonts, the fonts used last and every font, and for
/// none whose own face draws it.
#[test]
fn the_font_list_names_each_stand_in_on_the_right_of_its_font() {
    let text = Arc::new(HeldFamilies::new(&[UI_FACE]));
    let mut cx = held_context(
        &text,
        "the_font_list_names_each_stand_in_on_the_right_of_its_font",
    );
    {
        let (_, doc, cx) = open(&mut cx, 1600.0, ALL_HOST);
        doc.update(cx, |doc, cx| {
            doc.state.fonts = FontChoices {
                headings: "Aptos Display".into(),
                body: "Aptos".into(),
                recent: vec!["Georgia".into()],
                all: vec!["Liberation Sans".into(), "Times New Roman".into()],
                faces: [("Times New Roman".into(), "Tinos CF".into())].into(),
                stand_ins: [
                    ("Aptos".into(), "Intos CF".into()),
                    ("Georgia".into(), "Gelasio CF".into()),
                    ("Times New Roman".into(), "Tinos CF".into()),
                ]
                .into(),
            };
            cx.notify();
        });
        cx.run_until_parked();
        let list = cx
            .debug_bounds("toolbar-font")
            .expect("the font list is drawn");
        cx.simulate_click(list.center(), Modifiers::none());
        cx.run_until_parked();
        let mut rights = Vec::new();
        for font in ["Aptos", "Georgia", "Times New Roman"] {
            let name = cx
                .debug_bounds(selector(format!("font-name-{font}")))
                .unwrap_or_else(|| panic!("the list names {font}"));
            let stand_in = cx
                .debug_bounds(selector(format!("font-stand-in-{font}")))
                .unwrap_or_else(|| panic!("the list names the stand-in of {font}"));
            assert!(
                stand_in.left() > name.right(),
                "{font}: the stand-in at {stand_in:?} is not right of the name at {name:?}"
            );
            assert!(
                (stand_in.top() - name.top()).abs() < gpui::px(8.0),
                "{font}: the stand-in is on another row"
            );
            rights.push(stand_in.right());
        }
        for font in ["Aptos Display", "Liberation Sans"] {
            assert!(
                cx.debug_bounds(selector(format!("font-name-{font}")))
                    .is_some()
            );
            assert!(
                cx.debug_bounds(selector(format!("font-stand-in-{font}")))
                    .is_none(),
                "{font} has no stand-in"
            );
        }
        // The rows of the list end their stand-ins at one right edge.
        assert!(
            rights.windows(2).all(|pair| pair[0] == pair[1]),
            "{rights:?}"
        );
    }
    assert_eq!(text.refused(), Vec::<String>::new());
    end(cx);
}
