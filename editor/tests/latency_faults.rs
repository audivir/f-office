//! The fault tests of the input ledger: the measurement of the editor's latencies must see each
//! fault that a test puts into the raster worker, before any number of it is trusted. Each test
//! runs the view's steps on its own thread with a clock of its own: the input's handler, the
//! command, the layout and the changed bands drawn at once, a frame at each 1/60 s that starts
//! the raster requests and updates the canvas, and the presentation opportunity of the frame after.
//! A scripted raster worker answers the requests late, keeps them until the test lets them go, in
//! an order of the test's choice, or never.
//!
//! 1. A delay of 250 ms of each drawing is in every typing latency and fails the typing budget.
//! 2. A drawing of layout revision 12 that comes after that of revision 13 completes no
//!    measurement and never reaches the canvas.
//! 3. The caret moves at once while the drawing of the typed text waits: the input waits too.
//! 4. A drawing of the zoom before completes no measurement after the zoom changed.
//! 5. Five edits before the first drawing returns are each accounted for, from their own input.
//! 6. An undo before the drawing of its edit returns never shows the edit.
//! 7. A drawing that never returns fails the scenario with a timeout.

#![cfg(not(target_family = "wasm"))]

use std::time::Duration;

use f_office_docx::blank::{BlankDocument, PageSize};
use f_office_editor::contract::{Affinity, EditPosition, EditorCommand, Selection, Zoom};
use f_office_editor::doc::{DocSession, load_native_system_fonts};
use f_office_editor::latency::{
    CanvasFrame, CanvasPage, Disposition, FrameIdentity, InputLedger, InputRecord,
    LEDGER_TIMEOUT_MS, LedgerReport,
};
use f_office_editor::perf::LatencyQuantiles;
use f_office_editor::viewport::Viewport;
use f_office_opc::{Limits, write_new_package};
use f_office_raster::{RasterRequest, RasterResponse, RasterWorkerEngine};

/// The interval of the display's frames in milliseconds: 60 frames a second.
const FRAME_MS: f64 = 1_000.0 / 60.0;

/// The editor's latency budgets, which the controlled browser runs check too.
const BUDGETS: &str = include_str!("perf-budgets.tsv");

/// The time of the first input of each test, in milliseconds, after the pages are drawn.
const START: f64 = 1_000.0;

/// The rounding of the sums of the test's clock, in milliseconds.
const ROUNDING_MS: f64 = 1e-6;

/// The budget of `metric` at `statistic`, such as `p95`, in milliseconds.
fn budget(metric: &str, statistic: &str) -> f64 {
    BUDGETS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| {
            let mut columns = line.split('\t');
            let named = columns.next() == Some(metric) && columns.next() == Some(statistic);
            named.then(|| columns.next()?.parse().ok()).flatten()
        })
        .unwrap_or_else(|| panic!("the budgets have {metric} at {statistic}"))
}

/// Checks the latencies `samples` from typing to the visible frame against the typing budget, and
/// says which statistics are over it.
fn typing_budget(samples: &[f64]) -> Result<(), String> {
    let quantiles = LatencyQuantiles::from_samples(samples);
    let over: Vec<String> = [("p50", quantiles.p50_ms), ("p95", quantiles.p95_ms)]
        .into_iter()
        .filter_map(|(statistic, value)| {
            let limit = budget("typing-to-visible-frame", statistic);
            (value > limit).then(|| format!("{statistic} {value:.1} ms is over {limit} ms"))
        })
        .collect();
    if over.is_empty() {
        Ok(())
    } else {
        Err(over.join(", "))
    }
}

/// The verdict of a scenario on its ledger's report: an input that timed out or still waits
/// fails it, by name.
fn scenario_verdict(report: &LedgerReport) -> Result<(), String> {
    let timed_out = report.summary.count(Disposition::TimedOut);
    if timed_out > 0 {
        return Err(format!(
            "{timed_out} inputs {} after {LEDGER_TIMEOUT_MS} ms without a frame that shows them",
            Disposition::TimedOut.name()
        ));
    }
    if report.summary.waiting + report.summary.shown > 0 {
        return Err(format!(
            "{} inputs wait for a frame that shows them",
            report.summary.waiting + report.summary.shown
        ));
    }
    Ok(())
}

