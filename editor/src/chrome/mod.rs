//! The editor's chrome: the header bar, the menu bar, the toolbar and the rulers around the
//! document view, as Google Docs lays them out, and the parts over the view: the find bar, the
//! link popover and chip, the dialogs, the word count pill and the refusal toast.
//!
//! A page that embeds the editor chooses which rows the chrome draws, hides commands and adds its
//! own menu items ([`ChromeConfig`]): f-office.org's `/docs` keeps its own header and turns the
//! chrome's header off, so that the editor starts at the menu bar.
//!
//! The chrome draws no part of the document. It reads the state of the document view through
//! [`ChromeTarget::chrome_state`] and sends each command to it through [`ChromeTarget::dispatch`]
//! and [`ChromeTarget::host_action`], with the types of the editor's contract. The view keeps the
//! view settings, such as the rulers, the theme and the open dialog ([`EditorViewState`]); the
//! chrome draws them. A control whose command the view or its host does not support is not drawn,
//! and its key is not bound.

mod about_dialog;
mod account_popover;
mod avatar_stack;
pub mod browser_keys;
mod cached_bars;
pub mod command;
pub mod command_table;
mod connect_agent_popover;
pub mod dialogs;
mod documents_panel;
pub mod find_bar;
mod header;
pub mod icons;
mod link_chip;
pub mod link_popover;
pub mod measure;
pub mod menus;
pub mod native_menus;
mod page_zoom_pill;
pub mod palette;
pub mod review_panel;
pub mod rulers;
pub mod table_picker;
mod toast;
pub mod toolbar;
mod word_count_pill;

pub use about_dialog::{
    ABOUT_TAGLINE, AboutDialogView, AboutUpdatesSnapshot, CHECK_FOR_UPDATES_ITEM_ID,
    ReleaseHighlight, ReleaseSection, ShadowedInstallNotice, UpdateMode, UpdatePillKind,
    UpdateStatus, WHATS_NEW_ITEM_ID,
};
pub use account_popover::{
    AccountAction, AccountNotice, AccountProfile, AccountState, AccountStatus, DriveFolder,
    MAX_SIGN_IN_CODE_LEN, pasted_code,
};

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _,
    button::{Button, ButtonVariants as _},
};

use crate::clipboard::PasteKind;
use crate::contract::{
    CommandOutcome, CommentThread, EditRefusal, EditingAccess, EditorCommand, EditorSession,
    EditorViewState, HostAction, HostCapabilities, PageSetup, Selection, SelectionFormat,
    SourceHost, SyncStatus, ThemeMode, TrackedChange, UiDialog, WordCount,
};
use crate::presence::Avatar;
use crate::theme::{self, ChromeTheme};
use command::Command;
use command_table::{
    CONTEXT, ClearRecentFiles, OpenMenu, OpenRecentFile, Quit, RunCommand, TopMenu,
};
use review_panel::{ReviewEntry, review_entries};

/// What the chrome draws and offers around the document view. The desktop app draws all of it; a
/// page that embeds the editor turns off the rows that it draws itself, hides the commands that
/// it does not offer and adds its own menu items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeConfig {
    /// Whether the chrome draws its header row, with the mark, the title, the sync indicator
    /// and the host's buttons. A page with a header of its own, such as f-office.org's, turns it
    /// off; File > Rename then asks the host to start the rename in its own title field
    /// ([`ChromeTarget::start_rename`]).
    pub header: bool,
    /// Whether the chrome draws the menu bar, whose menus Alt+Shift and a letter opens.
    pub menu_bar: bool,
    /// Whether the chrome draws the toolbar.
    pub toolbar: bool,
    /// Whether the chrome draws the rulers and offers View > Show ruler.
    pub ruler: bool,
    /// Frameless paper-only mode: hides every chrome row and floating pill and locks page 0 to fill
    /// the host container edge-to-edge with no desk padding, border, or inner scroll.
    pub paper_only: bool,
    /// Desktop unified title bar: replaces the classic 58 px header with a single 40 px
    /// `gpui_component::TitleBar` holding window controls, compact mark, editable filename,
    /// Save & Print buttons, open drag area, local AutoSave switch, status pill, Files, and Theme.
    /// Always `false` for web / embedded builds.
    pub unified_titlebar: bool,
    /// Desktop in-app Documents / Recent Files panel: intercepts the top-bar folder button
    /// (`HostAction::OpenDocumentList`) to open the in-app Documents overlay and exposes
    /// `File -> Open Recent` in menus. Always `false` for web / embedded builds.
    pub in_app_documents_panel: bool,
    /// Desktop in-app Connect Agent popover: intercepts the top-right `Connect agent` header
    /// button (`HostAction::ConnectAgent`) to show live connected MCP agents and local setup
    /// commands. Always `false` for web / embedded builds.
    pub in_app_connect_agent_popover: bool,
    /// Desktop in-app About, Updates & What's New dialog + quiet top-bar update pill: intercepts
    /// `About`, `Check for updates…`, and `What's New` and shows the quiet update pill when an
    /// update is available or ready to restart. Always `false` for web / embedded builds.
    pub in_app_about_and_updates: bool,
    /// Desktop account control: the quiet Sign in button or the avatar at the end of the header,
    /// and the account popover with the sign-in code field and Sign out. Always `false` for web /
    /// embedded builds, whose page draws its own account control.
    pub in_app_account: bool,
    /// The commands that the chrome does not offer: no menu item, no toolbar control, no key.
    hidden_commands: Vec<Command>,
    /// The families whose commands the chrome does not offer ([`command::FAMILIES`]).
    hidden_families: Vec<&'static str>,
    /// The page's own menu items.
    custom_items: Vec<CustomItem>,
}

/// Custom desktop menu item id registered under `File -> Save to Drive`.
pub const SAVE_TO_DRIVE_ITEM_ID: &str = "saveToDrive";

/// Custom desktop menu item id registered under `Tools -> Compare documents…`.
pub const COMPARE_DOCUMENTS_ITEM_ID: &str = "compareDocuments";

/// A menu item that the page which embeds the editor adds at the end of a menu; the host carries
/// it out ([`ChromeTarget::run_custom`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomItem {
    /// The item's id, which the host gets when the item runs.
    pub id: SharedString,
    /// The menu that holds it.
    pub menu: TopMenu,
    /// Optional top-level group within `menu` so the item can sit beside built-in commands.
    /// `None` appends the item in the trailing custom group.
    pub top_group: Option<u8>,
    /// Its name in the menu.
    pub label: SharedString,
    /// Its key in GPUI's notation, such as `secondary-shift-m`, if it has one.
    pub key: Option<SharedString>,
}

impl CustomItem {
    /// The item's label in the active locale when it names a built-in desktop menu item,
    /// falling back to [`Self::label`] for host-defined items.
    #[must_use]
    pub fn localized_label(&self, cx: &App) -> SharedString {
        let key = match self.id.as_ref() {
            about_dialog::CHECK_FOR_UPDATES_ITEM_ID => {
                crate::i18n::MessageKey::EditorMenuCheckForUpdates
            }
            SAVE_TO_DRIVE_ITEM_ID => crate::i18n::MessageKey::EditorMenuSaveToDrive,
            COMPARE_DOCUMENTS_ITEM_ID => crate::i18n::MessageKey::EditorMenuCompareDocuments,
            _ => return self.label.clone(),
        };
        crate::i18n::t(cx, key)
    }
}

/// The chrome of the desktop app: every row, every command, no item of a page.
static FULL_CHROME: ChromeConfig = ChromeConfig::full();

impl Default for ChromeConfig {
    fn default() -> Self {
        ChromeConfig::full()
    }
}

impl ChromeConfig {
    /// Every row, every command, and no item of a page.
    #[must_use]
    pub const fn full() -> ChromeConfig {
        ChromeConfig {
            header: true,
            menu_bar: true,
            toolbar: true,
            ruler: true,
            paper_only: false,
            unified_titlebar: false,
            in_app_documents_panel: false,
            in_app_connect_agent_popover: false,
            in_app_about_and_updates: false,
            in_app_account: false,
            hidden_commands: Vec::new(),
            hidden_families: Vec::new(),
            custom_items: Vec::new(),
        }
    }

