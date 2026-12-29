//! Border boxes of equations (`m:borderBox`): once a border box's content (`m:e`) is measured,
//! draws its visible border sides and horizontal, vertical, or diagonal strikes around the
//! content's ink using the math font's bar gap and rule thickness (`OverbarVerticalGap`,
//! `OverbarRuleThickness`, `UnderbarVerticalGap`, `UnderbarRuleThickness`, and `MathLeading`).

use f_office_units::Length;

use super::gap_minimums;
use super::structures::{close_italic_box, last_italic_correction};
use crate::body::{BarSide, BorderBoxFlags, MathBoxMark};
use crate::grid::{Device, LineRounding};
use crate::layout::decisions::BarExtent;
use crate::lines::{Piece, VinculumOf, advance};
use crate::props::RunProps;
use crate::text::{BarLengths, FaceIndex, Shaper};

/// A border box whose end is still to come: its flags, control face, scaled top/bottom bar
/// lengths, leading, and the index of the left-padding shift before its content.
pub(in crate::layout) struct OpenBorderBox {
    flags: BorderBoxFlags,
    face: Option<FaceIndex>,
    top: Option<BarLengths>,
    bottom: Option<BarLengths>,
    leading: Length,
    before_base: usize,
}

/// Places a mark of a border box in a paragraph's `pieces`, with the properties `props` of its
/// run.
pub(in crate::layout) fn mark(
    (shaper, device): (&mut Shaper, Device),
    (open, pieces): (&mut Vec<OpenBorderBox>, &mut Vec<Piece>),
    mark: MathBoxMark,
    props: &RunProps,
) {
    match mark {
        MathBoxMark::BorderStart(flags) => {
            if props.hidden == Some(true) {
                return;
            }
            let face = shaper.face(props, true);
            let top = shaper.bar_lengths(props, BarSide::Top);
            let bottom = shaper.bar_lengths(props, BarSide::Bottom);
            let leading = shaper.equation_leading(props).unwrap_or(Length::ZERO);
            let before_base = pieces.len();
            pieces.push(Piece::Shift(Length::ZERO));
            open.push(OpenBorderBox {
                flags,
                face,
                top,
                bottom,
                leading,
                before_base,
            });
        }
        MathBoxMark::BorderEnd => {
            if props.hidden == Some(true) {
                return;
            }
            if let Some(box_open) = open.pop() {
                end((shaper, device), pieces, &box_open);
            }
        }
        MathBoxMark::OpEmuEnd => {}
        MathBoxMark::BoxEdge => {
            if props.hidden != Some(true) {
                close_italic_box(shaper, pieces);
            }
        }
        MathBoxMark::LineRoom => {
            if props.hidden != Some(true) {
                close_italic_box(shaper, pieces);
                pieces.extend(shaper.face(props, true).map(Piece::MathStrut));
            }
        }
    }
}

