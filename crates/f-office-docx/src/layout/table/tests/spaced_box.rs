//! The pieces in which a table with cell spacing paints the own box of each cell
//! (`SpacedBoxPieces`).

use f_office_paint::{DisplayList, GroupPlaces, Item, Rgb};
use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::BorderDashes::DashesCellPieces;
use crate::quirks::SmallGapBorders::PageDashes;
use crate::quirks::SpacedBoxPieces::{self, CornerSquares, WholeLines};
use crate::quirks::TableLines::RoundsCenters;

/// The color of the cell's top line.
const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

/// The color of the cell's left line.
const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };

/// A rectangle of the page in length units, x, y, width and height, with its color.
type Colored = ((i64, i64, i64, i64), Rgb);

/// Lays out a table of one row of one cell with a cell spacing of 40 twips, whose own box has a
/// red top line of `top` eighths and a blue left line of `left` eighths, under `pieces`, and
/// gives the rectangles of those two lines in their order of painting.
fn cell_box(top: u32, left: u32, pieces: SpacedBoxPieces) -> Vec<Colored> {
    let lines = format!(
        r#"<w:top w:val="single" w:sz="{top}" w:color="FF0000"/><w:left w:val="single" w:sz="{left}" w:color="0000FF"/>"#
    );
    spaced_box(&lines, pieces)
}

/// [`cell_box`] with a box of all four lines: the top and the bottom line red and of
/// `across` eighths, the left and the right line blue and of `down` eighths.
fn closed_box(across: u32, down: u32, pieces: SpacedBoxPieces) -> Vec<Colored> {
    let lines = format!(
        r#"<w:top w:val="single" w:sz="{across}" w:color="FF0000"/><w:left w:val="single" w:sz="{down}" w:color="0000FF"/><w:bottom w:val="single" w:sz="{across}" w:color="FF0000"/><w:right w:val="single" w:sz="{down}" w:color="0000FF"/>"#
    );
    spaced_box(&lines, pieces)
}

