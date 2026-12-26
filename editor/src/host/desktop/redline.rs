//! Local Compare Documents (Redline) workflow for the desktop app.
//!
//! Compares the currently open document against a revised `.docx` chosen from disk using the
//! single-engine [`f_office::redline`] planner off the UI thread, producing a standard OOXML
//! tracked-changes `.docx` ready for review, Accept/Reject, and Save in a new desktop window.

use std::borrow::Cow;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use f_office::edit::{EditLimits, TrackChanges};
use f_office_opc::Package;
use gpui::SharedString;

use crate::chrome::CustomItem;
use crate::chrome::command_table::TopMenu;

/// Custom menu item id registered by the desktop host under `Tools -> Compare documents…`.
pub use crate::chrome::COMPARE_DOCUMENTS_ITEM_ID;

/// Builds the desktop-only `Tools -> Compare documents…` menu item.
#[must_use]
pub fn compare_documents_item() -> CustomItem {
    CustomItem {
        id: SharedString::new_static(COMPARE_DOCUMENTS_ITEM_ID),
        menu: TopMenu::Tools,
        top_group: None,
        label: SharedString::new_static("Compare documents…"),
        key: None,
    }
}

/// Output of a local DOCX-to-DOCX comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareOutput {
    /// Resulting OOXML `.docx` bytes carrying tracked changes (`w:ins` / `w:del` / property changes).
    pub docx: Vec<u8>,
    /// Number of tracked-change operations present in the resulting redline package.
    pub revision_count: usize,
    /// True when the comparison produced a document different from the original input.
    pub has_differences: bool,
}

