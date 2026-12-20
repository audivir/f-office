//! Table cell diagonal borders (`w:tl2br` and `w:tr2bl`).

use f_office_paint::{Item, PathCommand, Point, Rgb};
use f_office_units::Length;

use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::params;
use crate::quirks::TableLines::RoundsCenters;

const PURPLE: Rgb = Rgb {
    r: 112,
    g: 48,
    b: 160,
};
const GREEN: Rgb = Rgb {
    r: 0,
    g: 176,
    b: 80,
};
const RED: Rgb = Rgb { r: 192, g: 0, b: 0 };
const BLUE: Rgb = Rgb {
    r: 46,
    g: 117,
    b: 182,
};

/// Bounding box `(min_x, min_y, max_x, max_y)` of a path item's points, in points.
fn path_bounds(commands: &[PathCommand]) -> (f64, f64, f64, f64) {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for pt in commands.iter().flat_map(PathCommand::points) {
        let (x, y) = (pt.x.points_f64(), pt.y.points_f64());
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    (min_x, min_y, max_x, max_y)
}

/// First four vertices of a single-quad stroke path, giving the diagonal's direction and
/// thickness.
fn first_quad_corners(commands: &[PathCommand]) -> Vec<Point> {
    commands
        .iter()
        .filter_map(|cmd| match cmd {
            PathCommand::MoveTo(pt) | PathCommand::LineTo(pt) => Some(*pt),
            _ => None,
        })
        .take(4)
        .collect()
}

/// Distance between two points in points.
fn dist_pt(a: Point, b: Point) -> f64 {
    let dx = a.x.points_f64() - b.x.points_f64();
    let dy = a.y.points_f64() - b.y.points_f64();
    dx.hypot(dy)
}

/// Lays out a table body with the `RoundsCenters` target quirk and returns the first page's
/// items.
fn layout_items(xml: &str, styles: &str) -> Vec<Item> {
    let target = on_base_with(|profile| profile.with_variant(RoundsCenters));
    let list = pass_with(xml, (styles, None), None, Numbering::default(), target).list;
    list.pages()[0].items().to_vec()
}

/// All `Item::Path` entries matching `color`, with their index in the display list.
fn paths_of(items: &[Item], color: Rgb) -> Vec<(usize, &[PathCommand])> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| match item {
            Item::Path(path) if path.color == color => Some((idx, path.commands.as_slice())),
            _ => None,
        })
        .collect()
}

