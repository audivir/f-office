//! The editor's view: the document's pages in the viewport, whose pages, overlays and input live
//! in [`crate::viewport`], [`crate::overlays`] and [`crate::input`]. The editor chrome draws the
//! rows around it.
//!
//! Two parts hold the selection, and each change of one goes to the other at once: the edit
//! session's selection ([`EditorSession::selection`]) is where the commands edit, and the viewer
//! core's selection is what the pointer and the caret keys move and what the overlays show. The
//! session's places and the core's places map into each other through the session.
//!
//! The pages show the session's display document: its document, with the input method's
//! composition in place while one is active, which is never an edit of the document. While the
//! input method composes, the core's caret stands at the composition's cursor.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use f_office_docs::TextRange;
use f_office_docx::TextStory;
use f_office_docx::transaction::VersionId;
use f_office_fonts::FontDb;
use f_office_raster::RasterResponse;
use gpui::{
    App, Bounds, ContentMask, Context, CursorStyle, DismissEvent, DispatchPhase,
    ElementInputHandler, Entity, EventEmitter, FocusHandle, Focusable, HitboxBehavior,
    InteractiveElement, IntoElement, ModifiersChangedEvent, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, RenderImage, Styled, Subscription, Task,
    WeakEntity, Window, anchored, canvas, deferred, div, point, px,
};
use gpui_component::{
    kbd::Kbd,
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
};

use crate::chrome::browser_keys::KeyHost;
use crate::clipboard;
#[cfg(target_family = "wasm")]
use crate::clipboard::PasteKind;
use crate::collab::SessionHost;
use crate::contract::{
    Affinity, CommandOutcome, EditPosition, EditRange, EditRefusal, EditingAccess, EditorCommand,
    EditorSession, HostAction, Selection, SelectionFormat, ZoomLevel,
};
use crate::doc::{DocSession, TAIL_SLICE_BUDGET};
use crate::flat_text::{FlatText, FlatTextChange};
use crate::latency::{self, CommandEffect, HANDLER_SOURCE, InputLedger, LedgerReport, OPEN_SOURCE};
use crate::overlays::{MarkKind, OverlayColors, Overlays};
use crate::perf::{PerfStats, RasterStart};
use crate::presence::Presences;
use crate::raster_worker::RasterWorker;
#[cfg(target_family = "wasm")]
use crate::raster_worker::Reply;
use crate::table_drag::{TABLE_LINE_REACH, TableDrag, resize_shape};
use crate::theme::ChromeTheme;
use crate::viewport::paint::{PageColors, PagePaint, paint_pages, viewport_point, window_bounds};
use crate::viewport::{EDIT_PAUSE_MS, Viewport};
use crate::work::{self, Counter};

pub use crate::input::{INPUT_SHORTCUTS, InputShortcut, KeyAction, PageMenuItem, editing_key};

/// How long the caret shows and then hides while it blinks.
const CARET_BLINK: Duration = Duration::from_millis(530);

/// Snapshot of editor state for tests and web smoke-test diagnostics.
#[derive(Clone, Debug)]
pub struct EditorSnapshot {
    /// The session's body text ([`DocSession::flat_text`]).
    pub text: Arc<FlatText>,
    pub selection: Range<usize>,
    pub marked_range: Option<Range<usize>>,
    pub zoom: f32,
    pub scroll_y: f32,
    pub page_count: usize,
    /// Whether the layout of pages waits for the idle slices ([`DocSession::layout_waits`]).
    pub layout_waits: bool,
    pub font_face_count: usize,
    pub ime_events_seen: usize,
    pub last_layout_ms: f64,
    pub last_raster_ms: f64,
    pub last_ime_bounds: Option<[f32; 4]>,
    /// The timings of the last layout, the last writing of the file and the last drawings.
    pub perf: PerfStats,
}

/// The edit session of the spike's sample paragraphs with `fonts`, of `face_count` faces, and
/// the viewport of its pages.
///
/// # Errors
///
/// Returns an error when the sample document cannot be built or laid out.
pub fn sample_editor(fonts: FontDb, face_count: usize) -> anyhow::Result<(DocSession, Viewport)> {
    let mut doc = DocSession::new(fonts, face_count, DocSession::sample_paragraphs())?;
    let viewport = Viewport::open(&mut doc);
    Ok((doc, viewport))
}

/// The pointer's shape that the document view sets: the I-beam over the text of the pages, as
/// the viewer shows it, the pointing hand over a hyperlink that Ctrl+click (Cmd+click on a Mac)
/// follows, and the arrow elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerShape {
    /// The shape.
    pub style: CursorStyle,
    /// Whether the shape holds over the whole window, not only over the document view: while a
    /// press that selects lasts, and while the editor page menu is open.
    pub whole_window: bool,
}

impl PointerShape {
    /// The shape over the view alone.
    const fn over_view(style: CursorStyle) -> Self {
        Self {
            style,
            whole_window: false,
        }
    }
}

/// The editor's view of one document: its edit session, its viewport and the caret.
pub struct EditorView {
    pub(crate) doc: DocSession,
    pub(crate) viewport: Viewport,
    pub(crate) focus_handle: FocusHandle,
    /// The press of the pointer that the viewer core handles now, counted from 1, and its last
    /// point in the viewport, none between presses.
    pub(crate) press: Option<(u64, (f64, f64))>,
    /// The number of presses so far.
    pub(crate) presses: u64,
    /// The drag of a table line that a press took, while the press lasts.
    pub(crate) table_drag: Option<TableDrag>,
    pub(crate) caret_visible: bool,
    /// When the view began, on the clock of GPUI's executor, which the pointer's times count
    /// from.
    clock_start: web_time::Instant,
    /// The viewport's bounds in the window at the last paint.
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) last_ime_bounds: Cell<Option<[f32; 4]>>,
    pub(crate) ime_events_seen: usize,
    /// Why the session refused the last command, until a command succeeds or the chrome has
    /// shown it.
    refusal: Option<EditRefusal>,
    /// The watch of the window's activation, which ends a press when the window loses it.
    window_activation: Option<Subscription>,
    /// The watch of the editor page menu while it is open, none while it is closed.
    page_menu: Option<Subscription>,
    /// The editor page menu opened from the keyboard (`Shift+F10`), anchored near the caret.
    keyboard_page_menu: Option<(Point<Pixels>, Entity<PopupMenu>, Subscription)>,
    /// The pointer's shape that the last frame set.
    pointer_shape: PointerShape,
    /// Whether the task of the idle slices of the layout that waits runs.
    tail_slices_run: bool,
    /// The raster worker that draws the viewport's pages.
    raster: RasterWorker,
    /// The input ledger, which follows each input until a frame shows what it did.
    ledger: Rc<RefCell<InputLedger>>,
    /// How long the raster worker took to start, once it started.
    raster_start: Option<RasterStart>,
    /// The paste that the browser's next paste event makes, which a paste key just pressed
    /// sets.
    #[cfg(target_family = "wasm")]
    pub(crate) armed_paste: Option<PasteKind>,
    /// The listener of the browser's paste events.
    #[cfg(target_family = "wasm")]
    pub(crate) paste_listener: Option<crate::clipboard::web::PasteListener>,
    /// The listener of the browser's drops of picture files.
    #[cfg(target_family = "wasm")]
    pub(crate) drop_listener: Option<crate::clipboard::web::DropListener>,
    /// The other sessions in the document.
    pub(crate) presences: Presences,
    /// The body's text whose byte offsets the places of the other sessions are, which follows
    /// the text that the view shows at each edit.
    pub(crate) presence_text: Arc<FlatText>,
    /// Whether follow mode changed since the host last heard of it.
    pub(crate) following_changed: bool,
    /// When the reader last typed or edited, on the input ledger's clock.
    pub(crate) reader_typed_at: Option<f64>,
    /// The repaint at the next change of the presences' drawing, and its time.
    pub(crate) presence_wake: Option<Task<()>>,
    /// The time of that repaint, on the input ledger's clock.
    pub(crate) presence_wake_at: Option<f64>,
}

