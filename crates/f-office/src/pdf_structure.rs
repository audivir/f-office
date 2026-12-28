//! Builds the logical structure of a laid-out [`Document`]'s tagged PDF ([`PdfStructure`]) from
//! the item sources of the display list items of its pages: the document language; one root
//! `Document` element; a heading (`H1` to `H6`) for each body paragraph of the first six levels
//! of the outline, a list (`L`) of list items (`LI`, each with its label `Lbl` and its body
//! `LBody`) for each run of list paragraphs, a list of a deeper level inside the body of the
//! item before it, and a paragraph (`P`) for each other body paragraph; a table (`Table`) for
//! each table of the body, inside the cell that holds it for a nested one, with the rows of its
//! head (`THead`) and of its body (`TBody`), a row (`TR`) for the part of a row on each page and
//! a header cell (`TH`) or a data cell (`TD`) for each cell of the row; a link (`Link`) for a
//! hyperlink of a paragraph whose text an annotation of the page covers, which names the
//! annotation and holds that text in a span (`Span`); a link of the same form for a reference to
//! a footnote or an endnote, which holds after its span the note's element (`Footnote` or
//! `Endnote`, which the role map gives the role `Note`) with the elements of the note's
//! paragraphs and tables; a span (`Span`) with the primary subtag of
//! its language for each part of a paragraph whose language is not the paragraph's; running
//! headers and footers as pagination artifacts; and fills, borders, rules and the other
//! decorations of the page as artifacts. Each marked-content sequence of text opens as a
//! `/Span` with the language of its text, as the item sources' language table names it, and
//! each other sequence as a `/P`.

use std::collections::HashMap;

use f_office_docx::{
    FigureId, ItemSource, LanguageId, ListPlace, ParagraphId, ParagraphPart, RunRange,
    ShownParagraph, TableCells,
};
use f_office_paint::Item;
use f_office_pdf::{
    PdfArtifactKind, PdfBox, PdfItemTag, PdfRect, PdfSequence, PdfSequenceTag, PdfStructChild,
    PdfStructId, PdfStructNode, PdfStructRole, PdfStructure,
};
use f_office_units::{Edges, Length};

use crate::pdf_nav::{ParagraphLink, ParagraphLinks};
use crate::{AddressStep, CellPlace, Document, Warned, Warning, Warnings};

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

/// The logical structure of the tagged PDF of `document`, whose paragraphs of the body and of
/// the notes have the hyperlinks and note references `links`, with a warning for each page
/// whose item sources the layout did not give in the order of a walk through its items: such a
/// page has no marked content.
pub(crate) fn build(document: &Document, links: &ParagraphLinks) -> Warned<PdfStructure> {
    let mut builder = Builder::new(document, links);
    let mut warnings = Warnings::new();
    let (page_tags, sequences): (Vec<_>, Vec<_>) = document
        .list
        .pages()
        .iter()
        .enumerate()
        .map(|(page, items)| {
            let walked = document
                .item_sources
                .get(page)
                .and_then(|sources| builder.page_tags(page, items.items(), sources));
            walked.unwrap_or_else(|| {
                warnings.push(Warning::UntaggedPage { page: page + 1 });
                (Vec::new(), Vec::new())
            })
        })
        .unzip();
    builder.finish_tables();
    builder.finish_figures();
    let structure = PdfStructure::new(document.language.clone(), builder.nodes, page_tags)
        .with_sequences(sequences);
    Warned::new(structure, warnings)
}

