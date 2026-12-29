//! The logical structure of a tagged PDF (ISO 32000-1, 14.7 and 14.8): the language of the
//! document's text, a tree of structure elements, and the tags that make each item of a page the
//! content of one element or an artifact.

use std::fmt;
use std::io::Write;

use f_office_paint::{Group, Item, Page};
use f_office_units::Length;
use pdf_writer::types::{ArtifactAttachment, ArtifactSubtype, ArtifactType, StructRole};
use pdf_writer::writers::{RoleMap, StructChildren, StructTreeRoot};
use pdf_writer::{Chunk, Content, Finish, Name, Null, Rect, Ref, TextStr};

use crate::Error;
use crate::navigation::{PdfLink, PdfRect, annotation_rect, link_pdf_rect};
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
    /// For each page, counted from 0, the sequence of each marked-content identifier that its
    /// tags use, by the identifier. A page whose list is empty, or that has no list, opens each
    /// of its sequences with the default [`PdfSequence`].
    pub sequences: Vec<Vec<PdfSequence>>,
}

impl PdfStructure {
    /// Creates a structure with the language of the document's text `lang`, the structure
    /// elements `nodes` and, for each page, the tags of its items `page_tags`, whose sequences
    /// open with the default [`PdfSequence`].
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
            sequences: Vec::new(),
        }
    }

    /// The structure with, for each page, the sequence of each marked-content identifier that
    /// its tags use, by the identifier, `sequences`.
    #[must_use]
    pub fn with_sequences(self, sequences: Vec<Vec<PdfSequence>>) -> Self {
        Self { sequences, ..self }
    }
}

/// How a marked-content sequence of a structure element's content opens: its tag and the
/// language of its text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PdfSequence {
    /// The tag that opens the sequence.
    pub tag: PdfSequenceTag,
    /// The language of the sequence's text, as a language tag such as `en-US`, which its
    /// property list's `/Lang` gives after its `/MCID`.
    pub lang: Option<String>,
}

impl PdfSequence {
    /// A sequence of the tag `tag` whose text is in the language `lang`.
    #[must_use]
    pub const fn new(tag: PdfSequenceTag, lang: Option<String>) -> Self {
        Self { tag, lang }
    }
}

/// The tag of a marked-content sequence of a structure element's content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PdfSequenceTag {
    /// `/Span`, the tag of a sequence that shows text.
    #[default]
    Span,
    /// `/P`, the tag of a sequence that shows a picture or a drawing.
    P,
}

impl PdfSequenceTag {
    const fn name(self) -> Name<'static> {
        match self {
            Self::Span => Name(b"Span"),
            Self::P => Name(b"P"),
        }
    }
}

/// One structure element: its role, its children in reading order and what it states of its
/// content.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfStructNode {
    /// The element's structure type, which its `/S` gives.
    pub role: PdfStructRole,
    /// The element's children in reading order: other elements and marked-content sequences.
    pub children: Vec<PdfStructChild>,
    /// The language of the element's text, as a language tag such as `en`, which its `/Lang`
    /// gives.
    pub lang: Option<String>,
    /// The alternate description of the element's content, such as a picture's, which its
    /// `/Alt` gives.
    pub alt: Option<String>,
    /// The box that the element's content takes on a page, which a layout attribute with the
    /// placement `/Block` gives.
    pub bbox: Option<PdfBox>,
}

impl PdfStructNode {
    /// Creates a structure element of the role `role` with the children `children`.
    #[must_use]
    pub const fn new(role: PdfStructRole, children: Vec<PdfStructChild>) -> Self {
        Self {
            role,
            children,
            lang: None,
            alt: None,
            bbox: None,
        }
    }

    /// The element with the language of its text `lang`.
    #[must_use]
    pub fn with_lang(self, lang: String) -> Self {
        Self {
            lang: Some(lang),
            ..self
        }
    }

    /// The element with the alternate description of its content `alt`.
    #[must_use]
    pub fn with_alt(self, alt: String) -> Self {
        Self {
            alt: Some(alt),
            ..self
        }
    }

