//! The edges of the rectangles, rounded rectangles and ellipses of a WMF file drawn on the
//! pixels of a screen.
//!
//! On such a screen, each edge of the box goes from logical units to the nearest step of a
//! pixel (a half goes up), counted from the screen's pixel 0 with the place of the logical origin
//! also taken to its nearest step. The edge with the larger place on the screen moves one pixel
//! in, and the edge comes back to the nearest whole logical unit (a half goes up), counted from
//! the logical origin's place taken to its nearest whole unit. The shape is then drawn at the
//! exact places of those units.

use std::cmp::Ordering;

use crate::ScreenGrid;
use crate::geometry::{Point, Rectangle, Size};
use crate::map::Affine;

/// A screen's pixels in the player's device pixels: the size of one pixel and the place of the
/// screen's pixel 0, across and down, and the steps of a pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Grid {
    pixel: (f64, f64),
    zero: (f64, f64),
    steps: f64,
}

/// What a place on the screen may lie below a half of a step and still count as the half, for
/// the rounding errors of floating point.
const HALF_SLACK: f64 = 1e-7;

/// `value` to the nearest whole number, a half up.
fn half_up(value: f64) -> f64 {
    (value + 0.5 + HALF_SLACK).floor()
}

/// One side of a grid: the steps of a logical unit, `scale`, and the place of the logical
/// origin, `translation`, in steps from the screen's pixel 0.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Side {
    scale: f64,
    translation: f64,
    steps: f64,
}

impl Side {
    /// The side of a transform with `scale` device pixels a unit and the logical origin at
    /// `move_to`, on pixels of `pixel` device pixels from `zero`, or `None` when the side does
    /// not map.
    fn new(scale: f64, move_to: f64, pixel: f64, zero: f64, steps: f64) -> Option<Self> {
        let side = Self {
            scale: steps * scale / pixel,
            translation: steps * (move_to - zero) / pixel,
            steps,
        };
        (side.scale.is_finite() && side.scale != 0.0 && side.translation.is_finite())
            .then_some(side)
    }

    /// The logical places of the edges `a` and `b` on the screen.
    fn place(self, a: f64, b: f64) -> (f64, f64) {
        let on_screen = |edge: f64| half_up(self.scale * edge + half_up(self.translation));
        let (screen_a, screen_b) = (on_screen(a), on_screen(b));
        let back =
            |place: f64| half_up(place / self.scale - half_up(self.translation / self.scale));
        match screen_a.total_cmp(&screen_b) {
            Ordering::Greater => (back(screen_a - self.steps), back(screen_b)),
            Ordering::Less => (back(screen_a), back(screen_b - self.steps)),
            Ordering::Equal => (back(screen_a), back(screen_b)),
        }
    }
}

impl Grid {
    /// The grid of `screen` for a viewport at `origin` with `extent` in device pixels, whose
    /// window spans the screen's pixels from its start.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a screen's start counts far fewer pixels than the 2^53 that an f64 holds exactly"
    )]
    pub(crate) fn new(screen: ScreenGrid, origin: Point, extent: Size) -> Self {
        let pixel = (
            extent.width / f64::from(screen.pixels.0),
            extent.height / f64::from(screen.pixels.1),
        );
        let start = (screen.start.0 as f64, screen.start.1 as f64);
        Self {
            pixel,
            zero: (origin.x - start.0 * pixel.0, origin.y - start.1 * pixel.1),
            steps: f64::from(screen.steps),
        }
    }

    /// `corners` in logical units where the screen puts them under `transform`, from logical
    /// units to device pixels; `corners` as they are when the transform turns or shears.
    pub(crate) fn place(self, corners: Rectangle, transform: Affine) -> Rectangle {
        let [sx, b, c, sy, tx, ty] = transform.0;
        if b != 0.0 || c != 0.0 {
            return corners;
        }
        let across = Side::new(sx, tx, self.pixel.0, self.zero.0, self.steps);
        let down = Side::new(sy, ty, self.pixel.1, self.zero.1, self.steps);
        let (Some(across), Some(down)) = (across, down) else {
            return corners;
        };
        let (left, right) = across.place(corners.left, corners.right);
        let (top, bottom) = down.place(corners.top, corners.bottom);
        Rectangle {
            left,
            top,
            right,
            bottom,
        }
    }
}

#[cfg(test)]
mod tests;