/// The view hands its host the host actions of the canvas, such as Ctrl+click on a link
/// ([`HostAction::OpenUrl`]).
impl EventEmitter<HostAction> for EditorView {}

impl EditorView {
    /// A view of the edit session `doc`, whose pages `viewport` shows: the viewport that
    /// [`Viewport::open`] made of `doc`. It starts the raster worker that draws the pages: in
    /// the browser a Web Worker, or where none starts GPUI's background executor, which on the
    /// desktop is a thread of its pool.
    pub fn new(doc: DocSession, viewport: Viewport, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        cx.spawn(async |this, cx| {
            loop {
                cx.background_executor().timer(CARET_BLINK).await;
                let blinked = this.update(cx, |view, cx| {
                    if view.press.is_none() {
                        view.caret_visible = !view.caret_visible;
                        cx.notify();
                    }
                });
                if blinked.is_err() {
                    break;
                }
            }
        })
        .detach();
        let clock_start = cx.background_executor().now();
        let raster = Self::start_raster_worker(cx);
        let ledger = Rc::new(RefCell::new(InputLedger::default()));
        #[cfg(feature = "bench")]
        latency::bench::keep_ledger(&ledger);
        let presence_text = Arc::clone(doc.flat_text());
        let mut view = Self {
            doc,
            viewport,
            focus_handle,
            press: None,
            presses: 0,
            table_drag: None,
            caret_visible: true,
            clock_start,
            canvas_bounds: Rc::new(Cell::new(Bounds::default())),
            last_ime_bounds: Cell::new(None),
            ime_events_seen: 0,
            refusal: None,
            window_activation: None,
            page_menu: None,
            keyboard_page_menu: None,
            pointer_shape: PointerShape::over_view(CursorStyle::Arrow),
            tail_slices_run: false,
            raster,
            ledger,
            raster_start: None,
            #[cfg(target_family = "wasm")]
            armed_paste: None,
            #[cfg(target_family = "wasm")]
            paste_listener: None,
            #[cfg(target_family = "wasm")]
            drop_listener: None,
            presences: Presences::new(),
            presence_text,
            following_changed: false,
            reader_typed_at: None,
            presence_wake: None,
            presence_wake_at: None,
        };
        view.viewport.restart_raster(view.raster.place());
        view.selection_to_core();
        view
    }

    /// The raster worker of a new view: a Web Worker, whose replies a task of the view takes, or
    /// GPUI's background executor where the browser starts none.
    #[cfg(target_family = "wasm")]
    fn start_raster_worker(cx: &mut Context<Self>) -> RasterWorker {
        let (replies, mut answers) = futures::channel::mpsc::unbounded();
        match crate::raster_worker::web::WebRasterWorker::start(replies) {
            Ok(worker) => {
                cx.spawn(async move |this, cx| {
                    while let Some(reply) = futures::StreamExt::next(&mut answers).await {
                        let taken = this.update(cx, |view, cx| view.take_raster_reply(reply, cx));
                        if taken.is_err() {
                            break;
                        }
                    }
                })
                .detach();
                RasterWorker::Web(worker)
            }
            Err(error) => {
                crate::host::log_error(&format!(
                    "the raster Web Worker did not start, the UI thread draws the pages: {error:?}"
                ));
                RasterWorker::executor()
            }
        }
    }

    /// The raster worker of a new view: GPUI's background executor, a thread of its pool.
    #[cfg(not(target_family = "wasm"))]
    fn start_raster_worker(_cx: &mut Context<Self>) -> RasterWorker {
        RasterWorker::executor()
    }

    /// Takes what the Web Worker tells: an answer for the viewport, its start, or its stop, after
    /// which GPUI's background executor draws the pages.
    #[cfg(target_family = "wasm")]
    fn take_raster_reply(&mut self, reply: Reply, cx: &mut Context<Self>) {
        match reply {
            Reply::Answer { response, take_ms } => self.take_raster_answer(response, take_ms, cx),
            Reply::Started(start) => self.raster_start = Some(start),
            Reply::Stopped(why) => self.raster_stopped(&why),
        }
        cx.notify();
    }

