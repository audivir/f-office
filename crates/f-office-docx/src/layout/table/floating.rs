//! Floating tables, which lie at their own place while the text flows around them.

use f_office_units::{Edges, Length};

use super::{FirstPart, FlowPart, Paging, Shape, StartPart, TableGrid};
use crate::floating::WrapSides;
use crate::layout::floating::{BodyTable, Square, SquareKind, StartPastWrap, keep_wrap};
use crate::layout::{Column, Layout, decisions};
use crate::params::NARROWEST_WRAP;
use crate::props::{Align, Anchor};
use crate::styles::TableStyle;
use crate::table::{Table, TableOverlap, TablePlacement};

/// Where a floating table of the body starts.
enum Start {
    /// On the current page at this top, with how far the end of the room of its first part lies
    /// below the body's end, where its first part holds the rows of its part in the flow.
    Here(Length, Option<StartPart>),
    /// On the next page (`next_column = false`) or in the next column (`next_column = true`).
    Move { next_column: bool },
}

/// The style of the paragraph before a floating table, which the table took with that
/// paragraph's space after before it moved to a new page.
struct TakenPrevStyle(Option<String>);

impl Layout<'_> {
    /// Lays out a floating table at its place without moving the text, and keeps the text
    /// away from the table's box and the distances around it.
    pub(super) fn floating_table(
        &mut self,
        table: &Table,
        style: TableStyle,
        place: TablePlacement,
    ) {
        self.floating_table_from(table, style, place, None);
    }

    /// Lays out a floating table as [`Self::floating_table`] does. `moved` holds the style of
    /// the paragraph before the table where the table moved to a new page after it took that
    /// paragraph's space after.
    fn floating_table_from(
        &mut self,
        table: &Table,
        style: TableStyle,
        place: TablePlacement,
        moved: Option<TakenPrevStyle>,
    ) {
        let early = self.takes_early_wrap(place);
        self.advance_held_table(early);
        let rules = self.settings.mode_rules;
        let outer = self.column.clone();
        let (place, cell_origin) = self.cell_text_place(place);
        let least = self.least_widths_for(table, &style);
        let probe = TableGrid::new(table, style.clone(), &outer, self.shape_context(), &least);
        // The grid of a right-to-left table runs the other way, so its edges are the smallest
        // and the largest grid line.
        let (outer_left, outer_width) = (outer.left, outer.width);
        let start = probe.lines.iter().copied().min().unwrap_or(outer_left);
        let total = probe.lines.iter().copied().max().unwrap_or(start) - start;
        let (left, width) = self.floating_table_frame(place.horizontal, &outer);
        // A nested table takes the edge rule of mode 15 in every mode, also when it floats.
        let edge_rules = rules.for_table(outer.cell.is_some());
        let x = self.floating_table_x(&probe, place, (left, width, total), edge_rules);
        let column = Column {
            left: outer_left + x - start,
            ..outer.clone()
        };
        let mut shape = Shape::new(table, style, &column, &self.shape_context(), &least);
        let Edges {
            left: before,
            top: above,
            right: after,
            bottom: below,
        } = place.distance;
        // The text beside the table keeps away from it by its distances, from its grid lines or
        // from the outer edges of its lines as the target says.
        let at_start = matches!(self.align_across(place), Some(Align::Start));
        let (reach_left, reach_right) = shape.grid.floating_line_reach(edge_rules, at_start);
        let quirks = self.context.quirks;
        let before = decisions::floating_wrap_room(&quirks, reach_left, before);
        let after = decisions::floating_wrap_room(&quirks, reach_right, after);
        let room = (x - before - outer_left).max(outer_left + outer_width - x - total - after);
        let fills = room < NARROWEST_WRAP;
        let no_side_room = place.vertical == Anchor::Text && fills;
        // On targets whose floating tables break across pages, a full-width body/cell table
        // hanging on the text with vertical room above it (`tblpY > topFromText`) still floats so
        // following paragraphs can fit into that room above the table, also in a cell of a row
        // that splits. A cell's table placed down from the page or the margin, whose offset
        // counts from the top of the cell's text, stays in the flow in a row that splits.
        let floats_above = place.y > above
            && self.story.is_none()
            && (cell_origin.is_none() || self.fragment.is_none())
            && decisions::floating_breaks(&self.context.quirks, || ()).is_some();
        let in_body = outer.cell.is_none() && self.story.is_none() && self.page.is_none();
        let body = in_body.then(|| self.body_table(&shape));
        // A table that hangs on the text wraps the lines before it where its top distance or
        // its offset reaches above its place: in a cell where its offset lies above it or counts
        // from the top of the cell's text, in the body as the target says.
        let reaches_up = if in_body {
            decisions::wraps_upward(&quirks, place.y, above, edge_rules.aligns_table_edge())
        } else {
            outer.cell.is_some() && (place.y < Length::ZERO || cell_origin.is_some())
        };
        let upward_table = reaches_up && place.vertical == Anchor::Text && self.fragment.is_none();
        if no_side_room && !floats_above && !upward_table {
            self.flow_floating_table(table, &mut shape, (column, outer), (place, below), moved);
            return;
        }
        let (upward_slot, pinned) = self.table_upward_slot(upward_table, outer.cell.is_some());
        // A floating table in a cell of a row that splits stays in one part of the row: its
        // cells start side by side, so their lines do not tell where a page is full. One that
        // leaves no room beside it breaks between the parts, as it breaks between pages.
        let held = (!no_side_room).then(|| self.hold_parts()).flatten();
        // Any floating table consumes the space after the paragraph before it into the flow
        // (unless contextual spacing removes it before the first cell paragraph) so the following
        // paragraph keeps its own space before and does not collapse spacing across the table.
        let table_prev = match moved {
            Some(TakenPrevStyle(table_prev)) => table_prev,
            None => self.advance_before_table(table),
        };
        if no_side_room {
            self.after_break = false;
            self.place_column_top();
        }
        let flow = self.y;
        self.column = column;
        let (x, top) = self.resolve_floating_table_top(
            &mut shape,
            place,
            (cell_origin.unwrap_or(flow), outer.cell.is_some()),
            (outer_left, x, start, total),
            (x - before, x + total + after),
            (no_side_room, pinned.as_ref().map(|u| u.y), body),
        );
        let within = (outer.cell.is_some(), fills);
        let (top, start_part) = match self.kept_on_page(&mut shape, (top, flow), place, within) {
            Start::Here(top, start_part) => (top, start_part),
            Start::Move { next_column } => {
                let next = (shape.grid.style.clone(), place);
                return self.floating_table_on_next_page(
                    table,
                    next,
                    outer,
                    (held, table_prev),
                    next_column,
                );
            }
        };
        let outer_table_prev = std::mem::replace(&mut self.table_prev_style, table_prev);
        let (start_page, end_top, bottom, broke, start_part_bottom) =
            self.placed_rows(&mut shape, (top, flow, start_part), outer, place);
        let start_bottom = start_part_bottom.unwrap_or_else(|| self.body_bottom_of(start_page));
        self.table_prev_style = outer_table_prev;
        self.previous = None;
        self.cell_start = crate::layout::CellStart::after_table(self.column.cell.is_some());
        // In a table cell, the cell's content reaches down to the table's bottom.
        self.cell_floor = self.cell_floor.map(|floor| floor.lowered(bottom, true));
        self.finish_floating_table_wrap(
            (start_page, early, broke, no_side_room, body),
            (flow, top, bottom),
            (x - before, x + total + after),
            (above, below, start_bottom, end_top),
            (upward_slot, pinned),
        );
        self.release_parts(held);
    }

    /// Whether a floating table placed by `place` is one of the body placed from the page or the
    /// margin, which takes the early wrap of a later pass.
    fn takes_early_wrap(&self, place: TablePlacement) -> bool {
        place.vertical != Anchor::Text
            && self.column.cell.is_none()
            && self.story.is_none()
            && self.page.is_none()
    }

    /// The place of a floating table placed by `place`, with the place that its offset down
    /// counts from where that is the top of the cell's text: a table of a cell placed down from
    /// the page or the margin floats as one that hangs on the text, from that top, where the
    /// target says so ([`decisions::cell_table_from_top`]).
    fn cell_text_place(&self, place: TablePlacement) -> (TablePlacement, Option<Length>) {
        let from_cell_top = self.column.cell.is_some()
            && place.vertical != Anchor::Text
            && decisions::cell_table_from_top(&self.context.quirks);
        if !from_cell_top {
            return (place, None);
        }
        let vertical = Anchor::Text;
        let origin = self.cell_top.unwrap_or(self.y);
        (TablePlacement { vertical, ..place }, Some(origin))
    }

    /// Lays out a floating table of the body on the next page (or next column when
    /// `next_column` is set): `outer` is the column that the table started from, `held` the parts
    /// that it held and `taken` the style of the paragraph before it, whose space after the table
    /// took.
    fn floating_table_on_next_page(
        &mut self,
        table: &Table,
        (style, place): (TableStyle, TablePlacement),
        outer: Column,
        (held, taken): (Option<Length>, Option<String>),
        next_column: bool,
    ) {
        self.column = outer;
        self.release_parts(held);
        if next_column {
            self.next_column();
        } else {
            self.new_page();
        }
        self.previous = None;
        self.floating_table_from(table, style, place, Some(TakenPrevStyle(taken)));
    }

    /// Whether contextual spacing drops `previous`'s space after before `table`'s first cell
    /// paragraph.
    pub(in crate::layout) fn table_drops_after(
        &self,
        previous: &crate::layout::Previous,
        table: &Table,
    ) -> bool {
        let first = table
            .rows
            .first()
            .and_then(|r| r.cells.first())
            .and_then(|c| c.blocks.first());
        match first {
            Some(crate::body::Block::Paragraph(p)) => {
                let props = self
                    .styles
                    .paragraph_properties_without_list_level(&p.props, self.column.cell.as_deref());
                previous.drops_after_before(props.style.as_deref())
            }
            _ => false,
        }
    }

    /// Consumes the preceding paragraph's space-after before `table` (unless contextual spacing
    /// removes it against the first paragraph of the first cell) and returns the preceding style
    /// for `table_prev_style`.
    pub(super) fn advance_before_table(&mut self, table: &Table) -> Option<String> {
        let prev = self.previous.take();
        if let Some(previous) = &prev
            && !self.table_drops_after(previous, table)
        {
            self.advance_space(previous.after);
        }
        prev.map_or_else(|| self.cell_prev_style.clone(), |p| p.style)
    }

    /// Computes the top of a floating table, reusing `pinned_top` during pass 2 of a cell's
    /// upward-wrap layout and otherwise clamping cell text-anchored tables to `cell_top`, and
    /// where the target says so moves a table of the body, `body`, off the earlier floating
    /// tables of its page ([`Self::off_earlier_tables`]). A table that hangs on the text counts
    /// its offset down from `origin`. Returns the left grid line and the top.
    fn resolve_floating_table_top(
        &mut self,
        shape: &mut Shape,
        place: TablePlacement,
        (origin, in_cell): (Length, bool),
        (outer_left, x, start, total): (Length, Length, Length, Length),
        span: (Length, Length),
        (no_side_room, pinned_top, body): (bool, Option<Length>, Option<BodyTable>),
    ) -> (Length, Length) {
        let top = pinned_top.unwrap_or_else(|| {
            let raw = self.unpinned_top(shape, place, (origin, in_cell), (outer_left, x, start));
            self.clear_overlapping_table_wraps(raw, span, no_side_room)
        });
        match body.filter(|_| decisions::moves_overlapping_table(&self.context.quirks)) {
            Some(own) => self.off_earlier_tables(shape, (own, place), (x, top), (span, total)),
            None => (x, top),
        }
    }

    /// The top of a floating table from its anchor down, for a table that hangs on the text in
    /// a cell at least the top of the cell's text (`cell_top`), or of the cell's part that the
    /// layout fills on a later page of a row that splits. The text anchor is `origin`.
    fn unpinned_top(
        &mut self,
        shape: &mut Shape,
        place: TablePlacement,
        (origin, in_cell): (Length, bool),
        (outer_left, x, start): (Length, Length, Length),
    ) -> Length {
        let (page_h, margin_top, margin_bottom) = self.vertical_page_margins();
        let (anchor, room) = match place.vertical {
            Anchor::Page => (Length::ZERO, page_h),
            Anchor::Margin => (margin_top, page_h - margin_top - margin_bottom),
            // The text anchor lies below the space after the paragraph before the table, which
            // has already been advanced into the flow, or at the top of the cell's text for a
            // cell's table that the target floats from there.
            Anchor::Text => (origin, Length::ZERO),
        };
        let mut raw = self.floating_table_top(shape, place, (anchor, room), (outer_left, x, start));
        if in_cell
            && place.vertical == Anchor::Text
            && let Some(ct) = self.part_top().or(self.cell_top)
        {
            raw = raw.max(ct);
        }
        raw
    }

    /// The floating table of the body with `shape`, which comes next among the tables of the
    /// body, for the wrap box that orders it among the floating tables of its page.
    fn body_table(&self, shape: &Shape) -> BodyTable {
        let table = shape.grid.table.props.overlap;
        let overlap = table.or(shape.grid.style.table.overlap);
        BodyTable {
            number: self.output.tables + 1,
            never: overlap == Some(TableOverlap::Never),
        }
    }

    /// The alignment across of a floating table placed by `place` on the current page, with
    /// inside and outside as the start or the end of the page.
    pub(super) fn align_across(&self, place: TablePlacement) -> Option<Align> {
        decisions::TableRules::of(&self.context.quirks)
            .across_align(place.x_align, place.x)
            .map(|align| align.on_page(self.current_page_is_even()))
    }

    /// The height of the rows of `shape` laid out whole from the top of the column, which the
    /// layout then takes back.
    pub(super) fn whole_height(&mut self, shape: &mut Shape) -> Length {
        let mark = self.mark();
        self.move_to(Length::ZERO);
        self.rows(shape, (Paging::Whole, None));
        let height = self.y;
        self.rewind(&mark);
        height
    }

    /// Where a floating table of the body placed from the page or the margin, which puts it at
    /// `top`, starts where its rows break across pages, on a target whose first part of such a
    /// table holds the rows of its part in the flow, laid out from `flow`, its place in the flow
    /// and the current place, moved to the table's top. Other tables start at `top`. The table
    /// lies `in_cell` or not, and leaves text room beside it or `fills` its column.
    fn kept_on_page(
        &mut self,
        shape: &mut Shape,
        (top, flow): (Length, Length),
        place: TablePlacement,
        (in_cell, fills): (bool, bool),
    ) -> Start {
        let in_body =
            !in_cell && self.story.is_none() && self.fragment.is_none() && self.page.is_none();
        let quirks = self.context.quirks;
        if !in_body || decisions::floating_breaks(&quirks, || ()).is_none() {
            return Start::Here(top, None);
        }
        if self.columns.len() > 1 {
            return self.multi_column_start(shape, top, place);
        }
        if !matches!(place.vertical, Anchor::Page | Anchor::Margin) {
            return Start::Here(top, None);
        }
        decisions::floating_flow_part(&quirks, || {
            self.flow_part_start(shape, (top, flow), (place.y_align, fills))
        })
        .unwrap_or(Start::Here(top, None))
    }

    /// Where a floating table of a multi-column body section starts. In multi-column sections,
    /// Word keeps floating tables whole rather than splitting them across columns or pages:
    /// page/margin-anchored tables placed by offset pull up so they end at or above the page's
    /// bottom edge (clamped at 0), and text-anchored tables move whole to the next column or page
    /// when they do not fit below their anchor.
    fn multi_column_start(
        &mut self,
        shape: &mut Shape,
        top: Length,
        place: TablePlacement,
    ) -> Start {
        match place.vertical {
            Anchor::Page | Anchor::Margin => {
                if place.y_align.is_some() {
                    return Start::Here(top, None);
                }
                let height = self.whole_height(shape);
                let (page_height, _, _) = self.vertical_page_margins();
                Start::Here(top.min(page_height - height).max(Length::ZERO), None)
            }
            Anchor::Text => {
                let height = self.whole_height(shape);
                if let Some(start) = self.tall_table_start(top, height) {
                    return start;
                }
                let limit = self.page_bottom() - self.notes_height();
                if top + height > limit && self.can_advance_multi_column_table() {
                    Start::Move { next_column: true }
                } else {
                    Start::Here(top, None)
                }
            }
        }
    }

    /// Where a floating table of `height` that hangs on the text at `top` in a section of several
    /// columns starts when it is taller than a column: on the next page, unless it is the first
    /// thing on its page, and there no lower than where it ends at the page's bottom edge, at
    /// the page's top edge at the highest. `None` for a table that a column holds.
    fn tall_table_start(&self, top: Length, height: Length) -> Option<Start> {
        if height <= self.page_bottom() - self.column_top || self.balance.is_some() {
            return None;
        }
        if !self.page_has_no_line() {
            return Some(Start::Move { next_column: false });
        }
        let (page_height, _, _) = self.vertical_page_margins();
        let top = top.min(page_height - height).max(Length::ZERO);
        Some(Start::Here(top, None))
    }

    /// Whether a multi-column text-anchored floating table that overflows its column can advance
    /// to a fresh column or page. In the last column of a balanced-column trial, marks the trial
    /// overflowed and stays put so the trial unwinds without recursing in place.
    fn can_advance_multi_column_table(&mut self) -> bool {
        if self.y <= self.column_top && self.column_index == 0 {
            return false;
        }
        if let Some(balance) = self.balance.as_mut()
            && self.column_index + 1 >= self.columns.len()
        {
            balance.overflowed = true;
            return false;
        }
        true
    }

    /// Where a floating table placed from the page or the margin at `top`, or aligned down to
    /// `align`, starts, where its first part holds the rows of its part in the flow from
    /// `flow`, moved to its top. A table placed at an offset starts no lower than where that
    /// part ends at the page's bottom edge, and one aligned down aligns that part. From the mode
    /// of [`crate::mode::ModeRules::keeps_floating_parts_in_body`] the table goes to the next
    /// page below a line of its page where no row has room below its top, and where
    /// its rows break in the flow and its top does not lie below `flow`, unless the pass before
    /// placed it on this page, before its own wrap moved the lines above it.
    fn flow_part_start(
        &mut self,
        shape: &mut Shape,
        (top, flow): (Length, Length),
        (align, fills): (Option<Align>, bool),
    ) -> Start {
        let in_body = self.settings.mode_rules.keeps_floating_parts_in_body();
        let mut part = self.flow_part(shape, flow, FirstPart::Measured);
        let keeps_first = !in_body && part.empty;
        if keeps_first {
            part = self.flow_part(shape, flow, FirstPart::MeasuredKeepingFirst);
        }
        let top = self.first_part_top(shape, top, &part, align);
        let no_room = in_body && self.flow_part(shape, top, FirstPart::Measured).empty;
        if in_body
            && !self.page_has_no_line()
            && (no_room || (part.breaks && top <= flow && !self.placed_here_before(fills)))
        {
            return Start::Move { next_column: false };
        }
        let first_part = if keeps_first || no_room {
            FirstPart::GoesOnKeepingFirst
        } else {
            FirstPart::GoesOn
        };
        let shift = self.start_shift(top, flow, in_body);
        Start::Here(top, Some(StartPart { shift, first_part }))
    }

    /// The top of a floating table whose page holds `part` of it, from `top`, the top of the
    /// whole table at its offset or aligned down to `align`: no lower than where the part ends
    /// at the page's bottom edge at an offset, and where the part is aligned in place of the
    /// table.
    fn first_part_top(
        &mut self,
        shape: &mut Shape,
        top: Length,
        part: &FlowPart,
        align: Option<Align>,
    ) -> Length {
        match align {
            None => {
                let (page_height, _, _) = self.vertical_page_margins();
                top.min(page_height - part.height)
            }
            Some(Align::Start | Align::Inside) => top,
            Some(_) if !part.breaks => top,
            Some(Align::Center) => {
                top + (self.whole_height(shape) - part.height).div_toward_zero(2)
            }
            Some(_) => top + self.whole_height(shape) - part.height,
        }
    }

    /// How far the end of the room of the first part of a floating table at `top` lies below
    /// the body's end, where that part holds the rows of its part in the flow from `flow`: the
    /// distance from `flow` down to `top`. Where the part stays `in_body`, from the mode of
    /// [`crate::mode::ModeRules::keeps_floating_parts_in_body`], it ends above the body's end
    /// and holds no more than the rows of the flow from the column's top: the distance from the
    /// column's top up to `top`, or none.
    fn start_shift(&self, top: Length, flow: Length, in_body: bool) -> Length {
        if in_body {
            (top - self.column_top).min(Length::ZERO)
        } else {
            top - flow
        }
    }

    /// Whether the pass before placed the box of the floating table being laid out, which comes
    /// next among the boxes that the pass finds, on the current page, before the table's own wrap
    /// moved the lines above it. Where the wrap of an earlier drawing moves those lines too, only
    /// a table that `fills` its column can have moved them further.
    fn placed_here_before(&self, fills: bool) -> bool {
        let page = self.output.pages.len();
        let own = self.output.found.squares.len();
        let squares = &self.context.earlier.wraps.squares;
        let on_page = |&(on, _): &(usize, _)| on == page;
        squares.get(own).is_some_and(on_page) && (fills || !squares.iter().take(own).any(on_page))
    }

    /// Records the wrap box of a floating table (or advances below a broken full-width table),
    /// and queues an upward-wrap pass when a negative-`tblpY` text-anchored floating table in the
    /// body or a table cell rises above `flow`.
    fn finish_floating_table_wrap(
        &mut self,
        (start_page, early, broke, no_side_room, body): (
            usize,
            bool,
            bool,
            bool,
            Option<BodyTable>,
        ),
        (flow, top, bottom): (Length, Length, Length),
        span: (Length, Length),
        (above, below, start_bottom, end_top): (Length, Length, Length, Length),
        (upward_slot, pinned): (Option<(bool, usize)>, Option<crate::layout::UpwardWrap>),
    ) {
        if no_side_room && broke {
            // A broken full-width table starts at the top of its final column/page, leaving no
            // room above or beside it; continue directly below its bottom distance.
            self.move_to(bottom + below);
            return;
        }
        if let Some(pinned) = pinned {
            if matches!(upward_slot, Some((false, _))) {
                self.output.found.upward.push(pinned);
            }
            return;
        }
        // The text flows on both sides of a floating table where there is room, and above it
        // where vertical room precedes `top - above`.
        let end_square = self.record_floating_table_wrap(
            (start_page, early, broke, body),
            span,
            (top - above, start_bottom + below),
            (end_top - above, bottom + below),
        );
        if let Some((in_cell, ordinal)) = upward_slot
            && end_square.top < flow
        {
            let entry = crate::layout::UpwardWrap {
                page: start_page,
                ordinal,
                anchor: None,
                page_start: None,
                x: span.0,
                y: top,
                reaches_above: true,
                wrap: crate::layout::UpwardShape::Square(end_square),
            };
            if in_cell {
                self.cell_upward_found.push(entry);
            } else if !broke && flow > self.column_top {
                self.output.found.upward.push(entry);
            }
        }
    }

    /// Returns the horizontal anchor frame `(left, width)` for a floating table.
    ///
    /// Inside an upright table cell, `horzAnchor="page"` anchors to the cell's inner box inside
    /// its borders (ignoring side cell margins), while `margin` and `text` anchor to the cell's
    /// text area.
    pub(super) fn floating_table_frame(
        &self,
        horizontal: Anchor,
        outer: &Column,
    ) -> (Length, Length) {
        if let Some(cell_box) = outer.cell_box {
            return match horizontal {
                Anchor::Page => cell_box,
                Anchor::Margin | Anchor::Text => (outer.left, outer.width),
            };
        }
        if outer.cell.is_some() {
            return (outer.left, outer.width);
        }
        let section = self.section;
        match horizontal {
            Anchor::Page => (Length::ZERO, section.width),
            Anchor::Margin => (section.left, section.width - section.left - section.right),
            Anchor::Text => (outer.left, outer.width),
        }
    }

    /// Allocates an upward-wrap slot for a negative-`tblpY` text-anchored floating table in the
    /// body or inside a cell and returns its pinned pass-1 placement when replaying pass 2.
    fn table_upward_slot(
        &mut self,
        active: bool,
        in_cell: bool,
    ) -> (Option<(bool, usize)>, Option<crate::layout::UpwardWrap>) {
        if !active {
            return (None, None);
        }
        if in_cell {
            let ordinal = self.cell_floatings;
            self.cell_floatings += 1;
            let pinned = self
                .cell_upward_earlier
                .iter()
                .find(|u| u.ordinal == ordinal)
                .cloned();
            return (Some((true, ordinal)), pinned);
        }
        let ordinal = self.body_floatings;
        self.body_floatings += 1;
        let page = self.output.pages.len();
        let pinned = self
            .context
            .earlier
            .wraps
            .upward
            .iter()
            .find(|u| u.ordinal == ordinal && u.page == page)
            .cloned();
        (Some((false, ordinal)), pinned)
    }

    /// Advances to a new page when an earlier pass found that a page- or margin-anchored floating
    /// table's wrap pushed preceding text onto a later page so the table itself starts there.
    fn advance_held_table(&mut self, early: bool) {
        let held = early
            && self
                .context
                .earlier
                .wraps
                .held
                .squares
                .get(self.output.found.squares.len())
                .is_some_and(|&page| page > self.output.pages.len())
            && !self.page_has_no_line();
        if held {
            self.new_page();
            self.previous = None;
        }
    }

    /// Records the wrap box of a floating table, participating in early-pass page wraps when
    /// `early` is set (page- or margin-anchored body table) so preceding text on the page wraps
    /// around it and moves the table to the next page when its wrap overflows the page.
    fn record_floating_table_wrap(
        &mut self,
        (start_page, early, broke, body): (usize, bool, bool, Option<BodyTable>),
        (left, right): (Length, Length),
        (start_top, start_bottom): (Length, Length),
        (end_top, end_bottom): (Length, Length),
    ) -> Square {
        let start_past = if self.uses_modern_floating_layout() {
            StartPastWrap::FirstLineIndent
        } else {
            StartPastWrap::Whole
        };
        let make_square = |top: Length, bottom: Length| Square {
            top,
            bottom,
            left,
            right,
            below: bottom,
            sides: Some(WrapSides::Both),
            line_steps: false,
            band_only: false,
            outline: None,
            narrowest: NARROWEST_WRAP,
            start_past,
            kind: SquareKind::Table(body),
            anchor_order: None,
        };
        let end_square = make_square(end_top, end_bottom);
        if broke {
            self.squares.push(end_square.clone());
            if early {
                self.output
                    .found
                    .squares
                    .push((start_page, make_square(start_top, start_bottom)));
            }
        } else {
            keep_wrap(
                (start_page, early),
                end_square.clone(),
                &mut self.squares,
                &mut self.output.found.squares,
                &self.context.earlier.wraps.squares,
            );
        }
        end_square
    }

    /// Pushes `top` below any earlier floating-table wrap on the page that overlaps `top` across
    /// `[left, right]` when `no_side_room` is set, so back-to-back full-width floating tables
    /// stack instead of overlapping.
    fn clear_overlapping_table_wraps(
        &self,
        mut top: Length,
        (left, right): (Length, Length),
        no_side_room: bool,
    ) -> Length {
        if !no_side_room {
            return top;
        }
        while let Some(next) = self
            .squares
            .iter()
            .filter(|sq| matches!(sq.kind, SquareKind::Table(_)))
            .filter(|sq| sq.right > left && sq.left < right)
            .filter(|sq| sq.top <= top && top < sq.bottom)
            .map(|sq| sq.below)
            .max()
        {
            top = next;
        }
        top
    }

    /// Vertical top of a floating table from its anchor, offset, and alignment. An alignment
    /// down has nothing to align in when the table hangs on the text: the table stands at its
    /// anchor. An alignment wins over the offset down.
    fn floating_table_top(
        &mut self,
        shape: &mut Shape,
        place: TablePlacement,
        (anchor, room): (Length, Length),
        (outer_left, x, start): (Length, Length, Length),
    ) -> Length {
        let offset = place.y_align.map_or(place.y, |_| Length::ZERO);
        let aligned = place.y_align.filter(|_| place.vertical != Anchor::Text);
        match aligned {
            None => {
                anchor + offset
                    - decisions::floating_table_rise(&self.context.quirks, place.vertical)
            }
            Some(Align::Start | Align::Inside) => anchor + offset,
            Some(align) => {
                let height = self.whole_height(shape);
                self.column = Column {
                    left: outer_left + x - start,
                    ..self.column.clone()
                };
                if align == Align::Center {
                    anchor + (room - height).div_toward_zero(2)
                } else {
                    anchor + room - height
                }
            }
        }
    }

    /// Lays out a text-anchored floating table with no side room in the flow. In a multi-column
    /// body section where floating tables do not break across columns or pages, advances to the
    /// next column or page if the whole table does not fit below its flow position.
    fn flow_floating_table(
        &mut self,
        table: &Table,
        shape: &mut Shape,
        (column, outer): (Column, Column),
        (place, below): (TablePlacement, Length),
        moved: Option<TakenPrevStyle>,
    ) {
        let multi_col = outer.cell.is_none()
            && self.story.is_none()
            && self.fragment.is_none()
            && self.page.is_none()
            && self.columns.len() > 1
            && decisions::floating_breaks(&self.context.quirks, || ()).is_some();
        if !multi_col {
            let paging = if outer.cell.is_none() {
                Paging::ByBottom
            } else {
                Paging::Whole
            };
            self.table_in_flow(shape, (column, outer), (place.y, below), moved, paging);
            return;
        }
        let table_prev = match moved {
            Some(TakenPrevStyle(p)) => p,
            None => self.advance_before_table(table),
        };
        self.after_break = false;
        self.place_column_top();
        self.column = column.clone();
        let height = self.whole_height(shape);
        self.column = outer.clone();
        let top = self.y + place.y;
        let start = self.tall_table_start(top, height).unwrap_or_else(|| {
            let overruns = top + height > self.page_bottom() - self.notes_height();
            if overruns && self.can_advance_multi_column_table() {
                Start::Move { next_column: true }
            } else {
                Start::Here(top, None)
            }
        });
        let top = match start {
            Start::Here(top, _) => top,
            Start::Move { next_column } => {
                let next = (shape.grid.style.clone(), place);
                let taken = (None, table_prev);
                self.floating_table_on_next_page(table, next, outer, taken, next_column);
                return;
            }
        };
        self.table_in_flow(
            shape,
            (column, outer),
            (top - self.y, below),
            Some(TakenPrevStyle(table_prev)),
            Paging::Whole,
        );
    }

    /// Lays out a table that hangs on the text and leaves no room beside it in the flow, `y`
    /// below the space after the paragraph before it, in `column`, and goes back to `outer`
    /// `below` under the table's bottom. It breaks as a table in the flow does: across pages in
    /// the body, and between the parts of a row that splits in a cell.
    fn table_in_flow(
        &mut self,
        shape: &mut Shape,
        (column, outer): (Column, Column),
        (y, below): (Length, Length),
        moved: Option<TakenPrevStyle>,
        paging: Paging,
    ) {
        self.after_break = false;
        let table_prev = match moved {
            Some(TakenPrevStyle(p)) => p,
            None => self.advance_before_table(shape.grid.table),
        };
        self.place_column_top();
        let outer_table_prev = std::mem::replace(&mut self.table_prev_style, table_prev);
        self.y += y;
        self.column = column;
        self.rows(shape, (paging, None));
        self.table_prev_style = outer_table_prev;
        self.y += below;
        self.column = outer;
        self.previous = None;
        self.cell_start = crate::layout::CellStart::after_table(self.column.cell.is_some());
    }

    /// Lays out the rows of a floating table from `top` down, and goes back to `flow`, the
    /// place of the text, in the column `outer`. Returns the starting page, the top and bottom of
    /// the table's part in the column where it ends, and whether the table split across columns or
    /// pages, or across the parts of the cell of a row that splits. On a target where a floating
    /// table breaks across pages, one of the body breaks at the body's end, which `start` moves
    /// where the table starts, and its rest starts at the top of the next column or page; when
    /// row 0 of a text-anchored table with a positive `tblpY` moves whole onto the next column,
    /// page or part, it keeps that offset below the new top and following text resumes at that
    /// top so it can flow into the room above the table.
    fn placed_rows(
        &mut self,
        shape: &mut Shape,
        (top, flow, start): (Length, Length, Option<StartPart>),
        outer: Column,
        place: TablePlacement,
    ) -> (usize, Length, Length, bool, Option<Length>) {
        let breaks = decisions::floating_breaks(&self.context.quirks, || {
            self.story.is_none() && outer.cell.is_none() && self.columns.len() <= 1
        })
        .unwrap_or(false);
        let paging = if breaks {
            Paging::ByBottom
        } else {
            Paging::Whole
        };
        let overflow_offset = (place.vertical == Anchor::Text && place.y_align.is_none())
            .then_some(place.y)
            .filter(|&y| y > Length::ZERO)
            .unwrap_or(Length::ZERO);
        let area = self.filled_area();
        self.move_to(top);
        let outcome = self.rows_with_overflow_offset(shape, (paging, None), overflow_offset, start);
        let bottom = self.y;
        self.column = outer;
        let (start_area, start_top, start_flow) = match outcome.moved_whole {
            Some((new_area, new_top)) => (new_area, new_top, self.area_top()),
            None => (area, top, flow),
        };
        let current = self.filled_area();
        if current != area
            && self.fragment.is_none()
            && let Some(&(left, width)) = self.columns.get(self.column_index)
        {
            self.column.left = left;
            self.column.origin = left;
            self.column.width = width;
        }
        if current == start_area {
            self.move_to(start_flow);
            return (
                start_area.0,
                start_top,
                bottom,
                false,
                outcome.start_part_bottom,
            );
        }
        let area_top = self.area_top();
        self.move_to(area_top);
        (
            start_area.0,
            area_top,
            bottom,
            true,
            outcome.start_part_bottom,
        )
    }

    /// The top of the place that the layout fills: of the part for a later page of the cell of
    /// a row that splits, or of the column.
    fn area_top(&self) -> Length {
        self.part_top().unwrap_or(self.column_top)
    }

    /// Horizontal visual left grid edge of a floating table placed by `place` in `(left, width)`.
    pub(super) fn floating_table_x(
        &self,
        probe: &TableGrid,
        place: TablePlacement,
        (left, width, total): (Length, Length, Length),
        edge_rules: crate::mode::ModeRules,
    ) -> Length {
        if let Some(align) = self.align_across(place) {
            let base = match align {
                Align::Start | Align::Inside => left,
                Align::Center => left + (width - total).div_toward_zero(2),
                Align::End | Align::Outside => left + width - total,
            };
            base + probe.align_shift(align, true, edge_rules)
        } else {
            let offset = place.x.map_or(Length::ZERO, |x| {
                x - decisions::floating_table_shift_left(&self.context.quirks)
            });
            left + offset + probe.offset_shift(edge_rules)
        }
    }
}
