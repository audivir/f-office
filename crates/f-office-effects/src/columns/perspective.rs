//! Perspective and 3-D rotated orthographic projection (`c:rAngAx` off) for 3-D column and
//! horizontal bar charts.
//!
//! The 3-D box `[0, W] x [0, H] x [0, D]` is centered at the origin and rotated by `turn` about
//! the vertical `y` axis and then `tilt` about the horizontal `x` axis (`Rx(tilt) * Ry(turn)`).
//! When `angle_of_view` is zero, the rotated box is scaled orthographically to fit the picture
//! with `margin` on every side; otherwise a pinhole camera with vertical field of view
//! `angle_of_view` is positioned using the closed-form frustum fit over all eight corners of the
//! rotated box, leaving `margin` on each side. Every flat face (walls and box bars) is lit in
//! model space with per-vertex Gouraud specular shading using [`FlatLight`] and rasterized with
//! true camera depth.

use super::light::{FRONT, FlatLight, SIDE, TOP, TOWARD_LIGHT};
use super::{Vector, dot, facet_normal, pixels, share_of, unit};
use crate::samples::{Projected, Triangle, TriangleFill};
use crate::{
    Angle, ChartFacet, ChartStroke, Column, ColumnChart, ColumnShape, DEGREE, PicturePoint,
    PixelLength, Share, WHOLE, trig,
};

/// Half of a full turn in sixty-thousandths of a degree (180 degrees).
const HALF_TURN: i64 = 180 * DEGREE;

/// A full turn in sixty-thousandths of a degree (360 degrees).
const FULL_TURN: i64 = 360 * DEGREE;

/// Relative depth offset (share of 3-D box diagonal) pushing wall fills behind coplanar
/// wall borders, gridlines, and columns.
const WALL_DEPTH_BIAS: f64 = 2.0e-3;

/// Relative depth offset (share of 3-D box diagonal) pushing coplanar wall borders behind
/// gridlines and columns.
const BORDER_DEPTH_BIAS: f64 = 1.2e-3;

/// Relative depth offset (share of 3-D box diagonal) pushing coplanar gridlines behind columns.
const LINE_DEPTH_BIAS: f64 = 6.0e-4;

/// Camera parameters for a perspective or 3-D orthographic [`ColumnChart`].
pub(super) struct Camera {
    size: (f64, f64),
    center: Vector,
    box_diag: f64,
    sin_cos_turn: (f64, f64),
    sin_cos_tilt: (f64, f64),
    right_side_wall: bool,
    mode: Mode,
}

/// Projection mode of a [`Camera`].
enum Mode {
    /// 3-D orthographic projection (`perspective == 0`) with uniform pixel scale and positive
    /// depth baseline.
    Ortho { scale: f64, base_depth: f64 },
    /// Pinhole perspective frustum (`perspective > 0`) centered at `(ux, uy)` at distance `dist`.
    Frustum {
        focal: f64,
        dist: f64,
        ux: f64,
        uy: f64,
        cam_world: Vector,
    },
}

impl Camera {
    /// Builds the camera fitting all eight corners of `chart`'s 3-D box into `size` with
    /// `(angle_of_view, margin)`, or `None` when the box or picture has no area or cannot fit.
    fn of(
        (width, height): (u32, u32),
        chart: &ColumnChart,
        (angle_of_view, margin): (Angle, Share),
    ) -> Option<Self> {
        let (pw, ph) = (f64::from(width), f64::from(height));
        let (fw, fh, fd) = (
            pixels(chart.front_width),
            pixels(chart.front_height),
            pixels(chart.floor_depth),
        );
        if pw <= 0.0 || ph <= 0.0 || fw <= 0.0 || fh < 0.0 || fd < 0.0 || (fh == 0.0 && fd == 0.0) {
            return None;
        }
        let m = f64::from(margin.0) / f64::from(WHOLE);
        if !(0.0..0.5).contains(&m) {
            return None;
        }
        let center = [fw / 2.0, fh / 2.0, fd / 2.0];
        let sin_cos_turn = trig::sin_cos(chart.turn.0);
        let sin_cos_tilt = trig::sin_cos(chart.tilt.0);
        let turn_mod = chart.turn.0.rem_euclid(FULL_TURN);
        let right_side_wall = turn_mod > HALF_TURN;
        let corners = rotated_corners(center, sin_cos_turn, sin_cos_tilt);
        let mode = if angle_of_view.0 <= 0 {
            ortho_mode((pw, ph), &corners, m)?
        } else {
            frustum_mode(
                (pw, ph),
                angle_of_view,
                &corners,
                m,
                (sin_cos_turn, sin_cos_tilt),
            )?
        };
        let box_diag = (fw * fw + fh * fh + fd * fd).sqrt();
        Some(Self {
            size: (pw, ph),
            center,
            box_diag,
            sin_cos_turn,
            sin_cos_tilt,
            right_side_wall,
            mode,
        })
    }

