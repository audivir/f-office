//! Native OS side-effect boundary for [`super::DesktopHost`], mirroring
//! [`super::config::DesktopConfigStore`].
//!
//! Production windows use [`SystemDesktopPlatform`], which calls `rfd` file choosers, GPUI's
//! native Save As sheet, the platform print launcher, the default browser, and the signed
//! updater. Tests inject [`TempDesktopPlatform`] backed by a temporary directory so 100% of real
//! `DesktopHost` logic runs deterministically with zero OS popups, zero network calls, and zero
//! disk pollution.

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use gpui::App;

use super::dialog;
use super::print::{launch_print as system_launch_print, write_temp_print_pdf};
use super::updater::{
    AvailableUpdate, InstallKind, ManagedUpdateCheckOutcome, ShadowedInstall, UpdateCheckOutcome,
    UpdateConfig, check_for_update as system_check_for_update, check_managed_update,
    current_install_kind, current_shadowed_install, resolve_update_config,
};

/// Result of resolving the running installation and checking for a signed desktop update.
#[derive(Debug)]
pub enum DesktopUpdateCheck {
    /// The running executable or `.app` bundle could not be located.
    MissingInstall,
    /// Installation is managed by an OS package manager (`apt` / `dnf`); do not self-overwrite.
    ManagedByPackageManager {
        /// Package manager label (`"apt"` or `"dnf"`).
        manager: &'static str,
        /// Shell command the user runs to upgrade.
        upgrade_command: &'static str,
        /// Managed binary path (for example `/usr/libexec/f-office-desktop`).
        binary: PathBuf,
        /// Latest newer version discovered in the signed release manifest, if any.
        latest_version: Option<String>,
        /// Markdown release notes from the signed manifest for `latest_version`.
        notes: String,
    },
    /// Self-updatable installation checked against the signed release manifest.
    Checked {
        /// Resolved self-updatable installation target.
        install_kind: InstallKind,
        /// Up-to-date or available signed update outcome.
        outcome: UpdateCheckOutcome,
    },
    /// Configuration, network, or signature verification failure message.
    Error(String),
}

/// Executes a real signed-manifest update check for `install_kind` using `config`.
///
/// For OS package-manager installs (`.deb` / `.rpm`), verifies the signed manifest and compares
/// versions WITHOUT requiring a standalone platform binary entry in `manifest.artifacts`.
#[must_use]
pub fn check_for_install_with_config(
    install_kind: InstallKind,
    current_version: &str,
    platform_target: &str,
    config: &UpdateConfig,
) -> DesktopUpdateCheck {
    if let InstallKind::ManagedByPackageManager {
        manager,
        upgrade_command,
        binary,
    } = install_kind
    {
        return match check_managed_update(current_version, config) {
            Ok(ManagedUpdateCheckOutcome::UpToDate { current_version }) => {
                DesktopUpdateCheck::Checked {
                    install_kind: InstallKind::ManagedByPackageManager {
                        manager,
                        upgrade_command,
                        binary,
                    },
                    outcome: UpdateCheckOutcome::UpToDate { current_version },
                }
            }
            Ok(ManagedUpdateCheckOutcome::Available { version, notes, .. }) => {
                DesktopUpdateCheck::ManagedByPackageManager {
                    manager,
                    upgrade_command,
                    binary,
                    latest_version: Some(version),
                    notes,
                }
            }
            Err(error) => DesktopUpdateCheck::Error(error.to_string()),
        };
    }
    match system_check_for_update(current_version, platform_target, config) {
        Ok(outcome) => DesktopUpdateCheck::Checked {
            install_kind,
            outcome,
        },
        Err(error) => DesktopUpdateCheck::Error(error.to_string()),
    }
}

/// Resolved local-folder starting point, home display anchor, and optional sandbox floor for the
/// in-app Files folder explorer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowseConfig {
    /// Starting directory when the Files explorer opens.
    pub default_dir: PathBuf,
    /// Home directory abbreviated as `~` in breadcrumbs, if known.
    pub home_dir: Option<PathBuf>,
    /// Lowest ancestor the explorer may navigate up to (`Some(root)` in temp test sandboxes).
    pub root_floor: Option<PathBuf>,
}

/// One raw local directory entry returned by [`DesktopPlatform::read_dir`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalDirEntry {
    /// Full path of the entry on disk.
    pub path: PathBuf,
    /// Display name of the file or subfolder.
    pub name: String,
    /// `true` when the entry is a directory (following symlinks).
    pub is_dir: bool,
    /// Last modification time when available.
    pub modified: Option<SystemTime>,
}

