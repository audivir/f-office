//! Round trips of the redline across every story: accepting all of its changes gives the
//! revised document and rejecting them gives the original, in the body, the headers and
//! footers, the notes and the text boxes, with the text and the run, paragraph, table and
//! section properties of each. The redline and both reviews are valid packages, and the redline
//! of the same two documents is the same bytes each time.

use std::fmt::Write as _;

use f_office_docx::testing::{self, WordParts as _};
use f_office_opc::{Limits, Package, Relationship};
use f_office_xml::{Document as XmlDoc, NodeId};

use super::{BALLOON_STYLE, assert_package_valid, content_types, open_mode, p};
use crate::edit::{At, EditLimits, EditOptions, Operation, TrackChanges, Verb, apply};
use f_office_docx::redline::testing::{RELATIONSHIP_ATTRIBUTES, STRICT_ALIASES, canonical};
use f_office_docx::testing::MAIN as W_NS;

use crate::redline::redline;
use crate::{MarkupMode, Target};

/// The start of the content type of a part of WordprocessingML.
const CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";

/// The namespaces of a drawing with a text box: `wp`, `a` and `wps`.
const DRAWING_NAMESPACES: &str = concat!(
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape""#,
);

/// The markers of a tracked change in a part, as the redline writes them.
const CHANGES: [&str; 5] = [
    "<w:ins ",
    "<w:del ",
    "<w:moveFrom ",
    "<w:moveTo ",
    "Change ",
];

/// The text that a view shows for each element of a run that holds no text of its own.
const RUN_MARKS: [(&str, &str); 5] = [
    ("tab", "\t"),
    ("br", "\n"),
    ("cr", "\n"),
    ("footnoteRef", "{ref}"),
    ("endnoteRef", "{ref}"),
];

/// A part of a test document beside its main part: the ID and the type of the main part's
/// relationship to it, its file name in `word/`, its root and its content.
struct Part {
    id: &'static str,
    kind: &'static str,
    target: &'static str,
    root: &'static str,
    content: String,
}

fn header(id: &'static str, target: &'static str, text: &str) -> Part {
    Part {
        id,
        kind: "header",
        target,
        root: "hdr",
        content: p(text),
    }
}

fn footer(id: &'static str, target: &'static str, text: &str) -> Part {
    Part {
        id,
        kind: "footer",
        target,
        root: "ftr",
        content: p(text),
    }
}

/// A notes part of the kind `kind` (`footnote` or `endnote`) with its two separators and a
/// note of each ID and text of `notes`.
fn notes(kind: &'static str, notes: &[(&str, &str)]) -> Part {
    let mut content = format!(
        concat!(
            r#"<w:{0} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{0}>"#,
            r#"<w:{0} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{0}>"#,
        ),
        kind
    );
    for (id, text) in notes {
        let _ = write!(
            content,
            r#"<w:{kind} w:id="{id}"><w:p><w:r><w:{kind}Ref/></w:r><w:r><w:t xml:space="preserve"> {text}</w:t></w:r></w:p></w:{kind}>"#
        );
    }
    let (id, target, root) = match kind {
        "footnote" => ("rId20", "footnotes.xml", "footnotes"),
        _ => ("rId21", "endnotes.xml", "endnotes"),
    };
    Part {
        id,
        kind: root,
        target,
        root,
        content,
    }
}

/// A package whose body is `body`, with a styles part and the parts `parts`.
fn document(body: &str, parts: &[Part]) -> Vec<u8> {
    let mut overrides = String::new();
    let mut builder =
        testing::docx(body).word_part("rId1", "styles", "styles.xml", "styles", BALLOON_STYLE);
    for part in parts {
        let _ = write!(
            overrides,
            r#"<Override PartName="/word/{}" ContentType="{CONTENT_TYPE}{}+xml"/>"#,
            part.target, part.kind
        );
        builder = builder.word_part(part.id, part.kind, part.target, part.root, &part.content);
    }
    let types = content_types(false).replace("</Types>", &format!("{overrides}</Types>"));
    builder.part("[Content_Types].xml", types).zip().unwrap()
}

fn track() -> TrackChanges {
    TrackChanges::new("Reviewer".to_owned())
}

/// The track of the changes of a moved clause, which needs a date.
fn dated() -> TrackChanges {
    let mut track = track();
    track.date = Some("2026-12-19T00:00:00Z".to_owned());
    track
}

/// The redline of `original` and `revised`, after the checks of the round trip.
fn round_trip(original: &[u8], revised: &[u8]) -> Vec<u8> {
    round_trip_with(original, revised, &track())
}

