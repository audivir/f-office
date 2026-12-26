//! Builds the logical structure of a laid-out [`Document`]'s tagged PDF ([`PdfStructure`]) from
//! the item source of each display list item of its pages: the document language; one root
//! `Document` element; a heading (`H1` to `H6`) for each body paragraph of the first six levels
//! of the outline, a list (`L`) of list items (`LI`, each with its label `Lbl` and its body
//! `LBody`) for each run of list paragraphs, a list of a deeper level inside the body of the
//! item before it, and a paragraph (`P`) for each other body paragraph; running headers and
//! footers as pagination artifacts; and fills, borders, rules and the other decorations of the
//! page as artifacts.

use std::collections::HashMap;

use f_office_docx::{ItemSource, ListPlace, ParagraphId, ParagraphPart, ShownParagraph};
use f_office_paint::Item;
use f_office_pdf::{
    PdfArtifactKind, PdfItemTag, PdfStructChild, PdfStructId, PdfStructNode, PdfStructRole,
    PdfStructure,
};

use crate::{Document, Warned, Warning, Warnings};

/// The place of the root element in the structure's elements.
const ROOT: usize = 0;

/// The roles of the headings of the outline levels, counted from 0, that a heading of the
/// structure takes; a paragraph of a deeper level of the outline is a paragraph (`P`).
const HEADING_ROLES: [PdfStructRole; 6] = [
    PdfStructRole::H1,
    PdfStructRole::H2,
    PdfStructRole::H3,
    PdfStructRole::H4,
    PdfStructRole::H5,
    PdfStructRole::H6,
];

/// The logical structure of the tagged PDF of `document`, with a warning for each page whose
/// item sources the layout did not give, one for each of its items: such a page has no marked
/// content.
pub(crate) fn build(document: &Document) -> Warned<PdfStructure> {
    let mut builder = Builder::new();
    let mut warnings = Warnings::new();
    let page_tags = document
        .list
        .pages()
        .iter()
        .enumerate()
        .map(|(page, items)| {
            let items = items.items();
            match document.item_sources.get(page) {
                Some(sources) if sources.len() == items.len() => {
                    builder.page_tags(page, items, sources)
                }
                _ => {
                    warnings.push(Warning::UntaggedPage { page: page + 1 });
                    Vec::new()
                }
            }
        })
        .collect();
    let structure = PdfStructure::new(document.language.clone(), builder.nodes, page_tags);
    Warned::new(structure, warnings)
}

/// The elements of the structure being built, in the order in which the pages first show
/// their content, with what the next items need to find their elements.
struct Builder {
    nodes: Vec<PdfStructNode>,
    /// The elements of each paragraph that an item showed.
    paragraphs: HashMap<ParagraphId, ParagraphNodes>,
    /// The lists that the next list paragraph can join, the outermost first: the lists of the
    /// run of list paragraphs that the last paragraph ended.
    lists: Vec<OpenList>,
}

/// The elements of one paragraph.
#[derive(Clone, Copy)]
struct ParagraphNodes {
    /// The element of the paragraph's text: its heading, its paragraph or its list item's body.
    text: usize,
    /// The paragraph's list item, when it is one.
    item: Option<ListItem>,
}

/// A list item, with the element of its label once an item shows the label alone.
#[derive(Clone, Copy)]
struct ListItem {
    item: usize,
    label: Option<usize>,
}

/// A list that the next list paragraph can join: the list place of its items, its element and
/// the body of its last item, inside which a list of a deeper level starts.
struct OpenList {
    place: ListPlace,
    list: usize,
    last_body: usize,
}

impl Builder {
    fn new() -> Self {
        Self {
            nodes: vec![PdfStructNode::new(PdfStructRole::Document, Vec::new())],
            paragraphs: HashMap::new(),
            lists: Vec::new(),
        }
    }

    /// The tag of each item `items` of the page `page` from its item source `sources`: one
    /// marked-content sequence for each run of items that show one element, an artifact for
    /// a header's, a footer's and a decoration's items, and no marked content for another item
    /// that shows text or a picture.
    fn page_tags(
        &mut self,
        page: usize,
        items: &[Item],
        sources: &[ItemSource],
    ) -> Vec<PdfItemTag> {
        let mut tags = Vec::with_capacity(items.len());
        // The element and the identifier of the item before, when it was content.
        let mut open: Option<(usize, u32)> = None;
        let mut next_mcid = 0;
        for (item, source) in items.iter().zip(sources) {
            let ItemSource::Paragraph(shown) = source else {
                open = None;
                tags.push(outside_tag(source, item));
                continue;
            };
            let element = self.element(shown);
            let mcid = match open {
                Some((last, mcid)) if last == element => mcid,
                _ => {
                    let mcid = next_mcid;
                    next_mcid += 1;
                    self.push_child(element, PdfStructChild::Content { page, mcid });
                    mcid
                }
            };
            open = Some((element, mcid));
            tags.push(PdfItemTag::Content { mcid });
        }
        tags
    }

