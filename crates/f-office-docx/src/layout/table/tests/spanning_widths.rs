//! The columns of tables of fixed layout with an explicit width whose spanning cells ask for
//! another width than their columns, and the floor that each column keeps while the columns
//! narrow to the table's width.

use f_office_units::Length;

use crate::grid::DOT;
use crate::layout::testing::{find, on_base_with, p, pass_with, table};
use crate::numbering::Numbering;
use crate::profile::Profile;
use crate::quirks::FixedTableColumns;

/// A cell that holds the paragraph `text` and asks for `twips`, over `span` grid columns.
fn cell(span: usize, twips: i64, text: &str) -> String {
    let merge = if span > 1 {
        format!(r#"<w:gridSpan w:val="{span}"/>"#)
    } else {
        String::new()
    };
    format!(
        r#"<w:tcPr><w:tcW w:w="{twips}" w:type="dxa"/>{merge}</w:tcPr>{}"#,
        p(text)
    )
}

/// The table's properties: an explicit width of `width` twips, the cells' left and right
/// margins of `margin` twips and single lines of `size` eighths of a point on every side, none
/// for 0.
fn props(width: i64, margin: i64, size: i64) -> String {
    sided_props(width, (margin, margin), size)
}

/// As [`props`], with the cells' left and right margins `left` and `right` twips.
fn sided_props(width: i64, (left, right): (i64, i64), size: i64) -> String {
    let lines = if size == 0 {
        String::new()
    } else {
        let edge = |name: &str| format!(r#"<w:{name} w:val="single" w:sz="{size}"/>"#);
        format!(
            "<w:tblBorders>{}{}{}{}{}{}</w:tblBorders>",
            edge("top"),
            edge("left"),
            edge("bottom"),
            edge("right"),
            edge("insideH"),
            edge("insideV")
        )
    };
    format!(
        r#"<w:tblW w:w="{width}" w:type="dxa"/>{lines}<w:tblCellMar><w:left w:w="{left}" w:type="dxa"/><w:right w:w="{right}" w:type="dxa"/></w:tblCellMar>"#
    )
}

/// The x of each letter of `letters` in a pass of `body` in mode 15, from the x of the first,
/// where the columns of a fixed table come from what its rows ask for.
fn starts(body: &str, letters: &[char]) -> Vec<i64> {
    starts_with(FixedTableColumns::RowNeeds, body, letters)
}

/// [`starts`] where the columns of a fixed table come as `columns` says.
fn starts_with(columns: FixedTableColumns, body: &str, letters: &[char]) -> Vec<i64> {
    starts_on(|profile| profile.with_variant(columns), body, letters)
}

/// The x of each letter of `letters` in a pass of `body` in mode 15 on the base profile as
/// `change` makes it, from the x of the first.
pub(super) fn starts_on(
    change: impl FnOnce(&Profile) -> Profile,
    body: &str,
    letters: &[char],
) -> Vec<i64> {
    let target = on_base_with(change);
    let pass = pass_with(body, ("", Some(15)), None, Numbering::default(), target);
    let xs: Vec<i64> = letters.iter().map(|ch| find(&pass.list, *ch).1).collect();
    xs.iter().map(|x| x - xs[0]).collect()
}

/// Asserts that each of `found` lies within a dot of the twips of `expected`.
pub(super) fn assert_near(found: &[i64], expected: &[i64]) {
    assert_eq!(found.len(), expected.len());
    for (x, twips) in found.iter().zip(expected) {
        let want = twips * Length::UNITS_PER_TWIP;
        assert!(
            (x - want).abs() <= DOT,
            "{found:?} against {expected:?} twips"
        );
    }
}

#[test]
fn spanning_cell_that_asks_for_more_moves_every_rows_edges() {
    // The grid is as wide as the table. The cell over the first two columns asks for 200 twips
    // more: the second column widens to 1,700, and the columns 1,500, 1,700 and 1,500 narrow to
    // 4,500, each above its floor of 20 twips (no margins, no lines): 1,436, 1,628 and 1,436.
    let rows = [
        cell(2, 3200, "a"),
        cell(1, 1500, "b"),
        cell(1, 1500, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second)],
    );
    assert_near(
        &starts(&body, &['c', 'd', 'e', 'b']),
        &[0, 1436, 3064, 3064],
    );
}

#[test]
fn saved_grid_as_wide_as_the_table_stays_whatever_its_cells_ask_for() {
    // As in the test above, but the columns come from the saved grid: it is as wide as the
    // table, so it stays, and the spanning cell's 200 twips more change nothing.
    let rows = [
        cell(2, 3200, "a"),
        cell(1, 1500, "b"),
        cell(1, 1500, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second)],
    );
    assert_near(
        &starts_with(FixedTableColumns::SavedGrid, &body, &['c', 'd', 'e', 'b']),
        &[0, 1500, 3000, 3000],
    );
}