/// The elements of the structure being built, in the order in which the pages first show
/// their content, with what the next items need to find their elements.
struct Builder<'d> {
    document: &'d Document,
    nodes: Vec<PdfStructNode>,
    /// The elements of each paragraph that an item showed, by the paragraph and the element
    /// that holds them: the root, a note's element for a paragraph of a note, or a table cell's
    /// element for a paragraph of a cell.
    paragraphs: HashMap<(ParagraphId, usize), ParagraphNodes<'d>>,
    /// The lists that the next list paragraph of [`Self::lists_holder`] can join, the
    /// outermost first: the lists of the run of list paragraphs that the last paragraph there
    /// ended.
    lists: Vec<OpenList>,
    /// The element that holds the open lists.
    lists_holder: usize,
    /// The cells of the rows of each table of the body, by the table's number.
    cells: HashMap<usize, &'d TableCells>,
    /// The elements of each table that an item showed, in the order of their starts.
    tables: Vec<TableNodes<'d>>,
    /// The place of each table's elements in [`Self::tables`], by the table's number and the
    /// element that holds the table: the root, a note's element, or the element of the cell
    /// that holds it.
    table_places: HashMap<(usize, usize), usize>,
    /// The hyperlinks and the note references of the paragraphs of the body and of the notes.
    links: &'d ParagraphLinks,
    /// The elements of each link that an item showed, by the element of its paragraph's text and
    /// its place among the paragraph's hyperlinks and note references.
    link_nodes: HashMap<(usize, usize), LinkNodes>,
    /// The element of each footnote and endnote, by the story of the note: the last child of
    /// the link of the first reference to it that an item showed, or a child of the root for a
    /// note whose paragraphs an item showed before any reference to it.
    notes: HashMap<AddressStep, usize>,
    /// The language of each span that holds a part of a paragraph whose language is not the
    /// paragraph's, by the span's element.
    language_spans: HashMap<usize, LanguageId>,
    /// The element of each figure that an item showed, by the figure.
    figures: HashMap<FigureId, usize>,
    /// The page and the box of what the items of each figure paint there, by the figure's
    /// element.
    figure_boxes: HashMap<usize, (usize, Edges<Length>)>,
}

/// The elements of one paragraph, with its hyperlinks.
#[derive(Clone, Copy)]
struct ParagraphNodes<'d> {
    /// The element of the paragraph's text: its heading, its paragraph or its list item's body.
    text: usize,
    /// The paragraph's list item, when it is one.
    item: Option<ListItem>,
    /// The paragraph's hyperlinks.
    links: &'d [ParagraphLink],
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

/// The elements of one table: its head and its body, and the row elements of each of the two,
/// each with its cells' elements.
struct TableNodes<'d> {
    cells: &'d TableCells,
    /// The head of the table, when its first rows are head rows.
    head: Option<usize>,
    /// The body of the table, which every table has.
    body: usize,
    /// How many rows at the table's top are head rows.
    head_rows: usize,
    /// The row elements of the head, then those of the body, each in the order of their pages
    /// and of their rows ([`RowNodes::key`]), which holds each key once.
    rows: [Vec<RowNodes>; 2],
    /// Whether each row of the table has an element.
    laid: Vec<bool>,
    /// The first row without an element, or the count of rows when each has one: every row
    /// before it has one.
    first_unlaid: usize,
}

impl TableNodes<'_> {
    /// The rows before the row `row`, from 0, that have no element, in their order.
    fn unlaid_before(&self, row: usize) -> Vec<usize> {
        (self.first_unlaid..row)
            .filter(|&earlier| self.laid.get(earlier) == Some(&false))
            .collect()
    }

    /// Keeps `laid`, the elements of the part of a row on a page, at the place `at` among the
    /// rows of the head (`part` 0) or of the body (1), and notes that its row has an element.
    fn keep(&mut self, part: usize, at: usize, laid: RowNodes) {
        let row = laid.row;
        if let Some(rows) = self.rows.get_mut(part) {
            rows.insert(at.min(rows.len()), laid);
        }
        if let Some(flag) = self.laid.get_mut(row) {
            *flag = true;
        }
        while self.laid.get(self.first_unlaid) == Some(&true) {
            self.first_unlaid += 1;
        }
    }
}

/// The element of the part of one row of a table on one page, with its cells' elements.
struct RowNodes {
    page: usize,
    /// The row, from 0.
    row: usize,
    cells: Vec<usize>,
}

impl RowNodes {
    /// The page and the row, by which the rows of a head or a body are in order.
    const fn key(&self) -> (usize, usize) {
        (self.page, self.row)
    }
}

