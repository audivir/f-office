//! Persistent desktop configuration and recent documents list.
//!
//! Stored as JSON in the platform's standard user config directory so preferences and recent
//! `.docx` paths survive application updates untouched:
//! - Linux / Unix: `$XDG_CONFIG_HOME/f-office/config.json` (fallback `~/.config/f-office/config.json`)
//! - macOS: `~/Library/Application Support/F-Office/config.json`
//! - Windows: `%APPDATA%\F-Office\config.json`

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{Bounds, Pixels, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

use super::atomic::write_atomic;
use crate::channel::Channel;
pub use crate::chrome::UpdateMode;
use crate::contract::{MeasurementUnit, ThemeMode, ZoomLevel};
use crate::dates::civil_from_days;
use crate::host::log_error;

/// Maximum number of recent `.docx` paths retained in `config.json`.
pub const MAX_RECENT_FILES: usize = 20;

/// Minimum restored window dimensions (in logical pixels) to guard against corrupt/tiny bounds.
const MIN_WINDOW_WIDTH: f32 = 400.0;
const MIN_WINDOW_HEIGHT: f32 = 300.0;

/// Current configuration schema version.
const CONFIG_VERSION: u32 = 1;

/// Serializable theme preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigTheme {
    Light,
    Dark,
    System,
}

impl From<ThemeMode> for ConfigTheme {
    fn from(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::Light,
            ThemeMode::Dark => Self::Dark,
            ThemeMode::System => Self::System,
        }
    }
}

impl From<ConfigTheme> for ThemeMode {
    fn from(theme: ConfigTheme) -> Self {
        match theme {
            ConfigTheme::Light => Self::Light,
            ConfigTheme::Dark => Self::Dark,
            ConfigTheme::System => Self::System,
        }
    }
}

/// Serializable zoom preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "percent", rename_all = "snake_case")]
pub enum ConfigZoom {
    FitWidth,
    Actual,
    Percent(u16),
}

impl From<ZoomLevel> for ConfigZoom {
    fn from(level: ZoomLevel) -> Self {
        match level {
            ZoomLevel::FitWidth => Self::FitWidth,
            ZoomLevel::Actual => Self::Actual,
            ZoomLevel::Percent(percent) => Self::Percent(percent),
        }
    }
}

impl From<ConfigZoom> for ZoomLevel {
    fn from(zoom: ConfigZoom) -> Self {
        match zoom {
            ConfigZoom::FitWidth => Self::FitWidth,
            ConfigZoom::Actual => Self::Actual,
            ConfigZoom::Percent(percent) => Self::clamped_percent(percent),
        }
    }
}

/// Serializable measurement unit preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigUnit {
    Inches,
    Centimeters,
    Millimeters,
}

impl From<MeasurementUnit> for ConfigUnit {
    fn from(unit: MeasurementUnit) -> Self {
        match unit {
            MeasurementUnit::Inches => Self::Inches,
            MeasurementUnit::Centimeters => Self::Centimeters,
            MeasurementUnit::Millimeters => Self::Millimeters,
            _ => Self::Inches,
        }
    }
}

impl From<ConfigUnit> for MeasurementUnit {
    fn from(unit: ConfigUnit) -> Self {
        match unit {
            ConfigUnit::Inches => Self::Inches,
            ConfigUnit::Centimeters => Self::Centimeters,
            ConfigUnit::Millimeters => Self::Millimeters,
        }
    }
}

/// Persisted logical window position and dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWindowBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for SavedWindowBounds {
    fn default() -> Self {
        Self {
            x: 80.0,
            y: 80.0,
            width: 1280.0,
            height: 800.0,
            maximized: false,
        }
    }
}

impl SavedWindowBounds {
    /// Captures a GPUI [`WindowBounds`] if its dimensions are finite and usable.
    #[must_use]
    pub fn from_gpui(bounds: WindowBounds) -> Option<Self> {
        let (rect, maximized) = match bounds {
            WindowBounds::Windowed(rect) => (rect, false),
            WindowBounds::Maximized(rect) => (rect, true),
            WindowBounds::Fullscreen(rect) => (rect, true),
        };
        let x: f32 = rect.origin.x.into();
        let y: f32 = rect.origin.y.into();
        let width: f32 = rect.size.width.into();
        let height: f32 = rect.size.height.into();
        let saved = Self {
            x,
            y,
            width,
            height,
            maximized,
        };
        saved.is_valid().then_some(saved)
    }

