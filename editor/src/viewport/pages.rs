//! The drawings of the pages: the strips of each page's drawing that the viewer core asked for,
//! with the laid out page that they show, the page preview that stands in for a drawing that the
//! core dropped, the page ink of the parts of a drawing under the marks, and the patch of an
//! earlier drawing that a new drawing of the page can start from. A patch draws the changed band
//! that the layouts give, or follows a redraw plan ([`RedrawPlan`]) that keeps the rows of the
//! earlier drawing that the new layout keeps, in place or moved by whole rows, as crops of the
//! earlier drawing's strips ([`StripPlan`]).

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use anyhow::Result;
use f_office::Page;
use f_office_docs::{PIXELS_PER_POINT, Rect};
use f_office_raster::PixelRegion;
use f_office_units::Length;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use super::shift::RedrawPlan;
use super::strips::{StripPlan, Strips};
use crate::latency::FrameIdentity;
use crate::perf::DrawMode;
use crate::work::{self, Counter};

/// The longest side in pixels of a page preview, as the Tier 1 viewer keeps them.
pub const PREVIEW_LONGEST_SIDE: u32 = 256;

/// Points in one inch, which turn a length in points and a resolution into pixels.
const POINTS_PER_INCH: f64 = 72.0;

/// The most page previews that the viewport keeps; the one kept longest goes first.
pub const PREVIEW_LIMIT: usize = 200;

/// The drawing of one page: its strips at the resolution that the viewer core asked for, the
/// laid out page that they show, its frame identity, and the page ink of the parts of it under
/// the marks of the last frame.
pub struct PageDrawing {
    strips: Strips,
    dpi: u32,
    page: Arc<Page>,
    identity: FrameIdentity,
    inks: Vec<MarkInk>,
}

impl PageDrawing {
    /// The strips of the page's drawing.
    #[must_use]
    pub const fn strips(&self) -> &Strips {
        &self.strips
    }

    /// The resolution of the drawing in device pixels per inch.
    #[must_use]
    pub const fn dpi(&self) -> u32 {
        self.dpi
    }

    /// The laid out page that the drawing shows.
    #[must_use]
    pub fn page(&self) -> &Page {
        &self.page
    }

    /// The drawing's frame identity: the version of the page's layout that it shows, the
    /// document epoch, the viewport generation at which the core keeps it and its last raster
    /// request.
    #[must_use]
    pub const fn identity(&self) -> FrameIdentity {
        self.identity
    }

    /// The box in the viewport that the drawing takes on the page whose box is `page_box` at
    /// `zoom`: from the page's top left corner, each of its pixels as large as its share of an
    /// inch, as the rasterizer places the page's points in it. A drawing at the device's
    /// resolution thus shows one pixel on each device pixel; the page's box, whose sides need
    /// not be whole pixels, keeps its paper beyond the drawing's last part of a pixel.
    #[must_use]
    pub fn place(&self, page_box: Rect, zoom: f64) -> Rect {
        let pixel = zoom * PIXELS_PER_POINT * POINTS_PER_INCH / f64::from(self.dpi);
        Rect {
            width: f64::from(self.strips.width()) * pixel,
            height: f64::from(self.strips.height()) * pixel,
            ..page_box
        }
    }
}

/// The page ink of the pixels of a page's drawing under one mark.
struct MarkInk {
    /// The pixels of the drawing that it covers.
    pixels: PixelRegion,
    image: Arc<RenderImage>,
    /// Whether a mark of the frame that the overlays collect now uses it.
    used: bool,
}

/// What a drawing made of one page: its strips at a resolution with the page that they show, its
/// page preview, or both.
pub struct Drawn {
    drawing: Option<(u32, Strips, Arc<Page>)>,
    preview: Option<Arc<RenderImage>>,
}

impl Drawn {
    /// What a drawing made: `drawing`, the strips at a resolution with the page that they show,
    /// and `preview`.
    pub(super) const fn new(
        drawing: Option<(u32, Strips, Arc<Page>)>,
        preview: Option<Arc<RenderImage>>,
    ) -> Self {
        Self { drawing, preview }
    }

