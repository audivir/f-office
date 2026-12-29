//! The editor's view with its document host, as the app shows it: the target of the editor
//! chrome ([`HostedView`]), the window that holds both ([`open_editor_window`]), and the hosts of
//! the desktop app ([`desktop`]) and of the browser ([`web`]).
//!
//! The view carries out the editor commands. The host gives the title, where the document lives
//! and its save state, and the connected agents, and carries out the host actions: the desktop host
//! with the system's dialogs and browser, the web host by handing each action to the page's
//! JavaScript, where the React app opens its panels.

#[cfg(not(target_family = "wasm"))]
pub mod desktop;
pub mod message;
#[cfg(target_family = "wasm")]
pub mod web;
#[cfg(target_family = "wasm")]
pub mod web_presence;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use f_office_docx::transaction::VersionId;
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Pixels, Point, Render, SharedString, Styled as _, Subscription, Task,
    Window, WindowHandle, canvas, div,
};

use crate::chrome::command::{Indents, Margins, Rgb, Twips, first_line_twips};
use crate::chrome::link_popover::caret_link_range;
use crate::chrome::palette::ThemeColors;
use crate::chrome::rulers::RulerGeometry;
use crate::chrome::{
    AboutUpdatesSnapshot, AccountAction, AccountState, AgentPopoverInfo, ChromeConfig, ChromeState,
    ChromeTarget, EditorShell, FindStatus, FolderListing, FontChoices, PageStatus, PresenceAction,
    RecentDocument, ReviewItems, UpdateMode, UpdatePillKind, WordCountStatus, bind_keys,
};
use crate::clipboard::PasteKind;
use crate::collab::SessionHost;
use crate::contract::{
    CommandOutcome, DocHost, EditRefusal, EditingAccess, EditorCommand, EditorSession,
    EditorViewState, HostAction, HostCapabilities, MeasurementUnit, NullHost, PageSetup,
    SelectionFormat, ThemeMode, UiDialog, ZoomLevel,
};
use crate::doc::DocSession;
use crate::export::{DocumentRevision, DocxExportJob};
use crate::flat_text::{FlatText, FlatTextChange};
use crate::latency;
use crate::presence::LocalPresence;
use crate::view::EditorView;
use crate::viewport::Viewport;

/// The least time between two messages of the reader's presence to the live room, in
/// milliseconds: at most 20 a second while the person types or moves the caret, as the
/// collaboration plan's latency budget sets.
pub const PRESENCE_SEND_MS: f64 = 50.0;

/// The theme fonts of Office's theme, which Word's blank document takes: the font list shows
/// them first. The edit session does not read a document's theme yet.
pub const OFFICE_THEME_FONTS: (&str, &str) = ("Aptos Display", "Aptos");

/// The colors of Office's theme, in the order of the color slots (`bg1`, `tx1`, `bg2`, `tx2`,
/// then the six accents), which the color palettes show.
pub const OFFICE_THEME_COLORS: ThemeColors = ThemeColors([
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
]);