/// Draws the visible sides and strikes of `box_open` around its measured content and adds the
/// left and right border padding to the structure's advance.
fn end((shaper, device): (&Shaper, Device), pieces: &mut Vec<Piece>, box_open: &OpenBorderBox) {
    let (Some(face), Some(top_len), Some(bot_len)) = (box_open.face, box_open.top, box_open.bottom)
    else {
        return;
    };
    let base = pieces.get(box_open.before_base + 1..).unwrap_or(&[]);
    let base_adv: Length = base.iter().map(advance).sum();
    let base_ic = last_italic_correction(shaper, base);
    let base_w = base_adv + base_ic;
    let (low, high) = gap_minimums::with_radical_boxes(
        shaper,
        gap_minimums::Place::BarBase(&device),
        base,
        BarExtent::Box,
    )
    .unwrap_or_default();
    let (exact_low, exact_high) =
        gap_minimums::with_radical_boxes(shaper, gap_minimums::Place::Exact, base, BarExtent::Box)
            .unwrap_or((low, high));
    let (rise, exact_rise) = shaper
        .faces()
        .get(face)
        .map_or((Length::ZERO, Length::ZERO), |f| {
            (device.face_rise(f), f.rise + f.math.shift_rest)
        });
    let rule = device.line_thickness(top_len.rule, LineRounding::Nearest);
    let flags = box_open.flags;

    let pad = |present: bool| {
        if present {
            top_len.gap + top_len.rule
        } else {
            Length::ZERO
        }
    };
    let left_pad = pad(flags.has(BorderBoxFlags::LEFT));
    let right_pad = pad(flags.has(BorderBoxFlags::RIGHT));
    let width = left_pad + base_w + right_pad;

    let top = if flags.has(BorderBoxFlags::TOP) {
        device.snap(high - rise) + device.snap(top_len.gap) + rule
    } else {
        device.snap(high - rise)
    };
    let bottom = if flags.has(BorderBoxFlags::BOTTOM) {
        device.snap(low - rise) - device.snap(bot_len.gap) - rule
    } else {
        device.snap(low - rise)
    };
    // Keep the exact unsnapped vertical box bounds for line room under `InkRoomShift::Exact`,
    // matching `bars.rs` while leaving targets with `InkRoomShift::Drawn` unchanged.
    let exact_top = if flags.has(BorderBoxFlags::TOP) {
        (exact_high - exact_rise) + top_len.gap + top_len.rule
    } else {
        exact_high - exact_rise
    };
    let exact_bottom = if flags.has(BorderBoxFlags::BOTTOM) {
        (exact_low - exact_rise) - bot_len.gap - bot_len.rule
    } else {
        exact_low - exact_rise
    };
    let room_top = top + device.ink_room_rest(exact_top - top);
    let room_bottom = bottom + device.ink_room_rest(exact_bottom - bottom);
    let room_rule = rule + device.ink_room_rest(top_len.rule - rule);
    let geom = BoxGeometry {
        face,
        width,
        bottom,
        top,
        rule,
        room_bottom,
        room_top,
        room_rule,
        leading: box_open.leading,
    };
    let mut drawn = Vec::new();
    push_sides(&mut drawn, flags, geom);
    push_strikes(&mut drawn, &device, flags, geom);

    if let Some(piece) = pieces.get_mut(box_open.before_base) {
        *piece = Piece::Shift(left_pad);
    }
    // Splice all box strokes right before the left-padding shift (at x = box start, zero advance).
    pieces.splice(box_open.before_base..box_open.before_base, drawn);
    pieces.push(Piece::Shift(base_ic + right_pad));
}

#[derive(Clone, Copy)]
struct BoxGeometry {
    face: FaceIndex,
    width: Length,
    bottom: Length,
    top: Length,
    rule: Length,
    room_bottom: Length,
    room_top: Length,
    room_rule: Length,
    leading: Length,
}

fn vinculum(
    face: FaceIndex,
    width: Length,
    (room_top, room_thickness): (Length, Length),
    drawn: (Length, Length),
    above_room: Length,
) -> Piece {
    Piece::Vinculum {
        face,
        width,
        top: room_top,
        thickness: room_thickness,
        drawn,
        beyond: (above_room, Length::ZERO),
        clear: Length::ZERO,
        exact_box: None,
        of: VinculumOf::BorderBox,
    }
}

fn push_sides(drawn: &mut Vec<Piece>, flags: BorderBoxFlags, g: BoxGeometry) {
    let height = (g.top - g.bottom).max(g.rule);
    let room_height = (g.room_top - g.room_bottom).max(g.room_rule);
    if flags.has(BorderBoxFlags::TOP) {
        drawn.push(vinculum(
            g.face,
            g.width,
            (g.room_top, g.room_rule),
            (g.top, g.rule),
            g.leading,
        ));
    }
    if flags.has(BorderBoxFlags::BOTTOM) {
        drawn.push(vinculum(
            g.face,
            g.width,
            (g.room_bottom + g.room_rule, g.room_rule),
            (g.bottom + g.rule, g.rule),
            Length::ZERO,
        ));
    }
    if flags.has(BorderBoxFlags::LEFT) {
        drawn.push(vinculum(
            g.face,
            g.rule,
            (g.room_top, room_height),
            (g.top, height),
            Length::ZERO,
        ));
    }
    if flags.has(BorderBoxFlags::RIGHT) {
        let rx = (g.width - g.rule).max(Length::ZERO);
        drawn.push(Piece::Shift(rx));
        drawn.push(vinculum(
            g.face,
            g.rule,
            (g.room_top, room_height),
            (g.top, height),
            Length::ZERO,
        ));
        drawn.push(Piece::Shift(-rx));
    }
}

