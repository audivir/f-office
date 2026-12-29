//! An inline table of the body against the wraps of floating drawings that start below its top,
//! inside its height. Where the target moves the table for them
//! (`InlineTableWraps::InsideHeight`), a square or top and bottom wrap moves, before
//! compatibility mode 15, each row that it meets across into a gap beside it or below it, and a
//! tight wrap nothing; from mode 15 any wrap moves the whole table, and on each page where the
//! table goes on, the table's part there, but where the table's first row does not fit below
//! the wrap, the table stays and its rows end their room on the page at the wrap's top.
//! Elsewhere (`InlineTableWraps::AtTop`) the table lies over it.

use std::fmt::Write as _;

use f_office_units::Length;

use crate::layout::testing::{
    AnchoredShape, LETTER, NORMAL, SQUARE_WRAP, TIGHT_WRAP, find, find_all, lay_out_as,
    moves_between, p, pass_with, table,
};
use crate::numbering::Numbering;
use crate::quirks::{GapTableWidths, InlineTableWraps};

/// One point in EMU.
const PT: i64 = 12_700;

/// A rectangle of 100 by 30 pt, `across` points right of the column and `down` points down the
/// page, with the wrap `wrap`.
fn rectangle(across: i64, down: i64, wrap: &str) -> String {
    rectangle_of(across, (down, 30), wrap)
}

/// A rectangle of 100 pt across and `height` points down, `across` points right of the column
/// and `down` points down the page, with the wrap `wrap`.
fn rectangle_of(across: i64, (down, height): (i64, i64), wrap: &str) -> String {
    AnchoredShape {
        across: ("column", across * PT),
        down: ("page", down * PT),
        size: (100 * PT, height * PT),
        wrap,
        outline: None,
        text: None,
    }
    .drawing()
}

/// Three body lines "p", "q" and "r", the second anchoring `drawing`, a table at the margin of
/// `cells` cells of 100 pt in `rows` rows of at least 1 inch, holding "a", "b" and "c" in its
/// first row and "d", "e" and "f" in its second, and four body lines "w", "x", "y" and "z".
fn body(drawing: &str, shape: (usize, usize)) -> String {
    body_with("", drawing, shape)
}

/// The body of [`body`] whose table has the properties `props`.
fn body_with(props: &str, drawing: &str, (cells, rows): (usize, usize)) -> String {
    let row = r#"<w:trHeight w:val="1440" w:hRule="atLeast"/>"#;
    let texts = [[p("a"), p("b"), p("c")], [p("d"), p("e"), p("f")]];
    let refs: Vec<Vec<&str>> = texts
        .iter()
        .take(rows)
        .map(|row| row.iter().take(cells).map(String::as_str).collect())
        .collect();
    let rows: Vec<(&str, &[&str])> = refs.iter().map(|cells| (row, &cells[..])).collect();
    let anchor = format!("<w:p><w:r>{drawing}</w:r><w:r><w:t>q</w:t></w:r></w:p>");
    let lines = |text: &str| {
        text.chars()
            .map(|ch| p(&ch.to_string()))
            .collect::<String>()
    };
    lines("p") + &anchor + &lines("r") + &table(props, &vec![2000; cells], &rows) + &lines("wxyz")
}

/// How far each of `chars` lies across, in units, and down, in dots, where the wraps inside
/// the table's height move it, less where they do not, in compatibility mode `mode`.
fn moves(body: &str, mode: u32, chars: &str) -> Vec<(i64, i64)> {
    let wraps = (InlineTableWraps::AtTop, InlineTableWraps::InsideHeight);
    moves_between(body, mode, wraps, chars)
}

#[test]
fn moves_the_rows_that_a_wrap_inside_the_table_meets_before_mode_15() {
    // A rectangle 200 pt down the page meets the second row only, and no gap beside it is as
    // wide as the table: the first row stays, the second row and the lines after the table go
    // down.
    for wrap in [SQUARE_WRAP, "<wp:wrapTopAndBottom/>"] {
        let moved = moves(&body(&rectangle(150, 200, wrap), (3, 2)), 14, "abcdefzr");
        assert_eq!(moved[..3], [(0, 0); 3]);
        for (ch, (dx, dy)) in "defz".chars().zip(&moved[3..7]) {
            assert_eq!(*dx, 0, "{ch}");
            assert!(*dy > 0, "{ch} {dy}");
        }
        assert_eq!(moved[7], (0, 0));
    }
}

