//! Tests of `foffice check`: the findings of a file in each format, the exit code of a file with
//! an error, and the failures of a file that is not a DOCX package.

use super::{ErrorKind, foffice, has, paragraph, text, write_checked_docx, write_docx};
use crate::FILE_HAS_ERRORS;

/// A paragraph whose style the styles part does not define.
fn unstyled() -> String {
    paragraph(r#"<w:pStyle w:val="Missing"/>"#, "Text")
}

#[test]
fn finds_nothing_in_a_valid_file_and_suggests_reading_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_checked_docx(dir.path(), "doc.docx", &paragraph("", "Text"));
    let ran = foffice(&["check", text(&file)]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert_eq!(ran.stdout, "no finding\n");
    assert_eq!(ran.stderr, format!("next: foffice read {}\n", text(&file)));
}

#[test]
fn gives_each_finding_of_a_file_like_a_google_docs_export_the_severity_of_word() {
    use f_office_docx::testing::{self, WordParts as _};

    let dir = tempfile::tempdir().unwrap();
    let body = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Normal"/>"#,
        r#"<w:spacing w:before="120.0" w:after="80.0" w:line="276.0" w:lineRule="auto"/>"#,
        r#"<w:ind w:left="720.0" w:firstLine="360.0"/></w:pPr>"#,
        r#"<w:commentRangeStart w:id="0"/>"#,
        r#"<w:r><w:rPr><w:sz w:val="22.0"/><w:szCs w:val="22.0"/></w:rPr><w:t>Hello Google Docs</w:t></w:r>"#,
        r#"<w:commentRangeEnd w:id="0"/>"#,
        r#"<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:commentReference w:id="0"/></w:r>"#,
        r#"</w:p>"#,
        r#"<w:tbl><w:tblPr><w:tblW w:w="9360.0" w:type="dxa"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4680.0"/><w:gridCol w:w="4680.0"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4680.0" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4680.0" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        r#"<w:sectPr><w:pgSz w:w="12240.0" w:h="15840.0"/>"#,
        r#"<w:pgMar w:top="1440.0" w:right="1440.0" w:bottom="1440.0" w:left="1440.0" w:header="720.0" w:footer="720.0"/></w:sectPr>"#,
    );
    let content_types = testing::CONTENT_TYPES.replace(
        "</Types>",
        r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/></Types>"#,
    );
    let bytes = testing::docx(body)
        .plain_styles()
        .word_part(
            "c",
            "comments",
            "comments.xml",
            "comments",
            r#"<w:comment w:id="0" w:author="Reviewer"><w:p><w:pPr><w:pStyle w:val="CommentText"/></w:pPr><w:r><w:t>Looks good</w:t></w:r></w:p></w:comment>"#,
        )
        .part(testing::CONTENT_TYPES_PART, content_types)
        .zip()
        .unwrap();
    let file = dir.path().join("gdocs.docx");
    std::fs::write(&file, bytes).unwrap();

    let ran = foffice(&["check", text(&file), "--format", "json"]);
    let reply: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    let found: Vec<(&str, &str, &str)> = (reply["findings"].as_array().unwrap().iter())
        .map(|finding| {
            (
                finding["severity"].as_str().unwrap(),
                finding["kind"].as_str().unwrap(),
                finding["at"].as_str().unwrap_or(""),
            )
        })
        .collect();
    // Each number with a fraction is a value that its type lacks, the margins lack the gutter,
    // and the styles part defines none of the three styles that the parts name. Word opens a
    // file with each of these faults, so each finding is a warning and the check exits with 0.
    // The findings of one element come in the order of its attributes.
    let body = "w:document/w:body";
    let at = |rest: &str| format!("{body}/{rest}");
    let (spacing, indents) = (at("w:p/w:pPr/w:spacing"), at("w:p/w:pPr/w:ind"));
    let (size, complex_size) = (at("w:p/w:r[1]/w:rPr/w:sz"), at("w:p/w:r[1]/w:rPr/w:szCs"));
    let width = at("w:tbl/w:tblPr/w:tblW");
    let (cell, other_cell) = (
        at("w:tbl/w:tr/w:tc[1]/w:tcPr/w:tcW"),
        at("w:tbl/w:tr/w:tc[2]/w:tcPr/w:tcW"),
    );
    let (first_column, second_column) = (
        at("w:tbl/w:tblGrid/w:gridCol[1]"),
        at("w:tbl/w:tblGrid/w:gridCol[2]"),
    );
    let (page, margins) = (at("w:sectPr/w:pgSz"), at("w:sectPr/w:pgMar"));
    let (style, run_style) = (at("w:p/w:pPr/w:pStyle"), at("w:p/w:r[2]/w:rPr/w:rStyle"));
    let comment_style = "w:comments/w:comment/w:p/w:pPr/w:pStyle";
    let (warning, invalid) = ("warning", "value-invalid");
    let expected: [(&str, &str, &str); 24] = [
        (warning, invalid, &spacing),
        (warning, invalid, &spacing),
        (warning, invalid, &spacing),
        (warning, invalid, &indents),
        (warning, invalid, &indents),
        (warning, invalid, &size),
        (warning, invalid, &complex_size),
        (warning, invalid, &width),
        (warning, invalid, &first_column),
        (warning, invalid, &second_column),
        (warning, invalid, &cell),
        (warning, invalid, &other_cell),
        (warning, invalid, &page),
        (warning, invalid, &page),
        (warning, invalid, &margins),
        (warning, invalid, &margins),
        (warning, invalid, &margins),
        (warning, invalid, &margins),
        (warning, invalid, &margins),
        (warning, invalid, &margins),
        (warning, "attribute-missing", &margins),
        (warning, "no-such-style", &style),
        (warning, "no-such-style", &run_style),
        (warning, "no-such-style", comment_style),
    ];
    assert_eq!(found, expected, "{}", ran.stdout);
    assert_eq!(reply["error_count"], 0, "{}", ran.stdout);
    assert_eq!(reply["warning_count"], 24, "{}", ran.stdout);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
}

