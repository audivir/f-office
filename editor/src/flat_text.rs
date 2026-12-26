//! The body's text as one string (**Flat text**), which the platform's text input reads and the
//! page's tests read, with the body's word count, kept for each paragraph from one version of the
//! source to the next, so that an edit reads and counts again only the paragraphs that it
//! changed, and a place in it is found without a walk over the body.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};
use std::ops::Range;
use std::sync::Arc;

use f_office::transaction::{
    Affinity, BlockChange, ChangeSet, EditPosition, NodeKey, SourceDocument, VersionId, WordCount,
};
use f_office_docx::StoryKey;

use crate::work::{self, Counter};

/// The text of the body's paragraphs in reading order, those of its table cells among them,
/// each after a line feed (`\n`) from the one before, as [`SourceDocument::plain_text`] gives
/// it, with where each paragraph starts in UTF-8 bytes and in UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatText {
    /// The version of the source that it holds.
    version: VersionId,
    /// The body's paragraphs whose text the source reads, in reading order.
    paragraphs: Vec<Paragraph>,
    /// Each paragraph's index in `paragraphs`.
    index: Arc<HashMap<NodeKey, usize>>,
    /// The counts of the words, characters, paragraphs and lines of the paragraphs.
    words: WordCount,
}

/// A paragraph of the flat text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Paragraph {
    key: NodeKey,
    text: Arc<str>,
    /// The byte of the flat text where the paragraph's text starts.
    start: usize,
    /// The UTF-16 code unit of the flat text where the paragraph's text starts.
    start_utf16: usize,
    /// The paragraph's text's length in UTF-16 code units.
    len_utf16: usize,
    /// The counts of the paragraph's words, characters and lines.
    words: WordCount,
}

impl Paragraph {
    /// The byte of the flat text where the paragraph's text ends, before its line feed.
    fn end(&self) -> usize {
        self.start + self.text.len()
    }
}

impl FlatText {
    /// The flat text of the current version of `source`, from a read of each paragraph.
    #[must_use]
    pub fn of(source: &SourceDocument) -> Self {
        Self::with(source, &source.paragraphs(), |_| None)
    }

