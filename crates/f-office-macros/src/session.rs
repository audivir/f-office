//! A run of macros against a host: the steps between the engine's requests and the host's
//! answers.

use serde_json::json;

use crate::engine::{Engine, TypeLibraries, accepted, status};
use crate::error::MacroError;
use crate::host::{Host, LiveHandles};
use crate::instance::{Answer, Block, Instance};
use crate::limits::{CancelToken, Limits};
use crate::policy::Policy;
use crate::value::{HostError, HostHandle, HostValue};
use crate::wire::{
    Finished, Invocation, Message, Reply, Request, WireError, decode_message, encode_arguments,
    encode_reply,
};

/// What a session starts from.
#[derive(Clone, Debug, Default)]
pub struct SessionOptions {
    /// What the macros may ask of the host.
    pub policy: Policy,
    /// The bounds of each run.
    pub limits: Limits,
    /// The object models whose names the engine knows.
    pub libraries: TypeLibraries,
    /// The number that each handle of the host carries in this session.
    pub session_id: u64,
    /// The names of the host's root objects.
    pub roots: Vec<String>,
    /// The objects that document modules stand for, by the names of the modules, such as
    /// `ThisDocument`. The engine holds each from the start, and it opens no file that has no
    /// module of a name here. It asks the host for the others when a macro uses them.
    pub documents: Vec<(String, HostHandle)>,
    /// The switch that stops the session.
    pub cancel: CancelToken,
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Status {
    /// The macro ran to its end.
    Finished,
    /// The macro ended with a VBA error that it did not handle.
    VbaError,
    /// The policy, the host, a cancel or a limit stopped the macro.
    Stopped,
    /// The macro uses what the engine does not know.
    Unsupported,
    /// There is no such macro, or its arguments do not fit.
    Invalid,
}

/// The value that a `Function` returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReturnValue {
    /// Its `VarType`.
    pub var_type: i32,
    /// Its text.
    pub text: String,
}

/// The error that ended a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunError {
    /// The engine's code, such as `VB4001` for what the policy refuses.
    pub code: String,
    /// The line of the module, from 1.
    pub line: Option<u32>,
    /// The number of the VBA error, `Err.Number`.
    pub vba_number: Option<i32>,
}

/// What a run gave.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Outcome {
    /// How it ended.
    pub status: Status,
    /// What `Debug.Print` wrote.
    pub output: String,
    /// The value that a `Function` returned.
    pub value: Option<ReturnValue>,
    /// The error that ended it.
    pub error: Option<RunError>,
    /// The arguments of the event after the run, which a handler can change, such as `Cancel`.
    pub arguments: Vec<HostValue>,
    /// The engine's lines about the error.
    pub diagnostics: String,
    /// Whether the session ended with the run, and runs nothing more.
    pub session_ended: bool,
}

/// A project of macros that is ready to run against `host`. When it closes, or a run fails, or
/// it is dropped, the host gets back every handle that the engine held.
pub struct Session<'h, H: Host + ?Sized> {
    host: &'h mut H,
    /// The engine; none after the session ended.
    instance: Option<Instance>,
    /// The engine's number of the session.
    number: u64,
    live: LiveHandles,
    policy: Policy,
    /// The number that each handle of the host carries.
    handles_of: u64,
    cancel: CancelToken,
}

impl Engine {
    /// Opens the macros of the Office file `file` against `host`. It runs none.
    ///
    /// # Errors
    ///
    /// When the policy lets no macro run, the file holds no macros, or the engine cannot read or
    /// compile them.
    pub fn open_office<'h, H: Host + ?Sized>(
        &self,
        file: &[u8],
        host: &'h mut H,
        options: &SessionOptions,
    ) -> Result<Session<'h, H>, MacroError> {
        if !options.policy.runs_macros() {
            return Err(MacroError::Disabled);
        }
        let instance = self.start(file.len(), &options.limits, options.cancel.clone())?;
        let mut session = Session {
            host,
            instance: Some(instance),
            number: 0,
            live: LiveHandles::default(),
            policy: options.policy,
            handles_of: options.session_id,
            cancel: options.cancel.clone(),
        };
        let documents: Vec<HostHandle> = options.documents.iter().map(|(_, h)| *h).collect();
        session.live.take(&documents);
        let configuration = configuration(options).to_string();
        let inputs = [file, configuration.as_bytes()];
        let answer = session.guarded(|instance| {
            accepted(instance.ask("vb_wasm_session_open_office_hosted", inputs, two_blocks)?)?;
            instance.run("vb_wasm_session_handle", ())
        })?;
        session.number = answer;
        Ok(session)
    }
}

