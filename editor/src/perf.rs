//! The timings of the edits and of the drawings of the pages, which the editor keeps so that a
//! test, or the page of the editor in a browser, reads where the time of an edit goes: the
//! layout of the edit, how each page that it changed was drawn and how long that took, and the
//! writing of the file. Keeping them costs a few numbers for each layout and each drawing.

use std::collections::VecDeque;

use f_office_docx::{FastPathBailout, ReflowReason};

use crate::latency::LedgerSummary;

/// The most drawings whose timings the viewport keeps; the oldest goes first.
pub const DRAW_TIMINGS_KEPT: usize = 32;

/// How a drawing drew its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawMode {
    /// The band that the layouts changed, drawn into a copy of the page's earlier drawing.
    Band,
    /// The rows of the page's earlier drawing that the new layout keeps, in place or moved up or
    /// down by whole rows, with the other rows drawn again ([`crate::viewport::RedrawPlan`]).
    ShiftBlit,
    /// The whole page.
    Whole,
    /// The page preview alone.
    Preview,
}

impl DrawMode {
    /// The mode's name in the timings that the page of the editor reads.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Band => "band",
            Self::ShiftBlit => "shiftBlit",
            Self::Whole => "whole",
            Self::Preview => "preview",
        }
    }
}

/// Where the pixels of a drawing were drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawPlace {
    /// On the UI thread, at once in the frame of its edit: the few rows that an edit changed.
    InFrame,
    /// On the raster worker's thread of the desktop.
    Thread,
    /// In the raster worker of the browser, a Web Worker.
    WebWorker,
    /// On the UI thread, between frames, where the browser started no Web Worker.
    UiThread,
}

impl DrawPlace {
    /// The place's name in the timings that the page of the editor reads.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::InFrame => "inFrame",
            Self::Thread => "thread",
            Self::WebWorker => "webWorker",
            Self::UiThread => "uiThread",
        }
    }

    /// Whether a drawing at this place holds up the UI thread: then a scroll of the wheel or the
    /// touchpad puts off the drawings until it settles.
    #[must_use]
    pub const fn on_ui_thread(self) -> bool {
        matches!(self, Self::InFrame | Self::UiThread)
    }
}

/// The timing of the last layout of the display document, after an edit or the opening.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditTiming {
    /// How long the layout took, in milliseconds.
    pub layout_ms: f64,
    /// Whether the layout laid out the changed paragraph alone, its height unchanged.
    pub fast_path: bool,
    /// Why the changed paragraph did not take the fast path, when the layout tried it.
    pub fast_path_bailout: Option<FastPathBailout>,
    /// Why the layout laid out pages again past the changed paragraph.
    pub reflow_reason: Option<ReflowReason>,
    /// The pages that the layout laid out before it found the pages after them as they were.
    pub converged_after_pages: Option<usize>,
    /// The pages that the layout laid out again.
    pub reflowed_pages: usize,
    /// The pages that the layout changed.
    pub changed_pages: usize,
    /// The pages of the document after the layout.
    pub total_pages: usize,
}

/// The timing of one drawing of a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawTiming {
    /// The page, counted from 0.
    pub page: usize,
    /// How the page was drawn.
    pub mode: DrawMode,
    /// The resolution of the drawing in device pixels per inch.
    pub dpi: u32,
    /// How long the raster worker took for the drawing's requests in milliseconds: the loading
    /// of their files and the drawing of their pixels.
    pub raster_ms: f64,
    /// How long the drawing took from its first request to its image in milliseconds: the wait
    /// for the worker, the drawing and the time of the UI thread.
    pub wait_ms: f64,
    /// How long the UI thread took for the drawing in milliseconds: reading the worker's answers
    /// and making the images of the regions and the strips.
    pub take_ms: f64,
    /// The raster requests of regions of rows that the drawing sent, besides its page preview.
    pub regions: u32,
    /// The rows of pixels that the rasterizer drew, which GPUI uploads as new images.
    pub drawn_rows: u32,
    /// The rows of pixels that come from the page's earlier drawing, in place or moved, as crops
    /// of its strips, with no copy and no upload.
    pub kept_rows: u32,
    /// How many rows the moved rows of the earlier drawing moved down, negative for up.
    pub shift_rows: i64,
    /// Where the pixels were drawn.
    pub place: DrawPlace,
}

/// The timing of the synchronization step between the edit session and the viewport core
/// (`Viewport::sync`): outline computation and running-story / page text-map updates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SyncTiming {
    /// How long `DocSession::outline()` took, in milliseconds.
    pub outline_ms: f64,
    /// Total time spent pushing text into the viewer core (`give_text`), in milliseconds.
    pub give_text_ms: f64,
    /// Subset of `give_text_ms` spent building and installing running stories, in milliseconds.
    pub story_text_ms: f64,
    /// Subset of `give_text_ms` spent building and installing page text maps, in milliseconds.
    pub page_text_ms: f64,
    /// Number of pages whose text maps or layout versions were synchronized.
    pub changed_pages: usize,
    /// Number of running-story paragraphs synchronized into the viewer core.
    pub story_paragraphs: usize,
}

