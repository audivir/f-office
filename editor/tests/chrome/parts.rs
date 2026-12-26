//! Tests of the parts over the document view against the editor's own session: the find bar, the
//! link popover and chip, the dialogs, the word count pill and the refusal toast (Layer 2), and
//! pictures of the find bar and the dialogs in light and dark (Layer 3).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use f_office_editor::chrome::command::Command;
use f_office_editor::chrome::link_popover::caret_link_range;
use f_office_editor::chrome::menus::checked;
use f_office_editor::chrome::review_panel::ReviewEntry;
use f_office_editor::chrome::{
    ChromeState, ChromeTarget, EditorShell, FindStatus, ReviewItems, WordCountStatus, bind_keys,
};
use f_office_editor::contract::{
    Affinity, Alignment, CommandOutcome, CommentThread, EditPosition, EditRefusal, EditingAccess,
    EditingMode, EditorCommand, EditorSession, HostAction, HostCapabilities, MeasurementUnit,
    NodeKey, PageSetup, Selection, SourceDocument, TrackedChange, TrackedChangeKind, TriState,
    UiDialog,
};
use f_office_editor::doc::editing_options;
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, Modifiers, Render, Styled as _, TestAppContext,
    VisualTestContext, Window, div, px, size,
};

use super::{key, sample_state};

/// The name of the person of a session document, which their comments and suggestions carry.
const AUTHOR: &str = "Ada Lovelace";

/// A document view with the editor's own session behind it, as the app has.
struct SessionDoc {
    focus: FocusHandle,
    session: EditorSession,
    host_log: Vec<HostAction>,
}

impl SessionDoc {
    /// A document of one paragraph with the given text, whose text shows the tracked changes
    /// as the editor's pages do.
    fn new(text: &str, cx: &mut Context<Self>) -> SessionDoc {
        let bytes = f_office::blank_document(&f_office::BlankDocument::default())
            .expect("a blank document");
        let mut options = f_office::Options::default();
        options.markup_mode = editing_options().markup_mode;
        let source = f_office::PreparedDocument::open(&bytes, &options)
            .and_then(|prepared| prepared.source_document())
            .expect("the document reads");
        let mut session = EditorSession::new(source, bytes).expect("the document edits");
        session
            .dispatch(EditorCommand::InsertText(text.to_owned()))
            .expect("the text goes in");
        session.break_undo_coalescing();
        session.set_revision_author(Some(AUTHOR.to_owned()));
        SessionDoc {
            focus: cx.focus_handle(),
            session,
            host_log: Vec::new(),
        }
    }

    /// The text of the document's body.
    fn text(&self) -> String {
        self.session.source().plain_text(None)
    }

    /// The range of bytes from `start` to `end` of the one paragraph.
    fn range(&self, start: usize, end: usize) -> Selection {
        let first = self.session.source().paragraphs()[0];
        Selection::new(
            EditPosition::new(first, start, Affinity::After),
            EditPosition::new(first, end, Affinity::After),
        )
    }

    /// The page setup of the section that holds the selection's focus.
    fn page_setup(&self) -> PageSetup {
        self.session
            .source()
            .page_setup(self.session.selection().focus)
    }

    /// The selected text of the one paragraph.
    fn selected_text(&self) -> String {
        let selection = self.session.selection();
        let start = selection.anchor.offset.min(selection.focus.offset);
        let end = selection.anchor.offset.max(selection.focus.offset);
        self.text().get(start..end).unwrap_or_default().to_owned()
    }
}

impl Focusable for SessionDoc {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SessionDoc {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("session-doc")
            .track_focus(&self.focus)
            .size_full()
            .bg(gpui::rgb(0xe9eaee))
    }
}

impl ChromeTarget for SessionDoc {
    fn chrome_state(&self, _: &App) -> ChromeState {
        let session = &self.session;
        let has_selection = !session.selection().is_collapsed();
        let find_seed = has_selection
            .then(|| session.source().plain_text(Some(session.selection_range())))
            .filter(|text| !text.is_empty() && !text.contains('\n'));
        ChromeState {
            format: session.selection_format(),
            has_selection,
            selection: Some(session.selection()),
            find_seed,
            in_table: session
                .source()
                .cell_of(session.selection().focus.paragraph)
                .is_some(),
            can_undo: session.can_undo(),
            can_redo: session.can_redo(),
            has_copied_formatting: session.has_copied_formatting(),
            view: session.view_state().clone(),
            page_setup: self.page_setup(),
            find: FindStatus {
                matches: session.find_matches().len(),
                current: session.current_match_index(),
            },
            words: WordCountStatus {
                document: session.source().word_count(None),
                selection: has_selection.then(|| session.word_count()),
            },
            link_text: session.link_text(),
            link_range: caret_link_range(session),
            refusal: session.last_refusal().cloned(),
            access: session.editing_access(),
            review: Rc::new(ReviewItems::of(session)),
            ..sample_state()
        }
    }

    fn supports(&self, _: &EditorCommand) -> bool {
        true
    }

    fn host_capabilities(&self) -> HostCapabilities {
        HostCapabilities::web()
    }

    fn dispatch(
        &mut self,
        command: EditorCommand,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<CommandOutcome, EditRefusal> {
        let outcome = self.session.dispatch(command);
        // As the editor's view does: a copy goes to the clipboard.
        if let Ok(CommandOutcome::Clipboard { payload, .. }) = &outcome {
            cx.write_to_clipboard(ClipboardItem::new_string(payload.plain_text.clone()));
        }
        cx.notify();
        outcome
    }

    fn host_action(&mut self, action: HostAction, _: &mut Window, cx: &mut Context<Self>) {
        self.host_log.push(action);
        cx.notify();
    }

    fn clear_refusal(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.session.clear_last_refusal();
        cx.notify();
    }
}

/// Opens the chrome around a session document with the given text.
fn open_session<'a>(
    cx: &'a mut TestAppContext,
    text: &'static str,
) -> (
    Entity<EditorShell>,
    Entity<SessionDoc>,
    &'a mut VisualTestContext,
) {
    cx.update(gpui_component::init);
    let doc_slot: Rc<RefCell<Option<Entity<SessionDoc>>>> = Rc::default();
    let slot = doc_slot.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let doc = cx.new(|cx| SessionDoc::new(text, cx));
        bind_keys(&doc, cx).expect("the table's keys parse");
        *slot.borrow_mut() = Some(doc.clone());
        let focus = doc.read(cx).focus.clone();
        window.focus(&focus, cx);
        EditorShell::new(doc, window, cx)
    });
    let doc = doc_slot
        .borrow()
        .clone()
        .expect("the window made a document");
    cx.simulate_resize(size(px(1280.0), px(900.0)));
    cx.run_until_parked();
    (shell, doc, cx)
}

fn state(shell: &Entity<EditorShell>, cx: &mut VisualTestContext) -> ChromeState {
    shell.read_with(cx, |shell, cx| shell.state(cx))
}

fn dialog(shell: &Entity<EditorShell>, cx: &mut VisualTestContext) -> Option<UiDialog> {
    state(shell, cx).view.active_dialog
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Puts the focus in a field and types a new text over its text.
fn retype(cx: &mut VisualTestContext, selector: &'static str, text: &str) {
    click(cx, selector);
    cx.simulate_keystrokes(&key("secondary-a"));
    cx.simulate_input(text);
    cx.run_until_parked();
}

/// Opens a dialog's list and picks its `n`th choice, from 1, with the keyboard.
fn pick(cx: &mut VisualTestContext, selector: &'static str, n: usize) {
    click(cx, selector);
    for _ in 0..n {
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

fn run(shell: &Entity<EditorShell>, command: EditorCommand, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.run(Command::Editor(command), window, cx)
        });
    });
    cx.run_until_parked();
}

