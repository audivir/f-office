//! The latency of the editor's inputs ([`InputLedger`]): for each input, from the browser's
//! trusted event, or from its handler where no event gives a time, through its command, its
//! layout and the raster worker's drawing of its pages, to the canvas update that shows what it
//! did and the presentation opportunity after that.
//!
//! Each drawing of a page carries its frame identity ([`FrameIdentity`]) from the layout through
//! the raster worker to the canvas. A canvas update completes the measurement of an input only
//! when every page that the input's layouts changed and that the canvas shows is a drawing of
//! the same document epoch, of the viewport generation of the frame and of the input's layout
//! revision or a later one; and every other drawing that it shows is of the frame's viewport
//! generation, so that a drawing of an earlier zoom, stretched to the new zoom, completes
//! nothing. A drawing of an earlier layout of a page, which the viewport never takes once a
//! later layout changed the page, cannot complete it either.
//!
//! Each input ends with one disposition ([`Disposition`]), so that no input goes unaccounted:
//! presented in a frame of its own or together with later inputs, superseded by an undo or a
//! redo that took its edit back before a frame showed it, cancelled with its document or its
//! composition, or timed out after [`LEDGER_TIMEOUT_MS`] without a frame that shows it.
//!
//! Every time is a reading of the UI thread's monotonic clock in milliseconds ([`now_ms`]), in
//! the browser the clock of its events' time stamps, so that no time of another thread is
//! subtracted from it; the raster worker's own time of a drawing stays apart. The ledger keeps
//! the records of its last [`RECORDS_KEPT`] inputs and the counts of all of them.

use std::collections::VecDeque;
use std::fmt::{self, Write as _};

use f_office_docx::transaction::VersionId;

use crate::contract::EditorCommand;

#[cfg(feature = "bench")]
pub mod bench;
#[cfg(test)]
mod tests;
#[cfg(target_family = "wasm")]
pub mod web;

/// How long an input may wait for a frame that shows it, in milliseconds, before it times out.
pub const LEDGER_TIMEOUT_MS: f64 = 5_000.0;

/// The most records of ended inputs that the ledger keeps; the oldest goes first.
pub const RECORDS_KEPT: usize = 4_096;

/// The source of an input that no event of the browser stamped, such as a call of the page or
/// a timer: its time is its handler's.
pub const HANDLER_SOURCE: &str = "handler";

/// The source of the input of a document that the host opened in place of the document: its
/// time is when the host had the document's bytes, and the canvas update that shows it is the
/// first that shows the viewport's pages drawn from the new document's layout.
pub const OPEN_SOURCE: &str = "open";

/// The identity of a drawing of a page from its layout through the raster worker to the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FrameIdentity {
    /// The opening of the document in the view, which a document that the page loads in place
    /// of the document raises.
    pub document_epoch: u64,
    /// The edit session's revision of the page's layout, which each transaction, undo and redo
    /// raises.
    pub document_revision: u64,
    /// The layout revision of the page's layout.
    pub layout_revision: u64,
    /// The publication revision of the source of the page's layout.
    pub publication_revision: u64,
    /// The viewport generation of the drawing: each change of the zoom or of the device's
    /// pixels raises it.
    pub viewport_generation: u64,
    /// The last raster request of the drawing's raster task.
    pub raster_request_id: u64,
}

/// What a canvas update shows of one page that meets the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasPage {
    /// A drawing of the page, with its identity.
    Drawing(FrameIdentity),
    /// The page preview alone.
    Preview,
    /// No image: the page's paper.
    Blank,
}

/// What a canvas update shows: the document epoch and the viewport generation of its frame, and
/// each page that meets the viewport.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CanvasFrame {
    /// The document epoch of the frame.
    pub document_epoch: u64,
    /// The viewport generation of the frame.
    pub viewport_generation: u64,
    /// Each page that meets the viewport, by its index, with what the canvas shows of it.
    pub pages: Vec<(usize, CanvasPage)>,
}

/// A layout that the viewport took: its document epoch, its layout revision and the pages that
/// it changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Publication {
    /// The document epoch of the layout.
    pub document_epoch: u64,
    /// The layout revision of the layout.
    pub layout_revision: u64,
    /// The pages that the layout changed.
    pub pages: Vec<usize>,
}

