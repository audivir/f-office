//! Orthographic isometric 3-D shape rendering (`isometricTopUp`, `isometricTopDown`):
//! extrudes a flattened shape contour along local `-Z`, draws camera-facing side walls back to
//! front, and shades the projected top face (with optional top bevel) using a shape-local
//! three-point Phong lighting rig (and the shared rigs from [`crate::bevel`] for other presets).

use crate::bevel::{BoundedEdge, RigLights, lit_pixel, normalize, profile_slope};
use crate::columns::dot;
use crate::gradient::pixel_center;
use crate::shadow::{Edge, MOST_EDGES, edges, pixels};
use crate::trig::sin_cos;
use crate::{Angle, BevelPreset, DrawError, Iso3D, IsoCamera, LightRig};

/// One directional light in shape-local `(x right, y up, z out)` coordinates.
struct IsoLight {
    dir: [f64; 3],
    diffuse: f64,
    specular: f64,
}

/// Shape-local three-point Phong rig (`threePt`, shininess `8`, zero ambient, pure white additive
/// specular in sRGB) rotated around `+Z` by the light-rig direction angle.
const ISO_THREE_PT_LIGHTS: [IsoLight; 3] = [
    IsoLight {
        dir: [-0.28141, 0.70367, 0.65243],
        diffuse: 1.0553,
        specular: 0.3268,
    },
    IsoLight {
        dir: [-0.28883, -0.59524, -0.74984],
        diffuse: 0.9951,
        specular: 0.2714,
    },
    IsoLight {
        dir: [0.22733, -0.72970, 0.64487],
        diffuse: 0.5312,
        specular: 0.1340,
    },
];

/// Lighting model for isometric 3-D shapes.
enum IsoRig {
    LocalThreePt {
        lights: [IsoLight; 3],
        view: [f64; 3],
    },
    Fallback(RigLights),
}

impl IsoRig {
    fn of(rig: LightRig, light_angle: Angle, basis: &Basis) -> Self {
        if rig == LightRig::ThreePt {
            let (sin_a, cos_a) = sin_cos(light_angle.0);
            let lights = ISO_THREE_PT_LIGHTS.map(|light| {
                let [lx, ly, lz] = light.dir;
                let dir = normalize([lx * cos_a - ly * sin_a, lx * sin_a + ly * cos_a, lz]);
                IsoLight {
                    dir,
                    diffuse: light.diffuse,
                    specular: light.specular,
                }
            });
            Self::LocalThreePt {
                lights,
                view: [basis.ex[2], basis.ey[2], basis.ez[2]],
            }
        } else {
            Self::Fallback(RigLights::of(rig, light_angle))
        }
    }

    /// Evaluates `(diffuse_multiplier, specular_add_0_to_1)` for a unit `local_normal`.
    fn shade_local(&self, local_normal: [f64; 3], basis: &Basis) -> (f64, f64) {
        match self {
            Self::LocalThreePt { lights, view } => {
                let mut diff = 0.0;
                let mut spec = 0.0;
                for light in lights {
                    let ndotl = dot(local_normal, light.dir);
                    if ndotl > 0.0 {
                        diff += light.diffuse * ndotl;
                        let two_ndotl = 2.0 * ndotl;
                        let reflect = [
                            two_ndotl * local_normal[0] - light.dir[0],
                            two_ndotl * local_normal[1] - light.dir[1],
                            two_ndotl * local_normal[2] - light.dir[2],
                        ];
                        let rdotv = dot(reflect, *view);
                        if rdotv > 0.0 {
                            let r2 = rdotv * rdotv;
                            let r4 = r2 * r2;
                            spec += light.specular * (r4 * r4);
                        }
                    }
                }
                (diff, spec)
            }
            Self::Fallback(rig) => {
                let [lnx, lny, lnz] = local_normal;
                rig.shade([
                    basis.ex[0] * lnx + basis.ey[0] * lny + basis.ez[0] * lnz,
                    basis.ex[1] * lnx + basis.ey[1] * lny + basis.ez[1] * lnz,
                    basis.ex[2] * lnx + basis.ey[2] * lny + basis.ez[2] * lnz,
                ])
            }
        }
    }
}

