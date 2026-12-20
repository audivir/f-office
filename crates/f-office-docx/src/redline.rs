//! The planner of a redline: the comparison of two DOCX revisions, an original and a revised
//! document, story by story, as trees of blocks, paragraphs and words, with the differences
//! written into the original as tracked changes. `f_office::redline` runs it: it accepts the
//! tracked changes of both documents through the edit list with the operations of
//! [`acceptances`], takes their comment anchors out ([`CommentAnchors::take`]), compares them
//! ([`compare()`]), applies the track's settings to the redline, and puts the comments back
//! ([`with_comments`]).
//!
//! The comparison reads each story of both packages (the body, the headers and footers, the
//! footnotes and endnotes, and the text boxes inside them) as blocks: paragraphs and tables of
//! rows and cells. It aligns the blocks of each pair of stories, pairs the changed paragraphs
//! and rows that are alike, and compares each paired paragraph word by word, so that a change
//! marks whole words. The marks go into the original's own markup through the editing engine's
//! writers of tracked changes, with IDs from the next numbers of both packages: a deleted run
//! keeps its properties, an inserted run is copied from the revised document with the
//! relationships, bookmarks, pictures and notes that it names, and a change of properties keeps
//! a record of the original's. Every pass reads the text of a story as the layout reads it.
//!
//! Because the original is the base package, every part that no change touches (styles,
//! theme, numbering, images and relationships) survives byte-for-byte.

use std::collections::HashSet;
use std::sync::Arc;

use f_office_opc::{Package, WriteError};
use f_office_xml::{Document as XmlDoc, NodeId, XmlPart};

use crate::ns::STRICT_ALIASES;
use crate::patch::{EditLimits, PatchFault, TrackChanges};

mod accept;
mod align;
mod carry;
mod comments;
mod compare;
mod controls;
mod fields;
mod import;
mod inline;
mod marked;
mod markup;
mod package;
mod paragraph;
mod runs;
mod stage;
mod story;
mod text;
mod write;

pub use accept::acceptances;
pub use comments::{CommentAnchors, with_comments};

/// What the tests of a frontend of the redline read of the planner: the namespaces of the
/// attributes that name a relationship, the Strict namespaces that the planner reads as their
/// Transitional ones, and the children of properties as the comparison compares them.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    pub use super::import::RELATIONSHIP_ATTRIBUTES;
    pub use super::story::canonical;
    pub use crate::ns::STRICT_ALIASES;
}

/// Why a pass of a redline could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RedlineFault {
    /// A package does not open, or a part of it does not read.
    Package(f_office_opc::Error),
    /// A part does not read as XML, or a change of it cannot be made.
    Patch(PatchFault),
    /// The package writer could not write the new package.
    Write(WriteError),
}

impl std::fmt::Display for RedlineFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Package(_) => f.write_str("a package of the redline does not open"),
            Self::Patch(fault) => fault.fmt(f),
            Self::Write(_) => f.write_str("the redline could not be written"),
        }
    }
}

impl std::error::Error for RedlineFault {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Package(error) => Some(error),
            Self::Patch(fault) => fault.source(),
            Self::Write(error) => Some(error),
        }
    }
}

/// What the comparison of an original with a revised document gives.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Compared {
    /// The redline: the original that the comparison read with the changes as tracked
    /// changes, each hyperlink that a change touches written as a HYPERLINK field; none when
    /// the stories of the two documents are equal.
    pub redline: Option<Vec<u8>>,
    /// The original without its content controls that pair with none of the revised
    /// document's, which the comparison read in place of the original; none when it read the
    /// original.
    pub without_controls: Option<Vec<u8>>,
}

/// The comparison of `original_docx` with `revised_docx`, neither of which holds a tracked
/// change or a comment anchor, with the changes attributed to `track`. When the original holds
/// content controls that pair with none of the revised document's, they come out and the
/// comparison runs again.
///
/// # Errors
///
/// Returns [`RedlineFault`] when either DOCX cannot be opened or read within `limits`, or
/// when the changes cannot be written.
pub fn compare(
    original_docx: &[u8],
    revised_docx: &[u8],
    track: &TrackChanges,
    limits: &EditLimits,
) -> Result<Compared, RedlineFault> {
    let mut without_controls: Option<Vec<u8>> = None;
    loop {
        let original = without_controls.as_deref().unwrap_or(original_docx);
        match compare_once(original, revised_docx, track, limits)? {
            package::Outcome::Edited(docx) => {
                let redline = fields::with_touched_hyperlinks_as_fields(docx, limits)?;
                return Ok(Compared {
                    redline: Some(redline),
                    without_controls,
                });
            }
            package::Outcome::WithoutControls(docx) => without_controls = Some(docx),
            package::Outcome::Unchanged => {
                return Ok(Compared {
                    redline: None,
                    without_controls,
                });
            }
        }
    }
}

/// One comparison of `original_docx` with `revised_docx`.
fn compare_once(
    original_docx: &[u8],
    revised_docx: &[u8],
    track: &TrackChanges,
    limits: &EditLimits,
) -> Result<package::Outcome, RedlineFault> {
    let original = Package::open(original_docx, &limits.package).map_err(package_error)?;
    let revised = Package::open(revised_docx, &limits.package).map_err(package_error)?;
    let original_main = original.main_document().map_err(package_error)?;
    let revised_main = revised.main_document().map_err(package_error)?;
    let packages = import::Packages {
        original_docx,
        original: &original,
        original_main: &original_main,
        revised: &revised,
        revised_main: &revised_main,
    };
    package::compare(&packages, track, limits)
}

fn package_error(err: f_office_opc::Error) -> RedlineFault {
    RedlineFault::Package(err)
}

/// The fault of an XML part that does not read, or of an edit that cannot be made in it.
fn part_error(err: f_office_xml::Error) -> RedlineFault {
    RedlineFault::Patch(PatchFault::PartNotXml(err))
}

/// The XML part `bytes` read for editing within `limits`, each Strict namespace read as its
/// Transitional one; none for a missing part and for a part that is not in UTF-8, whose nodes
/// have no places in its bytes for a pass to write at, so that the pass leaves it as it is.
///
/// # Errors
///
/// Returns [`RedlineFault`] when the part does not read as XML within `limits`.
fn editable(
    bytes: Option<&[u8]>,
    limits: &f_office_xml::Limits,
) -> Result<Option<XmlPart>, RedlineFault> {
    let Some(bytes) = bytes.filter(|bytes| std::str::from_utf8(bytes).is_ok()) else {
        return Ok(None);
    };
    match XmlPart::parse(Arc::from(bytes), limits, STRICT_ALIASES) {
        Ok(part) => Ok(Some(part)),
        Err(f_office_xml::Error::NotUtf8(_)) => Ok(None),
        Err(error) => Err(part_error(error)),
    }
}

/// The prefixes that the element `root` and the elements and attributes inside it name.
fn collect_used_prefixes(doc: &XmlDoc, root: NodeId) -> HashSet<String> {
    let mut used = HashSet::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if let Some(elem) = doc.element(node) {
            if let Some(pfx) = elem.name.prefix {
                used.insert(pfx.to_owned());
            }
            for attr in elem.attributes {
                if let Some(pfx) = attr.name.prefix
                    && pfx != "xml"
                {
                    used.insert(pfx.to_owned());
                }
            }
        }
        stack.extend(doc.child_elements(node));
    }
    used
}