    /// The element whose content an item that shows `shown` is, which it adds when no item
    /// showed the paragraph before.
    fn element(&mut self, shown: &ShownParagraph) -> usize {
        let nodes = if let Some(nodes) = self.paragraphs.get(&shown.paragraph) {
            *nodes
        } else {
            let nodes = self.open_paragraph(shown);
            self.paragraphs.insert(shown.paragraph, nodes);
            nodes
        };
        match (shown.part, nodes.item) {
            (ParagraphPart::Label, Some(item)) => self.label(shown.paragraph, nodes, item),
            _ => nodes.text,
        }
    }

    /// Adds the elements of the paragraph that `shown` names: a heading for an outline level
    /// of a heading, which wins over a list; a list item in its list for a list paragraph; and
    /// a paragraph otherwise. A paragraph that is no list paragraph ends the run of lists.
    fn open_paragraph(&mut self, shown: &ShownParagraph) -> ParagraphNodes {
        let heading = shown
            .outline_level
            .and_then(|level| HEADING_ROLES.get(usize::from(level)));
        let place = shown.list.filter(|_| heading.is_none());
        let Some(place) = place else {
            self.lists.clear();
            let role = heading.copied().unwrap_or(PdfStructRole::P);
            return ParagraphNodes {
                text: self.add(role, ROOT),
                item: None,
            };
        };
        let list = self.list_for(place);
        let item = self.add(PdfStructRole::LI, list);
        let body = self.add(PdfStructRole::LBody, item);
        if let Some(open) = self.lists.last_mut() {
            open.last_body = body;
        }
        ParagraphNodes {
            text: body,
            item: Some(ListItem { item, label: None }),
        }
    }

    /// The list that an item of the list place `place` joins: the open list of its place; else
    /// a new list inside the body of the last item of the open list of a shallower level, which
    /// ends the open lists of deeper levels and of its level in another list; else a new list
    /// under the root.
    fn list_for(&mut self, place: ListPlace) -> usize {
        while let Some(open) = self.lists.last() {
            if open.place == place {
                return open.list;
            }
            if open.place.level < place.level {
                let body = open.last_body;
                return self.start_list(place, body);
            }
            self.lists.pop();
        }
        self.start_list(place, ROOT)
    }

    /// Adds a list of the items of the list place `place` under the element `parent`, as the
    /// innermost open list.
    fn start_list(&mut self, place: ListPlace, parent: usize) -> usize {
        let list = self.add(PdfStructRole::L, parent);
        self.lists.push(OpenList {
            place,
            list,
            last_body: list,
        });
        list
    }

    /// The label element of the list item `item` of the paragraph `paragraph` of the elements
    /// `nodes`, which it adds before the item's body when the item has none.
    fn label(&mut self, paragraph: ParagraphId, nodes: ParagraphNodes, item: ListItem) -> usize {
        if let Some(label) = item.label {
            return label;
        }
        let label = self.nodes.len();
        self.nodes
            .push(PdfStructNode::new(PdfStructRole::Lbl, Vec::new()));
        if let Some(node) = self.nodes.get_mut(item.item) {
            let child = PdfStructChild::Node(PdfStructId::new(label));
            node.children.insert(0, child);
        }
        let item = Some(ListItem {
            label: Some(label),
            ..item
        });
        self.paragraphs
            .insert(paragraph, ParagraphNodes { item, ..nodes });
        label
    }

    /// Adds an element of the role `role` as the last child of the element `parent`.
    fn add(&mut self, role: PdfStructRole, parent: usize) -> usize {
        let index = self.nodes.len();
        self.nodes.push(PdfStructNode::new(role, Vec::new()));
        self.push_child(parent, PdfStructChild::Node(PdfStructId::new(index)));
        index
    }

    /// Adds `child` as the last child of the element `parent`.
    fn push_child(&mut self, parent: usize, child: PdfStructChild) {
        if let Some(node) = self.nodes.get_mut(parent) {
            node.children.push(child);
        }
    }
}

/// The tag of the item `item` of the item source `source`, which shows no paragraph of the
/// body: a pagination artifact of a running header or footer, an artifact of a decoration or
/// of another item that shows neither text nor a picture, and no marked content for another
/// item that does.
fn outside_tag(source: &ItemSource, item: &Item) -> PdfItemTag {
    match source {
        ItemSource::Header => PdfItemTag::Artifact(PdfArtifactKind::Header),
        ItemSource::Footer => PdfItemTag::Artifact(PdfArtifactKind::Footer),
        ItemSource::Decoration => PdfItemTag::Artifact(PdfArtifactKind::Unstated),
        _ if shows_content(item) => PdfItemTag::Unmarked,
        _ => PdfItemTag::Artifact(PdfArtifactKind::Unstated),
    }
}

/// Whether `item` shows text or a picture, in a group too.
fn shows_content(item: &Item) -> bool {
    match item {
        Item::Glyphs(_) | Item::Image(_) => true,
        Item::Group(group) => group.items.iter().any(shows_content),
        _ => false,
    }
}
