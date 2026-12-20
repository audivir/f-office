//! Native desktop file-open dialogs with OS-enforced extension filters.
//!
//! GPUI's built-in `PathPromptOptions` exposes only file/directory/multiple flags and has no
//! extension filter field, so macOS and Linux Open dialogs allow picking any file type. This
//! module wraps [`rfd::AsyncFileDialog`] (strictly excluded from `wasm32`) so Open, Compare,
//! and Insert Image dialogs filter natively and start in the active document's folder when
//! available.
//!
//! On macOS, `NSOpenPanel` must be initiated on the main/UI thread. Call every async picker
//! helper from GPUI's foreground executor (`cx.spawn` / `cx.spawn_in`), never from a background
//! worker thread.

use std::path::{Path, PathBuf};

/// One file-type filter entry shown by the OS file chooser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFilter {
    /// Human-readable label shown in the OS filter dropdown (for example `"Word Document"`).
    pub label: &'static str,
    /// Lowercase file extensions without leading dots (for example `&["docx"]`).
    pub extensions: &'static [&'static str],
}

/// Selection cardinality of an open-file dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerSelection {
    /// Pick at most one file (`pick_file`).
    Single,
    /// Pick one or more files (`pick_files`).
    Multiple,
}

/// Declarative specification for a desktop open-file dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilePickerSpec {
    /// Dialog window title / prompt text.
    pub title: &'static str,
    /// Native extension filters applied to the dialog.
    pub filters: &'static [FileFilter],
    /// Whether the user may select one file or multiple files.
    pub selection: PickerSelection,
}

/// Extension filter for Microsoft Word documents (`.docx` and legacy Word 97-2003 `.doc`).
pub const DOCX_FILTER: FileFilter = FileFilter {
    label: "Word Document",
    extensions: &["docx", "doc"],
};

/// Extension filter for supported raster and vector image inserts.
pub const IMAGE_FILTER: FileFilter = FileFilter {
    label: "Images",
    extensions: &["png", "jpg", "jpeg", "gif", "webp", "svg"],
};

/// Dialog specification for `File -> Open…` / document list (multi-select `.docx`).
pub const OPEN_DOCX_SPEC: FilePickerSpec = FilePickerSpec {
    title: "Open",
    filters: &[DOCX_FILTER],
    selection: PickerSelection::Multiple,
};

/// Dialog specification for `Tools -> Compare documents…` (single-select revised `.docx`).
pub const COMPARE_DOCX_SPEC: FilePickerSpec = FilePickerSpec {
    title: "Compare with revised DOCX",
    filters: &[DOCX_FILTER],
    selection: PickerSelection::Single,
};

/// Dialog specification for `Insert -> Image…` (single-select image file).
pub const INSERT_IMAGE_SPEC: FilePickerSpec = FilePickerSpec {
    title: "Insert image",
    filters: &[IMAGE_FILTER],
    selection: PickerSelection::Single,
};

/// Returns the starting directory for a file picker given the active document's on-disk path.
///
/// Only returns `Some` when the parent directory is non-empty and currently exists as a directory
/// on disk; otherwise returns `None` so the OS dialog uses its default / last-visited folder.
#[must_use]
pub fn starting_directory(doc_path: Option<&Path>) -> Option<PathBuf> {
    doc_path
        .and_then(Path::parent)
        .filter(|dir| !dir.as_os_str().is_empty() && dir.is_dir())
        .map(Path::to_path_buf)
}

