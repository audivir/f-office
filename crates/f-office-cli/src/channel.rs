//! Build-time desktop release channel (`stable` | `preview`) for `foffice`.
//!
//! Validated at compile time in `crates/f-office-cli/build.rs` from `F_OFFICE_CHANNEL` (default
//! `stable`) so companion desktop launching and `agent.sock` notifications stay strictly isolated
//! between Stable and Preview installs.

/// Compiled-in version string (`F_OFFICE_BUILD_VERSION`, defaulting to `CARGO_PKG_VERSION`).
pub(crate) const BUILD_VERSION: &str = env!("F_OFFICE_BUILD_VERSION");

/// Compiled-in release channel (`F_OFFICE_CHANNEL`, defaulting to `stable`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    Stable,
    Preview,
}

impl Channel {
    /// All known desktop release channels.
    pub(crate) const ALL: [Self; 2] = [Self::Stable, Self::Preview];

    /// The release channel compiled into this `foffice` binary.
    pub(crate) const CURRENT: Self = match env!("F_OFFICE_CHANNEL").as_bytes() {
        b"preview" => Self::Preview,
        _ => Self::Stable,
    };

    /// Canonical lowercase channel identifier (`"stable"` or `"preview"`).
    #[must_use]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Preview => "preview",
        }
    }

    /// Human-readable companion desktop application name for this channel.
    #[must_use]
    pub(crate) const fn app_name(self) -> &'static str {
        match self {
            Self::Stable => "F-Office",
            Self::Preview => "F-Office Preview",
        }
    }

    /// Companion desktop GUI executable filename for a specific platform suffix.
    #[must_use]
    pub(crate) const fn desktop_binary_filename(self, windows: bool) -> &'static str {
        match (self, windows) {
            (Self::Stable, false) => "f-office-desktop",
            (Self::Preview, false) => "f-office-preview-desktop",
            (Self::Stable, true) => "f-office-desktop.exe",
            (Self::Preview, true) => "f-office-preview-desktop.exe",
        }
    }

    /// All companion desktop GUI executable filenames across channels and platforms.
    pub(crate) const ALL_DESKTOP_BINARY_NAMES: [&'static str; 4] = [
        Self::Stable.desktop_binary_filename(false),
        Self::Preview.desktop_binary_filename(false),
        Self::Stable.desktop_binary_filename(true),
        Self::Preview.desktop_binary_filename(true),
    ];

    /// Companion desktop GUI executable filename for `PATH` / sibling lookup.
    #[must_use]
    pub(crate) const fn desktop_binary_name(self) -> &'static str {
        self.desktop_binary_filename(cfg!(windows))
    }

    /// Standard macOS bundle executable filename inside `Contents/MacOS/`.
    #[cfg_attr(not(unix), allow(dead_code))]
    #[must_use]
    pub(crate) const fn macos_bundle_binary_name(self) -> &'static str {
        let _ = self;
        "f-office-desktop"
    }

    /// Standard Linux package install path for the companion CLI executable.
    #[must_use]
    pub(crate) const fn linux_cli_path(self) -> &'static str {
        match self {
            Self::Stable => "/usr/bin/foffice",
            Self::Preview => "/usr/bin/foffice-preview",
        }
    }

    /// Standard Linux package install path for the companion GUI executable.
    #[must_use]
    pub(crate) const fn linux_libexec_path(self) -> &'static str {
        match self {
            Self::Stable => "/usr/libexec/f-office-desktop",
            Self::Preview => "/usr/libexec/f-office-preview-desktop",
        }
    }

    /// Standard macOS system `.app` bundle path for the companion GUI executable.
    #[must_use]
    pub(crate) const fn macos_system_app_path(self) -> &'static str {
        match self {
            Self::Stable => "/Applications/F-Office.app/Contents/MacOS/f-office-desktop",
            Self::Preview => "/Applications/F-Office Preview.app/Contents/MacOS/f-office-desktop",
        }
    }

    /// Relative path under `$HOME` for a per-user macOS `.app` bundle install.
    #[must_use]
    pub(crate) const fn macos_user_app_rel(self) -> &'static str {
        match self {
            Self::Stable => "Applications/F-Office.app/Contents/MacOS/f-office-desktop",
            Self::Preview => "Applications/F-Office Preview.app/Contents/MacOS/f-office-desktop",
        }
    }

    /// Directory name under `$XDG_RUNTIME_DIR/` holding `agent.sock` on Linux/Unix.
    #[cfg(unix)]
    #[must_use]
    pub(crate) const fn socket_dir_unix(self) -> &'static str {
        match self {
            Self::Stable => "f-office",
            Self::Preview => "f-office-preview",
        }
    }

    /// Temp-directory prefix holding `agent.sock` when neither `HOME` nor `XDG_RUNTIME_DIR` is set.
    #[cfg(unix)]
    #[must_use]
    pub(crate) const fn socket_dir_temp_prefix(self) -> &'static str {
        match self {
            Self::Stable => "f-office-uid-",
            Self::Preview => "f-office-preview-uid-",
        }
    }
}
