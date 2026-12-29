//! The address of each paragraph of every story that the text map reads: the body, the header
//! and footer parts that the sections name, the normal footnotes and endnotes, and the text
//! boxes of their paragraphs at any depth; with the hyperlinks, bookmarks and note references
//! of the paragraphs that have some.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::ops::Range;

use crate::NoteKind;
use crate::body::{Block, Content, NoteId, Notes, Paragraph, ParagraphId, Sections};
use crate::floating::Floating;
use crate::layout::{PartStory, SectionLayout, Stories};
use crate::table::Table;
use crate::text_blocks::{Address, AddressStep, number};
use crate::text_links::{OpenLink, RunMarks};

/// The address of each paragraph of every story, and the hyperlinks and bookmarks of each
/// paragraph that has some, by the paragraph's ID.
pub(crate) type StoryParagraphs = (
    HashMap<ParagraphId, Address>,
    HashMap<ParagraphId, RunMarks>,
);

/// The address of each paragraph of the body's `blocks`, of the header and footer parts of
/// `sections`, of the normal notes of `notes` and `endnotes`, and of the text boxes in them, by
/// the paragraph's ID, with the hyperlinks, bookmarks and note references of those that have
/// some. A header or footer part that no section names has none, and neither has a note
/// separator. The text of a link that a field starts in one paragraph runs on in the next
/// paragraphs of its story to the field's end.
pub(crate) fn story_paragraphs(
    blocks: &[Block],
    sections: &Sections<SectionLayout>,
    (notes, endnotes): (&Notes, &Notes),
) -> StoryParagraphs {
    let mut walk = Walk::referring((notes, endnotes));
    walk.blocks(blocks, None);
    walk.parts(
        &named_parts(sections, |section| &section.headers),
        AddressStep::Header,
    );
    walk.parts(
        &named_parts(sections, |section| &section.footers),
        AddressStep::Footer,
    );
    walk.notes(notes, AddressStep::Footnote);
    walk.notes(endnotes, AddressStep::Endnote);
    (walk.addresses, walk.marks)
}

/// The address of each paragraph of the rows `rows` of `table`, the table of the body's top
/// level whose number among the tables there is `table_number`, also of those in its nested
/// tables and text boxes, with the hyperlinks, bookmarks and references to the normal notes of
/// `notes` and `endnotes` of those that have some, as [`story_paragraphs`] gives them where no
/// hyperlink is open at the table's start; and whether a hyperlink is open after the last of
/// these rows.
pub(crate) fn table_rows_paragraphs(
    table: &Table,
    table_number: usize,
    rows: Range<usize>,
    notes: (&Notes, &Notes),
) -> (StoryParagraphs, bool) {
    let table_address = Address::within(None, AddressStep::Table(number(table_number)));
    let mut walk = Walk::referring(notes);
    for row in table.rows.iter().take(rows.start) {
        walk.carry_open_row(row);
    }
    walk.rows(table, &table_address, rows);
    let open = !walk.open.is_empty();
    ((walk.addresses, walk.marks), open)
}

/// Whether a hyperlink is open after the first `rows` rows of `table`, where none is open at
/// its start.
pub(crate) fn table_rows_leave_link_open(table: &Table, rows: usize) -> bool {
    let mut walk = Walk::default();
    for row in table.rows.iter().take(rows) {
        walk.carry_open_row(row);
    }
    !walk.open.is_empty()
}

/// The address of each paragraph of `blocks`, blocks of the body's top level after `before`,
/// the paragraphs and the tables of that level before them, also of those in their tables and
/// text boxes, by the paragraph's ID, as [`story_paragraphs`] gives it.
pub(crate) fn body_addresses(
    blocks: &[Block],
    before: (usize, usize),
) -> HashMap<ParagraphId, Address> {
    let mut walk = Walk {
        addresses_only: true,
        ..Walk::default()
    };
    walk.blocks_after(blocks, None, before);
    walk.addresses
}

/// The address of each paragraph of `blocks`, blocks of the body's top level after `before`,
/// the paragraphs and the tables of that level before them, also of those in their tables and
/// text boxes, with the hyperlinks, bookmarks and references to the normal notes of `notes` and
/// `endnotes` of those that have some, as [`story_paragraphs`] gives them where no hyperlink is
/// open at the first block's start; and whether a hyperlink is open after the last block.
pub(crate) fn body_paragraphs(
    blocks: &[Block],
    before: (usize, usize),
    notes: (&Notes, &Notes),
) -> (StoryParagraphs, bool) {
    let mut walk = Walk::referring(notes);
    walk.blocks_after(blocks, None, before);
    let open = !walk.open.is_empty();
    ((walk.addresses, walk.marks), open)
}

