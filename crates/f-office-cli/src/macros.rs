//! `foffice macros`: `inspect` says what the macros of a Word or Excel file are (**Macro
//! inspection**), without running one, and [`execution`] runs one on a Word document.

mod execution;

use std::path::{Path, PathBuf};

use f_office_macros::{Engine, Inspection, Limits, MAX_INPUT_BYTES, MacroError, TypeLibraries};
use serde::Serialize;

use crate::args::{MacrosArgs, MacrosCommand, MacrosInspectArgs};
use crate::context::Context;
use crate::document;
use crate::failure::{ErrorKind, Failure};
use crate::output::{Format, Out, escaped, shell_word};

/// The name of the macro engine's file beside the `foffice` program.
const ENGINE_FILE: &str = "visualblood.wasm";

/// The reply of `macros inspect` (**Command reply**).
#[derive(Debug, Serialize)]
struct InspectReply {
    /// The file.
    file: PathBuf,
    /// What its macros are.
    #[serde(flatten)]
    inspection: Inspection,
}

/// What kind of item one line of `macros inspect` reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineKind {
    Module,
    Macro,
    Event,
    Capability,
    CompileError,
}

impl LineKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Macro => "macro",
            Self::Event => "event",
            Self::Capability => "capability",
            Self::CompileError => "compile-error",
        }
    }
}

/// One line of the output: a module, a macro, an event or a remark.
struct Line {
    kind: LineKind,
    module: String,
    name: String,
    detail: String,
}

/// Runs `foffice macros`.
///
/// # Errors
///
/// When the file or the engine cannot be read, or the file holds no macros that the engine reads.
pub(crate) fn run(args: &MacrosArgs, context: &Context, out: &mut Out<'_>) -> Result<(), Failure> {
    match &args.command {
        MacrosCommand::Inspect(args) => inspect(args, context, out),
        MacrosCommand::Run(args) => execution::run(args, context, out),
    }
}

fn inspect(args: &MacrosInspectArgs, context: &Context, out: &mut Out<'_>) -> Result<(), Failure> {
    let bytes = read(&args.file, context)?;
    let inspection = engine(args.engine.as_deref(), context)?
        .inspect_office(&bytes, TypeLibraries::WordAndExcel, &Limits::default())
        .map_err(|error| unread(&args.file, &error))?;
    let reply = InspectReply {
        file: args.file.clone(),
        inspection,
    };
    print(&reply, out);
    Ok(())
}

/// The bytes of `file`, at most one more than the macro engine takes, so that the engine refuses a
/// larger file by its size.
fn read(file: &Path, context: &Context) -> Result<Vec<u8>, Failure> {
    context.files().check_allowed(file)?;
    let limit = u64::try_from(MAX_INPUT_BYTES).unwrap_or(u64::MAX);
    document::read_at_most(file, limit, context)
}

/// The macro engine of the file `given`, or of the file beside this program.
fn engine(given: Option<&Path>, context: &Context) -> Result<Engine, Failure> {
    let file = match given {
        Some(file) => {
            context.files().check_allowed(file)?;
            file.to_path_buf()
        }
        None => beside_program()?,
    };
    let failed = |reason: &dyn std::fmt::Display| {
        Failure::new(
            ErrorKind::Macros,
            format!(
                "{}: {reason}: give the file {ENGINE_FILE} of Visual Blood's commit {} with \
                 --engine",
                file.display(),
                f_office_macros::ENGINE_COMMIT
            ),
        )
    };
    let bytes = std::fs::read(&file).map_err(|error| failed(&error))?;
    Engine::load(&bytes).map_err(|error| failed(&error))
}

/// The place of the engine's file beside this program.
fn beside_program() -> Result<PathBuf, Failure> {
    match std::env::current_exe() {
        Ok(program) => Ok(program.with_file_name(ENGINE_FILE)),
        Err(error) => Err(Failure::new(
            ErrorKind::Macros,
            format!("foffice does not find its own folder: {error}: name the engine with --engine"),
        )),
    }
}