/// What the raster lanes of the viewport did, for the ledger's stamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RasterEvent {
    /// A raster task of the page's layout of this layout revision started.
    Submitted {
        /// The page.
        page: usize,
        /// The layout revision of the page's layout that the task draws.
        layout_revision: u64,
    },
    /// The viewport took a drawing of the page.
    Drawn {
        /// The page.
        page: usize,
        /// The identity of the drawing.
        identity: FrameIdentity,
        /// The raster worker's own time of the drawing, in milliseconds.
        raster_ms: f64,
    },
}

/// What a command does to the inputs before it that no frame showed yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandEffect {
    /// Nothing.
    Plain,
    /// An undo or a redo, which may take back their edits.
    Retract,
    /// A composition of the input method, which a cancel takes back.
    Compose,
    /// The cancel of the composition, which takes back the compositions before it.
    CancelComposition,
}

impl CommandEffect {
    /// The effect of `command`.
    #[must_use]
    pub const fn of(command: &EditorCommand) -> Self {
        match command {
            EditorCommand::Undo | EditorCommand::Redo => Self::Retract,
            EditorCommand::ImePreedit { .. } => Self::Compose,
            EditorCommand::ImeCancel => Self::CancelComposition,
            _ => Self::Plain,
        }
    }
}

/// How an input ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Disposition {
    /// The first frame that showed it showed no later input.
    PresentedIndividually,
    /// The first frame that showed it showed later inputs too.
    PresentedCoalesced,
    /// An undo or a redo took its edit back before a frame showed it.
    Superseded,
    /// Its document or its composition went before a frame showed it.
    Cancelled,
    /// No frame showed it within [`LEDGER_TIMEOUT_MS`].
    TimedOut,
}

impl Disposition {
    /// Every disposition, in the order of the ledger's counts.
    pub const ALL: [Self; 5] = [
        Self::PresentedIndividually,
        Self::PresentedCoalesced,
        Self::Superseded,
        Self::Cancelled,
        Self::TimedOut,
    ];

    /// The disposition's name in the ledger's report.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::PresentedIndividually => "presented-individually",
            Self::PresentedCoalesced => "presented-coalesced",
            Self::Superseded => "superseded",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed-out",
        }
    }

    /// Whether a frame showed the input.
    #[must_use]
    pub const fn presented(self) -> bool {
        matches!(self, Self::PresentedIndividually | Self::PresentedCoalesced)
    }

    /// The disposition's place in [`Disposition::ALL`].
    const fn index(self) -> usize {
        match self {
            Self::PresentedIndividually => 0,
            Self::PresentedCoalesced => 1,
            Self::Superseded => 2,
            Self::Cancelled => 3,
            Self::TimedOut => 4,
        }
    }
}

/// The times of an input on the UI thread's monotonic clock, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stamps {
    /// The time stamp of the browser's trusted event, or the handler's time without one.
    pub input_at: f64,
    /// The entry into the editor's handler of the event.
    pub handler_at: f64,
    /// The first command that the input gave the edit session.
    pub command_at: Option<f64>,
    /// The last layout that the input's commands made, which the viewport took.
    pub layout_ready_at: Option<f64>,
    /// The first raster task of a page that the input's layouts changed.
    pub raster_submitted_at: Option<f64>,
    /// The last drawing of such a page that the viewport took before a frame showed the input.
    pub raster_ready_at: Option<f64>,
    /// The canvas update that showed the input.
    pub canvas_updated_at: Option<f64>,
    /// The presentation opportunity after that canvas update, an estimate of when the screen shows
    /// it.
    pub presentation_opportunity_at: Option<f64>,
}

