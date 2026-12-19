//! The drawing of a page as strips: runs of rows of images, each shown from a row of the page
//! down, which together show each row of the page once, top to bottom.
//!
//! The raster worker draws a page in regions of rows, each inside one strip of the page's grid of
//! [`STRIP_ROWS`] rows, and each region it draws becomes an image of its own. A later drawing of
//! the page keeps the rows that its layout keeps, in place or moved by whole rows, as crops of
//! the same images: the UI thread copies no pixel, and GPUI uploads only the regions drawn again.
//! A [`StripPlan`] says which regions a drawing draws and where each of its strips comes from,
//! and keeps the strips and the image bytes of a drawing bounded.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use gpui::RenderImage;

/// The rows of each strip of a page's grid: a region that the raster worker draws lies inside
/// one of them. A multiple of the rasterizer's own strips of 4 rows.
pub const STRIP_ROWS: u32 = 256;

/// The most strips that a drawing of a page holds. A patch that would leave more draws the
/// strips of the grid that hold the most of them again, whole.
pub const STRIP_LIMIT: usize = 32;

/// How many times the bytes of its page's pixels the images of a drawing may hold: a crop keeps
/// its whole image. A patch that would hold more draws strips of the grid again, whole.
pub const IMAGE_BYTES_SHARE: u64 = 2;

/// The bytes of one pixel of a drawing, in GPUI's BGRA order.
const PIXEL_BYTES: u64 = 4;

/// One strip of a page's drawing: the rows `rows` of `image`, shown from the page's row `top`
/// down.
#[derive(Clone, Debug)]
pub struct Strip {
    image: Arc<RenderImage>,
    rows: Range<u32>,
    top: u32,
}

impl Strip {
    /// The image that the strip shows rows of.
    #[must_use]
    pub const fn image(&self) -> &Arc<RenderImage> {
        &self.image
    }

    /// The rows of the image that the strip shows.
    #[must_use]
    pub fn rows(&self) -> Range<u32> {
        self.rows.clone()
    }

    /// The page's row that shows the strip's first row.
    #[must_use]
    pub const fn top(&self) -> u32 {
        self.top
    }

    /// The page's row after the strip's last row.
    #[must_use]
    pub const fn bottom(&self) -> u32 {
        self.top + (self.rows.end - self.rows.start)
    }

    /// Whether `next` shows the rows of the same image that follow the strip's, from the page's
    /// row after the strip's: then the two are one strip.
    fn continues_with(&self, next: &Self) -> bool {
        Arc::ptr_eq(&self.image, &next.image)
            && self.rows.end == next.rows.start
            && self.bottom() == next.top
    }
}

/// The drawing of a page, `width` by `height` pixels, as its strips, top to bottom.
#[derive(Clone, Debug)]
pub struct Strips {
    width: u32,
    height: u32,
    strips: Vec<Strip>,
}

impl Strips {
    /// The width of the drawing in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// The height of the drawing in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The strips, top to bottom.
    #[must_use]
    pub fn strips(&self) -> &[Strip] {
        &self.strips
    }

    /// The BGRA pixels of the page's row `row`, none below the drawing.
    #[must_use]
    pub fn row(&self, row: u32) -> Option<&[u8]> {
        let index = self.strips.partition_point(|strip| strip.bottom() <= row);
        let strip = self.strips.get(index).filter(|strip| strip.top <= row)?;
        let image_row = (strip.rows.start + row - strip.top) as usize;
        let row_bytes = self.width as usize * PIXEL_BYTES as usize;
        let start = image_row * row_bytes;
        strip.image.as_bytes(0)?.get(start..start + row_bytes)
    }

    /// The BGRA pixels of the whole drawing, row by row, as one image of the page would hold
    /// them; none when a row has no pixels.
    #[must_use]
    pub fn pixels(&self) -> Option<Vec<u8>> {
        let mut pixels =
            Vec::with_capacity(self.width as usize * self.height as usize * PIXEL_BYTES as usize);
        for row in 0..self.height {
            pixels.extend_from_slice(self.row(row)?);
        }
        Some(pixels)
    }

    /// Each image that the strips show rows of, once.
    #[must_use]
    pub fn images(&self) -> Vec<Arc<RenderImage>> {
        let mut seen = HashSet::new();
        self.strips
            .iter()
            .filter(|strip| seen.insert(Arc::as_ptr(&strip.image).addr()))
            .map(|strip| strip.image.clone())
            .collect()
    }

