//! An inline table of the body against the wraps of floating drawings that start below its top,
//! inside its height. Where the target moves the table for them
//! (`InlineTableWraps::InsideHeight`), a square or top and bottom wrap moves, before
//! compatibility mode 15, each row that it meets across into a gap beside it or below it, and a
//! tight wrap nothing; from mode 15 any wrap moves the whole table, and on each page where the
//! table goes on, the table's part there, but where the table's first row does not fit below
//! the wrap, the table stays and its rows end their room on the page at the wrap's top.
//! Elsewhere (`InlineTableWraps::AtTop`) the table lies over it.

use f_office_paint::DisplayList;
use f_office_units::Length;

use crate::layout::testing::{
    AnchoredShape, NORMAL, SQUARE_WRAP, find, find_all, p, pass_with, table,
};
use crate::numbering::Numbering;
use crate::quirks::{GapTableWidths, InlineTableWraps};

/// One point in EMU.
const PT: i64 = 12_700;

/// A tight wrap whose polygon is the drawing's box.
const TIGHT_WRAP: &str = r#"<wp:wrapTight wrapText="bothSides"><wp:wrapPolygon edited="0"><wp:start x="0" y="0"/><wp:lineTo x="0" y="21600"/><wp:lineTo x="21600" y="21600"/><wp:lineTo x="21600" y="0"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon></wp:wrapTight>"#;