/// The redline of `original` and `revised` with the changes of `track`, after the checks of
/// the round trip.
fn round_trip_with(original: &[u8], revised: &[u8], track: &TrackChanges) -> Vec<u8> {
    let redlined = redline(original, revised, track, EditLimits::default())
        .unwrap()
        .value
        .docx;
    let again = redline(original, revised, track, EditLimits::default())
        .unwrap()
        .value
        .docx;
    assert!(
        redlined == again,
        "two redlines of the same documents differ"
    );
    assert_package_valid(&redlined);
    let accepted = reviewed(&redlined, Verb::Accept);
    let rejected = reviewed(&redlined, Verb::Reject);
    assert_package_valid(&accepted);
    assert_package_valid(&rejected);
    assert_eq!(
        view(&accepted),
        view(revised),
        "accepting gives the revised document"
    );
    assert_eq!(
        view(&rejected),
        view(original),
        "rejecting gives the original"
    );
    redlined
}

/// `docx` with every tracked change of each of its stories accepted or rejected.
fn reviewed(docx: &[u8], verb: Verb) -> Vec<u8> {
    let package = Package::open(docx, &Limits::default()).unwrap();
    let main = package.main_document().unwrap();
    let mut parts = vec![None];
    parts.extend(
        (package.relationships(&main).unwrap().relationships.iter())
            .filter(|rel| {
                !rel.external
                    && std::path::Path::new(&rel.target)
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("xml"))
            })
            .map(|rel| Some(rel.target.clone())),
    );
    let operations: Vec<Operation> = (parts.into_iter())
        .filter(|part| {
            let bytes = package
                .part(part.as_deref().unwrap_or(&main))
                .unwrap_or_default();
            let xml = String::from_utf8_lossy(bytes);
            CHANGES.iter().any(|change| xml.contains(change))
        })
        .map(|part| {
            let mut operation = Operation::new(verb);
            operation.part = part;
            operation.at = Some(At::AllRevisions);
            operation
        })
        .collect();
    if operations.is_empty() {
        return docx.to_vec();
    }
    let blocks = open_mode(docx, MarkupMode::NoMarkup).text_blocks().to_vec();
    apply(
        docx,
        &blocks,
        &operations,
        Target::default(),
        &EditOptions::default(),
    )
    .unwrap()
    .value
    .docx
}

/// A document as the round trips compare it: each story by its name, with a line for each
/// paragraph, table, row, cell and section. A header or footer without text counts as none.
type View = Vec<(String, Vec<String>)>;

fn parse(bytes: &[u8]) -> XmlDoc {
    XmlDoc::parse_with_aliases(bytes, &f_office_xml::Limits::default(), STRICT_ALIASES).unwrap()
}

fn view(docx: &[u8]) -> View {
    let package = Package::open(docx, &Limits::default()).unwrap();
    let main = package.main_document().unwrap();
    let rels = package.relationships(&main).unwrap().relationships.clone();
    let doc = parse(package.part(&main).unwrap());
    let body = doc.child(doc.root().unwrap(), W_NS, "body").unwrap();
    let mut reader = Reader::default();
    let mut stories = vec![("body".to_owned(), reader.blocks(&doc, body))];
    for (index, sect) in sections(&doc, body).into_iter().enumerate() {
        for reference in doc.child_elements(sect) {
            let Some(kind) = (["headerReference", "footerReference"].into_iter())
                .find(|local| doc.is(reference, W_NS, local))
            else {
                continue;
            };
            let slot = doc
                .attribute(reference, Some(W_NS), "type")
                .unwrap_or("default");
            let id = (RELATIONSHIP_ATTRIBUTES.iter())
                .find_map(|namespace| doc.attribute(reference, Some(namespace), "id"))
                .unwrap();
            let part = parse(package.part(&target(&rels, |rel| rel.id == id)).unwrap());
            let lines = reader.blocks(&part, part.root().unwrap());
            if lines
                .iter()
                .any(|line| line.starts_with("p:") && !line.ends_with('|'))
            {
                stories.push((format!("{kind}:{index}:{slot}"), lines));
            }
        }
    }
    let mut seen = 0;
    while let Some((kind, id)) = reader.notes.get(seen).cloned() {
        seen += 1;
        let end = if kind == "footnote" {
            "/footnotes"
        } else {
            "/endnotes"
        };
        let part = parse(
            package
                .part(&target(&rels, |rel| rel.rel_type.ends_with(end)))
                .unwrap(),
        );
        let root = part.root().unwrap();
        let note = (part.child_elements(root))
            .find(|&note| part.attribute(note, Some(W_NS), "id") == Some(id.as_str()))
            .unwrap();
        stories.push((format!("{kind}:{seen}"), reader.blocks(&part, note)));
    }
    stories
}

