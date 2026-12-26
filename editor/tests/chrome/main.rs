//! Tests of the editor's chrome: the toolbar's overflow at the four widths, the keys, the menus
//! and their check marks, the rulers, the title field, the theme and the choices of a page that
//! embeds the editor (Layer 2, `#[gpui::test]`), and pictures of the window in light and dark at
//! the four widths and without its header (Layer 3, Lavapipe).

#![cfg(not(target_family = "wasm"))]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use f_office_editor::chrome::browser_keys::KeyHost;
use f_office_editor::chrome::command::{Command, Indents, Margins, Rgb, Twips, pressed};
use f_office_editor::chrome::command_table::{TopMenu, key_bindings};
use f_office_editor::chrome::measure::RulerMarks;
use f_office_editor::chrome::menus::checked;
use f_office_editor::chrome::palette::ThemeColors;
use f_office_editor::chrome::rulers::{Handle, RulerGeometry, drag_command};
use f_office_editor::chrome::toolbar::{Control, ToolbarGroup};
use f_office_editor::chrome::{
    AgentPopoverInfo, ChromeConfig, ChromeState, ChromeTarget, ConnectedAgentInfo, CustomItem,
    EditorShell, FindStatus, FolderCrumb, FolderEntry, FolderEntryKind, FolderListing, FontChoices,
    PageStatus, RecentDocument, WordCountStatus, bind_keys,
};
use f_office_editor::contract::{
    Alignment, BorderStyle, BuiltInStyle, CellBorderSides, CommandOutcome, EditRefusal,
    EditingAccess, EditorCommand, EditorViewState, HostAction, HostCapabilities, LineStyle,
    ListKind, MeasurementUnit, PageSetup, SelectionFormat, SyncStatus, TabStop, TabStopKind,
    ThemeMode, TriState, UiDialog, ZoomLevel,
};
use f_office_editor::theme::ChromeTheme;
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, Modifiers, MouseButton, OperatingSystem, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use gpui_component::theme::Theme;

/// The modifier that the editor's `secondary` keys use on this system.
fn key(keys: &str) -> String {
    let secondary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    keys.replace("secondary", secondary)
}

/// A stand-in for the document view: it keeps a state, records each command and applies the
/// commands whose effect the chrome shows.
struct TestDoc {
    focus: FocusHandle,
    state: ChromeState,
    host: HostCapabilities,
    /// The commands of the editor that the document does not carry out.
    unsupported: Vec<EditorCommand>,
    /// What the chrome draws and offers, as a page that embeds the editor chooses.
    config: ChromeConfig,
    log: Vec<Command>,
    /// The renames that the host started in its own title field, which takes the keyboard.
    renames: usize,
    /// Recorded AutoSave toggle calls (`set_auto_save`).
    auto_save_toggles: Vec<bool>,
    /// Recorded client-side close requests (`request_close`).
    close_requests: usize,
    /// Whether `request_close` permits immediate window close.
    allow_close: bool,
    /// Sample recent documents returned by `recent_documents`.
    recent: Vec<RecentDocument>,
    /// Paths opened via `open_recent_document`.
    opened_recent: Vec<String>,
    /// Paths removed via `remove_recent_document`.
    removed_recent: Vec<String>,
    /// Count of `clear_recent_documents` calls.
    cleared_recent: usize,
    /// Simulated local folders keyed by folder path for the in-app Files explorer.
    folders: BTreeMap<String, FolderListing>,
    /// Starting folder key returned when `list_folder(None)` is requested.
    default_folder: Option<String>,
    /// Live Connect Agent popover metadata returned by `agent_popover_info`.
    agent_info: AgentPopoverInfo,
}

/// A host that carries out every host action, as the web host does.
const ALL_HOST: HostCapabilities = HostCapabilities::web();

/// Sets a length that a command carries.
fn set(length: &mut Twips, value: Option<i32>) {
    if let Some(value) = value {
        *length = Twips(value);
    }
}

/// The formatting of the sample selection: bold, partly italic, Aptos at 11 points, Normal,
/// aligned at the start and indented half an inch.
fn sample_format() -> SelectionFormat {
    let mut format = SelectionFormat::default();
    format.bold = TriState::On;
    format.italic = TriState::Mixed;
    format.font_family = Some("Aptos".to_owned());
    format.font_size_half_pt = Some(22);
    format.style = Some(BuiltInStyle::Normal);
    format.alignment = Some(Alignment::Start);
    format.indent_start_twips = Some(720);
    format
}

fn sample_state() -> ChromeState {
    ChromeState {
        title: "Quarterly plan".into(),
        sync: SyncStatus::Saved,
        auto_save: None,
        agents: 1,
        update_pill: None,
        account: None,
        drawing_font: Some("Intos CF".into()),
        format: sample_format(),
        has_selection: true,
        selection: None,
        find_seed: None,
        in_table: false,
        cell_size: None,
        can_undo: true,
        can_redo: false,
        has_copied_formatting: false,
        view: EditorViewState::default(),
        access: EditingAccess::Edit,
        review: Rc::default(),
        fonts: FontChoices {
            headings: "Aptos Display".into(),
            body: "Aptos".into(),
            recent: vec!["Arial".into()],
            all: vec!["Arial".into(), "Calibri".into(), "Times New Roman".into()],
            faces: BTreeMap::new(),
            stand_ins: BTreeMap::new(),
        },
        theme_colors: ThemeColors([
            Rgb(0xFFFFFF),
            Rgb(0x000000),
            Rgb(0xE8E8E8),
            Rgb(0x0E2841),
            Rgb(0x156082),
            Rgb(0xE97132),
            Rgb(0x196B24),
            Rgb(0x0F9ED5),
            Rgb(0xA02B93),
            Rgb(0x4EA72E),
        ]),
        ruler: RulerGeometry {
            unit: MeasurementUnit::Inches,
            page_left: 40.0,
            page_top: 16.0,
            scale: 96.0 / 1440.0,
            page_width: Twips(12240),
            page_height: Twips(15840),
            margins: Margins {
                left: Twips(1440),
                right: Twips(1440),
                top: Twips(1440),
                bottom: Twips(1440),
            },
            indents: Some(Indents {
                left: Twips(720),
                right: Twips(0),
                first_line: Twips(0),
            }),
            tab_stops: vec![TabStop::new(2880, TabStopKind::Left)],
        },
        page_setup: PageSetup::default(),
        find: FindStatus::default(),
        words: WordCountStatus::default(),
        pages: PageStatus {
            current: 0,
            count: 3,
            zoom_percent: 100,
        },
        link_text: String::new(),
        link_range: None,
        selection_bounds: None,
        link_bounds: None,
        refusal: None,
        collaborators: Vec::new(),
        following: None,
    }
}

impl TestDoc {
    fn new(
        host: HostCapabilities,
        unsupported: Vec<EditorCommand>,
        cx: &mut Context<Self>,
    ) -> TestDoc {
        TestDoc {
            focus: cx.focus_handle(),
            state: sample_state(),
            host,
            unsupported,
            config: ChromeConfig::full(),
            log: Vec::new(),
            renames: 0,
            auto_save_toggles: Vec::new(),
            close_requests: 0,
            allow_close: true,
            recent: Vec::new(),
            opened_recent: Vec::new(),
            removed_recent: Vec::new(),
            cleared_recent: 0,
            folders: BTreeMap::new(),
            default_folder: None,
            agent_info: AgentPopoverInfo::default(),
        }
    }
}

impl Focusable for TestDoc {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TestDoc {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let ruler = &self.state.ruler;
        div()
            .id("test-doc")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(gpui::rgb(0xe9eaee))
            .child(
                div()
                    .absolute()
                    .left(px(ruler.page_left))
                    .top(px(ruler.page_top))
                    .w(px(ruler.page_width.0 as f32 * ruler.scale))
                    .h(px(ruler.page_height.0 as f32 * ruler.scale))
                    .bg(gpui::white())
                    .border_1()
                    .border_color(gpui::rgb(0xd9dce5)),
            )
    }
}

impl ChromeTarget for TestDoc {
    fn chrome_state(&self, _: &App) -> ChromeState {
        self.state.clone()
    }

    fn supports(&self, command: &EditorCommand) -> bool {
        !self.unsupported.contains(command)
    }

    fn host_capabilities(&self) -> HostCapabilities {
        self.host
    }

    fn dispatch(
        &mut self,
        command: EditorCommand,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<CommandOutcome, EditRefusal> {
        let state = &mut self.state;
        match &command {
            EditorCommand::ToggleBold => {
                state.format.bold = if state.format.bold == TriState::On {
                    TriState::Off
                } else {
                    TriState::On
                };
            }
            EditorCommand::SetFontSize(half) => state.format.font_size_half_pt = Some(*half),
            EditorCommand::SetZoom(level) => state.view.zoom = *level,
            EditorCommand::SetTheme(mode) => state.view.theme = *mode,
            EditorCommand::SetMeasurementUnit(unit) => {
                state.view.unit = *unit;
                state.ruler.unit = *unit;
            }
            EditorCommand::ToggleRuler => state.view.show_ruler = !state.view.show_ruler,
            EditorCommand::ToggleCompactChrome => {
                state.view.compact_chrome = !state.view.compact_chrome;
            }
            EditorCommand::ToggleFormattingMarks => {
                state.view.show_formatting_marks = !state.view.show_formatting_marks;
            }
            EditorCommand::SetMargins {
                top_twips,
                bottom_twips,
                left_twips,
                right_twips,
            } => {
                let margins = &mut state.ruler.margins;
                set(&mut margins.top, *top_twips);
                set(&mut margins.bottom, *bottom_twips);
                set(&mut margins.left, *left_twips);
                set(&mut margins.right, *right_twips);
            }
            EditorCommand::SetIndents {
                left_twips,
                right_twips,
                first_line_twips,
            } => {
                if let Some(indents) = state.ruler.indents.as_mut() {
                    set(&mut indents.left, *left_twips);
                    set(&mut indents.right, *right_twips);
                    set(&mut indents.first_line, *first_line_twips);
                }
            }
            EditorCommand::AddTabStop(kind, position) => {
                state.ruler.tab_stops.push(TabStop::new(*position, *kind));
            }
            EditorCommand::OpenInsertTable => {
                state.view.active_dialog = Some(UiDialog::InsertTable);
            }
            EditorCommand::CloseDialog => state.view.active_dialog = None,
            EditorCommand::CloseFind => {
                if matches!(
                    state.view.active_dialog,
                    Some(UiDialog::Find | UiDialog::FindAndReplace)
                ) {
                    state.view.active_dialog = None;
                }
            }
            _ => {}
        }
        self.log.push(Command::Editor(command));
        cx.notify();
        Ok(CommandOutcome::NoOp)
    }

    fn clear_refusal(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.state.refusal = None;
        cx.notify();
    }

    fn host_action(&mut self, action: HostAction, _: &mut Window, cx: &mut Context<Self>) {
        if let HostAction::RenameDocument { title } = &action {
            self.state.title = title.clone().into();
        }
        self.log.push(Command::Host(action));
        cx.notify();
    }

    fn chrome_config(&self) -> &ChromeConfig {
        &self.config
    }

    fn run_custom(&mut self, id: SharedString, _: &mut Window, cx: &mut Context<Self>) {
        self.log.push(Command::Custom(id));
        cx.notify();
    }

    /// The page's title field takes the keyboard, so the editor lets go of its focus, as the
    /// hosted view does for a web page.
    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renames += 1;
        window.blur(cx);
        cx.notify();
    }

    fn auto_save_enabled(&self) -> Option<bool> {
        self.state.auto_save
    }

    fn set_auto_save(&mut self, enabled: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.auto_save_toggles.push(enabled);
        self.state.auto_save = Some(enabled);
        cx.notify();
    }

    fn request_close(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        self.close_requests += 1;
        cx.notify();
        self.allow_close
    }

    fn recent_documents(&self) -> Vec<RecentDocument> {
        self.recent.clone()
    }

    fn open_recent_document(&mut self, path: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.opened_recent.push(path.to_owned());
        cx.notify();
    }

    fn remove_recent_document(&mut self, path: &str, cx: &mut Context<Self>) {
        self.removed_recent.push(path.to_owned());
        self.recent.retain(|doc| doc.path.as_ref() != path);
        cx.notify();
    }

    fn clear_recent_documents(&mut self, cx: &mut Context<Self>) {
        self.cleared_recent += 1;
        self.recent.clear();
        cx.notify();
    }

    fn list_folder(&self, folder: Option<&str>) -> FolderListing {
        let key = folder
            .filter(|p| !p.is_empty())
            .or(self.default_folder.as_deref());
        key.and_then(|k| self.folders.get(k).cloned())
            .unwrap_or_default()
    }

    fn agent_popover_info(&self, _: &App) -> AgentPopoverInfo {
        self.agent_info.clone()
    }
}

/// Opens the chrome around a test document in a window of the given width.
fn open(
    cx: &mut TestAppContext,
    width: f32,
    host: HostCapabilities,
) -> (Entity<EditorShell>, Entity<TestDoc>, &mut VisualTestContext) {
    open_without(cx, width, host, Vec::new())
}

/// Opens the chrome around a test document that does not carry out some commands.
fn open_without(
    cx: &mut TestAppContext,
    width: f32,
    host: HostCapabilities,
    unsupported: Vec<EditorCommand>,
) -> (Entity<EditorShell>, Entity<TestDoc>, &mut VisualTestContext) {
    open_embedded(cx, width, host, unsupported, ChromeConfig::full())
}

/// Opens the chrome around a test document as a page that embeds the editor configures it.
fn open_embedded(
    cx: &mut TestAppContext,
    width: f32,
    host: HostCapabilities,
    unsupported: Vec<EditorCommand>,
    config: ChromeConfig,
) -> (Entity<EditorShell>, Entity<TestDoc>, &mut VisualTestContext) {
    // A test that names the face of the controls starts the kit itself, as the page does.
    if !cx.update(|cx| cx.has_global::<Theme>()) {
        cx.update(gpui_component::init);
    }
    let doc_slot: Rc<RefCell<Option<Entity<TestDoc>>>> = Rc::default();
    let slot = doc_slot.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(host, unsupported, cx);
            doc.config = config;
            doc
        });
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
    cx.simulate_resize(size(px(width), px(900.0)));
    cx.run_until_parked();
    (shell, doc, cx)
}

fn log(doc: &Entity<TestDoc>, cx: &mut VisualTestContext) -> Vec<Command> {
    doc.read_with(cx, |doc, _| doc.log.clone())
}

fn center(bounds: Bounds<Pixels>) -> gpui::Point<Pixels> {
    bounds.center()
}

/// The groups in the overflow at each of the four widths of the contract.
#[gpui::test]
fn toolbar_collapses_by_rank_at_the_four_widths(cx: &mut TestAppContext) {
    let (shell, _, cx) = open(cx, 1600.0, ALL_HOST);
    let mut states = Vec::new();
    for width in [1600.0, 1280.0, 1024.0, 768.0, 640.0] {
        cx.simulate_resize(size(px(width), px(900.0)));
        cx.run_until_parked();
        let collapsed = cx.update(|window, cx| shell.read(cx).collapsed_groups(window, cx));
        states.push((width, collapsed));
    }
    use ToolbarGroup as G;
    assert_eq!(
        states,
        vec![
            (1600.0, vec![]),
            (1280.0, vec![G::Clear, G::Indent]),
            (
                1024.0,
                vec![G::Clear, G::Indent, G::Lists, G::Paragraph, G::Link],
            ),
            (
                768.0,
                vec![
                    G::Clear,
                    G::Indent,
                    G::Lists,
                    G::Paragraph,
                    G::Link,
                    G::Color,
                    G::Output
                ]
            ),
            (
                640.0,
                vec![
                    G::Clear,
                    G::Indent,
                    G::Lists,
                    G::Paragraph,
                    G::Link,
                    G::Color,
                    G::Output,
                    G::Font
                ]
            ),
        ]
    );
}