fn note(shell: &Entity<EditorShell>, cx: &mut VisualTestContext) -> Option<String> {
    shell.read_with(cx, |shell, cx| {
        shell.find_note(cx).map(|note| note.to_string())
    })
}

/// Ctrl+F searches as the user types and counts the matches; Enter and Shift+Enter step through
/// them; Match case narrows them; Escape closes the bar and keeps the match selected; Ctrl+H adds
/// the Replace row, where Enter replaces the current match and Replace all changes every match in
/// one undo step.
#[gpui::test]
fn the_find_bar_counts_steps_and_replaces(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "plan one plan two Plan");
    cx.simulate_keystrokes(&key("secondary-f"));
    assert_eq!(dialog(&shell, cx), Some(UiDialog::Find));
    assert!(cx.debug_bounds("find-bar").is_some());
    assert!(cx.debug_bounds("replace-field").is_none());

    cx.simulate_input("plan");
    cx.run_until_parked();
    assert_eq!(note(&shell, cx).as_deref(), Some("1 of 3"));
    cx.simulate_keystrokes("enter");
    assert_eq!(note(&shell, cx).as_deref(), Some("2 of 3"));
    cx.simulate_keystrokes("shift-enter shift-enter");
    assert_eq!(note(&shell, cx).as_deref(), Some("3 of 3"), "it wraps");

    click(cx, "find-match-case");
    assert_eq!(state(&shell, cx).find.matches, 2);

    cx.simulate_keystrokes("escape");
    assert_eq!(dialog(&shell, cx), None);
    assert!(cx.debug_bounds("find-bar").is_none());
    let selected = doc.read_with(cx, |doc, _| doc.selected_text());
    assert_eq!(selected, "plan", "the match stays selected");

    cx.simulate_keystrokes(&key("secondary-h"));
    assert_eq!(dialog(&shell, cx), Some(UiDialog::FindAndReplace));
    assert_eq!(
        note(&shell, cx).as_deref(),
        Some("1 of 2"),
        "it searches again"
    );
    retype(cx, "replace-field", "goal");
    cx.simulate_keystrokes("enter");
    let text = doc.read_with(cx, |doc, _| doc.text());
    assert_eq!(
        text, "goal one plan two Plan",
        "Enter replaces the current match"
    );
    click(cx, "replace-all");
    assert_eq!(note(&shell, cx).as_deref(), Some("Replaced 1"));
    let text = doc.read_with(cx, |doc, _| doc.text());
    assert_eq!(text, "goal one goal two Plan");
    run(&shell, EditorCommand::Undo, cx);
    let text = doc.read_with(cx, |doc, _| doc.text());
    assert_eq!(
        text, "goal one plan two Plan",
        "Replace all is one undo step"
    );
}

/// Ctrl+K opens the popover with the selected text; Apply is off until Link has text; Enter
/// writes the link. With the caret in the link, the chip opens the link through the host and
/// removes it.
#[gpui::test]
fn the_link_popover_writes_a_link_and_the_chip_removes_it(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "see the plan");
    doc.update(cx, |doc, cx| {
        let range = doc.range(8, 12);
        doc.session
            .dispatch(EditorCommand::SetSelection(range))
            .expect("the selection moves");
        cx.notify();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(&key("secondary-k"));
    assert_eq!(dialog(&shell, cx), Some(UiDialog::LinkPopover));
    assert!(cx.debug_bounds("link-popover").is_some());

    cx.simulate_input("https://example.com/plan");
    cx.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell, cx), None);
    assert_eq!(
        doc.read_with(cx, |doc, _| doc.text()),
        "see the plan",
        "the selected text keeps its words"
    );

    doc.update(cx, |doc, cx| {
        let range = doc.range(10, 10);
        doc.session
            .dispatch(EditorCommand::SetSelection(range))
            .expect("the caret moves");
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(
        state(&shell, cx).format.active_link_url.as_deref(),
        Some("https://example.com/plan")
    );
    assert!(cx.debug_bounds("link-chip").is_some());
    click(cx, "link-address");
    let opened = doc.read_with(cx, |doc, _| doc.host_log.clone());
    assert_eq!(
        opened,
        vec![HostAction::OpenUrl {
            url: "https://example.com/plan".to_owned()
        }]
    );
    click(cx, "link-remove");
    assert_eq!(state(&shell, cx).format.active_link_url, None);
    assert!(cx.debug_bounds("link-chip").is_none());
}

/// With nothing selected, Ctrl+K selects the word around the caret and links it, as Word does,
/// so the word is not written twice. On the link, Ctrl+K selects the whole link, and a new
/// address keeps the link's text and tooltip. The chip's Copy link puts the address on the
/// clipboard.
#[gpui::test]
fn the_link_popover_links_the_word_or_the_link_at_the_caret(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "see the plan");
    let caret_at = |offset, doc: &Entity<SessionDoc>, cx: &mut VisualTestContext| {
        doc.update(cx, |doc, cx| {
            let range = doc.range(offset, offset);
            doc.session
                .dispatch(EditorCommand::SetSelection(range))
                .expect("the caret moves");
            cx.notify();
        });
        cx.run_until_parked();
    };
    caret_at(10, &doc, cx);
    assert_eq!(state(&shell, cx).link_text, "plan");
    cx.simulate_keystrokes(&key("secondary-k"));
    assert_eq!(dialog(&shell, cx), Some(UiDialog::LinkPopover));
    let selected = doc.read_with(cx, |doc, _| doc.selected_text());
    assert_eq!(selected, "plan", "the popover selects the word");
    cx.simulate_input("https://example.com/plan");
    cx.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell, cx), None);
    assert_eq!(doc.read_with(cx, |doc, _| doc.text()), "see the plan");

    doc.update(cx, |doc, cx| {
        let range = doc.range(8, 12);
        doc.session
            .dispatch(EditorCommand::ApplyLink {
                url: "https://example.com/plan".to_owned(),
                text: None,
                tooltip: Some("The plan".to_owned()),
            })
            .and_then(|_| doc.session.dispatch(EditorCommand::SetSelection(range)))
            .expect("the link gets a tooltip");
        cx.notify();
    });
    caret_at(9, &doc, cx);
    cx.simulate_keystrokes(&key("secondary-k"));
    assert_eq!(dialog(&shell, cx), Some(UiDialog::LinkPopover));
    let selected = doc.read_with(cx, |doc, _| doc.selected_text());
    assert_eq!(selected, "plan", "the popover selects the whole link");
    cx.simulate_input("https://example.com/goal");
    cx.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell, cx), None);
    assert_eq!(doc.read_with(cx, |doc, _| doc.text()), "see the plan");
    caret_at(10, &doc, cx);
    let format = state(&shell, cx).format;
    assert_eq!(
        format.active_link_url.as_deref(),
        Some("https://example.com/goal")
    );
    assert_eq!(format.link_tooltip.as_deref(), Some("The plan"));

    click(cx, "link-copy");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("https://example.com/goal"));
}

