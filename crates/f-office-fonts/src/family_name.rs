//! Font family names and the one way to compare them.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};

/// A font family name as a document, a font file or a target's font listing writes it.
///
/// Two names name the same family when they differ at most in the case of ASCII letters. Word
/// finds an installed font, a stand-in, a family that the target lacks, a symbol font and a font
/// table entry whose name differs from the run's font name so, and it does not fold any other
/// letter, such as the full-width Latin capitals of `ＭＳ ゴシック`. `Eq`, `Hash` and
/// [`FamilyName::cmp_name`] follow that comparison, and F-Office compares family names
/// exclusively through `FamilyName`. The name
/// keeps its own case for warnings and output.
#[derive(Clone, Debug)]
pub struct FamilyName(Cow<'static, str>);

impl FamilyName {
    /// The family name `name`, as written.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self(Cow::Owned(name.into()))
    }

    /// The family name `name` of a table of the code, as written.
    #[must_use]
    pub const fn from_static(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    /// The name as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `name` names this family.
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.0.eq_ignore_ascii_case(name)
    }

    /// Whether this is a hidden family: a family of a system's own use that a font list does
    /// not offer and that never stands in for another, such as the faces whose names start with
    /// a dot, which macOS keeps for its own interface, and the last-resort face (`LastResort`),
    /// which draws one box for each character that no other face has.
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        let name = self.0.trim();
        name.starts_with('.')
            || LAST_RESORT
                .iter()
                .any(|last| name.eq_ignore_ascii_case(last))
    }

    /// How this family sorts against the family that `name` names: by the bytes of the names
    /// with ASCII letters in lower case, so that a list sorted by it can be searched for a name
    /// as written.
    #[must_use]
    pub fn cmp_name(&self, name: &str) -> Ordering {
        folded(&self.0).cmp(folded(name))
    }
}

/// The names of the last-resort face, a hidden family ([`FamilyName::is_hidden`]) whose name
/// starts with a dot in the newer systems.
const LAST_RESORT: [&str; 2] = ["LastResort", "Last Resort"];

/// The bytes of a name with ASCII letters in lower case, which `Hash` and
/// [`FamilyName::cmp_name`] read.
fn folded(name: &str) -> impl Iterator<Item = u8> + '_ {
    name.bytes().map(|byte| byte.to_ascii_lowercase())
}

impl PartialEq for FamilyName {
    fn eq(&self, other: &Self) -> bool {
        self.is(&other.0)
    }
}

impl Eq for FamilyName {}

impl PartialOrd for FamilyName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Family names sort as [`FamilyName::cmp_name`] sorts them, which agrees with `Eq`: two names
/// that name one family are equal in the order.
impl Ord for FamilyName {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cmp_name(&other.0)
    }
}

impl Hash for FamilyName {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for byte in folded(&self.0) {
            state.write_u8(byte);
        }
        // A byte that UTF-8 never holds ends the name, as `str` ends its own hash.
        state.write_u8(0xff);
    }
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;
    use std::collections::HashSet;

    use super::FamilyName;

    #[test]
    fn sorts_names_as_it_compares_them() {
        let courier = FamilyName::from_static("Courier New");
        assert_eq!(
            courier.cmp(&FamilyName::new("COURIER NEW")),
            Ordering::Equal
        );
        assert!(FamilyName::new("arial") < courier);
        assert!(courier < FamilyName::new("Times New Roman"));
        // Only ASCII letters fold: a full-width capital sorts by its own bytes.
        assert_ne!(
            FamilyName::new("ＭＳ").cmp(&FamilyName::new("ｍｓ")),
            Ordering::Equal
        );
    }

    #[test]
    fn names_one_family_in_any_case_of_ascii_letters() {
        let courier = FamilyName::from_static("Courier New");
        for other in ["courier new", "COURIER NEW", "cOURIER nEW"] {
            assert_eq!(courier, FamilyName::new(other), "{other}");
            assert!(courier.is(other), "{other}");
        }
    }

    #[test]
    fn names_no_family_whose_name_differs_in_more_than_case() {
        let courier = FamilyName::from_static("Courier New");
        assert_ne!(courier, FamilyName::new("Courier"));
        assert_ne!(courier, FamilyName::new("Courier New "));
        assert!(FamilyName::new("Times New Roman").is("times new roman"));
        assert!(!FamilyName::new("Arial").is("Arial Narrow"));
        assert!(!FamilyName::new("Arial").is("Arail"));
    }

    #[test]
    fn hides_the_dot_families_and_the_last_resort_face_only() {
        for hidden in [
            ".SF NS",
            " .LastResort",
            "LastResort",
            "last resort",
            ".Aqua Kana",
        ] {
            assert!(FamilyName::new(hidden).is_hidden(), "{hidden}");
        }
        for shown in [
            "Times New Roman",
            "Last Resort Sans",
            "Resort",
            "Dot.Font",
            "",
        ] {
            assert!(!FamilyName::new(shown).is_hidden(), "{shown}");
        }
    }

    #[test]
    fn folds_no_letter_outside_ascii() {
        // Word draws `ｍｓ ゴシック` with another font than `ＭＳ ゴシック` (MS Gothic).
        let gothic = FamilyName::from_static("ＭＳ ゴシック");
        assert!(!gothic.is("ｍｓ ゴシック"));
        assert_ne!(gothic, FamilyName::new("ｍｓ ゴシック"));
        assert!(!FamilyName::new("ÉCOLE").is("école"));
        assert!(FamilyName::new("ÉCOLE").is("École"));
    }

    #[test]
    fn hashes_and_orders_as_it_compares() {
        let names: HashSet<FamilyName> = ["Arial", "arial", "ARIAL", "Arial Narrow"]
            .into_iter()
            .map(FamilyName::new)
            .collect();
        assert_eq!(names.len(), 2);
        let mut sorted: Vec<FamilyName> = ["b", "A", "a", "C"]
            .into_iter()
            .map(FamilyName::new)
            .collect();
        sorted.sort_by(|a, b| a.cmp_name(b.as_str()));
        sorted.dedup();
        let written: Vec<&str> = sorted.iter().map(FamilyName::as_str).collect();
        assert_eq!(written, ["A", "b", "C"]);
        assert!(sorted.binary_search_by(|probe| probe.cmp_name("B")).is_ok());
        assert!(
            sorted
                .binary_search_by(|probe| probe.cmp_name("d"))
                .is_err()
        );
    }

    #[test]
    fn keeps_the_name_as_written() {
        let name = FamilyName::new("arial");
        assert_eq!(name.as_str(), "arial");
        assert_eq!(name, FamilyName::from_static("Arial"));
    }
}
