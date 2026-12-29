//! The `foffice` command (**foffice**): it converts a DOCX file to a PDF file
//! or to page images with Word's pages, prints the paragraphs and tables of its body with their
//! addresses, styles, pages and text, makes the edits of an edit list, checks a file's package,
//! the XML of its parts against the schemas and the references between its parts, shows where the pages of two files differ, and prints
//! its skill for agents.
//!
//! The crate holds no layout: each command calls the public interface of `f-office`, draws
//! pages with `f-office-raster` and loads fonts with `f-office-fonts`. Data goes to the output
//! that [`run`] takes as `stdout`; hints, warnings and errors go to `stderr`.

// Without the live server, the parts that only it or the MCP server uses, such as the MCP server's
// spelling of a fix, the access of a document tool or the state folder, stay unused. The build
// with every feature still finds the code that no build uses.
#![cfg_attr(not(feature = "serve"), allow(dead_code))]

use std::ffi::OsString;
use std::io::{IsTerminal as _, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser as _;

mod args;
mod channel;
mod check;
mod color;
mod config;
mod configuration;
mod context;
mod convert;
mod convert_batch;
mod desktop;
mod desktop_bridge;
mod detach;
mod diff;
mod document;
mod edit;
mod failure;
mod files;
mod fonts;
mod http;
mod limits;
#[cfg(feature = "macros")]
mod macros;
#[cfg(feature = "mcp")]
mod mcp;
mod new;
mod next;
mod output;
mod pages;
mod paths;
mod read;
mod redline;
mod report;
#[cfg(feature = "serve")]
mod serve;
mod skill;
mod store;
mod tool_host;
mod tools;
mod update;

pub use check::FILE_HAS_ERRORS;
pub use diff::PAGES_DIFFER;
pub use failure::ErrorKind;
pub use http::{HttpRequest, HttpResponse};
#[cfg(feature = "development")]
pub use mcp::surface as mcp_surface;
pub use output::Format;
pub use tool_host::{
    LayoutNeed, ToolBlock, ToolCall, ToolCallError, ToolExchange, ToolFile, ToolFiles, ToolLayout,
    ToolNeeds, ToolResult, call_tool, tool_needs,
};

/// What `foffice` reads of the environment of its process: whether an agent runs it, and the
/// font folders of the system.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Environment {
    /// Whether an environment variable of [`AGENT_VARIABLES`] is set and not empty. The output
    /// format is then [`Format::Agent`] unless `--format` chooses another.
    pub agent: bool,
    /// Normalized name of the detected coding-agent harness (such as `"claude-code"`, `"codex"`,
    /// `"cursor"`, `"opencode"`, `"pi"`, or `"gemini-cli"`), sent in outbound `User-Agent` headers.
    pub agent_name: Option<String>,
    /// The font folders of the system, in the order in which their fonts are added after those
    /// of `--fonts`. A folder that does not exist is passed over.
    pub system_fonts: Vec<PathBuf>,
    /// Whether `stdout` is connected to an interactive terminal.
    pub stdout_is_tty: bool,
    /// Whether `stderr` is connected to an interactive terminal.
    pub stderr_is_tty: bool,
    /// Environment-level color override derived from `NO_COLOR`, `TERM`, `CLICOLOR_FORCE`, and
    /// `CLICOLOR`: `Some(false)` suppresses color, `Some(true)` forces it, and `None` defers to
    /// terminal detection.
    pub color_override: Option<bool>,
}

/// The stack of each thread that does the work of a document: the command's own thread, and the
/// threads of `foffice mcp` and `foffice serve`. The layout's stack grows with the nesting of
/// the document: on Linux, 60 nested tables need from 2 to 2.25 MiB in a release build, and
/// 83 nested tables, the deepest nesting that the reader takes, from 2.75 to 3 MiB in a release
/// build and from 3 to 4 MiB in a debug build. A main thread has 8 MiB on Linux and 1 MiB on
/// Windows, and a thread of a Tokio runtime 2 MiB, so each of these threads takes this stack
/// instead, the same on every platform and in every front end, four times the deepest need. A
/// thread reserves it and uses only the pages that the work touches.
pub const WORK_STACK: usize = 16 << 20;