/// What the scripted raster worker does with the response of each request that it takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    /// It answers each request after this many milliseconds.
    Delay(f64),
    /// It keeps each response until the test lets it go.
    Hold,
    /// It never answers.
    Suppress,
}

/// A response of the scripted raster worker, with the time when it is due and the layout
/// revision of the page's layout that it draws.
struct Answer {
    due: f64,
    layout_revision: u64,
    response: RasterResponse,
}

/// The raster worker of a test: one engine that draws each request when it comes, and answers as
/// its fault says.
struct Worker {
    engine: RasterWorkerEngine,
    fault: Fault,
    /// The answers that are due at their time.
    due: Vec<Answer>,
    /// The answers that wait for the test, in the order of their requests.
    held: Vec<Answer>,
}

impl Worker {
    /// Draws `requests`, which the viewport sent at `at`, and keeps their answers.
    fn take(&mut self, at: f64, requests: Vec<RasterRequest>) {
        for request in requests {
            let layout_revision = request.identity.page_version;
            let response = self.engine.execute(request, &|| Duration::ZERO);
            match self.fault {
                Fault::Delay(delay) => self.due.push(Answer {
                    due: at + delay,
                    layout_revision,
                    response,
                }),
                Fault::Hold => self.held.push(Answer {
                    due: f64::INFINITY,
                    layout_revision,
                    response,
                }),
                Fault::Suppress => {}
            }
        }
    }

    /// Makes the held answers that `which` chooses due at `at`, in the order of their requests.
    fn release(&mut self, at: f64, which: impl Fn(&Answer) -> bool) -> usize {
        let (chosen, held): (Vec<Answer>, Vec<Answer>) =
            std::mem::take(&mut self.held).into_iter().partition(which);
        self.held = held;
        let count = chosen.len();
        self.due.extend(
            chosen
                .into_iter()
                .map(|answer| Answer { due: at, ..answer }),
        );
        count
    }

    /// The time of the next answer that is due.
    fn next_due(&self) -> Option<f64> {
        self.due
            .iter()
            .map(|answer| answer.due)
            .min_by(f64::total_cmp)
    }

    /// The answers that are due at `at` or before, the earliest first, in the order of their
    /// requests.
    fn take_due(&mut self, at: f64) -> Vec<Answer> {
        let (mut ready, due): (Vec<Answer>, Vec<Answer>) = std::mem::take(&mut self.due)
            .into_iter()
            .partition(|answer| answer.due <= at);
        self.due = due;
        ready.sort_by(|a, b| a.due.total_cmp(&b.due));
        ready
    }
}

/// The view's steps on a test's clock: an edit session, its viewport, the input ledger, the
/// scripted raster worker and the frames that the canvas showed.
struct Rig {
    doc: DocSession,
    viewport: Viewport,
    ledger: InputLedger,
    worker: Worker,
    /// The time now, in milliseconds.
    now: f64,
    /// The time of the next frame.
    next_frame: f64,
    /// Each canvas update, with its time.
    frames: Vec<(f64, CanvasFrame)>,
}

impl Rig {
    /// A document of ten lines in its viewport of 1280 by 800 CSS pixels at 2 device pixels
    /// each, its pages drawn, the caret at the start of its first line, and the changed bands of
    /// the edits drawn by the raster worker alone, which the faults reach.
    fn open() -> Self {
        let (fonts, face_count) = load_native_system_fonts();
        let mut doc = DocSession::open_docx_bytes(fonts, face_count, &document(), None)
            .expect("the file opens");
        let mut viewport = Viewport::open(&mut doc);
        viewport.resize(1_280.0, 800.0, 2.0);
        viewport.update();
        viewport.set_in_frame_drawing(false);
        let mut rig = Self {
            doc,
            viewport,
            ledger: InputLedger::default(),
            worker: Worker {
                engine: RasterWorkerEngine::new(),
                fault: Fault::Delay(0.0),
                due: Vec::new(),
                held: Vec::new(),
            },
            now: 0.0,
            next_frame: FRAME_MS,
            frames: Vec::new(),
        };
        rig.draw_all();
        let first = rig
            .doc
            .source()
            .paragraphs()
            .into_iter()
            .next()
            .expect("a paragraph");
        rig.doc
            .dispatch(EditorCommand::SetSelection(Selection::caret(
                EditPosition::new(first, 0, Affinity::After),
            )))
            .expect("the caret moves");
        rig.selection_to_core();
        rig
    }

