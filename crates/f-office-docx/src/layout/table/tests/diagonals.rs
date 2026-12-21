//! Table cell diagonal borders (`w:tl2br` and `w:tr2bl`).

use f_office_paint::{
    DisplayList, GroupPlaces, Item, Offset, PathCommand, Point, Rgb, Writer, WriterOffset,
};
use f_office_units::Length;

use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::params;
use crate::quirks::CheckBoxStrokes::MiddleLines;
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

/// Bounding box `(min_x, min_y, max_x, max_y)` of a path item's points in length units.
fn path_bounds(commands: &[PathCommand]) -> (Length, Length, Length, Length) {
    let mut min_x = Length::from_units(i64::MAX);
    let mut min_y = Length::from_units(i64::MAX);
    let mut max_x = Length::from_units(i64::MIN);
    let mut max_y = Length::from_units(i64::MIN);
    for pt in commands.iter().flat_map(PathCommand::points) {
        min_x = min_x.min(pt.x);
        min_y = min_y.min(pt.y);
        max_x = max_x.max(pt.x);
        max_y = max_y.max(pt.y);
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

/// Euclidean distance between two points in length units.
fn dist(a: Point, b: Point) -> Length {
    let dx = i128::from((a.x - b.x).units());
    let dy = i128::from((a.y - b.y).units());
    Length::from_units(i64::try_from((dx * dx + dy * dy).isqrt()).unwrap_or(i64::MAX))
}

/// Asserts two lengths agree within `tol_hundredths_pt` hundredths of a point.
fn assert_near(actual: Length, expected_hundredths_pt: i64, tol_hundredths_pt: i64, label: &str) {
    let expected = Length::from_units(expected_hundredths_pt * (Length::UNITS_PER_POINT / 100));
    let tol = Length::from_units(tol_hundredths_pt * (Length::UNITS_PER_POINT / 100));
    let diff = Length::from_units((actual - expected).units().abs());
    assert!(
        diff <= tol,
        "{label}: actual={} units, expected={} units, diff={} > tol={}",
        actual.units(),
        expected.units(),
        diff.units(),
        tol.units()
    );
}

/// Lays out a table body with the `RoundsCenters` target quirk and returns the first page's
/// items.
fn layout_items(xml: &str, styles: &str) -> Vec<Item> {
    let target = on_base_with(|profile| profile.with_variant(RoundsCenters));
    let list = pass_with(xml, (styles, None), None, Numbering::default(), target).list;
    list.pages()[0].items().to_vec()
}

/// All diagonal `Item::Path` entries matching `color`, with their top-level index in the display
/// list (unwrapping the placement group emitted by `stroke_diagonal`).
fn paths_of(items: &[Item], color: Rgb) -> Vec<(usize, &[PathCommand])> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| match item {
            Item::Path(path) if path.color == color => Some((idx, path.commands.as_slice())),
            Item::Group(group) => group.items.iter().find_map(|inner| match inner {
                Item::Path(path) if path.color == color => Some((idx, path.commands.as_slice())),
                _ => None,
            }),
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
    assert_near(dist(p_corners[0], p_corners[3]), 144, 2, "purple 1.44 pt");
    assert_near(dist(g_corners[0], g_corners[3]), 96, 2, "green 0.96 pt");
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
    let expected = Length::from_emus(params::DIAGONAL_DASH_WIDTH_EMU).expect("dash unit");
    let tol = Length::from_units(Length::UNITS_PER_POINT / 100);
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
        let actual = dist(corners[0], corners[3]);
        assert!(
            Length::from_units((actual - expected).units().abs()) <= tol,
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
    assert_near(dist(dbl_c[0], dbl_c[3]), 432, 2, "double 4.32 pt");

    for style in ["triple", "thinThickSmallGap", "thickThinMediumGap", "inset"] {
        let items = layout_items(&make(style), NORMAL);
        let corners = first_quad_corners(paths_of(&items, PURPLE)[0].1);
        assert_near(dist(corners[0], corners[3]), 144, 2, style);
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
    assert_eq!(green.len(), 0);
    // Merged diagonal spans both 20 pt rows (~40 pt tall).
    let (_, min_y, _, max_y) = path_bounds(red[0].1);
    assert!(
        max_y - min_y > Length::from_points(38).expect("38 pt"),
        "expected ~40 pt span"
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
        span_x > Length::from_points(158).expect("158 pt")
            && span_x < Length::from_points(166).expect("166 pt"),
        "expected spaced inner width ~161 pt"
    );
}

#[test]
fn diagonal_groups_take_page_offsets_on_middle_lines_target() {
    let c0 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/>
           <w:tcBorders><w:tl2br w:val="single" w:sz="12" w:color="C00000"/></w:tcBorders></w:tcPr>{}"#,
        p("solid")
    );
    let c1 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/>
           <w:tcBorders><w:tr2bl w:val="dashed" w:sz="12" w:color="2E75B6"/></w:tcBorders></w:tcPr>{}"#,
        p("dashed")
    );
    let xml = table(
        r#"<w:tblW w:w="3600" w:type="dxa"/>"#,
        &[1800, 1800],
        &[(r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &[&c0, &c1])],
    );
    let target = on_base_with(|profile| {
        profile
            .with_variant(RoundsCenters)
            .with_variant(MiddleLines)
    });
    let raw = pass_with(&xml, (NORMAL, None), None, Numbering::default(), target).list;
    let raw_items = raw.pages()[0].items();
    let solid_group = raw_items
        .iter()
        .find_map(|it| match it {
            Item::Group(g) if matches!(g.places, GroupPlaces::MiddleLines { .. }) => Some(g),
            _ => None,
        })
        .expect("solid diagonal in GroupPlaces::MiddleLines");
    let dashed_group = raw_items
        .iter()
        .find_map(|it| match it {
            Item::Group(g) if g.places == GroupPlaces::Points => Some(g),
            _ => None,
        })
        .expect("dashed diagonal in GroupPlaces::Points");
    assert_eq!(solid_group.items.len(), 1);
    assert_eq!(dashed_group.items.len(), 1);
    // Solid middle line has 2 endpoints before Writer::finish expands it.
    let Item::Path(raw_solid) = &solid_group.items[0] else {
        panic!("expected path inside MiddleLines group");
    };
    assert_eq!(raw_solid.commands.len(), 2);

    // Writer::finish shifts both solid and dashed diagonals by the page offsets and expands
    // the solid middle line to a 4-corner butt-capped quad.
    let shift = Length::from_points(1).expect("1 pt");
    let offset = WriterOffset::EveryPage(Offset::Share {
        share: i64::MAX,
        bias: shift.units(),
        step: 1,
    });
    let mut unshifted = DisplayList::new(raw.pages().to_vec());
    Writer::new(Length::from_units(1))
        .expect("writer")
        .finish(&mut unshifted);
    let mut shifted = DisplayList::new(raw.pages().to_vec());
    Writer::new(Length::from_units(1))
        .expect("writer")
        .with_horizontal_offset(offset)
        .with_vertical_offset(offset)
        .finish(&mut shifted);
    let (u_min_x, u_min_y, _, _) = path_bounds(paths_of(unshifted.pages()[0].items(), RED)[0].1);
    let (s_min_x, s_min_y, _, _) = path_bounds(paths_of(shifted.pages()[0].items(), RED)[0].1);
    assert_eq!(s_min_x - u_min_x, shift);
    assert_eq!(s_min_y - u_min_y, shift);
    let (base_dashed_x, base_dashed_y, _, _) =
        path_bounds(paths_of(unshifted.pages()[0].items(), BLUE)[0].1);
    let (moved_dashed_x, moved_dashed_y, _, _) =
        path_bounds(paths_of(shifted.pages()[0].items(), BLUE)[0].1);
    assert_eq!(moved_dashed_x - base_dashed_x, shift);
    assert_eq!(moved_dashed_y - base_dashed_y, shift);
}

#[test]
fn unmerged_last_row_diagonal_ends_at_drawn_bottom_border_while_vmerge_uses_snapped_bottom() {
    // Choose a fractional exact height (447 twips = 22.35 pt) where snap(bottom) rounds to one
    // device dot while bottom_parts(single sz=6) starts one dot lower (0.12 pt).
    let r1c0 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/><w:vMerge w:val="restart"/>
           <w:tcBorders><w:tl2br w:val="single" w:sz="12" w:color="2E75B6"/></w:tcBorders></w:tcPr>{}"#,
        p("vm")
    );
    let r1c1 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/></w:tcPr>{}"#,
        p("r1c1")
    );
    let r2c0 = r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/><w:vMerge/></w:tcPr><w:p/>"#;
    let r2c1 = format!(
        r#"<w:tcPr><w:tcW w:w="1800" w:type="dxa"/>
           <w:tcBorders><w:tl2br w:val="single" w:sz="12" w:color="C00000"/></w:tcBorders></w:tcPr>{}"#,
        p("unmerged")
    );
    let side = |tag: &str, sz: u32, color: &str| {
        format!(r#"<w:{tag} w:val="single" w:sz="{sz}" w:color="{color}"/>"#)
    };
    let tbl_pr = format!(
        r#"<w:tblW w:w="3600" w:type="dxa"/><w:tblBorders>{}{}{}{}{}{}</w:tblBorders>"#,
        side("top", 6, "404040"),
        side("left", 6, "404040"),
        side("bottom", 6, "404040"),
        side("right", 6, "404040"),
        side("insideH", 4, "A6A6A6"),
        side("insideV", 4, "A6A6A6"),
    );
    let xml = table(
        &tbl_pr,
        &[1800, 1800],
        &[
            (
                r#"<w:trHeight w:val="447" w:hRule="exact"/>"#,
                &[&r1c0, &r1c1],
            ),
            (
                r#"<w:trHeight w:val="447" w:hRule="exact"/>"#,
                &[r2c0, &r2c1],
            ),
        ],
    );
    let target = on_base_with(|profile| {
        profile
            .with_variant(RoundsCenters)
            .with_variant(MiddleLines)
    });
    let items = pass_with(&xml, (NORMAL, None), None, Numbering::default(), target)
        .list
        .pages()[0]
        .items()
        .to_vec();
    let bottom_border_top = items
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r) if r.width > Length::from_points(50).expect("50 pt") => Some(r.y),
            _ => None,
        })
        .max()
        .expect("bottom border rect");
    let unmerged_end_y = match paths_of(&items, RED)[0].1[1] {
        PathCommand::LineTo(pt) => pt.y,
        other => panic!("expected LineTo, got {other:?}"),
    };
    let vmerge_end_y = match paths_of(&items, BLUE)[0].1[1] {
        PathCommand::LineTo(pt) => pt.y,
        other => panic!("expected LineTo, got {other:?}"),
    };
    assert_eq!(unmerged_end_y, bottom_border_top);
    assert!(
        vmerge_end_y <= unmerged_end_y,
        "vMerge bottom ({}) must not exceed drawn bottom border top ({})",
        vmerge_end_y.units(),
        unmerged_end_y.units()
    );
}
