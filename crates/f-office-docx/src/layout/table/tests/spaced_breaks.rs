//! The own outline of a table with cell spacing where the table goes on to another page
//! (`SpacedTableBreaks`).

use f_office_paint::DisplayList;

use crate::layout::testing::{
    NORMAL, du, filler, find, marked, on_base_with, p, pass_with, rects, table,
};
use crate::numbering::Numbering;

/// The table's lines: a top line of 30 twips (12 eighths), a bottom line of 20 twips, side
/// lines of 15 twips and inside lines of 10 twips, with a cell spacing of 40 twips.
const SPACED: &str = r#"<w:tblCellSpacing w:w="40" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="12"/><w:left w:val="single" w:sz="6"/><w:bottom w:val="single" w:sz="8"/><w:right w:val="single" w:sz="6"/><w:insideH w:val="single" w:sz="4"/><w:insideV w:val="single" w:sz="4"/></w:tblBorders>"#;

/// Lays out `lead` lines, the last with a space of `after` twips after it, and a table of
/// [`SPACED`] with a first row of `a` and `b`, a second row with the row properties `second`
/// whose cells hold `c` and `lines` lines of `d`, and a third row of `e` and `f`.
fn spaced_table((lead, after): (usize, i64), (second, lines): (&str, usize)) -> DisplayList {
    let space = format!(r#"<w:spacing w:after="{after}"/>"#);
    let body = filler(lead - 1) + &marked(&space, "q");
    let long: String = (0..lines).map(|_| p("d")).collect();
    let rows: &[(&str, &[&str])] = &[
        ("", &[&p("a"), &p("b")]),
        (second, &[&p("c"), &long]),
        ("", &[&p("e"), &p("f")]),
    ];
    let body = body + &table(SPACED, &[2000, 4000], rows) + &p("z");
    let target = on_base_with(Clone::clone);
    pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list
}

/// The rectangles of a page that run across the table, from its left line to its right one.
fn across(list: &DisplayList, page: usize) -> Vec<(i64, i64, i64, i64)> {
    rects(list, page)
        .into_iter()
        .filter(|rect| rect.2 > du(5500))
        .collect()
}

#[test]
fn opens_the_part_at_a_page_top_with_the_table_s_top_line_around_each_page_part() {
    // The second row cannot split and moves whole to the next page. That page's part starts with
    // the table's top line at the page's top.
    let page = spaced_table((58, 0), ("<w:cantSplit/>", 10));
    assert_eq!(find(&page, 'c').0, 1);
    let tops = across(&page, 1).iter().filter(|r| r.1 == du(1440)).count();
    assert_eq!(tops, 1);
    // On the first page, the part has the table's top line and ends with its bottom line below the
    // first row.
    let first = across(&page, 0);
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(first[1].1 > find(&page, 'a').2);
}

#[test]
fn ends_the_part_of_a_split_row_with_the_lines_of_the_table_around_each_page_part() {
    // The second row splits. Each page's part opens and closes with a line of the table across it.
    let page = spaced_table((58, 0), ("", 20));
    assert_eq!(find(&page, 'e').0, 1);
    assert_eq!((across(&page, 0).len(), across(&page, 1).len()), (2, 2));
}