#[test]
fn single_tl2br_and_tr2bl_paint_in_order_after_text_and_borders() {
    let cell = format!(
        r#"<w:tcPr><w:tcW w:w="3600" w:type="dxa"/>
           <w:tcBorders>
             <w:tl2br w:val="single" w:sz="12" w:color="7030A0"/>
             <w:tr2bl w:val="single" w:sz="8" w:color="00B050"/>
           </w:tcBorders>
           <w:shd w:val="clear" w:fill="FFF2CC"/></w:tcPr>{}"#,
        p("cell")
    );
    let xml = table(
        r#"<w:tblW w:w="3600" w:type="dxa"/>
           <w:tblBorders>
             <w:top w:val="single" w:sz="4" w:color="808080"/>
             <w:left w:val="single" w:sz="4" w:color="808080"/>
             <w:bottom w:val="single" w:sz="4" w:color="808080"/>
             <w:right w:val="single" w:sz="4" w:color="808080"/>
           </w:tblBorders>"#,
        &[3600],
        &[(r#"<w:trHeight w:val="420" w:hRule="exact"/>"#, &[&cell])],
    );
    let items = layout_items(&xml, NORMAL);
    let purple = paths_of(&items, PURPLE);
    let green = paths_of(&items, GREEN);
    assert_eq!(purple.len(), 1);
    assert_eq!(green.len(), 1);
    // tl2br paints before tr2bl, and both paint after shading, text, and surrounding borders.
    assert!(purple[0].0 < green[0].0);
    let last_text = items
        .iter()
        .rposition(|it| matches!(it, Item::Glyphs(_)))
        .expect("cell text");
    assert!(purple[0].0 > last_text);
    // Stroke thicknesses match snapped 12/8 = 1.44 pt and 8/8 = 0.96 pt.
    let p_corners = first_quad_corners(purple[0].1);
    let g_corners = first_quad_corners(green[0].1);
    assert!((dist_pt(p_corners[0], p_corners[3]) - 1.44).abs() < 0.02);
    assert!((dist_pt(g_corners[0], g_corners[3]) - 0.96).abs() < 0.02);
}

#[test]
fn dashed_diagonals_use_fixed_cosmetic_width_regardless_of_sz() {
    let make = |style: &str, sz: u32| {
        let cell = format!(
            r#"<w:tcPr><w:tcW w:w="3600" w:type="dxa"/>
               <w:tcBorders><w:tl2br w:val="{style}" w:sz="{sz}" w:color="C00000"/></w:tcBorders>
               </w:tcPr>{}"#,
            p("d")
        );
        table(
            r#"<w:tblW w:w="3600" w:type="dxa"/>"#,
            &[3600],
            &[(r#"<w:trHeight w:val="420" w:hRule="exact"/>"#, &[&cell])],
        )
    };
    let expected_unit = Length::from_emus(params::DIAGONAL_DASH_WIDTH_EMU)
        .expect("dash unit")
        .points_f64();
    for style in ["dotted", "dashed", "dotDash", "dotDotDash", "dashSmallGap"] {
        let thin = layout_items(&make(style, 4), NORMAL);
        let thick = layout_items(&make(style, 24), NORMAL);
        let thin_paths = paths_of(&thin, RED);
        let thick_paths = paths_of(&thick, RED);
        assert_eq!(thin_paths.len(), 1, "{style} sz=4");
        assert_eq!(thick_paths.len(), 1, "{style} sz=24");
        // Identical dash count and geometry regardless of w:sz.
        assert_eq!(thin_paths[0].1, thick_paths[0].1, "{style} width-invariant");
        let corners = first_quad_corners(thin_paths[0].1);
        assert!(
            (dist_pt(corners[0], corners[3]) - expected_unit).abs() < 0.01,
            "{style} thickness"
        );
    }
}

#[test]
fn double_diagonal_is_three_times_line_width_and_other_compounds_are_single() {
    let make = |style: &str| {
        let cell = format!(
            r#"<w:tcPr><w:tcW w:w="3600" w:type="dxa"/>
               <w:tcBorders><w:tl2br w:val="{style}" w:sz="12" w:color="7030A0"/></w:tcBorders>
               </w:tcPr>{}"#,
            p("c")
        );
        table(
            r#"<w:tblW w:w="3600" w:type="dxa"/>"#,
            &[3600],
            &[(r#"<w:trHeight w:val="480" w:hRule="exact"/>"#, &[&cell])],
        )
    };
    let dbl = layout_items(&make("double"), NORMAL);
    let dbl_c = first_quad_corners(paths_of(&dbl, PURPLE)[0].1);
    // sz=12 -> 1.44 pt snapped; double draws 3 * 1.44 = 4.32 pt.
    assert!((dist_pt(dbl_c[0], dbl_c[3]) - 4.32).abs() < 0.02);

    for style in ["triple", "thinThickSmallGap", "thickThinMediumGap", "inset"] {
        let items = layout_items(&make(style), NORMAL);
        let corners = first_quad_corners(paths_of(&items, PURPLE)[0].1);
        assert!(
            (dist_pt(corners[0], corners[3]) - 1.44).abs() < 0.02,
            "{style} should stroke at 1x line width"
        );
    }
}

#[test]
fn vmerge_restart_spans_merged_region_and_continuation_is_ignored() {
    let r1c1 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/><w:vMerge w:val="restart"/>
           <w:tcBorders><w:tl2br w:val="single" w:sz="12" w:color="C00000"/></w:tcBorders></w:tcPr>{}"#,
        p("top")
    );
    let r1c2 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/></w:tcPr>{}"#,
        p("r1c2")
    );
    let r2c1 = r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/><w:vMerge/>
           <w:tcBorders><w:tr2bl w:val="single" w:sz="12" w:color="00B050"/></w:tcBorders></w:tcPr><w:p/>"#;
    let r2c2 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/></w:tcPr>{}"#,
        p("r2c2")
    );
    let xml = table(
        r#"<w:tblW w:w="3600" w:type="dxa"/>"#,
        &[1800, 1800],
        &[
            (
                r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
                &[&r1c1, &r1c2],
            ),
            (
                r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
                &[r2c1, &r2c2],
            ),
        ],
    );
    let items = layout_items(&xml, NORMAL);
    let red = paths_of(&items, RED);
    let green = paths_of(&items, GREEN);
    assert_eq!(red.len(), 1);
    // Continuation cell diagonal is ignored.
    assert!(green.is_empty());
    // Merged diagonal spans both 20 pt rows (~40 pt tall).
    let (_, min_y, _, max_y) = path_bounds(red[0].1);
    assert!(
        (max_y - min_y) > 38.0,
        "expected ~40 pt span, got {}",
        max_y - min_y
    );
}

#[test]
fn rtl_bidi_visual_keeps_visual_diagonal_directions() {
    let c0 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/>
           <w:tcBorders><w:tl2br w:val="single" w:sz="12" w:color="C00000"/></w:tcBorders></w:tcPr>{}"#,
        p("c0")
    );
    let c1 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/>
           <w:tcBorders><w:tr2bl w:val="single" w:sz="12" w:color="2E75B6"/></w:tcBorders></w:tcPr>{}"#,
        p("c1")
    );
    let xml = table(
        r#"<w:tblW w:w="3600" w:type="dxa"/><w:bidiVisual/>"#,
        &[1800, 1800],
        &[(r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &[&c0, &c1])],
    );
    let items = layout_items(&xml, NORMAL);
    let red = paths_of(&items, RED);
    let blue = paths_of(&items, BLUE);
    assert_eq!(red.len(), 1);
    assert_eq!(blue.len(), 1);
    // In RTL, logical col 0 (red) sits to the right of logical col 1 (blue).
    let (r_min_x, _, _, _) = path_bounds(red[0].1);
    let (b_min_x, _, _, _) = path_bounds(blue[0].1);
    assert!(r_min_x > b_min_x);
    // Red tl2br still goes top-left -> bottom-right (c0.x < c1.x and c0.y < c1.y).
    let rc = first_quad_corners(red[0].1);
    assert!(rc[0].x < rc[1].x && rc[0].y < rc[1].y);
    // Blue tr2bl still goes top-right -> bottom-left (c0.x > c1.x and c0.y < c1.y).
    let bc = first_quad_corners(blue[0].1);
    assert!(bc[0].x > bc[1].x && bc[0].y < bc[1].y);
}

#[test]
fn table_style_tc_borders_cascade_and_cell_nil_cancels() {
    let styles = format!(
        r#"{NORMAL}
      <w:style w:type="table" w:styleId="Diag">
        <w:name w:val="Diag"/>
        <w:tcPr><w:tcBorders><w:tl2br w:val="single" w:sz="8" w:color="2E75B6"/></w:tcBorders></w:tcPr>
        <w:tblStylePr w:type="firstRow">
          <w:tcPr><w:tcBorders><w:tr2bl w:val="single" w:sz="12" w:color="7030A0"/></w:tcBorders></w:tcPr>
        </w:tblStylePr>
      </w:style>"#
    );
    let c0 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/></w:tcPr>{}"#,
        p("inherit")
    );
    let c1 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/>
           <w:tcBorders><w:tl2br w:val="nil"/></w:tcBorders></w:tcPr>{}"#,
        p("cancel")
    );
    let xml = table(
        r#"<w:tblStyle w:val="Diag"/><w:tblW w:w="3600" w:type="dxa"/>
           <w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="1" w:noVBand="1"/>"#,
        &[1800, 1800],
        &[(r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &[&c0, &c1])],
    );
    let items = layout_items(&xml, &styles);
    // Cell 0 inherits blue tl2br + purple firstRow tr2bl; Cell 1 cancels blue tl2br and keeps purple tr2bl.
    assert_eq!(paths_of(&items, BLUE).len(), 1);
    assert_eq!(paths_of(&items, PURPLE).len(), 2);
}

