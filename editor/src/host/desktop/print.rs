//! Native desktop printing via the single-engine PDF export lane.
//!
//! Renders the current document to PDF into a user-private temporary directory (mode `0o700` on
//! Unix, file mode `0o600`), then hands that PDF directly to the platform's print preview /
//! system viewer without invoking a shell (preventing shell injection even for unusual document
//! titles or paths).

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// Sequence counter ensuring unique temporary PDF filenames even across rapid print requests.
static PRINT_SEQ: AtomicU64 = AtomicU64::new(0);

/// Age threshold after which old temporary print PDFs are pruned on best-effort basis.
const STALE_PRINT_PDF_AGE: Duration = Duration::from_secs(60 * 60);

/// One OS command candidate for printing or opening a print-ready PDF (no shell involved).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrintCommand {
    /// Executable name passed directly to [`std::process::Command::new`].
    pub program: String,
    /// Arguments passed verbatim to the executable (never interpreted by a shell).
    pub args: Vec<OsString>,
}

/// Outcome of attempting to run one [`PrintCommand`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunnerOutcome {
    /// Command launched cleanly (exit status 0).
    Launched,
    /// Executable was not found on `PATH`.
    NotFound,
    /// Executable ran and returned an error or failed to spawn.
    Failed(String),
}

/// Why a desktop print operation failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrintError {
    /// Failed to create or write the private temporary PDF file.
    TempFile(String),
    /// No OS print viewer or printer command succeeded.
    LaunchFailed(String),
}

impl fmt::Display for PrintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TempFile(msg) => write!(f, "could not prepare the print PDF: {msg}"),
            Self::LaunchFailed(msg) => write!(f, "could not open the system print dialog: {msg}"),
        }
    }
}

impl std::error::Error for PrintError {}

/// Returns the user-private temporary directory used for staged print PDFs.
#[must_use]
pub fn default_print_temp_dir() -> PathBuf {
    #[cfg(unix)]
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR")
        && !runtime.is_empty()
    {
        return PathBuf::from(runtime).join("f-office-print");
    }
    std::env::temp_dir().join(format!("f-office-print-{}", std::process::id()))
}

/// Sanitizes a document title into a safe single filename stem (no path separators or control
/// characters).
#[must_use]
pub fn sanitize_print_stem(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(['.', ' ', '_']);
    if trimmed.is_empty() {
        "document".to_owned()
    } else {
        trimmed.chars().take(64).collect()
    }
}

/// Writes `pdf_bytes` into a newly created, user-private `.pdf` file inside `dir`, flushing and
/// syncing to disk before returning its path.
///
/// # Errors
///
/// Returns [`PrintError::TempFile`] if the directory cannot be created or the file cannot be
/// written or synced.
pub fn write_temp_print_pdf_in(
    dir: &Path,
    title: &str,
    pdf_bytes: &[u8],
) -> Result<PathBuf, PrintError> {
    fs::create_dir_all(dir).map_err(|err| PrintError::TempFile(err.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }

    prune_stale_print_pdfs(dir, SystemTime::now());

    let stem = sanitize_print_stem(title);
    let pid = std::process::id();
    let mut attempts = 0_u32;
    loop {
        let seq = PRINT_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{stem}-{pid}-{seq}.pdf"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                if let Err(err) = file
                    .write_all(pdf_bytes)
                    .and_then(|()| file.flush())
                    .and_then(|()| file.sync_all())
                {
                    let _ = fs::remove_file(&path);
                    return Err(PrintError::TempFile(err.to_string()));
                }
                return Ok(path);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists && attempts < 16 => {
                attempts += 1;
            }
            Err(err) => return Err(PrintError::TempFile(err.to_string())),
        }
    }
}

/// Writes `pdf_bytes` into the default user-private print staging directory.
///
/// # Errors
///
/// Returns [`PrintError::TempFile`] if the staging directory or file cannot be written.
pub fn write_temp_print_pdf(title: &str, pdf_bytes: &[u8]) -> Result<PathBuf, PrintError> {
    write_temp_print_pdf_in(&default_print_temp_dir(), title, pdf_bytes)
}

/// Best-effort cleanup of stale print PDFs older than [`STALE_PRINT_PDF_AGE`].
fn prune_stale_print_pdfs(dir: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("pdf") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if now
            .duration_since(modified)
            .is_ok_and(|age| age > STALE_PRINT_PDF_AGE)
        {
            let _ = fs::remove_file(path);
        }
    }
}

/// Returns ordered OS command candidates for opening or printing `pdf_path` on `os`
/// (`std::env::consts::OS`). Every command invokes its executable directly without a shell.
#[must_use]
pub fn print_candidates(os: &str, pdf_path: &Path) -> Vec<PrintCommand> {
    let path_arg = pdf_path.as_os_str().to_os_string();
    match super::DesktopOs::from_os_str(os) {
        super::DesktopOs::MacOs => vec![
            PrintCommand {
                program: "open".to_owned(),
                args: vec![
                    OsString::from("-a"),
                    OsString::from("Preview"),
                    path_arg.clone(),
                ],
            },
            PrintCommand {
                program: "open".to_owned(),
                args: vec![path_arg],
            },
        ],
        super::DesktopOs::Windows => vec![PrintCommand {
            program: "explorer.exe".to_owned(),
            args: vec![path_arg],
        }],
        super::DesktopOs::Unix => vec![
            PrintCommand {
                program: "xdg-open".to_owned(),
                args: vec![path_arg.clone()],
            },
            PrintCommand {
                program: "lp".to_owned(),
                args: vec![path_arg.clone()],
            },
            PrintCommand {
                program: "lpr".to_owned(),
                args: vec![path_arg],
            },
        ],
    }
}