/// Page setup starts from the document's margins; OK applies a new margin as one undo step;
/// margins that leave no room for text show a message and keep the dialog open.
#[gpui::test]
fn page_setup_applies_margins_and_keeps_impossible_ones_open(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "page");
    run(&shell, EditorCommand::OpenPageSetup, cx);
    assert_eq!(dialog(&shell, cx), Some(UiDialog::PageSetup));
    assert!(cx.debug_bounds("dialog").is_some());

    retype(cx, "margin-left", "2");
    click(cx, "dialog-ok");
    assert_eq!(dialog(&shell, cx), None);
    let left = doc.read_with(cx, |doc, _| doc.page_setup().margin_left_twips);
    assert_eq!(left, 2880);

    run(&shell, EditorCommand::OpenPageSetup, cx);
    retype(cx, "margin-left", "5");
    retype(cx, "margin-right", "5");
    cx.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell, cx), Some(UiDialog::PageSetup));
    assert!(cx.debug_bounds("dialog-message").is_some());
    let left = doc.read_with(cx, |doc, _| doc.page_setup().margin_left_twips);
    assert_eq!(left, 2880, "nothing changes");
    cx.simulate_keystrokes("escape");
    assert_eq!(dialog(&shell, cx), None);
    assert!(cx.debug_bounds("dialog").is_none());
}

/// The margins of the document: top, bottom, left and right.
fn margins(doc: &Entity<SessionDoc>, cx: &mut VisualTestContext) -> [i32; 4] {
    doc.read_with(cx, |doc, _| {
        let setup = doc.page_setup();
        [
            setup.margin_top_twips,
            setup.margin_bottom_twips,
            setup.margin_left_twips,
            setup.margin_right_twips,
        ]
    })
}

/// Page setup's list of units shows the margins in another unit with the person's changes and
/// makes it the view's unit. A margin that the person did not change keeps its length exactly,
/// though the unit rounds what it shows, and a number without a sign is in the dialog's unit.
#[gpui::test]
fn page_setup_switches_its_unit_and_keeps_the_changes(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "page");
    let [top, bottom, _, right] = margins(&doc, cx);
    // 1.25 inches shows as 3.18 cm, which reads back as 1803 twips.
    run(&shell, EditorCommand::OpenPageSetup, cx);
    retype(cx, "margin-left", "1.25");
    click(cx, "dialog-ok");
    assert_eq!(margins(&doc, cx), [top, bottom, 1800, right]);

    // 1.3 inches typed, then shown as 3.3 cm, which reads back as 1871 twips.
    run(&shell, EditorCommand::OpenPageSetup, cx);
    retype(cx, "margin-top", "1.3");
    pick(cx, "page-units", 2);
    assert_eq!(dialog(&shell, cx), Some(UiDialog::PageSetup));
    assert_eq!(state(&shell, cx).view.unit, MeasurementUnit::Centimeters);
    retype(cx, "margin-bottom", "2");
    click(cx, "dialog-ok");
    assert_eq!(dialog(&shell, cx), None);
    assert_eq!(margins(&doc, cx), [1872, 1134, 1800, right]);

    // The view keeps the unit: a bare number is in centimeters, and a sign names its own unit.
    run(&shell, EditorCommand::OpenPageSetup, cx);
    retype(cx, "margin-right", "25 mm");
    retype(cx, "margin-left", "1\"");
    retype(cx, "margin-bottom", "1,5");
    click(cx, "dialog-ok");
    assert_eq!(margins(&doc, cx), [1872, 850, 1440, 1417]);
    assert_eq!(state(&shell, cx).view.unit, MeasurementUnit::Centimeters);

    // Millimeters from the list, and Cancel: the unit stays the view's, and no margin changes.
    run(&shell, EditorCommand::OpenPageSetup, cx);
    pick(cx, "page-units", 3);
    assert_eq!(state(&shell, cx).view.unit, MeasurementUnit::Millimeters);
    click(cx, "dialog-cancel");
    assert_eq!(margins(&doc, cx), [1872, 850, 1440, 1417]);
    assert_eq!(state(&shell, cx).view.unit, MeasurementUnit::Millimeters);
}

/// Indentation options read a number in the view's unit and a number with a unit's sign in that
/// unit, and an indent that the person did not change keeps its length in any unit.
#[gpui::test]
fn indentation_reads_lengths_in_the_view_s_unit(cx: &mut TestAppContext) {
    let (shell, _, cx) = open_session(cx, "a paragraph");
    for (unit, typed, twips) in [
        (MeasurementUnit::Centimeters, "2", 1134),
        (MeasurementUnit::Centimeters, "1\"", 1440),
        (MeasurementUnit::Millimeters, "10", 567),
        (MeasurementUnit::Millimeters, "2,5 cm", 1417),
        (MeasurementUnit::Inches, "0.5", 720),
        (MeasurementUnit::Inches, "36 pt", 720),
        (MeasurementUnit::Inches, "1.25", 1800),
    ] {
        run(&shell, EditorCommand::SetMeasurementUnit(unit), cx);
        run(&shell, EditorCommand::OpenIndentation, cx);
        retype(cx, "indent-left", typed);
        click(cx, "dialog-ok");
        assert_eq!(dialog(&shell, cx), None, "{typed} in {unit:?}");
        let left = state(&shell, cx).format.indent_start_twips;
        assert_eq!(left, Some(twips), "{typed} in {unit:?}");
    }
    // The left indent of 1800 twips shows as 3.18 cm and stays 1800 twips.
    run(
        &shell,
        EditorCommand::SetMeasurementUnit(MeasurementUnit::Centimeters),
        cx,
    );
    run(&shell, EditorCommand::OpenIndentation, cx);
    retype(cx, "indent-right", "1");
    click(cx, "dialog-ok");
    let format = state(&shell, cx).format;
    assert_eq!(format.indent_start_twips, Some(1800));
    assert_eq!(format.indent_end_twips, Some(567));
}

/// The pill counts the words; a click opens the Word count dialog, whose check hides the pill;
/// Enter closes the dialog.
#[gpui::test]
fn the_word_count_pill_opens_the_dialog_that_hides_it(cx: &mut TestAppContext) {
    let (shell, _, cx) = open_session(cx, "one two three");
    assert_eq!(state(&shell, cx).words.document.words, 3);
    click(cx, "word-count-pill");
    assert_eq!(dialog(&shell, cx), Some(UiDialog::WordCount));
    click(cx, "word-count-check");
    assert!(!state(&shell, cx).view.show_word_count_pill);
    cx.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell, cx), None);
    assert!(cx.debug_bounds("word-count-pill").is_none());
}

/// The markup of the main part of the session's document.
fn main_xml(doc: &Entity<SessionDoc>, cx: &mut VisualTestContext) -> String {
    doc.read_with(cx, |doc, _| {
        String::from_utf8(doc.session.source().main().to_bytes()).expect("the part is UTF-8")
    })
}

/// Table properties set the height of the caret's row that the person typed, in the view's
/// unit, and change nothing when the person typed nothing.
#[gpui::test]
fn table_properties_set_the_row_height_that_the_person_typed(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "text");
    run(&shell, EditorCommand::InsertTable { rows: 2, cols: 2 }, cx);
    let before = main_xml(&doc, cx);
    run(&shell, EditorCommand::OpenTableProperties, cx);
    assert_eq!(dialog(&shell, cx), Some(UiDialog::TableProperties));
    click(cx, "dialog-ok");
    assert_eq!(
        (dialog(&shell, cx), main_xml(&doc, cx) == before),
        (None, true),
        "an OK without a change closes and changes nothing"
    );
    run(&shell, EditorCommand::OpenTableProperties, cx);
    retype(cx, "table-row-height", "0.5");
    click(cx, "dialog-ok");
    assert_eq!(dialog(&shell, cx), None);
    assert!(main_xml(&doc, cx).contains(r#"<w:trHeight w:val="720"/>"#));
}

/// Indentation options and Custom spacing apply their fields to the paragraph, and Custom
/// spacing starts from the paragraph's spacing.
#[gpui::test]
fn indentation_and_spacing_apply_to_the_paragraph(cx: &mut TestAppContext) {
    let (shell, _, cx) = open_session(cx, "a paragraph");
    run(&shell, EditorCommand::OpenIndentation, cx);
    retype(cx, "indent-left", "1");
    click(cx, "dialog-ok");
    assert_eq!(dialog(&shell, cx), None);
    assert_eq!(state(&shell, cx).format.indent_start_twips, Some(1440));

    run(&shell, EditorCommand::OpenSpacing, cx);
    retype(cx, "spacing-before", "12");
    cx.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell, cx), None);
    assert_eq!(state(&shell, cx).format.space_before_twips, Some(240));

    // Before starts from the paragraph's 12 pt: a 1 typed in front of it makes 112 pt.
    run(&shell, EditorCommand::OpenSpacing, cx);
    cx.simulate_keystrokes("home");
    cx.simulate_input("1");
    cx.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell, cx), None);
    assert_eq!(state(&shell, cx).format.space_before_twips, Some(2240));
}

