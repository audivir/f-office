use f_office_paint::DisplayList;
use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{LARGE_LABELS, find, lay_out_with_numbering_as, on_base};
use crate::ns::W;
use crate::quirks::{CenteredLine, CenteredMultiple};

/// The fake fonts' win line is 1 pt per point of size, 0.8 pt of it above the baseline, so the
/// middle of a win line lies 0.3 pt per point of size above its baseline.
const MIDDLE_PER_POINT: i64 = 3;

/// Dots in `tenths` of a point.
fn dots(tenths: i64) -> i64 {
    f_office_units::div_round(tenths * Length::UNITS_PER_POINT / 10, DOT)
}

/// Lays out `body` with the lists of `numbering`, where the target's centered lines take the
/// variant `variant`.
fn lay_out(body: &str, numbering: &str, variant: CenteredLine) -> DisplayList {
    let numbering = format!(r#"<w:numbering xmlns:w="{W}">{numbering}</w:numbering>"#);
    lay_out_with_numbering_as(body, &numbering, variant)
}

/// A paragraph of the text alignment `alignment` and the spacing `spacing`, with the runs
/// `runs` of (text, size in half points), and a list's `numbering` properties.
fn paragraph(alignment: &str, spacing: &str, list: &str, runs: &[(&str, u32)]) -> String {
    let runs = runs
        .iter()
        .map(|(text, size)| {
            format!(r#"<w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{text}</w:t></w:r>"#)
        })
        .collect::<Vec<_>>()
        .concat();
    format!(
        r#"<w:p><w:pPr>{list}<w:spacing w:before="0" w:after="0" {spacing}/><w:textAlignment w:val="{alignment}"/></w:pPr>{runs}</w:p>"#
    )
}

const SINGLE: &str = r#"w:line="240" w:lineRule="auto""#;

#[test]
fn the_base_profile_keeps_the_pieces_of_a_centered_line_on_one_baseline() {
    assert_eq!(on_base().1.centered_line, CenteredLine::OnBaseline);
}

#[test]
fn shares_the_middles_of_two_sizes_and_keeps_the_line_height() {
    let body = paragraph("center", SINGLE, "", &[("a", 24), ("b", 40)])
        + &paragraph("center", SINGLE, "", &[("c", 24)]);
    let still = lay_out(&body, "", CenteredLine::OnBaseline);
    let moved = lay_out(&body, "", CenteredLine::MiddlesShared);
    assert_eq!(find(&still, 'a').2, find(&still, 'b').2);
    // The 12 pt run's middle lies 3.6 pt above its baseline, the 20 pt run's 6 pt above its own.
    assert_eq!(
        find(&moved, 'b').2 - find(&moved, 'a').2,
        dots(MIDDLE_PER_POINT * 8)
    );
    assert_eq!(find(&moved, 'b').2, find(&still, 'b').2);
    // One face at two sizes: the tallest win line holds the deepest descent, so the line keeps
    // its height.
    assert_eq!(find(&moved, 'c').2, find(&still, 'c').2);
}

#[test]
fn a_list_label_counts_for_the_top_and_its_descent_stays_out() {
    let list = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr>"#;
    let body = paragraph("center", SINGLE, list, &[("a", 24)])
        + &paragraph("center", SINGLE, "", &[("c", 24)]);
    let still = lay_out(&body, LARGE_LABELS, CenteredLine::OnBaseline);
    let moved = lay_out(&body, LARGE_LABELS, CenteredLine::MiddlesShared);
    // The 20 pt label keeps its place, and the 12 pt text's middle comes onto the label's
    // middle, 2.4 pt higher.
    assert_eq!(find(&moved, '1').2, find(&still, '1').2);
    assert_eq!(
        find(&still, 'a').2 - find(&moved, 'a').2,
        dots(MIDDLE_PER_POINT * 8)
    );
    // Without the alignment the line is the label's ascent (16 pt) and the text's descent
    // (2.4 pt) tall; with it, it ends at the text's win bottom, half the label's win line and
    // half the text's below the middle: 16 pt.
    assert_eq!(find(&still, 'c').2 - find(&moved, 'c').2, dots(24));
}

#[test]
fn leaves_auto_and_baseline_on_one_baseline() {
    let exact = r#"w:line="480" w:lineRule="exact""#;
    let multiple = r#"w:line="360" w:lineRule="auto""#;
    for body in [
        paragraph("auto", SINGLE, "", &[("a", 20), ("b", 40)]),
        paragraph("baseline", SINGLE, "", &[("a", 20), ("b", 40)]),
        paragraph("baseline", exact, "", &[("a", 20), ("b", 40)]),
        paragraph("auto", multiple, "", &[("a", 20), ("b", 40)]),
    ] {
        let moved = lay_out(&body, "", CenteredLine::MiddlesShared);
        assert_eq!(find(&moved, 'a').2, find(&moved, 'b').2, "{body}");
    }
}

#[test]
fn aligns_top_center_and_bottom_across_single_multiple_and_at_least_spacings() {
    let multiple = r#"w:line="360" w:lineRule="auto""#;
    let at_least = r#"w:line="640" w:lineRule="atLeast""#;
    // Fake font at 300 dpi (0.24 pt/dot):
    // 10 pt (42 pels): ascent = 34 dots, descent = 8 dots, mid = 13 dots, bottom = 4 dots
    // 20 pt (83 pels): ascent = 66 dots, descent = 17 dots, mid = 25 dots, bottom = 8 dots
    for spacing in [SINGLE, multiple, at_least] {
        let top = lay_out(
            &paragraph("top", spacing, "", &[("a", 20), ("b", 40)]),
            "",
            CenteredLine::MiddlesShared,
        );
        assert_eq!(find(&top, 'a').2 - find(&top, 'b').2, -32, "{spacing}");

        let center = lay_out(
            &paragraph("center", spacing, "", &[("a", 20), ("b", 40)]),
            "",
            CenteredLine::MiddlesShared,
        );
        assert_eq!(
            find(&center, 'a').2 - find(&center, 'b').2,
            -12,
            "{spacing}"
        );

        let bottom = lay_out(
            &paragraph("bottom", spacing, "", &[("a", 20), ("b", 40)]),
            "",
            CenteredLine::MiddlesShared,
        );
        assert_eq!(find(&bottom, 'a').2 - find(&bottom, 'b').2, 4, "{spacing}");
    }
}

#[test]
fn exact_bottom_shifts_up_by_half_descent_regardless_of_space_for_ul() {
    let exact = r#"w:line="400" w:lineRule="exact""#;
    // 12 pt Fake at 300 dpi: pels = 50, win_descent = 10 dots, floor(10/2) = 5 dots = 1.2 pt.
    let body = paragraph("bottom", exact, "", &[("a", 24)])
        + &paragraph("baseline", exact, "", &[("r", 24)]);
    let still = lay_out(&body, "", CenteredLine::OnBaseline);
    let without_ul = lay_out(&body, "", CenteredLine::MiddlesShared);
    let with_ul = lay_out_with_space_for_ul(&body);
    assert_eq!(find(&without_ul, 'a').2 - find(&still, 'a').2, -5);
    assert_eq!(find(&with_ul, 'a').2 - find(&still, 'a').2, -5);
    assert_eq!(find(&without_ul, 'r').2, find(&still, 'r').2);
    assert_eq!(find(&with_ul, 'r').2, find(&still, 'r').2);
}

#[test]
fn bottom_anchor_matches_latin_half_and_east_asian_three_quarters() {
    for (descent, expected) in [(15, 7), (18, 9), (22, 11), (25, 12), (37, 18), (46, 23)] {
        assert_eq!(super::bottom_anchor(descent, false), expected);
    }
    for (descent, expected) in [
        (9, 7),
        (12, 9),
        (14, 11),
        (16, 12),
        (17, 13),
        (19, 14),
        (23, 17),
        (28, 21),
        (34, 26),
        (35, 26),
        (51, 38),
    ] {
        assert_eq!(super::bottom_anchor(descent, true), expected);
    }
}

#[test]
fn raised_and_superscript_runs_keep_their_rise_on_aligned_lines() {
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {single}/><w:textAlignment w:val="center"/></w:pPr>"#,
            r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>a</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:sz w:val="24"/><w:position w:val="6"/></w:rPr><w:t>r</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:sz w:val="24"/><w:vertAlign w:val="superscript"/></w:rPr><w:t>s</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>b</w:t></w:r></w:p>"#,
        ),
        single = SINGLE,
    );
    let still = lay_out(&body, "", CenteredLine::OnBaseline);
    let moved = lay_out(&body, "", CenteredLine::MiddlesShared);
    // The 12 pt run 'a' moves up by 10 dots relative to 20 pt 'b'; raised 'r' and superscript 's'
    // shift by the same 10 dots so their rise above 'a' stays identical to the baseline layout.
    assert_eq!(find(&moved, 'a').2 - find(&moved, 'b').2, -10);
    assert_eq!(
        find(&moved, 'r').2 - find(&moved, 'a').2,
        find(&still, 'r').2 - find(&still, 'a').2,
    );
    assert_eq!(
        find(&moved, 's').2 - find(&moved, 'a').2,
        find(&still, 's').2 - find(&still, 'a').2,
    );
}

