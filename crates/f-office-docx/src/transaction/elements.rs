//! The source read and written as its blocks and the elements of its properties: the blocks of
//! the body and of a table cell, each paragraph's own properties, its mark's properties and the
//! properties of the run of each piece of its text, and the properties and the grid of a table.
//! A copy of the document that shares its edits with other copies reads the source this way, and
//! writes it back with [`Edit::SetPropertyElement`](super::Edit::SetPropertyElement),
//! [`Edit::SetGridColumns`](super::Edit::SetGridColumns) and
//! [`Edit::InsertObject`](super::Edit::InsertObject), so that every property of the file, also
//! one that no other edit names, reaches every copy as it was written.

use std::ops::Range;

use f_office_xml::{NodeKey, XmlPart};

use super::markup::w_child;
use super::{EditRange, Refusal, SourceDocument};
use crate::LinkTarget;
use crate::ns::{R, W};

/// A block of the content of the body or of a table cell (**Block**): a paragraph or a table, in
/// the order of the text. The blocks within a content control or custom XML around blocks are
/// blocks of the place that holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Block {
    /// A paragraph (`w:p`) whose text reads, as [`SourceDocument::paragraphs`] lists it.
    Paragraph(NodeKey),
    /// A table (`w:tbl`).
    Table(NodeKey),
}

/// One child element of an element of properties, such as `w:b` of a run's properties
/// (**Property element**): its qualified name as the document writes it and its markup, with
/// all that it holds.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub struct PropertyElement {
    /// The qualified name, such as `w:b`.
    pub name: String,
    /// The element as XML text, with all that it holds.
    pub xml: String,
}

impl PropertyElement {
    /// The element `name` written as `xml`.
    #[must_use]
    pub fn new(name: impl Into<String>, xml: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            xml: xml.into(),
        }
    }
}

/// The hyperlink that holds a piece of a paragraph's text: where it goes and the tip that it
/// shows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpanLink {
    /// Where it goes.
    pub target: LinkTarget,
    /// The tip that it shows when the pointer rests on it (`w:tooltip`).
    pub tooltip: Option<String>,
}

/// A piece of a paragraph's text with the properties of the run that holds it (**Text span**):
/// the text of one `w:t`, or one character that an element stands for, such as a tab, a break or
/// an object in its text line.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextSpan {
    /// The bytes of the paragraph's text that it holds.
    pub range: Range<usize>,
    /// The children of the properties of the run that holds it (`w:rPr`), in their order.
    pub run: Vec<PropertyElement>,
    /// The hyperlink that holds it.
    pub link: Option<SpanLink>,
    /// The markup of the element that the span's one character stands for, other than a tab
    /// written as text.
    pub object: Option<String>,
    /// Whether a container of runs other than a hyperlink holds it: a content control, a smart
    /// tag, a simple field or custom XML.
    pub contained: bool,
    /// Whether a tracked insertion or move holds it.
    pub tracked: bool,
}

/// A paragraph of the source as its text and the elements of its properties (**Paragraph
/// elements**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParagraphElements {
    /// Its text ([`super::TextSourceMap::text`]).
    pub text: String,
    /// The children of its properties (`w:pPr`) but the properties of its mark, in their order.
    pub properties: Vec<PropertyElement>,
    /// The children of the properties of its mark (`w:pPr/w:rPr`), in their order.
    pub mark: Vec<PropertyElement>,
    /// The pieces of its text, in the order of the text, which hold every byte of it.
    pub spans: Vec<TextSpan>,
}

/// How a cell takes part in a vertical merge of a table's cells (`w:vMerge`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum VerticalMerge {
    /// It is in none.
    #[default]
    None,
    /// It starts one (`w:val="restart"`).
    Restart,
    /// It continues the one of the cell above.
    Continue,
}

/// A cell of a row of a table's grid as [`super::Edit::SetRowGrid`] sets it (**Grid slot**): a
/// cell of the row or a new empty one, the columns of the grid that it spans and its vertical
/// merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GridSlot {
    /// The cell of the row (`w:tc`) that stands there, or none for a new empty cell.
    pub cell: Option<NodeKey>,
    /// The columns of the grid that it spans, one or more.
    pub span: usize,
    /// Its vertical merge.
    pub merge: VerticalMerge,
}

impl GridSlot {
    /// The cell `cell`, or a new one, spanning `span` columns with the vertical merge `merge`.
    #[must_use]
    pub const fn new(cell: Option<NodeKey>, span: usize, merge: VerticalMerge) -> Self {
        Self { cell, span, merge }
    }
}

