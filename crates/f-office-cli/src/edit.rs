//! `foffice edit`: an edit list of patch operations made all or none, with the check after: the
//! new file must open in F-Office and, when the operations change blocks in a way that F-Office
//! knows, have the text blocks that they make, and the command prints the pages that the
//! operations changed, added or removed, and each new warning.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use f_office::edit::{
    self, At, EditError, EditFault, ExpectedBlocks, ListContext, Operation, PatchFault,
    TrackChanges,
};
use f_office::{Document, FontDatabase, MarkupMode, TextBlock, Warned, Warning, Warnings};
use serde::Serialize;

use crate::Done;
use crate::args::{EditArgs, PageRange};
use crate::context::Context;
use crate::document::{self, Opened};
use crate::failure::{Choice, ErrorKind, Failure};
use crate::files::{check_new, write_new};
use crate::next::Next;
use crate::output::{Format, Notes, Out, escaped, stop_if_cancelled};
use crate::pages::PageChanges;

/// The name of the edit list that `foffice edit` reads from stdin.
const STDIN: &str = "-";

/// What `edit` is asked for.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors EditArgs/EditArguments boolean flags directly"
)]
pub(crate) struct EditRequest {
    /// The DOCX file.
    pub(crate) file: PathBuf,
    /// The edit list.
    pub(crate) list: ListInput,
    /// The edited DOCX file to write.
    pub(crate) out: Option<PathBuf>,
    /// Whether to make the edits and the checks and write nothing.
    pub(crate) dry_run: bool,
    /// Whether to write over `out` when it exists.
    pub(crate) overwrite: bool,
    /// The author of tracked changes and of each comment of the list that names none.
    pub(crate) author: Option<String>,
    /// Whether to record content edits as tracked revisions (`w:ins` / `w:del`).
    pub(crate) track_changes: bool,
    /// The ISO 8601 UTC timestamp of the comments and the tracked revisions that name none; the
    /// time of the call when not given.
    pub(crate) date: Option<String>,
    /// Whether to ensure `<w:trackRevisions/>` is enabled in `word/settings.xml`.
    pub(crate) enable_track_revisions: bool,
    /// Whether to recalculate cached `=` formula and `SEQ` field results after edits.
    pub(crate) refresh_fields: bool,
}

impl EditRequest {
    /// The request of the arguments `args`.
    pub(crate) fn of_args(args: &EditArgs) -> Self {
        Self {
            file: args.file.clone(),
            list: ListInput::File(args.edits.clone()),
            out: args.out.clone(),
            dry_run: args.dry_run,
            overwrite: args.overwrite,
            author: args.author.clone(),
            track_changes: args.track_changes,
            date: args.date.clone(),
            enable_track_revisions: args.enable_track_revisions,
            refresh_fields: args.refresh_fields,
        }
    }
}

/// Where the edit list of a call comes from.
#[derive(Debug)]
pub(crate) enum ListInput {
    /// A JSON file, or `-` for stdin.
    File(PathBuf),
    /// The bytes of the JSON list that the call holds, which the MCP server writes from the
    /// call's value.
    Json(Vec<u8>),
}

impl ListInput {
    /// The name of the list in a failure: the file, or `edits` for a list in the call.
    fn name(&self) -> String {
        match self {
            Self::File(path) => path.display().to_string(),
            Self::Json(_) => "edits".to_owned(),
        }
    }
}

/// The reply of `edit`.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct EditReply {
    /// The written file, or none for a dry run.
    pub(crate) file: Option<PathBuf>,
    /// Whether the call wrote a file.
    pub(crate) written: bool,
    /// The number of edits.
    pub(crate) edits: usize,
    /// The pages before and after the edits, which only the layout gives: none when the host
    /// has no fonts.
    #[serde(flatten)]
    pub(crate) pages: Option<EditPages>,
    /// Number of cached fields (`=` formulas and `SEQ`) updated when `--refresh-fields` was set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) refreshed_fields: Option<usize>,
}

/// The pages of `edit`'s file before and after the edits.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct EditPages {
    /// The page count before the edits, 0 when the file before did not open.
    pub(crate) pages_before: usize,
    /// The page count after the edits.
    pub(crate) pages_after: usize,
    /// The pages, from 1, whose display list changed.
    pub(crate) changed: Vec<usize>,
    /// The pages, from 1, that the edits added.
    pub(crate) added: Vec<usize>,
    /// The pages, from 1, that the edits removed.
    pub(crate) removed: Vec<usize>,
}