/// Fixed-point denominator for integer isometric projection factors.
const ISO_SCALE: i128 = 1_000_000_000;
const ISO_INV_SQRT_2: i128 = 707_106_781;
const ISO_INV_SQRT_6: i128 = 408_248_290;
const ISO_SQRT_2_3: i128 = 816_496_581;

fn iso_mul(value: i128, factor: i128) -> i128 {
    let prod = value * factor;
    let half = ISO_SCALE / 2;
    if prod >= 0 {
        (prod + half) / ISO_SCALE
    } else {
        (prod - half) / ISO_SCALE
    }
}

pub(crate) fn project_plane(camera: IsoCamera, ux: i128, uy: i128) -> (i128, i128) {
    match camera {
        IsoCamera::TopUp => (
            iso_mul(ux - uy, ISO_INV_SQRT_2),
            iso_mul(ux + uy, ISO_INV_SQRT_6),
        ),
        IsoCamera::TopDown => (
            iso_mul(ux + uy, ISO_INV_SQRT_2),
            iso_mul(-ux + uy, ISO_INV_SQRT_6),
        ),
    }
}

pub(crate) fn vertical_drop(dz: i128) -> i128 {
    iso_mul(dz, ISO_SQRT_2_3)
}

pub(crate) fn projected_size(fw: i128, fh: i128, ext: i128) -> (i128, i128) {
    (
        iso_mul(fw + fh, ISO_INV_SQRT_2),
        iso_mul(fw + fh, ISO_INV_SQRT_6) + iso_mul(ext, ISO_SQRT_2_3),
    )
}

/// Exact orthonormal basis `(e_x, e_y, e_z)` in camera coordinates (`+x` right, `+y` up, `+z`
/// toward the viewer) for an isometric orthographic camera.
pub(crate) struct Basis {
    pub(crate) ex: [f64; 3],
    pub(crate) ey: [f64; 3],
    pub(crate) ez: [f64; 3],
}

impl Basis {
    pub(crate) fn of(camera: IsoCamera) -> Self {
        let inv_s2 = std::f64::consts::FRAC_1_SQRT_2;
        let inv_s3 = (1.0_f64 / 3.0).sqrt();
        let inv_s6 = (1.0_f64 / 6.0).sqrt();
        let z_y = (2.0_f64 / 3.0).sqrt();
        match camera {
            IsoCamera::TopUp => Self {
                ex: [inv_s2, inv_s6, -inv_s3],
                ey: [-inv_s2, inv_s6, -inv_s3],
                ez: [0.0, z_y, inv_s3],
            },
            IsoCamera::TopDown => Self {
                ex: [inv_s2, -inv_s6, inv_s3],
                ey: [inv_s2, inv_s6, -inv_s3],
                ez: [0.0, z_y, inv_s3],
            },
        }
    }

    /// Projects a shape-local y-up point `(lx, ly, lz)` into camera coordinates `(cx, cy_up, cz)`.
    fn project(&self, [lx, ly, lz]: [f64; 3]) -> [f64; 3] {
        [
            self.ex[0] * lx + self.ey[0] * ly + self.ez[0] * lz,
            self.ex[1] * lx + self.ey[1] * ly + self.ez[1] * lz,
            self.ex[2] * lx + self.ey[2] * ly + self.ez[2] * lz,
        ]
    }

    /// Maps a local 2-D vector `(nx, ny)` (y-up) into camera coordinates.
    fn dir(&self, nx: f64, ny: f64) -> [f64; 3] {
        [
            self.ex[0] * nx + self.ey[0] * ny,
            self.ex[1] * nx + self.ey[1] * ny,
            self.ex[2] * nx + self.ey[2] * ny,
        ]
    }

