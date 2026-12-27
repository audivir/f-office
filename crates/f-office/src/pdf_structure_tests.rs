//! Tests that lay out DOCX files, write them as tagged PDFs and read the language, the
//! structure tree and the marked content back with hayro's syntax reader.

use std::fmt::Write as _;

use f_office_docx::testing::{self, WordParts as _};
use hayro::RenderSettings;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::content::TypedIter;
use hayro::hayro_syntax::content::ops::TypedInstruction;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as PdfName, ObjRef, Stream, String as PdfString,
};
use hayro::hayro_syntax::xref::XRef;

use super::{Document, Options, Warning};
use crate::pdf_tests::draw_pdf;
use crate::test_fonts::{CARLITO_FONTS, CARLITO_RUN, carlito};

/// What a reader finds of the structure of a tagged PDF.
struct Read {
    /// The catalog's language (`/Lang`).
    lang: Option<String>,
    /// The catalog's mark of a tagged PDF (`/MarkInfo /Marked`).
    marked: Option<bool>,
    /// The structure tree as one line: each element as its role, the pages of its
    /// marked-content sequences after `@`, and its child elements in parentheses.
    tree: String,
    /// For each page, the kinds of its marked-content sequences at the top level of its
    /// content stream, a run of one kind once: `Span` for content, the subtype of a pagination
    /// artifact such as `Header`, and `Artifact` for an artifact without a property list.
    pages: Vec<Vec<String>>,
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

/// The pages of the marked content of `element`, a run of one page once, and its child
/// elements.
fn kids(element: &Dict<'_>, pages: &[ObjRef]) -> (Vec<usize>, Vec<ObjRef>) {
    let mut content_pages = Vec::new();
    let mut children = Vec::new();
    for child in element.get::<Array<'_>>(b"K").unwrap().raw_iter() {
        match child {
            MaybeRef::Ref(child) => children.push(child),
            MaybeRef::NotRef(object) => {
                let page = content_page(&object.into_dict().unwrap(), pages);
                if content_pages.last() != Some(&page) {
                    content_pages.push(page);
                }
            }
        }
    }
    (content_pages, children)
}

/// The element `id` and its descendants as [`Read::tree`] gives them, with the pages of their
/// content by the place of each page's reference in `pages`.
fn element_tree(xref: &XRef, id: ObjRef, pages: &[ObjRef]) -> String {
    let element = xref.get::<Dict<'_>>(id.into()).unwrap();
    assert_eq!(name(&element, b"Type").as_deref(), Some("StructElem"));
    let mut tree = name(&element, b"S").unwrap();
    let (content_pages, children) = kids(&element, pages);
    if !content_pages.is_empty() {
        let listed: Vec<String> = content_pages.iter().map(usize::to_string).collect();
        let _ = write!(tree, "@{}", listed.join(","));
    }
    if !children.is_empty() {
        let children: Vec<String> = children
            .into_iter()
            .map(|child| element_tree(xref, child, pages))
            .collect();
        let _ = write!(tree, "({})", children.join(" "));
    }
    tree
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
    let pages = page_refs
        .iter()
        .map(|id| {
            let page = xref.get::<Dict<'_>>((*id).into()).unwrap();
            let stream = page.get::<Stream<'_>>(b"Contents").unwrap();
            sequence_kinds(&stream.decoded().unwrap())
        })
        .collect();
    let tree = catalog
        .get_ref(b"StructTreeRoot")
        .map_or_else(String::new, |tree_root| {
            let root = xref.get::<Dict<'_>>(tree_root.into()).unwrap();
            element_tree(xref, root.get_ref(b"K").unwrap(), &page_refs)
        });
    Read {
        lang: catalog
            .get::<PdfString<'_>>(b"Lang")
            .map(|lang| String::from_utf8(lang.as_bytes().to_vec()).unwrap()),
        marked: catalog
            .get::<Dict<'_>>(b"MarkInfo")
            .and_then(|info| info.get::<bool>(b"Marked")),
        tree,
        pages,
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

/// A DOCX file of the body `body`, the styles of [`styles`] of `run` and `normal`, the lists
/// of [`numbering`], and a header and a footer of one paragraph each.
fn docx(body: &str, (run, normal): (&str, &str)) -> Vec<u8> {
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
        .zip()
        .unwrap()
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
