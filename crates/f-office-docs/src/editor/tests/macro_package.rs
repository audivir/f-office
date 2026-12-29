//! A save of a macro-enabled document (`.docm`) keeps its VBA project: the project's part, its
//! data part and its signature, the relationships that name them and their content types, byte
//! for byte, and the package check finds no fault that the opened file did not have.

use f_office::package_check::check;
use f_office::{Limits, Target};
use f_office_docx::testing::{CONTENT_TYPES_PART, changed_parts, package, word};

use super::insert::png;
use super::*;

const MAIN_RELATIONSHIPS: &str = "word/_rels/document.xml.rels";

const MACRO_MAIN: &str = r#"<Override PartName="/word/document.xml" ContentType="application/vnd.ms-word.document.macroEnabled.main+xml"/>"#;

/// The content types of the parts of the VBA project, as Word writes them.
const PROJECT_TYPES: &str = concat!(
    r#"<Default Extension="bin" ContentType="application/vnd.ms-office.vbaProject"/>"#,
    r#"<Override PartName="/word/vbaData.xml" ContentType="application/vnd.ms-word.vbaData+xml"/>"#,
    r#"<Override PartName="/word/vbaProjectSignature.bin" ContentType="application/vnd.ms-office.vbaProjectSignature"/>"#,
);

const PROJECT_RELATIONSHIP: &str = r#"<Relationship Id="rId7" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/>"#;

/// A macro-enabled document with two paragraphs and a VBA project with its data part and its
/// signature. The bytes of the project are no real project: a save must not read them.
fn docm() -> Vec<u8> {
    let types = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            "\r\n",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>{}{}</Types>"#
        ),
        PROJECT_TYPES, MACRO_MAIN
    );
    let relationships = |items: &str| {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{items}</Relationships>"#
        )
    };
    let project: Vec<u8> = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]
        .into_iter()
        .chain((0..=255).cycle().take(4096))
        .collect();
    let body = concat!(
        "<w:body><w:p><w:r><w:t>First words</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Second</w:t></w:r></w:p><w:sectPr/></w:body>"
    );
    package(word("document", body))
        .part(CONTENT_TYPES_PART, types)
        .part(MAIN_RELATIONSHIPS, relationships(PROJECT_RELATIONSHIP))
        .part("word/vbaProject.bin", project)
        .part(
            "word/_rels/vbaProject.bin.rels",
            relationships(concat!(
                r#"<Relationship Id="rId1" Type="http://schemas.microsoft.com/office/2006/relationships/wordVbaData" Target="vbaData.xml"/>"#,
                r#"<Relationship Id="rId2" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProjectSignature" Target="vbaProjectSignature.bin"/>"#,
            )),
        )
        .part(
            "word/vbaData.xml",
            r#"<wne:vbaSuppData xmlns:wne="http://schemas.microsoft.com/office/word/2006/wordml"><wne:docEvents><wne:eventDocOpen/></wne:docEvents></wne:vbaSuppData>"#,
        )
        .part("word/vbaProjectSignature.bin", vec![0x30, 0x82, 0x00, 0xFF])
        .zip()
        .unwrap()
}

/// The findings of the package check of `docx`.
fn findings(docx: &[u8]) -> Vec<String> {
    check(docx, Target::default(), &Limits::default())
        .unwrap()
        .iter()
        .map(|finding| format!("{finding:?}"))
        .collect()
}

/// The names of the parts that the save of `session` changed, added or removed in `opened`, each
/// with its new text, after checking that the save adds no finding, that the VBA project is as it
/// was, and that the saved file opens again.
fn saved_changes(session: &EditorSession, opened: &[u8]) -> Vec<(String, String)> {
    let saved = session.to_docx_bytes().unwrap();
    let before = findings(opened);
    let added: Vec<String> = findings(&saved)
        .into_iter()
        .filter(|finding| !before.contains(finding))
        .collect();
    assert_eq!(added, Vec::<String>::new());
    let reopened = EditorSession::from_docx_bytes(&saved).unwrap();
    assert_eq!(text(&reopened), text(session));
    assert_eq!(reopened.to_docx_bytes().unwrap(), saved);
    changed_parts(opened, &saved)
        .unwrap()
        .split("\n  ")
        .filter(|change| !change.is_empty())
        .map(|change| {
            let (name, new) = change.split_once(" = ").unwrap_or((change, ""));
            assert!(!name.contains("vba"), "the save changed {name}");
            (name.to_owned(), new.to_owned())
        })
        .collect()
}