/// Executes each candidate via `runner` in order until one succeeds, or returns a clear
/// [`PrintError::LaunchFailed`] summarizing why printing could not start.
///
/// # Errors
///
/// Returns [`PrintError::LaunchFailed`] when no candidate launches cleanly.
pub fn launch_print_with<F>(
    candidates: &[PrintCommand],
    mut runner: F,
) -> Result<PrintCommand, PrintError>
where
    F: FnMut(&PrintCommand) -> RunnerOutcome,
{
    let mut errors = Vec::new();
    for candidate in candidates {
        match runner(candidate) {
            RunnerOutcome::Launched => return Ok(candidate.clone()),
            RunnerOutcome::NotFound => {
                errors.push(format!("{} not found", candidate.program));
            }
            RunnerOutcome::Failed(reason) => {
                errors.push(format!("{}: {reason}", candidate.program));
            }
        }
    }
    let detail = if errors.is_empty() {
        "no print command is configured for this operating system".to_owned()
    } else {
        format!(
            "no PDF viewer or printer command succeeded ({}). You can also use File > Export > PDF.",
            errors.join("; ")
        )
    };
    Err(PrintError::LaunchFailed(detail))
}

/// Launches the OS print preview / print command for `pdf_path` on the current platform.
///
/// # Errors
///
/// Returns [`PrintError::LaunchFailed`] when no system viewer or printer command succeeds.
pub fn launch_print(pdf_path: &Path) -> Result<PrintCommand, PrintError> {
    let candidates = print_candidates(std::env::consts::OS, pdf_path);
    launch_print_with(&candidates, run_system_command)
}

fn run_system_command(cmd: &PrintCommand) -> RunnerOutcome {
    match Command::new(&cmd.program)
        .args(&cmd.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(output) if output.status.success() => RunnerOutcome::Launched,
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if stderr.is_empty() {
                RunnerOutcome::Failed(format!("exited with {}", output.status))
            } else {
                RunnerOutcome::Failed(stderr)
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => RunnerOutcome::NotFound,
        Err(err) => RunnerOutcome::Failed(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        PrintCommand, PrintError, RunnerOutcome, launch_print_with, print_candidates,
        sanitize_print_stem, write_temp_print_pdf_in,
    };

    static TEST_DIRS: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEST_DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "f-office-print-test-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn writes_private_temp_pdf_with_sanitized_title_and_unique_names() {
        let dir = temp_dir("write");
        let pdf = b"%PDF-1.7\n%test\n";

        let path1 = write_temp_print_pdf_in(&dir, "../evil/Contract; rm -rf /", pdf)
            .expect("write temp pdf 1");
        let path2 = write_temp_print_pdf_in(&dir, "../evil/Contract; rm -rf /", pdf)
            .expect("write temp pdf 2");

        assert_ne!(path1, path2);
        assert_eq!(path1.parent(), Some(dir.as_path()));
        assert_eq!(fs::read(&path1).expect("read pdf 1"), pdf);
        assert_eq!(fs::read(&path2).expect("read pdf 2"), pdf);
        let name = path1
            .file_name()
            .and_then(|n| n.to_str())
            .expect("utf8 filename");
        assert!(!name.contains('/'));
        assert!(!name.contains(';'));
        assert!(name.ends_with(".pdf"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let dir_mode = fs::metadata(&dir).expect("dir meta").permissions().mode() & 0o777;
            let file_mode = fs::metadata(&path1)
                .expect("file meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        assert_eq!(sanitize_print_stem("///"), "document");
        assert_eq!(sanitize_print_stem("   "), "document");
        assert_eq!(sanitize_print_stem("Brief v2"), "Brief v2");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn print_candidates_avoid_shells_and_pass_paths_verbatim() {
        let tricky = Path::new("/tmp/a b; $(touch pwned) `id`.pdf");

        for os in ["macos", "linux", "windows"] {
            let cmds = print_candidates(os, tricky);
            assert!(!cmds.is_empty(), "expected candidates for {os}");
            for cmd in &cmds {
                assert!(
                    !matches!(
                        cmd.program.as_str(),
                        "sh" | "bash" | "zsh" | "cmd" | "cmd.exe"
                    ),
                    "must never invoke a shell: {cmd:?}"
                );
                assert!(
                    cmd.args.contains(&OsString::from(tricky.as_os_str())),
                    "path must be passed verbatim as a single arg: {cmd:?}"
                );
            }
        }
    }

    #[test]
    fn launch_print_falls_back_on_missing_or_failed_commands_and_reports_clean_error() {
        let candidates = print_candidates("linux", Path::new("/tmp/doc.pdf"));
        let mut tried = Vec::new();
        let chosen = launch_print_with(&candidates, |cmd: &PrintCommand| {
            tried.push(cmd.program.clone());
            if cmd.program == "lp" {
                RunnerOutcome::Launched
            } else {
                RunnerOutcome::NotFound
            }
        })
        .expect("should fall back to lp");
        assert_eq!(chosen.program, "lp");
        assert_eq!(tried, vec!["xdg-open", "lp"]);

        let err = launch_print_with(&candidates, |cmd| {
            if cmd.program == "xdg-open" {
                RunnerOutcome::Failed("no display".to_owned())
            } else {
                RunnerOutcome::NotFound
            }
        })
        .expect_err("all candidates failed");
        match err {
            PrintError::LaunchFailed(msg) => {
                assert!(msg.contains("xdg-open: no display"), "got: {msg}");
                assert!(msg.contains("Export > PDF"), "got: {msg}");
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }
}