    /// Gives the viewport the raster worker's answer `response`, which took `take_ms`
    /// milliseconds to take in, and paints again. A build with the benchmark hooks puts their
    /// raster faults in first: the answer comes late, or never.
    fn take_raster_answer(
        &mut self,
        response: RasterResponse,
        take_ms: f64,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "bench")]
        {
            let faults = latency::bench::raster_faults();
            if faults.suppress {
                return;
            }
            if faults.delay_ms > 0.0 {
                let delay = Duration::from_secs_f64(faults.delay_ms / 1000.0);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    this.update(cx, |view, cx| {
                        view.give_raster_answer(response, take_ms, cx)
                    })
                    .ok();
                })
                .detach();
                return;
            }
        }
        self.give_raster_answer(response, take_ms, cx);
    }

    /// Gives the viewport the raster worker's answer `response`, stamps what it drew in the
    /// input ledger, and paints again.
    fn give_raster_answer(
        &mut self,
        response: RasterResponse,
        take_ms: f64,
        cx: &mut Context<Self>,
    ) {
        self.viewport.take_raster_response(response, take_ms);
        self.note_raster_events();
        cx.notify();
    }

    /// Opens the input of the handler that runs now in the input ledger: the input of the
    /// browser's trusted event whose handlers run, which a second handler of the same event
    /// finds open, or else a new input at the handler's time.
    pub(crate) fn begin_input(&self) {
        let now = latency::now_ms();
        let (source, input_at) = latency::event_stamp().unwrap_or((HANDLER_SOURCE, now));
        self.ledger.borrow_mut().begin(source, input_at, now);
    }

    /// Ends the open input in the input ledger at the presentation opportunity of the next frame
    /// when its handler changed nothing that the canvas shows ([`InputLedger::unchanged`]), such
    /// as a move of the pointer during a press that keeps the selection: no frame draws for it,
    /// and the next frame, which the window makes without drawing, shows it.
    pub(crate) fn input_unchanged(&self, window: &mut Window) {
        if self.ledger.borrow_mut().unchanged(latency::now_ms()) {
            let ledger = self.ledger.clone();
            window.on_next_frame(move |_, _| ledger.borrow_mut().presented(latency::now_ms()));
        }
    }

    /// Opens the input of a document that the host opened in place of the document in the input
    /// ledger, after the new document's epoch began: the host had the document's bytes at
    /// `opened_at`, on the ledger's clock.
    pub(crate) fn begin_open(&self, opened_at: f64) {
        self.ledger
            .borrow_mut()
            .begin(OPEN_SOURCE, opened_at, latency::now_ms());
    }

    /// Gives the input ledger the source's version after an edit of the open input, when the
    /// source's version was `before` and the edit changed it, and the layout that the viewport
    /// took at `laid_at` after it, when one ran. The other people's carets keep their text
    /// through the edit, so that the reader's typing before one does not move it off its
    /// character.
    pub(crate) fn note_edit(&mut self, before: VersionId, laid_at: Option<f64>) {
        self.follow_presences(None);
        let version = self.doc.source().version();
        if version != before {
            self.ledger.borrow_mut().changed(version);
            self.reader_typed_at = Some(latency::now_ms());
            if self.presences.follow(None) {
                self.following_changed = true;
            }
        }
        self.note_layout(laid_at);
    }

    /// Gives the input ledger the layout that the viewport took at `laid_at` for the open input,
    /// when one ran, and what the raster lanes did since the last call.
    pub(crate) fn note_layout(&mut self, laid_at: Option<f64>) {
        if let Some(at) = laid_at {
            let version = self.doc.source().version();
            self.ledger
                .borrow_mut()
                .published(at, &self.viewport.publication(), version);
        }
        self.note_raster_events();
    }

    /// Gives the input ledger the command named `name` of the open input, for an edit that is
    /// no editor command, such as the platform's replacement of a range of the text.
    pub(crate) fn note_named_command(&self, name: &str) {
        self.ledger
            .borrow_mut()
            .named_command(latency::now_ms(), name, CommandEffect::Plain);
    }

    /// Gives the input ledger what the raster lanes did since the last call, stamped now.
    fn note_raster_events(&mut self) {
        let events = self.viewport.take_raster_events();
        if !events.is_empty() {
            self.ledger.borrow_mut().raster(latency::now_ms(), &events);
        }
    }

    /// Starts the next document epoch, for a document that the host put in place of the
    /// document: each input that waits for a frame is cancelled, and the drawings of the
    /// earlier document complete no input.
    pub(crate) fn start_document_epoch(&mut self) {
        let epoch = self.viewport.new_document_epoch();
        self.ledger.borrow_mut().new_document(epoch);
    }

    /// Puts GPUI's background executor in place of the raster worker that stopped for `why`;
    /// the drawings that the worker owed wait for the executor.
    fn raster_stopped(&mut self, why: &str) {
        crate::host::log_error(&format!("{why}; the UI thread draws the pages"));
        self.raster = RasterWorker::executor();
        self.viewport.restart_raster(self.raster.place());
    }

    /// The selection's anchor and focus, UTF-8 byte offsets of the session's body text
    /// ([`DocSession::flat_text`]).
    #[must_use]
    pub fn flat_selection(&self) -> (usize, usize) {
        let selection = self.doc.session().selection();
        (
            self.flat_offset(selection.anchor),
            self.flat_offset(selection.focus),
        )
    }

    /// The selection as an ordered UTF-8 byte range of the session's body text.
    #[must_use]
    pub fn selection_range(&self) -> Range<usize> {
        let (anchor, focus) = self.flat_selection();
        anchor.min(focus)..anchor.max(focus)
    }

    /// Selects from `anchor` to `head`, UTF-8 byte offsets of the session's body text; the same
    /// offset places the caret.
    pub fn set_selection(&mut self, anchor: usize, head: usize, cx: &mut Context<Self>) {
        self.set_flat_selection(anchor, head);
        self.caret_visible = true;
        cx.notify();
    }

    /// Selects from `anchor` to `head` of the session's body text in the session and in the
    /// viewer core.
    pub(crate) fn set_flat_selection(&mut self, anchor: usize, head: usize) {
        if let (Some(anchor), Some(focus)) = (
            self.doc.flat_offset_to_edit_position(anchor),
            self.doc.flat_offset_to_edit_position(head),
        ) {
            self.set_session_selection(Selection::new(anchor, focus));
            self.selection_to_core();
        }
    }

    /// The viewer core's selection as a selection of the session, or `None` when the core has
    /// no selection or the source does not hold one of its ends, such as a place in a note or
    /// in text that F-Office made itself.
    pub(crate) fn core_selection_range(&self) -> Option<Selection> {
        let (anchor, focus) = self.viewport.selection()?;
        Some(Selection::new(
            self.doc.edit_position_of(anchor)?,
            self.doc.edit_position_of(focus)?,
        ))
    }

    /// Gives the session the viewer core's selection, after the pointer or a caret key moved
    /// it. When the source does not hold it, such as a place in a note, the core takes
    /// the session's selection back, so that the caret that the core draws always stands where
    /// the next edit goes.
    pub(crate) fn selection_from_core(&mut self) {
        match self.core_selection_range() {
            Some(range) => self.set_session_selection(range),
            None => self.selection_to_core(),
        }
    }

    /// Gives the viewer core the session's selection, after a command or a relayout, or while
    /// the input method composes the caret at the composition's cursor; the core shows no
    /// selection that it cannot place.
    pub(crate) fn selection_to_core(&mut self) {
        let session = self.doc.session();
        let places = match session.ime_composition() {
            Some(composition) => {
                let start = composition.range.start;
                let cursor = composition
                    .cursor_utf8
                    .unwrap_or(composition.text.len())
                    .min(composition.text.len());
                let at = EditPosition::new(start.paragraph, start.offset + cursor, Affinity::After);
                self.doc.text_place_of(at).map(|place| (place, place))
            }
            None => {
                let selection = session.selection();
                self.doc
                    .text_place_of(selection.anchor)
                    .zip(self.doc.text_place_of(selection.focus))
            }
        };
        self.viewport.set_selection(places);
    }

    /// The edit session's search matches in the paragraphs of the pages near the viewport, as
    /// text ranges of the pages' text, the current one marked apart, as Google Docs marks every
    /// match and the current one darker. The overlays mark the matches on those pages alone, so
    /// that the view maps no match of another page, and the work of a frame does not grow with
    /// the matches of the whole document. A match that the pages' text does not hold has no mark.
    fn found_ranges(&self) -> Vec<(TextRange, MarkKind)> {
        let near: Vec<usize> = self
            .viewport
            .frame()
            .map(|frame| frame.pages.iter().map(|shown| shown.index).collect())
            .unwrap_or_default();
        let Some(shown) = self.doc.story_paragraphs_on(TextStory::Body, &near).1 else {
            return Vec::new();
        };
        // A match lies in one paragraph of the source.
        let in_shown = |found: &EditRange| {
            self.doc
                .body_paragraph_of(found.start.paragraph)
                .is_some_and(|paragraph| shown.contains(&paragraph))
        };
        let session = self.doc.session();
        let (indices, ranges): (Vec<usize>, Vec<EditRange>) = session
            .find_matches()
            .iter()
            .enumerate()
            .filter(|(_, found)| in_shown(found))
            .map(|(index, found)| (index, *found))
            .unzip();
        let current = session.current_match_index();
        indices
            .into_iter()
            .zip(self.doc.text_ranges_of(&ranges))
            .filter_map(|(index, range)| {
                let kind = if Some(index) == current {
                    MarkKind::CurrentFound
                } else {
                    MarkKind::Found
                };
                Some((range?, kind))
            })
            .collect()
    }

    /// Sets the session's selection, which a session refuses only for a place outside the
    /// source's body; the core then keeps its own.
    fn set_session_selection(&mut self, selection: Selection) {
        if let Err(refusal) = self.doc.dispatch(EditorCommand::SetSelection(selection)) {
            self.refusal = Some(refusal);
        }
    }

    /// The UTF-8 byte offset of the session's body text at `position`.
    pub(crate) fn flat_offset(&self, position: EditPosition) -> usize {
        self.doc.edit_position_to_flat_offset(position)
    }

    /// The time now in milliseconds since the view began, on the clock of GPUI's executor, as
    /// the viewer core counts the pointer's quick clicks.
    pub(crate) fn now_ms(&self, cx: &App) -> f64 {
        cx.background_executor()
            .now()
            .duration_since(self.clock_start)
            .as_secs_f64()
            * 1000.0
    }

    /// Underlying pure-Rust [`EditorSession`] backing this view.
    pub fn session(&self) -> &EditorSession<SessionHost> {
        self.doc.session()
    }

    /// Takes the update `update` of another copy of the live room into the document
    /// ([`DocSession::apply_room_update`]), and shows the pages that it changed: the reader's
    /// selection, the other people's carets and the line at the top of the view stay at their
    /// text. Gives whether the document changed.
    ///
    /// # Errors
    ///
    /// As [`DocSession::apply_room_update`]; the view then stays as it was.
    pub fn apply_room_update(
        &mut self,
        update: &[u8],
        cx: &mut Context<Self>,
    ) -> anyhow::Result<bool> {
        let earlier = Arc::clone(self.doc.flat_text());
        let scroll_anchor = self.scroll_anchor();
        if !self.doc.apply_room_update(update)? {
            return Ok(false);
        }
        let laid_at = self.take_layouts(cx);
        self.note_layout(laid_at);
        self.selection_to_core();
        let change = FlatTextChange::between(&earlier, self.doc.flat_text());
        self.keep_places_through(&earlier, change, scroll_anchor);
        cx.notify();
        Ok(true)
    }

    /// The session's operations in the live room since the last take, as one update for the
    /// room ([`DocSession::take_room_update`]).
    ///
    /// # Errors
    ///
    /// As [`DocSession::take_room_update`].
    pub fn take_room_update(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        self.doc.take_room_update()
    }

    /// The edit session with the layout of its display document, which the pages show.
    #[must_use]
    pub const fn doc(&self) -> &DocSession {
        &self.doc
    }

    /// Sets what the person may do in the document, as their role in the document's room gives
    /// it: a viewer views and a commenter suggests, and the mode moves into that limit.
    pub fn set_editing_access(&mut self, access: EditingAccess, cx: &mut Context<Self>) {
        if self.session().editing_access() != access {
            self.doc.set_editing_access(access);
            cx.notify();
        }
    }

    /// Sets the name that the person's comments and suggestions carry, none for no name.
    pub fn set_revision_author(&mut self, author: Option<String>, cx: &mut Context<Self>) {
        if self.session().source().revision_author() != author.as_deref() {
            self.doc.set_revision_author(author);
            cx.notify();
        }
    }

    /// Resolved [`SelectionFormat`] at the current caret or selection.
    pub fn selection_format(&self) -> SelectionFormat {
        self.doc.selection_format()
    }

    /// Dispatches a typed [`EditorCommand`] through [`EditorSession`] at the session's
    /// selection. A command that changed the display document (the document or the input
    /// method's composition) lays the pages out again; the core then shows the session's new
    /// selection, scrolled into view when the session says so ([`EditorSession::focus_scroll`]). The formats of a copy or a cut go to the platform's
    /// clipboard through the clipboard router.
    ///
    /// # Errors
    ///
    /// Returns the session's refusal, which changes nothing.
    pub fn dispatch(
        &mut self,
        cmd: EditorCommand,
        cx: &mut Context<Self>,
    ) -> Result<CommandOutcome, EditRefusal> {
        self.begin_input();
        self.run_command(cmd, cx)
    }

    /// Runs `cmd` as [`EditorView::dispatch`] does, as a command of the input that the handler
    /// that runs now opened in the input ledger.
    ///
    /// # Errors
    ///
    /// Returns the session's refusal, which changes nothing.
    pub(crate) fn run_command(
        &mut self,
        cmd: EditorCommand,
        cx: &mut Context<Self>,
    ) -> Result<CommandOutcome, EditRefusal> {
        self.ledger.borrow_mut().command(latency::now_ms(), &cmd);
        if let Some(outcome) = self.dispatch_to_pages(&cmd, cx) {
            return Ok(outcome);
        }
        let before = self.doc.source().version();
        let selection = self.doc.session().selection();
        let zoom = self.doc.session().view_state().zoom;
        let cmd = match cmd {
            EditorCommand::SetColumns(cols) if (1..=3).contains(&cols) => {
                let mut setup = self.doc.source().page_setup(selection.focus);
                setup.columns = cols;
                setup.column_space_twips = 720;
                EditorCommand::SetPageSetup(setup)
            }
            other => other,
        };
        let outcome = self.doc.dispatch(cmd).inspect_err(|refusal| {
            self.refusal = Some(refusal.clone());
        })?;
        self.refusal = None;
        if let CommandOutcome::Clipboard { payload, .. } = &outcome {
            clipboard::write(payload, cx);
        }
        let laid_at = self.take_layouts(cx);
        self.note_edit(before, laid_at);
        if laid_at.is_some() || self.doc.session().selection() != selection {
            self.selection_to_core();
            if self.doc.session().focus_scroll() {
                self.viewport.show_focus_in(&self.doc);
            } else {
                self.viewport.ensure_near_text(&self.doc);
                self.viewport.update();
            }
        }
        let level = self.doc.session().view_state().zoom;
        if level != zoom {
            self.viewport.set_zoom(viewer_zoom(level), None);
            self.viewport.ensure_near_text(&self.doc);
        }
        self.caret_visible = true;
        cx.notify();
        Ok(outcome)
    }

    /// Carries out a command that only the view of the pages can: a zoom step, which follows the
    /// zoom that the pages have and leaves its level in the session, and a scroll to a page;
    /// `None` for every other command.
    fn dispatch_to_pages(
        &mut self,
        cmd: &EditorCommand,
        cx: &mut Context<Self>,
    ) -> Option<CommandOutcome> {
        match *cmd {
            EditorCommand::ZoomIn => {
                self.viewport.zoom_in(None);
                self.viewport.ensure_near_text(&self.doc);
                self.record_gesture_zoom();
            }
            EditorCommand::ZoomOut => {
                self.viewport.zoom_out(None);
                self.viewport.ensure_near_text(&self.doc);
                self.record_gesture_zoom();
            }
            EditorCommand::GoToPage(page) => {
                // A page past the pages whose layout is done, as during a progressive open, has
                // its layout first, as Word lays out the pages through a page before it goes
                // there.
                if self
                    .doc
                    .pending_tail_page()
                    .is_some_and(|first| first <= page)
                    && self.doc.reflow_through_page(page)
                {
                    self.take_tail_layouts(cx);
                }
                self.viewport.go_to_page(page);
                self.viewport.ensure_near_text(&self.doc);
            }
            _ => return None,
        }
        cx.notify();
        Some(CommandOutcome::ViewUpdated)
    }

    /// The viewport.
    #[must_use]
    pub const fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    /// The zoom factor now, 1 for 100%.
    #[must_use]
    pub fn zoom(&self) -> f32 {
        self.viewport.zoom() as f32
    }

    /// Sets the zoom to `level` around the viewport's middle, as the chrome's zoom list does: the
    /// session keeps the level, which the chrome shows.
    pub fn set_zoom(&mut self, level: ZoomLevel, cx: &mut Context<Self>) {
        // The session takes every zoom level.
        self.dispatch(EditorCommand::SetZoom(level), cx).ok();
    }

    /// Gives the session the viewport's zoom after a zoom gesture of the wheel or a pinch, as a
    /// whole percentage, so that the chrome shows the zoom that the pages have.
    pub(crate) fn record_gesture_zoom(&mut self) {
        // The core keeps its zoom between 25% and 400%, inside the range of a zoom level.
        let percent = (self.viewport.zoom() * 100.0).round() as u16;
        let level = ZoomLevel::clamped_percent(percent);
        // The session takes every zoom level.
        self.doc.dispatch(EditorCommand::SetZoom(level)).ok();
    }

    /// Why the session refused the last command, until a command succeeds or the chrome clears
    /// it once its refusal toast has shown it.
    #[must_use]
    pub const fn refusal(&self) -> Option<&EditRefusal> {
        self.refusal.as_ref()
    }

    /// Shows `refusal` as the view's refusal, for a request that failed before it reached the
    /// session, such as a picture file that does not read.
    pub(crate) fn refuse(&mut self, refusal: EditRefusal, cx: &mut Context<Self>) {
        self.refusal = Some(refusal);
        cx.notify();
    }

    /// Forgets the last refusal, once the chrome has shown it.
    pub fn clear_refusal(&mut self, cx: &mut Context<Self>) {
        self.refusal = None;
        cx.notify();
    }

    /// Why the pages could not be laid out after the last edit, or a page could not be drawn,
    /// until a later layout or drawing succeeds.
    #[must_use]
    pub fn page_error(&self) -> Option<&str> {
        self.doc.layout_error().or(self.viewport.draw_error())
    }

    /// The top of the viewport in the scroll area, in logical pixels.
    #[must_use]
    pub fn scroll_y(&self) -> f32 {
        self.viewport.scroll().1 as f32
    }

    /// Scrolls down by `delta_px` logical pixels, up when it is negative.
    pub fn scroll_by(&mut self, delta_px: f32, cx: &mut Context<Self>) {
        self.viewport.scroll_by(0.0, f64::from(delta_px));
        self.viewport.ensure_near_text(&self.doc);
        cx.notify();
    }

    /// Snapshot of current view + document metrics.
    #[must_use]
    pub fn snapshot(&self) -> EditorSnapshot {
        EditorSnapshot {
            text: Arc::clone(self.doc.flat_text()),
            selection: self.selection_range(),
            marked_range: self.platform_text().marked(),
            zoom: self.zoom(),
            scroll_y: self.scroll_y(),
            page_count: self.viewport.page_count(),
            layout_waits: self.doc.layout_waits(),
            font_face_count: self.doc.font_face_count,
            ime_events_seen: self.ime_events_seen,
            last_layout_ms: self.doc.last_layout_ms,
            last_raster_ms: self.viewport.last_draw_ms(),
            last_ime_bounds: self.last_ime_bounds.get(),
            perf: self.perf_stats(),
        }
    }

    /// The timings of the last layout of the document, of the last writing of its file and of
    /// the last drawings of its pages, with how each page was drawn.
    #[must_use]
    pub fn perf_stats(&self) -> PerfStats {
        PerfStats {
            last_edit: self.doc.edit_timing(),
            last_serialize_ms: self.doc.last_serialize_ms(),
            draws: self.viewport.draw_timings().clone(),
            raster_place: Some(self.viewport.raster_place()),
            raster_start: self.raster_start,
            latency: self.ledger.borrow_mut().summary(latency::now_ms()),
        }
    }

    /// The input ledger's counts and the records of its last inputs, now.
    #[must_use]
    pub fn latency_report(&self) -> LedgerReport {
        self.ledger.borrow_mut().report(latency::now_ms())
    }

    /// The viewport's bounds in the window at the last paint.
    #[must_use]
    pub fn canvas_bounds(&self) -> Bounds<Pixels> {
        self.canvas_bounds.get()
    }

    /// The pointer's shape that the last frame set.
    #[must_use]
    pub const fn pointer_shape(&self) -> PointerShape {
        self.pointer_shape
    }

    /// The pointer's shape for the pointer's point and the modifier keys now. While the editor
    /// page menu is open it is the arrow, while a press that selects lasts the I-beam, and while
    /// a table line drag lasts the line's resize shape, each over the whole window. Otherwise,
    /// over the view, the resize shape over a table line, which a press takes; the pointing hand
    /// over a hyperlink to an address outside the document while Ctrl (Cmd on a Mac) is held
    /// without Shift, which a click then follows; the I-beam elsewhere over the text of a line;
    /// and the arrow over the desk, a page's margins and the blank space of a page.
    fn pointer_shape_now(&self, window: &Window, cx: &App) -> PointerShape {
        let held = if self.page_menu_open() {
            Some(CursorStyle::Arrow)
        } else if self.viewport.selecting() {
            Some(CursorStyle::IBeam)
        } else {
            self.table_drag.map(|drag| resize_shape(drag.kind()))
        };
        if let Some(style) = held {
            return PointerShape {
                style,
                whole_window: true,
            };
        }
        let bounds = self.canvas_bounds();
        let position = window.mouse_position();
        let at = viewport_point(bounds.origin, position);
        let modifiers = window.modifiers();
        let line = bounds
            .contains(&position)
            .then(|| self.viewport.table_line_at(at, TABLE_LINE_REACH))
            .flatten();
        let style = if let Some(line) = line {
            resize_shape(line.kind)
        } else if !bounds.contains(&position) || !self.viewport.over_text(at) {
            CursorStyle::Arrow
        } else if modifiers.secondary(cx)
            && !modifiers.shift
            && self.viewport.external_link_at(at).is_some()
        {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        };
        PointerShape::over_view(style)
    }

    /// Paints again when an event of the pointer or of the modifier keys changed the pointer's
    /// shape.
    fn refresh_pointer_shape(&self, window: &Window, cx: &mut Context<Self>) {
        if self.pointer_shape_now(window, cx) != self.pointer_shape {
            cx.notify();
        }
    }

    /// Whether the editor page context menu is currently open (via right-click or `Shift+F10`).
    #[must_use]
    pub fn page_menu_open(&self) -> bool {
        self.page_menu.is_some() || self.keyboard_page_menu.is_some()
    }

    /// Opens the editor page context menu at the caret's window bounds (`Shift+F10`).
    pub(crate) fn open_keyboard_page_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.canvas_bounds();
        let at = self.viewport.focus_box().map_or_else(
            || bounds.center(),
            |rect| {
                let win = window_bounds(bounds.origin, rect);
                point(win.origin.x, win.bottom())
            },
        );
        let groups = self.page_menu();
        let weak = cx.entity().downgrade();
        let menu = PopupMenu::build(window, cx, move |menu, _, cx| {
            populate_page_menu_groups(menu, weak.clone(), groups.clone(), cx)
        });
        let dismiss = cx.subscribe_in(
            &menu,
            window,
            |view: &mut Self, _, _: &DismissEvent, window, cx| {
                view.keyboard_page_menu = None;
                window.focus(&view.focus_handle, cx);
                cx.notify();
            },
        );
        menu.read(cx).focus_handle(cx).focus(window, cx);
        self.keyboard_page_menu = Some((at, menu, dismiss));
        cx.notify();
    }

    /// Watches the editor page menu `menu`, which just opened, until it closes.
    fn watch_page_menu(&mut self, menu: &Entity<PopupMenu>, cx: &mut Context<Self>) {
        self.keyboard_page_menu = None;
        self.page_menu = Some(cx.subscribe(menu, |view, _, _: &DismissEvent, cx| {
            view.page_menu = None;
            cx.notify();
        }));
        cx.notify();
    }

    /// The window's box of page `page`, when the last frame placed it near the viewport.
    #[must_use]
    pub fn page_window_bounds(&self, page: usize) -> Option<Bounds<Pixels>> {
        let place = self.viewport.page_box(page)?;
        Some(window_bounds(self.canvas_bounds().origin, place))
    }

    /// The window's box of the table guide while a table line drag lasts: a line one pixel wide
    /// across the document view, down it for the line on a cell's side and across it for the
    /// line below a row, where the release puts the dragged line.
    #[must_use]
    pub fn table_guide_bounds(&self) -> Option<Bounds<Pixels>> {
        let guide = self.table_guide()?;
        Some(window_bounds(self.canvas_bounds().origin, guide))
    }

    /// The window's box, on the caret's line, of the hyperlink that holds the caret (the link of
    /// the character after it or before it), where the link chip anchors; none when no link
    /// holds the caret or its page is not near the viewport.
    #[must_use]
    pub fn active_link_bounds(&self) -> Option<Bounds<Pixels>> {
        let place = self.viewport.focus_link_box()?;
        Some(window_bounds(self.canvas_bounds().origin, place))
    }

    /// Draws the small bands that the last layout changed at once, in the frame of the layout,
    /// unless the raster faults of a build with the benchmark hooks say that no drawing may skip
    /// the raster worker.
    fn draw_changed_bands(&mut self) {
        #[cfg(feature = "bench")]
        self.viewport
            .set_in_frame_drawing(!latency::bench::raster_faults().no_in_frame_drawing);
        self.viewport.draw_changed_bands(&self.doc);
    }

    /// Shows the pages that the session's layouts changed since the viewport last took them,
    /// and gives the core the session's selection in them. The page previews that the raster
    /// lane put off wait for the pause after the next edit, or for the core to drop the drawing.
    /// Returns when the viewport took the layout, on the input ledger's clock, none when no
    /// layout ran.
    pub(crate) fn relayout_pages(&mut self) -> Option<f64> {
        let laid_at = self.viewport.sync(&mut self.doc).then(|| {
            let at = latency::now_ms();
            self.draw_changed_bands();
            at
        });
        self.selection_to_core();
        laid_at
    }

    /// Shows the pages that the session's layouts changed since the viewport last took them, as
    /// after an edit, and returns whether a layout ran. The small changed bands are drawn at
    /// once, so that the frame of the edit shows its text with the caret; the other pages wait
    /// for the raster worker, and the page previews wait for the edits' pause. Returns when the
    /// viewport took the layout, on the input ledger's clock, none when no layout ran.
    pub(crate) fn take_layouts(&mut self, cx: &mut Context<Self>) -> Option<f64> {
        if !self.viewport.sync(&mut self.doc) {
            return None;
        }
        let laid_at = latency::now_ms();
        self.draw_changed_bands();
        let layout_revision = self.viewport.layout_revision();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(EDIT_PAUSE_MS))
                .await;
            this.update(cx, |view, cx| {
                if view.viewport.end_edits_after(layout_revision) {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        Some(laid_at)
    }

    /// Keeps the layout's horizon at the last page that the viewport shows, lays out at once the
    /// paragraphs that wait on the pages through the page after it, as after a scroll, and then
    /// takes the core's frame again, and makes an idle slice due for the rest.
    fn follow_viewport(&mut self, cx: &mut Context<Self>) {
        let Some(last_visible) = self.viewport.last_visible_page() else {
            return;
        };
        self.doc.set_viewport_horizon(Some(last_visible));
        let needed = last_visible + 1;
        if self
            .doc
            .pending_tail_page()
            .is_some_and(|page| page <= needed)
            && self.doc.reflow_through_page(needed)
        {
            self.take_tail_layouts(cx);
            self.viewport.update();
        }
        self.schedule_tail_slice(cx);
    }

    /// Starts the idle slices of the layout of the paragraphs that wait, or of the pages whose
    /// headers and footers wait for their page number and page count, when some wait and no
    /// task of slices runs. The task runs when the platform is idle, such as in a browser's idle
    /// callbacks after its frames and inputs: each slice lays out pages for at most the idle
    /// time that is left and [`TAIL_SLICE_BUDGET`], and gives the event loop its turn before the
    /// next slice, so that an input or a frame waits for one slice at most, until no layout
    /// waits or a slice lays out nothing. A slice asks for a frame only when it changed a page
    /// near the viewport or ended the layout: a frame after each slice would take the idle time
    /// that the slices run in, and the page count and the scroll bar follow at the next frame.
    /// An edit before it needs nothing, as the layout of an edit lays out the paragraphs that it
    /// needs first.
    fn schedule_tail_slice(&mut self, cx: &mut Context<Self>) {
        if self.tail_slices_run || !self.doc.layout_waits() {
            return;
        }
        self.tail_slices_run = true;
        let this = cx.weak_entity();
        let mut async_cx = cx.to_async();
        cx.foreground_executor()
            .spawn_when_idle(None, async move {
                loop {
                    let budget = async_cx
                        .foreground_executor()
                        .idle_time_remaining()
                        .map_or(TAIL_SLICE_BUDGET, |idle| idle.min(TAIL_SLICE_BUDGET));
                    let more = this
                        .update(&mut async_cx, |view, cx| {
                            let laid = view.doc.step_tail_reflow(budget);
                            let waits = view.doc.layout_waits();
                            if laid > 0 {
                                view.take_tail_layouts(cx);
                                if !waits || view.viewport.changed_a_page_near() {
                                    cx.notify();
                                }
                            }
                            view.tail_slices_run = laid > 0 && waits;
                            view.tail_slices_run
                        })
                        .unwrap_or(false);
                    if !more {
                        break;
                    }
                    YieldNow::default().await;
                }
            })
            .detach();
    }

    /// Shows the pages that the layout of paragraphs that waited changed, as after an edit, and
    /// gives the core the session's selection in them.
    fn take_tail_layouts(&mut self, cx: &mut Context<Self>) {
        if self.take_layouts(cx).is_some() {
            self.selection_to_core();
        }
    }

    /// Ends the press of the pointer when the window loses its activation, as when the user
    /// switches to another window during a press: the core keeps the selection, and a table
    /// line drag leaves its line where it was.
    fn watch_window_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.window_activation.is_some() {
            return;
        }
        self.window_activation = Some(cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() {
                return;
            }
            view.cancel_table_drag(cx);
            if view.press.take().is_some() {
                view.viewport.pointer(f_office_docs::PointerEvent::Blur);
                cx.notify();
            }
        }));
    }

    /// Gives the raster worker the raster requests of the viewport's next drawings: whole
    /// drawings, large patches and page previews. A worker that takes no request stopped, and
    /// GPUI's background executor takes its place.
    fn start_drawings(&mut self, cx: &mut Context<Self>) {
        for request in self.viewport.next_raster_requests(&self.doc) {
            if let Err(why) = self.raster.send(request) {
                self.raster_stopped(&why);
                cx.notify();
                break;
            }
        }
        self.run_on_executor(cx);
    }

    /// Runs the next request of GPUI's background executor, when its engine is free: away from
    /// the UI thread on the desktop. The response goes to the viewport and paints again, and the
    /// request after it starts.
    fn run_on_executor(&mut self, cx: &mut Context<Self>) {
        let Some((mut engine, request)) = self.raster.next_run() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let (engine, response) = cx
                .background_executor()
                .spawn(async move {
                    let start = web_time::Instant::now();
                    let clock = move || web_time::Instant::now().duration_since(start);
                    let response = engine.execute(request, &clock);
                    (engine, response)
                })
                .await;
            this.update(cx, |view, cx| {
                view.raster.give_back(engine);
                view.take_raster_answer(response, 0.0, cx);
                view.run_on_executor(cx);
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(feature = "bench")]
impl EditorView {
    /// Keeps the memory figures of this frame for the benchmark hooks' report.
    fn keep_bench_figures(&mut self) {
        let (raster_tasks, raster_owed_bytes) = self.viewport.raster_owed();
        let source = self.doc.source();
        latency::bench::keep_memory(latency::bench::MemoryFigures {
            images: self.viewport.drawings().retained(),
            raster_tasks,
            raster_owed_bytes,
            undo_entries: source.history_entry_count(),
            undo_retained_bytes: source.retained_history_bytes(),
        });
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        work::count(Counter::RenderPasses, 1);
        #[cfg(target_family = "wasm")]
        crate::web::publish_snapshot(self.snapshot());

        self.watch_window_activation(window, cx);
        #[cfg(target_family = "wasm")]
        self.listen_for_pastes(window, cx);
        #[cfg(target_family = "wasm")]
        self.listen_for_drops(window, cx);
        let bounds = self.canvas_bounds.get();
        self.viewport.resize(
            f64::from(f32::from(bounds.size.width)),
            f64::from(f32::from(bounds.size.height)),
            f64::from(window.scale_factor()),
        );
        self.viewport.ensure_near_text(&self.doc);
        self.viewport.update();
        self.follow_viewport(cx);
        #[cfg(feature = "bench")]
        self.keep_bench_figures();
        self.start_drawings(cx);
        self.note_raster_events();
        let ledger = self.ledger.clone();
        let canvas_frame = ledger
            .borrow()
            .has_waiting()
            .then(|| self.viewport.canvas_frame());

        let pages: Vec<PagePaint> = self
            .viewport
            .frame()
            .map(|frame| {
                frame
                    .pages
                    .iter()
                    .filter_map(|shown| {
                        Some(PagePaint {
                            place: self.viewport.page_box(shown.index)?,
                            image: self.viewport.page_image(shown.index),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let caret_shown = self.caret_visible && self.focus_handle.is_focused(window);
        let mut ranges = self.found_ranges();
        let remote = self.remote_drawing(window, cx);
        ranges.extend(remote.marks);
        let mut overlays = Overlays::collect(
            &mut self.viewport,
            &ranges,
            self.doc.ime_text_range(),
            caret_shown,
        );
        overlays.remote_carets = remote.carets;
        overlays.table_guide = self.table_guide();
        let retired: Vec<Arc<RenderImage>> = self.viewport.drawings_mut().take_retired();

        let page_colors = PageColors::of(ChromeTheme::palette(cx));
        let paper_only = self.viewport.paper_only();
        let entity = cx.entity();
        let moves = cx.entity();
        let releases = cx.entity();
        let menu_view = cx.entity().downgrade();
        let focus_handle = self.focus_handle.clone();
        let canvas_bounds = self.canvas_bounds.clone();
        self.pointer_shape = self.pointer_shape_now(window, cx);
        let pointer_shape = self.pointer_shape;

        div()
            .id("f-office-editor-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(cx.listener(|view, _: &ModifiersChangedEvent, window, cx| {
                view.refresh_pointer_shape(window, cx);
            }))
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .id("editor-viewport")
                    .relative()
                    .overflow_hidden()
                    .flex_1()
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, event, window, cx| {
                            view.on_mouse_down(event, window, cx);
                            view.refresh_pointer_shape(window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(Self::on_secondary_mouse_down),
                    )
                    .on_drop(cx.listener(Self::on_drop_paths))
                    .on_scroll(cx.listener(Self::on_scroll_wheel))
                    .on_pinch(cx.listener(Self::on_pinch))
                    .child(
                        canvas(
                            move |bounds, window, _cx| {
                                // A new size lays the pages out for it in the next frame.
                                if canvas_bounds.replace(bounds).size != bounds.size {
                                    window.request_animation_frame();
                                }
                                window.insert_hitbox(bounds, HitboxBehavior::Normal)
                            },
                            move |bounds, hitbox, window, cx| {
                                if pointer_shape.whole_window {
                                    window.set_window_cursor_style(pointer_shape.style);
                                } else {
                                    window.set_cursor_style(pointer_shape.style, &hitbox);
                                }
                                window.handle_input(
                                    &focus_handle,
                                    ElementInputHandler::new(bounds, entity),
                                    cx,
                                );
                                // A press follows the pointer over the whole window, also
                                // outside the viewport.
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, window, cx| {
                                        if phase == DispatchPhase::Bubble {
                                            moves.update(cx, |view, cx| {
                                                view.on_pointer_move(event, window, cx);
                                                view.refresh_pointer_shape(window, cx);
                                            });
                                        }
                                    },
                                );
                                window.on_mouse_event(
                                    move |event: &MouseUpEvent, phase, window, cx| {
                                        if phase == DispatchPhase::Bubble {
                                            releases.update(cx, |view, cx| {
                                                view.on_pointer_up(event, window, cx);
                                                view.refresh_pointer_shape(window, cx);
                                            });
                                        }
                                    },
                                );
                                for image in retired {
                                    cx.drop_image(image, Some(window));
                                }
                                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                                    paint_pages(window, bounds, &pages, page_colors, paper_only);
                                    overlays.paint(window, bounds.origin, OverlayColors::light());
                                });
                                if let Some(frame) = canvas_frame {
                                    latency::canvas_painted(&ledger, frame, window);
                                }
                            },
                        )
                        .size_full(),
                    )
                    .children(remote.flags)
                    // The secondary press above places the caret first; the menu then opens at
                    // the pointer with the items of the selection that it left.
                    .context_menu(move |menu, _window, cx| {
                        populate_page_menu(menu, menu_view.clone(), true, cx)
                    }),
            )
            .children(self.keyboard_page_menu.as_ref().map(|(at, menu, _)| {
                deferred(
                    anchored()
                        .position(*at)
                        .snap_to_window_with_margin(px(8.0))
                        .child(
                            div()
                                .debug_selector(|| "keyboard-page-menu".to_owned())
                                .occlude()
                                .child(menu.clone()),
                        ),
                )
            }))
    }
}

/// Fills a context menu with the view's current [`PageMenuItem`] groups and platform shortcut
/// badges.
fn populate_page_menu(
    menu: PopupMenu,
    view: WeakEntity<EditorView>,
    watch: bool,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(entity) = view.upgrade() else {
        return menu;
    };
    if watch {
        let opened = cx.entity();
        entity.update(cx, |view, cx| view.watch_page_menu(&opened, cx));
    }
    let groups = entity.read(cx).page_menu();
    populate_page_menu_groups(menu, view, groups, cx)
}

fn populate_page_menu_groups(
    mut menu: PopupMenu,
    view: WeakEntity<EditorView>,
    groups: Vec<Vec<(PageMenuItem, bool)>>,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let host = KeyHost::current(cx);
    for (group, items) in groups.into_iter().enumerate() {
        if group > 0 {
            menu = menu.separator();
        }
        for (item, enabled) in items {
            let view = view.clone();
            let label = item.localized_label(cx);
            let label_render = label.clone();
            let kbd = item
                .shortcut()
                .and_then(|key| host.keystrokes(key))
                .and_then(|strokes| strokes.into_iter().next());
            let menu_item = if let Some(stroke) = kbd {
                PopupMenuItem::element(move |_, _| {
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_6()
                        .w_full()
                        .child(label_render.clone())
                        .child(Kbd::new(stroke.clone()))
                })
                .accessibility_label(label)
            } else {
                PopupMenuItem::new(label)
            };
            menu = menu.item(menu_item.disabled(!enabled).on_click(move |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.run_page_menu_item(item.clone(), window, cx);
                })
                .ok();
            }));
        }
    }
    menu
}

/// The viewer core's zoom of a zoom level of the editor's contract.
fn viewer_zoom(level: ZoomLevel) -> f_office_docs::Zoom {
    match level.percent() {
        Some(percent) => f_office_docs::Zoom::Fixed(f64::from(percent) / 100.0),
        None => f_office_docs::Zoom::FitWidth,
    }
}

/// A future that waits once: pending at its first poll, at which it wakes its task at once, so
/// that the task gives its executor a turn before it goes on.
#[derive(Default)]
struct YieldNow {
    waited: bool,
}

impl Future for YieldNow {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<()> {
        if self.waited {
            return Poll::Ready(());
        }
        self.waited = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}
