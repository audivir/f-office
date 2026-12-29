//! The errors of `foffice`: one kind for each exit code, and a failure that holds the kind and
//! a text that names the fix.

use std::fmt;
use std::path::PathBuf;

use crate::configuration::{self, Layered};
use crate::output::shell_word;

/// The fix of a file that is not a DOCX package, or whose content cannot be laid out.
const NOT_DOCX_FIX: &str = "check that it is a DOCX file that Word saved; foffice reads DOCX only";

/// The fix of a legacy Word binary (`.doc`) conversion error.
const fn doc_fix(error: &f_office::DocError) -> &'static str {
    match error {
        f_office::DocError::Encrypted => {
            "remove its password in Word (File, Info, Protect Document, Encrypt with Password) and save it again; foffice opens no encrypted file"
        }
        f_office::DocError::UnsupportedVersion { .. } => {
            "save it in Word as a Word Document (.docx); foffice supports Word 97-2003 (.doc) and OOXML (.docx)"
        }
        _ => "check that it is a valid Word 97-2003 (.doc) or DOCX file that Word saved",
    }
}

/// The fix of a package that cannot be read, by what it is: a document that is encrypted with a
/// password or a Word 97-2003 document has a fix in Word, and every other file the fix of a file
/// that is not a DOCX package.
const fn package_fix(error: &f_office::PackageError) -> &'static str {
    match error {
        f_office::PackageError::CompoundFile(f_office::CompoundFile::Encrypted) => {
            "remove its password in Word (File, Info, Protect Document, Encrypt with Password) and save it again; foffice opens no encrypted file"
        }
        f_office::PackageError::CompoundFile(f_office::CompoundFile::WordBinary) => {
            "save it in Word as a Word Document (.docx); foffice reads DOCX only"
        }
        _ => NOT_DOCX_FIX,
    }
}

/// The kind of an error of `foffice`, with its exit code and its name. `foffice --help` lists
/// each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// An unknown option or a wrong value of an option, such as a page range, an address or a
    /// key of the configuration.
    Usage,
    /// The input file cannot be read.
    InputUnreadable,
    /// The file is not a DOCX package, or its content cannot be laid out.
    NotDocx,
    /// No font file was found in the font folders.
    NoFonts,
    /// A folder of `--fonts` cannot be read.
    FontFolder,
    /// An output file exists, and `--overwrite` is not given.
    OutputExists,
    /// An output file or folder cannot be written.
    OutputUnwritable,
    /// `--pages` names a page past the last page.
    PageOutOfRange,
    /// `--at` names a block that the body does not have.
    AddressNotFound,
    /// The PDF file or a page image cannot be made.
    Render,
    /// The target's profile or font environment does not read, a fault of `foffice` itself.
    Target,
    /// The edit list is not JSON, or an entry of it is not an edit.
    EditList,
    /// An edit does not fit the file, or the edited file does not open in F-Office.
    EditNotMade,
    /// A call asks for more than a named limit, such as the pages of one call of the MCP
    /// server.
    LimitExceeded,
    /// A path lies outside the folders of `--allow`.
    PathNotAllowed,
    /// A network request, remote service reply, or downloaded release check failed.
    Network,
    /// The macro engine cannot be loaded, it cannot read the macros of the file, or a macro did
    /// not run to its end.
    Macros,
}

impl ErrorKind {
    /// Every kind, in the order of their codes.
    pub const ALL: &'static [Self] = &[
        Self::Usage,
        Self::InputUnreadable,
        Self::NotDocx,
        Self::NoFonts,
        Self::FontFolder,
        Self::OutputExists,
        Self::OutputUnwritable,
        Self::PageOutOfRange,
        Self::AddressNotFound,
        Self::Render,
        Self::Target,
        Self::EditList,
        Self::EditNotMade,
        Self::LimitExceeded,
        Self::PathNotAllowed,
        Self::Network,
        Self::Macros,
    ];

    /// The exit code, from 2: 1 is the answer of `foffice diff` that a page differs
    /// ([`crate::PAGES_DIFFER`]), as diff(1) gives it, and of `foffice check` that a finding is
    /// an error ([`crate::FILE_HAS_ERRORS`]).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Usage => 2,
            Self::InputUnreadable => 3,
            Self::NotDocx => 4,
            Self::NoFonts => 5,
            Self::FontFolder => 6,
            Self::OutputExists => 7,
            Self::OutputUnwritable => 8,
            Self::PageOutOfRange => 9,
            Self::AddressNotFound => 10,
            Self::Render => 11,
            Self::Target => 12,
            Self::EditList => 13,
            Self::EditNotMade => 14,
            Self::LimitExceeded => 15,
            Self::PathNotAllowed => 16,
            Self::Network => 17,
            Self::Macros => 18,
        }
    }

    /// The name that an error line shows, which stays the same across versions.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::InputUnreadable => "input-unreadable",
            Self::NotDocx => "not-docx",
            Self::NoFonts => "no-fonts",
            Self::FontFolder => "font-folder",
            Self::OutputExists => "output-exists",
            Self::OutputUnwritable => "output-unwritable",
            Self::PageOutOfRange => "page-out-of-range",
            Self::AddressNotFound => "address-not-found",
            Self::Render => "render",
            Self::Target => "target",
            Self::EditList => "edit-list",
            Self::EditNotMade => "edit-not-made",
            Self::LimitExceeded => "limit-exceeded",
            Self::PathNotAllowed => "path-not-allowed",
            Self::Network => "network",
            Self::Macros => "macros",
        }
    }
}