/// A cell of a row of a table's grid (**Cell elements**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CellElements {
    /// The cell (`w:tc`).
    pub cell: NodeKey,
    /// The first column of the grid that it spans.
    pub start: usize,
    /// The columns of the grid that it spans.
    pub span: usize,
    /// Its vertical merge.
    pub merge: VerticalMerge,
    /// The children of its properties (`w:tcPr`), in their order, but its span and its
    /// vertical merge (`w:gridSpan` and `w:vMerge`), which `span` and `merge` give.
    pub properties: Vec<PropertyElement>,
}

/// A row of a table's grid (**Row elements**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RowElements {
    /// The row (`w:tr`).
    pub row: NodeKey,
    /// The columns of the grid that it leaves out before its cells (`w:gridBefore`).
    pub before: usize,
    /// The columns of the grid that it leaves out after its cells (`w:gridAfter`).
    pub after: usize,
    /// The children of its properties (`w:trPr`), in their order, but the columns that it
    /// leaves out (`w:gridBefore` and `w:gridAfter`), which `before` and `after` give.
    pub properties: Vec<PropertyElement>,
    /// The children of its exceptions of the table's properties (`w:tblPrEx`), in their order.
    pub exceptions: Vec<PropertyElement>,
    /// Its cells, in their order.
    pub cells: Vec<CellElements>,
}

/// A table of the source as its grid and the elements of its properties (**Table elements**).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TableElements {
    /// The children of its properties (`w:tblPr`), in their order.
    pub properties: Vec<PropertyElement>,
    /// The width of each column of its grid in twips (`w:gridCol/@w:w`), 0 where none is
    /// written.
    pub columns: Vec<u32>,
    /// Its rows, in their order.
    pub rows: Vec<RowElements>,
}

/// What an edit of one property element changes (**Property owner**).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PropertyOwner {
    /// The properties of each run of the range (`w:rPr`), split where the range starts and
    /// ends, and of the mark of each paragraph whose mark the range holds, as
    /// [`super::Edit::SetRunProperties`] takes them.
    Runs(EditRange),
    /// The properties of the mark of a paragraph (`w:pPr/w:rPr`).
    Mark(NodeKey),
    /// The properties of a paragraph (`w:pPr`), but those of its mark.
    Paragraph(NodeKey),
    /// The properties of the table cell (`w:tcPr`) that is the node or holds it.
    Cell(NodeKey),
    /// The properties of the table row (`w:trPr`) that is the node or holds it.
    Row(NodeKey),
    /// The exceptions of the table's properties (`w:tblPrEx`) of the table row that is the node
    /// or holds it.
    RowExceptions(NodeKey),
    /// The properties of the table (`w:tblPr`) that is the node or holds it.
    Table(NodeKey),
}

/// The children of the element `properties` of `part`, in their order, as property elements.
pub(super) fn property_elements(
    part: &XmlPart,
    properties: Option<NodeKey>,
) -> Vec<PropertyElement> {
    property_elements_where(part, properties, |_| true)
}

/// The children of the element `properties` of `part`, in their order, as property elements,
/// but those of WordprocessingML whose local names `left_out` holds.
pub(super) fn property_elements_without(
    part: &XmlPart,
    properties: Option<NodeKey>,
    left_out: &[&str],
) -> Vec<PropertyElement> {
    property_elements_where(part, properties, |child| {
        !left_out.iter().any(|local| part.is(child, W, local))
    })
}

/// The children of the element `properties` of `part` that `keep` keeps, in their order, as
/// property elements.
fn property_elements_where(
    part: &XmlPart,
    properties: Option<NodeKey>,
    keep: impl Fn(NodeKey) -> bool,
) -> Vec<PropertyElement> {
    let Some(properties) = properties else {
        return Vec::new();
    };
    part.children(properties)
        .filter(|child| part.name(*child).is_some() && keep(*child))
        .filter_map(|child| {
            let markup = String::from_utf8(part.node_bytes(child)).ok()?;
            Some(PropertyElement::new(written_name(&markup)?, markup))
        })
        .collect()
}

