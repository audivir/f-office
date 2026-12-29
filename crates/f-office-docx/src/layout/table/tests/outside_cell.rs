//! Floating drawings anchored in a table cell but laid out outside it (`layoutInCell` off,
//! before compatibility mode 15). Where the target lays them out in the flow that holds the
//! table (`OutsideCellDrawings::RowFlow`), a drawing placed from its paragraph counts from its
//! row's first top, and its square or top and bottom wrap moves each row that it meets across
//! into a gap beside it, or below it, and keeps the lines after the table out. Elsewhere it
//! stays in the cell's flow (`OutsideCellDrawings::CellFlow`).

use f_office_units::Length;

use crate::layout::testing::{AnchoredShape, SQUARE_WRAP, TIGHT_WRAP, moves_between, p, table};
use crate::quirks::OutsideCellDrawings;

/// One point in EMU.
const PT: i64 = 12_700;

/// A rectangle of `size` points laid out outside its cell, placed `across` and `down` points
/// from what each names, with the wrap `wrap`.
fn outside(
    (h, across): (&str, i64),
    (v, down): (&str, i64),
    size: (i64, i64),
    wrap: &str,
) -> String {
    AnchoredShape {
        across: (h, across * PT),
        down: (v, down * PT),
        size: (size.0 * PT, size.1 * PT),
        wrap,
        outline: None,
        text: None,
    }
    .drawing()
    .replacen("<wp:anchor ", r#"<wp:anchor layoutInCell="0" "#, 1)
}

/// Three body lines "p", a table of three cells of 100 pt at the margin with "a", "b" and "c"
/// in rows of at least 1 inch, the middle cell's paragraph anchoring `drawing` in the row
/// `anchor` of `rows`, the cells of a second row holding "d", "e" and "f", and four body lines
/// "w", "x", "y" and "z" after it.
fn body(drawing: &str, (rows, anchor): (usize, usize)) -> String {
    let row = r#"<w:trHeight w:val="1440" w:hRule="atLeast"/>"#;
    let middle = |text: &str, anchors: bool| {
        let drawing = if anchors { drawing } else { "" };
        format!("<w:p><w:r>{drawing}</w:r><w:r><w:t>{text}</w:t></w:r></w:p>")
    };
    let first = [p("a"), middle("b", anchor == 0), p("c")];
    let second = [p("d"), middle("e", anchor == 1), p("f")];
    let cells: Vec<[String; 3]> = [first, second].into_iter().take(rows).collect();
    let refs: Vec<[&str; 3]> = cells
        .iter()
        .map(|cells| [&*cells[0], &*cells[1], &*cells[2]])
        .collect();
    let rows: Vec<(&str, &[&str])> = refs.iter().map(|cells| (row, &cells[..])).collect();
    let mut out = "pqr"
        .chars()
        .map(|ch| p(&ch.to_string()))
        .collect::<String>();
    out += &table("", &[2000, 2000, 2000], &rows);
    out + &"wxyz"
        .chars()
        .map(|ch| p(&ch.to_string()))
        .collect::<String>()
}

/// How far each of `chars` lies across, in units, and down, in dots, in the row flow less in
/// the cell flow, in compatibility mode `mode`.
fn moves(body: &str, mode: u32, chars: &str) -> Vec<(i64, i64)> {
    let flows = (OutsideCellDrawings::CellFlow, OutsideCellDrawings::RowFlow);
    moves_between(body, mode, flows, chars)
}

/// 20 pt in units: the gap beside a drawing 30 pt left of the margin and 50 pt wide starts
/// 20 pt right of the margin.
fn twenty_points() -> i64 {
    Length::from_points(20).unwrap().units()
}

#[test]
fn moves_a_row_across_into_the_gap_beside_a_square_wrap() {
    let drawing = outside(("column", -30), ("paragraph", 10), (50, 30), SQUARE_WRAP);
    for mode in [12, 14] {
        let moved = moves(&body(&drawing, (1, 0)), mode, "abcpz");
        for (ch, (dx, dy)) in "abc".chars().zip(&moved) {
            assert!(
                (dx - twenty_points()).abs() < twenty_points() / 50,
                "{ch} {mode} {dx}"
            );
            assert_eq!(*dy, 0, "{ch} {mode}");
        }
        assert_eq!(moved[3..], [(0, 0), (0, 0)], "{mode}");
    }
}

#[test]
fn moves_only_the_rows_that_a_wrap_meets() {
    let drawing = outside(("column", -30), ("paragraph", 10), (50, 30), SQUARE_WRAP);
    let moved = moves(&body(&drawing, (2, 1)), 14, "abcdef");
    assert_eq!(moved[..3], [(0, 0); 3]);
    for (ch, (dx, dy)) in "def".chars().zip(&moved[3..]) {
        assert!(
            (dx - twenty_points()).abs() < twenty_points() / 50,
            "{ch} {dx}"
        );
        assert_eq!(*dy, 0, "{ch}");
    }
}

#[test]
fn moves_a_row_below_a_wrap_beside_which_no_gap_is_as_wide_as_the_table() {
    // A rectangle of 100 by 30 pt, 150 pt right of the margin and 120 pt down the page, over
    // the row, with square wrap and with top and bottom wrap: the row and the lines below it
    // go down.
    for wrap in [SQUARE_WRAP, "<wp:wrapTopAndBottom/>"] {
        let drawing = outside(("column", 150), ("page", 120), (100, 30), wrap);
        let moved = moves(&body(&drawing, (1, 0)), 14, "abcwzp");
        for (ch, (dx, dy)) in "abcwz".chars().zip(&moved) {
            assert_eq!(*dx, 0, "{ch}");
            assert!(*dy > 0, "{ch} {dy}");
        }
        assert_eq!(moved[5], (0, 0));
    }
}

#[test]
fn keeps_the_lines_after_the_table_out_of_the_wrap() {
    // A rectangle of 50 by 30 pt at the margin, 190 pt down the page, below the table: the
    // line "w" ends above it, and the line "x" beside it starts at its right edge.
    let drawing = outside(("column", 0), ("page", 190), (50, 30), SQUARE_WRAP);
    let moved = moves(&body(&drawing, (1, 0)), 14, "abcwx");
    assert_eq!(moved[..4], [(0, 0); 4]);
    // The line at the wrap edge starts on the edge's own dot.
    let (across, down) = moved[4];
    assert!((across - 50 * Length::UNITS_PER_POINT).abs() <= crate::grid::DOT / 2);
    assert_eq!(down, 0);
}

#[test]
fn leaves_the_rows_of_a_tight_wrap_and_of_mode_15_where_they_lie() {
    let tight = outside(("column", -30), ("paragraph", 10), (50, 30), TIGHT_WRAP);
    assert_eq!(moves(&body(&tight, (1, 0)), 14, "abcz"), [(0, 0); 4]);
    let square = outside(("column", -30), ("paragraph", 10), (50, 30), SQUARE_WRAP);
    assert_eq!(moves(&body(&square, (1, 0)), 15, "abcz"), [(0, 0); 4]);
}