#[test]
fn spaced_table_diagonal_connects_spaced_cell_inner_corners() {
    let cell = format!(
        r#"<w:tcPr><w:tcW w:w="3600" w:type="dxa"/>
           <w:tcBorders>
             <w:top w:val="single" w:sz="12" w:color="404040"/>
             <w:left w:val="single" w:sz="12" w:color="404040"/>
             <w:bottom w:val="single" w:sz="12" w:color="404040"/>
             <w:right w:val="single" w:sz="12" w:color="404040"/>
             <w:tl2br w:val="single" w:sz="12" w:color="C00000"/>
           </w:tcBorders></w:tcPr>{}"#,
        p("spaced")
    );
    let xml = table(
        r#"<w:tblW w:w="3600" w:type="dxa"/><w:tblCellSpacing w:w="80" w:type="dxa"/>"#,
        &[3600],
        &[(r#"<w:trHeight w:val="480" w:hRule="exact"/>"#, &[&cell])],
    );
    let items = layout_items(&xml, NORMAL);
    let red = paths_of(&items, RED);
    assert_eq!(red.len(), 1);
    // Cell sits inset by 2 * 4 pt spacing + 1.44 pt border on each side inside the 180 pt column.
    let (min_x, _, max_x, _) = path_bounds(red[0].1);
    let span_x = max_x - min_x;
    assert!(
        span_x < 166.0 && span_x > 158.0,
        "expected spaced inner width ~161 pt, got {span_x}"
    );
}
