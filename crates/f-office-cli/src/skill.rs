//! `foffice skill` (**Skill**): the SKILL.md file of `foffice` for agents,
//! made at run time from the command tree that parses the arguments, so that it agrees with the
//! binary that prints it: a new command or option is in the skill with no change here.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use clap::{Arg, ArgAction, Command, CommandFactory as _};
use serde_json::json;

use crate::args::{Cli, SkillArgs};
use crate::failure::{ErrorKind, Failure};
use crate::files::{self, Written};
use crate::output::{Format, Out, escaped};
use crate::paths::Folders;
use crate::store::LocalFiles;

/// The skill's name: the first field of its front matter, and its folder in a folder of skills.
const NAME: &str = "foffice";
/// The name of the file of a skill in its folder.
const FILE: &str = "SKILL.md";
/// The sentence after the about text in the skill's description: when an agent uses the skill.
const WHEN: &str = "Use it whenever creating, reading, editing, validating, converting to PDF or \
     PNG, visually diffing, or comparing a DOCX file against Microsoft Word.";
/// The folder of skills that the next command names after the skill is printed.
const SKILLS_FOLDER: &str = ".agents/skills";

/// Runs `foffice skill`: prints the skill, or writes it into the chosen skills folder.
///
/// # Errors
///
/// When `--overwrite` is given without a destination, the file exists without `--overwrite`, or
/// the file or its folder cannot be written.
pub(crate) fn run(args: &SkillArgs, out: &mut Out<'_>) -> Result<(), Failure> {
    let text = skill(Cli::command());
    let Some(outdir) = resolve_outdir(args)? else {
        if args.overwrite {
            return Err(Failure::new(
                ErrorKind::Usage,
                "--overwrite requires --outdir, --global, or --claude",
            ));
        }
        print(&text, out);
        return Ok(());
    };
    let path = write_skill(&outdir, text.into_bytes(), args.overwrite)?;
    report(&path, out);
    Ok(())
}

/// Refreshes any already-installed `foffice/SKILL.md` in standard project or user skill folders.
///
/// # Errors
///
/// When an existing skill file cannot be overwritten.
pub(crate) fn refresh_installed() -> Result<Vec<PathBuf>, Failure> {
    let text = skill(Cli::command());
    let mut candidates = vec![
        PathBuf::from(".agents/skills"),
        PathBuf::from(".claude/skills"),
    ];
    if let Some(home) = home_dir() {
        candidates.push(home.join(".agents/skills"));
        candidates.push(home.join(".claude/skills"));
    }
    let mut updated = Vec::new();
    for dir in candidates {
        let target = dir.join(NAME).join(FILE);
        if target.is_file() {
            updated.push(write_skill(&dir, text.as_bytes().to_vec(), true)?);
        }
    }
    Ok(updated)
}

/// Resolves the destination skills folder from `--outdir`, `--global`, and `--claude`.
fn resolve_outdir(args: &SkillArgs) -> Result<Option<PathBuf>, Failure> {
    if let Some(outdir) = &args.outdir {
        return Ok(Some(outdir.clone()));
    }
    if !args.global && !args.claude {
        return Ok(None);
    }
    let folder_name = if args.claude {
        ".claude/skills"
    } else {
        ".agents/skills"
    };
    if args.global {
        let home = home_dir().ok_or_else(|| {
            Failure::new(
                ErrorKind::Usage,
                "cannot resolve home directory for --global: pass --outdir DIR instead",
            )
        })?;
        Ok(Some(home.join(folder_name)))
    } else {
        Ok(Some(PathBuf::from(folder_name)))
    }
}

fn home_dir() -> Option<PathBuf> {
    Folders::of_process().home()
}

fn write_skill(outdir: &Path, bytes: Vec<u8>, overwrite: bool) -> Result<PathBuf, Failure> {
    let folder = outdir.join(NAME);
    let file = Written {
        path: folder.join(FILE),
        bytes,
    };
    let local = LocalFiles::new(&[])?;
    files::write_all(&local, std::slice::from_ref(&file), &folder, overwrite)?;
    Ok(file.path)
}

