//! The viewport of the editor: a viewer shell in GPUI of the viewer core
//! ([`f_office_docs::Viewer`]).
//!
//! The viewer core decides what the viewport shows: where each page lies in the scroll area at
//! the zoom, which pages are near the viewport, and which drawings of them to make and which to
//! drop. The viewport gives the core the sizes and the text of the pages that the edit session
//! ([`DocSession`]) laid out: every page at the opening, and after a change the pages that the
//! session's layout changed. It has the pages that the core asks for drawn by a raster worker
//! away from the UI thread, a thread of the desktop or a Web Worker in the browser, as the raster
//! requests and responses of its raster lane ([`RasterLane`]), the visible pages and the pages
//! beside the caret first; and it turns the core's places into the window's. A drawing is a list
//! of strips ([`Strips`]): the worker draws a page in regions of rows inside the strips of the
//! page's grid of [`STRIP_ROWS`] rows. Where the layouts changed only a band of a page that it
//! holds a drawing of, the worker draws that band alone, and the drawing keeps the other rows as
//! crops of its strips; where they changed more, such as after Enter, the viewport keeps the rows
//! of the drawing that the new layout keeps, in place or moved by whole rows, and the worker draws
//! the others ([`RedrawPlan`]). The UI thread copies no pixel of the earlier drawing. When the
//! regions to draw fit in the frame budget ([`FrameBudget`]), the viewport draws them itself, at
//! once in the frame of the edit. While the edits go on, the lane makes no page previews; it
//! makes them once the edits pause, or at once for a page whose drawing the core drops. Where the
//! worker draws on the UI thread, as in a browser that starts no Web Worker, a scroll of the
//! wheel or the touchpad puts off the drawings until it settles, and a page that comes near with
//! no drawing and no preview gets its preview first. It lays out nothing and decides nothing of
//! its own, so that the editor's pages scroll, zoom and load as the Tier 1 viewer's pages do. It
//! keeps the timings of its last drawings ([`DrawTiming`]).
//!
//! The core also holds the caret and the selection, in caret mode: it takes the pointer's raw
//! events and counts their quick clicks, moves the caret by the keys' units, finds the place
//! under a point, and gives the boxes of the caret and of the selection in its frame, and of any
//! other stretch of the text, such as the input method's composition.

mod budget;
mod pages;
pub mod paint;
mod raster;
mod shift;
mod strips;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use f_office::{LinkTarget, Page, StoryParagraph, TextLine, TextStory};
use f_office_docs::{
    CaretMove, DrawRequest, Frame, Handled, HitKind, PIXELS_PER_POINT, PagePoint, PointerEvent,
    Rect, ScrollBlock, TableLine, TextPlace, TextRange, Viewer, Zoom,
};
use f_office_fonts::FontDb;
use f_office_raster::{RasterRequest, RasterResponse, RasterWorkerEngine};
use web_time::Instant;

use crate::doc::{DocSession, PageChange, StorySync};
use crate::latency::{CanvasFrame, CanvasPage, FrameIdentity, Publication, RasterEvent};
use crate::perf::{DrawPlace, DrawTiming, SyncTiming, keep_draw_timing};
use crate::work::{self, Counter};
use paint::PageImage;

pub use budget::{FRAME_DRAW_MS, FRAME_UPLOAD_BYTES, FrameBudget};
pub use pages::{
    PREVIEW_LIMIT, PREVIEW_LONGEST_SIDE, PageDrawing, PageDrawings, Patch, RetainedImages,
};
pub use raster::{OUTSTANDING_PIXEL_BYTES, RasterLane, TASKS_IN_FLIGHT};
use raster::{PageWork, Started, Taken, TaskEnd};
pub use shift::{GlyphBoxes, ROOM_ROWS, RedrawPlan};
pub use strips::{IMAGE_BYTES_SHARE, STRIP_LIMIT, STRIP_ROWS, Strip, StripPlan, Strips};

/// The pause after the last event of a zoom gesture that ends it, in milliseconds, as the Tier 1
/// viewer ends its gestures.
pub const GESTURE_PAUSE_MS: u64 = 150;

/// The pause after the last edit that ends the edits, in milliseconds, after which the raster
/// lane makes the page previews that it put off: more than twice the 200 ms between two keys of
/// a typist at 60 words a minute, so that typing does not pause the edits.
pub const EDIT_PAUSE_MS: u64 = 500;

/// The pause after the last scroll event of the wheel or the touchpad that ends a scroll, in
/// milliseconds: longer than the 16 ms between two events of a touchpad's momentum, and short
/// enough that the pages are sharp soon after the scroll stops.
pub const SCROLL_SETTLE_MS: u64 = 120;

/// How much one CSS pixel of a wheel's vertical delta with Ctrl zooms: the zoom divides by
/// e to this power for each pixel, as in the Tier 1 viewer.
const WHEEL_ZOOM: f64 = 0.01;

/// The largest delta of one wheel event with Ctrl in CSS pixels, so that a mouse wheel's notch
/// zooms by about 28% and a touchpad's small deltas zoom smoothly, as in the Tier 1 viewer.
const LARGEST_WHEEL_DELTA: f64 = 25.0;

/// How far beside the caret the link test looks, in CSS pixels: inside the character after the
/// caret, or before it, since every character is wider.
const LINK_PROBE: f64 = 0.5;

/// The step down the viewport between two probes for the first line on the screen, in CSS
/// pixels, past a gap between pages or a line that starts above the viewport's top.
const FIRST_LINE_STEP: f64 = 4.0;

/// The most probes for the first line on the screen, enough for the gaps and margins of a
/// viewport of several pages.
const FIRST_LINE_PROBES: usize = 256;

/// The share of the gap under a page that still counts as the page, for a point in the gap: the
/// upper half goes to the page above and the lower half to the page below.
const PAGE_GAP_SHARE: f64 = 0.5;

/// The viewer core that places the edit session's laid out pages, and their drawings.
pub struct Viewport {
    viewer: Viewer,
    /// The version of each page's layout: the layout revision of the last layout that changed
    /// the page, 0 for the opening's, with the session's and the source's revisions of that
    /// layout. A drawing of another layout revision of its page goes unused, even one of the
    /// same content after an undo, or of a page that a layout took away and a later layout gave
    /// back.
    page_versions: Vec<PageVersion>,
    /// What the layouts changed on each page since the layout that its drawing shows; none
    /// while its drawing shows the page's last layout or it has no drawing.
    unshown: Vec<Option<PageChange>>,
    drawings: PageDrawings,
    /// The draw requests of the viewer core that wait for the raster lane, the visible pages
    /// first, then the pages beside the caret, then by their distance from the viewport.
    waiting: Vec<DrawRequest>,
    /// The raster lane of the raster worker.
    lane: RasterLane,
    /// The raster lane of the changed bands that the viewport draws at once, on the UI thread,
    /// with its own worker's engine.
    in_frame: (RasterLane, RasterWorkerEngine),
    /// The pages whose page preview the raster lane makes when no draw request waits.
    previews_wanted: Vec<usize>,
    /// The layout revision: the number of layouts that the viewport took, each an edit, an
    /// undo's and an idle slice's too, so that no two layouts share one. An idle slice lays out
    /// pages of the source's current version, so it raises the layout revision without a new
    /// publication revision of the source.
    layout_revision: u64,
    /// Whether the edits go on: a layout came since the edits last paused.
    editing: bool,
    /// Why the last page that could not be drawn could not, until the next layout.
    draw_error: Option<String>,
    /// How long the raster worker took for the last drawing, in milliseconds.
    last_draw_ms: f64,
    /// Phase breakdown of the last [`Viewport::sync`] call.
    last_sync: SyncTiming,
    /// The frame of the last update, which each change of the view updates, so that it always
    /// holds the core's scroll and zoom.
    frame: Option<Frame>,
    /// The size of the viewport in CSS pixels and the device pixels in one, as the core has them.
    size: (f64, f64, f64),
    /// The events of zoom gestures so far; a gesture ends when no event came in its pause.
    gesture_events: u64,
    /// Whether a press of the main button that began on a page lasts, which selects the text
    /// that it drags over.
    selecting: bool,
    /// The boxes of the glyph outlines that the redraw plans met.
    glyph_boxes: GlyphBoxes,
    /// The timings of the last drawings, the newest last.
    draw_timings: VecDeque<DrawTiming>,
    /// The scroll events of the wheel and the touchpad so far; a scroll settles when no event
    /// came in its pause.
    scroll_events: u64,
    /// Whether a scroll of the wheel or the touchpad goes on.
    scrolling: bool,
    /// The document epoch: the openings of a document in the viewport, which a document loaded
    /// in place of the document raises.
    document_epoch: u64,
    /// The viewport generation: the changes of the zoom and of the device's pixels so far.
    viewport_generation: u64,
    /// The zoom and the device pixels of one CSS pixel of the last frame, as their bits.
    scale: Option<(u64, u64)>,
    /// The pages that the last layout changed.
    last_changed: Vec<usize>,
    /// What the raster lanes did since the view last took it.
    raster_events: Vec<RasterEvent>,
    /// Whether the viewport draws the small changed bands at once in the frame of an edit; off,
    /// every drawing waits for the raster worker, as when a test delays the worker.
    in_frame_drawing: bool,
    /// Frameless paper-only mode: locks zoom to fit page 0 edge-to-edge into the container with no
    /// desk gap, border line, or internal scroll.
    paper_only: bool,
}

