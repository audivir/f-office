//! The review of the tracked changes that a range of the text meets, as Word's Accept and
//! Reject commands do on a selection. The tracked changes that hold text on both sides of an
//! end of the range split there, the shared review of tracked changes acts on the revision
//! elements that the range meets, and each paragraph whose mark the review removes gives its
//! content to the next paragraph in place, so that the paragraphs and runs that stay keep
//! their identity.

use std::collections::{BTreeMap, BTreeSet};

use f_office_xml::{NodeKey, XmlPart};

use super::order::STORY_ROOTS;
use super::review::{RANGE_MARKERS, REVISION_LOCALS, Targets, removing_marks, review_of};
use super::{Work, check_range, piece_of, rewrite, segments};
use crate::ns::W;
use crate::source_tree::SourceTree;
use crate::text_source::{Affinity, SourcePosition, TextSourceMap, is_other_story};
use crate::transaction::markup::{check_unlocked, index_in_parent, next_block, w_child, w_name};
use crate::transaction::{
    BlockChange, EditPosition, EditRange, PositionMap, Refusal, SourceDocument, TextChange,
};

/// The tracked changes of a paragraph's mark, and the tracked changes that hold runs.
const MARKS: [&str; 4] = ["ins", "del", "moveFrom", "moveTo"];

/// The elements of a table, a row and a cell that hold their properties.
const TABLE_PROPERTIES: [&str; 5] = ["tblPr", "tblGrid", "tblPrEx", "trPr", "tcPr"];

/// The bytes of a paragraph's text from one place to another.
type Span = (usize, usize);

/// Whether `node` is a revision element that a review accepts or rejects: every revision
/// element but the markers of the ranges of moves and of custom XML, which stay.
fn is_reviewed(part: &XmlPart, node: NodeKey) -> bool {
    REVISION_LOCALS
        .iter()
        .filter(|local| !RANGE_MARKERS.contains(local))
        .any(|local| part.is(node, W, local))
}

/// The revision elements that a review accepts or rejects within `node`, itself among them.
fn reviewed_within(part: &XmlPart, node: NodeKey) -> Vec<NodeKey> {
    let mut found = Vec::new();
    let mut stack = vec![node];
    while let Some(at) = stack.pop() {
        if is_reviewed(part, at) {
            found.push(at);
        }
        stack.extend(part.element_children(at));
    }
    found
}

/// Whether `node` is gone from the part.
fn is_gone(part: &XmlPart, node: NodeKey) -> bool {
    part.parent(node).is_none()
}

/// The bytes that the text `old` keeps at its start and at its end where it becomes `new`.
fn kept(old: &str, new: &str) -> Span {
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(left, right)| left == right)
        .map(|(left, _)| left.len_utf8())
        .sum();
    let rest = |text: &str| text.get(prefix..).unwrap_or_default().to_owned();
    let (old_rest, new_rest) = (rest(old), rest(new));
    let suffix = old_rest
        .chars()
        .rev()
        .zip(new_rest.chars().rev())
        .take_while(|(left, right)| left == right)
        .map(|(left, _)| left.len_utf8())
        .sum();
    (prefix, suffix)
}

/// The part of the text of one paragraph that a review takes.
#[derive(Clone, Copy)]
struct Reach {
    /// The bytes of the paragraph's text in the range.
    start: usize,
    end: usize,
    /// Whether the range is a caret.
    caret: bool,
    /// Whether the range goes on past the paragraph's end, over its mark.
    past_end: bool,
}

impl Reach {
    /// Whether the review takes content at the bytes `span` of the text: text that shares
    /// bytes with the range, or that touches a caret; content without text, such as deleted
    /// text in a view that hides it, that lies in the range with its ends.
    const fn meets(self, (from, to): Span) -> bool {
        if self.caret || from == to {
            self.start <= to && from <= self.end
        } else {
            from < self.end && self.start < to
        }
    }

