//! App-wide desktop update coordinator: manages the 3-way [`UpdateMode`] state machine,
//! hourly background checks (plus startup check), silent `.new.noindex` staging, release-notes
//! caching, post-upgrade What's New tracking, and atomic apply-on-quit / apply-on-restart.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Global, SharedString};

use super::DesktopWindows;
use super::config::DesktopConfigStore;
use super::platform::{DesktopPlatform, DesktopUpdateCheck};
use super::update_notes::{
    Launch, default_cache_path_for_channel, default_state_path_for_channel, load_merged_changelog,
    mark_presented_at, parse_single_release_notes, record_launch_at, upsert_cached_notes_at,
};
use super::updater::{
    AvailableUpdate, InstallKind, StagedUpdate, UpdateCheckOutcome, commit_staged_update,
    current_install_kind, current_platform_target, download_and_stage_update,
    relaunch_installed_target,
};
use crate::channel::{APP_VERSION, Channel};
use crate::chrome::{AboutUpdatesSnapshot, ReleaseSection, UpdateMode, UpdateStatus};
use crate::host::log_error;

/// Initial delay after app launch before running the first background update check.
pub const INITIAL_UPDATE_CHECK_DELAY: Duration = Duration::from_secs(15);

/// Cadence between automatic background update checks.
pub const HOURLY_UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(3_600);

/// App-wide desktop updater & What's New state stored as a GPUI [`Global`].
pub struct DesktopUpdateGlobal {
    config: DesktopConfigStore,
    platform: Arc<dyn DesktopPlatform>,
    status: UpdateStatus,
    available: Option<(InstallKind, Box<AvailableUpdate>)>,
    staged: Option<(InstallKind, StagedUpdate)>,
    managed_notes: Option<(String, String)>,
    relaunch_on_quit: bool,
    in_flight: bool,
    state_path: Option<PathBuf>,
    cache_path: Option<PathBuf>,
    launch: Launch,
    pending_whats_new: bool,
    scheduler_started: bool,
}

impl Global for DesktopUpdateGlobal {}

impl DesktopUpdateGlobal {
    /// Creates a new coordinator backed by `config`, `platform`, and optional disk paths for
    /// `update-notes.json` and `update-notes-cache.md`.
    #[must_use]
    pub fn new(
        config: DesktopConfigStore,
        platform: Arc<dyn DesktopPlatform>,
        state_path: Option<PathBuf>,
        cache_path: Option<PathBuf>,
        current_version: &str,
    ) -> Self {
        let launch = match state_path.as_deref() {
            Some(path) => record_launch_at(path, current_version),
            None => Launch::FirstInstall {
                current: current_version.to_owned(),
            },
        };
        let pending_whats_new = launch.should_present();
        let initial_status = match current_install_kind() {
            Some(InstallKind::ManagedByPackageManager {
                manager,
                upgrade_command,
                ..
            }) => UpdateStatus::ManagedByPackageManager {
                manager: SharedString::new_static(manager),
                upgrade_command: SharedString::new_static(upgrade_command),
                latest_version: None,
            },
            _ => UpdateStatus::Idle,
        };
        Self {
            config,
            platform,
            status: initial_status,
            available: None,
            staged: None,
            managed_notes: None,
            relaunch_on_quit: false,
            in_flight: false,
            state_path,
            cache_path,
            launch,
            pending_whats_new,
            scheduler_started: false,
        }
    }

    /// Returns the current [`UpdateStatus`].
    #[must_use]
    pub fn status(&self) -> &UpdateStatus {
        &self.status
    }

    /// Whether an update check or download/staging task is currently in flight.
    #[must_use]
    pub const fn is_in_flight(&self) -> bool {
        self.in_flight
    }

    /// Returns whether a staged update is queued to relaunch after quitting.
    #[must_use]
    pub const fn will_relaunch_on_quit(&self) -> bool {
        self.relaunch_on_quit
    }

