//! The room that half the outer left line of a table of automatic layout takes from its columns
//! from mode 15.

use f_office_units::Length;

use crate::layout::testing::{NORMAL, SINGLE, autofit_table, on_base_with, p, pass_with};
use crate::numbering::Numbering;
use crate::quirks::LeftLineRoom;

/// The left edge of the second column of a table without a width in mode 15 under the quirk
/// `room`. The first cell holds a line of words longer than the text column and the second the
/// one letter "b", and the outer lines are 6 eighths of a point (15 twips) wide.
fn second_column_left(room: LeftLineRoom) -> Option<Length> {
    let line = r#"w:val="single" w:sz="6""#;
    let props = format!(
        r#"<w:tblW w:w="0" w:type="auto"/><w:tblBorders><w:top {line}/><w:left {line}/><w:bottom {line}/><w:right {line}/><w:insideV {SINGLE}/></w:tblBorders>"#
    );
    let words = format!("a{}", " word".repeat(200));
    let (first, second) = (p(&words), p("b"));
    let body = autofit_table(&props, &[4000, 4000], &[("", &[&first, &second])]);
    let target = on_base_with(|profile| profile.with_variant(room));
    let pass = pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    );
    pass.lines
        .iter()
        .find(|line| line.cell.is_some_and(|cell| cell.column == 2))
        .map(|line| line.column_left)
}

#[test]
fn half_an_odd_left_line_takes_a_whole_twip_from_the_room_where_the_target_rounds_it_up() {
    // The first column edge lies 7.5 twips right of the indent under both variants. The room is
    // the text column less 8 twips on the right and 7.5 on the left under `Exact`, which the fit
    // rounds up to a whole twip, and less 8 on the left too under `UpToTwip`. The second cell
    // keeps its one letter, so the first column is one twip narrower under `UpToTwip`.
    let exact = second_column_left(LeftLineRoom::Exact).unwrap();
    let up_to_twip = second_column_left(LeftLineRoom::UpToTwip).unwrap();
    assert_eq!(
        exact - up_to_twip,
        Length::from_units(Length::UNITS_PER_TWIP)
    );
}
