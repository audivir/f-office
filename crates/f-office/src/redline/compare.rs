//! The comparison of one story of the original with its story of the revised document, which
//! plans the edits of the original's part ([`Edits`]).
//!
//! The blocks of the two containers align by the pairs of the most total likeness, in their
//! order: two paragraphs by the words that they share, more so when they have the same label
//! of a clause, the same list level or the same style, two tables by the words of their cells,
//! and two blocks of the same text most. A block that pairs with none goes as deleted and one of the
//! revised document comes as inserted, after the original's block before it; a paragraph that
//! goes in one place and comes with the same text in another moves. Paired paragraphs compare
//! by their tokens and their own properties (`super::paragraph`), paired tables by their
//! properties, grids and rows, and paired rows of as many cells by their properties and the
//! stories of their cells. Rows of other numbers of cells do not pair: the original's row goes
//! as deleted and the revised row comes as inserted. A mark of a deleted cell (`w:cellDel`)
//! would not do, since Word keeps such a cell in its grid column, with what it holds, when it
//! prints the document without markup.
//!
//! The paragraph mark of the last paragraph of a container stays, as Word's comparison writes
//! it. When the original's last paragraph goes, the mark of the paired paragraph before it goes
//! instead, and the last paragraph takes that paragraph's revised properties; so the
//! original's last paragraph does not move. When revised paragraphs come after it, its mark
//! comes as inserted with its revised properties, and the revised paragraph that comes last
//! takes the original's mark, with a record of the original paragraph's properties.

use std::collections::{HashMap, HashSet};

use f_office_opc::Relationship;
use f_office_xml::{Document as XmlDoc, NodeId, XmlPart};

use super::W_NS;
use super::align::align_alike;
use super::carry::Carry;
use super::marked::{Mark, Marker, declaration};
use super::markup::{Names, slice, undeclared};
use super::story::{Block, Paragraph, Row, Source, Table, block_words, canonical, note_reference};
use super::write::{Edits, Marks};
use crate::edit::EditError;

/// The least likeness, of 1000, of two blocks that pair.
const MIN_LIKENESS: u32 = 400;

/// The likeness of two paragraphs that share a clause's label, a list level or a style, added
/// to the likeness of their words.
const SAME_LABEL: u32 = 200;
const SAME_LIST: u32 = 100;
const SAME_STYLE: u32 = 50;

/// The likeness of two tables before the likeness of their words, so that two tables pair
/// unless the paragraphs around them pair better.
const TABLES: u32 = 500;

/// The least number of words of a paragraph that moves.
const MIN_MOVE_WORDS: usize = 4;

/// A note whose reference a comparison found: a pair of an original and a revised note, or a
/// note of the original whose reference goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Note {
    Paired {
        endnote: bool,
        old: String,
        new: String,
    },
    Deleted {
        endnote: bool,
        old: String,
    },
}

/// One step of the comparison of two containers' blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockStep {
    /// Blocks of the same text, or that pair.
    Pair(usize, usize),
    /// The original's block goes; its paragraph mark stays when `keep_mark`.
    Del {
        old: usize,
        keep_mark: bool,
    },
    Ins(usize),
    MoveFrom(usize, u64),
    MoveTo(usize, u64),
}

/// One side of the comparison of a story: its part and its story tree.
pub(super) struct Side<'p> {
    pub(super) part: &'p XmlPart,
    pub(super) source: Source<'p>,
}

impl<'p> Side<'p> {
    pub(super) fn doc(&self) -> &'p XmlDoc {
        self.part.original()
    }
}

/// What the comparisons of all stories of a redline share: the marks of the changes, the carry
/// of copied markup into the original, the number of the next move, the first fault and the
/// limits of the XML.
pub(super) struct Shared<'a, 't> {
    pub(super) marks: Marks<'t>,
    pub(super) carry: Carry<'a>,
    pub(super) next_move: u64,
    pub(super) fault: Option<EditError>,
    pub(super) limits: &'a f_office_xml::Limits,
}

