//! The first line of a page under `w:suppressTopSpacing`. The moves are those of Word for
//! Windows and Word for Mac, in hundredths of a point.

use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{find, on_base_with, pass_with_settings};
use crate::styles::CompatFlag;

/// A paragraph of the line height `line` in twips by the rule `rule`, with the further paragraph
/// properties `ppr`, of the lines `lines`.
fn spaced(rule: &str, line: i64, ppr: &str, lines: &[&str]) -> String {
    let text = lines.join("</w:t><w:br/><w:t>");
    format!(
        r#"<w:p><w:pPr>{ppr}<w:spacing w:line="{line}" w:lineRule="{rule}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// The page of the character `ch` of `body` without the option and with it, and how far up the
/// option moves it, in hundredths of a point rounded to device dots.
fn moved(body: &str, ch: char) -> ((usize, usize), i64) {
    let place = |flag: CompatFlag| {
        let pass = pass_with_settings(
            body,
            Some(15),
            &|settings| settings.suppress_top_spacing = flag,
            on_base_with(Clone::clone),
        );
        find(&pass.list, ch)
    };
    let (off, on) = (place(CompatFlag::Off), place(CompatFlag::On));
    ((off.0, on.0), off.2 - on.2)
}

/// Whether a move of `dots` device dots is `hundredths` of a point to within one dot.
fn is_points(dots: i64, hundredths: i64) -> bool {
    let wanted = hundredths * Length::UNITS_PER_POINT / 100;
    (dots * DOT - wanted).abs() <= DOT
}

#[test]
fn moves_the_first_line_up_to_the_room_of_a_line_of_12_points() {
    for (rule, line, wanted) in [
        ("atLeast", 160, 0),
        ("atLeast", 220, 140),
        ("atLeast", 300, 540),
        ("atLeast", 600, 2040),
        ("exact", 180, 0),
        ("exact", 240, 0),
        ("exact", 300, 240),
        ("exact", 600, 1440),
        ("auto", 720, 0),
    ] {
        let body = spaced(rule, line, "", &["a", "b"]) + &spaced(rule, line, "", &["c"]);
        for ch in ['a', 'b', 'c'] {
            let (_, dots) = moved(&body, ch);
            assert!(is_points(dots, wanted), "{rule} {line} {ch}: {dots} dots");
        }
    }
}

#[test]
fn moves_the_first_line_of_every_page_below_its_space_before() {
    let body = spaced("atLeast", 600, "", &["a"])
        + &spaced("atLeast", 600, "<w:pageBreakBefore/>", &["b"])
        + r#"<w:p><w:pPr><w:pageBreakBefore/><w:spacing w:before="400" w:line="600" w:lineRule="atLeast"/></w:pPr><w:r><w:t>c</w:t></w:r></w:p>"#
        + r#"<w:p><w:pPr><w:spacing w:line="600" w:lineRule="atLeast"/></w:pPr><w:r><w:br w:type="page"/><w:t>d</w:t></w:r></w:p>"#;
    for (page, ch) in ['a', 'b', 'c', 'd'].into_iter().enumerate() {
        let (pages, dots) = moved(&body, ch);
        assert_eq!(pages, (page, page), "{ch}");
        assert!(is_points(dots, 2040), "{ch}: {dots} dots");
    }
}

#[test]
fn keeps_the_space_above_boxed_paragraphs_and_table_cells() {
    let border = |side: &str| {
        format!(
            r#"<w:pBdr><w:{side} w:val="single" w:sz="8" w:space="4" w:color="FF0000"/></w:pBdr>"#
        )
    };
    let fill = |color: &str| format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{color}"/>"#);
    for (ppr, wanted) in [
        (border("top"), 0),
        (border("left"), 0),
        (border("right"), 0),
        (fill("FFE699"), 0),
        (border("bottom"), 2040),
        (border("between"), 2040),
        (fill("auto"), 2040),
    ] {
        let (_, dots) = moved(&spaced("atLeast", 600, &ppr, &["a", "b"]), 'a');
        assert!(is_points(dots, wanted), "{ppr}: {dots} dots");
    }
    let cell = spaced("atLeast", 600, "", &["a"]);
    let table = crate::layout::testing::table("", &[5000], &[("", &[&cell])]);
    let body = table + &spaced("atLeast", 600, "", &["b"]);
    assert_eq!(moved(&body, 'a').1, 0);
    assert_eq!(moved(&body, 'b').1, 0);
}

#[test]
fn keeps_a_display_equation_at_the_top_and_moves_a_line_with_an_equation() {
    let equation = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath>"#;
    let body = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="600" w:lineRule="exact"/></w:pPr>{text}{equation}</w:p>"#
        ) + &spaced("exact", 600, "", &["b"])
    };
    assert_eq!(moved(&body(""), 'b').1, 0);
    let (_, dots) = moved(&body("<w:r><w:t>a</w:t></w:r>"), 'b');
    assert!(is_points(dots, 1440), "{dots} dots");
}

#[test]
fn fits_another_line_on_the_page_in_the_room_that_the_first_line_leaves() {
    // the page holds 640 pt of lines: 25 lines of 25 pt leave 15 pt, and the first line gives
    // back 15.4 pt.
    let lines: String = ('A'..='Z')
        .map(|ch| spaced("atLeast", 500, "", &[&ch.to_string()]))
        .collect();
    assert_eq!(moved(&lines, 'Y').0, (0, 0));
    assert_eq!(moved(&lines, 'Z').0, (1, 0));
}