    /// Draws every page that the viewport asks for, before the test's inputs.
    fn draw_all(&mut self) {
        for _ in 0..32 {
            let requests = self.viewport.next_raster_requests(&self.doc);
            if requests.is_empty() {
                break;
            }
            for request in requests {
                let response = self.worker.engine.execute(request, &|| Duration::ZERO);
                self.viewport.take_raster_response(response, 0.0);
            }
            assert_eq!(self.viewport.draw_error(), None, "the page is drawn");
            drop(self.viewport.drawings_mut().take_retired());
            self.viewport.update();
        }
        drop(self.viewport.take_raster_events());
    }

    /// Gives the viewer core the session's selection, as the view does after a command.
    fn selection_to_core(&mut self) {
        let selection = self.doc.session().selection();
        let places = self
            .doc
            .text_place_of(selection.anchor)
            .zip(self.doc.text_place_of(selection.focus));
        self.viewport.set_selection(places);
    }

    /// Runs the frames and the answers of the raster worker until `at`, in their order; an
    /// answer due at the time of a frame comes first.
    fn run_until(&mut self, at: f64) {
        loop {
            match self.worker.next_due() {
                Some(due) if due <= self.next_frame && due <= at => self.answer(due),
                _ if self.next_frame <= at => self.frame(),
                _ => break,
            }
        }
        self.now = at;
    }

    /// Gives the viewport the answers due at `at`.
    fn answer(&mut self, at: f64) {
        self.now = at;
        for answer in self.worker.take_due(at) {
            self.viewport.take_raster_response(answer.response, 0.0);
        }
        self.take_raster_events();
    }

    /// A frame of the view: the presentation opportunity of the canvas update before, the core's
    /// frame, the next raster requests, and the canvas update.
    fn frame(&mut self) {
        let at = self.next_frame;
        self.next_frame += FRAME_MS;
        self.now = at;
        self.ledger.presented(at);
        self.viewport.update();
        let requests = self.viewport.next_raster_requests(&self.doc);
        self.worker.take(at, requests);
        self.take_raster_events();
        drop(self.viewport.drawings_mut().take_retired());
        let frame = self.viewport.canvas_frame();
        self.ledger.canvas_updated(at, &frame);
        self.frames.push((at, frame));
    }

    /// Gives the ledger what the raster lanes did, at the time now.
    fn take_raster_events(&mut self) {
        let events = self.viewport.take_raster_events();
        self.ledger.raster(self.now, &events);
    }

    /// Runs `command` as the input of an event of the type `source` at `at`, as the view runs
    /// it, and returns the input's number.
    fn input(&mut self, at: f64, source: &'static str, command: EditorCommand) -> u64 {
        self.run_until(at);
        let id = self.ledger.begin(source, at, at);
        let before = self.doc.source().version();
        self.ledger.command(at, &command);
        self.doc.dispatch(command).expect("the command runs");
        let after = self.doc.source().version();
        if after != before {
            self.ledger.changed(after);
        }
        if self.viewport.sync(&mut self.doc) {
            self.viewport.draw_changed_bands(&self.doc);
            self.ledger
                .published(at, &self.viewport.publication(), after);
        }
        self.selection_to_core();
        self.take_raster_events();
        id
    }

