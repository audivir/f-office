//! The dots of a row's top lines. Each line of a row's top border takes the dot of its own top
//! as a line's top takes it there, with the twips rest of the row's top: at the body's top on
//! its page and below it, where the rest decides a top on half a dot; without a rest, at the
//! page's top the dot of `TopHalves` and lower the nearest dot. The line that ends a table's
//! part on a page above a row that goes to the next page takes the rest of that row's top too.
//! The line below each part of a row that splits takes the rest at the part's end, and the
//! rows below the row's last part carry the rest there. The cells of a row that splits carry
//! the rests of the row's top, as the cells of a row that does not split do.

use f_office_paint::Item;
use f_office_units::Length;
use f_office_units::scale::LINE;

use crate::layout::testing::{NORMAL, p, pass_with, table};
use crate::numbering::Numbering;

#[test]
fn starts_a_tables_top_line_at_the_dot_of_its_top_as_a_line_top() {
    // A top margin of 1,134 twips lies exactly half a dot past a whole dot of a device of
    // 600 dpi. The table's top line, 1 pt wide, starts at the dot that the target gives a
    // line's top there, which can be the dot above the nearest dot a half down.
    let body = table(
        r#"<w:tblBorders><w:top w:val="single" w:sz="8"/></w:tblBorders>"#,
        &[2000],
        &[("", &[&p("a")])],
    ) + r#"<w:sectPr><w:pgMar w:top="1134"/></w:sectPr>"#;
    let top = Length::from_twips(1134).unwrap();
    let mut moved = false;
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let device = profile.device();
        let list = pass_with(
            &body,
            (NORMAL, None),
            None,
            Numbering::default(),
            (device, profile.quirks()),
        )
        .list;
        let line = list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) => Some(r.y),
                _ => None,
            })
            .min()
            .unwrap();
        assert_eq!(line, device.top_dot(top), "{target}");
        moved |= device.top_dot(top) != device.snap(top);
    }
    assert!(moved);
}

#[test]
fn starts_each_line_of_a_double_top_border_at_the_dot_of_its_own_top() {
    // A double border of 0.75 pt lines draws its second line 1.5 pt below its first. At a top
    // margin of 1,135 twips the first line's top lies past the middle of a dot, so the second
    // line takes the dot of its own top, not the dot of the first line's dot plus 1.5 pt,
    // which is half a dot past a whole dot.
    let body = table(
        r#"<w:tblBorders><w:top w:val="double" w:sz="6"/></w:tblBorders>"#,
        &[2000],
        &[("", &[&p("a")])],
    ) + r#"<w:sectPr><w:pgMar w:top="1135"/></w:sectPr>"#;
    let top = Length::from_twips(1135).unwrap();
    let second = top + Length::from_twips(30).unwrap();
    let mut rounded_twice = false;
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let device = profile.device();
        let list = pass_with(
            &body,
            (NORMAL, None),
            None,
            Numbering::default(),
            (device, profile.quirks()),
        )
        .list;
        let mut tops: Vec<Length> = list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) if r.width > r.height => Some(r.y),
                _ => None,
            })
            .collect();
        tops.sort();
        tops.dedup();
        assert_eq!(
            tops,
            [device.top_dot(top), device.top_dot(second)],
            "{target}"
        );
        let twice = device.snap(device.top_dot(top) + Length::from_twips(30).unwrap());
        rounded_twice |= twice != device.top_dot(second);
    }
    assert!(rounded_twice);
}

