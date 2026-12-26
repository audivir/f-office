//! The content of a story as both sides of the bridge read it: its blocks, each paragraph as
//! the runs of its characters with their marks and as the properties of the paragraph and of
//! its mark, and each table by its ID. The edit engine's source gives it through its readers,
//! and the shared document through its texts and maps, so that the bridge compares the two
//! sides in one form.

use std::collections::BTreeMap;

use f_office::LinkTarget;
use f_office::transaction::{ParagraphElements, PropertyElement, TextSpan};

/// The keys and values of the marks of one character, or of the properties of a paragraph.
pub(crate) type Marks = BTreeMap<String, String>;

/// The paragraph mark: the character that ends each paragraph of a story's text.
pub(crate) const PARAGRAPH_MARK: char = '\u{2029}';

/// The character that stands for a table in a story's text.
pub(crate) const TABLE_MARK: char = '\u{E000}';

/// The key of the mark of the hyperlink that holds a character.
pub(crate) const LINK: &str = "k";

/// The key of the mark of the element that a character stands for, such as a picture.
pub(crate) const OBJECT: &str = "o";

/// The key of the mark of a paragraph mark that names its paragraph.
pub(crate) const PARAGRAPH_ID: &str = "pid";

/// The key of the mark of a table's character that names its table.
pub(crate) const TABLE_ID: &str = "tid";

/// The prefix of the key of a property of a paragraph (`w:pPr`).
pub(crate) const PARAGRAPH_KEY: &str = "p:";

/// The prefix of the key of a property of a paragraph's mark (`w:pPr/w:rPr`).
pub(crate) const MARK_KEY: &str = "m:";

/// The separator of the parts of the value of a link mark.
const LINK_SEPARATOR: char = '\u{1f}';

/// Characters of one story with the same marks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) chars: Vec<char>,
    pub(crate) marks: Marks,
}

/// A paragraph: its ID in the shared document, when its mark has one, the runs of its
/// characters and its properties, of the paragraph by the key prefix [`PARAGRAPH_KEY`] and of
/// its mark by [`MARK_KEY`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Paragraph {
    pub(crate) id: Option<String>,
    pub(crate) runs: Vec<Run>,
    pub(crate) properties: Marks,
}

impl Paragraph {
    /// Its characters, in their order.
    pub(crate) fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.runs.iter().flat_map(|run| run.chars.iter().copied())
    }

    /// The number of its characters.
    pub(crate) fn len(&self) -> usize {
        self.runs.iter().map(|run| run.chars.len()).sum()
    }

    /// The marks of each of its characters, in their order.
    pub(crate) fn char_marks(&self) -> Vec<&Marks> {
        self.runs
            .iter()
            .flat_map(|run| std::iter::repeat_n(&run.marks, run.chars.len()))
            .collect()
    }

    /// Adds characters with `marks`, joined to the last run when its marks are the same.
    pub(crate) fn push(&mut self, chars: impl IntoIterator<Item = char>, marks: Marks) {
        let chars: Vec<char> = chars.into_iter().collect();
        if chars.is_empty() {
            return;
        }
        match self.runs.last_mut() {
            Some(last) if last.marks == marks => last.chars.extend(chars),
            _ => self.runs.push(Run { chars, marks }),
        }
    }
}

/// A block of a story.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BlockContent {
    Paragraph(Paragraph),
    /// A table, by its ID in the shared document; none for a table of the source that the
    /// shared document does not hold yet.
    Table(Option<String>),
}

impl BlockContent {
    /// Its characters in its story's text: a paragraph's characters and its mark, or a table's
    /// character.
    pub(crate) fn story_chars(&self) -> Vec<char> {
        match self {
            Self::Paragraph(paragraph) => {
                let mut chars: Vec<char> = paragraph.chars().collect();
                chars.push(PARAGRAPH_MARK);
                chars
            }
            Self::Table(_) => vec![TABLE_MARK],
        }
    }

    /// The number of its characters in its story's text.
    pub(crate) fn story_len(&self) -> usize {
        match self {
            Self::Paragraph(paragraph) => paragraph.len() + 1,
            Self::Table(_) => 1,
        }
    }
}

/// What a block is, without its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockKind {
    Paragraph,
    Table,
}

impl BlockContent {
    /// What it is.
    pub(crate) const fn kind(&self) -> BlockKind {
        match self {
            Self::Paragraph(_) => BlockKind::Paragraph,
            Self::Table(_) => BlockKind::Table,
        }
    }

    /// Its items in the form that the edit engine holds: each character of a paragraph with
    /// the markup of the object that it stands for, then the paragraph's end, or the table.
    pub(crate) fn items(&self) -> Vec<Item> {
        match self {
            Self::Paragraph(paragraph) => {
                let mut items: Vec<Item> = paragraph
                    .runs
                    .iter()
                    .flat_map(|run| {
                        let object = run.marks.get(OBJECT);
                        run.chars
                            .iter()
                            .map(move |ch| Item::Char(*ch, object.cloned()))
                    })
                    .collect();
                items.push(Item::End);
                items
            }
            Self::Table(id) => vec![Item::Table(id.clone())],
        }
    }
}

/// One item of a story in the form that the edit engine holds (**Story item**): a character
/// of a paragraph's text with the markup of the object that it stands for, if any, the end of
/// a paragraph, which every paragraph of the engine has, or a table by its ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Char(char, Option<String>),
    End,
    Table(Option<String>),
}

/// The items of `blocks`, one block after the other.
pub(crate) fn items_of(blocks: &[BlockContent]) -> Vec<Item> {
    blocks.iter().flat_map(BlockContent::items).collect()
}

