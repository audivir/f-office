//! Non-blocking background auto-update scheduler for standalone `foffice` release builds.
//!
//! Checks at most once every 12 hours (1 hour backoff after errors), writes nothing to stdout or
//! stderr, and runs inside a detached child process (`foffice update --background`) so foreground
//! commands experience zero added network latency.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{origin, swap};
use crate::files::{self, FileAccess};
use crate::paths::Folders;
use crate::{args, detach, unix_now_secs};

/// Minimum interval between successful background update checks (12 hours).
const SUCCESS_TTL_SECS: u64 = 12 * 60 * 60;

/// Retry interval after a failed background update check (1 hour).
const FAILURE_BACKOFF_SECS: u64 = 60 * 60;

/// State file stored inside the `foffice` cache folder.
const STATE_FILENAME: &str = "update-state.json";

/// Persisted background update check state.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct UpdateState {
    /// Unix timestamp of the last check attempt or completion.
    pub(crate) last_checked_unix: Option<u64>,
    /// Unix timestamp of the last failed check (cleared on success).
    pub(crate) last_error_unix: Option<u64>,
    /// Most recently observed remote release version.
    pub(crate) last_seen_version: Option<String>,
    /// Set to `true` after a swap so the next startup sweeps `.old-*` leftovers.
    #[serde(default)]
    pub(crate) needs_cleanup: bool,
}

/// Triggers a detached background update check when all safety gates and TTL checks pass.
///
/// Always fails open silently: never prints to stdout or stderr and never interrupts the caller.
pub(crate) fn maybe_trigger_background_update(command: &args::Command) {
    if !command_allows_auto_update(command)
        || !is_auto_update_enabled()
        || detach::would_hold_caller_pipe()
    {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if !origin::detect_package_manager(&exe).is_standalone() {
        return;
    }
    let Some(dir) = cache_dir() else {
        return;
    };
    let mut state = load_state(&dir);
    if state.needs_cleanup {
        swap::sweep_leftovers(&exe);
        state.needs_cleanup = false;
        let _ = save_state(&dir, &state);
    }
    let now = unix_now_secs();
    if !is_check_due(&state, now) {
        return;
    }
    state.last_checked_unix = Some(now);
    let _ = save_state(&dir, &state);
    spawn_detached_update(&exe);
}

/// Records the outcome of a manual or background update check in `update-state.json`.
pub(crate) fn record_outcome(succeeded: bool, version: Option<&str>, updated: bool) {
    let Some(dir) = cache_dir() else {
        return;
    };
    let now = unix_now_secs();
    let mut state = load_state(&dir);
    state.last_checked_unix = Some(now);
    state.last_error_unix = if succeeded { None } else { Some(now) };
    if let Some(ver) = version {
        state.last_seen_version = Some(ver.to_owned());
    }
    if updated {
        state.needs_cleanup = true;
    }
    let _ = save_state(&dir, &state);
}

fn command_allows_auto_update(command: &args::Command) -> bool {
    match command {
        args::Command::Update(_) | args::Command::Desktop(_) => false,
        #[cfg(feature = "mcp")]
        args::Command::Mcp(_) => false,
        #[cfg(feature = "serve")]
        args::Command::Serve(_) => false,
        _ => true,
    }
}

/// Returns whether background auto-updates are enabled in the current build and environment.
#[must_use]
pub(crate) fn is_auto_update_enabled() -> bool {
    if crate::channel::Channel::CURRENT != crate::channel::Channel::Stable
        || is_truthy_env("FOFFICE_NO_AUTO_UPDATE")
        || is_truthy_env("CI")
    {
        return false;
    }
    option_env!("FOFFICE_RELEASE_BUILD").is_some()
        || std::env::var_os("FOFFICE_RELEASES_URL").is_some_and(|v| !v.is_empty())
}

fn is_truthy_env(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| is_truthy_value(&value))
}

fn is_truthy_value(value: &OsStr) -> bool {
    let Some(text) = value.to_str() else {
        return !value.is_empty();
    };
    let trimmed = text.trim();
    !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("0")
        && !trimmed.eq_ignore_ascii_case("false")
}

/// Returns whether enough time has passed since the last check or failure.
#[must_use]
pub(crate) const fn is_check_due(state: &UpdateState, now: u64) -> bool {
    if let Some(err_at) = state.last_error_unix {
        return now.saturating_sub(err_at) >= FAILURE_BACKOFF_SECS;
    }
    match state.last_checked_unix {
        Some(checked_at) => now.saturating_sub(checked_at) >= SUCCESS_TTL_SECS,
        None => true,
    }
}

/// The cache folder of `foffice`, which holds `update-state.json`.
fn cache_dir() -> Option<PathBuf> {
    Folders::of_process().cache()
}

pub(crate) fn load_state(dir: &Path) -> UpdateState {
    let path = dir.join(STATE_FILENAME);
    fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn save_state(dir: &Path, state: &UpdateState) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec(state).map_err(std::io::Error::other)?;
    files::write_atomic(&dir.join(STATE_FILENAME), &bytes, FileAccess::Default)
}

fn spawn_detached_update(exe: &Path) {
    // A background check never interrupts the caller's command; a check that does not start
    // waits for the next interval.
    let _ = detach::spawn_detached(exe, ["update", "--background"]);
}