/// The target part of the relationship of `rels` that `which` finds.
fn target(rels: &[Relationship], which: impl Fn(&Relationship) -> bool) -> String {
    rels.iter().find(|rel| which(rel)).unwrap().target.clone()
}

/// The properties of the sections of the body `body`, in order.
fn sections(doc: &XmlDoc, body: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    for child in doc.child_elements(body) {
        let inner = (doc.child(child, W_NS, "pPr")).and_then(|ppr| doc.child(ppr, W_NS, "sectPr"));
        out.extend(inner);
        if doc.is(child, W_NS, "sectPr") {
            out.push(child);
        }
    }
    out
}

/// The children of the properties `node` of `doc` as they compare, but those of `skip`.
fn properties(doc: &XmlDoc, node: Option<NodeId>, skip: &[&str]) -> String {
    node.map_or_else(String::new, |node| canonical(doc, node, skip))
}

/// The reading of a document's stories into lines, with the notes that their references name,
/// in order.
#[derive(Default)]
struct Reader {
    notes: Vec<(String, String)>,
}

impl Reader {
    fn blocks(&mut self, doc: &XmlDoc, container: NodeId) -> Vec<String> {
        let mut lines = Vec::new();
        self.push_blocks(doc, container, &mut lines);
        lines
    }

    fn push_blocks(&mut self, doc: &XmlDoc, container: NodeId, lines: &mut Vec<String>) {
        for child in doc.child_elements(container) {
            if doc.is(child, W_NS, "p") {
                self.paragraph(doc, child, lines);
            } else if doc.is(child, W_NS, "tbl") {
                self.table(doc, child, lines);
            } else if doc.is(child, W_NS, "sectPr") {
                lines.push(section_line(doc, child));
            } else if ["sdt", "sdtContent", "customXml"]
                .iter()
                .any(|local| doc.is(child, W_NS, local))
            {
                self.push_blocks(doc, child, lines);
            }
        }
    }

    fn paragraph(&mut self, doc: &XmlDoc, node: NodeId, lines: &mut Vec<String>) {
        let ppr = doc.child(node, W_NS, "pPr");
        let mut runs: Vec<(String, String)> = Vec::new();
        let mut boxes = Vec::new();
        self.runs(doc, node, &mut runs, &mut boxes);
        let mut line = format!(
            "p:{}|",
            properties(doc, ppr, &["rPr", "sectPr", "pPrChange"])
        );
        for (rpr, text) in runs {
            if !rpr.is_empty() {
                let _ = write!(line, "[{rpr}]");
            }
            line.push_str(&text);
        }
        lines.push(line);
        lines.extend(boxes);
        if let Some(sect) = ppr.and_then(|ppr| doc.child(ppr, W_NS, "sectPr")) {
            lines.push(section_line(doc, sect));
        }
    }

    /// Pushes the runs inside `node` to `runs`, each run's properties with its text, joined
    /// with the run before it when they have the same properties, and the lines of their text
    /// boxes to `boxes`.
    fn runs(
        &mut self,
        doc: &XmlDoc,
        node: NodeId,
        runs: &mut Vec<(String, String)>,
        boxes: &mut Vec<String>,
    ) {
        for child in doc.child_elements(node) {
            if doc.is(child, W_NS, "r") {
                let rpr = properties(doc, doc.child(child, W_NS, "rPr"), &["rPrChange"]);
                let text = self.run_text(doc, child, boxes);
                match runs.last_mut() {
                    _ if text.is_empty() => {}
                    Some((last, held)) if *last == rpr => held.push_str(&text),
                    _ => runs.push((rpr, text)),
                }
            } else if !doc.is(child, W_NS, "pPr") {
                self.runs(doc, child, runs, boxes);
            }
        }
    }

    fn run_text(&mut self, doc: &XmlDoc, run: NodeId, boxes: &mut Vec<String>) -> String {
        (doc.child_elements(run))
            .map(|child| self.child_text(doc, child, boxes))
            .collect()
    }

