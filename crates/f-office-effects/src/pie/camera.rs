//! The camera of a pie: a perspective or orthographic view at the pie's tilt, centered vertically
//! so the tilted cylinder fits symmetrically inside the vertical frustum (perspective) or picture
//! (orthographic) from the nearest distance (or largest scale) at which the whole pie fits with its
//! margin.

use crate::samples::Projected;
use crate::{DEGREE, Pie, WHOLE, trig};

/// How the camera maps pie-space points onto the picture plane.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Projection {
    /// Perspective projection with focal length in pixels, camera distance in radii, vertical
    /// frustum shift `up_shift` in radii, and cylinder vertical midpoint `z_center`.
    Perspective {
        focal: f64,
        distance: f64,
        up_shift: f64,
        z_center: f64,
    },
    /// Orthographic projection (`angle_of_view == 0`) with uniform pixel scale per radius,
    /// centered vertically at `z_center` with positive `depth_bias` for z-buffer ordering.
    Orthographic {
        scale: f64,
        z_center: f64,
        depth_bias: f64,
    },
}

/// The camera of a pie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Camera {
    /// The sine and the cosine of the tilt.
    tilt: (f64, f64),
    /// Perspective or orthographic projection parameters.
    projection: Projection,
    /// The picture's middle.
    middle: (f64, f64),
    /// The radius of each slice, in outer envelope radii (`1 / (1 + max_explosion / 100)`).
    pub(crate) slice_radius: f64,
    /// The pie's bottom face height in radii (`(base_thickness - slice_thickness) / 2`).
    pub(crate) z_bottom: f64,
    /// The pie's top face height in radii (`(base_thickness + slice_thickness) / 2`).
    pub(crate) z_top: f64,
}

impl Camera {
    /// The camera of `pie` in a picture of `size` at the nearest distance (or largest
    /// orthographic scale when `angle_of_view == 0`) from which the pie fits, or `None` for an
    /// angle of view outside `0..180°` or a pie that fits from no distance.
    pub(crate) fn fitted(size: (u32, u32), pie: &Pie) -> Option<Self> {
        if !(0..180 * DEGREE).contains(&pie.angle_of_view.0) || size.0 == 0 || size.1 == 0 {
            return None;
        }
        let (width, height) = (f64::from(size.0), f64::from(size.1));
        let max_explosion = pie.slices.iter().map(|s| s.explosion).max().unwrap_or(0);
        let slice_radius = 1.0 / (1.0 + f64::from(max_explosion) / 100.0);
        let base_thickness = f64::from(pie.thickness.0) / f64::from(WHOLE);
        let slice_thickness = base_thickness * slice_radius;
        let z_bottom = (base_thickness - slice_thickness) / 2.0;
        let z_top = f64::midpoint(base_thickness, slice_thickness);
        let margin_share = f64::from(pie.margin.0) / f64::from(WHOLE);
        let room_share = 1.0 - 2.0 * margin_share;
        let room = (width * room_share, height * room_share);
        let tilt = trig::sin_cos(pie.tilt.0);
        let disc = 1.0 + f64::from(pie.rim.0) / f64::from(WHOLE) * slice_radius;
        let middle = (width / 2.0, height / 2.0);
        if pie.angle_of_view.0 == 0 {
            return Self::fitted_orthographic(tilt, middle, room, (slice_radius, z_bottom, z_top));
        }
        Self::fitted_perspective(
            tilt,
            middle,
            (width, height),
            pie.angle_of_view.0,
            (margin_share, disc),
            (slice_radius, z_bottom, z_top),
        )
    }

    /// Closed-form perspective frustum fit for the tilted cylinder of radius 1 and vertical span
    /// `z_bottom..z_top`: solves the top and bottom frustum tangencies simultaneously for camera
    /// distance `d_vert` and vertical shift `up_shift`, takes the horizontal rim tangency distance
    /// `d_horiz`, and steps back by `1 + 2 * margin_share`. The bottom face has the radius `disc`,
    /// that of the pie or of the disc under it.
    fn fitted_perspective(
        tilt: (f64, f64),
        middle: (f64, f64),
        (width, height): (f64, f64),
        angle_of_view: i64,
        (margin_share, disc): (f64, f64),
        (slice_radius, z_bottom, z_top): (f64, f64, f64),
    ) -> Option<Self> {
        let (half_sin, half_cos) = trig::sin_cos(angle_of_view / 2);
        if half_sin <= 0.0 || half_cos <= 0.0 {
            return None;
        }
        let ty = half_sin / half_cos;
        let tx = (width / height) * ty;
        let focal = (height / 2.0) / ty;
        let (sin, cos) = tilt;
        let z_center = f64::midpoint(z_bottom, z_top);
        let half_t = (z_top - z_bottom) / 2.0;
        let (back, thick) = ((ty * cos - sin).abs(), (ty * sin + cos).abs() * half_t);
        let top_rhs = -(back + thick).max(disc * back - thick);
        let bot_rhs = disc * (ty * cos + sin).abs() + (ty * sin - cos).abs() * half_t;
        let up_shift = f64::midpoint(top_rhs, bot_rhs);
        let d_vert = (bot_rhs - top_rhs) / (2.0 * ty);
        let rim = (cos * cos + 1.0 / (tx * tx)).sqrt();
        let d_horiz = (rim + sin.abs() * half_t).max(disc * rim - sin.abs() * half_t);
        let distance = d_vert.max(d_horiz) * (1.0 + 2.0 * margin_share);
        Some(Self {
            tilt,
            projection: Projection::Perspective {
                focal,
                distance,
                up_shift,
                z_center,
            },
            middle,
            slice_radius,
            z_bottom,
            z_top,
        })
    }

