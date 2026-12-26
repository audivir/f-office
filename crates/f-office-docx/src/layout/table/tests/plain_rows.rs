//! The line that closes a table below a plain last row (`PlainRowClosing`).

use super::rects_600;
use crate::layout::testing::{NORMAL, p, pass_with, table, target_at};
use crate::numbering::Numbering;
use crate::quirks::{PlainRowClosing, TableLines};

/// The borders of a table whose every line is single, 1.5 pt (12.5 dots) wide and of the
/// color `auto`, with the closing line of the color `bottom`.
fn borders(bottom: &str) -> String {
    let line = r#"w:val="single" w:sz="12""#;
    format!(
        r#"<w:tblBorders><w:top {line}/><w:left {line}/><w:bottom {line} w:color="{bottom}"/><w:right {line}/><w:insideH {line}/><w:insideV {line}/></w:tblBorders>"#
    )
}

/// The rectangles of the first page of `body` in mode 15 at 600 dots per inch, with Word for
/// Windows' table lines and the closing line of `closing`.
fn rects(body: &str, closing: PlainRowClosing) -> Vec<(i64, i64, i64, i64)> {
    let target = target_at(600, |p| {
        p.with_variant(TableLines::RoundsCenters)
            .with_variant(closing)
    });
    rects_600(&pass_with(body, (NORMAL, Some(15)), None, Numbering::default(), target).list)
}

/// The top of the lowest line across of a table of one column of 2,000 twips (833 dots), in
/// dots: of the rectangles more than 800 dots wide.
fn closing_top(body: &str, closing: PlainRowClosing) -> i64 {
    rects(body, closing)
        .into_iter()
        .filter(|r| r.2 > 800)
        .map(|r| r.1)
        .max()
        .unwrap()
}

/// A table of one column of 2,000 twips with `borders` and a row of the exact height 404 twips
/// for each cell's properties of `cells`.
fn body(borders: &str, cells: &[&str]) -> String {
    let height = r#"<w:trHeight w:val="404" w:hRule="exact"/>"#;
    let cells: Vec<String> = cells
        .iter()
        .map(|props| format!("<w:tcPr>{props}</w:tcPr>{}", p("a")))
        .collect();
    let rows: Vec<[&str; 1]> = cells.iter().map(|cell| [cell.as_str()]).collect();
    let rows: Vec<(&str, &[&str])> = rows.iter().map(|row| (height, &row[..])).collect();
    table(borders, &[2000], &rows)
}

/// The top of the lowest line across of a table, in dots: of the rectangles more than 100 dots
/// wide and less than 40 dots high.
fn lowest_top(body: &str, closing: PlainRowClosing) -> i64 {
    rects(body, closing)
        .into_iter()
        .filter(|r| r.2 > 100 && r.3 < 40)
        .map(|r| r.1)
        .max()
        .unwrap()
}

/// A table of three columns of 700, 700 and 600 twips with `borders` and two rows of the exact
/// height 404 twips, whose cells take the cell properties of `upper` and `last` in turn.
fn three_columns(borders: &str, upper: [&str; 3], last: [&str; 3]) -> String {
    let height = r#"<w:trHeight w:val="404" w:hRule="exact"/>"#;
    let cells = |props: [&str; 3]| props.map(|props| format!("<w:tcPr>{props}</w:tcPr>{}", p("a")));
    let (upper, last) = (cells(upper), cells(last));
    let upper: Vec<&str> = upper.iter().map(String::as_str).collect();
    let last: Vec<&str> = last.iter().map(String::as_str).collect();
    table(
        borders,
        &[700, 700, 600],
        &[(height, &upper), (height, &last)],
    )
}

