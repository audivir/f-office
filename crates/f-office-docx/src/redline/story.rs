//! The typed view of a story that the redline compares (**Story tree**): the blocks of a
//! story's container, each paragraph as its tokens and each table as its rows and cells, read
//! from the XML of the part with the node of each piece, and the text of each `w:t` as the
//! layout reads it ([`super::text::read`]).
//!
//! A paragraph's tokens are its words, its runs of white space, its marks of punctuation, each
//! CJK character, the elements of its runs that stand for something other than text (a tab, a
//! break, a field's characters and instruction, a picture, a note's reference), its equations,
//! and the edges of its content controls, hyperlinks and simple fields. A token keeps the pieces
//! of the part that hold it (its **atoms**): a range of the text of a `w:t`, an element of a run,
//! an element of the paragraph, or the edge of a container. A word may lie in several runs; no
//! token crosses an edge of a container.

use std::ops::Range;

use f_office_xml::{Document as XmlDoc, NodeId, XmlPart};

use super::import::RELATIONSHIP_ATTRIBUTES;
use super::text;
use crate::body::{BodyWrapper, RunWrapper, is_run_text};
use crate::ns::W;

/// The containers of runs whose edges are tokens: a content control, a hyperlink and a simple
/// field. The text inside a hyperlink or a simple field compares with its target or its
/// instruction, so that text that gains or loses a link changes.
const EDGED: [&str; 3] = ["sdt", "hyperlink", "fldSimple"];

/// The containers of runs beside the run wrappers of the body reader ([`RunWrapper`]) that the
/// story tree reads through without edges: a bidirectional embedding and override, whose runs
/// belong to the paragraph.
const BIDIRECTIONAL: [&str; 2] = ["dir", "bdo"];

/// The elements of a paragraph or a run that hold nothing that compares: properties, marks of
/// places and of proofing, and the cache of a page break.
const MARKERS: [&str; 16] = [
    "pPr",
    "rPr",
    "sdtPr",
    "sdtEndPr",
    "smartTagPr",
    "customXmlPr",
    "bookmarkStart",
    "bookmarkEnd",
    "proofErr",
    "permStart",
    "permEnd",
    "lastRenderedPageBreak",
    "commentRangeStart",
    "commentRangeEnd",
    "moveFromRangeEnd",
    "moveToRangeEnd",
];

/// The run properties that change nothing that the reader sees, which a comparison of formats
/// leaves out: the language of the text for proofing and the switch that turns proofing off.
const UNSEEN_RUN_PROPERTIES: [&str; 2] = ["lang", "noProof"];

/// The most characters of a clause's label that is a piece of text that ends with a bracket,
/// such as `(viii)`.
const MAX_LABEL: usize = 6;

/// The paragraph properties that the paragraph's own comparison leaves out: the properties of
/// its mark, its section, and an earlier change.
pub(super) const OTHER_PARAGRAPH_PROPERTIES: [&str; 3] = ["rPr", "sectPr", "pPrChange"];

/// What a token is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Letters and digits.
    Word,
    /// White space.
    Space,
    /// One mark of punctuation or symbol, or one CJK character.
    Mark,
    /// An element that stands for something other than text.
    Anchor,
    /// The start of a container of runs.
    Start,
    /// The end of a container of runs.
    End,
}

impl Kind {
    /// Whether a token of this kind holds text.
    pub(super) const fn is_text(self) -> bool {
        matches!(self, Self::Word | Self::Space | Self::Mark)
    }

    /// Whether a token of this kind divides the text of its paragraph: an element or an edge.
    pub(super) const fn divides(self) -> bool {
        matches!(self, Self::Anchor | Self::Start | Self::End)
    }
}

/// A piece of the part that holds a token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Atom {
    /// The bytes `range` of the text of the `w:t` element `node` of the run `run`, as the
    /// layout reads it ([`text::read`]).
    Text {
        run: NodeId,
        node: NodeId,
        range: Range<usize>,
    },
    /// The element `node`: of the run `run`, or of the paragraph or one of its containers when
    /// it stands in no run.
    Element { run: Option<NodeId>, node: NodeId },
    /// The start of the container `container`, whose content `content` holds its runs.
    Start { container: NodeId, content: NodeId },
    /// The end of the container `container`, whose content `content` holds its runs.
    End { container: NodeId, content: NodeId },
}

