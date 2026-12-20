//! Tests for batch conversion: `foffice convert a.docx b.docx dir/ --to pdf --jobs N --outdir DIR`.

use std::fs;

use super::{ErrorKind, foffice, paragraph, text, two_pages, write_docx};

#[test]
fn converts_multiple_files_and_folders_in_parallel_with_deterministic_output() {
    let dir = tempfile::tempdir().unwrap();
    let a = write_docx(dir.path(), "a.docx", &paragraph("", "Alpha"));
    let b = write_docx(dir.path(), "b.docx", &two_pages());

    let folder = dir.path().join("reports");
    let nested = folder.join("sub");
    fs::create_dir_all(&nested).unwrap();
    write_docx(&nested, "template.dotx", &paragraph("", "Template"));
    write_docx(&folder, "macro.docm", &paragraph("", "Macro"));
    // Office temporary lock files and non-Word files must be ignored.
    write_docx(&folder, "~$locked.docx", &paragraph("", "Lock"));
    fs::write(folder.join("readme.txt"), b"ignore me").unwrap();

    let outdir = dir.path().join("out");
    let ran = foffice(&[
        "convert",
        text(&a),
        text(&b),
        text(&folder),
        "--to",
        "pdf",
        "--jobs",
        "2",
        "--outdir",
        text(&outdir),
        "--format",
        "json",
    ]);

    assert_eq!(ran.code, 0, "stderr: {}", ran.stderr);
    let json: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    let files = json["files"].as_array().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();

    assert_eq!(
        (json["page_count"].as_u64(), paths.len()),
        (Some(5), 4),
        "stdout: {}",
        ran.stdout
    );
    assert_eq!(
        paths,
        vec![
            text(&outdir.join("a.pdf")),
            text(&outdir.join("b.pdf")),
            text(&outdir.join("reports/macro.pdf")),
            text(&outdir.join("reports/sub/template.pdf")),
        ]
    );
    for path in paths {
        let bytes = fs::read(path).unwrap();
        assert!(bytes.starts_with(b"%PDF-1.7"), "{path} is not a PDF");
    }
    assert!(!outdir.join("reports/~$locked.pdf").exists());
    assert!(!outdir.join("reports/readme.pdf").exists());
}

#[test]
fn converts_single_directory_and_suffixes_colliding_explicit_basenames() {
    let dir = tempfile::tempdir().unwrap();
    let input_dir = dir.path().join("inbox");
    let nested = input_dir.join("q4");
    fs::create_dir_all(&nested).unwrap();
    write_docx(&nested, "summary.docx", &paragraph("", "Q4 Summary"));

    let out_dir = dir.path().join("pdf-tree");
    let ran = foffice(&[
        "convert",
        text(&input_dir),
        "--to",
        "pdf",
        "--jobs",
        "2",
        "--outdir",
        text(&out_dir),
    ]);
    assert_eq!(ran.code, 0, "stderr: {}", ran.stderr);
    assert!(
        fs::read(out_dir.join("q4/summary.pdf"))
            .unwrap()
            .starts_with(b"%PDF-1.7")
    );

    // Two explicit files sharing the same basename get collision suffixing `report (2).pdf`.
    let q1 = dir.path().join("q1");
    let q2 = dir.path().join("q2");
    fs::create_dir_all(&q1).unwrap();
    fs::create_dir_all(&q2).unwrap();
    let first = write_docx(&q1, "report.docx", &paragraph("", "Q1"));
    let second = write_docx(&q2, "report.docx", &paragraph("", "Q2"));
    let collision_out = dir.path().join("flat");

    let flat = foffice(&[
        "convert",
        text(&first),
        text(&second),
        "--to",
        "pdf",
        "--outdir",
        text(&collision_out),
    ]);
    assert_eq!(flat.code, 0, "stderr: {}", flat.stderr);
    assert!(collision_out.join("report.pdf").exists());
    assert!(collision_out.join("report (2).pdf").exists());
}

#[test]
fn rejects_out_in_batch_mode_and_enforces_overwrite_protection() {
    let dir = tempfile::tempdir().unwrap();
    let a = write_docx(dir.path(), "a.docx", &paragraph("", "A"));
    let b = write_docx(dir.path(), "b.docx", &paragraph("", "B"));
    let out_file = dir.path().join("single.pdf");

    let bad_out = foffice(&[
        "convert",
        text(&a),
        text(&b),
        "--to",
        "pdf",
        "--out",
        text(&out_file),
    ]);
    assert_eq!(bad_out.code, ErrorKind::Usage.code());

    let outdir = dir.path().join("out");
    let first = foffice(&[
        "convert",
        text(&a),
        text(&b),
        "--to",
        "pdf",
        "--outdir",
        text(&outdir),
    ]);
    assert_eq!(first.code, 0, "stderr: {}", first.stderr);

    let exists = foffice(&[
        "convert",
        text(&a),
        text(&b),
        "--to",
        "pdf",
        "--outdir",
        text(&outdir),
    ]);
    assert_eq!(exists.code, ErrorKind::OutputExists.code());

    let overwritten = foffice(&[
        "convert",
        text(&a),
        text(&b),
        "--to",
        "pdf",
        "--outdir",
        text(&outdir),
        "--overwrite",
    ]);
    assert_eq!(overwritten.code, 0, "stderr: {}", overwritten.stderr);

    let empty = dir.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    let none_found = foffice(&[
        "convert",
        text(&empty),
        "--to",
        "pdf",
        "--outdir",
        text(&outdir),
    ]);
    assert_eq!(none_found.code, ErrorKind::InputUnreadable.code());
}