/// Whether a hyperlink is open after `blocks`, blocks of a story where none is open at their
/// start.
pub(crate) fn blocks_leave_link_open(blocks: &[Block]) -> bool {
    let mut walk = Walk::default();
    walk.carry_open(blocks);
    !walk.open.is_empty()
}

/// The paragraphs and the tables among `blocks`, without those in the tables' cells.
pub(crate) fn paragraphs_and_tables(blocks: &[Block]) -> (usize, usize) {
    blocks
        .iter()
        .fold((0, 0), |(paragraphs, tables), block| match block {
            Block::Paragraph(_) => (paragraphs + 1, tables),
            Block::Table(_) => (paragraphs, tables + 1),
        })
}

/// The parts of the stories that `stories` gives of each of `sections`, each once, in the order
/// in which the sections first name them: in each section the one for most pages, then the one
/// for the first page and the one for even pages.
pub(crate) fn named_parts(
    sections: &Sections<SectionLayout>,
    stories: fn(&SectionLayout) -> &Stories,
) -> Vec<&PartStory> {
    let mut parts: Vec<&PartStory> = Vec::new();
    for section in sections {
        let Stories {
            default,
            first,
            even,
        } = stories(section);
        for part in [default, first, even].into_iter().flatten() {
            if !parts.iter().any(|named| named.part == part.part) {
                parts.push(part);
            }
        }
    }
    parts
}

/// The story of each normal note of the footnotes and the endnotes parts, by the note's kind
/// and ID (**Note stories**): the first step of the addresses of the note's paragraphs, by
/// which a reference to the note finds them.
#[derive(Debug, Default)]
pub(crate) struct NoteStories(HashMap<(NoteKind, NoteId), AddressStep>);

impl NoteStories {
    /// The stories of the normal notes of `notes` and `endnotes`.
    fn of((notes, endnotes): (&Notes, &Notes)) -> Self {
        let footnotes = note_steps(notes, AddressStep::Footnote)
            .map(|(id, story)| ((NoteKind::Footnote, id), story));
        let endnotes = note_steps(endnotes, AddressStep::Endnote)
            .map(|(id, story)| ((NoteKind::Endnote, id), story));
        Self(footnotes.chain(endnotes).collect())
    }

    /// The story of the note that `content` refers to; none when it is no reference to a note,
    /// or when no normal note of its kind has its ID.
    pub(crate) fn referred(&self, content: &Content) -> Option<AddressStep> {
        let key = match content {
            Content::FootnoteReference(id, _) => (NoteKind::Footnote, *id),
            Content::EndnoteReference(id, _) => (NoteKind::Endnote, *id),
            _ => return None,
        };
        self.0.get(&key).copied()
    }
}

/// The normal notes of `notes` that have blocks, each with its ID and the story that `step`
/// names with the number of the note's place in their order.
fn note_steps(notes: &Notes, step: StoryStep) -> impl Iterator<Item = (NoteId, AddressStep)> {
    (notes.order.iter().enumerate())
        .filter(|(_, id)| notes.by_id.contains_key(id))
        .map(move |(index, id)| (*id, step(number(index + 1))))
}

/// The addresses and the marks found so far, with the hyperlinks open at the place of the walk
/// in its story, and the stories of the notes that the paragraphs' references find; a walk for
/// `addresses_only` finds no marks.
#[derive(Default)]
struct Walk {
    addresses: HashMap<ParagraphId, Address>,
    marks: HashMap<ParagraphId, RunMarks>,
    open: Vec<OpenLink>,
    notes: NoteStories,
    addresses_only: bool,
}

/// The story step of a number, such as [`AddressStep::Header`].
type StoryStep = fn(NonZeroUsize) -> AddressStep;

impl Walk {
    /// A walk whose paragraphs' references find the normal notes of `notes` and `endnotes`.
    fn referring(notes: (&Notes, &Notes)) -> Self {
        Self {
            notes: NoteStories::of(notes),
            ..Self::default()
        }
    }

    /// Gives addresses to the paragraphs of `parts`, the part of each index the story that
    /// `step` names with the number after it.
    fn parts(&mut self, parts: &[&PartStory], step: StoryStep) {
        for (index, part) in parts.iter().enumerate() {
            self.story(&part.blocks, step(number(index + 1)));
        }
    }

