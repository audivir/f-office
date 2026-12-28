//! The messages between a macro and its host, version 1 of their binary form: little-endian
//! numbers, texts with their length, and values with a tag. A front end that runs the engine by
//! itself, such as a browser's worker, uses the same messages.

mod read;
#[cfg(test)]
mod tests;
mod write;

use std::fmt;

use crate::value::{HostError, HostHandle, HostValue, InvokeKind, NamedArgument};

pub use read::decode_message;
pub use write::{encode_arguments, encode_reply};

/// The version of the form, the first byte of each message.
const VERSION: u8 = 1;

/// The arrays that lie in one another in a value.
pub const MAX_DEPTH: usize = 16;

/// The items of one array.
pub const MAX_ARRAY_ITEMS: usize = 65_536;

/// The values of one message of the host, with each array and each of its items.
pub const MAX_VALUES: usize = 131_072;

/// The arguments of an event.
pub const MAX_ARGUMENTS: usize = 64;

/// The bytes of one text.
pub const MAX_TEXT_BYTES: usize = 32 << 20;

/// What the host answers to a request.
pub type Reply = Result<HostValue, HostError>;

/// A message of the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The macro waits for an answer of the host.
    Request {
        /// The objects that the engine holds no longer.
        freed: Vec<HostHandle>,
        /// What it asks.
        request: Request,
    },
    /// The run has ended.
    Finished(Finished),
    /// The session is closed.
    Closed {
        /// The objects that the engine held until now.
        freed: Vec<HostHandle>,
    },
}

/// A request of a macro to the host.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// The root object of this name.
    GetRoot(String),
    /// The use of a member.
    Invoke(Invocation),
    /// The use of a member with arguments by name.
    InvokeNamed(Invocation, Vec<NamedArgument>),
}

/// The use of a member of an object.
#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    /// The object.
    pub receiver: HostHandle,
    /// The name of the member.
    pub member: String,
    /// How the macro uses it.
    pub kind: InvokeKind,
    /// The arguments by position.
    pub arguments: Vec<HostValue>,
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    /// Whether the session ended with it.
    pub ended: bool,
    /// The value that the procedure returned: its `VarType` and its text.
    pub value: Option<(i32, String)>,
    /// The line of the error; 0 without one.
    pub error_line: u32,
    /// The number of the VBA error; 0 without one.
    pub vba_error_number: i32,
    /// What the run printed.
    pub output: String,
    /// The engine's code of the error, such as `VB4001`; empty without one.
    pub error_code: String,
    /// The objects that the engine holds no longer.
    pub freed: Vec<HostHandle>,
    /// The arguments of the event after the run, which a handler can change.
    pub arguments: Vec<HostValue>,
}

/// Why bytes are no message, or a value has no message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WireError {
    /// The message ends before its last field.
    Truncated,
    /// Bytes follow the message.
    TrailingBytes,
    /// The message has another version.
    Version(u8),
    /// A tag, a kind or a switch has a value that the form does not know.
    UnknownTag(u8),
    /// A text is not UTF-8.
    TextNotUtf8,
    /// Arrays lie deeper than [`MAX_DEPTH`].
    TooDeep,
    /// An array, a text, a list of arguments or all values together are more than their limit.
    TooLong,
    /// An array of rows and columns has no row, no column or a bound that is no `Long`.
    Dimensions,
    /// The engine names open files, which a session of this crate never has.
    OpenFiles,
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("it ends too early"),
            Self::TrailingBytes => f.write_str("bytes follow its end"),
            Self::Version(version) => write!(f, "it has version {version}, not {VERSION}"),
            Self::UnknownTag(tag) => write!(f, "it holds the unknown tag {tag}"),
            Self::TextNotUtf8 => f.write_str("a text of it is not UTF-8"),
            Self::TooDeep => f.write_str("its arrays lie too deep"),
            Self::TooLong => f.write_str("a list or a text of it is too long"),
            Self::Dimensions => f.write_str("an array of it has wrong bounds"),
            Self::OpenFiles => f.write_str("it names open files"),
        }
    }
}

impl std::error::Error for WireError {}

/// The tags of the values.
mod tag {
    pub(super) const EMPTY: u8 = 0x00;
    pub(super) const NULL: u8 = 0x01;
    pub(super) const BOOL: u8 = 0x02;
    pub(super) const BYTE: u8 = 0x03;
    pub(super) const INTEGER: u8 = 0x04;
    pub(super) const LONG: u8 = 0x05;
    pub(super) const CURRENCY: u8 = 0x06;
    pub(super) const DATE: u8 = 0x07;
    pub(super) const DOUBLE: u8 = 0x08;
    pub(super) const TEXT: u8 = 0x09;
    pub(super) const OBJECT: u8 = 0x0a;
    pub(super) const ARRAY: u8 = 0x0b;
    pub(super) const NOTHING: u8 = 0x0c;
    pub(super) const MISSING: u8 = 0x0d;
    pub(super) const ARRAY_2D: u8 = 0x0e;
    pub(super) const ERROR: u8 = 0x0f;
    pub(super) const SINGLE: u8 = 0x10;
}
