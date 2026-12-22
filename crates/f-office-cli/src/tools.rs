//! The base tools without their front end (**MCP tool**): their arguments, which each tool turns
//! into the command's request, a call of a tool by its name, and its answer: the reply, the next
//! step and the blocks of its images, texts and files. The MCP server gives the answer as the
//! result of the protocol, and a host without a file system (**Tool host**) as its own result.

use std::num::{NonZeroU32, NonZeroUsize};
use std::path::{Path, PathBuf};

use f_office::BlankDocument;
use serde::{Deserialize, Serialize};

use crate::args::{MarkupArg, OutputKind, PageRange, PageRegion, PageSize, ReadArgs, ReportAccess};
use crate::check::{self, CheckRequest};
use crate::context::Context;
use crate::convert::{self, ConvertRequest, DEFAULT_DPI, MAX_IMAGE_DPI, WrittenFile};
use crate::convert_batch::WORD_EXTENSIONS;
use crate::diff::{self, DiffRequest};
use crate::edit::{self, EditRequest, ListInput};
use crate::failure::{Choice, ErrorKind, Failure, Front, Piece, text};
use crate::http::HttpRequest;
use crate::limits::check_dpi;
use crate::new::{self, NewRequest};
use crate::next::Next;
use crate::output::Notes;
use crate::read::{self, ReadRequest};
use crate::redline::{self, RedlineRequest};
use crate::report::{self, DEFAULT_ENDPOINT, ReportReply, ReportRequest};
use crate::tool_host::LayoutNeed;

/// The most bytes of one result as a front end sends it: its text, its structured content and
/// its images after base64.
pub(crate) const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;

/// The most bytes of the JSON of a reply of `read`, about 25,000 tokens.
pub(crate) const MAX_TEXT_REPLY_BYTES: usize = 100_000;

/// The most region images that one result of `diff` carries.
pub(crate) const MAX_REGION_IMAGES: usize = 20;

/// The region images that one result of `diff` carries when the call names no number.
const DEFAULT_REGION_IMAGES: usize = 8;

/// The media type of a DOCX file.
const DOCX_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// The media type of a PDF file.
const PDF_TYPE: &str = "application/pdf";

/// The media type of a PNG file.
const PNG_TYPE: &str = "image/png";

/// Pages from `first` to `last`, from 1, as the `pages` of a block of `read`.
#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct Pages {
    /// The first page, from 1.
    first: NonZeroUsize,
    /// The last page, at least `first`.
    last: NonZeroUsize,
}

impl Pages {
    /// The page range.
    fn range(self) -> Result<PageRange, Failure> {
        PageRange::new(self.first.get(), self.last.get()).ok_or_else(|| {
            Failure::of(
                ErrorKind::Usage,
                vec![
                    Piece::Choice(Choice::Pages),
                    text(format!(
                        ": the first page {} is after the last page {}: give first <= last",
                        self.first, self.last
                    )),
                ],
            )
        })
    }
}

/// The page range of `pages`, if given.
fn range(pages: Option<Pages>) -> Result<Option<PageRange>, Failure> {
    pages.map(Pages::range).transpose()
}

/// The error of a failed call as its result gives it: `error[KIND]: MESSAGE`, with the fix in
/// the spelling of the tools.
pub(crate) fn error_text(failure: &Failure) -> String {
    format!(
        "error[{}]: {}",
        failure.kind.name(),
        failure.message(Front::Mcp)
    )
}

/// `path` as the file store of `context` names it.
fn resolve(context: &Context, path: &Path) -> Result<PathBuf, Failure> {
    context.files().resolve(path)
}

/// Checks that `path`, a file that a tool writes, has the extension `extension`, compared without
/// case, so that a call writes only files of its own kind.
fn check_extension(path: &Path, extension: &str) -> Result<(), Failure> {
    let fits = (path.extension())
        .and_then(|own| own.to_str())
        .is_some_and(|own| own.eq_ignore_ascii_case(extension));
    if fits {
        return Ok(());
    }
    Err(Failure::new(
        ErrorKind::Usage,
        format!(
            "{}: this tool writes only .{extension} files: name a file that ends in .{extension}",
            path.display()
        ),
    ))
}

/// The arguments of `new`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct NewArguments {
    /// The DOCX file to make, in a folder that is made when it does not exist.
    file: PathBuf,
    /// The size of the paper. A4 when not given.
    #[serde(default)]
    page: PageSize,
    /// Turn the page on its side, wider than it is tall.
    #[serde(default)]
    landscape: bool,
    /// The margin on each side of the page, a length such as 2.5cm, 1in or 72pt. 1in when not
    /// given.
    margins: Option<String>,
    /// Write over file when it exists.
    #[serde(default)]
    overwrite: bool,
}

/// The arguments of `read`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadArguments {
    /// The DOCX file.
    file: PathBuf,
    /// Only the block at this address and the blocks in it, such as p12, t2 or t2/r4, or h1/p1
    /// for a header's first paragraph. With part, a path in that part from its root element,
    /// such as w:document/w:body/w:tbl/w:tr or
    /// w:document/w:body/w:p/w:pPr/w:jc/@w:val, which may match several nodes: a step without
    /// `[N]` or `[@name='value']` matches every child of its name, and // in place of / matches
    /// at any depth, such as w:document//w:drawing.
    at: Option<String>,
    /// Each node that `at` matches in this part, such as word/styles.xml, with its own path,
    /// which an operation's at takes, in the form that an operation's expect takes.
    part: Option<String>,
    /// Only the blocks with a line on these pages. Not with part.
    pages: Option<Pages>,
    /// Print tracked revisions of the document. Not with part.
    #[serde(default)]
    revisions: bool,
    /// Print threaded comments of the document. Not with part.
    #[serde(default)]
    comments: bool,
}

