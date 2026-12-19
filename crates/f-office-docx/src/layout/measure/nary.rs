//! Growing n-ary operators (`m:nary` with `m:grow` on): once the operator's element (`m:e`) is
//! measured, the layout selects the vertical variant of the operator's glyph that covers the
//! element's ink and repositions its limits around the grown variant.

use std::ops::Range;

use f_office_units::Length;

use super::gap_minimums;
use crate::body::NaryMark;
use crate::grid::Device;
use crate::lines::{Piece, advance};
use crate::props::RunProps;
use crate::text::{GrownNary, Shaper};

/// A growing n-ary operator whose element's end is still to come.
pub(in crate::layout) struct OpenNary {
    start: usize,
    display: bool,
    over_and_under: bool,
    operator: Option<usize>,
    sub: Option<Range<usize>>,
    sup: Option<Range<usize>>,
    limit: Option<(bool, usize)>,
    element: Option<usize>,
}

/// Places a mark of a growing n-ary operator in `pieces`. At `NaryMark::End`, selects the
/// operator's vertical variant for the element's ink and shifts any limits accordingly.
pub(in crate::layout) fn mark(
    (shaper, device): (&mut Shaper, Device),
    (open, pieces): (&mut Vec<OpenNary>, &mut [Piece]),
    mark: NaryMark,
    props: &RunProps,
) {
    match mark {
        NaryMark::Start {
            display,
            over_and_under,
        } => open.push(OpenNary {
            start: pieces.len(),
            display,
            over_and_under,
            operator: None,
            sub: None,
            sup: None,
            limit: None,
            element: None,
        }),
        NaryMark::Operator => {
            if let Some(nary) = open.last_mut() {
                nary.operator = Some(pieces.len());
            }
        }
        NaryMark::LimitStart { upper } => {
            if let Some(nary) = open.last_mut() {
                nary.limit = Some((upper, pieces.len()));
            }
        }
        NaryMark::LimitEnd => {
            if let Some(nary) = open.last_mut()
                && let Some((upper, start)) = nary.limit.take()
            {
                let range = start..pieces.len();
                if upper {
                    nary.sup = Some(range);
                } else {
                    nary.sub = Some(range);
                }
            }
        }
        NaryMark::Element => {
            if let Some(nary) = open.last_mut() {
                nary.element = Some(pieces.len());
            }
        }
        NaryMark::End => {
            if let Some(nary) = open.pop() {
                end((shaper, device), pieces, &nary, props);
            }
        }
    }
}

/// Grows the operator glyph and shifts its limits at `NaryMark::End`.
fn end(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    nary: &OpenNary,
    props: &RunProps,
) {
    let (Some(op_at), Some(elem_start)) = (nary.operator, nary.element) else {
        return;
    };
    let Some(ink) = gap_minimums::ink(shaper, &device, pieces.get(elem_start..).unwrap_or(&[]))
    else {
        return;
    };
    let Some(Piece::Glyph(glyph)) = pieces.get_mut(op_at) else {
        return;
    };
    let Some(grown) = shaper.grow_nary_operator(glyph, props, ink, nary.display) else {
        return;
    };
    let (sup_target, sub_target) = if nary.over_and_under {
        (grown.high + grown.upper_rise, grown.low - grown.lower_drop)
    } else {
        (grown.high - grown.sup_drop, grown.low - grown.sub_drop)
    };
    if let Some(sup) = nary.sup.clone() {
        move_limit((shaper, device), pieces, sup, sup_target);
    }
    if let Some(sub) = nary.sub.clone() {
        move_limit((shaper, device), pieces, sub, sub_target);
    }
    if nary.over_and_under {
        recenter_over_and_under(pieces, nary, op_at);
    } else {
        reshift_beside(pieces, nary, &grown);
    }
}

