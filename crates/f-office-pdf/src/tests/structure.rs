//! Tests that write the sample display list with a logical structure and read the structure
//! tree, the parent tree and the marked content back with hayro's syntax reader.

use std::collections::HashMap;
use std::error::Error as _;

use f_office_fonts::FontDb;
use f_office_paint::testing::{carlito, encoded, image_item, page, pt};
use f_office_paint::{
    DisplayList, Group, GroupClip, GroupPlaces, Item, MaskKind, Opacity, Rgb, SoftMask,
};
use f_office_units::Length;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::content::TypedIter;
use hayro::hayro_syntax::content::ops::TypedInstruction;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as PdfName, ObjRef, Object, Stream, String as PdfString,
};
use hayro::hayro_syntax::xref::XRef;

use super::{assert_near, form_boxes, gray, read, sample};
use crate::{
    Error, PdfArtifactKind, PdfBox, PdfDestination, PdfItemTag, PdfLink, PdfLinkTarget,
    PdfNavigation, PdfRect, PdfSequence, PdfSequenceTag, PdfStructChild, PdfStructId,
    PdfStructNode, PdfStructRole, PdfStructure, PdfStructureFault, write_pdf,
    write_pdf_with_structure, write_pdf_with_structure_to,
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
    linked(list, fonts, &PdfNavigation::default(), structure)
}

fn linked(
    list: &DisplayList,
    fonts: &FontDb,
    navigation: &PdfNavigation,
    structure: &PdfStructure,
) -> Result<Vec<u8>, Error> {
    write_pdf_with_structure(list, fonts, navigation, structure).map(|written| written.value)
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
    /// The language that the property list's `/Lang` gives.
    lang: Option<String>,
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
        lang: None,
    }
}

/// The sequence of an element's content of the tag `tag` and the identifier `mcid`, whose text
/// is in the language `lang`.
fn spoken(tag: &str, mcid: i32, lang: &str) -> Sequence {
    Sequence {
        lang: Some(lang.to_owned()),
        ..sequence(tag, Some(mcid), None)
    }
}

/// A text string of the PDF as a string of Rust.
fn text(string: &PdfString<'_>) -> String {
    String::from_utf8(string.as_bytes().to_vec()).unwrap()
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
    Content {
        page: ObjRef,
        mcid: i32,
    },
    /// An object reference (`/OBJR`) to the object `object` on the page `page`.
    Object {
        page: ObjRef,
        object: ObjRef,
    },
}

/// A structure element as a reader finds it.
struct Element {
    role: String,
    parent: ObjRef,
    children: Vec<Child>,
    lang: Option<String>,
    alt: Option<String>,
    /// The layout attribute that the element's `/A` names, an object of its own.
    layout: Option<Layout>,
}

/// A layout attribute as a reader finds it.
#[derive(Debug, PartialEq)]
struct Layout {
    /// The owner of the attribute, which its `/O` gives.
    owner: String,
    /// The placement, which its `/Placement` gives.
    placement: String,
    /// The box, which its `/BBox` names as an array of its own.
    bbox: Vec<f32>,
}

/// A page as a reader finds it.
struct FoundPage {
    id: ObjRef,
    struct_parents: Option<i32>,
    tabs: Option<String>,
    sequences: Vec<Sequence>,
    /// Whether the page paints its drawing as the form `Fm0`.
    form: bool,
    /// The object of each of the page's annotations, with its key in the parent tree.
    annotations: Vec<(ObjRef, Option<i32>)>,
    /// Each marked-content identifier of the content stream, with the count of the graphics
    /// states saved and not restored where its sequence starts.
    mcid_depths: Vec<(i32, usize)>,
    /// The decoded content stream.
    content: Vec<u8>,
}

