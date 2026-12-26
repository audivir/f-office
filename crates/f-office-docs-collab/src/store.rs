//! Where the shared document keeps a document in Loro. The body is the root text `body`, and
//! the properties of its paragraphs are maps in the root map `paragraphs`, one for each
//! paragraph's ID. A paragraph is its characters and then its paragraph mark, which carries the
//! paragraph's ID as a mark; a table is one character that carries the table's ID, and its grid
//! is a map in the root map `tables`. The properties of a run are marks of its characters, one
//! for each child of its properties, by the child's qualified name. A table cell's story is a
//! text and a map of paragraphs of the same form in the cell's map.

use std::ops::Range;

use loro::cursor::PosType;
use loro::{
    Container, ExpandType, LoroDoc, LoroMap, LoroText, LoroValue, StyleConfig, StyleConfigMap,
    TextDelta, ValueOrContainer,
};

use crate::CollabError;
use crate::content::{
    BlockContent, LINK, Marks, OBJECT, PARAGRAPH_ID, PARAGRAPH_MARK, Paragraph, TABLE_ID,
    TABLE_MARK,
};
use crate::diff::{Change, diff, differing_stretches};

/// The root text of the body.
pub(crate) const BODY: &str = "body";

/// The root map of the properties of the body's paragraphs.
pub(crate) const BODY_PARAGRAPHS: &str = "paragraphs";

/// The root map of the tables.
pub(crate) const TABLES: &str = "tables";

/// The root map of the document's own values.
pub(crate) const META: &str = "meta";

/// The key of a story's text in the map that holds the story.
pub(crate) const STORY_TEXT: &str = "text";

/// The key of a story's map of paragraphs in the map that holds the story.
pub(crate) const STORY_PARAGRAPHS: &str = "paragraphs";

/// Sets the expansion of the marks of `doc`: the marks of a run's properties grow over the text
/// typed after them, as typing at the end of bold text in Word makes bold text, and the marks
/// of a link, an object, a paragraph's ID and a table's ID never grow.
pub(crate) fn configure(doc: &LoroDoc) {
    let mut styles = StyleConfigMap::new();
    for key in [LINK, OBJECT, PARAGRAPH_ID, TABLE_ID] {
        styles.insert(
            key.into(),
            StyleConfig {
                expand: ExpandType::None,
            },
        );
    }
    doc.config_text_style(styles);
    doc.config_default_text_style(Some(StyleConfig {
        expand: ExpandType::After,
    }));
}

/// A story of the shared document: its text and the map of its paragraphs' properties.
#[derive(Clone, Debug)]
pub(crate) struct Story {
    pub(crate) text: LoroText,
    pub(crate) paragraphs: LoroMap,
}

impl Story {
    /// The body of `doc`.
    pub(crate) fn body(doc: &LoroDoc) -> Self {
        Self {
            text: doc.get_text(BODY),
            paragraphs: doc.get_map(BODY_PARAGRAPHS),
        }
    }

    /// The story that the map `holder` holds, made when it has none.
    pub(crate) fn ensure_in(holder: &LoroMap) -> Result<Self, CollabError> {
        Ok(Self {
            text: holder.ensure_mergeable_text(STORY_TEXT)?,
            paragraphs: holder.ensure_mergeable_map(STORY_PARAGRAPHS)?,
        })
    }

    /// The story that the map `holder` holds, if any.
    pub(crate) fn in_map(holder: &LoroMap) -> Option<Self> {
        Some(Self {
            text: text_at(holder, STORY_TEXT)?,
            paragraphs: map_at(holder, STORY_PARAGRAPHS)?,
        })
    }

    /// The number of characters of its text.
    pub(crate) fn len(&self) -> usize {
        self.text.len_unicode()
    }