    /// The element whose content takes the box `bbox`.
    #[must_use]
    pub fn with_bbox(self, bbox: PdfBox) -> Self {
        Self {
            bbox: Some(bbox),
            ..self
        }
    }
}

/// A box on one page of the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfBox {
    /// The page, counted from 0.
    pub page: usize,
    /// The box, from the page's top left corner.
    pub rect: PdfRect,
}

impl PdfBox {
    /// The box `rect` on the page `page`.
    #[must_use]
    pub const fn new(page: usize, rect: PdfRect) -> Self {
        Self { page, rect }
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
    /// A note.
    Note,
    /// A footnote: the type `Footnote`, which the role map gives the standard role `Note`.
    Footnote,
    /// An endnote: the type `Endnote`, which the role map gives the standard role `Note`.
    Endnote,
}

/// The role map of the structure tree root, as Word for Windows writes it in every tagged PDF:
/// each structure type of its own with the standard role that stands for it.
const ROLE_MAP: [(&[u8], StructRole); 19] = [
    (b"Annotation", StructRole::Sect),
    (b"Artifact", StructRole::Sect),
    (b"Chart", StructRole::Sect),
    (b"Chartsheet", StructRole::Part),
    (b"CommentAnchor", StructRole::Span),
    (b"Diagram", StructRole::Figure),
    (b"Dialogsheet", StructRole::Part),
    (b"Endnote", StructRole::Note),
    (b"Footer", StructRole::Sect),
    (b"Footnote", StructRole::Note),
    (b"Header", StructRole::Sect),
    (b"InlineShape", StructRole::Sect),
    (b"Macrosheet", StructRole::Part),
    (b"Notes", StructRole::Sect),
    (b"Slide", StructRole::Sect),
    (b"Textbox", StructRole::Sect),
    (b"Title", StructRole::H1),
    (b"Workbook", StructRole::Document),
    (b"Worksheet", StructRole::Part),
];

/// How an element's `/S` names its structure type: a standard one, or one of the role map.
enum StructKind {
    Standard(StructRole),
    Mapped(&'static [u8]),
}

impl PdfStructRole {
    /// The structure type that the element's `/S` names.
    const fn kind(self) -> StructKind {
        match self {
            Self::Footnote => StructKind::Mapped(b"Footnote"),
            Self::Endnote => StructKind::Mapped(b"Endnote"),
            standard => StructKind::Standard(standard.struct_role()),
        }
    }