/// What the app needs of a document host beyond [`DocHost`].
pub trait AppHost: DocHost + 'static {
    /// What the person may do with the document, as their role in the file's live room says:
    /// every edit while the host knows no role.
    fn editing_access(&self) -> EditingAccess {
        EditingAccess::Edit
    }

    /// The person's name, which their suggestions and comments record, as Word records its
    /// user name: none while the host knows no name, and then the session refuses both.
    fn revision_author(&self, cx: &App) -> Option<String> {
        let _ = cx;
        None
    }

    /// Carries out `action` in the app itself, such as a file dialog of the desktop, and says
    /// whether it did; an action that it leaves goes to [`DocHost::send_action`].
    fn carry_out(
        &mut self,
        action: &HostAction,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool
    where
        Self: Sized,
    {
        let _ = (action, view, window, cx);
        false
    }

    /// Handles `SaveNow` (Ctrl+S) when the host saves on its own, as the desktop does, in the
    /// background or through Save As for an unnamed file; returns `false` to fall back to
    /// [`AppHost::save_file`].
    fn save_document(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool
    where
        Self: Sized,
    {
        let _ = (view, window, cx);
        false
    }

    /// Hears that the person changed the document to `revision`: an edit, an undo or a redo. The
    /// host's copy of the file is then old, and the host asks the view for the new one when it
    /// needs it.
    fn document_changed(&mut self, revision: DocumentRevision) {
        let _ = revision;
    }

    /// Hears that the person changed the document to `(revision, version)`; defaults to
    /// [`Self::document_changed`] for hosts that do not track undo-to-clean content versions.
    fn document_version_changed(&mut self, revision: DocumentRevision, _version: VersionId) {
        self.document_changed(revision);
    }

    /// Hears that the document session was replaced in place (for example on external reload),
    /// starting cleanly at `revision`.
    fn document_replaced(&mut self, _revision: DocumentRevision) {}

    /// Version-aware variant of [`Self::document_replaced`].
    fn document_version_replaced(&mut self, revision: DocumentRevision, _version: VersionId) {
        self.document_replaced(revision);
    }

    /// Called right after [`Self::document_changed`] with access to `view` and `cx` so a host with
    /// local AutoSave can schedule or reset its debounced write timer.
    fn on_document_edited(
        &mut self,
        revision: DocumentRevision,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) where
        Self: Sized,
    {
        let _ = (revision, view, cx);
    }

    /// Whether the host supports local AutoSave (`Some(enabled)`) or does not (`None`, e.g. web
    /// and [`NullHost`]).
    fn auto_save_enabled(&self) -> Option<bool> {
        None
    }

    /// Toggles local AutoSave for this window. Hosts that do not support local AutoSave ignore
    /// this call.
    fn set_auto_save(
        &mut self,
        enabled: bool,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) where
        Self: Sized,
    {
        let _ = (enabled, view, window, cx);
    }

    /// Evaluates a close request initiated from chrome controls (such as a Linux client-side
    /// title bar close button). Returns `true` when the window may close immediately, or `false`
    /// when the host intercepted the close (for example to prompt about unsaved edits).
    fn request_close(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool
    where
        Self: Sized,
    {
        let _ = (view, window, cx);
        true
    }

    /// Returns recent local documents (newest first) for the in-app Documents panel and
    /// `File -> Open Recent`. Web and [`NullHost`] return an empty list.
    fn recent_documents(&self) -> Vec<RecentDocument> {
        Vec::new()
    }

    /// Opens a recent local document by `path` (or activates its window if already open).
    fn open_recent_document(
        &mut self,
        _path: &str,
        _window: &mut Window,
        _cx: &mut Context<HostedView<Self>>,
    ) where
        Self: Sized,
    {
    }

    /// Removes `path` from the host's recent-files history without deleting the file on disk.
    fn remove_recent_document(&mut self, _path: &str, _cx: &mut Context<HostedView<Self>>)
    where
        Self: Sized,
    {
    }

    /// Clears all entries from the host's recent-files history without deleting files on disk.
    fn clear_recent_documents(&mut self, _cx: &mut Context<HostedView<Self>>)
    where
        Self: Sized,
    {
    }

    /// Lists `folder` (or the default starting folder when `None`) for the in-app Files folder
    /// explorer. Web and [`NullHost`] return an empty listing.
    fn list_folder(&self, _folder: Option<&str>) -> FolderListing {
        FolderListing::default()
    }

    /// Number of connected agents visible to this window (defaults to
    /// [`DocHost::connected_agent_count`]; desktop overrides this to read the live global agent
    /// bridge registry).
    fn live_agent_count(&self, _cx: &App) -> usize {
        self.connected_agent_count()
    }

    /// Live connected agents and local setup metadata for the in-app Connect Agent popover.
    fn agent_popover_info(&self, _cx: &App) -> AgentPopoverInfo {
        AgentPopoverInfo::default()
    }

    /// Quiet desktop header update pill state (`Available` or `ReadyToRestart`), `None` on web.
    fn update_pill(&self, _cx: &App) -> Option<UpdatePillKind> {
        None
    }

    /// Desktop About, Updates & What's New dialog snapshot.
    fn about_updates_snapshot(&self, _cx: &App) -> AboutUpdatesSnapshot {
        AboutUpdatesSnapshot::default()
    }

    /// The desktop account for the header's account control, `None` on web.
    fn account_state(&self, _cx: &App) -> Option<AccountState> {
        None
    }

    /// Carries out an action of the desktop account control.
    fn account_action(
        &mut self,
        _action: AccountAction,
        _window: &mut Window,
        _cx: &mut Context<HostedView<Self>>,
    ) where
        Self: Sized,
    {
    }

    /// Persists a new desktop [`UpdateMode`].
    fn set_update_mode(&mut self, _mode: UpdateMode, _cx: &mut Context<HostedView<Self>>)
    where
        Self: Sized,
    {
    }

    /// Triggers an on-demand signed desktop update check.
    fn check_for_updates_now(&mut self, _window: &mut Window, _cx: &mut Context<HostedView<Self>>)
    where
        Self: Sized,
    {
    }

    /// Downloads and stages the currently available desktop update.
    fn download_available_update(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<HostedView<Self>>,
    ) where
        Self: Sized,
    {
    }

    /// Applies a staged `.new.noindex` update and restarts the desktop app.
    fn restart_to_apply_update(&mut self, _window: &mut Window, _cx: &mut Context<HostedView<Self>>)
    where
        Self: Sized,
    {
    }

    /// Marks the current version's What's New release notes as presented.
    fn mark_whats_new_presented(&mut self, _cx: &mut Context<HostedView<Self>>)
    where
        Self: Sized,
    {
    }

    /// Consumes any one-shot post-upgrade What's New open signal.
    fn take_pending_whats_new(&mut self, _cx: &mut Context<HostedView<Self>>) -> bool
    where
        Self: Sized,
    {
        false
    }

    /// Stores `file`, the DOCX file of one committed revision, as Save asks of a host that does
    /// not save on its own ([`AppHost::save_document`]); by default through
    /// [`DocHost::save_docx`].
    ///
    /// # Errors
    ///
    /// The host could not store the file.
    fn save_file(&mut self, file: DocxExportJob) -> Result<(), String> {
        self.save_docx(&file.bytes)
    }

    /// Hears that the view drew a page of the document for the first time: the page around the
    /// editor may then take away what it showed while the editor started.
    fn first_frame(&mut self) {}

    /// What the chrome draws and offers; all of it unless the page that embeds the editor
    /// chose.
    fn chrome_config(&self) -> &ChromeConfig {
        ChromeConfig::full_ref()
    }

    /// Carries out the page's own menu item with the id `id`.
    fn run_custom(&mut self, id: &str) {
        let _ = id;
    }

    /// Carries out a host-added custom menu item with access to `view`, `window`, and `cx`.
    /// Returns `true` when handled; otherwise falls back to [`AppHost::run_custom`].
    fn carry_out_custom(
        &mut self,
        id: &str,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool
    where
        Self: Sized,
    {
        let _ = (id, view, window, cx);
        false
    }

    /// Whether the host hears each change of the selection's formatting
    /// ([`AppHost::format_changed`]); the view works it out only for a host that hears it.
    fn hears_format(&self) -> bool {
        false
    }

    /// Hears the selection's formatting after it changed, as the toolbar shows it.
    fn format_changed(&mut self, format: &SelectionFormat) {
        let _ = format;
    }

    /// Whether the host hears what the reader's session shares with the live room
    /// ([`AppHost::presence_changed`]); the view works it out only for a host that hears it.
    fn hears_presence(&self) -> bool {
        false
    }

    /// Hears what the reader's session shares after it changed: its selection and the first
    /// line of its view, at most once every [`PRESENCE_SEND_MS`], and always its last state.
    fn presence_changed(&mut self, presence: &LocalPresence) {
        let _ = presence;
    }

    /// Hears that follow mode started for the person `actor_id`, or stopped with none, as the
    /// avatar stack, Escape, a scroll, a click or an edit changed it.
    fn following_changed(&mut self, actor_id: Option<&str>) {
        let _ = actor_id;
    }

    /// Hears that the person's edits in the live room made operations that the document has
    /// not handed over yet ([`DocSession::take_room_update`]), once after each such change of
    /// the document.
    fn collab_changed(&mut self) {}

    /// Hears that the person hid the menus (`compact`) or showed them again, once for each
    /// change, so that a header of the page's own can hide and show with them.
    fn chrome_changed(&mut self, compact: bool) {
        let _ = compact;
    }

    /// Hears that the person chose another unit for the rulers and the dialogs' lengths, in
    /// View > Measurement units or in Page setup, once for each change, so that the host can keep
    /// the choice for the next start. The unit that the editor starts with, and a unit that the
    /// host sets itself ([`HostedView::set_unit`]), are not heard.
    fn unit_changed(&mut self, unit: MeasurementUnit) {
        let _ = unit;
    }

    /// Hears that the person chose another theme mode, once for each change, so the host can
    /// persist it for the next launch.
    fn theme_changed(&mut self, theme: ThemeMode) {
        let _ = theme;
    }

    /// Hears that the person chose another zoom level, once for each change, so the host can
    /// persist it for the next launch.
    fn zoom_changed(&mut self, zoom: ZoomLevel) {
        let _ = zoom;
    }

    /// Called once right after the [`HostedView`] is created inside its window so the host can
    /// register window lifecycle observers (close/quit guards, bounds persistence, disk watch).
    fn on_attached(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) where
        Self: Sized,
    {
        let _ = (view, window, cx);
    }

    /// Starts a rename in the host's own title field: File > Rename of a chrome without its
    /// header ([`ChromeConfig::header`]), whose page draws the title.
    fn start_rename(&mut self) {}

    /// Whether the host listens for [`Self::fonts_needed`]. Hosts that do not fetch fonts on
    /// demand return `false` so opening or editing a large document skips scanning every paragraph
    /// for missing faces.
    fn hears_fonts_needed(&self) -> bool {
        true
    }

    /// Hears that the open document or a font selection asked for one or more font families whose
    /// faces (or Compatifont stand-ins) are not loaded yet. A web host uses this to fetch the
    /// matching Compatifont TTFs on demand and push them back via [`HostedView::add_fonts`].
    fn fonts_needed(&mut self, families: &[String]) {
        let _ = families;
    }

    /// Opens a platform file picker for inserting a PNG, JPEG, GIF, WebP or SVG image and
    /// dispatches [`EditorCommand::InsertImage`] into `view` when a file is chosen. Returns
    /// `true` when handled.
    fn pick_image(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool
    where
        Self: Sized,
    {
        let _ = (view, window, cx);
        false
    }

    /// Whether the host's own fields and dialogs lie beside the editor, in the same window, and
    /// take the keyboard from it, as a web page's do. The desktop's dialogs are windows of their
    /// own, which give the keyboard back when they close.
    fn shares_the_keyboard(&self) -> bool {
        false
    }
}

/// Whether the host answers `action` with a field, a dialog or a list of its own, where the
/// person goes on: Open, the document list, Share, Connect agent, Move to trash and About. For the
/// other actions the host renames, makes or sends a file, prints, opens a link or another
/// document, or closes this one, and the person goes on in the document or leaves it.
fn opens_host_ui(action: &HostAction) -> bool {
    match action {
        HostAction::OpenDocumentList
        | HostAction::OpenFile
        | HostAction::Share
        | HostAction::ConnectAgent
        | HostAction::MoveToTrash
        | HostAction::About => true,
        HostAction::NewDocument
        | HostAction::RenameDocument { .. }
        | HostAction::DownloadDocx
        | HostAction::ExportPdf
        | HostAction::ExportDocx
        | HostAction::ExportText
        | HostAction::ExportMarkdown
        | HostAction::Print
        | HostAction::CloseDocument
        | HostAction::OpenUrl { .. } => false,
    }
}

impl AppHost for NullHost {
    fn hears_fonts_needed(&self) -> bool {
        false
    }
}

/// The editor's view with its document host: the document view that the editor chrome
/// surrounds in the app.
pub struct HostedView<H: AppHost> {
    view: Entity<EditorView>,
    host: H,
    /// Every font family that the app's fonts hold, for the font list.
    fonts: Vec<SharedString>,
    /// The family whose face draws each font of the font list in the document.
    faces: BTreeMap<SharedString, SharedString>,
    /// The family that draws each font of the font list in its place ([`FontChoices`]).
    stand_ins: BTreeMap<SharedString, SharedString>,
    /// This view's top left corner in the window at the last paint.
    origin: Rc<Cell<Point<Pixels>>>,
    /// The session's revision that the host last heard of.
    revision: u64,
    /// Whether the host heard that the view drew its first page.
    drawn: bool,
    /// The selection's formatting that the host last heard of, for a host that hears it.
    format: Option<SelectionFormat>,
    /// Whether the menus were hidden when the host last heard of them, or when the view opened.
    compact: bool,
    /// The unit that the host last heard of or set, or that the view opened with.
    unit: MeasurementUnit,
    /// The theme that the host last heard of or set, or that the view opened with.
    theme: ThemeMode,
    /// The zoom that the host last heard of or set, or that the view opened with.
    zoom: ZoomLevel,
    /// The font family that the font box last asked about, with the family that draws it.
    drawing_font: RefCell<Option<(String, Option<SharedString>)>>,
    /// Lowercased font families already requested from the host during this session so repeated
    /// clicks or redraws do not spam [`AppHost::fonts_needed`].
    requested_fonts: BTreeSet<String>,
    /// The body's text when the view last read it for characters, and the characters other than
    /// ASCII that it has read so: a new one asks for the fonts that the document lacks, as an
    /// open does, so that text typed in a script that no loaded face draws, such as Japanese
    /// in a blank document, gets its face.
    text: Option<Arc<FlatText>>,
    /// The characters other than ASCII of the body's text read so far.
    characters: HashSet<char>,
    /// Whether the open document (or newly typed non-ASCII text) needs a deferred missing-font
    /// scan after the next painted frame so opening a large document never blocks its first paint.
    fonts_need_scan: bool,
    /// What the reader's session shares that the host last heard of, for a host that hears it.
    presence: Option<LocalPresence>,
    /// When the host last heard of it, on the input ledger's clock.
    presence_sent_at: f64,
    /// The send of the last state that waits for [`PRESENCE_SEND_MS`] to pass.
    presence_send: Option<Task<()>>,
    /// The review panel's items of the source's version that the chrome last read, with the
    /// person's name then, so that a frame lists the threads and the changes again only after
    /// an edit.
    review: RefCell<Option<(VersionId, Rc<ReviewItems>)>>,
    /// The view's host actions, and its changes, which tell the host of an edit and of the first
    /// page drawn.
    _subscriptions: [Subscription; 2],
}

impl<H: AppHost> HostedView<H> {
    /// The view `view` with the host `host`; `fonts` names the font families of the font list.
    pub fn new(
        view: Entity<EditorView>,
        host: H,
        fonts: Vec<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // An action of the view itself, such as Ctrl+click on a link, goes to the host as the
        // chrome's actions do.
        let events = cx.subscribe_in(
            &view,
            window,
            |this: &mut Self, _, action: &HostAction, window, cx| {
                this.host_action(action.clone(), window, cx);
            },
        );
        let edits = cx.observe(&view, |this: &mut Self, view, cx| {
            let view = view.read(cx);
            let revision = view.session().revision();
            let version = view.doc().source().version();
            let edited = revision != this.revision;
            if edited {
                this.revision = revision;
                this.host
                    .document_version_changed(DocumentRevision(revision), version);
                if view.doc().room_update_waits() {
                    this.host.collab_changed();
                }
            }
            let mut new_characters = false;
            if this.host.hears_fonts_needed() {
                let text = view.doc().flat_text();
                if this
                    .text
                    .as_ref()
                    .is_none_or(|kept| !Arc::ptr_eq(kept, text))
                {
                    new_characters =
                        text.add_new_characters(this.text.as_deref(), &mut this.characters);
                    this.text = Some(Arc::clone(text));
                }
            }
            if !this.drawn && first_page_drawn(view.viewport()) {
                this.drawn = true;
                this.host.first_frame();
            }
            if this.host.hears_format() {
                let format = view.selection_format();
                if this.format.as_ref() != Some(&format) {
                    this.host.format_changed(&format);
                    this.format = Some(format);
                }
            }
            let compact = view.session().view_state().compact_chrome;
            if compact != this.compact {
                this.compact = compact;
                this.host.chrome_changed(compact);
            }
            let unit = view.session().view_state().unit;
            if unit != this.unit {
                this.unit = unit;
                this.host.unit_changed(unit);
            }
            let theme = view.session().view_state().theme;
            if theme != this.theme {
                this.theme = theme;
                this.host.theme_changed(theme);
            }
            let zoom = view.session().view_state().zoom;
            if zoom != this.zoom {
                this.zoom = zoom;
                this.host.zoom_changed(zoom);
            }
            if new_characters {
                this.request_document_missing_fonts(cx);
            }
            if this.host.hears_presence() {
                this.share_presence(cx);
            }
            if this
                .view
                .update(cx, |view, _| view.take_following_changed())
            {
                let following = this
                    .view
                    .read(cx)
                    .presences()
                    .following()
                    .map(str::to_owned);
                this.host.following_changed(following.as_deref());
            }
            if edited {
                let view_entity = this.view.clone();
                this.host
                    .on_document_edited(DocumentRevision(revision), &view_entity, cx);
            }
            // Forward view updates across the HostedView boundary so EditorShell re-syncs
            // dialogs, toolbar state, zoom, and toasts on EditorView-direct mutations (page menu,
            // pointer selection, Ctrl+wheel zoom, Escape, paste).
            cx.notify();
        });
        let revision = view.read(cx).session().revision();
        let compact = view.read(cx).session().view_state().compact_chrome;
        let unit = view.read(cx).session().view_state().unit;
        let theme = view.read(cx).session().view_state().theme;
        let zoom = view.read(cx).session().view_state().zoom;
        let faces = list_faces(view.read(cx).doc(), &fonts);
        let stand_ins = list_stand_ins(view.read(cx), &fonts);
        let mut characters = HashSet::new();
        let text = if host.hears_fonts_needed() {
            let text = Arc::clone(view.read(cx).doc().flat_text());
            text.add_new_characters(None, &mut characters);
            Some(text)
        } else {
            None
        };
        let fonts_need_scan = host.hears_fonts_needed();
        HostedView {
            view,
            host,
            fonts,
            faces,
            stand_ins,
            origin: Rc::default(),
            revision,
            drawn: false,
            format: None,
            compact,
            unit,
            theme,
            zoom,
            drawing_font: RefCell::default(),
            requested_fonts: BTreeSet::new(),
            text,
            characters,
            fonts_need_scan,
            presence: None,
            presence_sent_at: f64::NEG_INFINITY,
            presence_send: None,
            review: RefCell::default(),
            _subscriptions: [events, edits],
        }
    }

    /// The comment threads and the tracked changes of the session's current version, with the
    /// person's name: the list that the chrome read last while the version and the name stay,
    /// or else a new one.
    fn review_items(&self, session: &EditorSession<SessionHost>) -> Rc<ReviewItems> {
        let source = session.source();
        let version = source.version();
        let author = source.revision_author();
        let mut cache = self.review.borrow_mut();
        if let Some((cached, items)) = cache.as_ref()
            && *cached == version
            && items.author.as_deref() == author
        {
            return Rc::clone(items);
        }
        let items = Rc::new(ReviewItems::of(session));
        *cache = Some((version, Rc::clone(&items)));
        items
    }

    /// Gives the session the person's access and name as the host knows them now
    /// ([`AppHost::editing_access`], [`AppHost::revision_author`]). The host's changes of
    /// either, such as a role that the live room gives or a new state of the page, call it, and
    /// each frame calls it for the changes that only redraw the view, such as a sign-in.
    pub fn take_person(&mut self, cx: &mut Context<Self>) {
        let access = self.host.editing_access();
        let author = self.host.revision_author(cx);
        self.view.update(cx, |view, cx| {
            view.set_editing_access(access, cx);
            view.set_revision_author(author, cx);
        });
    }

    /// Puts the edit session `doc` in place of the document, as when the page opens its file
    /// again after another writer, such as another person in the live room, changed it. The view
    /// keeps its size, zoom and focus, and the first line on the screen stays at its height (the
    /// **scroll anchor**), so that an edit above the screen does not move the reader's text. The
    /// new session takes the old one's view settings (the zoom, the theme, the ruler, the
    /// formatting marks, the compact chrome, the word count pill, and an open dialog other than
    /// the find bar). Its selection, the anchor's line and the other people's carets keep their
    /// text through the [`FlatTextChange`] between the two body texts. The find bar closes, because the new session has no search, and the undo
    /// history starts empty. The host hears of no change: the document is its own file. The
    /// host had the document's bytes at `opened_at`, on the input ledger's clock
    /// ([`crate::latency::now_ms`]): the open is an input of the ledger from then until the first frame
    /// that shows the viewport's pages drawn from the new document's layout.
    pub fn replace_document(&mut self, doc: DocSession, opened_at: f64, cx: &mut Context<Self>) {
        self.view.update(cx, |view, cx| {
            let (anchor, focus) = view.flat_selection();
            let scroll_anchor = view.scroll_anchor();
            let earlier = Arc::clone(view.doc().flat_text());
            let settings = view.session().view_state().clone();
            let access = view.session().editing_access();
            let author = view.session().source().revision_author().map(str::to_owned);
            view.doc = doc;
            view.doc.set_editing_access(access);
            view.doc.set_revision_author(author);
            view.start_document_epoch();
            view.begin_open(opened_at);
            let fresh = view.session().view_state().clone();
            for command in view_setting_commands(&settings, &fresh) {
                if let Err(refusal) = view.doc.dispatch(command) {
                    log_error(&format!(
                        "the new document refused a view setting: {refusal:?}"
                    ));
                }
            }
            let laid_at = view.relayout_pages();
            view.note_layout(laid_at);
            view.clear_refusal(cx);
            let change = FlatTextChange::between(&earlier, view.doc().flat_text());
            view.set_selection(change.map(anchor), change.map(focus), cx);
            view.keep_places_through(&earlier, change, scroll_anchor);
        });
        self.revision = self.view.read(cx).session().revision();
        let version = self.view.read(cx).doc().source().version();
        self.host
            .document_version_replaced(DocumentRevision(self.revision), version);
        self.faces = list_faces(self.view.read(cx).doc(), &self.fonts);
        self.stand_ins = list_stand_ins(self.view.read(cx), &self.fonts);
        self.drawing_font.take();
        self.characters.clear();
        if self.host.hears_fonts_needed() {
            let text = Arc::clone(self.view.read(cx).doc().flat_text());
            text.add_new_characters(None, &mut self.characters);
            self.text = Some(text);
            self.fonts_need_scan = true;
        } else {
            self.text = None;
            self.fonts_need_scan = false;
        }
        cx.notify();
    }

    /// Tells the host what the reader's session shares when it changed: at once when the last
    /// message is [`PRESENCE_SEND_MS`] old, or else when that time has passed, with the state of
    /// then, so that the last state always goes.
    fn share_presence(&mut self, cx: &mut Context<Self>) {
        let presence = self.view.read(cx).local_presence();
        if self.presence.as_ref() == Some(&presence) {
            return;
        }
        let now = latency::now_ms();
        let wait_ms = PRESENCE_SEND_MS - (now - self.presence_sent_at);
        if wait_ms <= 0.0 {
            self.presence_send = None;
            self.presence_sent_at = now;
            self.host.presence_changed(&presence);
            self.presence = Some(presence);
        } else if self.presence_send.is_none() {
            let delay = Duration::from_secs_f64(wait_ms / 1000.0);
            self.presence_send = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                this.update(cx, |this, cx| {
                    this.presence_send = None;
                    this.share_presence(cx);
                })
                .ok();
            }));
        }
    }

    /// Carries out an action of the avatar stack on the view: a jump to a person, or the start
    /// or the end of follow mode.
    pub fn run_presence_action(&mut self, action: &PresenceAction, cx: &mut Context<Self>) {
        self.view.update(cx, |view, cx| match action {
            PresenceAction::Jump(actor_id) => {
                view.jump_to_collaborator(actor_id, cx);
            }
            PresenceAction::Follow(actor_id) => {
                view.set_following(actor_id.as_deref(), cx);
            }
        });
    }

    /// Adds dynamically fetched font files (for example Compatifont stand-ins loaded on demand),
    /// re-lays out the document, updates the font picker list and clears the cached stand-in
    /// lookup so the toolbar label refreshes immediately.
    ///
    /// # Errors
    ///
    /// Returns an error if re-laying out the document with the added fonts fails.
    pub fn add_fonts(
        &mut self,
        font_files: &[Vec<u8>],
        cx: &mut Context<Self>,
    ) -> anyhow::Result<usize> {
        let added = self.view.update(cx, |view, cx| {
            let added = view.doc.add_font_bytes(font_files)?;
            if added > 0 {
                let _ = view.relayout_pages();
                cx.notify();
            }
            anyhow::Ok(added)
        })?;
        if added > 0 {
            // The window's text system draws the font list's names in their faces, and holds
            // only the faces that it is given, as the page's fonts at the start.
            let faces = font_files.iter().map(|bytes| Cow::Owned(bytes.clone()));
            if let Err(error) = cx.text_system().add_fonts(faces.collect()) {
                log_error(&format!(
                    "the window's text system refused the fonts: {error:#}"
                ));
            }
            let view = self.view.read(cx);
            self.fonts = font_families(view.doc().fonts());
            self.faces = list_faces(view.doc(), &self.fonts);
            self.stand_ins = list_stand_ins(view, &self.fonts);
            self.drawing_font.take();
            cx.notify();
        }
        Ok(added)
    }

    /// Notifies the host about any unloaded font families referenced by the open document.
    fn request_document_missing_fonts(&mut self, cx: &mut Context<Self>) {
        if !self.host.hears_fonts_needed() {
            return;
        }
        let missing = self.view.read(cx).doc().missing_font_families();
        self.request_missing_fonts(&missing, cx);
    }

    /// Notifies the host once per session for each family in `candidates` that lacks both its own
    /// face and its direct Compatifont stand-in.
    fn request_missing_fonts(&mut self, candidates: &[String], cx: &mut Context<Self>) {
        let missing: Vec<String> = {
            let doc = self.view.read(cx).doc();
            candidates
                .iter()
                .filter(|family| {
                    let trimmed = family.trim();
                    !trimmed.is_empty()
                        && !doc.has_face_or_stand_in(trimmed)
                        && self.requested_fonts.insert(trimmed.to_ascii_lowercase())
                })
                .cloned()
                .collect()
        };
        if !missing.is_empty() {
            self.host.fonts_needed(&missing);
        }
    }

    /// The family that draws the text that asks for the font family `family` in the view's
    /// document: `family` itself, its stand-in, or none when no face draws it. The font box asks
    /// at each redraw, so the answer for the last family is kept.
    fn drawing_font(&self, view: &EditorView, family: &str) -> Option<SharedString> {
        let mut known = self.drawing_font.borrow_mut();
        if let Some((asked, drawn)) = known.as_ref()
            && asked == family
        {
            return drawn.clone();
        }
        let drawn = view.doc.drawing_family(family).map(SharedString::from);
        *known = Some((family.to_owned(), drawn.clone()));
        drawn
    }

    /// Sets the theme of the view and of the chrome, as the page's own theme button asks.
    pub fn set_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        let outcome = self.view.update(cx, |view, cx| {
            view.dispatch(EditorCommand::SetTheme(theme), cx)
        });
        match outcome {
            Ok(_) => self.theme = theme,
            Err(refusal) => log_error(&format!("the view refused the page's theme: {refusal:?}")),
        }
        cx.notify();
    }

    /// Sets the unit of the rulers and the dialogs' lengths, as the page asks; the host does not
    /// hear it back ([`AppHost::unit_changed`]).
    pub fn set_unit(&mut self, unit: MeasurementUnit, cx: &mut Context<Self>) {
        let outcome = self.view.update(cx, |view, cx| {
            view.dispatch(EditorCommand::SetMeasurementUnit(unit), cx)
        });
        match outcome {
            Ok(_) => self.unit = unit,
            Err(refusal) => log_error(&format!("the view refused the page's unit: {refusal:?}")),
        }
        cx.notify();
    }

    /// The editor's view.
    #[must_use]
    pub const fn view(&self) -> &Entity<EditorView> {
        &self.view
    }

    /// The document host.
    #[must_use]
    pub const fn host(&self) -> &H {
        &self.host
    }

    /// The document host, to change what it shows; the caller then redraws the view.
    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// Hands the host the document's file of its committed revision, as Save asks; the file is
    /// written without the layout of the pages.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.host.save_document(&self.view, window, cx) {
            return;
        }
        let saved = DocxExportJob::capture(self.view.read(cx).session())
            .map_err(|error| error.to_string())
            .and_then(|file| self.host.save_file(file));
        if let Err(error) = saved {
            log_error(&format!("the document was not saved: {error}"));
        }
    }

    /// Lets go of the keyboard after a request that the host answers with a field or a dialog of
    /// its own, when those lie beside the editor ([`AppHost::shares_the_keyboard`]). The editor
    /// then holds no focus, so that it does not take the keyboard back when it draws its next
    /// frame (a web page's editor puts the browser's focus back in its own text field when the
    /// document gains the focus). The host gives the focus back to the document when the person
    /// is done, and a click in the document gives it back too.
    fn give_keyboard_to_host(&self, window: &mut Window, cx: &mut App) {
        if self.host.shares_the_keyboard() {
            window.blur(cx);
        }
    }

    /// The ruler geometry of the page that holds the selection's focus, or else of the page in
    /// the middle of the viewport.
    fn ruler(
        &self,
        view: &EditorView,
        format: &SelectionFormat,
        setup: &PageSetup,
    ) -> RulerGeometry {
        let viewport = view.viewport();
        let canvas = view.canvas_bounds().origin;
        let origin = self.origin.get();
        let page = ruler_page(viewport).and_then(|page| viewport.page_box(page));
        let (page_left, page_top, scale) =
            page.map_or((0.0, 0.0, viewport.zoom() as f32 * 96.0 / 1440.0), |rect| {
                (
                    f32::from(canvas.x - origin.x) + rect.left as f32,
                    f32::from(canvas.y - origin.y) + rect.top as f32,
                    (rect.width / f64::from(setup.width_twips.max(1))) as f32,
                )
            });
        let indents = match (
            format.indent_start_twips,
            format.indent_end_twips,
            first_line_twips(format),
        ) {
            (Some(left), Some(right), Some(first_line)) => Some(Indents {
                left: Twips(left),
                right: Twips(right),
                first_line: Twips(first_line),
            }),
            _ => None,
        };
        RulerGeometry {
            unit: view.session().view_state().unit,
            page_left,
            page_top,
            scale,
            page_width: Twips(setup.width_twips),
            page_height: Twips(setup.height_twips),
            margins: Margins {
                left: Twips(setup.margin_left_twips),
                right: Twips(setup.margin_right_twips),
                top: Twips(setup.margin_top_twips),
                bottom: Twips(setup.margin_bottom_twips),
            },
            indents,
            tab_stops: format.tab_stops.clone(),
        }
    }
}