/// The comparison of a story of the original's part with one of the revised part.
pub(super) struct Compare<'s, 'a, 't> {
    pub(super) old: Side<'s>,
    pub(super) new: Side<'s>,
    /// The name of the original's part, where copied markup goes, and the relationships of the
    /// revised part, which copied markup names.
    pub(super) part: &'s str,
    pub(super) relationships: &'s [Relationship],
    /// The names of new markup in the original's part, and the namespaces in scope at its
    /// story.
    pub(super) names: Names,
    pub(super) scope: Vec<(String, String)>,
    pub(super) shared: &'s mut Shared<'a, 't>,
    pub(super) edits: Edits,
    pub(super) notes: Vec<Note>,
    /// The original's content controls that pair with none of the revised paragraph's.
    pub(super) dropped: Vec<NodeId>,
    /// The markup that takes the place of nodes of the original: its changed sections.
    pub(super) subs: HashMap<NodeId, String>,
}

impl<'t> Compare<'_, '_, 't> {
    /// Compares the blocks `old` of the original's container `container` with the blocks `new`;
    /// paragraphs move between places when `moves`.
    pub(super) fn blocks(&mut self, old: &[Block], new: &[Block], container: NodeId, moves: bool) {
        let plan = self.block_steps(old, new, moves);
        let ends = LastMark::of(old, new, &plan);
        let mut last: Option<NodeId> = None;
        for step in plan {
            if let Some(node) = self.block_step(step, (old, new), ends, (last, container)) {
                last = Some(node);
            }
        }
    }

    /// Plans the step `step` of the blocks `old` and `new`, after the original's block `last`
    /// or first in `container`; gives the original's block that it handles.
    fn block_step(
        &mut self,
        step: BlockStep,
        (old, new): (&[Block], &[Block]),
        ends: LastMark,
        (last, container): (Option<NodeId>, NodeId),
    ) -> Option<NodeId> {
        match step {
            BlockStep::Pair(i, j) => {
                let (a, b) = (old.get(i)?, new.get(j)?);
                self.pair(a, b, ends.of_pair(i));
                Some(a.node())
            }
            BlockStep::Del { old: i, keep_mark } => {
                let block = old.get(i)?;
                self.deleted_at((i, block), keep_mark, new, ends);
                Some(block.node())
            }
            BlockStep::MoveFrom(i, number) => {
                let block = old.get(i)?;
                let markup = self
                    .marker_old()
                    .block(block.node(), Mark::MovedAway(number));
                self.edits.replace(block.node(), markup);
                Some(block.node())
            }
            BlockStep::Ins(j) | BlockStep::MoveTo(j, _) => {
                let markup = self.inserted(step, j, (old, new), ends)?;
                match last {
                    Some(node) => self.edits.after(node, &markup),
                    None => self.edits.first(container, &markup),
                }
                None
            }
        }
    }

    /// Marks the original's block `block`, of the index `i`, deleted: with its paragraph mark
    /// inserted and deleted before the revised paragraph that comes last and takes the mark
    /// ([`LastMark::leading`]), or with its mark kept when `keep_mark`, and then with the
    /// revised properties of the pair whose mark goes for it ([`LastMark::trailing`]).
    fn deleted_at(
        &mut self,
        (i, block): (usize, &Block),
        keep_mark: bool,
        new: &[Block],
        ends: LastMark,
    ) {
        if ends.leading.is_some_and(|(at, _)| at == i) {
            return self.deleted_before_last(block);
        }
        let revised = (ends.trailing.filter(|_| keep_mark)).and_then(|(_, j)| new.get(j));
        self.deleted(block, keep_mark, revised);
    }

