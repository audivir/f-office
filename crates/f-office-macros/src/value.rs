//! The values that a macro and its host exchange.

/// An object of the host, as the engine names it. The host chooses the numbers; two handles are
/// the same object, as `Is` compares them, when all three are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HostHandle {
    /// The session that the handle belongs to.
    pub session_id: u64,
    /// The object.
    pub object_id: u32,
    /// The use of the object's number, so that a number can name another object later.
    pub generation: u32,
}

/// A value of VBA, as an argument or a result of a request to the host.
#[derive(Clone, Debug, PartialEq)]
pub enum HostValue {
    /// `Empty`.
    Empty,
    /// `Null`.
    Null,
    /// A `Boolean`.
    Bool(bool),
    /// A `Byte`.
    Byte(u8),
    /// An `Integer`.
    Integer(i16),
    /// A `Long`.
    Long(i32),
    /// A `Currency`, in ten-thousandths.
    Currency(i64),
    /// A `Date`, in days from 30 December 1899.
    Date(f64),
    /// A `Double`.
    Double(f64),
    /// A `String`.
    Text(String),
    /// An object of the host.
    Object(HostHandle),
    /// An array, such as the items that `For Each` goes through.
    Array(Vec<Self>),
    /// `Nothing`.
    Nothing,
    /// An optional argument that the macro left out.
    Missing,
}

impl HostValue {
    /// Adds each object of the value to `handles`, in order.
    pub(crate) fn collect_handles(&self, handles: &mut Vec<HostHandle>) {
        match self {
            Self::Object(handle) => handles.push(*handle),
            Self::Array(items) => {
                for item in items {
                    item.collect_handles(handles);
                }
            }
            _ => {}
        }
    }
}

/// How a macro uses a member of an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InvokeKind {
    /// It calls a method.
    Method,
    /// It reads a property.
    PropertyGet,
    /// It writes a property with `Let`.
    PropertyLet,
    /// It writes a property with `Set`.
    PropertySet,
}

/// An argument that a macro gives by name, such as `MatchCase:=True`.
#[derive(Clone, Debug, PartialEq)]
pub struct NamedArgument {
    /// The name.
    pub name: String,
    /// The value.
    pub value: HostValue,
}

/// Why the host did not do what a macro asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    /// The host does not allow it. The macro ends, and `On Error` does not see it.
    Denied(String),
    /// The object is gone. The macro ends.
    StaleHandle,
    /// The host has no root object of this name. The macro ends.
    UnknownRoot(String),
    /// The object has no member of this name in the host. The macro ends.
    UnknownMember(String),
    /// The host does not take these arguments. The macro ends.
    InvalidArguments(String),
    /// A VBA runtime error, which `On Error` handles.
    Vba {
        /// The error's number, `Err.Number`.
        number: i32,
        /// The error's text, `Err.Description`.
        message: String,
    },
}
