//! Tests of `foffice` through [`run`], on generated DOCX files and the repository's test fonts.

use std::path::{Path, PathBuf};

use f_office_docx::testing::{self, WordParts as _};

use super::{AGENT_VARIABLES, Environment, ErrorKind, run};

mod check;
mod color;
mod convert_batch;
mod diff;
mod edit;
#[cfg(feature = "mcp")]
mod isomorphism;
#[cfg(feature = "mcp")]
mod mcp;
mod new;
mod redlining;
mod region;
mod report;
mod skill;
mod snapshots;
mod tool_host;
mod without_fonts;

/// The folder of the test fonts, which holds Carlito: the build's `F_OFFICE_UNIT_TEST_FONTS`.
const TEST_FONTS: &str = env!(
    "F_OFFICE_UNIT_TEST_FONTS",
    "set F_OFFICE_UNIT_TEST_FONTS to the folder of the test fonts, which holds Carlito-Regular.ttf"
);

/// The run properties of a run in Carlito.
const CARLITO_RUN: &str = r#"<w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/></w:rPr>"#;

/// A paragraph of Carlito text with the paragraph properties `ppr`.
fn paragraph(ppr: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{ppr}</w:pPr><w:r>{CARLITO_RUN}<w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    )
}

/// A document of two pages: a heading and a paragraph with a tab on the first, and a table of
/// one cell and a paragraph on the second.
fn two_pages() -> String {
    format!(
        r#"{}<w:p><w:r>{CARLITO_RUN}<w:t>Fees</w:t><w:tab/><w:t>a\b</w:t></w:r></w:p>{}<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
        paragraph(r#"<w:pStyle w:val="Heading1"/>"#, "Title"),
        paragraph("<w:pageBreakBefore/>", "Second page"),
        paragraph("", "In a cell"),
    )
}

/// Writes a DOCX file of the body `body` into `folder` as `name` and returns its path.
fn write_docx(folder: &Path, name: &str, body: &str) -> PathBuf {
    let bytes = testing::docx(body).plain_styles().zip().unwrap();
    let path = folder.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Writes a DOCX file of the body `body` into `folder` as `name`, with a content types part, so
/// that its package has no fault that `foffice check` finds, and returns its path.
fn write_checked_docx(folder: &Path, name: &str, body: &str) -> PathBuf {
    let bytes = (testing::docx(body).plain_styles())
        .part(testing::CONTENT_TYPES_PART, testing::CONTENT_TYPES)
        .zip()
        .unwrap();
    let path = folder.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// What a run gave: the exit code, stdout and stderr.
struct Ran {
    code: u8,
    stdout: String,
    stderr: String,
}

/// Runs `foffice` with `args` in `environment`.
fn run_with(environment: &Environment, args: &[&str]) -> Ran {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let all = std::iter::once("foffice").chain(args.iter().copied());
    let code = run(all, environment, &mut stdout, &mut stderr);
    Ran {
        code,
        stdout: String::from_utf8(stdout).unwrap(),
        stderr: String::from_utf8(stderr).unwrap(),
    }
}

/// Runs `foffice` with `args`, the test fonts and no system fonts, where no agent runs it.
fn foffice(args: &[&str]) -> Ran {
    let mut all = args.to_vec();
    all.extend(["--fonts", TEST_FONTS, "--no-system-fonts"]);
    run_with(&Environment::empty(), &all)
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// Checks that `output` holds `part`, and shows `output` when it does not.
#[track_caller]
fn has(output: &str, part: &str) {
    assert!(output.contains(part), "{part:?} is not in:\n{output}");
}

/// `foffice read` of the document of two pages in `format`.
fn read_two_pages(format: &str) -> Ran {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let ran = foffice(&["read", text(&file), "--format", format]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    ran
}

#[test]
fn reads_the_blocks_as_tab_separated_values_with_pages_from_1() {
    let agent = read_two_pages("agent");
    // Each paragraph's one run names Carlito, which its styles do not: the font of all of its
    // text.
    let expected = [
        "address\tpath\tkind\tpages\tstyle\ttext\tpart\tformat",
        "p1\tw:document/w:body/w:p[1]\tparagraph\t1\tHeading1\tTitle\t\tname=Carlito",
        "p2\tw:document/w:body/w:p[2]\tparagraph\t1\t\tFees\\ta\\\\b\t\tname=Carlito",
        "p3\tw:document/w:body/w:p[3]\tparagraph\t2\t\tSecond page\t\tname=Carlito; page_break_before=true",
        "t1\tw:document/w:body/w:tbl\ttable\t2\t\t1 rows\t\t",
        "t1/r1/c1/p1\tw:document/w:body/w:tbl/w:tr/w:tc/w:p\tparagraph\t2\t\tIn a cell\t\tname=Carlito",
    ];
    assert_eq!(agent.stdout.lines().collect::<Vec<_>>(), expected);
    has(&agent.stderr, "next: foffice convert ");
    has(&agent.stderr, " --to png --pages 1-2");
}

#[test]
fn reads_only_the_addresses_in_quiet_output() {
    let quiet = read_two_pages("quiet");
    assert_eq!(quiet.stdout, "p1\np2\np3\nt1\nt1/r1/c1/p1\n");
    assert_eq!(quiet.stderr, "");
}

#[test]
fn reads_the_blocks_in_columns_for_a_person() {
    let human = read_two_pages("human");
    let first = human.stdout.lines().next().unwrap();
    assert!(first.starts_with("p1 "), "{first}");
    assert!(
        first.ends_with("Heading1  Title  [name=Carlito]"),
        "{first}"
    );
    has(&human.stdout, "[table, 1 rows]");
}

#[test]
fn reads_the_blocks_as_one_json_value() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let ran = foffice(&[
        "read",
        text(&file),
        "--format",
        "json",
        "--set",
        "fonts.installed.Carlito=true",
    ]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let value: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(value["page_count"], 2);
    let blocks = value["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 5);
    assert_eq!(blocks[1]["text"], "Fees\ta\\b");
    assert_eq!(blocks[0]["style"], "Heading1");
    let table = &blocks[3];
    assert_eq!(
        (&table["kind"], &table["rows"], &table["pages"]),
        (
            &serde_json::json!("table"),
            &serde_json::json!(1),
            &serde_json::json!({"first": 2, "last": 2})
        )
    );
    // JSON output has no hints.
    assert_eq!(ran.stderr, "");
}

/// A DOCX file in `folder` whose centered paragraph has a plain and a bold run in Carlito, and
/// whose header shows the page number, with the JSON that `foffice read` gives of it.
fn read_with_a_header(folder: &Path) -> (PathBuf, serde_json::Value) {
    let body = format!(
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r>{CARLITO_RUN}<w:t xml:space="preserve">plain </w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/><w:b/></w:rPr><w:t>bold</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="h1"/></w:sectPr>"#
    );
    let header = format!(
        r#"<w:p><w:fldSimple w:instr=" PAGE "><w:r>{CARLITO_RUN}<w:t>1</w:t></w:r></w:fldSimple></w:p>"#
    );
    let bytes = (testing::docx(&body).plain_styles())
        .word_part("h1", "header", "header1.xml", "hdr", &header)
        .zip()
        .unwrap();
    let file = folder.join("doc.docx");
    std::fs::write(&file, bytes).unwrap();
    let ran = foffice(&["read", text(&file), "--format", "json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let value = serde_json::from_str(&ran.stdout).unwrap();
    (file, value)
}

#[test]
fn reads_the_formatting_of_each_block_where_it_differs_from_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let (_, value) = read_with_a_header(dir.path());
    // The defaults are in full; a block gives what differs from them, and a run what differs
    // from its paragraph's font.
    let defaults = &value["defaults"];
    assert_eq!(
        (
            &defaults["font"]["size_pt"],
            &defaults["paragraph"]["alignment"]
        ),
        (&serde_json::json!(10.0), &serde_json::json!("left"))
    );
    let first = &value["blocks"][0];
    assert_eq!(
        (&first["paragraph"], &first["runs"]),
        (
            &serde_json::json!({"alignment": "centered"}),
            &serde_json::json!([
                {"text": "plain ", "name": "Carlito"},
                {"text": "bold", "name": "Carlito", "bold": true}
            ])
        )
    );
}

#[test]
fn reads_the_blocks_of_a_header_with_their_part_and_address() {
    let dir = tempfile::tempdir().unwrap();
    let (file, value) = read_with_a_header(dir.path());
    // The page number that Word computes takes the format of the field's code, not of the run
    // that holds its stored result: a simple field's code has none.
    assert_eq!(
        value["blocks"][1],
        serde_json::json!({
            "kind": "paragraph",
            "address": "h1/p1",
            "part": "word/header1.xml",
            "path": "w:hdr/w:p",
            "pages": {"first": 1, "last": 1},
            "style": null,
            "text": "{PAGE}",
            "runs": [{"text": "{PAGE}", "field": "PAGE"}]
        })
    );
    let at = foffice(&["read", text(&file), "--at", "h1/p1", "--format", "quiet"]);
    assert_eq!(at.stdout, "h1/p1\n", "{}", at.stderr);
}

#[test]
fn gives_the_path_of_each_block_that_read_with_part_takes() {
    let dir = tempfile::tempdir().unwrap();
    let cell = paragraph("", "In a cell");
    let table = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{cell}</w:tc></w:tr></w:tbl>"#
    );
    let (first, control, last) = (
        paragraph("", "First"),
        paragraph("", "In a content control"),
        paragraph("", "Last"),
    );
    let body = format!("{first}{table}<w:sdt><w:sdtContent>{control}</w:sdtContent></w:sdt>{last}");
    let file = write_docx(dir.path(), "doc.docx", &body);
    let ran = foffice(&["read", text(&file), "--format", "json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let value: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    let paths: Vec<&str> = (value["blocks"].as_array().unwrap().iter())
        .map(|block| block["path"].as_str().unwrap())
        .collect();
    let elements = [
        ("w:document/w:body/w:p[1]", &first),
        ("w:document/w:body/w:tbl", &table),
        ("w:document/w:body/w:tbl/w:tr/w:tc/w:p", &cell),
        ("w:document/w:body/w:sdt/w:sdtContent/w:p", &control),
        ("w:document/w:body/w:p[2]", &last),
    ];
    assert_eq!(paths, elements.map(|(path, _)| path));
    let read = |path: &str, format: &str| {
        let part = [
            "--part",
            "word/document.xml",
            "--at",
            path,
            "--format",
            format,
        ];
        let ran = foffice(&[&["read", text(&file)][..], &part].concat());
        assert_eq!(ran.code, 0, "{path}: {}", ran.stderr);
        ran.stdout
    };
    for (path, xml) in elements {
        assert_eq!(read(path, "human"), format!("{xml}\n"), "{path}");
        // The names of the quiet form are the nodes' own paths: the same path again.
        assert_eq!(read(path, "quiet"), format!("{path}\n"));
    }
}

#[test]
fn reads_the_blocks_at_an_address_and_names_the_fix_of_one_that_is_not_there() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let at = foffice(&["read", text(&file), "--at", "t1", "--format", "quiet"]);
    assert_eq!(at.stdout, "t1\nt1/r1/c1/p1\n");
    let row = foffice(&["read", text(&file), "--at", "t1/r1", "--format", "quiet"]);
    assert_eq!(row.stdout, "t1/r1/c1/p1\n");

    let missing = foffice(&["read", text(&file), "--at", "p9"]);
    assert_eq!(missing.code, ErrorKind::AddressNotFound.code());
    has(
        &missing.stderr,
        "error[address-not-found]: the body has no block at p9: it has 3 paragraphs (p1 to p3) and 1 table (t1) at its top;",
    );
    let one = write_docx(dir.path(), "one.docx", &paragraph("", "Alone"));
    let missing = foffice(&["read", text(&one), "--at", "p2"]);
    assert_eq!(missing.code, ErrorKind::AddressNotFound.code());
    has(
        &missing.stderr,
        "error[address-not-found]: the body has no block at p2: it has 1 paragraph (p1) and no tables at its top;",
    );
    let bad = foffice(&["read", text(&file), "--at", "t1/p1"]);
    assert_eq!(bad.code, ErrorKind::Usage.code());
    assert!(bad.stderr.contains("as in t2/r4/c1/p1"), "{}", bad.stderr);
}

/// A cell of a vertical merge (`w:vMerge` with the value `merge`) holding `body`.
fn merged_cell(merge: &str, body: &str) -> String {
    format!(r#"<w:tc><w:tcPr><w:vMerge w:val="{merge}"/></w:tcPr>{body}</w:tc>"#)
}

#[test]
fn gives_a_block_of_a_cell_that_goes_on_with_a_merged_cell_the_pages_of_its_row() {
    // A table on the second page whose first column is one cell merged over two rows. Word
    // shows the merged cell's content from its first cell, so the layout places no line of the
    // empty paragraph of the second row's first cell.
    let cell = |text: &str| format!("<w:tc>{}</w:tc>", paragraph("", text));
    let body = format!(
        r#"{}{}<w:tbl><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>"#,
        paragraph("", "First page"),
        paragraph("<w:pageBreakBefore/>", "Second page"),
        merged_cell("restart", &paragraph("", "Merged")),
        cell("Beside"),
        merged_cell("continue", "<w:p/>"),
        cell("Below"),
    );
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &body);
    let ran = foffice(&["read", text(&file), "--format", "json"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let value: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    let pages: Vec<(&str, &serde_json::Value)> = (value["blocks"].as_array().unwrap().iter())
        .map(|block| (block["address"].as_str().unwrap(), &block["pages"]))
        .collect();
    let second = serde_json::json!({"first": 2, "last": 2});
    let expected = [
        ("p1", &serde_json::json!({"first": 1, "last": 1})),
        ("p2", &second),
        ("t1", &second),
        ("t1/r1/c1/p1", &second),
        ("t1/r1/c2/p1", &second),
        ("t1/r2/c1/p1", &second),
        ("t1/r2/c2/p1", &second),
    ];
    assert_eq!(pages, expected);

    // The focus of a tab scrolls to the first page that `read` at the block's address gives.
    let at = foffice(&[
        "read",
        text(&file),
        "--at",
        "t1/r2/c1/p1",
        "--format",
        "json",
    ]);
    assert_eq!(at.code, 0, "{}", at.stderr);
    let value: serde_json::Value = serde_json::from_str(&at.stdout).unwrap();
    assert_eq!(value["blocks"][0]["pages"], second);
}

#[test]
fn writes_a_pdf_file_once_and_again_only_with_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let outdir = dir.path().join("out");
    let args = [
        "convert",
        text(&file),
        "--to",
        "pdf",
        "--outdir",
        text(&outdir),
    ];
    let first = foffice(&args);
    assert_eq!(first.code, 0, "{}", first.stderr);
    let pdf = outdir.join("doc.pdf");
    let bytes = std::fs::read(&pdf).unwrap();
    assert!(bytes.starts_with(b"%PDF"));
    assert_eq!(first.stdout, format!("{}  2 pages\n", pdf.display()));
    has(&first.stderr, "next: foffice read ");

    let again = foffice(&args);
    assert_eq!(again.code, ErrorKind::OutputExists.code());
    has(&again.stderr, "pass --overwrite");

    let mut overwritten = args.to_vec();
    overwritten.push("--overwrite");
    let overwritten = foffice(&overwritten);
    assert_eq!(overwritten.code, 0, "{}", overwritten.stderr);
    // The same file gives the same bytes.
    assert_eq!(std::fs::read(&pdf).unwrap(), bytes);
}

#[test]
fn writes_the_page_images_of_the_pages_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let outdir = dir.path().join("pages");
    let ran = foffice(&[
        "convert",
        text(&file),
        "--to",
        "png",
        "--pages",
        "2",
        "--dpi",
        "24",
        "--outdir",
        text(&outdir),
        "--format",
        "agent",
    ]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let image = outdir.join("doc-2.png");
    assert_eq!(ran.stdout, format!("path\tpage\n{}\t2\n", image.display()));
    let bytes = std::fs::read(&image).unwrap();
    assert!(bytes.starts_with(b"\x89PNG"));
    assert!(!outdir.join("doc-1.png").exists());

    let all = foffice(&[
        "convert",
        text(&file),
        "--to",
        "png",
        "--dpi",
        "24",
        "--outdir",
        text(&outdir),
        "--overwrite",
        "--format",
        "json",
    ]);
    let value: serde_json::Value = serde_json::from_str(&all.stdout).unwrap();
    assert_eq!(value["files"].as_array().map(Vec::len), Some(2));
    assert_eq!(value["files"][0]["page"], 1);
}

#[test]
fn refuses_pages_past_the_last_and_pages_of_a_pdf_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let outdir = dir.path().join("out");
    let past = foffice(&[
        "convert",
        text(&file),
        "--to",
        "png",
        "--pages",
        "2-5",
        "--outdir",
        text(&outdir),
    ]);
    assert_eq!(past.code, ErrorKind::PageOutOfRange.code());
    assert!(
        past.stderr.contains("the document has 2 pages"),
        "{}",
        past.stderr
    );
    assert!(!outdir.exists());

    let pdf_pages = foffice(&["convert", text(&file), "--to", "pdf", "--pages", "1"]);
    assert_eq!(pdf_pages.code, ErrorKind::Usage.code());
    assert!(
        pdf_pages.stderr.contains("use --to png"),
        "{}",
        pdf_pages.stderr
    );

    let bad_range = foffice(&["convert", text(&file), "--to", "png", "--pages", "3-2"]);
    assert_eq!(bad_range.code, ErrorKind::Usage.code());
    assert!(
        bad_range.stderr.contains("such as 3 or 2-4"),
        "{}",
        bad_range.stderr
    );
}

/// A page whose image would have more pixels than the rasterizer draws is refused with the
/// advice of a lower resolution, before its pixels are allocated: at 72 dpi a page of 8,200 by
/// 8,200 points has about 2^26 + 2^17 pixels.
#[test]
fn refuses_a_page_image_of_more_pixels_than_the_rasterizer_draws() {
    let dir = tempfile::tempdir().unwrap();
    let body = format!(
        r#"{}<w:sectPr><w:pgSz w:w="164000" w:h="164000"/></w:sectPr>"#,
        paragraph("", "Large")
    );
    let file = write_docx(dir.path(), "large.docx", &body);
    let outdir = dir.path().join("out");
    let ran = foffice(&[
        "convert",
        text(&file),
        "--to",
        "png",
        "--dpi",
        "72",
        "--outdir",
        text(&outdir),
    ]);
    assert_eq!(ran.code, ErrorKind::Render.code());
    has(&ran.stderr, "cannot be drawn at 72 pixels per inch");
    has(&ran.stderr, "pixels, which is more than 67108864 pixels");
    has(&ran.stderr, "choose a lower --dpi");
    let smaller = foffice(&[
        "convert",
        text(&file),
        "--to",
        "png",
        "--dpi",
        "9",
        "--outdir",
        text(&outdir),
    ]);
    assert_eq!(smaller.code, 0, "{}", smaller.stderr);
}

#[test]
fn says_the_kind_of_each_input_that_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.docx");
    let ran = foffice(&["read", text(&missing)]);
    assert_eq!(ran.code, ErrorKind::InputUnreadable.code());
    assert!(
        ran.stderr.starts_with("error[input-unreadable]: "),
        "{}",
        ran.stderr
    );

    let not_zip = dir.path().join("text.docx");
    std::fs::write(&not_zip, "not a package").unwrap();
    let ran = foffice(&["read", text(&not_zip), "--format", "json"]);
    assert_eq!(ran.code, ErrorKind::NotDocx.code());
    let line: serde_json::Value = serde_json::from_str(ran.stderr.trim()).unwrap();
    assert_eq!(line["error"], "not-docx");
    assert_eq!(line["code"], ErrorKind::NotDocx.code());
}

#[test]
fn needs_fonts_and_warns_of_each_font_that_another_draws() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t>x</w:t></w:r></w:p><w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/></w:rPr><w:t>y</w:t></w:r></w:p>"#;
    let file = write_docx(dir.path(), "doc.docx", body);
    let ran = foffice(&["read", text(&file)]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    let substituted: Vec<_> = ran
        .stderr
        .lines()
        .filter(|line| line.starts_with("warning[font-substituted]: font Calibri"))
        .collect();
    assert_eq!(substituted.len(), 1, "{}", ran.stderr);

    let none = run_with(
        &Environment::empty(),
        &["read", text(&file), "--no-system-fonts"],
    );
    if cfg!(feature = "open-fonts") {
        assert_eq!(none.code, 0, "{}", none.stderr);
    } else {
        assert_eq!(none.code, ErrorKind::NoFonts.code());
        assert!(none.stderr.contains("pass --fonts DIR"), "{}", none.stderr);
    }

    let absent = dir.path().join("no-such-folder");
    let folder = run_with(
        &Environment::empty(),
        &["read", text(&file), "--fonts", text(&absent)],
    );
    assert_eq!(folder.code, ErrorKind::FontFolder.code());
}

#[cfg(feature = "open-fonts")]
#[test]
fn draws_the_families_of_the_open_fonts_with_them_where_the_folders_lack_them() {
    let dir = tempfile::tempdir().unwrap();
    let run = |font: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/></w:rPr><w:t>x</w:t></w:r></w:p>"#
        )
    };
    let drawn = [
        ("Arial", "Arimo CF"),
        ("Times New Roman", "Tinos CF"),
        ("Calibri", "Celeborn CF"),
        ("Cambria", "Caladea CF"),
        ("Aptos", "Intos CF"),
        ("Aptos Display", "Intos Display CF"),
        ("Courier New", "Curunír CF"),
        ("Georgia", "Gelasio CF"),
        ("Arial Narrow", "Arimo Narrow CF"),
        ("Arial Black", "Arimo Black CF"),
        ("Segoe UI", "Sindar CF"),
        ("Comic Sans MS", "Comic Relief CF"),
        ("Tahoma", "Tulkas CF"),
        ("Verdana", "Varda CF"),
        ("Leelawadee UI", "Plumeria CF"),
    ];
    let body: String = drawn.iter().map(|(asked, _)| run(asked)).collect();
    let file = write_docx(dir.path(), "doc.docx", &body);
    let ran = run_with(
        &Environment::empty(),
        &["read", text(&file), "--no-system-fonts"],
    );
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    for (asked, open) in drawn {
        let warning = format!("font {asked} is drawn with {open}");
        assert!(
            (ran.stderr.lines()).any(|line| line.contains(&warning)),
            "{asked}: {}",
            ran.stderr
        );
    }
}

#[test]
fn warns_of_each_font_file_that_does_not_load_and_of_deep_folders() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &paragraph("", "x"));
    let fonts = dir.path().join("fonts");
    let mut deep = fonts.clone();
    for level in 0..=super::fonts::FOLDER_DEPTH_LIMIT {
        deep.push(format!("d{level}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(fonts.join("broken.ttf"), "not a font").unwrap();
    std::fs::write(deep.join("hidden.ttf"), "not a font either").unwrap();
    let ran = foffice(&["read", text(&file), "--fonts", text(&fonts)]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(
        ran.stderr.contains("warning[font-file-not-added]: ") && ran.stderr.contains("broken.ttf"),
        "{}",
        ran.stderr
    );
    assert!(!ran.stderr.contains("hidden.ttf"), "{}", ran.stderr);
    assert!(
        ran.stderr.contains("warning[font-folder-depth-limit]: "),
        "{}",
        ran.stderr
    );
}

#[test]
fn chooses_agent_output_when_an_agent_runs_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &paragraph("", "x"));
    let mut environment = Environment::empty();
    environment.agent = true;
    let ran = run_with(
        &environment,
        &[
            "read",
            text(&file),
            "--fonts",
            TEST_FONTS,
            "--no-system-fonts",
        ],
    );
    assert_eq!(
        ran.stdout.lines().next(),
        Some("address\tpath\tkind\tpages\tstyle\ttext\tpart\tformat")
    );
    // --format chooses another.
    let human = run_with(
        &environment,
        &[
            "read",
            text(&file),
            "--fonts",
            TEST_FONTS,
            "--no-system-fonts",
            "--format",
            "human",
        ],
    );
    assert!(human.stdout.starts_with("p1 "), "{}", human.stdout);
}

#[test]
fn lists_every_exit_code_and_the_grammar_in_the_help() {
    let help = run_with(&Environment::empty(), &["--help"]);
    assert_eq!(help.code, 0);
    for kind in ErrorKind::ALL {
        has(
            &help.stdout,
            &format!("  {:<4}{}: ", kind.code(), kind.name()),
        );
    }
    has(&help.stdout, "block = \"p\" N");
    has(&help.stdout, "a tab \\t");
}

#[test]
fn names_each_agent_variable_in_the_help() {
    let help = run_with(&Environment::empty(), &["--help"]);
    for name in AGENT_VARIABLES {
        has(&help.stdout, &format!(" {name}"));
    }
}

#[test]
fn ends_the_help_of_each_command_with_examples() {
    for command in ["convert", "read", "edit", "check", "diff", "skill"] {
        let sub = run_with(&Environment::empty(), &[command, "--help"]);
        assert_eq!(sub.code, 0);
        has(&sub.stdout, "Examples:\n  foffice ");
    }
}

#[test]
fn gives_its_version_and_the_usage_error_of_an_unknown_command() {
    let unknown = run_with(&Environment::empty(), &["frobnicate"]);
    assert_eq!(unknown.code, ErrorKind::Usage.code());
    has(&unknown.stderr, "frobnicate");
    let version = run_with(&Environment::empty(), &["--version"]);
    assert_eq!(version.code, 0);
    assert!(version.stdout.starts_with("foffice "), "{}", version.stdout);
}

#[test]
fn takes_the_id_of_each_target() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &paragraph("", "x"));
    for target in f_office::Target::all() {
        let id = target.to_string();
        let ran = foffice(&["read", text(&file), "--target", &id, "--format", "quiet"]);
        assert_eq!(ran.code, 0, "{id}: {}", ran.stderr);
        assert_eq!(ran.stdout, "p1\n");
    }
    let unknown = foffice(&["read", text(&file), "--target", "no-such-target"]);
    assert_eq!(unknown.code, ErrorKind::Usage.code());
}

/// `foffice read` of a document of one paragraph with `--set` of each of `sets`.
fn read_with_sets(target: &str, sets: &[&str]) -> Ran {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &paragraph("", "x"));
    let mut args = vec!["read", text(&file), "--target", target, "--format", "quiet"];
    for set in sets {
        args.extend(["--set", set]);
    }
    foffice(&args)
}

/// Checks that `foffice read` with each `--set` of `good` reads the document, and that it fails
/// with a usage error with each of `wrong`.
#[track_caller]
fn takes_only(good: &[&str], wrong: &[&str]) {
    let target = f_office::Target::default().to_string();
    for set in good {
        let ran = read_with_sets(&target, &[set]);
        assert_eq!(ran.code, 0, "{set}: {}", ran.stderr);
        assert_eq!(ran.stdout, "p1\n");
    }
    for set in wrong {
        let ran = read_with_sets(&target, &[set]);
        assert_eq!(ran.code, ErrorKind::Usage.code(), "{set}: {}", ran.stderr);
    }
}

#[test]
fn takes_a_printer_resolution_that_the_layout_can_lay_out_for() {
    takes_only(
        &[
            "printer.dots_per_inch=600",
            "printer.dots_per_inch=1200",
            "printer.dots_per_inch=2400",
            "printer.dots_per_inch=3000",
        ],
        &[
            "printer.dots_per_inch=0",
            "printer.dots_per_inch=dpi",
            "printer.dots_per_inch=1828801",
            "printer.dots_per_inch=1200x600",
        ],
    );
}

#[test]
fn takes_a_page_offset_of_none() {
    takes_only(&["printer.page_offset=none"], &["printer.page_offset=4800"]);
}

#[test]
fn takes_a_time_zone_of_less_than_a_day() {
    takes_only(
        &[
            "zone_minutes=480",
            "zone_minutes=-300",
            "zone_minutes=0",
            "zone_minutes=1439",
            "zone_minutes=-1439",
        ],
        &[
            "zone_minutes=1440",
            "zone_minutes=-1440",
            "zone_minutes=east",
        ],
    );
}

#[test]
fn takes_two_separators_of_numbers() {
    takes_only(
        &["number_separators=.,", "number_separators=,."],
        &[
            "number_separators=..",
            "number_separators=.",
            "number_separators=.,;",
            "number_separators=0,",
        ],
    );
}

#[test]
fn takes_a_known_region() {
    takes_only(
        &["region=en-US", "region=en-SG"],
        &["region=", "region=US", "region=xx-XX"],
    );
}

#[test]
fn takes_an_added_family_as_the_targets() {
    // Outside a target's full font listing, Carlito falls back to faces that the test fonts
    // lack; added, it draws the run on every target.
    let warned = |id: &str, sets: &[&str]| {
        let dir = tempfile::tempdir().unwrap();
        let file = write_docx(dir.path(), "doc.docx", &paragraph("", "x"));
        let mut args = vec!["read", text(&file), "--target", id];
        for set in sets {
            args.extend(["--set", set]);
        }
        let ran = foffice(&args);
        assert_eq!(ran.code, 0, "{id}: {}", ran.stderr);
        ran.stderr
            .lines()
            .any(|line| line.starts_with("warning[") && line.contains("font Carlito"))
    };
    let ids: Vec<String> = f_office::Target::all().map(|t| t.to_string()).collect();
    assert!(ids.iter().any(|id| warned(id, &[])));
    for id in &ids {
        assert!(!warned(id, &["fonts.installed.Carlito=true"]), "{id}");
    }
}

#[test]
fn refuses_a_key_that_is_no_configuration() {
    let target = f_office::Target::default().to_string();
    for set in [
        "printer.resolution=600",
        "layout.zone_minutes=480",
        "zone_minutes",
        "zone_minutes=1\nnumber_separators=\".,\"",
    ] {
        let ran = read_with_sets(&target, &[set]);
        assert_eq!(ran.code, ErrorKind::Usage.code(), "{set}: {}", ran.stderr);
        has(&ran.stderr, "error[usage]");
    }
    let ran = read_with_sets(&target, &["fonts.use.Arial=Arimo CF"]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
}

/// `foffice config` in agent output with `args`, as lines.
fn config_lines(args: &[&str]) -> Vec<String> {
    let mut all = vec!["config", "--format", "agent"];
    all.extend_from_slice(args);
    let ran = foffice(&all);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    ran.stdout.lines().map(str::to_owned).collect()
}

/// A target whose profile sets a time zone and a printer, its ID, and its defaults.
fn target_with_a_zone() -> (String, f_office::Configuration) {
    f_office::Target::all()
        .map(|target| (target.to_string(), f_office::Configuration::of(target)))
        .find(|(_, defaults)| {
            defaults.zone_minutes.is_some() && defaults.printer.dots_per_inch.is_some()
        })
        .expect("a target's profile sets a time zone and a printer")
}

#[test]
fn prints_each_value_of_the_configuration_with_its_layer() {
    let (id, defaults) = target_with_a_zone();
    let (zone, dots) = (
        defaults.zone_minutes.unwrap(),
        defaults.printer.dots_per_inch.unwrap(),
    );
    let lines = config_lines(&[
        "--target",
        &id,
        "--set",
        "printer.dots_per_inch=1828800",
        "--set",
        r#"fonts.installed."Comic Sans MS"=false"#,
    ]);
    assert_eq!(lines[0], "key\tvalue\tlayer\tprofile");
    for line in [
        format!("target\t{id}\t--target\t"),
        format!("printer.dots_per_inch\t1828800\t--set\t{dots}"),
        format!("zone_minutes\t{zone}\t{id} profile\t"),
        "fonts.installed.\"Comic Sans MS\"\tfalse\t--set\t".to_owned(),
    ] {
        assert!(lines.contains(&line), "{line:?} is not in {lines:?}");
    }
    // A later --set wins.
    let other = if zone == -300 { -301 } else { -300 };
    let later = config_lines(&[
        "--target",
        &id,
        "--set",
        "zone_minutes=60",
        "--set",
        &format!("zone_minutes={other}"),
    ]);
    let line = format!("zone_minutes\t{other}\t--set\t{zone}");
    assert!(later.contains(&line), "{line:?} is not in {later:?}");
}

#[test]
fn reads_a_configuration_file_under_the_values_of_set() {
    let (id, defaults) = target_with_a_zone();
    let dots = defaults.printer.dots_per_inch.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("my-office.toml");
    std::fs::write(
        &file,
        format!(
            "target = \"{id}\"\n\n[printer]\ndots_per_inch = 1828799\n\n[fonts.installed]\n\"Comic Sans MS\" = true\n"
        ),
    )
    .unwrap();
    let path = text(&file);
    let lines = config_lines(&["--config", path, "--set", "printer.dots_per_inch=1828800"]);
    for line in [
        format!("target\t{id}\t{path}\t"),
        format!("printer.dots_per_inch\t1828800\t--set\t{dots}"),
        format!("fonts.installed.\"Comic Sans MS\"\ttrue\t{path}\t"),
    ] {
        assert!(lines.contains(&line), "{line:?} is not in {lines:?}");
    }
    // The same target in both is no conflict; another is.
    assert_eq!(
        foffice(&["config", "--config", path, "--target", &id]).code,
        0
    );
    if let Some(another) = f_office::Target::all()
        .map(|target| target.to_string())
        .find(|other| *other != id)
    {
        let ran = foffice(&["config", "--config", path, "--target", &another]);
        assert_eq!(ran.code, ErrorKind::Usage.code(), "{}", ran.stderr);
        has(&ran.stderr, "give the target once");
    }
}

#[test]
fn refuses_a_configuration_file_that_is_no_configuration_or_too_large() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("wrong.toml");
    std::fs::write(&file, "[printer]\nresolution = 600\n").unwrap();
    let wrong = foffice(&["config", "--config", text(&file)]);
    assert_eq!(wrong.code, ErrorKind::Usage.code(), "{}", wrong.stderr);
    has(&wrong.stderr, "resolution");
    has(&wrong.stderr, "wrong.toml");
    let large = dir.path().join("large.toml");
    let comment = "#".repeat(usize::try_from(super::configuration::MOST_FILE_BYTES).unwrap() + 1);
    std::fs::write(&large, comment).unwrap();
    let ran = foffice(&["config", "--config", text(&large)]);
    assert_eq!(
        ran.code,
        ErrorKind::InputUnreadable.code(),
        "{}",
        ran.stderr
    );
    let missing = foffice(&["config", "--config", text(&dir.path().join("none.toml"))]);
    assert_eq!(missing.code, ErrorKind::InputUnreadable.code());
}

/// Each variable of `AGENT_VARIABLES` with a value shows an agent, and one with an empty value
/// does not.
#[test]
fn reads_an_agent_from_each_agent_variable_that_has_a_value() {
    use std::ffi::OsString;
    let none = Environment::of_variables(&|_| None);
    assert!(!none.agent);
    for agent in AGENT_VARIABLES {
        let set =
            |value: &'static str| move |name: &str| (name == agent).then(|| OsString::from(value));
        assert!(Environment::of_variables(&set("1")).agent, "{agent}");
        assert!(!Environment::of_variables(&set("")).agent, "{agent}");
    }
    let other = Environment::of_variables(&|name| (name == "TERM").then(|| "xterm".into()));
    assert!(!other.agent);
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn finds_the_users_font_folders_before_the_systems() {
    let var = |name: &str| (name == "HOME").then(|| std::ffi::OsString::from("/home/u"));
    let folders = super::fonts::system_folders(&var);
    let expected = [
        "/home/u/.local/share/fonts",
        "/home/u/.fonts",
        "/usr/local/share/fonts",
        "/usr/share/fonts",
    ]
    .map(PathBuf::from);
    assert_eq!(folders, expected);
}

#[test]
fn escapes_text_and_quotes_shell_words() {
    use super::args::PageRange;
    use super::output::{escaped, shell_word};
    let pages_text = |indices: Option<&std::ops::RangeInclusive<usize>>| {
        indices
            .and_then(PageRange::of_indices)
            .map_or_else(String::new, |pages| pages.to_string())
    };
    assert_eq!(escaped("a\tb\nc\rd\\e"), "a\\tb\\nc\\rd\\\\e");
    assert_eq!(escaped("plain"), "plain");
    assert_eq!(shell_word(Path::new("dir/a-1.docx")), "dir/a-1.docx");
    assert_eq!(
        shell_word(Path::new("my file's.docx")),
        r"'my file'\''s.docx'"
    );
    assert_eq!(pages_text(None), "");
    assert_eq!(pages_text(Some(&(0..=0))), "1");
    assert_eq!(pages_text(Some(&(1..=3))), "2-4");
}

#[test]
fn writes_a_pdf_to_the_exact_out_path_and_rejects_out_with_png_or_outdir() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "doc.docx", &two_pages());
    let pdf = dir.path().join("nested").join("custom.pdf");
    let ran = foffice(&["convert", text(&file), "--to", "pdf", "--out", text(&pdf)]);
    assert_eq!(ran.code, 0, "{}", ran.stderr);
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));
    assert_eq!(ran.stdout, format!("{}  2 pages\n", pdf.display()));

    let png_out = foffice(&["convert", text(&file), "--to", "png", "--out", text(&pdf)]);
    assert_eq!(png_out.code, ErrorKind::Usage.code());
    has(&png_out.stderr, "--out names one PDF file");

    let conflict = foffice(&[
        "convert",
        text(&file),
        "--to",
        "pdf",
        "--out",
        text(&pdf),
        "--outdir",
        text(dir.path()),
    ]);
    assert_eq!(conflict.code, ErrorKind::Usage.code());
}

#[test]
fn writes_usage_parse_errors_as_json_when_format_is_json() {
    let ran = run_with(
        &Environment::empty(),
        &[
            "convert", "doc.docx", "--to", "png", "--pages", "0", "--format", "json",
        ],
    );
    assert_eq!(ran.code, ErrorKind::Usage.code());
    let line: serde_json::Value = serde_json::from_str(ran.stderr.trim()).unwrap();
    assert_eq!(line["error"], "usage");
    assert_eq!(line["code"], ErrorKind::Usage.code());
    assert!(
        line["message"]
            .as_str()
            .unwrap()
            .contains("not a page range")
    );
}
