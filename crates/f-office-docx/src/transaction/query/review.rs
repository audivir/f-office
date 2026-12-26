//! What a reviewer reads of a source: its comment threads (**Comment thread**), each with its
//! replies, its resolved state and the range of the body's text that it marks, and its tracked
//! changes (**Tracked change**), each a run of the changes of one kind by one author with its
//! text and its range, both in reading order.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use f_office_xml::{NodeKey, XmlPart};

use super::super::lower::{segments, text_map};
use super::super::markup::{elements, w_child};
use super::super::navigation::path;
use super::super::{EditPosition, EditRange, SourceDocument};
use crate::ns::{self, W, W14, W15};
use crate::on_off::on_only_for_1_or_true;
use crate::text_source::{Affinity, TextSourceMap};

/// The elements of a tracked insertion, deletion or move of text or of a paragraph's mark, with
/// the kind of change of each.
const REVISIONS: [(&str, TrackedChangeKind); 4] = [
    ("ins", TrackedChangeKind::Insertion),
    ("del", TrackedChangeKind::Deletion),
    ("moveFrom", TrackedChangeKind::MoveFrom),
    ("moveTo", TrackedChangeKind::MoveTo),
];

/// A comment of a **comment thread**: the thread's first comment or a reply to it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ThreadComment {
    /// The comment's ID (`w:id`), which the edits of comments take.
    pub id: String,
    /// The comment's author (`w:author`).
    pub author: String,
    /// The comment's date (`w:date`), when it has one.
    pub date: Option<String>,
    /// The text of the comment's paragraphs, one `\n` between two paragraphs.
    pub text: String,
}

/// A comment of the comments part with its replies (**Comment thread**), as Word's comments
/// pane shows a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CommentThread {
    /// The thread's first comment.
    pub comment: ThreadComment,
    /// The replies, in the order of the comments part.
    pub replies: Vec<ThreadComment>,
    /// Whether the thread is resolved (`w15:done` of the first comment's entry).
    pub resolved: bool,
    /// The text of the body that the comment marks, from the start of its range to its end, or
    /// a caret at its reference when it has no range; `None` when its marks stand in no
    /// paragraph of the body.
    pub range: Option<EditRange>,
}

/// What a **tracked change** does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrackedChangeKind {
    /// Text or a paragraph's mark inserted (`w:ins`).
    Insertion,
    /// Text or a paragraph's mark deleted (`w:del`).
    Deletion,
    /// Text moved away from here (`w:moveFrom`).
    MoveFrom,
    /// Text moved to here (`w:moveTo`).
    MoveTo,
    /// The properties of runs changed (`w:rPrChange`).
    Formatting,
}

/// A run of tracked changes of one kind by one author with nothing untracked between them
/// (**Tracked change**), as Word's balloons and the cards of the editor show one change.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackedChange {
    /// What the change does.
    pub kind: TrackedChangeKind,
    /// The author of its first change (`w:author`).
    pub author: String,
    /// The date of its first change (`w:date`), when it has one.
    pub date: Option<String>,
    /// The text that it changes, a paragraph's mark as `\n`.
    pub text: String,
    /// The text that it changes, which `Edit::AcceptRevisions` and `Edit::RejectRevisions` take:
    /// a paragraph's mark from the end of its paragraph to the start of the next one.
    pub range: EditRange,
}

/// One change of a **tracked change**: a piece of text, an element in the text or a
/// paragraph's mark, with the change that holds it.
struct Atom {
    kind: TrackedChangeKind,
    author: String,
    date: Option<String>,
    start: EditPosition,
    end: EditPosition,
    text: String,
}

/// The kind of a mark of a comment in the main part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkKind {
    /// The start of the comment's range, `w:commentRangeStart`.
    Start,
    /// The end of the comment's range, `w:commentRangeEnd`.
    End,
    /// The run of the comment's reference, `w:commentReference`.
    Reference,
}

