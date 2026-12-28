//! Recorded Word macro scenarios in two sets (`scenarios.json` / `word.json` and
//! `members.json` / `members-word.json`, with VBA modules in `macros.bin`). `calls.json` and
//! `members-calls.json` hold each host object call and response so the tests can replay them
//! without the external macro engine.

use f_office_docs::editor::SourceHost;
use serde_json::{Value, json};

use super::*;

/// A set of recorded macros.
pub(super) struct Recorded {
    /// The file of its calls.
    pub(super) name: &'static str,
    scenarios: &'static str,
    word: &'static str,
    calls: &'static str,
    /// The macros that use a member which the host does not know yet.
    unknown: &'static [&'static str],
    len: usize,
}

pub(super) const RECORDED: [Recorded; 2] = [
    Recorded {
        name: "calls.json",
        scenarios: include_str!("scenarios/scenarios.json"),
        word: include_str!("scenarios/word.json"),
        calls: include_str!("scenarios/calls.json"),
        unknown: &[],
        len: 35,
    },
    Recorded {
        name: "members-calls.json",
        scenarios: include_str!("scenarios/members.json"),
        word: include_str!("scenarios/members-word.json"),
        calls: include_str!("scenarios/members-calls.json"),
        unknown: &[
            "other-font",
            "wrong-size",
            "size-steps",
            "paragraphs",
            "paragraph-ends",
            "paragraph-ends-before",
            "paragraph-ends-at-the-end",
        ],
        len: 41,
    },
];

/// The session of every recorded handle.
pub(super) const SESSION: u64 = 1;

/// A macro with its document, and what Word had after it.
pub(super) struct Scenario {
    pub(super) name: String,
    pub(super) entry: String,
    pub(super) word: Value,
    text: String,
    caret: usize,
    mode: String,
}

impl Recorded {
    /// The macros whose members the host knows.
    pub(super) fn scenarios(&self) -> Vec<Scenario> {
        let scenarios: Value = serde_json::from_str(self.scenarios).unwrap();
        let word: Value = serde_json::from_str(self.word).unwrap();
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let scenarios = scenarios["scenarios"].as_array().unwrap().iter();
        scenarios
            .map(|scenario| Scenario {
                name: text(&scenario["id"]),
                entry: text(&scenario["entry"]),
                word: word["scenarios"][&text(&scenario["id"])].clone(),
                text: text(&scenario["text"]),
                caret: usize::try_from(scenario["selection"].as_u64().unwrap()).unwrap(),
                mode: text(&scenario["mode"]),
            })
            .filter(|scenario| !self.unknown.contains(&scenario.name.as_str()))
            .collect()
    }

    /// The recorded calls of each macro, by its name.
    pub(super) fn calls(&self) -> Value {
        serde_json::from_str(self.calls).unwrap()
    }
}

impl Scenario {
    /// Its document as Word had it open, with the caret.
    pub(super) fn open(&self) -> DocumentEditor {
        let mut editor = document(&self.text, self.mode == "protected");
        editor.set_read_only(self.mode == "read-only");
        let caret = Utf16Range {
            start: self.caret,
            end: self.caret,
        };
        editor.select(caret).unwrap();
        editor
    }

    /// Checks the text, the bold characters and the selection of `editor` against Word's.
    pub(super) fn check(&self, editor: &mut DocumentEditor) {
        let after = &self.word["after"];
        let Utf16Range { start, end } = editor.selection_bounds().unwrap();
        let (text, bold) = content(editor);
        let found = json!({"text": text, "bold": bold, "selection": [start, end]});
        assert_eq!(&found, after, "{}", self.name);
    }
}

/// The recorded form of `value`.
fn written(value: &HostValue) -> Value {
    match value {
        HostValue::Empty => Value::Null,
        HostValue::Bool(on) => json!(on),
        HostValue::Integer(number) => json!(number),
        HostValue::Long(number) => json!(number),
        HostValue::Text(text) => json!(text),
        HostValue::Object(handle) => json!({"object": [handle.object_id, handle.generation]}),
        other => panic!("{other:?}"),
    }
}

