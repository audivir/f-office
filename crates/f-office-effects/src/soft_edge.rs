//! Soft-edged raster pictures (`a:softEdge`): resamples a cropped raster picture (with its
//! optional solid outside border) onto the effect-picture grid, erodes its non-transparent mask by
//! a Euclidean disk of radius `erode`, blurs the eroded mask with a separable Gaussian of standard
//! deviation `blur`, and scales each pixel's alpha channel by the blurred mask.

use crate::params::{FAR_DISTANCE_SQUARED, MOST_BLUR_PIXELS, MOST_STROKE_PIXELS};
use crate::shadow::{bilinear_axis, blur, pixels, rasterize_outline};
use crate::{DrawError, MaskFormat, Rgba, SoftEdge, WHOLE};

/// Draws `soft_edge` into straight RGBA pixels of size `(width, height)`.
pub(crate) fn draw<F>(
    (width, height): (u32, u32),
    soft_edge: &SoftEdge,
    max_bytes: u64,
    decode_rgba: F,
) -> Result<Vec<u8>, DrawError>
where
    F: FnOnce(MaskFormat, &[u8], u64) -> Result<Rgba, DrawError>,
{
    let columns = usize::try_from(width).map_err(|_| DrawError::Limit)?;
    let rows = usize::try_from(height).map_err(|_| DrawError::Limit)?;
    let erode_px = pixels(soft_edge.erode.0);
    let sigma = pixels(soft_edge.blur.0);
    if !(0.0..=MOST_BLUR_PIXELS).contains(&erode_px) || !(0.0..=MOST_BLUR_PIXELS).contains(&sigma) {
        return Err(DrawError::Unfit);
    }
    let border = soft_edge
        .border
        .map(|b| {
            let bw = pixels(b.width.0);
            if !(0.0..=MOST_STROKE_PIXELS).contains(&bw) {
                return Err(DrawError::Unfit);
            }
            Ok((bw, b.color))
        })
        .transpose()?;
    let src = decode_rgba(soft_edge.format, &soft_edge.data, max_bytes)?;
    let src_w = usize::try_from(src.width).map_err(|_| DrawError::Limit)?;
    let src_h = usize::try_from(src.height).map_err(|_| DrawError::Limit)?;
    let expected = src_w
        .checked_mul(src_h)
        .and_then(|n| n.checked_mul(4))
        .ok_or(DrawError::Limit)?;
    if src_w == 0 || src_h == 0 || src.pixels.len() != expected {
        return Err(DrawError::Unfit);
    }

    let mut out = resample_canvas(
        (columns, rows),
        (&src.pixels, src_w, src_h),
        soft_edge.crop,
        border,
    );
    if let Some(clip) = &soft_edge.clip {
        let clip_cover = rasterize_outline((columns, rows), clip)?;
        apply_mask(&mut out, &clip_cover);
    }
    let mask = eroded_mask(&out, (columns, rows), erode_px);
    let blurred = blur(mask, (columns, rows), sigma);
    apply_mask(&mut out, &blurred);
    Ok(out)
}

/// Resamples the cropped source image (and optional outside border) onto a `(columns, rows)` RGBA
/// buffer.
#[expect(
    clippy::cast_precision_loss,
    reason = "picture dimensions are far below 2^52"
)]
fn resample_canvas(
    (columns, rows): (usize, usize),
    (src, src_w, src_h): (&[u8], usize, usize),
    crop: [i32; 4],
    border: Option<(f64, [u8; 3])>,
) -> Vec<u8> {
    let bw = border.map_or(0.0, |(w, _)| w);
    let w_f = columns as f64;
    let h_f = rows as f64;
    let inner_w = w_f - 2.0 * bw;
    let inner_h = h_f - 2.0 * bw;
    let whole = f64::from(WHOLE);
    let [cl, ct, cr, cb] = crop.map(f64::from);
    let u_span = (whole - cl - cr) / whole;
    let v_span = (whole - ct - cb) / whole;
    let u_start = cl / whole;
    let v_start = ct / whole;
    let mut out = vec![0_u8; columns * rows * 4];

    for y in 0..rows {
        let py = y as f64 + 0.5;
        let in_y = inner_h > 0.0 && py >= bw && py < h_f - bw;
        let v = if in_y {
            v_start + ((py - bw) / inner_h) * v_span
        } else {
            -1.0
        };
        for x in 0..columns {
            let px = x as f64 + 0.5;
            let in_x = inner_w > 0.0 && px >= bw && px < w_f - bw;
            let rgba = if in_x && in_y {
                let u = u_start + ((px - bw) / inner_w) * u_span;
                sample_bilinear(src, (src_w, src_h), (u, v))
            } else if let Some((_, color)) = border {
                [color[0], color[1], color[2], 255]
            } else {
                [0, 0, 0, 0]
            };
            let idx = (y * columns + x) * 4;
            if let Some(dst) = out.get_mut(idx..idx + 4) {
                dst.copy_from_slice(&rgba);
            }
        }
    }
    out
}