    /// The text that the element `child` of a run shows, with the notes that it names kept and
    /// the lines of the text boxes of a drawing pushed to `boxes`.
    fn child_text(&mut self, doc: &XmlDoc, child: NodeId, boxes: &mut Vec<String>) -> String {
        let is = |local: &str| doc.is(child, W_NS, local);
        if is("t") {
            return doc.text_content(child);
        }
        if is("delText") {
            return format!("<deleted {}>", doc.text_content(child));
        }
        if let Some(kind) = ["footnote", "endnote"]
            .into_iter()
            .find(|kind| is(&format!("{kind}Reference")))
        {
            let id = doc.attribute(child, Some(W_NS), "id").unwrap_or_default();
            self.notes.push((kind.to_owned(), id.to_owned()));
            return format!("{{{kind}}}");
        }
        if is("drawing") {
            let mut found = Vec::new();
            text_boxes(doc, child, &mut found);
            for content in found {
                boxes.push("box:".to_owned());
                boxes.extend(self.blocks(doc, content));
            }
            return "{drawing}".to_owned();
        }
        (RUN_MARKS.iter())
            .find(|(local, _)| is(local))
            .map_or_default(|(_, shown)| (*shown).to_owned())
    }

    fn table(&mut self, doc: &XmlDoc, table: NodeId, lines: &mut Vec<String>) {
        lines.push(format!(
            "tbl:{}|{}",
            properties(doc, doc.child(table, W_NS, "tblPr"), &["tblPrChange"]),
            properties(doc, doc.child(table, W_NS, "tblGrid"), &["tblGridChange"]),
        ));
        for row in doc
            .child_elements(table)
            .filter(|&row| doc.is(row, W_NS, "tr"))
        {
            let trpr = doc.child(row, W_NS, "trPr");
            lines.push(format!("tr:{}", properties(doc, trpr, &["trPrChange"])));
            for cell in doc
                .child_elements(row)
                .filter(|&cell| doc.is(cell, W_NS, "tc"))
            {
                let cell_properties = doc.child(cell, W_NS, "tcPr");
                lines.push(format!(
                    "tc:{}",
                    properties(doc, cell_properties, &["tcPrChange"])
                ));
                self.push_blocks(doc, cell, lines);
            }
        }
    }
}

fn section_line(doc: &XmlDoc, sect: NodeId) -> String {
    let skip = ["headerReference", "footerReference", "sectPrChange"];
    format!("sect:{}", properties(doc, Some(sect), &skip))
}

/// Pushes the text boxes below `node` to `out`, in document order.
fn text_boxes(doc: &XmlDoc, node: NodeId, out: &mut Vec<NodeId>) {
    for child in doc.child_elements(node) {
        if doc.is(child, W_NS, "txbxContent") {
            out.push(child);
        } else {
            text_boxes(doc, child, out);
        }
    }
}

/// The text of the part `name` of `docx`.
fn part_xml(docx: &[u8], name: &str) -> String {
    let package = Package::open(docx, &Limits::default()).unwrap();
    String::from_utf8(package.part(name).unwrap().to_vec()).unwrap()
}

fn count(xml: &str, needle: &str) -> usize {
    xml.matches(needle).count()
}

/// The numbers of insertions and deletions of `xml`.
fn changes(xml: &str) -> (usize, usize) {
    (count(xml, "<w:ins "), count(xml, "<w:del "))
}

/// A body of the paragraph `text` and a section with the default header `rId8` and footer
/// `rId9`.
fn with_running(text: &str, header_text: &str, footer_text: &str) -> Vec<u8> {
    let body = format!(
        r#"{}<w:sectPr><w:headerReference w:type="default" r:id="rId8"/><w:footerReference w:type="default" r:id="rId9"/></w:sectPr>"#,
        p(text)
    );
    document(
        &body,
        &[
            header("rId8", "header1.xml", header_text),
            footer("rId9", "footer1.xml", footer_text),
        ],
    )
}

#[test]
fn redline_tracks_the_changes_of_the_running_headers_and_footers() {
    let redlined = round_trip(
        &with_running("The terms.", "Acme draft of May", "Page one of the plan"),
        &with_running("The terms.", "Acme final of June", "Page two of the plan"),
    );
    assert_eq!(changes(&part_xml(&redlined, "word/header1.xml")), (1, 1));
    assert_eq!(changes(&part_xml(&redlined, "word/footer1.xml")), (1, 1));
    assert_eq!(changes(&part_xml(&redlined, testing::DOCUMENT)), (0, 0));
}

/// A header pairs with the revised document's header of the same section and slot, whatever
/// the IDs and names of their relationships and parts.
#[test]
fn redline_pairs_headers_by_section_and_slot() {
    let revised_body = format!(
        r#"{}<w:sectPr><w:headerReference w:type="default" r:id="rId5"/></w:sectPr>"#,
        p("The terms.")
    );
    let original_body = revised_body.replace("rId5", "rId8");
    let redlined = round_trip(
        &document(
            &original_body,
            &[header("rId8", "header1.xml", "Acme draft")],
        ),
        &document(
            &revised_body,
            &[header("rId5", "header3.xml", "Acme final")],
        ),
    );
    assert_eq!(changes(&part_xml(&redlined, "word/header1.xml")), (1, 1));
    let package = Package::open(&redlined, &Limits::default()).unwrap();
    assert!(package.part("word/header3.xml").is_none());
}