/// The elements of a hyperlink, with the pages whose annotations it names.
struct LinkNodes {
    link: usize,
    span: usize,
    pages: Vec<usize>,
}

/// What a walk through the items of one page gives: the tag of each item in the walk's order,
/// how each marked-content sequence opens, and what the next item needs.
struct PageWalk<'s> {
    page: usize,
    sources: std::slice::Iter<'s, ItemSource>,
    tags: Vec<PdfItemTag>,
    /// For each marked-content sequence of the page, by its identifier: whether it shows text,
    /// and the language of its text.
    sequences: Vec<(bool, Option<LanguageId>)>,
    /// The sequence of the item before, when it was content.
    open: Option<OpenSequence>,
}

/// The marked-content sequence of the last item of a walk, when that item was content: the
/// page's last sequence.
#[derive(Clone, Copy)]
struct OpenSequence {
    /// The element that the item showed: the element of its paragraph's text, a link's span or
    /// a label.
    text: usize,
    /// The element whose content the sequence is: `text`, or a span inside it of a part of
    /// another language than the paragraph's.
    element: usize,
    mcid: u32,
    /// The language of the sequence's text; none while it shows no text of a language.
    language: Option<LanguageId>,
}

impl<'d> Builder<'d> {
    fn new(document: &'d Document, links: &'d ParagraphLinks) -> Self {
        Self {
            document,
            nodes: vec![PdfStructNode::new(PdfStructRole::Document, Vec::new())],
            paragraphs: HashMap::new(),
            lists: Vec::new(),
            lists_holder: ROOT,
            cells: (document.table_cells.iter())
                .map(|cells| (cells.table, cells))
                .collect(),
            tables: Vec::new(),
            table_places: HashMap::new(),
            links,
            link_nodes: HashMap::new(),
            notes: HashMap::new(),
            language_spans: HashMap::new(),
            figures: HashMap::new(),
            figure_boxes: HashMap::new(),
        }
    }

    /// The tag of each item of `items`, the items of the page `page`, in the order of a walk
    /// through them that goes into each group whose source is a group's, from their item
    /// sources `sources` in that order, with how each marked-content sequence of the page opens:
    /// one sequence for each run of items that show one element in one language, an artifact
    /// for a header's, a footer's and a decoration's items, and no marked content for another
    /// item that shows text or a picture. A sequence that shows text is a `/Span` with the
    /// language of its text, and one that shows none a `/P`. None when the sources do not follow
    /// the walk.
    fn page_tags(
        &mut self,
        page: usize,
        items: &[Item],
        sources: &[ItemSource],
    ) -> Option<(Vec<PdfItemTag>, Vec<PdfSequence>)> {
        let mut walk = PageWalk {
            page,
            sources: sources.iter(),
            tags: Vec::with_capacity(sources.len()),
            sequences: Vec::new(),
            open: None,
        };
        self.walk(&mut walk, items)?;
        if walk.sources.next().is_some() {
            return None;
        }
        let languages = &self.document.languages;
        let sequences = (walk.sequences.into_iter())
            .map(|(text, language)| {
                if text {
                    let lang = language.and_then(|id| languages.get(id.index())).cloned();
                    PdfSequence::new(PdfSequenceTag::Span, lang)
                } else {
                    PdfSequence::new(PdfSequenceTag::P, None)
                }
            })
            .collect();
        Some((walk.tags, sequences))
    }