#[test]
fn exits_with_0_when_every_finding_is_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_checked_docx(dir.path(), "doc.docx", &unstyled());
    let ran = foffice(&["check", text(&file), "--format", "agent"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let lines: Vec<&str> = ran.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", ran.stdout);
    assert_eq!(lines[0], "severity\tkind\tpart\tat\tmessage");
    assert!(
        lines[1].starts_with(
            "warning\tno-such-style\tword/document.xml\tw:document/w:body/w:p/w:pPr/w:pStyle\tw:pStyle names the style Missing"
        ),
        "{}",
        lines[1]
    );
    has(
        &ran.stderr,
        &format!(
            "next: foffice read {} --part word/document.xml --at w:document/w:body/w:p/w:pPr/w:pStyle\n",
            text(&file)
        ),
    );
}

#[test]
fn exits_with_1_when_a_finding_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"<w:p><w:hyperlink r:id="nothing"><w:r><w:t>Link</w:t></w:r></w:hyperlink></w:p>"#;
    let file = write_docx(dir.path(), "doc.docx", body);
    let ran = foffice(&["check", text(&file), "--format", "json"]);
    assert_eq!(ran.code, FILE_HAS_ERRORS, "{}", ran.stderr);
    let reply: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(reply["error_count"], 2);
    assert_eq!(reply["warning_count"], 0);
    let kinds: Vec<&str> = (reply["findings"].as_array().unwrap().iter())
        .map(|finding| finding["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["content-types-missing", "no-such-relationship"]);
    assert_eq!(
        reply["findings"][1]["at"],
        "w:document/w:body/w:p/w:hyperlink"
    );
    assert_eq!(reply["findings"][0]["at"], serde_json::Value::Null);
}

#[test]
fn fails_on_a_file_that_is_not_a_docx_package_or_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.docx");
    let ran = foffice(&["check", text(&missing)]);
    assert_eq!(
        ran.code,
        ErrorKind::InputUnreadable.code(),
        "{}",
        ran.stderr
    );
    let not_zip = dir.path().join("text.docx");
    std::fs::write(&not_zip, "not a package").unwrap();
    let ran = foffice(&["check", text(&not_zip)]);
    assert_eq!(ran.code, ErrorKind::NotDocx.code(), "{}", ran.stderr);
    has(&ran.stderr, "error[not-docx]: ");
    has(&ran.stderr, "foffice reads DOCX only");
}

#[test]
fn gives_an_encrypted_file_and_a_word_97_file_their_fix_in_word() {
    use f_office::{CompoundFile, Error, PackageError};
    let file = std::path::Path::new("locked.docx");
    let failure = |kind| {
        crate::failure::Failure::of_package(file, &Error::Package(PackageError::CompoundFile(kind)))
    };
    let encrypted = failure(CompoundFile::Encrypted).to_string();
    has(
        &encrypted,
        "locked.docx: the package could not be read: the document is encrypted with a password",
    );
    has(
        &encrypted,
        ": remove its password in Word (File, Info, Protect Document, Encrypt with Password)",
    );
    has(
        &failure(CompoundFile::WordBinary).to_string(),
        "save it in Word as a Word Document (.docx)",
    );
    has(
        &failure(CompoundFile::Corrupt).to_string(),
        "foffice reads DOCX only",
    );
}