    /// Inverse 2×2 affine transform mapping camera `(cx, cy_up)` on the `z = z0` plane back to
    /// shape-local y-up `(lx, ly)`.
    fn unproject_top(&self, cx: f64, cy_up: f64, z0: f64) -> Option<(f64, f64)> {
        let rx = cx - self.ez[0] * z0;
        let ry = cy_up - self.ez[1] * z0;
        let det = self.ex[0] * self.ey[1] - self.ey[0] * self.ex[1];
        if det.abs() <= 1e-12 {
            return None;
        }
        Some((
            (rx * self.ey[1] - self.ey[0] * ry) / det,
            (self.ex[0] * ry - rx * self.ex[1]) / det,
        ))
    }
}

/// Evaluates the RGBA pixels of an isometric 3-D shape inside a picture of `(width, height)`.
pub(crate) fn draw((width, height): (u32, u32), iso: &Iso3D) -> Result<Vec<u8>, DrawError> {
    let columns = usize::try_from(width).map_err(|_| DrawError::Limit)?;
    let rows = usize::try_from(height).map_err(|_| DrawError::Limit)?;
    let mut room = MOST_EDGES;
    let raw_edges = edges(&iso.outline.segments, &mut room).ok_or(DrawError::Limit)?;
    if raw_edges.is_empty() {
        return Err(DrawError::Unfit);
    }
    let Some((local_edges, center)) = local_yup_edges(&raw_edges) else {
        return Err(DrawError::Unfit);
    };
    let basis = Basis::of(iso.camera);
    let ext_px = pixels(iso.extrusion_height.0).max(0.0);
    let bevel_px = iso
        .bevel
        .map(|(w, h, p)| (pixels(w.0).max(0.0), pixels(h.0).max(0.0), p));
    let bevel_h = bevel_px.map_or(0.0, |(_, h, _)| h);
    let top_z = 0.0;
    let wall_top = -bevel_h;
    let wall_bot = -(bevel_h + ext_px);
    let winding = signed_area(&local_edges);
    let (tx, ty) = projection_offset(&local_edges, &basis, (top_z, wall_bot), center);
    let rig = IsoRig::of(iso.light_rig, iso.light_angle, &basis);
    let walls = visible_walls(
        &local_edges,
        winding,
        &basis,
        (wall_top, wall_bot),
        (tx, ty),
    );
    let bounded: Vec<BoundedEdge> = local_edges
        .iter()
        .map(|&e| BoundedEdge::from_edge(e, bevel_px.map_or(0.0, |(w, _, _)| w)))
        .collect();
    let flat_shade = rig.shade_local([0.0, 0.0, 1.0], &basis);
    let mut out = vec![0_u8; columns.saturating_mul(rows).saturating_mul(4)];
    let edge_rows = EdgeRows::build(&local_edges, bevel_px.map_or(0.0, |(w, _, _)| w))
        .ok_or(DrawError::Limit)?;
    check_work_budget((columns, rows), &walls, &edge_rows, bevel_px.is_some())?;
    paint_walls(&mut out, (columns, rows), &walls, iso.fill, &rig, &basis);
    paint_top(
        &mut out,
        (columns, rows),
        (&local_edges, &bounded, &edge_rows),
        (&basis, top_z, (tx, ty)),
        TopSurface {
            fill: iso.fill,
            bevel: bevel_px,
            camera: iso.camera,
            rig: &rig,
            flat_shade,
        },
    );
    Ok(out)
}

/// Number of horizontal `y`-buckets used to bound per-pixel edge queries.
const EDGE_BUCKETS: usize = 256;
const EDGE_BUCKETS_F64: f64 = 256.0;

/// Maximum total edge references across all `y`-buckets.
const MAX_BUCKET_ENTRIES: usize = 1 << 20;

/// Maximum estimated `(pixels * edge_checks)` work for a single isometric picture.
const MAX_ISO_WORK: usize = 512_000_000;

