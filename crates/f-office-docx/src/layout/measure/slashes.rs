//! The linear and skewed fractions of equations (`m:f` whose `m:type` is `lin` or `skw`):
//! once a fraction's numerator, fraction slash (`U+2044`) and denominator are measured, a
//! linear fraction centers the slash on the math axis after the numerator's italic correction,
//! and a skewed fraction lifts the numerator and drops the denominator by half of
//! `SkewedFractionVerticalGap` about the math axis, grows and places the slash proportionally
//! across their vertical span, and centers the slash horizontally in `SkewedFractionHorizontalGap`.

use f_office_units::Length;

use super::gap_minimums;
use super::structures::last_italic_correction;
use crate::body::{SlashKind, SlashMark};
use crate::grid::Device;
use crate::lines::Piece;
use crate::params;
use crate::props::RunProps;
use crate::text::Shaper;

/// A linear or skewed fraction whose end is still to come: its kind, the index of the first
/// piece of its numerator, the indices of the shifts before and after its slash and of its
/// slash glyph, and the `MathLeading` at the equation's size.
pub(in crate::layout) struct OpenSlash {
    kind: SlashKind,
    start: usize,
    shift_before: Option<usize>,
    slash: Option<usize>,
    shift_after: Option<usize>,
    leading: Length,
}

/// Places a mark of a linear or skewed fraction in a paragraph's `pieces`, with the properties
/// `props` of its run.
pub(in crate::layout) fn mark(
    (shaper, device): (&mut Shaper, Device),
    (open, pieces): (&mut Vec<OpenSlash>, &mut Vec<Piece>),
    mark: SlashMark,
    props: &RunProps,
) {
    match mark {
        SlashMark::Start(kind) => {
            let leading = shaper.equation_leading(props).unwrap_or(Length::ZERO);
            open.push(OpenSlash {
                kind,
                start: pieces.len(),
                shift_before: None,
                slash: None,
                shift_after: None,
                leading,
            });
        }
        SlashMark::Slash => {
            if let Some(fraction) = open.last_mut() {
                fraction.shift_before = Some(pieces.len());
                pieces.push(Piece::Shift(Length::ZERO));
                fraction.slash = Some(pieces.len());
            }
        }
        SlashMark::Denominator => {
            if let Some(fraction) = open.last_mut() {
                fraction.shift_after = Some(pieces.len());
                pieces.push(Piece::Shift(Length::ZERO));
            }
        }
        SlashMark::End => {
            if let Some(fraction) = open.pop() {
                end((shaper, device), pieces, &fraction);
            }
        }
    }
}

/// Finishes `fraction` once its numerator, slash and denominator are measured.
fn end((shaper, device): (&mut Shaper, Device), pieces: &mut [Piece], fraction: &OpenSlash) {
    let (Some(shift_before), Some(slash_at), Some(shift_after)) =
        (fraction.shift_before, fraction.slash, fraction.shift_after)
    else {
        return;
    };
    let num_range = fraction.start..shift_before;
    let den_range = (shift_after + 1)..pieces.len();
    let num_correction =
        last_italic_correction(shaper, pieces.get(num_range.clone()).unwrap_or(&[]));
    let Some(Piece::Glyph(slash)) = pieces.get(slash_at) else {
        return;
    };
    let slash_face = slash.face;
    let Some(face) = shaper.faces().get(slash_face).copied() else {
        return;
    };
    let (axis_num, axis_em) = params::MATH_AXIS_HEIGHT;
    let axis = device.shift_dots(face.rise) + (face.size * axis_num).div_round(axis_em);
    let skewed_gaps = match fraction.kind {
        SlashKind::Skewed => shaper.skewed_fraction_gaps(slash_face),
        SlashKind::Linear => None,
    };
    let (above, below) = if let Some((_, vgap)) = skewed_gaps {
        let half_vgap = vgap.div_toward_zero(2);
        if let Some((num_low, _)) = gap_minimums::ink(
            shaper,
            &device,
            pieces.get(num_range.clone()).unwrap_or(&[]),
        ) && let Some(part) = pieces.get_mut(num_range.clone())
        {
            gap_minimums::lift_part((shaper, device), part, (axis + half_vgap) - num_low);
        }
        if let Some((_, den_high)) = gap_minimums::ink(
            shaper,
            &device,
            pieces.get(den_range.clone()).unwrap_or(&[]),
        ) && let Some(part) = pieces.get_mut(den_range.clone())
        {
            gap_minimums::lift_part((shaper, device), part, (axis - half_vgap) - den_high);
        }
        let num_high = gap_minimums::ink(shaper, &device, pieces.get(num_range).unwrap_or(&[]))
            .map(|(_, h)| h);
        let den_low = gap_minimums::ink(shaper, &device, pieces.get(den_range).unwrap_or(&[]))
            .map(|(l, _)| l);
        (
            num_high.map_or(Length::ZERO, |h| (h - axis).max(Length::ZERO)),
            den_low.map_or(Length::ZERO, |l| (axis - l).max(Length::ZERO)),
        )
    } else {
        let num_ink = gap_minimums::ink(shaper, &device, pieces.get(num_range).unwrap_or(&[]));
        let den_ink = gap_minimums::ink(shaper, &device, pieces.get(den_range).unwrap_or(&[]));
        let span = match (num_ink, den_ink) {
            (Some((_, num_high)), Some((den_low, _))) => (num_high - den_low).max(Length::ZERO),
            (Some((low, high)), None) | (None, Some((low, high))) => (high - low).max(Length::ZERO),
            (None, None) => Length::ZERO,
        };
        (span, Length::ZERO)
    };
    let slash_adv = if let Some(Piece::Glyph(glyph)) = pieces.get_mut(slash_at) {
        shaper.place_fraction_slash(
            glyph,
            axis,
            (above, below),
            skewed_gaps.is_some(),
            fraction.leading,
        );
        glyph.advance
    } else {
        return;
    };
    let (before_shift, after_shift) = if let Some((hgap, _)) = skewed_gaps {
        let gap_diff = hgap - slash_adv;
        let left = gap_diff.div_toward_zero(2);
        (num_correction + left, gap_diff - left)
    } else {
        (num_correction, Length::ZERO)
    };
    if let Some(piece) = pieces.get_mut(shift_before) {
        *piece = Piece::Shift(before_shift);
    }
    if let Some(piece) = pieces.get_mut(shift_after) {
        *piece = Piece::Shift(after_shift);
    }
}

