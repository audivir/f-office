//! The frame budget: how much the viewport may draw at once, on the UI thread, in the frame of an
//! edit, for all the pages that the edit changed together. It counts the predicted raster time of
//! each drawing's regions and the bytes of the new images that GPUI uploads for them. A drawing
//! that would go past either goes to the raster worker, as a whole page does.

use super::strips::StripPlan;

/// The predicted raster time that the drawings at once in the frame of an edit may take
/// together, in milliseconds: of the 16.7 ms of a frame at 60 Hz, the 2 to 4 ms that the input,
/// the layout and the presentation leave for drawing.
pub const FRAME_DRAW_MS: f64 = 4.0;

/// The bytes of the new images that the drawings at once in the frame of an edit may give GPUI
/// to upload together: two strips of the grid of a Letter page at 192 dpi, 256 rows of 1,632
/// pixels, as an edit across a border of the grid draws at most.
pub const FRAME_UPLOAD_BYTES: u64 = 2 * 256 * 1_632 * 4;

/// The raster time of one request of a region besides its pixels, in milliseconds: the replay of
/// every item of the page that the rasterizer makes for each region, in which a glyph run off the
/// region reads no outline. Measured on a page of 11 pt text at 192 dpi in a release build,
/// fitted by least squares to the times of strips of 4, 16 and 64
/// rows.
const REQUEST_MS: f64 = 0.072;

/// The raster time of each pixel of a region of text, in nanoseconds, from the same fit.
const PIXEL_NS: f64 = 2.23;

/// The bytes of one pixel of a drawing.
const PIXEL_BYTES: u64 = 4;

/// What the drawings at once in the frame of an edit spent of the frame budget so far.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameBudget {
    draw_ms: f64,
    upload_bytes: u64,
}

impl FrameBudget {
    /// Takes the cost of drawing `plan` at once when it fits in what the frame has left, and says
    /// whether it fit.
    pub fn take(&mut self, plan: &StripPlan) -> bool {
        let (draw_ms, upload_bytes) = cost(plan);
        let fits = self.draw_ms + draw_ms <= FRAME_DRAW_MS
            && self.upload_bytes + upload_bytes <= FRAME_UPLOAD_BYTES;
        if fits {
            self.draw_ms += draw_ms;
            self.upload_bytes += upload_bytes;
        }
        fits
    }
}

/// The predicted raster time of drawing `plan` in milliseconds, and the bytes of the new images
/// that it makes.
#[must_use]
pub fn cost(plan: &StripPlan) -> (f64, u64) {
    let requests = f64::from(u32::try_from(plan.regions().len()).unwrap_or(u32::MAX));
    let pixels = f64::from(plan.drawn_rows()) * f64::from(plan.width());
    let draw_ms = requests * REQUEST_MS + pixels * PIXEL_NS / 1e6;
    let upload_bytes = u64::from(plan.drawn_rows()) * u64::from(plan.width()) * PIXEL_BYTES;
    (draw_ms, upload_bytes)
}

#[cfg(test)]
mod tests {
    use super::{FRAME_UPLOAD_BYTES, FrameBudget, cost};
    use crate::viewport::strips::{StripPlan, Strips, band_of, filled};

    /// A white whole drawing of a Letter page at 192 dpi.
    fn letter() -> Strips {
        filled(1_632, 2_112, [255; 4])
    }

    #[test]
    fn a_line_fits_and_a_whole_page_does_not() {
        let page = letter();
        let line = StripPlan::patch(&page, None, &band_of(300, 340)).unwrap();
        let (draw_ms, upload_bytes) = cost(&line);
        assert!(draw_ms < 0.5, "{draw_ms}");
        assert_eq!(upload_bytes, 40 * 1_632 * 4);
        assert!(FrameBudget::default().take(&line));
        assert!(!FrameBudget::default().take(&StripPlan::whole(1_632, 2_112)));
    }

    #[test]
    fn two_strips_of_the_grid_fit_and_three_do_not() {
        let page = letter();
        let two = StripPlan::patch(&page, None, &band_of(0, 512)).unwrap();
        assert_eq!(cost(&two).1, FRAME_UPLOAD_BYTES);
        assert!(FrameBudget::default().take(&two));
        let three = StripPlan::patch(&page, None, &band_of(0, 768)).unwrap();
        assert!(!FrameBudget::default().take(&three));
    }

    #[test]
    fn the_budget_holds_for_all_the_pages_of_a_frame_together() {
        let page = letter();
        let strip = StripPlan::patch(&page, None, &band_of(0, 256)).unwrap();
        let line = StripPlan::patch(&page, None, &band_of(300, 340)).unwrap();
        let mut frame = FrameBudget::default();
        assert!(frame.take(&strip), "the first page");
        assert!(frame.take(&strip), "the second page");
        assert!(!frame.take(&line), "the third page goes to the worker");
        assert_eq!(
            frame.upload_bytes, FRAME_UPLOAD_BYTES,
            "a refused plan costs nothing"
        );
    }
}
