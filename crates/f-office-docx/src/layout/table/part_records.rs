//! The line records of a part of a cell of a row that splits. The records of a part stand
//! together unless a table in the cell has a row that splits over the cell's parts: that row's
//! cells keep their records one cell after the other, as the cells of a row of the body do, so
//! the records of each of the cell's parts lie in a range for each such cell.

use std::ops::Range;

use crate::layout::PlacedLine;

/// The line records of a part of a cell of a row that splits ([`super::split::Part`]): ranges
/// of record indices in the order of the records, where ranges that meet join into one. A part
/// without records keeps the place where its records would stand, as one empty range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PartRecords {
    /// Never empty: the ranges, or one empty range at the place of the records.
    ranges: Vec<Range<usize>>,
}

impl Default for PartRecords {
    fn default() -> Self {
        Self::from(0..0)
    }
}

impl From<Range<usize>> for PartRecords {
    fn from(range: Range<usize>) -> Self {
        Self {
            ranges: vec![range],
        }
    }
}

impl PartRecords {
    /// Adds the records of `range`, which stand after those of `self`. A range without records
    /// adds nothing; the first range with records takes the place of a place without them.
    pub(super) fn add(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        match self.ranges.last_mut() {
            Some(last) if last.start >= last.end => *last = range,
            Some(last) if last.end == range.start => last.end = range.end,
            _ => self.ranges.push(range),
        }
    }

    /// Adds the records of `other`, which stand after those of `self`.
    pub(super) fn append(&mut self, other: Self) {
        for range in other.ranges {
            self.add(range);
        }
    }

    /// Whether the record `record` is one of the records.
    pub(super) fn contains(&self, record: usize) -> bool {
        self.ranges.iter().any(|range| range.contains(&record))
    }

    /// The ranges of the records, in their order.
    pub(super) fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.ranges.iter().cloned()
    }

    /// The range from the first record to the end of the last, which holds every record of it
    /// and no other where the records stand together, as those of a merged cell's content do.
    pub(super) fn span(&self) -> Range<usize> {
        let start = self.ranges.first().map_or(0, |range| range.start);
        let end = self.ranges.last().map_or(start, |range| range.end);
        start..end
    }

    /// Copies of the lines of the records among `placed`.
    pub(super) fn lines(&self, placed: &[PlacedLine]) -> Vec<PlacedLine> {
        self.ranges
            .iter()
            .filter_map(|range| placed.get(range.clone()))
            .flatten()
            .cloned()
            .collect()
    }

    /// Moves the records from the record `from` on to start at `to` instead, after the records
    /// before `from` changed in number: a range that starts or ends at or after `from` moves
    /// that end.
    pub(super) fn shift(&mut self, from: usize, to: usize) {
        for range in &mut self.ranges {
            if range.start >= from {
                range.start = range.start - from + to;
            }
            if range.end >= from {
                range.end = range.end - from + to;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PartRecords;

    #[test]
    fn joins_the_ranges_that_meet_and_keeps_the_others_apart() {
        let mut records = PartRecords::from(3..5);
        records.add(5..7);
        records.add(9..9);
        records.add(10..12);
        assert_eq!(records.ranges().collect::<Vec<_>>(), [3..7, 10..12]);
        assert!(records.contains(6) && !records.contains(8) && records.contains(11));
        assert_eq!(records.span(), 3..12);
    }

    #[test]
    fn keeps_the_place_of_a_part_without_records_until_it_gets_some() {
        let mut records = PartRecords::from(4..4);
        assert_eq!(records.span(), 4..4);
        records.append(PartRecords::from(6..8));
        assert_eq!(records, PartRecords::from(6..8));
    }

    #[test]
    fn moves_the_ranges_from_a_record_on() {
        let mut records = PartRecords::from(1..3);
        records.add(5..8);
        records.shift(4, 10);
        assert_eq!(records.ranges().collect::<Vec<_>>(), [1..3, 11..14]);
    }
}
