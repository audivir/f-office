//! The dot from which a left-aligned table draws its vertical lines: the lines of a table with
//! cell spacing (`SpacedLineOrigin`) and the dot of a table nested in a cell
//! (`NestedEdgeHalves`).

use super::rects_600;
use crate::layout::testing::{NORMAL, p, pass_with, table, target_at};
use crate::numbering::Numbering;
use crate::quirks::{NestedEdgeHalves, SpacedLineOrigin, TableEdgeHalves, TableLines};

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
