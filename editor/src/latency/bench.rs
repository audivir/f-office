//! The benchmark hooks of the editor's latency, only in a build with the feature `bench`: the
//! faults that the controlled browser runs put into the raster worker's answers to prove their
//! measurement, the memory that the editor holds, its live heap, and the input ledger's full
//! report as JSON for the runs, which `latency_report`, `latency_reset` and
//! `inject_raster_faults` give the page.

use std::alloc::System;
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;

use stats_alloc::{INSTRUMENTED_SYSTEM, Stats, StatsAlloc};

use super::{Disposition, FrameIdentity, InputLedger, InputRecord, LedgerReport};
use crate::viewport::RetainedImages;

/// The allocator of a build with the feature `bench`: the system's, which counts the bytes of
/// each allocation, so that the report gives the live heap. The module's linear memory only
/// grows, also for a moment's peak, while the live heap falls when the editor frees what it held.
#[global_allocator]
static HEAP: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

/// What the editor's heap holds now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeapFigures {
    /// The bytes of the allocations that are not freed.
    pub live_bytes: u64,
    /// The allocations that are not freed.
    pub live_allocations: u64,
}

impl HeapFigures {
    /// The figures of the allocator's counts `stats`: what it allocated less what it freed. The
    /// allocator adds what a reallocation grows to what it allocated, and what one shrinks to what
    /// it freed, so that its total of reallocations counts no byte again. Each count is a running
    /// total of the width of an address, which wraps around in a long run of a 32-bit module, and
    /// so the differences are taken around the wrap: what is live at once fits in an address.
    fn of(stats: Stats) -> Self {
        let bytes = stats.bytes_allocated.wrapping_sub(stats.bytes_deallocated);
        let allocations = stats.allocations.wrapping_sub(stats.deallocations);
        Self {
            live_bytes: u64::try_from(bytes).unwrap_or(u64::MAX),
            live_allocations: u64::try_from(allocations).unwrap_or(u64::MAX),
        }
    }
}

/// What the editor's heap holds now.
#[must_use]
pub fn heap() -> HeapFigures {
    HeapFigures::of(HEAP.stats())
}

/// The faults of the raster worker's answers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RasterFaults {
    /// How late each answer reaches the viewport, in milliseconds; 0 for no delay.
    pub delay_ms: f64,
    /// Whether no answer reaches the viewport.
    pub suppress: bool,
    /// Whether the viewport draws no changed band in the frame of its edit, so that every
    /// drawing waits for the raster worker and its faults.
    pub no_in_frame_drawing: bool,
}

/// The memory that the editor holds for its pages and its document besides the ledger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryFigures {
    /// The images of the drawings, the page previews and the page ink.
    pub images: RetainedImages,
    /// The raster tasks that wait for the worker.
    pub raster_tasks: usize,
    /// The bytes of the pixels that the worker owes them.
    pub raster_owed_bytes: u64,
    /// The entries that the document's undo history keeps, done and undone.
    pub undo_entries: usize,
    /// The bytes that those entries keep, by the estimate that the history's byte limit limits.
    pub undo_retained_bytes: usize,
}

thread_local! {
    static FAULTS: Cell<RasterFaults> = Cell::new(RasterFaults::default());
    static LEDGER: RefCell<Option<Rc<RefCell<InputLedger>>>> = const { RefCell::new(None) };
    static MEMORY: Cell<MemoryFigures> = Cell::new(MemoryFigures::default());
}

/// The faults of the raster worker's answers now.
#[must_use]
pub fn raster_faults() -> RasterFaults {
    FAULTS.get()
}

/// Puts `faults` into the raster worker's answers from now on.
pub fn set_raster_faults(faults: RasterFaults) {
    FAULTS.set(faults);
}

/// Keeps the editor view's ledger for the reports.
pub fn keep_ledger(ledger: &Rc<RefCell<InputLedger>>) {
    LEDGER.set(Some(ledger.clone()));
}

/// Keeps the memory figures of the last frame for the reports.
pub fn keep_memory(figures: MemoryFigures) {
    MEMORY.set(figures);
}

/// The kept ledger's report at `now`, and the memory figures of the last frame.
#[must_use]
pub fn kept_report(now: f64) -> (LedgerReport, MemoryFigures) {
    let report = LEDGER.with_borrow(|ledger| {
        ledger
            .as_ref()
            .map(|ledger| ledger.borrow_mut().report(now))
    });
    (report.unwrap_or_default(), MEMORY.get())
}

/// Forgets every input of the kept ledger.
pub fn clear_kept_ledger() {
    LEDGER.with_borrow(|ledger| {
        if let Some(ledger) = ledger {
            ledger.borrow_mut().clear();
        }
    });
}