impl MarkKind {
    /// Each kind with the local name of its element.
    const NAMES: [(Self, &'static str); 3] = [
        (Self::Start, "commentRangeStart"),
        (Self::End, "commentRangeEnd"),
        (Self::Reference, "commentReference"),
    ];

    /// Whether `local` is the local name of the element of a mark of a comment.
    fn is_name(local: &str) -> bool {
        Self::NAMES.iter().any(|(_, name)| *name == local)
    }

    /// The side of its place that a mark of this kind holds to: the start of a range holds to
    /// the text after it, and the other marks to the text before them.
    const fn affinity(self) -> Affinity {
        match self {
            Self::Start => Affinity::After,
            Self::End | Self::Reference => Affinity::Before,
        }
    }
}

/// The marks of the comments that a walk of the paragraphs finds, each by its comment's ID.
#[derive(Default)]
struct Marks {
    starts: HashMap<String, EditPosition>,
    ends: HashMap<String, EditPosition>,
    references: HashMap<String, EditPosition>,
}

impl Marks {
    /// The marks of the kind `kind`.
    const fn of(&self, kind: MarkKind) -> &HashMap<String, EditPosition> {
        match kind {
            MarkKind::Start => &self.starts,
            MarkKind::End => &self.ends,
            MarkKind::Reference => &self.references,
        }
    }

    /// The marks of the kind `kind`, to add to.
    const fn of_mut(&mut self, kind: MarkKind) -> &mut HashMap<String, EditPosition> {
        match kind {
            MarkKind::Start => &mut self.starts,
            MarkKind::End => &mut self.ends,
            MarkKind::Reference => &mut self.references,
        }
    }

    /// The range of each comment by its ID, which `order` orders the places of: from its start
    /// to its end, a caret at its start when its end stands before it, or a caret at its
    /// reference when it has no range.
    fn ranges(
        &self,
        order: impl Fn(EditPosition, EditPosition) -> Ordering,
    ) -> HashMap<String, EditRange> {
        let mut ranges: HashMap<String, EditRange> = self
            .references
            .iter()
            .map(|(id, reference)| (id.clone(), EditRange::caret(*reference)))
            .collect();
        for (id, start) in &self.starts {
            let Some(end) = self.ends.get(id) else {
                continue;
            };
            let range = if order(*start, *end).is_le() {
                EditRange::new(*start, *end)
            } else {
                EditRange::caret(*start)
            };
            ranges.insert(id.clone(), range);
        }
        ranges
    }
}

impl SourceDocument {
    /// The comment threads of the source in the order of the comments part: each comment that
    /// replies to no other comment, with the replies whose entries of the extended comments
    /// part lead to it.
    #[must_use]
    pub fn comment_threads(&self) -> Vec<CommentThread> {
        let Some(part) = self
            .parts
            .part_by_type(ns::REL_COMMENTS)
            .and_then(|name| self.parts.xml(&name))
        else {
            return Vec::new();
        };
        let Ok(root) = part.root_element() else {
            return Vec::new();
        };
        let entries = self.comment_entries();
        let comments: Vec<(ThreadComment, Option<String>)> = part
            .children(root)
            .filter(|node| part.is(*node, W, "comment"))
            .filter_map(|node| self.thread_comment(part, node))
            .collect();
        let by_paragraph: HashMap<&str, usize> = comments
            .iter()
            .enumerate()
            .filter_map(|(index, (_, paragraph))| Some((paragraph.as_deref()?, index)))
            .collect();
        // The first comment of each comment's thread: the comment that the parents of the
        // entries lead to, at most one step for each comment so that a loop ends.
        let first_of = |index: usize| {
            let mut at = index;
            for _ in 0..comments.len() {
                let parent = comments
                    .get(at)
                    .and_then(|(_, paragraph)| entries.get(paragraph.as_deref()?))
                    .and_then(|(parent, _)| parent.as_deref())
                    .and_then(|parent| by_paragraph.get(parent));
                match parent {
                    Some(&parent) if parent != at => at = parent,
                    _ => break,
                }
            }
            at
        };
        let ranges = self.comment_ranges();
        let mut threads: Vec<(usize, CommentThread)> = Vec::new();
        for (index, (comment, paragraph)) in comments.iter().enumerate() {
            let first = first_of(index);
            if first == index {
                let resolved = paragraph
                    .as_deref()
                    .and_then(|paragraph| entries.get(paragraph))
                    .is_some_and(|(_, done)| *done);
                threads.push((
                    index,
                    CommentThread {
                        range: ranges.get(&comment.id).copied(),
                        comment: comment.clone(),
                        replies: Vec::new(),
                        resolved,
                    },
                ));
            } else if let Some((_, thread)) = threads.iter_mut().find(|(at, _)| *at == first) {
                thread.replies.push(comment.clone());
            }
        }
        threads.into_iter().map(|(_, thread)| thread).collect()
    }