#[cfg(test)]
mod tests {
    use crate::layout::testing::FakeMath;
    use crate::lines::Piece;
    use crate::ns::{M, W};
    use crate::text::MathRoom;

    fn fraction_glyphs_inner(kind: &str, num: &str, den: &str) -> Vec<(char, u32, i64, MathRoom)> {
        let xml = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:m="{M}"><w:p><m:oMath><m:f><m:fPr><m:type m:val="{kind}"/></m:fPr><m:num>{num}</m:num><m:den>{den}</m:den></m:f></m:oMath></w:p></w:hdr>"#
        );
        let lines =
            |p: &crate::profile::Profile| p.with_variant(crate::quirks::ScriptRoom::FontLines);
        super::super::tests::measured(&xml, &FakeMath, lines, |layout, pieces| {
            pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Glyph(glyph) => {
                        let face = layout.shaper.faces().get(glyph.face)?;
                        Some((glyph.ch, glyph.id, face.rise.units(), face.math.room))
                    }
                    _ => None,
                })
                .collect()
        })
    }

    fn run_at(text: &str, hp: u16) -> String {
        format!(r#"<m:r><w:rPr><w:sz w:val="{hp}"/></w:rPr><m:t>{text}</m:t></m:r>"#)
    }

    #[test]
    fn linear_fraction_centers_slash_on_axis_and_keeps_parts_on_baseline() {
        let glyphs =
            fraction_glyphs_inner("lin", "<m:r><m:t>a</m:t></m:r>", "<m:r><m:t>b</m:t></m:r>");
        assert_eq!(glyphs.len(), 3, "{glyphs:?}");
        assert_eq!(glyphs[0].2, 0);
        assert_eq!(glyphs[2].2, 0);
        assert_eq!(glyphs[1].0, '\u{2044}');
        assert_eq!(glyphs[1].1, 0x2044);
        assert!(
            glyphs[1].2 > 0,
            "base slash centers up onto axis: {glyphs:?}"
        );
        assert_eq!(glyphs[1].3, MathRoom::Lines);
    }

    #[test]
    fn skewed_fraction_picks_largest_variant_not_exceeding_span() {
        // FakeMath variants for U+2044: base 900, 8000 at 1600, 8001 at 2400; glyph ink is 0..700,
        // skewed vgap is 100.
        // 1. Short a/b: span = 700 + 700 + 100 = 1500 < 1600 -> keeps base glyph (0x2044).
        let short =
            fraction_glyphs_inner("skw", "<m:r><m:t>a</m:t></m:r>", "<m:r><m:t>b</m:t></m:r>");
        assert_eq!(short.len(), 3, "{short:?}");
        assert!(short[0].2 > 0 && short[2].2 < 0, "{short:?}");
        assert_eq!((short[1].0, short[1].1), ('\u{2044}', 0x2044));
        assert!(
            short.iter().all(|g| matches!(g.3, MathRoom::Ink { .. })),
            "{short:?}"
        );

        // 2. Medium (30 hp num + 20 hp den at default 20 hp): span = 1050 + 700 + 100 = 1850
        //    -> largest variant <= 1850 is 8000 (1600).
        let med = fraction_glyphs_inner("skw", &run_at("a", 30), &run_at("b", 20));
        assert_eq!((med[1].0, med[1].1), ('\u{2044}', 8000));

        // 3. Tall (40 hp num + 40 hp den): span = 1400 + 1400 + 100 = 2900 -> 8001 (2400).
        let tall = fraction_glyphs_inner("skw", &run_at("a", 40), &run_at("b", 40));
        assert_eq!((tall[1].0, tall[1].1), ('\u{2044}', 8001));
    }

    #[test]
    fn linear_fraction_measures_numerator_top_to_denominator_bottom() {
        // At default 20 hp (10 pt), a 50 hp 'a' has ink 0..1750 and a 20 hp 'b' has ink 0..700.
        // Tall numerator / short denominator: num_high - den_low = 1750 - 0 = 1750 >= 1600 -> 8000.
        let tall_num = fraction_glyphs_inner("lin", &run_at("a", 50), &run_at("b", 20));
        assert_eq!((tall_num[1].0, tall_num[1].1), ('\u{2044}', 8000));

        // Short numerator / tall ascender-only denominator: num_high - den_low = 700 - 0 = 700
        // < 1600 -> keeps base glyph (0x2044).
        let tall_den = fraction_glyphs_inner("lin", &run_at("b", 20), &run_at("a", 50));
        assert_eq!((tall_den[1].0, tall_den[1].1), ('\u{2044}', 0x2044));
    }
}