#[test]
fn aligns_exact_lines_at_center_and_top_with_and_without_space_for_ul() {
    // 20 pt exact line with 12 pt ('a', win_top 9.6 pt, descent 2.4 pt, middle 3.6 pt = 15 dots)
    // and 20 pt ('b', win_top 16 pt, descent 4 pt, middle 6 pt = 25 dots), followed by a
    // reference paragraph ('r').
    let exact = r#"w:line="400" w:lineRule="exact""#;
    let body = paragraph("center", exact, "", &[("a", 24), ("b", 40)])
        + &paragraph("top", exact, "", &[("c", 24)])
        + &paragraph("baseline", exact, "", &[("r", 24)]);
    let still = lay_out(&body, "", CenteredLine::OnBaseline);
    let moved = lay_out(&body, "", CenteredLine::MiddlesShared);
    let shifts =
        |list: &DisplayList| ['a', 'b', 'c', 'r'].map(|ch| find(list, ch).2 - find(&still, ch).2);
    // Without spaceForUL: center shifts down by (win_top - descent)/2 (3.6 pt and 6 pt), top
    // shifts down by win_top (9.6 pt), and the following line keeps its place.
    assert_eq!(shifts(&moved), [dots(36), dots(60), dots(96), 0]);
    // With spaceForUL: the 20 pt exact line's alignment box rises 3/5 * 20 = 12 pt above the
    // baseline, so center moves up by 6 pt (-2.4 pt for 12 pt, 0 pt for 20 pt) and top moves up
    // by 12 pt (-2.4 pt for 12 pt).
    let with_ul = lay_out_with_space_for_ul(&body);
    assert_eq!(shifts(&with_ul), [-dots(24), 0, -dots(24), 0]);
}

