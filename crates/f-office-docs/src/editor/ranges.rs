//! The tracked ranges of a document editor (**Tracked range**): the ranges of text that a
//! program holds, such as the `Range` objects of a macro, their places in UTF-16 units, and the
//! edits that a program makes through them. Each transaction, undo and redo moves them with the
//! text, as Word moves its ranges: an edit deletes its old text and then inserts the new, so
//! that a place inside the old text goes to its start, and a place where the new text goes in
//! stays in front of it.

mod index;

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use f_office::Underline;
use f_office::transaction::{
    Affinity, Commit, DocumentProtection, Edit, EditPosition, EditRange, HistoryMode, PositionMap,
    RunProperty, SelectionFormat, SourceDocument, TriState,
};

use self::index::TextIndex;
use super::session::{font_family, font_size};
use super::{DocumentEditor, EditRefusal, Selection, SourceHost};

/// The end of a paragraph in the text of a range.
const PARAGRAPH_END: char = '\r';

/// A line break in the text of a range.
const LINE_BREAK: char = '\u{B}';

/// The name of a tracked range of one document editor, which it gives to no other range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RangeId(u64);

/// Two places of the text of a document's body, counted in UTF-16 units from its start: each
/// unit of the text counts one, and so does the end of each paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a range is its two places, which callers write as a literal"
)]
pub struct Utf16Range {
    /// Where the range starts.
    pub start: usize,
    /// Where the range ends.
    pub end: usize,
}

/// One end of a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(clippy::exhaustive_enums, reason = "a range has two ends")]
pub enum RangeSide {
    /// Its start.
    Start,
    /// Its end.
    End,
}

/// What a document editor does not do for a tracked range, because what Word does there is not
/// known: it says so instead of making a guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UnsupportedRange {
    /// A place lies in or after content that counts as other than its text, such as a table, a
    /// field, a picture or a content control.
    Place,
    /// The range starts or ends inside a character of two UTF-16 units.
    HalfCharacter,
    /// The new text holds a control character other than a paragraph's end, a line break and a
    /// tab.
    ControlCharacter,
    /// The document's protection allows only tracked changes, and it does not track them.
    TrackedOnly,
}

/// Why a document editor did nothing for a tracked range.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RangeError {
    /// The range starts at or after the end of the last paragraph's end, ends after it, or ends
    /// before it starts.
    OutOfRange,
    /// The document is protected against the edit.
    Protected,
    /// The editor holds no range of the ID, such as one that was released.
    Released,
    /// The paragraph that held the range left the document.
    Removed,
    /// The editor does not do this for a range.
    Unsupported(UnsupportedRange),
    /// The document refused the edit.
    Refused(EditRefusal),
}

impl fmt::Display for RangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange => f.write_str("the range lies outside the document's text"),
            Self::Protected => f.write_str("the document is protected against the edit"),
            Self::Released => f.write_str("the range was released"),
            Self::Removed => f.write_str("the text that held the range was removed"),
            Self::Unsupported(what) => f.write_str(match what {
                UnsupportedRange::Place => {
                    "ranges in or after a table, a field or another object are not supported"
                }
                UnsupportedRange::HalfCharacter => "the range starts or ends inside a character",
                UnsupportedRange::ControlCharacter => {
                    "the text holds a control character that is not supported"
                }
                UnsupportedRange::TrackedOnly => {
                    "the document's protection allows only tracked changes"
                }
            }),
            Self::Refused(refusal) => refusal.fmt(f),
        }
    }
}

impl std::error::Error for RangeError {}

impl From<EditRefusal> for RangeError {
    fn from(refusal: EditRefusal) -> Self {
        Self::Refused(refusal)
    }
}

/// One end of a tracked range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    /// The place, or the start of the character that holds it when `half`.
    at: EditPosition,
    /// Whether the place lies between the two UTF-16 units of the character at `at`.
    half: bool,
    /// Whether the place lies after the end of the last paragraph, whose text ends at `at`.
    past_end: bool,
}

/// The bytes in UTF-8 of a character of two UTF-16 units.
const PAIR_BYTES: usize = 4;

impl Place {
    /// The place `at`, on the side that stays in front of text that goes in there.
    const fn of(at: EditPosition) -> Self {
        Self {
            at: EditPosition::new(at.paragraph, at.offset, Affinity::Before),
            half: false,
            past_end: false,
        }
    }