/// Whether the viewport holds the drawing of a page near the viewport.
fn first_page_drawn(viewport: &Viewport) -> bool {
    viewport.frame().is_some_and(|frame| {
        frame
            .pages
            .iter()
            .any(|page| viewport.drawings().drawing(page.index).is_some())
    })
}

/// The commands that give a new session, whose view settings are `fresh`, the view settings
/// `settings` of the session that it replaces.
fn view_setting_commands(
    settings: &EditorViewState,
    fresh: &EditorViewState,
) -> Vec<EditorCommand> {
    let toggles = [
        (
            settings.show_ruler != fresh.show_ruler,
            EditorCommand::ToggleRuler,
        ),
        (
            settings.show_formatting_marks != fresh.show_formatting_marks,
            EditorCommand::ToggleFormattingMarks,
        ),
        (
            settings.compact_chrome != fresh.compact_chrome,
            EditorCommand::ToggleCompactChrome,
        ),
        (
            settings.show_word_count_pill != fresh.show_word_count_pill,
            EditorCommand::ToggleWordCountPill,
        ),
    ];
    let mut commands: Vec<EditorCommand> = toggles
        .into_iter()
        .filter_map(|(differs, command)| differs.then_some(command))
        .collect();
    if settings.editing_mode != fresh.editing_mode {
        commands.push(EditorCommand::SetEditingMode(settings.editing_mode));
    }
    commands.push(EditorCommand::SetZoom(settings.zoom));
    commands.push(EditorCommand::SetTheme(settings.theme));
    commands.push(EditorCommand::SetMeasurementUnit(settings.unit));
    commands.extend(settings.active_dialog.and_then(reopen_command));
    commands
}