fn lay_out_with_space_for_ul(body: &str) -> DisplayList {
    lay_out_with_fonts(&crate::layout::testing::Fake, body, true, |p| {
        p.with_variant(CenteredLine::MiddlesShared)
    })
}

/// Lays out `body` where the target's centered lines of multiple spacing take the variant
/// `variant`.
fn lay_out_multiple(body: &str, variant: CenteredMultiple) -> DisplayList {
    let numbering = format!(r#"<w:numbering xmlns:w="{W}"></w:numbering>"#);
    lay_out_with_numbering_as(body, &numbering, variant)
}

const MULTIPLE: &str = r#"w:line="360" w:lineRule="auto""#;

#[test]
fn the_base_profile_keeps_a_centered_line_of_multiple_spacing_on_its_baseline() {
    assert_eq!(on_base().1.centered_multiple, CenteredMultiple::OnBaseline);
}

#[test]
fn rounds_the_middle_of_a_centered_line_of_multiple_spacing() {
    let body = paragraph("center", MULTIPLE, "", &[("a", 20)]);
    let still = lay_out_multiple(&body, CenteredMultiple::OnBaseline);
    let moved = lay_out_multiple(&body, CenteredMultiple::MiddleRounded);
    // A 10 pt line at 1.5 lines without space before, on the test device's dots of 0.24 pt:
    // the win top 33 1/3 dots, the descent 8 1/3 and the height 62.5. The middle lies 12.5
    // dots above the baseline, so it goes the larger of round(33 1/3 - 12.5) = 21 and
    // round(62.5) - round(20 5/6) - round(20 5/6) = 21 below the box's top. The pixel line at
    // 42 pels is 34 above and 8 below the baseline, so the baseline lies 13 below the middle:
    // 34 below the top, where the box puts it at 33.
    let dot = crate::grid::base_device().dots(1).units();
    assert_eq!(baseline(&moved, 'a') - baseline(&still, 'a'), dot);
}

#[test]
fn leaves_other_alignments_and_two_faces_to_the_box() {
    for body in [
        paragraph("top", MULTIPLE, "", &[("a", 22)]),
        paragraph("center", MULTIPLE, "", &[("a", 22), ("b", 40)]),
    ] {
        let still = lay_out_multiple(&body, CenteredMultiple::OnBaseline);
        let moved = lay_out_multiple(&body, CenteredMultiple::MiddleRounded);
        assert_eq!(baseline(&moved, 'a'), baseline(&still, 'a'), "{body}");
    }
}

/// Wraps `Fake` with explicit `VDMX` pixel heights `(ascent, -descent)` that differ from the
/// font's `OS/2` win metrics (`0.8 * pels` and `0.2 * pels`).
struct VdmxFake {
    ascent: i16,
    descent: i16,
}

impl crate::Fonts for VdmxFake {
    fn face(
        &self,
        family: &crate::FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        crate::layout::testing::Fake.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        crate::layout::testing::Fake.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        crate::layout::testing::Fake.advance(font, glyph)
    }

    fn device_heights(&self, _font: f_office_fonts::FontId, _pels: u16) -> Option<(i16, i16)> {
        Some((self.ascent, -self.descent))
    }
}

fn lay_out_with_fonts(
    fonts: &dyn crate::Fonts,
    body: &str,
    space_for_ul: bool,
    with_variants: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
) -> DisplayList {
    use crate::body::Body;
    use crate::layout::testing::{base_context, on_base_with, parse, sections_of};
    use crate::layout::{Context, Layout, Stories};
    use crate::reader::PartReader;
    use crate::styles::{FontTable, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};

    let (device, quirks) = on_base_with(with_variants);
    let ul = if space_for_ul { "<w:spaceForUL/>" } else { "" };
    let settings_xml =
        format!(r#"<w:settings xmlns:w="{W}"><w:compat>{ul}</w:compat></w:settings>"#);
    let settings_doc = parse(&settings_xml);
    let settings = Settings::read(
        &mut PartReader::new(&settings_doc),
        settings_doc.root().unwrap(),
    );
    let doc = parse(&format!(r#"<w:body xmlns:w="{W}">{body}</w:body>"#));
    let body = Body::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        (
            crate::reader::settings::ReaderSettings::of(&quirks),
            settings.mode_rules,
        ),
    );
    let styles = Styles::default();
    let context = Context {
        device,
        quirks,
        ..base_context(&styles, &settings)
    };
    let stories = context.for_stories();
    let sections = sections_of(&body, &Stories::default());
    let (theme, table, shaper) = (
        Theme::default(),
        FontTable::default(),
        ShaperSettings::base(),
    );
    Layout::new(
        (&context, &stories),
        &sections,
        Shaper::new(fonts, &theme, &table, &shaper),
    )
    .run_with_wraps(&body)
    .list
}

#[test]
fn uses_vdmx_pixel_heights_for_exact_single_and_at_least_centered_lines() {
    // At 12 pt on the 300 dpi test device (50 pels), Fake has win_top = 40 dots and
    // win_descent = 10 dots (middle 15 dots). Give VDMX ascent = 34 and descent = 10
    // (ceil((34 - 10)/2) = 12 dots): 3 dots higher on center, 6 dots higher on exact top.
    let vdmx = VdmxFake {
        ascent: 34,
        descent: 10,
    };
    let dot = crate::grid::base_device().dots(1).units();
    let exact = r#"w:line="400" w:lineRule="exact""#;
    let at_least_zero = r#"w:line="0" w:lineRule="atLeast""#;
    let at_least_tall = r#"w:line="600" w:lineRule="atLeast""#;

    let body = paragraph("center", exact, "", &[("a", 24)])
        + &paragraph("top", exact, "", &[("b", 24)])
        + &paragraph("center", SINGLE, "", &[("c", 24)])
        + &paragraph("center", at_least_zero, "", &[("d", 24)])
        + &paragraph("center", at_least_tall, "", &[("e", 24)]);

    let fake_list = lay_out_with_fonts(&crate::layout::testing::Fake, &body, true, |p| {
        p.with_variant(CenteredLine::MiddlesShared)
            .with_variant(CenteredMultiple::MiddleRounded)
    });
    let vdmx_list = lay_out_with_fonts(&vdmx, &body, true, |p| {
        p.with_variant(CenteredLine::MiddlesShared)
            .with_variant(CenteredMultiple::MiddleRounded)
    });

    assert_eq!(
        baseline(&vdmx_list, 'a') - baseline(&fake_list, 'a'),
        -3 * dot
    );
    assert_eq!(
        baseline(&vdmx_list, 'b') - baseline(&fake_list, 'b'),
        -6 * dot
    );
    assert_eq!(
        baseline(&vdmx_list, 'c') - baseline(&fake_list, 'c'),
        -3 * dot
    );
    assert_eq!(
        baseline(&vdmx_list, 'd') - baseline(&fake_list, 'd'),
        -3 * dot
    );
    assert_eq!(
        baseline(&vdmx_list, 'e') - baseline(&fake_list, 'e'),
        -3 * dot
    );
}

#[test]
fn math_baseline_runs_stay_locked_to_fractions_under_text_alignment() {
    use crate::ns::M;
    let frac = format!(
        r#"<m:oMath xmlns:m="{M}"><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>-</m:t></m:r><m:f><m:num><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>1</m:t></m:r></m:num><m:den><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>2</m:t></m:r></m:den></m:f></m:oMath>"#
    );
    let flat = format!(
        r#"<m:oMath xmlns:m="{M}"><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>x</m:t></m:r></m:oMath>"#
    );
    let para = |align: &str, inner: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {SINGLE}/><w:textAlignment w:val="{align}"/></w:pPr>{inner}</w:p>"#
        )
    };
    let text_prefix = r#"<w:r><w:rPr><w:sz w:val="16"/></w:rPr><w:t>T</w:t></w:r>"#;
    let tall_prefix = r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>B</w:t></w:r>"#;

    let base_list = lay_out(
        &para("baseline", &format!("{text_prefix}{frac}")),
        "",
        CenteredLine::MiddlesShared,
    );
    let top_list = lay_out(
        &para("top", &format!("{text_prefix}{frac}")),
        "",
        CenteredLine::MiddlesShared,
    );
    // Minus sign stays locked to the fraction baseline while plain text shifts up under top.
    assert_eq!(
        (
            baseline(&top_list, '\u{2212}') - baseline(&top_list, '1'),
            baseline(&top_list, 'T') < baseline(&base_list, 'T'),
        ),
        (
            baseline(&base_list, '\u{2212}') - baseline(&base_list, '1'),
            true,
        )
    );

    // Flat inline math without structures still aligns to taller text on the line.
    let flat_base = lay_out(
        &para("baseline", &format!("{tall_prefix}{flat}")),
        "",
        CenteredLine::MiddlesShared,
    );
    let flat_top = lay_out(
        &para("top", &format!("{tall_prefix}{flat}")),
        "",
        CenteredLine::MiddlesShared,
    );
    assert!(baseline(&flat_top, 'x') < baseline(&flat_base, 'x'));
}

/// Two non-VDMX faces with mismatched win-box vs line-box heights: `"TallWin"` (higher win top
/// and taller win line, zero extra room) and `"EastAsian"` (lower win top and shorter win line,
/// but `east_asian = true` so its unaligned single line is taller than `"TallWin"`).
struct MixedMetricFonts;

impl crate::Fonts for MixedMetricFonts {
    fn face(
        &self,
        family: &crate::FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        let mut chosen = crate::layout::testing::Fake.face(family, bold, italic)?;
        if family.as_str().eq_ignore_ascii_case("TallWin") {
            chosen.font = f_office_fonts::FontId::from_index(10);
            chosen.metrics.units_per_em = 2048;
            chosen.metrics.hhea_ascender = 1950;
            chosen.metrics.hhea_descender = -550;
            chosen.metrics.hhea_line_gap = 0;
            chosen.metrics.script_top = 1950;
            chosen.metrics.line_top = 1950;
            chosen.metrics.descent = 550;
            chosen.metrics.east_asian = false;
        } else if family.as_str().eq_ignore_ascii_case("EastAsian") {
            chosen.font = f_office_fonts::FontId::from_index(11);
            chosen.metrics.units_per_em = 256;
            chosen.metrics.hhea_ascender = 220;
            chosen.metrics.hhea_descender = -36;
            chosen.metrics.hhea_line_gap = 0;
            chosen.metrics.script_top = 220;
            chosen.metrics.line_top = 220;
            chosen.metrics.descent = 36;
            chosen.metrics.east_asian = true;
        }
        Some(chosen)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        crate::layout::testing::Fake.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        crate::layout::testing::Fake.advance(font, glyph)
    }
}

fn render_mixed_metrics(align: &str, spacing: &str) -> DisplayList {
    let run = |face: &str, half_pt: u32, text: &str| {
        format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/><w:sz w:val="{half_pt}"/></w:rPr><w:t>{text}</w:t></w:r>"#
        )
    };
    let doc = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {spacing}/><w:textAlignment w:val="{align}"/></w:pPr>{}{}</w:p>"#,
        run("EastAsian", 48, "e"),
        run("TallWin", 48, "t"),
    ) + &format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {SINGLE}/></w:pPr>{}</w:p>"#,
        run("TallWin", 20, "r"),
    );
    lay_out_with_fonts(&MixedMetricFonts, &doc, false, |p| {
        p.with_variant(CenteredLine::MiddlesShared)
    })
}