    /// The markup of the revised block of the index `j`, inserted or moved in as `step` says;
    /// the revised paragraph that comes last takes the mark of the original's last paragraph
    /// ([`LastMark::leading`]).
    fn inserted(
        &mut self,
        step: BlockStep,
        j: usize,
        (old, new): (&[Block], &[Block]),
        ends: LastMark,
    ) -> Option<String> {
        let mark = match step {
            BlockStep::MoveTo(_, number) => Mark::MovedIn(number),
            _ => Mark::Inserted,
        };
        Some(match ends.leading {
            Some((i, at)) if at == j => self.last_new(old.get(i)?, new.get(j)?, mark),
            _ => self.marked_new(new.get(j)?.node(), mark),
        })
    }

    /// Marks the original's block `block` deleted, with its paragraph mark kept when
    /// `keep_mark`, and then with the properties of the revised paragraph `revised` when given.
    fn deleted(&mut self, block: &Block, keep_mark: bool, revised: Option<&Block>) {
        self.deleted_notes(block.node());
        let markup = match (block, keep_mark) {
            (Block::Paragraph(paragraph), true) => {
                let properties = match revised {
                    Some(Block::Paragraph(revised))
                        if revised.properties != paragraph.properties =>
                    {
                        Some(self.properties_markup(paragraph, revised, None))
                    }
                    _ => None,
                };
                self.marker_old()
                    .paragraph(paragraph.node, Mark::Deleted, true, properties)
            }
            _ => self.marker_old().block(block.node(), Mark::Deleted),
        };
        self.edits.replace(block.node(), markup);
    }

    /// Marks the original's last paragraph `block` deleted, with its paragraph mark inserted
    /// and deleted, since the revised paragraph that comes last takes the mark
    /// ([`LastMark::leading`]).
    fn deleted_before_last(&mut self, block: &Block) {
        let Block::Paragraph(paragraph) = block else {
            return self.deleted(block, false, None);
        };
        self.deleted_notes(paragraph.node);
        let ppr = self.old.doc().child(paragraph.node, W_NS, "pPr");
        let mut marker = self.marker_old();
        let inserted = marker.marks.empty(marker.names, "ins");
        let deleted = marker.marks.empty(marker.names, "del");
        let properties = marker.with_mark(ppr, &format!("{inserted}{deleted}"));
        let markup = marker.paragraph(paragraph.node, Mark::Deleted, true, Some(properties));
        self.edits.replace(paragraph.node, markup);
    }

    /// Records the notes whose references the original's node `node` holds as deleted.
    fn deleted_notes(&mut self, node: NodeId) {
        let doc = self.old.doc();
        let mut stack = vec![node];
        while let Some(next) = stack.pop() {
            if let Some((endnote, old)) = note_reference(doc, next) {
                self.notes.push(Note::Deleted { endnote, old });
            }
            stack.extend(doc.child_elements(next));
        }
    }

