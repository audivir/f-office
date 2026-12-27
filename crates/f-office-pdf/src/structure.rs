//! The logical structure of a tagged PDF (ISO 32000-1, 14.7 and 14.8): the language of the
//! document's text, a tree of structure elements, and the tags that make each item of a page the
//! content of one element or an artifact.

use std::fmt;
use std::io::Write;

use f_office_paint::{Group, Item, Page};
use f_office_units::Length;
use pdf_writer::types::{ArtifactAttachment, ArtifactSubtype, ArtifactType, StructRole};
use pdf_writer::writers::StructTreeRoot;
use pdf_writer::{Chunk, Content, Finish, Name, Null, Ref};

use crate::Error;
use crate::navigation::{PdfLink, annotation_rect};
use crate::stream::StreamPdf;

/// The logical structure that a tagged PDF carries beside its pages: the language of its text, a
/// tree of structure elements, and the tag of each display list item of each page.
///
/// The default holds nothing, and a PDF written with it has the same bytes as one written
/// without it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfStructure {
    /// The language of the document's text, as a language tag such as `en-US`, which the
    /// catalog's `/Lang` gives.
    pub lang: Option<String>,
    /// The structure elements. The first is the root, the one child of the structure tree root,
    /// and every other element is the child of exactly one element. Empty for a PDF without a
    /// structure tree.
    pub nodes: Vec<PdfStructNode>,
    /// For each page, counted from 0, the tag of each of its display list items in the order of
    /// a walk of [`f_office_paint::Page::items`] that meets each item in turn and, right after
    /// a group whose tag is [`PdfItemTag::Group`], the items of the group. A page whose list is
    /// empty, or that has no list, has no marked content.
    pub page_tags: Vec<Vec<PdfItemTag>>,
}

impl PdfStructure {
    /// Creates a structure with the language of the document's text `lang`, the structure
    /// elements `nodes` and, for each page, the tags of its items `page_tags`.
    #[must_use]
    pub const fn new(
        lang: Option<String>,
        nodes: Vec<PdfStructNode>,
        page_tags: Vec<Vec<PdfItemTag>>,
    ) -> Self {
        Self {
            lang,
            nodes,
            page_tags,
        }
    }
}

/// One structure element: its role and its children in reading order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfStructNode {
    /// The element's standard structure type, which its `/S` gives.
    pub role: PdfStructRole,
    /// The element's children in reading order: other elements and marked-content sequences.
    pub children: Vec<PdfStructChild>,
}

impl PdfStructNode {
    /// Creates a structure element of the role `role` with the children `children`.
    #[must_use]
    pub const fn new(role: PdfStructRole, children: Vec<PdfStructChild>) -> Self {
        Self { role, children }
    }
}

/// The place of a structure element in [`PdfStructure::nodes`], counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PdfStructId(usize);

impl PdfStructId {
    /// The element at the place `index` of [`PdfStructure::nodes`].
    #[must_use]
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// The element's place in [`PdfStructure::nodes`].
    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
}

/// A child of a structure element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PdfStructChild {
    /// Another structure element.
    Node(PdfStructId),
    /// The marked-content sequence of the items that the marked-content identifier `mcid` tags
    /// on the page `page`, counted from 0.
    Content {
        /// The page of the sequence, counted from 0.
        page: usize,
        /// The sequence's marked-content identifier on its page.
        mcid: u32,
    },
    /// The link annotation of the link at the place `link` of
    /// [`crate::PdfNavigation::links`], counted from 0, by an object reference (`/OBJR`); the
    /// annotation's `/StructParent` names the element in the parent tree.
    Link {
        /// The link's place among the links of the navigation.
        link: usize,
    },
}

/// What one display list item of a page is in the structure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PdfItemTag {
    /// The item has no marked content around it.
    #[default]
    Unmarked,
    /// The item is an artifact of the kind it names, which is not content of the structure, such
    /// as a running header or a table border.
    Artifact(PdfArtifactKind),
    /// The item is part of the marked-content sequence of the identifier `mcid` on its page.
    /// The items of one identifier follow one another on the page, inside one group, and one
    /// child of one element names the sequence.
    Content {
        /// The sequence's marked-content identifier, below the count of the page's tags.
        mcid: u32,
    },
    /// The item is a group without marked content around it whose items have tags of their
    /// own, which follow its tag: a group that paints on the page itself, inside its clip if it
    /// has one, and that shows something, such as the group of a table cell's items.
    Group,
}

