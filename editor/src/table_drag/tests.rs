use f_office_docs::{StoryOffset, TableLineKind, TextPlace};
use f_office_docx::TextStory;
use gpui::CursorStyle;

use super::{TableDrag, guide_range, resize_shape};
use crate::contract::{EditPosition, EditorCommand, EditorSession};

/// The page of the tests: US Letter, in points.
const PAGE: (f64, f64) = (612.0, 792.0);

/// The place at the start of the body.
fn start() -> TextPlace {
    TextPlace {
        story: TextStory::Body,
        at: StoryOffset::default(),
        line_end: false,
    }
}

/// A position of a session, which the commands name a cell by.
fn cell() -> EditPosition {
    EditorSession::blank()
        .expect("a blank document")
        .selection()
        .focus
}

/// The drag of a line of `kind` at `line`, after `before` and before `after`, on [`PAGE`].
fn drag(kind: TableLineKind, (before, line, after): (f64, f64, Option<f64>)) -> TableDrag {
    TableDrag {
        kind,
        page: 0,
        cell: start(),
        line: (line, before),
        range: guide_range(kind, (before, after), PAGE),
        at: line,
    }
}

#[test]
fn a_column_line_between_two_cells_follows_the_pointer_s_x_a_least_size_inside_them() {
    let mut column = drag(TableLineKind::Column, (72.0, 172.0, Some(300.0)));
    column.follow((200.0, 999.0));
    assert!((column.at() - 200.0).abs() < 1e-9, "{column:?}");
    column.follow((400.0, 0.0));
    assert!((column.at() - 292.8).abs() < 1e-9, "{column:?}");
    column.follow((10.0, 0.0));
    assert!((column.at() - 79.2).abs() < 1e-9, "{column:?}");
}

#[test]
fn the_table_s_right_edge_and_a_row_s_line_stop_at_the_page_s_edge() {
    let mut edge = drag(TableLineKind::Column, (72.0, 300.0, None));
    edge.follow((700.0, 0.0));
    assert!((edge.at() - PAGE.0).abs() < 1e-9, "{edge:?}");
    let mut row = drag(TableLineKind::Row, (100.0, 130.0, None));
    row.follow((0.0, 150.0));
    assert!((row.at() - 150.0).abs() < 1e-9, "{row:?}");
    row.follow((0.0, 900.0));
    assert!((row.at() - PAGE.1).abs() < 1e-9, "{row:?}");
    row.follow((0.0, 90.0));
    assert!((row.at() - 107.2).abs() < 1e-9, "{row:?}");
}

#[test]
fn a_line_between_lines_closer_than_twice_the_least_size_stays_where_it_is() {
    let mut narrow = drag(TableLineKind::Column, (72.0, 78.0, Some(84.0)));
    narrow.follow((83.0, 0.0));
    assert!((narrow.at() - 78.0).abs() < 1e-9, "{narrow:?}");
    assert_eq!(narrow.command(cell()), None);
}

#[test]
fn the_release_moves_a_column_line_by_the_guide_s_move_and_sets_a_row_s_height() {
    let at = cell();
    let mut column = drag(TableLineKind::Column, (72.0, 172.0, Some(300.0)));
    assert_eq!(
        column.command(at),
        None,
        "the guide on the line moves nothing"
    );
    column.follow((182.0, 0.0));
    assert_eq!(
        column.command(at),
        Some(EditorCommand::ResizeTableColumn {
            at,
            change_twips: 200
        })
    );
    column.follow((161.98, 0.0));
    assert_eq!(
        column.command(at),
        Some(EditorCommand::ResizeTableColumn {
            at,
            change_twips: -200
        }),
        "the move rounds to whole twips"
    );
    let mut row = drag(TableLineKind::Row, (100.0, 130.0, None));
    row.follow((0.0, 150.0));
    assert_eq!(
        row.command(at),
        Some(EditorCommand::ResizeTableRow {
            at,
            height_twips: 1000
        }),
        "the row's height runs from its top to the guide"
    );
}

#[test]
fn a_column_line_shows_the_column_resize_shape_and_a_row_line_the_row_resize_shape() {
    assert_eq!(
        resize_shape(TableLineKind::Column),
        CursorStyle::ResizeColumn
    );
    assert_eq!(resize_shape(TableLineKind::Row), CursorStyle::ResizeRow);
}
