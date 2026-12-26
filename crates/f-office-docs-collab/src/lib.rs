//! The shared document of F-Office Docs (**Shared document**): one CRDT, on Loro, that every
//! copy of a document edits, in the editor in a browser or on the desktop, in an agent's tools
//! and in the room on the server, so that every copy shows the same document once it has seen
//! the same updates, in whatever order they came.

mod bridge;
mod content;
mod delta;
mod diff;
mod doc;
mod engine;
mod error;
mod host;
mod store;
mod table;
#[cfg(test)]
mod tests;

pub use delta::CollabDelta;
pub use doc::{AgentBatch, BatchId, CollabChange, CollabDoc};
pub use error::CollabError;
pub use host::CollabHost;