/// A header that only the revised document has comes in as a new part with its content
/// inserted, and its section gains the reference with a record of its old properties.
#[test]
fn redline_brings_a_new_first_page_header_into_its_section() {
    let section = |first: &str| {
        format!(
            r#"{}<w:sectPr><w:headerReference w:type="default" r:id="rId8"/>{first}</w:sectPr>"#,
            p("The terms.")
        )
    };
    let original = document(&section(""), &[header("rId8", "header1.xml", "Acme")]);
    let revised = document(
        &section(r#"<w:headerReference w:type="first" r:id="rId9"/><w:titlePg/>"#),
        &[
            header("rId8", "header1.xml", "Acme"),
            header("rId9", "header2.xml", "Confidential draft"),
        ],
    );
    let redlined = round_trip(&original, &revised);
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(count(&main, "<w:sectPrChange "), 1, "{main}");
    assert_eq!(count(&main, r#"w:type="first""#), 1, "{main}");
    let new = part_xml(&redlined, "word/header2.xml");
    assert!(
        new.contains("<w:ins ") && new.contains("Confidential draft"),
        "{new}"
    );
}

/// A footer that the revised document lacks keeps its part, with its content deleted.
#[test]
fn redline_deletes_the_content_of_a_footer_that_goes() {
    let with_footer = format!(
        r#"{}<w:sectPr><w:footerReference w:type="default" r:id="rId9"/></w:sectPr>"#,
        p("The terms.")
    );
    let without = format!("{}<w:sectPr/>", p("The terms."));
    let redlined = round_trip(
        &document(&with_footer, &[footer("rId9", "footer1.xml", "Page one")]),
        &document(&without, &[]),
    );
    assert_eq!(changes(&part_xml(&redlined, "word/footer1.xml")).1, 1);
}

/// A paragraph with a reference to the footnote 1 and the endnote 1.
fn noted(text: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t>{text}</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#
    )
}

#[test]
fn redline_compares_the_notes_whose_references_stay() {
    let document_of = |footnote: &str, endnote: &str| {
        document(
            &noted("Fees apply."),
            &[
                notes("footnote", &[("1", footnote)]),
                notes("endnote", &[("1", endnote)]),
            ],
        )
    };
    let redlined = round_trip(
        &document_of("Net 30 days.", "See the price list."),
        &document_of("Net 45 days.", "See the new price list."),
    );
    assert_eq!(changes(&part_xml(&redlined, "word/footnotes.xml")), (1, 1));
    assert_eq!(changes(&part_xml(&redlined, "word/endnotes.xml")), (1, 0));
    assert_eq!(changes(&part_xml(&redlined, testing::DOCUMENT)), (0, 0));
}

#[test]
fn redline_brings_a_new_footnote_with_its_content_inserted() {
    let reference =
        r#"<w:p><w:r><w:t>Fees apply.</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let revised = document(reference, &[notes("footnote", &[("1", "Net 30 days.")])]);
    for original in [
        document(&p("Fees apply."), &[notes("footnote", &[])]),
        document(&p("Fees apply."), &[]),
    ] {
        let redlined = round_trip(&original, &revised);
        let footnotes = part_xml(&redlined, "word/footnotes.xml");
        assert!(
            footnotes.contains("<w:ins ") && footnotes.contains("Net 30 days."),
            "{footnotes}"
        );
        assert!(footnotes.contains(r#"w:type="separator""#), "{footnotes}");
    }
}

#[test]
fn redline_deletes_the_content_of_a_footnote_whose_reference_goes() {
    let reference =
        r#"<w:p><w:r><w:t>Fees apply.</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let redlined = round_trip(
        &document(reference, &[notes("footnote", &[("1", "Net 30 days.")])]),
        &document(&p("Fees apply."), &[notes("footnote", &[])]),
    );
    let footnotes = part_xml(&redlined, "word/footnotes.xml");
    assert!(
        footnotes.contains("<w:del ") && footnotes.contains("Net 30 days."),
        "{footnotes}"
    );
}

/// A paragraph with an inline text box of the paragraph `text`.
fn boxed(text: &str) -> String {
    format!(
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">See the box: </w:t></w:r><w:r><w:drawing {}>"#,
            r#"<wp:inline><wp:extent cx="1828800" cy="457200"/><wp:docPr id="1" name="Text Box 1"/>"#,
            r#"<a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
            r#"<wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr/><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp>"#,
            r#"</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
        ),
        DRAWING_NAMESPACES,
        p(text)
    )
}

#[test]
fn redline_compares_the_text_of_a_text_box_as_a_story() {
    let redlined = round_trip(
        &document(&boxed("Ship by May."), &[]),
        &document(&boxed("Ship by June."), &[]),
    );
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(changes(&main), (1, 1), "{main}");
    let inside = main.split_once("<w:txbxContent>").unwrap().1;
    assert_eq!(changes(inside), (1, 1), "{main}");
}

#[test]
fn redline_records_a_change_of_a_word_format() {
    let bold = concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">The </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>buyer</w:t></w:r>"#,
        r#"<w:r><w:t xml:space="preserve"> pays.</w:t></w:r></w:p>"#,
    );
    let redlined = round_trip(&document(&p("The buyer pays."), &[]), &document(bold, &[]));
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(count(&main, "<w:rPrChange "), 1, "{main}");
    assert_eq!(changes(&main), (0, 0), "{main}");
}

#[test]
fn redline_records_a_change_of_paragraph_properties() {
    let centered =
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>The buyer pays.</w:t></w:r></w:p>"#;
    let redlined = round_trip(
        &document(&p("The buyer pays."), &[]),
        &document(centered, &[]),
    );
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(count(&main, "<w:pPrChange "), 1, "{main}");
    assert_eq!(changes(&main), (0, 0), "{main}");
}

/// A paragraph that goes from one place and comes with the same text in another moves, when
/// the changes have a date, which the ranges of a move need; without one, it is deleted and
/// inserted.
#[test]
fn redline_moves_a_clause_that_moves() {
    let a = p("The seller delivers the goods.");
    let b = p("The buyer pays the price.");
    let c = p("Delaware law governs.");
    let original = document(&format!("{a}{b}{c}"), &[]);
    let revised = document(&format!("{b}{c}{a}"), &[]);
    let main = part_xml(
        &round_trip_with(&original, &revised, &dated()),
        testing::DOCUMENT,
    );
    assert!(
        count(&main, "<w:moveFrom ") > 0 && count(&main, "<w:moveTo ") > 0,
        "{main}"
    );
    assert_eq!(count(&main, "<w:moveFromRangeStart "), 1, "{main}");
    assert_eq!(count(&main, "<w:moveToRangeStart "), 1, "{main}");
    // The clause that moves to the end takes the last paragraph mark, so the mark of the
    // clause before it comes as inserted.
    assert_eq!(changes(&main), (1, 0), "{main}");
    let undated = part_xml(&round_trip(&original, &revised), testing::DOCUMENT);
    assert_eq!(count(&undated, "<w:moveFrom"), 0, "{undated}");
    assert!(
        changes(&undated).0 > 0 && changes(&undated).1 > 0,
        "{undated}"
    );
}

#[test]
fn redline_moves_a_paragraph_past_edited_clauses_and_compares_the_clauses() {
    let signing = p("The parties sign this Agreement on the dates below.");
    let term = |years: &str| p(&format!("1. Term. The Agreement runs for {years} years."));
    let payment = |days: &str| {
        p(&format!(
            "2. Payment. The Customer pays within {days} days."
        ))
    };
    let original = document(&format!("{signing}{}{}", term("two"), payment("30")), &[]);
    let revised = document(&format!("{}{}{signing}", term("three"), payment("45")), &[]);
    let main = part_xml(
        &round_trip_with(&original, &revised, &dated()),
        testing::DOCUMENT,
    );
    assert_eq!(count(&main, "<w:moveFromRangeStart "), 1, "{main}");
    assert_eq!(count(&main, "Agreement runs for"), 1, "{main}");
    assert_eq!(count(&main, "Customer pays within"), 1, "{main}");
}

#[test]
fn redline_keeps_tabs_and_fields_out_of_the_changes_beside_them() {
    let original = format!(
        "{}{}",
        r"<w:p><w:r><w:t>Name:</w:t><w:tab/><w:t>Acme Ltd</w:t></w:r></w:p>",
        paged("draft")
    );
    let revised = format!(
        "{}{}",
        r"<w:p><w:r><w:t>Name:</w:t><w:tab/><w:t>Beta Ltd</w:t></w:r></w:p>",
        paged("final")
    );
    let redlined = round_trip(&document(&original, &[]), &document(&revised, &[]));
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(changes(&main), (2, 2), "{main}");
    assert!(!main.contains("<w:delInstrText"), "{main}");
}

/// A paragraph "Page {PAGE} of the {word}" with a complex PAGE field.
fn paged(word: &str) -> String {
    format!(
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> of the {}</w:t></w:r></w:p>"#,
        ),
        word
    )
}

