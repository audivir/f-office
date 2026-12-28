//! A small engine whose answers a test writes: `begin_call` answers by the first letter of the
//! procedure's name.
//!
//! - `r`: it sends the test's request, and after the host's answer the run ends. The bytes of
//!   the answer are then its diagnostics.
//! - `p`: it ends by a refusal of the policy, and the session with it.
//! - `t`: it stops with a fault. `l`: it never ends. `g`: its message is no message.

use std::fmt::Write as _;
use std::time::Duration;

use super::*;

/// The end of a run that prints `ok`.
const FINISHED: [u8; 42] = finished(false);
/// The end of a run that ends the session.
const ENDED: [u8; 42] = finished(true);

const fn finished(ended: bool) -> [u8; 42] {
    let mut bytes = [0; 42];
    bytes[0] = 1;
    bytes[1] = 0x10;
    bytes[2] = ended as u8;
    bytes[16] = 2;
    bytes[20] = b'o';
    bytes[21] = b'k';
    bytes
}

/// The message of the use of `member` of `receiver` as a `kind`, without arguments, which frees
/// `freed`.
fn request(receiver: HostHandle, member: &str, kind: u8, freed: &[HostHandle]) -> Vec<u8> {
    let mut out = vec![1, 2];
    out.extend(u32::try_from(freed.len()).unwrap().to_le_bytes());
    for handle in freed.iter().chain([&receiver]) {
        out.extend(handle.session_id.to_le_bytes());
        out.extend(handle.object_id.to_le_bytes());
        out.extend(handle.generation.to_le_bytes());
    }
    out.extend(u32::try_from(member.len()).unwrap().to_le_bytes());
    out.extend(member.as_bytes());
    out.push(kind);
    out.extend([0; 4]);
    out
}

/// The text of `bytes` in the text form of a module.
fn data(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "\\{byte:02x}");
        text
    })
}

/// The scripted engine with the interface `version` that sends `request`.
fn module(version: u32, request: &[u8]) -> Vec<u8> {
    let request_length = request.len();
    let (request, finished, ended) = (data(request), data(&FINISHED), data(&ENDED));
    let text = format!(
        r#"(module
  (memory (export "memory") 1)
  (global $next (mut i32) (i32.const 4096))
  (global $out (mut i32) (i32.const 0))
  (global $out_len (mut i32) (i32.const 0))
  (global $diag (mut i32) (i32.const 0))
  (global $diag_len (mut i32) (i32.const 0))
  (data (i32.const 1024) "{request}")
  (data (i32.const 2048) "{finished}")
  (data (i32.const 2112) "{ended}")
  (data (i32.const 2176) "\01\11\00\00\00\00\00\00\00\00")
  (data (i32.const 2240) "\09\09")
  (func (export "vb_wasm_version") (result i32) (i32.const {version}))
  (func (export "vb_alloc") (param i32) (result i32)
    (global.get $next)
    (global.set $next (i32.add (global.get $next) (local.get 0)))
    (block $fits
      (br_if $fits (i32.le_u (global.get $next) (i32.mul (memory.size) (i32.const 65536))))
      (br_if $fits (i32.ne (i32.const -1) (memory.grow
        (i32.add (i32.const 1) (i32.div_u (local.get 0) (i32.const 65536))))))
      (return (i32.const 0)))
  )
  (func (export "vb_free") (param i32 i32))
  (func (export "vb_wasm_out_ptr") (result i32) (global.get $out))
  (func (export "vb_wasm_out_len") (result i32) (global.get $out_len))
  (func (export "vb_wasm_diag_ptr") (result i32) (global.get $diag))
  (func (export "vb_wasm_diag_len") (result i32) (global.get $diag_len))
  (func $say (param i32 i32) (global.set $out (local.get 0)) (global.set $out_len (local.get 1)))
  (func (export "vb_wasm_session_open_office_hosted") (param i32 i32 i32 i32) (result i32)
    (i32.const 0))
  (func (export "vb_wasm_session_handle") (result i64) (i64.const 5))
  (func (export "vb_wasm_session_begin_call") (param i64 i32 i32 i32 i32) (result i32)
    (local $name i32)
    (local.set $name (i32.load8_u (local.get 1)))
    (if (i32.eq (local.get $name) (i32.const {t})) (then unreachable))
    (if (i32.eq (local.get $name) (i32.const {l})) (then (loop $again (br $again))))
    (if (i32.eq (local.get $name) (i32.const {g}))
      (then (call $say (i32.const 2240) (i32.const 2)) (return (i32.const 100))))
    (if (i32.eq (local.get $name) (i32.const {p}))
      (then (call $say (i32.const 2112) (i32.const 42)) (return (i32.const 5))))
    (call $say (i32.const 1024) (i32.const {request_length}))
    (i32.const 100))
  (func (export "vb_wasm_session_step") (param i64 i32 i32) (result i32)
    (global.set $diag (local.get 1))
    (global.set $diag_len (local.get 2))
    (call $say (i32.const 2048) (i32.const 42))
    (i32.const 0))
  (func (export "vb_wasm_session_cancel") (param i64) (result i32) (i32.const 1))
  (func (export "vb_wasm_session_has_listener") (param i64 i64 i32 i32 i32 i32) (result i32)
    (local $name i32)
    (local.set $name (i32.load8_u (local.get 4)))
    (if (i32.eq (local.get $name) (i32.const {y})) (then (return (i32.const 1))))
    (if (i32.eq (local.get $name) (i32.const {n})) (then (return (i32.const 0))))
    (if (i32.eq (local.get $name) (i32.const {i})) (then (return (i32.const 3))))
    (i32.const 99))
  (func (export "vb_wasm_session_close_hosted") (param i64) (result i32)
    (call $say (i32.const 2176) (i32.const 10))
    (i32.const 1))
)"#,
        t = u32::from(b't'),
        l = u32::from(b'l'),
        g = u32::from(b'g'),
        p = u32::from(b'p'),
        y = u32::from(b'y'),
        n = u32::from(b'n'),
        i = u32::from(b'i'),
    );
    wat::parse_str(text).unwrap()
}