/// The kind of an artifact, which its property list gives, or the lack of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PdfArtifactKind {
    /// An artifact whose kind the PDF does not state: its marked content has no property list
    /// (`/Artifact BMC`).
    Unstated,
    /// A part of the pagination, such as a page number.
    Pagination,
    /// A running header: a part of the pagination of the subtype `Header`, attached to the top
    /// of the page.
    Header,
    /// A running footer: a part of the pagination of the subtype `Footer`, attached to the
    /// bottom of the page.
    Footer,
    /// A part of the layout, such as a rule or a border.
    Layout,
}

impl PdfArtifactKind {
    /// Opens the marked-content sequence of an artifact of this kind.
    fn open(self, content: &mut Content) {
        let (kind, running) = match self {
            Self::Unstated => {
                content.begin_marked_content(Name(b"Artifact"));
                return;
            }
            Self::Pagination => (ArtifactType::Pagination, None),
            Self::Header => (
                ArtifactType::Pagination,
                Some((ArtifactAttachment::Top, ArtifactSubtype::Header)),
            ),
            Self::Footer => (
                ArtifactType::Pagination,
                Some((ArtifactAttachment::Bottom, ArtifactSubtype::Footer)),
            ),
            Self::Layout => (ArtifactType::Layout, None),
        };
        let mut mark = content.begin_marked_content_with_properties(Name(b"Artifact"));
        let mut artifact = mark.properties().artifact();
        if let Some((edge, _)) = running {
            artifact.attached([edge]);
        }
        artifact.kind(kind);
        if let Some((_, subtype)) = running {
            artifact.subtype(subtype);
        }
    }
}

/// A standard structure type of ISO 32000-1, 14.8.4.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PdfStructRole {
    /// The whole document.
    Document,
    /// A section of the document.
    Sect,
    /// A paragraph.
    P,
    /// A heading of level 1.
    H1,
    /// A heading of level 2.
    H2,
    /// A heading of level 3.
    H3,
    /// A heading of level 4.
    H4,
    /// A heading of level 5.
    H5,
    /// A heading of level 6.
    H6,
    /// A list.
    L,
    /// An item of a list.
    LI,
    /// The label of a list item, such as its bullet or number.
    Lbl,
    /// The body of a list item.
    LBody,
    /// A table.
    Table,
    /// The header rows of a table.
    THead,
    /// The body rows of a table.
    TBody,
    /// A row of a table.
    TR,
    /// A header cell of a table.
    TH,
    /// A data cell of a table.
    TD,
    /// A link.
    Link,
    /// A span of text inside a block.
    Span,
    /// A picture.
    Figure,
    /// A footnote or an endnote.
    Note,
}

impl PdfStructRole {
    const fn struct_role(self) -> StructRole {
        match self {
            Self::Document => StructRole::Document,
            Self::Sect => StructRole::Sect,
            Self::P => StructRole::P,
            Self::H1 => StructRole::H1,
            Self::H2 => StructRole::H2,
            Self::H3 => StructRole::H3,
            Self::H4 => StructRole::H4,
            Self::H5 => StructRole::H5,
            Self::H6 => StructRole::H6,
            Self::L => StructRole::L,
            Self::LI => StructRole::LI,
            Self::Lbl => StructRole::Lbl,
            Self::LBody => StructRole::LBody,
            Self::Table => StructRole::Table,
            Self::THead => StructRole::THead,
            Self::TBody => StructRole::TBody,
            Self::TR => StructRole::TR,
            Self::TH => StructRole::TH,
            Self::TD => StructRole::TD,
            Self::Link => StructRole::Link,
            Self::Span => StructRole::Span,
            Self::Figure => StructRole::Figure,
            Self::Note => StructRole::Note,
        }
    }
}

