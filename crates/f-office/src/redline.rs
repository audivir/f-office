//! Deterministic DOCX-to-DOCX redline generation (`f_office::redline`): compares two DOCX
//! revisions (`original_docx`, `revised_docx`) story by story, as trees of blocks, paragraphs
//! and words, and writes the differences into `original_docx` as tracked changes attributed to
//! a [`TrackChanges`].
//!
//! The comparison reads each story of both packages (the body, the headers and footers, the
//! footnotes and endnotes, and the text boxes inside them) as blocks: paragraphs and tables of
//! rows and cells. It aligns the blocks of each pair of stories, pairs the changed paragraphs
//! and rows that are alike, and compares each paired paragraph word by word, so that a change
//! marks whole words. The marks go into the original's own markup: a deleted run keeps its
//! properties, an inserted run is copied from the revised document with the relationships,
//! bookmarks, pictures and notes that it names, and a change of properties keeps a record of
//! the original's.
//!
//! Because `original_docx` is the base package, every part that no change touches (styles,
//! theme, numbering, images and relationships) survives byte-for-byte.

use std::collections::HashSet;
use std::sync::Arc;

use f_office_docx::package_check::PackageCheck;
use f_office_opc::Package;
use f_office_xml::{Document as XmlDoc, NodeId, XmlPart};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W_STRICT_NS: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const M_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const M_STRICT_NS: &str = "http://purl.oclc.org/ooxml/officeDocument/math";
const XML_ALIASES: &[(&str, &str)] = &[(W_STRICT_NS, W_NS), (M_STRICT_NS, M_NS)];

use crate::edit::{
    EditError, EditFault, EditLimits, EditOptions, Edited, PatchFault, TrackChanges, apply,
};
use crate::{Target, Warned, Warnings};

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
mod write;

/// Generates a deterministic redlined DOCX transforming `original_docx` into `revised_docx`
/// using OOXML tracked changes attributed to `track`.
///
/// Like a comparison of two documents in Word, it reads each document as if every tracked
/// change in it were accepted and compares every story of the two word by word: the body, the
/// headers and footers of each section and slot, the footnotes and endnotes, and the text
/// boxes. It marks a paragraph that moves as moved when `track` has a date, records the changes
/// of run, paragraph, table and section properties, writes each hyperlink that one of its
/// changes touches as a HYPERLINK field, with the change marks in the field's result or around
/// the whole field, holds the comments of both documents, each on its own text, and holds none
/// of the original's content controls that pair with no content control of the revised
/// document.
///
/// The returned package satisfies:
/// - Accepting all revisions reproduces the structure and text of every story of
///   `revised_docx`, with its own tracked changes accepted.
/// - Rejecting all revisions restores those of `original_docx`, with its own tracked changes
///   accepted.
/// - Documents whose stories are equal give zero revisions and return `original_docx` with its
///   own tracked changes accepted, unchanged when it has none, with the comments of
///   `revised_docx` added when it has some, and without its content controls that pair with
///   none of `revised_docx`.
///
/// # Errors
///
/// Returns [`EditError`] when either DOCX cannot be opened, when `track` is invalid, or when
/// applying the compiled tracked operations exceeds `limits` or fails validation.
pub fn redline(
    original_docx: &[u8],
    revised_docx: &[u8],
    track: &TrackChanges,
    limits: EditLimits,
) -> Result<Warned<Edited>, EditError> {
    let original = accept::with_changes_accepted(original_docx, &limits)?;
    let revised = accept::with_changes_accepted(revised_docx, &limits)?;
    let original_comments = comments::take(&original, &limits)?;
    let revised_comments = comments::take(&revised, &limits)?;
    let revised_docx = &*revised_comments.docx;
    let mut without_controls: Option<Vec<u8>> = None;
    let edited = loop {
        let original_docx = without_controls
            .as_deref()
            .unwrap_or(&original_comments.docx);
        match compare(original_docx, revised_docx, track, &limits)? {
            Compared::Edited(edited) => break edited,
            Compared::WithoutControls(docx) => without_controls = Some(docx),
            Compared::Unchanged => {
                let unchanged = if revised_comments.has_anchors() || without_controls.is_some() {
                    original_docx
                } else {
                    &original
                };
                break Warned::new(
                    Edited {
                        docx: unchanged.to_vec(),
                        expected: None,
                    },
                    Warnings::new(),
                );
            }
        }
    };
    comments::with_comments(edited, &original_comments, &revised_comments, &limits)
}