    /// The full chrome, which a target without a page's choices draws.
    #[must_use]
    pub fn full_ref() -> &'static ChromeConfig {
        &FULL_CHROME
    }

    /// Hides the command of the command table whose id is `id`, such as `bold` or
    /// `align:justify`, or every command of the family whose name is `id`, such as `zoom`.
    ///
    /// # Errors
    ///
    /// No row of the command table and no family has the id.
    pub fn hide(&mut self, id: &str) -> Result<(), String> {
        if let Some(row) = command_table::row_with_id(id) {
            self.hidden_commands.push(row.command.clone());
        } else if let Some(family) = command::FAMILIES.into_iter().find(|family| *family == id) {
            self.hidden_families.push(family);
        } else {
            return Err(format!("no command of the editor has the id {id}"));
        }
        Ok(())
    }

    /// Adds the page's own menu item.
    ///
    /// # Errors
    ///
    /// A row of the command table or another item has the item's id, or the item's key does not
    /// parse or is the key of a row or of another item.
    pub fn add_item(&mut self, item: CustomItem) -> Result<(), String> {
        let id = &item.id;
        if command_table::row_with_id(id).is_some() || self.custom_item(id).is_some() {
            return Err(format!("the id {id} of a menu item of the page is taken"));
        }
        if let Some(key) = &item.key {
            let keystrokes = command_table::parse_key(key)?;
            let taken = command_table::rows()
                .iter()
                .flat_map(|row| row.keys.iter().copied())
                .chain(
                    self.custom_items
                        .iter()
                        .filter_map(|other| other.key.as_deref()),
                )
                .chain(TopMenu::ALL.iter().map(|menu| menu.key()))
                .find(|other| command_table::parse_key(other).ok().as_ref() == Some(&keystrokes));
            if let Some(other) = taken {
                return Err(format!(
                    "the key {key} of the menu item {id} is the key {other}"
                ));
            }
        }
        self.custom_items.push(item);
        Ok(())
    }

    /// The page's own menu items.
    #[must_use]
    pub fn custom_items(&self) -> &[CustomItem] {
        &self.custom_items
    }

    /// The page's menu item with the id `id`.
    #[must_use]
    pub fn custom_item(&self, id: &str) -> Option<&CustomItem> {
        self.custom_items.iter().find(|item| item.id == id)
    }

    /// Whether the page hides `command`, by its id or by its family.
    #[must_use]
    pub fn hides(&self, command: &Command) -> bool {
        self.hidden_commands.contains(command)
            || command::family(command).is_some_and(|family| self.hidden_families.contains(&family))
    }
}
use palette::ThemeColors;
use rulers::RulerGeometry;

/// One recent local document shown in the in-app Documents panel and `File -> Open Recent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentDocument {
    /// File path on disk passed back to the host to open or remove.
    pub path: SharedString,
    /// Display title (file stem without `.docx`).
    pub title: SharedString,
    /// Abbreviated parent folder path (e.g. `~/Documents`).
    pub folder: SharedString,
    /// Human-friendly last-modified timestamp (e.g. `"Just now"`, `"5m ago"`, `"Dec 18"`).
    pub modified_label: SharedString,
    /// Whether this entry is the file currently open in this window.
    pub is_current: bool,
}

/// Kind of entry shown inside the in-app Files folder explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderEntryKind {
    /// A subfolder that opens in place inside the explorer.
    Folder,
    /// A Word document (`.docx` / `.doc`) that opens in the editor.
    Document,
}

/// One clickable breadcrumb segment in the in-app Files folder explorer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderCrumb {
    /// Short display label (e.g. `"~"`, `"Documents"`, `"/"`, or `"My Drive"`).
    pub label: SharedString,
    /// Backend folder locator passed back to [`ChromeTarget::list_folder`].
    pub path: SharedString,
}

/// One folder or document row shown inside a browsed directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    /// Full backend locator (local filesystem path or future Drive item id).
    pub path: SharedString,
    /// Display name of the folder or document file.
    pub name: SharedString,
    /// Whether this entry drills into a subfolder or opens a document.
    pub kind: FolderEntryKind,
    /// Human-friendly last-modified timestamp for documents (empty for folders).
    pub modified_label: SharedString,
    /// Whether this document is currently open in this window.
    pub is_current: bool,
}

/// Contents and breadcrumb trail of one folder in the in-app Files explorer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderListing {
    /// Locator of the currently listed folder.
    pub current: SharedString,
    /// Parent folder locator (`None` at root / sandbox floor).
    pub parent: Option<SharedString>,
    /// Clickable breadcrumb path from root/home down to `current`.
    pub crumbs: Vec<FolderCrumb>,
    /// Entries sorted folders-first, then case-insensitive by name.
    pub entries: Vec<FolderEntry>,
    /// Human-readable error message if reading the folder failed.
    pub error: Option<SharedString>,
}

/// Live presence and latest activity for one locally connected MCP agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedAgentInfo {
    /// Stable connection identifier assigned by the agent bridge client.
    pub agent_id: SharedString,
    /// MCP client display name from `initialize` `clientInfo.name`.
    pub name: SharedString,
    /// MCP client version from `initialize` `clientInfo.version`.
    pub version: SharedString,
    /// OS process ID of the connected `f-office mcp` bridge process.
    pub pid: u32,
    /// Name of the most recent tool invoked by this agent, if any.
    pub last_tool: Option<SharedString>,
    /// Target document path of the most recent tool invocation, if any.
    pub last_path: Option<SharedString>,
    /// Whether a tool call is currently executing.
    pub active: bool,
}

/// Snapshot of data displayed inside the desktop Connect Agent popover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentPopoverInfo {
    /// Currently connected local MCP agents.
    pub agents: Vec<ConnectedAgentInfo>,
    /// Stable desktop binary path used in one-click MCP setup commands.
    pub mcp_executable: SharedString,
    /// On-disk path of the currently open document, if saved.
    pub current_file_path: Option<SharedString>,
}

/// The fonts that the font list offers, in the order of Word's list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontChoices {
    /// The theme's font for headings.
    pub headings: SharedString,
    /// The theme's font for body text.
    pub body: SharedString,
    /// The fonts used last, newest first.
    pub recent: Vec<SharedString>,
    /// Every font that the host can load, by name.
    pub all: Vec<SharedString>,
    /// The family whose face draws each font of the lists in the document, such as Arimo CF
    /// for Arial, keyed by the font's name; a font that no face draws has no entry. The list
    /// draws a name in that face where the window's text system holds it.
    pub faces: BTreeMap<SharedString, SharedString>,
    /// The family that draws each font of the lists in its place, such as Tinos CF for Times
    /// New Roman, keyed by the font's name: the family whose face draws it, or, before a face
    /// of that family loads, the family that will. A font that its own face draws, or that no
    /// family draws in its place, has no entry. The list names the family on the right of the
    /// font's row.
    pub stand_ins: BTreeMap<SharedString, SharedString>,
}

/// The size of the table cell at the selection's focus, in twips, which the Table properties
/// dialog starts from: the width of its columns, and the height of its row by the row's height
/// rule (`w:trHeight`), none for a cell of a merged region over more rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellSize {
    /// The width of the cell.
    pub width_twips: i32,
    /// The height of its row.
    pub height_twips: Option<i32>,
}