/// An edited phrase is one deletion and one insertion of whole words.
#[test]
fn redline_joins_the_changes_of_an_edited_phrase() {
    let redlined = round_trip(
        &document(&p("Payment is due within 30 days of the invoice."), &[]),
        &document(
            &p("Payment is due within 45 business days of the invoice."),
            &[],
        ),
    );
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(changes(&main), (1, 1), "{main}");
    assert!(
        main.contains(">30</w:delText>") && main.contains(">45 business</w:t>"),
        "{main}"
    );
}

/// A numbered clause that is written again pairs with the clause of the same number, so that
/// the redline holds one paragraph for it with its words changed.
#[test]
fn redline_pairs_a_rewritten_clause_by_its_number() {
    let clauses = |second: &str| {
        let clauses = [
            "4.1 The term is one year.",
            second,
            "4.3 This agreement is governed by Delaware law.",
        ];
        document(&clauses.map(p).concat(), &[])
    };
    let redlined = round_trip(
        &clauses("4.2 Payment is due within thirty days of the invoice date."),
        &clauses("4.2 Fees fall due fourteen days after each monthly statement."),
    );
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(count(&main, "<w:p>"), 3, "{main}");
    assert!(
        !main.contains("<w:rPr><w:del ") && !main.contains("<w:rPr><w:ins "),
        "{main}"
    );
}