/// Why a [`PdfStructure`] does not fit the display list that it is written with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PdfStructureFault {
    /// The language of the document's text is an empty string.
    EmptyLanguage,
    /// Tags or a marked-content sequence name a page that the display list does not have.
    MissingPage {
        /// The page, counted from 0.
        page: usize,
    },
    /// A page's list of tags is neither empty nor as long as the walk of the page's items that
    /// goes into the groups of a group tag.
    TagCount {
        /// The page, counted from 0.
        page: usize,
    },
    /// A group tag names an item that is no group which paints on the page itself and shows
    /// something: another item, a group that paints as a layer of its own, or a group that
    /// shows nothing.
    NotAGroup {
        /// The page, counted from 0.
        page: usize,
    },
    /// A marked-content identifier is not below the count of its page's tags.
    McidRange {
        /// The page, counted from 0.
        page: usize,
        /// The identifier.
        mcid: u32,
    },
    /// The items of one marked-content identifier do not follow one another on the page inside
    /// one group.
    SplitContent {
        /// The page, counted from 0.
        page: usize,
        /// The identifier.
        mcid: u32,
    },
    /// No child of an element names a marked-content sequence that tags give.
    UnownedContent {
        /// The page, counted from 0.
        page: usize,
        /// The identifier.
        mcid: u32,
    },
    /// More than one child of the elements names one marked-content sequence.
    SharedContent {
        /// The page, counted from 0.
        page: usize,
        /// The identifier.
        mcid: u32,
    },
    /// A child of an element names a marked-content sequence that no tag of its page gives.
    MissingContent {
        /// The page, counted from 0.
        page: usize,
        /// The identifier.
        mcid: u32,
    },
    /// A child of an element names an element that the structure does not have.
    MissingNode {
        /// The element that is not there.
        node: PdfStructId,
    },
    /// An element is the child of more than one element, or the root is the child of one:
    /// the root's one parent is the structure tree root.
    SharedNode {
        /// The element.
        node: PdfStructId,
    },
    /// An element is no descendant of the root.
    DetachedNode {
        /// The element.
        node: PdfStructId,
    },
    /// A child of an element names a link that the navigation does not have, or one that gets
    /// no link annotation: a link with no area on its page, with an empty address, or with a
    /// destination on a page that the display list does not have.
    MissingLink {
        /// The link's place among the links of the navigation.
        link: usize,
    },
    /// More than one child of the elements names one link.
    SharedLink {
        /// The link's place among the links of the navigation.
        link: usize,
    },
}

impl fmt::Display for PdfStructureFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::EmptyLanguage => f.write_str("the language of the document is empty"),
            Self::MissingPage { page } => write!(f, "the display list has no page {page}"),
            Self::TagCount { page } => {
                write!(f, "the tags of page {page} do not match its items")
            }
            Self::NotAGroup { page } => write!(
                f,
                "a group tag of page {page} names no group that paints on the page and shows something"
            ),
            Self::McidRange { page, mcid } => write!(
                f,
                "marked content {mcid} of page {page} is not below the count of its tags"
            ),
            Self::SplitContent { page, mcid } => write!(
                f,
                "the items of marked content {mcid} of page {page} do not follow one another"
            ),
            Self::UnownedContent { page, mcid } => write!(
                f,
                "no structure element holds marked content {mcid} of page {page}"
            ),
            Self::SharedContent { page, mcid } => write!(
                f,
                "more than one structure element holds marked content {mcid} of page {page}"
            ),
            Self::MissingContent { page, mcid } => write!(
                f,
                "a structure element holds marked content {mcid} of page {page}, which no item has"
            ),
            Self::MissingNode { node } => {
                write!(f, "the structure has no element {}", node.index())
            }
            Self::SharedNode { node } => {
                write!(
                    f,
                    "structure element {} has more than one parent",
                    node.index()
                )
            }
            Self::DetachedNode { node } => {
                write!(
                    f,
                    "structure element {} is not under the root",
                    node.index()
                )
            }
            Self::MissingLink { link } => write!(
                f,
                "a structure element names link {link}, which has no link annotation"
            ),
            Self::SharedLink { link } => {
                write!(f, "more than one structure element names link {link}")
            }
        }
    }
}

impl std::error::Error for PdfStructureFault {}