/// Adds to `blocks`, which stand between the block `previous` and the block `next` of their
/// story, the empty paragraphs that the edit engine holds where the shared document has none:
/// one between two tables, one after a table that ends the story, and one in a story that holds
/// nothing. A story of the shared document may come to such a form when copies delete the
/// paragraphs there at once, and every copy reads it the same way.
pub(crate) fn complete(
    previous: Option<BlockKind>,
    blocks: Vec<BlockContent>,
    next: Option<BlockKind>,
) -> Vec<BlockContent> {
    let mut completed = Vec::with_capacity(blocks.len() + 1);
    let mut last = previous;
    for block in blocks {
        if last == Some(BlockKind::Table) && block.kind() == BlockKind::Table {
            completed.push(BlockContent::Paragraph(Paragraph::default()));
        }
        last = Some(block.kind());
        completed.push(block);
    }
    let ends_open = matches!(
        (last, next),
        (Some(BlockKind::Table), None | Some(BlockKind::Table)) | (None, None)
    );
    if ends_open {
        completed.push(BlockContent::Paragraph(Paragraph::default()));
    }
    completed
}

/// The value of the link mark of a character in the hyperlink `target` with the tip `tooltip`.
pub(crate) fn link_value(target: &LinkTarget, tooltip: Option<&str>) -> String {
    let (kind, address) = match target {
        LinkTarget::External(address) => ('e', address.as_str()),
        LinkTarget::Bookmark(name) => ('b', name.as_str()),
        _ => ('e', ""),
    };
    format!("{kind}{address}{LINK_SEPARATOR}{}", tooltip.unwrap_or(""))
}

/// The hyperlink of the link mark `value`: where it goes and its tip.
pub(crate) fn link_of(value: &str) -> Option<(LinkTarget, Option<String>)> {
    let (head, tooltip) = value.split_once(LINK_SEPARATOR)?;
    let mut chars = head.chars();
    let kind = chars.next()?;
    let address = chars.as_str().to_owned();
    let target = match kind {
        'e' => LinkTarget::External(address),
        'b' => LinkTarget::Bookmark(address),
        _ => return None,
    };
    let tooltip = (!tooltip.is_empty()).then(|| tooltip.to_owned());
    Some((target, tooltip))
}

/// Whether `markup` is a tab or a break with no attribute, which a text edit writes for the
/// character `ch` of its text.
fn plain_object(markup: &str, ch: char) -> bool {
    let local = match ch {
        '\t' => "tab",
        '\n' => "br",
        _ => return false,
    };
    markup
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix("/>"))
        .and_then(|name| name.split_once(':'))
        .is_some_and(|(prefix, own)| !prefix.contains(' ') && own == local)
}

/// The marks of the characters of the text span `span`.
fn span_marks(span: &TextSpan, chars: &[char]) -> Marks {
    let mut marks: Marks = span
        .run
        .iter()
        .map(|element| (element.name.clone(), element.xml.clone()))
        .collect();
    if let Some(link) = &span.link {
        marks.insert(
            LINK.to_owned(),
            link_value(&link.target, link.tooltip.as_deref()),
        );
    }
    if let (Some(markup), [ch]) = (&span.object, chars)
        && !plain_object(markup, *ch)
    {
        marks.insert(OBJECT.to_owned(), markup.clone());
    }
    marks
}

/// The properties of a paragraph as keys: its own by [`PARAGRAPH_KEY`] and its mark's by
/// [`MARK_KEY`].
pub(crate) fn property_keys(own: &[PropertyElement], mark: &[PropertyElement]) -> Marks {
    let keyed = |prefix: &str, elements: &[PropertyElement]| {
        elements
            .iter()
            .map(|element| (format!("{prefix}{}", element.name), element.xml.clone()))
            .collect::<Vec<_>>()
    };
    keyed(PARAGRAPH_KEY, own)
        .into_iter()
        .chain(keyed(MARK_KEY, mark))
        .collect()
}

/// The paragraph that the elements `elements` of the source give.
pub(crate) fn paragraph_of(elements: &ParagraphElements) -> Paragraph {
    let mut paragraph = Paragraph {
        id: None,
        runs: Vec::new(),
        properties: property_keys(&elements.properties, &elements.mark),
    };
    let text = elements.text.as_str();
    let mut at = 0;
    for span in &elements.spans {
        if span.range.start > at
            && let Some(gap) = text.get(at..span.range.start)
        {
            paragraph.push(gap.chars(), Marks::new());
        }
        let start = span.range.start.max(at);
        if let Some(piece) = text.get(start..span.range.end) {
            let chars: Vec<char> = piece.chars().collect();
            let marks = span_marks(span, &chars);
            paragraph.push(chars, marks);
        }
        at = at.max(span.range.end);
    }
    if let Some(rest) = text.get(at..) {
        paragraph.push(rest.chars(), Marks::new());
    }
    paragraph
}

#[cfg(test)]
mod tests {
    use f_office::LinkTarget;

    use super::{link_of, link_value, plain_object};

    #[test]
    fn a_link_mark_keeps_its_target_and_its_tip() {
        let external = LinkTarget::External("https://example.com/#a".to_owned());
        let value = link_value(&external, Some("tip"));
        assert_eq!(link_of(&value), Some((external, Some("tip".to_owned()))));
        let bookmark = LinkTarget::Bookmark("here".to_owned());
        assert_eq!(
            link_of(&link_value(&bookmark, None)),
            Some((bookmark, None))
        );
    }

    #[test]
    fn only_a_tab_and_a_break_without_attributes_are_plain() {
        assert!(plain_object("<w:tab/>", '\t'));
        assert!(plain_object("<w:br/>", '\n'));
        assert!(!plain_object(r#"<w:br w:type="page"/>"#, '\n'));
        assert!(!plain_object("<w:cr/>", '\n'));
        assert!(!plain_object("<w:tab/>", '\n'));
    }
}
