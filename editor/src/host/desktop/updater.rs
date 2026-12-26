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
use gpui::SharedString;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::atomic::write_atomic;
use super::http;
use crate::channel::Channel;
use crate::chrome::CustomItem;
use crate::chrome::command_table::TopMenu;
pub use crate::chrome::{CHECK_FOR_UPDATES_ITEM_ID, WHATS_NEW_ITEM_ID};
use crate::host::log_error;

/// Expected release manifest schema version.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Default HTTPS release manifest URL on `f-office.org` for [`Channel::CURRENT`].
pub const DEFAULT_UPDATE_MANIFEST_URL: &str = Channel::CURRENT.update_manifest_url();

/// Pinned production Ed25519 release signing public key (64 hex chars = 32 bytes).
pub const DEFAULT_UPDATE_PUBKEY_HEX: &str =
    "52428b9da968a905d28577b367d5d56f9f685112b1deb8edff3aab6de98369b2";

/// Environment variable overriding the release manifest URL (used for offline localhost testing).
pub const UPDATE_MANIFEST_URL_ENV: &str = "F_OFFICE_UPDATE_MANIFEST_URL";

/// Environment variable supplying the 64-hex-character Ed25519 release signing public key.
pub const UPDATE_PUBKEY_HEX_ENV: &str = "F_OFFICE_UPDATE_PUBKEY_HEX";

/// Upper bound on downloaded `releases.json` size (1 MiB).
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;

/// Upper bound on downloaded `releases.json.sig` size (4 KiB).
const MAX_SIGNATURE_BYTES: usize = 4 * 1024;

/// Upper bound on a downloaded release artifact archive or binary (512 MiB).
const MAX_ARTIFACT_BYTES: usize = 512 * 1024 * 1024;

/// Builds the desktop-only `Help -> Check for updates…` menu item.
#[must_use]
pub fn check_for_updates_item() -> CustomItem {
    CustomItem {
        id: SharedString::new_static(CHECK_FOR_UPDATES_ITEM_ID),
        menu: TopMenu::Help,
        top_group: None,
        label: SharedString::new_static("Check for updates…"),
        key: None,
    }
}

/// Builds the desktop-only `Help -> What's New` menu item.
#[must_use]
pub fn whats_new_item() -> CustomItem {
    CustomItem {
        id: SharedString::new_static(WHATS_NEW_ITEM_ID),
        menu: TopMenu::Help,
        top_group: None,
        label: SharedString::new_static("What's New"),
        key: None,
    }
}

/// How the running desktop executable is installed on the host operating system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallKind {
    /// macOS application bundle (`.../F-Office.app/Contents/MacOS/f-office-desktop`).
    MacOsAppBundle {
        bundle: PathBuf,
        executable: PathBuf,
    },
    /// Linux system package-manager install (e.g. `/usr/libexec/f-office-desktop` from `.deb` or `.rpm`).
    ManagedByPackageManager {
        manager: &'static str,
        upgrade_command: &'static str,
        binary: PathBuf,
    },
    /// User-writable standalone binary (e.g. `~/.local/bin/f-office` or development/test binary).
    StandaloneBinary(PathBuf),
}

/// Describes a Linux user-local / standalone binary that shadows the channel's system
/// package-manager desktop binary (e.g. `~/.local/bin/f-office-desktop` shadowing
/// `/usr/libexec/f-office-desktop`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShadowedInstall {
    /// Path of the running standalone executable.
    pub running_executable: PathBuf,
    /// Path of the channel's system package-manager binary present on disk.
    pub system_executable: PathBuf,
}

impl InstallKind {
    /// Returns the filesystem path that the atomic updater stages beside and recovers on startup,
    /// or `None` when updates are owned by the OS package manager (`apt`/`dnf`).
    #[must_use]
    pub fn recovery_target(&self) -> Option<&Path> {
        match self {
            Self::MacOsAppBundle { bundle, .. } => Some(bundle.as_path()),
            Self::StandaloneBinary(path) => Some(path.as_path()),
            Self::ManagedByPackageManager { .. } => None,
        }
    }
}

/// Classifies an installed executable path for updater routing on `channel`.
#[must_use]
pub fn detect_install_kind_for_channel(
    channel: Channel,
    executable: &Path,
    target_os: &str,
    has_apt_sources: bool,
    has_rpm_repo: bool,
) -> InstallKind {
    // Check for `<parent>/<Name>.app/Contents/MacOS/<exe>` bundle layout.
    if let Some(macos_dir) = executable.parent()
        && macos_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
        && let Some(contents_dir) = macos_dir.parent()
        && contents_dir.file_name().and_then(|n| n.to_str()) == Some("Contents")
        && let Some(bundle_dir) = contents_dir.parent()
        && bundle_dir.extension().and_then(|e| e.to_str()) == Some("app")
    {
        return InstallKind::MacOsAppBundle {
            bundle: bundle_dir.to_path_buf(),
            executable: executable.to_path_buf(),
        };
    }

    if target_os == "linux"
        && (executable.starts_with("/usr/bin")
            || executable.starts_with("/bin")
            || executable.starts_with("/usr/libexec"))
    {
        let (manager, upgrade_command) = match (has_apt_sources, has_rpm_repo) {
            (true, false) => ("apt", channel.apt_upgrade_command()),
            (false, true) => ("dnf", channel.dnf_upgrade_command()),
            _ => ("apt / dnf", "apt or dnf"),
        };
        return InstallKind::ManagedByPackageManager {
            manager,
            upgrade_command,
            binary: executable.to_path_buf(),
        };
    }

    InstallKind::StandaloneBinary(executable.to_path_buf())
}

/// Classifies an installed executable path for updater routing on [`Channel::CURRENT`].
#[must_use]
pub fn detect_install_kind(
    executable: &Path,
    target_os: &str,
    has_apt_sources: bool,
    has_rpm_repo: bool,
) -> InstallKind {
    detect_install_kind_for_channel(
        Channel::CURRENT,
        executable,
        target_os,
        has_apt_sources,
        has_rpm_repo,
    )
}

/// Inspects the running process executable to determine how F-Office is installed.
#[must_use]
pub fn current_install_kind() -> Option<InstallKind> {
    let exe = std::env::current_exe().ok()?;
    let meta = Channel::CURRENT.meta();
    let has_apt = Path::new(meta.linux_apt_sources).is_file();
    let has_rpm = Path::new(meta.linux_rpm_repo).is_file();
    Some(detect_install_kind_for_channel(
        Channel::CURRENT,
        &exe,
        std::env::consts::OS,
        has_apt,
        has_rpm,
    ))
}

/// Detects whether `executable` is a Linux standalone binary shadowing an installed system
/// package-manager desktop binary at `system_desktop_bin` for `channel`.
#[must_use]
pub fn detect_shadowed_install_for_channel(
    channel: Channel,
    executable: &Path,
    target_os: &str,
    system_desktop_bin: &Path,
    system_desktop_bin_exists: bool,
    has_apt_sources: bool,
    has_rpm_repo: bool,
) -> Option<ShadowedInstall> {
    if target_os != "linux" || !system_desktop_bin_exists {
        return None;
    }
    let kind = detect_install_kind_for_channel(
        channel,
        executable,
        target_os,
        has_apt_sources,
        has_rpm_repo,
    );
    let InstallKind::StandaloneBinary(running) = kind else {
        return None;
    };
    if running == system_desktop_bin {
        return None;
    }
    if let (Ok(run_canon), Ok(sys_canon)) = (
        fs::canonicalize(&running),
        fs::canonicalize(system_desktop_bin),
    ) && run_canon == sys_canon
    {
        return None;
    }
    Some(ShadowedInstall {
        running_executable: running,
        system_executable: system_desktop_bin.to_path_buf(),
    })
}

/// Detects whether the current Linux process is running a standalone binary while the channel's
/// system package-manager binary also exists on disk.
#[must_use]
pub fn current_shadowed_install() -> Option<ShadowedInstall> {
    let exe = std::env::current_exe().ok()?;
    let meta = Channel::CURRENT.meta();
    let system_bin = Path::new(meta.linux_desktop_bin);
    let has_apt = Path::new(meta.linux_apt_sources).is_file();
    let has_rpm = Path::new(meta.linux_rpm_repo).is_file();
    detect_shadowed_install_for_channel(
        Channel::CURRENT,
        &exe,
        std::env::consts::OS,
        system_bin,
        system_bin.is_file(),
        has_apt,
        has_rpm,
    )
}

