//! The lines that a table with cell spacing draws on the sides of a cell's own box that the
//! cell does not set (`SpacedBoxSides`).

use f_office_paint::{DisplayList, Item, Rgb};
use f_office_units::Length;

use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::SpacedBoxSides::{self, InsideLines, TableLines};

/// The color of the table's outer lines.
const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };

/// The color of the table's inside lines.
const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };

/// A rectangle of the page in length units: x, y, width and height.
type Place = (i64, i64, i64, i64);

/// The display list of a table with a cell spacing of `spacing` twips, two columns and two
/// rows, whose outer lines are red single lines of `outer` eighths, or absent when `outer` is
/// 0, and whose inside lines are blue single lines of `inside` eighths, or absent when `inside`
/// is 0, laid out under `sides`.
fn spaced_table(spacing: u32, (outer, inside): (u32, u32), sides: SpacedBoxSides) -> DisplayList {
    let line = |name: &str, size: u32, color: &str| {
        format!(r#"<w:{name} w:val="single" w:sz="{size}" w:color="{color}"/>"#)
    };
    let mut lines = String::new();
    if outer > 0 {
        for name in ["top", "left", "bottom", "right"] {
            lines += &line(name, outer, "FF0000");
        }
    }
    if inside > 0 {
        lines += &line("insideH", inside, "0000FF");
        lines += &line("insideV", inside, "0000FF");
    }
    let props = format!(
        r#"<w:tblCellSpacing w:w="{spacing}" w:type="dxa"/><w:tblBorders>{lines}</w:tblBorders>"#
    );
    let (a, b) = (p("a"), p("b"));
    let cells = [a.as_str(), b.as_str()];
    let body = table(&props, &[3000, 3000], &[("", &cells), ("", &cells)]) + &p("z");
    let target = on_base_with(|profile| profile.with_variant(sides));
    pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list
}

/// The rectangles of the first page whose color is `color`, in their order of painting.
fn rects(list: &DisplayList, color: Rgb) -> Vec<Place> {
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color == color => {
                Some([r.x, r.y, r.width, r.height].map(Length::units).into())
            }
            _ => None,
        })
        .collect()
}

/// The place of every glyph of the first page, in their order of painting.
fn glyphs(list: &DisplayList) -> Vec<(i64, i64)> {
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some(run.glyphs.iter().map(|g| (g.x.units(), g.y.units()))),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The left end of the leftmost and the right end of the rightmost rectangle of `color`.
fn ends(list: &DisplayList, color: Rgb) -> (i64, i64) {
    let places = rects(list, color);
    let left = places.iter().map(|&(x, _, _, _)| x).min().unwrap();
    let right = places.iter().map(|&(x, _, w, _)| x + w).max().unwrap();
    (left, right)
}

#[test]
fn draws_a_spaced_cell_s_sides_at_the_table_s_edges_with_the_inside_line() {
    let before = spaced_table(40, (12, 4), TableLines);
    let after = spaced_table(40, (12, 4), InsideLines);
    // The table's own outline stays; the boxes' sides at the table's edges leave the red lines
    // and take the blue inside lines, all as thick as the inside line.
    let (red_before, red_after) = (rects(&before, RED), rects(&after, RED));
    assert!(red_after.len() < red_before.len(), "{red_after:?}");
    assert!(red_after.iter().all(|place| red_before.contains(place)));
    let blue = rects(&after, BLUE);
    assert!(blue.len() > rects(&before, BLUE).len());
    let thickness = |&(_, _, w, h): &Place| w.min(h);
    assert!(
        blue.iter()
            .all(|place| thickness(place) == thickness(&blue[0]))
    );
}

#[test]
fn draws_no_side_of_a_spaced_cell_s_box_where_the_table_has_no_inside_line() {
    // Without inside lines the boxes draw nothing: the red lines are the table's outline alone,
    // which the earlier lines draw too, beside the boxes' red sides.
    let without = spaced_table(40, (12, 0), InsideLines);
    assert_eq!(rects(&without, BLUE), Vec::<Place>::new());
    let (outline, before) = (
        rects(&without, RED),
        rects(&spaced_table(40, (12, 0), TableLines), RED),
    );
    assert!(outline.iter().all(|place| before.contains(place)));
    assert!(outline.len() < before.len(), "{outline:?}");
}

#[test]
fn keeps_a_spaced_cell_s_side_inside_the_table_s_edge() {
    // With no spacing and no outer line, the first and the last column's sides lie inside the
    // table's edges, from the edges in, whatever their width; with a gap wider than the line
    // they reach out from the box, the thicker line farther.
    let at_zero = |inside| ends(&spaced_table(0, (0, inside), InsideLines), BLUE);
    assert_eq!(at_zero(12), at_zero(2));
    let spaced = |inside| ends(&spaced_table(80, (0, inside), InsideLines), BLUE);
    let (thick, thin) = (spaced(12), spaced(2));
    assert!(thick.0 < thin.0 && thick.1 > thin.1, "{thick:?} {thin:?}");
}

#[test]
fn keeps_the_text_of_a_spaced_cell_where_the_table_s_lines_put_it() {
    for (spacing, lines) in [(40, (12, 4)), (40, (12, 0)), (0, (0, 12)), (40, (24, 4))] {
        assert_eq!(
            glyphs(&spaced_table(spacing, lines, InsideLines)),
            glyphs(&spaced_table(spacing, lines, TableLines)),
            "{spacing}, {lines:?}"
        );
    }
}
