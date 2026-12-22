//! Launching the F-Office desktop app (`f-office-desktop`) from `foffice`.
//!
//! Users invoke either `foffice desktop [FILE...]` or pass Word documents directly as positional
//! arguments (`foffice report.docx`, `foffice a.docx b.doc`). The CLI resolves the companion
//! `f-office-desktop` binary deterministically without any custom environment variables, spawns it
//! detached with null stdio, and exits immediately with status 0.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::args::DesktopArgs;
use crate::channel::Channel;
use crate::detach::{self, DetachError};
use crate::failure::{ErrorKind, Failure};
use crate::output::{Format, Out};
use crate::paths::Folders;

/// File name of the companion desktop GUI executable for [`Channel::CURRENT`].
pub(crate) const DESKTOP_BINARY: &str = Channel::CURRENT.desktop_binary_name();

/// Official desktop app download page shown when `f-office-desktop` is not installed.
const DOWNLOAD_URL: &str = "https://f-office.org/download";

/// Standard Linux package install path for the companion GUI executable of [`Channel::CURRENT`].
#[cfg(test)]
const LINUX_LIBEXEC_PATH: &str = Channel::CURRENT.linux_libexec_path();

/// Standard macOS system app bundle path for the companion GUI executable of [`Channel::CURRENT`].
#[cfg(test)]
const MACOS_SYSTEM_APP_PATH: &str = Channel::CURRENT.macos_system_app_path();

/// Global flags of `foffice` that consume the following argument token when not written with `=`.
fn global_flag_takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "--format" | "--color" | "--target" | "--config" | "--set" | "--fonts" | "--allow"
    )
}

/// Whether `arg` has a Word document file extension (`.docx` or `.doc`, ASCII case-insensitive).
fn is_word_document_arg(arg: &OsStr) -> bool {
    if arg.is_empty() {
        return false;
    }
    Path::new(arg)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("docx") || ext.eq_ignore_ascii_case("doc"))
}

/// Inspects raw CLI arguments (`args[0]` is the program name) and, when positional Word document
/// files (`.docx` / `.doc`) are passed directly without a subcommand, rewrites the invocation to
/// `foffice desktop ...` while preserving global flags and `--`.
///
/// Returns `None` for bare `foffice`, `--help`/`--version`, any subcommand (or subcommand typo),
/// unknown flags, or non-Word positional arguments so clap handles them normally.
pub(crate) fn rewrite_direct_file_args(args: &[OsString]) -> Option<Vec<OsString>> {
    let mut i = 1;
    let mut after_double_dash = false;
    let mut double_dash_idx: Option<usize> = None;
    let mut first_pos_idx: Option<usize> = None;
    let mut file_count = 0usize;

    while let Some(arg) = args.get(i) {
        if !after_double_dash && let Some(text) = arg.to_str() {
            match classify_flag(text) {
                FlagKind::DoubleDash => {
                    double_dash_idx = Some(i);
                    after_double_dash = true;
                    i += 1;
                    continue;
                }
                FlagKind::HelpOrVersion | FlagKind::Unknown => return None,
                FlagKind::GlobalNoValue => {
                    i += 1;
                    continue;
                }
                FlagKind::GlobalTakesValue => {
                    i += 2;
                    continue;
                }
                FlagKind::Positional => {}
            }
        }
        if !is_word_document_arg(arg) {
            return None;
        }
        first_pos_idx.get_or_insert(i);
        file_count += 1;
        i += 1;
    }

    if file_count == 0 {
        return None;
    }
    let insert_at = match (first_pos_idx, double_dash_idx) {
        (Some(pos), Some(dd)) => pos.min(dd),
        (Some(pos), None) => pos,
        _ => return None,
    };
    let mut rewritten = Vec::with_capacity(args.len() + 1);
    rewritten.extend_from_slice(args.get(..insert_at)?);
    rewritten.push(OsString::from("desktop"));
    rewritten.extend_from_slice(args.get(insert_at..)?);
    Some(rewritten)
}

enum FlagKind {
    DoubleDash,
    HelpOrVersion,
    GlobalNoValue,
    GlobalTakesValue,
    Unknown,
    Positional,
}