/// What the chrome shows of the document view and its host.
#[derive(Clone, Debug, PartialEq)]
pub struct ChromeState {
    /// The document's title.
    pub title: SharedString,
    /// The save state.
    pub sync: SyncStatus,
    /// Local AutoSave toggle state when supported by the host (`Some(enabled)`), else `None`.
    pub auto_save: Option<bool>,
    /// The number of agents connected to the document.
    pub agents: usize,
    /// Quiet desktop header update pill state (`Available` or `ReadyToRestart`), always `None` on
    /// web / embedded builds.
    pub update_pill: Option<UpdatePillKind>,
    /// The desktop account: who is signed in, an open sign-in and the last notice; `None` on web /
    /// embedded builds.
    pub account: Option<AccountState>,
    /// The family whose face draws the selection's font family: the family itself, or the
    /// stand-in that draws it, such as Arimo CF for Arial; none when the selection has no one
    /// family or no face draws it.
    pub drawing_font: Option<SharedString>,
    /// The formatting at the caret or of the selection.
    pub format: SelectionFormat,
    /// Whether the selection holds text, which Cut, Copy and Delete need.
    pub has_selection: bool,
    /// The current selection, used to restore the caret when canceling the link popover.
    pub selection: Option<Selection>,
    /// Single-line selected text used to prefill the Find input when the find bar opens.
    pub find_seed: Option<String>,
    /// Whether the selection's focus lies in a cell of a table that the editor can change, which
    /// the table commands need.
    pub in_table: bool,
    /// The size of the table cell at the selection's focus; none outside a table, and before
    /// the page of the cell is laid out.
    pub cell_size: Option<CellSize>,
    /// Whether there is a step to undo.
    pub can_undo: bool,
    /// Whether there is a step to redo.
    pub can_redo: bool,
    /// Whether formatting has been copied for Paste formatting (`Alt+Ctrl+V`).
    pub has_copied_formatting: bool,
    /// The view settings: rulers, marks, compact chrome, zoom and theme.
    pub view: EditorViewState,
    /// The fonts of the font list.
    pub fonts: FontChoices,
    /// The colors of the document's theme, for the color palettes.
    pub theme_colors: ThemeColors,
    /// The page, its margins and the paragraph's indents and tab stops, for the rulers.
    pub ruler: RulerGeometry,
    /// The page size, orientation and margins of the document, for the Page setup dialog.
    pub page_setup: PageSetup,
    /// The search's matches, for the find bar.
    pub find: FindStatus,
    /// The counts of the document and of the selection, for the word count pill and dialog.
    pub words: WordCountStatus,
    /// The page that the view shows, the number of pages and the zoom that the pages have, for
    /// the page and zoom pill.
    pub pages: PageStatus,
    /// The text that the link popover's Text field starts from: the selection's text, or the
    /// word around the caret (`EditorSession::link_text`).
    pub link_text: String,
    /// What the link popover links when nothing is selected, as in Word: the link that holds the
    /// caret, or else the word around the caret ([`link_popover::caret_link_range`]). The popover selects it
    /// when it opens.
    pub link_range: Option<Selection>,
    /// Where the selection is in the window, which the link popover sits below. Without it the
    /// popover sits at the top of the document view.
    pub selection_bounds: Option<Bounds<Pixels>>,
    /// The box in the window, on the caret's line, of the link that holds the caret, which the
    /// link chip sits below. Without it the chip sits at the top of the document view.
    pub link_bounds: Option<Bounds<Pixels>>,
    /// The last change that the document refused, which the toast shows.
    pub refusal: Option<EditRefusal>,
    /// The other people in the document, in the order in which they came, for the avatar
    /// stack.
    pub collaborators: Vec<Avatar>,
    /// The person whom the view follows.
    pub following: Option<SharedString>,
    /// What the person may do in the document, which limits the editing modes.
    pub access: EditingAccess,
    /// The comment threads and the tracked changes that the review panel shows.
    pub review: Rc<ReviewItems>,
}

/// What the review panel shows of the current version: its comment threads and its tracked
/// changes, and the name of the person, whose own items they may change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewItems {
    /// The comment threads, in the order of the comments part.
    pub threads: Vec<CommentThread>,
    /// The tracked changes of the body, in reading order.
    pub changes: Vec<TrackedChange>,
    /// The name that the person's comments and changes carry.
    pub author: Option<String>,
    /// The cards of the threads and the changes, in reading order.
    pub entries: Vec<ReviewEntry>,
}

impl ReviewItems {
    /// The comment threads and the tracked changes of the session's current version, with the
    /// name of its writer and the cards in reading order.
    pub fn of<H: SourceHost>(session: &EditorSession<H>) -> ReviewItems {
        let source = session.source();
        let threads = session.comment_threads();
        let changes = session.tracked_changes();
        let entries = review_entries(&threads, &changes, |one, other| source.order(one, other));
        ReviewItems {
            threads,
            changes,
            author: source.revision_author().map(str::to_owned),
            entries,
        }
    }
}

/// An action of the avatar stack on the document view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresenceAction {
    /// Jumps to the person with this actor ID.
    Jump(SharedString),
    /// Follows the person with this actor ID, or stops following with none.
    Follow(Option<SharedString>),
}

/// The search's matches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindStatus {
    /// The number of matches in the document.
    pub matches: usize,
    /// The place of the current match among them, from zero.
    pub current: Option<usize>,
}

/// Where the view of the pages is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageStatus {
    /// The index of the page that holds the middle of the view, from zero.
    pub current: usize,
    /// The number of pages.
    pub count: usize,
    /// The zoom that the pages have, as a whole percentage: with Fit width it is the zoom that
    /// fits the width.
    pub zoom_percent: u16,
}

/// The counts of the document and of the selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordCountStatus {
    /// The counts of the whole document.
    pub document: WordCount,
    /// The counts of the selection, when text is selected.
    pub selection: Option<WordCount>,
}

/// The document view that the chrome surrounds: the editor's own view in the app, or a stand-in
/// in the chrome's tests.
pub trait ChromeTarget: Render + Focusable {
    /// The state that the chrome shows.
    fn chrome_state(&self, cx: &App) -> ChromeState;

    /// Whether the view carries out a command of the editor. The chrome draws no control and binds
    /// no key for a command that it does not.
    fn supports(&self, command: &EditorCommand) -> bool;

    /// The host actions that the host carries out.
    fn host_capabilities(&self) -> HostCapabilities;

    /// Carries out a command of the editor and says what it did, or why the document refused it.
    ///
    /// # Errors
    ///
    /// The refusal of the document, such as an edit inside a locked part.
    fn dispatch(
        &mut self,
        command: EditorCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<CommandOutcome, EditRefusal>;

    /// Passes an action to the host.
    fn host_action(&mut self, action: HostAction, window: &mut Window, cx: &mut Context<Self>);

    /// Forgets the last refusal, once the toast has shown it.
    fn clear_refusal(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// What the chrome draws and offers; all of it unless the page that embeds the editor
    /// chose.
    fn chrome_config(&self) -> &ChromeConfig {
        ChromeConfig::full_ref()
    }

    /// Carries out the page's own menu item with the id `id`.
    fn run_custom(&mut self, id: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let _ = (id, window, cx);
    }

    /// Asks the host to start a rename in its own title field: File > Rename of a chrome without
    /// its header, whose page draws the title.
    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = (window, cx);
    }

    /// Pastes the platform clipboard into the document with or without formatting.
    fn paste(&mut self, kind: PasteKind, window: &mut Window, cx: &mut Context<Self>) {
        let _ = (kind, window, cx);
    }

    /// Whether the host supports local AutoSave (`Some(enabled)`) or does not (`None`).
    fn auto_save_enabled(&self) -> Option<bool> {
        None
    }

    /// Toggles local AutoSave on the host.
    fn set_auto_save(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let _ = (enabled, window, cx);
    }

    /// Evaluates a close request initiated from a client-side window close button. Returns `true`
    /// when the window may close immediately, or `false` when the host intercepted the close.
    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let _ = (window, cx);
        true
    }

    /// Returns recent local documents (newest first) for the in-app Documents panel and
    /// `File -> Open Recent`.
    fn recent_documents(&self) -> Vec<RecentDocument> {
        Vec::new()
    }

    /// Opens a recent local document by `path` (or activates its window if already open).
    fn open_recent_document(&mut self, _path: &str, _window: &mut Window, _cx: &mut Context<Self>) {
    }

    /// Removes `path` from the host's recent-files list without deleting the file on disk.
    fn remove_recent_document(&mut self, _path: &str, _cx: &mut Context<Self>) {}

    /// Clears the host's recent-files list without deleting any files on disk.
    fn clear_recent_documents(&mut self, _cx: &mut Context<Self>) {}

    /// Lists `folder` (or the host's default starting folder when `None`) for the in-app Files
    /// folder explorer.
    fn list_folder(&self, _folder: Option<&str>) -> FolderListing {
        FolderListing::default()
    }