#[test]
fn starts_a_lower_rows_top_line_at_the_dot_of_its_twips_rest() {
    // Below a first row of exactly 240 twips, the second row's top lies exactly half a dot past
    // a whole dot at the top margins of 1,134 and 1,146 twips (1,374 and 1,386 twips). A target
    // that adds whole twips in whole 1/4096 pt enters 1,134 twips 0.2 of a part short and
    // 1,146 twips 0.2 of a part past, and 240 twips exactly, so the first top takes the dot above
    // and the second the dot below; a target that adds them exactly takes the nearest dot, a
    // half down, for both.
    let row = r#"<w:trHeight w:val="240" w:hRule="exact"/>"#;
    let mut rested = false;
    for (margin, short) in [(1134, true), (1146, false)] {
        let body = table(
            r#"<w:tblBorders><w:insideH w:val="single" w:sz="8"/></w:tblBorders>"#,
            &[2000],
            &[(row, &[&p("a")]), (row, &[&p("b")])],
        ) + &format!(r#"<w:sectPr><w:pgMar w:top="{margin}"/></w:sectPr>"#);
        let second = Length::from_twips(margin + 240).unwrap();
        for target in crate::profile::testing::Machine::all() {
            let profile = target.profile().unwrap();
            let device = profile.device();
            let list = pass_with(
                &body,
                (NORMAL, None),
                None,
                Numbering::default(),
                (device, profile.quirks()),
            )
            .list;
            let tops: Vec<Length> = list.pages()[0]
                .items()
                .iter()
                .filter_map(|item| match item {
                    Item::Rect(r) if r.width > r.height => Some(r.y),
                    _ => None,
                })
                .collect();
            let summed = device.in_twip_parts(()).is_some();
            let expected = if summed && short {
                device.snap(second) - device.dots(1)
            } else {
                device.snap(second)
            };
            assert_eq!(tops, [expected], "{target} {margin}");
            rested |= expected != device.snap(second);
        }
    }
    assert!(rested);
}

/// The tops of the lines across of the first page of `body` that lie within a dot of `near`.
fn tops_near(body: &str, target: crate::profile::testing::Machine, near: Length) -> Vec<Length> {
    tops_near_on(body, target, 0, near)
}

/// The tops of the lines across of page `page` of `body` that lie within a dot of `near`.
fn tops_near_on(
    body: &str,
    target: crate::profile::testing::Machine,
    page: usize,
    near: Length,
) -> Vec<Length> {
    let profile = target.profile().unwrap();
    let device = profile.device();
    let list = pass_with(
        body,
        (NORMAL, None),
        None,
        Numbering::default(),
        (device, profile.quirks()),
    )
    .list;
    let mut tops: Vec<Length> = list.pages()[page]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r)
                if r.width > r.height && (r.y - near).units().abs() <= device.dots(1).units() =>
            {
                Some(r.y)
            }
            _ => None,
        })
        .collect();
    tops.dedup();
    tops
}

#[test]
fn ends_a_pages_part_of_a_table_at_the_dot_of_the_rest_of_the_row_that_moves_on() {
    // Below a top margin of 1,134 twips, two rows of exactly 240 twips end at 1,614 twips,
    // exactly half a dot past a whole dot, and so does the end of a line of 3 pt (25 dots)
    // below them. A target that enters whole twips in whole 1/4096 pt enters the margin 0.2 of
    // a part short and takes the dot above there. On a page of 3,154 twips the third row,
    // which cannot split, goes to the next page, and the line that ends the table's part on
    // the first page lies at the dot of the third row's top line on a page that holds it.
    let row = r#"<w:cantSplit/><w:trHeight w:val="240" w:hRule="exact"/>"#;
    let line = r#"w:val="single" w:sz="24""#;
    let table = table(
        &format!("<w:tblBorders><w:bottom {line}/><w:insideH {line}/></w:tblBorders>"),
        &[2000],
        &[(row, &[&p("a")]), (row, &[&p("b")]), (row, &[&p("c")])],
    );
    let page = |height: u32| {
        format!(
            r#"{table}<w:sectPr><w:pgSz w:w="12240" w:h="{height}"/><w:pgMar w:top="1134" w:bottom="1440"/></w:sectPr>"#
        )
    };
    let foot = Length::from_twips(1134 + 480).unwrap();
    let mut rested = false;
    for target in crate::profile::testing::Machine::all() {
        let device = target.profile().unwrap().device();
        let held = tops_near(&page(15840), target, foot);
        assert_eq!(held.len(), 1, "{target}");
        assert_eq!(tops_near(&page(3154), target, foot), held, "{target}");
        rested |= held[0] != device.snap(foot);
    }
    assert!(rested);
}

