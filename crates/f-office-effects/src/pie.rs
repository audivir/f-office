//! The triangles of a 3-D pie in its picture, and the points of its top face and outer rim there.

mod camera;
mod mesh;
mod texture;

use crate::samples;
use crate::{Angle, FacePoint, PicturePoint, Pie, Share, WHOLE, trig};

pub(crate) use mesh::tone;
pub(crate) use texture::color as tile_color;

/// Draws `pie` into RGBA pixels of `size`, or `None` when the pie fits it from no distance.
pub(crate) fn draw(size: (u32, u32), pie: &Pie) -> Option<Vec<u8>> {
    let camera = camera::Camera::fitted(size, pie)?;
    let (triangles, inks) = mesh::triangles(pie, &camera);
    Some(samples::draw_with_inks(size, &triangles, &inks))
}

/// Where the point of a slice's top face at `reach` of its radius from its own apex (which is
/// pulled out by `explosion` percent of its radius), in the direction `angle`, lands in a
/// picture of `size`. `None` when the pie fits the picture from no distance or the point lands
/// outside it.
pub(crate) fn top_point(
    size: (u32, u32),
    pie: &Pie,
    angle: Angle,
    reach: Share,
    explosion: u32,
) -> Option<PicturePoint> {
    let camera = camera::Camera::fitted(size, pie)?;
    let radius = (f64::from(reach.0) / f64::from(WHOLE) + f64::from(explosion) / 100.0)
        * camera.slice_radius;
    project_point(size, &camera, angle, radius, camera.z_top)
}

/// Where the outer silhouette rim of a slice pulled out by `explosion` percent of its radius in
/// the direction `angle` lands in a picture of `size`: the bottom rim on the front half
/// (`sin(angle) > 0`, where the side wall faces the viewer) and the top rim on the back half.
pub(crate) fn rim_point(
    size: (u32, u32),
    pie: &Pie,
    angle: Angle,
    explosion: u32,
) -> Option<PicturePoint> {
    let camera = camera::Camera::fitted(size, pie)?;
    let (sin, _) = trig::sin_cos(angle.0);
    let radius = (1.0 + f64::from(explosion) / 100.0) * camera.slice_radius;
    let z = if sin >= 0.0 {
        camera.z_bottom
    } else {
        camera.z_top
    };
    project_point(size, &camera, angle, radius, z)
}

/// Where the point `(across, forward)` of the pie's top face, or of its bottom face for `bottom`,
/// lands in a picture of `size`: how far it lies to the right of the face's center and how far
/// toward the viewer, in 100,000ths of the slices' radius.
pub(crate) fn face_point(
    size: (u32, u32),
    pie: &Pie,
    (across, forward): (i32, i32),
    bottom: bool,
) -> Option<FacePoint> {
    let camera = camera::Camera::fitted(size, pie)?;
    let z = if bottom {
        camera.z_bottom
    } else {
        camera.z_top
    };
    let radii = |part: i32| f64::from(part) / f64::from(WHOLE) * camera.slice_radius;
    let point = (radii(across), -radii(forward), z);
    let larger = camera.magnification(point) / camera.magnification((0.0, 0.0, z));
    Some(FacePoint {
        point: project(size, &camera, point)?,
        magnification: magnification_share(larger)?,
    })
}

/// `factor` as a share, rounded to the nearest, or `None` when it is not above 0 or too large.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the factor is checked to lie in range before the cast"
)]
fn magnification_share(factor: f64) -> Option<Share> {
    let units = (factor * f64::from(WHOLE)).round();
    (units > 0.0 && units <= f64::from(u32::MAX)).then_some(Share(units as u32))
}

/// Projects `(radius * cos(angle), -radius * sin(angle), z)` through `camera` into picture
/// shares, or `None` if it lands outside `size`.
fn project_point(
    size: (u32, u32),
    camera: &camera::Camera,
    angle: Angle,
    radius: f64,
    z: f64,
) -> Option<PicturePoint> {
    let (sin, cos) = trig::sin_cos(angle.0);
    project(size, camera, (radius * cos, -radius * sin, z))
}

/// Projects `point` through `camera` into picture shares, or `None` if it lands outside `size`.
fn project(
    size: (u32, u32),
    camera: &camera::Camera,
    point: (f64, f64, f64),
) -> Option<PicturePoint> {
    let point = camera.project(point);
    Some(PicturePoint {
        across: share_of(point.x, size.0)?,
        down: share_of(point.y, size.1)?,
    })
}

/// `at` as a share of `whole`, rounded to the nearest, or `None` outside 0 to the whole.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the share is checked to lie between 0 and the whole before the cast"
)]
fn share_of(at: f64, whole: u32) -> Option<Share> {
    let units = (at / f64::from(whole) * f64::from(WHOLE)).round();
    (0.0..=f64::from(WHOLE))
        .contains(&units)
        .then_some(Share(units as u32))
}