/// The format of a part of a token: its length in bytes and its run's properties, as they
/// compare, and the run.
#[derive(Clone, Debug)]
pub(super) struct Format {
    pub(super) len: usize,
    pub(super) properties: String,
    pub(super) run: NodeId,
}

/// One token of a paragraph.
#[derive(Clone, Debug)]
pub(super) struct Token {
    pub(super) kind: Kind,
    /// What compares: the text, with the target of each hyperlink and the instruction of each
    /// simple field that holds it, or the element as it compares.
    pub(super) key: String,
    /// The text that the token shows, empty for an element.
    pub(super) text: String,
    /// The formats of its parts, in order, each part with other properties than the one before.
    pub(super) formats: Vec<Format>,
    pub(super) atoms: Vec<Atom>,
}

impl Token {
    /// Whether the token's parts have the formats of `other`'s parts.
    pub(super) fn formatted_as(&self, other: &Self) -> bool {
        self.formats.len() == other.formats.len()
            && (self.formats.iter().zip(&other.formats))
                .all(|(one, two)| one.len == two.len && one.properties == two.properties)
    }

    /// The container whose edge the token is.
    pub(super) fn container(&self) -> Option<NodeId> {
        match self.atoms.first() {
            Some(Atom::Start { container, .. } | Atom::End { container, .. }) => Some(*container),
            _ => None,
        }
    }

    /// The text boxes that the token's element holds, in document order.
    pub(super) fn boxes(&self, doc: &XmlDoc) -> Vec<NodeId> {
        let mut out = Vec::new();
        for atom in &self.atoms {
            if let Atom::Element { node, .. } = atom {
                collect(doc, *node, "txbxContent", &mut out);
            }
        }
        out
    }

    /// The kind and the ID of the note that the token names, when it is a note's reference.
    pub(super) fn note(&self, doc: &XmlDoc) -> Option<(bool, String)> {
        let Some(Atom::Element { node, .. }) = self.atoms.first() else {
            return None;
        };
        note_reference(doc, *node)
    }
}

/// The kind of the note that the element `node` refers to, true for an endnote, and the note's
/// ID; none for an element that is no note's reference.
pub(super) fn note_reference(doc: &XmlDoc, node: NodeId) -> Option<(bool, String)> {
    let endnote = doc.is(node, W, "endnoteReference");
    if !endnote && !doc.is(node, W, "footnoteReference") {
        return None;
    }
    let id = doc.attribute(node, Some(W), "id")?;
    Some((endnote, id.to_owned()))
}

/// One paragraph of a story.
#[derive(Clone, Debug)]
pub(super) struct Paragraph {
    pub(super) node: NodeId,
    /// Its own properties as they compare, without those of its mark and its section.
    pub(super) properties: String,
    /// Its style, and its list and level, which pair paragraphs.
    pub(super) style: Option<String>,
    pub(super) list: Option<(String, String)>,
    pub(super) tokens: Vec<Token>,
    /// The text of its tokens, an element as the object replacement character.
    pub(super) text: String,
}

impl Paragraph {
    /// The words of its text, which measure how alike two paragraphs are.
    pub(super) fn words(&self) -> impl Iterator<Item = &str> {
        (self.tokens.iter())
            .filter(|token| token.kind == Kind::Word)
            .map(|token| token.text.as_str())
    }

    /// The label of its clause: its first piece of text when it holds a digit, such as `4.2`
    /// or `12(b)`, or when it is a short piece that ends with a bracket, such as `(a)` or
    /// `iv)`; or its first two pieces when the second holds a digit, such as `Section 4`;
    /// else none. A piece is a run of words and marks between white space, and the pieces end
    /// at the first element, such as a tab.
    pub(super) fn label(&self) -> Option<String> {
        let mut pieces = self.pieces();
        let first = pieces.next()?;
        let numbered = |piece: &str| piece.chars().any(|ch| ch.is_ascii_digit());
        let bracketed = first.ends_with(')') && first.chars().count() <= MAX_LABEL;
        if numbered(&first) || bracketed {
            return Some(first);
        }
        let second = pieces.next()?;
        numbered(&second).then(|| format!("{first} {second}"))
    }

