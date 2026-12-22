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
    start: usize,
    end: usize,
    /// Piece ranges `(start, end)` of each item inside `pieces`.
    items: Vec<(usize, usize)>,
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
/// `offset` in `pieces`), last first so earlier indices remain valid.
pub(in crate::layout) fn place_all(
    pieces: &mut Vec<Piece>,
    offset: usize,
    overstrikes: &[Overstrike],
) {
    for overstrike in overstrikes.iter().rev() {
        place(pieces, offset, overstrike);
    }
}

fn place(pieces: &mut Vec<Piece>, offset: usize, overstrike: &Overstrike) {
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
    let widths: Vec<Length> = slices
        .iter()
        .map(|slice| slice.iter().map(advance).sum::<Length>())
        .collect();
    let total_width = widths.iter().copied().max().unwrap_or(Length::ZERO);
    let mut placed =
        Vec::with_capacity(slices.iter().map(|s| s.len() * 2).sum::<usize>() + slices.len() + 2);
    let mut pen = Length::ZERO;
    let mut any_placed = false;
    for (slice, &item_width) in slices.iter().zip(&widths) {
        if slice.is_empty() {
            continue;
        }
        let room = total_width - item_width;
        let (lead, gap) = spread(room, rubies::letters(slice), overstrike.align);
        if any_placed {
            placed.push(Piece::Shift(lead - pen));
            pen = lead;
            rubies::lay(slice, (Length::ZERO, gap), (&mut placed, &mut pen));
        } else {
            rubies::lay(slice, (lead, gap), (&mut placed, &mut pen));
            any_placed = true;
        }
    }
    if any_placed && total_width != pen {
        match placed.last_mut() {
            Some(Piece::Glyph(last)) => last.advance += total_width - pen,
            _ => placed.push(Piece::Shift(total_width - pen)),
        }
    }
    for piece in &mut placed {
        if let Piece::Glyph(glyph) = piece {
            glyph.phonetic_guide = crate::text::PhoneticGuide::Inside;
            if is_trailing_space_char(glyph.ch) {
                glyph.space = SpaceKind::Fixed;
            }
        }
    }
    let full_start = offset + overstrike.start;
    let full_end = offset + overstrike.end;
    if full_end <= pieces.len() {
        pieces.splice(full_start..full_end, placed);
    }
}

/// Horizontal lead before the first letter and gap between consecutive letters when spreading
/// an overstrike item over `room` extra width. Unlike `w:ruby` `distributeLetter`, a single
/// character under `\o\ad` stays left-aligned rather than centered.
fn spread(room: Length, letters: i64, align: OverstrikeAlign) -> (Length, Length) {
    match align {
        OverstrikeAlign::Center => (room.div_toward_zero(2), Length::ZERO),
        OverstrikeAlign::Left => (Length::ZERO, Length::ZERO),
        OverstrikeAlign::Right => (room, Length::ZERO),
        OverstrikeAlign::Distribute if letters > 1 => {
            (Length::ZERO, room.div_toward_zero(letters - 1))
        }
        OverstrikeAlign::Distribute => (Length::ZERO, Length::ZERO),
    }
}
