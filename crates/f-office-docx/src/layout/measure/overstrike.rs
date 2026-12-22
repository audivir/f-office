//! Legacy `EQ \o` overstrike fields: once each overstruck item is measured, all items are
//! superimposed over the widest item's width (centered, left, right, or distributed), and the
//! line breaks before or after the overstrike box but never inside it.

use f_office_units::Length;

use super::rubies;
use crate::body::{OverstrikeAlign, OverstrikeMark};
use crate::lines::{Piece, advance, is_trailing_space_char};
use crate::text::SpaceKind;

/// An overstrike box whose end is still to come: its alignment and the piece-index start of
/// each item recorded so far.
pub(in crate::layout) struct OpenOverstrike {
    align: OverstrikeAlign,
    /// Piece index of the leading zero-shift boundary before the first item.
    start: usize,
    /// `(item_start, item_end)` piece ranges for completed items, plus the current item's start.
    items: Vec<(usize, usize)>,
    current: usize,
}

/// A measured overstrike box whose items still stand one after the other in `pieces`.
pub(in crate::layout) struct Overstrike {
    align: OverstrikeAlign,
    /// Range in `pieces` from the leading separator through the trailing separator.
    pub(super) start: usize,
    pub(super) end: usize,
    /// Piece ranges `(start, end)` of each item inside `pieces`.
    items: Vec<(usize, usize)>,
}

impl Overstrike {
    /// Piece-index range `(start, end)` of this overstrike box before placement.
    pub(super) const fn range(&self) -> (usize, usize) {
        (self.start, self.end)
    }
}

/// Records a mark of an overstrike box in `pieces`. Zero-width shifts isolate the box from
/// surrounding text (blocking East Asian automatic spacing across the boundary) and separate
/// consecutive items.
pub(in crate::layout) fn mark(
    open: &mut Option<OpenOverstrike>,
    (pieces, done): (&mut Vec<Piece>, &mut Vec<Overstrike>),
    mark: OverstrikeMark,
) {
    match mark {
        OverstrikeMark::Start(align) => {
            let start = pieces.len();
            pieces.push(Piece::Shift(Length::ZERO));
            let current = pieces.len();
            *open = Some(OpenOverstrike {
                align,
                start,
                items: Vec::new(),
                current,
            });
        }
        OverstrikeMark::Item => {
            if let Some(ov) = open {
                ov.items.push((ov.current, pieces.len()));
                pieces.push(Piece::Shift(Length::ZERO));
                ov.current = pieces.len();
            }
        }
        OverstrikeMark::End => {
            if let Some(mut ov) = open.take() {
                ov.items.push((ov.current, pieces.len()));
                for piece in pieces.get_mut(ov.start..).unwrap_or_default() {
                    if let Piece::Glyph(glyph) = piece
                        && is_trailing_space_char(glyph.ch)
                    {
                        glyph.space = SpaceKind::Fixed;
                    }
                }
                pieces.push(Piece::Shift(Length::ZERO));
                done.push(Overstrike {
                    align: ov.align,
                    start: ov.start,
                    end: pieces.len(),
                    items: ov.items,
                });
            }
        }
    }
}

/// Superimposes each measured overstrike box in `overstrikes` (whose indices count from
/// `offset` in `pieces`), last first so earlier indices remain valid. When `snap_cell` is set
/// (`w:docGrid w:type="snapToChars"`), each box that snaps to the grid keeps its inner items
/// flush-left and expands its trailing advance to whole grid cells.
pub(in crate::layout) fn place_all(
    pieces: &mut Vec<Piece>,
    offset: usize,
    overstrikes: &[Overstrike],
    snap_cell: Option<Length>,
    off_grid: &[u32],
) {
    for overstrike in overstrikes.iter().rev() {
        place(pieces, offset, overstrike, snap_cell, off_grid);
    }
}

