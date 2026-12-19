//! The pixels of a shadow. Its outlines become straight edges in pixels, and each pixel takes
//! the 8 samples of the picture's places: a sample is covered when any outline encloses it by
//! its rule. A pixel's cover, the share of its covered samples, is blurred by a Gaussian across
//! and then down, and the opacity of the blurred cover is the pixel's alpha.

use crate::samples::PLACES;
use crate::{
    AlphaChannel, DrawError, FillRule, InnerShadow, MaskFormat, MaskSource, PictureMask, Place,
    SUBPIXELS, Segment, Shadow, WHOLE,
};

/// The most straight edges that the outlines of a shadow may make.
pub(crate) const MOST_EDGES: usize = 1 << 16;

/// The most straight edges into which one curve is cut.
const MOST_CURVE_EDGES: u32 = 64;

/// The length of a curve's control polygon, in pixels, for each straight edge that it is cut
/// into, up to [`MOST_CURVE_EDGES`].
const CURVE_EDGE_PIXELS: f64 = 2.0;

/// How many standard deviations the blur reaches at each side.
const BLUR_REACH: f64 = 3.0;

/// The widest standard deviation of a blur, in pixels.
pub(crate) const MOST_BLUR_PIXELS: f64 = 4_096.0;

/// The widest stroke along an outline, in pixels.
pub(crate) const MOST_STROKE_PIXELS: f64 = 4_096.0;

/// The steps from no cover to full cover in which a blurred cover becomes an alpha.
const COVER_STEPS: u64 = 1 << 16;

/// A point of the picture in pixels from its top left corner.
type Point = (f64, f64);

/// A straight edge of an outline, from its first point to its second.
pub(crate) type Edge = (Point, Point);

/// The RGBA pixels of `shadow` in a picture of `size`.
pub(crate) fn draw<F>(
    (width, height): (u32, u32),
    shadow: &Shadow,
    max_bytes: u64,
    decode_alpha: F,
) -> Result<Vec<u8>, DrawError>
where
    F: FnOnce(MaskFormat, &[u8], u64) -> Result<AlphaChannel, DrawError>,
{
    let columns = usize::try_from(width).map_err(|_| DrawError::Limit)?;
    let rows = usize::try_from(height).map_err(|_| DrawError::Limit)?;
    let sigma = pixels(shadow.blur.0);
    let dilate = pixels(shadow.dilate.0);
    if !(0.0..=MOST_BLUR_PIXELS).contains(&sigma) || !(0.0..=MOST_BLUR_PIXELS).contains(&dilate) {
        return Err(DrawError::Unfit);
    }
    let outlines = prepare_outlines(&shadow.outlines)?;
    let mask = shadow
        .mask
        .as_ref()
        .map(|mask| resolve_mask(mask, max_bytes, decode_alpha))
        .transpose()?;
    let raw = covers((columns, rows), &outlines, mask.as_ref());
    let dilated = if dilate > 0.0 {
        crate::soft_edge::dilate_mask(&raw, (columns, rows), dilate)
    } else {
        raw
    };
    let covers = blur(dilated, (columns, rows), sigma);
    let opacity = u64::from(shadow.opacity.0.min(WHOLE));
    let [red, green, blue] = shadow.color;
    Ok(covers
        .into_iter()
        .flat_map(|cover| [red, green, blue, alpha(cover, opacity)])
        .collect())
}

/// The RGBA pixels of an inner shadow (`a:innerShdw`) in a picture of `(width, height)`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "sigma is bounded by MOST_BLUR_PIXELS and pad is small"
)]
pub(crate) fn draw_inner(
    (width, height): (u32, u32),
    inner: &InnerShadow,
    max_bytes: u64,
) -> Result<Vec<u8>, DrawError> {
    let columns = usize::try_from(width).map_err(|_| DrawError::Limit)?;
    let rows = usize::try_from(height).map_err(|_| DrawError::Limit)?;
    let sigma = pixels(inner.blur.0);
    let (dx, dy) = (pixels(inner.offset.x.0), pixels(inner.offset.y.0));
    if !(0.0..=MOST_BLUR_PIXELS).contains(&sigma) || !dx.is_finite() || !dy.is_finite() {
        return Err(DrawError::Unfit);
    }
    let outlines = prepare_outlines(&inner.outlines)?;
    let pad = if sigma > 0.0 {
        (BLUR_REACH * sigma).ceil() as usize
    } else {
        0
    };
    let padded = padded_size((columns, rows), pad, max_bytes)?;
    let shape_cover = covers((columns, rows), &outlines, None);
    let shifted = shift_outlines(&outlines, (pad as f64 - dx, pad as f64 - dy));
    let mut exterior = covers(padded, &shifted, None);
    for cover in &mut exterior {
        *cover = 1.0 - *cover;
    }
    let blurred = blur_cropped(&exterior, (columns, rows), pad, sigma);
    let opacity = u64::from(inner.opacity.0.min(WHOLE));
    let [red, green, blue] = inner.color;
    Ok(shape_cover
        .into_iter()
        .zip(blurred)
        .flat_map(|(clip, shadow)| [red, green, blue, alpha(clip * shadow, opacity)])
        .collect())
}

