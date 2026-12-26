//! Tests that write the sample display list with a logical structure and read the structure
//! tree, the parent tree and the marked content back with hayro's syntax reader.

use std::collections::HashMap;
use std::error::Error as _;

use f_office_fonts::FontDb;
use f_office_paint::DisplayList;
use f_office_paint::testing::carlito;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::content::TypedIter;
use hayro::hayro_syntax::content::ops::TypedInstruction;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as PdfName, ObjRef, Object, Stream, String as PdfString,
};

use super::{form_boxes, read, sample};
use crate::{
    Error, PdfArtifactKind, PdfItemTag, PdfNavigation, PdfStructChild, PdfStructId, PdfStructNode,
    PdfStructRole, PdfStructure, PdfStructureFault, write_pdf, write_pdf_with_structure,
    write_pdf_with_structure_to,
};

const LAYOUT: PdfItemTag = PdfItemTag::Artifact(PdfArtifactKind::Layout);
const PAGINATION: PdfItemTag = PdfItemTag::Artifact(PdfArtifactKind::Pagination);
const HEADER: PdfItemTag = PdfItemTag::Artifact(PdfArtifactKind::Header);
const FOOTER: PdfItemTag = PdfItemTag::Artifact(PdfArtifactKind::Footer);
const UNSTATED: PdfItemTag = PdfItemTag::Artifact(PdfArtifactKind::Unstated);

fn untagged(list: &DisplayList, fonts: &FontDb) -> Vec<u8> {
    write_pdf(list, fonts).unwrap().value
}

fn tagged(list: &DisplayList, fonts: &FontDb, structure: &PdfStructure) -> Result<Vec<u8>, Error> {
    write_pdf_with_structure(list, fonts, &PdfNavigation::default(), structure)
        .map(|written| written.value)
}

fn node(role: PdfStructRole, children: Vec<PdfStructChild>) -> PdfStructNode {
    PdfStructNode::new(role, children)
}

fn kid(index: usize) -> PdfStructChild {
    PdfStructChild::Node(PdfStructId::new(index))
}

fn content(page: usize, mcid: u32) -> PdfStructChild {
    PdfStructChild::Content { page, mcid }
}

fn tag(mcid: u32) -> PdfItemTag {
    PdfItemTag::Content { mcid }
}

/// The structure of the sample's two pages: a heading and a paragraph of two runs on the first
/// page, with its rule as a layout artifact, and a list item of two sequences on the second, with
/// its first rectangle as a running header.
fn sample_structure() -> PdfStructure {
    use PdfStructRole::{Document, H1, L, LI, P};
    PdfStructure::new(
        Some("en-US".to_owned()),
        vec![
            node(Document, vec![kid(1), kid(2), kid(3)]),
            node(H1, vec![content(0, 0)]),
            node(P, vec![content(0, 1)]),
            node(L, vec![kid(4)]),
            node(LI, vec![content(1, 0), content(1, 1)]),
        ],
        vec![
            vec![tag(0), LAYOUT, tag(1), tag(1)],
            vec![HEADER, tag(0), tag(1)],
        ],
    )
}

/// One marked-content sequence at the top level of a page's content stream.
#[derive(Debug, PartialEq, Eq)]
struct Sequence {
    tag: String,
    /// Whether the sequence has a property list (`BDC`), not only a tag (`BMC`).
    listed: bool,
    mcid: Option<i32>,
    /// The `/Type` of an artifact's property list.
    artifact: Option<String>,
    /// The `/Subtype` of an artifact's property list.
    subtype: Option<String>,
    /// The edges of the page that an artifact's property list names as `/Attached`.
    attached: Vec<String>,
}

/// A sequence with a property list that gives at most an identifier and an artifact's type.
fn sequence(tag: &str, mcid: Option<i32>, artifact: Option<&str>) -> Sequence {
    Sequence {
        tag: tag.to_owned(),
        listed: true,
        mcid,
        artifact: artifact.map(str::to_owned),
        subtype: None,
        attached: Vec::new(),
    }
}

