//! Error types returned when reading or converting a legacy Word `.doc` binary.

use std::fmt;

/// Why a legacy Word `.doc` file could not be read or converted to `.docx`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The input does not begin with the OLE2 Compound File Binary signature (`[MS-CFB]`).
    NotCompoundFile,
    /// The input is a valid OLE2 compound file, but it does not contain a `WordDocument` stream
    /// (for example, an Excel `.xls` or `PowerPoint` `.ppt` file).
    NotWordDocument,
    /// The document is password-encrypted (`fEncrypted` in `[MS-DOC]` FIB or OLE2 `EncryptedPackage`).
    Encrypted,
    /// The binary uses a pre-Word-97 file format version (`nFib < 0x00C1`).
    UnsupportedVersion {
        /// The `nFib` version field read from the File Information Block.
        n_fib: u16,
    },
    /// A required OLE2 stream (such as `0Table` or `1Table`) is absent.
    MissingStream(&'static str),
    /// The OLE2 container or `[MS-DOC]` structures are truncated, cyclic, or malformed.
    Corrupt(&'static str),
    /// The output `.docx` ZIP package could not be written.
    Zip(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotCompoundFile => f.write_str("input is not an OLE2 compound file"),
            Self::NotWordDocument => {
                f.write_str("OLE2 compound file does not contain a WordDocument stream")
            }
            Self::Encrypted => f.write_str("encrypted Word binary documents are not supported"),
            Self::UnsupportedVersion { n_fib } => write!(
                f,
                "unsupported pre-Word-97 document format (nFib 0x{n_fib:04X}; Word 97+ requires >= 0x00C1)"
            ),
            Self::MissingStream(name) => write!(f, "missing required Word stream '{name}'"),
            Self::Corrupt(detail) => write!(f, "malformed Word binary structure: {detail}"),
            Self::Zip(detail) => write!(f, "failed to write output DOCX archive: {detail}"),
        }
    }
}

impl std::error::Error for Error {}