    /// Gives addresses to the paragraphs of the normal notes of `notes`, the note of each place
    /// in their order the story that `step` names with the number of that place.
    fn notes(&mut self, notes: &Notes, step: StoryStep) {
        for (id, story) in note_steps(notes, step) {
            if let Some(blocks) = notes.by_id.get(&id) {
                self.story(blocks, story);
            }
        }
    }

    /// Gives addresses to the paragraphs of the story `story` of `blocks`.
    fn story(&mut self, blocks: &[Block], story: AddressStep) {
        self.open.clear();
        self.blocks(blocks, Some(&Address::top(story)));
    }

    /// Gives addresses to the paragraphs of `blocks`, of the body when `within` is none, or else
    /// of the story, the cell or the text box at that address.
    fn blocks(&mut self, blocks: &[Block], within: Option<&Address>) {
        self.blocks_after(blocks, within, (0, 0));
    }

    /// [`Walk::blocks`] for blocks after `before`, the paragraphs and the tables of their level
    /// before them.
    fn blocks_after(&mut self, blocks: &[Block], within: Option<&Address>, before: (usize, usize)) {
        let (mut paragraphs, mut tables) = before;
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    paragraphs += 1;
                    let address =
                        Address::within(within, AddressStep::Paragraph(number(paragraphs)));
                    if !self.addresses_only {
                        let mut marks = RunMarks::of(paragraph, &mut self.open);
                        marks.refer(paragraph, &self.notes);
                        if !marks.is_empty() {
                            self.marks.insert(paragraph.id, marks);
                        }
                    }
                    self.text_boxes(paragraph, &address);
                    self.addresses.insert(paragraph.id, address);
                }
                Block::Table(table) => {
                    tables += 1;
                    let table_address = Address::within(within, AddressStep::Table(number(tables)));
                    self.rows(table, &table_address, 0..table.rows.len());
                }
            }
        }
    }

    /// Gives addresses to the paragraphs of the rows `rows` of `table`, whose address is
    /// `table_address`.
    fn rows(&mut self, table: &Table, table_address: &Address, rows: Range<usize>) {
        let laid = table
            .rows
            .iter()
            .enumerate()
            .take(rows.end)
            .skip(rows.start);
        for (row_index, row) in laid {
            let row_address = table_address.then(AddressStep::Row(number(row_index + 1)));
            for (cell_index, cell) in row.cells.iter().enumerate() {
                let step = AddressStep::Cell(number(cell_index + 1));
                self.blocks(&cell.blocks, Some(&row_address.then(step)));
            }
        }
    }

    /// Carries the hyperlinks open at the walk's place through the paragraphs of the cells of
    /// `row`, also those of its nested tables, without giving them addresses. The text boxes of
    /// a paragraph are stories of their own, whose links the paragraph's do not continue.
    fn carry_open_row(&mut self, row: &crate::table::Row) {
        for cell in &row.cells {
            self.carry_open(&cell.blocks);
        }
    }

    /// Carries the hyperlinks open at the walk's place through the paragraphs of `blocks`, also
    /// those of their tables, without giving them addresses.
    fn carry_open(&mut self, blocks: &[Block]) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    let _ = RunMarks::of(paragraph, &mut self.open);
                }
                Block::Table(table) => {
                    for inner in &table.rows {
                        self.carry_open_row(inner);
                    }
                }
            }
        }
    }

    /// Gives addresses to the paragraphs of the text boxes of `paragraph`, whose address is
    /// `address`: each floating or inline drawing's text box and then those of the parts of its
    /// group, in the order of the paragraph.
    fn text_boxes(&mut self, paragraph: &Paragraph, address: &Address) {
        let mut count = 0;
        for content in paragraph.runs.iter().flat_map(|run| &run.content) {
            let drawing = match content {
                Content::Floating(floating) => floating.as_ref(),
                Content::Drawing(drawing) => &drawing.shape,
                _ => continue,
            };
            self.drawing(drawing, address, &mut count);
        }
    }

    /// Gives addresses to the paragraphs of the text box of `drawing` and of the parts of its
    /// group, in the paragraph at `paragraph` whose text boxes before it are `count`.
    fn drawing(&mut self, drawing: &Floating, paragraph: &Address, count: &mut usize) {
        if !drawing.blocks.is_empty() {
            *count += 1;
            let text_box = paragraph.then(AddressStep::TextBox(number(*count)));
            // A text box is a story of its own, whose links the paragraph's do not continue.
            let open = std::mem::take(&mut self.open);
            self.blocks(&drawing.blocks, Some(&text_box));
            self.open = open;
        }
        for (_, _, part) in &drawing.parts {
            self.drawing(part, paragraph, count);
        }
    }
}
