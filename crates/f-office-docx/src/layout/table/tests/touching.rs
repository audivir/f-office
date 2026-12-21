//! Two tables in the flow that touch, the second right after the first with no paragraph
//! between them: one grid of the column lines of both, the second table's own lines and cell
//! margins on its rows, and the layout of both as one table where the target joins them.

use f_office_paint::{DisplayList, Item};
use f_office_units::Length;

use crate::body::{Block, Body};
use crate::layout::table::touching::join;
use crate::layout::testing::{NORMAL, find_all, on_base_with, p, parse, pass_with, table};
use crate::mode::{CompatibilityMode, ModeRules};
use crate::ns::W;
use crate::numbering::Numbering;
use crate::quirks::{BodyFieldResults, TouchingTables};
use crate::reader::PartReader;
use crate::table::{Side, Table};

/// A length in twips, in layout units.
fn twips(twips: i64) -> Length {
    Length::from_units(twips * Length::UNITS_PER_TWIP)
}

/// The tables of the body `xml`, as the reader reads them.
fn tables_of(xml: &str) -> Vec<Table> {
    let doc = parse(&format!(r#"<w:body xmlns:w="{W}">{xml}</w:body>"#));
    let quirks = crate::grid::base_quirks();
    let body = Body::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        (
            crate::reader::settings::ReaderSettings::of(&quirks)
                .with_body_results(BodyFieldResults::ComputesFields),
            ModeRules::of(CompatibilityMode::read(Some(15))),
        ),
    );
    body.blocks
        .into_iter()
        .filter_map(|block| match block {
            Block::Table(table) => Some(*table),
            Block::Paragraph(_) => None,
        })
        .collect()
}

/// The grid columns before, in each cell of and after each row of `table`.
fn columns(table: &Table) -> Vec<(usize, Vec<usize>, usize)> {
    table
        .rows
        .iter()
        .map(|row| {
            let spans = row.cells.iter().map(|cell| cell.span.get()).collect();
            (row.grid_before, spans, row.grid_after)
        })
        .collect()
}

/// Joins the second of the two tables of `xml` to the first, without a table style.
fn joined(xml: &str) -> Table {
    let mut tables = tables_of(xml).into_iter();
    let (Some(mut whole), Some(next)) = (tables.next(), tables.next()) else {
        panic!("two tables");
    };
    join(
        &mut whole,
        &next,
        &crate::table::TableProps::default(),
        None,
    );
    whole
}

#[test]
fn puts_the_columns_of_both_tables_in_one_grid_placed_by_their_indents() {
    // The second table's lines lie 1000 twips right of the first table's: the joined grid has
    // a line every 1000 twips, the first table's cells span two columns from the first, and
    // the second table's two columns from the second.
    let first = table("", &[2000, 2000], &[("", &[&p("a"), &p("c")])]);
    let second = table(
        r#"<w:tblInd w:w="1000" w:type="dxa"/>"#,
        &[2000, 2000],
        &[("", &[&p("b"), &p("d")])],
    );
    let whole = joined(&(first + &second));
    assert_eq!(whole.grid, vec![twips(1000); 5]);
    assert_eq!(
        columns(&whole),
        vec![(0, vec![2, 2], 0), (1, vec![2, 2], 0)]
    );
}

#[test]
fn starts_the_joined_table_at_the_second_tables_indent_where_it_lies_further_left() {
    let first = table(
        r#"<w:tblInd w:w="500" w:type="dxa"/>"#,
        &[2000],
        &[("", &[&p("a")])],
    );
    let second = table("", &[3000], &[("", &[&p("b")])]);
    let whole = joined(&(first + &second));
    assert_eq!(whole.grid, vec![twips(500), twips(2000), twips(500)]);
    assert_eq!(whole.props.indent, Some(Length::ZERO));
    assert_eq!(columns(&whole), vec![(1, vec![1], 0), (0, vec![3], 0)]);
}

#[test]
fn keeps_a_column_of_no_width_and_the_columns_before_and_after_the_cells() {
    // The first table has a column of no width between its two cells; the second table's row
    // skips its first column and leaves its last one.
    let first = table("", &[2000, 0, 2000], &[("", &[&p("a"), &p("e"), &p("c")])]);
    let second = table(
        "",
        &[1000, 2000, 1000],
        &[(
            r#"<w:gridBefore w:val="1"/><w:gridAfter w:val="1"/>"#,
            &[&p("b")],
        )],
    );
    let whole = joined(&(first + &second));
    assert_eq!(
        whole.grid,
        vec![twips(1000), twips(1000), twips(0), twips(1000), twips(1000)]
    );
    assert_eq!(
        columns(&whole),
        vec![(0, vec![2, 1, 2], 0), (1, vec![3], 1)]
    );
}

#[test]
fn gives_the_second_tables_rows_its_own_lines_and_cell_margins() {
    // The first table has lines and cell margins of 108 twips at its sides; the second has
    // no lines and margins of 432 twips. Each of the second table's rows sets no line on every
    // side and its own margins, over its own exceptions.
    let lines = r#"<w:tblBorders><w:top w:val="single" w:sz="4"/><w:left w:val="single" w:sz="4"/><w:bottom w:val="single" w:sz="4"/><w:right w:val="single" w:sz="4"/><w:insideH w:val="single" w:sz="4"/><w:insideV w:val="single" w:sz="4"/></w:tblBorders>"#;
    let margins = |side: i64| {
        format!(
            r#"<w:tblCellMar><w:left w:w="{side}" w:type="dxa"/><w:right w:w="{side}" w:type="dxa"/></w:tblCellMar>"#
        )
    };
    let first = table(
        &format!("{lines}{}", margins(108)),
        &[2000],
        &[("", &[&p("a")])],
    );
    let own = r#"<w:tblPrEx><w:jc w:val="center"/></w:tblPrEx>"#;
    let second = table(&margins(432), &[2000], &[("", &[&p("b")])])
        .replace("<w:tr><w:trPr>", &format!("<w:tr>{own}<w:trPr>"));
    let whole = joined(&(first + &second));
    let exceptions = &whole.rows[1].exceptions;
    let sides = &exceptions.borders;
    assert_eq!(
        [
            sides.top,
            sides.left,
            sides.bottom,
            sides.right,
            sides.inside_h,
            sides.inside_v
        ],
        [Some(Side::Nil); 6]
    );
    assert_eq!(exceptions.margins.left, Some(twips(432)));
    assert_eq!(exceptions.margins.right, Some(twips(432)));
    assert_eq!(exceptions.margins.top, None);
    assert_eq!(
        exceptions.alignment,
        Some(crate::table::TableAlignment::Center)
    );
    assert_eq!(
        whole.rows[0].exceptions,
        crate::table::TableProps::default()
    );
}

/// The tops of the rectangles of the first page of `list` whose red is `red`, in layout units.
fn tops_of(list: &DisplayList, red: u8) -> Vec<i64> {
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) if r.color.r == red && r.width > r.height => Some(r.y.units()),
            _ => None,
        })
        .collect()
}