    /// Returns the persisted [`UpdateMode`].
    #[must_use]
    pub fn mode(&self) -> UpdateMode {
        self.config.snapshot().update_mode
    }

    /// Returns whether a one-shot post-upgrade What's New dialog should open on the first window,
    /// consuming the pending flag so it never fires twice.
    pub fn take_pending_whats_new(&mut self) -> bool {
        std::mem::take(&mut self.pending_whats_new)
    }

    /// Marks the current version's What's New as presented in `update-notes.json`.
    pub fn mark_presented(&mut self) {
        self.pending_whats_new = false;
        if let Some(path) = self.state_path.as_deref() {
            mark_presented_at(path, APP_VERSION);
        }
    }

    /// Builds the full read-only [`AboutUpdatesSnapshot`] rendered by the About & Updates dialog.
    #[must_use]
    pub fn snapshot(&self) -> AboutUpdatesSnapshot {
        let merged = load_merged_changelog(self.cache_path.as_deref());
        let releases = self.releases_for_display(&merged);
        let upgrade_summary = self
            .launch
            .upgrade_summary()
            .filter(|_| {
                !matches!(
                    self.status,
                    UpdateStatus::Available { .. } | UpdateStatus::ReadyToRestart { .. }
                )
            })
            .map(SharedString::from);
        AboutUpdatesSnapshot {
            app_name: SharedString::new_static(Channel::CURRENT.app_name()),
            current_version: SharedString::new_static(APP_VERSION),
            is_preview: Channel::CURRENT.is_preview(),
            mode: self.mode(),
            status: self.status.clone(),
            releases,
            upgrade_summary,
        }
    }

    fn releases_for_display(&self, merged: &[ReleaseSection]) -> Vec<ReleaseSection> {
        match &self.status {
            UpdateStatus::Available { version, notes }
            | UpdateStatus::ReadyToRestart { version, notes } => {
                if let Some(incoming) = parse_single_release_notes(version.as_ref(), notes.as_ref())
                {
                    return vec![incoming];
                }
                if let Some(found) = merged.iter().find(|r| r.version == *version) {
                    return vec![found.clone()];
                }
                self.launch.range(merged)
            }
            UpdateStatus::ManagedByPackageManager {
                latest_version: Some(version),
                ..
            } => {
                if let Some((ver, notes)) = &self.managed_notes
                    && ver == version.as_ref()
                    && let Some(incoming) = parse_single_release_notes(ver, notes)
                {
                    return vec![incoming];
                }
                if let Some(found) = merged.iter().find(|r| r.version == *version) {
                    return vec![found.clone()];
                }
                self.launch.range(merged)
            }
            _ => self.launch.range(merged),
        }
    }

    /// Persists a new [`UpdateMode`] in `config.json`.
    pub fn set_mode(&mut self, mode: UpdateMode) {
        self.config.update(|cfg| cfg.update_mode = mode);
    }

    /// Sets whether a committed staged update should relaunch the app after quitting.
    pub fn set_relaunch_on_quit(&mut self, relaunch: bool) {
        self.relaunch_on_quit = relaunch;
    }

    /// Commits any staged `.new.noindex` update atomically during app shutdown and relaunches if
    /// requested via **Restart to update**.
    pub fn apply_staged_on_quit(&mut self) -> Option<Result<String, String>> {
        let relaunch = std::mem::take(&mut self.relaunch_on_quit);
        let (install_kind, staged) = self.staged.take()?;
        match commit_staged_update(&staged) {
            Ok(applied) => {
                if relaunch && let Err(err) = relaunch_installed_target(&install_kind) {
                    log_error(&format!("could not relaunch updated F-Office: {err}"));
                }
                Some(Ok(applied.version))
            }
            Err(err) => {
                log_error(&format!("failed to apply staged update on quit: {err}"));
                Some(Err(err.to_string()))
            }
        }
    }
}