    /// Tags `items` and, inside each group whose source is a group's, the group's items, as
    /// [`Self::page_tags`] says. None when the sources do not follow the walk.
    fn walk(&mut self, walk: &mut PageWalk<'_>, items: &[Item]) -> Option<()> {
        for item in items {
            match (walk.sources.next()?, item) {
                (ItemSource::Group, Item::Group(group)) if group.paints_on_page() => {
                    // A marked-content sequence does not cross the edge of the group's clip.
                    walk.open = None;
                    walk.tags.push(PdfItemTag::Group);
                    self.walk(walk, &group.items)?;
                    walk.open = None;
                }
                (ItemSource::Group, _) => return None,
                (
                    ItemSource::Paragraph(
                        shown @ ShownParagraph {
                            part: ParagraphPart::Figure(id),
                            ..
                        },
                    ),
                    _,
                ) => {
                    let figure = self.figure_element(shown, *id, walk.page);
                    let mcid = self.sequence(walk, figure, shown)?;
                    self.widen_figure_box(figure, walk.page, item);
                    walk.tags.push(PdfItemTag::Content { mcid });
                }
                (ItemSource::Paragraph(shown), _) => {
                    let text = self.element(shown, walk.page);
                    let mcid = self.sequence(walk, text, shown)?;
                    if let Some(sequence) = walk.sequences.last_mut() {
                        sequence.0 |= matches!(item, Item::Glyphs(_));
                    }
                    walk.tags.push(PdfItemTag::Content { mcid });
                }
                (source, item) => {
                    walk.open = None;
                    walk.tags.push(outside_tag(source, item));
                }
            }
        }
        Some(())
    }

    /// The identifier of the marked-content sequence of an item of `walk` that shows `shown` as
    /// the element `text`: the sequence of the item before when that showed the same element
    /// and the item's language does not end it, else a new sequence. An item of no language,
    /// such as a picture or a line, joins the sequence before it, and an item of text joins a
    /// sequence of its language, or one of no language yet in the element of its paragraph's
    /// language. A new sequence of a part of another language than the paragraph's goes into
    /// that language's span ([`Self::language_span`]), and any other into `text`. None when the
    /// page has more sequences than an identifier counts.
    fn sequence(
        &mut self,
        walk: &mut PageWalk<'_>,
        text: usize,
        shown: &ShownParagraph,
    ) -> Option<u32> {
        let language = shown.language;
        let other = language.filter(|&language| Some(language) != shown.paragraph_language);
        if let Some(open) = walk.open.as_mut().filter(|open| open.text == text) {
            let joins = match (language, open.language) {
                (None, _) => true,
                (Some(language), Some(open_language)) => language == open_language,
                (Some(_), None) => other.is_none() && open.element == text,
            };
            if joins {
                open.language = open.language.or(language);
                if let Some(sequence) = walk.sequences.last_mut() {
                    sequence.1 = open.language;
                }
                return Some(open.mcid);
            }
        }
        let mcid = u32::try_from(walk.sequences.len()).ok()?;
        let element = other.map_or(text, |language| self.language_span(text, language));
        let content = PdfStructChild::Content {
            page: walk.page,
            mcid,
        };
        self.push_child(element, content);
        walk.sequences.push((false, language));
        walk.open = Some(OpenSequence {
            text,
            element,
            mcid,
            language,
        });
        Some(mcid)
    }

    /// The span of the language `language` inside the element `text`, which holds a part of a
    /// paragraph whose language is not the paragraph's: the element's last child when that is
    /// a span of the language, else a new span with the primary subtag of the language's tag.
    fn language_span(&mut self, text: usize, language: LanguageId) -> usize {
        let last = (self.nodes.get(text))
            .and_then(|node| node.children.last())
            .and_then(|child| match child {
                PdfStructChild::Node(id) => Some(id.index()),
                _ => None,
            });
        if let Some(span) = last.filter(|span| self.language_spans.get(span) == Some(&language)) {
            return span;
        }
        let span = self.add(PdfStructRole::Span, text);
        let tag = self.document.languages.get(language.index());
        let primary = tag
            .and_then(|tag| tag.split('-').next())
            .filter(|primary| !primary.is_empty());
        if let (Some(node), Some(primary)) = (self.nodes.get_mut(span), primary) {
            node.lang = Some(primary.to_owned());
        }
        self.language_spans.insert(span, language);
        span
    }

    /// The element whose content an item of the page `page` that shows `shown` is, which it
    /// adds when no item showed that part of the paragraph there before.
    fn element(&mut self, shown: &ShownParagraph, page: usize) -> usize {
        let holder = self.holder(shown, page);
        let (key, nodes) = self.paragraph_nodes(shown, holder);
        match (shown.part, nodes.item) {
            (ParagraphPart::Label, Some(item)) => self.label(key, nodes, item),
            _ => self.text_element(nodes, shown.runs, page),
        }
    }