/// A table of a header row and the rows `rows`, each of two cells, with the column widths
/// `widths`.
fn table(rows: &[(&str, &str)], widths: (u32, u32)) -> String {
    let cell = |text: &str| format!("<w:tc>{}</w:tc>", p(text));
    let mut out = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="{}"/><w:gridCol w:w="{}"/></w:tblGrid>"#,
        widths.0, widths.1
    );
    for &(item, price) in [("Item", "Price")].iter().chain(rows) {
        let _ = write!(out, "<w:tr>{}{}</w:tr>", cell(item), cell(price));
    }
    out.push_str("</w:tbl>");
    format!("{out}{}", p("End."))
}

#[test]
fn redline_inserts_deletes_and_changes_the_rows_of_a_table() {
    let redlined = round_trip(
        &document(
            &table(&[("Pens", "3"), ("Ink", "5"), ("Tape", "1")], (4000, 2000)),
            &[],
        ),
        &document(
            &table(&[("Pens", "4"), ("Paper", "2"), ("Ink", "5")], (4000, 2000)),
            &[],
        ),
    );
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(count(&main, "<w:tr>"), 5, "{main}");
    assert!(main.contains("Paper") && main.contains("Tape"), "{main}");
}

/// A table of the rows `rows`, each with a cell of each column, in a grid of the widths
/// `widths`.
fn grid_table(rows: &[&[&str]], widths: &[u32]) -> String {
    let column = |width: &u32| format!(r#"<w:gridCol w:w="{width}"/>"#);
    let row = |texts: &&[&str]| {
        let cells: Vec<String> = (texts.iter())
            .map(|text| format!("<w:tc>{}</w:tc>", p(text)))
            .collect();
        format!("<w:tr>{}</w:tr>", cells.concat())
    };
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{}</w:tblGrid>{}</w:tbl>{}"#,
        widths.iter().map(column).collect::<String>(),
        rows.iter().map(row).collect::<String>(),
        p("End.")
    )
}

#[test]
fn redline_replaces_the_rows_of_a_table_whose_columns_change() {
    let three = grid_table(
        &[&["Item", "Price", "Count"], &["Pens", "3", "10"]],
        &[3000, 2000, 2000],
    );
    let two = grid_table(&[&["Item", "Price"], &["Pens", "3"]], &[4000, 3000]);
    for (original, revised) in [(&three, &two), (&two, &three)] {
        let redlined = round_trip(&document(original, &[]), &document(revised, &[]));
        let main = part_xml(&redlined, testing::DOCUMENT);
        assert_eq!(count(&main, "<w:tr>"), 4, "{main}");
        assert_eq!(count(&main, "<w:tblGridChange "), 1, "{main}");
        assert!(
            !main.contains("<w:cellDel") && !main.contains("<w:cellIns"),
            "{main}"
        );
    }
}

#[test]
fn redline_records_a_change_of_a_table_grid() {
    let rows = [("Pens", "3")];
    let redlined = round_trip(
        &document(&table(&rows, (4000, 2000)), &[]),
        &document(&table(&rows, (3000, 3000)), &[]),
    );
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(count(&main, "<w:tblGridChange "), 1, "{main}");
    assert_eq!(changes(&main), (0, 0), "{main}");
}