/// At every width from 600 to 2560 pixels, the drawn groups lie inside the toolbar, one after
/// another, and none is cut or drawn over another.
#[gpui::test]
fn no_toolbar_control_is_cut_or_overlapped(cx: &mut TestAppContext) {
    let (shell, _, cx) = open(cx, 2560.0, ALL_HOST);
    let mut width = 600.0;
    while width <= 2560.0 {
        cx.simulate_resize(size(px(width), px(900.0)));
        cx.run_until_parked();
        let toolbar = cx.debug_bounds("toolbar").expect("the toolbar is drawn");
        let collapsed = cx.update(|window, cx| shell.read(cx).collapsed_groups(window, cx));
        let groups = cx.update(|_, cx| shell.read(cx).toolbar_groups(cx));
        let shown: Vec<ToolbarGroup> = groups
            .iter()
            .map(|(group, _)| *group)
            .filter(|group| !collapsed.contains(group))
            .collect();
        let mut order: Vec<&'static str> = shown
            .iter()
            .filter(|group| **group != ToolbarGroup::RightEnd)
            .map(|group| group.selector())
            .collect();
        if !collapsed.is_empty() {
            order.push("toolbar-overflow");
        }
        if shown.contains(&ToolbarGroup::RightEnd) {
            order.push(ToolbarGroup::RightEnd.selector());
        }
        let mut right_of_last = toolbar.left();
        for selector in order {
            let bounds = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is drawn at {width}"));
            assert!(
                bounds.left() >= right_of_last,
                "{selector} overlaps the item before it at {width}"
            );
            assert!(
                bounds.right() <= toolbar.right(),
                "{selector} is cut at {width}"
            );
            right_of_last = bounds.right();
        }
        width += 40.0;
    }
}

/// The overflow button opens the groups that do not fit; they stay after the view changes and
/// take clicks, and a command run from them closes the overflow, as in Word.
#[gpui::test]
fn the_overflow_shows_the_hidden_groups_and_runs_their_commands(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 768.0, ALL_HOST);
    assert!(
        cx.debug_bounds("toolbar-clear").is_none(),
        "Clear is in the overflow"
    );
    let button = cx
        .debug_bounds("toolbar-overflow")
        .expect("the overflow button");
    cx.simulate_click(button.center(), Modifiers::none());
    assert!(shell.read_with(cx, |shell, _| shell.overflow_open()));
    assert!(cx.debug_bounds("toolbar-overflow-panel").is_some());
    doc.update(cx, |doc, cx| {
        doc.state.format.bold = TriState::Off;
        cx.notify();
    });
    cx.run_until_parked();
    let clear = cx
        .debug_bounds("toolbar-clear")
        .expect("the overflow still draws its groups after the view changes");
    cx.simulate_click(clear.center(), Modifiers::none());
    assert_eq!(
        log(&doc, cx).last(),
        Some(&Command::Editor(EditorCommand::ClearFormatting))
    );
    assert!(!shell.read_with(cx, |shell, _| shell.overflow_open()));
    cx.run_until_parked();
    assert!(cx.debug_bounds("toolbar-overflow-panel").is_none());
}

/// The keys of the command table run their commands, and Word's keys that the browser keeps do
/// nothing.
#[gpui::test]
fn keys_run_their_commands(cx: &mut TestAppContext) {
    let (_, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let cases: Vec<(&str, Command)> = vec![
        ("secondary-b", Command::Editor(EditorCommand::ToggleBold)),
        (
            "secondary-shift-l",
            Command::Editor(EditorCommand::Align(Alignment::Start)),
        ),
        (
            "secondary-shift-e",
            Command::Editor(EditorCommand::Align(Alignment::Center)),
        ),
        (
            "secondary-shift-j",
            Command::Editor(EditorCommand::Align(Alignment::Both)),
        ),
        (
            "secondary-alt-2",
            Command::Editor(EditorCommand::ApplyStyle(BuiltInStyle::Heading(2))),
        ),
        (
            "secondary-alt-0",
            Command::Editor(EditorCommand::ApplyStyle(BuiltInStyle::Normal)),
        ),
        (
            "secondary-]",
            Command::Editor(EditorCommand::IncreaseIndent),
        ),
        (
            "secondary-[",
            Command::Editor(EditorCommand::DecreaseIndent),
        ),
        (
            "secondary-shift-7",
            Command::Editor(EditorCommand::ToggleNumberedList),
        ),
        (
            "secondary-shift-8",
            Command::Editor(EditorCommand::ToggleBulletedList),
        ),
        (
            "secondary-\\",
            Command::Editor(EditorCommand::ClearFormatting),
        ),
        (
            "secondary-.",
            Command::Editor(EditorCommand::ToggleSuperscript),
        ),
        (
            "secondary-,",
            Command::Editor(EditorCommand::ToggleSubscript),
        ),
        (
            "secondary-shift-.",
            Command::Editor(EditorCommand::GrowFontOnePoint),
        ),
        (
            "secondary->",
            Command::Editor(EditorCommand::GrowFontOnePoint),
        ),
        (
            "secondary-shift-,",
            Command::Editor(EditorCommand::ShrinkFontOnePoint),
        ),
        (
            "secondary-<",
            Command::Editor(EditorCommand::ShrinkFontOnePoint),
        ),
        ("secondary-shift-z", Command::Editor(EditorCommand::Redo)),
        (
            "alt-shift-5",
            Command::Editor(EditorCommand::ToggleStrikethrough),
        ),
        ("secondary-s", Command::Editor(EditorCommand::SaveNow)),
        ("secondary-p", Command::Host(HostAction::Print)),
    ];
    for (keys, command) in cases {
        cx.simulate_keystrokes(&key(keys));
        let last = log(&doc, cx).last().cloned();
        assert_eq!(last, Some(command), "{keys}");
    }
    let before = log(&doc, cx).len();
    for keys in ["secondary-r", "secondary-l", "secondary-j", "secondary-e"] {
        cx.simulate_keystrokes(&key(keys));
    }
    assert_eq!(
        log(&doc, cx).len(),
        before,
        "the browser's keys run nothing"
    );

    cx.simulate_keystrokes(&key("secondary-shift-f"));
    let compact = doc.read_with(cx, |doc, _| doc.state.view.compact_chrome);
    assert!(compact, "Ctrl+Shift+F hides the menus");
    assert!(cx.debug_bounds("menu-bar").is_none());
    let toolbar = cx.debug_bounds("toolbar").expect("the toolbar is drawn");
    assert_eq!(toolbar.top(), px(6.0), "6 pixels over the toolbar alone");
    cx.simulate_keystrokes(&key("secondary-shift-f"));
    assert!(cx.debug_bounds("menu-bar").is_some());
    let toolbar = cx.debug_bounds("toolbar").expect("the toolbar is drawn");
    assert_eq!(toolbar.top(), px(58.0), "right under the header");
}

/// A control whose command the view or the host does not support is not drawn, and its key is not
/// bound; a menu with no such command does not show.
#[gpui::test]
fn unsupported_commands_draw_nothing(cx: &mut TestAppContext) {
    let host = HostCapabilities {
        share: false,
        connect_agent: false,
        open_document_list: false,
        print: false,
        move_to_trash: false,
    };
    let dialogs = vec![
        EditorCommand::OpenFind,
        EditorCommand::OpenReplace,
        EditorCommand::OpenWordCount,
        EditorCommand::OpenMenuSearch,
        EditorCommand::OpenShortcuts,
    ];
    let (shell, doc, cx) = open_without(cx, 1600.0, host, dialogs);
    let menus = shell.read_with(cx, |shell, cx| shell.menus(cx));
    assert_eq!(
        menus,
        vec![
            TopMenu::File,
            TopMenu::Edit,
            TopMenu::View,
            TopMenu::Insert,
            TopMenu::Format,
            TopMenu::Help
        ],
        "Help keeps About without its search and its shortcuts"
    );
    for action in [
        HostAction::Share,
        HostAction::MoveToTrash,
        HostAction::ConnectAgent,
        HostAction::OpenDocumentList,
        HostAction::Print,
    ] {
        let offered = shell.read_with(cx, |shell, cx| {
            shell.available(&Command::Host(action.clone()), cx)
        });
        assert!(!offered, "{action:?} is not offered");
    }
    let find = shell.read_with(cx, |shell, cx| {
        shell.available(&Command::Editor(EditorCommand::OpenFind), cx)
    });
    assert!(
        !find,
        "a view without search has no Find item and no Ctrl+F"
    );
    cx.simulate_keystrokes(&key("secondary-p"));
    cx.simulate_keystrokes(&key("secondary-f"));
    assert!(log(&doc, cx).is_empty());
    let output = cx
        .debug_bounds("toolbar-output")
        .expect("the zoom box is drawn");
    assert_eq!(
        output.size.width,
        px(f_office_editor::chrome::toolbar::group_width(&[
            Control::PaintFormat,
            Control::Zoom,
        ])),
        "the output group keeps Paint format and the zoom box without Print"
    );
}

/// Alt+Shift and a letter opens a menu; Right and Left move between the menus; Escape closes
/// them and gives the focus back to the document.
#[gpui::test]
fn menus_open_by_key_and_move_with_the_arrows(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let open_menu =
        |cx: &mut VisualTestContext| shell.read_with(cx, |shell, _| shell.open_menu_title());
    cx.simulate_keystrokes("alt-shift-f");
    assert_eq!(open_menu(cx), Some(TopMenu::File));
    cx.simulate_keystrokes("right");
    assert_eq!(open_menu(cx), Some(TopMenu::Edit));
    cx.simulate_keystrokes("right");
    assert_eq!(open_menu(cx), Some(TopMenu::View));
    cx.simulate_keystrokes("left");
    assert_eq!(open_menu(cx), Some(TopMenu::Edit));
    cx.simulate_keystrokes("escape");
    assert_eq!(open_menu(cx), None);
    let focused = cx.update(|window, cx| doc.read(cx).focus.is_focused(window));
    assert!(focused, "the focus is back in the document");
    cx.simulate_keystrokes("alt-shift-o");
    assert_eq!(open_menu(cx), Some(TopMenu::Format));
    cx.simulate_keystrokes("escape");
}

/// A click on a menu title opens it, and the pointer over another title opens that one.
#[gpui::test]
fn menu_titles_open_on_click_and_follow_the_pointer(cx: &mut TestAppContext) {
    let (shell, _, cx) = open(cx, 1600.0, ALL_HOST);
    let file = cx.debug_bounds("menu-File").expect("File is drawn");
    let view = cx.debug_bounds("menu-View").expect("View is drawn");
    cx.simulate_click(center(file), Modifiers::none());
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.open_menu_title()),
        Some(TopMenu::File)
    );
    cx.simulate_mouse_move(center(view), None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.open_menu_title()),
        Some(TopMenu::View)
    );
}

/// A menu item leaves the focus where it put it: File > Rename in the header's title field,
/// where typing and Enter rename the document. Bold, an item of a submenu, gives it back to the
/// document, and so does Escape.
#[gpui::test]
fn a_menu_item_leaves_the_focus_where_it_put_it(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let open_menu =
        |cx: &mut VisualTestContext| shell.read_with(cx, |shell, _| shell.open_menu_title());
    let in_document =
        |cx: &mut VisualTestContext| cx.update(|window, cx| doc.read(cx).focus.is_focused(window));

    // Rename is File's fourth item, after New, Open…, and Save.
    cx.simulate_keystrokes("alt-shift-f down down down down enter");
    assert_eq!(open_menu(cx), None);
    cx.simulate_input("Budget");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        log(&doc, cx),
        vec![Command::Host(HostAction::RenameDocument {
            title: "Budget".into()
        })],
        "the title field kept the focus after the menu closed"
    );

    // Bold is the first item of Format > Text.
    cx.simulate_keystrokes("alt-shift-o down right enter");
    assert_eq!(open_menu(cx), None);
    assert_eq!(
        log(&doc, cx).last(),
        Some(&Command::Editor(EditorCommand::ToggleBold))
    );
    assert!(in_document(cx), "Bold gives the focus back to the document");

    cx.simulate_keystrokes("alt-shift-f escape");
    assert_eq!(open_menu(cx), None);
    assert!(
        in_document(cx),
        "Escape gives the focus back to the document"
    );
}

/// Without the header, File > Rename hands the keyboard to the page's own title field: the
/// editor holds no focus after the menu closed, until the page gives it back.
#[gpui::test]
fn file_rename_without_the_header_leaves_the_keyboard_with_the_page(cx: &mut TestAppContext) {
    let mut config = ChromeConfig::full();
    config.header = false;
    let (shell, doc, cx) = open_embedded(cx, 1280.0, ALL_HOST, Vec::new(), config);
    // Rename is File's fourth item, after New, Open…, and Save.
    cx.simulate_keystrokes("alt-shift-f down down down down enter");
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.open_menu_title()),
        None
    );
    assert_eq!(
        doc.read_with(cx, |doc, _| doc.renames),
        1,
        "the page starts the rename"
    );
    assert!(log(&doc, cx).is_empty(), "no command and no host action");
    let focused = cx.update(|window, cx| window.focused(cx).is_some());
    assert!(
        !focused,
        "the menu's close takes no focus back from the page"
    );
    shell.update_in(cx, |shell, window, cx| shell.focus_document(window, cx));
    let back = cx.update(|window, cx| doc.read(cx).focus.is_focused(window));
    assert!(back, "the page gives the focus back to the document");
}

/// How a surface that the chrome draws over the document closes.
#[derive(Clone, Copy, Debug)]
enum Closing {
    /// A press outside the surface that the selector names closes it, and so does Escape; a
    /// press in it keeps it open.
    OutsideOrEscape(&'static str),
    /// Escape closes it, and it stays open while the person works in the document.
    EscapeOnly(&'static str),
    /// It hands the keyboard to the title field and closes at once.
    AtOnce,
}

/// How each dialog of the view closes, and the dialog after it in the enum's order, which the
/// test of the dialogs opens next. No arm catches the rest: a new dialog does not build until
/// its arm says how it closes, and the arm before it names it as the next.
fn closing(dialog: UiDialog) -> (Closing, Option<UiDialog>) {
    const DIALOG: Closing = Closing::OutsideOrEscape("dialog");
    const FIND_BAR: Closing = Closing::EscapeOnly("find-bar");
    match dialog {
        UiDialog::FocusTitle => (Closing::AtOnce, Some(UiDialog::PageSetup)),
        UiDialog::PageSetup => (DIALOG, Some(UiDialog::Find)),
        UiDialog::Find => (FIND_BAR, Some(UiDialog::FindAndReplace)),
        UiDialog::FindAndReplace => (FIND_BAR, Some(UiDialog::LinkPopover)),
        UiDialog::LinkPopover => (
            Closing::OutsideOrEscape("link-popover"),
            Some(UiDialog::InsertTable),
        ),
        UiDialog::InsertTable => (
            Closing::OutsideOrEscape("insert-table-flyout"),
            Some(UiDialog::TableProperties),
        ),
        UiDialog::TableProperties => (DIALOG, Some(UiDialog::Indentation)),
        UiDialog::Indentation => (DIALOG, Some(UiDialog::CustomSpacing)),
        UiDialog::CustomSpacing => (DIALOG, Some(UiDialog::WordCount)),
        UiDialog::WordCount => (DIALOG, Some(UiDialog::MenuSearch)),
        UiDialog::MenuSearch => (DIALOG, Some(UiDialog::KeyboardShortcuts)),
        UiDialog::KeyboardShortcuts => (DIALOG, Some(UiDialog::CommentDraft)),
        UiDialog::CommentDraft => (Closing::OutsideOrEscape("review-draft"), None),
    }
}

/// The view opens a dialog, as a command or a key of the document does.
fn show(doc: &Entity<TestDoc>, dialog: UiDialog, cx: &mut VisualTestContext) {
    doc.update(cx, |doc, cx| {
        doc.state.view.active_dialog = Some(dialog);
        cx.notify();
    });
    cx.run_until_parked();
}

fn shown(doc: &Entity<TestDoc>, cx: &mut VisualTestContext) -> Option<UiDialog> {
    doc.read_with(cx, |doc, _| doc.state.view.active_dialog)
}

fn in_document(doc: &Entity<TestDoc>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| doc.read(cx).focus.is_focused(window))
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("the chrome draws {selector}"))
}