    /// The pieces of its text before its first element: the runs of its words and marks
    /// between white space, after the edges of the containers that it starts with.
    fn pieces(&self) -> impl Iterator<Item = String> + '_ {
        let mut tokens = (self.tokens.iter())
            .skip_while(|token| matches!(token.kind, Kind::Space | Kind::Start | Kind::End))
            .peekable();
        std::iter::from_fn(move || {
            let mut piece = String::new();
            while let Some(token) =
                tokens.next_if(|token| matches!(token.kind, Kind::Word | Kind::Mark))
            {
                piece.push_str(&token.text);
            }
            while tokens.next_if(|token| token.kind == Kind::Space).is_some() {}
            (!piece.is_empty()).then_some(piece)
        })
    }
}

/// One table of a story.
#[derive(Clone, Debug)]
pub(super) struct Table {
    pub(super) node: NodeId,
    pub(super) rows: Vec<Row>,
}

/// One row of a table.
#[derive(Clone, Debug)]
pub(super) struct Row {
    pub(super) node: NodeId,
    pub(super) cells: Vec<Cell>,
}

/// One cell of a row, with the blocks of its content.
#[derive(Clone, Debug)]
pub(super) struct Cell {
    pub(super) node: NodeId,
    pub(super) blocks: Vec<Block>,
}

/// One block of a story: a paragraph or a table.
#[derive(Clone, Debug)]
pub(super) enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

impl Block {
    /// The element of the block.
    pub(super) const fn node(&self) -> NodeId {
        match self {
            Self::Paragraph(paragraph) => paragraph.node,
            Self::Table(table) => table.node,
        }
    }

    /// What compares for the alignment of blocks: the text of a paragraph, or of each cell of
    /// a table.
    pub(super) fn key(&self) -> String {
        match self {
            Self::Paragraph(paragraph) => format!("p\u{1}{}", paragraph.text),
            Self::Table(table) => {
                let mut out = String::from("t\u{1}");
                for row in &table.rows {
                    out.push_str(&row.key());
                    out.push('\u{2}');
                }
                out
            }
        }
    }
}

impl Row {
    /// What compares for the alignment of rows: the text of each cell.
    pub(super) fn key(&self) -> String {
        let mut out = String::new();
        for cell in &self.cells {
            for block in &cell.blocks {
                out.push_str(&block.key());
            }
            out.push('\u{3}');
        }
        out
    }

    /// The words of the text of its cells.
    pub(super) fn words(&self) -> Vec<String> {
        let mut out = Vec::new();
        for cell in &self.cells {
            for block in &cell.blocks {
                block_words(block, &mut out);
            }
        }
        out
    }
}

/// Pushes the words of the block `block` to `out`.
pub(super) fn block_words(block: &Block, out: &mut Vec<String>) {
    match block {
        Block::Paragraph(paragraph) => out.extend(paragraph.words().map(str::to_owned)),
        Block::Table(table) => {
            for row in &table.rows {
                out.extend(row.words());
            }
        }
    }
}

/// The part that a story lies in, as the story tree reads it: the part as read and the targets
/// of its hyperlinks' relationships.
pub(super) struct Source<'a> {
    pub(super) part: &'a XmlPart,
    /// The target of each relationship of the part, by its ID.
    pub(super) targets: &'a dyn Fn(&str) -> Option<String>,
}

