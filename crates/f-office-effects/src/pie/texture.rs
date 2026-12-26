//! Where the tiles of a slice's pattern lie on its faces. Each slice has a texture, a picture of
//! its pattern at 200 pixels per inch whose sides are powers of two. Across, the texture covers a
//! full turn of the wall, and on the top face the width of the slice's box times the perimeter of
//! a circle of diameter 1. Down, it covers the depth of the box on the top face, from the back,
//! and the same length of the wall, from its top.

use super::camera::Camera;
use crate::{Angle, DEGREE, Slice, SliceTile, trig};

/// The pixels of a tile's side in the texture: 6 pt at 200 pixels per inch.
const TILE: f64 = 50.0 / 3.0;

/// The longest box side in the picture, in pixels, that a texture of [`SMALL_ACROSS`] by
/// [`SMALL_DOWN`] pixels serves. Twice the side takes twice the pixels.
const SMALL_BOX: f64 = 320.5;

/// The pixels across the texture of a box side up to [`SMALL_BOX`].
const SMALL_ACROSS: f64 = 1_024.0;

/// The pixels down the texture of a box side up to [`SMALL_BOX`].
const SMALL_DOWN: f64 = 256.0;

/// The perimeter of the circle of diameter 1 by which the texture passes the top face: that of
/// 32 chords.
const PERIMETER: f64 = 3.1365;

/// Where the first whole tile starts in the texture, across and down, in pixels.
const FIRST: [f64; 2] = [8.5, 13.2];

/// The part of the texture across at which the middle of the slice's box lies on the top face.
const MIDDLE: f64 = 0.159_16;

/// A quarter turn.
const QUARTER: i64 = 90 * DEGREE;

/// How a slice's texture lies on it. Places on the slice are in its radii from its apex: to the
/// right, away from the viewer, and up from its bottom face.
pub(super) struct Texture {
    /// The box of the slice's top face: its middle across, its width, its back edge and its depth.
    middle: f64,
    width: f64,
    back: f64,
    depth: f64,
    /// The pixels across the texture and down it.
    sides: [f64; 2],
    /// The slice's clockwise end, from which the texture runs around the wall.
    end: Angle,
}

/// The least and the greatest of `values`, and 0 when `with_apex`.
fn range(values: impl Iterator<Item = f64>, with_apex: bool) -> (f64, f64) {
    let start = if with_apex {
        (0.0, 0.0)
    } else {
        (f64::INFINITY, f64::NEG_INFINITY)
    };
    values.fold(start, |(low, high), value| {
        (low.min(value), high.max(value))
    })
}

/// The pixels of a texture side for a box side of `length` pixels in the picture, where one of up
/// to [`SMALL_BOX`] takes `small`: the least power of two that serves it.
fn side(length: f64, small: f64) -> f64 {
    let (mut pixels, mut serves) = (small, SMALL_BOX);
    while serves < length {
        pixels *= 2.0;
        serves *= 2.0;
    }
    while pixels > 1.0 && serves >= 2.0 * length {
        pixels /= 2.0;
        serves /= 2.0;
    }
    pixels
}

impl Texture {
    /// The texture of `slice`, whose apex stands at `apex` in the picture of `camera`.
    pub(super) fn of(slice: &Slice, camera: &Camera, apex: (f64, f64)) -> Self {
        let (start, end) = (slice.start.0, slice.start.0 + slice.swing.0);
        let full = slice.swing.0 >= 4 * QUARTER;
        let quarters = (0..=8).map(|n| (start.div_euclid(QUARTER) + n) * QUARTER);
        let rim: Vec<(f64, f64)> = quarters
            .filter(|angle| (start..=end).contains(angle))
            .chain([start, end])
            .map(trig::sin_cos)
            .collect();
        let (left, right) = range(rim.iter().map(|&(_, cos)| cos), !full);
        let (front, back) = range(rim.iter().map(|&(sin, _)| -sin), !full);
        let radius = camera.slice_radius;
        let length = |(x0, y0): (f64, f64), (x1, y1): (f64, f64), z: f64| {
            let [from, to] = [(x0, y0), (x1, y1)]
                .map(|(x, y)| camera.project((apex.0 + radius * x, apex.1 + radius * y, z)));
            crate::math::norm2(to.x - from.x, to.y - from.y)
        };
        let (top, bottom) = (camera.z_top, camera.z_bottom);
        let sideways = |y| length((left, y), (right, y), top);
        let deep = |x, z| length((x, front), (x, back), z);
        let around = sideways(front) + sideways(back) + deep(left, top) + deep(right, top);
        let down =
            deep(left, top).max(deep(left, bottom)) + deep(right, top).max(deep(right, bottom));
        Self {
            middle: f64::midpoint(left, right),
            width: right - left,
            back,
            depth: back - front,
            sides: [
                side(around / 4.0, SMALL_ACROSS),
                side(down / 2.0, SMALL_DOWN),
            ],
            end: Angle(end),
        }
    }