/// What a reader finds of the structure of a PDF.
#[derive(Default)]
struct Found {
    lang: Option<String>,
    marked: Option<bool>,
    tree_root: Option<ObjRef>,
    root_element: Option<ObjRef>,
    /// The entries of the role map that the structure tree root names as an object of its
    /// own, each a structure type with its standard role, in the order of the types.
    role_map: Option<Vec<(String, String)>>,
    parent_tree: HashMap<i32, Vec<Option<ObjRef>>>,
    /// The keys of the parent tree that give one element, not an array, such as the key of an
    /// annotation.
    parent_objects: HashMap<i32, ObjRef>,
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
                        lang: properties.get::<PdfString<'_>>(b"Lang").map(|l| text(&l)),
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

/// Each marked-content identifier of a content stream, with the count of the graphics states
/// saved and not restored where its sequence starts.
fn mcid_depths(content: &[u8]) -> Vec<(i32, usize)> {
    let mut operations = TypedIter::new(content);
    let mut saved = 0_usize;
    let mut found = Vec::new();
    while let Some(operation) = operations.next() {
        match operation {
            TypedInstruction::SaveState(_) => saved += 1,
            TypedInstruction::RestoreState(_) => saved = saved.checked_sub(1).unwrap(),
            TypedInstruction::BeginMarkedContentWithProperties(begin) => {
                let properties = begin.1.clone().into_dict().unwrap();
                if let Some(mcid) = properties.get::<i32>(b"MCID") {
                    found.push((mcid, saved));
                }
            }
            _ => {}
        }
    }
    found
}

fn found_page(id: ObjRef, page: &Dict<'_>) -> FoundPage {
    let stream = page.get::<Stream<'_>>(b"Contents").unwrap();
    let content = stream.decoded().unwrap();
    let form = page
        .get::<Dict<'_>>(b"Resources")
        .and_then(|resources| resources.get::<Dict<'_>>(b"XObject"))
        .is_some_and(|objects| objects.contains_key(b"Fm0"));
    let annotations = page
        .get::<Array<'_>>(b"Annots")
        .map_or_else(Vec::new, |annotations| {
            let objects = annotations.raw_iter().map(|a| a.as_obj_ref().unwrap());
            let keys = annotations
                .iter::<Dict<'_>>()
                .map(|annotation| annotation.get::<i32>(b"StructParent"));
            objects.zip(keys).collect()
        });
    FoundPage {
        id,
        struct_parents: page.get::<i32>(b"StructParents"),
        tabs: name(page, b"Tabs"),
        sequences: sequences(&content),
        form,
        annotations,
        mcid_depths: mcid_depths(&content),
        content: content.to_vec(),
    }
}

/// The layout attribute that the element `element` names by its `/A`, which must be an object
/// of its own and name its box as an array of its own.
fn found_layout(xref: &XRef, element: &Dict<'_>) -> Option<Layout> {
    let attributes = xref.get::<Dict<'_>>(element.get_ref(b"A")?.into()).unwrap();
    let bbox = attributes.get_ref(b"BBox").unwrap();
    Some(Layout {
        owner: name(&attributes, b"O").unwrap(),
        placement: name(&attributes, b"Placement").unwrap(),
        bbox: xref
            .get::<Array<'_>>(bbox.into())
            .unwrap()
            .iter::<f32>()
            .collect(),
    })
}

/// The entries of the role map that the structure tree root `root` names, which must be an
/// object of its own.
fn found_role_map(xref: &XRef, root: &Dict<'_>) -> Option<Vec<(String, String)>> {
    let map = xref
        .get::<Dict<'_>>(root.get_ref(b"RoleMap")?.into())
        .unwrap();
    let mut entries: Vec<(String, String)> = map
        .keys()
        .map(|key| {
            let role = name(&map, key.as_ref()).unwrap();
            (key.as_str().to_owned(), role)
        })
        .collect();
    entries.sort();
    Some(entries)
}

fn found_child(child: MaybeRef<Object<'_>>) -> Child {
    match child {
        MaybeRef::Ref(element) => Child::Element(element),
        MaybeRef::NotRef(object) => {
            let reference = object.into_dict().unwrap();
            let page = reference.get_ref(b"Pg").unwrap();
            match name(&reference, b"Type").as_deref() {
                Some("MCR") => Child::Content {
                    page,
                    mcid: reference.get::<i32>(b"MCID").unwrap(),
                },
                Some("OBJR") => Child::Object {
                    page,
                    object: reference.get_ref(b"Obj").unwrap(),
                },
                other => panic!("a child of the type {other:?}"),
            }
        }
    }
}

/// Reads the entries of the parent tree of the structure tree root `root` into `found`: the
/// owners of the marked content of each page's key, and the element of each object's key.
fn read_parent_tree(root: &Dict<'_>, found: &mut Found) {
    let nums = root
        .get::<Dict<'_>>(b"ParentTree")
        .unwrap()
        .get::<Array<'_>>(b"Nums")
        .unwrap();
    let mut entries = nums.raw_iter();
    while let Some(key) = entries.next() {
        let MaybeRef::NotRef(key) = key else {
            panic!("a key of the parent tree is a reference");
        };
        let key = key.into_i32().unwrap();
        match entries.next().unwrap() {
            MaybeRef::Ref(element) => {
                assert!(found.parent_objects.insert(key, element).is_none());
            }
            MaybeRef::NotRef(elements) => {
                let owners = elements
                    .into_array()
                    .unwrap()
                    .raw_iter()
                    .map(|entry| entry.as_obj_ref())
                    .collect();
                assert!(found.parent_tree.insert(key, owners).is_none());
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
            .map(|lang| text(&lang)),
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
    found.role_map = found_role_map(xref, &root);
    read_parent_tree(&root, &mut found);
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
            Child::Content { .. } | Child::Object { .. } => None,
        }));
        let found_element = Element {
            role: name(&element, b"S").unwrap(),
            parent: element.get_ref(b"P").unwrap(),
            children,
            lang: element.get::<PdfString<'_>>(b"Lang").map(|l| text(&l)),
            alt: element.get::<PdfString<'_>>(b"Alt").map(|a| text(&a)),
            layout: found_layout(xref, &element),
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
            Child::Content { .. } | Child::Object { .. } => "content",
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

/// Whether the content stream `content` names a language, and names each one after the
/// marked-content identifier of its property list.
fn names_lang_after_mcid(content: &[u8]) -> bool {
    let starts: Vec<usize> = (0..content.len())
        .filter(|&at| content[at..].starts_with(b"/Lang"))
        .collect();
    !starts.is_empty()
        && starts.iter().all(|&at| {
            let list = content[..at].windows(2).rposition(|w| w == b"<<").unwrap();
            content[list..at].windows(5).any(|w| w == b"/MCID")
        })
}

/// A page's sequences give the tag and the language of each of its identifiers: the property
/// list names the language after the identifier, and a sequence without a language names none.
#[test]
fn opens_each_sequence_with_its_tag_and_its_language() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let span = |lang: &str| PdfSequence::new(PdfSequenceTag::Span, Some(lang.to_owned()));
    let structure = sample_structure().with_sequences(vec![
        vec![span("en-US"), PdfSequence::new(PdfSequenceTag::P, None)],
        vec![span("de-DE"), span("en-SG")],
    ]);
    let found = found(&tagged(&list, &fonts, &structure).unwrap());
    let first = [
        spoken("Span", 0, "en-US"),
        sequence("Artifact", None, Some("Layout")),
        sequence("P", Some(1), None),
    ];
    let second = [
        running("Header", "Top"),
        spoken("Span", 0, "de-DE"),
        spoken("Span", 1, "en-SG"),
    ];
    assert_eq!(found.pages[0].sequences, first);
    assert_eq!(found.pages[1].sequences, second);
    assert!(
        found
            .pages
            .iter()
            .all(|page| names_lang_after_mcid(&page.content))
    );
}

/// The structure types of Word for Windows's role map, each with its standard role.
fn word_role_map() -> Vec<(String, String)> {
    let entries = [
        ("Annotation", "Sect"),
        ("Artifact", "Sect"),
        ("Chart", "Sect"),
        ("Chartsheet", "Part"),
        ("CommentAnchor", "Span"),
        ("Diagram", "Figure"),
        ("Dialogsheet", "Part"),
        ("Endnote", "Note"),
        ("Footer", "Sect"),
        ("Footnote", "Note"),
        ("Header", "Sect"),
        ("InlineShape", "Sect"),
        ("Macrosheet", "Part"),
        ("Notes", "Sect"),
        ("Slide", "Sect"),
        ("Textbox", "Sect"),
        ("Title", "H1"),
        ("Workbook", "Document"),
        ("Worksheet", "Part"),
    ];
    entries
        .iter()
        .map(|&(kind, role)| (kind.to_owned(), role.to_owned()))
        .collect()
}

/// The structure tree root names Word's role map as an object of its own, and a footnote and
/// an endnote take the types `Footnote` and `Endnote`, which the map gives the role `Note`.
#[test]
fn names_the_role_map_and_the_types_of_notes() {
    use PdfStructRole::{Document, Endnote, Footnote, Note};
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let structure = with(
        vec![
            node(Document, vec![kid(1), kid(2), kid(3)]),
            node(Footnote, vec![content(0, 0)]),
            node(Endnote, vec![content(0, 1)]),
            node(Note, Vec::new()),
        ],
        vec![vec![tag(0), LAYOUT, tag(1), tag(1)]],
    );
    let found = found(&tagged(&list, &fonts, &structure).unwrap());
    assert_eq!(found.role_map, Some(word_role_map()));
    let mut roles: Vec<&str> = found.elements.values().map(|e| e.role.as_str()).collect();
    roles.sort_unstable();
    assert_eq!(roles, ["Document", "Endnote", "Footnote", "Note"]);
}

/// An element states the language of its text, the description of its content and the box
/// of its content: the box as a layout attribute of its own with the placement `Block`, which
/// names an array of its own in the coordinates of the box's page.
#[test]
fn writes_the_language_the_description_and_the_box_of_an_element() {
    use PdfStructRole::{Document, Figure, P};
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let area = PdfBox::new(0, PdfRect::new(pt(72), pt(100), pt(144), pt(50)));
    let figure = node(Figure, vec![content(0, 0)])
        .with_alt("A chart".to_owned())
        .with_bbox(area);
    let structure = with(
        vec![
            node(Document, vec![kid(1), kid(2)]),
            figure,
            node(P, vec![content(0, 1)]).with_lang("de".to_owned()),
        ],
        vec![vec![tag(0), LAYOUT, tag(1), tag(1)]],
    );
    let found = found(&tagged(&list, &fonts, &structure).unwrap());
    let of = |role: &str| {
        let element = found.elements.values().find(|e| e.role == role).unwrap();
        (
            element.alt.as_deref(),
            element.lang.as_deref(),
            element.layout.as_ref(),
        )
    };
    let block = Layout {
        owner: "Layout".to_owned(),
        placement: "Block".to_owned(),
        bbox: vec![72.0, 642.0, 216.0, 692.0],
    };
    assert_eq!(of("Figure"), (Some("A chart"), None, Some(&block)));
    assert_eq!(of("P"), (None, Some("de"), None));
    assert_eq!(of("Document"), (None, None, None));
}

#[test]
fn refuses_a_sequence_or_an_element_that_states_nothing_or_nowhere() {
    use PdfStructRole::{Document, Figure, P};
    let nodes = || {
        vec![
            node(Document, vec![kid(1)]),
            node(P, vec![content(0, 0), content(0, 1)]),
        ]
    };
    let tagged = |sequences| {
        with(nodes(), vec![vec![tag(0), LAYOUT, tag(1), tag(1)]]).with_sequences(sequences)
    };
    let span = |lang: &str| PdfSequence::new(PdfSequenceTag::Span, Some(lang.to_owned()));
    let short = tagged(vec![vec![span("en-US")]]);
    let missing = PdfStructureFault::MissingSequence { page: 0, mcid: 1 };
    assert_eq!(fault(&short), missing);
    let empty = tagged(vec![vec![span("en-US"), span("")]]);
    let empty_lang = PdfStructureFault::EmptySequenceLanguage { page: 0, mcid: 1 };
    assert_eq!(fault(&empty), empty_lang);
    let beyond = tagged(vec![Vec::new(), Vec::new(), Vec::new()]);
    assert_eq!(fault(&beyond), PdfStructureFault::MissingPage { page: 2 });
    let root = PdfStructId::new(0);
    let mute = with(
        vec![node(Document, Vec::new()).with_lang(String::new())],
        Vec::new(),
    );
    let mute_fault = PdfStructureFault::EmptyNodeLanguage { node: root };
    assert_eq!(fault(&mute), mute_fault);
    let flat = PdfBox::new(0, PdfRect::new(pt(10), pt(10), Length::ZERO, pt(10)));
    let away = PdfBox::new(5, PdfRect::new(pt(10), pt(10), pt(10), pt(10)));
    for bbox in [flat, away] {
        let boxed = with(vec![node(Figure, Vec::new()).with_bbox(bbox)], Vec::new());
        assert_eq!(fault(&boxed), PdfStructureFault::EmptyBox { node: root });
    }
}

/// A page of three images, of which the middle one is a group of two images under a clip of
/// the opacity `opacity` and the area of `width` points, as the items of a table cell lie.
fn grouped_list(opacity: Opacity, width: i32) -> DisplayList {
    grouped_list_masked(opacity, width, None)
}

/// The grouped list whose group has the soft mask `mask`.
fn grouped_list_masked(opacity: Opacity, width: i32, mask: Option<Box<SoftMask>>) -> DisplayList {
    let png = encoded(gray(4, 3), image::ImageFormat::Png).unwrap();
    let image = || image_item(&png, (10, 20, 40, 30), None);
    let group = Item::Group(Group {
        items: vec![image(), image()],
        clip: Some(GroupClip::rect(pt(20), pt(25), pt(width), pt(5))),
        places: GroupPlaces::Cell,
        opacity,
        mask,
    });
    DisplayList::new(vec![page(300, 200, vec![image(), group, image()])])
}

/// The tags of the grouped list's page that go into its group: the first image as the content
/// of one element, the two images of the group as the content of another, and the last image
/// as an artifact.
fn grouped_tags() -> Vec<PdfItemTag> {
    vec![tag(0), PdfItemTag::Group, tag(1), tag(1), LAYOUT]
}

/// A paragraph and a table cell, which hold the marked content 0 and 1 of the first page.
fn cell_nodes() -> Vec<PdfStructNode> {
    use PdfStructRole::{Document, P, TD};
    vec![
        node(Document, vec![kid(1), kid(2)]),
        node(P, vec![content(0, 0)]),
        node(TD, vec![content(0, 1)]),
    ]
}

/// The items of a group of a group tag have their marked content inside the group's clip, and
/// items of one identifier there share one sequence; a group tagged as a whole has its
/// sequence around its clip. Neither changes the drawing.
#[test]
fn marks_the_items_of_a_group_inside_its_clip() {
    let fonts = FontDb::new();
    let list = grouped_list(Opacity::FULL, 10);
    let plain = read(&untagged(&list, &fonts));
    let inside = tagged(&list, &fonts, &with(cell_nodes(), vec![grouped_tags()])).unwrap();
    let around = tagged(
        &list,
        &fonts,
        &with(cell_nodes(), vec![vec![tag(0), tag(1), LAYOUT]]),
    )
    .unwrap();
    let sequences = [
        sequence("Span", Some(0), None),
        sequence("Span", Some(1), None),
        sequence("Artifact", None, Some("Layout")),
    ];
    for (bytes, cell_depth) in [(&inside, 1), (&around, 0)] {
        let found = found(bytes);
        assert_eq!(found.pages[0].sequences, sequences);
        assert_eq!(found.pages[0].mcid_depths, [(0, 0), (1, cell_depth)]);
        let role = |id: &Option<ObjRef>| found.elements[&id.unwrap()].role.as_str();
        let owners: Vec<&str> = found.parent_tree[&0].iter().map(role).collect();
        assert_eq!(owners, ["P", "TD"]);
        let drawn = &read(bytes)[0].drawn;
        assert_near(drawn[1].clip.unwrap(), [20.0, 25.0, 30.0, 30.0]);
        assert_near(drawn[2].clip.unwrap(), [20.0, 25.0, 30.0, 30.0]);
        for (plain, marked) in plain[0].drawn.iter().zip(drawn) {
            assert_eq!((plain.bounds, plain.clip), (marked.bounds, marked.clip));
        }
    }
}

#[test]
fn refuses_a_group_tag_of_an_item_that_is_no_group_that_paints_on_the_page() {
    let run = with(
        Vec::new(),
        vec![vec![PdfItemTag::Group, LAYOUT, LAYOUT, LAYOUT]],
    );
    assert_eq!(fault(&run), PdfStructureFault::NotAGroup { page: 0 });
    let fonts = FontDb::new();
    let structure = with(cell_nodes(), vec![grouped_tags()]);
    let none = PdfNavigation::default();
    let half = Opacity::clamped(Opacity::FULL.share() / 2);
    let mask = SoftMask::new(MaskKind::Alpha, Rgb::BLACK, Vec::new());
    let masked = grouped_list_masked(Opacity::FULL, 10, Some(Box::new(mask)));
    for list in [
        grouped_list(half, 10),
        grouped_list(Opacity::FULL, 0),
        masked,
    ] {
        let refused = fault_in(&list, &fonts, &none, &structure);
        assert_eq!(refused, PdfStructureFault::NotAGroup { page: 0 });
    }
}

#[test]
fn refuses_tags_that_do_not_match_the_walk_into_a_group() {
    let fonts = FontDb::new();
    let list = grouped_list(Opacity::FULL, 10);
    let none = PdfNavigation::default();
    let short = vec![tag(0), PdfItemTag::Group, tag(1), LAYOUT];
    let long = vec![tag(0), PdfItemTag::Group, tag(1), tag(1), LAYOUT, LAYOUT];
    for tags in [short, long] {
        let refused = fault_in(&list, &fonts, &none, &with(cell_nodes(), vec![tags]));
        assert_eq!(refused, PdfStructureFault::TagCount { page: 0 });
    }
}

#[test]
fn refuses_an_identifier_whose_items_lie_on_both_sides_of_the_edge_of_a_group() {
    let fonts = FontDb::new();
    let list = grouped_list(Opacity::FULL, 10);
    let none = PdfNavigation::default();
    let nodes = || vec![node(PdfStructRole::P, vec![content(0, 0)])];
    let into = vec![tag(0), PdfItemTag::Group, tag(0), tag(0), LAYOUT];
    let out_of = vec![LAYOUT, PdfItemTag::Group, tag(0), tag(0), tag(0)];
    for tags in [into, out_of] {
        let refused = fault_in(&list, &fonts, &none, &with(nodes(), vec![tags]));
        assert_eq!(
            refused,
            PdfStructureFault::SplitContent { page: 0, mcid: 0 }
        );
    }
}

/// Four links of the sample: two on the first page and one on the second, which get link
/// annotations, and one without area on the first page, which gets none.
fn sample_links() -> PdfNavigation {
    let uri = |address: &str| PdfLinkTarget::Uri(address.to_owned());
    let to_first = PdfLinkTarget::Destination(PdfDestination::new(0, Some(pt(15)), Some(pt(50))));
    PdfNavigation::new(
        vec![
            PdfLink::new(
                0,
                PdfRect::new(pt(20), pt(40), pt(80), pt(12)),
                uri("https://a.invalid"),
            ),
            PdfLink::new(1, PdfRect::new(pt(20), pt(60), pt(70), pt(12)), to_first),
            PdfLink::new(
                0,
                PdfRect::new(pt(20), pt(80), pt(70), pt(12)),
                uri("https://b.invalid"),
            ),
            PdfLink::new(
                0,
                PdfRect::new(pt(10), pt(10), Length::ZERO, pt(10)),
                uri("https://c.invalid"),
            ),
        ],
        Vec::new(),
    )
}

/// The sample's structure with its paragraph's text and its list item's second sequence in
/// links: the first link element names the first page's two links, the later one first, and
/// the second names the second page's link.
fn linked_structure() -> PdfStructure {
    use PdfStructRole::{Document, H1, L, LI, Link, P};
    let link = |link| PdfStructChild::Link { link };
    PdfStructure::new(
        None,
        vec![
            node(Document, vec![kid(1), kid(2), kid(4)]),
            node(H1, vec![content(0, 0)]),
            node(P, vec![kid(3)]),
            node(Link, vec![link(2), link(0), content(0, 1)]),
            node(L, vec![kid(5)]),
            node(LI, vec![content(1, 0), kid(6)]),
            node(Link, vec![link(1), content(1, 1)]),
        ],
        sample_structure().page_tags,
    )
}

/// The children of a link element of [`linked_structure`] on the page `page`: the object
/// references of the page's annotations at the places `annotations`, then the page's marked
/// content 1.
fn link_children(page: &FoundPage, annotations: &[usize]) -> Vec<Child> {
    let mut children: Vec<Child> = annotations
        .iter()
        .map(|&at| Child::Object {
            page: page.id,
            object: page.annotations[at].0,
        })
        .collect();
    children.push(Child::Content {
        page: page.id,
        mcid: 1,
    });
    children
}

/// An element names a link's annotation on its page by an object reference, and the
/// annotation's key in the parent tree gives the element: the keys of the links come after the
/// keys of the pages, in the order of the links.
#[test]
fn names_each_link_annotation_by_an_object_reference_with_its_key_in_the_parent_tree() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let found = found(&linked(&list, &fonts, &sample_links(), &linked_structure()).unwrap());
    let [first, second] = &found.pages[..] else {
        panic!("the sample has two pages");
    };
    let keys = |page: &FoundPage| -> Vec<Option<i32>> {
        page.annotations.iter().map(|&(_, key)| key).collect()
    };
    assert_eq!(
        (keys(first), keys(second)),
        (vec![Some(2), Some(4)], vec![Some(3)])
    );
    assert_eq!((found.next_key, found.parent_objects.len()), (Some(5), 3));
    let first_link = found.parent_objects[&2];
    let second_link = found.parent_objects[&3];
    assert_eq!(
        (
            found.parent_objects[&4],
            found.elements[&first_link].role.as_str(),
            &found.elements[&first_link].children,
            &found.elements[&second_link].children,
        ),
        (
            first_link,
            "Link",
            &link_children(first, &[1, 0]),
            &link_children(second, &[0]),
        )
    );
    assert_eq!(
        found.parent_tree[&0],
        [holder(&found, first.id, 0), Some(first_link)]
    );
}

/// The link annotations of a tagged PDF whose structure names no link have no key in the
/// parent tree.
#[test]
fn gives_a_link_that_no_element_names_no_key_in_the_parent_tree() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let found = found(&linked(&list, &fonts, &sample_links(), &sample_structure()).unwrap());
    let annotations: Vec<&(ObjRef, Option<i32>)> = found
        .pages
        .iter()
        .flat_map(|page| &page.annotations)
        .collect();
    assert_eq!(annotations.len(), 3);
    assert!(annotations.iter().all(|(_, key)| key.is_none()));
    assert_eq!(found.next_key, Some(2));
    assert!(found.parent_objects.is_empty());
}

#[test]
fn refuses_a_link_that_gets_no_annotation_or_that_two_children_name() {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    let mut navigation = sample_links();
    let nowhere = PdfLinkTarget::Destination(PdfDestination::new(7, None, None));
    let area = PdfRect::new(pt(20), pt(100), pt(70), pt(12));
    navigation.links.push(PdfLink::new(0, area, nowhere));
    let link = |link| PdfStructChild::Link { link };
    let naming =
        |links: Vec<PdfStructChild>| with(vec![node(PdfStructRole::Document, links)], Vec::new());
    // No link 9, no area for link 3, and no page 7 for link 4.
    for missing in [9, 3, 4] {
        let refused = fault_in(&list, &fonts, &navigation, &naming(vec![link(missing)]));
        assert_eq!(refused, PdfStructureFault::MissingLink { link: missing });
    }
    let twice = naming(vec![link(1), link(0), link(1)]);
    let shared = PdfStructureFault::SharedLink { link: 1 };
    assert_eq!(fault_in(&list, &fonts, &navigation, &twice), shared);
    let in_two = with(
        vec![
            node(PdfStructRole::Document, vec![kid(1), link(2)]),
            node(PdfStructRole::Link, vec![link(2)]),
        ],
        Vec::new(),
    );
    let shared = PdfStructureFault::SharedLink { link: 2 };
    assert_eq!(fault_in(&list, &fonts, &navigation, &in_two), shared);
    let without = fault(&naming(vec![link(0)]));
    assert_eq!(without, PdfStructureFault::MissingLink { link: 0 });
}

/// The fault of each structure that does not fit the sample, which the writer gives before it
/// writes a byte.
fn fault(structure: &PdfStructure) -> PdfStructureFault {
    let (fonts, font) = carlito().unwrap();
    let list = sample(&fonts, font);
    fault_in(&list, &fonts, &PdfNavigation::default(), structure)
}

/// The fault of a structure that does not fit the display list `list` with the navigation
/// `navigation`, which the writer gives before it writes a byte.
fn fault_in(
    list: &DisplayList,
    fonts: &FontDb,
    navigation: &PdfNavigation,
    structure: &PdfStructure,
) -> PdfStructureFault {
    let mut out = Vec::new();
    let written = write_pdf_with_structure_to(list, fonts, navigation, structure, &mut out);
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