/// What a comparison of an original with a revised document gives.
enum Compared {
    /// The redline.
    Edited(Warned<Edited>),
    /// The original without its content controls that pair with none of the revised document,
    /// to compare again.
    WithoutControls(Vec<u8>),
    /// No change: the redline is the original.
    Unchanged,
}

/// The comparison of `original_docx` with `revised_docx`, neither of which holds a tracked
/// change or a comment anchor.
///
/// # Errors
///
/// Returns [`EditError`] when either DOCX cannot be opened, when `track` is invalid, when the
/// changes cannot be written, or when the redline holds a package error that the original
/// does not.
fn compare(
    original_docx: &[u8],
    revised_docx: &[u8],
    track: &TrackChanges,
    limits: &EditLimits,
) -> Result<Compared, EditError> {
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
    let docx = match package::compare(&packages, track, limits)? {
        package::Outcome::Edited(docx) => docx,
        package::Outcome::WithoutControls(docx) => return Ok(Compared::WithoutControls(docx)),
        package::Outcome::Unchanged => return Ok(Compared::Unchanged),
    };
    let docx = fields::with_touched_hyperlinks_as_fields(docx, limits)?;
    let mut options = EditOptions::with_limits(*limits);
    options.track_changes = Some(track.clone());
    let edited = apply(&docx, &[], &[], Target::default(), &options)?;
    let check = PackageCheck::of(Target::default()).map_err(|error| EditError {
        edit: None,
        fault: EditFault::Configuration(error),
    })?;
    let added =
        crate::edit::added_errors(check, (original_docx, &edited.value.docx), &limits.package)?;
    if !added.is_empty() {
        return Err(EditError {
            edit: None,
            fault: EditFault::AddsErrors(added),
        });
    }
    Ok(Compared::Edited(Warned::new(
        Edited {
            docx: edited.value.docx,
            expected: None,
        },
        edited.warnings,
    )))
}

fn package_error(err: f_office_opc::Error) -> EditError {
    EditError {
        edit: None,
        fault: EditFault::Package(err),
    }
}

/// The fault of an XML part that does not read, or of an edit that cannot be made in it.
fn part_error(err: f_office_xml::Error) -> EditError {
    EditError {
        edit: None,
        fault: EditFault::Patch(PatchFault::PartNotXml(err)),
    }
}

/// The XML part `bytes` read for editing within `limits`, each Strict namespace read as its
/// Transitional one; none for a missing part and for a part that is not in UTF-8, whose nodes
/// have no places in its bytes for a pass to write at, so that the pass leaves it as it is.
///
/// # Errors
///
/// Returns [`EditError`] when the part does not read as XML within `limits`.
fn editable(
    bytes: Option<&[u8]>,
    limits: &f_office_xml::Limits,
) -> Result<Option<XmlPart>, EditError> {
    let Some(bytes) = bytes.filter(|bytes| std::str::from_utf8(bytes).is_ok()) else {
        return Ok(None);
    };
    match XmlPart::parse(Arc::from(bytes), limits, XML_ALIASES) {
        Ok(part) => Ok(Some(part)),
        Err(f_office_xml::Error::NotUtf8(_)) => Ok(None),
        Err(error) => Err(part_error(error)),
    }
}

fn docx_as_edit_error(err: f_office_docx::Error) -> EditError {
    let fault = match err {
        f_office_docx::Error::Package(e) => EditFault::Package(e),
        f_office_docx::Error::Configuration(e) => EditFault::Configuration(e),
        other => EditFault::Patch(PatchFault::MainPart(other.to_string())),
    };
    EditError { edit: None, fault }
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

#[cfg(test)]
mod tests;
