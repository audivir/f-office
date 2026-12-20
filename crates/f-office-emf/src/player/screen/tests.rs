//! Tests of the edges of WMF boxes drawn on the pixels of a screen.

use super::Grid;
use crate::ScreenGrid;
use crate::geometry::{Point, Rectangle, Size};
use crate::map::Affine;

/// The grid and the transform of a window of `units` logical units across and down, from the
/// logical origin `origin`, over a viewport at `viewport` that spans `extent` device pixels and
/// the screen's `pixels` whole pixels from its pixel `start`.
fn screen(
    units: f64,
    origin: f64,
    viewport: f64,
    extent: f64,
    pixels: u32,
    start: i64,
) -> (Grid, Affine) {
    let grid = ScreenGrid::new((pixels, pixels), (start, start), 16).unwrap();
    let scale = extent / units;
    let transform = Affine([
        scale,
        0.0,
        0.0,
        scale,
        viewport - origin * scale,
        viewport - origin * scale,
    ]);
    let grid = Grid::new(
        grid,
        Point::new(viewport, viewport),
        Size::new(extent, extent),
    );
    (grid, transform)
}

fn square(near: f64, far: f64) -> Rectangle {
    Rectangle {
        left: near,
        top: near,
        right: far,
        bottom: far,
    }
}

#[test]
fn far_edges_come_one_pixel_in_and_near_edges_to_their_nearest_unit() {
    // 2,540 units over 96 pixels: 500 units lie at 302.36 sixteenths, which come back as
    // 499.40 units; 1,500 lie at 907.09, one pixel less is 891, which comes back as 1,473.40.
    let (grid, transform) = screen(2540.0, 0.0, 0.0, 96.0, 96, 0);
    assert_eq!(
        grid.place(square(500.0, 1500.0), transform),
        square(499.0, 1473.0)
    );
}

#[test]
fn the_window_origin_counts_on_the_screen_at_its_nearest_step() {
    // From the origin at -3 units, 1.81 sixteenths from pixel 0, taken as 2.
    let (grid, transform) = screen(2540.0, -3.0, 0.0, 96.0, 96, 0);
    assert_eq!(
        grid.place(square(500.0, 1500.0), transform),
        square(500.0, 1474.0)
    );
}

#[test]
fn a_window_that_starts_on_a_later_pixel_comes_back_from_that_pixel_at_whole_units() {
    // 1,000 units over 37 pixels from the pixel 3, which lies 81.08 units from the origin at
    // -41, taken as 81: the edges come back 6/125 sixteenths further.
    let (grid, transform) = screen(1000.0, -41.0, 3.3, 37.4, 37, 3);
    assert_eq!(
        grid.place(square(100.0, 733.0), transform),
        square(99.0, 706.0)
    );
}

#[test]
fn a_window_that_starts_before_the_screen() {
    // 600 units over 23 pixels from the pixel -2, with the origin at 53.
    let (grid, transform) = screen(600.0, 53.0, -1.7, 22.6, 23, -2);
    assert_eq!(
        grid.place(square(70.0, 410.0), transform),
        square(69.0, 382.0)
    );
}

#[test]
fn boxes_whose_corners_come_in_another_order_move_the_edge_further_right() {
    let (grid, transform) = screen(2540.0, 0.0, 0.0, 96.0, 96, 0);
    let flipped = Rectangle {
        left: 1500.0,
        top: 1500.0,
        right: 500.0,
        bottom: 500.0,
    };
    let placed = Rectangle {
        left: 1473.0,
        top: 1473.0,
        right: 499.0,
        bottom: 499.0,
    };
    assert_eq!(grid.place(flipped, transform), placed);
}

#[test]
fn a_turned_transform_keeps_the_corners() {
    let (grid, _) = screen(2540.0, 0.0, 0.0, 96.0, 96, 0);
    let turned = Affine([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]);
    assert_eq!(
        grid.place(square(500.0, 1500.0), turned),
        square(500.0, 1500.0)
    );
}

#[test]
fn no_grid_without_pixels_or_steps() {
    assert_eq!(ScreenGrid::new((0, 5), (0, 0), 16), None);
    assert_eq!(ScreenGrid::new((5, 5), (0, 0), 0), None);
}
