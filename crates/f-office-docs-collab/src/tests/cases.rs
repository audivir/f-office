//! The conflict cases of the plan, each with two copies that edit at the same time and a third
//! that takes both updates at once, in both orders of delivery and both orders of the actors'
//! IDs.

use f_office::LinkTarget;
use f_office::transaction::{
    Affinity, Edit, GridSlot, NodeKey, ParagraphProperty, RunProperty, VerticalMerge,
};
use f_office::{Alignment, Limits};
use f_office_docs::editor::SourceHost;

use super::{
    Client, Room, body_paragraphs, chars_before, delete, document, edit, enter, format,
    position_on, range, tables, texts, type_at, type_each,
};
use crate::content::paragraph_of;
use crate::doc::open_source;

/// The actors of copies A, B and C, in the two orders of A and B.
const ACTORS: [[u64; 3]; 2] = [[1, 2, 3], [2, 1, 3]];

/// Runs `a` on copy A and `b` on copy B of a room of `docx` at the same time, gives each its
/// other's updates and copy C both, and checks that the copies hold one document; then
/// `check`, with whether A's actor is the lower. Each order of the actors and of C's delivery
/// runs once.
fn concurrent(
    docx: &[u8],
    a: impl Fn(&mut Client),
    b: impl Fn(&mut Client),
    check: impl Fn(&Room, bool),
) {
    for actors in ACTORS {
        for a_first in [true, false] {
            let mut room = Room::new(docx, &actors);
            a(room.client(0));
            b(room.client(1));
            let (from_a, from_b) = (room.take(0), room.take(1));
            room.deliver(0, &from_b);
            room.deliver(1, &from_a);
            if a_first {
                room.deliver(2, &from_a);
                room.deliver(2, &from_b);
            } else {
                room.deliver(2, &from_b);
                room.deliver(2, &from_a);
            }
            room.check();
            check(&room, actors[0] < actors[1]);
        }
    }
}

/// The text of the first paragraph of the body of copy C.
fn first_text(room: &Room) -> String {
    texts(room.clients[2].source())[0].clone()
}

/// The value of the mark `key` on each character of paragraph `paragraph` of the body of
/// `client`.
fn marks(client: &Client, paragraph: usize, key: &str) -> Vec<Option<String>> {
    let source = client.source();
    let node = body_paragraphs(source)[paragraph];
    let content = paragraph_of(&source.paragraph_elements(node).unwrap());
    content
        .char_marks()
        .into_iter()
        .map(|marks| marks.get(key).cloned())
        .collect()
}

/// The characters of `marks` whose mark has a value.
fn marked(marks: &[Option<String>]) -> Vec<usize> {
    marks
        .iter()
        .enumerate()
        .filter_map(|(index, value)| value.as_ref().map(|_| index))
        .collect()
}

/// The characters of `marks` whose mark's markup holds `value`.
fn with_value(marks: &[Option<String>], value: &str) -> Vec<usize> {
    marks
        .iter()
        .enumerate()
        .filter_map(|(index, mark)| {
            mark.as_deref()
                .filter(|markup| markup.contains(value))
                .map(|_| index)
        })
        .collect()
}

/// The paragraph properties of paragraph `paragraph` of the body of `client`.
fn properties(client: &Client, paragraph: usize) -> Vec<String> {
    let source = client.source();
    let node = body_paragraphs(source)[paragraph];
    paragraph_of(&source.paragraph_elements(node).unwrap())
        .properties
        .into_iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect()
}

/// The place in its run of the start of `run` in `text`, which must hold it unbroken.
fn unbroken(text: &str, run: &str) -> usize {
    let at = text
        .find(run)
        .unwrap_or_else(|| panic!("{run:?} is broken in {text:?}"));
    text[..at].chars().count()
}

const DIGITS: &str = "0123456789";
const FORTY: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMN";
const FIFTY: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWX";

#[test]
fn a1_two_runs_typed_forward_at_one_spot_stay_unbroken() {
    let docx = document(&[DIGITS], None);
    concurrent(
        &docx,
        |a| type_each(a, 0, 3, "AAAAAAAA", false),
        |b| type_each(b, 0, 3, "BBBBBBBB", false),
        |room, a_lower| {
            // Loro puts the run of the lower actor first.
            let runs = if a_lower {
                "AAAAAAAABBBBBBBB"
            } else {
                "BBBBBBBBAAAAAAAA"
            };
            assert_eq!(first_text(room), format!("012{runs}3456789"));
        },
    );
}

