//! Install-origin detection for `foffice` self-updates.
//!
//! Package-manager installations (Homebrew, Cargo, Mise, Nix, Scoop, Winget) and read-only
//! directories are never overwritten in place.

use std::path::Path;

use crate::channel::Channel;
use crate::paths::Folders;

/// How the running `foffice` executable was installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstallOrigin {
    /// Direct standalone binary (such as `install.sh` or `install.ps1`) in a writable folder.
    Standalone,
    /// Bundled inside or alongside an F-Office desktop installation (macOS `.app` bundle,
    /// sibling `f-office-desktop`, Linux `.deb`/`.rpm` desktop install, or Preview build).
    DesktopBundle,
    /// Managed by Homebrew (`Cellar`).
    Homebrew,
    /// Managed by Cargo (`~/.cargo/bin` or `CARGO_HOME/bin`).
    Cargo,
    /// Managed by mise (`.../installs/foffice/...`).
    Mise,
    /// Managed by Nix (`/nix/store/...`).
    Nix,
    /// Managed by Scoop (`.../scoop/apps/...` or `.../scoop/shims/...`).
    Scoop,
    /// Managed by Winget (`.../Microsoft/WinGet/...`).
    Winget,
    /// Installed in a directory that the current user cannot write to.
    ReadOnly,
}

impl InstallOrigin {
    /// Whether this installation can be safely self-updated in place.
    #[must_use]
    pub(crate) const fn is_standalone(self) -> bool {
        matches!(self, Self::Standalone)
    }

    /// Short human-readable manager name for error messages.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::DesktopBundle => Channel::CURRENT.app_name(),
            Self::Homebrew => "Homebrew",
            Self::Cargo => "Cargo",
            Self::Mise => "mise",
            Self::Nix => "Nix",
            Self::Scoop => "Scoop",
            Self::Winget => "Winget",
            Self::ReadOnly => "a read-only folder",
        }
    }

    /// Upgrade command or guidance for non-standalone installations.
    #[must_use]
    pub(crate) const fn upgrade_hint(self) -> Option<&'static str> {
        match self {
            Self::Standalone => None,
            Self::DesktopBundle => match Channel::CURRENT {
                Channel::Stable => Some("update through F-Office > Check for Updates"),
                Channel::Preview => Some("update through F-Office Preview > Check for Updates"),
            },
            Self::Homebrew => Some("brew upgrade foffice"),
            Self::Cargo => Some("cargo install f-office-cli --force"),
            Self::Mise => Some("mise upgrade foffice"),
            Self::Nix => {
                Some("update foffice through your Nix configuration or `nix profile upgrade`")
            }
            Self::Scoop => Some("scoop update foffice"),
            Self::Winget => Some("winget upgrade foffice"),
            Self::ReadOnly => {
                Some("update foffice with the package manager or permissions used to install it")
            }
        }
    }
}

/// Detects the install origin of `exe_path`, checking package-manager paths first and parent
/// directory writability second.
#[must_use]
pub(crate) fn detect(exe_path: &Path) -> InstallOrigin {
    let origin = detect_package_manager(exe_path);
    if !origin.is_standalone() {
        return origin;
    }
    let Some(parent) = exe_path.parent() else {
        return InstallOrigin::ReadOnly;
    };
    if is_dir_writable(parent) {
        InstallOrigin::Standalone
    } else {
        InstallOrigin::ReadOnly
    }
}

/// Pure path-based package-manager and desktop-bundle detection (performs no disk writes).
#[must_use]
pub(crate) fn detect_package_manager(exe_path: &Path) -> InstallOrigin {
    // Non-stable (Preview) builds ship exclusively as desktop installs and must never
    // self-replace with a stable standalone CLI release.
    if Channel::CURRENT != Channel::Stable {
        return InstallOrigin::DesktopBundle;
    }
    let folders = Folders::of_process();
    let env_cargo = folders.variable("CARGO_HOME").map(|home| home.join("bin"));
    let env_mise = folders.variable("MISE_INSTALLS_DIR");
    if let Some(origin) = classify_path(exe_path, env_cargo.as_deref(), env_mise.as_deref()) {
        return origin;
    }
    if has_desktop_companion(exe_path) {
        return InstallOrigin::DesktopBundle;
    }
    if let Ok(canonical) = exe_path.canonicalize()
        && canonical != exe_path
    {
        if let Some(origin) = classify_path(&canonical, env_cargo.as_deref(), env_mise.as_deref()) {
            return origin;
        }
        if has_desktop_companion(&canonical) {
            return InstallOrigin::DesktopBundle;
        }
    }
    InstallOrigin::Standalone
}

/// Tests whether `dir` allows creating a file right now.
#[must_use]
pub(crate) fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(
        ".foffice-write-probe-{}-{}",
        std::process::id(),
        super::swap::unique_tag()
    ));
    // The probe file closes at the end of the statement, before it is removed.
    let writable = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&probe)
        .is_ok();
    if writable {
        let _ = std::fs::remove_file(&probe);
    }
    writable
}