    /// The tracked changes of the body in reading order: of its text, of the elements in its
    /// text and of its paragraphs' marks, and the changes of the properties of its runs, as far
    /// as the text of the source's markup mode shows them, which shows every change in
    /// `MarkupMode::AllMarkup`. A body without an element of a change costs one walk of its
    /// nodes, and the list reads the text of a paragraph only when the paragraph holds such an
    /// element.
    #[must_use]
    pub fn tracked_changes(&self) -> Vec<TrackedChange> {
        let part = &self.main;
        if !self
            .body()
            .is_some_and(|body| holds_element(part, &[body], is_change))
        {
            return Vec::new();
        }
        let paragraphs = self.paragraphs();
        let mut changes: Vec<TrackedChange> = Vec::new();
        for (index, paragraph) in paragraphs.iter().enumerate() {
            if !holds_element(
                part,
                &segments(part, *paragraph, self.markup_mode),
                is_change,
            ) {
                continue;
            }
            let Ok(map) = text_map(part, *paragraph, self.markup_mode) else {
                continue;
            };
            let next = paragraphs.get(index + 1).copied();
            for atom in atoms(part, &map, next) {
                let joins = changes.last().is_some_and(|last| {
                    last.kind == atom.kind
                        && last.author == atom.author
                        && last.range.end.paragraph == atom.start.paragraph
                        && last.range.end.offset == atom.start.offset
                });
                match changes.last_mut() {
                    Some(last) if joins => {
                        last.text.push_str(&atom.text);
                        last.range = EditRange::new(last.range.start, atom.end);
                    }
                    _ => changes.push(TrackedChange {
                        kind: atom.kind,
                        author: atom.author,
                        date: atom.date,
                        text: atom.text,
                        range: EditRange::new(atom.start, atom.end),
                    }),
                }
            }
        }
        changes
    }

    /// The entries of the extended comments part, each by its paragraph ID: the paragraph ID
    /// of its parent and whether its thread is resolved.
    fn comment_entries(&self) -> HashMap<String, (Option<String>, bool)> {
        let Some(part) = self
            .parts
            .part_by_type(ns::REL_COMMENTS_EXTENDED)
            .and_then(|name| self.parts.xml(&name))
        else {
            return HashMap::new();
        };
        elements(part)
            .filter(|node| part.is(*node, W15, "commentEx"))
            .filter_map(|node| {
                let own = part.attribute(node, Some(W15), "paraId")?;
                let parent = part.attribute(node, Some(W15), "paraIdParent");
                let done = part
                    .attribute(node, Some(W15), "done")
                    .is_some_and(on_only_for_1_or_true);
                Some((own.to_owned(), (parent.map(str::to_owned), done)))
            })
            .collect()
    }

