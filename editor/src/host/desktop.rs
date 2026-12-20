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

pub mod atomic;
pub mod config;
pub mod ipc;
pub mod print;
pub mod redline;
pub mod updater;
pub mod watcher;

use std::future::{Future, ready};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use f_office_fonts::FontDb;
use gpui::{
    AnyWindowHandle, App, Context, Entity, Global, PathPromptOptions, PromptLevel, SharedString,
    Subscription, Task, TaskExt as _, TitlebarOptions, WeakEntity, Window, WindowOptions,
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
use self::config::{ConfigTheme, ConfigUnit, ConfigZoom, DesktopConfigStore, SavedWindowBounds};
use self::print::{launch_print, write_temp_print_pdf};
use self::redline::{
    COMPARE_DOCUMENTS_ITEM_ID, compare_documents_item, compare_docx_bytes, default_compare_author,
    redline_window_title, utc_iso8601_now,
};
use self::watcher::{
    DiskWatchState, ExternalChange, ExternalChangeAction, FileFingerprint, check_disk_change,
};
use super::message::strip_docx_extension;
use super::{AppHost, HostedView, font_families, log_error, open_document, open_editor_window};
use crate::chrome::ChromeConfig;
use crate::contract::{
    DocHost, EditorCommand, HostAction, HostCapabilities, MeasurementUnit, SyncStatus, ThemeMode,
    ZoomLevel,
};
use crate::doc::DocSession;
use crate::export::{
    DocumentRevision, DocxExportJob, ExportLane, ExportOutcome, ExportTracker, PdfExportJob,
    outcome_of,
};
use crate::latency::now_ms;
use crate::view::EditorView;

/// Polling cadence for detecting external edits made to the open `.docx` on disk (for example
/// by a local AI agent or CLI tool running side-by-side).
const DISK_POLL_INTERVAL: Duration = Duration::from_secs(2);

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
    /// Guard preventing silent data loss when closing a dirty window.
    close_guard: CloseGuard,
    /// Tracks on-disk content fingerprint for live external edit detection.
    disk_watch: DiskWatchState,
    /// Prevents overlapping background disk probes.
    disk_check_in_flight: bool,
    /// Window-scoped subscriptions (bounds, activation, quit).
    window_subscriptions: Vec<Subscription>,
    /// Periodic disk poll task; dropped automatically when the window closes.
    poll_task: Option<Task<()>>,
    /// Desktop chrome configuration (adds desktop-only items such as `Tools -> Compare documents…`).
    chrome_config: ChromeConfig,
}

