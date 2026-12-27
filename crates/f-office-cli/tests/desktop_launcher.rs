//! Integration tests for launching `f-office-desktop` through `foffice <file.docx>...` and
//! `foffice desktop [files...]`.

#![cfg(unix)]

use std::error::Error;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::{Duration, Instant};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

static SEQ: AtomicU64 = AtomicU64::new(1);

/// Keeps every start of a process out of the time in which a test writes a program file. The
/// tests run on threads of one process, a process that starts holds a copy of each open file of
/// this process until it runs its own program, and the system refuses to run a file that is open
/// for writing ("Text file busy"). A write of a program file takes the lock alone; a start of a
/// process shares it.
static PROGRAM_FILES: RwLock<()> = RwLock::new(());

/// A new empty folder for one test, in Cargo's folder for the temporary files of the tests. That
/// folder is on the file system of the built `foffice`, so a test can link the program there
/// instead of copying it.
fn temp_dir(label: &str) -> TestResult<PathBuf> {
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "foffice-launcher-int-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Runs `command` to its end and gives its output, as [`Command::output`] does, and starts it
/// while no test writes a program file.
fn run(command: &mut Command) -> io::Result<Output> {
    let child = {
        let _start = PROGRAM_FILES.read().unwrap_or_else(PoisonError::into_inner);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?
    };
    child.wait_with_output()
}

/// Puts the built `foffice` at `path`: a hard link to it, or a copy where the file system cannot
/// link it.
fn place_foffice(path: &Path) -> TestResult {
    let real_foffice = Path::new(env!("CARGO_BIN_EXE_foffice"));
    let _write = PROGRAM_FILES
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    if fs::hard_link(real_foffice, path).is_err() {
        fs::copy(real_foffice, path)?;
    }
    Ok(())
}

fn write_fake_desktop(script_path: &Path, marker: &Path, source_label: &str) -> TestResult {
    if let Some(parent) = script_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let script = format!(
        "#!/bin/sh\n\
         PATH=\"/usr/bin:/bin:$PATH\"\n\
         out='{marker}'\n\
         tmp=\"${{out}}.tmp\"\n\
         printf '%s\\n' '{source_label}' > \"$tmp\"\n\
         for arg in \"$@\"; do\n\
           printf 'arg:%s\\n' \"$arg\" >> \"$tmp\"\n\
         done\n\
         mv \"$tmp\" \"$out\"\n",
        marker = marker.display()
    );
    let _write = PROGRAM_FILES
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    fs::write(script_path, script)?;
    fs::set_permissions(script_path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn wait_for_marker(marker: &Path) -> TestResult<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(content) = fs::read_to_string(marker) {
            return Ok(content);
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!(
            "timed out waiting for fake desktop marker {}",
            marker.display()
        ),
    )
    .into())
}

fn has_system_desktop_installed() -> bool {
    Path::new("/usr/libexec/f-office-desktop").exists()
        || Path::new("/Applications/F-Office.app/Contents/MacOS/f-office-desktop").exists()
}

#[test]
fn foffice_positional_word_files_launch_desktop_detached_via_path() -> TestResult {
    if has_system_desktop_installed() {
        return Ok(());
    }
    let dir = temp_dir("path")?;
    let bin_dir = dir.join("bin");
    let home_dir = dir.join("home");
    fs::create_dir_all(&home_dir)?;
    let marker = dir.join("invoked.txt");
    write_fake_desktop(&bin_dir.join("f-office-desktop"), &marker, "path")?;

    let output = run(Command::new(env!("CARGO_BIN_EXE_foffice"))
        .args(["a.docx", "b.doc"])
        .env("PATH", &bin_dir)
        .env("HOME", &home_dir))?;
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"");

    let recorded = wait_for_marker(&marker)?;
    assert_eq!(recorded, "path\narg:a.docx\narg:b.doc\n");

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn foffice_desktop_subcommand_opens_empty_window_and_prefers_home_app_over_path() -> TestResult {
    if has_system_desktop_installed() {
        return Ok(());
    }
    let dir = temp_dir("home-app")?;
    let bin_dir = dir.join("bin");
    let home_dir = dir.join("home");
    let marker = dir.join("invoked.txt");
    write_fake_desktop(&bin_dir.join("f-office-desktop"), &marker, "path")?;
    write_fake_desktop(
        &home_dir.join("Applications/F-Office.app/Contents/MacOS/f-office-desktop"),
        &marker,
        "home-app",
    )?;

    let output = run(Command::new(env!("CARGO_BIN_EXE_foffice"))
        .args(["desktop"])
        .env("PATH", &bin_dir)
        .env("HOME", &home_dir))?;
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let recorded = wait_for_marker(&marker)?;
    assert_eq!(recorded, "home-app\n");

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn foffice_prefers_sibling_desktop_binary_next_to_executable() -> TestResult {
    let dir = temp_dir("sibling")?;
    let bundle_dir = dir.join("bundle");
    let bin_dir = dir.join("bin");
    let home_dir = dir.join("home");
    fs::create_dir_all(&bundle_dir)?;
    let bundled_foffice = bundle_dir.join("foffice");
    place_foffice(&bundled_foffice)?;

    let marker = dir.join("invoked.txt");
    write_fake_desktop(&bundle_dir.join("f-office-desktop"), &marker, "sibling")?;
    write_fake_desktop(
        &home_dir.join("Applications/F-Office.app/Contents/MacOS/f-office-desktop"),
        &marker,
        "home-app",
    )?;
    write_fake_desktop(&bin_dir.join("f-office-desktop"), &marker, "path")?;

    let output = run(Command::new(&bundled_foffice)
        .args(["report.docx"])
        .env("PATH", &bin_dir)
        .env("HOME", &home_dir))?;
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let recorded = wait_for_marker(&marker)?;
    assert_eq!(recorded, "sibling\narg:report.docx\n");

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn bare_foffice_launches_sibling_desktop_binary_detached() -> TestResult {
    let dir = temp_dir("bare-sibling")?;
    let bundle_dir = dir.join("bundle");
    fs::create_dir_all(&bundle_dir)?;
    let bundled_foffice = bundle_dir.join("foffice");
    place_foffice(&bundled_foffice)?;

    let marker = dir.join("invoked.txt");
    write_fake_desktop(
        &bundle_dir.join("f-office-desktop"),
        &marker,
        "bare-sibling",
    )?;

    let output = run(Command::new(&bundled_foffice)
        .env("PATH", "")
        .env("HOME", &dir))?;
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr, b"");
    assert_eq!(wait_for_marker(&marker)?, "bare-sibling\n");

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn bare_foffice_falls_back_to_help_when_desktop_absent() -> TestResult {
    if has_system_desktop_installed() {
        return Ok(());
    }
    let dir = temp_dir("bare-cli-only")?;
    let empty_home = dir.join("home");
    fs::create_dir_all(&empty_home)?;
    let bare = run(Command::new(env!("CARGO_BIN_EXE_foffice"))
        .env("PATH", "")
        .env("HOME", &empty_home))?;
    assert_eq!(bare.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bare.stderr).contains("Run `foffice --help`"));
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn foffice_missing_desktop_reports_download_hint() -> TestResult {
    if has_system_desktop_installed() {
        return Ok(());
    }
    let dir = temp_dir("cli-only")?;
    let empty_home = dir.join("home");
    fs::create_dir_all(&empty_home)?;
    let missing = run(Command::new(env!("CARGO_BIN_EXE_foffice"))
        .args(["report.docx"])
        .env("PATH", "")
        .env("HOME", &empty_home))?;
    assert!(!missing.status.success());
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(stderr.contains("https://f-office.org/download"), "{stderr}");
    assert!(stderr.contains("f-office-desktop"), "{stderr}");
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn foffice_preserves_help_typos_and_cli_commands() -> TestResult {
    let bin = env!("CARGO_BIN_EXE_foffice");

    // Explicit help flags still print help and exit 0.
    let short_help = run(Command::new(bin).args(["-h"]))?;
    assert!(short_help.status.success());
    assert!(String::from_utf8_lossy(&short_help.stdout).contains("Run `foffice --help`"));

    // Subcommand typos still get clap's usage error (exit 2).
    let typo = run(Command::new(bin).args(["conver"]))?;
    assert_eq!(typo.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&typo.stderr).contains("convert"));

    // Standard CLI commands work unaffected.
    let ver = run(Command::new(bin).args(["--version"]))?;
    assert!(ver.status.success());
    Ok(())
}