    /// Converts valid saved bounds back into a GPUI [`WindowBounds`].
    #[must_use]
    pub fn to_gpui(self) -> Option<WindowBounds> {
        if !self.is_valid() {
            return None;
        }
        let rect: Bounds<Pixels> = Bounds {
            origin: point(px(self.x), px(self.y)),
            size: size(px(self.width), px(self.height)),
        };
        Some(if self.maximized {
            WindowBounds::Maximized(rect)
        } else {
            WindowBounds::Windowed(rect)
        })
    }

    /// Returns whether every coordinate is finite and the size meets minimum readable dimensions.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= MIN_WINDOW_WIDTH
            && self.height >= MIN_WINDOW_HEIGHT
    }
}

/// Persisted desktop application settings and recent documents.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopConfig {
    pub version: u32,
    pub theme: Option<ConfigTheme>,
    pub zoom: Option<ConfigZoom>,
    pub unit: Option<ConfigUnit>,
    pub update_mode: UpdateMode,
    pub window_bounds: Option<SavedWindowBounds>,
    pub recent_files: Vec<String>,
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            theme: None,
            zoom: None,
            unit: None,
            update_mode: UpdateMode::Automatic,
            window_bounds: None,
            recent_files: Vec::new(),
        }
    }
}

impl DesktopConfig {
    /// Loads config from `path`, returning defaults cleanly if the file is missing or unreadable.
    #[must_use]
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut cfg) => {
                if cfg.window_bounds.is_some_and(|bounds| !bounds.is_valid()) {
                    cfg.window_bounds = None;
                }
                cfg.recent_files.truncate(MAX_RECENT_FILES);
                cfg
            }
            Err(err) => {
                log_error(&format!(
                    "ignoring corrupt desktop config {}: {err}",
                    path.display()
                ));
                Self::default()
            }
        }
    }

    /// Atomically writes this config as pretty JSON to `path`, creating parent directories.
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if creating the config directory or writing `config.json` fails.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let mut json =
            serde_json::to_string_pretty(self).map_err(|err| io::Error::other(err.to_string()))?;
        json.push('\n');
        write_atomic(path, json.as_bytes())
    }

    /// Inserts `path` at the front of `recent_files`, deduplicating and capping at
    /// [`MAX_RECENT_FILES`].
    pub fn record_recent(&mut self, path: &Path) {
        let normalized = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let entry = normalized.to_string_lossy().into_owned();
        if entry.is_empty() {
            return;
        }
        self.recent_files.retain(|existing| existing != &entry);
        self.recent_files.insert(0, entry);
        self.recent_files.truncate(MAX_RECENT_FILES);
    }

    /// Returns recent file paths that currently exist on disk, newest first.
    #[must_use]
    pub fn existing_recent_files(&self) -> Vec<PathBuf> {
        self.recent_files
            .iter()
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .collect()
    }

    /// Removes `path` from `recent_files` without touching the file on disk.
    pub fn remove_recent(&mut self, path: &Path) {
        let raw = path.to_string_lossy();
        let normalized = fs::canonicalize(path).ok();
        let norm_str = normalized
            .as_deref()
            .map(|canonical| canonical.to_string_lossy());
        self.recent_files.retain(|entry| {
            entry.as_str() != raw.as_ref()
                && norm_str
                    .as_deref()
                    .is_none_or(|canonical| entry.as_str() != canonical)
        });
    }

    /// Clears all entries from `recent_files` without deleting any files on disk.
    pub fn clear_recent(&mut self) {
        self.recent_files.clear();
    }
}

/// Formats `path`'s parent directory for compact display, abbreviating `home` to `~`.
#[must_use]
pub fn abbreviate_parent_dir(path: &Path, home: Option<&Path>) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    if let Some(home) = home.filter(|home| !home.as_os_str().is_empty()) {
        if parent == home {
            return "~".to_owned();
        }
        if let Ok(rel) = parent.strip_prefix(home) {
            return format!("~/{}", rel.display());
        }
    }
    parent.display().to_string()
}