/// A left press and its release at a point.
fn press(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

/// A point in the document, away from the toolbar, the rulers and the pills.
fn in_the_document(cx: &mut VisualTestContext) -> gpui::Point<Pixels> {
    point(
        bounds(cx, "ruler-horizontal").center().x,
        bounds(cx, "ruler-vertical").center().y,
    )
}

/// A point outside a surface: the point in the document, or left of the surface when the
/// surface covers that point.
fn outside(surface: Bounds<Pixels>, document: gpui::Point<Pixels>) -> gpui::Point<Pixels> {
    if surface.contains(&document) {
        point(surface.left() - px(24.0), surface.center().y)
    } else {
        document
    }
}

/// A point in the top padding of an open menu, where a press picks no item.
fn menu_padding(menu: Bounds<Pixels>) -> gpui::Point<Pixels> {
    point(menu.center().x, menu.top() + px(2.0))
}

/// The surface is gone and the document has the keyboard again.
fn assert_closed(
    doc: &Entity<TestDoc>,
    selector: &'static str,
    how: &str,
    cx: &mut VisualTestContext,
) {
    assert_eq!(shown(doc, cx), None, "{how} closes {selector}");
    assert!(
        cx.debug_bounds(selector).is_none(),
        "{how}: the chrome no longer draws {selector}"
    );
    assert!(
        in_document(doc, cx),
        "{how}: the document has the keyboard again after {selector}"
    );
}

/// A press outside a surface of the chrome closes it, and so does Escape, and a press in it
/// keeps it open: every dialog of the view, which one exhaustive match walks, the menus, the
/// ruler's tab menu, the toolbar's popovers and its lists. The find bar stays open while the
/// person works in the document, and Rename closes at once.
#[gpui::test]
fn a_press_outside_or_escape_closes_each_surface(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let document = in_the_document(cx);

    let mut walked = Vec::new();
    let mut next = Some(UiDialog::FocusTitle);
    while let Some(dialog) = next {
        assert!(!walked.contains(&dialog), "the walk repeats {dialog:?}");
        walked.push(dialog);
        let (closes, after) = closing(dialog);
        next = after;
        match closes {
            Closing::AtOnce => {
                show(&doc, dialog, cx);
                assert_eq!(shown(&doc, cx), None, "{dialog:?} closes at once");
                cx.simulate_keystrokes("escape");
                assert!(in_document(&doc, cx), "{dialog:?}: Escape leaves the title");
            }
            Closing::EscapeOnly(selector) => {
                show(&doc, dialog, cx);
                let bar = bounds(cx, selector);
                let field = bounds(cx, "find-field");
                press(cx, field.center());
                press(cx, outside(bar, document));
                assert_eq!(
                    shown(&doc, cx),
                    Some(dialog),
                    "{dialog:?} stays open while the person works in the document"
                );
                press(cx, field.center());
                cx.simulate_keystrokes("escape");
                assert_closed(&doc, selector, &format!("Escape in {dialog:?}"), cx);
            }
            Closing::OutsideOrEscape(selector) => {
                show(&doc, dialog, cx);
                if dialog == UiDialog::InsertTable {
                    assert!(
                        cx.debug_bounds("dialog-backdrop").is_none(),
                        "InsertTable opens as a non-modal flyout without a modal backdrop"
                    );
                }
                let surface = bounds(cx, selector);
                let inside = if dialog == UiDialog::LinkPopover {
                    ["link-text", "link-url", "link-apply"].map(|part| bounds(cx, part).center())
                } else if dialog == UiDialog::InsertTable {
                    [
                        surface.origin + point(px(4.0), px(4.0)),
                        point(surface.right() - px(4.0), surface.top() + px(4.0)),
                        bounds(cx, "insert-table-size").center(),
                    ]
                } else {
                    [
                        surface.origin + point(px(8.0), px(8.0)),
                        point(surface.right() - px(8.0), surface.top() + px(8.0)),
                        point(surface.left() + px(8.0), surface.bottom() - px(8.0)),
                    ]
                };
                for at in inside {
                    press(cx, at);
                    assert_eq!(
                        shown(&doc, cx),
                        Some(dialog),
                        "a press at {at:?} in {dialog:?} keeps it open"
                    );
                }
                press(cx, outside(surface, document));
                assert_closed(&doc, selector, &format!("A press outside {dialog:?}"), cx);
                show(&doc, dialog, cx);
                cx.simulate_keystrokes("escape");
                assert_closed(&doc, selector, &format!("Escape in {dialog:?}"), cx);
            }
        }
    }

    // A press outside the open menu of a dialog's list closes that menu alone, and so does
    // Escape; the next press or Escape closes the dialog.
    for close in ["press", "escape"] {
        show(&doc, UiDialog::PageSetup, cx);
        let surface = bounds(cx, "dialog");
        for expected in [Some(UiDialog::PageSetup), None] {
            if expected.is_some() {
                let paper = bounds(cx, "page-paper").center();
                press(cx, paper);
            }
            if close == "press" {
                press(cx, outside(surface, document));
            } else {
                cx.simulate_keystrokes("escape");
            }
            assert_eq!(shown(&doc, cx), expected, "{close} after the paper list");
        }
    }

    // The menus of the menu bar.
    let menu = |cx: &mut VisualTestContext| shell.read_with(cx, |shell, _| shell.open_menu_title());
    let file = bounds(cx, "menu-File").center();
    press(cx, file);
    assert_eq!(menu(cx), Some(TopMenu::File));
    let padding = menu_padding(bounds(cx, "menu-popup"));
    press(cx, padding);
    assert_eq!(
        menu(cx),
        Some(TopMenu::File),
        "a press in the menu keeps it"
    );
    press(cx, document);
    assert_eq!(menu(cx), None, "a press outside the menu closes it");
    press(cx, file);
    cx.simulate_keystrokes("escape");
    assert_eq!(menu(cx), None, "Escape closes the menu");

    // The ruler's tab menu.
    let tab_menu =
        |cx: &mut VisualTestContext| shell.read_with(cx, |shell, _| shell.tab_menu_open());
    let ruler = bounds(cx, "ruler-horizontal");
    let geometry = doc.read_with(cx, |doc, _| doc.state.ruler.clone());
    let at = point(
        ruler.left() + px(geometry.x_of(Twips(1440 + 5 * 1440))),
        ruler.top() + px(12.0),
    );
    press(cx, at);
    assert!(tab_menu(cx));
    let padding = menu_padding(bounds(cx, "tab-menu"));
    press(cx, padding);
    assert!(tab_menu(cx), "a press in the tab menu keeps it");
    press(cx, document);
    assert!(!tab_menu(cx), "a press outside the tab menu closes it");
    press(cx, at);
    cx.simulate_keystrokes("escape");
    assert!(!tab_menu(cx), "Escape closes the tab menu");

    // The alignments' popover of the toolbar. Its padding is in the popover.
    let popover =
        |cx: &mut VisualTestContext| shell.read_with(cx, |shell, _| shell.toolbar_popover_open());
    let paragraph = bounds(cx, "toolbar-paragraph");
    let align = point(paragraph.left() + px(14.0), paragraph.center().y);
    press(cx, align);
    assert!(popover(cx));
    let options = bounds(cx, "align-options");
    press(cx, point(options.left() - px(6.0), options.center().y));
    assert!(popover(cx), "a press in the popover keeps it");
    press(cx, document);
    assert!(!popover(cx), "a press outside the popover closes it");
    press(cx, align);
    cx.simulate_keystrokes("escape");
    assert!(!popover(cx), "Escape closes the popover");

    // A list of the toolbar, here the styles; the zoom box, the header and the pills open
    // theirs the same way. A press in a list picks one of its items.
    let styles = bounds(cx, "toolbar-style").center();
    press(cx, styles);
    assert!(
        cx.debug_bounds("style-preview").is_some(),
        "the list is open"
    );
    press(cx, document);
    assert!(
        cx.debug_bounds("style-preview").is_none(),
        "a press outside the list closes it"
    );
    press(cx, styles);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("style-preview").is_none(),
        "Escape closes the list"
    );

    // The toolbar's overflow, at a width that hides groups.
    cx.simulate_resize(size(px(768.0), px(900.0)));
    cx.run_until_parked();
    let document = in_the_document(cx);
    let overflow =
        |cx: &mut VisualTestContext| shell.read_with(cx, |shell, _| shell.overflow_open());
    let more = bounds(cx, "toolbar-overflow").center();
    press(cx, more);
    assert!(overflow(cx));
    let panel = bounds(cx, "toolbar-overflow-panel");
    press(cx, point(panel.left() - px(6.0), panel.center().y));
    assert!(overflow(cx), "a press in the overflow keeps it");
    press(cx, document);
    assert!(!overflow(cx), "a press outside the overflow closes it");
    press(cx, more);
    cx.simulate_keystrokes("escape");
    assert!(!overflow(cx), "Escape closes the overflow");
}

/// The bold button sends Bold, and the buttons follow the selection's format.
#[gpui::test]
fn toolbar_buttons_send_their_commands(cx: &mut TestAppContext) {
    let (_, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let emphasis = cx.debug_bounds("toolbar-emphasis").expect("drawn");
    let bold = point(emphasis.left() + px(14.0), emphasis.center().y);
    cx.simulate_click(bold, Modifiers::none());
    assert_eq!(
        log(&doc, cx).last(),
        Some(&Command::Editor(EditorCommand::ToggleBold))
    );
    let on = doc.read_with(cx, |doc, _| doc.state.format.bold);
    assert_eq!(on, TriState::Off, "the document applied the toggle");
    assert!(!pressed(TriState::Mixed), "a mixed toggle shows as off");
}

/// The toolbar's table group shows while the selection is in a table, as Google Docs' border
/// controls do. Its Borders button runs the item of Word's Borders list that ran last, from the
/// toolbar or a menu, and at first Bottom border, as Word's does; its pen color opens Word's
/// palette, whose colors set the pen's color.
#[gpui::test]
fn the_table_group_shows_in_a_table_and_runs_the_last_border_item(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let table = ToolbarGroup::Table.selector();
    assert!(
        cx.debug_bounds(table).is_none(),
        "no table group outside a table"
    );
    doc.update(cx, |doc, cx| {
        doc.state.in_table = true;
        cx.notify();
    });
    cx.run_until_parked();
    let group = cx.debug_bounds(table).expect("the table group in a table");
    let borders = point(group.left() + px(14.0), group.center().y);
    cx.simulate_click(borders, Modifiers::none());
    let all = Command::Editor(EditorCommand::ApplyBorderPen(CellBorderSides::All));
    assert_eq!(log(&doc, cx).last(), Some(&all));
    let outside = Command::Editor(EditorCommand::ApplyBorderPen(CellBorderSides::Outside));
    let from_menu = outside.clone();
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.run(from_menu, window, cx)));
    cx.simulate_click(borders, Modifiers::none());
    let runs = log(&doc, cx);
    assert_eq!(
        runs[runs.len() - 2..],
        [outside.clone(), outside],
        "the button runs the menu's last item"
    );
    let pen = point(group.right() - px(22.0), group.center().y);
    cx.simulate_click(pen, Modifiers::none());
    let red = cx
        .debug_bounds("swatch-Dark Red")
        .expect("the pen color's palette opens");
    cx.simulate_click(red.center(), Modifiers::none());
    assert_eq!(
        log(&doc, cx).last(),
        Some(&Command::Editor(EditorCommand::SetBorderPenColor(Some([
            0xC0, 0x00, 0x00
        ]))))
    );
    assert!(
        !shell.read_with(cx, |shell, _| shell.toolbar_popover_open()),
        "a color closes the palette"
    );
}