    /// Its blocks whose characters are `range` of its text, which starts and ends at blocks.
    pub(crate) fn read(&self, range: Range<usize>) -> Result<Vec<BlockContent>, CollabError> {
        let mut blocks = Vec::new();
        let mut paragraph = Paragraph::default();
        for item in self
            .text
            .slice_delta(range.start, range.end, PosType::Unicode)?
        {
            let TextDelta::Insert { insert, attributes } = item else {
                continue;
            };
            let attributes = attributes.unwrap_or_default();
            let run_marks = run_marks(&attributes);
            for ch in insert.chars() {
                match ch {
                    PARAGRAPH_MARK => {
                        let mut done = std::mem::take(&mut paragraph);
                        done.id = string_of(attributes.get(PARAGRAPH_ID));
                        if let Some(id) = &done.id {
                            done.properties = self.properties(id);
                        }
                        blocks.push(BlockContent::Paragraph(done));
                    }
                    TABLE_MARK if attributes.contains_key(TABLE_ID) => {
                        if !paragraph.runs.is_empty() {
                            blocks.push(BlockContent::Paragraph(std::mem::take(&mut paragraph)));
                        }
                        blocks.push(BlockContent::Table(string_of(attributes.get(TABLE_ID))));
                    }
                    _ => paragraph.push([ch], run_marks.clone()),
                }
            }
        }
        if !paragraph.runs.is_empty() {
            blocks.push(BlockContent::Paragraph(paragraph));
        }
        Ok(blocks)
    }

    /// All its blocks.
    pub(crate) fn read_all(&self) -> Result<Vec<BlockContent>, CollabError> {
        self.read(0..self.len())
    }

    /// The properties of the paragraph `id`.
    pub(crate) fn properties(&self, id: &str) -> Marks {
        map_at(&self.paragraphs, id).map_or_else(Marks::new, |map| string_values(&map))
    }

    /// Makes the blocks of the characters from `start` on, `old` as it reads them, the blocks
    /// `new` of the source: the characters that both share stay, the others are deleted and
    /// inserted, then the marks and the properties of the paragraphs that differ are set, and a
    /// new paragraph mark or table character takes a new ID from `ids`. Gives the blocks as
    /// the story holds them now, with their IDs.
    pub(crate) fn write(
        &self,
        start: usize,
        old: &[BlockContent],
        new: &[BlockContent],
        ids: &mut dyn FnMut() -> String,
    ) -> Result<Vec<BlockContent>, CollabError> {
        let old_keys: Vec<Vec<char>> = old.iter().map(stored_chars).collect();
        let new_keys: Vec<Vec<char>> = new.iter().map(BlockContent::story_chars).collect();
        let new_chars = new_keys.concat();
        let mut shift = 0isize;
        for Change {
            old: at,
            delete,
            insert,
        } in block_diff(&old_keys, &new_keys)
        {
            let place = offset(start + at, shift);
            if delete > 0 {
                self.text.delete(place, delete)?;
            }
            let inserted: String = new_chars
                .get(insert.clone())
                .unwrap_or_default()
                .iter()
                .collect();
            if !inserted.is_empty() {
                self.text.insert(place, &inserted)?;
            }
            shift += signed(insert.len()) - signed(delete);
        }
        self.write_marks(start, new, ids)?;
        let written = self.read(start..start + new_chars.len())?;
        for (block, source) in written.iter().zip(new) {
            if let (BlockContent::Paragraph(stored), BlockContent::Paragraph(wanted)) =
                (block, source)
                && let Some(id) = &stored.id
            {
                self.write_properties(id, &stored.properties, &wanted.properties)?;
            }
        }
        self.read(start..start + new_chars.len())
    }