/// Runs non-fatal interrupted-update recovery on desktop startup for the active install target.
///
/// Package-manager installs (`/usr/libexec/f-office-desktop`) are skipped cleanly without touching system
/// directories. Non-writable directories log a diagnostic error and never fail startup.
#[must_use]
pub fn recover_current_install_on_startup() -> RecoveryAction {
    let Some(kind) = current_install_kind() else {
        return RecoveryAction::NoneNeeded;
    };
    let Some(target) = kind.recovery_target() else {
        return RecoveryAction::NoneNeeded;
    };
    match recover_interrupted_update(target) {
        Ok(action) => action,
        Err(err) => {
            log_error(&format!(
                "desktop updater startup recovery skipped for {}: {err}",
                target.display()
            ));
            RecoveryAction::NoneNeeded
        }
    }
}

/// Runtime endpoint and trusted signing key configuration for update checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateConfig {
    pub manifest_url: String,
    pub signature_url: String,
    pub trusted_key: TrustedPublicKey,
}

/// Outcome of a cryptographically verified update check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub current_version: String,
    pub manifest: ReleaseManifest,
    pub manifest_bytes: Vec<u8>,
    pub manifest_signature_hex: String,
    pub platform_target: String,
    pub artifact: ReleaseArtifact,
    pub trusted_key: TrustedPublicKey,
}

/// Result returned by [`check_for_update`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate { current_version: String },
    Available(Box<AvailableUpdate>),
}

/// Result returned by [`check_managed_update_for_channel`] for OS package-manager installs
/// (`.deb` / `.rpm`), where `releases.json` is verified without requiring a standalone platform
/// artifact entry in `manifest.artifacts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManagedUpdateCheckOutcome {
    UpToDate {
        current_version: String,
    },
    Available {
        version: String,
        notes: String,
        notes_url: String,
    },
}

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
    pub channel: String,
    pub version: String,
    pub published_at: String,
    #[serde(default)]
    pub notes_url: String,
    #[serde(default)]
    pub notes: String,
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
    Staged,
    Swapping,
    Committed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct UpdateStateRecord {
    phase: SwapPhase,
    target_version: String,
}

/// A cryptographically verified, health-checked update staged beside the running target using a
/// `.new.noindex` suffix so macOS Spotlight ignores it until applied on Restart or Quit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedUpdate {
    pub version: String,
    pub notes: String,
    pub installed_path: PathBuf,
    pub staged_path: PathBuf,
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
    NotConfigured(String),
    Network(String),
    InvalidPublicKey(String),
    InvalidSignature(String),
    MalformedManifest(String),
    ChannelMismatch { expected: String, actual: String },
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
            Self::NotConfigured(msg) => write!(f, "updates are not configured: {msg}"),
            Self::Network(msg) => write!(f, "update download failed: {msg}"),
            Self::InvalidPublicKey(msg) => write!(f, "invalid updater public key: {msg}"),
            Self::InvalidSignature(msg) => write!(f, "invalid Ed25519 signature: {msg}"),
            Self::MalformedManifest(msg) => write!(f, "malformed release manifest: {msg}"),
            Self::ChannelMismatch { expected, actual } => write!(
                f,
                "release manifest channel {actual:?} does not match installed channel {expected:?}"
            ),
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