/// Ctrl+/ lists the keys; Alt+/ searches the menus, Down moves to the next item and Enter runs
/// it.
#[gpui::test]
fn shortcuts_list_the_keys_and_menu_search_runs_an_item(cx: &mut TestAppContext) {
    let (shell, _, cx) = open_session(cx, "text");
    cx.simulate_keystrokes(&key("secondary-/"));
    assert_eq!(dialog(&shell, cx), Some(UiDialog::KeyboardShortcuts));
    assert!(cx.debug_bounds("shortcut-list").is_some());
    cx.simulate_keystrokes("escape");
    assert_eq!(dialog(&shell, cx), None);

    cx.simulate_keystrokes("alt-/");
    assert_eq!(dialog(&shell, cx), Some(UiDialog::MenuSearch));
    cx.simulate_input("align");
    cx.simulate_keystrokes("down enter");
    assert_eq!(dialog(&shell, cx), None);
    assert_eq!(state(&shell, cx).format.alignment, Some(Alignment::Center));

    cx.simulate_keystrokes("alt-/");
    cx.simulate_input("bold");
    cx.simulate_keystrokes("enter");
    assert_eq!(state(&shell, cx).format.bold, TriState::On);
}

/// A refused change shows the toast with the refusal's words for 4 seconds; Undo with nothing
/// to undo shows none.
#[gpui::test]
fn a_refusal_shows_a_toast_for_four_seconds(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "text");
    run(&shell, EditorCommand::Undo, cx);
    assert!(cx.debug_bounds("toast").is_none(), "Word says nothing");

    let mut impossible = PageSetup::default();
    impossible.margin_left_twips = 7000;
    impossible.margin_right_twips = 7000;
    run(&shell, EditorCommand::SetPageSetup(impossible), cx);
    assert!(cx.debug_bounds("toast").is_some());
    cx.executor().advance_clock(Duration::from_secs(4));
    cx.run_until_parked();
    assert!(cx.debug_bounds("toast").is_none());
    let refusal = doc.read_with(cx, |doc, _| doc.session.last_refusal().cloned());
    assert_eq!(refusal, None, "the view forgets the refusal");
}