/// Validates and flattens `outlines` into straight edges, fill rules, and half-stroke radii.
fn prepare_outlines(
    outlines: &[crate::Outline],
) -> Result<Vec<(Vec<Edge>, FillRule, f64)>, DrawError> {
    let mut room = MOST_EDGES;
    let mut prepared = Vec::with_capacity(outlines.len());
    for outline in outlines {
        let stroke = pixels(outline.stroke.0);
        if !(0.0..=MOST_STROKE_PIXELS).contains(&stroke) {
            return Err(DrawError::Unfit);
        }
        let segments = edges(&outline.segments, &mut room).ok_or(DrawError::Limit)?;
        prepared.push((segments, outline.rule, stroke / 2.0));
    }
    Ok(prepared)
}

/// Computes the padded raster dimensions `(columns + 2*pad, rows + 2*pad)` within `max_bytes`.
fn padded_size(
    (columns, rows): (usize, usize),
    pad: usize,
    max_bytes: u64,
) -> Result<(usize, usize), DrawError> {
    let extra = pad.checked_mul(2).ok_or(DrawError::Limit)?;
    let padded_cols = columns.checked_add(extra).ok_or(DrawError::Limit)?;
    let padded_rows = rows.checked_add(extra).ok_or(DrawError::Limit)?;
    let pixels = u64::try_from(padded_cols)
        .ok()
        .and_then(|c| c.checked_mul(u64::try_from(padded_rows).ok()?))
        .ok_or(DrawError::Limit)?;
    if pixels.saturating_mul(crate::samples::RGBA) > max_bytes {
        return Err(DrawError::Limit);
    }
    Ok((padded_cols, padded_rows))
}

/// Translates every edge endpoint of `outlines` by `(tx, ty)`.
fn shift_outlines(
    outlines: &[(Vec<Edge>, FillRule, f64)],
    (tx, ty): (f64, f64),
) -> Vec<(Vec<Edge>, FillRule, f64)> {
    outlines
        .iter()
        .map(|(edges, rule, radius)| {
            let moved = edges
                .iter()
                .map(|&((x0, y0), (x1, y1))| ((x0 + tx, y0 + ty), (x1 + tx, y1 + ty)))
                .collect();
            (moved, *rule, *radius)
        })
        .collect()
}

/// Blurs a padded `(columns + 2*pad) × (rows + 2*pad)` field with Gaussian standard deviation
/// `sigma` and returns the cropped `(columns × rows)` interior.
fn blur_cropped(
    padded: &[f64],
    (columns, rows): (usize, usize),
    pad: usize,
    sigma: f64,
) -> Vec<f64> {
    if sigma <= 0.0 || pad == 0 {
        return padded.to_vec();
    }
    let padded_cols = columns + 2 * pad;
    let padded_rows = rows + 2 * pad;
    let kernel = weights(sigma, pad, pad);
    let w0 = kernel.first().copied().unwrap_or(1.0);
    let mut across = vec![0.0_f64; padded_rows * columns];
    for (row, out_row) in across.chunks_mut(columns.max(1)).enumerate() {
        let base = row * padded_cols;
        for (col, cell) in out_row.iter_mut().enumerate() {
            let center = base + col + pad;
            let mut sum = w0 * padded.get(center).copied().unwrap_or(1.0);
            for (d, &w) in kernel.iter().enumerate().skip(1) {
                let left = padded.get(center - d).copied().unwrap_or(1.0);
                let right = padded.get(center + d).copied().unwrap_or(1.0);
                sum += w * (left + right);
            }
            *cell = sum;
        }
    }
    let mut out = vec![0.0_f64; rows * columns];
    for (row, out_row) in out.chunks_mut(columns.max(1)).enumerate() {
        let py = row + pad;
        for (col, cell) in out_row.iter_mut().enumerate() {
            let mut sum = w0 * across.get(py * columns + col).copied().unwrap_or(1.0);
            for (d, &w) in kernel.iter().enumerate().skip(1) {
                let up = across.get((py - d) * columns + col).copied().unwrap_or(1.0);
                let down = across.get((py + d) * columns + col).copied().unwrap_or(1.0);
                sum += w * (up + down);
            }
            *cell = sum;
        }
    }
    out
}

