//! Rows that split between pages inside a merged cell: the line at the foot of a part and its
//! room, the alignment and the fills of the merged cell's parts, the splits on later pages, and
//! the bands of the parts' top margins.

use f_office_paint::{DisplayList, Item};
use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{
    NORMAL, base, du, filler, find, find_all, on_base_with, p, pass_with, table, target_at,
};
use crate::numbering::Numbering;
use crate::quirks::{
    CellTopBand, MergedCellFill, MergedContentPages, PartTopBand, SplitMergeAlign, SplitPartFoot,
    SplitRowFills, TableLines,
};

/// A cell that goes on with the merged cell above it.
const MERGE_ON: &str = "<w:tcPr><w:vMerge/></w:tcPr><w:p/>";

/// A length in twips, in layout units.
fn twips(twips: i64) -> i64 {
    twips * Length::UNITS_PER_TWIP
}

/// The number of lines of `ch` on each page of `list`, from the first page to the last that
/// holds one.
fn lines_per_page(list: &DisplayList, ch: char) -> Vec<usize> {
    let mut counts = Vec::new();
    for (page, _, _) in find_all(list, ch) {
        if counts.len() <= page {
            counts.resize(page + 1, 0);
        }
        counts[page] += 1;
    }
    counts
}

/// The rectangles of `page` of `list` whose red is `red`, as (top, bottom) in layout units, in
/// their order.
fn spans_of(list: &DisplayList, page: usize, red: u8) -> Vec<(i64, i64)> {
    list.pages()[page]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color.r == red => Some((r.y.units(), (r.y + r.height).units())),
            _ => None,
        })
        .collect()
}

/// The union of `spans`, each (top, bottom), as the spans that do not touch.
fn union(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (top, bottom) in spans {
        match out.last_mut() {
            Some(last) if top <= last.1 => last.1 = last.1.max(bottom),
            _ => out.push((top, bottom)),
        }
    }
    out
}

#[test]
fn draws_and_keeps_room_for_the_line_of_a_row_that_ends_a_page_below_a_split_part_where_asked() {
    // A row of 300 twips over a row of 100 lines and a last row, in a table whose only line is a
    // bottom line of 6 pt, 120 twips. The second row starts at 1740 twips, and 63 of its lines
    // end at 14340, 60 twips above the page's foot. Below the part on the first page,
    // `PageFoot` draws the table's bottom line and keeps its room, so that the 63rd line goes
    // to the next page and the line starts on the device dot of 14140 twips; `RowBottom` draws
    // the row's own line, none, and keeps no room.
    let bottom = r#"<w:tblBorders><w:bottom w:val="single" w:sz="48"/></w:tblBorders>"#;
    let lines = p("q").repeat(100);
    let rows: &[(&str, &[&str])] = &[
        (r#"<w:trHeight w:val="300" w:hRule="exact"/>"#, &[&p("a")]),
        ("", &[&lines]),
        ("", &[&p("h")]),
    ];
    let body = table(bottom, &[2000], rows);
    for (foot, first, line) in [
        (SplitPartFoot::RowBottom, 63, None),
        (SplitPartFoot::PageFoot, 62, Some(14140)),
    ] {
        let target = on_base_with(|p| p.with_variant(foot));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        assert_eq!(lines_per_page(&list, 'q')[0], first, "{foot:?}");
        let thick: Vec<i64> = spans_of(&list, 0, 0)
            .into_iter()
            .filter(|(top, bottom)| bottom - top == twips(120))
            .map(|(top, _)| top / DOT)
            .collect();
        assert_eq!(
            thick,
            line.map(du).into_iter().collect::<Vec<_>>(),
            "{foot:?}"
        );
    }
}

/// A table of a merged cell of the first column over three rows, whose first cell holds `a`
/// with the properties `marks`, beside `e`, a cell of 100 lines and `h`: the row of 100 lines
/// splits, 63 of its lines on the first page from 1640 to 14240 twips.
fn merged_over_split(marks: &str) -> String {
    let start = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/>{marks}</w:tcPr>{}"#,
        p("a")
    );
    let lines = p("q").repeat(100);
    let rows: &[(&str, &[&str])] = &[
        ("", &[&start, &p("e")]),
        ("", &[MERGE_ON, &lines]),
        ("", &[MERGE_ON, &p("h")]),
    ];
    table("", &[2000, 2000], rows)
}