    /// The resolution of the drawing, none for a page preview alone.
    pub(super) fn drawing_dpi(&self) -> Option<u32> {
        self.drawing.as_ref().map(|&(dpi, _, _)| dpi)
    }
}

/// The images that the drawings of the pages hold, by kind, with their bytes at 4 bytes a pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RetainedImages {
    /// The pages with a drawing.
    pub drawings: usize,
    /// The images of the drawings' strips.
    pub drawing_images: usize,
    /// The bytes of the drawings' strips.
    pub drawing_bytes: u64,
    /// The page previews.
    pub previews: usize,
    /// The bytes of the page previews.
    pub preview_bytes: u64,
    /// The images of page ink under the marks.
    pub inks: usize,
    /// The bytes of the page ink.
    pub ink_bytes: u64,
    /// The images that wait for GPUI to drop them from its atlas.
    pub retired: usize,
}

/// The drawings and page previews of the pages, and the images that GPUI must drop from its
/// atlas because the viewport no longer shows them.
#[derive(Default)]
pub struct PageDrawings {
    drawings: Vec<Option<PageDrawing>>,
    previews: Vec<Option<Arc<RenderImage>>>,
    /// The pages with a page preview, the one kept longest first.
    preview_order: VecDeque<usize>,
    retired: Vec<Arc<RenderImage>>,
}

impl PageDrawings {
    /// No drawings yet of a document of `page_count` pages.
    #[must_use]
    pub fn new(page_count: usize) -> Self {
        let mut drawings = Self::default();
        drawings.drawings.resize_with(page_count, || None);
        drawings.previews.resize_with(page_count, || None);
        drawings
    }

    /// Takes the page count of a new layout of the document, which changed the pages
    /// `changed`. The drawings stay until their new drawings come, so that the pages do not
    /// flash white, and the page previews of the changed pages go, so that no page that scrolls
    /// back shows its old text.
    pub fn relaid(&mut self, page_count: usize, changed: &[usize]) {
        for &page in changed {
            if let Some(preview) = self.previews.get_mut(page).and_then(Option::take) {
                self.retired.push(preview);
            }
        }
        self.preview_order
            .retain(|page| *page < page_count && !changed.contains(page));
        let gone: Vec<PageDrawing> = self
            .drawings
            .drain(page_count.min(self.drawings.len())..)
            .flatten()
            .collect();
        for drawing in gone {
            self.retire(drawing);
        }
        self.retired.extend(
            self.previews
                .drain(page_count.min(self.previews.len())..)
                .flatten(),
        );
        self.drawings.resize_with(page_count, || None);
        self.previews.resize_with(page_count, || None);
    }

    /// The drawing of `page`, when the viewport holds one.
    #[must_use]
    pub fn drawing(&self, page: usize) -> Option<&PageDrawing> {
        self.drawings.get(page)?.as_ref()
    }

    /// Whether `page` has a page preview.
    #[must_use]
    pub fn has_preview(&self, page: usize) -> bool {
        self.previews.get(page).is_some_and(Option::is_some)
    }

    /// The page preview of `page`, when it has one.
    #[must_use]
    pub fn preview(&self, page: usize) -> Option<&Arc<RenderImage>> {
        self.previews.get(page)?.as_ref()
    }

    /// Takes what a drawing of the frame identity `identity` made of `page`: its drawing in
    /// place of the page's earlier drawing, and its page preview in place of the earlier preview.
    /// The images of the earlier drawing that the new one no longer shows retire.
    pub fn take(&mut self, page: usize, drawn: Drawn, identity: FrameIdentity) {
        let Some(slot) = self.drawings.get_mut(page) else {
            return;
        };
        if let Some((dpi, strips, page)) = drawn.drawing {
            let shown = strips.images();
            let new = PageDrawing {
                strips,
                dpi,
                page,
                identity,
                inks: Vec::new(),
            };
            if let Some(old) = slot.replace(new) {
                self.retire_except(old, &shown);
            }
        }
        if let Some(preview) = drawn.preview {
            self.keep_preview(page, preview);
        }
    }

