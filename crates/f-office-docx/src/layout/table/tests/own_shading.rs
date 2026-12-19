//! The fill of a cell whose own shading gives no fill, in a table whose style fills it
//! (`ShadingOverride`), and of a cell whose table style region gives no fill over the style's
//! fill of the whole table.

use f_office_paint::Item;

use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::ShadingOverride;

/// A table style whose first row band fills its cells light blue, one row to a band.
const BANDED: &str = r#"<w:style w:type="table" w:styleId="Banded"><w:basedOn w:val="TableNormal"/><w:tblPr><w:tblStyleRowBandSize w:val="1"/></w:tblPr><w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="9DC3E6"/></w:tcPr></w:tblStylePr></w:style>"#;

/// The number of light blue and of white fills on the first page of one row of the style
/// `BANDED`, whose four cells give themselves the shading of "No Color", a clear one with a red
/// color and an automatic fill, a `nil` one and none, with the variant `variant`.
fn fills(variant: ShadingOverride) -> (usize, usize) {
    let cell = |shading: &str, text: &str| format!("<w:tcPr>{shading}</w:tcPr>{}", p(text));
    let cells = [
        cell(
            r#"<w:shd w:val="clear" w:color="auto" w:fill="auto"/>"#,
            "a",
        ),
        cell(
            r#"<w:shd w:val="clear" w:color="FF0000" w:fill="auto"/>"#,
            "b",
        ),
        cell(r#"<w:shd w:val="nil"/>"#, "c"),
        cell("", "d"),
    ];
    let row: [&str; 4] = [&cells[0], &cells[1], &cells[2], &cells[3]];
    let look = r#"<w:tblStyle w:val="Banded"/><w:tblLook w:firstRow="0" w:lastRow="0" w:noHBand="0" w:noVBand="1"/>"#;
    let body = table(look, &[1500; 4], &[("", &row)]);
    let styles = format!("{NORMAL}{BANDED}");
    let target = on_base_with(|profile| profile.with_variant(variant));
    let list = pass_with(&body, (&styles, None), None, Numbering::default(), target).list;
    let colors: Vec<_> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) => Some((r.color.r, r.color.g, r.color.b)),
            _ => None,
        })
        .collect();
    let count = |color| colors.iter().filter(|c| **c == color).count();
    (count((0x9D, 0xC3, 0xE6)), count((0xFF, 0xFF, 0xFF)))
}

#[test]
fn keeps_the_style_fill_under_a_cell_shading_without_a_fill_where_only_fills_replace_it() {
    assert_eq!(fills(ShadingOverride::FillOnly), (4, 0));
}

#[test]
fn lets_a_cell_shading_without_a_fill_replace_the_style_fill_on_a_target_that_does() {
    // "No Color" leaves its cell unfilled, the red color over an automatic fill fills its cell
    // white, and the `nil` shading and the cell without one keep the style's fill.
    assert_eq!(fills(ShadingOverride::AnyShading), (2, 1));
}

/// A table style that fills every cell dark gray and whose header row region has the shading
/// of "No Color".
const HEAD_NO_COLOR: &str = r#"<w:style w:type="table" w:styleId="HeadNoColor"><w:basedOn w:val="TableNormal"/><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="A6A6A6"/></w:tcPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="auto"/></w:tcPr></w:tblStylePr></w:style>"#;

/// The number of dark gray fills on the first page of a table of two rows of two cells of the
/// style `HEAD_NO_COLOR`, whose look turns the header row on, with the variant `variant`.
fn region_fills(variant: ShadingOverride) -> usize {
    let row: [&str; 2] = [&p("a"), &p("b")];
    let look = r#"<w:tblStyle w:val="HeadNoColor"/><w:tblLook w:firstRow="1" w:lastRow="0" w:noHBand="1" w:noVBand="1"/>"#;
    let body = table(look, &[1500; 2], &[("", &row), ("", &row)]);
    let styles = format!("{NORMAL}{HEAD_NO_COLOR}");
    let target = on_base_with(|profile| profile.with_variant(variant));
    let list = pass_with(&body, (&styles, None), None, Numbering::default(), target).list;
    list.pages()[0]
        .items()
        .iter()
        .filter(|item| {
            matches!(item, Item::Rect(r) if (r.color.r, r.color.g, r.color.b) == (0xA6, 0xA6, 0xA6))
        })
        .count()
}

#[test]
fn lets_a_region_shading_without_a_fill_replace_the_whole_table_fill_on_a_target_that_does() {
    // Only fills replace it: both rows keep the whole table's fill. Any shading: the header
    // row's region leaves its two cells unfilled.
    assert_eq!(region_fills(ShadingOverride::FillOnly), 4);
    assert_eq!(region_fills(ShadingOverride::AnyShading), 2);
}