    /// The standard role of the type, which the role map gives a mapped one.
    const fn struct_role(self) -> StructRole {
        match self {
            Self::Footnote | Self::Endnote | Self::Note => StructRole::Note,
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
    /// A page's list of sequences is not empty and has no sequence for a marked-content
    /// identifier that its tags use.
    MissingSequence {
        /// The page, counted from 0.
        page: usize,
        /// The identifier.
        mcid: u32,
    },
    /// The language of a marked-content sequence is an empty string.
    EmptySequenceLanguage {
        /// The page, counted from 0.
        page: usize,
        /// The identifier.
        mcid: u32,
    },
    /// The language of an element's text is an empty string.
    EmptyNodeLanguage {
        /// The element.
        node: PdfStructId,
    },
    /// The box of an element's content has no area, or lies on a page that the display list
    /// does not have.
    EmptyBox {
        /// The element.
        node: PdfStructId,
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
            Self::MissingSequence { page, mcid } => write!(
                f,
                "page {page} has sequences but none for its marked content {mcid}"
            ),
            Self::EmptySequenceLanguage { page, mcid } => write!(
                f,
                "the language of marked content {mcid} of page {page} is empty"
            ),
            Self::EmptyNodeLanguage { node } => write!(
                f,
                "the language of structure element {} is empty",
                node.index()
            ),
            Self::EmptyBox { node } => write!(
                f,
                "the box of structure element {} has no area on a page of the display list",
                node.index()
            ),
        }
    }
}

impl std::error::Error for PdfStructureFault {}

/// What one item of a tagged page has around it in the content stream: for a group whose items
/// have marks of their own, those marks follow its mark, in the order of the page's tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemMark<'s> {
    Unmarked,
    Artifact(PdfArtifactKind),
    Content {
        mcid: i32,
        tag: PdfSequenceTag,
        lang: Option<&'s str>,
    },
    Group,
}

impl ItemMark<'_> {
    /// Opens the marked-content sequence of the mark, or nothing for an unmarked item and for a
    /// group whose items have marks of their own. The sequence of a structure element's content
    /// takes its tag, whatever the element's role, and names its language after its identifier,
    /// as Word for Windows writes it.
    pub(crate) fn open(self, content: &mut Content) {
        match self {
            Self::Unmarked | Self::Group => {}
            Self::Artifact(kind) => kind.open(content),
            Self::Content { mcid, tag, lang } => {
                let mut mark = content.begin_marked_content_with_properties(tag.name());
                let mut properties = mark.properties();
                properties.identify(mcid);
                if let Some(lang) = lang {
                    properties.pair(Name(b"Lang"), TextStr(lang));
                }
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
    marks: Vec<Vec<ItemMark<'s>>>,
    /// The height of each page, from which the boxes of elements take their places.
    page_heights: Vec<Length>,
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
        if structure.sequences.len() > pages.len() {
            return Err(PdfStructureFault::MissingPage { page: pages.len() });
        }
        let parents = parents(&structure.nodes)?;
        let page_heights: Vec<Length> = pages.iter().map(Page::height).collect();
        node_statements(&structure.nodes, &page_heights)?;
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
            .map(|(page, (tags, owners))| {
                let sequences = structure.sequences.get(page).map_or(&[][..], Vec::as_slice);
                marks(page, tags, owners, sequences)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let links = named_links(&structure.nodes, links, &page_heights)?;
        Ok(Self {
            structure,
            marks,
            page_heights,
            owners,
            parents,
            links,
            page_count: pages.len(),
        })
    }

    /// The marks of the items of page `page` in the order of its tags, or nothing for a page
    /// without marks.
    pub(crate) fn page_marks(&self, page: usize) -> &[ItemMark<'s>] {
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
        let root = pdf.alloc();
        let refs = TreeRefs {
            root,
            nodes: nodes.iter().map(|_| pdf.alloc()).collect(),
            pages: page_refs,
            annotations,
        };
        for (index, (node, &parent)) in nodes.iter().zip(&self.parents).enumerate() {
            self.emit_element(&refs, index, node, parent, pdf)?;
        }
        self.emit_root(&refs, pdf)?;
        Ok(Some(root))
    }

    /// Writes the element `node` at the place `index` of the elements, the child of the element
    /// at the place `parent` or of the root, with the layout attribute of its box when it has
    /// one.
    fn emit_element<W: Write>(
        &self,
        refs: &TreeRefs<'_>,
        index: usize,
        node: &PdfStructNode,
        parent: Option<usize>,
        pdf: &mut StreamPdf<'_, W>,
    ) -> Result<(), Error> {
        let id = refs.node(index)?;
        let parent = parent.map_or(Ok(refs.root), |parent| refs.node(parent))?;
        let layout = match node.bbox {
            Some(bbox) => {
                let rect = box_rect(bbox, &self.page_heights).ok_or(Error::Structure(
                    PdfStructureFault::EmptyBox {
                        node: PdfStructId(index),
                    },
                ))?;
                Some((pdf.alloc(), pdf.alloc(), rect))
            }
            None => None,
        };
        let mut chunk = Chunk::new();
        let mut element = chunk.struct_element(id);
        match node.role.kind() {
            StructKind::Standard(role) => element.kind(role),
            StructKind::Mapped(name) => element.custom_kind(Name(name)),
        };
        element.parent(parent);
        if let Some((attributes, _, _)) = layout {
            element.pair(Name(b"A"), attributes);
        }
        if let Some(alt) = &node.alt {
            element.alt(TextStr(alt));
        }
        if let Some(lang) = &node.lang {
            element.lang(TextStr(lang));
        }
        let mut children = element.children();
        self.write_children(refs, node, &mut children)?;
        children.finish();
        element.finish();
        pdf.emit(id, &chunk)?;
        if let Some((attributes, bbox, rect)) = layout {
            emit_layout(pdf, (attributes, bbox), rect)?;
        }
        Ok(())
    }

    /// Writes the children of the element `node`: its elements, its marked content and the
    /// annotations of its links.
    fn write_children(
        &self,
        refs: &TreeRefs<'_>,
        node: &PdfStructNode,
        children: &mut StructChildren<'_>,
    ) -> Result<(), Error> {
        for child in &node.children {
            match *child {
                PdfStructChild::Node(child) => {
                    children.struct_element(refs.node(child.index())?);
                }
                PdfStructChild::Content { page, mcid } => {
                    children
                        .marked_content_ref()
                        .page(refs.page(page)?)
                        .marked_content_id(mcid_number(page, mcid).map_err(Error::Structure)?);
                }
                PdfStructChild::Link { link } => {
                    let (page, annotation) = self.named_link(refs, link)?;
                    children.object_ref().page(page).object(annotation);
                }
            }
        }
        Ok(())
    }

    /// The page and the annotation of the link at the place `link` of the navigation's links,
    /// which an element names.
    fn named_link(&self, refs: &TreeRefs<'_>, link: usize) -> Result<(Ref, Ref), Error> {
        let missing = || Error::Structure(PdfStructureFault::MissingLink { link });
        let at = self
            .links
            .binary_search_by_key(&link, |named| named.link)
            .map_err(|_| missing())?;
        let named = self.links.get(at).ok_or_else(missing)?;
        let annotation = refs
            .annotations
            .get(link)
            .copied()
            .flatten()
            .ok_or_else(missing)?;
        Ok((refs.page(named.page)?, annotation))
    }

    /// Writes the structure tree root with its parent tree, and the role map that it names.
    fn emit_root<W: Write>(
        &self,
        refs: &TreeRefs<'_>,
        pdf: &mut StreamPdf<'_, W>,
    ) -> Result<(), Error> {
        let role_map_ref = pdf.alloc();
        let mut chunk = Chunk::new();
        let mut root = chunk.indirect(refs.root).start::<StructTreeRoot>();
        root.child(refs.node(0)?);
        root.pair(Name(b"RoleMap"), role_map_ref);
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
                        Some(index) => elements.item(refs.node(*index)?),
                        None => elements.item(Null),
                    };
                }
            }
            for named in &self.links {
                let key = self.link_key(named.link).ok_or(Error::Structure(
                    PdfStructureFault::MissingLink { link: named.link },
                ))?;
                nums.item(key);
                nums.item(refs.node(named.element)?);
            }
        }
        let next_key = refs
            .pages
            .len()
            .checked_add(self.links.len())
            .and_then(|keys| i32::try_from(keys).ok())
            .ok_or_else(|| Error::Write("too many pages and links for PDF".into()))?;
        root.parent_tree_next_key(next_key);
        root.finish();
        pdf.emit(refs.root, &chunk)?;
        let mut chunk = Chunk::new();
        let mut role_map = chunk.indirect(role_map_ref).start::<RoleMap>();
        for (name, role) in ROLE_MAP {
            role_map.insert(Name(name), role);
        }
        role_map.finish();
        pdf.emit(role_map_ref, &chunk)
    }
}

/// The objects of a structure tree: its root, its elements in the order of the structure's
/// elements, the pages, and the link annotation of each link of the navigation that has one.
struct TreeRefs<'r> {
    root: Ref,
    nodes: Vec<Ref>,
    pages: &'r [Ref],
    annotations: &'r [Option<Ref>],
}