    /// Gives the drawing of `page` the viewport generation `generation`, at which the viewer core
    /// keeps it.
    pub fn renew(&mut self, page: usize, generation: u64) {
        if let Some(Some(drawing)) = self.drawings.get_mut(page) {
            drawing.identity.viewport_generation = generation;
        }
    }

    /// Lets go of the drawing of `page`, which the viewer core dropped; its page preview stays.
    /// Returns whether the page lost its drawing with no page preview to stand in for it.
    pub fn drop_page(&mut self, page: usize) -> bool {
        let Some(old) = self.drawings.get_mut(page).and_then(Option::take) else {
            return false;
        };
        self.retire(old);
        !self.has_preview(page)
    }

    /// The page ink of the pixels of the drawing of `page` under `mark`, with the box in the
    /// viewport of the pixels that it covers, for a drawing whose box in the viewport is
    /// `drawing_box` ([`PageDrawing::place`]): the pixels that hold any part of the mark, made
    /// the first time that a mark covers them and kept while one does. None while the page has
    /// no drawing or the mark lies off the drawing.
    pub fn mark_ink(
        &mut self,
        page: usize,
        drawing_box: Rect,
        mark: Rect,
    ) -> Option<(Rect, Arc<RenderImage>)> {
        let drawing = self.drawings.get_mut(page)?.as_mut()?;
        let (width, height) = (drawing.strips.width(), drawing.strips.height());
        if drawing_box.width <= 0.0 || drawing_box.height <= 0.0 {
            return None;
        }
        // The drawing's pixels per CSS pixel of its box, along each side.
        let scale = (
            f64::from(width) / drawing_box.width,
            f64::from(height) / drawing_box.height,
        );
        let pixel = |at: f64, scale: f64, most: u32| (at * scale).clamp(0.0, f64::from(most));
        let left = pixel(mark.left - drawing_box.left, scale.0, width).floor() as u32;
        let right = pixel(mark.right() - drawing_box.left, scale.0, width).ceil() as u32;
        let top = pixel(mark.top - drawing_box.top, scale.1, height).floor() as u32;
        let bottom = pixel(mark.bottom() - drawing_box.top, scale.1, height).ceil() as u32;
        if right <= left || bottom <= top {
            return None;
        }
        let pixels = PixelRegion {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        };
        let covered = Rect {
            left: drawing_box.left + f64::from(left) / scale.0,
            top: drawing_box.top + f64::from(top) / scale.1,
            width: f64::from(pixels.width) / scale.0,
            height: f64::from(pixels.height) / scale.1,
        };
        if let Some(ink) = drawing.inks.iter_mut().find(|ink| ink.pixels == pixels) {
            ink.used = true;
            return Some((covered, ink.image.clone()));
        }
        let image = ink_of(&drawing.strips, pixels)?;
        drawing.inks.push(MarkInk {
            pixels,
            image: image.clone(),
            used: true,
        });
        Some((covered, image))
    }

    /// Lets go of the page ink that no mark used since the last call, once the overlays of a
    /// frame took theirs.
    pub fn retire_unused_inks(&mut self) {
        for drawing in self.drawings.iter_mut().flatten() {
            let (used, unused): (Vec<MarkInk>, Vec<MarkInk>) = std::mem::take(&mut drawing.inks)
                .into_iter()
                .partition(|ink| ink.used);
            self.retired.extend(unused.into_iter().map(|ink| ink.image));
            drawing.inks = used
                .into_iter()
                .map(|ink| MarkInk { used: false, ..ink })
                .collect();
        }
    }

