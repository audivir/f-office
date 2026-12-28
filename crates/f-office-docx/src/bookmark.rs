//! Case-insensitive Word bookmark names.
//!
//! Word matches bookmark names without regard to Unicode case across `PAGEREF`, `REF` (text and
//! number), `HYPERLINK \l`, `TOC`, and formula fields.

use std::hash::{Hash, Hasher};

/// A Word bookmark name compared and hashed without regard to Unicode case (`to_lowercase`),
/// while retaining its original spelling for callers such as `LaidOut::bookmark_pages`.
#[derive(Clone, Debug)]
pub(crate) struct BookmarkKey {
    original: String,
    folded: String,
}

impl BookmarkKey {
    /// Wraps `name` as a case-insensitive bookmark key.
    #[must_use]
    pub(crate) fn new(name: &str) -> Self {
        Self {
            original: name.to_owned(),
            folded: name.to_lowercase(),
        }
    }

    /// Consumes the key and returns the original spelling passed to [`Self::new`].
    #[must_use]
    pub(crate) fn into_original(self) -> String {
        self.original
    }
}

impl PartialEq for BookmarkKey {
    fn eq(&self, other: &Self) -> bool {
        self.folded == other.folded
    }
}

impl Eq for BookmarkKey {}

impl Hash for BookmarkKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.folded.hash(state);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::BookmarkKey;

    #[test]
    fn folds_ascii_and_unicode_bookmark_names_while_preserving_original() {
        let mut pages = HashMap::new();
        for (name, page) in [
            ("TotalMark", "2"),
            ("Übersicht", "3"),
            ("Раздел", "4"),
            ("Αλφα", "5"),
        ] {
            pages.insert(BookmarkKey::new(name), page);
        }

        for (query, expected) in [
            ("totalmark", Some(&"2")),
            ("TOTALMARK", Some(&"2")),
            ("übersicht", Some(&"3")),
            ("ÜBERSICHT", Some(&"3")),
            ("раздел", Some(&"4")),
            ("αλφα", Some(&"5")),
            ("missing", None),
        ] {
            assert_eq!(pages.get(&BookmarkKey::new(query)), expected, "{query}");
        }

        assert_eq!(BookmarkKey::new("TotalMark").into_original(), "TotalMark");
    }
}