#[test]
fn spanning_cell_that_asks_for_less_keeps_the_grid() {
    let rows = [
        cell(2, 2800, "a"),
        cell(1, 1500, "b"),
        cell(1, 1500, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second)],
    );
    assert_near(
        &starts(&body, &['c', 'd', 'e', 'b']),
        &[0, 1500, 3000, 3000],
    );
}

/// A table of three columns of 200, 200 and 4,100 twips, 4,500 wide, with margins of 108 twips:
/// in the first row a cell over the first two columns that asks for `asks` twips and a single
/// cell, in the second three single cells.
fn narrow_columns_under_a_span(asks: i64) -> String {
    let rows = [
        cell(2, asks, "a"),
        cell(1, 4100, "b"),
        cell(1, 200, "c"),
        cell(1, 200, "d"),
        cell(1, 4100, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    table(
        &props(4500, 108, 0),
        &[200, 200, 4100],
        &[("", &first), ("", &second)],
    )
}

#[test]
fn column_of_a_single_cell_rises_to_its_floor_after_the_spanning_cells_widen() {
    // The spanning cell asks for 450, 50 more than its columns of 200 and 200: the second column
    // widens to 250. Then the first, whose cell keeps 236 twips (its two margins of 108, and 20
    // more), rises to 236, and the columns 236, 250 and 4,100 narrow to 4,500 by what they hold
    // above their floors (none, 14 and 3,864): 236, 250 and 4,014. Against floors counted in what
    // the spanning cell asks for (472), nothing would widen: 236, 236 and 4,028.
    let body = narrow_columns_under_a_span(450);
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 236, 486]);
}

#[test]
fn spanning_cell_widens_against_its_columns_before_they_rise_to_their_floors() {
    // The spanning cell asks for 600, 200 more than its columns: the second column widens to
    // 400 and the first rises to 236. The columns 236, 400 and 4,100 narrow to 4,500 by what
    // they hold above their floors of 236 (none, 164 and 3,864): 236, 390 and 3,874.
    let body = narrow_columns_under_a_span(600);
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 236, 626]);
}

#[test]
fn columns_of_single_cells_rise_to_their_floors_without_a_spanning_cell_that_widens() {
    // The spanning cell asks for its columns' sum. The two columns of 200 rise to their floors
    // of 236 all the same, and the table of 4,000 takes the 572 twips from the wide column
    // alone: 236, 236 and 3,528. Without the rise, the narrow columns would keep 200 (no width
    // above their floors to give): 200, 200 and 3,600.
    let rows = [
        cell(2, 400, "a"),
        cell(1, 4100, "b"),
        cell(1, 200, "c"),
        cell(1, 200, "d"),
        cell(1, 4100, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    let body = table(
        &props(4000, 108, 0),
        &[200, 200, 4100],
        &[("", &first), ("", &second)],
    );
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 236, 472]);
}

#[test]
fn column_without_a_cell_of_its_own_takes_what_a_spanning_cell_ending_at_it_needs() {
    // No cell spans the second column alone. The first column takes the 1,700 that the second
    // row's first cell asks for; the second, the 3,000 of the first row's spanning cell less
    // 1,700: 1,300; the third, the most that a cell ending at it needs: the second row's
    // spanning cell, 3,000 less 1,300, 1,700. The columns 1,700, 1,300 and 1,700 narrow to
    // 4,500 above floors of 20: 1,627, 1,245 and 1,628.
    let rows = [
        cell(2, 3000, "a"),
        cell(1, 1500, "b"),
        cell(1, 1700, "c"),
        cell(2, 3000, "d"),
        cell(3, 4500, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 2] = [&rows[2], &rows[3]];
    let third: [&str; 1] = [&rows[4]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second), ("", &third)],
    );
    assert_near(&starts(&body, &['a', 'b', 'd']), &[0, 2872, 1627]);
}

