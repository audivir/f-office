//! Release-notes parser, bundled changelog loader, fetched-notes cache, and post-upgrade
//! What's New presentation state for the desktop app.
//!
//! - Bundles the repository's `CHANGELOG.md` at compile time (`OUT_DIR/bundled_changelog.md`).
//! - Merges bundled release sections with fetched [`super::updater::ReleaseManifest::notes`]
//!   persisted atomically in the channel's config directory (`update-notes-cache.md`).
//! - Tracks `{ last_run, presented }` in `<config_dir>/update-notes.json` so:
//!   - Fresh first installs record the current version and NEVER pop up What's New.
//!   - Upgrading across one or more versions returns [`Launch::Upgraded`] and surfaces every
//!     skipped release in `(previous, current]` via [`Launch::range`], presented once.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use gpui::SharedString;
use serde::{Deserialize, Serialize};

use super::atomic::write_atomic;
use super::config::config_dir_for_channel;
use super::updater::{compare_semver, is_newer_version};
use crate::channel::Channel;
use crate::chrome::{ReleaseHighlight, ReleaseSection};

/// Compile-time bundled changelog text (sourced from `CHANGELOG.md` via `editor/build.rs`).
pub const BUNDLED_CHANGELOG: &str = include_str!(concat!(env!("OUT_DIR"), "/bundled_changelog.md"));

/// Filename storing fetched manifest release notes in the channel's config directory.
pub const UPDATE_NOTES_CACHE_FILE: &str = "update-notes-cache.md";

/// Filename tracking last-run and presented versions in the channel's config directory.
pub const UPDATE_NOTES_STATE_FILE: &str = "update-notes.json";

/// Persisted launch/presentation markers stored in `update-notes.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateNotesState {
    /// Version string last run in this channel.
    pub last_run: Option<String>,
    /// Version string for which post-upgrade What's New was already shown/dismissed.
    pub presented: Option<String>,
}

/// Classification of the current process launch relative to `update-notes.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    /// No prior version was recorded: fresh install, never auto-open What's New.
    FirstInstall { current: String },
    /// Same version (or downgrade, or already presented): do not auto-open What's New.
    SameVersion { current: String },
    /// Upgraded from `previous` to strictly newer `current` and not yet presented.
    Upgraded { previous: String, current: String },
}

impl Launch {
    /// Whether this launch should automatically present What's New once.
    #[must_use]
    pub const fn should_present(&self) -> bool {
        matches!(self, Self::Upgraded { .. })
    }

    /// Optional concise banner subtitle summarizing a multi-version or single-version upgrade.
    #[must_use]
    pub fn upgrade_summary(&self) -> Option<String> {
        match self {
            Self::Upgraded { previous, current } => {
                Some(format!("Updated from v{previous} to v{current}"))
            }
            Self::FirstInstall { .. } | Self::SameVersion { .. } => None,
        }
    }

    /// Selects the release sections relevant for this launch from `all_releases` (sorted newest
    /// first):
    /// - For [`Launch::Upgraded`]: every release `r` with `previous < r.version <= current`,
    ///   so upgrading across multiple versions shows What's New for every skipped release.
    ///   Falls back to the base version of `current` (or the latest bundled section) if an exact
    ///   prerelease/dev tag has no dedicated section yet.
    /// - For [`Launch::FirstInstall`] / [`Launch::SameVersion`]: all releases up to `current`
    ///   (or the bundled releases when `current` is a dev/preview build), capped cleanly for UI
    ///   browsing.
    #[must_use]
    pub fn range(&self, all_releases: &[ReleaseSection]) -> Vec<ReleaseSection> {
        match self {
            Self::Upgraded { previous, current } => {
                let in_range: Vec<ReleaseSection> = all_releases
                    .iter()
                    .filter(|section| {
                        is_newer_version(previous, section.version.as_ref())
                            && !is_newer_version(current, section.version.as_ref())
                    })
                    .cloned()
                    .collect();
                if !in_range.is_empty() {
                    return in_range;
                }
                let base = base_semver(current);
                if let Some(found) = all_releases
                    .iter()
                    .find(|section| base_semver(section.version.as_ref()) == base)
                {
                    return vec![found.clone()];
                }
                all_releases.iter().take(1).cloned().collect()
            }
            Self::FirstInstall { current } | Self::SameVersion { current } => {
                let eligible: Vec<ReleaseSection> = all_releases
                    .iter()
                    .filter(|section| !is_newer_version(current, section.version.as_ref()))
                    .cloned()
                    .collect();
                if !eligible.is_empty() {
                    eligible
                } else {
                    all_releases.to_vec()
                }
            }
        }
    }
}

