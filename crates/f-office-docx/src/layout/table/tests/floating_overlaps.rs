//! Floating tables of the body that move off the earlier floating tables of their page, where
//! one of two tables may not overlap the other (quirk `FloatingTableOverlap`).

use f_office_units::Length;

use crate::layout::testing::{NORMAL, p, pass_with, table, target_at};
use crate::numbering::Numbering;
use crate::quirks::FloatingTableOverlap;

/// `w:tblOverlap` that does not let a table overlap others.
const NEVER: &str = r#"<w:tblOverlap w:val="never"/>"#;

/// The top and the left edge of the text of each table's cell.
type Places = Vec<(Length, Length)>;

fn twips(twips: i64) -> Length {
    Length::from_units(twips * Length::UNITS_PER_TWIP)
}

/// A floating table of one row of exactly 460 twips, placed from the margins 900 twips down
/// and across as `across` says, `width` twips wide, with distances of 140 twips from the text
/// at its sides and none above and below, and `overlap` in its properties.
fn floating(across: &str, width: i64, overlap: &str) -> String {
    let props = format!(
        r#"<w:tblpPr w:leftFromText="140" w:rightFromText="140" w:vertAnchor="margin" w:horzAnchor="margin" {across} w:tblpY="900"/>{overlap}<w:tblW w:w="{width}" w:type="dxa"/>"#
    );
    let row = r#"<w:trHeight w:val="460" w:hRule="exact"/>"#;
    table(&props, &[width], &[(row, &[&p("a")])])
}

/// The top and the left edge of the text of each table's cell in the layout of `body` in mode
/// `mode`, where the floating tables lie as `overlap` says.
fn places(body: &str, mode: u32, overlap: FloatingTableOverlap) -> Places {
    let target = target_at(2880, |p| p.with_variant(overlap));
    let pass = pass_with(
        body,
        (NORMAL, Some(mode)),
        None,
        Numbering::default(),
        target,
    );
    pass.lines
        .iter()
        .filter(|line| line.cell.is_some())
        .map(|line| (line.top, line.column_left))
        .collect()
}

/// The places of [`places`] at each table's own place and where the tables move off each other.
fn both(body: &str, mode: u32) -> (Places, Places) {
    let placed = places(body, mode, FloatingTableOverlap::AtPlace);
    let moved = places(body, mode, FloatingTableOverlap::Moved);
    (placed, moved)
}

/// Two tables of 5,200 twips aligned left and right on the margins, whose widths pass the
/// width of the text, so that the second table's place lies on the first table.
fn left_and_right(overlap: &str) -> String {
    let first = floating(r#"w:tblpXSpec="left""#, 5200, overlap);
    first + &floating(r#"w:tblpXSpec="right""#, 5200, overlap) + &p("b")
}

#[test]
fn moves_a_table_without_room_beside_below_the_earlier_one_and_in_by_its_distance_from_mode_15() {
    let (placed, moved) = both(&left_and_right(NEVER), 15);
    assert_eq!(placed.len(), 2);
    // At its place the second table lies over the first one.
    assert_eq!(placed[1].0, placed[0].0);
    // It moves under the first table's row of 460 twips, and in from the right margin by its
    // distance of 140 twips.
    assert_eq!(moved[1].0 - moved[0].0, twips(460));
    assert_eq!(moved[1].1 - placed[1].1, twips(-140));
    assert_eq!(moved[0], placed[0]);
}

#[test]
fn moves_a_table_without_room_beside_below_the_earlier_one_at_its_place_across_before_mode_15() {
    let (placed, moved) = both(&left_and_right(NEVER), 14);
    assert_eq!(moved[1].0 - moved[0].0, twips(460));
    assert_eq!(moved[1].1, placed[1].1);
}

#[test]
fn moves_a_table_right_past_the_earlier_one_where_either_of_them_may_not_overlap() {
    // A table of 2,000 twips at the left and one placed 1,000 twips right of the margin on it.
    let body = |first: &str, second: &str| {
        let left = floating(r#"w:tblpXSpec="left""#, 2000, first);
        left + &floating(r#"w:tblpX="1000""#, 2000, second) + &p("b")
    };
    for (first, second) in [(NEVER, ""), ("", NEVER)] {
        let (_, moved) = both(&body(first, second), 15);
        // Its box starts where the first table's box ends: both tables' grid lines with their
        // distances of 140 twips between them.
        assert_eq!(moved[1].0, moved[0].0);
        assert_eq!(moved[1].1 - moved[0].1, twips(2000 + 140 + 140));
    }
    // Two tables that may both overlap others stay at their places.
    let (placed, moved) = both(&body("", ""), 15);
    assert_eq!(moved, placed);
}

#[test]
fn moves_a_table_without_room_right_left_of_the_earlier_one_from_mode_15() {
    // A table of 2,000 twips at the right and one placed on it, which has no room right of it.
    let body = floating(r#"w:tblpXSpec="right""#, 2000, NEVER)
        + &floating(r#"w:tblpX="6860""#, 2000, NEVER)
        + &p("b");
    let (_, moved) = both(&body, 15);
    assert_eq!(moved[1].0, moved[0].0);
    assert_eq!(moved[1].1 - moved[0].1, twips(-(2000 + 140 + 140)));
    // Before mode 15 only a table aligned right goes left, so this one moves down.
    let (placed, earlier) = both(&body, 14);
    assert_eq!(earlier[1].0 - earlier[0].0, twips(460));
    assert_eq!(earlier[1].1, placed[1].1);
}
