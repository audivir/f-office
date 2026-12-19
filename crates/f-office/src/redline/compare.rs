//! The comparison of one story of the original with its story of the revised document, which
//! plans the edits of the original's part ([`Edits`]).
//!
//! The blocks of the two containers align by their text first. The blocks between two aligned
//! ones pair by how alike they are: two paragraphs by the words that they share, more so when
//! they have the same label of a clause, the same list level or the same style, and two tables
//! by the words of their cells. A block that pairs with none goes as deleted and one of the
//! revised document comes as inserted, after the original's block before it; a paragraph that
//! goes in one place and comes with the same text in another moves. Paired paragraphs compare
//! by their tokens and their own properties (`super::paragraph`), paired tables by their
//! properties, grids and rows, and paired rows of as many cells by their properties and the
//! stories of their cells. Rows of other numbers of cells do not pair: the original's row goes
//! as deleted and the revised row comes as inserted. A mark of a deleted cell (`w:cellDel`)
//! would not do, since Word keeps such a cell in its grid column, with what it holds, when it
//! prints the document without markup.
//!
//! The paragraph mark of the last paragraph of a container stays: when that paragraph goes,
//! the mark of the paired paragraph before it goes instead, and the last paragraph takes that
//! paragraph's revised properties, as Word's comparison writes it.

use std::collections::{HashMap, HashSet};

use f_office_opc::Relationship;
use f_office_xml::{Document as XmlDoc, NodeId, XmlPart};

