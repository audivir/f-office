//! The item places of a finished page: where the items that no cell group holds stand among
//! the page's items, once the items of each cell with a clip went into groups under it.

use std::ops::Range;

use crate::item_sources::ItemSource;

/// A stretch of places among the flat items of a page, each outside every cell group, whose items
/// between them joined the finished page one by one, and how many items fewer the finished
/// page holds before each of them than the flat items do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stretch {
    /// The first place of the stretch.
    first: usize,
    /// The last place of the stretch, which may be the place after the last item.
    last: usize,
    /// How many items fewer the finished page holds before each place of the stretch.
    fewer: usize,
}

/// The items of the finished page that the walk made of the items of one cell, which hold each
/// of them and no other item: the cell's flat items and the places of the finished page's items
/// that hold them, the groups under the cell's clip and the items of the cell that stand alone
/// between them, such as an inline picture under a clip of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CellGroup {
    items: Range<usize>,
    finished: Range<usize>,
}

/// **Item places**: the places among the flat items of a page's entries, the fills of a fills
/// entry each at its own place, that lie outside every cell group, each with how many items
/// fewer the finished page holds before it, where the items of each cell before it went into
/// groups. A place outside every cell group is one at which the walk that makes the cells'
/// groups has no cell with a text/fill clip open; a cell of a table with cell spacing has no
/// such clip, and its items join the page one by one. Flat items stand at their finished places
/// when the walk took each of them alone, outside every cell group, between two places of one
/// stretch. They also give the places of the
/// items that the walk made of each cell's items, its groups and the items of it that stand alone
/// between them, when they hold each of the cell's items and no other item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct ItemPlaces {
    stretches: Vec<Stretch>,
    cells: Vec<CellGroup>,
}

impl ItemPlaces {
    /// Notes that the place `at` lies outside every cell group, with `before` items of the
    /// finished page before it, and whether the item before it joined the finished page alone,
    /// outside every cell group (`alone`). The places come in their order.
    pub(in crate::layout) fn note(&mut self, at: usize, before: usize, alone: bool) {
        let Some(fewer) = at.checked_sub(before) else {
            return;
        };
        match self.stretches.last_mut() {
            Some(last) if alone && last.last + 1 == at && last.fewer == fewer => last.last = at,
            _ => self.stretches.push(Stretch {
                first: at,
                last: at,
                fewer,
            }),
        }
    }

    /// Notes that the flat items `items` of one cell, and no others, went into the items at the
    /// places `finished` among the finished page's items. The cells come in their order.
    pub(in crate::layout) fn note_cell(&mut self, items: Range<usize>, finished: Range<usize>) {
        self.cells.push(CellGroup { items, finished });
    }

    /// The places counted from the place `start` on, which becomes the first: the places of
    /// the page's own fills, which come before its entries, drop out.
    pub(in crate::layout) fn counted_from(mut self, start: usize) -> Self {
        self.stretches.retain_mut(|stretch| {
            if stretch.last < start {
                return false;
            }
            stretch.first = stretch.first.max(start) - start;
            stretch.last -= start;
            true
        });
        self.cells.retain_mut(|cell| {
            let (Some(first), Some(end), Some(finished_first), Some(finished_end)) = (
                cell.items.start.checked_sub(start),
                cell.items.end.checked_sub(start),
                cell.finished.start.checked_sub(start),
                cell.finished.end.checked_sub(start),
            ) else {
                return false;
            };
            *cell = CellGroup {
                items: first..end,
                finished: finished_first..finished_end,
            };
            true
        });
        self
    }

    /// The item source of each of the `count` items of the finished page, from the item
    /// sources `flat` of the flat items: an item that the walk took alone, outside every cell
    /// group, takes its flat item's source; the items that the walk made of one cell's items
    /// take the source of the cell as a whole ([`ItemSource::of_group`]); and an item that the
    /// places do not name, such as a drawing in front of the text or the group of a cell one of
    /// whose items went in front of the text, takes [`ItemSource::Other`]. The places are those
    /// before [`Self::counted_from`].
    pub(in crate::layout) fn sources(&self, flat: &[ItemSource], count: usize) -> Vec<ItemSource> {
        let mut sources = vec![ItemSource::Other; count];
        for stretch in &self.stretches {
            let finished = stretch.first - stretch.fewer..stretch.last - stretch.fewer;
            let taken = sources.get_mut(finished).into_iter().flatten();
            for (source, flat) in taken.zip(flat.get(stretch.first..).unwrap_or_default()) {
                *source = *flat;
            }
        }
        for cell in &self.cells {
            let group = flat
                .get(cell.items.clone())
                .map_or(ItemSource::Other, ItemSource::of_group);
            for source in sources.get_mut(cell.finished.clone()).into_iter().flatten() {
                *source = group;
            }
        }
        sources
    }