    /// The images that the drawings hold now, with their bytes: the strips of the drawings, the
    /// page previews, the page ink, and the images that wait for GPUI to drop them.
    #[must_use]
    pub fn retained(&self) -> RetainedImages {
        let bytes = |image: &Arc<RenderImage>| {
            let size = image.size(0);
            let pixels = u64::try_from(size.width.0).unwrap_or(0)
                * u64::try_from(size.height.0).unwrap_or(0);
            pixels * 4
        };
        let mut retained = RetainedImages::default();
        for drawing in self.drawings.iter().flatten() {
            retained.drawings += 1;
            for image in drawing.strips.images() {
                retained.drawing_images += 1;
                retained.drawing_bytes += bytes(&image);
            }
            for ink in &drawing.inks {
                retained.inks += 1;
                retained.ink_bytes += bytes(&ink.image);
            }
        }
        for preview in self.previews.iter().flatten() {
            retained.previews += 1;
            retained.preview_bytes += bytes(preview);
        }
        retained.retired = self.retired.len();
        retained
    }

    /// Takes the images that the viewport no longer shows, for GPUI to drop from its atlas.
    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    /// Retires the images of `drawing` and its page ink.
    fn retire(&mut self, drawing: PageDrawing) {
        self.retire_except(drawing, &[]);
    }

    /// Retires the images of `drawing` that `shown` does not hold, and its page ink.
    fn retire_except(&mut self, drawing: PageDrawing, shown: &[Arc<RenderImage>]) {
        let gone = drawing
            .strips
            .images()
            .into_iter()
            .filter(|image| !shown.iter().any(|kept| Arc::ptr_eq(kept, image)));
        self.retired.extend(gone);
        self.retired
            .extend(drawing.inks.into_iter().map(|ink| ink.image));
    }

    /// Keeps `preview` as the page preview of `page`, and lets go of the one kept longest when
    /// more than [`PREVIEW_LIMIT`] are kept.
    fn keep_preview(&mut self, page: usize, preview: Arc<RenderImage>) {
        let Some(slot) = self.previews.get_mut(page) else {
            return;
        };
        if let Some(old) = slot.replace(preview) {
            self.retired.push(old);
            self.preview_order.retain(|&kept| kept != page);
        }
        self.preview_order.push_back(page);
        if self.preview_order.len() > PREVIEW_LIMIT
            && let Some(oldest) = self.preview_order.pop_front()
            && let Some(old) = self.previews.get_mut(oldest).and_then(Option::take)
        {
            self.retired.push(old);
        }
    }
}

/// The patch of a page's drawing that a new drawing makes in place of a whole drawing: the strips
/// of the drawing at the new drawing's resolution, and the rows of it that the raster worker
/// draws again.
pub struct Patch {
    strips: Strips,
    rows: PatchRows,
}

/// The rows of a patch that the raster worker draws again.
enum PatchRows {
    /// The changed band, the rows that the layouts since the drawing changed, from `top` to
    /// `bottom` down from the page's top.
    Band { top: Length, bottom: Length },
    /// The rows that a redraw plan draws, after it copied the rows that it keeps and moves.
    Plan(RedrawPlan),
}

impl Patch {
    /// The patch of `strips` in the changed band from `top` to `bottom`.
    #[must_use]
    pub const fn band(strips: Strips, top: Length, bottom: Length) -> Self {
        Self {
            strips,
            rows: PatchRows::Band { top, bottom },
        }
    }

    /// The patch of `strips` that `plan` makes.
    #[must_use]
    pub const fn planned(strips: Strips, plan: RedrawPlan) -> Self {
        Self {
            strips,
            rows: PatchRows::Plan(plan),
        }
    }

    /// The strips of the earlier drawing.
    #[must_use]
    pub const fn strips(&self) -> &Strips {
        &self.strips
    }

    /// The plan of the strips of the new drawing at `dpi`: the regions that the raster worker
    /// draws, and the crops of the earlier drawing's strips that show the other rows.
    ///
    /// # Errors
    ///
    /// Returns an error when a kept or moved row comes from a row off the earlier drawing.
    pub fn plan(&self, dpi: u32) -> Result<StripPlan> {
        let work = self.work(dpi);
        StripPlan::patch(&self.strips, work.moved.as_ref(), &work.drawn)
    }