    /// The marker of the original's content, whose sections it writes as they change.
    pub(super) fn marker_old(&mut self) -> Marker<'_, '_, 't> {
        Marker {
            part: self.old.part,
            names: &self.names,
            marks: &mut self.shared.marks,
            declarations: &[],
            subs: Some(&mut self.subs),
        }
    }

    /// The markup of the revised document's element `node` marked as `mark`, with the
    /// declarations of the namespaces that it uses and the original lacks, carried into the
    /// original.
    fn marked_new(&mut self, node: NodeId, mark: Mark) -> String {
        self.copied_new(node, |marker| marker.block(node, mark))
    }

    /// The markup of the revised paragraph `new` that comes last, with its content marked as
    /// `mark` and the paragraph mark of the original's last paragraph `old`, which records the
    /// properties of `old` when they differ ([`LastMark::leading`]).
    fn last_new(&mut self, old: &Block, new: &Block, mark: Mark) -> String {
        let (Block::Paragraph(a), Block::Paragraph(b)) = (old, new) else {
            return self.marked_new(new.node(), mark);
        };
        let properties = (a.properties != b.properties).then(|| self.revised_properties(a, b));
        self.copied_new(b.node, |marker| {
            marker.paragraph(b.node, mark, true, properties)
        })
    }

    /// The markup that `write` gives of the revised document's element `node`, with the
    /// declarations of the namespaces that it uses and the original lacks, carried into the
    /// original.
    fn copied_new(
        &mut self,
        node: NodeId,
        write: impl FnOnce(&mut Marker<'_, '_, 't>) -> String,
    ) -> String {
        let declarations = needed(self.new.doc(), node, &self.scope, false);
        let mut marker = Marker {
            part: self.new.part,
            names: &self.names,
            marks: &mut self.shared.marks,
            declarations: &declarations,
            subs: None,
        };
        let markup = write(&mut marker);
        self.carried(markup)
    }

    /// `markup`, copied from the revised part, naming the relationships, bookmarks, pictures and
    /// notes of the original ([`Carry`]); as it is, with the fault kept, when that fails.
    pub(super) fn carried(&mut self, markup: String) -> String {
        let shared = &mut *self.shared;
        let carried = shared.carry.carried(
            &mut shared.marks,
            (self.part, self.relationships),
            &markup,
            &self.scope,
            shared.limits,
        );
        match carried {
            Ok(carried) => carried,
            Err(error) => {
                shared.fault.get_or_insert(error);
                markup
            }
        }
    }

    /// The steps of the blocks `old` and `new`.
    fn block_steps(&mut self, old: &[Block], new: &[Block], moves: bool) -> Vec<BlockStep> {
        let keys = |blocks: &[Block]| blocks.iter().map(Block::key).collect::<Vec<_>>();
        let mut numbers = HashMap::new();
        let one = traits(old, &mut numbers);
        let two = traits(new, &mut numbers);
        let likeness =
            |i: usize, j: usize| likeness((old.get(i)?, one.get(i)?), (new.get(j)?, two.get(j)?));
        let aligned = align_alike(&keys(old), &keys(new), &likeness);
        let mut plan = Vec::new();
        let (mut i, mut j) = (0, 0);
        let ends = std::iter::once((old.len(), new.len()));
        for (a, b) in aligned.into_iter().chain(ends) {
            plan.extend((i..a).map(|old| BlockStep::Del {
                old,
                keep_mark: false,
            }));
            plan.extend((j..b).map(BlockStep::Ins));
            if a < old.len() {
                plan.push(BlockStep::Pair(a, b));
            }
            (i, j) = (a + 1, b + 1);
        }
        // The ranges of a move need the date of the change (`CT_MoveBookmark`), so that a
        // redline without a date marks a moved paragraph deleted and inserted.
        if moves && self.shared.marks.dated() {
            self.moved(old, new, &mut plan);
        }
        keep_last_mark(old, new, &mut plan);
        plan
    }

    /// Makes each deleted paragraph of at least [`MIN_MOVE_WORDS`] words whose text an inserted
    /// paragraph has a move.
    /// The original's last paragraph keeps its mark ([`keep_last_mark`]), so it does not move.
    fn moved(&mut self, old: &[Block], new: &[Block], plan: &mut [BlockStep]) {
        let text = |block: Option<&Block>| match block {
            Some(Block::Paragraph(paragraph)) if paragraph.words().count() >= MIN_MOVE_WORDS => {
                Some(paragraph.text.clone())
            }
            _ => None,
        };
        let mut inserted: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, step) in plan.iter().enumerate().rev() {
            if let BlockStep::Ins(j) = *step
                && let Some(text) = text(new.get(j))
            {
                inserted.entry(text).or_default().push(index);
            }
        }
        for index in 0..plan.len() {
            let Some(BlockStep::Del { old: i, .. }) = plan.get(index).copied() else {
                continue;
            };
            if i + 1 == old.len() {
                continue;
            }
            let Some(at) = text(old.get(i)).and_then(|text| inserted.get_mut(&text)?.pop()) else {
                continue;
            };
            let Some(BlockStep::Ins(j)) = plan.get(at).copied() else {
                continue;
            };
            let number = self.shared.next_move;
            self.shared.next_move += 1;
            if let Some(slot) = plan.get_mut(at) {
                *slot = BlockStep::MoveTo(j, number);
            }
            if let Some(slot) = plan.get_mut(index) {
                *slot = BlockStep::MoveFrom(i, number);
            }
        }
    }

    /// Compares the paired blocks `old` and `new`; the paragraph mark of `old` changes as
    /// `mark` when given.
    fn pair(&mut self, old: &Block, new: &Block, mark: Option<Mark>) {
        match (old, new) {
            (Block::Paragraph(a), Block::Paragraph(b)) => self.paragraph(a, b, mark),
            (Block::Table(a), Block::Table(b)) => self.table(a, b),
            _ => {}
        }
    }

    /// Compares the paired tables `old` and `new`: their properties and grids, and their rows,
    /// which pair as blocks do; a row that pairs with none goes as deleted and one of the revised
    /// table comes as inserted, after the original's row before it.
    fn table(&mut self, old: &Table, new: &Table) {
        self.properties_change((old.node, new.node), "tblPr", "tblPrChange");
        self.grid_change(old.node, new.node);
        let keys = |rows: &[Row]| rows.iter().map(Row::key).collect::<Vec<_>>();
        let mut numbers = HashMap::new();
        let one = row_traits(&old.rows, &mut numbers);
        let two = row_traits(&new.rows, &mut numbers);
        let likeness = |i: usize, j: usize| {
            row_likeness(
                (old.rows.get(i)?, one.get(i)?),
                (new.rows.get(j)?, two.get(j)?),
            )
        };
        let aligned = align_alike(&keys(&old.rows), &keys(&new.rows), &likeness);
        let first = old.rows.first().map(|row| row.node);
        let mut last: Option<NodeId> = None;
        let (mut i, mut j) = (0, 0);
        let ends = std::iter::once((old.rows.len(), new.rows.len()));
        for (a, b) in aligned.into_iter().chain(ends) {
            for row in old.rows.get(i..a).unwrap_or_default() {
                self.deleted_notes(row.node);
                let markup = self.marker_old().row(row.node, Mark::Deleted);
                self.edits.replace(row.node, markup);
                last = Some(row.node);
            }
            for row in new.rows.get(j..b).unwrap_or_default() {
                self.inserted_row(row.node, last, first);
            }
            if let (Some(one), Some(two)) = (old.rows.get(a), new.rows.get(b)) {
                self.row(one, two);
                last = Some(one.node);
            }
            (i, j) = (a + 1, b + 1);
        }
    }

    /// Plans the revised row `row` as inserted after the original's row `last`, or before the
    /// original table's first row `first`.
    fn inserted_row(&mut self, row: NodeId, last: Option<NodeId>, first: Option<NodeId>) {
        let declarations = needed(self.new.doc(), row, &self.scope, false);
        let mut marker = Marker {
            part: self.new.part,
            names: &self.names,
            marks: &mut self.shared.marks,
            declarations: &declarations,
            subs: None,
        };
        let markup = marker.row(row, Mark::Inserted);
        let markup = self.carried(markup);
        match (last, first) {
            (Some(node), _) => self.edits.after(node, &markup),
            (None, Some(node)) => self.edits.before(node, &markup),
            (None, None) => {}
        }
    }

    /// Compares the paired rows `old` and `new`: their properties, and the properties and
    /// stories of their cells, which are as many.
    fn row(&mut self, old: &Row, new: &Row) {
        self.properties_change((old.node, new.node), "trPr", "trPrChange");
        for (one, two) in old.cells.iter().zip(&new.cells) {
            self.properties_change((one.node, two.node), "tcPr", "tcPrChange");
            self.blocks(&one.blocks, &two.blocks, one.node, false);
        }
    }

    /// Writes the properties `local` of the revised element `nodes.1` into the original element
    /// `nodes.0` with a record `record` of the original's, when the two differ.
    fn properties_change(&mut self, (old, new): (NodeId, NodeId), local: &str, record: &str) {
        let (old_doc, new_doc) = (self.old.doc(), self.new.doc());
        let one = old_doc.child(old, W_NS, local);
        let two = new_doc.child(new, W_NS, local);
        let compared = |doc: &XmlDoc, node: Option<NodeId>| {
            node.map_or_default(|node| canonical(doc, node, &[record]))
        };
        if compared(old_doc, one) == compared(new_doc, two) {
            return;
        }
        let w = self.names.prefix.clone();
        let old_inner = children_markup(self.old.part, one, record);
        let new_inner = children_markup(self.new.part, two, record);
        let declarations: String = (two
            .map_or_default(|two| needed(new_doc, two, &self.scope, false)))
        .iter()
        .map(declaration)
        .collect();
        let open = format!("<{w}{local}{declarations}>");
        let saved = format!("<{w}{local}>{old_inner}</{w}{local}>");
        let change = self.shared.marks.wrap(&self.names, record, &saved);
        let markup = format!("{open}{new_inner}{change}</{w}{local}>");
        match one {
            Some(node) => self.edits.replace(node, markup),
            None => self.edits.first(old, &markup),
        }
    }

    /// Writes the grid of the revised table `new` into the original table `old` with a record
    /// of the original's, when the two differ.
    fn grid_change(&mut self, old: NodeId, new: NodeId) {
        let (old_doc, new_doc) = (self.old.doc(), self.new.doc());
        let (Some(one), Some(two)) = (
            old_doc.child(old, W_NS, "tblGrid"),
            new_doc.child(new, W_NS, "tblGrid"),
        ) else {
            return;
        };
        let record = "tblGridChange";
        if canonical(old_doc, one, &[record]) == canonical(new_doc, two, &[record]) {
            return;
        }
        let w = self.names.prefix.clone();
        let old_inner = children_markup(self.old.part, Some(one), record);
        let new_inner = children_markup(self.new.part, Some(two), record);
        let saved = format!("<{w}tblGrid>{old_inner}</{w}tblGrid>");
        let change = self.shared.marks.wrap_with_id(&self.names, record, &saved);
        self.edits
            .replace(one, format!("<{w}tblGrid>{new_inner}{change}</{w}tblGrid>"));
    }
}

