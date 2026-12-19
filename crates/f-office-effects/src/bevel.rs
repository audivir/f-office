//! 2-D shape bevel rasterization (`a:sp3d/a:bevelT` + `a:scene3d`): evaluates a solid or linear
//! gradient base fill inside an antialiased [`Outline`], computes exact Euclidean distance and
//! outward boundary normal to the flattened contour edges, tilts the surface normal according to
//! the bevel profile, and applies Blinn-Phong directional lighting.

use crate::gradient::sample_stops;
use crate::shadow::{Edge, MOST_EDGES, edges, pixels, rasterize_outline};
use crate::{Bevel, BevelFill, BevelPreset, DrawError, GradientStop, LightRig};

/// One 60,000th-of-a-degree unit per degree (`ST_PositiveFixedAngle`).
const ANGLE_UNITS_PER_DEGREE: f64 = 60_000.0;

/// Flattened boundary segment with an axis-aligned bounding box expanded by the bevel width for
/// fast interior-pixel culling.
struct BoundedEdge {
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

impl BoundedEdge {
    fn from_edge(((ax, ay), (bx, by)): Edge, margin: f64) -> Self {
        Self {
            ax,
            ay,
            bx,
            by,
            min_x: ax.min(bx) - margin,
            max_x: ax.max(bx) + margin,
            min_y: ay.min(by) - margin,
            max_y: ay.max(by) + margin,
        }
    }

    fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.min_x && px <= self.max_x && py >= self.min_y && py <= self.max_y
    }

    /// Returns `(squared_distance, closest_x, closest_y)` from `(px, py)` to this segment.
    fn closest(&self, px: f64, py: f64) -> (f64, f64, f64) {
        let (dx, dy) = (self.bx - self.ax, self.by - self.ay);
        let len2 = dx * dx + dy * dy;
        let t = if len2 <= 0.0 {
            0.0
        } else {
            (((px - self.ax) * dx + (py - self.ay) * dy) / len2).clamp(0.0, 1.0)
        };
        let (cx, cy) = (self.ax + dx * t, self.ay + dy * t);
        let (rx, ry) = (cx - px, cy - py);
        (rx * rx + ry * ry, cx, cy)
    }
}

/// Precomputed directional light entry in `+x right, +y up, +z viewer` coordinates.
struct Light {
    dir: [f64; 3],
    half: [f64; 3],
    diffuse: f64,
    specular: f64,
    shininess: f64,
}

/// Precomputed lighting parameters for a [`LightRig`] rotated by `light_angle_60k`.
struct RigLights {
    ambient: f64,
    lights: [Light; 2],
}

impl RigLights {
    fn of(rig: LightRig, light_angle_60k: i64) -> Self {
        let rad = (f64::from(i32::try_from(light_angle_60k.rem_euclid(21_600_000)).unwrap_or(0))
            / ANGLE_UNITS_PER_DEGREE)
            .to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let rotate = |[lx, ly, lz]: [f64; 3]| -> [f64; 3] {
            normalize([lx * cos_a - ly * sin_a, lx * sin_a + ly * cos_a, lz])
        };
        let make = |raw: [f64; 3], diffuse: f64, specular: f64, shininess: f64| -> Light {
            let dir = rotate(raw);
            let half = normalize([dir[0], dir[1], dir[2] + 1.0]);
            Light {
                dir,
                half,
                diffuse,
                specular,
                shininess,
            }
        };
        match rig {
            LightRig::ThreePt => Self {
                ambient: 0.2566,
                lights: [
                    make([-0.0031, 0.6762, 0.7001], 0.7709, 0.3014, 33.3),
                    make([-0.0050, -0.7528, 0.6170], 0.3752, 0.0517, 33.3),
                ],
            },
            LightRig::Flat => Self {
                ambient: 0.992,
                lights: [
                    make([0.45, 0.45, 0.77], 0.0, 0.07, 48.0),
                    make([-0.45, -0.45, 0.77], 0.0, 0.01, 48.0),
                ],
            },
            LightRig::Balanced => Self {
                ambient: 0.32,
                lights: [
                    make([-0.35, 0.65, 0.67], 0.68, 0.22, 24.0),
                    make([0.40, -0.55, 0.73], 0.30, 0.06, 24.0),
                ],
            },
        }
    }