    /// The flat text of the current version of `source`, whose paragraphs are `keys`: each
    /// paragraph's text and counts from `kept` when it gives the paragraph, and else from a
    /// read of the paragraph. A paragraph whose text the source cannot read stands in it with
    /// no line, as in [`SourceDocument::plain_text`], and counts nothing, as in
    /// [`SourceDocument::word_count`].
    fn with<'a>(
        source: &SourceDocument,
        keys: &[NodeKey],
        kept: impl Fn(NodeKey) -> Option<&'a Paragraph>,
    ) -> Self {
        // The body is one page here, as in the source's word count; the caller that knows the
        // layout puts its pages in place of it.
        let mut words = WordCount::default();
        words.pages = 1;
        let mut index = HashMap::with_capacity(keys.len());
        let mut paragraphs = Vec::with_capacity(keys.len());
        let (mut start, mut start_utf16) = (0, 0);
        for &key in keys {
            let Some((text, len_utf16, para_words)) = kept(key)
                .map(|kept| (Arc::clone(&kept.text), kept.len_utf16, kept.words))
                .or_else(|| read(source, key))
            else {
                continue;
            };
            let len = text.len();
            index.insert(key, paragraphs.len());
            words += para_words;
            paragraphs.push(Paragraph {
                key,
                text,
                start,
                start_utf16,
                len_utf16,
                words: para_words,
            });
            start += len + 1;
            start_utf16 += len_utf16 + 1;
        }
        Self {
            version: source.version(),
            paragraphs,
            index: Arc::new(index),
            words,
        }
    }

    /// Adds to `seen` the characters other than ASCII of the paragraphs whose text is not that
    /// of `earlier`, the flat text of an earlier version, or of every paragraph without it; and
    /// whether one of them was not in `seen` yet. A paragraph that a later version keeps holds
    /// the same text, so an edit reads only the paragraphs that it changed.
    pub fn add_new_characters(&self, earlier: Option<&Self>, seen: &mut HashSet<char>) -> bool {
        let mut added = false;
        for (index, paragraph) in self.paragraphs.iter().enumerate() {
            let kept = earlier
                .and_then(|earlier| {
                    earlier
                        .paragraphs
                        .get(index)
                        .filter(|before| before.key == paragraph.key)
                        .or_else(|| {
                            let at = earlier.index.get(&paragraph.key)?;
                            earlier.paragraphs.get(*at)
                        })
                })
                .is_some_and(|before| Arc::ptr_eq(&before.text, &paragraph.text));
            if kept {
                continue;
            }
            for ch in paragraph.text.chars().filter(|ch| !ch.is_ascii()) {
                added |= seen.insert(ch);
            }
        }
        added
    }

    /// The flat text that `source` shows now, which `changes` made from what it showed at the
    /// version `before`, or none when it holds the current version and no change came: it reads
    /// again the paragraphs that they name and those within the elements that they name, and
    /// keeps the text of every other paragraph. A composition of an input method and its end
    /// change what the source shows and keep its version (the display document), so changes
    /// within one version are followed too. It reads every paragraph again when it does not hold `before`, when the
    /// version moved without a change, or when a change names an element that holds no
    /// paragraph of the body's current version and was no paragraph of its own, such as a
    /// removed table or a paragraph that its deleted mark joins to the next one, whose text that
    /// one reads.
    #[must_use]
    pub fn followed(
        &self,
        before: VersionId,
        source: &SourceDocument,
        changes: &[Arc<ChangeSet>],
    ) -> Option<Self> {
        if source.version() == self.version && changes.is_empty() {
            return None;
        }
        if self.version == before
            && !changes.is_empty()
            && let Some(updated) = self.followed_text_only(source, changes)
        {
            return Some(updated);
        }
        let keys = source.paragraphs();
        let stale = (self.version == before && !changes.is_empty())
            .then(|| self.stale(source, &keys, changes))
            .flatten();
        Some(match stale {
            Some(stale) => Self::with(source, &keys, |key| {
                let at = self.index.get(&key).filter(|_| !stale.contains(&key))?;
                self.paragraphs.get(*at)
            }),
            None => Self::with(source, &keys, |_| None),
        })
    }

    /// The paragraphs among `keys`, those of the current version of `source`, whose text
    /// `changes` may have changed, or none when it cannot tell (see [`Self::followed`]).
    fn stale(
        &self,
        source: &SourceDocument,
        keys: &[NodeKey],
        changes: &[Arc<ChangeSet>],
    ) -> Option<HashSet<NodeKey>> {
        let listed: HashSet<NodeKey> = keys.iter().copied().collect();
        let mut stale = HashSet::new();
        let mut elements = HashSet::new();
        for change in changes
            .iter()
            .filter(|change| change.story == StoryKey::Body)
        {
            let named = (change.text.iter().map(|text| (text.paragraph, false))).chain(
                change.blocks.iter().map(|block| {
                    let removed = matches!(block, BlockChange::Removed { .. });
                    (block.node(), removed)
                }),
            );
            for (node, removed) in named {
                if listed.contains(&node) {
                    stale.insert(node);
                } else if !(removed && self.index.contains_key(&node)) {
                    elements.insert(node);
                }
            }
        }
        if elements.is_empty() {
            return Some(stale);
        }
        let part = source.main();
        let mut holding = HashSet::new();
        for &key in keys {
            let mut node = part.parent(key);
            while let Some(here) = node {
                if elements.contains(&here) {
                    stale.insert(key);
                    holding.insert(here);
                }
                node = part.parent(here);
            }
        }
        (holding.len() == elements.len()).then_some(stale)
    }

    /// Fast path for [`Self::followed`] when every body change only edits text inside paragraphs
    /// already present in `self.index` (no blocks added, removed, or structurally altered).
    /// Avoids walking all body XML nodes (`source.paragraphs()`) and rebuilding `self.index`.
    fn followed_text_only(
        &self,
        source: &SourceDocument,
        changes: &[Arc<ChangeSet>],
    ) -> Option<Self> {
        let mut touched: Vec<(usize, NodeKey)> = Vec::new();
        for change in changes
            .iter()
            .filter(|change| change.story == StoryKey::Body)
        {
            if change.text.is_empty() && !change.blocks.is_empty() {
                return None;
            }
            if !change
                .blocks
                .iter()
                .all(|block| matches!(block, BlockChange::Changed { .. }))
            {
                return None;
            }
            for text in &change.text {
                let &at = self.index.get(&text.paragraph)?;
                touched.push((at, text.paragraph));
            }
        }
        if touched.is_empty() {
            return Some(Self {
                version: source.version(),
                paragraphs: self.paragraphs.clone(),
                index: Arc::clone(&self.index),
                words: self.words,
            });
        }
        touched.sort_unstable_by_key(|&(at, _)| at);
        touched.dedup_by_key(|entry| entry.0);
        let mut updates = Vec::with_capacity(touched.len());
        for (at, key) in touched {
            let (text, len_utf16, para_words) = read(source, key)?;
            updates.push((at, text, len_utf16, para_words));
        }
        let mut paragraphs = self.paragraphs.clone();
        let mut words = self.words;
        let first = updates.first().map_or(paragraphs.len(), |&(at, ..)| at);
        for (at, text, len_utf16, para_words) in updates {
            let slot = paragraphs.get_mut(at)?;
            words.words = words.words.saturating_sub(slot.words.words) + para_words.words;
            words.chars_no_spaces = words
                .chars_no_spaces
                .saturating_sub(slot.words.chars_no_spaces)
                + para_words.chars_no_spaces;
            words.chars_with_spaces = words
                .chars_with_spaces
                .saturating_sub(slot.words.chars_with_spaces)
                + para_words.chars_with_spaces;
            words.paragraphs =
                words.paragraphs.saturating_sub(slot.words.paragraphs) + para_words.paragraphs;
            words.lines = words.lines.saturating_sub(slot.words.lines) + para_words.lines;
            slot.text = text;
            slot.len_utf16 = len_utf16;
            slot.words = para_words;
        }
        let (mut start, mut start_utf16) =
            if let Some(prev) = first.checked_sub(1).and_then(|idx| paragraphs.get(idx)) {
                (prev.end() + 1, prev.start_utf16 + prev.len_utf16 + 1)
            } else {
                (0, 0)
            };
        for paragraph in paragraphs.get_mut(first..).unwrap_or_default() {
            paragraph.start = start;
            paragraph.start_utf16 = start_utf16;
            start += paragraph.text.len() + 1;
            start_utf16 += paragraph.len_utf16 + 1;
        }
        Some(Self {
            version: source.version(),
            paragraphs,
            index: Arc::clone(&self.index),
            words,
        })
    }

    /// The counts of the words, characters, paragraphs and lines of the body, as
    /// [`SourceDocument::word_count`] gives them for the whole body.
    #[must_use]
    pub const fn word_count(&self) -> WordCount {
        self.words
    }

    /// The text's length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.paragraphs.last().map_or(0, Paragraph::end)
    }

    /// Whether the text is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The text's length in UTF-16 code units.
    #[must_use]
    pub fn len_utf16(&self) -> usize {
        (self.paragraphs.last()).map_or(0, |last| last.start_utf16 + last.len_utf16)
    }

    /// The text of the bytes `range`, or none when the range does not lie in the text or does
    /// not start and end at boundaries of its characters.
    #[must_use]
    pub fn get(&self, range: Range<usize>) -> Option<String> {
        if range.start > range.end || range.end > self.len() {
            return None;
        }
        let first = self.paragraph_at(range.start)?;
        let mut text = String::with_capacity(range.len());
        for paragraph in self.paragraphs.get(first..)? {
            if paragraph.start > range.end {
                break;
            }
            if paragraph.start > range.start {
                text.push('\n');
            }
            let from = range.start.saturating_sub(paragraph.start);
            let to = range.end.min(paragraph.end()) - paragraph.start;
            text.push_str(paragraph.text.get(from..to)?);
        }
        Some(text)
    }

    /// The index of the paragraph that holds the byte `at`, or whose line feed it is: the last
    /// that starts at or before it.
    fn paragraph_at(&self, at: usize) -> Option<usize> {
        self.paragraphs
            .partition_point(|paragraph| paragraph.start <= at)
            .checked_sub(1)
    }

    /// The position of the body's text at the byte `byte` of the text, at the start of the
    /// character that holds it; a byte past the text's end gives the end of its last paragraph.
    #[must_use]
    pub fn position(&self, byte: usize) -> Option<EditPosition> {
        let last = self.paragraphs.last()?;
        if byte > self.len() {
            return Some(EditPosition::new(
                last.key,
                last.text.len(),
                Affinity::Before,
            ));
        }
        let paragraph = self.paragraphs.get(self.paragraph_at(byte)?)?;
        let offset = char_start(&paragraph.text, byte - paragraph.start);
        Some(EditPosition::new(paragraph.key, offset, Affinity::After))
    }

    /// The byte of the text at the position `position` of the body's text, the text's end for
    /// a position of no paragraph of it.
    #[must_use]
    pub fn offset(&self, position: EditPosition) -> usize {
        self.held_offset(position).unwrap_or_else(|| self.len())
    }

    /// The byte of the text at the position `position` of the body's text; none for a position
    /// of no paragraph of it.
    #[must_use]
    pub fn held_offset(&self, position: EditPosition) -> Option<usize> {
        let paragraph = self.paragraphs.get(*self.index.get(&position.paragraph)?)?;
        Some(paragraph.start + position.offset.min(paragraph.text.len()))
    }

    /// The UTF-16 offset of the byte `byte`, at the start of the character that holds it.
    #[must_use]
    pub fn utf16(&self, byte: usize) -> usize {
        let byte = byte.min(self.len());
        let Some(paragraph) = self
            .paragraph_at(byte)
            .and_then(|at| self.paragraphs.get(at))
        else {
            return 0;
        };
        let local = char_start(&paragraph.text, byte - paragraph.start);
        paragraph.start_utf16
            + paragraph
                .text
                .get(..local)
                .map_or(0, |text| text.encode_utf16().count())
    }

    /// The byte of the UTF-16 offset `utf16`, at the start of the first character that starts
    /// at or after it, or the text's end.
    #[must_use]
    pub fn utf8(&self, utf16: usize) -> usize {
        if utf16 >= self.len_utf16() {
            return self.len();
        }
        let at = self
            .paragraphs
            .partition_point(|paragraph| paragraph.start_utf16 <= utf16)
            .saturating_sub(1);
        self.paragraphs.get(at).map_or(0, |paragraph| {
            paragraph.start + utf8_of_utf16(&paragraph.text, utf16 - paragraph.start_utf16)
        })
    }
}