    /// What the patch does at `dpi`: the rows that it moves and that the rasterizer draws.
    pub(super) fn work(&self, dpi: u32) -> PatchWork {
        match &self.rows {
            PatchRows::Band { top, bottom } => PatchWork {
                moved: None,
                drawn: vec![band_rows(*top, *bottom, dpi, self.strips.height())],
                mode: DrawMode::Band,
                shift_rows: 0,
            },
            PatchRows::Plan(plan) => PatchWork {
                moved: plan.moved.clone(),
                drawn: plan.drawn.clone(),
                mode: DrawMode::ShiftBlit,
                shift_rows: plan.shift_rows(),
            },
        }
    }
}

/// What a patch does to the rows of its earlier drawing: the rows that come from rows of it a
/// number of rows higher, and the rows that the rasterizer draws again, with the patch's mode
/// and the rows that the moved rows move for its timing.
pub(super) struct PatchWork {
    /// The rows that come from rows of the earlier drawing a number of rows higher.
    pub moved: Option<(Range<u32>, i64)>,
    /// The rows that the rasterizer draws again.
    pub drawn: Vec<Range<u32>>,
    /// How the patch draws its page.
    pub mode: DrawMode,
    /// How many rows the moved rows move down.
    pub shift_rows: i64,
}

/// The rows of a drawing `height` rows tall at `dpi` that hold any part of the band from `top`
/// to `bottom` down from the page's top: a whole row is drawn again where the band ends inside
/// it.
fn band_rows(top: Length, bottom: Length, dpi: u32, height: u32) -> Range<u32> {
    let row = |length: Length| {
        (length.points_f64() * f64::from(dpi) / POINTS_PER_INCH).clamp(0.0, f64::from(height))
    };
    let top = row(top).floor() as u32;
    let bottom = (row(bottom).ceil() as u32).max(top);
    top..bottom
}

/// The resolution of the page preview of `page`: the largest whole number of pixels per inch at
/// which the page's longest side is at most [`PREVIEW_LONGEST_SIDE`] pixels, and at least one.
pub(super) fn preview_dpi(page: &Page) -> u32 {
    let longest = page.width().points_f64().max(page.height().points_f64());
    let dpi = f64::from(PREVIEW_LONGEST_SIDE) * POINTS_PER_INCH / longest;
    if dpi.is_finite() && dpi >= 1.0 {
        dpi.floor() as u32
    } else {
        1
    }
}

/// The page ink of the pixels `region` of the page drawing `strips`, which shows the page on
/// white paper: the paper made transparent, and each other pixel given the alpha of its darkness
/// and the color that, laid over white at that alpha, gives the pixel again. Over a mark's color
/// it gives the text the color of a multiply with the mark: black and grey text stay as they are
/// on the mark. The rows come from whichever strips show them. None when the region does not lie
/// inside the drawing.
fn ink_of(strips: &Strips, region: PixelRegion) -> Option<Arc<RenderImage>> {
    let (width, height) = (strips.width(), strips.height());
    if region.x.checked_add(region.width)? > width || region.y.checked_add(region.height)? > height
    {
        return None;
    }
    let columns = region.x as usize * 4..(region.x + region.width) as usize * 4;
    let mut ink = Vec::with_capacity(region.width as usize * region.height as usize * 4);
    for row in region.y..region.y + region.height {
        ink.extend_from_slice(strips.row(row)?.get(columns.clone())?);
    }
    for pixel in ink.as_chunks_mut::<4>().0 {
        let darkness = 255 - pixel[0].min(pixel[1]).min(pixel[2]);
        if darkness == 0 {
            pixel.copy_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let alpha = u32::from(darkness);
        for channel in &mut pixel[..3] {
            let lack = u32::from(255 - *channel) * 255;
            *channel = u8::try_from(255 - (lack + alpha / 2) / alpha).unwrap_or(0);
        }
        pixel[3] = darkness;
    }
    let ink = RgbaImage::from_raw(region.width, region.height, ink)?;
    work::count(Counter::CanvasesUploaded, 1);
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(ink)])))
}

