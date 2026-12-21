//! Rows of an exact height that start a page below no row of their table, after the rows before
//! them filled the page before (quirk `ExactPageRowTop`).

use f_office_units::Length;

use crate::layout::testing::{NORMAL, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::ExactPageRowTop;

/// A top line of 3 pt and lines of 0.5 pt between the rows, with no space beside them.
const BORDERS: &str = r#"<w:tblBorders><w:top w:val="single" w:sz="24" w:space="0" w:color="000000"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="000000"/></w:tblBorders>"#;

/// An exact height of 900 twips.
const EXACT: &str = r#"<w:trHeight w:val="900" w:hRule="exact"/>"#;

/// A height of at least 900 twips.
const AT_LEAST: &str = r#"<w:trHeight w:val="900" w:hRule="atLeast"/>"#;

/// The steps between the exact tops of the texts of the first three rows on the first two
/// pages of a table of 40 rows with the properties `row`, laid out in mode `mode` where the rows
/// that start a page are as `variant` says.
fn steps(row: &str, mode: u32, variant: ExactPageRowTop) -> [Vec<Length>; 2] {
    let cell = p("r");
    let cells: [&str; 1] = [&cell];
    let rows: Vec<(&str, &[&str])> = (0..40).map(|_| (row, &cells[..])).collect();
    let body = table(BORDERS, &[4000], &rows);
    let target = on_base_with(|profile| profile.with_variant(variant));
    let pass = pass_with(
        &body,
        (NORMAL, Some(mode)),
        None,
        Numbering::default(),
        target,
    );
    [0, 1].map(|page| {
        let tops: Vec<Length> = pass
            .lines
            .iter()
            .filter(|line| line.cell.is_some() && line.page == page)
            .map(|line| line.top)
            .take(3)
            .collect();
        tops.windows(2).map(|pair| pair[1] - pair[0]).collect()
    })
}

fn twips(twips: i64) -> Length {
    Length::from_units(twips * Length::UNITS_PER_TWIP)
}

#[test]
fn grows_the_first_exact_row_of_a_page_by_its_top_line_less_the_line_between_rows() {
    for mode in [14, 15] {
        // On each page the first row's text sits below the line of 3 pt and the second row's
        // text below the line of 0.5 pt. The table's first row holds its top line within its
        // exact height, so its text is 2.5 pt nearer the next row's text than the height.
        let [first, second] = steps(EXACT, mode, ExactPageRowTop::LineRoomAdded);
        assert_eq!(first, [twips(850), twips(900)], "{mode}");
        // The first row of the next page grows by the 2.5 pt between the two lines.
        assert_eq!(second, [twips(900), twips(900)], "{mode}");
        let within = steps(EXACT, mode, ExactPageRowTop::WithinHeight);
        assert_eq!(within, [first.clone(), first], "{mode}");
    }
}

#[test]
fn leaves_a_row_of_an_at_least_height_as_it_is() {
    for mode in [14, 15] {
        let grown = steps(AT_LEAST, mode, ExactPageRowTop::LineRoomAdded);
        let within = steps(AT_LEAST, mode, ExactPageRowTop::WithinHeight);
        assert_eq!(grown, within, "{mode}");
    }
}