/// Runs `procedure` of the scripted engine that sends `request`, on `host` with `options`.
fn run(
    procedure: &str,
    request: &[u8],
    host: &mut TestHost,
    options: &SessionOptions,
) -> Result<Outcome, MacroError> {
    let engine = Engine::of_module(&module(ENGINE_INTERFACE, request)).unwrap();
    let mut session = engine.open_office(b"file", host, options)?;
    let outcome = session.call(procedure, &[]);
    let ended = outcome.as_ref().map_or(true, |o| o.session_ended);
    assert_eq!(session.has_ended(), ended);
    if ended {
        assert_eq!(session.call("r", &[]), Err(MacroError::SessionEnded));
    }
    outcome
}

/// The document's name, read.
fn read_name() -> Vec<u8> {
    request(DOCUMENT, "Name", 1, &[])
}

#[test]
fn a_request_goes_to_the_host_and_its_answer_to_the_macro() {
    let mut host = TestHost::default();
    let outcome = run("r", &read_name(), &mut host, &options(Policy::SafeReadOnly)).unwrap();
    assert_eq!(outcome.status, Status::Finished);
    assert_eq!(outcome.output, "ok");
    assert_eq!(outcome.diagnostics, "\u{1}\0\t\u{6}\0\0\0Letter");
    assert_eq!(host.calls, ["1 Name"]);
    assert_eq!(host.released, [DOCUMENT]);
}

#[test]
fn the_policy_refuses_before_the_host_acts() {
    for (policy, member, kind, allowed) in [
        (Policy::SafeReadOnly, "Delete", 0, false),
        (Policy::DocumentOnly, "Delete", 0, true),
        (Policy::DocumentOnly, "Quit", 0, false),
        (Policy::Trusted, "Quit", 0, true),
        (Policy::SafeReadOnly, "Name", 2, false),
    ] {
        let mut host = TestHost::default();
        let request = request(DOCUMENT, member, kind, &[]);
        let outcome = run("r", &request, &mut host, &options(policy)).unwrap();
        let refused = outcome.diagnostics.contains("the macro policy");
        assert_eq!(refused, !allowed, "{policy:?} {member}");
        assert_eq!(host.calls.len(), usize::from(allowed));
    }
}

