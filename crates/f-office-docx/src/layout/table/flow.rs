//! The content of a merged region page by page, on a target whose content of a merged cell goes
//! on page by page (`decisions::merged_content_pages`). On each page the content is cut at the
//! bottom of the region's rows there: at the page's foot while the region's rows go on, at the
//! bottom of the page's last row of the region where the next row moves whole to the next page,
//! and at the limits of the row that ends the region where that row splits. The layout lays the
//! content out again from its start each time its cut on a page changes, with its parts on the
//! pages before as they stand there, so that the lines stay as they are laid out once. A table
//! in a cell of a row that splits does the same over the parts of the cell; there each part takes
//! the records placed while the layout fills it, so a part's records come with its layout when it
//! is placed.

use std::ops::Range;

use f_office_paint::Item;
use f_office_units::Length;

use super::merges::{Carried, LaterPart, Merges, RegionStart};
use super::part_records::PartRecords;
use super::split::{NO_LIMIT, Part, PartLimits, PlacedPart, SplitCell, carried_cell};
use super::{Shape, Slot, move_items_by};
use crate::layout::notes::PageNotes;
use crate::layout::{Layout, PlacedLine, decisions};

/// What follows the fixed parts of a merged region's content laid out again.
#[derive(Clone, Copy)]
pub(super) enum Rest<'a> {
    /// One part below this top of the next page, with no limit, which waits for its page.
    NextPage(Length),
    /// The parts of the row that splits and ends the region, with the limits of its cells.
    Split(&'a PartLimits),
}

/// A part of a merged region's content laid out again: its items, the records of its lines,
/// and the bottom of its content, without the cell's bottom margin.
struct LaidPart {
    items: Vec<Item>,
    records: Vec<PlacedLine>,
    bottom: Length,
}

impl RegionStart {
    /// The limits of the content of the region's first cell `slot` laid out again: its cut on
    /// the region's first page, its parts on the pages after it so far, fixed, and `rest` after
    /// them, below the footnotes of height `notes`.
    fn flow_limits(&self, slot: &Slot, rest: Rest, notes: Length) -> PartLimits {
        let (top, bottom) = (slot.margins.top, slot.margins.bottom);
        let mut limits = match rest {
            Rest::NextPage(base) => {
                PartLimits::fixed(self.first_cut.limit, base + top, NO_LIMIT, notes)
            }
            Rest::Split(row) => PartLimits {
                // Only `NO_LIMIT` reaches the bound, and it stays there.
                later_limit: row.later_limit.saturating_sub(bottom),
                top_inset: row.top_inset.map(|inset| inset + top),
                bottom_inset: row.bottom_inset + bottom,
                base_step: row.base_step,
                wrap_tops: row.wrap_tops,
                band_span: (!slot.floating).then_some((slot.left, slot.right)),
                headed_area: row.headed_area,
                ..PartLimits::fixed(self.first_cut.limit, row.next_top + top, NO_LIMIT, notes)
            },
        };
        limits.keep_first_line = self.first_cut.keeps_first;
        limits.placed = (self.later.iter())
            .map(|part| PlacedPart {
                top: part.top,
                limit: part.limit,
            })
            .collect();
        limits
    }
}

