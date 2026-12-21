//! What the interaction tests share: documents built through the edit session, an editor of one
//! in a test window, and the places of its text in the window.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use f_office::TextStory;
use f_office_docx::blank::BlankDocument;
use f_office_docx::package_check::PackageCheck;
use f_office_docx::testing::word_2013_document;
use f_office_editor::chrome::command::first_line_twips;
use f_office_editor::chrome::{EditorShell, bind_keys};
use f_office_editor::clipboard::PasteKind;
use f_office_editor::contract::{
    Affinity, Alignment, EditPosition, EditRange, EditorCommand, EditorSession, Fragment,
    MeasurementUnit, NodeKey, NullHost, Selection, SourceDocument, StoryOffset, TextPlace,
    TextRange, ThemeMode, TriState, ZoomLevel,
};
use f_office_editor::doc::{DocSession, load_native_system_fonts};
use f_office_editor::host::{AppHost, HostedView, font_families, hosted_view, open_document};
use f_office_editor::view::EditorView;
use f_office_fonts::FontDb;
use f_office_opc::{Limits, write_new_package};
use gpui::{
    Entity, Focusable as _, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px,
    size,
};

/// Resolves `secondary-` in a keystroke string to `cmd-` when `is_mac` is true and `ctrl-`
/// otherwise, matching `command_table` and `editing_key`.
pub fn secondary_key_for(keys: &str, is_mac: bool) -> String {
    let secondary = if is_mac { "cmd" } else { "ctrl" };
    keys.replace("secondary", secondary)
}

/// Resolves `secondary-` in a keystroke string for the current platform.
pub fn secondary_key(keys: &str) -> String {
    secondary_key_for(keys, cfg!(target_os = "macos"))
}

/// Resolves `word-` in a keystroke string to `alt-` when `is_mac` is true and `ctrl-` otherwise,
/// matching `editing_key`'s word/paragraph navigation, word deletion, and literal cell-tab keys.
pub fn word_key_for(keys: &str, is_mac: bool) -> String {
    let modifier = if is_mac { "alt" } else { "ctrl" };
    keys.replace("word", modifier)
}

/// Resolves `word-` in a keystroke string for the current platform.
pub fn word_key(keys: &str) -> String {
    word_key_for(keys, cfg!(target_os = "macos"))
}

/// The platform's secondary click modifier (`Cmd` on macOS, `Ctrl` on Windows/Linux).
pub fn secondary_modifiers(cx: &mut VisualTestContext) -> Modifiers {
    cx.update(|_, cx| Modifiers::secondary_key(cx))
}

pub use crate::documents::{built, typed};

/// An editor of `docx` with the system's open fonts in a focused window of `cx`, with the pages
/// near its viewport drawn.
pub fn open<'a>(
    cx: &'a mut TestAppContext,
    docx: &[u8],
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    crate::window::open(cx, docx, load_native_system_fonts())
}

/// A real full-stack editor (`EditorShell` -> `HostedView<NullHost>` -> `EditorView`) mounted in a
/// test window, with an observer counter that records every notification `EditorShell` emits.
pub struct ShellRig {
    pub shell: Entity<EditorShell>,
    pub view: Entity<EditorView>,
    pub shell_notifies: Rc<Cell<usize>>,
}

impl ShellRig {
    /// Resets and returns the count of `EditorShell` notifications since the last reset.
    pub fn take_shell_notifies(&self) -> usize {
        self.shell_notifies.replace(0)
    }
}

/// Mounts the real `EditorShell` + `HostedView<NullHost>` + `EditorView` stack for `docx` in a
/// focused wide test window (1600x900) so all toolbar groups are visible without overflow.
pub fn open_shell<'a>(
    cx: &'a mut TestAppContext,
    docx: &[u8],
) -> (ShellRig, &'a mut VisualTestContext) {
    cx.update(gpui_component::init);
    let (fonts, face_count) = load_native_system_fonts();
    assert!(face_count > 0, "the tests need fonts");
    let families = font_families(&fonts);
    let (doc, viewport) = open_document(docx, fonts, face_count).expect("the document opens");
    let slot: Rc<RefCell<Option<Entity<EditorView>>>> = Rc::default();
    let kept = slot.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let hosted = hosted_view(doc, viewport, NullHost::default(), families, window, cx);
        let _ = bind_keys(&hosted, cx);
        let focus = hosted.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        *kept.borrow_mut() = Some(hosted.read(cx).view().clone());
        EditorShell::new(hosted, window, cx)
    });
    cx.simulate_resize(size(px(1600.0), px(900.0)));
    cx.run_until_parked();
    let view = slot.borrow().clone().expect("the window made EditorView");
    // The first paint gives the viewport its size; the frame after places the pages.
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let shell_notifies = Rc::new(Cell::new(0));
    let counter = shell_notifies.clone();
    cx.update(|_, cx| {
        cx.observe(&shell, move |_, _| {
            counter.set(counter.get() + 1);
        })
        .detach();
    });
    cx.run_until_parked();
    shell_notifies.set(0);
    (
        ShellRig {
            shell,
            view,
            shell_notifies,
        },
        cx,
    )
}