/// The sequence of a running header or footer: a pagination artifact of the subtype `subtype`,
/// attached to the page's edge `edge`.
fn running(subtype: &str, edge: &str) -> Sequence {
    Sequence {
        subtype: Some(subtype.to_owned()),
        attached: vec![edge.to_owned()],
        ..sequence("Artifact", None, Some("Pagination"))
    }
}

/// The sequence of an artifact without a property list.
fn unstated() -> Sequence {
    Sequence {
        listed: false,
        ..sequence("Artifact", None, None)
    }
}

/// A child of a structure element as a reader finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Child {
    Element(ObjRef),
    Content { page: ObjRef, mcid: i32 },
}

/// A structure element as a reader finds it.
struct Element {
    role: String,
    parent: ObjRef,
    children: Vec<Child>,
}

/// A page as a reader finds it.
struct FoundPage {
    id: ObjRef,
    struct_parents: Option<i32>,
    tabs: Option<String>,
    sequences: Vec<Sequence>,
    /// Whether the page paints its drawing as the form `Fm0`.
    form: bool,
}

/// What a reader finds of the structure of a PDF.
#[derive(Default)]
struct Found {
    lang: Option<String>,
    marked: Option<bool>,
    tree_root: Option<ObjRef>,
    root_element: Option<ObjRef>,
    parent_tree: HashMap<i32, Vec<Option<ObjRef>>>,
    next_key: Option<i32>,
    elements: HashMap<ObjRef, Element>,
    pages: Vec<FoundPage>,
}

/// What a page's dictionary and content stream give: whether it paints the form `Fm0`, its key
/// in the parent tree, its tab order and its count of marked-content sequences.
type PageEntries<'a> = (bool, Option<i32>, Option<&'a str>, usize);

/// A page that a PDF without a structure writes.
const UNTAGGED_PAGE: PageEntries<'static> = (true, None, None, 0);

impl Found {
    /// The catalog's language, its mark of a tagged PDF and whether it names a structure tree
    /// root.
    fn catalog(&self) -> (Option<&str>, Option<bool>, bool) {
        (self.lang.as_deref(), self.marked, self.tree_root.is_some())
    }

    fn page_entries(&self) -> Vec<PageEntries<'_>> {
        self.pages
            .iter()
            .map(|page| {
                let tabs = page.tabs.as_deref();
                (page.form, page.struct_parents, tabs, page.sequences.len())
            })
            .collect()
    }
}

fn name(dict: &Dict<'_>, key: &[u8]) -> Option<String> {
    dict.get::<PdfName<'_>>(key)
        .map(|name| name.as_str().to_owned())
}

/// The marked-content sequences at the top level of a content stream, which must all end.
fn sequences(content: &[u8]) -> Vec<Sequence> {
    let mut operations = TypedIter::new(content);
    let mut depth = 0_usize;
    let mut found = Vec::new();
    while let Some(operation) = operations.next() {
        match operation {
            TypedInstruction::BeginMarkedContentWithProperties(begin) => {
                if depth == 0 {
                    let properties = begin.1.clone().into_dict().unwrap();
                    let attached = properties.get::<Array<'_>>(b"Attached");
                    found.push(Sequence {
                        tag: begin.0.as_str().to_owned(),
                        listed: true,
                        mcid: properties.get::<i32>(b"MCID"),
                        artifact: name(&properties, b"Type"),
                        subtype: name(&properties, b"Subtype"),
                        attached: attached.map_or_else(Vec::new, |edges| {
                            edges
                                .iter::<PdfName<'_>>()
                                .map(|edge| edge.as_str().to_owned())
                                .collect()
                        }),
                    });
                }
                depth += 1;
            }
            TypedInstruction::BeginMarkedContent(begin) => {
                if depth == 0 {
                    found.push(Sequence {
                        listed: false,
                        ..sequence(begin.0.as_str(), None, None)
                    });
                }
                depth += 1;
            }
            TypedInstruction::EndMarkedContent(_) => depth = depth.checked_sub(1).unwrap(),
            _ => {}
        }
    }
    assert_eq!(depth, 0, "a marked-content sequence does not end");
    found
}