/// The rectangles of the red and the blue lines of a spaced cell's box whose `w:tcBorders`
/// holds `lines`, laid out under `pieces`, in their order of painting.
fn spaced_box(lines: &str, pieces: SpacedBoxPieces) -> Vec<Colored> {
    let props = r#"<w:tblCellSpacing w:w="40" w:type="dxa"/>"#;
    let cell = format!(
        r"<w:tcPr><w:tcBorders>{lines}</w:tcBorders></w:tcPr>{}",
        p("a")
    );
    let body = table(props, &[3000], &[("", &[cell.as_str()])]) + &p("z");
    let target = on_base_with(|profile| profile.with_variant(pieces));
    let list: DisplayList =
        pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color == RED || r.color == BLUE => Some((
                [r.x, r.y, r.width, r.height].map(Length::units).into(),
                r.color,
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn paints_each_corner_of_a_spaced_cell_s_box_in_the_top_line_s_color() {
    // Lines of one thickness: the corner is painted in the left line's color and then in the
    // top line's, the top line runs from the corner on, and the left line starts below it.
    let pieces = cell_box(4, 4, CornerSquares);
    let [(corner, BLUE), (again, RED), (across, RED), (down, BLUE)] = pieces[..] else {
        panic!("four pieces in order: {pieces:?}");
    };
    assert_eq!(corner, again);
    assert_eq!(across.0, corner.0 + corner.2);
    assert_eq!(down.1, corner.1 + corner.3);
    // Lines of two thicknesses: the top line runs over the corner, and the left line starts
    // below it; no piece takes the left line's color at the corner.
    let pieces = cell_box(12, 4, CornerSquares);
    let [(across, RED), (down, BLUE)] = pieces[..] else {
        panic!("two pieces in order: {pieces:?}");
    };
    assert_eq!(across.0, down.0);
    assert_eq!(down.1, across.1 + across.3);
}

#[test]
fn paints_a_spaced_cell_s_side_lines_whole_over_the_corners_otherwise() {
    for (top, left) in [(4, 4), (12, 4)] {
        let pieces = cell_box(top, left, WholeLines);
        let [(across, RED), (down, BLUE)] = pieces[..] else {
            panic!("two whole lines in order: {pieces:?}");
        };
        assert_eq!((down.0, down.1), (across.0, across.1));
    }
}

/// The smallest box around the rectangles of `pieces` whose color is one of `colors`, as left,
/// top, right and bottom.
fn extent(pieces: &[Colored], colors: &[Rgb]) -> (i64, i64, i64, i64) {
    let mut out = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for &((x, y, width, height), _) in pieces.iter().filter(|(_, c)| colors.contains(c)) {
        out = (
            out.0.min(x),
            out.1.min(y),
            out.2.max(x + width),
            out.3.max(y + height),
        );
    }
    out
}

#[test]
fn puts_the_pieces_of_a_spaced_cell_s_box_on_whole_dots() {
    // The right and the bottom line lie a line's width inside the box's edge, between two dots:
    // each piece starts on a whole dot, as the whole lines do, and with lines of one width the
    // pieces cover what the whole lines cover.
    for (across, down) in [(4, 4), (12, 4), (4, 12), (12, 12)] {
        let pieces = closed_box(across, down, CornerSquares);
        for ((x, y, _, _), _) in &pieces {
            assert_eq!((x % DOT, y % DOT), (0, 0), "{across}, {down}");
        }
        if across == down {
            let whole = closed_box(across, down, WholeLines);
            assert_eq!(
                extent(&pieces, &[RED, BLUE]),
                extent(&whole, &[RED, BLUE]),
                "{across}"
            );
        }
    }
}

/// Lays out a spaced cell box with `lines` under `CornerSquares`, `DashesCellPieces`,
/// `PageDashes`, and `RoundsCenters`, returning the first page's display items.
fn win_spaced_items(lines: &str) -> Vec<Item> {
    let props = r#"<w:tblCellSpacing w:w="60" w:type="dxa"/>"#;
    let cell = format!(
        r"<w:tcPr><w:tcBorders>{lines}</w:tcBorders></w:tcPr>{}",
        p("a")
    );
    let body = table(props, &[3000], &[("", &[cell.as_str()])]) + &p("z");
    let target = on_base_with(|profile| {
        profile
            .with_variant(CornerSquares)
            .with_variant(DashesCellPieces)
            .with_variant(PageDashes)
            .with_variant(RoundsCenters)
    });
    let list: DisplayList =
        pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    list.pages()[0].items().to_vec()
}

#[test]
fn dashes_spaced_cell_box_sides_and_paints_crossed_corner_squares() {
    for style in ["dotted", "dashed", "dotDash", "dotDotDash", "dashSmallGap"] {
        let lines = format!(
            r#"<w:top w:val="{style}" w:sz="18" w:color="FF0000"/><w:left w:val="{style}" w:sz="18" w:color="0000FF"/><w:bottom w:val="{style}" w:sz="18" w:color="FF0000"/><w:right w:val="{style}" w:sz="18" w:color="0000FF"/>"#
        );
        let items = win_spaced_items(&lines);
        let dash_groups: Vec<_> = items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    Item::Group(group) if matches!(group.places, GroupPlaces::Dashes { .. })
                )
            })
            .collect();
        let corner_squares: Vec<_> = items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    Item::Rect(r) if (r.color == RED || r.color == BLUE) && r.width == r.height
                )
            })
            .collect();
        // Four dashed middle spans (top, bottom, left, right) and four crossed corners painted
        // twice (side color then across color).
        assert_eq!(dash_groups.len(), 4, "{style}");
        assert_eq!(corner_squares.len(), 8, "{style}");
    }
}

#[test]
fn nests_compound_spaced_cell_box_corners_without_crossing() {
    for (style, expected_lines) in [("double", 2usize), ("triple", 3), ("thinThickSmallGap", 2)] {
        let lines = format!(
            r#"<w:top w:val="{style}" w:sz="18" w:color="FF0000"/><w:left w:val="{style}" w:sz="18" w:color="FF0000"/><w:bottom w:val="{style}" w:sz="18" w:color="FF0000"/><w:right w:val="{style}" w:sz="18" w:color="FF0000"/>"#
        );
        let items = win_spaced_items(&lines);
        let rects: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) if r.color == RED => Some(r),
                _ => None,
            })
            .collect();
        // Each corner contributes 2 * expected_lines nested rectangles (4 corners), plus
        // expected_lines middle spans on each of the 4 sides.
        let expected_count = 4 * (2 * expected_lines) + 4 * expected_lines;
        assert_eq!(rects.len(), expected_count, "{style}");
    }
}

