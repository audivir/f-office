//! Rows that split between two pages.
//!
//! While a row splits, each of its cells lays out its content into a `Fragment`. The lines
//! that stay on this page put their items among the layout's items, as everywhere. At the
//! first line that goes to the next page, the cell stops on this page: the page's items go
//! aside into the fragment, and the layout's items, empty again, fill the part of the cell for
//! the next page, and then each part for a page after it. When the cell ends, the page's items
//! come back, and the last part takes the layout's items. So a count of the layout's items
//! taken before the stop, such as `Stop::items`, counts the items of this page, and a line
//! placed after the stop gets the record `FirstItem::Carried`, never an index into the items
//! of a part. `Fragment::stop_here` sets the items aside, and `Layout::fragment_content` gives
//! them back.

use std::borrow::Cow;
use std::ops::Range;

use f_office_paint::Item;
use f_office_units::Length;

use super::borders::{OutlineEnd, OutlinePart, RowTop};
use super::merges::{Carried, Merges, Open, RegionCut};
use super::part_records::PartRecords;
use super::rows::{cell_fills, stays_here};
use super::shape::{Above, PageEdges};
use super::{CellFloor, Shape, Slot, align, move_items, move_items_by};
use crate::grid::Device;
use crate::layout::decisions::CantSplitPage;
use crate::layout::line::height::{LineBox, twips_rest};
use crate::layout::notes::PageNotes;
use crate::layout::page_items::{FillsEntry, PageItems};
use crate::layout::{CellRests, FirstItem, Layout, PlacedLine, RowRests, decisions};
use crate::lines::{Line, NoteNumber};

/// The limit of a part that has none, as on the pages after a row with merged cells splits.
pub(super) const NO_LIMIT: Length = Length::from_units(i64::MAX);

/// Where the parts of a cell of a row that splits end and start across pages.
#[derive(Clone, Debug)]
pub(super) struct PartLimits {
    /// The lowest bottom of a line that stays on this page (part 0).
    pub(super) limit: Length,
    /// Where the content of the cell goes on on the next column/page (part 1).
    pub(super) next_top: Length,
    /// The lowest bottom of a line on the next column/page (part 1), or [`NO_LIMIT`].
    pub(super) later_limit: Length,
    /// Constant offset added to each later page's top (`headers + top_border + cell_margin.top`),
    /// or `None` when `next_top` is fixed.
    pub(super) top_inset: Option<Length>,
    /// Constant deduction subtracted from each later page's bottom (`foot_room + cell_margin.bottom`).
    pub(super) bottom_inset: Length,
    /// Part step of the enclosing split row when this fragment starts (`0` for a top-level split).
    pub(super) base_step: usize,
    /// Wrap-cleared page tops per `PageKind` slot (`[First, Even, Default]`) when header/footer
    /// wraps push a split table's continuation below `page_top`.
    pub(super) wrap_tops: Option<[Length; 3]>,
    /// Footnote height already subtracted from `limit` before laying out part 0.
    pub(super) base_notes: Length,
    /// Whether part 0 of a mode-15+ whole row (`w:cantSplit` or kept row) forced to split at
    /// the top of a page ignores footnotes on part 0 and defers them onto part 1.
    pub(super) defer_first_notes: bool,
    /// Horizontal span `(left, right)` of the cell when outer header/footer wrap bands apply on
    /// continuation parts (`None` for floating tables, whose cells ignore outer bands).
    pub(super) band_span: Option<(Length, Length)>,
    /// Whether part 0 keeps its first line even if taller than `limit` (used when re-cutting a
    /// vertically merged region whose starting row stays on the page).
    pub(super) keep_first_line: bool,
    /// Per-step line-bottom caps imposed by legacy (`mode < 15`) footnote-overflow retries.
    pub(super) fn_caps: Vec<(usize, Length)>,
    /// The parts for steps 1 and on that are fixed already, each with its top and its lowest
    /// bottom of a line, as for a merged region laid out again whose parts on the pages
    /// before are placed; the parts after them follow `next_top` and the areas from the
    /// next column or page on. Empty for every other cell.
    pub(super) placed: Vec<PlacedPart>,
    /// The area, counted from the one where the row starts and from the second after it on,
    /// whose part starts lower than at the area's top by the given length: the last part of a
    /// row with `w:cantSplit`, below the header rows that repeat above it alone. A part on the
    /// next area starts lower with `next_top`.
    pub(super) headed_area: Option<(usize, Length)>,
}

/// A placed part: a part of a cell of a row that splits that is fixed already, with the top of
/// its content and the lowest bottom of a line in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PlacedPart {
    pub(super) top: Length,
    pub(super) limit: Length,
}

impl PartLimits {
    /// Creates fixed-bound limits (e.g. for a merged region or single-break probe).
    pub(super) fn fixed(
        limit: Length,
        next_top: Length,
        later_limit: Length,
        base_notes: Length,
    ) -> Self {
        Self {
            limit,
            next_top,
            later_limit,
            top_inset: None,
            bottom_inset: Length::ZERO,
            base_step: 0,
            wrap_tops: None,
            base_notes,
            defer_first_notes: false,
            band_span: None,
            keep_first_line: false,
            fn_caps: Vec::new(),
            placed: Vec::new(),
            headed_area: None,
        }
    }

    /// Lets the part `step` (`step >= 1`) of a row that splits start `by` lower, below the
    /// header rows that repeat above it.
    fn lower_part(&mut self, step: usize, by: Length) {
        if step == 1 {
            self.next_top += by;
        } else {
            self.headed_area = Some((self.base_step + step, by));
        }
    }

    /// How far below its area's top the part on area `area` starts, beyond the room above
    /// every later part.
    fn headed_drop(&self, area: usize) -> Length {
        (self.headed_area)
            .filter(|&(at, _)| at == area)
            .map_or(Length::ZERO, |(_, by)| by)
    }

    /// Returns any legacy footnote-overflow line-bottom cap for `step`.
    fn cap_for(&self, step: usize) -> Option<Length> {
        self.fn_caps
            .iter()
            .find_map(|&(s, cap)| (s == step).then_some(cap))
    }

    /// Sets or updates the legacy footnote-overflow line-bottom cap for `step`.
    fn set_cap(&mut self, step: usize, cap: Length) {
        if let Some((_, existing)) = self.fn_caps.iter_mut().find(|(s, _)| *s == step) {
            *existing = cap;
        } else {
            self.fn_caps.push((step, cap));
        }
    }

    /// Translates row-coordinate `fn_caps` into cell-content coordinates by deducting `margin`.
    fn cell_fn_caps(&self, margin: Length) -> Vec<(usize, Length)> {
        self.fn_caps
            .iter()
            .map(|&(s, cap)| (s, cap - margin))
            .collect()
    }
}

/// Where a cell of a row that splits stopped on this page, once a line went to the next page.
#[derive(Clone, Copy, Debug)]
struct Stop {
    /// The bottom of the cell's content on this page.
    y: Length,
    /// The cursor's rests there: its twips rest where it is known, and its height rest.
    rests: (Option<i64>, i64),
    /// The number of items on this page then.
    items: usize,
}

/// A cell of a row that splits, laid out over the pages that it needs: its part on this page
/// stays among the layout's items, and its parts for the pages after it are kept here, the
/// next page's first.
#[derive(Debug)]
pub(in crate::layout) struct Fragment {
    limits: PartLimits,
    /// Where the cell stopped on this page.
    ///
    /// `stop`, `drawn` and `kept` tell about the part on this page alone: where the cell
    /// ends there and whether it keeps a line there, which decides whether its row splits or
    /// moves whole. A part on a later page needs neither: it holds its first line, whatever
    /// its height.
    stop: Option<Stop>,
    /// The number of items of floating drawings on this page before the stop. A drawing
    /// alone does not keep a part of the cell on this page.
    drawn: usize,
    /// The number of lines that stay on this page, also lines that draw nothing.
    kept: usize,
    /// After the stop: the page items of this page, with their border lines and cell clips,
    /// which the layout holds again when the cell ends. Meanwhile the layout's page items
    /// fill the part being filled.
    page_items: PageItems,
    /// After the stop: the footnotes of this page, which the layout holds again when the cell
    /// ends. Meanwhile `layout.page_notes` holds the footnotes of the part being filled.
    page_notes: PageNotes,
    /// The parts that are full.
    parts: Vec<Part>,
    /// The number of line records when the part being filled started, or when the last row of
    /// a table in the cell that split over the cell's parts ended: the records from it on are
    /// those of the part being filled.
    part_start: usize,
    /// The records before `part_start` that rows of a table in the cell that split over the
    /// cell's parts gave the parts: the first for the part being filled, and one for each part
    /// after it in turn.
    given: Vec<PartRecords>,
    /// Whether a floating table in the cell holds the later parts back.
    held: bool,
    /// Whether a line in this cell split a footnote on the part currently being filled, so
    /// subsequent lines of this cell move to the next part.
    pub(super) note_split: bool,
    /// Earliest `(step, line_top)` where a line referencing a footnote overflowed with its
    /// footnote while fitting above the raw page bottom in legacy compatibility modes.
    fn_overflow: Option<(usize, Length)>,
    /// Earliest `(step, line_bottom)` where a line split or deferred a footnote on a part,
    /// used to cap taller sibling cells at that line's bottom.
    fn_split_bottom: Option<(usize, Length)>,
    /// Highest line bottom per part step among lines that committed a footnote on that part.
    fn_note_floors: Vec<(usize, Length)>,
}

impl Fragment {
    fn new(limits: PartLimits) -> Self {
        Self {
            limits,
            stop: None,
            drawn: 0,
            kept: 0,
            page_items: PageItems::new(),
            page_notes: PageNotes::default(),
            parts: Vec::new(),
            part_start: 0,
            given: Vec::new(),
            held: false,
            note_split: false,
            fn_overflow: None,
            fn_split_bottom: None,
            fn_note_floors: Vec::new(),
        }
    }

    /// Records the earliest `(step, top)` legacy footnote overflow for this cell.
    fn record_fn_overflow(&mut self, step: usize, top: Length) {
        let replace = match self.fn_overflow {
            None => true,
            Some((prev_step, prev_top)) => {
                step < prev_step || (step == prev_step && top < prev_top)
            }
        };
        if replace {
            self.fn_overflow = Some((step, top));
        }
    }

    /// Raises the committed-footnote floor on `step` to at least `bottom`.
    fn record_note_floor(&mut self, step: usize, bottom: Length) {
        if let Some((_, floor)) = self.fn_note_floors.iter_mut().find(|(s, _)| *s == step) {
            *floor = (*floor).max(bottom);
        } else {
            self.fn_note_floors.push((step, bottom));
        }
    }

    /// The part step currently being filled: `0` on the starting page, `1` on the next
    /// column/page, `2` on the one after, and so on.
    pub(super) const fn step(&self) -> usize {
        if self.stop.is_none() {
            0
        } else {
            self.parts.len() + 1
        }
    }

    /// The cell's parts for the pages after the one where it starts, the next page's first,
    /// once it stopped there; none where all of it stays there.
    pub(super) fn into_parts(self) -> Vec<Part> {
        if self.stop.is_some() {
            self.parts
        } else {
            Vec::new()
        }
    }

    /// Whether the cell has stopped on this page and moved on to a later part.
    pub(super) const fn moved_on(&self) -> bool {
        self.stop.is_some()
    }

    /// Counts a row of a table in this cell that stays on the page where the row splits.
    pub(super) const fn keep_inner_row(&mut self) {
        if self.stop.is_none() {
            self.kept += 1;
        }
    }