/// Ensures [`DesktopUpdateGlobal`] exists on `cx`, initializing it with `config` and `platform`
/// (ephemeral notes paths when `use_disk_notes` is `false`, e.g. in isolated tests).
pub fn ensure_update_global(
    config: DesktopConfigStore,
    platform: Arc<dyn DesktopPlatform>,
    use_disk_notes: bool,
    cx: &mut App,
) {
    if cx.has_global::<DesktopUpdateGlobal>() {
        return;
    }
    let (state_path, cache_path) = if use_disk_notes {
        (
            default_state_path_for_channel(Channel::CURRENT),
            default_cache_path_for_channel(Channel::CURRENT),
        )
    } else {
        (None, None)
    };
    cx.set_global(DesktopUpdateGlobal::new(
        config,
        platform,
        state_path,
        cache_path,
        APP_VERSION,
    ));
}

/// Notifies all open desktop windows so the quiet header pill and any open About & Updates dialog
/// re-render immediately after an update state transition.
///
/// Uses `cx.notify(entity_id)` directly instead of `hosted.update(cx, ...)` so notifying open
/// windows is always re-entrancy-safe even when invoked synchronously from inside an already-leased
/// `HostedView` update (for example clicking *Check for updates*, *Download*, or changing
/// `UpdateMode`).
pub fn notify_desktop_windows(cx: &mut App) {
    if !cx.has_global::<DesktopWindows>() {
        return;
    }
    let ids: Vec<gpui::EntityId> = cx
        .global::<DesktopWindows>()
        .entries
        .iter()
        .filter_map(|entry| entry.hosted.upgrade().map(|hosted| hosted.entity_id()))
        .collect();
    for id in ids {
        cx.notify(id);
    }
}

/// Starts the single process-wide background update loop (initial check after
/// [`INITIAL_UPDATE_CHECK_DELAY`], then every [`HOURLY_UPDATE_CHECK_INTERVAL`]).
///
/// Called from `main.rs` on real desktop launches (never auto-spawned in unit tests unless
/// explicitly tested).
pub fn start_background_update_scheduler(
    config: DesktopConfigStore,
    platform: Arc<dyn DesktopPlatform>,
    cx: &mut App,
) {
    ensure_update_global(config, platform, true, cx);
    {
        let global = cx.global_mut::<DesktopUpdateGlobal>();
        if global.scheduler_started {
            return;
        }
        global.scheduler_started = true;
    }

    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(INITIAL_UPDATE_CHECK_DELAY)
            .await;
        loop {
            cx.update(|cx| {
                trigger_update_check(false, cx);
            });
            cx.background_executor()
                .timer(HOURLY_UPDATE_CHECK_INTERVAL)
                .await;
        }
    })
    .detach();
}