#[test]
fn moves_the_whole_table_from_mode_15() {
    let moved = moves(
        &body(&rectangle(150, 200, SQUARE_WRAP), (3, 2)),
        15,
        "abcdefr",
    );
    let down = moved[0].1;
    assert!(down > 0, "{down}");
    // The rows of the moved table may round to dots of their own, one dot apart.
    for (ch, (dx, dy)) in "abcdef".chars().zip(&moved) {
        assert_eq!(*dx, 0, "{ch}");
        assert!((dy - down).abs() <= 1, "{ch} {dy} {down}");
    }
    assert_eq!(moved[6], (0, 0));
}

#[test]
fn moves_a_narrow_table_across_into_the_gap_beside_the_wrap() {
    // A rectangle at the margin, 140 pt down the page, over the row of a table of 200 pt: the
    // gap right of it is wide enough, so the row moves right by the rectangle's width.
    let hundred = Length::from_points(100).unwrap().units();
    for mode in [14, 15] {
        let moved = moves(&body(&rectangle(0, 140, SQUARE_WRAP), (2, 1)), mode, "abz");
        for (ch, (dx, dy)) in "ab".chars().zip(&moved) {
            assert!((dx - hundred).abs() < hundred / 100, "{ch} {mode} {dx}");
            assert_eq!(*dy, 0, "{ch} {mode}");
        }
        assert_eq!(moved[2], (0, 0), "{mode}");
    }
}

#[test]
fn leaves_the_rows_over_a_tight_wrap_inside_them_before_mode_15() {
    let moved = moves(&body(&rectangle(150, 140, TIGHT_WRAP), (3, 1)), 14, "abcz");
    assert_eq!(moved, [(0, 0); 4]);
}

#[test]
fn moves_the_whole_table_below_a_tight_wrap_inside_it_from_mode_15() {
    let square = moves(&body(&rectangle(150, 140, SQUARE_WRAP), (3, 1)), 15, "abcz");
    let tight = moves(&body(&rectangle(150, 140, TIGHT_WRAP), (3, 1)), 15, "abcz");
    assert!(tight[0].1 > 0, "{tight:?}");
    assert_eq!(tight, square);
}

#[test]
fn moves_the_part_of_the_table_on_each_page_below_a_wrap_inside_it_from_mode_15() {
    // The header's rectangle from 650 to 680 pt lies inside the body of every page of 72 to
    // 720 pt. A table of 20 rows of at least half an inch moves below it on the first page and
    // keeps one row there; on each later page its part, which runs past the rectangle's top,
    // moves below it again and keeps one row, until the rows left end above the rectangle.
    // From the fifth page the 16 rows left, of 36 pt each, end at 648 pt, above the rectangle.
    let mut expected = vec![0, 1, 2, 3];
    expected.resize(20, 4);
    assert_eq!(
        long_pages((650, 30), InlineTableWraps::InsideHeight),
        expected
    );
    assert_eq!(long_pages((650, 30), InlineTableWraps::AtTop)[1], 0);
}

/// How far "b" lies right of "a", in units, in the layout of `body` in mode 15 where the wraps
/// inside an inline table's height move it and a table moved into a gap keeps the widths that
/// `widths` says.
fn cell_step(body: &str, widths: GapTableWidths) -> i64 {
    let target = crate::layout::testing::on_base_with(|p| {
        p.with_variant(InlineTableWraps::InsideHeight)
            .with_variant(widths)
    });
    let list = pass_with(body, (NORMAL, Some(15)), None, Numbering::default(), target).list;
    find(&list, 'b').1 - find(&list, 'a').1
}

#[test]
fn keeps_the_widths_of_a_table_that_a_wrap_moves_into_a_gap_where_the_target_does() {
    // A table half the column wide, of two cells, beside a rectangle 300 pt right of the
    // column: the gap left of the rectangle holds the table but is narrower than half the
    // column.
    let half = r#"<w:tblW w:w="2500" w:type="pct"/>"#;
    let beside = body_with(half, &rectangle(300, 140, SQUARE_WRAP), (2, 1));
    let alone = cell_step(&body_with(half, "", (2, 1)), GapTableWidths::Column);
    assert_eq!(cell_step(&beside, GapTableWidths::Column), alone);
    let narrowed = cell_step(&beside, GapTableWidths::Gap);
    assert!(narrowed < alone, "{narrowed} {alone}");
}

