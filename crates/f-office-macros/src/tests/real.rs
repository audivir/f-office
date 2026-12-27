//! The real engine, whose file the variable `F_OFFICE_MACRO_ENGINE` names. The project
//! `word_events.bin` is a synthetic VBA project with a `ThisDocument` module that
//! handles `Document_Open`, compares two roots, and stops a save.

use super::*;
use crate::limits::CancelToken;

const PROJECT: &[u8] = include_bytes!("word_events.bin");

fn engine() -> Engine {
    let file = std::env::var_os("F_OFFICE_MACRO_ENGINE").expect("F_OFFICE_MACRO_ENGINE is unset");
    Engine::load(&std::fs::read(file).unwrap()).unwrap()
}

fn inspect(file: &[u8]) -> Result<Inspection, MacroError> {
    engine().inspect_office(file, TypeLibraries::Word, &Limits::default())
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn an_inspection_names_the_macros_and_the_events() {
    let inspection = inspect(PROJECT).unwrap();
    assert!(!inspection.view_locked);
    let module = &inspection.modules[0];
    assert_eq!(module.host_type.as_deref(), Some("Word.Document"));
    assert!(module.source.as_ref().unwrap().contains("Document_Open"));
    let program = inspection.program_info.unwrap();
    let macros: Vec<&str> = program.macros.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(macros, ["Hook", "CheckIdentity"]);
    assert!(program.macros.iter().all(Macro::starts_alone));
    let events: Vec<&str> = program.handlers.iter().map(|h| h.event.as_str()).collect();
    assert_eq!(events, ["Open", "DocumentBeforeSave"]);
    assert_eq!(program.capabilities, []);
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn a_locked_project_gives_no_source() {
    let mut locked = PROJECT.to_vec();
    let name = b"Name=\"Project\"\r\n";
    let at = locked.windows(name.len()).position(|w| w == name).unwrap();
    locked[at..at + name.len()].copy_from_slice(b"CMG=\"AABBCCDD\"\r\n");
    let inspection = inspect(&locked).unwrap();
    assert!(inspection.view_locked);
    assert!(inspection.modules.iter().all(|m| m.source.is_none()));
    assert!(inspection.program_info.is_some());
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn a_damaged_project_is_refused() {
    for file in [&PROJECT[..1500], b"hello"] {
        assert!(matches!(inspect(file), Err(MacroError::Refused { .. })));
    }
}

/// The engine goes on after each look at the clock, also in the middle of its translation.
#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn small_slices_change_no_answer() {
    let mut answers = Vec::new();
    for slice in [None, Some(100_000)] {
        let mut instance =
            (engine().start(PROJECT.len(), &Limits::default(), CancelToken::default())).unwrap();
        if let Some(slice) = slice {
            instance.set_fuel_slice(slice);
        }
        let answer = instance.ask("vb_wasm_inspect_office", [PROJECT], |[file]| {
            (file.address, file.length, 1u32)
        });
        answers.push(answer.unwrap().out);
    }
    assert_eq!(answers[0], answers[1]);
}

#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn a_session_runs_macros_and_events() {
    let mut host = TestHost::default();
    let mut session = engine()
        .open_office(PROJECT, &mut host, &options(Policy::SafeReadOnly))
        .unwrap();
    assert!(session.has_listener(DOCUMENT, "Open").unwrap());
    assert!(!session.has_listener(DOCUMENT, "Close").unwrap());
    let identity = session.call("ThisDocument.CheckIdentity", &[]).unwrap();
    assert_eq!(identity.output, "Letter|True\n");
    let opened = session.raise_event(DOCUMENT, "Open", &[]).unwrap();
    assert_eq!(opened.output, "opened\n");

    let missing = session.call("NoSuchMacro", &[]).unwrap();
    assert_eq!(missing.status, Status::Invalid);
    session.close();
    assert_eq!(host.released, [DOCUMENT]);
}

/// A handler that the macro hooks to the application changes the event's last argument.
#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn a_hooked_handler_changes_an_argument_of_its_event() {
    let mut host = TestHost::default();
    let mut session = engine()
        .open_office(PROJECT, &mut host, &options(Policy::SafeReadOnly))
        .unwrap();
    session.call("ThisDocument.Hook", &[]).unwrap();
    assert!(
        session
            .has_listener(APPLICATION, "DocumentBeforeSave")
            .unwrap()
    );
    let no = HostValue::Bool(false);
    let arguments = [HostValue::Object(DOCUMENT), no.clone(), no];
    let saved = session
        .raise_event(APPLICATION, "DocumentBeforeSave", &arguments)
        .unwrap();
    assert_eq!(saved.output, "before-save\n");
    assert_eq!(saved.arguments[2], HostValue::Bool(true));
    session.close();
    let mut released = host.released;
    released.sort_unstable();
    released.dedup();
    assert_eq!(released, [DOCUMENT, APPLICATION]);
}

