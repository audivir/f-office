//! Tests of `foffice macros run`: the output of a run in each format, the failures of a macro and
//! of the call, and the whole command with the real engine when `F_OFFICE_MACRO_ENGINE` names its
//! file. `commands.bin` is the project of `Commands.bas`.

use f_office_docx::testing::{CONTENT_TYPES_PART, package, word};
use serde_json::{Value, json};

use super::*;
use crate::Environment;
use crate::tests::{Ran, has, run_with};

/// The reply of a macro that printed two lines, returned a value and edited the document.
fn finished() -> RunReply {
    RunReply {
        file: PathBuf::from("a b.docm"),
        entry: "Tools.Count".to_owned(),
        status: "finished",
        output: "one\ttab\n\u{1b}[31mtwo\n".to_owned(),
        value: Some("3".to_owned()),
        error: None,
        edited: true,
        out: Some(PathBuf::from("c.docm")),
    }
}

/// The reply of a macro that ended with `status` and the engine's `code`.
fn stopped(status: &'static str, code: &str) -> RunReply {
    RunReply {
        status,
        value: None,
        error: Some(MacroFault {
            code: Some(code.to_owned()),
            line: Some(7),
            vba_number: None,
            message: "why".to_owned(),
        }),
        out: None,
        ..finished()
    }
}

/// The stdout of `reply` in `format`.
fn printed(reply: &RunReply, format: Format) -> String {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    print(reply, &mut Out::new(format, &mut stdout, &mut stderr));
    String::from_utf8(stdout).unwrap()
}

/// The lines that `reply` prints in `format`.
fn lines(reply: &RunReply, format: Format) -> Vec<String> {
    let text = printed(reply, format);
    text.lines().map(str::to_owned).collect()
}

#[test]
fn prints_a_run_as_lines_that_do_not_steer_a_terminal() {
    let reply = finished();
    let output = ["one\\ttab", "\\u{1b}[31mtwo"];
    let human = ["value 3", "wrote c.docm  the macro edited the document"];
    assert_eq!(lines(&reply, Format::Human), [output, human].concat());
    assert_eq!(lines(&reply, Format::Quiet), [&output[..], &["3"]].concat());
    let agent = [
        "kind\ttext",
        "output\tone\\ttab",
        "output\t\\u{1b}[31mtwo",
        "value\t3",
        "status\tfinished",
        "edited\ttrue",
        "out\tc.docm",
    ];
    assert_eq!(lines(&reply, Format::Agent), agent);
}

#[test]
fn prints_a_run_as_json_with_the_text_as_it_is() {
    let json: Value = serde_json::from_str(&printed(&finished(), Format::Json)).unwrap();
    let expected = json!({
        "file": "a b.docm", "entry": "Tools.Count", "status": "finished",
        "output": "one\ttab\n\u{1b}[31mtwo\n", "value": "3", "error": null, "edited": true,
        "out": "c.docm",
    });
    assert_eq!(json, expected);
}

#[test]
fn a_dry_run_says_that_it_wrote_nothing() {
    let reply = RunReply {
        out: None,
        edited: false,
        ..finished()
    };
    let last = "dry run: the macro edited nothing, nothing written";
    assert_eq!(lines(&reply, Format::Human).last().unwrap(), last);
}

#[test]
fn a_macro_that_does_not_finish_is_a_failure_with_its_fix() {
    assert_eq!(failure(&finished()), None);
    for (status, code, fix) in [
        ("vba-error", "VB3000", "no file was written"),
        ("stopped", TOO_MANY_INSTRUCTIONS, "--max-instructions"),
        ("stopped", TOO_MANY_REQUESTS, "--max-requests"),
        ("invalid", "", "foffice macros inspect 'a b.docm'"),
    ] {
        let reply = stopped(status, code);
        let failure = failure(&reply).unwrap();
        assert_eq!(failure.kind.code(), 18);
        has(&failure.to_string(), "Tools.Count did not finish: why");
        has(&failure.to_string(), fix);
        assert!(!printed(&reply, Format::Human).contains("wrote"));
        has(
            &printed(&reply, Format::Agent),
            &format!("status\t{status}\n"),
        );
    }
    let late = ended(Path::new("a.docm"), &MacroError::TimeExceeded);
    has(&late.to_string(), "--max-seconds");
}