/// Runs `foffice edit`.
///
/// # Errors
///
/// When [`execute`] fails.
pub(crate) fn run(args: &EditArgs, context: &Context, out: &mut Out<'_>) -> Result<(), Failure> {
    let done = execute(&EditRequest::of_args(args), context, out)?;
    if done.reply.written
        && let Some(written_path) = &done.reply.file
    {
        crate::desktop_bridge::notify_file_written("edit", written_path);
    }
    print(&done.reply, out);
    if let Some(next) = &done.next {
        out.next(next.command_line());
    }
    Ok(())
}

/// Makes the edits of `request` and writes the edited file, with the warnings on `notes`.
///
/// # Errors
///
/// When `out` exists without `overwrite`, a file cannot be read, the edit list does not read,
/// the list names a block by its address and the file does not open in F-Office, an operation
/// does not fit the file, the edited file does not open in F-Office or lacks the text blocks
/// that the operations make, or `out` cannot be written. In each case the call writes nothing.
pub(crate) fn execute(
    request: &EditRequest,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Done<EditReply>, Failure> {
    let target = if request.dry_run {
        None
    } else {
        request.out.as_deref()
    };
    check_paths(request, context, target)?;
    let bytes = document::read(&request.file, context)?;
    let date = call_date(request, context);
    let parsed = parse_list(request, &date, context)?;
    let layered = context.layered()?;
    let fonts = if request.refresh_fields {
        // The fields take their values from the layout.
        Some(context.fonts(notes)?)
    } else {
        context.layout_fonts(notes)?
    };
    let before = document::opened_bytes(&bytes, fonts, (layered, context), MarkupMode::NoMarkup);
    let blocks = blocks_before(&before, &parsed.operations)?;
    let edits = parsed.operations.len();
    let made = make(request, &bytes, (blocks, parsed), &date, fonts, context)?;
    let Made {
        docx: final_docx,
        expected,
        warnings: edit_warnings,
        refreshed_fields,
    } = made;
    let before = before.ok();
    let after = document::opened_bytes(&final_docx, fonts, (layered, context), MarkupMode::NoMarkup).map_err(|error| {
        Failure::new(
            ErrorKind::EditNotMade,
            format!(
                "the edited file does not open in F-Office: {}: nothing was written; change the edits",
                f_office::error_chain(&error)
            ),
        )
    })?;
    check_blocks(expected.as_ref(), after.value.text_blocks())?;
    // A file before that did not open has no pages.
    let old_pages = (before.as_ref())
        .map_or(Some(&[][..]), |opened| opened.value.pages())
        .unwrap_or_default();
    let (pages, span) = match after.value.pages() {
        Some(new_pages) => {
            let changes = PageChanges::between(old_pages, new_pages);
            let span = changes.span();
            let pages = EditPages {
                pages_before: old_pages.len(),
                pages_after: new_pages.len(),
                changed: changes.changed,
                added: changes.added,
                removed: changes.removed,
            };
            (Some(pages), span)
        }
        None => (None, None),
    };
    let old_warnings = before.as_ref().map(|opened| &opened.warnings);
    notes.warnings(&new_warnings(&edit_warnings, &after.warnings, old_warnings));
    let replaces_file = target.is_some_and(|path| context.files().same_file(&request.file, path));
    if let Some(path) = target {
        stop_if_cancelled(notes)?;
        write_new(context.files(), path, &final_docx, Choice::Out)?;
    }
    let before_kept = before.is_some() && !replaces_file;
    let next = Some(next(request, target, before_kept, span));
    Ok(Done {
        reply: EditReply {
            file: target.map(Path::to_path_buf),
            written: target.is_some(),
            edits,
            pages,
            refreshed_fields,
        },
        next,
    })
}

/// What the edits of a request make of its file: the new package, the text blocks that the
/// operations make where F-Office knows them, the warnings of the edits, and the number of fields
/// that `refresh_fields` updated.
struct Made {
    /// The new package.
    docx: Vec<u8>,
    /// The text blocks that the operations make, none where F-Office does not know them.
    expected: Option<ExpectedBlocks>,
    /// The warnings of the operations and of the refresh of the fields.
    warnings: Warnings,
    /// The number of fields that the refresh updated, none without `refresh_fields`.
    refreshed_fields: Option<usize>,
}

/// Makes the edits of `request` on `bytes`, the file before, whose text blocks `blocks` are: the
/// operations of the list `parsed`, which date their comments and tracked changes with `date`
/// where the request and the list give none, and then, with `refresh_fields` and the host's
/// `fonts`, the refresh of the fields, whose values come from the layout.
///
/// # Errors
///
/// When the track changes need an author that the request and the list do not give, an
/// operation does not fit the file, or the fields do not refresh.
fn make(
    request: &EditRequest,
    bytes: &[u8],
    (blocks, parsed): (&[TextBlock], edit::ParsedList),
    date: &str,
    fonts: Option<&FontDatabase>,
    context: &Context,
) -> Result<Made, Failure> {
    let limits = context.limits;
    let layered = context.layered()?;
    let word = layered.configuration.target.unwrap_or_default();
    let mut edit_options = edit::EditOptions::with_limits(limits);
    edit_options.track_changes = resolve_track_changes(request, parsed.track_changes, date)?;
    let edited = edit::apply(bytes, blocks, &parsed.operations, word, &edit_options)
        .map_err(|error| failure_of_edit(&request.file, &error))?;
    let mut made = Made {
        docx: edited.value.docx,
        expected: edited.value.expected,
        warnings: edited.warnings,
        refreshed_fields: None,
    };
    if let (true, Some(fonts)) = (request.refresh_fields, fonts) {
        let mut refresh_opts = f_office::Options::default();
        refresh_opts.configuration = layered.configuration.clone();
        refresh_opts.limits = limits.package;
        let refreshed = Document::refresh_fields(&made.docx, fonts, &refresh_opts)
            .map_err(|error| failure_of_edit(&request.file, &error))?;
        let count = refreshed.value.report.total_updated();
        if count > 0 {
            made.docx = refreshed.value.docx;
            made.expected = None;
        }
        for (warning, _) in refreshed.warnings {
            made.warnings.push(warning);
        }
        made.refreshed_fields = Some(count);
    }
    Ok(made)
}

/// The package that the edits of `request` make of its file, as the call lays it out after the
/// edits, before the check and without writing it: so that a host can give the call the fonts
/// that the new file needs. With `refresh_fields`, the fields take their values from a layout
/// with the fonts of the context, whose warnings go on `notes`; the file before is read without
/// the layout, for the blocks that the operations name.
///
/// # Errors
///
/// When the file or the list cannot be read, the fields need fonts that the context lacks, or
/// the edits fail, as the call fails.
pub(crate) fn edited(
    request: &EditRequest,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Vec<u8>, Failure> {
    let bytes = document::read(&request.file, context)?;
    let date = call_date(request, context);
    let parsed = parse_list(request, &date, context)?;
    let layered = context.layered()?;
    let fonts = if request.refresh_fields {
        Some(context.fonts(notes)?)
    } else {
        None
    };
    let before = document::opened_bytes(&bytes, None, (layered, context), MarkupMode::NoMarkup);
    let blocks = blocks_before(&before, &parsed.operations)?;
    Ok(make(request, &bytes, (blocks, parsed), &date, fonts, context)?.docx)
}

/// The date that the call writes on the comments and the tracked changes that name none: the
/// request's `date`, or else the time of the call, as Word writes a date on each of them.
fn call_date(request: &EditRequest, context: &Context) -> String {
    (request.date.clone())
        .unwrap_or_else(|| crate::format_unix_rfc3339(crate::unix_secs(context.now())))
}

/// Merges CLI/MCP tracking flags with any `track_changes` header in the edit list. The tracked
/// changes take the request's date, else the list's, else `date`, the time of the call.
fn resolve_track_changes(
    request: &EditRequest,
    from_list: Option<TrackChanges>,
    date: &str,
) -> Result<Option<TrackChanges>, Failure> {
    if request.track_changes {
        let author = request
            .author
            .clone()
            .or_else(|| from_list.as_ref().map(|track| track.author.clone()))
            .ok_or_else(|| {
                Failure::new(
                    ErrorKind::Usage,
                    "--track-changes requires --author NAME (or track_changes.author in the edit list)",
                )
            })?;
        let mut track = TrackChanges::new(author);
        let listed = from_list.as_ref().and_then(|item| item.date.clone());
        track.date = Some(tracked_date(request, listed, date));
        track.enable_in_settings = request.enable_track_revisions
            || from_list
                .as_ref()
                .is_some_and(|item| item.enable_in_settings);
        return Ok(Some(track));
    }
    Ok(from_list.map(|mut track| {
        track.date = Some(tracked_date(request, track.date.take(), date));
        if request.enable_track_revisions {
            track.enable_in_settings = true;
        }
        track
    }))
}

/// The date of the tracked changes: the request's, else `listed`, that of the list's
/// `track_changes`, else `date`, the time of the call.
fn tracked_date(request: &EditRequest, listed: Option<String>, date: &str) -> String {
    (request.date.clone())
        .or(listed)
        .unwrap_or_else(|| date.to_owned())
}

/// The text blocks of the file before the operations, which their addresses name: none when no
/// operation names a block by its address and the file does not open.
fn blocks_before<'d>(
    before: &'d Result<Warned<Opened>, f_office::Error>,
    operations: &[Operation],
) -> Result<&'d [TextBlock], Failure> {
    match before {
        Ok(opened) => Ok(opened.value.text_blocks()),
        Err(error)
            if operations
                .iter()
                .any(|operation| matches!(operation.at, Some(At::Address(_)))) =>
        {
            Err(Failure::new(
                ErrorKind::EditNotMade,
                format!(
                    "the file does not open in F-Office, and an address needs its blocks: {}: nothing was written; name the node by its path",
                    f_office::error_chain(error)
                ),
            ))
        }
        Err(_) => Ok(&[]),
    }
}