/// Converts `(year, month 1..=12, day 1..=31)` to days since the Unix epoch (`1970-01-01`) with
/// Howard Hinnant's days-from-civil algorithm, the inverse of [`civil_from_days`].
const fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if month > 2 { month - 3 } else { month + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// The time that a UTC date of the form `2026-12-23T10:11:12.000Z` names, to the second, or
/// `None` for a text of another form or a time before the Unix epoch.
#[must_use]
pub fn parse_utc_time(text: &str) -> Option<SystemTime> {
    let field = |range: std::ops::Range<usize>| text.get(range)?.parse::<u32>().ok();
    let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if !separators
        .iter()
        .all(|&(at, byte)| text.as_bytes().get(at) == Some(&byte))
    {
        return None;
    }
    let (year, month, day) = (field(0..4)?, field(5..7)?, field(8..10)?);
    let (hour, minute, second) = (field(11..13)?, field(14..16)?, field(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let days = days_from_civil(i64::from(year), month, day);
    let seconds = days * 86_400 + i64::from(hour * 3_600 + minute * 60 + second.min(59));
    u64::try_from(seconds)
        .ok()
        .map(|seconds| UNIX_EPOCH + std::time::Duration::from_secs(seconds))
}

/// Short English month names for absolute date labels (`1..=12`).
const MONTH_ABBR: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Formats a file's last-modified [`SystemTime`] relative to `now` in a compact human-friendly
/// label (`"Just now"`, `"5m ago"`, `"3h ago"`, `"Yesterday"`, `"4d ago"`, `"Dec 18"`, or
/// `"Dec 18, 2025"`). Pure `std::time`, zero external dependencies.
#[must_use]
pub fn format_modified_time(modified: SystemTime, now: SystemTime) -> String {
    let elapsed_secs = now
        .duration_since(modified)
        .map_or(0, |duration| duration.as_secs());
    if elapsed_secs < 60 {
        return "Just now".to_owned();
    }
    if elapsed_secs < 3_600 {
        return format!("{}m ago", elapsed_secs / 60);
    }
    if elapsed_secs < 86_400 {
        return format!("{}h ago", elapsed_secs / 3_600);
    }
    if elapsed_secs < 172_800 {
        return "Yesterday".to_owned();
    }
    if elapsed_secs < 7 * 86_400 {
        return format!("{}d ago", elapsed_secs / 86_400);
    }
    let days_of = |t: SystemTime| -> i64 {
        match t.duration_since(UNIX_EPOCH) {
            Ok(d) => (d.as_secs() / 86_400) as i64,
            Err(e) => -(e.duration().as_secs().div_ceil(86_400) as i64),
        }
    };
    let (year, month, day) = civil_from_days(days_of(modified));
    let (now_year, _, _) = civil_from_days(days_of(now));
    let month_name = MONTH_ABBR
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("Jan");
    if year == now_year {
        format!("{month_name} {day}")
    } else {
        format!("{month_name} {day}, {year}")
    }
}

/// Resolves the platform config directory for `channel` from environment lookup `env`.
#[must_use]
pub fn config_dir_for_channel(
    channel: Channel,
    target_os: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    let meta = channel.meta();
    match super::DesktopOs::from_os_str(target_os) {
        super::DesktopOs::MacOs => env("HOME").filter(|home| !home.is_empty()).map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(meta.config_dir_macos)
        }),
        super::DesktopOs::Windows => env("APPDATA")
            .filter(|dir| !dir.is_empty())
            .map(|dir| PathBuf::from(dir).join(meta.config_dir_windows)),
        super::DesktopOs::Unix => {
            if let Some(xdg) = env("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
                return Some(PathBuf::from(xdg).join(meta.config_dir_unix));
            }
            env("HOME").filter(|home| !home.is_empty()).map(|home| {
                PathBuf::from(home)
                    .join(".config")
                    .join(meta.config_dir_unix)
            })
        }
    }
}

/// Resolves the platform config directory for [`Channel::CURRENT`] from environment lookup `env`.
#[must_use]
pub fn config_dir_with(target_os: &str, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    config_dir_for_channel(Channel::CURRENT, target_os, env)
}

/// Default path to `config.json` on the current platform.
#[must_use]
pub fn default_config_path() -> Option<PathBuf> {
    config_dir_with(std::env::consts::OS, |key| std::env::var(key).ok())
        .map(|dir| dir.join("config.json"))
}

/// Shared, thread-safe handle to the desktop app's persisted configuration.
#[derive(Clone, Debug)]
pub struct DesktopConfigStore {
    path: Option<PathBuf>,
    state: Arc<Mutex<DesktopConfig>>,
}

impl DesktopConfigStore {
    /// Opens the platform default config store, loading any saved preferences from disk.
    #[must_use]
    pub fn open_default() -> Self {
        let path = default_config_path();
        let config = path
            .as_deref()
            .map_or_else(DesktopConfig::default, DesktopConfig::load_from);
        Self {
            path,
            state: Arc::new(Mutex::new(config)),
        }
    }

    /// Opens a config store backed by a specific `path` (for tests or isolated sessions).
    #[must_use]
    pub fn open_at(path: PathBuf) -> Self {
        let config = DesktopConfig::load_from(&path);
        Self {
            path: Some(path),
            state: Arc::new(Mutex::new(config)),
        }
    }

    /// Creates an in-memory-only store that never touches disk (used in tests/headless mode).
    #[must_use]
    pub fn ephemeral() -> Self {
        Self {
            path: None,
            state: Arc::new(Mutex::new(DesktopConfig::default())),
        }
    }

    /// Returns a snapshot of the current configuration.
    #[must_use]
    pub fn snapshot(&self) -> DesktopConfig {
        self.state
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Applies `update` to the config and atomically saves it to disk if anything changed.
    pub fn update(&self, update: impl FnOnce(&mut DesktopConfig)) {
        let to_save = {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            let before = guard.clone();
            update(&mut guard);
            if *guard == before {
                return;
            }
            guard.clone()
        };
        if let Some(path) = &self.path
            && let Err(err) = to_save.save_to(path)
        {
            log_error(&format!(
                "cannot save desktop config {}: {err}",
                path.display()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, UNIX_EPOCH};

    use super::{
        ConfigTheme, ConfigUnit, ConfigZoom, DesktopConfig, DesktopConfigStore, MAX_RECENT_FILES,
        SavedWindowBounds, UpdateMode, abbreviate_parent_dir, config_dir_for_channel,
        config_dir_with, format_modified_time, parse_utc_time,
    };
    use crate::channel::Channel;

    static TEST_DIRS: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEST_DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "f-office-config-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn resolves_standard_os_config_directories() {
        fn lookup<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
            move |key: &str| {
                vars.iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| (*v).to_owned())
            }
        }

        assert_eq!(
            config_dir_with(
                "linux",
                lookup(&[("XDG_CONFIG_HOME", "/home/u/.xdg"), ("HOME", "/home/u")])
            ),
            Some(PathBuf::from("/home/u/.xdg/f-office"))
        );
        assert_eq!(
            config_dir_with("linux", lookup(&[("HOME", "/home/u")])),
            Some(PathBuf::from("/home/u/.config/f-office"))
        );
        assert_eq!(
            config_dir_with("macos", lookup(&[("HOME", "/Users/u")])),
            Some(PathBuf::from(
                "/Users/u/Library/Application Support/F-Office"
            ))
        );
        assert_eq!(
            config_dir_with(
                "windows",
                lookup(&[("APPDATA", r"C:\Users\u\AppData\Roaming")])
            ),
            Some(PathBuf::from(r"C:\Users\u\AppData\Roaming").join("F-Office"))
        );

        // Preview channel config directories are completely isolated from Stable on every OS.
        assert_eq!(
            config_dir_for_channel(
                Channel::Preview,
                "linux",
                lookup(&[("XDG_CONFIG_HOME", "/home/u/.xdg"), ("HOME", "/home/u")])
            ),
            Some(PathBuf::from("/home/u/.xdg/f-office-preview"))
        );
        assert_eq!(
            config_dir_for_channel(Channel::Preview, "linux", lookup(&[("HOME", "/home/u")])),
            Some(PathBuf::from("/home/u/.config/f-office-preview"))
        );
        assert_eq!(
            config_dir_for_channel(Channel::Preview, "macos", lookup(&[("HOME", "/Users/u")])),
            Some(PathBuf::from(
                "/Users/u/Library/Application Support/F-Office Preview"
            ))
        );
        assert_eq!(
            config_dir_for_channel(
                Channel::Preview,
                "windows",
                lookup(&[("APPDATA", r"C:\Users\u\AppData\Roaming")])
            ),
            Some(PathBuf::from(r"C:\Users\u\AppData\Roaming").join("F-Office Preview"))
        );
    }

    #[test]
    fn config_round_trips_settings_bounds_and_recent_files_atomically() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join("config.json");
        let doc_a = dir.join("a.docx");
        let doc_b = dir.join("b.docx");
        fs::write(&doc_a, b"a").expect("write a");
        fs::write(&doc_b, b"b").expect("write b");

        let store = DesktopConfigStore::open_at(path.clone());
        store.update(|cfg| {
            cfg.theme = Some(ConfigTheme::Dark);
            cfg.zoom = Some(ConfigZoom::Percent(125));
            cfg.unit = Some(ConfigUnit::Centimeters);
            cfg.update_mode = UpdateMode::NotifyOnly;
            cfg.window_bounds = Some(SavedWindowBounds {
                x: 120.0,
                y: 90.0,
                width: 1400.0,
                height: 900.0,
                maximized: false,
            });
            cfg.record_recent(&doc_a);
            cfg.record_recent(&doc_b);
            cfg.record_recent(&doc_a); // moves doc_a to front without duplicating
        });

        let reloaded = DesktopConfig::load_from(&path);
        assert_eq!(reloaded.theme, Some(ConfigTheme::Dark));
        assert_eq!(reloaded.zoom, Some(ConfigZoom::Percent(125)));
        assert_eq!(reloaded.unit, Some(ConfigUnit::Centimeters));
        assert_eq!(reloaded.update_mode, UpdateMode::NotifyOnly);
        assert_eq!(reloaded.window_bounds.map(|b| b.width), Some(1400.0));
        assert_eq!(reloaded.recent_files.len(), 2);
        assert!(reloaded.recent_files[0].ends_with("a.docx"));
        assert!(reloaded.recent_files[1].ends_with("b.docx"));
        assert_eq!(reloaded.existing_recent_files().len(), 2);

        // Verify all 3 UpdateMode variants serialize & reload cleanly.
        for mode in [
            UpdateMode::Automatic,
            UpdateMode::NotifyOnly,
            UpdateMode::Off,
        ] {
            store.update(|cfg| cfg.update_mode = mode);
            assert_eq!(DesktopConfig::load_from(&path).update_mode, mode);
        }

        // Legacy config JSON without `update_mode` defaults cleanly to Automatic.
        fs::write(&path, r#"{"version": 1, "theme": "dark"}"#).expect("write legacy");
        assert_eq!(
            DesktopConfig::load_from(&path).update_mode,
            UpdateMode::Automatic
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_files_capped_and_corrupt_or_future_config_handled_cleanly() {
        let dir = temp_dir("cap");
        let path = dir.join("config.json");

        let mut cfg = DesktopConfig::default();
        for i in 0..(MAX_RECENT_FILES + 5) {
            cfg.record_recent(Path::new(&format!("/tmp/doc-{i}.docx")));
        }
        assert_eq!(cfg.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(
            cfg.recent_files[0],
            format!("/tmp/doc-{}.docx", MAX_RECENT_FILES + 4)
        );

        // Corrupt JSON falls back cleanly to defaults.
        fs::write(&path, "{not valid json").expect("write corrupt");
        assert_eq!(DesktopConfig::load_from(&path), DesktopConfig::default());

        // Unknown future fields and invalid tiny bounds are handled gracefully.
        fs::write(
            &path,
            r#"{"version": 99, "future_feature": true, "theme": "light", "window_bounds": {"x": 0, "y": 0, "width": 10, "height": 10, "maximized": false}}"#,
        )
        .expect("write future json");
        let loaded = DesktopConfig::load_from(&path);
        assert_eq!(loaded.theme, Some(ConfigTheme::Light));
        assert_eq!(loaded.window_bounds, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_and_clear_recent_preserve_files_on_disk() {
        let dir = temp_dir("remove-recent");
        let doc_a = dir.join("alpha.docx");
        let doc_b = dir.join("beta.docx");
        fs::write(&doc_a, b"alpha").expect("write alpha");
        fs::write(&doc_b, b"beta").expect("write beta");

        let mut cfg = DesktopConfig::default();
        cfg.record_recent(&doc_a);
        cfg.record_recent(&doc_b);
        assert_eq!(cfg.recent_files.len(), 2);

        cfg.remove_recent(&doc_a);
        assert_eq!(cfg.recent_files.len(), 1);
        assert!(cfg.recent_files[0].ends_with("beta.docx"));
        assert!(
            doc_a.is_file(),
            "removing recent entry must never delete the file on disk"
        );

        cfg.clear_recent();
        assert!(cfg.recent_files.is_empty());
        assert!(
            doc_a.is_file() && doc_b.is_file(),
            "clearing recent list must preserve disk files"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn abbreviate_parent_dir_uses_tilde_for_home_and_subpaths() {
        let home = Path::new("/home/alice");
        assert_eq!(
            abbreviate_parent_dir(Path::new("/home/alice/notes.docx"), Some(home)),
            "~"
        );
        assert_eq!(
            abbreviate_parent_dir(Path::new("/home/alice/Documents/2026/q4.docx"), Some(home)),
            "~/Documents/2026"
        );
        assert_eq!(
            abbreviate_parent_dir(Path::new("/var/tmp/report.docx"), Some(home)),
            "/var/tmp"
        );
        assert_eq!(
            abbreviate_parent_dir(Path::new("/home/alice/Documents/q4.docx"), None),
            "/home/alice/Documents"
        );
    }

    #[test]
    fn a_utc_date_of_the_site_reads_to_the_second() {
        // 2026-12-21T12:00:00Z = 20808 days + 43200s since 1970-01-01T00:00:00Z.
        let noon = UNIX_EPOCH + Duration::from_secs(20_808 * 86_400 + 43_200);
        assert_eq!(parse_utc_time("2026-12-21T12:00:00.000Z"), Some(noon));
        assert_eq!(parse_utc_time("2026-12-21T12:00:00Z"), Some(noon));
        assert_eq!(
            parse_utc_time("2024-02-29T23:59:30.5Z"),
            Some(UNIX_EPOCH + Duration::from_secs(19_782 * 86_400 + 86_370))
        );
        assert_eq!(parse_utc_time("1970-01-01T00:00:00Z"), Some(UNIX_EPOCH));
        for wrong in [
            "",
            "2026-12-21",
            "2026/12/21T12:00:00Z",
            "2026-13-01T00:00:00Z",
        ] {
            assert_eq!(parse_utc_time(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn format_modified_time_produces_human_friendly_labels() {
        // 2026-12-21T12:00:00Z = 20808 days + 43200s since 1970-01-01T00:00:00Z.
        let now = UNIX_EPOCH + Duration::from_secs(20_808 * 86_400 + 43_200);
        assert_eq!(format_modified_time(now, now), "Just now");
        assert_eq!(
            format_modified_time(now - Duration::from_secs(30), now),
            "Just now"
        );
        assert_eq!(
            format_modified_time(now + Duration::from_secs(120), now),
            "Just now"
        );
        assert_eq!(
            format_modified_time(now - Duration::from_secs(5 * 60), now),
            "5m ago"
        );
        assert_eq!(
            format_modified_time(now - Duration::from_secs(3 * 3_600), now),
            "3h ago"
        );
        assert_eq!(
            format_modified_time(now - Duration::from_secs(30 * 3_600), now),
            "Yesterday"
        );
        assert_eq!(
            format_modified_time(now - Duration::from_secs(4 * 86_400), now),
            "4d ago"
        );
        // Same calendar year, >7 days ago -> "Dec 1" (20 days before Dec 21).
        assert_eq!(
            format_modified_time(now - Duration::from_secs(20 * 86_400), now),
            "Dec 1"
        );
        // Earlier calendar year -> includes 4-digit year (400 days before 2026-12-21 = 2025-11-16).
        assert_eq!(
            format_modified_time(now - Duration::from_secs(400 * 86_400), now),
            "Nov 16, 2025"
        );
    }
}