    /// Evaluates `(diffuse_multiplier, specular_add_0_to_1)` for unit normal `normal`.
    fn shade(&self, normal: [f64; 3]) -> (f64, f64) {
        let mut diff = self.ambient;
        let mut spec = 0.0;
        for light in &self.lights {
            let diffuse_dot = dot(normal, light.dir).max(0.0);
            diff += light.diffuse * diffuse_dot;
            if light.specular > 0.0 {
                let half_dot = dot(normal, light.half).max(0.0);
                spec += light.specular * half_dot.powf(light.shininess);
            }
        }
        (diff, spec)
    }
}

/// Evaluates the RGBA pixels of a 2-D beveled shape in a picture of `size`.
pub(crate) fn draw((width, height): (u32, u32), bevel: &Bevel) -> Result<Vec<u8>, DrawError> {
    if let BevelFill::Linear { stops, .. } = &bevel.fill
        && stops.is_empty()
    {
        return Err(DrawError::Unfit);
    }
    let columns = usize::try_from(width).map_err(|_| DrawError::Limit)?;
    let rows = usize::try_from(height).map_err(|_| DrawError::Limit)?;
    let covers = rasterize_outline((columns, rows), &bevel.outline)?;
    let w_px = pixels(bevel.width.0).max(0.0);
    let h_px = pixels(bevel.height.0).max(0.0);
    let mut room = MOST_EDGES;
    let raw_edges = edges(&bevel.outline.segments, &mut room).ok_or(DrawError::Limit)?;
    let bounded: Vec<BoundedEdge> = raw_edges
        .into_iter()
        .map(|edge| BoundedEdge::from_edge(edge, w_px))
        .collect();
    let rig = RigLights::of(bevel.light_rig, bevel.light_angle_60k);
    let flat_shade = rig.shade([0.0, 0.0, 1.0]);
    let mut out = Vec::with_capacity(columns.saturating_mul(rows).saturating_mul(4));
    for (row, cover_row) in covers.chunks_exact(columns).enumerate() {
        let py = pixel_center(row);
        for (col, &cover) in cover_row.iter().enumerate() {
            if cover <= 0.0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let px = pixel_center(col);
            let base = eval_fill(&bevel.fill, (px, py));
            let (diff, spec) = shade_pixel(
                (px, py),
                &bounded,
                (w_px, h_px, bevel.preset),
                &rig,
                flat_shade,
            );
            out.extend_from_slice(&lit_pixel(base, (diff, spec), cover));
        }
    }
    Ok(out)
}

/// Evaluates diffuse and specular lighting at `(px, py)` given boundary edges and bevel geometry.
fn shade_pixel(
    (px, py): (f64, f64),
    bounded: &[BoundedEdge],
    (w_px, h_px, preset): (f64, f64, BevelPreset),
    rig: &RigLights,
    flat_shade: (f64, f64),
) -> (f64, f64) {
    if w_px <= 0.0 || h_px <= 0.0 {
        return flat_shade;
    }
    let Some((dist, cx, cy)) = nearest_edge((px, py), bounded, w_px) else {
        return flat_shade;
    };
    let u = (dist / w_px).clamp(0.0, 1.0);
    let slope = profile_slope(preset, u, h_px / w_px);
    if slope.abs() <= 1e-6 {
        return flat_shade;
    }
    let (ox, oy) = (cx - px, -(cy - py));
    let olen = (ox * ox + oy * oy).sqrt();
    if olen <= 1e-9 {
        return flat_shade;
    }
    let nz = 1.0 / (1.0 + slope * slope).sqrt();
    let nt = slope * nz;
    let normal = [(ox / olen) * nt, (oy / olen) * nt, nz];
    rig.shade(normal)
}