/// Horizontal `y`-bucket index over shape-local edges and expanded bevel bounds so point-in-polygon
/// and nearest-edge queries walk only edges touching the query row.
struct EdgeRows {
    y_min: f64,
    inv_span: f64,
    /// CSR offsets into `poly_indices` and `bevel_indices` (length `EDGE_BUCKETS + 1`).
    poly_offsets: Vec<usize>,
    poly_indices: Vec<usize>,
    bevel_offsets: Vec<usize>,
    bevel_indices: Vec<usize>,
}

impl EdgeRows {
    fn build(edges: &[Edge], margin: f64) -> Option<Self> {
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for &((_, ay), (_, by)) in edges {
            min_y = min_y.min(ay).min(by);
            max_y = max_y.max(ay).max(by);
        }
        let y_min = min_y - margin;
        let span = (max_y + margin) - y_min;
        if !y_min.is_finite() || span <= 0.0 {
            return None;
        }
        #[expect(clippy::cast_precision_loss, reason = "EDGE_BUCKETS is 256")]
        let inv_span = EDGE_BUCKETS as f64 / span;
        let (poly_offsets, poly_indices) = bucket_edges(edges, 0.0, y_min, inv_span)?;
        let (bevel_offsets, bevel_indices) = if margin > 0.0 {
            bucket_edges(edges, margin, y_min, inv_span)?
        } else {
            (vec![0; EDGE_BUCKETS + 1], Vec::new())
        };
        Some(Self {
            y_min,
            inv_span,
            poly_offsets,
            poly_indices,
            bevel_offsets,
            bevel_indices,
        })
    }

    fn bucket(&self, y: f64) -> Option<usize> {
        let raw = ((y - self.y_min) * self.inv_span).floor();
        if !raw.is_finite() || raw < 0.0 || raw >= EDGE_BUCKETS_F64 {
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "raw is finite in 0..EDGE_BUCKETS"
        )]
        Some(raw as usize)
    }

    fn poly_row(&self, y: f64) -> &[usize] {
        let Some(b) = self.bucket(y) else {
            return &[];
        };
        let (Some(&start), Some(&end)) = (self.poly_offsets.get(b), self.poly_offsets.get(b + 1))
        else {
            return &[];
        };
        self.poly_indices.get(start..end).unwrap_or_default()
    }

    fn bevel_row(&self, y: f64) -> &[usize] {
        let Some(b) = self.bucket(y) else {
            return &[];
        };
        let (Some(&start), Some(&end)) = (self.bevel_offsets.get(b), self.bevel_offsets.get(b + 1))
        else {
            return &[];
        };
        self.bevel_indices.get(start..end).unwrap_or_default()
    }
}

fn edge_bucket_range(
    (ay, by): (f64, f64),
    (margin, y_min, inv_span): (f64, f64, f64),
) -> (usize, usize) {
    let last = EDGE_BUCKETS_F64 - 1.0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..EDGE_BUCKETS"
    )]
    let lo = (((ay.min(by) - margin - y_min) * inv_span).floor() - 1.0).clamp(0.0, last) as usize;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..EDGE_BUCKETS"
    )]
    let hi = (((ay.max(by) + margin - y_min) * inv_span).floor() + 1.0).clamp(0.0, last) as usize;
    (lo, hi)
}

fn count_bucket_edges(edges: &[Edge], params: (f64, f64, f64)) -> Option<(Vec<usize>, usize)> {
    let mut counts = vec![0_usize; EDGE_BUCKETS];
    let mut total = 0_usize;
    for &((_, ay), (_, by)) in edges {
        let (lo, hi) = edge_bucket_range((ay, by), params);
        total = total.checked_add(hi - lo + 1)?;
        if total > MAX_BUCKET_ENTRIES {
            return None;
        }
        for c in counts.get_mut(lo..=hi).unwrap_or_default() {
            *c += 1;
        }
    }
    Some((counts, total))
}