/// Strips any `-prerelease` or `+build` suffix from a semver string to get `major.minor.patch`.
fn base_semver(version: &str) -> &str {
    let trimmed = version.trim().trim_start_matches('v');
    let without_build = trimmed.split_once('+').map_or(trimmed, |(v, _)| v);
    without_build
        .split_once('-')
        .map_or(without_build, |(core, _)| core)
}

/// Resolves the `update-notes.json` path for `channel` on the current host, if available.
#[must_use]
pub fn default_state_path_for_channel(channel: Channel) -> Option<PathBuf> {
    config_dir_for_channel(channel, std::env::consts::OS, |key| std::env::var(key).ok())
        .map(|dir| dir.join(UPDATE_NOTES_STATE_FILE))
}

/// Resolves the `update-notes-cache.md` path for `channel` on the current host, if available.
#[must_use]
pub fn default_cache_path_for_channel(channel: Channel) -> Option<PathBuf> {
    config_dir_for_channel(channel, std::env::consts::OS, |key| std::env::var(key).ok())
        .map(|dir| dir.join(UPDATE_NOTES_CACHE_FILE))
}

/// Loads `update-notes.json` from `path`, defaulting cleanly on missing or corrupt files.
#[must_use]
pub fn load_state_from(path: &Path) -> UpdateNotesState {
    let Ok(raw) = fs::read_to_string(path) else {
        return UpdateNotesState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Saves `update-notes.json` atomically to `path`.
///
/// # Errors
///
/// Returns an `io::Error` if creating parent directories or writing fails.
pub fn save_state_to(path: &Path, state: &UpdateNotesState) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut json =
        serde_json::to_string_pretty(state).map_err(|err| io::Error::other(err.to_string()))?;
    json.push('\n');
    write_atomic(path, json.as_bytes())
}

/// Records the current launch in `state_path` and returns whether this is a first install,
/// same-version launch, or post-upgrade launch that should present What's New once.
#[must_use]
pub fn record_launch_at(state_path: &Path, current_version: &str) -> Launch {
    let current = current_version.trim().trim_start_matches('v').to_owned();
    let mut state = load_state_from(state_path);

    let launch = match state.last_run.clone() {
        None => {
            state.last_run = Some(current.clone());
            state.presented = Some(current.clone());
            Launch::FirstInstall { current }
        }
        Some(previous) => {
            if is_newer_version(&previous, &current)
                && state.presented.as_deref() != Some(current.as_str())
            {
                state.last_run = Some(current.clone());
                Launch::Upgraded { previous, current }
            } else {
                state.last_run = Some(current.clone());
                Launch::SameVersion { current }
            }
        }
    };

    let _ = save_state_to(state_path, &state);
    launch
}

/// Marks What's New for `current_version` as presented in `state_path`.
pub fn mark_presented_at(state_path: &Path, current_version: &str) {
    let current = current_version.trim().trim_start_matches('v').to_owned();
    let mut state = load_state_from(state_path);
    if state.last_run.is_none() {
        state.last_run = Some(current.clone());
    }
    if state.presented.as_deref() == Some(current.as_str()) {
        return;
    }
    state.presented = Some(current);
    let _ = save_state_to(state_path, &state);
}

/// Upserts release notes for `version` into the cached markdown file `cache_path` (atomic write).
///
/// # Errors
///
/// Returns an `io::Error` if creating the config directory or writing `cache_path` fails.
pub fn upsert_cached_notes_at(cache_path: &Path, version: &str, notes: &str) -> io::Result<()> {
    let clean_version = version.trim().trim_start_matches('v');
    let clean_notes = notes.trim();
    if clean_version.is_empty() || clean_notes.is_empty() {
        return Ok(());
    }
    let existing = fs::read_to_string(cache_path).unwrap_or_default();
    let mut sections = parse_raw_sections(&existing);
    sections.insert(
        clean_version.to_owned(),
        normalize_section_body(clean_notes),
    );

    let mut ordered: Vec<(String, String)> = sections.into_iter().collect();
    ordered.sort_by(|(a, _), (b, _)| {
        compare_semver(b, a)
            .unwrap_or_else(|| b.cmp(a))
            .then_with(|| b.cmp(a))
    });

    let mut rendered = String::new();
    for (idx, (ver, body)) in ordered.into_iter().enumerate() {
        if idx > 0 {
            rendered.push('\n');
        }
        rendered.push_str("## ");
        rendered.push_str(&ver);
        rendered.push_str("\n\n");
        rendered.push_str(&body);
        rendered.push('\n');
    }

    if let Some(parent) = cache_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    write_atomic(cache_path, rendered.as_bytes())
}

/// Parses a single release's markdown body (with or without a leading `## <version>` heading)
/// into a structured [`ReleaseSection`].
#[must_use]
pub fn parse_single_release_notes(version: &str, notes: &str) -> Option<ReleaseSection> {
    let clean_version = version.trim().trim_start_matches('v');
    let clean_notes = notes.trim();
    if clean_version.is_empty() || clean_notes.is_empty() {
        return None;
    }
    // If the notes already contain a `## <version>` heading, parse directly and find it.
    let parsed = parse_changelog(clean_notes);
    if !parsed.is_empty()
        && let Some(found) = parsed
            .into_iter()
            .find(|section| section.version.as_ref() == clean_version)
    {
        return Some(found);
    }
    let section = parse_section_body(clean_version, None, clean_notes);
    (!section.highlights.is_empty() || !section.also_fixed.is_empty()).then_some(section)
}

/// Merges compile-time bundled changelog markdown with optional cached manifest notes markdown,
/// returning structured [`ReleaseSection`] entries sorted newest-first by SemVer 2.0.0.
///
/// Versions present only in `cached` (such as a newly fetched release) are included alongside
/// bundled releases; if a version exists in both, the bundled section is preserved unless empty.
#[must_use]
pub fn merge_changelogs(bundled: &str, cached: Option<&str>) -> Vec<ReleaseSection> {
    let mut by_version: BTreeMap<String, ReleaseSection> = BTreeMap::new();
    for section in parse_changelog(bundled) {
        by_version.insert(section.version.to_string(), section);
    }
    if let Some(cached_md) = cached {
        for section in parse_changelog(cached_md) {
            let key = section.version.to_string();
            let replace = match by_version.get(&key) {
                None => true,
                Some(existing) => existing.highlights.is_empty() && existing.also_fixed.is_empty(),
            };
            if replace {
                by_version.insert(key, section);
            }
        }
    }
    let mut merged: Vec<ReleaseSection> = by_version.into_values().collect();
    merged.sort_by(|a, b| {
        compare_semver(b.version.as_ref(), a.version.as_ref())
            .unwrap_or_else(|| b.version.cmp(&a.version))
            .then_with(|| b.version.cmp(&a.version))
    });
    merged
}

/// Loads and merges [`BUNDLED_CHANGELOG`] with any cached notes at `cache_path`.
#[must_use]
pub fn load_merged_changelog(cache_path: Option<&Path>) -> Vec<ReleaseSection> {
    let cached = cache_path.and_then(|path| fs::read_to_string(path).ok());
    merge_changelogs(BUNDLED_CHANGELOG, cached.as_deref())
}

/// Parses a full changelog markdown document into structured [`ReleaseSection`] entries.
///
/// Recognizes both Keep a Changelog (`## [0.13.0] - 2026-12-22`) and plain (`## 0.13.0`,
/// `## v0.13.0`) release headings, skips `## [Unreleased]`, and ignores bottom markdown
/// reference-link definitions (`[0.13.0]: https://...`).
#[must_use]
pub fn parse_changelog(markdown: &str) -> Vec<ReleaseSection> {
    let mut sections = Vec::new();
    let mut current_version: Option<String> = None;
    let mut current_date: Option<String> = None;
    let mut body_lines: Vec<&str> = Vec::new();

    let flush = |ver: Option<String>,
                 date: Option<String>,
                 lines: &mut Vec<&str>,
                 out: &mut Vec<ReleaseSection>| {
        if let Some(version) = ver {
            let body = lines.join("\n");
            let section = parse_section_body(&version, date, &body);
            if !section.highlights.is_empty() || !section.also_fixed.is_empty() {
                out.push(section);
            }
        }
        lines.clear();
    };

    for line in markdown.lines() {
        let trimmed = line.trim();
        if is_reference_link_line(trimmed) {
            break;
        }
        if let Some(heading_rest) = trimmed.strip_prefix("## ") {
            flush(
                current_version.take(),
                current_date.take(),
                &mut body_lines,
                &mut sections,
            );
            if let Some((ver, date)) = parse_release_heading(heading_rest) {
                current_version = Some(ver);
                current_date = date;
            }
            continue;
        }
        if current_version.is_some() {
            body_lines.push(line);
        }
    }
    flush(
        current_version,
        current_date,
        &mut body_lines,
        &mut sections,
    );
    sections
}

fn parse_raw_sections(markdown: &str) -> BTreeMap<String, String> {
    let mut sections = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut lines: Vec<&str> = Vec::new();

    for line in markdown.lines() {
        let trimmed = line.trim();
        if is_reference_link_line(trimmed) {
            break;
        }
        if let Some(heading_rest) = trimmed.strip_prefix("## ") {
            if let Some(ver) = current.take() {
                let body = normalize_section_body(&lines.join("\n"));
                if !body.is_empty() {
                    sections.insert(ver, body);
                }
            }
            lines.clear();
            current = parse_release_heading(heading_rest).map(|(v, _)| v);
            continue;
        }
        if current.is_some() {
            lines.push(line);
        }
    }
    if let Some(ver) = current {
        let body = normalize_section_body(&lines.join("\n"));
        if !body.is_empty() {
            sections.insert(ver, body);
        }
    }
    sections
}

fn normalize_section_body(body: &str) -> String {
    body.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn is_reference_link_line(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix('[') else {
        return false;
    };
    let Some((_, after)) = rest.split_once("]:") else {
        return false;
    };
    after.trim_start().starts_with("http")
}

/// Parses `"[0.13.0] - 2026-12-22"`, `"0.13.0 - 2026-12-22"`, `"0.13.0"`, or `"v0.13.0-preview.3"`.
/// Returns `None` for `"[Unreleased]"` or non-version headings.
fn parse_release_heading(rest: &str) -> Option<(String, Option<String>)> {
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (ver_part, date_part) = if let Some(after_open) = trimmed.strip_prefix('[') {
        let (inside, after_close) = after_open.split_once(']')?;
        let date = after_close
            .trim()
            .strip_prefix('-')
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty());
        (inside.trim(), date)
    } else if let Some((ver, date)) = trimmed.split_once(" - ") {
        let d = date.trim();
        (ver.trim(), (!d.is_empty()).then(|| d.to_owned()))
    } else {
        (trimmed, None)
    };

    let clean = ver_part.trim_start_matches('v');
    if !clean.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    // Validate SemVer-like structure via updater's parser (compare_semver(v, v) is Some).
    compare_semver(clean, clean)?;
    Some((clean.to_owned(), date_part))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubsectionKind {
    Highlights,
    Fixed,
}

fn parse_section_body(version: &str, date: Option<String>, body: &str) -> ReleaseSection {
    let mut subsection = SubsectionKind::Highlights;
    let mut highlights: Vec<ReleaseHighlight> = Vec::new();
    let mut also_fixed: Vec<SharedString> = Vec::new();

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || is_reference_link_line(trimmed) {
            continue;
        }
        if let Some(sub) = trimmed.strip_prefix("### ") {
            let lower = sub.trim().to_ascii_lowercase();
            subsection = if lower.contains("fix") || lower.contains("removed") {
                SubsectionKind::Fixed
            } else {
                SubsectionKind::Highlights
            };
            continue;
        }
        if let Some(bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let text = bullet.trim();
            if text.is_empty() {
                continue;
            }
            match subsection {
                SubsectionKind::Highlights => highlights.push(parse_highlight_bullet(text)),
                SubsectionKind::Fixed => {
                    also_fixed.push(SharedString::from(strip_inline_markdown(text)));
                }
            }
            continue;
        }
        // Continuation line indented under the previous bullet or standalone paragraph.
        if raw_line.starts_with("  ") || raw_line.starts_with('\t') {
            let cleaned = strip_inline_markdown(trimmed);
            match subsection {
                SubsectionKind::Highlights => {
                    if let Some(last) = highlights.last_mut() {
                        if last.detail.is_empty() {
                            last.detail = SharedString::from(cleaned);
                        } else {
                            last.detail = SharedString::from(format!("{} {cleaned}", last.detail));
                        }
                    }
                }
                SubsectionKind::Fixed => {
                    if let Some(last) = also_fixed.last_mut() {
                        *last = SharedString::from(format!("{last} {cleaned}"));
                    }
                }
            }
        } else {
            let cleaned = strip_inline_markdown(trimmed);
            if !cleaned.is_empty() {
                highlights.push(ReleaseHighlight {
                    title: SharedString::from(cleaned),
                    detail: SharedString::default(),
                });
            }
        }
    }

    ReleaseSection {
        version: SharedString::from(version.to_owned()),
        date: date.map(SharedString::from),
        highlights,
        also_fixed,
    }
}

/// Splits a highlight bullet such as `**Title**: description` or `Title: description` into a clean
/// `(title, detail)` pair for bordered highlight cards.
fn parse_highlight_bullet(raw: &str) -> ReleaseHighlight {
    if let Some(after_open) = raw.strip_prefix("**")
        && let Some((bold, rest)) = after_open.split_once("**")
    {
        let title = strip_inline_markdown(bold.trim().trim_end_matches(':'));
        let detail_raw = rest
            .trim_start()
            .trim_start_matches(':')
            .trim_start_matches('—')
            .trim_start_matches('-')
            .trim();
        let detail = strip_inline_markdown(detail_raw);
        if !title.is_empty() {
            return ReleaseHighlight {
                title: SharedString::from(title),
                detail: SharedString::from(detail),
            };
        }
    }

    let cleaned = strip_inline_markdown(raw);
    if let Some((prefix, rest)) = cleaned.split_once(": ") {
        let p = prefix.trim();
        let r = rest.trim();
        if !p.is_empty() && !r.is_empty() && p.chars().count() <= 72 {
            return ReleaseHighlight {
                title: SharedString::from(p.to_owned()),
                detail: SharedString::from(r.to_owned()),
            };
        }
    }

    ReleaseHighlight {
        title: SharedString::from(cleaned),
        detail: SharedString::default(),
    }
}

/// Removes lightweight inline markdown delimiters (`**`, `` ` ``) for crisp plain GPUI text.
fn strip_inline_markdown(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        BUNDLED_CHANGELOG, Launch, UPDATE_NOTES_CACHE_FILE, UPDATE_NOTES_STATE_FILE,
        load_state_from, mark_presented_at, merge_changelogs, parse_changelog,
        parse_single_release_notes, record_launch_at, upsert_cached_notes_at,
    };

    static TEST_DIRS: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEST_DIRS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "f-office-update-notes-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn bundled_changelog_parses_real_releases_cleanly() {
        let sections = parse_changelog(BUNDLED_CHANGELOG);
        // What's New shows the notes of the running build, so the newest release of the bundled
        // changelog is the version of this build.
        let latest = sections
            .first()
            .expect("bundled CHANGELOG.md must parse at least one release");
        assert_eq!(latest.version.as_ref(), env!("CARGO_PKG_VERSION"));
        // A release of the past keeps its notes, which hold both kinds of items.
        let release = sections
            .iter()
            .find(|section| section.version.as_ref() == "0.13.0")
            .expect("the notes of 0.13.0");
        assert!(
            !release.highlights.is_empty(),
            "0.13.0 must contain highlight items"
        );
        assert!(
            !release.also_fixed.is_empty(),
            "0.13.0 must contain Fixed / Also fixed bullets"
        );
        // Bottom reference links must never leak into the oldest release.
        let oldest = sections.last().expect("oldest release");
        assert!(
            oldest
                .highlights
                .iter()
                .all(|h| !h.title.contains("compare/v")),
            "reference links leaked into highlights"
        );
    }

    #[test]
    fn parser_handles_both_keep_a_changelog_and_plain_headings() {
        let md = "\
# Changelog

## [Unreleased]

## 0.14.0

- **Instant search**: Find matches across 2,000 pages in under 2 ms.
- Plain highlight without colon

### Also fixed
- Fixed rare scroll jump on zoom.

## [0.13.0] - 2026-12-22

### Added
- Unified `foffice` launcher: run `foffice file.docx` directly.

### Fixed
- Fixed window focus on launch.

[0.13.0]: https://github.com/f-hq/f-office/compare/v0.12.3...v0.13.0
";
        let sections = parse_changelog(md);
        assert_eq!(sections.len(), 2);

        assert_eq!(sections[0].version.as_ref(), "0.14.0");
        assert_eq!(sections[0].date, None);
        assert_eq!(sections[0].highlights.len(), 2);
        assert_eq!(sections[0].highlights[0].title.as_ref(), "Instant search");
        assert_eq!(
            sections[0].highlights[0].detail.as_ref(),
            "Find matches across 2,000 pages in under 2 ms."
        );
        assert_eq!(sections[0].also_fixed.len(), 1);
        assert_eq!(
            sections[0].also_fixed[0].as_ref(),
            "Fixed rare scroll jump on zoom."
        );

        assert_eq!(sections[1].version.as_ref(), "0.13.0");
        assert_eq!(sections[1].date.as_deref(), Some("2026-12-22"));
        assert_eq!(
            sections[1].highlights[0].title.as_ref(),
            "Unified foffice launcher"
        );
        assert_eq!(
            sections[1].highlights[0].detail.as_ref(),
            "run foffice file.docx directly."
        );
        assert_eq!(sections[1].also_fixed.len(), 1);
    }

    #[test]
    fn multi_version_launch_range_includes_every_skipped_release() {
        let md = "\
## 0.14.0
- Feature 14

## 0.13.0
- Feature 13

## 0.12.3
- Feature 12.3

## 0.12.0
- Feature 12.0

## 0.11.0
- Feature 11.0
";
        let all = parse_changelog(md);
        let launch = Launch::Upgraded {
            previous: "0.12.0".to_owned(),
            current: "0.14.0".to_owned(),
        };
        let range = launch.range(&all);
        let versions: Vec<&str> = range.iter().map(|s| s.version.as_ref()).collect();
        assert_eq!(versions, vec!["0.14.0", "0.13.0", "0.12.3"]);
        assert_eq!(
            launch.upgrade_summary().as_deref(),
            Some("Updated from v0.12.0 to v0.14.0")
        );
    }

    #[test]
    fn cache_upsert_and_merge_preserve_bundled_and_add_new_fetched_versions() {
        let dir = temp_dir("cache-merge");
        let cache = dir.join(UPDATE_NOTES_CACHE_FILE);

        upsert_cached_notes_at(
            &cache,
            "0.14.0",
            "### Added\n- **Live sync**: Real-time edits.\n\n### Fixed\n- Crash on empty table.",
        )
        .expect("upsert 0.14.0");
        upsert_cached_notes_at(&cache, "0.13.1", "- Minor polish").expect("upsert 0.13.1");

        let bundled = "## [0.13.0] - 2026-12-22\n\n### Added\n- Desktop app.\n";
        let cached_raw = fs::read_to_string(&cache).expect("read cache");
        let merged = merge_changelogs(bundled, Some(&cached_raw));
        let versions: Vec<&str> = merged.iter().map(|s| s.version.as_ref()).collect();
        assert_eq!(versions, vec!["0.14.0", "0.13.1", "0.13.0"]);
        assert_eq!(merged[0].highlights[0].title.as_ref(), "Live sync");
        assert_eq!(merged[0].also_fixed[0].as_ref(), "Crash on empty table.");

        // Standalone manifest notes without a ## heading parse cleanly too.
        let single =
            parse_single_release_notes("0.14.1", "### Added\n- Fast PDF\n### Fixed\n- Spacing")
                .expect("single release");
        assert_eq!(single.version.as_ref(), "0.14.1");
        assert_eq!(single.highlights.len(), 1);
        assert_eq!(single.also_fixed.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_install_never_presents_and_upgrade_presents_once() {
        let dir = temp_dir("launch-state");
        let state_path = dir.join(UPDATE_NOTES_STATE_FILE);

        // 1. Fresh first install at 0.12.3: never presents What's New.
        let first = record_launch_at(&state_path, "0.12.3");
        assert_eq!(
            first,
            Launch::FirstInstall {
                current: "0.12.3".to_owned()
            }
        );
        assert!(!first.should_present());
        let saved = load_state_from(&state_path);
        assert_eq!(saved.last_run.as_deref(), Some("0.12.3"));
        assert_eq!(saved.presented.as_deref(), Some("0.12.3"));

        // 2. Subsequent launch at same version 0.12.3: does not present.
        let same = record_launch_at(&state_path, "0.12.3");
        assert_eq!(
            same,
            Launch::SameVersion {
                current: "0.12.3".to_owned()
            }
        );
        assert!(!same.should_present());

        // 3. Upgrade to 0.13.0: presents once with range (0.12.3, 0.13.0].
        let upgraded = record_launch_at(&state_path, "0.13.0");
        assert_eq!(
            upgraded,
            Launch::Upgraded {
                previous: "0.12.3".to_owned(),
                current: "0.13.0".to_owned(),
            }
        );
        assert!(upgraded.should_present());

        // 4. Mark presented -> next launch at 0.13.0 does NOT present again.
        mark_presented_at(&state_path, "0.13.0");
        let after = record_launch_at(&state_path, "0.13.0");
        assert_eq!(
            after,
            Launch::SameVersion {
                current: "0.13.0".to_owned()
            }
        );
        assert!(!after.should_present());

        // 5. Downgrade 0.13.0 -> 0.12.3 does NOT present.
        let down = record_launch_at(&state_path, "0.12.3");
        assert!(!down.should_present());

        let _ = fs::remove_dir_all(&dir);
    }
}