#[test]
fn a_disabled_policy_opens_no_session() {
    let mut host = TestHost::default();
    let result = run("r", &read_name(), &mut host, &options(Policy::Disabled));
    assert_eq!(result, Err(MacroError::Disabled));
    assert!(host.calls.is_empty() && host.released.is_empty());
}

#[test]
fn an_object_that_the_engine_does_not_hold_is_stale() {
    let freed_and_used = request(DOCUMENT, "Name", 1, &[DOCUMENT]);
    for request in [request(object(9), "Name", 1, &[]), freed_and_used] {
        let mut host = TestHost::default();
        let outcome = run("r", &request, &mut host, &options(Policy::Trusted)).unwrap();
        assert_eq!(outcome.diagnostics.as_bytes(), [1, 1, 2]);
        assert_eq!(host.calls, [""; 0]);
        assert_eq!(host.released, [DOCUMENT]);
    }
}

#[test]
fn a_reply_that_the_engine_would_not_take_gives_its_objects_back() {
    let foreign = HostHandle {
        session_id: 1,
        ..object(8)
    };
    let mut deep = HostValue::Object(object(7));
    for _ in 0..=wire::MAX_DEPTH {
        deep = HostValue::Array(vec![deep]);
    }
    for (value, back, error) in [
        (HostValue::Object(foreign), foreign, 2),
        (deep, object(7), 5),
    ] {
        let mut host = TestHost {
            answer: Some(Ok(value)),
            ..TestHost::default()
        };
        let outcome = run("r", &read_name(), &mut host, &options(Policy::Trusted)).unwrap();
        assert_eq!(outcome.diagnostics.as_bytes()[..3], [1, 1, error]);
        assert_eq!(host.released, [back, DOCUMENT]);
    }
}

#[test]
fn the_objects_of_an_array_of_rows_go_back_too() {
    let items = vec![HostValue::Object(object(7)), HostValue::Error(2042)];
    let array = Array2D::new(1, 2, (1, 1), items).unwrap();
    let mut host = TestHost {
        answer: Some(Ok(HostValue::Array2D(array))),
        ..TestHost::default()
    };
    run("r", &read_name(), &mut host, &options(Policy::Trusted)).unwrap();
    assert_eq!(host.released, [DOCUMENT, object(7)]);
}

/// However a run ends, the host gets back each object once: the document that the engine held
/// from the start, and the object of the answer, which it got twice.
#[test]
fn every_end_gives_every_object_back_once() {
    let twice = HostValue::Array(vec![HostValue::Object(object(7)); 2]);
    let mut host = TestHost {
        answer: Some(Ok(twice)),
        ..TestHost::default()
    };
    run("r", &read_name(), &mut host, &options(Policy::Trusted)).unwrap();
    assert_eq!(host.released, [DOCUMENT, object(7)]);

    let mut host = TestHost::default();
    let stopped = run("p", &read_name(), &mut host, &options(Policy::Trusted)).unwrap();
    assert_eq!(stopped.status, Status::Stopped);
    assert!(stopped.session_ended);
    assert_eq!(host.released, [DOCUMENT]);

    for procedure in ["t", "g"] {
        let mut host = TestHost::default();
        let error = run(
            procedure,
            &read_name(),
            &mut host,
            &options(Policy::Trusted),
        );
        match (procedure, error.unwrap_err()) {
            ("t", MacroError::EngineFault(_)) | ("g", MacroError::Wire(_)) => {}
            (_, other) => panic!("{procedure}: {other}"),
        }
        assert_eq!(host.released, [DOCUMENT]);
    }
}

#[test]
fn a_macro_that_never_ends_stops_at_its_time() {
    let mut options = options(Policy::Trusted);
    options.limits.engine_time = Duration::from_millis(20);
    let mut host = TestHost::default();
    let result = run("l", &read_name(), &mut host, &options);
    assert_eq!(result, Err(MacroError::TimeExceeded));
    assert_eq!(host.released, [DOCUMENT]);
}

