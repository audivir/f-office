//! The character cells of a section whose grid snaps characters to cells (`w:docGrid` of the
//! type `snapToChars`): each line is cut into cells of one width, and each full-width character
//! of a run that snaps to the grid, and each stretch of the other glyphs between them, takes
//! the fewest whole cells that hold it and stands in their middle.

use f_office_units::Length;

use crate::lines::Piece;
use crate::text::Glyph;

/// A part of a paragraph's pieces that takes whole cells: the indices of its first and last
/// glyph, its width, and whether it is one full-width character of a run that snaps to the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stretch {
    /// The index of its first glyph among the pieces.
    pub(super) first: usize,
    /// The index of its last glyph among the pieces.
    pub(super) last: usize,
    /// The sum of its glyphs' advances.
    pub(super) width: Length,
    /// Whether it is one full-width character of a run that snaps to the grid.
    pub(super) full_width: bool,
}

/// The width of one cell of a line `width` wide: `width` divided by the whole number of cells
/// `cell` wide that fit in it, toward zero, so that the cells fill no more than the line, where
/// `cell` is the `Normal` size plus the grid's character space. `None` when not one such cell
/// fits.
pub(super) fn cell_width(width: Length, cell: Length) -> Option<Length> {
    if cell <= Length::ZERO {
        return None;
    }
    let count = width.units() / cell.units();
    (count > 0).then(|| width.div_toward_zero(count))
}

/// The room that a stretch `width` wide leaves in the fewest whole cells `cell` wide that hold
/// it, split into the part before it and the part after it: half of the room before, toward
/// zero, and the rest after. A stretch of no width takes no cell.
pub(super) fn sides(width: Length, cell: Length) -> (Length, Length) {
    if width <= Length::ZERO || cell <= Length::ZERO {
        return (Length::ZERO, Length::ZERO);
    }
    let cells = (width.units() + cell.units() - 1) / cell.units();
    let room = cell * cells - width;
    let before = room.div_toward_zero(2);
    (before, room - before)
}

/// The stretches of `pieces` that take whole cells, in order. A glyph for which `full_width`
/// holds is a stretch of its own; the other glyphs between two such glyphs, or between one and
/// a piece that is no glyph, form one stretch. A later part of a ligature adds its width to the
/// stretch of the glyph before it and stays out of its ends, and a glyph of a list label, like
/// a piece that is no glyph, takes no cell and ends the stretch before it.
pub(super) fn stretches(
    pieces: &[Piece],
    skip: &[(usize, usize)],
    full_width: impl Fn(&Glyph) -> bool,
) -> Vec<Stretch> {
    let mut cut = Cut::default();
    for (index, piece) in pieces.iter().enumerate() {
        if skip.iter().any(|&(s, e)| index >= s && index < e) {
            cut.close();
            continue;
        }
        match piece {
            Piece::Glyph(glyph) if !glyph.label => cut.glyph(index, glyph, full_width(glyph)),
            _ => cut.close(),
        }
    }
    cut.close();
    cut.out
}

impl Stretch {
    /// A stretch of the one glyph at `index`, `width` wide.
    const fn new(index: usize, width: Length, full_width: bool) -> Self {
        Self {
            first: index,
            last: index,
            width,
            full_width,
        }
    }

    /// Takes the glyph at `index`, `width` wide, as its last.
    fn grow(&mut self, index: usize, width: Length) {
        self.last = index;
        self.width += width;
    }
}

/// The stretches found so far, and the stretch of other glyphs that is still open.
#[derive(Default)]
struct Cut {
    /// The closed stretches, in order.
    out: Vec<Stretch>,
    /// The stretch of glyphs that are not full-width cells that the next such glyph joins.
    open: Option<Stretch>,
}

impl Cut {
    /// Closes the open stretch.
    fn close(&mut self) {
        self.out.extend(self.open.take());
    }

    /// Takes the glyph `glyph` at `index`, a full-width cell or not.
    fn glyph(&mut self, index: usize, glyph: &Glyph, full_width: bool) {
        if glyph.part {
            if let Some(stretch) = self.open.as_mut().or(self.out.last_mut()) {
                stretch.width += glyph.advance;
            }
        } else if full_width {
            self.close();
            self.out.push(Stretch::new(index, glyph.advance, true));
        } else if let Some(stretch) = self.open.as_mut() {
            stretch.grow(index, glyph.advance);
        } else {
            self.open = Some(Stretch::new(index, glyph.advance, false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(points: i64) -> Length {
        Length::from_points(points).unwrap_or_default()
    }

    #[test]
    fn a_cell_is_the_width_over_the_whole_cells_that_fit() {
        // 468 pt holds 39 cells of 12 pt, 42 of 11 pt and 33 of 14 pt.
        assert_eq!(cell_width(pt(468), pt(12)), Some(pt(12)));
        assert_eq!(
            cell_width(pt(468), pt(11)),
            Some(pt(468).div_toward_zero(42))
        );
        assert_eq!(
            cell_width(pt(468), pt(14)),
            Some(pt(468).div_toward_zero(33))
        );
        assert_eq!(cell_width(pt(10), pt(12)), None);
        assert_eq!(cell_width(pt(10), Length::ZERO), None);
    }

    #[test]
    fn each_full_width_glyph_stands_alone_and_the_glyphs_between_form_one_stretch() {
        // A label glyph, an ideograph, `Wo` with a later part of a ligature, an ideograph, `d`,
        // a tab and `e`: the label takes no cell, the part adds its width to the stretch before
        // it, and the tab ends the stretch of `d`.
        let glyph = |ch: char, points: i64| {
            Piece::Glyph(Glyph {
                advance: pt(points),
                ..Glyph::plain(crate::text::FaceIndex::nth(0), ch)
            })
        };
        let mut label = Glyph::plain(crate::text::FaceIndex::nth(0), '1');
        label.label = true;
        let mut part = Glyph::plain(crate::text::FaceIndex::nth(0), 'o');
        part.part = true;
        part.advance = pt(2);
        let pieces = [
            Piece::Glyph(label),
            glyph('甲', 11),
            glyph('W', 10),
            glyph('o', 5),
            Piece::Glyph(part),
            glyph('乙', 11),
            glyph('d', 6),
            Piece::Tab(None),
            glyph('e', 5),
        ];
        let full_width = |glyph: &Glyph| glyph.ch == '甲' || glyph.ch == '乙';
        let found = stretches(&pieces, &[], full_width);
        let expected = [
            Stretch::new(1, pt(11), true),
            Stretch {
                first: 2,
                last: 3,
                width: pt(17),
                full_width: false,
            },
            Stretch::new(5, pt(11), true),
            Stretch::new(6, pt(6), false),
            Stretch::new(8, pt(5), false),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn a_stretch_stands_in_the_middle_of_its_fewest_whole_cells() {
        // 11 pt in a cell of 12 pt: half a point on each side; 25 pt in three cells of 12 pt:
        // 5.5 pt on each side; a stretch of no width takes no cell.
        let half = pt(1).div_toward_zero(2);
        assert_eq!(sides(pt(11), pt(12)), (half, half));
        assert_eq!(
            sides(pt(25), pt(12)),
            (
                pt(11).div_toward_zero(2),
                pt(11) - pt(11).div_toward_zero(2)
            )
        );
        assert_eq!(sides(pt(12), pt(12)), (Length::ZERO, Length::ZERO));
        assert_eq!(sides(Length::ZERO, pt(12)), (Length::ZERO, Length::ZERO));
    }
}