/// Reads immediate entries of a local filesystem directory without panicking on broken symlinks.
///
/// # Errors
///
/// Returns the OS error message when `dir` cannot be opened or listed.
pub fn read_local_dir(dir: &Path) -> Result<Vec<LocalDirEntry>, String> {
    let reader = std::fs::read_dir(dir).map_err(|err| err.to_string())?;
    let mut entries = Vec::new();
    for item in reader.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().into_owned();
        let meta = std::fs::metadata(&path).ok();
        let is_dir = meta.as_ref().map_or_else(
            || item.file_type().ok().is_some_and(|ft| ft.is_dir()),
            std::fs::Metadata::is_dir,
        );
        let modified = meta.and_then(|m| m.modified().ok());
        entries.push(LocalDirEntry {
            path,
            name,
            is_dir,
            modified,
        });
    }
    Ok(entries)
}

/// Boxed foreground future returned by async file/save chooser boundary methods.
pub type PlatformFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// Native OS side-effect boundary injected into [`super::DesktopHost`].
pub trait DesktopPlatform: Send + Sync + 'static {
    /// Prompts for one or more `.docx` / `.doc` files to open.
    fn pick_open_docx_files(&self, start_dir: Option<PathBuf>) -> PlatformFuture<Vec<PathBuf>>;

    /// Prompts for one revised `.docx` / `.doc` file to compare against the active document.
    fn pick_compare_docx_file(&self, start_dir: Option<PathBuf>)
    -> PlatformFuture<Option<PathBuf>>;

    /// Prompts for one image file to insert into the active document.
    fn pick_image_file(&self, start_dir: Option<PathBuf>) -> PlatformFuture<Option<PathBuf>>;

    /// Prompts for a target save or export path (`Save As`, `Export PDF/DOCX/Text/Markdown`, or
    /// Save-before-close for an untitled document).
    fn prompt_save_path(
        &self,
        dir: &Path,
        suggested_name: &str,
        cx: &mut App,
    ) -> PlatformFuture<Option<PathBuf>>;

    /// Opens an external hyperlink URL in the user's browser.
    fn open_url(&self, url: &str, cx: &mut App);

    /// Hands generated PDF bytes to the platform's print pipeline.
    ///
    /// # Errors
    ///
    /// Returns a human-readable message if writing the temporary PDF or launching the print
    /// viewer/command fails.
    fn launch_print(&self, title: &str, pdf_bytes: &[u8]) -> Result<(), String>;

    /// Resolves the running installation and checks for a signed desktop update.
    fn check_for_update(&self, current_version: &str, platform_target: &str) -> DesktopUpdateCheck;

    /// Returns a Linux duplicate/shadowed install notice when the running standalone binary
    /// shadows the channel's system package-manager binary on disk.
    fn shadowed_install(&self) -> Option<ShadowedInstall> {
        None
    }

    /// Resolves the starting directory, home anchor, and optional sandbox floor for the in-app
    /// Files folder explorer given the active document path (when saved on disk).
    fn browse_config(&self, active_doc_path: Option<&Path>) -> BrowseConfig;

    /// Reads immediate entries of `dir` for the in-app Files folder explorer.
    ///
    /// # Errors
    ///
    /// Returns a human-readable error message when the folder cannot be read.
    fn read_dir(&self, dir: &Path) -> Result<Vec<LocalDirEntry>, String>;
}

/// Real OS implementation used by production desktop windows.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemDesktopPlatform;

impl DesktopPlatform for SystemDesktopPlatform {
    fn pick_open_docx_files(&self, start_dir: Option<PathBuf>) -> PlatformFuture<Vec<PathBuf>> {
        Box::pin(async move { dialog::pick_open_docx_files(start_dir.as_deref()).await })
    }

    fn pick_compare_docx_file(
        &self,
        start_dir: Option<PathBuf>,
    ) -> PlatformFuture<Option<PathBuf>> {
        Box::pin(async move { dialog::pick_compare_docx_file(start_dir.as_deref()).await })
    }

    fn pick_image_file(&self, start_dir: Option<PathBuf>) -> PlatformFuture<Option<PathBuf>> {
        Box::pin(async move { dialog::pick_image_file(start_dir.as_deref()).await })
    }

    fn prompt_save_path(
        &self,
        dir: &Path,
        suggested_name: &str,
        cx: &mut App,
    ) -> PlatformFuture<Option<PathBuf>> {
        let receiver = cx.prompt_for_new_path(dir, Some(suggested_name));
        Box::pin(async move { receiver.await.ok().and_then(Result::ok).flatten() })
    }