/// Two tables of one column of 2000 twips that touch: the first of two rows, `x` over `a`,
/// with a bottom line of 3 pt whose red is 255, the second of one row, `b`, with a top line
/// of 3 pt whose red is 128, both with inside lines between rows of 0.5 pt whose red is 64,
/// in the table styles `styles`.
fn touching_pair(styles: (&str, &str)) -> String {
    let line = |side: &str, size: u32, color: &str| {
        format!(r#"<w:{side} w:val="single" w:sz="{size}" w:color="{color}"/>"#)
    };
    let style = |id: &str| {
        if id.is_empty() {
            String::new()
        } else {
            format!(r#"<w:tblStyle w:val="{id}"/>"#)
        }
    };
    let first = format!(
        "{}<w:tblBorders>{}{}</w:tblBorders>",
        style(styles.0),
        line("bottom", 24, "FF0000"),
        line("insideH", 4, "404040")
    );
    let second = format!(
        "{}<w:tblBorders>{}{}</w:tblBorders>",
        style(styles.1),
        line("top", 24, "800000"),
        line("insideH", 4, "404040")
    );
    table(&first, &[2000], &[("", &[&p("x")]), ("", &[&p("a")])])
        + &table(&second, &[2000], &[("", &[&p("b")])])
}

/// The layout of `body` with the table styles `styles` in mode 15 under `variant`.
fn lay_out_pair(body: &str, styles: &str, variant: TouchingTables) -> DisplayList {
    let target = on_base_with(|profile| profile.with_variant(variant));
    pass_with(body, (styles, Some(15)), None, Numbering::default(), target).list
}

/// The baselines of `x`, `a` and `b` on the first page of `list`, in device dots.
fn baselines(list: &DisplayList) -> [i64; 3] {
    ['x', 'a', 'b'].map(|ch| find_all(list, ch)[0].2)
}

#[test]
fn lays_out_touching_tables_of_one_style_as_one_table_where_asked() {
    // Apart, the first table ends with its red line and the second starts with its own, so
    // that `b` lies more than 10 dots further below `a` than `a` below `x`. Joined, only the
    // inside line lies between `a` and `b`, a row's step below, within the dot to which each
    // row's bottom rounds.
    let body = touching_pair(("", ""));
    let apart = lay_out_pair(&body, NORMAL, TouchingTables::Apart);
    assert_eq!(tops_of(&apart, 255).len(), 1);
    assert_eq!(tops_of(&apart, 128).len(), 1);
    let [x, a, b] = baselines(&apart);
    assert!(b - a > a - x + 10);
    let joined = lay_out_pair(&body, NORMAL, TouchingTables::OneStyleJoined);
    assert_eq!(tops_of(&joined, 255), Vec::<i64>::new());
    assert_eq!(tops_of(&joined, 128), Vec::<i64>::new());
    assert_eq!(tops_of(&joined, 64).len(), 2);
    let [x, a, b] = baselines(&joined);
    assert!((b - a - (a - x)).abs() <= 1);
}

#[test]
fn joins_tables_that_take_one_style_and_keeps_tables_of_two_styles_apart() {
    // A table that names the default table style takes the same style as one that names none,
    // and a style named by another name is another style, also where it sets the same.
    let styles = format!(
        r#"{NORMAL}<w:style w:type="table" w:styleId="A"><w:basedOn w:val="TableNormal"/></w:style><w:style w:type="table" w:styleId="B"><w:basedOn w:val="TableNormal"/></w:style>"#
    );
    for (pair, joins) in [
        (("TableNormal", ""), true),
        (("A", "A"), true),
        (("A", ""), false),
        (("", "A"), false),
        (("A", "B"), false),
        (("Missing", ""), true),
    ] {
        let list = lay_out_pair(
            &touching_pair(pair),
            &styles,
            TouchingTables::OneStyleJoined,
        );
        assert_eq!(tops_of(&list, 255).is_empty(), joins, "{pair:?}");
    }
}

#[test]
fn takes_no_part_in_a_join_with_a_table_without_rows() {
    // A table whose rows all go, which a view without markup leaves without rows and without
    // properties, holds no rows to join: the table in its own grid and indent after it lays out
    // as it does where the target keeps touching tables apart.
    let own = r#"<w:tblInd w:w="720" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="24" w:color="FF0000"/><w:insideV w:val="single" w:sz="4" w:color="404040"/></w:tblBorders>"#;
    let after = table(own, &[1000, 3000], &[("", &[&p("a"), &p("b")])]);
    let body = format!("{}<w:tbl/>{after}<w:tbl/>{}", p("x"), p("y"));
    let apart = lay_out_pair(&body, NORMAL, TouchingTables::Apart);
    let joined = lay_out_pair(&body, NORMAL, TouchingTables::OneStyleJoined);
    assert_eq!(joined, apart);
}