/// A drag of the left margin's border moves the margin by whole eighths of an inch, as one
/// command when the drag ends; the guide shows during the drag.
#[gpui::test]
fn ruler_drag_moves_the_margin_and_snaps(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let ruler = cx
        .debug_bounds("ruler-horizontal")
        .expect("the ruler shows by default");
    let geometry = doc.read_with(cx, |doc, _| doc.state.ruler.clone());
    let start = point(
        ruler.left() + px(geometry.x_of(Twips(1440))),
        ruler.top() + px(12.0),
    );
    let end = point(start.x + px(31.0), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let dragging = shell.read_with(cx, |shell, cx| shell.ruler_drag(cx));
    assert_eq!(dragging.map(|(handle, _)| handle), Some(Handle::LeftMargin));
    assert!(
        log(&doc, cx).is_empty(),
        "nothing changes before the drag ends"
    );
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let to = geometry.x_twips(f32::from(end.x - ruler.left()));
    let expected = drag_command(&geometry, Handle::LeftMargin, to, false).expect("a move");
    assert_eq!(log(&doc, cx), vec![Command::Editor(expected.clone())]);
    let EditorCommand::SetMargins {
        left_twips: Some(left),
        top_twips: None,
        bottom_twips: None,
        right_twips: None,
    } = expected
    else {
        panic!("a command of the left margin alone");
    };
    let step = RulerMarks::of(MeasurementUnit::Inches).step();
    assert_eq!(left % step.0, 0, "snapped to 1/8 inch");
}

/// A drag of the hanging triangle moves the left indent and keeps the first line in place.
#[gpui::test]
fn ruler_drag_of_the_hanging_triangle(cx: &mut TestAppContext) {
    let (_, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let ruler = cx.debug_bounds("ruler-horizontal").expect("drawn");
    let geometry = doc.read_with(cx, |doc, _| doc.state.ruler.clone());
    let start = point(
        ruler.left() + px(geometry.x_of(Twips(1440 + 720))),
        ruler.top() + px(14.0),
    );
    let end = point(start.x + px(24.0), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let indents = doc.read_with(cx, |doc, _| doc.state.ruler.indents);
    let indents = indents.expect("indents");
    assert_eq!(
        indents.left.0 + indents.first_line.0,
        720,
        "the first line stays"
    );
    assert!(indents.left.0 > 720, "the left indent moved right");
}

/// In centimeters, a drag of a margin on the ruler snaps to a quarter centimeter from the page's
/// edge, and a click adds a tab stop at a quarter centimeter from the left margin.
#[gpui::test]
fn the_ruler_snaps_to_quarter_centimeters_in_centimeters(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 1600.0, ALL_HOST);
    shell.update_in(cx, |shell, window, cx| {
        let unit = EditorCommand::SetMeasurementUnit(MeasurementUnit::Centimeters);
        shell.run(Command::Editor(unit), window, cx);
    });
    cx.run_until_parked();
    let marks = RulerMarks::of(MeasurementUnit::Centimeters);
    let ruler = bounds(cx, "ruler-horizontal");
    let geometry = doc.read_with(cx, |doc, _| doc.state.ruler.clone());
    assert_eq!(geometry.unit, MeasurementUnit::Centimeters);

    let start = point(
        ruler.left() + px(geometry.x_of(Twips(1440))),
        ruler.top() + px(12.0),
    );
    let end = point(start.x + px(31.0), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let Some(Command::Editor(EditorCommand::SetMargins {
        left_twips: Some(left),
        ..
    })) = log(&doc, cx).last().cloned()
    else {
        panic!("a move of the left margin");
    };
    assert_eq!(marks.snap(Twips(left)), Twips(left), "{left} is a mark");
    assert_eq!(left, 1843, "3.25 cm, the mark nearest 1905 twips");

    // 3 cm from the left margin, away from the document's tab stop at 2 inches.
    let three = marks.mark(12);
    let at = point(
        ruler.left() + px(geometry.x_of(Twips(left + three.0))),
        ruler.top() + px(12.0),
    );
    cx.simulate_click(at, Modifiers::none());
    cx.simulate_keystrokes("down enter");
    let stops = doc.read_with(cx, |doc, _| doc.state.ruler.tab_stops.clone());
    assert!(
        stops.iter().any(|stop| stop.position_twips == three.0),
        "a tab stop at 3 cm: {stops:?}"
    );
}

/// A click on the ruler opens the menu that adds a tab stop there.
#[gpui::test]
fn ruler_click_adds_a_tab_stop(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 1600.0, ALL_HOST);
    let ruler = cx.debug_bounds("ruler-horizontal").expect("drawn");
    let geometry = doc.read_with(cx, |doc, _| doc.state.ruler.clone());
    let at = point(
        ruler.left() + px(geometry.x_of(Twips(1440 + 5 * 1440))),
        ruler.top() + px(12.0),
    );
    cx.simulate_click(at, Modifiers::none());
    assert!(shell.read_with(cx, |shell, _| shell.tab_menu_open()));
    cx.simulate_keystrokes("down enter");
    let stops = doc.read_with(cx, |doc, _| doc.state.ruler.tab_stops.clone());
    assert!(
        stops.iter().any(|stop| stop.position_twips == 5 * 1440),
        "a tab stop at 5 inches: {stops:?}"
    );
}

/// View > Show ruler hides both rulers; they show by default.
#[gpui::test]
fn the_ruler_shows_by_default_and_hides(cx: &mut TestAppContext) {
    let (shell, _, cx) = open(cx, 1600.0, ALL_HOST);
    assert!(cx.debug_bounds("ruler-horizontal").is_some());
    assert!(cx.debug_bounds("ruler-vertical").is_some());
    shell.update_in(cx, |shell, window, cx| {
        shell.run(Command::Editor(EditorCommand::ToggleRuler), window, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ruler-horizontal").is_none());
    assert!(cx.debug_bounds("ruler-vertical").is_none());
}

/// Enter in the title field renames the document; Escape puts the last title back.
#[gpui::test]
fn the_title_renames_on_enter_and_cancels_on_escape(cx: &mut TestAppContext) {
    let (shell, doc, cx) = open(cx, 1600.0, ALL_HOST);
    shell.update_in(cx, |shell, window, cx| {
        shell.run(Command::Editor(EditorCommand::FocusTitle), window, cx);
    });
    cx.simulate_input("Budget");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        log(&doc, cx),
        vec![Command::Host(HostAction::RenameDocument {
            title: "Budget".into()
        })]
    );
    shell.update_in(cx, |shell, window, cx| {
        shell.run(Command::Editor(EditorCommand::FocusTitle), window, cx);
    });
    cx.simulate_input("Draft");
    cx.simulate_keystrokes("escape");
    assert_eq!(log(&doc, cx).len(), 1, "Escape renames nothing");
    let focused = cx.update(|window, cx| doc.read(cx).focus.is_focused(window));
    assert!(focused);
}

/// The theme follows the choice: Dark draws dark, Light draws light.
#[gpui::test]
fn the_theme_follows_the_choice(cx: &mut TestAppContext) {
    let (shell, _, cx) = open(cx, 1600.0, ALL_HOST);
    for (mode, dark) in [(ThemeMode::Dark, true), (ThemeMode::Light, false)] {
        shell.update_in(cx, |shell, window, cx| {
            shell.run(Command::Editor(EditorCommand::SetTheme(mode)), window, cx);
        });
        let theme = cx.update(|_, cx| ChromeTheme::global(cx));
        assert_eq!(theme.mode, mode);
        assert_eq!(theme.dark, dark);
    }
}

/// The menus show the state of their toggles and choices with a check mark: the text toggles,
/// the alignment, the paragraph style and the lists, as the toolbar's buttons show it, and the
/// toggles and choices of View. An item that is neither shows none.
#[test]
fn menu_items_check_the_toggles_that_are_on() {
    let mut state = sample_state();
    state.format.underline = TriState::Mixed;
    state.format.list_kind = Some(ListKind::Bulleted);
    state.format.style = Some(BuiltInStyle::Heading(2));
    state.format.alignment = Some(Alignment::Center);
    let check = |command: EditorCommand| checked(&Command::Editor(command), &state);
    use EditorCommand as E;
    assert_eq!(check(E::ToggleBold), Some(true));
    assert_eq!(
        check(E::ToggleItalic),
        Some(false),
        "a mixed toggle shows no check"
    );
    assert_eq!(check(E::ToggleUnderline), Some(false));
    assert_eq!(check(E::ToggleStrikethrough), Some(false));
    assert_eq!(check(E::Align(Alignment::Center)), Some(true));
    assert_eq!(check(E::Align(Alignment::Start)), Some(false));
    assert_eq!(check(E::ApplyStyle(BuiltInStyle::Heading(2))), Some(true));
    assert_eq!(check(E::ApplyStyle(BuiltInStyle::Normal)), Some(false));
    assert_eq!(check(E::ToggleBulletedList), Some(true));
    assert_eq!(check(E::ToggleNumberedList), Some(false));
    assert_eq!(check(E::ToggleRuler), Some(state.view.show_ruler));
    assert_eq!(check(E::SetZoom(ZoomLevel::Percent(100))), Some(true));
    assert_eq!(
        check(E::SetMeasurementUnit(MeasurementUnit::Inches)),
        Some(true)
    );
    assert_eq!(
        check(E::SetMeasurementUnit(MeasurementUnit::Centimeters)),
        Some(false)
    );
    state.view.unit = MeasurementUnit::Millimeters;
    let check = |command: EditorCommand| checked(&Command::Editor(command), &state);
    assert_eq!(
        check(E::SetMeasurementUnit(MeasurementUnit::Millimeters)),
        Some(true)
    );
    assert_eq!(
        check(E::SetMeasurementUnit(MeasurementUnit::Inches)),
        Some(false)
    );
    assert_eq!(
        check(E::SetBorderPenStyle(Some(BorderStyle::Lines(
            LineStyle::Single
        )))),
        Some(true),
        "the pen starts as Word's: a single line, half a point wide, automatic"
    );
    assert_eq!(check(E::SetBorderPenStyle(None)), Some(false));
    assert_eq!(check(E::SetBorderPenWidth(4)), Some(true));
    assert_eq!(check(E::SetBorderPenWidth(8)), Some(false));
    assert_eq!(check(E::SetBorderPenColor(None)), Some(true));
    assert_eq!(check(E::Undo), None, "Undo is no toggle");
    assert_eq!(checked(&Command::Host(HostAction::Print), &state), None);
}

/// The header is f-office.org's: the mark in its 40-pixel box across both rows, the title in the
/// top row and the menu bar under it, their texts in one column, and at the right the sync
/// indicator, Files, Share, the theme button and the agents' button, always last. The header
/// ends 2 pixels under the menu bar's row, where the toolbar's pill starts, and the ruler starts
/// 6 pixels under the pill.
#[gpui::test]
fn the_header_is_the_site_s_two_rows_and_cloud_bar(cx: &mut TestAppContext) {
    let (_, _, cx) = open(cx, 1600.0, ALL_HOST);
    let mut bounds = |selector: &'static str| {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    };
    let header = bounds("header");
    assert_eq!((header.top(), header.size.height), (px(0.0), px(58.0)));
    let mark = bounds("mark");
    assert_eq!(
        (mark.left(), mark.top(), mark.size.width),
        (px(16.0), px(9.0), px(40.0))
    );
    let title = bounds("title");
    assert_eq!((title.left(), title.top()), (px(62.0), px(6.0)));
    let menu_bar = bounds("menu-bar");
    assert_eq!((menu_bar.left(), menu_bar.top()), (px(62.0), px(32.0)));
    assert_eq!(header.bottom() - menu_bar.bottom(), px(2.0));
    let toolbar = bounds("toolbar");
    assert_eq!(toolbar.top(), header.bottom(), "the pill under the header");
    let ruler = bounds("ruler-horizontal");
    assert_eq!(
        ruler.top() - toolbar.bottom(),
        px(6.0),
        "the space under the pill"
    );
    let mut right_of_last = menu_bar.right();
    for selector in [
        "sync",
        "header-files",
        "header-share",
        "header-theme",
        "header-agents",
    ] {
        let control = bounds(selector);
        assert!(
            control.left() > right_of_last,
            "{selector} is right of the control before it"
        );
        right_of_last = control.right();
    }
    assert_eq!(
        right_of_last,
        header.right() - px(16.0),
        "the agents' button is last"
    );
}

/// A file of this computer shows Local, with a dot while it has unsaved changes.
#[gpui::test]
fn a_local_file_shows_local_and_its_unsaved_dot(cx: &mut TestAppContext) {
    let (_, doc, cx) = open(cx, 1600.0, ALL_HOST);
    for modified in [true, false] {
        doc.update(cx, |doc, cx| {
            doc.state.sync = SyncStatus::Local {
                path: Some("plan.docx".to_owned()),
                modified,
            };
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("sync").is_some());
        assert_eq!(
            cx.debug_bounds("sync-unsaved").is_some(),
            modified,
            "the dot shows unsaved changes"
        );
    }
}

/// A page with a header of its own turns the chrome's header off: the chrome keeps the header's
/// area and draws the menu bar alone in it, where the header draws it, under the page's title
/// and to the right of the page's mark, and File > Rename asks the host to start the rename in
/// the page's own title field. With the menu bar, the toolbar and the ruler off too, the chrome
/// draws the document alone and Alt+Shift opens no menu.
#[gpui::test]
fn an_embedded_chrome_draws_the_rows_that_the_page_asks_for(cx: &mut TestAppContext) {
    let mut config = ChromeConfig::full();
    config.header = false;
    let (shell, doc, cx) = open_embedded(cx, 1280.0, ALL_HOST, Vec::new(), config);
    assert!(cx.debug_bounds("header").is_none(), "no header");
    let area = cx.debug_bounds("header-area").expect("the header's area");
    assert_eq!((area.top(), area.size.height), (px(0.0), px(58.0)));
    let menu_bar = cx.debug_bounds("menu-bar").expect("the menu bar is drawn");
    assert_eq!(
        (menu_bar.left(), menu_bar.top()),
        (px(62.0), px(32.0)),
        "the menu bar is under the page's title and right of its mark"
    );
    assert!(cx.debug_bounds("mark").is_none());
    assert!(cx.debug_bounds("title").is_none());
    let rename = Command::Editor(EditorCommand::FocusTitle);
    let offered = shell.read_with(cx, |shell, cx| shell.available(&rename, cx));
    assert!(offered, "File > Rename goes to the page's title field");
    let before = log(&doc, cx).len();
    shell.update_in(cx, |shell, window, cx| shell.run(rename, window, cx));
    cx.run_until_parked();
    assert_eq!(
        doc.read_with(cx, |doc, _| doc.renames),
        1,
        "the host renames"
    );
    assert_eq!(log(&doc, cx).len(), before, "no command and no host action");
    assert!(cx.debug_bounds("toolbar").is_some());
    assert!(cx.debug_bounds("ruler-horizontal").is_some());
}

/// The chrome without its rows: no menu bar, no toolbar and no ruler, and no key opens a menu.
#[gpui::test]
fn a_headless_chrome_draws_the_document_alone(cx: &mut TestAppContext) {
    let mut config = ChromeConfig::full();
    config.header = false;
    config.menu_bar = false;
    config.toolbar = false;
    config.ruler = false;
    let (shell, doc, cx) = open_embedded(cx, 1280.0, ALL_HOST, Vec::new(), config);
    for selector in [
        "header",
        "menu-bar",
        "toolbar",
        "ruler-horizontal",
        "ruler-vertical",
    ] {
        assert!(
            cx.debug_bounds(selector).is_none(),
            "{selector} is not drawn"
        );
    }
    cx.simulate_keystrokes("alt-shift-f");
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.open_menu_title()),
        None
    );
    let offered = |command: EditorCommand, cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| {
            shell.available(&Command::Editor(command), cx)
        })
    };
    assert!(!offered(EditorCommand::ToggleRuler, cx), "no ruler to show");
    assert!(
        !offered(EditorCommand::ToggleCompactChrome, cx),
        "no menus to hide"
    );
    cx.simulate_keystrokes(&key("secondary-b"));
    assert_eq!(
        log(&doc, cx).last(),
        Some(&Command::Editor(EditorCommand::ToggleBold)),
        "the keys of the commands stay"
    );
}

/// A hidden command has no menu item, no key and no toolbar control; a hidden family hides
/// every value, and a hidden value leaves the family's control with the other values.
#[gpui::test]
fn hidden_commands_leave_their_items_keys_and_controls(cx: &mut TestAppContext) {
    let mut config = ChromeConfig::full();
    for id in ["bold", "print", "paintFormat", "zoom", "align:justified"] {
        config.hide(id).expect("the id names a command or a family");
    }
    assert!(config.hide("drive").is_err(), "no command has the id");
    let (shell, doc, cx) = open_embedded(cx, 1600.0, ALL_HOST, Vec::new(), config);
    let offered = |command: Command, cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| shell.available(&command, cx))
    };
    use EditorCommand as E;
    assert!(!offered(Command::Editor(E::ToggleBold), cx));
    assert!(offered(Command::Editor(E::ToggleItalic), cx));
    assert!(!offered(Command::Host(HostAction::Print), cx));
    assert!(!offered(
        Command::Editor(E::SetZoom(ZoomLevel::Percent(150))),
        cx
    ));
    assert!(!offered(Command::Editor(E::Align(Alignment::Both)), cx));
    assert!(offered(Command::Editor(E::Align(Alignment::Center)), cx));
    cx.simulate_keystrokes(&key("secondary-b"));
    cx.simulate_keystrokes(&key("secondary-p"));
    assert!(
        log(&doc, cx).is_empty(),
        "the hidden commands' keys run nothing"
    );
    assert!(
        cx.debug_bounds("toolbar-output").is_none(),
        "without Print and the zoom the output group is empty"
    );
    let paragraph = cx.debug_bounds("toolbar-paragraph");
    assert!(
        paragraph.is_some(),
        "the align control keeps three alignments"
    );
}

/// In a browser the page's own menu item gets no key that the browser keeps, such as Ctrl+R,
/// while the desktop app binds it.
#[gpui::test]
fn a_browser_binds_no_key_of_its_own_for_a_page_item(cx: &mut TestAppContext) {
    let mut config = ChromeConfig::full();
    config
        .add_item(CustomItem {
            id: "reload".into(),
            menu: TopMenu::Tools,
            top_group: None,
            label: "Reload".into(),
            key: Some("secondary-r".into()),
        })
        .expect("no row has Ctrl+R");
    let plain = ChromeConfig::full();
    let web = KeyHost {
        os: OperatingSystem::Windows,
        browser: true,
    };
    let desktop = KeyHost {
        browser: false,
        ..web
    };
    let count = |host: KeyHost, config: &ChromeConfig| {
        cx.update(|cx| {
            key_bindings(&|_| true, config, host, cx)
                .expect("the keys load")
                .len()
        })
    };
    assert_eq!(
        count(web, &config),
        count(web, &plain),
        "the browser keeps Ctrl+R"
    );
    assert_eq!(
        count(desktop, &config),
        count(desktop, &plain) + 1,
        "the desktop app binds it"
    );
}

/// The page's own menu item shows at the end of its menu, runs by its key and by its id, and
/// goes to the page; an id or a key that the editor has already is refused.
#[gpui::test]
fn a_menu_item_of_the_page_runs_by_its_key_and_id(cx: &mut TestAppContext) {
    let item = |id: &str, key: Option<&str>| CustomItem {
        id: id.to_owned().into(),
        menu: TopMenu::Tools,
        top_group: None,
        label: "Signature".into(),
        key: key.map(|key| key.to_owned().into()),
    };
    let mut config = ChromeConfig::full();
    config.hide("wordCount").expect("Word count has an id");
    config
        .add_item(item("insertSignature", Some("secondary-shift-g")))
        .expect("a new id and key");
    assert!(config.add_item(item("bold", None)).is_err(), "Bold's id");
    assert!(
        config.add_item(item("other", Some("secondary-b"))).is_err(),
        "Bold's key"
    );
    assert!(
        config.add_item(item("insertSignature", None)).is_err(),
        "the item's id"
    );
    let (shell, doc, cx) = open_embedded(cx, 1600.0, ALL_HOST, Vec::new(), config);
    let menus = shell.read_with(cx, |shell, cx| shell.menus(cx));
    assert!(
        menus.contains(&TopMenu::Tools),
        "the page's item keeps Tools"
    );
    cx.simulate_keystrokes(&key("secondary-shift-g"));
    let signature = Command::Custom("insertSignature".into());
    assert_eq!(log(&doc, cx).last(), Some(&signature));
    let by_id = shell.read_with(cx, |shell, _| shell.command_with_id("insertSignature"));
    assert_eq!(by_id, Some(signature));
    let bold = shell.read_with(cx, |shell, _| shell.command_with_id("bold"));
    assert_eq!(bold, Some(Command::Editor(EditorCommand::ToggleBold)));
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.command_with_id("drive")),
        None
    );
}