/// One input of the ledger.
#[derive(Clone, Debug, PartialEq)]
pub struct InputRecord {
    /// The input's number, counted from 1.
    pub id: u64,
    /// The type of the browser's event, such as `keydown`, or [`HANDLER_SOURCE`].
    pub source: &'static str,
    /// The name of the first command that the input gave the edit session, such as
    /// `InsertText`; none for an input that gave none, such as a scroll.
    pub command: Option<String>,
    /// What the input's command does to the inputs before it.
    pub effect: CommandEffect,
    /// The input's times.
    pub stamps: Stamps,
    /// The document epoch of the input.
    pub document_epoch: u64,
    /// The source version after the input's command, for an input whose command changed the
    /// document.
    pub version: Option<VersionId>,
    /// Each page that the input's layouts changed, with the layout revision that a drawing of
    /// it must have at least.
    pub required: Vec<(usize, u64)>,
    /// How the input ended, none while it waits.
    pub disposition: Option<Disposition>,
    /// The identity of the newest drawing of a page that the input's layouts changed in the
    /// frame that showed the input.
    pub presented_by: Option<FrameIdentity>,
    /// The raster worker's own time of the last drawing that the viewport took of a page that
    /// the input's layouts changed, before a frame showed the input, in milliseconds.
    pub worker_raster_ms: Option<f64>,
}

impl InputRecord {
    /// From the input to the canvas update that showed it, in milliseconds.
    #[must_use]
    pub fn input_to_canvas_update_ms(&self) -> Option<f64> {
        Some(self.stamps.canvas_updated_at? - self.stamps.input_at)
    }

    /// From the input to the presentation opportunity after the canvas update that showed it, an
    /// estimate of its time to the screen, in milliseconds.
    #[must_use]
    pub fn input_to_visible_frame_ms(&self) -> Option<f64> {
        Some(self.stamps.presentation_opportunity_at? - self.stamps.input_at)
    }

    /// Whether the input's layouts changed pages, which the frame that shows it must show
    /// drawn.
    #[must_use]
    pub fn changed_pages(&self) -> bool {
        !self.required.is_empty()
    }

    /// Whether `frame` shows what the input did.
    fn shown_in(&self, frame: &CanvasFrame) -> bool {
        frame.document_epoch == self.document_epoch
            && frame.pages.iter().all(|&(page, shown)| {
                let least = self
                    .required
                    .iter()
                    .find(|&&(required, _)| required == page)
                    .map(|&(_, revision)| revision);
                match (shown, least) {
                    (CanvasPage::Drawing(identity), Some(least)) => {
                        identity.document_epoch == frame.document_epoch
                            && identity.viewport_generation == frame.viewport_generation
                            && identity.layout_revision >= least
                    }
                    (_, Some(_)) => false,
                    (CanvasPage::Drawing(identity), None) => {
                        identity.viewport_generation == frame.viewport_generation
                    }
                    (CanvasPage::Preview | CanvasPage::Blank, None) => true,
                }
            })
    }

    /// The identity of the newest drawing of a page that the input's layouts changed in
    /// `frame`.
    fn presenter(&self, frame: &CanvasFrame) -> Option<FrameIdentity> {
        frame
            .pages
            .iter()
            .filter(|(page, _)| self.required.iter().any(|&(required, _)| required == *page))
            .filter_map(|&(_, shown)| match shown {
                CanvasPage::Drawing(identity) => Some(identity),
                CanvasPage::Preview | CanvasPage::Blank => None,
            })
            .max_by_key(|identity| identity.layout_revision)
    }
}

/// The ledger's summary and the records that it keeps, for a report.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LedgerReport {
    /// The ledger's counts, with the last input that a frame showed.
    pub summary: LedgerSummary,
    /// The records of the last ended inputs, the oldest first, then those that a canvas update
    /// showed, then those that wait.
    pub records: Vec<InputRecord>,
}

/// The counts of the ledger, with the last input that a frame showed, for the editor's state on
/// the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LedgerSummary {
    /// The inputs that ended with each disposition, in the order of [`Disposition::ALL`].
    pub counts: [u64; 5],
    /// The inputs that wait for a canvas update that shows them.
    pub waiting: usize,
    /// The inputs that a canvas update showed, which wait for the presentation opportunity after
    /// it, as in a page that the browser hides and gives no frames.
    pub shown: usize,
    /// The share of the presented inputs that a frame showed together with later inputs.
    pub coalescing_rate: f64,
    /// The inputs that no canvas update showed: superseded, cancelled, timed out and waiting.
    pub unpresented: u64,
    /// The last input that a frame showed.
    pub last_presented: Option<InputRecord>,
}

