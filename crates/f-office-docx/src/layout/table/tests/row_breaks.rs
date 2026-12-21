//! Page breaks before table rows: on a target that breaks before rows, a later row whose first
//! paragraph has `w:pageBreakBefore` starts a new page below the header rows that repeat there,
//! except from mode 15 below a row kept with it by `w:keepNext`.

use f_office_paint::DisplayList;

use crate::layout::testing::{
    NORMAL, filler, find, find_all, marked, on_base_with, pass_with, table,
};
use crate::numbering::Numbering;
use crate::quirks::RowPageBreaks;

const BREAK: &str = "<w:pageBreakBefore/>";
const KEEP: &str = "<w:keepNext/>";
const HEADER: &str = "<w:tblHeader/>";

/// Lays out `body` in compatibility mode `mode` with the variant `variant` of `RowPageBreaks`.
fn lay_out_rows(body: &str, mode: Option<u32>, variant: RowPageBreaks) -> DisplayList {
    let target = on_base_with(|profile| profile.with_variant(variant));
    pass_with(body, (NORMAL, mode), None, Numbering::default(), target).list
}

/// A table of one column of 2,000 twips, each row with the properties `row` and one paragraph
/// `text` with the marks `marks`.
fn one_column(rows: &[(&str, &str, &str)]) -> String {
    let cells: Vec<String> = rows
        .iter()
        .map(|&(_, marks, text)| marked(marks, text))
        .collect();
    let cells: Vec<[&str; 1]> = cells.iter().map(|cell| [cell.as_str()]).collect();
    let spec: Vec<(&str, &[&str])> = rows
        .iter()
        .zip(&cells)
        .map(|(&(row, _, _), cell)| (row, &cell[..]))
        .collect();
    table("", &[2000], &spec)
}

/// The page of the first glyph of each character of `chars` in `list`.
fn pages(list: &DisplayList, chars: &str) -> Vec<usize> {
    chars.chars().map(|ch| find(list, ch).0).collect()
}

#[test]
fn starts_a_page_at_a_page_break_before_a_later_row() {
    let body = marked("", "z")
        + &one_column(&[
            ("", "", "a"),
            ("", "", "b"),
            ("", BREAK, "c"),
            ("", "", "d"),
        ])
        + &marked("", "y");
    for mode in [None, Some(14), Some(15)] {
        let list = lay_out_rows(&body, mode, RowPageBreaks::RowStarts);
        assert_eq!(pages(&list, "zabcdy"), [0, 0, 0, 1, 1, 1], "{mode:?}");
        let earlier = lay_out_rows(&body, mode, RowPageBreaks::FirstRowOnly);
        assert_eq!(pages(&earlier, "zabcdy"), [0; 6], "{mode:?}");
    }
}

#[test]
fn repeats_the_header_rows_above_a_row_that_starts_a_page() {
    let body = marked("", "z") + &one_column(&[(HEADER, "", "h"), ("", "", "a"), ("", BREAK, "c")]);
    for mode in [Some(14), Some(15)] {
        let list = lay_out_rows(&body, mode, RowPageBreaks::RowStarts);
        let headers: Vec<usize> = find_all(&list, 'h').iter().map(|h| h.0).collect();
        assert_eq!(headers, [0, 1], "{mode:?}");
        assert_eq!(pages(&list, "ac"), [0, 1], "{mode:?}");
    }
}

#[test]
fn starts_no_page_at_a_page_break_after_the_first_paragraph_of_a_row() {
    let later = marked("", "c") + &marked(BREAK, "d");
    let other = marked(BREAK, "f");
    let rows: &[(&str, &[&str])] = &[
        ("", &[&marked("", "a"), &marked("", "b")]),
        ("", &[&later, &marked("", "e")]),
        ("", &[&marked("", "g"), &other]),
    ];
    let body = marked("", "z") + &table("", &[2000, 2000], rows);
    let list = lay_out_rows(&body, Some(15), RowPageBreaks::RowStarts);
    assert_eq!(pages(&list, "zabcdefg"), [0; 8]);
}

#[test]
fn starts_no_empty_page_for_a_row_that_moves_anyway() {
    // 63 lines end at 14040 twips, row `a` ends at 14240, and row `b` does not fit above 14400.
    let body = filler(63) + &one_column(&[("", "", "a"), ("", BREAK, "b")]);
    let list = lay_out_rows(&body, Some(15), RowPageBreaks::RowStarts);
    assert_eq!(pages(&list, "ab"), [0, 1]);
}

#[test]
fn holds_a_row_with_a_page_break_below_a_kept_row_from_mode_15() {
    let body = marked("", "z")
        + &one_column(&[
            ("", "", "a"),
            ("", KEEP, "b"),
            ("", BREAK, "c"),
            ("", "", "d"),
        ]);
    let modern = lay_out_rows(&body, Some(15), RowPageBreaks::RowStarts);
    assert_eq!(pages(&modern, "abcd"), [0, 0, 0, 0]);
    let older = lay_out_rows(&body, Some(14), RowPageBreaks::RowStarts);
    assert_eq!(pages(&older, "abcd"), [0, 0, 1, 1]);
}

#[test]
fn ends_a_chain_of_kept_rows_before_a_row_with_a_page_break_before_mode_15() {
    // 62 lines end at 13840 twips, and kept row `b` ends at 14240, where row `c` would not fit.
    // The chain from `b` ends before `c`, which starts the next page by its page break, so `b`
    // stays at the page's foot.
    let body = filler(62) + &one_column(&[("", "", "a"), ("", KEEP, "b"), ("", BREAK, "c")]);
    let list = lay_out_rows(&body, Some(14), RowPageBreaks::RowStarts);
    assert_eq!(pages(&list, "abc"), [0, 0, 1]);
}

#[test]
fn moves_header_rows_above_a_row_with_a_page_break_from_mode_15() {
    let body = marked("", "z") + &one_column(&[(HEADER, "", "h"), ("", BREAK, "c"), ("", "", "d")]);
    let headers =
        |list: &DisplayList| -> Vec<usize> { find_all(list, 'h').iter().map(|h| h.0).collect() };
    // From mode 15 the header row goes to the next page, where it stays at the top, and the row
    // with the page break starts the page after it below the repeated header row.
    let modern = lay_out_rows(&body, Some(15), RowPageBreaks::RowStarts);
    assert_eq!(headers(&modern), [1, 2]);
    assert_eq!(pages(&modern, "zcd"), [0, 2, 2]);
    // Below mode 15 the header row stays below `z` and repeats on the next page.
    let older = lay_out_rows(&body, Some(14), RowPageBreaks::RowStarts);
    assert_eq!(headers(&older), [0, 1]);
    assert_eq!(pages(&older, "zcd"), [0, 1, 1]);
}