    /// Rotates a model-space point `point` (origin at box front-bottom-left) into camera space.
    fn rotate(&self, point: Vector) -> Vector {
        let centered = [
            point[0] - self.center[0],
            point[1] - self.center[1],
            point[2] - self.center[2],
        ];
        rotate_centered(centered, self.sin_cos_turn, self.sin_cos_tilt)
    }

    /// Projects a model-space point `point` into picture pixels with camera depth plus `bias`.
    pub(super) fn project(&self, point: Vector, bias: f64) -> Projected {
        let [x1, y2, z2] = self.rotate(point);
        match self.mode {
            Mode::Ortho { scale, base_depth } => Projected {
                x: self.size.0 / 2.0 + x1 * scale,
                y: self.size.1 / 2.0 - y2 * scale,
                depth: base_depth + z2 + bias,
            },
            Mode::Frustum {
                focal,
                dist,
                ux,
                uy,
                ..
            } => {
                let depth = dist + z2;
                Projected {
                    x: self.size.0 / 2.0 + focal * (x1 + ux) / depth,
                    y: self.size.1 / 2.0 - focal * (y2 + uy) / depth,
                    depth: depth + bias,
                }
            }
        }
    }

    /// Unit vector from `point` toward the viewer, in model space.
    pub(super) fn viewer_at(&self, point: Vector) -> Vector {
        match self.mode {
            Mode::Ortho { .. } => unit(inv_rotate(
                [0.0, 0.0, -1.0],
                self.sin_cos_turn,
                self.sin_cos_tilt,
            )),
            Mode::Frustum { cam_world, .. } => {
                let centered = [
                    point[0] - self.center[0],
                    point[1] - self.center[1],
                    point[2] - self.center[2],
                ];
                unit([
                    cam_world[0] - centered[0],
                    cam_world[1] - centered[1],
                    cam_world[2] - centered[2],
                ])
            }
        }
    }

    /// Directional light unit vector in model space (mirrored horizontally when `rotY > 180°`, or
    /// rotated from camera space when viewing straight down at `rotX = 90°`).
    fn light_dir(&self) -> Vector {
        if self.sin_cos_tilt.1.abs() < 1e-6 {
            return unit(inv_rotate(
                TOWARD_LIGHT,
                self.sin_cos_turn,
                self.sin_cos_tilt,
            ));
        }
        let lx = if self.right_side_wall {
            -TOWARD_LIGHT[0]
        } else {
            TOWARD_LIGHT[0]
        };
        unit([lx, TOWARD_LIGHT[1], TOWARD_LIGHT[2]])
    }

    /// Characteristic model-space scale used to size tiny coplanar depth biases.
    const fn depth_scale(&self) -> f64 {
        self.box_diag
    }

    /// Screen pixels per box pixel at the box center.
    fn center_scale(&self) -> f64 {
        match self.mode {
            Mode::Ortho { scale, .. } => scale,
            Mode::Frustum { focal, dist, .. } => focal / dist,
        }
    }
}

