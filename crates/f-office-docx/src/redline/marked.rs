//! The markup of whole content that a redline marks: a paragraph, a row or a table of the
//! revised document copied into the original as inserted or moved in, one of the original
//! marked deleted or moved away, and the runs of the revised document that a change inserts
//! into a paragraph of the original.
//!
//! Runs go into insertions and deletions, with the content controls, smart tags, custom XML
//! and equations among them. A hyperlink and a simple field stay outside the mark with their
//! runs marked inside, since a mark of runs holds neither (ECMA-376 `CT_RunTrackChange`). A
//! paragraph's mark records its change in the properties of the mark (`w:pPr/w:rPr`), a row's
//! in its properties (`w:trPr`). Deleted text becomes `w:delText` and a deleted field
//! instruction `w:delInstrText`; text moved away stays `w:t`. An element of a run that stands
//! in its paragraph without a run comes in a run of its own.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use f_office_xml::{Document as XmlDoc, NodeId, XmlPart, qualified};

use super::markup::{Names, slice, start_tag};
use super::story::{Atom, Token};
use super::text;
use super::write::Changes;
use crate::ns::W;
use crate::transaction::lower::revisions::renamed;

/// The containers of runs that a mark does not hold: their runs are marked inside them.
const OUTSIDE: [&str; 2] = ["hyperlink", "fldSimple"];

/// The elements of WordprocessingML that stand in a paragraph's content: the others are the
/// content of a run.
const PARAGRAPH_CONTENT: [&str; 31] = [
    "pPr",
    "r",
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "hyperlink",
    "fldSimple",
    "sdt",
    "smartTag",
    "customXml",
    "dir",
    "bdo",
    "subDoc",
    "bookmarkStart",
    "bookmarkEnd",
    "commentRangeStart",
    "commentRangeEnd",
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "customXmlInsRangeStart",
    "customXmlInsRangeEnd",
    "customXmlDelRangeStart",
    "customXmlDelRangeEnd",
    "customXmlMoveFromRangeStart",
    "customXmlMoveFromRangeEnd",
    "proofErr",
    "permStart",
    "permEnd",
];

/// The elements of a paragraph that hold no content: marks of places, which stand inside a
/// mark when it is open and outside it else.
const PLACES: [&str; 13] = [
    "bookmarkStart",
    "bookmarkEnd",
    "commentRangeStart",
    "commentRangeEnd",
    "moveFromRangeStart",
    "moveFromRangeEnd",
    "moveToRangeStart",
    "moveToRangeEnd",
    "customXmlInsRangeStart",
    "customXmlInsRangeEnd",
    "proofErr",
    "permStart",
    "permEnd",
];

/// The kind of a mark of whole content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Inserted,
    Deleted,
    /// Moved in, as the move of this number.
    MovedIn(u64),
    /// Moved away, as the move of this number.
    MovedAway(u64),
}

impl Mark {
    /// The element of the mark of runs.
    pub(super) const fn local(self) -> &'static str {
        match self {
            Self::Inserted => "ins",
            Self::Deleted => "del",
            Self::MovedIn(_) => "moveTo",
            Self::MovedAway(_) => "moveFrom",
        }
    }

    /// The number of the move, when the mark is one.
    const fn number(self) -> Option<u64> {
        match self {
            Self::MovedIn(number) | Self::MovedAway(number) => Some(number),
            Self::Inserted | Self::Deleted => None,
        }
    }

    const fn deletes(self) -> bool {
        matches!(self, Self::Deleted)
    }
}

/// The start tag and the end tag of the element `node` of `part`, an empty element's tag
/// written as a start tag.
pub(super) fn tags(part: &XmlPart, node: NodeId) -> (String, String) {
    let doc = part.original();
    let name = doc.element(node).map_or_else(String::new, |element| {
        qualified(element.name.prefix, element.name.local)
    });
    let close = format!("</{name}>");
    if let Some(open) = start_tag(part, node) {
        return (open, close);
    }
    let whole = slice(part, node).unwrap_or_default();
    let open = whole.trim_end().strip_suffix("/>").map_or_else(
        || format!("<{name}>"),
        |head| format!("{}>", head.trim_end()),
    );
    (open, close)
}