/// A document of `paragraphs`, each with its text and its alignment, built through the edit
/// session's commands.
pub fn document(paragraphs: &[(&str, Alignment)]) -> Vec<u8> {
    let mut session = EditorSession::blank().expect("a blank document");
    for (index, &(text, alignment)) in paragraphs.iter().enumerate() {
        if index > 0 {
            session
                .dispatch(EditorCommand::SplitParagraph)
                .expect("a new paragraph");
        }
        session
            .dispatch(EditorCommand::Align(alignment))
            .expect("the paragraph's alignment");
        if !text.is_empty() {
            session
                .dispatch(EditorCommand::InsertText(text.to_owned()))
                .expect("the paragraph's text");
        }
    }
    session.to_docx_bytes().expect("a DOCX file")
}

/// A document of one paragraph of `text` whose bytes `link` are a hyperlink to `url`, built
/// through the edit session's commands.
pub fn linked(text: &str, link: Range<usize>, url: &str) -> Vec<u8> {
    let mut session = EditorSession::blank().expect("a blank document");
    session
        .dispatch(EditorCommand::InsertText(text.to_owned()))
        .expect("the paragraph's text");
    let node = session.selection().focus.paragraph;
    let at = |offset| EditPosition::new(node, offset, Affinity::After);
    session
        .dispatch(EditorCommand::SetSelection(Selection::new(
            at(link.start),
            at(link.end),
        )))
        .expect("the link's text selected");
    session
        .dispatch(EditorCommand::InsertOrEditLink {
            url: url.to_owned(),
            text: None,
            tooltip: None,
        })
        .expect("the link");
    session.to_docx_bytes().expect("a DOCX file")
}

/// The namespace of WordprocessingML.
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The properties of a paragraph that the tests read: its style, its list and its level, its
/// indents and its alignment, as its formatting at its start gives them, and the list
/// (`w:numId`) that its own properties name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParagraphProps {
    pub style_id: Option<String>,
    pub num_id: Option<String>,
    pub num_level: Option<u8>,
    pub indent_left_twips: Option<i32>,
    pub indent_first_line_twips: Option<i32>,
    pub alignment: Option<Alignment>,
}

/// The paragraphs of the body's top level, outside its tables.
fn top_paragraphs(source: &SourceDocument) -> Vec<NodeKey> {
    source
        .paragraphs()
        .into_iter()
        .filter(|&paragraph| source.cell_of(paragraph).is_none())
        .collect()
}

/// The text of the paragraph `paragraph`.
fn paragraph_text(source: &SourceDocument, paragraph: NodeKey) -> String {
    source
        .text(paragraph)
        .map(|text| text.text().to_owned())
        .unwrap_or_default()
}

/// The list (`w:numId`) that the own properties of the paragraph `paragraph` name.
fn own_list(source: &SourceDocument, paragraph: NodeKey) -> Option<String> {
    let part = source.main();
    let child = |node, name| part.children(node).find(|&child| part.is(child, W, name));
    let numbering = child(child(paragraph, "pPr")?, "numPr")?;
    part.attribute(child(numbering, "numId")?, Some(W), "val")
        .map(str::to_owned)
}

