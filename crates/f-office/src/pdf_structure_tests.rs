//! Tests that lay out DOCX files, write them as tagged PDFs and read the language, the
//! structure tree and the marked content back with hayro's syntax reader.

use std::fmt::Write as _;

use f_office_docx::testing::{self, WordParts as _};
use f_office_paint::{Item, Painted};
use hayro::RenderSettings;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::content::TypedIter;
use hayro::hayro_syntax::content::ops::TypedInstruction;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as PdfName, ObjRef, Object, Stream, String as PdfString,
};
use hayro::hayro_syntax::xref::XRef;

use super::{Document, Options, Warning};
use crate::pdf_tests::draw_pdf;
use crate::picture_tests::{NAMESPACES, black_png};
use crate::test_fonts::{CARLITO_FONTS, CARLITO_RUN, carlito};

/// What a reader finds of the structure of a tagged PDF.
struct Read {
    /// The catalog's language (`/Lang`).
    lang: Option<String>,
    /// The catalog's mark of a tagged PDF (`/MarkInfo /Marked`).
    marked: Option<bool>,
    /// The structure tree as one line: each element as its role, its language (`/Lang`) in
    /// brackets, the text that describes it (`/Alt`) in braces, the pages of its marked-content
    /// sequences after `@`, and its child elements in parentheses.
    tree: String,
    /// The box of the layout attribute (`/A`) of each figure of the structure tree, in the
    /// tree's order, as its left, bottom, right and top in points.
    figure_boxes: Vec<Vec<f32>>,
    /// For each page, the kinds of its marked-content sequences at the top level of its
    /// content stream, a run of one kind once: `Span` for content, the subtype of a pagination
    /// artifact such as `Header`, and `Artifact` for an artifact without a property list.
    pages: Vec<Vec<String>>,
    /// For each page, the tag and the language (`/Lang`) of each marked-content sequence of
    /// content at the top level of its content stream, in order.
    sequences: Vec<Vec<(String, Option<String>)>>,
}

/// The text of the PDF string `text`.
fn text(text: &PdfString<'_>) -> String {
    String::from_utf8(text.as_bytes().to_vec()).unwrap()
}

/// The marked-content sequences of content at the top level of `content`, as
/// [`Read::sequences`] gives them.
fn content_sequences(content: &[u8]) -> Vec<(String, Option<String>)> {
    let mut sequences = Vec::new();
    let mut depth = 0_usize;
    let mut operations = TypedIter::new(content);
    while let Some(operation) = operations.next() {
        match operation {
            TypedInstruction::BeginMarkedContentWithProperties(begin) => {
                depth += 1;
                let properties = begin.1.clone().into_dict().unwrap();
                if depth == 1 && properties.get::<i32>(b"MCID").is_some() {
                    let lang = properties.get::<PdfString<'_>>(b"Lang");
                    sequences.push((begin.0.as_str().to_owned(), lang.as_ref().map(text)));
                }
            }
            TypedInstruction::BeginMarkedContent(_) => depth += 1,
            TypedInstruction::EndMarkedContent(_) => depth = depth.checked_sub(1).unwrap(),
            _ => {}
        }
    }
    sequences
}

fn name(dict: &Dict<'_>, key: &[u8]) -> Option<String> {
    dict.get::<PdfName<'_>>(key)
        .map(|name| name.as_str().to_owned())
}

/// The kinds of the marked-content sequences at the top level of `content`, as [`Read::pages`]
/// gives them.
fn sequence_kinds(content: &[u8]) -> Vec<String> {
    let mut kinds: Vec<String> = Vec::new();
    let mut depth = 0_usize;
    let mut operations = TypedIter::new(content);
    while let Some(operation) = operations.next() {
        let kind = match operation {
            TypedInstruction::BeginMarkedContentWithProperties(begin) => {
                let properties = begin.1.clone().into_dict().unwrap();
                let tag = begin.0.as_str().to_owned();
                depth += 1;
                name(&properties, b"Subtype").unwrap_or(tag)
            }
            TypedInstruction::BeginMarkedContent(begin) => {
                depth += 1;
                begin.0.as_str().to_owned()
            }
            TypedInstruction::EndMarkedContent(_) => {
                depth = depth.checked_sub(1).unwrap();
                continue;
            }
            _ => continue,
        };
        if depth == 1 && kinds.last() != Some(&kind) {
            kinds.push(kind);
        }
    }
    assert_eq!(depth, 0, "a marked-content sequence does not end");
    kinds
}

/// The page of the marked-content reference `reference`, by the place of the page's reference
/// in `pages`.
fn content_page(reference: &Dict<'_>, pages: &[ObjRef]) -> usize {
    assert_eq!(name(reference, b"Type").as_deref(), Some("MCR"));
    assert!(reference.get::<i32>(b"MCID").is_some());
    let page = reference.get_ref(b"Pg").unwrap();
    pages.iter().position(|found| *found == page).unwrap()
}

/// A child of an element: its marked content on a page, by the place of the page's reference,
/// a child element, or a link annotation of a page that an object reference names.
enum Kid {
    Content(usize),
    Element(ObjRef),
    Annotation,
}