/// The names of `changes`.
fn names(changes: &[(String, String)]) -> Vec<&str> {
    changes.iter().map(|(name, _)| name.as_str()).collect()
}

/// The new text of the part `name` of `changes`.
fn new_text<'c>(changes: &'c [(String, String)], name: &str) -> &'c str {
    &changes.iter().find(|(own, _)| own == name).unwrap().1
}

#[test]
fn the_macro_document_of_these_tests_has_no_fault() {
    assert_eq!(findings(&docm()), Vec::<String>::new());
}

#[test]
fn a_save_without_an_edit_is_the_opened_macro_document() {
    let opened = docm();
    let session = EditorSession::from_docx_bytes(&opened).unwrap();
    assert_eq!(session.to_docx_bytes().unwrap(), opened);
}

#[test]
fn text_and_formatting_change_only_the_main_part_of_a_macro_document() {
    let opened = docm();
    let mut session = EditorSession::from_docx_bytes(&opened).unwrap();
    select(&mut session, 0, 0, 5);
    type_text(&mut session, "Some");
    select(&mut session, 1, 0, 6);
    run(&mut session, EditorCommand::ToggleBold);
    run(&mut session, EditorCommand::SplitParagraph);
    let changes = saved_changes(&session, &opened);
    assert_eq!(names(&changes), ["word/document.xml"]);
    while session.can_undo() {
        run(&mut session, EditorCommand::Undo);
    }
    assert_eq!(session.to_docx_bytes().unwrap(), opened);
}

#[test]
fn edits_that_add_and_remove_relationships_keep_the_vba_project() {
    let opened = docm();
    let mut session = EditorSession::from_docx_bytes(&opened).unwrap();
    select(&mut session, 0, 0, 5);
    run(
        &mut session,
        EditorCommand::ApplyLink {
            url: "https://example.com/".to_owned(),
            text: None,
            tooltip: None,
        },
    );
    run(&mut session, EditorCommand::RemoveLink);
    run(&mut session, EditorCommand::ToggleBulletedList);
    select(&mut session, 1, 6, 6);
    run(
        &mut session,
        EditorCommand::InsertImage {
            bytes: png(4, 4),
            filename: None,
        },
    );
    let changes = saved_changes(&session, &opened);
    assert!(names(&changes).contains(&"word/numbering.xml"));
    assert!(
        names(&changes)
            .iter()
            .any(|name| name.starts_with("word/media/"))
    );
    let relationships = new_text(&changes, MAIN_RELATIONSHIPS);
    assert!(relationships.contains(PROJECT_RELATIONSHIP));
    assert!(!relationships.contains("example.com"));
    let types = new_text(&changes, CONTENT_TYPES_PART);
    assert!(types.contains(MACRO_MAIN) && types.contains(PROJECT_TYPES));
}

#[test]
fn comments_and_tracked_changes_keep_the_vba_project() {
    let opened = docm();
    let mut session = EditorSession::from_docx_bytes(&opened).unwrap();
    session.set_revision_author(Some("A writer".to_owned()));
    select(&mut session, 0, 0, 5);
    run(
        &mut session,
        EditorCommand::AddComment {
            text: "Why?".to_owned(),
            date: None,
        },
    );
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Suggesting),
    );
    select(&mut session, 1, 0, 6);
    type_text(&mut session, "Last");
    let changes = saved_changes(&session, &opened);
    assert!(new_text(&changes, "word/document.xml").contains("<w:ins "));
    assert!(new_text(&changes, MAIN_RELATIONSHIPS).contains(PROJECT_RELATIONSHIP));
    let types = new_text(&changes, CONTENT_TYPES_PART);
    assert!(types.contains(MACRO_MAIN) && types.contains(PROJECT_TYPES));
}
