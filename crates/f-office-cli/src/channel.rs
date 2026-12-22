//! Build-time desktop release channel (`stable` | `staging`) for `foffice`.
//!
//! Validated at compile time in `crates/f-office-cli/build.rs` from `F_OFFICE_CHANNEL` (default
//! `stable`) so companion desktop launching and `agent.sock` notifications stay strictly isolated
//! between Stable and Staging installs.

/// Compiled-in release channel (`F_OFFICE_CHANNEL`, defaulting to `stable`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    Stable,
    Staging,
}

impl Channel {
    /// The release channel compiled into this `foffice` binary.
    pub(crate) const CURRENT: Self = match env!("F_OFFICE_CHANNEL").as_bytes() {
        b"staging" => Self::Staging,
        _ => Self::Stable,
    };

    /// Companion desktop GUI executable filename for `PATH` / sibling lookup.
    #[must_use]
    pub(crate) const fn desktop_binary_name(self) -> &'static str {
        #[cfg(windows)]
        {
            match self {
                Self::Stable => "f-office-desktop.exe",
                Self::Staging => "f-office-staging-desktop.exe",
            }
        }
        #[cfg(not(windows))]
        {
            match self {
                Self::Stable => "f-office-desktop",
                Self::Staging => "f-office-staging-desktop",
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
            Self::Staging => "/usr/libexec/f-office-staging-desktop",
        }
    }

    /// Standard macOS system `.app` bundle path for the companion GUI executable.
    #[must_use]
    pub(crate) const fn macos_system_app_path(self) -> &'static str {
        match self {
            Self::Stable => "/Applications/F-Office.app/Contents/MacOS/f-office-desktop",
            Self::Staging => "/Applications/F-Office Staging.app/Contents/MacOS/f-office-desktop",
        }
    }

    /// Relative path under `$HOME` for a per-user macOS `.app` bundle install.
    #[must_use]
    pub(crate) const fn macos_user_app_rel(self) -> &'static str {
        match self {
            Self::Stable => "Applications/F-Office.app/Contents/MacOS/f-office-desktop",
            Self::Staging => "Applications/F-Office Staging.app/Contents/MacOS/f-office-desktop",
        }
    }

    /// Directory name under `~/Library/Application Support/` holding `agent.sock` on macOS.
    #[cfg(unix)]
    #[must_use]
    pub(crate) const fn socket_dir_macos(self) -> &'static str {
        match self {
            Self::Stable => "F-Office",
            Self::Staging => "F-Office Staging",
        }
    }

    /// Directory name under `$XDG_RUNTIME_DIR/` holding `agent.sock` on Linux/Unix.
    #[cfg(unix)]
    #[must_use]
    pub(crate) const fn socket_dir_unix(self) -> &'static str {
        match self {
            Self::Stable => "f-office",
            Self::Staging => "f-office-staging",
        }
    }

    /// Temp-directory prefix holding `agent.sock` when neither `HOME` nor `XDG_RUNTIME_DIR` is set.
    #[cfg(unix)]
    #[must_use]
    pub(crate) const fn socket_dir_temp_prefix(self) -> &'static str {
        match self {
            Self::Stable => "f-office-uid-",
            Self::Staging => "f-office-staging-uid-",
        }
    }
}