/// Escape on a dialog's surface, and on a field, closes it, and the focus goes back to the
/// document.
#[gpui::test]
fn escape_closes_a_dialog_and_returns_the_focus(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "text");
    run(&shell, EditorCommand::OpenWordCount, cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(dialog(&shell, cx), None);
    run(&shell, EditorCommand::OpenIndentation, cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(dialog(&shell, cx), None);
    let focused = cx.update(|window, cx| doc.read(cx).focus.is_focused(window));
    assert!(focused, "the document has the focus");
}

/// Insert > Table ► opens as a Google Docs-style flyout submenu right beside the Insert menu,
/// showing `"C × R"` (columns wide × rows tall, e.g. `"3 × 2"` = 3 columns, 2 rows). Hovering
/// updates the live size, clicking a cell inserts that table and refocuses the document with caret
/// in cell `(0, 0)`, arrow keys + Enter navigate and insert from the submenu, Left at column 1
/// returns to the Insert menu, and Escape or an outside click dismisses without mutating.
#[gpui::test]
fn insert_table_submenu_flyout_hover_click_keyboard_and_dismiss(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "Intro");
    let before_blocks = doc.read_with(cx, |doc, _| body_blocks(doc.session.source()).len());

    // Open Insert menu -> highlight Table ► -> flyout submenu opens right beside Insert menu.
    cx.simulate_keystrokes("alt-shift-i down down");
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.open_menu_title()),
        Some(f_office_editor::chrome::command_table::TopMenu::Insert)
    );
    assert!(
        cx.debug_bounds("dialog-backdrop").is_none(),
        "Insert > Table ► opens as a submenu flyout, not a modal dialog"
    );
    let menu_popup = cx
        .debug_bounds("menu-popup")
        .expect("Insert menu popup is drawn");
    let picker_bounds = cx
        .debug_bounds("insert-table-picker")
        .expect("Table ► flyout submenu is drawn beside Insert > Table");
    assert!(
        picker_bounds.left() >= menu_popup.right() - px(8.0),
        "Table ► flyout sits beside the Insert menu: picker={picker_bounds:?}, menu={menu_popup:?}"
    );
    assert_eq!(
        shell.read_with(cx, |shell, cx| shell.insert_table_size(cx)),
        (1, 1)
    );
    assert_eq!(
        shell.read_with(cx, |shell, cx| shell.insert_table_label(cx)),
        "1 × 1"
    );

    // Clicking outside both the Insert menu and the Table ► flyout closes both without inserting.
    cx.simulate_click(
        gpui::point(
            menu_popup.right() + px(400.0),
            menu_popup.bottom() + px(200.0),
        ),
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.open_menu_title()),
        None
    );
    assert!(cx.debug_bounds("insert-table-picker").is_none());
    assert_eq!(
        doc.read_with(cx, |doc, _| body_blocks(doc.session.source()).len()),
        before_blocks
    );
    let focused = cx.update(|window, cx| doc.read(cx).focus.is_focused(window));
    assert!(focused, "outside click returns focus to document");

    // Re-open Insert > Table ►, hover column 3 row 2 ("3 × 2"), and click to insert 2 rows × 3 cols.
    cx.simulate_keystrokes("alt-shift-i down down");
    let cell_3x2 = cx
        .debug_bounds("insert-table-cell-3x2")
        .expect("cell 3x2 (3 cols, 2 rows) is drawn");
    cx.simulate_mouse_move(cell_3x2.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |shell, cx| shell.insert_table_size(cx)),
        (3, 2)
    );
    assert_eq!(
        shell.read_with(cx, |shell, cx| shell.insert_table_label(cx)),
        "3 × 2"
    );
    cx.simulate_click(cell_3x2.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.open_menu_title()),
        None
    );
    assert!(cx.debug_bounds("insert-table-picker").is_none());
    let focused = cx.update(|window, cx| doc.read(cx).focus.is_focused(window));
    assert!(focused, "focus returns to document after table insertion");

    let inserted_dims = doc.read_with(cx, |doc, _| table_size(doc.session.source()));
    assert_eq!(
        inserted_dims,
        Some((2, 3)),
        "\"3 × 2\" inserts 3 columns wide by 2 rows tall"
    );

    doc.update(cx, |doc, _| {
        doc.session
            .dispatch(EditorCommand::InsertText("Cell 0,0".to_owned()))
            .expect("typing into cell (0, 0) succeeds");
    });
    let cell_text = doc.read_with(cx, |doc, _| {
        let focus = doc.session.selection().focus;
        doc.session
            .source()
            .text(focus.paragraph)
            .ok()
            .map(|text| text.text().to_owned())
    });
    assert_eq!(cell_text.as_deref(), Some("Cell 0,0"));

    // Keyboard flow inside Insert > Table ► submenu: enter with Right, step to 4 × 3, Escape cancels,
    // Left at column 1 returns to Insert menu, and Enter inserts 3 rows × 4 cols.
    let (shell2, doc2, cx2) = open_session(cx, "");
    cx2.simulate_keystrokes("alt-shift-i down down right right escape");
    assert_eq!(
        shell2.read_with(cx2, |shell, _| shell.open_menu_title()),
        None
    );
    assert_eq!(
        doc2.read_with(cx2, |doc, _| body_blocks(doc.session.source()).len()),
        1,
        "Escape in Table ► submenu cancels without inserting"
    );
    let focused = cx2.update(|window, cx| doc2.read(cx).focus.is_focused(window));
    assert!(focused, "Escape returns focus to document");

    // Left at col 1 exits back to the Insert menu (still open), then Right re-enters the grid.
    cx2.simulate_keystrokes("alt-shift-i down down right left");
    assert_eq!(
        shell2.read_with(cx2, |shell, _| shell.open_menu_title()),
        Some(f_office_editor::chrome::command_table::TopMenu::Insert)
    );
    cx2.simulate_keystrokes("right right right down down");
    assert_eq!(
        shell2.read_with(cx2, |shell, cx| shell.insert_table_size(cx)),
        (3, 3)
    );
    assert_eq!(
        shell2.read_with(cx2, |shell, cx| shell.insert_table_label(cx)),
        "3 × 3"
    );
    cx2.simulate_keystrokes("right");
    assert_eq!(
        shell2.read_with(cx2, |shell, cx| shell.insert_table_label(cx)),
        "4 × 3"
    );
    cx2.simulate_keystrokes("enter");
    assert_eq!(
        shell2.read_with(cx2, |shell, _| shell.open_menu_title()),
        None
    );
    let dims = doc2.read_with(cx2, |doc, _| first_block_table_size(doc.session.source()));
    assert_eq!(
        dims,
        Some((3, 4)),
        "\"4 × 3\" inserts 4 columns wide by 3 rows tall"
    );

    // Mouse path from the menu bar: click Insert, hover the second row (Table ►, below Image),
    // flyout opens right beside Insert > Table ►, hover 2 × 5 -> inserts 5 rows × 2 cols.
    let (shell4, doc4, cx4) = open_session(cx, "");
    let insert_btn = cx4.debug_bounds("menu-Insert").expect("Insert menu button");
    cx4.simulate_click(insert_btn.center(), Modifiers::none());
    cx4.run_until_parked();
    let insert_popup = cx4.debug_bounds("menu-popup").expect("Insert menu popup");
    let table_row = gpui::point(insert_popup.center().x, insert_popup.top() + px(46.0));
    cx4.simulate_mouse_move(table_row, None, Modifiers::none());
    cx4.run_until_parked();
    let flyout_bounds = cx4
        .debug_bounds("insert-table-picker")
        .expect("hovering Insert > Table ► opens the flyout submenu");
    assert!(
        flyout_bounds.left() >= insert_popup.right() - px(8.0),
        "mouse-hovered Table ► flyout sits beside Insert menu"
    );
    let cell_2x5 = cx4
        .debug_bounds("insert-table-cell-2x5")
        .expect("cell 2x5 (2 cols, 5 rows) is drawn");
    cx4.simulate_mouse_move(cell_2x5.center(), None, Modifiers::none());
    cx4.run_until_parked();
    assert_eq!(
        shell4.read_with(cx4, |shell, cx| shell.insert_table_label(cx)),
        "2 × 5"
    );
    cx4.simulate_click(cell_2x5.center(), Modifiers::none());
    cx4.run_until_parked();
    let dims4 = doc4.read_with(cx4, |doc, _| first_block_table_size(doc.session.source()));
    assert_eq!(
        dims4,
        Some((5, 2)),
        "\"2 × 5\" inserts 2 columns wide by 5 rows tall"
    );

    // Standalone OpenInsertTable (e.g. from Menu Search) opens as a non-modal flyout with C × R.
    let (shell3, doc3, cx3) = open_session(cx, "");
    run(&shell3, EditorCommand::OpenInsertTable, cx3);
    assert_eq!(dialog(&shell3, cx3), Some(UiDialog::InsertTable));
    assert!(cx3.debug_bounds("dialog-backdrop").is_none());
    assert!(cx3.debug_bounds("insert-table-flyout").is_some());
    cx3.simulate_keystrokes("right right down");
    assert_eq!(
        shell3.read_with(cx3, |shell, cx| shell.insert_table_size(cx)),
        (3, 2)
    );
    assert_eq!(
        shell3.read_with(cx3, |shell, cx| shell.insert_table_label(cx)),
        "3 × 2"
    );
    cx3.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell3, cx3), None);
    let dims3 = doc3.read_with(cx3, |doc, _| first_block_table_size(doc.session.source()));
    assert_eq!(dims3, Some((2, 3)));
}