/// The markup of the children of the element `node` of `part` but its earlier change `record`.
pub(super) fn children_markup(part: &XmlPart, node: Option<NodeId>, record: &str) -> String {
    let doc = part.original();
    (node.into_iter())
        .flat_map(|node| doc.children(node).iter().copied())
        .filter(|&child| !doc.is(child, W_NS, record))
        .filter_map(|child| slice(part, child))
        .collect()
}

/// The namespaces that the revised element `node` of `doc` uses, with those that it declares
/// itself when `own`, that `scope`, the namespaces in scope in the original, lacks.
pub(super) fn needed(
    doc: &XmlDoc,
    node: NodeId,
    scope: &[(String, String)],
    own: bool,
) -> Vec<(String, String)> {
    let used: HashSet<String> = super::collect_used_prefixes(doc, node);
    let held = if own {
        doc.namespaces_in_scope(node)
    } else {
        undeclared(doc, node, &[])
    };
    (held.into_iter())
        .filter(|declaration| used.contains(&declaration.0) && !scope.contains(declaration))
        .collect()
}

/// What the likeness of a block or a row reads, worked out once: its words, each by its number,
/// sorted, and the label of a paragraph's clause.
struct Traits {
    words: Vec<u32>,
    label: Option<String>,
}

/// The numbers of the words `words` by `numbers`, which numbers each new word next, sorted.
fn numbered(words: Vec<String>, numbers: &mut HashMap<String, u32>) -> Vec<u32> {
    let mut out: Vec<u32> = (words.into_iter())
        .map(|word| {
            let next = u32::try_from(numbers.len()).unwrap_or(u32::MAX);
            *numbers.entry(word).or_insert(next)
        })
        .collect();
    out.sort_unstable();
    out
}

