//! The drawings that the viewport asks a raster worker for ([`f_office_raster::RasterWorkerEngine`]):
//! the engine of a thread of the desktop, of a Web Worker in the browser, or of the UI thread.
//!
//! Each drawing of a page is a raster task, which the lane sends to the worker as a few raster
//! requests ([`RasterRequest`]): the regions of rows of the page's strip plan ([`StripPlan`]), each
//! strip of the page's grid for a whole drawing, or the rows of a patch of the page's earlier
//! drawing, and the page preview with it. The worker answers in GPUI's BGRA order, so the UI thread
//! swaps no color, and each region becomes an image of its own without a copy. A task ends when the
//! last of its responses came, and the lane then gives the viewport the page's drawing. A page has
//! one task at a time. A later layout of the page stops its task, and the raster client then calls
//! the task's responses stale; so does a drawing of the page at another resolution, after a zoom. A
//! new task starts while at most [`TASKS_IN_FLIGHT`] tasks wait for the worker and the pixels of
//! the requests that it has not answered stay under [`OUTSTANDING_PIXEL_BYTES`], so that the
//! viewport chooses each next page as late as it can, from where the viewport and the caret are
//! then.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Result, anyhow};
use f_office::Page;
use f_office_docs::DrawRequest;
use f_office_fonts::FontDb;
use f_office_raster::{
    PixelOrder, PixelRegion, Pixmap, RasterClient, RasterFailure, RasterRequest, RasterResponse,
    RequestIdentity, page_size,
};
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use web_time::Instant;

use super::pages::{Drawn, Patch, preview_dpi};
use super::strips::{StripPlan, Strips};
use crate::latency::FrameIdentity;
use crate::perf::{DrawMode, DrawPlace, DrawTiming};
use crate::work::{self, Counter};

#[cfg(test)]
mod tests;

/// The pixels of the requests that the worker has not answered, in bytes, under which a new task
/// starts: two drawings of a Letter page at 192 dpi, at about 14 MiB each, with their previews.
/// A task that draws more starts alone.
pub const OUTSTANDING_PIXEL_BYTES: u64 = 32 << 20;

/// The most tasks that wait for a worker away from the UI thread: it draws one while the next
/// waits, so that it never waits for the UI thread, and the other drawings stay in the viewport's
/// queue, where a scroll or a caret that moves still changes their order. A worker on the UI
/// thread draws one task between two frames.
pub const TASKS_IN_FLIGHT: usize = 2;

/// The raster lanes opened so far, so that each lane's client serves an opening of its own.
static OPENINGS: AtomicU64 = AtomicU64::new(0);

/// A drawing of a page that the viewport asks for.
pub struct PageWork {
    /// The page's index.
    pub index: usize,
    /// The identity of the drawing: the version of the page's layout, the document epoch and
    /// the viewport generation; the lane gives it its last raster request.
    pub identity: FrameIdentity,
    /// The laid out page.
    pub page: Arc<Page>,
    /// The core's request of a drawing, with the patch of the page's earlier drawing that the
    /// drawing starts from; none for a page preview alone.
    pub drawing: Option<(DrawRequest, Option<Patch>)>,
    /// Whether the task makes the page preview.
    pub preview: bool,
}

/// What a request of a task draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goal {
    /// The region of the strip plan of this index.
    Region(usize),
    /// The page preview.
    Preview,
}

/// A request that the worker has not answered: its identity, the page of its task, none once the
/// task stopped, what it draws, and the bytes of its pixels.
struct Part {
    identity: RequestIdentity,
    page: Option<usize>,
    goal: Goal,
    bytes: u64,
}

/// The drawing that a task makes: its resolution and its strip plan.
struct Canvas {
    dpi: u32,
    plan: StripPlan,
}

/// What a task draws, for its timing.
#[derive(Clone, Copy)]
struct Made {
    mode: DrawMode,
    dpi: u32,
    regions: u32,
    drawn_rows: u32,
    kept_rows: u32,
    shift_rows: i64,
}

