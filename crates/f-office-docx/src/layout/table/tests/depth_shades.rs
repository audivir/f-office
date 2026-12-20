//! The shades in which a table with cell spacing draws its lines of the style `inset` and
//! `outset` (`DepthShades`), and the corners of its own outline.

use std::fmt::Write as _;

use f_office_paint::{DisplayList, Item, Rgb};
use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::DepthShades::{self, OneColor, SpacedTables};

/// The lines' color, `C00000`, which is their light shade.
const LIGHT: Rgb = Rgb { r: 192, g: 0, b: 0 };

/// The dark shade of the lines' color: each channel halved.
const DARK: Rgb = Rgb { r: 96, g: 0, b: 0 };

/// A cell spacing of 40 twips.
const SPACED: &str = r#"<w:tblCellSpacing w:w="40" w:type="dxa"/>"#;

/// A rectangle of the page in length units, as left, top, right and bottom, with its color.
type Colored = ([i64; 4], Rgb);

/// The rectangles of the lines of a table of one cell, in their order of painting, whose
/// table lines are all of `style`, 1.5 pt wide in `C00000`, with the table properties
/// `spacing`, laid out under `shades`.
fn lines_of(style: &str, spacing: &str, shades: DepthShades) -> Vec<Colored> {
    let mut sides = String::new();
    for side in ["top", "left", "bottom", "right"] {
        let _ = write!(
            sides,
            r#"<w:{side} w:val="{style}" w:sz="12" w:space="0" w:color="C00000"/>"#
        );
    }
    let props = format!("{spacing}<w:tblBorders>{sides}</w:tblBorders>");
    let cell = p("a");
    let body = table(&props, &[3000], &[("", &[cell.as_str()])]) + &p("z");
    let target = on_base_with(|profile| profile.with_variant(shades));
    let list: DisplayList =
        pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color == LIGHT || r.color == DARK => {
                let [x, y, width, height] = [r.x, r.y, r.width, r.height].map(Length::units);
                Some(([x, y, x + width, y + height], r.color))
            }
            _ => None,
        })
        .collect()
}

/// The color of the last of `rects` painted over the point `(x, y)`.
fn color_at(rects: &[Colored], (x, y): (i64, i64)) -> Option<Rgb> {
    rects
        .iter()
        .rev()
        .find(|([x0, y0, x1, y1], _)| (*x0..*x1).contains(&x) && (*y0..*y1).contains(&y))
        .map(|(_, color)| *color)
}

/// The colors that the lines show, each run of one color once, along a line through the
/// middle of the table from its left edge across when `across` holds, else from its top down.
fn runs(rects: &[Colored], across: bool) -> Vec<Rgb> {
    let left = rects.iter().map(|(r, _)| r[0]).min().unwrap_or(0);
    let top = rects.iter().map(|(r, _)| r[1]).min().unwrap_or(0);
    let right = rects.iter().map(|(r, _)| r[2]).max().unwrap_or(0);
    let bottom = rects.iter().map(|(r, _)| r[3]).max().unwrap_or(0);
    let (from, to) = if across { (left, right) } else { (top, bottom) };
    let mut seen: Vec<Option<Rgb>> = Vec::new();
    let mut at = from + DOT / 2;
    while at < to {
        let point = if across {
            (at, i64::midpoint(top, bottom))
        } else {
            (i64::midpoint(left, right), at)
        };
        let color = color_at(rects, point);
        if seen.last() != Some(&color) {
            seen.push(color);
        }
        at += DOT;
    }
    seen.into_iter().flatten().collect()
}

/// The middle of the outline's line of `rects` that is farthest out on one side: across
/// (wider than high) or down, and the first or the last by its place.
fn middle(rects: &[Colored], across: bool, last: bool) -> i64 {
    let lines = rects.iter().filter(|([x0, y0, x1, y1], _)| {
        let (width, height) = (x1 - x0, y1 - y0);
        if across {
            width > height
        } else {
            height > width
        }
    });
    let key = |r: &[i64; 4]| if across { r[1] } else { r[0] };
    let line = if last {
        lines.max_by_key(|(r, _)| key(r))
    } else {
        lines.min_by_key(|(r, _)| key(r))
    };
    let (r, _) = line.expect("a line of the outline");
    if across {
        i64::midpoint(r[1], r[3])
    } else {
        i64::midpoint(r[0], r[2])
    }
}