#[cfg(test)]
mod tests {
    use super::{PREVIEW_LIMIT, PageDrawings, ink_of, preview_dpi};
    use crate::latency::FrameIdentity;
    use crate::viewport::strips::{StripPlan, Strips, band_of, filled};
    use f_office::Page;
    use f_office_docs::Rect;
    use f_office_paint::Orientation;
    use f_office_raster::PixelRegion;
    use f_office_units::Length;
    use gpui::RenderImage;
    use image::{Frame, RgbaImage};
    use smallvec::smallvec;
    use std::sync::Arc;

    /// The width and the height in pixels of `image`.
    fn pixel_size(image: &RenderImage) -> (u32, u32) {
        let size = image.size(0);
        (
            u32::try_from(size.width.0).unwrap(),
            u32::try_from(size.height.0).unwrap(),
        )
    }

    /// An image of `width` by `height` pixels, all of the BGRA color `pixel`.
    fn image(width: u32, height: u32, pixel: [u8; 4]) -> Arc<RenderImage> {
        let bytes = pixel.repeat(usize::try_from(width * height).unwrap());
        let buffer = RgbaImage::from_raw(width, height, bytes).unwrap();
        Arc::new(RenderImage::new(smallvec![Frame::new(buffer)]))
    }

    /// The strips of a drawing of one strip, `image`.
    fn strips_of(image: Arc<RenderImage>) -> Strips {
        let (width, height) = pixel_size(&image);
        StripPlan::whole(width, height).strips(&[image]).unwrap()
    }

    /// What a drawing makes of a page of `width` by `height` pixels at 96 dpi: a white drawing,
    /// and a preview of a quarter of its sides.
    fn drawn(width: u32, height: u32) -> super::Drawn {
        super::Drawn {
            drawing: Some((
                96,
                filled(width, height, [255, 255, 255, 255]),
                Arc::new(page(612, 792)),
            )),
            preview: Some(image(width / 4, height / 4, [255, 255, 255, 255])),
        }
    }

    /// An empty page of `width` by `height` points.
    fn page(width: i64, height: i64) -> Page {
        let points = |length| Length::from_points(length).unwrap();
        Page::new(
            points(width),
            points(height),
            Orientation::Portrait,
            Vec::new(),
        )
    }

    #[test]
    fn a_preview_is_drawn_at_most_256_pixels_on_its_longest_side() {
        // Letter: 792 points at 23 pixels per inch are 253 pixels, at 24 they would be 264.
        assert_eq!(preview_dpi(&page(612, 792)), 23);
        assert_eq!(
            f_office_raster::page_size(&page(612, 792), 23).unwrap(),
            (195, 253)
        );
        // A landscape page takes its width; a small page a resolution above the screen's.
        assert_eq!(preview_dpi(&page(842, 595)), 21);
        assert_eq!(preview_dpi(&page(100, 72)), 184);
    }

    #[test]
    fn ink_makes_paper_transparent_and_keeps_black_and_grey() {
        // BGRA: white paper, black ink, a grey edge pixel, and a pure red pixel.
        let bytes = [
            255, 255, 255, 255, 0, 0, 0, 255, 128, 128, 128, 255, 0, 0, 255, 255,
        ];
        let buffer = RgbaImage::from_raw(4, 1, bytes.to_vec()).unwrap();
        let page = strips_of(Arc::new(RenderImage::new(smallvec![Frame::new(buffer)])));
        let whole = PixelRegion {
            x: 0,
            y: 0,
            width: 4,
            height: 1,
        };
        let ink = ink_of(&page, whole).unwrap();
        let ink = ink.as_bytes(0).unwrap();
        assert_eq!(&ink[0..4], &[0, 0, 0, 0], "paper");
        assert_eq!(&ink[4..8], &[0, 0, 0, 255], "black");
        assert_eq!(&ink[8..12], &[0, 0, 0, 127], "grey is black at half alpha");
        assert_eq!(
            &ink[12..16],
            &[0, 0, 255, 255],
            "a full color keeps its color"
        );
        let outside = PixelRegion { x: 3, ..whole };
        assert!(ink_of(&page, outside).is_none(), "a region off the image");
    }