    /// Where the character that holds the place ends, or the place itself.
    const fn character_end(self) -> EditPosition {
        let offset = if self.half {
            self.at.offset + PAIR_BYTES
        } else {
            self.at.offset
        };
        EditPosition::new(self.at.paragraph, offset, Affinity::Before)
    }

    /// The place before an edit puts new text in place of the text of `replaced`: the start of
    /// that text for a place inside it or at its end.
    fn before_replaced(self, replaced: EditRange, source: &SourceDocument) -> Self {
        let EditRange { start, end, .. } = replaced;
        let after_start = if self.half {
            order(source, start, self.at).is_le()
        } else {
            order(source, start, self.at).is_lt()
        };
        if self.past_end || !after_start || order(source, self.character_end(), end).is_gt() {
            return self;
        }
        Self::of(start)
    }

    /// The place after a commit whose map is `positions`, in the source after it.
    fn after(self, positions: &PositionMap, source: &SourceDocument) -> Self {
        if self.past_end {
            return source.whole().map_or(self, |whole| Self {
                past_end: true,
                ..Self::of(whole.end)
            });
        }
        let at = positions.map(self.at);
        if !self.half {
            return Self::of(at);
        }
        let end = positions.map(self.character_end());
        let start = end.offset.checked_sub(PAIR_BYTES);
        match start {
            Some(offset) if (end.paragraph, end.offset) != (at.paragraph, at.offset) => Self {
                half: true,
                ..Self::of(EditPosition::new(end.paragraph, offset, end.affinity))
            },
            _ => Self::of(at),
        }
    }
}

/// The order of the places `first` and `second` in the text of `source`, whatever their sides.
fn order(source: &SourceDocument, first: EditPosition, second: EditPosition) -> Ordering {
    if first.paragraph == second.paragraph {
        return first.offset.cmp(&second.offset);
    }
    source.order(first, second)
}

/// The text that `edit` replaces, for an edit that puts new text in place of text.
const fn replaced(edit: &Edit) -> Option<EditRange> {
    match edit {
        Edit::ReplaceText { range, .. }
        | Edit::ReplaceParagraphs { range, .. }
        | Edit::Paste { range, .. } => Some(*range),
        _ => None,
    }
}

/// The two ends of each held range, by its ID.
pub(super) type Ends = BTreeMap<RangeId, [Place; 2]>;

/// The ranges that a program holds, by their IDs, and the places of the text in UTF-16 units.
#[derive(Clone, Debug, Default)]
pub(super) struct TrackedRanges {
    held: Ends,
    made: u64,
    index: RefCell<TextIndex>,
}

impl TrackedRanges {
    /// The ends of the held ranges before `edits` run on `source`: each edit deletes the text
    /// that it replaces, so that an end inside it or behind it goes to its start.
    pub(super) fn before(&self, edits: &[Edit], source: &SourceDocument) -> Ends {
        let mut held = self.held.clone();
        for range in edits.iter().filter_map(replaced) {
            for place in held.values_mut().flatten() {
                *place = place.before_replaced(range, source);
            }
        }
        held
    }

    /// The ends of the held ranges as they are.
    pub(super) fn ends_now(&self) -> Ends {
        self.held.clone()
    }

    /// Takes `held`, the ends that [`Self::before`] gave for the edits of a commit that was
    /// then made.
    pub(super) fn take(&mut self, held: Ends) {
        self.held = held;
    }

    /// Moves the ends of the held ranges through `commit`, which made the current version of
    /// `source`.
    pub(super) fn follow(&mut self, commit: &Commit, source: &SourceDocument) {
        for place in self.held.values_mut().flatten() {
            *place = place.after(&commit.positions, source);
        }
        self.index.get_mut().follow(commit, source);
    }

    /// Takes back the ends that the ranges of `before` had, as the text is again as it was.
    pub(super) fn restore(&mut self, before: Self) {
        self.held = before.held;
    }

    fn hold(&mut self, ends: [Place; 2]) -> RangeId {
        let id = RangeId(self.made);
        self.made += 1;
        self.held.insert(id, ends);
        id
    }

    fn ends(&self, id: RangeId) -> Result<[Place; 2], RangeError> {
        self.held.get(&id).copied().ok_or(RangeError::Released)
    }
}