#[test]
fn shades_a_spaced_table_s_outline_as_its_style_says_and_its_cell_s_box_the_reverse() {
    // Across and down the middle: the outline's left or top line, the cell box's left or top
    // line, the cell box's right or bottom line and the outline's right or bottom line.
    for spacing in [SPACED, r#"<w:tblCellSpacing w:w="0" w:type="dxa"/>"#] {
        let outset = lines_of("outset", spacing, SpacedTables);
        let inset = lines_of("inset", spacing, SpacedTables);
        for across in [true, false] {
            assert_eq!(
                runs(&outset, across),
                [LIGHT, DARK, LIGHT, DARK],
                "{spacing}"
            );
            assert_eq!(
                runs(&inset, across),
                [DARK, LIGHT, DARK, LIGHT],
                "{spacing}"
            );
        }
    }
}

#[test]
fn draws_every_side_in_the_line_s_color_without_a_spacing_or_on_other_targets() {
    for (spacing, shades) in [("", SpacedTables), (SPACED, OneColor)] {
        let rects = lines_of("outset", spacing, shades);
        assert_ne!(rects, Vec::new());
        assert!(rects.iter().all(|(_, color)| *color == LIGHT), "{spacing}");
    }
}

#[test]
fn covers_the_corners_of_a_spaced_table_s_outline_with_its_lines_across() {
    // The top line, light, shows at both top corners, and the bottom line, dark, at both
    // bottom corners, over the left line, light, and the right line, dark.
    let rects = lines_of("outset", SPACED, SpacedTables);
    let (left, right) = (middle(&rects, false, false), middle(&rects, false, true));
    let (top, bottom) = (middle(&rects, true, false), middle(&rects, true, true));
    assert_eq!(color_at(&rects, (left, top)), Some(LIGHT));
    assert_eq!(color_at(&rects, (right, top)), Some(LIGHT));
    assert_eq!(color_at(&rects, (left, bottom)), Some(DARK));
    assert_eq!(color_at(&rects, (right, bottom)), Some(DARK));
}

#[test]
fn draws_three_d_table_borders_as_three_touching_shaded_bands_under_bands_quirk() {
    use crate::quirks::{CompoundTableLines, ThreeDBorders};

    let render = |style: &str, spacing: &str, quirk: ThreeDBorders| -> Vec<([i64; 4], Rgb)> {
        let mut sides = String::new();
        for side in ["top", "left", "bottom", "right"] {
            let _ = write!(
                sides,
                r#"<w:{side} w:val="{style}" w:sz="24" w:space="0" w:color="000000"/>"#
            );
        }
        let props = format!("{spacing}<w:tblBorders>{sides}</w:tblBorders>");
        let cell = p("a");
        let body = table(&props, &[3000], &[("", &[cell.as_str()])]) + &p("z");
        let target = on_base_with(|profile| {
            profile
                .with_variant(quirk)
                .with_variant(CompoundTableLines::WholeBorder)
        });
        pass_with(&body, (NORMAL, None), None, Numbering::default(), target)
            .list
            .pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) => {
                    let [x, y, width, height] = [r.x, r.y, r.width, r.height].map(Length::units);
                    Some(([x, y, x + width, y + height], r.color))
                }
                _ => None,
            })
            .collect()
    };

    let light = Rgb {
        r: 192,
        g: 192,
        b: 192,
    };
    let mid = Rgb {
        r: 96,
        g: 96,
        b: 96,
    };
    let dark = Rgb::BLACK;

    // Collapsed table under ThreeDBorders::Bands: 3 touching bands (light, mid, dark for emboss;
    // dark, mid, light for engrave) across both horizontal and vertical sides.
    let emboss = render("threeDEmboss", "", ThreeDBorders::Bands);
    let engrave = render("threeDEngrave", "", ThreeDBorders::Bands);
    assert_eq!(runs(&emboss, true), [light, mid, dark, light, mid, dark]);
    assert_eq!(runs(&emboss, false), [light, mid, dark, light, mid, dark]);
    assert_eq!(runs(&engrave, true), [dark, mid, light, dark, mid, light]);

    // Spaced table under ThreeDBorders::Bands: outline + cell box each keep 3 touching bands.
    let spaced = render("threeDEmboss", SPACED, ThreeDBorders::Bands);
    assert_eq!(
        runs(&spaced, true),
        [
            light, mid, dark, light, mid, dark, light, mid, dark, light, mid, dark
        ]
    );

    // Under ThreeDBorders::OneLine: collapses to a single black line.
    let one = render("threeDEmboss", "", ThreeDBorders::OneLine);
    assert_eq!(runs(&one, true), [dark, dark]);
}