/// Premultiplied bilinear sample of straight RGBA `src` at normalized coordinates `(u, v)`.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "channel values are clamped to 0..=255 before casting to u8"
)]
pub(crate) fn sample_bilinear(
    src: &[u8],
    (src_w, src_h): (usize, usize),
    (u, v): (f64, f64),
) -> [u8; 4] {
    if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
        return [0, 0, 0, 0];
    }
    let (x0, x1, tx) = bilinear_axis(u * src_w as f64 - 0.5, src_w);
    let (y0, y1, ty) = bilinear_axis(v * src_h as f64 - 0.5, src_h);
    let weights = [
        (x0, y0, (1.0 - tx) * (1.0 - ty)),
        (x1, y0, tx * (1.0 - ty)),
        (x0, y1, (1.0 - tx) * ty),
        (x1, y1, tx * ty),
    ];
    let (mut pr, mut pg, mut pb, mut pa) = (0.0, 0.0, 0.0, 0.0);
    for (cx, cy, w) in weights {
        let idx = (cy * src_w + cx) * 4;
        if let Some(&[r, g, b, a]) = src.get(idx..idx + 4) {
            let af = f64::from(a) / 255.0;
            pr += f64::from(r) * af * w;
            pg += f64::from(g) * af * w;
            pb += f64::from(b) * af * w;
            pa += af * w;
        }
    }
    if pa <= 1e-9 {
        return [0, 0, 0, 0];
    }
    let to_u8 = |val: f64| (val.clamp(0.0, 255.0) + 0.5).floor() as u8;
    [
        to_u8(pr / pa),
        to_u8(pg / pa),
        to_u8(pb / pa),
        to_u8(pa * 255.0),
    ]
}

/// Scratch buffers shared across 1D distance-transform passes.
struct EdtScratch {
    roots: Vec<usize>,
    bounds: Vec<f64>,
    line: Vec<f64>,
    out: Vec<f64>,
}

/// Computes the binary mask after exact Euclidean disk dilation of radius `dilate_px` from
/// pixels whose cover is at least `0.5`.
pub(crate) fn dilate_mask(
    covers: &[f64],
    (columns, rows): (usize, usize),
    dilate_px: f64,
) -> Vec<f64> {
    if columns == 0 || rows == 0 {
        return Vec::new();
    }
    let mut dist = vec![FAR_DISTANCE_SQUARED; columns * rows];
    for (cell, &cover) in dist.iter_mut().zip(covers) {
        if cover >= 0.5 {
            *cell = 0.0;
        }
    }
    let max_dim = columns.max(rows);
    let mut scratch = EdtScratch {
        roots: vec![0_usize; max_dim],
        bounds: vec![0.0_f64; max_dim + 1],
        line: vec![0.0_f64; max_dim],
        out: vec![0.0_f64; max_dim],
    };
    edt_rows(&mut dist, (columns, rows), &mut scratch);
    edt_cols(&mut dist, (columns, rows), &mut scratch);

    let thresh = dilate_px * dilate_px;
    dist.into_iter()
        .zip(covers)
        .map(|(d2, &cover)| if d2 <= thresh { 1.0 } else { cover })
        .collect()
}

/// Computes the binary mask after exact Euclidean disk erosion of radius `erode_px` against both
/// transparent pixels (`alpha == 0`) and the exterior of the `(columns, rows)` canvas.
fn eroded_mask(rgba: &[u8], (columns, rows): (usize, usize), erode_px: f64) -> Vec<f64> {
    let pw = columns + 2;
    let ph = rows + 2;
    let mut dist = vec![0.0_f64; pw * ph];
    for y in 0..rows {
        for x in 0..columns {
            let alpha = rgba.get((y * columns + x) * 4 + 3).copied().unwrap_or(0);
            if alpha > 0
                && let Some(cell) = dist.get_mut((y + 1) * pw + (x + 1))
            {
                *cell = FAR_DISTANCE_SQUARED;
            }
        }
    }

    let max_dim = pw.max(ph);
    let mut scratch = EdtScratch {
        roots: vec![0_usize; max_dim],
        bounds: vec![0.0_f64; max_dim + 1],
        line: vec![0.0_f64; max_dim],
        out: vec![0.0_f64; max_dim],
    };
    edt_rows(&mut dist, (pw, ph), &mut scratch);
    edt_cols(&mut dist, (pw, ph), &mut scratch);

    let thresh = erode_px * erode_px;
    let mut mask = vec![0.0_f64; columns * rows];
    for y in 0..rows {
        for x in 0..columns {
            let d2 = dist.get((y + 1) * pw + (x + 1)).copied().unwrap_or(0.0);
            if d2 > thresh
                && let Some(cell) = mask.get_mut(y * columns + x)
            {
                *cell = 1.0;
            }
        }
    }
    mask
}