impl LedgerSummary {
    /// The count of the inputs that ended with `disposition`.
    #[must_use]
    #[expect(
        clippy::indexing_slicing,
        reason = "const fn; Disposition::index is bounded by Disposition::ALL.len()"
    )]
    pub const fn count(&self, disposition: Disposition) -> u64 {
        self.counts[disposition.index()]
    }
}

/// The ledger of the editor's inputs: the inputs that wait for a frame that shows them, those
/// whose canvas update showed them and that wait for the presentation opportunity after it, and the
/// records of the last ended inputs.
#[derive(Debug)]
pub struct InputLedger {
    next_id: u64,
    /// The input whose handler runs now, or ran last.
    open: Option<u64>,
    waiting: Vec<InputRecord>,
    shown: Vec<InputRecord>,
    ended: VecDeque<InputRecord>,
    counts: [u64; 5],
    document_epoch: u64,
    timeout_ms: f64,
}

impl Default for InputLedger {
    fn default() -> Self {
        Self::new(LEDGER_TIMEOUT_MS)
    }
}

impl InputLedger {
    /// An empty ledger whose inputs time out after `timeout_ms` milliseconds without a frame
    /// that shows them.
    #[must_use]
    pub const fn new(timeout_ms: f64) -> Self {
        Self {
            next_id: 1,
            open: None,
            waiting: Vec::new(),
            shown: Vec::new(),
            ended: VecDeque::new(),
            counts: [0; 5],
            document_epoch: 0,
            timeout_ms,
        }
    }

    /// Whether an input waits for a canvas update or for the presentation opportunity after it.
    #[must_use]
    pub fn has_waiting(&self) -> bool {
        !self.waiting.is_empty() || !self.shown.is_empty()
    }