impl SyncTiming {
    /// Total time spent in the synchronization step (`outline_ms + give_text_ms`), in milliseconds.
    #[must_use]
    pub fn total_ms(&self) -> f64 {
        self.outline_ms + self.give_text_ms
    }
}

/// Per-frame breakdown of one interactive edit from command dispatch to rendered page image,
/// matching the Astra Phase 1–4 telemetry schema.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameBreakdown {
    /// Command dispatch in `EditorSession` (excluding display-document layout), in milliseconds.
    pub dispatch_ms: f64,
    /// Incremental or full layout in `EditableLayoutEngine`, in milliseconds.
    pub layout_ms: f64,
    /// Heading outline construction (`DocSession::outline()`), in milliseconds.
    pub outline_ms: f64,
    /// Story text and page text-map synchronization into `Viewer` (`give_text`), in milliseconds.
    pub give_text_ms: f64,
    /// Redraw/patch planning (the plan of the rows that a drawing keeps and the dirty band), in
    /// milliseconds.
    pub patch_plan_ms: f64,
    /// Rasterization time inside `f-office-raster` (`render_region` / `render_page`), in ms.
    pub raster_ms: f64,
    /// Converting rasterized RGBA pixels into a GPUI `RenderImage` (BGRA swap + allocation), in ms.
    pub image_create_ms: f64,
    /// Pixel bytes of the earlier drawings that the new drawings show as crops of their strips,
    /// in place or moved, with no copy and no upload.
    pub bytes_kept: usize,
    /// Pixel bytes newly rasterized by `f-office-raster`, which GPUI uploads as new strip images.
    pub bytes_drawn: usize,
}

impl FrameBreakdown {
    /// Extracts the synchronization portion (`outline_ms`, `give_text_ms`) as a [`SyncTiming`].
    #[must_use]
    pub const fn sync_timing(&self) -> SyncTiming {
        SyncTiming {
            outline_ms: self.outline_ms,
            give_text_ms: self.give_text_ms,
            story_text_ms: 0.0,
            page_text_ms: 0.0,
            changed_pages: 0,
            story_paragraphs: 0,
        }
    }

    /// Populates `outline_ms` and `give_text_ms` from a [`SyncTiming`] measurement.
    #[must_use]
    pub const fn with_sync(mut self, sync: SyncTiming) -> Self {
        self.outline_ms = sync.outline_ms;
        self.give_text_ms = sync.give_text_ms;
        self
    }

    /// Sum of all recorded stage timings in this frame breakdown, in milliseconds.
    #[must_use]
    pub fn total_ms(&self) -> f64 {
        self.dispatch_ms
            + self.layout_ms
            + self.outline_ms
            + self.give_text_ms
            + self.patch_plan_ms
            + self.raster_ms
            + self.image_create_ms
    }
}

/// Summary quantiles (`p50`, `p95`, `p99`, `max`, `mean`) over a non-empty latency sample series.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LatencyQuantiles {
    /// Number of samples aggregated.
    pub samples: usize,
    /// Median (50th percentile), in milliseconds.
    pub p50_ms: f64,
    /// 95th percentile, in milliseconds.
    pub p95_ms: f64,
    /// 99th percentile, in milliseconds.
    pub p99_ms: f64,
    /// Maximum sample, in milliseconds.
    pub max_ms: f64,
    /// Arithmetic mean, in milliseconds.
    pub mean_ms: f64,
}

impl LatencyQuantiles {
    /// Computes quantiles over `samples` (milliseconds). Returns zeroes when `samples` is empty.
    #[must_use]
    pub fn from_samples(samples: &[f64]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |share: f64| -> f64 {
            let idx = ((sorted.len() - 1) as f64 * share).round() as usize;
            sorted.get(idx).copied().unwrap_or(0.0)
        };
        let sum: f64 = sorted.iter().sum();
        Self {
            samples: sorted.len(),
            p50_ms: at(0.50),
            p95_ms: at(0.95),
            p99_ms: at(0.99),
            max_ms: sorted.last().copied().unwrap_or(0.0),
            mean_ms: sum / sorted.len() as f64,
        }
    }
}