/// The properties of the paragraph `paragraph`.
fn paragraph_props(source: &SourceDocument, paragraph: NodeKey) -> ParagraphProps {
    let start = EditPosition::new(paragraph, 0, Affinity::After);
    let format = source
        .selection_format(EditRange::caret(start))
        .expect("the formatting at the paragraph's start");
    ParagraphProps {
        style_id: format.style_id.clone(),
        num_id: own_list(source, paragraph),
        num_level: format.list_kind.and(format.list_level),
        indent_left_twips: format.indent_start_twips,
        indent_first_line_twips: first_line_twips(&format),
        alignment: format.alignment,
    }
}

/// The paragraphs of the body's top level: the text and the properties of each.
pub fn paragraphs(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> Vec<(String, ParagraphProps)> {
    view.read_with(cx, |view, _| {
        let source = view.session().source();
        top_paragraphs(source)
            .into_iter()
            .map(|paragraph| {
                (
                    paragraph_text(source, paragraph),
                    paragraph_props(source, paragraph),
                )
            })
            .collect()
    })
}

/// A document of `paragraphs`, aligned left.
pub fn plain(paragraphs: &[&str]) -> Vec<u8> {
    let aligned: Vec<(&str, Alignment)> = paragraphs
        .iter()
        .map(|&text| (text, Alignment::Start))
        .collect();
    document(&aligned)
}

/// A blank document whose body holds `body`, WordprocessingML paragraphs, before its section:
/// for the constructs that no command of the edit session makes, such as an equation, a drawing
/// or a content control. The root declares the prefixes of math (`m`) and of VML (`v`) too.
pub fn with_body(body: &str) -> Vec<u8> {
    const ROOT: &str = "<w:document ";
    const EMPTY_BODY: &str = "<w:body><w:p/>";
    blank_with_document(|xml| {
        assert!(xml.contains(ROOT) && xml.contains(EMPTY_BODY));
        xml.replacen(
            ROOT,
            "<w:document \
             xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" \
             xmlns:v=\"urn:schemas-microsoft-com:vml\" ",
            1,
        )
        .replacen(EMPTY_BODY, &format!("<w:body>{body}"), 1)
    })
}

/// A blank document whose main document is the one that Word 2013 and later write, whose body
/// holds `body` before its section.
pub fn with_word_body(body: &str) -> Vec<u8> {
    blank_with_document(|_| word_2013_document(body))
}

/// The blank document's package whose main document is `document` of the blank one's.
fn blank_with_document(document: impl FnOnce(&str) -> String) -> Vec<u8> {
    let mut parts = BlankDocument::default()
        .parts()
        .expect("the blank document's parts");
    let (_, xml) = parts
        .iter_mut()
        .find(|(name, _)| *name == "word/document.xml")
        .expect("the blank document's main document");
    *xml = document(xml);
    let parts: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_bytes()))
        .collect();
    write_new_package(&parts, &Limits::default()).expect("a DOCX file")
}

/// The body text of the editor's session, its paragraphs joined by line ends.
pub fn text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| view.snapshot().text.to_string())
}

/// The selection, an ordered UTF-8 byte range of the body text.
pub fn selection(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Range<usize> {
    view.read_with(cx, |view, _| view.selection_range())
}

/// Selects from `anchor` to `focus` of the body text.
pub fn select(view: &Entity<EditorView>, cx: &mut VisualTestContext, anchor: usize, focus: usize) {
    view.update(cx, |view, cx| view.set_selection(anchor, focus, cx));
    cx.run_until_parked();
}

/// Places the caret at `at` of the body text.
pub fn place_caret(view: &Entity<EditorView>, cx: &mut VisualTestContext, at: usize) {
    select(view, cx, at, at);
}

/// Whether the session can undo a step.
pub fn can_undo(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, _| view.session().can_undo())
}

/// Runs `command` of the session at its selection.
pub fn dispatch(view: &Entity<EditorView>, cx: &mut VisualTestContext, command: EditorCommand) {
    view.update(cx, |view, cx| view.dispatch(command, cx))
        .expect("the session runs the command");
    cx.run_until_parked();
}

/// Pastes `payload`, the formats that the clipboard held, the way `kind` says, as the browser's
/// paste listener does.
pub fn paste_payload(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    payload: Fragment,
    kind: PasteKind,
) {
    view.update_in(cx, |view, window, cx| {
        view.paste_payload(payload, kind, window, cx);
    });
    cx.run_until_parked();
}

