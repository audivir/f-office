//! The columns of tables of fixed layout with an explicit width whose spanning cells ask for
//! another width than their columns, and the floor that each column keeps while the columns
//! narrow to the table's width.

use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{find, on_base, p, pass_with, table};
use crate::numbering::Numbering;

/// A cell that holds the paragraph `text` and asks for `twips`, over `span` grid columns.
fn cell(span: usize, twips: i64, text: &str) -> String {
    let merge = if span > 1 {
        format!(r#"<w:gridSpan w:val="{span}"/>"#)
    } else {
        String::new()
    };
    format!(
        r#"<w:tcPr><w:tcW w:w="{twips}" w:type="dxa"/>{merge}</w:tcPr>{}"#,
        p(text)
    )
}

/// The table's properties: an explicit width of `width` twips, the cells' left and right
/// margins of `margin` twips and single lines of `size` eighths of a point on every side, none
/// for 0.
fn props(width: i64, margin: i64, size: i64) -> String {
    sided_props(width, (margin, margin), size)
}

/// As [`props`], with the cells' left and right margins `left` and `right` twips.
fn sided_props(width: i64, (left, right): (i64, i64), size: i64) -> String {
    let lines = if size == 0 {
        String::new()
    } else {
        let edge = |name: &str| format!(r#"<w:{name} w:val="single" w:sz="{size}"/>"#);
        format!(
            "<w:tblBorders>{}{}{}{}{}{}</w:tblBorders>",
            edge("top"),
            edge("left"),
            edge("bottom"),
            edge("right"),
            edge("insideH"),
            edge("insideV")
        )
    };
    format!(
        r#"<w:tblW w:w="{width}" w:type="dxa"/>{lines}<w:tblCellMar><w:left w:w="{left}" w:type="dxa"/><w:right w:w="{right}" w:type="dxa"/></w:tblCellMar>"#
    )
}

/// The x of each letter of `letters` in a pass of `body` in mode 15, from the x of the first.
fn starts(body: &str, letters: &[char]) -> Vec<i64> {
    let pass = pass_with(body, ("", Some(15)), None, Numbering::default(), on_base());
    let xs: Vec<i64> = letters.iter().map(|ch| find(&pass.list, *ch).1).collect();
    xs.iter().map(|x| x - xs[0]).collect()
}

/// Asserts that each of `found` lies within a dot of the twips of `expected`.
fn assert_near(found: &[i64], expected: &[i64]) {
    assert_eq!(found.len(), expected.len());
    for (x, twips) in found.iter().zip(expected) {
        let want = twips * Length::UNITS_PER_TWIP;
        assert!(
            (x - want).abs() <= DOT,
            "{found:?} against {expected:?} twips"
        );
    }
}

#[test]
fn spanning_cell_that_asks_for_more_moves_every_rows_edges() {
    // The grid is as wide as the table. The cell over the first two columns asks for 200 twips
    // more: the second column widens to 1,700, and the columns 1,500, 1,700 and 1,500 narrow to
    // 4,500, each above its floor of 20 twips (no margins, no lines): 1,436, 1,628 and 1,436.
    let rows = [
        cell(2, 3200, "a"),
        cell(1, 1500, "b"),
        cell(1, 1500, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second)],
    );
    assert_near(
        &starts(&body, &['c', 'd', 'e', 'b']),
        &[0, 1436, 3064, 3064],
    );
}

#[test]
fn spanning_cell_that_asks_for_less_keeps_the_grid() {
    let rows = [
        cell(2, 2800, "a"),
        cell(1, 1500, "b"),
        cell(1, 1500, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second)],
    );
    assert_near(
        &starts(&body, &['c', 'd', 'e', 'b']),
        &[0, 1500, 3000, 3000],
    );
}

/// A table of three columns of 200, 200 and 4,100 twips, 4,500 wide, with margins of 108 twips:
/// in the first row a cell over the first two columns that asks for `asks` twips and a single
/// cell, in the second three single cells.
fn narrow_columns_under_a_span(asks: i64) -> String {
    let rows = [
        cell(2, asks, "a"),
        cell(1, 4100, "b"),
        cell(1, 200, "c"),
        cell(1, 200, "d"),
        cell(1, 4100, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    table(
        &props(4500, 108, 0),
        &[200, 200, 4100],
        &[("", &first), ("", &second)],
    )
}

#[test]
fn spanning_cell_counts_a_column_narrower_than_its_floor_as_the_floor() {
    // Each column keeps 236 twips (its two margins of 108, and 20 more): the two columns of 200
    // count as 472. The spanning cell asks for 450, more than their 400 but less than 472, and
    // the grid stays.
    let body = narrow_columns_under_a_span(450);
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 200, 400]);
}

