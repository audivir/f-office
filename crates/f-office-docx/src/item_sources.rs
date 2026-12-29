//! The item sources: what each display list item of a laid-out page shows of the document,
//! from which an output builds the logical structure of a tagged PDF.

use std::num::NonZeroU32;

use f_office_paint::Item;

use crate::body::ParagraphId;
use crate::layout::CellPlace;
use crate::params::BODY_TEXT_OUTLINE_LEVEL;
use crate::props::ParaProps;
use crate::table_slot::TableSlot;

/// What one display list item of a page shows of the document (**item source**).
///
/// A page's item sources come in the order of a walk of its items that meets each item in turn
/// and, right after a group whose source is [`ItemSource::Group`], the items of the group.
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
    /// A group that the layout made of items that each have a source of their own, such as the
    /// group of a table cell's items under the cell's clip, and that paints on the page itself
    /// ([`f_office_paint::Group::paints_on_page`]): the sources of its items follow its own.
    Group,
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
    /// The table cell that the paragraph lies in, when it lies in one: the innermost cell of a
    /// nested table.
    pub cell: Option<CellPlace>,
    /// The runs of the paragraph whose characters the item shows, when it shows characters of
    /// its runs and not only of its list label: characters of these runs and of no run outside
    /// them, though not of each run between them.
    pub runs: Option<RunRange>,
    /// The language of the characters that the item shows, when it shows characters: the
    /// language of their runs for the kind of their characters, all one.
    pub language: Option<LanguageId>,
    /// The language of the paragraph: that of its paragraph mark, through the mark's own
    /// properties, the paragraph's style chain and the document defaults, else the region's.
    pub paragraph_language: Option<LanguageId>,
}

/// The identifier of a language tag of a layout's text in the layout's languages
/// ([`crate::LaidOut::languages`]) (**language id**). Each glyph carries one, so it counts at
/// most 65,535 tags in two bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LanguageId(TableSlot);

impl LanguageId {
    /// The identifier of the tag in the slot `slot` of the layout's languages.
    pub(crate) const fn new(slot: TableSlot) -> Self {
        Self(slot)
    }

    /// The place of the identifier's tag in the layout's languages, counted from 0.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0.index()
    }
}

/// The runs of a paragraph from a first to a last, by their places among the paragraph's
/// runs, counted from 0 (**Run range**).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RunRange {
    /// The first run.
    pub first: u32,
    /// The last run, at or after the first.
    pub last: u32,
}

impl RunRange {
    /// The run `run` alone.
    #[must_use]
    pub const fn one(run: u32) -> Self {
        Self {
            first: run,
            last: run,
        }
    }

    /// The runs from `first` to `last`, or from `last` to `first` when `last` comes first.
    #[must_use]
    pub fn new(first: u32, last: u32) -> Self {
        Self {
            first: first.min(last),
            last: first.max(last),
        }
    }

    /// The runs that hold these and the run `run`.
    #[must_use]
    pub fn with(self, run: u32) -> Self {
        Self::new(self.first.min(run), self.last.max(run))
    }

    /// Whether these runs hold each run of `other`.
    #[must_use]
    pub const fn holds(self, other: Self) -> bool {
        self.first <= other.first && other.last <= self.last
    }
}

/// The part of a paragraph that an item shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParagraphPart {
    /// The number or bullet of its list's level, alone.
    Label,
    /// Its text, or its text together with its number.
    Text,
    /// A drawing of the paragraph that shows as a figure.
    Figure(FigureId),
}

/// The identifier of a figure of a layout in the layout's figures ([`crate::LaidOut::figures`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FigureId(u32);

impl FigureId {
    /// The identifier of the figure at the place `index` of the layout's figures; none for a
    /// place beyond what an identifier counts.
    pub(crate) fn new(index: usize) -> Option<Self> {
        u32::try_from(index).ok().map(Self)
    }

    /// The place of the figure in the layout's figures, counted from 0.
    #[must_use]
    pub const fn index(self) -> usize {
        // A `u32` always fits a `usize` on the targets that F-Office builds for.
        self.0 as usize
    }
}

/// A drawing of a paragraph of the body that a tagged PDF shows as a figure: a picture or a
/// chart that is not a picture of the paragraph's list label (**Figure**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Figure {
    /// The text that describes the drawing (`wp:docPr/@descr`), when it is not empty.
    pub alt: Option<String>,
}

impl Figure {
    /// The figure of a drawing that the text `alt` describes, when it is not empty.
    pub(crate) fn described_by(alt: Option<&str>) -> Self {
        Self {
            alt: alt.filter(|alt| !alt.is_empty()).map(str::to_owned),
        }
    }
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
    /// resolved, and of the language `paragraph_language`, in the table cell `cell` when it
    /// lies in one.
    pub(crate) fn text_of(
        paragraph: ParagraphId,
        (props, paragraph_language): (&ParaProps, Option<LanguageId>),
        cell: Option<CellPlace>,
    ) -> Self {
        let outline_level = props
            .outline_level
            .filter(|level| *level < BODY_TEXT_OUTLINE_LEVEL);
        let list = props.list_place().and_then(|(list, level)| {
            let level = u8::try_from(level).ok()?;
            Some(ListPlace { list, level })
        });
        Self {
            paragraph,
            part: ParagraphPart::Text,
            outline_level,
            list,
            cell,
            runs: None,
            language: None,
            paragraph_language,
        }
    }
}