    fn open_url(&self, url: &str, cx: &mut App) {
        cx.open_url(url);
    }

    fn launch_print(&self, title: &str, pdf_bytes: &[u8]) -> Result<(), String> {
        let pdf_path = write_temp_print_pdf(title, pdf_bytes).map_err(|err| err.to_string())?;
        system_launch_print(&pdf_path)
            .map(|_| ())
            .map_err(|err| err.to_string())
    }

    fn check_for_update(&self, current_version: &str, platform_target: &str) -> DesktopUpdateCheck {
        let Some(install_kind) = current_install_kind() else {
            return DesktopUpdateCheck::MissingInstall;
        };
        let config = match resolve_update_config() {
            Ok(config) => config,
            Err(error) => return DesktopUpdateCheck::Error(error.to_string()),
        };
        check_for_install_with_config(install_kind, current_version, platform_target, &config)
    }

    fn shadowed_install(&self) -> Option<ShadowedInstall> {
        current_shadowed_install()
    }

    fn browse_config(&self, active_doc_path: Option<&Path>) -> BrowseConfig {
        let home_dir = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        let default_dir = if let Some(parent) = active_doc_path.and_then(Path::parent)
            && parent.is_dir()
        {
            parent.to_path_buf()
        } else if let Some(home) = home_dir.as_deref() {
            let docs = home.join("Documents");
            if docs.is_dir() {
                docs
            } else if home.is_dir() {
                home.to_path_buf()
            } else {
                std::env::current_dir().unwrap_or_default()
            }
        } else {
            std::env::current_dir().unwrap_or_default()
        };
        BrowseConfig {
            default_dir,
            home_dir,
            root_floor: None,
        }
    }

    fn read_dir(&self, dir: &Path) -> Result<Vec<LocalDirEntry>, String> {
        read_local_dir(dir)
    }
}

/// Configurable update response mode for [`TempDesktopPlatform`].
#[derive(Clone, Debug)]
pub enum TempUpdateBehavior {
    /// Report the running version as already up to date.
    UpToDate,
    /// Report a verified available update for `install_kind` (used for offline NotifyOnly /
    /// Automatic staging tests).
    Available {
        install_kind: InstallKind,
        available: Box<AvailableUpdate>,
    },
    /// Report a Linux package-manager install (`apt`/`dnf`).
    ManagedByPackageManager {
        /// Package manager label (`"apt"` or `"dnf"`).
        manager: &'static str,
        /// Upgrade command shown in the prompt.
        upgrade_command: &'static str,
        /// Binary path shown in the prompt.
        binary: PathBuf,
        /// Optional newer version discovered from a manifest.
        latest_version: Option<String>,
        /// Optional Markdown release notes for `latest_version`.
        notes: String,
    },
    /// Run a real signed-manifest HTTP update check against `config` for `install_kind` (used for
    /// offline localhost server interaction & E2E tests without touching process env vars).
    LiveConfig {
        install_kind: InstallKind,
        config: UpdateConfig,
    },
    /// Report a deterministic update-check failure message.
    Error(String),
}

/// Snapshot of side effects recorded by [`TempDesktopPlatform`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TempPlatformSnapshot {
    /// Number of `OpenFile` picker requests handled.
    pub open_docx_calls: usize,
    /// Number of `Compare documents…` picker requests handled.
    pub compare_docx_calls: usize,
    /// Number of `Insert image…` picker requests handled.
    pub insert_image_calls: usize,
    /// Save/export paths returned (including `None` for canceled prompts).
    pub save_paths: Vec<Option<PathBuf>>,
    /// External URLs passed to `open_url`.
    pub opened_urls: Vec<String>,
    /// Printed documents: `(title, pdf_byte_len)`.
    pub printed: Vec<(String, usize)>,
    /// Update checks performed: `(current_version, platform_target)`.
    pub update_checks: Vec<(String, String)>,
}

struct TempPlatformState {
    open_docx_queue: VecDeque<Vec<PathBuf>>,
    compare_docx_queue: VecDeque<Option<PathBuf>>,
    image_queue: VecDeque<Option<PathBuf>>,
    save_path_queue: VecDeque<Option<PathBuf>>,
    default_open_docx: Vec<PathBuf>,
    default_compare_docx: Option<PathBuf>,
    default_image: Option<PathBuf>,
    update_behavior: TempUpdateBehavior,
    shadowed_install: Option<ShadowedInstall>,
    snapshot: TempPlatformSnapshot,
}