pub(crate) fn classify_path(
    path: &Path,
    cargo_bin: Option<&Path>,
    mise_installs: Option<&Path>,
) -> Option<InstallOrigin> {
    let parts = normalized_components(path);
    if is_macos_app_bundle(&parts) {
        return Some(InstallOrigin::DesktopBundle);
    }
    if is_nix(&parts) {
        return Some(InstallOrigin::Nix);
    }
    if is_homebrew(&parts) {
        return Some(InstallOrigin::Homebrew);
    }
    if is_mise(path, &parts, mise_installs) {
        return Some(InstallOrigin::Mise);
    }
    if is_cargo(path, &parts, cargo_bin) {
        return Some(InstallOrigin::Cargo);
    }
    if is_scoop(&parts) {
        return Some(InstallOrigin::Scoop);
    }
    if is_winget(&parts) {
        return Some(InstallOrigin::Winget);
    }
    None
}

fn normalized_components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|comp| match comp {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

fn has_adjacent(parts: &[String], first: &str, second: &str) -> bool {
    parts.windows(2).any(|pair| {
        pair.first().map(String::as_str) == Some(first)
            && pair.get(1).map(String::as_str) == Some(second)
    })
}

fn is_nix(parts: &[String]) -> bool {
    parts.first().map(String::as_str) == Some("nix")
        && parts.get(1).map(String::as_str) == Some("store")
}

fn is_homebrew(parts: &[String]) -> bool {
    has_adjacent(parts, "cellar", "foffice")
        || has_adjacent(parts, "cellar", "f-office")
        || has_adjacent(parts, "homebrew", "cellar")
}

fn is_mise(path: &Path, parts: &[String], mise_installs: Option<&Path>) -> bool {
    if has_adjacent(parts, "installs", "foffice") || has_adjacent(parts, "installs", "f-office") {
        return true;
    }
    mise_installs.is_some_and(|dir| path.starts_with(dir))
}

fn is_cargo(path: &Path, parts: &[String], cargo_bin: Option<&Path>) -> bool {
    if has_adjacent(parts, ".cargo", "bin") {
        return true;
    }
    cargo_bin.is_some_and(|dir| path.parent() == Some(dir))
}

fn is_scoop(parts: &[String]) -> bool {
    has_adjacent(parts, "scoop", "apps") || has_adjacent(parts, "scoop", "shims")
}

fn is_macos_app_bundle(parts: &[String]) -> bool {
    parts.windows(3).any(|triple| {
        triple.first().is_some_and(|p| {
            Path::new(p)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        }) && triple.get(1).map(String::as_str) == Some("contents")
            && triple.get(2).map(String::as_str) == Some("macos")
    })
}

fn has_desktop_companion(exe_path: &Path) -> bool {
    if let Some(parent) = exe_path.parent()
        && Channel::ALL_DESKTOP_BINARY_NAMES
            .iter()
            .any(|gui| parent.join(gui).is_file())
    {
        return true;
    }
    Channel::ALL.iter().any(|channel| {
        exe_path == Path::new(channel.linux_cli_path())
            && Path::new(channel.linux_libexec_path()).is_file()
    })
}

fn is_winget(parts: &[String]) -> bool {
    has_adjacent(parts, "winget", "packages") || has_adjacent(parts, "winget", "links")
}

#[cfg(test)]
mod tests {
    use super::{InstallOrigin, classify_path, detect_package_manager};
    use std::fs;
    use std::path::Path;

    #[test]
    fn classifies_macos_app_bundles_as_desktop_bundle() {
        assert_eq!(
            classify_path(
                Path::new("/Applications/F-Office.app/Contents/MacOS/foffice"),
                None,
                None,
            ),
            Some(InstallOrigin::DesktopBundle)
        );
        assert_eq!(
            classify_path(
                Path::new("/Users/alice/Applications/F-Office Preview.app/Contents/MacOS/foffice"),
                None,
                None,
            ),
            Some(InstallOrigin::DesktopBundle)
        );
    }

    #[test]
    fn detects_sibling_desktop_gui_directly_and_through_symlink() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bundle_dir = dir.path().join("install");
        fs::create_dir_all(&bundle_dir).expect("mkdir");
        let cli = bundle_dir.join("foffice");
        let gui = bundle_dir.join("f-office-desktop");
        fs::write(&cli, b"cli").expect("write cli");
        assert_eq!(detect_package_manager(&cli), InstallOrigin::Standalone);

        fs::write(&gui, b"gui").expect("write gui");
        assert_eq!(detect_package_manager(&cli), InstallOrigin::DesktopBundle);

        #[cfg(unix)]
        {
            let bin_dir = dir.path().join("bin");
            fs::create_dir_all(&bin_dir).expect("mkdir bin");
            let link = bin_dir.join("foffice");
            std::os::unix::fs::symlink(&cli, &link).expect("symlink");
            assert_eq!(detect_package_manager(&link), InstallOrigin::DesktopBundle);
        }
    }

    #[test]
    fn detects_all_channel_and_platform_desktop_companions() {
        for name in super::Channel::ALL_DESKTOP_BINARY_NAMES {
            let dir = tempfile::tempdir().expect("tempdir");
            let cli = dir.path().join("foffice");
            fs::write(&cli, b"cli").expect("write cli");
            assert_eq!(detect_package_manager(&cli), InstallOrigin::Standalone);
            fs::write(dir.path().join(name), b"gui").expect("write companion");
            assert_eq!(
                detect_package_manager(&cli),
                InstallOrigin::DesktopBundle,
                "{name}"
            );
        }
    }
}