/// The mark shows in the header also when the host has no list of documents.
#[gpui::test]
fn the_mark_shows_without_a_document_list(cx: &mut TestAppContext) {
    let host = HostCapabilities {
        open_document_list: false,
        ..ALL_HOST
    };
    let (_, _, cx) = open(cx, 1280.0, host);
    let mark = cx.debug_bounds("mark").expect("the mark is drawn");
    let header = cx.debug_bounds("header").expect("the header is drawn");
    assert_eq!(header.size.height, px(58.0), "the header's height");
    assert_eq!(mark.size.width, px(40.0));
    assert_eq!(
        mark.left() - header.left(),
        px(16.0),
        "the header's padding"
    );
}

/// Builds the native macOS menu bar from the command table and checks:
/// - the `F-Office` application menu comes first with About before Quit (`⌘Q`), and About is not
///   duplicated in Help;
/// - every menu item's action has a registered handler in the mounted `EditorShell` / app;
/// - no menu or submenu is empty, and separators never lead, trail, or repeat;
/// - a browser host neither binds `secondary-q` nor includes Quit.
#[gpui::test]
fn macos_menu_bar_from_command_table_has_quit_cmd_q_all_handlers_and_no_empty_menus(
    cx: &mut TestAppContext,
) {
    use std::any::TypeId;

    use f_office_editor::chrome::command_table::{Quit, key_bindings, row_with_id};
    use f_office_editor::chrome::native_menus::{APP_MENU_NAME, build_macos_menus};
    use gpui::{Keystroke, Menu, MenuItem};

    cx.update(|cx| {
        cx.on_action(|_: &Quit, _| {});
    });
    let (shell, _, cx) = open(cx, 1280.0, ALL_HOST);

    let mac_desktop = KeyHost {
        os: OperatingSystem::Mac,
        browser: false,
    };
    let config = ChromeConfig::full();

    // 1. Check Quit row resolves to Cmd+Q (platform+q) on macOS and loads with global context.
    let quit_row = row_with_id("quit").expect("Quit row exists in command table");
    assert!(quit_row.desktop_only, "Quit must be marked desktop-only");
    let mac_quit_strokes = mac_desktop
        .keystrokes(quit_row.keys[0])
        .expect("Quit key parses on macOS");
    assert_eq!(mac_quit_strokes.len(), 1);
    assert!(
        mac_quit_strokes[0].modifiers.platform
            && !mac_quit_strokes[0].modifiers.control
            && !mac_quit_strokes[0].modifiers.shift
            && !mac_quit_strokes[0].modifiers.alt
            && mac_quit_strokes[0].key == "q",
        "Quit must resolve to Cmd+Q on macOS, got {mac_quit_strokes:?}"
    );
    let (mac_bindings, host_quit_stroke) = cx.update(|_, cx| {
        let bindings =
            key_bindings(&|_| true, &config, mac_desktop, cx).expect("macOS desktop keys load");
        let stroke =
            Keystroke::parse_with_os(quit_row.keys[0], cx.platform_info().os).expect("host quit");
        (bindings, stroke)
    });
    let quit_bindings: Vec<_> = mac_bindings
        .iter()
        .filter(|b| b.action().as_any().type_id() == TypeId::of::<Quit>())
        .collect();
    assert_eq!(quit_bindings.len(), 1, "Quit has one binding on desktop");
    assert!(
        quit_bindings[0].predicate().is_none(),
        "Quit is app-global (works with no windows open)"
    );
    assert_eq!(
        quit_bindings[0]
            .keystrokes()
            .iter()
            .map(|k| k.inner().clone())
            .collect::<Vec<_>>(),
        vec![host_quit_stroke],
        "Quit is loaded through KeyBinding::load for the active OS"
    );

    // 2. Build the macOS menu tree from the command table and verify structure + handlers.
    let menus = cx.update(|_, cx| {
        let shell_ref = shell.read(cx);
        build_macos_menus(
            &|command| shell_ref.available(command, cx),
            &config,
            mac_desktop,
            cx,
        )
    });
    let top_names: Vec<&str> = menus.iter().map(|m| m.name.as_ref()).collect();
    assert_eq!(
        top_names,
        [
            APP_MENU_NAME,
            "File",
            "Edit",
            "View",
            "Insert",
            "Format",
            "Tools",
            "Help",
        ]
    );

    // Application menu order: About F-Office before Quit F-Office (matching Word for Mac).
    let app_menu = &menus[0];
    let about_pos = app_menu.items.iter().position(
        |item| matches!(item, MenuItem::Action { name, .. } if name.as_ref() == "About F-Office"),
    );
    let quit_pos = app_menu.items.iter().position(|item| {
        matches!(
            item,
            MenuItem::Action { name, action, .. }
                if name.as_ref() == "Quit F-Office"
                    && action.as_any().type_id() == TypeId::of::<Quit>()
        )
    });
    assert!(
        about_pos.is_some() && quit_pos.is_some() && about_pos < quit_pos,
        "application menu must list About F-Office before Quit F-Office"
    );

    // Help menu does not duplicate About F-Office on macOS.
    let help_menu = menus
        .iter()
        .find(|m| m.name.as_ref() == "Help")
        .expect("Help menu exists");
    assert!(
        !help_menu.items.iter().any(|item| {
            matches!(item, MenuItem::Action { name, .. } if name.as_ref() == "About F-Office")
        }),
        "About F-Office belongs in the F-Office application menu on macOS, not Help"
    );

    // Walk every menu and submenu recursively: non-empty, clean separators, and every action handled.
    fn check_menu(
        menu: &Menu,
        path: &str,
        window: &gpui::Window,
        cx: &gpui::App,
        action_count: &mut usize,
    ) {
        assert!(!menu.items.is_empty(), "menu {path} must not be empty");
        let mut prev_sep = true;
        let mut non_sep = 0usize;
        for item in &menu.items {
            match item {
                MenuItem::Separator => {
                    assert!(
                        !prev_sep,
                        "menu {path} has a leading or consecutive separator"
                    );
                    prev_sep = true;
                }
                MenuItem::Action { name, action, .. } => {
                    prev_sep = false;
                    non_sep += 1;
                    *action_count += 1;
                    assert!(
                        window.is_action_available(action.as_ref(), cx),
                        "menu item {path} > {name} has no active handler"
                    );
                }
                MenuItem::Submenu(sub) => {
                    prev_sep = false;
                    non_sep += 1;
                    let child_path = format!("{path} > {}", sub.name);
                    check_menu(sub, &child_path, window, cx, action_count);
                }
                MenuItem::SystemMenu(_) => {
                    prev_sep = false;
                    non_sep += 1;
                }
            }
        }
        assert!(!prev_sep, "menu {path} must not end with a separator");
        assert!(non_sep > 0, "menu {path} has only separators");
    }

    let mut total_actions = 0usize;
    cx.update(|window, cx| {
        for menu in &menus {
            check_menu(menu, menu.name.as_ref(), window, cx, &mut total_actions);
        }
    });
    assert!(
        total_actions >= 50,
        "expected full menu bar action coverage, got {total_actions}"
    );

    // 3. Browser host neither binds secondary-q nor includes Quit in menus.
    for os in [
        OperatingSystem::Mac,
        OperatingSystem::Windows,
        OperatingSystem::Linux,
    ] {
        let web = KeyHost { os, browser: true };
        let web_bindings =
            cx.update(|_, cx| key_bindings(&|_| true, &config, web, cx).expect("web keys load"));
        assert!(
            web_bindings
                .iter()
                .all(|b| b.action().as_any().type_id() != TypeId::of::<Quit>()),
            "browser must never bind Quit on {os:?}"
        );
    }
}

mod font_list;
mod headless;
mod parts;

mod pictures {
    //! Layer 3: the window drawn on Mesa's software Vulkan driver, in light and dark at the four
    //! widths, the 768-pixel window with the toolbar's overflow open, and every icon at 48 pixels.
    //! The pictures go to the test's own folder in the build folder.

    use std::path::{Path, PathBuf};

    use f_office_editor::chrome::command_table::TopMenu;
    use f_office_editor::chrome::icons::Icon;
    use f_office_editor::chrome::{ChromeConfig, EditorShell, bind_keys};
    use f_office_editor::contract::ThemeMode;
    use gpui::{
        AnyWindowHandle, AppContext as _, Context, Entity, HeadlessAppContext, IntoElement,
        ParentElement as _, Render, Styled as _, Window, div, px, size,
    };

    use super::{ALL_HOST, TestDoc};
    use crate::headless::{app, capture, click};

    pub(crate) fn folder() -> PathBuf {
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chrome-pictures");
        std::fs::create_dir_all(&folder).expect("the picture folder");
        folder
    }

    fn open_chrome(
        cx: &mut HeadlessAppContext,
        width: f32,
        mode: ThemeMode,
    ) -> (AnyWindowHandle, Entity<EditorShell>) {
        open_configured(cx, width, mode, ChromeConfig::full())
    }

    fn open_configured(
        cx: &mut HeadlessAppContext,
        width: f32,
        mode: ThemeMode,
        config: ChromeConfig,
    ) -> (AnyWindowHandle, Entity<EditorShell>) {
        let window = cx
            .open_window(size(px(width), px(720.0)), move |window, cx| {
                let doc = cx.new(|cx| {
                    let mut doc = TestDoc::new(ALL_HOST, Vec::new(), cx);
                    doc.state.view.theme = mode;
                    doc.config = config;
                    doc
                });
                bind_keys(&doc, cx).expect("the table's keys parse");
                cx.new(|cx| EditorShell::new(doc, window, cx))
            })
            .expect("a headless window opens");
        let shell = window.entity(cx).expect("the window's view");
        (window.into(), shell)
    }

    #[test]
    fn layer3_chrome_pictures_in_light_and_dark() {
        let folder = folder();
        let mut cx = app();
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for width in [1600.0, 1280.0, 1024.0, 768.0] {
                let (handle, _) = open_chrome(&mut cx, width, mode);
                let image = capture(&mut cx, handle);
                let name = format!(
                    "chrome-{}-{}.png",
                    width as u32,
                    format!("{mode:?}").to_lowercase()
                );
                image.save(folder.join(name)).expect("the picture saves");
            }
        }
    }

    /// At 768 pixels the overflow button is at x = 603 to 631 and y = 71 to 99, in the
    /// toolbar's pill, which starts one pixel below the 64-pixel header.
    #[test]
    fn layer3_overflow_open_at_768() {
        let mut cx = app();
        let (handle, shell) = open_chrome(&mut cx, 768.0, ThemeMode::Light);
        click(&mut cx, handle, 617.0, 78.0);
        let open = cx.read_entity(&shell, |shell, _| shell.overflow_open());
        assert!(open, "the click on the overflow button opens it");
        let image = capture(&mut cx, handle);
        image
            .save(folder().join("chrome-768-overflow-light.png"))
            .expect("the picture saves");
    }

    /// The chrome as f-office.org's `/docs` embeds it below the page's own header: no header,
    /// the menu bar at the top.
    #[test]
    fn layer3_embedded_chrome_without_its_header() {
        let mut cx = app();
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let mut config = ChromeConfig::full();
            config.header = false;
            let (handle, _) = open_configured(&mut cx, 1280.0, mode, config);
            let image = capture(&mut cx, handle);
            let name = format!(
                "chrome-1280-embedded-{}.png",
                format!("{mode:?}").to_lowercase()
            );
            image.save(folder().join(name)).expect("the picture saves");
        }
    }

    /// The View menu open: the check marks of its items are the chrome's own check mark, which
    /// the menu asks the app's asset source for.
    #[test]
    fn layer3_view_menu_open() {
        let mut cx = app();
        let (handle, shell) = open_chrome(&mut cx, 1280.0, ThemeMode::Light);
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.open_menu(TopMenu::View, window, cx));
        })
        .expect("the window opens the menu");
        let image = capture(&mut cx, handle);
        image
            .save(folder().join("menu-view-light.png"))
            .expect("the picture saves");
    }

    struct IconSheet;

    impl Render for IconSheet {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .bg(gpui::white())
                .p_4()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_4()
                .children(Icon::ALL.into_iter().map(|icon| {
                    div()
                        .border_1()
                        .border_color(gpui::rgb(0xdddddd))
                        .child(icon.element(48.0, gpui::black()))
                }))
        }
    }

    #[test]
    fn layer3_icon_sheet() {
        let mut cx = app();
        let window = cx
            .open_window(size(px(720.0), px(260.0)), |_, cx| cx.new(|_| IconSheet))
            .expect("a headless window opens");
        let image = capture(&mut cx, window.into());
        image
            .save(folder().join("icons.png"))
            .expect("the picture saves");
    }

    /// Unified desktop title bar in macOS-style (single title row + formatting row) and Linux-style
    /// (title row + slim menu bar row + formatting row) in both Light and Dark themes.
    #[test]
    fn layer3_unified_titlebar_light_and_dark() {
        let folder = folder();
        let mut cx = app();
        for (variant, menu_bar) in [("macos", false), ("linux", true)] {
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                let mut config = ChromeConfig::full();
                config.unified_titlebar = true;
                config.menu_bar = menu_bar;
                let window = cx
                    .open_window(size(px(1280.0), px(720.0)), move |window, cx| {
                        let doc = cx.new(|cx| {
                            let mut doc = TestDoc::new(
                                super::HostCapabilities {
                                    share: false,
                                    connect_agent: false,
                                    open_document_list: true,
                                    print: true,
                                    move_to_trash: false,
                                },
                                Vec::new(),
                                cx,
                            );
                            doc.state.title = "foffice-test".into();
                            doc.state.sync = super::SyncStatus::Local {
                                path: Some("/tmp/foffice-test.docx".to_owned()),
                                modified: true,
                            };
                            doc.state.auto_save = Some(false);
                            doc.state.view.theme = mode;
                            doc.config = config;
                            doc
                        });
                        bind_keys(&doc, cx).expect("the table's keys parse");
                        cx.new(|cx| EditorShell::new(doc, window, cx))
                    })
                    .expect("unified window opens");
                let image = capture(&mut cx, window.into());
                let name = format!(
                    "unified-titlebar-{variant}-{}.png",
                    format!("{mode:?}").to_lowercase()
                );
                image.save(folder.join(name)).expect("the picture saves");
            }
        }
    }

    /// In-app Documents / Recent Files modal panel over the unified desktop title bar in both
    /// Light and Dark themes.
    #[test]
    fn layer3_documents_panel_light_and_dark() {
        let folder = folder();
        let mut cx = app();
        for (mode, show_files) in [
            (ThemeMode::Light, false),
            (ThemeMode::Light, true),
            (ThemeMode::Dark, false),
            (ThemeMode::Dark, true),
        ] {
            let mut config = ChromeConfig::full();
            config.unified_titlebar = true;
            config.menu_bar = false;
            config.in_app_documents_panel = true;
            let shell_slot: std::rc::Rc<std::cell::RefCell<Option<Entity<EditorShell>>>> =
                std::rc::Rc::default();
            let shell_slot_init = shell_slot.clone();
            let window = cx
                .open_window(size(px(1280.0), px(720.0)), move |window, cx| {
                    let doc = cx.new(|cx| {
                        let mut doc = TestDoc::new(
                            super::HostCapabilities {
                                share: false,
                                connect_agent: false,
                                open_document_list: true,
                                print: true,
                                move_to_trash: false,
                            },
                            Vec::new(),
                            cx,
                        );
                        doc.state.title = "Quarterly Roadmap".into();
                        doc.state.sync = super::SyncStatus::Local {
                            path: Some("/home/alice/Documents/Quarterly Roadmap.docx".to_owned()),
                            modified: false,
                        };
                        doc.state.auto_save = Some(false);
                        doc.state.view.theme = mode;
                        doc.config = config;
                        doc.recent = vec![
                            super::RecentDocument {
                                path: "/home/alice/Documents/Quarterly Roadmap.docx".into(),
                                title: "Quarterly Roadmap".into(),
                                folder: "~/Documents".into(),
                                modified_label: "Just now".into(),
                                is_current: true,
                            },
                            super::RecentDocument {
                                path: "/home/alice/Documents/Board Update Q4.docx".into(),
                                title: "Board Update Q4".into(),
                                folder: "~/Documents".into(),
                                modified_label: "2h ago".into(),
                                is_current: false,
                            },
                            super::RecentDocument {
                                path: "/home/alice/Legal/MSA Redline v3.docx".into(),
                                title: "MSA Redline v3".into(),
                                folder: "~/Legal".into(),
                                modified_label: "Yesterday".into(),
                                is_current: false,
                            },
                            super::RecentDocument {
                                path: "/home/alice/Specs/Desktop Architecture Notes.docx".into(),
                                title: "Desktop Architecture Notes".into(),
                                folder: "~/Specs".into(),
                                modified_label: "Dec 12".into(),
                                is_current: false,
                            },
                        ];
                        doc.default_folder = Some("/home/alice/Documents".to_owned());
                        doc.folders.insert(
                            "/home/alice/Documents".to_owned(),
                            super::FolderListing {
                                current: "/home/alice/Documents".into(),
                                parent: Some("/home/alice".into()),
                                crumbs: vec![
                                    super::FolderCrumb {
                                        label: "~".into(),
                                        path: "/home/alice".into(),
                                    },
                                    super::FolderCrumb {
                                        label: "Documents".into(),
                                        path: "/home/alice/Documents".into(),
                                    },
                                ],
                                entries: vec![
                                    super::FolderEntry {
                                        path: "/home/alice/Documents/Contracts".into(),
                                        name: "Contracts".into(),
                                        kind: super::FolderEntryKind::Folder,
                                        modified_label: "".into(),
                                        is_current: false,
                                    },
                                    super::FolderEntry {
                                        path: "/home/alice/Documents/Specs".into(),
                                        name: "Specs".into(),
                                        kind: super::FolderEntryKind::Folder,
                                        modified_label: "".into(),
                                        is_current: false,
                                    },
                                    super::FolderEntry {
                                        path: "/home/alice/Documents/Board Update Q4.docx".into(),
                                        name: "Board Update Q4.docx".into(),
                                        kind: super::FolderEntryKind::Document,
                                        modified_label: "2h ago".into(),
                                        is_current: false,
                                    },
                                    super::FolderEntry {
                                        path: "/home/alice/Documents/Quarterly Roadmap.docx".into(),
                                        name: "Quarterly Roadmap.docx".into(),
                                        kind: super::FolderEntryKind::Document,
                                        modified_label: "Just now".into(),
                                        is_current: true,
                                    },
                                ],
                                error: None,
                            },
                        );
                        doc
                    });
                    bind_keys(&doc, cx).expect("the table's keys parse");
                    let shell = cx.new(|cx| EditorShell::new(doc, window, cx));
                    *shell_slot_init.borrow_mut() = Some(shell.clone());
                    shell
                })
                .expect("documents panel window opens");
            let shell = shell_slot.borrow().clone().expect("shell");
            cx.update_window(window.into(), |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    if show_files {
                        shell.open_documents_files_tab(window, cx);
                    } else {
                        shell.open_documents_panel(window, cx);
                    }
                });
            })
            .expect("open documents panel");
            let image = capture(&mut cx, window.into());
            let suffix = if show_files { "files-" } else { "" };
            let name = format!(
                "documents-panel-{suffix}{}.png",
                format!("{mode:?}").to_lowercase()
            );
            image.save(folder.join(name)).expect("the picture saves");
        }
    }
}

