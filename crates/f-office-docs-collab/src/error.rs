//! Why the shared document refused or failed an operation.

use std::fmt;

use f_office::transaction::Refusal;
use f_office_docs::editor::EditRefusal;

/// Why the shared document refused or failed an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CollabError {
    /// The CRDT refused an operation or an update, with its message.
    Crdt(String),
    /// The edit engine refused an edit, or its host could not make the new version.
    Engine(EditRefusal),
    /// The file could not be read or written, with the reader's or the writer's message.
    File(String),
    /// The bytes are no update, snapshot, version or position of a shared document.
    Malformed,
    /// The shared document holds a form that this version does not read.
    Schema(i64),
    /// The source tracks its changes, or the person's own edits are to be tracked, as in
    /// Suggesting mode, which the shared document does not take yet.
    TrackedChanges,
    /// A commit changed what the shared document does not hold, such as a part other than the
    /// main part and its relationships.
    NotShared,
    /// The edit engine's document differs from the shared document where the bridge found them
    /// the same, so that the copy must read the shared document again.
    Diverged,
}

impl fmt::Display for CollabError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Crdt(message) => write!(f, "the CRDT refused the operation: {message}"),
            Self::Engine(refusal) => write!(f, "the edit engine refused an edit: {refusal}"),
            Self::File(message) => write!(f, "the file could not be read or written: {message}"),
            Self::Malformed => f.write_str("the bytes are no data of a shared document"),
            Self::Schema(version) => {
                write!(
                    f,
                    "the shared document has the form {version}, which this version does not read"
                )
            }
            Self::TrackedChanges => f.write_str("a live room does not take tracked changes yet"),
            Self::NotShared => f.write_str("the change is not one that the shared document holds"),
            Self::Diverged => {
                f.write_str("the edit engine's document differs from the shared document")
            }
        }
    }
}

impl std::error::Error for CollabError {}

impl From<loro::LoroError> for CollabError {
    fn from(error: loro::LoroError) -> Self {
        Self::Crdt(error.to_string())
    }
}

impl From<Refusal> for CollabError {
    fn from(refusal: Refusal) -> Self {
        Self::Engine(EditRefusal::Refused(refusal))
    }
}

impl From<loro::LoroEncodeError> for CollabError {
    fn from(error: loro::LoroEncodeError) -> Self {
        Self::Crdt(error.to_string())
    }
}

impl From<CollabError> for EditRefusal {
    /// The refusal that the editor shows: the engine's own, or the error's message.
    fn from(error: CollabError) -> Self {
        match error {
            CollabError::Engine(refusal) => refusal,
            other => Self::Host(other.to_string()),
        }
    }
}
