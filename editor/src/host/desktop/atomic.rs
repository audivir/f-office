//! Crash-safe atomic file writes: write to a unique sibling temporary file in the same directory,
//! flush and `sync_all()` it, preserve existing permissions and symlinks, atomically rename into
//! place, and sync the parent directory on Unix.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic counter keeping sibling temporary filenames distinct across concurrent writes.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Maximum attempts to pick a non-colliding sibling temp file name.
const MAX_TEMP_ATTEMPTS: usize = 64;

/// Atomically writes `bytes` to `path`.
///
/// If `path` is a symlink, the symlink target is updated atomically so the symlink itself stays
/// intact. Existing file permissions are preserved on overwrite. On any failure before rename,
/// the temporary file is removed and the original file at `path` remains untouched.
///
/// # Errors
///
/// Returns an `io::Error` if the parent directory is missing or unwritable, writing or syncing
/// the temporary file fails, or renaming into place fails.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = resolve_write_target(path)?;
    write_to_target(&target, bytes, Access::Keep)
}

/// Atomically writes `bytes` to `path` as a file that only its owner can read and write (`0600`
/// on Unix from the moment the temporary file exists, so no other user can open it in between),
/// for a secret such as a session token. A symlink at `path` is refused, so that the secret never
/// lands where the link points.
///
/// # Errors
///
/// Returns an `io::Error` of kind `PermissionDenied` when `path` is a symlink, and otherwise the
/// errors of [`write_atomic`].
pub fn write_atomic_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "refusing to write a private file through a symlink",
        ));
    }
    write_to_target(path, bytes, Access::OwnerOnly)
}

/// Creates `dir` and its parents, a new folder readable by its owner alone (`0700` on Unix).
///
/// # Errors
///
/// Returns the `io::Error` of the folder's creation.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Who may read the file that an atomic write leaves.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    /// The permissions of the file that the write replaces, or the default of a new file.
    Keep,
    /// The owner alone (`0600` on Unix).
    OwnerOnly,
}

fn write_to_target(target: &Path, bytes: &[u8], access: Access) -> io::Result<()> {
    let parent = target
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let existing_permissions = match access {
        Access::Keep => fs::metadata(target).ok().map(|meta| meta.permissions()),
        Access::OwnerOnly => None,
    };

    let (tmp_path, mut tmp_file) = create_sibling_temp(parent, target, access)?;

    let result = (|| -> io::Result<()> {
        tmp_file.write_all(bytes)?;
        tmp_file.flush()?;
        tmp_file.sync_all()?;
        if let Some(perms) = existing_permissions {
            // Preserve existing mode bits (e.g. 0o600/0o640) before swapping into place.
            let _ = tmp_file.set_permissions(perms);
        }
        drop(tmp_file);
        fs::rename(&tmp_path, target)?;
        sync_parent_dir(parent);
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Resolves `path` through symlinks so atomic rename replaces the target file rather than
/// clobbering the symlink itself.
fn resolve_write_target(path: &Path) -> io::Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if let Ok(canonical) = fs::canonicalize(path) {
                return Ok(canonical);
            }
            // Dangling symlink: resolve relative link target against the symlink's parent.
            let link = fs::read_link(path)?;
            if link.is_absolute() {
                Ok(link)
            } else {
                let base = path.parent().unwrap_or_else(|| Path::new("."));
                Ok(base.join(link))
            }
        }
        _ => Ok(path.to_path_buf()),
    }
}

/// Creates a new exclusive sibling temp file in `parent` named `.<file>.tmp.<pid>.<n>`, readable
/// by its owner alone from its creation when `access` asks for it.
fn create_sibling_temp(
    parent: &Path,
    target: &Path,
    access: Access,
) -> io::Result<(PathBuf, File)> {
    let stem = target
        .file_name()
        .map_or_else(|| OsString::from("document"), OsString::from);
    let pid = std::process::id();

    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = OsString::from(".");
        name.push(&stem);
        name.push(format!(".tmp.{pid}.{seq}"));
        let candidate = parent.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if access == Access::OwnerOnly {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = access;
        match options.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique temporary file for atomic save",
    ))
}

/// Best-effort fsync of the parent directory so the rename entry itself is durable on POSIX.
fn sync_parent_dir(parent: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = parent;
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{write_atomic, write_atomic_private};

    static TEST_DIRS: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEST_DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "f-office-atomic-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn atomic_write_creates_overwrites_and_leaves_no_temp_files() {
        let dir = temp_dir("basic");
        let file = dir.join("brief.docx");

        write_atomic(&file, b"v1").expect("initial atomic write");
        assert_eq!(fs::read(&file).expect("read v1"), b"v1");

        write_atomic(&file, b"version two").expect("overwrite atomic write");
        assert_eq!(fs::read(&file).expect("read v2"), b"version two");

        let entries: Vec<String> = fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        assert_eq!(entries, vec!["brief.docx".to_owned()]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_atomic_write_leaves_original_intact_and_no_temp_leftovers() {
        let dir = temp_dir("error");
        let existing = dir.join("keep.docx");
        write_atomic(&existing, b"original bytes").expect("seed file");

        // Writing into a missing subdirectory must fail without touching existing sibling files.
        let missing = dir.join("does-not-exist").join("keep.docx");
        assert!(write_atomic(&missing, b"bad").is_err());
        assert_eq!(fs::read(&existing).expect("read intact"), b"original bytes");

        // Writing over a directory path fails at rename and must clean up its sibling temp file.
        let subdir = dir.join("a-directory.docx");
        fs::create_dir(&subdir).expect("create subdir");
        assert!(write_atomic(&subdir, b"cannot replace dir").is_err());

        let leftovers: Vec<String> = fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .filter(|name| name.contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_preserves_unix_permissions_and_symlinks() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let dir = temp_dir("unix");
        let target = dir.join("real.docx");
        write_atomic(&target, b"first").expect("write target");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).expect("chmod 600");

        let link = dir.join("alias.docx");
        symlink(&target, &link).expect("create symlink");

        write_atomic(&link, b"second").expect("atomic write via symlink");
        assert!(
            fs::symlink_metadata(&link)
                .expect("symlink metadata")
                .file_type()
                .is_symlink(),
            "symlink must stay a symlink"
        );
        assert_eq!(fs::read(&target).expect("read target"), b"second");
        let mode = fs::metadata(&target)
            .expect("target metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "file permissions must be preserved");

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn private_write_is_owner_only_from_creation_and_refuses_symlinks() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let dir = temp_dir("private");
        let secret = dir.join("session-token");
        write_atomic_private(&secret, b"one").expect("write private file");
        let mode =
            |path: &std::path::Path| fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode(&secret), 0o600);
        // A file that was readable by others becomes the owner's alone on overwrite.
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o644)).expect("loosen");
        write_atomic_private(&secret, b"two").expect("overwrite private file");
        assert_eq!(mode(&secret), 0o600);
        assert_eq!(fs::read(&secret).expect("read"), b"two");

        let decoy = dir.join("decoy");
        fs::write(&decoy, b"keep").expect("write decoy");
        let link = dir.join("link");
        symlink(&decoy, &link).expect("symlink");
        let err = write_atomic_private(&link, b"secret").expect_err("symlink refused");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&decoy).expect("read decoy"), b"keep");

        let leftovers: Vec<_> = fs::read_dir(&dir)
            .expect("list")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "no temp files left");
        let _ = fs::remove_dir_all(&dir);
    }
}