impl ItemSource {
    /// The source with the part `part` of its paragraph, and the runs `runs` whose characters
    /// the item shows with their language `language`, when it is a paragraph's; any other
    /// source as it is.
    #[must_use]
    pub(crate) const fn with_part(
        self,
        part: ParagraphPart,
        (runs, language): (Option<RunRange>, Option<LanguageId>),
    ) -> Self {
        match self {
            Self::Paragraph(shown) => Self::Paragraph(ShownParagraph {
                part,
                runs,
                language,
                ..shown
            }),
            other => other,
        }
    }

    /// The source of an item that shows the figure `figure` of its paragraph, when it is a
    /// paragraph's; any other source as it is.
    #[must_use]
    pub(crate) const fn with_figure(self, figure: FigureId) -> Self {
        match self {
            Self::Paragraph(shown) => Self::Paragraph(ShownParagraph {
                part: ParagraphPart::Figure(figure),
                runs: None,
                language: None,
                ..shown
            }),
            other => other,
        }
    }

    /// The source of an item of a story that a layout of its own laid out, in the layout whose
    /// figures the identifiers `ids` name, by the place of each among the figures of the
    /// story's layout: an item of a figure that `ids` gives no identifier shows its paragraph's
    /// text; any other source as it is.
    #[must_use]
    pub(crate) fn with_figure_ids(self, ids: &[Option<FigureId>]) -> Self {
        match self {
            Self::Paragraph(
                shown @ ShownParagraph {
                    part: ParagraphPart::Figure(figure),
                    ..
                },
            ) => match ids.get(figure.index()).copied().flatten() {
                Some(id) => Self::Paragraph(shown).with_figure(id),
                None => Self::Paragraph(shown).with_part(ParagraphPart::Text, (None, None)),
            },
            other => other,
        }
    }

    /// The source of an item that holds the items of the sources `sources` and that is written
    /// as one, such as the group of a table cell's items whose clip has no area: the text of
    /// the first paragraph among them, else a decoration when every one is a decoration, else
    /// another source.
    pub(crate) fn of_group(sources: &[Self]) -> Self {
        let first = sources.iter().find_map(|source| match source {
            Self::Paragraph(shown) => Some(*shown),
            _ => None,
        });
        if let Some(shown) = first {
            let text = (None, shown.language);
            return Self::Paragraph(shown).with_part(ParagraphPart::Text, text);
        }
        if !sources.is_empty() && sources.iter().all(|source| *source == Self::Decoration) {
            return Self::Decoration;
        }
        Self::Other
    }
}

/// How many of the item sources `sources`, from their start, the items `items` take in a
/// page's list of item sources: one for each item and, after the source of a group that is
/// [`ItemSource::Group`], those of the group's items.
pub(crate) fn walked(items: &[Item], sources: &[ItemSource]) -> usize {
    let mut taken = 0;
    for item in items {
        let source = sources.get(taken).copied();
        taken += 1;
        if let (Some(ItemSource::Group), Item::Group(group)) = (source, item) {
            taken += walked(&group.items, sources.get(taken..).unwrap_or_default());
        }
    }
    taken
}

#[cfg(test)]
mod tests {
    use f_office_paint::{Group, GroupClip, Item, Rect, Rgb};
    use f_office_units::Length;

    use super::{ItemSource, walked};

    fn rect() -> Item {
        Item::Rect(Rect {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(1),
            height: Length::from_units(1),
            color: Rgb::BLACK,
        })
    }

    fn group(items: Vec<Item>) -> Item {
        let one = Length::from_units(1);
        Item::Group(Group::of_cell(items, GroupClip::rect(one, one, one, one)))
    }

    /// A group of a group source takes its items' sources after its own, nested groups too; a
    /// group source of an item that is no group takes its place alone.
    #[test]
    fn walks_into_each_group_of_a_group_source() {
        let items = [
            rect(),
            group(vec![rect(), group(vec![rect(), rect()])]),
            group(vec![rect(), rect()]),
            rect(),
        ];
        let (grouped, other) = (ItemSource::Group, ItemSource::Other);
        let sources = [
            other,
            grouped,
            other,
            grouped,
            other,
            other,
            ItemSource::Decoration,
            other,
        ];
        assert_eq!(walked(&items, &sources), sources.len());
        assert_eq!(walked(items.get(..2).unwrap(), &sources), 6);
        assert_eq!(walked(&[], &sources), 0);
        assert_eq!(walked(&[rect(), rect()], &[grouped, other]), 2);
    }
}