fn place(
    pieces: &mut Vec<Piece>,
    offset: usize,
    overstrike: &Overstrike,
    snap_cell: Option<Length>,
    off_grid: &[u32],
) {
    let ranges: Vec<(usize, usize)> = overstrike
        .items
        .iter()
        .map(|&(s, e)| (offset + s, offset + e))
        .collect();
    let Some(slices) = ranges
        .iter()
        .map(|&(s, e)| pieces.get(s..e))
        .collect::<Option<Vec<&[Piece]>>>()
    else {
        return;
    };
    let placed = build_placed(&slices, overstrike.align, snap_cell, off_grid);
    let full_start = offset + overstrike.start;
    let full_end = offset + overstrike.end;
    if full_end <= pieces.len() {
        pieces.splice(full_start..full_end, placed);
    }
}

fn build_placed(
    slices: &[&[Piece]],
    align: OverstrikeAlign,
    snap_cell: Option<Length>,
    off_grid: &[u32],
) -> Vec<Piece> {
    let widths: Vec<Length> = slices
        .iter()
        .map(|slice| slice.iter().map(advance).sum::<Length>())
        .collect();
    let total_width = widths.iter().copied().max().unwrap_or(Length::ZERO);
    let mut placed =
        Vec::with_capacity(slices.iter().map(|s| s.len() * 2).sum::<usize>() + slices.len() + 2);
    let mut pen = Length::ZERO;
    for (slice, &item_width) in slices.iter().zip(&widths) {
        if slice.is_empty() {
            continue;
        }
        let (lead, gap) = spread(total_width - item_width, rubies::letters(slice), align);
        if placed.is_empty() {
            rubies::lay(slice, (lead, gap), (&mut placed, &mut pen));
        } else {
            placed.push(Piece::Shift(lead - pen));
            pen = lead;
            rubies::lay(slice, (Length::ZERO, gap), (&mut placed, &mut pen));
        }
    }
    let snapped_width = snap_box_width(total_width, &placed, snap_cell, off_grid);
    if !placed.is_empty() && snapped_width != pen {
        match placed.last_mut() {
            Some(Piece::Glyph(last)) => last.advance += snapped_width - pen,
            _ => placed.push(Piece::Shift(snapped_width - pen)),
        }
    }
    for piece in &mut placed {
        if let Piece::Glyph(glyph) = piece {
            glyph.phonetic_guide = crate::text::PhoneticGuide::Inside;
        }
    }
    placed
}

/// Under `snapToChars`, an overstrike box occupies the fewest whole cells holding `width`,
/// flush-left with trailing cell room after its items.
fn snap_box_width(
    width: Length,
    placed: &[Piece],
    snap_cell: Option<Length>,
    off_grid: &[u32],
) -> Length {
    let Some(cell) = snap_cell else {
        return width;
    };
    if width <= Length::ZERO || cell <= Length::ZERO {
        return width;
    }
    let snaps = placed.iter().any(|piece| {
        matches!(
            piece,
            Piece::Glyph(g) if g.place.run.is_none_or(|run| off_grid.binary_search(&run).is_err())
        )
    });
    if !snaps {
        return width;
    }
    let cells = (width.units() + cell.units() - 1) / cell.units();
    cell * cells
}

/// Horizontal lead before the first letter and gap between consecutive letters when spreading
/// an overstrike item over `room` extra width. Unlike `w:ruby` `distributeLetter`, a single
/// character under `\o\ad` stays left-aligned rather than centered.
fn spread(room: Length, letters: i64, align: OverstrikeAlign) -> (Length, Length) {
    match align {
        OverstrikeAlign::Center => (room.div_toward_zero(2), Length::ZERO),
        OverstrikeAlign::Right => (room, Length::ZERO),
        OverstrikeAlign::Distribute if letters > 1 => {
            (Length::ZERO, room.div_toward_zero(letters - 1))
        }
        OverstrikeAlign::Left | OverstrikeAlign::Distribute => (Length::ZERO, Length::ZERO),
    }
}