impl fmt::Display for FlatText {
    /// The whole text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, paragraph) in self.paragraphs.iter().enumerate() {
            if index > 0 {
                f.write_char('\n')?;
            }
            f.write_str(&paragraph.text)?;
            work::count(
                Counter::TextBytesRebuilt,
                paragraph.text.len() + usize::from(index > 0),
            );
        }
        Ok(())
    }
}

/// The one stretch of the flat text that differs between two versions of the body (**Flat text
/// change**): the bytes from `start` to `old_end` of the earlier text gave way to the bytes from
/// `start` to `new_end` of the later one, and the text before and after the stretch is the same
/// in both. A version that another writer made, such as another person in the live room, moves
/// the places of the earlier text through it, so that the reader's caret, the scroll anchor and
/// the other people's carets keep their text. Two edits apart in one version make one stretch
/// from the first to the last, whose places go to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlatTextChange {
    /// Where the stretch starts in both texts.
    pub start: usize,
    /// Where it ends in the earlier text.
    pub old_end: usize,
    /// Where it ends in the later text.
    pub new_end: usize,
}

impl FlatTextChange {
    /// The stretch that differs between `earlier` and `later`: the longest same text at their
    /// start and then at their end, each at boundaries of the characters, not overlapping.
    #[must_use]
    pub fn between(earlier: &FlatText, later: &FlatText) -> Self {
        let old = earlier.get(0..earlier.len()).unwrap_or_default();
        let new = later.get(0..later.len()).unwrap_or_default();
        Self::of_texts(&old, &new)
    }

