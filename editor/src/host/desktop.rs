//! The host of the desktop app: one DOCX file on disk, or a new document that has none yet, in
//! one window each.
//!
//! Durability and OS integration:
//! - **Atomic saves** ([`atomic::write_atomic`]): sibling temp file + flush + `sync_all` + atomic
//!   rename, preserving existing permissions and symlinks so crashes never corrupt a `.docx`.
//! - **Unsaved-changes close & quit guard** ([`CloseGuard`], [`request_quit`]): closing a window
//!   or quitting with unsaved edits prompts Save / Don't Save / Cancel before discarding changes,
//!   and waits for in-flight atomic saves to finish before process exit.
//! - **Persistent desktop config & recent documents** ([`config`]): theme, zoom, measurement unit,
//!   window bounds, and up to 20 recent `.docx` paths stored atomically in standard OS locations.
//! - **OS file-open & single-instance IPC** ([`ipc`]): macOS `on_open_urls` / `on_reopen` and
//!   Linux user-scoped Unix domain socket forwarding.
//! - **External file-change detection** ([`watcher`]): detects external edits (for example from
//!   CLI or MCP AI agents) on focus and periodic poll, auto-reloading cleanly when no local edits
//!   exist or prompting Reload / Keep Local when local edits conflict.
//! - **Desktop printing** ([`print`]): renders to PDF on the PDF lane into a private temp file and
//!   hands it directly to the platform viewer/print command without a shell.
//! - **Local Compare Documents (Redline)** ([`redline`]): `Tools -> Compare documents…` compares
//!   the open document against a revised `.docx` off the UI thread via `f_office::redline` and
//!   opens the resulting tracked-changes `.docx` in a new window.

pub mod account;
pub mod agent_ipc;
pub mod atomic;
pub mod auth;
pub mod config;
pub mod dialog;
pub mod drive;
pub mod drive_window;
pub mod http;
pub mod ipc;
pub mod keychain;
pub mod live_room;
pub mod local_socket;
pub mod platform;
pub mod print;
pub mod redline;
pub mod update_controller;
pub mod update_notes;
pub mod updater;
pub mod watcher;
pub mod websocket;

use std::future::{Future, ready};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use f_office_docx::transaction::VersionId;
use f_office_fonts::FontDb;
use gpui::{
    AnyWindowHandle, App, Context, Entity, Global, PromptLevel, SharedString, Subscription, Task,
    TaskExt as _, TitlebarOptions, WeakEntity, Window, WindowHandle, WindowOptions,
};

pub use crate::chrome::command_table::Quit;

/// Desktop operating system family used to select platform conventions (config paths, print
/// commands) from a single classification helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopOs {
    /// macOS (`"macos"`).
    MacOs,
    /// Windows (`"windows"`).
    Windows,
    /// Linux, BSD, and other Unix-like desktops.
    Unix,
}

impl DesktopOs {
    /// Classifies a `std::env::consts::OS` string into a [`DesktopOs`] family.
    #[must_use]
    pub fn from_os_str(os: &str) -> Self {
        match os {
            "macos" => Self::MacOs,
            "windows" => Self::Windows,
            _ => Self::Unix,
        }
    }

    /// Returns the desktop OS family of the current host.
    #[must_use]
    pub fn current() -> Self {
        Self::from_os_str(std::env::consts::OS)
    }
}

use self::atomic::write_atomic;
use self::config::{
    ConfigTheme, ConfigUnit, ConfigZoom, DesktopConfigStore, SavedWindowBounds,
    abbreviate_parent_dir, format_modified_time,
};
use self::drive::CloudFile;
use self::drive_window::{DriveBinding, DriveFile, SAVE_TO_DRIVE_ITEM_ID, save_to_drive_item};
use self::platform::{DesktopPlatform, SystemDesktopPlatform};
use self::redline::{
    COMPARE_DOCUMENTS_ITEM_ID, compare_documents_item, compare_docx_bytes, default_compare_author,
    redline_window_title, utc_iso8601_now,
};
use self::update_controller::{
    DesktopUpdateGlobal, ensure_update_global, notify_desktop_windows, trigger_download_available,
    trigger_update_check,
};
use self::updater::{
    CHECK_FOR_UPDATES_ITEM_ID, WHATS_NEW_ITEM_ID, check_for_updates_item, whats_new_item,
};
use self::watcher::{
    DiskWatchState, ExternalChange, ExternalChangeAction, FileFingerprint, check_disk_change,
};
use super::message::strip_docx_extension;
use super::{AppHost, HostedView, font_families, log_error, open_document, open_editor_window};
use crate::channel::Channel;
use crate::chrome::browser_keys::KeyHost;
use crate::chrome::{
    AboutUpdatesSnapshot, AccountAction, AccountState, AgentPopoverInfo, ChromeConfig,
    ConnectedAgentInfo, EditorShell, FolderCrumb, FolderEntry, FolderEntryKind, FolderListing,
    RecentDocument, UpdateMode, UpdatePillKind,
};
use crate::contract::{
    DocHost, EditingAccess, EditorCommand, HostAction, HostCapabilities, MeasurementUnit,
    SyncStatus, ThemeMode, ZoomLevel,
};
use crate::doc::DocSession;
use crate::export::{
    DocumentRevision, DocxExportJob, ExportLane, ExportOutcome, ExportTracker, PdfExportJob,
    outcome_of,
};
use crate::latency::now_ms;
use crate::presence::{LocalPresence, Role};
use crate::view::EditorView;

/// Polling cadence for detecting external edits made to the open `.docx` on disk (for example
/// by a local AI agent or CLI tool running side-by-side).
const DISK_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Debounce delay before local AutoSave writes edits atomically to disk.
const AUTOSAVE_DEBOUNCE: Duration = Duration::from_millis(1500);

/// Decision returned when the user toggles local AutoSave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoSaveToggleAction {
    /// Already in the requested state; nothing to do.
    NoOp,
    /// AutoSave is now ON for a file with an existing path; flush immediately if `flush_now`.
    Enabled { flush_now: bool },
    /// AutoSave was requested ON for an untitled document; run Save As first and enable only if
    /// Save As succeeds.
    PromptSaveAs,
    /// AutoSave is now OFF; cancel any pending debounce timer without aborting in-flight writes.
    Disabled,
}

/// Decision returned when a document edit arrives under AutoSave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoSaveEditAction {
    /// AutoSave is off, paused for a disk conflict, or the document has no path yet.
    Ignore,
    /// Start or reset the debounced autosave timer.
    ScheduleDebounce,
}

/// Decision returned when the debounced autosave timer fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoSaveTimerAction {
    /// Do not write (disabled, conflict-paused, clean, or no path).
    Skip,
    /// A save is already in flight on `file_lane`; schedule a follow-up write when it finishes.
    DeferUntilSaveFinishes,
    /// Capture the latest revision and write atomically now.
    StartSaveNow,
}

/// Pure per-window state machine for opt-in local AutoSave.
///
/// Local files always open with AutoSave OFF so opening a file never mutates it unexpectedly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoSaveState {
    enabled: bool,
    conflict_paused: bool,
    follow_up_save: bool,
}

impl AutoSaveState {
    /// Whether AutoSave is currently enabled for this window.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Whether AutoSave is temporarily paused because an external-edit conflict prompt is open.
    #[must_use]
    pub const fn is_conflict_paused(&self) -> bool {
        self.conflict_paused
    }

    /// Handles a user toggle of the AutoSave switch.
    pub fn request_toggle(
        &mut self,
        want_enabled: bool,
        has_path: bool,
        is_dirty: bool,
        save_in_flight: bool,
    ) -> AutoSaveToggleAction {
        if !want_enabled {
            if !self.enabled {
                return AutoSaveToggleAction::NoOp;
            }
            self.enabled = false;
            self.conflict_paused = false;
            self.follow_up_save = false;
            return AutoSaveToggleAction::Disabled;
        }
        if self.enabled {
            return AutoSaveToggleAction::NoOp;
        }
        if !has_path {
            return AutoSaveToggleAction::PromptSaveAs;
        }
        self.enabled = true;
        self.conflict_paused = false;
        if is_dirty {
            if save_in_flight {
                self.follow_up_save = true;
                AutoSaveToggleAction::Enabled { flush_now: false }
            } else {
                self.follow_up_save = false;
                AutoSaveToggleAction::Enabled { flush_now: true }
            }
        } else {
            self.follow_up_save = false;
            AutoSaveToggleAction::Enabled { flush_now: false }
        }
    }

    /// Records the result of a Save As dialog triggered by enabling AutoSave on an untitled doc.
    pub fn on_save_as_finished(&mut self, succeeded: bool) {
        if succeeded {
            self.enabled = true;
            self.conflict_paused = false;
            self.follow_up_save = false;
        } else {
            self.enabled = false;
            self.follow_up_save = false;
        }
    }

    /// Decides whether a document edit should start/reset the debounce timer.
    pub fn on_edit(&mut self, has_path: bool) -> AutoSaveEditAction {
        if !self.enabled || self.conflict_paused || !has_path {
            return AutoSaveEditAction::Ignore;
        }
        AutoSaveEditAction::ScheduleDebounce
    }

    /// Decides what to do when the debounce timer elapses.
    pub fn on_debounce_fired(
        &mut self,
        has_path: bool,
        is_dirty: bool,
        save_in_flight: bool,
    ) -> AutoSaveTimerAction {
        if !self.enabled || self.conflict_paused || !has_path || !is_dirty {
            return AutoSaveTimerAction::Skip;
        }
        if save_in_flight {
            self.follow_up_save = true;
            AutoSaveTimerAction::DeferUntilSaveFinishes
        } else {
            self.follow_up_save = false;
            AutoSaveTimerAction::StartSaveNow
        }
    }

    /// Clears pending follow-up state when the user triggers an immediate manual save.
    pub fn on_manual_save(&mut self) {
        self.follow_up_save = false;
    }

    /// Pauses AutoSave while an external disk-conflict prompt is open so AutoSave never silently
    /// overwrites an external agent edit.
    pub fn on_conflict_prompt_opened(&mut self) {
        self.conflict_paused = true;
        self.follow_up_save = false;
    }

    /// Resumes AutoSave after the user resolves the external disk-conflict prompt.
    pub fn on_conflict_resolved(
        &mut self,
        kept_local: bool,
        has_path: bool,
        is_dirty: bool,
    ) -> AutoSaveEditAction {
        self.conflict_paused = false;
        if kept_local && self.enabled && has_path && is_dirty {
            AutoSaveEditAction::ScheduleDebounce
        } else {
            AutoSaveEditAction::Ignore
        }
    }

    /// Called when an atomic save completes on `file_lane`; returns `true` when a trailing edit
    /// arrived during the in-flight save and must be persisted immediately.
    pub fn on_save_finished(
        &mut self,
        has_path: bool,
        still_dirty: bool,
        save_ok: bool,
        save_in_flight: bool,
    ) -> bool {
        if !still_dirty || !save_ok {
            self.follow_up_save = false;
            return false;
        }
        if self.follow_up_save
            && self.enabled
            && !self.conflict_paused
            && has_path
            && !save_in_flight
        {
            self.follow_up_save = false;
            return true;
        }
        false
    }
}

/// The number of the last new document of this run, which names it as Word does: Document1,
/// Document2 and so on.
static NEW_DOCUMENTS: AtomicUsize = AtomicUsize::new(0);

/// The variables of the system's locale that name its unit of measurement, in the order in which
/// POSIX reads them: the first that is set and not empty counts.
const LOCALE_VARIABLES: [&str; 3] = ["LC_ALL", "LC_MEASUREMENT", "LANG"];

/// The unit of the locale that the variables `variable` gives ([`LOCALE_VARIABLES`]), as
/// [`MeasurementUnit::from_locale`] reads it: inches when none is set, and for the `C` and
/// `POSIX` locales.
fn unit_of_locale_variables(variable: impl Fn(&str) -> Option<String>) -> MeasurementUnit {
    let locale = LOCALE_VARIABLES
        .iter()
        .find_map(|name| variable(name).filter(|value| !value.is_empty()))
        .unwrap_or_default();
    MeasurementUnit::from_locale(&locale)
}

/// The unit of the system's locale for measurements.
fn system_unit() -> MeasurementUnit {
    unit_of_locale_variables(|name| std::env::var(name).ok())
}

/// The variables that name the system's user, in the order in which the app reads them: Windows
/// sets the first, and the other systems the second.
const USER_VARIABLES: [&str; 2] = ["USERNAME", "USER"];

/// The name of the user that the variables `variable` gives ([`USER_VARIABLES`]): the first that
/// is set and not blank.
fn user_of_variables(variable: impl Fn(&str) -> Option<String>) -> Option<String> {
    USER_VARIABLES.iter().find_map(|name| {
        variable(name)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    })
}

/// The name of the system's user, which a person who is not signed in gives their suggestions and
/// comments, as Word gives them the system's user name until its own user name is set.
fn system_user_name() -> &'static Option<String> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| user_of_variables(|name| std::env::var(name).ok()))
}

/// Decision made when a window close is requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseDecision {
    /// No unsaved changes (or user already confirmed): allow the window to close immediately.
    AllowImmediate,
    /// Unsaved changes exist: intercept the close and present Save / Don't Save / Cancel.
    PromptUser,
    /// A confirmation prompt is already visible: keep the window open until answered.
    WaitForPrompt,
}

/// User choice in the unsaved-changes close prompt (`&["Save", "Don't Save", "Cancel"]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosePromptChoice {
    Save,
    DontSave,
    Cancel,
}

impl ClosePromptChoice {
    /// Maps a GPUI prompt button index to its semantic choice.
    #[must_use]
    pub const fn from_button_index(index: Option<usize>) -> Self {
        match index {
            Some(0) => Self::Save,
            Some(1) => Self::DontSave,
            _ => Self::Cancel,
        }
    }
}

/// Pure state machine guarding window closure against losing unsaved edits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CloseGuard {
    allow_close: bool,
    prompt_open: bool,
}

impl CloseGuard {
    /// Evaluates a close request given whether the document currently has unsaved edits.
    pub fn on_close_request(&mut self, is_dirty: bool) -> CloseDecision {
        if self.allow_close || !is_dirty {
            return CloseDecision::AllowImmediate;
        }
        if self.prompt_open {
            return CloseDecision::WaitForPrompt;
        }
        self.prompt_open = true;
        CloseDecision::PromptUser
    }

    /// Confirms closing (after a successful Save or explicit Don't Save).
    pub fn confirm_close(&mut self) {
        self.allow_close = true;
        self.prompt_open = false;
    }

    /// Cancels closing (after Cancel or a failed/cancelled Save As dialog).
    pub fn cancel_close(&mut self) {
        self.allow_close = false;
        self.prompt_open = false;
    }
}

/// The host of one desktop window.
pub struct DesktopHost {
    title: String,
    /// The file that holds the document, none for a new document.
    path: Option<PathBuf>,
    /// `true` ONLY for freshly created blank untitled documents (never for legacy `.doc`
    /// upgrades or Compare Documents redlines, which also have `path: None`).
    is_blank_untitled: bool,
    /// `true` after the user explicitly renamed this document in the title bar; cleared when the
    /// window is replaced with an opened file.
    user_renamed: bool,
    /// The revisions of the document: the newest, the one that a save stores, and the one that
    /// the file holds.
    saves: ExportTracker,
    fonts: FontDb,
    face_count: usize,
    /// The thread that stores the document's file, one save after another.
    file_lane: ExportLane,
    /// The thread that makes the PDF exports.
    pdf_lane: ExportLane,
    /// Shared persistent desktop configuration and recent files store.
    config: DesktopConfigStore,
    /// Native OS side-effect boundary (file choosers, Save As, browser URLs, print, updates).
    platform: Arc<dyn DesktopPlatform>,
    /// Guard preventing silent data loss when closing a dirty window.
    close_guard: CloseGuard,
    /// Opt-in per-window local AutoSave state machine (always OFF by default on open).
    autosave: AutoSaveState,
    /// Pending debounced AutoSave timer; dropped to cancel on new edits, manual save, toggle OFF,
    /// or external-edit conflict prompts.
    autosave_task: Option<Task<()>>,
    /// Tracks on-disk content fingerprint for live external edit detection.
    disk_watch: DiskWatchState,
    /// Prevents overlapping background disk probes.
    disk_check_in_flight: bool,
    /// Window-scoped subscriptions (bounds, activation, quit).
    window_subscriptions: Vec<Subscription>,
    /// Periodic disk poll task; dropped automatically when the window closes.
    poll_task: Option<Task<()>>,
    /// Desktop chrome configuration (unified title bar + desktop-only items such as
    /// `Tools -> Compare documents…`).
    chrome_config: ChromeConfig,
    /// Optional one-shot notification invoked when the first page is drawn (used by `--smoke`).
    on_first_frame: Option<Box<dyn FnOnce()>>,
    /// The Drive file of a Drive window and where its saves stand, none for a window of another
    /// document.
    drive: Option<DriveBinding>,
    /// Whether the document uploads to Drive now, as a new Word file.
    uploading_to_drive: bool,
    /// What the reader's session shares that the view last gave: its selection and the first
    /// line of its view, which a Drive window sends to its file's live room.
    local_presence: Option<LocalPresence>,
}

/// Builds the desktop app's [`ChromeConfig`] with the unified title bar, in-app Documents panel,
/// and desktop-only menu commands for the given `is_mac` platform convention.
#[must_use]
pub fn desktop_chrome_config_for(is_mac: bool) -> ChromeConfig {
    let mut config = ChromeConfig::full();
    config.unified_titlebar = true;
    config.in_app_documents_panel = true;
    config.in_app_connect_agent_popover = true;
    config.in_app_about_and_updates = true;
    config.in_app_account = true;
    if is_mac {
        config.menu_bar = false;
    }
    if let Err(error) = config.add_item(save_to_drive_item()) {
        log_error(&format!(
            "could not register desktop Save to Drive menu item: {error}"
        ));
    }
    if let Err(error) = config.add_item(compare_documents_item()) {
        log_error(&format!(
            "could not register desktop Compare documents menu item: {error}"
        ));
    }
    if let Err(error) = config.add_item(check_for_updates_item()) {
        log_error(&format!(
            "could not register desktop Check for updates menu item: {error}"
        ));
    }
    if let Err(error) = config.add_item(whats_new_item()) {
        log_error(&format!(
            "could not register desktop What's New menu item: {error}"
        ));
    }
    config
}

/// Builds the desktop app's [`ChromeConfig`] for the host operating system.
#[must_use]
fn desktop_chrome_config() -> ChromeConfig {
    desktop_chrome_config_for(DesktopOs::current() == DesktopOs::MacOs)
}

impl DesktopHost {
    /// The host of the file `path`, which holds the document at `revision`, or of a new document
    /// when it is none; `fonts`, of `face_count` faces, lay out the documents that its windows
    /// open. Uses an ephemeral in-memory config store so isolated tests never touch user config.
    #[must_use]
    pub fn new(
        fonts: FontDb,
        face_count: usize,
        path: Option<PathBuf>,
        revision: DocumentRevision,
    ) -> DesktopHost {
        Self::with_state(
            fonts,
            face_count,
            path,
            revision,
            DesktopConfigStore::ephemeral(),
            None,
        )
    }

    /// Full desktop constructor with a shared [`DesktopConfigStore`] and initial on-disk
    /// [`FileFingerprint`] for external-change detection.
    #[must_use]
    pub fn with_state(
        fonts: FontDb,
        face_count: usize,
        path: Option<PathBuf>,
        revision: DocumentRevision,
        config: DesktopConfigStore,
        fingerprint: Option<FileFingerprint>,
    ) -> DesktopHost {
        let title = path.as_deref().map_or_else(new_document_title, title_of);
        DesktopHost {
            title,
            path,
            is_blank_untitled: false,
            user_renamed: false,
            saves: ExportTracker::opened(revision),
            fonts,
            face_count,
            file_lane: ExportLane::new("file-lane"),
            pdf_lane: ExportLane::new("pdf-lane"),
            config,
            platform: Arc::new(SystemDesktopPlatform),
            close_guard: CloseGuard::default(),
            autosave: AutoSaveState::default(),
            autosave_task: None,
            disk_watch: DiskWatchState::new(fingerprint),
            disk_check_in_flight: false,
            window_subscriptions: Vec::new(),
            poll_task: None,
            chrome_config: desktop_chrome_config(),
            on_first_frame: None,
            drive: None,
            uploading_to_drive: false,
            local_presence: None,
        }
    }