#[test]
fn another_thread_stops_a_macro_that_never_ends() {
    let mut options = options(Policy::Trusted);
    options.limits.engine_time = Duration::from_secs(60);
    let cancel = options.cancel.clone();
    let mut host = TestHost::default();
    let result = std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            cancel.cancel();
        });
        run("l", &read_name(), &mut host, &options)
    });
    assert_eq!(result, Err(MacroError::Cancelled));
    assert_eq!(host.released, [DOCUMENT]);
}

/// A cancel while the host works lets the engine end the run, so that its output stays.
#[test]
fn a_cancel_of_the_host_keeps_the_output() {
    let options = options(Policy::Trusted);
    let mut host = TestHost {
        cancel: Some(options.cancel.clone()),
        ..TestHost::default()
    };
    let engine = Engine::of_module(&module(ENGINE_INTERFACE, &read_name())).unwrap();
    let mut session = engine.open_office(b"file", &mut host, &options).unwrap();
    assert_eq!(session.call("r", &[]).unwrap().output, "ok");
    session.close();
    assert_eq!(host.released, [DOCUMENT]);
}

#[test]
fn a_file_past_the_limits_is_refused() {
    let engine = Engine::of_module(&module(ENGINE_INTERFACE, &[])).unwrap();
    let limits = Limits::default();
    let inspect = |bytes: usize, limits: &Limits| {
        engine
            .inspect_office(&vec![0; bytes], TypeLibraries::Word, limits)
            .unwrap_err()
    };
    let bytes = MAX_INPUT_BYTES + 1;
    assert_eq!(inspect(bytes, &limits), MacroError::InputTooLarge { bytes });
    // The module's first page fits, and the file does not.
    let small = Limits {
        memory_bytes: 1 << 16,
        ..Limits::default()
    };
    let options = SessionOptions {
        limits: small,
        ..options(Policy::Trusted)
    };
    let mut host = TestHost::default();
    let arguments = "a".repeat(1 << 20);
    let mut session = engine.open_office(b"", &mut host, &options).unwrap();
    let result = session.call("r", &[&arguments]);
    assert!(matches!(result, Err(MacroError::EngineFault(_))));
    drop(session);
    assert_eq!(host.released, [DOCUMENT]);
}

#[test]
fn an_engine_of_another_interface_or_with_imports_is_refused() {
    let engine = Engine::of_module(&module(5, &[])).unwrap();
    let error = engine.inspect_office(b"", TypeLibraries::None, &Limits::default());
    assert_eq!(error, Err(MacroError::EngineInterface { found: 5 }));

    let imports = wat::parse_str(r#"(module (import "env" "read" (func)))"#).unwrap();
    let error = Engine::of_module(&imports).unwrap_err();
    assert_eq!(error, MacroError::EngineModule("it has imports".to_owned()));
    let error = Engine::of_module(b"no module").unwrap_err();
    assert!(matches!(error, MacroError::EngineModule(_)));
}

#[test]
fn has_listener_surfaces_engine_errors_and_ends_the_session() {
    let engine = Engine::of_module(&module(ENGINE_INTERFACE, &[])).unwrap();
    let options = options(Policy::Trusted);
    let ask = |event: &str| {
        let mut host = TestHost::default();
        let mut session = engine.open_office(b"file", &mut host, &options).unwrap();
        let result = session.has_listener(DOCUMENT, event);
        let ended = session.has_ended();
        drop(session);
        (result, ended, host.released)
    };
    assert_eq!(ask("y"), (Ok(true), false, vec![DOCUMENT]));
    assert_eq!(ask("n"), (Ok(false), false, vec![DOCUMENT]));
    assert_eq!(
        ask("i"),
        (
            Err(MacroError::Refused {
                diagnostics: String::new()
            }),
            true,
            vec![DOCUMENT]
        )
    );
    assert_eq!(
        ask("f"),
        (
            Err(MacroError::EngineFault(String::new())),
            true,
            vec![DOCUMENT]
        )
    );
}