/// What one item of a tagged page has around it in the content stream: for a group whose items
/// have marks of their own, those marks follow its mark, in the order of the page's tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemMark {
    Unmarked,
    Artifact(PdfArtifactKind),
    Content { mcid: i32 },
    Group,
}

impl ItemMark {
    /// Opens the marked-content sequence of the mark, or nothing for an unmarked item and for a
    /// group whose items have marks of their own. The sequence of a structure element's content
    /// takes the tag `/Span`, whatever the element's role, as Word for Windows writes it.
    pub(crate) fn open(self, content: &mut Content) {
        match self {
            Self::Unmarked | Self::Group => {}
            Self::Artifact(kind) => kind.open(content),
            Self::Content { mcid } => {
                content
                    .begin_marked_content_with_properties(Name(b"Span"))
                    .properties()
                    .identify(mcid);
            }
        }
    }
}

/// A structure checked against the pages of its display list and the links of its navigation,
/// as the writer takes it.
pub(crate) struct Tagging<'s> {
    structure: &'s PdfStructure,
    /// For each page, the mark of each of its items in the order of its tags, or nothing for a
    /// page without marks.
    marks: Vec<Vec<ItemMark>>,
    /// For each page, the element of each marked-content identifier up to the last that the
    /// page uses, or nothing for a page without one.
    owners: Vec<Vec<Option<usize>>>,
    /// The element that each element is the child of, or `None` for the root.
    parents: Vec<Option<usize>>,
    /// The links that elements name, by their place among the links of the navigation, each
    /// with its page and its element. The annotation of the link at place `n` of this list has
    /// the key of the page count plus `n` in the parent tree.
    links: Vec<NamedLink>,
    /// The count of the pages, the first key of a link annotation in the parent tree.
    page_count: usize,
}

/// A link that a child of an element names.
#[derive(Clone, Copy)]
struct NamedLink {
    /// Its place among the links of the navigation.
    link: usize,
    /// Its page, counted from 0.
    page: usize,
    /// The element whose child names it.
    element: usize,
}

impl<'s> Tagging<'s> {
    /// Checks `structure` against `pages` and the links `links` of the navigation.
    pub(crate) fn check(
        structure: &'s PdfStructure,
        links: &[PdfLink],
        pages: &[Page],
    ) -> Result<Self, Error> {
        Self::checked(structure, links, pages).map_err(Error::Structure)
    }

    fn checked(
        structure: &'s PdfStructure,
        links: &[PdfLink],
        pages: &[Page],
    ) -> Result<Self, PdfStructureFault> {
        if structure.lang.as_deref() == Some("") {
            return Err(PdfStructureFault::EmptyLanguage);
        }
        if structure.page_tags.len() > pages.len() {
            return Err(PdfStructureFault::MissingPage { page: pages.len() });
        }
        let parents = parents(&structure.nodes)?;
        let used = pages
            .iter()
            .enumerate()
            .map(|(page, items)| used_mcids(page, items, structure.page_tags.get(page)))
            .collect::<Result<Vec<_>, _>>()?;
        let owners = owners(&structure.nodes, &used)?;
        let marks = structure
            .page_tags
            .iter()
            .zip(&owners)
            .enumerate()
            .map(|(page, (tags, owners))| marks(page, tags, owners))
            .collect::<Result<Vec<_>, _>>()?;
        let page_heights: Vec<Length> = pages.iter().map(Page::height).collect();
        let links = named_links(&structure.nodes, links, &page_heights)?;
        Ok(Self {
            structure,
            marks,
            owners,
            parents,
            links,
            page_count: pages.len(),
        })
    }

    /// The marks of the items of page `page` in the order of its tags, or nothing for a page
    /// without marks.
    pub(crate) fn page_marks(&self, page: usize) -> &[ItemMark] {
        self.marks.get(page).map_or(&[], Vec::as_slice)
    }

    /// The key in the parent tree of the annotation of the link at the place `link` of the
    /// navigation's links, which its `/StructParent` gives, when an element names the link.
    pub(crate) fn link_key(&self, link: usize) -> Option<i32> {
        let at = self
            .links
            .binary_search_by_key(&link, |named| named.link)
            .ok()?;
        i32::try_from(self.page_count.checked_add(at)?).ok()
    }