fn bucket_edges(
    edges: &[Edge],
    margin: f64,
    y_min: f64,
    inv_span: f64,
) -> Option<(Vec<usize>, Vec<usize>)> {
    let params = (margin, y_min, inv_span);
    let (counts, total) = count_bucket_edges(edges, params)?;
    let mut offsets = Vec::with_capacity(EDGE_BUCKETS + 1);
    offsets.push(0);
    let mut acc = 0_usize;
    for c in counts {
        acc += c;
        offsets.push(acc);
    }
    let mut cursor = offsets.get(..EDGE_BUCKETS)?.to_vec();
    let mut indices = vec![0_usize; total];
    for (idx, &((_, ay), (_, by))) in edges.iter().enumerate() {
        let (lo, hi) = edge_bucket_range((ay, by), params);
        for c in cursor.get_mut(lo..=hi).unwrap_or_default() {
            if let Some(slot) = indices.get_mut(*c) {
                *slot = idx;
            }
            *c += 1;
        }
    }
    Some((offsets, indices))
}

fn check_work_budget(
    (columns, rows): (usize, usize),
    walls: &[WallQuad],
    edge_rows: &EdgeRows,
    has_bevel: bool,
) -> Result<(), DrawError> {
    let mut wall_work = 0_usize;
    for wall in walls {
        let w = ceil_clamp(wall.max_x, columns).saturating_sub(floor_clamp(wall.min_x, columns));
        let h = ceil_clamp(wall.max_y, rows).saturating_sub(floor_clamp(wall.min_y, rows));
        wall_work = wall_work.saturating_add(w.saturating_mul(h));
    }
    let avg_poly = (edge_rows.poly_indices.len() / EDGE_BUCKETS).max(1);
    let avg_bevel = (edge_rows.bevel_indices.len() / EDGE_BUCKETS).max(1);
    let evals = if has_bevel { 30_usize } else { 1_usize };
    let per_pixel = if has_bevel {
        avg_poly.saturating_add(avg_bevel).saturating_mul(evals)
    } else {
        avg_poly
    };
    let top_work = columns.saturating_mul(rows).saturating_mul(per_pixel);
    if wall_work.saturating_add(top_work) > MAX_ISO_WORK {
        return Err(DrawError::Limit);
    }
    Ok(())
}