    /// The stretch that differs between the texts `old` and `new`.
    fn of_texts(old: &str, new: &str) -> Self {
        let mut start = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(start) {
            start -= 1;
        }
        let most = old.len().min(new.len()) - start;
        let mut same_end = old
            .bytes()
            .rev()
            .zip(new.bytes().rev())
            .take(most)
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(old.len() - same_end) {
            same_end -= 1;
        }
        Self {
            start,
            old_end: old.len() - same_end,
            new_end: new.len() - same_end,
        }
    }

    /// The place of the later text that holds the byte `at` of the earlier one: the same byte
    /// before the stretch, the same text after it, and the stretch's new end for a byte in the
    /// stretch, the first character that the change left.
    #[must_use]
    pub const fn map(&self, at: usize) -> usize {
        if at <= self.start {
            at
        } else if at >= self.old_end {
            at - self.old_end + self.new_end
        } else {
            self.new_end
        }
    }
}

/// The text of the paragraph `key` of `source`, its length in UTF-16 code units and its counts,
/// or none when the source cannot read it.
fn read(source: &SourceDocument, key: NodeKey) -> Option<(Arc<str>, usize, WordCount)> {
    let text: Arc<str> = Arc::from(source.text(key).ok()?.text());
    work::count(Counter::TextBytesRebuilt, text.len());
    let mut words = WordCount::default();
    words.add_paragraph(&text);
    let len_utf16 = text.encode_utf16().count();
    Some((text, len_utf16, words))
}

