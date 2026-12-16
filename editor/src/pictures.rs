//! The picture files that the editor inserts from Insert > Image, a paste and a drop: the files
//! whose pictures the edit session inserts, by their media type and by their extensions. The
//! session reads a file's format from its first bytes; these types only choose which files the
//! pickers offer and which pasted or dropped files the editor takes as pictures.

use std::path::Path;

/// The picture files that the editor inserts: each media type with the extensions of its files.
pub const PICTURE_FILES: [(&str, &[&str]); 5] = [
    ("image/png", &["png"]),
    ("image/jpeg", &["jpg", "jpeg"]),
    ("image/gif", &["gif"]),
    ("image/webp", &["webp"]),
    ("image/svg+xml", &["svg"]),
];

/// Whether `media_type`, such as a browser file's `type`, is the type of a picture file that the
/// editor inserts.
#[must_use]
pub fn is_picture_type(media_type: &str) -> bool {
    PICTURE_FILES
        .iter()
        .any(|(kind, _)| kind.eq_ignore_ascii_case(media_type))
}

/// Whether the file at `path` is, by its extension, a picture file that the editor inserts.
#[must_use]
pub fn is_picture_path(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
        return false;
    };
    PICTURE_FILES
        .iter()
        .flat_map(|(_, extensions)| extensions.iter())
        .any(|known| known.eq_ignore_ascii_case(extension))
}

/// The `accept` list of a browser's file input for the picture files: their media types, then
/// their extensions, which a system that knows no media type of a file still matches.
#[must_use]
pub fn accept_list() -> String {
    let types = PICTURE_FILES.iter().map(|(kind, _)| (*kind).to_owned());
    let extensions = PICTURE_FILES
        .iter()
        .flat_map(|(_, extensions)| extensions.iter())
        .map(|extension| format!(".{extension}"));
    types.chain(extensions).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{accept_list, is_picture_path, is_picture_type};

    #[test]
    fn takes_the_pictures_that_the_session_inserts_by_type_and_extension() {
        assert!(is_picture_type("image/png") && is_picture_type("IMAGE/GIF"));
        assert!(is_picture_type("image/svg+xml") && !is_picture_type("image/bmp"));
        assert!(!is_picture_type(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        ));
        assert!(is_picture_path(Path::new("/tmp/Chart.JPG")));
        assert!(
            is_picture_path(Path::new("logo.webp")) && !is_picture_path(Path::new("report.docx"))
        );
        assert!(!is_picture_path(Path::new("png")));
        assert_eq!(
            accept_list(),
            "image/png,image/jpeg,image/gif,image/webp,image/svg+xml,.png,.jpg,.jpeg,.gif,.webp,.svg"
        );
    }
}
