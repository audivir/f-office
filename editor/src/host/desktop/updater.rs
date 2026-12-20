//! Ed25519-signed atomic desktop updater with health-check probe and automatic rollback.
//!
//! Security and durability invariants:
//! 1. Every `releases.json` manifest and every downloaded update artifact must pass strict
//!    RFC 8032 Ed25519 signature verification (`verify_strict`) and SHA-256 + byte-size validation
//!    against a pinned trusted public key BEFORE any file beside the installed binary/bundle is
//!    touched.
//! 2. Verified payloads are staged beside the installed target on the same filesystem, synced,
//!    and probed via a health check (`--self-check`) before swapping.
//! 3. During the swap, the previous working version is renamed to a sibling backup path until
//!    the new version passes post-swap verification. Any failure triggers immediate rollback, and
//!    [`recover_interrupted_update`] repairs any partial staging or mid-swap crash on next run.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::atomic::write_atomic;

/// Expected release manifest schema version.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Pinned 32-byte Ed25519 public key used to verify release manifests and artifact archives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedPublicKey {
    key: VerifyingKey,
}

impl TrustedPublicKey {
    /// Parses a 64-character hexadecimal Ed25519 public key.
    ///
    /// # Errors
    ///
    /// Returns [`UpdateError::InvalidPublicKey`] if the hex length or curve point is invalid.
    pub fn from_hex(hex_str: &str) -> Result<Self, UpdateError> {
        let bytes = hex::decode(hex_str.trim())
            .map_err(|err| UpdateError::InvalidPublicKey(err.to_string()))?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| UpdateError::InvalidPublicKey("expected 32-byte key".to_owned()))?;
        let key = VerifyingKey::from_bytes(&arr)
            .map_err(|err| UpdateError::InvalidPublicKey(err.to_string()))?;
        Ok(Self { key })
    }

    /// Constructs a [`TrustedPublicKey`] directly from a [`VerifyingKey`].
    #[must_use]
    pub const fn from_verifying_key(key: VerifyingKey) -> Self {
        Self { key }
    }

    /// Verifies a 128-character hexadecimal Ed25519 signature strictly over `message`.
    ///
    /// # Errors
    ///
    /// Returns [`UpdateError::InvalidSignature`] if decoding or strict verification fails.
    pub fn verify_hex(&self, message: &[u8], signature_hex: &str) -> Result<(), UpdateError> {
        let sig_bytes = hex::decode(signature_hex.trim())
            .map_err(|err| UpdateError::InvalidSignature(err.to_string()))?;
        let sig_arr: [u8; 64] = sig_bytes
            .try_into()
            .map_err(|_| UpdateError::InvalidSignature("expected 64-byte signature".to_owned()))?;
        let sig = Signature::from_bytes(&sig_arr);
        self.key
            .verify_strict(message, &sig)
            .map_err(|err| UpdateError::InvalidSignature(err.to_string()))
    }
}

/// Signed release manifest (`releases.json`) published by `editor/packaging/release_manifest.py`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub version: String,
    pub published_at: String,
    #[serde(default)]
    pub notes_url: String,
    pub artifacts: BTreeMap<String, ReleaseArtifact>,
}

/// One platform artifact entry inside [`ReleaseManifest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseArtifact {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub signature: String,
}

/// Durable phase record written beside the installed target so crashes during staging or swap
/// can be recovered cleanly on the next startup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SwapPhase {
    Staging,
    Swapping,
    Committed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct UpdateStateRecord {
    phase: SwapPhase,
    target_version: String,
}

/// Summary returned after an interrupted-update recovery pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryAction {
    /// No leftover update state was present.
    NoneNeeded,
    /// Removed orphaned staging/backup files; installed target was already intact.
    CleanedStaleArtifacts,
    /// Restored the previous working version from backup after an interrupted swap.
    RestoredPreviousVersion,
}

/// Outcome of a successful verified update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedUpdate {
    pub version: String,
    pub installed_path: PathBuf,
}