/// The check after: the new file's text blocks must be those that the operations make.
fn check_blocks(expected: Option<&ExpectedBlocks>, after: &[TextBlock]) -> Result<(), Failure> {
    let Some(expected) = expected else {
        return Ok(());
    };
    expected.compare(after).map_err(|mismatch| {
        Failure::new(
            ErrorKind::EditNotMade,
            format!(
                "the edited file's text blocks differ from those that the operations make: {mismatch}: nothing was written; replace the paragraph's XML by its path instead"
            ),
        )
    })
}

/// The failure of an edit list that could not be made: a file that is no package, a part, a
/// path or an address that names nothing, or an operation that does not fit the file.
pub(crate) fn failure_of_edit(file: &Path, error: &EditError) -> Failure {
    let kind = match &error.fault {
        EditFault::Package(_) => ErrorKind::NotDocx,
        EditFault::Patch(
            PatchFault::NoSuchPart(_)
            | PatchFault::UndeclaredPathPrefix(_)
            | PatchFault::NoRoot(_)
            | PatchFault::NoMatch { .. }
            | PatchFault::Ambiguous { .. }
            | PatchFault::NoAttribute
            | PatchFault::NoBlock(_),
        ) => ErrorKind::AddressNotFound,
        _ => ErrorKind::EditNotMade,
    };
    let fix = match kind {
        ErrorKind::EditNotMade | ErrorKind::AddressNotFound => ": nothing was written",
        _ => "",
    };
    Failure::new(
        kind,
        format!("{}: {}{fix}", file.display(), f_office::error_chain(error)),
    )
}