/// The version of a page's layout: its layout revision, with the edit session's revision and
/// the source's publication revision when the layout ran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageVersion {
    /// The layout revision of the last layout that changed the page.
    pub layout_revision: u64,
    /// The edit session's revision of that layout.
    pub document_revision: u64,
    /// The source's publication revision of that layout.
    pub publication_revision: u64,
}

impl PageVersion {
    /// The version of a page that the layout of `layout_revision` of `doc` changed.
    fn of(layout_revision: u64, doc: &DocSession) -> Self {
        Self {
            layout_revision,
            document_revision: doc.session().revision(),
            publication_revision: doc.source().revision().get(),
        }
    }
}

/// A splice of the text of a running story after a layout: the viewer's paragraphs `replaced`
/// of `story` give way to the layout's `paragraphs`.
struct StorySplice {
    story: TextStory,
    replaced: Range<usize>,
    paragraphs: Vec<StoryParagraph>,
}

impl Viewport {
    /// Shows the pages that `doc` laid out at 100%, scrolled to the top, and gives the core the
    /// text of every page.
    pub fn open(doc: &mut DocSession) -> Self {
        doc.take_changed_pages();
        let _ = doc.take_story_sync();
        let _ = doc.take_outline_dirty();
        let page_count = doc.layout_pages_count();
        let mut viewer = Viewer::new(doc.page_sizes(), doc.outline());
        viewer.set_caret_mode(true);
        let opening = PageVersion::of(0, doc);
        let mut viewport = Self {
            viewer,
            page_versions: vec![opening; page_count],
            unshown: vec![None; page_count],
            drawings: PageDrawings::new(page_count),
            waiting: Vec::new(),
            lane: RasterLane::new(if cfg!(target_family = "wasm") {
                DrawPlace::UiThread
            } else {
                DrawPlace::Thread
            }),
            in_frame: (
                RasterLane::new(DrawPlace::InFrame),
                RasterWorkerEngine::new(),
            ),
            previews_wanted: Vec::new(),
            layout_revision: 0,
            editing: false,
            draw_error: None,
            last_draw_ms: 0.0,
            last_sync: SyncTiming::default(),
            frame: None,
            size: (0.0, 0.0, 1.0),
            gesture_events: 0,
            selecting: false,
            glyph_boxes: GlyphBoxes::default(),
            draw_timings: VecDeque::new(),
            scroll_events: 0,
            scrolling: false,
            document_epoch: 0,
            viewport_generation: 0,
            scale: None,
            last_changed: Vec::new(),
            raster_events: Vec::new(),
            in_frame_drawing: true,
            paper_only: false,
        };
        viewport.give_running_stories(doc);
        let mut initial = viewport.viewer.near();
        if page_count > 0 && !initial.contains(&0) {
            initial.push(0);
        }
        initial.sort_unstable();
        initial.dedup();
        viewport.give_page_text(doc, &initial);
        viewport
    }

    /// Shows the pages that the layouts of `doc` changed since the viewport last took them, and
    /// returns whether a layout ran. The place and the zoom stay, and so do the drawings of the
    /// changed pages until the core's new drawings replace them, and the raster lane stops the
    /// drawings of their earlier layouts: each changed page takes the layout's new layout
    /// revision. A layout is an edit: the raster lane puts off the page previews until
    /// [`Viewport::end_edits_after`] ends the edits.
    pub fn sync(&mut self, doc: &mut DocSession) -> bool {
        let Some(mut changes) = doc.take_changed_pages() else {
            return false;
        };
        let story_sync = doc.take_story_sync();
        let outline_dirty = doc.take_outline_dirty();
        self.layout_revision += 1;
        self.editing = true;
        let page_count = doc.layout_pages_count();
        changes.extend(
            (self.page_versions.len().min(page_count)..page_count)
                .map(|page| (page, PageChange::Whole)),
        );
        changes.retain(|&(page, _)| page < page_count);
        changes.sort_by_key(|&(page, _)| page);
        let version = PageVersion::of(self.layout_revision, doc);
        self.page_versions.resize(page_count, version);
        self.unshown.resize(page_count, None);
        let mut changed: Vec<usize> = Vec::with_capacity(changes.len());
        self.lane.pages_gone(page_count);
        for (page, change) in changes {
            if changed.last() != Some(&page) {
                changed.push(page);
                if let Some(slot) = self.page_versions.get_mut(page) {
                    *slot = version;
                }
                self.lane.page_changed(page, self.layout_revision);
            }
            if let Some(unshown) = self.unshown.get_mut(page) {
                *unshown = Some(unshown.map_or(change, |earlier| earlier.and(change)));
            }
        }
        let outline_t0 = web_time::Instant::now();
        let outline_ms = if outline_dirty {
            let outline = doc.outline();
            let elapsed = outline_t0.elapsed().as_secs_f64() * 1000.0;
            self.viewer.sync_pages(doc.page_sizes(), outline, &changed);
            elapsed
        } else {
            self.viewer
                .sync_pages_keeping_outline(doc.page_sizes(), &changed);
            0.0
        };
        self.drawings.relaid(page_count, &changed);
        self.waiting
            .retain(|request| request.page < page_count && !changed.contains(&request.page));
        self.previews_wanted.retain(|&page| page < page_count);
        self.draw_error = None;
        let stories_t0 = web_time::Instant::now();
        let story_paragraphs = self.sync_running_stories(doc, story_sync, &changed);
        let story_text_ms = stories_t0.elapsed().as_secs_f64() * 1000.0;
        let pages_t0 = web_time::Instant::now();
        let synced_pages = self.give_immediate_page_text(doc, &changed);
        let page_text_ms = pages_t0.elapsed().as_secs_f64() * 1000.0;
        self.last_changed = changed;
        self.update();
        self.last_sync = SyncTiming {
            outline_ms,
            give_text_ms: story_text_ms + page_text_ms,
            story_text_ms,
            page_text_ms,
            changed_pages: synced_pages,
            story_paragraphs,
        };
        true
    }

    /// Phase timing breakdown of the most recent [`Viewport::sync`] call.
    #[must_use]
    pub const fn last_sync_timing(&self) -> SyncTiming {
        self.last_sync
    }

    /// The number of pages.
    #[must_use]
    pub const fn page_count(&self) -> usize {
        self.page_versions.len()
    }

    /// The version of the layout of page `page`.
    #[must_use]
    pub fn page_version(&self, page: usize) -> Option<PageVersion> {
        self.page_versions.get(page).copied()
    }

    /// The last layout that the viewport took: its document epoch, its layout revision and the
    /// pages that it changed.
    #[must_use]
    pub fn publication(&self) -> Publication {
        Publication {
            document_epoch: self.document_epoch,
            layout_revision: self.layout_revision,
            pages: self.last_changed.clone(),
        }
    }

    /// The document epoch: the openings of a document in the viewport.
    #[must_use]
    pub const fn document_epoch(&self) -> u64 {
        self.document_epoch
    }

    /// Starts the next document epoch, for a document that the view loaded in place of the
    /// document, and returns it. The drawings of the earlier document stay until the new
    /// document's drawings replace them, and complete no measurement of an input.
    pub fn new_document_epoch(&mut self) -> u64 {
        self.document_epoch += 1;
        self.document_epoch
    }

    /// The viewport generation: the changes of the zoom and of the device's pixels so far.
    #[must_use]
    pub const fn viewport_generation(&self) -> u64 {
        self.viewport_generation
    }

    /// What the raster lanes did since the last call: the raster tasks that started and the
    /// drawings that the viewport took, for the view to stamp with its clock.
    pub fn take_raster_events(&mut self) -> Vec<RasterEvent> {
        std::mem::take(&mut self.raster_events)
    }

    /// Lets the viewport draw the small changed bands at once in the frame of an edit, as it
    /// does by default, or makes every drawing wait for the raster worker.
    pub const fn set_in_frame_drawing(&mut self, on: bool) {
        self.in_frame_drawing = on;
    }