#[test]
fn a2_a_run_typed_forward_and_one_typed_backward_stay_unbroken() {
    let docx = document(&[DIGITS], None);
    concurrent(
        &docx,
        |a| type_each(a, 0, 3, "ABCDEFGH", false),
        |b| type_each(b, 0, 3, "hgfedcba", true),
        |room, _| {
            let text = first_text(room);
            unbroken(&text, "ABCDEFGH");
            unbroken(&text, "abcdefgh");
            assert_eq!(text.chars().count(), 26);
        },
    );
}

#[test]
fn a3_two_runs_typed_backward_at_one_spot_stay_unbroken() {
    let docx = document(&[DIGITS], None);
    concurrent(
        &docx,
        |a| type_each(a, 0, 3, "HGFEDCBA", true),
        |b| type_each(b, 0, 3, "hgfedcba", true),
        |room, _| {
            let text = first_text(room);
            unbroken(&text, "ABCDEFGH");
            unbroken(&text, "abcdefgh");
        },
    );
}

#[test]
fn a4_three_runs_typed_at_one_spot_stay_unbroken() {
    let docx = document(&[DIGITS], None);
    let mut room = Room::new(&docx, &[3, 1, 2]);
    type_each(room.client(0), 0, 3, "ABCDEFGH", false);
    type_each(room.client(1), 0, 3, "hgfedcba", true);
    type_each(room.client(2), 0, 3, "stuvwxyz", false);
    room.sync();
    room.check();
    let text = first_text(&room);
    for run in ["ABCDEFGH", "abcdefgh", "stuvwxyz"] {
        unbroken(&text, run);
    }
}

#[test]
fn a5_the_caret_of_each_actor_stays_at_the_end_of_its_own_run() {
    let docx = document(&[DIGITS], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        let mut carets = Vec::new();
        for (index, run) in [(0, "AAAA"), (1, "BBBB")] {
            let client = room.client(index);
            type_each(client, 0, 3, run, false);
            let paragraph = body_paragraphs(client.source())[0];
            let caret = position_on(client.source(), paragraph, 7, Affinity::Before);
            carets.push((run, client.encode_position(caret).unwrap()));
        }
        room.sync();
        room.check();
        let text = first_text(&room);
        for client in &room.clients {
            for (run, caret) in &carets {
                let found = client.resolve_position(caret).unwrap().unwrap();
                let end = unbroken(&text, run) + run.len();
                assert_eq!(chars_before(client.source(), found), end, "{run} in {text}");
            }
        }
    }
}

#[test]
fn b1_text_typed_inside_a_deleted_range_stays() {
    let docx = document(&[FORTY], None);
    concurrent(
        &docx,
        |a| delete(a, (0, 5), (0, 25)),
        |b| type_at(b, 0, 15, "123"),
        |room, _| assert_eq!(first_text(room), "abcde123zABCDEFGHIJKLMN"),
    );
}

#[test]
fn b2_text_typed_before_a_deleted_paragraph_mark_joins_the_paragraph_after_it() {
    let docx = document(&["first para", "second para"], None);
    concurrent(
        &docx,
        |a| delete(a, (0, 6), (1, 3)),
        |b| type_at(b, 0, 10, "XY"),
        |room, _| assert_eq!(texts(room.clients[2].source()), ["first XYond para"]),
    );
}

#[test]
fn b3_text_that_two_actors_delete_goes_once() {
    let docx = document(&[DIGITS], None);
    concurrent(
        &docx,
        |a| delete(a, (0, 2), (0, 6)),
        |b| delete(b, (0, 2), (0, 6)),
        |room, _| assert_eq!(first_text(room), "016789"),
    );
}

