//! The pieces in which a table with cell spacing paints its own lines around its cells
//! (`SpacedOutlinePieces`).

use f_office_paint::{DisplayList, GroupPlaces, Item, Rgb};
use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::BorderDashes::DashesCellPieces;
use crate::quirks::SpacedOutlineOrder::RowTopFirst;
use crate::quirks::SpacedOutlinePieces::{self, CornerSquares, WholeLines};
use crate::quirks::TableLines::RoundsCenters;

/// The color of the table's top line.
const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

/// The color of the table's left line.
const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };

/// The color of the table's bottom line.
const GREEN: Rgb = Rgb { r: 0, g: 128, b: 0 };

/// The color of the table's right line.
const PURPLE: Rgb = Rgb {
    r: 128,
    g: 0,
    b: 128,
};

/// A rectangle of the page in length units, x, y, width and height, with its color.
type Colored = ((i64, i64, i64, i64), Rgb);

/// Lays out a table of one row of one cell with a cell spacing of 40 twips and no lines of the
/// cell's own, whose top and bottom lines are of `across` eighths and whose left and right
/// lines are of `down` eighths, each of its own color, under `pieces`, and gives the rectangles
/// of those lines in their order of painting. The lines beside the row's top come before the
/// cell's, as Word for Windows paints them.
fn outline(across: u32, down: u32, pieces: SpacedOutlinePieces) -> Vec<Colored> {
    let line = |side: &str, size: u32, color: &str| {
        format!(r#"<w:{side} w:val="single" w:sz="{size}" w:color="{color}"/>"#)
    };
    let props = format!(
        r#"<w:tblCellSpacing w:w="40" w:type="dxa"/><w:tblBorders>{}{}{}{}</w:tblBorders>"#,
        line("top", across, "FF0000"),
        line("left", down, "0000FF"),
        line("bottom", across, "008000"),
        line("right", down, "800080"),
    );
    let nil =
        r#"<w:top w:val="nil"/><w:left w:val="nil"/><w:bottom w:val="nil"/><w:right w:val="nil"/>"#;
    let cell = format!(
        r"<w:tcPr><w:tcBorders>{nil}</w:tcBorders></w:tcPr>{}",
        p("a")
    );
    let body = table(&props, &[3000], &[("", &[cell.as_str()])]) + &p("z");
    let target = on_base_with(|profile| profile.with_variant(RowTopFirst).with_variant(pieces));
    let list: DisplayList =
        pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let colors = [RED, BLUE, GREEN, PURPLE];
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if colors.contains(&r.color) => Some((
                [r.x, r.y, r.width, r.height].map(Length::units).into(),
                r.color,
            )),
            _ => None,
        })
        .collect()
}

/// The color of the last of `pieces` that covers each corner of the outline, one length unit
/// inside it: the top left, the top right, the bottom left and the bottom right corner.
fn corners(pieces: &[Colored]) -> [Option<Rgb>; 4] {
    let (mut left, mut top, mut right, mut bottom) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for &((x, y, width, height), _) in pieces {
        (left, top) = (left.min(x), top.min(y));
        (right, bottom) = (right.max(x + width), bottom.max(y + height));
    }
    let last = |(px, py): (i64, i64)| {
        let covers = |&&((x, y, width, height), _): &&Colored| {
            x <= px && px < x + width && y <= py && py < y + height
        };
        pieces.iter().rfind(covers).map(|&(_, color)| color)
    };
    [
        (left + 1, top + 1),
        (right - 1, top + 1),
        (left + 1, bottom - 1),
        (right - 1, bottom - 1),
    ]
    .map(last)
}

#[test]
fn paints_each_corner_of_a_spaced_table_s_outline_in_the_line_across() {
    for (across, down) in [(4, 4), (12, 4), (4, 12)] {
        let pieces = outline(across, down, CornerSquares);
        let top_bottom = [Some(RED), Some(RED), Some(GREEN), Some(GREEN)];
        assert_eq!(corners(&pieces), top_bottom, "{across}, {down}");
        for ((x, y, _, _), _) in &pieces {
            assert_eq!((x % DOT, y % DOT), (0, 0), "{across}, {down}");
        }
    }
}