    /// Enables or disables frameless paper-only mode, where page 0 fills the container edge-to-edge
    /// with no desk gap, border, or internal scroll.
    pub fn set_paper_only(&mut self, on: bool) {
        self.paper_only = on;
        if on {
            let (width, height, dpr) = self.size;
            if width > 0.0 && height > 0.0 {
                let pad = 2.0 * f_office_docs::GAP;
                self.viewer.resize(width + pad, height + pad, dpr);
            }
            self.viewer.set_zoom(Zoom::FitWidth, None);
            self.viewer.scroll_to(0.0, 0.0);
            self.update();
        }
    }

    /// Whether frameless paper-only mode is active.
    #[must_use]
    pub const fn paper_only(&self) -> bool {
        self.paper_only
    }

    /// What the canvas shows in the last frame: each page that meets the viewport, with the
    /// identity of its drawing, its page preview or its paper.
    #[must_use]
    pub fn canvas_frame(&self) -> CanvasFrame {
        let (width, height, _) = self.size;
        let pages = self.frame.as_ref().map_or_else(Vec::new, |frame| {
            frame
                .pages
                .iter()
                .filter(|shown| {
                    let place = self.in_viewport(frame, shown.place);
                    place.right() > 0.0
                        && place.left < width
                        && place.bottom() > 0.0
                        && place.top < height
                })
                .map(|shown| {
                    let page = shown.index;
                    let image = match self.drawings.drawing(page) {
                        Some(drawing) => CanvasPage::Drawing(drawing.identity()),
                        None if self.drawings.has_preview(page) => CanvasPage::Preview,
                        None => CanvasPage::Blank,
                    };
                    (page, image)
                })
                .collect()
        });
        CanvasFrame {
            document_epoch: self.document_epoch,
            viewport_generation: self.viewport_generation,
            pages,
        }
    }

    /// How long the raster worker took for the last drawing, or the viewport for the last changed
    /// band that it drew at once, in milliseconds.
    #[must_use]
    pub const fn last_draw_ms(&self) -> f64 {
        self.last_draw_ms
    }

    /// The timings of the last drawings of the pages, the newest last.
    #[must_use]
    pub const fn draw_timings(&self) -> &VecDeque<DrawTiming> {
        &self.draw_timings
    }

    /// The layout revision, the number of the last layout that the viewport took, which
    /// [`Viewport::end_edits_after`] takes after the edits' pause.
    #[must_use]
    pub const fn layout_revision(&self) -> u64 {
        self.layout_revision
    }

    /// Ends the edits when the layout of `layout_revision` was the last, after the pause of
    /// [`EDIT_PAUSE_MS`]: the raster lane then makes the page previews that it put off, of the
    /// pages whose drawing shows their last layout. Returns whether a page preview waits for the
    /// raster lane.
    pub fn end_edits_after(&mut self, layout_revision: u64) -> bool {
        if layout_revision != self.layout_revision || !self.editing {
            return false;
        }
        self.editing = false;
        for page in 0..self.page_count() {
            if self.preview_due(page) && !self.previews_wanted.contains(&page) {
                self.previews_wanted.push(page);
            }
        }
        !self.previews_wanted.is_empty()
    }

    /// Whether `page` lacks a page preview of its last layout while its drawing shows that
    /// layout.
    fn preview_due(&self, page: usize) -> bool {
        self.drawings.drawing(page).is_some()
            && !self.drawings.has_preview(page)
            && self.unshown.get(page).is_some_and(Option::is_none)
    }

    /// The zoom factor now, 1 for 100%.
    #[must_use]
    pub fn zoom(&self) -> f64 {
        self.viewer.zoom_factor()
    }

    /// The frame of the last update, none before the first.
    #[must_use]
    pub const fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// The height of the viewport in CSS pixels.
    #[must_use]
    pub const fn viewport_height(&self) -> f64 {
        self.size.1
    }

    /// The left and the top edge of the viewport in the scroll area, in CSS pixels.
    #[must_use]
    pub fn scroll(&self) -> (f64, f64) {
        self.frame.as_ref().map_or((0.0, 0.0), |frame| frame.scroll)
    }

    /// Why the last page that could not be drawn could not, until the next layout.
    #[must_use]
    pub fn draw_error(&self) -> Option<&str> {
        self.draw_error.as_deref()
    }

    /// Takes the viewport's size in CSS pixels and the device pixels in one CSS pixel; returns
    /// whether it changed.
    pub fn resize(&mut self, width: f64, height: f64, device_pixel_ratio: f64) -> bool {
        let size = (width, height, device_pixel_ratio);
        if size == self.size {
            return false;
        }
        self.size = size;
        if self.paper_only {
            let pad = 2.0 * f_office_docs::GAP;
            self.viewer
                .resize(width + pad, height + pad, device_pixel_ratio);
            self.viewer.set_zoom(Zoom::FitWidth, None);
            self.viewer.scroll_to(0.0, 0.0);
        } else {
            self.viewer.resize(width, height, device_pixel_ratio);
        }
        self.update();
        true
    }

    /// Scrolls by `dx`, `dy` CSS pixels; the core keeps the viewport inside the scroll area.
    pub fn scroll_by(&mut self, dx: f64, dy: f64) {
        if self.paper_only {
            return;
        }
        let (left, top) = self.scroll();
        self.viewer.scroll_to(left + dx, top + dy);
        self.update();
    }

    /// Scrolls by `dx`, `dy` CSS pixels as one event of a scroll of the wheel or the touchpad,
    /// and returns the event's number: the scroll settles when [`Viewport::end_scroll_after`]
    /// gets the number of its last event. While it goes on, where the raster worker draws on the
    /// UI thread, the raster lane makes only the previews of the pages that come near with
    /// neither a drawing nor a preview.
    pub fn wheel_scroll(&mut self, dx: f64, dy: f64) -> u64 {
        self.scroll_events += 1;
        self.scrolling = true;
        self.scroll_by(dx, dy);
        self.scroll_events
    }

    /// Settles the scroll when `event` was its last event, after the pause of
    /// [`SCROLL_SETTLE_MS`]; returns whether a drawing waits for the raster lane.
    pub fn end_scroll_after(&mut self, event: u64) -> bool {
        if event != self.scroll_events || !self.scrolling {
            return false;
        }
        self.scrolling = false;
        !self.waiting.is_empty()
    }

    /// Where the raster worker draws the pages.
    #[must_use]
    pub const fn raster_place(&self) -> DrawPlace {
        self.lane.place()
    }

    /// Takes a new raster worker that draws at `place`, which holds no file and owes no
    /// response: when the view starts its worker, or after the worker stopped. The drawings that
    /// the earlier worker made wait for the new one. Where the worker draws on the UI thread, a
    /// scroll of the wheel or the touchpad puts off the drawings until it settles.
    pub fn restart_raster(&mut self, place: DrawPlace) {
        for (page, request) in self.lane.restart(place) {
            self.ask_again(page, request);
        }
    }

    /// Whether the drawings wait for a scroll to settle: while a scroll goes on, where the
    /// raster worker draws on the UI thread and would hold up the scroll's next frames.
    const fn deferring(&self) -> bool {
        self.scrolling && self.lane.place().on_ui_thread()
    }

    /// Sets the zoom `zoom`, keeping the point at `anchor` of the viewport, or its middle, on the
    /// same place of its page.
    pub fn set_zoom(&mut self, zoom: Zoom, anchor: Option<(f64, f64)>) {
        if self.paper_only {
            return;
        }
        self.viewer.set_zoom(zoom, anchor);
        self.update();
    }

    /// Zooms in to the core's next zoom step, keeping the point at `anchor`.
    pub fn zoom_in(&mut self, anchor: Option<(f64, f64)>) {
        if self.paper_only {
            return;
        }
        self.viewer.zoom_in(anchor);
        self.update();
    }

    /// Zooms out to the core's next zoom step, keeping the point at `anchor`.
    pub fn zoom_out(&mut self, anchor: Option<(f64, f64)>) {
        if self.paper_only {
            return;
        }
        self.viewer.zoom_out(anchor);
        self.update();
    }

    /// Scrolls so that the page with the index `page` starts a gap below the viewport's top.
    pub fn go_to_page(&mut self, page: usize) {
        if self.paper_only {
            return;
        }
        self.viewer.go_to_page(page);
        self.update();
    }

    /// The index of the page that holds the viewport's middle.
    #[must_use]
    pub fn current_page(&self) -> usize {
        self.viewer.current_page()
    }

    /// Zooms by a wheel event with Ctrl of `delta_y` CSS pixels, down the page when it is
    /// positive, around `anchor`, as one event of a zoom gesture; returns the event's number.
    pub fn wheel_zoom(&mut self, delta_y: f64, anchor: (f64, f64)) -> u64 {
        let delta = delta_y.clamp(-LARGEST_WHEEL_DELTA, LARGEST_WHEEL_DELTA);
        self.gesture_zoom_by((-delta * WHEEL_ZOOM).exp(), anchor)
    }