/// The parameters of a function that takes two inputs.
const fn two_blocks([first, second]: [Block; 2]) -> (u32, u32, u32, u32) {
    (first.address, first.length, second.address, second.length)
}

/// The engine's configuration of a session. The interface takes each long number as a text.
fn configuration(options: &SessionOptions) -> serde_json::Value {
    let documents: serde_json::Map<String, serde_json::Value> = options
        .documents
        .iter()
        .map(|(name, handle)| {
            let handle = json!({
                "session_id": handle.session_id.to_string(),
                "object_id": handle.object_id,
                "generation": handle.generation,
            });
            (name.clone(), handle)
        })
        .collect();
    let limits = &options.limits;
    json!({
        "typelibs": options.libraries.flags(),
        "session_id": options.session_id.to_string(),
        "roots": options.roots,
        "doc_handles": documents,
        "limits": {
            "source_bytes": limits.source_bytes.to_string(),
            "instructions": limits.instructions.to_string(),
            "output_bytes": limits.output_bytes.to_string(),
            "call_frames": limits.call_frames.to_string(),
            "max_host_requests": limits.host_requests.to_string(),
        },
        "capabilities": { "filesystem": false },
    })
}

/// The arguments of a procedure as the engine takes them: each as its length and its text.
fn packed(arguments: &[&str]) -> Result<Vec<u8>, WireError> {
    let mut out = Vec::new();
    for argument in arguments {
        let length = u32::try_from(argument.len()).map_err(|_| WireError::TooLong)?;
        out.extend(length.to_le_bytes());
        out.extend(argument.as_bytes());
    }
    Ok(out)
}

