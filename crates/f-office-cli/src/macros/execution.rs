//! `foffice macros run`: one macro of a Word document, run in the macro engine's sandbox on the
//! document editor, and the document that it leaves.

use std::path::{Path, PathBuf};
use std::time::Duration;

use f_office_docs::editor::{DocumentEditor, OpenError};
use f_office_macros::{Limits, MacroError, Outcome, Policy, Status};
use f_office_macros_word::{RunOptions, run_macro};
use serde::Serialize;

use super::{engine, read, shown, unread};
use crate::args::{MacrosRunArgs, RunPolicy};
use crate::context::Context;
use crate::failure::{Choice, ErrorKind, Failure};
use crate::files::{check_new, write_new};
use crate::next::Next;
use crate::output::{Format, Out, escaped, shell_word};

/// The engine's code of a run that used up its instructions.
const TOO_MANY_INSTRUCTIONS: &str = "VB5002";
/// The engine's code of a run that asked the host too often.
const TOO_MANY_REQUESTS: &str = "VB5006";

/// The error that ended a macro.
#[derive(Debug, Serialize)]
struct MacroFault {
    /// The engine's code.
    code: Option<String>,
    /// The line of the module, from 1.
    line: Option<u32>,
    /// The number of the VBA error, `Err.Number`.
    vba_number: Option<i32>,
    /// The engine's text.
    message: String,
}

/// The reply of `macros run` (**Command reply**).
#[derive(Debug, Serialize)]
struct RunReply {
    /// The file with the macro.
    file: PathBuf,
    /// The macro, as the call named it.
    entry: String,
    /// How the macro ended: `finished`, `vba-error`, `stopped`, `unsupported` or `invalid`.
    status: &'static str,
    /// What `Debug.Print` wrote.
    output: String,
    /// The value of a `Function`, as a text.
    value: Option<String>,
    /// The error that ended the macro.
    error: Option<MacroFault>,
    /// Whether the macro edited the document.
    edited: bool,
    /// The file that the call wrote.
    out: Option<PathBuf>,
}

/// Runs `foffice macros run`. The reply of a macro that did not finish is printed too, since it
/// holds what the macro wrote before.
///
/// # Errors
///
/// When a file cannot be read, the engine does not load, the macro does not finish, or `--out`
/// cannot be written. The call then writes no file.
pub(super) fn run(
    args: &MacrosRunArgs,
    context: &Context,
    out: &mut Out<'_>,
) -> Result<(), Failure> {
    let target = args.out.as_deref().filter(|_| !args.dry_run);
    check_target(target, args.overwrite, context)?;
    let bytes = read(&args.file, context)?;
    let engine = engine(args.engine.as_deref(), context)?;
    let mut editor =
        DocumentEditor::from_docx_bytes(&bytes).map_err(|error| unopened(&args.file, &error))?;
    let arguments: Vec<&str> = args.arguments.iter().map(String::as_str).collect();
    let run = run_macro(
        &engine,
        &bytes,
        &mut editor,
        &args.entry,
        &arguments,
        options(args),
    );
    let outcome = (run.outcome).map_err(|error| ended(&args.file, &error))?;
    let mut reply = reply(args, outcome, run.edited);
    if let Some(failure) = failure(&reply) {
        print(&reply, out);
        return Err(failure);
    }
    if let Some(path) = target {
        let docx = if run.edited { saved(&editor)? } else { bytes };
        write_new(context.files(), path, &docx, Choice::Out)?;
        crate::desktop_bridge::notify_file_written("macros run", path);
        reply.out = Some(path.to_path_buf());
    }
    print(&reply, out);
    if let Some(file) = reply.out {
        out.next(Next::Read { file }.command_line());
    }
    Ok(())
}

/// Checks that the call may write `target`. The new file holds macros, and `.docx` and `.dotx` are
/// the names of Word's file types without macros.
fn check_target(target: Option<&Path>, overwrite: bool, context: &Context) -> Result<(), Failure> {
    let Some(path) = target else {
        return Ok(());
    };
    context.files().check_allowed(path)?;
    let extension = path.extension().unwrap_or_default();
    if ["docx", "dotx"]
        .iter()
        .any(|no_macros| extension.eq_ignore_ascii_case(no_macros))
    {
        return Err(Failure::new(
            ErrorKind::Usage,
            format!(
                "{}: the new file keeps its macros, and this is the name of a file type without \
                 macros: give --out a name that ends in .docm or .dotm",
                path.display()
            ),
        ));
    }
    check_new(context.files(), path, overwrite, Choice::Out)
}

/// How the macro runs.
fn options(args: &MacrosRunArgs) -> RunOptions {
    let mut limits = Limits::default();
    limits.engine_time = Duration::from_secs(args.max_seconds);
    limits.instructions = args.max_instructions;
    limits.host_requests = args.max_requests;
    let mut options = RunOptions::default();
    options.limits = limits;
    options.policy = match args.policy {
        RunPolicy::DocumentOnly => Policy::DocumentOnly,
        RunPolicy::SafeReadOnly => Policy::SafeReadOnly,
    };
    options
}