    /// Zooms by `scale` around `anchor`, as one event of a zoom gesture, such as a step of a
    /// touchpad's pinch, and returns the event's number: the gesture ends when
    /// [`Viewport::end_gesture_after`] gets the number of its last event.
    pub fn gesture_zoom_by(&mut self, scale: f64, anchor: (f64, f64)) -> u64 {
        if self.paper_only {
            return self.gesture_events;
        }
        let factor = self.zoom() * scale;
        self.viewer.gesture_zoom(factor, Some(anchor));
        self.gesture_events += 1;
        self.update();
        self.gesture_events
    }

    /// Ends the zoom gesture when `event` was its last event, so that the next frame asks for
    /// sharp drawings at the new zoom; returns whether it ended.
    pub fn end_gesture_after(&mut self, event: u64) -> bool {
        if event != self.gesture_events {
            return false;
        }
        self.viewer.end_gesture();
        self.update();
        true
    }

    /// Takes a raw event of the pointer, whose points are the viewport's: the core decides what
    /// it does to the selection and the scroll.
    pub fn pointer(&mut self, event: PointerEvent) -> Handled {
        match &event {
            PointerEvent::Down(down) => {
                self.selecting = down.primary && down.hit == HitKind::Page;
            }
            PointerEvent::Move { .. } => {}
            PointerEvent::Up { .. } | PointerEvent::Cancel | PointerEvent::Blur => {
                self.selecting = false;
            }
        }
        let event = if self.paper_only {
            let gap = f_office_docs::GAP;
            match event {
                PointerEvent::Down(mut down) => {
                    down.at = (down.at.0 + gap, down.at.1 + gap);
                    PointerEvent::Down(down)
                }
                PointerEvent::Move { at, time } => PointerEvent::Move {
                    at: (at.0 + gap, at.1 + gap),
                    time,
                },
                PointerEvent::Up { at, time } => PointerEvent::Up {
                    at: (at.0 + gap, at.1 + gap),
                    time,
                },
                other => other,
            }
        } else {
            event
        };
        let handled = self.viewer.pointer(event);
        self.update();
        handled
    }

    /// Whether a press of the main button that began on a page lasts: the pointer selects the
    /// text that it drags over, also outside the viewport.
    #[must_use]
    pub const fn selecting(&self) -> bool {
        self.selecting
    }

    /// Where a press at the viewport point `at` lands: on a page near the viewport, or in the
    /// gap around the pages.
    #[must_use]
    pub fn hit_kind(&self, at: (f64, f64)) -> HitKind {
        let on_page = self.frame.as_ref().is_some_and(|frame| {
            frame.pages.iter().any(|shown| {
                let place = self.in_viewport(frame, shown.place);
                (place.left..=place.right()).contains(&at.0)
                    && (place.top..=place.bottom()).contains(&at.1)
            })
        });
        if on_page { HitKind::Page } else { HitKind::Gap }
    }

    /// The place in the text under the viewport point `at`, on the page under it.
    #[must_use]
    pub fn text_place_at(&self, at: (f64, f64)) -> Option<TextPlace> {
        let point = self.page_point_at(at)?;
        self.viewer.text_place_at(point.page, (point.x, point.y))
    }

    /// The selection's anchor and focus, the same place for the caret.
    #[must_use]
    pub const fn selection(&self) -> Option<(TextPlace, TextPlace)> {
        self.viewer.selection()
    }

    /// Sets the selection's anchor and focus, the same place for the caret, or none.
    pub fn set_selection(&mut self, places: Option<(TextPlace, TextPlace)>) {
        self.viewer.set_selection_places(places);
        self.update();
    }

    /// Moves the caret by `motion`, or with `extend` the focus of the selection, and scrolls the
    /// least that shows the focus; returns whether the selection changed.
    pub fn move_caret(&mut self, motion: CaretMove, extend: bool) -> bool {
        let moved = self.viewer.move_caret(motion, extend);
        if moved {
            self.show_focus();
        }
        self.update();
        moved
    }

    /// Whether the viewer core currently holds the text map of 0-based `page`.
    #[must_use]
    pub fn has_page_text(&self, page: usize) -> bool {
        self.viewer.has_page_text(page)
    }

    /// Ensures every page near the viewport has its text map loaded into the core.
    pub fn ensure_near_text(&mut self, doc: &DocSession) {
        let missing: Vec<usize> = self
            .viewer
            .near()
            .into_iter()
            .filter(|&page| !self.viewer.has_page_text(page))
            .collect();
        if !missing.is_empty() {
            self.give_page_text(doc, &missing);
        }
    }

    /// Ensures the listed 0-based pages have their text maps loaded into the core.
    pub fn ensure_page_text(&mut self, doc: &DocSession, pages: &[usize]) {
        let count = self.page_count();
        let mut missing: Vec<usize> = pages
            .iter()
            .copied()
            .filter(|&page| page < count && !self.viewer.has_page_text(page))
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if !missing.is_empty() {
            self.give_page_text(doc, &missing);
        }
    }

    /// Ensures every page in the document has its text map loaded into the core (used before
    /// whole-document operations such as full-document viewer search).
    pub fn ensure_all_page_text(&mut self, doc: &DocSession) {
        let missing: Vec<usize> = (0..self.page_count())
            .filter(|&page| !self.viewer.has_page_text(page))
            .collect();
        if !missing.is_empty() {
            self.give_page_text(doc, &missing);
        }
    }

    /// Ensures the pages that `motion` may step onto have their text maps loaded before
    /// [`Viewport::move_caret`].
    pub fn ensure_caret_text(&mut self, doc: &DocSession, motion: CaretMove) {
        let count = self.page_count();
        if count == 0 {
            return;
        }
        let mut pages = self.viewer.near();
        let current = self.viewer.current_page().min(count - 1);
        pages.push(current.saturating_sub(1));
        pages.push(current);
        pages.push((current + 1).min(count - 1));
        match motion {
            CaretMove::StoryStart => pages.push(0),
            CaretMove::StoryEnd => pages.push(count - 1),
            _ => {}
        }
        if let Some((_, focus)) = self.viewer.selection()
            && self.focus_box().is_none()
            && let Some(page) = doc.first_page_of_paragraph(focus.story, focus.at.paragraph)
        {
            pages.push(page.saturating_sub(1));
            pages.push(page);
            pages.push((page + 1).min(count - 1));
        }
        self.ensure_page_text(doc, &pages);
    }

    /// Like [`Viewport::show_focus`], loading the focus paragraph's page and any newly revealed
    /// near pages from `doc` on demand when an earlier edit deferred off-screen page text maps.
    pub fn show_focus_in(&mut self, doc: &DocSession) {
        if let Some((_, focus)) = self.viewer.selection() {
            self.ensure_near_text(doc);
            self.update();
            if self.focus_box().is_none()
                && let Some(page) = doc.first_page_of_paragraph(focus.story, focus.at.paragraph)
            {
                let count = self.page_count();
                let mut pages = vec![page];
                if page + 1 < count {
                    pages.push(page + 1);
                }
                self.ensure_page_text(doc, &pages);
            }
        }
        self.show_focus();
        self.ensure_near_text(doc);
        self.update();
    }

    /// Scrolls the least that shows the focus of the selection, as after a key that moved the
    /// caret or an edit. A focus on a page away from the viewport first scrolls to the page that
    /// holds its paragraph, nearest to the current page.
    pub fn show_focus(&mut self) {
        let Some((_, focus)) = self.viewer.selection() else {
            return;
        };
        self.update();
        if self.focus_box().is_none() {
            let Some(page) = self.page_of_paragraph(focus) else {
                return;
            };
            self.viewer.scroll_to_rect(page, None, ScrollBlock::Start);
            self.update();
        }
        let Some(focus_box) = self.focus_box() else {
            return;
        };
        let Some(point) = self.page_point_at((focus_box.left, focus_box.top)) else {
            return;
        };
        let scale = self.zoom() * PIXELS_PER_POINT;
        let rect = Rect {
            left: point.x,
            top: point.y,
            width: focus_box.width / scale,
            height: focus_box.height / scale,
        };
        self.viewer
            .scroll_to_rect(point.page, Some(rect), ScrollBlock::Nearest);
        self.update();
    }

    /// The caret's box in the viewport, when the selection is a caret on a page near the
    /// viewport.
    #[must_use]
    pub fn caret_box(&self) -> Option<Rect> {
        let frame = self.frame.as_ref()?;
        frame.caret.map(|caret| self.in_viewport(frame, caret))
    }