/// Projects `(across, up, depth)` in a perspective [`ColumnChart`] into picture shares.
pub(crate) fn column_point(
    size: (u32, u32),
    chart: &ColumnChart,
    perspective: (Angle, Share),
    (across, up, depth): (PixelLength, PixelLength, PixelLength),
) -> Option<PicturePoint> {
    let camera = Camera::of(size, chart, perspective)?;
    let pt = camera.project([pixels(across), pixels(up), pixels(depth)], 0.0);
    Some(PicturePoint {
        across: share_of(pt.x / camera.size.0)?,
        down: share_of(pt.y / camera.size.1)?,
    })
}

/// Builds all depth-buffered triangles for a perspective [`ColumnChart`].
pub(crate) fn triangles(
    size: (u32, u32),
    chart: &ColumnChart,
    perspective: (Angle, Share),
) -> Option<Vec<Triangle>> {
    let camera = Camera::of(size, chart, perspective)?;
    let light_dir = camera.light_dir();
    let (width, height, depth) = (
        pixels(chart.front_width),
        pixels(chart.front_height),
        pixels(chart.floor_depth),
    );
    let mut out = Vec::new();
    push_walls(&camera, light_dir, chart, (width, height, depth), &mut out);
    push_gridlines(&camera, chart, (width, height, depth), &mut out);
    for column in &chart.columns {
        if column.shape == ColumnShape::Box {
            push_box(&camera, light_dir, column, &mut out);
        } else {
            super::shapes::push_perspective(&camera, column, &mut out);
        }
    }
    for facet in &chart.facets {
        push_facet(&camera, light_dir, facet, &mut out);
    }
    let stroke_bias = -camera.depth_scale() * LINE_DEPTH_BIAS;
    for stroke in &chart.strokes {
        push_stroke(&camera, stroke, stroke_bias, &mut out);
    }
    Some(out)
}

/// Emits one flat-lit 3-D triangle facet with its normal oriented toward the viewer.
fn push_facet(camera: &Camera, light_dir: Vector, facet: &ChartFacet, out: &mut Vec<Triangle>) {
    let pts = facet.vertices.map(|v| v.map(pixels));
    let mid = [
        (pts[0][0] + pts[1][0] + pts[2][0]) / 3.0,
        (pts[0][1] + pts[1][1] + pts[2][1]) / 3.0,
        (pts[0][2] + pts[1][2] + pts[2][2]) / 3.0,
    ];
    let normal = facet_normal(pts, camera.viewer_at(mid));
    let proj = pts.map(|p| camera.project(p, 0.0));
    let lit = pts
        .map(|p| FlatLight::directed(light_dir, camera.viewer_at(p)).corner(normal, facet.color));
    out.push(Triangle {
        corners: proj,
        fill: TriangleFill::Lit(lit),
    });
}

/// Emits one 3-D colored line stroke with screen-space half-width scaled by the camera center.
fn push_stroke(camera: &Camera, stroke: &ChartStroke, bias: f64, out: &mut Vec<Triangle>) {
    let from = stroke.from.map(pixels);
    let to = stroke.to.map(pixels);
    let half = camera.center_scale() * pixels(stroke.width) / 2.0;
    push_line(camera, (from, to), half, stroke.color, bias, out);
}

