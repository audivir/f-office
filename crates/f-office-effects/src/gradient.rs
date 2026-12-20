//! The pixels of a gradient effect picture: linear with translucent stops, radial circle or
//! ellipse, rectangular Chebyshev distance, or shape-contour ray-to-boundary, masked by the
//! 8-sample antialiased coverage of the shape's fill outline.

use crate::shadow::{Edge, MOST_EDGES, edges, pixels, rasterize_outline};
use crate::{DrawError, Gradient, GradientKind, GradientStop};

/// The end of the stop-position axis (`1_000_000` millionths).
const STOP_END: f64 = 1_000_000.0;

/// The RGBA pixels of `gradient` in a picture of `size`.
pub(crate) fn draw((width, height): (u32, u32), gradient: &Gradient) -> Result<Vec<u8>, DrawError> {
    if gradient.stops.is_empty() {
        return Err(DrawError::Unfit);
    }
    let columns = usize::try_from(width).map_err(|_| DrawError::Limit)?;
    let rows = usize::try_from(height).map_err(|_| DrawError::Limit)?;
    let covers = rasterize_outline((columns, rows), &gradient.outline)?;
    let boundary = match gradient.kind {
        GradientKind::Shape { .. } => {
            let mut room = MOST_EDGES;
            edges(&gradient.outline.segments, &mut room).ok_or(DrawError::Limit)?
        }
        GradientKind::Linear { .. } | GradientKind::Radial { .. } | GradientKind::Rect { .. } => {
            Vec::new()
        }
    };
    let mut out = Vec::with_capacity(columns.saturating_mul(rows).saturating_mul(4));
    for (row, cover_row) in covers.chunks_exact(columns).enumerate() {
        let row_y = pixel_center(row);
        for (col, &cover) in cover_row.iter().enumerate() {
            if cover <= 0.0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let frac = parameter(&gradient.kind, (pixel_center(col), row_y), &boundary);
            let [red, green, blue, stop_alpha] = sample_stops(&gradient.stops, frac);
            out.extend_from_slice(&[red, green, blue, scale_alpha(stop_alpha, cover)]);
        }
    }
    Ok(out)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "picture dimensions are bounded well below 2^52 pixels"
)]
pub(crate) fn pixel_center(index: usize) -> f64 {
    index as f64 + 0.5
}

/// Evaluates the gradient parameter `t` in `0.0..=1.0` at picture pixel coordinate `(px, py)`.
pub(crate) fn parameter(kind: &GradientKind, (px, py): (f64, f64), boundary: &[Edge]) -> f64 {
    match *kind {
        GradientKind::Linear { start, end } => {
            let (x0, y0) = (pixels(start.x.0), pixels(start.y.0));
            let (dx, dy) = (pixels(end.x.0) - x0, pixels(end.y.0) - y0);
            let len2 = dx * dx + dy * dy;
            if len2 <= 0.0 {
                0.0
            } else {
                (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0)
            }
        }
        GradientKind::Radial { center, rx, ry } => {
            let (cx, cy) = (pixels(center.x.0), pixels(center.y.0));
            let (rx, ry) = (pixels(rx.0), pixels(ry.0));
            if rx <= 0.0 || ry <= 0.0 {
                1.0
            } else {
                let (nx, ny) = ((px - cx) / rx, (py - cy) / ry);
                (nx * nx + ny * ny).sqrt().clamp(0.0, 1.0)
            }
        }
        GradientKind::Rect {
            center,
            left,
            top,
            right,
            bottom,
        } => {
            let (cx, cy) = (pixels(center.x.0), pixels(center.y.0));
            let tx = axis_chebyshev(px, cx, pixels(left.0), pixels(right.0));
            let ty = axis_chebyshev(py, cy, pixels(top.0), pixels(bottom.0));
            tx.max(ty).clamp(0.0, 1.0)
        }
        GradientKind::Shape { center } => {
            let (cx, cy) = (pixels(center.x.0), pixels(center.y.0));
            ray_to_boundary((cx, cy), (px, py), boundary)
        }
    }
}

/// One-dimensional piecewise distance from `center` to `[low, high]`.
fn axis_chebyshev(coord: f64, center: f64, low: f64, high: f64) -> f64 {
    if coord < center && center > low {
        (center - coord) / (center - low)
    } else if coord > center && high > center {
        (coord - center) / (high - center)
    } else {
        0.0
    }
}

/// Ray-to-boundary gradient parameter from `center` through `point` against closed `boundary`.
fn ray_to_boundary(center: (f64, f64), point: (f64, f64), boundary: &[Edge]) -> f64 {
    let (dx, dy) = (point.0 - center.0, point.1 - center.1);
    if dx == 0.0 && dy == 0.0 {
        return 0.0;
    }
    let mut best_scale: Option<f64> = None;
    for &((x1, y1), (x2, y2)) in boundary {
        let (ex, ey) = (x2 - x1, y2 - y1);
        let det = -dx * ey + dy * ex;
        if det.abs() <= 1e-12 {
            continue;
        }
        let (rx, ry) = (x1 - center.0, y1 - center.1);
        let scale = (-rx * ey + ry * ex) / det;
        let seg_t = (dx * ry - dy * rx) / det;
        if scale > 0.0
            && (-1e-9..=1.0 + 1e-9).contains(&seg_t)
            && best_scale.is_none_or(|best| scale < best)
        {
            best_scale = Some(scale);
        }
    }
    match best_scale {
        Some(scale) if scale >= 1.0 => (1.0 / scale).clamp(0.0, 1.0),
        _ => 1.0,
    }
}

/// Linearly interpolates RGBA across sorted `stops` at `t` in `0.0..=1.0`.
pub(crate) fn sample_stops(stops: &[GradientStop], t: f64) -> [u8; 4] {
    let (Some(&first), Some(&last)) = (stops.first(), stops.last()) else {
        return [0, 0, 0, 0];
    };
    let pos = (t * STOP_END).clamp(0.0, STOP_END);
    if pos <= f64::from(first.place) {
        return first.rgba;
    }
    if pos >= f64::from(last.place) {
        return last.rgba;
    }
    let idx = stops.partition_point(|stop| f64::from(stop.place) <= pos);
    let low = stops.get(idx.saturating_sub(1)).copied().unwrap_or(first);
    let high = stops.get(idx).copied().unwrap_or(last);
    let span = f64::from(high.place) - f64::from(low.place);
    if span <= 0.0 {
        return high.rgba;
    }
    let frac = ((pos - f64::from(low.place)) / span).clamp(0.0, 1.0);
    [
        lerp_channel(low.rgba[0], high.rgba[0], frac),
        lerp_channel(low.rgba[1], high.rgba[1], frac),
        lerp_channel(low.rgba[2], high.rgba[2], frac),
        lerp_channel(low.rgba[3], high.rgba[3], frac),
    ]
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "interpolated channel is clamped to 0.0..=255.0"
)]
fn lerp_channel(start: u8, end: u8, frac: f64) -> u8 {
    let value = f64::from(start) + (f64::from(end) - f64::from(start)) * frac;
    (value + 0.5).floor().clamp(0.0, 255.0) as u8
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "scaled alpha is clamped to 0.0..=255.0"
)]
fn scale_alpha(alpha: u8, cover: f64) -> u8 {
    (f64::from(alpha) * cover + 0.5).floor().clamp(0.0, 255.0) as u8
}
