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

use gpui::{Bounds, Pixels, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

use super::atomic::write_atomic;
use crate::contract::{MeasurementUnit, ThemeMode, ZoomLevel};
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
}

/// Resolves the platform config directory from environment lookup `env`.
#[must_use]
pub fn config_dir_with(target_os: &str, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    match super::DesktopOs::from_os_str(target_os) {
        super::DesktopOs::MacOs => env("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| PathBuf::from(home).join("Library/Application Support/F-Office")),
        super::DesktopOs::Windows => env("APPDATA")
            .filter(|dir| !dir.is_empty())
            .map(|dir| PathBuf::from(dir).join("F-Office")),
        super::DesktopOs::Unix => {
            if let Some(xdg) = env("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
                return Some(PathBuf::from(xdg).join("f-office"));
            }
            env("HOME")
                .filter(|home| !home.is_empty())
                .map(|home| PathBuf::from(home).join(".config/f-office"))
        }
    }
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

    use super::{
        ConfigTheme, ConfigUnit, ConfigZoom, DesktopConfig, DesktopConfigStore, MAX_RECENT_FILES,
        SavedWindowBounds, config_dir_with,
    };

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
        assert_eq!(reloaded.window_bounds.map(|b| b.width), Some(1400.0));
        assert_eq!(reloaded.recent_files.len(), 2);
        assert!(reloaded.recent_files[0].ends_with("a.docx"));
        assert!(reloaded.recent_files[1].ends_with("b.docx"));
        assert_eq!(reloaded.existing_recent_files().len(), 2);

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
}