/// SemVer 2.0.0 prerelease identifier (variant order enforces SemVer 2.0.0 precedence: numeric
/// identifiers sort before alphanumeric ones and compare numerically).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PrereleaseIdent<'a> {
    Numeric(u64),
    Alpha(&'a str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedSemver<'a> {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<PrereleaseIdent<'a>>,
}

/// Parses a SemVer 2.0.0 version string (`major.minor.patch[-prerelease][+build]`).
fn parse_semver(version: &str) -> Option<ParsedSemver<'_>> {
    let trimmed = version.trim().trim_start_matches('v');
    let without_build = trimmed.split_once('+').map_or(trimmed, |(v, _)| v);
    let (core, pre_raw) = match without_build.split_once('-') {
        Some((c, pre)) => (c, Some(pre)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let mut prerelease = Vec::new();
    if let Some(pre) = pre_raw {
        if pre.is_empty() {
            return None;
        }
        for ident in pre.split('.') {
            if ident.is_empty() {
                return None;
            }
            if ident.bytes().all(|b| b.is_ascii_digit()) {
                prerelease.push(PrereleaseIdent::Numeric(ident.parse::<u64>().ok()?));
            } else {
                prerelease.push(PrereleaseIdent::Alpha(ident));
            }
        }
    }
    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

/// Compares two SemVer 2.0.0 version strings (`a` vs `b`), returning `None` if either is invalid.
#[must_use]
pub fn compare_semver(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let (pa, pb) = (parse_semver(a)?, parse_semver(b)?);
    Some(
        (
            pa.major,
            pa.minor,
            pa.patch,
            pa.prerelease.is_empty(),
            &pa.prerelease,
        )
            .cmp(&(
                pb.major,
                pb.minor,
                pb.patch,
                pb.prerelease.is_empty(),
                &pb.prerelease,
            )),
    )
}

/// Returns `true` when `candidate` is strictly newer than `current` per SemVer 2.0.0.
#[must_use]
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    compare_semver(candidate, current) == Some(std::cmp::Ordering::Greater)
}

/// Returns the canonical manifest target key for the current OS and CPU architecture
/// (for example `"macos-aarch64"` or `"linux-x86_64"`).
#[must_use]
pub fn current_platform_target() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Validates that an update URL uses `https://`, or loopback `http://` strictly for local testing.
///
/// # Errors
///
/// Returns [`UpdateError::Network`] if the URL uses an unsupported or insecure remote scheme.
pub fn validate_update_url(url: &str) -> Result<(), UpdateError> {
    let trimmed = url.trim();
    if trimmed.starts_with("https://") {
        return Ok(());
    }
    if let Some(rest) = trimmed.strip_prefix("http://") {
        let authority = rest.split('/').next().unwrap_or("");
        if super::auth::is_loopback_authority(authority) {
            return Ok(());
        }
    }
    Err(UpdateError::Network(format!(
        "refusing insecure or unsupported update URL: {trimmed}"
    )))
}

/// Resolves the update manifest URL, signature URL, and pinned Ed25519 public key for `channel`
/// using `env`.
///
/// Falls back to `channel.update_manifest_url()` and [`DEFAULT_UPDATE_PUBKEY_HEX`] when the
/// corresponding environment overrides are unset or blank.
///
/// # Errors
///
/// Returns [`UpdateError::InvalidPublicKey`] if the key hex is invalid, or
/// [`UpdateError::Network`] if the manifest URL is invalid.
pub fn resolve_update_config_for_channel(
    channel: Channel,
    env: impl Fn(&str) -> Option<String>,
) -> Result<UpdateConfig, UpdateError> {
    let manifest_url = env(UPDATE_MANIFEST_URL_ENV)
        .map(|val| val.trim().to_owned())
        .filter(|val| !val.is_empty())
        .unwrap_or_else(|| channel.update_manifest_url().to_owned());
    validate_update_url(&manifest_url)?;

    let pubkey_hex = env(UPDATE_PUBKEY_HEX_ENV)
        .map(|val| val.trim().to_owned())
        .filter(|val| !val.is_empty())
        .unwrap_or_else(|| DEFAULT_UPDATE_PUBKEY_HEX.to_owned());
    let trusted_key = TrustedPublicKey::from_hex(&pubkey_hex)?;
    let signature_url = format!("{manifest_url}.sig");
    Ok(UpdateConfig {
        manifest_url,
        signature_url,
        trusted_key,
    })
}

/// Resolves the update manifest URL, signature URL, and pinned Ed25519 public key for
/// [`Channel::CURRENT`] using `env`.
///
/// # Errors
///
/// See [`resolve_update_config_for_channel`].
pub fn resolve_update_config_with(
    env: impl Fn(&str) -> Option<String>,
) -> Result<UpdateConfig, UpdateError> {
    resolve_update_config_for_channel(Channel::CURRENT, env)
}

/// Resolves update configuration from the process environment.
///
/// # Errors
///
/// See [`resolve_update_config_with`].
pub fn resolve_update_config() -> Result<UpdateConfig, UpdateError> {
    resolve_update_config_with(|key| std::env::var(key).ok())
}

/// Fetches raw bytes from an allowed HTTPS (or loopback HTTP) update URL using the shared
/// native HTTP client with strict size limits, timeout limits, and hop-validated redirects
/// (never sending authentication headers).
///
/// # Errors
///
/// Returns [`UpdateError::Network`] if URL validation, transfer, HTTP status, redirect, or size
/// check fails.
pub fn fetch_url_bytes(url: &str, max_bytes: usize) -> Result<Vec<u8>, UpdateError> {
    http::get_bytes_following_redirects(url, max_bytes, |candidate| {
        validate_update_url(candidate).map_err(|err| err.to_string())
    })
    .map_err(|err| UpdateError::Network(err.to_string()))
}

/// Fetches and cryptographically verifies `releases.json` + `releases.json.sig` against
/// `config.trusted_key` and `expected_channel`, returning the parsed manifest plus raw bytes and
/// hex signature.
fn fetch_and_verify_manifest_for_channel(
    config: &UpdateConfig,
    expected_channel: Channel,
) -> Result<(ReleaseManifest, Vec<u8>, String), UpdateError> {
    let manifest_bytes = fetch_url_bytes(&config.manifest_url, MAX_MANIFEST_BYTES)?;
    let sig_bytes = fetch_url_bytes(&config.signature_url, MAX_SIGNATURE_BYTES)?;
    let manifest_signature_hex = String::from_utf8(sig_bytes)
        .map_err(|err| UpdateError::InvalidSignature(err.to_string()))?
        .trim()
        .to_owned();

    let manifest = verify_manifest_for_channel(
        &manifest_bytes,
        &manifest_signature_hex,
        &config.trusted_key,
        expected_channel,
    )?;
    Ok((manifest, manifest_bytes, manifest_signature_hex))
}

/// Fetches and cryptographically verifies `releases.json` + `releases.json.sig` against
/// `config.trusted_key`, enforces `expected_channel`, and checks whether a newer release is
/// available for `platform_target`.
///
/// # Errors
///
/// Returns [`UpdateError`] on network, signature, manifest schema, channel mismatch, or platform
/// errors.
pub fn check_for_update_for_channel(
    current_version: &str,
    platform_target: &str,
    config: &UpdateConfig,
    expected_channel: Channel,
) -> Result<UpdateCheckOutcome, UpdateError> {
    let (manifest, manifest_bytes, manifest_signature_hex) =
        fetch_and_verify_manifest_for_channel(config, expected_channel)?;
    if !is_newer_version(current_version, &manifest.version) {
        return Ok(UpdateCheckOutcome::UpToDate {
            current_version: current_version.to_owned(),
        });
    }

    let artifact = manifest
        .artifacts
        .get(platform_target)
        .cloned()
        .ok_or_else(|| UpdateError::UnsupportedPlatform(platform_target.to_owned()))?;
    validate_update_url(&artifact.url)?;

    Ok(UpdateCheckOutcome::Available(Box::new(AvailableUpdate {
        current_version: current_version.to_owned(),
        manifest,
        manifest_bytes,
        manifest_signature_hex,
        platform_target: platform_target.to_owned(),
        artifact,
        trusted_key: config.trusted_key.clone(),
    })))
}

/// Fetches and cryptographically verifies `releases.json` + `releases.json.sig` for an OS
/// package-manager install (`.deb` / `.rpm`), comparing `manifest.version` against
/// `current_version` and returning release notes WITHOUT requiring a standalone binary artifact
/// entry in `manifest.artifacts`.
///
/// # Errors
///
/// Returns [`UpdateError`] on network, signature, manifest schema, or channel mismatch errors.
pub fn check_managed_update_for_channel(
    current_version: &str,
    config: &UpdateConfig,
    expected_channel: Channel,
) -> Result<ManagedUpdateCheckOutcome, UpdateError> {
    let (manifest, _, _) = fetch_and_verify_manifest_for_channel(config, expected_channel)?;
    if !is_newer_version(current_version, &manifest.version) {
        return Ok(ManagedUpdateCheckOutcome::UpToDate {
            current_version: current_version.to_owned(),
        });
    }
    Ok(ManagedUpdateCheckOutcome::Available {
        version: manifest.version,
        notes: manifest.notes,
        notes_url: manifest.notes_url,
    })
}

/// Fetches and cryptographically verifies `releases.json` + `releases.json.sig` for an OS
/// package-manager install on [`Channel::CURRENT`].
///
/// # Errors
///
/// See [`check_managed_update_for_channel`].
pub fn check_managed_update(
    current_version: &str,
    config: &UpdateConfig,
) -> Result<ManagedUpdateCheckOutcome, UpdateError> {
    check_managed_update_for_channel(current_version, config, Channel::CURRENT)
}

/// Fetches and cryptographically verifies `releases.json` + `releases.json.sig` for
/// [`Channel::CURRENT`].
///
/// # Errors
///
/// See [`check_for_update_for_channel`].
pub fn check_for_update(
    current_version: &str,
    platform_target: &str,
    config: &UpdateConfig,
) -> Result<UpdateCheckOutcome, UpdateError> {
    check_for_update_for_channel(current_version, platform_target, config, Channel::CURRENT)
}

/// Extracts a verified `.tar.gz` archive into `staging_dir` using `tar`.
fn extract_tar_gz(archive_bytes: &[u8], staging_dir: &Path) -> Result<(), UpdateError> {
    let archive_path = staging_dir.join(".verified-update.tar.gz");
    write_atomic(&archive_path, archive_bytes).map_err(|err| UpdateError::Io(err.to_string()))?;
    let output = Command::new("tar")
        .arg("-xzf")
        .arg(&archive_path)
        .arg("-C")
        .arg(staging_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| UpdateError::Io(format!("could not run tar: {err}")))?;
    remove_path_if_exists(&archive_path);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(UpdateError::Io(format!("tar extraction failed: {stderr}")));
    }
    Ok(())
}

/// Locates the desktop executable file extracted from a standalone Linux `.tar.gz` update archive.
fn locate_extracted_binary(staging_dir: &Path, target_name: &str) -> Result<PathBuf, UpdateError> {
    for candidate in [
        target_name,
        "f-office-desktop",
        "f-office-preview-desktop",
        "f-office-editor",
    ] {
        let path = staging_dir.join(candidate);
        if path.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o755));
            }
            return Ok(path);
        }
    }
    Err(UpdateError::Io(format!(
        "verified archive did not contain desktop executable ({target_name} or f-office-desktop)"
    )))
}

/// Resolves the executable to pass `--self-check` to for either a standalone binary or a macOS
/// `.app` bundle directory.
fn probe_executable_for(target: &Path) -> PathBuf {
    if target.is_dir() {
        let macos_dir = target.join("Contents").join("MacOS");
        for name in ["f-office-desktop", "f-office"] {
            let macos_bin = macos_dir.join(name);
            if macos_bin.is_file() {
                return macos_bin;
            }
        }
    }
    target.to_path_buf()
}

/// Stages either an extracted macOS `.app` bundle, an extracted standalone Linux `.tar.gz`
/// desktop binary, or a raw standalone executable binary into `paths.staged_target`.
fn stage_verified_payload(
    paths: &UpdatePaths,
    installed_path: &Path,
    artifact_url: &str,
    artifact_bytes: &[u8],
) -> Result<(), UpdateError> {
    let is_app_bundle = installed_path.extension().and_then(|e| e.to_str()) == Some("app");
    let is_tar_gz = artifact_url.ends_with(".tar.gz");
    if is_app_bundle || is_tar_gz {
        fs::create_dir_all(&paths.staging_dir).map_err(|err| UpdateError::Io(err.to_string()))?;
        extract_tar_gz(artifact_bytes, &paths.staging_dir)?;
        let extracted = if is_app_bundle {
            let bundle = paths.staging_dir.join(&paths.target_name);
            if !bundle.is_dir() {
                return Err(UpdateError::Io(format!(
                    "verified archive did not contain expected bundle {}",
                    bundle.display()
                )));
            }
            bundle
        } else {
            locate_extracted_binary(&paths.staging_dir, &paths.target_name)?
        };
        remove_path_if_exists(&paths.staged_target);
        fs::rename(&extracted, &paths.staged_target).map_err(|err| {
            UpdateError::Io(format!(
                "could not move extracted update to {}: {err}",
                paths.staged_target.display()
            ))
        })?;
        remove_path_if_exists(&paths.staging_dir);
        Ok(())
    } else {
        remove_path_if_exists(&paths.staged_target);
        write_executable_staged_file(&paths.staged_target, artifact_bytes)
    }
}