#[test]
fn columns_start_as_the_widest_single_cell() {
    // The first row asks for 1,300 for the first column, the third row for 1,500: the columns
    // start at 1,500 each. The spanning cell asks for 200 more than its two columns, the second
    // widens to 1,700, and the columns narrow to 4,500: 1,436, 1,628 and 1,436. From the first
    // row's 1,300 the second column would widen to 1,900: 1,245, 1,819 and 1,436.
    let rows = [
        cell(1, 1300, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
        cell(2, 3200, "a"),
        cell(1, 1500, "b"),
        cell(1, 1500, "f"),
        cell(1, 1500, "g"),
        cell(1, 1500, "h"),
    ];
    let first: [&str; 3] = [&rows[0], &rows[1], &rows[2]];
    let second: [&str; 2] = [&rows[3], &rows[4]];
    let third: [&str; 3] = [&rows[5], &rows[6], &rows[7]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second), ("", &third)],
    );
    assert_near(
        &starts(&body, &['c', 'd', 'e', 'b']),
        &[0, 1436, 3064, 3064],
    );
}

#[test]
fn narrowest_spanning_cell_widens_first() {
    // The cell over two columns (second row) widens the second column to 1,900 first; the cell
    // over three (first row) then lacks 400 and widens the third to 1,900. The columns 1,500,
    // 1,900 and 1,900 narrow to 4,500 above floors of 20: 1,274, 1,613 and 1,613. In the order
    // of the rows the third column would widen to 2,300 and the second to 1,900 after it.
    let rows = [
        cell(3, 5300, "a"),
        cell(2, 3400, "b"),
        cell(1, 1500, "c"),
        cell(1, 1500, "d"),
        cell(1, 1500, "e"),
        cell(1, 1500, "f"),
    ];
    let first: [&str; 1] = [&rows[0]];
    let second: [&str; 2] = [&rows[1], &rows[2]];
    let third: [&str; 3] = [&rows[3], &rows[4], &rows[5]];
    let body = table(
        &props(4500, 0, 0),
        &[1500, 1500, 1500],
        &[("", &first), ("", &second), ("", &third)],
    );
    assert_near(
        &starts(&body, &['d', 'e', 'f', 'c']),
        &[0, 1274, 2887, 2887],
    );
}

#[test]
fn narrowing_column_keeps_the_larger_of_margin_and_half_line() {
    // Nothing widens: the spanning cell asks for its columns' sum. The columns 1,200, 3,000
    // and 4,800 narrow to 6,000; with margins of 108 and lines of 3 pt each keeps its two
    // margins, 216 twips, and 20 more, 236 twips: 851, 2,000 and 3,149 (by the margins alone, 847, 2,000 and
    // 3,153).
    let rows = [
        cell(2, 4200, "a"),
        cell(1, 4800, "b"),
        cell(1, 1200, "c"),
        cell(1, 3000, "d"),
        cell(1, 4800, "e"),
    ];
    let first: [&str; 2] = [&rows[0], &rows[1]];
    let second: [&str; 3] = [&rows[2], &rows[3], &rows[4]];
    let body = table(
        &props(6000, 108, 24),
        &[1200, 3000, 4800],
        &[("", &first), ("", &second)],
    );
    assert_near(&starts(&body, &['c', 'd', 'e', 'b']), &[0, 851, 2851, 2851]);
}

#[test]
fn narrowing_column_without_margins_keeps_half_its_lines() {
    // Margins of 0 and lines of 3 pt (60 twips): each column keeps its two half lines, 60
    // twips, and 20 more, 80 twips. The columns 1,200, 3,000 and 4,800 narrow to 6,000: 816, 2,000 and
    // 3,184.
    let rows = [cell(1, 1200, "c"), cell(1, 3000, "d"), cell(1, 4800, "e")];
    let only: [&str; 3] = [&rows[0], &rows[1], &rows[2]];
    let body = table(&props(6000, 0, 24), &[1200, 3000, 4800], &[("", &only)]);
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 816, 2816]);
}

#[test]
fn narrowing_column_keeps_the_larger_of_its_margins_and_its_half_lines_together() {
    // Margins of 0 on the left and 200 on the right and lines of 3 pt (60 twips): each column
    // keeps the larger of its margins together (200) and its half lines together (60), and 20
    // more, 220 twips. The columns 1,200, 3,000 and 4,800 narrow to 6,000: 847, 2,000 and
    // 3,153. The larger of margin and half line on each side apart would keep 250: 855, 2,000
    // and 3,145.
    let rows = [cell(1, 1200, "c"), cell(1, 3000, "d"), cell(1, 4800, "e")];
    let only: [&str; 3] = [&rows[0], &rows[1], &rows[2]];
    let body = table(
        &sided_props(6000, (0, 200), 24),
        &[1200, 3000, 4800],
        &[("", &only)],
    );
    assert_near(&starts(&body, &['c', 'd', 'e']), &[0, 847, 2847]);
}

