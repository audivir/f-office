//! The drag of a table line with the pointer (**Table line drag**), as in Word: over a line of a
//! table's grid the pointer shows the column or the row resize shape, a press on the line takes
//! it, and while the press lasts a dotted guide across the viewport (**Table guide**) follows the
//! pointer. The release moves the line to the guide in one undo step, with the session's
//! [`EditorCommand::ResizeTableColumn`] for the line on a cell's right side, or
//! [`EditorCommand::ResizeTableRow`] for the line below a row. Escape, and the window's loss of
//! its activation, end the drag and leave the line where it was.
//!
//! The guide stays a least size away from the lines that the drag must not pass: the cell's left
//! side or its row's top, and the right side of the cell on the line's right. At the table's
//! right edge and below a row, the page's edge bounds it.

use f_office_docs::{Rect, TableLine, TableLineKind, TextPlace};
use gpui::{Context, CursorStyle, Pixels, Point, Window};

use crate::chrome::CellSize;
use crate::contract::{EditPosition, EditorCommand};
use crate::view::EditorView;
use crate::viewport::paint::viewport_point;

/// How near the pointer must come to a table line to take it, in CSS pixels.
pub(crate) const TABLE_LINE_REACH: f64 = 3.0;

/// The least width of a column and the least height of a row that a drag leaves, in points: a
/// tenth of an inch, the least width of a column that the session's edit takes.
const LEAST_SIZE: f64 = 7.2;

/// Twips in a point.
const TWIPS_PER_POINT: f64 = 20.0;

/// The width of the table guide, in CSS pixels.
pub(crate) const GUIDE_WIDTH: f64 = 1.0;

/// A table line that the pointer drags, and where its guide lies now, in points of the line's
/// page: x for a column line, y for a row line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TableDrag {
    /// Which way the line runs.
    kind: TableLineKind,
    /// The index of the line's page, from 0.
    page: usize,
    /// A place in the cell on the line's left or above it.
    cell: TextPlace,
    /// Where the line lies, and the place before it that the line moves from: the cell's left
    /// side or its row's top.
    line: (f64, f64),
    /// The least and the most place of the guide; the least is more than the most between two
    /// lines closer than twice the least size.
    range: (f64, f64),
    /// Where the guide lies now.
    at: f64,
}

impl TableDrag {
    /// The drag of `line` on a page `size` points wide and high, with its guide on the line.
    pub(crate) fn new(line: TableLine, size: (f64, f64)) -> Self {
        Self {
            kind: line.kind,
            page: line.page,
            cell: line.cell,
            line: (line.at, line.before),
            range: guide_range(line.kind, (line.before, line.after), size),
            at: line.at,
        }
    }

    /// The index of the line's page, from 0.
    pub(crate) const fn page(&self) -> usize {
        self.page
    }

    /// A place in the cell on the line's left or above it.
    pub(crate) const fn cell(&self) -> TextPlace {
        self.cell
    }

    /// Which way the line runs.
    pub(crate) const fn kind(&self) -> TableLineKind {
        self.kind
    }

    /// Where its guide lies now.
    pub(crate) const fn at(&self) -> f64 {
        self.at
    }

    /// Moves the guide to the pointer's `point`, in points of the line's page: the guide takes
    /// its x for a column line or its y for a row line, within its range. When the range is
    /// empty, the guide stays on the line.
    pub(crate) fn follow(&mut self, (x, y): (f64, f64)) {
        let wanted = if is_row(self.kind) { y } else { x };
        let (least, most) = self.range;
        self.at = if least <= most {
            wanted.clamp(least, most)
        } else {
            self.line.0
        };
    }

    /// The command that moves the line to the guide, for `cell`, the session's position of
    /// [`TableDrag::cell`]; none while the guide lies on the line.
    pub(crate) fn command(&self, cell: EditPosition) -> Option<EditorCommand> {
        let (line, before) = self.line;
        let change_twips = twips(self.at - line);
        if change_twips == 0 {
            return None;
        }
        if is_row(self.kind) {
            let height_twips = u32::try_from(twips(self.at - before)).ok()?;
            return Some(EditorCommand::ResizeTableRow {
                at: cell,
                height_twips,
            });
        }
        Some(EditorCommand::ResizeTableColumn {
            at: cell,
            change_twips,
        })
    }
}