/// The environment variables that show that an agent runs the command.
pub const AGENT_VARIABLES: [&str; 9] = [
    "CLAUDECODE",
    "CLAUDE_CODE",
    "CODEX_SANDBOX",
    "CURSOR_AGENT",
    "OPENCODE",
    "PI_CODING_AGENT",
    "WINDSURF_AGENT",
    "GEMINI_CLI",
    "AI_AGENT",
];

/// Maps a variable of [`AGENT_VARIABLES`] to its normalized harness identifier.
fn harness_name(var_name: &str) -> &'static str {
    match var_name {
        "CLAUDECODE" | "CLAUDE_CODE" => "claude-code",
        "CODEX_SANDBOX" => "codex",
        "CURSOR_AGENT" => "cursor",
        "OPENCODE" => "opencode",
        "PI_CODING_AGENT" => "pi",
        "WINDSURF_AGENT" => "windsurf",
        "GEMINI_CLI" => "gemini-cli",
        _ => "ai-agent",
    }
}

impl Environment {
    /// The environment of this process.
    #[must_use]
    pub fn of_process() -> Self {
        let mut env = Self::of_variables(&|name| std::env::var_os(name));
        env.stdout_is_tty = std::io::stdout().is_terminal();
        env.stderr_is_tty = std::io::stderr().is_terminal();
        env
    }

    /// The environment that the variables of `var` give, which returns a variable's value or
    /// `None` when it is not set: a variable with an empty value counts as not set.
    fn of_variables(var: &dyn Fn(&str) -> Option<OsString>) -> Self {
        let color_override = color::env_override(var);
        let var = |name: &str| var(name).filter(|value| !value.is_empty());
        let agent_name = AGENT_VARIABLES
            .iter()
            .find(|name| var(name).is_some())
            .map(|name| harness_name(name).to_owned());
        Self {
            agent: agent_name.is_some(),
            agent_name,
            system_fonts: fonts::system_folders(&var),
            stdout_is_tty: false,
            stderr_is_tty: false,
            color_override,
        }
    }

    /// An environment of no agent and no system fonts, as a test starts from.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }
}

