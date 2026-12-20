//! A row's own cell spacing (`w:tblCellSpacing` of `w:trPr` or of `w:tblPrEx`) in a table
//! without cell spacing of its own.

use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{find, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::OwnRowSpacing;

/// The own spacing of the second row in the tests, in twips.
const OWN: i64 = 120;

/// A cell of 2,400 twips that holds the paragraph `text`.
fn cell(text: &str) -> String {
    format!(
        r#"<w:tcPr><w:tcW w:w="2400" w:type="dxa"/></w:tcPr>{}"#,
        p(text)
    )
}

/// The x in units and the baseline in dots of the first glyph of each of `letters`, in a pass
/// in mode 15 under `own`, of a table of 4,800 twips without lines or cell margins whose three
/// rows hold the cells `a b`, `c d` and `e f`, the second row with the own elements `second`
/// (its `w:tblPrEx` and `w:trPr`).
fn places(own: OwnRowSpacing, second: &str, letters: &[char]) -> Vec<(i64, i64)> {
    let rows = [
        [cell("a"), cell("b")],
        [cell("c"), cell("d")],
        [cell("e"), cell("f")],
    ];
    let cells: Vec<[&str; 2]> = rows.iter().map(|[x, y]| [x.as_str(), y.as_str()]).collect();
    let props = r#"<w:tblW w:w="4800" w:type="dxa"/><w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#;
    let body = table(
        props,
        &[2400, 2400],
        &[("", &cells[0]), ("SECOND", &cells[1]), ("", &cells[2])],
    )
    .replacen("<w:trPr>SECOND</w:trPr>", second, 1);
    let target = on_base_with(|profile| profile.with_variant(own));
    let pass = pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
    letters
        .iter()
        .map(|ch| {
            let (_, x, y) = find(&pass.list, *ch);
            (x, y)
        })
        .collect()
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
    let plain = places(OwnRowSpacing::EachRow, "", &letters);
    let spacing = format!(r#"<w:tblCellSpacing w:w="{OWN}" w:type="dxa"/>"#);
    for second in [
        format!("<w:trPr>{spacing}</w:trPr>"),
        format!("<w:tblPrEx>{spacing}</w:tblPrEx><w:trPr></w:trPr>"),
    ] {
        let own = places(OwnRowSpacing::EachRow, &second, &letters);
        assert_units(own[2].0 - own[0].0, 2 * OWN);
        assert_units(own[3].0 - own[1].0, OWN);
        assert_dots(own[2].1 - plain[2].1, OWN);
        assert_dots(own[4].1 - plain[4].1, 2 * OWN);
        assert_eq!(own[0], plain[0]);
    }
}

#[test]
fn rows_own_spacing_changes_nothing_where_ignored() {
    // Under `Ignored` every row lays out with its table's spacing, here none.
    let letters = ['a', 'c', 'd', 'e'];
    let second = format!(r#"<w:trPr><w:tblCellSpacing w:w="{OWN}" w:type="dxa"/></w:trPr>"#);
    assert_eq!(
        places(OwnRowSpacing::Ignored, &second, &letters),
        places(OwnRowSpacing::Ignored, "", &letters)
    );
}