/// The start of the character of `text` that holds the byte `at`, or the text's end.
pub(crate) fn char_start(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The byte of `text` of the first character that starts at or after its UTF-16 offset
/// `utf16`, or its end.
pub(crate) fn utf8_of_utf16(text: &str, utf16: usize) -> usize {
    let mut counted = 0;
    for (at, ch) in text.char_indices() {
        if counted >= utf16 {
            return at;
        }
        counted += ch.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use f_office::transaction::{
        Affinity, Edit, EditPosition, EditRange, HistoryMode, NewTable, NodeKey, SourceDocument,
    };
    use f_office::{Options, PreparedDocument};

    use super::FlatText;
    use crate::doc::build_sample_docx;

    /// The source of a document of the paragraphs `texts`.
    fn source(texts: &[&str]) -> SourceDocument {
        let texts: Vec<String> = texts.iter().map(|&text| text.to_owned()).collect();
        let bytes = build_sample_docx(&texts).unwrap();
        PreparedDocument::open(&bytes, &Options::default())
            .and_then(|prepared| prepared.source_document())
            .unwrap()
    }

    /// The position at the byte `byte` of the whole text of `source`, by a walk over its
    /// paragraphs.
    fn walked_position(source: &SourceDocument, byte: usize) -> Option<EditPosition> {
        let mut remaining = byte;
        let mut last = None;
        for key in source.paragraphs() {
            let read = source.text(key).unwrap();
            let text = read.text();
            if remaining <= text.len() {
                let mut offset = remaining;
                while !text.is_char_boundary(offset) {
                    offset -= 1;
                }
                return Some(EditPosition::new(key, offset, Affinity::After));
            }
            remaining -= text.len() + 1;
            last = Some(EditPosition::new(key, text.len(), Affinity::Before));
        }
        last
    }

    /// Checks every answer of `flat` against the whole text of `source`.
    fn check_answers(flat: &FlatText, source: &SourceDocument) {
        let text = source.plain_text(None);
        assert_eq!(flat.to_string(), text);
        assert_eq!(flat.word_count(), source.word_count(None));
        assert_eq!(flat.len(), text.len());
        let units: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(flat.len_utf16(), units.len());
        for byte in 0..=text.len() + 2 {
            assert_eq!(
                flat.position(byte),
                walked_position(source, byte),
                "byte {byte}"
            );
            let mut at = byte.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            assert_eq!(
                flat.utf16(byte),
                text[..at].encode_utf16().count(),
                "byte {byte}"
            );
            for end in byte..=text.len() + 1 {
                assert_eq!(flat.get(byte..end), text.get(byte..end).map(str::to_owned));
            }
        }
        for unit in 0..=units.len() + 1 {
            assert_eq!(
                flat.utf8(unit),
                super::utf8_of_utf16(&text, unit),
                "unit {unit}"
            );
        }
        let mut start = 0;
        for key in source.paragraphs() {
            let len = source.text(key).unwrap().text().len();
            for offset in 0..=len + 1 {
                let position = EditPosition::new(key, offset, Affinity::After);
                assert_eq!(flat.offset(position), start + offset.min(len));
            }
            start += len + 1;
        }
    }

    #[test]
    fn answers_as_the_whole_text_at_every_offset() {
        let source = source(&["Head", "a\u{1f600}b", "\u{65e5}\u{672c}\u{8a9e}", "", "end"]);
        check_answers(&FlatText::of(&source), &source);
    }

    #[test]
    fn adds_the_new_characters_of_the_paragraphs_that_an_edit_changed() {
        let mut source = source(&["Head", "日本", "語"]);
        let flat = FlatText::of(&source);
        let mut seen = std::collections::HashSet::new();
        assert!(flat.add_new_characters(None, &mut seen));
        assert_eq!(seen.len(), 3);
        assert!(!flat.add_new_characters(None, &mut seen));
        let third = source.paragraphs()[2];
        let at = |offset| EditPosition::new(third, offset, Affinity::After);
        let before = source.version();
        let commit = source
            .apply(
                &[Edit::ReplaceText {
                    range: EditRange::new(at(3), at(3)),
                    text: "かな abc".to_owned(),
                }],
                None,
                HistoryMode::New,
            )
            .unwrap();
        let next = flat
            .followed(before, &source, &[Arc::clone(&commit.changes)])
            .unwrap();
        // Only the third paragraph is read again: a character of the second that `seen`
        // forgot is not added again, and the new kana are.
        seen.remove(&'日');
        assert!(next.add_new_characters(Some(&flat), &mut seen));
        assert!(!seen.contains(&'日'));
        assert!(seen.contains(&'か') && seen.contains(&'な') && !seen.contains(&'a'));
        assert!(!next.add_new_characters(Some(&flat), &mut seen));
    }

    #[test]
    fn follows_each_edit_as_a_new_read_of_the_source() {
        let mut source = source(&["Head", "alpha beta", "gamma", "delta"]);
        let mut flat = FlatText::of(&source);
        let paragraph =
            |source: &SourceDocument, index: usize| -> NodeKey { source.paragraphs()[index] };
        let at = |key, offset| EditPosition::new(key, offset, Affinity::After);
        let mut step = |source: &mut SourceDocument, edit: Option<Edit>| {
            let before = source.version();
            let commit = match edit {
                Some(edit) => source.apply(&[edit], None, HistoryMode::New).unwrap(),
                None => source.undo().unwrap(),
            };
            let next = flat
                .followed(before, source, &[Arc::clone(&commit.changes)])
                .unwrap();
            assert_eq!(next, FlatText::of(source));
            check_answers(&next, source);
            flat = next;
        };
        // Typing in a paragraph, Enter, and Backspace at the start of a paragraph.
        let second = paragraph(&source, 1);
        let edit = Edit::ReplaceText {
            range: EditRange::new(at(second, 5), at(second, 5)),
            text: " typed".to_owned(),
        };
        step(&mut source, Some(edit));
        step(
            &mut source,
            Some(Edit::SplitParagraph { at: at(second, 3) }),
        );
        let (first, second) = (paragraph(&source, 1), paragraph(&source, 2));
        step(&mut source, Some(Edit::MergeParagraphs { first, second }));
        // A replacement across paragraphs, which removes the paragraphs between.
        let (from, to) = (paragraph(&source, 1), paragraph(&source, 3));
        let edit = Edit::ReplaceText {
            range: EditRange::new(at(from, 2), at(to, 2)),
            text: "x".to_owned(),
        };
        step(&mut source, Some(edit));
        // A table, typing in its cell, its removal, and an undo of the removal.
        let last = paragraph(&source, source.paragraphs().len() - 1);
        let edit = Edit::InsertTable {
            at: at(last, 0),
            table: NewTable::new(2, 2, 4000),
        };
        step(&mut source, Some(edit));
        let cells = source.paragraphs();
        let cell = cells[cells.len() - 3];
        let edit = Edit::ReplaceText {
            range: EditRange::new(at(cell, 0), at(cell, 0)),
            text: "cell".to_owned(),
        };
        step(&mut source, Some(edit));
        step(&mut source, Some(Edit::DeleteTable { table: cell }));
        step(&mut source, None);
    }

    #[test]
    fn reads_every_paragraph_again_after_a_version_that_it_did_not_hold() {
        let mut source = source(&["Head", "alpha"]);
        let flat = FlatText::of(&source);
        let key = source.paragraphs()[1];
        let at = EditPosition::new(key, 0, Affinity::After);
        let edit = Edit::ReplaceText {
            range: EditRange::new(at, at),
            text: "new ".to_owned(),
        };
        let skipped = source.version();
        source
            .apply(std::slice::from_ref(&edit), None, HistoryMode::New)
            .unwrap();
        let before = source.version();
        let commit = source.apply(&[edit], None, HistoryMode::New).unwrap();
        assert_ne!(skipped, before);
        let next = flat.followed(before, &source, &[commit.changes]).unwrap();
        assert_eq!(next, FlatText::of(&source));
        // It holds the current version: nothing to follow.
        assert_eq!(next.followed(before, &source, &[]), None);
    }

    #[test]
    fn follows_a_composition_and_its_end_within_one_version() {
        let mut source = source(&["Head", "alpha"]);
        let flat = FlatText::of(&source);
        let key = source.paragraphs()[1];
        let at = EditPosition::new(key, 5, Affinity::After);
        let version = source.version();
        let composed = source
            .compose(&[Edit::ReplaceText {
                range: EditRange::new(at, at),
                text: "\u{306b}\u{307b}".to_owned(),
            }])
            .unwrap();
        assert_eq!(source.version(), version);
        let shown = flat
            .followed(version, &source, &[composed.changes])
            .unwrap();
        assert_eq!(shown, FlatText::of(&source));
        assert_eq!(shown.to_string(), "Head\nalpha\u{306b}\u{307b}");
        let ended = source.end_composition().unwrap();
        let back = shown.followed(version, &source, &[ended.changes]).unwrap();
        assert_eq!(
            (back.to_string(), back == flat),
            ("Head\nalpha".to_owned(), true)
        );
    }

    #[test]
    fn a_change_keeps_the_places_before_and_after_it() {
        use super::FlatTextChange;
        // Text typed above the reader's place moves it by its length.
        let typed = FlatTextChange::of_texts("one\ntwo", "one\nnew\ntwo");
        assert_eq!((typed.start, typed.old_end, typed.new_end), (4, 4, 8));
        assert_eq!(typed.map(2), 2);
        assert_eq!(typed.map(5), 9);
        // A deleted place goes to the first character that the deletion left.
        let deleted = FlatTextChange::of_texts("abcdef", "abf");
        assert_eq!(deleted.map(3), 2);
        assert_eq!(deleted.map(5), 2);
        assert_eq!(deleted.map(6), 3);
        // A repeated letter does not let the same start and end overlap.
        let repeated = FlatTextChange::of_texts("aa", "aaa");
        assert_eq!(
            (repeated.start, repeated.old_end, repeated.new_end),
            (2, 2, 3)
        );
        // The stretch keeps to the boundaries of the characters.
        let wide = FlatTextChange::of_texts("x\u{e9}y", "x\u{e8}y");
        assert_eq!((wide.start, wide.old_end, wide.new_end), (1, 3, 3));
    }
}