/// Word font-size shortcuts (`Ctrl+]` / `Ctrl+[`, `Cmd+]` / `Cmd+[` on macOS) step font size by
/// +1 pt / -1 pt without indenting, clamping to Word's 1..=1638 pt range across caret, multi-run
/// selections, and undo/redo (`Ctrl+Z` / `Ctrl+Shift+Z`), while `Ctrl+M` / `Ctrl+Shift+M` control
/// paragraph indent and `Ctrl+>` / `Ctrl+<` step the font-size ladder.
#[gpui::test]
fn font_size_and_indent_shortcuts_step_clamp_and_undo(cx: &mut TestAppContext) {
    use f_office_editor::contract::TriState;

    let (_, doc, cx) = open_session(cx, "hello world");
    let para_id = doc.read_with(cx, |doc, _| doc.session.selection().focus.paragraph);
    let at = |offset| EditPosition::new(para_id, offset, Affinity::After);

    // 1. Caret inside a word: Ctrl+Shift+. grows "hello" from 11 pt (22) -> 12 pt (24) without indenting.
    doc.update(cx, |doc, cx| {
        let mid = at(2);
        doc.session
            .dispatch(EditorCommand::SetSelection(Selection::caret(mid)))
            .expect("place caret inside word");
        cx.notify();
    });
    cx.run_until_parked();

    let indent_before = doc.read_with(cx, |doc, _| {
        doc.session.selection_format().indent_start_twips
    });
    cx.simulate_keystrokes(&key("secondary-shift-."));
    let (size_after_grow, indent_after_grow) = doc.read_with(cx, |doc, _| {
        let fmt = doc.session.selection_format();
        (fmt.font_size_half_pt, fmt.indent_start_twips)
    });
    assert_eq!(
        size_after_grow,
        Some(24),
        "Ctrl+Shift+. increases font size by +1 pt (22 -> 24 half-pt)"
    );
    assert_eq!(
        indent_after_grow, indent_before,
        "Ctrl+Shift+. must not change paragraph indent"
    );

    // Ctrl+Shift+, shrinks back to 11 pt (22 half-pt); Ctrl+Z undoes to 12 pt; Ctrl+Shift+Z redoes to 11 pt.
    cx.simulate_keystrokes(&key("secondary-shift-,"));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .font_size_half_pt),
        Some(22)
    );
    cx.simulate_keystrokes(&key("secondary-z"));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .font_size_half_pt),
        Some(24)
    );
    cx.simulate_keystrokes(&key("secondary-shift-z"));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .font_size_half_pt),
        Some(22)
    );

    // 2. Multi-run selection (bold "hello" + plain " world" both at 12 pt -> 13 pt -> 14 pt -> 13 pt).
    doc.update(cx, |doc, cx| {
        let hello = Selection::new(at(0), at(5));
        doc.session
            .dispatch(EditorCommand::SetSelection(hello))
            .expect("select hello");
        doc.session
            .dispatch(EditorCommand::ToggleBold)
            .expect("bold hello");
        let all = Selection::new(at(0), at(11));
        doc.session
            .dispatch(EditorCommand::SetSelection(all))
            .expect("select both runs");
        doc.session
            .dispatch(EditorCommand::SetFontSize(24))
            .expect("set 12 pt");
        cx.notify();
    });
    cx.run_until_parked();

    cx.simulate_keystrokes(&key("secondary-shift-."));
    let (fmt_after, run_sizes) = doc.read_with(cx, |doc, _| {
        let fmt = doc.session.selection_format();
        let sizes = run_sizes_of(doc.session.source(), para_id);
        (fmt, sizes)
    });
    assert_eq!(fmt_after.font_size_half_pt, Some(26));
    assert_eq!(
        fmt_after.bold,
        TriState::Mixed,
        "multi-run selection preserves bold on first run"
    );
    assert!(run_sizes.len() >= 2, "selection spans multiple runs");
    assert!(
        run_sizes.iter().all(|s| *s == Some(26)),
        "every run in selection stepped +1 pt to 13 pt: {run_sizes:?}"
    );

    // Shifted-symbol form Ctrl+> steps 13 pt -> 14 pt (28), and Ctrl+< steps back to 13 pt (26).
    cx.simulate_keystrokes(&key("secondary->"));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .font_size_half_pt),
        Some(28)
    );
    cx.simulate_keystrokes(&key("secondary-<"));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .font_size_half_pt),
        Some(26)
    );

    // 3. Clamping at Word's lower (1 pt = 2 half-pt) and upper (1638 pt = 3276 half-pt) limits.
    doc.update(cx, |doc, cx| {
        doc.session
            .dispatch(EditorCommand::SetFontSize(2))
            .expect("set 1 pt");
        cx.notify();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(&key("secondary-shift-,"));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .font_size_half_pt),
        Some(2),
        "Ctrl+Shift+, clamps at 1 pt (2 half-pt)"
    );

    doc.update(cx, |doc, cx| {
        doc.session
            .dispatch(EditorCommand::SetFontSize(3_276))
            .expect("set 1638 pt");
        cx.notify();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(&key("secondary-shift-."));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .font_size_half_pt),
        Some(3_276),
        "Ctrl+Shift+. clamps at 1638 pt (3276 half-pt)"
    );

    // 4. Paragraph indent uses Google Docs Ctrl+] / Ctrl+[ without colliding with font size.
    cx.simulate_keystrokes(&key("secondary-]"));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .indent_start_twips),
        Some(720),
        "Ctrl+] increases paragraph indent by 0.5 in (720 twips)"
    );
    cx.simulate_keystrokes(&key("secondary-["));
    assert_eq!(
        doc.read_with(cx, |doc, _| doc
            .session
            .selection_format()
            .indent_start_twips),
        Some(0),
        "Ctrl+[ decreases paragraph indent back to 0"
    );
}

/// Insert > Break > Column break, Insert > Horizontal line, Format > Columns (1/2/3),
/// and Format > Paint format / Copy formatting / Paste formatting are wired into menus,
/// checkmarks, shortcuts, and produce PackageCheck-clean DOCX output.
#[gpui::test]
fn columns_breaks_horizontal_line_and_paint_format_chrome_state_and_shortcuts(
    cx: &mut TestAppContext,
) {
    use f_office_editor::chrome::command::Command;
    use f_office_editor::chrome::menus;

    let (shell, doc, cx) = open_session(cx, "Alpha Beta");
    let before = state(&shell, cx);
    assert_eq!(before.page_setup.columns, 1);
    assert_eq!(
        menus::checked(&Command::Editor(EditorCommand::SetColumns(1)), &before),
        Some(true)
    );
    assert_eq!(
        menus::checked(&Command::Editor(EditorCommand::SetColumns(2)), &before),
        Some(false)
    );
    assert_eq!(
        menus::checked(&Command::Editor(EditorCommand::TogglePaintFormat), &before),
        Some(false)
    );

    // Format > Columns > 2 columns updates checkmark state cleanly.
    shell.update_in(cx, |shell, window, cx| {
        shell.run(Command::Editor(EditorCommand::SetColumns(2)), window, cx);
    });
    let two_cols = state(&shell, cx);
    assert_eq!(two_cols.page_setup.columns, 2);
    assert_eq!(
        menus::checked(&Command::Editor(EditorCommand::SetColumns(2)), &two_cols),
        Some(true)
    );
    assert_eq!(
        menus::checked(&Command::Editor(EditorCommand::SetColumns(1)), &two_cols),
        Some(false)
    );

    // Insert > Break > Column break (secondary-shift-enter) and Insert > Horizontal line.
    cx.simulate_keystrokes(&key("secondary-shift-enter"));
    shell.update_in(cx, |shell, window, cx| {
        shell.run(
            Command::Editor(EditorCommand::InsertHorizontalLine),
            window,
            cx,
        );
    });
    assert!(doc.read_with(cx, |doc, _| body_blocks(doc.session.source()).len() >= 2));

    // Format > Copy formatting / Paint format toggle + Paste formatting shortcut.
    shell.update_in(cx, |shell, window, cx| {
        shell.run(Command::Editor(EditorCommand::ToggleBold), window, cx);
        shell.run(
            Command::Editor(EditorCommand::TogglePaintFormat),
            window,
            cx,
        );
    });
    let armed = state(&shell, cx);
    assert!(armed.view.paint_format_active);
    assert!(armed.has_copied_formatting);
    assert_eq!(
        menus::checked(&Command::Editor(EditorCommand::TogglePaintFormat), &armed),
        Some(true)
    );
    shell.update_in(cx, |shell, window, cx| {
        shell.run(
            Command::Editor(EditorCommand::TogglePaintFormat),
            window,
            cx,
        );
    });
    assert!(!state(&shell, cx).view.paint_format_active);

    // Saved DOCX has zero PackageCheck findings.
    let saved = doc.read_with(cx, |doc, _| doc.session.to_docx_bytes().unwrap());
    let findings = f_office::package_check::check(
        &saved,
        f_office::Target::default(),
        &f_office::Limits::default(),
    )
    .unwrap();
    assert!(findings.is_empty(), "PackageCheck findings: {findings:?}");
}

#[gpui::test]
fn insert_image_menu_toolbar_search_and_hide(cx: &mut TestAppContext) {
    use f_office_editor::chrome::ChromeConfig;
    use f_office_editor::chrome::command::Command;
    use f_office_editor::chrome::command_table::{TopMenu, row_with_id};
    use f_office_editor::chrome::toolbar::Control;

    let row = row_with_id("insertImage").expect("insertImage command row");
    assert_eq!(row.command, Command::Editor(EditorCommand::OpenInsertImage));
    assert_eq!(row.label.as_ref(), "Image");
    let place = row.place.expect("Insert > Image lives in Insert menu");
    assert_eq!(place.menu, TopMenu::Insert);
    assert!(place.path.is_empty());

    // Toolbar carries Control::Image right beside Control::Link in ToolbarGroup::Link.
    assert!(Control::ALL.contains(&Control::Image));

    // Menu Search finds and runs Insert > Image.
    let (shell, _, cx) = open_session(cx, "Hello");
    cx.simulate_keystrokes("alt-/");
    assert_eq!(dialog(&shell, cx), Some(UiDialog::MenuSearch));
    cx.simulate_input("Image");
    cx.simulate_keystrokes("enter");
    assert_eq!(dialog(&shell, cx), None);

    // ChromeConfig::hide("insertImage") hides Insert > Image cleanly.
    let mut cfg = ChromeConfig::full();
    cfg.hide("insertImage").expect("hide insertImage");
    assert!(cfg.hides(&Command::Editor(EditorCommand::OpenInsertImage)));
}