#[gpui::test]
fn unified_titlebar_layout_order_autosave_gating_and_toolbar_dedup(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);

    let desktop_caps = HostCapabilities {
        share: false,
        connect_agent: false,
        open_document_list: true,
        print: true,
        move_to_trash: false,
    };

    // 1. macOS-style unified titlebar (unified_titlebar=true, menu_bar=false).
    let mut mac_config = ChromeConfig::full();
    mac_config.unified_titlebar = true;
    mac_config.menu_bar = false;

    let doc_slot: std::rc::Rc<std::cell::RefCell<Option<Entity<TestDoc>>>> = std::rc::Rc::default();
    let doc_slot_init = doc_slot.clone();
    let (shell, vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(desktop_caps, Vec::new(), cx);
            doc.state.title = "foffice-test".into();
            doc.state.sync = SyncStatus::Local {
                path: Some("/tmp/foffice-test.docx".to_owned()),
                modified: true,
            };
            doc.state.auto_save = Some(false);
            doc.config = mac_config;
            doc
        });
        *doc_slot_init.borrow_mut() = Some(doc.clone());
        EditorShell::new(doc, window, cx)
    });
    vcx.run_until_parked();
    let doc = doc_slot.borrow().clone().expect("doc");

    // Verify all expected titlebar controls are rendered in strict left-to-right order.
    let ordered = [
        "mark",
        "title",
        "titlebar-open",
        "titlebar-save",
        "titlebar-print",
        "titlebar-drag-spacer",
        "header-autosave",
        "sync",
        "header-files",
        "header-theme",
    ];
    let mut prev_left = f32::NEG_INFINITY;
    for sel in ordered {
        let bounds = vcx
            .debug_bounds(sel)
            .unwrap_or_else(|| panic!("missing unified titlebar element {sel:?}"));
        let left = f32::from(bounds.origin.x);
        assert!(
            left >= prev_left,
            "expected {sel} (x={left}) to appear to the right of previous control (x={prev_left})"
        );
        prev_left = left;
    }

    // No menu bar row and no collapse chevron on macOS (menu_bar == false): the right end holds
    // the mode button alone.
    assert!(vcx.debug_bounds("unified-menu-bar").is_none());
    assert!(vcx.debug_bounds("editing-mode").is_some());
    let right_end = shell.read_with(vcx, |shell, cx| {
        shell
            .toolbar_groups(cx)
            .into_iter()
            .find(|(group, _)| *group == ToolbarGroup::RightEnd)
            .map(|(_, width)| width)
    });
    assert_eq!(right_end, Some(Control::Mode.width()));

    // Toolbar must NOT duplicate Print in Output, and keeps Undo/Redo in History.
    let output_width = shell.read_with(vcx, |shell, cx| {
        shell
            .toolbar_groups(cx)
            .into_iter()
            .find(|(group, _)| *group == ToolbarGroup::Output)
            .map(|(_, w)| w)
            .expect("Output group present")
    });
    let expected_no_print =
        f_office_editor::chrome::toolbar::group_width(&[Control::PaintFormat, Control::Zoom]);
    assert!(
        (output_width - expected_no_print).abs() < 0.01,
        "Output group must omit duplicate Print when unified_titlebar is true (got {output_width}, expected {expected_no_print})"
    );
    assert!(vcx.debug_bounds("toolbar-history").is_some());

    // Clicking Open, Save, and Print in the unified titlebar dispatches the right commands
    // (Open goes to the native OS file picker, NOT the in-app Documents panel).
    let open_center = vcx.debug_bounds("titlebar-open").expect("open").center();
    vcx.simulate_click(open_center, Modifiers::none());
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    let save_center = vcx.debug_bounds("titlebar-save").expect("save").center();
    vcx.simulate_click(save_center, Modifiers::none());
    vcx.run_until_parked();
    let print_center = vcx.debug_bounds("titlebar-print").expect("print").center();
    vcx.simulate_click(print_center, Modifiers::none());
    vcx.run_until_parked();
    let log = doc.read_with(vcx, |doc, _| doc.log.clone());
    assert!(log.contains(&Command::Host(HostAction::OpenFile)));
    assert!(log.contains(&Command::Editor(EditorCommand::SaveNow)));
    assert!(log.contains(&Command::Host(HostAction::Print)));

    // AutoSave toggle is HIDDEN for all remote Drive sync states.
    for remote_sync in [
        SyncStatus::Saved,
        SyncStatus::Saving,
        SyncStatus::NotSaved { reason: None },
        SyncStatus::AgentUpdated {
            agent_name: "Agent".to_owned(),
        },
    ] {
        doc.update(vcx, |doc, cx| {
            doc.state.sync = remote_sync;
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("header-autosave").is_none(),
            "AutoSave toggle must stay hidden for non-local sync status"
        );
    }

    // Restoring Local sync shows AutoSave again; auto_save=None hides it.
    doc.update(vcx, |doc, cx| {
        doc.state.sync = SyncStatus::Local {
            path: Some("/tmp/foffice-test.docx".to_owned()),
            modified: false,
        };
        cx.notify();
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("header-autosave").is_some());

    doc.update(vcx, |doc, cx| {
        doc.state.auto_save = None;
        cx.notify();
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("header-autosave").is_none());
}

#[gpui::test]
fn unified_titlebar_linux_menu_bar_collapses_without_hiding_titlebar(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);

    let mut linux_config = ChromeConfig::full();
    linux_config.unified_titlebar = true;
    linux_config.menu_bar = true;

    let (shell, vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(ALL_HOST, Vec::new(), cx);
            doc.state.sync = SyncStatus::Local {
                path: Some("/tmp/doc.docx".to_owned()),
                modified: false,
            };
            doc.state.auto_save = Some(false);
            doc.config = linux_config;
            doc
        });
        EditorShell::new(doc, window, cx)
    });
    vcx.run_until_parked();

    assert!(vcx.debug_bounds("unified-titlebar").is_some());
    assert!(vcx.debug_bounds("unified-menu-bar").is_some());
    assert!(
        vcx.debug_bounds("toolbar-right-end").is_some(),
        "Linux keeps collapse chevron to hide/show the slim menu row"
    );

    // ToggleCompactChrome hides ONLY the slim menu row; the unified title bar stays visible.
    shell.update_in(vcx, |shell, window, cx| {
        shell.run(
            Command::Editor(EditorCommand::ToggleCompactChrome),
            window,
            cx,
        );
    });
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("unified-titlebar").is_some(),
        "collapsing compact chrome must never hide the window title bar"
    );
    assert!(
        vcx.debug_bounds("unified-menu-bar").is_none(),
        "collapsing compact chrome must hide the slim Linux menu row"
    );
}

#[gpui::test]
fn classic_web_chrome_unchanged_without_unified_titlebar(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);

    let (shell, vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| TestDoc::new(ALL_HOST, Vec::new(), cx));
        EditorShell::new(doc, window, cx)
    });
    vcx.run_until_parked();

    assert!(vcx.debug_bounds("unified-titlebar").is_none());
    assert!(vcx.debug_bounds("titlebar-open").is_none());
    assert!(vcx.debug_bounds("titlebar-save").is_none());
    assert!(vcx.debug_bounds("titlebar-print").is_none());
    assert!(vcx.debug_bounds("header-autosave").is_none());
    assert!(vcx.debug_bounds("toolbar-right-end").is_some());

    let output_width = shell.read_with(vcx, |shell, cx| {
        shell
            .toolbar_groups(cx)
            .into_iter()
            .find(|(group, _)| *group == ToolbarGroup::Output)
            .map(|(_, w)| w)
            .expect("Output group present")
    });
    let expected_with_print = f_office_editor::chrome::toolbar::group_width(&[
        Control::Print,
        Control::PaintFormat,
        Control::Zoom,
    ]);
    assert!(
        (output_width - expected_with_print).abs() < 0.01,
        "classic web toolbar must keep Print inside Output"
    );
}

