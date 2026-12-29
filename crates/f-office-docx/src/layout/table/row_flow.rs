//! The rows of an inline table of the body, which the wraps that they meet move one by one:
//! before compatibility mode 15, the wraps of the drawings that the cells anchor but lay out
//! outside them, on a target that lays such a drawing out in the flow that holds the table, and
//! the body's own square and top and bottom wraps that start inside the table's height, on a
//! target where those move the rows. From mode 15, on such a target, the rows of a table that
//! stays above the body's wraps because its first row does not fit below them end their room on
//! the page at the top of those wraps. It says where a drawing outside its cell counts its place
//! down from, how a wrap moves the rows that it meets, and how the wraps of the drawings outside
//! their cells keep the flow after the table out.

use f_office_units::Length;

use super::{Shape, TableWrapQuery, resolve_table_wraps};
use crate::layout::decisions::WrapsInsideTable;
use crate::layout::floating::{Square, SquareKind};
use crate::layout::{Band, Layout, UpwardShape, decisions};

/// The rows of an inline table of the body while they are laid out, where the target moves them
/// one by one for the wraps that they meet.
#[derive(Clone, Debug, Default)]
pub(in crate::layout) struct RowFlow {
    /// Whether the rows keep the square and top and bottom wraps of the drawings that the
    /// cells anchor but lay out outside them, before compatibility mode 15.
    outside_cells: bool,
    /// Whether the body's own square and top and bottom wraps on the page, but those of
    /// floating tables, move the rows that they meet.
    body: bool,
    /// The page, and the top of the wraps there that the whole table stays above, where the
    /// rows' room on that page ends.
    end: Option<(usize, Length)>,
    /// The top where the row being laid out first lies on its page, before a wrap moves it,
    /// from which a drawing anchored in it outside its cell counts its place down.
    top: Option<Length>,
    /// The square and top and bottom wraps of the drawings outside their cells that the rows
    /// anchor, each with its page.
    wraps: Vec<(usize, UpwardShape)>,
    /// Where the table's own grid lies while a wrap keeps rows in a gap beside it: the page and
    /// the column index of the move, and the left edge and the width of the table's column.
    home: Option<(usize, usize, Length, Length)>,
    /// The page and the row whose part of the table above it a move closed, with the line below
    /// the row above.
    closed: Option<(usize, usize)>,
}

/// Where the wraps of the drawings outside their cells move a row: down to `y`, and across into
/// the column `gap`, `(left, width)`, beside them or back to the table's own column.
pub(super) struct RowMove {
    y: Length,
    gap: Option<(Length, Length)>,
}

impl RowFlow {
    /// Where the rows' room on `page` ends above the wraps that the whole table stays above.
    pub(in crate::layout) fn end_on(&self, page: usize) -> Option<Length> {
        self.end.filter(|&(on, _)| on == page).map(|(_, end)| end)
    }

    /// The number of wraps, for a mark of the layout.
    pub(in crate::layout) const fn wraps(&self) -> usize {
        self.wraps.len()
    }

    /// Takes back the wraps after the first `count`, to lay a row out again.
    pub(in crate::layout) fn back_to(&mut self, count: usize) {
        self.wraps.truncate(count);
    }

    /// The bands and the boxes of the wraps of the drawings outside their cells on `page`.
    fn on_page(&self, page: usize) -> (Vec<Band>, Vec<Square>) {
        let mut bands = Vec::new();
        let mut squares = Vec::new();
        for (on, wrap) in &self.wraps {
            match wrap {
                _ if *on != page => {}
                UpwardShape::Band(band) => bands.push(*band),
                UpwardShape::Square(square) => squares.push(square.clone()),
            }
        }
        (bands, squares)
    }
}