fn found_page(id: ObjRef, page: &Dict<'_>) -> FoundPage {
    let stream = page.get::<Stream<'_>>(b"Contents").unwrap();
    let form = page
        .get::<Dict<'_>>(b"Resources")
        .and_then(|resources| resources.get::<Dict<'_>>(b"XObject"))
        .is_some_and(|objects| objects.contains_key(b"Fm0"));
    FoundPage {
        id,
        struct_parents: page.get::<i32>(b"StructParents"),
        tabs: name(page, b"Tabs"),
        sequences: sequences(&stream.decoded().unwrap()),
        form,
    }
}

fn found_child(child: MaybeRef<Object<'_>>) -> Child {
    match child {
        MaybeRef::Ref(element) => Child::Element(element),
        MaybeRef::NotRef(object) => {
            let reference = object.into_dict().unwrap();
            assert_eq!(name(&reference, b"Type").as_deref(), Some("MCR"));
            Child::Content {
                page: reference.get_ref(b"Pg").unwrap(),
                mcid: reference.get::<i32>(b"MCID").unwrap(),
            }
        }
    }
}

/// Reads the structure of `bytes`: the catalog's entries, the pages, the parent tree and every
/// element under the root.
fn found(bytes: &[u8]) -> Found {
    let pdf = Pdf::new(bytes.to_vec()).unwrap();
    let xref = pdf.xref();
    let catalog = xref.get::<Dict<'_>>(xref.root_id()).unwrap();
    let kids = catalog
        .get::<Dict<'_>>(b"Pages")
        .unwrap()
        .get::<Array<'_>>(b"Kids")
        .unwrap();
    let pages = kids
        .raw_iter()
        .map(|kid| {
            let id = kid.as_obj_ref().unwrap();
            found_page(id, &xref.get::<Dict<'_>>(id.into()).unwrap())
        })
        .collect();
    let mut found = Found {
        lang: catalog
            .get::<PdfString<'_>>(b"Lang")
            .map(|lang| String::from_utf8(lang.as_bytes().to_vec()).unwrap()),
        marked: catalog
            .get::<Dict<'_>>(b"MarkInfo")
            .and_then(|info| info.get::<bool>(b"Marked")),
        tree_root: catalog.get_ref(b"StructTreeRoot"),
        pages,
        ..Found::default()
    };
    let Some(tree_root) = found.tree_root else {
        return found;
    };
    let root = xref.get::<Dict<'_>>(tree_root.into()).unwrap();
    assert_eq!(name(&root, b"Type").as_deref(), Some("StructTreeRoot"));
    found.root_element = root.get_ref(b"K");
    found.next_key = root.get::<i32>(b"ParentTreeNextKey");
    let nums = root
        .get::<Dict<'_>>(b"ParentTree")
        .unwrap()
        .get::<Array<'_>>(b"Nums")
        .unwrap();
    let mut entries = nums.flex_iter();
    while let Some(key) = entries.next::<i32>() {
        let elements = entries.next::<Array<'_>>().unwrap();
        let owners = elements
            .raw_iter()
            .map(|entry| entry.as_obj_ref())
            .collect();
        found.parent_tree.insert(key, owners);
    }
    let mut stack: Vec<ObjRef> = found.root_element.into_iter().collect();
    while let Some(id) = stack.pop() {
        let element = xref.get::<Dict<'_>>(id.into()).unwrap();
        assert_eq!(name(&element, b"Type").as_deref(), Some("StructElem"));
        let children: Vec<Child> = element
            .get::<Array<'_>>(b"K")
            .unwrap()
            .raw_iter()
            .map(found_child)
            .collect();
        stack.extend(children.iter().filter_map(|child| match *child {
            Child::Element(element) => Some(element),
            Child::Content { .. } => None,
        }));
        let found_element = Element {
            role: name(&element, b"S").unwrap(),
            parent: element.get_ref(b"P").unwrap(),
            children,
        };
        assert!(found.elements.insert(id, found_element).is_none());
    }
    found
}

/// The object of the element that holds the marked content `mcid` of the page `page`.
fn holder(found: &Found, page: ObjRef, mcid: i32) -> Option<ObjRef> {
    let holders: Vec<ObjRef> = found
        .elements
        .iter()
        .filter(|(_, element)| element.children.contains(&Child::Content { page, mcid }))
        .map(|(&id, _)| id)
        .collect();
    assert!(holders.len() <= 1, "{holders:?}");
    holders.first().copied()
}

/// Without a structure, and with the default one, the PDF has the same bytes, no structure and
/// no marked content, and each page paints its drawing as a form.
#[test]
fn writes_the_same_bytes_without_a_structure() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let plain = untagged(&list, &fonts);
    assert_eq!(
        tagged(&list, &fonts, &PdfStructure::default()).unwrap(),
        plain
    );
    let empty_tags = PdfStructure::new(None, Vec::new(), vec![Vec::new(), Vec::new()]);
    assert_eq!(tagged(&list, &fonts, &empty_tags).unwrap(), plain);
    let found = found(&plain);
    assert_eq!(found.catalog(), (None, None, false));
    assert_eq!(found.page_entries(), [UNTAGGED_PAGE, UNTAGGED_PAGE]);
}

/// A language alone changes only the catalog: every byte before it stays.
#[test]
fn writes_the_language_in_the_catalog_only() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let plain = untagged(&list, &fonts);
    let structure = PdfStructure::new(Some("tr-TR".to_owned()), Vec::new(), Vec::new());
    let with_lang = tagged(&list, &fonts, &structure).unwrap();
    let catalog = b"/Type /Catalog";
    let catalog_at = plain.windows(catalog.len()).position(|w| w == catalog);
    let first_difference = plain.iter().zip(&with_lang).position(|(a, b)| a != b);
    assert!(
        first_difference > catalog_at,
        "{first_difference:?} {catalog_at:?}"
    );
    let found = found(&with_lang);
    assert_eq!(found.catalog(), (Some("tr-TR"), None, false));
    assert_eq!(found.page_entries(), [UNTAGGED_PAGE, UNTAGGED_PAGE]);
}