#[gpui::test]
fn documents_panel_folder_split_recent_actions_tabs_escape_and_web_isolation(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_component::init);

    let desktop_caps = HostCapabilities {
        share: false,
        connect_agent: false,
        open_document_list: true,
        print: true,
        move_to_trash: false,
    };

    // 1. Desktop mode (`in_app_documents_panel = true`).
    let mut desktop_config = ChromeConfig::full();
    desktop_config.unified_titlebar = true;
    desktop_config.menu_bar = false;
    desktop_config.in_app_documents_panel = true;

    let doc_slot: Rc<RefCell<Option<Entity<TestDoc>>>> = Rc::default();
    let doc_slot_init = doc_slot.clone();
    let (shell, vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(desktop_caps, Vec::new(), cx);
            doc.state.title = "Alpha".into();
            doc.state.sync = SyncStatus::Local {
                path: Some("/home/u/Docs/Alpha.docx".to_owned()),
                modified: false,
            };
            doc.state.auto_save = Some(false);
            doc.config = desktop_config;
            doc.recent = vec![
                RecentDocument {
                    path: "/home/u/Docs/Alpha.docx".into(),
                    title: "Alpha".into(),
                    folder: "~/Docs".into(),
                    modified_label: "Just now".into(),
                    is_current: true,
                },
                RecentDocument {
                    path: "/home/u/Docs/Beta.docx".into(),
                    title: "Beta".into(),
                    folder: "~/Docs".into(),
                    modified_label: "2h ago".into(),
                    is_current: false,
                },
            ];
            doc.default_folder = Some("/home/u/Docs".to_owned());
            doc.folders.insert(
                "/home/u/Docs".to_owned(),
                FolderListing {
                    current: "/home/u/Docs".into(),
                    parent: Some("/home/u".into()),
                    crumbs: vec![
                        FolderCrumb {
                            label: "~".into(),
                            path: "/home/u".into(),
                        },
                        FolderCrumb {
                            label: "Docs".into(),
                            path: "/home/u/Docs".into(),
                        },
                    ],
                    entries: vec![
                        FolderEntry {
                            path: "/home/u/Docs/Contracts".into(),
                            name: "Contracts".into(),
                            kind: FolderEntryKind::Folder,
                            modified_label: "".into(),
                            is_current: false,
                        },
                        FolderEntry {
                            path: "/home/u/Docs/Alpha.docx".into(),
                            name: "Alpha.docx".into(),
                            kind: FolderEntryKind::Document,
                            modified_label: "Just now".into(),
                            is_current: true,
                        },
                    ],
                    error: None,
                },
            );
            doc.folders.insert(
                "/home/u/Docs/Contracts".to_owned(),
                FolderListing {
                    current: "/home/u/Docs/Contracts".into(),
                    parent: Some("/home/u/Docs".into()),
                    crumbs: vec![
                        FolderCrumb {
                            label: "~".into(),
                            path: "/home/u".into(),
                        },
                        FolderCrumb {
                            label: "Docs".into(),
                            path: "/home/u/Docs".into(),
                        },
                        FolderCrumb {
                            label: "Contracts".into(),
                            path: "/home/u/Docs/Contracts".into(),
                        },
                    ],
                    entries: vec![FolderEntry {
                        path: "/home/u/Docs/Contracts/NDA.docx".into(),
                        name: "NDA.docx".into(),
                        kind: FolderEntryKind::Document,
                        modified_label: "5m ago".into(),
                        is_current: false,
                    }],
                    error: None,
                },
            );
            doc.folders.insert(
                "/home/u".to_owned(),
                FolderListing {
                    current: "/home/u".into(),
                    parent: None,
                    crumbs: vec![FolderCrumb {
                        label: "~".into(),
                        path: "/home/u".into(),
                    }],
                    entries: vec![FolderEntry {
                        path: "/home/u/Docs".into(),
                        name: "Docs".into(),
                        kind: FolderEntryKind::Folder,
                        modified_label: "".into(),
                        is_current: false,
                    }],
                    error: None,
                },
            );
            doc
        });
        bind_keys(&doc, cx).expect("bind keys");
        *doc_slot_init.borrow_mut() = Some(doc.clone());
        EditorShell::new(doc, window, cx)
    });
    vcx.run_until_parked();
    let doc = doc_slot.borrow().clone().expect("doc");

    // `OpenFile` (Cmd/Ctrl+O / File -> Open…) still goes straight to the host's native picker.
    shell.update_in(vcx, |shell, window, cx| {
        shell.run(Command::Host(HostAction::OpenFile), window, cx);
    });
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    assert_eq!(
        doc.read_with(vcx, |doc, _| doc.log.clone()),
        vec![Command::Host(HostAction::OpenFile)]
    );

    // Top-bar folder icon (`header-files`) opens the compact top-right Files popover instead of
    // forwarding `OpenDocumentList` to the host.
    let folder_bounds = vcx
        .debug_bounds("header-files")
        .expect("header-files button");
    let folder_center = folder_bounds.center();
    vcx.simulate_click(folder_center, Modifiers::none());
    vcx.run_until_parked();
    assert!(shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    let panel_bounds = vcx
        .debug_bounds("documents-panel")
        .expect("documents-panel bounds");
    assert!(
        f32::from(panel_bounds.origin.y) >= f32::from(folder_bounds.bottom())
            && f32::from(panel_bounds.origin.y) <= f32::from(folder_bounds.bottom()) + 20.0,
        "popover should anchor cleanly below header-files (panel y={:?}, button bottom={:?})",
        panel_bounds.origin.y,
        folder_bounds.bottom()
    );
    assert!(
        f32::from(panel_bounds.origin.x) > 400.0 && f32::from(panel_bounds.size.width) <= 400.0,
        "popover should be compact and anchored near the top-right (bounds={panel_bounds:?})"
    );
    assert!(vcx.debug_bounds("documents-new").is_some());
    assert!(vcx.debug_bounds("documents-open").is_some());
    assert!(vcx.debug_bounds("documents-recent-row-0").is_some());
    assert!(vcx.debug_bounds("documents-current-badge").is_some());
    assert!(vcx.debug_bounds("documents-recent-row-1").is_some());
    assert!(vcx.debug_bounds("documents-clear-recent").is_some());
    assert!(
        !doc.read_with(vcx, |doc, _| doc
            .log
            .contains(&Command::Host(HostAction::OpenDocumentList))),
        "desktop folder icon must open the in-app popover rather than forward OpenDocumentList"
    );

    // Clicking the per-row remove button removes Beta without opening it or closing the panel.
    let remove_beta = vcx
        .debug_bounds("documents-recent-remove-1")
        .expect("remove beta button")
        .center();
    vcx.simulate_click(remove_beta, Modifiers::none());
    vcx.run_until_parked();
    assert!(shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    assert_eq!(
        doc.read_with(vcx, |doc, _| doc.removed_recent.clone()),
        vec!["/home/u/Docs/Beta.docx".to_owned()]
    );
    assert!(doc.read_with(vcx, |doc, _| doc.opened_recent.is_empty()));
    assert!(vcx.debug_bounds("documents-recent-row-1").is_none());

    // Switching to Files tab shows the in-UI local folder explorer and hides Clear recent.
    let files_tab = vcx
        .debug_bounds("documents-tab-files")
        .expect("files tab")
        .center();
    vcx.simulate_click(files_tab, Modifiers::none());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("documents-files-pane").is_some());
    assert!(vcx.debug_bounds("documents-breadcrumbs").is_some());
    assert!(vcx.debug_bounds("documents-folder-row-0").is_some());
    assert!(vcx.debug_bounds("documents-file-row-0").is_some());
    assert!(vcx.debug_bounds("documents-clear-recent").is_none());

    // Clicking the Contracts subfolder drills into it; parent button returns to Docs; home crumb
    // jumps to ~; drilling back and clicking NDA.docx opens the file and closes the popover.
    let contracts_row = vcx
        .debug_bounds("documents-folder-row-0")
        .expect("contracts subfolder")
        .center();
    vcx.simulate_click(contracts_row, Modifiers::none());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("documents-folder-row-0").is_none());
    assert!(vcx.debug_bounds("documents-file-row-0").is_some());
    assert!(vcx.debug_bounds("documents-crumb-2").is_some());

    let up_btn = vcx
        .debug_bounds("documents-folder-up")
        .expect("folder up button")
        .center();
    vcx.simulate_click(up_btn, Modifiers::none());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("documents-folder-row-0").is_some());
    assert!(vcx.debug_bounds("documents-crumb-2").is_none());

    // Click root breadcrumb `~` -> shows Docs subfolder; click back into Docs -> Contracts -> NDA.docx.
    let home_crumb = vcx
        .debug_bounds("documents-crumb-0")
        .expect("home crumb")
        .center();
    vcx.simulate_click(home_crumb, Modifiers::none());
    vcx.run_until_parked();
    let docs_row = vcx
        .debug_bounds("documents-folder-row-0")
        .expect("docs folder in home")
        .center();
    vcx.simulate_click(docs_row, Modifiers::none());
    vcx.run_until_parked();
    let contracts_row = vcx
        .debug_bounds("documents-folder-row-0")
        .expect("contracts folder in docs")
        .center();
    vcx.simulate_click(contracts_row, Modifiers::none());
    vcx.run_until_parked();
    let nda_row = vcx
        .debug_bounds("documents-file-row-0")
        .expect("NDA file row")
        .center();
    vcx.simulate_click(nda_row, Modifiers::none());
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    assert_eq!(
        doc.read_with(vcx, |doc, _| doc.opened_recent.clone()),
        vec!["/home/u/Docs/Contracts/NDA.docx".to_owned()]
    );

    // Re-open popover (always resets to Recent tab) and click a recent row -> opens Alpha & closes.
    shell.update_in(vcx, |shell, window, cx| {
        shell.open_documents_panel(window, cx);
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("documents-recent-row-0").is_some());
    let row0 = vcx
        .debug_bounds("documents-recent-row-0")
        .expect("row 0")
        .center();
    vcx.simulate_click(row0, Modifiers::none());
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    assert_eq!(
        doc.read_with(vcx, |doc, _| doc.opened_recent.clone()),
        vec![
            "/home/u/Docs/Contracts/NDA.docx".to_owned(),
            "/home/u/Docs/Alpha.docx".to_owned(),
        ]
    );

    // Re-open panel -> "Open from computer…" closes panel and dispatches OpenFile.
    shell.update_in(vcx, |shell, window, cx| {
        shell.open_documents_panel(window, cx);
    });
    vcx.run_until_parked();
    let open_btn = vcx
        .debug_bounds("documents-open")
        .expect("open from computer")
        .center();
    vcx.simulate_click(open_btn, Modifiers::none());
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    assert_eq!(
        doc.read_with(vcx, |doc, _| doc
            .log
            .iter()
            .filter(|cmd| **cmd == Command::Host(HostAction::OpenFile))
            .count()),
        2
    );

    // Re-open panel -> "New document" closes panel and dispatches NewDocument.
    shell.update_in(vcx, |shell, window, cx| {
        shell.open_documents_panel(window, cx);
    });
    vcx.run_until_parked();
    let new_btn = vcx
        .debug_bounds("documents-new")
        .expect("new document")
        .center();
    vcx.simulate_click(new_btn, Modifiers::none());
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    assert!(doc.read_with(vcx, |doc, _| {
        doc.log.contains(&Command::Host(HostAction::NewDocument))
    }));

    // Re-open panel -> "Clear recent" clears entries and shows the empty state.
    shell.update_in(vcx, |shell, window, cx| {
        shell.open_documents_panel(window, cx);
    });
    vcx.run_until_parked();
    let clear_btn = vcx
        .debug_bounds("documents-clear-recent")
        .expect("clear recent")
        .center();
    vcx.simulate_click(clear_btn, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(doc.read_with(vcx, |doc, _| doc.cleared_recent), 1);
    assert!(vcx.debug_bounds("documents-empty").is_some());
    assert!(vcx.debug_bounds("documents-clear-recent").is_none());

    // Pressing Escape dismisses the panel and returns focus to the document.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    let focused_after_escape =
        vcx.update(|window, cx| doc.read(cx).focus_handle(cx).is_focused(window));
    assert!(
        focused_after_escape,
        "closing Documents panel with Escape must return focus to the document"
    );

    // Clicking the backdrop outside the modal also closes the panel and returns focus.
    shell.update_in(vcx, |shell, window, cx| {
        shell.open_documents_panel(window, cx);
    });
    vcx.run_until_parked();
    let backdrop = vcx
        .debug_bounds("documents-backdrop")
        .expect("documents backdrop");
    vcx.simulate_click(
        point(backdrop.origin.x + px(8.0), backdrop.origin.y + px(8.0)),
        Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |shell, _| shell.documents_panel_open()));
    let focused_after_backdrop =
        vcx.update(|window, cx| doc.read(cx).focus_handle(cx).is_focused(window));
    assert!(
        focused_after_backdrop,
        "closing Documents panel via backdrop click must return focus to the document"
    );

    // 2. Web / embedded mode (`ChromeConfig::full()`, `in_app_documents_panel = false`):
    // top-bar folder icon stays 100% untouched and forwards `OpenDocumentList` to the JS host.
    let web_doc_slot: Rc<RefCell<Option<Entity<TestDoc>>>> = Rc::default();
    let web_doc_slot_init = web_doc_slot.clone();
    let (web_shell, web_vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| TestDoc::new(ALL_HOST, Vec::new(), cx));
        *web_doc_slot_init.borrow_mut() = Some(doc.clone());
        EditorShell::new(doc, window, cx)
    });
    web_vcx.run_until_parked();
    let web_doc = web_doc_slot.borrow().clone().expect("web doc");

    let web_folder = web_vcx
        .debug_bounds("header-files")
        .expect("web header-files")
        .center();
    web_vcx.simulate_click(web_folder, Modifiers::none());
    web_vcx.run_until_parked();
    assert!(!web_shell.read_with(web_vcx, |shell, _| shell.documents_panel_open()));
    assert!(web_vcx.debug_bounds("documents-panel").is_none());
    assert!(
        web_doc.read_with(web_vcx, |doc, _| doc
            .log
            .contains(&Command::Host(HostAction::OpenDocumentList))),
        "web host must keep receiving HostAction::OpenDocumentList unchanged"
    );
}

#[gpui::test]
fn file_menu_open_recent_in_macos_and_in_window_menus(cx: &mut TestAppContext) {
    use f_office_editor::chrome::command_table::{ClearRecentFiles, OpenRecentFile};
    use f_office_editor::chrome::native_menus::build_macos_menus_with_recent;
    use gpui::MenuItem;

    cx.update(gpui_component::init);

    let recent = vec![
        RecentDocument {
            path: "/home/u/Work/Notes.docx".into(),
            title: "Notes".into(),
            folder: "~/Work".into(),
            modified_label: "Just now".into(),
            is_current: true,
        },
        RecentDocument {
            path: "/home/u/Personal/Notes.docx".into(),
            title: "Notes".into(),
            folder: "~/Personal".into(),
            modified_label: "Yesterday".into(),
            is_current: false,
        },
        RecentDocument {
            path: "/home/u/Specs/Plan.docx".into(),
            title: "Plan".into(),
            folder: "~/Specs".into(),
            modified_label: "3d ago".into(),
            is_current: false,
        },
    ];

    // macOS native menu with `in_app_documents_panel = true` includes `File -> Open Recent` right
    // after `Open…`, disambiguates duplicate titles, and appends `Clear recent`.
    let mac_desktop = KeyHost {
        os: OperatingSystem::Mac,
        browser: false,
    };
    let mut desktop_config = ChromeConfig::full();
    desktop_config.in_app_documents_panel = true;
    let menus = cx.read(|cx| {
        build_macos_menus_with_recent(&|_| true, &desktop_config, mac_desktop, &recent, cx)
    });
    let file_menu = menus
        .iter()
        .find(|menu| menu.name.as_ref() == "File")
        .expect("File menu");
    let open_pos = file_menu
        .items
        .iter()
        .position(|item| matches!(item, MenuItem::Action { name, .. } if name.as_ref() == "Open…"))
        .expect("Open… in File menu");
    let MenuItem::Submenu(open_recent) = &file_menu.items[open_pos + 1] else {
        panic!("expected Open Recent submenu immediately after Open…");
    };
    assert_eq!(open_recent.name.as_ref(), "Open Recent");
    let sub_names: Vec<&str> = open_recent
        .items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Action { name, .. } => Some(name.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(
        sub_names,
        vec![
            "Notes — ~/Work",
            "Notes — ~/Personal",
            "Plan",
            "Clear recent"
        ]
    );

    // Web config (`in_app_documents_panel = false`) omits `Open Recent` completely.
    let web_menus = cx.read(|cx| {
        build_macos_menus_with_recent(&|_| true, &ChromeConfig::full(), mac_desktop, &recent, cx)
    });
    let web_file = web_menus
        .iter()
        .find(|menu| menu.name.as_ref() == "File")
        .expect("web File menu");
    assert!(
        !web_file.items.iter().any(
            |item| matches!(item, MenuItem::Submenu(sub) if sub.name.as_ref() == "Open Recent")
        ),
        "web config must not inject Open Recent submenu"
    );

    // In-window `File` menu (`menu_bar = true, in_app_documents_panel = true`) opens cleanly and
    // `EditorShell` handles `OpenRecentFile` and `ClearRecentFiles` actions.
    let mut linux_config = ChromeConfig::full();
    linux_config.unified_titlebar = true;
    linux_config.menu_bar = true;
    linux_config.in_app_documents_panel = true;
    let doc_slot: Rc<RefCell<Option<Entity<TestDoc>>>> = Rc::default();
    let doc_slot_init = doc_slot.clone();
    let (shell, vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(ALL_HOST, Vec::new(), cx);
            doc.config = linux_config;
            doc.recent = recent.clone();
            doc
        });
        *doc_slot_init.borrow_mut() = Some(doc.clone());
        EditorShell::new(doc, window, cx)
    });
    vcx.run_until_parked();
    let doc = doc_slot.borrow().clone().expect("linux doc");

    shell.update_in(vcx, |shell, window, cx| {
        shell.open_menu(TopMenu::File, window, cx);
    });
    vcx.run_until_parked();
    assert_eq!(
        shell.read_with(vcx, |shell, _| shell.open_menu_title()),
        Some(TopMenu::File)
    );

    vcx.dispatch_action(OpenRecentFile("/home/u/Specs/Plan.docx".into()));
    vcx.run_until_parked();
    assert_eq!(
        doc.read_with(vcx, |doc, _| doc.opened_recent.clone()),
        vec!["/home/u/Specs/Plan.docx".to_owned()]
    );

    vcx.dispatch_action(ClearRecentFiles);
    vcx.run_until_parked();
    assert_eq!(doc.read_with(vcx, |doc, _| doc.cleared_recent), 1);
}