/// The traits of each of the blocks `blocks`, their words numbered by `numbers`.
fn traits(blocks: &[Block], numbers: &mut HashMap<String, u32>) -> Vec<Traits> {
    (blocks.iter())
        .map(|block| {
            let mut words = Vec::new();
            block_words(block, &mut words);
            Traits {
                words: numbered(words, numbers),
                label: match block {
                    Block::Paragraph(paragraph) => paragraph.label(),
                    Block::Table(_) => None,
                },
            }
        })
        .collect()
}

/// The traits of each of the rows `rows`, their words numbered by `numbers`.
fn row_traits(rows: &[Row], numbers: &mut HashMap<String, u32>) -> Vec<Traits> {
    (rows.iter())
        .map(|row| Traits {
            words: numbered(row.words(), numbers),
            label: None,
        })
        .collect()
}

/// How alike the blocks `a` and `b` with their traits are, of 1000 and more for shared
/// labels, lists and styles; none for blocks that may not pair.
fn likeness((a, one): (&Block, &Traits), (b, two): (&Block, &Traits)) -> Option<u32> {
    match (a, b) {
        (Block::Paragraph(a), Block::Paragraph(b)) => paragraph_likeness((a, one), (b, two)),
        (Block::Table(_), Block::Table(_)) => Some(TABLES + shared(&one.words, &two.words) / 2),
        _ => None,
    }
}

