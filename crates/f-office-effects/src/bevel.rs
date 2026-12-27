//! 2-D shape bevel rasterization (`a:sp3d/a:bevelT` + `a:scene3d`): evaluates a solid or
//! gradient base fill inside an antialiased [`crate::Outline`], computes exact Euclidean distance
//! and outward boundary normal to the flattened contour edges, tilts the surface normal according
//! to the bevel profile, and applies Blinn-Phong directional lighting.

use crate::columns::dot;
use crate::gradient::{parameter, pixel_center, sample_stops};
use crate::math::pow_unit;
use crate::shadow::{Edge, MOST_EDGES, edges, pixels, rasterize_outline};
use crate::trig::{cos_half_turn, sin_cos, sin_half_turn};
use crate::{Angle, Bevel, BevelFill, BevelPreset, DrawError, LightRig};

/// Unrotated specification for one directional light in `+x right, +y up, +z viewer` coordinates.
struct LightSpec {
    dir: [f64; 3],
    diffuse: f64,
    specular: f64,
    shininess: f64,
}

/// Ambient and two-light Blinn-Phong specification for a [`LightRig`].
struct RigSpec {
    ambient: f64,
    lights: [LightSpec; 2],
}

/// Three-point studio rig (`threePt`): key light slightly left of top and secondary fill below,
/// matching the two-light Blinn-Phong response of `a:lightRig rig="threePt"`.
const THREE_PT_RIG: RigSpec = RigSpec {
    ambient: 0.2566,
    lights: [
        LightSpec {
            dir: [-0.0031, 0.6762, 0.7001],
            diffuse: 0.7709,
            specular: 0.3014,
            shininess: 33.3,
        },
        LightSpec {
            dir: [-0.0050, -0.7528, 0.6170],
            diffuse: 0.3752,
            specular: 0.0517,
            shininess: 33.3,
        },
    ],
};

/// Uniform diffuse rig (`flat`): near-unit ambient with gentle top-right and opposing specular
/// highlights, matching `a:lightRig rig="flat"`.
const FLAT_RIG: RigSpec = RigSpec {
    ambient: 0.992,
    lights: [
        LightSpec {
            dir: [0.45, 0.45, 0.77],
            diffuse: 0.0,
            specular: 0.07,
            shininess: 48.0,
        },
        LightSpec {
            dir: [-0.45, -0.45, 0.77],
            diffuse: 0.0,
            specular: 0.01,
            shininess: 48.0,
        },
    ],
};

/// Balanced two-light studio rig (`balanced`): angled top-left key light and lower-right fill,
/// matching `a:lightRig rig="balanced"`.
const BALANCED_RIG: RigSpec = RigSpec {
    ambient: 0.32,
    lights: [
        LightSpec {
            dir: [-0.35, 0.65, 0.67],
            diffuse: 0.68,
            specular: 0.22,
            shininess: 24.0,
        },
        LightSpec {
            dir: [0.40, -0.55, 0.73],
            diffuse: 0.30,
            specular: 0.06,
            shininess: 24.0,
        },
    ],
};

/// Minimum radicand `1 - (1 - u)^2` for `BevelPreset::Circle`, bounding the edge slope at `u = 0`.
const CIRCLE_RADICAND_FLOOR: f64 = 0.02;

/// Minimum radicand `1 - (1 - u)^2` for `BevelPreset::SoftRound`, bounding the edge slope at
/// `u = 0`.
const SOFT_ROUND_RADICAND_FLOOR: f64 = 0.015;

/// Slope scale of `BevelPreset::SoftRound` relative to `BevelPreset::Circle`.
const SOFT_ROUND_SLOPE_SCALE: f64 = 0.85;

/// Normalized inward distance where the outer ramp of `BevelPreset::RelaxedInset` ends.
const RELAXED_INSET_OUTER_END: f64 = 0.35;

/// Slope factor of the outer ramp of `BevelPreset::RelaxedInset`.
const RELAXED_INSET_OUTER_SLOPE: f64 = 1.2;

/// Normalized inward distance where the flat shelf of `BevelPreset::RelaxedInset` ends and the
/// inner groove begins.
const RELAXED_INSET_SHELF_END: f64 = 0.50;

/// Peak negative slope factor of the inner half-sine groove of `BevelPreset::RelaxedInset`.
const RELAXED_INSET_GROOVE_SLOPE: f64 = 2.2;

/// Slopes below this magnitude are treated as flat faces to avoid zero-length normal division.
const FLAT_SLOPE_EPSILON: f64 = 1e-6;

