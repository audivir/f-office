//! Build-time desktop release channel (`stable` | `preview`).
//!
//! Every channel-specific value in the desktop binary — app name, macOS bundle ID, isolated
//! config/socket directories, Linux package/desktop ID, and Ed25519 update feed URL — derives
//! strictly from the single `F_OFFICE_CHANNEL` constant validated at build time in `build.rs`
//! against `editor/packaging/channels.toml`. Channel identity is never inferred from a bundle ID
//! or executable path at runtime.

/// Compiled-in desktop release channel (`F_OFFICE_CHANNEL`, defaulting to `stable`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    Stable,
    Preview,
}

/// Canonical metadata for one desktop release channel (generated from `packaging/channels.toml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelMeta {
    pub id: &'static str,
    pub app_name: &'static str,
    pub bundle_id: &'static str,
    pub macos_app_bundle: &'static str,
    pub macos_icon_stem: &'static str,
    pub macos_ls_handler_rank: &'static str,
    pub macos_executable: &'static str,
    pub macos_cli_executable: &'static str,
    pub linux_package: &'static str,
    pub linux_desktop_bin: &'static str,
    pub linux_cli_bin: &'static str,
    pub linux_desktop_id: &'static str,
    pub linux_apt_sources: &'static str,
    pub linux_rpm_repo: &'static str,
    pub windows_executable: &'static str,
    pub windows_cli_executable: &'static str,
    pub config_dir_macos: &'static str,
    pub config_dir_windows: &'static str,
    pub config_dir_unix: &'static str,
    pub socket_dir_macos: &'static str,
    pub socket_dir_unix: &'static str,
    pub socket_dir_temp_prefix: &'static str,
    pub update_manifest_url: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/channel_meta.rs"));

impl Channel {
    /// The release channel compiled into this binary.
    pub const CURRENT: Self = CURRENT_CHANNEL;

    /// Canonical lowercase channel identifier (`"stable"` or `"preview"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.meta().id
    }

    /// Parses a canonical channel identifier (`"stable"` or `"preview"`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        [Self::Stable, Self::Preview]
            .into_iter()
            .find(|channel| channel.as_str() == trimmed)
    }

    /// Whether this channel is the `preview` release channel.
    #[must_use]
    pub const fn is_preview(self) -> bool {
        matches!(self, Self::Preview)
    }

    /// Returns the full generated metadata record for this channel.
    #[must_use]
    pub const fn meta(self) -> &'static ChannelMeta {
        match self {
            Self::Stable => &STABLE_META,
            Self::Preview => &PREVIEW_META,
        }
    }

    /// User-visible application name (`"F-Office"` or `"F-Office Preview"`).
    #[must_use]
    pub const fn app_name(self) -> &'static str {
        self.meta().app_name
    }

    /// macOS bundle identifier (`"org.foffice.FOffice"` or `"org.foffice.FOffice.preview"`).
    #[must_use]
    pub const fn bundle_id(self) -> &'static str {
        self.meta().bundle_id
    }

    /// Default HTTPS Ed25519-signed release manifest URL for this channel.
    #[must_use]
    pub const fn update_manifest_url(self) -> &'static str {
        self.meta().update_manifest_url
    }

    /// Linux freedesktop application ID / `StartupWMClass` / GPUI `app_id`.
    #[must_use]
    pub const fn linux_desktop_id(self) -> &'static str {
        self.meta().linux_desktop_id
    }

    /// Linux APT upgrade command displayed to package-manager-managed users.
    #[must_use]
    pub const fn apt_upgrade_command(self) -> &'static str {
        match self {
            Self::Stable => "sudo apt update && sudo apt upgrade f-office",
            Self::Preview => "sudo apt update && sudo apt upgrade f-office-preview",
        }
    }

    /// Linux DNF upgrade command displayed to package-manager-managed users.
    #[must_use]
    pub const fn dnf_upgrade_command(self) -> &'static str {
        match self {
            Self::Stable => "sudo dnf upgrade f-office",
            Self::Preview => "sudo dnf upgrade f-office-preview",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{APP_VERSION, Channel};

    #[test]
    fn stable_and_preview_metadata_are_complete_and_strictly_isolated() {
        let stable = Channel::Stable.meta();
        let preview = Channel::Preview.meta();

        assert_eq!(stable.id, "stable");
        assert_eq!(preview.id, "preview");
        assert_eq!(stable.app_name, "F-Office");
        assert_eq!(preview.app_name, "F-Office Preview");
        assert_eq!(stable.bundle_id, "org.foffice.FOffice");
        assert_eq!(preview.bundle_id, "org.foffice.FOffice.preview");
        assert_eq!(stable.macos_app_bundle, "F-Office.app");
        assert_eq!(preview.macos_app_bundle, "F-Office Preview.app");
        assert_eq!(stable.macos_ls_handler_rank, "Owner");
        assert_eq!(preview.macos_ls_handler_rank, "Alternate");
        assert_eq!(stable.macos_icon_stem, "F-Office");
        assert_eq!(preview.macos_icon_stem, "F-Office-Preview");
        assert_eq!(
            stable.update_manifest_url,
            "https://f-office.org/downloads/releases.json"
        );
        assert_eq!(
            preview.update_manifest_url,
            "https://f-office.org/downloads/preview/releases.json"
        );

        // Zero collision across config dirs, socket dirs, Linux package/binary/desktop/repo paths.
        assert_ne!(stable.config_dir_macos, preview.config_dir_macos);
        assert_ne!(stable.config_dir_windows, preview.config_dir_windows);
        assert_ne!(stable.config_dir_unix, preview.config_dir_unix);
        assert_ne!(stable.socket_dir_macos, preview.socket_dir_macos);
        assert_ne!(stable.socket_dir_unix, preview.socket_dir_unix);
        assert_ne!(
            stable.socket_dir_temp_prefix,
            preview.socket_dir_temp_prefix
        );
        assert_ne!(stable.linux_package, preview.linux_package);
        assert_ne!(stable.linux_desktop_bin, preview.linux_desktop_bin);
        assert_ne!(stable.linux_cli_bin, preview.linux_cli_bin);
        assert_ne!(stable.linux_desktop_id, preview.linux_desktop_id);
        assert_ne!(stable.linux_apt_sources, preview.linux_apt_sources);
        assert_ne!(stable.linux_rpm_repo, preview.linux_rpm_repo);
        assert_ne!(stable.windows_executable, preview.windows_executable);
        assert_ne!(
            stable.windows_cli_executable,
            preview.windows_cli_executable
        );

        assert_eq!(Channel::parse("stable"), Some(Channel::Stable));
        assert_eq!(Channel::parse("preview"), Some(Channel::Preview));
        assert_eq!(Channel::parse("staging"), None);
        assert_eq!(Channel::parse("nightly"), None);
        assert!(!APP_VERSION.is_empty());
    }
}