fn classify_flag(text: &str) -> FlagKind {
    if text == "--" {
        return FlagKind::DoubleDash;
    }
    if matches!(text, "-h" | "--help" | "-V" | "--version") {
        return FlagKind::HelpOrVersion;
    }
    if text == "--no-system-fonts" {
        return FlagKind::GlobalNoValue;
    }
    if global_flag_takes_value(text) {
        return FlagKind::GlobalTakesValue;
    }
    if let Some((name, _)) = text.split_once('=')
        && global_flag_takes_value(name)
    {
        return FlagKind::GlobalNoValue;
    }
    if text.starts_with('-') {
        return FlagKind::Unknown;
    }
    FlagKind::Positional
}

fn push_unique(out: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !out.iter().any(|existing| existing == &candidate) {
        out.push(candidate);
    }
}

fn push_sibling_candidates(
    out: &mut Vec<PathBuf>,
    channel: Channel,
    current_exe: Option<&Path>,
    canonical_exe: Option<&Path>,
) {
    let binary_name = channel.desktop_binary_name();
    let macos_bin = channel.macos_bundle_binary_name();
    for exe in [current_exe, canonical_exe].into_iter().flatten() {
        if let Some(dir) = exe.parent().filter(|p| !p.as_os_str().is_empty()) {
            push_unique(out, dir.join(binary_name));
            if macos_bin != binary_name {
                push_unique(out, dir.join(macos_bin));
            }
        }
    }
}

/// Builds the ordered list of candidate desktop executable paths for `channel`:
/// 1. Sibling desktop executable next to `current_exe` (and next to `canonical_exe`)
/// 2. Channel Linux libexec path (`/usr/libexec/f-office-desktop` or `f-office-staging-desktop`)
/// 3. Channel macOS system & user `.app` bundle paths (`F-Office.app` or `F-Office Staging.app`)
/// 4. Channel desktop binary in directories on `PATH`
pub(crate) fn candidate_paths_for_channel(
    channel: Channel,
    current_exe: Option<&Path>,
    canonical_exe: Option<&Path>,
    home: Option<&Path>,
    path_var: Option<&OsStr>,
    is_unix: bool,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    push_sibling_candidates(&mut candidates, channel, current_exe, canonical_exe);
    if is_unix {
        push_unique(&mut candidates, PathBuf::from(channel.linux_libexec_path()));
        push_unique(
            &mut candidates,
            PathBuf::from(channel.macos_system_app_path()),
        );
        if let Some(home_dir) = home.filter(|p| !p.as_os_str().is_empty()) {
            push_unique(&mut candidates, home_dir.join(channel.macos_user_app_rel()));
        }
    }
    let binary_name = channel.desktop_binary_name();
    if let Some(paths) = path_var {
        for dir in std::env::split_paths(paths) {
            if !dir.as_os_str().is_empty() {
                push_unique(&mut candidates, dir.join(binary_name));
            }
        }
    }
    candidates
}

/// Builds the ordered list of candidate `f-office-desktop` executable paths for [`Channel::CURRENT`].
pub(crate) fn candidate_paths(
    current_exe: Option<&Path>,
    canonical_exe: Option<&Path>,
    home: Option<&Path>,
    path_var: Option<&OsStr>,
    is_unix: bool,
) -> Vec<PathBuf> {
    candidate_paths_for_channel(
        Channel::CURRENT,
        current_exe,
        canonical_exe,
        home,
        path_var,
        is_unix,
    )
}