/// Why an update verification, staging, or swap step failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    InvalidPublicKey(String),
    InvalidSignature(String),
    MalformedManifest(String),
    UnsupportedPlatform(String),
    NotNewer { current: String, candidate: String },
    SizeMismatch { expected: u64, actual: u64 },
    ChecksumMismatch { expected: String, actual: String },
    HealthCheckFailed(String),
    Io(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPublicKey(msg) => write!(f, "invalid updater public key: {msg}"),
            Self::InvalidSignature(msg) => write!(f, "invalid Ed25519 signature: {msg}"),
            Self::MalformedManifest(msg) => write!(f, "malformed release manifest: {msg}"),
            Self::UnsupportedPlatform(target) => {
                write!(f, "release manifest has no artifact for platform {target}")
            }
            Self::NotNewer { current, candidate } => write!(
                f,
                "release {candidate} is not newer than installed version {current}"
            ),
            Self::SizeMismatch { expected, actual } => write!(
                f,
                "downloaded update size mismatch (expected {expected} bytes, got {actual})"
            ),
            Self::ChecksumMismatch { expected, actual } => write!(
                f,
                "downloaded update SHA-256 mismatch (expected {expected}, got {actual})"
            ),
            Self::HealthCheckFailed(msg) => {
                write!(f, "staged update failed startup health check: {msg}")
            }
            Self::Io(msg) => write!(f, "updater filesystem error: {msg}"),
        }
    }
}

impl std::error::Error for UpdateError {}

/// Parses a `major.minor.patch` numeric triple (ignoring leading `v` or `-prerelease` suffix for
/// ordering; prereleases sort below their final release).
fn parse_semver(version: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = version.trim().trim_start_matches('v');
    let (core, is_prerelease) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, is_prerelease))
}

/// Returns `true` when `candidate` is strictly newer than `current`.
#[must_use]
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some((cmaj, cmin, cpat, cpre)), Some((nmaj, nmin, npat, npre))) =
        (parse_semver(current), parse_semver(candidate))
    else {
        return false;
    };
    (nmaj, nmin, npat, !npre) > (cmaj, cmin, cpat, !cpre)
}

/// Returns the canonical manifest target key for the current OS and CPU architecture
/// (for example `"macos-aarch64"` or `"linux-x86_64"`).
#[must_use]
pub fn current_platform_target() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Computes lowercase hex SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex::encode(digest)
}

/// Verifies `releases.json` bytes against `signature_hex` and `trusted_key`, then parses it.
///
/// # Errors
///
/// Returns [`UpdateError::InvalidSignature`] if signature verification fails or
/// [`UpdateError::MalformedManifest`] if JSON or schema version is invalid.
pub fn verify_manifest(
    manifest_bytes: &[u8],
    signature_hex: &str,
    trusted_key: &TrustedPublicKey,
) -> Result<ReleaseManifest, UpdateError> {
    trusted_key.verify_hex(manifest_bytes, signature_hex)?;
    let manifest: ReleaseManifest = serde_json::from_slice(manifest_bytes)
        .map_err(|err| UpdateError::MalformedManifest(err.to_string()))?;
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(UpdateError::MalformedManifest(format!(
            "unsupported schema_version {}",
            manifest.schema_version
        )));
    }
    if parse_semver(&manifest.version).is_none() {
        return Err(UpdateError::MalformedManifest(format!(
            "invalid version {:?}",
            manifest.version
        )));
    }
    Ok(manifest)
}

/// Verifies downloaded artifact bytes against `expected` size, SHA-256, and Ed25519 signature.
///
/// # Errors
///
/// Returns [`UpdateError::SizeMismatch`], [`UpdateError::ChecksumMismatch`], or
/// [`UpdateError::InvalidSignature`] on any mismatch or tampering.
pub fn verify_artifact(
    artifact_bytes: &[u8],
    expected: &ReleaseArtifact,
    trusted_key: &TrustedPublicKey,
) -> Result<(), UpdateError> {
    let actual_size = artifact_bytes.len() as u64;
    if actual_size != expected.size {
        return Err(UpdateError::SizeMismatch {
            expected: expected.size,
            actual: actual_size,
        });
    }
    let actual_sha = sha256_hex(artifact_bytes);
    if actual_sha != expected.sha256.trim().to_ascii_lowercase() {
        return Err(UpdateError::ChecksumMismatch {
            expected: expected.sha256.clone(),
            actual: actual_sha,
        });
    }
    trusted_key.verify_hex(artifact_bytes, &expected.signature)?;
    Ok(())
}