    /// Types `text` at `at`.
    fn type_text(&mut self, at: f64, text: &str) -> u64 {
        self.input(at, "keydown", EditorCommand::InsertText(text.to_owned()))
    }

    /// Zooms to `zoom` with the wheel at `at`.
    fn zoom(&mut self, at: f64, zoom: f64) -> u64 {
        self.run_until(at);
        let id = self.ledger.begin("wheel", at, at);
        self.viewport.set_zoom(Zoom::Fixed(zoom), None);
        self.viewport.ensure_near_text(&self.doc);
        self.take_raster_events();
        id
    }

    /// The ledger's report now.
    fn report(&mut self) -> LedgerReport {
        self.ledger.report(self.now)
    }

    /// The identity of each drawing of page `page` that a canvas update showed, in their order.
    fn shown_drawings(&self, page: usize) -> Vec<FrameIdentity> {
        self.frames
            .iter()
            .filter_map(|(_, frame)| drawing_of(frame, page))
            .collect()
    }
}

/// The identity of the drawing of page `page` that `frame` shows.
fn drawing_of(frame: &CanvasFrame, page: usize) -> Option<FrameIdentity> {
    frame.pages.iter().find_map(|&(shown, image)| match image {
        CanvasPage::Drawing(identity) if shown == page => Some(identity),
        _ => None,
    })
}

/// The record of the input `id` in `report`.
fn record(report: &LedgerReport, id: u64) -> &InputRecord {
    report
        .records
        .iter()
        .find(|record| record.id == id)
        .expect("the ledger keeps the input")
}

/// A US Letter document of ten lines of 11 pt Liberation Sans.
fn document() -> Vec<u8> {
    let mut blank = BlankDocument::default();
    blank.page = PageSize::Letter;
    let body: String = (0..10)
        .map(|line| {
            format!(
                r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Liberation Sans" w:hAnsi="Liberation Sans"/><w:sz w:val="22"/></w:rPr><w:t>Line {line:02} of the fault tests.</w:t></w:r></w:p>"#
            )
        })
        .collect();
    let parts: Vec<(&str, String)> = blank
        .parts()
        .expect("the blank document's parts")
        .into_iter()
        .map(|(name, xml)| match name {
            "word/document.xml" => (name, xml.replacen("<w:p/>", &body, 1)),
            _ => (name, xml),
        })
        .collect();
    let parts: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_bytes()))
        .collect();
    write_new_package(&parts, &Limits::default()).expect("a DOCX file")
}

/// The latency from typing to the visible frame of `count` keys, one each 400 ms, which the raster
/// worker draws after `fault`, or which the viewport draws at once in the frame of the edit when
/// `fault` is none. Each key is presented in a frame of its own.
fn typing_latencies(fault: Option<Fault>, count: u32) -> Vec<f64> {
    let mut rig = Rig::open();
    rig.viewport.set_in_frame_drawing(fault.is_none());
    rig.worker.fault = fault.unwrap_or(Fault::Delay(0.0));
    let keys: Vec<u64> = (0..count)
        .map(|key| rig.type_text(START + 5.0 + 400.0 * f64::from(key), "x"))
        .collect();
    rig.run_until(START + 400.0 * f64::from(count) + 500.0);
    let report = rig.report();
    keys.iter()
        .map(|&id| {
            let record = record(&report, id);
            assert_eq!(
                record.disposition,
                Some(Disposition::PresentedIndividually),
                "{record:?}"
            );
            if let Some(Fault::Delay(delay)) = fault {
                let (submitted, ready) = (
                    record.stamps.raster_submitted_at.expect("a raster task"),
                    record.stamps.raster_ready_at.expect("a drawing"),
                );
                assert!(
                    ready - submitted >= delay - ROUNDING_MS,
                    "the stamps hold the delay: {record:?}"
                );
            }
            record
                .input_to_visible_frame_ms()
                .expect("a presentation opportunity")
        })
        .collect()
}

