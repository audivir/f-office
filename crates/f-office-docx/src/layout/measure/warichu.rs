//! Two-in-one combined text (`w:eastAsianLayout w:combine="1"`, warichu): splits consecutive
//! runs sharing the same `w:id` into two stacked half-size
//! left-aligned rows centered around the full-size face's box, with optional full-size brackets
//! on the main baseline.

use f_office_units::Length;

use crate::body::{Content, Run};
use crate::character_class::CharacterClass;
use crate::grid::{Dot, Rounding};
use crate::lines::Piece;
use crate::params;
use crate::props::{Combine, RunProps};
use crate::text::{Glyph, Shaper};

type RowSlice = (RunProps, String, u32);

/// One run's text paired with its resolved properties inside a combined warichu group.
pub(super) struct WarichuSegment {
    pub(super) props: RunProps,
    pub(super) text: String,
    pub(super) index: u32,
}

/// Returns whether a run contains only plain text content that belongs inside a combined group.
pub(super) fn run_text(run: &Run) -> Option<String> {
    let mut text = String::new();
    for item in &run.content {
        match item {
            Content::Text(s) => text.push_str(s),
            _ => return None,
        }
    }
    Some(text)
}

/// Returns whether `ch` is an East Asian / fullwidth character that allows line breaks on either
/// side inside a combined warichu block.
fn is_cjk_wide(ch: char) -> bool {
    CharacterClass::EastAsianSpacing.contains(ch) || matches!(ch, '\u{3000}'..='\u{303F}')
}

/// Returns whether a combined block may split between `prev` and `next` (matching Word's
/// two-in-one split opportunities: between CJK/wide characters, after whitespace, and at
/// CJK-to-Latin/digit transitions).
fn can_split_between(prev: char, next: char) -> bool {
    if prev.is_whitespace() {
        return true;
    }
    if next.is_whitespace() {
        return false;
    }
    is_cjk_wide(prev) || is_cjk_wide(next)
}