/// The least and the most place of the guide of a line of `kind` between the places `before`
/// and `after` it, on a page `size` points wide and high: a least size after `before`, and a
/// least size before `after`, or at the page's right edge for a column line with nothing after
/// it and at its bottom edge for a row line.
fn guide_range(
    kind: TableLineKind,
    (before, after): (f64, Option<f64>),
    (width, height): (f64, f64),
) -> (f64, f64) {
    let edge = if is_row(kind) { height } else { width };
    (
        before + LEAST_SIZE,
        after.map_or(edge, |after| after - LEAST_SIZE),
    )
}

/// Whether a line of `kind` runs across the page, below a row.
fn is_row(kind: TableLineKind) -> bool {
    kind == TableLineKind::Row
}

/// The pointer's shape over a table line of `kind`, and over the whole window while the pointer
/// drags one: the column resize shape for a column line, the row resize shape for a row line.
pub(crate) fn resize_shape(kind: TableLineKind) -> CursorStyle {
    if is_row(kind) {
        CursorStyle::ResizeRow
    } else {
        CursorStyle::ResizeColumn
    }
}

/// `points` in whole twips, rounded, within the range of `i32`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is rounded and held to the range of i32 first"
)]
fn twips(points: f64) -> i32 {
    (points * TWIPS_PER_POINT)
        .round()
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

impl EditorView {
    /// The size of the table cell at the selection's focus, in whole twips, which the Table
    /// properties dialog starts from: the sizes that a drag of the cell's lines sets where they
    /// lie. None outside the body's tables, and before the cell's page is laid out.
    #[must_use]
    pub fn focus_cell_size(&self) -> Option<CellSize> {
        let doc = self.doc();
        let place = doc.text_place_of(doc.session().selection().focus)?;
        let (width, height) = self.viewport.cell_size(place)?;
        Some(CellSize {
            width_twips: twips(width),
            height_twips: height.map(twips),
        })
    }

    /// Takes the table line near the viewport point `at` for a drag, when one lies there; whether
    /// it took one.
    pub(crate) fn take_table_line(&mut self, at: (f64, f64), cx: &mut Context<Self>) -> bool {
        let Some(line) = self.viewport.table_line_at(at, TABLE_LINE_REACH) else {
            return false;
        };
        let Some(size) = self.viewport.page_size(line.page) else {
            return false;
        };
        self.table_drag = Some(TableDrag::new(line, size));
        cx.notify();
        true
    }

    /// Moves the guide of the table line drag to the pointer's `position` in the window.
    pub(crate) fn drag_table_line(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let at = viewport_point(self.canvas_bounds().origin, position);
        let Some(drag) = self.table_drag.as_mut() else {
            return;
        };
        if let Some(point) = self.viewport.point_on_page(drag.page(), at) {
            drag.follow(point);
            cx.notify();
        }
    }

    /// Ends the table line drag `drag` at the release of the pointer: the line moves to the
    /// guide in one undo step, unless the guide lies on the line.
    pub(crate) fn release_table_line(
        &mut self,
        drag: TableDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_input();
        let command = self
            .doc
            .edit_position_of(drag.cell())
            .and_then(|cell| drag.command(cell));
        if let Some(command) = command
            && self.run_command(command, cx).is_ok()
        {
            window.notify_text_input_changed(&self.focus_handle);
        }
        cx.notify();
    }

    /// Ends the table line drag without a move, as Escape and the window's loss of its
    /// activation do; whether a drag lasted.
    pub(crate) fn cancel_table_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let lasted = self.table_drag.take().is_some();
        if lasted {
            cx.notify();
        }
        lasted
    }

    /// The table guide while a table line drag lasts, in the viewport's CSS pixels: a line
    /// [`GUIDE_WIDTH`] wide across the whole viewport, down it at the guide's x for a column
    /// line, or across it at the guide's y for a row line.
    pub(crate) fn table_guide(&self) -> Option<Rect> {
        let drag = self.table_drag?;
        let row = is_row(drag.kind());
        let (x, y) = if row {
            (0.0, drag.at())
        } else {
            (drag.at(), 0.0)
        };
        let place = self.viewport.page_rect_in_viewport(
            drag.page(),
            Rect {
                left: x,
                top: y,
                width: 0.0,
                height: 0.0,
            },
        )?;
        let size = self.canvas_bounds().size;
        let (width, height) = (
            f64::from(f32::from(size.width)),
            f64::from(f32::from(size.height)),
        );
        Some(if row {
            Rect {
                left: 0.0,
                top: place.top,
                width,
                height: GUIDE_WIDTH,
            }
        } else {
            Rect {
                left: place.left,
                top: 0.0,
                width: GUIDE_WIDTH,
                height,
            }
        })
    }
}

#[cfg(test)]
mod tests;