    /// Whether `other` shows the same rows of the same images in the same places.
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        self.strips.len() == other.strips.len()
            && self.strips.iter().zip(&other.strips).all(|(one, two)| {
                Arc::ptr_eq(&one.image, &two.image) && one.rows == two.rows && one.top == two.top
            })
    }

    /// The crops of the strips that show the page's rows `rows`, shown from the page's row
    /// `top` down.
    fn crops(&self, rows: Range<u32>, top: u32) -> Result<Vec<Strip>> {
        if rows.end > self.height {
            return Err(anyhow!("the kept rows end below the earlier drawing"));
        }
        let first = self
            .strips
            .partition_point(|strip| strip.bottom() <= rows.start);
        let crops = self
            .strips
            .get(first..)
            .unwrap_or_default()
            .iter()
            .take_while(|strip| strip.top < rows.end)
            .map(|strip| {
                let start = rows.start.max(strip.top);
                let end = rows.end.min(strip.bottom());
                let image_start = strip.rows.start + (start - strip.top);
                Strip {
                    image: strip.image.clone(),
                    rows: image_start..image_start + (end - start),
                    top: top + (start - rows.start),
                }
            })
            .collect();
        Ok(crops)
    }
}

/// Where a strip of a new drawing comes from.
#[derive(Clone, Debug)]
enum Source {
    /// A crop of a strip of the earlier drawing.
    Kept(Strip),
    /// The region of the plan of this index, which the raster worker draws.
    Drawn(usize),
}

/// The plan of a drawing of a page in strips, `width` by `height` pixels: the regions of rows
/// that the raster worker draws, top to bottom, each inside one strip of the page's grid, and
/// where each strip of the drawing comes from.
#[derive(Debug)]
pub struct StripPlan {
    width: u32,
    height: u32,
    regions: Vec<Range<u32>>,
    sources: Vec<Source>,
}

impl StripPlan {
    /// The plan of a whole drawing of a page `width` by `height` pixels: each strip of the
    /// page's grid, drawn.
    #[must_use]
    pub fn whole(width: u32, height: u32) -> Self {
        let regions: Vec<Range<u32>> = (0..grid_strips(height))
            .map(|strip| grid_rows(strip, height))
            .collect();
        let sources = (0..regions.len()).map(Source::Drawn).collect();
        Self {
            width,
            height,
            regions,
            sources,
        }
    }

    /// The plan of a new drawing from `earlier`, the drawing of the page at the same size: the
    /// rows `drawn` are drawn again, the rows of `moved` come from rows of `earlier` a number of
    /// rows higher, and every other row stays where it is. In each strip of the grid that holds
    /// drawn rows, the raster worker draws the rows from the first of them to the last. While the
    /// drawing would hold more than [`STRIP_LIMIT`] strips, or images of more than
    /// [`IMAGE_BYTES_SHARE`] times its page's bytes, it draws the strip of the grid that holds
    /// the most strips again, whole.
    ///
    /// # Errors
    ///
    /// Returns an error when a kept or moved row comes from a row off `earlier`.
    pub fn patch(
        earlier: &Strips,
        moved: Option<&(Range<u32>, i64)>,
        drawn: &[Range<u32>],
    ) -> Result<Self> {
        let mut regions = hulls(drawn, earlier.height);
        loop {
            let plan = Self {
                width: earlier.width,
                height: earlier.height,
                sources: sources(earlier, moved, &regions)?,
                regions,
            };
            if !plan.over_limits() {
                return Ok(plan);
            }
            let Some(crowded) = plan.crowded_strip() else {
                return Ok(plan);
            };
            regions = with_whole_strip(plan.regions, crowded, earlier.height);
        }
    }

    /// The width of the drawing in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// The regions of rows that the raster worker draws, top to bottom.
    #[must_use]
    pub fn regions(&self) -> &[Range<u32>] {
        &self.regions
    }

    /// The rows that the raster worker draws.
    #[must_use]
    pub fn drawn_rows(&self) -> u32 {
        self.regions.iter().map(|rows| rows.end - rows.start).sum()
    }

    /// The rows that come from the earlier drawing, in place or moved, with no copy.
    #[must_use]
    pub fn kept_rows(&self) -> u32 {
        self.height - self.drawn_rows()
    }

    /// The drawing, with `images`, the images of the regions in their order.
    ///
    /// # Errors
    ///
    /// Returns an error when an image lacks or has another size than its region.
    pub fn strips(self, images: &[Arc<RenderImage>]) -> Result<Strips> {
        let strips = self
            .sources
            .into_iter()
            .map(|source| match source {
                Source::Kept(strip) => Ok(strip),
                Source::Drawn(index) => region_strip(&self.regions, images, index, self.width),
            })
            .collect::<Result<Vec<Strip>>>()?;
        Ok(Strips {
            width: self.width,
            height: self.height,
            strips,
        })
    }

