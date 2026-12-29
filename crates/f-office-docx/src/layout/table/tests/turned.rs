use f_office_units::Length;

use super::run_of;
use crate::grid::{DOT, TextObject};
use crate::layout::testing::{NORMAL, find, lay_out, on_base_with, p, pass_with, table};
use crate::ns::{A, PIC, R, WP};
use crate::numbering::Numbering;
use crate::quirks::{TurnedAcrossDots, TurnedLineRoom, TurnedPicture};

/// A table of one row: a plain cell with "a", and a cell with the text direction `direction`
/// holding "bc", then a paragraph "z".
fn turned(direction: &str) -> String {
    let cell = format!(
        r#"<w:tcPr><w:textDirection w:val="{direction}"/></w:tcPr>{}"#,
        p("bc")
    );
    table("", &[2000, 600], &[("", &[&p("a"), &cell])]) + &p("z")
}

#[test]
fn turns_the_text_of_a_cell_that_reads_up() {
    let list = lay_out(&turned("btLr"), NORMAL, None);
    assert!(
        run_of(&list, 'b')
            .turn
            .is_some_and(|turn| turn.yx < 0 && turn.xy > 0)
    );
    let ((_, bx, by), (_, cx, cy)) = (find(&list, 'b'), find(&list, 'c'));
    assert_eq!(bx, cx);
    assert!(cy < by);
    // The turned text adds nothing to the row's height.
    let plain = table("", &[2000, 600], &[("", &[&p("a"), &p("")])]) + &p("z");
    assert_eq!(
        find(&list, 'z').2,
        find(&lay_out(&plain, NORMAL, None), 'z').2
    );
}

#[test]
fn turns_the_text_of_a_cell_that_reads_down() {
    let list = lay_out(&turned("tbRl"), NORMAL, None);
    assert!(
        run_of(&list, 'b')
            .turn
            .is_some_and(|turn| turn.yx > 0 && turn.xy < 0)
    );
    let ((_, bx, by), (_, cx, cy)) = (find(&list, 'b'), find(&list, 'c'));
    assert_eq!(bx, cx);
    assert!(cy > by);
    // The first line's top side lies at the cell's text end, so its baseline lies left of it.
    let (_, ax, _) = find(&list, 'a');
    assert!(bx > ax);
}

/// A table of three rows of exactly 400 twips: a plain cell in each, "a", "b" and "c", and
/// beside them a cell with the text direction `direction` that starts a vertical merge over
/// the three rows and holds `text`, then a paragraph "z".
fn turned_region(direction: &str, text: &str) -> String {
    let start = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/><w:textDirection w:val="{direction}"/></w:tcPr>{}"#,
        p(text)
    );
    let on = "<w:tcPr><w:vMerge/></w:tcPr><w:p/>";
    let exact = r#"<w:trHeight w:val="400" w:hRule="exact"/>"#;
    let rows: &[(&str, &[&str])] = &[
        (exact, &[&p("a"), &start]),
        (exact, &[&p("b"), on]),
        (exact, &[&p("c"), on]),
    ];
    table("", &[2000, 600], rows) + &p("z")
}

#[test]
fn turns_the_text_of_a_merged_cell_over_the_whole_region() {
    let pass = |body: &str| lay_out(body, NORMAL, None);
    // The text is longer than one row of 20 pt is high and shorter than the region of 60 pt.
    let list = pass(&turned_region("btLr", "ghijkl"));
    assert!(
        run_of(&list, 'g')
            .turn
            .is_some_and(|turn| turn.yx < 0 && turn.xy > 0)
    );
    // One line along the region, which starts at its bottom, below the last row's text, and
    // reads up.
    let ((_, gx, gy), (_, lx, ly)) = (find(&list, 'g'), find(&list, 'l'));
    assert_eq!(gx, lx);
    assert!(ly < gy);
    assert!(gy > find(&list, 'c').2);
    // The rows keep the heights of their plain cells.
    let plain = table(
        "",
        &[2000, 600],
        &[
            (
                r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
                &[&p("a"), &p("")],
            ),
            (
                r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
                &[&p("b"), &p("")],
            ),
            (
                r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
                &[&p("c"), &p("")],
            ),
        ],
    ) + &p("z");
    assert_eq!(find(&list, 'z').2, find(&pass(&plain), 'z').2);
    // Text that reads down starts at the region's top and stays in it.
    let down = pass(&turned_region("tbRl", "ghijkl"));
    let ((_, gx, gy), (_, lx, ly)) = (find(&down, 'g'), find(&down, 'l'));
    assert_eq!(gx, lx);
    assert!(gy < find(&down, 'b').2 && ly > gy);
}