/// Downloads the verified artifact for `available`, enforces strict Ed25519 + SHA-256 + size
/// validation, probes `--self-check`, and stages it beside the installed target using the
/// `.new.noindex` suffix so it can be applied atomically on Quit or Restart.
///
/// # Errors
///
/// Returns [`UpdateError`] on package-manager installs, network errors, verification mismatches,
/// health-check failures, or filesystem errors.
pub fn download_and_stage_update(
    available: &AvailableUpdate,
    install_kind: &InstallKind,
) -> Result<StagedUpdate, UpdateError> {
    let Some(target_path) = install_kind.recovery_target() else {
        return Err(UpdateError::Io(
            "updates are managed by the system package manager".to_owned(),
        ));
    };
    let artifact_bytes = fetch_url_bytes(&available.artifact.url, MAX_ARTIFACT_BYTES)?;
    stage_verified_update(
        target_path,
        &available.current_version,
        &available.platform_target,
        &available.manifest_bytes,
        &available.manifest_signature_hex,
        &artifact_bytes,
        &available.trusted_key,
    )
}

/// Downloads the verified artifact for `available`, enforces strict Ed25519 + SHA-256 + size
/// validation, probes `--self-check`, and atomically swaps it into `install_kind`.
///
/// # Errors
///
/// Returns [`UpdateError`] on package-manager installs, network errors, verification mismatches,
/// health-check failures, or filesystem errors (rolling back cleanly on any failure).
pub fn download_and_install_update(
    available: &AvailableUpdate,
    install_kind: &InstallKind,
) -> Result<AppliedUpdate, UpdateError> {
    let staged = download_and_stage_update(available, install_kind)?;
    commit_staged_update(&staged)
}

/// Spawns the newly installed version in a detached process so the user can restart cleanly.
///
/// # Errors
///
/// Returns [`UpdateError::Io`] if launching the updated target fails.
pub fn relaunch_installed_target(install_kind: &InstallKind) -> Result<(), UpdateError> {
    match install_kind {
        InstallKind::MacOsAppBundle { bundle, .. } => {
            Command::new("open")
                .arg("-n")
                .arg(bundle)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|err| UpdateError::Io(format!("could not relaunch bundle: {err}")))?;
            Ok(())
        }
        InstallKind::StandaloneBinary(path) => {
            Command::new(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|err| UpdateError::Io(format!("could not relaunch binary: {err}")))?;
            Ok(())
        }
        InstallKind::ManagedByPackageManager { .. } => Ok(()),
    }
}

/// Computes lowercase hex SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex::encode(digest)
}

/// Verifies `releases.json` bytes against `signature_hex` and `trusted_key`, parses it, and
/// enforces that `manifest.channel` matches `expected_channel` so stable and preview builds can
/// never cross-update.
///
/// # Errors
///
/// Returns [`UpdateError::InvalidSignature`] if signature verification fails,
/// [`UpdateError::MalformedManifest`] if JSON, schema version, or version is invalid, or
/// [`UpdateError::ChannelMismatch`] if the manifest targets another channel.
pub fn verify_manifest_for_channel(
    manifest_bytes: &[u8],
    signature_hex: &str,
    trusted_key: &TrustedPublicKey,
    expected_channel: Channel,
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
    if manifest.channel.trim() != expected_channel.as_str() {
        return Err(UpdateError::ChannelMismatch {
            expected: expected_channel.as_str().to_owned(),
            actual: manifest.channel,
        });
    }
    if parse_semver(&manifest.version).is_none() {
        return Err(UpdateError::MalformedManifest(format!(
            "invalid version {:?}",
            manifest.version
        )));
    }
    Ok(manifest)
}

/// Verifies `releases.json` bytes for [`Channel::CURRENT`].
///
/// # Errors
///
/// See [`verify_manifest_for_channel`].
pub fn verify_manifest(
    manifest_bytes: &[u8],
    signature_hex: &str,
    trusted_key: &TrustedPublicKey,
) -> Result<ReleaseManifest, UpdateError> {
    verify_manifest_for_channel(manifest_bytes, signature_hex, trusted_key, Channel::CURRENT)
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
///
/// Uses `.noindex` suffixes so macOS Spotlight never indexes staged or temporary backup `.app`
/// bundles while an update is waiting to be applied on Quit or Restart.
struct UpdatePaths {
    target_name: String,
    staging_dir: PathBuf,
    staged_target: PathBuf,
    backup_path: PathBuf,
    state_path: PathBuf,
    legacy_staging_dir: PathBuf,
    legacy_backup_path: PathBuf,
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
        let staging_dir = parent.join(format!(".{name}.update-staging.noindex"));
        // Keep the `.exe` suffix on Windows so `CreateProcess` can run `--self-check` on the
        // staged binary before committing the swap.
        let staged_target = match installed_path.extension().and_then(|e| e.to_str()) {
            Some(ext) if cfg!(windows) && ext.eq_ignore_ascii_case("exe") => {
                let stem = installed_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(name);
                parent.join(format!(".{stem}.new.noindex.{ext}"))
            }
            _ => parent.join(format!(".{name}.new.noindex")),
        };
        let backup_path = parent.join(format!(".{name}.backup.noindex"));
        let state_path = parent.join(format!(".{name}.update-state.json"));
        let legacy_staging_dir = parent.join(format!(".{name}.update-staging"));
        let legacy_backup_path = parent.join(format!(".{name}.update-backup"));
        Ok(Self {
            target_name: name.to_owned(),
            staging_dir,
            staged_target,
            backup_path,
            state_path,
            legacy_staging_dir,
            legacy_backup_path,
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
    let has_staging = paths.staging_dir.exists()
        || paths.staged_target.exists()
        || paths.legacy_staging_dir.exists();
    let has_backup = paths.backup_path.exists() || paths.legacy_backup_path.exists();
    let has_state = paths.state_path.exists();

    if !has_staging && !has_backup && !has_state {
        return Ok(RecoveryAction::NoneNeeded);
    }

    if !installed_path.exists() && has_backup {
        let backup = if paths.backup_path.exists() {
            &paths.backup_path
        } else {
            &paths.legacy_backup_path
        };
        fs::rename(backup, installed_path).map_err(|err| {
            UpdateError::Io(format!(
                "could not restore previous version from backup: {err}"
            ))
        })?;
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.staged_target);
        remove_path_if_exists(&paths.backup_path);
        remove_path_if_exists(&paths.legacy_staging_dir);
        remove_path_if_exists(&paths.legacy_backup_path);
        remove_path_if_exists(&paths.state_path);
        return Ok(RecoveryAction::RestoredPreviousVersion);
    }

    remove_path_if_exists(&paths.staging_dir);
    remove_path_if_exists(&paths.staged_target);
    remove_path_if_exists(&paths.backup_path);
    remove_path_if_exists(&paths.legacy_staging_dir);
    remove_path_if_exists(&paths.legacy_backup_path);
    remove_path_if_exists(&paths.state_path);
    Ok(RecoveryAction::CleanedStaleArtifacts)
}

/// Runs `<executable> --self-check` and verifies it exits cleanly with status 0. If `target` is a
/// macOS `.app` bundle directory, probes `<target>/Contents/MacOS/f-office-desktop --self-check`.
///
/// Retries briefly on Unix `ETXTBSY` (`ExecutableFileBusy`), which can occur momentarily when a
/// sibling thread forks concurrently with closing a freshly written executable file descriptor.
///
/// # Errors
///
/// Returns [`UpdateError::HealthCheckFailed`] if the binary fails to launch or exits non-zero.
pub fn run_self_check_probe(executable: &Path) -> Result<(), UpdateError> {
    let probe_bin = probe_executable_for(executable);
    let mut attempt = 0_u8;
    let output = loop {
        match Command::new(&probe_bin)
            .arg("--self-check")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(output) => break output,
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 25 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(15));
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

/// Verifies a signed manifest + downloaded payload, stages it beside `installed_path` with a
/// `.new.noindex` suffix, and probes it with `health_check` WITHOUT modifying `installed_path`.
///
/// Call [`commit_staged_update_with`] (or [`commit_staged_update`]) on Restart or Quit to swap
/// the verified staged payload into place atomically.
///
/// # Errors
///
/// Returns [`UpdateError`] on any signature, checksum, version, health-check, or I/O failure,
/// cleaning up staging files and leaving `installed_path` untouched.
#[allow(clippy::too_many_arguments)]
pub fn stage_verified_update_with<F>(
    installed_path: &Path,
    current_version: &str,
    platform_target: &str,
    manifest_bytes: &[u8],
    manifest_signature_hex: &str,
    artifact_bytes: &[u8],
    trusted_key: &TrustedPublicKey,
    mut health_check: F,
) -> Result<StagedUpdate, UpdateError>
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

    // 3. Stage the verified binary or `.app` bundle beside the installed target using `.new.noindex`.
    let paths = UpdatePaths::for_target(installed_path)?;
    write_state(&paths.state_path, SwapPhase::Staging, &manifest.version)?;
    if let Err(err) = stage_verified_payload(&paths, installed_path, &artifact.url, artifact_bytes)
    {
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.staged_target);
        remove_path_if_exists(&paths.state_path);
        return Err(err);
    }

    // 4. Health-check the staged target BEFORE marking it ready for Restart/Quit.
    if let Err(err) = health_check(&paths.staged_target) {
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.staged_target);
        remove_path_if_exists(&paths.state_path);
        return Err(err);
    }

    write_state(&paths.state_path, SwapPhase::Staged, &manifest.version)?;
    Ok(StagedUpdate {
        version: manifest.version,
        notes: manifest.notes,
        installed_path: installed_path.to_path_buf(),
        staged_path: paths.staged_target,
    })
}