/// Runs `foffice` with the arguments `args`, whose first item is the command's name, and
/// returns its exit code: 0 when it succeeded, [`PAGES_DIFFER`] when `foffice diff` found a
/// page that differs, [`FILE_HAS_ERRORS`] when `foffice check` found a finding that is an error,
/// and else the code of its error's kind ([`ErrorKind::code`]), which
/// `foffice --help` lists. A usage error of the arguments, such as an unknown option, has the
/// code of [`ErrorKind::Usage`].
pub fn run(
    args: impl IntoIterator<Item = impl Into<OsString> + Clone>,
    environment: &Environment,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8 {
    // Unit tests run in-process with `Environment::empty()` and must stay hermetic even on
    // developer machines that have `f-office-desktop` installed in `/usr/libexec/` or
    // `/Applications/`; tests that exercise desktop launching call `run_with_desktop_paths`
    // directly (or invoke the compiled `foffice` binary where `cfg(test)` is false).
    #[cfg(test)]
    let desktop_paths: Vec<PathBuf> = Vec::new();
    #[cfg(not(test))]
    let desktop_paths = desktop::default_candidate_paths();
    run_with_desktop_paths(args, environment, &desktop_paths, stdout, stderr)
}

pub(crate) fn run_with_desktop_paths(
    args: impl IntoIterator<Item = impl Into<OsString> + Clone>,
    environment: &Environment,
    desktop_search_paths: &[PathBuf],
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8 {
    let raw_args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    if raw_args.len() <= 1
        && let Some(binary) = desktop::resolve_in(desktop_search_paths)
    {
        let mut out = output::Out::new(Format::Human, stdout, stderr);
        return match desktop::launch_resolved(&binary, &[], &mut out) {
            Ok(()) => 0,
            Err(failure) => {
                out.error(&failure);
                failure.kind.code()
            }
        };
    }
    let rewritten_args = desktop::rewrite_direct_file_args(&raw_args);
    let parse_args = rewritten_args.as_deref().unwrap_or(&raw_args);
    let cli = match args::Cli::try_parse_from(parse_args) {
        Ok(cli) => cli,
        Err(error) => {
            return args::report_parse_error(&error, &raw_args, environment, stdout, stderr);
        }
    };
    update::maybe_trigger_background_update(&cli.command);
    let format = cli.format(environment);
    let (color_stdout, color_stderr) =
        if format == Format::Human && !matches!(cli.command, args::Command::Skill(_)) {
            (
                cli.color
                    .enabled(environment.stdout_is_tty, environment.color_override),
                cli.color
                    .enabled(environment.stderr_is_tty, environment.color_override),
            )
        } else {
            (false, false)
        };
    let mut out = output::Out::new(format, stdout, stderr).with_color(color_stdout, color_stderr);
    let done = |result: Result<(), failure::Failure>| result.map(|()| 0);
    let context = match context::Context::new(cli.global_options(), environment) {
        Ok(context) => context,
        Err(failure) => {
            out.error(&failure);
            return failure.kind.code();
        }
    };
    let result = match &cli.command {
        args::Command::New(new) => done(new::run(new, &context, &mut out)),
        args::Command::Convert(convert) => done(convert::run(convert, &context, &mut out)),
        args::Command::Read(read) => done(read::run(read, &context, &mut out)),
        args::Command::Edit(edit) => done(edit::run(edit, &context, &mut out)),
        args::Command::Redline(redline) => done(redline::run(redline, &context, &mut out)),
        args::Command::Check(check) => check::run(check, &context, &mut out)
            .map(|errors| if errors { FILE_HAS_ERRORS } else { 0 }),
        args::Command::Diff(diff) => diff::run(diff, &context, &mut out)
            .map(|differs| if differs { PAGES_DIFFER } else { 0 }),
        #[cfg(feature = "macros")]
        args::Command::Macros(macros) => done(macros::run(macros, &context, &mut out)),
        args::Command::Config => done(config::run(&context, &mut out)),
        args::Command::Skill(skill) => done(skill::run(skill, &mut out)),
        args::Command::Report(report) => done(report::run(report, &context, &mut out)),
        args::Command::Update(update) => done(update::run(update, &context, &mut out)),
        args::Command::Desktop(desktop_args) => {
            done(desktop::run(desktop_args, desktop_search_paths, &mut out))
        }
        #[cfg(feature = "mcp")]
        args::Command::Mcp(mcp_args) => mcp::serve(&cli, mcp_args, context, &mut out),
        #[cfg(feature = "serve")]
        args::Command::Serve(serve_args) => done(serve::run_serve(serve_args, context, &mut out)),
        #[cfg(feature = "serve")]
        args::Command::Open(open_args) => done(serve::run_open(open_args, &context, &mut out)),
        #[cfg(feature = "serve")]
        args::Command::Link(link_args) => done(serve::run_link(link_args, &mut out)),
    };
    match result {
        Ok(code) => code,
        Err(failure) => {
            out.error(&failure);
            failure.kind.code()
        }
    }
}

/// What the work of a command gives: its reply (**Command reply**) and the next step that the
/// reply suggests (**Next step**).
#[derive(Debug)]
pub(crate) struct Done<R> {
    /// The reply.
    pub(crate) reply: R,
    /// The next step, if the reply suggests one.
    pub(crate) next: Option<next::Next>,
}

/// Current UTC Unix timestamp in whole seconds, clamped to `0` before the Unix epoch.
pub(crate) fn unix_now_secs() -> u64 {
    unix_secs(SystemTime::now())
}

/// The whole seconds of `time` after the Unix epoch, `0` before it.
pub(crate) fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Formats Unix epoch seconds as an RFC 3339 UTC timestamp, `YYYY-MM-DDTHH:MM:SSZ`, using civil
/// calendar math.
#[must_use]
pub(crate) fn format_unix_rfc3339(secs: u64) -> String {
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01 -> `(year, month, day)`).
fn civil_from_days(days: u64) -> (i64, u32, u32) {
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = u64::try_from(z.rem_euclid(146_097)).unwrap_or(0);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (
        year,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

#[cfg(test)]
mod tests;
