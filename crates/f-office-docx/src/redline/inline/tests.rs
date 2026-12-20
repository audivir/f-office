//! Tests of the comparison of two paragraphs by their tokens.

use std::sync::Arc;

use f_office_xml::{Limits, XmlPart};

use super::{Step, steps};
use crate::ns::{STRICT_ALIASES, W};
use crate::redline::story::{Source, Token};

/// The tokens of the paragraph `paragraph`, whose hyperlinks name `https://example.org/{id}`.
fn tokens(paragraph: &str) -> Vec<Token> {
    let xml = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{paragraph}</w:body></w:document>"#
    );
    let part = XmlPart::parse(
        Arc::from(xml.into_bytes()),
        &Limits::default(),
        STRICT_ALIASES,
    )
    .unwrap();
    let doc = part.original();
    let body = doc.child(doc.root().unwrap(), W, "body").unwrap();
    let node = doc.child(body, W, "p").unwrap();
    let targets = |id: &str| Some(format!("https://example.org/{id}"));
    Source {
        part: &part,
        targets: &targets,
    }
    .paragraph(node)
    .tokens
}

fn text(text: &str) -> Vec<Token> {
    tokens(&format!(
        r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    ))
}

/// The steps from `old` to `new` as text: deletions in `[-…-]`, insertions in `[+…+]` and
/// changes of format in `[~…~]`.
fn shown(old: &[Token], new: &[Token]) -> String {
    let mut out = String::new();
    let mut open: Option<&str> = None;
    for step in steps(old, new) {
        let (mark, token) = match step {
            Step::Same(i, _) => ("", &old[i]),
            Step::Format(i, _) => ("~", &old[i]),
            Step::Del(i) => ("-", &old[i]),
            Step::Ins(j) => ("+", &new[j]),
        };
        if open != Some(mark) {
            if let Some(previous) = open.filter(|previous| !previous.is_empty()) {
                out.push_str(previous);
                out.push(']');
            }
            if !mark.is_empty() {
                out.push('[');
                out.push_str(mark);
            }
            open = Some(mark);
        }
        out.push_str(if token.text.is_empty() {
            "|"
        } else {
            &token.text
        });
    }
    if let Some(previous) = open.filter(|previous| !previous.is_empty()) {
        out.push_str(previous);
        out.push(']');
    }
    out
}

#[test]
fn keeps_equal_paragraphs_the_same() {
    let old = text("The buyer pays.");
    assert_eq!(shown(&old, &text("The buyer pays.")), "The buyer pays.");
}

#[test]
fn changes_whole_words_only() {
    assert_eq!(
        shown(&text("We meet on Monday."), &text("We meet on Tuesday.")),
        "We meet on [-Monday-][+Tuesday+]."
    );
    assert_eq!(
        shown(&text("A red car."), &text("A red cart.")),
        "A red [-car-][+cart+]."
    );
}

#[test]
fn joins_the_changes_of_an_edited_phrase() {
    assert_eq!(
        shown(&text("within 30 days"), &text("within 45 business days")),
        "within [-30-][+45 business+] days"
    );
    assert_eq!(
        shown(&text("pay the fee in cash"), &text("pay a charge by wire"),),
        "pay [-the fee in cash-][+a charge by wire+]"
    );
}

#[test]
fn marks_a_word_with_other_run_properties_as_a_change_of_format() {
    let bold = tokens(
        r#"<w:p><w:r><w:t xml:space="preserve">The </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>buyer</w:t></w:r><w:r><w:t xml:space="preserve"> pays.</w:t></w:r></w:p>"#,
    );
    assert_eq!(
        shown(&text("The buyer pays."), &bold),
        "The [~buyer~] pays."
    );
}

#[test]
fn keeps_a_change_on_one_side_of_a_tab() {
    let old = tokens(r"<w:p><w:r><w:t>one</w:t><w:tab/><w:t>two</w:t></w:r></w:p>");
    let new = tokens(r"<w:p><w:r><w:t>uno</w:t><w:tab/><w:t>two</w:t></w:r></w:p>");
    assert_eq!(shown(&old, &new), "[-one-][+uno+]|two");
}

#[test]
fn takes_a_hyperlink_away_whole_when_its_target_changes() {
    let link = |id: &str| {
        tokens(&format!(
            r#"<w:p><w:r><w:t xml:space="preserve">See </w:t></w:r><w:hyperlink r:id="{id}"><w:r><w:t>guide</w:t></w:r></w:hyperlink></w:p>"#
        ))
    };
    assert_eq!(
        shown(&link("rId1"), &link("rId2")),
        "See [-|guide|-][+|guide|+]"
    );
}