    /// The key of page `page` in the parent tree, which its `/StructParents` gives, when the
    /// page has marked content of the structure.
    pub(crate) fn struct_parents(&self, page: usize) -> Option<i32> {
        let owners = self.owners.get(page)?;
        if owners.is_empty() {
            return None;
        }
        i32::try_from(page).ok()
    }

    /// The language of the document's text.
    pub(crate) fn lang(&self) -> Option<&'s str> {
        self.structure.lang.as_deref()
    }

    /// Writes the structure elements and the structure tree root with its parent tree, where
    /// `annotations` gives the object of the link annotation of each link of the navigation that
    /// has one, and returns the structure tree root, or `None` when the structure has no
    /// element.
    pub(crate) fn emit_tree<W: Write>(
        &self,
        page_refs: &[Ref],
        annotations: &[Option<Ref>],
        pdf: &mut StreamPdf<'_, W>,
    ) -> Result<Option<Ref>, Error> {
        let nodes = &self.structure.nodes;
        if nodes.is_empty() {
            return Ok(None);
        }
        let root_ref = pdf.alloc();
        let node_refs: Vec<Ref> = nodes.iter().map(|_| pdf.alloc()).collect();
        let node_ref = |index: usize| {
            node_refs
                .get(index)
                .copied()
                .ok_or(Error::Structure(PdfStructureFault::MissingNode {
                    node: PdfStructId(index),
                }))
        };
        let page_ref = |page: usize| {
            page_refs
                .get(page)
                .copied()
                .ok_or(Error::Structure(PdfStructureFault::MissingPage { page }))
        };
        let named_link = |link: usize| {
            let missing = || Error::Structure(PdfStructureFault::MissingLink { link });
            let at = self
                .links
                .binary_search_by_key(&link, |named| named.link)
                .map_err(|_| missing())?;
            let named = self.links.get(at).ok_or_else(missing)?;
            let annotation = annotations
                .get(link)
                .copied()
                .flatten()
                .ok_or_else(missing)?;
            Ok::<_, Error>((page_ref(named.page)?, annotation))
        };
        for ((node, &id), &parent) in nodes.iter().zip(&node_refs).zip(&self.parents) {
            let parent = parent.map_or(Ok(root_ref), node_ref)?;
            let mut chunk = Chunk::new();
            let mut element = chunk.struct_element(id);
            element.kind(node.role.struct_role()).parent(parent);
            let mut children = element.children();
            for child in &node.children {
                match *child {
                    PdfStructChild::Node(child) => {
                        children.struct_element(node_ref(child.index())?);
                    }
                    PdfStructChild::Content { page, mcid } => {
                        children
                            .marked_content_ref()
                            .page(page_ref(page)?)
                            .marked_content_id(mcid_number(page, mcid).map_err(Error::Structure)?);
                    }
                    PdfStructChild::Link { link } => {
                        let (page, annotation) = named_link(link)?;
                        children.object_ref().page(page).object(annotation);
                    }
                }
            }
            children.finish();
            element.finish();
            pdf.emit(id, &chunk)?;
        }
        let mut chunk = Chunk::new();
        let mut root = chunk.indirect(root_ref).start::<StructTreeRoot>();
        root.child(node_ref(0)?);
        {
            let mut tree = root.insert(Name(b"ParentTree")).dict();
            let mut nums = tree.insert(Name(b"Nums")).array();
            for (page, owners) in self.owners.iter().enumerate() {
                let Some(key) = self.struct_parents(page) else {
                    continue;
                };
                nums.item(key);
                let mut elements = nums.push().array();
                for owner in owners {
                    match owner {
                        Some(index) => elements.item(node_ref(*index)?),
                        None => elements.item(Null),
                    };
                }
            }
            for named in &self.links {
                let key = self.link_key(named.link).ok_or(Error::Structure(
                    PdfStructureFault::MissingLink { link: named.link },
                ))?;
                nums.item(key);
                nums.item(node_ref(named.element)?);
            }
        }
        let next_key = page_refs
            .len()
            .checked_add(self.links.len())
            .and_then(|keys| i32::try_from(keys).ok())
            .ok_or_else(|| Error::Write("too many pages and links for PDF".into()))?;
        root.parent_tree_next_key(next_key);
        root.finish();
        pdf.emit(root_ref, &chunk)?;
        Ok(Some(root_ref))
    }
}