    /// Opens the input of a handler that runs at `handler_at`, of the browser's event of the
    /// type `source` stamped `input_at`: a new input, or the open input when its event is the
    /// same, as when one event of the browser reaches two handlers. An input of the source
    /// [`HANDLER_SOURCE`] is always new. Returns the input's number.
    pub fn begin(&mut self, source: &'static str, input_at: f64, handler_at: f64) -> u64 {
        if source != HANDLER_SOURCE
            && let Some(open) = self.open_waiting()
            && open.source == source
            && open.stamps.input_at.to_bits() == input_at.to_bits()
        {
            return open.id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.waiting.push(InputRecord {
            id,
            source,
            command: None,
            effect: CommandEffect::Plain,
            stamps: Stamps {
                input_at,
                handler_at,
                ..Stamps::default()
            },
            document_epoch: self.document_epoch,
            version: None,
            required: Vec::new(),
            disposition: None,
            presented_by: None,
            worker_raster_ms: None,
        });
        self.open = Some(id);
        id
    }

    /// Takes the command `command` that the open input gives the edit session at `at`: the
    /// input's first command names it. The cancel of a composition cancels the compositions
    /// before it that no frame showed.
    pub fn command(&mut self, at: f64, command: &EditorCommand) {
        self.named_command(at, &command_name(command), CommandEffect::of(command));
    }

    /// Takes the command named `name` of the effect `effect` that the open input gives the edit
    /// session at `at`, as [`InputLedger::command`] does, for an edit that is no editor command,
    /// such as the platform's replacement of a range of the text.
    pub fn named_command(&mut self, at: f64, name: &str, effect: CommandEffect) {
        let Some(open) = self.open_waiting_mut() else {
            return;
        };
        open.stamps.command_at.get_or_insert(at);
        if open.command.is_none() {
            open.command = Some(name.to_owned());
            open.effect = effect;
        }
        let id = open.id;
        if effect == CommandEffect::CancelComposition {
            self.end_waiting(Disposition::Cancelled, |record| {
                record.id != id && record.effect == CommandEffect::Compose
            });
        }
    }

    /// Takes the source's version `version` after a command of the open input that changed the
    /// document; an undo or a redo after it supersedes the input when it goes back past it.
    pub fn changed(&mut self, version: VersionId) {
        if let Some(open) = self.open_waiting_mut() {
            open.version = Some(version);
        }
    }

    /// Takes the layout `publication` that the open input's command made, which the viewport
    /// took at `at`, when the source's version is `version` after it: the frame that shows the
    /// input must show each page that it changed drawn at its layout revision or later. After an
    /// undo or a redo, each input before it whose version is later than `version` lost its edit
    /// before a frame showed it, and is superseded.
    pub fn published(&mut self, at: f64, publication: &Publication, version: VersionId) {
        let Some(open) = self.open_waiting_mut() else {
            return;
        };
        if open.document_epoch != publication.document_epoch {
            return;
        }
        open.stamps.layout_ready_at = Some(at);
        for &page in &publication.pages {
            match open
                .required
                .iter_mut()
                .find(|(required, _)| *required == page)
            {
                Some((_, revision)) => *revision = publication.layout_revision,
                None => open.required.push((page, publication.layout_revision)),
            }
        }
        let (id, effect) = (open.id, open.effect);
        if effect == CommandEffect::Retract {
            self.end_waiting(Disposition::Superseded, |record| {
                record.id != id && record.version.is_some_and(|edited| edited > version)
            });
        }
    }

    /// Takes the raster lanes' `events`, which came at `at`.
    pub fn raster(&mut self, at: f64, events: &[RasterEvent]) {
        for event in events {
            for record in &mut self.waiting {
                match *event {
                    RasterEvent::Submitted {
                        page,
                        layout_revision,
                    } => {
                        if needs(record, page, layout_revision) {
                            record.stamps.raster_submitted_at.get_or_insert(at);
                        }
                    }
                    RasterEvent::Drawn {
                        page,
                        identity,
                        raster_ms,
                    } => {
                        if identity.document_epoch == record.document_epoch
                            && needs(record, page, identity.layout_revision)
                        {
                            record.stamps.raster_ready_at = Some(at);
                            record.worker_raster_ms = Some(raster_ms);
                        }
                    }
                }
            }
        }
    }

    /// Takes the canvas update at `at` that shows `frame`: each waiting input that it shows
    /// waits for the presentation opportunity after it. When it shows more than one, the newest is
    /// presented individually and the others coalesced. The inputs that waited longer than the
    /// ledger's timeout time out.
    pub fn canvas_updated(&mut self, at: f64, frame: &CanvasFrame) {
        self.time_out(at);
        let (shown, waiting): (Vec<InputRecord>, Vec<InputRecord>) =
            std::mem::take(&mut self.waiting)
                .into_iter()
                .partition(|record| record.shown_in(frame));
        self.waiting = waiting;
        let newest = shown.iter().map(|record| record.id).max();
        for mut record in shown {
            record.stamps.canvas_updated_at = Some(at);
            record.presented_by = record.presenter(frame);
            record.disposition = Some(if Some(record.id) == newest {
                Disposition::PresentedIndividually
            } else {
                Disposition::PresentedCoalesced
            });
            if self.open == Some(record.id) {
                self.open = None;
            }
            self.shown.push(record);
        }
    }

    /// Takes the end at `at` of the handler of the open input when it changed nothing that the
    /// canvas shows, such as a move of the pointer during a press that leaves the selection
    /// where it was: the canvas shows what it did already, so that it waits for no canvas update
    /// but only for the presentation opportunity of the next frame ([`Self::presented`]), which
    /// draws nothing for it. An input that gave a command, changed the source or waits for
    /// drawings of its pages keeps waiting for a canvas update. Returns whether the input waits
    /// for the presentation opportunity.
    pub fn unchanged(&mut self, at: f64) -> bool {
        let Some(open) = self.open else {
            return false;
        };
        let Some(index) = self.waiting.iter().position(|record| {
            record.id == open
                && record.command.is_none()
                && record.version.is_none()
                && record.required.is_empty()
        }) else {
            return false;
        };
        let mut record = self.waiting.remove(index);
        record.stamps.canvas_updated_at = Some(at);
        record.disposition = Some(Disposition::PresentedIndividually);
        self.open = None;
        self.shown.push(record);
        true
    }

    /// Takes the presentation opportunity at `at` after the last canvas updates: each input that
    /// they showed ends.
    pub fn presented(&mut self, at: f64) {
        for mut record in std::mem::take(&mut self.shown) {
            record.stamps.presentation_opportunity_at = Some(at);
            self.end(record);
        }
    }

    /// Starts the document epoch `epoch`, of a document that the page loaded in place of the
    /// document: each input that waits is cancelled.
    pub fn new_document(&mut self, epoch: u64) {
        self.document_epoch = epoch;
        self.end_waiting(Disposition::Cancelled, |_| true);
        for mut record in std::mem::take(&mut self.shown) {
            record.disposition = Some(Disposition::Cancelled);
            self.end(record);
        }
    }

    /// Times out each input that waited longer than the ledger's timeout at `now`.
    pub fn time_out(&mut self, now: f64) {
        let timeout = self.timeout_ms;
        self.end_waiting(Disposition::TimedOut, |record| {
            now - record.stamps.input_at > timeout
        });
    }

    /// The ledger's counts at `now`, after it timed out the inputs that waited longer than its
    /// timeout, with the last input that a frame showed.
    pub fn summary(&mut self, now: f64) -> LedgerSummary {
        self.time_out(now);
        let coalesced = self
            .counts
            .get(Disposition::PresentedCoalesced.index())
            .copied()
            .unwrap_or(0);
        let presented = self
            .counts
            .get(Disposition::PresentedIndividually.index())
            .copied()
            .unwrap_or(0)
            + coalesced;
        let waiting = self.waiting.len();
        let unpresented = Disposition::ALL
            .iter()
            .filter(|disposition| !disposition.presented())
            .map(|disposition| self.counts.get(disposition.index()).copied().unwrap_or(0))
            .sum::<u64>()
            + u64::try_from(waiting).unwrap_or(u64::MAX);
        LedgerSummary {
            counts: self.counts,
            waiting,
            shown: self.shown.len(),
            coalescing_rate: if presented == 0 {
                0.0
            } else {
                coalesced as f64 / presented as f64
            },
            unpresented,
            last_presented: self
                .ended
                .iter()
                .rev()
                .find(|record| record.disposition.is_some_and(Disposition::presented))
                .cloned(),
        }
    }

    /// The ledger's summary and records at `now`, after it timed out the inputs that waited
    /// longer than its timeout.
    pub fn report(&mut self, now: f64) -> LedgerReport {
        LedgerReport {
            summary: self.summary(now),
            records: self
                .ended
                .iter()
                .chain(&self.shown)
                .chain(&self.waiting)
                .cloned()
                .collect(),
        }
    }

    /// Forgets every input, as before the first.
    pub fn clear(&mut self) {
        *self = Self {
            document_epoch: self.document_epoch,
            ..Self::new(self.timeout_ms)
        };
    }

    /// The open input, when it waits for a canvas update.
    fn open_waiting(&self) -> Option<&InputRecord> {
        let open = self.open?;
        self.waiting.iter().find(|record| record.id == open)
    }

    /// The open input, when it waits for a canvas update.
    fn open_waiting_mut(&mut self) -> Option<&mut InputRecord> {
        let open = self.open?;
        self.waiting.iter_mut().find(|record| record.id == open)
    }

    /// Ends each waiting input that `which` chooses with `disposition`.
    fn end_waiting(&mut self, disposition: Disposition, which: impl Fn(&InputRecord) -> bool) {
        let (gone, waiting): (Vec<InputRecord>, Vec<InputRecord>) =
            std::mem::take(&mut self.waiting)
                .into_iter()
                .partition(|record| which(record));
        self.waiting = waiting;
        for mut record in gone {
            record.disposition = Some(disposition);
            if self.open == Some(record.id) {
                self.open = None;
            }
            self.end(record);
        }
    }

    /// Keeps the record of the ended input `record`, letting the oldest go past
    /// [`RECORDS_KEPT`].
    fn end(&mut self, record: InputRecord) {
        if let Some(disposition) = record.disposition
            && let Some(count) = self.counts.get_mut(disposition.index())
        {
            *count += 1;
        }
        if self.ended.len() == RECORDS_KEPT {
            self.ended.pop_front();
        }
        self.ended.push_back(record);
    }
}

/// Whether `record` waits for a drawing of `page` at the layout revision `layout_revision`.
fn needs(record: &InputRecord, page: usize, layout_revision: u64) -> bool {
    record
        .required
        .iter()
        .any(|&(required, least)| required == page && layout_revision >= least)
}

/// The input that a trusted event of the browser of the type `kind` at `at` belongs to, with its
/// type and time stamp, given the time stamp `key_down` of the `keydown` whose input goes on: a
/// key's text input, its composition and its paste or cut belong to the key's input, which began
/// at its `keydown`; a `keyup` ends the key's input and begins none; every other event begins
/// its own.
#[must_use]
pub fn event_input(
    kind: &'static str,
    at: f64,
    key_down: &mut Option<f64>,
) -> Option<(&'static str, f64)> {
    match kind {
        "keydown" => {
            *key_down = Some(at);
            Some((kind, at))
        }
        "keyup" => {
            *key_down = None;
            None
        }
        "beforeinput" | "input" | "compositionstart" | "compositionupdate" | "compositionend"
        | "paste" | "cut" => Some(key_down.map_or((kind, at), |key| ("keydown", key))),
        _ => Some((kind, at)),
    }
}

/// The type and the time stamp of the browser's trusted event whose handlers run now, none
/// between events and outside the browser.
#[must_use]
pub fn event_stamp() -> Option<(&'static str, f64)> {
    #[cfg(target_family = "wasm")]
    {
        web::current_event()
    }
    #[cfg(not(target_family = "wasm"))]
    {
        None
    }
}

/// Takes the canvas update of `frame` that the paint of a frame of `window` makes: on the desktop
/// at once, and in the browser after the frame's callback, once GPUI handed the frame to the
/// canvas. The presentation opportunity of the next frame then ends each input that it showed.
pub fn canvas_painted(
    ledger: &std::rc::Rc<std::cell::RefCell<InputLedger>>,
    frame: CanvasFrame,
    window: &mut gpui::Window,
) {
    #[cfg(target_family = "wasm")]
    {
        let ledger = ledger.clone();
        wasm_bindgen_futures::spawn_local(async move {
            ledger.borrow_mut().canvas_updated(now_ms(), &frame);
        });
    }
    #[cfg(not(target_family = "wasm"))]
    ledger.borrow_mut().canvas_updated(now_ms(), &frame);
    let ledger = ledger.clone();
    window.on_next_frame(move |_, _| ledger.borrow_mut().presented(now_ms()));
}

/// The name of `command`'s variant, such as `InsertText`, without its fields, which can hold
/// the document's text.
#[must_use]
pub fn command_name(command: &EditorCommand) -> String {
    let mut name = VariantName(String::new());
    // The writer stops the formatting at the end of the variant's name.
    let _ = write!(name, "{command:?}");
    name.0
}

/// A writer that keeps the leading letters and digits of what it is given, and refuses the
/// rest, which ends the formatting there.
struct VariantName(String);

impl fmt::Write for VariantName {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = text
            .find(|letter: char| !letter.is_ascii_alphanumeric())
            .unwrap_or(text.len());
        self.0.push_str(&text[..end]);
        if end < text.len() {
            Err(fmt::Error)
        } else {
            Ok(())
        }
    }
}

/// The UI thread's monotonic clock in milliseconds: in the browser `performance.now()`, the clock
/// of its events' time stamps; elsewhere the time since the clock's first reading.
#[must_use]
pub fn now_ms() -> f64 {
    #[cfg(target_family = "wasm")]
    {
        web_sys::window()
            .and_then(|window| window.performance())
            .map_or(0.0, |performance| performance.now())
    }
    #[cfg(not(target_family = "wasm"))]
    {
        use std::sync::OnceLock;
        static START: OnceLock<web_time::Instant> = OnceLock::new();
        START
            .get_or_init(web_time::Instant::now)
            .elapsed()
            .as_secs_f64()
            * 1000.0
    }
}