/// Converts outline edges (y-down pixel space) into shape-local y-up coordinates centered at the
/// outline's tight bounding-box center `(cx, cy)`.
fn local_yup_edges(raw: &[Edge]) -> Option<(Vec<Edge>, (f64, f64))> {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &((ax, ay), (bx, by)) in raw {
        for (x, y) in [(ax, ay), (bx, by)] {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    if !min_x.is_finite() || max_x <= min_x || max_y <= min_y {
        return None;
    }
    let cx = f64::midpoint(min_x, max_x);
    let cy = f64::midpoint(min_y, max_y);
    let local = raw
        .iter()
        .map(|&((ax, ay), (bx, by))| ((ax - cx, cy - ay), (bx - cx, cy - by)))
        .collect();
    Some((local, (cx, cy)))
}

fn signed_area(edges: &[Edge]) -> f64 {
    edges
        .iter()
        .map(|&((ax, ay), (bx, by))| ax * by - bx * ay)
        .sum::<f64>()
        * 0.5
}

fn projection_offset(
    edges: &[Edge],
    basis: &Basis,
    (top_z, bot_z): (f64, f64),
    (center_x, center_y): (f64, f64),
) -> (f64, f64) {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &((ax, ay), (bx, by)) in edges {
        for (lx, ly) in [(ax, ay), (bx, by)] {
            for z in [top_z, bot_z] {
                let p = basis.project([lx, ly, z]);
                min_x = min_x.min(p[0]);
                max_x = max_x.max(p[0]);
                min_y = min_y.min(p[1]);
                max_y = max_y.max(p[1]);
            }
        }
    }
    let offset_x = center_x - f64::midpoint(min_x, max_x);
    let offset_y = center_y + f64::midpoint(min_y, max_y);
    (offset_x, offset_y)
}

struct WallQuad {
    depth: f64,
    local_normal: [f64; 3],
    poly: [(f64, f64); 4],
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

fn visible_walls(
    edges: &[Edge],
    winding: f64,
    basis: &Basis,
    (top_z, bot_z): (f64, f64),
    (tx, ty): (f64, f64),
) -> Vec<WallQuad> {
    if (top_z - bot_z).abs() <= 1e-6 {
        return Vec::new();
    }
    let sign = if winding >= 0.0 { 1.0 } else { -1.0 };
    let mut walls = Vec::new();
    for &((ax, ay), (bx, by)) in edges {
        let (dx, dy) = (bx - ax, by - ay);
        let len = dx.hypot(dy);
        if len <= 1e-9 {
            continue;
        }
        // Outward normal in local y-up coordinates.
        let (nx, ny) = (dy / len * sign, -dx / len * sign);
        let normal = basis.dir(nx, ny);
        if normal[2] <= 0.0 {
            continue;
        }
        let top_a = basis.project([ax, ay, top_z]);
        let top_b = basis.project([bx, by, top_z]);
        let bot_b = basis.project([bx, by, bot_z]);
        let bot_a = basis.project([ax, ay, bot_z]);
        let depth = (top_a[2] + top_b[2] + bot_b[2] + bot_a[2]) * 0.25;
        let to_screen = |p: [f64; 3]| (tx + p[0], ty - p[1]);
        let poly = [
            to_screen(top_a),
            to_screen(top_b),
            to_screen(bot_b),
            to_screen(bot_a),
        ];
        let min_x = poly.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let max_x = poly.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        let min_y = poly.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let max_y = poly.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        walls.push(WallQuad {
            depth,
            local_normal: [nx, ny, 0.0],
            poly,
            min_x,
            max_x,
            min_y,
            max_y,
        });
    }
    walls.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    walls
}

fn paint_walls(
    out: &mut [u8],
    (columns, rows): (usize, usize),
    walls: &[WallQuad],
    fill: [u8; 4],
    rig: &IsoRig,
    basis: &Basis,
) {
    for wall in walls {
        let shade = rig.shade_local(wall.local_normal, basis);
        let col_lo = floor_clamp(wall.min_x, columns);
        let col_hi = ceil_clamp(wall.max_x, columns);
        let row_lo = floor_clamp(wall.min_y, rows);
        let row_hi = ceil_clamp(wall.max_y, rows);
        let lit = lit_pixel(fill, shade, 1.0);
        for row in row_lo..row_hi {
            let py = pixel_center(row);
            for col in col_lo..col_hi {
                let px = pixel_center(col);
                if inside_quad(px, py, &wall.poly) {
                    write_pixel(out, row * columns + col, lit);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct TopSurface<'a> {
    fill: [u8; 4],
    bevel: Option<(f64, f64, BevelPreset)>,
    camera: IsoCamera,
    rig: &'a IsoRig,
    flat_shade: (f64, f64),
}

/// `(dlx/dz, dly/dz)` local shift of an orthographic camera ray per unit local `+z`.
pub(crate) fn top_ray_dir(camera: IsoCamera) -> (f64, f64) {
    let ray_x = match camera {
        IsoCamera::TopUp => -1.0,
        IsoCamera::TopDown => 1.0,
    };
    (ray_x, -1.0)
}

fn paint_top(
    out: &mut [u8],
    (columns, rows): (usize, usize),
    (local_edges, bounded, edge_rows): (&[Edge], &[BoundedEdge], &EdgeRows),
    (basis, top_z, (tx, ty)): (&Basis, f64, (f64, f64)),
    surface: TopSurface<'_>,
) {
    let (ray_x, ray_y) = top_ray_dir(surface.camera);
    for row in 0..rows {
        let py = pixel_center(row);
        let cy_up = ty - py;
        for col in 0..columns {
            let px = pixel_center(col);
            let cx = px - tx;
            let Some((lx0, ly0)) = basis.unproject_top(cx, cy_up, top_z) else {
                continue;
            };
            let shade = match surface.bevel {
                Some((w_px, h_px, preset)) if w_px > 0.0 && h_px > 0.0 => {
                    let Some(s) = trace_bevel(
                        (lx0, ly0),
                        (ray_x, ray_y),
                        (local_edges, bounded, edge_rows),
                        (w_px, h_px, preset),
                        basis,
                        surface.rig,
                        surface.flat_shade,
                    ) else {
                        continue;
                    };
                    s
                }
                _ => {
                    if !inside_polygon_rows(lx0, ly0, local_edges, edge_rows) {
                        continue;
                    }
                    surface.flat_shade
                }
            };
            write_pixel(
                out,
                row * columns + col,
                lit_pixel(surface.fill, shade, 1.0),
            );
        }
    }
}

/// Normalized bevel height `z / h` in `0.0..=1.0` at normalized inward distance `u` in `0.0..=1.0`.
fn profile_height(preset: BevelPreset, u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    match preset {
        BevelPreset::Circle | BevelPreset::SoftRound => {
            let one_minus = 1.0 - u;
            (1.0 - one_minus * one_minus).max(0.0).sqrt()
        }
        BevelPreset::Slope | BevelPreset::RelaxedInset => u,
    }
}

/// Intersects the orthographic camera ray passing through `(lx0, ly0, 0)` with the 3-D top
/// surface: flat at `z = 0` for `d >= w_px`, and curving down to `z = -h_px` at the outer rim
/// (`d = 0`). Moving along local `z` shifts `(lx, ly)` by `(ray_x, ray_y) * z`.
fn trace_bevel(
    (lx0, ly0): (f64, f64),
    (ray_x, ray_y): (f64, f64),
    (local_edges, bounded, edge_rows): (&[Edge], &[BoundedEdge], &EdgeRows),
    (w_px, h_px, preset): (f64, f64, BevelPreset),
    basis: &Basis,
    rig: &IsoRig,
    flat_shade: (f64, f64),
) -> Option<(f64, f64)> {
    const STEPS: usize = 24;
    // Signed clearance above surface along the camera ray: negative means ray is below surface.
    let eval = |z: f64| -> Option<(f64, f64, f64)> {
        let (lx, ly) = (lx0 + ray_x * z, ly0 + ray_y * z);
        if !inside_polygon_rows(lx, ly, local_edges, edge_rows) {
            return None;
        }
        let surface_z = match nearest_edge_rows((lx, ly), bounded, edge_rows, w_px) {
            Some((dist, _, _)) => -h_px * (1.0 - profile_height(preset, dist / w_px)),
            None => 0.0,
        };
        Some((z - surface_z, lx, ly))
    };
    if let Some((g0, _, _)) = eval(0.0)
        && (0.0..=1e-6).contains(&g0)
    {
        return Some(flat_shade);
    }
    let mut prev_z = 0.0;
    let mut prev_above = eval(0.0).is_none_or(|(g, _, _)| g > 0.0);
    #[expect(
        clippy::cast_precision_loss,
        reason = "STEPS is a small fixed constant (24)"
    )]
    let step_dz = h_px / STEPS as f64;
    for i in 1..=STEPS {
        #[expect(clippy::cast_precision_loss, reason = "i is in 1..=24")]
        let z = -(i as f64 * step_dz);
        let hit = eval(z);
        let now_above = hit.is_none_or(|(g, _, _)| g > 0.0);
        if prev_above && !now_above {
            let (mut lo, mut hi) = (z, prev_z);
            for _ in 0..6 {
                let mid = f64::midpoint(lo, hi);
                if eval(mid).is_none_or(|(g, _, _)| g > 0.0) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let (_, lx, ly) = eval(lo)?;
            return Some(shade_top(
                (lx, ly),
                (bounded, edge_rows),
                (w_px, h_px, preset),
                basis,
                rig,
                flat_shade,
            ));
        }
        prev_z = z;
        prev_above = now_above;
    }
    None
}

fn shade_top(
    (lx, ly): (f64, f64),
    (bounded, edge_rows): (&[BoundedEdge], &EdgeRows),
    (w_px, h_px, preset): (f64, f64, BevelPreset),
    basis: &Basis,
    rig: &IsoRig,
    flat_shade: (f64, f64),
) -> (f64, f64) {
    if w_px <= 0.0 || h_px <= 0.0 {
        return flat_shade;
    }
    let Some((dist, cx, cy)) = nearest_edge_rows((lx, ly), bounded, edge_rows, w_px) else {
        return flat_shade;
    };
    let u = (dist / w_px).clamp(0.0, 1.0);
    let slope = profile_slope(preset, u, h_px / w_px);
    if slope.abs() <= 1e-6 {
        return flat_shade;
    }
    let (ox, oy) = (cx - lx, cy - ly);
    let olen = ox.hypot(oy);
    if olen <= 1e-9 {
        return flat_shade;
    }
    let nz = 1.0 / (1.0 + slope * slope).sqrt();
    let nt = slope * nz;
    let local_n = [(ox / olen) * nt, (oy / olen) * nt, nz];
    rig.shade_local(local_n, basis)
}

fn inside_quad(px: f64, py: f64, poly: &[(f64, f64); 4]) -> bool {
    let mut pos = false;
    let mut neg = false;
    let [a, b, c, d] = *poly;
    for ((ax, ay), (bx, by)) in [(a, b), (b, c), (c, d), (d, a)] {
        let cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
        if cross > 1e-9 {
            pos = true;
        } else if cross < -1e-9 {
            neg = true;
        }
    }
    !(pos && neg)
}

fn inside_polygon_rows(px: f64, py: f64, edges: &[Edge], edge_rows: &EdgeRows) -> bool {
    let mut inside = false;
    for &idx in edge_rows.poly_row(py) {
        let Some(&((ax, ay), (bx, by))) = edges.get(idx) else {
            continue;
        };
        if (ay > py) != (by > py) {
            let x_cross = ax + (py - ay) * (bx - ax) / (by - ay);
            if px < x_cross {
                inside = !inside;
            }
        }
    }
    inside
}

fn nearest_edge_rows(
    (px, py): (f64, f64),
    bounded: &[BoundedEdge],
    edge_rows: &EdgeRows,
    max_dist: f64,
) -> Option<(f64, f64, f64)> {
    let mut best_d2 = max_dist * max_dist;
    let mut best = None;
    for &idx in edge_rows.bevel_row(py) {
        let Some(edge) = bounded.get(idx) else {
            continue;
        };
        if edge.contains(px, py) {
            let (d2, cx, cy) = edge.closest(px, py);
            if d2 < best_d2 {
                best_d2 = d2;
                best = Some((cx, cy));
            }
        }
    }
    best.map(|(cx, cy)| (best_d2.sqrt(), cx, cy))
}

fn write_pixel(out: &mut [u8], idx: usize, px: [u8; 4]) {
    if let Some(slot) = out.get_mut(idx * 4..idx * 4 + 4) {
        slot.copy_from_slice(&px);
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "bounds are clamped to 0..=limit and picture dimensions fit in f64"
)]
fn floor_clamp(v: f64, limit: usize) -> usize {
    v.floor().max(0.0).min(limit as f64) as usize
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "bounds are clamped to 0..=limit and picture dimensions fit in f64"
)]
fn ceil_clamp(v: f64, limit: usize) -> usize {
    v.ceil().max(0.0).min(limit as f64) as usize
}