#[test]
fn redline_records_a_change_of_section_properties() {
    let section = |size: &str| format!("{}<w:sectPr>{size}</w:sectPr>", p("The terms."));
    let redlined = round_trip(
        &document(&section(r#"<w:pgSz w:w="12240" w:h="15840"/>"#), &[]),
        &document(
            &section(r#"<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>"#),
            &[],
        ),
    );
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(count(&main, "<w:sectPrChange "), 1, "{main}");
}

/// Each CJK character is a token of its own, so that a change marks only the characters that
/// change.
#[test]
fn redline_marks_only_the_cjk_characters_that_change() {
    let redlined = round_trip(
        &document(&p("本合同自签署之日起生效。"), &[]),
        &document(&p("本协议自签署之日起生效。"), &[]),
    );
    let main = part_xml(&redlined, testing::DOCUMENT);
    assert_eq!(changes(&main), (1, 1), "{main}");
    assert!(
        main.contains(">合同</w:delText>") && main.contains(">协议</w:t>"),
        "{main}"
    );
}

#[test]
fn redline_of_documents_whose_stories_are_equal_is_the_original() {
    let docx = with_running("The terms.", "Acme", "Page one");
    let out = redline(&docx, &docx, &track(), EditLimits::default())
        .unwrap()
        .value
        .docx;
    assert!(out == docx);
}

/// A long document with a few changes gives exactly those changes.
#[test]
fn redline_of_a_long_document_holds_only_its_changes() {
    let clause = |index: usize, revised: bool| {
        let new = if revised && index.is_multiple_of(40) {
            "new "
        } else {
            ""
        };
        p(&format!(
            "Clause {index} sets out the {new}terms of part {index}."
        ))
    };
    let body = |revised: bool| {
        (0..400)
            .map(|index| clause(index, revised))
            .collect::<String>()
    };
    let redlined = round_trip(&document(&body(false), &[]), &document(&body(true), &[]));
    assert_eq!(changes(&part_xml(&redlined, testing::DOCUMENT)), (10, 0));
}

/// The paragraph after the last `<w:p>` of `main`.
fn last_paragraph(main: &str) -> &str {
    main.rsplit("<w:p>").next().unwrap_or_default()
}

/// Paragraphs that come after the original's last paragraph leave the last paragraph mark
/// unmarked, as Word's comparison writes it: the mark of the original's last paragraph comes
/// as inserted, so that rejecting the changes leaves no empty paragraph with the bookmark of
/// the revised one.
#[test]
fn redline_inserts_the_mark_before_paragraphs_that_come_after_the_last() {
    let bookmarked =
        r#"<w:p><w:bookmarkStart w:id="1" w:name="later"/><w:bookmarkEnd w:id="1"/></w:p>"#;
    let main = part_xml(
        &round_trip(
            &document("<w:p/>", &[]),
            &document(&format!("<w:p/>{bookmarked}"), &[]),
        ),
        testing::DOCUMENT,
    );
    assert_eq!(count(&main, "<w:ins "), 1, "{main}");
    assert!(!last_paragraph(&main).contains("<w:ins "), "{main}");

    let centered = |text: &str| {
        format!(r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    };
    let kept = r"<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>Terms apply.</w:t></w:r></w:p>";
    let main = part_xml(
        &round_trip(
            &document(&p("Terms apply."), &[]),
            &document(
                &format!("{kept}{}{}", p("Signed."), centered("Witnessed.")),
                &[],
            ),
        ),
        testing::DOCUMENT,
    );
    assert!(last_paragraph(&main).contains("<w:pPrChange "), "{main}");
}

/// The original's last paragraph moves to the top, a paragraph moves to the end in place of the
/// original's last paragraph, which goes, and a paragraph with a bookmark moves to the end.
#[test]
fn redline_moves_the_last_paragraph_and_a_paragraph_to_the_end() {
    let moved = p("The parties sign this Agreement on the dates below.");
    let notice = p("Notices go to the addresses above in writing.");
    let (one, two) = (p("1. Term."), p("2. Payment."));
    round_trip_with(
        &document(&format!("{one}{two}{moved}"), &[]),
        &document(&format!("{moved}{one}{two}"), &[]),
        &dated(),
    );
    round_trip_with(
        &document(&format!("{moved}{one}{two}"), &[]),
        &document(&format!("{one}{moved}"), &[]),
        &dated(),
    );
    let bookmarked = r#"<w:p><w:bookmarkStart w:id="1" w:name="notice"/><w:r><w:t>Notices go to the addresses above in writing.</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#;
    round_trip_with(
        &document(&format!("{bookmarked}{one}{two}"), &[]),
        &document(&format!("{one}{two}{notice}"), &[]),
        &dated(),
    );
}