/// Moves the pieces in `range` vertically so their first glyph's baseline stands at `target`,
/// with the shift rest that the device gives a moved limit ([`Device::grown_limit_rest`]).
fn move_limit(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    range: Range<usize>,
    target: Length,
) {
    let Some(part) = pieces.get_mut(range) else {
        return;
    };
    let Some((current, rest)) = part.iter().find_map(|piece| match piece {
        Piece::Glyph(glyph) if !glyph.part => shaper
            .faces()
            .get(glyph.face)
            .map(|face| (device.shift_dots(face.rise), face.math.shift_rest)),
        _ => None,
    }) else {
        return;
    };
    // The glyphs move by whole dots; the limit's exact place goes to the target or keeps its
    // rest as the device says.
    let by = device.shift_dots(target) - current;
    let exact = target - (current + rest);
    let kept = device.grown_limit_rest(rest, (by, exact));
    gap_minimums::move_part_exactly(shaper, part, (by, by + kept - rest, Length::ZERO));
}

/// Recomputes the horizontal shifts of stacked limits beside a grown operator using its italic
/// correction.
fn reshift_beside(pieces: &mut [Piece], nary: &OpenNary, grown: &GrownNary) {
    let (Some(sub), Some(sup)) = (nary.sub.clone(), nary.sup.clone()) else {
        return;
    };
    let (Some(first), Some(mid)) = (sub.start.checked_sub(1), sup.start.checked_sub(1)) else {
        return;
    };
    let end = sup.end;
    if !matches!(
        (pieces.get(first), pieces.get(mid), pieces.get(end)),
        (
            Some(Piece::Shift(_)),
            Some(Piece::Shift(_)),
            Some(Piece::Shift(_))
        )
    ) {
        return;
    }
    let lower_w = span_advance(pieces, sub);
    let upper_w = span_advance(pieces, sup);
    let lead = grown.italic_correction;
    let wide = (lower_w - lead).max(upper_w);
    set_shift(pieces, first, -lead);
    set_shift(pieces, mid, lead - lower_w);
    set_shift(pieces, end, wide - upper_w);
}

/// Re-centers the two nested stacks of a display `undOvr` n-ary operator after its glyph grows.
fn recenter_over_and_under(pieces: &mut [Piece], nary: &OpenNary, op_at: usize) {
    let Some(inner_mid) = op_at.checked_sub(1) else {
        return;
    };
    let outer_first = nary.start;
    let inner_first = nary.start + 1;
    let inner_end = op_at + 1;
    let outer_mid = op_at + 2;
    let outer_end = nary.sub.as_ref().map_or(outer_mid + 1, |r| r.end);
    let upper_w = nary
        .sup
        .clone()
        .map_or(Length::ZERO, |r| span_advance(pieces, r));
    let op_w = pieces.get(op_at).map_or(Length::ZERO, advance);
    let lower_w = nary
        .sub
        .clone()
        .map_or(Length::ZERO, |r| span_advance(pieces, r));
    let in_wide = upper_w.max(op_w);
    let bf1 = (in_wide - upper_w).div_toward_zero(2);
    let bf2 = (in_wide - op_w).div_toward_zero(2);
    set_shift(pieces, inner_first, bf1);
    set_shift(pieces, inner_mid, bf2 - bf1 - upper_w);
    set_shift(pieces, inner_end, in_wide - bf2 - op_w);
    let out_wide = in_wide.max(lower_w);
    let ob1 = (out_wide - in_wide).div_toward_zero(2);
    let ob2 = (out_wide - lower_w).div_toward_zero(2);
    set_shift(pieces, outer_first, ob1);
    set_shift(pieces, outer_mid, ob2 - ob1 - in_wide);
    set_shift(pieces, outer_end, out_wide - ob2 - lower_w);
}

fn span_advance(pieces: &[Piece], range: Range<usize>) -> Length {
    pieces.get(range).unwrap_or(&[]).iter().map(advance).sum()
}

fn set_shift(pieces: &mut [Piece], at: usize, by: Length) {
    if let Some(piece @ Piece::Shift(_)) = pieces.get_mut(at) {
        *piece = Piece::Shift(by);
    }
}