/// The start tag `open` with the declarations `declarations` (each after a space) before its
/// end, but those of the prefixes that `doc`'s element `node` declares itself.
pub(super) fn declared(
    doc: &XmlDoc,
    node: NodeId,
    open: &str,
    declarations: &[(String, String)],
) -> String {
    let own: Vec<&str> = doc.element(node).map_or_else(Vec::new, |element| {
        (element.attributes.into_iter())
            .filter_map(
                |attribute| match (attribute.name.prefix, attribute.name.local) {
                    (Some("xmlns"), prefix) => Some(prefix),
                    (None, "xmlns") => Some(""),
                    _ => None,
                },
            )
            .collect()
    });
    let added: String = (declarations.iter())
        .filter(|(prefix, _)| !own.contains(&prefix.as_str()))
        .map(declaration)
        .collect();
    match open.strip_suffix('>') {
        Some(head) if !added.is_empty() => format!("{head}{added}>"),
        _ => open.to_owned(),
    }
}

/// The declaration of the namespace `uri` with the prefix `prefix`, after a space.
pub(super) fn declaration((prefix, uri): &(String, String)) -> String {
    let colon = if prefix.is_empty() { "" } else { ":" };
    format!(r#" xmlns{colon}{prefix}="{}""#, f_office_xml::escaped(uri))
}

/// What marks whole content: the part that holds it, the names of new markup in the original,
/// the marks of the changes, the declarations that markup copied from the revised document
/// needs in the original, and the markup that takes the place of a node of the original.
pub(super) struct Marker<'a, 'm, 't> {
    pub(super) part: &'a XmlPart,
    pub(super) names: &'a Names,
    pub(super) marks: &'m mut Changes<'t>,
    pub(super) declarations: &'a [(String, String)],
    pub(super) subs: Option<&'m mut HashMap<NodeId, String>>,
}