/// Starts an update check (`manual = true` always runs even when `UpdateMode::Off`;
/// `manual = false` respects `UpdateMode::Off` and skips silently).
///
/// When `UpdateMode::Automatic` finds a newer signed release, it immediately downloads, verifies
/// Ed25519 + SHA-256, probes `--self-check`, and stages `.new.noindex` -> [`UpdateStatus::ReadyToRestart`].
/// When `UpdateMode::NotifyOnly` (or manual check under `Off`) finds a newer release, it caches
/// the release notes and reports [`UpdateStatus::Available`] without downloading.
pub fn trigger_update_check(manual: bool, cx: &mut App) {
    if !cx.has_global::<DesktopUpdateGlobal>() {
        return;
    }
    let (mode, platform, already_staged) = {
        let global = cx.global_mut::<DesktopUpdateGlobal>();
        if global.in_flight {
            return;
        }
        let mode = global.mode();
        if !manual && mode == UpdateMode::Off {
            return;
        }
        if !manual && global.staged.is_some() {
            return;
        }
        global.in_flight = true;
        if manual {
            global.status = UpdateStatus::Checking;
        }
        (mode, Arc::clone(&global.platform), global.staged.is_some())
    };
    if manual {
        notify_desktop_windows(cx);
    }

    let current_version = APP_VERSION.to_owned();
    let platform_target = current_platform_target();
    let check_task = cx
        .background_executor()
        .spawn(async move { platform.check_for_update(&current_version, &platform_target) });

    cx.spawn(async move |cx| {
        let result = check_task.await;
        let auto_stage_target: Option<(InstallKind, Box<AvailableUpdate>)> = cx.update(|cx| {
            if !cx.has_global::<DesktopUpdateGlobal>() {
                return None;
            }
            let global = cx.global_mut::<DesktopUpdateGlobal>();
            match result {
                DesktopUpdateCheck::MissingInstall => {
                    global.in_flight = false;
                    if manual {
                        global.status = UpdateStatus::Error {
                            message: "Could not locate the running F-Office executable.".into(),
                        };
                    }
                    None
                }
                DesktopUpdateCheck::ManagedByPackageManager {
                    manager,
                    upgrade_command,
                    latest_version,
                    notes,
                    ..
                } => {
                    global.in_flight = false;
                    if let Some(ref ver) = latest_version {
                        if let Some(cache_path) = global.cache_path.as_deref() {
                            let _ = upsert_cached_notes_at(cache_path, ver, &notes);
                        }
                        global.managed_notes = Some((ver.clone(), notes));
                    } else {
                        global.managed_notes = None;
                    }
                    global.status = UpdateStatus::ManagedByPackageManager {
                        manager: SharedString::new_static(manager),
                        upgrade_command: SharedString::new_static(upgrade_command),
                        latest_version: latest_version.map(SharedString::from),
                    };
                    None
                }
                DesktopUpdateCheck::Error(message) => {
                    global.in_flight = false;
                    if manual {
                        global.status = UpdateStatus::Error {
                            message: SharedString::from(message),
                        };
                    } else {
                        log_error(&format!("background update check failed: {message}"));
                    }
                    None
                }
                DesktopUpdateCheck::Checked {
                    install_kind,
                    outcome,
                } => match outcome {
                    UpdateCheckOutcome::UpToDate { .. } => {
                        global.in_flight = false;
                        global.available = None;
                        if !already_staged {
                            global.status = UpdateStatus::UpToDate;
                        }
                        None
                    }
                    UpdateCheckOutcome::Available(available) => {
                        if let Some(cache_path) = global.cache_path.as_deref() {
                            let _ = upsert_cached_notes_at(
                                cache_path,
                                &available.manifest.version,
                                &available.manifest.notes,
                            );
                        }
                        if global
                            .staged
                            .as_ref()
                            .is_some_and(|(_, s)| s.version == available.manifest.version)
                        {
                            global.in_flight = false;
                            return None;
                        }
                        let version = SharedString::from(available.manifest.version.clone());
                        let notes = SharedString::from(available.manifest.notes.clone());
                        if mode == UpdateMode::Automatic {
                            global.status = UpdateStatus::Downloading { version };
                            Some((install_kind, available))
                        } else {
                            global.in_flight = false;
                            global.available = Some((install_kind, available));
                            global.status = UpdateStatus::Available { version, notes };
                            None
                        }
                    }
                },
            }
        });
        cx.update(notify_desktop_windows);

        if let Some((install_kind, available)) = auto_stage_target {
            finish_staging_update(install_kind, available, manual, cx).await;
        }
    })
    .detach();
}

/// Downloads, verifies, and stages the currently [`UpdateStatus::Available`] update when the user
/// clicks **Download & install** in the About & Updates dialog.
pub fn trigger_download_available(cx: &mut App) {
    if !cx.has_global::<DesktopUpdateGlobal>() {
        return;
    }
    let Some((install_kind, available)) = ({
        let global = cx.global_mut::<DesktopUpdateGlobal>();
        if global.in_flight {
            return;
        }
        let Some((kind, avail)) = global.available.take() else {
            return;
        };
        global.in_flight = true;
        global.status = UpdateStatus::Downloading {
            version: SharedString::from(avail.manifest.version.clone()),
        };
        Some((kind, avail))
    }) else {
        return;
    };
    notify_desktop_windows(cx);

    cx.spawn(async move |cx| {
        finish_staging_update(install_kind, available, true, cx).await;
    })
    .detach();
}