/// The arguments of `edit`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean corresponds 1:1 to a CLI flag in EditArgs"
)]
pub(crate) struct EditArguments {
    /// The DOCX file.
    file: PathBuf,
    /// The edit list: patch operations after XML Patch (RFC 5261), made all or none.
    #[cfg_attr(feature = "mcp", schemars(schema_with = "edit_list_schema"))]
    edits: serde_json::Value,
    /// The new DOCX file, in a folder that is made when it does not exist. Required unless
    /// `dry_run`. It may be `file` itself only with `overwrite`.
    out: Option<PathBuf>,
    /// Make the operations and the checks, and write nothing.
    #[serde(default)]
    dry_run: bool,
    /// Write over out when it exists.
    #[serde(default)]
    overwrite: bool,
    /// The author of tracked changes and of each comment of the list that names none.
    author: Option<String>,
    /// Record content edits as tracked revisions (w:ins / w:del). Requires author (or
    /// `track_changes.author` in the edit list).
    #[serde(default)]
    track_changes: bool,
    /// ISO 8601 UTC timestamp (YYYY-MM-DDTHH:MM:SSZ) of tracked revisions and of each comment of
    /// the list that names none. The time of the call when not given.
    date: Option<String>,
    /// Ensure `<w:trackRevisions/>` is enabled in `word/settings.xml`.
    #[serde(default)]
    enable_track_revisions: bool,
    /// Recalculate cached `=` formula and `SEQ` field results after applying edits.
    #[serde(default)]
    refresh_fields: bool,
}

/// The arguments of `redline`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct RedlineArguments {
    /// Original baseline DOCX file.
    original: PathBuf,
    /// Revised target DOCX file.
    revised: PathBuf,
    /// Output redlined DOCX file, in a folder that is made when it does not exist.
    out: PathBuf,
    /// Author attributed to the generated tracked changes.
    author: String,
    /// Optional ISO 8601 UTC timestamp (YYYY-MM-DDTHH:MM:SSZ) for generated tracked changes.
    date: Option<String>,
    /// Ensure `<w:trackRevisions/>` is enabled in `word/settings.xml`.
    #[serde(default)]
    enable_track_revisions: bool,
    /// Write over out when it exists.
    #[serde(default)]
    overwrite: bool,
}

/// The JSON Schema of the edit list, which the parser of the list writes from its own table, so
/// that the schema and the parser agree. The value goes to the parser whole, so that its checks
/// and limits apply as for a file.
#[cfg(feature = "mcp")]
fn edit_list_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let mut schema = f_office::edit::list_schema();
    if let serde_json::Value::Object(fields) = &mut schema {
        // The tool's input schema names its own version once, at its root.
        fields.remove("$schema");
    }
    schemars::Schema::try_from(schema).unwrap_or_default()
}

/// The arguments of `check`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckArguments {
    /// The DOCX file.
    file: PathBuf,
}

/// The arguments of `diff`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct DiffArguments {
    /// The DOCX file before.
    before: PathBuf,
    /// The DOCX file after.
    after: PathBuf,
    /// The pages to compare, by their numbers in both files. Without it, every page.
    pages: Option<Pages>,
    /// The folder of the region images, made when it does not exist. Without it, the result
    /// carries the region images, and no file is written.
    outdir: Option<PathBuf>,
    /// The resolution of the comparison, in pixels per inch, at most 100 when the result
    /// carries the images and 300 with outdir. 96 when not given. The region images have twice
    /// it.
    dpi: Option<NonZeroU32>,
    /// The most region images, at most 20 when the result carries them. 8 when not given, or 20
    /// with outdir. The regions past it are listed without an image.
    max_regions: Option<usize>,
    /// Write over region images that exist in outdir.
    #[serde(default)]
    overwrite: bool,
}

/// What `convert` writes.
#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub(crate) enum ConvertTo {
    /// One PDF file of every page.
    Pdf,
    /// One PNG file for each page.
    Png,
    /// One OOXML DOCX file (upgrading a legacy `.doc` file to `.docx`).
    Docx,
}

/// The arguments of `convert`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct ConvertArguments {
    /// The Word file, or a folder containing Word files (.docx, .doc, .dotx, .docm).
    file: PathBuf,
    /// What to write.
    to: ConvertTo,
    /// The PDF file to write. Only with to "pdf" and a single input file.
    out: Option<PathBuf>,
    /// The folder of the output files, made when it does not exist. The files are named after
    /// the DOCX file: report.pdf, or report-1.png, report-2.png and so on. Without out and
    /// outdir, the result carries the page images, at most 8, and no file is written; to "pdf"
    /// needs one of them.
    outdir: Option<PathBuf>,
    /// Maximum number of files to convert in parallel when `file` is a folder.
    jobs: Option<NonZeroUsize>,
    /// The pages of the page images. Only with to "png". Without it, every page.
    pages: Option<Pages>,
    /// The resolution of the page images, in pixels per inch, at most 600, or 200 when the
    /// result carries whole pages. 96 when not given. Only with to "png".
    dpi: Option<NonZeroU32>,
    /// Draw only this part of one page: a box in points from the page's top left corner, as
    /// read gives the boxes of revisions and comments, such as
    /// `{"left_pt": 72, "top_pt": 90, "width_pt": 300, "height_pt": 120}`. Only with to "png"
    /// and pages of one page; dpi may then be up to 600, and the image has at most
    /// 1,700 × 2,200 pixels.
    region: Option<PageRegion>,
    /// Markup display mode: no-markup, simple-markup, all-markup, or original; all-markup when
    /// not given, as Word's Save as PDF shows the document's markup.
    #[serde(default)]
    markup_mode: MarkupArg,
    /// Write over output files that exist.
    #[serde(default)]
    overwrite: bool,
}