    /// Sets the marks of the characters from `start` on, which hold the characters of `new`,
    /// to the marks of `new`, and gives each paragraph mark and table character without an ID a
    /// new one from `ids`.
    fn write_marks(
        &self,
        start: usize,
        new: &[BlockContent],
        ids: &mut dyn FnMut() -> String,
    ) -> Result<(), CollabError> {
        let length: usize = new.iter().map(BlockContent::story_len).sum();
        let stored = self.char_attributes(start..start + length)?;
        let wanted = wanted_marks(new);
        self.write_ids(start, &stored, ids)?;
        for key in written_keys(&stored, &wanted) {
            let target: Vec<Option<Option<&String>>> = wanted
                .iter()
                .map(|marks| marks.map(|marks| marks.get(key)))
                .collect();
            let current: Vec<Option<Option<&String>>> = target
                .iter()
                .zip(&stored)
                .map(|(target, (_, attributes))| target.map(|_| attributes.get(key)))
                .collect();
            for (from, to) in differing_stretches(&current, &target) {
                let range = start + from..start + to;
                match target.get(from).copied().flatten().flatten() {
                    Some(value) => self.text.mark(range, key, value.as_str())?,
                    None => self.text.unmark(range, key)?,
                }
            }
        }
        Ok(())
    }

    /// Gives each paragraph mark and table character from `start` on, `stored` as the text
    /// holds them, that has no ID a new one from `ids`.
    fn write_ids(
        &self,
        start: usize,
        stored: &[(char, Marks)],
        ids: &mut dyn FnMut() -> String,
    ) -> Result<(), CollabError> {
        for (index, (ch, attributes)) in stored.iter().enumerate() {
            let key = match *ch {
                PARAGRAPH_MARK => PARAGRAPH_ID,
                TABLE_MARK => TABLE_ID,
                _ => continue,
            };
            if !attributes.contains_key(key) {
                let at = start + index;
                self.text.mark(at..at + 1, key, ids())?;
            }
        }
        Ok(())
    }

    /// Each character of `range` of the text with its marks that have a value.
    fn char_attributes(&self, range: Range<usize>) -> Result<Vec<(char, Marks)>, CollabError> {
        let mut chars = Vec::with_capacity(range.len());
        for item in self
            .text
            .slice_delta(range.start, range.end, PosType::Unicode)?
        {
            if let TextDelta::Insert { insert, attributes } = item {
                let marks: Marks = attributes
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|(key, value)| match value {
                        LoroValue::String(value) => Some((key, value.to_string())),
                        _ => None,
                    })
                    .collect();
                chars.extend(insert.chars().map(|ch| (ch, marks.clone())));
            }
        }
        Ok(chars)
    }

    /// Makes the properties of the paragraph `id`, `stored` as it holds them, `wanted`.
    fn write_properties(
        &self,
        id: &str,
        stored: &Marks,
        wanted: &Marks,
    ) -> Result<(), CollabError> {
        if stored == wanted {
            return Ok(());
        }
        let map = self.paragraphs.ensure_mergeable_map(id)?;
        for (key, value) in wanted {
            if stored.get(key) != Some(value) {
                map.insert(key, value.as_str())?;
            }
        }
        for key in stored.keys() {
            if !wanted.contains_key(key) {
                map.delete(key)?;
            }
        }
        Ok(())
    }
}

/// The marks that the characters of `new` are to hold, in their order: the marks of each
/// character of a paragraph's text, and none for each paragraph mark and table character, whose
/// marks are their IDs.
fn wanted_marks(new: &[BlockContent]) -> Vec<Option<&Marks>> {
    let mut wanted = Vec::new();
    for block in new {
        if let BlockContent::Paragraph(paragraph) = block {
            wanted.extend(paragraph.char_marks().into_iter().map(Some));
        }
        wanted.push(None);
    }
    wanted
}