async fn finish_staging_update(
    install_kind: InstallKind,
    available: Box<AvailableUpdate>,
    surface_errors: bool,
    cx: &mut gpui::AsyncApp,
) {
    let kind_bg = install_kind.clone();
    let avail_bg = available.clone();
    let stage_result = cx
        .background_executor()
        .spawn(async move { download_and_stage_update(&avail_bg, &kind_bg) })
        .await;

    cx.update(|cx| {
        if !cx.has_global::<DesktopUpdateGlobal>() {
            return;
        }
        let global = cx.global_mut::<DesktopUpdateGlobal>();
        global.in_flight = false;
        match stage_result {
            Ok(staged) => {
                let version = SharedString::from(staged.version.clone());
                let notes = SharedString::from(staged.notes.clone());
                global.available = None;
                global.staged = Some((install_kind, staged));
                global.status = UpdateStatus::ReadyToRestart { version, notes };
            }
            Err(err) => {
                if surface_errors {
                    global.available = Some((install_kind, available));
                    global.status = UpdateStatus::Error {
                        message: SharedString::from(err.to_string()),
                    };
                } else {
                    log_error(&format!("background update staging failed: {err}"));
                    let version = SharedString::from(available.manifest.version.clone());
                    let notes = SharedString::from(available.manifest.notes.clone());
                    global.available = Some((install_kind, available));
                    global.status = UpdateStatus::Available { version, notes };
                }
            }
        }
        notify_desktop_windows(cx);
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::thread;

    use ed25519_dalek::{Signer as _, SigningKey};

    use super::{DesktopUpdateGlobal, trigger_download_available, trigger_update_check};
    use crate::channel::Channel;
    use crate::chrome::{UpdateMode, UpdateStatus};
    use crate::host::desktop::config::DesktopConfigStore;
    use crate::host::desktop::platform::{
        DesktopPlatform, TempDesktopPlatform, TempUpdateBehavior,
    };
    use crate::host::desktop::update_notes::{
        UPDATE_NOTES_CACHE_FILE, UPDATE_NOTES_STATE_FILE, UpdateNotesState, save_state_to,
    };
    use crate::host::desktop::updater::{
        AvailableUpdate, InstallKind, MANIFEST_SCHEMA_VERSION, ReleaseArtifact, ReleaseManifest,
        TrustedPublicKey, sha256_hex,
    };

    static TEST_DIRS: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEST_DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "f-office-update-ctrl-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_executable_script(path: &Path, script: &str) {
        fs::write(path, script).expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
        }
    }

    fn run_version(path: &Path) -> String {
        let mut attempt = 0_u8;
        let out = loop {
            match Command::new(path).arg("--version").output() {
                Ok(out) => break out,
                Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 8 => {
                    attempt += 1;
                    thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(err) => panic!("run binary failed: {err}"),
            }
        };
        assert!(out.status.success());
        String::from_utf8(out.stdout)
            .expect("utf8")
            .trim()
            .to_owned()
    }

    fn spawn_artifact_server(payload: Vec<u8>) -> (String, Arc<AtomicBool>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("addr");
        let url = format!("http://{addr}/f-office-v2");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0_u8; 1024];
                        let _ = stream.read(&mut buf);
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            payload.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&payload);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (url, stop)
    }

    fn build_signed_available(
        current_version: &str,
        next_version: &str,
        url: &str,
        payload: &[u8],
        notes: &str,
    ) -> Box<AvailableUpdate> {
        let signing = SigningKey::from_bytes(&[0x61; 32]);
        let trusted = TrustedPublicKey::from_verifying_key(signing.verifying_key());
        let artifact = ReleaseArtifact {
            url: url.to_owned(),
            sha256: sha256_hex(payload),
            size: payload.len() as u64,
            signature: hex::encode(signing.sign(payload).to_bytes()),
        };
        let mut artifacts = BTreeMap::new();
        artifacts.insert(
            crate::host::desktop::updater::current_platform_target(),
            artifact.clone(),
        );
        let manifest = ReleaseManifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            channel: Channel::CURRENT.as_str().to_owned(),
            version: next_version.to_owned(),
            published_at: "2026-12-22T08:00:00Z".to_owned(),
            notes_url: format!("https://f-office.org/releases/{next_version}"),
            notes: notes.to_owned(),
            artifacts,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).expect("manifest json");
        let manifest_signature_hex = hex::encode(signing.sign(&manifest_bytes).to_bytes());
        Box::new(AvailableUpdate {
            current_version: current_version.to_owned(),
            manifest,
            manifest_bytes,
            manifest_signature_hex,
            platform_target: crate::host::desktop::updater::current_platform_target(),
            artifact,
            trusted_key: trusted,
        })
    }

    #[gpui::test]
    fn notify_only_reports_available_then_downloads_and_applies_on_quit(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = temp_dir("notify-only");
        let exe_path = root.join("f-office-desktop");
        write_executable_script(
            &exe_path,
            "#!/bin/sh\nif [ \"$1\" = \"--self-check\" ]; then echo ok 0.13.0; else echo f-office 0.13.0; fi\n",
        );
        let v2_bytes = b"#!/bin/sh\nif [ \"$1\" = \"--self-check\" ]; then echo ok 99.0.0; else echo f-office 99.0.0; fi\n";
        let (url, stop) = spawn_artifact_server(v2_bytes.to_vec());
        let available = build_signed_available(
            crate::channel::APP_VERSION,
            "99.0.0",
            &url,
            v2_bytes,
            "### Added\n- **Turbo tables**: Instant cell layout.\n\n### Fixed\n- Zoom jitter.",
        );

        let config = DesktopConfigStore::open_at(root.join("config.json"));
        config.update(|cfg| cfg.update_mode = UpdateMode::NotifyOnly);
        let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
        platform.set_update_behavior(TempUpdateBehavior::Available {
            install_kind: InstallKind::StandaloneBinary(exe_path.clone()),
            available,
        });
        let state_path = root.join(UPDATE_NOTES_STATE_FILE);
        let cache_path = root.join(UPDATE_NOTES_CACHE_FILE);

        cx.update(|cx| {
            cx.set_global(DesktopUpdateGlobal::new(
                config.clone(),
                Arc::clone(&platform) as Arc<dyn DesktopPlatform>,
                Some(state_path.clone()),
                Some(cache_path.clone()),
                crate::channel::APP_VERSION,
            ));
            trigger_update_check(false, cx);
        });
        cx.run_until_parked();

        // NotifyOnly must report Available WITHOUT staging `.new.noindex`, and cache release notes.
        let status = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
        assert!(matches!(
            status,
            UpdateStatus::Available { ref version, .. } if version.as_ref() == "99.0.0"
        ));
        assert!(!root.join(".f-office-desktop.new.noindex").exists());
        let cached = fs::read_to_string(&cache_path).expect("cached release notes written");
        assert!(cached.contains("## 99.0.0"));
        assert!(cached.contains("Turbo tables"));

        // Snapshot exposes incoming 99.0.0 release notes.
        let snap = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().snapshot());
        assert_eq!(snap.releases.len(), 1);
        assert_eq!(snap.releases[0].version.as_ref(), "99.0.0");
        assert_eq!(
            snap.releases[0].highlights[0].title.as_ref(),
            "Turbo tables"
        );
        assert_eq!(snap.releases[0].also_fixed[0].as_ref(), "Zoom jitter.");

        // User clicks Download & install -> downloads, verifies, stages `.new.noindex`, ReadyToRestart!
        cx.update(trigger_download_available);
        cx.run_until_parked();
        let status = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
        assert!(matches!(
            status,
            UpdateStatus::ReadyToRestart { ref version, .. } if version.as_ref() == "99.0.0"
        ));
        assert!(root.join(".f-office-desktop.new.noindex").exists());
        assert_eq!(run_version(&exe_path), "f-office 0.13.0");

        // On app quit, staged update swaps into place atomically!
        let committed = cx.update(|cx| {
            cx.global_mut::<DesktopUpdateGlobal>()
                .apply_staged_on_quit()
        });
        assert_eq!(committed, Some(Ok("99.0.0".to_owned())));
        assert_eq!(run_version(&exe_path), "f-office 99.0.0");

        stop.store(true, Ordering::Relaxed);
        let _ = fs::remove_dir_all(&root);
    }

    #[gpui::test]
    fn automatic_mode_silently_stages_and_post_upgrade_triggers_whats_new_once(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = temp_dir("auto-stage");
        let exe_path = root.join("f-office-desktop");
        write_executable_script(
            &exe_path,
            "#!/bin/sh\nif [ \"$1\" = \"--self-check\" ]; then echo ok 0.13.0; else echo f-office 0.13.0; fi\n",
        );
        let v2_bytes = b"#!/bin/sh\nif [ \"$1\" = \"--self-check\" ]; then echo ok 99.1.0; else echo f-office 99.1.0; fi\n";
        let (url, stop) = spawn_artifact_server(v2_bytes.to_vec());
        let available = build_signed_available(
            crate::channel::APP_VERSION,
            "99.1.0",
            &url,
            v2_bytes,
            "- Silent staging",
        );

        let state_path = root.join(UPDATE_NOTES_STATE_FILE);
        // Simulate previous run on 0.12.0 so launching on 0.13.0 is an upgrade across multiple versions!
        save_state_to(
            &state_path,
            &UpdateNotesState {
                last_run: Some("0.12.0".to_owned()),
                presented: Some("0.12.0".to_owned()),
            },
        )
        .expect("seed old launch");

        let config = DesktopConfigStore::open_at(root.join("config.json"));
        let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
        platform.set_update_behavior(TempUpdateBehavior::Available {
            install_kind: InstallKind::StandaloneBinary(exe_path.clone()),
            available,
        });

        cx.update(|cx| {
            cx.set_global(DesktopUpdateGlobal::new(
                config.clone(),
                Arc::clone(&platform) as Arc<dyn DesktopPlatform>,
                Some(state_path.clone()),
                Some(root.join(UPDATE_NOTES_CACHE_FILE)),
                crate::channel::APP_VERSION,
            ));
        });

        // Post-upgrade launch offers pending What's New exactly once with multi-version range.
        let (first_take, second_take, snap_before) = cx.update(|cx| {
            let g = cx.global_mut::<DesktopUpdateGlobal>();
            let snap = g.snapshot();
            let first = g.take_pending_whats_new();
            let second = g.take_pending_whats_new();
            (first, second, snap)
        });
        assert!(first_take, "upgrade launch must trigger What's New once");
        assert!(!second_take, "second window must not re-trigger What's New");
        assert!(
            snap_before.releases.len() >= 2,
            "upgrading 0.12.0 -> 0.13.0 must include skipped releases, got {:?}",
            snap_before
                .releases
                .iter()
                .map(|r| r.version.as_ref())
                .collect::<Vec<_>>()
        );
        assert!(snap_before.upgrade_summary.is_some());

        // Automatic background check silently downloads, verifies, and stages `.new.noindex`!
        cx.update(|cx| trigger_update_check(false, cx));
        cx.run_until_parked();
        let status = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
        assert!(matches!(
            status,
            UpdateStatus::ReadyToRestart { ref version, .. } if version.as_ref() == "99.1.0"
        ));
        assert!(root.join(".f-office-desktop.new.noindex").exists());

        stop.store(true, Ordering::Relaxed);
        let _ = fs::remove_dir_all(&root);
    }
}