impl Layout<'_> {
    /// The row flow of `shape`'s table: of an inline table of the body before compatibility mode
    /// 15 where the target lays a drawing anchored in a cell but outside it out in the flow
    /// that holds the table, and of an inline table of the body where the body's wraps inside
    /// its height move it: before mode 15 its rows, and from mode 15 the rows of a table that a
    /// wrap starting below its top held, whose room on the table's first page ends at that
    /// wrap's top (`held`). `None` for any other table, whose drawings outside their cells stay
    /// in the cells' flow.
    pub(super) fn row_flow_of(&self, shape: &Shape, held: Option<Length>) -> Option<RowFlow> {
        let body = self.page.is_none() && self.story.is_none() && self.column.cell.is_none();
        let legacy = body && shape.follows_column() && !self.uses_modern_floating_layout();
        let wraps = self.wraps_inside(shape);
        let page = self.output.pages.len();
        let flow = RowFlow {
            outside_cells: legacy && decisions::row_wrap(&self.context.quirks, ()).is_some(),
            body: wraps == WrapsInsideTable::Rows,
            end: held
                .filter(|_| wraps == WrapsInsideTable::Table)
                .map(|end| (page, end)),
            ..RowFlow::default()
        };
        (flow.outside_cells || wraps != WrapsInsideTable::Nothing).then_some(flow)
    }

    /// Notes where the rows' room ends on the page where the table goes on, from compatibility
    /// mode 15, where the whole table moves for the wraps inside its height: at the top of a
    /// wrap that starts below the table's top and held it there (`held`).
    pub(super) fn hold_rows(&mut self, held: Option<Length>) {
        let page = self.output.pages.len();
        if let Some(flow) = self.row_flow.as_mut() {
            flow.end = held.map(|end| (page, end));
        }
    }

    /// Ends the rows' room on the current page no lower than `end`, when a wrap inside a
    /// page-starting row leaves no room below it on this page.
    pub(super) fn hold_row_end(&mut self, end: Length) {
        let page = self.output.pages.len();
        if let Some(flow) = self.row_flow.as_mut() {
            let tighter = match flow.end {
                Some((on, old)) if on == page => old.min(end),
                _ => end,
            };
            flow.end = Some((page, tighter));
        }
    }

    /// Ends the row flow of a table after its rows and puts `outer`, the row flow of the flow
    /// that holds the table, back. The wraps on the page where the table ends keep the lines
    /// after the table out, as the wraps of drawings of that flow do.
    pub(super) fn end_row_flow(&mut self, outer: Option<RowFlow>) {
        let Some(flow) = std::mem::replace(&mut self.row_flow, outer) else {
            return;
        };
        let (bands, squares) = flow.on_page(self.output.pages.len());
        self.bands.extend(bands);
        self.squares.extend(squares);
    }

    /// Notes that the row being laid out first lies at the current place, and gives the top of
    /// the row that held it back, for [`Self::end_row_top`].
    pub(super) fn start_row_top(&mut self) -> Option<Length> {
        let y = self.y;
        self.row_flow.as_mut().and_then(|flow| flow.top.replace(y))
    }

    /// Puts the top `outer` of the row that held the row just laid out back.
    pub(super) fn end_row_top(&mut self, outer: Option<Length>) {
        if let Some(flow) = &mut self.row_flow {
            flow.top = outer;
        }
    }

    /// The top that a drawing anchored in a cell but laid out outside it counts its place down
    /// from where it follows its paragraph: the top where its row first lies, as the target
    /// rounds it, in the row's part on its first page. `None` outside such a row.
    pub(in crate::layout) fn outside_cell_origin(&self) -> Option<Length> {
        let top = self
            .row_flow
            .as_ref()
            .filter(|flow| flow.outside_cells)?
            .top?;
        if self.filled_part().is_some_and(|part| part > 0) {
            return None;
        }
        decisions::outside_cell_origin(&self.context.quirks, top)
    }

    /// Keeps `wrap`, the square or top and bottom wrap of a drawing anchored in a cell but laid
    /// out outside it, for the rows of the table and the flow after it, where the table has a
    /// row flow. Gives it back where the cell keeps it.
    pub(in crate::layout) fn keep_row_wrap(&mut self, wrap: UpwardShape) -> Option<UpwardShape> {
        let page = self.output.pages.len();
        let Some(flow) = self.row_flow.as_mut().filter(|flow| flow.outside_cells) else {
            return Some(wrap);
        };
        let wrap = match wrap {
            UpwardShape::Square(square) => UpwardShape::Square(Square {
                anchor_order: None,
                ..square
            }),
            band @ UpwardShape::Band(_) => band,
        };
        flow.wraps.push((page, wrap));
        None
    }

    /// The table's own column, `(left, width)`, where a wrap keeps rows in a gap beside it on
    /// this page and in this column.
    fn row_home(&self) -> Option<(Length, Length)> {
        let (page, column, left, width) = self.row_flow.as_ref()?.home?;
        ((page, column) == (self.output.pages.len(), self.column_index)).then_some((left, width))
    }

    /// The bands and the boxes of the wraps on the page that move the rows: those of the
    /// drawings outside their cells, and where the flow says so the body's own square and top
    /// and bottom wraps but those of tight or through wraps and of floating tables, whose wraps
    /// move the whole table.
    fn row_wraps(&self, flow: &RowFlow) -> (Vec<Band>, Vec<Square>) {
        let (mut bands, mut squares) = flow.on_page(self.output.pages.len());
        if flow.body {
            bands.extend(self.bands.iter().copied());
            let moving = self
                .squares
                .iter()
                .filter(|sq| sq.kind == SquareKind::Square);
            squares.extend(moving.cloned());
        }
        (bands, squares)
    }

    /// Where the wraps on the page move row `index` of `shape`'s table that lies from `top`
    /// down by `height`, as far as the page's body reaches: where it meets them, across into
    /// the first gap beside them in the column that is as wide as the table, or else down below
    /// them; where it meets none and the row before lay in a gap, back to the table's own
    /// column. When `first` holds (the row starts its page with nothing placed above it), wraps
    /// that leave no room below them on the page hold the row where it lies and return the top
    /// of those wraps as the second element so the row's room on the page ends there.
    pub(super) fn row_move(
        &self,
        shape: &Shape,
        index: usize,
        (top, height): (Length, Length),
        first: bool,
    ) -> (Option<RowMove>, Option<Length>) {
        let Some(flow) = self.row_flow.as_ref() else {
            return (None, None);
        };
        let (bands, squares) = self.row_wraps(flow);
        let height = height.min((self.page_bottom() - top).max(Length::ZERO));
        let home = self
            .row_home()
            .filter(|&(left, _)| left != shape.column_left());
        let at_home = RowMove { y: top, gap: home };
        if bands.is_empty() && squares.is_empty() {
            return (home.map(|_| at_home), None);
        }
        let Some((&start, &end)) = shape.grid.lines.first().zip(shape.grid.lines.last()) else {
            return (None, None);
        };
        let (left, width) = self.page_column();
        let cleared = resolve_table_wraps(
            TableWrapQuery {
                start_y: top,
                body_end: first.then(|| self.body_end()),
                col: (left, left + width),
                table_span: (start.min(end), start.max(end)),
                table_height: height,
                allow_side_shift: true,
                whole_height: true,
                inside_limit: first.then(|| self.row_limit(shape, index)),
            },
            &bands,
            &squares,
        );
        let Some(gap) = cleared.narrowed else {
            let moved = (cleared.y != top || home.is_some()).then_some(RowMove {
                y: cleared.y,
                gap: home,
            });
            return (moved, cleared.held);
        };
        let gap = Some(gap).filter(|&(gap_left, _)| gap_left != shape.column_left());
        let moved = (cleared.y != top || gap.is_some()).then_some(RowMove { y: cleared.y, gap });
        (moved, cleared.held)
    }

    /// Moves row `index`, which lay at `top` below the row before it on this page where
    /// `below_row`, as `moved` says, for its layout again: its grid across into the gap or back
    /// to the table's own column, and its top down. The row before it ends its part of the
    /// table there with the line below it, as the last row of the table does. The drawings of
    /// the row keep the places that its first top gives them.
    pub(super) fn move_row(
        &mut self,
        shape: &mut Shape,
        (index, top, below_row): (usize, Length, bool),
        moved: &RowMove,
    ) {
        let page = self.output.pages.len();
        let above = index.saturating_sub(1);
        if below_row && shape.grid.row_spacing(above).is_none() {
            self.page_foot_line(shape, above, top);
            if let Some(flow) = &mut self.row_flow {
                flow.closed = Some((page, index));
            }
        }
        if let Some((left, width)) = moved.gap {
            let own = (
                page,
                self.column_index,
                shape.column_left(),
                shape.column_width(),
            );
            let home = self.row_home();
            if let Some(flow) = &mut self.row_flow {
                flow.home = match home {
                    Some((home_left, _)) if home_left == left => None,
                    Some(_) => flow.home,
                    None => Some(own),
                };
            }
            self.realign_table_to(shape, left, width, false);
        }
        if moved.y != self.y {
            self.move_to(moved.y);
        }
    }

    /// Whether a move of row `index` on this page closed the part of the table above it with
    /// the line below the row before it.
    pub(super) fn row_part_closed(&self, index: usize) -> bool {
        let page = self.output.pages.len();
        self.row_flow
            .as_ref()
            .is_some_and(|flow| flow.closed == Some((page, index)))
    }
}