fn check_mixed_spacing(spacing: &str, dot: i64) -> i64 {
    let base = render_mixed_metrics("baseline", spacing);
    let top = render_mixed_metrics("top", spacing);
    let center = render_mixed_metrics("center", spacing);
    let bottom = render_mixed_metrics("bottom", spacing);
    let top_dh = baseline(&top, 'r') - baseline(&base, 'r');
    assert_eq!(
        (
            baseline(&top, 't') > baseline(&base, 't'),
            top_dh > 0,
            baseline(&center, 't') < baseline(&base, 't'),
            baseline(&bottom, 't') < baseline(&base, 't'),
            baseline(&bottom, 't') <= baseline(&center, 't'),
            (baseline(&center, 'r') - baseline(&base, 'r')).abs() <= dot,
            (baseline(&bottom, 'r') - baseline(&base, 'r')).abs() <= dot,
        ),
        (true, true, true, true, true, true, true),
        "{spacing}"
    );
    top_dh
}

#[test]
fn aligned_ascent_and_descent_deltas_apply_once_unscaled_across_spacings() {
    let dot = crate::grid::base_device().dots(1).units();
    let deltas = [
        r#"w:line="240" w:lineRule="auto""#,
        r#"w:line="259" w:lineRule="auto""#,
        r#"w:line="360" w:lineRule="auto""#,
        r#"w:line="480" w:lineRule="auto""#,
    ]
    .map(|spacing| check_mixed_spacing(spacing, dot));
    assert!(
        (deltas[3] - deltas[0]).abs() <= dot,
        "expected unscaled top height delta: single={}, double={}",
        deltas[0],
        deltas[3]
    );
}