/// Splits the concatenated UTF-8 characters of a combined group into `(top_chars, bot_chars)`
/// using the half-size glyph advances `char_advances` to choose the break opportunity minimizing
/// `|left_width - right_width|` (breaking ties toward the longer top row, matching `ceil(N/2)`
/// for equal-width CJK runs). Returns `None` when there is no internal break opportunity (single
/// character or unbroken Latin/digit word).
pub(super) fn choose_split(chars: &[char], advances: &[Length]) -> Option<usize> {
    if chars.len() < 2 || chars.len() != advances.len() {
        return None;
    }
    let total: Length = advances.iter().copied().fold(Length::ZERO, |s, a| s + a);
    let mut best: Option<(usize, Length)> = None;
    let mut left = Length::ZERO;
    for (i, (pair, &adv)) in chars.windows(2).zip(advances).enumerate() {
        let [prev, next] = *pair else {
            continue;
        };
        left += adv;
        if !can_split_between(prev, next) {
            continue;
        }
        let right = total - left;
        let diff = if left >= right {
            left - right
        } else {
            right - left
        };
        let replace = match best {
            None => true,
            Some((_, best_diff)) => diff < best_diff || (diff == best_diff && left >= right),
        };
        if replace {
            best = Some((i + 1, diff));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Slices `segments` into two segment lists splitting at global character offset `split_at`.
fn split_segments(segments: &[WarichuSegment], split_at: usize) -> (Vec<RowSlice>, Vec<RowSlice>) {
    let mut top = Vec::new();
    let mut bot = Vec::new();
    let mut seen = 0usize;
    for seg in segments {
        let len = seg.text.chars().count();
        let end = seen + len;
        if end <= split_at {
            top.push((seg.props.clone(), seg.text.clone(), seg.index));
        } else if seen >= split_at {
            bot.push((seg.props.clone(), seg.text.clone(), seg.index));
        } else {
            let local = split_at - seen;
            let byte = seg
                .text
                .char_indices()
                .nth(local)
                .map_or(seg.text.len(), |(b, _)| b);
            let (l, r) = seg.text.split_at(byte);
            if !l.is_empty() {
                top.push((seg.props.clone(), l.to_owned(), seg.index));
            }
            if !r.is_empty() {
                bot.push((seg.props.clone(), r.to_owned(), seg.index));
            }
        }
        seen = end;
    }
    (top, bot)
}

/// Half-size copy of `props` with warichu flags cleared. The half size rounds `full / 2` to whole
/// device dots (matching Word's `3.96, 4.56, 5.04, 5.52, 6.00, 6.96, 8.04, 9.00, 9.96 pt` for
/// `8, 9, 10, 11, 12, 14, 16, 18, 20 pt` at `600 dpi`) while preserving any `w:position` shift.
fn half_size_props(props: &RunProps, dot: Dot, position: Option<Length>) -> RunProps {
    let full = props.exact_size.unwrap_or_else(|| {
        Length::from_units(
            props.size.unwrap_or(params::DEFAULT_FONT_SIZE) * (Length::UNITS_PER_POINT / 2),
        )
    });
    let half_dots = dot.count(Length::from_units(full.units() / 2), Rounding::HalfUp);
    let mut p = props.clone();
    p.set_exact_size(dot.dots(half_dots));
    p.position = match (props.position, position) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    };
    p.ruby_raise = None;
    p.east_asian_layout = None;
    p
}

/// Returns the maximum `(ascent, descent)` in whole device dots across the faces used by
/// `pieces`, using the font's `VDMX` pixel heights when present (else `win_top` / `win_descent`
/// rounded half-up to device dots) plus dot-rounded `east_asian_side` padding.
fn row_extents(shaper: &Shaper, dot: Dot, pieces: &[Piece]) -> (i64, i64) {
    let mut asc = 0i64;
    let mut desc = 0i64;
    for piece in pieces {
        if let Piece::Glyph(g) = piece
            && let Some(f) = shaper.faces().get(g.face)
        {
            let pels = u16::try_from(dot.count(f.size, Rounding::HalfUp)).ok();
            let (base_asc, base_desc) = pels
                .and_then(|p| shaper.whole_pixel_heights(g.face, p))
                .unwrap_or_else(|| {
                    (
                        dot.count(f.win_top(), Rounding::HalfUp),
                        dot.count(f.win_descent(), Rounding::HalfUp),
                    )
                });
            let pad = f
                .east_asian_side()
                .map_or(0, |s| dot.count(s, Rounding::HalfUp));
            asc = asc.max(base_asc + pad);
            desc = desc.max(base_desc + pad);
        }
    }
    (asc, desc)
}

/// Full-size East Asian copy of `props` with warichu flags, bold, and positioning cleared, used
/// for enclosing brackets and unbracketed line-box height struts.
fn full_ea_props(props: &RunProps, use_east_asia: bool) -> RunProps {
    let mut bp = props.clone();
    bp.east_asian_layout = None;
    bp.position = None;
    bp.ruby_raise = None;
    bp.bold = None;
    bp.vertical = None;
    if use_east_asia && let Some(ea) = props.font_east_asia.as_deref() {
        bp.font_ascii = Some(ea.clone());
        bp.font_hansi = Some(ea.clone());
        bp.east_asian_hint = Some(true);
    }
    bp
}

/// Shapes a bracket character at full size with the run's font and baseline. When the combined
/// group contains East Asian text, the bracket uses the East Asian font so ASCII brackets render
/// with the matching CJK font's half-width glyphs.
fn bracket_glyphs(
    shaper: &mut Shaper,
    props: &RunProps,
    ch: char,
    index: u32,
    use_east_asia: bool,
) -> Vec<Piece> {
    let bp = full_ea_props(props, use_east_asia);
    let mut buf = [0u8; 4];
    let s = ch.encode_utf8(&mut buf);
    let mut glyphs = Vec::new();
    shaper.measure(&bp, s, &mut glyphs);
    glyphs
        .into_iter()
        .enumerate()
        .map(|(i, mut g)| {
            g.place.run = Some(index);
            g.starts_run = i == 0;
            Piece::Glyph(g)
        })
        .collect()
}

/// Measures a row of `(props, text, index)` slices at half size, placed at vertical offset
/// `position`, returning its pieces and total advance width.
fn shape_row(
    shaper: &mut Shaper,
    dot: Dot,
    slices: &[RowSlice],
    position: Option<Length>,
) -> (Vec<Piece>, Length) {
    let mut out = Vec::new();
    let mut width = Length::ZERO;
    for (props, text, index) in slices {
        let hp = half_size_props(props, dot, position);
        let mut glyphs = Vec::new();
        shaper.measure_warichu_row(&hp, text, &mut glyphs);
        for (i, mut g) in glyphs.into_iter().enumerate() {
            g.place.run = Some(*index);
            g.starts_run = i == 0;
            width += g.advance;
            out.push(Piece::Glyph(g));
        }
    }
    (out, width)
}

/// Measures a complete warichu group (`segments` sharing one `combine`) and appends its bracket
/// and half-size row pieces to `pieces`.
pub(super) fn measure_group(
    shaper: &mut Shaper,
    dot: Dot,
    combine: Combine,
    segments: &[WarichuSegment],
    pieces: &mut Vec<Piece>,
) {
    let Some(first) = segments.first() else {
        return;
    };
    let all_text: String = segments.iter().map(|s| s.text.as_str()).collect();
    let chars: Vec<char> = all_text.chars().collect();
    if chars.is_empty() {
        return;
    }
    // Measure per-char half-size advances to locate the balanced split opportunity.
    let mut flat_glyphs: Vec<Glyph> = Vec::new();
    let mut flat_advances: Vec<Length> = Vec::with_capacity(chars.len());
    for seg in segments {
        let hp = half_size_props(&seg.props, dot, None);
        for ch in seg.text.chars() {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            flat_glyphs.clear();
            shaper.measure(&hp, s, &mut flat_glyphs);
            let adv = flat_glyphs
                .iter()
                .fold(Length::ZERO, |sum, g| sum + g.advance);
            flat_advances.push(adv);
        }
    }
    // Use the first CJK character (if any) for bracket/row font metrics so ASCII-leading mixed
    // runs still match the East Asian font's bracket glyphs and line box.
    let cjk_char = chars.iter().copied().find(|&c| is_cjk_wide(c));
    let use_east_asia = cjk_char.is_some();
    let bracket_pair = combine.brackets.chars();
    if let Some((open, _)) = bracket_pair {
        pieces.extend(bracket_glyphs(
            shaper,
            &first.props,
            open,
            first.index,
            use_east_asia,
        ));
    } else if use_east_asia {
        let fp = full_ea_props(&first.props, true);
        if let Some(face) = shaper.face(&fp, true) {
            pieces.push(Piece::Strut(face));
        }
    }
    if let Some(split_at) = choose_split(&chars, &flat_advances) {
        let (top_slices, bot_slices) = split_segments(segments, split_at);
        let (probe_top, _) = shape_row(shaper, dot, &top_slices, None);
        let (probe_bot, _) = shape_row(shaper, dot, &bot_slices, None);
        let (_, top_desc) = row_extents(shaper, dot, &probe_top);
        let (bot_asc, bot_desc) = row_extents(shaper, dot, &probe_bot);
        // Bottom row clears the deeper row's descent; top row stacks above it by the top row's
        // descent plus the bottom row's ascent (each half-size face's win metrics + EA padding,
        // quantized separately to device dots — zero fitted magic constants).
        let lower_bot = -top_desc.max(bot_desc);
        let raise_top = lower_bot + top_desc + bot_asc;
        let (top_pieces, top_w) = shape_row(shaper, dot, &top_slices, Some(dot.dots(raise_top)));
        let (bot_pieces, bot_w) = shape_row(shaper, dot, &bot_slices, Some(dot.dots(lower_bot)));
        let block_w = top_w.max(bot_w);
        pieces.extend(top_pieces);
        pieces.push(Piece::Shift(-top_w));
        pieces.extend(bot_pieces);
        pieces.push(Piece::Shift(block_w - bot_w));
    } else {
        let single_slices: Vec<RowSlice> = segments
            .iter()
            .map(|s| (s.props.clone(), s.text.clone(), s.index))
            .collect();
        let (row_pieces, _) = shape_row(shaper, dot, &single_slices, None);
        pieces.extend(row_pieces);
    }
    if let Some((_, close)) = bracket_pair {
        let last = segments.last().unwrap_or(first);
        pieces.extend(bracket_glyphs(
            shaper,
            &last.props,
            close,
            last.index,
            use_east_asia,
        ));
    }
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::{choose_split, half_size_props};
    use crate::grid::{Device, Rounding};
    use crate::layout::testing::{find_all, lay_out_as, on_base};
    use crate::props::RunProps;
    use crate::quirks::CombineLayout;

    fn w(units: i64) -> Length {
        Length::from_units(units * Length::UNITS_PER_POINT)
    }

    #[test]
    fn splits_cjk_odd_and_even_lengths_with_ceil_on_top() {
        for (n, want) in [
            (1, None),
            (2, Some(1)),
            (3, Some(2)),
            (4, Some(2)),
            (5, Some(3)),
            (6, Some(3)),
            (7, Some(4)),
            (8, Some(4)),
            (9, Some(5)),
        ] {
            let chars: Vec<char> = "甲乙丙丁戊己庚辛壬".chars().take(n).collect();
            let advs = vec![w(5); n];
            assert_eq!(choose_split(&chars, &advs), want, "n={n}");
        }
    }

    #[test]
    fn keeps_unbroken_latin_and_digits_on_one_row() {
        for s in ["12345", "abcdef", "ABCDEFG", "abcdefgh", "abcd"] {
            let chars: Vec<char> = s.chars().collect();
            let advs = vec![w(3); chars.len()];
            assert_eq!(choose_split(&chars, &advs), None, "{s}");
        }
    }

    #[test]
    fn splits_mixed_cjk_and_ascii_by_balanced_width() {
        let c1: Vec<char> = "中文123".chars().collect();
        assert_eq!(choose_split(&c1, &[w(5), w(5), w(3), w(3), w(3)]), Some(2));
        let c2: Vec<char> = "甲乙丙12345".chars().collect();
        assert_eq!(
            choose_split(&c2, &[w(5), w(5), w(5), w(3), w(3), w(3), w(3), w(3)]),
            Some(3)
        );
    }

    #[test]
    fn half_size_rounds_half_full_to_device_dots_and_preserves_position() {
        let dot = Device::of(600, &on_base().1).unwrap().dot_size();
        for (half_pt, want_dots) in [
            (16, 33),
            (18, 38),
            (20, 42),
            (22, 46),
            (24, 50),
            (28, 58),
            (32, 67),
            (36, 75),
            (40, 83),
        ] {
            let props = RunProps {
                size: Some(half_pt),
                position: Some(w(3)),
                ..RunProps::default()
            };
            let hp = half_size_props(&props, dot, Some(w(5)));
            assert_eq!(
                dot.count(hp.exact_size.unwrap(), Rounding::HalfUp),
                want_dots,
                "half_pt={half_pt}"
            );
            assert_eq!(hp.position, Some(w(8)));
        }
    }

    #[test]
    fn clears_tab_prefix_after_warichu_and_places_following_tab_at_its_stop() {
        let body = concat!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="1440"/><w:tab w:val="left" w:pos="4320"/></w:tabs></w:pPr>"#,
            r#"<w:r><w:t>A</w:t><w:tab/></w:r>"#,
            r#"<w:r><w:rPr><w:eastAsianLayout w:id="1" w:combine="1" w:combineBrackets="round"/></w:rPr><w:t>甲乙丙丁</w:t></w:r>"#,
            r#"<w:r><w:tab/><w:t>Z</w:t></w:r></w:p>"#,
        );
        let list = lay_out_as(body, None, 15, CombineLayout::Stacked);
        let z_xs = find_all(&list, 'Z');
        let left_xs = find_all(&list, '(');
        assert_eq!(
            left_xs.len(),
            1,
            "expected one opening bracket: {left_xs:?}"
        );
        assert_eq!(z_xs.len(), 1, "expected one trailing Z: {z_xs:?}");
        // First tab stop at 1440 twips = 72 pt, second at 4320 twips = 216 pt (delta = 144 pt).
        let delta_pt = (z_xs[0].1 - left_xs[0].1) / Length::UNITS_PER_POINT;
        assert!(
            (143..=145).contains(&delta_pt),
            "expected Z at second stop 144 pt after '(', got delta={delta_pt} pt ({left_xs:?} -> {z_xs:?})"
        );
    }

    #[test]
    fn combine_takes_precedence_over_vert_and_stacks_two_rows() {
        let body = r#"<w:p><w:r><w:rPr><w:eastAsianLayout w:id="1" w:combine="1" w:vert="1" w:combineBrackets="none"/></w:rPr><w:t>甲乙丙丁</w:t></w:r></w:p>"#;
        let list = lay_out_as(body, None, 15, CombineLayout::Stacked);
        let top = find_all(&list, '甲');
        let bot = find_all(&list, '丙');
        assert_eq!(top.len(), 1);
        assert_eq!(bot.len(), 1);
        assert_eq!(top[0].1, bot[0].1, "stacked rows share left x");
        assert!(top[0].2 < bot[0].2, "top row sits above bottom row");
    }
}
