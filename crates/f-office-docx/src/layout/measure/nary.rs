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

/// A tracked n-ary operator whose element's end is still to come.
pub(in crate::layout) struct OpenNary {
    start: usize,
    display: bool,
    over_and_under: bool,
    grows: bool,
    operator: Option<usize>,
    sub: Option<Range<usize>>,
    sup: Option<Range<usize>>,
    limit: Option<(bool, usize)>,
    element: Option<usize>,
}

/// Places a mark of a tracked n-ary operator in `pieces`. At `NaryMark::End`, grows the
/// operator when `m:grow` is on and centers `undOvr` limits using the operator's italic
/// correction (`±ic/2`).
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
            grows,
        } => open.push(OpenNary {
            start: pieces.len(),
            display,
            over_and_under,
            grows,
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

/// Grows the operator glyph (when `m:grow` is on) and repositions its limits at `NaryMark::End`.
fn end(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    nary: &OpenNary,
    props: &RunProps,
) {
    let Some(op_at) = nary.operator else {
        return;
    };
    let grown_sup = grow_operator((shaper, device), pieces, nary, op_at, props);
    if nary.over_and_under {
        if let Some(sup) = nary.sup.clone() {
            let exact_baseline = grown_sup.or_else(|| {
                let Piece::Glyph(op_glyph) = pieces.get(op_at).copied()? else {
                    return None;
                };
                shaper.display_upper_limit_baseline(&op_glyph, props)
            });
            if let Some(exact_baseline) = exact_baseline {
                clear_upper_limit_descender((shaper, device), pieces, sup, exact_baseline);
            }
        }
        let ic = match pieces.get(op_at) {
            Some(Piece::Glyph(glyph)) => shaper
                .glyph_italic_correction(glyph)
                .unwrap_or(Length::ZERO),
            _ => Length::ZERO,
        };
        if grown_sup.is_some() || ic != Length::ZERO {
            recenter_over_and_under(pieces, nary, op_at, ic);
        }
    }
}

/// Raises an `undOvr` upper limit whose ink hangs below its own baseline target `exact_baseline`
/// so that its lowest ink stands at least at `exact_baseline` (matching `m:limUpp`).
fn clear_upper_limit_descender(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    range: Range<usize>,
    exact_baseline: Length,
) {
    let Some(part) = pieces.get_mut(range) else {
        return;
    };
    let Some((exact_low, _)) = gap_minimums::exact_ink(shaper, part) else {
        return;
    };
    if exact_low >= exact_baseline {
        return;
    }
    let exact_lift = exact_baseline - exact_low;
    let drawn_lift = shaper.settings().math_drawn_step(exact_lift);
    let by = device.snap(drawn_lift);
    gap_minimums::move_part_exactly(shaper, part, (by, exact_lift, drawn_lift - by));
}

/// Grows the n-ary operator at `op_at` when `m:grow` is on and shifts its limits to match.
/// Returns the grown `undOvr` upper-limit baseline target when the operator grew.
fn grow_operator(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    nary: &OpenNary,
    op_at: usize,
    props: &RunProps,
) -> Option<Length> {
    let (true, Some(elem_start)) = (nary.grows, nary.element) else {
        return None;
    };
    let ink = gap_minimums::ink(shaper, &device, pieces.get(elem_start..).unwrap_or(&[]))?;
    let Piece::Glyph(glyph) = pieces.get_mut(op_at)? else {
        return None;
    };
    let grown = shaper.grow_nary_operator(glyph, props, ink, nary.display)?;
    let (sup_target, sub_target) = if nary.over_and_under {
        (grown.high + grown.upper_rise, grown.low - grown.lower_drop)
    } else {
        (grown.high - grown.sup_drop, grown.low - grown.sub_drop)
    };
    if let Some(sup) = nary.sup.clone() {
        move_limit(
            (shaper, device),
            pieces,
            sup,
            (sup_target, grown.exact_axis),
        );
    }
    if let Some(sub) = nary.sub.clone() {
        move_limit(
            (shaper, device),
            pieces,
            sub,
            (sub_target, grown.exact_axis),
        );
    }
    if !nary.over_and_under {
        reshift_beside(pieces, nary, &grown);
    }
    nary.over_and_under.then_some(sup_target + grown.exact_axis)
}

/// Moves the pieces in `range` vertically so their first glyph's baseline stands at `target`,
/// with the shift rest that the device gives a moved limit ([`Device::grown_limit_rest`]).
fn move_limit(
    (shaper, device): (&mut Shaper, Device),
    pieces: &mut [Piece],
    range: Range<usize>,
    (target, exact_axis): (Length, Length),
) {
    let Some(part) = pieces.get_mut(range) else {
        return;
    };
    let Some((current, rest, lift)) = part.iter().find_map(|piece| match piece {
        Piece::Glyph(glyph) if !glyph.part => shaper.faces().get(glyph.face).map(|face| {
            (
                device.shift_dots(face.rise),
                face.math.shift_rest,
                face.math.drawn_lift,
            )
        }),
        _ => None,
    }) else {
        return;
    };
    // The glyphs move by whole dots; the limit's exact place goes to the target or keeps its
    // rest as the device says. Reset any ungrown drawn_lift computed before the operator grew.
    let by = device.shift_dots(target) - current;
    let exact = target + exact_axis - (current + rest);
    let kept = device.grown_limit_rest(rest, (by, exact));
    gap_minimums::move_part_exactly(shaper, part, (by, by + kept - rest, -lift));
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

/// Re-centers the two nested stacks of a display `undOvr` n-ary operator, shifting the upper
/// limit right by `+ic / 2` and the lower limit left by `-ic / 2` relative to the operator's
/// horizontal center per the OpenType `MATH` Limits rule.
fn recenter_over_and_under(pieces: &mut [Piece], nary: &OpenNary, op_at: usize, ic: Length) {
    let Some(inner_mid) = op_at.checked_sub(1) else {
        return;
    };
    let outer_first = nary.start;
    let inner_first = nary.start + 1;
    let inner_end = op_at + 1;
    let outer_mid = op_at + 2;
    let outer_end = nary.sub.as_ref().map_or(outer_mid + 1, |r| r.end);
    if ![
        outer_first,
        inner_first,
        inner_mid,
        inner_end,
        outer_mid,
        outer_end,
    ]
    .into_iter()
    .all(|idx| matches!(pieces.get(idx), Some(Piece::Shift(_))))
    {
        return;
    }
    let op_w = pieces.get(op_at).map_or(Length::ZERO, advance);
    let upper_opt = nary
        .sup
        .as_ref()
        .filter(|r| !r.is_empty())
        .map(|r| span_advance(pieces, r.clone()));
    let lower_opt = nary
        .sub
        .as_ref()
        .filter(|r| !r.is_empty())
        .map(|r| span_advance(pieces, r.clone()));
    let half_ic = ic.div_toward_zero(2);
    let upper_w = upper_opt.unwrap_or(Length::ZERO);
    let lower_w = lower_opt.unwrap_or(Length::ZERO);
    if half_ic == Length::ZERO {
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
        return;
    }
    let op_l = -op_w.div_toward_zero(2);
    let op_r = op_l + op_w;
    let upper_span = upper_opt.map(|w| {
        let l = half_ic - w.div_toward_zero(2);
        (l, l + w)
    });
    let lower_span = lower_opt.map(|w| {
        let l = -half_ic - w.div_toward_zero(2);
        (l, l + w)
    });
    let mut left = op_l;
    let mut right = op_r;
    if let Some((l, r)) = upper_span {
        left = left.min(l);
        right = right.max(r);
    }
    if let Some((l, r)) = lower_span {
        left = left.min(l);
        right = right.max(r);
    }
    let total = right - left;
    let upper_x = upper_span.map_or(Length::ZERO, |(l, _)| l - left);
    let op_x = op_l - left;
    let lower_x = lower_span.map_or(Length::ZERO, |(l, _)| l - left);
    set_shift(pieces, outer_first, Length::ZERO);
    set_shift(pieces, inner_first, upper_x);
    set_shift(pieces, inner_mid, op_x - upper_x - upper_w);
    set_shift(pieces, inner_end, Length::ZERO);
    set_shift(pieces, outer_mid, lower_x - op_x - op_w);
    set_shift(pieces, outer_end, total - lower_x - lower_w);
}

fn span_advance(pieces: &[Piece], range: Range<usize>) -> Length {
    pieces.get(range).unwrap_or(&[]).iter().map(advance).sum()
}

fn set_shift(pieces: &mut [Piece], at: usize, by: Length) {
    if let Some(piece @ Piece::Shift(_)) = pieces.get_mut(at) {
        *piece = Piece::Shift(by);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{FaceIndex, Glyph};

    fn pt(points: i64) -> Length {
        Length::from_points(points).unwrap()
    }

    fn glyph(width_pt: i64) -> Piece {
        let mut g = Glyph::plain(FaceIndex::nth(0), 'x');
        g.advance = pt(width_pt);
        Piece::Glyph(g)
    }

    fn run_positions(pieces: &[Piece]) -> Vec<(usize, Length)> {
        let mut x = Length::ZERO;
        let mut out = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            match p {
                Piece::Shift(dx) => x += *dx,
                Piece::Glyph(g) => {
                    out.push((i, x));
                    x += g.advance;
                }
                _ => {}
            }
        }
        out.push((pieces.len(), x));
        out
    }

    #[test]
    fn recenter_over_and_under_shifts_limits_by_half_italic_correction() {
        // op width = 10 pt, sup width = 6 pt, sub width = 4 pt, ic = 4 pt (half_ic = 2 pt).
        // Relative to op center 0: op=[-5,5], sup=[-1,5], sub=[-4,0] => left=-5, right=5, total=10.
        // Placed left edges: op=0, sup=4, sub=1.
        let mut pieces = vec![
            Piece::Shift(Length::ZERO), // 0: outer_first
            Piece::Shift(Length::ZERO), // 1: inner_first
            glyph(6),                   // 2: sup
            Piece::Shift(Length::ZERO), // 3: inner_mid
            glyph(10),                  // 4: op
            Piece::Shift(Length::ZERO), // 5: inner_end
            Piece::Shift(Length::ZERO), // 6: outer_mid
            glyph(4),                   // 7: sub
            Piece::Shift(Length::ZERO), // 8: outer_end
        ];
        let nary = OpenNary {
            start: 0,
            display: true,
            over_and_under: true,
            grows: false,
            operator: Some(4),
            sup: Some(2..3),
            sub: Some(7..8),
            limit: None,
            element: None,
        };
        recenter_over_and_under(&mut pieces, &nary, 4, pt(4));
        let pos = run_positions(&pieces);
        assert_eq!(pos[0], (2, pt(4))); // sup at 4
        assert_eq!(pos[1], (4, pt(0))); // op at 0
        assert_eq!(pos[2], (7, pt(1))); // sub at 1
        assert_eq!(pos[3], (9, pt(10))); // total width 10
    }

    #[test]
    fn recenter_over_and_under_expands_bounds_when_shifted_limit_overhangs() {
        // op width = 8 pt, sup width = 8 pt (no sub), ic = 4 pt (half_ic = 2 pt).
        // op=[-4,4], sup=[-2,6] => left=-4, right=6, total=10; op at 0, sup at 2.
        let mut pieces = vec![
            Piece::Shift(Length::ZERO), // 0: outer_first
            Piece::Shift(Length::ZERO), // 1: inner_first
            glyph(8),                   // 2: sup
            Piece::Shift(Length::ZERO), // 3: inner_mid
            glyph(8),                   // 4: op
            Piece::Shift(Length::ZERO), // 5: inner_end
            Piece::Shift(Length::ZERO), // 6: outer_mid
            Piece::Shift(Length::ZERO), // 7: outer_end
        ];
        let nary = OpenNary {
            start: 0,
            display: true,
            over_and_under: true,
            grows: false,
            operator: Some(4),
            sup: Some(2..3),
            sub: None,
            limit: None,
            element: None,
        };
        recenter_over_and_under(&mut pieces, &nary, 4, pt(4));
        let pos = run_positions(&pieces);
        assert_eq!(pos[0], (2, pt(2))); // sup at 2
        assert_eq!(pos[1], (4, pt(0))); // op at 0
        assert_eq!(pos[2], (8, pt(10))); // total width 10
    }

    #[test]
    fn clear_upper_limit_descender_lifts_limit_to_its_own_baseline_target() {
        use crate::layout::testing::FakeMath;
        use crate::ns::{M, W};

        // In FakeMath, a fraction numerator sits above the limit baseline while the denominator
        // drops below it. Anchoring descender clearing to the limit's own baseline lifts the
        // limit so the denominator's bottom clears the target, not the raised numerator's baseline.
        let xml_num = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMathPara><m:oMath><m:nary><m:naryPr><m:chr m:val="∑"/><m:limLoc m:val="undOvr"/><m:grow m:val="1"/><m:subHide m:val="1"/><m:supHide m:val="0"/></m:naryPr><m:sub/><m:sup><m:r><m:t>i</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary></m:oMath></m:oMathPara></w:p></w:hdr>"#
        );
        let xml_frac = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMathPara><m:oMath><m:nary><m:naryPr><m:chr m:val="∑"/><m:limLoc m:val="undOvr"/><m:grow m:val="1"/><m:subHide m:val="1"/><m:supHide m:val="0"/></m:naryPr><m:sub/><m:sup><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary></m:oMath></m:oMathPara></w:p></w:hdr>"#
        );
        let glyph_rise = |xml: &str, target: char| {
            super::super::tests::measured(xml, &FakeMath, Clone::clone, |layout, pieces| {
                pieces
                    .iter()
                    .find_map(|piece| match piece {
                        Piece::Glyph(g) if g.ch == target => {
                            let f = layout.shaper.faces().get(g.face)?;
                            Some(f.rise)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {target:?} in {pieces:?}"))
            })
        };
        let plain_sup = glyph_rise(&xml_num, '𝑖');
        let frac_den = glyph_rise(&xml_frac, '𝑏');
        let frac_num = glyph_rise(&xml_frac, '𝑎');
        assert_eq!(
            frac_den, plain_sup,
            "denominator bottom clears limit target"
        );
        assert!(frac_num > frac_den, "numerator remains above denominator");
    }
}