impl<H: Host + ?Sized> Session<'_, H> {
    /// Runs the public procedure `entry`, `Name` or `Module.Name`, with the texts `arguments`.
    ///
    /// # Errors
    ///
    /// When the engine fails, runs out of time or is cancelled while it computes. The session
    /// has then ended. A macro that ends with an error is an [`Outcome`].
    pub fn call(&mut self, entry: &str, arguments: &[&str]) -> Result<Outcome, MacroError> {
        let arguments = packed(arguments)?;
        let number = self.number;
        self.instance()?.restart_clock();
        let answer = self.guarded(|instance| {
            let inputs = [entry.as_bytes(), arguments.as_slice()];
            instance.ask("vb_wasm_session_begin_call", inputs, |blocks| {
                let (entry, entry_length, arguments, arguments_length) = two_blocks(blocks);
                (number, entry, entry_length, arguments, arguments_length)
            })
        })?;
        self.drive(answer)
    }

    /// Tells the macros that `source` raised `event`, such as `Open`, with `arguments`.
    ///
    /// # Errors
    ///
    /// As [`Self::call`], or when an argument has no message. The host gets back the objects of
    /// arguments that the engine did not take.
    pub fn raise_event(
        &mut self,
        source: HostHandle,
        event: &str,
        arguments: &[HostValue],
    ) -> Result<Outcome, MacroError> {
        self.instance()?.restart_clock();
        let mut handles = Vec::new();
        for argument in arguments {
            argument.collect_handles(&mut handles);
        }
        let message =
            encode_arguments(arguments).inspect_err(|_| self.live.refuse(&handles, self.host))?;
        self.live.take(&handles);
        let number = self.number;
        let answer = self.guarded(|instance| {
            let inputs = [event.as_bytes(), message.as_slice()];
            instance.ask("vb_wasm_session_begin_event", inputs, |blocks| {
                let (event, event_length, arguments, arguments_length) = two_blocks(blocks);
                let HostHandle {
                    session_id,
                    object_id,
                    generation,
                } = source;
                (
                    number,
                    session_id,
                    object_id,
                    generation,
                    event,
                    event_length,
                    arguments,
                    arguments_length,
                )
            })
        })?;
        self.drive(answer)
    }

    /// Whether a macro handles `event` of `source`. It runs nothing.
    ///
    /// # Errors
    ///
    /// When the engine fails. The session has then ended.
    pub fn has_listener(&mut self, source: HostHandle, event: &str) -> Result<bool, MacroError> {
        let number = self.number;
        self.instance()?.restart_clock();
        self.guarded(|instance| {
            let answer = instance.ask(
                "vb_wasm_session_has_listener",
                [event.as_bytes()],
                |[event]| {
                    (
                        number,
                        source.session_id,
                        source.object_id,
                        source.generation,
                        event.address,
                        event.length,
                    )
                },
            )?;
            match answer.status {
                0 => Ok(false),
                1 => Ok(true),
                _ => accepted(answer).map(|_| false),
            }
        })
    }

    /// Whether the session has ended, and runs nothing more.
    #[must_use]
    pub const fn has_ended(&self) -> bool {
        self.instance.is_none()
    }

    /// The engine, or an error when the session has ended.
    fn instance(&mut self) -> Result<&mut Instance, MacroError> {
        self.instance.as_mut().ok_or(MacroError::SessionEnded)
    }

    /// Does `work` with the engine. An error of the engine ends the session.
    fn guarded<T>(
        &mut self,
        work: impl FnOnce(&mut Instance) -> Result<T, MacroError>,
    ) -> Result<T, MacroError> {
        let result = work(self.instance()?);
        if result.is_err() {
            self.abandon();
        }
        result
    }

    /// Ends the session without a word to the engine, whose state is unknown or no longer
    /// needed.
    fn abandon(&mut self) {
        self.instance = None;
        self.live.drain(self.host);
    }

    /// Answers the engine's requests from `answer` on until the run ends.
    fn drive(&mut self, mut answer: Answer) -> Result<Outcome, MacroError> {
        while answer.status == status::NEEDS_HOST {
            answer = self.step(&answer)?;
        }
        self.finish(answer)
    }

    /// Answers the request `answer` of the engine, and takes its next answer.
    fn step(&mut self, answer: &Answer) -> Result<Answer, MacroError> {
        let Message::Request { freed, request } = self.message(&answer.out)? else {
            self.abandon();
            return Err(MacroError::EngineFault("it asked nothing".to_owned()));
        };
        self.live.release(&freed, self.host);
        let reply = self.dispatch(request);
        let message = self.checked(&reply)?;
        let number = self.number;
        let cancelled = self.cancel.is_cancelled();
        self.guarded(|instance| {
            if cancelled {
                // The engine ends the run by itself then, and says what the macro printed.
                instance.finish_after_cancel();
                instance.run::<_, u32>("vb_wasm_session_cancel", number)?;
            }
            instance.ask("vb_wasm_session_step", [&message], |[message]| {
                (number, message.address, message.length)
            })
        })
    }

    /// Reads a message of the engine. A message that does not read ends the session.
    fn message(&mut self, bytes: &[u8]) -> Result<Message, MacroError> {
        self.guarded(|_| decode_message(bytes).map_err(MacroError::Wire))
    }

    /// Gives the request `request` to the host, when the policy allows it.
    fn dispatch(&mut self, request: Request) -> Reply {
        match request {
            Request::GetRoot(name) => self.host.get_root(&name).map(HostValue::Object),
            Request::Invoke(invocation) => {
                self.judge(&invocation)?;
                let Invocation {
                    receiver,
                    member,
                    kind,
                    arguments,
                } = invocation;
                self.host.invoke(receiver, &member, kind, &arguments)
            }
            Request::InvokeNamed(invocation, named) => {
                self.judge(&invocation)?;
                let Invocation {
                    receiver,
                    member,
                    kind,
                    arguments,
                } = invocation;
                self.host
                    .invoke_named(receiver, &member, kind, &arguments, &named)
            }
        }
    }

    /// Refuses `invocation` when its object is none that the engine holds, or when the policy
    /// does not allow what it reaches.
    fn judge(&self, invocation: &Invocation) -> Result<(), HostError> {
        let Invocation {
            receiver,
            member,
            kind,
            ..
        } = invocation;
        if !self.live.holds(*receiver) {
            return Err(HostError::StaleHandle);
        }
        if self
            .policy
            .allows(self.host.effect(*receiver, member, *kind))
        {
            Ok(())
        } else {
            Err(HostError::Denied(format!(
                "the macro policy does not allow {member}"
            )))
        }
    }

    /// The message of `reply`, whose objects the engine then holds. A value that the engine
    /// would not take becomes an error, and the host gets its objects back.
    fn checked(&mut self, reply: &Reply) -> Result<Vec<u8>, MacroError> {
        let mut handles = Vec::new();
        if let Ok(value) = reply {
            value.collect_handles(&mut handles);
        }
        let refusal = if handles.iter().any(|h| h.session_id != self.handles_of) {
            HostError::StaleHandle
        } else {
            match encode_reply(reply) {
                Ok(message) => {
                    self.live.take(&handles);
                    return Ok(message);
                }
                Err(error) => HostError::InvalidArguments(error.to_string()),
            }
        };
        self.live.refuse(&handles, self.host);
        Ok(encode_reply(&Err(refusal))?)
    }

    /// The outcome of the run that ended with `answer`.
    fn finish(&mut self, answer: Answer) -> Result<Outcome, MacroError> {
        let Some(status) = status_of(answer.status) else {
            self.abandon();
            return Err(MacroError::EngineFault(answer.diagnostics));
        };
        let finished = if answer.out.is_empty() {
            None
        } else {
            let Message::Finished(finished) = self.message(&answer.out)? else {
                self.abandon();
                return Err(MacroError::EngineFault("its run has no end".to_owned()));
            };
            Some(finished)
        };
        if let Some(finished) = &finished {
            self.live.release(&finished.freed, self.host);
            if finished.ended {
                self.end();
            }
        }
        Ok(outcome(status, finished, answer.diagnostics))
    }

    /// Closes the session. Dropping it does the same.
    pub fn close(mut self) {
        self.end();
    }

    /// Closes the engine's session, when it still runs, and gives back what it held.
    fn end(&mut self) {
        let number = self.number;
        let Some(mut instance) = self.instance.take() else {
            return;
        };
        instance.restart_clock();
        instance.finish_after_cancel();
        let closed = instance.ask("vb_wasm_session_close_hosted", [], |[]| number);
        if let Ok(answer) = closed
            && let Ok(Message::Closed { freed }) = decode_message(&answer.out)
        {
            self.live.release(&freed, self.host);
        }
        // What the engine did not name, after a fault of it, goes back too.
        self.live.drain(self.host);
    }
}

