//! Parallel batch conversion for `foffice convert a.docx b.docx dir/ --to pdf --jobs N --outdir DIR`.

use std::collections::HashSet;
use std::fmt::Display;
use std::num::{NonZeroU32, NonZeroUsize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::args::{ConvertArgs, MarkupArg, OutputKind, PageRange};
use crate::context::Context;
use crate::convert::{
    ConvertReply, ConvertRequest, WrittenFile, print, validate_output_options, write_docx,
    write_page_images, write_pdf,
};
use crate::document;
use crate::failure::{Choice, ErrorKind, Failure, Piece, text};
use crate::files::{prepare_outputs, stem};
use crate::limits::{MAX_DPI, check_dpi};
use crate::output::{Notes, Out};
use crate::store::FileStore;

/// The extensions of the Word files that a walk of an input folder takes, compared without case.
pub(crate) const WORD_EXTENSIONS: [&str; 4] = ["docx", "dotx", "docm", "doc"];

/// Options shared by CLI and MCP batch conversions.
pub(crate) struct BatchOptions<'a> {
    pub(crate) inputs: &'a [PathBuf],
    pub(crate) to: OutputKind,
    pub(crate) outdir: &'a Path,
    pub(crate) has_out: bool,
    /// Whether the call names a region, which is a part of one page of one file.
    pub(crate) has_region: bool,
    pub(crate) jobs: Option<NonZeroUsize>,
    pub(crate) pages: Option<PageRange>,
    pub(crate) dpi: Option<NonZeroU32>,
    pub(crate) markup_mode: MarkupArg,
    pub(crate) overwrite: bool,
}

/// One planned conversion job in deterministic input order.
struct BatchJob {
    input: PathBuf,
    out_dir: PathBuf,
    unique_stem: String,
    pdf_path: Option<PathBuf>,
}

/// The warnings of one job, which reads one file, kept until the batch ends so that parallel
/// threads never interleave output: each warning once, in the order in which it first came, with
/// the counts of its repeats, such as those of the pages of the file, added up.
#[derive(Default)]
struct BufferedNotes {
    warnings: Vec<(String, String, u32)>,
}

impl Notes for BufferedNotes {
    fn warning(&mut self, kind: &str, text: &dyn Display, count: u32) {
        let text = text.to_string();
        let same = |(known_kind, known_text, _): &&mut (String, String, u32)| {
            known_kind == kind && *known_text == text
        };
        match self.warnings.iter_mut().find(same) {
            Some((_, _, known)) => *known = known.saturating_add(count),
            None => self.warnings.push((kind.to_owned(), text, count)),
        }
    }
}

/// Completed outcome of one batch job.
struct JobOutcome {
    /// The file that the job read.
    input: PathBuf,
    notes: BufferedNotes,
    result: Result<(usize, Vec<WrittenFile>), Failure>,
}

/// Runs batch conversion across multiple files and/or recursively walked directories, sharing
/// the loaded [`Context`] (configuration + `FontDatabase`) across `--jobs N` worker threads.
///
/// # Errors
///
/// When options conflict (such as `--out` with multiple inputs), an input or output path is
/// disallowed, no Word files are found, an output exists without `--overwrite`, or any input
/// fails to open or render.
pub(crate) fn run_batch(
    args: &ConvertArgs,
    context: &Context,
    out: &mut Out<'_>,
) -> Result<(), Failure> {
    let options = BatchOptions {
        inputs: &args.file,
        to: args.to,
        outdir: &args.outdir,
        has_out: args.out.is_some(),
        has_region: args.region.is_some(),
        jobs: args.jobs,
        pages: args.pages,
        dpi: args.dpi,
        markup_mode: args.markup_mode,
        overwrite: args.overwrite,
    };
    let (reply, failures) = execute_batch_outcomes(&options, context, out)?;
    if !reply.files.is_empty() {
        print(&reply, out);
    }
    let mut iter = failures.into_iter();
    if let Some(first) = iter.next() {
        for extra in iter {
            out.error(&extra);
        }
        return Err(first);
    }
    Ok(())
}

/// Runs batch conversion and returns the ordered [`ConvertReply`] for callers such as MCP.
///
/// # Errors
///
/// When validation, discovery, output checks, or any file conversion fails.
pub(crate) fn execute_batch(
    options: &BatchOptions<'_>,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<ConvertReply, Failure> {
    let (reply, failures) = execute_batch_outcomes(options, context, notes)?;
    if let Some(first) = failures.into_iter().next() {
        return Err(first);
    }
    Ok(reply)
}