    /// Returns live connected local agents, MCP binary path, and current file path for the
    /// in-app Connect Agent popover.
    fn agent_popover_info(&self, _cx: &App) -> AgentPopoverInfo {
        AgentPopoverInfo::default()
    }

    /// Returns the desktop About, Updates & What's New dialog snapshot.
    fn about_updates_snapshot(&self, _cx: &App) -> AboutUpdatesSnapshot {
        AboutUpdatesSnapshot::default()
    }

    /// Persists a new desktop update mode (`Automatic` / `NotifyOnly` / `Off`).
    fn set_update_mode(&mut self, _mode: UpdateMode, _cx: &mut Context<Self>) {}

    /// Triggers an on-demand signed desktop update check.
    fn check_for_updates_now(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Downloads and stages the currently available desktop update.
    fn download_available_update(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Applies the staged `.new.noindex` update and restarts the desktop application.
    fn restart_to_apply_update(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Marks the current version's What's New release notes as presented.
    fn mark_whats_new_presented(&mut self, _cx: &mut Context<Self>) {}

    /// Carries out an action of the desktop account control: sign in, end an open sign-in, sign
    /// in with a pasted code, or sign out.
    fn account_action(
        &mut self,
        _action: AccountAction,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// Carries out an action of the avatar stack: a jump to a person, or follow mode.
    fn presence_action(
        &mut self,
        _action: PresenceAction,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// Returns `true` once on the first window after a desktop upgrade so What's New opens
    /// automatically once per upgrade (never on a fresh install).
    fn take_pending_whats_new(&mut self, _cx: &mut Context<Self>) -> bool {
        false
    }
}

/// Reads the view's state for the chrome.
type StateReader = Rc<dyn Fn(&App) -> ChromeState>;
/// Says whether the view or its host supports a command.
type SupportTest = Rc<dyn Fn(&Command, &App) -> bool>;
/// Runs a command on the view or hands it to the host; gives what an editor command did.
type CommandRunner = Rc<dyn Fn(Command, &mut Window, &mut App) -> Option<CommandOutcome>>;
/// Forgets the view's last refusal.
type RefusalClearer = Rc<dyn Fn(&mut Window, &mut App)>;
/// Asks the host to start a rename in its own title field.
type RenameStarter = Rc<dyn Fn(&mut Window, &mut App)>;
/// Toggles local AutoSave on the host.
type AutoSaveSetter = Rc<dyn Fn(bool, &mut Window, &mut App)>;
/// Evaluates a window close request initiated from chrome controls.
type CloseRequester = Rc<dyn Fn(&mut Window, &mut App) -> bool>;
/// Reads the host's recent local documents list.
type RecentReader = Rc<dyn Fn(&App) -> Vec<RecentDocument>>;
/// Opens a recent local document by path.
type RecentOpener = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// Removes a recent local document from history (never from disk).
type RecentRemover = Rc<dyn Fn(&str, &mut App)>;
/// Clears all recent local document entries from history (never from disk).
type RecentClearer = Rc<dyn Fn(&mut App)>;
/// Lists a folder for the in-app Files explorer.
type FolderLister = Rc<dyn Fn(Option<&str>, &App) -> FolderListing>;
/// Reads live Connect Agent popover data from the host.
type AgentInfoReader = Rc<dyn Fn(&App) -> AgentPopoverInfo>;
/// Reads the desktop About & Updates snapshot from the host.
type AboutUpdatesReader = Rc<dyn Fn(&App) -> AboutUpdatesSnapshot>;
/// Persists a new desktop update mode.
type UpdateModeSetter = Rc<dyn Fn(UpdateMode, &mut App)>;
/// Triggers an on-demand desktop update check.
type UpdateCheckTrigger = Rc<dyn Fn(&mut Window, &mut App)>;
/// Triggers downloading and staging an available desktop update.
type UpdateDownloadTrigger = Rc<dyn Fn(&mut Window, &mut App)>;
/// Triggers committing a staged update and restarting the desktop app.
type UpdateRestartTrigger = Rc<dyn Fn(&mut Window, &mut App)>;
/// Marks What's New as presented for the current version.
type WhatsNewPresenter = Rc<dyn Fn(&mut App)>;
/// Consumes any one-shot post-upgrade What's New trigger.
type PendingWhatsNewTaker = Rc<dyn Fn(&mut App) -> bool>;
/// Carries out an action of the desktop account control.
type AccountActionRunner = Rc<dyn Fn(AccountAction, &mut Window, &mut App)>;
type PresenceActionRunner = Rc<dyn Fn(PresenceAction, &mut Window, &mut App)>;

/// The document view behind one type-free handle.
#[derive(Clone)]
struct Target {
    view: AnyView,
    focus: FocusHandle,
    state: StateReader,
    supports: SupportTest,
    run: CommandRunner,
    clear_refusal: RefusalClearer,
    start_rename: RenameStarter,
    set_auto_save: AutoSaveSetter,
    request_close: CloseRequester,
    recent_documents: RecentReader,
    open_recent: RecentOpener,
    remove_recent: RecentRemover,
    clear_recent: RecentClearer,
    list_folder: FolderLister,
    agent_popover_info: AgentInfoReader,
    about_updates_snapshot: AboutUpdatesReader,
    set_update_mode: UpdateModeSetter,
    check_for_updates: UpdateCheckTrigger,
    download_update: UpdateDownloadTrigger,
    restart_to_update: UpdateRestartTrigger,
    mark_whats_new_presented: WhatsNewPresenter,
    take_pending_whats_new: PendingWhatsNewTaker,
    account_action: AccountActionRunner,
    presence_action: PresenceActionRunner,
    /// What the chrome draws and offers, which stays as it was when the window opened.
    config: Rc<ChromeConfig>,
}

impl Target {
    fn new<T: ChromeTarget>(entity: Entity<T>, cx: &App) -> Target {
        let focus = entity.read(cx).focus_handle(cx);
        let config = Rc::new(entity.read(cx).chrome_config().clone());
        let state = {
            let entity = entity.clone();
            Rc::new(move |cx: &App| entity.read(cx).chrome_state(cx))
        };
        let supports = {
            let entity = entity.clone();
            Rc::new(move |command: &Command, cx: &App| {
                let target = entity.read(cx);
                match command {
                    Command::Editor(command) => target.supports(command),
                    Command::Paste(_) => true,
                    Command::Host(action) => target.host_capabilities().supports(action.kind()),
                    // The page's items are the page's own; the configuration lists them.
                    Command::Custom(_) => true,
                    Command::Quit => !browser_keys::KeyHost::current(cx).browser,
                }
            })
        };
        let run = {
            let entity = entity.clone();
            Rc::new(move |command: Command, window: &mut Window, cx: &mut App| {
                if command == Command::Quit {
                    cx.dispatch_action(&Quit);
                    return None;
                }
                entity.update(cx, |target, cx| match command {
                    Command::Editor(command) => target.dispatch(command, window, cx).ok(),
                    Command::Paste(kind) => {
                        target.paste(kind, window, cx);
                        None
                    }
                    Command::Host(action) => {
                        target.host_action(action, window, cx);
                        None
                    }
                    Command::Custom(id) => {
                        target.run_custom(id, window, cx);
                        None
                    }
                    Command::Quit => unreachable!("handled before entity update"),
                })
            })
        };
        let clear_refusal = {
            let entity = entity.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |target, cx| target.clear_refusal(window, cx));
            })
        };
        let start_rename = {
            let entity = entity.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |target, cx| target.start_rename(window, cx));
            })
        };
        let set_auto_save = {
            let entity = entity.clone();
            Rc::new(move |enabled: bool, window: &mut Window, cx: &mut App| {
                entity.update(cx, |target, cx| target.set_auto_save(enabled, window, cx));
            })
        };
        let request_close = {
            let entity = entity.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |target, cx| target.request_close(window, cx))
            })
        };
        let recent_documents = {
            let entity = entity.clone();
            Rc::new(move |cx: &App| entity.read(cx).recent_documents())
        };
        let open_recent = {
            let entity = entity.clone();
            Rc::new(move |path: &str, window: &mut Window, cx: &mut App| {
                entity.update(cx, |target, cx| {
                    target.open_recent_document(path, window, cx)
                });
            })
        };
        let remove_recent = {
            let entity = entity.clone();
            Rc::new(move |path: &str, cx: &mut App| {
                entity.update(cx, |target, cx| target.remove_recent_document(path, cx));
            })
        };
        let clear_recent = {
            let entity = entity.clone();
            Rc::new(move |cx: &mut App| {
                entity.update(cx, |target, cx| target.clear_recent_documents(cx));
            })
        };
        let list_folder = {
            let entity = entity.clone();
            Rc::new(move |folder: Option<&str>, cx: &App| entity.read(cx).list_folder(folder))
        };
        let agent_popover_info = {
            let entity = entity.clone();
            Rc::new(move |cx: &App| entity.read(cx).agent_popover_info(cx))
        };
        let about_updates_snapshot = {
            let entity = entity.clone();
            Rc::new(move |cx: &App| entity.read(cx).about_updates_snapshot(cx))
        };
        let set_update_mode = {
            let entity = entity.clone();
            Rc::new(move |mode: UpdateMode, cx: &mut App| {
                entity.update(cx, |target, cx| target.set_update_mode(mode, cx));
            })
        };
        let check_for_updates = {
            let entity = entity.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |target, cx| target.check_for_updates_now(window, cx));
            })
        };
        let download_update = {
            let entity = entity.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |target, cx| {
                    target.download_available_update(window, cx)
                });
            })
        };
        let restart_to_update = {
            let entity = entity.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |target, cx| target.restart_to_apply_update(window, cx));
            })
        };
        let mark_whats_new_presented = {
            let entity = entity.clone();
            Rc::new(move |cx: &mut App| {
                entity.update(cx, |target, cx| target.mark_whats_new_presented(cx));
            })
        };
        let take_pending_whats_new = {
            let entity = entity.clone();
            Rc::new(move |cx: &mut App| {
                entity.update(cx, |target, cx| target.take_pending_whats_new(cx))
            })
        };
        let account_action = {
            let entity = entity.clone();
            Rc::new(
                move |action: AccountAction, window: &mut Window, cx: &mut App| {
                    entity.update(cx, |target, cx| target.account_action(action, window, cx));
                },
            )
        };
        let presence_action = {
            let entity = entity.clone();
            Rc::new(
                move |action: PresenceAction, window: &mut Window, cx: &mut App| {
                    entity.update(cx, |target, cx| target.presence_action(action, window, cx));
                },
            )
        };
        Target {
            view: entity.into(),
            focus,
            state,
            supports,
            run,
            clear_refusal,
            start_rename,
            set_auto_save,
            request_close,
            recent_documents,
            open_recent,
            remove_recent,
            clear_recent,
            list_folder,
            agent_popover_info,
            about_updates_snapshot,
            set_update_mode,
            check_for_updates,
            download_update,
            restart_to_update,
            mark_whats_new_presented,
            take_pending_whats_new,
            account_action,
            presence_action,
            config,
        }
    }
}