/// Deterministic temporary-directory [`DesktopPlatform`] for automated tests and fuzzers.
///
/// Every file picker answers immediately from a queued or default temp fixture (or `None`/empty
/// for Cancel), every Save As / Export prompt resolves inside `root_dir`, and print / URL /
/// update calls are recorded in memory with zero OS popups, zero network calls, and zero writes
/// outside `root_dir`.
pub struct TempDesktopPlatform {
    root_dir: PathBuf,
    save_counter: AtomicUsize,
    state: Mutex<TempPlatformState>,
}

impl TempDesktopPlatform {
    /// Creates a deterministic test platform whose generated Save As / Export targets live under
    /// `root_dir`.
    #[must_use]
    pub fn new(root_dir: PathBuf) -> Self {
        Self {
            root_dir,
            save_counter: AtomicUsize::new(0),
            state: Mutex::new(TempPlatformState {
                open_docx_queue: VecDeque::new(),
                compare_docx_queue: VecDeque::new(),
                image_queue: VecDeque::new(),
                save_path_queue: VecDeque::new(),
                default_open_docx: Vec::new(),
                default_compare_docx: None,
                default_image: None,
                update_behavior: TempUpdateBehavior::UpToDate,
                shadowed_install: None,
                snapshot: TempPlatformSnapshot::default(),
            }),
        }
    }

    /// Root temporary directory used for default Save As / Export targets.
    #[must_use]
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Sets the fallback paths returned by `pick_open_docx_files` when the queue is empty.
    pub fn set_default_open_docx(&self, paths: Vec<PathBuf>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.default_open_docx = paths;
        }
    }

    /// Queues one specific response for the next `pick_open_docx_files` call.
    pub fn push_open_docx(&self, paths: Vec<PathBuf>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.open_docx_queue.push_back(paths);
        }
    }

    /// Sets the fallback path returned by `pick_compare_docx_file` when the queue is empty.
    pub fn set_default_compare_docx(&self, path: Option<PathBuf>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.default_compare_docx = path;
        }
    }

    /// Queues one specific response for the next `pick_compare_docx_file` call.
    pub fn push_compare_docx(&self, path: Option<PathBuf>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.compare_docx_queue.push_back(path);
        }
    }

    /// Sets the fallback image path returned by `pick_image_file` when the queue is empty.
    pub fn set_default_image(&self, path: Option<PathBuf>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.default_image = path;
        }
    }

    /// Queues one specific response for the next `pick_image_file` call.
    pub fn push_image(&self, path: Option<PathBuf>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.image_queue.push_back(path);
        }
    }

    /// Queues one specific response (including `None` to simulate Cancel) for the next
    /// `prompt_save_path` call. When the queue is empty, `prompt_save_path` allocates a unique
    /// file path inside [`Self::root_dir`].
    pub fn push_save_path(&self, path: Option<PathBuf>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.save_path_queue.push_back(path);
        }
    }

    /// Configures what [`DesktopPlatform::check_for_update`] returns.
    pub fn set_update_behavior(&self, behavior: TempUpdateBehavior) {
        if let Ok(mut guard) = self.state.lock() {
            guard.update_behavior = behavior;
        }
    }

    /// Configures what [`DesktopPlatform::shadowed_install`] returns.
    pub fn set_shadowed_install(&self, shadowed: Option<ShadowedInstall>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.shadowed_install = shadowed;
        }
    }

    /// Returns a cloned snapshot of all OS side-effect calls recorded so far.
    #[must_use]
    pub fn snapshot(&self) -> TempPlatformSnapshot {
        self.state
            .lock()
            .map(|guard| guard.snapshot.clone())
            .unwrap_or_default()
    }
}

impl DesktopPlatform for TempDesktopPlatform {
    fn pick_open_docx_files(&self, _start_dir: Option<PathBuf>) -> PlatformFuture<Vec<PathBuf>> {
        let paths = self
            .state
            .lock()
            .map(|mut guard| {
                guard.snapshot.open_docx_calls += 1;
                guard
                    .open_docx_queue
                    .pop_front()
                    .unwrap_or_else(|| guard.default_open_docx.clone())
            })
            .unwrap_or_default();
        Box::pin(std::future::ready(paths))
    }