fn execute_batch_outcomes(
    options: &BatchOptions<'_>,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<(ConvertReply, Vec<Failure>), Failure> {
    validate_batch_options(options)?;
    context.files().check_allowed(options.outdir)?;

    let discovered = discover_inputs(options.inputs, context)?;
    let jobs = plan_jobs(&discovered, options.outdir, options.to);
    prepare_batch_outputs(context.files(), &jobs, options.outdir, options.overwrite)?;

    // Warm configuration and FontDatabase once on the main thread before fanning out.
    let _ = context.layered()?;
    let _ = context.fonts(notes)?;

    let outcomes = execute_jobs_parallel(&jobs, options, context);
    Ok(collect_outcomes(outcomes, options.to, notes))
}

fn validate_batch_options(options: &BatchOptions<'_>) -> Result<(), Failure> {
    if options.has_out {
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                Piece::Choice(Choice::Out),
                text(
                    " names one output file and cannot be used with multiple inputs or a folder: \
                     use ",
                ),
                Piece::Choice(Choice::Outdir),
                text(" DIR"),
            ],
        ));
    }
    if options.has_region {
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                Piece::Choice(Choice::Region),
                text(
                    " is a part of one page of one file, and cannot be used with multiple inputs \
                     or a folder: give one file",
                ),
            ],
        ));
    }
    validate_output_options(options.to, options.pages, options.dpi, options.has_out)?;
    if let Some(dpi) = options.dpi {
        check_dpi(dpi, MAX_DPI)?;
    }
    Ok(())
}

/// Discovers `(input_path, relative_output_dir)` pairs in deterministic sorted order.
fn discover_inputs(
    inputs: &[PathBuf],
    context: &Context,
) -> Result<Vec<(PathBuf, PathBuf)>, Failure> {
    let multi_root = inputs.len() > 1;
    let mut found = Vec::new();
    for input in inputs {
        context.files().check_allowed(input)?;
        if context.files().is_folder(input) {
            let root_prefix = if multi_root {
                input.file_name().map_or_default(PathBuf::from)
            } else {
                PathBuf::new()
            };
            walk_word_dir(input, &root_prefix, context, &mut found)?;
        } else {
            found.push((input.clone(), PathBuf::new()));
        }
    }
    if found.is_empty() {
        return Err(Failure::new(
            ErrorKind::InputUnreadable,
            "no .docx, .doc, .dotx, or .docm files found in the given folder(s)",
        ));
    }
    Ok(found)
}

/// Adds the Word files under the folder `dir` of the file store, at any depth, to `out`, each
/// with its folder under the input folder, `rel_dir` for the files in `dir`: the entries of a
/// folder in the order of their names, and the files under a folder in it at its place.
fn walk_word_dir(
    dir: &Path,
    rel_dir: &Path,
    context: &Context,
    out: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), Failure> {
    let mut entries = context.files().list(dir).map_err(|error| {
        Failure::new(
            ErrorKind::InputUnreadable,
            format!("cannot read {}: {error}", dir.display()),
        )
    })?;
    entries.sort_by(|first, second| first.name.cmp(&second.name));

    for entry in entries {
        let path = dir.join(&entry.name);
        if entry.folder {
            let child_rel = rel_dir.join(&entry.name);
            walk_word_dir(&path, &child_rel, context, out)?;
        } else if is_word_file(&path) {
            context.files().check_allowed(&path)?;
            out.push((path, rel_dir.to_path_buf()));
        }
    }
    Ok(())
}

fn is_word_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if name.starts_with("~$") {
        return false;
    }
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            WORD_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

/// Allocates deterministic, collision-free output stems and PDF paths across the whole batch.
fn plan_jobs(discovered: &[(PathBuf, PathBuf)], outdir: &Path, to: OutputKind) -> Vec<BatchJob> {
    let mut used_keys: HashSet<String> = HashSet::new();
    let mut jobs = Vec::with_capacity(discovered.len());
    for (input, rel_dir) in discovered {
        let job_dir = if rel_dir.as_os_str().is_empty() {
            outdir.to_path_buf()
        } else {
            outdir.join(rel_dir)
        };
        let base_stem = stem(input);
        let unique_stem = allocate_unique_stem(rel_dir, &base_stem, &mut used_keys);
        let pdf_path = match to {
            OutputKind::Pdf => Some(job_dir.join(format!("{unique_stem}.pdf"))),
            OutputKind::Docx => Some(job_dir.join(format!("{unique_stem}.docx"))),
            OutputKind::Png => None,
        };
        jobs.push(BatchJob {
            input: input.clone(),
            out_dir: job_dir,
            unique_stem,
            pdf_path,
        });
    }
    jobs
}

fn allocate_unique_stem(
    rel_dir: &Path,
    base_stem: &str,
    used_keys: &mut HashSet<String>,
) -> String {
    let prefix = rel_dir.to_string_lossy().to_ascii_lowercase();
    let base_key = format!("{prefix}/{base_stem}").to_ascii_lowercase();
    if used_keys.insert(base_key) {
        return base_stem.to_owned();
    }
    for suffix in 2_usize.. {
        let candidate = format!("{base_stem} ({suffix})");
        let key = format!("{prefix}/{candidate}").to_ascii_lowercase();
        if used_keys.insert(key) {
            return candidate;
        }
    }
    base_stem.to_owned()
}

