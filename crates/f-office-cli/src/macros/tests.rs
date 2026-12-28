//! Tests of `foffice macros inspect`: the output of a report in each format, the failures of the
//! engine's file, and the whole command with the real engine when `F_OFFICE_MACRO_ENGINE` names
//! its file.

use serde_json::{Value, json};

use super::*;
use crate::Environment;
use crate::tests::{Ran, has, run_with, write_docx};

/// A project with a macro, an event, a use of a file and a line that does not compile.
fn report(view_locked: bool) -> InspectReply {
    let inspection = json!({
        "schema_version": 1,
        "view_locked": view_locked,
        "code_page": 1252,
        "project_name": "Letters",
        "references": ["Word"],
        "modules": [
            {"name": "ThisDocument", "kind": "document", "host_type": "Word.Document",
             "controls": [], "source": (!view_locked).then_some("' text")},
            {"name": "Tools", "kind": "standard", "host_type": null, "controls": [],
             "source": null},
        ],
        "program_info": {
            "capabilities": [
                {"kind": "FileSystem", "module": "Tools", "line": 4, "detail": "Open"}
            ],
            "handlers": [
                {"module": "ThisDocument", "source": "Word.Document", "event": "Open",
                 "proc_name": "Document_Open"}
            ],
            "macros": [
                {"module": "Tools", "name": "Tidy", "arity": 0, "is_function": false},
                {"module": "Tools", "name": "Count", "arity": 2, "is_function": true},
            ],
        },
        "compile_diagnostics": ["a\tb"],
        "notes": [],
    });
    InspectReply {
        file: PathBuf::from("a b.docm"),
        inspection: serde_json::from_value(inspection).unwrap(),
    }
}

/// The stdout and stderr of `reply` in `format`.
fn printed(reply: &InspectReply, format: Format) -> (String, String) {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    print(reply, &mut Out::new(format, &mut stdout, &mut stderr));
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(stdout), text(stderr))
}

#[test]
fn prints_a_report_in_each_format() {
    let reply = report(false);
    let (human, next) = printed(&reply, Format::Human);
    assert_eq!(
        human.lines().collect::<Vec<_>>(),
        [
            "project Letters",
            "module ThisDocument (document Word.Document)",
            "module Tools (standard)",
            "macro Tools.Tidy (Sub, parameters: 0)",
            "macro Tools.Count (Function, parameters: 2)",
            "event ThisDocument.Document_Open (Word.Document Open)",
            "capability Tools.FileSystem (line 4: Open)",
            "compile-error (a\\tb)",
        ]
    );
    has(&next, "foffice macros inspect 'a b.docm' --json");
    let (agent, _) = printed(&reply, Format::Agent);
    assert_eq!(agent.lines().next(), Some("kind\tmodule\tname\tdetail"));
    assert_eq!(agent.lines().count(), 8);
    has(&agent, "capability\tTools\tFileSystem\tline 4: Open\n");
    let (quiet, next) = printed(&reply, Format::Quiet);
    assert_eq!(
        (quiet.as_str(), next.as_str()),
        ("Tools.Tidy\nTools.Count\n", "")
    );
    let (json, _) = printed(&reply, Format::Json);
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["file"], "a b.docm");
    assert_eq!(json["modules"][0]["source"], "' text");
    assert_eq!(json["program_info"]["macros"][0]["name"], "Tidy");
}

#[test]
fn a_locked_project_says_so_and_offers_no_source() {
    let (human, next) = printed(&report(true), Format::Human);
    has(&human, "project Letters, source locked by its author\n");
    assert_eq!(next, "");
}

#[test]
fn the_names_of_a_file_do_not_steer_a_terminal() {
    let mut reply = report(false);
    reply.inspection.project_name = "a\u{1b}[31m".to_owned();
    reply.inspection.modules[0].name = "b\u{9b}2J".to_owned();
    for format in [Format::Human, Format::Agent] {
        let (output, _) = printed(&reply, format);
        assert!(!output.contains(['\u{1b}', '\u{9b}']), "{output:?}");
        has(&output, "b\\u{9b}2J");
    }
}

/// Runs `foffice` with `args`, where no agent runs it.
fn foffice(args: &[&str]) -> Ran {
    run_with(&Environment::empty(), args)
}

#[test]
fn another_engine_or_none_is_a_failure_of_its_kind() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.docm");
    std::fs::write(&file, b"file").unwrap();
    let file = file.to_str().unwrap();
    let missing = dir.path().join("none.wasm");
    for (engine, reason) in [
        (file, "the macro engine has the checksum"),
        (missing.to_str().unwrap(), "none.wasm"),
    ] {
        let Ran {
            code,
            stdout,
            stderr,
        } = foffice(&["macros", "inspect", file, "--engine", engine]);
        assert_eq!((code, stdout.as_str()), (18, ""));
        has(&stderr, "error[macros]");
        has(&stderr, reason);
        has(&stderr, f_office_macros::ENGINE_COMMIT);
    }
    // Without --engine it takes the file beside the program, which the test program lacks.
    let Ran { code, stderr, .. } = foffice(&["macros", "inspect", file, "--json"]);
    assert_eq!(code, 18);
    let line: Value = serde_json::from_str(&stderr).unwrap();
    assert_eq!(line["error"], "macros");
    has(line["message"].as_str().unwrap(), ENGINE_FILE);
}

#[test]
fn a_file_or_an_engine_outside_the_allowed_folders_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let write = |folder: &tempfile::TempDir| {
        let path = folder.path().join("a.docm");
        std::fs::write(&path, b"file").unwrap();
        path.to_str().unwrap().to_owned()
    };
    let (inside, outside) = (write(&dir), write(&other));
    let allow = dir.path().to_str().unwrap();
    for (file, engine) in [(&inside, &outside), (&outside, &inside)] {
        let args = [
            "macros", "inspect", file, "--engine", engine, "--allow", allow,
        ];
        assert_eq!(foffice(&args).code, ErrorKind::PathNotAllowed.code());
    }
}

#[test]
fn json_and_format_do_not_go_together() {
    let args = ["macros", "inspect", "a.docm", "--json", "--format", "agent"];
    assert_eq!(foffice(&args).code, ErrorKind::Usage.code());
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE and a macro file in F_OFFICE_MACRO_FILE"]
fn inspects_a_file_with_the_real_engine() {
    let engine = std::env::var("F_OFFICE_MACRO_ENGINE").unwrap();
    let file = std::env::var("F_OFFICE_MACRO_FILE").unwrap();
    let Ran {
        code,
        stdout,
        stderr,
    } = foffice(&["macros", "inspect", &file, "--engine", &engine, "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let reply: Value = serde_json::from_str(&stdout).unwrap();
    assert_ne!(reply["modules"], json!([]));

    let dir = tempfile::tempdir().unwrap();
    let plain = write_docx(dir.path(), "plain.docx", "<w:p/>");
    let plain = plain.to_str().unwrap();
    let Ran { code, stderr, .. } = foffice(&["macros", "inspect", plain, "--engine", &engine]);
    assert_eq!(code, 18);
    has(&stderr, "the file holds no macros");
}
