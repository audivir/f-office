//! `foffice redline`: computes a deterministic DOCX-to-DOCX tracked-changes redline from an
//! original DOCX file to a revised DOCX file and writes the resulting DOCX package.

use std::path::PathBuf;

use f_office::edit::{Edited, TrackChanges};
use f_office::{MarkupMode, Warned};
use serde::Serialize;

use crate::Done;
use crate::args::RedlineArgs;
use crate::context::Context;
use crate::document;
use crate::edit::failure_of_edit;
use crate::failure::{Choice, ErrorKind, Failure};
use crate::files::{check_new, write_new};
use crate::next::Next;
use crate::output::{Format, Notes, Out, escaped, stop_if_cancelled};

/// What `redline` is asked for.
#[derive(Debug)]
pub(crate) struct RedlineRequest {
    /// Original baseline DOCX file.
    pub(crate) original: PathBuf,
    /// Revised target DOCX file.
    pub(crate) revised: PathBuf,
    /// Output redlined DOCX file.
    pub(crate) out: PathBuf,
    /// Author attributed to the generated tracked changes.
    pub(crate) author: String,
    /// Optional ISO 8601 UTC timestamp for generated tracked changes.
    pub(crate) date: Option<String>,
    /// Whether to ensure `<w:trackRevisions/>` is present in `word/settings.xml`.
    pub(crate) enable_track_revisions: bool,
    /// Whether to overwrite `out` if it already exists.
    pub(crate) overwrite: bool,
}

impl RedlineRequest {
    /// Builds a request from CLI arguments.
    pub(crate) fn of_args(args: &RedlineArgs) -> Self {
        Self {
            original: args.original.clone(),
            revised: args.revised.clone(),
            out: args.out.clone(),
            author: args.author.clone(),
            date: args.date.clone(),
            enable_track_revisions: args.enable_track_revisions,
            overwrite: args.overwrite,
        }
    }
}

/// The reply of `redline`.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct RedlineReply {
    /// Written redlined DOCX file.
    pub(crate) file: PathBuf,
    /// Number of tracked revisions in the output document.
    pub(crate) revisions: usize,
    /// Page count of the redlined document under `AllMarkup`, or none when the host has no
    /// fonts.
    pub(crate) pages: Option<usize>,
}

/// Runs `foffice redline`.
///
/// # Errors
///
/// When [`execute`] fails.
pub(crate) fn run(args: &RedlineArgs, context: &Context, out: &mut Out<'_>) -> Result<(), Failure> {
    let done = execute(&RedlineRequest::of_args(args), context, out)?;
    crate::desktop_bridge::notify_file_written("redline", &done.reply.file);
    print(&done.reply, out);
    if let Some(next) = &done.next {
        out.next(next.command_line());
    }
    Ok(())
}

/// The package with the tracked changes from the original file of `request` to its revised
/// file, before the check and without writing it: the file that the call lays out in all markup.
///
/// # Errors
///
/// When a file cannot be read or the redline cannot be made.
pub(crate) fn redlined(
    request: &RedlineRequest,
    context: &Context,
) -> Result<Warned<Edited>, Failure> {
    let original = read_docx_or_doc(&request.original, context)?;
    let revised = read_docx_or_doc(&request.revised, context)?;
    let mut track = TrackChanges::new(request.author.clone());
    track.date.clone_from(&request.date);
    track.enable_in_settings = request.enable_track_revisions;
    f_office::redline(&original, &revised, &track, context.limits)
        .map_err(|error| failure_of_edit(&request.original, &error))
}

fn read_docx_or_doc(path: &std::path::Path, context: &Context) -> Result<Vec<u8>, Failure> {
    let bytes = document::read(path, context)?;
    if f_office::is_ole_compound_file(&bytes) {
        f_office::doc_to_docx(&bytes)
            .map_err(|error| Failure::of_package(path, &f_office::Error::Doc(error)))
    } else {
        Ok(bytes)
    }
}

/// Computes the tracked-changes redline from `request.original` to `request.revised` and writes
/// `request.out`.
///
/// # Errors
///
/// When a path is not allowed, `out` exists without `overwrite`, an input cannot be read,
/// redlining fails, the output fails to open (to lay out when the host has fonts, to read when
/// it has none), or `out` cannot be written.
pub(crate) fn execute(
    request: &RedlineRequest,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Done<RedlineReply>, Failure> {
    context.files().check_allowed(&request.original)?;
    context.files().check_allowed(&request.revised)?;
    context.files().check_allowed(&request.out)?;
    check_new(
        context.files(),
        &request.out,
        request.overwrite,
        Choice::Out,
    )?;

    let edited = redlined(request, context)?;
    let layered = context.layered()?;
    let fonts = context.layout_fonts(notes)?;
    let opened = document::opened_bytes(
        &edited.value.docx,
        fonts,
        (layered, context),
        MarkupMode::AllMarkup,
    )
    .map_err(|error| {
        Failure::new(
            ErrorKind::EditNotMade,
            format!(
                "the redlined file does not open in F-Office: {}: nothing was written",
                f_office::error_chain(&error)
            ),
        )
    })?;
    notes.warnings(&edited.warnings);
    notes.warnings(&opened.warnings);

    stop_if_cancelled(notes)?;
    write_new(
        context.files(),
        &request.out,
        &edited.value.docx,
        Choice::Out,
    )?;

    let revisions = opened.value.revisions().len();
    let pages = opened.value.page_count();
    Ok(Done {
        reply: RedlineReply {
            file: request.out.clone(),
            revisions,
            pages,
        },
        next: Some(Next::Read {
            file: request.out.clone(),
        }),
    })
}

/// Writes the reply in the format of `out`.
fn print(reply: &RedlineReply, out: &mut Out<'_>) {
    match out.format {
        Format::Json => out.reply(reply),
        Format::Quiet => out.data(reply.file.display()),
        Format::Agent => {
            out.data("file\trevisions\tpages");
            let file = reply.file.to_string_lossy();
            out.data(format_args!(
                "{}\t{}\t{}",
                escaped(&file),
                reply.revisions,
                reply
                    .pages
                    .map_or_else(String::new, |pages| pages.to_string())
            ));
        }
        Format::Human => {
            let p = out.palette();
            out.data(format_args!(
                "{} {}  {}",
                p.success("wrote"),
                p.success(reply.file.display()),
                p.dim(match reply.pages {
                    Some(pages) => format!("{} revisions  {pages} pages", reply.revisions),
                    None => format!("{} revisions", reply.revisions),
                })
            ));
        }
    }
}
