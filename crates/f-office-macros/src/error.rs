//! Why the engine gave no answer.

use std::fmt;

use crate::wire::WireError;

/// Why an inspection or a session gave no result. A macro that ends with an error of its own is
/// an [`crate::Outcome`], not one of these.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MacroError {
    /// The bytes are not the engine that this crate is made for: their checksum differs.
    EngineChecksum {
        /// The checksum of the bytes, SHA-256 in hexadecimal digits.
        found: String,
    },
    /// The engine's module does not load, or it lacks a function.
    EngineModule(String),
    /// The engine speaks another version of the interface.
    EngineInterface {
        /// The version that the engine names.
        found: u32,
    },
    /// The input has more bytes than [`crate::MAX_INPUT_BYTES`].
    InputTooLarge {
        /// The bytes of the input.
        bytes: usize,
    },
    /// The file holds no macro project.
    NoMacros,
    /// The engine does not take the input, such as a damaged file.
    Refused {
        /// The engine's own lines about it.
        diagnostics: String,
    },
    /// The policy lets no macro run.
    Disabled,
    /// The [`crate::CancelToken`] stopped the engine while it computed.
    Cancelled,
    /// The engine computed for longer than [`crate::Limits::engine_time`].
    TimeExceeded,
    /// The engine stopped with a fault of its own, such as no more memory.
    EngineFault(String),
    /// A message of the engine or to it does not have the form of the interface.
    Wire(WireError),
    /// The session has ended, and runs nothing more.
    SessionEnded,
}

impl fmt::Display for MacroError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EngineChecksum { found } => write!(
                f,
                "the macro engine has the checksum {found}, and {} is needed",
                crate::ENGINE_SHA256
            ),
            Self::EngineModule(reason) => write!(f, "the macro engine does not load: {reason}"),
            Self::EngineInterface { found } => write!(
                f,
                "the macro engine has interface {found}, and {} is needed",
                crate::ENGINE_INTERFACE
            ),
            Self::InputTooLarge { bytes } => write!(
                f,
                "the file has {bytes} bytes, more than the {} that the macro engine takes",
                crate::MAX_INPUT_BYTES
            ),
            Self::NoMacros => f.write_str("the file holds no macros"),
            Self::Refused { diagnostics } => {
                write!(f, "the macro engine cannot read the file: {diagnostics}")
            }
            Self::Disabled => f.write_str("the policy lets no macro run"),
            Self::Cancelled => f.write_str("the run was cancelled"),
            Self::TimeExceeded => f.write_str("the macro engine ran for longer than its limit"),
            Self::EngineFault(reason) => write!(f, "the macro engine stopped: {reason}"),
            Self::Wire(error) => write!(f, "a message of the macro engine is wrong: {error}"),
            Self::SessionEnded => f.write_str("the macro session has ended"),
        }
    }
}

impl std::error::Error for MacroError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Wire(error) => Some(error),
            _ => None,
        }
    }
}

impl From<WireError> for MacroError {
    fn from(error: WireError) -> Self {
        Self::Wire(error)
    }
}