impl<'a> Marker<'a, '_, '_> {
    fn doc(&self) -> &'a XmlDoc {
        self.part.original()
    }

    fn is(&self, node: NodeId, local: &str) -> bool {
        self.part.original().is(node, W, local)
    }

    /// The markup of the node `node`: its substitute, or a copy.
    pub(super) fn copy(&mut self, node: NodeId) -> String {
        (self.subs.as_mut().and_then(|subs| subs.remove(&node)))
            .unwrap_or_else(|| slice(self.part, node).unwrap_or_default())
    }

    /// The start tag of the element `node` with the declarations of copied markup.
    fn open(&self, node: NodeId) -> String {
        let (open, _) = tags(self.part, node);
        declared(self.doc(), node, &open, self.declarations)
    }

    fn close(&self, node: NodeId) -> String {
        tags(self.part, node).1
    }

    /// `content` in a mark of `mark`, which carries the declarations of copied markup.
    fn wrap(&mut self, mark: Mark, content: &str) -> String {
        let declaration: String = (self.declarations.iter())
            .filter(|(prefix, _)| self.names.declaration.is_empty() || prefix != "w")
            .map(declaration)
            .collect();
        let names = Names {
            prefix: self.names.prefix.clone(),
            attribute: self.names.attribute.clone(),
            declaration: format!("{}{declaration}", self.names.declaration),
        };
        self.marks.wrap(&names, mark.local(), content)
    }

    /// The paragraph `node` marked as `mark`, with the mark of its paragraph mark unless
    /// `keep_mark`, and with the properties `properties` in place of its own when given.
    pub(super) fn paragraph(
        &mut self,
        node: NodeId,
        mark: Mark,
        keep_mark: bool,
        properties: Option<String>,
    ) -> String {
        let doc = self.doc();
        let ppr = doc.child(node, W, "pPr");
        let mut out = self.open(node);
        let own = match (properties, keep_mark) {
            (Some(given), _) => given,
            (None, true) => ppr.map_or_default(|ppr| self.copy(ppr)),
            (None, false) => {
                let change = self.marks.empty(self.names, mark.local());
                self.with_mark(ppr, &change)
            }
        };
        out.push_str(&own);
        let range = mark.number().map(|number| {
            self.marks
                .range(self.names, mark.local(), &format!("move{number}"))
        });
        if let Some((start, _)) = &range {
            out.push_str(start);
        }
        let children: Vec<NodeId> = (doc.children(node).iter().copied())
            .filter(|&child| Some(child) != ppr)
            .collect();
        out.push_str(&self.content(&children, mark));
        if let Some((_, end)) = &range {
            out.push_str(end);
        }
        out.push_str(&self.close(node));
        out
    }

    /// The properties `ppr` of a paragraph, or new ones, with the change `change` of its
    /// paragraph mark first in the properties of the mark.
    pub(super) fn with_mark(&mut self, ppr: Option<NodeId>, change: &str) -> String {
        let w = self.names.prefix.clone();
        let Some(ppr) = ppr else {
            return format!("<{w}pPr><{w}rPr>{change}</{w}rPr></{w}pPr>");
        };
        let doc = self.doc();
        let rpr = doc.child(ppr, W, "rPr");
        let later = (doc.children(ppr).iter())
            .position(|&child| self.is(child, "sectPr") || self.is(child, "pPrChange"));
        let mut out = self.open(ppr);
        for (index, &child) in doc.children(ppr).iter().enumerate() {
            if rpr.is_none() && Some(index) == later {
                out.push_str(&self.mark_properties(None, change));
            }
            if Some(child) == rpr {
                out.push_str(&self.mark_properties(rpr, change));
            } else {
                out.push_str(&self.copy(child));
            }
        }
        if rpr.is_none() && later.is_none() {
            out.push_str(&self.mark_properties(None, change));
        }
        out.push_str(&self.close(ppr));
        out
    }

    /// The properties `rpr` of a paragraph mark, or new ones, with the change `change` of the
    /// mark first.
    pub(super) fn mark_properties(&mut self, rpr: Option<NodeId>, change: &str) -> String {
        let Some(rpr) = rpr else {
            let w = &self.names.prefix;
            return format!("<{w}rPr>{change}</{w}rPr>");
        };
        let inner: String = (self.doc().children(rpr).iter())
            .map(|&each| self.copy(each))
            .collect();
        format!("{}{change}{inner}{}", self.open(rpr), self.close(rpr))
    }

    /// The content `children` of a paragraph or of a hyperlink or a simple field, marked as
    /// `mark`: each run of runs and of the containers among them in one mark.
    fn content(&mut self, children: &[NodeId], mark: Mark) -> String {
        let mut out = String::new();
        let mut held = String::new();
        for &child in children {
            let doc = self.doc();
            if doc.element(child).is_none() || PLACES.iter().any(|local| self.is(child, local)) {
                let markup = self.copy(child);
                if held.is_empty() {
                    out.push_str(&markup);
                } else {
                    held.push_str(&markup);
                }
            } else if OUTSIDE.iter().any(|local| self.is(child, local)) {
                self.flush(&mut held, &mut out, mark);
                let inner: Vec<NodeId> = doc.children(child).to_vec();
                let marked = self.content(&inner, mark);
                let _ = write!(out, "{}{marked}{}", self.open(child), self.close(child));
            } else {
                held.push_str(&self.held(child, mark));
            }
        }
        self.flush(&mut held, &mut out, mark);
        out
    }

    /// Puts `held` into `out` in a mark of `mark`.
    fn flush(&mut self, held: &mut String, out: &mut String, mark: Mark) {
        if !held.is_empty() {
            let wrapped = self.wrap(mark, held);
            out.push_str(&wrapped);
            held.clear();
        }
    }

    /// The markup of the element `node` of a paragraph's content inside a mark of `mark`: in a
    /// run of its own when it is the content of a run, and with its text deleted in a
    /// deletion.
    fn held(&mut self, node: NodeId, mark: Mark) -> String {
        let markup = if mark.deletes() {
            self.deleted(node)
        } else {
            self.copy(node)
        };
        in_run(self.doc(), node, self.names, &markup)
    }

    /// The markup of the node `node` with each text below it as `w:delText` and each field
    /// instruction as `w:delInstrText`.
    fn deleted(&mut self, node: NodeId) -> String {
        let doc = self.doc();
        if doc.is(node, W, "t") {
            return renamed(self.part, self.part.key(node), "t", "delText");
        }
        if doc.is(node, W, "instrText") {
            return renamed(self.part, self.part.key(node), "instrText", "delInstrText");
        }
        let holds = doc.child_elements(node).next().is_some();
        if !holds || !holds_text(doc, node) {
            return self.copy(node);
        }
        let mut out = self.open(node);
        for &child in doc.children(node) {
            out.push_str(&self.deleted(child));
        }
        out.push_str(&self.close(node));
        out
    }

    /// The row `row` marked as `mark` in its properties, with the content of each of its cells'
    /// paragraphs marked too.
    pub(super) fn row(&mut self, row: NodeId, mark: Mark) -> String {
        let doc = self.doc();
        let change = self.marks.empty(self.names, mark.local());
        let w = self.names.prefix.clone();
        let trpr = doc.child(row, W, "trPr");
        let mut out = self.open(row);
        let mut marked = false;
        for &child in doc.children(row) {
            let content = doc.element(child).is_some()
                && !self.is(child, "tblPrEx")
                && !self.is(child, "trPr");
            if !marked && content && trpr.is_none() {
                let _ = write!(out, "<{w}trPr>{change}</{w}trPr>");
                marked = true;
            }
            if Some(child) == trpr {
                out.push_str(&self.row_properties(child, &change));
                marked = true;
            } else if self.is(child, "tc") {
                out.push_str(&self.blocks_in(child, mark));
            } else {
                out.push_str(&self.copy(child));
            }
        }
        out.push_str(&self.close(row));
        out
    }

    /// The properties `trpr` of a row with the change `change` after its own properties, before
    /// an earlier change of them.
    fn row_properties(&mut self, trpr: NodeId, change: &str) -> String {
        let doc = self.doc();
        let at = (doc.children(trpr).iter())
            .position(|&child| self.is(child, "trPrChange"))
            .unwrap_or(doc.children(trpr).len());
        let mut out = self.open(trpr);
        for (index, &child) in doc.children(trpr).iter().enumerate() {
            if index == at {
                out.push_str(change);
            }
            out.push_str(&self.copy(child));
        }
        if at == doc.children(trpr).len() {
            out.push_str(change);
        }
        out.push_str(&self.close(trpr));
        out
    }

    /// The container of blocks `node`, a cell or the content of a content control, with the
    /// content of its paragraphs and the rows of its tables marked as `mark`.
    fn blocks_in(&mut self, node: NodeId, mark: Mark) -> String {
        let doc = self.doc();
        let mut out = self.open(node);
        for &child in doc.children(node) {
            if self.is(child, "p") {
                out.push_str(&self.paragraph(child, mark, true, None));
            } else if self.is(child, "tbl") {
                out.push_str(&self.table(child, mark));
            } else if self.is(child, "sdt")
                || self.is(child, "customXml")
                || self.is(child, "sdtContent")
            {
                out.push_str(&self.blocks_in(child, mark));
            } else {
                out.push_str(&self.copy(child));
            }
        }
        out.push_str(&self.close(node));
        out
    }

    /// The table `table` with each of its rows marked as `mark`.
    pub(super) fn table(&mut self, table: NodeId, mark: Mark) -> String {
        let doc = self.doc();
        let mut out = self.open(table);
        for &child in doc.children(table) {
            if self.is(child, "tr") {
                out.push_str(&self.row(child, mark));
            } else {
                out.push_str(&self.copy(child));
            }
        }
        out.push_str(&self.close(table));
        out
    }

    /// The block `node`, a paragraph or a table, marked as `mark`.
    pub(super) fn block(&mut self, node: NodeId, mark: Mark) -> String {
        if self.is(node, "tbl") {
            self.table(node, mark)
        } else {
            self.paragraph(node, mark, false, None)
        }
    }

    /// The runs of the tokens `tokens` of a paragraph of the part, as content that a change
    /// inserts or moves in as `mark`: the text of each, in a copy of its run, and each
    /// container whose start and end the tokens hold around its runs.
    pub(super) fn runs(&mut self, tokens: &[&Token], mark: Mark) -> String {
        let atoms: Vec<&Atom> = tokens.iter().flat_map(|token| &token.atoms).collect();
        let mut copy = RunsCopy::default();
        for (index, atom) in atoms.iter().enumerate() {
            match atom {
                Atom::Text { run, node, range } => copy.text(self, *run, *node, range),
                Atom::Element {
                    run: Some(run),
                    node,
                } => {
                    let piece = self.copy(*node);
                    copy.piece(self, *run, &piece);
                }
                Atom::Element { run: None, node } => {
                    copy.end_run(self);
                    let markup = self.held(*node, mark);
                    copy.held.push_str(&markup);
                }
                Atom::Start { container, .. } => {
                    let later = atoms.get(index + 1..).unwrap_or_default();
                    let closes = later.iter().any(|atom| {
                        matches!(atom, Atom::End { container: other, .. } if other == container)
                    });
                    if closes {
                        copy.start(self, *container, mark);
                    }
                }
                Atom::End { container, .. } => copy.end(self, *container, mark),
            }
        }
        copy.end_run(self);
        let mut out = std::mem::take(&mut copy.out);
        self.flush(&mut copy.held, &mut out, mark);
        out
    }

    /// The markup of the range `range` of the text of the `w:t` element `node` as the layout
    /// reads it: a copy of the element for its whole text, and else the piece as the engine
    /// writes it ([`text::piece`]).
    fn text_piece(&mut self, node: NodeId, range: &Range<usize>) -> String {
        let elem = text::read(self.part, node);
        if range.start == 0 && range.end >= elem.text.len() {
            return self.copy(node);
        }
        text::piece(Names::of(self.doc(), node).w(), "t", &elem, range.clone())
    }

    /// The start of a copy of the container `node`: its start tag and its properties, and for a
    /// content control the start of its content.
    fn shell_start(&mut self, node: NodeId) -> String {
        let doc = self.doc();
        let mut out = self.open(node);
        if self.is(node, "sdt") {
            for &child in doc.children(node) {
                if self.is(child, "sdtPr") || self.is(child, "sdtEndPr") {
                    out.push_str(&self.copy(child));
                }
            }
            if let Some(content) = doc.child(node, W, "sdtContent") {
                out.push_str(&tags(self.part, content).0);
            }
        }
        out
    }

    /// The end of a copy of the container `node`.
    fn shell_end(&self, node: NodeId) -> String {
        let doc = self.doc();
        let mut out = String::new();
        if self.is(node, "sdt")
            && let Some(content) = doc.child(node, W, "sdtContent")
        {
            out.push_str(&self.close(content));
        }
        out.push_str(&self.close(node));
        out
    }
}