/// Stages a verified update using the default [`run_self_check_probe`] health check.
///
/// # Errors
///
/// See [`stage_verified_update_with`].
pub fn stage_verified_update(
    installed_path: &Path,
    current_version: &str,
    platform_target: &str,
    manifest_bytes: &[u8],
    manifest_signature_hex: &str,
    artifact_bytes: &[u8],
    trusted_key: &TrustedPublicKey,
) -> Result<StagedUpdate, UpdateError> {
    stage_verified_update_with(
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

/// Atomically swaps a previously staged `.new.noindex` update into `staged.installed_path`,
/// verifying post-swap health with `health_check` and rolling back immediately on failure.
///
/// # Errors
///
/// Returns [`UpdateError`] if the staged target is missing, renaming fails, or post-swap
/// verification fails (restoring the prior working version in every failure case).
pub fn commit_staged_update_with<F>(
    staged: &StagedUpdate,
    mut health_check: F,
) -> Result<AppliedUpdate, UpdateError>
where
    F: FnMut(&Path) -> Result<(), UpdateError>,
{
    let installed_path = staged.installed_path.as_path();
    if !staged.staged_path.exists() {
        return Err(UpdateError::Io(format!(
            "staged update missing at {}",
            staged.staged_path.display()
        )));
    }
    let paths = UpdatePaths::for_target(installed_path)?;

    // Atomic swap: move old working version to backup, move `.new.noindex` staged version in.
    write_state(&paths.state_path, SwapPhase::Swapping, &staged.version)?;
    let had_previous = installed_path.exists();
    if had_previous {
        remove_path_if_exists(&paths.backup_path);
        if let Err(err) = fs::rename(installed_path, &paths.backup_path) {
            remove_path_if_exists(&paths.staging_dir);
            remove_path_if_exists(&staged.staged_path);
            remove_path_if_exists(&paths.state_path);
            return Err(UpdateError::Io(format!(
                "could not move current version to backup: {err}"
            )));
        }
    }

    if let Err(err) = fs::rename(&staged.staged_path, installed_path) {
        if had_previous && paths.backup_path.exists() {
            let _ = fs::rename(&paths.backup_path, installed_path);
        }
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&staged.staged_path);
        remove_path_if_exists(&paths.state_path);
        return Err(UpdateError::Io(format!(
            "could not move staged update into place: {err}"
        )));
    }

    // Verify the newly installed target starts cleanly; roll back immediately on failure.
    if let Err(err) = health_check(installed_path) {
        remove_path_if_exists(installed_path);
        if had_previous && paths.backup_path.exists() {
            let _ = fs::rename(&paths.backup_path, installed_path);
        }
        remove_path_if_exists(&paths.staging_dir);
        remove_path_if_exists(&paths.state_path);
        return Err(err);
    }

    let _ = write_state(&paths.state_path, SwapPhase::Committed, &staged.version);
    remove_path_if_exists(&paths.staging_dir);
    remove_path_if_exists(&paths.backup_path);
    remove_path_if_exists(&paths.state_path);

    Ok(AppliedUpdate {
        version: staged.version.clone(),
        installed_path: installed_path.to_path_buf(),
    })
}

/// Commits a staged update using the default [`run_self_check_probe`] post-swap check.
///
/// # Errors
///
/// See [`commit_staged_update_with`].
pub fn commit_staged_update(staged: &StagedUpdate) -> Result<AppliedUpdate, UpdateError> {
    commit_staged_update_with(staged, run_self_check_probe)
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
    let staged = stage_verified_update_with(
        installed_path,
        current_version,
        platform_target,
        manifest_bytes,
        manifest_signature_hex,
        artifact_bytes,
        trusted_key,
        &mut health_check,
    )?;
    commit_staged_update_with(&staged, health_check)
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
pub(crate) mod test_bin {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;
    use std::process::Command;
    use std::sync::{Mutex, OnceLock};

    /// Returns `<stem>.exe` on Windows and `<stem>` on Unix.
    pub(crate) fn exe_name(stem: &str) -> String {
        format!("{stem}{}", std::env::consts::EXE_SUFFIX)
    }

    /// Returns the expected `.new.noindex` sibling filename for `exe_name(stem)`.
    pub(crate) fn staged_file_name(stem: &str) -> String {
        if cfg!(windows) {
            format!(".{stem}.new.noindex.exe")
        } else {
            format!(".{stem}.new.noindex")
        }
    }

    /// Returns cached native executable bytes for a stub that prints `ok <version>` (or exits 42
    /// when `!healthy`) on `--self-check` and `f-office <version>` otherwise.
    pub(crate) fn stub_bytes(version: &str, healthy: bool) -> Vec<u8> {
        type StubCache = BTreeMap<(String, bool), Vec<u8>>;
        static CACHE: OnceLock<Mutex<StubCache>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
        let key = (version.to_owned(), healthy);
        let mut guard = cache.lock().expect("stub cache lock");
        if let Some(existing) = guard.get(&key) {
            return existing.clone();
        }
        let work = std::env::temp_dir().join(format!(
            "f-office-updater-stub-{}-{}-{}",
            std::process::id(),
            version.replace('.', "_"),
            if healthy { "ok" } else { "fail" }
        ));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).expect("create stub build dir");
        let rs_file = work.join("stub.rs");
        let bin_file = work.join(exe_name("stub"));
        let check_body = if healthy {
            format!("println!(\"ok {version}\"); return;")
        } else {
            "std::process::exit(42);".to_owned()
        };
        let code = format!(
            "fn main() {{ if std::env::args().skip(1).any(|a| a == \"--self-check\") {{ {check_body} }} println!(\"f-office {version}\"); }}\n"
        );
        fs::write(&rs_file, code).expect("write stub.rs");
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let ok = Command::new(rustc)
            .args(["-C", "opt-level=0", "-o"])
            .arg(&bin_file)
            .arg(&rs_file)
            .status()
            .expect("invoke rustc")
            .success();
        assert!(ok, "rustc failed compiling updater stub {version}");
        let bytes = fs::read(&bin_file).expect("read compiled stub");
        let _ = fs::remove_dir_all(&work);
        guard.insert(key, bytes.clone());
        bytes
    }

    /// Writes `bytes` as an executable file at `path`.
    pub(crate) fn write_executable(path: &Path, bytes: &[u8]) {
        fs::write(path, bytes).expect("write executable");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
        }
    }

    /// Runs `<path> --version` and returns trimmed stdout.
    pub(crate) fn run_version(path: &Path) -> String {
        let mut attempt = 0_u8;
        let out = loop {
            match Command::new(path).arg("--version").output() {
                Ok(out) => break out,
                Err(err)
                    if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 16 =>
                {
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
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::thread;

    use ed25519_dalek::{Signer as _, SigningKey};

    use super::test_bin::{exe_name, run_version, staged_file_name, stub_bytes, write_executable};
    use super::{
        DEFAULT_UPDATE_MANIFEST_URL, DEFAULT_UPDATE_PUBKEY_HEX, InstallKind,
        MANIFEST_SCHEMA_VERSION, RecoveryAction, ReleaseArtifact, ReleaseManifest, ShadowedInstall,
        TrustedPublicKey, UPDATE_MANIFEST_URL_ENV, UPDATE_PUBKEY_HEX_ENV, UpdateCheckOutcome,
        UpdateConfig, UpdateError, UpdatePaths, apply_verified_update, apply_verified_update_with,
        check_for_update, detect_install_kind, detect_shadowed_install_for_channel,
        download_and_install_update, is_newer_version, probe_executable_for,
        recover_interrupted_update, resolve_update_config_with, run_self_check_probe, sha256_hex,
        validate_update_url,
    };
    use crate::channel::Channel;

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

    fn sign_release_for_channel(
        signing: &SigningKey,
        channel: Channel,
        version: &str,
        target: &str,
        artifact_bytes: &[u8],
        notes: &str,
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
            channel: channel.as_str().to_owned(),
            version: version.to_owned(),
            published_at: "2026-12-20T16:00:00Z".to_owned(),
            notes_url: format!("https://f-office.org/releases/{version}"),
            notes: notes.to_owned(),
            artifacts,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).expect("serialize manifest");
        let manifest_sig = hex::encode(signing.sign(&manifest_bytes).to_bytes());
        (manifest_bytes, manifest_sig)
    }

    fn sign_release(
        signing: &SigningKey,
        version: &str,
        target: &str,
        artifact_bytes: &[u8],
    ) -> (Vec<u8>, String) {
        sign_release_for_channel(
            signing,
            Channel::CURRENT,
            version,
            target,
            artifact_bytes,
            "",
        )
    }

    #[test]
    fn semver_ordering_allows_upgrades_and_refuses_downgrades() {
        assert!(is_newer_version("0.12.3", "0.12.4"));
        assert!(is_newer_version("0.12.3", "0.13.0"));
        assert!(is_newer_version("0.12.3-rc1", "0.12.3"));
        assert!(is_newer_version("0.13.0-preview.1", "0.13.0-preview.2"));
        assert!(is_newer_version("0.13.0-preview.9", "0.13.0-preview.10"));
        assert!(is_newer_version("0.13.0-preview.99", "0.13.0"));
        assert!(!is_newer_version("0.13.0-preview.10", "0.13.0-preview.9"));
        assert!(!is_newer_version("0.12.3", "0.12.3"));
        assert!(!is_newer_version("0.12.4", "0.12.3"));
        assert!(!is_newer_version("0.12.3", "0.12.3-rc1"));
    }

    #[test]
    fn channel_manifest_enforcement_and_inline_notes_work_strictly() {
        use super::{
            detect_install_kind_for_channel, resolve_update_config_for_channel,
            verify_manifest_for_channel,
        };
        use crate::channel::Channel;

        let (signing, trusted) = test_keypair(0x77);
        let payload = b"dummy-payload";

        let stable_cfg = resolve_update_config_for_channel(Channel::Stable, |_| None)
            .expect("stable default config");
        let preview_cfg = resolve_update_config_for_channel(Channel::Preview, |_| None)
            .expect("preview default config");
        assert_eq!(
            stable_cfg.manifest_url,
            "https://f-office.org/downloads/releases.json"
        );
        assert_eq!(
            preview_cfg.manifest_url,
            "https://f-office.org/downloads/preview/releases.json"
        );

        let (stable_bytes, stable_sig) = sign_release_for_channel(
            &signing,
            Channel::Stable,
            "0.13.1",
            "macos-aarch64",
            payload,
            "- Stable release note",
        );
        let (preview_bytes, preview_sig) = sign_release_for_channel(
            &signing,
            Channel::Preview,
            "0.13.0-preview.42",
            "macos-aarch64",
            payload,
            "- Fix preview layout",
        );

        let verified_stable =
            verify_manifest_for_channel(&stable_bytes, &stable_sig, &trusted, Channel::Stable)
                .expect("stable manifest matches stable");
        assert_eq!(verified_stable.channel, "stable");
        assert_eq!(verified_stable.notes, "- Stable release note");

        let verified_preview =
            verify_manifest_for_channel(&preview_bytes, &preview_sig, &trusted, Channel::Preview)
                .expect("preview manifest matches preview");
        assert_eq!(verified_preview.channel, "preview");
        assert_eq!(verified_preview.notes, "- Fix preview layout");

        // Cross-channel manifests MUST be refused even with a valid trusted signature.
        assert_eq!(
            verify_manifest_for_channel(&stable_bytes, &stable_sig, &trusted, Channel::Preview),
            Err(UpdateError::ChannelMismatch {
                expected: "preview".to_owned(),
                actual: "stable".to_owned(),
            })
        );
        assert_eq!(
            verify_manifest_for_channel(&preview_bytes, &preview_sig, &trusted, Channel::Stable),
            Err(UpdateError::ChannelMismatch {
                expected: "stable".to_owned(),
                actual: "preview".to_owned(),
            })
        );

        // Missing `channel` field is rejected (hard cutover, zero compatibility shim).
        let legacy_json = br#"{"schema_version":1,"version":"0.13.1","published_at":"2026-12-22T00:00:00Z","artifacts":{}}"#;
        let legacy_sig = hex::encode(signing.sign(legacy_json).to_bytes());
        assert!(matches!(
            verify_manifest_for_channel(legacy_json, &legacy_sig, &trusted, Channel::Stable),
            Err(UpdateError::MalformedManifest(_))
        ));

        // Optional `notes` defaults cleanly to empty string when omitted.
        let no_notes_json = br#"{"schema_version":1,"channel":"preview","version":"0.13.0-preview.2","published_at":"2026-12-22T00:00:00Z","artifacts":{}}"#;
        let no_notes_sig = hex::encode(signing.sign(no_notes_json).to_bytes());
        let parsed_no_notes =
            verify_manifest_for_channel(no_notes_json, &no_notes_sig, &trusted, Channel::Preview)
                .expect("manifest without optional notes parses");
        assert_eq!(parsed_no_notes.notes, "");

        // Preview Linux package-manager install reports preview upgrade commands.
        let apt_preview = detect_install_kind_for_channel(
            Channel::Preview,
            Path::new("/usr/libexec/f-office-preview-desktop"),
            "linux",
            true,
            false,
        );
        assert_eq!(
            apt_preview,
            InstallKind::ManagedByPackageManager {
                manager: "apt",
                upgrade_command: "sudo apt update && sudo apt upgrade f-office-preview",
                binary: PathBuf::from("/usr/libexec/f-office-preview-desktop"),
            }
        );
        let dnf_preview = detect_install_kind_for_channel(
            Channel::Preview,
            Path::new("/usr/libexec/f-office-preview-desktop"),
            "linux",
            false,
            true,
        );
        assert_eq!(
            dnf_preview,
            InstallKind::ManagedByPackageManager {
                manager: "dnf",
                upgrade_command: "sudo dnf upgrade f-office-preview",
                binary: PathBuf::from("/usr/libexec/f-office-preview-desktop"),
            }
        );
    }

    #[test]
    fn valid_signed_upgrade_replaces_binary_and_preserves_user_config_and_documents() {
        let root = temp_dir("valid-upgrade");
        let bin_path = root.join(exe_name("f-office"));
        let user_config = root.join("config.json");
        let user_doc = root.join("contract.docx");

        write_executable(&bin_path, &stub_bytes("0.12.3", true));
        fs::write(
            &user_config,
            r#"{"theme":"dark","recent_files":["contract.docx"]}"#,
        )
        .expect("write config");
        fs::write(&user_doc, b"precious-user-docx").expect("write doc");

        let (signing, trusted) = test_keypair(0x42);
        let v2_bytes = stub_bytes("0.12.4", true);
        let (manifest_bytes, manifest_sig) =
            sign_release(&signing, "0.12.4", "linux-x86_64", &v2_bytes);

        let applied = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &manifest_bytes,
            &manifest_sig,
            &v2_bytes,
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
        let bin_path = root.join(exe_name("f-office"));
        write_executable(&bin_path, &stub_bytes("0.12.3", true));

        let (trusted_signing, trusted_pub) = test_keypair(0x11);
        let (evil_signing, _) = test_keypair(0x99);
        let v2_bytes = stub_bytes("0.12.4", true);
        let (manifest_bytes, manifest_sig) =
            sign_release(&trusted_signing, "0.12.4", "linux-x86_64", &v2_bytes);

        // (a) Damaged download (flipped byte, same length -> ChecksumMismatch).
        let mut damaged = v2_bytes.clone();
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
            sign_release(&evil_signing, "0.12.4", "linux-x86_64", &v2_bytes);
        let err = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &evil_manifest,
            &evil_sig,
            &v2_bytes,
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
            &v2_bytes,
            &trusted_pub,
        )
        .expect_err("tampered manifest must be rejected");
        assert!(
            matches!(err, UpdateError::InvalidSignature(_)),
            "got {err:?}"
        );
        assert_eq!(run_version(&bin_path), "f-office 0.12.3");

        // (e) Signed binary that crashes on --self-check -> HealthCheckFailed, v1 untouched.
        let broken_v2 = stub_bytes("0.12.4", false);
        let (broken_manifest, broken_sig) =
            sign_release(&trusted_signing, "0.12.4", "linux-x86_64", &broken_v2);
        let err = apply_verified_update(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &broken_manifest,
            &broken_sig,
            &broken_v2,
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
        let bin_path = root.join(exe_name("f-office"));
        write_executable(&bin_path, &stub_bytes("0.12.3", true));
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
        let v2_bytes = stub_bytes("0.12.4", true);
        let (manifest_bytes, manifest_sig) =
            sign_release(&signing, "0.12.4", "linux-x86_64", &v2_bytes);

        let mut calls = 0_u32;
        let err = apply_verified_update_with(
            &bin_path,
            "0.12.3",
            "linux-x86_64",
            &manifest_bytes,
            &manifest_sig,
            &v2_bytes,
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

    #[test]
    fn install_kind_detects_macos_bundle_linux_package_manager_and_standalone() {
        assert_eq!(
            detect_install_kind(
                Path::new("/Applications/F-Office.app/Contents/MacOS/f-office-desktop"),
                "macos",
                false,
                false,
            ),
            InstallKind::MacOsAppBundle {
                bundle: PathBuf::from("/Applications/F-Office.app"),
                executable: PathBuf::from(
                    "/Applications/F-Office.app/Contents/MacOS/f-office-desktop"
                ),
            }
        );

        let apt = detect_install_kind(
            Path::new("/usr/libexec/f-office-desktop"),
            "linux",
            true,
            false,
        );
        assert!(matches!(
            apt,
            InstallKind::ManagedByPackageManager { manager: "apt", .. }
        ));
        assert_eq!(apt.recovery_target(), None);

        let dnf = detect_install_kind(
            Path::new("/usr/libexec/f-office-desktop"),
            "linux",
            false,
            true,
        );
        assert!(matches!(
            dnf,
            InstallKind::ManagedByPackageManager { manager: "dnf", .. }
        ));
        assert_eq!(dnf.recovery_target(), None);

        let standalone = detect_install_kind(
            Path::new("/home/alice/.local/bin/f-office-desktop"),
            "linux",
            true,
            false,
        );
        assert_eq!(
            standalone,
            InstallKind::StandaloneBinary(PathBuf::from("/home/alice/.local/bin/f-office-desktop"))
        );
        assert_eq!(
            standalone.recovery_target(),
            Some(Path::new("/home/alice/.local/bin/f-office-desktop"))
        );

        // Probe resolves Contents/MacOS/f-office-desktop inside a macOS .app bundle directory.
        let root = temp_dir("probe-macos-bundle");
        let app_bundle = root.join("F-Office.app");
        let macos_bin = app_bundle.join("Contents/MacOS/f-office-desktop");
        fs::create_dir_all(macos_bin.parent().expect("parent")).expect("mkdir");
        fs::write(&macos_bin, b"#!/bin/sh\necho ok\n").expect("write gui");
        assert_eq!(probe_executable_for(&app_bundle), macos_bin);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_linux_shadowed_standalone_install_when_system_binary_exists() {
        let user_bin = Path::new("/home/alice/.local/bin/f-office-desktop");
        let sys_bin = Path::new("/usr/libexec/f-office-desktop");

        // Standalone binary on Linux while system package binary exists -> shadowed!
        assert_eq!(
            detect_shadowed_install_for_channel(
                Channel::Stable,
                user_bin,
                "linux",
                sys_bin,
                true,
                true,
                false,
            ),
            Some(ShadowedInstall {
                running_executable: user_bin.to_path_buf(),
                system_executable: sys_bin.to_path_buf(),
            })
        );

        // Preview channel detects shadowed Preview system binary.
        let preview_user = Path::new("/home/alice/.local/bin/f-office-preview-desktop");
        let preview_sys = Path::new("/usr/libexec/f-office-preview-desktop");
        assert_eq!(
            detect_shadowed_install_for_channel(
                Channel::Preview,
                preview_user,
                "linux",
                preview_sys,
                true,
                true,
                false,
            ),
            Some(ShadowedInstall {
                running_executable: preview_user.to_path_buf(),
                system_executable: preview_sys.to_path_buf(),
            })
        );

        // Running the system binary itself is NOT shadowed.
        assert_eq!(
            detect_shadowed_install_for_channel(
                Channel::Stable,
                sys_bin,
                "linux",
                sys_bin,
                true,
                true,
                false,
            ),
            None
        );

        // Standalone binary when no system package exists is NOT shadowed.
        assert_eq!(
            detect_shadowed_install_for_channel(
                Channel::Stable,
                user_bin,
                "linux",
                sys_bin,
                false,
                false,
                false,
            ),
            None
        );

        // Non-Linux OS never reports Linux package shadowing.
        assert_eq!(
            detect_shadowed_install_for_channel(
                Channel::Stable,
                user_bin,
                "macos",
                sys_bin,
                true,
                true,
                false,
            ),
            None
        );

        // A user-local symlink pointing directly to the system binary is NOT shadowed.
        #[cfg(unix)]
        {
            let root = temp_dir("shadowed-symlink");
            let fake_sys = root.join("system-f-office-desktop");
            let fake_link = root.join("local-f-office-desktop");
            fs::write(&fake_sys, b"stub").expect("write sys");
            std::os::unix::fs::symlink(&fake_sys, &fake_link).expect("symlink");
            assert_eq!(
                detect_shadowed_install_for_channel(
                    Channel::Stable,
                    &fake_link,
                    "linux",
                    &fake_sys,
                    true,
                    true,
                    false,
                ),
                None
            );
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn update_config_resolution_and_url_safety_guards() {
        let (signing, _) = test_keypair(0x55);
        let pub_hex = hex::encode(signing.verifying_key().to_bytes());

        // Unset environment falls back to the pinned production manifest URL and Ed25519 key.
        let default_cfg = resolve_update_config_with(|_| None).expect("default pinned config");
        assert_eq!(default_cfg.manifest_url, DEFAULT_UPDATE_MANIFEST_URL);
        assert_eq!(
            default_cfg.signature_url,
            format!("{DEFAULT_UPDATE_MANIFEST_URL}.sig")
        );
        assert_eq!(
            default_cfg.trusted_key,
            TrustedPublicKey::from_hex(DEFAULT_UPDATE_PUBKEY_HEX).expect("valid pinned key")
        );

        // Blank overrides also fall back to the pinned production key.
        let blank_cfg = resolve_update_config_with(|key| match key {
            k if k == UPDATE_PUBKEY_HEX_ENV => Some("   ".to_owned()),
            _ => None,
        })
        .expect("blank override falls back to pinned key");
        assert_eq!(blank_cfg.trusted_key, default_cfg.trusted_key);

        // Malformed explicit pubkey override is rejected cleanly.
        assert!(matches!(
            resolve_update_config_with(|key| match key {
                k if k == UPDATE_PUBKEY_HEX_ENV => Some("not-hex".to_owned()),
                _ => None,
            }),
            Err(UpdateError::InvalidPublicKey(_))
        ));

        // Remote plain HTTP and file:// URLs are refused; HTTPS and loopback HTTP are allowed.
        assert!(validate_update_url("https://f-office.org/downloads/releases.json").is_ok());
        assert!(validate_update_url("http://127.0.0.1:9999/releases.json").is_ok());
        assert!(validate_update_url("http://localhost:8080/releases.json").is_ok());
        assert!(validate_update_url("http://[::1]:8080/releases.json").is_ok());
        assert!(validate_update_url("http://example.com/releases.json").is_err());
        assert!(validate_update_url("http://127.0.0.1.example.com/releases.json").is_err());
        assert!(validate_update_url("http://localhost:80ab/releases.json").is_err());
        assert!(validate_update_url("file:///etc/passwd").is_err());

        let cfg = resolve_update_config_with(|key| match key {
            k if k == UPDATE_MANIFEST_URL_ENV => {
                Some("http://127.0.0.1:4321/releases.json".to_owned())
            }
            k if k == UPDATE_PUBKEY_HEX_ENV => Some(pub_hex.clone()),
            _ => None,
        })
        .expect("valid loopback config");
        assert_eq!(cfg.manifest_url, "http://127.0.0.1:4321/releases.json");
        assert_eq!(cfg.signature_url, "http://127.0.0.1:4321/releases.json.sig");
        assert_eq!(
            cfg.trusted_key,
            TrustedPublicKey::from_hex(&pub_hex).expect("override key")
        );
    }

    /// Minimal pure-std localhost HTTP fixture server for offline updater end-to-end tests.
    fn spawn_fixture_server(
        build_routes: impl FnOnce(&str) -> BTreeMap<String, Vec<u8>>,
    ) -> (String, Arc<AtomicBool>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener
            .set_nonblocking(true)
            .expect("set nonblocking listener");
        let addr = listener.local_addr().expect("local addr");
        let base_url = format!("http://{addr}");
        let routes = build_routes(&base_url);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0_u8; 2048];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");
                        if let Some(body) = routes.get(path) {
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(body);
                        } else {
                            let _ = stream.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        (base_url, stop)
    }

    #[test]
    fn localhost_signed_update_check_install_and_tamper_rejection() {
        let root = temp_dir("localhost-e2e");
        let bin_path = root.join(exe_name("f-office"));
        write_executable(&bin_path, &stub_bytes("0.12.3", true));

        let (signing, trusted) = test_keypair(0x33);
        let (_, wrong_pub) = test_keypair(0x99);
        let v2_bytes = stub_bytes("0.12.4", true);

        let (base_url, stop) = spawn_fixture_server(|base| {
            let mut artifacts = BTreeMap::new();
            artifacts.insert(
                "linux-x86_64".to_owned(),
                ReleaseArtifact {
                    url: format!("{base}/f-office-v2"),
                    sha256: sha256_hex(&v2_bytes),
                    size: v2_bytes.len() as u64,
                    signature: hex::encode(signing.sign(&v2_bytes).to_bytes()),
                },
            );
            let manifest = ReleaseManifest {
                schema_version: MANIFEST_SCHEMA_VERSION,
                channel: Channel::CURRENT.as_str().to_owned(),
                version: "0.12.4".to_owned(),
                published_at: "2026-12-21T00:00:00Z".to_owned(),
                notes_url: "https://f-office.org/releases/0.12.4".to_owned(),
                notes: "- Bug fixes".to_owned(),
                artifacts,
            };
            let manifest_bytes = serde_json::to_vec_pretty(&manifest).expect("manifest json");
            let manifest_sig = hex::encode(signing.sign(&manifest_bytes).to_bytes());
            let mut routes = BTreeMap::new();
            routes.insert("/releases.json".to_owned(), manifest_bytes);
            routes.insert("/releases.json.sig".to_owned(), manifest_sig.into_bytes());
            routes.insert("/f-office-v2".to_owned(), v2_bytes.clone());
            routes
        });

        let cfg = UpdateConfig {
            manifest_url: format!("{base_url}/releases.json"),
            signature_url: format!("{base_url}/releases.json.sig"),
            trusted_key: trusted,
        };

        // Already at 0.12.4 -> UpToDate.
        let up_to_date =
            check_for_update("0.12.4", "linux-x86_64", &cfg).expect("up-to-date check");
        assert_eq!(
            up_to_date,
            UpdateCheckOutcome::UpToDate {
                current_version: "0.12.4".to_owned()
            }
        );

        // Wrong trusted key -> InvalidSignature.
        let wrong_cfg = UpdateConfig {
            trusted_key: wrong_pub,
            ..cfg.clone()
        };
        assert!(matches!(
            check_for_update("0.12.3", "linux-x86_64", &wrong_cfg),
            Err(UpdateError::InvalidSignature(_))
        ));

        // 0.12.3 -> Available -> download + verify + atomic install -> v2 active!
        let available = match check_for_update("0.12.3", "linux-x86_64", &cfg)
            .expect("update check succeeds")
        {
            UpdateCheckOutcome::Available(avail) => avail,
            other => panic!("expected Available, got {other:?}"),
        };
        let applied = download_and_install_update(
            &available,
            &InstallKind::StandaloneBinary(bin_path.clone()),
        )
        .expect("verified localhost update installs cleanly");
        assert_eq!(applied.version, "0.12.4");
        assert_eq!(run_version(&bin_path), "f-office 0.12.4");

        stop.store(true, Ordering::Relaxed);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn silent_staging_uses_new_noindex_suffix_and_applies_atomically_on_quit() {
        use super::{commit_staged_update, stage_verified_update};

        let root = temp_dir("stage-noindex");
        let bin_path = root.join("F-Office.app");
        // Exercise standalone binary target with `.new.noindex` sibling name.
        let exe_path = root.join(exe_name("f-office-desktop"));
        write_executable(&exe_path, &stub_bytes("0.13.0", true));

        let bundle_paths = UpdatePaths::for_target(&bin_path).expect("bundle paths");
        assert_eq!(
            bundle_paths
                .staged_target
                .file_name()
                .and_then(|n| n.to_str()),
            Some(".F-Office.app.new.noindex"),
            "staged macOS bundle must carry .new.noindex suffix so Spotlight ignores it"
        );
        assert!(
            bundle_paths
                .backup_path
                .to_string_lossy()
                .ends_with(".noindex")
        );

        let (signing, trusted) = test_keypair(0x5A);
        let v2_bytes = stub_bytes("0.13.1", true);
        let (manifest_bytes, manifest_sig) = sign_release_for_channel(
            &signing,
            Channel::CURRENT,
            "0.13.1",
            "linux-x86_64",
            &v2_bytes,
            "- Faster tables",
        );

        // Stage silently: installed binary MUST stay on 0.13.0 while .new.noindex exists beside it.
        let staged = stage_verified_update(
            &exe_path,
            "0.13.0",
            "linux-x86_64",
            &manifest_bytes,
            &manifest_sig,
            &v2_bytes,
            &trusted,
        )
        .expect("stage update cleanly");
        assert_eq!(staged.version, "0.13.1");
        assert_eq!(staged.notes, "- Faster tables");
        let expected_staged = staged_file_name("f-office-desktop");
        assert_eq!(
            staged.staged_path.file_name().and_then(|n| n.to_str()),
            Some(expected_staged.as_str())
        );
        assert!(staged.staged_path.exists());
        assert_eq!(run_version(&exe_path), "f-office 0.13.0");

        // Commit on quit / restart: swaps .new.noindex into place atomically and cleans up.
        let applied = commit_staged_update(&staged).expect("commit staged update");
        assert_eq!(applied.version, "0.13.1");
        assert_eq!(run_version(&exe_path), "f-office 0.13.1");
        assert!(!staged.staged_path.exists());

        let _ = fs::remove_dir_all(&root);
    }
}