/// A document tool of the server, by the name that its tool list gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DocumentTool {
    /// `new`: makes a blank DOCX file.
    New,
    /// `read`: reads the blocks, nodes, revisions, or comments of a DOCX file.
    Read,
    /// `edit`: writes the edits of an edit list to a DOCX file.
    Edit,
    /// `redline`: computes a tracked-changes redline DOCX comparing two DOCX files.
    Redline,
    /// `check`: checks the package of a DOCX file.
    Check,
    /// `diff`: compares the pages of two DOCX files.
    Diff,
    /// `convert`: writes the PDF file or the page images of a DOCX file.
    Convert,
    /// `report`: uploads a DOCX file to Fidelity Check.
    Report,
}

/// What a call of a document tool does to the DOCX file that it names (**Tool access**): the
/// live workspace of `foffice serve` reads it to show the agent's activity on the document, to
/// hold the file's write lock while the call writes, and to reload the document's tab after it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ToolAccess {
    /// The call reads `file`, or no one DOCX file when it is `None`, and writes no DOCX file.
    ReadOnly {
        /// The DOCX file that the call reads.
        file: Option<PathBuf>,
    },
    /// The call writes the DOCX file `target`.
    Writes {
        /// The DOCX file that the call writes.
        target: PathBuf,
        /// Whether the call only makes its checks and writes nothing.
        dry_run: bool,
        /// The addresses of the blocks of the body that the call edits, each once, in the order
        /// of the edit list.
        addresses: Vec<String>,
    },
}

impl DocumentTool {
    /// Every document tool.
    pub(crate) const ALL: [Self; 8] = [
        Self::New,
        Self::Read,
        Self::Edit,
        Self::Redline,
        Self::Check,
        Self::Diff,
        Self::Convert,
        Self::Report,
    ];

    /// The name of the tool in the tool list.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Redline => "redline",
            Self::Check => "check",
            Self::Diff => "diff",
            Self::Convert => "convert",
            Self::Report => "report",
        }
    }

    /// The document tool named `name`.
    pub(crate) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// What a call of the tool with `arguments` does to its DOCX file, read from the arguments
    /// of the tool. `diff` names two files and no one file of its own.
    ///
    /// # Errors
    ///
    /// When `arguments` are not the arguments of the tool, so that the call fails too.
    pub(crate) fn access(
        self,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<ToolAccess, serde_json::Error> {
        let reads = |file| ToolAccess::ReadOnly { file: Some(file) };
        Ok(match self {
            Self::New => ToolAccess::Writes {
                target: NewArguments::deserialize(arguments)?.file,
                dry_run: false,
                addresses: Vec::new(),
            },
            Self::Edit => {
                let arguments = EditArguments::deserialize(arguments)?;
                ToolAccess::Writes {
                    addresses: block_addresses(&arguments.edits),
                    target: arguments.out.unwrap_or(arguments.file),
                    dry_run: arguments.dry_run,
                }
            }
            Self::Redline => ToolAccess::Writes {
                target: RedlineArguments::deserialize(arguments)?.out,
                dry_run: false,
                addresses: Vec::new(),
            },
            Self::Read => reads(ReadArguments::deserialize(arguments)?.file),
            Self::Check => reads(CheckArguments::deserialize(arguments)?.file),
            Self::Convert => reads(ConvertArguments::deserialize(arguments)?.file),
            Self::Report => reads(ReportArguments::deserialize(arguments)?.file),
            Self::Diff => ToolAccess::ReadOnly { file: None },
        })
    }
}

/// The addresses of the blocks of the body that the operations of the edit list `edits` name in
/// their `at`, each once, in their order. An `at` with a `:` is the path of a node of a part, such
/// as `w:document/w:body/w:p`, and names no block.
fn block_addresses(edits: &serde_json::Value) -> Vec<String> {
    let mut addresses: Vec<String> = Vec::new();
    let operations = edits
        .as_array()
        .or_else(|| edits.get("edits").and_then(serde_json::Value::as_array))
        .map_or(&[][..], Vec::as_slice);
    for at in operations
        .iter()
        .filter_map(|operation| operation.get("at")?.as_str())
    {
        if !at.contains(':') && at != "revisions" && !addresses.iter().any(|known| known == at) {
            addresses.push(at.to_owned());
        }
    }
    addresses
}