/// Writes the skill `text` to stdout: as it is, or in JSON output as the value of `skill`.
fn print(text: &str, out: &mut Out<'_>) {
    if out.format == Format::Json {
        out.json(&json!({ "skill": text }));
    } else {
        out.data(text.trim_end());
    }
    out.next(format_args!("{NAME} skill --outdir {SKILLS_FOLDER}"));
}

/// Writes the path of the skill's file, written at `path`, to stdout.
fn report(path: &Path, out: &mut Out<'_>) {
    match out.format {
        Format::Json => out.json(&json!({ "files": [{ "path": path }] })),
        Format::Agent => {
            out.data("path");
            out.data(escaped(&path.to_string_lossy()));
        }
        Format::Quiet => out.data(path.display()),
        Format::Human => {
            let p = out.palette();
            out.data(p.success(path.display()));
        }
    }
}

/// The skill of the command tree `root`: front matter, compact quick index, common workflows,
/// global options, a section for each command, and the notes after the help of `root`.
fn skill(mut root: Command) -> String {
    root.build();
    let mut text = front(&root);
    text.push_str(&quick_index(&root));
    text.push_str(&common_workflows());
    text.push_str("\n## Options of every command\n\n");
    for arg in root.get_arguments().filter(|arg| shown(arg)) {
        text.push_str(&arg_line(arg));
    }
    for command in commands(&root) {
        text.push_str(&section(command));
    }
    if let Some(notes) = root.get_after_long_help().or_else(|| root.get_after_help()) {
        let _ = write!(text, "\n## Notes of every command\n\n{}", fenced(notes));
    }
    text
}

/// One-line-per-command quick index for fast scanning by coding agents.
fn quick_index(root: &Command) -> String {
    let mut text =
        String::from("\n## Quick command index\n\n| Command | Purpose |\n| --- | --- |\n");
    for command in commands(root) {
        let about = command
            .get_about()
            .map_or_else(String::new, ToString::to_string)
            .replace('\n', " ");
        let _ = writeln!(text, "| `{}` | {about} |", heading(command));
    }
    text
}

/// Compact operational recipes covering the standard edit-verify loop and safe reporting.
fn common_workflows() -> String {
    String::from(
        "\n## Common workflows\n\n\
         - **Read, edit, and verify pagination**:\n\
           1. `foffice read doc.docx` (auto-switches to tab-separated agent output when run by a coding agent).\n\
           2. `foffice edit doc.docx edits.json --out doc-v2.docx` (test first with `--dry-run`).\n\
           3. `foffice check doc-v2.docx` (exit `0` means no package/schema/reference errors).\n\
           4. `foffice diff doc.docx doc-v2.docx --outdir diff` or `foffice convert doc-v2.docx --to png --pages 1-3 --outdir pages`.\n\
         - **Report a Word layout mismatch** (requires explicit user approval before uploading):\n\
           - `foffice report doc.docx --pages 2-3 --note \"Table wraps early\" --wait` (defaults to `--access private`; files auto-delete after 30 days).\n",
    )
}

/// The commands of `root` that its help shows, without the `help` command of clap. A command
/// that only groups others, such as `foffice macros`, gives way to those.
pub(crate) fn commands(root: &Command) -> Vec<&Command> {
    root.get_subcommands()
        .filter(|command| !command.is_hide_set() && command.get_name() != "help")
        .flat_map(|command| {
            let group = commands(command);
            if group.is_empty() {
                vec![command]
            } else {
                group
            }
        })
        .collect()
}

/// The front matter, the title with the version, and the about text of `root`.
fn front(root: &Command) -> String {
    let about = root
        .get_about()
        .map_or_else(String::new, ToString::to_string);
    // A JSON string is a YAML string in double quotes.
    let description = serde_json::Value::from(format!("{about} {WHEN}"));
    let version = root.get_version().unwrap_or_default();
    format!(
        "---\nname: {NAME}\ndescription: {description}\n---\n\n# {NAME} {version}\n\n{about}\n\n\
         `{NAME} COMMAND --help` prints the part of this file about one command.\n"
    )
}