impl<H: SourceHost> DocumentEditor<H> {
    /// Holds the text `range` of the body, which every later transaction, undo and redo moves
    /// with the text, until [`Self::release_range`].
    ///
    /// # Errors
    ///
    /// Returns [`RangeError::OutOfRange`] for a range that starts at or after the end of the
    /// last paragraph's end, that ends after it or that ends before it starts, and
    /// [`UnsupportedRange::Place`] for a place that lies after content which counts as other
    /// than its text.
    pub fn track_range(&mut self, range: Utf16Range) -> Result<RangeId, RangeError> {
        if range.start > range.end {
            return Err(RangeError::OutOfRange);
        }
        let ends = [self.place(range.start)?, self.place(range.end)?];
        if ends[0].past_end {
            return Err(RangeError::OutOfRange);
        }
        Ok(self.ranges.hold(ends))
    }

    /// Holds a second range where the range `id` lies. From then on each goes its own way.
    ///
    /// # Errors
    ///
    /// Returns [`RangeError::Released`].
    pub fn duplicate_range(&mut self, id: RangeId) -> Result<RangeId, RangeError> {
        let ends = self.ranges.ends(id)?;
        Ok(self.ranges.hold(ends))
    }

    /// Moves the range `id` to the text `bounds` of the body, and leaves the text as it is.
    ///
    /// # Errors
    ///
    /// Returns [`RangeError::Released`] and the errors of [`Self::track_range`].
    pub fn move_range(&mut self, id: RangeId, bounds: Utf16Range) -> Result<(), RangeError> {
        self.ranges.ends(id)?;
        let moved = self.track_range(bounds)?;
        let ends = self.ranges.ends(moved)?;
        self.release_range(moved);
        self.ranges.held.insert(id, ends);
        Ok(())
    }

    /// Moves the end of the range `id` to its start, or its start to its end. A range that holds
    /// the end of the last paragraph then lies before that end, as in Word.
    ///
    /// # Errors
    ///
    /// Returns [`RangeError::Released`].
    pub fn collapse_range(&mut self, id: RangeId, side: RangeSide) -> Result<(), RangeError> {
        let [start, end] = self.ranges.ends(id)?;
        let place = match side {
            RangeSide::Start => start,
            RangeSide::End => end,
        };
        let place = Place {
            past_end: false,
            ..place
        };
        self.ranges.held.insert(id, [place; 2]);
        Ok(())
    }

    /// Holds the text `range` of the source, as [`Self::track_range`] does, also where the
    /// places of the text do not count, such as in a table.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the source for a range that is no text of the body.
    pub fn track_edit_range(&mut self, range: EditRange) -> Result<RangeId, RangeError> {
        self.source()
            .selection_format(range)
            .map_err(EditRefusal::from)?;
        Ok(self
            .ranges
            .hold([Place::of(range.start), Place::of(range.end)]))
    }

    /// Lets the range `id` go, and returns whether the editor held it.
    pub fn release_range(&mut self, id: RangeId) -> bool {
        self.ranges.held.remove(&id).is_some()
    }

    /// Lets every range go, as the program that holds them ends or closes the document.
    pub fn release_ranges(&mut self) {
        self.ranges.held.clear();
    }

    /// The number of ranges that the editor holds.
    #[must_use]
    pub fn held_ranges(&self) -> usize {
        self.ranges.held.len()
    }

    /// The UTF-16 units of the body's text with the end of its last paragraph.
    ///
    /// # Errors
    ///
    /// Returns [`UnsupportedRange::Place`] when the body holds content that counts as other
    /// than its text.
    pub fn text_units(&self) -> Result<usize, RangeError> {
        self.index(TextIndex::units)
    }

    /// Where the range `id` lies now.
    ///
    /// # Errors
    ///
    /// Returns [`RangeError::Released`], [`RangeError::Removed`], and
    /// [`UnsupportedRange::Place`] when a place does not count.
    pub fn range_bounds(&self, id: RangeId) -> Result<Utf16Range, RangeError> {
        let [start, end] = self.ranges.ends(id)?;
        self.index(|index, source| {
            Ok(Utf16Range {
                start: index.offset(start, source)?,
                end: index.offset(end, source)?,
            })
        })
    }

    /// The text of the range `id` in UTF-16 units: a paragraph's end is a carriage return, a
    /// line break a vertical tab, and half of a character one unit.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::range_bounds`].
    pub fn range_text(&self, id: RangeId) -> Result<Vec<u16>, RangeError> {
        let bounds = self.range_bounds(id)?;
        self.index(|index, source| index.text(bounds, source))
    }