#[test]
fn aligns_a_merged_cell_open_over_a_split_row_in_its_part_on_the_page_where_asked() {
    // The merged cell's part on the first page runs from the table's top at 1440 twips down to
    // the split row's part there at 14240. At the bottom of it, its line starts at 14040 with
    // `PagePart`; with `WholeCell`, it stays at the top.
    let body = merged_over_split(r#"<w:vAlign w:val="bottom"/>"#);
    for (align, top) in [
        (SplitMergeAlign::WholeCell, 1440),
        (SplitMergeAlign::PagePart, 14040),
    ] {
        let target = on_base_with(|p| p.with_variant(align));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        let (page, _, baseline) = find(&list, 'a');
        assert_eq!((page, baseline), (0, base(top)), "{align:?}");
    }
}

#[test]
fn fills_each_part_of_a_merged_cell_open_over_a_split_row_where_asked() {
    // The merged cell is gray. Its part on the first page is filled from the table's top down
    // to the split row's part at 14240 twips, and its part on the next page from the page's
    // top down to the end of its last row: 37 lines of the split row and the row of `h`, at
    // 1440 + 38 * 200 twips.
    let gray = r#"<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#;
    let body = merged_over_split(gray);
    let target = on_base_with(|p| {
        p.with_variant(SplitRowFills::EachPart)
            .with_variant(MergedCellFill::FirstCell)
    });
    // The fill's edges lie on the nearest dots.
    let dot = |twips: i64| target.0.snap(Length::from_twips(twips).unwrap()).units();
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    assert_eq!(lines_per_page(&list, 'q'), [63, 37]);
    assert_eq!(union(spans_of(&list, 0, 0xD9)), [(dot(1440), dot(14240))]);
    assert_eq!(
        union(spans_of(&list, 1, 0xD9)),
        [(dot(1440), dot(1440 + 38 * 200))]
    );
}

#[test]
fn splits_a_row_with_a_merged_cell_on_each_page_that_its_content_reaches_where_asked() {
    // A row of 150 lines beside a merged cell that goes on below it: 64 lines fit on each page.
    // With `EachPage`, the row splits again at the foot of the second page, as a row without a
    // merged cell does; with `NextPage`, its whole rest stands on the second page.
    let start = format!(r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>{}"#, p("a"));
    let lines = p("q").repeat(150);
    let rows: &[(&str, &[&str])] = &[("", &[&start, &lines]), ("", &[MERGE_ON, &p("h")])];
    let body = table("", &[2000, 2000], rows);
    for (pages, counts) in [
        (MergedContentPages::EachPage, vec![64, 64, 22]),
        (MergedContentPages::NextPage, vec![64, 86]),
    ] {
        let target = on_base_with(|p| p.with_variant(pages));
        let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        assert_eq!(lines_per_page(&list, 'q'), counts, "{pages:?}");
    }
}

/// The layout of `body` in mode 15 on a device of 600 dots per inch whose lines' widths round
/// down, with bands from the top line's drawn edge, filled parts of split rows, merged cells
/// filled from their first cell, and the bands of parts `band`.
fn banded(body: &str, band: PartTopBand) -> DisplayList {
    let target = target_at(600, |p| {
        p.with_variant(CellTopBand::FromLineEdge)
            .with_variant(TableLines::RoundsCenters)
            .with_variant(SplitRowFills::EachPart)
            .with_variant(MergedCellFill::FirstCell)
            .with_variant(band)
    });
    pass_with(body, (NORMAL, Some(15)), None, Numbering::default(), target).list
}

/// The colors' reds of the bands of `page`: rectangles one dot of 1/600 inch high in a gray.
fn band_reds(list: &DisplayList, page: usize) -> Vec<u8> {
    let dot = crate::grid::DOT / 2;
    list.pages()[page]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color.r > 0 && r.height.units() == dot => Some(r.color.r),
            _ => None,
        })
        .collect()
}

/// The lines of 1.5 pt, 12.5 dots of 1/600 inch, on every side of a table and inside it.
const LINES: &str = r#"<w:tblBorders><w:top w:val="single" w:sz="12"/><w:left w:val="single" w:sz="12"/><w:bottom w:val="single" w:sz="12"/><w:right w:val="single" w:sz="12"/><w:insideH w:val="single" w:sz="12"/><w:insideV w:val="single" w:sz="12"/></w:tblBorders>"#;

