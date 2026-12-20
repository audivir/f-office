//! Tests of the story tree of the redline.

use std::sync::Arc;

use f_office_xml::{Limits, XmlPart};

use super::{Atom, Block, Kind, Paragraph, Source};
use crate::ns::{STRICT_ALIASES, W};

/// The blocks of the body of a document whose body is `body`, with the hyperlink target
/// `https://example.org/{id}` for each relationship `id`.
fn blocks_of(body: &str) -> Vec<Block> {
    let xml = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{body}</w:body></w:document>"#
    );
    let part = XmlPart::parse(
        Arc::from(xml.into_bytes()),
        &Limits::default(),
        STRICT_ALIASES,
    )
    .unwrap();
    let doc = part.original();
    let root = doc.root().unwrap();
    let body = doc.child(root, W, "body").unwrap();
    let targets = |id: &str| Some(format!("https://example.org/{id}"));
    Source {
        part: &part,
        targets: &targets,
    }
    .blocks(body)
}

fn paragraph_of(body: &str) -> Paragraph {
    match blocks_of(body).into_iter().next() {
        Some(Block::Paragraph(paragraph)) => paragraph,
        other => panic!("not a paragraph: {other:?}"),
    }
}

fn kinds_and_texts(paragraph: &Paragraph) -> Vec<(Kind, &str)> {
    (paragraph.tokens.iter())
        .map(|token| (token.kind, token.text.as_str()))
        .collect()
}

#[test]
fn reads_words_spaces_and_marks_across_runs() {
    let paragraph = paragraph_of(
        r#"<w:p><w:r><w:t>Pay</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">ment due, now.</w:t></w:r></w:p>"#,
    );
    assert_eq!(
        kinds_and_texts(&paragraph),
        [
            (Kind::Word, "Payment"),
            (Kind::Space, " "),
            (Kind::Word, "due"),
            (Kind::Mark, ","),
            (Kind::Space, " "),
            (Kind::Word, "now"),
            (Kind::Mark, "."),
        ]
    );
    let word = paragraph.tokens.first().unwrap();
    assert_eq!(word.atoms.len(), 2);
    assert_eq!(word.formats.len(), 2);
    assert!(matches!(word.atoms.first(), Some(Atom::Text { range, .. }) if *range == (0..3)));
    assert_eq!(paragraph.text, "Payment due, now.");
}

#[test]
fn reads_each_cjk_character_as_a_token_of_its_own() {
    let paragraph = paragraph_of(r"<w:p><w:r><w:t>契約書</w:t></w:r></w:p>");
    assert_eq!(
        kinds_and_texts(&paragraph),
        [(Kind::Mark, "契"), (Kind::Mark, "約"), (Kind::Mark, "書")]
    );
}

#[test]
fn reads_elements_of_runs_as_anchors_and_containers_as_edges() {
    let paragraph = paragraph_of(
        r#"<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r><w:hyperlink r:id="rId7"><w:r><w:t>link</w:t></w:r></w:hyperlink><w:bookmarkStart w:id="1" w:name="x"/></w:p>"#,
    );
    let kinds: Vec<Kind> = paragraph.tokens.iter().map(|token| token.kind).collect();
    assert_eq!(
        kinds,
        [
            Kind::Word,
            Kind::Anchor,
            Kind::Word,
            Kind::Start,
            Kind::Word,
            Kind::End,
        ]
    );
    assert_eq!(paragraph.text, "a\u{fffc}blink");
}

#[test]
fn compares_the_text_of_a_hyperlink_with_its_target() {
    let linked = |id: &str| {
        paragraph_of(&format!(
            r#"<w:p><w:hyperlink r:id="{id}"><w:r><w:t>guide</w:t></w:r></w:hyperlink></w:p>"#
        ))
    };
    let (one, two, other) = (linked("rId1"), linked("rId1"), linked("rId2"));
    let key = |paragraph: &Paragraph| -> Vec<String> {
        paragraph
            .tokens
            .iter()
            .map(|token| token.key.clone())
            .collect()
    };
    assert_eq!(key(&one), key(&two));
    assert_ne!(key(&one), key(&other));
}

#[test]
fn leaves_the_mark_properties_out_of_the_paragraph_properties() {
    let with_mark = |mark: &str| {
        paragraph_of(&format!(
            r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr>{mark}</w:rPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#
        ))
    };
    assert_eq!(
        with_mark("<w:b/>").properties,
        with_mark("<w:i/>").properties
    );
    let left =
        paragraph_of(r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#);
    assert_ne!(with_mark("").properties, left.properties);
}

#[test]
fn labels_a_numbered_clause_by_its_number() {
    let label =
        |text: &str| paragraph_of(&format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")).label();
    assert_eq!(label("4.2 Fees"), Some("4.2".to_owned()));
    assert_eq!(label("4.2 Fees"), label("4.2 Charges"));
    assert_ne!(label("4.2 Fees"), label("4.3 Fees"));
    assert_eq!(label("(a) the buyer"), Some("(a)".to_owned()));
    assert_eq!(label("Section 4 Fees"), Some("Section 4".to_owned()));
    assert_eq!(label("The buyer pays."), None);
    let tabbed = paragraph_of(r"<w:p><w:r><w:t>12(b)</w:t><w:tab/><w:t>Fees</w:t></w:r></w:p>");
    assert_eq!(tabbed.label(), Some("12(b)".to_owned()));
}

#[test]
fn reads_the_rows_and_cells_of_a_table_and_the_blocks_of_a_content_control() {
    let blocks = blocks_of(concat!(
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        r#"<w:sdt><w:sdtContent><w:p><w:r><w:t>c</w:t></w:r></w:p></w:sdtContent></w:sdt>"#,
    ));
    assert_eq!(blocks.len(), 2);
    let Some(Block::Table(table)) = blocks.first() else {
        panic!("not a table");
    };
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows.first().unwrap().words(), ["a", "b"]);
    assert!(matches!(blocks.get(1), Some(Block::Paragraph(paragraph)) if paragraph.text == "c"));
}
