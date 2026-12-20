//! A row's own cell spacing (`w:tblCellSpacing` of `w:trPr` or of `w:tblPrEx`) in a table
//! without cell spacing of its own.

use f_office_units::Length;

use super::nested_foot::borders;
use crate::grid::DOT;
use crate::layout::testing::{find, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::{OwnRowSpacing, SpacedColumns};

/// The own spacing of a row in the tests, in twips.
const OWN: i64 = 120;

/// One table of the tests: three rows of two cells of 2,400 twips without cell margins that
/// hold `a b`, `c d` and `e f`, of fixed layout.
#[derive(Default)]
struct Case<'a> {
    /// The table's width element, else a width of 4,800 twips.
    width: Option<&'a str>,
    /// The own elements (`w:tblPrEx` and `w:trPr`) of the first and of the second row.
    rows: [&'a str; 2],
    /// The width in eighths of a point of the bottom line of the second row's cells, in a
    /// table of single lines of 4 eighths; without it the table has no lines.
    bottom: Option<u32>,
}

/// A cell of 2,400 twips with the cell properties `extra` that holds the paragraph `text`.
fn cell(text: &str, extra: &str) -> String {
    format!(
        r#"<w:tcPr><w:tcW w:w="2400" w:type="dxa"/>{extra}</w:tcPr>{}"#,
        p(text)
    )
}

/// The body of the table of `case`.
fn body(case: &Case) -> String {
    let extra = case.bottom.map_or_else(String::new, |eighths| {
        format!(
            r#"<w:tcBorders><w:bottom w:val="single" w:sz="{eighths}" w:space="0" w:color="000000"/></w:tcBorders>"#
        )
    });
    let rows = [
        [cell("a", ""), cell("b", "")],
        [cell("c", &extra), cell("d", &extra)],
        [cell("e", ""), cell("f", "")],
    ];
    let cells: Vec<[&str; 2]> = rows.iter().map(|[x, y]| [x.as_str(), y.as_str()]).collect();
    let lines = case.bottom.map_or_else(String::new, |_| borders(4, 4));
    let width = case.width.unwrap_or(r#"<w:tblW w:w="4800" w:type="dxa"/>"#);
    let props = format!(
        r#"{width}{lines}<w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#
    );
    let [first, second] = case.rows;
    table(
        &props,
        &[2400, 2400],
        &[("FIRST", &cells[0]), ("SECOND", &cells[1]), ("", &cells[2])],
    )
    .replacen("<w:trPr>FIRST</w:trPr>", first, 1)
    .replacen("<w:trPr>SECOND</w:trPr>", second, 1)
}

/// The x in units and the baseline in dots of the first glyph of each of `letters`, in a pass
/// of the table of `case` in mode 15 under `own`, where the columns of a table of fixed layout
/// take the widths of their cells with their spacing parts (`SpacedColumns::CellWidths`).
fn places(own: OwnRowSpacing, case: &Case, letters: &[char]) -> Vec<(i64, i64)> {
    let target = on_base_with(|profile| {
        profile
            .with_variant(own)
            .with_variant(SpacedColumns::CellWidths)
    });
    let pass = pass_with(
        &body(case),
        ("", Some(15)),
        None,
        Numbering::default(),
        target,
    );
    letters
        .iter()
        .map(|ch| {
            let (_, x, y) = find(&pass.list, *ch);
            (x, y)
        })
        .collect()
}

/// A row's own elements with a spacing of [`OWN`] in its `w:trPr`.
fn spaced_row() -> String {
    format!(r#"<w:trPr><w:tblCellSpacing w:w="{OWN}" w:type="dxa"/></w:trPr>"#)
}

/// Asserts that `found` lies within a dot of `twips`, both in units.
fn assert_units(found: i64, twips: i64) {
    let want = twips * Length::UNITS_PER_TWIP;
    assert!((found - want).abs() <= DOT, "{found} against {twips} twips");
}

/// Asserts that `found` dots lie within a dot of `twips`.
fn assert_dots(found: i64, twips: i64) {
    let want = twips * Length::UNITS_PER_TWIP / DOT;
    assert!(
        (found - want).abs() <= 1,
        "{found} dots against {twips} twips"
    );
}

#[test]
fn row_with_its_own_spacing_holds_it_around_its_boxes() {
    // Under `EachRow` the second row lays out with its spacing of 120 twips: its first box lies
    // twice the spacing inside the table's left edge and its second box once inside the grid
    // line between the cells, so `c` and `d` lie 240 and 120 twips right of `a` and `b`. The
    // row holds the spacing above its boxes and below them: `c` lies one spacing lower than
    // without it and `e`, in the row below, two. Its `w:tblPrEx` gives it the same.
    let letters = ['a', 'b', 'c', 'd', 'e'];
    let plain = places(OwnRowSpacing::EachRow, &Case::default(), &letters);
    let spacing = format!(r#"<w:tblCellSpacing w:w="{OWN}" w:type="dxa"/>"#);
    for second in [
        spaced_row(),
        format!("<w:tblPrEx>{spacing}</w:tblPrEx><w:trPr></w:trPr>"),
    ] {
        let case = Case {
            rows: ["<w:trPr></w:trPr>", &second],
            ..Case::default()
        };
        let own = places(OwnRowSpacing::EachRow, &case, &letters);
        assert_units(own[2].0 - own[0].0, 2 * OWN);
        assert_units(own[3].0 - own[1].0, OWN);
        assert_dots(own[2].1 - plain[2].1, OWN);
        assert_dots(own[4].1 - plain[4].1, 2 * OWN);
        assert_eq!(own[0], plain[0]);
    }
}

#[test]
fn row_below_a_spaced_row_meets_none_of_its_lines() {
    // A bottom line of 3 pt on the boxes of the spaced second row, in the place of 0.5 pt,
    // takes 2.5 pt more room in that row, and the row below, whose own top line is the table's
    // inside line of 0.5 pt, meets none of the boxes' lines: `e` lies 2.5 pt (50 twips) lower,
    // not twice that.
    let second = spaced_row();
    let lined = |eighths| Case {
        rows: ["<w:trPr></w:trPr>", &second],
        bottom: Some(eighths),
        ..Case::default()
    };
    let thin = places(OwnRowSpacing::EachRow, &lined(4), &['e']);
    let heavy = places(OwnRowSpacing::EachRow, &lined(24), &['e']);
    assert_dots(heavy[0].1 - thin[0].1, 50);
}

#[test]
fn first_rows_own_spacing_gives_the_columns_their_spacing_parts() {
    // In a table of fixed layout without a width, the first row's own spacing of 120 twips
    // gives the first column its spacing part of three times the spacing, so that `f` lies
    // 2,760 twips right of `e` in the third row, which has no spacing; the second row's own
    // spacing changes no column.
    let auto = r#"<w:tblW w:w="0" w:type="auto"/>"#;
    let row = spaced_row();
    let gap = |rows: [&str; 2]| {
        let case = Case {
            width: Some(auto),
            rows,
            ..Case::default()
        };
        let places = places(OwnRowSpacing::EachRow, &case, &['e', 'f']);
        places[1].0 - places[0].0
    };
    let plain = "<w:trPr></w:trPr>";
    assert_units(gap([plain, plain]), 2400);
    assert_units(gap([&row, plain]), 2400 + 3 * OWN);
    assert_units(gap([plain, &row]), 2400);
}

#[test]
fn rows_own_spacing_changes_nothing_where_ignored() {
    // Under `Ignored` every row lays out with its table's spacing, here none.
    let letters = ['a', 'c', 'd', 'e', 'f'];
    let row = spaced_row();
    let spaced = Case {
        width: Some(r#"<w:tblW w:w="0" w:type="auto"/>"#),
        rows: [&row, &row],
        ..Case::default()
    };
    let plain = Case {
        rows: ["<w:trPr></w:trPr>", "<w:trPr></w:trPr>"],
        ..spaced
    };
    assert_eq!(
        places(OwnRowSpacing::Ignored, &spaced, &letters),
        places(OwnRowSpacing::Ignored, &plain, &letters)
    );
}
