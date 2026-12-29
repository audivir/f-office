//! The macros of an Office file, for any format: [`Engine::inspect_office`] says what a file's
//! macros are without running one, and a [`Session`] runs a macro against the object model that
//! a [`Host`] gives.
//!
//! The macro engine is Visual Blood, one WebAssembly module that asks its caller for nothing by
//! itself: it has no import, so it reaches no file, no network and no clock. When a macro uses an
//! object, the engine pauses and the session gives the request to the host. The caller loads the
//! module's bytes and [`Engine::load`] takes them only when their checksum is
//! [`ENGINE_SHA256`]; the crate reads no file.
//!
//! A [`Policy`] decides what a macro may ask of the host, and [`Limits`] bound its time, its
//! memory and its requests. The session gives back every object that the engine held, however
//! the macro ended.

mod engine;
mod error;
mod handles;
mod host;
mod inspection;
mod instance;
mod limits;
mod policy;
mod session;
#[cfg(test)]
mod tests;
mod value;
pub mod wire;

pub use engine::{ENGINE_COMMIT, ENGINE_INTERFACE, ENGINE_SHA256, Engine, TypeLibraries};
pub use error::MacroError;
pub use handles::HandleTable;
pub use host::Host;
pub use inspection::{Capability, Handler, Inspection, Macro, Module, ProgramInfo};
pub use limits::{CancelToken, Limits, MAX_INPUT_BYTES};
pub use policy::{Effect, Policy};
pub use session::{Outcome, ReturnValue, RunError, Session, SessionOptions, Status};
pub use value::{Array2D, HostError, HostHandle, HostValue, InvokeKind, NamedArgument};
