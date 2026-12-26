//! The item sources: what each display list item of a laid-out page shows of the document,
//! from which an output builds the logical structure of a tagged PDF.

use std::num::NonZeroU32;

use crate::body::ParagraphId;
use crate::params::BODY_TEXT_OUTLINE_LEVEL;
use crate::props::ParaProps;

/// What one display list item of a page shows of the document (**item source**).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ItemSource {
    /// Something that no paragraph of the body, header or footer gives the page: a floating
    /// drawing, the text of a text box or a note, or a part of a table row that goes on from an
    /// earlier page.
    #[default]
    Other,
    /// A decoration of the page that shows no text of the document: a fill, a border, a rule
    /// or the page's color.
    Decoration,
    /// A part of a paragraph of the body.
    Paragraph(ShownParagraph),
    /// An item of the page's header.
    Header,
    /// An item of the page's footer.
    Footer,
}

/// The paragraph of the body that an item shows a part of, with what its properties say of its
/// place in the document's structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ShownParagraph {
    /// The paragraph.
    pub paragraph: ParagraphId,
    /// The part of the paragraph that the item shows.
    pub part: ParagraphPart,
    /// The paragraph's outline level (`w:outlineLvl`), counted from 0, when it is a level of
    /// the outline and not the level of body text.
    pub outline_level: Option<u8>,
    /// The paragraph's place in a list, when it has a number of a list's level.
    pub list: Option<ListPlace>,
}

/// The part of a paragraph that an item shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParagraphPart {
    /// The number or bullet of its list's level, alone.
    Label,
    /// Its text, or its text together with its number.
    Text,
}

/// The place of a paragraph in a list: the list instance and the level of its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ListPlace {
    /// The ID of the list instance (`w:numId`).
    pub list: NonZeroU32,
    /// The level of the paragraph's number (`w:ilvl`), counted from 0.
    pub level: u8,
}

impl ShownParagraph {
    /// The text of the paragraph `paragraph` of the properties `props`, which the layout
    /// resolved.
    pub(crate) fn text_of(paragraph: ParagraphId, props: &ParaProps) -> Self {
        let outline_level = props
            .outline_level
            .filter(|level| *level < BODY_TEXT_OUTLINE_LEVEL);
        let level = props
            .numbering_level
            .and_then(crate::props::ListLevel::index)
            .and_then(|index| u8::try_from(index).ok());
        let list = props
            .numbering
            .and_then(crate::props::ListRef::id)
            .zip(level)
            .map(|(list, level)| ListPlace { list, level });
        Self {
            paragraph,
            part: ParagraphPart::Text,
            outline_level,
            list,
        }
    }
}

impl ItemSource {
    /// The source with the part `part` of its paragraph, when it is a paragraph's; any other
    /// source as it is.
    #[must_use]
    pub(crate) const fn with_part(self, part: ParagraphPart) -> Self {
        match self {
            Self::Paragraph(shown) => Self::Paragraph(ShownParagraph { part, ..shown }),
            other => other,
        }
    }

    /// The source of an item that holds the items of the sources `sources`, such as the group
    /// of a table cell's items: the text of the first paragraph among them, else a decoration
    /// when every one is a decoration, else another source.
    pub(crate) fn of_group(sources: &[Self]) -> Self {
        if let Some(paragraph) = sources
            .iter()
            .find(|source| matches!(source, Self::Paragraph(_)))
        {
            return paragraph.with_part(ParagraphPart::Text);
        }
        if !sources.is_empty() && sources.iter().all(|source| *source == Self::Decoration) {
            return Self::Decoration;
        }
        Self::Other
    }
}
