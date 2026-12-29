//! The outline that Word for Windows gives a glyph whose bold it makes itself, where it draws the
//! glyph as a path and not as text: the regular glyph's outline moved outward by half a
//! fiftieth of the font size, then the whole shrunk by a fiftieth, with the glyph's left and
//! lower edges kept in place. A glyph drawn that much smaller, moved, and stroked in its own
//! color with pointed corners covers the same shape.

use f_office_paint::{GlyphRun, Join, Outline};
use f_office_units::Length;

use super::shadow_path::DevicePlace;
use crate::params::SYNTHETIC_BOLD_PARTS;
use crate::text::Face;

/// How a glyph of one drawn size is drawn to cover the outline of its synthetic bold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BoldOutline {
    /// The font size to draw the regular glyph at.
    pub(super) size: Length,
    /// How far right of its place, and above it, the glyph's origin lies.
    pub(super) shift: Length,
    /// The width of the line along the glyph's outline, half of which lies outside it.
    pub(super) line: Length,
}

impl BoldOutline {
    /// The form of a glyph whose bold is drawn at `size`.
    pub(super) fn of(size: Length) -> Self {
        let line = size.div_round(SYNTHETIC_BOLD_PARTS + 1);
        Self {
            size: size - line,
            shift: line.div_round(2),
            line,
        }
    }

    /// The place of the regular glyph that covers the bold one at `place`.
    pub(super) fn place(self, place: DevicePlace) -> DevicePlace {
        DevicePlace {
            x: place.x + self.shift,
            y: place.y - self.shift,
            ..place
        }
    }

    /// The runs that draw `run`, the bold glyphs of `face`, as Word's paths: the run's text
    /// without ink at its places, then its line along the bold outline, if it has one of its
    /// own, and its interior.
    pub(super) fn runs(self, run: GlyphRun, face: &Face) -> Vec<GlyphRun> {
        let mut drawn = GlyphRun {
            size: self.size,
            text: String::new(),
            ..run.clone()
        };
        for glyph in &mut drawn.glyphs {
            glyph.x += self.shift;
            glyph.y -= self.shift;
            (glyph.text_start, glyph.text_end) = (0, 0);
        }
        let own = face.outline.filter(|line| line.width > Length::ZERO);
        let color = drawn.color;
        let interior = own.map_or(self.line, |line| self.line - line.width);
        let filled = GlyphRun {
            outline: (interior > Length::ZERO).then_some(Outline {
                width: interior,
                color,
                join: Join::Miter,
            }),
            ..drawn.clone()
        };
        let line = own.map(|line| GlyphRun {
            outline: Some(Outline {
                width: self.line + line.width,
                ..line
            }),
            ..drawn
        });
        let text = GlyphRun {
            outline: None,
            filled: false,
            effect: run.effect || (run.filled && own.is_some()),
            ..run
        };
        [Some(text), line, Some(filled)]
            .into_iter()
            .flatten()
            .collect()
    }
}

#[cfg(test)]
mod tests;