/// `markup`, the markup of the element `node` of `doc` in a paragraph's content, in a run of
/// its own when it is the content of a run, with the names `names`.
pub(super) fn in_run(doc: &XmlDoc, node: NodeId, names: &Names, markup: &str) -> String {
    let bare = (doc.element(node))
        .and_then(|element| element.name.namespace)
        .is_some_and(|namespace| doc.namespace_uri(namespace) == W)
        && !PARAGRAPH_CONTENT.iter().any(|local| doc.is(node, W, local));
    if bare {
        let w = &names.prefix;
        return format!("<{w}r>{markup}</{w}r>");
    }
    markup.to_owned()
}

/// Whether text or a field instruction lies below `node` of `doc`.
fn holds_text(doc: &XmlDoc, node: NodeId) -> bool {
    doc.child_elements(node).any(|child| {
        doc.is(child, W, "t") || doc.is(child, W, "instrText") || holds_text(doc, child)
    })
}

/// The copy of the runs of inserted tokens as [`Marker::runs`] writes it.
#[derive(Default)]
struct RunsCopy {
    /// The markup outside the marks.
    out: String,
    /// The markup of the open mark.
    held: String,
    /// The run being copied, with its pieces.
    run: Option<(NodeId, String)>,
    /// The text of a `w:t` element not yet put into its run: the run, the element and range.
    text: Option<(NodeId, NodeId, Range<usize>)>,
    /// The open copies of containers, each outside the marks or not.
    open: Vec<(NodeId, bool)>,
    /// The number of open copies of containers inside the mark.
    inside: usize,
}