/// The children of `element`, after a check that each object reference names a link
/// annotation of one of the pages `pages` that has its key in the parent tree.
fn kids(xref: &XRef, element: &Dict<'_>, pages: &[ObjRef]) -> Vec<Kid> {
    let kid = |child: MaybeRef<Object<'_>>| match child {
        MaybeRef::Ref(child) => Kid::Element(child),
        MaybeRef::NotRef(object) => {
            let reference = object.into_dict().unwrap();
            if name(&reference, b"Type").as_deref() != Some("OBJR") {
                return Kid::Content(content_page(&reference, pages));
            }
            assert!(pages.contains(&reference.get_ref(b"Pg").unwrap()));
            let annotation = xref
                .get::<Dict<'_>>(reference.get_ref(b"Obj").unwrap().into())
                .unwrap();
            assert_eq!(name(&annotation, b"Subtype").as_deref(), Some("Link"));
            assert!(annotation.get::<i32>(b"StructParent").is_some());
            Kid::Annotation
        }
    };
    let children = element.get::<Array<'_>>(b"K").unwrap();
    children.raw_iter().map(kid).collect()
}

/// The box of the layout attribute that the element `element` names by its `/A`, which names
/// it as an array of its own.
fn layout_box(xref: &XRef, element: &Dict<'_>) -> Option<Vec<f32>> {
    let attributes = xref.get::<Dict<'_>>(element.get_ref(b"A")?.into()).unwrap();
    assert_eq!(name(&attributes, b"O").as_deref(), Some("Layout"));
    assert_eq!(name(&attributes, b"Placement").as_deref(), Some("Block"));
    let bbox = attributes.get_ref(b"BBox").unwrap();
    let bbox = xref.get::<Array<'_>>(bbox.into()).unwrap();
    Some(bbox.iter::<f32>().collect())
}

/// The structure type of the element `element`, with its language in brackets and its
/// alternate description in braces when it has them, as [`Read::tree`] gives each element.
fn element_label(element: &Dict<'_>) -> String {
    let mut label = name(element, b"S").unwrap();
    if let Some(lang) = element.get::<PdfString<'_>>(b"Lang") {
        let _ = write!(label, "[{}]", text(&lang));
    }
    if let Some(alt) = element.get::<PdfString<'_>>(b"Alt") {
        let _ = write!(label, "{{{}}}", text(&alt));
    }
    label
}

/// The element `id` and its descendants as [`Read::tree`] gives them, with the pages of their
/// content by the place of each page's reference in `pages`, after the boxes of its figures
/// and those of its descendants join `figure_boxes`.
fn element_tree(
    xref: &XRef,
    id: ObjRef,
    pages: &[ObjRef],
    figure_boxes: &mut Vec<Vec<f32>>,
) -> String {
    let element = xref.get::<Dict<'_>>(id.into()).unwrap();
    assert_eq!(name(&element, b"Type").as_deref(), Some("StructElem"));
    let mut tree = element_label(&element);
    if tree.starts_with("Figure") {
        figure_boxes.extend(layout_box(xref, &element));
    }
    let mut content_pages = Vec::new();
    let mut children = Vec::new();
    for kid in kids(xref, &element, pages) {
        match kid {
            Kid::Content(page) if content_pages.last() != Some(&page) => content_pages.push(page),
            Kid::Content(_) => {}
            Kid::Element(child) => children.push(element_tree(xref, child, pages, figure_boxes)),
            Kid::Annotation => children.push("OBJR".to_owned()),
        }
    }
    if !content_pages.is_empty() {
        let listed: Vec<String> = content_pages.iter().map(usize::to_string).collect();
        let _ = write!(tree, "@{}", listed.join(","));
    }
    if !children.is_empty() {
        let _ = write!(tree, "({})", children.join(" "));
    }
    tree
}

/// How many link annotations the pages of the PDF `bytes` hold, and how many of them have a key
/// in the parent tree (`/StructParent`).
fn link_annotations(bytes: &[u8]) -> (usize, usize) {
    let pdf = Pdf::new(bytes.to_vec()).unwrap();
    let xref = pdf.xref();
    let catalog = xref.get::<Dict<'_>>(xref.root_id()).unwrap();
    let kids = catalog
        .get::<Dict<'_>>(b"Pages")
        .unwrap()
        .get::<Array<'_>>(b"Kids")
        .unwrap();
    let mut counts = (0, 0);
    for page in kids.iter::<Dict<'_>>() {
        let Some(annotations) = page.get::<Array<'_>>(b"Annots") else {
            continue;
        };
        for annotation in annotations.iter::<Dict<'_>>() {
            if name(&annotation, b"Subtype").as_deref() == Some("Link") {
                counts.0 += 1;
                counts.1 += usize::from(annotation.get::<i32>(b"StructParent").is_some());
            }
        }
    }
    counts
}

/// The page of each link annotation of the PDF `bytes`, with the page that its destination
/// names, both from 0, in the order of the pages and of their annotations; none for a link that
/// goes to no page of the document.
fn link_pages(bytes: &[u8]) -> Vec<(usize, Option<usize>)> {
    let pdf = Pdf::new(bytes.to_vec()).unwrap();
    let xref = pdf.xref();
    let catalog = xref.get::<Dict<'_>>(xref.root_id()).unwrap();
    let kids = catalog
        .get::<Dict<'_>>(b"Pages")
        .unwrap()
        .get::<Array<'_>>(b"Kids")
        .unwrap();
    let page_refs: Vec<ObjRef> = kids
        .raw_iter()
        .map(|kid| kid.as_obj_ref().unwrap())
        .collect();
    let mut out = Vec::new();
    for (page, dict) in kids.iter::<Dict<'_>>().enumerate() {
        let Some(annotations) = dict.get::<Array<'_>>(b"Annots") else {
            continue;
        };
        for annotation in annotations.iter::<Dict<'_>>() {
            if name(&annotation, b"Subtype").as_deref() != Some("Link") {
                continue;
            }
            let target = (annotation.get::<Dict<'_>>(b"A"))
                .and_then(|action| action.get::<Array<'_>>(b"D"))
                .and_then(|destination| destination.raw_iter().next())
                .and_then(|first| first.as_obj_ref())
                .and_then(|first| page_refs.iter().position(|page| *page == first));
            out.push((page, target));
        }
    }
    out
}