/// The ledger's `report`, the memory figures `memory` and the heap figures `heap` as JSON, with
/// the bytes of the module's linear memory `linear_memory_bytes` when the page knows them. Each
/// time is in milliseconds, and a missing one is `null`.
#[must_use]
pub fn report_json(
    report: &LedgerReport,
    memory: MemoryFigures,
    heap: HeapFigures,
    linear_memory_bytes: Option<f64>,
) -> String {
    let mut json = String::from("{\"counts\":{");
    for (index, disposition) in Disposition::ALL.into_iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        let _ = write!(
            json,
            "\"{}\":{}",
            disposition.name(),
            report.summary.count(disposition)
        );
    }
    let _ = write!(
        json,
        "}},\"waiting\":{},\"shown\":{},\"coalescingRate\":{},\"unpresented\":{},\
         \"records\":[",
        report.summary.waiting,
        report.summary.shown,
        number(Some(report.summary.coalescing_rate)),
        report.summary.unpresented
    );
    for (index, record) in report.records.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        record_json(&mut json, record);
    }
    let images = memory.images;
    let _ = write!(
        json,
        "],\"memory\":{{\"linearMemoryBytes\":{},\"liveHeapBytes\":{},\"liveAllocations\":{},\
         \"drawings\":{},\"drawingImages\":{},\
         \"drawingBytes\":{},\"previews\":{},\"previewBytes\":{},\"inks\":{},\"inkBytes\":{},\
         \"retiredImages\":{},\"rasterTasks\":{},\"rasterOwedBytes\":{},\"undoEntries\":{},\
         \"undoRetainedBytes\":{}}}}}",
        number(linear_memory_bytes),
        heap.live_bytes,
        heap.live_allocations,
        images.drawings,
        images.drawing_images,
        images.drawing_bytes,
        images.previews,
        images.preview_bytes,
        images.inks,
        images.ink_bytes,
        images.retired,
        memory.raster_tasks,
        memory.raster_owed_bytes,
        memory.undo_entries,
        memory.undo_retained_bytes,
    );
    json
}

/// Writes `record` as a JSON object to `json`.
fn record_json(json: &mut String, record: &InputRecord) {
    let stamps = record.stamps;
    let _ = write!(
        json,
        "{{\"id\":{},\"source\":{},\"command\":{},\"disposition\":{},\"inputAt\":{},\
         \"handlerAt\":{},\"commandAt\":{},\"layoutReadyAt\":{},\"rasterSubmittedAt\":{},\
         \"rasterReadyAt\":{},\"canvasUpdatedAt\":{},\"presentationOpportunityAt\":{},\
         \"inputToCanvasUpdateMs\":{},\"inputToVisibleFrameMs\":{},\"workerRasterMs\":{},\
         \"changedPages\":{},\"presentedBy\":{}}}",
        record.id,
        text(Some(record.source)),
        text(record.command.as_deref()),
        text(record.disposition.map(Disposition::name)),
        number(Some(stamps.input_at)),
        number(Some(stamps.handler_at)),
        number(stamps.command_at),
        number(stamps.layout_ready_at),
        number(stamps.raster_submitted_at),
        number(stamps.raster_ready_at),
        number(stamps.canvas_updated_at),
        number(stamps.presentation_opportunity_at),
        number(record.input_to_canvas_update_ms()),
        number(record.input_to_visible_frame_ms()),
        number(record.worker_raster_ms),
        record.required.len(),
        record
            .presented_by
            .map_or_else(|| "null".to_owned(), identity_json),
    );
}

/// `identity` as a JSON object.
fn identity_json(identity: FrameIdentity) -> String {
    format!(
        "{{\"documentEpoch\":{},\"documentRevision\":{},\"layoutRevision\":{},\
         \"publicationRevision\":{},\"viewportGeneration\":{},\"rasterRequestId\":{}}}",
        identity.document_epoch,
        identity.document_revision,
        identity.layout_revision,
        identity.publication_revision,
        identity.viewport_generation,
        identity.raster_request_id
    )
}

/// `value` as a JSON number, or `null` when it is missing or not finite.
fn number(value: Option<f64>) -> String {
    value
        .filter(|value| value.is_finite())
        .map_or_else(|| "null".to_owned(), |value| format!("{value}"))
}

/// `value` as a JSON string, or `null`. The names that the ledger keeps are letters and digits,
/// so only a quote and a backslash need escaping.
fn text(value: Option<&str>) -> String {
    value.map_or_else(
        || "null".to_owned(),
        |value| format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")),
    )
}

/// The page's hooks of the benchmark runs.
#[cfg(target_family = "wasm")]
mod exports {
    use js_sys::Reflect;
    use wasm_bindgen::prelude::*;

    use super::{
        RasterFaults, clear_kept_ledger, heap, kept_report, report_json, set_raster_faults,
    };
    use crate::latency::now_ms;

    /// The input ledger's report and the editor's memory as JSON. The live heap is read before
    /// the report is made, so that it leaves out the report's own allocations.
    #[wasm_bindgen]
    #[must_use]
    pub fn latency_report() -> String {
        let heap = heap();
        let (report, memory) = kept_report(now_ms());
        let linear = Reflect::get(&wasm_bindgen::memory(), &"buffer".into())
            .and_then(|buffer| Reflect::get(&buffer, &"byteLength".into()))
            .ok()
            .and_then(|bytes| bytes.as_f64());
        report_json(&report, memory, heap, linear)
    }

