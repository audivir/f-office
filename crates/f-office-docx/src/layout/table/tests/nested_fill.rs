//! The fill of a cell of a nested table whose own shading and table style draw no fill
//! (`NestedCellFill`).

use f_office_paint::Item;

use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::{NestedCellFill, ShadingOverride};

/// The shading of "No Color".
const NO_COLOR: &str = r#"<w:shd w:val="clear" w:color="auto" w:fill="auto"/>"#;

/// A light gray shading.
const GRAY: &str = r#"<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#;

/// A pink shading.
const PINK: &str = r#"<w:shd w:val="clear" w:color="auto" w:fill="FFC7CE"/>"#;

/// The content of a cell of the shading `shading` that holds `content`.
fn cell(shading: &str, content: &str) -> String {
    format!("<w:tcPr>{shading}</w:tcPr>{content}")
}

/// The number of light gray and of pink fills on the first page of a light gray cell that holds
/// `nested` and an empty paragraph, beside a cell without shading, with the variant `variant`
/// and a cell's own shading without a fill replacing its style's, as on Word for Windows.
fn fills(variant: NestedCellFill, nested: &str) -> (usize, usize) {
    let holding = cell(GRAY, &format!("{nested}<w:p/>"));
    let other = cell("", &p("d"));
    let body = table("", &[3500, 3500], &[("", &[&holding, &other])]);
    let target = on_base_with(|profile| {
        profile
            .with_variant(variant)
            .with_variant(ShadingOverride::AnyShading)
    });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let colors: Vec<_> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) => Some((r.color.r, r.color.g, r.color.b)),
            _ => None,
        })
        .collect();
    let count = |color| colors.iter().filter(|c| **c == color).count();
    (count((0xD9, 0xD9, 0xD9)), count((0xFF, 0xC7, 0xCE)))
}

/// A nested table 6,000 twips wide whose first cell is pink of its own and whose second has the
/// shading of "No Color".
fn pink_and_no_color() -> String {
    let first = cell(PINK, &p("a"));
    let second = cell(NO_COLOR, &p("b"));
    table("", &[3000, 3000], &[("", &[&first, &second])])
}

/// A nested table 6,000 twips wide without shading whose first cell holds a table of one cell
/// without shading first.
fn two_deep() -> String {
    let deep = table("", &[2000], &[("", &[&p("r")])]);
    let first = cell("", &format!("{deep}<w:p/>"));
    let second = cell("", &p("b"));
    table("", &[3000, 3000], &[("", &[&first, &second])])
}

#[test]
fn fills_only_the_holding_cell_where_nested_cells_draw_only_their_own_fill() {
    assert_eq!(fills(NestedCellFill::OwnOnly, &pink_and_no_color()), (1, 1));
    assert_eq!(fills(NestedCellFill::OwnOnly, &two_deep()), (1, 0));
}

#[test]
fn gives_a_nested_cell_without_a_fill_the_holding_cell_shading() {
    // The pink cell keeps its own fill; the cell with the shading of "No Color" draws no fill
    // of its own and takes the holding cell's gray.
    assert_eq!(
        fills(NestedCellFill::HoldingCell, &pink_and_no_color()),
        (2, 1)
    );
    // Both nested cells and the cell of the table nested in the first take the gray.
    assert_eq!(fills(NestedCellFill::HoldingCell, &two_deep()), (4, 0));
}
