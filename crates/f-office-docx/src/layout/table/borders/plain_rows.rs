//! Plain last rows: a table's last row on its page whose cells draw a single solid line of the
//! color `auto` on each of their sides, name no diagonal line and have no top or bottom margin,
//! whose lines between its cells have one width and the pieces of whose top line have one width,
//! below a row of the same cell edges and vertical lines or below none on its page. On a target
//! that rounds their width to the nearest dot (`PlainRowClosing::NearestWidth`), the line that
//! closes the table below such a row starts that rounded width above its end, which for a width
//! half a dot or more past its whole dots is one dot above the line's place below every other
//! row.

use super::super::{MergeAbove, Slot};
use super::has_shadow_or_space;
use crate::layout::{Layout, decisions};
use crate::props::{Border, BorderStyle, Color, LineStyle};
use f_office_units::Length;

impl Layout<'_> {
    /// Whether the table's last row of `slots` is a plain last row, below the row `above` that
    /// meets it on its page, or below none there, on a target that places the line that closes
    /// the table below such a row by its width rounded to the nearest dot.
    pub(in crate::layout::table) fn plain_last_row(
        &self,
        slots: &[Slot],
        above: Option<&[Slot]>,
    ) -> bool {
        decisions::plain_row_closing_rounds(&self.context.quirks)
            && !slots.is_empty()
            && slots.iter().all(plain_cell)
            && one_width_inside(slots)
            && above.is_none_or(|above| repeats(above, slots))
    }
}

/// Whether the lines that the row of `slots` draws between its cells have one width, and the
/// pieces of its top line, the tops of cells that continue a merged region aside, have one width
/// too.
fn one_width_inside(slots: &[Slot]) -> bool {
    let between = slots.iter().rev().skip(1).map(|slot| slot.borders.right);
    let tops = slots
        .iter()
        .filter(|slot| slot.merge_above != MergeAbove::Joined)
        .map(|slot| slot.borders.top);
    one_width(between) && one_width(tops)
}

/// Whether every line of `lines` has the width of the first, and none is missing where the
/// first is there or there where the first is missing.
fn one_width(mut lines: impl Iterator<Item = Option<Border>>) -> bool {
    let first = lines.next().map(|line| line.map(|line| line.width));
    lines.all(|line| Some(line.map(|line| line.width)) == first)
}

/// Whether the cell of `slot` draws a single solid line of the color `auto` on each of its
/// sides, the top of a cell that continues a merged region from the row above on its page
/// aside, names no diagonal line, not even one that draws none, and keeps no room above or
/// below its text for a top or bottom margin.
fn plain_cell(slot: &Slot) -> bool {
    let sides = &slot.borders;
    let top = slot.merge_above == MergeAbove::Joined || sides.top.is_some_and(plain_line);
    slot.gaps.is_none()
        && !slot.diagonals.named
        && slot.margins.top == Length::ZERO
        && slot.margins.bottom == Length::ZERO
        && top
        && [sides.left, sides.bottom, sides.right]
            .into_iter()
            .all(|side| side.is_some_and(plain_line))
}

/// Whether `border` is one solid line of the color `auto`, without shadow or space.
fn plain_line(border: Border) -> bool {
    border.color == Color::Auto
        && border.style() == BorderStyle::Lines(LineStyle::Single)
        && border.piece.is_none()
        && !has_shadow_or_space(border)
}

/// Whether the row of `below` repeats the row of `above`: its cells have the same edges across,
/// and the same lines on their left and right sides.
fn repeats(above: &[Slot], below: &[Slot]) -> bool {
    above.len() == below.len()
        && above.iter().zip(below).all(|(upper, lower)| {
            (upper.left, upper.right) == (lower.left, lower.right)
                && upper.borders.left == lower.borders.left
                && upper.borders.right == lower.borders.right
        })
}