/// Builds a configured [`rfd::AsyncFileDialog`] from `spec` and an optional starting `directory`.
#[must_use]
pub fn build_async_dialog(spec: FilePickerSpec, directory: Option<&Path>) -> rfd::AsyncFileDialog {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(spec.title);
    for filter in spec.filters {
        dialog = dialog.add_filter(filter.label, filter.extensions);
    }
    if let Some(dir) = directory.filter(|dir| !dir.as_os_str().is_empty() && dir.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    dialog
}

/// Prompts the user to pick one or more `.docx` files to open.
///
/// Must be awaited on GPUI's foreground (main/UI) executor so macOS `NSOpenPanel` runs on the
/// main thread. Returns an empty `Vec` if the dialog is canceled.
pub async fn pick_open_docx_files(directory: Option<&Path>) -> Vec<PathBuf> {
    let Some(handles) = build_async_dialog(OPEN_DOCX_SPEC, directory)
        .pick_files()
        .await
    else {
        return Vec::new();
    };
    handles
        .into_iter()
        .map(|handle| handle.path().to_path_buf())
        .collect()
}

/// Prompts the user to pick one revised `.docx` file to compare against the active document.
///
/// Must be awaited on GPUI's foreground (main/UI) executor so macOS `NSOpenPanel` runs on the
/// main thread.
pub async fn pick_compare_docx_file(directory: Option<&Path>) -> Option<PathBuf> {
    build_async_dialog(COMPARE_DOCX_SPEC, directory)
        .pick_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}

/// Prompts the user to pick one image file to insert into the active document.
///
/// Must be awaited on GPUI's foreground (main/UI) executor so macOS `NSOpenPanel` runs on the
/// main thread.
pub async fn pick_image_file(directory: Option<&Path>) -> Option<PathBuf> {
    build_async_dialog(INSERT_IMAGE_SPEC, directory)
        .pick_file()
        .await
        .map(|handle| handle.path().to_path_buf())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        COMPARE_DOCX_SPEC, DOCX_FILTER, IMAGE_FILTER, INSERT_IMAGE_SPEC, OPEN_DOCX_SPEC,
        PickerSelection, build_async_dialog, starting_directory,
    };

    #[test]
    fn open_and_compare_specs_filter_to_word_documents() {
        assert_eq!(DOCX_FILTER.label, "Word Document");
        assert_eq!(DOCX_FILTER.extensions, &["docx", "doc"]);

        assert_eq!(OPEN_DOCX_SPEC.title, "Open");
        assert_eq!(OPEN_DOCX_SPEC.filters, &[DOCX_FILTER]);
        assert_eq!(OPEN_DOCX_SPEC.selection, PickerSelection::Multiple);

        assert_eq!(COMPARE_DOCX_SPEC.title, "Compare with revised DOCX");
        assert_eq!(COMPARE_DOCX_SPEC.filters, &[DOCX_FILTER]);
        assert_eq!(COMPARE_DOCX_SPEC.selection, PickerSelection::Single);
    }

    #[test]
    fn insert_image_spec_filters_to_supported_image_extensions() {
        assert_eq!(IMAGE_FILTER.label, "Images");
        assert_eq!(
            IMAGE_FILTER.extensions,
            &["png", "jpg", "jpeg", "gif", "webp", "svg"]
        );
        assert_eq!(INSERT_IMAGE_SPEC.title, "Insert image");
        assert_eq!(INSERT_IMAGE_SPEC.filters, &[IMAGE_FILTER]);
        assert_eq!(INSERT_IMAGE_SPEC.selection, PickerSelection::Single);
    }

    #[test]
    fn starting_directory_uses_existing_parent_folder_only() {
        assert_eq!(starting_directory(None), None);
        assert_eq!(starting_directory(Some(Path::new("untitled.docx"))), None);
        assert_eq!(
            starting_directory(Some(Path::new("/nonexistent-f-office-dir-xyz/report.docx"))),
            None
        );

        let temp = std::env::temp_dir();
        let doc_path = temp.join("sample.docx");
        assert_eq!(starting_directory(Some(&doc_path)), Some(temp.clone()));

        // Verify builder accepts all three specs with and without a directory without panicking.
        let _open = build_async_dialog(OPEN_DOCX_SPEC, Some(&temp));
        let _compare = build_async_dialog(COMPARE_DOCX_SPEC, Some(&temp));
        let _image = build_async_dialog(INSERT_IMAGE_SPEC, None);
    }
}