    #[test]
    fn a_mark_takes_the_ink_of_the_pixels_under_it_alone() {
        // A page of 8 by 4 pixels, white with a black right half, shown at twice its size.
        let mut bytes = Vec::new();
        for _ in 0..4 {
            for x in 0..8 {
                bytes.extend(if x < 4 { [255; 4] } else { [0, 0, 0, 255] });
            }
        }
        let buffer = RgbaImage::from_raw(8, 4, bytes).unwrap();
        let mut drawings = PageDrawings::new(1);
        drawings.take(
            0,
            super::Drawn {
                drawing: Some((
                    96,
                    strips_of(Arc::new(RenderImage::new(smallvec![Frame::new(buffer)]))),
                    Arc::new(page(612, 792)),
                )),
                preview: None,
            },
            FrameIdentity::default(),
        );
        let drawing_box = Rect {
            left: 10.0,
            top: 20.0,
            width: 16.0,
            height: 8.0,
        };
        // A mark from 3.5 to 5 pixels across and 1 to 2 down covers pixels 3 and 4 of row 1.
        let mark = Rect {
            left: 17.0,
            top: 22.0,
            width: 3.0,
            height: 2.0,
        };
        let (covered, ink) = drawings.mark_ink(0, drawing_box, mark).unwrap();
        assert_eq!(
            (covered.left, covered.top, covered.width, covered.height),
            (16.0, 22.0, 4.0, 2.0)
        );
        assert_eq!(pixel_size(&ink), (2, 1));
        assert_eq!(
            ink.as_bytes(0).unwrap(),
            &[0, 0, 0, 0, 0, 0, 0, 255],
            "the paper of pixel 3, the black of pixel 4"
        );
        drawings.retire_unused_inks();
        let (_, again) = drawings.mark_ink(0, drawing_box, mark).unwrap();
        assert!(Arc::ptr_eq(&ink, &again), "a mark keeps its ink");
        drawings.retire_unused_inks();
        drawings.retire_unused_inks();
        let retired = drawings.take_retired();
        assert!(
            retired.iter().any(|old| Arc::ptr_eq(old, &ink)),
            "the ink that no mark used goes"
        );
        let off = Rect { left: 40.0, ..mark };
        assert!(
            drawings.mark_ink(0, drawing_box, off).is_none(),
            "off the page"
        );
    }

    #[test]
    fn a_dropped_drawing_leaves_its_preview_and_retires_its_images() {
        let mut drawings = PageDrawings::new(2);
        drawings.take(0, drawn(816, 1056), FrameIdentity::default());
        let images = drawings.drawing(0).unwrap().strips().images();
        assert_eq!(images.len(), 5, "1,056 rows in strips of 256");
        assert!(!drawings.drop_page(0), "the preview stands in");
        assert!(drawings.drawing(0).is_none());
        let shown = drawings.preview(0).expect("the preview stands in");
        assert_eq!(pixel_size(shown), (204, 264));
        let retired = drawings.take_retired();
        assert!(
            images
                .iter()
                .all(|image| retired.iter().any(|old| Arc::ptr_eq(old, image)))
        );

        let without_preview = super::Drawn {
            preview: None,
            ..drawn(816, 1056)
        };
        drawings.take(1, without_preview, FrameIdentity::default());
        assert!(drawings.drop_page(1), "nothing stands in for the drawing");
        assert!(!drawings.drop_page(1), "no drawing to drop");
    }