/// The cell properties that set the sides `sides` of a cell as single lines of `eighths`
/// eighths of a point.
fn sides(sides: &[&str], eighths: u32) -> String {
    let lines: Vec<String> = sides
        .iter()
        .map(|side| format!(r#"<w:{side} w:val="single" w:sz="{eighths}"/>"#))
        .collect();
    format!("<w:tcBorders>{}</w:tcBorders>", lines.concat())
}

#[test]
fn moves_the_closing_line_below_lines_of_one_width_between_the_cells() {
    // Every line between the cells is 0.5 pt wide, thinner than the table's other lines.
    let (first, middle, end) = (
        sides(&["right"], 4),
        sides(&["left", "right"], 4),
        sides(&["left"], 4),
    );
    let row = [first.as_str(), middle.as_str(), end.as_str()];
    let body = three_columns(&borders("auto"), row, row);
    assert_eq!(
        lowest_top(&body, PlainRowClosing::NearestWidth),
        lowest_top(&body, PlainRowClosing::DrawnWidth) - 1
    );
}

#[test]
fn keeps_the_closing_line_below_lines_of_two_widths_between_the_cells_or_across() {
    // The first two cells of each row share a side of 0.5 pt beside sides of 1.5 pt, and the
    // first cells of the two rows share a side of 0.25 pt beside sides of 1.5 pt.
    let (right, left) = (sides(&["right"], 4), sides(&["left"], 4));
    let column = [right.as_str(), left.as_str(), ""];
    let (bottom, top) = (sides(&["bottom"], 2), sides(&["top"], 2));
    for body in [
        three_columns(&borders("auto"), column, column),
        three_columns(
            &borders("auto"),
            [bottom.as_str(), "", ""],
            [top.as_str(), "", ""],
        ),
    ] {
        assert_eq!(
            lowest_top(&body, PlainRowClosing::NearestWidth),
            lowest_top(&body, PlainRowClosing::DrawnWidth),
            "{body}"
        );
    }
}

#[test]
fn starts_the_closing_line_below_a_plain_row_its_width_rounded_up_above_its_end() {
    // The row's bottom lies 404 twips below its top, at 768.33 dots, and the closing line ends
    // at the nearest dot of that bottom plus its width, 780.83, so at 781. Its width in whole
    // dots puts its top at 769; rounded to the nearest dot, a half up, 13 dots put it at 768,
    // drawn 12 dots thick. The side lines end at its top, and the corners fill it.
    let body = body(&borders("auto"), &[""]);
    let drawn = rects(&body, PlainRowClosing::DrawnWidth);
    let nearest = rects(&body, PlainRowClosing::NearestWidth);
    for line in [(612, 769, 822, 12), (600, 612, 12, 157), (600, 769, 12, 12)] {
        assert!(drawn.contains(&line), "{line:?} in {drawn:?}");
    }
    for line in [(612, 768, 822, 12), (600, 612, 12, 156), (600, 768, 12, 12)] {
        assert!(nearest.contains(&line), "{line:?} in {nearest:?}");
    }
}

#[test]
fn starts_the_closing_line_below_a_row_like_the_row_above_its_width_rounded_up() {
    let body = body(&borders("auto"), &["", ""]);
    assert_eq!(
        closing_top(&body, PlainRowClosing::NearestWidth),
        closing_top(&body, PlainRowClosing::DrawnWidth) - 1
    );
}

#[test]
fn keeps_the_closing_line_below_a_last_row_with_a_top_or_bottom_margin() {
    // The cell of the last row keeps 58 twips below or above its text, while a bottom margin of
    // the row above alone leaves the last row plain.
    let bottom = r#"<w:tcMar><w:bottom w:w="58" w:type="dxa"/></w:tcMar>"#;
    let top = r#"<w:tcMar><w:top w:w="58" w:type="dxa"/></w:tcMar>"#;
    for body in [
        body(&borders("auto"), &["", bottom]),
        body(&borders("auto"), &["", top]),
    ] {
        assert_eq!(
            closing_top(&body, PlainRowClosing::NearestWidth),
            closing_top(&body, PlainRowClosing::DrawnWidth),
            "{body}"
        );
    }
    let upper = body(&borders("auto"), &[bottom, ""]);
    assert_eq!(
        closing_top(&upper, PlainRowClosing::NearestWidth),
        closing_top(&upper, PlainRowClosing::DrawnWidth) - 1
    );
}

#[test]
fn keeps_the_closing_line_of_a_color_or_below_a_row_with_a_diagonal_or_other_sides() {
    // A black closing line, a cell of the last row that names a diagonal side as `nil`, and a
    // row above whose cell sets its left side at 3 pt each keep the line at its drawn width.
    let thick = r#"<w:tcBorders><w:left w:val="single" w:sz="24"/></w:tcBorders>"#;
    let diagonal = r#"<w:tcBorders><w:tl2br w:val="nil"/></w:tcBorders>"#;
    for body in [
        body(&borders("000000"), &["", ""]),
        body(&borders("auto"), &["", diagonal]),
        body(&borders("auto"), &[thick, ""]),
    ] {
        assert_eq!(
            closing_top(&body, PlainRowClosing::NearestWidth),
            closing_top(&body, PlainRowClosing::DrawnWidth),
            "{body}"
        );
    }
}