    /// Stops the cell on this page at `y`, where its content ends there with the cursor's
    /// `rests`: the page's items, which `items` hold with their border lines and cell clips,
    /// and its `notes` go aside, and `items`, empty again, fill the part for the next page,
    /// whose lines start at line record `records`. The records of the part on this page stay
    /// where they stand.
    fn stop_here(
        &mut self,
        (y, rests): (Length, (Option<i64>, i64)),
        items: &mut PageItems,
        notes: PageNotes,
        records: usize,
    ) {
        self.stop = Some(Stop {
            y,
            rests,
            items: items.count(),
        });
        std::mem::swap(items, &mut self.page_items);
        self.page_notes = notes;
        self.take_part_records(records);
        self.note_split = false;
    }

    /// Ends the part for a later page that `items` and `notes` hold, at its bottom `y` with the
    /// cursor's `rests` there and before line record `records`, and starts the next part
    /// there, with `items` afresh: the parts on later pages show uncut.
    fn end_later_part(
        &mut self,
        (y, (twips, height)): (Length, (Option<i64>, i64)),
        items: &mut PageItems,
        notes: PageNotes,
        records: usize,
    ) {
        let records = self.take_part_records(records);
        self.parts.push(Part {
            items: std::mem::take(items).into_items(),
            records,
            bottom: y,
            notes,
            rests: twips.map(|twips| RowRests {
                at: y,
                twips,
                height,
            }),
        });
        self.note_split = false;
    }

    /// The records of the part being filled, which ends before line record `records`: those
    /// that rows of a table in the cell gave it and those from `part_start` on. The part after
    /// it starts at `records`, with the records given to it.
    fn take_part_records(&mut self, records: usize) -> PartRecords {
        let mut taken = if self.given.is_empty() {
            PartRecords::from(self.part_start..self.part_start)
        } else {
            self.given.remove(0)
        };
        taken.add(self.part_start..records);
        self.part_start = records;
        taken
    }

    /// Gives the parts of the cell the records of a row of a table in the cell that split over
    /// them, from `from` to `to`, the end of the records: `parts`, the records of the part
    /// being filled first and then those of each part after it in turn. The records before
    /// `from` belong to the part being filled, and those from `to` on to the part being filled
    /// when they are placed.
    pub(super) fn give_row_records(&mut self, (from, to): (usize, usize), parts: Vec<PartRecords>) {
        let place = PartRecords::from(self.part_start..self.part_start);
        if self.given.is_empty() {
            self.given.push(place.clone());
        }
        if let Some(first) = self.given.first_mut() {
            first.add(self.part_start..from);
        }
        for (index, records) in parts.into_iter().enumerate() {
            if self.given.len() <= index {
                self.given.push(place.clone());
            }
            if let Some(given) = self.given.get_mut(index) {
                given.append(records);
            }
        }
        self.part_start = to;
    }
}

/// Where a part of a row that splits ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PartEnd {
    /// At the foot of its page, where the row goes on on the next page.
    PageFoot,
    /// With the row's last line, on the row's last page.
    RowEnd,
}

/// A part of a cell on a later page: its items, the records of its lines, its bottom, the
/// footnotes referenced in it, and the rests at its bottom where they are known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Part {
    pub(super) items: Vec<Item>,
    pub(super) records: PartRecords,
    pub(super) bottom: Length,
    pub(super) notes: PageNotes,
    pub(super) rests: Option<RowRests>,
}

/// One cell of a row that splits.
pub(super) struct SplitCell {
    /// The bottom of the cell's part on this page.
    pub(super) end: Length,
    /// The rests at `end`, where they are known.
    pub(super) rests: Option<RowRests>,
    /// The bottom of the cell's part on the next page.
    pub(super) next_end: Length,
    /// The rests at `next_end`, where they are known.
    pub(super) next_rests: Option<RowRests>,
    /// Whether the cell keeps a line on this page.
    pub(super) keeps: bool,
    /// Whether lines of the cell go on on the next page, also lines that draw nothing.
    pub(super) continues: bool,
    /// For a cell with content of its own: its item range and bottom on this page, used to
    /// apply vertical alignment (`w:vAlign`) within the row's part on this page.
    pub(super) page_part: Option<(Range<usize>, Length)>,
    /// Footnotes referenced by the cell's part on the next page.
    pub(super) next_notes: PageNotes,
    /// The parts of the cell for the pages after the next one, when the cell needs more than
    /// two pages, each with its own bottom.
    pub(super) later: Vec<Part>,
    /// For a cell that goes on: the line records of its part for the next page.
    pub(super) next_records: PartRecords,
    /// Earliest `(step, row_y)` legacy footnote overflow in row coordinates, if any.
    fn_overflow: Option<(usize, Length)>,
    /// Earliest `(step, row_bottom)` where a footnote split or deferred, in row coordinates.
    fn_split_bottom: Option<(usize, Length)>,
    /// Committed-footnote floors `(step, row_bottom)` in row coordinates.
    fn_note_floors: Vec<(usize, Length)>,
}

/// Output of [`Layout::split_cells`]: the part's fills entry before each cell's part on this
/// page, the cells, the range of each one's items in the items for the next page, and those items.
struct SplitParts {
    fills: Vec<Option<FillsEntry>>,
    cells: Vec<SplitCell>,
    ranges: Vec<Range<usize>>,
    carried: Vec<Item>,
}

/// A part of a row that splits on a page after the first: its top, its end, the fills entry
/// before each cell's part, and the rests at its end where they are known.
type RowPart = (Length, Length, Vec<Option<FillsEntry>>, Option<RowRests>);

/// What lies above the parts of a row that splits on the pages after its first one, counted
/// from the part on its first page: the header rows that repeat there, from a part on, and the
/// page's top above the parts before it.
#[derive(Clone, Copy)]
struct LaterEdges {
    /// What lies above a part below the header rows ([`Layout::later_above`]).
    headed: Option<Above>,
    /// The first part that the header rows repeat above.
    headed_from: usize,
}

impl LaterEdges {
    /// Edges of a row whose later parts each stand below the header rows, or at the page's
    /// top where the table has none.
    const fn below_headers(headed: Option<Above>) -> Self {
        Self {
            headed,
            headed_from: 1,
        }
    }

    /// Edges of a row whose later parts the header rows give way to, each at the page's top.
    const fn at_page_tops(headed: Option<Above>) -> Self {
        Self {
            headed,
            headed_from: usize::MAX,
        }
    }

    /// Whether the header rows give way to some of the later parts.
    const fn give_way(self) -> bool {
        self.headed_from > 1
    }

    /// Whether the header rows repeat above part `step`.
    const fn has_headers(self, step: usize) -> bool {
        step >= self.headed_from
    }

    /// What lies above part `step`.
    const fn above(self, step: usize) -> Option<Above> {
        if self.has_headers(step) {
            self.headed
        } else {
            Some(Above::Nothing)
        }
    }

    /// The part `step`'s own edge where the row's slots are drawn: the row's top border again
    /// where the target's row does not meet the header rows above it.
    fn part_above(self, step: usize) -> Above {
        self.above(step).unwrap_or(Above::Row)
    }
}

/// The parts that a row that splits has after the one on the page after its first, for its
/// cells `cells`.
fn later_part_count(cells: &[SplitCell]) -> usize {
    cells.iter().map(|c| c.later.len()).max().unwrap_or(0)
}

/// Output of a single `split_cells_with_fn_caps` pass before committing its trial.
struct SplitPass {
    trial: crate::layout::output::WarningsTrial,
    fills: Vec<Option<FillsEntry>>,
    cells: Vec<SplitCell>,
    ranges: Vec<Range<usize>>,
    carried: Vec<Item>,
}

/// Output of [`Layout::split_cells_clearing_floating`] when a row keeps at least one line on the
/// starting page.
struct SplitTrial {
    cells: Vec<SplitCell>,
    ranges: Vec<Range<usize>>,
    carried: Vec<Item>,
    fills: Vec<Option<FillsEntry>>,
    cont_height: Length,
}