fn push_strikes(drawn: &mut Vec<Piece>, device: &Device, flags: BorderBoxFlags, g: BoxGeometry) {
    let height = (g.top - g.bottom).max(g.rule);
    let room_height = (g.room_top - g.room_bottom).max(g.room_rule);
    if flags.has(BorderBoxFlags::STRIKE_H) {
        let mid_y = device.snap((g.top + g.bottom).div_toward_zero(2) + g.rule.div_toward_zero(2));
        drawn.push(vinculum(
            g.face,
            g.width,
            (mid_y, g.rule),
            (mid_y, g.rule),
            Length::ZERO,
        ));
    }
    if flags.has(BorderBoxFlags::STRIKE_V) {
        let vx = device.snap((g.width - g.rule).div_toward_zero(2));
        drawn.push(Piece::Shift(vx));
        drawn.push(vinculum(
            g.face,
            g.rule,
            (g.room_top, room_height),
            (g.top, height),
            Length::ZERO,
        ));
        drawn.push(Piece::Shift(-vx));
    }
    for (flag, rising) in [
        (BorderBoxFlags::STRIKE_BLTR, true),
        (BorderBoxFlags::STRIKE_TLBR, false),
    ] {
        if flags.has(flag) {
            drawn.push(Piece::Diagonal {
                face: g.face,
                width: g.width,
                bottom: g.bottom,
                top: g.top,
                thickness: g.rule,
                rising,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::layout::testing::FakeScripts;
    use crate::lines::Piece;
    use crate::ns::{M, W};

    fn box_pieces(pr: &str) -> (usize, usize) {
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath><m:borderBox>{pr}<m:e><m:r><m:t>x</m:t></m:r></m:e></m:borderBox></m:oMath></w:p></w:hdr>"#
        );
        super::super::tests::measured(&xml, &FakeScripts, Clone::clone, |_, pieces| {
            let vinc = pieces
                .iter()
                .filter(|p| matches!(p, Piece::Vinculum { .. }))
                .count();
            let diag = pieces
                .iter()
                .filter(|p| matches!(p, Piece::Diagonal { .. }))
                .count();
            (vinc, diag)
        })
    }

    #[test]
    fn border_box_draws_four_sides_by_default_and_respects_hide_and_strike_flags() {
        assert_eq!(box_pieces(""), (4, 0));
        let pr = r#"<m:borderBoxPr><m:hideTop m:val="1"/><m:hideBot m:val="1"/><m:hideLeft m:val="1"/><m:hideRight m:val="1"/><m:strikeH m:val="1"/><m:strikeBLTR m:val="1"/></m:borderBoxPr>"#;
        assert_eq!(box_pieces(pr), (1, 1));
    }

    #[test]
    fn border_box_uses_bar_glyph_boxes_and_unsnapped_horizontal_padding() {
        use f_office_units::Length;

        use crate::layout::testing::{SHALLOW_SHORT, SHALLOW_TALL, on_base_with};
        use crate::quirks::{BarStructureDots, InkRoomShift};

        let device = on_base_with(Clone::clone).0;
        let measure_box = |ch: char, variant: BarStructureDots| {
            let xml = format!(
                r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath><m:borderBox><m:borderBoxPr><m:ctrlPr><w:rPr><w:sz w:val="20"/></w:rPr></m:ctrlPr></m:borderBoxPr><m:e><m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>{ch}</m:t></m:r></m:e></m:borderBox></m:oMath></w:p></w:hdr>"#
            );
            super::super::tests::measured(
                &xml,
                &FakeScripts,
                |p| p.with_variant(variant).with_variant(InkRoomShift::Drawn),
                |_, pieces| {
                    let top_bar = pieces
                        .iter()
                        .find_map(|p| match *p {
                            Piece::Vinculum {
                                width,
                                top,
                                thickness,
                                ..
                            } => Some((width, top, thickness)),
                            _ => None,
                        })
                        .expect("top border");
                    let bot_bar = pieces
                        .iter()
                        .filter_map(|p| match *p {
                            Piece::Vinculum { top, thickness, .. } => Some(top - thickness),
                            _ => None,
                        })
                        .nth(1)
                        .expect("bottom border");
                    let glyph_pos = pieces
                        .iter()
                        .position(|p| matches!(p, Piece::Glyph(_)))
                        .expect("glyph");
                    let left_pad = pieces[..glyph_pos]
                        .iter()
                        .rev()
                        .find_map(|p| match *p {
                            Piece::Shift(s) => Some(s),
                            _ => None,
                        })
                        .expect("left pad");
                    (top_bar.0, top_bar.1, bot_bar, top_bar.2, left_pad)
                },
            )
        };

        let (_, _, tall_bot_box, tall_rule, tall_pad) =
            measure_box(SHALLOW_TALL, BarStructureDots::GlyphBoxes);
        let (_, _, short_bot_box, _, _) = measure_box(SHALLOW_SHORT, BarStructureDots::GlyphBoxes);
        let (_, _, tall_bot_exact, _, _) = measure_box(SHALLOW_TALL, BarStructureDots::Exact);
        // Under GlyphBoxes, SHALLOW_TALL has a 1-dot deeper glyph box than SHALLOW_SHORT,
        // matching bars::tests::draws_a_bar_on_the_dots_from_the_boxes_of_the_glyphs_of_its_base.
        assert_eq!(short_bot_box - tall_bot_box, device.dots(1));
        assert_eq!(tall_bot_exact - tall_bot_box, device.dots(1));
        // Horizontal padding keeps the exact gap + rule (100 + 50 = 150 units at 10 pt = 6.25 dots),
        // not snap(gap) + snapped rule (4 + 2 = 6 dots).
        let ten_pt = Length::from_points(10).expect("10 pt");
        let expected_pad = (ten_pt * 150).div_round(1000);
        assert_eq!(tall_pad, expected_pad);
        assert_ne!(tall_pad, device.dots(4) + tall_rule);
    }

    #[test]
    fn border_box_includes_inner_bar_and_radical_extra_room_but_not_nested_border_box() {
        use f_office_units::Length;

        use crate::layout::testing::on_base_with;
        use crate::quirks::BarStructureDots;

        let device = on_base_with(Clone::clone).0;
        let outer_bounds = |inner: &str| {
            let xml = format!(
                r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath><m:borderBox><m:borderBoxPr><m:ctrlPr><w:rPr><w:sz w:val="20"/></w:rPr></m:ctrlPr></m:borderBoxPr><m:e>{inner}</m:e></m:borderBox></m:oMath></w:p></w:hdr>"#
            );
            super::super::tests::measured(
                &xml,
                &FakeScripts,
                |p| p.with_variant(BarStructureDots::GlyphBoxes),
                |_, pieces| {
                    let mut sides = pieces.iter().filter_map(|p| match *p {
                        Piece::Vinculum {
                            drawn: (drawn_top, drawn_thick),
                            of: crate::lines::VinculumOf::BorderBox,
                            ..
                        } => Some((drawn_top, drawn_top - drawn_thick)),
                        _ => None,
                    });
                    let (top, _) = sides.next().expect("outer top");
                    let (_, bot) = sides.next().expect("outer bottom");
                    // Inner bar/radical edge + clear room if present (first non-BorderBox vinculum).
                    let inner_vinc = pieces.iter().find_map(|p| match *p {
                        Piece::Vinculum {
                            drawn: (drawn_top, drawn_thick),
                            clear,
                            of: crate::lines::VinculumOf::Bar | crate::lines::VinculumOf::Radical,
                            ..
                        } => Some((drawn_top, drawn_top - drawn_thick, clear)),
                        _ => None,
                    });
                    (top, bot, inner_vinc)
                },
            )
        };
        let (obar_top, _, obar_inner) = outer_bounds(
            r#"<m:bar><m:barPr><m:pos m:val="top"/></m:barPr><m:e><m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>x</m:t></m:r></m:e></m:bar>"#,
        );
        let (ubar_top, ubar_bot, ubar_inner) = outer_bounds(
            r#"<m:bar><m:barPr><m:pos m:val="bot"/></m:barPr><m:e><m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>x</m:t></m:r></m:e></m:bar>"#,
        );
        let (rad_top, _, rad_inner) = outer_bounds(
            r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e><m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>x</m:t></m:r></m:e></m:rad>"#,
        );
        let (nest_top, nest_bot, _) = outer_bounds(
            r#"<m:borderBox><m:borderBoxPr><m:ctrlPr><w:rPr><w:sz w:val="20"/></w:rPr></m:ctrlPr></m:borderBoxPr><m:e><m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>x</m:t></m:r></m:e></m:borderBox>"#,
        );
        let (plain_top, plain_bot, _) =
            outer_bounds(r#"<m:r><w:rPr><w:sz w:val="20"/></w:rPr><m:t>x</m:t></m:r>"#);
        let ten_pt = Length::from_points(10).expect("10 pt");
        let gap = device.snap((ten_pt * 100).div_round(1000));
        let rule = device.dots(2);
        let extra = (ten_pt * 50).div_round(1000);
        let _ = ubar_top;
        // Inner overbar, underbar, and radical each carry and add their extra ascender/descender (50 units = 2.08 dots).
        let (ot, _, oc) = obar_inner.expect("obar");
        let (_, ub, _) = ubar_inner.expect("ubar");
        let (rt, _, rc) = rad_inner.expect("rad");
        assert_eq!(oc, extra);
        assert_eq!(rc, extra);
        assert_eq!(obar_top, device.snap(ot + extra) + gap + rule);
        assert_eq!(ubar_bot, device.snap(ub - extra) - gap - rule);
        assert!(
            rad_top >= device.snap(rt + extra) + gap + rule,
            "rad_top={rad_top:?} expected >= {:?}",
            device.snap(rt + extra) + gap + rule
        );
        // Nested borderBox adds no extra room beyond its own gap + rule.
        assert_eq!(nest_top, plain_top + gap + rule);
        assert_eq!(nest_bot, plain_bot - gap - rule);
    }

    #[test]
    fn bar_base_includes_face_drawn_lift() {
        use f_office_units::Length;

        use crate::layout::measure::gap_minimums;
        use crate::layout::testing::on_base_with;
        use crate::quirks::{BarStructureDots, FractionBarEdges, MathShiftSize};

        // At 9.5 pt (79.17 dots; whole dots up = 80), the display numerator/denominator shift with
        // MathShiftSize::WholeDotsUp carries a non-zero drawn_lift on its face.
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMathPara><m:oMath><m:f><m:fPr><m:ctrlPr><w:rPr><w:sz w:val="19"/></w:rPr></m:ctrlPr></m:fPr><m:num><m:r><w:rPr><w:sz w:val="19"/></w:rPr><m:t>x</m:t></m:r></m:num><m:den><m:r><w:rPr><w:sz w:val="19"/></w:rPr><m:t>y</m:t></m:r></m:den></m:f></m:oMath></m:oMathPara></w:p></w:hdr>"#
        );
        let change = |p: &crate::profile::Profile| {
            p.with_variant(BarStructureDots::GlyphBoxes)
                .with_variant(FractionBarEdges::WholeDotsUp)
                .with_variant(MathShiftSize::WholeDotsUp)
        };
        let (device, _) = on_base_with(change);
        super::super::tests::measured(&xml, &FakeScripts, change, |layout, pieces| {
            let (low, high) =
                gap_minimums::bar_base(&layout.shaper, &device, pieces).expect("bar_base extent");
            let mut expected_low = None;
            let mut expected_high = None;
            let mut saw_lift = false;
            for piece in pieces {
                if let Piece::Glyph(g) = piece
                    && let Some(face) = layout.shaper.faces().get(g.face)
                    && let Some((gl, gh)) = layout.shaper.bar_ink(g)
                {
                    if face.math.drawn_lift != Length::ZERO {
                        saw_lift = true;
                    }
                    let base = device.face_rise(face);
                    expected_low =
                        Some(expected_low.map_or(base + gl, |v: Length| v.min(base + gl)));
                    expected_high =
                        Some(expected_high.map_or(base + gh, |v: Length| v.max(base + gh)));
                }
            }
            assert!(saw_lift, "expected non-zero drawn_lift on fraction part");
            assert_eq!(Some(low), expected_low);
            assert_eq!(Some(high), expected_high);
        });
    }
}