/// A drawing of one page that waits for the worker's responses.
struct Task {
    /// The core's request that it serves, none for a page preview alone.
    request: Option<DrawRequest>,
    identity: FrameIdentity,
    page: Arc<Page>,
    canvas: Option<Canvas>,
    pieces: Vec<(Goal, Pixmap)>,
    parts_left: usize,
    made: Made,
    started: Instant,
    raster_ms: f64,
    take_ms: f64,
}

/// What the viewport gets when a task ends.
pub struct TaskEnd {
    /// The page.
    pub page: usize,
    /// The identity of the drawing that the task made, with the layout revision of the page's
    /// layout that it drew.
    pub identity: FrameIdentity,
    /// The drawing and the preview, or why the page could not be drawn.
    pub drawn: Result<Drawn>,
    /// The task's timing.
    pub timing: DrawTiming,
}

/// What a task's start gives.
pub enum Started {
    /// The requests to send to the worker.
    Sent(Vec<RasterRequest>),
    /// The task needs no request and ended at once: it only moves rows, or its page cannot be
    /// drawn.
    Ended(TaskEnd),
}

/// What a response gives the viewport.
pub enum Taken {
    /// Nothing: the response is stale, or its task waits for more.
    Nothing,
    /// The task ended.
    Ended(TaskEnd),
    /// The worker lacked files of the task, which the client sends again with the next request:
    /// the viewport asks again for the page's drawing, or its preview alone.
    Again {
        /// The page.
        page: usize,
        /// The core's request, none for a page preview alone.
        request: Option<DrawRequest>,
    },
}

/// The raster lane of a viewport: its raster client of one worker, the tasks that wait for the
/// worker and the requests that it has not answered.
pub struct RasterLane {
    client: RasterClient,
    place: DrawPlace,
    parts: HashMap<u64, Part>,
    tasks: HashMap<usize, Task>,
    outstanding: u64,
}

impl RasterLane {
    /// A lane of a new worker that draws at `place`.
    #[must_use]
    pub fn new(place: DrawPlace) -> Self {
        let opening = OPENINGS.fetch_add(1, Ordering::Relaxed) + 1;
        Self {
            client: RasterClient::new(opening, PixelOrder::Bgra),
            place,
            parts: HashMap::new(),
            tasks: HashMap::new(),
            outstanding: 0,
        }
    }

    /// Where the lane's worker draws.
    #[must_use]
    pub const fn place(&self) -> DrawPlace {
        self.place
    }

    /// Starts again with a new worker at `place`, which holds no file and owes no response.
    /// Returns the page of each task that stopped, with the core's request that it served, none
    /// for a page preview alone, for the viewport to ask again.
    pub fn restart(&mut self, place: DrawPlace) -> Vec<(usize, Option<DrawRequest>)> {
        let stopped: Vec<(usize, Option<DrawRequest>)> = self
            .tasks
            .drain()
            .map(|(page, task)| (page, task.request))
            .collect();
        *self = Self::new(place);
        stopped
    }

    /// Whether a task of `page` waits for the worker.
    #[must_use]
    pub fn has_task(&self, page: usize) -> bool {
        self.tasks.contains_key(&page)
    }

    /// The core's request that the task of `page` serves, with the layout revision of the
    /// page that it draws; none without a task or for a page preview alone.
    #[must_use]
    pub fn task_request(&self, page: usize) -> Option<(DrawRequest, u64)> {
        let task = self.tasks.get(&page)?;
        Some((task.request?, task.identity.layout_revision))
    }

    /// Whether a task waits for the worker.
    #[must_use]
    pub fn is_drawing(&self) -> bool {
        !self.tasks.is_empty()
    }

    /// The raster tasks that wait for the worker, and the bytes of the pixels that the worker
    /// owes them.
    #[must_use]
    pub fn owed(&self) -> (usize, u64) {
        (self.tasks.len(), self.outstanding)
    }