impl RunsCopy {
    /// Adds the range `range` of the text of the `w:t` element `node` of the run `run`.
    fn text(
        &mut self,
        marker: &mut Marker<'_, '_, '_>,
        run: NodeId,
        node: NodeId,
        range: &Range<usize>,
    ) {
        if let Some((_, held, held_range)) = &mut self.text
            && *held == node
            && held_range.end == range.start
        {
            held_range.end = range.end;
            return;
        }
        self.put_text(marker);
        self.text = Some((run, node, range.clone()));
    }

    /// Puts the pending text into its run.
    fn put_text(&mut self, marker: &mut Marker<'_, '_, '_>) {
        if let Some((run, node, range)) = self.text.take() {
            let piece = marker.text_piece(node, &range);
            self.add(marker, run, &piece);
        }
    }

    /// Adds `piece`, a child of the run `run`, after the pending text.
    fn piece(&mut self, marker: &mut Marker<'_, '_, '_>, run: NodeId, piece: &str) {
        self.put_text(marker);
        self.add(marker, run, piece);
    }

    /// Adds `piece` to the copy of the run `run`, after ending the copy of another run.
    fn add(&mut self, marker: &mut Marker<'_, '_, '_>, run: NodeId, piece: &str) {
        if self.run.as_ref().is_some_and(|(held, _)| *held != run) {
            self.close_run(marker);
        }
        self.run
            .get_or_insert_with(|| (run, String::new()))
            .1
            .push_str(piece);
    }

