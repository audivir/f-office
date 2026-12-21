//! The dot from which a left-aligned table draws its vertical lines: the lines of a table with
//! cell spacing (`SpacedLineOrigin`), the dot of a table nested in a cell (`NestedEdgeHalves`)
//! and the dots of a right-to-left table nested in a cell (`NestedRightToLeftLineDots`).

use super::rects_600;
use crate::layout::testing::{NORMAL, p, pass_with, table, target_at};
use crate::numbering::Numbering;
use crate::quirks::{
    NestedEdgeHalves, NestedRightToLeftLineDots, RightToLeftEdge, SpacedLineOrigin,
    TableEdgeHalves, TableLines,
};

/// A single line of `eighths` eighths of a point.
fn line(eighths: u32) -> String {
    format!(r#"w:val="single" w:sz="{eighths}""#)
}

/// The borders of a table whose every line is single and one point wide.
fn borders() -> String {
    let one = line(8);
    format!(
        "<w:tblBorders><w:top {one}/><w:left {one}/><w:bottom {one}/><w:right {one}/><w:insideH {one}/><w:insideV {one}/></w:tblBorders>"
    )
}

/// The vertical lines of the first page of `body` in mode 15 at 600 dots per inch, with
/// Word for Windows' lines of a left-aligned table and the variants `origin` and `halves`: the
/// left edge and the width of each, in dots, from the left.
fn vertical_lines(
    body: &str,
    origin: SpacedLineOrigin,
    halves: NestedEdgeHalves,
) -> Vec<(i64, i64)> {
    let target = target_at(600, |configuration| {
        configuration
            .with_variant(TableLines::RoundsCenters)
            .with_variant(TableEdgeHalves::FixedPoint)
            .with_variant(origin)
            .with_variant(halves)
    });
    let list = pass_with(body, (NORMAL, Some(15)), None, Numbering::default(), target).list;
    let mut lines: Vec<(i64, i64)> = (rects_600(&list).iter())
        .filter(|rect| rect.3 > 4 * rect.2)
        .map(|rect| (rect.0, rect.2))
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// The end of a body whose page has a left margin of `left` twips.
fn section(left: u32) -> String {
    format!(
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="{left}"/></w:sectPr>"#
    )
}

/// A table with a cell spacing of 40 twips and two columns, on a page with a left margin of
/// `left` twips.
fn spaced(left: u32) -> String {
    let props = format!(r#"<w:tblCellSpacing w:w="40" w:type="dxa"/>{}"#, borders());
    table(&props, &[2000, 3000], &[("", &[&p("a"), &p("b")])]) + &section(left)
}

/// Each line of `lines` moved right by `dots`.
fn moved(lines: &[(i64, i64)], dots: i64) -> Vec<(i64, i64)> {
    lines
        .iter()
        .map(|&(left, width)| (left + dots, width))
        .collect()
}

#[test]
fn draws_the_lines_of_a_spaced_table_from_its_line_dot_where_the_quirk_says() {
    let lines = |left, origin| vertical_lines(&spaced(left), origin, NestedEdgeHalves::HalfDown);
    // A left margin of 1,446 twips is exactly half a dot, 602.5; its fixed-point length lies
    // above the half, so the table's line dot is 603. A margin of 1,452 twips is dot 605. From
    // its line dot every line of the table, the outline and the cells' boxes too, lies as the
    // lines of the table 2 dots to its right.
    let half = lines(1446, SpacedLineOrigin::LineDot);
    let whole = lines(1452, SpacedLineOrigin::LineDot);
    assert_eq!(moved(&half, 2), whole);
    assert_eq!(lines(1452, SpacedLineOrigin::ExactEdge), whole);
    // From the exact edge the outline and the boxes lie half a dot further right than the
    // lines between the cells, and some of them take another dot.
    assert_ne!(moved(&lines(1446, SpacedLineOrigin::ExactEdge), 2), whole);
}

/// A table of one cell of 6,000 twips without lines, whose left margin is `margin` twips and
/// that holds a table of two columns of 2,000 twips, on a page with a left margin of 1,440
/// twips.
fn nested(margin: u32) -> String {
    let inner = table(&borders(), &[2000, 2000], &[("", &[&p("a"), &p("b")])]);
    let props = format!(r#"<w:tblCellMar><w:left w:w="{margin}" w:type="dxa"/></w:tblCellMar>"#);
    let cell = format!("{inner}<w:p/>");
    table(&props, &[6000], &[("", &[cell.as_str()])]) + &section(1440)
}

#[test]
fn draws_a_nested_table_from_the_dot_of_its_cell_s_text_edge_where_the_quirk_says() {
    let lines = |margin, halves| vertical_lines(&nested(margin), SpacedLineOrigin::LineDot, halves);
    // The cell's text edge lies at 1,440 + 102 = 1,542 twips, exactly half a dot, 642.5. Its
    // two parts in fixed-point points, the page column's edge and the margin of 102 twips, lie
    // above the half, so the cell's text starts from dot 643 and the nested table draws its
    // lines from that dot, one dot right of the dot below, 642.
    let below = lines(102, NestedEdgeHalves::HalfDown);
    assert_eq!(below.len(), 3);
    assert_eq!(
        moved(&below, 1),
        lines(102, NestedEdgeHalves::CellTextParts)
    );
    // A margin of 103 twips puts the edge off the half, and both take its nearest dot.
    assert_eq!(
        lines(103, NestedEdgeHalves::HalfDown),
        lines(103, NestedEdgeHalves::CellTextParts)
    );
}

/// A table from the left of one cell of 6,000 twips without lines, on a page with a left margin
/// of 1,440 twips, that holds a right-to-left table at its leading edge with grid columns of
/// 1,300, 1,100 and `last` twips and lines of `far` eighths of a point at its far end, `inside`
/// eighths between cells and 1.5 pt at its leading edge.
fn nested_right_to_left(last: i64, far: u32, inside: u32) -> String {
    let borders = format!(
        "<w:tblBorders><w:top {one}/><w:left {leading}/><w:bottom {one}/><w:right {far}/><w:insideV {inside}/></w:tblBorders>",
        one = line(8),
        leading = line(12),
        far = line(far),
        inside = line(inside),
    );
    let props = format!("<w:bidiVisual/>{borders}");
    let inner = table(
        &props,
        &[1300, 1100, last],
        &[("", &[&p("a"), &p("b"), &p("c")])],
    );
    let cell = format!("{inner}<w:p/>");
    table("", &[6000], &[("", &[cell.as_str()])]) + &section(1440)
}

/// The vertical lines of the first page of `body` in `mode` at 600 dots per inch, with Word for
/// Windows' lines of a left-aligned table and of a right-to-left table's place, and the variant
/// `dots` of a nested right-to-left table's lines: the left edge and the width of each, in dots,
/// from the left.
fn nested_lines(body: &str, mode: u32, dots: NestedRightToLeftLineDots) -> Vec<(i64, i64)> {
    let target = target_at(600, |configuration| {
        configuration
            .with_variant(TableLines::RoundsCenters)
            .with_variant(TableEdgeHalves::FixedPoint)
            .with_variant(SpacedLineOrigin::LineDot)
            .with_variant(NestedEdgeHalves::CellTextParts)
            .with_variant(RightToLeftEdge::LeadingAndInside)
            .with_variant(dots)
    });
    let list = pass_with(
        body,
        (NORMAL, Some(mode)),
        None,
        Numbering::default(),
        target,
    )
    .list;
    let mut lines: Vec<(i64, i64)> = (rects_600(&list).iter())
        .filter(|rect| rect.3 > 2 * rect.2)
        .map(|rect| (rect.0, rect.2))
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

#[test]
fn draws_a_nested_right_to_left_table_from_half_its_line_between_cells_where_the_quirk_says() {
    let lines = |inside, dots| nested_lines(&nested_right_to_left(901, 4, inside), 15, dots);
    // The far grid line lies at 4,016 twips. With lines of 1 pt between cells the origin lies
    // 10 twips left of it, at 4,006 twips, 1,669.17 dots, on dot 1,669, and every center lies
    // on that dot plus its distance from the origin: the far line's 4.17 dots, on dot 1,673,
    // as the nearest dots of the centers from the left put the lines.
    let one = [(1671, 4), (2045, 8), (2503, 8), (3043, 12)];
    assert_eq!(
        lines(8, NestedRightToLeftLineDots::MirroredFromInsideHalf),
        one
    );
    assert_eq!(lines(8, NestedRightToLeftLineDots::AsFromLeft), one);
    // With lines of 3 pt, 25 dots, between cells the origin lies 30 twips left, at 3,986
    // twips, 1,660.83 dots, on dot 1,661. The far line's center lies 12.5 dots from it, on dot
    // 1,674, and the lines between cells 387.92 and 846.25 dots, on dots 2,049 and 2,507, their
    // extra dot on the right: the far line and the lines between cells lie a dot right of the
    // nearest dots of their centers from the left.
    assert_eq!(
        lines(24, NestedRightToLeftLineDots::MirroredFromInsideHalf),
        [(1672, 4), (2037, 25), (2495, 25), (3043, 12)]
    );
    assert_eq!(
        lines(24, NestedRightToLeftLineDots::AsFromLeft),
        [(1671, 4), (2036, 25), (2494, 25), (3043, 12)]
    );
}

#[test]
fn gives_a_nested_right_to_left_line_its_extra_dot_on_the_right_before_mode_15() {
    let lines = |dots| nested_lines(&nested_right_to_left(900, 24, 8), 14, dots);
    // The far line of 3 pt is 25 dots wide, its center on dot 1,629: a table from the left
    // puts its extra dot left of the center, the mirror right of it. The lines of an even width
    // keep their dots.
    let left = lines(NestedRightToLeftLineDots::AsFromLeft);
    assert_eq!(left, [(1616, 25), (2000, 8), (2458, 8), (2998, 12)]);
    assert_eq!(
        lines(NestedRightToLeftLineDots::MirroredFromInsideHalf),
        [(1617, 25), (2000, 8), (2458, 8), (2998, 12)]
    );
}