#[test]
fn aligned_descent_growth_shifts_at_least_baseline() {
    let at_least = r#"w:line="720" w:lineRule="atLeast""#;
    let base = render_mixed_metrics("baseline", at_least);
    let bottom = render_mixed_metrics("bottom", at_least);
    assert!(baseline(&bottom, 't') < baseline(&base, 't'));
    assert_eq!(baseline(&bottom, 'r'), baseline(&base, 'r'));
}

#[test]
fn exact_centered_non_vdmx_uses_whole_pixel_heights() {
    // MixedMetricFonts' EastAsian has no VDMX table (upem = 256, line_top = 220, descent = 36).
    // At 15 pt on the 300 dpi test device (63 pels):
    //   whole_pixel_heights -> Ra = round(63 * 220 / 256) = 54, Rd = round(63 * 36 / 256) = 9,
    //   K = ceil((54 - 9) / 2) = 23 dots.
    // An unrounded fallback (win_top - win_descent) / 2 = 5.390625 pt = 22.46 dots would snap
    // to 22 dots instead (1 dot too high).
    let exact = r#"w:line="400" w:lineRule="exact""#;
    let run = r#"<w:r><w:rPr><w:rFonts w:ascii="EastAsian" w:hAnsi="EastAsian" w:eastAsia="EastAsian"/><w:sz w:val="30"/></w:rPr><w:t>e</w:t></w:r>"#;
    let para = |align: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {exact}/><w:textAlignment w:val="{align}"/></w:pPr>{run}</w:p>"#
        )
    };
    let device = crate::grid::base_device();
    for space_for_ul in [false, true] {
        let auto = lay_out_with_fonts(&MixedMetricFonts, &para("auto"), space_for_ul, |p| {
            p.with_variant(CenteredLine::MiddlesShared)
        });
        let center = lay_out_with_fonts(&MixedMetricFonts, &para("center"), space_for_ul, |p| {
            p.with_variant(CenteredLine::MiddlesShared)
        });
        // 3/5 of 400 twips = 240 twips exact.
        let exact_top = if space_for_ul {
            Length::from_twips(240).unwrap()
        } else {
            Length::ZERO
        };
        let expected_shift = device.snap(exact_top.div_round(2) - exact_top) + device.dots(23);
        assert_eq!(
            baseline(&center, 'e') - baseline(&auto, 'e'),
            expected_shift.units(),
            "space_for_ul={space_for_ul}"
        );
    }
}