/// Rasterizes `outlines` to 8-sample coverage in `0.0..=1.0` over `(columns, rows)`.
pub(crate) fn rasterize_outlines(
    (columns, rows): (usize, usize),
    outlines: &[crate::Outline],
) -> Result<Vec<f64>, DrawError> {
    let prepared = prepare_outlines(outlines)?;
    Ok(covers((columns, rows), &prepared, None))
}

/// Rasterizes one closed [`crate::Outline`] to 8-sample coverage in `0.0..=1.0` over
/// `(columns, rows)`.
pub(crate) fn rasterize_outline(
    size: (usize, usize),
    outline: &crate::Outline,
) -> Result<Vec<f64>, DrawError> {
    rasterize_outlines(size, std::slice::from_ref(outline))
}

/// `units` 1,024ths of a pixel in pixels.
#[expect(
    clippy::cast_precision_loss,
    reason = "a place in a picture is far below 2^52 1,024ths of a pixel"
)]
pub(crate) fn pixels(units: i64) -> f64 {
    units as f64 / SUBPIXELS as f64
}

/// The point of `place` in pixels.
fn point(place: Place) -> Point {
    (pixels(place.x.0), pixels(place.y.0))
}

/// The straight edges of the contours of `segments`, each contour closed, with `room` the
/// edges that may still be made; `None` when they need more.
pub(crate) fn edges(segments: &[Segment], room: &mut usize) -> Option<Vec<Edge>> {
    let mut contours = Contours {
        edges: Vec::new(),
        room,
        start: None,
        at: None,
    };
    for segment in segments {
        match *segment {
            Segment::MoveTo(place) => contours.move_to(point(place))?,
            Segment::LineTo(place) => contours.line_to(point(place))?,
            Segment::QuadTo(control, end) => {
                let (control, end) = (point(control), point(end));
                let from = contours.from(control);
                // A quadratic curve is the cubic one whose controls lie two thirds of the way
                // from its ends to its control.
                let third = |end: Point| {
                    (
                        end.0 + (control.0 - end.0) * 2.0 / 3.0,
                        end.1 + (control.1 - end.1) * 2.0 / 3.0,
                    )
                };
                contours.curve([from, third(from), third(end), end])?;
            }
            Segment::CubicTo(first, second, end) => {
                let from = contours.from(point(first));
                contours.curve([from, point(first), point(second), point(end)])?;
            }
            Segment::Close => contours.close()?,
        }
    }
    contours.close()?;
    Some(contours.edges)
}

/// The edges of contours as they are made: the contour's first point and the point that the
/// last piece reached, and the edges that may still be made.
struct Contours<'room> {
    edges: Vec<Edge>,
    room: &'room mut usize,
    start: Option<Point>,
    at: Option<Point>,
}

impl Contours<'_> {
    /// Adds `edge`; `None` when no room is left.
    fn push(&mut self, edge: Edge) -> Option<()> {
        *self.room = self.room.checked_sub(1)?;
        self.edges.push(edge);
        Some(())
    }

    /// Closes the contour and starts a new one at `to`.
    fn move_to(&mut self, to: Point) -> Option<()> {
        self.close()?;
        (self.start, self.at) = (Some(to), Some(to));
        Some(())
    }

    /// A straight edge to `to`; the first piece of a contour only starts it there.
    fn line_to(&mut self, to: Point) -> Option<()> {
        match self.at {
            Some(from) => self.push((from, to))?,
            None => self.start = Some(to),
        }
        self.at = Some(to);
        Some(())
    }

    /// Where a curve starts: the point that the last piece reached, or `first` for the first
    /// piece of a contour, which then starts there.
    fn from(&mut self, first: Point) -> Point {
        let from = self.at.unwrap_or(first);
        self.start = self.start.or(Some(from));
        from
    }

    /// The straight edges of the cubic Bézier curve of `controls`.
    fn curve(&mut self, controls: [Point; 4]) -> Option<()> {
        let [mut last, .., end] = controls;
        for next in curve_points(controls) {
            self.push((last, next))?;
            last = next;
        }
        self.at = Some(end);
        Some(())
    }

    /// A straight edge back to the contour's first point, which ends the contour.
    fn close(&mut self) -> Option<()> {
        if let (Some(first), Some(last)) = (self.start, self.at) {
            self.push((last, first))?;
        }
        self.at = self.start;
        Some(())
    }
}