/// Returns the default author attribution recorded on generated redline tracked changes.
#[must_use]
pub fn default_compare_author() -> String {
    for key in ["USER", "USERNAME", "LOGNAME"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    "F-Office".to_owned()
}

/// Formats `unix_secs` (seconds since 1970-01-01T00:00:00Z) as an ISO-8601 UTC timestamp
/// (`YYYY-MM-DDTHH:MM:SSZ`) for OOXML `w:date` attributes.
#[must_use]
pub fn utc_iso8601_from_unix_secs(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (exact Gregorian calendar, no external deps).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Returns the current UTC timestamp formatted as ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`).
#[must_use]
pub fn utc_iso8601_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    utc_iso8601_from_unix_secs(secs)
}

/// Builds a readable window title for a freshly generated redline comparison.
#[must_use]
pub fn redline_window_title(original_title: &str, revised_path: &Path) -> String {
    let orig = original_title.trim();
    let orig = if orig.is_empty() { "Document" } else { orig };
    let revised = revised_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Revised".to_owned());
    format!("Compare - {orig} vs {revised}")
}

fn normalize_word_bytes(bytes: &[u8]) -> Result<Cow<'_, [u8]>, String> {
    if f_office::is_ole_compound_file(bytes) {
        let converted = f_office::doc_to_docx(bytes)
            .map_err(|err| format!("redline comparison failed: {err}"))?;
        Ok(Cow::Owned(converted))
    } else {
        Ok(Cow::Borrowed(bytes))
    }
}

/// Runs the single-engine redline comparison of `original_docx` against `revised_docx` (each may
/// be `.docx` or legacy Word 97-2003 `.doc`), returning a tracked-changes `.docx` ready to open in
/// an editor window.
///
/// # Errors
///
/// Returns an error description when either document cannot be read or redlining fails.
pub fn compare_docx_bytes(
    original_docx: &[u8],
    revised_docx: &[u8],
    author: &str,
    date: Option<String>,
) -> Result<CompareOutput, String> {
    let original = normalize_word_bytes(original_docx)?;
    let revised = normalize_word_bytes(revised_docx)?;
    let clean_author = author.trim();
    let mut track = TrackChanges::new(if clean_author.is_empty() {
        "F-Office".to_owned()
    } else {
        clean_author.to_owned()
    });
    track.date = date;
    track.enable_in_settings = true;
    let limits = EditLimits::default();
    let warned = f_office::redline(&original, &revised, &track, limits)
        .map_err(|err| format!("redline comparison failed: {err}"))?;
    let docx = warned.value.docx;

    let revision_count = Package::open(&docx, &limits.package)
        .ok()
        .and_then(|pkg| f_office_docx::redline::acceptances(&pkg, &limits).ok())
        .map_or(0, |ops| ops.len());
    let has_differences = revision_count > 0 || docx.as_slice() != original.as_ref();

    Ok(CompareOutput {
        docx,
        revision_count,
        has_differences,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{compare_docx_bytes, redline_window_title, utc_iso8601_from_unix_secs};
    use crate::doc::DocSession;
    use crate::export::DocxExportJob;

    fn sample_docx(paragraphs: &[&str]) -> Vec<u8> {
        let fonts = f_office_fonts::FontDb::new();
        let doc = DocSession::new(
            fonts,
            0,
            paragraphs.iter().map(|s| (*s).to_owned()).collect(),
        )
        .expect("build sample docx");
        DocxExportJob::capture(doc.session())
            .expect("capture docx")
            .bytes
    }

    #[test]
    fn formats_iso8601_utc_timestamps_accurately() {
        assert_eq!(utc_iso8601_from_unix_secs(0), "1970-01-01T00:00:00Z");
        // 2026-12-20T15:30:45Z
        assert_eq!(
            utc_iso8601_from_unix_secs(1_797_780_645),
            "2026-12-20T15:30:45Z"
        );
        // Leap day: 2024-02-29T12:00:00Z
        assert_eq!(
            utc_iso8601_from_unix_secs(1_709_208_000),
            "2024-02-29T12:00:00Z"
        );
    }

    #[test]
    fn builds_clean_redline_window_titles() {
        assert_eq!(
            redline_window_title("MSA Draft", Path::new("/tmp/MSA Revised.docx")),
            "Compare - MSA Draft vs MSA Revised"
        );
        assert_eq!(
            redline_window_title("  ", Path::new("/tmp/final.docx")),
            "Compare - Document vs final"
        );
    }

    #[test]
    fn compares_two_docx_revisions_into_reviewable_redline_package() {
        let original = sample_docx(&[
            "The buyer shall pay within 30 days of invoice.",
            "Governing law is New York.",
        ]);
        let revised = sample_docx(&[
            "The buyer shall pay within 45 days of receipt.",
            "Governing law is Delaware.",
        ]);

        let out = compare_docx_bytes(
            &original,
            &revised,
            "Counsel",
            Some("2026-12-20T12:00:00Z".to_owned()),
        )
        .expect("redline succeeds");
        assert!(out.has_differences);
        assert!(
            out.revision_count > 0,
            "expected tracked changes in redline output"
        );

        // Resulting redline opens cleanly in DocSession for interactive review / Accept / Reject.
        let fonts = f_office_fonts::FontDb::new();
        let opened =
            DocSession::open_docx_bytes(fonts, 0, &out.docx, Some(0)).expect("redline opens");
        let text = String::from_utf8(opened.write_text().expect("plain text")).expect("utf8");
        assert!(
            text.contains("45") || text.contains("Delaware"),
            "redline should include revised text, got: {text:?}"
        );

        // Identical documents report zero revisions and no differences.
        let same = compare_docx_bytes(&original, &original, "Counsel", None)
            .expect("identical compare succeeds");
        assert_eq!(same.revision_count, 0);
        assert!(!same.has_differences);

        // Corrupt DOCX fails cleanly with an error instead of panicking.
        let err = compare_docx_bytes(&original, b"not a docx zip", "Counsel", None)
            .expect_err("corrupt docx must fail");
        assert!(err.contains("redline comparison failed"), "got: {err}");
    }
}