impl Layout<'_> {
    /// Splits a row that does not fit between this page and the next. In each cell, the lines
    /// that fit with their full height, the cell's bottom margin and the border below the row
    /// stay on this page, and the rest go to the next page below the header rows. A row of
    /// which no line fits is not split. The part on this page draws its top line from the
    /// row's top `row_top` with its twips rest; the parts on later pages have none. On a target
    /// that fills the parts, each part fills its filled cells as a whole row does.
    pub(super) fn split_row(
        &mut self,
        shape: &mut Shape,
        index: usize,
        row_top: RowTop,
        merges: &mut Merges,
        defer_first_notes: bool,
    ) -> bool {
        let top = row_top.at;
        let start_left = shape.grid.left_edge();
        let mark = self.row_mark();
        let saved_y = (self.y, self.y_rest, self.twips_here());
        let next_start = self.split_continuation_start(shape);
        self.move_to(next_start.0);
        // The header rows are laid out here only to measure them, and again on the next page.
        let headers = self.headers(shape, index);
        self.back_to_row_mark(&mark);
        self.move_to(saved_y.0);
        self.y_rest = saved_y.1;
        self.set_twips(saved_y.2);
        let above = self.page_edges(index, merges).above;
        let Some((
            SplitTrial {
                mut cells,
                ranges,
                mut carried,
                fills,
                cont_height,
            },
            edges,
            row_limits,
        )) = self.split_row_parts(
            shape,
            (index, top, above),
            (&mark, merges),
            (next_start, headers, defer_first_notes),
        )
        else {
            return false;
        };
        let next = row_limits.next_top;
        let end = {
            let here = shape.part_slots(index, above);
            let slots = &*here;
            let min_end = (top + Self::minimum(shape, index)).min(row_limits.limit);
            let end = (cells.iter().map(|cell| cell.end).max())
                .unwrap_or(top)
                .max(min_end);
            self.align_first_part(slots, &cells, merges, end);
            // The line below the part rounds a half dot by the rests at its end, as below a
            // row. A row with cell spacing has none.
            let ends = cells.iter().map(|cell| (cell.end, cell.rests));
            self.table_twips.row_end =
                part_end_rests(ends, end).filter(|_| slots.iter().all(|s| s.gaps.is_none()));
            // The row above's vertical lines run on into the part on this page.
            let part = &shape.grid.table.part;
            let foot = (above, PartEnd::PageFoot);
            // quirk: SpacedOutlineOrder::RowTopFirst (src/quirks.rs)
            self.part_outline(shape, (index, slots), (top, end), foot, OutlinePart::Head);
            let foot_slots = shape.foot_part_slots(index, Above::Row, Cow::Borrowed(slots));
            self.part_borders(&foot_slots, ((row_top, end), true), &merges.lines, part);
            // The lines that go on lie on this page until their part is placed.
            self.fill_part(
                slots,
                (&fills, &merges.open),
                (top, end, false),
                (mark.lines, stays_here),
            );
            self.part_outline(shape, (index, slots), (top, end), foot, OutlinePart::Rest);
            end
        };
        let Some(dx) = self.split_part_to_next_column(
            shape,
            merges,
            (index, end, cont_height),
            (start_left, mark.lines),
            (&cells, &mut carried),
        ) else {
            return true;
        };
        let (top, end, fills, rests) = {
            let here = shape.part_slots(index, above);
            let slots = &*here;
            self.carry_region_records(merges, slots, next, dx);
            if edges.has_headers(1) {
                self.headers(shape, index);
            }
            self.merge_split_next_notes(&mut cells);
            let top = self.y;
            let (fills, placed) = self.place_carried_cells(slots, merges, (&ranges, carried));
            // The part of the row on the next page is as tall as its cells that do not go on in
            // the next row; a region's content there makes only its last row taller.
            let ends = (cells.iter().zip(slots))
                .filter(|(_, slot)| !(slot.merged_below && flows(slot, merges)))
                .map(|(cell, _)| (cell.next_end, cell.next_rests));
            let end = ends.clone().map(|(end, _)| end).max().unwrap_or(top);
            let rests =
                part_end_rests(ends, end).filter(|_| slots.iter().all(|s| s.gaps.is_none()));
            merges.open = next_regions(merges, (slots, &cells, &placed), next);
            (top, end, fills, rests)
        };
        // The part of the row on the next page has the row's minimum height again.
        let step = later_part_count(&cells) + 1;
        let last = self.later_parts(
            shape,
            (index, edges),
            (start_left, mark.lines),
            (&mut cells, merges),
            (top, end, fills, rests),
        );
        self.finish_split_row(shape, (index, edges, step), last, (mark.lines, merges));
        self.keep_left_out_room(merges, edges, (step, headers));
        true
    }

    /// Where the header rows of height `headers` gave way to the row's last part, part `step`,
    /// notes the page or column of that part with their room, which the content after the
    /// table keeps below it where the table ends there.
    fn keep_left_out_room(
        &self,
        merges: &mut Merges,
        edges: LaterEdges,
        (step, headers): (usize, Length),
    ) {
        if edges.give_way() {
            let area = (self.output.pages.len(), self.column_index);
            merges.headers_left_out = (!edges.has_headers(step)).then_some((area, headers));
        }
    }

    /// Lays out the cells of row `index`, which splits at `top` below `above` on this page,
    /// for all its parts: below the header rows of height `headers` on the later pages, or at
    /// their tops where the header rows give way to the row. Gives the split, the edges of its
    /// later parts and the limits of its parts, or none where no line stays on this page.
    fn split_row_parts(
        &mut self,
        shape: &mut Shape,
        (index, top, above): (usize, Length, Above),
        (mark, merges): (&crate::layout::columns::RowMark, &mut Merges),
        (next_start, headers, defer_first_notes): ((Length, Option<[Length; 3]>), Length, bool),
    ) -> Option<(SplitTrial, LaterEdges, PartLimits)> {
        let headed = self.later_above(shape, index);
        let gives_way = self.headers_give_way(shape, index, merges);
        let edges = if gives_way {
            LaterEdges::at_page_tops(headed)
        } else {
            LaterEdges::below_headers(headed)
        };
        let inset = if gives_way { Length::ZERO } else { headers };
        let mut row_limits = self.split_row_limits(
            shape,
            (index, merges),
            (next_start, inset, edges.above(1)),
            defer_first_notes,
        );
        self.cut_for_split(shape, index, merges, &row_limits);
        let at = (index, top, above);
        let from = (mark, &*merges, next_start.0);
        let split = if gives_way {
            // The header rows and the border below them lie above the part that they repeat
            // above, in place of the row's top border at the page's top.
            let below = Shape::top_part(&Self::next_page_slots(shape, index, headed));
            let page_top = Shape::top_part(&Self::next_page_slots(shape, index, edges.above(1)));
            let lowering = headers + below - page_top;
            self.split_cells_giving_way(shape, (at, from), &mut row_limits, (edges, lowering))
        } else {
            (self.split_cells_clearing_floating(shape, at, from, &mut row_limits))
                .map(|split| (split, edges))
        };
        split.map(|(split, edges)| (split, edges, row_limits))
    }

    /// Whether the header rows that repeat above row `index` give way to its parts on the
    /// pages after its first one, as they gave way to it on its first page: a row with
    /// `w:cantSplit` where the target lets them, in a table with header rows and without
    /// merged regions that go on into the row.
    fn headers_give_way(&self, shape: &Shape, index: usize, merges: &Merges) -> bool {
        self.cant_split_page(shape, index) == Some(CantSplitPage::HeadersGiveWay)
            && shape.grid.has_headers_above(index)
            && merges.open.is_empty()
    }

    /// Splits row `index`, whose later parts the header rows give way to (`edges`), as
    /// [`Self::split_cells_clearing_floating`] does. The parts start at the page's top, and
    /// the header rows repeat above the last part where it still fits below them: the row is
    /// laid out again with that part `lowering` lower, and keeps that layout where it needs no
    /// more parts so. Gives the split and the edges of its later parts.
    fn split_cells_giving_way(
        &mut self,
        shape: &mut Shape,
        (at, (mark, merges, next_top_base)): (
            (usize, Length, Above),
            (&crate::layout::columns::RowMark, &Merges, Length),
        ),
        row_limits: &mut PartLimits,
        (edges, lowering): (LaterEdges, Length),
    ) -> Option<(SplitTrial, LaterEdges)> {
        let from = (mark, merges, next_top_base);
        let trial = self.output.start_trial();
        let Some(split) = self.split_cells_clearing_floating(shape, at, from, row_limits) else {
            self.output.end_trial(trial, true);
            return None;
        };
        let parts = later_part_count(&split.cells);
        self.output.end_trial(trial, false);
        self.back_to_row_mark(mark);
        let step = parts + 1;
        let mut lowered = row_limits.clone();
        lowered.lower_part(step, lowering);
        let trial = self.output.start_trial();
        let headed = (self.split_cells_clearing_floating(shape, at, from, &mut lowered))
            .filter(|split| later_part_count(&split.cells) == parts);
        self.output.end_trial(trial, headed.is_some());
        if let Some(split) = headed {
            *row_limits = lowered;
            let edges = LaterEdges {
                headed_from: step,
                ..edges
            };
            return Some((split, edges));
        }
        self.back_to_row_mark(mark);
        let split = self.split_cells_clearing_floating(shape, at, from, row_limits)?;
        Some((split, edges))
    }

    /// Ends the column at `end`, below the part of row `index` on it, and starts the next
    /// column, which the table there fills `cont_height` down; the records of the lines that go
    /// on, placed since `lines` by the split `cells`, and the `carried` items follow the table's
    /// left edge from `start_left`. Returns how far that edge moved across, or none where a trial
    /// that measures the table's part where it starts stops at the column's end, below the part
    /// of the row with the line that closes it there.
    fn split_part_to_next_column(
        &mut self,
        shape: &mut Shape,
        merges: &mut Merges,
        (index, end, cont_height): (usize, Length, Length),
        (start_left, lines): (Length, usize),
        (cells, carried): (&[SplitCell], &mut [Item]),
    ) -> Option<Length> {
        if merges.part_ends_at(end + shape.foot_border(index)) {
            return None;
        }
        // The records of the lines that go on on the next column or page get its index there.
        // The records that the page's end adds, such as those of its footnotes, stay on the page.
        let rows = lines..self.output.placed.len();
        self.end_turned_regions(shape, merges, end);
        self.move_to(end);
        self.next_column();
        self.realign_and_clear_continuation(shape, (index, cont_height));
        let dx = self.device.snap(shape.grid.left_edge() - start_left);
        move_items_by(carried, dx, Length::ZERO);
        self.place_split_records(rows, cells, dx);
        Some(dx)
    }

    /// Runs [`Self::split_cells`] for row `index`, retrying with tighter per-part line caps when
    /// a legacy (`mode < 15`) footnote overflow occurs on any part.
    fn split_cells_with_fn_caps(
        &mut self,
        shape: &mut Shape,
        (index, top, above): (usize, Length, Above),
        (mark, merges): (&crate::layout::columns::RowMark, &Merges),
        row_limits: &mut PartLimits,
    ) -> SplitPass {
        loop {
            let trial = self.output.start_trial();
            let SplitParts {
                fills,
                cells,
                ranges,
                carried,
            } = {
                let here = shape.part_slots(index, above);
                let slots = &*here;
                let border = Shape::top_part(slots);
                self.split_row_cells(slots, merges, (top, border, row_limits))
            };
            if let Some((step, cap)) = next_legacy_fn_cap(&cells, &row_limits.fn_caps) {
                self.output.end_trial(trial, false);
                self.back_to_row_mark(mark);
                row_limits.set_cap(step, cap);
                continue;
            }
            return SplitPass {
                trial,
                fills,
                cells,
                ranges,
                carried,
            };
        }
    }

    /// Runs [`Self::split_cells`] for row `index`, re-laying out the continuation part below an
    /// earlier-pass floating-table wrap on the next page when the continuation's combined height
    /// collides with that wrap. Returns `None` if no line stays on this page.
    fn split_cells_clearing_floating(
        &mut self,
        shape: &mut Shape,
        (index, top, above): (usize, Length, Above),
        (mark, merges, next_top_base): (&crate::layout::columns::RowMark, &Merges, Length),
        row_limits: &mut PartLimits,
    ) -> Option<SplitTrial> {
        let SplitPass {
            trial,
            fills,
            cells,
            ranges,
            carried,
        } = self.split_cells_with_fn_caps(shape, (index, top, above), (mark, merges), row_limits);
        let part_height = {
            let here = shape.part_slots(index, above);
            let slots = &*here;
            let next_end = cells
                .iter()
                .zip(slots)
                .filter(|(_, slot)| !(slot.merged_below && flows(slot, merges)))
                .map(|(cell, _)| cell.next_end)
                .max()
                .unwrap_or(row_limits.next_top);
            (next_end - next_top_base).max(Length::ZERO)
        };
        if !keeps_lines(&cells) {
            self.output.end_trial(trial, false);
            self.back_to_row_mark(mark);
            return None;
        }
        let (next_page, same_page) = self.area_after(1);
        let cleared = (!same_page)
            .then(|| {
                self.split_floating_continuation_top(
                    shape,
                    index,
                    next_page,
                    next_top_base,
                    part_height,
                )
            })
            .flatten();
        let Some((cleared_y, cont_height)) = cleared else {
            self.output.end_trial(trial, true);
            return Some(SplitTrial {
                cells,
                ranges,
                carried,
                fills,
                cont_height: Length::ZERO,
            });
        };
        if cleared_y <= next_top_base {
            self.output.end_trial(trial, true);
            return Some(SplitTrial {
                cells,
                ranges,
                carried,
                fills,
                cont_height,
            });
        }
        self.output.end_trial(trial, false);
        self.back_to_row_mark(mark);
        row_limits.next_top += cleared_y - next_top_base;
        row_limits.fn_caps.retain(|&(step, _)| step == 0);
        let SplitPass {
            trial: trial2,
            fills: fills2,
            cells: cells2,
            ranges: ranges2,
            carried: carried2,
        } = self.split_cells_with_fn_caps(shape, (index, top, above), (mark, merges), row_limits);
        let splits = keeps_lines(&cells2);
        self.output.end_trial(trial2, splits);
        if !splits {
            self.back_to_row_mark(mark);
            return None;
        }
        Some(SplitTrial {
            cells: cells2,
            ranges: ranges2,
            carried: carried2,
            fills: fills2,
            cont_height,
        })
    }

    /// Closes the last part of a split row, part `step`, on its final page: borders, fills,
    /// outline, and cursor, which takes the rests at the part's end, as at the end of a row.
    fn finish_split_row(
        &mut self,
        shape: &Shape,
        (index, edges, step): (usize, LaterEdges, usize),
        (top, end, fills, rests): RowPart,
        (from, merges): (usize, &mut Merges),
    ) {
        let end = end.max(top + Self::minimum(shape, index));
        // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
        self.table_twips.row_end = rests.filter(|rests| rests.at == end);
        let last = index + 1 == shape.grid.table.rows.len();
        let next_slots = Self::next_page_slots(shape, index, edges.above(step));
        // The row's last part starts a page: no vertical line runs on into it, and the row
        // below meets its vertical lines.
        let span = ((RowTop::without_rest(top), end), last);
        let part = (edges.part_above(step), PartEnd::RowEnd);
        // quirk: SpacedOutlineOrder::RowTopFirst (src/quirks.rs)
        self.part_outline(
            shape,
            (index, &next_slots),
            (top, end),
            part,
            OutlinePart::Head,
        );
        if let Some(lines) = self.part_borders(&next_slots, span, &[], &shape.grid.table.part) {
            merges.lines = lines;
        }
        self.fill_part(
            &next_slots,
            (&fills, &[]),
            (top, end, true),
            (from, |_, _: &PlacedLine| true),
        );
        let end = self.part_outline(
            shape,
            (index, &next_slots),
            (top, end),
            part,
            OutlinePart::Rest,
        );
        self.move_to(end);
        self.carry_row_twips();
    }

    /// Computes the per-page limits for splitting row `index`, whose later parts start
    /// `headers` below the page's top with `later_above` above them.
    fn split_row_limits(
        &self,
        shape: &Shape,
        (index, merges): (usize, &Merges),
        ((next_top, wrap_tops), headers, later_above): (
            (Length, Option<[Length; 3]>),
            Length,
            Option<Above>,
        ),
        defer_first_notes: bool,
    ) -> PartLimits {
        let foot_room = shape.split_foot_room(index);
        let limit = self.rows_end(merges) - foot_room;
        let later_limit = self.later_limit(shape, index, merges);
        let top_inset =
            headers + Shape::top_part(&Self::next_page_slots(shape, index, later_above));
        PartLimits {
            limit,
            next_top: next_top + top_inset,
            later_limit,
            top_inset: Some(top_inset),
            bottom_inset: foot_room,
            base_step: 0,
            wrap_tops,
            base_notes: self.notes_height(),
            defer_first_notes,
            band_span: None,
            keep_first_line: false,
            fn_caps: Vec::new(),
            placed: Vec::new(),
            headed_area: None,
        }
    }

    /// The slots of row `index` for its continuation parts on pages after the first.
    pub(super) fn next_page_slots<'a, 't>(
        shape: &'a Shape<'t>,
        index: usize,
        later_above: Option<Above>,
    ) -> std::borrow::Cow<'a, [Slot<'t>]> {
        match later_above {
            Some(above) => shape.slots_at(index, PageEdges { above, foot: false }),
            None => std::borrow::Cow::Borrowed(shape.slots(index)),
        }
    }

    /// Assigns the current page and horizontal shift `dx` to the carried line records of a split
    /// row's second-page part (excluding records belonging to `cell.later` parts on pages 3+).
    fn place_split_records(&mut self, rows: Range<usize>, cells: &[SplitCell], dx: Length) {
        let page = self.output.pages.len();
        for (idx, line) in self
            .output
            .placed
            .get_mut(rows.clone())
            .into_iter()
            .flatten()
            .enumerate()
        {
            if line.item != FirstItem::Carried {
                continue;
            }
            line.page = page;
            let pos = rows.start + idx;
            let in_later = cells
                .iter()
                .any(|c| c.later.iter().any(|p| p.records.contains(pos)));
            if !in_later {
                line.move_right(dx);
            }
        }
    }

    /// Draws the table's own lines beside the part of row `index` of a table with cell spacing
    /// that stands from `top` to the end of its cells' content `end`, with its slots `slots`,
    /// where the target closes each page's part of such a table as a table of its own
    /// (`TableGrid::page_part_lines`): the line that opens the part where it meets `above`, the
    /// side lines, and below the boxes' bottom lines and the spacing, where the part ends, the
    /// line that closes the part at the page's foot or the outline's end below the row. Gives
    /// the bottom of the part with the boxes' bottom lines and the spacing, or `end` where the
    /// target draws no such lines.
    fn part_outline(
        &mut self,
        shape: &Shape,
        (index, slots): (usize, &[Slot]),
        (top, end): (Length, Length),
        (above, part_end): (Above, PartEnd),
        part: OutlinePart,
    ) -> Length {
        let Some((_, foot)) = shape.grid.page_part_lines(index) else {
            return end;
        };
        let bottom = end + Shape::bottoms(slots);
        let close = match part_end {
            PartEnd::PageFoot => OutlineEnd::Page(foot),
            PartEnd::RowEnd => OutlineEnd::of_row(shape, index),
        };
        let opening = shape.grid.opening_line(index, above);
        self.table_outline(shape, (index, slots), (top, bottom), (opening, close), part);
        bottom
    }

    /// The fills entry of the part of a row that splits that starts here, under the part's
    /// content, on a target that fills the parts ([`decisions::split_part_fills`]).
    fn part_fills(&mut self) -> Option<FillsEntry> {
        decisions::split_part_fills(&self.context.quirks, &mut self.items)
            .map(PageItems::open_fills)
    }

    /// Fills the filled cells of the part of a row that splits from `top` to `end` into the
    /// part's fills entries `fills`, one before each cell's part, below the part's top line, as
    /// a whole row fills them ([`Layout::put_cell_fills`]), each with its second fills over its
    /// lines of this page from the record `from` on that `keep` keeps ([`Layout::line_fills`]).
    /// A cell that continues a merged region fills the part with the region's fill under the
    /// region's content: from the part's top where the region goes on from the row above on
    /// this page, into the region's fills entry among `regions`, and below the part's top line
    /// where the part starts the page (`page_top`), into its own entry. A target that leaves the
    /// parts unfilled has no entries.
    fn fill_part(
        &mut self,
        slots: &[Slot],
        (fills, regions): (&[Option<FillsEntry>], &[Open]),
        (top, end, page_top): (Length, Length, bool),
        (from, keep): (usize, impl Fn(usize, &PlacedLine) -> bool),
    ) {
        let entries: Vec<FillsEntry> = fills.iter().flatten().copied().collect();
        if entries.len() != fills.len() {
            return;
        }
        let lines: Vec<Vec<Item>> = slots
            .iter()
            .map(|slot| self.line_fills(slot, from, &keep))
            .collect();
        let device = self.device;
        let inner = top + Shape::top_part(slots);
        let (fills, under) = cell_fills(
            (slots, &self.context.quirks, |place| device.snap(place)),
            (if page_top { inner } else { top }, inner, (end, end)),
            &lines,
        );
        self.put_cell_fills(&entries, fills);
        for (first, fill) in under {
            if let Some(entry) = regions
                .iter()
                .find(|open| open.first == first)
                .and_then(|open| open.fills)
            {
                self.items.put_region_fill(entry, fill);
            } else if let Some(cell) = slots.iter().position(|slot| slot.first == first) {
                let at = decisions::cell_fills_entry(&self.context.quirks, cell);
                if let Some(&entry) = entries.get(at) {
                    self.items.put_fills(entry, vec![fill]);
                }
            }
        }
    }

    /// Aligns the cells of a row that splits in its part on this page, which ends at `end`. Each
    /// cell that is not merged below takes its vertical alignment there, whether it finishes on
    /// this page or continues onto the next. On a target that aligns a merged cell in its part on
    /// the page, so does a merged cell that starts in the row, and a merged cell open over the row
    /// (among `merges`) aligns its content in its part here, from its first row's top down to the
    /// row's part, when that content was laid out on this page.
    fn align_first_part(
        &mut self,
        slots: &[Slot],
        cells: &[SplitCell],
        merges: &Merges,
        end: Length,
    ) {
        let page_part = decisions::page_part_merges(&self.context.quirks, ()).is_some();
        for (slot, cell) in slots.iter().zip(cells) {
            if let Some((range, bottom)) = cell.page_part.clone()
                && (page_part || !slot.merged_below)
            {
                let shift = align(slot.align(), end - bottom);
                self.shift(range, self.device.snap(shift));
            }
        }
        if let Some(open) = decisions::page_part_merges(&self.context.quirks, &merges.open[..]) {
            self.align_open_parts(slots, (open, self.area_index(merges)), end);
        }
    }

    /// Moves the content of each merged region of `open` that a cell of `slots`, a row that
    /// splits, goes on with, and that started on this page (page `area`), for its vertical
    /// alignment in the region's part on this page, which ends at the row's part's end `end`
    /// with the bottom margin of that cell. Content carried on from an earlier page stays at the
    /// top of its part.
    fn align_open_parts(&mut self, slots: &[Slot], (open, area): (&[Open], usize), end: Length) {
        let laid_here = |open: &&Open| {
            (open.start.as_ref()).is_some_and(|start| start.pages == area) && !open.items.is_empty()
        };
        for open in open.iter().filter(laid_here) {
            let Some(slot) = slots
                .iter()
                .find(|slot| slot.merged_above() && slot.first == open.first)
            else {
                continue;
            };
            // Pre-carried regions already include bottom cell margin in `open.align_bottom`.
            let bottom_limit = if open.carried.is_some() {
                end
            } else {
                end - slot.margins.bottom
            };
            let shift = align(open.align, bottom_limit - open.align_bottom);
            self.shift(open.items.clone(), self.device.snap(shift));
        }
    }

    /// What lies above the parts of row `index` on later pages. They meet the last of the
    /// header rows that repeat there where the target's row meets it, with the room that the
    /// target gives a part there, and else take the row's top border again. Without header rows
    /// above them, they take the lines of a row that starts a page, and their content the room
    /// of its top line.
    fn later_above(&self, shape: &Shape, index: usize) -> Option<Above> {
        if shape.grid.has_headers_above(index) {
            self.part_below_headers(shape, index)
        } else {
            Some(Above::Nothing)
        }
    }

    /// Places the content that the cells of a row that split carry to the next page, `carried`
    /// with the part of each cell in `ranges`, and gives the part's fills entry before each
    /// cell's part ([`Self::part_fills`]) and the entries of each part. A region that goes on
    /// keeps a fills entry before its part.
    fn place_carried_cells(
        &mut self,
        slots: &[Slot],
        merges: &Merges,
        (ranges, carried): (&[Range<usize>], Vec<Item>),
    ) -> (Vec<Option<FillsEntry>>, Vec<Placed>) {
        let mut carried = carried.into_iter();
        let mut own = Vec::with_capacity(slots.len());
        let mut placed = Vec::new();
        for (slot, range) in slots.iter().zip(ranges) {
            own.push(self.part_fills());
            let region = slot.merged_below && flows(slot, merges);
            let fills = region.then(|| self.items.open_fills());
            let start = self.items.len();
            self.items.extend(carried.by_ref().take(range.len()));
            placed.push((fills, start..self.items.len()));
        }
        (own, placed)
    }

    /// Whether row `index`, with its top at `top`, splits there, as [`Self::split_row`] tests
    /// it, measured without placing it.
    pub(super) fn splits_with_lines(
        &mut self,
        shape: &Shape,
        (index, top): (usize, Length),
        merges: &Merges,
    ) -> bool {
        let mark = self.mark();
        let slots = shape.slots(index);
        let border = Shape::top_part(slots);
        let limit = self.rows_end(merges) - shape.split_foot_room(index);
        let next = self.next_area_top() + border;
        // The test asks only about the first break, so the later pages have no limit.
        let mut limits = PartLimits::fixed(limit, next, NO_LIMIT, self.notes_height());
        let mut cells = self
            .split_row_cells(slots, merges, (top, border, &limits))
            .cells;
        if let Some((0, cap)) = next_legacy_fn_cap(&cells, &limits.fn_caps) {
            self.rewind(&mark);
            limits.set_cap(0, cap);
            cells = self
                .split_row_cells(slots, merges, (top, border, &limits))
                .cells;
        }
        self.rewind(&mark);
        keeps_lines(&cells)
    }

    /// Lays out the cells of a row at `top` with the top border `border` that splits, as
    /// [`Self::split_cells`] does, with their text tops carrying the rests of the row's top
    /// down its top border, as the cells of a row that does not split carry them.
    fn split_row_cells(
        &mut self,
        slots: &[Slot],
        merges: &Merges,
        (top, border, limits): (Length, Length, &PartLimits),
    ) -> SplitParts {
        // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
        let (_, outer) = self.start_row_twips(top, border);
        let parts = self.split_cells(slots, merges, (top + border, limits));
        self.table_twips.row = outer;
        parts
    }

    /// `(page_index, same_page_column)` after advancing `step` columns/pages from the current
    /// `(page, column_index)`.
    fn area_after(&self, step: usize) -> (usize, bool) {
        let ncols = self.columns.len().max(1);
        let total = self.column_index + step;
        let delta = total / ncols;
        (self.output.pages.len() + delta, delta == 0)
    }

    /// Computes `(next_top, wrap_tops)` for a splitting row's continuation pages.
    fn split_continuation_start(&mut self, shape: &Shape) -> (Length, Option<[Length; 3]>) {
        let wrap_tops = self.continuation_page_tops(shape);
        (self.continuation_area_top(1, wrap_tops), wrap_tops)
    }

    /// Top of the column/page `step` advances after the current one, including any precomputed
    /// header/footer wrap clearance for continuation pages.
    fn continuation_area_top(&self, step: usize, wrap_tops: Option<[Length; 3]>) -> Length {
        let (page, same_page) = self.area_after(step);
        if same_page {
            self.column_top
        } else {
            wrap_tops
                .and_then(|tops| tops.get(self.page_kind_slot(page)).copied())
                .unwrap_or_else(|| self.page_top(page))
        }
    }

    /// Bottom of the body area `step` advances after the current one.
    fn area_bottom_at(&self, step: usize) -> Length {
        let (page, same_page) = self.area_after(step);
        if same_page {
            self.page_bottom()
        } else {
            self.body_bottom_of(page)
        }
    }

    /// Content top for part `step` (`step >= 1`) of a fragment with `limits`: the top of a
    /// placed part, and after the placed parts the top of the area that the part reaches.
    fn fragment_top_at(&self, limits: &PartLimits, step: usize) -> Length {
        if let Some(part) = placed_part(limits, step) {
            return part.top;
        }
        let step = step.saturating_sub(limits.placed.len());
        if step == 1 {
            return limits.next_top;
        }
        match limits.top_inset {
            Some(inset) => {
                let area = limits.base_step + step;
                self.continuation_area_top(area, limits.wrap_tops)
                    + inset
                    + limits.headed_drop(area)
            }
            None => limits.next_top,
        }
    }

    /// Lowest bottom of a line for part `step` of a fragment with `limits`, accounting for
    /// footnotes placed on the current part.
    fn fragment_limit_at(&self, limits: &PartLimits, step: usize) -> Length {
        if step == 0 {
            if limits.defer_first_notes {
                return limits.limit;
            }
            return limits
                .limit
                .saturating_sub(self.notes_height() - limits.base_notes);
        }
        if let Some(part) = placed_part(limits, step) {
            return part.limit;
        }
        if limits.later_limit == NO_LIMIT {
            return NO_LIMIT;
        }
        self.area_bottom_at(limits.base_step + step - limits.placed.len())
            .saturating_sub(limits.bottom_inset)
            .saturating_sub(self.notes_height())
    }

    /// Raw bottom of the body area for part `step` without deducting any footnotes.
    fn fragment_raw_limit_at(&self, limits: &PartLimits, step: usize) -> Length {
        if step == 0 {
            return limits.limit + limits.base_notes;
        }
        if let Some(part) = placed_part(limits, step) {
            return part.limit;
        }
        if limits.later_limit == NO_LIMIT {
            return NO_LIMIT;
        }
        self.area_bottom_at(limits.base_step + step - limits.placed.len())
            .saturating_sub(limits.bottom_inset)
    }

    /// Part limits for a nested table laid out inside the active part of `holder`.
    pub(super) fn part_limits_of(&self, holder: &Fragment) -> PartLimits {
        let step = holder.step();
        PartLimits {
            limit: self.fragment_limit_at(&holder.limits, step),
            next_top: self.fragment_top_at(&holder.limits, step + 1),
            later_limit: self.fragment_limit_at(&holder.limits, step + 1),
            top_inset: holder.limits.top_inset,
            bottom_inset: holder.limits.bottom_inset,
            base_step: holder.limits.base_step + step.saturating_sub(holder.limits.placed.len()),
            wrap_tops: holder.limits.wrap_tops,
            base_notes: self.notes_height(),
            defer_first_notes: holder.limits.defer_first_notes && step == 0,
            band_span: holder.limits.band_span,
            keep_first_line: holder.limits.keep_first_line && step == 0,
            fn_caps: Vec::new(),
            // The holder's placed parts after the one being filled are the table's.
            placed: holder
                .limits
                .placed
                .get(step..)
                .unwrap_or_default()
                .to_vec(),
            headed_area: holder.limits.headed_area,
        }
    }

    /// The lowest bottom of a line of a row's part on the column/page after the one where the row
    /// splits. A row without merged cells goes on over as many pages as its content needs; a
    /// row with merged cells has no such limit, and its rest stays on the next page, but on a
    /// target whose content of a merged cell goes on page by page every row splits so.
    fn later_limit(&self, shape: &Shape, index: usize, merges: &Merges) -> Length {
        let slots = shape.slots(index);
        // On a target whose content of a merged cell goes on page by page, a row that a merged
        // cell goes on through, starts in or ends in splits over the pages that it needs too.
        let joined = !decisions::merged_content_pages(&self.context.quirks)
            && (!merges.open.is_empty()
                || slots.iter().any(|s| s.merged_above() || s.merged_below));
        if joined {
            NO_LIMIT
        } else {
            self.area_bottom_at(1) - shape.split_foot_room(index)
        }
    }

    /// Goes on with a row whose cells need more than two pages. The part of the row from
    /// `top` to `end` is the last one when no cell has a later part. Otherwise each part
    /// ends below the content of its tallest cell, and the next part starts on the page after
    /// it, below the header rows where `edges` repeats them above it. Each part draws the
    /// borders of the row's cells where it stands on those pages, and fills its filled cells
    /// into its fills entry, `fills` for the part from `top`, with the second fills over the
    /// lines of the row's records from `from` on that lie there. Gives the top, the end and the
    /// fills entry of the row's last part.
    fn later_parts(
        &mut self,
        shape: &mut Shape,
        (index, edges): (usize, LaterEdges),
        (start_left, from): (Length, usize),
        (cells, merges): (&mut [SplitCell], &mut Merges),
        (mut top, mut end, mut fills, mut rests): RowPart,
    ) -> RowPart {
        let parts = later_part_count(cells);
        for part in 0..parts {
            {
                // The part that ends on this page, the row's part `part + 1`.
                let later_above = edges.above(part + 1);
                let slots = Self::next_page_slots(shape, index, later_above);
                let span = ((RowTop::without_rest(top), end), true);
                let foot = (edges.part_above(part + 1), PartEnd::PageFoot);
                // quirk: SpacedOutlineOrder::RowTopFirst (src/quirks.rs)
                self.part_outline(shape, (index, &slots), (top, end), foot, OutlinePart::Head);
                let foot_slots =
                    shape.foot_part_slots(index, later_above.unwrap_or_default(), slots.clone());
                self.table_twips.row_end = rests;
                self.part_borders(&foot_slots, span, &[], &shape.grid.table.part);
                // The records of the parts not yet placed keep the page of the part before.
                let placed = |record: usize, _: &PlacedLine| {
                    !cells.iter().any(|cell| {
                        (cell.later.iter().skip(part)).any(|later| later.records.contains(record))
                    })
                };
                self.fill_part(&slots, (&fills, &[]), (top, end, true), (from, placed));
                self.part_outline(shape, (index, &slots), (top, end), foot, OutlinePart::Rest);
            }
            self.move_to(end);
            self.next_column();
            self.realign_and_clear_continuation(shape, (index, Length::ZERO));
            let dx = self.device.snap(shape.grid.left_edge() - start_left);
            if edges.has_headers(part + 2) {
                self.headers(shape, index);
            }
            top = self.y;
            fills.clear();
            let slots = Self::next_page_slots(shape, index, edges.above(part + 2));
            let next = top + Shape::top_part(&slots);
            let mut ends = Vec::with_capacity(slots.len());
            for (slot, cell) in slots.iter().zip(cells.iter_mut()) {
                fills.push(self.part_fills());
                // A region that goes on below the row takes its part on this page: a fills
                // entry for its later cells before the content that the cell holds here.
                let region = merges.open.iter().position(|open| open.first == slot.first);
                let entry = region.map(|_| self.items.open_fills());
                let start = self.items.len();
                let holds = cell.later.get(part).is_some();
                let (bottom, own) = self.later_part(cell, part, top, dx);
                ends.push((bottom, own));
                if let Some(open) = region.and_then(|at| merges.open.get_mut(at)) {
                    let bottom = if holds { bottom } else { next };
                    open.items = start..self.items.len();
                    open.fills = entry;
                    open.bottom = bottom;
                    open.align_bottom = bottom;
                }
            }
            end = ends.iter().map(|(bottom, _)| *bottom).max().unwrap_or(top);
            rests = part_end_rests(ends.into_iter(), end)
                .filter(|_| slots.iter().all(|s| s.gaps.is_none()));
        }
        (top, end, fills, rests)
    }

    /// Merges the carried next-page footnotes of `cells` into the current page's notes.
    pub(super) fn merge_split_next_notes(&mut self, cells: &mut [SplitCell]) {
        for cell in cells {
            let notes = std::mem::take(&mut cell.next_notes);
            self.merge_page_notes(notes);
        }
    }

    /// Puts the part `part` of a cell on this page, shifted right by `dx`, with the records of
    /// its lines, and gives its bottom with the rests there, or the row's `top` when the cell
    /// ended on a page before.
    fn later_part(
        &mut self,
        cell: &mut SplitCell,
        part: usize,
        top: Length,
        dx: Length,
    ) -> (Length, Option<RowRests>) {
        let Some(Part {
            items,
            records,
            bottom,
            notes,
            rests,
        }) = cell.later.get_mut(part)
        else {
            return (top, None);
        };
        let rests = *rests;
        let notes = std::mem::take(notes);
        move_items_by(items, dx, Length::ZERO);
        self.items.append(items);
        let page = self.output.pages.len();
        for range in records.ranges() {
            for line in self.output.placed.get_mut(range).into_iter().flatten() {
                if line.item == FirstItem::Carried {
                    line.page = page;
                    line.move_right(dx);
                }
            }
        }
        let bottom = *bottom;
        self.merge_page_notes(notes);
        (bottom, rests)
    }

    /// Lays out the cells of a row that splits, as [`Self::split_cell`] does, and gives the
    /// part's fills entry before each cell's part on this page ([`Self::part_fills`]), the
    /// cells, the range of each one's items in the items for the next page, and those items
    /// ([`SplitParts`]). A cell that continues a region whose content goes on on the next page carries that
    /// content there.
    fn split_cells(
        &mut self,
        slots: &[Slot],
        merges: &Merges,
        (top, limits): (Length, &PartLimits),
    ) -> SplitParts {
        let (y, y_rest, y_twips, column, previous) = (
            self.y,
            self.y_rest,
            self.twips_here(),
            self.column.clone(),
            self.previous.clone(),
        );
        let mut carried = Vec::new();
        let mut fills = Vec::with_capacity(slots.len());
        let mut cells = Vec::new();
        let mut ranges = Vec::new();
        for slot in slots {
            fills.push(self.part_fills());
            let from = carried.len();
            let region = merges
                .open
                .iter()
                .find(|open| slot.merged_above() && open.first == slot.first)
                .filter(|open| open.carried.is_some());
            cells.push(match region {
                Some(open) => region_part(slot, open, limits.next_top, &mut carried),
                None => self.split_cell(slot, (top, limits), &mut carried, false),
            });
            ranges.push(from..carried.len());
        }
        (self.y, self.y_rest, self.column, self.previous) = (y, y_rest, column, previous);
        self.set_twips(y_twips);
        SplitParts {
            fills,
            cells,
            ranges,
            carried,
        }
    }

    /// Gives the records of the lines that the regions open above a row of `slots` carry on
    /// their place below `next` on this page, for the regions that go on in the row.
    fn carry_region_records(&mut self, merges: &Merges, slots: &[Slot], next: Length, dx: Length) {
        for open in &merges.open {
            let continues = slots
                .iter()
                .any(|slot| slot.merged_above() && slot.first == open.first);
            if let Some(part) = open.carried.as_ref().filter(|_| continues) {
                self.carried_records(&part.records, (dx, next - part.base));
            }
        }
    }

    /// Lays out one cell of a row that splits, with the content below `top`. The lines that
    /// end below `limit` and the cell's bottom margin go to `carried`, for the part of the row
    /// on the next page, whose content starts at `next`. `moved_on` is as for
    /// [`Self::content`].
    pub(super) fn split_cell(
        &mut self,
        slot: &Slot,
        (top, row_limits): (Length, &PartLimits),
        carried: &mut Vec<Item>,
        moved_on: bool,
    ) -> SplitCell {
        let limits = PartLimits {
            limit: row_limits.limit - slot.margins.bottom,
            next_top: row_limits.next_top + slot.margins.top,
            // Only `NO_LIMIT` reaches the bound, and it stays there.
            later_limit: row_limits.later_limit.saturating_sub(slot.margins.bottom),
            top_inset: row_limits.top_inset.map(|i| i + slot.margins.top),
            bottom_inset: row_limits.bottom_inset + slot.margins.bottom,
            base_step: row_limits.base_step,
            wrap_tops: row_limits.wrap_tops,
            base_notes: row_limits.base_notes,
            defer_first_notes: row_limits.defer_first_notes,
            band_span: (!slot.floating).then_some((slot.left, slot.right)),
            keep_first_line: row_limits.keep_first_line,
            fn_caps: row_limits.cell_fn_caps(slot.margins.bottom),
            placed: Vec::new(),
            headed_area: row_limits.headed_area,
        };
        let (first, drawn) = (self.items.len(), self.items.count());
        let (bottom, fragment) = self.fragment_content(slot, top, limits, moved_on);
        let fn_overflow = fragment
            .fn_overflow
            .map(|(s, y)| (s, y + slot.margins.bottom));
        let fn_split_bottom = fragment
            .fn_split_bottom
            .map(|(s, y)| (s, y + slot.margins.bottom));
        let fn_note_floors = fragment
            .fn_note_floors
            .into_iter()
            .map(|(s, y)| (s, y + slot.margins.bottom))
            .collect();
        // The first part goes to the next page, and the others to the pages after it.
        let mut parts = fragment.parts.into_iter();
        let next_part = parts.next().unwrap_or_default();
        carried.extend(next_part.items);
        match fragment.stop {
            // A line that draws nothing, such as that of an empty paragraph, counts as a line
            // on both sides of the split: it keeps the cell on this page, and it carries the
            // cell on to the next page.
            Some(stop) => {
                let end = stop.y + slot.margins.bottom;
                // The cell's part on this page ends with the rests of its last line there and
                // its bottom margin.
                // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
                let (twips, height) = stop.rests;
                let rests = twips.and_then(|twips| {
                    let at = stop.y;
                    let above = RowRests { at, twips, height };
                    below_margin(&self.device, above, slot.margins.bottom)
                });
                SplitCell {
                    end,
                    rests,
                    next_end: next_part.bottom,
                    next_rests: next_part.rests,
                    keeps: fragment.kept > 0 || stop.items.saturating_sub(fragment.drawn) > drawn,
                    continues: true,
                    page_part: Some((first..self.items.len(), end)),
                    next_notes: next_part.notes,
                    later: parts.collect(),
                    next_records: next_part.records,
                    fn_overflow,
                    fn_split_bottom,
                    fn_note_floors,
                }
            }
            None => SplitCell {
                end: bottom,
                rests: self.cell_end_rests(bottom),
                next_end: row_limits.next_top + slot.margins.top + slot.margins.bottom,
                next_rests: None,
                keeps: true,
                continues: false,
                page_part: Some((first..self.items.len(), bottom)),
                next_notes: PageNotes::default(),
                later: Vec::new(),
                next_records: PartRecords::default(),
                fn_overflow,
                fn_split_bottom,
                fn_note_floors,
            },
        }
    }

    /// Lays out the content of the first cell of a merged region below `top`, as a cell of a
    /// row that splits: the lines that end below the limit of `cut`, with the cell's bottom
    /// margin, go on below its base on the next page. Gives the bottom of the content on this
    /// page, and the part that goes on. `moved_on` is as for [`Self::content`].
    pub(super) fn region_content(
        &mut self,
        slot: &Slot,
        top: Length,
        cut: RegionCut,
        moved_on: bool,
    ) -> (super::rows::CellBottom, Option<Carried>) {
        self.region_content_with(slot, top, cut, (moved_on, false))
    }

    /// Re-fragments a vertically merged region at the limit of `cut`, the bottom of the last row
    /// on this page, without deducting bottom cell margin at the internal row boundary and while
    /// keeping at least the first line on this page unless widow control moves it.
    pub(super) fn recut_region_content(
        &mut self,
        slot: &Slot,
        top: Length,
        cut: RegionCut,
    ) -> (super::rows::CellBottom, Option<Carried>) {
        self.region_content_with(slot, top, cut, (false, true))
    }

    fn region_content_with(
        &mut self,
        slot: &Slot,
        top: Length,
        cut: RegionCut,
        (moved_on, internal_cut): (bool, bool),
    ) -> (super::rows::CellBottom, Option<Carried>) {
        let RegionCut { limit, base, .. } = cut;
        let first_limit = if internal_cut {
            limit
        } else {
            limit - slot.margins.bottom
        };
        let mut limits = PartLimits::fixed(
            first_limit,
            base + slot.margins.top,
            NO_LIMIT,
            self.notes_height(),
        );
        limits.keep_first_line = internal_cut;
        let (bottom, mut fragment) = self.fragment_content_bottom(slot, top, limits, moved_on);
        let Some(stop) = fragment.stop else {
            return (bottom, None);
        };
        // The region's content has no later limit, so the part that goes on is its last, and
        // the records of its lines are the last of the cell's: those of a table's row in it
        // that split there come after the records of the part on this page.
        let mut last_part = fragment.parts.pop().unwrap_or_default();
        last_part.records = self.records_to_end(&last_part.records);
        // In a cell's part, the records of the lines that go on leave until their part is
        // placed, which lays them out again.
        let span = last_part.records.span();
        if cut.in_cell && span.end == self.output.placed.len() {
            self.output.placed.truncate(span.start);
            last_part.records = PartRecords::from(span.start..span.start);
        }
        let part = Carried {
            items: last_part.items,
            base,
            bottom: bottom.row,
            records: last_part.records,
            notes: last_part.notes,
            later: Vec::new(),
        };
        let stop_bottom = if internal_cut {
            stop.y
        } else {
            stop.y + slot.margins.bottom
        };
        (
            super::rows::CellBottom {
                row: stop_bottom,
                align: stop_bottom,
            },
            Some(part),
        )
    }

    /// Moves the line records `records`, which end at the end of the records, there in their
    /// order, after every other record, and gives their place there. Records that stand
    /// together, or that do not end there, stay where they stand.
    fn records_to_end(&mut self, records: &PartRecords) -> PartRecords {
        let count = self.output.placed.len();
        let ranges: Vec<Range<usize>> = records.ranges().collect();
        if ranges.len() < 2 || records.span().end != count {
            return records.clone();
        }
        let mut pieces = Vec::with_capacity(ranges.len());
        for range in ranges.into_iter().rev() {
            pieces.push(self.output.placed.drain(range).collect::<Vec<_>>());
        }
        let start = self.output.placed.len();
        self.output
            .placed
            .extend(pieces.into_iter().rev().flatten());
        PartRecords::from(start..self.output.placed.len())
    }

    /// Lays out the content of a cell below `top`, as [`Self::content`] does, as a cell of a
    /// row that splits, returning its [`super::rows::CellBottom`] and [`Fragment`].
    pub(super) fn fragment_content_bottom(
        &mut self,
        slot: &Slot,
        top: Length,
        limits: PartLimits,
        moved_on: bool,
    ) -> (super::rows::CellBottom, Fragment) {
        self.fragment = Some(Fragment::new(limits));
        // A cell that shows nothing leaves no rests of its own.
        self.table_twips.cell = CellRests::default();
        let bottom = self.content(slot, top, moved_on);
        let Some(mut fragment) = self.fragment.take() else {
            return (
                bottom,
                Fragment::new(PartLimits::fixed(
                    Length::ZERO,
                    Length::ZERO,
                    NO_LIMIT,
                    Length::ZERO,
                )),
            );
        };
        if fragment.stop.is_some() {
            for part in &mut fragment.parts {
                part.bottom += slot.margins.bottom;
                part.rests = (part.rests)
                    .and_then(|rests| below_margin(&self.device, rests, slot.margins.bottom));
            }
            let items =
                std::mem::replace(&mut self.items, std::mem::take(&mut fragment.page_items));
            let notes = std::mem::replace(
                &mut self.page_notes,
                std::mem::take(&mut fragment.page_notes),
            );
            let records = fragment.take_part_records(self.output.placed.len());
            fragment.parts.push(Part {
                items: items.into_items(),
                records,
                bottom: bottom.row,
                notes,
                rests: self.cell_end_rests(bottom.row),
            });
        }
        (bottom, fragment)
    }

    /// The rests at `bottom`, the bottom of the cell laid out last with its bottom margin, where
    /// its content sets that bottom and the rests there are known.
    fn cell_end_rests(&self, bottom: Length) -> Option<RowRests> {
        let cell = self.table_twips.cell;
        let end = cell.end.filter(|end| end.at == bottom)?;
        Some(RowRests {
            at: bottom,
            twips: end.rest,
            height: cell.end_height.unwrap_or(0),
        })
    }

    /// Lays out the content of a cell below `top`, as [`Self::content`] does, as a cell of a
    /// row that splits, whose parts end and start at `limits`, the cell's margins taken off.
    /// Gives the bottom of the content with the cell's bottom margin, and the cell's fragment:
    /// once the cell stopped on this page, its parts for the pages after it, each with its
    /// bottom and the cell's bottom margin. `moved_on` is as for [`Self::content`].
    fn fragment_content(
        &mut self,
        slot: &Slot,
        top: Length,
        limits: PartLimits,
        moved_on: bool,
    ) -> (Length, Fragment) {
        let (bottom, fragment) = self.fragment_content_bottom(slot, top, limits, moved_on);
        (bottom.row, fragment)
    }

    /// Adds the items of a floating drawing in a table cell, in the order of the text, which
    /// lies in front of the text when `front` is true. No cell clip cuts them. A drawing behind
    /// the text that a shaded paragraph anchors goes into the paragraph's drawings entry, under
    /// its fill, while that entry is among the page items.
    pub(in crate::layout) fn cell_drawing(&mut self, items: Vec<Item>, front: bool) {
        if let Some(fragment) = self.fragment.as_mut().filter(|f| f.stop.is_none()) {
            fragment.drawn += items.len();
        }
        let under_fill =
            (self.drawings_under_fill).filter(|entry| !front && self.items.holds_fills(*entry));
        match under_fill {
            Some(entry) => self.items.put_fills(entry, items),
            None => self.items.push_drawing(items, front),
        }
    }

    /// Whether the active fragment ignores and defers footnotes on its current part (step 0 of
    /// a mode-15+ forced-split whole row).
    pub(in crate::layout) fn fragment_defers_notes(&self) -> bool {
        self.fragment
            .as_ref()
            .is_some_and(|f| f.step() == 0 && f.limits.defer_first_notes)
    }

    /// The lowest bottom of a line in the part being filled of the cell of a row that splits,
    /// for widow control there: the limit of this page while the cell has not yet moved on to
    /// the next page, and on a target that asks, the limit of the later pages once it has.
    pub(in crate::layout) fn carry_limit(&self) -> Option<Length> {
        let fragment = self.fragment.as_ref()?;
        let step = fragment.step();
        if step == 0 {
            return Some(self.fragment_limit_at(&fragment.limits, 0));
        }
        let later = self.fragment_limit_at(&fragment.limits, step);
        decisions::later_part_limit(&self.context.quirks, later).filter(|&later| later != NO_LIMIT)
    }

    /// Which part of the cell of a row that splits the layout fills now: 0 for the part on the
    /// row's first page, then 1, 2 and so on for its later parts; none outside such a cell.
    pub(in crate::layout) fn filled_part(&self) -> Option<usize> {
        self.fragment.as_ref().map(Fragment::step)
    }

    /// Moves the rest of a cell to the next page while its row splits, as for a line below
    /// the limit. A forced break (widow control or `w:keepLines`) always moves even line 0.
    pub(in crate::layout) fn carry_rest(&mut self) {
        let Some((step, limits)) = self.fragment.as_ref().map(|f| (f.step(), f.limits.clone()))
        else {
            return;
        };
        if step == 0 {
            self.advance_fragment_part(&limits, 0);
        } else if self.carry_limit().is_some() && self.y > self.fragment_top_at(&limits, step) {
            self.advance_fragment_part(&limits, step);
        }
    }

    /// Where the items of the line about to be placed lie for its record: carried
    /// ([`FirstItem::Carried`]) when it goes on on the next column or page as part of a row
    /// that splits, its own or that of a cell that holds it.
    pub(in crate::layout) fn record_item(&self) -> FirstItem {
        let stopped = self.fragment.as_ref().is_some_and(Fragment::moved_on);
        if stopped || self.cell_carried {
            FirstItem::Carried
        } else {
            FirstItem::At(self.items.len())
        }
    }

    /// Stops the cell of a row that splits from starting a part for a later page, and gives
    /// the limit to give back to [`Self::release_parts`].
    pub(in crate::layout) fn hold_parts(&mut self) -> Option<Length> {
        self.fragment.as_mut().map(|fragment| {
            fragment.held = true;
            std::mem::replace(&mut fragment.limits.later_limit, NO_LIMIT)
        })
    }

    /// Gives the cell of a row that splits the limit of its later parts back.
    pub(in crate::layout) fn release_parts(&mut self, held: Option<Length>) {
        if let (Some(fragment), Some(limit)) = (self.fragment.as_mut(), held) {
            fragment.limits.later_limit = limit;
            fragment.held = false;
        }
    }

    /// Takes the fragment of the cell of a row that splits while a table in the cell lays out
    /// its rows, which fill the parts of the cell row by row: the table's rows get it, and
    /// [`Self::give_holder_back`] gives it back. A floating table, which holds the later parts
    /// back, leaves it in place.
    pub(super) fn take_holder(&mut self) -> Option<Fragment> {
        self.fragment.take_if(|fragment| !fragment.held)
    }

    /// Gives the cell of a row that splits its fragment back after a table in it.
    pub(super) fn give_holder_back(&mut self, holder: Fragment) {
        self.fragment = Some(holder);
    }

    /// Whether the part of the cell `holder` that is being filled is one for a later page and
    /// holds nothing yet.
    pub(super) fn part_is_new(&self, holder: &Fragment) -> bool {
        self.items.is_empty() && holder.stop.is_some()
    }

    /// Closes the active part of `fragment` at the end of the line records, saves its footnotes
    /// alongside its items, and initializes `self.page_notes` for the next part (carrying a split
    /// footnote's rest when one split on the ended part, or carrying part 0's deferred footnotes
    /// onto part 1 when `defer_first_notes` is set).
    fn finish_fragment_part(&mut self, fragment: &mut Fragment) {
        let records = self.output.placed.len();
        let here = (self.y, (self.twips_here(), self.y_rest));
        if fragment.stop.is_none() && fragment.limits.defer_first_notes {
            fragment.stop_here(here, &mut self.items, PageNotes::default(), records);
            return;
        }
        let ended_notes = std::mem::take(&mut self.page_notes);
        let split_part = ended_notes.part;
        let carried = ended_notes.carried();
        if fragment.stop.is_none() {
            fragment.stop_here(here, &mut self.items, ended_notes, records);
        } else {
            fragment.end_later_part(here, &mut self.items, ended_notes, records);
        }
        if let Some(part) = split_part {
            self.carry_note_rest(part, &carried);
        }
    }

    /// Advances the active `self.fragment` from part `step` to `step + 1`, keeping the line's
    /// own space before at the top of the new part.
    fn advance_fragment_part(&mut self, limits: &PartLimits, step: usize) {
        let before = self.own_space_before;
        let next_top = self.fragment_top_at(limits, step + 1);
        if let Some(mut fragment) = self.fragment.take() {
            self.finish_fragment_part(&mut fragment);
            self.fragment = Some(fragment);
        }
        self.move_to_part(next_top, before, limits, step + 1);
    }

    /// Ends the part of the cell `holder` that is being filled, between two rows of a table in
    /// the cell or inside one, as [`Self::carry_line_with_notes`] ends it at a line. The part
    /// takes the records that the rows of the table gave it ([`Fragment::give_row_records`]) and
    /// the records placed since.
    pub(super) fn end_part(&mut self, holder: &mut Fragment) {
        let limits = holder.limits.clone();
        let next_step = holder.step() + 1;
        let next_top = self.fragment_top_at(&limits, next_step);
        self.finish_fragment_part(holder);
        self.move_to_part(next_top, Length::ZERO, &limits, next_step);
    }

    /// The page and the column of part `step` of a cell of a row that splits whose parts end
    /// and start at `limits`: its later parts fill the columns and the pages after the one
    /// where the row starts, one each.
    fn part_area(&self, limits: &PartLimits, step: usize) -> (usize, usize) {
        let ncols = self.columns.len().max(1);
        let total = self.column_index + limits.base_step + step;
        (self.output.pages.len() + total / ncols, total % ncols)
    }

    /// The page and the column of the part of the cell `holder` that is being filled.
    pub(super) fn holder_area(&self, holder: &Fragment) -> (usize, usize) {
        self.part_area(&holder.limits, holder.step())
    }

    /// The page and the column that the layout fills: those of the part that it fills of the
    /// cell of a row that splits, or else the current ones.
    pub(super) fn filled_area(&self) -> (usize, usize) {
        match self.fragment.as_ref() {
            Some(fragment) => self.holder_area(fragment),
            None => (self.output.pages.len(), self.column_index),
        }
    }

    /// The top of the content of the cell's part that the layout fills now, once a line of a
    /// cell of a row that splits went on to a later part; none before.
    pub(in crate::layout) fn part_top(&self) -> Option<Length> {
        let fragment = self.fragment.as_ref()?;
        let step = fragment.step();
        (step > 0).then(|| self.fragment_top_at(&fragment.limits, step))
    }

    /// Places a line inside a splitting cell's fragment, keeping its footnotes on the part
    /// where the line lands and splitting the last footnote when part of it fits.
    pub(in crate::layout) fn carry_line_with_notes(
        &mut self,
        line: &Line,
        size: &LineBox,
        after: Length,
        defer_first: bool,
    ) {
        let Some((step, limits, note_split, kept)) = self
            .fragment
            .as_ref()
            .map(|f| (f.step(), f.limits.clone(), f.note_split, f.kept))
        else {
            return;
        };
        let cur_limit = self.fragment_limit_at(&limits, step);
        let can_leave = self.fragment_can_leave(&limits, step, note_split, kept);
        if note_split && can_leave {
            self.advance_and_add_fragment_notes(line, size, after, &limits, step);
            return;
        }
        let line_bottom = self.y + size.height + after;
        let (notes, room) = self.new_notes(line);
        let slack = self.note_trailing_slack(&notes);
        let defer = step == 0 && limits.defer_first_notes;
        let fit_bottom = if defer {
            line_bottom
        } else {
            line_bottom + room - slack
        };
        let fits_cap = limits.cap_for(step).is_none_or(|cap| line_bottom <= cap);
        if fits_cap && fit_bottom <= cur_limit {
            self.keep_fragment_line(step, notes, (room, slack, size.height, line_bottom));
            return;
        }
        if fits_cap
            && !defer
            && self.try_split_fragment_note(
                (step, cur_limit),
                (&notes, room),
                (line_bottom, size),
                defer_first,
            )
        {
            return;
        }
        if !can_leave {
            self.keep_fragment_line(step, notes, (room, slack, size.height, line_bottom));
            return;
        }
        if fits_cap && !defer && !notes.is_empty() {
            self.maybe_record_legacy_fn_overflow(&limits, step, line_bottom);
        }
        self.advance_and_add_fragment_notes(line, size, after, &limits, step);
    }

    /// Whether a line on part `step` may move to the next part instead of staying on this part.
    fn fragment_can_leave(
        &self,
        limits: &PartLimits,
        step: usize,
        note_split: bool,
        kept: usize,
    ) -> bool {
        if step == 0 {
            !(limits.keep_first_line && kept == 0)
        } else {
            note_split || self.y > self.fragment_top_at(limits, step)
        }
    }

    /// Records a legacy (`mode < 15`) footnote overflow when a line with footnotes overflows its
    /// part with footnotes yet its own bottom fits above the raw page bottom.
    fn maybe_record_legacy_fn_overflow(
        &mut self,
        limits: &PartLimits,
        step: usize,
        line_bottom: Length,
    ) {
        if self.uses_modern_floating_layout() {
            return;
        }
        if line_bottom <= self.fragment_raw_limit_at(limits, step)
            && let Some(fragment) = self.fragment.as_mut()
        {
            fragment.record_fn_overflow(step, self.y);
        }
    }

    /// Records a line that fits on the current fragment part together with its footnotes.
    fn keep_fragment_line(
        &mut self,
        step: usize,
        notes: Vec<NoteNumber>,
        (room, slack, height, line_bottom): (Length, Length, Length, Length),
    ) {
        if let Some(fragment) = self.fragment.as_mut() {
            if step == 0 {
                fragment.kept += 1;
            }
            if !notes.is_empty() {
                fragment.record_note_floor(step, line_bottom);
            }
        }
        self.add_notes(notes, room);
        self.record_note_slack(self.y + height, slack);
    }

    /// Attempts to keep a line on the current fragment part by splitting its last footnote.
    fn try_split_fragment_note(
        &mut self,
        (step, cur_limit): (usize, Length),
        (notes, room): (&[NoteNumber], Length),
        (line_bottom, size): (Length, &LineBox),
        defer_first: bool,
    ) -> bool {
        if room <= Length::ZERO || line_bottom > cur_limit {
            return false;
        }
        let Some((with_part, part)) =
            self.split_part_for_limit(notes, line_bottom, cur_limit, defer_first)
        else {
            return false;
        };
        if let Some(fragment) = self.fragment.as_mut() {
            if step == 0 {
                fragment.kept += 1;
            }
            fragment.note_split = true;
            if fragment.fn_split_bottom.is_none() {
                fragment.fn_split_bottom = Some((step, line_bottom));
            }
            fragment.record_note_floor(step, line_bottom);
        }
        self.keep_part(part);
        self.add_notes(notes.to_vec(), with_part);
        self.record_note_slack(self.y + size.height, part.slack);
        true
    }

    /// Moves a fragment line to the next part and attaches its footnotes on that new part
    /// (splitting the last footnote there if it still overflows a fresh page).
    fn advance_and_add_fragment_notes(
        &mut self,
        line: &Line,
        size: &LineBox,
        after: Length,
        limits: &PartLimits,
        step: usize,
    ) {
        self.advance_fragment_part(limits, step);
        let (notes, room) = self.new_notes(line);
        let new_limit = self.fragment_limit_at(limits, step + 1);
        let line_bottom = self.y + size.height + after;
        let slack = self.note_trailing_slack(&notes);
        if line_bottom + room - slack > new_limit
            && self.try_split_fragment_note(
                (step + 1, new_limit),
                (&notes, room),
                (line_bottom, size),
                false,
            )
        {
            return;
        }
        if !notes.is_empty()
            && let Some(fragment) = self.fragment.as_mut()
        {
            fragment.record_note_floor(step + 1, line_bottom);
        }
        self.add_notes(notes, room);
        self.record_note_slack(self.y + size.height, slack);
    }

    /// Moves the cursor to `top`, the text top of a cell's part on a later page in a row that
    /// splits, and then down by `before`, the space before of the line that starts the part.
    /// That text top, a length of whole twips from the page's top, starts the cursor's twips
    /// rest, as the text top of a cell that carries no rest does. The bands and the boxes of the
    /// page that the cell leaves keep no line of the part out, while an inline table cell picks
    /// up the continuation page's own outer wrap bands overlapping its horizontal span.
    fn move_to_part(&mut self, top: Length, before: Length, limits: &PartLimits, next_step: usize) {
        self.bands.clear();
        self.squares.clear();
        // The bottoms that the content of the part before reached down to lie on its own page.
        self.cell_floor = self.cell_floor.map(|_| CellFloor::Clear);
        if let Some((left, right)) = limits.band_span {
            let (page, column) = self.part_area(limits, next_step);
            let orig_left = self
                .columns
                .get(self.column_index)
                .map_or(Length::ZERO, |c| c.0);
            let next_left = self.columns.get(column).map_or(orig_left, |c| c.0);
            let shift = next_left - orig_left;
            let (bands, _) = self.wraps_for_page(page);
            self.bands.extend(
                bands
                    .into_iter()
                    .filter(|b| b.right > left + shift && b.left < right + shift),
            );
        }
        self.move_to(top);
        // quirk: TwipLengthUnit::Nearest4096ths (src/quirks.rs)
        self.start_twips(top);
        self.y += before;
    }
}