/// The points after the first that cut the cubic Bézier curve of `controls` into straight
/// edges, one for each [`CURVE_EDGE_PIXELS`] of its control polygon, at least one and at most
/// [`MOST_CURVE_EDGES`], at even steps of the curve's parameter.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the count is clamped to 1 to MOST_CURVE_EDGES before the cast"
)]
fn curve_points(controls: [Point; 4]) -> Vec<Point> {
    let [start, first, second, end] = controls;
    let length: f64 = [(start, first), (first, second), (second, end)]
        .iter()
        .map(|&(from, to)| {
            let (across, down) = (to.0 - from.0, to.1 - from.1);
            (across * across + down * down).sqrt()
        })
        .sum();
    let count = (length / CURVE_EDGE_PIXELS)
        .ceil()
        .clamp(1.0, f64::from(MOST_CURVE_EDGES)) as u32;
    (1..=count)
        .map(|step| {
            let done = f64::from(step) / f64::from(count);
            let rest = 1.0 - done;
            let weights = [
                rest * rest * rest,
                3.0 * rest * rest * done,
                3.0 * rest * done * done,
                done * done * done,
            ];
            let mix = |part: fn(Point) -> f64| {
                weights
                    .iter()
                    .zip(controls)
                    .map(|(weight, control)| weight * part(control))
                    .sum::<f64>()
            };
            (mix(|place| place.0), mix(|place| place.1))
        })
        .collect()
}

/// The cover of each pixel of a picture of `size`, row by row: the mean across its 8 samples of
/// `outlines` (1.0 when enclosed by its rule or within its half-stroke radius) composited over
/// `mask` (Porter-Duff `SrcOver`).
fn covers(
    (columns, rows): (usize, usize),
    outlines: &[(Vec<Edge>, FillRule, f64)],
    mask: Option<&ResolvedMask>,
) -> Vec<f64> {
    let mut sums = vec![0.0_f64; columns * rows];
    let mut covered = vec![false; columns];
    let mut crossings = Vec::new();
    for (row, row_sums) in sums.chunks_mut(columns.max(1)).enumerate() {
        for (across, down) in PLACES {
            let y = middle(row) + f64::from(down) / 16.0;
            let offset = f64::from(across) / 16.0;
            mark_outlines(outlines, (y, offset), &mut crossings, &mut covered);
            accumulate_row(row_sums, &covered, mask, (y, offset));
        }
    }
    let samples = f64::from(u8::try_from(PLACES.len()).unwrap_or(u8::MAX));
    for sum in &mut sums {
        *sum /= samples;
    }
    sums
}

/// Marks in `covered` each column enclosed by any of `outlines` or within its stroke radius at
/// sample line `(y, offset)`.
fn mark_outlines(
    outlines: &[(Vec<Edge>, FillRule, f64)],
    (y, offset): (f64, f64),
    crossings: &mut Vec<(f64, i32)>,
    covered: &mut [bool],
) {
    covered.fill(false);
    for (edges, rule, radius) in outlines {
        crossings.clear();
        crossings.extend(edges.iter().filter_map(|edge| crossing(edge, y)));
        crossings.sort_by(|a: &(f64, i32), b| a.0.total_cmp(&b.0));
        mark(crossings, *rule, offset, covered);
        if *radius > 0.0 {
            mark_stroke(edges, *radius, (y, offset), covered);
        }
    }
}