/// Whether a command still runs while a text field of the chrome has the focus. The others are
/// edits of the document, which the field's own keys must not reach.
fn runs_from_a_field(command: &Command) -> bool {
    match command {
        Command::Host(_) | Command::Custom(_) | Command::Quit => true,
        Command::Paste(_) => false,
        Command::Editor(command) => matches!(
            command,
            EditorCommand::SaveNow
                | EditorCommand::ToggleRuler
                | EditorCommand::ToggleFormattingMarks
                | EditorCommand::ToggleCompactChrome
                | EditorCommand::SetZoom(_)
                | EditorCommand::ZoomIn
                | EditorCommand::ZoomOut
                | EditorCommand::GoToPage(_)
                | EditorCommand::SetTheme(_)
                | EditorCommand::SetMeasurementUnit(_)
                | EditorCommand::OpenFind
                | EditorCommand::OpenReplace
                | EditorCommand::OpenMenuSearch
                | EditorCommand::OpenShortcuts
        ),
    }
}

/// Marks an app whose key bindings for the chrome are in place.
struct KeysBound;

impl Global for KeysBound {}

/// Shared open/focus state for top-right anchored chrome popovers (Files, Connect Agent).
pub(super) struct PopoverFocus {
    pub(super) open: bool,
    pub(super) focus: FocusHandle,
}

impl PopoverFocus {
    pub(super) fn new(cx: &mut Context<EditorShell>) -> Self {
        Self {
            open: false,
            focus: cx.focus_handle(),
        }
    }

    pub(super) const fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && self.focus.contains_focused(window, cx)
    }
}

/// The editor's window: the chrome's rows around the document view.
pub struct EditorShell {
    target: Target,
    /// The theme choice that the window's colors follow now.
    theme: ThemeMode,
    /// The dialog or popover that the chrome has opened, as the view's state last said.
    dialog: Option<UiDialog>,
    header: header::HeaderState,
    menu_bar: menus::MenuBarState,
    toolbar: toolbar::ToolbarState,
    rulers: rulers::RulerState,
    find_bar: find_bar::FindBarState,
    link_popover: link_popover::LinkPopoverState,
    review_panel: review_panel::ReviewPanelState,
    table_picker: Entity<table_picker::TablePicker>,
    dialogs: dialogs::DialogsState,
    documents_panel: documents_panel::DocumentsPanelState,
    connect_agent_popover: connect_agent_popover::ConnectAgentPopoverState,
    about_dialog: about_dialog::AboutDialogState,
    account_popover: account_popover::AccountPopoverState,
    toast: toast::ToastState,
    bars: cached_bars::CachedBars,
    /// State computed in `target_changed` and consumed once by the immediately following `render`
    /// so keystrokes do not recompute `ChromeState` twice per frame.
    cached_state: Option<ChromeState>,
    /// State of the current `EditorShell::render` pass so cached chrome bars that miss their
    /// cache during prepaint reuse the exact same `ChromeState` without recomputing it.
    last_state: Option<ChromeState>,
}

impl EditorShell {
    /// Puts the chrome around a document view and applies the view's theme choice. The keys of
    /// the commands come from [`bind_keys`].
    pub fn new<T: ChromeTarget>(
        target: Entity<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EditorShell {
        let target_handle = Target::new(target.clone(), cx);
        let state = (target_handle.state)(cx);
        cx.observe_in(&target, window, |this: &mut EditorShell, _, window, cx| {
            this.target_changed(window, cx);
        })
        .detach();
        cx.observe_window_appearance(window, |this: &mut EditorShell, window, cx| {
            if this.theme == ThemeMode::System {
                theme::apply(ThemeMode::System, window.appearance(), cx);
                this.bars.notify_all(cx);
                cx.notify();
            }
        })
        .detach();
        theme::apply(state.view.theme, window.appearance(), cx);
        let header = header::HeaderState::new(&state, window, cx);
        let toolbar = toolbar::ToolbarState::new(&state, window, cx);
        let find_bar = find_bar::FindBarState::new(window, cx);
        let link_popover = link_popover::LinkPopoverState::new(window, cx);
        let review_panel = review_panel::ReviewPanelState::new(window, cx);
        let shell_weak = cx.entity().downgrade();
        let table_picker = cx.new(|cx| table_picker::TablePicker::new(shell_weak.clone(), cx));
        let dialogs = dialogs::DialogsState::new(window, cx);
        let documents_panel = documents_panel::DocumentsPanelState::new(cx);
        let connect_agent_popover = connect_agent_popover::ConnectAgentPopoverState::new(cx);
        let about_dialog = about_dialog::AboutDialogState::new(cx);
        let account_popover = account_popover::AccountPopoverState::new(window, cx);
        let toolbar_top_margin = toolbar_top_margin_for(&target_handle.config, &state);
        let bars = cached_bars::CachedBars::new(shell_weak, &state, toolbar_top_margin, cx);
        let mut shell = EditorShell {
            target: target_handle,
            theme: state.view.theme,
            dialog: None,
            header,
            menu_bar: menus::MenuBarState::default(),
            toolbar,
            rulers: rulers::RulerState::default(),
            find_bar,
            link_popover,
            review_panel,
            table_picker,
            dialogs,
            documents_panel,
            connect_agent_popover,
            about_dialog,
            account_popover,
            toast: toast::ToastState::default(),
            bars,
            cached_state: None,
            last_state: Some(state.clone()),
        };
        shell.dialog_changed(&state, window, cx);
        shell.toast.skip_account_notices(state.account.as_ref());
        shell.toast_changed(&state, window, cx);
        shell.account_changed(state.account.as_ref(), window, cx);
        if shell.target.config.in_app_about_and_updates && (shell.target.take_pending_whats_new)(cx)
        {
            shell.open_about_dialog(AboutDialogView::WhatsNew, window, cx);
        }
        shell
    }

    /// Refreshes cached chrome text and closes stale menus after the active UI locale changes.
    pub fn refresh_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_bar.close();
        self.find_bar.refresh_locale(window, cx);
        self.link_popover.refresh_locale(window, cx);
        self.review_panel.refresh_locale(window, cx);
        self.dialogs.refresh_locale(window, cx);
        self.account_popover.refresh_locale(window, cx);
        self.bars.notify_all(cx);
        cx.notify();
    }