#[test]
fn b4_a_caret_and_a_range_inside_deleted_text_find_a_place() {
    let docx = document(&["0123456789abcdefghij"], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        let client = room.client(1);
        let paragraph = body_paragraphs(client.source())[0];
        let caret = position_on(client.source(), paragraph, 8, Affinity::Before);
        let caret = client.encode_position(caret).unwrap();
        let start = position_on(client.source(), paragraph, 6, Affinity::After);
        let end = position_on(client.source(), paragraph, 12, Affinity::Before);
        let (start, end) = (
            client.encode_position(start).unwrap(),
            client.encode_position(end).unwrap(),
        );
        delete(room.client(0), (0, 5), (0, 15));
        room.sync();
        room.check();
        for client in &room.clients {
            for shared in [&caret, &start, &end] {
                let found = client.resolve_position(shared).unwrap().unwrap();
                assert_eq!(chars_before(client.source(), found), 5);
            }
        }
    }
}

#[test]
fn c1_two_formats_on_overlapping_ranges_both_apply() {
    let docx = document(&[FIFTY], None);
    concurrent(
        &docx,
        |a| format(a, 0, (10, 30), vec![RunProperty::Bold(Some(true))]),
        |b| format(b, 0, (20, 40), vec![RunProperty::Italic(Some(true))]),
        |room, _| {
            let client = &room.clients[2];
            assert_eq!(
                marked(&marks(client, 0, "w:b")),
                (10..30).collect::<Vec<_>>()
            );
            assert_eq!(
                marked(&marks(client, 0, "w:i")),
                (20..40).collect::<Vec<_>>()
            );
        },
    );
}

/// Colors characters `from` to `to` of the first paragraph of `client` with `color`.
fn color(client: &mut Client, (from, to): (usize, usize), color: &str) {
    format(
        client,
        0,
        (from, to),
        vec![RunProperty::Color(Some(color.to_owned()))],
    );
}

#[test]
fn c2_two_colors_of_one_range_give_one_color_on_every_copy() {
    let docx = document(&[FIFTY], None);
    concurrent(
        &docx,
        |a| color(a, (10, 30), "FF0000"),
        |b| color(b, (20, 40), "0000FF"),
        |room, a_lower| {
            let colors = marks(&room.clients[2], 0, "w:color");
            // Of two values set at the same Lamport clock, Loro keeps the higher actor's.
            let (red, blue) = if a_lower {
                (10..20, 20..40)
            } else {
                (10..30, 30..40)
            };
            assert_eq!(with_value(&colors, "FF0000"), red.collect::<Vec<_>>());
            assert_eq!(with_value(&colors, "0000FF"), blue.collect::<Vec<_>>());
        },
    );
}

#[test]
fn c3_a_color_set_after_another_wins() {
    let docx = document(&[FIFTY], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        color(room.client(0), (10, 30), "FF0000");
        room.sync();
        color(room.client(1), (20, 40), "0000FF");
        room.sync();
        room.check();
        let colors = marks(&room.clients[2], 0, "w:color");
        assert_eq!(with_value(&colors, "FF0000"), (10..20).collect::<Vec<_>>());
        assert_eq!(with_value(&colors, "0000FF"), (20..40).collect::<Vec<_>>());
    }
}

#[test]
fn c4_a_format_update_that_arrives_twice_or_late_gives_the_same_result() {
    let docx = document(&[FIFTY], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        format(
            room.client(0),
            0,
            (10, 20),
            vec![RunProperty::Bold(Some(true))],
        );
        let from_a = room.take(0);
        type_at(room.client(1), 0, 5, "x");
        let from_b = room.take(1);
        room.deliver(2, &from_b);
        room.deliver(2, &from_a);
        room.deliver(2, &from_a);
        room.deliver(1, &from_a);
        room.deliver(1, &from_a);
        room.deliver(0, &from_b);
        room.check();
        assert_eq!(
            marked(&marks(&room.clients[2], 0, "w:b")),
            (11..21).collect::<Vec<_>>()
        );
    }
}

/// Makes characters `from` to `to` of the first paragraph of `client` a link.
fn link(client: &mut Client, (from, to): (usize, usize)) {
    let range = range(client, (0, from), (0, to));
    edit(
        client,
        Edit::SetHyperlink {
            range,
            target: LinkTarget::External("https://example.com/".to_owned()),
            style: None,
            tooltip: None,
        },
    );
}

