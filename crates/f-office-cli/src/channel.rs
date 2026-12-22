//! Build-time desktop release channel (`stable` | `preview`) for `foffice`.
//!
//! Validated at compile time in `crates/f-office-cli/build.rs` from `F_OFFICE_CHANNEL` (default
//! `stable`) so companion desktop launching and `agent.sock` notifications stay strictly isolated
//! between Stable and Preview installs.

/// Compiled-in release channel (`F_OFFICE_CHANNEL`, defaulting to `stable`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    Stable,
    Preview,
}

impl Channel {
    /// The release channel compiled into this `foffice` binary.
    pub(crate) const CURRENT: Self = match env!("F_OFFICE_CHANNEL").as_bytes() {
        b"preview" => Self::Preview,
        _ => Self::Stable,
    };

    /// Companion desktop GUI executable filename for `PATH` / sibling lookup.
    #[must_use]
    pub(crate) const fn desktop_binary_name(self) -> &'static str {
        #[cfg(windows)]
        {
            match self {
                Self::Stable => "f-office-desktop.exe",
                Self::Preview => "f-office-preview-desktop.exe",
            }
        }
        #[cfg(not(windows))]
        {
            match self {
                Self::Stable => "f-office-desktop",
                Self::Preview => "f-office-preview-desktop",
            }
        }
    }

    /// Standard macOS bundle executable filename inside `Contents/MacOS/`.
    #[cfg_attr(not(unix), allow(dead_code))]
    #[must_use]
    pub(crate) const fn macos_bundle_binary_name(self) -> &'static str {
        let _ = self;
        "f-office-desktop"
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

    /// Directory name under `~/Library/Application Support/` holding `agent.sock` on macOS.
    #[cfg(unix)]
    #[must_use]
    pub(crate) const fn socket_dir_macos(self) -> &'static str {
        match self {
            Self::Stable => "F-Office",
            Self::Preview => "F-Office Preview",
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