    /// The state of the document view.
    pub fn state(&self, cx: &App) -> ChromeState {
        (self.target.state)(cx)
    }

    /// The state of the current frame, reusing the `ChromeState` captured in `EditorShell::render`.
    pub(super) fn frame_state(&self, cx: &App) -> ChromeState {
        self.last_state.clone().unwrap_or_else(|| self.state(cx))
    }

    /// Whether the chrome offers a command: the chrome or the view carries it out, the host
    /// supports it, and the page does not hide it.
    pub fn available(&self, command: &Command, cx: &App) -> bool {
        available(&self.target, command, cx)
    }

    /// What the chrome draws and offers.
    pub fn config(&self) -> &ChromeConfig {
        &self.target.config
    }

    /// Whether the chrome draws the header's area above the toolbar: always `true` for the
    /// unified desktop title bar (which never collapses), otherwise when the classic header or
    /// menu bar is drawn and compact chrome is off.
    fn draws_header_area(&self, state: &ChromeState) -> bool {
        draws_header_area_for(&self.target.config, state)
    }

    /// Total outer height of the header bar area in logical pixels.
    fn header_height(&self, state: &ChromeState) -> f32 {
        header_height_for(&self.target.config, state)
    }

    /// Top margin above the toolbar pill in logical pixels.
    pub(super) fn toolbar_top_margin(&self, state: &ChromeState) -> f32 {
        toolbar_top_margin_for(&self.target.config, state)
    }

    /// Toggles local AutoSave via the host target.
    pub(super) fn set_auto_save(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        (self.target.set_auto_save)(enabled, window, cx);
        self.bars.notify_header(cx);
        cx.notify();
    }

    /// Opens a recent local document by path and closes the Documents panel if open.
    pub(super) fn open_recent_document(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_documents_panel(window, cx);
        (self.target.open_recent)(path, window, cx);
        cx.notify();
    }

    /// Removes `path` from the host's recent-files list (never deleting disk files) and refreshes
    /// the Documents panel if open.
    pub(super) fn remove_recent_document(&mut self, path: &str, cx: &mut Context<Self>) {
        (self.target.remove_recent)(path, cx);
        self.refresh_documents_panel(cx);
    }

    /// Clears the host's recent-files list (never deleting disk files) and refreshes the Documents
    /// panel if open.
    pub(super) fn clear_recent_documents(&mut self, cx: &mut Context<Self>) {
        (self.target.clear_recent)(cx);
        self.refresh_documents_panel(cx);
    }

    /// The command whose id is `id`: a row of the command table, or the page's own menu item.
    pub fn command_with_id(&self, id: &str) -> Option<Command> {
        command_table::row_with_id(id)
            .map(|row| row.command.clone())
            .or_else(|| {
                self.target
                    .config
                    .custom_item(id)
                    .map(|item| Command::Custom(item.id.clone()))
            })
    }

    /// Runs a command of a menu, the toolbar or a key, if the chrome offers it.
    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.run_for_outcome(command, window, cx);
    }

    /// Runs a command of the editor, if the chrome offers it, and gives what it did: nothing when
    /// the chrome does not offer it or the document refused it.
    fn run_editor(
        &mut self,
        command: EditorCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CommandOutcome> {
        self.run_for_outcome(Command::Editor(command), window, cx)
    }

    fn run_for_outcome(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CommandOutcome> {
        if !self.available(&command, cx) {
            return None;
        }
        self.close_toolbar_popups(cx);
        if self.toolbar.remember(&command) {
            self.bars.notify_toolbar(cx);
        }
        match command {
            Command::Editor(EditorCommand::FocusTitle) => {
                let show = Command::Editor(EditorCommand::ToggleCompactChrome);
                if !self.target.config.unified_titlebar
                    && self.state(cx).view.compact_chrome
                    && self.available(&show, cx)
                {
                    (self.target.run)(show, window, cx);
                }
                self.rename(window, cx);
                self.bars.notify_header(cx);
                cx.notify();
                None
            }
            Command::Host(HostAction::OpenDocumentList)
                if self.target.config.in_app_documents_panel =>
            {
                if self.documents_panel.popover().is_open() {
                    self.close_documents_panel(window, cx);
                } else {
                    self.open_documents_panel(window, cx);
                }
                None
            }
            Command::Host(HostAction::ConnectAgent)
                if self.target.config.in_app_connect_agent_popover =>
            {
                if self.connect_agent_popover.popover().is_open() {
                    self.close_connect_agent_popover(window, cx);
                } else {
                    self.open_connect_agent_popover(window, cx);
                }
                None
            }
            Command::Host(HostAction::About) if self.target.config.in_app_about_and_updates => {
                self.open_about_dialog(AboutDialogView::About, window, cx);
                None
            }
            Command::Custom(id)
                if self.target.config.in_app_about_and_updates
                    && id.as_ref() == CHECK_FOR_UPDATES_ITEM_ID =>
            {
                self.open_about_dialog(AboutDialogView::About, window, cx);
                (self.target.check_for_updates)(window, cx);
                None
            }
            Command::Custom(id)
                if self.target.config.in_app_about_and_updates
                    && id.as_ref() == WHATS_NEW_ITEM_ID =>
            {
                self.open_about_dialog(AboutDialogView::WhatsNew, window, cx);
                None
            }
            command => (self.target.run)(command, window, cx),
        }
    }

    /// Starts a rename: in the header's title field, or in the host's own title field when the
    /// chrome draws no header.
    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.target.config.header {
            self.focus_title(window, cx);
        } else {
            (self.target.start_rename)(window, cx);
        }
    }

    /// Closes the open dialog or popover and gives the focus back to the document.
    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_editor(EditorCommand::CloseDialog, window, cx);
        self.focus_document(window, cx);
    }

    /// Gives the focus back to the document view.
    pub fn focus_document(&self, window: &mut Window, cx: &mut App) {
        self.target.focus.focus(window, cx);
    }

    fn target_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state(cx);
        self.header.sync(&state, window, cx);
        self.toolbar.sync(&state, window, cx);
        if state.view.theme != self.theme {
            self.theme = state.view.theme;
            theme::apply(self.theme, window.appearance(), cx);
            self.bars.notify_all(cx);
        }
        if state.view.compact_chrome {
            self.menu_bar.close();
        }
        let toolbar_top_margin = self.toolbar_top_margin(&state);
        let header_active = self.menu_bar.open().is_some() || self.header.has_focus(window, cx);
        let toolbar_active = self.toolbar_popover_open()
            || self.overflow_open()
            || self.toolbar.field_has_focus(window, cx);
        let ruler_active = self.tab_menu_open() || self.hovered_ruler_handle().is_some();
        self.bars.sync(
            &state,
            toolbar_top_margin,
            (header_active, toolbar_active, ruler_active),
            cx,
        );
        let dialog_changed = state.view.active_dialog != self.dialog;
        self.dialog_changed(&state, window, cx);
        self.toast_changed(&state, window, cx);
        self.account_changed(state.account.as_ref(), window, cx);
        self.cached_state = (!dialog_changed).then_some(state);
        cx.notify();
    }

    /// Opens the part of the chrome for a dialog that the view opened, and gives the focus back
    /// to the document when the view closed it, but for Rename, which leaves the focus in a
    /// title field.
    fn dialog_changed(&mut self, state: &ChromeState, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = state.view.active_dialog;
        if dialog == self.dialog {
            return;
        }
        let before = std::mem::replace(&mut self.dialog, dialog);
        self.menu_bar.close();
        match dialog {
            Some(UiDialog::FocusTitle) => {
                self.run_editor(EditorCommand::CloseDialog, window, cx);
                self.rename(window, cx);
            }
            Some(UiDialog::Find | UiDialog::FindAndReplace) => {
                let was_find = matches!(before, Some(UiDialog::Find | UiDialog::FindAndReplace));
                self.open_find_bar(
                    state,
                    dialog == Some(UiDialog::FindAndReplace),
                    was_find,
                    window,
                    cx,
                );
            }
            Some(UiDialog::LinkPopover) => self.open_link_popover(state, window, cx),
            Some(UiDialog::CommentDraft) => self.open_comment_draft(window, cx),
            Some(UiDialog::InsertTable) => self.open_table_picker(window, cx),
            Some(dialog) => self.open_dialog(dialog, state, window, cx),
            // Rename has put the focus in a title field, the header's or the host's, and the
            // other dialogs give it back to the document when they close.
            None => {
                if before.is_some_and(|dialog| dialog != UiDialog::FocusTitle)
                    && !self.header.has_focus(window, cx)
                {
                    self.focus_document(window, cx);
                }
            }
        }
    }

    fn on_run_command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        if dialogs::is_modal(self.dialog)
            || self.documents_panel.popover().is_open()
            || self.connect_agent_popover.popover().is_open()
            || self.about_dialog.popover().is_open()
            || self.account_popover.popover().is_open()
        {
            cx.propagate();
            return;
        }
        if self.field_has_focus(window, cx) && !runs_from_a_field(&action.0) {
            cx.propagate();
            return;
        }
        self.run(action.0.clone(), window, cx);
    }

    fn on_open_recent_file(
        &mut self,
        action: &OpenRecentFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if dialogs::is_modal(self.dialog) {
            cx.propagate();
            return;
        }
        self.open_recent_document(action.0.as_ref(), window, cx);
    }

    fn on_clear_recent_files(
        &mut self,
        _: &ClearRecentFiles,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if dialogs::is_modal(self.dialog) {
            cx.propagate();
            return;
        }
        self.clear_recent_documents(cx);
    }

    fn on_open_menu(&mut self, action: &OpenMenu, window: &mut Window, cx: &mut Context<Self>) {
        if !self.target.config.menu_bar
            || self.state(cx).view.compact_chrome
            || dialogs::is_modal(self.dialog)
            || self.documents_panel.popover().is_open()
            || self.connect_agent_popover.popover().is_open()
            || self.about_dialog.popover().is_open()
            || self.account_popover.popover().is_open()
        {
            return;
        }
        self.open_menu(action.0, window, cx);
    }

    /// Whether one of the chrome's text fields has the focus.
    fn field_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.header.has_focus(window, cx)
            || self.toolbar.field_has_focus(window, cx)
            || self.find_bar.has_focus(window, cx)
            || self.link_popover.has_focus(window, cx)
            || self.review_panel.has_focus(window, cx)
            || self.dialogs.has_focus(window, cx)
            || self.documents_panel.popover().has_focus(window, cx)
            || self.connect_agent_popover.popover().has_focus(window, cx)
            || self.about_dialog.popover().has_focus(window, cx)
            || self.account_popover.popover().has_focus(window, cx)
    }
}