/// Horizontal 1D squared EDT pass along each row of `dist`.
fn edt_rows(dist: &mut [f64], (pw, ph): (usize, usize), scratch: &mut EdtScratch) {
    let (Some(out), Some(roots), Some(bounds)) = (
        scratch.out.get_mut(..pw),
        scratch.roots.get_mut(..pw),
        scratch.bounds.get_mut(..=pw),
    ) else {
        return;
    };
    for y in 0..ph {
        let start = y * pw;
        if let Some(row) = dist.get_mut(start..start + pw) {
            dt1d(row, out, roots, bounds);
            row.copy_from_slice(out);
        }
    }
}

/// Vertical 1D squared EDT pass along each column of `dist`.
fn edt_cols(dist: &mut [f64], (pw, ph): (usize, usize), scratch: &mut EdtScratch) {
    let (Some(line), Some(out), Some(roots), Some(bounds)) = (
        scratch.line.get_mut(..ph),
        scratch.out.get_mut(..ph),
        scratch.roots.get_mut(..ph),
        scratch.bounds.get_mut(..=ph),
    ) else {
        return;
    };
    for x in 0..pw {
        for (y, slot) in line.iter_mut().enumerate() {
            *slot = dist.get(y * pw + x).copied().unwrap_or(0.0);
        }
        dt1d(line, out, roots, bounds);
        for (y, &val) in out.iter().enumerate() {
            if let Some(cell) = dist.get_mut(y * pw + x) {
                *cell = val;
            }
        }
    }
}

/// Exact 1D squared Euclidean distance transform (Felzenszwalb-Huttenlocher lower envelope).
fn dt1d(input: &[f64], output: &mut [f64], roots: &mut [usize], bounds: &mut [f64]) {
    if input.is_empty() {
        return;
    }
    dt1d_envelope(input, roots, bounds);
    dt1d_sample(input, output, roots, bounds);
}

/// Builds the lower envelope of parabolas `y = (x - idx)^2 + input[idx]`.
fn dt1d_envelope(input: &[f64], roots: &mut [usize], bounds: &mut [f64]) {
    let mut last = 0_usize;
    if let Some(first_root) = roots.first_mut() {
        *first_root = 0;
    }
    if let Some(first_bound) = bounds.first_mut() {
        *first_bound = -FAR_DISTANCE_SQUARED;
    }
    if let Some(second_bound) = bounds.get_mut(1) {
        *second_bound = FAR_DISTANCE_SQUARED;
    }
    for (pos, &val) in input.iter().enumerate().skip(1) {
        last = push_parabola(input, (pos, val), last, roots, bounds);
    }
}

/// Inserts parabola `(pos, val)` into the lower envelope and returns the updated top index.
#[expect(
    clippy::cast_precision_loss,
    reason = "row and column indices are far below 2^52"
)]
fn push_parabola(
    input: &[f64],
    (pos, val): (usize, f64),
    mut last: usize,
    roots: &mut [usize],
    bounds: &mut [f64],
) -> usize {
    let pos_f = pos as f64;
    loop {
        let root = roots.get(last).copied().unwrap_or(0);
        let root_f = root as f64;
        let root_val = input.get(root).copied().unwrap_or(0.0);
        let split =
            ((val + pos_f * pos_f) - (root_val + root_f * root_f)) / (2.0 * (pos_f - root_f));
        if split <= bounds.get(last).copied().unwrap_or(0.0) {
            if last == 0 {
                return 0;
            }
            last -= 1;
            continue;
        }
        last += 1;
        if let Some(slot) = roots.get_mut(last) {
            *slot = pos;
        }
        if let Some(slot) = bounds.get_mut(last) {
            *slot = split;
        }
        if let Some(slot) = bounds.get_mut(last + 1) {
            *slot = FAR_DISTANCE_SQUARED;
        }
        return last;
    }
}

/// Samples the lower envelope built by [`dt1d_envelope`] at every integer index into `output`.
#[expect(
    clippy::cast_precision_loss,
    reason = "row and column indices are far below 2^52"
)]
fn dt1d_sample(input: &[f64], output: &mut [f64], roots: &[usize], bounds: &[f64]) {
    let mut idx = 0_usize;
    for (pos, dst) in output.iter_mut().enumerate().take(input.len()) {
        let pos_f = pos as f64;
        while bounds.get(idx + 1).copied().unwrap_or(FAR_DISTANCE_SQUARED) < pos_f {
            idx += 1;
        }
        let root = roots.get(idx).copied().unwrap_or(0);
        let root_f = root as f64;
        let root_val = input.get(root).copied().unwrap_or(0.0);
        *dst = (pos_f - root_f) * (pos_f - root_f) + root_val;
    }
}

/// Multiplies each RGBA pixel's alpha channel by the corresponding mask value in `0.0..=1.0`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "scaled alpha is clamped to 0..=255 before casting to u8"
)]
fn apply_mask(rgba: &mut [u8], mask: &[f64]) {
    for (pixel, &factor) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(mask) {
        let scaled = (f64::from(pixel[3]) * factor.clamp(0.0, 1.0) + 0.5).floor();
        pixel[3] = scaled.clamp(0.0, 255.0) as u8;
    }
}