/// The keys of the marks that the characters hold, `stored` as the text holds them, or are to
/// hold, `wanted`, other than the IDs, in the order of their first use.
fn written_keys<'a>(stored: &'a [(char, Marks)], wanted: &[Option<&'a Marks>]) -> Vec<&'a str> {
    let mut keys: Vec<&str> = Vec::new();
    for ((_, attributes), marks) in stored.iter().zip(wanted) {
        let held = attributes
            .keys()
            .filter(|key| !matches!(key.as_str(), PARAGRAPH_ID | TABLE_ID));
        for key in held.chain(marks.iter().flat_map(|marks| marks.keys())) {
            if !keys.contains(&key.as_str()) {
                keys.push(key.as_str());
            }
        }
    }
    keys
}

/// The characters of the block `block` as a story's text holds them: a paragraph without an
/// ID has no paragraph mark.
pub(crate) fn stored_chars(block: &BlockContent) -> Vec<char> {
    match block {
        BlockContent::Paragraph(paragraph) if paragraph.id.is_none() => paragraph.chars().collect(),
        other => other.story_chars(),
    }
}

/// The changes that make the characters of the blocks `new` of the characters of the blocks
/// `old`, each block given by its characters: blocks that both share stay whole, and the
/// characters of the stretches of blocks between them are compared one by one. The places are
/// those of the characters of all the blocks, one after the other.
pub(crate) fn block_diff(old: &[Vec<char>], new: &[Vec<char>]) -> Vec<Change> {
    let starts = |keys: &[Vec<char>]| {
        let mut at = 0;
        let mut starts = Vec::with_capacity(keys.len() + 1);
        for key in keys {
            starts.push(at);
            at += key.len();
        }
        starts.push(at);
        starts
    };
    let (old_starts, new_starts) = (starts(old), starts(new));
    let mut changes = Vec::new();
    for stretch in diff(old, new) {
        let place = |starts: &[usize], index: usize| starts.get(index).copied().unwrap_or(0);
        let old_from = place(&old_starts, stretch.old);
        let new_from = place(&new_starts, stretch.insert.start);
        let left: Vec<char> = old
            .get(stretch.old..stretch.old + stretch.delete)
            .unwrap_or_default()
            .concat();
        let right: Vec<char> = new.get(stretch.insert.clone()).unwrap_or_default().concat();
        changes.extend(diff(&left, &right).into_iter().map(|change| Change {
            old: change.old + old_from,
            delete: change.delete,
            insert: change.insert.start + new_from..change.insert.end + new_from,
        }));
    }
    changes
}

/// The place `at` moved by `shift`.
fn offset(at: usize, shift: isize) -> usize {
    at.saturating_add_signed(shift)
}

/// `value` as a signed count.
pub(crate) fn signed(value: usize) -> isize {
    isize::try_from(value).unwrap_or(isize::MAX)
}

/// The marks of a run's characters among the marks `attributes` of a piece of a text.
fn run_marks<'a>(attributes: impl IntoIterator<Item = (&'a String, &'a LoroValue)>) -> Marks {
    attributes
        .into_iter()
        .filter(|(key, _)| !matches!(key.as_str(), PARAGRAPH_ID | TABLE_ID))
        .filter_map(|(key, value)| match value {
            LoroValue::String(value) => Some((key.clone(), value.to_string())),
            _ => None,
        })
        .collect()
}

/// The string of `value`, if it is one.
pub(crate) fn string_of(value: Option<&LoroValue>) -> Option<String> {
    match value? {
        LoroValue::String(value) => Some(value.to_string()),
        _ => None,
    }
}

/// The values of `map` that are strings, by key.
pub(crate) fn string_values(map: &LoroMap) -> Marks {
    let mut values = Marks::new();
    map.for_each(|key, value| {
        if let ValueOrContainer::Value(LoroValue::String(value)) = value {
            values.insert(key.to_owned(), value.to_string());
        }
    });
    values
}

/// The map at the key `key` of `map`, if any.
pub(crate) fn map_at(map: &LoroMap, key: &str) -> Option<LoroMap> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::Map(found)) => Some(found),
        _ => None,
    }
}

/// The text at the key `key` of `map`, if any.
pub(crate) fn text_at(map: &LoroMap, key: &str) -> Option<LoroText> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::Text(found)) => Some(found),
        _ => None,
    }
}