#[test]
fn starts_a_row_line_below_grid_lines_at_the_dot_of_their_entered_pitch() {
    // Below a top margin of 1,446 twips and 12 lines of a line grid of 361 twips, the table's
    // top lies at 5,778 twips, exactly half a dot past a whole dot. The margin enters 0.2 of a
    // part of 1/4096 pt past its exact length. A target that enters the grid's pitch as any
    // length of whole twips adds 0.2 of a part for each line and takes the dot below; one that
    // enters it rounded down adds 0.8 of a part short for each line and takes the dot above.
    let lines: String = (0..12).map(|line| p(&format!("l{line}"))).collect();
    let body = lines
        + &table(
            r#"<w:tblBorders><w:top w:val="single" w:sz="4"/></w:tblBorders>"#,
            &[2000],
            &[("", &[&p("a")])],
        )
        + r#"<w:sectPr><w:pgMar w:top="1446"/><w:docGrid w:type="lines" w:linePitch="361"/></w:sectPr>"#;
    let top = Length::from_twips(1446 + 12 * 361).unwrap();
    let mut moved = false;
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let device = profile.device();
        let list = pass_with(
            &body,
            (NORMAL, None),
            None,
            Numbering::default(),
            (device, profile.quirks()),
        )
        .list;
        let tops: Vec<Length> = list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) if r.width > r.height => Some(r.y),
                _ => None,
            })
            .collect();
        // The rest of the margin and of the 12 lines, in fifths of a part.
        let rest = device.twip_parts(1446).map(|margin| {
            let line = device.grid_line_parts(361, LINE).unwrap();
            margin * 5 - 1446 * 1024 + 12 * (line * 5 - 361 * 1024)
        });
        let expected = if rest.is_some_and(|rest| rest < 0) {
            device.snap(top) - device.dots(1)
        } else {
            device.snap(top)
        };
        assert_eq!(tops, [expected], "{target}");
        moved |= expected != device.snap(top);
    }
    assert!(moved);
}

#[test]
fn stacks_the_parts_of_a_table_line_of_several_lines_in_whole_dots() {
    // `thinThickThinMediumGap` at 3 pt: thin lines and gaps of 1.5 pt, 12.5 dots of 0.12 pt,
    // and the line of 3 pt, 25 dots. A target that places such a border as one line of all its
    // parts gives each part whole dots, 12, 12, 25, 12 and 12, one after the other from the
    // first line's top.
    let body = table(
        r#"<w:tblBorders><w:top w:val="thinThickThinMediumGap" w:sz="24"/></w:tblBorders>"#,
        &[2000],
        &[("", &[&p("a")])],
    );
    let mut checked = false;
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let quirks = profile.quirks();
        if quirks.compound_table_lines != crate::quirks::CompoundTableLines::WholeBorder {
            continue;
        }
        let device = profile.device();
        let list = pass_with(
            &body,
            (NORMAL, None),
            None,
            Numbering::default(),
            (device, quirks),
        )
        .list;
        let mut lines: Vec<(Length, Length)> = list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) if r.width > r.height => Some((r.y, r.height)),
                _ => None,
            })
            .collect();
        lines.sort();
        lines.dedup();
        let first = lines[0].0;
        assert_eq!(
            lines,
            [
                (first, device.dots(12)),
                (first + device.dots(24), device.dots(25)),
                (first + device.dots(61), device.dots(12)),
            ],
            "{target}"
        );
        checked = true;
    }
    assert!(checked);
}

/// A table of one column of 2,000 twips with the rows `rows`, whose lines below and between
/// its rows are 3 pt (25 dots) wide, on pages `height` twips high below a top margin of 1,134
/// twips and above a bottom margin of 1,000 twips.
fn lined_table(rows: &[(&str, &[&str])], height: u32) -> String {
    lined_table_below(rows, height, 1134)
}

/// The table of [`lined_table`] below a top margin of `top` twips.
fn lined_table_below(rows: &[(&str, &[&str])], height: u32, top: u32) -> String {
    let line = r#"w:val="single" w:sz="24""#;
    table(
        &format!("<w:tblBorders><w:bottom {line}/><w:insideH {line}/></w:tblBorders>"),
        &[2000],
        rows,
    ) + &format!(
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="{height}"/><w:pgMar w:top="{top}" w:right="1440" w:bottom="1000" w:left="1440"/></w:sectPr>"#
    )
}

/// A cell's paragraphs of one exact line of 240 twips each, with the texts `texts`.
fn exact_lines(texts: &[&str]) -> String {
    use std::fmt::Write as _;
    let mut lines = String::new();
    for text in texts {
        let _ = write!(
            lines,
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        );
    }
    lines
}