    /// Ends the copy of the run: its start tag and properties around its pieces.
    fn close_run(&mut self, marker: &mut Marker<'_, '_, '_>) {
        if let Some((run, pieces)) = self.run.take() {
            let rpr = (marker.doc().child(run, W, "rPr")).map_or_default(|rpr| marker.copy(rpr));
            let _ = write!(
                self.held,
                "{}{rpr}{pieces}{}",
                marker.open(run),
                marker.close(run)
            );
        }
    }

    /// Ends the copy of the run with its pending text.
    fn end_run(&mut self, marker: &mut Marker<'_, '_, '_>) {
        self.put_text(marker);
        self.close_run(marker);
    }

    /// Opens a copy of the container `container`: outside the mark when it is a hyperlink or a
    /// simple field that no other open copy holds.
    fn start(&mut self, marker: &mut Marker<'_, '_, '_>, container: NodeId, mark: Mark) {
        self.end_run(marker);
        let doc = marker.doc();
        let outside = self.inside == 0 && OUTSIDE.iter().any(|local| doc.is(container, W, local));
        let shell = marker.shell_start(container);
        if outside {
            marker.flush(&mut self.held, &mut self.out, mark);
            self.out.push_str(&shell);
        } else {
            self.held.push_str(&shell);
            self.inside += 1;
        }
        self.open.push((container, outside));
    }

    /// Closes the copy of the container `container`, when it is the last one open.
    fn end(&mut self, marker: &mut Marker<'_, '_, '_>, container: NodeId, mark: Mark) {
        self.end_run(marker);
        if self.open.last().is_none_or(|(open, _)| *open != container) {
            return;
        }
        let Some((node, outside)) = self.open.pop() else {
            return;
        };
        let shell = marker.shell_end(node);
        if outside {
            marker.flush(&mut self.held, &mut self.out, mark);
            self.out.push_str(&shell);
        } else {
            self.held.push_str(&shell);
            self.inside = self.inside.saturating_sub(1);
        }
    }
}