#[test]
fn c5_text_typed_at_the_end_of_bold_text_a_link_and_a_range() {
    let docx = document(&["hello world and more"], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        format(
            room.client(0),
            0,
            (0, 5),
            vec![RunProperty::Bold(Some(true))],
        );
        link(room.client(0), (6, 11));
        let client = room.client(0);
        let paragraph = body_paragraphs(client.source())[0];
        let start = position_on(client.source(), paragraph, 12, Affinity::After);
        let end = position_on(client.source(), paragraph, 15, Affinity::Before);
        let shared = (
            client.encode_position(start).unwrap(),
            client.encode_position(end).unwrap(),
        );
        room.sync();
        type_at(room.client(1), 0, 15, "Z");
        // The link ends where the place after it starts, so the text goes after the link.
        let client = room.client(1);
        let paragraph = body_paragraphs(client.source())[0];
        let after_link = position_on(client.source(), paragraph, 11, Affinity::After);
        edit(
            client,
            Edit::ReplaceText {
                range: f_office::transaction::EditRange::caret(after_link),
                text: "Y".to_owned(),
            },
        );
        type_at(room.client(1), 0, 5, "X");
        room.sync();
        room.check();
        let client = &room.clients[0];
        assert_eq!(first_text(&room), "helloX worldY andZ more");
        assert_eq!(marked(&marks(client, 0, "w:b")), (0..6).collect::<Vec<_>>());
        assert_eq!(marked(&marks(client, 0, "k")), (7..12).collect::<Vec<_>>());
        let found: Vec<usize> = [&shared.0, &shared.1]
            .into_iter()
            .map(|place| {
                chars_before(
                    client.source(),
                    client.resolve_position(place).unwrap().unwrap(),
                )
            })
            .collect();
        assert_eq!(found, [14, 17]);
    }
}

#[test]
fn c6_text_typed_at_the_end_of_a_range_that_another_makes_bold_follows_the_actors_order() {
    let docx = document(&["hello world"], None);
    concurrent(
        &docx,
        |a| format(a, 0, (0, 5), vec![RunProperty::Bold(Some(true))]),
        |b| type_at(b, 0, 5, "X"),
        |room, a_lower| {
            // The typed character and the end of the bold range are at one spot, and Loro
            // orders them by actor: the character is bold when its actor is the lower.
            let bold = marked(&marks(&room.clients[2], 0, "w:b"));
            let expected = if a_lower { 0..5 } else { 0..6 };
            assert_eq!(bold, expected.collect::<Vec<_>>());
        },
    );
}

#[test]
fn d1_text_typed_around_a_split_stays_on_its_side() {
    let docx = document(&["0123456789abcdefghij"], None);
    concurrent(
        &docx,
        |a| enter(a, 0, 10),
        |b| {
            type_at(b, 0, 12, "R");
            type_at(b, 0, 8, "L");
        },
        |room, _| {
            assert_eq!(
                texts(room.clients[2].source()),
                ["01234567L89", "abRcdefghij"]
            );
        },
    );
}

#[test]
fn d2_two_splits_at_one_spot_leave_an_empty_paragraph() {
    let docx = document(&[DIGITS], None);
    concurrent(
        &docx,
        |a| enter(a, 0, 5),
        |b| enter(b, 0, 5),
        |room, _| assert_eq!(texts(room.clients[2].source()), ["01234", "", "56789"]),
    );
}

/// Sets `properties` on paragraph `paragraph` of the body of `client`.
fn set_paragraph(client: &mut Client, paragraph: usize, properties: Vec<ParagraphProperty>) {
    let range = range(client, (paragraph, 0), (paragraph, 0));
    edit(client, Edit::SetParagraphProperties { range, properties });
}

#[test]
fn d3_a_join_takes_the_second_marks_properties() {
    let docx = document(&["first", "second"], None);
    concurrent(
        &docx,
        |a| {
            let paragraphs = body_paragraphs(a.source());
            edit(
                a,
                Edit::MergeParagraphs {
                    first: paragraphs[0],
                    second: paragraphs[1],
                },
            );
        },
        |b| {
            set_paragraph(
                b,
                0,
                vec![ParagraphProperty::Alignment(Some(Alignment::Center))],
            );
        },
        |room, _| {
            assert_eq!(texts(room.clients[2].source()), ["firstsecond"]);
            assert_eq!(properties(&room.clients[2], 0), Vec::<String>::new());
        },
    );
}