    /// Injects a custom [`DesktopPlatform`] boundary (propagated to any child windows this host
    /// opens via New Document, Open File, Open Recent, or Compare Documents).
    #[must_use]
    pub fn with_platform(mut self, platform: Arc<dyn DesktopPlatform>) -> Self {
        self.platform = platform;
        self
    }

    /// Overrides the desktop [`ChromeConfig`] (for example when testing macOS desktop layout on
    /// Linux CI via [`crate::chrome::browser_keys::set_test_key_host`]).
    #[must_use]
    pub fn with_chrome_config(mut self, chrome_config: ChromeConfig) -> Self {
        self.chrome_config = chrome_config;
        self
    }

    /// Blocks until every job already queued on the file and PDF export lanes has finished,
    /// allowing deterministic tests to flush background saves and PDF builds before asserting.
    pub fn wait_for_exports(&mut self) {
        let (file_tx, file_rx) = std::sync::mpsc::channel();
        drop(self.file_lane.run(move || {
            let _ = file_tx.send(());
        }));
        let _ = file_rx.recv();
        let (pdf_tx, pdf_rx) = std::sync::mpsc::channel();
        drop(self.pdf_lane.run(move || {
            let _ = pdf_tx.send(());
        }));
        let _ = pdf_rx.recv();
    }

    /// Registers a one-shot callback invoked as soon as the first page of this window is drawn.
    #[must_use]
    pub fn with_first_frame(mut self, callback: impl FnOnce() + 'static) -> Self {
        self.on_first_frame = Some(Box::new(callback));
        self
    }

    /// Starts storing `file` atomically at `path` on the file lane, after the saves before it,
    /// and gives its outcome along with the saved content version and post-save
    /// [`FileFingerprint`] when it ends.
    fn start_save(
        &mut self,
        file: DocxExportJob,
        version: Option<VersionId>,
        path: PathBuf,
    ) -> impl Future<
        Output = (
            ExportOutcome<()>,
            Option<VersionId>,
            Option<FileFingerprint>,
        ),
    > + use<> {
        let revision = file.revision;
        let saved_bytes = file.bytes.clone();
        let write_path = path.clone();
        match version {
            Some(ver) => self.saves.save_started_version(revision, ver),
            None => self.saves.save_started(revision),
        }
        let written = outcome_of(
            revision,
            self.file_lane.run(move || file.write_file(&write_path)),
        );
        async move {
            let outcome = written.await;
            let fingerprint = outcome
                .result
                .is_ok()
                .then(|| FileFingerprint::from_bytes(&path, &saved_bytes));
            (outcome, version, fingerprint)
        }
    }

    /// Hears that a save ended: the file then holds its revision, if it was stored, and its
    /// post-save fingerprint is recorded so the disk watcher does not treat our own save as an
    /// external edit.
    fn finish_save(
        &mut self,
        outcome: &ExportOutcome<()>,
        version: Option<VersionId>,
        fingerprint: Option<FileFingerprint>,
    ) {
        self.saves
            .save_finished_version(outcome.revision, version, outcome.result.is_ok());
        if let Some(fp) = fingerprint {
            self.disk_watch.note_synced(fp);
        }
        if let Err(error) = &outcome.result {
            log_error(&format!("the document was not saved: {error}"));
        }
    }

    /// The file that holds the document, none for a new document.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether the document has edits not yet persisted to disk.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.saves.is_dirty()
    }

    /// Whether this window holds an untouched, unnamed blank document that can be replaced in
    /// place when opening a file.
    #[must_use]
    pub fn is_pristine_blank(&self) -> bool {
        self.is_blank_untitled && self.path.is_none() && !self.user_renamed && !self.is_dirty()
    }

    /// Renames the document's file on disk to `title` with the `.docx` extension, in its folder;
    /// a new document only takes the title. Rejects empty names, `.`/`..`, and path separators.
    fn rename(&mut self, title: &str) {
        let Some(stem) = sanitize_title(title) else {
            log_error(&format!("cannot rename the file to invalid name {title:?}"));
            return;
        };
        let Some(path) = self.path.clone() else {
            self.title = stem;
            self.user_renamed = true;
            return;
        };
        let renamed = path.with_file_name(format!("{stem}.docx"));
        match std::fs::rename(&path, &renamed) {
            Ok(()) => {
                self.title = stem;
                self.user_renamed = true;
                self.config.update(|cfg| cfg.record_recent(&renamed));
                if let Ok(bytes) = std::fs::read(&renamed) {
                    self.disk_watch
                        .note_synced(FileFingerprint::from_bytes(&renamed, &bytes));
                }
                self.path = Some(renamed);
            }
            Err(error) => log_error(&format!("cannot rename the file: {error}")),
        }
    }

    /// Suggested filename for `extension`, stripping any redundant trailing `.docx` from the title.
    fn suggested_file_name(&self, extension: &str) -> String {
        format!("{}.{extension}", strip_docx_extension(&self.title))
    }

    /// Rebuilds the macOS native menu bar (`File -> Open Recent`) on the next foreground turn so
    /// the current `HostedView<DesktopHost>` entity lease is already released.
    fn schedule_refresh_native_menus(cx: &mut Context<HostedView<Self>>) {
        crate::chrome::schedule_refresh_native_menus(cx);
    }

    /// Builds [`RecentDocument`] entries from persisted `DesktopConfig::existing_recent_files()`.
    fn build_recent_documents(&self) -> Vec<RecentDocument> {
        let current = self
            .path
            .as_deref()
            .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let now = std::time::SystemTime::now();
        self.config
            .snapshot()
            .existing_recent_files()
            .into_iter()
            .map(|path| {
                let normalized = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                let is_current = current.as_deref() == Some(normalized.as_path());
                let modified_label = std::fs::metadata(&path)
                    .ok()
                    .and_then(|meta| meta.modified().ok())
                    .map(|modified| format_modified_time(modified, now))
                    .unwrap_or_default();
                RecentDocument {
                    path: SharedString::from(path.to_string_lossy().into_owned()),
                    title: SharedString::from(title_of(&path)),
                    folder: SharedString::from(abbreviate_parent_dir(&path, home.as_deref())),
                    modified_label: SharedString::from(modified_label),
                    is_current,
                }
            })
            .collect()
    }

    /// Lists local subfolders and `.docx`/`.doc` files inside `folder` (or the default starting
    /// directory when `None`) through [`DesktopPlatform`] for the in-app Files folder explorer.
    fn build_folder_listing(&self, folder: Option<&str>) -> FolderListing {
        let browse = self.platform.browse_config(self.path.as_deref());
        let floor = browse.root_floor;
        let home = browse.home_dir;
        let mut dir = match folder.filter(|p| !p.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => browse.default_dir,
        };
        if let Some(root) = floor.as_deref()
            && !dir.starts_with(root)
        {
            dir = root.to_path_buf();
        }
        let current = SharedString::from(dir.to_string_lossy().into_owned());
        let parent = if floor.as_deref() == Some(dir.as_path()) {
            None
        } else {
            dir.parent()
                .map(|p| SharedString::from(p.to_string_lossy().into_owned()))
        };
        let crumbs = build_folder_crumbs(&dir, home.as_deref(), floor.as_deref());
        let active_doc = self
            .path
            .as_deref()
            .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
        let now = std::time::SystemTime::now();

        match self.platform.read_dir(&dir) {
            Ok(raw_entries) => {
                let mut entries: Vec<FolderEntry> = raw_entries
                    .into_iter()
                    .filter(|entry| !entry.name.starts_with('.') && !entry.name.starts_with("~$"))
                    .filter_map(|entry| {
                        if entry.is_dir {
                            return Some(FolderEntry {
                                path: SharedString::from(entry.path.to_string_lossy().into_owned()),
                                name: SharedString::from(entry.name),
                                kind: FolderEntryKind::Folder,
                                modified_label: SharedString::default(),
                                is_current: false,
                            });
                        }
                        if !is_word_document_path(&entry.path) {
                            return None;
                        }
                        let normalized = std::fs::canonicalize(&entry.path)
                            .unwrap_or_else(|_| entry.path.clone());
                        let is_current = active_doc.as_deref() == Some(normalized.as_path());
                        let modified_label = entry
                            .modified
                            .map(|m| format_modified_time(m, now))
                            .unwrap_or_default();
                        Some(FolderEntry {
                            path: SharedString::from(entry.path.to_string_lossy().into_owned()),
                            name: SharedString::from(entry.name),
                            kind: FolderEntryKind::Document,
                            modified_label: SharedString::from(modified_label),
                            is_current,
                        })
                    })
                    .collect();

                sort_folder_entries(&mut entries);

                FolderListing {
                    current,
                    parent,
                    crumbs,
                    entries,
                    error: None,
                }
            }
            Err(err) => FolderListing {
                current,
                parent,
                crumbs,
                entries: Vec::new(),
                error: Some(SharedString::from(err)),
            },
        }
    }

    /// The folder that the save dialog starts in: the document's folder, else the home folder.
    fn folder(&self) -> PathBuf {
        self.path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_default()
    }
}

/// Initializes the shared desktop application state: GPUI component kit, embedded Mac keycap
/// symbol fallback font, and the `Quit` action handler bound through the command table.
pub fn init_desktop_app(cx: &mut App) {
    gpui_component::init(cx);
    let _ = crate::theme::register_kbd_symbol_font(cx);
    cx.on_action(|_: &Quit, cx| {
        request_quit(cx);
    });
}

/// Builds the standard desktop [`WindowOptions`] with the unified titlebar configuration.
fn desktop_window_options(title: &str, window_bounds: Option<gpui::WindowBounds>) -> WindowOptions {
    WindowOptions {
        app_id: Some(Channel::CURRENT.linux_desktop_id().to_owned()),
        window_bounds,
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(title.to_owned())),
            appears_transparent: true,
            traffic_light_position: Some(gpui::point(gpui::px(12.0), gpui::px(12.0))),
        }),
        #[cfg(target_os = "linux")]
        window_decorations: Some(gpui::WindowDecorations::Client),
        ..gpui_component::TitleBar::window_options()
    }
}

/// Opens `path` (from already-read `bytes`) in an ephemeral desktop window for `--smoke` startup
/// verification, returning its laid-out page count and window task. Invokes `on_first_frame` once
/// the first page is drawn.
///
/// # Errors
///
struct PreparedDocumentBytes {
    path: Option<PathBuf>,
    title_override: Option<String>,
    bytes: Vec<u8>,
}

/// Prepares raw opened file bytes for the editor: if `bytes` is a legacy Word 97-2003 `.doc`
/// OLE2 container, upgrades it in memory to `.docx` and detaches its on-disk path (`None`) while
/// preserving its file stem as the window title so Save / AutoSave prompts `Save As <stem>.docx`
/// and never overwrites the original `.doc` file.
fn prepare_opened_bytes(
    path: Option<PathBuf>,
    bytes: Vec<u8>,
) -> Result<PreparedDocumentBytes, String> {
    if f_office::is_ole_compound_file(&bytes) {
        let converted = f_office::doc_to_docx(&bytes)
            .map_err(|error| format!("cannot convert legacy Word document: {error}"))?;
        let title_override = path
            .as_deref()
            .map(title_of)
            .filter(|stem| !stem.trim().is_empty());
        Ok(PreparedDocumentBytes {
            path: None,
            title_override,
            bytes: converted,
        })
    } else {
        Ok(PreparedDocumentBytes {
            path,
            title_override: None,
            bytes,
        })
    }
}

/// Returns an error if the document fails to open or lay out.
pub fn open_smoke_window(
    fonts: &FontDb,
    face_count: usize,
    path: PathBuf,
    bytes: Vec<u8>,
    on_first_frame: impl FnOnce() + 'static,
    cx: &mut App,
) -> anyhow::Result<(usize, Task<anyhow::Result<WindowHandle<EditorShell>>>)> {
    let PreparedDocumentBytes {
        path: effective_path,
        title_override,
        bytes,
    } = prepare_opened_bytes(Some(path), bytes).map_err(|msg| anyhow::anyhow!(msg))?;
    let fingerprint = effective_path
        .as_deref()
        .map(|file_path| FileFingerprint::from_bytes(file_path, &bytes));
    let (doc, viewport) = open_document(&bytes, fonts.clone(), face_count)?;
    let page_count = viewport.page_count();
    anyhow::ensure!(page_count > 0, "opened document has zero pages");
    let revision = DocumentRevision::of(doc.session());
    let mut host = DesktopHost::with_state(
        fonts.clone(),
        face_count,
        effective_path,
        revision,
        DesktopConfigStore::ephemeral(),
        fingerprint,
    )
    .with_first_frame(on_first_frame);
    if let Some(title) = title_override {
        host.title = title;
    }
    let options = desktop_window_options(&host.title, None);
    Ok((
        page_count,
        open_editor_window(doc, viewport, host, font_families(fonts), options, cx),
    ))
}

/// Opens the DOCX or legacy `.doc` file `path`, or a new document when it is none, in a new window
/// of `cx`; `fonts`, of `face_count` faces, lay out the document. Uses the default persistent
/// desktop configuration store.
pub fn open_window(fonts: &FontDb, face_count: usize, path: Option<PathBuf>, cx: &mut App) {
    let config = DesktopConfigStore::open_default();
    open_window_with_config(fonts, face_count, path, config, cx);
}

/// Opens the DOCX or legacy `.doc` file `path`, or a new document when it is none, in a new window
/// of `cx` using the shared `config` store (restoring saved theme, zoom, measurement unit, and
/// window bounds, and recording opened `.docx` files in the recent list).
pub fn open_window_with_config(
    fonts: &FontDb,
    face_count: usize,
    path: Option<PathBuf>,
    config: DesktopConfigStore,
    cx: &mut App,
) {
    open_window_with_platform(
        fonts,
        face_count,
        path,
        config,
        Arc::new(SystemDesktopPlatform),
        cx,
    );
}

/// Opens `paths` through the unified desktop open rules (shared by `Open…`, `Open Recent`, the
/// Files popover explorer, macOS `on_open_urls`, and Unix single-instance IPC):
/// 1. Any path already open in a window focuses that existing window and records recent.
/// 2. Otherwise, if an untouched pristine blank window is available, the first opened file
///    replaces that window in place via [`HostedView::replace_document`].
/// 3. Any remaining files open in new windows.
pub fn open_paths_with_config(
    fonts: &FontDb,
    face_count: usize,
    paths: Vec<PathBuf>,
    config: DesktopConfigStore,
    cx: &mut App,
) {
    open_paths_with_platform(
        fonts,
        face_count,
        paths,
        None,
        config,
        Arc::new(SystemDesktopPlatform),
        cx,
    );
}

/// Unified desktop file-open helper with an optional `preferred_entity` (the initiating window
/// for in-window `Open…` / Recent / Files actions, or `None` for OS-level `on_open_urls` / IPC)
/// and injected [`DesktopPlatform`] boundary.
pub fn open_paths_with_platform(
    fonts: &FontDb,
    face_count: usize,
    paths: Vec<PathBuf>,
    preferred_entity: Option<gpui::EntityId>,
    config: DesktopConfigStore,
    platform: Arc<dyn DesktopPlatform>,
    cx: &mut App,
) {
    let mut replaced_pristine = false;
    for path in paths {
        if let Some(window) = find_open_window_for_path(&path, cx) {
            config.update(|cfg| cfg.record_recent(&path));
            let _ = window.update(cx, |_, window, _| window.activate_window());
            continue;
        }
        if !replaced_pristine
            && let Some((window, hosted)) = find_pristine_blank_window(preferred_entity, cx)
        {
            if replace_window_with_path(window, hosted, path, fonts, face_count, &config, cx) {
                replaced_pristine = true;
            }
            continue;
        }
        open_window_with_platform(
            fonts,
            face_count,
            Some(path),
            config.clone(),
            Arc::clone(&platform),
            cx,
        );
    }
}

/// Returns the handle of an already-open desktop window holding `path` (canonicalized).
fn find_open_window_for_path(path: &Path, cx: &App) -> Option<AnyWindowHandle> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    cx.try_global::<DesktopWindows>().and_then(|windows| {
        windows.entries.iter().find_map(|entry| {
            let hosted = entry.hosted.upgrade()?;
            let open_path = hosted.read(cx).host().path()?;
            let normalized =
                std::fs::canonicalize(open_path).unwrap_or_else(|_| open_path.to_path_buf());
            (normalized == target).then_some(entry.window)
        })
    })
}

/// Finds an open untouched pristine blank window eligible for in-place replacement:
/// - When `preferred_entity` is `Some(id)`: returns that window only if it is pristine blank.
/// - When `preferred_entity` is `None` (OS-level `on_open_urls` / IPC): prefers an active
///   pristine blank window, falling back to the most recently registered pristine blank window.
fn find_pristine_blank_window(
    preferred_entity: Option<gpui::EntityId>,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<HostedView<DesktopHost>>)> {
    let candidates: Vec<(AnyWindowHandle, Entity<HostedView<DesktopHost>>)> = cx
        .try_global::<DesktopWindows>()
        .map(|windows| {
            windows
                .entries
                .iter()
                .filter_map(|entry| {
                    if let Some(wanted) = preferred_entity
                        && entry.hosted.entity_id() != wanted
                    {
                        return None;
                    }
                    let hosted = entry.hosted.upgrade()?;
                    hosted
                        .read(cx)
                        .host()
                        .is_pristine_blank()
                        .then_some((entry.window, hosted))
                })
                .collect()
        })
        .unwrap_or_default();
    if candidates.is_empty() {
        return None;
    }
    if preferred_entity.is_some() {
        return candidates.into_iter().next();
    }
    for (window, hosted) in candidates.iter().rev() {
        if window
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false)
        {
            return Some((*window, hosted.clone()));
        }
    }
    candidates.into_iter().last()
}

/// Replaces a pristine blank desktop window in place with the file at `path`.
fn replace_window_with_path(
    window: AnyWindowHandle,
    hosted: Entity<HostedView<DesktopHost>>,
    path: PathBuf,
    fonts: &FontDb,
    face_count: usize,
    config: &DesktopConfigStore,
    cx: &mut App,
) -> bool {
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            log_error(&format!("cannot read the file: {error}"));
            return false;
        }
    };
    let prepared = match prepare_opened_bytes(Some(path), bytes) {
        Ok(prepared) => prepared,
        Err(error) => {
            log_error(&error);
            return false;
        }
    };
    replace_window_with_document(
        window, hosted, &prepared, None, fonts, face_count, config, cx,
    )
}