/// A rectangle of 100 by 30 pt, `across` points right of the column and `down` points down the
/// page, with the wrap `wrap`.
fn rectangle(across: i64, down: i64, wrap: &str) -> String {
    AnchoredShape {
        across: ("column", across * PT),
        down: ("page", down * PT),
        size: (100 * PT, 30 * PT),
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

/// The layout of `body` in compatibility mode `mode` where the wraps inside an inline table's
/// height move it as `wraps` says.
fn laid(body: &str, mode: u32, wraps: InlineTableWraps) -> DisplayList {
    laid_with_header(body, None, mode, wraps)
}

/// The layout of `body` under the header `header`, as [`laid`] lays it out.
fn laid_with_header(
    body: &str,
    header: Option<&str>,
    mode: u32,
    wraps: InlineTableWraps,
) -> DisplayList {
    let target = crate::layout::testing::on_base_with(|p| p.with_variant(wraps));
    pass_with(
        body,
        (NORMAL, Some(mode)),
        header,
        Numbering::default(),
        target,
    )
    .list
}

/// How far each of `chars` lies across, in units, and down, in dots, where the wraps inside
/// the table's height move it, less where they do not.
fn moves(body: &str, mode: u32, chars: &str) -> Vec<(i64, i64)> {
    let at_top = laid(body, mode, InlineTableWraps::AtTop);
    let inside = laid(body, mode, InlineTableWraps::InsideHeight);
    chars
        .chars()
        .map(|ch| {
            let ((_, x0, y0), (_, x1, y1)) = (find(&at_top, ch), find(&inside, ch));
            (x1 - x0, y1 - y0)
        })
        .collect()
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
    let header = format!("<w:p><w:r>{}</w:r></w:p>", rectangle(150, 650, SQUARE_WRAP));
    let letters: Vec<String> = ('a'..='t').map(|ch| p(&ch.to_string())).collect();
    let cells: Vec<&str> = letters.iter().map(String::as_str).collect();
    let row = r#"<w:trHeight w:val="720" w:hRule="atLeast"/>"#;
    let rows: Vec<(&str, &[&str])> = cells
        .iter()
        .map(|cell| (row, std::slice::from_ref(cell)))
        .collect();
    let page = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>"#;
    let body = p("z") + &table("", &[6000], &rows) + page;
    let pages = |wraps| {
        let list = laid_with_header(&body, Some(&header), 15, wraps);
        ('a'..='t')
            .map(|ch| find_all(&list, ch)[0].0)
            .collect::<Vec<_>>()
    };
    // From the fifth page the 16 rows left, of 36 pt each, end at 648 pt, above the rectangle.
    let mut expected = vec![0, 1, 2, 3];
    expected.resize(20, 4);
    assert_eq!(pages(InlineTableWraps::InsideHeight), expected);
    assert_eq!(pages(InlineTableWraps::AtTop)[1], 0);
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
fn long_pages((down, height): (i64, i64), wraps: InlineTableWraps) -> Vec<usize> {
    let drawing = AnchoredShape {
        across: ("column", 150 * PT),
        down: ("page", down * PT),
        size: (100 * PT, height * PT),
        wrap: SQUARE_WRAP,
        outline: None,
        text: None,
    }
    .drawing();
    let header = format!("<w:p><w:r>{drawing}</w:r></w:p>");
    let letters: Vec<String> = ('a'..='t').map(|ch| p(&ch.to_string())).collect();
    let cells: Vec<&str> = letters.iter().map(String::as_str).collect();
    let row = r#"<w:trHeight w:val="720" w:hRule="atLeast"/>"#;
    let rows: Vec<(&str, &[&str])> = cells
        .iter()
        .map(|cell| (row, std::slice::from_ref(cell)))
        .collect();
    let page = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>"#;
    let body = p("z") + &table("", &[6000], &rows) + page;
    let list = laid_with_header(&body, Some(&header), 15, wraps);
    ('a'..='t').map(|ch| find_all(&list, ch)[0].0).collect()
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

/// The pages of the first lines of the two rows of a table at the margin of three cells of
/// 100 pt after the body lines "p" and "r", in mode 15, where the wraps inside an inline
/// table's height move it as `wraps` says. A floating table of 100 by 100 pt, 150 pt right of
/// the margin, lies from 300 pt down the page, inside the first row, which cannot split and
/// holds "a" and 39 more lines, too many to fit below the floating table.
fn cant_split_pages(wraps: InlineTableWraps) -> (usize, usize) {
    let floating = table(
        r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpX="3000" w:tblpY="6000"/><w:tblW w:w="2000" w:type="dxa"/>"#,
        &[2000],
        &[(r#"<w:trHeight w:val="2000" w:hRule="exact"/>"#, &[&p("f")])],
    );
    let first = p("a") + &p("k").repeat(39);
    let rows: [(&str, &[&str]); 2] = [
        ("<w:cantSplit/>", &[&first, &p("b"), &p("c")]),
        ("", &[&p("d"), &p("e"), &p("g")]),
    ];
    let body = p("p") + &floating + &p("r") + &table("", &[2000; 3], &rows);
    let list = laid(&body, 15, wraps);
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

/// The glyphs of the first row of a table at the margin of three cells of 100 pt, in mode 15
/// where the wraps inside an inline table's height move it: "a" and 39 lines "k" in its first
/// cell, and "d" in its second row, under a floating table of 100 by 100 pt, 150 pt right of the
/// margin, from 300 pt down the page, and the header's rectangle of 100 by 50 pt with top and
/// bottom wrap from 690 pt down the page, across the body's bottom at 720 pt. The table opens
/// the body after the floating table where `top`, and follows the body line "p" otherwise.
fn band_rows(top: bool) -> [Vec<(usize, i64, i64)>; 3] {
    let band = AnchoredShape {
        across: ("column", 150 * PT),
        down: ("page", 690 * PT),
        size: (100 * PT, 50 * PT),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    }
    .drawing();
    let header = format!("<w:p><w:r>{band}</w:r></w:p>");
    let floating = table(
        r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpX="3000" w:tblpY="6000"/><w:tblW w:w="2000" w:type="dxa"/>"#,
        &[2000],
        &[(r#"<w:trHeight w:val="2000" w:hRule="exact"/>"#, &[&p("f")])],
    );
    let first = p("a") + &p("k").repeat(39);
    let rows: [(&str, &[&str]); 2] = [
        ("", &[&first, &p("b"), &p("c")]),
        ("", &[&p("d"), &p("e"), &p("g")]),
    ];
    let page = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>"#;
    let before = if top { String::new() } else { p("p") };
    let body = before + &floating + &table("", &[2000; 3], &rows) + page;
    let list = laid_with_header(&body, Some(&header), 15, InlineTableWraps::InsideHeight);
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