/// The failure of a file whose macros the engine did not read.
fn unread(file: &Path, error: &MacroError) -> Failure {
    let fix = match error {
        MacroError::NoMacros => "give a .docm, .dotm, .xlsm or .xlam file that holds macros",
        MacroError::InputTooLarge { .. } => {
            "take the part vbaProject.bin out of the file and give that"
        }
        _ => "check that Word or Excel opens the file and shows its macros",
    };
    Failure::new(
        ErrorKind::Macros,
        format!("{}: {}: {fix}", file.display(), shown(&error.to_string())),
    )
}

/// `text` of a macro project on one line, with each control character escaped, so that a file cannot
/// steer the terminal.
fn shown(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for character in escaped(text).chars() {
        if character.is_control() {
            shown.extend(character.escape_default());
        } else {
            shown.push(character);
        }
    }
    shown
}

/// The lines of `inspection`: its modules, its macros, the procedures that an event starts, the
/// places that ask for the computer, and why it does not compile.
fn lines(inspection: &Inspection) -> Vec<Line> {
    let mut lines: Vec<Line> = (inspection.modules.iter())
        .map(|module| Line {
            kind: LineKind::Module,
            module: module.name.clone(),
            name: String::new(),
            detail: match &module.host_type {
                Some(host_type) => format!("{} {host_type}", module.kind),
                None => module.kind.clone(),
            },
        })
        .collect();
    if let Some(program) = &inspection.program_info {
        lines.extend(program.macros.iter().map(|procedure| Line {
            kind: LineKind::Macro,
            module: procedure.module.clone(),
            name: procedure.name.clone(),
            detail: format!(
                "{}, parameters: {}",
                if procedure.is_function {
                    "Function"
                } else {
                    "Sub"
                },
                procedure.arity
            ),
        }));
        lines.extend(program.handlers.iter().map(|handler| Line {
            kind: LineKind::Event,
            module: handler.module.clone(),
            name: handler.proc_name.clone(),
            detail: format!("{} {}", handler.source, handler.event),
        }));
        lines.extend(program.capabilities.iter().map(|capability| Line {
            kind: LineKind::Capability,
            module: capability.module.clone(),
            name: capability.kind.clone(),
            detail: format!("line {}: {}", capability.line, capability.detail),
        }));
    }
    lines.extend((inspection.compile_diagnostics.iter()).map(|text| Line {
        kind: LineKind::CompileError,
        module: String::new(),
        name: String::new(),
        detail: text.clone(),
    }));
    lines
}

/// Writes the reply in the format of `out`.
fn print(reply: &InspectReply, out: &mut Out<'_>) {
    let inspection = &reply.inspection;
    match out.format {
        Format::Json => out.reply(reply),
        Format::Quiet => {
            for procedure in (inspection.program_info.iter()).flat_map(|program| &program.macros) {
                out.data(format_args!("{}.{}", procedure.module, procedure.name));
            }
        }
        Format::Agent => {
            out.data("kind\tmodule\tname\tdetail");
            for line in lines(inspection) {
                out.data(format_args!(
                    "{}\t{}\t{}\t{}",
                    line.kind.label(),
                    shown(&line.module),
                    shown(&line.name),
                    shown(&line.detail)
                ));
            }
        }
        Format::Human => print_human(inspection, out),
    }
    if !inspection.view_locked {
        let file = shell_word(&reply.file);
        out.next(format_args!(
            "foffice macros inspect {file} --json  # with the source of each module"
        ));
    }
}

/// Writes the project, then each line with its kind first.
fn print_human(inspection: &Inspection, out: &mut Out<'_>) {
    let p = out.palette();
    let lock = if inspection.view_locked {
        ", source locked by its author"
    } else {
        ""
    };
    out.data(format_args!(
        "{}{lock}",
        p.bold(format_args!("project {}", shown(&inspection.project_name)))
    ));
    for line in lines(inspection) {
        let place = [&line.module, &line.name]
            .into_iter()
            .filter(|part| !part.is_empty())
            .map(|part| shown(part))
            .collect::<Vec<_>>()
            .join(".");
        let label = line.kind.label();
        let kind = match line.kind {
            LineKind::Capability | LineKind::CompileError => p.warning(label),
            LineKind::Module | LineKind::Macro | LineKind::Event => p.accent(label),
        };
        let space = if place.is_empty() { "" } else { " " };
        out.data(format_args!(
            "{kind} {place}{space}{}",
            p.dim(format_args!("({})", shown(&line.detail)))
        ));
    }
}

#[cfg(test)]
mod tests;