#[test]
fn grid_centered_line_rounds_ascent_and_descent_inside_eff_whole() {
    use crate::body::Body;
    use crate::layout::testing::{base_context, parse, sections_of};
    use crate::layout::{Context, Layout, Stories};
    use crate::profile::{Profile, Target};
    use crate::reader::PartReader;
    use crate::styles::{FontTable, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};

    // EastAsian (upem = 256, line_top = 220, descent = 36, east_asian = true) at 10.5 pt
    // (sz = 21) on a 600 dpi document grid (linePitch = 312 -> 130 dots, 315 -> 131 dots).
    // At 88 pels: Ra = 76, Rd = 12, K = ceil((76 - 12) / 2) = 32 dots.
    // Rounding above = snap(ascent - M) and below = snap(face.half) inside eff_whole places the
    // centered baseline 1 dot higher than snap(size.baseline - M) + K on pitch 312.
    let profile = Profile::of(Target::default()).unwrap();
    let device = profile.device();
    let quirks = profile.quirks();
    let settings_doc = parse(&format!(r#"<w:settings xmlns:w="{W}"/>"#));
    let settings = Settings::read(
        &mut PartReader::new(&settings_doc),
        settings_doc.root().unwrap(),
    );
    let styles = Styles::default();
    let context = Context {
        device,
        quirks,
        ..base_context(&styles, &settings)
    };
    let stories = context.for_stories();
    let (theme, table, shaper) = (
        Theme::default(),
        FontTable::default(),
        ShaperSettings::base(),
    );
    let render = |pitch: u32, align: &str| {
        let body_xml = format!(
            r#"<w:body xmlns:w="{W}">
                <w:p><w:pPr><w:spacing w:before="0" w:after="0" {SINGLE}/><w:textAlignment w:val="{align}"/></w:pPr>
                <w:r><w:rPr><w:rFonts w:ascii="EastAsian" w:hAnsi="EastAsian" w:eastAsia="EastAsian"/><w:sz w:val="21"/></w:rPr><w:t>e</w:t></w:r></w:p>
                <w:sectPr><w:docGrid w:type="lines" w:linePitch="{pitch}"/></w:sectPr>
            </w:body>"#
        );
        let doc = parse(&body_xml);
        let body = Body::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            (
                crate::reader::settings::ReaderSettings::of(&quirks),
                settings.mode_rules,
            ),
        );
        let sections = sections_of(&body, &Stories::default());
        Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&MixedMetricFonts, &theme, &table, &shaper),
        )
        .run_with_wraps(&body)
        .list
    };

    // EastAsian has opposite (above + below) parity under baseline vs centered rounding:
    //   auto:   above = 87, below = 12 (sum 99 -> added 31/32 -> +16 on both 130 and 131 dots)
    //   center: above = 56, below = 44 (sum 100 -> added 30/31 -> +15 on 130, +16 on 131 dots)
    // So pitch 312 (130 dots) gives delta 0 (fixing the +1 dot double-rounding shift), while
    // pitch 315 (131 dots) rounds the odd added room up by 1 dot (+dot).
    let dot = device.dots(1).units();
    assert_eq!(
        baseline(&render(312, "center"), 'e') - baseline(&render(312, "auto"), 'e'),
        0,
        "pitch 312 (even 130 dots)"
    );
    assert_eq!(
        baseline(&render(315, "center"), 'e') - baseline(&render(315, "auto"), 'e'),
        dot,
        "pitch 315 (odd 131 dots)"
    );
}