    /// The element that holds the elements of the paragraph that `shown` names on the page
    /// `page`: its table cell's element for a paragraph of a cell, else the element of its
    /// story ([`Self::story_element`]).
    fn holder(&mut self, shown: &ShownParagraph, page: usize) -> usize {
        let story = self.story_element(shown.paragraph);
        shown
            .cell
            .and_then(|cell| self.cell_element(cell, page, story))
            .unwrap_or(story)
    }

    /// The element of the story of the paragraph `paragraph`, which holds the elements of its
    /// paragraphs and tables outside cells: the note's element for a paragraph of a footnote or
    /// an endnote, which it adds under the root when no reference to the note showed before,
    /// else the root.
    fn story_element(&mut self, paragraph: ParagraphId) -> usize {
        let note = (self.document.text_map.paragraph_address(paragraph))
            .and_then(|address| address.steps().first().copied())
            .filter(|step| note_role(*step).is_some());
        match note {
            Some(note) => self.note_element(note, ROOT),
            None => ROOT,
        }
    }

    /// The element of the note of the story `note`, which it adds as the last child of the
    /// element `parent` when the note has none.
    fn note_element(&mut self, note: AddressStep, parent: usize) -> usize {
        if let Some(&element) = self.notes.get(&note) {
            return element;
        }
        let role = note_role(note).unwrap_or(PdfStructRole::Note);
        let element = self.add(role, parent);
        self.notes.insert(note, element);
        element
    }

    /// The key and the elements of the paragraph that `shown` names under the element
    /// `holder`, which it adds when no item showed the paragraph there before.
    fn paragraph_nodes(
        &mut self,
        shown: &ShownParagraph,
        holder: usize,
    ) -> ((ParagraphId, usize), ParagraphNodes<'d>) {
        let key = (shown.paragraph, holder);
        if let Some(nodes) = self.paragraphs.get(&key) {
            return (key, *nodes);
        }
        let nodes = self.open_paragraph(shown, holder);
        self.paragraphs.insert(key, nodes);
        (key, nodes)
    }

    /// The element of the figure `id` of the paragraph that `shown` names, on the page `page`,
    /// which it adds when no item showed the figure before: a figure with the text that
    /// describes the drawing, as the last child of the body of the paragraph's list item for a
    /// list paragraph, else of the element that holds the paragraph's elements.
    fn figure_element(&mut self, shown: &ShownParagraph, id: FigureId, page: usize) -> usize {
        if let Some(&element) = self.figures.get(&id) {
            return element;
        }
        let holder = self.holder(shown, page);
        let parent = if shown.list.is_some() && heading_role(shown).is_none() {
            self.paragraph_nodes(shown, holder).1.text
        } else {
            holder
        };
        let element = self.add(PdfStructRole::Figure, parent);
        let alt = (self.document.figures.get(id.index())).and_then(|figure| figure.alt.clone());
        if let (Some(node), Some(alt)) = (self.nodes.get_mut(element), alt) {
            node.alt = Some(alt);
        }
        self.figures.insert(id, element);
        element
    }

    /// Widens the box of the figure `figure` on the page `page` to hold what the item `item`
    /// paints. The box of a figure is that of the first page whose items show it.
    fn widen_figure_box(&mut self, figure: usize, page: usize, item: &Item) {
        let Some(painted) = painted_box(item) else {
            return;
        };
        let entry = self.figure_boxes.entry(figure).or_insert((page, painted));
        if entry.0 == page {
            entry.1 = union(entry.1, painted);
        }
    }

    /// Gives each figure the box of what its items paint, as its layout attribute's box, when
    /// that box is at least a twip wide and high.
    fn finish_figures(&mut self) {
        let twip = Length::from_units(Length::UNITS_PER_TWIP);
        for (&figure, &(page, painted)) in &self.figure_boxes {
            let (width, height) = (painted.width(), painted.height());
            if width < twip || height < twip {
                continue;
            }
            let rect = PdfRect::new(painted.left, painted.top, width, height);
            if let Some(node) = self.nodes.get_mut(figure) {
                node.bbox = Some(PdfBox::new(page, rect));
            }
        }
    }

