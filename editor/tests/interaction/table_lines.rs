//! The lines of a table's grid under the pointer, as in Word: the column and the row resize
//! shapes over them; a drag that moves a line in one undo step, with a dotted guide across the
//! view that follows the pointer; Escape, which ends a drag and leaves the line where it was;
//! the size of the caret's cell, which the Table properties dialog shows; and the file that the
//! editor writes, which opens again with the moved lines.

use f_office_docx::CellFrame;
use f_office_editor::contract::EditorCommand;
use f_office_editor::doc::{DocSession, load_native_system_fonts};
use f_office_editor::view::{EditorView, PointerShape};
use gpui::{
    CursorStyle, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px,
};

use crate::support::{dispatch, open, place_caret, plain, text};

/// How far a drag moves the pointer, in pixels of the window.
const DRAG: f32 = 30.0;

/// An editor of "Before", a table of two rows and two columns whose cells hold "A", "B", "C" and
/// "D", which the editor inserts, and "After".
fn table_view(cx: &mut TestAppContext) -> (Entity<EditorView>, &mut VisualTestContext) {
    let (view, cx) = open(cx, &plain(&["Before", "After"]));
    place_caret(&view, cx, "Before".len());
    dispatch(&view, cx, EditorCommand::InsertTable { rows: 2, cols: 2 });
    for (index, cell) in ["A", "B", "C", "D"].into_iter().enumerate() {
        if index > 0 {
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
        }
        cx.simulate_input(cell);
    }
    cx.run_until_parked();
    assert!(
        text(&view, cx).contains("A\nB\nC\nD\n"),
        "{:?}",
        text(&view, cx)
    );
    (view, cx)
}

/// The frames of the table cells of the first page of `doc`, one for each cell, in the order of
/// their lines.
fn cell_frames(doc: &DocSession) -> Vec<CellFrame> {
    let mut found: Vec<CellFrame> = Vec::new();
    for frame in doc
        .text_maps(&[0])
        .into_iter()
        .flatten()
        .filter_map(|line| line.cell_frame)
    {
        if !found.contains(&frame) {
            found.push(frame);
        }
    }
    found
}

