//! Where the text of a document's body lies in UTF-16 units (**Text index**): the units before
//! each paragraph, up to the first paragraph whose content counts as other than its text. It
//! keeps the length of each paragraph that a commit did not change.

use std::collections::HashMap;

use f_office::transaction::{Affinity, BlockChange, Commit, EditPosition, NodeKey, SourceDocument};

use super::{LINE_BREAK, PARAGRAPH_END, Place, RangeError, UnsupportedRange, Utf16Range};

/// The places of the text of one version of a source.
#[derive(Clone, Debug, Default)]
pub(super) struct TextIndex {
    /// The UTF-16 units of the text of each paragraph read so far without its end, none for a
    /// paragraph whose content counts as other than its text.
    lengths: HashMap<NodeKey, Option<usize>>,
    /// Each paragraph up to the first one that does not count, with the units before it.
    paragraphs: Vec<(NodeKey, usize)>,
    /// The index in `paragraphs` of each of them.
    known: HashMap<NodeKey, usize>,
    /// The units of `paragraphs` with their ends.
    units: usize,
    /// The first paragraph that does not count, if there is one.
    stop: Option<NodeKey>,
    /// Whether the index is that of the current version.
    current: bool,
}

const NO_PLACE: RangeError = RangeError::Unsupported(UnsupportedRange::Place);

impl TextIndex {
    /// Forgets what `commit` changed. Tracked changes can join a paragraph to one that the
    /// commit does not name, so that a source with them is read again from its start.
    pub(super) fn follow(&mut self, commit: &Commit, source: &SourceDocument) {
        self.current = false;
        if source.tracks_edits() {
            self.lengths.clear();
        }
        for change in &commit.changes.blocks {
            if let BlockChange::Changed { node } | BlockChange::Removed { node } = change {
                self.lengths.remove(node);
            }
        }
    }

    /// Reads the places of the current version of `source`.
    pub(super) fn read(&mut self, source: &SourceDocument) {
        if self.current {
            return;
        }
        self.paragraphs.clear();
        self.known.clear();
        self.units = 0;
        self.stop = None;
        for paragraph in source.paragraphs() {
            let length = *self.lengths.entry(paragraph).or_insert_with(|| {
                let text = source.text(paragraph).ok()?;
                source
                    .holds_plain_text(paragraph)
                    .then(|| text.text().encode_utf16().count())
            });
            let Some(length) = length else {
                self.stop = Some(paragraph);
                break;
            };
            self.known.insert(paragraph, self.paragraphs.len());
            self.paragraphs.push((paragraph, self.units));
            self.units += length + 1;
        }
        self.current = true;
    }

    /// The units of the whole text.
    pub(super) fn units(&self, _source: &SourceDocument) -> Result<usize, RangeError> {
        if self.stop.is_some() {
            return Err(NO_PLACE);
        }
        Ok(self.units)
    }

    /// The place `units` units after the start of the text.
    pub(super) fn place(&self, units: usize, source: &SourceDocument) -> Result<Place, RangeError> {
        if units >= self.units {
            return match self.stop {
                Some(stop) if units == self.units => Ok(Place::of(start_of(stop))),
                Some(_) => Err(NO_PLACE),
                None if units == self.units => source
                    .whole()
                    .map(|whole| Place {
                        past_end: true,
                        ..Place::of(whole.end)
                    })
                    .ok_or(RangeError::OutOfRange),
                None => Err(RangeError::OutOfRange),
            };
        }
        let index = self
            .paragraphs
            .partition_point(|(_, start)| *start <= units)
            .saturating_sub(1);
        let (paragraph, start) = *self.paragraphs.get(index).ok_or(RangeError::OutOfRange)?;
        let map = source.text(paragraph).map_err(|_| RangeError::Removed)?;
        let (offset, left) = byte_of(map.text(), units - start);
        Ok(Place {
            half: left > 0,
            ..Place::of(EditPosition::new(paragraph, offset, Affinity::Before))
        })
    }

    /// The units before `place`.
    pub(super) fn offset(
        &self,
        place: Place,
        source: &SourceDocument,
    ) -> Result<usize, RangeError> {
        let EditPosition {
            paragraph, offset, ..
        } = place.at;
        let map = source.text(paragraph).map_err(|_| RangeError::Removed)?;
        let start = match self.known.get(&paragraph) {
            Some(index) => self.paragraphs.get(*index).map(|(_, start)| *start),
            None if self.stop == Some(paragraph) && offset == 0 && !place.half => {
                return Ok(self.units);
            }
            None => None,
        };
        let start = start.ok_or(NO_PLACE)?;
        let before = map.text().get(..offset).ok_or(RangeError::Removed)?;
        Ok(start
            + before.encode_utf16().count()
            + usize::from(place.half)
            + usize::from(place.past_end))
    }

    /// The paragraphs that `range`, whose places count, touches, each with its end.
    pub(super) fn paragraphs_of(&self, range: Utf16Range) -> Vec<Utf16Range> {
        let starts = self.paragraphs.iter().map(|(_, start)| *start);
        let ends = starts.clone().skip(1).chain([self.units]);
        let last = range.end.max(range.start + 1);
        starts
            .zip(ends)
            .map(|(start, end)| Utf16Range { start, end })
            .skip_while(|paragraph| paragraph.end <= range.start)
            .take_while(|paragraph| paragraph.start < last)
            .collect()
    }

    /// The text of `range`, whose places count.
    pub(super) fn text(
        &self,
        range: Utf16Range,
        source: &SourceDocument,
    ) -> Result<Vec<u16>, RangeError> {
        let first = self
            .paragraphs
            .partition_point(|(_, start)| *start <= range.start)
            .saturating_sub(1);
        let mut found = Vec::with_capacity(range.end.saturating_sub(range.start));
        let mut unit = [0; 1];
        for (paragraph, start) in self.paragraphs.iter().skip(first) {
            if *start >= range.end {
                break;
            }
            let map = source.text(*paragraph).map_err(|_| RangeError::Removed)?;
            let text = map
                .text()
                .replace('\n', LINE_BREAK.encode_utf8(&mut [0; 1]));
            let end = PARAGRAPH_END.encode_utf16(&mut unit).iter().copied();
            found.extend(
                text.encode_utf16()
                    .chain(end)
                    .enumerate()
                    .map(|(at, unit)| (start + at, unit))
                    .filter(|(at, _)| (range.start..range.end).contains(at))
                    .map(|(_, unit)| unit),
            );
        }
        Ok(found)
    }
}

/// The place at the start of the text of `paragraph`.
const fn start_of(paragraph: NodeKey) -> EditPosition {
    EditPosition::new(paragraph, 0, Affinity::Before)
}

/// The byte of `text` after `units` UTF-16 units, and how many units the place lies inside the
/// character there.
fn byte_of(text: &str, units: usize) -> (usize, usize) {
    let mut left = units;
    for (byte, character) in text.char_indices() {
        if left < character.len_utf16() {
            return (byte, left);
        }
        left -= character.len_utf16();
    }
    (text.len(), 0)
}
