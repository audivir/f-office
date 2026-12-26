//! The list counters with which the headers, the footers and the notes start.
//!
//! Word keeps the text of the headers and footers, of the footnotes and of the endnotes in one
//! story each, and its lists count through each of them from the start, apart from the body.
//! The headers and footers follow one another section by section, each kind in the order of
//! [`reading_order`], and one that a section refers to counts there, also when no page shows it
//! and when a section before refers to the same part. The notes follow the order of their first
//! references.

use std::rc::Rc;

use crate::body::{Block, Paragraph, SectionPart, Sections};
use crate::box_lists::{BoxLists, MARKUPS};
use crate::cascade::counted_lists;
use crate::layout::{PartStory, SectionLayout};
use crate::numbering::{ListCounters, Numbering};
use crate::props::{ListLevel, ListRef};
use crate::styles::{Styles, TableStyle};

/// A count of the lists through the paragraphs of a story.
#[derive(Clone, Debug)]
pub(crate) struct ListCount {
    /// The list definitions, with the counters after the paragraphs so far.
    numbering: Numbering,
    /// Those counters, as they are given out ([`Self::reached`]).
    shared: Rc<ListCounters>,
}

impl ListCount {
    /// The count that goes on from `start`, for the list definitions of `numbering`.
    pub(crate) fn from_start(numbering: &Numbering, start: Rc<ListCounters>) -> Self {
        Self {
            numbering: numbering.with_counters(ListCounters::clone(&start)),
            shared: start,
        }
    }

    /// The counters after the paragraphs so far, with which the text after them starts.
    pub(crate) fn reached(&self) -> Rc<ListCounters> {
        Rc::clone(&self.shared)
    }

    /// Counts the paragraphs of `blocks`, those of their tables among them.
    pub(crate) fn count(&mut self, blocks: &[Block], styles: &Styles) {
        self.story(blocks, styles, None);
        if self.numbering.counters() != &*self.shared {
            self.shared = Rc::new(self.numbering.counters().clone());
        }
    }

    /// Counts the paragraphs of `blocks`, in a cell whose table style gives `cell`.
    fn story(&mut self, blocks: &[Block], styles: &Styles, cell: Option<&TableStyle>) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => self.paragraph(paragraph, styles, cell),
                Block::Table(table) => {
                    let style = styles.table(table.props.style.as_deref());
                    for (_, _, inner, cell_style) in style.cell_styles(table) {
                        self.story(&inner.blocks, styles, Some(&cell_style));
                    }
                }
            }
        }
    }

    /// Counts `paragraph` in its lists.
    fn paragraph(&mut self, paragraph: &Paragraph, styles: &Styles, cell: Option<&TableStyle>) {
        let (mut props, _) = styles.paragraph(paragraph.props.style.as_deref(), cell);
        props.apply(&paragraph.props);
        let level = props.numbering_level.unwrap_or(ListLevel::FIRST).index();
        let list = props.numbering.and_then(ListRef::id).zip(level);
        let (new, original) = counted_lists(styles, paragraph, cell, list);
        self.numbering.next_label(new, original);
    }
}

/// The six values of a section's headers and footers in Word's order of their stories: the even
/// and the default header, the even and the default footer, the first header and the first
/// footer.
pub(crate) fn reading_order<T>(headers: [T; 3], footers: [T; 3]) -> [T; 6] {
    let ([header, first_header, even_header], [footer, first_footer, even_footer]) =
        (headers, footers);
    [
        even_header,
        header,
        even_footer,
        footer,
        first_header,
        first_footer,
    ]
}

/// The slots of the headers and footers of `section` in the order of [`reading_order`].
fn slots(section: &mut SectionLayout) -> [&mut Option<PartStory>; 6] {
    let (headers, footers) = (&mut section.headers, &mut section.footers);
    reading_order(
        [&mut headers.default, &mut headers.first, &mut headers.even],
        [&mut footers.default, &mut footers.first, &mut footers.even],
    )
}

/// Gives each header and footer of `sections`, which the sections `parts` name, and each of
/// their text boxes the counters with which its lists of `numbering` start.
pub(crate) fn count_headers_and_footers(
    sections: &mut Sections<SectionLayout>,
    parts: &Sections<SectionPart>,
    (numbering, styles): (&Numbering, &Styles),
) {
    let inherited: Vec<_> = parts.iter().map(SectionPart::inherited_stories).collect();
    // An inherited story takes no part in the count: its counters are those of the section that
    // names it.
    let taken = sections.iter_mut().flat_map(slots);
    for (slot, _) in taken.zip(inherited.concat()).filter(|(_, taken)| *taken) {
        *slot = None;
    }
    count_stories(
        sections.iter_mut().flat_map(slots).flatten().collect(),
        (numbering, styles),
    );
    let mut before: [Option<PartStory>; 6] = Default::default();
    for (section, inherited) in sections.iter_mut().zip(inherited) {
        let kinds = slots(section).into_iter().zip(&mut before).zip(inherited);
        for ((slot, before), inherited) in kinds {
            if inherited {
                slot.clone_from(before);
            }
            before.clone_from(slot);
        }
    }
}

/// Counts the lists of the headers and footers `stories`, in the order of the count, and those
/// of their text boxes.
fn count_stories(mut stories: Vec<&mut PartStory>, (numbering, styles): (&Numbering, &Styles)) {
    let mut count = ListCount::from_start(numbering, Rc::default());
    for story in &mut stories {
        story.list_start = Some(count.reached());
        count.count(&story.blocks, styles);
    }
    stories.retain(|story| (story.blocks.iter()).any(crate::buffers::block_has_text_boxes));
    let mut boxes = BoxLists::of(numbering);
    for markup in MARKUPS {
        for story in &mut stories {
            boxes.count_of(markup, Rc::make_mut(&mut story.blocks), styles);
        }
    }
}