/// The document of `editor` as a file, which F-Office opens again.
fn saved(editor: &DocumentEditor) -> Result<Vec<u8>, Failure> {
    let failed = |reason: &dyn std::fmt::Display| {
        Failure::new(
            ErrorKind::EditNotMade,
            format!("the document after the macro: {reason}: nothing was written"),
        )
    };
    let docx = editor.save().map_err(|error| failed(&error))?;
    DocumentEditor::from_docx_bytes(&docx).map_err(|error| failed(&error))?;
    Ok(docx)
}

/// The failure of a file that the document editor does not open.
fn unopened(file: &Path, error: &OpenError) -> Failure {
    match error {
        OpenError::Read(error) => Failure::of_package(file, error),
        _ => Failure::new(
            ErrorKind::NotDocx,
            format!("{}: {error}: give a Word file", file.display()),
        ),
    }
}

/// The failure of a run to which the engine gave no end.
fn ended(file: &Path, error: &MacroError) -> Failure {
    match error {
        MacroError::TimeExceeded => Failure::new(
            ErrorKind::Macros,
            format!(
                "{}: {error}: no file was written; give it more time with --max-seconds",
                file.display()
            ),
        ),
        _ => unread(file, error),
    }
}

/// The reply to `args` of a macro that ended with `outcome`, before a file is written.
fn reply(args: &MacrosRunArgs, outcome: Outcome, edited: bool) -> RunReply {
    let status = match outcome.status {
        Status::Finished => "finished",
        Status::VbaError => "vba-error",
        Status::Unsupported => "unsupported",
        Status::Invalid => "invalid",
        _ => "stopped",
    };
    let error = (outcome.status != Status::Finished).then(|| {
        let fault = outcome.error;
        MacroFault {
            code: fault.as_ref().map(|fault| fault.code.clone()),
            line: fault.as_ref().and_then(|fault| fault.line),
            vba_number: fault.and_then(|fault| fault.vba_number),
            message: outcome.diagnostics.trim_end().to_owned(),
        }
    });
    RunReply {
        file: args.file.clone(),
        entry: args.entry.clone(),
        status,
        output: outcome.output,
        value: outcome.value.map(|value| value.text),
        error,
        edited,
        out: None,
    }
}

/// The failure of a macro that did not finish.
fn failure(reply: &RunReply) -> Option<Failure> {
    let error = reply.error.as_ref()?;
    let fix = match (reply.status, error.code.as_deref()) {
        ("invalid", _) => format!(
            "; foffice macros inspect {} lists the macros and their parameters",
            shell_word(&reply.file)
        ),
        (_, Some(TOO_MANY_INSTRUCTIONS)) => "; allow it more with --max-instructions".to_owned(),
        (_, Some(TOO_MANY_REQUESTS)) => "; allow it more with --max-requests".to_owned(),
        _ => String::new(),
    };
    Some(Failure::new(
        ErrorKind::Macros,
        format!(
            "{}: the macro {} did not finish: {}: no file was written{fix}",
            reply.file.display(),
            shown(&reply.entry),
            shown(&error.message)
        ),
    ))
}

/// Writes the reply in the format of `out`. The JSON output holds the macro's text as it is, and
/// each other output shows it with [`shown`].
fn print(reply: &RunReply, out: &mut Out<'_>) {
    let lines = reply.output.lines().map(shown);
    match out.format {
        Format::Json => out.reply(reply),
        Format::Quiet => lines
            .chain(reply.value.as_deref().map(shown))
            .for_each(|line| out.data(line)),
        Format::Agent => {
            out.data("kind\ttext");
            lines.for_each(|line| out.data(format_args!("output\t{line}")));
            print_agent(reply, out);
        }
        Format::Human => {
            lines.for_each(|line| out.data(line));
            print_human(reply, out);
        }
    }
}

/// Writes what the reply holds beside the macro's output, each line with its kind first.
fn print_agent(reply: &RunReply, out: &mut Out<'_>) {
    if let Some(value) = &reply.value {
        out.data(format_args!("value\t{}", shown(value)));
    }
    out.data(format_args!("status\t{}", reply.status));
    out.data(format_args!("edited\t{}", reply.edited));
    if let Some(path) = &reply.out {
        out.data(format_args!("out\t{}", escaped(&path.to_string_lossy())));
    }
}

/// Writes the value of the macro and, when it finished, what became of the document.
fn print_human(reply: &RunReply, out: &mut Out<'_>) {
    let p = out.palette();
    if let Some(value) = &reply.value {
        out.data(format_args!("{} {}", p.accent("value"), shown(value)));
    }
    if reply.error.is_some() {
        return;
    }
    let edits = if reply.edited {
        "the macro edited the document"
    } else {
        "the macro edited nothing"
    };
    match &reply.out {
        Some(path) => out.data(format_args!(
            "{} {}  {}",
            p.success("wrote"),
            p.success(path.display()),
            p.dim(edits)
        )),
        None => out.data(format_args!(
            "{} {edits}, nothing written",
            p.warning("dry run:")
        )),
    }
}

#[cfg(test)]
mod tests;