impl<'a> Source<'a> {
    /// The tree of the part as read.
    pub(super) fn doc(&self) -> &'a XmlDoc {
        self.part.original()
    }

    /// The blocks of the container `container`: its paragraphs and tables, and those of the
    /// content of its block-level content controls and of its custom XML, which the body
    /// reader unwraps ([`BodyWrapper`]).
    pub(super) fn blocks(&self, container: NodeId) -> Vec<Block> {
        let mut out = Vec::new();
        self.push_blocks(container, &mut out);
        out
    }

    fn push_blocks(&self, container: NodeId, out: &mut Vec<Block>) {
        for child in self.doc().child_elements(container) {
            if self.doc().is(child, W, "p") {
                out.push(Block::Paragraph(self.paragraph(child)));
            } else if self.doc().is(child, W, "tbl") {
                out.push(Block::Table(self.table(child)));
            } else {
                match BodyWrapper::of(self.doc(), child) {
                    Some(BodyWrapper::Sdt) => {
                        if let Some(content) = self.doc().child(child, W, "sdtContent") {
                            self.push_blocks(content, out);
                        }
                    }
                    Some(BodyWrapper::CustomXml) => self.push_blocks(child, out),
                    Some(BodyWrapper::AlternateContent) | None => {}
                }
            }
        }
    }

    fn table(&self, node: NodeId) -> Table {
        let rows = (self.doc().child_elements(node))
            .filter(|&row| self.doc().is(row, W, "tr"))
            .map(|row| Row {
                node: row,
                cells: (self.doc().child_elements(row))
                    .filter(|&cell| self.doc().is(cell, W, "tc"))
                    .map(|cell| Cell {
                        node: cell,
                        blocks: self.blocks(cell),
                    })
                    .collect(),
            })
            .collect();
        Table { node, rows }
    }

    /// The paragraph `node`.
    pub(super) fn paragraph(&self, node: NodeId) -> Paragraph {
        let properties = self.doc().child(node, W, "pPr");
        let mut reader = Reader {
            source: self,
            tokens: Vec::new(),
            open: false,
            keys: String::new(),
        };
        reader.content(node, None);
        let tokens = reader.tokens;
        let text = tokens.iter().map(shown).collect();
        Paragraph {
            node,
            properties: properties
                .map_or_default(|ppr| canonical(self.doc(), ppr, &OTHER_PARAGRAPH_PROPERTIES)),
            style: properties.and_then(|ppr| self.value(ppr, &["pStyle"])),
            list: properties.and_then(|ppr| {
                Some((
                    self.value(ppr, &["numPr", "numId"])?,
                    self.value(ppr, &["numPr", "ilvl"]).unwrap_or_default(),
                ))
            }),
            tokens,
            text,
        }
    }

    /// The `w:val` of the element at the path `path` of `w:` children below `node`.
    fn value(&self, node: NodeId, path: &[&str]) -> Option<String> {
        let mut at = node;
        for local in path {
            at = self.doc().child(at, W, local)?;
        }
        self.doc().attribute(at, Some(W), "val").map(str::to_owned)
    }
}

/// The text that `token` shows in its paragraph's text.
fn shown(token: &Token) -> &str {
    match token.kind {
        Kind::Anchor => "\u{fffc}",
        Kind::Start | Kind::End => "",
        Kind::Word | Kind::Space | Kind::Mark => &token.text,
    }
}

/// Whether the element `node` of `doc` holds nothing that compares ([`MARKERS`]).
pub(super) fn is_marker(doc: &XmlDoc, node: NodeId) -> bool {
    MARKERS.iter().any(|local| doc.is(node, W, local))
}

/// The reading of one paragraph's tokens.
struct Reader<'s, 'a> {
    source: &'s Source<'a>,
    tokens: Vec<Token>,
    /// Whether the last token is a word or white space that the next text of its class extends.
    open: bool,
    /// The keys of the hyperlinks and simple fields that hold the place being read.
    keys: String,
}

impl Reader<'_, '_> {
    /// Reads the content of the paragraph or container `node`, inside the run `run` if any.
    fn content(&mut self, node: NodeId, run: Option<NodeId>) {
        let doc = self.source.doc();
        for child in doc.child_elements(node) {
            self.element(child, run);
        }
    }

    fn element(&mut self, node: NodeId, run: Option<NodeId>) {
        let doc = self.source.doc();
        if is_marker(doc, node) {
            return;
        }
        let local = doc.element(node).map_or("", |element| element.name.local);
        let word = doc.is(node, W, local);
        if word && is_run_text(local) {
            if let Some(run) = run {
                self.text(run, node);
            }
        } else if word && local == "r" {
            self.content(node, Some(node));
        } else if let Some(local) = EDGED.iter().find(|local| doc.is(node, W, local)) {
            self.edged(node, local);
        } else if word && (RunWrapper::of(local).is_some() || BIDIRECTIONAL.contains(&local)) {
            self.content(node, run);
        } else {
            self.anchor(node, run);
        }
    }

    /// Reads the container `node` of runs whose edges are tokens.
    fn edged(&mut self, node: NodeId, local: &str) {
        let doc = self.source.doc();
        let content = if local == "sdt" {
            doc.child(node, W, "sdtContent").unwrap_or(node)
        } else {
            node
        };
        let marked = format!("{local}\u{4}{}", self.edge_key(node, local));
        self.edge(
            Kind::Start,
            &marked,
            Atom::Start {
                container: node,
                content,
            },
        );
        let outer = self.keys.len();
        if local != "sdt" {
            self.keys.push_str(&marked);
            self.keys.push('\u{5}');
        }
        self.content(content, None);
        self.keys.truncate(outer);
        self.edge(
            Kind::End,
            &marked,
            Atom::End {
                container: node,
                content,
            },
        );
    }