/// The command that opens `dialog` again in a new session; none for the find bar, whose search
/// the new session does not have.
const fn reopen_command(dialog: UiDialog) -> Option<EditorCommand> {
    match dialog {
        UiDialog::FocusTitle => Some(EditorCommand::FocusTitle),
        UiDialog::PageSetup => Some(EditorCommand::OpenPageSetup),
        UiDialog::Find | UiDialog::FindAndReplace => None,
        UiDialog::LinkPopover => Some(EditorCommand::OpenLinkPopover),
        UiDialog::InsertTable => Some(EditorCommand::OpenInsertTable),
        UiDialog::TableProperties => Some(EditorCommand::OpenTableProperties),
        UiDialog::Indentation => Some(EditorCommand::OpenIndentation),
        UiDialog::CustomSpacing => Some(EditorCommand::OpenSpacing),
        UiDialog::WordCount => Some(EditorCommand::OpenWordCount),
        UiDialog::MenuSearch => Some(EditorCommand::OpenMenuSearch),
        UiDialog::KeyboardShortcuts => Some(EditorCommand::OpenShortcuts),
        UiDialog::CommentDraft => Some(EditorCommand::OpenCommentDraft),
    }
}

/// The page that holds the selection's focus when that focus is visible in the viewport, or else
/// the page in the middle of the viewport.
fn ruler_page(viewport: &Viewport) -> Option<usize> {
    let frame = viewport.frame()?;
    let height = viewport.viewport_height();
    let focus = viewport
        .focus_box()
        .map(|rect| rect.top + rect.height / 2.0)
        .filter(|&middle| middle >= 0.0 && middle <= height);
    focus
        .and_then(|middle| {
            frame.pages.iter().map(|shown| shown.index).find(|&page| {
                viewport
                    .page_box(page)
                    .is_some_and(|rect| rect.top <= middle && middle <= rect.top + rect.height)
            })
        })
        .or(Some(frame.current_page))
}

/// The page that the view shows, the number of pages and the zoom that the pages have.
fn page_status(view: &EditorView) -> PageStatus {
    let viewport = view.viewport();
    // The core keeps its zoom between 25% and 400%.
    let zoom_percent = (viewport.zoom() * 100.0).round() as u16;
    PageStatus {
        current: viewport.current_page(),
        count: viewport.page_count(),
        zoom_percent,
    }
}

/// The box in the window that holds the selection's boxes, or the caret's box.
fn selection_bounds(view: &EditorView) -> Option<Bounds<Pixels>> {
    let origin = view.canvas_bounds().origin;
    let viewport = view.viewport();
    let boxes = viewport.selection_boxes();
    let rect = boxes
        .into_iter()
        .reduce(|all, rect| {
            let left = all.left.min(rect.left);
            let top = all.top.min(rect.top);
            let right = (all.left + all.width).max(rect.left + rect.width);
            let bottom = (all.top + all.height).max(rect.top + rect.height);
            crate::contract::Rect {
                left,
                top,
                width: right - left,
                height: bottom - top,
            }
        })
        .or_else(|| viewport.focus_box())?;
    Some(crate::viewport::paint::window_bounds(origin, rect))
}

impl<H: AppHost> Focusable for HostedView<H> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.read(cx).focus_handle(cx)
    }
}

impl<H: AppHost> Render for HostedView<H> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_person(cx);
        if self.fonts_need_scan {
            self.fonts_need_scan = false;
            if self.host.hears_fonts_needed() {
                let this = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.request_document_missing_fonts(cx);
                    });
                });
            }
        }
        let origin = self.origin.clone();
        div().relative().size_full().child(self.view.clone()).child(
            // Over the view at its top left corner: it records where the view is.
            canvas(
                move |bounds, _, _| origin.set(bounds.origin),
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }
}

impl<H: AppHost> ChromeTarget for HostedView<H> {
    fn chrome_state(&self, cx: &App) -> ChromeState {
        let view = self.view.read(cx);
        let session = view.session();
        let format = view.selection_format();
        let has_selection = !session.selection().is_collapsed();
        let source = session.source();
        let find_seed = has_selection
            .then(|| source.plain_text(Some(session.selection_range())))
            .filter(|text| !text.is_empty() && !text.contains('\n'));
        let in_table = source
            .cell_of(session.selection().focus.paragraph)
            .is_some();
        let page_setup = source.page_setup(session.selection().focus);
        let pages = page_status(view);
        let mut document_words = view.doc().flat_text().word_count();
        document_words.pages = pages.count.max(1);
        let (theme_headings, theme_body) = source.theme_fonts();
        let headings =
            SharedString::from(theme_headings.unwrap_or_else(|| OFFICE_THEME_FONTS.0.to_owned()));
        let body =
            SharedString::from(theme_body.unwrap_or_else(|| OFFICE_THEME_FONTS.1.to_owned()));
        let doc_colors = source.theme_colors();
        let mut palette_colors = OFFICE_THEME_COLORS.0;
        for (slot, rgb) in palette_colors.iter_mut().zip(doc_colors) {
            if let Some([r, g, b]) = rgb {
                *slot = Rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b));
            }
        }
        ChromeState {
            title: SharedString::from(self.host.document_title().to_owned()),
            sync: self.host.sync_status(),
            auto_save: self.host.auto_save_enabled(),
            agents: self.host.live_agent_count(cx),
            update_pill: self.host.update_pill(cx),
            account: self.host.account_state(cx),
            drawing_font: format
                .font_family
                .as_deref()
                .and_then(|family| self.drawing_font(view, family)),
            has_selection,
            selection: Some(session.selection()),
            find_seed,
            in_table,
            cell_size: in_table.then(|| view.focus_cell_size()).flatten(),
            can_undo: session.can_undo(),
            can_redo: session.can_redo(),
            has_copied_formatting: session.has_copied_formatting(),
            view: session.view_state().clone(),
            fonts: FontChoices {
                headings,
                body,
                recent: Vec::new(),
                all: self.fonts.clone(),
                faces: self.faces.clone(),
                stand_ins: self.stand_ins.clone(),
            },
            theme_colors: ThemeColors(palette_colors),
            ruler: self.ruler(view, &format, &page_setup),
            page_setup,
            find: FindStatus {
                matches: session.find_matches().len(),
                current: session.current_match_index(),
            },
            words: WordCountStatus {
                document: document_words,
                selection: has_selection.then(|| session.word_count()),
            },
            pages,
            link_text: session.link_text(),
            link_range: caret_link_range(session),
            selection_bounds: selection_bounds(view),
            link_bounds: view.active_link_bounds(),
            refusal: view.refusal().cloned(),
            collaborators: view.presences().avatars(latency::now_ms()),
            following: view.presences().following().map(SharedString::from),
            access: session.editing_access(),
            review: self.review_items(session),
            format,
        }
    }

    fn supports(&self, _: &EditorCommand) -> bool {
        true
    }

    fn host_capabilities(&self) -> HostCapabilities {
        self.host.capabilities()
    }

    fn dispatch(
        &mut self,
        command: EditorCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<CommandOutcome, EditRefusal> {
        if matches!(command, EditorCommand::OpenInsertImage) {
            self.host.pick_image(&self.view, window, cx);
            cx.notify();
            return Ok(CommandOutcome::ViewUpdated);
        }
        let requested_font = match &command {
            EditorCommand::SetFontFamily(family) => Some(family.clone()),
            _ => None,
        };
        let outcome = self.view.update(cx, |view, cx| view.dispatch(command, cx));
        if outcome.is_ok()
            && let Some(family) = requested_font
        {
            self.request_missing_fonts(&[family], cx);
        }
        if matches!(outcome, Ok(CommandOutcome::SaveRequested)) {
            self.save(window, cx);
        }
        cx.notify();
        outcome
    }

    fn host_action(&mut self, action: HostAction, window: &mut Window, cx: &mut Context<Self>) {
        let opens_ui = opens_host_ui(&action);
        if !self.host.carry_out(&action, &self.view, window, cx) {
            self.host.send_action(action);
        }
        if opens_ui {
            self.give_keyboard_to_host(window, cx);
        }
        cx.notify();
    }

    fn clear_refusal(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.view.update(cx, |view, cx| view.clear_refusal(cx));
        cx.notify();
    }

    fn chrome_config(&self) -> &ChromeConfig {
        self.host.chrome_config()
    }

    fn run_custom(&mut self, id: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if !self.host.carry_out_custom(&id, &self.view, window, cx) {
            self.host.run_custom(&id);
            // The page carries out its own items, with a dialog or a panel of its own as it likes.
            self.give_keyboard_to_host(window, cx);
        }
        cx.notify();
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.start_rename();
        self.give_keyboard_to_host(window, cx);
        cx.notify();
    }

    fn paste(&mut self, kind: PasteKind, window: &mut Window, cx: &mut Context<Self>) {
        self.view
            .update(cx, |view, cx| view.paste(kind, window, cx));
        cx.notify();
    }

    fn auto_save_enabled(&self) -> Option<bool> {
        self.host.auto_save_enabled()
    }

    fn set_auto_save(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.view.clone();
        self.host.set_auto_save(enabled, &view, window, cx);
        cx.notify();
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let view = self.view.clone();
        self.host.request_close(&view, window, cx)
    }

    fn recent_documents(&self) -> Vec<RecentDocument> {
        self.host.recent_documents()
    }

    fn open_recent_document(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.host.open_recent_document(path, window, cx);
        cx.notify();
    }

    fn remove_recent_document(&mut self, path: &str, cx: &mut Context<Self>) {
        self.host.remove_recent_document(path, cx);
        cx.notify();
    }

    fn clear_recent_documents(&mut self, cx: &mut Context<Self>) {
        self.host.clear_recent_documents(cx);
        cx.notify();
    }

    fn list_folder(&self, folder: Option<&str>) -> FolderListing {
        self.host.list_folder(folder)
    }

    fn agent_popover_info(&self, cx: &App) -> AgentPopoverInfo {
        self.host.agent_popover_info(cx)
    }

    fn about_updates_snapshot(&self, cx: &App) -> AboutUpdatesSnapshot {
        self.host.about_updates_snapshot(cx)
    }

    fn set_update_mode(&mut self, mode: UpdateMode, cx: &mut Context<Self>) {
        self.host.set_update_mode(mode, cx);
        cx.notify();
    }

    fn check_for_updates_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.check_for_updates_now(window, cx);
        cx.notify();
    }

    fn download_available_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.download_available_update(window, cx);
        cx.notify();
    }

    fn restart_to_apply_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.restart_to_apply_update(window, cx);
    }

    fn mark_whats_new_presented(&mut self, cx: &mut Context<Self>) {
        self.host.mark_whats_new_presented(cx);
    }

    fn take_pending_whats_new(&mut self, cx: &mut Context<Self>) -> bool {
        self.host.take_pending_whats_new(cx)
    }

    fn account_action(
        &mut self,
        action: AccountAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.host.account_action(action, window, cx);
        cx.notify();
    }

    fn presence_action(
        &mut self,
        action: PresenceAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_presence_action(&action, cx);
        cx.notify();
    }
}

/// The edit session and the viewport of the DOCX file `bytes`, laid out with `fonts`, of
/// `face_count` faces, whose layout opens in steps from its first page where the document
/// allows it ([`DocSession::open_docx_bytes`]).
///
/// # Errors
///
/// The error of the reader or of the layout.
pub fn open_document(
    bytes: &[u8],
    fonts: f_office_fonts::FontDb,
    face_count: usize,
) -> anyhow::Result<(DocSession, Viewport)> {
    let mut doc = DocSession::open_docx_bytes(fonts, face_count, bytes, Some(0))?;
    let viewport = Viewport::open(&mut doc);
    Ok((doc, viewport))
}