    /// Whether the review takes the mark of a paragraph whose content ends at the byte `end`
    /// of the text: the mark of the paragraph itself (`own`) when the range goes on past it,
    /// or a caret stands at its end; the mark of a paragraph whose content it reads, when the
    /// range holds its place.
    const fn passes(self, end: usize, own: bool) -> bool {
        if own {
            self.past_end || (self.caret && self.start == end)
        } else {
            self.start <= end && end <= self.end
        }
    }
}

/// The walk of the content of a paragraph that finds the revision elements that a review
/// takes.
struct Meeting<'p> {
    part: &'p XmlPart,
    /// The bytes of the text of each piece and each element of the text, by its node.
    spans: BTreeMap<NodeKey, Span>,
    reach: Reach,
    /// The byte of the text after the last piece or element that the walk passed.
    at: usize,
    found: BTreeSet<NodeKey>,
}

impl<'p> Meeting<'p> {
    fn new(part: &'p XmlPart, map: &TextSourceMap, reach: Reach) -> Self {
        let walk = map.walk();
        let mut spans: BTreeMap<NodeKey, Span> = BTreeMap::new();
        let all = walk
            .pieces
            .iter()
            .map(|piece| (piece.node, (piece.start, piece.end())))
            .chain(
                walk.stops
                    .iter()
                    .map(|stop| (stop.node, (stop.at, stop.at + stop.width))),
            );
        for (node, (from, to)) in all {
            let span = spans.entry(node).or_insert((from, to));
            *span = (span.0.min(from), span.1.max(to));
        }
        Self {
            part,
            spans,
            reach,
            at: 0,
            found: BTreeSet::new(),
        }
    }

    /// Walks the content of `node` and gives the bytes of the text that it holds; none when it
    /// holds no text. A revision element that holds no text lies at the place of the walk.
    fn visit(&mut self, node: NodeKey) -> Option<Span> {
        if let Some(span) = self.spans.get(&node).copied() {
            self.at = span.1;
            return Some(span);
        }
        if self.part.is(node, W, "pPr") || is_other_story(self.part, node) {
            return None;
        }
        let entry = self.at;
        let (span, properties) = self.visit_children(node);
        let whole = span.unwrap_or((entry, entry));
        if let Some(properties) = properties {
            for change in reviewed_within(self.part, properties) {
                self.meet(change, whole);
            }
        }
        if is_reviewed(self.part, node) {
            self.meet(node, whole);
        }
        span
    }

    /// Walks the children of `node` but its run properties, and gives the bytes of the text
    /// that they hold, with its run properties: the changes of a run's properties take the
    /// run's text.
    fn visit_children(&mut self, node: NodeKey) -> (Option<Span>, Option<NodeKey>) {
        let part = self.part;
        let mut span: Option<Span> = None;
        let mut properties = None;
        for child in part.element_children(node) {
            if part.is(child, W, "rPr") {
                properties = Some(child);
            } else if let Some(inner) = self.visit(child) {
                span = Some(span.map_or(inner, |(from, _)| (from, inner.1)));
            }
        }
        (span, properties)
    }

    /// Takes the revision element `node`, whose content lies at the bytes `span`, when the
    /// review meets it.
    fn meet(&mut self, node: NodeKey, span: Span) {
        if self.reach.meets(span) {
            self.found.insert(node);
        }
    }

    /// Takes the changes of the properties of the paragraph `paragraph`, which the review
    /// touches, and the tracked changes of its mark when the review takes it (`mark`).
    fn meet_properties(&mut self, paragraph: NodeKey, mark: bool) {
        let Some(properties) = w_child(self.part, paragraph, "pPr") else {
            return;
        };
        let mark_properties = w_child(self.part, properties, "rPr");
        for change in reviewed_within(self.part, properties) {
            let of_mark = self.part.parent(change) == mark_properties
                && MARKS.iter().any(|local| self.part.is(change, W, local));
            if mark || !of_mark {
                self.found.insert(change);
            }
        }
    }
}

