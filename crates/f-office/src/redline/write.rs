//! The writer of a redline into one part of the original (**Surgical writer**): what the
//! comparison of the stories of a part changes, kept as edits of its nodes as read, and written
//! into the editable part at the end, each edit at its node, so that every other byte of the
//! part stays.
//!
//! An edit puts new markup in place of a node, before or after it, or first or last among the
//! children of an element. A run whose pieces change is written again as runs of its pieces,
//! each with the run's own start tag and properties: the pieces that stay, those marked deleted
//! or moved away, those with new properties and a record of the old ones, and the new content
//! between them. The edits are written from the end of the part to its start and from the inside
//! out, and a run is written again from the part as the edits inside it left it, so that it
//! holds the edits of the text boxes inside it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::Range;

use f_office_xml::{Document as XmlDoc, Error as XmlError, NodeId, NodeKey, XmlPart, escaped};

use super::W_NS;
use super::markup::{Names, place, slice, start_tag};

/// The author and the date of each change of a redline, and the next `w:id` of an annotation.
pub(super) struct Marks<'t> {
    author: &'t str,
    date: Option<&'t str>,
    first: u64,
    next: u64,
}

impl<'t> Marks<'t> {
    /// The marks of `author` and `date`, whose IDs start above `above`, or at 0 when none.
    pub(super) fn new(author: &'t str, date: Option<&'t str>, above: Option<u64>) -> Self {
        let first = above.map_or(0, |above| above.saturating_add(1));
        Self {
            author,
            date,
            first,
            next: first,
        }
    }

    /// Whether the changes have a date.
    pub(super) const fn dated(&self) -> bool {
        self.date.is_some()
    }

    /// The IDs that the marks gave.
    pub(super) const fn given(&self) -> Range<u64> {
        self.first..self.next
    }

    /// A new ID of an annotation.
    pub(super) fn id(&mut self) -> u64 {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        id
    }