/// Runs `foffice macros run` with `args`, where no agent runs it.
fn macros_run(args: &[&str]) -> Ran {
    let args = [&["macros", "run"], args].concat();
    run_with(&Environment::empty(), &args)
}

/// Writes a macro document with the text `draft` and the macros of `Commands.bas` into `folder`,
/// and returns its path.
fn macro_document(folder: &Path) -> String {
    const PROJECT: &[u8] = include_bytes!("commands.bin");
    let types = concat!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
        r#"<Default Extension="bin" ContentType="application/vnd.ms-office.vbaProject"/>"#,
        r#"<Override PartName="/word/document.xml" ContentType="application/vnd.ms-word.document.macroEnabled.main+xml"/></Types>"#
    );
    let relationships = concat!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        r#"<Relationship Id="rId1" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/></Relationships>"#
    );
    let body = "<w:body><w:p><w:r><w:t>draft</w:t></w:r></w:p></w:body>";
    let docm = package(word("document", body))
        .part(CONTENT_TYPES_PART, types)
        .part("word/_rels/document.xml.rels", relationships)
        .part("word/vbaProject.bin", PROJECT)
        .zip()
        .unwrap();
    let path = folder.join("draft.docm");
    std::fs::write(&path, docm).unwrap();
    path.to_str().unwrap().to_owned()
}

/// The exit code and the message of a run of `Tidy` in `file` with `args`, without the engine.
fn tidy(file: &str, args: &[&str]) -> (u8, String) {
    let ran = macros_run(&[&[file, "--entry", "Tidy"], args].concat());
    (ran.code, ran.stderr)
}

#[test]
fn a_call_with_wrong_options_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = macro_document(dir.path());
    let usage = ErrorKind::Usage.code();
    assert_eq!(macros_run(&[&file, "--dry-run"]).code, usage);
    let calls: [&[&str]; 5] = [
        &[],
        &["--dry-run", "--policy", "trusted"],
        &["--dry-run", "--max-seconds", "0"],
        &["--dry-run", "--max-instructions", "0"],
        &["--dry-run", "--max-requests", "0"],
    ];
    for args in calls {
        assert_eq!(tidy(&file, args).0, usage, "{args:?}");
    }
}

#[test]
fn the_new_file_is_checked_before_the_macro_runs() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let file = macro_document(dir.path());
    let place = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    let (plain, new) = (place("new.DOCX"), place("new.docm"));
    let allowed = other.path().to_str().unwrap();
    // The last call passes the checks, and the engine is not beside the test program.
    let calls: [(&[&str], ErrorKind, &str); 4] = [
        (&["--out", &plain], ErrorKind::Usage, ".docm or .dotm"),
        (&["--out", &file], ErrorKind::OutputExists, "--overwrite"),
        (
            &["--out", &new, "--allow", allowed],
            ErrorKind::PathNotAllowed,
            "",
        ),
        (&["--out", &new], ErrorKind::Macros, "visualblood.wasm"),
    ];
    for (args, kind, message) in calls {
        let (code, stderr) = tidy(&file, args);
        assert_eq!(code, kind.code(), "{args:?}: {stderr}");
        has(&stderr, message);
    }
    assert!(!Path::new(&new).exists());
}

/// The text of the document `file`.
fn text_of(file: &str) -> String {
    let mut editor = DocumentEditor::from_docx_bytes(&std::fs::read(file).unwrap()).unwrap();
    let end = editor.text_units().unwrap();
    let whole = f_office_docs::editor::Utf16Range { start: 0, end };
    let whole = editor.track_range(whole).unwrap();
    String::from_utf16(&editor.range_text(whole).unwrap()).unwrap()
}

/// The reply and the message of `foffice macros run` on `file` with the real engine and `args`.
fn real(file: &str, args: &[&str]) -> (i32, Value, String) {
    let engine = std::env::var("F_OFFICE_MACRO_ENGINE").unwrap();
    let all = [&[file, "--engine", &engine, "--format", "json"], args].concat();
    let Ran {
        code,
        stdout,
        stderr,
    } = macros_run(&all);
    let reply = serde_json::from_str(&stdout).unwrap_or_default();
    (i32::from(code), reply, stderr)
}