#[test]
fn a_raster_delay_of_250_ms_is_in_every_typing_latency_and_fails_the_typing_budget() {
    let control = typing_latencies(None, 12);
    assert!(
        control.iter().all(|&latency| latency < 50.0),
        "without the delay each key shows within 50 ms: {control:?}"
    );
    let delayed = typing_latencies(Some(Fault::Delay(250.0)), 12);
    assert!(
        delayed.iter().all(|&latency| latency >= 250.0),
        "each latency holds the delay: {delayed:?}"
    );
    let failed = typing_budget(&delayed).expect_err("the delay fails the typing budget");
    assert!(failed.contains("p50") && failed.contains("p95"), "{failed}");
}

#[test]
fn a_drawing_of_layout_revision_12_after_revision_13_completes_nothing_and_never_shows() {
    let mut rig = Rig::open();
    let mut at = START;
    for _ in 0..11 {
        rig.type_text(at, "a");
        at += 100.0;
    }
    rig.run_until(at);
    assert_eq!(rig.viewport.layout_revision(), 11);
    rig.worker.fault = Fault::Hold;
    let twelve = rig.type_text(at, "b");
    rig.run_until(at + 20.0);
    let thirteen = rig.type_text(at + 25.0, "c");
    rig.run_until(at + 45.0);
    let held: Vec<u64> = rig
        .worker
        .held
        .iter()
        .map(|answer| answer.layout_revision)
        .collect();
    assert!(
        held.contains(&12) && held.contains(&13),
        "the drawings of both layouts wait: {held:?}"
    );
    assert!(
        rig.worker
            .release(at + 50.0, |answer| answer.layout_revision == 13)
            > 0
    );
    rig.run_until(at + 70.0);
    assert!(
        rig.worker
            .release(at + 75.0, |answer| answer.layout_revision == 12)
            > 0
    );
    rig.run_until(at + 150.0);
    let shown: Vec<u64> = rig
        .shown_drawings(0)
        .iter()
        .map(|identity| identity.layout_revision)
        .collect();
    assert!(
        !shown.contains(&12),
        "the canvas never shows layout 12: {shown:?}"
    );
    assert!(
        shown.windows(2).all(|pair| pair[0] <= pair[1]),
        "the canvas never goes back to an earlier layout: {shown:?}"
    );
    assert_eq!(shown.last(), Some(&13));
    let report = rig.report();
    let (twelve, thirteen) = (record(&report, twelve), record(&report, thirteen));
    assert_eq!(
        twelve.disposition,
        Some(Disposition::PresentedCoalesced),
        "{twelve:?}"
    );
    assert_eq!(
        thirteen.disposition,
        Some(Disposition::PresentedIndividually)
    );
    for record in [twelve, thirteen] {
        assert_eq!(
            record.presented_by.map(|identity| identity.layout_revision),
            Some(13),
            "{record:?}"
        );
        assert!(record.stamps.canvas_updated_at > Some(at + 50.0));
    }
}

#[test]
fn the_caret_moves_at_once_while_the_typed_text_waits_for_its_drawing() {
    let mut rig = Rig::open();
    rig.worker.fault = Fault::Delay(100.0);
    let before = rig.viewport.caret_box().expect("a caret");
    let key = rig.type_text(START, "W");
    rig.run_until(START + 2.0 * FRAME_MS);
    let after = rig.viewport.caret_box().expect("a caret");
    assert!(
        after.left > before.left,
        "the frames paint the caret after the new letter at once: {before:?} {after:?}"
    );
    let report = rig.report();
    let waiting = record(&report, key);
    assert_eq!(waiting.disposition, None, "{waiting:?}");
    assert_eq!(waiting.stamps.canvas_updated_at, None);
    assert!(
        rig.frames.iter().rev().take(2).all(|(_, frame)| {
            drawing_of(frame, 0).is_some_and(|identity| identity.layout_revision == 0)
        }),
        "the frames since the key show the page's earlier drawing"
    );
    rig.run_until(START + 250.0);
    let report = rig.report();
    let shown = record(&report, key);
    assert_eq!(
        shown.disposition,
        Some(Disposition::PresentedIndividually),
        "{shown:?}"
    );
    let ready = shown.stamps.raster_ready_at.expect("a drawing");
    assert!(ready >= shown.stamps.raster_submitted_at.expect("a task") + 100.0 - ROUNDING_MS);
    assert!(shown.stamps.canvas_updated_at.expect("a canvas update") >= ready);
    assert!(shown.input_to_visible_frame_ms().expect("a frame") >= 100.0);
}