    /// Whether a new task may start: fewer tasks than the place allows wait for the worker, and
    /// the pixels that it owes stay under [`OUTSTANDING_PIXEL_BYTES`].
    #[must_use]
    pub fn has_room(&self) -> bool {
        let tasks = if self.place.on_ui_thread() {
            1
        } else {
            TASKS_IN_FLIGHT
        };
        self.tasks.len() < tasks && self.outstanding < OUTSTANDING_PIXEL_BYTES
    }

    /// Makes `layout_revision` the layout revision of the layout of `page`, which the raster
    /// client takes as the page's version: a task of another revision stops.
    pub fn page_changed(&mut self, page: usize, layout_revision: u64) {
        if let Ok(index) = u32::try_from(page) {
            self.client.page_changed(index, layout_revision);
        }
        if self
            .tasks
            .get(&page)
            .is_some_and(|task| task.identity.layout_revision != layout_revision)
        {
            self.stop(page);
        }
    }

    /// Stops the tasks of the pages from `count` on, which a layout took away.
    pub fn pages_gone(&mut self, count: usize) {
        let gone: Vec<usize> = self
            .tasks
            .keys()
            .copied()
            .filter(|&page| page >= count)
            .collect();
        for page in gone {
            self.stop(page);
        }
    }

    /// Stops the task of `page`: the client waits for none of its responses, whose pixels count
    /// until the worker answers.
    pub fn stop(&mut self, page: usize) {
        if self.tasks.remove(&page).is_some() {
            self.forget_parts(page);
        }
    }

    /// Starts the task of `work`, whose page's glyphs are faces of `fonts`: the requests that it
    /// sends to the worker, or its end when it needs none.
    pub fn start(&mut self, work: PageWork, fonts: &FontDb) -> Started {
        let PageWork {
            index,
            identity,
            page,
            drawing,
            preview,
        } = work;
        let layout_revision = identity.layout_revision;
        let mut task = Task {
            request: drawing.as_ref().map(|&(request, _)| request),
            identity,
            page,
            canvas: None,
            pieces: Vec::new(),
            parts_left: 0,
            made: Made::whole(0, 0, 0),
            started: Instant::now(),
            raster_ms: 0.0,
            take_ms: 0.0,
        };
        let goals = match task.plan(drawing, preview) {
            Ok(goals) => goals,
            Err(error) => {
                let failed = anyhow!("page {} cannot be drawn: {error}", index + 1);
                return Started::Ended(task.end(index, Err(failed), self.place));
            }
        };
        if goals.is_empty() {
            let drawn = task.compose();
            return Started::Ended(task.end(index, drawn, self.place));
        }
        let Ok(page_index) = u32::try_from(index) else {
            let failed = anyhow!("the document has no page {}", index + 1);
            return Started::Ended(task.end(index, Err(failed), self.place));
        };
        let mut requests = Vec::with_capacity(goals.len());
        for (goal, region, dpi) in goals {
            let request = self.client.request(
                &task.page,
                fonts,
                (page_index, layout_revision),
                region,
                dpi,
            );
            let bytes = u64::from(region.width) * u64::from(region.height) * 4;
            self.outstanding += bytes;
            let part = Part {
                identity: request.identity,
                page: Some(index),
                goal,
                bytes,
            };
            self.parts.insert(request.identity.request_id, part);
            task.identity.raster_request_id = request.identity.request_id;
            requests.push(request);
        }
        task.parts_left = requests.len();
        self.tasks.insert(index, task);
        Started::Sent(requests)
    }

    /// Takes `response` of the worker, which the UI thread took `take_ms` milliseconds to read
    /// from the worker, and says what it gives the viewport.
    pub fn take(&mut self, response: RasterResponse, take_ms: f64) -> Taken {
        let Some((page, goal)) = self.answered(&response) else {
            return Taken::Nothing;
        };
        let pixmap = match response.drawing {
            Ok(drawn) => drawn.value,
            Err(RasterFailure::Missing(_)) => return self.again(page),
            Err(failure) => {
                let failed = anyhow!("page {} cannot be drawn: {failure}", page + 1);
                return self.finish(page, Err(failed));
            }
        };
        let Some(task) = self.tasks.get_mut(&page) else {
            return Taken::Nothing;
        };
        let timing = response.timing;
        task.raster_ms += (timing.resources + timing.drawing).as_secs_f64() * 1000.0;
        task.take_ms += take_ms;
        task.pieces.push((goal, pixmap));
        task.parts_left = task.parts_left.saturating_sub(1);
        if task.parts_left > 0 {
            return Taken::Nothing;
        }
        let drawn = task.compose();
        self.finish(page, drawn)
    }