    /// What the edges of the container `node` compare by: the target of a hyperlink, or its
    /// bookmark, and the instruction of a simple field.
    fn edge_key(&self, node: NodeId, local: &str) -> String {
        let doc = self.source.doc();
        match local {
            "hyperlink" => (RELATIONSHIP_ATTRIBUTES.iter())
                .find_map(|namespace| doc.attribute(node, Some(namespace), "id"))
                .and_then(|id| (self.source.targets)(id))
                .or_else(|| {
                    doc.attribute(node, Some(W), "anchor")
                        .map(|a| format!("#{a}"))
                })
                .unwrap_or_default(),
            "fldSimple" => (doc.attribute(node, Some(W), "instr"))
                .unwrap_or_default()
                .trim()
                .to_owned(),
            _ => String::new(),
        }
    }

    fn edge(&mut self, kind: Kind, key: &str, atom: Atom) {
        let side = if kind == Kind::Start { '<' } else { '>' };
        self.push(Token {
            kind,
            key: format!("\u{1}{side}{key}"),
            text: String::new(),
            formats: Vec::new(),
            atoms: vec![atom],
        });
    }

    /// Reads an element that stands for something other than text: one of a run, an equation,
    /// or another element that the story tree does not know, which compares by its markup.
    fn anchor(&mut self, node: NodeId, run: Option<NodeId>) {
        let doc = self.source.doc();
        let key = if doc.is(node, W, "instrText") {
            format!("instr\u{4}{}", doc.text_content(node).trim())
        } else if let Some((endnote, _)) = note_reference(doc, node) {
            (if endnote { "endnote" } else { "footnote" }).to_owned()
        } else {
            canonical_element(doc, node, self.source.targets)
        };
        let formats = run.map_or_default(|run| vec![self.format(run, 0)]);
        self.push(Token {
            kind: Kind::Anchor,
            key: format!("\u{1}{}{key}", self.keys),
            text: String::new(),
            formats,
            atoms: vec![Atom::Element { run, node }],
        });
    }

    /// Reads the text of the `w:t` element `node` of the run `run` as the layout reads it.
    fn text(&mut self, run: NodeId, node: NodeId) {
        let elem = text::read(self.source.part, node);
        let text = elem.text.as_str();
        let mut start = 0;
        for (at, ch) in text.char_indices() {
            if at > start && breaks(text.get(start..at), ch) {
                self.piece(
                    run,
                    node,
                    text.get(start..at).unwrap_or_default(),
                    start..at,
                );
                start = at;
            }
        }
        if start < text.len() {
            self.piece(
                run,
                node,
                text.get(start..).unwrap_or_default(),
                start..text.len(),
            );
        }
    }

    /// Adds the text `piece`, the bytes `range` of the `w:t` element `node` of the run `run`, of
    /// one class: to the last token when it is open and of the same class, else as a new token.
    fn piece(&mut self, run: NodeId, node: NodeId, piece: &str, range: Range<usize>) {
        let kind = class(piece.chars().next().unwrap_or(' '));
        let format = self.format(run, piece.len());
        let atom = Atom::Text { run, node, range };
        if self.open
            && let Some(last) = self.tokens.last_mut()
            && last.kind == kind
        {
            last.text.push_str(piece);
            last.key.push_str(piece);
            last.atoms.push(atom);
            match last.formats.last_mut() {
                Some(previous) if previous.properties == format.properties => {
                    previous.len += format.len;
                }
                _ => last.formats.push(format),
            }
            return;
        }
        self.push(Token {
            kind,
            key: format!("{}{piece}", self.keys),
            text: piece.to_owned(),
            formats: vec![format],
            atoms: vec![atom],
        });
        self.open = kind != Kind::Mark;
    }

    fn push(&mut self, token: Token) {
        self.open = false;
        self.tokens.push(token);
    }