/// A table of 4,500 twips of three groups of three columns of 150 twips and a column of 3,150,
/// without margins or lines. Its first row holds in each group a cell over the first two columns
/// that asks for `excess` twips more and a cell over the third that asks for as much less, then
/// the wide column's cell, so that its edges lie at most `excess` twips from the grid's; its
/// second row holds a cell over each column that asks for its width.
fn drifting_groups(excess: i64) -> String {
    let mut first: Vec<String> = Vec::new();
    for (pair, third) in [('a', 'b'), ('c', 'd'), ('e', 'f')] {
        first.push(cell(2, 300 + excess, &pair.to_string()));
        first.push(cell(1, 150 - excess, &third.to_string()));
    }
    first.push(cell(1, 3150, "g"));
    let mut second: Vec<String> = "hijklmnop"
        .chars()
        .map(|letter| cell(1, 150, &letter.to_string()))
        .collect();
    second.push(cell(1, 3150, "q"));
    let first: Vec<&str> = first.iter().map(String::as_str).collect();
    let second: Vec<&str> = second.iter().map(String::as_str).collect();
    let mut grid = vec![150; 9];
    grid.push(3150);
    table(&props(4500, 0, 0), &grid, &[("", &first), ("", &second)])
}

#[test]
fn rows_edges_near_the_grid_move_the_columns_too() {
    // Each spanning cell asks for 3 twips more and the next cell for 3 fewer, so that no edge of
    // the first row lies more than 3 twips from the grid's. The second column of each group still
    // widens to 153, and the columns narrow to 4,500 by what they hold above their floors of 20
    // twips (130, 133, 130, ... and 3,130): 7 twips from the wide column, the 2 twips left one to
    // each of the first two columns. The wide column starts at 1,357.
    assert_near(&starts(&drifting_groups(3), &['a', 'g']), &[0, 1357]);
}

#[test]
fn rows_edges_far_from_the_grid_move_the_columns() {
    // Each spanning cell asks for 10 twips more: the second column of each group widens to 160,
    // and the columns narrow to 4,500 by what they hold above their floors of 20 twips (130,
    // 140, 130, ... and 3,130): 1, 1, 1, ... and 22 twips, one twip left to the first column.
    // The wide column starts at 1,372.
    assert_near(&starts(&drifting_groups(10), &['a', 'g']), &[0, 1372]);
}