/// How alike the paragraphs `a` and `b` with their traits are: the share of their words that
/// they have in common, of 1000, with more for the same label, list level and style; none
/// below [`MIN_LIKENESS`].
fn paragraph_likeness(
    (a, one): (&Paragraph, &Traits),
    (b, two): (&Paragraph, &Traits),
) -> Option<u32> {
    let mut score = match (one.words.is_empty(), two.words.is_empty()) {
        (true, true) => 1000,
        (true, false) | (false, true) => 0,
        (false, false) => shared(&one.words, &two.words),
    };
    if one.label.is_some() && one.label == two.label {
        score += SAME_LABEL;
    }
    if a.list.is_some() && a.list == b.list {
        score += SAME_LIST;
    }
    if a.style.is_some() && a.style == b.style {
        score += SAME_STYLE;
    }
    (score >= MIN_LIKENESS).then_some(score)
}

/// How alike the rows `a` and `b` with their traits are; none for rows of other numbers of
/// cells, which do not pair.
fn row_likeness((a, one): (&Row, &Traits), (b, two): (&Row, &Traits)) -> Option<u32> {
    if a.cells.len() != b.cells.len() {
        return None;
    }
    let score = shared(&one.words, &two.words).max(1);
    (one.words.is_empty() || two.words.is_empty() || score >= MIN_LIKENESS / 2).then_some(score)
}

/// The share, of 1000, of the sorted numbered words `a` and `b` that both hold, each word as
/// often as it is in both (Dice's coefficient of their multisets).
fn shared(a: &[u32], b: &[u32]) -> u32 {
    let total = a.len() + b.len();
    if total == 0 {
        return 1000;
    }
    let (mut i, mut j, mut common) = (0, 0, 0usize);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        match x.cmp(y) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                common += 1;
                (i, j) = (i + 1, j + 1);
            }
        }
    }
    u32::try_from(common * 2000 / total).unwrap_or(1000)
}