    /// The page and the goal of the request that `response` answers, when the client still
    /// waits for it. The client takes every response to a request of the lane, so that it hears
    /// of the files that the worker dropped; a response of another lane's request goes unused.
    fn answered(&mut self, response: &RasterResponse) -> Option<(usize, Goal)> {
        let id = response.identity.request_id;
        if self.parts.get(&id)?.identity != response.identity {
            return None;
        }
        let part = self.parts.remove(&id)?;
        self.outstanding = self.outstanding.saturating_sub(part.bytes);
        self.client.receive(response).ok()?;
        Some((part.page?, part.goal))
    }

    /// Stops the task of `page`, whose worker lacked files, for the viewport to ask again.
    fn again(&mut self, page: usize) -> Taken {
        let request = self.tasks.get(&page).and_then(|task| task.request);
        self.stop(page);
        Taken::Again { page, request }
    }

    /// Ends the task of `page` with `drawn`.
    fn finish(&mut self, page: usize, drawn: Result<Drawn>) -> Taken {
        let Some(task) = self.tasks.remove(&page) else {
            return Taken::Nothing;
        };
        self.forget_parts(page);
        Taken::Ended(task.end(page, drawn, self.place))
    }

    /// Stops waiting for the requests of the task of `page`, which ended or stopped.
    fn forget_parts(&mut self, page: usize) {
        for (&request_id, part) in &mut self.parts {
            if part.page == Some(page) {
                part.page = None;
                self.client.cancel(request_id);
            }
        }
    }
}

impl Made {
    /// A whole drawing at `dpi` of `rows` rows in `regions` regions, or a page preview.
    const fn whole(dpi: u32, regions: u32, rows: u32) -> Self {
        Self {
            mode: DrawMode::Whole,
            dpi,
            regions,
            drawn_rows: rows,
            kept_rows: 0,
            shift_rows: 0,
        }
    }
}

impl Task {
    /// Plans the drawing of the core's request in `drawing`, and the preview when `preview`:
    /// what each request draws, with its region and resolution.
    fn plan(
        &mut self,
        drawing: Option<(DrawRequest, Option<Patch>)>,
        preview: bool,
    ) -> Result<Vec<(Goal, PixelRegion, u32)>> {
        let mut goals = Vec::new();
        if let Some((request, patch)) = drawing {
            goals = self.plan_drawing(request.dpi, patch)?;
        }
        if preview {
            let dpi = preview_dpi(&self.page);
            let (width, height) = page_size(&self.page, dpi)?;
            if self.canvas.is_none() {
                self.made = Made {
                    mode: DrawMode::Preview,
                    ..Made::whole(dpi, 1, height)
                };
            }
            goals.push((Goal::Preview, rows_region(0..height, width), dpi));
        }
        Ok(goals)
    }

    /// Plans the drawing at `dpi`: the regions of the strip plan of `patch` when its strips have
    /// the page's size at that resolution, or else each strip of the page's grid.
    fn plan_drawing(
        &mut self,
        dpi: u32,
        patch: Option<Patch>,
    ) -> Result<Vec<(Goal, PixelRegion, u32)>> {
        let (width, height) = page_size(&self.page, dpi)?;
        let patch = patch.filter(|patch| {
            let strips = patch.strips();
            (strips.width(), strips.height()) == (width, height)
        });
        let plan = match patch {
            Some(patch) => {
                let work = patch.work(dpi);
                let plan = patch.plan(dpi)?;
                self.made = Made {
                    mode: work.mode,
                    dpi,
                    regions: regions_count(&plan),
                    drawn_rows: plan.drawn_rows(),
                    kept_rows: plan.kept_rows(),
                    shift_rows: work.shift_rows,
                };
                plan
            }
            None => {
                let plan = StripPlan::whole(width, height);
                self.made = Made::whole(dpi, regions_count(&plan), height);
                plan
            }
        };
        let goals = plan
            .regions()
            .iter()
            .enumerate()
            .map(|(index, rows)| (Goal::Region(index), rows_region(rows.clone(), width), dpi))
            .collect();
        self.canvas = Some(Canvas { dpi, plan });
        Ok(goals)
    }