    /// Adds the elements of the paragraph that `shown` names as the last child of the element
    /// `holder`: a heading for an outline level of a heading, which wins over a list; a list
    /// item in its list for a list paragraph; and a paragraph otherwise. A paragraph that is no
    /// list paragraph, and a paragraph of another holder, end the run of lists.
    fn open_paragraph(&mut self, shown: &ShownParagraph, holder: usize) -> ParagraphNodes<'d> {
        if holder != self.lists_holder {
            self.lists.clear();
            self.lists_holder = holder;
        }
        let (document, paragraph_links) = (self.document, self.links);
        let links = (document.text_map)
            .paragraph_address(shown.paragraph)
            .map_or(&[][..], |address| paragraph_links.of(address));
        let heading = heading_role(shown);
        let place = shown.list.filter(|_| heading.is_none());
        let Some(place) = place else {
            self.lists.clear();
            let role = heading.unwrap_or(PdfStructRole::P);
            return ParagraphNodes {
                text: self.add(role, holder),
                item: None,
                links,
            };
        };
        let list = self.list_for(place, holder);
        let item = self.add(PdfStructRole::LI, list);
        let body = self.add(PdfStructRole::LBody, item);
        if let Some(open) = self.lists.last_mut() {
            open.last_body = body;
        }
        ParagraphNodes {
            text: body,
            item: Some(ListItem { item, label: None }),
            links,
        }
    }

    /// The list that an item of the list place `place` joins: the open list of its place; else
    /// a new list inside the body of the last item of the open list of a shallower level, which
    /// ends the open lists of deeper levels and of its level in another list; else a new list
    /// under the element `holder`.
    fn list_for(&mut self, place: ListPlace, holder: usize) -> usize {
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
        self.start_list(place, holder)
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

    /// The label element of the list item `item` of the paragraph of the key `key` and the
    /// elements `nodes`, which it adds before the item's body when the item has none.
    fn label(
        &mut self,
        key: (ParagraphId, usize),
        nodes: ParagraphNodes<'d>,
        item: ListItem,
    ) -> usize {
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
            .insert(key, ParagraphNodes { item, ..nodes });
        label
    }

    /// The element of the text of a paragraph of the elements `nodes` that an item of the page
    /// `page` showing the characters of the paragraph's runs `runs` is content of: the span of
    /// the innermost hyperlink or note reference whose runs hold them and that has an
    /// annotation, which it adds when no item of the link showed before, with the link's
    /// annotations of the page and, after the span, the element of a reference's note when the
    /// note has none; else the element of the paragraph's text.
    fn text_element(
        &mut self,
        nodes: ParagraphNodes<'d>,
        runs: Option<RunRange>,
        page: usize,
    ) -> usize {
        let found = runs.and_then(|runs| {
            (nodes.links.iter().enumerate().rev())
                .find(|(_, link)| link.runs.holds(runs) && !link.annotations.is_empty())
        });
        let Some((index, link)) = found else {
            return nodes.text;
        };
        let key = (nodes.text, index);
        if !self.link_nodes.contains_key(&key) {
            let element = self.add(PdfStructRole::Link, nodes.text);
            let span = self.add(PdfStructRole::Span, element);
            if let Some(note) = link.note.filter(|note| !self.notes.contains_key(note)) {
                self.note_element(note, element);
            }
            let link_nodes = LinkNodes {
                link: element,
                span,
                pages: Vec::new(),
            };
            self.link_nodes.insert(key, link_nodes);
        }
        let Some(link_nodes) = self.link_nodes.get_mut(&key) else {
            return nodes.text;
        };
        let (element, span) = (link_nodes.link, link_nodes.span);
        if !link_nodes.pages.contains(&page) {
            link_nodes.pages.push(page);
            // The annotations of the page come before the link's span.
            let named = (link.annotations.iter())
                .filter(|(on, _)| *on == page)
                .map(|&(_, link)| PdfStructChild::Link { link });
            if let Some(node) = self.nodes.get_mut(element) {
                let spans = |child: &PdfStructChild| match child {
                    PdfStructChild::Node(id) => id.index() == span,
                    _ => false,
                };
                let at = node.children.iter().position(spans).unwrap_or_default();
                for (offset, child) in named.enumerate() {
                    node.children.insert(at + offset, child);
                }
            }
        }
        span
    }

    /// The element of the cell at `place` in its row's part on the page `page`, which it adds
    /// with the elements of the table, of its head or body and of the row's part there when no
    /// item showed them before, a table outside cells under the element `story` of its story;
    /// none for a table whose cells the layout did not give.
    fn cell_element(&mut self, place: CellPlace, page: usize, story: usize) -> Option<usize> {
        let cells = *self.cells.get(&place.table)?;
        let row = place.row.checked_sub(1)?;
        let index = cells
            .rows
            .get(row)?
            .iter()
            .position(|column| *column == place.column)?;
        let holder = match cells.holder {
            Some(holder) => self.cell_element(holder, page, story)?,
            None => story,
        };
        let table = self.table(cells, holder);
        let elements = self.row_part(table, row, page)?;
        elements.get(index).copied()
    }

    /// The place in [`Self::tables`] of the elements of the table of the cells `cells` that the
    /// element `holder` holds, which it adds as the last child of `holder` with the table's head
    /// when the table has one, and its body, which every table has. A table has a head when its
    /// look gives its first row formatting of its own, and the head holds its rows that repeat
    /// as headers, else its first row.
    fn table(&mut self, cells: &'d TableCells, holder: usize) -> usize {
        let key = (cells.table, holder);
        if let Some(&place) = self.table_places.get(&key) {
            return place;
        }
        let table = self.add(PdfStructRole::Table, holder);
        let head_rows = if cells.first_row {
            cells.header_rows.max(1)
        } else {
            0
        };
        let head = (head_rows > 0).then(|| self.add(PdfStructRole::THead, table));
        let body = self.add(PdfStructRole::TBody, table);
        self.tables.push(TableNodes {
            cells,
            head,
            body,
            head_rows,
            rows: [Vec::new(), Vec::new()],
            laid: vec![false; cells.rows.len()],
            first_unlaid: 0,
        });
        let place = self.tables.len() - 1;
        self.table_places.insert(key, place);
        place
    }

    /// The elements of the cells of the part of the row `row`, from 0, of the table at the
    /// place `table` of [`Self::tables`] on the page `page`, which it adds when no item showed
    /// them before, after an element on that page for each earlier row that has none.
    fn row_part(&mut self, table: usize, row: usize, page: usize) -> Option<&[usize]> {
        let nodes = self.tables.get(table)?;
        let part = usize::from(row >= nodes.head_rows);
        let found = (nodes.rows.get(part)?).binary_search_by_key(&(page, row), RowNodes::key);
        let at = if let Ok(at) = found {
            at
        } else {
            for earlier in nodes.unlaid_before(row) {
                self.add_row_part(table, earlier, page);
            }
            self.add_row_part(table, row, page)?
        };
        let laid = self.tables.get(table)?.rows.get(part)?.get(at)?;
        Some(&laid.cells)
    }

    /// Adds the element of the part of the row `row`, from 0, of the table at the place `table`
    /// of [`Self::tables`] on the page `page`, among the rows of its head or body in the order of
    /// their pages and rows, with an element for each of its cells: a header cell in the head,
    /// and in the body for the row's first cell where the table's look gives its first column
    /// formatting of its own, else a data cell. Gives the place of the row's element among the
    /// rows of its head or body; none for a table that it does not hold.
    fn add_row_part(&mut self, table: usize, row: usize, page: usize) -> Option<usize> {
        let nodes = self.tables.get(table)?;
        let in_head = row < nodes.head_rows;
        let section = match nodes.head {
            Some(head) if in_head => head,
            _ => nodes.body,
        };
        let count = nodes.cells.rows.get(row).map_or(0, Vec::len);
        let first_column = nodes.cells.first_column;
        let part = usize::from(!in_head);
        let at = (nodes.rows.get(part)).map_or(0, |rows| {
            rows.partition_point(|laid| laid.key() <= (page, row))
        });
        let element = self.nodes.len();
        self.nodes
            .push(PdfStructNode::new(PdfStructRole::TR, Vec::new()));
        if let Some(node) = self.nodes.get_mut(section) {
            let child = PdfStructChild::Node(PdfStructId::new(element));
            node.children.insert(at.min(node.children.len()), child);
        }
        let cells = (0..count)
            .map(|index| {
                let role = if in_head || (first_column && index == 0) {
                    PdfStructRole::TH
                } else {
                    PdfStructRole::TD
                };
                self.add(role, element)
            })
            .collect();
        let nodes = self.tables.get_mut(table)?;
        nodes.keep(part, at, RowNodes { page, row, cells });
        Some(at)
    }

    /// Adds an element for each row of each table that has none, on the last page of the
    /// table's rows: a row whose cells show nothing.
    fn finish_tables(&mut self) {
        for table in 0..self.tables.len() {
            let Some(nodes) = self.tables.get(table) else {
                continue;
            };
            let last_page = (nodes.rows.iter().flatten())
                .map(|laid| laid.page)
                .max()
                .unwrap_or_default();
            for row in nodes.unlaid_before(nodes.laid.len()) {
                self.add_row_part(table, row, last_page);
            }
        }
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

/// The role of the heading of the paragraph that `shown` names, when its outline level is a
/// level of a heading.
fn heading_role(shown: &ShownParagraph) -> Option<PdfStructRole> {
    let level = shown.outline_level?;
    HEADING_ROLES.get(usize::from(level)).copied()
}

/// The role of the element of the note whose story is `story`: a footnote's or an endnote's;
/// none for a story of another kind.
const fn note_role(story: AddressStep) -> Option<PdfStructRole> {
    match story {
        AddressStep::Footnote(_) => Some(PdfStructRole::Footnote),
        AddressStep::Endnote(_) => Some(PdfStructRole::Endnote),
        _ => None,
    }
}

/// The box that `item` paints into, in a group the box of its items inside the group's clip:
/// the rectangle of a filled rectangle, of an image inside its clip and of the box around the
/// points of a path, and none for glyphs and for an item that paints nothing.
fn painted_box(item: &Item) -> Option<Edges<Length>> {
    match item {
        Item::Glyphs(_) => None,
        Item::Rect(rect) => Edges::placed(rect.x, rect.y, rect.width, rect.height),
        Item::Path(path) => commands_box(&path.commands),
        Item::Gradient(gradient) => commands_box(&gradient.commands),
        Item::Tiling(tiling) => commands_box(&tiling.commands),
        Item::Image(image) => {
            let placed = Edges::placed(image.x, image.y, image.width, image.height)?;
            match &image.clip {
                Some(clip) => overlap(
                    placed,
                    Edges::placed(clip.x, clip.y, clip.width, clip.height)?,
                ),
                None => Some(placed),
            }
        }
        Item::Group(group) => {
            let inner = (group.items.iter()).filter_map(painted_box).reduce(union)?;
            match group.clip.as_ref() {
                Some(clip) => overlap(inner, clip.bounds()?),
                None => Some(inner),
            }
        }
    }
}

/// The box around the points of the path `commands`, their control points too; none for a
/// path without points.
fn commands_box(commands: &[f_office_paint::PathCommand]) -> Option<Edges<Length>> {
    (commands.iter())
        .flat_map(f_office_paint::PathCommand::points)
        .map(|point| Edges {
            left: point.x,
            top: point.y,
            right: point.x,
            bottom: point.y,
        })
        .reduce(union)
}

/// The box that holds the boxes `a` and `b`.
fn union(a: Edges<Length>, b: Edges<Length>) -> Edges<Length> {
    Edges {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// The box where the boxes `a` and `b` overlap; none when they do not.
fn overlap(a: Edges<Length>, b: Edges<Length>) -> Option<Edges<Length>> {
    let both = Edges {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (both.left < both.right && both.top < both.bottom).then_some(both)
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
