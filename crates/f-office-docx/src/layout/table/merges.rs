//! Vertically merged cells: the regions that stay open below a row.

use std::ops::Range;

use f_office_paint::{Item, Point};
use f_office_units::Length;

use super::clips::RegionClip;
use super::part_records::PartRecords;
use super::shape::Above;
use super::split::Part;
use super::{Diagonals, Shape, Slot, move_items_by};
use crate::layout::page_items::FillsEntry;
use crate::layout::{CellRests, FirstItem, Layout, TableTwips, decisions};
use crate::numbering::ListCounters;
use crate::table::VerticalAlign;

/// Diagonal borders of an open vertically merged region, drawn once the region ends on its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct OpenDiagonal {
    pub(super) diagonals: Diagonals,
    pub(super) left: Length,
    pub(super) right: Length,
    pub(super) top: Length,
}

/// A merged region that is still open below the current row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Open {
    /// The first grid column of the region.
    pub(super) first: usize,
    /// The bottom that the region needs for the content of its first cell (excluding `wp:wrapNone`
    /// drawings, which do not grow row height).
    pub(super) bottom: Length,
    /// The bottom of the region's content for vertical alignment (including `wp:wrapNone` drawings
    /// in centered or bottom-aligned cells).
    pub(super) align_bottom: Length,
    /// The places of the entries of that content on the current page.
    pub(super) items: Range<usize>,
    /// The fills entry before that content, where the fills of the region's later cells
    /// go, if it is among the page items.
    pub(super) fills: Option<FillsEntry>,
    /// The vertical alignment of the first cell.
    pub(super) align: Option<VerticalAlign>,
    /// The lines of that content that go on on the next page, when the page ends inside the
    /// region.
    pub(super) carried: Option<Carried>,
    /// The clip of the first cell, on a target that cuts what a cell draws, which the row
    /// that ends the region completes.
    pub(super) clip: Option<RegionClip>,
    /// For a first cell of turned text, which turns its text over the whole region, the index
    /// of the region's first row and that row's top below its border, from which the text is
    /// laid out once the region's bottom is known. Only the content of a region of upright
    /// text, without it, flows on over a page break.
    pub(super) turned: Option<(usize, Length)>,
    /// For a region of upright text whose content lies where it was laid out, the place of
    /// that layout, from which a target that lays the lines of a merged cell out from its
    /// aligned top lays them out again when the region ends.
    pub(super) start: Option<RegionStart>,
    /// Diagonal borders started on the region's first cell, drawn once the region ends.
    pub(super) diagonal: Option<OpenDiagonal>,
}

/// Where the content of a merged region was laid out: the region's first row, that row's top
/// with its border and below it, the grid lines on the sides of its first cell, the count of
/// the pages then, the line records of its lines from its part on the current page on, the
/// next-page top used when paginating, whether its layout added footnotes on that page, and
/// the rests that the region's first cell had there, from which its text top takes the rests
/// of its move for its alignment. With them, what a target whose content of a merged cell goes
/// on page by page (`decisions::merged_content_pages`) lays the content out again from: the
/// state that its layout started from, its cut on the region's first page, and its parts on
/// the pages after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RegionStart {
    pub(super) row: usize,
    pub(super) row_top: Length,
    pub(super) sides: (Length, Length),
    pub(super) top: Length,
    pub(super) pages: usize,
    pub(super) records: Range<usize>,
    pub(super) base: Option<Length>,
    pub(super) has_notes: bool,
    pub(super) rests: CellRests,
    pub(super) laid_from: Option<StartState>,
    pub(super) first_cut: FirstCut,
    pub(super) later: Vec<LaterPart>,
}

/// The start state of the content of a merged region's first cell: the state that its layout
/// started from, the rests of the table row ([`TableTwips`]) and the list counters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct StartState {
    pub(super) twips: TableTwips,
    pub(super) counters: ListCounters,
}

/// Where the content of a merged region is cut on the region's first page: the lowest bottom of
/// a line there, and whether the first line stays there whatever its height, as where the cut
/// is the bottom of the page's last row of the region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FirstCut {
    pub(super) limit: Length,
    pub(super) keeps_first: bool,
}