#[test]
fn d4_two_paragraph_properties_combine_and_one_property_gets_one_value() {
    let docx = document(&[DIGITS], None);
    concurrent(
        &docx,
        |a| {
            set_paragraph(
                a,
                0,
                vec![ParagraphProperty::Alignment(Some(Alignment::Center))],
            );
        },
        |b| set_paragraph(b, 0, vec![ParagraphProperty::SpaceAfter(Some(200))]),
        |room, _| {
            let properties = properties(&room.clients[2], 0);
            assert!(
                properties
                    .iter()
                    .any(|property| property.starts_with("p:w:jc=")),
                "{properties:?}"
            );
            assert!(
                properties
                    .iter()
                    .any(|property| property.starts_with("p:w:spacing=")),
                "{properties:?}"
            );
        },
    );
    concurrent(
        &docx,
        |a| {
            set_paragraph(
                a,
                0,
                vec![ParagraphProperty::Alignment(Some(Alignment::Center))],
            );
        },
        |b| {
            set_paragraph(
                b,
                0,
                vec![ParagraphProperty::Alignment(Some(Alignment::End))],
            );
        },
        |room, a_lower| {
            let properties = properties(&room.clients[2], 0);
            let wanted = if a_lower { "right" } else { "center" };
            assert!(
                properties.iter().any(|property| property.contains(wanted)),
                "{properties:?}"
            );
        },
    );
}

/// The cell of row `row` and column `column` of the first table of `client`.
fn cell(client: &Client, row: usize, column: usize) -> NodeKey {
    let source = client.source();
    let table = tables(source)[0];
    source.table_elements(table).unwrap().rows[row].cells[column].cell
}