    /// The comment `node` of the comments part `part`, with the paragraph ID of its last
    /// paragraph.
    fn thread_comment(
        &self,
        part: &XmlPart,
        node: NodeKey,
    ) -> Option<(ThreadComment, Option<String>)> {
        let id = part.attribute(node, Some(W), "id")?.to_owned();
        let paragraphs: Vec<NodeKey> = part
            .children(node)
            .filter(|child| part.is(*child, W, "p"))
            .collect();
        let text = paragraphs
            .iter()
            .map(|paragraph| {
                TextSourceMap::of(part, *paragraph, self.markup_mode)
                    .text()
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let paragraph_id = paragraphs
            .last()
            .and_then(|paragraph| part.attribute(*paragraph, Some(W14), "paraId"))
            .map(str::to_owned);
        let comment = ThreadComment {
            id,
            author: part
                .attribute(node, Some(W), "author")
                .unwrap_or_default()
                .to_owned(),
            date: part.attribute(node, Some(W), "date").map(str::to_owned),
            text,
        };
        Some((comment, paragraph_id))
    }

    /// The range of each comment of the main part by its ID: from the start of its range to
    /// its end, or a caret at its reference for a comment without a range. It reads the text
    /// of a paragraph only when the paragraph holds a mark of a comment.
    fn comment_ranges(&self) -> HashMap<String, EditRange> {
        let paragraphs = self.paragraphs();
        let mut marks = Marks::default();
        for paragraph in &paragraphs {
            let segments = segments(&self.main, *paragraph, self.markup_mode);
            if !holds_element(&self.main, &segments, MarkKind::is_name) {
                continue;
            }
            if let Ok(map) = text_map(&self.main, *paragraph, self.markup_mode) {
                comment_marks(&self.main, &segments, &map, &mut marks);
            }
        }
        self.place_marks_between_paragraphs(&paragraphs, &mut marks);
        marks.ranges(|start, end| self.order(start, end))
    }

    /// Places the marks of comments that stand between the paragraphs `paragraphs`, which the
    /// walk of each paragraph does not reach.
    fn place_marks_between_paragraphs(&self, paragraphs: &[NodeKey], marks: &mut Marks) {
        let part = &self.main;
        let mut paths: Option<Vec<(Vec<usize>, NodeKey)>> = None;
        for node in elements(part) {
            let Some((kind, id)) = comment_mark(part, node) else {
                continue;
            };
            if marks.of(kind).contains_key(id) {
                continue;
            }
            let paths = paths.get_or_insert_with(|| {
                paragraphs
                    .iter()
                    .map(|paragraph| (path(part, *paragraph), *paragraph))
                    .collect()
            });
            if let Some(place) = self.place_between(paths, &path(part, node), kind) {
                marks.of_mut(kind).insert(id.to_owned(), place);
            }
        }
    }

    /// The place of a mark of the kind `kind` at the path `at` between paragraphs, whose paths
    /// `paths` gives in the order of the document: the start of the paragraph after it for the
    /// start of a range, else the end of the paragraph before it.
    fn place_between(
        &self,
        paths: &[(Vec<usize>, NodeKey)],
        at: &[usize],
        kind: MarkKind,
    ) -> Option<EditPosition> {
        match kind {
            MarkKind::Start => paths
                .iter()
                .find(|(paragraph, _)| paragraph.as_slice() > at)
                .map(|(_, paragraph)| EditPosition::new(*paragraph, 0, Affinity::After)),
            MarkKind::End | MarkKind::Reference => {
                let (_, paragraph) = paths
                    .iter()
                    .rev()
                    .find(|(paragraph, _)| paragraph.as_slice() < at)?;
                let end = text_map(&self.main, *paragraph, self.markup_mode)
                    .ok()?
                    .text()
                    .len();
                Some(EditPosition::new(*paragraph, end, Affinity::Before))
            }
        }
    }
}

/// Whether an element of WordprocessingML within the nodes `roots`, such as the body or the
/// paragraphs whose text a paragraph reads, has a local name that `wanted` takes. The walk reads
/// the names of the nodes only, which costs far less than their text.
fn holds_element(part: &XmlPart, roots: &[NodeKey], wanted: fn(&str) -> bool) -> bool {
    let mut stack = roots.to_vec();
    while let Some(node) = stack.pop() {
        let Some(name) = part.name(node) else {
            continue;
        };
        if name.namespace == Some(W) && wanted(name.local) {
            return true;
        }
        stack.extend(part.children(node));
    }
    false
}

/// Whether `local` is the local name of an element that the list of tracked changes reads: a
/// change of text, of an element in the text or of a paragraph's mark, or the change of the
/// properties of a run.
fn is_change(local: &str) -> bool {
    local == "rPrChange" || REVISIONS.iter().any(|(name, _)| *name == local)
}

/// The kind and the comment's ID of `node` when it is a mark of a comment in the main part.
fn comment_mark(part: &XmlPart, node: NodeKey) -> Option<(MarkKind, &str)> {
    let (kind, _) = MarkKind::NAMES
        .into_iter()
        .find(|(_, local)| part.is(node, W, local))?;
    Some((kind, part.attribute(node, Some(W), "id")?))
}

/// Records where the marks of comments in `segments`, whose text `map` reads, stand in that
/// text: after the last piece of text or element in the text before them, in the order of the
/// document.
fn comment_marks(part: &XmlPart, segments: &[NodeKey], map: &TextSourceMap, marks: &mut Marks) {
    let walk = map.walk();
    let mut ends: HashMap<NodeKey, usize> = HashMap::new();
    for piece in &walk.pieces {
        ends.insert(piece.node, piece.end());
    }
    for stop in &walk.stops {
        let end = stop.at + stop.width;
        ends.entry(stop.node)
            .and_modify(|at| *at = (*at).max(end))
            .or_insert(end);
    }
    let paragraph = map.paragraph();
    let mut offset = 0;
    for segment in segments {
        let mut stack: Vec<NodeKey> = part.children(*segment).collect();
        stack.reverse();
        while let Some(node) = stack.pop() {
            if let Some(end) = ends.get(&node) {
                offset = *end;
            }
            if let Some((kind, id)) = comment_mark(part, node) {
                marks
                    .of_mut(kind)
                    .entry(id.to_owned())
                    .or_insert_with(|| EditPosition::new(paragraph, offset, kind.affinity()));
                continue;
            }
            let mut children: Vec<NodeKey> = part.children(node).collect();
            children.reverse();
            stack.extend(children);
        }
    }
}

/// The changes of the paragraph of `map` in the order of its text: each piece of text and each
/// element in its text that a tracked change holds or whose run's properties changed, then its
/// mark's change, which reaches to the start of the paragraph `next` after it.
fn atoms(part: &XmlPart, map: &TextSourceMap, next: Option<NodeKey>) -> Vec<Atom> {
    let paragraph = map.paragraph();
    let walk = map.walk();
    // A literal tab of a `w:t` is a stop whose node is the piece's own, which the piece holds.
    let pieces: HashSet<NodeKey> = walk.pieces.iter().map(|piece| piece.node).collect();
    let mut items: Vec<(usize, usize, NodeKey)> = walk
        .pieces
        .iter()
        .map(|piece| (piece.start, piece.end(), piece.node))
        .chain(
            walk.stops
                .iter()
                .filter(|stop| stop.width > 0 && !pieces.contains(&stop.node))
                .map(|stop| (stop.at, stop.at + stop.width, stop.node)),
        )
        .collect();
    items.sort_by_key(|(start, end, _)| (*start, *end));
    let mut found = Vec::new();
    for (start, end, node) in items {
        let Some((kind, change)) = change_of(part, node, paragraph) else {
            continue;
        };
        found.push(Atom {
            kind,
            author: attribute(part, change, "author").unwrap_or_default(),
            date: attribute(part, change, "date"),
            start: EditPosition::new(paragraph, start, Affinity::After),
            end: EditPosition::new(paragraph, end, Affinity::Before),
            text: map.text().get(start..end).unwrap_or_default().to_owned(),
        });
    }
    let mark = w_child(part, paragraph, "pPr")
        .and_then(|properties| w_child(part, properties, "rPr"))
        .and_then(|properties| {
            REVISIONS.iter().find_map(|(local, kind)| {
                part.children(properties)
                    .find(|child| part.is(*child, W, local))
                    .map(|change| (*kind, change))
            })
        });
    if let Some((kind, change)) = mark {
        let length = map.text().len();
        let end = next.map_or(
            EditPosition::new(paragraph, length, Affinity::Before),
            |next| EditPosition::new(next, 0, Affinity::Before),
        );
        found.push(Atom {
            kind,
            author: attribute(part, change, "author").unwrap_or_default(),
            date: attribute(part, change, "date"),
            start: EditPosition::new(paragraph, length, Affinity::After),
            end,
            text: "\n".to_owned(),
        });
    }
    found
}

/// The innermost tracked change that holds `node` within `paragraph`, or else the change of the
/// properties of the run that holds it, with its kind.
fn change_of(
    part: &XmlPart,
    node: NodeKey,
    paragraph: NodeKey,
) -> Option<(TrackedChangeKind, NodeKey)> {
    let mut run = None;
    let mut at = part.parent(node);
    while let Some(current) = at.filter(|current| *current != paragraph) {
        if let Some((_, kind)) = REVISIONS
            .iter()
            .find(|(local, _)| part.is(current, W, local))
        {
            return Some((*kind, current));
        }
        if run.is_none() && part.is(current, W, "r") {
            run = Some(current);
        }
        at = part.parent(current);
    }
    let change =
        w_child(part, run?, "rPr").and_then(|properties| w_child(part, properties, "rPrChange"))?;
    Some((TrackedChangeKind::Formatting, change))
}

/// The value of the attribute `w:{local}` of `node`.
fn attribute(part: &XmlPart, node: NodeKey, local: &str) -> Option<String> {
    part.attribute(node, Some(W), local).map(str::to_owned)
}