/// The stretches of bold text of the body's top level, paragraph by paragraph: the characters,
/// tabs and breaks in a row that are bold.
pub fn bold_runs(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |view, _| {
        let source = view.session().source();
        let mut stretches = Vec::new();
        for paragraph in top_paragraphs(source) {
            let text = paragraph_text(source, paragraph);
            let mut stretch = String::new();
            for (offset, character) in text.char_indices() {
                let range = EditRange::new(
                    EditPosition::new(paragraph, offset, Affinity::After),
                    EditPosition::new(paragraph, offset + character.len_utf8(), Affinity::Before),
                );
                let bold = source
                    .selection_format(range)
                    .is_ok_and(|format| format.bold == TriState::On);
                if bold {
                    stretch.push(character);
                } else if !stretch.is_empty() {
                    stretches.push(std::mem::take(&mut stretch));
                }
            }
            if !stretch.is_empty() {
                stretches.push(stretch);
            }
        }
        stretches
    })
}

/// The alignment of each paragraph of the body's top level.
pub fn alignments(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<Option<Alignment>> {
    view.read_with(cx, |view, _| {
        let source = view.session().source();
        top_paragraphs(source)
            .into_iter()
            .map(|paragraph| paragraph_props(source, paragraph).alignment)
            .collect()
    })
}

/// The window point of the caret at `at` of the body text, just right of the caret's line, in
/// the middle of its height; a press there places the caret at `at`. It moves the caret there.
pub fn caret_point(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    at: usize,
) -> Point<Pixels> {
    let caret = caret_box(view, cx, at);
    let origin = view.read_with(cx, |view, _| view.canvas_bounds().origin);
    point(
        origin.x + px((caret.left + 0.5) as f32),
        origin.y + px((caret.top + caret.height / 2.0) as f32),
    )
}

/// The window point in the middle of the character that starts at `at` of the body text, on its
/// line. It moves the caret.
pub fn character_point(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    at: usize,
) -> Point<Pixels> {
    let next = text(view, cx)[at..]
        .chars()
        .next()
        .map_or(at, |character| at + character.len_utf8());
    let start = caret_box(view, cx, at);
    let end = caret_box(view, cx, next);
    assert!(
        (start.top - end.top).abs() < 0.5,
        "the character at {at} lies on one line"
    );
    let origin = view.read_with(cx, |view, _| view.canvas_bounds().origin);
    point(
        origin.x + px(f64::midpoint(start.left, end.left) as f32),
        origin.y + px((start.top + start.height / 2.0) as f32),
    )
}

/// The caret's box in the viewport at `at` of the body text. It moves the caret there.
fn caret_box(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    at: usize,
) -> f_office_editor::contract::Rect {
    place_caret(view, cx, at);
    view.read_with(cx, |view, _| view.viewport().caret_box())
        .expect("the caret lies on a page near the viewport")
}

/// The window point in the middle of the character `at` bytes into the first `text` of the
/// body's paragraph `paragraph`, as the pages show it: the viewer core's text, which holds the
/// text of a content control that the session keeps as one opaque place.
pub fn shown_point(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    paragraph: usize,
    text: &str,
    at: usize,
) -> Point<Pixels> {
    shown_box_point(view, cx, (paragraph, text, at), |found| {
        (found.width / 2.0, found.height / 2.0)
    })
}

/// The window point just right of the left edge of the character `at` bytes into the first
/// `text` of the body's paragraph `paragraph`, as the pages show it, in the middle of its height:
/// a press there places the caret before that character.
pub fn shown_caret_point(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    paragraph: usize,
    text: &str,
    at: usize,
) -> Point<Pixels> {
    shown_box_point(view, cx, (paragraph, text, at), |found| {
        (0.5, found.height / 2.0)
    })
}

/// The index of the body's paragraph whose shown text is `text`, as the pages show it.
pub fn shown_paragraph(view: &Entity<EditorView>, cx: &mut VisualTestContext, text: &str) -> usize {
    view.read_with(cx, |view, _| {
        view.doc()
            .story_text(TextStory::Body)
            .iter()
            .position(|paragraph| paragraph.text == text)
            .unwrap_or_else(|| panic!("the pages show a paragraph {text:?}"))
    })
}

/// The window point at `within(box)` from the top-left corner of the box of the character `at`
/// bytes into the first `text` of the body's paragraph `paragraph`, as the pages show it.
fn shown_box_point(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    (paragraph, text, at): (usize, &str, usize),
    within: impl Fn(&f_office_editor::contract::Rect) -> (f64, f64),
) -> Point<Pixels> {
    view.read_with(cx, |view, _| {
        let paragraphs = view.doc().story_text(TextStory::Body);
        let shown = &paragraphs[paragraph].text;
        let start = shown
            .find(text)
            .unwrap_or_else(|| panic!("the pages show {text:?} in {shown:?}"))
            + at;
        let end = start + shown[start..].chars().next().map_or(0, char::len_utf8);
        let place = |offset: usize| TextPlace {
            story: TextStory::Body,
            at: StoryOffset {
                paragraph,
                offset: u32::try_from(offset).expect("a short paragraph"),
            },
            line_end: false,
        };
        let range = TextRange::between(place(start), place(end)).expect("one story");
        let found = *view
            .viewport()
            .range_boxes(range)
            .first()
            .expect("the character lies on a page near the viewport");
        let (x, y) = within(&found);
        let origin = view.canvas_bounds().origin;
        point(
            origin.x + px((found.left + x) as f32),
            origin.y + px((found.top + y) as f32),
        )
    })
}

/// Asserts that the caret or selection that the editor draws is the session's selection, where
/// the next edit goes.
pub fn assert_caret_is_session_selection(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    view.read_with(cx, |view, _| {
        let drawn = view
            .viewport()
            .selection()
            .expect("the editor draws a caret or a selection");
        let range = view.session().selection();
        let place = |position| {
            view.doc()
                .text_place_of(position)
                .map(|place| (place.story, place.at))
                .expect("the session's selection lies on the pages")
        };
        assert_eq!(
            ((drawn.0.story, drawn.0.at), (drawn.1.story, drawn.1.at)),
            (place(range.anchor), place(range.focus)),
            "the drawn caret is the session's selection"
        );
    });
}

/// Resets view settings (dialogs, find bar, paint format, compact chrome, ruler, zoom, theme,
/// measurement unit), replaces the active session in `hosted` with `docx`, and returns keyboard
/// focus to `view`.
pub fn reset_hosted_document<H: AppHost>(
    hosted: &Entity<HostedView<H>>,
    view: &Entity<EditorView>,
    fonts: &FontDb,
    face_count: usize,
    docx: &[u8],
    cx: &mut VisualTestContext,
) {
    view.update(cx, |view, cx| {
        let _ = view.dispatch(EditorCommand::CloseDialog, cx);
        let _ = view.dispatch(EditorCommand::CloseFind, cx);
        let _ = view.dispatch(EditorCommand::CancelPaintFormat, cx);
        if view.session().view_state().compact_chrome {
            let _ = view.dispatch(EditorCommand::ToggleCompactChrome, cx);
        }
        if !view.session().view_state().show_ruler {
            let _ = view.dispatch(EditorCommand::ToggleRuler, cx);
        }
        let _ = view.dispatch(EditorCommand::SetZoom(ZoomLevel::Percent(100)), cx);
        let _ = view.dispatch(EditorCommand::SetTheme(ThemeMode::System), cx);
        let _ = view.dispatch(
            EditorCommand::SetMeasurementUnit(MeasurementUnit::Inches),
            cx,
        );
    });
    let doc = DocSession::open_docx_bytes(fonts.clone(), face_count, docx, None)
        .expect("fresh test document opens");
    hosted.update(cx, |hosted, cx| {
        hosted.replace_document(doc, 0.0, cx);
    });
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
}

/// Verifies `bytes` passes [`PackageCheck`] with 0 findings and reopens cleanly as a
/// [`DocSession`], returning the reopened session for optional text-parity checks.
pub fn verify_docx_package(
    bytes: &[u8],
    checker: &PackageCheck,
    fonts: &FontDb,
    face_count: usize,
    label: &str,
) -> DocSession {
    let findings = checker
        .check(bytes, &Limits::default())
        .unwrap_or_else(|err| panic!("PackageCheck::check errored ({label}): {err:?}"));
    assert!(
        findings.is_empty(),
        "PackageCheck found {} issue(s) ({label}): {findings:#?}",
        findings.len()
    );
    DocSession::open_docx_bytes(fonts.clone(), face_count, bytes, None)
        .unwrap_or_else(|err| panic!("reopening saved DOCX failed ({label}): {err:?}"))
}
