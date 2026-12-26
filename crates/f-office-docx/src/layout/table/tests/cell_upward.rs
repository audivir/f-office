//! Floating drawings that a later paragraph of a table cell anchors and whose wrap reaches the
//! cell's earlier paragraphs. Where the target keeps every line of the cell out of such a wrap
//! (`CellUpwardWraps::AnyPlace`), a drawing placed down from the margin moves the earlier lines
//! beside it, as one placed from its paragraph does; elsewhere only the one placed from its
//! paragraph moves them (`CellUpwardWraps::FollowingText`).

use f_office_units::Length;

use crate::layout::testing::{AnchoredShape, SQUARE_WRAP, moves_between, p, table};
use crate::quirks::CellUpwardWraps;

/// One point in EMU.
const PT: i64 = 12_700;

/// A rectangle of 50 by 40 pt with square wrap at the cell's text column, placed down `down`
/// points from what `from` names.
fn rectangle((from, down): (&str, i64)) -> String {
    AnchoredShape {
        across: ("column", 0),
        down: (from, down * PT),
        size: (50 * PT, 40 * PT),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    }
    .drawing()
}

/// A table at the top of the body of one cell of 4,000 twips, whose first paragraph holds "a"
/// and whose second paragraph anchors `drawing` before "b", then the body line "z".
fn body(drawing: &str) -> String {
    let second = format!("<w:p><w:r>{drawing}</w:r><w:r><w:t>b</w:t></w:r></w:p>");
    let cell = p("a") + &second;
    table("", &[4000], &[("", &[cell.as_str()])]) + &p("z")
}

/// How far each of `chars` lies across, in units, and down, in dots, where every place down
/// takes the cell's second pass less where only a place that follows the text does, in
/// compatibility mode 15.
fn moves(body: &str, chars: &str) -> Vec<(i64, i64)> {
    let variants = (CellUpwardWraps::FollowingText, CellUpwardWraps::AnyPlace);
    moves_between(body, 15, variants, chars)
}

/// A drawing placed from the margin by an offset counts from the cell's text top on every
/// target, so that it lies beside the cell's first paragraph.
#[test]
fn moves_the_first_paragraph_beside_a_drawing_placed_from_the_margin() {
    let fifty = Length::from_points(50).unwrap().units();
    let moved = moves(&body(&rectangle(("margin", 0))), "abz");
    let (dx, dy) = moved[0];
    assert!((dx - fifty).abs() < fifty / 50, "{dx}");
    assert_eq!(dy, 0);
    assert_eq!(moved[1..], [(0, 0), (0, 0)]);
}

#[test]
fn keeps_the_lines_beside_a_drawing_placed_from_its_paragraph() {
    let moved = moves(&body(&rectangle(("paragraph", -30))), "abz");
    assert_eq!(moved, [(0, 0), (0, 0), (0, 0)]);
}