    /// Orthographic camera (`angle_of_view == 0`) scaled to fit the pie's outer envelope in `room`,
    /// centered vertically on the midpoint of `z_bottom..z_top`.
    fn fitted_orthographic(
        tilt: (f64, f64),
        middle: (f64, f64),
        (room_w, room_h): (f64, f64),
        (slice_radius, z_bottom, z_top): (f64, f64, f64),
    ) -> Option<Self> {
        if room_w <= 0.0 || room_h <= 0.0 {
            return None;
        }
        let (sin, cos) = tilt;
        let extent_y = 2.0 * sin.abs() + (z_top - z_bottom) * cos.abs();
        if extent_y <= 0.0 {
            return None;
        }
        let scale = (room_w / 2.0).min(room_h / extent_y);
        let z_center = f64::midpoint(z_bottom, z_top);
        let depth_bias = cos.abs() + (z_top - z_center) * sin.abs() + 1.0;
        Some(Self {
            tilt,
            projection: Projection::Orthographic {
                scale,
                z_center,
                depth_bias,
            },
            middle,
            slice_radius,
            z_bottom,
            z_top,
        })
    }

    /// How large a length at the point `(x, y, z)` looks: 1 over its depth in perspective, and the
    /// same everywhere without it.
    pub(crate) fn magnification(&self, point: (f64, f64, f64)) -> f64 {
        match self.projection {
            Projection::Perspective { .. } => 1.0 / self.project(point).depth,
            Projection::Orthographic { .. } => 1.0,
        }
    }

    /// The point `(x, y, z)` of the pie in the picture: `x` to the right, `y` away from the
    /// viewer and `z` up, in radii from the center of the bottom face.
    pub(crate) fn project(&self, (x, y, z): (f64, f64, f64)) -> Projected {
        let (sin, cos) = self.tilt;
        match self.projection {
            Projection::Perspective {
                focal,
                distance,
                up_shift,
                z_center,
            } => {
                let dz = z - z_center;
                let up = up_shift + dz * cos + y * sin;
                let depth = distance + y * cos - dz * sin;
                Projected {
                    x: self.middle.0 + focal * x / depth,
                    y: self.middle.1 - focal * up / depth,
                    depth,
                }
            }
            Projection::Orthographic {
                scale,
                z_center,
                depth_bias,
            } => {
                let dz = z - z_center;
                let up = dz * cos + y * sin;
                let depth = depth_bias + y * cos - dz * sin;
                Projected {
                    x: self.middle.0 + scale * x,
                    y: self.middle.1 - scale * up,
                    depth,
                }
            }
        }
    }

    /// The direction `(x, y, z)` of the pie's space in the camera's: to the right, up the
    /// picture and away from the viewer.
    pub(crate) fn turned(&self, (x, y, z): (f64, f64, f64)) -> (f64, f64, f64) {
        let (sin, cos) = self.tilt;
        (x, z * cos + y * sin, y * cos - z * sin)
    }

    /// Screen-space half-width in pixels and 3-D depth bias (in pie radii) for an edge outline of
    /// nominal width `width_px` pixels at projected `depth`.
    pub(crate) fn outline_half_and_bias(&self, width_px: f64, depth: f64) -> (f64, f64) {
        let base_half = width_px / 2.0;
        match self.projection {
            Projection::Perspective {
                focal, distance, ..
            } => {
                let half = if depth > 0.0 {
                    base_half * distance / depth
                } else {
                    base_half
                };
                let bias = if focal > 0.0 {
                    base_half * distance / focal
                } else {
                    0.0
                };
                (half, bias)
            }
            Projection::Orthographic { scale, .. } => {
                let bias = if scale > 0.0 { base_half / scale } else { 0.0 };
                (base_half, bias)
            }
        }
    }
}