/// The part of a merged region's content on a page after the region's first page: the index of
/// that page, the top of the part's content and the lowest bottom of a line in it where the
/// layout lays the part out, and the move of its items from there to the page, across and
/// down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LaterPart {
    pub(super) page: usize,
    pub(super) top: Length,
    pub(super) limit: Length,
    pub(super) moved: (Length, Length),
}

/// Where the content of a merged region breaks as the region's first row lays it out: the
/// lowest bottom of a line of its part there, and the top that the part after it is laid out
/// below. In a table in a cell of a row that splits (`in_cell`), each part of the cell takes the
/// records placed while the layout fills it, so the records of the lines that go on leave the
/// records until their part is placed, which lays them out again; on the pages of the body,
/// they wait in their place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RegionCut {
    pub(super) limit: Length,
    pub(super) base: Length,
    pub(super) in_cell: bool,
}

/// The part of the cell of a row that splits that the rows of a table in the cell fill: its
/// index among the cell's parts, the lowest bottom of a line in it, and the top of the content
/// of the part after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HolderPart {
    pub(super) step: usize,
    pub(super) limit: Length,
    pub(super) next_top: Length,
}

/// The part of a merged region's content that goes on on the next page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Carried {
    /// The items, placed below `base`.
    pub(super) items: Vec<Item>,
    /// The top that the items were placed below: the top of the next page or column, without
    /// its header rows and the top border of the row that starts it.
    pub(super) base: Length,
    /// The bottom of the content below `base`, with the bottom margin of the cell.
    pub(super) bottom: Length,
    /// The records of the lines that the first cell placed, of which those of the carried
    /// lines wait for their page. They stand together after the records of the region's part
    /// on the page before.
    pub(super) records: PartRecords,
    /// Footnotes referenced by the carried part of the region.
    pub(super) notes: crate::layout::notes::PageNotes,
    /// The parts of the content for the pages after the next one, each at its place there with
    /// the bottom of its content, where the row that splits and ends the region gave them on a
    /// target whose content of a merged cell goes on page by page.
    pub(super) later: Vec<Part>,
}

/// The merged regions that are open, the left edge and bottom of each vertical line of the
/// row above, which the next row's lines may continue, and whether the table breaks across
/// pages, so that the content of a region can go on on the next page.
#[derive(Debug, Default)]
pub(super) struct Merges {
    pub(super) open: Vec<Open>,
    pub(super) lines: Vec<Point>,
    pub(super) paginate: bool,
    /// The row that moved to a new page, below no row of its table or below the header rows
    /// that repeat there, with what stands above it, whose top border the content that open
    /// regions carry there stands below.
    pub(super) page_start: Option<(usize, Above)>,
    /// The row that starts a page that the table goes on to, with that page and the row's top
    /// there, when nothing stands above it on the page but the header rows that repeat there:
    /// the row is the first thing on its page, as a row on a page with no line is.
    pub(super) page_top_row: Option<(usize, usize, Length)>,
    /// The header rows that repeat above the row of `page_top_row`, where they may give way to
    /// a row with `w:cantSplit` whose rest does not fit below them. None where no header row
    /// repeats there, or where open regions carry content below them.
    pub(super) repeated: Option<RepeatedHeaders>,
    /// The page or column where the header rows gave way to a row with `w:cantSplit` or to its
    /// part there, with their height: the content after the table keeps that room below the
    /// table when the table ends there.
    pub(super) headers_left_out: Option<((usize, usize), Length)>,
    /// The items of the content of each region that the last row laid out ended, with how far
    /// that content moved down for its alignment, so that the trial of a row that does not fit
    /// can move it back.
    pub(super) aligned: Vec<(Range<usize>, Length)>,
    /// The regions of turned text that a page break ends, whose text is laid out over their
    /// part on the page when the page ends.
    pub(super) cut: Vec<Open>,
    /// Positive vertical offset below `column_top` preserved when row 0 of a text-anchored
    /// floating table moves whole onto the next column or page.
    pub(super) whole_overflow_offset: Length,
    /// When row 0 moved whole onto a new `(page, column)` with `whole_overflow_offset`, records
    /// that starting area and its shifted top (`column_top + whole_overflow_offset`).
    pub(super) moved_whole: Option<((usize, usize), Length)>,
    /// For a floating table of the body placed from the page or the margin, the page and the
    /// column where it starts, and how far the end of its rows' room there lies below the
    /// body's end: its first part holds the rows of its part in the flow, moved by the table's
    /// top.
    pub(super) start_shift: Option<((usize, usize), Length)>,
    /// The bottom of the table's part where it starts, when `start_shift` moved the end of that
    /// part's room and the rows went on past it, so that the wrap there ends at the part.
    pub(super) start_part_bottom: Option<Length>,
    /// Whether the rows go on past the end of the column or page where they start, or stop
    /// there for a trial that measures the table's part there.
    pub(super) first_part: FirstPart,
    /// For a table in a cell of a row that splits, the part of that cell that its rows fill
    /// now; none for a table whose rows fill pages.
    pub(super) holder: Option<HolderPart>,
}