    /// The format of `len` bytes of the run `run`.
    fn format(&self, run: NodeId, len: usize) -> Format {
        Format {
            len,
            properties: run_properties(self.source.doc(), run),
            run,
        }
    }
}

/// The properties of the run `run` of `doc` as they compare.
pub(super) fn run_properties(doc: &XmlDoc, run: NodeId) -> String {
    (doc.child(run, W, "rPr")).map_or_default(|rpr| canonical(doc, rpr, &UNSEEN_RUN_PROPERTIES))
}

/// Whether the character `next` starts a new piece after the text `before` of one class.
fn breaks(before: Option<&str>, next: char) -> bool {
    let Some(last) = before.and_then(|before| before.chars().next_back()) else {
        return false;
    };
    let kind = class(last);
    kind == Kind::Mark || kind != class(next)
}

/// The class of the character `ch`: a word character, white space, or a mark, which is a
/// token of its own. A CJK character is a mark, since its text has no spaces between words.
fn class(ch: char) -> Kind {
    if is_cjk(ch) {
        Kind::Mark
    } else if ch.is_alphanumeric() || ch == '_' || ch == '\'' {
        Kind::Word
    } else if ch.is_whitespace() {
        Kind::Space
    } else {
        Kind::Mark
    }
}

/// Whether `ch` is a character of Chinese or Japanese script, whose words have no spaces
/// between them.
const fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x2fa1f
    )
}

/// Pushes the elements `local` (of WordprocessingML) below `node` to `out`, in document order,
/// without those inside one of them.
fn collect(doc: &XmlDoc, node: NodeId, local: &str, out: &mut Vec<NodeId>) {
    for child in doc.child_elements(node) {
        if doc.is(child, W, local) {
            out.push(child);
        } else {
            collect(doc, child, local, out);
        }
    }
}

/// The children of the properties `node` as they compare: each child element but those of
/// `skip`, each as [`canonical_element`] gives it.
#[must_use]
pub fn canonical(doc: &XmlDoc, node: NodeId, skip: &[&str]) -> String {
    let mut out = String::new();
    for child in doc.child_elements(node) {
        if !skip.iter().any(|local| doc.is(child, W, local)) {
            out.push_str(&canonical_element(doc, child, &no_target));
        }
    }
    out
}

/// The target of no relationship.
const fn no_target(_: &str) -> Option<String> {
    None
}

/// The element `node` as it compares: its local name, its attributes in order of their names
/// without the marks of editing sessions and the IDs of drawings and paragraphs, each
/// relationship's ID as the target that `targets` gives for it, and its children, without the
/// content of its text boxes, which compares as a story of its own.
pub(super) fn canonical_element(
    doc: &XmlDoc,
    node: NodeId,
    targets: &dyn Fn(&str) -> Option<String>,
) -> String {
    let Some(element) = doc.element(node) else {
        return doc.text(node).unwrap_or_default().to_owned();
    };
    let mut attributes: Vec<String> = (element.attributes.iter())
        .filter_map(|attribute| {
            let uri = attribute
                .name
                .namespace
                .map(|namespace| doc.namespace_uri(namespace));
            let local = attribute.name.local;
            if uri.is_some_and(|uri| RELATIONSHIP_ATTRIBUTES.contains(&uri)) {
                let target = targets(attribute.value).unwrap_or_else(|| attribute.value.to_owned());
                return Some(format!("{local}={target}"));
            }
            compares(attribute.name.prefix, local).then(|| format!("{local}={}", attribute.value))
        })
        .collect();
    attributes.sort();
    let mut out = format!("<{}", element.name.local);
    for attribute in attributes {
        out.push(' ');
        out.push_str(&attribute);
    }
    out.push('>');
    if !doc.is(node, W, "txbxContent") {
        for &child in doc.children(node) {
            out.push_str(&canonical_element(doc, child, targets));
        }
    }
    out.push_str("</>");
    out
}

/// Whether the attribute of the prefix `prefix` and the local name `local` compares: no
/// namespace declaration, mark of an editing session, or ID of a drawing or a paragraph.
fn compares(prefix: Option<&str>, local: &str) -> bool {
    prefix != Some("xmlns")
        && (prefix.is_some() || local != "xmlns")
        && !local.starts_with("rsid")
        && !matches!(local, "id" | "anchorId" | "editId" | "paraId" | "textId")
}

#[cfg(test)]
mod tests;