/// Adds one sample's cover (`1.0` where `covered`, else `mask` if present) into `row_sums`.
fn accumulate_row(
    row_sums: &mut [f64],
    covered: &[bool],
    mask: Option<&ResolvedMask>,
    (y, offset): (f64, f64),
) {
    match mask {
        Some(mask) => {
            for (col, (sum, &inside)) in row_sums.iter_mut().zip(covered).enumerate() {
                *sum += if inside {
                    1.0
                } else {
                    mask.sample((middle(col) + offset, y))
                };
            }
        }
        None => {
            for (sum, &inside) in row_sums.iter_mut().zip(covered) {
                *sum += f64::from(u8::from(inside));
            }
        }
    }
}

/// A decoded picture mask ready to sample at any shadow-picture pixel coordinate.
struct ResolvedMask {
    origin: Point,
    u_dx: f64,
    u_dy: f64,
    v_dx: f64,
    v_dy: f64,
    clip: [f64; 4],
    opacity: f64,
    pixels: Option<MaskPixels>,
}

/// The decoded 8-bit alpha channel of a picture mask.
struct MaskPixels {
    width: usize,
    height: usize,
    width_f: f64,
    height_f: f64,
    alphas: Vec<u8>,
}

/// Resolves `mask` into its inverse affine transform and, for an encoded raster image, its
/// decoded alpha channel.
fn resolve_mask<F>(
    mask: &PictureMask,
    max_bytes: u64,
    decode_alpha: F,
) -> Result<ResolvedMask, DrawError>
where
    F: FnOnce(MaskFormat, &[u8], u64) -> Result<AlphaChannel, DrawError>,
{
    let origin = point(mask.origin);
    let across = point(mask.across);
    let down = point(mask.down);
    let (ax, ay) = (across.0 - origin.0, across.1 - origin.1);
    let (bx, by) = (down.0 - origin.0, down.1 - origin.1);
    let det = ax * by - ay * bx;
    if det.abs() <= 1e-12 {
        return Err(DrawError::Unfit);
    }
    let share = |s: crate::Share| f64::from(s.0.min(WHOLE)) / f64::from(WHOLE);
    let pixels = match &mask.source {
        MaskSource::Opaque => None,
        MaskSource::Image { format, data } => {
            let channel = decode_alpha(*format, data, max_bytes)?;
            let width = usize::try_from(channel.width).map_err(|_| DrawError::Limit)?;
            let height = usize::try_from(channel.height).map_err(|_| DrawError::Limit)?;
            if width == 0 || height == 0 || width.checked_mul(height) != Some(channel.alphas.len())
            {
                return Err(DrawError::Unfit);
            }
            #[expect(
                clippy::cast_precision_loss,
                reason = "image dimensions are far below 2^52"
            )]
            let (width_f, height_f) = (width as f64, height as f64);
            Some(MaskPixels {
                width,
                height,
                width_f,
                height_f,
                alphas: channel.alphas,
            })
        }
    };
    Ok(ResolvedMask {
        origin,
        u_dx: by / det,
        u_dy: -bx / det,
        v_dx: -ay / det,
        v_dy: ax / det,
        clip: mask.clip.map(share),
        opacity: share(mask.opacity),
        pixels,
    })
}

impl ResolvedMask {
    /// The alpha cover of the picture mask at shadow-picture pixel `(x, y)`, in `0.0..=1.0`.
    fn sample(&self, (x, y): Point) -> f64 {
        let (dx, dy) = (x - self.origin.0, y - self.origin.1);
        let u = dx * self.u_dx + dy * self.u_dy;
        let v = dx * self.v_dx + dy * self.v_dy;
        let [u_min, v_min, u_max, v_max] = self.clip;
        if u < u_min || u >= u_max || v < v_min || v >= v_max {
            return 0.0;
        }
        let Some(pixels) = &self.pixels else {
            return self.opacity;
        };
        let (x0, x1, tx) = bilinear_axis(u * pixels.width_f - 0.5, pixels.width);
        let (y0, y1, ty) = bilinear_axis(v * pixels.height_f - 0.5, pixels.height);
        let at = |cx: usize, cy: usize| {
            f64::from(
                pixels
                    .alphas
                    .get(cy * pixels.width + cx)
                    .copied()
                    .unwrap_or(0),
            )
        };
        let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx;
        let bot = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx;
        (top + (bot - top) * ty) / 255.0 * self.opacity
    }
}

