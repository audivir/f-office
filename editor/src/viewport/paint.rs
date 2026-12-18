//! Painting the viewport: the back of the scroll area, and for each page near the viewport its
//! paper with its edge line, and its drawing in the drawing's own box or its page preview
//! stretched to the page's box, as the Tier 1 viewer shows a page. A drawing paints strip by
//! strip, each strip in its share of the drawing's box, so that two strips that meet share one
//! edge; a drawing at the device's resolution thus shows one pixel on each device pixel.

use std::sync::Arc;

use f_office_docs::Rect;
use gpui::{Bounds, Corners, Hsla, Pixels, Point, RenderImage, Window, fill, point, px, rgb, size};

use super::strips::{Strip, Strips};
use crate::theme::Palette;

/// The width of the line around a page's paper, in CSS pixels.
const PAGE_LINE_WIDTH: f64 = 1.0;

/// The color of a page's paper, white in both themes, as a page of Word is.
const PAPER: u32 = 0x00ff_ffff;

/// The colors of the scroll area and of the pages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageColors {
    /// The back of the scroll area around the pages.
    pub back: Hsla,
    /// A page's paper, where its drawing has not come yet.
    pub paper: Hsla,
    /// The line around a page's paper.
    pub page_line: Hsla,
}

impl PageColors {
    /// The colors of the theme of `palette`: its background around the pages and its page line,
    /// on white paper.
    #[must_use]
    pub fn of(palette: &Palette) -> Self {
        Self {
            back: palette.background.hsla(),
            paper: rgb(PAPER).into(),
            page_line: palette.page_line.hsla(),
        }
    }
}

/// One page to paint: its box in the viewport and what shows it, when anything does.
#[derive(Clone)]
pub struct PagePaint {
    /// The page's box relative to the viewport's top left corner, in CSS pixels.
    pub place: Rect,
    /// The page's drawing or page preview.
    pub image: Option<PageImage>,
}

/// What shows a page: the strips of its drawing, or its page preview.
#[derive(Clone)]
pub enum PageImage {
    /// The strips of the page's drawing.
    Drawing {
        /// The strips.
        strips: Strips,
        /// The drawing's box relative to the viewport's top left corner, in CSS pixels: from
        /// the page's top left corner, at the drawing's own resolution.
        place: Rect,
    },
    /// The page preview.
    Preview(Arc<RenderImage>),
}

/// Paints the back of the viewport `bounds` and the `pages` on it. The caller clips the paint to
/// `bounds`.
pub fn paint_pages(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    pages: &[PagePaint],
    colors: PageColors,
    paper_only: bool,
) {
    if !paper_only {
        window.paint_quad(fill(bounds, colors.back));
    }
    for page in pages {
        if !paper_only {
            let line = Rect {
                left: page.place.left - PAGE_LINE_WIDTH,
                top: page.place.top - PAGE_LINE_WIDTH,
                width: page.place.width + 2.0 * PAGE_LINE_WIDTH,
                height: page.place.height + 2.0 * PAGE_LINE_WIDTH,
            };
            window.paint_quad(fill(window_bounds(bounds.origin, line), colors.page_line));
        }
        let paper = window_bounds(bounds.origin, page.place);
        window.paint_quad(fill(paper, colors.paper));
        match &page.image {
            Some(PageImage::Preview(image)) => paint_image(window, (paper, paper), image),
            Some(PageImage::Drawing { strips, place }) => {
                for strip in strips.strips() {
                    let (shown, whole) = strip_boxes(*place, strips.height(), strip);
                    let boxes = (
                        window_bounds(bounds.origin, shown),
                        window_bounds(bounds.origin, whole),
                    );
                    paint_image(window, boxes, strip.image());
                }
            }
            None => {}
        }
    }
}

/// Paints the part of `image` in the first of `boxes`, where the whole image takes the second.
fn paint_image(
    window: &mut Window,
    (shown, whole): (Bounds<Pixels>, Bounds<Pixels>),
    image: &Arc<RenderImage>,
) {
    // A failed upload leaves the paper, as a page whose drawing has not come.
    let _ = window.paint_image(shown, whole, Corners::default(), image.clone(), 0, false);
}