#[test]
fn paints_the_bands_of_a_split_rows_parts_where_asked() {
    // Under lines of 1.5 pt, which the device draws 12 dots high, a gray cell paints a band
    // one dot high below its top line. A whole row does so on every target; with `OwnFill`, so
    // does each part of a row that splits, on the first page below the line between the rows
    // and on the next page below the line at the part's top.
    let gray = r#"<w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/></w:tcPr>"#;
    let (first, second) = (format!("{gray}{}", p("a")), format!("{gray}{}", p("b")));
    let lines = p("q").repeat(100);
    let rows: &[(&str, &[&str])] = &[("", &[&first, &p("e")]), ("", &[&second, &lines])];
    let body = table(LINES, &[2000, 2000], rows);
    for (band, bands) in [
        (PartTopBand::RegionFill, [1, 0]),
        (PartTopBand::OwnFill, [2, 1]),
    ] {
        let list = banded(&body, band);
        assert!(lines_per_page(&list, 'q')[1] > 0, "{band:?}");
        let counts = [band_reds(&list, 0).len(), band_reds(&list, 1).len()];
        assert_eq!(counts, bands, "{band:?}");
    }
}

#[test]
fn paints_the_band_and_the_fill_of_a_merged_cell_at_the_top_of_a_page_as_its_own_where_asked() {
    // A gray merged cell, whose second cell has a lighter fill of its own and stands in a row
    // of 50 lines that may not split and moves to the next page. There, the cell paints the
    // merged cell's gray under its top line of 1.5 pt. With `OwnFill`, that gray starts below
    // the line and the band is in the cell's own fill; with `RegionFill`, the gray starts at
    // the page's top and the band is gray.
    let gray = r#"<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#;
    let light = r#"<w:shd w:val="clear" w:color="auto" w:fill="EEEEEE"/>"#;
    let start = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/>{gray}</w:tcPr>{}"#,
        p("a")
    );
    let on = format!("<w:tcPr><w:vMerge/>{light}</w:tcPr><w:p/>");
    let lines = p("w").repeat(50);
    let rows: &[(&str, &[&str])] = &[("", &[&start, &p("e")]), ("<w:cantSplit/>", &[&on, &lines])];
    let body = filler(30) + &table(LINES, &[2000, 2000], rows);
    for (band, red, below_line) in [
        (PartTopBand::RegionFill, 0xD9, false),
        (PartTopBand::OwnFill, 0xEE, true),
    ] {
        let list = banded(&body, band);
        assert_eq!(lines_per_page(&list, 'w'), [0, 50], "{band:?}");
        assert_eq!(band_reds(&list, 1), [red], "{band:?}");
        let fills: Vec<(i64, i64)> = spans_of(&list, 1, 0xD9)
            .into_iter()
            .filter(|(top, bottom)| bottom - top > crate::grid::DOT)
            .collect();
        let Some(&(top, _)) = fills.first() else {
            panic!("{band:?}: no gray fill");
        };
        assert_eq!(top > twips(1440), below_line, "{band:?}: {fills:?}");
    }
}

#[test]
fn keeps_at_its_top_the_content_that_a_merged_cell_carries_onto_a_page_where_a_row_splits() {
    // A centered merged cell of 80 lines starts in a row beside 70 lines, which splits at the
    // first page's foot, so that 16 of its lines go on at the top of the second page. There,
    // 10 rows of one line and a row of 100 lines that splits at that page's foot go on with
    // it. With `PagePart`, a merged cell aligns its content in its part beside a row that
    // splits only where that content was laid out: the 16 lines stay at the page's top at
    // 1440 twips, where centering them in the part would move them 4800 twips down.
    let start = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/><w:vAlign w:val="center"/></w:tcPr>{}"#,
        p("a").repeat(80)
    );
    let (beside, one, lines, ending) = (p("e").repeat(70), p("f"), p("q").repeat(100), p("h"));
    let mut rows: Vec<(&str, Vec<&str>)> = vec![("", vec![&start, &beside])];
    rows.extend((0..10).map(|_| ("", vec![MERGE_ON, one.as_str()])));
    rows.extend([("", vec![MERGE_ON, &lines]), ("", vec![MERGE_ON, &ending])]);
    let rows: Vec<(&str, &[&str])> = rows.iter().map(|(pr, cells)| (*pr, &cells[..])).collect();
    let body = table("", &[2000, 2000], &rows);
    let target = on_base_with(|p| {
        p.with_variant(SplitMergeAlign::PagePart)
            .with_variant(MergedContentPages::EachPage)
    });
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    assert_eq!(lines_per_page(&list, 'a'), [64, 16]);
    assert_eq!(lines_per_page(&list, 'q'), [0, 48, 52]);
    let top = (find_all(&list, 'a').into_iter())
        .filter(|(page, _, _)| *page == 1)
        .map(|(_, _, baseline)| baseline)
        .min();
    assert_eq!(top, Some(base(1440)));
}