/// The host gets back each object of an event's arguments once: when the engine refuses the event
/// for a missing argument or for the object of another session, and when no macro handles it.
#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn an_event_that_does_not_run_gives_its_objects_back_once() {
    let foreign = HostHandle {
        session_id: 1,
        ..object(9)
    };
    for (event, given) in [
        ("DocumentBeforeSave", object(9)),
        ("DocumentBeforeSave", foreign),
        ("DocumentBeforeClose", object(9)),
    ] {
        let mut host = TestHost::default();
        let mut session = engine()
            .open_office(PROJECT, &mut host, &options(Policy::SafeReadOnly))
            .unwrap();
        session.call("ThisDocument.Hook", &[]).unwrap();
        let twice = HostValue::Array(vec![HostValue::Object(given); 2]);
        let outcome = session.raise_event(APPLICATION, event, &[twice]).unwrap();
        assert_eq!(outcome.output, "", "{event} {given:?}");
        session.close();
        let mut released = host.released;
        released.sort_unstable();
        let mut expected = [DOCUMENT, APPLICATION, given];
        expected.sort_unstable();
        assert_eq!(released, expected, "{event} {given:?}");
    }
}

/// A host that calls every use a use of the outside: the policy then stops the macro.
#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn the_policy_ends_a_macro_and_its_session() {
    struct Strict(TestHost);
    impl Host for Strict {
        fn get_root(&mut self, name: &str) -> Result<HostHandle, HostError> {
            self.0.get_root(name)
        }
        fn invoke(
            &mut self,
            receiver: HostHandle,
            member: &str,
            kind: InvokeKind,
            arguments: &[HostValue],
        ) -> Result<HostValue, HostError> {
            self.0.invoke(receiver, member, kind, arguments)
        }
        fn release_handle(&mut self, handle: HostHandle) {
            self.0.release_handle(handle);
        }
    }
    let mut host = Strict(TestHost::default());
    let mut session = engine()
        .open_office(PROJECT, &mut host, &options(Policy::DocumentOnly))
        .unwrap();
    let outcome = session.call("ThisDocument.CheckIdentity", &[]).unwrap();
    assert_eq!(outcome.status, Status::Stopped);
    assert_eq!(outcome.error.unwrap().code, "VB4001");
    assert!(session.has_ended());
    drop(session);
    assert_eq!(host.0.released, [DOCUMENT]);
    assert!(!host.0.calls.iter().any(|call| call.ends_with("Name")));
}

/// A cancel while the host works: the engine ends the run by its own code.
#[test]
#[ignore = "needs the engine's file in F_OFFICE_MACRO_ENGINE"]
fn the_engine_ends_a_cancelled_run_by_itself() {
    let options = options(Policy::Trusted);
    let mut host = TestHost {
        cancel: Some(options.cancel.clone()),
        ..TestHost::default()
    };
    let mut session = engine().open_office(PROJECT, &mut host, &options).unwrap();
    let outcome = session.call("ThisDocument.CheckIdentity", &[]).unwrap();
    assert_eq!(outcome.status, Status::Stopped);
    assert_eq!(outcome.error.unwrap().code, "VB5004");
    drop(session);
    assert_eq!(host.released, [DOCUMENT]);
}