/// The header rows that repeat at the top of a page above the row that starts it there: where
/// the layout stood before them, to go back to when they give way to the row, and their height.
pub(super) struct RepeatedHeaders {
    /// The items and records before the header rows.
    pub(super) mark: crate::layout::columns::RowMark,
    /// The place down the page above the header rows, with its rests.
    pub(super) top: (Length, i64, Option<i64>),
    /// The height of the header rows.
    pub(super) height: Length,
}

impl std::fmt::Debug for RepeatedHeaders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RepeatedHeaders")
            .field("top", &self.top)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// Whether the rows of a table go on past the end of the column or page where they start, as a
/// table's rows do, or stop there for a trial that measures the table's part there, and where
/// that part ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FirstPart {
    /// The rows go on in the next column or on the next page.
    #[default]
    GoesOn,
    /// The rows stop where their column or page ends, which they have not reached yet.
    Measured,
    /// The rows go on as in `GoesOn`, and the first stays on its page also where it has no room.
    GoesOnKeepingFirst,
    /// The rows stop as in `Measured`, below the first row at the earliest.
    MeasuredKeepingFirst,
    /// Their column or page ended at this bottom of the table's part there, with the line that
    /// closes it.
    EndsAt(Length),
}

impl FirstPart {
    /// Ends the part at `bottom` where the rows stop at the end of their first column or page,
    /// and says whether they stop.
    pub(super) fn ends_at(&mut self, bottom: Length) -> bool {
        if matches!(*self, Self::Measured | Self::MeasuredKeepingFirst) {
            *self = Self::EndsAt(bottom);
        }
        self.stopped()
    }

    /// Whether the first row stays on its page also where it has no room.
    pub(super) const fn keeps_first_row(self) -> bool {
        matches!(self, Self::GoesOnKeepingFirst | Self::MeasuredKeepingFirst)
    }

    /// Whether the rows stopped at the end of their first column or page.
    pub(super) const fn stopped(self) -> bool {
        matches!(self, Self::EndsAt(_))
    }
}

impl Merges {
    /// Ends the table's part on its column or page at `bottom`, where the column ends above a
    /// row: the bottom of the first part of a table whose start the flow shifts, and the end of
    /// a trial that measures the part. Says whether the rows stop there, for the trial.
    pub(super) fn part_ends_at(&mut self, bottom: Length) -> bool {
        if self.start_shift.is_some() && self.start_part_bottom.is_none() {
            self.start_part_bottom = Some(bottom);
        }
        self.first_part.ends_at(bottom)
    }

    /// How far the end of the rows' room in `area`, a page and a column, lies below the body's
    /// end: the start shift where the table starts.
    pub(super) fn end_shift(&self, area: (usize, usize)) -> Length {
        match self.start_shift {
            Some((start, shift)) if start == area => shift,
            _ => Length::ZERO,
        }
    }

    /// Ends the regions of turned text at a page break: no such region stays open over it, and
    /// each waits in `cut` for the end of the page.
    pub(super) fn cut_turned(&mut self) {
        let (upright, turned): (Vec<Open>, Vec<Open>) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|open| open.turned.is_none());
        self.open = upright;
        self.cut.extend(turned);
    }
}

/// What a row does with the merged regions.
#[derive(Default)]
pub(super) struct Regions {
    /// The cells, by their index in the row, that start a region, with the bottom of their
    /// content on this page.
    pub(super) started: Vec<(usize, Length)>,
    /// The regions that end in this row.
    pub(super) closed: Vec<Open>,
}