    /// The place in the texture, in pixels, of the point `(x, y)` of the top face.
    pub(super) fn on_top(&self, (x, y): (f64, f64)) -> [f64; 2] {
        self.at(
            MIDDLE + (x - self.middle) / (self.width * PERIMETER),
            (self.back - y) / self.depth,
        )
    }

    /// The place in the texture, in pixels, of the point `below` the top face on the wall in the
    /// direction `angle`, and on the cut face that meets the wall there.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a part of a turn is far below 2^52"
    )]
    pub(super) fn on_wall(&self, angle: i64, below: f64) -> [f64; 2] {
        let turn = (self.end.0 - angle) as f64 / (4 * QUARTER) as f64;
        self.at(turn, below / self.depth)
    }

    /// The place in the texture, in pixels, of the parts `across` and `down` of the texture.
    fn at(&self, across: f64, down: f64) -> [f64; 2] {
        [self.sides[0] * across, self.sides[1] * down]
    }
}

/// The color of the texture of `tile` at the place `(across, down)`, in pixels: that of the four
/// nearest pixels blended by how near their centers lie.
pub(crate) fn color(tile: &SliceTile, [across, down]: [f64; 2]) -> [f64; 3] {
    let (left, upper) = ((across - 0.5).floor(), (down - 0.5).floor());
    let (to_right, to_lower) = (across - 0.5 - left, down - 0.5 - upper);
    let mut color = [0.0; 3];
    for (row, part_down) in [(upper, 1.0 - to_lower), (upper + 1.0, to_lower)] {
        for (column, part) in [(left, 1.0 - to_right), (left + 1.0, to_right)] {
            for (sum, channel) in color.iter_mut().zip(pixel(tile, [column, row])) {
                *sum += f64::from(channel) * part * part_down;
            }
        }
    }
    color
}

/// The pixel of the texture of `tile` in the column and the row `at`: the tile's own pixel that
/// lies there when the tile is stretched to [`TILE`] pixels.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a place within the tile is at least 0 and below its few pixels"
)]
fn pixel(tile: &SliceTile, at: [f64; 2]) -> [u8; 3] {
    let side = f64::from(tile.side);
    let own = |at: f64, first: f64| (((at - first) / TILE).rem_euclid(1.0) * side) as usize;
    let (column, row) = (own(at[0], FIRST[0]), own(at[1], FIRST[1]));
    let index = row * tile.side as usize + column;
    tile.pixels.get(index).copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_next_power_of_two_past_each_limit() {
        for (length, pixels) in [(100.0, 512.0), (200.0, 1_024.0), (330.0, 2_048.0)] {
            assert_eq!(side(length, SMALL_ACROSS).to_bits(), f64::to_bits(pixels));
        }
    }

    #[test]
    fn stretches_a_tile_of_16_pixels_to_whole_pixels_of_the_texture() {
        // A tile whose first pixel is dark: three of them cover 50 pixels of the texture.
        let mut pixels = vec![[255; 3]; 256];
        pixels[0] = [0; 3];
        let tile = SliceTile::new(16, pixels).unwrap();
        let dark = |place: &dyn Fn(f64) -> [f64; 2]| -> Vec<u32> {
            (0..100_u32)
                .filter(|&at| pixel(&tile, place(f64::from(at))) == [0; 3])
                .collect()
        };
        assert_eq!(dark(&|at| [at, 14.0]), [9, 26, 42, 59, 76, 92]);
        assert_eq!(dark(&|at| [9.0, at]), [14, 30, 47, 64, 80, 97]);
        // Between two pixels the colors blend.
        let blend = color(&tile, [9.0, 14.5]);
        assert!(blend.iter().all(|c| (c - 127.5).abs() < 1e-9), "{blend:?}");
    }
}
