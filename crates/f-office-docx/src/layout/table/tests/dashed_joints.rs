//! The joints of a table's dashed sides with sides of more than one line (quirk
//! `DashedTableJoints`).

use std::collections::HashMap;

use f_office_paint::{Item, Rgb};

use crate::grid::DOT;
use crate::layout::testing::{NORMAL, drawn_items, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::{
    BorderDashes, ClosingDashStart, DashedTableJoints, PagePartJunctions, TableJoints,
    TableJunctionSquares,
};

const BLUE: Rgb = Rgb {
    r: 0x00,
    g: 0x70,
    b: 0xC0,
};
const RED: Rgb = Rgb {
    r: 0xC0,
    g: 0x00,
    b: 0x00,
};
const GREEN: Rgb = Rgb {
    r: 0x00,
    g: 0xB0,
    b: 0x50,
};

/// A side `name` of the style `style`, `size` eighths of a point wide, in `color`.
fn side(name: &str, style: &str, size: u32, color: &str) -> String {
    format!(r#"<w:{name} w:val="{style}" w:sz="{size}" w:space="0" w:color="{color}"/>"#)
}

/// The color of each dot of the first page that the rectangles of a table of two rows of two
/// cells with the lines `sides` ink, the color of the last rectangle where several ink a dot,
/// on a target whose table lines are dashed, nest and meet as on the target with joined dashed
/// sides, and whose dashed sides meet sides of more than one line as `variant` says.
fn dots(sides: &[String], variant: DashedTableJoints) -> HashMap<(i64, i64), Rgb> {
    let (first, second) = (p("a"), p("b"));
    let cells = [first.as_str(), second.as_str()];
    let props = format!("<w:tblBorders>{}</w:tblBorders>", sides.concat());
    let body = table(&props, &[3000, 3000], &[("", &cells), ("", &cells)]) + &p("z");
    let target = on_base_with(|profile| {
        profile
            .with_variant(BorderDashes::DashesCellPieces)
            .with_variant(ClosingDashStart::Early)
            .with_variant(PagePartJunctions::Cut)
            .with_variant(TableJunctionSquares::Owned)
            .with_variant(TableJoints::Nested)
            .with_variant(variant)
    });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let mut out = HashMap::new();
    for item in drawn_items(&list.pages()[0]) {
        if let Item::Rect(r) = item {
            let [x, y, w, h] = [r.x, r.y, r.width, r.height].map(|v| v.units() / DOT);
            for i in x..x + w {
                for j in y..y + h {
                    out.insert((i, j), r.color);
                }
            }
        }
    }
    out
}

/// The rows of dots that hold a dot of `color`, top to bottom.
fn rows_of(dots: &HashMap<(i64, i64), Rgb>, color: Rgb) -> Vec<i64> {
    let mut rows: Vec<i64> = dots
        .iter()
        .filter(|(_, c)| **c == color)
        .map(|((_, j), _)| *j)
        .collect();
    rows.sort_unstable();
    rows.dedup();
    rows
}

/// The dots of the row `j`, left to right, with their colors.
fn row(dots: &HashMap<(i64, i64), Rgb>, j: i64) -> Vec<(i64, Rgb)> {
    let mut row: Vec<(i64, Rgb)> = dots
        .iter()
        .filter(|((_, y), _)| *y == j)
        .map(|((x, _), c)| (*x, *c))
        .collect();
    row.sort_unstable_by_key(|(x, _)| *x);
    row
}

/// The runs of touching dots of `color` in `row`, each its first dot and its length.
fn runs(row: &[(i64, Rgb)], color: Rgb) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    for &(x, c) in row {
        if c != color {
            continue;
        }
        match out.last_mut() {
            Some((start, length)) if *start + *length == x => *length += 1,
            _ => out.push((x, 1)),
        }
    }
    out
}

#[test]
fn double_lines_down_that_run_on_cross_a_dashed_line_across_whole() {
    // Double outer lines of 1 pt and dashed lines across inside, which end at the double lines
    // on the left and the right.
    let sides: Vec<String> = ["top", "left", "bottom", "right"]
        .iter()
        .map(|name| side(name, "double", 8, "0070C0"))
        .chain([side("insideH", "dashed", 6, "C00000")])
        .collect();
    let joined = dots(&sides, DashedTableJoints::Joined);
    let across = rows_of(&joined, RED);
    let middle = row(&joined, across[across.len() / 2]);
    // The four double lines run whole through the row of the dashed line, the dashes start at
    // the left box's inner edge, and no dash lies in the right box.
    let blue = runs(&middle, BLUE);
    let red = runs(&middle, RED);
    assert_eq!(blue.len(), 4);
    assert!(blue.iter().all(|b| b.1 == blue[0].1));
    assert_eq!(red.first().map(|r| r.0), Some(blue[1].0 + blue[1].1));
    assert_eq!(in_box(&middle, (blue[2].0, blue[3].0 + blue[3].1), RED), 0);
    // Crossed, the dashed line runs over the double lines and their gap.
    let crossed = dots(&sides, DashedTableJoints::Crossed);
    let across = rows_of(&crossed, RED);
    let middle = row(&crossed, across[across.len() / 2]);
    assert!(middle.iter().all(|d| d.1 != BLUE));
}

/// The dots of `color` in `row` from the dot `from` up to the dot `to`.
fn in_box(row: &[(i64, Rgb)], (from, to): (i64, i64), color: Rgb) -> usize {
    row.iter()
        .filter(|(x, c)| (from..to).contains(x) && *c == color)
        .count()
}

#[test]
fn a_dashed_line_down_that_runs_on_crosses_double_lines_across_whole() {
    let sides: Vec<String> = ["top", "left", "bottom", "right"]
        .iter()
        .map(|name| side(name, "dashed", 12, "0070C0"))
        .chain([side("insideH", "double", 6, "C00000")])
        .collect();
    // The first row of the upper line of the double lines across inside.
    let first_line = |variant| {
        let dots = dots(&sides, variant);
        row(&dots, rows_of(&dots, RED)[0])
    };
    // Joined, the dashed lines down fill the joints' boxes as solid bands, and the double line
    // starts at the left band's inner edge and has no dot in the right band.
    let line = first_line(DashedTableJoints::Joined);
    let blue = runs(&line, BLUE);
    let red = runs(&line, RED);
    assert_eq!(blue.len(), 2);
    assert_eq!(line.first().map(|d| d.1), Some(BLUE));
    assert_eq!(red.first().map(|r| r.0), Some(blue[0].0 + blue[0].1));
    assert_eq!(in_box(&line, (blue[1].0, blue[1].0 + blue[1].1), RED), 0);
    // Crossed, the double line runs over the bands.
    let line = first_line(DashedTableJoints::Crossed);
    assert!(line.iter().all(|d| d.1 != BLUE));
}

#[test]
fn double_lines_across_are_over_a_wider_dashed_line_down_at_a_cross() {
    // Double lines across inside of 2.25 pt cross a dashed line down of 3 pt.
    let sides: Vec<String> = ["top", "left", "bottom", "right"]
        .iter()
        .map(|name| side(name, "single", 4, "000000"))
        .chain([
            side("insideH", "double", 6, "C00000"),
            side("insideV", "dashed", 24, "00B050"),
        ])
        .collect();
    let green_in_gap = |variant| {
        let dots = dots(&sides, variant);
        let red = rows_of(&dots, RED);
        // The rows between the two lines of the double line across, where no line across is.
        let gap = red.windows(2).find(|pair| pair[1] > pair[0] + 1).unwrap();
        (gap[0] + 1..gap[1])
            .flat_map(|j| row(&dots, j))
            .filter(|d| d.1 == GREEN)
            .count()
    };
    assert_eq!(green_in_gap(DashedTableJoints::Joined), 0);
    assert!(green_in_gap(DashedTableJoints::Crossed) > 0);
}

#[test]
fn runs_a_closing_dashed_line_through_the_corner_of_double_lines_down() {
    // Dashed lines of 1.5 pt on the top and the bottom, double lines of 1 pt on the sides.
    let sides = [
        side("top", "dashed", 12, "0070C0"),
        side("left", "double", 8, "00B050"),
        side("bottom", "dashed", 12, "0070C0"),
        side("right", "double", 8, "00B050"),
    ];
    let first_runs = |variant| {
        let dots = dots(&sides, variant);
        let bottom = *rows_of(&dots, BLUE).last().unwrap();
        let left = dots.keys().map(|(x, _)| *x).min();
        let blue = runs(&row(&dots, bottom), BLUE);
        (left, blue[0], blue[1])
    };
    let (left, first, second) = first_runs(DashedTableJoints::Joined);
    // The first dash starts at the table's outer edge and is as long as the next one: the
    // corner draws no square.
    assert_eq!(Some(first.0), left);
    assert_eq!(first.1, second.1);
    // Crossed, the corner's box and the first dash after it make one longer run.
    let (_, first, second) = first_runs(DashedTableJoints::Crossed);
    assert!(first.1 > second.1);
}