/// Returns `(distance, closest_x, closest_y)` to the closest boundary edge within `max_dist`.
fn nearest_edge(
    (px, py): (f64, f64),
    bounded: &[BoundedEdge],
    max_dist: f64,
) -> Option<(f64, f64, f64)> {
    let mut best_d2 = max_dist * max_dist;
    let mut best: Option<(f64, f64)> = None;
    for edge in bounded {
        if !edge.contains(px, py) {
            continue;
        }
        let (d2, cx, cy) = edge.closest(px, py);
        if d2 < best_d2 {
            best_d2 = d2;
            best = Some((cx, cy));
        }
    }
    best.map(|(cx, cy)| (best_d2.sqrt(), cx, cy))
}

/// Bevel height-profile slope `dz/dd` at normalized inward distance `u` in `0.0..=1.0`.
fn profile_slope(preset: BevelPreset, u: f64, ratio: f64) -> f64 {
    if u >= 1.0 {
        return 0.0;
    }
    match preset {
        BevelPreset::Circle => {
            let one_minus = 1.0 - u;
            let rad = (1.0 - one_minus * one_minus).max(0.02).sqrt();
            ratio * one_minus / rad
        }
        BevelPreset::Slope => ratio,
        BevelPreset::RelaxedInset => {
            if u < 0.35 {
                let s = (u / 0.35).clamp(0.0, 1.0);
                ratio * (1.0 - s) * 1.2
            } else if u < 0.50 {
                0.0
            } else {
                let s = ((u - 0.50) / 0.50).clamp(0.0, 1.0);
                -ratio * 2.2 * (s * std::f64::consts::PI).sin()
            }
        }
        BevelPreset::SoftRound => {
            let one_minus = 1.0 - u;
            let rad = (1.0 - one_minus * one_minus).max(0.015).sqrt();
            ratio * 0.85 * one_minus / rad
        }
    }
}

/// Evaluates base RGBA of `fill` at picture pixel coordinate `(px, py)`.
fn eval_fill(fill: &BevelFill, (px, py): (f64, f64)) -> [u8; 4] {
    match fill {
        BevelFill::Solid(rgba) => *rgba,
        BevelFill::Linear { start, end, stops } => eval_linear(*start, *end, stops, (px, py)),
    }
}

fn eval_linear(
    start: crate::Place,
    end: crate::Place,
    stops: &[GradientStop],
    (px, py): (f64, f64),
) -> [u8; 4] {
    let (x0, y0) = (pixels(start.x.0), pixels(start.y.0));
    let (dx, dy) = (pixels(end.x.0) - x0, pixels(end.y.0) - y0);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 0.0 {
        0.0
    } else {
        (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0)
    };
    sample_stops(stops, t)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "lit RGB and alpha channels are clamped to 0.0..=255.0"
)]
fn lit_pixel([r, g, b, a]: [u8; 4], (diff, spec): (f64, f64), cover: f64) -> [u8; 4] {
    let add = spec * 255.0;
    let lit = |ch: u8| -> u8 { (f64::from(ch) * diff + add + 0.5).floor().clamp(0.0, 255.0) as u8 };
    let alpha = (f64::from(a) * cover + 0.5).floor().clamp(0.0, 255.0) as u8;
    [lit(r), lit(g), lit(b), alpha]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize([x, y, z]: [f64; 3]) -> [f64; 3] {
    let len = (x * x + y * y + z * z).sqrt();
    if len <= 0.0 {
        [0.0, 0.0, 1.0]
    } else {
        [x / len, y / len, z / len]
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "picture dimensions are bounded well below 2^52 pixels"
)]
fn pixel_center(index: usize) -> f64 {
    index as f64 + 0.5
}