/// A centered line of 1.5 lines in the face `face` with the runs `runs` of (text, size in half
/// points), where the page rounds the middle that the runs share.
fn centered_multiple(face: &str, runs: &[(&str, u32)]) -> DisplayList {
    let runs = runs.iter().fold(String::new(), |runs, (text, size)| {
        runs + &format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/><w:sz w:val="{size}"/></w:rPr><w:t>{text}</w:t></w:r>"#
        )
    });
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {MULTIPLE}/><w:textAlignment w:val="center"/></w:pPr>{runs}</w:p>"#
    );
    lay_out_with_fonts(&MixedMetricFonts, &body, false, |profile| {
        profile
            .with_variant(CenteredLine::MiddlesShared)
            .with_variant(CenteredMultiple::MiddleRounded)
    })
}

#[test]
fn sizes_of_a_face_without_vdmx_lie_whole_pixel_heights_apart() {
    // At 24 pt the em is 100 dots of the test device: 86 above the baseline and 14 below, so the
    // middle lies 36 dots above it. At 13 pt it is 54 dots, 46 and 8, and the middle lies 19 above.
    let device = crate::grid::base_device();
    for (tall, small, apart) in [(48, 26, 17), (48, 31, 12), (30, 20, 8)] {
        let line = centered_multiple("EastAsian", &[("s", small), ("e", tall)]);
        assert_eq!(
            baseline(&line, 'e') - baseline(&line, 's'),
            device.dots(apart).units(),
            "{small} beside {tall}"
        );
    }
}