/// The rests `rests` at the bottom of a cell's content, carried down its bottom margin
/// `margin`; none where the margin is not whole twips.
fn below_margin(device: &Device, rests: RowRests, margin: Length) -> Option<RowRests> {
    Some(RowRests {
        at: rests.at + margin,
        twips: rests.twips + twips_rest(device, margin)?,
        height: rests.height,
    })
}

/// The rests at `end`, the end of a part of a row that splits, from the bottoms of its cells'
/// parts there, each with its rests where they are known (`ends`), as a row whose content sets
/// its end takes them: the twips rest of a cell whose part ends there, and the largest height
/// rest of those. None where no such cell's rests are known.
fn part_end_rests(
    ends: impl Iterator<Item = (Length, Option<RowRests>)> + Clone,
    end: Length,
) -> Option<RowRests> {
    let known = ends
        .filter_map(|(_, rests)| rests)
        .filter(|rests| rests.at == end);
    let height = known.clone().map(|rests| rests.height).max()?;
    known.map(|rests| RowRests { height, ..rests }).next()
}

/// The placed part of `limits` for part `step`, the first placed part being that of step 1.
fn placed_part(limits: &PartLimits, step: usize) -> Option<&PlacedPart> {
    step.checked_sub(1)
        .and_then(|index| limits.placed.get(index))
}