impl Layout<'_> {
    /// The lowest bottom of a line on the page, or in the part of the cell that holds the
    /// table, that the rows of `merges` fill now.
    fn area_limit(&self, merges: &Merges) -> Length {
        merges
            .holder
            .map_or_else(|| self.body_end(), |part| part.limit)
    }

    /// The top of the next page's body, or of the content of the next part of the cell that
    /// holds the table, below which the content that the rows of `merges` carry is laid out.
    fn next_area(&self, merges: &Merges) -> Length {
        merges
            .holder
            .map_or_else(|| self.next_area_top(), |part| part.next_top)
    }

    /// The start of the merged region `merges.open[at]` and its first cell, where the target's
    /// content of a merged cell goes on page by page and the region's content was laid out
    /// with a limit on its first page, without footnotes.
    fn flowing_region<'t>(
        &self,
        shape: &Shape<'t>,
        merges: &Merges,
        at: usize,
    ) -> Option<(RegionStart, Slot<'t>)> {
        if !decisions::merged_content_pages(&self.context.quirks) {
            return None;
        }
        let open = merges.open.get(at)?;
        let start = (open.start.clone()).filter(|start| {
            start.base.is_some() && !start.has_notes && start.laid_from.is_some()
        })?;
        let slots = shape.slots_at(start.row, self.page_edges(start.row, merges));
        let slot = slots.iter().find(|slot| slot.first == open.first)?.clone();
        Some((start, slot))
    }

    /// Lays the content of the merged region `start`, whose first cell is `slot`, out again from
    /// its start, with `rest` after its fixed parts, and gives its parts from part `from` on, the
    /// part on the region's first page being part 0 and `from` at least 1. The layout takes
    /// back all that it wrote, its items and line records among them: the parts carry their
    /// own.
    fn relaid_parts(
        &mut self,
        slot: &Slot,
        start: &RegionStart,
        (rest, from): (Rest, usize),
    ) -> Vec<LaidPart> {
        let limits = start.flow_limits(slot, rest, self.notes_height());
        let (mark, trial) = (self.row_mark(), self.output.start_trial());
        let (y, y_rest, twips) = (self.y, self.y_rest, self.twips_here());
        let (column, previous) = (self.column.clone(), self.previous.clone());
        if let Some(from) = &start.laid_from {
            self.table_twips = from.twips;
            self.numbering.restore_counters(&from.counters);
        }
        let (_, fragment) = self.fragment_content_bottom(slot, start.top, limits, false);
        let parts = fragment.into_parts();
        let last = parts.len();
        let laid = (parts.into_iter().enumerate().skip(from.saturating_sub(1)))
            .map(|(index, part)| LaidPart {
                records: part.records.lines(&self.output.placed),
                items: part.items,
                // A part before the last ends with the cell's bottom margin.
                bottom: if index + 1 < last {
                    part.bottom - slot.margins.bottom
                } else {
                    part.bottom
                },
            })
            .collect();
        self.back_to_row_mark(&mark);
        self.output.end_trial(trial, false);
        (self.y, self.y_rest, self.column, self.previous) = (y, y_rest, column, previous);
        self.set_twips(twips);
        laid
    }

    /// Puts the records of the lines of the first `kept` of `parts` in the place of `old`, the
    /// records of the same lines from the layout before, and gives each part with its items,
    /// the range of its records (empty for a part after the first `kept`) and the bottom of its
    /// content, and the range of all their records. The same lines give as many records; where
    /// they do not, the records after `old` move, and so do the ranges of `merges` that name
    /// them.
    fn placed_parts(
        &mut self,
        merges: &mut Merges,
        (old, kept): (Range<usize>, usize),
        parts: Vec<LaidPart>,
    ) -> (Vec<Part>, Range<usize>) {
        let count = self.output.placed.len();
        let old = old.start.min(count)..old.end.min(count);
        let mut records = Vec::new();
        let mut lengths = Vec::with_capacity(parts.len());
        let mut parts: Vec<(Vec<Item>, Length)> = (parts.into_iter().enumerate())
            .map(|(index, mut part)| {
                let keeps = index < kept;
                lengths.push(if keeps { part.records.len() } else { 0 });
                if keeps {
                    records.append(&mut part.records);
                }
                (part.items, part.bottom)
            })
            .collect();
        let placed = old.start..old.start + records.len();
        self.output.placed.splice(old.clone(), records);
        if placed.end != old.end {
            shift_records(merges, old.end, placed.end);
            let page = self.output.pages.len();
            self.shift_page_cell_slot_lines(page, old.end, placed.end);
        }
        let mut from = placed.start;
        let parts = (parts.drain(..).zip(lengths))
            .map(|((items, bottom), length)| {
                from += length;
                Part {
                    items,
                    records: PartRecords::from(from - length..from),
                    bottom,
                    notes: PageNotes::default(),
                    rests: None,
                }
            })
            .collect();
        (parts, placed)
    }

    /// The part of the content that the merged region `merges.open[at]` carries to this page,
    /// `carried`, whose lines move `moved` to the page, that stands on this page, and the part
    /// that goes on to the next page: where the target's content of a merged cell goes on page
    /// by page, the content is cut at the page's foot below row `index` of `shape`, the
    /// region's part on this page, and else all of it stands here.
    pub(super) fn carried_page_part(
        &mut self,
        (shape, index): (&Shape, usize),
        merges: &mut Merges,
        at: usize,
        (carried, moved): (Carried, (Length, Length)),
    ) -> (Carried, Option<Carried>) {
        let flowing = self.flowing_region(shape, merges, at);
        let Some((mut start, slot)) = flowing.filter(|_| carried.notes.is_empty()) else {
            return (carried, None);
        };
        let margin = slot.margins.bottom;
        // The lowest bottom of a line on this page, where the part lies before its move.
        let limit = self.area_limit(merges) - shape.bottom_border(index) - margin - moved.1;
        start.later.push(LaterPart {
            page: self.area_index(merges),
            top: carried.base + slot.margins.top,
            limit,
            moved,
        });
        start.records = carried.records.span();
        // In a cell's part, the part's records come with its layout again, after the records
        // so far there.
        let tail = self.output.placed.len();
        let old = match merges.holder {
            Some(_) => tail..tail,
            None if carried.bottom <= limit && carried.later.is_empty() => {
                set_start(merges, at, start);
                return (carried, None);
            }
            None => carried.records.span(),
        };
        let step = start.later.len();
        let next = self.next_area(merges);
        let parts = self.relaid_parts(&slot, &start, (Rest::NextPage(next), step));
        let kept = kept_records(merges);
        let (parts, records) = self.placed_parts(merges, (old, kept), parts);
        start.records = records;
        set_start(merges, at, start);
        let mut parts = parts.into_iter();
        let here = parts.next().unwrap_or_default();
        let rest = parts.next().map(|part| carried_from(part, next));
        // A part cut at the page's foot ends with the cell's bottom margin.
        let bottom = here.bottom + if rest.is_some() { margin } else { Length::ZERO };
        let here = Carried {
            bottom,
            base: carried.base,
            ..carried_from(here, carried.base)
        };
        (here, rest)
    }

    /// Cuts the content of the merged region `merges.open[at]` again at `top`, the bottom of
    /// the page's last row of the region, where the region's part on this page, a page after its
    /// first, runs below it and the target's content of a merged cell goes on page by page: the
    /// lines below go on to the next page. Gives whether it cut it there.
    pub(super) fn recut_page_part(
        &mut self,
        shape: &Shape,
        merges: &mut Merges,
        at: usize,
        top: Length,
    ) -> bool {
        let page = self.area_index(merges);
        let Some((mut start, slot)) = self.flowing_region(shape, merges, at) else {
            return false;
        };
        let Some(open) = merges.open.get(at) else {
            return false;
        };
        let margin = if open.carried.is_some() {
            slot.margins.bottom
        } else {
            Length::ZERO
        };
        let notes = open.carried.as_ref().is_some_and(|c| !c.notes.is_empty());
        let part = start.later.last_mut().filter(|part| part.page == page);
        let Some(part) = part.filter(|_| open.bottom - margin > top && !notes) else {
            return false;
        };
        // The cut at a row's bottom takes no bottom margin: the region goes on below.
        part.limit = top - part.moved.1;
        let moved = part.moved;
        let next = self.next_area(merges);
        let parts = self.relaid_parts(&slot, &start, (Rest::NextPage(next), start.later.len()));
        let old = (start.records.clone(), kept_records(merges));
        let (parts, records) = self.placed_parts(merges, old, parts);
        start.records = records;
        let mut parts = parts.into_iter();
        let here = parts.next().unwrap_or_default();
        let rest = parts.next().map(|part| carried_from(part, next));
        self.replace_page_part(merges, at, (here, moved));
        if let Some(open) = merges.open.get_mut(at) {
            open.carried = rest;
            open.start = Some(start);
        }
        true
    }

    /// Puts `part`, the part of the merged region `merges.open[at]` on this page laid out
    /// again, in the place of its items here, moved `moved` to the page, with the records of
    /// its lines, and gives the region its bottom there.
    fn replace_page_part(
        &mut self,
        merges: &mut Merges,
        at: usize,
        (part, moved): (Part, (Length, Length)),
    ) {
        let Some(open) = merges.open.get_mut(at) else {
            return;
        };
        self.items.clear_range(open.items.clone());
        let from = self.items.len();
        let mut items = part.items;
        move_items_by(&mut items, moved.0, moved.1);
        self.items.extend(items);
        self.carried_records(&part.records, moved);
        open.items = from..self.items.len();
        open.bottom = part.bottom + moved.1;
        open.align_bottom = open.bottom;
    }

    /// Lays out the content that the merged regions that row `index` of `shape` ends carry to
    /// the next page over the parts of the row, whose cells' limits are `limits`, where it does
    /// not fit on the next page and the target's content of a merged cell goes on page by page:
    /// the region's cell of the row then has parts on the pages after the next too.
    pub(super) fn cut_for_split(
        &mut self,
        shape: &Shape,
        index: usize,
        merges: &mut Merges,
        limits: &PartLimits,
    ) {
        if limits.later_limit == NO_LIMIT {
            return;
        }
        for at in 0..merges.open.len() {
            let ends = merges.open.get(at).is_some_and(|open| {
                (shape.slots(index).iter()).any(|slot| {
                    slot.first == open.first && slot.merged_above() && !slot.merged_below
                })
            });
            if ends {
                self.cut_region_for_split(shape, merges, at, limits);
            }
        }
    }

    /// Lays out the content that the merged region `merges.open[at]` carries over the parts of
    /// the row that splits and ends it, with `limits`, where it does not fit on the next page
    /// ([`Self::cut_for_split`]).
    fn cut_region_for_split(
        &mut self,
        shape: &Shape,
        merges: &mut Merges,
        at: usize,
        limits: &PartLimits,
    ) {
        let Some((mut start, slot)) = self.flowing_region(shape, merges, at) else {
            return;
        };
        let carried = merges.open.get(at).and_then(|open| open.carried.clone());
        let Some(carried) = carried.filter(|carried| carried.notes.is_empty()) else {
            return;
        };
        let moved = limits.next_top - carried.base;
        let limit = limits.later_limit - slot.margins.bottom;
        if carried.bottom + moved <= limit && carried.later.is_empty() {
            return;
        }
        let step = self.page_step(merges, &start);
        let parts = self.relaid_parts(&slot, &start, (Rest::Split(limits), step + 1));
        if parts.is_empty() {
            return;
        }
        let old = (carried.records.span(), usize::MAX);
        let (parts, records) = self.placed_parts(merges, old, parts);
        start.records = start.records.start..records.end;
        let mut parts = parts.into_iter();
        let next = parts.next().unwrap_or_default();
        let rest = Carried {
            later: parts.collect(),
            ..carried_from(next, limits.next_top)
        };
        if let Some(open) = merges.open.get_mut(at) {
            open.carried = Some(rest);
            open.start = Some(start);
        }
    }

    /// The index among the parts of the content of the merged region `start` of its part on
    /// the page, or in the part of the cell that holds the table, that the rows of `merges`
    /// fill now: the last of its parts so far.
    fn page_step(&self, merges: &Merges, start: &RegionStart) -> usize {
        if start.pages == self.area_index(merges) {
            0
        } else {
            start.later.len()
        }
    }

    /// The cell `slot` of a row of a table in a cell of a row that splits, the row of `shape`
    /// that ends a merged region whose content goes on, with the limits of the row's cells over
    /// its parts `limits`: the region's content laid out over those parts, as
    /// [`Self::cut_region_for_split`] lays it out over the parts of a row of the body, with its
    /// items for the next part going to `carried` and the records of its lines there and after
    /// following the records so far. None where the cell ends no such region.
    pub(super) fn carried_region_cell(
        &mut self,
        (shape, slot): (&Shape, &Slot),
        merges: &mut Merges,
        limits: &PartLimits,
        carried: &mut Vec<Item>,
    ) -> Option<SplitCell> {
        let ends = slot.merged_above() && !slot.merged_below;
        let at = (merges.open.iter())
            .position(|open| ends && open.first == slot.first && open.carried.is_some())?;
        let (start, first) = self.flowing_region(shape, merges, at)?;
        let end = merges.open.get(at)?.bottom;
        let step = self.page_step(merges, &start);
        let parts = self.relaid_parts(&first, &start, (Rest::Split(limits), step + 1));
        let tail = self.output.placed.len();
        let (parts, _) = self.placed_parts(merges, (tail..tail, usize::MAX), parts);
        let mut parts = parts.into_iter();
        let next = parts.next().unwrap_or_default();
        let part = Carried {
            later: parts.collect(),
            ..carried_from(next, limits.next_top)
        };
        let margin = slot.margins.bottom;
        Some(carried_cell(
            (margin, end),
            (&part, limits.next_top),
            carried,
        ))
    }
}

