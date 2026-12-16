//! The plans of strips: a whole drawing draws each strip of the grid, a patch draws in each strip
//! of the grid the rows from its first drawn row to its last and keeps every other row as a crop
//! of the earlier drawing's images, in place or moved, and the strips and image bytes of a
//! drawing stay under their limits after many patches.

use std::ops::Range;
use std::sync::Arc;

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use super::{IMAGE_BYTES_SHARE, STRIP_LIMIT, STRIP_ROWS, StripPlan, Strips, band_of};

/// The width of the test drawings in pixels.
const WIDTH: u32 = 2;

/// The pixel that marks row `row` of a drawing of generation `tag`.
fn pixel(row: u32, tag: u8) -> [u8; 4] {
    let [low, high, _, _] = row.to_le_bytes();
    [low, high, tag, 255]
}

/// The image of the rows `rows` of a drawing of generation `tag`.
fn image(rows: &Range<u32>, tag: u8) -> Arc<RenderImage> {
    let mut bytes = Vec::new();
    for row in rows.clone() {
        for _ in 0..WIDTH {
            bytes.extend(pixel(row, tag));
        }
    }
    let buffer = RgbaImage::from_raw(WIDTH, rows.end - rows.start, bytes).unwrap();
    Arc::new(RenderImage::new(smallvec![Frame::new(buffer)]))
}

/// The drawing that `plan` makes when the worker draws generation `tag`.
fn drawn(plan: StripPlan, tag: u8) -> Strips {
    let images: Vec<Arc<RenderImage>> =
        plan.regions().iter().map(|rows| image(rows, tag)).collect();
    plan.strips(&images).unwrap()
}

/// The generation and the earlier row that row `row` of `strips` shows.
fn shown(strips: &Strips, row: u32) -> (u8, u32) {
    let pixels = strips.row(row).unwrap();
    (
        pixels[2],
        u32::from(pixels[0]) | (u32::from(pixels[1]) << 8),
    )
}

/// The rows of each strip of `strips`, on the page.
fn places(strips: &Strips) -> Vec<Range<u32>> {
    strips
        .strips()
        .iter()
        .map(|strip| strip.top()..strip.bottom())
        .collect()
}

#[test]
fn a_whole_drawing_draws_each_strip_of_the_grid() {
    let plan = StripPlan::whole(WIDTH, 600);
    assert_eq!(plan.regions(), &[0..256, 256..512, 512..600]);
    assert_eq!((plan.drawn_rows(), plan.kept_rows()), (600, 0));
    let strips = drawn(plan, 1);
    assert_eq!(places(&strips), vec![0..256, 256..512, 512..600]);
    for row in [0, 255, 256, 599] {
        assert_eq!(shown(&strips, row), (1, row));
    }
    assert!(strips.row(600).is_none(), "below the drawing");
    assert_eq!(strips.images().len(), 3);
}

#[test]
fn a_band_draws_its_rows_and_keeps_the_rest_of_its_strip_as_crops() {
    let earlier = drawn(StripPlan::whole(WIDTH, 600), 1);
    let plan = StripPlan::patch(&earlier, None, &band_of(300, 330)).unwrap();
    assert_eq!(plan.regions(), &band_of(300, 330));
    assert_eq!((plan.drawn_rows(), plan.kept_rows()), (30, 570));
    let strips = drawn(plan, 2);
    assert_eq!(
        places(&strips),
        vec![0..256, 256..300, 300..330, 330..512, 512..600]
    );
    assert_eq!(shown(&strips, 299), (1, 299));
    assert_eq!(shown(&strips, 300), (2, 300));
    assert_eq!(shown(&strips, 329), (2, 329));
    assert_eq!(shown(&strips, 330), (1, 330));
    let kept = &earlier.strips()[1];
    assert!(
        strips
            .strips()
            .iter()
            .filter(|strip| Arc::ptr_eq(strip.image(), kept.image()))
            .count()
            == 2,
        "both crops show the earlier strip's image, with no copy"
    );
    assert_eq!(
        strips.images().len(),
        4,
        "three earlier images and the band"
    );
}

