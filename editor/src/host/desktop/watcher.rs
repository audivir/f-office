//! External file-change detection for local AI-agent and tool collaboration.
//!
//! Tracks the on-disk fingerprint (file length, modification time, and 64-bit FNV-1a content hash)
//! of the open `.docx` file so edits or redlines written externally (for example by `foffice edit`,
//! `foffice redline`, or an MCP coding agent) are detected reliably — even within a filesystem's
//! 1-second mtime granularity — while never mistaking the editor's own atomic saves for external
//! changes.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Grace window around the file's recorded mtime where we still hash contents to catch
/// same-second, same-length external overwrites.
const MTIME_GRANULARITY_WINDOW: Duration = Duration::from_secs(2);

/// Snapshot of a file's on-disk identity at the time it was opened or saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFingerprint {
    /// Byte length of the file.
    pub len: u64,
    /// Last modification time reported by the OS, if available.
    pub modified: Option<SystemTime>,
    /// Deterministic 64-bit FNV-1a hash of the file bytes.
    pub content_hash: u64,
}

impl FileFingerprint {
    /// Builds a fingerprint from the already-in-memory `bytes` and current OS metadata of `path`.
    #[must_use]
    pub fn from_bytes(path: &Path, bytes: &[u8]) -> Self {
        let modified = fs::metadata(path)
            .ok()
            .and_then(|meta| meta.modified().ok());
        Self {
            len: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            modified,
            content_hash: fnv1a_64(bytes),
        }
    }
}

/// Deterministic 64-bit FNV-1a hash over `bytes`.
#[must_use]
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Result of probing an open file on disk against its last known fingerprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalChange {
    /// File matches the last known content.
    Unchanged,
    /// File content changed on disk; carries the new bytes and updated fingerprint.
    Modified {
        bytes: Vec<u8>,
        fingerprint: FileFingerprint,
    },
    /// File is temporarily or permanently absent (e.g. deleted or mid-replace).
    Missing,
    /// File could not be read due to an OS I/O error.
    Unreadable(String),
}

/// Probes `path` on disk against `last_known` to detect external modifications.
#[must_use]
pub fn check_disk_change(path: &Path, last_known: &FileFingerprint) -> ExternalChange {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return ExternalChange::Missing,
        Err(err) => return ExternalChange::Unreadable(err.to_string()),
    };
    let current_len = meta.len();
    let current_mtime = meta.modified().ok();

    if current_len == last_known.len && current_mtime == last_known.modified {
        let within_granularity = current_mtime
            .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
            .is_none_or(|age| age < MTIME_GRANULARITY_WINDOW);
        if !within_granularity {
            return ExternalChange::Unchanged;
        }
    }

    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return ExternalChange::Missing,
        Err(err) => return ExternalChange::Unreadable(err.to_string()),
    };
    let hash = fnv1a_64(&bytes);
    if hash == last_known.content_hash {
        return ExternalChange::Unchanged;
    }

    let fingerprint = FileFingerprint {
        len: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        modified: fs::metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .or(current_mtime),
        content_hash: hash,
    };
    ExternalChange::Modified { bytes, fingerprint }
}

/// Policy action for a detected external file modification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalChangeAction {
    /// No local unsaved edits exist: auto-reload the updated file seamlessly.
    AutoReload,
    /// Unsaved local edits exist and this external version has not been dismissed yet: prompt user.
    PromptConflict,
    /// Already prompted/dismissed for this exact content hash, or a prompt is currently open.
    Ignore,
}

/// Per-window external-change state machine (pure logic, independently unit-testable).
#[derive(Clone, Debug, Default)]
pub struct DiskWatchState {
    /// Fingerprint of the file contents currently loaded or last saved by this window.
    last_known: Option<FileFingerprint>,
    /// External content hash that the user chose "Keep Local" for (suppresses duplicate prompts).
    dismissed_conflict_hash: Option<u64>,
    /// Whether a reload/keep conflict prompt is currently displayed to the user.
    prompt_open: bool,
}

impl DiskWatchState {
    /// Initializes watch state for an opened file (or `None` for an unsaved new document).
    #[must_use]
    pub const fn new(fingerprint: Option<FileFingerprint>) -> Self {
        Self {
            last_known: fingerprint,
            dismissed_conflict_hash: None,
            prompt_open: false,
        }
    }