/// A structure with elements makes a tagged PDF: the catalog marks it and names the structure
/// tree root and the language, and each page gives its key in the parent tree and its tab order
/// along the structure.
#[test]
fn marks_a_tagged_pdf_with_its_structure_tree_root() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let found = found(&tagged(&list, &fonts, &sample_structure()).unwrap());
    assert_eq!(found.catalog(), (Some("en-US"), Some(true), true));
    assert_eq!(found.next_key, Some(2));
    // A tagged page has its drawing in its own content stream, not in a form.
    let pages = [
        (false, Some(0), Some("S"), 3),
        (false, Some(1), Some("S"), 3),
    ];
    assert_eq!(found.page_entries(), pages);
}

/// Items of one identifier that follow one another share one sequence, an artifact's sequence
/// gives its kind, and each sequence of an element's content takes the tag `Span`, whatever the
/// element's role.
#[test]
fn wraps_the_items_of_each_identifier_in_one_span_sequence() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let found = found(&tagged(&list, &fonts, &sample_structure()).unwrap());
    let first = [
        sequence("Span", Some(0), None),
        sequence("Artifact", None, Some("Layout")),
        sequence("Span", Some(1), None),
    ];
    let second = [
        running("Header", "Top"),
        sequence("Span", Some(0), None),
        sequence("Span", Some(1), None),
    ];
    assert_eq!(found.pages[0].sequences, first);
    assert_eq!(found.pages[1].sequences, second);
}