    #[test]
    fn a_patched_drawing_retires_only_the_images_that_it_no_longer_shows() {
        let mut drawings = PageDrawings::new(1);
        drawings.take(0, drawn(816, 1056), FrameIdentity::default());
        drawings.take_retired();
        let earlier = drawings.drawing(0).unwrap().strips().clone();
        // A band in the second strip: its image stays as two crops, no image goes.
        let plan = StripPlan::patch(&earlier, None, &band_of(300, 330)).unwrap();
        let band = image(816, 30, [0, 0, 0, 255]);
        let patched = plan.strips(&[band]).unwrap();
        let take = |drawings: &mut PageDrawings, strips: Strips| {
            let drawn = super::Drawn {
                drawing: Some((96, strips, Arc::new(page(612, 792)))),
                preview: None,
            };
            drawings.take(0, drawn, FrameIdentity::default());
        };
        take(&mut drawings, patched.clone());
        assert!(
            drawings.take_retired().is_empty(),
            "every image still shows"
        );
        assert!(drawings.drawing(0).unwrap().strips().same_as(&patched));
        // The second strip drawn whole: its earlier image and the band go.
        let plan = StripPlan::patch(&patched, None, &band_of(256, 512)).unwrap();
        let whole = image(816, 256, [0, 0, 0, 255]);
        take(&mut drawings, plan.strips(&[whole]).unwrap());
        assert_eq!(drawings.take_retired().len(), 2);
    }

    #[test]
    fn a_relayout_keeps_drawings_and_forgets_previews_of_changed_pages() {
        let mut drawings = PageDrawings::new(4);
        for page in 0..4 {
            drawings.take(page, drawn(816, 1056), FrameIdentity::default());
        }
        for page in 1..4 {
            drawings.drop_page(page);
        }
        drawings.take_retired();
        drawings.relaid(3, &[0, 1]);
        assert!(drawings.drawing(0).is_some(), "shown until redrawn");
        assert!(
            drawings.preview(1).is_none(),
            "the changed page's preview went"
        );
        assert!(
            drawings.preview(2).is_some(),
            "an unchanged page keeps its preview"
        );
        assert!(drawings.preview(3).is_none(), "the fourth page is gone");
        assert_eq!(
            drawings.take_retired().len(),
            3,
            "the previews of pages 1, 2 and 4"
        );
    }

    #[test]
    fn previews_beyond_the_limit_go_oldest_first() {
        let mut drawings = PageDrawings::new(PREVIEW_LIMIT + 1);
        for page in 0..=PREVIEW_LIMIT {
            drawings.take(page, drawn(300, 300), FrameIdentity::default());
            drawings.drop_page(page);
        }
        assert!(drawings.preview(0).is_none(), "the oldest preview went");
        assert!(drawings.preview(1).is_some());
        assert!(drawings.preview(PREVIEW_LIMIT).is_some());
    }

    #[test]
    fn a_drawing_takes_its_own_resolution_from_the_page_corner() {
        // A Letter page whose box starts at a part of a pixel, drawn at 96 dpi: 816 by 1,056
        // pixels, one CSS pixel each at 100%.
        let mut drawings = PageDrawings::new(1);
        drawings.take(0, drawn(816, 1056), FrameIdentity::default());
        let drawing = drawings.drawing(0).unwrap();
        let page_box = Rect {
            left: 42.25,
            top: 12.5,
            width: 816.4,
            height: 1056.7,
        };
        let place = drawing.place(page_box, 1.0);
        assert_eq!(
            (place.left, place.top, place.width, place.height),
            (42.25, 12.5, 816.0, 1056.0),
            "one CSS pixel for each pixel, from the page's corner"
        );
        // At 150% before the drawing at 144 dpi comes, the drawing at 96 dpi shows larger.
        let place = drawing.place(page_box, 1.5);
        assert_eq!((place.width, place.height), (1224.0, 1584.0));
    }
}