/// Computes the sibling staging, backup, and state file paths beside `installed_path`.
struct UpdatePaths {
    staging_dir: PathBuf,
    staged_target: PathBuf,
    backup_path: PathBuf,
    state_path: PathBuf,
}

impl UpdatePaths {
    fn for_target(installed_path: &Path) -> Result<Self, UpdateError> {
        let parent = installed_path.parent().ok_or_else(|| {
            UpdateError::Io(format!(
                "installed path has no parent directory: {}",
                installed_path.display()
            ))
        })?;
        let name = installed_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| {
                UpdateError::Io(format!(
                    "installed path has no valid filename: {}",
                    installed_path.display()
                ))
            })?;
        let staging_dir = parent.join(format!(".{name}.update-staging"));
        let staged_target = staging_dir.join(name);
        let backup_path = parent.join(format!(".{name}.update-backup"));
        let state_path = parent.join(format!(".{name}.update-state.json"));
        Ok(Self {
            staging_dir,
            staged_target,
            backup_path,
            state_path,
        })
    }
}

fn remove_path_if_exists(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_dir() {
            let _ = fs::remove_dir_all(path);
        } else {
            let _ = fs::remove_file(path);
        }
    }
}

/// Repairs any leftover staging or interrupted swap artifacts beside `installed_path`.
///
/// - If a previous swap crashed after moving `installed_path` to backup and before moving the
///   staged binary in, this restores the backup back to `installed_path` so the previous working
///   version keeps working seamlessly.
/// - If a previous download/staging crashed while `installed_path` remained intact, this removes
///   the orphaned staging/backup/state files.
///
/// # Errors
///
/// Returns [`UpdateError::Io`] if restoring a missing target from backup fails.
pub fn recover_interrupted_update(installed_path: &Path) -> Result<RecoveryAction, UpdateError> {
    let paths = UpdatePaths::for_target(installed_path)?;
    let has_staging = paths.staging_dir.exists();
    let has_backup = paths.backup_path.exists();
    let has_state = paths.state_path.exists();

    if !has_staging && !has_backup && !has_state {
        return Ok(RecoveryAction::NoneNeeded);
    }

    if !installed_path.exists() && has_backup {
        fs::rename(&paths.backup_path, installed_path).map_err(|err| {
            UpdateError::Io(format!(
                "could not restore previous version from backup: {err}"
            ))
        })?;
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.state_path);
        return Ok(RecoveryAction::RestoredPreviousVersion);
    }

    remove_path_if_exists(&paths.staging_dir);
    remove_path_if_exists(&paths.backup_path);
    remove_path_if_exists(&paths.state_path);
    Ok(RecoveryAction::CleanedStaleArtifacts)
}

/// Runs `<executable> --self-check` and verifies it exits cleanly with status 0.
///
/// Retries briefly on Unix `ETXTBSY` (`ExecutableFileBusy`), which can occur momentarily when a
/// sibling thread forks concurrently with closing a freshly written executable file descriptor.
///
/// # Errors
///
/// Returns [`UpdateError::HealthCheckFailed`] if the binary fails to launch or exits non-zero.
pub fn run_self_check_probe(executable: &Path) -> Result<(), UpdateError> {
    let mut attempt = 0_u8;
    let output = loop {
        match Command::new(executable)
            .arg("--self-check")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(output) => break output,
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 8 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(err) => return Err(UpdateError::HealthCheckFailed(err.to_string())),
        }
    };
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if stderr.is_empty() {
            format!("exited with {}", output.status)
        } else {
            stderr
        };
        Err(UpdateError::HealthCheckFailed(detail))
    }
}