/// Emits wall fills and borders (`floor`, `sideWall`, `backWall`) in perspective 3-D.
fn push_walls(
    camera: &Camera,
    light_dir: Vector,
    chart: &ColumnChart,
    (width, height, depth): (f64, f64, f64),
    out: &mut Vec<Triangle>,
) {
    let wall_bias = camera.depth_scale() * WALL_DEPTH_BIAS;
    let border_bias = camera.depth_scale() * BORDER_DEPTH_BIAS;
    let [floor, side, back] = chart.walls;
    let (side_x, side_normal) = if camera.right_side_wall {
        (width, [-SIDE[0], SIDE[1], SIDE[2]])
    } else {
        (0.0, SIDE)
    };
    let surfaces = [
        (
            back,
            FRONT,
            [
                [0.0, 0.0, depth],
                [width, 0.0, depth],
                [width, height, depth],
                [0.0, height, depth],
            ],
        ),
        (
            side,
            side_normal,
            [
                [side_x, 0.0, 0.0],
                [side_x, 0.0, depth],
                [side_x, height, depth],
                [side_x, height, 0.0],
            ],
        ),
        (
            floor,
            TOP,
            [
                [0.0, 0.0, 0.0],
                [width, 0.0, 0.0],
                [width, 0.0, depth],
                [0.0, 0.0, depth],
            ],
        ),
    ];
    for (surface, normal, corners) in surfaces {
        if let Some(fill) = surface.fill {
            push_lit_quad(camera, light_dir, corners, normal, fill, wall_bias, out);
        }
        if let Some((stroke_w, color)) = surface.border {
            let half = camera.center_scale() * pixels(stroke_w) / 2.0;
            for (from, to) in [
                (corners[0], corners[1]),
                (corners[1], corners[2]),
                (corners[2], corners[3]),
                (corners[3], corners[0]),
            ] {
                push_line(camera, (from, to), half, color, border_bias, out);
            }
        }
    }
}

/// Emits horizontal and vertical wall gridlines in perspective 3-D.
fn push_gridlines(
    camera: &Camera,
    chart: &ColumnChart,
    (width, height, depth): (f64, f64, f64),
    out: &mut Vec<Triangle>,
) {
    let line_bias = camera.depth_scale() * LINE_DEPTH_BIAS;
    let side_x = if camera.right_side_wall { width } else { 0.0 };
    for line in &chart.gridlines {
        let up = pixels(line.height);
        let half = camera.center_scale() * pixels(line.width) / 2.0;
        let front_side = [side_x, up, 0.0];
        let back_side = [side_x, up, depth];
        let back_left = [0.0, up, depth];
        let back_right = [width, up, depth];
        push_line(
            camera,
            (front_side, back_side),
            half,
            line.color,
            line_bias,
            out,
        );
        push_line(
            camera,
            (back_left, back_right),
            half,
            line.color,
            line_bias,
            out,
        );
    }
    for line in &chart.vertical_gridlines {
        let across = pixels(line.height);
        let half = camera.center_scale() * pixels(line.width) / 2.0;
        let front_bottom = [across, 0.0, 0.0];
        let back_bottom = [across, 0.0, depth];
        let back_top = [across, height, depth];
        push_line(
            camera,
            (front_bottom, back_bottom),
            half,
            line.color,
            line_bias,
            out,
        );
        push_line(
            camera,
            (back_bottom, back_top),
            half,
            line.color,
            line_bias,
            out,
        );
    }
}

/// Emits the camera-facing faces of one 3-D box column or horizontal bar with per-vertex
/// Gouraud Phong lighting and true camera depth.
fn push_box(camera: &Camera, light_dir: Vector, column: &Column, out: &mut Vec<Triangle>) {
    let (left, right) = (pixels(column.left), pixels(column.right));
    let (front, back) = (pixels(column.front), pixels(column.back));
    let bottom = pixels(column.bottom);
    let top = bottom + pixels(column.height);
    let dx = right - left;
    let dy = top - bottom;
    let dz = back - front;
    let candidates: [(bool, Vector, [Vector; 4]); 6] = [
        (
            dx > 0.0 && dy > 0.0,
            FRONT,
            [
                [left, bottom, front],
                [right, bottom, front],
                [right, top, front],
                [left, top, front],
            ],
        ),
        (
            dx > 0.0 && dz > 0.0,
            TOP,
            [
                [left, top, front],
                [right, top, front],
                [right, top, back],
                [left, top, back],
            ],
        ),
        (
            dx > 0.0 && dz > 0.0,
            [0.0, -1.0, 0.0],
            [
                [left, bottom, back],
                [right, bottom, back],
                [right, bottom, front],
                [left, bottom, front],
            ],
        ),
        (
            dy > 0.0 && dz > 0.0,
            SIDE,
            [
                [right, bottom, front],
                [right, bottom, back],
                [right, top, back],
                [right, top, front],
            ],
        ),
        (
            dy > 0.0 && dz > 0.0,
            [-SIDE[0], SIDE[1], SIDE[2]],
            [
                [left, bottom, back],
                [left, bottom, front],
                [left, top, front],
                [left, top, back],
            ],
        ),
        (
            dx > 0.0 && dy > 0.0,
            [0.0, 0.0, 1.0],
            [
                [right, bottom, back],
                [left, bottom, back],
                [left, top, back],
                [right, top, back],
            ],
        ),
    ];
    for (non_empty, normal, corners) in candidates {
        if !non_empty {
            continue;
        }
        let mid = [
            0.25 * (corners[0][0] + corners[1][0] + corners[2][0] + corners[3][0]),
            0.25 * (corners[0][1] + corners[1][1] + corners[2][1] + corners[3][1]),
            0.25 * (corners[0][2] + corners[1][2] + corners[2][2] + corners[3][2]),
        ];
        if dot(normal, camera.viewer_at(mid)) <= 0.0 {
            continue;
        }
        push_lit_quad(camera, light_dir, corners, normal, column.fill, 0.0, out);
    }
}