    /// Puts `text` in place of the text of the range `id`, as one transaction, and leaves the
    /// range on the new text. A carriage return ends a paragraph, a vertical tab breaks a line,
    /// and a tab is a tab. The new text looks like the first character that it replaces; at an
    /// empty range it looks like the character before it, or at the start of a paragraph like
    /// the character after it. The end of the last paragraph stays, also when the range holds
    /// it. For the selection and the other ranges the edit deletes the old text and then inserts
    /// the new: a place inside the old text goes to its start, and a place where the new text
    /// goes in stays in front of it.
    ///
    /// # Errors
    ///
    /// Returns [`RangeError::Protected`] for a protected document,
    /// [`UnsupportedRange::HalfCharacter`] and [`UnsupportedRange::ControlCharacter`] for ends
    /// and text that the edit does not take, and the refusal of the source.
    pub fn set_range_text(&mut self, id: RangeId, text: &str) -> Result<(), RangeError> {
        let [start, end] = self.ranges.ends(id)?;
        if self.protected()? {
            return Err(RangeError::Protected);
        }
        if start.half || end.half {
            return Err(RangeError::Unsupported(UnsupportedRange::HalfCharacter));
        }
        let paragraphs = paragraphs_of(text)?;
        let range = edit_range(start, end);
        if text.is_empty() && is_empty(range) {
            return Ok(());
        }
        let commit = self.edit_text(&[Edit::ReplaceParagraphs { range, paragraphs }])?;
        if let (Some(ends), Some(caret)) = (self.ranges.held.get_mut(&id), commit.selection)
            && !end.past_end
        {
            ends[1] = Place::of(caret.end);
        }
        Ok(())
    }

    /// Puts `text` in at one end of the range `id`, as one transaction, and widens the range over
    /// the new text. Text that goes in after the end of the last paragraph goes in before it, as
    /// that end always stays. The new text looks as [`Self::set_range_text`] has it for an empty
    /// range at that place, and the selection and the other ranges move as there.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::set_range_text`].
    pub fn insert_at_range(
        &mut self,
        id: RangeId,
        side: RangeSide,
        text: &str,
    ) -> Result<(), RangeError> {
        let [start, end] = self.ranges.ends(id)?;
        let place = match side {
            RangeSide::Start => start,
            RangeSide::End => Place {
                past_end: false,
                ..end
            },
        };
        let new = self.ranges.hold([place; 2]);
        let written = self.set_range_text(new, text);
        let ends = self.ranges.ends(new);
        self.release_range(new);
        written?;
        // An end where the text went in stayed in front of it.
        let was_empty = start == end;
        if (side == RangeSide::End && !end.past_end) || was_empty {
            let after = ends?[1];
            if let Some(ends) = self.ranges.held.get_mut(&id) {
                ends[1] = after;
            }
        }
        Ok(())
    }

    /// Whether the text of the range `id` is bold: the characters and the paragraph ends that it
    /// holds, or for an empty range the text that new text there looks like.
    ///
    /// # Errors
    ///
    /// Returns [`RangeError::Released`] and the refusal of the source.
    pub fn range_bold(&self, id: RangeId) -> Result<TriState, RangeError> {
        self.range_format(id, |format| format.bold, TriState::Mixed)
    }

    /// Whether the text of the range `id` is italic, as [`Self::range_bold`] says it of bold.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::range_bold`].
    pub fn range_italic(&self, id: RangeId) -> Result<TriState, RangeError> {
        self.range_format(id, |format| format.italic, TriState::Mixed)
    }

    /// The underline of the text of the range `id`, read as [`Self::range_bold`] reads bold, or
    /// `None` when it differs inside the range.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::range_bold`].
    pub fn range_underline(&self, id: RangeId) -> Result<Option<Underline>, RangeError> {
        self.range_format(id, |format| format.underline_kind, None)
    }

    /// The font size of the text of the range `id` in half points, read as [`Self::range_bold`]
    /// reads bold, or `None` when it differs inside the range.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::range_bold`].
    pub fn range_font_size(&self, id: RangeId) -> Result<Option<u32>, RangeError> {
        self.range_format(id, |format| format.font_size_half_pt, None)
    }

    /// The font that the text of the range `id` asks for in its Latin slot, read as
    /// [`Self::range_bold`] reads bold, or `None` when it differs inside the range or the text
    /// names none.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::range_bold`].
    pub fn range_font(&self, id: RangeId) -> Result<Option<String>, RangeError> {
        self.range_format(id, |format| format.font_family.clone(), None)
    }