/// Replaces a pristine blank desktop window in place with the document `prepared`, which makes
/// the window a Drive window when `drive` names the Drive file whose version it is.
#[expect(
    clippy::too_many_arguments,
    reason = "the window, its host, the document and its Drive file, and the opening context"
)]
fn replace_window_with_document(
    window: AnyWindowHandle,
    hosted: Entity<HostedView<DesktopHost>>,
    prepared: &PreparedDocumentBytes,
    drive: Option<DriveFile>,
    fonts: &FontDb,
    face_count: usize,
    config: &DesktopConfigStore,
    cx: &mut App,
) -> bool {
    let effective_path = prepared.path.clone();
    let title_override = prepared.title_override.clone();
    let bytes = &prepared.bytes;
    let fingerprint = effective_path
        .as_deref()
        .map(|file_path| FileFingerprint::from_bytes(file_path, bytes));
    let opened_at = now_ms();
    let doc = match DocSession::open_docx_bytes(fonts.clone(), face_count, bytes, Some(0)) {
        Ok(doc) => doc,
        Err(error) => {
            log_error(&format!("cannot open the document: {error:#}"));
            return false;
        }
    };
    let revision = DocumentRevision::of(doc.session());
    let version = doc.source().version();
    let new_title = title_override
        .or_else(|| effective_path.as_deref().map(title_of))
        .unwrap_or_else(|| next_unused_document_title(cx));
    if let Some(file_path) = effective_path.as_deref() {
        config.update(|cfg| cfg.record_recent(file_path));
    }
    let updated = window.update(cx, |_, window, cx| {
        hosted.update(cx, |hosted, cx| {
            hosted.replace_document(doc, opened_at, cx);
            let host = hosted.host_mut();
            host.cancel_autosave_timer();
            host.autosave = AutoSaveState::default();
            host.close_guard = CloseGuard::default();
            host.path = effective_path;
            host.title = new_title;
            host.is_blank_untitled = false;
            host.user_renamed = false;
            host.saves = ExportTracker::opened_version(revision, version);
            host.disk_watch = DiskWatchState::new(fingerprint);
            host.drive = None;
            if let Some(file) = drive {
                host.bind_drive(file, window, cx);
            }
            window.set_window_title(&host.title);
            DesktopHost::schedule_refresh_native_menus(cx);
            cx.notify();
        });
        window.activate_window();
    });
    updated.is_ok()
}

/// Opens `file`, a Word file of the user's Drive, in a Drive window titled with the file's name
/// without its extension: in place of an untouched blank window when one is open, else in a new
/// window. The window saves its edits to Drive.
pub fn open_cloud_document(
    fonts: &FontDb,
    face_count: usize,
    file: &CloudFile,
    config: DesktopConfigStore,
    platform: Arc<dyn DesktopPlatform>,
    cx: &mut App,
) {
    let title = sanitize_title(&file.item.name).unwrap_or_else(|| next_unused_document_title(cx));
    let prepared = PreparedDocumentBytes {
        path: None,
        title_override: Some(title),
        bytes: file.bytes.clone(),
    };
    let drive = DriveFile::of(file);
    if let Some((window, hosted)) = find_pristine_blank_window(None, cx)
        && replace_window_with_document(
            window,
            hosted,
            &prepared,
            Some(drive.clone()),
            fonts,
            face_count,
            &config,
            cx,
        )
    {
        return;
    }
    let PreparedDocumentBytes {
        title_override,
        bytes,
        ..
    } = prepared;
    open_window_with_bytes(
        fonts,
        face_count,
        OpenedWindowDocument {
            path: None,
            title_override,
            is_blank_untitled: false,
            bytes,
            drive: Some(drive),
        },
        config,
        platform,
        cx,
    );
}

/// Carries out a launch of the app, from its command line, the system's open events or a second
/// launch: opens its files, hands its `f-office://` links to the account, and opens a new
/// document when the launch names nothing, as Word does. A link that comes while no window is
/// open opens a new document first, which holds the sign-in and which the link's file can take
/// over.
pub fn carry_out_launch(
    fonts: &FontDb,
    face_count: usize,
    request: ipc::LaunchRequest,
    config: DesktopConfigStore,
    cx: &mut App,
) {
    let ipc::LaunchRequest { paths, links } = request;
    let no_window = cx
        .try_global::<DesktopWindows>()
        .is_none_or(|windows| windows.entries.is_empty());
    if paths.is_empty() && (links.is_empty() || no_window) {
        open_window_with_config(fonts, face_count, None, config.clone(), cx);
    }
    if !paths.is_empty() {
        open_paths_with_config(fonts, face_count, paths, config, cx);
    }
    if !links.is_empty() {
        account::handle_deep_links(links, cx);
    }
}

/// Opens the DOCX or legacy `.doc` file `path`, or a new document when it is none, in a new window
/// of `cx` using the shared `config` store and injected `platform` OS boundary.
pub fn open_window_with_platform(
    fonts: &FontDb,
    face_count: usize,
    path: Option<PathBuf>,
    config: DesktopConfigStore,
    platform: Arc<dyn DesktopPlatform>,
    cx: &mut App,
) {
    let is_blank_untitled = path.is_none();
    let bytes = match path.as_deref().map(std::fs::read) {
        Some(Ok(bytes)) => bytes,
        Some(Err(error)) => return log_error(&format!("cannot read the file: {error}")),
        None => match f_office::blank_document(&f_office::BlankDocument::default()) {
            Ok(bytes) => bytes,
            Err(error) => return log_error(&format!("cannot make a new document: {error}")),
        },
    };
    let PreparedDocumentBytes {
        path: effective_path,
        title_override,
        bytes,
    } = match prepare_opened_bytes(path, bytes) {
        Ok(prepared) => prepared,
        Err(error) => return log_error(&error),
    };
    open_window_with_bytes(
        fonts,
        face_count,
        OpenedWindowDocument {
            path: effective_path,
            title_override,
            is_blank_untitled,
            bytes,
            drive: None,
        },
        config,
        platform,
        cx,
    );
}

/// Opens a new untitled desktop window populated from in-memory DOCX `bytes` (for example a
/// freshly generated Compare Documents redline), titled `title`.
pub fn open_window_from_bytes(
    fonts: &FontDb,
    face_count: usize,
    title: String,
    bytes: Vec<u8>,
    config: DesktopConfigStore,
    cx: &mut App,
) {
    open_window_with_bytes(
        fonts,
        face_count,
        OpenedWindowDocument {
            path: None,
            title_override: Some(title),
            is_blank_untitled: false,
            bytes,
            drive: None,
        },
        config,
        Arc::new(SystemDesktopPlatform),
        cx,
    );
}

struct OpenedWindowDocument {
    path: Option<PathBuf>,
    title_override: Option<String>,
    is_blank_untitled: bool,
    bytes: Vec<u8>,
    /// The Drive file whose version `bytes` are, for a Drive window.
    drive: Option<DriveFile>,
}

fn open_window_with_bytes(
    fonts: &FontDb,
    face_count: usize,
    opened: OpenedWindowDocument,
    config: DesktopConfigStore,
    platform: Arc<dyn DesktopPlatform>,
    cx: &mut App,
) {
    let OpenedWindowDocument {
        path,
        title_override,
        is_blank_untitled,
        bytes,
        drive,
    } = opened;
    let fingerprint = path
        .as_deref()
        .map(|file_path| FileFingerprint::from_bytes(file_path, &bytes));
    let (mut doc, viewport) = match open_document(&bytes, fonts.clone(), face_count) {
        Ok(opened) => opened,
        Err(error) => return log_error(&format!("cannot open the document: {error:#}")),
    };

    let saved = config.snapshot();
    let unit = saved.unit.map_or_else(system_unit, MeasurementUnit::from);
    if let Err(refusal) = doc.dispatch(EditorCommand::SetMeasurementUnit(unit)) {
        log_error(&format!(
            "the view refused the measurement unit: {refusal:?}"
        ));
    }
    if let Some(theme) = saved.theme {
        let _ = doc.dispatch(EditorCommand::SetTheme(ThemeMode::from(theme)));
    }
    if let Some(zoom) = saved.zoom {
        let _ = doc.dispatch(EditorCommand::SetZoom(ZoomLevel::from(zoom)));
    }

    if let Some(file_path) = path.as_deref() {
        config.update(|cfg| cfg.record_recent(file_path));
    }

    let revision = DocumentRevision::of(doc.session());
    let version = doc.source().version();
    let blank_title = is_blank_untitled.then(|| next_unused_document_title(cx));
    let chrome_config = desktop_chrome_config_for(KeyHost::current(cx).is_mac());
    let mut host = DesktopHost::with_state(
        fonts.clone(),
        face_count,
        path,
        revision,
        config,
        fingerprint,
    )
    .with_platform(platform)
    .with_chrome_config(chrome_config);
    host.saves = ExportTracker::opened_version(revision, version);
    host.is_blank_untitled = is_blank_untitled;
    host.drive = drive.map(DriveBinding::new);
    if let Some(title) = title_override.or(blank_title) {
        host.title = title;
    }
    let options = desktop_window_options(
        &host.title,
        saved.window_bounds.and_then(SavedWindowBounds::to_gpui),
    );
    open_editor_window(doc, viewport, host, font_families(fonts), options, cx)
        .detach_and_log_err(cx);
}

/// Picks the lowest unused `DocumentN` title among currently open desktop windows (starting at
/// `Document1`), so replacing an untouched `Document1` with an opened file does not burn
/// `Document1` for the next New Document.
fn next_unused_document_title(cx: &App) -> String {
    let mut used = std::collections::BTreeSet::new();
    if let Some(windows) = cx.try_global::<DesktopWindows>() {
        for entry in &windows.entries {
            if let Some(hosted) = entry.hosted.upgrade() {
                let title = hosted.read(cx).host().document_title();
                if let Some(rest) = title.strip_prefix("Document")
                    && let Ok(n) = rest.parse::<usize>()
                {
                    used.insert(n);
                }
            }
        }
    }
    let next = (1usize..).find(|n| !used.contains(n)).unwrap_or(1);
    format!("Document{next}")
}

/// Sanitizes a document title for use as a local file stem: trims whitespace, strips any trailing
/// `.docx` extension, and rejects empty names, `.`/`..`, NUL bytes, or path separators.
fn sanitize_title(title: &str) -> Option<String> {
    let stem = strip_docx_extension(title.trim());
    if stem.is_empty() || stem == "." || stem == ".." || stem.contains(['/', '\\', '\0']) {
        return None;
    }
    Some(stem.to_owned())
}

/// The title of a file: its name without the extension.
fn title_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Sorts the entries of a folder as the Files panel shows them: folders first, then by name,
/// ignoring the case of ASCII letters.
pub(crate) fn sort_folder_entries(entries: &mut [FolderEntry]) {
    entries.sort_by(|a, b| {
        let kind_rank = |k: FolderEntryKind| match k {
            FolderEntryKind::Folder => 0u8,
            FolderEntryKind::Document => 1u8,
        };
        kind_rank(a.kind)
            .cmp(&kind_rank(b.kind))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Returns `true` when `path` has a `.docx` or `.doc` extension (ASCII case-insensitive).
fn is_word_document_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("docx") || ext.eq_ignore_ascii_case("doc"))
}

/// Builds clickable folder breadcrumbs from `home` / `floor` (shown as `~`) or filesystem root
/// down to `dir`.
fn build_folder_crumbs(dir: &Path, home: Option<&Path>, floor: Option<&Path>) -> Vec<FolderCrumb> {
    let anchor = floor
        .filter(|root| dir.starts_with(root))
        .or_else(|| home.filter(|h| dir.starts_with(h)));
    if let Some(base) = anchor {
        let mut crumbs = vec![FolderCrumb {
            label: SharedString::from("~"),
            path: SharedString::from(base.to_string_lossy().into_owned()),
        }];
        let mut acc = base.to_path_buf();
        if let Ok(rel) = dir.strip_prefix(base) {
            for comp in rel.components() {
                acc.push(comp.as_os_str());
                crumbs.push(FolderCrumb {
                    label: SharedString::from(comp.as_os_str().to_string_lossy().into_owned()),
                    path: SharedString::from(acc.to_string_lossy().into_owned()),
                });
            }
        }
        return crumbs;
    }

    let mut crumbs = Vec::new();
    let mut acc = PathBuf::new();
    for comp in dir.components() {
        acc.push(comp.as_os_str());
        let label = match comp {
            std::path::Component::RootDir => "/".to_owned(),
            other => other.as_os_str().to_string_lossy().into_owned(),
        };
        crumbs.push(FolderCrumb {
            label: SharedString::from(label),
            path: SharedString::from(acc.to_string_lossy().into_owned()),
        });
    }
    crumbs
}

/// The title of the next new document.
fn new_document_title() -> String {
    let number = NEW_DOCUMENTS.fetch_add(1, Ordering::Relaxed) + 1;
    format!("Document{number}")
}

impl DocHost for DesktopHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            share: false,
            connect_agent: true,
            open_document_list: true,
            print: true,
            move_to_trash: false,
        }
    }

    fn document_title(&self) -> &str {
        &self.title
    }

    fn sync_status(&self) -> SyncStatus {
        if let Some(status) = self.drive_sync_status() {
            return status;
        }
        SyncStatus::Local {
            path: self.path.as_deref().map(|path| path.display().to_string()),
            modified: self.saves.is_dirty(),
        }
    }

    fn send_action(&mut self, action: HostAction) {
        // The chrome offers no action that `carry_out` leaves.
        log_error(&format!("the desktop app does not carry out {action:?}"));
    }

    /// Writes `bytes` atomically to the document's file at once. The app's own saves store a
    /// revision in the background instead ([`AppHost::save_document`]).
    fn save_docx(&mut self, bytes: &[u8]) -> Result<(), String> {
        let path = self.path.as_deref().ok_or("the document has no file yet")?;
        write_atomic(path, bytes).map_err(|error| error.to_string())?;
        self.disk_watch
            .note_synced(FileFingerprint::from_bytes(path, bytes));
        self.saves.save_finished(self.saves.latest(), true);
        Ok(())
    }
}

impl DesktopHost {
    /// Writes an export of the document atomically to the file chosen in the save dialog, named
    /// by the title and `extension`; the dialog opens while the export is made.
    fn export(
        &self,
        bytes: impl Future<Output = Result<Vec<u8>, String>> + 'static,
        extension: &'static str,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let suggested = self.suggested_file_name(extension);
        let target = self
            .platform
            .prompt_save_path(&self.folder(), &suggested, cx);
        cx.spawn(async move |_, _| {
            let Some(path) = target.await else {
                return;
            };
            let written = bytes
                .await
                .and_then(|bytes| write_atomic(&path, &bytes).map_err(|e| e.to_string()));
            if let Err(error) = written {
                log_error(&format!("cannot export the {extension} file: {error}"));
            }
        })
        .detach();
    }