    /// The task's drawing and preview from the pieces that the worker drew.
    fn compose(&mut self) -> Result<Drawn> {
        let pieces = std::mem::take(&mut self.pieces);
        let mut preview = None;
        let mut regions = Vec::new();
        for (goal, pixmap) in pieces {
            match goal {
                Goal::Preview => preview = Some(image_of(pixmap)?),
                Goal::Region(index) => regions.push((index, pixmap)),
            }
        }
        let drawing = match self.canvas.take() {
            Some(canvas) => Some((canvas.dpi, canvas.paint(regions)?, self.page.clone())),
            None => None,
        };
        Ok(Drawn::new(drawing, preview))
    }

    /// The end of the task of `page` with `drawn`, at `place`.
    fn end(self, page: usize, drawn: Result<Drawn>, place: DrawPlace) -> TaskEnd {
        let ended = Instant::now();
        TaskEnd {
            page,
            identity: self.identity,
            drawn,
            timing: DrawTiming {
                page,
                mode: self.made.mode,
                dpi: self.made.dpi,
                raster_ms: self.raster_ms,
                wait_ms: ended.duration_since(self.started).as_secs_f64() * 1000.0,
                take_ms: self.take_ms,
                regions: self.made.regions,
                drawn_rows: self.made.drawn_rows,
                kept_rows: self.made.kept_rows,
                shift_rows: self.made.shift_rows,
                place,
            },
        }
    }
}

impl Canvas {
    /// The strips of the drawing, with the images of `regions`, the regions of the plan that
    /// the worker drew with their indices.
    fn paint(self, regions: Vec<(usize, Pixmap)>) -> Result<Strips> {
        let mut images = vec![None; self.plan.regions().len()];
        for (index, pixmap) in regions {
            let slot = images
                .get_mut(index)
                .ok_or_else(|| anyhow!("the worker drew a region that the plan lacks"))?;
            *slot = Some(image_of(pixmap)?);
        }
        let images: Vec<Arc<RenderImage>> = images
            .into_iter()
            .collect::<Option<_>>()
            .ok_or_else(|| anyhow!("the worker drew too few regions"))?;
        self.plan.strips(&images)
    }
}

/// The number of regions of `plan`.
fn regions_count(plan: &StripPlan) -> u32 {
    u32::try_from(plan.regions().len()).unwrap_or(u32::MAX)
}

/// The region of the rows `rows` of a drawing `width` pixels wide.
const fn rows_region(rows: Range<u32>, width: u32) -> PixelRegion {
    PixelRegion {
        x: 0,
        y: rows.start,
        width,
        height: rows.end - rows.start,
    }
}

/// GPUI's image of `pixmap`, whose pixels it takes in BGRA order without a copy.
fn image_of(pixmap: Pixmap) -> Result<Arc<RenderImage>> {
    let (width, height) = (pixmap.width(), pixmap.height());
    image_from(width, height, pixmap.in_order(PixelOrder::Bgra).into_data())
}

/// GPUI's image of `bytes`, the BGRA pixels of an image of `width` by `height` pixels.
fn image_from(width: u32, height: u32, bytes: Vec<u8>) -> Result<Arc<RenderImage>> {
    let image = RgbaImage::from_raw(width, height, bytes)
        .ok_or_else(|| anyhow!("the image's pixels do not fill its size"))?;
    work::count(Counter::CanvasesUploaded, 1);
    Ok(Arc::new(RenderImage::new(smallvec![Frame::new(image)])))
}