#[test]
fn a_drawing_of_the_zoom_before_completes_no_measurement() {
    let mut rig = Rig::open();
    rig.worker.fault = Fault::Hold;
    let key = rig.type_text(START, "z");
    rig.run_until(START + 20.0);
    let generation = rig.viewport.viewport_generation();
    // The drawing of the edit comes back, then the wheel zooms in, before the next frame.
    assert!(
        rig.worker
            .release(START + 21.0, |answer| answer.layout_revision == 1)
            > 0
    );
    rig.run_until(START + 22.0);
    let zoom_in = rig.zoom(START + 23.0, 2.0);
    assert_eq!(rig.viewport.viewport_generation(), generation + 1);
    rig.run_until(START + 40.0);
    let (_, frame) = rig.frames.last().expect("a frame");
    let stretched = drawing_of(frame, 0).expect("the drawing of the zoom before, stretched");
    assert_eq!(
        (stretched.layout_revision, stretched.viewport_generation),
        (1, generation)
    );
    let report = rig.report();
    for id in [key, zoom_in] {
        let waiting = record(&report, id);
        assert_eq!(waiting.disposition, None, "{waiting:?}");
    }
    // The drawings at the new zoom complete both.
    rig.worker.fault = Fault::Delay(0.0);
    rig.worker.release(START + 41.0, |_| true);
    rig.run_until(START + 120.0);
    let report = rig.report();
    for id in [key, zoom_in] {
        let shown = record(&report, id);
        assert!(
            shown.disposition.is_some_and(Disposition::presented),
            "{shown:?}"
        );
    }
    assert_eq!(
        record(&report, key)
            .presented_by
            .map(|identity| identity.viewport_generation),
        Some(generation + 1)
    );
    // A drawing at that zoom, still drawn when the wheel zooms out, comes back late.
    rig.worker.fault = Fault::Hold;
    let late = rig.type_text(START + 130.0, "y");
    rig.run_until(START + 150.0);
    let zoom_out = rig.zoom(START + 151.0, 1.0);
    assert_eq!(rig.viewport.viewport_generation(), generation + 2);
    assert!(
        rig.worker
            .release(START + 152.0, |answer| answer.layout_revision == 2)
            > 0
    );
    let frames = rig.frames.len();
    rig.run_until(START + 190.0);
    assert!(
        rig.frames[frames..]
            .iter()
            .all(|(_, frame)| drawing_of(frame, 0)
                .is_some_and(|identity| identity.layout_revision != 2)),
        "the late drawing of the zoom before never shows"
    );
    let report = rig.report();
    for id in [late, zoom_out] {
        let waiting = record(&report, id);
        assert_eq!(waiting.disposition, None, "{waiting:?}");
    }
    rig.worker.fault = Fault::Delay(0.0);
    rig.worker.release(START + 191.0, |_| true);
    rig.run_until(START + 300.0);
    let report = rig.report();
    for id in [late, zoom_out] {
        let shown = record(&report, id);
        assert!(
            shown.disposition.is_some_and(Disposition::presented),
            "{shown:?}"
        );
    }
    assert_eq!(
        record(&report, late)
            .presented_by
            .map(|identity| (identity.layout_revision, identity.viewport_generation)),
        Some((2, generation + 2))
    );
}