/// The timings that the editor keeps: of the last layout, of the last writing of the file, and
/// of the last drawings, the newest last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerfStats {
    /// The last layout of the display document.
    pub last_edit: Option<EditTiming>,
    /// How long the last writing of the document's file took, in milliseconds.
    pub last_serialize_ms: Option<f64>,
    /// The last [`DRAW_TIMINGS_KEPT`] drawings, the newest last.
    pub draws: VecDeque<DrawTiming>,
    /// Where the raster worker draws the pages.
    pub raster_place: Option<DrawPlace>,
    /// How long the raster worker took to start; none until it started.
    pub raster_start: Option<RasterStart>,
    /// The input ledger's counts, with the last input that a frame showed.
    pub latency: LedgerSummary,
}

/// How long the browser's raster worker took to start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterStart {
    /// From the view's making of the worker to the UI thread's reading of its first message, in
    /// milliseconds: the worker's loading, and the UI thread's earlier work at the start.
    pub ms: f64,
    /// The worker's own loading of the editor's WebAssembly module and its engine, in
    /// milliseconds.
    pub load_ms: f64,
}

impl PerfStats {
    /// The number of the kept drawings that drew their page in `mode`.
    #[must_use]
    pub fn count(&self, mode: DrawMode) -> usize {
        self.draws.iter().filter(|draw| draw.mode == mode).count()
    }
}

/// Keeps `timing` among the timings `kept`, letting the oldest go past [`DRAW_TIMINGS_KEPT`].
pub fn keep_draw_timing(kept: &mut VecDeque<DrawTiming>, timing: DrawTiming) {
    if kept.len() == DRAW_TIMINGS_KEPT {
        kept.pop_front();
    }
    kept.push_back(timing);
}

#[cfg(test)]
mod tests {
    use super::{
        DRAW_TIMINGS_KEPT, DrawMode, DrawPlace, DrawTiming, FrameBreakdown, LatencyQuantiles,
        PerfStats, SyncTiming, keep_draw_timing,
    };

    fn timing(page: usize, mode: DrawMode) -> DrawTiming {
        DrawTiming {
            page,
            mode,
            dpi: 192,
            raster_ms: 1.0,
            wait_ms: 2.0,
            take_ms: 0.5,
            regions: 1,
            drawn_rows: 10,
            kept_rows: 0,
            shift_rows: 0,
            place: DrawPlace::Thread,
        }
    }

    #[test]
    fn the_oldest_timing_goes_past_the_limit_and_modes_count() {
        let mut stats = PerfStats::default();
        for page in 0..=DRAW_TIMINGS_KEPT {
            let mode = if page % 2 == 0 {
                DrawMode::Whole
            } else {
                DrawMode::ShiftBlit
            };
            keep_draw_timing(&mut stats.draws, timing(page, mode));
        }
        assert_eq!(stats.draws.len(), DRAW_TIMINGS_KEPT);
        assert_eq!(stats.draws.front().map(|draw| draw.page), Some(1));
        assert_eq!(
            stats.draws.back().map(|draw| draw.page),
            Some(DRAW_TIMINGS_KEPT)
        );
        assert_eq!(stats.count(DrawMode::ShiftBlit), DRAW_TIMINGS_KEPT / 2);
        assert_eq!(DrawMode::ShiftBlit.name(), "shiftBlit");
        assert_eq!(DrawPlace::WebWorker.name(), "webWorker");
        assert!(DrawPlace::UiThread.on_ui_thread() && !DrawPlace::Thread.on_ui_thread());
    }

    #[test]
    fn frame_breakdown_sync_timing_and_quantiles_aggregate_cleanly() {
        let sync = SyncTiming {
            outline_ms: 1.5,
            give_text_ms: 4.25,
            story_text_ms: 3.0,
            page_text_ms: 1.25,
            changed_pages: 2,
            story_paragraphs: 1_550,
        };
        assert!((sync.total_ms() - 5.75).abs() < 1e-9);

        let frame = FrameBreakdown {
            dispatch_ms: 0.4,
            layout_ms: 2.1,
            patch_plan_ms: 0.6,
            raster_ms: 3.2,
            image_create_ms: 0.9,
            bytes_kept: 13_578_240,
            bytes_drawn: 208_896,
            ..FrameBreakdown::default()
        }
        .with_sync(sync);
        assert!((frame.total_ms() - 12.95).abs() < 1e-9);
        assert!((frame.sync_timing().total_ms() - 5.75).abs() < 1e-9);

        let empty = LatencyQuantiles::from_samples(&[]);
        assert_eq!(empty.samples, 0);
        assert_eq!(empty.p95_ms, 0.0);

        let q = LatencyQuantiles::from_samples(&[10.0, 2.0, 4.0, 8.0, 6.0]);
        assert_eq!(q.samples, 5);
        assert_eq!(q.p50_ms, 6.0);
        assert_eq!(q.p95_ms, 10.0);
        assert_eq!(q.p99_ms, 10.0);
        assert_eq!(q.max_ms, 10.0);
        assert_eq!(q.mean_ms, 6.0);
    }
}