/// Whether a row splits with its cells as `cells` lay them out: some line goes on on the next
/// page, and each cell that goes on there keeps a line on this page. A row moves whole when
/// one of its cells that goes on on the next page keeps nothing on this page. A row splits
/// also when only lines that draw nothing, such as empty paragraphs, go on on the next page.
pub(super) fn keeps_lines(cells: &[SplitCell]) -> bool {
    cells.iter().any(|cell| cell.continues) && cells.iter().all(|cell| cell.keeps)
}

/// Computes the next tighter per-part line-bottom cap `(step, cap)` from legacy (`mode < 15`)
/// footnote overflows or sibling-column footnote splits across `cells`, clamped so an overflow
/// cap never cuts above a line that already committed a footnote on that part.
fn next_legacy_fn_cap(cells: &[SplitCell], caps: &[(usize, Length)]) -> Option<(usize, Length)> {
    if let Some(cap) = next_note_split_cap(cells, caps) {
        return Some(cap);
    }
    let step = cells
        .iter()
        .filter_map(|cell| cell.fn_overflow.map(|(step, _)| step))
        .min()?;
    let min_top = cells
        .iter()
        .filter_map(|cell| cell.fn_overflow.filter(|&(s, _)| s == step).map(|(_, y)| y))
        .min()?;
    let max_floor = cells
        .iter()
        .flat_map(|cell| &cell.fn_note_floors)
        .filter(|&&(s, _)| s == step)
        .map(|&(_, y)| y)
        .max()
        .unwrap_or(Length::ZERO);
    let new_cap = (min_top - Length::from_units(Length::UNITS_PER_TWIP)).max(max_floor);
    let existing = caps.iter().find_map(|&(s, cap)| (s == step).then_some(cap));
    (new_cap <= min_top && existing.is_none_or(|old| new_cap < old)).then_some((step, new_cap))
}