    /// The places among the finished page's items of the items that the walk made of the flat
    /// items `items`, each of the items of one cell and no others; `None` when no such items
    /// hold them.
    pub(in crate::layout) fn cell_places(&self, items: &Range<usize>) -> Option<Range<usize>> {
        let at = self
            .cells
            .partition_point(|cell| cell.items.start < items.start);
        self.cells
            .get(at)
            .filter(|cell| cell.items == *items)
            .map(|cell| cell.finished.clone())
    }

    /// The range among the finished page's items of the flat items `range`, when each of its
    /// places and its end lie in one stretch outside every cell group; `None` when a cell's
    /// group holds any.
    pub(in crate::layout) fn finished(&self, range: Range<usize>) -> Option<Range<usize>> {
        let at = self
            .stretches
            .partition_point(|stretch| stretch.last < range.start);
        let stretch = self.stretches.get(at)?;
        (stretch.first <= range.start && range.end <= stretch.last)
            .then(|| range.start - stretch.fewer..range.end - stretch.fewer)
    }
}

/// Where the items of the body entries of a finished page stand among its items before its
/// header and footer join them: after the page's drawings behind the text and its own fills,
/// which `prefix` counts, at their **item places**.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct BodyPlaces {
    prefix: usize,
    items: ItemPlaces,
}

impl BodyPlaces {
    /// The places of a page whose body items come after `prefix` items, at `items`.
    pub(in crate::layout) const fn new(prefix: usize, items: ItemPlaces) -> Self {
        Self { prefix, items }
    }

    /// The range among the finished page's items, before its header's, of the flat items
    /// `range` of its body entries; `None` when a cell's group holds any of them.
    pub(in crate::layout) fn range(&self, range: Range<usize>) -> Option<Range<usize>> {
        let finished = self.items.finished(range)?;
        Some(finished.start + self.prefix..finished.end + self.prefix)
    }

    /// The places among the finished page's items, before its header's, of the items that hold
    /// the flat items `items` of its body entries, each of the items of one cell and no others.
    pub(in crate::layout) fn cell_places(&self, items: &Range<usize>) -> Option<Range<usize>> {
        let finished = self.items.cell_places(items)?;
        Some(finished.start + self.prefix..finished.end + self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::{BodyPlaces, ItemPlaces};

    /// The places of a page of two items, a cell of three and two items: the cell's group
    /// stands for its three items.
    fn around_a_cell() -> ItemPlaces {
        let mut places = ItemPlaces::default();
        let notes = [
            (0, 0, false),
            (1, 1, true),
            (2, 2, true),
            (5, 3, false),
            (6, 4, true),
            (7, 5, true),
        ];
        for (at, before, alone) in notes {
            places.note(at, before, alone);
        }
        places
    }

    #[test]
    fn the_item_of_a_cell_of_one_item_has_no_place() {
        // A cell of one item at 1: its group takes its item's place, and no item before the
        // place after it joined the page alone.
        let mut places = ItemPlaces::default();
        for (at, before, alone) in [(0, 0, false), (1, 1, true), (2, 2, false), (3, 3, true)] {
            places.note(at, before, alone);
        }
        assert_eq!(places.finished(0..1), Some(0..1));
        assert_eq!(places.finished(1..2), None);
        assert_eq!(places.finished(2..3), Some(2..3));
        assert_eq!(places.finished(2..2), Some(2..2));
    }

    #[test]
    fn items_after_a_cell_stand_after_its_group() {
        let places = around_a_cell();
        assert_eq!(places.finished(0..2), Some(0..2));
        assert_eq!(places.finished(5..7), Some(3..5));
        assert_eq!(places.finished(7..7), Some(5..5));
    }

    #[test]
    fn items_that_a_cell_holds_have_no_place() {
        let places = around_a_cell();
        assert_eq!(places.finished(1..3), None);
        assert_eq!(places.finished(3..4), None);
        assert_eq!(places.finished(1..6), None);
    }

    #[test]
    fn the_group_of_a_cell_counted_after_the_page_fills_keeps_its_place() {
        let mut places = around_a_cell();
        places.note_cell(2..5, 2..3);
        assert_eq!(places.cell_places(&(2..5)), Some(2..3));
        assert_eq!(places.cell_places(&(2..4)), None);
        let body = BodyPlaces::new(3, places.counted_from(1));
        assert_eq!(body.cell_places(&(1..4)), Some(4..5));
        assert_eq!(body.cell_places(&(2..5)), None);
    }

    #[test]
    fn places_counted_after_the_page_fills_keep_their_finished_places() {
        let places = around_a_cell().counted_from(1);
        assert_eq!(places.finished(0..1), Some(0..1));
        assert_eq!(places.finished(4..6), Some(2..4));
        let body = BodyPlaces::new(3, places);
        assert_eq!(body.range(4..6), Some(5..7));
        assert_eq!(body.range(1..2), None);
    }
}
