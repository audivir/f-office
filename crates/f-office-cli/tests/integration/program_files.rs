//! The program files that the tests put in place and then run.
//!
//! The tests run on threads of one process. A process that one thread starts holds a copy of each
//! open file of this process until it runs its own program, and the system refuses to run a file
//! that is open for writing ("Text file busy"). So on Unix this process never opens a program file
//! for writing: a child process, `cp`, writes it, and no other process holds it open.

use std::fs;
use std::io;
use std::path::Path;

/// Copies the program `src` to `dst`, as a program that runs.
#[cfg(unix)]
pub fn copy_program(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Command;

    let status = Command::new("cp").arg(src).arg(dst).status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "cp {} {}: {status}",
            src.display(),
            dst.display()
        )));
    }
    fs::set_permissions(dst, fs::Permissions::from_mode(0o755))
}

/// Copies the program `src` to `dst`.
#[cfg(not(unix))]
pub fn copy_program(src: &Path, dst: &Path) -> io::Result<()> {
    fs::copy(src, dst).map(|_| ())
}

/// Writes the program `text` to `path`, as a program that runs: the text goes to a file beside
/// `path` that never runs, and [`copy_program`] copies that file to `path`.
#[cfg(unix)]
pub fn write_program(path: &Path, text: &str) -> io::Result<()> {
    let mut staged = path.as_os_str().to_owned();
    staged.push(".text");
    let staged = Path::new(&staged);
    fs::write(staged, text)?;
    copy_program(staged, path)?;
    fs::remove_file(staged)
}