    /// Whether the drawing would hold more than [`STRIP_LIMIT`] strips, or images of more than
    /// [`IMAGE_BYTES_SHARE`] times its page's bytes.
    fn over_limits(&self) -> bool {
        let page_bytes = u64::from(self.width) * u64::from(self.height) * PIXEL_BYTES;
        self.sources.len() > STRIP_LIMIT || self.image_bytes() > page_bytes * IMAGE_BYTES_SHARE
    }

    /// The bytes of the images that the drawing would hold: the regions and each image of the
    /// earlier drawing that it keeps a crop of, once.
    fn image_bytes(&self) -> u64 {
        let drawn = u64::from(self.drawn_rows()) * u64::from(self.width) * PIXEL_BYTES;
        let mut seen = HashSet::new();
        let kept: u64 = self
            .sources
            .iter()
            .filter_map(|source| match source {
                Source::Kept(strip) => Some(&strip.image),
                Source::Drawn(_) => None,
            })
            .filter(|image| seen.insert(Arc::as_ptr(image).addr()))
            .map(|image| image_bytes(image))
            .sum();
        drawn + kept
    }

    /// The strip of the grid, not drawn whole yet, that the most strips of the drawing show
    /// rows of, the one nearest the page's top on a tie; none when no strip of the grid shows
    /// rows of more than one.
    fn crowded_strip(&self) -> Option<u32> {
        let mut counts = vec![0_usize; grid_strips(self.height) as usize];
        for source in &self.sources {
            for strip in self.grid_span(source) {
                if let Some(count) = counts.get_mut(strip as usize) {
                    *count += 1;
                }
            }
        }
        let (strip, &count) = counts
            .iter()
            .enumerate()
            .rev()
            .max_by_key(|&(_, count)| *count)?;
        let strip = u32::try_from(strip).ok()?;
        let whole = grid_rows(strip, self.height);
        (count > 1 && !self.regions.contains(&whole)).then_some(strip)
    }

    /// The strips of the grid that the strip of `source` shows rows of.
    fn grid_span(&self, source: &Source) -> Range<u32> {
        let rows = match source {
            Source::Kept(strip) => strip.top..strip.bottom(),
            Source::Drawn(index) => self.regions.get(*index).cloned().unwrap_or(0..0),
        };
        rows.start / STRIP_ROWS..rows.end.div_ceil(STRIP_ROWS)
    }
}

/// The number of strips of the grid of a page `height` pixels tall.
const fn grid_strips(height: u32) -> u32 {
    height.div_ceil(STRIP_ROWS)
}

/// The rows of the strip `strip` of the grid of a page `height` pixels tall.
fn grid_rows(strip: u32, height: u32) -> Range<u32> {
    strip * STRIP_ROWS..((strip + 1) * STRIP_ROWS).min(height)
}

/// The regions that draw the rows `drawn` of a page `height` pixels tall: in each strip of the
/// grid that holds drawn rows, the rows from the first of them to the last, top to bottom.
fn hulls(drawn: &[Range<u32>], height: u32) -> Vec<Range<u32>> {
    let mut hulls: Vec<Option<Range<u32>>> = vec![None; grid_strips(height) as usize];
    for rows in drawn {
        let mut start = rows.start;
        let end = rows.end.min(height);
        while start < end {
            let strip = start / STRIP_ROWS;
            let part = start..end.min(grid_rows(strip, height).end);
            if let Some(hull) = hulls.get_mut(strip as usize) {
                widen(hull, &part);
            }
            start = part.end;
        }
    }
    hulls.into_iter().flatten().collect()
}

/// Widens `hull` to hold `rows`.
fn widen(hull: &mut Option<Range<u32>>, rows: &Range<u32>) {
    *hull = Some(match hull.take() {
        Some(hull) => hull.start.min(rows.start)..hull.end.max(rows.end),
        None => rows.clone(),
    });
}

/// `regions` with the strip `strip` of the grid of a page `height` pixels tall drawn whole.
fn with_whole_strip(regions: Vec<Range<u32>>, strip: u32, height: u32) -> Vec<Range<u32>> {
    let whole = grid_rows(strip, height);
    let mut regions: Vec<Range<u32>> = regions
        .into_iter()
        .filter(|rows| rows.start / STRIP_ROWS != strip)
        .collect();
    let at = regions.partition_point(|rows| rows.start < whole.start);
    regions.insert(at, whole);
    regions
}