/// The user-facing font families for the editor's font picker, each once in alphabetical order:
/// every real Windows/Word family backed by Compatifont (`f_office_docx::compatifont_word_families`)
/// plus any non-CF real system/loaded family in `fonts`. Stand-in `* CF` names (such as `Arimo CF`
/// or `Tinos CF`) are always excluded so users never select or save them into `.docx` files, and
/// so are hidden families, such as the system's own faces whose names start with a dot
/// ([`f_office_fonts::FamilyName::is_hidden`]).
#[must_use]
pub fn font_families(fonts: &f_office_fonts::FontDb) -> Vec<SharedString> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut names: Vec<String> = Vec::new();
    for family in f_office_docx::compatifont_word_families() {
        if seen.insert(family.to_ascii_lowercase()) {
            names.push(family);
        }
    }
    for (_, face) in fonts.faces() {
        let family = face.family.trim();
        if !family.is_empty()
            && !f_office_fonts::FamilyName::new(family).is_hidden()
            && !f_office_docx::is_compatifont_stand_in(family)
            && seen.insert(family.to_ascii_lowercase())
        {
            names.push(family.to_owned());
        }
    }
    names.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    names.into_iter().map(SharedString::from).collect()
}

/// The family whose face draws each font of `names` in `doc`, keyed by the font's name: the
/// font's own family or its stand-in, such as Arimo CF for Arial. A font that no face draws has
/// no entry.
fn list_faces(doc: &DocSession, names: &[SharedString]) -> BTreeMap<SharedString, SharedString> {
    names
        .iter()
        .filter_map(|name| {
            doc.drawing_family(name)
                .map(|face| (name.clone(), SharedString::from(face)))
        })
        .collect()
}

/// The family that draws each font of the font list in its place in the document of `view`,
/// keyed by the font's name: each of `names` and the theme's two fonts. It is the family whose
/// face draws the font where that is another family, or, while no face draws it, the
/// Compatifont family that will once the host loads its file, such as Tinos CF for Times New
/// Roman. A font that its own face draws, or that no family draws in its place, has no entry.
fn list_stand_ins(
    view: &EditorView,
    names: &[SharedString],
) -> BTreeMap<SharedString, SharedString> {
    let doc = view.doc();
    let (headings, body) = view.session().source().theme_fonts();
    let theme = [
        headings.unwrap_or_else(|| OFFICE_THEME_FONTS.0.to_owned()),
        body.unwrap_or_else(|| OFFICE_THEME_FONTS.1.to_owned()),
    ]
    .map(SharedString::from);
    names
        .iter()
        .chain(&theme)
        .filter_map(|name| {
            let stand_in = match doc.drawing_family(name) {
                Some(face) if face.eq_ignore_ascii_case(name) => None,
                Some(face) => Some(face),
                None => doc.stand_in_family(name),
            };
            stand_in.map(|stand_in| (name.clone(), SharedString::from(stand_in)))
        })
        .collect()
}