pub(crate) mod pictures {
    //! Layer 3: the find bar and the dialogs drawn on Mesa's software Vulkan driver.

    use f_office_editor::chrome::{EditorShell, bind_keys};
    use f_office_editor::contract::{EditorCommand, ThemeMode};
    use gpui::{AppContext as _, px, size};

    use super::SessionDoc;
    use crate::headless::{app, capture};
    use crate::pictures::folder;

    #[test]
    fn layer3_find_bar_and_dialogs_in_light_and_dark() {
        let mut cx = app();
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for (name, open) in [
                ("find-replace", EditorCommand::OpenReplace),
                ("page-setup", EditorCommand::OpenPageSetup),
                ("word-count", EditorCommand::OpenWordCount),
                ("custom-spacing", EditorCommand::OpenSpacing),
            ] {
                let window = cx
                    .open_window(size(px(1280.0), px(720.0)), move |window, cx| {
                        let doc = cx.new(|cx| {
                            let mut doc = SessionDoc::new("A plan for the quarter", cx);
                            for command in [EditorCommand::SetTheme(mode), open] {
                                doc.session.dispatch(command).expect("the view opens it");
                            }
                            doc
                        });
                        bind_keys(&doc, cx).expect("the table's keys parse");
                        cx.new(|cx| EditorShell::new(doc, window, cx))
                    })
                    .expect("a headless window opens");
                let image = capture(&mut cx, window.into());
                let file = format!("{name}-{}.png", format!("{mode:?}").to_lowercase());
                image.save(folder().join(file)).expect("the picture saves");
            }
        }
    }
}

/// The namespace of WordprocessingML.
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The first child of `node` that is the WordprocessingML element `name`.
fn child_named(source: &SourceDocument, node: NodeKey, name: &str) -> Option<NodeKey> {
    let part = source.main();
    part.children(node).find(|&child| part.is(child, W, name))
}

/// The blocks of the document's body: its paragraphs, tables and other elements before its
/// section properties.
fn body_blocks(source: &SourceDocument) -> Vec<NodeKey> {
    let part = source.main();
    let Some(body) = part
        .root_element()
        .ok()
        .and_then(|root| child_named(source, root, "body"))
    else {
        return Vec::new();
    };
    part.children(body)
        .filter(|&child| part.name(child).is_some() && !part.is(child, W, "sectPr"))
        .collect()
}

/// The rows and the columns of the table `table`: its `w:tr` elements and the columns of its
/// grid.
fn size_of_table(source: &SourceDocument, table: NodeKey) -> (usize, usize) {
    let part = source.main();
    let rows = part
        .children(table)
        .filter(|&child| part.is(child, W, "tr"))
        .count();
    let columns = child_named(source, table, "tblGrid").map_or(0, |grid| {
        part.children(grid)
            .filter(|&child| part.is(child, W, "gridCol"))
            .count()
    });
    (rows, columns)
}

/// The rows and the columns of the body's first table.
fn table_size(source: &SourceDocument) -> Option<(usize, usize)> {
    let part = source.main();
    body_blocks(source)
        .into_iter()
        .find(|&block| part.is(block, W, "tbl"))
        .map(|table| size_of_table(source, table))
}

/// The rows and the columns of the body's first block when it is a table.
fn first_block_table_size(source: &SourceDocument) -> Option<(usize, usize)> {
    let part = source.main();
    body_blocks(source)
        .first()
        .copied()
        .filter(|&block| part.is(block, W, "tbl"))
        .map(|table| size_of_table(source, table))
}

/// The font size (`w:sz`) in half points that each run of `paragraph` with text sets itself.
fn run_sizes_of(source: &SourceDocument, paragraph: NodeKey) -> Vec<Option<u32>> {
    let part = source.main();
    part.children(paragraph)
        .filter(|&run| part.is(run, W, "r") && child_named(source, run, "t").is_some())
        .map(|run| {
            child_named(source, run, "rPr")
                .and_then(|properties| child_named(source, properties, "sz"))
                .and_then(|size| part.attribute(size, Some(W), "val"))
                .and_then(|value| value.parse().ok())
        })
        .collect()
}

/// Moves the selection of the one paragraph to the bytes from `start` to `end`.
fn select_bytes(doc: &Entity<SessionDoc>, start: usize, end: usize, cx: &mut VisualTestContext) {
    doc.update(cx, |doc, cx| {
        let range = doc.range(start, end);
        doc.session
            .dispatch(EditorCommand::SetSelection(range))
            .expect("the selection moves");
        cx.notify();
    });
    cx.run_until_parked();
}

/// Runs `command` on the session document, as a key of the document does.
fn run_on(doc: &Entity<SessionDoc>, command: EditorCommand, cx: &mut VisualTestContext) {
    doc.update(cx, |doc, cx| {
        doc.session.dispatch(command).expect("the command runs");
        cx.notify();
    });
    cx.run_until_parked();
}

fn threads(doc: &Entity<SessionDoc>, cx: &mut VisualTestContext) -> Vec<CommentThread> {
    doc.read_with(cx, |doc, _| doc.session.comment_threads())
}

fn changes(doc: &Entity<SessionDoc>, cx: &mut VisualTestContext) -> Vec<TrackedChange> {
    doc.read_with(cx, |doc, _| doc.session.tracked_changes())
}

/// The selector of a control whose name holds a comment's ID.
fn named(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

/// Ctrl+Alt+M opens the card of a new comment on the word at the caret, and Ctrl+Enter posts it
/// with the person's name and the time. The thread's card offers a reply, Resolve, Reopen in the
/// group of resolved threads, and the delete of each of the person's comments.
#[gpui::test]
fn a_comment_card_posts_replies_resolves_reopens_and_deletes(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "see the plan");
    assert!(
        cx.debug_bounds("review-panel").is_none(),
        "a document without comments or suggestions shows no panel"
    );
    select_bytes(&doc, 10, 10, cx);
    cx.simulate_keystrokes(&key("secondary-alt-m"));
    assert_eq!(dialog(&shell, cx), Some(UiDialog::CommentDraft));
    assert!(cx.debug_bounds("review-draft").is_some());
    assert_eq!(doc.read_with(cx, |doc, _| doc.selected_text()), "plan");

    cx.simulate_keystrokes(&key("secondary-enter"));
    assert_eq!(
        dialog(&shell, cx),
        Some(UiDialog::CommentDraft),
        "an empty field posts nothing"
    );
    cx.simulate_input("Check the date");
    cx.simulate_keystrokes(&key("secondary-enter"));
    assert_eq!(dialog(&shell, cx), None);
    assert!(cx.debug_bounds("review-draft").is_none());
    let posted = threads(&doc, cx);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].comment.text, "Check the date");
    assert_eq!(posted[0].comment.author, AUTHOR);
    assert!(posted[0].comment.date.is_some(), "the comment has its time");
    assert!(cx.debug_bounds("review-thread-0").is_some());

    select_bytes(&doc, 0, 0, cx);
    click(cx, "review-thread-0");
    assert_eq!(
        doc.read_with(cx, |doc, _| doc.selected_text()),
        "plan",
        "a click on the card selects its text"
    );
    assert!(
        cx.debug_bounds("review-reply-0").is_some(),
        "the open card offers a reply"
    );
    cx.simulate_input("Done");
    cx.simulate_keystrokes(&key("secondary-enter"));
    let replied = threads(&doc, cx);
    assert_eq!(replied[0].replies.len(), 1);
    assert_eq!(replied[0].replies[0].text, "Done");
    assert_eq!(replied[0].replies[0].author, AUTHOR);

    click(cx, "review-resolve-0");
    assert!(threads(&doc, cx)[0].resolved);
    assert!(
        cx.debug_bounds("review-thread-0").is_none(),
        "the thread leaves the open cards"
    );
    assert!(
        cx.debug_bounds("review-resolved-0").is_none(),
        "the group starts closed"
    );
    click(cx, "review-resolved");
    assert!(cx.debug_bounds("review-resolved-0").is_some());
    click(cx, "review-reopen-0");
    assert!(!threads(&doc, cx)[0].resolved);
    assert!(cx.debug_bounds("review-thread-0").is_some());

    let reply = replied[0].replies[0].id.clone();
    click(cx, named(format!("review-delete-{reply}")));
    assert!(threads(&doc, cx)[0].replies.is_empty());
    let comment = replied[0].comment.id.clone();
    click(cx, named(format!("review-delete-{comment}")));
    assert!(threads(&doc, cx).is_empty());
    assert!(cx.debug_bounds("review-panel").is_none());
    assert_eq!(doc.read_with(cx, |doc, _| doc.text()), "see the plan");
}