/// The texts of the cells of each row of the first table of `client`.
fn cell_texts(client: &Client) -> Vec<Vec<String>> {
    let source = client.source();
    let table = tables(source)[0];
    source
        .table_elements(table)
        .unwrap()
        .rows
        .iter()
        .map(|row| {
            row.cells
                .iter()
                .map(|cell| {
                    super::cell_paragraphs(source, cell.cell)
                        .into_iter()
                        .map(|paragraph| source.text(paragraph).unwrap().text().to_owned())
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .collect()
        })
        .collect()
}

/// Inserts a row below the first row of the first table of `client` and types `text` in its
/// first cell.
fn insert_row(client: &mut Client, text: &str) {
    let cell = cell(client, 0, 0);
    edit(
        client,
        Edit::InsertRows {
            cell,
            below: true,
            count: 1,
        },
    );
    type_in_cell(client, 1, 0, text);
}

/// Types `text` at the start of the cell of row `row` and column `column` of the first table
/// of `client`.
fn type_in_cell(client: &mut Client, row: usize, column: usize, text: &str) {
    let cell = cell(client, row, column);
    let paragraph = super::cell_paragraphs(client.source(), cell)[0];
    let at = super::typing(client.source(), paragraph, 0);
    edit(
        client,
        Edit::ReplaceText {
            range: f_office::transaction::EditRange::caret(at),
            text: text.to_owned(),
        },
    );
}

#[test]
fn e1_two_rows_inserted_at_one_place_both_stay() {
    let docx = document(&["before"], Some((2, 2)));
    concurrent(
        &docx,
        |a| insert_row(a, "A"),
        |b| insert_row(b, "B"),
        |room, a_lower| {
            let rows = cell_texts(&room.clients[2]);
            let firsts: Vec<&str> = rows.iter().map(|row| row[0].as_str()).collect();
            // Loro puts the row of the lower actor first.
            let middle = if a_lower { ["A", "B"] } else { ["B", "A"] };
            assert_eq!(firsts, ["r0c0", middle[0], middle[1], "r1c0"]);
        },
    );
}

#[test]
fn e2_a_row_inserted_while_a_column_is_inserted_has_a_cell_in_it() {
    let docx = document(&["before"], Some((2, 2)));
    concurrent(
        &docx,
        |a| {
            let cell = cell(a, 0, 0);
            edit(
                a,
                Edit::InsertColumns {
                    cell,
                    right: true,
                    count: 1,
                },
            );
        },
        |b| insert_row(b, "B"),
        |room, _| {
            let rows = cell_texts(&room.clients[2]);
            assert_eq!(rows.len(), 3);
            assert!(rows.iter().all(|row| row.len() == 3), "{rows:?}");
            assert_eq!(rows[1][0], "B");
        },
    );
}

/// Merges cells `first` and `first + 1` of the first row of the first table of `client`, of
/// three cells.
fn merge_pair(client: &mut Client, first: usize) {
    let source = client.source();
    let table = tables(source)[0];
    let row = &source.table_elements(table).unwrap().rows[0];
    let cells: Vec<NodeKey> = row.cells.iter().map(|cell| cell.cell).collect();
    let slots = if first == 0 {
        vec![
            GridSlot::new(Some(cells[0]), 2, VerticalMerge::None),
            GridSlot::new(Some(cells[2]), 1, VerticalMerge::None),
        ]
    } else {
        vec![
            GridSlot::new(Some(cells[0]), 1, VerticalMerge::None),
            GridSlot::new(Some(cells[1]), 2, VerticalMerge::None),
        ]
    };
    let row = row.row;
    edit(
        client,
        Edit::SetRowGrid {
            row,
            before: 0,
            cells: slots,
            after: 0,
        },
    );
}

/// The spans of the cells of the first row of the first table of `client`.
fn spans(client: &Client) -> Vec<usize> {
    let source = client.source();
    let table = tables(source)[0];
    source.table_elements(table).unwrap().rows[0]
        .cells
        .iter()
        .map(|cell| cell.span)
        .collect()
}

#[test]
fn e3_of_two_overlapping_merges_one_wins_and_the_other_stays_unmerged() {
    let docx = document(&["before"], Some((2, 3)));
    concurrent(
        &docx,
        |a| merge_pair(a, 0),
        |b| merge_pair(b, 1),
        |room, a_lower| {
            // Of two merges at the same Lamport clock, the higher actor's wins.
            let wanted = if a_lower { [1, 2] } else { [2, 1] };
            assert_eq!(spans(&room.clients[2]), wanted);
        },
    );
}

/// Sets the widths of the columns of the first table of `client` to `widths`.
fn widths(client: &mut Client, widths: Vec<u32>) {
    let table = tables(client.source())[0];
    edit(client, Edit::SetGridColumns { table, widths });
}

/// The widths of the columns of the first table of `client`.
fn columns(client: &Client) -> Vec<u32> {
    let source = client.source();
    source.table_elements(tables(source)[0]).unwrap().columns
}

#[test]
fn e4_two_widths_of_one_column_give_one_width() {
    let docx = document(&["before"], Some((2, 2)));
    concurrent(
        &docx,
        |a| widths(a, vec![3000, 4500]),
        |b| widths(b, vec![4000, 4500]),
        |room, a_lower| {
            let wanted = if a_lower { 4000 } else { 3000 };
            assert_eq!(columns(&room.clients[2]), [wanted, 4500]);
        },
    );
}

/// Undoes the last step of `client`.
fn undo(client: &mut Client) {
    SourceHost::undo(client).unwrap();
}

#[test]
fn f1_an_undo_takes_back_only_the_actors_own_text() {
    let docx = document(&[DIGITS], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        type_at(room.client(0), 0, 3, "aaa");
        room.sync();
        type_at(room.client(1), 0, 6, "bbb");
        room.sync();
        undo(room.client(0));
        room.sync();
        room.check();
        assert_eq!(first_text(&room), "012bbb3456789");
    }
}

#[test]
fn f2_an_undone_delete_brings_the_word_back_at_its_place() {
    let docx = document(&["one two three"], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        delete(room.client(0), (0, 4), (0, 8));
        room.sync();
        type_at(room.client(1), 0, 3, "X");
        room.sync();
        undo(room.client(0));
        room.sync();
        room.check();
        assert_eq!(first_text(&room), "oneX two three");
    }
}

#[test]
fn f3_an_undone_color_leaves_the_color_set_after_it() {
    let docx = document(&["abcdefghijklmnopqrstuvwxyz0123"], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        color(room.client(0), (10, 20), "FF0000");
        room.sync();
        color(room.client(1), (15, 18), "0000FF");
        room.sync();
        undo(room.client(0));
        room.sync();
        room.check();
        let colors = marks(&room.clients[2], 0, "w:color");
        assert_eq!(with_value(&colors, "FF0000"), Vec::<usize>::new());
        assert_eq!(with_value(&colors, "0000FF"), (15..18).collect::<Vec<_>>());
    }
}

/// The file of `client`'s current version with `count` words typed by an agent, one at the
/// start of each paragraph in turn.
fn agent_file(client: &Client, count: usize) -> Vec<u8> {
    let file = client.doc().export_docx().unwrap();
    let mut source = open_source(&file).unwrap();
    for index in 0..count {
        let paragraphs = body_paragraphs(&source);
        let paragraph = paragraphs[index % paragraphs.len()];
        let at = super::typing(&source, paragraph, 0);
        let edit = Edit::ReplaceText {
            range: f_office::transaction::EditRange::caret(at),
            text: format!("w{index} "),
        };
        source
            .apply(&[edit], None, f_office::transaction::HistoryMode::New)
            .unwrap();
    }
    source.write_package(&file, &Limits::default()).unwrap()
}

#[test]
fn f4_an_agents_batch_goes_in_one_step_that_the_actor_can_undo() {
    let paragraphs: Vec<String> = (0..10).map(|index| format!("paragraph {index}")).collect();
    let paragraphs: Vec<&str> = paragraphs.iter().map(String::as_str).collect();
    let docx = document(&paragraphs, None);
    let mut room = Room::new(&docx, &[1, 2]);
    let before = texts(room.clients[0].source());
    let version = room.clients[1].doc().export_version();
    let file = agent_file(&room.clients[1], 50);
    type_at(room.client(0), 0, 9, " human");
    let (batch, _) = room.client(1).merge_agent_docx(&version, &file).unwrap();
    room.sync();
    room.check();
    let with_agent = texts(room.clients[0].source());
    assert!(
        with_agent[0].starts_with("w40 w30 w20 w10 w0 paragraph human 0"),
        "{with_agent:?}"
    );
    room.client(0).undo_agent_batch(&batch.id).unwrap();
    room.sync();
    room.check();
    let mut wanted = before;
    wanted[0] = "paragraph human 0".to_owned();
    assert_eq!(texts(room.clients[1].source()), wanted);
    undo(room.client(0));
    room.sync();
    room.check();
    assert_eq!(texts(room.clients[1].source()), with_agent);
}

#[test]
fn f5_undoing_every_step_of_one_actor_keeps_every_edit_of_the_other() {
    let docx = document(&[DIGITS, "second"], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        type_at(room.client(0), 0, 2, "a1");
        type_at(room.client(1), 1, 3, "b1");
        room.sync();
        format(
            room.client(1),
            0,
            (0, 4),
            vec![RunProperty::Bold(Some(true))],
        );
        enter(room.client(0), 1, 2);
        room.sync();
        type_at(room.client(0), 0, 0, "a2");
        delete(room.client(1), (0, 8), (0, 10));
        room.sync();
        while room.clients[0].can_undo() {
            undo(room.client(0));
        }
        room.sync();
        room.check();
        assert_eq!(texts(room.clients[2].source()), ["01234589", "secb1ond"]);
        assert_eq!(
            marked(&marks(&room.clients[2], 0, "w:b")),
            (0..2).collect::<Vec<_>>()
        );
    }
}

#[test]
fn an_agents_rewrite_of_a_paragraph_keeps_what_a_person_typed_in_it() {
    let docx = document(&["The quick brown fox"], None);
    for actors in ACTORS {
        let mut room = Room::new(&docx, &actors);
        let version = room.clients[1].doc().export_version();
        let file = room.clients[1].doc().export_docx().unwrap();
        let mut source = open_source(&file).unwrap();
        let paragraph = body_paragraphs(&source)[0];
        let start = super::typing(&source, paragraph, 10);
        let end = super::typing(&source, paragraph, 15);
        let edit = Edit::ReplaceText {
            range: f_office::transaction::EditRange::new(start, end),
            text: "red".to_owned(),
        };
        source
            .apply(&[edit], None, f_office::transaction::HistoryMode::New)
            .unwrap();
        let file = source.write_package(&file, &Limits::default()).unwrap();
        type_at(room.client(0), 0, 4, "very ");
        room.client(1).merge_agent_docx(&version, &file).unwrap();
        room.sync();
        room.check();
        assert_eq!(first_text(&room), "The very quick red fox");
    }
}