/// Computes a tighter per-part line-bottom cap when one cell splits or defers a footnote on a
/// part while a sibling cell extends below that line on the same part.
fn next_note_split_cap(cells: &[SplitCell], caps: &[(usize, Length)]) -> Option<(usize, Length)> {
    let step = cells
        .iter()
        .filter_map(|cell| cell.fn_split_bottom.map(|(step, _)| step))
        .min()?;
    let split_y = cells
        .iter()
        .filter_map(|cell| {
            cell.fn_split_bottom
                .filter(|&(s, _)| s == step)
                .map(|(_, y)| y)
        })
        .min()?;
    let extends = cells.iter().any(|cell| {
        let end = match step {
            0 => cell.end,
            1 => cell.next_end,
            n => cell.later.get(n - 2).map_or(Length::ZERO, |p| p.bottom),
        };
        end > split_y
    });
    let existing = caps.iter().find_map(|&(s, cap)| (s == step).then_some(cap));
    (extends && existing.is_none_or(|old| split_y < old)).then_some((step, split_y))
}

/// The part of a cell of a row that splits that continues `open`, a region whose content goes
/// on on the next page: that content goes to `carried`, below `next`. On this page the cell
/// reaches down to the region's content.
fn region_part(slot: &Slot, open: &Open, next: Length, carried: &mut Vec<Item>) -> SplitCell {
    let close_margin = if slot.merged_below {
        Length::ZERO
    } else {
        slot.margins.bottom
    };
    let Some(part) = &open.carried else {
        return SplitCell {
            end: open.bottom + close_margin,
            rests: None,
            next_end: next + slot.margins.top + slot.margins.bottom,
            next_rests: None,
            keeps: true,
            continues: false,
            page_part: None,
            next_notes: PageNotes::default(),
            later: Vec::new(),
            next_records: PartRecords::default(),
            fn_overflow: None,
            fn_split_bottom: None,
            fn_note_floors: Vec::new(),
        };
    };
    carried_cell((close_margin, open.bottom), (part, next), carried)
}