impl<H: Host + ?Sized> Drop for Session<'_, H> {
    fn drop(&mut self) {
        self.end();
    }
}

/// How a run ended whose last status is `status`; none for a fault of the engine.
const fn status_of(status: u32) -> Option<Status> {
    match status {
        status::OK => Some(Status::Finished),
        status::VBA_ERROR => Some(Status::VbaError),
        status::STOPPED => Some(Status::Stopped),
        status::UNSUPPORTED => Some(Status::Unsupported),
        status::INVALID => Some(Status::Invalid),
        _ => None,
    }
}

/// The outcome of a run with the status `status` and the last message `finished`, if it has one.
fn outcome(status: Status, finished: Option<Finished>, diagnostics: String) -> Outcome {
    let Some(finished) = finished else {
        return Outcome {
            status,
            output: String::new(),
            value: None,
            error: None,
            arguments: Vec::new(),
            diagnostics,
            session_ended: false,
        };
    };
    let error = (!finished.error_code.is_empty()).then_some(RunError {
        code: finished.error_code,
        line: (finished.error_line != 0).then_some(finished.error_line),
        vba_number: (finished.vba_error_number != 0).then_some(finished.vba_error_number),
    });
    Outcome {
        status,
        output: finished.output,
        value: finished
            .value
            .map(|(var_type, text)| ReturnValue { var_type, text }),
        error,
        arguments: finished.arguments,
        diagnostics,
        session_ended: finished.ended,
    }
}