/// Outward edge vectors shorter than this length are treated as degenerate.
const EDGE_NORMAL_EPSILON: f64 = 1e-9;

/// Flattened boundary segment with an axis-aligned bounding box expanded by the bevel width for
/// fast interior-pixel culling.
pub(crate) struct BoundedEdge {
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
    pub(crate) fn from_edge(((ax, ay), (bx, by)): Edge, margin: f64) -> Self {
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

    pub(crate) fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.min_x && px <= self.max_x && py >= self.min_y && py <= self.max_y
    }

    /// Returns `(squared_distance, closest_x, closest_y)` from `(px, py)` to this segment.
    pub(crate) fn closest(&self, px: f64, py: f64) -> (f64, f64, f64) {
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

/// Precomputed lighting parameters for a [`LightRig`] rotated by `light_angle`.
pub(crate) struct RigLights {
    ambient: f64,
    lights: [Light; 2],
}

impl RigLights {
    pub(crate) fn of(rig: LightRig, light_angle: Angle) -> Self {
        let (sin_a, cos_a) = sin_cos(light_angle.0);
        let spec = match rig {
            LightRig::ThreePt => &THREE_PT_RIG,
            LightRig::Flat => &FLAT_RIG,
            LightRig::Balanced => &BALANCED_RIG,
        };
        let make = |light: &LightSpec| -> Light {
            let [lx, ly, lz] = light.dir;
            let dir = normalize([lx * cos_a - ly * sin_a, lx * sin_a + ly * cos_a, lz]);
            let half = normalize([dir[0], dir[1], dir[2] + 1.0]);
            Light {
                dir,
                half,
                diffuse: light.diffuse,
                specular: light.specular,
                shininess: light.shininess,
            }
        };
        Self {
            ambient: spec.ambient,
            lights: [make(&spec.lights[0]), make(&spec.lights[1])],
        }
    }

    /// Evaluates `(diffuse_multiplier, specular_add_0_to_1)` for unit normal `normal`.
    pub(crate) fn shade(&self, normal: [f64; 3]) -> (f64, f64) {
        let mut diff = self.ambient;
        let mut spec = 0.0;
        for light in &self.lights {
            let diffuse_dot = dot(normal, light.dir).max(0.0);
            diff += light.diffuse * diffuse_dot;
            if light.specular > 0.0 {
                let half_dot = dot(normal, light.half).clamp(0.0, 1.0);
                spec += light.specular * pow_unit(half_dot, light.shininess);
            }
        }
        (diff, spec)
    }
}

/// Evaluates the RGBA pixels of a 2-D beveled shape in a picture of `size`.
pub(crate) fn draw((width, height): (u32, u32), bevel: &Bevel) -> Result<Vec<u8>, DrawError> {
    if let BevelFill::Gradient { stops, .. } = &bevel.fill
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
        .iter()
        .map(|&edge| BoundedEdge::from_edge(edge, w_px))
        .collect();
    let rig = RigLights::of(bevel.light_rig, bevel.light_angle);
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
            let base = eval_fill(&bevel.fill, (px, py), &raw_edges);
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
    let slope = BevelProfile::of(preset).slope(u, h_px / w_px);
    if slope.abs() <= FLAT_SLOPE_EPSILON {
        return flat_shade;
    }
    let (ox, oy) = (cx - px, -(cy - py));
    let olen = (ox * ox + oy * oy).sqrt();
    if olen <= EDGE_NORMAL_EPSILON {
        return flat_shade;
    }
    let nz = 1.0 / (1.0 + slope * slope).sqrt();
    let nt = slope * nz;
    let normal = [(ox / olen) * nt, (oy / olen) * nt, nz];
    rig.shade(normal)
}

/// Returns `(distance, closest_x, closest_y)` to the closest boundary edge within `max_dist`.
pub(crate) fn nearest_edge(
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

/// Normalized cross-section profile of a [`BevelPreset`], keeping `height(u)` and `slope(u)`
/// derived from the same formula so the slope is the exact derivative of the height.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BevelProfile(BevelPreset);

impl BevelProfile {
    pub(crate) const fn of(preset: BevelPreset) -> Self {
        Self(preset)
    }

    /// Normalized bevel height `z / h` in `0.0..=1.0` at normalized inward distance `u` in
    /// `0.0..=1.0`. `Circle`, `Slope`, and `SoftRound` meet the interior top at `height(1.0) = 1.0`;
    /// `RelaxedInset` places its raised shelf peak at `height = 1.0`.
    pub(crate) fn height(self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        match self.0 {
            BevelPreset::Circle => circle_height(u),
            BevelPreset::Slope => u,
            BevelPreset::SoftRound => 1.0 - SOFT_ROUND_SLOPE_SCALE * (1.0 - circle_height(u)),
            BevelPreset::RelaxedInset => {
                const OUTER_RISE: f64 = 0.5 * RELAXED_INSET_OUTER_END * RELAXED_INSET_OUTER_SLOPE;
                if u < RELAXED_INSET_OUTER_END {
                    let rem = 1.0 - u / RELAXED_INSET_OUTER_END;
                    1.0 - OUTER_RISE * rem * rem
                } else if u < RELAXED_INSET_SHELF_END {
                    1.0
                } else {
                    let groove_span = 1.0 - RELAXED_INSET_SHELF_END;
                    let s = ((u - RELAXED_INSET_SHELF_END) / groove_span).clamp(0.0, 1.0);
                    1.0 - (RELAXED_INSET_GROOVE_SLOPE * groove_span / std::f64::consts::PI)
                        * (1.0 - cos_half_turn(s))
                }
            }
        }
    }

    /// Bevel height-profile slope `dz/dd` at normalized inward distance `u` in `0.0..=1.0`, the
    /// exact derivative of [`Self::height`] scaled by `ratio = h / w`.
    pub(crate) fn slope(self, u: f64, ratio: f64) -> f64 {
        if u >= 1.0 {
            return 0.0;
        }
        match self.0 {
            BevelPreset::Circle => ratio * circle_slope(u, CIRCLE_RADICAND_FLOOR),
            BevelPreset::Slope => ratio,
            BevelPreset::SoftRound => {
                ratio * SOFT_ROUND_SLOPE_SCALE * circle_slope(u, SOFT_ROUND_RADICAND_FLOOR)
            }
            BevelPreset::RelaxedInset => {
                if u < RELAXED_INSET_OUTER_END {
                    let s = (u / RELAXED_INSET_OUTER_END).clamp(0.0, 1.0);
                    ratio * (1.0 - s) * RELAXED_INSET_OUTER_SLOPE
                } else if u < RELAXED_INSET_SHELF_END {
                    0.0
                } else {
                    let s = ((u - RELAXED_INSET_SHELF_END) / (1.0 - RELAXED_INSET_SHELF_END))
                        .clamp(0.0, 1.0);
                    -ratio * RELAXED_INSET_GROOVE_SLOPE * sin_half_turn(s)
                }
            }
        }
    }
}

fn circle_height(u: f64) -> f64 {
    let one_minus = 1.0 - u;
    (1.0 - one_minus * one_minus).max(0.0).sqrt()
}

fn circle_slope(u: f64, radicand_floor: f64) -> f64 {
    let one_minus = 1.0 - u;
    let rad = (1.0 - one_minus * one_minus).max(radicand_floor).sqrt();
    one_minus / rad
}

/// Evaluates base RGBA of `fill` at picture pixel coordinate `(px, py)`.
fn eval_fill(fill: &BevelFill, point: (f64, f64), boundary: &[Edge]) -> [u8; 4] {
    match fill {
        BevelFill::Solid(rgba) => *rgba,
        BevelFill::Gradient { kind, stops } => {
            sample_stops(stops, parameter(kind, point, boundary))
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "lit RGB and alpha channels are clamped to 0.0..=255.0"
)]
pub(crate) fn lit_pixel([r, g, b, a]: [u8; 4], (diff, spec): (f64, f64), cover: f64) -> [u8; 4] {
    let add = spec * 255.0;
    let lit = |ch: u8| -> u8 { (f64::from(ch) * diff + add + 0.5).floor().clamp(0.0, 255.0) as u8 };
    let alpha = (f64::from(a) * cover + 0.5).floor().clamp(0.0, 255.0) as u8;
    [lit(r), lit(g), lit(b), alpha]
}

pub(crate) fn normalize([x, y, z]: [f64; 3]) -> [f64; 3] {
    let len = (x * x + y * y + z * z).sqrt();
    if len <= 0.0 {
        [0.0, 0.0, 1.0]
    } else {
        [x / len, y / len, z / len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEGREE;

    #[test]
    fn rig_lights_match_platform_trig_and_unit_length() {
        for rig_kind in [LightRig::ThreePt, LightRig::Flat, LightRig::Balanced] {
            let base = RigLights::of(rig_kind, Angle::from_sixty_thousandths(0));
            for deg in [-135, -45, 0, 20, 90, 180, 270, 340] {
                let angle = Angle::from_sixty_thousandths(deg * DEGREE);
                let rotated = RigLights::of(rig_kind, angle);
                let rad = f64::from(i32::try_from(deg).unwrap_or(0)).to_radians();
                let (sin_a, cos_a) = rad.sin_cos();
                for (got, orig) in rotated.lights.iter().zip(&base.lights) {
                    let expected_dir = normalize([
                        orig.dir[0] * cos_a - orig.dir[1] * sin_a,
                        orig.dir[0] * sin_a + orig.dir[1] * cos_a,
                        orig.dir[2],
                    ]);
                    for axis in 0..3 {
                        assert!(
                            (got.dir[axis] - expected_dir[axis]).abs() <= 1e-12,
                            "{rig_kind:?} {deg} deg axis {axis}"
                        );
                    }
                    let len = dot(got.dir, got.dir).sqrt();
                    assert!((len - 1.0).abs() <= 1e-14);
                    let half_len = dot(got.half, got.half).sqrt();
                    assert!((half_len - 1.0).abs() <= 1e-14);
                }
            }
        }
    }

    #[test]
    fn shade_matches_platform_powf_within_math_bound() {
        let normals = [
            [0.0, 0.0, 1.0],
            normalize([0.0, 0.6, 0.8]),
            normalize([0.0, -0.6, 0.8]),
            normalize([0.5, 0.5, 0.7]),
            normalize([-0.7, 0.2, 0.68]),
        ];
        for rig_kind in [LightRig::ThreePt, LightRig::Flat, LightRig::Balanced] {
            for deg in [0, 45, 180] {
                let rig = RigLights::of(rig_kind, Angle::from_sixty_thousandths(deg * DEGREE));
                for normal in normals {
                    let (got_diff, got_spec) = rig.shade(normal);
                    let mut exp_diff = rig.ambient;
                    let mut exp_spec = 0.0;
                    for light in &rig.lights {
                        exp_diff += light.diffuse * dot(normal, light.dir).max(0.0);
                        if light.specular > 0.0 {
                            let h = dot(normal, light.half).clamp(0.0, 1.0);
                            exp_spec += light.specular * h.powf(light.shininess);
                        }
                    }
                    assert!(
                        (got_diff - exp_diff).abs() <= 1e-15,
                        "{rig_kind:?} {deg} diff"
                    );
                    assert!(
                        (got_spec - exp_spec).abs() <= 1e-14 + exp_spec * 1e-11,
                        "{rig_kind:?} {deg} spec: got {got_spec}, expected {exp_spec}"
                    );
                }
            }
        }
    }

    #[test]
    fn relaxed_inset_profile_matches_platform_sin() {
        for step in 0..=20 {
            let u = 0.50 + 0.50 * f64::from(step) / 20.0;
            let got = BevelProfile::of(BevelPreset::RelaxedInset).slope(u, 1.0);
            let s = ((u - 0.50) / 0.50).clamp(0.0, 1.0);
            let expected = if u >= 1.0 {
                0.0
            } else {
                -RELAXED_INSET_GROOVE_SLOPE * (s * std::f64::consts::PI).sin()
            };
            assert!(
                (got - expected).abs() <= 1e-14,
                "u={u}: got {got}, expected {expected}"
            );
        }
    }

    #[test]
    fn bevel_profile_slope_matches_numerical_derivative_for_every_preset() {
        let eps = 1e-7;
        let presets = [
            BevelPreset::Circle,
            BevelPreset::Slope,
            BevelPreset::RelaxedInset,
            BevelPreset::SoftRound,
        ];
        for preset in presets {
            let profile = BevelProfile::of(preset);
            for step in 0..=100 {
                let u = f64::from(step) / 100.0;
                let h = profile.height(u);
                assert!(
                    (0.0..=1.0).contains(&h),
                    "{preset:?} u={u}: height {h} out of 0..=1"
                );
            }
            for step in 2..99 {
                let u = f64::from(step) / 100.0;
                let num = (profile.height(u + eps) - profile.height(u - eps)) / (2.0 * eps);
                let exact = profile.slope(u, 1.0);
                assert!(
                    (num - exact).abs() <= 1e-6,
                    "{preset:?} u={u}: numerical {num} vs slope {exact}"
                );
                for ratio in [0.5, 2.0] {
                    assert!(
                        (profile.slope(u, ratio) - ratio * exact).abs() <= 1e-14,
                        "{preset:?} u={u} ratio={ratio}"
                    );
                }
            }
        }
    }
}