/// The cell of a row that splits whose merged region's content goes on with `part` below
/// `next` on the next page: the cell's part on this page ends at `end`, the items for the next
/// page go to `carried`, and each part of the cell ends `close_margin` below its content.
pub(super) fn carried_cell(
    (close_margin, end): (Length, Length),
    (part, next): (&Carried, Length),
    carried: &mut Vec<Item>,
) -> SplitCell {
    let dy = next - part.base;
    let mut items = part.items.clone();
    move_items(&mut items, dy);
    carried.extend(items);
    // The parts for the pages after the next stand at their places there, and end with the
    // bottom margin of the region's last cell.
    let later = (part.later.iter())
        .map(|later| Part {
            bottom: later.bottom + close_margin,
            rests: None,
            ..later.clone()
        })
        .collect();
    SplitCell {
        end,
        rests: None,
        next_end: part.bottom + dy + close_margin,
        next_rests: None,
        keeps: true,
        continues: true,
        page_part: None,
        next_notes: part.notes.clone(),
        later,
        next_records: part.records.clone(),
        fn_overflow: None,
        fn_split_bottom: None,
        fn_note_floors: Vec::new(),
    }
}

/// The entries of the carried content of a cell of a row that split, on the next page, after
/// the fills entry of a region that it starts or goes on with.
type Placed = (Option<FillsEntry>, Range<usize>);