#[test]
fn names_the_file_of_each_warning_once_for_each_file() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("reports");
    fs::create_dir_all(folder.join("q4")).unwrap();
    let body = format!(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Nonesuch Sans" w:hAnsi="Nonesuch Sans"/></w:rPr><w:t>Total</w:t></w:r></w:p>{}"#,
        two_pages()
    );
    let first = write_docx(&folder, "a.docx", &body);
    let second = write_docx(&folder.join("q4"), "b.docx", &body);
    let outdir = dir.path().join("pages");
    let ran = foffice(&[
        "convert",
        text(&folder),
        "--to",
        "png",
        "--dpi",
        "24",
        "--outdir",
        text(&outdir),
        "--format",
        "json",
    ]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let warnings: Vec<serde_json::Value> = (ran.stderr.lines())
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|line: &serde_json::Value| line.get("file").is_some())
        .collect();
    for file in [&first, &second] {
        let own: Vec<&serde_json::Value> = (warnings.iter())
            .filter(|warning| warning["file"] == text(file))
            .collect();
        assert!(
            (own.iter()).any(|warning| (warning["message"].as_str())
                .is_some_and(|message| message.contains("Nonesuch Sans"))),
            "{}",
            ran.stderr
        );
        let mut seen = std::collections::HashSet::new();
        for warning in own {
            assert!(
                seen.insert((
                    warning["warning"].to_string(),
                    warning["message"].to_string()
                )),
                "{}",
                ran.stderr
            );
        }
    }
}

#[test]
fn converts_legacy_doc_to_docx_and_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy.doc");
    fs::write(
        &legacy,
        build_legacy_doc_fixture(b"Legacy clause 30 days.\r"),
    )
    .unwrap();

    let upgraded = dir.path().join("upgraded.docx");
    let ran = foffice(&[
        "convert",
        text(&legacy),
        "--to",
        "docx",
        "--out",
        text(&upgraded),
        "--format",
        "json",
    ]);
    assert_eq!(ran.code, 0, "stderr: {}", ran.stderr);
    assert!(fs::read(&upgraded).unwrap().starts_with(b"PK\x03\x04"));

    let chk = foffice(&["check", text(&upgraded), "--format", "json"]);
    assert_eq!(chk.code, 0, "stderr: {} stdout: {}", chk.stderr, chk.stdout);

    let pdf = dir.path().join("rendered.pdf");
    let to_pdf = foffice(&[
        "convert",
        text(&legacy),
        "--to",
        "pdf",
        "--out",
        text(&pdf),
        "--format",
        "json",
    ]);
    assert_eq!(to_pdf.code, 0, "stderr: {}", to_pdf.stderr);
    assert!(fs::read(&pdf).unwrap().starts_with(b"%PDF-1.7"));
}

#[test]
fn reads_and_redlines_legacy_doc_files() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy.doc");
    fs::write(
        &legacy,
        build_legacy_doc_fixture(b"Legacy clause 30 days.\r"),
    )
    .unwrap();

    let read = foffice(&["read", text(&legacy), "--format", "json"]);
    assert_eq!(read.code, 0, "stderr: {}", read.stderr);
    assert!(
        read.stdout.contains("Legacy clause 30 days."),
        "stdout: {}",
        read.stdout
    );

    let revised = write_docx(
        dir.path(),
        "revised.docx",
        &paragraph("", "Legacy clause 45 days."),
    );
    let redline_out = dir.path().join("redline.docx");
    let rl = foffice(&[
        "redline",
        text(&legacy),
        text(&revised),
        "--author",
        "Counsel",
        "--out",
        text(&redline_out),
        "--format",
        "json",
    ]);
    assert_eq!(rl.code, 0, "stderr: {}", rl.stderr);
    assert!(fs::read(&redline_out).unwrap().starts_with(b"PK\x03\x04"));
}

/// Builds a minimal Word 97-2003 `.doc` containing compressed CP1252 `text`.
fn build_legacy_doc_fixture(text: &[u8]) -> Vec<u8> {
    use f_office_doc::testing::{DocBuilder, PieceEncoding, PieceSpec};
    DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(text.to_vec()),
            prc_grpprl: None,
        }],
        ..Default::default()
    }
    .build()
}