/// The boxes in the viewport of `strip` of a drawing `height` rows tall whose box is `place`:
/// the box of the rows that the strip shows, and the box that its whole image would take. Each
/// edge lies at its row's share of the drawing's height, so that two strips that meet share one
/// edge.
#[must_use]
pub fn strip_boxes(place: Rect, height: u32, strip: &Strip) -> (Rect, Rect) {
    let at = |row: f64| place.top + place.height * row / f64::from(height);
    let band = |top: f64, bottom: f64| Rect {
        top: at(top),
        height: at(bottom) - at(top),
        ..place
    };
    let image_top = f64::from(strip.top()) - f64::from(strip.rows().start);
    let image_rows = f64::from(strip.image().size(0).height.0);
    (
        band(f64::from(strip.top()), f64::from(strip.bottom())),
        band(image_top, image_top + image_rows),
    )
}

/// The window's box of `rect`, a box of the viewport whose top left corner is `origin`.
#[must_use]
pub fn window_bounds(origin: Point<Pixels>, rect: Rect) -> Bounds<Pixels> {
    Bounds {
        origin: point(origin.x + css(rect.left), origin.y + css(rect.top)),
        size: size(css(rect.width), css(rect.height)),
    }
}

/// The viewport point of the window point `at`, for a viewport whose top left corner is
/// `origin`, in CSS pixels.
#[must_use]
pub fn viewport_point(origin: Point<Pixels>, at: Point<Pixels>) -> (f64, f64) {
    (
        f64::from(f32::from(at.x - origin.x)),
        f64::from(f32::from(at.y - origin.y)),
    )
}

/// A length in CSS pixels as GPUI's logical pixels, which are the same unit; lengths of the
/// window lie far inside the range of `f32`.
fn css(length: f64) -> Pixels {
    px(length as f32)
}

#[cfg(test)]
mod tests {
    use super::{strip_boxes, viewport_point, window_bounds};
    use crate::viewport::strips::{StripPlan, band_of, filled};
    use f_office_docs::Rect;
    use gpui::{point, px};

    #[test]
    fn strips_that_meet_share_one_edge_and_crops_place_their_whole_image() {
        // 600 rows shown at 2 device pixels per CSS pixel; a band redrawn in the second strip.
        let earlier = filled(4, 600, [255; 4]);
        let plan = StripPlan::patch(&earlier, None, &band_of(300, 330)).unwrap();
        let band = filled(4, 30, [0, 0, 0, 255]).strips()[0].image().clone();
        let strips = plan.strips(&[band]).unwrap();
        let place = Rect {
            left: 10.0,
            top: 20.0,
            width: 2.0,
            height: 300.0,
        };
        let boxes: Vec<(Rect, Rect)> = strips
            .strips()
            .iter()
            .map(|strip| strip_boxes(place, 600, strip))
            .collect();
        for pair in boxes.windows(2) {
            assert_eq!(pair[0].0.bottom(), pair[1].0.top, "{pair:?}");
        }
        assert_eq!(boxes[0].0.top, 20.0);
        assert_eq!(boxes.last().unwrap().0.bottom(), 320.0);
        // The crop of rows 330 to 512 shows rows 74 to 256 of the image of rows 256 to 512.
        let (shown, whole) = boxes[3];
        assert_eq!((shown.top, shown.height), (185.0, 91.0));
        assert_eq!((whole.top, whole.height), (148.0, 128.0));
    }

    #[test]
    fn viewport_boxes_move_to_the_window_and_back() {
        let origin = point(px(10.0), px(44.0));
        let rect = Rect {
            left: 12.0,
            top: 24.0,
            width: 816.0,
            height: 1056.0,
        };
        let bounds = window_bounds(origin, rect);
        assert_eq!(bounds.origin, point(px(22.0), px(68.0)));
        assert_eq!(viewport_point(origin, bounds.origin), (12.0, 24.0));
    }
}