fn write_state(path: &Path, phase: SwapPhase, target_version: &str) -> Result<(), UpdateError> {
    let record = UpdateStateRecord {
        phase,
        target_version: target_version.to_owned(),
    };
    let bytes = serde_json::to_vec(&record).map_err(|err| UpdateError::Io(err.to_string()))?;
    write_atomic(path, &bytes).map_err(|err| UpdateError::Io(err.to_string()))
}

fn write_executable_staged_file(path: &Path, bytes: &[u8]) -> Result<(), UpdateError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o755);
    }
    let mut file = options
        .open(path)
        .map_err(|err| UpdateError::Io(err.to_string()))?;
    file.write_all(bytes)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all())
        .map_err(|err| UpdateError::Io(err.to_string()))
}

/// Verifies a signed manifest + downloaded binary payload, stages it beside `installed_path`,
/// probes it with `health_check`, atomically swaps it in while keeping the prior working version
/// as backup, verifies post-swap health (rolling back on failure), and cleans up.
///
/// # Errors
///
/// Returns an [`UpdateError`] on any signature, checksum, version, health-check, or I/O failure.
/// On every failure path, the previously installed working version remains intact at
/// `installed_path`.
#[allow(clippy::too_many_arguments)]
pub fn apply_verified_update_with<F>(
    installed_path: &Path,
    current_version: &str,
    platform_target: &str,
    manifest_bytes: &[u8],
    manifest_signature_hex: &str,
    artifact_bytes: &[u8],
    trusted_key: &TrustedPublicKey,
    mut health_check: F,
) -> Result<AppliedUpdate, UpdateError>
where
    F: FnMut(&Path) -> Result<(), UpdateError>,
{
    // 1. Recover any leftover state from an earlier interrupted run.
    let _ = recover_interrupted_update(installed_path)?;

    // 2. Cryptographically verify manifest, version, size, SHA-256, and artifact Ed25519 signature
    //    BEFORE touching anything on disk.
    let manifest = verify_manifest(manifest_bytes, manifest_signature_hex, trusted_key)?;
    if !is_newer_version(current_version, &manifest.version) {
        return Err(UpdateError::NotNewer {
            current: current_version.to_owned(),
            candidate: manifest.version,
        });
    }
    let artifact = manifest
        .artifacts
        .get(platform_target)
        .ok_or_else(|| UpdateError::UnsupportedPlatform(platform_target.to_owned()))?;
    verify_artifact(artifact_bytes, artifact, trusted_key)?;

    // 3. Stage the verified binary beside the installed binary on the same filesystem.
    let paths = UpdatePaths::for_target(installed_path)?;
    write_state(&paths.state_path, SwapPhase::Staging, &manifest.version)?;
    fs::create_dir_all(&paths.staging_dir).map_err(|err| UpdateError::Io(err.to_string()))?;
    if let Err(err) = write_executable_staged_file(&paths.staged_target, artifact_bytes) {
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.state_path);
        return Err(err);
    }

    // 4. Health-check the staged binary BEFORE touching the installed working version.
    if let Err(err) = health_check(&paths.staged_target) {
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.state_path);
        return Err(err);
    }

    // 5. Atomic swap: move old working version to backup, move staged version into place.
    write_state(&paths.state_path, SwapPhase::Swapping, &manifest.version)?;
    let had_previous = installed_path.exists();
    if had_previous && let Err(err) = fs::rename(installed_path, &paths.backup_path) {
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.state_path);
        return Err(UpdateError::Io(format!(
            "could not move current version to backup: {err}"
        )));
    }

    if let Err(err) = fs::rename(&paths.staged_target, installed_path) {
        if had_previous && paths.backup_path.exists() {
            let _ = fs::rename(&paths.backup_path, installed_path);
        }
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.state_path);
        return Err(UpdateError::Io(format!(
            "could not move staged update into place: {err}"
        )));
    }

    // 6. Verify the newly installed target starts cleanly; roll back immediately on failure.
    if let Err(err) = health_check(installed_path) {
        remove_path_if_exists(installed_path);
        if had_previous && paths.backup_path.exists() {
            let _ = fs::rename(&paths.backup_path, installed_path);
        }
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.state_path);
        return Err(err);
    }

    let _ = write_state(&paths.state_path, SwapPhase::Committed, &manifest.version);
    remove_path_if_exists(&paths.staging_dir);
    remove_path_if_exists(&paths.backup_path);
    remove_path_if_exists(&paths.state_path);

    Ok(AppliedUpdate {
        version: manifest.version,
        installed_path: installed_path.to_path_buf(),
    })
}