/// A press outside the card of a new comment keeps a text that the person wrote, Escape and
/// Cancel close it without a comment, and a press outside an empty card closes it.
#[gpui::test]
fn the_card_of_a_new_comment_keeps_its_text_until_escape(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "see the plan");
    select_bytes(&doc, 4, 7, cx);
    cx.simulate_keystrokes(&key("secondary-alt-m"));
    cx.simulate_input("Why");
    let outside = cx
        .debug_bounds("ruler-horizontal")
        .expect("the ruler is drawn")
        .center();
    cx.simulate_click(outside, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        dialog(&shell, cx),
        Some(UiDialog::CommentDraft),
        "the text stays"
    );
    click(cx, "review-draft-cancel");
    assert_eq!(dialog(&shell, cx), None);
    assert!(threads(&doc, cx).is_empty());

    cx.simulate_keystrokes(&key("secondary-alt-m"));
    assert_eq!(dialog(&shell, cx), Some(UiDialog::CommentDraft));
    cx.simulate_input("Why");
    cx.simulate_keystrokes("escape");
    assert_eq!(dialog(&shell, cx), None);
    assert!(threads(&doc, cx).is_empty());

    cx.simulate_keystrokes(&key("secondary-alt-m"));
    assert!(dialog(&shell, cx).is_some());
    cx.simulate_click(outside, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        dialog(&shell, cx),
        None,
        "a press outside closes an empty card"
    );
}

/// Ctrl+Alt+Shift+X turns Suggesting on: the mode button shows it, typed text and a typed
/// replacement become the person's suggestions, each with its card, and Accept and Reject on the
/// cards apply them. Ctrl+Alt+Shift+Z goes back to Editing.
#[gpui::test]
fn suggesting_makes_cards_that_accept_and_reject(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "see the plan");
    assert!(
        cx.debug_bounds("editing-mode").is_some(),
        "the toolbar has the mode button"
    );
    cx.simulate_keystrokes(&key("secondary-alt-shift-x"));
    let shown = state(&shell, cx);
    assert_eq!(shown.view.editing_mode, EditingMode::Suggesting);
    let suggesting = Command::Editor(EditorCommand::SetEditingMode(EditingMode::Suggesting));
    assert_eq!(checked(&suggesting, &shown), Some(true));

    select_bytes(&doc, 12, 12, cx);
    run_on(&doc, EditorCommand::InsertText(" now".to_owned()), cx);
    let listed = changes(&doc, cx);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kind, TrackedChangeKind::Insertion);
    assert_eq!(listed[0].author, AUTHOR);
    click(cx, "review-accept-0");
    assert!(changes(&doc, cx).is_empty());
    assert_eq!(doc.read_with(cx, |doc, _| doc.text()), "see the plan now");

    select_bytes(&doc, 8, 12, cx);
    run_on(&doc, EditorCommand::InsertText("idea".to_owned()), cx);
    assert_eq!(changes(&doc, cx).len(), 2);
    assert_eq!(
        state(&shell, cx).review.entries,
        [ReviewEntry::Change {
            change: 0,
            with: Some(1),
        }],
        "the deletion and the insertion make one Replace card"
    );
    click(cx, "review-reject-0");
    assert!(changes(&doc, cx).is_empty());
    assert_eq!(doc.read_with(cx, |doc, _| doc.text()), "see the plan now");

    cx.simulate_keystrokes(&key("secondary-alt-shift-z"));
    assert_eq!(state(&shell, cx).view.editing_mode, EditingMode::Editing);
}

/// A commenter works in Suggesting and Viewing: Editing's key changes nothing, their own
/// suggestion's card offers Reject and no Accept, and another person's offers neither. A viewer
/// works in Viewing: a comment's key opens nothing, and the cards offer nothing.
#[gpui::test]
fn the_access_locks_the_modes_and_the_cards(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open_session(cx, "see the plan");
    doc.update(cx, |doc, cx| {
        doc.session
            .set_revision_author(Some("Grace Hopper".to_owned()));
        cx.notify();
    });
    run_on(
        &doc,
        EditorCommand::SetEditingMode(EditingMode::Suggesting),
        cx,
    );
    select_bytes(&doc, 0, 0, cx);
    run_on(&doc, EditorCommand::InsertText("So ".to_owned()), cx);
    doc.update(cx, |doc, cx| {
        doc.session.set_revision_author(Some(AUTHOR.to_owned()));
        doc.session.set_editing_access(EditingAccess::Comment);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(state(&shell, cx).view.editing_mode, EditingMode::Suggesting);
    let length = doc.read_with(cx, |doc, _| doc.text().len());
    select_bytes(&doc, length, length, cx);
    run_on(&doc, EditorCommand::InsertText(" now".to_owned()), cx);
    assert_eq!(changes(&doc, cx).len(), 2);

    cx.simulate_keystrokes(&key("secondary-alt-shift-z"));
    assert_eq!(
        state(&shell, cx).view.editing_mode,
        EditingMode::Suggesting,
        "a commenter cannot edit"
    );
    assert!(cx.debug_bounds("review-accept-0").is_none());
    assert!(
        cx.debug_bounds("review-reject-0").is_none(),
        "another person's suggestion"
    );
    assert!(cx.debug_bounds("review-accept-1").is_none());
    assert!(
        cx.debug_bounds("review-reject-1").is_some(),
        "the person's own suggestion"
    );
    cx.simulate_keystrokes(&key("secondary-alt-m"));
    assert_eq!(
        dialog(&shell, cx),
        Some(UiDialog::CommentDraft),
        "a commenter comments"
    );
    cx.simulate_keystrokes("escape");

    doc.update(cx, |doc, cx| {
        doc.session.set_editing_access(EditingAccess::View);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(state(&shell, cx).view.editing_mode, EditingMode::Viewing);
    cx.simulate_keystrokes(&key("secondary-alt-m"));
    assert_eq!(dialog(&shell, cx), None, "a viewer does not comment");
    cx.simulate_keystrokes(&key("secondary-alt-shift-x"));
    assert_eq!(state(&shell, cx).view.editing_mode, EditingMode::Viewing);
    assert!(cx.debug_bounds("review-reject-1").is_none());
    assert!(
        cx.debug_bounds("review-panel").is_some(),
        "a viewer still reads the cards"
    );
}