/// Clamp-to-edge bilinear indices `(lo, hi)` and fraction `t` along one axis of `len` pixels.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "clamped to 0..len - 1 before casting to usize"
)]
pub(crate) fn bilinear_axis(pos: f64, len: usize) -> (usize, usize, f64) {
    let last = len.saturating_sub(1);
    if pos <= 0.0 || last == 0 {
        return (0, 0, 0.0);
    }
    let last_f = last as f64;
    if pos >= last_f {
        return (last, last, 0.0);
    }
    let lo = pos.floor() as usize;
    (lo, (lo + 1).min(last), pos - lo as f64)
}

/// The middle of the pixels of row or column `index`, in pixels.
#[expect(
    clippy::cast_precision_loss,
    reason = "a row or a column is far below 2^52"
)]
fn middle(index: usize) -> f64 {
    index as f64 + 0.5
}

/// Where `edge` crosses the line across the picture at `y`, and the direction in which it
/// winds there: 1 going down, -1 going up. An edge takes its upper end and leaves out its lower
/// one, so that a line through a corner counts each contour once.
fn crossing(&((x0, y0), (x1, y1)): &Edge, y: f64) -> Option<(f64, i32)> {
    let (winding, top, bottom) = if y0 < y1 { (1, y0, y1) } else { (-1, y1, y0) };
    (top <= y && y < bottom).then(|| (x0 + (y - y0) * (x1 - x0) / (y1 - y0), winding))
}

/// Marks in `covered` each column whose sample, `offset` pixels right of the column's middle,
/// `crossings`, sorted from left to right, enclose by `rule`.
fn mark(crossings: &[(f64, i32)], rule: FillRule, offset: f64, covered: &mut [bool]) {
    let mut winding = 0_i32;
    let mut passed = 0;
    for (column, inside) in covered.iter_mut().enumerate() {
        let x = middle(column) + offset;
        while let Some(&(at, turn)) = crossings.get(passed) {
            if at > x {
                break;
            }
            winding += turn;
            passed += 1;
        }
        *inside |= match rule {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding % 2 != 0,
        };
    }
}

/// Marks in `covered` each column whose sample at `(middle(column) + offset, y)` lies within
/// `radius` pixels of any edge of `edges`, giving a round-join stroke along closed contours.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "column bounds are clamped to 0..covered.len() before casting to usize"
)]
fn mark_stroke(edges: &[Edge], radius: f64, (y, offset): (f64, f64), covered: &mut [bool]) {
    let Some(last_col) = covered.len().checked_sub(1) else {
        return;
    };
    let max_col = last_col as f64;
    let radius_sq = radius * radius;
    for &edge @ ((x0, y0), (x1, y1)) in edges {
        if y < y0.min(y1) - radius || y > y0.max(y1) + radius {
            continue;
        }
        let lo = (x0.min(x1) - radius - 0.5 - offset).floor();
        let hi = (x0.max(x1) + radius - 0.5 - offset).ceil();
        if hi < 0.0 || lo > max_col {
            continue;
        }
        let first = lo.clamp(0.0, max_col) as usize;
        let last = hi.clamp(0.0, max_col) as usize;
        let Some(slice) = covered.get_mut(first..=last) else {
            continue;
        };
        for (step, inside) in slice.iter_mut().enumerate() {
            if *inside {
                continue;
            }
            let x = middle(first + step) + offset;
            if segment_distance_sq((x, y), edge) <= radius_sq {
                *inside = true;
            }
        }
    }
}

/// The squared Euclidean distance from `point` to the straight segment `(a, b)`.
fn segment_distance_sq((px, py): Point, ((x0, y0), (x1, y1)): Edge) -> f64 {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len_sq = dx * dx + dy * dy;
    let (cx, cy) = if len_sq <= 0.0 {
        (x0, y0)
    } else {
        let t = (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0);
        (x0 + t * dx, y0 + t * dy)
    };
    let (rx, ry) = (px - cx, py - cy);
    rx * rx + ry * ry
}

/// `covers` of a picture of `size` blurred by a Gaussian of standard deviation `sigma` pixels,
/// which reaches [`BLUR_REACH`] times as far at each side, across and then down. Outside the
/// picture the cover is none.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "sigma is at most MOST_BLUR_PIXELS, so the reach is far below 2^32"
)]
pub(crate) fn blur(covers: Vec<f64>, (columns, rows): (usize, usize), sigma: f64) -> Vec<f64> {
    if sigma <= 0.0 {
        return covers;
    }
    let reach = (BLUR_REACH * sigma).ceil() as usize;
    let weights = weights(sigma, reach, columns.max(rows));
    let across = pass(&covers, &weights, (columns, rows), (1, columns));
    pass(&across, &weights, (rows, columns), (columns, 1))
}