    /// The value `of` of the formatting of the range `id`, or `mixed` when the end of the last
    /// paragraph has another one than the text before it.
    fn range_format<V: PartialEq>(
        &self,
        id: RangeId,
        of: impl Fn(&SelectionFormat) -> V,
        mixed: V,
    ) -> Result<V, RangeError> {
        let [start, end] = self.ranges.ends(id)?;
        let source = self.source();
        let range = EditRange::new(start.at, end.character_end());
        let text = || {
            source
                .selection_format(range)
                .map(|format| of(&format))
                .map_err(|refusal| RangeError::Refused(refusal.into()))
        };
        if !end.past_end {
            return text();
        }
        let mark = source
            .mark_format(end.at.paragraph)
            .map_err(EditRefusal::from)?;
        let mark = of(&mark);
        if is_empty(range) {
            return Ok(mark);
        }
        let text = text()?;
        Ok(if text == mark { text } else { mixed })
    }

    /// Makes the text of the range `id` bold or not bold, with the paragraph ends that it
    /// holds, as one transaction. As in Word, a protected document and an empty range stay as
    /// they are, without an error.
    ///
    /// # Errors
    ///
    /// Returns [`UnsupportedRange::HalfCharacter`] for a range that the edit does not take, and
    /// the refusal of the source.
    pub fn set_range_bold(&mut self, id: RangeId, bold: bool) -> Result<(), RangeError> {
        self.set_range_format(id, vec![RunProperty::Bold(Some(bold))])
    }

    /// Makes the text of the range `id` italic or not italic, as [`Self::set_range_bold`] makes
    /// it bold.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::set_range_bold`].
    pub fn set_range_italic(&mut self, id: RangeId, italic: bool) -> Result<(), RangeError> {
        self.set_range_format(id, vec![RunProperty::Italic(Some(italic))])
    }

    /// Gives the text of the range `id` the underline `underline`, as [`Self::set_range_bold`]
    /// makes it bold.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::set_range_bold`].
    pub fn set_range_underline(
        &mut self,
        id: RangeId,
        underline: Underline,
    ) -> Result<(), RangeError> {
        self.set_range_format(id, vec![RunProperty::Underline(Some(underline))])
    }

    /// Gives the text of the range `id` the size `half_points`, also its complex script text, as
    /// [`Self::set_range_bold`] makes it bold.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::set_range_bold`].
    pub fn set_range_font_size(&mut self, id: RangeId, half_points: u32) -> Result<(), RangeError> {
        self.set_range_format(id, font_size(half_points))
    }

    /// Gives the text of the range `id` the font `family` in the slots that a font command of
    /// the editor sets, as [`Self::set_range_bold`] makes it bold. A font that the host has no
    /// face for goes in the Latin slots only.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::set_range_bold`].
    pub fn set_range_font(&mut self, id: RangeId, family: &str) -> Result<(), RangeError> {
        let is_east_asian = self.host.east_asian_family(family) == Some(true);
        self.set_range_format(id, font_family(family, is_east_asian))
    }

    /// Sets `properties` of the text of the range `id` and of the paragraph ends that it holds.
    fn set_range_format(
        &mut self,
        id: RangeId,
        properties: Vec<RunProperty>,
    ) -> Result<(), RangeError> {
        let [start, end] = self.ranges.ends(id)?;
        if self.protected()? {
            return Ok(());
        }
        if start.half || end.half {
            return Err(RangeError::Unsupported(UnsupportedRange::HalfCharacter));
        }
        let range = edit_range(start, end);
        let mut edits = Vec::with_capacity(2);
        if !is_empty(range) {
            edits.push(Edit::SetRunProperties {
                range,
                properties: properties.clone(),
            });
        }
        if end.past_end {
            edits.push(Edit::SetMarkProperties {
                paragraph: end.at.paragraph,
                properties,
            });
        }
        if edits.is_empty() {
            return Ok(());
        }
        self.edit_text(&edits)?;
        Ok(())
    }

    /// Where each paragraph that the range `id` touches lies, with its end: those whose text or
    /// end the range holds, or for an empty range the one that holds its place.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::range_bounds`].
    pub fn range_paragraphs(&self, id: RangeId) -> Result<Vec<Utf16Range>, RangeError> {
        let bounds = self.range_bounds(id)?;
        self.index(|index, _| Ok(index.paragraphs_of(bounds)))
    }