impl Focusable for EditorShell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.target.focus.clone()
    }
}

impl Render for EditorShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.cached_state.take().unwrap_or_else(|| self.state(cx));
        self.last_state = Some(state.clone());
        let config = self.target.config.clone();
        let palette = ChromeTheme::palette(cx);
        let draws_header = self.draws_header_area(&state);
        let mut root = div()
            .id("editor-shell")
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::on_run_command))
            .on_action(cx.listener(Self::on_open_recent_file))
            .on_action(cx.listener(Self::on_clear_recent_files))
            .on_action(cx.listener(Self::on_open_menu))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(if config.paper_only {
                gpui::rgb(0x00ff_ffff).into()
            } else {
                palette.background.hsla()
            })
            .font_family(cx.theme().font_family.clone())
            .text_color(palette.foreground.hsla())
            .text_size(gpui::px(theme::size::TEXT));
        root.text_style().font_fallbacks = Some(theme::ui_font_fallbacks_for(cx));
        if !config.paper_only && draws_header {
            root = root.child(self.bars.header_element(self.header_height(&state)));
        }
        if !config.paper_only && config.toolbar {
            root = root.child(self.bars.toolbar_element(self.toolbar_top_margin(&state)));
        }
        let rulers = !config.paper_only && config.ruler && state.view.show_ruler;
        if rulers {
            root = root.child(self.bars.h_ruler_element());
        }
        let mut body = div().flex().flex_row().flex_1().min_h_0().relative();
        if rulers {
            body = body.child(self.bars.v_ruler_element());
        }
        let dialog = self.dialog;
        let mut canvas = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .child(self.target.view.clone())
            .children(self.render_ruler_guide(&state, cx));
        if !config.paper_only {
            if state.view.show_word_count_pill {
                canvas = canvas.child(self.render_word_count_pill(&state, cx));
            }
            canvas = canvas.children(self.render_page_zoom_pill(&state, cx));
        }
        match dialog {
            Some(UiDialog::Find) => canvas = canvas.child(self.render_find_bar(&state, false, cx)),
            Some(UiDialog::FindAndReplace) => {
                canvas = canvas.child(self.render_find_bar(&state, true, cx));
            }
            Some(UiDialog::LinkPopover) => {
                canvas = canvas.child(self.render_link_popover(&state, cx));
            }
            Some(UiDialog::InsertTable) => {
                canvas = canvas.child(self.render_table_picker_flyout(&state, cx));
            }
            None => canvas = canvas.children(self.render_link_chip(&state, cx)),
            Some(_) => {}
        }
        canvas = canvas.children(self.render_toast(cx));
        let panel = if config.paper_only {
            None
        } else {
            self.render_review_panel(&state, window, cx)
        };
        root = root.child(body.child(canvas).children(panel));
        if let Some(dialog) = dialog.filter(|dialog| dialogs::is_modal(Some(*dialog))) {
            root = root.child(self.render_dialog(dialog, &state, window, cx));
        }
        if self.documents_panel.popover().is_open() {
            root = root.child(self.render_documents_panel(cx));
        }
        if self.connect_agent_popover.popover().is_open() {
            root = root.child(self.render_connect_agent_popover(window, cx));
        }
        if self.about_dialog.popover().is_open() {
            root = root.child(self.render_about_dialog(window, cx));
        }
        if self.account_popover.popover().is_open() {
            root = root.child(self.render_account_popover(state.account.as_ref(), cx));
        }
        root
    }
}

/// Whether the chrome draws the header area above the toolbar for `config` and `state`.
fn draws_header_area_for(config: &ChromeConfig, state: &ChromeState) -> bool {
    if config.unified_titlebar {
        true
    } else {
        !state.view.compact_chrome && (config.header || config.menu_bar)
    }
}

/// Outer height of the header area in logical pixels for `config` and `state`.
fn header_height_for(config: &ChromeConfig, state: &ChromeState) -> f32 {
    if config.unified_titlebar {
        let menu = if config.menu_bar && !state.view.compact_chrome {
            theme::size::MENU_ROW
        } else {
            0.0
        };
        theme::size::UNIFIED_TITLEBAR + menu
    } else {
        theme::size::HEADER
    }
}

/// Top margin above the toolbar pill in logical pixels for `config` and `state`.
fn toolbar_top_margin_for(config: &ChromeConfig, state: &ChromeState) -> f32 {
    if config.unified_titlebar {
        if config.menu_bar && !state.view.compact_chrome {
            theme::size::UNIFIED_MENU_GAP
        } else {
            toolbar::SPACE_ABOVE_ALONE
        }
    } else if draws_header_area_for(config, state) {
        0.0
    } else {
        toolbar::SPACE_ABOVE_ALONE
    }
}