/// The weights of a Gaussian of standard deviation `sigma` at 0, 1 and so on pixels from its
/// middle, up to `used` pixels, as shares of its sum from `reach` pixels on one side to `reach`
/// on the other.
fn weights(sigma: f64, reach: usize, used: usize) -> Vec<f64> {
    let gauss = |distance: usize| {
        let d = middle(distance) - 0.5;
        crate::math::exp_negative(d * d / (2.0 * sigma * sigma))
    };
    let sum = (1..=reach).map(gauss).sum::<f64>() * 2.0 + 1.0;
    (0..=reach.min(used)).map(|d| gauss(d) / sum).collect()
}

/// One pass of the blur along `lines` lines of `length` values each: value `i` of line `l` lies
/// at `l * line_step + i * step` in `values`. A pass across has a step of 1 and lines a row
/// apart, and a pass down a step of a row and lines 1 apart.
fn pass(
    values: &[f64],
    weights: &[f64],
    (length, lines): (usize, usize),
    (step, line_step): (usize, usize),
) -> Vec<f64> {
    let mut out = vec![0.0; values.len()];
    for line in 0..lines {
        for i in 0..length {
            let mut sum = weights.first().copied().unwrap_or(0.0)
                * value(values, line * line_step + i * step);
            for (distance, weight) in weights.iter().enumerate().skip(1) {
                if let Some(before) = i.checked_sub(distance) {
                    sum += weight * value(values, line * line_step + before * step);
                }
                if i + distance < length {
                    sum += weight * value(values, line * line_step + (i + distance) * step);
                }
            }
            if let Some(cell) = out.get_mut(line * line_step + i * step) {
                *cell = sum;
            }
        }
    }
    out
}

/// The value at `at` in `values`, or none outside them.
fn value(values: &[f64], at: usize) -> f64 {
    values.get(at).copied().unwrap_or(0.0)
}

/// The alpha of a pixel of blurred cover `cover` at opacity `opacity` 100,000ths: the cover in
/// [`COVER_STEPS`], times the opacity, of 255, rounded to the nearest level, a half up.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "the cover is clamped to 0 to 1, so the steps are at most COVER_STEPS"
)]
pub(crate) fn alpha(cover: f64, opacity: u64) -> u8 {
    let steps = (cover.clamp(0.0, 1.0) * COVER_STEPS as f64).round() as u64;
    let whole = u64::from(WHOLE) * COVER_STEPS;
    u8::try_from((255 * opacity * steps + whole / 2) / whole).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_the_full_cover_to_the_plateau_of_the_opacity() {
        // 255 times 43% is 109.65, and times 50% 127.5, which rounds up.
        assert_eq!(alpha(1.0, 43_000), 110);
        assert_eq!(alpha(1.0, 50_000), 128);
        assert_eq!(alpha(1.0, 100_000), 255);
        assert_eq!(alpha(0.0, 100_000), 0);
    }

    #[test]
    fn closes_each_contour_and_cuts_curves_into_edges() {
        let place = |x: i64, y: i64| Place {
            x: crate::PixelLength(x * SUBPIXELS),
            y: crate::PixelLength(y * SUBPIXELS),
        };
        let mut room = MOST_EDGES;
        let square = [
            Segment::MoveTo(place(0, 0)),
            Segment::LineTo(place(4, 0)),
            Segment::LineTo(place(4, 4)),
            Segment::LineTo(place(0, 4)),
        ];
        assert_eq!(edges(&square, &mut room).map(|e| e.len()), Some(4));
        let curve = [
            Segment::MoveTo(place(0, 0)),
            Segment::CubicTo(place(10, 0), place(20, 10), place(20, 20)),
            Segment::Close,
        ];
        let cut = edges(&curve, &mut room).unwrap();
        assert!(cut.len() > 10 && cut.len() <= 65, "{}", cut.len());
        let mut little_room = 3;
        assert_eq!(edges(&square, &mut little_room), None);
    }
}