/// A table of one row: a plain cell with "a", and a cell of the text direction `direction`
/// that holds the lines "b" and "c" of 32 pt in one paragraph, with the line spacing
/// attributes `spacing`.
fn turned_lines(direction: &str, spacing: &str) -> String {
    let run = |t: &str| {
        format!(r#"<w:r><w:rPr><w:sz w:val="64"/><w:szCs w:val="64"/></w:rPr><w:t>{t}</w:t></w:r>"#)
    };
    let cell = format!(
        r#"<w:tcPr><w:textDirection w:val="{direction}"/></w:tcPr><w:p><w:pPr><w:spacing w:before="0" w:after="0" {spacing}/></w:pPr>{}<w:r><w:br/></w:r>{}</w:p>"#,
        run("b"),
        run("c")
    );
    table("", &[2000, 2000], &[("", &[&p("a"), &cell])])
}

#[test]
fn makes_each_turned_line_a_32nd_of_its_size_taller_where_the_target_does() {
    let point = Length::UNITS_PER_POINT;
    for direction in ["btLr", "tbRl"] {
        // Where the first and the second line lie across the cell, in the direction in which
        // the lines stack.
        let places = |spacing: &str, room: TurnedLineRoom| {
            let target = on_base_with(|p| p.with_variant(room));
            let body = turned_lines(direction, spacing);
            let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
            let sign = if direction == "btLr" { 1 } else { -1 };
            (find(&list, 'b').1 * sign, find(&list, 'c').1 * sign)
        };
        // The spacing, how much further apart the two lines lie, and how much further the
        // first line lies: a 32nd of 32 pt on each line, half of it above the text.
        for (spacing, apart, first) in [
            ("", point, point / 2),
            (r#"w:line="480" w:lineRule="auto""#, 2 * point, point / 2),
            (r#"w:line="650" w:lineRule="atLeast""#, point / 2, 0),
            (r#"w:line="670" w:lineRule="atLeast""#, 0, -point / 2),
            (r#"w:line="800" w:lineRule="exact""#, 0, 0),
        ] {
            let (b, c) = places(spacing, TurnedLineRoom::Upright);
            let (taller_b, taller_c) = places(spacing, TurnedLineRoom::SizeShare);
            let grown = (taller_c - taller_b) - (c - b);
            assert!(
                (grown - apart).abs() <= DOT,
                "{direction} {spacing}: {grown}"
            );
            let moved = taller_b - b;
            assert!(
                (moved - first).abs() <= DOT,
                "{direction} {spacing}: {moved}"
            );
        }
    }
}

/// A table of five rows of exactly 361 twips, whose tops lie at five fractions of a dot: in
/// each, a plain cell with "a" and a cell of the text direction `direction`, aligned as `align`
/// says, that holds one of "b" to "f".
fn turned_rows(direction: &str, align: &str) -> String {
    let plain = p("a");
    let turned: Vec<String> = ["b", "c", "d", "e", "f"]
        .iter()
        .map(|letter| {
            format!(
                r#"<w:tcPr><w:textDirection w:val="{direction}"/><w:vAlign w:val="{align}"/></w:tcPr>{}"#,
                p(letter)
            )
        })
        .collect();
    let cells: Vec<[&str; 2]> = turned.iter().map(|cell| [plain.as_str(), cell]).collect();
    let height = r#"<w:trHeight w:val="361" w:hRule="exact"/>"#;
    let rows: Vec<(&str, &[&str])> = cells.iter().map(|pair| (height, &pair[..])).collect();
    table("", &[2000, 600], &rows)
}

/// Where the turned line of each of the five rows of [`turned_rows`] lies across the page,
/// where the target's `TurnedAcrossDots` is `dots`.
fn turned_row_places(direction: &str, align: &str, dots: TurnedAcrossDots) -> [i64; 5] {
    let target = on_base_with(|p| p.with_variant(dots));
    let body = turned_rows(direction, align);
    let list = pass_with(&body, ("", None), None, Numbering::default(), target).list;
    ['b', 'c', 'd', 'e', 'f'].map(|letter| find(&list, letter).1)
}

#[test]
fn puts_a_turned_line_on_one_whole_dot_across_in_every_row_where_the_target_does() {
    let page = turned_row_places("btLr", "top", TurnedAcrossDots::PageDots);
    assert!(
        page.iter().all(|&x| x == page[0] && x.rem_euclid(DOT) == 0),
        "{page:?}"
    );
    // Laid out from each row's top, the line moves with the fraction of a dot at which its row
    // starts.
    let frame = turned_row_places("btLr", "top", TurnedAcrossDots::FrameDots);
    assert!(frame.iter().any(|&x| x != frame[0]), "{frame:?}");
}

#[test]
fn puts_every_turned_line_on_one_whole_dot_across_in_every_row_where_the_target_does() {
    // Text that reads down, and text that reads up in a centred or bottom-aligned cell, takes
    // its own whole dot from the cell's side, whatever the fraction of a dot at which its row
    // starts; laid out from each row's top, it moves with that fraction.
    for (direction, align) in [("tbRl", "top"), ("btLr", "center"), ("btLr", "bottom")] {
        let page = turned_row_places(direction, align, TurnedAcrossDots::PageDots);
        assert!(
            page.iter().all(|&x| x == page[0] && x.rem_euclid(DOT) == 0),
            "{direction} {align}: {page:?}"
        );
        let frame = turned_row_places(direction, align, TurnedAcrossDots::FrameDots);
        assert!(
            frame.iter().any(|&x| x != frame[0]),
            "{direction} {align}: {frame:?}"
        );
    }
}

#[test]
fn writes_a_turned_line_on_the_page_dots_where_the_writer_writes_a_text_objects_start() {
    // On a target that puts the lines on the page's dots, each turned line lies where the
    // target's writer writes a text object's start at a whole dot of the page; a writer with
    // an offset across the page moves some of them off their dots.
    let mut moved = false;
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let quirks = profile.quirks();
        if quirks.turned_across_dots != TurnedAcrossDots::PageDots {
            continue;
        }
        let (device, dot) = (profile.device(), profile.device_dot().units());
        let body = turned_rows("btLr", "top");
        let list = pass_with(
            &body,
            ("", None),
            None,
            Numbering::default(),
            (device, quirks),
        )
        .list;
        let page = &list.pages()[0];
        let object =
            TextObject::of(&device.with_page(page.width(), page.height(), page.orientation()));
        for letter in ['b', 'c', 'd', 'e', 'f'] {
            let x = find(&list, letter).1;
            let on_dot = Length::from_units(f_office_units::div_round(x, dot) * dot);
            assert_eq!(
                x,
                object.written_start_of(on_dot).units(),
                "{target} {letter}"
            );
            moved |= x != on_dot.units();
        }
    }
    assert!(moved);
}

#[test]
fn takes_the_text_edge_of_a_cell_after_a_turned_cell_from_the_page_columns_edge() {
    // A left margin of 1,238 twips and, in mode 14, a table at the indent 0 with cell margins
    // of 108 twips: the third column's text starts 2,850 twips from the page's left edge,
    // exactly half a dot past a whole dot where a dot is 3,048 half-EMUs, so its dot depends
    // on the edge of the page's column being a length of its own in the sum of the text edge.
    // An upright cell after a turned cell takes the dot of the same cell without one.
    let page = r#"<w:sectPr><w:pgMar w:left="1238" w:right="1138"/></w:sectPr>"#;
    let body = |second: &str| {
        let rows: &[(&str, &[&str])] = &[
            ("", &[&p("a"), second, &p("d")]),
            ("", &[&p("e"), &p("f"), &p("g")]),
        ];
        table(
            r#"<w:tblInd w:w="0" w:type="dxa"/>"#,
            &[556, 1056, 2207],
            rows,
        ) + page
    };
    let turned = format!(
        r#"<w:tcPr><w:textDirection w:val="btLr"/></w:tcPr>{}"#,
        p("bc")
    );
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let on = (profile.device(), profile.quirks());
        let x = |second: &str| {
            let pass = pass_with(
                &body(second),
                (NORMAL, Some(14)),
                None,
                Numbering::default(),
                on,
            );
            find(&pass.list, 'g').1
        };
        assert_eq!(x(&turned), x(&p("bc")), "{target}");
    }
}

#[test]
fn takes_a_turned_lines_dot_at_a_tie_as_the_sum_of_its_sides_parts_gives_it() {
    // Two tables at the indent 0 whose second column's text starts 1,794 twips from the page's
    // left edge, exactly half a dot past a whole dot: with a left margin of 1,238 twips and
    // cell margins of 108, the three parts of the edge sum to the lower dot in fixed point;
    // with 1,242 and 106, to the higher. On a target whose turned lines lie on the page's dots,
    // a turned line of 12 pt of the test font, whose height rounds down and whose place ties
    // there, moves with the upright text of its column, in mode 14, where the table's edge lies
    // at the indent, and in mode 15, where its text does. A line of 11 pt, whose height rounds
    // up, takes its place from its bottom, which does not tie, and stays.
    let body = |(page, margin, first): (i64, i64, i64), size: u32| {
        let props = format!(
            r#"<w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:left w:w="{margin}" w:type="dxa"/></w:tblCellMar>"#
        );
        let turned = format!(
            r#"<w:tcPr><w:textDirection w:val="btLr"/></w:tcPr><w:p><w:pPr><w:rPr><w:sz w:val="{size}"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>t</w:t></w:r></w:p>"#
        );
        let height = r#"<w:trHeight w:val="600" w:hRule="exact"/>"#;
        let rows: &[(&str, &[&str])] = &[("", &[&p("a"), &p("u")]), (height, &[&p("b"), &turned])];
        let section = format!(r#"<w:sectPr><w:pgMar w:left="{page}" w:right="1138"/></w:sectPr>"#);
        table(&props, &[first, 1200], rows) + &section
    };
    let mut checked = false;
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let on = (profile.device(), profile.quirks());
        if on.1.turned_across_dots != TurnedAcrossDots::PageDots {
            continue;
        }
        for (mode, firsts) in [(14, (556, 552)), (15, (448, 446))] {
            let places = |case, size| {
                let list = pass_with(
                    &body(case, size),
                    (NORMAL, Some(mode)),
                    None,
                    Numbering::default(),
                    on,
                )
                .list;
                (find(&list, 'u').1, find(&list, 't').1)
            };
            let down = (1238, 108, firsts.0);
            let up = (1242, 106, firsts.1);
            let (tie_down, tie_up) = (places(down, 24), places(up, 24));
            assert_ne!(tie_down.0, tie_up.0, "{target} {mode}");
            assert_eq!(
                tie_down.1 - tie_up.1,
                tie_down.0 - tie_up.0,
                "{target} {mode}"
            );
            let (off_down, off_up) = (places(down, 22), places(up, 22));
            assert_eq!(off_down.1, off_up.1, "{target} {mode}");
            checked = true;
        }
    }
    assert!(checked);
}

/// A table of one row of an exact height of 200 pt: a plain cell with "x", and a cell of text
/// that reads up with "a", an inline picture of 36 by 18 pt and "b".
fn turned_picture() -> String {
    let picture = format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="457200" cy="228600"/><a:graphic xmlns:a="{A}"><a:graphicData><pic:pic xmlns:pic="{PIC}"><pic:blipFill><a:blip xmlns:r="{R}" r:embed="rId1"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    );
    let cell = format!(
        r#"<w:tcPr><w:textDirection w:val="btLr"/></w:tcPr><w:p><w:r><w:t>a</w:t></w:r>{picture}<w:r><w:t>b</w:t></w:r></w:p>"#
    );
    table(
        "",
        &[2000, 2000],
        &[(
            r#"<w:trHeight w:val="4000" w:hRule="exact"/>"#,
            &[&p("x"), &cell],
        )],
    )
}

#[test]
fn gives_an_upright_picture_of_a_turned_cell_its_height_along_the_line() {
    let point = Length::UNITS_PER_POINT;
    // Where "b" lies across the cell, in units, and how far along the line it lies from "a",
    // in device dots.
    let places = |pictures: TurnedPicture| {
        let target = on_base_with(|p| p.with_variant(pictures));
        let list = pass_with(
            &turned_picture(),
            ("", None),
            None,
            Numbering::default(),
            target,
        )
        .list;
        let ((_, ax, ay), (_, bx, by)) = (find(&list, 'a'), find(&list, 'b'));
        assert_eq!(ax, bx);
        (bx, ay - by)
    };
    let (in_frame_across, in_frame_along) = places(TurnedPicture::InFrame);
    let (upright_across, upright_along) = places(TurnedPicture::Upright);
    // Upright, the picture takes 18 pt along the line instead of 36, and its line reaches
    // 36 pt above the baseline instead of 18.
    assert!(
        (in_frame_along - upright_along - 18 * point / DOT).abs() <= 1,
        "{in_frame_along} {upright_along}"
    );
    assert!(
        (upright_across - in_frame_across - 18 * point).abs() <= DOT,
        "{in_frame_across} {upright_across}"
    );
}

#[test]
fn includes_cell_end_after_spacing_in_turned_cell_alignment() {
    let point = Length::UNITS_PER_POINT;
    let styles = r#"
        <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
        <w:style w:type="paragraph" w:styleId="Ctx">
            <w:name w:val="Ctx"/>
            <w:basedOn w:val="Normal"/>
            <w:pPr><w:spacing w:after="240" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr>
        </w:style>
    "#;
    let tbl_props = r#"<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#;
    let make_body = |direction: &str, align: &str, para: &str, next_para: &str| {
        let c1 = format!(
            r#"<w:tcPr><w:textDirection w:val="{direction}"/><w:vAlign w:val="{align}"/></w:tcPr>{para}"#
        );
        table(
            tbl_props,
            &[1500, 1500],
            &[(
                r#"<w:trHeight w:val="1200" w:hRule="exact"/>"#,
                &[&c1, next_para],
            )],
        )
    };
    let on = crate::profile::Profile::of(crate::Target::default()).unwrap();
    let target = (on.device(), on.quirks());
    let run_x = |body: &str, mode: u32| {
        let list = pass_with(
            body,
            (styles, Some(mode)),
            None,
            Numbering::default(),
            target,
        )
        .list;
        find(&list, 'a').1
    };
    let plain = r#"<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let after12 = r#"<w:p><w:pPr><w:spacing w:after="240"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let auto = r#"<w:p><w:pPr><w:spacing w:after="0" w:afterAutospacing="1"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let ctx = r#"<w:p><w:pPr><w:pStyle w:val="Ctx"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let ctx_next = r#"<w:p><w:pPr><w:pStyle w:val="Ctx"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#;
    let plain_next = "<w:p><w:r><w:t>b</w:t></w:r></w:p>";

    for mode in [12, 15] {
        for (direction, sign) in [("btLr", -1_i64), ("tbRl", 1_i64)] {
            for (align, shift_pts) in [("top", 0_i64), ("center", 6_i64), ("bottom", 12_i64)] {
                let x0 = run_x(&make_body(direction, align, plain, plain_next), mode);
                let xa = run_x(&make_body(direction, align, after12, plain_next), mode);
                let expected = sign * shift_pts * point;
                assert!(
                    ((xa - x0) - expected).abs() <= DOT,
                    "mode={mode} {direction} {align}: xa-x0={} expected={expected}",
                    xa - x0
                );
                // Automatic space after is dropped at turned cell end under HTML auto spacing.
                // The line of a paragraph with a space after keeps its box's other baseline,
                // whose exact place can lie on the other side of a half dot.
                let x_auto = run_x(&make_body(direction, align, auto, plain_next), mode);
                assert!(
                    (x_auto - x0).abs() <= DOT,
                    "mode={mode} {direction} {align} auto: {}",
                    x_auto - x0
                );
                // Contextual spacing drops space after when the next cell shares the same style.
                let x_ctx = run_x(&make_body(direction, align, ctx, ctx_next), mode);
                assert!(
                    (x_ctx - x0).abs() <= DOT,
                    "mode={mode} {direction} {align} ctx: {}",
                    x_ctx - x0
                );
            }
        }
    }
}

#[test]
fn drops_far_side_margin_beyond_half_border_in_pre_mode_15_turned_cells() {
    let point = Length::UNITS_PER_POINT;
    let on = crate::profile::Profile::of(crate::Target::default()).unwrap();
    let target = (on.device(), on.quirks());

    let make_body = |direction: &str,
                     align: &str,
                     left: i64,
                     right: i64,
                     border_sz: u32,
                     spacing: Option<u32>| {
        let bdr = if border_sz == 0 {
            r#"<w:tblBorders><w:top w:val="none"/><w:left w:val="none"/><w:bottom w:val="none"/><w:right w:val="none"/><w:insideH w:val="none"/><w:insideV w:val="none"/></w:tblBorders>"#.to_string()
        } else {
            format!(
                r#"<w:tblBorders><w:top w:val="single" w:sz="{border_sz}"/><w:left w:val="single" w:sz="{border_sz}"/><w:bottom w:val="single" w:sz="{border_sz}"/><w:right w:val="single" w:sz="{border_sz}"/><w:insideH w:val="single" w:sz="{border_sz}"/><w:insideV w:val="single" w:sz="{border_sz}"/></w:tblBorders>"#
            )
        };
        let sp =
            spacing.map_or_default(|w| format!(r#"<w:tblCellSpacing w:w="{w}" w:type="dxa"/>"#));
        let props = format!(
            r#"{sp}{bdr}<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#
        );
        let cell = format!(
            r#"<w:tcPr><w:tcMar><w:left w:w="{left}" w:type="dxa"/><w:right w:w="{right}" w:type="dxa"/></w:tcMar><w:textDirection w:val="{direction}"/><w:vAlign w:val="{align}"/></w:tcPr><w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#
        );
        table(
            &props,
            &[1600],
            &[(r#"<w:trHeight w:val="1200" w:hRule="exact"/>"#, &[&cell])],
        )
    };
    let run_x = |body: &str, mode: Option<u32>| {
        let list = pass_with(body, (NORMAL, mode), None, Numbering::default(), target).list;
        find(&list, 'a').1
    };

    // Thick 6 pt borders (half = 3 pt), L = 10 pt (200 dxa), R = 20 pt (400 dxa):
    // In modes < 15, btLr gains (20 - 3) = 17 pt on the far side; tbRl gains (10 - 3) = 7 pt.
    // Note: pre-mode-15 also shifts the whole table left by half the left border (3 pt).
    let table_shift = -3 * point;
    let half_pt = point / 2;
    for mode in [None, Some(12), Some(14)] {
        for (direction, align, expected_extra_half_pts) in [
            ("btLr", "top", 0_i64),
            ("btLr", "center", 17),
            ("btLr", "bottom", 34),
            ("tbRl", "top", 0),
            ("tbRl", "center", -7),
            ("tbRl", "bottom", -14),
            ("tbRlV", "top", 0),
            ("tbRlV", "center", -7),
            ("tbRlV", "bottom", -14),
        ] {
            let body = make_body(direction, align, 200, 400, 48, None);
            let x15 = run_x(&body, Some(15));
            let x_old = run_x(&body, mode);
            let expected = table_shift + expected_extra_half_pts * half_pt;
            assert!(
                ((x_old - x15) - expected).abs() <= DOT,
                "mode={mode:?} {direction} {align}: dx={} expected={expected}",
                x_old - x15
            );
        }
    }

    // Zero borders: full far-side margin (20 pt for btLr, 10 pt for tbRl).
    for (direction, align, expected_pts) in
        [("btLr", "bottom", 20_i64), ("tbRl", "bottom", -10_i64)]
    {
        let body = make_body(direction, align, 200, 400, 0, None);
        let x15 = run_x(&body, Some(15));
        let x14 = run_x(&body, Some(14));
        assert!(
            ((x14 - x15) - expected_pts * point).abs() <= DOT,
            "no-border {direction} {align}: dx={}",
            x14 - x15
        );
    }

    // Spaced table (tblCellSpacing=120, border=0.5 pt): full far-side margin returned.
    for (direction, align, expected_pts) in
        [("btLr", "bottom", 20_i64), ("tbRl", "bottom", -10_i64)]
    {
        let body = make_body(direction, align, 200, 400, 4, Some(120));
        let x15 = run_x(&body, Some(15));
        let x14 = run_x(&body, Some(14));
        let expected = -point / 4 + expected_pts * point; // -0.25 pt table shift + full far margin
        assert!(
            ((x14 - x15) - expected).abs() <= DOT,
            "spaced {direction} {align}: dx={} expected={expected}",
            x14 - x15
        );
    }
}

fn ea_vertical_table(direction: &str) -> String {
    let start = format!(
        r#"<w:tcPr><w:vMerge w:val="restart"/><w:textDirection w:val="{direction}"/></w:tcPr>{}"#,
        p("A\u{65E5}\u{672C}B")
    );
    let cont = "<w:tcPr><w:vMerge/></w:tcPr><w:p/>";
    let rows: &[(&str, &[&str])] = &[
        (r#"<w:trHeight w:val="360"/>"#, &[&start, &p("Row 1")]),
        (r#"<w:trHeight w:val="1017"/>"#, &[cont, &p("Row 2")]),
    ];
    table("", &[579, 4000], rows) + &p("z")
}

#[test]
fn stands_east_asian_glyphs_upright_in_tbrlv_and_rlv_cells() {
    use crate::layout::table::DOWN;
    let upright = f_office_paint::Turn {
        xx: f_office_paint::Turn::SCALE,
        yx: 0,
        xy: 0,
        yy: f_office_paint::Turn::SCALE,
    };
    let tbrlv = lay_out(&ea_vertical_table("tbRlV"), NORMAL, None);
    let tbrl = lay_out(&ea_vertical_table("tbRl"), NORMAL, None);
    assert_eq!(tbrlv, lay_out(&ea_vertical_table("rlV"), NORMAL, None));
    assert_eq!(
        (
            run_of(&tbrlv, '\u{65E5}').turn,
            run_of(&tbrlv, 'A').turn,
            run_of(&tbrlv, 'B').turn,
            find(&tbrlv, 'A'),
            find(&tbrlv, 'B'),
        ),
        (
            Some(upright),
            Some(DOWN),
            Some(DOWN),
            find(&tbrl, 'A'),
            find(&tbrl, 'B'),
        )
    );
    let ((_, x1, y1), (_, x2, y2), (_, pen_x, pen_y)) = (
        find(&tbrlv, '\u{65E5}'),
        find(&tbrlv, '\u{672C}'),
        find(&tbrl, '\u{65E5}'),
    );
    assert!(x1 == x2 && y2 > y1 && x1 < pen_x && y1 > pen_y);
}

#[test]
fn turns_rl_cells_as_tbrl_without_expanding_row_height() {
    use crate::layout::table::DOWN;
    let tbrl = lay_out(&ea_vertical_table("tbRl"), NORMAL, None);
    let tbrlv = lay_out(&ea_vertical_table("tbRlV"), NORMAL, None);
    assert_eq!(tbrl, lay_out(&ea_vertical_table("rl"), NORMAL, None));
    assert_eq!(run_of(&tbrl, '\u{65E5}').turn, Some(DOWN));
    let plain = table(
        "",
        &[579, 4000],
        &[
            (r#"<w:trHeight w:val="360"/>"#, &[&p(""), &p("Row 1")]),
            (r#"<w:trHeight w:val="1017"/>"#, &[&p(""), &p("Row 2")]),
        ],
    ) + &p("z");
    assert_eq!(
        find(&tbrlv, 'z').2,
        find(&lay_out(&plain, NORMAL, None), 'z').2
    );
}

struct VertFont {
    voy: Option<i16>,
    frame: Option<(i16, i16)>,
    synthetic_bold: bool,
}

impl crate::Fonts for VertFont {
    fn face(
        &self,
        _family: &f_office_fonts::FamilyName,
        bold: bool,
        _italic: bool,
    ) -> Option<crate::ChosenFace> {
        Some(crate::ChosenFace {
            font: f_office_fonts::FontId::from_index(1),
            metrics: crate::FaceMetrics {
                units_per_em: 256,
                hhea_ascender: 270,
                hhea_descender: -64,
                hhea_line_gap: 0,
                typo_line_gap: 0,
                descent: 64,
                underline_position: -25,
                underline_thickness: 12,
                strikeout_position: 64,
                strikeout_thickness: 12,
                superscript_offset: 0,
                subscript_offset: 0,
                superscript_size: 0,
                subscript_size: 0,
                line_top: 270,
                script_top: 270,
                east_asian: true,
                average_width: 128,
                target_units_per_em: None,
                emoji_advance: None,
            },
            stands_in: false,
            synthetic_bold: bold && self.synthetic_bold,
            synthetic_italic: false,
        })
    }
    fn glyph(&self, _font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Some(u32::from(ch))
    }
    fn advance(&self, _font: f_office_fonts::FontId, _glyph: u32) -> Option<u16> {
        Some(256)
    }
    fn vertical_origin_y(&self, _font: f_office_fonts::FontId, _glyph: u32) -> Option<i16> {
        self.voy
    }
    fn ideograph_frame(&self, _font: f_office_fonts::FontId) -> Option<(i16, i16)> {
        self.frame
    }
}

#[test]
fn the_frame_of_the_ideographs_centers_an_upright_glyph_on_the_line() {
    let across = |frame| {
        let font = VertFont {
            voy: Some(220),
            frame,
            synthetic_bold: false,
        };
        let run = r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>项目</w:t></w:r>"#;
        let arts = crate::ArtPictures::new();
        let options = crate::Options::default();
        let package = lrtbv_cell_package("tbRlV", run);
        let list = crate::layout(&package, (&font, &arts), &options)
            .unwrap()
            .value;
        let mut runs = Vec::new();
        collect_glyph_runs(list.pages()[0].items(), &mut runs);
        runs[0].glyphs[0].x
    };
    // The win metrics put the line's axis (270 - 64) / 2 = 103 units above the baseline, where
    // the frame from -18 to 212 has its middle at 97: at 12 pt, 40 dots and not 38 from the
    // baseline, 6/256 of 100 dots, toward the descent, the left of the page.
    let dots = across(None).units() - across(Some((-18, 212))).units();
    assert!((2 * 3_047..=3 * 3_049).contains(&dots), "{dots}");
    assert_eq!(across(Some((-9, 215))), across(None));
}

#[test]
fn upright_east_asian_uses_vertical_origin_y_and_turned_synthetic_bold_rules() {
    use crate::testing::WordParts;

    let doc = |bold: bool| {
        let b = if bold { "<w:b/>" } else { "" };
        let body = format!(
            concat!(
                r#"<w:tbl><w:tblPr><w:tblW w:w="1000" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
                r#"<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#,
                r#"</w:tblPr><w:tblGrid><w:gridCol w:w="1000"/></w:tblGrid>"#,
                r#"<w:tr><w:trPr><w:trHeight w:val="3600" w:hRule="exact"/></w:trPr>"#,
                r#"<w:tc><w:tcPr><w:tcW w:w="1000" w:type="dxa"/><w:textDirection w:val="tbRlV"/></w:tcPr>"#,
                r#"<w:p><w:r><w:rPr>{b}<w:sz w:val="24"/></w:rPr><w:t>项目</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
            ),
            b = b,
        );
        let bytes = crate::testing::docx(&body).plain_styles().zip().unwrap();
        f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap()
    };
    let opts = crate::Options::default();
    let arts = crate::ArtPictures::new();

    let with_win = crate::layout(
        &doc(false),
        (
            &VertFont {
                voy: None,
                frame: None,
                synthetic_bold: false,
            },
            &arts,
        ),
        &opts,
    )
    .unwrap()
    .value;
    let with_voy = crate::layout(
        &doc(false),
        (
            &VertFont {
                voy: Some(220),
                frame: None,
                synthetic_bold: false,
            },
            &arts,
        ),
        &opts,
    )
    .unwrap()
    .value;
    let with_bold = crate::layout(
        &doc(true),
        (
            &VertFont {
                voy: Some(220),
                frame: None,
                synthetic_bold: true,
            },
            &arts,
        ),
        &opts,
    )
    .unwrap()
    .value;

    let ys = |list: &f_office_paint::DisplayList| -> (i64, i64) {
        let mut out = Vec::new();
        for item in list.pages()[0].items() {
            if let f_office_paint::Item::Glyphs(run) = item {
                for g in &run.glyphs {
                    out.push(g.y.units());
                }
            }
        }
        (out[0], out[1])
    };
    let (w0, w1) = ys(&with_win);
    let (v0, v1) = ys(&with_voy);
    let (b0, b1) = ys(&with_bold);

    // 1. vertical_origin_y (220/256) moves the upright glyph up from win_ascent (270/256) by
    //    (270 - 220)/256 * 12 pt = 2.34375 pt while keeping the 12 pt step intact.
    assert!(w0 - v0 > 2 * 25_400 && w0 - v0 < 3 * 25_400);
    assert_eq!(w1 - w0, v1 - v0);

    // 2. Turned synthetic bold moves the upright glyph down by about size/51 (~0.235 pt), whole
    //    dots on the default profile's dots, and shrinks the per-glyph step from 12.00 pt to
    //    251 of its 256 font units (~11.77 pt).
    assert!(b0 > v0 && b0 - v0 < 25_400 / 2);
    assert!(b1 - b0 < v1 - v0);
}

fn collect_glyph_runs<'a>(
    items: &'a [f_office_paint::Item],
    out: &mut Vec<&'a f_office_paint::GlyphRun>,
) {
    for item in items {
        match item {
            f_office_paint::Item::Glyphs(run) => out.push(run),
            f_office_paint::Item::Group(group) => collect_glyph_runs(&group.items, out),
            _ => {}
        }
    }
}

fn lrtbv_cell_package(dir: &str, runs: &str) -> f_office_opc::Package {
    use crate::testing::WordParts;

    let body = format!(
        concat!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="3000" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
            r#"<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#,
            r#"</w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>"#,
            r#"<w:tr><w:trPr><w:trHeight w:val="1200" w:hRule="exact"/></w:trPr>"#,
            r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:textDirection w:val="{dir}"/></w:tcPr>"#,
            r#"<w:p>{runs}</w:p></w:tc></w:tr></w:tbl>"#,
        ),
        dir = dir,
        runs = runs,
    );
    let bytes = crate::testing::docx(&body).plain_styles().zip().unwrap();
    f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap()
}

#[test]
fn lrtbv_and_tbv_turn_east_asian_glyphs_counterclockwise_on_horizontal_lines() {
    let opts = crate::Options::default();
    let arts = crate::ArtPictures::new();
    let font = VertFont {
        voy: Some(220),
        frame: None,
        synthetic_bold: false,
    };
    let mixed = r#"<w:r><w:rPr><w:sz w:val="36"/></w:rPr><w:t>AB</w:t></w:r><w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>项目</w:t></w:r>"#;

    let lrtbv = crate::layout(&lrtbv_cell_package("lrTbV", mixed), (&font, &arts), &opts).unwrap();
    let tbv = crate::layout(&lrtbv_cell_package("tbV", mixed), (&font, &arts), &opts).unwrap();
    assert_eq!(
        (lrtbv.warnings.len(), tbv.warnings.len()),
        (0, 0),
        "lrTbV and tbV cell directions emit no unsupported-value warnings",
    );
    assert_eq!(lrtbv.value.pages()[0].items(), tbv.value.pages()[0].items());

    let mut runs = Vec::new();
    collect_glyph_runs(lrtbv.value.pages()[0].items(), &mut runs);
    assert_eq!(runs.len(), 2);
    assert_eq!(
        (runs[0].turn, runs[1].turn, runs[1].glyphs[0].y),
        (None, Some(crate::layout::table::UP), runs[1].glyphs[1].y),
    );
    // Mixed sizes on one line: East Asian glyphs advance along +x and shift down from the
    // baseline by their own face's across offset, not the taller 18pt Latin run's axis.
    let dy = runs[1].glyphs[0].y - runs[0].glyphs[0].y;
    assert!(
        runs[1].glyphs[1].x > runs[1].glyphs[0].x
            && dy > Length::ZERO
            && dy < Length::from_units(25_400 * 2)
    );
}

#[test]
fn lrtbv_synthetic_bold_applies_turned_advance_shrink_and_origin_shift() {
    let opts = crate::Options::default();
    let arts = crate::ArtPictures::new();
    let regular = crate::layout(
        &lrtbv_cell_package(
            "lrTbV",
            r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>项目</w:t></w:r>"#,
        ),
        (
            &VertFont {
                voy: Some(220),
                frame: None,
                synthetic_bold: false,
            },
            &arts,
        ),
        &opts,
    )
    .unwrap()
    .value;
    let bold = crate::layout(
        &lrtbv_cell_package(
            "lrTbV",
            r#"<w:r><w:rPr><w:b/><w:sz w:val="24"/></w:rPr><w:t>项目</w:t></w:r>"#,
        ),
        (
            &VertFont {
                voy: Some(220),
                frame: None,
                synthetic_bold: true,
            },
            &arts,
        ),
        &opts,
    )
    .unwrap()
    .value;

    let xs = |list: &f_office_paint::DisplayList| -> (i64, i64) {
        let mut found = Vec::new();
        collect_glyph_runs(list.pages()[0].items(), &mut found);
        let out: Vec<i64> = found
            .into_iter()
            .flat_map(|run| run.glyphs.iter().map(|g| g.x.units()))
            .collect();
        (out[0], out[1])
    };
    let (p0, p1) = xs(&regular);
    let (b0, b1) = xs(&bold);
    assert!(b0 > p0 && b0 - p0 < 25_400 / 2);
    assert!(b1 - b0 < p1 - p0);
}

fn glyph_y_units(list: &f_office_paint::DisplayList, ch: char) -> i64 {
    let mut runs = Vec::new();
    collect_glyph_runs(list.pages()[0].items(), &mut runs);
    runs.into_iter()
        .flat_map(|run| {
            run.glyphs
                .iter()
                .filter(move |g| run.glyph_text(g) == Some(&ch.to_string()))
                .map(|g| g.y.units())
        })
        .next()
        .unwrap()
}

#[test]
fn starts_turned_cell_lines_on_page_vertical_dots_without_horizontal_offset() {
    let target = on_base_with(|profile| profile.with_variant(TurnedAcrossDots::PageDots));
    for (dir, ind) in [("tbRl", 2_i64), ("btLr", 1_i64)] {
        let cell = |ch: char| {
            format!(
                r#"<w:tcPr><w:textDirection w:val="{dir}"/></w:tcPr><w:p><w:r><w:t>{ch}</w:t></w:r></w:p>"#
            )
        };
        let props = format!(r#"<w:tblInd w:w="{ind}" w:type="dxa"/>"#);
        let c1 = cell('a');
        let c2 = cell('b');
        let c3 = cell('c');
        let body = table(
            &props,
            &[1700, 1701, 1702],
            &[(
                r#"<w:trHeight w:val="1803" w:hRule="exact"/>"#,
                &[&c1, &c2, &c3],
            )],
        );
        let list = pass_with(&body, ("", Some(15)), None, Numbering::default(), target).list;
        let ya = glyph_y_units(&list, 'a');
        let yb = glyph_y_units(&list, 'b');
        let yc = glyph_y_units(&list, 'c');
        assert_eq!(
            ya, yb,
            "{dir}: col 2 y ({yb}) must match col 1 y ({ya}) regardless of horizontal column dot"
        );
        assert_eq!(
            ya, yc,
            "{dir}: col 3 y ({yc}) must match col 1 y ({ya}) regardless of horizontal column dot"
        );
    }
}

#[test]
fn aligns_turned_cell_indented_right_edge_from_column_edge() {
    // Under PageDots + OnDots + FromColumnEdge on a 600-dpi device, a turned cell's frame starts
    // at 0 with width `along`. With `trHeight=1835` and `sz=6` top/bottom borders (`along = 1820
    // twips = 758 + 4/12 dots`) and `w:ind left="115" right="115"` (`47 + 11/12 dots` each):
    // - `start = snap(115 twips) = 48 dots`
    // - FromColumnEdge: `edge = difference_dot(1820, 115) = snap(1705 twips) = 710 dots`
    // - Start + snapped width: `48 + snap(1590 twips) = 48 + 663 = 711 dots` (1 dot too far!)
    // A right-aligned line in `btLr` must land 1 dot lower (larger y) with `ind=115` than with
    // `ind=113` (where `difference_dot(1820, 113) = snap(1707 twips) = 711 dots`).
    let cell = |ind: u32, ch: char| {
        format!(
            concat!(
                r#"<w:tcPr><w:textDirection w:val="btLr"/></w:tcPr>"#,
                r#"<w:p><w:pPr><w:ind w:left="{ind}" w:right="{ind}"/><w:jc w:val="right"/></w:pPr>"#,
                r#"<w:r><w:t>{ch}</w:t></w:r></w:p>"#,
            ),
            ind = ind,
            ch = ch,
        )
    };
    let c113 = cell(113, 'a');
    let c115 = cell(115, 'b');
    let body = table(
        r#"<w:tblBorders><w:top w:val="single" w:sz="6" w:space="0" w:color="000000"/><w:bottom w:val="single" w:sz="6" w:space="0" w:color="000000"/></w:tblBorders>"#,
        &[1500, 1500],
        &[(
            r#"<w:trHeight w:val="1835" w:hRule="exact"/>"#,
            &[&c113, &c115],
        )],
    );
    let mut checked = false;
    for target in crate::Target::all() {
        let profile = crate::profile::Profile::of(target).unwrap();
        let quirks = profile.quirks();
        if quirks.turned_across_dots != TurnedAcrossDots::PageDots
            || quirks.aligned_ends != crate::quirks::AlignedEnds::OnDots
            || quirks.aligned_line_edge != crate::quirks::AlignedLineEdge::FromColumnEdge
        {
            continue;
        }
        let device = profile.device();
        let list = pass_with(
            &body,
            ("", Some(15)),
            None,
            Numbering::default(),
            (device, quirks),
        )
        .list;
        let ya = glyph_y_units(&list, 'a');
        let yb = glyph_y_units(&list, 'b');
        assert_eq!(
            yb - ya,
            device.dots(1).units(),
            "{target}: btLr right-aligned ind=115 ({yb}) must lie 1 dot below ind=113 ({ya})"
        );
        checked = true;
    }
    assert!(checked);
}

fn glyph_x_units(list: &f_office_paint::DisplayList, ch: char) -> i64 {
    let mut runs = Vec::new();
    collect_glyph_runs(list.pages()[0].items(), &mut runs);
    runs.into_iter()
        .flat_map(|run| {
            run.glyphs
                .iter()
                .filter(move |g| run.glyph_text(g) == Some(&ch.to_string()))
                .map(|g| g.x.units())
        })
        .next()
        .unwrap()
}

fn tbrlv_target() -> (crate::grid::Device, crate::quirks::Quirks) {
    crate::layout::testing::target_at(600, |profile| {
        profile
            .with_variant(TurnedAcrossDots::PageDots)
            .with_variant(TurnedLineRoom::SizeShare)
            .with_variant(crate::quirks::CenteredLine::MiddlesShared)
            .with_variant(crate::quirks::CenteredMultiple::MiddleRounded)
            .with_variant(crate::quirks::UprightAcross::DrawnDots)
    })
}

fn tbrlv_single_run_dx(line: u32, rule: &str, sz: u32) -> i64 {
    let cell = |dir: &str, ch: char| {
        format!(
            concat!(
                r#"<w:tcPr><w:textDirection w:val="{dir}"/><w:vAlign w:val="center"/></w:tcPr>"#,
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{line}" w:lineRule="{rule}"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:sz w:val="{sz}"/></w:rPr><w:t>{ch}</w:t></w:r></w:p>"#,
            ),
            dir = dir,
            line = line,
            rule = rule,
            sz = sz,
            ch = ch,
        )
    };
    let c_tbrl = cell("tbRl", 'A');
    let c_tbrlv = cell("tbRlV", 'B');
    let body = table(
        "",
        &[1500, 1500],
        &[(
            r#"<w:trHeight w:val="1800" w:hRule="exact"/>"#,
            &[&c_tbrl, &c_tbrlv],
        )],
    );
    let list = pass_with(
        &body,
        ("", Some(15)),
        None,
        Numbering::default(),
        tbrlv_target(),
    )
    .list;
    let col_step = 1500 * Length::UNITS_PER_TWIP;
    (glyph_x_units(&list, 'B') - col_step) - glyph_x_units(&list, 'A')
}

#[test]
fn tbrlv_auto_text_alignment_matches_center_and_honors_explicit_baseline() {
    let target = tbrlv_target();
    let cell = |dir: &str, ta: Option<&str>, big: char, small: char| {
        let ta_xml = ta.map_or_else(String::new, |v| {
            format!(r#"<w:textAlignment w:val="{v}"/>"#)
        });
        format!(
            concat!(
                r#"<w:tcPr><w:textDirection w:val="{dir}"/><w:vAlign w:val="center"/></w:tcPr>"#,
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>{ta_xml}</w:pPr>"#,
                r#"<w:r><w:rPr><w:sz w:val="28"/></w:rPr><w:t>{big}</w:t></w:r>"#,
                r#"<w:r><w:rPr><w:sz w:val="16"/></w:rPr><w:t>{small}</w:t></w:r></w:p>"#,
            ),
            dir = dir,
            ta_xml = ta_xml,
            big = big,
            small = small,
        )
    };
    let c_tbrl = cell("tbRl", None, 'A', 'a');
    let c_auto = cell("tbRlV", None, 'B', 'b');
    let c_center = cell("tbRlV", Some("center"), 'C', 'c');
    let c_base = cell("tbRlV", Some("baseline"), 'D', 'd');
    let body = table(
        "",
        &[1500, 1500, 1500, 1500],
        &[(
            r#"<w:trHeight w:val="1800" w:hRule="exact"/>"#,
            &[&c_tbrl, &c_auto, &c_center, &c_base],
        )],
    );
    let list = pass_with(&body, ("", Some(15)), None, Numbering::default(), target).list;

    // `tbRl` (auto) and `tbRlV` (explicit baseline) keep both sizes on one baseline.
    assert_eq!(glyph_x_units(&list, 'A'), glyph_x_units(&list, 'a'));
    assert_eq!(glyph_x_units(&list, 'D'), glyph_x_units(&list, 'd'));

    // `tbRlV` (auto) centers the smaller run identically to `tbRlV` (explicit center), shifting it
    // right (+x = up toward line top in tbRlV) relative to the taller 14 pt run.
    let auto_shift = glyph_x_units(&list, 'b') - glyph_x_units(&list, 'B');
    let center_shift = glyph_x_units(&list, 'c') - glyph_x_units(&list, 'C');
    assert!(auto_shift > 0, "smaller run in tbRlV auto must center (+x)");
    assert_eq!(auto_shift, center_shift);
}

#[test]
fn tbrlv_exact_spacing_centers_runs_by_pixel_middle() {
    let dx = tbrlv_single_run_dx(360, "exact", 22);
    // Under exact spacing, `tbRlV`'s `auto -> center` shifts the run's baseline down its frame
    // (-x on the page) by its pixel middle (~3-4 pt at 11 pt).
    assert!(
        dx < -2 * 25_400 && dx > -5 * 25_400,
        "expected tbRlV exact line to shift -x by ~3-4 pt vs tbRl, got {dx}"
    );
}

#[test]
fn tbrlv_at_least_zero_includes_turned_descent_in_centered_half() {
    let dx = tbrlv_single_run_dx(0, "atLeast", 36);
    // For a single-face 18 pt AtLeast(0) line, `turned_room` grows ascent and descent symmetrically
    // by 1/64 of the size (~0.28 pt); `CenteredFace::half` must include that descent growth so
    // `tbRlV` stays within 1 dot of `tbRl` instead of shifting left by ~0.36 pt.
    assert!(
        dx.abs() <= DOT,
        "expected single-face 18 pt AtLeast(0) tbRlV within 1 dot of tbRl, got dx={dx}"
    );
}