/// A cell that holds the paragraph `text` and asks for `fiftieths` of a percent of the table's
/// width, over `span` grid columns.
fn percent_cell(span: usize, fiftieths: i64, text: &str) -> String {
    cell(span, 0, text).replace(
        r#"<w:tcW w:w="0" w:type="dxa"/>"#,
        &format!(r#"<w:tcW w:w="{fiftieths}" w:type="pct"/>"#),
    )
}

#[test]
fn cells_in_percents_ask_for_their_share_of_the_table() {
    // Every row asks for 30 % and 70 % of a table of 9,000 twips whose grid is 4,500 and 4,500:
    // the columns are 2,700 and 6,300.
    let row = [percent_cell(1, 1500, "a"), percent_cell(1, 3500, "b")];
    let cells: [&str; 2] = [&row[0], &row[1]];
    let body = table(
        &props(9000, 0, 0),
        &[4500, 4500],
        &[("", &cells), ("", &cells)],
    );
    assert_near(&starts(&body, &['a', 'b']), &[0, 2700]);
}

#[test]
fn columns_too_wide_for_cells_in_percents_cut_the_last_column() {
    // The first and last rows ask for 2,700, 2,700 and 3,600 twips, the second for 6,300 over
    // the first two columns and 2,700, all in percents of 9,000. The columns need 2,700, 3,600
    // and 3,600, 900 more than the table: they do not scale, and the last column takes what the
    // others leave, 2,700.
    let outer = [
        percent_cell(1, 1500, "a"),
        percent_cell(1, 1500, "b"),
        percent_cell(1, 2000, "c"),
    ];
    let middle = [percent_cell(2, 3500, "d"), percent_cell(1, 1500, "e")];
    let outer: [&str; 3] = [&outer[0], &outer[1], &outer[2]];
    let middle: [&str; 2] = [&middle[0], &middle[1]];
    let body = table(
        &props(9000, 0, 0),
        &[2700, 2700, 3600],
        &[("", &outer), ("", &middle), ("", &outer)],
    );
    assert_near(
        &starts(&body, &['a', 'b', 'c', 'e']),
        &[0, 2700, 6300, 6300],
    );
}

#[test]
fn columns_too_wide_for_cells_in_percents_keep_the_floor_of_the_last_column() {
    // Every row asks for 60 %, 39.9 % and 30 % of 10,000 twips: 6,000, 3,990 and 3,000. The
    // first keeps its width, the second keeps what leaves the last its floor of 20 twips (no
    // margins, no lines), 3,980, and the last takes the 20 twips left.
    let row = [
        percent_cell(1, 3000, "a"),
        percent_cell(1, 1995, "b"),
        percent_cell(1, 1500, "c"),
    ];
    let cells: [&str; 3] = [&row[0], &row[1], &row[2]];
    let body = table(
        &props(10_000, 0, 0),
        &[3334, 3333, 3333],
        &[("", &cells), ("", &cells)],
    );
    assert_near(&starts(&body, &['a', 'b', 'c']), &[0, 6000, 9980]);
}

#[test]
fn column_in_twips_beside_cells_in_percents_widens_to_fill_the_table() {
    // Every row asks for 30 % of 9,000 twips and 2,000 twips: the column in percents keeps its
    // 2,700 and the column in twips widens to the 6,300 that is left.
    let row = [percent_cell(1, 1500, "a"), cell(1, 2000, "b")];
    let cells: [&str; 2] = [&row[0], &row[1]];
    let body = table(
        &props(9000, 0, 0),
        &[4500, 4500],
        &[("", &cells), ("", &cells)],
    );
    assert_near(&starts(&body, &['a', 'b']), &[0, 2700]);
}

/// A cell of one column that asks for `twips` in a merge over rows: its first cell, holding the
/// paragraph `text`, with `restart`, else a cell that continues it.
fn merged_cell(twips: i64, restart: bool, text: &str) -> String {
    let merge = if restart {
        r#"<w:vMerge w:val="restart"/>"#
    } else {
        "<w:vMerge/>"
    };
    format!(
        r#"<w:tcPr><w:tcW w:w="{twips}" w:type="dxa"/>{merge}</w:tcPr>{}"#,
        p(text)
    )
}

#[test]
fn cell_that_continues_a_merge_over_rows_asks_for_nothing() {
    // The first column is merged over two rows: its first cell asks for 3,000 twips and the cell
    // that continues it for 8,000. Only the first counts, so the three columns of 3,000 fill the
    // table of 9,000 and stay.
    let first = [
        merged_cell(3000, true, "a"),
        cell(1, 3000, "b"),
        cell(1, 3000, "c"),
    ];
    let second = [
        merged_cell(8000, false, ""),
        cell(1, 3000, "d"),
        cell(1, 3000, "e"),
    ];
    let third = [cell(1, 3000, "f"), cell(1, 3000, "g"), cell(1, 3000, "h")];
    let rows: [[&str; 3]; 3] = [
        [&first[0], &first[1], &first[2]],
        [&second[0], &second[1], &second[2]],
        [&third[0], &third[1], &third[2]],
    ];
    let body = table(
        &props(9000, 0, 0),
        &[3000, 3000, 3000],
        &[("", &rows[0]), ("", &rows[1]), ("", &rows[2])],
    );
    assert_near(
        &starts(&body, &['f', 'g', 'h', 'd']),
        &[0, 3000, 6000, 3000],
    );
}

#[test]
fn table_of_a_percent_takes_its_width_in_whole_twips_before_its_parts() {
    // A table of 2,019 fiftieths of a text column of 9,360 twips is 3,779.568 twips wide, and
    // takes 3,780. Each of its 40 narrow parts of 84 fiftieths is then 63.504 twips and rounds
    // to 64, and the 20 twips over come off the first 20 columns, so the 21st starts at 1,260.
    // From the width in fractions of a twip, each would be 63.497 twips and round to 63, the
    // first 20 would take the 20 twips left, and the 21st would start at 1,280.
    let props = props(0, 0, 0).replace(
        r#"<w:tblW w:w="0" w:type="dxa"/>"#,
        r#"<w:tblW w:w="2019" w:type="pct"/>"#,
    );
    let parts: Vec<String> = (0..41)
        .map(|column| {
            let text = match column {
                0 => "a",
                20 => "b",
                40 => "c",
                _ => "",
            };
            percent_cell(1, if column == 40 { 1640 } else { 84 }, text)
        })
        .collect();
    let row: Vec<&str> = parts.iter().map(String::as_str).collect();
    let over = percent_cell(41, 5000, "");
    let grid: Vec<i64> = std::iter::repeat_n(63, 40).chain([1259]).collect();
    let page = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#;
    let body = table(
        &props,
        &grid,
        &[("", &row), ("", &[over.as_str()]), ("", &row)],
    ) + page;
    assert_near(&starts(&body, &['a', 'b', 'c']), &[0, 1260, 2540]);
}