/// The qualified name of the element that `markup` starts with.
fn written_name(markup: &str) -> Option<String> {
    let rest = markup.trim_start().strip_prefix('<')?;
    let end = rest.find(|ch: char| ch.is_whitespace() || ch == '/' || ch == '>')?;
    rest.get(..end)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// The element `local` of the namespace of WordprocessingML that is `node` or holds it, below the
/// paragraph that holds `node`.
fn enclosing(part: &XmlPart, node: NodeKey, local: &str) -> Option<NodeKey> {
    let mut at = Some(node);
    while let Some(element) = at {
        if part.is(element, W, "p") {
            return None;
        }
        if part.is(element, W, local) {
            return Some(element);
        }
        at = part.parent(element);
    }
    None
}

/// The containers of runs other than a hyperlink.
const OTHER_CONTAINERS: [&str; 4] = ["sdt", "smartTag", "fldSimple", "customXml"];

/// The elements of a tracked insertion or move to a place.
const TRACKED: [&str; 2] = ["ins", "moveTo"];

impl SourceDocument {
    /// The blocks of the body, in the order of the text.
    #[must_use]
    pub fn body_blocks(&self) -> Vec<Block> {
        self.body()
            .map_or_else(Vec::new, |body| self.blocks_within(body))
    }

    /// The blocks of the table cell `cell` (`w:tc`), in the order of the text.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchElement`] when `cell` is no table cell.
    pub fn cell_blocks(&self, cell: NodeKey) -> Result<Vec<Block>, Refusal> {
        if !self.main().is(cell, W, "tc") {
            return Err(Refusal::NoSuchElement);
        }
        Ok(self.blocks_within(cell))
    }

    /// The paragraph `paragraph` of the current version as its text and the elements of its
    /// properties.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchParagraph`] for an element that is no paragraph of the text.
    pub fn paragraph_elements(&self, paragraph: NodeKey) -> Result<ParagraphElements, Refusal> {
        let map = self.text(paragraph)?;
        let part = self.main();
        let own = w_child(part, paragraph, "pPr");
        let mark = own.and_then(|own| w_child(part, own, "rPr"));
        let properties = property_elements_where(part, own, |child| Some(child) != mark);
        let walk = map.walk();
        let mut spans: Vec<TextSpan> = Vec::new();
        for piece in &walk.pieces {
            if piece.end() == piece.start {
                continue;
            }
            let contained = piece.containers.iter().any(|container| {
                OTHER_CONTAINERS
                    .iter()
                    .any(|local| part.is(*container, W, local))
            });
            let link = piece
                .containers
                .iter()
                .rev()
                .find(|container| part.is(**container, W, "hyperlink"))
                .and_then(|link| self.span_link(part, *link));
            spans.push(TextSpan {
                range: piece.start..piece.end(),
                run: Self::run_elements(part, piece.run),
                link,
                object: None,
                contained,
                tracked: piece.enclosing_ins.is_some(),
            });
        }
        for stop in walk.stops.iter().filter(|stop| stop.width > 0) {
            let is_text = part.is(stop.node, W, "t");
            let run = part.parent(stop.node).filter(|run| part.is(*run, W, "r"));
            let object = (!is_text)
                .then(|| String::from_utf8(part.node_bytes(stop.node)).ok())
                .flatten();
            let contained = OTHER_CONTAINERS
                .iter()
                .any(|local| enclosing(part, stop.node, local).is_some());
            let tracked = TRACKED
                .iter()
                .any(|local| enclosing(part, stop.node, local).is_some());
            let link =
                enclosing(part, stop.node, "hyperlink").and_then(|link| self.span_link(part, link));
            spans.push(TextSpan {
                range: stop.at..stop.at + stop.width,
                run: Self::run_elements(part, run),
                link,
                object,
                contained,
                tracked,
            });
        }
        spans.sort_by_key(|span| span.range.start);
        Ok(ParagraphElements {
            text: map.text().to_owned(),
            properties,
            mark: property_elements(part, mark),
            spans,
        })
    }

    /// The children of the properties of the run `run`, if any.
    fn run_elements(part: &XmlPart, run: Option<NodeKey>) -> Vec<PropertyElement> {
        property_elements(part, run.and_then(|run| w_child(part, run, "rPr")))
    }

    /// Where the hyperlink `link` goes and the tip that it shows: the target of its
    /// relationship, with its location in it after a `#`, or its bookmark.
    fn span_link(&self, part: &XmlPart, link: NodeKey) -> Option<SpanLink> {
        let anchor = part.attribute(link, Some(W), "anchor");
        let target = match part
            .attribute(link, Some(R), "id")
            .and_then(|id| self.relationship_target(id))
        {
            Some(address) => LinkTarget::External(match anchor {
                Some(anchor) => format!("{address}#{anchor}"),
                None => address,
            }),
            None => LinkTarget::Bookmark(anchor?.to_owned()),
        };
        let tooltip = part.attribute(link, Some(W), "tooltip").map(str::to_owned);
        Some(SpanLink { target, tooltip })
    }

    /// The table `table` (`w:tbl`) of the current version as its grid and the elements of its
    /// properties.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::NoSuchElement`] when `table` is no table.
    pub fn table_elements(&self, table: NodeKey) -> Result<TableElements, Refusal> {
        if !self.main().is(table, W, "tbl") {
            return Err(Refusal::NoSuchElement);
        }
        let work = super::lower::Work::new(
            (self.main.clone(), self.parts.clone()),
            (self.markup_mode, &self.definitions),
            self.numbers.clone(),
            false,
        );
        Ok(work.table_elements(table))
    }
}