/// Where each strip of a new drawing from `earlier` comes from, top to bottom: the regions, and
/// between them the rows of `earlier`, those of `moved` from rows a number of rows higher.
fn sources(
    earlier: &Strips,
    moved: Option<&(Range<u32>, i64)>,
    regions: &[Range<u32>],
) -> Result<Vec<Source>> {
    let mut sources = Vec::new();
    let mut row = 0;
    for (index, region) in regions.iter().enumerate() {
        keep_rows(&mut sources, earlier, row..region.start, moved)?;
        sources.push(Source::Drawn(index));
        row = region.end;
    }
    keep_rows(&mut sources, earlier, row..earlier.height, moved)?;
    Ok(sources)
}

/// Adds to `sources` the crops of `earlier` that show the rows `rows` of the new drawing: the
/// rows of `moved` from rows a number of rows higher, the others from the same rows.
fn keep_rows(
    sources: &mut Vec<Source>,
    earlier: &Strips,
    rows: Range<u32>,
    moved: Option<&(Range<u32>, i64)>,
) -> Result<()> {
    for (part, shift) in moved_parts(rows, moved) {
        let from = i64::from(part.start) - shift;
        let start = u32::try_from(from)
            .map_err(|_| anyhow!("the moved rows come from above the earlier drawing"))?;
        let length = part.end - part.start;
        for crop in earlier.crops(start..start + length, part.start)? {
            push_crop(sources, crop);
        }
    }
    Ok(())
}

/// The parts of `rows`, top to bottom, with the number of rows by which each moved: the part
/// inside the rows of `moved` by its number, the parts outside it by none.
fn moved_parts(rows: Range<u32>, moved: Option<&(Range<u32>, i64)>) -> Vec<(Range<u32>, i64)> {
    let Some((band, shift)) = moved.filter(|(band, shift)| *shift != 0 && !band.is_empty()) else {
        return vec![(rows, 0)];
    };
    let above = rows.start..rows.end.min(band.start);
    let inside = rows.start.max(band.start)..rows.end.min(band.end);
    let below = rows.start.max(band.end)..rows.end;
    [(above, 0), (inside, *shift), (below, 0)]
        .into_iter()
        .filter(|(part, _)| !part.is_empty())
        .collect()
}

/// Adds `crop` to `sources`, as part of the last strip when it continues it.
fn push_crop(sources: &mut Vec<Source>, crop: Strip) {
    if let Some(Source::Kept(last)) = sources.last_mut()
        && last.continues_with(&crop)
    {
        last.rows.end = crop.rows.end;
        return;
    }
    sources.push(Source::Kept(crop));
}

/// The strip of the region `index` of `regions`, with its image among `images`, of a drawing
/// `width` pixels wide.
fn region_strip(
    regions: &[Range<u32>],
    images: &[Arc<RenderImage>],
    index: usize,
    width: u32,
) -> Result<Strip> {
    let (Some(rows), Some(image)) = (regions.get(index), images.get(index)) else {
        return Err(anyhow!("the worker drew too few regions"));
    };
    let size = image.size(0);
    let length = rows.end - rows.start;
    let fits = |pixels: u32, side: i32| i32::try_from(pixels).is_ok_and(|pixels| pixels == side);
    if !fits(width, size.width.0) || !fits(length, size.height.0) {
        return Err(anyhow!("the worker drew a region of another size"));
    }
    Ok(Strip {
        image: image.clone(),
        rows: 0..length,
        top: rows.start,
    })
}

/// The bytes of the pixels of `image`.
fn image_bytes(image: &RenderImage) -> u64 {
    let size = image.size(0);
    let side = |pixels: i32| u64::try_from(pixels).unwrap_or(0);
    side(size.width.0) * side(size.height.0) * PIXEL_BYTES
}

/// The rows from `top` to `bottom` alone, as the drawn rows of a patch in tests.
#[cfg(test)]
pub(super) fn band_of(top: u32, bottom: u32) -> Vec<Range<u32>> {
    std::iter::once(top..bottom).collect()
}

/// A whole drawing of `width` by `height` pixels in tests, all of the BGRA color `pixel`.
#[cfg(test)]
pub(super) fn filled(width: u32, height: u32, pixel: [u8; 4]) -> Strips {
    let plan = StripPlan::whole(width, height);
    let images: Vec<Arc<RenderImage>> = plan
        .regions()
        .iter()
        .map(|rows| {
            let bytes = pixel.repeat(width as usize * (rows.end - rows.start) as usize);
            let buffer = image::RgbaImage::from_raw(width, rows.end - rows.start, bytes)
                .expect("the pixels fill the image");
            Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
                buffer
            )]))
        })
        .collect();
    plan.strips(&images).expect("an image for each region")
}

#[cfg(test)]
mod tests;
