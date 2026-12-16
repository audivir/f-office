//! What a scene's window shows of the pages' drawings, and the check that the window shows each
//! drawing's pixels one to one, strip by strip, where the caret and the selection do not paint
//! over them.

use f_office_docs::Rect;
use f_office_editor::view::EditorView;
use image::RgbaImage;

/// How far around a mark the check leaves the pixels out, in pixels: the caret's and the
/// selection's edges blend into their neighbours.
const MARK_MARGIN: f64 = 2.0;

/// A page that a window shows with its drawing.
pub struct ShownDrawing {
    /// The page's index.
    pub page: usize,
    /// The drawing's box in the window, in logical pixels.
    pub place: Rect,
    /// The drawing's width and height, in pixels.
    pub size: (u32, u32),
    /// The drawing's BGRA pixels, row by row.
    pub pixels: Vec<u8>,
    /// The number of the drawing's strips.
    pub strips: usize,
    /// The number of the images that the strips show rows of.
    pub images: usize,
}

/// What a window shows of the pages' drawings, and what it paints over them.
pub struct ShownDrawings {
    /// The viewport's box in the window, in logical pixels, which clips the pages.
    pub clip: Rect,
    /// The pages that the window shows with their drawings.
    pub pages: Vec<ShownDrawing>,
    /// The boxes in the window, in logical pixels, that the caret and the selection paint over
    /// the pages.
    pub marks: Vec<Rect>,
}

impl ShownDrawings {
    /// What the window of `view` shows of the pages' drawings in its last frame.
    pub fn of(view: &EditorView) -> Self {
        let viewport = view.viewport();
        let bounds = view.canvas_bounds();
        let left = f64::from(f32::from(bounds.origin.x));
        let top = f64::from(f32::from(bounds.origin.y));
        let in_window = |rect: Rect| Rect {
            left: rect.left + left,
            top: rect.top + top,
            ..rect
        };
        let page_count = viewport.last_visible_page().map_or(0, |last| last + 1);
        let pages = (0..page_count)
            .filter_map(|page| {
                let strips = viewport.drawings().drawing(page)?.strips();
                Some(ShownDrawing {
                    page,
                    place: in_window(viewport.drawing_box(page)?),
                    size: (strips.width(), strips.height()),
                    pixels: strips.pixels()?,
                    strips: strips.strips().len(),
                    images: strips.images().len(),
                })
            })
            .collect();
        let marks = viewport
            .caret_box()
            .into_iter()
            .chain(viewport.selection_boxes())
            .map(in_window)
            .collect();
        Self {
            clip: Rect {
                left,
                top,
                width: f64::from(f32::from(bounds.size.width)),
                height: f64::from(f32::from(bounds.size.height)),
            },
            pages,
            marks,
        }
    }

    /// The differences of `picture`, a picture of one device pixel to the logical pixel, from
    /// the drawings that the window shows: for each page, a line that names the pixels in the
    /// viewport and outside the marks whose color is not the drawing's, or the size of a
    /// drawing whose box takes another number of pixels.
    pub fn differences(&self, picture: &RgbaImage) -> Vec<String> {
        self.pages
            .iter()
            .filter_map(|shown| self.page_differences(picture, shown))
            .collect()
    }

    /// The line of [`ShownDrawings::differences`] of the page `shown`, when it differs.
    fn page_differences(&self, picture: &RgbaImage, shown: &ShownDrawing) -> Option<String> {
        let (width, height) = shown.size;
        if (shown.place.width, shown.place.height) != (f64::from(width), f64::from(height)) {
            return Some(format!(
                "page {}: a drawing of {width} x {height} pixels in a box of {} x {}",
                shown.page, shown.place.width, shown.place.height
            ));
        }
        let mut tally = Tally::default();
        for (x, y, window) in self.compared(shown) {
            let at = ((y * width + x) * 4) as usize;
            let [blue, green, red, _] = shown.pixels[at..at + 4] else {
                unreachable!("a pixel has four bytes")
            };
            let [r, g, b, _] = picture.get_pixel(window.0, window.1).0;
            tally.add(
                (x, y),
                [red, green, blue],
                [r.abs_diff(red), g.abs_diff(green), b.abs_diff(blue)],
            );
        }
        tally.differences(shown)
    }

    /// The drawing's pixels of `shown` that the window shows inside the viewport and outside
    /// the marks, each with its pixel in the window.
    fn compared<'a>(
        &'a self,
        shown: &'a ShownDrawing,
    ) -> impl Iterator<Item = (u32, u32, (u32, u32))> + 'a {
        let (width, height) = shown.size;
        let left = shown.place.left.round();
        let top = shown.place.top.round();
        (0..height).flat_map(move |y| {
            (0..width).filter_map(move |x| {
                let window = (left + f64::from(x), top + f64::from(y));
                self.compares(window)
                    .then_some((x, y, (window.0 as u32, window.1 as u32)))
            })
        })
    }

    /// Whether the window's pixel whose top left corner is `at` lies inside the viewport and
    /// outside the marks.
    fn compares(&self, at: (f64, f64)) -> bool {
        let centre = (at.0 + 0.5, at.1 + 0.5);
        let inside = |rect: &Rect, margin: f64| {
            centre.0 >= rect.left - margin
                && centre.0 < rect.right() + margin
                && centre.1 >= rect.top - margin
                && centre.1 < rect.bottom() + margin
        };
        inside(&self.clip, 0.0) && !self.marks.iter().any(|mark| inside(mark, MARK_MARGIN))
    }
}

/// What the check of one page found.
#[derive(Default)]
struct Tally {
    /// The compared pixels where the drawing has ink, which is not white.
    ink: usize,
    /// The compared pixels whose color is not the drawing's.
    differing: usize,
    /// The largest difference of a channel.
    largest: u8,
    /// The first pixel of the drawing whose color the window does not show.
    first: Option<(u32, u32)>,
}

impl Tally {
    /// Counts the drawing's pixel `at`, of color `color`, whose channels the window shows
    /// `differences` away.
    fn add(&mut self, at: (u32, u32), color: [u8; 3], differences: [u8; 3]) {
        if color != [255; 3] {
            self.ink += 1;
        }
        let difference = differences.into_iter().max().unwrap_or(0);
        if difference > 0 {
            self.differing += 1;
            self.largest = self.largest.max(difference);
            self.first.get_or_insert(at);
        }
    }

    /// The line of [`ShownDrawings::differences`] of the page `shown`, when the window does
    /// not show its drawing, or when the check saw none of its ink.
    fn differences(&self, shown: &ShownDrawing) -> Option<String> {
        if self.ink == 0 {
            return Some(format!(
                "page {}: the check saw none of the drawing's ink",
                shown.page
            ));
        }
        (self.differing > 0).then(|| {
            format!(
                "page {}: {} pixels differ from its drawing of {} strips, by at most {}, the \
                 first at the drawing's pixel {:?}",
                shown.page,
                self.differing,
                shown.strips,
                self.largest,
                self.first.unwrap_or_default()
            )
        })
    }
}
