//! Macro tests run through the real engine, whose file the variable `F_OFFICE_MACRO_ENGINE`
//! names. `macros.bin` holds the test modules `WordMacro`, `WordScenarios`, `HostTests`, and
//! `WordMembers`; `renamed.bin` holds `Renamed`.

use std::time::Duration;

use serde_json::{Map, Value, json};

use super::recorded::{RECORDED, Recorded, Recorder, SESSION, Scenario};
use super::*;

const PROJECT: &[u8] = include_bytes!("scenarios/macros.bin");

fn engine() -> Engine {
    let file = std::env::var_os("F_OFFICE_MACRO_ENGINE").expect("F_OFFICE_MACRO_ENGINE is unset");
    Engine::load(&std::fs::read(file).unwrap()).unwrap()
}

/// The default limits with a long time, so that a test does not fail on a busy machine; the limit
/// of the instructions still ends a macro that runs on.
fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.engine_time = Duration::from_secs(300);
    limits
}

/// The options of a run under `policy`.
fn options(policy: Policy) -> RunOptions {
    RunOptions {
        policy,
        limits: limits(),
        ..RunOptions::default()
    }
}

/// Runs `entry` on `editor` as a macro that may edit the document.
fn run(editor: &mut DocumentEditor, entry: &str) -> MacroRun {
    let options = options(Policy::DocumentOnly);
    run_macro(&engine(), PROJECT, editor, entry, &[], options)
}

/// The text that the `Function` of `outcome` returned.
fn returned(outcome: Outcome) -> String {
    assert_eq!(outcome.status, Status::Finished, "{outcome:?}");
    outcome.value.map_or_default(|value| value.text)
}

/// Runs the macro of `scenario` on `editor`, and checks what it returns and where the range that
/// it holds lies. It gives the calls to the host, and whether the macro closed the document.
fn record(engine: &Engine, scenario: &Scenario, editor: &mut DocumentEditor) -> (Value, bool) {
    let name = &scenario.name;
    let mut host = Recorder {
        host: WordHost::new(editor, SESSION),
        calls: Vec::new(),
    };
    let options = SessionOptions {
        policy: Policy::Trusted,
        limits: limits(),
        ..host.host.session_options()
    };
    let mut session = engine.open_office(PROJECT, &mut host, &options).unwrap();
    let answer = returned(session.call(&scenario.entry, &[]).unwrap());
    assert_eq!(json!(answer), scenario.word["answer"], "{name}");
    if let Some(range) = scenario.word.get("range") {
        let bounds = returned(session.call("HostTests.Bounds", &[]).unwrap());
        assert_eq!(bounds, format!("{}|{}", range[0], range[1]), "{name}");
    }
    session.close();
    assert_eq!(host.host.editor().held_ranges(), 0, "{name}");
    (Value::Array(host.calls), host.host.is_closed())
}

/// Each macro of `set` returns what it returned in Word and leaves the document, the selection and
/// the range that it holds as Word had them, also in the saved file. The calls to the host are
/// those of the set's file; the test prints them when they differ, to be put in its place.
fn check_against_word(set: &Recorded) {
    let recorded = Value::Object(run_all(&engine(), set.scenarios()));
    if recorded != set.calls() {
        println!("{}\t{recorded}", set.name);
        panic!("{} does not hold these calls", set.name);
    }
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn the_recorded_macros_do_what_word_did() {
    check_against_word(&RECORDED[0]);
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn the_recorded_macros_of_more_members_do_what_word_did() {
    check_against_word(&RECORDED[1]);
}

/// The calls to the host of each of `scenarios`, whose results it checks against Word's.
fn run_all(engine: &Engine, scenarios: Vec<Scenario>) -> Map<String, Value> {
    let mut recorded = Map::new();
    for scenario in scenarios {
        let name = &scenario.name;
        let mut editor = scenario.open();
        let (calls, closed) = record(engine, &scenario, &mut editor);
        recorded.insert(name.clone(), calls);
        if closed {
            assert!(scenario.word.get("closed").is_some(), "{name}");
            continue;
        }
        scenario.check(&mut editor);
        if let Some(word) = scenario.word.get("reopened") {
            let file = editor.save().unwrap();
            let (text, bold) = content(&mut DocumentEditor::from_docx_bytes(&file).unwrap());
            let found = json!({"text": text, "bold": bold});
            assert_eq!(&found, word, "{name}: reopened");
        }
    }
    recorded
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn the_other_members_give_their_values() {
    let mut editor = document("draft", false);
    let run = run(&mut editor, "HostTests.Members");
    assert_eq!(returned(run.outcome.unwrap()), "True;6;6;ra;1|3;ra;False");
    assert!(!run.edited && !run.closed);
}

/// A procedure takes `ThisDocument` as a type, also when that module holds no code.
#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn an_empty_document_module_is_a_type() {
    let mut editor = document("draft", false);
    let run = run(&mut editor, "HostTests.NamedDocument");
    assert_eq!(returned(run.outcome.unwrap()), "dr");
}

/// The project of `Renamed.bas`, whose document module has the name `Letter`.
#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn a_document_module_can_have_another_name() {
    const RENAMED: &[u8] = include_bytes!("scenarios/renamed.bin");
    let mut editor = document("draft", false);
    let options = options(Policy::SafeReadOnly);
    let run = run_macro(
        &engine(),
        RENAMED,
        &mut editor,
        "Renamed.Start",
        &[],
        options,
    );
    assert_eq!(returned(run.outcome.unwrap()), "dr");
}

/// The edits before the member that the host does not know stay, and one undo takes them back.
/// `On Error Resume Next` does not carry the macro over it.
#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn a_macro_that_stops_leaves_one_step_to_undo() {
    let mut editor = document("draft", false);
    let run = run(&mut editor, "HostTests.StopsInTheMiddle");
    let outcome = run.outcome.unwrap();
    assert_eq!(outcome.status, Status::Stopped);
    assert!(outcome.diagnostics.contains("Range.Style"), "{outcome:?}");
    assert!(run.edited);
    assert_eq!(content(&mut editor).0, "half\r");
    editor.undo().unwrap();
    assert_eq!(content(&mut editor).0, "draft\r");
    assert!(editor.undo().is_err());
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn the_policy_keeps_the_document_as_it_is() {
    let mut editor = document("draft", false);
    for (policy, entry) in [
        (Policy::SafeReadOnly, "WordMacro.Main"),
        (Policy::DocumentOnly, "WordScenarios.ClosedDocument"),
    ] {
        let run = run_macro(&engine(), PROJECT, &mut editor, entry, &[], options(policy));
        assert_eq!(run.outcome.unwrap().status, Status::Stopped);
        assert!(!run.edited && !run.closed);
    }
    let options = RunOptions::default();
    let run = run_macro(
        &engine(),
        PROJECT,
        &mut editor,
        "WordMacro.Main",
        &[],
        options,
    );
    assert_eq!(run.outcome, Err(MacroError::Disabled));
    assert_eq!(content(&mut editor).0, "draft\r");
    assert_eq!(editor.held_ranges(), 0);
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn many_ranges_come_and_go() {
    let mut editor = document("draft", false);
    let run = run(&mut editor, "HostTests.ManyRanges");
    assert_eq!(run.outcome.unwrap().status, Status::Finished);
    assert_eq!(editor.held_ranges(), 0);
    assert_eq!(content(&mut editor).1, "b-----");
    editor.undo().unwrap();
    assert_eq!(content(&mut editor).1, "------");
}
