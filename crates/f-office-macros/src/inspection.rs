//! What the macros of a file are, as the engine's inspection says.

use serde::{Deserialize, Serialize};

/// The form of the report that this crate reads.
pub(crate) const SCHEMA_VERSION: u32 = 1;

/// The macros of a file. The engine compiled them to know them and ran none.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Inspection {
    /// The form of the report.
    pub schema_version: u32,
    /// Whether the author locked the source with a password. No module then has its source.
    pub view_locked: bool,
    /// The Windows code page of the source.
    pub code_page: u32,
    /// The name of the project.
    pub project_name: String,
    /// The type libraries that the project names.
    pub references: Vec<String>,
    /// The modules, in the order of the project.
    pub modules: Vec<Module>,
    /// What the modules hold together; none when they do not compile.
    pub program_info: Option<ProgramInfo>,
    /// Why the modules do not compile, the engine's lines.
    pub compile_diagnostics: Vec<String>,
    /// Other remarks of the engine.
    pub notes: Vec<String>,
}

/// One module of a project.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Module {
    /// The name.
    pub name: String,
    /// The kind: `standard`, `class`, `document` or `form`.
    pub kind: String,
    /// The class of the object that a document module stands for, such as `Word.Document`.
    pub host_type: Option<String>,
    /// The controls on it.
    pub controls: Vec<String>,
    /// The source; none when the project is view-locked.
    pub source: Option<String>,
}

/// What the modules of a project hold together.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct ProgramInfo {
    /// The places where the source asks for the computer, such as a file or a process. The
    /// engine refuses each when it runs.
    pub capabilities: Vec<Capability>,
    /// The procedures that an event starts.
    pub handlers: Vec<Handler>,
    /// The public procedures.
    pub macros: Vec<Macro>,
}

/// A place where the source asks for the computer.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Capability {
    /// What it asks for, such as `FileSystem`.
    pub kind: String,
    /// The module.
    pub module: String,
    /// The line of the module, from 1.
    pub line: u32,
    /// The statement, such as `Open`.
    pub detail: String,
}

/// A procedure that an event starts.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Handler {
    /// The module.
    pub module: String,
    /// Where the event comes from, such as `Word.Document`.
    pub source: String,
    /// The event, such as `Open`.
    pub event: String,
    /// The procedure, such as `Document_Open`.
    pub proc_name: String,
}

/// A public procedure.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[non_exhaustive]
pub struct Macro {
    /// The module.
    pub module: String,
    /// The name.
    pub name: String,
    /// The number of its parameters.
    pub arity: u32,
    /// Whether it is a `Function`, which returns a value.
    pub is_function: bool,
}

impl Macro {
    /// Whether a person can start it by itself, as Word's list of macros offers it: a `Sub`
    /// without parameters.
    #[must_use]
    pub const fn starts_alone(&self) -> bool {
        self.arity == 0 && !self.is_function
    }
}
