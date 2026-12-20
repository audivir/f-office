//! The columns of tables of fixed layout with an explicit width and cell spacing, and the place
//! of a table whose first row has its own alignment.

use super::spanning_widths::{assert_near, starts_on};
use crate::layout::testing::{find, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::{FixedTableColumns, OwnRowAlignment, SpacedColumns};

/// A cell that holds the paragraph `text` and asks for `twips`, or for nothing.
fn cell(twips: Option<i64>, text: &str) -> String {
    let width = twips.map_or_else(String::new, |twips| {
        format!(r#"<w:tcW w:w="{twips}" w:type="dxa"/>"#)
    });
    format!("<w:tcPr>{width}</w:tcPr>{}", p(text))
}

/// The table's properties: an explicit width of `width` twips, a cell spacing of `spacing`
/// twips, and cells without margins or lines.
fn props(width: i64, spacing: i64) -> String {
    format!(
        r#"<w:tblW w:w="{width}" w:type="dxa"/><w:tblCellSpacing w:w="{spacing}" w:type="dxa"/><w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#
    )
}

/// The x of each letter of `letters` in a pass of `body` in mode 15, from the x of the first,
/// where the columns of a fixed table come from what its rows ask for and take the widths of
/// their cells with the spacing beside them as `spaced` says.
fn starts(spaced: SpacedColumns, body: &str, letters: &[char]) -> Vec<i64> {
    starts_on(
        |profile| {
            profile
                .with_variant(FixedTableColumns::RowNeeds)
                .with_variant(spaced)
        },
        body,
        letters,
    )
}

#[test]
fn spaced_cells_share_out_the_width_less_the_spacing_parts() {
    // A table of 10,000 twips with a spacing of 200: the spacing parts are 600, 400 and 600,
    // so the cells of 1,000, 4,000 and 1,000 share out 8,400 as 1,400, 5,600 and 1,400, and the
    // columns are 2,000, 6,000 and 2,000. The first box starts twice the spacing inside the
    // table and the others one spacing inside their columns: the texts lie 1,800 and 7,800
    // twips right of the first.
    let row = [
        cell(Some(1000), "a"),
        cell(Some(4000), "b"),
        cell(Some(1000), "c"),
    ];
    let cells: [&str; 3] = [&row[0], &row[1], &row[2]];
    let body = table(&props(10_000, 200), &[1000, 4000, 1000], &[("", &cells)]);
    assert_near(
        &starts(SpacedColumns::CellWidths, &body, &['a', 'b', 'c']),
        &[0, 1800, 7800],
    );
}

#[test]
fn spaced_cells_that_ask_for_nothing_keep_the_grid() {
    // The grid of 2,000, 3,500 and 1,500 is as wide as the table: less the spacing parts of
    // 240, 160 and 240 it is what the cells, which ask for nothing, share out, so it stays.
    let row = [cell(None, "a"), cell(None, "b"), cell(None, "c")];
    let cells: [&str; 3] = [&row[0], &row[1], &row[2]];
    let body = table(&props(7000, 80), &[2000, 3500, 1500], &[("", &cells)]);
    assert_near(
        &starts(SpacedColumns::CellWidths, &body, &['a', 'b', 'c']),
        &[0, 1920, 5420],
    );
}

#[test]
fn spaced_cells_keep_the_grid_columns_without_spacing_parts() {
    // Under `Grid` the columns take no spacing parts: the cells of 1,000, 4,000 and 1,000
    // scale to 10,000 as 1,666, 6,667 and 1,667, and the boxes lie in them.
    let row = [
        cell(Some(1000), "a"),
        cell(Some(4000), "b"),
        cell(Some(1000), "c"),
    ];
    let cells: [&str; 3] = [&row[0], &row[1], &row[2]];
    let body = table(&props(10_000, 200), &[1000, 4000, 1000], &[("", &cells)]);
    assert_near(
        &starts(SpacedColumns::Grid, &body, &['a', 'b', 'c']),
        &[0, 1466, 8133],
    );
}

#[test]
fn autofit_spaced_cells_widen_outside_spacing_parts() {
    // An autofit table of 10,000 twips with spacing 200 reserves spacing parts 600, 400 and 600
    // before widening the cells of 1,000, 4,000 and 1,000 into 8,400 (giving 1,400, 5,600 and
    // 1,400, so columns 2,000, 6,000 and 2,000 and text starts 1,800 and 7,800 twips right of
    // the first).
    let row = [
        cell(Some(1000), "a"),
        cell(Some(4000), "b"),
        cell(Some(1000), "c"),
    ];
    let cells: [&str; 3] = [&row[0], &row[1], &row[2]];
    let props = format!(r#"<w:tblLayout w:type="autofit"/>{}"#, props(10_000, 200));
    let body = table(&props, &[1000, 4000, 1000], &[("", &cells)]);
    assert_near(
        &starts(SpacedColumns::CellWidths, &body, &['a', 'b', 'c']),
        &[0, 1800, 7800],
    );
}

#[test]
fn autofit_spaced_auto_cells_widen_outside_spacing_parts() {
    // Three equal auto-width cells in a 9,000-twip autofit table with spacing 150 reserve 450,
    // 300 and 450 twips of spacing (1,200 total) and split the remaining 7,800 evenly as 2,600
    // each (columns 3,050, 2,900 and 3,050; text starts 2,900 and 5,800 twips right of the first).
    let row = [cell(None, "a"), cell(None, "b"), cell(None, "c")];
    let cells: [&str; 3] = [&row[0], &row[1], &row[2]];
    let props = format!(r#"<w:tblLayout w:type="autofit"/>{}"#, props(9000, 150));
    let body = table(&props, &[], &[("", &cells)]);
    assert_near(
        &starts(SpacedColumns::CellWidths, &body, &['a', 'b', 'c']),
        &[0, 2900, 5800],
    );
}

/// The x of the text of the second row of a table of two cells of 2,400 twips in a table of
/// 4,800, with the table's properties `table_props` and its first row's own elements `first`
/// (`w:tblPrEx` and `w:trPr`), in a pass in mode `mode` under the quirk `own`.
fn first_text_x(own: OwnRowAlignment, mode: u32, (table_props, first): (&str, &str)) -> i64 {
    let row = [cell(Some(2400), "a"), cell(Some(2400), "b")];
    let other = [cell(Some(2400), "c"), cell(Some(2400), "d")];
    let cells: [&str; 2] = [&row[0], &row[1]];
    let others: [&str; 2] = [&other[0], &other[1]];
    let props = format!(r#"<w:tblW w:w="4800" w:type="dxa"/>{table_props}"#);
    let body = table(&props, &[2400, 2400], &[("", &cells), ("", &others)]).replacen(
        "<w:tr><w:trPr></w:trPr>",
        &format!("<w:tr>{first}"),
        1,
    );
    let target = on_base_with(|profile| profile.with_variant(own));
    let pass = pass_with(&body, ("", Some(mode)), None, Numbering::default(), target);
    find(&pass.list, 'c').1
}

#[test]
fn first_rows_own_alignment_places_the_table_from_mode_15() {
    // Under `ByMode`, from mode 15, a first row centered in `w:trPr` or in `w:tblPrEx` places
    // the whole table, its second row too, where a centered table lies, and its `w:trPr` comes
    // before its `w:tblPrEx`; before mode 15, and under `Ignored`, F-Office keeps the table at
    // the left.
    let centered_row = ("", r#"<w:trPr><w:jc w:val="center"/></w:trPr>"#);
    let centered_exception = ("", r#"<w:tblPrEx><w:jc w:val="center"/></w:tblPrEx>"#);
    let both = (
        "",
        r#"<w:tblPrEx><w:jc w:val="center"/></w:tblPrEx><w:trPr><w:jc w:val="right"/></w:trPr>"#,
    );
    let left = first_text_x(OwnRowAlignment::Ignored, 15, ("", ""));
    let center = first_text_x(
        OwnRowAlignment::Ignored,
        15,
        (r#"<w:jc w:val="center"/>"#, ""),
    );
    let right = first_text_x(
        OwnRowAlignment::Ignored,
        15,
        (r#"<w:jc w:val="right"/>"#, ""),
    );
    assert!(left < center && center < right);
    let by_mode = |first| first_text_x(OwnRowAlignment::ByMode, 15, first);
    assert_eq!(by_mode(centered_row), center);
    assert_eq!(by_mode(centered_exception), center);
    assert_eq!(by_mode(both), right);
    assert_eq!(
        first_text_x(OwnRowAlignment::Ignored, 15, centered_row),
        left
    );
    assert_eq!(
        first_text_x(OwnRowAlignment::ByMode, 14, centered_exception),
        first_text_x(OwnRowAlignment::Ignored, 14, ("", ""))
    );
}
