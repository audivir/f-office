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
    /// A `Single`, such as the size of a font in Word.
    Single(f32),
    /// A `Double`.
    Double(f64),
    /// A `String`.
    Text(String),
    /// An object of the host.
    Object(HostHandle),
    /// An array, such as the items that `For Each` goes through.
    Array(Vec<Self>),
    /// An array of rows and columns, such as the values of a range of cells.
    Array2D(Array2D),
    /// An error value, such as `CVErr` gives, by its number.
    Error(i32),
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
            Self::Array(items) | Self::Array2D(Array2D { items, .. }) => {
                for item in items {
                    item.collect_handles(handles);
                }
            }
            _ => {}
        }
    }
}

/// An array of rows and columns, each counted from a lower bound of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Array2D {
    rows: u32,
    columns: u32,
    lower_row: i32,
    lower_column: i32,
    /// The values, row by row.
    items: Vec<HostValue>,
}

impl Array2D {
    /// The array of `rows` and `columns` whose first row and column have the numbers `lower`,
    /// with the values `items` row by row. None when it has no row or no column, when the number
    /// of the values is another, or when a bound is no `Long`.
    #[must_use]
    pub fn new(rows: u32, columns: u32, lower: (i32, i32), items: Vec<HostValue>) -> Option<Self> {
        let (lower_row, lower_column) = lower;
        let has_bounds = |lower: i32, count: u32| {
            count
                .checked_sub(1)
                .is_some_and(|last| lower.checked_add_unsigned(last).is_some())
        };
        let fits = has_bounds(lower_row, rows)
            && has_bounds(lower_column, columns)
            && u64::from(rows) * u64::from(columns) == u64::try_from(items.len()).ok()?;
        fits.then_some(Self {
            rows,
            columns,
            lower_row,
            lower_column,
            items,
        })
    }

    /// The number of rows.
    #[must_use]
    pub const fn rows(&self) -> u32 {
        self.rows
    }

    /// The number of columns.
    #[must_use]
    pub const fn columns(&self) -> u32 {
        self.columns
    }

    /// The numbers of the first row and of the first column.
    #[must_use]
    pub const fn lower(&self) -> (i32, i32) {
        (self.lower_row, self.lower_column)
    }

    /// The values, row by row.
    #[must_use]
    pub fn items(&self) -> &[HostValue] {
        &self.items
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