/// What a review knows of the paragraphs that it changes before it changes them.
struct Before {
    /// The paragraphs of the text that the review changes, in order, each with its text when
    /// it is a paragraph of the text and none when another paragraph reads its content.
    group: Vec<(NodeKey, Option<String>)>,
    /// The paragraphs that hold a revision element of the review, the paragraphs whose marks
    /// go and those that take their content, each with the outermost table that holds it.
    touched: Vec<(NodeKey, Option<NodeKey>)>,
    /// The outermost tables whose properties or rows the review changes.
    tables: Vec<NodeKey>,
    /// The paragraphs within the rows that the review removes, outside the group, each with
    /// the bytes of its text.
    removed: Vec<(NodeKey, usize)>,
    /// The first paragraph of the text after the group, which takes the places of the group
    /// when none of its paragraphs stays.
    after: Option<(NodeKey, String)>,
}

/// What the review of a range meets: the paragraphs that it reads, the revision elements that
/// it takes and the paragraphs that it touches.
type Met = (Vec<NodeKey>, BTreeSet<NodeKey>, Vec<NodeKey>);

impl SourceDocument {
    /// The authors of the tracked changes that the review of `range` takes
    /// (`Edit::AcceptRevisions` and `Edit::RejectRevisions`), an empty name for a change
    /// without one. They hold the authors of the changes of the properties of the paragraphs,
    /// the cells, the rows and the tables that the range meets, which
    /// [`SourceDocument::tracked_changes`] does not list. The document stays as it is.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the review before it changes anything, such as
    /// [`Refusal::OffText`] or [`Refusal::Backward`] when `range` does not name a forward span
    /// of the current version's text.
    pub fn review_authors(&self, range: EditRange) -> Result<BTreeSet<String>, Refusal> {
        let mut work = Work::new(
            (self.main.clone(), self.parts.clone()),
            (self.markup_mode, &self.definitions),
            self.numbers.clone(),
            false,
        );
        let (_, found, _) = work.meet_range(range)?;
        Ok(found
            .into_iter()
            .map(|node| {
                work.part
                    .attribute(node, Some(W), "author")
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect())
    }
}

impl Work<'_> {
    /// Accepts (`accept`) or rejects the tracked changes that `range` meets, and gives the
    /// range over the same text after the review.
    pub(super) fn review_range(
        &mut self,
        range: EditRange,
        accept: bool,
    ) -> Result<EditRange, Refusal> {
        let (paragraphs, mut found, touched) = self.meet_range(range)?;
        for node in &found {
            check_unlocked(&self.part, *node)?;
        }
        let dissolving = self.take_dissolving(&paragraphs, &mut found, accept);
        if found.is_empty() && dissolving.is_empty() {
            return Ok(range);
        }
        let before = self.before_review(paragraphs, (&found, &touched, &dissolving), accept);
        self.apply_review(&found, accept)?;
        for paragraph in dissolving {
            if !is_gone(&self.part, paragraph) {
                self.dissolve(paragraph, accept)?;
            }
        }
        let step = self.record_review(&before)?;
        let selection = step.map_range(range);
        self.positions.then(&step);
        Ok(selection)
    }

    /// What the review of `range` meets, after each tracked change that holds content on both
    /// sides of an end of a range that is no caret splits there.
    fn meet_range(&mut self, range: EditRange) -> Result<Met, Refusal> {
        let paragraphs = self.reviewed_paragraphs(range)?;
        let caret =
            range.start.paragraph == range.end.paragraph && range.start.offset == range.end.offset;
        if !caret {
            self.split_changes_at(range.start)?;
            self.split_changes_at(range.end)?;
        }
        let (found, touched) = self.met_changes(range, &paragraphs, caret);
        Ok((paragraphs, found, touched))
    }

    /// The paragraphs of `range` in the order of its story, with the paragraphs whose content
    /// the paragraphs of its text read: from the first paragraph that its first paragraph
    /// reads to its last paragraph.
    fn reviewed_paragraphs(&self, range: EditRange) -> Result<Vec<NodeKey>, Refusal> {
        let (first, last) = (range.start.paragraph, range.end.paragraph);
        let at = |position: EditPosition| position.offset..position.offset;
        check_range(&self.text_map(first)?, &at(range.start))?;
        check_range(&self.text_map(last)?, &at(range.end))?;
        if first == last && range.start.offset > range.end.offset {
            return Err(Refusal::Backward);
        }
        let mut found = segments(&self.part, first, self.markup_mode);
        let mut paragraph = first;
        while paragraph != last {
            paragraph = self.next_paragraph(paragraph).ok_or(Refusal::Backward)?;
            found.push(paragraph);
        }
        Ok(found)
    }

    /// Splits each tracked change, and each run whose properties hold a tracked change, that
    /// holds content on both sides of the place `at`, up to the element above the outermost
    /// of them, so that each lies on one side.
    fn split_changes_at(&mut self, at: EditPosition) -> Result<(), Refusal> {
        let map = self.text_map(at.paragraph)?;
        let place = map
            .position(at.offset, Affinity::Before)
            .ok_or(Refusal::OffText)?;
        match place {
            SourcePosition::Text { node, .. } => {
                let (index, piece) = piece_of(&map, node)?;
                let element = piece.node;
                let local = at.offset - piece.start;
                let Some(host) = self.change_host(element) else {
                    return Ok(());
                };
                let container = self.part.parent(element).ok_or(Refusal::NotEditable)?;
                let inner = self.split_piece(&map, index, local)?;
                self.split_up(container, inner, host).map(|_| ())
            }
            SourcePosition::Beside { element, after } => {
                let Some(host) = self.change_host(element) else {
                    return Ok(());
                };
                let container = self.part.parent(element).ok_or(Refusal::NotEditable)?;
                let index = index_in_parent(&self.part, element).ok_or(Refusal::NotEditable)?;
                self.split_up(container, index + usize::from(after), host)
                    .map(|_| ())
            }
            SourcePosition::Empty { .. } => Ok(()),
        }
    }

    /// The element above the outermost tracked change, or run whose properties hold a
    /// tracked change, that holds `element` within its paragraph; none when no such element
    /// holds it.
    fn change_host(&self, element: NodeKey) -> Option<NodeKey> {
        let mut outermost = None;
        let mut at = self.part.parent(element);
        while let Some(node) = at.filter(|node| !self.part.is(*node, W, "p")) {
            if self.holds_change(node) {
                outermost = Some(node);
            }
            at = self.part.parent(node);
        }
        outermost.and_then(|node| self.part.parent(node))
    }

    /// Whether `node` is a tracked change that holds runs, or a run whose properties hold a
    /// tracked change.
    fn holds_change(&self, node: NodeKey) -> bool {
        MARKS.iter().any(|local| self.part.is(node, W, local))
            || (self.part.is(node, W, "r")
                && w_child(&self.part, node, "rPr")
                    .is_some_and(|properties| !reviewed_within(&self.part, properties).is_empty()))
    }

    /// The revision elements that `range` meets among `paragraphs`, and the paragraphs that
    /// it touches.
    fn met_changes(
        &self,
        range: EditRange,
        paragraphs: &[NodeKey],
        caret: bool,
    ) -> (BTreeSet<NodeKey>, Vec<NodeKey>) {
        let mut found = BTreeSet::new();
        let mut touched = Vec::new();
        for paragraph in paragraphs {
            let Ok(map) = self.text_map(*paragraph) else {
                continue;
            };
            let reach = Reach {
                start: if *paragraph == range.start.paragraph {
                    range.start.offset
                } else {
                    0
                },
                end: if *paragraph == range.end.paragraph {
                    range.end.offset
                } else {
                    map.text().len()
                },
                caret,
                past_end: *paragraph != range.end.paragraph,
            };
            self.meet_paragraph((*paragraph, &map), reach, (&mut found, &mut touched));
        }
        for paragraph in &touched {
            found.extend(self.table_changes(*paragraph));
        }
        (found, touched)
    }

    /// Adds the revision elements of the paragraph `paragraph`, of the text of `map`, that
    /// `reach` meets, and those of the paragraphs whose content it reads, to `found`, and the
    /// paragraphs that it touches to `touched`.
    fn meet_paragraph(
        &self,
        (paragraph, map): (NodeKey, &TextSourceMap),
        reach: Reach,
        (found, touched): (&mut BTreeSet<NodeKey>, &mut Vec<NodeKey>),
    ) {
        let mut meeting = Meeting::new(&self.part, map, reach);
        let read = segments(&self.part, paragraph, self.markup_mode);
        let last = read.len().saturating_sub(1);
        for (index, segment) in read.into_iter().enumerate() {
            let from = meeting.at;
            for child in self.part.element_children(segment) {
                meeting.visit(child);
            }
            let to = meeting.at;
            let mark = reach.passes(to, index == last);
            if mark || reach.meets((from, to)) {
                touched.push(segment);
                meeting.meet_properties(segment, mark);
            }
        }
        found.extend(meeting.found);
    }

    /// The changes of the properties of the cells, rows and tables that hold `paragraph`, in
    /// its story.
    fn table_changes(&self, paragraph: NodeKey) -> Vec<NodeKey> {
        let mut found = Vec::new();
        let mut at = self.part.parent(paragraph);
        while let Some(node) = at.filter(|node| !self.is_story_edge(*node)) {
            for child in self.part.element_children(node) {
                if TABLE_PROPERTIES
                    .iter()
                    .any(|local| self.part.is(child, W, local))
                {
                    found.extend(reviewed_within(&self.part, child));
                }
            }
            at = self.part.parent(node);
        }
        found
    }

    /// Whether `node` holds a story or an object, where the walk up from a paragraph stops.
    fn is_story_edge(&self, node: NodeKey) -> bool {
        is_other_story(&self.part, node)
            || STORY_ROOTS.iter().any(|local| self.part.is(node, W, local))
    }

    /// The paragraphs among `paragraphs` whose marks the review removes, in order: the marks
    /// that `found` holds of the kinds that remove what they mark, which leave `found`.
    fn take_dissolving(
        &self,
        paragraphs: &[NodeKey],
        found: &mut BTreeSet<NodeKey>,
        accept: bool,
    ) -> Vec<NodeKey> {
        let mut dissolving = Vec::new();
        for paragraph in paragraphs {
            let marks = self.removing_marks_of(*paragraph, accept);
            let taken: Vec<NodeKey> = marks
                .into_iter()
                .filter(|mark| found.remove(mark))
                .collect();
            if !taken.is_empty() {
                dissolving.push(*paragraph);
            }
        }
        dissolving
    }

    /// The tracked changes of the mark of `paragraph` that remove what they mark under the
    /// review (`accept`).
    fn removing_marks_of(&self, paragraph: NodeKey, accept: bool) -> Vec<NodeKey> {
        let Some(mark) = w_child(&self.part, paragraph, "pPr")
            .and_then(|properties| w_child(&self.part, properties, "rPr"))
        else {
            return Vec::new();
        };
        let locals = removing_marks(accept);
        self.part
            .element_children(mark)
            .filter(|child| locals.iter().any(|local| self.part.is(*child, W, local)))
            .collect()
    }

    /// What the review of `found` and of the marks of `dissolving`, which touches the
    /// paragraphs `touched` among `paragraphs`, changes, found before it changes it.
    fn before_review(
        &self,
        mut paragraphs: Vec<NodeKey>,
        (found, touched, dissolving): (&BTreeSet<NodeKey>, &[NodeKey], &[NodeKey]),
        accept: bool,
    ) -> Before {
        let absorbing = self.absorbing(&paragraphs, dissolving);
        paragraphs.extend(absorbing.iter().copied());
        let group = paragraphs
            .iter()
            .map(|paragraph| {
                let text = self
                    .text_map(*paragraph)
                    .ok()
                    .map(|map| map.text().to_owned());
                (*paragraph, text)
            })
            .collect();
        let mut held: Vec<NodeKey> = touched.to_vec();
        held.extend(found.iter().filter_map(|node| self.paragraph_of(*node)));
        held.extend(dissolving.iter().chain(&absorbing).copied());
        let mut seen = BTreeSet::new();
        held.retain(|paragraph| seen.insert(*paragraph));
        let touched = held
            .into_iter()
            .map(|paragraph| (paragraph, self.outermost_table(paragraph)))
            .collect();
        let rows = self.removed_rows(found, accept);
        let tables = self.changed_tables(found, &rows);
        let removed = self.removed_paragraphs(&rows, &paragraphs);
        let after = paragraphs
            .last()
            .and_then(|last| self.next_text_paragraph(*last));
        Before {
            group,
            touched,
            tables,
            removed,
            after,
        }
    }

    /// The paragraphs after the last of `paragraphs` that take its content when its mark goes
    /// (`dissolving`), up to the paragraph of the text that reads them.
    fn absorbing(&self, paragraphs: &[NodeKey], dissolving: &[NodeKey]) -> Vec<NodeKey> {
        let mut found = Vec::new();
        let Some(mut last) = paragraphs.last().copied() else {
            return found;
        };
        if !dissolving.contains(&last) {
            return found;
        }
        while let Some(next) =
            next_block(&self.part, last).filter(|next| self.part.is(*next, W, "p"))
        {
            found.push(next);
            if self.text_map(next).is_ok() {
                break;
            }
            last = next;
        }
        found
    }

    /// The paragraph that holds `node`, when a paragraph holds it.
    fn paragraph_of(&self, node: NodeKey) -> Option<NodeKey> {
        let mut at = self.part.parent(node);
        while let Some(parent) = at {
            if self.part.is(parent, W, "p") {
                return Some(parent);
            }
            at = self.part.parent(parent);
        }
        None
    }

    /// The outermost table that holds `node` in its story.
    fn outermost_table(&self, node: NodeKey) -> Option<NodeKey> {
        let mut found = None;
        let mut at = self.part.parent(node);
        while let Some(parent) = at.filter(|parent| !self.is_story_edge(*parent)) {
            if self.part.is(parent, W, "tbl") {
                found = Some(parent);
            }
            at = self.part.parent(parent);
        }
        found
    }

    /// The rows that the review of `found` removes: those whose properties hold a mark that
    /// removes what it marks under the review (`accept`).
    fn removed_rows(&self, found: &BTreeSet<NodeKey>, accept: bool) -> Vec<NodeKey> {
        let locals = removing_marks(accept);
        found
            .iter()
            .filter(|node| locals.iter().any(|local| self.part.is(**node, W, local)))
            .filter_map(|node| self.part.parent(*node))
            .filter(|properties| self.part.is(*properties, W, "trPr"))
            .filter_map(|properties| self.part.parent(properties))
            .collect()
    }

    /// The outermost tables of the changes of `found` outside paragraphs, and of `rows`.
    fn changed_tables(&self, found: &BTreeSet<NodeKey>, rows: &[NodeKey]) -> Vec<NodeKey> {
        let mut tables: Vec<NodeKey> = found
            .iter()
            .filter(|node| self.paragraph_of(**node).is_none())
            .chain(rows)
            .filter_map(|node| self.outermost_table(*node))
            .collect();
        let mut seen = BTreeSet::new();
        tables.retain(|table| seen.insert(*table));
        tables
    }

    /// The paragraphs within `rows` that `paragraphs` lacks, each with the bytes of its text.
    fn removed_paragraphs(
        &self,
        rows: &[NodeKey],
        paragraphs: &[NodeKey],
    ) -> Vec<(NodeKey, usize)> {
        rows.iter()
            .flat_map(|row| self.paragraphs_within(*row))
            .filter(|paragraph| !paragraphs.contains(paragraph))
            .filter_map(|paragraph| {
                let map = self.text_map(paragraph).ok()?;
                Some((paragraph, map.text().len()))
            })
            .collect()
    }

    /// The first paragraph of the text after `paragraph` in its story, with its text.
    fn next_text_paragraph(&self, paragraph: NodeKey) -> Option<(NodeKey, String)> {
        let mut at = paragraph;
        loop {
            at = self.next_paragraph(at)?;
            if let Ok(map) = self.text_map(at) {
                return Some((at, map.text().to_owned()));
            }
        }
    }

    /// Accepts (`accept`) or rejects the revision elements `found` with the shared review of
    /// tracked changes.
    fn apply_review(&mut self, found: &BTreeSet<NodeKey>, accept: bool) -> Result<(), Refusal> {
        if found.is_empty() {
            return Ok(());
        }
        let root = self.part.root_element().map_err(Refusal::Xml)?;
        let rewrites = review_of(&self.part, 0, Targets::Nodes(found), accept, root);
        rewrite::apply(&mut self.part, rewrites).map_err(|fault| Refusal::Xml(fault.fault))
    }

    /// Removes the mark of `paragraph` as the review (`accept`) removes it: the paragraph's
    /// content goes to the start of the next paragraph, which keeps its properties; with no
    /// paragraph next, the paragraph stays, or goes when it is empty and a table follows it,
    /// or a rejection leaves another paragraph before it or it stands outside a cell.
    fn dissolve(&mut self, paragraph: NodeKey, accept: bool) -> Result<(), Refusal> {
        for mark in self.removing_marks_of(paragraph, accept) {
            self.remove(mark)?;
        }
        match next_block(&self.part, paragraph) {
            Some(next) if self.part.is(next, W, "p") => self.give_content(paragraph, next),
            next => {
                let before_table = next.is_some_and(|next| self.part.is(next, W, "tbl"));
                self.drop_if_empty(paragraph, before_table, accept)
            }
        }
    }

    /// Moves the content of `paragraph` to the start of the content of `next`, and removes
    /// `paragraph`.
    fn give_content(&mut self, paragraph: NodeKey, next: NodeKey) -> Result<(), Refusal> {
        let content: Vec<NodeKey> = self
            .part
            .element_children(paragraph)
            .filter(|child| !self.part.is(*child, W, "pPr"))
            .collect();
        let first = w_child(&self.part, next, "pPr")
            .and_then(|properties| index_in_parent(&self.part, properties))
            .map_or(0, |at| at + 1);
        for (index, child) in (first..).zip(content) {
            self.part.move_node(child, next, index)?;
        }
        self.remove(paragraph)
    }

    /// Removes `paragraph`, whose mark went with no paragraph after it, when it is empty and
    /// a table follows it (`before_table`), or a rejection (`accept` false) leaves a paragraph
    /// before it or it stands outside a cell. A cell left without a paragraph takes an empty
    /// one.
    fn drop_if_empty(
        &mut self,
        paragraph: NodeKey,
        before_table: bool,
        accept: bool,
    ) -> Result<(), Refusal> {
        let empty = self
            .part
            .element_children(paragraph)
            .all(|child| self.part.is(child, W, "pPr"));
        let parent = self
            .part
            .parent(paragraph)
            .ok_or(Refusal::NoSuchParagraph)?;
        let in_cell = self.part.is(parent, W, "tc");
        let after_paragraph = self
            .part
            .element_children(parent)
            .take_while(|child| *child != paragraph)
            .any(|child| self.part.is(child, W, "p"));
        if !(empty && (before_table || (!accept && (after_paragraph || !in_cell)))) {
            return Ok(());
        }
        self.remove(paragraph)?;
        let holds_paragraph = self
            .part
            .element_children(parent)
            .any(|child| self.part.is(child, W, "p"));
        if in_cell && !holds_paragraph {
            let name = w_name(&self.part, parent, "p")?;
            let count = self.part.child_count(parent);
            self.part
                .replace_children(parent, count..count, &format!("<{name}/>"))?;
        }
        Ok(())
    }

    /// Records what the review changed, found by what it knew before, and gives the map of the
    /// places of the text through it: the text of the group of paragraphs read as one text
    /// goes to the paragraphs of the group that stay, and the text of the removed rows to the
    /// first of them.
    fn record_review(&mut self, before: &Before) -> Result<PositionMap, Refusal> {
        let old: Vec<(NodeKey, &str)> = before
            .group
            .iter()
            .filter_map(|(paragraph, text)| Some((*paragraph, text.as_deref()?)))
            .collect();
        let mut new: Vec<(NodeKey, String)> = before
            .group
            .iter()
            .filter(|(paragraph, _)| !is_gone(&self.part, *paragraph))
            .filter_map(|(paragraph, _)| {
                let map = self.text_map(*paragraph).ok()?;
                Some((*paragraph, map.text().to_owned()))
            })
            .collect();
        let mut old = old;
        if new.is_empty() {
            let (after, text) = before.after.as_ref().ok_or(Refusal::NoSuchParagraph)?;
            old.push((*after, text));
            new.push((*after, text.clone()));
        }
        self.record_text(&old, &new);
        self.record_blocks(before);
        let mut step = PositionMap::default();
        let joined = |texts: Vec<&str>| texts.concat();
        let kept = kept(
            &joined(old.iter().map(|(_, text)| *text).collect()),
            &joined(new.iter().map(|(_, text)| text.as_str()).collect()),
        );
        let lengths = |paragraph: &NodeKey, text: &str| (*paragraph, text.len());
        let first = new.first().map(|(paragraph, _)| *paragraph);
        step.regrouped(
            old.iter()
                .map(|(paragraph, text)| lengths(paragraph, text))
                .collect(),
            new.iter()
                .map(|(paragraph, text)| lengths(paragraph, text))
                .collect(),
            kept,
        );
        if let Some(first) = first {
            for (paragraph, length) in &before.removed {
                step.replaced(*paragraph, 0..*length, 0);
                step.moved((*paragraph, 0), (first, 0), false);
            }
        }
        Ok(step)
    }

    /// Records the change of the text of each paragraph of `old` that stays in `new`.
    fn record_text(&mut self, old: &[(NodeKey, &str)], new: &[(NodeKey, String)]) {
        for (paragraph, before) in old {
            let Some((_, after)) = new.iter().find(|(key, _)| key == paragraph) else {
                continue;
            };
            if before == after {
                continue;
            }
            let (prefix, suffix) = kept(before, after);
            self.changes.text.push(TextChange {
                paragraph: *paragraph,
                range: prefix..before.len() - suffix,
                inserted: after.len() - suffix - prefix,
            });
        }
    }

    /// Records the paragraphs and tables that the review changed or removed.
    fn record_blocks(&mut self, before: &Before) {
        for (paragraph, table) in &before.touched {
            let change = match (is_gone(&self.part, *paragraph), table) {
                (false, _) => BlockChange::Changed { node: *paragraph },
                (true, Some(table)) => self.block_change(*table),
                (true, None) => BlockChange::Removed { node: *paragraph },
            };
            self.changes.record(change);
        }
        for table in &before.tables {
            let change = self.block_change(*table);
            self.changes.record(change);
        }
    }

    /// The change of the block `node`: removed when it is gone, else changed.
    fn block_change(&self, node: NodeKey) -> BlockChange {
        if is_gone(&self.part, node) {
            BlockChange::Removed { node }
        } else {
            BlockChange::Changed { node }
        }
    }
}