/// The element that each element is the child of, or `None` for the root, when every element
/// but the root is the child of exactly one element and a descendant of the root.
fn parents(nodes: &[PdfStructNode]) -> Result<Vec<Option<usize>>, PdfStructureFault> {
    let mut parents = vec![None; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        for child in &node.children {
            let PdfStructChild::Node(id) = *child else {
                continue;
            };
            let slot = parents
                .get_mut(id.index())
                .ok_or(PdfStructureFault::MissingNode { node: id })?;
            if id.index() == 0 || slot.is_some() {
                return Err(PdfStructureFault::SharedNode { node: id });
            }
            *slot = Some(index);
        }
    }
    // Each element has at most one parent and the root has none, so the walk from the root
    // meets each element at most once, and an element that it does not meet lies on a cycle.
    let mut reached = vec![false; nodes.len()];
    let mut stack: Vec<usize> = nodes.first().map(|_| 0).into_iter().collect();
    while let Some(index) = stack.pop() {
        if let Some(seen) = reached.get_mut(index) {
            *seen = true;
        }
        let children = nodes.get(index).map_or(&[][..], |node| &node.children);
        stack.extend(children.iter().filter_map(|child| match *child {
            PdfStructChild::Node(id) => Some(id.index()),
            PdfStructChild::Content { .. } | PdfStructChild::Link { .. } => None,
        }));
    }
    match reached.iter().position(|&seen| !seen) {
        Some(index) => Err(PdfStructureFault::DetachedNode {
            node: PdfStructId(index),
        }),
        None => Ok(parents),
    }
}

/// Which marked-content identifiers the tags of page `page` use, each below the count of the
/// page's tags and with its items one after another inside one group, when the tags follow the
/// walk of the page's items that goes into the groups of a group tag.
fn used_mcids(
    page: usize,
    items: &Page,
    tags: Option<&Vec<PdfItemTag>>,
) -> Result<Vec<bool>, PdfStructureFault> {
    let Some(tags) = tags.filter(|tags| !tags.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut walk = TagWalk {
        page,
        tags: tags.iter(),
        used: vec![false; tags.len()],
        last: None,
    };
    walk.items(items.items())?;
    if walk.tags.next().is_some() {
        return Err(PdfStructureFault::TagCount { page });
    }
    Ok(walk.used)
}

/// The walk of a page's items beside its tags: the tags not met yet, which identifiers the
/// tags met so far use, and the identifier of the item before, when it was content of the
/// same group.
struct TagWalk<'t> {
    page: usize,
    tags: std::slice::Iter<'t, PdfItemTag>,
    used: Vec<bool>,
    last: Option<u32>,
}

impl TagWalk<'_> {
    /// Meets each of `items` with its tag, and the items of a group of a group tag right after
    /// the group's tag.
    fn items(&mut self, items: &[Item]) -> Result<(), PdfStructureFault> {
        let page = self.page;
        for item in items {
            let tag = *self
                .tags
                .next()
                .ok_or(PdfStructureFault::TagCount { page })?;
            match tag {
                PdfItemTag::Group => {
                    let group = opened_group(item).ok_or(PdfStructureFault::NotAGroup { page })?;
                    self.last = None;
                    self.items(&group.items)?;
                    self.last = None;
                }
                PdfItemTag::Content { mcid } => self.content(mcid)?,
                PdfItemTag::Unmarked | PdfItemTag::Artifact(_) => self.last = None,
            }
        }
        Ok(())
    }

    /// Meets an item of the identifier `mcid`.
    fn content(&mut self, mcid: u32) -> Result<(), PdfStructureFault> {
        let page = self.page;
        if self.last != Some(mcid) {
            let range = PdfStructureFault::McidRange { page, mcid };
            let index = usize::try_from(mcid).map_err(|_| range)?;
            let seen = self.used.get_mut(index).ok_or(range)?;
            if *seen {
                return Err(PdfStructureFault::SplitContent { page, mcid });
            }
            *seen = true;
            mcid_number(page, mcid).map_err(|_| range)?;
        }
        self.last = Some(mcid);
        Ok(())
    }
}