/// The bytes of the edit list `path`, or of stdin for `-`: at most one byte more than `limit`,
/// so that the list's reader refuses a larger list without reading all of it.
fn read_list(path: &Path, limit: usize, context: &Context) -> Result<Vec<u8>, Failure> {
    let unreadable = |error: std::io::Error| {
        Failure::new(
            ErrorKind::InputUnreadable,
            format!("{} cannot be read: {error}: check the path", path.display()),
        )
    };
    if path.as_os_str() == STDIN {
        read_capped(std::io::stdin().lock(), limit).map_err(unreadable)
    } else {
        let limit_bytes = u64::try_from(limit).unwrap_or(u64::MAX);
        (context.files().read_capped(path, limit_bytes)).map_err(unreadable)
    }
}

/// The bytes of `reader`, the standard input: at most one byte more than `limit`, so that the
/// reader of what it holds refuses a larger input without reading all of it.
fn read_capped(reader: impl std::io::Read, limit: usize) -> std::io::Result<Vec<u8>> {
    let cap = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    reader.take(cap).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The warnings of the edits, and those of the edited file that the file before did not have.
fn new_warnings(edits: &Warnings, after: &Warnings, before: Option<&Warnings>) -> Warnings {
    let known: HashSet<&Warning> = before.map_or_else(HashSet::new, |warnings| {
        warnings.iter().map(|(warning, _)| warning).collect()
    });
    let mut new = Warnings::new();
    for (warning, count) in edits.iter() {
        new.add(warning.clone(), count);
    }
    for (warning, count) in after.iter().filter(|(warning, _)| !known.contains(warning)) {
        new.add(warning.clone(), count);
    }
    new
}

/// Writes the reply in the format of `out`.
fn print(reply: &EditReply, out: &mut Out<'_>) {
    let list = |pages: &[usize]| {
        pages
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<String>>()
            .join(",")
    };
    let count = |pages: Option<usize>| pages.map_or_else(String::new, |n| n.to_string());
    let (before, after) = (
        count(reply.pages.as_ref().map(|pages| pages.pages_before)),
        count(reply.pages.as_ref().map(|pages| pages.pages_after)),
    );
    let lists =
        |pages: &EditPages| [&pages.changed, &pages.added, &pages.removed].map(|pages| list(pages));
    let [changed, added, removed] = reply.pages.as_ref().map_or_else(Default::default, lists);
    match out.format {
        Format::Json => out.reply(reply),
        Format::Quiet => {
            if let Some(path) = &reply.file {
                out.data(path.display());
            }
        }
        Format::Agent => {
            out.data("file\tedits\tpages_before\tpages_after\tchanged\tadded\tremoved");
            let file = reply
                .file
                .as_deref()
                .map_or_else(Default::default, Path::to_string_lossy);
            out.data(format_args!(
                "{}\t{}\t{before}\t{after}\t{changed}\t{added}\t{removed}",
                escaped(&file),
                reply.edits,
            ));
        }
        Format::Human => {
            let p = out.palette();
            match &reply.file {
                Some(path) => out.data(format_args!(
                    "{} {}  {}",
                    p.success("wrote"),
                    p.success(path.display()),
                    p.dim(format_args!("{} edits", reply.edits))
                )),
                None => out.data(format_args!(
                    "{} {} edits made, nothing written",
                    p.warning("dry run:"),
                    reply.edits
                )),
            }
            if reply.pages.is_some() {
                out.data(p.dim(format_args!("pages: {before} before, {after} after")));
            }
            for (numbers, label) in [
                (changed, p.warning("changed pages:")),
                (added, p.success("added pages:")),
                (removed, p.error("removed pages:")),
            ] {
                if !numbers.is_empty() {
                    out.data(format_args!("{label} {numbers}"));
                }
            }
        }
    }
}

/// Checks that the call may read the file and the list and write `target`, and that `target`
/// does not exist unless the request overwrites it.
fn check_paths(
    request: &EditRequest,
    context: &Context,
    target: Option<&Path>,
) -> Result<(), Failure> {
    context.files().check_allowed(&request.file)?;
    if let ListInput::File(path) = &request.list
        && path.as_os_str() != STDIN
    {
        context.files().check_allowed(path)?;
    }
    if let Some(path) = target {
        context.files().check_allowed(path)?;
    }
    if let Some(path) = target {
        check_new(context.files(), path, request.overwrite, Choice::Out)?;
    }
    Ok(())
}

/// The operations of the request's list, with the files that they name read through the
/// `--allow` check, and `date` on each comment that names none.
fn parse_list(
    request: &EditRequest,
    date: &str,
    context: &Context,
) -> Result<edit::ParsedList, Failure> {
    let limits = context.limits;
    let list = match &request.list {
        ListInput::File(path) => read_list(path, limits.max_list_bytes, context)?,
        ListInput::Json(bytes) => bytes.clone(),
    };
    let refused = RefCell::new(None);
    let read_file = |path: &str| {
        if let Err(failure) = context.files().check_allowed(Path::new(path)) {
            let message = failure.to_string();
            refused.replace(Some(failure));
            return Err(message);
        }
        let limit_bytes = u64::try_from(limits.max_file_bytes).unwrap_or(u64::MAX);
        (context.files().read_capped(Path::new(path), limit_bytes))
            .map_err(|error| format!("{path} cannot be read: {error}: check the path"))
    };
    let list_context = ListContext {
        author: request.author.as_deref(),
        date: Some(date),
        read_file: &read_file,
    };
    let edits = edit::parse(&list, &limits, &list_context);
    if let Some(failure) = refused.take() {
        return Err(failure);
    }
    edits.map_err(|error| {
        Failure::new(
            ErrorKind::EditList,
            format!("{}: {error}", request.list.name()),
        )
    })
}

/// The next step: the changed regions of the changed and added pages of the written file, or
/// their page images when the file before did not open or the written file replaced it, or the
/// same edit without the dry run. `span` is the first and the last of the changed and added
/// pages; without it, as a host without fonts gives none, the next step reads the written file.
fn next(
    request: &EditRequest,
    written: Option<&Path>,
    before_kept: bool,
    span: Option<(usize, usize)>,
) -> Next {
    let Some(written) = written else {
        return Next::Edit {
            file: request.file.clone(),
            list: match &request.list {
                ListInput::File(path) => Some(path.clone()),
                ListInput::Json(_) => None,
            },
            out: request.out.clone(),
        };
    };
    let written = written.to_path_buf();
    match span.and_then(|(first, last)| PageRange::new(first, last)) {
        Some(pages) if before_kept => Next::Diff {
            before: request.file.clone(),
            after: written,
            pages,
        },
        Some(pages) => Next::PageImages {
            file: written,
            pages,
        },
        None => Next::Read { file: written },
    }
}