/// The regions that are open below a row that split, on the next page, whose content starts
/// at `next` and whose carried items are the entries of `placed` there, each after the
/// fills entry of a region: those that start in the row or go on through it, each with the
/// bottom of its content on the next page, the entries of that content and its fills
/// entry.
fn next_regions(
    merges: &Merges,
    (slots, cells, placed): (&[Slot], &[SplitCell], &[Placed]),
    next: Length,
) -> Vec<Open> {
    slots
        .iter()
        .zip(cells)
        .zip(placed)
        .filter(|((slot, _), _)| slot.merged_below && flows(slot, merges))
        .map(|((slot, cell), (fills, range))| {
            let align = merges
                .open
                .iter()
                .find(|open| slot.merged_above() && open.first == slot.first)
                .map_or(slot.align(), |open| open.align);
            let bottom = if cell.continues { cell.next_end } else { next };
            Open {
                first: slot.first,
                bottom,
                align_bottom: bottom,
                items: range.clone(),
                fills: *fills,
                align,
                carried: None,
                // The parts of a row that splits show uncut.
                clip: None,
                turned: None,
                start: None,
                diagonal: None,
            }
        })
        .collect()
}

/// Whether the content of the region that `slot` starts or goes on with flows on over a page
/// break: a region of upright text. The regions open above a row that splits are all such
/// regions.
fn flows(slot: &Slot, merges: &Merges) -> bool {
    if slot.merged_above() {
        merges.open.iter().any(|open| open.first == slot.first)
    } else {
        slot.upright()
    }
}