    /// Where the selection lies.
    ///
    /// # Errors
    ///
    /// Returns [`UnsupportedRange::Place`] when a place does not count.
    pub fn selection_bounds(&self) -> Result<Utf16Range, RangeError> {
        let range = self.selection.range(self.source());
        self.index(|index, source| {
            Ok(Utf16Range {
                start: index.offset(Place::of(range.start), source)?,
                end: index.offset(Place::of(range.end), source)?,
            })
        })
    }

    /// Selects the text `range`, or puts the caret there when it is empty.
    ///
    /// # Errors
    ///
    /// Returns [`RangeError::OutOfRange`] as [`Self::track_range`] does, and
    /// [`UnsupportedRange`] for a place that the selection cannot take: inside a character, or
    /// after the end of the last paragraph.
    pub fn select(&mut self, range: Utf16Range) -> Result<(), RangeError> {
        if range.start > range.end {
            return Err(RangeError::OutOfRange);
        }
        let ends = [self.place(range.start)?, self.place(range.end)?];
        if ends[0].past_end {
            return Err(RangeError::OutOfRange);
        }
        if ends.iter().any(|end| end.half) {
            return Err(RangeError::Unsupported(UnsupportedRange::HalfCharacter));
        }
        if ends[1].past_end {
            return Err(RangeError::Unsupported(UnsupportedRange::Place));
        }
        self.selection = Selection::of(edit_range(ends[0], ends[1]));
        Ok(())
    }

    /// Runs `edits` of a held range as one transaction, and moves the selection as the held
    /// ranges move.
    fn edit_text(&mut self, edits: &[Edit]) -> Result<Commit, RangeError> {
        let before = self.selection.range(self.source());
        let caret = [self.selection.anchor, self.selection.focus].map(|end| {
            edits
                .iter()
                .filter_map(replaced)
                .fold(Place::of(end), |place, range| {
                    place.before_replaced(range, self.source())
                })
        });
        let commit = self.apply(edits, before, HistoryMode::New)?;
        let [anchor, focus] = caret.map(|end| {
            let at = end.after(&commit.positions, self.source()).at;
            EditPosition::typing(at.paragraph, at.offset)
        });
        self.selection = if anchor == focus {
            Selection::caret(focus)
        } else {
            Selection::new(anchor, focus)
        };
        Ok(commit)
    }

    /// Whether the document's protection keeps a program from editing its text.
    fn protected(&self) -> Result<bool, RangeError> {
        match self.protection() {
            None => Ok(false),
            Some(DocumentProtection::TrackedChanges) if self.source().tracks_edits() => Ok(false),
            Some(DocumentProtection::TrackedChanges) => {
                Err(RangeError::Unsupported(UnsupportedRange::TrackedOnly))
            }
            Some(_) => Ok(true),
        }
    }

    fn place(&self, units: usize) -> Result<Place, RangeError> {
        self.index(|index, source| index.place(units, source))
    }

    /// Reads the index of the current version's text.
    fn index<R>(
        &self,
        read: impl FnOnce(&TextIndex, &SourceDocument) -> Result<R, RangeError>,
    ) -> Result<R, RangeError> {
        let source = self.source();
        let mut index = self.ranges.index.borrow_mut();
        index.read(source);
        read(&index, source)
    }
}

/// The range of the source from the place `start` to the place `end`, on the sides that an edit
/// of its text takes.
fn edit_range(start: Place, end: Place) -> EditRange {
    let (from, to) = (start.at, end.at);
    if is_empty(EditRange::new(from, to)) {
        return EditRange::caret(EditPosition::typing(from.paragraph, from.offset));
    }
    EditRange::new(
        EditPosition::new(from.paragraph, from.offset, Affinity::After),
        to,
    )
}

/// Whether `range` holds no text.
pub(super) fn is_empty(range: EditRange) -> bool {
    range.start.paragraph == range.end.paragraph && range.start.offset == range.end.offset
}

/// The paragraphs of the new text `text` of a range, as an edit of the source takes them.
fn paragraphs_of(text: &str) -> Result<Vec<String>, RangeError> {
    let known = |character: char| matches!(character, PARAGRAPH_END | LINE_BREAK | '\t');
    if text.chars().any(|c| c.is_control() && !known(c)) {
        return Err(RangeError::Unsupported(UnsupportedRange::ControlCharacter));
    }
    Ok(text
        .split(PARAGRAPH_END)
        .map(|paragraph| paragraph.replace(LINE_BREAK, "\n"))
        .collect())
}