/// The value of the recorded form `value`, whose numbers are all `Long`.
fn read(value: &Value) -> HostValue {
    match value {
        Value::Bool(on) => HostValue::Bool(*on),
        Value::Number(number) => HostValue::Long(i32::try_from(number.as_i64().unwrap()).unwrap()),
        Value::String(text) => HostValue::Text(text.clone()),
        other => HostValue::Object(handle(other)),
    }
}

fn handle(value: &Value) -> HostHandle {
    let number = |index: usize| u32::try_from(value["object"][index].as_u64().unwrap()).unwrap();
    HostHandle {
        session_id: SESSION,
        object_id: number(0),
        generation: number(1),
    }
}

fn written_answer(answer: &Result<HostValue, HostError>) -> Value {
    match answer {
        Ok(value) => written(value),
        Err(HostError::Vba { number, message }) => json!({"error": [number, message]}),
        Err(other) => panic!("{other:?}"),
    }
}

/// A Word host that writes down each call and its answer.
pub(super) struct Recorder<'e, S: SourceHost> {
    pub(super) host: WordHost<'e, S>,
    pub(super) calls: Vec<Value>,
}

impl<S: SourceHost> Host for Recorder<'_, S> {
    fn get_root(&mut self, name: &str) -> Result<HostHandle, HostError> {
        let root = self.host.get_root(name);
        let answer = written_answer(&root.clone().map(HostValue::Object));
        self.calls.push(json!(["root", name, answer]));
        root
    }

    fn effect(&self, receiver: HostHandle, member: &str, kind: InvokeKind) -> Effect {
        self.host.effect(receiver, member, kind)
    }

    fn invoke(
        &mut self,
        receiver: HostHandle,
        member: &str,
        kind: InvokeKind,
        arguments: &[HostValue],
    ) -> Result<HostValue, HostError> {
        let answer = self.host.invoke(receiver, member, kind, arguments);
        self.calls.push(json!([
            match kind {
                InvokeKind::Method => "call",
                InvokeKind::PropertyGet => "get",
                InvokeKind::PropertyLet => "let",
                InvokeKind::PropertySet => "set",
            },
            written(&HostValue::Object(receiver)),
            member,
            arguments.iter().map(written).collect::<Vec<_>>(),
            written_answer(&answer),
        ]));
        answer
    }

    fn release_handle(&mut self, handle: HostHandle) {
        self.host.release_handle(handle);
        let object = written(&HostValue::Object(handle));
        self.calls.push(json!(["release", object]));
    }
}

/// Gives `host` the recorded call `call` and checks its answer.
fn replay<S: SourceHost>(host: &mut WordHost<'_, S>, call: &Value) {
    let name = |index: usize| call[index].as_str().unwrap();
    let kind = match name(0) {
        "root" => {
            let answer = host.get_root(name(1)).map(HostValue::Object);
            assert_eq!(written_answer(&answer), call[2]);
            return;
        }
        "release" => return host.release_handle(handle(&call[1])),
        "call" => InvokeKind::Method,
        "get" => InvokeKind::PropertyGet,
        "let" => InvokeKind::PropertyLet,
        other => panic!("{other}"),
    };
    let arguments: Vec<HostValue> = call[3].as_array().unwrap().iter().map(read).collect();
    let answer = host.invoke(handle(&call[1]), name(2), kind, &arguments);
    assert_eq!(written_answer(&answer), call[4], "{call}");
}

#[test]
fn the_calls_of_the_recorded_macros_leave_what_word_had() {
    for recorded in &RECORDED {
        assert_eq!(recorded.scenarios().len(), recorded.len);
        replay_all(recorded);
    }
}

fn replay_all(recorded: &Recorded) {
    let calls = recorded.calls();
    for scenario in recorded.scenarios() {
        let mut editor = scenario.open();
        let mut host = WordHost::new(&mut editor, SESSION);
        for call in calls[&scenario.name].as_array().unwrap() {
            replay(&mut host, call);
        }
        let held = host.editor().held_ranges();
        assert_eq!(held, 0, "{}: every range went back", scenario.name);
        let closed = host.is_closed();
        drop(host);
        assert_eq!(closed, scenario.word.get("closed").is_some());
        if !closed {
            scenario.check(&mut editor);
        }
    }
}
