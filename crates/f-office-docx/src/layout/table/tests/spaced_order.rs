//! The order in which a table with cell spacing paints its own lines against the lines of its
//! cells (`SpacedOutlineOrder`).

use f_office_paint::DisplayList;

use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, rects, table};
use crate::numbering::Numbering;
use crate::quirks::SpacedOutlineOrder::{self, AfterCells, RowTopFirst};

/// Lays out a table of two rows of two cells, with a cell spacing of `spacing` twips, the
/// table's lines of 12 eighths and the inside lines of 4 eighths, and cell margins of 80 twips
/// above and below, under `order`.
fn spaced_table(spacing: i64, order: SpacedOutlineOrder) -> DisplayList {
    let props = format!(
        r#"<w:tblCellSpacing w:w="{spacing}" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="12"/><w:left w:val="single" w:sz="12"/><w:bottom w:val="single" w:sz="12"/><w:right w:val="single" w:sz="12"/><w:insideH w:val="single" w:sz="4"/><w:insideV w:val="single" w:sz="4"/></w:tblBorders><w:tblCellMar><w:top w:w="80" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/></w:tblCellMar>"#
    );
    let rows: &[(&str, &[&str])] = &[("", &[&p("a"), &p("b")]), ("", &[&p("c"), &p("d")])];
    let body = table(&props, &[2000, 4000], rows) + &p("z");
    let target = on_base_with(|profile| profile.with_variant(order));
    pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list
}

/// A rectangle in device dots, x, y, width and height, with its place in the order of painting.
type Placed = (usize, (i64, i64, i64, i64));

/// The pieces of the table's left line, the vertical rectangles furthest left, each with its
/// place in the order of painting, and the places of the other lines that start right of it.
fn left_line(list: &DisplayList) -> (Vec<Placed>, Vec<usize>) {
    let all = rects(list, 0);
    let left = all.iter().map(|r| r.0).min().unwrap_or(0);
    let pieces = (all.iter().copied().enumerate())
        .filter(|(_, r)| r.0 == left && r.3 > r.2)
        .collect();
    let inside = (all.iter().enumerate())
        .filter(|(_, r)| r.0 > left + r.2.min(r.3))
        .map(|(n, _)| n)
        .collect();
    (pieces, inside)
}

/// Asserts that the two pieces `pair` of a row's side line, its head and its rest, join and
/// cover the same dots as `one`, the row's side line in one rectangle, the head shorter.
fn assert_joined(pair: &[Placed], one: Placed) {
    let ((_, head), (_, rest), (_, one)) = (pair[0], pair[1], one);
    assert_eq!(head.1 + head.3, rest.1);
    assert_eq!((head.1, rest.1 + rest.3), (one.1, one.1 + one.3));
    assert!(head.3 > 0 && rest.3 > head.3);
}

#[test]
fn paints_the_side_lines_beside_each_row_s_top_before_the_cells_lines() {
    for spacing in [0, 40] {
        let (whole, cells) = left_line(&spaced_table(spacing, AfterCells));
        let (pieces, _) = left_line(&spaced_table(spacing, RowTopFirst));
        // After the cells' lines, the table's left line is one rectangle beside each row,
        // painted after every line of the row's cells.
        assert_eq!(whole.len(), 2, "spacing {spacing}");
        assert!(whole[0].0 > cells[0], "spacing {spacing}");
        // With the row's top first, each row's left line is two pieces that join, from the
        // row's top down to the text top of its first cell and from there down, and together
        // they cover the same dots as the one rectangle.
        assert_eq!(pieces.len(), 4, "spacing {spacing}");
        for (row, pair) in pieces.chunks(2).enumerate() {
            assert_joined(pair, whole[row]);
        }
    }
}

#[test]
fn paints_the_head_of_the_outline_before_and_its_rest_after_the_row_s_cells() {
    for spacing in [0, 40] {
        let list = spaced_table(spacing, RowTopFirst);
        let (pieces, inside) = left_line(&list);
        let all = rects(&list, 0);
        // The first row's head comes before every line of the first row's cells, and its rest
        // after them: the cells' lines of the first row lie between the two pieces.
        let (head, rest) = (pieces[0].0, pieces[1].0);
        let first_row: Vec<usize> = (inside.iter().copied())
            .filter(|&n| all[n].1 < pieces[2].1.1)
            .filter(|&n| n < pieces[2].0)
            .collect();
        assert!(!first_row.is_empty(), "spacing {spacing}");
        assert!(
            first_row.iter().any(|&n| head < n && n < rest),
            "spacing {spacing}"
        );
        // The left line's head comes first of all, then the table's top line across the table
        // at the row's top.
        let top = all[1];
        assert_eq!(head, 0, "spacing {spacing}");
        assert!(top.2 > top.3 && top.1 == pieces[0].1.1, "spacing {spacing}");
    }
}