#[test]
fn spanning_cell_widens_by_what_it_asks_beyond_the_floors_of_its_columns() {
    // The spanning cell asks for 600, 128 more than the 472 of its columns' floors: the second
    // column widens to 328, and the columns 200, 328 and 4,100 narrow to 4,500 by what they
    // hold above their floors of 236 (none, 92 and 3,864): 200, 325 and 3,975. Against the
    // columns' own 400 it would widen by 200: 200, 392 and 3,908.
    let body = narrow_columns_under_a_span(600);
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 200, 525]);
}

#[test]
fn columns_start_as_the_widest_single_cell() {
    // The first row asks for 1,300 for the first column, the third row for 1,500: the columns
    // start at 1,500 each. The spanning cell asks for 200 more than its two columns, the second
    // widens to 1,700, and the columns narrow to 4,500: 1,436, 1,628 and 1,436. From the first
    // row's 1,300 the second column would widen to 1,900: 1,245, 1,819 and 1,436.
    let rows = [
        cell(1, 1300, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
        cell(2, 3200, "a"),
        cell(1, 1500, "b"),
        cell(1, 1500, "f"),
        cell(1, 1500, "g"),
        cell(1, 1500, "h"),
    ];
    let first: [&str; 3] = [&rows[0], &rows[1], &rows[2]];
    let second: [&str; 2] = [&rows[3], &rows[4]];
    let third: [&str; 3] = [&rows[5], &rows[6], &rows[7]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second), ("", &third)],
    );
    assert_near(
        &starts(&body, &['c', 'd', 'e', 'b']),
        &[0, 1436, 3064, 3064],
    );
}

#[test]
fn narrowest_spanning_cell_widens_first() {
    // The cell over two columns (second row) widens the second column to 1,900 first; the cell
    // over three (first row) then lacks 400 and widens the third to 1,900. The columns 1,500,
    // 1,900 and 1,900 narrow to 4,500 above floors of 20: 1,274, 1,613 and 1,613. In the order
    // of the rows the third column would widen to 2,300 and the second to 1,900 after it.
    let rows = [
        cell(3, 5300, "a"),
        cell(2, 3400, "b"),
        cell(1, 1500, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
        cell(1, 1500, "f"),
    ];
    let first: [&str; 1] = [&rows[0]];
    let second: [&str; 2] = [&rows[1], &rows[2]];
    let third: [&str; 3] = [&rows[3], &rows[4], &rows[5]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second), ("", &third)],
    );
    assert_near(
        &starts(&body, &['d', 'e', 'f', 'c']),
        &[0, 1274, 2887, 2887],
    );
}

#[test]
fn narrowing_column_keeps_the_larger_of_margin_and_half_line() {
    // Nothing widens: the spanning cell asks for its columns' sum. The columns 1,200, 3,000
    // and 4,800 narrow to 6,000; with margins of 108 and lines of 3 pt each keeps its two
    // margins, 216 twips, and 20 more, 236 twips: 851, 2,000 and 3,149 (by the margins alone, 847, 2,000 and
    // 3,153).
    let rows = [
        cell(2, 4200, "a"),
        cell(1, 4800, "b"),
        cell(1, 1200, "c"),
        cell(1, 3000, "d"),
        cell(1, 4800, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    let body = table(
        &props(6000, 108, 24),
        &[1200, 3000, 4800],
        &[("", &first), ("", &second)],
    );
    assert_near(&starts(&body, &['c', 'd', 'e', 'b']), &[0, 851, 2851, 2851]);
}

#[test]
fn narrowing_column_without_margins_keeps_half_its_lines() {
    // Margins of 0 and lines of 3 pt (60 twips): each column keeps its two half lines, 60
    // twips, and 20 more, 80 twips. The columns 1,200, 3,000 and 4,800 narrow to 6,000: 816, 2,000 and
    // 3,184.
    let rows = [cell(1, 1200, "c"), cell(1, 3000, "d"), cell(1, 4800, "e")];
    let only: [&str; 3] = [&rows[0], &rows[1], &rows[2]];
    let body = table(&props(6000, 0, 24), &[1200, 3000, 4800], &[("", &only)]);
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 816, 2816]);
}

#[test]
fn narrowing_column_keeps_the_larger_of_its_margins_and_its_half_lines_together() {
    // Margins of 0 on the left and 200 on the right and lines of 3 pt (60 twips): each column
    // keeps the larger of its margins together (200) and its half lines together (60), and 20
    // more, 220 twips. The columns 1,200, 3,000 and 4,800 narrow to 6,000: 847, 2,000 and
    // 3,153. The larger of margin and half line on each side apart would keep 250: 855, 2,000
    // and 3,145.
    let rows = [cell(1, 1200, "c"), cell(1, 3000, "d"), cell(1, 4800, "e")];
    let only: [&str; 3] = [&rows[0], &rows[1], &rows[2]];
    let body = table(
        &sided_props(6000, (0, 200), 24),
        &[1200, 3000, 4800],
        &[("", &only)],
    );
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 847, 2847]);
}