/// The page of each row of a table of 20 rows of at least half an inch, holding "a" to "t",
/// after the body line "z", in mode 15 under a header that anchors a rectangle of 100 pt across,
/// 150 pt right of the column, from `down` points down the page and `height` points tall, where
/// the wraps inside an inline table's height move it as `wraps` says.
fn long_pages(place: (i64, i64), wraps: InlineTableWraps) -> Vec<usize> {
    let header = in_header(&rectangle_of(150, place, SQUARE_WRAP));
    let letters: Vec<String> = ('a'..='t').map(|ch| p(&ch.to_string())).collect();
    let cells: Vec<&str> = letters.iter().map(String::as_str).collect();
    let row = r#"<w:trHeight w:val="720" w:hRule="atLeast"/>"#;
    let rows: Vec<(&str, &[&str])> = cells
        .iter()
        .map(|cell| (row, std::slice::from_ref(cell)))
        .collect();
    let body = p("z") + &table("", &[6000], &rows) + LETTER;
    let list = lay_out_as(&body, Some(&header), 15, wraps);
    ('a'..='t').map(|ch| find_all(&list, ch)[0].0).collect()
}

/// The header's paragraph that anchors `drawing`.
fn in_header(drawing: &str) -> String {
    format!("<w:p><w:r>{drawing}</w:r></w:p>")
}

#[test]
fn leaves_the_table_where_no_room_is_left_below_a_wrap_inside_it_from_mode_15() {
    // The rectangle from 700 to 730 pt lies across the bottom of the body at 720 pt. The table
    // keeps its first 17 rows on the first page, above the rectangle, as it does where the wrap
    // does not move it.
    let inside = long_pages((700, 30), InlineTableWraps::InsideHeight);
    assert_eq!(inside[0], 0);
    assert_eq!(inside, long_pages((700, 30), InlineTableWraps::AtTop));
}

#[test]
fn leaves_the_table_where_its_first_row_does_not_fit_below_a_wrap_from_mode_15() {
    // The rectangle from 708 to 718 pt lies below the 17 rows of the first page, and less room
    // than a row is left below it. The table stays where it lies, with no row below the body.
    let inside = long_pages((708, 10), InlineTableWraps::InsideHeight);
    assert_eq!(inside[0], 0);
    assert_eq!(inside, long_pages((708, 10), InlineTableWraps::AtTop));
}

#[test]
fn moves_the_row_that_a_wrap_meets_where_the_table_stays_from_mode_15() {
    // The rectangle from 690 to 720 pt meets the last of the rows that fit on the first page.
    // The table stays where it lies, and that row moves to the second page.
    let at_top = long_pages((690, 30), InlineTableWraps::AtTop);
    let last = at_top.iter().filter(|&&page| page == 0).count();
    let mut expected = at_top.clone();
    if let Some(page) = expected.get_mut(last - 1) {
        *page = 1;
    }
    assert_eq!(
        long_pages((690, 30), InlineTableWraps::InsideHeight),
        expected
    );
}