fn prepare_batch_outputs(
    files: &dyn FileStore,
    jobs: &[BatchJob],
    outdir: &Path,
    overwrite: bool,
) -> Result<(), Failure> {
    let pdf_paths: Vec<PathBuf> = jobs.iter().filter_map(|job| job.pdf_path.clone()).collect();
    if !pdf_paths.is_empty() {
        prepare_outputs(files, &pdf_paths, outdir, overwrite)?;
    }
    let mut created_dirs: HashSet<&Path> = HashSet::new();
    for job in jobs {
        if created_dirs.insert(job.out_dir.as_path()) {
            files.create_folder(&job.out_dir).map_err(|error| {
                Failure::new(
                    ErrorKind::OutputUnwritable,
                    format!("cannot create {}: {error}", job.out_dir.display()),
                )
            })?;
        }
    }
    Ok(())
}

fn execute_jobs_parallel(
    jobs: &[BatchJob],
    options: &BatchOptions<'_>,
    context: &Context,
) -> Vec<JobOutcome> {
    let worker_count = options
        .jobs
        .map_or_else(
            || std::thread::available_parallelism().map_or(1, NonZeroUsize::get),
            NonZeroUsize::get,
        )
        .min(jobs.len())
        .max(1);

    let next_index = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<JobOutcome>>> = Mutex::new((0..jobs.len()).map(|_| None).collect());

    let work = || {
        loop {
            let idx = next_index.fetch_add(1, Ordering::Relaxed);
            let Some(job) = jobs.get(idx) else {
                break;
            };
            let outcome = run_one_job(job, options, context);
            if let Ok(mut guard) = slots.lock()
                && let Some(slot) = guard.get_mut(idx)
            {
                *slot = Some(outcome);
            }
        }
    };
    std::thread::scope(|scope| {
        let mut spawned = 0_usize;
        for _ in 0..worker_count {
            if std::thread::Builder::new()
                .spawn_scoped(scope, work)
                .is_err()
            {
                break;
            }
            spawned += 1;
        }
        // Where no thread can start, such as in WebAssembly in a page, this thread does every
        // job.
        if spawned == 0 {
            work();
        }
    });

    match slots.into_inner() {
        Ok(entries) => entries.into_iter().flatten().collect(),
        Err(poisoned) => poisoned.into_inner().into_iter().flatten().collect(),
    }
}

fn run_one_job(job: &BatchJob, options: &BatchOptions<'_>, context: &Context) -> JobOutcome {
    let mut notes = BufferedNotes::default();
    let result = convert_one_job(job, options, context, &mut notes);
    JobOutcome {
        input: job.input.clone(),
        notes,
        result,
    }
}

fn convert_one_job(
    job: &BatchJob,
    options: &BatchOptions<'_>,
    context: &Context,
    notes: &mut BufferedNotes,
) -> Result<(usize, Vec<WrittenFile>), Failure> {
    let request = ConvertRequest {
        file: job.input.clone(),
        to: options.to,
        out: job.pdf_path.clone(),
        outdir: Some(job.out_dir.clone()),
        pages: options.pages,
        dpi: options.dpi,
        region: None,
        markup_mode: options.markup_mode,
        overwrite: options.overwrite,
    };
    if options.to == OutputKind::Docx {
        let files = write_docx(&request, &job.out_dir, &job.unique_stem, context, notes)?;
        return Ok((0, files));
    }
    let document =
        document::open_with_markup(&job.input, options.markup_mode.into(), context, notes)?;
    let files = match options.to {
        OutputKind::Pdf => write_pdf(
            &document,
            &request,
            &job.out_dir,
            &job.unique_stem,
            context,
            notes,
        )?,
        OutputKind::Png => write_page_images(
            &document,
            &request,
            (&job.out_dir, &job.unique_stem),
            context,
            notes,
        )?,
        OutputKind::Docx => Vec::new(),
    };
    Ok((document.page_count(), files))
}

fn collect_outcomes(
    outcomes: Vec<JobOutcome>,
    to: OutputKind,
    notes: &mut dyn Notes,
) -> (ConvertReply, Vec<Failure>) {
    let mut total_pages: usize = 0;
    let mut written_files: Vec<WrittenFile> = Vec::new();
    let mut failures: Vec<Failure> = Vec::new();

    for outcome in outcomes {
        for (kind, text, count) in &outcome.notes.warnings {
            notes.file_warning(&outcome.input, kind, text, *count);
        }
        match outcome.result {
            Ok((pages, files)) => {
                total_pages = total_pages.saturating_add(pages);
                written_files.extend(files);
            }
            Err(failure) => failures.push(failure),
        }
    }

    let reply = ConvertReply {
        page_count: total_pages,
        files: written_files,
        pages: Vec::new(),
        to,
    };
    (reply, failures)
}