    /// The caret box in the viewport of `place`, a box of no width as tall as its line, when its
    /// page is near the viewport and the viewer has its text.
    #[must_use]
    pub fn caret_box_at(&self, place: TextPlace) -> Option<Rect> {
        let frame = self.frame.as_ref()?;
        (self.viewer.caret_box(place)).map(|caret| self.in_viewport(frame, caret))
    }

    /// The first line on the screen that `accept` takes a place of: the place under the
    /// viewport's middle column on the first line whose top lies at or below the viewport's top,
    /// with that top in the viewport. The **scroll anchor** and a session's shared view top are
    /// that line.
    #[must_use]
    pub fn first_line(&self, accept: impl Fn(TextPlace) -> bool) -> Option<(TextPlace, f64)> {
        let middle = self.size.0 / 2.0;
        let mut y = 0.0;
        for _ in 0..FIRST_LINE_PROBES {
            if y > self.size.1 {
                break;
            }
            let Some(place) = self.text_place_at((middle, y)) else {
                y += FIRST_LINE_STEP;
                continue;
            };
            let Some(caret) = self.caret_box_at(place) else {
                y += FIRST_LINE_STEP;
                continue;
            };
            if caret.top >= 0.0 && accept(place) {
                return Some((place, caret.top));
            }
            y = (y + FIRST_LINE_STEP).max(caret.bottom() + 1.0);
        }
        None
    }

    /// The boxes in the viewport of the selected text on the pages near the viewport.
    #[must_use]
    pub fn selection_boxes(&self) -> Vec<Rect> {
        self.frame.as_ref().map_or_else(Vec::new, |frame| {
            frame
                .selection
                .iter()
                .map(|&rect| self.in_viewport(frame, rect))
                .collect()
        })
    }

    /// The boxes in the viewport of the text of `range`, one for each line part, on the pages
    /// near the viewport.
    #[must_use]
    pub fn range_boxes(&self, range: TextRange) -> Vec<Rect> {
        self.frame.as_ref().map_or_else(Vec::new, |frame| {
            self.viewer
                .range_boxes(range)
                .into_iter()
                .map(|rect| self.in_viewport(frame, rect))
                .collect()
        })
    }

    /// The box in the viewport of the caret at the selection's focus, a box of no width as tall
    /// as its line, when its page is near the viewport.
    #[must_use]
    pub fn focus_box(&self) -> Option<Rect> {
        let frame = self.frame.as_ref()?;
        let (anchor, focus) = self.viewer.selection()?;
        let caret = frame.caret.or_else(|| {
            let end = usize::from(focus.at >= anchor.at);
            frame.selection_ends.get(end).copied().flatten()
        })?;
        Some(self.in_viewport(frame, caret))
    }

    /// The box in the viewport, on the caret's line, of the hyperlink that holds the selection's
    /// focus: the link of the character after the focus, or else of the character before it,
    /// so that a caret at either end of a link is in it. None when no link holds the focus or its
    /// page is not near the viewport.
    #[must_use]
    pub fn focus_link_box(&self) -> Option<Rect> {
        let caret = self.focus_box()?;
        let middle = caret.top + caret.height / 2.0;
        [caret.left + LINK_PROBE, caret.left - LINK_PROBE]
            .into_iter()
            .find_map(|x| self.link_box_at((x, middle)))
    }

    /// Whether the viewport point `at` lies on the text of a line of a page: not on the desk,
    /// in a page's margins, beside the text of a line or in the blank space under the text.
    #[must_use]
    pub fn over_text(&self, at: (f64, f64)) -> bool {
        self.viewer.over_text(at)
    }

    /// The address outside the document of the innermost hyperlink under the viewport point
    /// `at`; none away from a link and for a link to a bookmark of the document.
    #[must_use]
    pub fn external_link_at(&self, at: (f64, f64)) -> Option<String> {
        match &self.viewer.link_at(at)?.target {
            LinkTarget::External(address) => Some(address.clone()),
            _ => None,
        }
    }

    /// The line of a table's grid in the body nearest to the viewport point `at`, within `reach`
    /// CSS pixels of it, which the pointer can take and drag; none away from the tables.
    #[must_use]
    pub fn table_line_at(&self, at: (f64, f64), reach: f64) -> Option<TableLine> {
        self.viewer.table_line_at(at, reach)
    }

    /// The width of the cell of the body's tables that holds `place`, and the height of its row
    /// by the row's height rule, in points; none away from the tables and before the cell's page
    /// is laid out.
    #[must_use]
    pub fn cell_size(&self, place: TextPlace) -> Option<(f64, Option<f64>)> {
        self.viewer.cell_size(place)
    }

    /// The point of the viewport point `at` in points from the top left corner of page `page`,
    /// also outside the page, when the last frame placed the page near the viewport.
    #[must_use]
    pub fn point_on_page(&self, page: usize, at: (f64, f64)) -> Option<(f64, f64)> {
        let place = self.page_box(page)?;
        let scale = self.frame.as_ref()?.zoom * PIXELS_PER_POINT;
        Some(((at.0 - place.left) / scale, (at.1 - place.top) / scale))
    }

    /// The width and the height of page `page` in points; none for a page that does not exist.
    #[must_use]
    pub fn page_size(&self, page: usize) -> Option<(f64, f64)> {
        self.viewer.page_size(page)
    }

    /// The box in the viewport of the part, on one line, of the innermost hyperlink under the
    /// viewport point `at`.
    fn link_box_at(&self, at: (f64, f64)) -> Option<Rect> {
        let link = self.viewer.link_at(at)?;
        let point = self.page_point_at(at)?;
        let found = self
            .viewer
            .page_links(point.page)
            .into_iter()
            .filter(|shown| &shown.link == link)
            .flat_map(|shown| shown.boxes)
            .find(|found| {
                (found.left..=found.left + found.width).contains(&point.x)
                    && (found.top..=found.top + found.height).contains(&point.y)
            })?;
        let rect = Rect {
            left: found.left,
            top: found.top,
            width: found.width,
            height: found.height,
        };
        self.page_rect_in_viewport(found.page, rect)
    }

    /// The page with a line of the paragraph of `place`, nearest to the current page.
    fn page_of_paragraph(&self, place: TextPlace) -> Option<usize> {
        let current = self.viewer.current_page();
        let mut pages: Vec<usize> = (0..self.page_count()).collect();
        pages.sort_by_key(|&page| page.abs_diff(current));
        pages
            .into_iter()
            .find(|&page| self.viewer.has_paragraph(page, place))
    }