/// The view of `doc`, whose pages `viewport` shows, with the host `host`, focused in `window`;
/// `fonts` names the font families of the font list. It binds the chrome's keys of the app, once.
pub fn hosted_view<H: AppHost>(
    doc: DocSession,
    viewport: Viewport,
    host: H,
    fonts: Vec<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<HostedView<H>> {
    let view = cx.new(|cx| EditorView::new(doc, viewport, cx));
    let hosted = cx.new(|cx| HostedView::new(view.clone(), host, fonts, window, cx));
    hosted.update(cx, |this, cx| this.host.on_attached(&view, window, cx));
    if let Err(error) = bind_keys(&hosted, cx) {
        log_error(&format!("the command table's keys: {error:#}"));
    }
    if !hosted.read(cx).chrome_config().paper_only {
        let focus = hosted.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }
    hosted
}

/// Opens a window of `cx` with the editor chrome around the [`hosted_view`] of `doc`. The app's
/// asset source must be [`crate::chrome::icons::IconAssets`].
pub fn open_editor_window<H: AppHost>(
    doc: DocSession,
    viewport: Viewport,
    host: H,
    fonts: Vec<SharedString>,
    options: gpui::WindowOptions,
    cx: &mut App,
) -> Task<anyhow::Result<WindowHandle<EditorShell>>> {
    cx.open_window(options, move |window, cx| {
        let hosted = hosted_view(doc, viewport, host, fonts, window, cx);
        cx.new(|cx| EditorShell::new(hosted, window, cx))
    })
}

/// Writes an error of the app where its platform shows errors: the browser's console, or the
/// standard error of the desktop app.
pub fn log_error(message: &str) {
    #[cfg(target_family = "wasm")]
    web_sys::console::error_1(&message.into());
    #[cfg(not(target_family = "wasm"))]
    eprintln!("{message}");
}

#[cfg(test)]
#[cfg(not(target_family = "wasm"))]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use f_office_fonts::FontDb;
    use gpui::{Entity, Focusable as _, TestAppContext, WindowHandle};

    use super::{AppHost, HostedView, font_families, hosted_view};
    use crate::chrome::command::Command;
    use crate::chrome::command_table::TopMenu;
    use crate::chrome::{ChromeConfig, ChromeState, ChromeTarget as _, CustomItem, EditorShell};
    use crate::contract::{
        DocHost, EditorCommand, EditorSession, EditorViewState, FindQuery, HostAction,
        HostCapabilities, MeasurementUnit, SyncStatus, ThemeMode, UiDialog, ZoomLevel,
    };
    use crate::doc::{DocSession, load_test_fonts};
    use crate::export::DocumentRevision;
    use crate::view::sample_editor;

    /// A host that keeps the actions and the saved files that it gets, counts the changes of the
    /// document, the first frames and the renames that it starts, keeps each change of the
    /// menus and of the unit that it hears, and draws the chrome that `chrome` says. With `page`, its fields and
    /// dialogs take the keyboard from the editor, as a web page's do.
    #[derive(Default)]
    struct RecordingHost {
        actions: Rc<RefCell<Vec<HostAction>>>,
        saved: Rc<RefCell<Vec<Vec<u8>>>>,
        changes: Rc<Cell<usize>>,
        frames: Rc<Cell<usize>>,
        compact: Rc<RefCell<Vec<bool>>>,
        units: Rc<RefCell<Vec<MeasurementUnit>>>,
        renames: Rc<Cell<usize>>,
        image_picks: Rc<Cell<usize>>,
        fonts_needed: Rc<RefCell<Vec<String>>>,
        chrome: ChromeConfig,
        page: bool,
    }

    impl DocHost for RecordingHost {
        fn capabilities(&self) -> HostCapabilities {
            HostCapabilities {
                share: true,
                connect_agent: true,
                open_document_list: true,
                print: true,
                move_to_trash: true,
            }
        }

        fn document_title(&self) -> &str {
            "Plan"
        }

        fn sync_status(&self) -> SyncStatus {
            SyncStatus::Saved
        }

        fn send_action(&mut self, action: HostAction) {
            self.actions.borrow_mut().push(action);
        }

        fn save_docx(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.saved.borrow_mut().push(bytes.to_vec());
            Ok(())
        }
    }

    impl AppHost for RecordingHost {
        fn document_changed(&mut self, _: DocumentRevision) {
            self.changes.set(self.changes.get() + 1);
        }

        fn first_frame(&mut self) {
            self.frames.set(self.frames.get() + 1);
        }

        fn chrome_config(&self) -> &ChromeConfig {
            &self.chrome
        }

        fn chrome_changed(&mut self, compact: bool) {
            self.compact.borrow_mut().push(compact);
        }

        fn unit_changed(&mut self, unit: MeasurementUnit) {
            self.units.borrow_mut().push(unit);
        }

        fn start_rename(&mut self) {
            self.renames.set(self.renames.get() + 1);
        }

        fn pick_image(
            &mut self,
            _: &Entity<crate::view::EditorView>,
            _: &mut gpui::Window,
            _: &mut gpui::Context<HostedView<Self>>,
        ) -> bool {
            self.image_picks.set(self.image_picks.get() + 1);
            true
        }

        fn fonts_needed(&mut self, families: &[String]) {
            self.fonts_needed
                .borrow_mut()
                .extend(families.iter().cloned());
        }

        fn shares_the_keyboard(&self) -> bool {
            self.page
        }
    }

    /// The app's window on the sample document, with the hosted view in it.
    struct OpenSample {
        window: WindowHandle<EditorShell>,
        hosted: Entity<HostedView<RecordingHost>>,
        fonts: FontDb,
        face_count: usize,
    }

    /// Opens the app's window on the sample document, with `host`.
    fn open_sample(cx: &mut TestAppContext, host: RecordingHost) -> OpenSample {
        cx.update(gpui_component::init);
        let (fonts, face_count) = load_test_fonts();
        let families = font_families(&fonts);
        let (doc, viewport) =
            sample_editor(fonts.clone(), face_count).expect("the sample lays out");
        let slot: Rc<RefCell<Option<Entity<HostedView<RecordingHost>>>>> = Rc::default();
        let kept = slot.clone();
        let window = cx.add_window(move |window, cx| {
            let hosted = hosted_view(doc, viewport, host, families, window, cx);
            *kept.borrow_mut() = Some(hosted.clone());
            EditorShell::new(hosted, window, cx)
        });
        // The first frames size the viewport and place the page.
        cx.run_until_parked();
        let hosted = slot
            .borrow()
            .clone()
            .expect("the window made the hosted view");
        OpenSample {
            window,
            hosted,
            fonts,
            face_count,
        }
    }

    /// Runs `command` as the chrome does.
    fn run(cx: &mut TestAppContext, sample: &OpenSample, command: EditorCommand) {
        sample
            .window
            .update(cx, |shell, window, cx| {
                shell.run(Command::Editor(command), window, cx);
            })
            .expect("the window is open");
        cx.run_until_parked();
    }

    #[gpui::test]
    fn the_rulers_start_at_the_page_and_every_action_reaches_the_host(cx: &mut TestAppContext) {
        let host = RecordingHost::default();
        let actions = host.actions.clone();
        let OpenSample { window, hosted, .. } = open_sample(cx, host);
        let view = cx.read(|cx| hosted.read(cx).view().clone());

        let (ruler, page, origin) = cx.read(|cx| {
            let hosted = hosted.read(cx);
            let page = hosted.view().read(cx).page_window_bounds(0);
            (hosted.chrome_state(cx).ruler, page, hosted.origin.get())
        });
        let page = page.expect("the page is near the viewport");
        let left = f32::from(page.origin.x - origin.x);
        let top = f32::from(page.origin.y - origin.y);
        assert!(
            (ruler.page_left - left).abs() < 0.5,
            "{ruler:?} against {left}"
        );
        assert!(
            (ruler.page_top - top).abs() < 0.5,
            "{ruler:?} against {top}"
        );
        assert!(top >= 0.0, "the page's top is in the view, at {top}");

        // An action of the view, such as Ctrl+click on a link, and one of the chrome.
        view.update(cx, |_, cx| {
            cx.emit(HostAction::OpenUrl {
                url: "https://example.com/".to_owned(),
            });
        });
        window
            .update(cx, |shell, window, cx| {
                shell.run(Command::Host(HostAction::Share), window, cx);
            })
            .expect("the window is open");
        cx.run_until_parked();
        assert_eq!(
            *actions.borrow(),
            vec![
                HostAction::OpenUrl {
                    url: "https://example.com/".to_owned()
                },
                HostAction::Share
            ]
        );
    }

    #[gpui::test]
    fn rulers_follow_visible_page_when_caret_page_scrolls_off_screen(cx: &mut TestAppContext) {
        let sample = open_sample(cx, RecordingHost::default());
        let view = cx.read(|cx| sample.hosted.read(cx).view().clone());
        let page0_selection = cx.read(|cx| view.read(cx).session().selection());
        run(cx, &sample, EditorCommand::InsertPageBreak);
        run(cx, &sample, EditorCommand::SetSelection(page0_selection));
        let scroll_delta = cx.read(|cx| {
            let vp = view.read(cx).viewport();
            assert!(
                vp.page_count() >= 2,
                "expected at least 2 pages after page break"
            );
            assert_eq!(super::ruler_page(vp), Some(0));
            let p0 = vp.page_box(0).expect("page 0 box");
            let p1 = vp.page_box(1).expect("page 1 box");
            (p1.top - p0.top) as f32
        });

        // Scroll page 2 into the viewport while the caret remains on page 1 (which is still in
        // the near-viewport buffer, above the top edge).
        view.update(cx, |view, cx| view.scroll_by(scroll_delta, cx));
        cx.run_until_parked();

        let (selected_page, focus_top, current_page, ruler, page1, origin) = cx.read(|cx| {
            let hosted = sample.hosted.read(cx);
            let vp = hosted.view().read(cx).viewport();
            (
                super::ruler_page(vp),
                vp.focus_box().map(|r| r.top + r.height / 2.0),
                vp.current_page(),
                hosted.chrome_state(cx).ruler,
                hosted.view().read(cx).page_window_bounds(1),
                hosted.origin.get(),
            )
        });

        assert_eq!(current_page, 1, "page 2 should now cover the viewport");
        assert!(
            focus_top.is_some_and(|top| top < 0.0),
            "expected page 1 caret still in near buffer above top edge, got {focus_top:?}"
        );
        assert_eq!(
            selected_page,
            Some(1),
            "ruler must switch to the visible page when the caret page scrolls off-screen"
        );
        let page1 = page1.expect("page 2 bounds");
        let expected_top = f32::from(page1.origin.y - origin.y);
        assert!(
            (ruler.page_top - expected_top).abs() < 0.5,
            "ruler.page_top={} should align with visible page 2 top={expected_top}",
            ruler.page_top
        );
    }

    /// The host hears once of each time the person hides or shows the menus, and no other view
    /// setting reaches it. Without the chrome's header, File > Rename shows the hidden menus again
    /// and asks the host to start the rename in its own title field, with no host action.
    #[gpui::test]
    fn the_host_hears_the_menus_hide_and_show_and_a_rename_without_the_header(
        cx: &mut TestAppContext,
    ) {
        let mut chrome = ChromeConfig::full();
        chrome.header = false;
        let host = RecordingHost {
            chrome,
            ..RecordingHost::default()
        };
        let (compact, renames, actions) = (
            host.compact.clone(),
            host.renames.clone(),
            host.actions.clone(),
        );
        let sample = open_sample(cx, host);
        let rename = sample
            .window
            .update(cx, |shell, _, cx| {
                shell.available(&Command::Editor(EditorCommand::FocusTitle), cx)
            })
            .expect("the window is open");
        assert!(rename, "File > Rename without the header");
        assert!(compact.borrow().is_empty(), "the menus have not changed");

        run(cx, &sample, EditorCommand::ToggleCompactChrome);
        assert_eq!(*compact.borrow(), [true], "the menus hid");
        run(cx, &sample, EditorCommand::ToggleRuler);
        run(cx, &sample, EditorCommand::SetZoom(ZoomLevel::Percent(150)));
        assert_eq!(*compact.borrow(), [true], "no other view setting");

        run(cx, &sample, EditorCommand::FocusTitle);
        assert_eq!(*compact.borrow(), [true, false], "Rename shows the menus");
        assert_eq!(renames.get(), 1, "the host starts the rename");
        assert!(actions.borrow().is_empty(), "no host action");
        let dialog = cx.read(|cx| {
            let view = sample.hosted.read(cx).view().read(cx);
            view.session().view_state().active_dialog
        });
        assert_eq!(dialog, None, "no dialog of the editor stays open");

        run(cx, &sample, EditorCommand::ToggleCompactChrome);
        run(cx, &sample, EditorCommand::ToggleCompactChrome);
        assert_eq!(*compact.borrow(), [true, false, true, false]);
    }

    /// The host hears once of each unit that the person chooses, and neither of the unit that
    /// the view starts with nor of the unit that the host sets itself.
    #[gpui::test]
    fn the_host_hears_the_person_s_units_and_not_its_own(cx: &mut TestAppContext) {
        let host = RecordingHost::default();
        let units = host.units.clone();
        let sample = open_sample(cx, host);
        assert!(units.borrow().is_empty(), "the starting unit is not heard");

        run(
            cx,
            &sample,
            EditorCommand::SetMeasurementUnit(MeasurementUnit::Centimeters),
        );
        run(
            cx,
            &sample,
            EditorCommand::SetMeasurementUnit(MeasurementUnit::Centimeters),
        );
        run(cx, &sample, EditorCommand::ToggleRuler);
        assert_eq!(*units.borrow(), [MeasurementUnit::Centimeters], "once");

        sample.hosted.update(cx, |hosted, cx| {
            hosted.set_unit(MeasurementUnit::Millimeters, cx);
        });
        cx.run_until_parked();
        let unit = cx.read(|cx| {
            let view = sample.hosted.read(cx).view().read(cx);
            view.session().view_state().unit
        });
        assert_eq!(unit, MeasurementUnit::Millimeters);
        assert_eq!(
            *units.borrow(),
            [MeasurementUnit::Centimeters],
            "the host's own unit"
        );

        run(
            cx,
            &sample,
            EditorCommand::SetMeasurementUnit(MeasurementUnit::Inches),
        );
        assert_eq!(
            *units.borrow(),
            [MeasurementUnit::Centimeters, MeasurementUnit::Inches]
        );
    }

    /// Runs `command` of the chrome, an action of the host or an item of the page too.
    fn run_any(cx: &mut TestAppContext, sample: &OpenSample, command: Command) {
        sample
            .window
            .update(cx, |shell, window, cx| shell.run(command, window, cx))
            .expect("the window is open");
        cx.run_until_parked();
    }

    /// Whether anything in the window has the focus, and whether the document has it.
    fn focus(cx: &mut TestAppContext, sample: &OpenSample) -> (bool, bool) {
        sample
            .window
            .update(cx, |_, window, cx| {
                let document = sample.hosted.read(cx).focus_handle(cx);
                (window.focused(cx).is_some(), document.is_focused(window))
            })
            .expect("the window is open")
    }

    /// Gives the focus to the document, as the page does with `focus_editor`.
    fn focus_document(cx: &mut TestAppContext, sample: &OpenSample) {
        sample
            .window
            .update(cx, |shell, window, cx| shell.focus_document(window, cx))
            .expect("the window is open");
        cx.run_until_parked();
    }

    /// A host whose fields and dialogs lie beside the editor, as a web page's do, gets the
    /// keyboard for the requests that it answers with one of them: Share, a page item and the
    /// rename, by File > Rename and by the view's own Rename. The editor holds no focus after
    /// each, until the host gives it back. Download leaves the focus in the document, and a host
    /// whose dialogs are windows of their own leaves it there after Share too.
    #[gpui::test]
    fn a_page_gets_the_keyboard_for_its_own_fields_and_dialogs(cx: &mut TestAppContext) {
        let mut chrome = ChromeConfig::full();
        chrome.header = false;
        chrome
            .add_item(CustomItem {
                id: "compare".into(),
                menu: TopMenu::Tools,
                top_group: None,
                label: "Compare with Word".into(),
                key: None,
            })
            .expect("a new id");
        let host = RecordingHost {
            chrome,
            page: true,
            ..RecordingHost::default()
        };
        let (renames, actions) = (host.renames.clone(), host.actions.clone());
        let sample = open_sample(cx, host);
        focus_document(cx, &sample);
        assert_eq!(focus(cx, &sample), (true, true));

        run_any(cx, &sample, Command::Host(HostAction::DownloadDocx));
        assert_eq!(focus(cx, &sample), (true, true), "Download keeps it");
        run_any(cx, &sample, Command::Host(HostAction::Share));
        assert_eq!(focus(cx, &sample), (false, false), "Share's dialog");
        focus_document(cx, &sample);
        run_any(cx, &sample, Command::Custom("compare".into()));
        assert_eq!(focus(cx, &sample), (false, false), "the page's item");
        focus_document(cx, &sample);
        run(cx, &sample, EditorCommand::FocusTitle);
        assert_eq!(focus(cx, &sample), (false, false), "the page's title field");
        focus_document(cx, &sample);
        assert_eq!(focus(cx, &sample), (true, true), "the page gives it back");

        // The view's own Rename: the chrome starts the rename in the page and closes the view's
        // dialog, whose close takes no focus back.
        sample
            .window
            .update(cx, |_, window, cx| {
                sample.hosted.update(cx, |hosted, cx| {
                    hosted.dispatch(EditorCommand::FocusTitle, window, cx)
                })
            })
            .expect("the window is open")
            .expect("Rename is no edit");
        cx.run_until_parked();
        assert_eq!(renames.get(), 2, "both renames start in the page");
        assert_eq!(focus(cx, &sample), (false, false), "the view's Rename");
        assert_eq!(
            *actions.borrow(),
            [HostAction::DownloadDocx, HostAction::Share]
        );

        let desktop = open_sample(cx, RecordingHost::default());
        focus_document(cx, &desktop);
        run_any(cx, &desktop, Command::Host(HostAction::Share));
        assert_eq!(focus(cx, &desktop), (true, true), "a window of its own");
    }

    #[gpui::test]
    fn the_host_hears_of_each_edit_and_a_new_file_keeps_the_view_settings(cx: &mut TestAppContext) {
        let host = RecordingHost::default();
        let changes = host.changes.clone();
        let saved = host.saved.clone();
        let frames = host.frames.clone();
        let sample = open_sample(cx, host);
        assert_eq!(frames.get(), 1, "the first page drawn, once");
        // The view settings of the session, and whether it holds a search match.
        let session = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let session = sample.hosted.read(cx).view().read(cx).session();
                (
                    session.view_state().clone(),
                    !session.find_matches().is_empty(),
                )
            })
        };

        // An edit changes the document; the view settings and a dialog do not.
        run(cx, &sample, EditorCommand::InsertText("Draft ".to_owned()));
        assert_eq!(changes.get(), 1, "the edit");
        run(cx, &sample, EditorCommand::SetZoom(ZoomLevel::Percent(150)));
        run(cx, &sample, EditorCommand::ToggleRuler);
        run(cx, &sample, EditorCommand::SetTheme(ThemeMode::Dark));
        run(
            cx,
            &sample,
            EditorCommand::SetMeasurementUnit(MeasurementUnit::Centimeters),
        );
        run(cx, &sample, EditorCommand::OpenWordCount);
        assert_eq!(changes.get(), 1, "no view setting changes the document");
        let settings: EditorViewState = session(cx).0;

        // Another writer's file: the view settings stay, the caret keeps its text, and the host
        // hears of no change.
        let file = |text: &str| {
            let mut other = EditorSession::blank().expect("a new document");
            other
                .dispatch(EditorCommand::InsertText(text.to_owned()))
                .expect("the text goes in");
            other.to_docx_bytes().expect("the file writes")
        };
        let replace = |cx: &mut TestAppContext, text: &str| {
            let doc = DocSession::open_docx_bytes(
                sample.fonts.clone(),
                sample.face_count,
                &file(text),
                None,
            )
            .expect("the file opens");
            let opened_at = crate::latency::now_ms();
            sample
                .hosted
                .update(cx, |hosted, cx| hosted.replace_document(doc, opened_at, cx));
            cx.run_until_parked();
        };
        replace(cx, "Replaced by an agent");
        let view = cx.read(|cx| sample.hosted.read(cx).view().clone());
        let (text, caret) = cx.read(|cx| {
            let view = view.read(cx);
            (view.snapshot().text.to_string(), view.flat_selection())
        });
        assert!(text.contains("Replaced by an agent"), "{text:?}");
        // The caret was at the end of the text that the file replaced, so it is at the end of
        // the new text.
        let end = "Replaced by an agent".len();
        assert_eq!(caret, (end, end), "the caret moves with its text");
        assert_eq!(session(cx).0, settings);
        assert_eq!(changes.get(), 1, "the new file is the host's own");

        // An edit of the new document reaches the host, and Save hands it the file.
        run(cx, &sample, EditorCommand::InsertText("Mine ".to_owned()));
        assert_eq!(changes.get(), 2, "the edit of the new document");
        run(cx, &sample, EditorCommand::SaveNow);
        let saved = saved.borrow();
        let [file] = saved.as_slice() else {
            panic!("one saved file, not {}", saved.len());
        };
        let reopened = EditorSession::from_docx_bytes(file).expect("the saved file opens");
        let text = reopened.source().plain_text(None);
        // "Mine " went in at the caret, at the end of the new text.
        assert!(text.contains("Replaced by an agentMine "), "{text:?}");
        assert_eq!(frames.get(), 1, "the first page drawn, once");

        // The find bar closes with the old document's search.
        run(cx, &sample, EditorCommand::OpenFind);
        let query = FindQuery::new("agent".to_owned());
        run(cx, &sample, EditorCommand::SetFindQuery(query));
        assert_eq!(session(cx).0.active_dialog, Some(UiDialog::Find));
        replace(cx, "Replaced again");
        let (settings, found) = session(cx);
        assert_eq!(settings.active_dialog, None);
        assert!(!found);
    }

    #[gpui::test]
    fn the_open_of_a_replaced_document_is_an_input_that_its_own_drawings_show(
        cx: &mut TestAppContext,
    ) {
        let sample = open_sample(cx, RecordingHost::default());
        let mut other = EditorSession::blank().expect("a new document");
        other
            .dispatch(EditorCommand::InsertText(
                "Another writer's file".to_owned(),
            ))
            .expect("the text goes in");
        let file = other.to_docx_bytes().expect("the file writes");
        let opened_at = crate::latency::now_ms();
        let doc = DocSession::open_docx_bytes(sample.fonts.clone(), sample.face_count, &file, None)
            .expect("the file opens");
        sample
            .hosted
            .update(cx, |hosted, cx| hosted.replace_document(doc, opened_at, cx));
        cx.run_until_parked();
        let view = cx.read(|cx| sample.hosted.read(cx).view().clone());
        let (report, epoch) = cx.read(|cx| {
            let view = view.read(cx);
            (view.latency_report(), view.viewport().document_epoch())
        });
        let [open] = report.records.as_slice() else {
            panic!("the open is the one input: {report:?}");
        };
        assert_eq!(open.source, crate::latency::OPEN_SOURCE);
        assert_eq!(
            open.stamps.input_at.to_bits(),
            opened_at.to_bits(),
            "the open begins when the host had the bytes, before they were read"
        );
        assert!(open.changed_pages(), "the new document's layout: {open:?}");
        let drawing = open
            .presented_by
            .expect("a drawing of the new document showed it");
        assert_eq!(drawing.document_epoch, epoch, "{open:?}");
        assert!(open.stamps.canvas_updated_at.is_some(), "{open:?}");
    }

    #[gpui::test]
    fn chrome_state_exposes_ruler_tab_stops_and_real_page_count(cx: &mut TestAppContext) {
        let host = RecordingHost::default();
        let sample = open_sample(cx, host);

        let stop = crate::contract::TabStop::new(1440, crate::contract::TabStopKind::Left);
        run(
            cx,
            &sample,
            EditorCommand::AddTabStop(stop.kind, stop.position_twips),
        );
        run(cx, &sample, EditorCommand::InsertPageBreak);

        let state = cx.read(|cx| sample.hosted.read(cx).chrome_state(cx));
        assert_eq!(state.ruler.tab_stops, vec![stop]);
        assert!(
            state.pages.count >= 2,
            "page break adds a second page, got {}",
            state.pages.count
        );
        assert_eq!(state.words.document.pages, state.pages.count);
    }

    /// Text typed into a document asks the host for the fonts that draw its characters where
    /// the loaded faces lack them, as an open does: Japanese typed into a blank document whose
    /// only face is a Latin stand-in asks for the East Asian face that Word draws it in.
    #[gpui::test]
    fn typed_text_asks_for_the_faces_of_its_new_characters(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let base_ttf = crate::doc::bundled_ui_font_faces()[0];
        let mut db = FontDb::new();
        let faces = db
            .add_font(synthetic_ttf(base_ttf, "Arimo CF"))
            .expect("Arimo CF loads")
            .len();
        let families = font_families(&db);
        let blank = EditorSession::blank()
            .expect("blank session")
            .to_docx_bytes()
            .expect("blank docx");
        let (doc, viewport) = super::open_document(&blank, db, faces).expect("blank opens");
        let host = RecordingHost::default();
        let fonts_needed = host.fonts_needed.clone();
        let window = cx.add_window(move |window, cx| {
            let hosted = hosted_view(doc, viewport, host, families, window, cx);
            EditorShell::new(hosted, window, cx)
        });
        cx.run_until_parked();
        let at_open = fonts_needed.borrow().clone();
        for text in ["Hello", "日本語"] {
            window
                .update(cx, |shell, window, cx| {
                    shell.run(
                        Command::Editor(EditorCommand::InsertText(text.to_owned())),
                        window,
                        cx,
                    );
                })
                .expect("window open");
            cx.run_until_parked();
        }
        let after = fonts_needed.borrow().clone();
        let asked: Vec<&String> = after.iter().skip(at_open.len()).collect();
        // Word draws Japanese in a run whose East Asian font is Arial in MS Mincho; the faces
        // after it are those in which the layout looks for a character that MS Mincho lacks.
        assert_eq!(
            (at_open.len(), asked.first().map(|family| family.as_str())),
            (0, Some("MS Mincho"))
        );
    }

    /// A font picked for text goes to its East Asian characters too when the face that draws it
    /// names an East Asian code page, as Word gives MS Mincho, and to the Latin slots alone
    /// otherwise, as Word gives Arial.
    #[gpui::test]
    fn an_east_asian_font_picked_for_text_goes_to_its_east_asian_characters_too(
        cx: &mut TestAppContext,
    ) {
        let (window, hosted) = editor_with_faces(cx, vec![named_face("Arimo CF"), mincho_face()]);
        let mut east_asian = Vec::new();
        // The text, then MS Mincho for it, then Arial: Arial leaves its East Asian font.
        for family in ["Arial", "MS Mincho", "Arial"] {
            let text = east_asian.is_empty().then(|| "abc日本".to_owned());
            let commands = (text.map(EditorCommand::InsertText).into_iter())
                .chain([
                    EditorCommand::SelectAll,
                    EditorCommand::SetFontFamily(family.to_owned()),
                ])
                .collect();
            run_commands(cx, window, commands);
            east_asian.push(selection_fonts(cx, &hosted));
        }
        let some = |name: &str| Some(name.to_owned());
        assert_eq!(
            east_asian[1..],
            [
                (some("MS Mincho"), some("MS Mincho")),
                (some("Arial"), some("MS Mincho"))
            ]
        );
        assert_ne!(east_asian[0].1, some("MS Mincho"));
    }

    /// A bundled sans-serif face rewritten under the family name `family`.
    fn named_face(family: &str) -> Vec<u8> {
        let base_ttf = crate::doc::bundled_ui_font_faces()[0];
        synthetic_ttf(base_ttf, family)
    }

    /// A stand-in for MS Mincho that names the Japanese code page, as its own stand-in does.
    fn mincho_face() -> Vec<u8> {
        with_japanese_code_page(&named_face("Noto Serif JP CF"))
    }

    /// A blank document with the faces `faces`, in an editor that keeps its hosted view for the
    /// test; with a Latin stand-in alone, as a browser opens before it fetches the faces of a
    /// font.
    fn editor_with_faces(
        cx: &mut TestAppContext,
        faces: Vec<Vec<u8>>,
    ) -> (WindowHandle<EditorShell>, Entity<HostedView<RecordingHost>>) {
        cx.update(gpui_component::init);
        let mut db = FontDb::new();
        let mut count = 0;
        for face in faces {
            count += db.add_font(face).expect("the face loads").len();
        }
        let families = font_families(&db);
        let blank = EditorSession::blank()
            .expect("blank session")
            .to_docx_bytes()
            .expect("blank docx");
        let (doc, viewport) = super::open_document(&blank, db, count).expect("blank opens");
        let slot: Rc<RefCell<Option<Entity<HostedView<RecordingHost>>>>> = Rc::default();
        let kept = slot.clone();
        let window = cx.add_window(move |window, cx| {
            let hosted = hosted_view(
                doc,
                viewport,
                RecordingHost::default(),
                families,
                window,
                cx,
            );
            *kept.borrow_mut() = Some(hosted.clone());
            EditorShell::new(hosted, window, cx)
        });
        cx.run_until_parked();
        let hosted = slot.borrow().clone().expect("hosted view created");
        (window, hosted)
    }

    /// Runs `commands` in the editor of `window`.
    fn run_commands(
        cx: &mut TestAppContext,
        window: WindowHandle<EditorShell>,
        commands: Vec<EditorCommand>,
    ) {
        window
            .update(cx, |shell, window, cx| {
                for command in commands {
                    shell.run(Command::Editor(command), window, cx);
                }
            })
            .expect("window open");
        cx.run_until_parked();
    }

    /// Gives `hosted` the stand-in of MS Mincho, as a browser does once it has fetched it.
    fn mincho_arrives(cx: &mut TestAppContext, hosted: &Entity<HostedView<RecordingHost>>) {
        hosted
            .update(cx, |hosted, cx| hosted.add_fonts(&[mincho_face()], cx))
            .expect("add_fonts succeeds");
        cx.run_until_parked();
    }

    /// The Latin and the East Asian font of the selection of `hosted`.
    fn selection_fonts(
        cx: &mut TestAppContext,
        hosted: &Entity<HostedView<RecordingHost>>,
    ) -> (Option<String>, Option<String>) {
        let format = cx.read(|cx| hosted.read(cx).view().read(cx).session().selection_format());
        (format.font_family, format.east_asian_font_family)
    }

    /// An East Asian font picked for text before its face arrives goes to the text's East Asian
    /// characters when the face arrives, in the step of the history of the pick, as Word gives
    /// it at once.
    #[gpui::test]
    fn an_east_asian_font_picked_before_its_face_arrives_goes_to_its_text_when_it_arrives(
        cx: &mut TestAppContext,
    ) {
        let (window, hosted) = editor_with_faces(cx, vec![named_face("Arimo CF")]);
        let mincho = Some("MS Mincho".to_owned());
        run_commands(
            cx,
            window,
            vec![
                EditorCommand::InsertText("abc日本".to_owned()),
                EditorCommand::SelectAll,
                EditorCommand::SetFontFamily("MS Mincho".to_owned()),
            ],
        );
        let before = selection_fonts(cx, &hosted);
        mincho_arrives(cx, &hosted);
        let arrived = selection_fonts(cx, &hosted);
        run_commands(
            cx,
            window,
            vec![EditorCommand::Undo, EditorCommand::SelectAll],
        );
        let undone = selection_fonts(cx, &hosted);
        assert_eq!(
            (before.0.clone(), arrived),
            (mincho.clone(), (mincho.clone(), mincho.clone()))
        );
        assert_ne!(before.1, mincho);
        assert!(
            undone.0 != mincho && undone.1 != mincho,
            "one undo takes the pick and its East Asian font back, got {undone:?}"
        );
    }

    /// An East Asian font picked at a caret before its face arrives goes to the East Asian
    /// characters of the text typed there when the face arrives.
    #[gpui::test]
    fn an_east_asian_font_picked_at_a_caret_goes_to_the_text_typed_before_its_face_arrives(
        cx: &mut TestAppContext,
    ) {
        let (window, hosted) = editor_with_faces(cx, vec![named_face("Arimo CF")]);
        run_commands(
            cx,
            window,
            vec![
                EditorCommand::SetFontFamily("MS Mincho".to_owned()),
                EditorCommand::InsertText("日本".to_owned()),
            ],
        );
        mincho_arrives(cx, &hosted);
        run_commands(
            cx,
            window,
            vec![
                EditorCommand::InsertText("語".to_owned()),
                EditorCommand::SelectAll,
            ],
        );
        let mincho = Some("MS Mincho".to_owned());
        assert_eq!(selection_fonts(cx, &hosted), (mincho.clone(), mincho));
    }

    /// The TrueType font `ttf` with the Japanese code page (bit 17) in `ulCodePageRange1` of
    /// its `OS/2` table.
    fn with_japanese_code_page(ttf: &[u8]) -> Vec<u8> {
        const CODE_PAGE_RANGE_1: usize = 78;
        let mut out = ttf.to_vec();
        let num_tables = usize::from(u16::from_be_bytes([out[4], out[5]]));
        let entry = (0..num_tables)
            .map(|i| 12 + 16 * i)
            .find(|&pos| &out[pos..pos + 4] == b"OS/2")
            .expect("base TTF has an OS/2 table");
        let table = usize::try_from(u32::from_be_bytes(
            out[entry + 8..entry + 12].try_into().unwrap(),
        ))
        .unwrap();
        let at = table + CODE_PAGE_RANGE_1;
        let pages = u32::from_be_bytes(out[at..at + 4].try_into().unwrap()) | 1 << 17;
        out[at..at + 4].copy_from_slice(&pages.to_be_bytes());
        out
    }

    /// Rewrites the `name` table of a TrueType font to advertise `family` as its Windows family
    /// name so tests can synthesize `* CF` stand-in TTFs (such as `Arimo CF`, `Tinos CF`, and
    /// `Gelasio CF`) without baking font binaries into the repository.
    fn synthetic_ttf(base_ttf: &[u8], family: &str) -> Vec<u8> {
        let records = [
            (1_u16, family.to_owned()),
            (2, "Regular".to_owned()),
            (4, format!("{family} Regular")),
            (5, "Version 1.0".to_owned()),
            (6, format!("{family}-Regular")),
        ];
        let mut storage = Vec::new();
        let mut table = Vec::new();
        table.extend_from_slice(&0_u16.to_be_bytes());
        table.extend_from_slice(&u16::try_from(records.len()).unwrap().to_be_bytes());
        table.extend_from_slice(&u16::try_from(6 + 12 * records.len()).unwrap().to_be_bytes());
        for (id, text) in &records {
            let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for field in [
                3_u16,
                1,
                0x0409,
                *id,
                u16::try_from(utf16.len()).unwrap(),
                u16::try_from(storage.len()).unwrap(),
            ] {
                table.extend_from_slice(&field.to_be_bytes());
            }
            storage.extend(utf16);
        }
        table.extend(storage);
        let mut out = base_ttf.to_vec();
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let num_tables = usize::from(u16::from_be_bytes([out[4], out[5]]));
        let entry = (0..num_tables)
            .map(|i| 12 + 16 * i)
            .find(|&pos| &out[pos..pos + 4] == b"name")
            .expect("base TTF has a name table");
        let off = u32::try_from(out.len()).unwrap();
        let len = u32::try_from(table.len()).unwrap();
        out[entry + 8..entry + 12].copy_from_slice(&off.to_be_bytes());
        out[entry + 12..entry + 16].copy_from_slice(&len.to_be_bytes());
        out.extend(table);
        out
    }

    #[gpui::test]
    fn word_font_picker_hides_cf_writes_word_names_and_loads_stand_ins_on_demand(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let base_ttf = crate::doc::bundled_ui_font_faces()[0];
        let arimo_cf = synthetic_ttf(base_ttf, "Arimo CF");
        let tinos_cf = synthetic_ttf(base_ttf, "Tinos CF");
        let gelasio_cf = synthetic_ttf(base_ttf, "Gelasio CF");

        // (a) & (b): Even with only Arimo CF preloaded, zero `* CF` names appear in the picker
        // and all standard Windows/Word Compatifont-backed families appear.
        let mut only_arimo = FontDb::new();
        only_arimo
            .add_font(arimo_cf.clone())
            .expect("Arimo CF loads");
        let picker_only_arimo = font_families(&only_arimo);
        assert!(
            picker_only_arimo
                .iter()
                .all(|f| !f_office_docx::is_compatifont_stand_in(f.as_ref())),
            "picker leaked * CF family: {picker_only_arimo:?}"
        );
        for word_font in [
            "Arial",
            "Times New Roman",
            "Calibri",
            "Aptos",
            "Georgia",
            "Cambria",
            "Courier New",
            "Verdana",
            "Tahoma",
            "Segoe UI",
        ] {
            assert!(
                picker_only_arimo.iter().any(|f| f.as_ref() == word_font),
                "picker missing {word_font}"
            );
        }

        // Open a blank document with Arimo CF + Tinos CF loaded (Gelasio CF not yet loaded).
        let mut initial_db = FontDb::new();
        let mut faces = 0;
        for buf in [arimo_cf, tinos_cf] {
            faces += initial_db.add_font(buf).expect("CF font loads").len();
        }
        let families = font_families(&initial_db);
        let blank = EditorSession::blank()
            .expect("blank session")
            .to_docx_bytes()
            .expect("blank docx");
        let (doc, viewport) = super::open_document(&blank, initial_db, faces).expect("blank opens");
        let host = RecordingHost::default();
        let fonts_needed = host.fonts_needed.clone();
        let slot: Rc<RefCell<Option<Entity<HostedView<RecordingHost>>>>> = Rc::default();
        let kept = slot.clone();
        let window = cx.add_window(move |window, cx| {
            let hosted = hosted_view(doc, viewport, host, families, window, cx);
            *kept.borrow_mut() = Some(hosted.clone());
            EditorShell::new(hosted, window, cx)
        });
        cx.run_until_parked();
        let hosted = slot.borrow().clone().expect("hosted view created");

        // (c): Picking Times New Roman writes "Times New Roman" (not "Tinos CF") into the DOCX
        // and displays "Times New Roman [Tinos CF]" in the toolbar font box.
        window
            .update(cx, |shell, window, cx| {
                shell.run(
                    Command::Editor(EditorCommand::InsertText("Hello".to_owned())),
                    window,
                    cx,
                );
                shell.run(Command::Editor(EditorCommand::SelectAll), window, cx);
                shell.run(
                    Command::Editor(EditorCommand::SetFontFamily("Times New Roman".to_owned())),
                    window,
                    cx,
                );
            })
            .expect("window open");
        cx.run_until_parked();

        let (state_tnr, saved_docx) = cx.read(|cx| {
            let h = hosted.read(cx);
            let state = h.chrome_state(cx);
            let bytes = h.view().read(cx).session().to_docx_bytes().expect("save");
            (state, bytes)
        });
        assert_eq!(
            state_tnr.format.font_family.as_deref(),
            Some("Times New Roman")
        );
        assert_eq!(state_tnr.drawing_font.as_deref(), Some("Tinos CF"));
        assert_eq!(
            crate::chrome::toolbar::font_label(
                state_tnr.format.font_family.as_deref(),
                state_tnr.drawing_font.as_deref(),
            )
            .as_ref(),
            "Times New Roman [Tinos CF]"
        );
        // The file names the document's font, never the face that draws it.
        let reopened = EditorSession::from_docx_bytes(&saved_docx).expect("reopen");
        assert_eq!(
            reopened.selection_format().font_family.as_deref(),
            Some("Times New Roman")
        );
        let main = String::from_utf8(reopened.source().main().to_bytes()).expect("UTF-8");
        assert!(!main.contains("Tinos CF"), "{main}");

        // (d): Picking Georgia before Gelasio CF is loaded notifies the host via fonts_needed;
        // dynamically adding Gelasio CF re-lays out and updates drawing_family("Georgia") -> Gelasio CF.
        window
            .update(cx, |shell, window, cx| {
                shell.run(
                    Command::Editor(EditorCommand::SetFontFamily("Georgia".to_owned())),
                    window,
                    cx,
                );
            })
            .expect("window open");
        cx.run_until_parked();
        assert!(
            fonts_needed.borrow().iter().any(|f| f == "Georgia"),
            "expected Georgia in fonts_needed, got {:?}",
            fonts_needed.borrow()
        );
        let before_add = cx.read(|cx| hosted.read(cx).chrome_state(cx));
        assert_eq!(before_add.drawing_font, None);
        // The font list shows each font in the face that draws it, and Georgia in none yet.
        let face_of =
            |state: &ChromeState, font: &str| state.fonts.faces.get(font).map(ToString::to_string);
        assert_eq!(
            face_of(&before_add, "Times New Roman").as_deref(),
            Some("Tinos CF")
        );
        assert_eq!(face_of(&before_add, "Arial").as_deref(), Some("Arimo CF"));
        assert_eq!(face_of(&before_add, "Georgia"), None);
        // The font list names the stand-in of each font on its right, Georgia's too before its
        // face loads.
        let stand_in_of = |state: &ChromeState, font: &str| {
            state.fonts.stand_ins.get(font).map(ToString::to_string)
        };
        for (font, stand_in) in [
            ("Times New Roman", "Tinos CF"),
            ("Arial", "Arimo CF"),
            ("Georgia", "Gelasio CF"),
        ] {
            assert_eq!(
                stand_in_of(&before_add, font).as_deref(),
                Some(stand_in),
                "{font}"
            );
        }

        let added = hosted
            .update(cx, |hosted, cx| hosted.add_fonts(&[gelasio_cf], cx))
            .expect("add_fonts succeeds");
        assert_eq!(added, 1);
        cx.run_until_parked();

        let after_add = cx.read(|cx| hosted.read(cx).chrome_state(cx));
        assert_eq!(after_add.format.font_family.as_deref(), Some("Georgia"));
        assert_eq!(
            face_of(&after_add, "Georgia").as_deref(),
            Some("Gelasio CF")
        );
        assert_eq!(after_add.drawing_font.as_deref(), Some("Gelasio CF"));
        assert_eq!(
            crate::chrome::toolbar::font_label(
                after_add.format.font_family.as_deref(),
                after_add.drawing_font.as_deref(),
            )
            .as_ref(),
            "Georgia [Gelasio CF]"
        );
        assert!(
            after_add
                .fonts
                .all
                .iter()
                .all(|f| !f_office_docx::is_compatifont_stand_in(f.as_ref())),
            "Gelasio CF must not leak into picker after add_fonts"
        );
    }

    #[gpui::test]
    fn insert_image_triggers_host_picker_lays_out_immediately_and_undoes(cx: &mut TestAppContext) {
        let host = RecordingHost::default();
        let picks = host.image_picks.clone();
        let sample = open_sample(cx, host);

        // OpenInsertImage routes cleanly to AppHost::pick_image.
        run(cx, &sample, EditorCommand::OpenInsertImage);
        assert_eq!(picks.get(), 1);

        // Real 4x4 PNG encoded with image crate so full layout + rasterization succeed end-to-end.
        let mut png_bytes = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([0x22, 0x66, 0xCC, 0xFF]))
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .expect("encode png");

        let count_images = |cx: &TestAppContext| -> usize {
            cx.read(|cx| {
                let view = sample.hosted.read(cx).view().read(cx);
                let page = view.doc().engine_page(0).expect("page 0");
                page.items()
                    .iter()
                    .filter(|item| matches!(item, f_office_paint::Item::Image(_)))
                    .count()
            })
        };
        assert_eq!(count_images(cx), 0);

        run(
            cx,
            &sample,
            EditorCommand::InsertImage {
                bytes: png_bytes,
                filename: Some("chart.png".to_owned()),
            },
        );
        assert_eq!(
            count_images(cx),
            1,
            "InsertImage must trigger structural relayout showing Item::Image immediately"
        );

        let saved = cx.read(|cx| {
            sample
                .hosted
                .read(cx)
                .view()
                .read(cx)
                .session()
                .to_docx_bytes()
                .expect("serialize")
        });
        let findings = f_office::package_check::check(
            &saved,
            f_office::Target::default(),
            &f_office::Limits::default(),
        )
        .expect("package check");
        assert!(findings.is_empty(), "PackageCheck findings: {findings:?}");

        // Undo removes the image from the live layout page immediately.
        run(cx, &sample, EditorCommand::Undo);
        assert_eq!(count_images(cx), 0);

        // Invalid bytes surface a refusal toast without mutating the document.
        run(
            cx,
            &sample,
            EditorCommand::InsertImage {
                bytes: b"not an image".to_vec(),
                filename: Some("bad.bin".to_owned()),
            },
        );
        let refusal = cx.read(|cx| sample.hosted.read(cx).chrome_state(cx).refusal);
        assert!(matches!(
            refusal,
            Some(crate::contract::EditRefusal::InvalidArgument(_))
        ));
    }
}