/// Each kind of artifact writes its own form: a running header or footer a pagination artifact
/// of its subtype attached to its edge of the page, an artifact of no stated kind a sequence
/// without a property list, and the others their type alone. Artifacts of one kind that follow
/// one another share one sequence.
#[test]
fn writes_each_kind_of_artifact_in_its_form() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let structure = PdfStructure::new(
        None,
        vec![node(PdfStructRole::Document, Vec::new())],
        vec![
            vec![UNSTATED, FOOTER, LAYOUT, PAGINATION],
            vec![HEADER, UNSTATED, UNSTATED],
        ],
    );
    let found = found(&tagged(&list, &fonts, &structure).unwrap());
    let first = [
        unstated(),
        running("Footer", "Bottom"),
        sequence("Artifact", None, Some("Layout")),
        sequence("Artifact", None, Some("Pagination")),
    ];
    assert_eq!(found.pages[0].sequences, first);
    assert_eq!(
        found.pages[1].sequences,
        [running("Header", "Top"), unstated()]
    );
}

/// Each element names its role and its parent, each parent names it back as a child, and the
/// root's parent is the structure tree root.
#[test]
fn links_each_element_with_its_parent_both_ways() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let found = found(&tagged(&list, &fonts, &sample_structure()).unwrap());
    let root = found.root_element.unwrap();
    assert_eq!(found.elements[&root].parent, found.tree_root.unwrap());
    let mut roles: Vec<&str> = found.elements.values().map(|e| e.role.as_str()).collect();
    roles.sort_unstable();
    assert_eq!(roles, ["Document", "H1", "L", "LI", "P"]);
    for (&id, element) in &found.elements {
        if id == root {
            continue;
        }
        let parent = &found.elements[&element.parent];
        let named = parent.children.iter().filter(|&&c| c == Child::Element(id));
        assert_eq!(named.count(), 1);
    }
    let document = &found.elements[&root];
    let order: Vec<&str> = document
        .children
        .iter()
        .map(|child| match *child {
            Child::Element(id) => found.elements[&id].role.as_str(),
            Child::Content { .. } => "content",
        })
        .collect();
    assert_eq!(order, ["H1", "P", "L"]);
}

/// The parent tree gives, for each page's key and each identifier in the page's content
/// stream, the element whose child names that page and identifier, and nothing else.
#[test]
fn maps_each_identifier_of_each_page_to_its_element_in_the_parent_tree() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let found = found(&tagged(&list, &fonts, &sample_structure()).unwrap());
    let mut keys: Vec<i32> = found.parent_tree.keys().copied().collect();
    keys.sort_unstable();
    assert_eq!(keys, [0, 1]);
    for page in &found.pages {
        let key = page.struct_parents.unwrap();
        let owners = &found.parent_tree[&key];
        let mcids: Vec<i32> = page.sequences.iter().filter_map(|s| s.mcid).collect();
        assert_eq!(owners.len(), mcids.len());
        for mcid in mcids {
            let owner = owners[usize::try_from(mcid).unwrap()];
            assert_eq!(
                owner,
                holder(&found, page.id, mcid),
                "page {key} mcid {mcid}"
            );
            assert!(owner.is_some());
        }
    }
    let list_item = found
        .elements
        .iter()
        .find(|(_, element)| element.role == "LI")
        .map(|(&id, _)| id);
    assert_eq!(found.parent_tree[&1], [list_item, list_item]);
}