/// Builds the desktop app's [`ChromeConfig`] with desktop-only menu commands.
#[must_use]
fn desktop_chrome_config() -> ChromeConfig {
    let mut config = ChromeConfig::full();
    if DesktopOs::current() == DesktopOs::MacOs {
        config.menu_bar = false;
    }
    if let Err(error) = config.add_item(compare_documents_item()) {
        log_error(&format!(
            "could not register desktop Compare documents menu item: {error}"
        ));
    }
    config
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
            saves: ExportTracker::opened(revision),
            fonts,
            face_count,
            file_lane: ExportLane::new("file-lane"),
            pdf_lane: ExportLane::new("pdf-lane"),
            config,
            close_guard: CloseGuard::default(),
            disk_watch: DiskWatchState::new(fingerprint),
            disk_check_in_flight: false,
            window_subscriptions: Vec::new(),
            poll_task: None,
            chrome_config: desktop_chrome_config(),
        }
    }

    /// Starts storing `file` atomically at `path` on the file lane, after the saves before it,
    /// and gives its outcome along with the post-save [`FileFingerprint`] when it ends.
    fn start_save(
        &mut self,
        file: DocxExportJob,
        path: PathBuf,
    ) -> impl Future<Output = (ExportOutcome<()>, Option<FileFingerprint>)> + use<> {
        let revision = file.revision;
        let saved_bytes = file.bytes.clone();
        let write_path = path.clone();
        self.saves.save_started(revision);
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
            (outcome, fingerprint)
        }
    }

    /// Hears that a save ended: the file then holds its revision, if it was stored, and its
    /// post-save fingerprint is recorded so the disk watcher does not treat our own save as an
    /// external edit.
    fn finish_save(&mut self, outcome: &ExportOutcome<()>, fingerprint: Option<FileFingerprint>) {
        self.saves
            .save_finished(outcome.revision, outcome.result.is_ok());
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
    pub const fn is_dirty(&self) -> bool {
        self.saves.is_dirty()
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
            return;
        };
        let renamed = path.with_file_name(format!("{stem}.docx"));
        match std::fs::rename(&path, &renamed) {
            Ok(()) => {
                self.title = stem;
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

/// Opens the DOCX file `path`, or a new document when it is none, in a new window of `cx`;
/// `fonts`, of `face_count` faces, lay out the document. Uses the default persistent desktop
/// configuration store.
pub fn open_window(fonts: &FontDb, face_count: usize, path: Option<PathBuf>, cx: &mut App) {
    let config = DesktopConfigStore::open_default();
    open_window_with_config(fonts, face_count, path, config, cx);
}

/// Opens the DOCX file `path`, or a new document when it is none, in a new window of `cx` using
/// the shared `config` store (restoring saved theme, zoom, measurement unit, and window bounds,
/// and recording opened files in the recent list).
pub fn open_window_with_config(
    fonts: &FontDb,
    face_count: usize,
    path: Option<PathBuf>,
    config: DesktopConfigStore,
    cx: &mut App,
) {
    let bytes = match path.as_deref().map(std::fs::read) {
        Some(Ok(bytes)) => bytes,
        Some(Err(error)) => return log_error(&format!("cannot read the file: {error}")),
        None => match f_office::blank_document(&f_office::BlankDocument::default()) {
            Ok(bytes) => bytes,
            Err(error) => return log_error(&format!("cannot make a new document: {error}")),
        },
    };
    open_window_with_bytes(fonts, face_count, path, None, bytes, config, cx);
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
    open_window_with_bytes(fonts, face_count, None, Some(title), bytes, config, cx);
}

fn open_window_with_bytes(
    fonts: &FontDb,
    face_count: usize,
    path: Option<PathBuf>,
    title_override: Option<String>,
    bytes: Vec<u8>,
    config: DesktopConfigStore,
    cx: &mut App,
) {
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
    let mut host = DesktopHost::with_state(
        fonts.clone(),
        face_count,
        path,
        revision,
        config,
        fingerprint,
    );
    if let Some(title) = title_override {
        host.title = title;
    }
    let options = WindowOptions {
        app_id: Some("f-office".to_owned()),
        window_bounds: saved.window_bounds.and_then(SavedWindowBounds::to_gpui),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(host.title.clone())),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    };
    open_editor_window(doc, viewport, host, font_families(fonts), options, cx)
        .detach_and_log_err(cx);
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

/// The title of the next new document.
fn new_document_title() -> String {
    let number = NEW_DOCUMENTS.fetch_add(1, Ordering::Relaxed) + 1;
    format!("Document{number}")
}

impl DocHost for DesktopHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            share: false,
            connect_agent: false,
            open_document_list: true,
            print: true,
            move_to_trash: false,
        }
    }

    fn document_title(&self) -> &str {
        &self.title
    }

    fn sync_status(&self) -> SyncStatus {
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

/// What About says on the desktop.
const ABOUT: &str = "F-Office edits DOCX files and draws their pages as Word lays them out. \
                     The files that you open stay on this computer.";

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
        let target = cx.prompt_for_new_path(&self.folder(), Some(&suggested));
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(path))) = target.await else {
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
    /// the revision saved when the file is stored.
    fn save_to(
        &mut self,
        view: &Entity<EditorView>,
        path: PathBuf,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let file = match DocxExportJob::capture(view.read(cx).session()) {
            Ok(file) => file,
            Err(error) => return log_error(&format!("the document was not saved: {error}")),
        };
        let saved = self.start_save(file, path);
        cx.spawn(async move |this, cx| {
            let (outcome, fingerprint) = saved.await;
            this.update(cx, |hosted, cx| {
                hosted.host_mut().finish_save(&outcome, fingerprint);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Prompts for a target `.docx` path and saves the document's committed revision of the
    /// moment atomically there, switching this window's active file to the saved path.
    fn save_as(
        &self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let file = DocxExportJob::capture(view.read(cx).session());
        let suggested = self.suggested_file_name("docx");
        let target = cx.prompt_for_new_path(&self.folder(), Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let file = match file {
                Ok(file) => file,
                Err(error) => return log_error(&format!("cannot save the file: {error}")),
            };
            let target = path.clone();
            let Ok(saved) = this.update(cx, |hosted, _| hosted.host_mut().start_save(file, target))
            else {
                return;
            };
            let (outcome, fingerprint) = saved.await;
            this.update_in(cx, |hosted, window, cx| {
                let host = hosted.host_mut();
                if outcome.result.is_ok() {
                    // Word's Save As goes on in the new file.
                    host.title = title_of(&path);
                    host.config.update(|cfg| cfg.record_recent(&path));
                    host.path = Some(path);
                    window.set_window_title(&host.title);
                }
                host.finish_save(&outcome, fingerprint);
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
                .spawn(async move {
                    let pdf_path = write_temp_print_pdf(&title_for_file, &pdf_bytes)?;
                    launch_print(&pdf_path)
                })
                .await;
            if let Err(error) = launch_result {
                let _ = cx.update(|window, cx| {
                    show_desktop_notice(
                        window,
                        PromptLevel::Warning,
                        format!("Could not print \"{title}\""),
                        error.to_string(),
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
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(SharedString::new_static("Compare with revised DOCX")),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(revised_path) = paths.into_iter().next() else {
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
                        open_window_from_bytes(
                            &host.fonts,
                            host.face_count,
                            title,
                            output.docx,
                            host.config.clone(),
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
        let file = DocxExportJob::capture(view.read(cx).session());
        (path, folder, suggested, file)
    });
    let Ok((existing_path, folder, suggested, file)) = prep else {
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
        let Ok(prompt) = cx.update(|_, cx| cx.prompt_for_new_path(&folder, Some(&suggested)))
        else {
            return false;
        };
        let Ok(Ok(Some(chosen))) = prompt.await else {
            return false;
        };
        chosen
    };

    let save_path = target_path.clone();
    let Ok(saved) = this.update(cx, |hosted, _| {
        hosted.host_mut().start_save(file, save_path)
    }) else {
        return false;
    };
    let (outcome, fingerprint) = saved.await;
    let ok = outcome.result.is_ok();
    let _ = this.update_in(cx, |hosted, window, cx| {
        let host = hosted.host_mut();
        if ok {
            host.title = title_of(&target_path);
            host.config.update(|cfg| cfg.record_recent(&target_path));
            host.path = Some(target_path);
            window.set_window_title(&host.title);
        }
        host.finish_save(&outcome, fingerprint);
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
        continue_quit_sequence(remaining, cx);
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
        let is_dirty = hosted.read(cx).host().saves.is_dirty();
        if !is_dirty {
            continue;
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
            let title = hosted.host().title.clone();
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
                    } else {
                        hosted.host_mut().disk_watch.keep_local(fingerprint);
                    }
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
    let (fonts, face_count) = {
        let host = hosted.host();
        (host.fonts.clone(), host.face_count)
    };
    let opened_at = now_ms();
    match DocSession::open_docx_bytes(fonts, face_count, bytes, Some(0)) {
        Ok(doc) => {
            let revision = DocumentRevision::of(doc.session());
            hosted.replace_document(doc, opened_at, cx);
            let host = hosted.host_mut();
            host.saves = ExportTracker::opened(revision);
            host.disk_watch.note_synced(fingerprint);
            cx.notify();
        }
        Err(error) => {
            log_error(&format!(
                "could not reload externally modified document: {error:#}"
            ));
            hosted.host_mut().disk_watch.keep_local(fingerprint);
        }
    }
}

impl AppHost for DesktopHost {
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
            }
        });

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

    fn document_changed(&mut self, revision: DocumentRevision) {
        self.saves.edited(revision);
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
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(SharedString::new_static("Insert image")),
        });
        let view = view.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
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
        if id == COMPARE_DOCUMENTS_ITEM_ID {
            self.compare_documents(view, window, cx);
            return true;
        }
        false
    }

    fn carry_out(
        &mut self,
        action: &HostAction,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        match action {
            HostAction::OpenUrl { url } => cx.open_url(url),
            HostAction::NewDocument => {
                open_window_with_config(
                    &self.fonts,
                    self.face_count,
                    None,
                    self.config.clone(),
                    cx,
                );
            }
            HostAction::OpenFile | HostAction::OpenDocumentList => {
                let picked = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some(SharedString::new_static("Open")),
                });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(paths))) = picked.await else {
                        return;
                    };
                    this.update(cx, |hosted, cx| {
                        let host = hosted.host();
                        let config = host.config.clone();
                        for path in paths {
                            open_window_with_config(
                                &host.fonts,
                                host.face_count,
                                Some(path),
                                config.clone(),
                                cx,
                            );
                        }
                    })
                    .ok();
                })
                .detach();
            }
            HostAction::RenameDocument { title } => {
                self.rename(title);
                window.set_window_title(&self.title);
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
                let answer = window.prompt(PromptLevel::Info, "F-Office", Some(ABOUT), &["OK"], cx);
                // The prompt shows while its answer is awaited; OK is its only answer.
                cx.spawn(async move |_, _| {
                    let _ = answer.await;
                })
                .detach();
            }
            HostAction::Share | HostAction::ConnectAgent | HostAction::MoveToTrash => return false,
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
        unit_of_locale_variables, write_atomic,
    };
    use crate::contract::{DocHost, HostActionKind, MeasurementUnit, SyncStatus};
    use crate::doc::DocSession;
    use crate::export::{DocumentRevision, DocxExportJob};
    use crate::host::AppHost as _;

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
    fn the_desktop_draws_print_but_no_share_agents_or_trash() {
        let host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some("/tmp/Quarterly plan.docx".into()),
            DocumentRevision(0),
        );
        assert_eq!(host.document_title(), "Quarterly plan");
        let capabilities = host.capabilities();
        for kind in [
            HostActionKind::Share,
            HostActionKind::ConnectAgent,
            HostActionKind::MoveToTrash,
        ] {
            assert!(!capabilities.supports(kind), "{kind:?}");
        }
        assert!(capabilities.supports(HostActionKind::Print));
        assert!(capabilities.supports(HostActionKind::OpenDocumentList));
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
        let saved = host.start_save(file, path.clone());
        host.document_changed(DocumentRevision(2));
        let (outcome, fp) = block_on(saved);
        host.finish_save(&outcome, fp);
        assert_eq!(std::fs::read(&path).expect("the file"), b"revision 1");
        assert_eq!(host.sync_status(), local(true));

        let file = DocxExportJob {
            revision: DocumentRevision(2),
            bytes: b"revision 2".to_vec(),
        };
        let saved = host.start_save(file, path.clone());
        let (outcome, fp) = block_on(saved);
        host.finish_save(&outcome, fp);
        assert_eq!(host.sync_status(), local(false));

        host.document_changed(DocumentRevision(3));
        let file = DocxExportJob {
            revision: DocumentRevision(3),
            bytes: b"revision 3".to_vec(),
        };
        let nowhere = path.with_extension("missing").join("file.docx");
        let failed = host.start_save(file, nowhere);
        let (outcome, fp) = block_on(failed);
        host.finish_save(&outcome, fp);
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
}