/// Reads the structure of the PDF `bytes`.
fn read(bytes: &[u8]) -> Read {
    let pdf = Pdf::new(bytes.to_vec()).unwrap();
    let xref = pdf.xref();
    let catalog = xref.get::<Dict<'_>>(xref.root_id()).unwrap();
    let kids = catalog
        .get::<Dict<'_>>(b"Pages")
        .unwrap()
        .get::<Array<'_>>(b"Kids")
        .unwrap();
    let page_refs: Vec<ObjRef> = kids
        .raw_iter()
        .map(|kid| kid.as_obj_ref().unwrap())
        .collect();
    let (pages, sequences) = page_refs
        .iter()
        .map(|id| {
            let page = xref.get::<Dict<'_>>((*id).into()).unwrap();
            let stream = page.get::<Stream<'_>>(b"Contents").unwrap();
            let content = stream.decoded().unwrap();
            (sequence_kinds(&content), content_sequences(&content))
        })
        .unzip();
    let mut figure_boxes = Vec::new();
    let tree = catalog
        .get_ref(b"StructTreeRoot")
        .map_or_else(String::new, |tree_root| {
            let root = xref.get::<Dict<'_>>(tree_root.into()).unwrap();
            let top = root.get_ref(b"K").unwrap();
            element_tree(xref, top, &page_refs, &mut figure_boxes)
        });
    Read {
        lang: catalog.get::<PdfString<'_>>(b"Lang").as_ref().map(text),
        marked: catalog
            .get::<Dict<'_>>(b"MarkInfo")
            .and_then(|info| info.get::<bool>(b"Marked")),
        tree,
        figure_boxes,
        pages,
        sequences,
    }
}

/// A paragraph of one run of Carlito with the paragraph properties `properties`.
fn paragraph(properties: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{properties}</w:pPr><w:r>{CARLITO_RUN}<w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    )
}

/// A paragraph of the list `list` at the level `level`.
fn item(list: u32, level: u32, text: &str) -> String {
    let numbering =
        format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{list}"/></w:numPr>"#);
    paragraph(&numbering, text)
}

/// Two lists of decimal numbers with labels of Carlito, each of two levels.
fn numbering() -> String {
    let level = |level: u32, text: &str| {
        let indent = 720 * (level + 1);
        format!(
            r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="{text}"/><w:pPr><w:ind w:left="{indent}" w:hanging="360"/></w:pPr><w:rPr>{CARLITO_FONTS}</w:rPr></w:lvl>"#
        )
    };
    let levels = [level(0, "%1."), level(1, "%2)")].concat();
    format!(
        r#"<w:abstractNum w:abstractNumId="0">{levels}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/></w:num>"#
    )
}

/// The styles part of document defaults of the run properties `run`, a default paragraph
/// style of the run properties `normal`, a heading of the second outline level, and a style
/// `Listed` that puts its paragraphs in the list 2 and names no level.
fn styles(run: &str, normal: &str) -> String {
    format!(
        r#"<w:docDefaults><w:rPrDefault><w:rPr>{run}</w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr>{normal}</w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Listed"><w:name w:val="Listed"/><w:basedOn w:val="Normal"/><w:pPr><w:numPr><w:numId w:val="2"/></w:numPr></w:pPr></w:style>"#
    )
}

/// A section of a page of 300 by 200 points with the header `hdr` and the footer `ftr`.
const SECTION: &str = r#"<w:sectPr><w:headerReference w:type="default" r:id="hdr"/><w:footerReference w:type="default" r:id="ftr"/><w:pgSz w:w="6000" w:h="4000"/><w:pgMar w:top="900" w:right="720" w:bottom="900" w:left="720" w:header="300" w:footer="300"/></w:sectPr>"#;

/// The ID of the main document's relationship to the picture of each test file.
const PICTURE: &str = "picture";

/// A DOCX file of the body `body`, the styles of [`styles`] of `run` and `normal`, the lists
/// of [`numbering`], a header and a footer of one paragraph each, and a PNG picture under the
/// relationship [`PICTURE`].
fn docx(body: &str, styled: (&str, &str)) -> Vec<u8> {
    package(body, styled).zip().unwrap()
}

/// The package of the DOCX file of [`docx`], to which a test can add parts.
fn package(body: &str, (run, normal): (&str, &str)) -> testing::Builder {
    testing::docx(&format!("{body}{SECTION}"))
        .word_part(
            "styles",
            "styles",
            "styles.xml",
            "styles",
            &styles(run, normal),
        )
        .word_part(
            "numbering",
            "numbering",
            "numbering.xml",
            "numbering",
            &numbering(),
        )
        .word_part(
            "hdr",
            "header",
            "header1.xml",
            "hdr",
            &paragraph("", "Running head"),
        )
        .word_part(
            "ftr",
            "footer",
            "footer1.xml",
            "ftr",
            &paragraph("", "Running foot"),
        )
        .relationship(testing::DOCUMENT, PICTURE, "image", "media/picture.png")
        .part("word/media/picture.png", black_png())
}

fn open(file: &[u8]) -> Document {
    Document::open(file, &carlito(), &Options::base())
        .unwrap()
        .value
}

/// The PDF of `document`, after a check that its pages draw as those of the PDF without a
/// structure do.
fn tagged_pdf(document: &Document) -> Vec<u8> {
    let tagged = document.write_pdf().unwrap().value;
    let untagged = f_office_pdf::write_pdf(document.display_list(), document.fonts());
    let untagged = draw_pdf(&untagged.unwrap().value, RenderSettings::default());
    let drawn = draw_pdf(&tagged, RenderSettings::default());
    assert_eq!(drawn.len(), untagged.len());
    for (tagged, untagged) in drawn.iter().zip(&untagged) {
        assert!(tagged.data() == untagged.data(), "the tags change a page");
    }
    tagged
}