/// Emits two Gouraud-lit triangles for one planar quad `corners` with outward `normal`.
fn push_lit_quad(
    camera: &Camera,
    light_dir: Vector,
    corners: [Vector; 4],
    normal: Vector,
    fill: [u8; 3],
    bias: f64,
    out: &mut Vec<Triangle>,
) {
    let proj = corners.map(|p| camera.project(p, bias));
    let lit =
        corners.map(|p| FlatLight::directed(light_dir, camera.viewer_at(p)).corner(normal, fill));
    out.push(Triangle {
        corners: [proj[0], proj[1], proj[2]],
        fill: TriangleFill::Lit([lit[0], lit[1], lit[2]]),
    });
    out.push(Triangle {
        corners: [proj[0], proj[2], proj[3]],
        fill: TriangleFill::Lit([lit[0], lit[2], lit[3]]),
    });
}

/// Emits a 3-D line segment `(from, to)` expanded by `half` pixels on each side with per-endpoint
/// camera depth.
fn push_line(
    camera: &Camera,
    (from, to): (Vector, Vector),
    half: f64,
    color: [u8; 3],
    bias: f64,
    out: &mut Vec<Triangle>,
) {
    if half <= 0.0 {
        return;
    }
    let pa = camera.project(from, bias);
    let pb = camera.project(to, bias);
    let (dx, dy) = (pb.x - pa.x, pb.y - pa.y);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return;
    }
    let (ux, uy) = (dx / len * half, dy / len * half);
    let (nx, ny) = (-uy, ux);
    let a0 = Projected {
        x: pa.x - ux - nx,
        y: pa.y - uy - ny,
        depth: pa.depth,
    };
    let b0 = Projected {
        x: pb.x + ux - nx,
        y: pb.y + uy - ny,
        depth: pb.depth,
    };
    let b1 = Projected {
        x: pb.x + ux + nx,
        y: pb.y + uy + ny,
        depth: pb.depth,
    };
    let a1 = Projected {
        x: pa.x - ux + nx,
        y: pa.y - uy + ny,
        depth: pa.depth,
    };
    out.push(Triangle::solid([a0, b0, b1], color));
    out.push(Triangle::solid([a0, b1, a1], color));
}

/// Rotates a centered model-space vector by `Ry(turn)` then `Rx(tilt)`.
fn rotate_centered(p: Vector, (sy, cy): (f64, f64), (sx, cx): (f64, f64)) -> Vector {
    let x1 = p[0] * cy + p[2] * sy;
    let z1 = -p[0] * sy + p[2] * cy;
    let y2 = p[1] * cx + z1 * sx;
    let z2 = -p[1] * sx + z1 * cx;
    [x1, y2, z2]
}

