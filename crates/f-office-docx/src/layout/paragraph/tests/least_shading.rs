//! Where the fill of a shaded paragraph of at-least spacing starts, as Word for Mac and Word for
//! Windows start it.

use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{NORMAL, lay_out, rects, table};

/// The properties of a clear shading with the fill `fill`.
fn shading(fill: &str) -> String {
    format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#)
}

/// A paragraph of the line height `line` in twips by the rule `rule` and the properties `ppr`.
fn spaced(rule: &str, line: i64, ppr: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{ppr}<w:spacing w:line="{line}" w:lineRule="{rule}"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#
    )
}

/// The tops and bottoms of the fills on the page `page` of `body`, in whole points below the
/// body's top. Fills that touch count as one, and thin lines count as none.
fn fills(body: &str, page: usize) -> Vec<(i64, i64)> {
    let points = |dots: i64| f_office_units::div_round(dots * DOT, Length::UNITS_PER_POINT) - 72;
    let mut spans: Vec<(i64, i64)> = rects(&lay_out(body, NORMAL, Some(15)), page)
        .into_iter()
        .filter(|&(_, _, width, height)| width > 20 && height > 20)
        .map(|(_, y, _, height)| (points(y), points(y + height)))
        .collect();
    spans.sort_unstable();
    spans.dedup_by(|next, last| {
        let meets = next.0 <= last.1;
        if meets {
            last.1 = last.1.max(next.1);
        }
        meets
    });
    spans
}

// A line of the fake font takes 10 pt, so a line of at least 30 pt has 20 pt above its text.

#[test]
fn starts_a_fill_at_the_single_line_of_a_line_that_at_least_spacing_makes_taller() {
    let fill = shading("FFE699");
    for (rule, line, span) in [
        ("atLeast", 600, (20, 30)),
        ("atLeast", 300, (5, 15)),
        ("atLeast", 160, (0, 10)),
        ("exact", 600, (0, 30)),
        ("auto", 720, (0, 30)),
    ] {
        assert_eq!(
            fills(&spaced(rule, line, &fill), 0),
            [span],
            "{rule} {line}"
        );
    }
    let cell = spaced("atLeast", 600, &fill);
    assert_eq!(fills(&table("", &[5000], &[("", &[&cell])]), 0), [(20, 30)]);
}

#[test]
fn goes_on_the_fill_above_only_in_one_border_group_and_on_its_page() {
    let fill = shading("FFE699");
    let first = spaced("atLeast", 600, &fill);
    let after = |ppr: &str| first.clone() + &spaced("atLeast", 600, ppr);
    // The color makes no difference, but other borders do.
    assert_eq!(fills(&after(&fill), 0), [(20, 60)]);
    assert_eq!(fills(&after(&shading("99CCFF")), 0), [(20, 60)]);
    let bordered = format!(
        r#"<w:pBdr><w:left w:val="single" w:sz="8" w:space="4" w:color="FF0000"/></w:pBdr>{fill}"#
    );
    assert_eq!(fills(&after(&bordered), 0), [(20, 30), (50, 60)]);
    let on_new_page = after(&format!("<w:pageBreakBefore/>{fill}"));
    assert_eq!(fills(&on_new_page, 0), [(20, 30)]);
    assert_eq!(fills(&on_new_page, 1), [(20, 30)]);
    let unfilled = spaced("atLeast", 600, "") + &first;
    assert_eq!(fills(&unfilled, 0), [(50, 60)]);
}

#[test]
fn starts_a_new_fill_at_the_single_line_after_a_keep_next_page_break() {
    let fill = shading("FFE699");
    let first = spaced("atLeast", 600, &fill);
    let keep_break = format!(
        "{}{first}{}{first}",
        spaced("atLeast", 600, "").repeat(20),
        spaced("atLeast", 600, &format!("<w:keepNext/>{fill}")),
    );
    assert_eq!(fills(&keep_break, 0), [(620, 630)]);
    assert_eq!(fills(&keep_break, 1), [(20, 60)]);
}