/// The reply of a run on `file` with the real engine and `args`, which must succeed.
fn succeeds(file: &str, args: &[&str]) -> Value {
    let (code, reply, stderr) = real(file, args);
    assert_eq!(code, 0, "{args:?}: {stderr}");
    reply
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn writes_what_a_macro_leaves_with_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let file = macro_document(dir.path());
    let before = std::fs::read(&file).unwrap();
    let out = dir.path().join("made/new.docm");
    let out = out.to_str().unwrap();
    let reply = succeeds(&file, &["--entry", "Commands.Tidy", "--out", out]);
    assert_eq!(reply["output"], "first\tline\nsecond line\n");
    assert_eq!(
        (&reply["edited"], &reply["out"]),
        (&json!(true), &json!(out))
    );
    assert_eq!(text_of(out), "Done\r");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    // The new file has its macros, and a run on it can take its own name.
    let args = [
        "--entry",
        "Greet",
        "--arg",
        "-x ",
        "--arg",
        "3",
        "--out",
        out,
        "--overwrite",
    ];
    assert_eq!(succeeds(out, &args)["value"], "-x /4");
    assert_eq!(text_of(out), "-x Done\r");
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn a_macro_that_edits_nothing_leaves_the_file_as_it_is_with_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let file = macro_document(dir.path());
    let copy = dir.path().join("copy.docm");
    let copy = copy.to_str().unwrap();
    let args = [
        "--entry",
        "Length",
        "--policy",
        "safe-read-only",
        "--out",
        copy,
    ];
    let reply = succeeds(&file, &args);
    assert_eq!(
        (&reply["value"], &reply["edited"]),
        (&json!("6"), &json!(false))
    );
    assert_eq!(std::fs::read(copy).unwrap(), std::fs::read(&file).unwrap());
    let unwritten = dir.path().join("none.docm");
    let args = [
        "--entry",
        "Tidy",
        "--dry-run",
        "--out",
        unwritten.to_str().unwrap(),
    ];
    let reply = succeeds(&file, &args);
    assert_eq!(
        (&reply["edited"], &reply["out"]),
        (&json!(true), &Value::Null)
    );
    assert!(!unwritten.exists());
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn a_macro_that_fails_writes_no_file_with_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let file = macro_document(dir.path());
    let out = dir.path().join("new.docm");
    let out = out.to_str().unwrap();
    let cases: [(&[&str], &str, &str); 7] = [
        (&["Fails"], "vba-error", "no file was written"),
        (
            &["Tidy", "--policy", "safe-read-only"],
            "stopped",
            "the macro policy does not allow",
        ),
        (&["None"], "invalid", "foffice macros inspect"),
        (
            &["Greet", "--arg", "x"],
            "invalid",
            "foffice macros inspect",
        ),
        (
            &["Spins", "--max-instructions", "5000"],
            "stopped",
            "--max-instructions",
        ),
        (
            &["Asks", "--max-requests", "20"],
            "stopped",
            "--max-requests",
        ),
        (
            &[
                "Spins",
                "--max-seconds",
                "1",
                "--max-instructions",
                "9000000000",
            ],
            "",
            "--max-seconds",
        ),
    ];
    for (entry, status, message) in cases {
        let args = [&["--out", out, "--entry"], entry].concat();
        let (code, reply, stderr) = real(&file, &args);
        assert_eq!(code, 18, "{entry:?}: {stderr}");
        assert_eq!(
            reply["status"].as_str().unwrap_or_default(),
            status,
            "{entry:?}: {stderr}"
        );
        has(&stderr, message);
        assert!(!Path::new(out).exists(), "{entry:?}");
    }
    let (_, reply, _) = real(&file, &["--entry", "Fails", "--dry-run"]);
    assert_eq!(
        (&reply["output"], &reply["edited"]),
        (&json!("before\n"), &json!(true))
    );
    assert_eq!(reply["error"]["vba_number"], 5);
}