#[test]
fn rows_across_a_border_of_the_grid_draw_one_region_in_each_strip() {
    let earlier = drawn(StripPlan::whole(WIDTH, 600), 1);
    let plan = StripPlan::patch(&earlier, None, &[240..250, 252..270, 590..600]).unwrap();
    assert_eq!(plan.regions(), &[240..256, 256..270, 590..600]);
    let strips = drawn(plan, 2);
    assert_eq!(shown(&strips, 251), (2, 251), "a row between drawn rows");
    assert_eq!(shown(&strips, 270), (1, 270));
}

#[test]
fn moved_rows_show_the_earlier_rows_a_number_of_rows_higher() {
    let earlier = drawn(StripPlan::whole(WIDTH, 600), 1);
    // Enter at row 280: the rows from 280 on move down by 20 rows, the new line is drawn.
    let moved = (300..600, 20);
    let plan = StripPlan::patch(&earlier, Some(&moved), &band_of(280, 300)).unwrap();
    assert_eq!(plan.regions(), &band_of(280, 300));
    let strips = drawn(plan, 2);
    assert_eq!(
        places(&strips),
        vec![0..256, 256..280, 280..300, 300..532, 532..600]
    );
    for row in [0, 279] {
        assert_eq!(shown(&strips, row), (1, row));
    }
    assert_eq!(shown(&strips, 290), (2, 290));
    for row in [300, 531, 532, 599] {
        assert_eq!(shown(&strips, row), (1, row - 20), "row {row}");
    }
    let moved_up = (280..580, -20);
    let back = StripPlan::patch(&strips, Some(&moved_up), &band_of(580, 600)).unwrap();
    let back = drawn(back, 3);
    for row in [279, 280, 579] {
        assert_eq!(shown(&back, row).1, row, "row {row} is back");
    }
    assert_eq!(shown(&back, 280).0, 1, "the earlier drawing's row");
}

#[test]
fn rows_from_off_the_drawing_are_refused() {
    let earlier = drawn(StripPlan::whole(WIDTH, 600), 1);
    assert!(StripPlan::patch(&earlier, Some(&(0..100, 20)), &[]).is_err());
    assert!(StripPlan::patch(&earlier, Some(&(500..600, -20)), &[]).is_err());
}

#[test]
fn an_image_of_another_size_is_refused() {
    let plan = StripPlan::whole(WIDTH, 600);
    let images = [
        image(&(0..256), 1),
        image(&(256..500), 1),
        image(&(512..600), 1),
    ];
    assert!(plan.strips(&images).is_err());
    let plan = StripPlan::whole(WIDTH, 600);
    assert!(plan.strips(&images[..2]).is_err(), "too few images");
}

#[test]
fn many_patches_keep_the_strips_and_the_image_bytes_bounded() {
    let height = 2112;
    let mut strips = drawn(StripPlan::whole(WIDTH, height), 0);
    let page_bytes = u64::from(WIDTH) * u64::from(height) * 4;
    for edit in 0..200_u32 {
        // Lines of 20 rows at rows that walk across the page, every third an Enter.
        let top = (edit * 97) % (height - 40);
        let tag = u8::try_from(edit % 250).unwrap() + 1;
        let plan = if edit % 3 == 0 {
            let moved = (top + 20..height, 20);
            StripPlan::patch(&strips, Some(&moved), &band_of(top, top + 20)).unwrap()
        } else {
            StripPlan::patch(&strips, None, &band_of(top, top + 20)).unwrap()
        };
        let next = drawn(plan, tag);
        assert!(next.strips().len() <= STRIP_LIMIT, "edit {edit}");
        let bytes: u64 = next
            .images()
            .iter()
            .map(|image| {
                let size = image.size(0);
                u64::try_from(size.width.0 * size.height.0 * 4).unwrap()
            })
            .sum();
        assert!(bytes <= page_bytes * IMAGE_BYTES_SHARE, "edit {edit}");
        assert_eq!(shown(&next, top).0, tag, "edit {edit} shows its rows");
        strips = next;
    }
    let tops: Vec<u32> = strips.strips().iter().map(|strip| strip.top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(strips.strips().last().unwrap().bottom(), height);
    assert!(
        strips
            .strips()
            .iter()
            .all(|strip| strip.rows().end - strip.rows().start <= STRIP_ROWS)
    );
}