#[test]
fn a_smaller_run_leaves_the_tallest_where_it_lies_alone() {
    for size in [20, 22, 24, 30, 40, 48] {
        let alone = centered_multiple("EastAsian", &[("e", size)]);
        let mixed = centered_multiple("EastAsian", &[("s", 14), ("e", size)]);
        assert_eq!(baseline(&mixed, 'e'), baseline(&alone, 'e'), "{size}");
    }
}

/// The two rows of a run of two lines in one are raised and lowered, so their win lines do not
/// tell where the middle of a line of text lies.
#[test]
fn the_page_rounds_no_middle_beside_two_lines_in_one() {
    use crate::quirks::CombineLayout;
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {MULTIPLE}/><w:textAlignment w:val="center"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="EastAsian" w:hAnsi="EastAsian" w:eastAsia="EastAsian"/><w:sz w:val="32"/></w:rPr><w:t>e</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="EastAsian" w:hAnsi="EastAsian" w:eastAsia="EastAsian"/><w:sz w:val="56"/><w:eastAsianLayout w:id="1" w:combine="1"/></w:rPr><w:t>一二三四</w:t></w:r></w:p>"#
    );
    let [kept, rounded] = [
        CenteredMultiple::OnBaseline,
        CenteredMultiple::MiddleRounded,
    ]
    .map(|multiple| {
        lay_out_with_fonts(&MixedMetricFonts, &body, false, |profile| {
            profile
                .with_variant(CenteredLine::MiddlesShared)
                .with_variant(CombineLayout::Stacked)
                .with_variant(multiple)
        })
    });
    assert_eq!(baseline(&rounded, 'e'), baseline(&kept, 'e'));
}

/// The baseline of the first glyph of `ch` in `list`, in half-EMUs.
fn baseline(list: &DisplayList, ch: char) -> i64 {
    list.pages()
        .iter()
        .flat_map(f_office_paint::Page::painted)
        .filter_map(|item| match item {
            f_office_paint::Painted::Glyphs(run) => Some(run),
            _ => None,
        })
        .flat_map(|run| {
            run.glyphs
                .iter()
                .filter(|glyph| {
                    run.glyph_text(glyph)
                        .is_some_and(|text| text.starts_with(ch))
                })
                .map(|glyph| glyph.y.units())
        })
        .next()
        .unwrap()
}