/// The group of `item` when the writer can open it on the page for the marks of its items: a
/// group that paints on the page itself ([`Group::paints_on_page`]).
pub(crate) fn opened_group(item: &Item) -> Option<&Group> {
    match item {
        Item::Group(group) if group.paints_on_page() => Some(group),
        _ => None,
    }
}

/// The links that the children of the elements `nodes` name, by their place among the links
/// `links` of the navigation, each with its page and its element, when each names a link that
/// gets an annotation on a page of the heights `page_heights` and no two name one link.
fn named_links(
    nodes: &[PdfStructNode],
    links: &[PdfLink],
    page_heights: &[Length],
) -> Result<Vec<NamedLink>, PdfStructureFault> {
    let mut named = Vec::new();
    for (element, node) in nodes.iter().enumerate() {
        for child in &node.children {
            let PdfStructChild::Link { link } = *child else {
                continue;
            };
            let target = links
                .get(link)
                .filter(|target| annotation_rect(target, page_heights).is_some())
                .ok_or(PdfStructureFault::MissingLink { link })?;
            named.push(NamedLink {
                link,
                page: target.page,
                element,
            });
        }
    }
    named.sort_by_key(|named| named.link);
    let shared = named.windows(2).find_map(|pair| match pair {
        [first, second] if first.link == second.link => Some(first.link),
        _ => None,
    });
    if let Some(link) = shared {
        return Err(PdfStructureFault::SharedLink { link });
    }
    Ok(named)
}

/// For each page, the element that names each marked-content identifier that the page uses, up
/// to the last one, when exactly one child names each and every child names a used one.
fn owners(
    nodes: &[PdfStructNode],
    used: &[Vec<bool>],
) -> Result<Vec<Vec<Option<usize>>>, PdfStructureFault> {
    let mut owners: Vec<Vec<Option<usize>>> = used.iter().map(|_| Vec::new()).collect();
    for (index, node) in nodes.iter().enumerate() {
        for child in &node.children {
            let PdfStructChild::Content { page, mcid } = *child else {
                continue;
            };
            let missing = PdfStructureFault::MissingContent { page, mcid };
            let page_used = used
                .get(page)
                .ok_or(PdfStructureFault::MissingPage { page })?;
            let at = usize::try_from(mcid).map_err(|_| missing)?;
            if !page_used.get(at).copied().unwrap_or(false) {
                return Err(missing);
            }
            let page_owners = owners
                .get_mut(page)
                .ok_or(PdfStructureFault::MissingPage { page })?;
            if page_owners.len() <= at {
                page_owners.resize(at + 1, None);
            }
            let slot = page_owners.get_mut(at).ok_or(missing)?;
            if slot.is_some() {
                return Err(PdfStructureFault::SharedContent { page, mcid });
            }
            *slot = Some(index);
        }
    }
    Ok(owners)
}

/// The mark of each item of page `page` from its tags, when one element names each
/// marked-content identifier that the tags give.
fn marks(
    page: usize,
    tags: &[PdfItemTag],
    owners: &[Option<usize>],
) -> Result<Vec<ItemMark>, PdfStructureFault> {
    tags.iter()
        .map(|tag| match *tag {
            PdfItemTag::Unmarked => Ok(ItemMark::Unmarked),
            PdfItemTag::Artifact(kind) => Ok(ItemMark::Artifact(kind)),
            PdfItemTag::Group => Ok(ItemMark::Group),
            PdfItemTag::Content { mcid } => {
                let owned = usize::try_from(mcid)
                    .ok()
                    .and_then(|at| owners.get(at).copied().flatten())
                    .is_some();
                if !owned {
                    return Err(PdfStructureFault::UnownedContent { page, mcid });
                }
                Ok(ItemMark::Content {
                    mcid: mcid_number(page, mcid)?,
                })
            }
        })
        .collect()
}

/// A marked-content identifier as the PDF writes it.
fn mcid_number(page: usize, mcid: u32) -> Result<i32, PdfStructureFault> {
    i32::try_from(mcid).map_err(|_| PdfStructureFault::McidRange { page, mcid })
}