/// Applies a verified update using the default [`run_self_check_probe`] health check.
///
/// # Errors
///
/// Returns [`UpdateError`] on verification, health-check, or filesystem failure.
pub fn apply_verified_update(
    installed_path: &Path,
    current_version: &str,
    platform_target: &str,
    manifest_bytes: &[u8],
    manifest_signature_hex: &str,
    artifact_bytes: &[u8],
    trusted_key: &TrustedPublicKey,
) -> Result<AppliedUpdate, UpdateError> {
    apply_verified_update_with(
        installed_path,
        current_version,
        platform_target,
        manifest_bytes,
        manifest_signature_hex,
        artifact_bytes,
        trusted_key,
        run_self_check_probe,
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    use ed25519_dalek::{Signer as _, SigningKey};

    use super::{
        MANIFEST_SCHEMA_VERSION, RecoveryAction, ReleaseArtifact, ReleaseManifest,
        TrustedPublicKey, UpdateError, UpdatePaths, apply_verified_update,
        apply_verified_update_with, is_newer_version, recover_interrupted_update,
        run_self_check_probe, sha256_hex,
    };

    static TEST_DIRS: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEST_DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "f-office-updater-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn test_keypair(seed_byte: u8) -> (SigningKey, TrustedPublicKey) {
        let signing = SigningKey::from_bytes(&[seed_byte; 32]);
        let verifying = TrustedPublicKey::from_verifying_key(signing.verifying_key());
        (signing, verifying)
    }

    fn write_executable_script(path: &Path, script: &str) {
        fs::write(path, script).expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
        }
    }

    fn sign_release(
        signing: &SigningKey,
        version: &str,
        target: &str,
        artifact_bytes: &[u8],
    ) -> (Vec<u8>, String) {
        let art_sig = signing.sign(artifact_bytes);
        let mut artifacts = BTreeMap::new();
        artifacts.insert(
            target.to_owned(),
            ReleaseArtifact {
                url: format!("https://f-office.org/downloads/{version}/f-office"),
                sha256: sha256_hex(artifact_bytes),
                size: artifact_bytes.len() as u64,
                signature: hex::encode(art_sig.to_bytes()),
            },
        );
        let manifest = ReleaseManifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            version: version.to_owned(),
            published_at: "2026-12-20T16:00:00Z".to_owned(),
            notes_url: format!("https://f-office.org/releases/{version}"),
            artifacts,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).expect("serialize manifest");
        let manifest_sig = hex::encode(signing.sign(&manifest_bytes).to_bytes());
        (manifest_bytes, manifest_sig)
    }

    fn run_version(path: &Path) -> String {
        let mut attempt = 0_u8;
        let out = loop {
            match Command::new(path).arg("--version").output() {
                Ok(out) => break out,
                Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 8 => {
                    attempt += 1;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(err) => panic!("run installed binary failed: {err}"),
            }
        };
        assert!(out.status.success(), "binary failed to run");
        String::from_utf8(out.stdout)
            .expect("utf8")
            .trim()
            .to_owned()
    }

    #[test]
    fn semver_ordering_allows_upgrades_and_refuses_downgrades() {
        assert!(is_newer_version("0.12.3", "0.12.4"));
        assert!(is_newer_version("0.12.3", "0.13.0"));
        assert!(is_newer_version("0.12.3-rc1", "0.12.3"));
        assert!(!is_newer_version("0.12.3", "0.12.3"));
        assert!(!is_newer_version("0.12.4", "0.12.3"));
        assert!(!is_newer_version("0.12.3", "0.12.3-rc1"));
    }

    #[test]
    fn valid_signed_upgrade_replaces_binary_and_preserves_user_config_and_documents() {
        let root = temp_dir("valid-upgrade");
        let bin_path = root.join("f-office");
        let user_config = root.join("config.json");
        let user_doc = root.join("contract.docx");

        write_executable_script(
            &bin_path,
            "#!/bin/sh\nif [ \"$1\" = \"--self-check\" ]; then echo ok 0.12.3; else echo f-office 0.12.3; fi\n",
        );
        fs::write(
            &user_config,
            r#"{"theme":"dark","recent_files":["contract.docx"]}"#,
        )
        .expect("write config");
        fs::write(&user_doc, b"precious-user-docx").expect("write doc");

        let (signing, trusted) = test_keypair(0x42);
        let v2_bytes = b"#!/bin/sh\nif [ \"$1\" = \"--self-check\" ]; then echo ok 0.12.4; else echo f-office 0.12.4; fi\n";
        let (manifest_bytes, manifest_sig) =
            sign_release(&signing, "0.12.4", "linux-x86_64", v2_bytes);

        let applied = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &manifest_bytes,
            &manifest_sig,
            v2_bytes,
            &trusted,
        )
        .expect("verified v1 -> v2 upgrade succeeds");

        assert_eq!(applied.version, "0.12.4");
        assert_eq!(run_version(&bin_path), "f-office 0.12.4");
        assert!(run_self_check_probe(&bin_path).is_ok());

        // User settings and documents remain byte-for-byte untouched.
        assert_eq!(
            fs::read_to_string(&user_config).expect("read config"),
            r#"{"theme":"dark","recent_files":["contract.docx"]}"#
        );
        assert_eq!(
            fs::read(&user_doc).expect("read doc"),
            b"precious-user-docx"
        );

        // No leftover staging/backup/state files.
        let paths = UpdatePaths::for_target(&bin_path).expect("paths");
        assert!(!paths.staging_dir.exists());
        assert!(!paths.backup_path.exists());
        assert!(!paths.state_path.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn damaged_download_and_invalid_signatures_are_rejected_leaving_v1_intact() {
        let root = temp_dir("reject-bad");
        let bin_path = root.join("f-office");
        write_executable_script(&bin_path, "#!/bin/sh\necho f-office 0.12.3\n");

        let (trusted_signing, trusted_pub) = test_keypair(0x11);
        let (evil_signing, _) = test_keypair(0x99);
        let v2_bytes = b"#!/bin/sh\necho f-office 0.12.4\n";
        let (manifest_bytes, manifest_sig) =
            sign_release(&trusted_signing, "0.12.4", "linux-x86_64", v2_bytes);

        // (a) Damaged download (flipped byte, same length -> ChecksumMismatch).
        let mut damaged = v2_bytes.to_vec();
        damaged[0] ^= 0xFF;
        let err = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &manifest_bytes,
            &manifest_sig,
            &damaged,
            &trusted_pub,
        )
        .expect_err("damaged download must be rejected");
        assert!(
            matches!(err, UpdateError::ChecksumMismatch { .. }),
            "got {err:?}"
        );
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");

        // (b) Truncated download -> SizeMismatch.
        let err = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &manifest_bytes,
            &manifest_sig,
            &v2_bytes[..10],
            &trusted_pub,
        )
        .expect_err("truncated download must be rejected");
        assert!(
            matches!(err, UpdateError::SizeMismatch { .. }),
            "got {err:?}"
        );
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");

        // (c) Untrusted signing key -> InvalidSignature.
        let (evil_manifest, evil_sig) =
            sign_release(&evil_signing, "0.12.4", "linux-x86_64", v2_bytes);
        let err = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &evil_manifest,
            &evil_sig,
            v2_bytes,
            &trusted_pub,
        )
        .expect_err("untrusted key must be rejected");
        assert!(
            matches!(err, UpdateError::InvalidSignature(_)),
            "got {err:?}"
        );
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");

        // (d) Tampered manifest bytes -> InvalidSignature.
        let mut tampered_manifest = manifest_bytes.clone();
        tampered_manifest.push(b' ');
        let err = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &tampered_manifest,
            &manifest_sig,
            v2_bytes,
            &trusted_pub,
        )
        .expect_err("tampered manifest must be rejected");
        assert!(
            matches!(err, UpdateError::InvalidSignature(_)),
            "got {err:?}"
        );
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");

        // (e) Signed binary that crashes on --self-check -> HealthCheckFailed, v1 untouched.
        let broken_v2 = b"#!/bin/sh\nexit 42\n";
        let (broken_manifest, broken_sig) =
            sign_release(&trusted_signing, "0.12.4", "linux-x86_64", broken_v2);
        let err = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &broken_manifest,
            &broken_sig,
            broken_v2,
            &trusted_pub,
        )
        .expect_err("broken staged binary must be rejected");
        assert!(
            matches!(err, UpdateError::HealthCheckFailed(_)),
            "got {err:?}"
        );
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn interrupted_update_recovers_cleanly_and_rolls_back_on_post_swap_failure() {
        let root = temp_dir("interrupted");
        let bin_path = root.join("f-office");
        write_executable_script(&bin_path, "#!/bin/sh\necho f-office 0.12.3\n");
        let paths = UpdatePaths::for_target(&bin_path).expect("paths");

        // Case A: Crash partway through staging (partial file in staging_dir, v1 still in place).
        fs::create_dir_all(&paths.staging_dir).expect("staging dir");
        fs::write(&paths.staged_target, b"partial-corrupt-download").expect("partial staged");
        fs::write(
            &paths.state_path,
            br#"{"phase":"staging","target_version":"0.12.4"}"#,
        )
        .expect("state");

        assert_eq!(
            recover_interrupted_update(&bin_path).expect("recover staging"),
            RecoveryAction::CleanedStaleArtifacts
        );
        assert!(!paths.staging_dir.exists());
        assert!(!paths.state_path.exists());
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");

        // Case B: Crash mid-swap (v1 moved to backup_path, installed_path missing).
        fs::rename(&bin_path, &paths.backup_path).expect("simulate mid-swap crash");
        fs::write(
            &paths.state_path,
            br#"{"phase":"swapping","target_version":"0.12.4"}"#,
        )
        .expect("state");
        assert!(!bin_path.exists());

        assert_eq!(
            recover_interrupted_update(&bin_path).expect("recover mid-swap"),
            RecoveryAction::RestoredPreviousVersion
        );
        assert!(bin_path.exists());
        assert!(!paths.backup_path.exists());
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");

        // Case C: Staged pre-swap probe passes, but post-swap probe fails -> automatic rollback.
        let (signing, trusted) = test_keypair(0x77);
        let v2_bytes = b"#!/bin/sh\necho f-office 0.12.4\n";
        let (manifest_bytes, manifest_sig) =
            sign_release(&signing, "0.12.4", "linux-x86_64", v2_bytes);

        let mut calls = 0_u32;
        let err = apply_verified_update_with(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &manifest_bytes,
            &manifest_sig,
            v2_bytes,
            &trusted,
            |_path| {
                calls += 1;
                if calls == 1 {
                    Ok(())
                } else {
                    Err(UpdateError::HealthCheckFailed(
                        "simulated post-swap crash".to_owned(),
                    ))
                }
            },
        )
        .expect_err("post-swap failure must roll back");
        assert!(matches!(err, UpdateError::HealthCheckFailed(_)));
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");
        assert!(!paths.staging_dir.exists());
        assert!(!paths.backup_path.exists());
        assert!(!paths.state_path.exists());

        let _ = fs::remove_dir_all(&root);
    }
}