/// A floating table of 100 by 100 pt, 150 pt right of the margin and from 300 pt down the
/// page, and a table at the margin of three cells of 100 pt whose first row has the properties
/// `row` and holds "a" and 39 lines "k" in its first cell and "b" and "c" in the others, and
/// whose second row holds "d", "e" and "g".
fn floating_and_tall_row(row: &str) -> (String, String) {
    let floating = table(
        r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpX="3000" w:tblpY="6000"/><w:tblW w:w="2000" w:type="dxa"/>"#,
        &[2000],
        &[(r#"<w:trHeight w:val="2000" w:hRule="exact"/>"#, &[&p("f")])],
    );
    let first = p("a") + &p("k").repeat(39);
    let rows: [(&str, &[&str]); 2] = [
        (row, &[&first, &p("b"), &p("c")]),
        ("", &[&p("d"), &p("e"), &p("g")]),
    ];
    (floating, table("", &[2000; 3], &rows))
}

/// The pages of the first lines of the two rows of the table of [`floating_and_tall_row`],
/// whose first row cannot split, after the body lines "p" and "r", in mode 15, where the wraps
/// inside an inline table's height move it as `wraps` says. The floating table lies inside
/// the first row, whose lines are too many to fit below it.
fn cant_split_pages(wraps: InlineTableWraps) -> (usize, usize) {
    let (floating, tall) = floating_and_tall_row("<w:cantSplit/>");
    let body = p("p") + &floating + &p("r") + &tall;
    let list = lay_out_as(&body, None, 15, wraps);
    (find(&list, 'a').0, find(&list, 'd').0)
}

#[test]
fn moves_a_first_row_that_cannot_split_below_a_floating_table_from_mode_15() {
    // The first row's minimum height fits below the floating table, so the table moves below
    // it as where the wraps inside its height do not move it, and the row, whose whole height
    // does not fit there, goes on to the second page.
    let inside = cant_split_pages(InlineTableWraps::InsideHeight);
    assert_eq!(inside, (1, 1));
    assert_eq!(inside, cant_split_pages(InlineTableWraps::AtTop));
}

/// The glyphs "a", "k" and "d" of the table of [`floating_and_tall_row`], whose first row can
/// split, in mode 15 where the wraps inside an inline table's height move it, under the
/// header's rectangle of 100 by 50 pt with top and bottom wrap, 150 pt right of the column and
/// from 690 pt down the page, across the body's bottom at 720 pt. The table opens the body
/// after the floating table where `top`, and follows the body line "p" otherwise.
fn band_rows(top: bool) -> [Vec<(usize, i64, i64)>; 3] {
    let header = in_header(&rectangle_of(150, (690, 50), "<wp:wrapTopAndBottom/>"));
    let (floating, tall) = floating_and_tall_row("");
    let before = if top { String::new() } else { p("p") };
    let body = before + &floating + &tall + LETTER;
    let list = lay_out_as(&body, Some(&header), 15, InlineTableWraps::InsideHeight);
    [
        find_all(&list, 'a'),
        find_all(&list, 'k'),
        find_all(&list, 'd'),
    ]
}

#[test]
fn ends_the_rows_above_a_wrap_across_the_body_bottom_below_a_floating_table_from_mode_15() {
    // The floating table moves the table below it, and the rectangle, below which no row fits,
    // ends the first row's part on the first page at its top: the row splits there and goes on
    // on the second page, with the second row after it. At the top of the page the rectangle,
    // which lies lower, leaves the table where the floating table moved it.
    let dots = |points: i64| Length::from_points(points).unwrap().units() / crate::grid::DOT;
    for top in [true, false] {
        let [a, k, d] = band_rows(top);
        let (page, _, baseline) = a[0];
        assert_eq!(page, 0, "{top}");
        assert!(baseline > dots(400), "{top} {baseline}");
        let here: Vec<_> = k.iter().filter(|&&(page, _, _)| page == 0).collect();
        assert!(!here.is_empty(), "{top}");
        assert!(
            here.iter().all(|&&(_, _, y)| y < dots(690)),
            "{top} {here:?}"
        );
        assert!(k.iter().any(|&(page, _, _)| page == 1), "{top}");
        assert_eq!(d[0].0, 1, "{top}");
    }
}

/// Exact 10 pt line paragraph in Arial 8.5 pt.
fn exact_line(text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="17"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// Filler cell with `count` 10 pt `"q"` lines followed by a 3-line `X / Y / Z` paragraph.
fn tall_xyz_cell(count: usize) -> String {
    const XYZ: &str = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="17"/></w:rPr><w:t>X</w:t><w:br/><w:t>Y</w:t><w:br/><w:t>Z</w:t></w:r></w:p>"#;
    exact_line("q").repeat(count) + XYZ
}

/// Full-width header shape at `(top_pt, height_pt)` down the page with `wrap`.
fn full_width_header_wrap((top_pt, height_pt): (i64, i64), wrap: &str) -> String {
    let drawing = AnchoredShape {
        across: ("margin", 0),
        down: ("page", top_pt * PT),
        size: (468 * PT, height_pt * PT),
        wrap,
        outline: None,
        text: None,
    }
    .drawing();
    in_header(&drawing)
}

/// Single-column full-width table holding `rows`, each `(tr_pr, cell_body)`, followed by `"E"`.
fn full_width_table(rows: &[(&str, &str)]) -> String {
    let mut rows_xml = String::new();
    for (tr_pr, cell) in rows {
        let _ = write!(
            rows_xml,
            r#"<w:tr>{tr_pr}<w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/></w:tcPr>{cell}</w:tc></w:tr>"#
        );
    }
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="9360"/></w:tblGrid>{rows_xml}</w:tbl>{}{LETTER}"#,
        exact_line("E")
    )
}

/// Lays out `body` with `header` in compatibility mode 14 under `InlineTableWraps::InsideHeight`.
fn mode_14_inside(body: &str, header: &str) -> f_office_paint::DisplayList {
    lay_out_as(body, Some(header), 14, InlineTableWraps::InsideHeight)
}

#[test]
fn mode_14_page_starting_tall_row_above_header_foot_band_splits_without_overflow() {
    let header = full_width_header_wrap((665, 70), "<wp:wrapTopAndBottom/>");
    // Regression across all 8 counts (113..=120) from the stack-overflow reproducer.
    for count in 113..=120 {
        let cell = tall_xyz_cell(count);
        let list = mode_14_inside(&full_width_table(&[("", &cell)]), &header);
        assert!(find(&list, 'E').0 <= 2, "count={count}");
    }
    let list = mode_14_inside(&full_width_table(&[("", &tall_xyz_cell(117))]), &header);
    assert_eq!(['X', 'Y', 'Z', 'E'].map(|c| find(&list, c).0), [1, 2, 2, 2]);
}

#[test]
fn mode_14_non_first_tall_row_moves_to_next_page_and_splits_above_header_foot_band() {
    let header = full_width_header_wrap((665, 70), "<wp:wrapTopAndBottom/>");
    let cell = tall_xyz_cell(117);
    let row0 = exact_line("A").repeat(20);
    for (body, prefix_char) in [
        (
            exact_line("P").repeat(3) + &full_width_table(&[("", &cell)]),
            'P',
        ),
        (full_width_table(&[("", &row0), ("", &cell)]), 'A'),
    ] {
        let list = mode_14_inside(&body, &header);
        assert_eq!(find(&list, prefix_char).0, 0);
        assert_eq!(find_all(&list, 'q')[0].0, 1);
        assert_eq!(['X', 'Y', 'Z', 'E'].map(|c| find(&list, c).0), [2, 3, 3, 3]);
    }
}

#[test]
fn mode_14_page_starting_row_under_short_below_band_splits_above_band() {
    let dots = |points: i64| Length::from_points(points).unwrap().units() / crate::grid::DOT;
    let cell = tall_xyz_cell(117);
    let short_band = full_width_header_wrap((675, 30), "<wp:wrapTopAndBottom/>");
    let min_tr = r#"<w:trPr><w:trHeight w:val="720" w:hRule="atLeast"/></w:trPr>"#;
    let short_list = mode_14_inside(&full_width_table(&[(min_tr, &cell)]), &short_band);
    assert_eq!(
        ['X', 'Y', 'Z', 'E'].map(|c| find(&short_list, c).0),
        [1, 1, 1, 1]
    );
    assert!(find(&short_list, 'Z').2 < dots(675));
    assert!(find(&short_list, 'E').2 > dots(705));
}

#[test]
fn mode_14_page_starting_cant_split_and_square_foot_rows_terminate() {
    let dots = |points: i64| Length::from_points(points).unwrap().units() / crate::grid::DOT;
    let cant_split = "<w:trPr><w:cantSplit/></w:trPr>";
    // Mid-page band 300..330 with 50-line w:cantSplit row: moves below 330 and stays on page 1.
    let cs_mid_list = mode_14_inside(
        &full_width_table(&[(cant_split, &exact_line("C").repeat(50))]),
        &full_width_header_wrap((300, 30), "<wp:wrapTopAndBottom/>"),
    );
    let c_first = find_all(&cs_mid_list, 'C')[0];
    assert_eq!(c_first.0, 0);
    assert!(c_first.2 > dots(330), "{c_first:?}");
    assert_eq!(find(&cs_mid_list, 'E').0, 1);

    // Foot band 665..735 with 60-line w:cantSplit row and wrapSquare tall row: both terminate.
    let cs_foot_list = mode_14_inside(
        &full_width_table(&[(cant_split, &exact_line("C").repeat(60))]),
        &full_width_header_wrap((665, 70), "<wp:wrapTopAndBottom/>"),
    );
    assert_eq!(find_all(&cs_foot_list, 'C')[0].0, 0);
    assert_eq!(find(&cs_foot_list, 'E').0, 1);

    let sq_list = mode_14_inside(
        &full_width_table(&[("", &tall_xyz_cell(117))]),
        &full_width_header_wrap((665, 70), SQUARE_WRAP),
    );
    assert_eq!(find_all(&sq_list, 'q')[0].0, 0);
    assert_eq!(find_all(&sq_list, 'q')[59].0, 1);
}
