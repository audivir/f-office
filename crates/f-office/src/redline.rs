//! Deterministic DOCX-to-DOCX redline generation (`f_office::redline`): compares two DOCX
//! revisions (`original_docx`, `revised_docx`) story by story, as trees of blocks, paragraphs
//! and words, and writes the differences into `original_docx` as tracked changes attributed to
//! a [`TrackChanges`].
//!
//! The DOCX crate's planner ([`f_office_docx::redline`]) compares the stories and writes the
//! marks into the original's own markup through the editing engine's writers. This entry runs
//! its passes and the edit lists around them ([`apply`]): it accepts the tracked changes of
//! both documents first, applies the track's settings to the redline, and refuses a redline
//! that adds a package error to the original.
//!
//! Because `original_docx` is the base package, every part that no change touches (styles,
//! theme, numbering, images and relationships) survives byte-for-byte.

use std::borrow::Cow;

use f_office_docx::package_check::PackageCheck;
use f_office_docx::redline::{self as planner, CommentAnchors, RedlineFault};
use f_office_docx::{Options as DocxOptions, PreparedDocx};
use f_office_opc::Package;

use crate::edit::{
    EditError, EditFault, EditLimits, EditOptions, Edited, PatchFault, TrackChanges, apply,
};
use crate::{Target, Warned, Warnings};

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
    let original = with_changes_accepted(original_docx, &limits)?;
    let revised = with_changes_accepted(revised_docx, &limits)?;
    let original_comments = CommentAnchors::take(&original, &limits).map_err(redline_error)?;
    let revised_comments = CommentAnchors::take(&revised, &limits).map_err(redline_error)?;
    let compared = planner::compare(
        original_comments.docx(),
        revised_comments.docx(),
        track,
        &limits,
    )
    .map_err(redline_error)?;
    let compared_original =
        (compared.without_controls.as_deref()).unwrap_or_else(|| original_comments.docx());
    let edited = if let Some(docx) = &compared.redline {
        tracked(compared_original, docx, track, &limits)?
    } else {
        let unchanged = if !revised_comments.is_empty() || compared.without_controls.is_some() {
            compared_original
        } else {
            &original
        };
        Warned::new(
            Edited {
                docx: unchanged.to_vec(),
                expected: None,
            },
            Warnings::new(),
        )
    };
    let commented = planner::with_comments(
        &edited.value.docx,
        &original_comments,
        &revised_comments,
        &limits,
    )
    .map_err(redline_error)?;
    Ok(match commented {
        Some(docx) => Warned::new(
            Edited {
                docx,
                expected: None,
            },
            edited.warnings,
        ),
        None => edited,
    })
}

/// `docx` with every tracked change of its stories accepted, or `docx` itself when none holds
/// one.
///
/// # Errors
///
/// Returns [`EditError`] when the package or a story does not read, or when accepting the
/// changes fails.
fn with_changes_accepted<'a>(
    docx: &'a [u8],
    limits: &EditLimits,
) -> Result<Cow<'a, [u8]>, EditError> {
    let package = Package::open(docx, &limits.package).map_err(package_error)?;
    let operations = planner::acceptances(&package, limits).map_err(redline_error)?;
    if operations.is_empty() {
        return Ok(Cow::Borrowed(docx));
    }
    let blocks = PreparedDocx::open(package, &DocxOptions::default())
        .map_err(docx_error)?
        .text_blocks();
    let options = EditOptions::with_limits(*limits);
    let accepted = apply(docx, &blocks, &operations, Target::default(), &options)?;
    Ok(Cow::Owned(accepted.value.docx))
}

/// The redline `redline` of the original `original_docx` with the track's settings applied
/// through an edit list without operations.
///
/// # Errors
///
/// Returns [`EditError`] when the settings cannot be applied, or when the redline holds a
/// package error that the original does not.
fn tracked(
    original_docx: &[u8],
    redline: &[u8],
    track: &TrackChanges,
    limits: &EditLimits,
) -> Result<Warned<Edited>, EditError> {
    let mut options = EditOptions::with_limits(*limits);
    options.track_changes = Some(track.clone());
    let edited = apply(redline, &[], &[], Target::default(), &options)?;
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
    Ok(Warned::new(
        Edited {
            docx: edited.value.docx,
            expected: None,
        },
        edited.warnings,
    ))
}

/// The fault of a pass of the planner as a fault of the whole list.
fn redline_error(fault: RedlineFault) -> EditError {
    let fault = match fault {
        RedlineFault::Package(error) => EditFault::Package(error),
        RedlineFault::Patch(fault) => EditFault::Patch(fault),
        RedlineFault::Write(error) => EditFault::Write(error),
        other => EditFault::Patch(PatchFault::MainPart(other.to_string())),
    };
    EditError { edit: None, fault }
}

fn package_error(err: f_office_opc::Error) -> EditError {
    EditError {
        edit: None,
        fault: EditFault::Package(err),
    }
}

fn docx_error(err: f_office_docx::Error) -> EditError {
    let fault = match err {
        f_office_docx::Error::Package(e) => EditFault::Package(e),
        f_office_docx::Error::Configuration(e) => EditFault::Configuration(e),
        other => EditFault::Patch(PatchFault::MainPart(other.to_string())),
    };
    EditError { edit: None, fault }
}

#[cfg(test)]
mod tests;