#[test]
fn five_edits_before_one_drawing_returns_are_each_accounted_from_their_own_input() {
    let mut rig = Rig::open();
    rig.worker.fault = Fault::Delay(100.0);
    let inputs: Vec<f64> = (0..5).map(|key| START + 8.0 * f64::from(key)).collect();
    let keys: Vec<u64> = inputs.iter().map(|&at| rig.type_text(at, "q")).collect();
    rig.run_until(START + 400.0);
    let report = rig.report();
    let records: Vec<&InputRecord> = keys.iter().map(|&id| record(&report, id)).collect();
    let dispositions: Vec<Option<Disposition>> =
        records.iter().map(|record| record.disposition).collect();
    let coalesced = Some(Disposition::PresentedCoalesced);
    assert_eq!(
        dispositions,
        [
            coalesced,
            coalesced,
            coalesced,
            coalesced,
            Some(Disposition::PresentedIndividually)
        ]
    );
    let canvas = records[4]
        .stamps
        .canvas_updated_at
        .expect("a canvas update");
    for (record, &input) in records.iter().zip(&inputs) {
        assert_eq!(record.stamps.input_at.to_bits(), input.to_bits());
        assert_eq!(record.stamps.canvas_updated_at, Some(canvas));
        assert_eq!(record.input_to_canvas_update_ms(), Some(canvas - input));
    }
    assert_eq!(report.summary.count(Disposition::PresentedIndividually), 1);
    assert_eq!(report.summary.count(Disposition::PresentedCoalesced), 4);
    assert!((report.summary.coalescing_rate - 0.8).abs() < 1e-9);
    assert_eq!((report.summary.unpresented, report.summary.waiting), (0, 0));
}

#[test]
fn an_undo_before_the_drawing_of_its_edit_returns_never_shows_the_edit() {
    let mut rig = Rig::open();
    rig.worker.fault = Fault::Hold;
    let edit = rig.type_text(START, "U");
    rig.run_until(START + 20.0);
    let undo = rig.input(START + 30.0, "keydown", EditorCommand::Undo);
    rig.run_until(START + 50.0);
    assert!(
        rig.worker
            .release(START + 51.0, |answer| answer.layout_revision == 1)
            > 0
    );
    rig.run_until(START + 70.0);
    assert!(
        rig.worker
            .release(START + 71.0, |answer| answer.layout_revision == 2)
            > 0
    );
    rig.run_until(START + 150.0);
    let shown: Vec<u64> = rig
        .shown_drawings(0)
        .iter()
        .map(|identity| identity.layout_revision)
        .collect();
    assert!(
        !shown.contains(&1),
        "the canvas never shows the undone edit: {shown:?}"
    );
    assert_eq!(shown.last(), Some(&2));
    let report = rig.report();
    let (edit, undo) = (record(&report, edit), record(&report, undo));
    assert_eq!(edit.disposition, Some(Disposition::Superseded), "{edit:?}");
    assert_eq!(edit.stamps.canvas_updated_at, None);
    assert_eq!(
        undo.disposition,
        Some(Disposition::PresentedIndividually),
        "{undo:?}"
    );
    assert_eq!(
        undo.presented_by.map(|identity| identity.layout_revision),
        Some(2)
    );
    assert_eq!(
        (
            report.summary.count(Disposition::Superseded),
            report.summary.unpresented
        ),
        (1, 1)
    );
}

#[test]
fn a_drawing_that_never_returns_fails_the_scenario_with_a_timeout() {
    let mut rig = Rig::open();
    rig.worker.fault = Fault::Suppress;
    let key = rig.type_text(START, "T");
    rig.run_until(START + LEDGER_TIMEOUT_MS - 100.0);
    let report = rig.report();
    assert_eq!(record(&report, key).disposition, None);
    let pending = scenario_verdict(&report).expect_err("the input waits");
    assert!(pending.contains("wait"), "{pending}");
    rig.run_until(START + LEDGER_TIMEOUT_MS + 100.0);
    let report = rig.report();
    let timed_out = record(&report, key);
    assert_eq!(
        timed_out.disposition,
        Some(Disposition::TimedOut),
        "{timed_out:?}"
    );
    assert_eq!(timed_out.stamps.canvas_updated_at, None);
    let failed = scenario_verdict(&report).expect_err("the timeout fails the scenario");
    assert!(failed.contains("timed-out"), "{failed}");
}