/// A raised surface over the document view: the find bar, the link popover and chip, the toast
/// and the dialogs.
fn surface(cx: &App) -> gpui::Div {
    let palette = ChromeTheme::palette(cx);
    div()
        .bg(palette.popover.hsla())
        .border_1()
        .border_color(palette.border.hsla())
        .rounded(px(theme::size::RADIUS))
        .shadow_lg()
}

/// A control with a name that the tests find it by.
fn tagged(selector: &'static str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex_none()
        .debug_selector(move || selector.to_owned())
        .child(control)
}

/// A small ghost button with an icon and a tooltip, drawn quieter when it is off.
fn icon_button(
    id: &'static str,
    icon: icons::Icon,
    tooltip: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Button {
    let palette = ChromeTheme::palette(cx);
    let color = if on {
        palette.foreground.hsla()
    } else {
        palette.muted_foreground.hsla().opacity(0.6)
    };
    Button::new(id)
        .ghost()
        .p_0()
        .h(px(theme::size::BUTTON))
        .w(px(theme::size::BUTTON))
        .tooltip(tooltip.into())
        .disabled(!on)
        .child(icon.element(16.0, color))
}

/// Whether `Save to Drive` should be shown for `sync` (registered in `config` and still local).
pub(super) fn show_save_to_drive(config: &ChromeConfig, sync: &SyncStatus) -> bool {
    config.custom_item(SAVE_TO_DRIVE_ITEM_ID).is_some() && matches!(sync, SyncStatus::Local { .. })
}

/// Whether the chrome offers a command for a document view: the view or its host carries it out,
/// the part of the chrome that it shows or changes is drawn, and the page does not hide it.
fn available(target: &Target, command: &Command, cx: &App) -> bool {
    let config = &target.config;
    if config.hides(command) {
        return false;
    }
    match command {
        // Rename puts the focus in the header's title field, or without the header asks the
        // host to put it in its own.
        Command::Editor(EditorCommand::FocusTitle) => (target.supports)(
            &Command::Host(HostAction::RenameDocument {
                title: String::new(),
            }),
            cx,
        ),
        Command::Editor(EditorCommand::ToggleRuler) => {
            config.ruler && (target.supports)(command, cx)
        }
        // Hide the menus hides the header and menu bar in classic mode, or only the slim menu bar
        // row in unified desktop title bar mode (unavailable on macOS where native menus live in
        // the global OS bar and `menu_bar` is false).
        Command::Editor(EditorCommand::ToggleCompactChrome) => {
            let collapsible = if config.unified_titlebar {
                config.menu_bar
            } else {
                config.header || config.menu_bar
            };
            collapsible && (target.supports)(command, cx)
        }
        Command::Custom(id) => {
            config.custom_item(id).is_some()
                && (id.as_ref() != SAVE_TO_DRIVE_ITEM_ID
                    || matches!((target.state)(cx).sync, SyncStatus::Local { .. }))
        }
        Command::Quit => {
            !browser_keys::KeyHost::current(cx).browser && (target.supports)(command, cx)
        }
        Command::Editor(_) | Command::Paste(_) | Command::Host(_) => (target.supports)(command, cx),
    }
}

/// The single place in the crate allowed to call `App::bind_keys` and `App::set_menus`: every
/// key binding and native menu item comes from [`command_table`] and [`native_menus`].
#[allow(clippy::disallowed_methods)]
fn install_keys_and_menus(
    bindings: Vec<KeyBinding>,
    native_menus: Option<Vec<gpui::Menu>>,
    cx: &mut App,
) {
    if !bindings.is_empty() {
        cx.bind_keys(bindings);
    }
    if let Some(menus) = native_menus {
        cx.set_menus(menus);
    }
}

/// Binds the keys of the commands that the chrome offers for a document view (plus dialog/overlay
/// navigation keys via `KeyBinding::load`) once for each app, and installs the native macOS menu
/// bar from the command table on macOS desktop.
pub fn bind_keys<T: ChromeTarget>(target: &Entity<T>, cx: &mut App) -> anyhow::Result<()> {
    if cx.has_global::<KeysBound>() {
        return Ok(());
    }
    let handle = Target::new(target.clone(), cx);
    let host = browser_keys::KeyHost::current(cx);
    let mut bindings = command_table::key_bindings(
        &|command| available(&handle, command, cx),
        &handle.config,
        host,
        cx,
    )?;
    bindings.extend(command_table::context_key_bindings(cx)?);
    let recent = (handle.recent_documents)(cx);
    let macos_menus = (host.is_mac() && !host.browser).then(|| {
        native_menus::build_macos_menus_with_recent(
            &|command| available(&handle, command, cx),
            &handle.config,
            host,
            &recent,
            cx,
        )
    });
    install_keys_and_menus(bindings, macos_menus, cx);
    cx.set_global(KeysBound);
    Ok(())
}

/// Schedules a rebuild of the native macOS application menu bar (for example after
/// `File -> Open Recent` changes or a document rename) on the next foreground turn so any active
/// `Entity<T>` update lease is already released. No-op on non-macOS and browser targets.
///
/// The synchronous rebuild (`refresh_native_menus_now`) is intentionally module-private so callers
/// inside an `Entity<T>` update can never trigger a GPUI double-lease panic on `Target::new`.
pub fn schedule_refresh_native_menus<T: ChromeTarget>(cx: &mut Context<T>) {
    let weak = cx.weak_entity();
    cx.spawn(async move |_, cx| {
        cx.update(|cx| {
            if let Some(entity) = weak.upgrade() {
                refresh_native_menus_now(&entity, cx);
            }
        });
    })
    .detach();
}

/// Synchronously rebuilds the native macOS application menu bar through the single
/// [`install_keys_and_menus`] entry point. Private to this module so it is only ever invoked
/// outside an active `Entity<T>` update via [`schedule_refresh_native_menus`].
fn refresh_native_menus_now<T: ChromeTarget>(target: &Entity<T>, cx: &mut App) {
    let host = browser_keys::KeyHost::current(cx);
    if !host.is_mac() || host.browser || !cx.has_global::<KeysBound>() {
        return;
    }
    let handle = Target::new(target.clone(), cx);
    let recent = (handle.recent_documents)(cx);
    let menus = native_menus::build_macos_menus_with_recent(
        &|command| available(&handle, command, cx),
        &handle.config,
        host,
        &recent,
        cx,
    );
    install_keys_and_menus(Vec::new(), Some(menus), cx);
}

#[cfg(test)]
pub(super) fn test_chrome_state(title: &str, path: Option<&str>) -> ChromeState {
    use command::{Margins, Rgb, Twips};

    ChromeState {
        title: title.to_owned().into(),
        sync: SyncStatus::Local {
            path: path.map(str::to_owned),
            modified: false,
        },
        auto_save: Some(false),
        agents: 0,
        update_pill: None,
        account: None,
        drawing_font: None,
        format: SelectionFormat::default(),
        has_selection: false,
        selection: None,
        find_seed: None,
        in_table: false,
        cell_size: None,
        can_undo: false,
        can_redo: false,
        has_copied_formatting: false,
        view: EditorViewState::default(),
        fonts: FontChoices::default(),
        theme_colors: ThemeColors([Rgb(0); 10]),
        ruler: RulerGeometry {
            unit: crate::contract::MeasurementUnit::Inches,
            page_left: 0.0,
            page_top: 0.0,
            scale: 96.0 / 1440.0,
            page_width: Twips(12240),
            page_height: Twips(15840),
            margins: Margins {
                left: Twips(1440),
                right: Twips(1440),
                top: Twips(1440),
                bottom: Twips(1440),
            },
            indents: None,
            tab_stops: Vec::new(),
        },
        page_setup: PageSetup::default(),
        find: FindStatus::default(),
        words: WordCountStatus::default(),
        pages: PageStatus::default(),
        link_text: String::new(),
        link_range: None,
        selection_bounds: None,
        link_bounds: None,
        refusal: None,
        collaborators: Vec::new(),
        following: None,
        access: EditingAccess::Edit,
        review: Rc::default(),
    }
}
