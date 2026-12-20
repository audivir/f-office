//! Where the text beside a floating table wraps (quirk `FloatingTableWrap`), with half the first
//! cell's left line on a whole twip (quirk `IndentLineRoom`).

use f_office_units::Length;

use crate::layout::testing::{p, pass_with, table, target_at};
use crate::numbering::Numbering;
use crate::quirks::{FloatingTableWrap, IndentLineRoom};

/// The place of the first glyph of the line beside a table at its frame's start, 3,600 twips
/// wide with left and right lines of size 6 and distances of 180 twips, and the left edge of its
/// cell's text, in mode 15 on a device of half twips whose floating tables wrap as `wrap` and
/// whose line halves take `room`.
fn beside(wrap: FloatingTableWrap, room: IndentLineRoom) -> (Option<Length>, Option<Length>) {
    let properties = r#"<w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="margin" w:tblpXSpec="left" w:tblpY="0"/><w:tblW w:w="3600" w:type="dxa"/><w:tblBorders><w:left w:val="single" w:sz="6"/><w:right w:val="single" w:sz="6"/></w:tblBorders>"#;
    let body = table(properties, &[3600], &[("", &[&p("a")])]) + &p("b");
    let target = target_at(2880, |p| p.with_variant(wrap).with_variant(room));
    let pass = pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
    let cell = pass.lines.iter().find(|line| line.cell.is_some());
    let text = pass.lines.iter().find(|line| line.cell.is_none());
    let start = text
        .and_then(|line| line.drawn.first())
        .map(|glyph| glyph.x);
    (start, cell.map(|line| line.column_left))
}

#[test]
fn wraps_beside_a_floating_table_past_its_line_and_its_start_line_on_a_whole_twip() {
    let half_twips = |halves: i64| Length::from_units(halves * Length::UNITS_PER_TWIP / 2);
    let (grid, cell) = beside(FloatingTableWrap::GridLines, IndentLineRoom::Exact);
    let (outer, outer_cell) = beside(FloatingTableWrap::OuterEdges, IndentLineRoom::Exact);
    let (whole, whole_cell) = beside(FloatingTableWrap::OuterEdges, IndentLineRoom::UpToTwip);
    // Half the right line, 7.5 twips, past the grid line; a distance of 180 twips is more than
    // the least distance.
    assert_eq!(outer.zip(grid).map(|(o, g)| o - g), Some(half_twips(15)));
    // Half the left line, 7.5 twips, goes to 8 twips for the text beside the table,
    assert_eq!(whole.zip(outer).map(|(w, o)| w - o), Some(half_twips(1)));
    // and the table keeps its place.
    assert!(cell.is_some());
    assert_eq!(outer_cell, cell);
    assert_eq!(whole_cell, cell);
}