/// How many parts of a merged region's content laid out again keep the records of their lines
/// among the records: all of them on the pages of the body, where they wait in their place; in
/// a part of the cell that holds the table, only the part placed there.
fn kept_records(merges: &Merges) -> usize {
    if merges.holder.is_some() {
        1
    } else {
        usize::MAX
    }
}

/// The part `part` of a merged region's content as the content that the region carries to a
/// page, laid out below `base`, with no later parts.
fn carried_from(part: Part, base: Length) -> Carried {
    Carried {
        items: part.items,
        base,
        bottom: part.bottom,
        records: part.records,
        notes: part.notes,
        later: Vec::new(),
    }
}

/// Gives the merged region `merges.open[at]` the start `start`.
fn set_start(merges: &mut Merges, at: usize, start: RegionStart) {
    if let Some(open) = merges.open.get_mut(at) {
        open.start = Some(start);
    }
}

/// Moves the ranges of line records that `merges` names from the record `from` on to start at
/// `to` instead, after the records before `from` changed in number; a range that ends at `from`
/// ends at `to`.
pub(super) fn shift_records(merges: &mut Merges, from: usize, to: usize) {
    let shift = |range: &mut Range<usize>| {
        if range.start >= from {
            range.start = range.start - from + to;
        }
        if range.end >= from {
            range.end = range.end - from + to;
        }
    };
    for open in &mut merges.open {
        if let Some(start) = open.start.as_mut() {
            shift(&mut start.records);
        }
        if let Some(carried) = open.carried.as_mut() {
            carried.records.shift(from, to);
            for part in &mut carried.later {
                part.records.shift(from, to);
            }
        }
    }
}