    /// The attributes of a new change for the names `names`, each after a space: the namespace's
    /// declaration when the names need one, a new ID, the author and the date.
    pub(super) fn attributes(&mut self, names: &Names) -> String {
        let id = self.id();
        let w = &names.attribute;
        let mut out = format!(
            r#"{} {w}id="{id}" {w}author="{}""#,
            names.declaration,
            escaped(self.author)
        );
        if let Some(date) = self.date {
            let _ = write!(out, r#" {w}date="{}""#, escaped(date));
        }
        out
    }

    /// The empty element `local` of a change, such as the mark of an inserted paragraph.
    pub(super) fn empty(&mut self, names: &Names, local: &str) -> String {
        format!("<{}{local}{}/>", names.prefix, self.attributes(names))
    }

    /// `content` in the element `local` of a change, such as an insertion of runs.
    pub(super) fn wrap(&mut self, names: &Names, local: &str, content: &str) -> String {
        let prefix = &names.prefix;
        format!(
            "<{prefix}{local}{}>{content}</{prefix}{local}>",
            self.attributes(names)
        )
    }

    /// `content` in the element `local` of a change that records only its ID, such as the
    /// change of a table's grid (`CT_Markup`).
    pub(super) fn wrap_with_id(&mut self, names: &Names, local: &str, content: &str) -> String {
        let id = self.id();
        let (prefix, w) = (&names.prefix, &names.attribute);
        format!(
            r#"<{prefix}{local}{} {w}id="{id}">{content}</{prefix}{local}>"#,
            names.declaration
        )
    }

    /// The start and the end of the range of a move of the element `local` (`moveFrom` or
    /// `moveTo`), whose name is `name`.
    pub(super) fn range(&mut self, names: &Names, local: &str, name: &str) -> (String, String) {
        let id = self.next;
        let attributes = self.attributes(names);
        let (prefix, w) = (&names.prefix, &names.attribute);
        let declaration = &names.declaration;
        (
            format!(r#"<{prefix}{local}RangeStart{attributes} {w}name="{name}"/>"#),
            format!(r#"<{prefix}{local}RangeEnd{declaration} {w}id="{id}"/>"#),
        )
    }
}

/// What a piece of a run becomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// It stays.
    Keep,
    /// It is marked deleted.
    Delete,
    /// It takes the properties `w:rPr` of this markup, which records its old ones.
    Format(String),
    /// It takes the action of the piece before it in its run: a mark that holds nothing that
    /// compares, or white space between the run's children.
    Follow,
}

/// One piece of a run that the writer writes again: a child of the run, or a range of the text
/// of its `w:t`, with its action, or new content between its pieces.
#[derive(Clone, Debug)]
pub(super) enum Piece {
    Child {
        node: NodeId,
        range: Option<Range<usize>>,
        action: Action,
    },
    New(String),
}

/// What an edit puts in place of its node.
#[derive(Clone, Debug)]
enum Content {
    Xml(String),
    /// The run, written again as the runs of its pieces.
    Run(Vec<Piece>),
}

/// The edits of one part.
#[derive(Default)]
pub(super) struct Edits {
    replaced: BTreeMap<NodeId, Content>,
    before: BTreeMap<NodeId, String>,
    after: BTreeMap<NodeId, String>,
    first: BTreeMap<NodeId, String>,
    last: BTreeMap<NodeId, String>,
}

/// One edit of [`Edits::write`].
#[derive(Clone, Copy)]
enum Edit {
    Replace(NodeId),
    Before(NodeId),
    After(NodeId),
    First(NodeId),
    Last(NodeId),
}

impl Edits {
    /// Whether the edits change nothing.
    pub(super) fn is_empty(&self) -> bool {
        self.replaced.is_empty()
            && self.before.is_empty()
            && self.after.is_empty()
            && self.first.is_empty()
            && self.last.is_empty()
    }

    /// Puts `markup` in place of the node `node`.
    pub(super) fn replace(&mut self, node: NodeId, markup: String) {
        self.replaced.insert(node, Content::Xml(markup));
    }

    /// Writes the run `run` again as the runs of `pieces`.
    pub(super) fn run(&mut self, run: NodeId, pieces: Vec<Piece>) {
        self.replaced.insert(run, Content::Run(pieces));
    }

    /// Puts `markup` right before the node `node`, after what an earlier edit put there.
    pub(super) fn before(&mut self, node: NodeId, markup: &str) {
        self.before.entry(node).or_default().push_str(markup);
    }

    /// Puts `markup` right after the node `node`, after what an earlier edit put there.
    pub(super) fn after(&mut self, node: NodeId, markup: &str) {
        self.after.entry(node).or_default().push_str(markup);
    }

    /// Puts `markup` first among the content of the element `node`, after its properties and
    /// after what an earlier edit put there.
    pub(super) fn first(&mut self, node: NodeId, markup: &str) {
        self.first.entry(node).or_default().push_str(markup);
    }

    /// Puts `markup` last among the children of the element `node`, after what an earlier edit
    /// put there.
    pub(super) fn last(&mut self, node: NodeId, markup: &str) {
        self.last.entry(node).or_default().push_str(markup);
    }

    /// Takes the edits of `other` too, after those of `self` at the same nodes.
    pub(super) fn merge(&mut self, other: Self) {
        self.replaced.extend(other.replaced);
        for (mine, theirs) in [
            (&mut self.before, other.before),
            (&mut self.after, other.after),
            (&mut self.first, other.first),
            (&mut self.last, other.last),
        ] {
            for (node, markup) in theirs {
                mine.entry(node).or_default().push_str(&markup);
            }
        }
    }

    /// Writes the edits into `part`, which holds the nodes as read, with the marks `marks` for
    /// the changes of the runs that it writes again.
    ///
    /// # Errors
    ///
    /// Returns [`XmlError`] when a node is not where the part read it, or when the new markup
    /// does not read in its place.
    pub(super) fn write(
        mut self,
        part: &mut XmlPart,
        marks: &mut Marks<'_>,
    ) -> Result<(), XmlError> {
        let doc = part.original().clone();
        let mut order: Vec<(Range<usize>, u8, Edit)> = Vec::new();
        let span = |node: NodeId| doc.span(node).unwrap_or(0..0);
        for node in self.replaced.keys().copied() {
            order.push((span(node), 2, Edit::Replace(node)));
        }
        for node in self.before.keys().copied() {
            order.push((span(node), 1, Edit::Before(node)));
        }
        for node in self.after.keys().copied() {
            order.push((span(node), 1, Edit::After(node)));
        }
        for node in self
            .first
            .keys()
            .chain(self.last.keys())
            .copied()
            .collect::<BTreeSet<_>>()
        {
            if self.first.contains_key(&node) {
                order.push((span(node), 0, Edit::First(node)));
            }
            if self.last.contains_key(&node) {
                order.push((span(node), 0, Edit::Last(node)));
            }
        }
        // From the end of the part to its start, and the inner of two nodes at one start first.
        order.sort_by(|(a, x, _), (b, y, _)| {
            (b.start.cmp(&a.start))
                .then(a.end.cmp(&b.end))
                .then(x.cmp(y))
        });
        for (_, _, edit) in order {
            self.write_one(part, &doc, edit, marks)?;
        }
        Ok(())
    }

    fn write_one(
        &mut self,
        part: &mut XmlPart,
        doc: &XmlDoc,
        edit: Edit,
        marks: &mut Marks<'_>,
    ) -> Result<(), XmlError> {
        match edit {
            Edit::Replace(node) => {
                let markup = match self.replaced.remove(&node) {
                    Some(Content::Xml(markup)) => markup,
                    Some(Content::Run(pieces)) => rewritten_run(part, doc, node, &pieces, marks),
                    None => return Ok(()),
                };
                let (parent, index) = place(part, part.key(node))?;
                part.replace_children(parent, index..index + 1, &markup)
                    .map(drop)
            }
            Edit::Before(node) | Edit::After(node) => {
                let map = if matches!(edit, Edit::Before(_)) {
                    &mut self.before
                } else {
                    &mut self.after
                };
                let markup = map.remove(&node).unwrap_or_default();
                let (parent, index) = place(part, part.key(node))?;
                let at = if matches!(edit, Edit::Before(_)) {
                    index
                } else {
                    index + 1
                };
                part.replace_children(parent, at..at, &markup).map(drop)
            }
            Edit::First(node) => {
                let markup = self.first.remove(&node).unwrap_or_default();
                let key = part.key(node);
                let at = content_start(part, key);
                part.replace_children(key, at..at, &markup).map(drop)
            }
            Edit::Last(node) => {
                let markup = self.last.remove(&node).unwrap_or_default();
                let key = part.key(node);
                let at = part.child_count(key);
                part.replace_children(key, at..at, &markup).map(drop)
            }
        }
    }
}

/// The properties of an element that come before its content.
const PROPERTIES: [&str; 8] = [
    "pPr", "rPr", "tcPr", "sdtPr", "sdtEndPr", "trPr", "tblPr", "tblPrEx",
];

/// The place among the children of `node` where its content starts: after its properties.
fn content_start(part: &XmlPart, node: NodeKey) -> usize {
    (part.children(node).enumerate())
        .filter(|&(_, child)| PROPERTIES.iter().any(|local| part.is(child, W_NS, local)))
        .map(|(index, _)| index + 1)
        .last()
        .unwrap_or(0)
}

/// The markup of the run `run` written again as the runs of `pieces`, from the part as the
/// edits inside it left it.
fn rewritten_run(
    part: &XmlPart,
    doc: &XmlDoc,
    run: NodeId,
    pieces: &[Piece],
    marks: &mut Marks<'_>,
) -> String {
    let names = Names::of(doc, run);
    let tags = Tags {
        start: start_tag(part, run).unwrap_or_else(|| format!("<{}r>", names.prefix)),
        properties: (doc.child(run, W_NS, "rPr"))
            .and_then(|rpr| slice(part, rpr))
            .unwrap_or_default(),
        end: format!("</{}r>", names.prefix),
    };
    let mut out = String::new();
    let mut group: Option<(Action, String)> = None;
    for piece in pieces {
        match piece {
            Piece::New(markup) => {
                tags.flush(&mut group, &mut out, &names, marks);
                out.push_str(markup);
            }
            Piece::Child {
                node,
                range,
                action,
            } => {
                let action = match (action, &group) {
                    (Action::Follow, Some((held, _))) => held.clone(),
                    (Action::Follow, None) => Action::Keep,
                    (action, _) => action.clone(),
                };
                if group.as_ref().is_some_and(|(held, _)| *held != action) {
                    tags.flush(&mut group, &mut out, &names, marks);
                }
                let child = piece_markup(part, doc, *node, range.as_ref(), &action);
                group
                    .get_or_insert_with(|| (action, String::new()))
                    .1
                    .push_str(&child);
            }
        }
    }
    tags.flush(&mut group, &mut out, &names, marks);
    out
}

/// The tags and properties of a run that the writer writes again.
struct Tags {
    start: String,
    properties: String,
    end: String,
}

impl Tags {
    /// Puts the run of the pieces of `group` into `out`, in a change when its action marks one.
    fn flush(
        &self,
        group: &mut Option<(Action, String)>,
        out: &mut String,
        names: &Names,
        marks: &mut Marks<'_>,
    ) {
        let Some((action, children)) = group.take() else {
            return;
        };
        let Self {
            start,
            properties,
            end,
        } = self;
        let markup = match &action {
            Action::Keep | Action::Follow => format!("{start}{properties}{children}{end}"),
            Action::Format(new) => format!("{start}{new}{children}{end}"),
            Action::Delete => {
                marks.wrap(names, "del", &format!("{start}{properties}{children}{end}"))
            }
        };
        out.push_str(&markup);
    }
}

/// The markup of the child `node` of a run, or of the range `range` of its text, as a piece
/// with the action `action`: deleted text as `w:delText` and a deleted field instruction as
/// `w:delInstrText`.
fn piece_markup(
    part: &XmlPart,
    doc: &XmlDoc,
    node: NodeId,
    range: Option<&Range<usize>>,
    action: &Action,
) -> String {
    let deleted = *action == Action::Delete;
    if let Some(range) = range {
        return text_piece(part, doc, node, range, deleted);
    }
    let markup = slice(part, node).unwrap_or_default();
    if deleted && doc.is(node, W_NS, "instrText") {
        return renamed(doc, node, &markup, "delInstrText");
    }
    markup
}

/// The markup of the range `range` of the text of the `w:t` element `node`, as `w:delText`
/// when `deleted`: a copy of the element for its whole text.
fn text_piece(
    part: &XmlPart,
    doc: &XmlDoc,
    node: NodeId,
    range: &Range<usize>,
    deleted: bool,
) -> String {
    let text = doc.text_content(node);
    let local = if deleted { "delText" } else { "t" };
    if range.start > 0 || range.end < text.len() {
        let piece = text.get(range.clone()).unwrap_or_default();
        return text_element(&Names::of(doc, node), local, piece);
    }
    let markup = slice(part, node).unwrap_or_default();
    if deleted {
        renamed(doc, node, &markup, local)
    } else {
        markup
    }
}

/// A `w:t` or `w:delText` element of the text `text`, which keeps its spaces.
pub(super) fn text_element(names: &Names, local: &str, text: &str) -> String {
    let prefix = &names.prefix;
    let space = if needs_preserve(text) {
        r#" xml:space="preserve""#
    } else {
        ""
    };
    format!(
        "<{prefix}{local}{space}>{}</{prefix}{local}>",
        escaped(text)
    )
}

/// Whether the text `text` keeps its white space only with `xml:space="preserve"`: when it
/// starts or ends with white space, or holds two white space characters in a row.
pub(super) fn needs_preserve(text: &str) -> bool {
    let mut previous = false;
    for ch in text.chars() {
        let space = ch.is_whitespace();
        if space && previous {
            return true;
        }
        previous = space;
    }
    text.starts_with(char::is_whitespace) || previous
}

/// The elements whose `w:id` the marks of a redline give: the changes, the edges of the ranges
/// of moves, and the bookmarks that copied content brings under new IDs.
const NUMBERED: [&str; 19] = [
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "rPrChange",
    "pPrChange",
    "sectPrChange",
    "tblPrChange",
    "tblPrExChange",
    "tblGridChange",
    "trPrChange",
    "tcPrChange",
    "numberingChange",
    "bookmarkStart",
    "bookmarkEnd",
];

/// The numbering of the IDs that the marks of a redline gave, again in the order of the
/// document, so that its changes count up from its start as a reader meets them. The two edges
/// of a range, which share an ID, keep sharing one.
pub(super) struct Renumber {
    given: Range<u64>,
    next: u64,
    new: BTreeMap<u64, u64>,
}

impl Renumber {
    pub(super) const fn new(given: Range<u64>) -> Self {
        Self {
            next: given.start,
            given,
            new: BTreeMap::new(),
        }
    }

    /// Numbers the given IDs of the part `part` again, from its start to its end.
    ///
    /// # Errors
    ///
    /// Returns [`XmlError`] when the part has no root element.
    pub(super) fn part(&mut self, part: &mut XmlPart) -> Result<(), XmlError> {
        let mut stack = vec![part.root_element()?];
        while let Some(key) = stack.pop() {
            self.element(part, key)?;
            let children: Vec<NodeKey> = part.children(key).collect();
            stack.extend(children.into_iter().rev());
        }
        Ok(())
    }

    fn element(&mut self, part: &mut XmlPart, key: NodeKey) -> Result<(), XmlError> {
        if !NUMBERED.iter().any(|local| part.is(key, W_NS, local)) {
            return Ok(());
        }
        let Some(id) = (part.attribute(key, Some(W_NS), "id"))
            .and_then(|id| id.parse::<u64>().ok())
            .filter(|id| self.given.contains(id))
        else {
            return Ok(());
        };
        let new = *self.new.entry(id).or_insert_with(|| {
            let new = self.next;
            self.next = self.next.saturating_add(1);
            new
        });
        if new == id {
            return Ok(());
        }
        part.set_attribute(key, Some(W_NS), "id", &new.to_string())
    }
}

/// The markup `markup` of the element `node` with the local name of its tags changed to `to`,
/// its prefix and attributes as they are.
pub(super) fn renamed(doc: &XmlDoc, node: NodeId, markup: &str, to: &str) -> String {
    let Some(element) = doc.element(node) else {
        return markup.to_owned();
    };
    let name = f_office_xml::qualified(element.name.prefix, element.name.local);
    let new = f_office_xml::qualified(element.name.prefix, to);
    let mut out = markup.to_owned();
    let close = format!("</{name}>");
    if out.ends_with(&close) {
        out.truncate(out.len() - close.len());
        let _ = write!(out, "</{new}>");
    }
    match out.strip_prefix(&format!("<{name}")) {
        Some(rest) => format!("<{new}{rest}"),
        None => out,
    }
}