#[test]
fn runs_mixed_spaced_cell_box_horizontal_bands_across_over_sides() {
    // Different styles (double H + single V) join as AcrossOver: no blue corner squares, top and
    // bottom run over the left side and add right over-pieces, while sides stay between inner edges.
    let lines = concat!(
        r#"<w:top w:val="double" w:sz="12" w:color="FF0000"/>"#,
        r#"<w:left w:val="single" w:sz="12" w:color="0000FF"/>"#,
        r#"<w:bottom w:val="double" w:sz="12" w:color="FF0000"/>"#,
        r#"<w:right w:val="single" w:sz="12" w:color="0000FF"/>"#,
    );
    let items = win_spaced_items(lines);
    let reds: Vec<_> = items
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color == RED => Some(r),
            _ => None,
        })
        .collect();
    let blues: Vec<_> = items
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color == BLUE => Some(r),
            _ => None,
        })
        .collect();
    // 2 horizontal bands * (2 middle lines + 2 right over-pieces) = 8 red rects; 2 vertical sides.
    assert_eq!(reds.len(), 8);
    assert_eq!(blues.len(), 2);
    let top_inner = reds
        .iter()
        .filter(|r| r.y < blues[0].y)
        .map(|r| r.y + r.height)
        .max()
        .unwrap();
    let bot_inner = reds
        .iter()
        .filter(|r| r.y >= blues[0].y + blues[0].height)
        .map(|r| r.y)
        .min()
        .unwrap();
    assert_eq!(blues[0].y, top_inner);
    assert_eq!(blues[0].y + blues[0].height, bot_inner);
}

#[test]
fn places_positive_spaced_cell_box_lines_by_their_inner_edges() {
    // A 3-column table with 80-twip cell spacing, 0.75 pt (15-twip, half-twip centered) outer
    // borders, 0.5 pt (10-twip, 4-dot) inside borders, and 108-twip (45-dot) side margins:
    // under CellBoxLines::InnerEdges each vertical box edge rounds to whole twips before snapping
    // the inner edge, so cell 2's right box border sits one dot right of where inward flooring
    // places it.
    let props = concat!(
        r#"<w:tblW w:w="9000" w:type="dxa"/>"#,
        r#"<w:tblLayout w:type="autofit"/>"#,
        r#"<w:tblCellSpacing w:w="80" w:type="dxa"/>"#,
        r#"<w:tblCellMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar>"#,
        r#"<w:tblBorders>"#,
        r#"<w:top w:val="single" w:sz="6" w:color="404040"/>"#,
        r#"<w:left w:val="single" w:sz="6" w:color="404040"/>"#,
        r#"<w:bottom w:val="single" w:sz="6" w:color="404040"/>"#,
        r#"<w:right w:val="single" w:sz="6" w:color="404040"/>"#,
        r#"<w:insideH w:val="single" w:sz="4" w:color="0000FF"/>"#,
        r#"<w:insideV w:val="single" w:sz="4" w:color="0000FF"/>"#,
        r#"</w:tblBorders>"#,
    );
    let cell = format!(
        r#"<w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}"#,
        p("A")
    );
    let cells = [cell.as_str(), cell.as_str(), cell.as_str()];
    let body = table(props, &[3000, 3000, 3000], &[("", &cells), ("", &cells)]);
    let blue_xs = |variant: crate::quirks::CellBoxLines| {
        let profile = crate::profile::Profile::of(crate::Target::default())
            .unwrap()
            .with_variant(variant);
        let target = (profile.device(), profile.quirks());
        let list = pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        )
        .list;
        let mut xs: Vec<i64> = list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) if r.color == BLUE && r.height > r.width => Some(r.x.units()),
                _ => None,
            })
            .collect();
        xs.sort_unstable();
        xs.dedup();
        xs
    };
    let win_dot = crate::profile::Profile::of(crate::Target::default())
        .unwrap()
        .device_dot()
        .units();
    let inward = blue_xs(crate::quirks::CellBoxLines::Inward);
    let inner = blue_xs(crate::quirks::CellBoxLines::InnerEdges);
    assert_eq!(inward.len(), 6);
    assert_eq!(inner.len(), 6);
    // Cell 2's right box border (index 3) sits 1 dot (0.12 pt) further right under InnerEdges.
    assert_eq!(inner[3] - inward[3], win_dot);
}