/// The frames of the four cells of the view's table: the cells of "A", "B", "C" and "D".
fn frames(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> [CellFrame; 4] {
    let found = view.read_with(cx, |view, _| cell_frames(view.doc()));
    found.try_into().expect("four cells on the first page")
}

/// The window's pixels in a point of the first page.
fn scale(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f64 {
    view.read_with(cx, |view, _| {
        let page = view
            .page_window_bounds(0)
            .expect("the first page is placed");
        f64::from(f32::from(page.size.width)) / view.doc().page_sizes()[0].0
    })
}

/// The window point of `(x, y)`, in points from the first page's top left corner.
fn window_point(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    (x, y): (f64, f64),
) -> Point<Pixels> {
    let scale = scale(view, cx);
    let page = view.read_with(cx, |view, _| {
        view.page_window_bounds(0)
            .expect("the first page is placed")
    });
    point(
        page.origin.x + px((x * scale) as f32),
        page.origin.y + px((y * scale) as f32),
    )
}

/// The shape that the view's last frame set.
fn shape(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> PointerShape {
    view.read_with(cx, |view, _| view.pointer_shape())
}

/// Moves the pointer to `at` with no button held.
fn hover(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
}

/// Presses the main button at `from` and moves the pointer to `to` while it lasts.
fn press_and_move(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

/// Releases the main button at `at`.
fn release(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

/// Whether two places in points lie within a twentieth of a point, a twip, of each other.
fn near(found: f64, wanted: f64) -> bool {
    (found - wanted).abs() <= 0.05
}

/// The point on the line on the right side of the cell `a`, level with the cell's middle, in
/// points of the page.
fn column_line(a: CellFrame) -> (f64, f64) {
    (
        a.right.points_f64(),
        f64::midpoint(a.top.points_f64(), a.bottom.points_f64()),
    )
}

#[gpui::test]
fn the_pointer_shows_the_column_and_the_row_resize_shapes_over_a_table_s_lines(
    cx: &mut TestAppContext,
) {
    let (view, cx) = table_view(cx);
    let [a, b, _, _] = frames(&view, cx);
    let (a_left, a_right) = (a.left.points_f64(), a.right.points_f64());
    let row_middle = f64::midpoint(a.top.points_f64(), a.bottom.points_f64());
    let places = [
        (
            "between the columns",
            column_line(a),
            CursorStyle::ResizeColumn,
        ),
        (
            "at the table's right edge",
            (b.right.points_f64(), row_middle),
            CursorStyle::ResizeColumn,
        ),
        (
            "below the first row",
            (f64::midpoint(a_left, a_right), a.bottom.points_f64()),
            CursorStyle::ResizeRow,
        ),
    ];
    for (name, at, style) in places {
        let at = window_point(&view, cx, at);
        hover(cx, at);
        assert_eq!(
            shape(&view, cx),
            PointerShape {
                style,
                whole_window: false
            },
            "{name}"
        );
    }
    let inside = window_point(&view, cx, (a_right - 20.0, row_middle));
    hover(cx, inside);
    assert!(
        !matches!(
            shape(&view, cx).style,
            CursorStyle::ResizeColumn | CursorStyle::ResizeRow
        ),
        "inside a cell"
    );
}

#[gpui::test]
fn a_drag_moves_a_column_line_in_one_undo_step_with_a_guide_that_follows_the_pointer(
    cx: &mut TestAppContext,
) {
    let (view, cx) = table_view(cx);
    let before = frames(&view, cx);
    let [a, b, _, _] = before;
    let from = window_point(&view, cx, column_line(a));
    let to = point(from.x + px(DRAG), from.y);
    press_and_move(cx, from, to);
    let guide = view
        .read_with(cx, |view, _| view.table_guide_bounds())
        .expect("a guide while the drag lasts");
    let canvas = view.read_with(cx, |view, _| view.canvas_bounds());
    assert!(
        (f32::from(guide.origin.x - to.x)).abs() < 0.5,
        "the guide follows the pointer: {guide:?} at {to:?}"
    );
    assert_eq!(
        (guide.origin.y, guide.size.height),
        (canvas.origin.y, canvas.size.height),
        "the guide runs down the whole view"
    );
    assert_eq!(
        shape(&view, cx),
        PointerShape {
            style: CursorStyle::ResizeColumn,
            whole_window: true
        }
    );
    release(cx, to);
    assert_eq!(
        view.read_with(cx, |view, _| view.table_guide_bounds()),
        None
    );
    let moved = f64::from(DRAG) / scale(&view, cx);
    let after = frames(&view, cx);
    let [a_after, b_after, ..] = after;
    assert!(
        near(a_after.right.points_f64(), a.right.points_f64() + moved),
        "the line follows the guide: {a_after:?}"
    );
    assert_eq!(a_after.right, b_after.left, "the cells meet at the line");
    assert_eq!(b_after.right, b.right, "the column on the right shrinks");

    dispatch(&view, cx, EditorCommand::Undo);
    assert_eq!(frames(&view, cx), before, "one undo step");
    dispatch(&view, cx, EditorCommand::Redo);
    assert_eq!(frames(&view, cx), after);
}

#[gpui::test]
fn a_drag_of_the_line_below_a_row_sets_the_row_s_height(cx: &mut TestAppContext) {
    let (view, cx) = table_view(cx);
    let [a, _, c, _] = frames(&view, cx);
    let at = (
        f64::midpoint(a.left.points_f64(), a.right.points_f64()),
        a.bottom.points_f64(),
    );
    let from = window_point(&view, cx, at);
    let to = point(from.x, from.y + px(DRAG));
    press_and_move(cx, from, to);
    release(cx, to);
    let moved = f64::from(DRAG) / scale(&view, cx);
    let [a_after, _, c_after, _] = frames(&view, cx);
    assert!(
        near(a_after.bottom.points_f64(), a.bottom.points_f64() + moved),
        "the row ends at the guide: {a_after:?} from {a:?} by {moved}"
    );
    assert_eq!(c_after.top, a_after.bottom, "the next row starts there");
    assert!(
        near(
            (c_after.bottom - c_after.top).points_f64(),
            (c.bottom - c.top).points_f64()
        ),
        "the next row keeps its height"
    );
}

/// The size of the caret's cell, which the Table properties dialog starts from: the width
/// between the cell's grid lines and its row's height by the row's rule, as a drag of its lines
/// sets them, also after a cell size that changes both.
#[gpui::test]
fn the_caret_s_cell_size_is_its_frame_s_width_and_its_row_s_height_by_the_rule(
    cx: &mut TestAppContext,
) {
    let (view, cx) = table_view(cx);
    let size = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        let size = view.read_with(cx, |view, _| view.focus_cell_size());
        size.map(|size| {
            let points = |twips: i32| f64::from(twips) / 20.0;
            (points(size.width_twips), size.height_twips.map(points))
        })
    };
    let [_, _, _, d] = frames(&view, cx);
    let (width, height) = size(&view, cx).expect("the caret is in a laid-out cell");
    assert!(
        near(width, (d.right - d.left).points_f64()),
        "{width} for {d:?}"
    );
    let rule = (d.bottom - d.top - d.outside_rule).points_f64();
    assert!(
        height.is_some_and(|height| near(height, rule)),
        "{height:?} for {d:?}"
    );
    dispatch(
        &view,
        cx,
        EditorCommand::SetCellSize {
            height_twips: Some(720),
            width_twips: Some(2_160),
        },
    );
    assert_eq!(size(&view, cx), Some((108.0, Some(36.0))));
}

#[gpui::test]
fn escape_ends_a_drag_and_leaves_the_line_where_it_was(cx: &mut TestAppContext) {
    let (view, cx) = table_view(cx);
    let before = frames(&view, cx);
    let from = window_point(&view, cx, column_line(before[0]));
    let to = point(from.x + px(DRAG), from.y);
    press_and_move(cx, from, to);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |view, _| view.table_guide_bounds()),
        None
    );
    release(cx, to);
    assert_eq!(frames(&view, cx), before);
}

#[gpui::test]
fn the_file_that_the_editor_writes_opens_with_the_moved_lines(cx: &mut TestAppContext) {
    let (view, cx) = table_view(cx);
    let [a, ..] = frames(&view, cx);
    let from = window_point(&view, cx, column_line(a));
    let to = point(from.x - px(DRAG), from.y);
    press_and_move(cx, from, to);
    release(cx, to);
    let moved = frames(&view, cx);
    assert!(moved[0].right < a.right, "the line moved left: {moved:?}");

    let bytes = view
        .read_with(cx, |view, _| view.doc().build_docx_bytes())
        .expect("the editor writes the document");
    let (fonts, face_count) = load_native_system_fonts();
    let reopened =
        DocSession::open_docx_bytes(fonts, face_count, &bytes, None).expect("the file opens again");
    assert_eq!(cell_frames(&reopened), moved.to_vec());
}