impl TreeRefs<'_> {
    /// The object of the element at the place `index`.
    fn node(&self, index: usize) -> Result<Ref, Error> {
        self.nodes
            .get(index)
            .copied()
            .ok_or(Error::Structure(PdfStructureFault::MissingNode {
                node: PdfStructId(index),
            }))
    }

    /// The object of page `page`.
    fn page(&self, page: usize) -> Result<Ref, Error> {
        self.pages
            .get(page)
            .copied()
            .ok_or(Error::Structure(PdfStructureFault::MissingPage { page }))
    }
}

/// Writes the layout attribute of an element's box as Word for Windows writes it: a dictionary
/// of its own at `attributes` with the placement `/Block`, which names the box `rect` as an
/// array of its own at `bbox`.
fn emit_layout<W: Write>(
    pdf: &mut StreamPdf<'_, W>,
    (attributes, bbox): (Ref, Ref),
    rect: Rect,
) -> Result<(), Error> {
    let mut chunk = Chunk::new();
    let mut dict = chunk.indirect(attributes).dict();
    dict.pair(Name(b"O"), Name(b"Layout"));
    dict.pair(Name(b"Placement"), Name(b"Block"));
    dict.pair(Name(b"BBox"), bbox);
    dict.finish();
    pdf.emit(attributes, &chunk)?;
    let mut chunk = Chunk::new();
    chunk
        .indirect(bbox)
        .array()
        .items([rect.x1, rect.y1, rect.x2, rect.y2]);
    pdf.emit(bbox, &chunk)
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

/// The mark of each item of page `page` from its tags and the sequences `sequences` of its
/// identifiers, when one element names each marked-content identifier that the tags give, and
/// `sequences` is empty or has a sequence with a language that is not empty for each of them.
fn marks<'s>(
    page: usize,
    tags: &[PdfItemTag],
    owners: &[Option<usize>],
    sequences: &'s [PdfSequence],
) -> Result<Vec<ItemMark<'s>>, PdfStructureFault> {
    tags.iter()
        .map(|tag| match *tag {
            PdfItemTag::Unmarked => Ok(ItemMark::Unmarked),
            PdfItemTag::Artifact(kind) => Ok(ItemMark::Artifact(kind)),
            PdfItemTag::Group => Ok(ItemMark::Group),
            PdfItemTag::Content { mcid } => {
                let at = usize::try_from(mcid).ok();
                let owned = at
                    .and_then(|at| owners.get(at).copied().flatten())
                    .is_some();
                if !owned {
                    return Err(PdfStructureFault::UnownedContent { page, mcid });
                }
                let (tag, lang) = if sequences.is_empty() {
                    (PdfSequenceTag::default(), None)
                } else {
                    let sequence = at
                        .and_then(|at| sequences.get(at))
                        .ok_or(PdfStructureFault::MissingSequence { page, mcid })?;
                    if sequence.lang.as_deref() == Some("") {
                        return Err(PdfStructureFault::EmptySequenceLanguage { page, mcid });
                    }
                    (sequence.tag, sequence.lang.as_deref())
                };
                Ok(ItemMark::Content {
                    mcid: mcid_number(page, mcid)?,
                    tag,
                    lang,
                })
            }
        })
        .collect()
}

/// Checks what the elements `nodes` state of their content on pages of the heights
/// `page_heights`: a language that is not empty, and a box with an area on one of the pages.
fn node_statements(
    nodes: &[PdfStructNode],
    page_heights: &[Length],
) -> Result<(), PdfStructureFault> {
    for (index, node) in nodes.iter().enumerate() {
        let id = PdfStructId(index);
        if node.lang.as_deref() == Some("") {
            return Err(PdfStructureFault::EmptyNodeLanguage { node: id });
        }
        if let Some(bbox) = node.bbox {
            box_rect(bbox, page_heights).ok_or(PdfStructureFault::EmptyBox { node: id })?;
        }
    }
    Ok(())
}

/// The box `bbox` in the coordinates of its page, from the heights of the pages
/// `page_heights`, when it lies on one of them and has an area.
fn box_rect(bbox: PdfBox, page_heights: &[Length]) -> Option<Rect> {
    let height = *page_heights.get(bbox.page)?;
    link_pdf_rect(bbox.rect, height)
}

/// A marked-content identifier as the PDF writes it.
fn mcid_number(page: usize, mcid: u32) -> Result<i32, PdfStructureFault> {
    i32::try_from(mcid).map_err(|_| PdfStructureFault::McidRange { page, mcid })
}
