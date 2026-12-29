//! The slots of the tables that a layout keeps for its glyphs, such as the borders of their runs
//! and their languages: each slot counted from 1 in two bytes, so that a glyph that names one,
//! or none, stays small.

use std::num::NonZeroU16;

/// The place of an entry in a table of the layout that a glyph names, counted from 1 in two
/// bytes: a table counts at most 65,535 entries, and an `Option` of a slot takes no more room
/// than the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct TableSlot(NonZeroU16);

impl TableSlot {
    /// The slot of the entry at the place `index`, counted from 0; none past the last slot that
    /// two bytes count.
    pub(crate) fn of(index: usize) -> Option<Self> {
        let number = u16::try_from(index.checked_add(1)?).ok()?;
        NonZeroU16::new(number).map(Self)
    }

    /// The place of the entry, counted from 0.
    pub(crate) const fn index(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::TableSlot;

    #[test]
    fn counts_the_places_of_two_bytes_and_none_past_them() {
        assert_eq!(TableSlot::of(0).map(TableSlot::index), Some(0));
        assert_eq!(TableSlot::of(65_534).map(TableSlot::index), Some(65_534));
        assert_eq!(TableSlot::of(65_535), None);
        assert_eq!(TableSlot::of(usize::MAX), None);
    }
}