impl Merges {
    /// The height that a cell needs in its row, from the height of its own content. A cell
    /// with a merged cell below needs only the room of an empty cell, and its content goes on
    /// to the next row. The last cell of a merged region needs room for the content of the
    /// whole region.
    pub(super) fn needed(
        &mut self,
        (index, slot): (usize, &Slot),
        own: Length,
        inner: Length,
        regions: &mut Regions,
    ) -> Length {
        let empty = slot.margins.top + slot.margins.bottom;
        let open = self
            .open
            .iter()
            .position(|m| m.first == slot.first)
            .map(|i| self.open.remove(i));
        match open {
            Some(mut open) => {
                if slot.merged_below {
                    self.open.push(open);
                    empty
                } else {
                    let needed = own.max(open.bottom + slot.margins.bottom - inner);
                    open.align_bottom += slot.margins.bottom;
                    regions.closed.push(open);
                    needed
                }
            }
            None if slot.merged_below => {
                regions.started.push((index, inner + own));
                empty
            }
            None => own,
        }
    }

    /// Whether a row of `slots` ends a region whose content goes on on the next page, so
    /// that the row splits to hold the rest of it.
    pub(super) fn ends_carried(&self, slots: &[Slot]) -> bool {
        slots
            .iter()
            .filter(|slot| slot.merged_above() && !slot.merged_below)
            .any(|slot| {
                self.open
                    .iter()
                    .any(|open| open.first == slot.first && open.carried.is_some())
            })
    }
}

impl Layout<'_> {
    /// Places on this page the lines that the open regions carry on, below `base`, the top of
    /// the regions' part on this page, which row `index` of `shape` starts, shifted right by
    /// `dx` when the table moved to a new column or mirrored page, and gives each region its
    /// bottom there. On a target whose content of a merged cell goes on page by page, the lines
    /// that do not fit on this page either go on to the next ([`Self::carried_page_part`]).
    pub(super) fn place_carried(
        &mut self,
        (shape, index): (&Shape, usize),
        merges: &mut Merges,
        base: Length,
        dx: Length,
    ) {
        for at in 0..merges.open.len() {
            let fills = Some(self.items.open_fills());
            let start = self.items.len();
            let carried = merges.open.get_mut(at).and_then(|open| {
                open.fills = fills;
                open.carried.take()
            });
            let Some(carried) = carried else {
                if let Some(open) = merges.open.get_mut(at) {
                    open.bottom = base;
                    open.items = start..start;
                    if let Some(diag) = open.diagonal.as_mut() {
                        diag.left += dx;
                        diag.right += dx;
                        diag.top = self.device.snap(base);
                    }
                }
                continue;
            };
            // The region's bottom, which sets the height of its rows, keeps the exact move.
            let exact = base - carried.base;
            let dy = decisions::carried_merge_move(&self.context.quirks, &self.device, exact);
            let (here, rest) =
                self.carried_page_part((shape, index), merges, at, (carried, (dx, dy)));
            let mut items = here.items;
            move_items_by(&mut items, dx, dy);
            self.items.extend(items);
            self.carried_records(&here.records, (dx, dy));
            self.merge_page_notes(here.notes);
            if let Some(open) = merges.open.get_mut(at) {
                open.bottom = here.bottom + exact;
                open.items = start..self.items.len();
                open.carried = rest;
                if let Some(diag) = open.diagonal.as_mut() {
                    diag.left += dx;
                    diag.right += dx;
                    diag.top = self.device.snap(base);
                }
            }
        }
    }

    /// Gives the records of `records` whose lines a region carried on their place on this
    /// page, `dx` right and `dy` below the place where they were laid out.
    pub(super) fn carried_records(&mut self, records: &PartRecords, (dx, dy): (Length, Length)) {
        let page = self.output.pages.len();
        for range in records.ranges() {
            for line in self.output.placed.get_mut(range).into_iter().flatten() {
                if line.item == FirstItem::Carried {
                    line.page = page;
                    line.move_right(dx);
                    line.move_down(dy);
                }
            }
        }
    }
}