    /// Forgets every input of the ledger, as before the first.
    #[wasm_bindgen]
    pub fn latency_reset() {
        clear_kept_ledger();
    }

    /// Puts faults into the raster worker's answers from now on: each answer `delay_ms`
    /// milliseconds late, or none with `suppress`; with `in_frame_drawing` false the viewport
    /// draws no changed band in the frame of its edit.
    #[wasm_bindgen]
    pub fn inject_raster_faults(delay_ms: f64, suppress: bool, in_frame_drawing: bool) {
        set_raster_faults(RasterFaults {
            delay_ms: delay_ms.max(0.0),
            suppress,
            no_in_frame_drawing: !in_frame_drawing,
        });
    }
}

#[cfg(test)]
mod tests {
    use stats_alloc::Stats;

    use super::{HeapFigures, MemoryFigures, heap, report_json};
    use crate::contract::{EditorCommand, EditorSession};
    use crate::latency::{CanvasFrame, InputLedger, Publication};

    #[test]
    fn the_live_heap_is_what_was_allocated_less_what_was_freed() {
        let stats = Stats {
            allocations: 10,
            deallocations: 4,
            reallocations: 3,
            bytes_allocated: 1_000,
            bytes_deallocated: 300,
            bytes_reallocated: -50,
        };
        let figures = HeapFigures::of(stats);
        assert_eq!(figures.live_bytes, 700);
        assert_eq!(figures.live_allocations, 6);
        // The totals of allocations and frees already hold what reallocations grew and shrank.
        let grown = HeapFigures::of(Stats {
            bytes_reallocated: 50,
            ..stats
        });
        assert_eq!(grown.live_bytes, 700);
        // Totals of which those of the allocations wrapped around and those of the frees not
        // yet: 100 bytes and 1 allocation past the wrap, 50 bytes and 2 frees short of it.
        let wrapped = HeapFigures::of(Stats {
            allocations: 1,
            deallocations: usize::MAX - 1,
            bytes_allocated: 100,
            bytes_deallocated: usize::MAX - 49,
            ..stats
        });
        assert_eq!(wrapped.live_bytes, 150);
        assert_eq!(wrapped.live_allocations, 3);
    }

    #[test]
    fn the_allocator_counts_a_live_allocation_and_its_growth_once_until_it_is_freed() {
        // Larger than what the other tests of the process can allocate or free meanwhile.
        const BYTES: usize = 256 << 20;
        const HALF: u64 = (BYTES as u64) / 2;
        let before = heap().live_bytes;
        let mut block = std::hint::black_box(Vec::<u8>::with_capacity(BYTES));
        let held = heap().live_bytes;
        assert!(held >= before + HALF, "{before} then {held}");
        // A reallocation that doubles the block adds its growth, BYTES, once.
        block.reserve_exact(2 * BYTES);
        let grown = heap().live_bytes;
        assert!(
            grown >= held + HALF && grown <= held + 3 * HALF,
            "{held} then {grown}"
        );
        drop(block);
        let after = heap().live_bytes;
        assert!(after + 3 * HALF <= grown, "{grown} then {after}");
    }

    #[test]
    fn the_report_names_each_disposition_time_and_memory_figure() {
        let mut session = EditorSession::blank().expect("a blank document");
        session
            .dispatch(EditorCommand::InsertText("a".to_owned()))
            .expect("the edit");
        let mut ledger = InputLedger::default();
        ledger.begin("keydown", 10.0, 11.0);
        ledger.command(12.0, &EditorCommand::InsertText("secret".to_owned()));
        ledger.changed(session.source().version());
        let layout = Publication {
            document_epoch: 0,
            layout_revision: 1,
            pages: Vec::new(),
        };
        ledger.published(13.0, &layout, session.source().version());
        ledger.canvas_updated(20.0, &CanvasFrame::default());
        ledger.presented(36.0);
        let memory = MemoryFigures {
            undo_entries: session.source().history_entry_count(),
            undo_retained_bytes: session.source().retained_history_bytes(),
            ..MemoryFigures::default()
        };
        assert!(memory.undo_entries > 0 && memory.undo_retained_bytes > 0);
        let heap = HeapFigures {
            live_bytes: 4_096,
            live_allocations: 12,
        };
        let json = report_json(&ledger.report(40.0), memory, heap, Some(65_536.0));
        for field in [
            "\"liveHeapBytes\":4096",
            "\"liveAllocations\":12",
            "\"presented-individually\":1",
            "\"timed-out\":0",
            "\"source\":\"keydown\"",
            "\"command\":\"InsertText\"",
            "\"inputToCanvasUpdateMs\":10",
            "\"inputToVisibleFrameMs\":26",
            "\"rasterReadyAt\":null",
            "\"linearMemoryBytes\":65536",
        ] {
            assert!(json.contains(field), "{field} in {json}");
        }
        for field in [
            format!("\"undoEntries\":{}", memory.undo_entries),
            format!("\"undoRetainedBytes\":{}", memory.undo_retained_bytes),
        ] {
            assert!(json.contains(&field), "{field} in {json}");
        }
        assert!(!json.contains("secret"), "{json}");
    }
}