#[test]
fn ends_the_first_part_of_a_split_row_at_the_dot_of_the_rest_of_its_last_line() {
    // On a page of 2,800 twips a cell of four exact lines of 240 twips splits after its
    // second line, which ends at 1,614 twips, exactly half a dot past a whole dot, and so
    // does the end of the line of 3 pt (25 dots) below the part. That line lies at the dot of
    // the line between two rows of two such lines each on a page that holds them, which a
    // target that enters whole twips in whole 1/4096 pt rounds by the rest of the margin.
    let split = lined_table(&[("", &[&exact_lines(&["a", "a", "a", "b"])])], 2800);
    let held = lined_table(
        &[
            ("", &[&exact_lines(&["a", "a"])]),
            ("", &[&exact_lines(&["a", "b"])]),
        ],
        15840,
    );
    let foot = Length::from_twips(1134 + 480).unwrap();
    let mut rested = false;
    for target in crate::profile::testing::Machine::all() {
        let device = target.profile().unwrap().device();
        let lines = tops_near(&held, target, foot);
        assert_eq!(lines.len(), 1, "{target}");
        assert_eq!(tops_near(&split, target, foot), lines, "{target}");
        rested |= lines[0] != device.snap(foot);
    }
    assert!(rested);
}

#[test]
fn carries_the_rest_of_a_split_rows_last_part_to_the_rows_below_it() {
    // The cell's last line goes on at the next page's top margin, below which a row of
    // exactly 240 twips follows. The lines below the part, at 1,374 twips, and below that
    // row, at 1,614 twips, lie at the dots of the lines of a table of the same two rows at the
    // top margin of a page, where the rows carry the rest of the margin.
    let row = r#"<w:cantSplit/><w:trHeight w:val="240" w:hRule="exact"/>"#;
    let split = lined_table(
        &[("", &[&exact_lines(&["a", "a", "b"])]), (row, &[&p("c")])],
        2800,
    );
    let held = lined_table(&[("", &[&exact_lines(&["b"])]), (row, &[&p("c")])], 15840);
    let mut rested = false;
    for target in crate::profile::testing::Machine::all() {
        let device = target.profile().unwrap().device();
        for end in [1134 + 240, 1134 + 480] {
            let near = Length::from_twips(end).unwrap();
            let lines = tops_near(&held, target, near);
            assert_eq!(lines.len(), 1, "{target} {end}");
            assert_eq!(
                tops_near_on(&split, target, 1, near),
                lines,
                "{target} {end}"
            );
            rested |= lines[0] != device.snap(near);
        }
    }
    assert!(rested);
}

#[test]
fn carries_the_rests_of_a_split_rows_top_into_its_cells() {
    // Below a top margin of 892 twips, a rest of 0.4 of a part, a row of exactly 242 twips,
    // another 0.4, and the line of 3 pt (60 twips) below it start a row of exact lines at
    // 1,194 twips, a length from the page's top whose own rest is -0.2 of a part. The row's
    // cells carry the sum of the rests, 0.8, as the cells of a row that does not split carry
    // it. So the line below the part that ends after two lines, at 1,674 twips on half a dot,
    // lies at the dot of the line below the same two lines in a row that stays whole, which
    // on a target that enters whole twips in whole 1/4096 pt is not the dot of the line of a
    // table at a top margin of 1,194 twips.
    let first = r#"<w:cantSplit/><w:trHeight w:val="242" w:hRule="exact"/>"#;
    let split = lined_table_below(
        &[
            (first, &[&p("c")]),
            ("", &[&exact_lines(&["a", "a", "a", "b"])]),
        ],
        2800,
        892,
    );
    let (c, upper, lower) = (p("c"), exact_lines(&["a", "a"]), exact_lines(&["a", "b"]));
    let held = lined_table_below(
        &[(first, &[&c]), ("", &[&upper]), ("", &[&lower])],
        15840,
        892,
    );
    let alone = lined_table_below(&[("", &[&upper]), ("", &[&lower])], 15840, 1194);
    let foot = Length::from_twips(1194 + 480).unwrap();
    let mut apart = false;
    for target in crate::profile::testing::Machine::all() {
        let lines = tops_near(&held, target, foot);
        assert_eq!(lines.len(), 1, "{target}");
        assert_eq!(tops_near(&split, target, foot), lines, "{target}");
        apart |= tops_near(&alone, target, foot) != lines;
    }
    assert!(apart);
}