/// The marked content leaves the drawing as it was: a reader shows the same glyphs and fills.
#[test]
fn draws_a_tagged_page_as_the_untagged_page() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let plain = untagged(&list, &fonts);
    let marked = tagged(&list, &fonts, &sample_structure()).unwrap();
    assert_eq!(form_boxes(&plain).len(), 2);
    assert_eq!(form_boxes(&marked), Vec::<Vec<f64>>::new());
    for (plain, marked) in read(&plain).iter().zip(&read(&marked)) {
        assert_eq!(plain.size, marked.size);
        assert_eq!(plain.shown, marked.shown);
        assert_eq!(plain.filled, marked.filled);
        assert_eq!(plain.stroked, marked.stroked);
    }
}

/// A page without tags keeps its form and has no key in the parent tree, beside a tagged page.
#[test]
fn tags_only_the_pages_with_tags() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let structure = PdfStructure::new(
        None,
        vec![
            node(PdfStructRole::Document, vec![kid(1)]),
            node(PdfStructRole::P, vec![content(1, 0)]),
        ],
        vec![
            Vec::new(),
            vec![PdfItemTag::Unmarked, tag(0), PdfItemTag::Unmarked],
        ],
    );
    let found = found(&tagged(&list, &fonts, &structure).unwrap());
    assert_eq!(found.catalog(), (None, Some(true), true));
    let pages = [UNTAGGED_PAGE, (false, Some(1), Some("S"), 1)];
    assert_eq!(found.page_entries(), pages);
    assert_eq!(found.pages[1].sequences, [sequence("Span", Some(0), None)]);
    assert_eq!(found.parent_tree.keys().collect::<Vec<_>>(), [&1]);
}

/// The fault of each structure that does not fit the sample, which the writer gives before it
/// writes a byte.
fn fault(structure: &PdfStructure) -> PdfStructureFault {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let mut out = Vec::new();
    let written = write_pdf_with_structure_to(
        &list,
        &fonts,
        &PdfNavigation::default(),
        structure,
        &mut out,
    );
    assert_eq!(out, Vec::<u8>::new());
    match written {
        Err(Error::Structure(fault)) => fault,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("the structure was written"),
    }
}

fn with(nodes: Vec<PdfStructNode>, page_tags: Vec<Vec<PdfItemTag>>) -> PdfStructure {
    PdfStructure::new(None, nodes, page_tags)
}

#[test]
fn refuses_an_empty_language() {
    let structure = PdfStructure::new(Some(String::new()), Vec::new(), Vec::new());
    assert_eq!(fault(&structure), PdfStructureFault::EmptyLanguage);
}

#[test]
fn refuses_tags_and_content_of_a_page_that_is_not_there() {
    let tags = with(Vec::new(), vec![Vec::new(), Vec::new(), vec![tag(0)]]);
    assert_eq!(fault(&tags), PdfStructureFault::MissingPage { page: 2 });
    let nodes = with(
        vec![node(PdfStructRole::P, vec![content(5, 0)])],
        Vec::new(),
    );
    assert_eq!(fault(&nodes), PdfStructureFault::MissingPage { page: 5 });
}

#[test]
fn refuses_tags_that_do_not_match_the_items() {
    let structure = with(Vec::new(), vec![vec![tag(0), tag(0)]]);
    assert_eq!(fault(&structure), PdfStructureFault::TagCount { page: 0 });
}

#[test]
fn refuses_an_identifier_not_below_the_count_of_items() {
    let unmarked = PdfItemTag::Unmarked;
    let structure = with(Vec::new(), vec![vec![tag(4), unmarked, unmarked, unmarked]]);
    let range = PdfStructureFault::McidRange { page: 0, mcid: 4 };
    assert_eq!(fault(&structure), range);
}

#[test]
fn refuses_an_identifier_whose_items_do_not_follow_one_another() {
    let nodes = vec![node(PdfStructRole::P, vec![content(0, 0), content(0, 1)])];
    let structure = with(nodes, vec![vec![tag(0), tag(1), tag(0), LAYOUT]]);
    let split = PdfStructureFault::SplitContent { page: 0, mcid: 0 };
    assert_eq!(fault(&structure), split);
}