/// The front end that a call came through, which spells the options and the commands of a fix
/// in its own way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Front {
    /// The command line: `--overwrite`, `foffice read FILE`.
    CommandLine,
    /// The MCP server: `"overwrite": true`, `read {"file": FILE}`.
    Mcp,
}

/// An option that the fix of a failure names, which each front end spells in its own way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Write over output files that exist.
    Overwrite,
    /// The one output file.
    Out,
    /// The file that a command makes.
    File,
    /// The folder of the output files.
    Outdir,
    /// The pages of a call.
    Pages,
    /// The resolution of images.
    Dpi,
    /// Page images in place of a PDF file.
    ToPng,
    /// The part of one page that a page image shows.
    Region,
}

impl Choice {
    /// The option as the front end `front` spells it.
    const fn spelled(self, front: Front) -> &'static str {
        match (self, front) {
            (Self::Overwrite, Front::CommandLine) => "--overwrite",
            (Self::Overwrite, Front::Mcp) => "\"overwrite\": true",
            (Self::Out, Front::CommandLine) => "--out",
            (Self::Out, Front::Mcp) => "\"out\"",
            (Self::File, Front::CommandLine) => "FILE",
            (Self::File, Front::Mcp) => "\"file\"",
            (Self::Outdir, Front::CommandLine) => "--outdir",
            (Self::Outdir, Front::Mcp) => "\"outdir\"",
            (Self::Pages, Front::CommandLine) => "--pages",
            (Self::Pages, Front::Mcp) => "\"pages\"",
            (Self::Dpi, Front::CommandLine) => "--dpi",
            (Self::Dpi, Front::Mcp) => "\"dpi\"",
            (Self::ToPng, Front::CommandLine) => "--to png",
            (Self::ToPng, Front::Mcp) => "\"to\": \"png\"",
            (Self::Region, Front::CommandLine) => "--region",
            (Self::Region, Front::Mcp) => "\"region\"",
        }
    }
}

/// A piece of the text of a failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    /// Text that every front end writes as it is.
    Text(String),
    /// An option, spelled by the front end.
    Choice(Choice),
    /// The call that lists the blocks of a file, spelled by the front end.
    Read(PathBuf),
}

/// A piece of text.
pub(crate) fn text(text: impl Into<String>) -> Piece {
    Piece::Text(text.into())
}

/// An error of a command: its kind and a text that says what went wrong and names the fix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    /// The kind, which gives the exit code.
    pub(crate) kind: ErrorKind,
    /// What went wrong and the fix, in pieces that each front end spells.
    pieces: Vec<Piece>,
}

impl Failure {
    /// A failure of `kind` with the text `message`, which names no option.
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self::of(kind, vec![text(message)])
    }

    /// A failure of `kind` with the text of `pieces`.
    pub(crate) fn of(kind: ErrorKind, pieces: Vec<Piece>) -> Self {
        Self { kind, pieces }
    }

    /// What went wrong and the fix, as the front end `front` writes it.
    pub(crate) fn message(&self, front: Front) -> String {
        let mut message = String::new();
        for piece in &self.pieces {
            match piece {
                Piece::Text(text) => message.push_str(text),
                Piece::Choice(choice) => message.push_str(choice.spelled(front)),
                Piece::Read(file) => match front {
                    Front::CommandLine => {
                        message.push_str("foffice read ");
                        message.push_str(&shell_word(file));
                    }
                    Front::Mcp => {
                        message.push_str("read ");
                        message.push_str(&serde_json::json!({"file": file}).to_string());
                    }
                },
            }
        }
        message
    }

    /// The failure of a document that does not open with the configuration `layered`: the kind
    /// of `error` and its chain.
    pub(crate) fn of_document(
        file: &std::path::Path,
        error: &f_office::Error,
        layered: &Layered,
    ) -> Self {
        let chain = f_office::error_chain(error);
        let (kind, fix) = match error {
            f_office::Error::Pdf(_) => (ErrorKind::Render, "report the file to F-Office"),
            f_office::Error::Configuration(error) => {
                match configuration::failure_kind(error, layered) {
                    Some(kind) => (
                        kind,
                        "change that value of --config or --set; foffice config prints the configuration",
                    ),
                    None => (ErrorKind::Target, "report this fault of foffice"),
                }
            }
            f_office::Error::Package(error) => (ErrorKind::NotDocx, package_fix(error)),
            f_office::Error::Doc(error) => (ErrorKind::NotDocx, doc_fix(error)),
            _ => (ErrorKind::NotDocx, NOT_DOCX_FIX),
        };
        Self::new(kind, format!("{}: {chain}: {fix}", file.display()))
    }

    /// The failure of a file that is not a DOCX package, for `error`.
    pub(crate) fn of_package(file: &std::path::Path, error: &f_office::Error) -> Self {
        let chain = f_office::error_chain(error);
        let fix = match error {
            f_office::Error::Package(error) => package_fix(error),
            f_office::Error::Doc(error) => doc_fix(error),
            _ => NOT_DOCX_FIX,
        };
        Self::new(
            ErrorKind::NotDocx,
            format!("{}: {chain}: {fix}", file.display()),
        )
    }
}

impl fmt::Display for Failure {
    /// The message as the command line writes it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message(Front::CommandLine))
    }
}