/// `new`: a blank DOCX file.
pub(crate) fn new(
    arguments: &NewArguments,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Answer, Failure> {
    let file = resolve(context, &arguments.file)?;
    check_extension(&file, "docx")?;
    let mut options = BlankDocument::default();
    options.page = arguments.page.into();
    options.landscape = arguments.landscape;
    if let Some(margins) = &arguments.margins {
        options.margins = margins
            .parse()
            .map_err(|error| Failure::new(ErrorKind::Usage, format!("\"margins\": {error}")))?;
    }
    let request = NewRequest {
        file,
        options,
        overwrite: arguments.overwrite,
    };
    let done = new::execute(&request, context, notes)?;
    let blocks = vec![Block::file(&done.reply.file, DOCX_TYPE)];
    Answer::of(done, blocks)
}

/// `read`: the blocks of the body, the headers and the footers with their formatting, or the
/// nodes of a part that a path matches.
pub(crate) fn read(
    arguments: ReadArguments,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Answer, Failure> {
    if arguments.part.is_some() && arguments.at.is_none() {
        return Err(Failure::new(
            ErrorKind::Usage,
            "\"part\" names the part of the path at \"at\": give \"at\" too",
        ));
    }
    let searched = arguments.part.is_some();
    let args = ReadArgs {
        file: resolve(context, &arguments.file)?,
        at: arguments.at,
        part: arguments.part,
        pages: range(arguments.pages)?,
        revisions: arguments.revisions,
        comments: arguments.comments,
    };
    let done = read::execute(&ReadRequest::of_args(&args)?, context, notes)?;
    let answer = Answer::of(done, Vec::new())?;
    let bytes = answer.reply.to_string().len();
    if bytes > MAX_TEXT_REPLY_BYTES {
        let limit = text(format!(
            "the reply of {bytes} bytes is above the limit of {MAX_TEXT_REPLY_BYTES} bytes: "
        ));
        let fix = if searched {
            vec![text(
                "narrow the path \"at\", such as with [N] or [@name='value'] on a step, to \
                 match fewer nodes",
            )]
        } else {
            vec![
                Piece::Choice(Choice::Pages),
                text(" or \"at\" to read a part of the document"),
            ]
        };
        return Err(Failure::of(
            ErrorKind::LimitExceeded,
            std::iter::once(limit).chain(fix).collect(),
        ));
    }
    Ok(answer)
}

/// `edit`: the edits of an edit list, written to a new file.
pub(crate) fn edit(
    arguments: EditArguments,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Answer, Failure> {
    let out = arguments
        .out
        .as_deref()
        .map(|path| resolve(context, path))
        .transpose()?;
    if let Some(out) = &out {
        check_extension(out, "docx")?;
    }
    let request = edit_request(arguments, out, context)?;
    let done = edit::execute(&request, context, notes)?;
    let blocks = match (&done.reply.file, done.reply.written) {
        (Some(file), true) => vec![Block::file(file, DOCX_TYPE)],
        _ => Vec::new(),
    };
    Answer::of(done, blocks)
}

/// The request of an `edit` call with `arguments` that writes `out`.
fn edit_request(
    arguments: EditArguments,
    out: Option<PathBuf>,
    context: &Context,
) -> Result<EditRequest, Failure> {
    let list = serde_json::to_vec(&arguments.edits)
        .map_err(|error| Failure::new(ErrorKind::EditList, format!("edits: {error}")))?;
    Ok(EditRequest {
        file: resolve(context, &arguments.file)?,
        list: ListInput::Json(list),
        out,
        dry_run: arguments.dry_run,
        overwrite: arguments.overwrite,
        author: arguments.author,
        track_changes: arguments.track_changes,
        date: arguments.date,
        enable_track_revisions: arguments.enable_track_revisions,
        refresh_fields: arguments.refresh_fields,
    })
}

/// `redline`: computes a tracked-change redline DOCX from `original` to `revised`.
pub(crate) fn redline(
    arguments: RedlineArguments,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Answer, Failure> {
    let out = resolve(context, &arguments.out)?;
    check_extension(&out, "docx")?;
    let request = redline_request(arguments, out, context)?;
    let done = redline::execute(&request, context, notes)?;
    let blocks = vec![Block::file(&done.reply.file, DOCX_TYPE)];
    Answer::of(done, blocks)
}

/// The request of a `redline` call with `arguments` that writes `out`.
fn redline_request(
    arguments: RedlineArguments,
    out: PathBuf,
    context: &Context,
) -> Result<RedlineRequest, Failure> {
    Ok(RedlineRequest {
        original: resolve(context, &arguments.original)?,
        revised: resolve(context, &arguments.revised)?,
        out,
        author: arguments.author,
        date: arguments.date,
        enable_track_revisions: arguments.enable_track_revisions,
        overwrite: arguments.overwrite,
    })
}

/// The package that a call of `tool` with `arguments` makes and lays out, which no file that it
/// reads holds: the file that `edit` makes of its file, also in a dry run, and the file with the
/// tracked changes that `redline` makes; none for the other tools, which lay out only the files
/// that they read. The warnings of the fonts go on `notes`.
///
/// # Errors
///
/// The error of the arguments when they are not those of the tool; inside, the failure of the
/// making, as the call fails.
pub(crate) fn made_package(
    tool: DocumentTool,
    arguments: &serde_json::Map<String, serde_json::Value>,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Result<Option<Vec<u8>>, Failure>, serde_json::Error> {
    Ok(match tool {
        DocumentTool::Edit => {
            let arguments = EditArguments::deserialize(arguments)?;
            (edit_request(arguments, None, context))
                .and_then(|request| edit::edited(&request, context, notes))
                .map(Some)
        }
        DocumentTool::Redline => {
            let arguments = RedlineArguments::deserialize(arguments)?;
            let out = arguments.out.clone();
            (redline_request(arguments, out, context))
                .and_then(|request| redline::redlined(&request, context))
                .map(|redlined| Some(redlined.value.docx))
        }
        DocumentTool::New
        | DocumentTool::Read
        | DocumentTool::Check
        | DocumentTool::Diff
        | DocumentTool::Convert
        | DocumentTool::Report => Ok(None),
    })
}

/// `check`: the findings of the package check.
pub(crate) fn check(arguments: &CheckArguments, context: &Context) -> Result<Answer, Failure> {
    let request = CheckRequest {
        file: resolve(context, &arguments.file)?,
    };
    Answer::of(check::execute(&request, context)?, Vec::new())
}

/// `diff`: the regions of the pages that differ, with an image of each in the result, or in a
/// file of `outdir`.
pub(crate) fn diff(
    arguments: &DiffArguments,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Answer, Failure> {
    let outdir = arguments
        .outdir
        .as_deref()
        .map(|path| resolve(context, path))
        .transpose()?;
    let dpi = arguments
        .dpi
        .unwrap_or(NonZeroU32::new(DEFAULT_DPI).unwrap_or(NonZeroU32::MIN));
    let max_regions = if outdir.is_some() {
        arguments.max_regions.unwrap_or(diff::DEFAULT_MAX_REGIONS)
    } else {
        check_dpi(dpi, MAX_IMAGE_DPI / diff::IMAGE_SCALE)?;
        let max_regions = arguments.max_regions.unwrap_or(DEFAULT_REGION_IMAGES);
        if max_regions > MAX_REGION_IMAGES {
            return Err(Failure::new(
                ErrorKind::LimitExceeded,
                format!(
                    "{max_regions} region images are more than the {MAX_REGION_IMAGES} of one \
                     result: give a lower \"max_regions\", fewer \"pages\", or \"outdir\" to \
                     write them as files"
                ),
            ));
        }
        max_regions
    };
    let request = DiffRequest {
        before: resolve(context, &arguments.before)?,
        after: resolve(context, &arguments.after)?,
        pages: range(arguments.pages)?,
        dpi,
        max_regions,
        outdir,
        overwrite: arguments.overwrite,
    };
    let diffed = diff::execute(&request, context, notes)?;
    let files = (diffed.done.reply.regions.iter()).filter_map(|region| region.image.as_ref());
    let mut blocks: Vec<Block> = files.map(|path| Block::file(path, PNG_TYPE)).collect();
    let mut images = Vec::with_capacity(diffed.images.len());
    for image in diffed.images {
        // The label goes to the clients that show the text blocks, which do not read `images`.
        blocks.push(Block::Text(format!(
            "page {}, region {}",
            image.page, image.region
        )));
        blocks.push(Block::Png(image.png));
        images.push(ImageLabel {
            page: image.page,
            region: Some(image.region),
        });
    }
    Ok(Answer::of(diffed.done, blocks)?.with_images(images))
}

/// `convert`: a PDF file or PNG files of the pages.
pub(crate) fn convert(
    arguments: &ConvertArguments,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Answer, Failure> {
    let out = arguments
        .out
        .as_deref()
        .map(|path| resolve(context, path))
        .transpose()?;
    let outdir = arguments
        .outdir
        .as_deref()
        .map(|path| resolve(context, path))
        .transpose()?;
    let to = match arguments.to {
        ConvertTo::Pdf => OutputKind::Pdf,
        ConvertTo::Png => OutputKind::Png,
        ConvertTo::Docx => OutputKind::Docx,
    };
    let input = resolve(context, &arguments.file)?;
    if context.files().is_folder(&input) {
        let Some(outdir) = outdir.as_deref() else {
            return Err(Failure::of(
                ErrorKind::Usage,
                vec![
                    text("converting a folder writes files: give "),
                    Piece::Choice(Choice::Outdir),
                ],
            ));
        };
        let options = crate::convert_batch::BatchOptions {
            inputs: std::slice::from_ref(&input),
            to,
            outdir,
            has_out: out.is_some(),
            has_region: arguments.region.is_some(),
            jobs: arguments.jobs,
            pages: range(arguments.pages)?,
            dpi: arguments.dpi,
            markup_mode: arguments.markup_mode,
            overwrite: arguments.overwrite,
        };
        let reply = crate::convert_batch::execute_batch(&options, context, notes)?;
        let blocks = reply.files.iter().map(written_block).collect();
        return Answer::of(crate::Done { reply, next: None }, blocks);
    }
    if let (Some(out), OutputKind::Pdf) = (&out, to) {
        check_extension(out, "pdf")?;
    } else if let (Some(out), OutputKind::Docx) = (&out, to) {
        check_extension(out, "docx")?;
    }
    let request = ConvertRequest {
        file: input,
        to,
        out,
        outdir,
        pages: range(arguments.pages)?,
        dpi: arguments.dpi,
        region: arguments.region,
        markup_mode: arguments.markup_mode,
        overwrite: arguments.overwrite,
    };
    let converted = convert::execute(&request, context, notes)?;
    let mut blocks: Vec<Block> = (converted.done.reply.files.iter())
        .map(written_block)
        .collect();
    blocks.extend(converted.images.into_iter().map(Block::Png));
    let images = (converted.done.reply.pages.iter())
        .map(|image| ImageLabel {
            page: image.page,
            region: None,
        })
        .collect();
    Ok(Answer::of(converted.done, blocks)?.with_images(images))
}

/// The block of a file that `convert` wrote.
fn written_block(file: &WrittenFile) -> Block {
    match file {
        WrittenFile::Pdf { path, .. } => Block::file(path, PDF_TYPE),
        WrittenFile::Page { path, .. } => Block::file(path, PNG_TYPE),
        WrittenFile::Docx { path } => Block::file(path, DOCX_TYPE),
    }
}

/// Default Fidelity Check endpoint for MCP `report` calls.
fn default_report_endpoint() -> String {
    String::from(DEFAULT_ENDPOINT)
}

impl ReportArguments {
    /// Primary file path targeted by this tool call.
    #[cfg(feature = "mcp")]
    pub(crate) fn observed_path(&self) -> PathBuf {
        self.file.clone()
    }
}

#[cfg(feature = "mcp")]
impl NewArguments {
    pub(crate) fn observed_path(&self) -> PathBuf {
        self.file.clone()
    }
}

#[cfg(feature = "mcp")]
impl ReadArguments {
    pub(crate) fn observed_path(&self) -> PathBuf {
        self.file.clone()
    }
}

#[cfg(feature = "mcp")]
impl EditArguments {
    pub(crate) fn observed_path(&self) -> PathBuf {
        if self.dry_run {
            self.file.clone()
        } else {
            self.out.clone().unwrap_or_else(|| self.file.clone())
        }
    }
}

#[cfg(feature = "mcp")]
impl RedlineArguments {
    pub(crate) fn observed_path(&self) -> PathBuf {
        self.out.clone()
    }
}

#[cfg(feature = "mcp")]
impl CheckArguments {
    pub(crate) fn observed_path(&self) -> PathBuf {
        self.file.clone()
    }
}

#[cfg(feature = "mcp")]
impl DiffArguments {
    pub(crate) fn observed_path(&self) -> PathBuf {
        self.after.clone()
    }
}

#[cfg(feature = "mcp")]
impl ConvertArguments {
    pub(crate) fn observed_path(&self) -> PathBuf {
        self.out.clone().unwrap_or_else(|| self.file.clone())
    }
}

/// The arguments of `report`.
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct ReportArguments {
    /// The DOCX file to upload to Fidelity Check.
    file: PathBuf,
    /// Pages where the layout looks different, such as `2` or `2-4`.
    pages: Option<String>,
    /// Short note describing what differs from Microsoft Word.
    note: Option<String>,
    /// Visibility of the created check (`private` by default, or `public-link`).
    #[serde(default)]
    access: ReportAccess,
    /// Optional Word-exported PDF to use as the reference instead of waiting for the Word worker.
    reference_pdf: Option<PathBuf>,
    /// Poll Fidelity Check until Microsoft Word finishes rendering or times out.
    #[serde(default)]
    wait: bool,
    /// Fidelity Check base URL (default `https://f-office.org`).
    #[serde(default = "default_report_endpoint")]
    endpoint: String,
}

/// The request of a call of `report` with `arguments`.
fn report_request(
    arguments: &ReportArguments,
    context: &Context,
) -> Result<ReportRequest, Failure> {
    Ok(ReportRequest {
        file: resolve(context, &arguments.file)?,
        pages: arguments.pages.clone(),
        note: arguments.note.clone(),
        access: arguments.access,
        reference_pdf: arguments
            .reference_pdf
            .as_deref()
            .map(|path| resolve(context, path))
            .transpose()?,
        wait: arguments.wait,
        endpoint: arguments.endpoint.clone(),
    })
}

/// `report`: uploads the file to Fidelity Check, with the HTTP client of `foffice`.
pub(crate) fn report(
    arguments: &ReportArguments,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Answer, Failure> {
    let done = report::execute(&report_request(arguments, context)?, context, notes)?;
    Answer::of(done, Vec::new())
}

/// `report` on a host that sends its HTTP requests: the exchange with Fidelity Check and its
/// first request.
fn start_report(
    arguments: &ReportArguments,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<(report::Exchange, HttpRequest), Failure> {
    report::Exchange::start(&report_request(arguments, context)?, context, notes)
}

/// The answer of `report` with `reply`.
pub(crate) fn report_answer(reply: ReportReply) -> Result<Answer, Failure> {
    Answer::of(crate::Done { reply, next: None }, Vec::new())
}

/// What a call of a base tool gives a host that sends its own HTTP requests.
#[derive(Debug)]
pub(crate) enum Called {
    /// The answer of the call, or its failure.
    Answered(Result<Answer, Failure>),
    /// The exchange of `report` with Fidelity Check, and the first request that the host sends.
    Exchanging(Box<report::Exchange>, HttpRequest),
}

/// Runs a call of `tool` with `arguments` on `context`, with its warnings and progress on
/// `notes`, for a host that sends the HTTP requests of the call: `report` gives its exchange
/// with Fidelity Check.
///
/// # Errors
///
/// The error of the arguments when they are not those of the tool; inside, the failure of the
/// call.
pub(crate) fn call(
    tool: DocumentTool,
    arguments: &serde_json::Map<String, serde_json::Value>,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Called, serde_json::Error> {
    let answer = match tool {
        DocumentTool::New => new(&NewArguments::deserialize(arguments)?, context, notes),
        DocumentTool::Read => read(ReadArguments::deserialize(arguments)?, context, notes),
        DocumentTool::Edit => edit(EditArguments::deserialize(arguments)?, context, notes),
        DocumentTool::Redline => redline(RedlineArguments::deserialize(arguments)?, context, notes),
        DocumentTool::Check => check(&CheckArguments::deserialize(arguments)?, context),
        DocumentTool::Diff => diff(&DiffArguments::deserialize(arguments)?, context, notes),
        DocumentTool::Convert => {
            convert(&ConvertArguments::deserialize(arguments)?, context, notes)
        }
        DocumentTool::Report => {
            let arguments = ReportArguments::deserialize(arguments)?;
            return Ok(match start_report(&arguments, context, notes) {
                Ok((exchange, request)) => Called::Exchanging(Box::new(exchange), request),
                Err(failure) => Called::Answered(Err(failure)),
            });
        }
    };
    Ok(Called::Answered(answer))
}

/// The paths of a call, as its arguments name them: the files that it reads, those of them that
/// may be folders, and the folders that it may write files into. A host without a file system
/// gives the call the files, the Word files under the folders that it reads, and the other paths
/// of the folders that it writes into.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CallPaths {
    /// The files that the call reads.
    pub(crate) reads: Vec<PathBuf>,
    /// The paths of `reads` that the call reads as a folder when one is there: it reads the
    /// files under it, at any depth, whose extension is one of `folder_extensions`.
    pub(crate) folder_reads: Vec<PathBuf>,
    /// The extensions of the files that the call reads in a folder, compared without case.
    pub(crate) folder_extensions: &'static [&'static str],
    /// The folders that the call may write files into; the folder of a file at the root of the
    /// store is the empty path.
    pub(crate) folders: Vec<PathBuf>,
}

impl CallPaths {
    /// The paths of a call that reads `reads` and writes into the folders `folders`.
    fn of(
        reads: impl IntoIterator<Item = PathBuf>,
        folders: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        Self {
            reads: reads.into_iter().collect(),
            folder_reads: Vec::new(),
            folder_extensions: &[],
            folders: folders.into_iter().collect(),
        }
    }
}

/// The folder of the file `path`: the empty path for a file at the root.
fn folder_of(path: &Path) -> PathBuf {
    path.parent().map_or_else(PathBuf::new, Path::to_path_buf)
}

impl DocumentTool {
    /// How a call of the tool with `arguments` stands to the layout of the pages, and so to the
    /// fonts. `convert` and `diff` draw pages, `read` with `pages` finds the blocks of the pages,
    /// and `edit` with `refresh_fields` takes the values of fields from the layout: they need
    /// it. `read` of the body, of its revisions or of its comments gives their pages and boxes,
    /// `edit` the pages that the edits changed, `redline` the page count of its file and
    /// `report` the page count that it sends, each only with the layout. `new`, `check` and
    /// `read` of the nodes of a part read no layout.
    ///
    /// # Errors
    ///
    /// When `arguments` are not the arguments of the tool, so that the call fails too.
    pub(crate) fn layout_need(
        self,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<LayoutNeed, serde_json::Error> {
        let needed = |required: bool| {
            if required {
                LayoutNeed::Required
            } else {
                LayoutNeed::Optional
            }
        };
        Ok(match self {
            Self::New => NewArguments::deserialize(arguments).map(|_| LayoutNeed::None)?,
            Self::Read => {
                let arguments = ReadArguments::deserialize(arguments)?;
                if arguments.part.is_some() {
                    LayoutNeed::None
                } else {
                    needed(arguments.pages.is_some())
                }
            }
            Self::Edit => needed(EditArguments::deserialize(arguments)?.refresh_fields),
            Self::Redline => {
                RedlineArguments::deserialize(arguments).map(|_| LayoutNeed::Optional)?
            }
            Self::Check => CheckArguments::deserialize(arguments).map(|_| LayoutNeed::None)?,
            Self::Diff => DiffArguments::deserialize(arguments).map(|_| LayoutNeed::Required)?,
            Self::Convert => {
                let arguments = ConvertArguments::deserialize(arguments)?;
                if matches!(arguments.to, ConvertTo::Docx) {
                    LayoutNeed::None
                } else {
                    LayoutNeed::Required
                }
            }
            Self::Report => {
                ReportArguments::deserialize(arguments).map(|_| LayoutNeed::Optional)?
            }
        })
    }

    /// Whether a call of the tool sends HTTP requests: `report` sends its file to Fidelity
    /// Check, and no other tool sends any.
    pub(crate) const fn sends_requests(self) -> bool {
        matches!(self, Self::Report)
    }

    /// The paths of a call of the tool with `arguments`.
    ///
    /// # Errors
    ///
    /// When `arguments` are not the arguments of the tool, so that the call fails too.
    pub(crate) fn paths(
        self,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<CallPaths, serde_json::Error> {
        Ok(match self {
            Self::New => {
                let arguments = NewArguments::deserialize(arguments)?;
                CallPaths::of([], [folder_of(&arguments.file)])
            }
            Self::Read => CallPaths::of([ReadArguments::deserialize(arguments)?.file], []),
            Self::Edit => {
                let arguments = EditArguments::deserialize(arguments)?;
                let folder = arguments.out.as_deref().map(folder_of);
                // The binary parts and the pictures that the list adds come from files.
                let named =
                    (f_office::edit::list_files(&arguments.edits).into_iter()).map(PathBuf::from);
                CallPaths::of(std::iter::once(arguments.file).chain(named), folder)
            }
            Self::Redline => {
                let arguments = RedlineArguments::deserialize(arguments)?;
                let folder = folder_of(&arguments.out);
                CallPaths::of([arguments.original, arguments.revised], [folder])
            }
            Self::Check => CallPaths::of([CheckArguments::deserialize(arguments)?.file], []),
            Self::Diff => {
                let arguments = DiffArguments::deserialize(arguments)?;
                CallPaths::of([arguments.before, arguments.after], arguments.outdir)
            }
            Self::Convert => {
                let arguments = ConvertArguments::deserialize(arguments)?;
                let folders = (arguments.out.as_deref().map(folder_of)).into_iter();
                let folder_reads = vec![arguments.file.clone()];
                CallPaths {
                    folder_reads,
                    folder_extensions: &WORD_EXTENSIONS,
                    ..CallPaths::of([arguments.file], folders.chain(arguments.outdir))
                }
            }
            Self::Report => {
                let arguments = ReportArguments::deserialize(arguments)?;
                let reads = std::iter::once(arguments.file).chain(arguments.reference_pdf);
                CallPaths::of(reads, [])
            }
        })
    }
}

/// A block of the result of a call after its reply, in order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Block {
    /// A file that the call wrote, by its path in the file store, with its media type.
    File {
        /// The path of the file.
        path: PathBuf,
        /// The media type of the file, such as `image/png`.
        media_type: &'static str,
    },
    /// A line of text, such as the label of the image after it.
    Text(String),
    /// A PNG image that the call drew.
    Png(Vec<u8>),
}

impl Block {
    /// The block of the file `path` of `media_type`.
    fn file(path: &Path, media_type: &'static str) -> Self {
        Self::File {
            path: path.to_path_buf(),
            media_type,
        }
    }

    /// The bytes that the block takes in a result: its path and media type, its text, or its
    /// image in base64.
    fn result_bytes(&self) -> usize {
        match self {
            Self::File { path, media_type } => path.as_os_str().len() + media_type.len(),
            Self::Text(text) => text.len(),
            Self::Png(png) => png.len().div_ceil(3).saturating_mul(4),
        }
    }
}

/// A warning of a call, as its result lists it.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct WarningLine {
    /// The warning's kind, such as `font-substituted`.
    kind: String,
    /// The input file that the warning is about, in a call that reads several, such as
    /// `convert` of a folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<PathBuf>,
    /// What happened.
    message: String,
    /// How many times it came, in the file when it names one.
    count: u32,
}

impl WarningLine {
    /// The warning of `kind` that `text` says about `file`, which came `count` times.
    pub(crate) fn new(
        kind: &str,
        file: Option<&Path>,
        text: &dyn std::fmt::Display,
        count: u32,
    ) -> Self {
        Self {
            kind: kind.to_owned(),
            file: file.map(Path::to_path_buf),
            message: text.to_string(),
            count,
        }
    }
}

/// The warnings of a call, in the order in which each first came, as the notes of a front end
/// that shows no progress: a warning that came before, of the same kind, file and text, adds its
/// count to that one.
impl Notes for Vec<WarningLine> {
    fn warning(&mut self, kind: &str, text: &dyn std::fmt::Display, count: u32) {
        add_warning(self, WarningLine::new(kind, None, text, count));
    }

    fn file_warning(&mut self, file: &Path, kind: &str, text: &dyn std::fmt::Display, count: u32) {
        add_warning(self, WarningLine::new(kind, Some(file), text, count));
    }
}

/// Adds `line` to `lines`, or its count to the line of the same kind, file and text.
fn add_warning(lines: &mut Vec<WarningLine>, line: WarningLine) {
    let same = |known: &&mut WarningLine| {
        known.kind == line.kind && known.file == line.file && known.message == line.message
    };
    match lines.iter_mut().find(same) {
        Some(known) => known.count = known.count.saturating_add(line.count),
        None => lines.push(line),
    }
}

/// What one image of a result shows, in the order of the images.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct ImageLabel {
    /// The page, from 1.
    pub(crate) page: usize,
    /// The changed region of the page, from 1, for an image of diff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) region: Option<usize>,
}

/// What a call gives before its result is made: the reply as JSON, the next step and the
/// blocks of its images, texts or files.
#[derive(Debug)]
pub(crate) struct Answer {
    /// The command reply.
    reply: serde_json::Value,
    /// The next step.
    next: Option<Next>,
    /// The blocks, in order.
    blocks: Vec<Block>,
    /// What each image block shows, in order.
    images: Vec<ImageLabel>,
}

/// The result of a call that succeeded, before a front end gives it in its own form.
#[derive(Debug)]
pub(crate) struct CallResult {
    /// The structured content: the reply, the warnings, the next step and what each image
    /// shows.
    pub(crate) structured: serde_json::Value,
    /// The structured content as JSON text, the first block of the result.
    pub(crate) json: String,
    /// The blocks after it, in order.
    pub(crate) blocks: Vec<Block>,
}

impl Answer {
    /// The answer of the reply and next step of `done`, with `blocks`.
    ///
    /// # Errors
    ///
    /// When the reply does not serialize, which no command reply does.
    pub(crate) fn of<R: Serialize>(
        done: crate::Done<R>,
        blocks: Vec<Block>,
    ) -> Result<Self, Failure> {
        Ok(Self {
            reply: serde_json::to_value(&done.reply).map_err(|error| {
                Failure::new(
                    ErrorKind::Render,
                    format!(
                        "the reply cannot be written as JSON: {error}: report this fault of foffice"
                    ),
                )
            })?,
            next: done.next,
            blocks,
            images: Vec::new(),
        })
    }

    /// The answer with `images`, what each image block shows, in order.
    pub(crate) fn with_images(self, images: Vec<ImageLabel>) -> Self {
        Self { images, ..self }
    }

    /// The result: the structured content (the reply, the warnings, the next step and what each
    /// image shows), the same JSON as text, and the blocks.
    ///
    /// # Errors
    ///
    /// A failure of [`ErrorKind::LimitExceeded`] when the result is above
    /// [`MAX_RESULT_BYTES`].
    pub(crate) fn finish(self, warnings: Vec<WarningLine>) -> Result<CallResult, Failure> {
        let mut structured = self.reply;
        if let serde_json::Value::Object(fields) = &mut structured {
            let warnings = serde_json::to_value(warnings).unwrap_or_default();
            fields.insert("warnings".to_owned(), warnings);
            if let Some(next) = &self.next {
                fields.insert("next".to_owned(), next.tool_call().into());
            }
            if !self.images.is_empty() {
                let images = serde_json::to_value(&self.images).unwrap_or_default();
                fields.insert("images".to_owned(), images);
            }
        }
        let json = structured.to_string();
        let bytes = (self.blocks.iter()).fold(2 * json.len(), |sum, block| {
            sum.saturating_add(block.result_bytes())
        });
        if bytes > MAX_RESULT_BYTES {
            return Err(Failure::of(
                ErrorKind::LimitExceeded,
                vec![text(format!(
                    "the result of {bytes} bytes is above the limit of {MAX_RESULT_BYTES} bytes: \
                     ask for fewer pages, a lower \"dpi\" or a lower \"max_regions\""
                ))],
            ));
        }
        Ok(CallResult {
            structured,
            json,
            blocks: self.blocks,
        })
    }
}