/// The section of the command `command`: its usage, its about text, a line for each of its own
/// arguments and options, and the notes after its help.
fn section(command: &Command) -> String {
    let mut text = format!("\n## {}\n\n", heading(command));
    let usage = command.clone().render_usage().to_string();
    let usage = usage.strip_prefix("Usage: ").unwrap_or(&usage);
    let _ = writeln!(text, "Usage: `{usage}`\n");
    if let Some(about) = command.get_long_about().or_else(|| command.get_about()) {
        let _ = writeln!(text, "{about}\n");
    }
    for arg in command
        .get_arguments()
        .filter(|arg| shown(arg) && !arg.is_global_set())
    {
        text.push_str(&arg_line(arg));
    }
    if let Some(notes) = command.get_after_help() {
        let _ = write!(text, "\n{}", fenced(notes));
    }
    text
}

/// The heading of the section of `command` of a command tree that is built, as the command is
/// typed: `foffice convert`.
pub(crate) fn heading(command: &Command) -> String {
    let name = command.get_name();
    command
        .get_bin_name()
        .map_or_else(|| format!("{NAME} {name}"), ToOwned::to_owned)
}

/// Whether the skill lists `arg`: every argument and option that the help shows, but `--help`
/// and `--version`.
fn shown(arg: &Arg) -> bool {
    !arg.is_hide_set()
        && !matches!(
            arg.get_action(),
            ArgAction::Help | ArgAction::HelpShort | ArgAction::HelpLong | ArgAction::Version
        )
}

/// The line of `arg` in a list: its name as typed, its values and default, and its help.
fn arg_line(arg: &Arg) -> String {
    let help = arg
        .get_long_help()
        .or_else(|| arg.get_help())
        .map_or_else(String::new, ToString::to_string);
    format!("- `{}`{}: {help}\n", typed(arg), values(arg))
}

/// `arg` as it is typed: `<FILE>`, `--to <KIND>` or `--overwrite`.
pub(crate) fn typed(arg: &Arg) -> String {
    let value = || format!("<{}>", value_name(arg));
    match arg.get_long() {
        None => value(),
        Some(long) if takes_value(arg) => format!("--{long} {}", value()),
        Some(long) => format!("--{long}"),
    }
}

/// The name of the value of `arg`, which its help shows.
fn value_name(arg: &Arg) -> String {
    arg.get_value_names()
        .and_then(<[_]>::first)
        .map_or_else(|| arg.get_id().as_str().to_uppercase(), ToString::to_string)
}

/// Whether `arg` takes a value, as a positional argument and an option such as `--to` do.
fn takes_value(arg: &Arg) -> bool {
    matches!(arg.get_action(), ArgAction::Set | ArgAction::Append)
}

/// The values that `arg` takes and its default, as ` (one of pdf, png; default 96)`, or nothing
/// for an argument that takes any value and has no default, and for a flag.
fn values(arg: &Arg) -> String {
    if !takes_value(arg) {
        return String::new();
    }
    let mut notes = Vec::new();
    let choices: Vec<String> = arg
        .get_possible_values()
        .iter()
        .filter(|choice| !choice.is_hide_set())
        .map(|choice| choice.get_name().to_owned())
        .collect();
    if !choices.is_empty() {
        notes.push(format!("one of {}", choices.join(", ")));
    }
    let defaults: Vec<String> = arg
        .get_default_values()
        .iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect();
    if !defaults.is_empty() {
        notes.push(format!("default {}", defaults.join(" ")));
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!(" ({})", notes.join("; "))
    }
}

/// `text` in a fence of plain text, which keeps its lines and their indents.
fn fenced(text: impl std::fmt::Display) -> String {
    format!("```text\n{}\n```\n", text.to_string().trim_end())
}