#[test]
fn refuses_marked_content_that_no_element_or_two_elements_hold() {
    let tags = vec![vec![tag(0), LAYOUT, LAYOUT, LAYOUT]];
    let none = with(vec![node(PdfStructRole::P, Vec::new())], tags.clone());
    let unowned = PdfStructureFault::UnownedContent { page: 0, mcid: 0 };
    assert_eq!(fault(&none), unowned);
    let without_nodes = with(Vec::new(), tags.clone());
    assert_eq!(fault(&without_nodes), unowned);
    let two = with(
        vec![
            node(PdfStructRole::Document, vec![kid(1), kid(2)]),
            node(PdfStructRole::P, vec![content(0, 0)]),
            node(PdfStructRole::P, vec![content(0, 0)]),
        ],
        tags,
    );
    let shared = PdfStructureFault::SharedContent { page: 0, mcid: 0 };
    assert_eq!(fault(&two), shared);
}

#[test]
fn refuses_an_element_that_holds_marked_content_that_no_item_has() {
    let structure = with(
        vec![node(PdfStructRole::P, vec![content(0, 3)])],
        vec![vec![tag(0), LAYOUT, LAYOUT, LAYOUT]],
    );
    let missing = PdfStructureFault::MissingContent { page: 0, mcid: 3 };
    assert_eq!(fault(&structure), missing);
}

#[test]
fn refuses_a_child_that_is_not_an_element_of_the_structure() {
    let structure = with(
        vec![node(PdfStructRole::Document, vec![kid(9)])],
        Vec::new(),
    );
    let missing = PdfStructureFault::MissingNode {
        node: PdfStructId::new(9),
    };
    assert_eq!(fault(&structure), missing);
}

#[test]
fn refuses_an_element_with_two_parents_and_a_root_with_one() {
    let twice = with(
        vec![
            node(PdfStructRole::Document, vec![kid(1), kid(1)]),
            node(PdfStructRole::P, Vec::new()),
        ],
        Vec::new(),
    );
    let one = PdfStructId::new(1);
    assert_eq!(fault(&twice), PdfStructureFault::SharedNode { node: one });
    let root_as_child = with(
        vec![
            node(PdfStructRole::Document, vec![kid(1)]),
            node(PdfStructRole::Sect, vec![kid(0)]),
        ],
        Vec::new(),
    );
    let root = PdfStructId::new(0);
    assert_eq!(
        fault(&root_as_child),
        PdfStructureFault::SharedNode { node: root }
    );
}

#[test]
fn refuses_an_element_that_is_not_under_the_root() {
    let orphan = with(
        vec![
            node(PdfStructRole::Document, Vec::new()),
            node(PdfStructRole::P, Vec::new()),
        ],
        Vec::new(),
    );
    let one = PdfStructId::new(1);
    assert_eq!(
        fault(&orphan),
        PdfStructureFault::DetachedNode { node: one }
    );
    let cycle = with(
        vec![
            node(PdfStructRole::Document, Vec::new()),
            node(PdfStructRole::P, vec![kid(2)]),
            node(PdfStructRole::Span, vec![kid(1)]),
        ],
        Vec::new(),
    );
    assert_eq!(fault(&cycle), PdfStructureFault::DetachedNode { node: one });
}

/// The error says only its own text, and gives the fault as its source.
#[test]
fn gives_the_fault_as_the_source_of_the_error() {
    let fault = PdfStructureFault::SplitContent { page: 1, mcid: 7 };
    let error = Error::Structure(fault);
    assert_eq!(
        error.to_string(),
        "the structure does not fit the display list"
    );
    let source = error.source().unwrap().to_string();
    let expected = "the items of marked content 7 of page 1 do not follow one another";
    assert_eq!(source, expected);
    assert!(Error::NoPages.source().is_none());
}