#[test]
fn paints_the_pieces_of_a_spaced_table_s_outline_in_word_s_order() {
    // Lines of one thickness: the left line's head from the row's top, the top line from a
    // square of its color at the left corner, the right line's head and a square of the top
    // line's color; then the left line's rest, the bottom line's left corner in the left line's
    // color and in its own, the bottom line, the right line's rest and the right corner in the
    // right line's color and in the bottom line's.
    let pieces = outline(4, 4, CornerSquares);
    let colors: Vec<Rgb> = pieces.iter().map(|&(_, color)| color).collect();
    let order = [
        BLUE, RED, RED, PURPLE, RED, BLUE, BLUE, GREEN, GREEN, PURPLE, PURPLE, GREEN,
    ];
    assert_eq!(colors, order);
    let (head, square) = (pieces[0].0, pieces[1].0);
    assert_eq!(head.1, square.1);
    // Lines of two thicknesses: each side line's head starts at the top line's bottom, the
    // bottom line runs from the left line's left edge, and each right corner is one square of
    // the line across.
    let pieces = outline(12, 4, CornerSquares);
    let colors: Vec<Rgb> = pieces.iter().map(|&(_, color)| color).collect();
    let order = [BLUE, RED, RED, PURPLE, RED, BLUE, GREEN, PURPLE, GREEN];
    assert_eq!(colors, order);
    let (head, square) = (pieces[0].0, pieces[1].0);
    assert_eq!(head.1, square.1 + square.3);
    assert_eq!(pieces[6].0.0, head.0);
}

#[test]
fn paints_a_spaced_table_s_side_lines_over_its_corners_otherwise() {
    for (across, down) in [(4, 4), (12, 4)] {
        let pieces = outline(across, down, WholeLines);
        let sides = [Some(RED), Some(PURPLE), Some(BLUE), Some(PURPLE)];
        assert_eq!(corners(&pieces), sides, "{across}, {down}");
    }
}

#[test]
fn nests_compound_and_dashes_multi_column_spaced_table_outlines() {
    let nil =
        r#"<w:top w:val="nil"/><w:left w:val="nil"/><w:bottom w:val="nil"/><w:right w:val="nil"/>"#;
    let cell = format!(
        r"<w:tcPr><w:tcBorders>{nil}</w:tcBorders></w:tcPr>{}",
        p("a")
    );
    let target = on_base_with(|profile| {
        profile
            .with_variant(RowTopFirst)
            .with_variant(CornerSquares)
            .with_variant(DashesCellPieces)
            .with_variant(RoundsCenters)
    });

    // Double outline: nested corners on top and bottom without crossed lines.
    let double_props = concat!(
        r#"<w:tblCellSpacing w:w="60" w:type="dxa"/><w:tblBorders>"#,
        r#"<w:top w:val="double" w:sz="18" w:color="FF0000"/>"#,
        r#"<w:left w:val="double" w:sz="18" w:color="FF0000"/>"#,
        r#"<w:bottom w:val="double" w:sz="18" w:color="FF0000"/>"#,
        r#"<w:right w:val="double" w:sz="18" w:color="FF0000"/>"#,
        r#"</w:tblBorders>"#,
    );
    let body = table(
        double_props,
        &[1800, 1800],
        &[("", &[cell.as_str(), cell.as_str()])],
    ) + &p("z");
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let reds: Vec<_> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color == RED => Some(r),
            _ => None,
        })
        .collect();
    // 2 top corners (4 rects each) + 2 top middle + 2 left rest + 2 bottom corners (4 each) +
    // 2 bottom middle + 2 right rest = 24 rects.
    assert_eq!(reds.len(), 24);

    // Dashed 2-column outline: top and bottom each split into 3 dashed pieces (col 1, 1-width
    // column-junction piece, col 2), plus 2 left pieces (head + rest) and 2 right pieces (head +
    // rest) = 10 dashed groups.
    let dashed_props = concat!(
        r#"<w:tblCellSpacing w:w="60" w:type="dxa"/><w:tblBorders>"#,
        r#"<w:top w:val="dashed" w:sz="18" w:color="FF0000"/>"#,
        r#"<w:left w:val="dashed" w:sz="18" w:color="FF0000"/>"#,
        r#"<w:bottom w:val="dashed" w:sz="18" w:color="FF0000"/>"#,
        r#"<w:right w:val="dashed" w:sz="18" w:color="FF0000"/>"#,
        r#"</w:tblBorders>"#,
    );
    let body = table(
        dashed_props,
        &[1800, 1800],
        &[("", &[cell.as_str(), cell.as_str()])],
    ) + &p("z");
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let groups = list.pages()[0]
        .items()
        .iter()
        .filter(|item| {
            matches!(
                item,
                Item::Group(group) if matches!(group.places, GroupPlaces::Dashes { .. })
            )
        })
        .count();
    assert_eq!(groups, 10);
}
