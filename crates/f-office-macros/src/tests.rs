//! The session, the policy and the limits against a small scripted engine, and the real engine
//! when the environment names its file.

mod real;
mod scripted;

use crate::*;

/// The session of every test.
const SESSION: u64 = 777;

/// The object `object_id` of the session.
const fn object(object_id: u32) -> HostHandle {
    HostHandle {
        session_id: SESSION,
        object_id,
        generation: 1,
    }
}

/// The document of the test host.
const DOCUMENT: HostHandle = object(1);
/// The application of the test host.
const APPLICATION: HostHandle = object(2);

/// A host with a document and an application, which writes down each call.
#[derive(Default)]
struct TestHost {
    calls: Vec<String>,
    /// The handles that the session gave back, in order.
    released: Vec<HostHandle>,
    /// What `invoke` answers, when it is not what a document or an application answers.
    answer: Option<Result<HostValue, HostError>>,
    /// The switch that `invoke` turns.
    cancel: Option<CancelToken>,
}

impl Host for TestHost {
    fn get_root(&mut self, name: &str) -> Result<HostHandle, HostError> {
        self.calls.push(format!("root {name}"));
        match name.to_ascii_lowercase().as_str() {
            "activedocument" | "thisdocument" => Ok(DOCUMENT),
            "application" => Ok(APPLICATION),
            _ => Err(HostError::UnknownRoot(name.to_owned())),
        }
    }

    fn effect(&self, _: HostHandle, member: &str, kind: InvokeKind) -> Effect {
        match (member.to_ascii_lowercase().as_str(), kind) {
            ("name" | "application", InvokeKind::PropertyGet) => Effect::Read,
            ("delete", InvokeKind::Method) => Effect::EditDocument,
            _ => Effect::Outside,
        }
    }

    fn invoke(
        &mut self,
        receiver: HostHandle,
        member: &str,
        _: InvokeKind,
        _: &[HostValue],
    ) -> Result<HostValue, HostError> {
        self.calls.push(format!("{} {member}", receiver.object_id));
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
        if let Some(answer) = &self.answer {
            return answer.clone();
        }
        match member.to_ascii_lowercase().as_str() {
            "name" => Ok(HostValue::Text("Letter".to_owned())),
            "application" => Ok(HostValue::Object(APPLICATION)),
            _ => Err(HostError::UnknownMember(member.to_owned())),
        }
    }

    fn release_handle(&mut self, handle: HostHandle) {
        self.released.push(handle);
    }
}

/// Options that run macros under `policy`, with the document open.
fn options(policy: Policy) -> SessionOptions {
    let names = ["ActiveDocument", "ThisDocument", "Application"];
    SessionOptions {
        policy,
        libraries: TypeLibraries::Word,
        session_id: SESSION,
        roots: names.map(str::to_owned).to_vec(),
        documents: vec![("ThisDocument".to_owned(), DOCUMENT)],
        ..SessionOptions::default()
    }
}

#[test]
fn a_policy_allows_what_its_name_says() {
    let allowed = |policy: Policy| {
        [Effect::Read, Effect::EditDocument, Effect::Outside].map(|effect| policy.allows(effect))
    };
    assert_eq!(allowed(Policy::Disabled), [false, false, false]);
    assert_eq!(allowed(Policy::SafeReadOnly), [true, false, false]);
    assert_eq!(allowed(Policy::DocumentOnly), [true, true, false]);
    assert_eq!(allowed(Policy::Trusted), [true, true, true]);
    assert_eq!(Policy::default(), Policy::Disabled);
}

#[test]
fn a_module_with_another_checksum_is_refused() {
    let error = Engine::load(b"abc").unwrap_err();
    let found = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_owned();
    assert_eq!(error, MacroError::EngineChecksum { found });
}