    /// Saves the document's committed revision atomically to `path` on the file lane, and marks
    /// the revision saved when the file is stored. If a trailing edit arrived while this write was
    /// in flight under AutoSave, triggers one follow-up save cleanly.
    fn save_to(
        &mut self,
        view: &Entity<EditorView>,
        path: PathBuf,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let version = Some(view.read(cx).doc().source().version());
        let file = match DocxExportJob::capture(view.read(cx).session()) {
            Ok(file) => file,
            Err(error) => return log_error(&format!("the document was not saved: {error}")),
        };
        let saved = self.start_save(file, version, path);
        let view = view.clone();
        cx.spawn(async move |this, cx| {
            let (outcome, saved_version, fingerprint) = saved.await;
            this.update(cx, |hosted, cx| {
                let follow_up_path = {
                    let host = hosted.host_mut();
                    host.finish_save(&outcome, saved_version, fingerprint);
                    host.take_autosave_follow_up(outcome.result.is_ok())
                };
                if let Some(path) = follow_up_path {
                    hosted.host_mut().save_to(&view, path, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Returns the target path when a deferred AutoSave follow-up should start right now.
    fn take_autosave_follow_up(&mut self, save_ok: bool) -> Option<PathBuf> {
        let should_run = self.autosave.on_save_finished(
            self.path.is_some(),
            self.saves.is_dirty(),
            save_ok,
            self.saves.saving().is_some(),
        );
        if should_run { self.path.clone() } else { None }
    }

    /// Cancels any pending debounced AutoSave timer.
    fn cancel_autosave_timer(&mut self) {
        self.autosave_task = None;
    }

    /// Starts or resets the debounced AutoSave timer for this window.
    fn schedule_autosave(&mut self, view: &Entity<EditorView>, cx: &mut Context<HostedView<Self>>) {
        let view = view.clone();
        self.autosave_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DEBOUNCE).await;
            let _ = this.update(cx, |hosted, cx| {
                let action = {
                    let host = hosted.host_mut();
                    host.autosave.on_debounce_fired(
                        host.path.is_some(),
                        host.saves.is_dirty(),
                        host.saves.saving().is_some(),
                    )
                };
                if action == AutoSaveTimerAction::StartSaveNow
                    && let Some(path) = hosted.host().path.clone()
                {
                    hosted.host_mut().save_to(&view, path, cx);
                }
            });
        }));
    }

    /// Pauses AutoSave and cancels any pending debounce timer when an external disk-conflict
    /// prompt opens so AutoSave never clobbers an external agent edit.
    fn pause_autosave_for_conflict(&mut self) {
        self.cancel_autosave_timer();
        self.autosave.on_conflict_prompt_opened();
    }

    /// Resumes AutoSave once the user answers Reload from Disk or Keep Local.
    fn resume_autosave_after_conflict(
        &mut self,
        kept_local: bool,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let action = self.autosave.on_conflict_resolved(
            kept_local,
            self.path.is_some(),
            self.saves.is_dirty(),
        );
        if action == AutoSaveEditAction::ScheduleDebounce {
            self.schedule_autosave(view, cx);
        }
    }

    /// Prompts for a target `.docx` path and saves the document's committed revision of the
    /// moment atomically there, switching this window's active file to the saved path.
    fn save_as(
        &self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        self.save_as_inner(false, view, window, cx);
    }

    /// Prompts for a target `.docx` path and saves atomically. When `enable_auto_save` is `true`,
    /// enables AutoSave only if Save As succeeds; cancelling or a write failure leaves it OFF.
    fn save_as_inner(
        &self,
        enable_auto_save: bool,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let view = view.clone();
        let suggested = self.suggested_file_name("docx");
        let target = self
            .platform
            .prompt_save_path(&self.folder(), &suggested, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = target.await else {
                if enable_auto_save {
                    let _ = this.update(cx, |hosted, cx| {
                        hosted.host_mut().autosave.on_save_as_finished(false);
                        cx.notify();
                    });
                }
                return;
            };
            let Ok((file, version)) = this.update(cx, |_, cx| {
                let v = view.read(cx);
                (
                    DocxExportJob::capture(v.session()),
                    Some(v.doc().source().version()),
                )
            }) else {
                return;
            };
            let file = match file {
                Ok(file) => file,
                Err(error) => {
                    log_error(&format!("cannot save the file: {error}"));
                    if enable_auto_save {
                        let _ = this.update(cx, |hosted, cx| {
                            hosted.host_mut().autosave.on_save_as_finished(false);
                            cx.notify();
                        });
                    }
                    return;
                }
            };
            let target = path.clone();
            let Ok(saved) = this.update(cx, |hosted, _| {
                hosted.host_mut().start_save(file, version, target)
            }) else {
                return;
            };
            let (outcome, saved_version, fingerprint) = saved.await;
            this.update_in(cx, |hosted, window, cx| {
                let ok = outcome.result.is_ok();
                let should_schedule_trailing = {
                    let host = hosted.host_mut();
                    if ok {
                        // Word's Save As goes on in the new file.
                        host.title = title_of(&path);
                        host.config.update(|cfg| cfg.record_recent(&path));
                        host.path = Some(path);
                        host.is_blank_untitled = false;
                        window.set_window_title(&host.title);
                    }
                    host.finish_save(&outcome, saved_version, fingerprint);
                    if enable_auto_save {
                        host.autosave.on_save_as_finished(ok);
                    }
                    enable_auto_save && ok && host.saves.is_dirty()
                };
                if should_schedule_trailing {
                    hosted.host_mut().schedule_autosave(&view, cx);
                }
                if ok {
                    DesktopHost::schedule_refresh_native_menus(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Evaluates a request to close the window; returns `true` if the window may close now, or
    /// `false` while prompting the user with Save / Don't Save / Cancel.
    fn request_close(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        if let Some(answer) = self.request_drive_close(view, cx) {
            return answer;
        }
        match self.close_guard.on_close_request(self.saves.is_dirty()) {
            CloseDecision::AllowImmediate => true,
            CloseDecision::WaitForPrompt => false,
            CloseDecision::PromptUser => {
                let title = self.title.clone();
                let view = view.clone();
                let answer = window.prompt(
                    PromptLevel::Warning,
                    &format!("Save changes to \"{title}\" before closing?"),
                    Some("Your changes will be lost if you don't save them."),
                    &["Save", "Don't Save", "Cancel"],
                    cx,
                );
                cx.spawn_in(window, async move |this, cx| {
                    let choice = ClosePromptChoice::from_button_index(answer.await.ok());
                    match choice {
                        ClosePromptChoice::DontSave => {
                            let _ = this.update_in(cx, |hosted, window, _| {
                                hosted.host_mut().close_guard.confirm_close();
                                window.remove_window();
                            });
                        }
                        ClosePromptChoice::Cancel => {
                            let _ = this.update(cx, |hosted, _| {
                                hosted.host_mut().close_guard.cancel_close();
                            });
                        }
                        ClosePromptChoice::Save => {
                            save_then_close(this, view, cx).await;
                        }
                    }
                })
                .detach();
                false
            }
        }
    }

    /// Lays out and writes the current document as PDF on `pdf_lane` into a private temporary
    /// file, then launches the OS print viewer/command off the UI thread. Surfaces a clear GPUI
    /// prompt if PDF generation or OS printing fails.
    fn print_document(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let title = self.title.clone();
        let job = match PdfExportJob::capture(view.read(cx).doc()) {
            Ok(job) => job,
            Err(error) => {
                show_desktop_notice(
                    window,
                    PromptLevel::Warning,
                    format!("Could not print \"{title}\""),
                    format!("PDF layout could not start: {error}"),
                    cx,
                );
                return;
            }
        };
        let revision = job.revision();
        let made = outcome_of(revision, self.pdf_lane.run(move || job.run()));
        let platform = Arc::clone(&self.platform);
        cx.spawn_in(window, async move |_, cx| {
            let pdf_bytes = match made.await.result {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = cx.update(|window, cx| {
                        show_desktop_notice(
                            window,
                            PromptLevel::Warning,
                            format!("Could not print \"{title}\""),
                            format!("PDF generation failed: {error}"),
                            cx,
                        );
                    });
                    return;
                }
            };
            let title_for_file = title.clone();
            let launch_result = cx
                .background_executor()
                .spawn(async move { platform.launch_print(&title_for_file, &pdf_bytes) })
                .await;
            if let Err(error) = launch_result {
                let _ = cx.update(|window, cx| {
                    show_desktop_notice(
                        window,
                        PromptLevel::Warning,
                        format!("Could not print \"{title}\""),
                        error,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Prompts for a revised `.docx` on disk, runs single-engine redline comparison off the UI
    /// thread, and opens the resulting tracked-changes `.docx` in a new desktop window ready for
    /// review, Accept/Reject, and Save.
    fn compare_documents(
        &self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let original_title = self.title.clone();
        let original_job = match DocxExportJob::capture(view.read(cx).session()) {
            Ok(job) => job,
            Err(error) => {
                show_desktop_notice(
                    window,
                    PromptLevel::Warning,
                    "Could not compare documents".to_owned(),
                    format!("Could not snapshot the current document: {error}"),
                    cx,
                );
                return;
            }
        };
        let dir = dialog::starting_directory(self.path.as_deref());
        let platform = Arc::clone(&self.platform);
        cx.spawn_in(window, async move |this, cx| {
            let Some(revised_path) = platform.pick_compare_docx_file(dir).await else {
                return;
            };
            let author = default_compare_author();
            let date = Some(utc_iso8601_now());
            let original_bytes = original_job.bytes;
            let revised_path_bg = revised_path.clone();
            let compared = cx
                .background_executor()
                .spawn(async move {
                    let revised_bytes = std::fs::read(&revised_path_bg)
                        .map_err(|err| format!("could not read comparison file: {err}"))?;
                    compare_docx_bytes(&original_bytes, &revised_bytes, &author, date)
                })
                .await;
            match compared {
                Ok(output) if output.has_differences => {
                    let title = redline_window_title(&original_title, &revised_path);
                    let _ = this.update(cx, |hosted, cx| {
                        let host = hosted.host();
                        open_window_with_bytes(
                            &host.fonts,
                            host.face_count,
                            OpenedWindowDocument {
                                path: None,
                                title_override: Some(title),
                                is_blank_untitled: false,
                                bytes: output.docx,
                                drive: None,
                            },
                            host.config.clone(),
                            Arc::clone(&host.platform),
                            cx,
                        );
                    });
                }
                Ok(_) => {
                    let revised_name = title_of(&revised_path);
                    let _ = cx.update(|window, cx| {
                        show_desktop_notice(
                            window,
                            PromptLevel::Info,
                            "No differences found".to_owned(),
                            format!(
                                "\"{original_title}\" and \"{revised_name}\" have identical content."
                            ),
                            cx,
                        );
                    });
                }
                Err(error) => {
                    let _ = cx.update(|window, cx| {
                        show_desktop_notice(
                            window,
                            PromptLevel::Warning,
                            "Could not compare documents".to_owned(),
                            error,
                            cx,
                        );
                    });
                }
            }
        })
        .detach();
    }

    /// Probes the open file on disk in the background and reloads cleanly (if no local edits)
    /// or prompts Reload / Keep Local (if unsaved local edits conflict).
    fn trigger_disk_check(&mut self, window: &mut Window, cx: &mut Context<HostedView<Self>>) {
        if self.disk_check_in_flight || self.saves.saving().is_some() {
            return;
        }
        let (Some(path), Some(last_known)) = (self.path.clone(), self.disk_watch.last_known())
        else {
            return;
        };
        self.disk_check_in_flight = true;
        let probe = cx
            .background_executor()
            .spawn(async move { check_disk_change(&path, &last_known) });
        cx.spawn_in(window, async move |this, cx| {
            let change = probe.await;
            let _ = this.update_in(cx, |hosted, window, cx| {
                hosted.host_mut().disk_check_in_flight = false;
                if let ExternalChange::Modified { bytes, fingerprint } = change {
                    handle_external_modification(hosted, bytes, fingerprint, window, cx);
                }
            });
        })
        .detach();
    }
}

/// Shows a one-button informational or warning modal prompt on `window`.
fn show_desktop_notice(
    window: &mut Window,
    level: PromptLevel,
    message: String,
    detail: String,
    cx: &mut App,
) {
    let answer = window.prompt(level, &message, Some(&detail), &["OK"], cx);
    window
        .spawn(cx, async move |_| {
            let _ = answer.await;
        })
        .detach();
}

/// Saves the document (prompting for a path if new) and returns `true` only if the atomic save
/// succeeded; otherwise returns `false` so close/quit is canceled and edits are never lost.
async fn save_before_closing(
    this: &WeakEntity<HostedView<DesktopHost>>,
    view: &Entity<EditorView>,
    cx: &mut gpui::AsyncWindowContext,
) -> bool {
    let prep = this.update(cx, |hosted, cx| {
        let host = hosted.host();
        let path = host.path.clone();
        let folder = host.folder();
        let suggested = host.suggested_file_name("docx");
        let platform = Arc::clone(&host.platform);
        let v = view.read(cx);
        let file = DocxExportJob::capture(v.session());
        let version = Some(v.doc().source().version());
        (path, folder, suggested, platform, file, version)
    });
    let Ok((existing_path, folder, suggested, platform, file, version)) = prep else {
        return false;
    };
    let file = match file {
        Ok(file) => file,
        Err(error) => {
            log_error(&format!("cannot save before closing: {error}"));
            return false;
        }
    };

    let target_path = if let Some(path) = existing_path {
        path
    } else {
        let Ok(prompt) = cx.update(|_, cx| platform.prompt_save_path(&folder, &suggested, cx))
        else {
            return false;
        };
        let Some(chosen) = prompt.await else {
            return false;
        };
        chosen
    };

    let save_path = target_path.clone();
    let Ok(saved) = this.update(cx, |hosted, _| {
        hosted.host_mut().start_save(file, version, save_path)
    }) else {
        return false;
    };
    let (outcome, saved_version, fingerprint) = saved.await;
    let ok = outcome.result.is_ok();
    let _ = this.update_in(cx, |hosted, window, cx| {
        let host = hosted.host_mut();
        if ok {
            host.title = title_of(&target_path);
            host.config.update(|cfg| cfg.record_recent(&target_path));
            host.path = Some(target_path);
            host.is_blank_untitled = false;
            window.set_window_title(&host.title);
        }
        host.finish_save(&outcome, saved_version, fingerprint);
        cx.notify();
    });
    ok
}

/// Saves the document (prompting for a path if new) and closes the window only if the atomic save
/// succeeds; otherwise cancels the close so edits are never lost.
async fn save_then_close(
    this: WeakEntity<HostedView<DesktopHost>>,
    view: Entity<EditorView>,
    cx: &mut gpui::AsyncWindowContext,
) {
    if save_before_closing(&this, &view, cx).await {
        let _ = this.update_in(cx, |hosted, window, _| {
            hosted.host_mut().close_guard.confirm_close();
            window.remove_window();
        });
    } else {
        let _ = this.update(cx, |hosted, cx| {
            hosted.host_mut().close_guard.cancel_close();
            cx.notify();
        });
    }
}

/// Tracks open desktop document windows so application-level quit (`Cmd+Q` / `Ctrl+Q`) can check
/// every dirty window and prompt Save / Don't Save / Cancel before quitting.
#[derive(Default)]
struct DesktopWindows {
    entries: Vec<DesktopWindowEntry>,
    quitting: bool,
}

#[derive(Clone)]
struct DesktopWindowEntry {
    window: AnyWindowHandle,
    hosted: WeakEntity<HostedView<DesktopHost>>,
    view: WeakEntity<EditorView>,
}

impl Global for DesktopWindows {}

/// Application-wide registry of locally connected MCP agents received over `agent.sock`.
#[derive(Default)]
struct ConnectedAgentsGlobal {
    agents: Vec<ConnectedAgentInfo>,
}

impl Global for ConnectedAgentsGlobal {}

fn connected_agents_snapshot(cx: &App) -> Vec<ConnectedAgentInfo> {
    if cx.has_global::<ConnectedAgentsGlobal>() {
        cx.global::<ConnectedAgentsGlobal>().agents.clone()
    } else {
        Vec::new()
    }
}

/// Applies one event from [`agent_ipc::AgentBridgeServer`] to the desktop app state:
/// - Updates live connected agent presence and notifies every open desktop window so its header
///   (`Connect agent` vs green dot + `N agent(s)`) and open popover update immediately.
/// - When an agent finishes a tool call (`AgentActivityState::Done`) targeting a file open in a
///   desktop window, triggers an immediate disk check/reload on that window without waiting for
///   the 2-second poll timer.
pub fn apply_agent_bridge_event(event: agent_ipc::AgentBridgeEvent, cx: &mut App) {
    if !cx.has_global::<ConnectedAgentsGlobal>() {
        cx.set_global(ConnectedAgentsGlobal::default());
    }
    let finished_path = {
        let registry = cx.global_mut::<ConnectedAgentsGlobal>();
        match event {
            agent_ipc::AgentBridgeEvent::Connected {
                agent_id,
                name,
                version,
                pid,
            } => {
                if let Some(existing) = registry
                    .agents
                    .iter_mut()
                    .find(|entry| entry.agent_id.as_ref() == agent_id)
                {
                    existing.name = SharedString::from(name);
                    existing.version = SharedString::from(version);
                    existing.pid = pid;
                } else {
                    registry.agents.push(ConnectedAgentInfo {
                        agent_id: SharedString::from(agent_id),
                        name: SharedString::from(name),
                        version: SharedString::from(version),
                        pid,
                        last_tool: None,
                        last_path: None,
                        active: false,
                    });
                }
                None
            }
            agent_ipc::AgentBridgeEvent::Activity {
                agent_id,
                tool,
                path,
                state,
            } => {
                let is_running = state == agent_ipc::AgentActivityState::Running;
                if let Some(existing) = registry
                    .agents
                    .iter_mut()
                    .find(|entry| entry.agent_id.as_ref() == agent_id)
                {
                    existing.last_tool = Some(SharedString::from(tool));
                    if let Some(p) = path.as_ref() {
                        existing.last_path = Some(SharedString::from(p.clone()));
                    }
                    existing.active = is_running;
                }
                if state == agent_ipc::AgentActivityState::Done {
                    path.map(PathBuf::from)
                } else {
                    None
                }
            }
            agent_ipc::AgentBridgeEvent::Disconnected { agent_id } => {
                registry
                    .agents
                    .retain(|entry| entry.agent_id.as_ref() != agent_id);
                None
            }
        }
    };

    let target_canonical = finished_path
        .as_deref()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));

    let entries: Vec<DesktopWindowEntry> = if cx.has_global::<DesktopWindows>() {
        let state = cx.global_mut::<DesktopWindows>();
        state
            .entries
            .retain(|entry| entry.hosted.upgrade().is_some());
        state.entries.clone()
    } else {
        Vec::new()
    };

    for entry in entries {
        let Some(hosted) = entry.hosted.upgrade() else {
            continue;
        };
        let matches_target = target_canonical.as_deref().is_some_and(|target| {
            hosted.read(cx).host().path.as_deref().is_some_and(|open| {
                let open_canon = std::fs::canonicalize(open).unwrap_or_else(|_| open.to_path_buf());
                open_canon == target
            })
        });
        if matches_target {
            let _ = entry.window.update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    hosted.host_mut().trigger_disk_check(window, cx);
                    cx.notify();
                });
            });
        } else {
            cx.notify(hosted.entity_id());
        }
    }
}

fn register_desktop_window(
    window: AnyWindowHandle,
    hosted: WeakEntity<HostedView<DesktopHost>>,
    view: WeakEntity<EditorView>,
    cx: &mut App,
) {
    if !cx.has_global::<DesktopWindows>() {
        cx.set_global(DesktopWindows::default());
    }
    let state = cx.global_mut::<DesktopWindows>();
    state
        .entries
        .retain(|entry| entry.window != window && entry.hosted.upgrade().is_some());
    state.entries.push(DesktopWindowEntry {
        window,
        hosted,
        view,
    });
}

fn finish_quit_sequence(cx: &mut App, should_quit: bool) {
    if cx.has_global::<DesktopWindows>() {
        cx.global_mut::<DesktopWindows>().quitting = false;
    }
    if cx.has_global::<DesktopUpdateGlobal>() {
        if should_quit {
            let _ = cx
                .global_mut::<DesktopUpdateGlobal>()
                .apply_staged_on_quit();
        } else {
            cx.global_mut::<DesktopUpdateGlobal>()
                .set_relaunch_on_quit(false);
        }
    }
    if should_quit {
        cx.quit();
    }
}

/// Handles an application quit request (`Cmd+Q` / `Ctrl+Q` / Quit menu), prompting Save / Don't
/// Save / Cancel for each window with unsaved edits before terminating the process.
pub fn request_quit(cx: &mut App) {
    if !cx.has_global::<DesktopWindows>() {
        cx.quit();
        return;
    }
    let remaining = {
        let state = cx.global_mut::<DesktopWindows>();
        if state.quitting {
            return;
        }
        state
            .entries
            .retain(|entry| entry.hosted.upgrade().is_some());
        if state.entries.is_empty() {
            Vec::new()
        } else {
            state.quitting = true;
            state.entries.clone()
        }
    };
    if remaining.is_empty() {
        cx.quit();
    } else {
        // Defer onto the next foreground turn so any active window/entity lease (for example
        // when triggered via `File -> Quit` or Menu Search inside `EditorShell::run`) is released
        // before `continue_quit_sequence` borrows each window to prompt for unsaved edits.
        cx.spawn(async move |cx| {
            cx.update(|cx| continue_quit_sequence(remaining, cx));
        })
        .detach();
    }
}

fn continue_quit_sequence(mut remaining: Vec<DesktopWindowEntry>, cx: &mut App) {
    while let Some(entry) = remaining.pop() {
        let Some(hosted) = entry.hosted.upgrade() else {
            continue;
        };
        let Some(view) = entry.view.upgrade() else {
            continue;
        };
        if !hosted.read(cx).host().has_unsaved_edits() {
            continue;
        }
        // A Drive window whose saves go on saves its edits, then goes on with the quit.
        let taken = hosted.update(cx, |hosted, cx| {
            hosted
                .host_mut()
                .save_drive_before_quit(&view, std::mem::take(&mut remaining), cx)
        });
        match taken {
            Ok(()) => return,
            Err(rest) => remaining = rest,
        }
        let title = hosted.read(cx).host().title.clone();
        let weak_hosted = entry.hosted.clone();
        let mut next_remaining = Some(remaining);
        let updated = entry.window.update(cx, |_, window, cx| {
            let decision = hosted.update(cx, |hosted, _| {
                hosted.host_mut().close_guard.on_close_request(true)
            });
            if decision == CloseDecision::WaitForPrompt {
                return false;
            }
            window.activate_window();
            let answer = window.prompt(
                PromptLevel::Warning,
                &format!("Save changes to \"{title}\" before quitting?"),
                Some("Your changes will be lost if you don't save them."),
                &["Save", "Don't Save", "Cancel"],
                cx,
            );
            let rest = next_remaining.take().unwrap_or_default();
            window
                .spawn(cx, async move |cx| {
                    let choice = ClosePromptChoice::from_button_index(answer.await.ok());
                    match choice {
                        ClosePromptChoice::DontSave => {
                            let _ = weak_hosted.update(cx, |hosted, _| {
                                hosted.host_mut().close_guard.confirm_close();
                            });
                            let _ = cx.update(|_, cx| continue_quit_sequence(rest, cx));
                        }
                        ClosePromptChoice::Cancel => {
                            let _ = weak_hosted.update(cx, |hosted, _| {
                                hosted.host_mut().close_guard.cancel_close();
                            });
                            let _ = cx.update(|_, cx| finish_quit_sequence(cx, false));
                        }
                        ClosePromptChoice::Save => {
                            let ok = save_before_closing(&weak_hosted, &view, cx).await;
                            if ok {
                                let _ = weak_hosted.update(cx, |hosted, _| {
                                    hosted.host_mut().close_guard.confirm_close();
                                });
                                let _ = cx.update(|_, cx| continue_quit_sequence(rest, cx));
                            } else {
                                let _ = weak_hosted.update(cx, |hosted, cx| {
                                    hosted.host_mut().close_guard.cancel_close();
                                    cx.notify();
                                });
                                let _ = cx.update(|_, cx| finish_quit_sequence(cx, false));
                            }
                        }
                    }
                })
                .detach();
            true
        });
        match updated {
            Ok(true) => return,
            Ok(false) => {
                // Prompt already open in this window; abort duplicate quit until user answers.
                finish_quit_sequence(cx, false);
                return;
            }
            Err(_) => {
                // Window already closed before update ran; keep scanning remaining entries.
                remaining = next_remaining.take().unwrap_or_default();
            }
        }
    }
    finish_quit_sequence(cx, true);
}

/// Applies the external-change policy: auto-reloads when clean, or prompts Reload / Keep Local
/// when unsaved local edits exist.
fn handle_external_modification(
    hosted: &mut HostedView<DesktopHost>,
    bytes: Vec<u8>,
    fingerprint: FileFingerprint,
    window: &mut Window,
    cx: &mut Context<HostedView<DesktopHost>>,
) {
    let dirty = hosted.host().saves.is_dirty();
    match hosted
        .host_mut()
        .disk_watch
        .on_external_modification(fingerprint.content_hash, dirty)
    {
        ExternalChangeAction::Ignore => {}
        ExternalChangeAction::AutoReload => {
            reload_from_bytes(hosted, &bytes, fingerprint, cx);
        }
        ExternalChangeAction::PromptConflict => {
            hosted.host_mut().pause_autosave_for_conflict();
            let title = hosted.host().title.clone();
            let view = hosted.view().clone();
            let answer = window.prompt(
                PromptLevel::Warning,
                &format!("\"{title}\" changed on disk"),
                Some(
                    "Another program (such as an AI agent) modified this file while you have \
                     unsaved changes. Reload from disk and discard your local changes, or keep \
                     your local version?",
                ),
                &["Reload from Disk", "Keep Local"],
                cx,
            );
            cx.spawn_in(window, async move |this, cx| {
                let choice = answer.await.ok();
                let _ = this.update(cx, |hosted, cx| {
                    if choice == Some(0) {
                        reload_from_bytes(hosted, &bytes, fingerprint, cx);
                        hosted
                            .host_mut()
                            .resume_autosave_after_conflict(false, &view, cx);
                    } else {
                        hosted.host_mut().disk_watch.keep_local(fingerprint);
                        hosted
                            .host_mut()
                            .resume_autosave_after_conflict(true, &view, cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// Replaces the open document in-place with externally updated `bytes`, resetting dirty state and
/// recording `fingerprint`.
fn reload_from_bytes(
    hosted: &mut HostedView<DesktopHost>,
    bytes: &[u8],
    fingerprint: FileFingerprint,
    cx: &mut Context<HostedView<DesktopHost>>,
) {
    if replace_from_bytes(hosted, bytes, cx) {
        hosted.host_mut().disk_watch.note_synced(fingerprint);
    } else {
        hosted.host_mut().disk_watch.keep_local(fingerprint);
    }
}

/// Replaces the open document in place with the DOCX file `bytes`, which then holds no unsaved
/// edit; `false`, with the document left as it was, when `bytes` do not open.
fn replace_from_bytes(
    hosted: &mut HostedView<DesktopHost>,
    bytes: &[u8],
    cx: &mut Context<HostedView<DesktopHost>>,
) -> bool {
    let (fonts, face_count) = {
        let host = hosted.host();
        (host.fonts.clone(), host.face_count)
    };
    let opened_at = now_ms();
    match DocSession::open_docx_bytes(fonts, face_count, bytes, Some(0)) {
        Ok(doc) => {
            let revision = DocumentRevision::of(doc.session());
            let version = doc.source().version();
            hosted.replace_document(doc, opened_at, cx);
            hosted.host_mut().saves = ExportTracker::opened_version(revision, version);
            cx.notify();
            true
        }
        Err(error) => {
            log_error(&format!("could not reload the changed document: {error:#}"));
            false
        }
    }
}

impl AppHost for DesktopHost {
    fn editing_access(&self) -> EditingAccess {
        self.room_role().map_or(EditingAccess::Edit, Role::access)
    }

    fn revision_author(&self, cx: &App) -> Option<String> {
        account::person_name(cx).or_else(|| system_user_name().clone())
    }

    fn on_attached(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let weak_close = cx.weak_entity();
        register_desktop_window(
            window.window_handle(),
            weak_close.clone(),
            view.downgrade(),
            cx,
        );
        ensure_update_global(self.config.clone(), Arc::clone(&self.platform), false, cx);
        Self::schedule_refresh_native_menus(cx);
        let close_view = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            weak_close
                .update(cx, |hosted, cx| {
                    hosted.host_mut().request_close(&close_view, window, cx)
                })
                .unwrap_or(true)
        });

        let bounds_sub = cx.observe_window_bounds(window, |hosted, window, _| {
            if let Some(saved) = SavedWindowBounds::from_gpui(window.window_bounds()) {
                hosted.host().config.update(|cfg| {
                    cfg.window_bounds = Some(saved);
                });
            }
        });

        let activation_sub = cx.observe_window_activation(window, |hosted, window, cx| {
            if window.is_window_active() {
                hosted.host_mut().trigger_disk_check(window, cx);
                hosted.host_mut().check_drive(window, cx);
            }
        });
        if self.drive.is_some() {
            self.start_drive_checks(window, cx);
        }

        // Flush any in-flight atomic save on the file lane before the app exits so a quit never
        // interrupts a pending write.
        let quit_sub = cx.on_app_quit(|hosted, _| {
            let flush = hosted.host_mut().file_lane.run(|| ());
            async move {
                let _ = flush.await;
            }
        });

        self.window_subscriptions = vec![bounds_sub, activation_sub, quit_sub];

        // Lightweight periodic poll so side-by-side CLI/MCP agent edits reload live even without
        // focus switching. Cancelled automatically when this window drops.
        self.poll_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(DISK_POLL_INTERVAL).await;
                let alive = this
                    .update_in(cx, |hosted, window, cx| {
                        hosted.host_mut().trigger_disk_check(window, cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        }));
    }

    fn hears_fonts_needed(&self) -> bool {
        false
    }

    /// A Drive window shares the reader's selection and view in its file's live room.
    fn hears_presence(&self) -> bool {
        self.drive.is_some()
    }

    fn presence_changed(&mut self, presence: &LocalPresence) {
        self.local_presence_changed(presence.clone());
    }

    fn first_frame(&mut self) {
        if let Some(callback) = self.on_first_frame.take() {
            callback();
        }
    }

    fn document_changed(&mut self, revision: DocumentRevision) {
        self.saves.edited(revision);
    }

    fn document_version_changed(&mut self, revision: DocumentRevision, version: VersionId) {
        self.saves.edited_version(revision, version);
    }

    fn document_replaced(&mut self, revision: DocumentRevision) {
        self.saves = ExportTracker::opened(revision);
    }

    fn document_version_replaced(&mut self, revision: DocumentRevision, version: VersionId) {
        self.saves = ExportTracker::opened_version(revision, version);
    }

    fn on_document_edited(
        &mut self,
        _revision: DocumentRevision,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if self.drive.is_some() {
            self.drive_edited(view, cx);
            self.room_moved(view, cx);
            return;
        }
        if self.autosave.on_edit(self.path.is_some()) == AutoSaveEditAction::ScheduleDebounce {
            self.schedule_autosave(view, cx);
        }
    }

    /// A Drive window always saves on its own and shows no AutoSave switch.
    fn auto_save_enabled(&self) -> Option<bool> {
        if self.drive.is_some() {
            return None;
        }
        Some(self.autosave.is_enabled())
    }

    fn set_auto_save(
        &mut self,
        enabled: bool,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if self.drive.is_some() {
            return;
        }
        match self.autosave.request_toggle(
            enabled,
            self.path.is_some(),
            self.saves.is_dirty(),
            self.saves.saving().is_some(),
        ) {
            AutoSaveToggleAction::NoOp => {}
            AutoSaveToggleAction::Disabled => {
                self.cancel_autosave_timer();
            }
            AutoSaveToggleAction::PromptSaveAs => {
                self.cancel_autosave_timer();
                self.save_as_inner(true, view, window, cx);
            }
            AutoSaveToggleAction::Enabled { flush_now } => {
                self.cancel_autosave_timer();
                if flush_now && let Some(path) = self.path.clone() {
                    self.save_to(view, path, cx);
                }
            }
        }
    }

    fn request_close(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        DesktopHost::request_close(self, view, window, cx)
    }

    fn recent_documents(&self) -> Vec<RecentDocument> {
        self.build_recent_documents()
    }

    fn open_recent_document(
        &mut self,
        path: &str,
        _window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let path_buf = PathBuf::from(path);
        if !path_buf.is_file() {
            self.config.update(|cfg| cfg.remove_recent(&path_buf));
            Self::schedule_refresh_native_menus(cx);
            return;
        }
        let fonts = self.fonts.clone();
        let face_count = self.face_count;
        let config = self.config.clone();
        let platform = Arc::clone(&self.platform);
        let preferred = cx.entity_id();
        let weak = cx.weak_entity();
        cx.defer(move |cx| {
            open_paths_with_platform(
                &fonts,
                face_count,
                vec![path_buf],
                Some(preferred),
                config,
                platform,
                cx,
            );
            if let Some(hosted) = weak.upgrade() {
                hosted.update(cx, |_, cx| DesktopHost::schedule_refresh_native_menus(cx));
            }
        });
    }

    fn remove_recent_document(&mut self, path: &str, cx: &mut Context<HostedView<Self>>) {
        self.config.update(|cfg| cfg.remove_recent(Path::new(path)));
        Self::schedule_refresh_native_menus(cx);
    }

    fn clear_recent_documents(&mut self, cx: &mut Context<HostedView<Self>>) {
        self.config.update(|cfg| cfg.clear_recent());
        Self::schedule_refresh_native_menus(cx);
    }

    fn list_folder(&self, folder: Option<&str>) -> FolderListing {
        self.build_folder_listing(folder)
    }

    fn live_agent_count(&self, cx: &App) -> usize {
        if cx.has_global::<ConnectedAgentsGlobal>() {
            cx.global::<ConnectedAgentsGlobal>().agents.len()
        } else {
            0
        }
    }

    fn agent_popover_info(&self, cx: &App) -> AgentPopoverInfo {
        AgentPopoverInfo {
            agents: connected_agents_snapshot(cx),
            mcp_executable: SharedString::from(agent_ipc::resolve_foffice_command()),
            current_file_path: self
                .path
                .as_deref()
                .map(|p| SharedString::from(p.to_string_lossy().into_owned())),
        }
    }

    fn update_pill(&self, cx: &App) -> Option<UpdatePillKind> {
        cx.try_global::<DesktopUpdateGlobal>()
            .and_then(|global| global.status().pill_kind())
    }

    fn about_updates_snapshot(&self, cx: &App) -> AboutUpdatesSnapshot {
        cx.try_global::<DesktopUpdateGlobal>()
            .map(DesktopUpdateGlobal::snapshot)
            .unwrap_or_default()
    }

    /// The account, with the Drive file of a Drive window marked in the Drive's listing.
    fn account_state(&self, cx: &App) -> Option<AccountState> {
        let mut state = account::account_state(cx)?;
        if let Some(handle) = self.drive_handle() {
            for entry in &mut state.drive.listing.entries {
                entry.is_current = entry.path.as_ref() == handle.as_str();
            }
        }
        Some(state)
    }

    /// Carries out the action after the effects of the moment, since it may reach every window's
    /// host, this one too.
    fn account_action(
        &mut self,
        action: AccountAction,
        _window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        cx.defer(move |cx| account::run_account_action(action, cx));
    }

    fn set_update_mode(&mut self, mode: UpdateMode, cx: &mut Context<HostedView<Self>>) {
        ensure_update_global(self.config.clone(), Arc::clone(&self.platform), false, cx);
        cx.global_mut::<DesktopUpdateGlobal>().set_mode(mode);
        notify_desktop_windows(cx);
    }

    fn check_for_updates_now(&mut self, _window: &mut Window, cx: &mut Context<HostedView<Self>>) {
        ensure_update_global(self.config.clone(), Arc::clone(&self.platform), false, cx);
        trigger_update_check(true, cx);
    }

    fn download_available_update(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        ensure_update_global(self.config.clone(), Arc::clone(&self.platform), false, cx);
        trigger_download_available(cx);
    }

    fn restart_to_apply_update(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if cx.has_global::<DesktopUpdateGlobal>() {
            cx.global_mut::<DesktopUpdateGlobal>()
                .set_relaunch_on_quit(true);
        }
        request_quit(cx);
    }

    fn mark_whats_new_presented(&mut self, cx: &mut Context<HostedView<Self>>) {
        if cx.has_global::<DesktopUpdateGlobal>() {
            cx.global_mut::<DesktopUpdateGlobal>().mark_presented();
        }
    }

    fn take_pending_whats_new(&mut self, cx: &mut Context<HostedView<Self>>) -> bool {
        if cx.has_global::<DesktopUpdateGlobal>() {
            cx.global_mut::<DesktopUpdateGlobal>()
                .take_pending_whats_new()
        } else {
            false
        }
    }

    fn unit_changed(&mut self, unit: MeasurementUnit) {
        self.config
            .update(|cfg| cfg.unit = Some(ConfigUnit::from(unit)));
    }

    fn theme_changed(&mut self, theme: ThemeMode) {
        self.config
            .update(|cfg| cfg.theme = Some(ConfigTheme::from(theme)));
    }

    fn zoom_changed(&mut self, zoom: ZoomLevel) {
        self.config
            .update(|cfg| cfg.zoom = Some(ConfigZoom::from(zoom)));
    }

    fn save_document(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        if self.drive.is_some() {
            self.save_drive_now(view, window, cx);
            return true;
        }
        self.cancel_autosave_timer();
        self.autosave.on_manual_save();
        match self.path.clone() {
            Some(path) => self.save_to(view, path, cx),
            None => self.save_as(view, window, cx),
        }
        true
    }

    fn pick_image(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        let dir = dialog::starting_directory(self.path.as_deref());
        let platform = Arc::clone(&self.platform);
        let view = view.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Some(path) = platform.pick_image_file(dir).await else {
                return;
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.insert_picture_path(&path, window, cx);
            });
        })
        .detach();
        true
    }

    fn chrome_config(&self) -> &ChromeConfig {
        &self.chrome_config
    }

    fn carry_out_custom(
        &mut self,
        id: &str,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        if id == SAVE_TO_DRIVE_ITEM_ID {
            self.save_window_to_drive(view, window, cx);
            return true;
        }
        if id == COMPARE_DOCUMENTS_ITEM_ID {
            self.compare_documents(view, window, cx);
            return true;
        }
        if id == CHECK_FOR_UPDATES_ITEM_ID {
            ensure_update_global(self.config.clone(), Arc::clone(&self.platform), false, cx);
            trigger_update_check(true, cx);
            return true;
        }
        id == WHATS_NEW_ITEM_ID
    }

    fn carry_out(
        &mut self,
        action: &HostAction,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        match action {
            HostAction::OpenUrl { url } => self.platform.open_url(url, cx),
            HostAction::NewDocument => {
                let fonts = self.fonts.clone();
                let face_count = self.face_count;
                let config = self.config.clone();
                let platform = Arc::clone(&self.platform);
                cx.defer(move |cx| {
                    open_window_with_platform(&fonts, face_count, None, config, platform, cx);
                });
            }
            HostAction::OpenFile => {
                let dir = dialog::starting_directory(self.path.as_deref());
                let platform = Arc::clone(&self.platform);
                cx.spawn(async move |this, cx| {
                    let paths = platform.pick_open_docx_files(dir).await;
                    if paths.is_empty() {
                        return;
                    }
                    let preferred = this.entity_id();
                    let open_ctx = this.read_with(cx, |hosted, _| {
                        let host = hosted.host();
                        (
                            host.fonts.clone(),
                            host.face_count,
                            host.config.clone(),
                            Arc::clone(&host.platform),
                        )
                    });
                    if let Ok((fonts, face_count, config, platform)) = open_ctx {
                        cx.update(|cx| {
                            open_paths_with_platform(
                                &fonts,
                                face_count,
                                paths,
                                Some(preferred),
                                config,
                                platform,
                                cx,
                            );
                            if let Some(hosted) = this.upgrade() {
                                hosted.update(cx, |_, cx| {
                                    DesktopHost::schedule_refresh_native_menus(cx);
                                });
                            }
                        });
                    }
                })
                .detach();
            }
            HostAction::OpenDocumentList => {
                // Handled in-app by `EditorShell`'s Documents panel when
                // `ChromeConfig::in_app_documents_panel` is enabled.
            }
            HostAction::ConnectAgent => {
                // Handled in-app by `EditorShell`'s Connect Agent popover when
                // `ChromeConfig::in_app_connect_agent_popover` is enabled.
            }
            HostAction::RenameDocument { title } => {
                if self.drive.is_some() {
                    self.rename_on_drive(title, window, cx);
                } else {
                    self.rename(title);
                    window.set_window_title(&self.title);
                }
                Self::schedule_refresh_native_menus(cx);
            }
            HostAction::DownloadDocx | HostAction::ExportDocx => {
                self.save_as(view, window, cx);
            }
            HostAction::ExportPdf => match PdfExportJob::capture(view.read(cx).doc()) {
                Ok(job) => {
                    let revision = job.revision();
                    let made = outcome_of(revision, self.pdf_lane.run(move || job.run()));
                    let pdf = async move { made.await.result.map_err(|error| error.to_string()) };
                    self.export(pdf, "pdf", cx);
                }
                Err(error) => log_error(&format!("cannot export the pdf file: {error}")),
            },
            HostAction::ExportText => {
                let text = view.read(cx).doc().write_text();
                self.export(ready(text.map_err(|error| format!("{error:#}"))), "txt", cx);
            }
            HostAction::ExportMarkdown => {
                let markdown = view.read(cx).doc().write_markdown();
                let markdown = markdown.map_err(|error| format!("{error:#}"));
                self.export(ready(markdown), "md", cx);
            }
            HostAction::Print => {
                self.print_document(view, window, cx);
            }
            HostAction::CloseDocument => {
                if self.request_close(view, window, cx) {
                    window.remove_window();
                }
            }
            HostAction::About => {
                // Handled in-app by `EditorShell`'s About & Updates dialog when
                // `ChromeConfig::in_app_about_and_updates` is enabled.
            }
            HostAction::Share | HostAction::MoveToTrash => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use futures::executor::block_on;

    use super::{
        CloseDecision, CloseGuard, ClosePromptChoice, DesktopHost, DiskWatchState, ExternalChange,
        ExternalChangeAction, FileFingerprint, check_disk_change, sanitize_title, title_of,
        unit_of_locale_variables, user_of_variables, write_atomic,
    };
    use crate::contract::{DocHost, HostActionKind, MeasurementUnit, SyncStatus};
    use crate::doc::DocSession;
    use crate::export::{DocumentRevision, DocxExportJob};
    use crate::host::AppHost as _;

    #[test]
    fn a_person_who_is_not_signed_in_takes_the_name_of_the_systems_user() {
        let user = |variables: &[(&str, &str)]| {
            user_of_variables(|name| {
                variables
                    .iter()
                    .find(|(each, _)| *each == name)
                    .map(|(_, value)| (*value).to_owned())
            })
        };
        assert_eq!(user(&[]), None);
        assert_eq!(user(&[("USER", "ada")]), Some("ada".to_owned()));
        assert_eq!(
            user(&[("USER", "ada"), ("USERNAME", "Grace")]),
            Some("Grace".to_owned())
        );
        assert_eq!(
            user(&[("USERNAME", "  "), ("USER", "ada")]),
            Some("ada".to_owned())
        );
    }

    #[test]
    fn a_window_starts_in_the_unit_of_the_first_locale_variable_that_is_set() {
        let unit = |variables: &[(&str, &str)]| {
            unit_of_locale_variables(|name| {
                variables
                    .iter()
                    .find(|(each, _)| *each == name)
                    .map(|(_, value)| (*value).to_owned())
            })
        };
        assert_eq!(unit(&[]), MeasurementUnit::Inches);
        assert_eq!(
            unit(&[("LANG", "de_DE.UTF-8")]),
            MeasurementUnit::Centimeters
        );
        assert_eq!(unit(&[("LANG", "en_US.UTF-8")]), MeasurementUnit::Inches);
        assert_eq!(
            unit(&[("LANG", "en_US.UTF-8"), ("LC_MEASUREMENT", "en_GB.UTF-8")]),
            MeasurementUnit::Centimeters
        );
        assert_eq!(
            unit(&[("LC_MEASUREMENT", "en_GB.UTF-8"), ("LC_ALL", "en_US.UTF-8")]),
            MeasurementUnit::Inches
        );
        assert_eq!(
            unit(&[("LC_ALL", ""), ("LANG", "tr_TR.UTF-8")]),
            MeasurementUnit::Centimeters
        );
        assert_eq!(unit(&[("LANG", "C.UTF-8")]), MeasurementUnit::Inches);
    }

    #[test]
    fn a_file_titles_its_document_and_a_new_document_counts_up() {
        assert_eq!(
            title_of(Path::new("/tmp/Quarterly plan.docx")),
            "Quarterly plan"
        );
        let first = DesktopHost::new(f_office_fonts::FontDb::new(), 0, None, DocumentRevision(0));
        let second = DesktopHost::new(f_office_fonts::FontDb::new(), 0, None, DocumentRevision(0));
        let first_number: usize = first.document_title()["Document".len()..]
            .parse()
            .expect("a number");
        assert!(first.document_title().starts_with("Document"));
        assert_eq!(
            second.document_title(),
            format!("Document{}", first_number + 1)
        );
    }

    #[test]
    fn the_desktop_draws_print_and_connect_agent_but_no_share_or_trash() {
        let host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some("/tmp/Quarterly plan.docx".into()),
            DocumentRevision(0),
        );
        assert_eq!(host.document_title(), "Quarterly plan");
        let capabilities = host.capabilities();
        for kind in [HostActionKind::Share, HostActionKind::MoveToTrash] {
            assert!(!capabilities.supports(kind), "{kind:?}");
        }
        assert!(capabilities.supports(HostActionKind::Print));
        assert!(capabilities.supports(HostActionKind::OpenDocumentList));
        assert!(capabilities.supports(HostActionKind::ConnectAgent));
    }

    #[test]
    fn a_desktop_file_is_local_and_modified_until_saved() {
        let path =
            std::env::temp_dir().join(format!("f-office-editor-local-{}.docx", std::process::id()));
        let mut host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some(path.clone()),
            DocumentRevision(0),
        );
        let local = |modified| SyncStatus::Local {
            path: Some(path.display().to_string()),
            modified,
        };
        assert_eq!(host.sync_status(), local(false));
        host.document_changed(DocumentRevision(1));
        assert_eq!(host.sync_status(), local(true));
        host.save_docx(b"docx").expect("the file saves");
        assert_eq!(host.sync_status(), local(false));
        std::fs::remove_file(&path).expect("the test's file goes");
        let new = DesktopHost::new(f_office_fonts::FontDb::new(), 0, None, DocumentRevision(0));
        assert_eq!(
            new.sync_status(),
            SyncStatus::Local {
                path: None,
                modified: false
            }
        );
    }

    #[test]
    fn a_desktop_save_marks_only_its_own_revision_saved() {
        let path = std::env::temp_dir().join(format!(
            "f-office-editor-background-save-{}.docx",
            std::process::id()
        ));
        let mut host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some(path.clone()),
            DocumentRevision(0),
        );
        let local = |modified| SyncStatus::Local {
            path: Some(path.display().to_string()),
            modified,
        };
        host.document_changed(DocumentRevision(1));
        let file = DocxExportJob {
            revision: DocumentRevision(1),
            bytes: b"revision 1".to_vec(),
        };
        let saved = host.start_save(file, None, path.clone());
        host.document_changed(DocumentRevision(2));
        let (outcome, ver, fp) = block_on(saved);
        host.finish_save(&outcome, ver, fp);
        assert_eq!(std::fs::read(&path).expect("the file"), b"revision 1");
        assert_eq!(host.sync_status(), local(true));

        let file = DocxExportJob {
            revision: DocumentRevision(2),
            bytes: b"revision 2".to_vec(),
        };
        let saved = host.start_save(file, None, path.clone());
        let (outcome, ver, fp) = block_on(saved);
        host.finish_save(&outcome, ver, fp);
        assert_eq!(host.sync_status(), local(false));

        host.document_changed(DocumentRevision(3));
        let file = DocxExportJob {
            revision: DocumentRevision(3),
            bytes: b"revision 3".to_vec(),
        };
        let nowhere = path.with_extension("missing").join("file.docx");
        let failed = host.start_save(file, None, nowhere);
        let (outcome, ver, fp) = block_on(failed);
        host.finish_save(&outcome, ver, fp);
        assert_eq!(host.sync_status(), local(true));
        assert_eq!(std::fs::read(&path).expect("the file"), b"revision 2");
        std::fs::remove_file(&path).expect("the test's file goes");
    }

    #[test]
    fn close_guard_allows_clean_windows_and_prompts_once_for_dirty_windows() {
        let mut guard = CloseGuard::default();
        assert_eq!(guard.on_close_request(false), CloseDecision::AllowImmediate);
        assert_eq!(guard.on_close_request(true), CloseDecision::PromptUser);
        assert_eq!(guard.on_close_request(true), CloseDecision::WaitForPrompt);

        guard.cancel_close();
        assert_eq!(guard.on_close_request(true), CloseDecision::PromptUser);

        guard.confirm_close();
        assert_eq!(guard.on_close_request(true), CloseDecision::AllowImmediate);

        assert_eq!(
            ClosePromptChoice::from_button_index(Some(0)),
            ClosePromptChoice::Save
        );
        assert_eq!(
            ClosePromptChoice::from_button_index(Some(1)),
            ClosePromptChoice::DontSave
        );
        assert_eq!(
            ClosePromptChoice::from_button_index(Some(2)),
            ClosePromptChoice::Cancel
        );
        assert_eq!(
            ClosePromptChoice::from_button_index(None),
            ClosePromptChoice::Cancel
        );
    }

    #[test]
    fn rename_rejects_path_traversal_and_avoids_doubled_docx_extension() {
        assert_eq!(
            sanitize_title("Quarterly.docx"),
            Some("Quarterly".to_owned())
        );
        assert_eq!(sanitize_title("  Plan.DOCX  "), Some("Plan".to_owned()));
        assert_eq!(sanitize_title("../escape"), None);
        assert_eq!(sanitize_title("sub/dir"), None);
        assert_eq!(sanitize_title(r"sub\dir"), None);
        assert_eq!(sanitize_title(".."), None);
        assert_eq!(sanitize_title("."), None);
        assert_eq!(sanitize_title("   "), None);

        let dir =
            std::env::temp_dir().join(format!("f-office-editor-rename-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let original = dir.join("Before.docx");
        std::fs::write(&original, b"docx").expect("write original");
        let mut host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some(original.clone()),
            DocumentRevision(0),
        );
        assert_eq!(host.suggested_file_name("pdf"), "Before.pdf");
        host.title = "Before.docx".to_owned();
        assert_eq!(host.suggested_file_name("docx"), "Before.docx");

        // Unsafe rename leaves path and title unchanged.
        host.rename("../escaped");
        assert_eq!(host.path(), Some(original.as_path()));
        assert!(original.exists());

        // Safe rename with redundant .docx suffix strips it and renames once.
        host.rename("After.docx");
        let expected = dir.join("After.docx");
        assert_eq!(host.document_title(), "After");
        assert_eq!(host.path(), Some(expected.as_path()));
        assert!(expected.exists());
        assert!(!original.exists());
        let _ = std::fs::remove_file(&expected);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn external_docx_overwrite_is_detected_and_reloaded_cleanly() {
        let dir =
            std::env::temp_dir().join(format!("f-office-editor-extreload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("collab.docx");

        let fonts = f_office_fonts::FontDb::new();
        let initial =
            DocSession::new(fonts.clone(), 0, vec!["Initial draft".to_owned()]).expect("v1 doc");
        let v1_job = DocxExportJob::capture(initial.session()).expect("capture v1");
        let v1_bytes = v1_job.bytes.clone();
        v1_job.write_file(&path).result.expect("atomic write v1");

        let fp1 = FileFingerprint::from_bytes(&path, &v1_bytes);
        let mut watch = DiskWatchState::new(Some(fp1));

        // No external change yet -> Unchanged.
        assert_eq!(check_disk_change(&path, &fp1), ExternalChange::Unchanged);

        // Simulate an external AI agent writing a revised .docx atomically on disk.
        let external = DocSession::new(
            fonts.clone(),
            0,
            vec!["Initial draft + agent edit".to_owned()],
        )
        .expect("v2 doc");
        let v2_job = DocxExportJob::capture(external.session()).expect("capture v2");
        write_atomic(&path, &v2_job.bytes).expect("atomic write v2");

        let ExternalChange::Modified { bytes, fingerprint } = check_disk_change(&path, &fp1) else {
            panic!("expected external modification to be detected");
        };
        assert_eq!(
            watch.on_external_modification(fingerprint.content_hash, false),
            ExternalChangeAction::AutoReload
        );

        let reloaded = DocSession::open_docx_bytes(fonts, 0, &bytes, Some(0)).expect("reload v2");
        let reloaded_text =
            String::from_utf8(reloaded.write_text().expect("plain text")).expect("utf8");
        assert!(
            reloaded_text.contains("agent edit"),
            "expected reloaded document to contain external edit, got: {reloaded_text:?}"
        );

        watch.note_synced(fingerprint);
        assert_eq!(
            check_disk_change(&path, &fingerprint),
            ExternalChange::Unchanged
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn desktop_window_persists_config_and_guards_dirty_close_and_quit(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::config::{ConfigTheme, ConfigUnit, ConfigZoom, DesktopConfigStore};
        use super::{DesktopWindows, open_window_with_config, request_quit};
        use crate::contract::{HostAction, ThemeMode, ZoomLevel};

        cx.update(gpui_component::init);

        let dir =
            std::env::temp_dir().join(format!("f-office-editor-gpui-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        let config_path = dir.join("config.json");
        let doc_path = dir.join("notes.docx");

        let fonts = f_office_fonts::FontDb::new();
        let initial =
            DocSession::new(fonts.clone(), 0, vec!["Desktop GPUI test".to_owned()]).expect("doc");
        let job = DocxExportJob::capture(initial.session()).expect("capture");
        job.write_file(&doc_path).result.expect("write docx");

        // Pre-seed persisted settings and confirm launch restores them and records the recent file.
        let store = DesktopConfigStore::open_at(config_path.clone());
        store.update(|cfg| {
            cfg.theme = Some(ConfigTheme::Dark);
            cfg.zoom = Some(ConfigZoom::Percent(125));
            cfg.unit = Some(ConfigUnit::Centimeters);
        });

        cx.update(|cx| {
            open_window_with_config(&fonts, 0, Some(doc_path.clone()), store.clone(), cx);
        });
        cx.run_until_parked();

        assert_eq!(cx.windows().len(), 1);
        let reloaded_cfg = DesktopConfigStore::open_at(config_path).snapshot();
        assert!(
            reloaded_cfg
                .recent_files
                .iter()
                .any(|p| p == &doc_path.to_string_lossy()),
            "opened docx should be recorded in recent_files: {:?}",
            reloaded_cfg.recent_files
        );

        // Grab the registered hosted view and verify persisted theme/zoom/unit took effect.
        let (window_handle, hosted) = cx.read(|cx| {
            let entry = cx
                .global::<DesktopWindows>()
                .entries
                .last()
                .expect("window registered");
            (entry.window, entry.hosted.upgrade().expect("hosted alive"))
        });
        cx.read(|cx| {
            let view = hosted.read(cx);
            assert_eq!(view.theme, ThemeMode::Dark);
            assert_eq!(view.zoom, ZoomLevel::Percent(125));
            assert_eq!(view.unit, MeasurementUnit::Centimeters);
        });

        // Mark the document dirty and verify Quit prompts and respects Cancel.
        hosted.update(cx, |hosted, _| {
            hosted.host_mut().document_changed(DocumentRevision(99));
        });
        cx.update(request_quit);
        cx.run_until_parked();
        assert!(
            cx.has_pending_prompt(),
            "dirty quit must prompt before exiting"
        );
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(
            cx.windows().len(),
            1,
            "canceling quit must keep window open"
        );
        assert!(
            !cx.read(|cx| cx.global::<DesktopWindows>().quitting),
            "canceling quit must clear quitting flag"
        );

        // Trigger CloseDocument on the dirty window: Cancel keeps it open, Don't Save closes it.
        let view_entity = cx.read(|cx| hosted.read(cx).view().clone());
        window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    let _ = hosted.host_mut().carry_out(
                        &HostAction::CloseDocument,
                        &view_entity,
                        window,
                        cx,
                    );
                });
            })
            .expect("window still open");
        cx.run_until_parked();
        assert!(
            cx.has_pending_prompt(),
            "dirty close must prompt Save / Don't Save / Cancel"
        );
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);

        window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    let _ = hosted.host_mut().carry_out(
                        &HostAction::CloseDocument,
                        &view_entity,
                        window,
                        cx,
                    );
                });
            })
            .expect("window still open");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Don't Save");
        cx.run_until_parked();
        assert!(
            cx.windows().is_empty(),
            "Don't Save must close the dirty window"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn native_fonts_resolve_word_families_to_metric_compatible_faces() {
        let (fonts, face_count) = crate::doc::load_native_system_fonts();
        assert!(
            face_count > 0,
            "native desktop fonts must include bundled Compatifont faces"
        );

        let doc = DocSession::new(
            fonts,
            face_count,
            vec!["Metric-compatible desktop font test".to_owned()],
        )
        .expect("open doc with native fonts");

        for (word_family, expected_cf) in [
            ("Arial", "Arimo CF"),
            ("Times New Roman", "Tinos CF"),
            ("Calibri", "Celeborn CF"),
            ("Cambria", "Caladea CF"),
            ("Aptos", "Intos CF"),
            ("Georgia", "Gelasio CF"),
            ("Courier New", "Curunír CF"),
        ] {
            assert!(
                doc.has_face_or_stand_in(word_family),
                "native fonts should satisfy {word_family} via metric-compatible fallback"
            );
            assert_eq!(
                doc.stand_in_family(word_family).as_deref(),
                Some(expected_cf),
                "unexpected stand-in family for {word_family}"
            );
        }
    }

    #[gpui::test]
    fn desktop_compare_documents_menu_item_opens_redline_window_with_tracked_changes(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::config::DesktopConfigStore;
        use super::redline::{COMPARE_DOCUMENTS_ITEM_ID, compare_docx_bytes};
        use super::{DesktopWindows, open_window_from_bytes};
        use crate::chrome::ChromeConfig;

        cx.update(gpui_component::init);

        // Default web/full ChromeConfig has no Compare documents item; desktop adds it under Tools.
        assert!(
            ChromeConfig::full()
                .custom_item(COMPARE_DOCUMENTS_ITEM_ID)
                .is_none()
        );
        let host = DesktopHost::new(f_office_fonts::FontDb::new(), 0, None, DocumentRevision(0));
        let item = host
            .chrome_config()
            .custom_item(COMPARE_DOCUMENTS_ITEM_ID)
            .expect("desktop host registers Compare documents menu item");
        assert_eq!(item.menu, crate::chrome::command_table::TopMenu::Tools);

        // Run single-engine redline and open the resulting tracked-changes DOCX in a new window.
        let fonts = f_office_fonts::FontDb::new();
        let orig_doc = DocSession::new(
            fonts.clone(),
            0,
            vec!["Seller delivers within 10 business days.".to_owned()],
        )
        .expect("orig");
        let rev_doc = DocSession::new(
            fonts.clone(),
            0,
            vec!["Seller delivers within 20 calendar days.".to_owned()],
        )
        .expect("rev");
        let orig_bytes = DocxExportJob::capture(orig_doc.session())
            .expect("cap orig")
            .bytes;
        let rev_bytes = DocxExportJob::capture(rev_doc.session())
            .expect("cap rev")
            .bytes;

        let compared = compare_docx_bytes(
            &orig_bytes,
            &rev_bytes,
            "Reviewer",
            Some("2026-12-20T15:00:00Z".to_owned()),
        )
        .expect("compare succeeds");
        assert!(compared.has_differences && compared.revision_count > 0);

        cx.update(|cx| {
            open_window_from_bytes(
                &fonts,
                0,
                "Compare - Original vs Revised".to_owned(),
                compared.docx,
                DesktopConfigStore::ephemeral(),
                cx,
            );
        });
        cx.run_until_parked();

        assert_eq!(cx.windows().len(), 1);
        let title = cx.read(|cx| {
            let entry = cx
                .global::<DesktopWindows>()
                .entries
                .last()
                .expect("redline window registered");
            entry
                .hosted
                .upgrade()
                .expect("hosted alive")
                .read(cx)
                .host()
                .document_title()
                .to_owned()
        });
        assert_eq!(title, "Compare - Original vs Revised");
    }

    #[test]
    fn autosave_state_machine_covers_defaults_flushes_untitled_trailing_and_conflicts() {
        use super::{
            AutoSaveEditAction, AutoSaveState, AutoSaveTimerAction, AutoSaveToggleAction,
            desktop_chrome_config,
        };
        use crate::chrome::ChromeConfig;

        // Default ChromeConfig (web/embedded) keeps unified_titlebar off; desktop enables it.
        assert!(!ChromeConfig::full().unified_titlebar);
        assert!(desktop_chrome_config().unified_titlebar);

        // Local files default to AutoSave OFF.
        let mut state = AutoSaveState::default();
        assert!(!state.is_enabled());
        assert_eq!(state.on_edit(true), AutoSaveEditAction::Ignore);
        assert_eq!(
            state.on_debounce_fired(true, true, false),
            AutoSaveTimerAction::Skip
        );

        // Untitled doc toggle ON prompts Save As; cancelling or failure keeps AutoSave OFF.
        assert_eq!(
            state.request_toggle(true, false, true, false),
            AutoSaveToggleAction::PromptSaveAs
        );
        assert!(!state.is_enabled());
        state.on_save_as_finished(false);
        assert!(!state.is_enabled());

        // Untitled Save As succeeding enables AutoSave.
        assert_eq!(
            state.request_toggle(true, false, true, false),
            AutoSaveToggleAction::PromptSaveAs
        );
        state.on_save_as_finished(true);
        assert!(state.is_enabled());

        // Toggle OFF disables AutoSave cleanly.
        assert_eq!(
            state.request_toggle(false, true, false, false),
            AutoSaveToggleAction::Disabled
        );
        assert!(!state.is_enabled());

        // Toggle ON on an existing dirty file flushes immediately.
        assert_eq!(
            state.request_toggle(true, true, true, false),
            AutoSaveToggleAction::Enabled { flush_now: true }
        );
        assert!(state.is_enabled());

        // Edits schedule debounce; timer fires StartSaveNow when idle.
        assert_eq!(state.on_edit(true), AutoSaveEditAction::ScheduleDebounce);
        assert_eq!(
            state.on_debounce_fired(true, true, false),
            AutoSaveTimerAction::StartSaveNow
        );

        // If debounce fires while a save is already in flight, defer until save finishes.
        assert_eq!(
            state.on_debounce_fired(true, true, true),
            AutoSaveTimerAction::DeferUntilSaveFinishes
        );
        // When the in-flight save completes and doc is still dirty, trigger one follow-up save.
        assert!(state.on_save_finished(true, true, true, false));
        // Second completion without another deferred edit does not loop.
        assert!(!state.on_save_finished(true, false, true, false));

        // Failed saves clear pending follow-up so we never spin on a read-only disk.
        assert_eq!(
            state.on_debounce_fired(true, true, true),
            AutoSaveTimerAction::DeferUntilSaveFinishes
        );
        assert!(!state.on_save_finished(true, true, false, false));

        // Manual save clears pending follow-up.
        assert_eq!(
            state.on_debounce_fired(true, true, true),
            AutoSaveTimerAction::DeferUntilSaveFinishes
        );
        state.on_manual_save();
        assert!(!state.on_save_finished(true, true, true, false));

        // External disk conflict pauses AutoSave until resolved.
        state.on_conflict_prompt_opened();
        assert!(state.is_conflict_paused());
        assert_eq!(state.on_edit(true), AutoSaveEditAction::Ignore);
        assert_eq!(
            state.on_debounce_fired(true, true, false),
            AutoSaveTimerAction::Skip
        );
        // Reload from disk resumes with clean document (no save needed).
        assert_eq!(
            state.on_conflict_resolved(false, true, false),
            AutoSaveEditAction::Ignore
        );
        assert!(!state.is_conflict_paused());
        // Keep local resumes and schedules debounced save if still dirty.
        state.on_conflict_prompt_opened();
        assert_eq!(
            state.on_conflict_resolved(true, true, true),
            AutoSaveEditAction::ScheduleDebounce
        );
    }

    #[gpui::test]
    fn desktop_autosave_defaults_off_flushes_on_enable_and_guards_linux_close(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::config::DesktopConfigStore;
        use super::{DesktopWindows, open_window_with_config};
        use crate::chrome::ChromeTarget as _;
        use crate::contract::EditorCommand;

        cx.executor().allow_parking();
        cx.executor().forbid_parking();
        cx.update(gpui_component::init);

        let dir = std::env::temp_dir().join(format!(
            "f-office-editor-autosave-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("notes.docx");

        let fonts = f_office_fonts::FontDb::new();
        let initial_doc =
            DocSession::new(fonts.clone(), 0, vec!["Original line".to_owned()]).expect("doc");
        let initial_bytes = DocxExportJob::capture(initial_doc.session())
            .expect("capture")
            .bytes;
        std::fs::write(&path, &initial_bytes).expect("write initial docx");

        cx.update(|cx| {
            open_window_with_config(
                &fonts,
                0,
                Some(path.clone()),
                DesktopConfigStore::ephemeral(),
                cx,
            );
        });
        cx.run_until_parked();

        let (window_handle, hosted) = cx.read(|cx| {
            let entry = cx
                .global::<DesktopWindows>()
                .entries
                .last()
                .expect("window registered");
            (entry.window, entry.hosted.upgrade().expect("hosted alive"))
        });

        // AutoSave starts OFF on opened local files.
        assert_eq!(
            cx.read(|cx| hosted.read(cx).auto_save_enabled()),
            Some(false)
        );

        // Editing while AutoSave is OFF marks the doc dirty without mutating disk.
        window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    let _ = hosted.dispatch(
                        EditorCommand::InsertText(" updated".to_owned()),
                        window,
                        cx,
                    );
                });
            })
            .expect("edit window");
        cx.run_until_parked();
        assert!(cx.read(|cx| hosted.read(cx).host().is_dirty()));
        assert_eq!(
            std::fs::read(&path).expect("read disk"),
            initial_bytes,
            "file on disk must not change while AutoSave is OFF"
        );

        // Linux CSD close guard intercepts a dirty window and prompts Save / Don't Save / Cancel.
        let allowed_close = window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| hosted.request_close(window, cx))
            })
            .expect("close request");
        assert!(!allowed_close, "dirty window close must be intercepted");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();

        // Toggling AutoSave ON immediately flushes the dirty revision atomically to disk and keeps
        // disk_watch in sync so the watcher does not treat our own write as an external edit.
        window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| hosted.set_auto_save(true, window, cx));
            })
            .expect("enable autosave");
        // Deterministically wait for the queued atomic save on file_lane to finish, then drain
        // the foreground continuation that calls `finish_save`.
        let flush = hosted.update(cx, |hosted, _| hosted.host_mut().file_lane.run(|| ()));
        let _ = block_on(flush);
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| hosted.read(cx).auto_save_enabled()),
            Some(true)
        );
        assert!(
            !cx.read(|cx| hosted.read(cx).host().is_dirty()),
            "toggling AutoSave ON must flush dirty local edits"
        );
        let saved_bytes = std::fs::read(&path).expect("read saved docx");
        assert_ne!(
            saved_bytes, initial_bytes,
            "atomic AutoSave flush must update the file on disk"
        );
        let last_known = cx
            .read(|cx| hosted.read(cx).host().disk_watch.last_known())
            .expect("fingerprint recorded");
        assert_eq!(
            check_disk_change(&path, &last_known),
            ExternalChange::Unchanged,
            "disk_watch must stay synced with our own AutoSave write"
        );

        // Turning AutoSave OFF keeps the file clean and stops future autosaves.
        window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| hosted.set_auto_save(false, window, cx));
            })
            .expect("disable autosave");
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| hosted.read(cx).auto_save_enabled()),
            Some(false)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn desktop_recent_documents_open_or_focus_and_remove_preserves_disk(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::config::DesktopConfigStore;
        use super::{DesktopWindows, desktop_chrome_config, open_window_with_config};
        use crate::chrome::{ChromeConfig, ChromeTarget as _};

        cx.update(gpui_component::init);

        // Web/embedded ChromeConfig leaves in_app_documents_panel off; desktop enables it.
        assert!(!ChromeConfig::full().in_app_documents_panel);
        assert!(desktop_chrome_config().in_app_documents_panel);

        let dir = std::env::temp_dir().join(format!(
            "f-office-editor-recent-docs-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let config_path = dir.join("config.json");
        let alpha_path = dir.join("alpha.docx");
        let beta_path = dir.join("beta.docx");
        let missing_path = dir.join("deleted.docx");

        let fonts = f_office_fonts::FontDb::new();
        let make_docx = |text: &str| {
            let doc = DocSession::new(fonts.clone(), 0, vec![text.to_owned()]).expect("doc");
            DocxExportJob::capture(doc.session())
                .expect("capture")
                .bytes
        };
        std::fs::write(&alpha_path, make_docx("Alpha body")).expect("write alpha");
        std::fs::write(&beta_path, make_docx("Beta body")).expect("write beta");

        let store = DesktopConfigStore::open_at(config_path);
        store.update(|cfg| {
            cfg.record_recent(&missing_path);
            cfg.record_recent(&beta_path);
        });

        // Open alpha.docx -> records alpha as most recent and marks it current.
        cx.update(|cx| {
            open_window_with_config(&fonts, 0, Some(alpha_path.clone()), store.clone(), cx);
        });
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);

        let (window_handle, hosted) = cx.read(|cx| {
            let entry = cx
                .global::<DesktopWindows>()
                .entries
                .last()
                .expect("window registered");
            (entry.window, entry.hosted.upgrade().expect("hosted alive"))
        });

        // Missing file is omitted; alpha is marked current; beta is present with metadata.
        let recent = cx.read(|cx| hosted.read(cx).recent_documents());
        assert_eq!(recent.len(), 2, "missing file must be filtered out");
        assert_eq!(recent[0].title.as_ref(), "alpha");
        assert!(recent[0].is_current);
        assert!(!recent[0].folder.is_empty());
        assert!(!recent[0].modified_label.is_empty());
        assert_eq!(recent[1].title.as_ref(), "beta");
        assert!(!recent[1].is_current);

        // Opening an already-open document focuses the existing window instead of opening a second.
        let alpha_str = recent[0].path.clone();
        let beta_str = recent[1].path.clone();
        window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    hosted.open_recent_document(alpha_str.as_ref(), window, cx);
                });
            })
            .expect("open already-open recent");
        cx.run_until_parked();
        assert_eq!(
            cx.windows().len(),
            1,
            "clicking an already-open recent document must focus it rather than open a duplicate"
        );

        // Opening a different recent document opens a new window for it.
        window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    hosted.open_recent_document(beta_str.as_ref(), window, cx);
                });
            })
            .expect("open beta recent");
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2);

        // Removing beta from recent updates config without deleting beta.docx on disk.
        window_handle
            .update(cx, |_, _, cx| {
                hosted.update(cx, |hosted, cx| {
                    hosted.remove_recent_document(beta_str.as_ref(), cx);
                });
            })
            .expect("remove beta recent");
        cx.run_until_parked();
        let after_remove = cx.read(|cx| hosted.read(cx).recent_documents());
        assert_eq!(after_remove.len(), 1);
        assert_eq!(after_remove[0].title.as_ref(), "alpha");
        assert!(
            beta_path.is_file(),
            "removing a file from recent list must never delete it on disk"
        );

        // Clearing recent empties the list while keeping all files on disk.
        window_handle
            .update(cx, |_, _, cx| {
                hosted.update(cx, |hosted, cx| {
                    hosted.clear_recent_documents(cx);
                });
            })
            .expect("clear recent");
        cx.run_until_parked();
        assert!(cx.read(|cx| hosted.read(cx).recent_documents()).is_empty());
        assert!(alpha_path.is_file() && beta_path.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn desktop_help_check_for_updates_menu_and_managed_package_prompt(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::path::PathBuf;
        use std::sync::Arc;

        use super::config::DesktopConfigStore;
        use super::platform::{TempDesktopPlatform, TempUpdateBehavior};
        use super::update_controller::{DesktopUpdateGlobal, trigger_update_check};
        use super::updater::{CHECK_FOR_UPDATES_ITEM_ID, WHATS_NEW_ITEM_ID};
        use super::{DesktopWindows, open_window_with_platform};
        use crate::chrome::command_table::TopMenu;
        use crate::chrome::{ChromeConfig, UpdateMode, UpdateStatus};

        cx.update(gpui_component::init);

        // Web/embedded ChromeConfig has neither Check for updates nor What's New; desktop adds both under Help.
        assert!(
            ChromeConfig::full()
                .custom_item(CHECK_FOR_UPDATES_ITEM_ID)
                .is_none()
        );
        assert!(
            ChromeConfig::full()
                .custom_item(WHATS_NEW_ITEM_ID)
                .is_none()
        );
        let host = DesktopHost::new(f_office_fonts::FontDb::new(), 0, None, DocumentRevision(0));
        assert!(host.chrome_config().in_app_about_and_updates);
        let check_item = host
            .chrome_config()
            .custom_item(CHECK_FOR_UPDATES_ITEM_ID)
            .expect("desktop host registers Check for updates menu item");
        assert_eq!(check_item.menu, TopMenu::Help);
        let whats_new = host
            .chrome_config()
            .custom_item(WHATS_NEW_ITEM_ID)
            .expect("desktop host registers What's New menu item");
        assert_eq!(whats_new.menu, TopMenu::Help);

        let root = std::env::temp_dir().join(format!(
            "f-office-desktop-updater-ui-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&root);
        let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
        platform.set_update_behavior(TempUpdateBehavior::ManagedByPackageManager {
            manager: "apt",
            upgrade_command: "sudo apt update && sudo apt upgrade f-office",
            binary: PathBuf::from("/usr/libexec/f-office-desktop"),
            latest_version: None,
            notes: String::new(),
        });

        let fonts = f_office_fonts::FontDb::new();
        let config = DesktopConfigStore::ephemeral();
        cx.update(|cx| {
            open_window_with_platform(
                &fonts,
                0,
                None,
                config.clone(),
                Arc::clone(&platform) as Arc<dyn super::platform::DesktopPlatform>,
                cx,
            );
        });
        cx.run_until_parked();
        assert!(cx.read(|cx| !cx.global::<DesktopWindows>().entries.is_empty()));

        // 1. Linux /usr/libexec/f-office-desktop managed by apt transitions cleanly to
        //    ManagedByPackageManager with the channel's upgrade command (no ad-hoc modal alert).
        cx.update(|cx| trigger_update_check(true, cx));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        let status = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
        assert_eq!(
            status,
            UpdateStatus::ManagedByPackageManager {
                manager: "apt".into(),
                upgrade_command: "sudo apt update && sudo apt upgrade f-office".into(),
                latest_version: None,
            }
        );

        // 2. Manual check with an error surfaces UpdateStatus::Error cleanly without ad-hoc prompt.
        platform.set_update_behavior(TempUpdateBehavior::Error("no signing key".to_owned()));
        cx.update(|cx| trigger_update_check(true, cx));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        let status = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
        assert_eq!(
            status,
            UpdateStatus::Error {
                message: "no signing key".into()
            }
        );

        // 3. UpdateMode::Off skips background checks (manual=false) while allowing manual checks.
        let checks_before = platform.snapshot().update_checks.len();
        cx.update(|cx| {
            cx.global_mut::<DesktopUpdateGlobal>()
                .set_mode(UpdateMode::Off);
            trigger_update_check(false, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            platform.snapshot().update_checks.len(),
            checks_before,
            "UpdateMode::Off must skip background update checks"
        );

        platform.set_update_behavior(TempUpdateBehavior::UpToDate);
        cx.update(|cx| trigger_update_check(true, cx));
        cx.run_until_parked();
        assert_eq!(platform.snapshot().update_checks.len(), checks_before + 1);
        assert_eq!(
            cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone()),
            UpdateStatus::UpToDate
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn minimal_legacy_doc_bytes(ascii_text: &str) -> Vec<u8> {
        let text_len = u32::try_from(ascii_text.len()).expect("short text");
        let fc_min: u32 = 2048;
        let mut word_doc = vec![0u8; 4096];
        word_doc[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes()); // wIdent
        word_doc[2..4].copy_from_slice(&0x00C1u16.to_le_bytes()); // nFib Word 97
        word_doc[24..28].copy_from_slice(&fc_min.to_le_bytes()); // fcMin
        word_doc[28..32].copy_from_slice(&(fc_min + text_len).to_le_bytes()); // fcMac
        word_doc[32..34].copy_from_slice(&14u16.to_le_bytes()); // csw = 14
        word_doc[62..64].copy_from_slice(&22u16.to_le_bytes()); // cslw = 22
        word_doc[64 + 12..64 + 16].copy_from_slice(&text_len.to_le_bytes()); // ccpText
        word_doc[152..154].copy_from_slice(&93u16.to_le_bytes()); // cbRgFcLcb = 93
        // Clx in 0Table at offset 0: 0x02 + lcb (16) + 2 CPs (0, text_len) + 1 PCD (8 bytes)
        let mut table = vec![0u8; 4096];
        let mut clx = vec![0x02u8];
        clx.extend_from_slice(&16u32.to_le_bytes());
        clx.extend_from_slice(&0u32.to_le_bytes());
        clx.extend_from_slice(&text_len.to_le_bytes());
        let fc_compressed = (fc_min << 1) | 0x4000_0000;
        clx.extend_from_slice(&0u16.to_le_bytes());
        clx.extend_from_slice(&fc_compressed.to_le_bytes());
        clx.extend_from_slice(&0u16.to_le_bytes());
        let clx_len = u32::try_from(clx.len()).expect("clx len");
        table[..clx.len()].copy_from_slice(&clx);
        let clx_pair = 154 + 33 * 8;
        word_doc[clx_pair..clx_pair + 4].copy_from_slice(&0u32.to_le_bytes());
        word_doc[clx_pair + 4..clx_pair + 8].copy_from_slice(&clx_len.to_le_bytes());
        word_doc[fc_min as usize..fc_min as usize + ascii_text.len()]
            .copy_from_slice(ascii_text.as_bytes());

        // Minimal CFB v3 container: Header + FAT (sec 0) + Dir (sec 1) + WordDocument (sec 2..10) + 0Table (sec 10..18)
        let mut cfb = vec![0u8; 512 * 19];
        cfb[0..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
        cfb[24..26].copy_from_slice(&0x003Eu16.to_le_bytes());
        cfb[26..28].copy_from_slice(&0x0003u16.to_le_bytes());
        cfb[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
        cfb[30..32].copy_from_slice(&9u16.to_le_bytes());
        cfb[32..34].copy_from_slice(&6u16.to_le_bytes());
        cfb[44..48].copy_from_slice(&1u32.to_le_bytes()); // csectFat = 1
        cfb[48..52].copy_from_slice(&1u32.to_le_bytes()); // sectDirStart = 1
        cfb[56..60].copy_from_slice(&4096u32.to_le_bytes());
        cfb[60..64].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
        cfb[68..72].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
        cfb[76..80].copy_from_slice(&0u32.to_le_bytes()); // DIFAT[0] = sector 0
        for i in 1..109 {
            cfb[76 + i * 4..80 + i * 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        }
        // FAT at sector 0 (offset 512)
        let mut fat = vec![0xFFFF_FFFFu32; 128];
        fat[0] = 0xFFFF_FFFD; // FATSECT
        fat[1] = 0xFFFF_FFFE; // ENDOFCHAIN (Dir)
        for (s, entry) in fat.iter_mut().enumerate().take(9).skip(2) {
            *entry = u32::try_from(s + 1).expect("sec");
        }
        fat[9] = 0xFFFF_FFFE;
        for (s, entry) in fat.iter_mut().enumerate().take(17).skip(10) {
            *entry = u32::try_from(s + 1).expect("sec");
        }
        fat[17] = 0xFFFF_FFFE;
        for (i, &v) in fat.iter().enumerate() {
            cfb[512 + i * 4..516 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        // Directory at sector 1 (offset 1024): Root (0), WordDocument (1), 0Table (2)
        let write_dir = |buf: &mut [u8],
                         idx: usize,
                         name: &str,
                         kind: u8,
                         start: u32,
                         size: u32,
                         child: u32,
                         right: u32| {
            let off = 1024 + idx * 128;
            let units: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            for (k, u) in units.iter().enumerate() {
                buf[off + k * 2..off + k * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            buf[off + 64..off + 66]
                .copy_from_slice(&(u16::try_from(units.len() * 2).expect("len")).to_le_bytes());
            buf[off + 66] = kind;
            buf[off + 67] = 1; // black
            buf[off + 68..off + 72].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
            buf[off + 72..off + 76].copy_from_slice(&right.to_le_bytes());
            buf[off + 76..off + 80].copy_from_slice(&child.to_le_bytes());
            buf[off + 116..off + 120].copy_from_slice(&start.to_le_bytes());
            buf[off + 120..off + 124].copy_from_slice(&size.to_le_bytes());
        };
        write_dir(&mut cfb, 0, "Root Entry", 5, 0xFFFF_FFFE, 0, 1, 0xFFFF_FFFF);
        write_dir(&mut cfb, 1, "WordDocument", 2, 2, 4096, 0xFFFF_FFFF, 2);
        write_dir(&mut cfb, 2, "0Table", 2, 10, 4096, 0xFFFF_FFFF, 0xFFFF_FFFF);
        cfb[512 * 3..512 * 11].copy_from_slice(&word_doc);
        cfb[512 * 11..512 * 19].copy_from_slice(&table);
        cfb
    }

    #[test]
    fn opening_legacy_doc_upgrades_in_memory_and_detaches_path() {
        let legacy = minimal_legacy_doc_bytes("Legacy agreement text.\r");
        let path = std::path::PathBuf::from("/tmp/LegacyContract.doc");
        let super::PreparedDocumentBytes {
            path: effective_path,
            title_override: title,
            bytes: upgraded,
        } = super::prepare_opened_bytes(Some(path), legacy).expect("legacy .doc converts");

        assert!(
            effective_path.is_none(),
            "upgraded .doc must detach on-disk path so Save prompts Save As .docx"
        );
        assert_eq!(title.as_deref(), Some("LegacyContract"));
        assert!(!f_office::is_ole_compound_file(&upgraded));
        assert!(upgraded.starts_with(b"PK\x03\x04"));

        let mut host = DesktopHost::with_state(
            f_office_fonts::FontDb::new(),
            0,
            effective_path,
            DocumentRevision::default(),
            super::DesktopConfigStore::ephemeral(),
            None,
        );
        if let Some(t) = title {
            host.title = t;
        }
        assert_eq!(host.suggested_file_name("docx"), "LegacyContract.docx");
        assert!(
            host.save_docx(b"must not overwrite").is_err(),
            "direct save must refuse when path is detached"
        );
    }

    #[test]
    fn compare_documents_supports_legacy_doc_inputs() {
        let legacy = minimal_legacy_doc_bytes("Pay within 30 days.\r");
        let fonts = f_office_fonts::FontDb::new();
        let revised_doc =
            DocSession::new(fonts, 0, vec!["Pay within 45 days.".to_owned()]).expect("doc");
        let revised = DocxExportJob::capture(revised_doc.session())
            .expect("export")
            .bytes;

        let out = super::compare_docx_bytes(
            &legacy,
            &revised,
            "Counsel",
            Some("2026-12-21T00:00:00Z".to_owned()),
        )
        .expect("compare legacy .doc against .docx");
        assert!(out.has_differences);
        assert!(out.revision_count > 0);
    }

    #[gpui::test]
    fn desktop_rename_document_refreshes_macos_native_menus_without_double_lease(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::config::DesktopConfigStore;
        use super::{DesktopWindows, open_window_with_config};
        use crate::chrome::ChromeTarget as _;
        use crate::chrome::browser_keys::{KeyHost, TestKeyHost};
        use crate::contract::HostAction;

        // Simulate macOS desktop so `bind_keys` installs native menus and `KeysBound` is active,
        // exercising the exact double-lease path that crashed macOS on title Enter before the fix.
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.set_global(TestKeyHost(KeyHost {
                os: gpui::OperatingSystem::Mac,
                browser: false,
            }));
        });

        let dir = std::env::temp_dir().join(format!(
            "f-office-editor-macos-rename-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let original_path = dir.join("original.docx");
        let renamed_path = dir.join("renamed.docx");

        let fonts = f_office_fonts::FontDb::new();
        let initial_doc =
            DocSession::new(fonts.clone(), 0, vec!["Hello macOS rename".to_owned()]).expect("doc");
        let bytes = DocxExportJob::capture(initial_doc.session())
            .expect("capture")
            .bytes;
        std::fs::write(&original_path, &bytes).expect("write original docx");

        let store = DesktopConfigStore::open_at(dir.join("config.json"));
        cx.update(|cx| {
            open_window_with_config(&fonts, 0, Some(original_path.clone()), store.clone(), cx);
        });
        cx.run_until_parked();

        let (window_handle, hosted) = cx.read(|cx| {
            let entry = cx
                .global::<DesktopWindows>()
                .entries
                .last()
                .expect("window registered");
            (entry.window, entry.hosted.upgrade().expect("hosted alive"))
        });

        // Trigger the exact `HostedView::host_action` -> `DesktopHost::carry_out` rename path.
        // Previously this panicked at `gpui entity_map.rs` with a double lease on HostedView.
        window_handle
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    hosted.host_action(
                        HostAction::RenameDocument {
                            title: "renamed".to_owned(),
                        },
                        window,
                        cx,
                    );
                });
            })
            .expect("rename document without double-lease panic");
        cx.run_until_parked();

        assert!(!original_path.exists(), "original file moved");
        assert!(renamed_path.is_file(), "renamed file exists on disk");
        assert_eq!(
            cx.read(|cx| hosted.read(cx).host().document_title().to_owned()),
            "renamed"
        );
        let recent = cx.read(|cx| hosted.read(cx).recent_documents());
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].title.as_ref(), "renamed");
        assert!(recent[0].is_current);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn folder_explorer_filters_sorts_builds_crumbs_and_clamps_to_temp_floor(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::{DesktopConfigStore, DesktopWindows, open_window_with_platform};
        use crate::chrome::{ChromeTarget as _, FolderEntryKind};
        use crate::host::desktop::platform::{DesktopPlatform, TempDesktopPlatform};
        use std::sync::Arc;

        cx.update(gpui_component::init);
        let dir = std::env::temp_dir().join(format!(
            "f-office-editor-folder-explorer-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let sub_b = dir.join("beta-folder");
        let sub_a = dir.join("Alpha-Folder");
        let hidden_dir = dir.join(".git");
        std::fs::create_dir_all(&sub_a).expect("sub_a");
        std::fs::create_dir_all(&sub_b).expect("sub_b");
        std::fs::create_dir_all(&hidden_dir).expect("hidden_dir");

        let fonts = f_office_fonts::FontDb::new();
        let initial_doc =
            DocSession::new(fonts.clone(), 0, vec!["Explorer doc".to_owned()]).expect("doc");
        let bytes = DocxExportJob::capture(initial_doc.session())
            .expect("capture")
            .bytes;

        let active_doc = dir.join("report.docx");
        let legacy_doc = dir.join("archive.DOC");
        let ignored_txt = dir.join("notes.txt");
        let hidden_doc = dir.join(".hidden.docx");
        let lock_doc = dir.join("~$report.docx");
        let nested_doc = sub_a.join("Nested.docx");
        std::fs::write(&active_doc, &bytes).expect("active_doc");
        std::fs::write(&legacy_doc, &bytes).expect("legacy_doc");
        std::fs::write(&ignored_txt, b"plain text").expect("ignored_txt");
        std::fs::write(&hidden_doc, &bytes).expect("hidden_doc");
        std::fs::write(&lock_doc, &bytes).expect("lock_doc");
        std::fs::write(&nested_doc, &bytes).expect("nested_doc");

        let store = DesktopConfigStore::open_at(dir.join("config.json"));
        let platform: Arc<dyn DesktopPlatform> = Arc::new(TempDesktopPlatform::new(dir.clone()));
        cx.update(|cx| {
            open_window_with_platform(
                &fonts,
                0,
                Some(active_doc.clone()),
                store.clone(),
                Arc::clone(&platform),
                cx,
            );
        });
        cx.run_until_parked();

        let hosted = cx.read(|cx| {
            cx.global::<DesktopWindows>()
                .entries
                .last()
                .expect("window registered")
                .hosted
                .upgrade()
                .expect("hosted alive")
        });

        // Default listing starts at active document's folder (= temp floor), hides dotfiles / ~$ /
        // non-Word files, sorts folders before documents case-insensitively, and marks current doc.
        let root_listing = cx.read(|cx| hosted.read(cx).list_folder(None));
        assert!(root_listing.error.is_none());
        assert_eq!(root_listing.parent, None, "clamped at temp floor");
        assert_eq!(root_listing.crumbs.len(), 1);
        assert_eq!(root_listing.crumbs[0].label.as_ref(), "~");
        let names: Vec<(&str, FolderEntryKind, bool)> = root_listing
            .entries
            .iter()
            .map(|e| (e.name.as_ref(), e.kind, e.is_current))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Alpha-Folder", FolderEntryKind::Folder, false),
                ("beta-folder", FolderEntryKind::Folder, false),
                ("archive.DOC", FolderEntryKind::Document, false),
                ("report.docx", FolderEntryKind::Document, true),
            ]
        );

        // Drilling into Alpha-Folder adds a breadcrumb and exposes parent back to root.
        let sub_listing = cx.read(|cx| hosted.read(cx).list_folder(Some(&sub_a.to_string_lossy())));
        assert!(sub_listing.error.is_none());
        assert_eq!(
            sub_listing.parent.as_deref(),
            Some(dir.to_string_lossy().as_ref())
        );
        let crumb_labels: Vec<&str> = sub_listing
            .crumbs
            .iter()
            .map(|c| c.label.as_ref())
            .collect();
        assert_eq!(crumb_labels, vec!["~", "Alpha-Folder"]);
        assert_eq!(sub_listing.entries.len(), 1);
        assert_eq!(sub_listing.entries[0].name.as_ref(), "Nested.docx");
        assert_eq!(sub_listing.entries[0].kind, FolderEntryKind::Document);

        // Attempting to traverse above temp floor clamps cleanly to temp floor.
        let escaped = cx.read(|cx| hosted.read(cx).list_folder(Some("/")));
        assert_eq!(escaped.current.as_ref(), dir.to_string_lossy().as_ref());
        assert_eq!(escaped.parent, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn pristine_blank_replaced_in_place_reuses_document1_and_dedups_open_paths(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;

        use super::{
            DesktopConfigStore, DesktopWindows, open_paths_with_platform, open_window_from_bytes,
            open_window_with_platform,
        };
        use crate::chrome::ChromeTarget as _;
        use crate::contract::{EditorCommand, HostAction};
        use crate::host::desktop::platform::{DesktopPlatform, TempDesktopPlatform};

        cx.update(gpui_component::init);
        let dir = std::env::temp_dir().join(format!(
            "f-office-editor-pristine-ux-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        let fonts = f_office_fonts::FontDb::new();
        let make_docx = |text: &str| {
            let doc = DocSession::new(fonts.clone(), 0, vec![text.to_owned()]).expect("doc");
            DocxExportJob::capture(doc.session())
                .expect("capture")
                .bytes
        };
        let alpha_path = dir.join("alpha.docx");
        let beta_path = dir.join("beta.docx");
        let gamma_path = dir.join("gamma.docx");
        std::fs::write(&alpha_path, make_docx("Alpha body")).expect("alpha");
        std::fs::write(&beta_path, make_docx("Beta body")).expect("beta");
        std::fs::write(&gamma_path, make_docx("Gamma body")).expect("gamma");

        let store = DesktopConfigStore::open_at(dir.join("config.json"));
        let platform: Arc<dyn DesktopPlatform> = Arc::new(TempDesktopPlatform::new(dir.clone()));

        // 1. Open a fresh blank Document1 -> pristine_blank == true.
        cx.update(|cx| {
            open_window_with_platform(&fonts, 0, None, store.clone(), Arc::clone(&platform), cx);
        });
        cx.run_until_parked();
        let (win1, hosted1, view1) = cx.read(|cx| {
            let entry = cx.global::<DesktopWindows>().entries.last().expect("win1");
            (
                entry.window,
                entry.hosted.upgrade().expect("hosted1"),
                entry.view.upgrade().expect("view1"),
            )
        });
        assert_eq!(
            cx.read(|cx| hosted1.read(cx).host().document_title().to_owned()),
            "Document1"
        );
        assert!(cx.read(|cx| hosted1.read(cx).host().is_pristine_blank()));

        // 2. Typing makes Document1 dirty (not pristine); Undo back to initial state makes it
        // clean and pristine again; Redo dirty; Undo clean; branching edit dirty; Undo clean.
        win1.update(cx, |_, _, cx| {
            view1.update(cx, |view, cx| {
                let _ = view.dispatch(EditorCommand::InsertText("x".to_owned()), cx);
            });
        })
        .expect("type x");
        cx.run_until_parked();
        assert!(cx.read(|cx| hosted1.read(cx).host().is_dirty()));
        assert!(!cx.read(|cx| hosted1.read(cx).host().is_pristine_blank()));

        win1.update(cx, |_, _, cx| {
            view1.update(cx, |view, cx| {
                let _ = view.dispatch(EditorCommand::Undo, cx);
            });
        })
        .expect("undo x");
        cx.run_until_parked();
        assert!(
            !cx.read(|cx| hosted1.read(cx).host().is_dirty()),
            "undo back to initial version must clear dirty"
        );
        assert!(cx.read(|cx| hosted1.read(cx).host().is_pristine_blank()));

        // Branching edit after undo -> dirty again, then undo -> clean again.
        win1.update(cx, |_, _, cx| {
            view1.update(cx, |view, cx| {
                let _ = view.dispatch(EditorCommand::InsertText("y".to_owned()), cx);
            });
        })
        .expect("branch y");
        cx.run_until_parked();
        assert!(cx.read(|cx| hosted1.read(cx).host().is_dirty()));
        win1.update(cx, |_, _, cx| {
            view1.update(cx, |view, cx| {
                let _ = view.dispatch(EditorCommand::Undo, cx);
            });
        })
        .expect("undo y");
        cx.run_until_parked();
        assert!(!cx.read(|cx| hosted1.read(cx).host().is_dirty()));
        assert!(cx.read(|cx| hosted1.read(cx).host().is_pristine_blank()));

        // 3. Multi-file open from pristine Document1 (via unified helper): first file replaces
        // Document1 in place, second file opens a new window -> 2 windows total (alpha + beta).
        let entity1 = hosted1.entity_id();
        cx.update(|cx| {
            open_paths_with_platform(
                &fonts,
                0,
                vec![alpha_path.clone(), beta_path.clone()],
                Some(entity1),
                store.clone(),
                Arc::clone(&platform),
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| cx.global::<DesktopWindows>().entries.len()),
            2,
            "first file must replace pristine Document1 in place; second opens a new window"
        );
        assert_eq!(
            cx.read(|cx| hosted1.read(cx).host().document_title().to_owned()),
            "alpha"
        );
        assert_eq!(
            cx.read(|cx| hosted1.read(cx).host().path().map(Path::to_path_buf)),
            Some(alpha_path.clone())
        );
        assert!(!cx.read(|cx| hosted1.read(cx).host().is_pristine_blank()));
        assert!(!cx.read(|cx| hosted1.read(cx).host().is_dirty()));

        // 4. Re-opening alpha via OS-level IPC/open_urls deduplicates (still 2 windows).
        cx.update(|cx| {
            open_paths_with_platform(
                &fonts,
                0,
                vec![alpha_path.clone()],
                None,
                store.clone(),
                Arc::clone(&platform),
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| cx.global::<DesktopWindows>().entries.len()),
            2,
            "opening already-open path via OS open_urls/IPC must focus existing window"
        );

        // 5. Creating a new blank document reuses `Document1` (not burned to Document2!).
        cx.update(|cx| {
            open_window_with_platform(&fonts, 0, None, store.clone(), Arc::clone(&platform), cx);
        });
        cx.run_until_parked();
        let (win_blank, hosted_blank) = cx.read(|cx| {
            let entry = cx.global::<DesktopWindows>().entries.last().expect("blank");
            (entry.window, entry.hosted.upgrade().expect("hosted_blank"))
        });
        assert_eq!(
            cx.read(|cx| hosted_blank.read(cx).host().document_title().to_owned()),
            "Document1",
            "replacing untouched Document1 must not burn Document1 for the next New Document"
        );

        // 6. Explicitly renaming Document1 marks it non-pristine even while clean -> opening gamma
        // opens a new window rather than overwriting the renamed window.
        win_blank
            .update(cx, |_, window, cx| {
                hosted_blank.update(cx, |hosted, cx| {
                    hosted.host_action(
                        HostAction::RenameDocument {
                            title: "Scratchpad".to_owned(),
                        },
                        window,
                        cx,
                    );
                });
            })
            .expect("rename blank");
        cx.run_until_parked();
        assert!(!cx.read(|cx| hosted_blank.read(cx).host().is_pristine_blank()));

        // 7. A redline window from bytes (path == None) is also NEVER pristine blank.
        cx.update(|cx| {
            open_window_from_bytes(
                &fonts,
                0,
                "alpha vs beta (redline)".to_owned(),
                make_docx("Redline"),
                store.clone(),
                cx,
            );
        });
        cx.run_until_parked();
        let hosted_redline = cx.read(|cx| {
            cx.global::<DesktopWindows>()
                .entries
                .last()
                .expect("redline")
                .hosted
                .upgrade()
                .expect("hosted_redline")
        });
        assert!(!cx.read(|cx| hosted_redline.read(cx).host().is_pristine_blank()));

        // Opening gamma at OS level now MUST open a new window (4 -> 5 windows).
        let before_gamma = cx.read(|cx| cx.global::<DesktopWindows>().entries.len());
        assert_eq!(before_gamma, 4);
        cx.update(|cx| {
            open_paths_with_platform(
                &fonts,
                0,
                vec![gamma_path.clone()],
                None,
                store.clone(),
                Arc::clone(&platform),
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| cx.global::<DesktopWindows>().entries.len()),
            5,
            "renamed and redline windows must never be replaced in place"
        );
        assert_eq!(
            cx.read(|cx| hosted_blank.read(cx).host().document_title().to_owned()),
            "Scratchpad"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn agent_bridge_events_update_presence_and_trigger_immediate_disk_reload(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU64, Ordering};

        use super::agent_ipc::{AgentActivityState, AgentBridgeEvent};
        use super::platform::TempDesktopPlatform;
        use super::{
            DesktopConfigStore, DesktopWindows, apply_agent_bridge_event, init_desktop_app,
            open_window_with_platform,
        };
        use crate::chrome::ChromeTarget as _;

        static DIR_ID: AtomicU64 = AtomicU64::new(0);
        let id = DIR_ID.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("f-office-agent-reload-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create dir");
        let doc_path = dir.join("live.docx");

        let fonts = f_office_fonts::FontDb::new();
        let make_docx = |text: &str| {
            let doc = DocSession::new(fonts.clone(), 0, vec![text.to_owned()]).expect("doc");
            DocxExportJob::capture(doc.session())
                .expect("capture")
                .bytes
        };
        std::fs::write(&doc_path, make_docx("Initial content")).expect("write v1");

        cx.update(init_desktop_app);
        let store = DesktopConfigStore::ephemeral();
        let platform: Arc<dyn super::platform::DesktopPlatform> =
            Arc::new(TempDesktopPlatform::new(dir.clone()));

        cx.update(|cx| {
            open_window_with_platform(
                &fonts,
                0,
                Some(doc_path.clone()),
                store.clone(),
                Arc::clone(&platform),
                cx,
            );
        });
        cx.run_until_parked();

        let (hosted, view) = cx.read(|cx| {
            let entry = cx
                .global::<DesktopWindows>()
                .entries
                .last()
                .expect("window");
            (
                entry.hosted.upgrade().expect("hosted"),
                entry.view.upgrade().expect("view"),
            )
        });
        assert_eq!(
            cx.read(|cx| hosted.read(cx).chrome_state(cx).agents),
            0,
            "starts with 0 connected agents"
        );

        // 1. Agent connects -> live header count becomes 1 and popover info lists it.
        cx.update(|cx| {
            apply_agent_bridge_event(
                AgentBridgeEvent::Connected {
                    agent_id: "mcp-live-1".to_owned(),
                    name: "claude-code".to_owned(),
                    version: "2.1.0".to_owned(),
                    pid: 9999,
                },
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| hosted.read(cx).chrome_state(cx).agents), 1);
        let info = cx.read(|cx| hosted.read(cx).agent_popover_info(cx));
        assert_eq!(info.agents.len(), 1);
        assert_eq!(info.agents[0].name.as_ref(), "claude-code");

        // 2. Agent writes new bytes on disk and emits Activity::Done -> triggers immediate reload
        //    without waiting for the 2-second poll timer.
        std::fs::write(&doc_path, make_docx("Updated by local MCP agent")).expect("write v2");
        cx.update(|cx| {
            apply_agent_bridge_event(
                AgentBridgeEvent::Activity {
                    agent_id: "mcp-live-1".to_owned(),
                    tool: "edit".to_owned(),
                    path: Some(doc_path.to_string_lossy().into_owned()),
                    state: AgentActivityState::Done,
                },
                cx,
            );
        });
        cx.run_until_parked();
        let reloaded_text = cx.read(|cx| {
            let flat = view.read(cx).doc().flat_text();
            flat.get(0..flat.len()).unwrap_or_default()
        });
        assert!(
            reloaded_text.contains("Updated by local MCP agent"),
            "Activity::Done must trigger immediate disk reload, got {reloaded_text:?}"
        );
        let updated_info = cx.read(|cx| hosted.read(cx).agent_popover_info(cx));
        assert_eq!(updated_info.agents[0].last_tool.as_deref(), Some("edit"));
        assert!(!updated_info.agents[0].active);

        // 3. Agent disconnects -> count drops to 0 immediately (zero ghost agents).
        cx.update(|cx| {
            apply_agent_bridge_event(
                AgentBridgeEvent::Disconnected {
                    agent_id: "mcp-live-1".to_owned(),
                },
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| hosted.read(cx).chrome_state(cx).agents), 0);
        assert!(
            cx.read(|cx| hosted.read(cx).agent_popover_info(cx))
                .agents
                .is_empty()
        );

        // 4. One-shot CLI `foffice edit` ping (Activity::Done without prior Hello) reloads
        //    immediately while keeping agent count at 0 (no ghost agent entry).
        std::fs::write(&doc_path, make_docx("Updated by one-shot CLI ping")).expect("write v3");
        cx.update(|cx| {
            apply_agent_bridge_event(
                AgentBridgeEvent::Activity {
                    agent_id: "cli-4242".to_owned(),
                    tool: "edit".to_owned(),
                    path: Some(doc_path.to_string_lossy().into_owned()),
                    state: AgentActivityState::Done,
                },
                cx,
            );
        });
        cx.run_until_parked();
        let reloaded_cli = cx.read(|cx| {
            let flat = view.read(cx).doc().flat_text();
            flat.get(0..flat.len()).unwrap_or_default()
        });
        assert!(
            reloaded_cli.contains("Updated by one-shot CLI ping"),
            "one-shot CLI Activity::Done must trigger immediate reload, got {reloaded_cli:?}"
        );
        assert_eq!(
            cx.read(|cx| hosted.read(cx).chrome_state(cx).agents),
            0,
            "one-shot CLI ping must not register a ghost connected agent"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