use super::W_NS;
use super::align::{align, heaviest};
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
        let trailing = trailing_mark(old, &plan);
        let mut last: Option<NodeId> = None;
        for step in plan {
            if let Some(node) = self.block_step(step, (old, new), trailing, (last, container)) {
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
        trailing: Option<(usize, usize)>,
        (last, container): (Option<NodeId>, NodeId),
    ) -> Option<NodeId> {
        match step {
            BlockStep::Pair(i, j) => {
                let (a, b) = (old.get(i)?, new.get(j)?);
                self.pair(a, b, trailing.is_some_and(|(at, _)| at == i));
                Some(a.node())
            }
            BlockStep::Del { old: i, keep_mark } => {
                let block = old.get(i)?;
                let revised = (trailing.filter(|_| keep_mark)).and_then(|(_, j)| new.get(j));
                self.deleted(block, keep_mark, revised);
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
                let mark = match step {
                    BlockStep::MoveTo(_, number) => Mark::MovedIn(number),
                    _ => Mark::Inserted,
                };
                let markup = self.marked_new(new.get(j)?.node(), mark);
                match last {
                    Some(node) => self.edits.after(node, &markup),
                    None => self.edits.first(container, &markup),
                }
                None
            }
        }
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
                        Some(self.properties_markup(paragraph, revised))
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
        let declarations = needed(self.new.doc(), node, &self.scope, false);
        let mut marker = Marker {
            part: self.new.part,
            names: &self.names,
            marks: &mut self.shared.marks,
            declarations: &declarations,
            subs: None,
        };
        let markup = marker.block(node, mark);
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
        let aligned = align(&keys(old), &keys(new));
        let mut plan = Vec::new();
        let (mut i, mut j) = (0, 0);
        let ends = std::iter::once((old.len(), new.len()));
        for (a, b) in aligned.into_iter().chain(ends) {
            gap_steps(
                old.get(i..a).unwrap_or_default(),
                new.get(j..b).unwrap_or_default(),
                (i, j),
                &mut plan,
            );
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

    /// Compares the paired blocks `old` and `new`; the paragraph mark of `old` goes when
    /// `mark_goes`.
    fn pair(&mut self, old: &Block, new: &Block, mark_goes: bool) {
        match (old, new) {
            (Block::Paragraph(a), Block::Paragraph(b)) => self.paragraph(a, b, mark_goes),
            (Block::Table(a), Block::Table(b)) => self.table(a, b),
            _ => {}
        }
    }

    /// Compares the paired tables `old` and `new`: their properties and grids, and their rows.
    fn table(&mut self, old: &Table, new: &Table) {
        self.properties_change((old.node, new.node), "tblPr", "tblPrChange");
        self.grid_change(old.node, new.node);
        let keys = |rows: &[Row]| rows.iter().map(Row::key).collect::<Vec<_>>();
        let aligned = align(&keys(&old.rows), &keys(&new.rows));
        let mut last: Option<NodeId> = None;
        let (mut i, mut j) = (0, 0);
        let ends = std::iter::once((old.rows.len(), new.rows.len()));
        for (a, b) in aligned.into_iter().chain(ends) {
            let gap = (
                old.rows.get(i..a).unwrap_or_default(),
                new.rows.get(j..b).unwrap_or_default(),
            );
            last = self.row_gap(gap, last, old.rows.first());
            if let (Some(one), Some(two)) = (old.rows.get(a), new.rows.get(b)) {
                self.row(one, two);
                last = Some(one.node);
            }
            (i, j) = (a + 1, b + 1);
        }
    }

    /// Compares the rows of a gap between two aligned rows: those that pair, and the others as
    /// deleted or inserted after the original's row `last`, or before the table's first row.
    fn row_gap(
        &mut self,
        (old, new): (&[Row], &[Row]),
        mut last: Option<NodeId>,
        first: Option<&Row>,
    ) -> Option<NodeId> {
        let pairs = heaviest(old.len(), new.len(), |x, y| {
            row_likeness(old.get(x)?, new.get(y)?)
        });
        let (mut x, mut y) = (0, 0);
        for (p, q) in pairs
            .into_iter()
            .chain(std::iter::once((old.len(), new.len())))
        {
            for row in old.get(x..p).unwrap_or_default() {
                self.deleted_notes(row.node);
                let markup = self.marker_old().row(row.node, Mark::Deleted);
                self.edits.replace(row.node, markup);
                last = Some(row.node);
            }
            for row in new.get(y..q).unwrap_or_default() {
                self.inserted_row(row.node, last, first.map(|row| row.node));
            }
            if let (Some(one), Some(two)) = (old.get(p), new.get(q)) {
                self.row(one, two);
                last = Some(one.node);
            }
            (x, y) = (p + 1, q + 1);
        }
        last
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

/// Pushes the steps of the blocks of a gap between two aligned ones, which start at `at`: the
/// pairs of the most likeness, and the others as deleted or inserted.
fn gap_steps(old: &[Block], new: &[Block], at: (usize, usize), plan: &mut Vec<BlockStep>) {
    let pairs = heaviest(old.len(), new.len(), |x, y| {
        likeness(old.get(x)?, new.get(y)?)
    });
    let (mut x, mut y) = (0, 0);
    for (p, q) in pairs
        .into_iter()
        .chain(std::iter::once((old.len(), new.len())))
    {
        plan.extend((at.0 + x..at.0 + p).map(|old| BlockStep::Del {
            old,
            keep_mark: false,
        }));
        plan.extend((at.1 + y..at.1 + q).map(BlockStep::Ins));
        if p < old.len() {
            plan.push(BlockStep::Pair(at.0 + p, at.1 + q));
        }
        (x, y) = (p + 1, q + 1);
    }
}

/// How alike the blocks `a` and `b` are, of 1000 and more for shared labels, lists and styles;
/// none for blocks that may not pair.
fn likeness(a: &Block, b: &Block) -> Option<u32> {
    match (a, b) {
        (Block::Paragraph(one), Block::Paragraph(two)) => paragraph_likeness(one, two),
        (Block::Table(_), Block::Table(_)) => {
            let words = |block: &Block| {
                let mut out = Vec::new();
                block_words(block, &mut out);
                out
            };
            Some(TABLES + shared(&words(a), &words(b)) / 2)
        }
        _ => None,
    }
}

/// How alike the paragraphs `a` and `b` are: the share of their words that they have in
/// common, of 1000, with more for the same label, list level and style; none below
/// [`MIN_LIKENESS`].
fn paragraph_likeness(a: &Paragraph, b: &Paragraph) -> Option<u32> {
    let words = |paragraph: &Paragraph| paragraph.words().map(str::to_owned).collect::<Vec<_>>();
    let (one, two) = (words(a), words(b));
    let mut score = match (one.is_empty(), two.is_empty()) {
        (true, true) => 1000,
        (true, false) | (false, true) => 0,
        (false, false) => shared(&one, &two),
    };
    let label = a.label();
    if label.is_some() && label == b.label() {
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

/// How alike the rows `a` and `b` are; none for rows of other numbers of cells, which do not
/// pair.
fn row_likeness(a: &Row, b: &Row) -> Option<u32> {
    if a.cells.len() != b.cells.len() {
        return None;
    }
    let score = shared(&a.words(), &b.words()).max(1);
    (a.words().is_empty() || b.words().is_empty() || score >= MIN_LIKENESS / 2).then_some(score)
}

/// The share, of 1000, of the words of `a` and `b` that both hold, each word as often as it is
/// in both (Dice's coefficient of their multisets).
fn shared(a: &[String], b: &[String]) -> u32 {
    let total = a.len() + b.len();
    if total == 0 {
        return 1000;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for word in a {
        *counts.entry(word.as_str()).or_default() += 1;
    }
    let mut common = 0usize;
    for word in b {
        if let Some(count) = counts.get_mut(word.as_str()).filter(|count| **count > 0) {
            *count -= 1;
            common += 1;
        }
    }
    u32::try_from(common * 2000 / total).unwrap_or(1000)
}

/// Keeps the paragraph mark of the original container's last block when it is a paragraph that
/// goes: a revised paragraph that the plan inserts last pairs with it instead, else it goes
/// with its mark kept.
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
    let inserted_last = match plan.last() {
        Some(&BlockStep::Ins(j)) if matches!(new.get(j), Some(Block::Paragraph(_))) => Some(j),
        _ => None,
    };
    if let Some(j) = inserted_last {
        plan.pop();
        plan.remove(at);
        plan.push(BlockStep::Pair(last, j));
        return;
    }
    if let Some(BlockStep::Del { keep_mark, .. }) = plan.get_mut(at) {
        *keep_mark = true;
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