    /// Returns the last known fingerprint of the document's file on disk.
    #[must_use]
    pub const fn last_known(&self) -> Option<FileFingerprint> {
        self.last_known
    }

    /// Records a clean open, reload, or completed atomic save by this editor window.
    pub fn note_synced(&mut self, fingerprint: FileFingerprint) {
        self.last_known = Some(fingerprint);
        self.dismissed_conflict_hash = None;
        self.prompt_open = false;
    }

    /// Decides how to handle a newly observed external modification with `new_hash`.
    pub fn on_external_modification(
        &mut self,
        new_hash: u64,
        has_unsaved_local_edits: bool,
    ) -> ExternalChangeAction {
        if self.prompt_open {
            return ExternalChangeAction::Ignore;
        }
        if !has_unsaved_local_edits {
            return ExternalChangeAction::AutoReload;
        }
        if self.dismissed_conflict_hash == Some(new_hash) {
            return ExternalChangeAction::Ignore;
        }
        self.prompt_open = true;
        ExternalChangeAction::PromptConflict
    }

    /// Records the user choosing "Keep Local" for external version `fingerprint`.
    pub fn keep_local(&mut self, fingerprint: FileFingerprint) {
        self.last_known = Some(fingerprint);
        self.dismissed_conflict_hash = Some(fingerprint.content_hash);
        self.prompt_open = false;
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        DiskWatchState, ExternalChange, ExternalChangeAction, FileFingerprint, check_disk_change,
    };

    static TEST_DIRS: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEST_DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "f-office-watch-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn detects_same_length_external_edits_and_suppresses_own_saves() {
        let dir = temp_dir("detect");
        let file = dir.join("contract.docx");
        fs::write(&file, b"version-1").expect("write v1");

        let fp1 = FileFingerprint::from_bytes(&file, b"version-1");
        assert_eq!(check_disk_change(&file, &fp1), ExternalChange::Unchanged);

        // Same-length overwrite within the same second (simulating fast CLI/agent edit).
        fs::write(&file, b"version-2").expect("write v2");
        let change = check_disk_change(&file, &fp1);
        let ExternalChange::Modified { bytes, fingerprint } = change else {
            panic!("expected Modified, got {change:?}");
        };
        assert_eq!(bytes, b"version-2");
        assert_ne!(fingerprint.content_hash, fp1.content_hash);

        // Recording our own save suppresses subsequent change detection.
        let mut watch = DiskWatchState::new(Some(fp1));
        watch.note_synced(fingerprint);
        assert_eq!(
            check_disk_change(&file, &watch.last_known().expect("known")),
            ExternalChange::Unchanged
        );

        // Missing file returns Missing cleanly without erroring or crashing.
        fs::remove_file(&file).expect("remove file");
        assert_eq!(
            check_disk_change(&file, &fingerprint),
            ExternalChange::Missing
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn conflict_policy_auto_reloads_when_clean_and_prompts_once_per_hash_when_dirty() {
        let fp1 = FileFingerprint {
            len: 10,
            modified: None,
            content_hash: 111,
        };
        let fp2 = FileFingerprint {
            len: 12,
            modified: None,
            content_hash: 222,
        };
        let fp3 = FileFingerprint {
            len: 14,
            modified: None,
            content_hash: 333,
        };

        let mut watch = DiskWatchState::new(Some(fp1));

        // Clean local state -> auto-reload immediately.
        assert_eq!(
            watch.on_external_modification(fp2.content_hash, false),
            ExternalChangeAction::AutoReload
        );

        // Dirty local state -> prompt once, ignore while prompt is open.
        assert_eq!(
            watch.on_external_modification(fp2.content_hash, true),
            ExternalChangeAction::PromptConflict
        );
        assert_eq!(
            watch.on_external_modification(fp2.content_hash, true),
            ExternalChangeAction::Ignore
        );

        // User chooses Keep Local -> same external hash is ignored on next poll.
        watch.keep_local(fp2);
        assert_eq!(
            watch.on_external_modification(fp2.content_hash, true),
            ExternalChangeAction::Ignore
        );

        // Another external edit arrives with a new hash -> prompts again.
        assert_eq!(
            watch.on_external_modification(fp3.content_hash, true),
            ExternalChangeAction::PromptConflict
        );
    }
}