/// Returns the first candidate path accepted by `is_executable`.
pub(crate) fn resolve_with(
    candidates: Vec<PathBuf>,
    mut is_executable: impl FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    candidates.into_iter().find(|path| is_executable(path))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        meta.is_file() && (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// Default candidate `f-office-desktop` paths for the current process environment.
pub(crate) fn default_candidate_paths() -> Vec<PathBuf> {
    let current_exe = std::env::current_exe().ok();
    let canonical_exe = current_exe
        .as_deref()
        .and_then(|exe| std::fs::canonicalize(exe).ok());
    let home = Folders::of_process().home();
    let path_var = std::env::var_os("PATH");
    candidate_paths(
        current_exe.as_deref(),
        canonical_exe.as_deref(),
        home.as_deref(),
        path_var.as_deref(),
        cfg!(unix),
    )
}

/// Resolves the first existing executable `f-office-desktop` binary in `candidates`.
pub(crate) fn resolve_in(candidates: &[PathBuf]) -> Option<PathBuf> {
    resolve_with(candidates.to_vec(), is_executable_file)
}

/// Launches the already-resolved `binary` detached with `files`.
///
/// # Errors
///
/// Returns an error if the process cannot be spawned detached.
pub(crate) fn launch_resolved(
    binary: &Path,
    files: &[PathBuf],
    out: &mut Out<'_>,
) -> Result<(), Failure> {
    launch_with(
        files,
        out,
        || Some(binary.to_path_buf()),
        |exe, args| detach::spawn_detached(exe, args),
    )
}

/// Launches the F-Office desktop app detached with `args.files`.
///
/// # Errors
///
/// Returns an error if `f-office-desktop` is not installed or cannot be spawned detached.
pub(crate) fn run(
    args: &DesktopArgs,
    search_paths: &[PathBuf],
    out: &mut Out<'_>,
) -> Result<(), Failure> {
    launch_with(
        &args.files,
        out,
        || resolve_in(search_paths),
        |exe, files| detach::spawn_detached(exe, files),
    )
}

fn launch_with(
    files: &[PathBuf],
    out: &mut Out<'_>,
    resolve: impl FnOnce() -> Option<PathBuf>,
    spawn: impl FnOnce(&Path, &[PathBuf]) -> Result<(), DetachError>,
) -> Result<(), Failure> {
    let binary = resolve().ok_or_else(|| {
        Failure::new(
            ErrorKind::InputUnreadable,
            format!(
                "F-Office desktop app ({DESKTOP_BINARY}) is not installed: install it from \
                 {DOWNLOAD_URL} (CLI commands such as `foffice read` and `foffice convert` work \
                 without it)"
            ),
        )
    })?;
    spawn(&binary, files).map_err(|error| spawn_failure(&binary, &error))?;
    if out.format == Format::Json {
        out.json(&json!({
            "binary": binary,
            "files": files,
        }));
    }
    Ok(())
}

fn spawn_failure(binary: &Path, error: &DetachError) -> Failure {
    match error {
        DetachError::HoldsCallerPipe => Failure::new(
            ErrorKind::Usage,
            format!(
                "foffice desktop cannot launch {DESKTOP_BINARY} on Windows while stdout or stderr \
                 is piped: run `foffice desktop` in a terminal"
            ),
        ),
        DetachError::Spawn(err) => Failure::new(
            ErrorKind::OutputUnwritable,
            format!(
                "cannot start F-Office desktop app ({}): {err}",
                binary.display()
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::path::{Path, PathBuf};

    use super::{
        DESKTOP_BINARY, DOWNLOAD_URL, LINUX_LIBEXEC_PATH, MACOS_SYSTEM_APP_PATH, candidate_paths,
        launch_with, resolve_with, rewrite_direct_file_args,
    };
    use crate::detach::DetachError;
    use crate::failure::{ErrorKind, Front};
    use crate::output::{Format, Out};

    fn os_vec(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn candidate_paths_follow_exact_precedence_and_deduplicate() {
        let exe = Path::new("/usr/local/bin/foffice");
        let canonical = Path::new("/opt/f-office/bin/foffice");
        let home = Path::new("/home/alice");
        let path_var = std::env::join_paths([
            Path::new("/usr/local/bin"),
            Path::new(""),
            Path::new("/custom/bin"),
        ])
        .unwrap();

        let candidates = candidate_paths(
            Some(exe),
            Some(canonical),
            Some(home),
            Some(path_var.as_os_str()),
            true,
        );
        let expected = vec![
            PathBuf::from(format!("/usr/local/bin/{DESKTOP_BINARY}")),
            PathBuf::from(format!("/opt/f-office/bin/{DESKTOP_BINARY}")),
            PathBuf::from(LINUX_LIBEXEC_PATH),
            PathBuf::from(MACOS_SYSTEM_APP_PATH),
            PathBuf::from("/home/alice/Applications/F-Office.app/Contents/MacOS/f-office-desktop"),
            PathBuf::from(format!("/custom/bin/{DESKTOP_BINARY}")),
        ];
        assert_eq!(candidates, expected);
        // Exercise the process-environment wrapper too so it stays wired in test builds.
        let _ = super::default_candidate_paths();
    }

    #[test]
    fn resolve_with_selects_first_executable_candidate() {
        let candidates = vec![
            PathBuf::from("/missing/f-office-desktop"),
            PathBuf::from("/usr/libexec/f-office-desktop"),
            PathBuf::from("/usr/bin/f-office-desktop"),
        ];
        let found = resolve_with(candidates, |p| {
            p == Path::new("/usr/libexec/f-office-desktop")
                || p == Path::new("/usr/bin/f-office-desktop")
        });
        assert_eq!(found, Some(PathBuf::from("/usr/libexec/f-office-desktop")));
    }

    #[test]
    fn rewrite_direct_file_args_routes_word_documents_and_preserves_cli_grammar() {
        // Direct Word document invocations rewrite to `desktop`.
        assert_eq!(
            rewrite_direct_file_args(&os_vec(&["foffice", "report.docx"])),
            Some(os_vec(&["foffice", "desktop", "report.docx"]))
        );
        assert_eq!(
            rewrite_direct_file_args(&os_vec(&["foffice", "a.docx", "b.DOC"])),
            Some(os_vec(&["foffice", "desktop", "a.docx", "b.DOC"]))
        );
        assert_eq!(
            rewrite_direct_file_args(&os_vec(&[
                "foffice",
                "--format",
                "json",
                "report.docx",
                "--no-system-fonts",
            ])),
            Some(os_vec(&[
                "foffice",
                "--format",
                "json",
                "desktop",
                "report.docx",
                "--no-system-fonts",
            ]))
        );
        assert_eq!(
            rewrite_direct_file_args(&os_vec(&["foffice", "--", "-leading-dash.docx"])),
            Some(os_vec(&["foffice", "desktop", "--", "-leading-dash.docx"]))
        );
        assert_eq!(
            rewrite_direct_file_args(&os_vec(&["foffice", "a.docx", "--", "-b.doc"])),
            Some(os_vec(&["foffice", "desktop", "a.docx", "--", "-b.doc"]))
        );
    }

    #[test]
    fn rewrite_direct_file_args_leaves_bare_help_subcommands_typos_and_unknown_flags_alone() {
        for unchanged in [
            &["foffice"][..],
            &["foffice", "-h"],
            &["foffice", "--help"],
            &["foffice", "--version"],
            &["foffice", "report.docx", "--help"],
            &["foffice", "convert", "report.docx"],
            &["foffice", "desktop", "report.docx"],
            &["foffice", "conver"],
            &["foffice", "report.docx", "notes.txt"],
            &["foffice", "--unknown", "report.docx"],
            &["foffice", "report.docx", "--unknown"],
        ] {
            assert_eq!(
                rewrite_direct_file_args(&os_vec(unchanged)),
                None,
                "expected no rewrite for {unchanged:?}"
            );
        }
    }

    #[test]
    fn launch_with_reports_clear_install_hint_when_desktop_binary_missing() {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let mut out = Out::new(Format::Human, &mut stdout, &mut stderr);
        let err = launch_with(&[], &mut out, || None, |_, _| Ok(())).unwrap_err();
        assert_eq!(err.kind, ErrorKind::InputUnreadable);
        let msg = err.message(Front::CommandLine);
        assert!(msg.contains(DOWNLOAD_URL), "{msg}");
        assert!(msg.contains(DESKTOP_BINARY), "{msg}");
    }

    #[test]
    fn launch_with_spawns_detached_and_emits_json_only_in_json_format() {
        let files = vec![PathBuf::from("report.docx")];
        let mut spawned: Option<(PathBuf, Vec<PathBuf>)> = None;
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let mut out = Out::new(Format::Human, &mut stdout, &mut stderr);
        launch_with(
            &files,
            &mut out,
            || Some(PathBuf::from("/usr/libexec/f-office-desktop")),
            |exe, args| {
                spawned = Some((exe.to_path_buf(), args.to_vec()));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            spawned,
            Some((
                PathBuf::from("/usr/libexec/f-office-desktop"),
                files.clone()
            ))
        );
        assert_eq!(stdout, b"");

        let (mut json_out, mut json_err) = (Vec::new(), Vec::new());
        let mut out = Out::new(Format::Json, &mut json_out, &mut json_err);
        launch_with(
            &files,
            &mut out,
            || Some(PathBuf::from("/usr/libexec/f-office-desktop")),
            |_, _| Ok(()),
        )
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&json_out).unwrap();
        assert_eq!(parsed["binary"], "/usr/libexec/f-office-desktop");
        assert_eq!(parsed["files"], serde_json::json!(["report.docx"]));

        let (mut err_out, mut err_err) = (Vec::new(), Vec::new());
        let mut out = Out::new(Format::Human, &mut err_out, &mut err_err);
        let pipe_err = launch_with(
            &files,
            &mut out,
            || Some(PathBuf::from("/usr/libexec/f-office-desktop")),
            |_, _| Err(DetachError::HoldsCallerPipe),
        )
        .unwrap_err();
        assert_eq!(pipe_err.kind, ErrorKind::Usage);
    }

    #[cfg(unix)]
    #[test]
    fn is_executable_file_requires_execute_bit_on_unix() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let non_exec = dir.path().join("non-exec");
        std::fs::write(&non_exec, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644)).unwrap();

        let exec = dir.path().join("exec");
        std::fs::write(&exec, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exec, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            resolve_with(vec![non_exec, exec.clone()], super::is_executable_file),
            Some(exec)
        );
        assert!(!super::is_executable_file(Path::new(OsStr::new(""))));
    }

    #[test]
    fn staging_candidate_paths_are_isolated_from_stable() {
        use crate::channel::Channel;

        let staging = super::candidate_paths_for_channel(
            Channel::Staging,
            Some(Path::new("/usr/bin/foffice-staging")),
            None,
            Some(Path::new("/Users/alice")),
            Some(OsStr::new("/usr/local/bin")),
            true,
        );
        assert!(staging.contains(&PathBuf::from("/usr/libexec/f-office-staging-desktop")));
        assert!(staging.contains(&PathBuf::from(
            "/Applications/F-Office Staging.app/Contents/MacOS/f-office-desktop"
        )));
        assert!(staging.contains(&PathBuf::from(
            "/Users/alice/Applications/F-Office Staging.app/Contents/MacOS/f-office-desktop"
        )));
        assert!(!staging.contains(&PathBuf::from("/usr/libexec/f-office-desktop")));
        assert!(!staging.contains(&PathBuf::from(
            "/Applications/F-Office.app/Contents/MacOS/f-office-desktop"
        )));
    }

    #[cfg(unix)]
    #[test]
    fn bare_foffice_falls_back_to_help_when_no_desktop_search_paths() {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let code = crate::run_with_desktop_paths(
            ["foffice"],
            &crate::Environment::empty(),
            &[],
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(code, ErrorKind::Usage.code());
        assert_eq!(stdout, b"");
        assert!(String::from_utf8_lossy(&stderr).contains("Run `foffice --help`"));
    }

    #[cfg(unix)]
    #[test]
    fn bare_foffice_launches_when_desktop_search_path_is_executable() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("launched.txt");
        let fake_desktop = dir.path().join("f-office-desktop");
        std::fs::write(
            &fake_desktop,
            format!(
                "#!/bin/sh\nprintf 'argc:%s\\n' \"$#\" > '{}'\n",
                marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_desktop, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let code = crate::run_with_desktop_paths(
            ["foffice"],
            &crate::Environment::empty(),
            &[fake_desktop],
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));
        assert_eq!(stdout, b"");
        assert_eq!(stderr, b"");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Ok(text) = std::fs::read_to_string(&marker)
                && text == "argc:0\n"
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        panic!("timed out waiting for bare foffice desktop launch");
    }
}