/// Inverse of [`rotate_centered`]: rotates a camera-space vector back to model space.
fn inv_rotate(p: Vector, (sy, cy): (f64, f64), (sx, cx): (f64, f64)) -> Vector {
    let y1 = p[1] * cx - p[2] * sx;
    let z1 = p[1] * sx + p[2] * cx;
    let x = p[0] * cy - z1 * sy;
    let z = p[0] * sy + z1 * cy;
    [x, y1, z]
}

/// Rotated coordinates of all eight corners of the box `[-hx..hx] x [-hy..hy] x [-hz..hz]`.
fn rotated_corners(
    [hx, hy, hz]: Vector,
    sin_cos_turn: (f64, f64),
    sin_cos_tilt: (f64, f64),
) -> [Vector; 8] {
    let rot = |sx, sy, sz| rotate_centered([sx, sy, sz], sin_cos_turn, sin_cos_tilt);
    [
        rot(-hx, -hy, -hz),
        rot(-hx, -hy, hz),
        rot(-hx, hy, -hz),
        rot(-hx, hy, hz),
        rot(hx, -hy, -hz),
        rot(hx, -hy, hz),
        rot(hx, hy, -hz),
        rot(hx, hy, hz),
    ]
}

/// Orthographic camera fitting all eight `corners` into `(pw, ph)` with margin share `m`.
fn ortho_mode((pw, ph): (f64, f64), corners: &[Vector; 8], m: f64) -> Option<Mode> {
    let (mut max_x, mut max_y, mut max_z) = (0.0_f64, 0.0_f64, 0.0_f64);
    for &[x, y, z] in corners {
        max_x = max_x.max(x.abs());
        max_y = max_y.max(y.abs());
        max_z = max_z.max(z.abs());
    }
    if max_x <= 0.0 || max_y <= 0.0 {
        return None;
    }
    let scale = (pw * (1.0 - 2.0 * m) / (2.0 * max_x)).min(ph * (1.0 - 2.0 * m) / (2.0 * max_y));
    // Place the orthographic depth baseline far enough away that 1 / depth interpolated across
    // rasterized triangles is linear in z to well below coplanar bias tolerances.
    (scale > 0.0).then_some(Mode::Ortho {
        scale,
        base_depth: max_z.max(max_x).max(max_y) * 1.0e4 + 10.0,
    })
}

/// Closed-form pinhole frustum camera fitting all eight `corners` into `(pw, ph)` with vertical
/// field of view `angle_of_view` and margin share `m`.
fn frustum_mode(
    (pw, ph): (f64, f64),
    angle_of_view: Angle,
    corners: &[Vector; 8],
    m: f64,
    (sin_cos_turn, sin_cos_tilt): ((f64, f64), (f64, f64)),
) -> Option<Mode> {
    let (sin_half, cos_half) = trig::sin_cos(angle_of_view.0 / 2);
    if sin_half <= 0.0 || cos_half <= 0.0 {
        return None;
    }
    let ty = sin_half / cos_half;
    let tx = (pw / ph) * ty;
    let focal = (ph / 2.0) / ty;
    let (mut right_bound, mut left_bound) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let (mut top_bound, mut bottom_bound) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &[x, y, z] in corners {
        right_bound = right_bound.max(x - tx * z);
        left_bound = left_bound.max(-x - tx * z);
        top_bound = top_bound.max(y - ty * z);
        bottom_bound = bottom_bound.max(-y - ty * z);
    }
    let dist = ((right_bound + left_bound) / (2.0 * tx))
        .max((top_bound + bottom_bound) / (2.0 * ty))
        * (1.0 + 2.0 * m);
    if !dist.is_finite() || dist <= 0.0 || corners.iter().any(|c| dist + c[2] <= 0.0) {
        return None;
    }
    let ux = 0.5 * (left_bound - right_bound);
    let uy = 0.5 * (bottom_bound - top_bound);
    let cam_world = inv_rotate([-ux, -uy, -dist], sin_cos_turn, sin_cos_tilt);
    Some(Mode::Frustum {
        focal,
        dist,
        ux,
        uy,
        cam_world,
    })
}