#[gpui::test]
fn connect_agent_popover_unified_copy_live_status_dismiss_and_web_isolation(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_component::init);

    let desktop_caps = HostCapabilities {
        share: false,
        connect_agent: true,
        open_document_list: true,
        print: true,
        move_to_trash: false,
    };
    let mut desktop_config = ChromeConfig::full();
    desktop_config.unified_titlebar = true;
    desktop_config.menu_bar = false;
    desktop_config.in_app_documents_panel = true;
    desktop_config.in_app_connect_agent_popover = true;

    let doc_slot: Rc<RefCell<Option<Entity<TestDoc>>>> = Rc::default();
    let doc_slot_init = doc_slot.clone();
    let (shell, vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(desktop_caps, Vec::new(), cx);
            doc.state.title = "Contract".into();
            doc.state.sync = SyncStatus::Local {
                path: Some("/home/u/Docs/Contract.docx".to_owned()),
                modified: false,
            };
            doc.state.auto_save = Some(false);
            doc.state.agents = 0;
            doc.config = desktop_config;
            doc.agent_info = AgentPopoverInfo {
                agents: Vec::new(),
                mcp_executable: "foffice".into(),
                current_file_path: Some("/home/u/Docs/Contract.docx".into()),
            };
            doc
        });
        *doc_slot_init.borrow_mut() = Some(doc.clone());
        EditorShell::new(doc, window, cx)
    });
    vcx.update(|window, _| window.activate_window());
    let doc = doc_slot.borrow().clone().expect("doc");
    vcx.update(|_, cx| bind_keys(&doc, cx).expect("bind keys"));
    vcx.run_until_parked();

    assert!(!shell.read_with(vcx, |s, _| s.connect_agent_popover_open()));
    assert!(vcx.debug_bounds("header-agents").is_some());

    // Opening via HostAction::ConnectAgent opens the anchored popover and closes competing panels.
    shell.update_in(vcx, |shell, window, cx| {
        shell.open_documents_panel(window, cx);
    });
    vcx.run_until_parked();
    assert!(shell.read_with(vcx, |s, _| s.documents_panel_open()));

    shell.update_in(vcx, |shell, window, cx| {
        shell.run(Command::Host(HostAction::ConnectAgent), window, cx);
    });
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |s, _| s.documents_panel_open()));
    assert!(shell.read_with(vcx, |s, _| s.connect_agent_popover_open()));
    assert!(vcx.debug_bounds("connect-agent-popover").is_some());
    assert!(vcx.debug_bounds("agent-instructions-snippet").is_some());
    assert!(vcx.debug_bounds("agent-connection-status").is_some());
    assert!(vcx.debug_bounds("agent-popover-connected-list").is_none());

    // Zero client-specific tabs, CLI sub-copy buttons, or separately highlighted middle command
    // boxes exist — the 3-line prompt renders uniformly in one selectable monospaced text block.
    for removed in [
        "agent-tab-claude",
        "agent-tab-codex",
        "agent-tab-json",
        "agent-copy-cli",
        "agent-mcp-command",
    ] {
        assert!(
            vcx.debug_bounds(removed).is_none(),
            "selector `{removed}` must not exist"
        );
    }

    // The prompt text block is selectable (mouse drag + keyboard SelectAll/Copy) and read-only.
    let popover_bounds = vcx
        .debug_bounds("connect-agent-popover")
        .expect("connect agent popover bounds");
    assert_eq!(
        popover_bounds.size.width,
        px(560.0),
        "wide desktop viewport uses full 560px Connect Agent popover width"
    );
    let snippet_bounds = vcx
        .debug_bounds("agent-instructions-snippet")
        .expect("instructions snippet bounds");
    assert!(
        snippet_bounds.size.height >= px(100.0),
        "auto-growing monospaced prompt box must fit all 3 spaced paragraphs (height={:?})",
        snippet_bounds.size.height
    );
    let expected_prompt = "Add this local stdio MCP server, named f-office:\n\n\
         foffice mcp\n\n\
         Run `foffice mcp --help` or `foffice skill` if you need setup or usage instructions, then \
         ask me what document to work on.";
    let select_all_key = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    let copy_key = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };

    // Mouse-drag across part of the first line and copy copies a non-empty substring.
    let drag_y = snippet_bounds.origin.y + px(16.0);
    let drag_start = point(snippet_bounds.origin.x + px(14.0), drag_y);
    let drag_end = point(snippet_bounds.origin.x + px(140.0), drag_y);
    vcx.simulate_mouse_down(drag_start, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(drag_end, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(drag_end, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    vcx.simulate_keystrokes(copy_key);
    vcx.run_until_parked();
    let dragged = vcx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("clipboard drag selection");
    assert!(
        !dragged.is_empty() && expected_prompt.contains(&dragged),
        "dragged selection must copy a substring of the prompt (got {dragged:?})"
    );

    // Typing into the focused read-only prompt does not mutate it, and SelectAll + Copy copies the
    // full 3-line instruction block verbatim.
    vcx.simulate_keystrokes("x y z");
    vcx.simulate_keystrokes(select_all_key);
    vcx.simulate_keystrokes(copy_key);
    vcx.run_until_parked();
    let selected_all = vcx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("clipboard select-all");
    assert_eq!(selected_all, expected_prompt);

    // Escape while the read-only prompt textarea is focused still dismisses the popover cleanly.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |s, _| s.connect_agent_popover_open()));

    // Reopen to verify the Copy button, quoted path refresh, live status, and dismissal.
    shell.update_in(vcx, |shell, window, cx| {
        shell.open_connect_agent_popover(window, cx);
    });
    vcx.run_until_parked();

    // Clicking the single Copy button writes the unified 3-line instruction block to clipboard.
    let copy_btn = vcx
        .debug_bounds("agent-copy-instructions")
        .expect("unified Copy button");
    vcx.simulate_click(copy_btn.center(), Modifiers::none());
    vcx.run_until_parked();
    let copied = vcx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("clipboard instructions");
    assert_eq!(copied, expected_prompt);
    let lower = copied.to_ascii_lowercase();
    for brand in ["claude", "codex", "cursor"] {
        assert!(!lower.contains(brand), "unexpected brand `{brand}`");
    }

    // Bundled executable path with spaces is shell-quoted cleanly in the copied instructions.
    doc.update(vcx, |doc, cx| {
        doc.agent_info.mcp_executable = "/Applications/F Office.app/Contents/MacOS/foffice".into();
        cx.notify();
    });
    vcx.run_until_parked();
    vcx.refresh().expect("refresh");
    vcx.run_until_parked();
    let copy_btn = vcx
        .debug_bounds("agent-copy-instructions")
        .expect("unified Copy button");
    vcx.simulate_click(copy_btn.center(), Modifiers::none());
    vcx.run_until_parked();
    let copied_quoted = vcx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("clipboard quoted instructions");
    assert_eq!(
        copied_quoted,
        "Add this local stdio MCP server, named f-office:\n\n\
         '/Applications/F Office.app/Contents/MacOS/foffice' mcp\n\n\
         Run `'/Applications/F Office.app/Contents/MacOS/foffice' mcp --help` or \
         `'/Applications/F Office.app/Contents/MacOS/foffice' skill` if you need setup or usage \
         instructions, then ask me what document to work on."
    );

    // Live agent connects -> popover flips to connected status and lists the agent immediately.
    doc.update(vcx, |doc, cx| {
        doc.state.agents = 1;
        doc.agent_info.agents.push(ConnectedAgentInfo {
            agent_id: "mcp-1".into(),
            name: "local-agent".into(),
            version: "1.0.0".into(),
            pid: 4242,
            last_tool: Some("edit".into()),
            last_path: Some("/home/u/Docs/Contract.docx".into()),
            active: true,
        });
        cx.notify();
    });
    vcx.run_until_parked();
    vcx.refresh().expect("refresh");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("agent-connection-status").is_some());
    assert!(vcx.debug_bounds("agent-popover-connected-list").is_some());
    assert!(vcx.debug_bounds("connected-agent-row-0").is_some());

    // Escape dismisses cleanly.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |s, _| s.connect_agent_popover_open()));

    // Outside click dismisses cleanly too.
    shell.update_in(vcx, |shell, window, cx| {
        shell.open_connect_agent_popover(window, cx);
    });
    vcx.run_until_parked();
    assert!(shell.read_with(vcx, |s, _| s.connect_agent_popover_open()));
    vcx.simulate_mouse_down(
        point(px(20.0), px(200.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(!shell.read_with(vcx, |s, _| s.connect_agent_popover_open()));

    // Narrow window viewport clamps the Connect Agent popover width inside the viewport edges.
    let (narrow_shell, narrow_vcx) = cx.add_window_view(|window, cx| {
        let mut desktop_config = ChromeConfig::full();
        desktop_config.unified_titlebar = true;
        desktop_config.in_app_connect_agent_popover = true;
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(ALL_HOST, Vec::new(), cx);
            doc.config = desktop_config;
            doc.agent_info = AgentPopoverInfo {
                agents: Vec::new(),
                mcp_executable: "foffice".into(),
                current_file_path: None,
            };
            doc
        });
        EditorShell::new(doc, window, cx)
    });
    let narrow_handle = gpui::VisualContext::window_handle(narrow_vcx);
    narrow_vcx.simulate_window_resize(narrow_handle, gpui::size(px(400.0), px(700.0)));
    narrow_shell.update_in(narrow_vcx, |shell, window, cx| {
        shell.open_connect_agent_popover(window, cx);
    });
    narrow_vcx.run_until_parked();
    narrow_vcx.refresh().expect("refresh narrow popover");
    let narrow_bounds = narrow_vcx
        .debug_bounds("connect-agent-popover")
        .expect("narrow popover bounds");
    assert!(
        narrow_bounds.size.width <= px(376.0) && narrow_bounds.size.width >= px(240.0),
        "narrow 400px viewport must clamp popover width to <= 376px (got {:?})",
        narrow_bounds.size.width
    );

    // Web config (`in_app_connect_agent_popover = false`) still forwards ConnectAgent to host.
    let (web_shell, web_doc, web_vcx) = open(cx, 1280.0, ALL_HOST);
    web_shell.update_in(web_vcx, |shell, window, cx| {
        shell.run(Command::Host(HostAction::ConnectAgent), window, cx);
    });
    web_vcx.run_until_parked();
    assert!(!web_shell.read_with(web_vcx, |s, _| s.connect_agent_popover_open()));
    assert!(
        web_doc
            .read_with(web_vcx, |d, _| d.log.clone())
            .contains(&Command::Host(HostAction::ConnectAgent))
    );
}

#[gpui::test]
fn macos_native_menus_place_check_for_updates_in_app_menu_and_whats_new_in_help(
    cx: &mut TestAppContext,
) {
    use f_office_editor::chrome::native_menus::build_macos_menus;
    use f_office_editor::host::desktop::desktop_chrome_config_for;
    use gpui::MenuItem;

    let (_, _, vcx) = open(cx, 1280.0, ALL_HOST);
    let mac_desktop = KeyHost {
        os: OperatingSystem::Mac,
        browser: false,
    };
    let desktop_cfg = desktop_chrome_config_for(true);

    let menus = vcx.update(|_, cx| build_macos_menus(&|_| true, &desktop_cfg, mac_desktop, cx));

    let app_menu = &menus[0];
    let about_pos = app_menu.items.iter().position(
        |item| matches!(item, MenuItem::Action { name, .. } if name.as_ref() == "About F-Office"),
    );
    let check_pos = app_menu.items.iter().position(
        |item| matches!(item, MenuItem::Action { name, .. } if name.as_ref() == "Check for updates…"),
    );
    assert!(
        about_pos.is_some() && check_pos.is_some() && about_pos < check_pos,
        "macOS app menu must place Check for updates… right after About F-Office"
    );

    let help_menu = menus
        .iter()
        .find(|m| m.name.as_ref() == "Help")
        .expect("Help menu present");
    assert!(
        help_menu.items.iter().any(
            |item| matches!(item, MenuItem::Action { name, .. } if name.as_ref() == "What's New")
        ),
        "Help menu must include What's New"
    );
    assert!(
        !help_menu
            .items
            .iter()
            .any(|item| matches!(item, MenuItem::Action { name, .. } if name.as_ref() == "Check for updates…")),
        "Check for updates… must not be duplicated in Help on macOS"
    );
}

#[gpui::test]
fn macos_native_file_menu_places_save_and_save_to_drive_after_open(cx: &mut TestAppContext) {
    use f_office_editor::chrome::SAVE_TO_DRIVE_ITEM_ID;
    use f_office_editor::chrome::native_menus::build_macos_menus_with_recent;
    use f_office_editor::host::desktop::desktop_chrome_config_for;
    use gpui::MenuItem;

    let mac_desktop = KeyHost {
        os: OperatingSystem::Mac,
        browser: false,
    };
    let desktop_cfg = desktop_chrome_config_for(true);
    let shape = |menu: &gpui::Menu| -> Vec<String> {
        menu.items
            .iter()
            .map(|item| match item {
                MenuItem::Action { name, .. } => name.to_string(),
                MenuItem::Submenu(sub) => format!("{}>", sub.name),
                MenuItem::Separator => "---".to_owned(),
                _ => "?".to_owned(),
            })
            .collect()
    };

    let local_menus =
        cx.read(|cx| build_macos_menus_with_recent(&|_| true, &desktop_cfg, mac_desktop, &[], cx));
    let local_file = local_menus
        .iter()
        .find(|m| m.name.as_ref() == "File")
        .expect("File menu present");
    assert_eq!(
        shape(local_file),
        vec![
            "New",
            "Open…",
            "Open Recent>",
            "---",
            "Save",
            "Save to Drive",
            "---",
            "Rename",
            "Download (.docx)",
            "Export>",
            "---",
            "Page setup",
            "Print…",
            "---",
            "Move to trash",
            "Close",
        ]
    );

    // When `available` hides `SAVE_TO_DRIVE_ITEM_ID` (Drive-bound window), Save remains in group 1
    // and Save to Drive is omitted.
    let drive_menus = cx.read(|cx| {
        build_macos_menus_with_recent(
            &|cmd| !matches!(cmd, Command::Custom(id) if id.as_ref() == SAVE_TO_DRIVE_ITEM_ID),
            &desktop_cfg,
            mac_desktop,
            &[],
            cx,
        )
    });
    let drive_file = drive_menus
        .iter()
        .find(|m| m.name.as_ref() == "File")
        .expect("File menu present");
    assert_eq!(
        shape(drive_file),
        vec![
            "New",
            "Open…",
            "Open Recent>",
            "---",
            "Save",
            "---",
            "Rename",
            "Download (.docx)",
            "Export>",
            "---",
            "Page setup",
            "Print…",
            "---",
            "Move to trash",
            "Close",
        ]
    );
}

#[gpui::test]
fn unified_titlebar_save_to_drive_button_and_local_badge_trigger_and_hide_on_drive(
    cx: &mut TestAppContext,
) {
    use f_office_editor::chrome::SAVE_TO_DRIVE_ITEM_ID;

    cx.update(gpui_component::init);

    let mut config = ChromeConfig::full();
    config.unified_titlebar = true;
    config.menu_bar = false;
    config
        .add_item(CustomItem {
            id: SharedString::new_static(SAVE_TO_DRIVE_ITEM_ID),
            menu: TopMenu::File,
            top_group: Some(1),
            label: SharedString::new_static("Save to Drive"),
            key: None,
        })
        .expect("saveToDrive item");

    let doc_slot: Rc<RefCell<Option<Entity<TestDoc>>>> = Rc::default();
    let doc_slot_init = doc_slot.clone();
    let (_, vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(ALL_HOST, Vec::new(), cx);
            doc.config = config;
            doc.state.sync = SyncStatus::Local {
                path: Some("/tmp/draft.docx".to_owned()),
                modified: true,
            };
            doc
        });
        *doc_slot_init.borrow_mut() = Some(doc.clone());
        EditorShell::new(doc, window, cx)
    });
    vcx.run_until_parked();
    let doc = doc_slot.borrow().clone().expect("doc");

    let save = vcx.debug_bounds("titlebar-save").expect("titlebar-save");
    let save_to_drive = vcx
        .debug_bounds("titlebar-save-to-drive")
        .expect("titlebar-save-to-drive shown for Local with item registered");
    let print = vcx.debug_bounds("titlebar-print").expect("titlebar-print");
    assert!(
        save.right() <= save_to_drive.left() && save_to_drive.right() <= print.left(),
        "expected [Save] [Save to Drive] [Print] order"
    );

    let expected = Command::Custom(SharedString::new_static(SAVE_TO_DRIVE_ITEM_ID));
    vcx.simulate_click(save_to_drive.center(), Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        doc.read_with(vcx, |doc, _| doc.log.clone()),
        vec![expected.clone()]
    );

    let sync_bounds = vcx.debug_bounds("sync").expect("Local badge");
    vcx.simulate_click(sync_bounds.center(), Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        doc.read_with(vcx, |doc, _| doc.log.clone()),
        vec![expected.clone(), expected]
    );

    // Once bound to Drive, the titlebar button hides and clicking the sync badge does nothing.
    doc.update(vcx, |doc, cx| {
        doc.state.sync = SyncStatus::Saved;
        doc.log.clear();
        cx.notify();
    });
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("titlebar-save-to-drive").is_none(),
        "Save to Drive button must hide on Drive-bound windows"
    );
    let drive_sync = vcx.debug_bounds("sync").expect("Drive badge");
    vcx.simulate_click(drive_sync.center(), Modifiers::none());
    vcx.run_until_parked();
    assert!(doc.read_with(vcx, |doc, _| doc.log.is_empty()));

    // Without SAVE_TO_DRIVE_ITEM_ID registered, the button stays hidden even on Local documents.
    let mut plain = ChromeConfig::full();
    plain.unified_titlebar = true;
    plain.menu_bar = false;
    let (_, plain_vcx) = cx.add_window_view(|window, cx| {
        let doc = cx.new(|cx| {
            let mut doc = TestDoc::new(ALL_HOST, Vec::new(), cx);
            doc.config = plain;
            doc
        });
        EditorShell::new(doc, window, cx)
    });
    plain_vcx.run_until_parked();
    assert!(plain_vcx.debug_bounds("titlebar-save-to-drive").is_none());
}