/// Keeps the paragraph mark of the original container's last block when it is a paragraph that
/// goes: a revised paragraph that the plan inserts last pairs with it instead, one that moves
/// in last takes its mark ([`leading_mark`]), else it goes with its mark kept.
fn keep_last_mark(old: &[Block], new: &[Block], plan: &mut Vec<BlockStep>) {
    let Some(last) = old.len().checked_sub(1) else {
        return;
    };
    if !matches!(old.get(last), Some(Block::Paragraph(_))) {
        return;
    }
    let Some(at) =
        (plan.iter()).position(|step| matches!(step, BlockStep::Del { old, .. } if *old == last))
    else {
        return;
    };
    let paragraph = |j: usize| matches!(new.get(j), Some(Block::Paragraph(_)));
    match plan.last() {
        Some(&BlockStep::Ins(j)) if paragraph(j) => {
            plan.pop();
            plan.remove(at);
            plan.push(BlockStep::Pair(last, j));
            return;
        }
        Some(&BlockStep::MoveTo(j, _)) if paragraph(j) => return,
        _ => {}
    }
    if let Some(BlockStep::Del { keep_mark, .. }) = plan.get_mut(at) {
        *keep_mark = true;
    }
}

/// The paired paragraphs whose paragraph marks trade places with the mark of the original's
/// last paragraph, which stays the last ([`keep_last_mark`]).
#[derive(Clone, Copy, Debug, Default)]
struct LastMark {
    /// The pair whose original's mark goes for the last paragraph's, when the original's last
    /// paragraph goes ([`trailing_mark`]).
    trailing: Option<(usize, usize)>,
    /// The original's last paragraph, whose mark comes as inserted, and the revised paragraph
    /// that comes last after it and takes that mark ([`leading_mark`]).
    leading: Option<(usize, usize)>,
}

impl LastMark {
    fn of(old: &[Block], new: &[Block], plan: &[BlockStep]) -> Self {
        Self {
            trailing: trailing_mark(old, plan),
            leading: leading_mark(old, new, plan),
        }
    }

    /// The change of the paragraph mark of the original's paragraph `old`, which pairs.
    fn of_pair(self, old: usize) -> Option<Mark> {
        let at = |pair: Option<(usize, usize)>| pair.is_some_and(|(i, _)| i == old);
        if at(self.trailing) {
            Some(Mark::Deleted)
        } else if at(self.leading) {
            Some(Mark::Inserted)
        } else {
            None
        }
    }
}

/// The original's last paragraph, when the plan's last step brings a revised paragraph after
/// it, and that revised paragraph: the original's mark then comes as inserted, and goes too
/// when that paragraph goes, and the revised paragraph takes it.
fn leading_mark(old: &[Block], new: &[Block], plan: &[BlockStep]) -> Option<(usize, usize)> {
    let last = old.len().checked_sub(1)?;
    match plan.last() {
        Some(&(BlockStep::Ins(j) | BlockStep::MoveTo(j, _)))
            if matches!(old.get(last), Some(Block::Paragraph(_)))
                && matches!(new.get(j), Some(Block::Paragraph(_))) =>
        {
            Some((last, j))
        }
        _ => None,
    }
}

/// The paired paragraphs whose original's mark goes for the last paragraph's, which keeps its
/// own ([`keep_last_mark`]): the last pair of the plan, when it is of paragraphs and only
/// paragraphs that go come after it.
fn trailing_mark(old: &[Block], plan: &[BlockStep]) -> Option<(usize, usize)> {
    if !plan.iter().any(|step| {
        matches!(
            step,
            BlockStep::Del {
                keep_mark: true,
                ..
            }
        )
    }) {
        return None;
    }
    let at = plan
        .iter()
        .rposition(|step| matches!(step, BlockStep::Pair(..)))?;
    let after = plan.get(at + 1..).unwrap_or_default();
    let only_paragraphs = after.iter().all(|step| match *step {
        BlockStep::Del { old: i, .. } => matches!(old.get(i), Some(Block::Paragraph(_))),
        _ => false,
    });
    match plan.get(at) {
        Some(&BlockStep::Pair(i, j))
            if only_paragraphs && matches!(old.get(i), Some(Block::Paragraph(_))) =>
        {
            Some((i, j))
        }
        _ => None,
    }
}