    fn pick_compare_docx_file(
        &self,
        _start_dir: Option<PathBuf>,
    ) -> PlatformFuture<Option<PathBuf>> {
        let path = self
            .state
            .lock()
            .map(|mut guard| {
                guard.snapshot.compare_docx_calls += 1;
                guard
                    .compare_docx_queue
                    .pop_front()
                    .unwrap_or_else(|| guard.default_compare_docx.clone())
            })
            .unwrap_or_default();
        Box::pin(std::future::ready(path))
    }

    fn pick_image_file(&self, _start_dir: Option<PathBuf>) -> PlatformFuture<Option<PathBuf>> {
        let path = self
            .state
            .lock()
            .map(|mut guard| {
                guard.snapshot.insert_image_calls += 1;
                guard
                    .image_queue
                    .pop_front()
                    .unwrap_or_else(|| guard.default_image.clone())
            })
            .unwrap_or_default();
        Box::pin(std::future::ready(path))
    }

    fn prompt_save_path(
        &self,
        _dir: &Path,
        suggested_name: &str,
        _cx: &mut App,
    ) -> PlatformFuture<Option<PathBuf>> {
        let chosen = self
            .state
            .lock()
            .map(|mut guard| {
                let result = guard.save_path_queue.pop_front().unwrap_or_else(|| {
                    let seq = self.save_counter.fetch_add(1, Ordering::Relaxed) + 1;
                    let safe_name = Path::new(suggested_name)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .filter(|name| !name.is_empty())
                        .unwrap_or("saved.docx");
                    Some(self.root_dir.join(format!("out-{seq}-{safe_name}")))
                });
                guard.snapshot.save_paths.push(result.clone());
                result
            })
            .unwrap_or_default();
        Box::pin(std::future::ready(chosen))
    }

    fn open_url(&self, url: &str, _cx: &mut App) {
        if let Ok(mut guard) = self.state.lock() {
            guard.snapshot.opened_urls.push(url.to_owned());
        }
    }

    fn launch_print(&self, title: &str, pdf_bytes: &[u8]) -> Result<(), String> {
        if !pdf_bytes.starts_with(b"%PDF-") {
            return Err("print payload is not a valid PDF document".to_owned());
        }
        if let Ok(mut guard) = self.state.lock() {
            guard
                .snapshot
                .printed
                .push((title.to_owned(), pdf_bytes.len()));
        }
        Ok(())
    }

    fn check_for_update(&self, current_version: &str, platform_target: &str) -> DesktopUpdateCheck {
        let behavior = self
            .state
            .lock()
            .map(|mut guard| {
                guard
                    .snapshot
                    .update_checks
                    .push((current_version.to_owned(), platform_target.to_owned()));
                guard.update_behavior.clone()
            })
            .unwrap_or(TempUpdateBehavior::UpToDate);
        match behavior {
            TempUpdateBehavior::UpToDate => DesktopUpdateCheck::Checked {
                install_kind: InstallKind::StandaloneBinary(self.root_dir.join("f-office-test")),
                outcome: UpdateCheckOutcome::UpToDate {
                    current_version: current_version.to_owned(),
                },
            },
            TempUpdateBehavior::Available {
                install_kind,
                available,
            } => DesktopUpdateCheck::Checked {
                install_kind,
                outcome: UpdateCheckOutcome::Available(available),
            },
            TempUpdateBehavior::ManagedByPackageManager {
                manager,
                upgrade_command,
                binary,
                latest_version,
                notes,
            } => DesktopUpdateCheck::ManagedByPackageManager {
                manager,
                upgrade_command,
                binary,
                latest_version,
                notes,
            },
            TempUpdateBehavior::LiveConfig {
                install_kind,
                config,
            } => check_for_install_with_config(
                install_kind,
                current_version,
                platform_target,
                &config,
            ),
            TempUpdateBehavior::Error(message) => DesktopUpdateCheck::Error(message),
        }
    }

    fn shadowed_install(&self) -> Option<ShadowedInstall> {
        self.state
            .lock()
            .ok()
            .and_then(|guard| guard.shadowed_install.clone())
    }

    fn browse_config(&self, active_doc_path: Option<&Path>) -> BrowseConfig {
        let default_dir = if let Some(parent) = active_doc_path.and_then(Path::parent)
            && parent.starts_with(&self.root_dir)
            && parent.is_dir()
        {
            parent.to_path_buf()
        } else {
            self.root_dir.clone()
        };
        BrowseConfig {
            default_dir,
            home_dir: Some(self.root_dir.clone()),
            root_floor: Some(self.root_dir.clone()),
        }
    }

    fn read_dir(&self, dir: &Path) -> Result<Vec<LocalDirEntry>, String> {
        read_local_dir(dir)
    }
}