    /// Takes the core's frame: lets go of the drawings that it drops, and queues the drawings
    /// that it asks for, the visible pages first, then the pages beside the caret, then the
    /// nearest. A dropped drawing with no page preview to stand in for it wants its preview at
    /// once, edits or not, so that the page shows when it comes near again. A queued drawing of a
    /// page that is no longer near leaves the queue, and the core then forgets that it asked, so
    /// that it asks again when the page comes near. A change of the zoom or of the device's
    /// pixels starts the next viewport generation, and each drawing that the core keeps at that
    /// generation takes it: a drawing of a page that waits for a drawing at another resolution
    /// keeps its earlier generation.
    pub fn update(&mut self) -> &Frame {
        let frame = self.viewer.frame();
        let scale = (frame.zoom.to_bits(), self.size.2.to_bits());
        if self
            .scale
            .replace(scale)
            .is_some_and(|earlier| earlier != scale)
        {
            self.viewport_generation += 1;
        }
        for &page in &frame.drop {
            if self.drawings.drop_page(page) && !self.previews_wanted.contains(&page) {
                self.previews_wanted.push(page);
            }
        }
        for &request in &frame.draw {
            self.queue(request);
        }
        let waiting = self.waiting.len();
        self.waiting
            .retain(|request| frame.pages.iter().any(|shown| shown.index == request.page));
        if self.waiting.len() != waiting {
            self.viewer.forget_requests();
        }
        let order = DrawOrder::of(&frame, self.size.1);
        self.waiting.sort_by(|a, b| {
            let (a, b) = (order.key(&frame, a.page), order.key(&frame, b.page));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        self.renew_drawings(&frame);
        self.frame.insert(frame)
    }

    /// Gives the drawing of each page of `frame` the viewport generation, unless a drawing of the
    /// page at another resolution waits or is being drawn: the core keeps the drawing at the
    /// zoom and the device's pixels now.
    fn renew_drawings(&mut self, frame: &Frame) {
        let generation = self.viewport_generation;
        for shown in &frame.pages {
            let page = shown.index;
            let Some(dpi) = self
                .drawings
                .drawing(page)
                .filter(|drawing| drawing.identity().viewport_generation != generation)
                .map(PageDrawing::dpi)
            else {
                continue;
            };
            let resolution_waits = self
                .waiting
                .iter()
                .any(|request| request.page == page && request.dpi != dpi)
                || self
                    .lane
                    .task_request(page)
                    .is_some_and(|(request, _)| request.dpi != dpi);
            if !resolution_waits {
                self.drawings.renew(page, generation);
            }
        }
    }

    /// The identity of a drawing of page `page` that starts now, of its layout's version, the
    /// document epoch and the viewport generation; the raster lane gives it its last raster
    /// request.
    fn identity(&self, page: usize) -> Option<FrameIdentity> {
        let version = self.page_versions.get(page)?;
        Some(FrameIdentity {
            document_epoch: self.document_epoch,
            document_revision: version.document_revision,
            layout_revision: version.layout_revision,
            publication_revision: version.publication_revision,
            viewport_generation: self.viewport_generation,
            raster_request_id: 0,
        })
    }

    /// Keeps the start of each raster task of `requests` for the view's stamps.
    fn note_submitted(&mut self, requests: &[RasterRequest]) {
        for request in requests {
            let event = RasterEvent::Submitted {
                page: usize::try_from(request.identity.page_index).unwrap_or(usize::MAX),
                layout_revision: request.identity.page_version,
            };
            if self.raster_events.last() != Some(&event) {
                self.raster_events.push(event);
            }
        }
    }

    /// The raster requests of the next drawings, for the raster worker: while the lane has room,
    /// of the draw request that waits first, or else of the page preview that a page wants
    /// first. A drawing of a draw request starts from the patch of the page's drawing at the
    /// request's resolution when rows of that drawing can stay, and makes the page's preview too
    /// when the page has none and the edits pause. A request of a page that `doc` does not hold
    /// leaves the queue as a page that could not be drawn. While the drawings wait for a scroll
    /// to settle, the lane makes the preview of the nearest waiting page that has neither a
    /// drawing nor a preview, and the requests wait.
    pub fn next_raster_requests(&mut self, doc: &DocSession) -> Vec<RasterRequest> {
        self.ensure_near_text(doc);
        let mut requests = Vec::new();
        while self.lane.has_room() {
            let Some(work) = self.next_work(doc) else {
                break;
            };
            match self.lane.start(work, doc.fonts()) {
                Started::Sent(sent) => requests.extend(sent),
                Started::Ended(end) => self.take_end(end),
            }
        }
        self.note_submitted(&requests);
        work::count(
            Counter::PictureFilesSent,
            requests
                .iter()
                .map(|request| request.image_files.len())
                .sum(),
        );
        requests
    }

    /// Takes `response` of the raster worker, which the UI thread took `take_ms` milliseconds to
    /// read from the worker: the drawing of its page when it was the last that the page's task
    /// waited for. A response of an earlier layout of its page, of an earlier resolution or of
    /// another worker goes unused. A drawing whose files the worker lacked waits again. Returns
    /// whether a task of the lane ended, with its drawing or its error.
    pub fn take_raster_response(&mut self, response: RasterResponse, take_ms: f64) -> bool {
        match self.lane.take(response, take_ms) {
            Taken::Nothing => false,
            Taken::Ended(end) => {
                self.take_end(end);
                true
            }
            Taken::Again { page, request } => {
                self.ask_again(page, request);
                false
            }
        }
    }

    /// The next drawing to make, as [`Viewport::next_raster_requests`] chooses it.
    fn next_work(&mut self, doc: &DocSession) -> Option<PageWork> {
        if self.deferring() {
            let page = self
                .waiting
                .iter()
                .map(|request| request.page)
                .find(|&page| self.lacks_any_image(page))?;
            return self.preview_work(doc, page);
        }
        if let Some(work) = self.next_drawing(doc) {
            return Some(work);
        }
        while let Some(at) = self
            .previews_wanted
            .iter()
            .position(|&page| !self.lane.has_task(page))
        {
            let page = self.previews_wanted.remove(at);
            if !self.drawings.has_preview(page)
                && let Some(work) = self.preview_work(doc, page)
            {
                return Some(work);
            }
        }
        None
    }

    /// Whether `page` has neither a drawing nor a preview, and no task of the lane makes one.
    fn lacks_any_image(&self, page: usize) -> bool {
        self.drawings.drawing(page).is_none()
            && !self.drawings.has_preview(page)
            && !self.lane.has_task(page)
    }

    /// The drawing of the first waiting draw request whose page has no task of the lane.
    fn next_drawing(&mut self, doc: &DocSession) -> Option<PageWork> {
        while let Some(at) = self
            .waiting
            .iter()
            .position(|request| !self.lane.has_task(request.page))
        {
            let request = self.waiting.remove(at);
            let (Some(page), Some(identity)) =
                (doc.engine_page(request.page), self.identity(request.page))
            else {
                self.draw_error = Some(format!("the document has no page {}", request.page + 1));
                continue;
            };
            let patch = self.patch_of(request, page, doc.fonts());
            return Some(PageWork {
                index: request.page,
                identity,
                page: Arc::new(page.clone()),
                drawing: Some((request, patch)),
                preview: !self.editing && !self.drawings.has_preview(request.page),
            });
        }
        None
    }

    /// The page preview of page `index` of `doc` alone, when `doc` holds the page.
    fn preview_work(&self, doc: &DocSession, index: usize) -> Option<PageWork> {
        let (Some(page), Some(identity)) = (doc.engine_page(index), self.identity(index)) else {
            return None;
        };
        Some(PageWork {
            index,
            identity,
            page: Arc::new(page.clone()),
            drawing: None,
            preview: true,
        })
    }

    /// Draws at once, on the calling thread, the patches of the pages that the core asks to
    /// draw again, for each page whose drawing has the request's resolution, while the regions
    /// of the patches fit in the frame budget together ([`FrameBudget`]): the view calls it
    /// after the edit's layout, so that the frame of the edit shows its text with the caret.
    /// They go through the raster requests and responses of the viewport's own raster lane and
    /// worker's engine on the UI thread, so that their pixels are the raster worker's. The other
    /// requests wait for the raster worker. Returns the number of patches drawn.
    pub fn draw_changed_bands(&mut self, doc: &DocSession) -> usize {
        if !self.in_frame_drawing {
            return 0;
        }
        let mut budget = FrameBudget::default();
        let mut drawn = 0;
        let mut index = 0;
        while let Some(&request) = self.waiting.get(index) {
            let Some(work) = self.band_work(doc, request, &mut budget) else {
                index += 1;
                continue;
            };
            self.waiting.remove(index);
            self.lane.stop(request.page);
            self.draw_in_frame(work, doc.fonts());
            drawn += 1;
        }
        drawn
    }

    /// The drawing of `request` from the patch of its page's drawing, when the regions that the
    /// patch draws fit in what `budget` has left of the frame, which then takes their cost.
    fn band_work(
        &mut self,
        doc: &DocSession,
        request: DrawRequest,
        budget: &mut FrameBudget,
    ) -> Option<PageWork> {
        let page = doc.engine_page(request.page)?;
        let identity = self.identity(request.page)?;
        let patch = self.patch_of(request, page, doc.fonts())?;
        let plan = patch.plan(request.dpi).ok()?;
        if !budget.take(&plan) {
            return None;
        }
        Some(PageWork {
            index: request.page,
            identity,
            page: Arc::new(page.clone()),
            drawing: Some((request, Some(patch))),
            preview: false,
        })
    }

    /// Draws `work` at once with the in-frame lane's engine, whose glyphs are faces of `fonts`.
    fn draw_in_frame(&mut self, work: PageWork, fonts: &FontDb) {
        let requests = match self.in_frame.0.start(work, fonts) {
            Started::Sent(requests) => requests,
            Started::Ended(end) => return self.take_end(end),
        };
        self.note_submitted(&requests);
        let (lane, engine) = &mut self.in_frame;
        let start = Instant::now();
        let clock = move || Instant::now().duration_since(start);
        let mut taken = Vec::new();
        for request in requests {
            let response = engine.execute(request, &clock);
            taken.push(lane.take(response, 0.0));
        }
        for taken in taken {
            match taken {
                Taken::Nothing => {}
                Taken::Ended(end) => self.take_end(end),
                Taken::Again { page, request } => self.ask_again(page, request),
            }
        }
    }

    /// The patch of the drawing of the page of `request`, which is `page` now, when the drawing
    /// has the request's resolution: the band that the layouts since the drawing changed, when
    /// they changed only a band, or else the redraw plan that keeps the rows of the drawing that
    /// `page` keeps, with the glyphs of `fonts`; none when no row can stay.
    fn patch_of(&mut self, request: DrawRequest, page: &Page, fonts: &FontDb) -> Option<Patch> {
        let drawing = self
            .drawings
            .drawing(request.page)
            .filter(|drawing| drawing.dpi() == request.dpi)?;
        match self.unshown.get(request.page).copied().flatten()? {
            PageChange::Band { top, bottom } => {
                Some(Patch::band(drawing.strips().clone(), top, bottom))
            }
            PageChange::Whole => {
                let size = f_office_raster::page_size(page, request.dpi).ok()?;
                if f_office_raster::page_size(drawing.page(), request.dpi).ok()? != size {
                    return None;
                }
                let plan = shift::plan(
                    (drawing.page(), page),
                    (request.dpi, size.1),
                    fonts,
                    &mut self.glyph_boxes,
                )?;
                Some(Patch::planned(drawing.strips().clone(), plan))
            }
        }
    }

    /// Takes the end of a task of the raster lane, when it drew its page's last layout of the
    /// document epoch. A drawing of another layout revision of its page, or of an earlier
    /// document, goes unused: the layout that changed the page made the core forget its
    /// drawing, and the core asks again.
    fn take_end(&mut self, end: TaskEnd) {
        self.last_draw_ms = end.timing.raster_ms;
        if end.drawn.is_ok() {
            keep_draw_timing(&mut self.draw_timings, end.timing);
        }
        if end.identity.document_epoch != self.document_epoch
            || self
                .page_versions
                .get(end.page)
                .map(|version| version.layout_revision)
                != Some(end.identity.layout_revision)
        {
            return;
        }
        match end.drawn {
            Ok(drawn) => {
                let dpi = drawn.drawing_dpi();
                self.drawings.take(end.page, drawn, end.identity);
                if dpi.is_some() {
                    self.raster_events.push(RasterEvent::Drawn {
                        page: end.page,
                        identity: end.identity,
                        raster_ms: end.timing.raster_ms,
                    });
                }
                if let Some(dpi) = dpi {
                    if let Some(unshown) = self.unshown.get_mut(end.page) {
                        *unshown = None;
                    }
                    self.viewer.drawn(end.page, dpi);
                }
            }
            Err(err) => self.draw_error = Some(format!("{err:#}")),
        }
    }

    /// Asks again for the drawing of `page` that `request` asked for, first, unless a later
    /// request of the page waits; or for its page preview alone when `request` is none.
    fn ask_again(&mut self, page: usize, request: Option<DrawRequest>) {
        match request {
            Some(request) if !self.waiting.iter().any(|waiting| waiting.page == page) => {
                self.waiting.insert(0, request);
            }
            Some(_) => {}
            None if !self.previews_wanted.contains(&page) => self.previews_wanted.insert(0, page),
            None => {}
        }
    }

    /// Whether a draw request waits or the raster worker draws one.
    #[must_use]
    pub fn is_drawing(&self) -> bool {
        self.lane.is_drawing() || !self.waiting.is_empty()
    }

    /// The raster tasks that wait for the raster worker, and the bytes of the pixels that it
    /// owes them.
    #[must_use]
    pub fn raster_owed(&self) -> (usize, u64) {
        self.lane.owed()
    }

    /// The drawings of the pages.
    #[must_use]
    pub const fn drawings(&self) -> &PageDrawings {
        &self.drawings
    }

    /// The drawings of the pages, to make the page ink of the marks and to take the images that
    /// the viewport no longer shows.
    pub const fn drawings_mut(&mut self) -> &mut PageDrawings {
        &mut self.drawings
    }

    /// Whether the last layout that the viewport took changed a page near the viewport in the
    /// last frame, so that the window must draw again to show it; true before the first frame.
    #[must_use]
    pub fn changed_a_page_near(&self) -> bool {
        let Some(frame) = self.frame.as_ref() else {
            return true;
        };
        frame
            .pages
            .iter()
            .any(|shown| self.last_changed.binary_search(&shown.index).is_ok())
    }

    /// The last page that meets the viewport in the last frame: the last page near the
    /// viewport whose top lies above the viewport's bottom; none before the first frame.
    #[must_use]
    pub fn last_visible_page(&self) -> Option<usize> {
        let frame = self.frame.as_ref()?;
        let pad = if self.paper_only {
            f_office_docs::GAP
        } else {
            0.0
        };
        let bottom = frame.scroll.1 + self.size.1 + pad;
        frame
            .pages
            .iter()
            .filter(|shown| shown.place.top < bottom)
            .map(|shown| shown.index)
            .max()
    }

    /// The box of page `page` relative to the viewport's top left corner, in CSS pixels, when
    /// the last frame placed it near the viewport.
    #[must_use]
    pub fn page_box(&self, page: usize) -> Option<Rect> {
        let frame = self.frame.as_ref()?;
        let shown = frame.pages.iter().find(|shown| shown.index == page)?;
        Some(self.in_viewport(frame, shown.place))
    }

    /// The box in the viewport that the drawing of page `page` takes, when the last frame
    /// placed the page near the viewport and the page has a drawing: from the page's top left
    /// corner, at the drawing's own resolution ([`PageDrawing::place`]).
    #[must_use]
    pub fn drawing_box(&self, page: usize) -> Option<Rect> {
        let zoom = self.frame.as_ref()?.zoom;
        Some(
            self.drawings
                .drawing(page)?
                .place(self.page_box(page)?, zoom),
        )
    }

    /// What shows page `page` in the last frame: the strips of its drawing in their box, or
    /// else its page preview.
    #[must_use]
    pub fn page_image(&self, page: usize) -> Option<PageImage> {
        if let Some(drawing) = self.drawings.drawing(page) {
            return Some(PageImage::Drawing {
                strips: drawing.strips().clone(),
                place: self.drawing_box(page)?,
            });
        }
        Some(PageImage::Preview(self.drawings.preview(page)?.clone()))
    }

    /// The page point under the viewport point `at`: on the page near the viewport that holds
    /// it, or whose share of the gap holds it, or else on the last page near the viewport.
    #[must_use]
    pub fn page_point_at(&self, at: (f64, f64)) -> Option<PagePoint> {
        let frame = self.frame.as_ref()?;
        let shown = frame
            .pages
            .iter()
            .find(|shown| {
                let place = self.in_viewport(frame, shown.place);
                place.bottom() + f_office_docs::GAP * PAGE_GAP_SHARE >= at.1
            })
            .or_else(|| frame.pages.last())?;
        let place = self.in_viewport(frame, shown.place);
        let scale = frame.zoom * PIXELS_PER_POINT;
        Some(PagePoint {
            page: shown.index,
            x: (at.0 - place.left) / scale,
            y: (at.1 - place.top) / scale,
        })
    }

    /// The box in the viewport of `rect`, given in points from the top left corner of page
    /// `page`, when the last frame placed the page near the viewport.
    #[must_use]
    pub fn page_rect_in_viewport(&self, page: usize, rect: Rect) -> Option<Rect> {
        let place = self.page_box(page)?;
        let scale = self.frame.as_ref()?.zoom * PIXELS_PER_POINT;
        Some(Rect {
            left: place.left + rect.left * scale,
            top: place.top + rect.top * scale,
            width: rect.width * scale,
            height: rect.height * scale,
        })
    }

    /// Queues `request`, in place of a queued request of its page, unless the raster worker
    /// draws that drawing of the page's layout revision now. The worker's drawing of the
    /// page at another resolution, as before a zoom, stops.
    fn queue(&mut self, request: DrawRequest) {
        if let Some((drawing, layout_revision)) = self.lane.task_request(request.page) {
            if drawing == request
                && self
                    .page_versions
                    .get(request.page)
                    .map(|version| version.layout_revision)
                    == Some(layout_revision)
            {
                return;
            }
            self.lane.stop(request.page);
        }
        match self
            .waiting
            .iter_mut()
            .find(|waiting| waiting.page == request.page)
        {
            Some(waiting) => *waiting = request,
            None => self.waiting.push(request),
        }
    }

    /// Synchronizes the running stories (`Body`, `Footnotes`, `Endnotes`). After a
    /// [`StorySync::BodySplice`], it splices the paragraphs that the layouts took and every
    /// paragraph of a running story that has a line on a changed page, since a layout can change
    /// the text of a paragraph that the edit did not touch, such as a field that shows a page
    /// number. Otherwise it refreshes the running stories whole, after which the pages' text
    /// maps come again from the same layout. Returns the number of running-story paragraphs
    /// pushed into the viewer core.
    fn sync_running_stories(
        &mut self,
        doc: &DocSession,
        story_sync: StorySync,
        changed: &[usize],
    ) -> usize {
        let spliced = match story_sync {
            StorySync::Unchanged => return 0,
            StorySync::BodySplice { taken, removed } => {
                self.splice_body_paragraphs(doc, taken, removed, changed)
            }
            StorySync::Full => None,
        };
        if let Some(given) = spliced {
            return given;
        }
        // The stories read whole number their paragraphs as this layout does, and the text maps
        // of the pages that it did not change may number them as an earlier layout did, such as
        // the cached pages after paragraphs that an edit added: the viewport gives the text maps
        // again from this layout, the near pages' at once.
        self.viewer.forget_page_text();
        self.give_running_stories(doc)
    }

    /// Splices the paragraphs `taken` of the layout's body text in place of the `removed`
    /// paragraphs that the viewer holds from `taken.start`, with the paragraphs of the running
    /// stories that have a line on the pages `changed` ([`Self::story_splices`]); a change of
    /// the number of paragraphs is one of the body's top level. Returns the number of
    /// paragraphs that it gave, or none, and changes nothing, when the layout's text lacks one
    /// of the paragraphs or a splice would not give the layout's paragraph count.
    fn splice_body_paragraphs(
        &mut self,
        doc: &DocSession,
        taken: Range<usize>,
        removed: usize,
        changed: &[usize],
    ) -> Option<usize> {
        let (total, _) = doc.story_paragraphs_on(TextStory::Body, &[]);
        let held = self.viewer.story_paragraph_count(TextStory::Body);
        if held.saturating_add(taken.len()) != total.saturating_add(removed) {
            return None;
        }
        let paragraphs = doc.story_paragraphs_in(TextStory::Body, taken.clone());
        if paragraphs.len() != taken.len() {
            return None;
        }
        let splices = self.story_splices(doc, (taken, removed), paragraphs, changed)?;
        let mut given = 0;
        for splice in splices {
            given += splice.paragraphs.len();
            if !self
                .viewer
                .splice_story_text(splice.story, splice.replaced, splice.paragraphs, &[])
            {
                return None;
            }
        }
        Some(given)
    }

    /// The splices of the running stories after a layout: for the body, its paragraphs from the
    /// first through the last that the edit touched (`edited`: their indices in the layout's
    /// text, and the number of paragraphs that they replace) or that have a line on the pages
    /// `changed`; for each story of notes, its paragraphs on those pages. None when the layout's
    /// text lacks a paragraph of a range, or a story of notes would change its number of
    /// paragraphs, which a splice cannot follow.
    fn story_splices(
        &self,
        doc: &DocSession,
        (edited, removed): (Range<usize>, usize),
        matched: Vec<StoryParagraph>,
        changed: &[usize],
    ) -> Option<Vec<StorySplice>> {
        let (_, on) = doc.story_paragraphs_on(TextStory::Body, changed);
        let taken = on.map_or(edited.clone(), |on| {
            on.start.min(edited.start)..on.end.max(edited.end)
        });
        let paragraphs = if taken == edited {
            matched
        } else {
            doc.story_paragraphs_in(TextStory::Body, taken.clone())
        };
        if paragraphs.len() != taken.len() {
            return None;
        }
        // The viewer's paragraphs after the edited ones are those of the layout less the change
        // of the number of paragraphs.
        let replaced = taken.start..taken.end - edited.len() + removed;
        let mut splices = vec![StorySplice {
            story: TextStory::Body,
            replaced,
            paragraphs,
        }];
        if doc.has_notes() {
            for story in [TextStory::Footnotes, TextStory::Endnotes] {
                let (total, on) = doc.story_paragraphs_on(story, changed);
                if total != self.viewer.story_paragraph_count(story) {
                    return None;
                }
                let Some(on) = on else {
                    continue;
                };
                let paragraphs = doc.story_paragraphs_in(story, on.clone());
                if paragraphs.len() != on.len() {
                    return None;
                }
                splices.push(StorySplice {
                    story,
                    replaced: on,
                    paragraphs,
                });
            }
        }
        Some(splices)
    }

    /// Gives the core every running story whose text exists or needs clearing, returning how many
    /// paragraphs were pushed.
    fn give_running_stories(&mut self, doc: &DocSession) -> usize {
        let body = doc.story_text(TextStory::Body);
        let mut total = body.len();
        self.viewer.set_story_text(TextStory::Body, body);
        for story in [TextStory::Footnotes, TextStory::Endnotes] {
            if doc.has_story(story) || self.viewer.story_paragraph_count(story) > 0 {
                let paras = doc.story_text(story);
                total += paras.len();
                self.viewer.set_story_text(story, paras);
            }
        }
        total
    }

    /// Gives the core page text maps immediately only for near pages and the edit's local page
    /// neighborhood; any remaining off-screen invalidated pages load lazily when scrolled into
    /// view or navigated to. Returns the number of page text maps updated immediately.
    fn give_immediate_page_text(&mut self, doc: &DocSession, changed: &[usize]) -> usize {
        const EAGER_PAGE_LIMIT: usize = 4;
        let count = self.page_count();
        if count == 0 {
            return 0;
        }
        let mut wanted: Vec<usize> = self
            .viewer
            .near()
            .into_iter()
            .filter(|&page| page < count && !self.viewer.has_page_text(page))
            .collect();
        if changed.len() <= EAGER_PAGE_LIMIT {
            wanted.extend(
                changed
                    .iter()
                    .copied()
                    .filter(|&page| page < count && !self.viewer.has_page_text(page)),
            );
        } else if let Some(&first) = changed.first() {
            for page in [first.saturating_sub(1), first, (first + 1).min(count - 1)] {
                if !self.viewer.has_page_text(page) {
                    wanted.push(page);
                }
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
        let synced = wanted.len();
        if !wanted.is_empty() {
            self.give_page_text(doc, &wanted);
        }
        synced
    }

    /// Gives the core the text map of each page in `pages` together with the text of any
    /// page-local stories (header, footer, frames, and text boxes) appearing on them.
    fn give_page_text(&mut self, doc: &DocSession, pages: &[usize]) {
        if pages.is_empty() {
            return;
        }
        let maps = doc.text_maps(pages);
        let mut stories = Vec::new();
        for lines in &maps {
            for story in own_stories(lines) {
                if !stories.contains(&story) {
                    stories.push(story);
                }
            }
        }
        for story in stories {
            self.viewer.set_story_text(story, doc.story_text(story));
        }
        for (&page, lines) in pages.iter().zip(&maps) {
            self.viewer.set_page_text(page, lines);
        }
    }
    /// `rect` of the scroll area of `frame`, moved to the viewport's coordinates.
    fn in_viewport(&self, frame: &Frame, rect: Rect) -> Rect {
        let inset = if self.paper_only {
            f_office_docs::GAP
        } else {
            0.0
        };
        Rect {
            left: rect.left - frame.scroll.0 - inset,
            top: rect.top - frame.scroll.1 - inset,
            ..rect
        }
    }
}

/// The order in which the pages of a frame are drawn: the pages that the viewport shows, then
/// the caret's page and the pages beside it, then the others, each group nearest to the
/// viewport's middle first.
struct DrawOrder {
    /// The top and the bottom of the viewport, heights of the scroll area.
    shown: (f64, f64),
    /// The page of the caret.
    caret: Option<usize>,
}

impl DrawOrder {
    /// The order of `frame`, whose viewport is `height` CSS pixels tall.
    fn of(frame: &Frame, height: f64) -> Self {
        let top = frame.scroll.1;
        let caret = frame.caret.and_then(|caret| {
            let middle = caret.top + caret.height / 2.0;
            frame
                .pages
                .iter()
                .find(|shown| (shown.place.top..=shown.place.bottom()).contains(&middle))
                .map(|shown| shown.index)
        });
        Self {
            shown: (top, top + height),
            caret,
        }
    }

    /// The key of page `page` of `frame`: its group, and how far its middle lies from the
    /// viewport's middle. A page that the frame does not place comes last.
    fn key(&self, frame: &Frame, page: usize) -> (u8, f64) {
        let Some(shown) = frame.pages.iter().find(|shown| shown.index == page) else {
            return (u8::MAX, f64::INFINITY);
        };
        let (top, bottom) = self.shown;
        let middle = f64::midpoint(top, bottom);
        let distance = (shown.place.top + shown.place.height / 2.0 - middle).abs();
        let group = if shown.place.bottom() > top && shown.place.top < bottom {
            0
        } else if self.caret.is_some_and(|caret| caret.abs_diff(page) <= 1) {
            1
        } else {
            2
        };
        (group, distance)
    }
}

/// The stories of `lines` that lie on their page alone, each once, in the order of their first
/// line.
fn own_stories(lines: &[TextLine]) -> Vec<TextStory> {
    let mut stories = Vec::new();
    for line in lines {
        if !TextStory::RUNNING.contains(&line.story) && !stories.contains(&line.story) {
            stories.push(line.story);
        }
    }
    stories
}