#[test]
fn tags_headings_paragraphs_and_lists_and_marks_the_header_and_footer_as_artifacts() {
    let body = [
        paragraph(r#"<w:outlineLvl w:val="0"/>"#, "Top heading"),
        paragraph(r#"<w:pStyle w:val="Heading2"/>"#, "Second heading"),
        paragraph("", "Plain words"),
        item(1, 0, "one"),
        item(1, 1, "nested"),
        item(1, 0, "two"),
        paragraph("", "Between the lists"),
        item(2, 0, "other"),
        paragraph(r#"<w:outlineLvl w:val="6"/>"#, "A deep outline level"),
    ]
    .concat();
    let document = open(&docx(&body, ("", "")));
    assert_eq!(document.page_count(), 1);
    let read = read(&tagged_pdf(&document));
    assert_eq!((read.lang, read.marked), (None, Some(true)));
    let list_item = "LI(Lbl@0 LBody@0)";
    let expected = format!(
        "Document(H1@0 H2@0 P@0 L(LI(Lbl@0 LBody@0(L({list_item}))) {list_item}) P@0 L({list_item}) P@0)"
    );
    assert_eq!(read.tree, expected);
    assert_eq!(read.pages, [["Header", "Footer", "Span"]]);
}

/// The tree of the tagged PDF of the body `body`, after a check that it fills one page.
fn tree_of(body: &str) -> String {
    let document = open(&docx(body, ("", "")));
    assert_eq!(document.page_count(), 1);
    read(&tagged_pdf(&document)).tree
}

#[test]
fn tags_a_paragraph_that_names_a_list_and_no_level_as_an_item_of_the_first_level() {
    let no_level = |text: &str| paragraph(r#"<w:numPr><w:numId w:val="1"/></w:numPr>"#, text);
    let body = [no_level("one"), item(1, 1, "nested"), no_level("two")].concat();
    let list_item = "LI(Lbl@0 LBody@0)";
    assert_eq!(
        tree_of(&body),
        format!("Document(L(LI(Lbl@0 LBody@0(L({list_item}))) {list_item}))")
    );
}

#[test]
fn tags_a_paragraph_whose_style_names_a_list_and_no_level_as_an_item_of_the_first_level() {
    let styled = |text: &str| paragraph(r#"<w:pStyle w:val="Listed"/>"#, text);
    let body = [
        styled("one"),
        item(2, 1, "nested"),
        styled("two"),
        paragraph("", "After the list"),
    ]
    .concat();
    let list_item = "LI(Lbl@0 LBody@0)";
    assert_eq!(
        tree_of(&body),
        format!("Document(L(LI(Lbl@0 LBody@0(L({list_item}))) {list_item}) P@0)")
    );
}

#[test]
fn states_the_language_of_the_default_paragraph_style_over_the_document_defaults() {
    let body = paragraph("", "Words");
    let language = |run: &str, normal: &str| {
        let document = open(&docx(&body, (run, normal)));
        read(&tagged_pdf(&document)).lang
    };
    let lang = |val: &str| format!(r#"<w:lang w:val="{val}"/>"#);
    assert_eq!(language(&lang("tr-tr"), "").as_deref(), Some("tr-TR"));
    assert_eq!(
        language(&lang("en-US"), &lang("de-DE")).as_deref(),
        Some("de-DE")
    );
    let east_asian = r#"<w:lang w:val="x-none" w:eastAsia="ja-jp" w:bidi="ar-SA"/>"#;
    assert_eq!(language(east_asian, "").as_deref(), Some("ja-JP"));
    let complex = r#"<w:lang w:bidi="he-IL"/>"#;
    assert_eq!(language(complex, "").as_deref(), Some("he-IL"));
    assert_eq!(language("", ""), None);
}

/// A run of Carlito in the language `lang`, or of no language when it is empty.
fn spoken(lang: &str, text: &str) -> String {
    let lang = if lang.is_empty() {
        String::new()
    } else {
        format!(r#"<w:lang w:val="{lang}"/>"#)
    };
    format!(
        r#"<w:r><w:rPr>{CARLITO_FONTS}{lang}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
    )
}

#[test]
fn gives_each_sequence_of_text_its_language_and_a_part_of_another_language_a_span() {
    let runs = [
        spoken("", "Plain words "),
        spoken("de-DE", "deutsche Worte "),
        spoken("", "again"),
    ]
    .concat();
    let body = format!("<w:p>{runs}</w:p>");
    let mut options = Options::base();
    options.configuration.region = Some(crate::Region::EnSg);
    let document = Document::open(&docx(&body, ("", "")), &carlito(), &options)
        .unwrap()
        .value;
    assert_eq!(document.page_count(), 1);
    let read = read(&tagged_pdf(&document));
    // The runs that name no language, and the paragraph whose mark names none, take the
    // region's tag; the part in German is a span of its primary subtag.
    assert_eq!(read.tree, "Document(P@0(Span[de]@0))");
    let span = |lang: &str| ("Span".to_owned(), Some(lang.to_owned()));
    assert_eq!(
        read.sequences,
        [[span("en-SG"), span("de-DE"), span("en-SG")]]
    );
}

#[test]
fn draws_one_strikethrough_across_a_change_of_language_and_an_item_of_glyphs_for_each() {
    let struck = |lang: &str, text: &str| {
        format!(
            r#"<w:r><w:rPr>{CARLITO_FONTS}<w:strike/><w:lang w:val="{lang}"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
        )
    };
    let runs = [
        struck("en-US", "Plain words "),
        struck("de-DE", "deutsche Worte"),
    ]
    .concat();
    let document = open(&docx(&format!("<w:p>{runs}</w:p>"), ("", "")));
    let page = document.display_list().pages().first().unwrap();
    // The two runs of one face draw one line through both, as Word does, and the glyphs of
    // each language an item that shows that language, after the running head and foot of
    // [`docx`].
    let rects = (page.items().iter()).filter(|item| matches!(item, Item::Rect(_)));
    assert_eq!(rects.count(), 1);
    let texts: Vec<&str> = (page.items().iter())
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some(run.text.as_str()),
            _ => None,
        })
        .collect();
    let body = ["Plain words ", "deutsche Worte"];
    assert_eq!(texts, [["Running head", "Running foot"], body].concat());
    let read = read(&tagged_pdf(&document));
    let span = |lang: &str| ("Span".to_owned(), Some(lang.to_owned()));
    assert_eq!(read.sequences, [[span("en-US"), span("de-DE")]]);
}

#[test]
fn keeps_the_language_tags_as_the_markup_writes_them() {
    let runs = [spoken("en-us", "Plain words "), spoken("pt-BR", "palavras")].concat();
    let body = format!(r#"<w:p><w:pPr><w:rPr><w:lang w:val="en-us"/></w:rPr></w:pPr>{runs}</w:p>"#);
    let read = read(&tagged_pdf(&open(&docx(&body, ("", "")))));
    assert_eq!(read.tree, "Document(P@0(Span[pt]@0))");
    let span = |lang: &str| ("Span".to_owned(), Some(lang.to_owned()));
    assert_eq!(read.sequences, [[span("en-us"), span("pt-BR")]]);
}

#[test]
fn leaves_a_page_whose_item_sources_do_not_match_its_items_untagged_with_a_warning() {
    let mut document = open(&docx(&paragraph("", "Words"), ("", "")));
    assert!(document.write_pdf().unwrap().warnings.is_empty());
    document.item_sources[0].pop();
    let pdf = document.write_pdf().unwrap();
    assert_eq!(pdf.warnings.len(), 1);
    assert_eq!(pdf.warnings.count(&Warning::UntaggedPage { page: 1 }), 1);
    let read = read(&pdf.value);
    assert_eq!(read.tree, "Document");
    assert_eq!(read.pages, [Vec::<String>::new()]);
}

/// Words enough for a paragraph of about `lines` lines on the narrow page of [`SECTION`].
fn words(lines: usize) -> String {
    vec!["The quick brown fox jumps over the lazy dog."; lines].join(" ")
}

/// The body of a document of many narrow pages: a heading, paragraphs kept with the next
/// beside list items of two levels, a paragraph kept whole and with the next, a paragraph of 14
/// lines, a table of 24 rows and a paragraph after a page break.
fn many_pages() -> String {
    let row = |text: &str| {
        format!(
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{}</w:tc><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#,
            paragraph("", text),
            paragraph("", &words(1))
        )
    };
    let rows: String = (0..24).map(|index| row(&format!("Row {index}"))).collect();
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let mut body = vec![paragraph(r#"<w:outlineLvl w:val="0"/>"#, "Heading")];
    for index in 0..12 {
        let kept = if index % 3 == 0 { "<w:keepNext/>" } else { "" };
        body.push(paragraph(kept, &words(2)));
        body.push(item(1, index % 2, &words(1)));
    }
    body.push(paragraph("<w:keepNext/><w:keepLines/>", &words(6)));
    body.push(paragraph("", &words(14)));
    body.push(table);
    body.push(paragraph("<w:pageBreakBefore/>", "After the break"));
    body.concat()
}

#[test]
fn keeps_one_element_for_each_paragraph_through_kept_split_and_moved_lines_on_many_pages() {
    let document = open(&docx(&many_pages(), (r#"<w:lang w:val="en-GB"/>"#, "")));
    assert!(document.page_count() >= 6, "{}", document.page_count());
    let read = read(&tagged_pdf(&document));
    assert_eq!(read.lang.as_deref(), Some("en-GB"));
    assert!(read.tree.starts_with("Document(H1@0 P@0"), "{}", read.tree);
    // The paragraph of 14 lines goes on to the next page in one element.
    assert!(
        read.tree
            .split(' ')
            .any(|element| element.starts_with("P@") && element.contains(',')),
        "{}",
        read.tree
    );
    for kinds in &read.pages {
        assert_eq!(
            kinds.get(..2),
            Some(&["Header".to_owned(), "Footer".to_owned()][..])
        );
        assert!(kinds.contains(&"Span".to_owned()), "{kinds:?}");
    }
}

/// A table cell 2000 twips wide of the cell properties `properties` that holds `content`.
fn cell(properties: &str, content: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{properties}</w:tcPr>{content}</w:tc>"#
    )
}

/// A table row of the row properties `properties` and the cells `cells`.
fn row(properties: &str, cells: &[String]) -> String {
    format!(
        "<w:tr><w:trPr>{properties}</w:trPr>{}</w:tr>",
        cells.concat()
    )
}

/// A table of the table properties `properties`, `columns` grid columns of 2000 twips and the
/// rows `rows`.
fn table(properties: &str, columns: usize, rows: &[String]) -> String {
    let grid = r#"<w:gridCol w:w="2000"/>"#.repeat(columns);
    let width = 2000 * columns;
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="{width}" w:type="dxa"/>{properties}</w:tblPr><w:tblGrid>{grid}</w:tblGrid>{}</w:tbl>"#,
        rows.concat()
    )
}

/// A row of a cell for each text of `texts`, each with one paragraph of the text.
fn text_row(properties: &str, texts: &[&str]) -> String {
    let cells: Vec<String> = texts
        .iter()
        .map(|text| cell("", &paragraph("", text)))
        .collect();
    row(properties, &cells)
}

/// The look of a table whose first row and first column have no formatting of their own.
const PLAIN_LOOK: &str = r#"<w:tblLook w:firstRow="0" w:firstColumn="0"/>"#;

/// The look of a table whose first row alone has formatting of its own.
const FIRST_ROW_LOOK: &str = r#"<w:tblLook w:firstRow="1" w:firstColumn="0"/>"#;

/// The row properties of a row that repeats as a header row on each page.
const HEADER_ROW: &str = "<w:tblHeader/>";

#[test]
fn tags_the_rows_of_a_table_as_its_head_and_body_with_header_cells_as_its_look_says() {
    let rows = [text_row("", &["a", "b"]), text_row("", &["c", "d"])];
    let around = |table: String| [paragraph("", "Before"), table, paragraph("", "After")].concat();
    // A table without a look shows its first row and its first column as the look of a table
    // without one does.
    assert_eq!(
        tree_of(&around(table("", 2, &rows))),
        "Document(P@0 Table(THead(TR(TH(P@0) TH(P@0))) TBody(TR(TH(P@0) TD(P@0)))) P@0)"
    );
    assert_eq!(
        tree_of(&around(table(PLAIN_LOOK, 2, &rows))),
        "Document(P@0 Table(TBody(TR(TD(P@0) TD(P@0)) TR(TD(P@0) TD(P@0)))) P@0)"
    );
    // The head holds the rows that repeat as headers, and without the first row in the look
    // there is no head.
    let headed = [
        text_row(HEADER_ROW, &["a", "b"]),
        text_row(HEADER_ROW, &["c", "d"]),
        text_row("", &["e", "f"]),
    ];
    assert_eq!(
        tree_of(&table(FIRST_ROW_LOOK, 2, &headed)),
        "Document(Table(THead(TR(TH(P@0) TH(P@0)) TR(TH(P@0) TH(P@0))) TBody(TR(TD(P@0) TD(P@0)))))"
    );
    assert_eq!(
        tree_of(&table(PLAIN_LOOK, 2, &headed)),
        "Document(Table(TBody(TR(TD(P@0) TD(P@0)) TR(TD(P@0) TD(P@0)) TR(TD(P@0) TD(P@0)))))"
    );
}

#[test]
fn gives_each_cell_of_a_row_an_element_and_a_cell_that_shows_nothing_no_children() {
    let rows = [
        row(
            "",
            &[cell(r#"<w:gridSpan w:val="2"/>"#, &paragraph("", "wide"))],
        ),
        row(
            "",
            &[
                cell(r#"<w:vMerge w:val="restart"/>"#, &paragraph("", "tall")),
                cell("", &paragraph("", "x")),
            ],
        ),
        row("", &[cell("<w:vMerge/>", "<w:p/>"), cell("", "<w:p/>")]),
    ];
    assert_eq!(
        tree_of(&table(PLAIN_LOOK, 2, &rows)),
        "Document(Table(TBody(TR(TD(P@0)) TR(TD(P@0) TD(P@0)) TR(TD TD))))"
    );
}

#[test]
fn puts_a_nested_table_and_the_lists_of_a_cell_inside_the_cell() {
    let inner = table(PLAIN_LOOK, 1, &[text_row("", &["inner"])]);
    let content = [paragraph("", "outer"), inner, "<w:p/>".to_owned()].concat();
    let nested = table(PLAIN_LOOK, 1, &[row("", &[cell("", &content)])]);
    assert_eq!(
        tree_of(&nested),
        "Document(Table(TBody(TR(TD(P@0 Table(TBody(TR(TD(P@0)))))))))"
    );
    // A list in a cell is a list of the cell, and the table ends the run of lists around it.
    let listed = [item(1, 0, "one"), item(1, 0, "two")].concat();
    let body = [
        item(1, 0, "zero"),
        table(PLAIN_LOOK, 1, &[row("", &[cell("", &listed)])]),
        item(1, 0, "three"),
    ]
    .concat();
    let list_item = "LI(Lbl@0 LBody@0)";
    assert_eq!(
        tree_of(&body),
        format!(
            "Document(L({list_item}) Table(TBody(TR(TD(L({list_item} {list_item}))))) L({list_item}))"
        )
    );
}

#[test]
fn tags_the_text_of_a_cell_that_the_exact_height_of_its_row_clips() {
    let exact = r#"<w:trHeight w:val="300" w:hRule="exact"/>"#;
    let rows = [
        row(exact, &[cell("", &paragraph("", &words(3)))]),
        text_row("", &["below"]),
    ];
    assert_eq!(
        tree_of(&table(PLAIN_LOOK, 1, &rows)),
        "Document(Table(TBody(TR(TD(P@0)) TR(TD(P@0)))))"
    );
}

#[test]
fn repeats_the_head_rows_of_a_table_on_each_page_as_rows_of_its_head() {
    let mut rows = vec![text_row(HEADER_ROW, &["Name", "Value"])];
    rows.extend((0..16).map(|index| text_row("", &[&format!("Row {index}"), "words"])));
    let document = open(&docx(&table(FIRST_ROW_LOOK, 2, &rows), ("", "")));
    assert!(document.page_count() >= 2, "{}", document.page_count());
    let tree = read(&tagged_pdf(&document)).tree;
    let heads: String = (0..document.page_count())
        .map(|page| format!("TR(TH(P@{page}) TH(P@{page}))"))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        tree.starts_with(&format!("Document(Table(THead({heads}) TBody(TR(TD(P@0)")),
        "{tree}"
    );
}

/// A paragraph of Carlito whose text `before`, `linked` and `after` follow each other, with
/// `linked` in a blue run of a hyperlink to the bookmark `target`.
fn linked(before: &str, linked: &str, after: &str) -> String {
    let run =
        |text: &str| format!(r#"<w:r>{CARLITO_RUN}<w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let blue = format!(
        r#"<w:r><w:rPr>{CARLITO_FONTS}<w:color w:val="0000FF"/></w:rPr><w:t xml:space="preserve">{linked}</w:t></w:r>"#
    );
    format!(
        r#"<w:p>{}<w:hyperlink w:anchor="target">{blue}</w:hyperlink>{}</w:p>"#,
        run(before),
        run(after)
    )
}

/// A paragraph that holds the bookmark `target`.
fn target() -> String {
    format!(
        r#"<w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r>{CARLITO_RUN}<w:t>Target</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
    )
}

#[test]
fn names_the_annotation_of_a_hyperlink_by_a_link_element_that_holds_its_text_in_a_span() {
    let body = [linked("Before ", "linked", " after"), target()].concat();
    let document = open(&docx(&body, ("", "")));
    let pdf = tagged_pdf(&document);
    assert_eq!(read(&pdf).tree, "Document(P@0(Link(OBJR Span@0)) P@0)");
    assert_eq!(link_annotations(&pdf), (1, 1));
    // A link over two lines has an annotation on each, and one link element names both.
    let long = [linked("", &words(2), " after"), target()].concat();
    let document = open(&docx(&long, ("", "")));
    let pdf = tagged_pdf(&document);
    assert_eq!(read(&pdf).tree, "Document(P@0(Link(OBJR OBJR Span@0)) P@0)");
    assert_eq!(link_annotations(&pdf), (2, 2));
}

#[test]
fn tags_a_hyperlink_in_a_table_cell_inside_the_cell_s_paragraph() {
    let content = linked("See ", "here", "");
    let body = [
        table(PLAIN_LOOK, 1, &[row("", &[cell("", &content)])]),
        target(),
    ]
    .concat();
    let document = open(&docx(&body, ("", "")));
    let pdf = tagged_pdf(&document);
    assert_eq!(
        read(&pdf).tree,
        "Document(Table(TBody(TR(TD(P@0(Link(OBJR Span@0)))))) P@0)"
    );
    assert_eq!(link_annotations(&pdf), (1, 1));
}

/// A run of an inline picture of 36 by 18 points of the picture of [`docx`], whose drawing the
/// text `alt` describes (`descr`): no text when it is empty.
fn picture(alt: &str) -> String {
    format!(
        r#"<w:r><w:drawing {NAMESPACES}><wp:inline><wp:extent cx="457200" cy="228600"/><wp:docPr id="1" name="Picture" descr="{alt}"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="{PICTURE}"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

/// A paragraph of the paragraph properties `properties` that holds the runs `runs`.
fn holding(properties: &str, runs: &str) -> String {
    format!("<w:p><w:pPr>{properties}</w:pPr>{runs}</w:p>")
}

#[test]
fn tags_each_picture_of_the_body_as_a_figure_of_the_element_that_holds_its_paragraph() {
    let numbered = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#;
    let in_cell = holding("", &picture("In a cell"));
    let body = [
        paragraph("", "Before"),
        holding("", &picture("A black square")),
        holding(numbered, &picture("")),
        table(PLAIN_LOOK, 1, &[row("", &[cell("", &in_cell)])]),
    ]
    .concat();
    let document = open(&docx(&body, ("", "")));
    assert_eq!(document.page_count(), 1);
    let read = read(&tagged_pdf(&document));
    // A figure lies in the element that holds its paragraph's elements, or in the body of the
    // list item of a list paragraph, and has the text that describes its drawing when the
    // drawing names one.
    assert_eq!(
        read.tree,
        "Document(P@0 Figure{A black square}@0 L(LI(Lbl@0 LBody(Figure@0))) Table(TBody(TR(TD(Figure{In a cell}@0)))))"
    );
    // The content of a figure is a sequence of no language that holds no text, beside the
    // sequences of text in the machine region's language.
    let text = ("Span".to_owned(), Some("en-SG".to_owned()));
    let figure = ("P".to_owned(), None);
    assert_eq!(
        read.sequences,
        [[text.clone(), figure.clone(), text, figure.clone(), figure]]
    );
    assert_picture_boxes(&read.figure_boxes, &document);
}

/// Checks that the figures of the boxes `figures` have the boxes of the pictures that the
/// first page of `document` draws, one each in some order, within a dot of 1/600 inch, on which
/// the writer puts a picture's edges: the
/// box of each picture as [`Read::figure_boxes`] gives a box, from the bottom of the page of
/// the display list, whose height is the device's.
fn assert_picture_boxes(figures: &[Vec<f32>], document: &Document) {
    let page = document.display_list().pages().first().unwrap();
    let height = page.height().points_f64();
    let pictures: Vec<[f64; 4]> = (page.painted().into_iter())
        .filter_map(|painted| match painted {
            Painted::Image(image) => Some(image),
            _ => None,
        })
        .map(|image| {
            let (left, top) = (image.x.points_f64(), image.y.points_f64());
            let right = left + image.width.points_f64();
            let bottom = top + image.height.points_f64();
            [left, height - bottom, right, height - top]
        })
        .collect();
    assert_eq!(figures.len(), pictures.len());
    for figure in figures {
        let same = |picture: &[f64; 4]| {
            (figure.iter().zip(picture))
                .all(|(found, drawn)| (f64::from(*found) - drawn).abs() < 72.0 / 600.0)
        };
        assert!(pictures.iter().any(same), "{figure:?} {pictures:?}");
    }
}

/// A run of a floating picture of 36 by 18 points of the picture of [`docx`], without a wrap,
/// whose top left corner lies `left` and `top` points from the page's, and whose drawing the
/// text `alt` describes.
fn floating_picture(alt: &str, (left, top): (i64, i64)) -> String {
    let (x, y) = (left * 12_700, top * 12_700);
    format!(
        r#"<w:r><w:drawing {NAMESPACES}><wp:anchor><wp:positionH relativeFrom="page"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>{y}</wp:posOffset></wp:positionV><wp:extent cx="457200" cy="228600"/><wp:wrapNone/><wp:docPr id="2" name="Floating" descr="{alt}"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="{PICTURE}"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
    )
}

#[test]
fn tags_a_floating_picture_as_a_figure_of_the_element_that_holds_its_anchor_paragraph() {
    let words = |text: &str| format!(r"<w:r>{CARLITO_RUN}<w:t>{text}</w:t></w:r>");
    let anchored = |alt: &str, top: i64, text: &str| {
        holding(
            "",
            &[floating_picture(alt, (180, top)), words(text)].concat(),
        )
    };
    let in_cell = anchored("In a cell", 120, "Cell");
    let body = [
        anchored("Floating", 60, "Anchor"),
        paragraph("", "After"),
        table(PLAIN_LOOK, 1, &[row("", &[cell("", &in_cell)])]),
    ]
    .concat();
    let document = open(&docx(&body, ("", "")));
    assert_eq!(document.page_count(), 1);
    let read = read(&tagged_pdf(&document));
    // A drawing in front of the text comes after the page's text, and one of a cell after the
    // cell's text.
    assert_eq!(
        read.tree,
        "Document(P@0 P@0 Table(TBody(TR(TD(P@0 Figure{In a cell}@0)))) Figure{Floating}@0)"
    );
    assert_picture_boxes(&read.figure_boxes, &document);
}

/// A run of Carlito of the text `text`.
fn text_run(text: &str) -> String {
    format!(r#"<w:r>{CARLITO_RUN}<w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// A run of Carlito that holds `content`.
fn run_of(content: &str) -> String {
    format!("<w:r>{CARLITO_RUN}{content}</w:r>")
}

/// A superscript run of Carlito that holds the note reference `reference`, as the reference
/// styles of Word's notes show the mark.
fn reference_run(reference: &str) -> String {
    format!(
        r#"<w:r><w:rPr>{CARLITO_FONTS}<w:vertAlign w:val="superscript"/></w:rPr>{reference}</w:r>"#
    )
}

/// The DOCX file of the body `body` with the footnote 1 and the endnote 1, each the note's
/// mark and a word in its first paragraph, a footnote of a second paragraph of a word and an
/// empty third one.
fn noted(body: &str) -> Vec<u8> {
    let first = |mark: &str| format!("<w:p>{}{}</w:p>", run_of(mark), text_run(" Noted"));
    let footnote = format!(
        r#"<w:footnote w:id="1">{}<w:p>{}</w:p><w:p/></w:footnote>"#,
        first("<w:footnoteRef/>"),
        text_run("More")
    );
    let endnote = format!(
        r#"<w:endnote w:id="1">{}</w:endnote>"#,
        first("<w:endnoteRef/>")
    );
    package(body, ("", ""))
        .word_part(
            "footnotes",
            "footnotes",
            "footnotes.xml",
            "footnotes",
            &footnote,
        )
        .word_part("endnotes", "endnotes", "endnotes.xml", "endnotes", &endnote)
        .zip()
        .unwrap()
}

#[test]
fn tags_each_note_inside_the_link_of_its_reference_after_the_span_of_the_mark() {
    let referring = [
        text_run("Before"),
        reference_run(r#"<w:footnoteReference w:id="1"/>"#),
        text_run(" and"),
        reference_run(r#"<w:endnoteReference w:id="1"/>"#),
        text_run(" after."),
    ]
    .concat();
    let body = format!("<w:p>{referring}</w:p>{}", paragraph("", "Plain words"));
    let document = open(&noted(&body));
    assert_eq!(document.page_count(), 1);
    let pdf = tagged_pdf(&document);
    assert_eq!(
        read(&pdf).tree,
        "Document(P@0(Link(OBJR Span@0 Footnote(P@0 P@0)) Link(OBJR Span@0 Endnote(P@0))) P@0)"
    );
    assert_eq!(link_annotations(&pdf), (2, 2));
    assert_eq!(link_pages(&pdf), [(0, Some(0)), (0, Some(0))]);
}

#[test]
fn links_a_note_reference_to_the_page_of_its_note() {
    let referring = [
        text_run("Before"),
        reference_run(r#"<w:endnoteReference w:id="1"/>"#),
    ]
    .concat();
    let page_break = run_of(r#"<w:br w:type="page"/>"#);
    let body = format!(
        "<w:p>{referring}</w:p><w:p>{page_break}</w:p>{}",
        paragraph("", "Plain words")
    );
    let document = open(&noted(&body));
    assert_eq!(document.page_count(), 2);
    let pdf = tagged_pdf(&document);
    assert_eq!(link_pages(&pdf), [(0, Some(1))]);
    assert_eq!(
        read(&pdf).tree,
        "Document(P@0(Link(OBJR Span@0 Endnote(P@1))) P@1)"
    );
}
