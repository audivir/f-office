//! Floating tables that hang on the text and leave no room beside them, in a cell of a row that
//! splits. Where floating tables break across pages (`FloatingTableBreaks::AcrossPages`), the
//! paragraph after such a table rises into the room that the table's offset leaves above it
//! while the table stays in one part of the cell, as in a row that does not split. A table
//! whose first row does not fit moves whole into the next part, its offset below that part's
//! top, and a table whose first rows fit breaks between the parts, with the paragraph after it
//! below its last part. A table placed down from the page, whose offset counts from the top of
//! the cell's text, stays in the cell's flow in such a row.

use f_office_paint::DisplayList;

use crate::layout::testing::{
    NORMAL, SINGLE, base, filler, find, find_all, lay_out_as, on_base_with, p, pass_with, rects,
    table,
};
use crate::numbering::Numbering;
use crate::quirks::{CellTableAnchors, FloatingTableBreaks};

/// The width of the outer table's one cell in twips.
const CELL: i64 = 9000;

/// The width of the cell's text in twips, between the cell margins of 108 twips.
const TEXT: i64 = CELL - 216;

/// A floating table that hangs on the text `down` twips below it, as wide as the cell's text,
/// with `rows` rows that each hold "i".
fn hanging(rows: usize, down: i64) -> String {
    let properties = format!(
        r#"<w:tblpPr w:leftFromText="141" w:rightFromText="141" w:vertAnchor="text" w:horzAnchor="margin" w:tblpY="{down}"/><w:tblW w:w="{TEXT}" w:type="dxa"/>"#
    );
    let line = p("i");
    let cells = [line.as_str()];
    let rows: Vec<(&str, &[&str])> = vec![("", &cells[..]); rows];
    table(&properties, &[TEXT], &rows)
}

/// A lined table of one cell that holds `blocks`, then the body line "z".
fn in_a_cell(blocks: &str) -> String {
    let borders = format!(
        "<w:tblBorders><w:top {SINGLE}/><w:left {SINGLE}/><w:bottom {SINGLE}/><w:right {SINGLE}/></w:tblBorders>"
    );
    table(&borders, &[CELL], &[("", &[blocks])]) + &p("z")
}

/// The layout of `body` in compatibility mode 15 where floating tables break across pages.
fn laid_out(body: &str) -> DisplayList {
    lay_out_as(body, None, 15, FloatingTableBreaks::AcrossPages)
}

/// The top in dots of the lowest line across the outer table on `page`.
fn foot(list: &DisplayList, page: usize) -> i64 {
    let wide = |r: &&(i64, i64, i64, i64)| r.2 > r.3 && r.2 > 100;
    rects(list, page)
        .iter()
        .filter(wide)
        .map(|r| r.1)
        .max()
        .unwrap_or(0)
}

/// The paragraph after the table stands in the room above it, right below the paragraph before
/// it, also where the cell's row goes on to the next page.
#[test]
fn puts_the_next_paragraph_above_the_table_in_a_row_that_splits() {
    let cell = |after: usize| in_a_cell(&(p("a") + &hanging(2, 400) + &p("b") + &filler(after)));
    let (whole, split) = (laid_out(&cell(0)), laid_out(&cell(80)));
    assert_eq!(find_all(&split, 'q').last().map(|q| q.0), Some(1));
    let places = |list: &DisplayList| ['a', 'i', 'b'].map(|ch| find(list, ch));
    assert_eq!(places(&split), places(&whole));
    let [(_, _, a), (_, _, i), (_, _, b)] = places(&split);
    assert_eq!(b - a, base(200) - base(0));
    assert!(b < i, "{b} {i}");
}

/// A table whose first row does not fit in the cell's part on the first page moves whole into
/// the next part, its offset below that part's top, where the paragraph after it starts the
/// part above it. The part on the first page ends at the bottom of the line before the table,
/// the descent of 8 dots below its baseline.
#[test]
fn moves_a_table_whose_first_row_does_not_fit_into_the_next_part() {
    let blocks = filler(62) + &p("a") + &hanging(2, 400) + &p("b");
    let list = laid_out(&in_a_cell(&blocks));
    let (a, i, b) = (find(&list, 'a'), find(&list, 'i'), find(&list, 'b'));
    assert_eq!((a.0, i.0, b.0), (0, 1, 1));
    assert!(
        (i.2 - b.2 - (base(400) - base(0))).abs() <= 1,
        "{} {}",
        i.2,
        b.2
    );
    let end = foot(&list, 0);
    assert!((end - a.2 - 8).abs() <= 1, "{end} {}", a.2);
}

/// A table whose first rows fit in the cell's part on the first page breaks between the parts,
/// and the paragraph after it follows its last part.
#[test]
fn breaks_a_table_whose_first_rows_fit_between_the_parts() {
    let list = laid_out(&in_a_cell(
        &(filler(55) + &p("a") + &hanging(10, 400) + &p("b")),
    ));
    let rows = find_all(&list, 'i');
    let (top_row, end_row) = (rows[0], rows[rows.len() - 1]);
    assert_eq!((top_row.0, end_row.0), (0, 1));
    let b = find(&list, 'b');
    assert_eq!(b.0, 1);
    assert_eq!(b.2 - end_row.2, base(200) - base(0));
}

/// The cell's part on the next page ends at its own last line, below none of the bottoms that
/// the content on the page before reached, such as that of a table there.
#[test]
fn ends_a_later_part_at_its_own_last_line() {
    let blocks = filler(30) + &p("a") + &hanging(5, 400) + &p("b") + &filler(40) + &p("e");
    let list = laid_out(&in_a_cell(&blocks));
    let e = find(&list, 'e');
    assert_eq!(e.0, 1);
    let below = foot(&list, 1) - e.2;
    assert!((0..base(200) - base(0)).contains(&below), "{below}");
}

/// A table of the cell placed down from the page, whose offset counts from the top of the cell's
/// text (`CellTableAnchors::CellTop`), after the paragraph that ends the cell's part on the first
/// page, stands below that paragraph and never over the text of that part.
#[test]
fn keeps_a_table_down_from_the_page_below_the_text_that_ends_a_part() {
    let properties = format!(
        r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="300"/><w:tblW w:w="{TEXT}" w:type="dxa"/>"#
    );
    let line = p("i");
    let cells = [line.as_str()];
    let from_page = table(&properties, &[TEXT], &[("", &cells[..]), ("", &cells[..])]);
    let blocks = filler(62) + &p("a") + &from_page + &p("b");
    let target = on_base_with(|profile| {
        profile
            .with_variant(CellTableAnchors::CellTop)
            .with_variant(FloatingTableBreaks::AcrossPages)
    });
    let pass = pass_with(
        &in_a_cell(&blocks),
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    );
    let (a, i) = (find(&pass.list, 'a'), find(&pass.list, 'i'));
    assert_eq!(a.0, 0);
    assert!((i.0, i.2) > (a.0, a.2), "{a:?} {i:?}");
}

/// A table in a later part of the cell stands its offset below the paragraph before it, also
/// where the cell starts low on the page before.
#[test]
fn hangs_a_table_in_a_later_part_from_its_own_paragraph() {
    let body = filler(50) + &in_a_cell(&(filler(20) + &p("a") + &hanging(2, 400) + &p("b")));
    let list = laid_out(&body);
    let (a, i) = (find(&list, 'a'), find(&list, 'i'));
    assert_eq!((a.0, i.0), (1, 1));
    assert!(
        (i.2 - a.2 - (base(600) - base(0))).abs() <= 1,
        "{} {}",
        i.2,
        a.2
    );
}
