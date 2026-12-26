//! The document language: the language of a document's text that its styles name, as a BCP 47
//! language tag in its canonical case, which a tagged PDF of the document states for its whole
//! text.

use f_office_xml::{Document, NodeId};

use crate::ns::W;
use crate::params::{
    LANGUAGE_SUBTAG_FEWEST_LETTERS, REGION_SUBTAG_LETTERS, SCRIPT_SUBTAG_LETTERS,
    SUBTAG_MOST_CHARACTERS,
};

/// The languages of a run properties' `w:lang`, as the part writes them: of its Latin text
/// (`w:val`), of its East Asian text (`w:eastAsia`) and of its complex script text (`w:bidi`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Languages {
    latin: Option<Box<str>>,
    east_asian: Option<Box<str>>,
    complex: Option<Box<str>>,
}

impl Languages {
    /// The languages of the `w:lang` of the run properties `run_properties` (`w:rPr`).
    pub(crate) fn of_run_properties(doc: &Document, run_properties: NodeId) -> Self {
        let Some(lang) = doc.child(run_properties, W, "lang") else {
            return Self::default();
        };
        let attribute = |name| doc.attribute(lang, Some(W), name).map(Box::from);
        Self {
            latin: attribute("val"),
            east_asian: attribute("eastAsia"),
            complex: attribute("bidi"),
        }
    }

    /// These languages over the languages `under`: each of these where it names one, else
    /// the one of `under`.
    #[must_use]
    pub(crate) fn over(self, under: Self) -> Self {
        Self {
            latin: self.latin.or(under.latin),
            east_asian: self.east_asian.or(under.east_asian),
            complex: self.complex.or(under.complex),
        }
    }

    /// The document language that these languages name: the first of the Latin, the East
    /// Asian and the complex script language that is a well-formed language tag, in its
    /// canonical case; none when none is.
    pub(crate) fn document_language(&self) -> Option<String> {
        [&self.latin, &self.east_asian, &self.complex]
            .into_iter()
            .find_map(|language| language.as_deref().and_then(canonical))
    }
}

/// The language tag `tag` (BCP 47) in its canonical case: its language subtag in lowercase, a
/// script subtag of four letters in title case, a region subtag of two letters in uppercase and
/// every other subtag in lowercase. None when `tag` is no well-formed tag of a language: when
/// its first subtag is not a language subtag of letters, as in `x-none` or a hexadecimal
/// language code such as `0409`, or when a subtag is empty, too long or holds another
/// character than a letter or a digit.
fn canonical(tag: &str) -> Option<String> {
    let mut subtags = tag.split('-');
    let language = subtags.next()?;
    let letters = language.bytes().all(|byte| byte.is_ascii_alphabetic());
    let length = LANGUAGE_SUBTAG_FEWEST_LETTERS..=SUBTAG_MOST_CHARACTERS;
    if !letters || !length.contains(&language.len()) {
        return None;
    }
    let mut canonical = language.to_ascii_lowercase();
    // The subtags after a single-character subtag, of an extension or of private use, keep
    // lowercase.
    let mut extension = false;
    for subtag in subtags {
        let characters = subtag.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if !characters || subtag.is_empty() || subtag.len() > SUBTAG_MOST_CHARACTERS {
            return None;
        }
        let alphabetic = subtag.bytes().all(|byte| byte.is_ascii_alphabetic());
        canonical.push('-');
        if extension || !alphabetic {
            canonical.push_str(&subtag.to_ascii_lowercase());
        } else if subtag.len() == SCRIPT_SUBTAG_LETTERS {
            let (first, rest) = subtag.split_at(1);
            canonical.push_str(&first.to_ascii_uppercase());
            canonical.push_str(&rest.to_ascii_lowercase());
        } else if subtag.len() == REGION_SUBTAG_LETTERS {
            canonical.push_str(&subtag.to_ascii_uppercase());
        } else {
            canonical.push_str(&subtag.to_ascii_lowercase());
        }
        extension = extension || subtag.len() == 1;
    }
    Some(canonical)
}

#[cfg(test)]
mod tests {
    use super::{Languages, canonical};

    fn languages(
        latin: Option<&str>,
        east_asian: Option<&str>,
        complex: Option<&str>,
    ) -> Languages {
        Languages {
            latin: latin.map(Box::from),
            east_asian: east_asian.map(Box::from),
            complex: complex.map(Box::from),
        }
    }

    #[test]
    fn writes_each_subtag_in_its_canonical_case() {
        assert_eq!(canonical("en-us").as_deref(), Some("en-US"));
        assert_eq!(canonical("TR-tr").as_deref(), Some("tr-TR"));
        assert_eq!(canonical("zh-hans-cn").as_deref(), Some("zh-Hans-CN"));
        assert_eq!(canonical("tzm-ARAB-ma").as_deref(), Some("tzm-Arab-MA"));
        assert_eq!(canonical("es-419").as_deref(), Some("es-419"));
        assert_eq!(canonical("sl-ROZAJ").as_deref(), Some("sl-rozaj"));
        assert_eq!(canonical("en-a-BC").as_deref(), Some("en-a-bc"));
        assert_eq!(canonical("de").as_deref(), Some("de"));
    }

    #[test]
    fn refuses_a_tag_that_names_no_language() {
        for tag in [
            "x-none",
            "0409",
            "",
            "en-",
            "en--US",
            "e",
            "en-US!",
            "toolonglanguage",
        ] {
            assert_eq!(canonical(tag), None, "{tag}");
        }
    }

    #[test]
    fn takes_the_latin_language_first_then_the_east_asian_then_the_complex_script_one() {
        let all = languages(Some("en-US"), Some("zh-CN"), Some("ar-SA"));
        assert_eq!(all.document_language().as_deref(), Some("en-US"));
        let no_latin = languages(Some("x-none"), Some("zh-cn"), Some("ar-SA"));
        assert_eq!(no_latin.document_language().as_deref(), Some("zh-CN"));
        let complex_only = languages(None, None, Some("he-IL"));
        assert_eq!(complex_only.document_language().as_deref(), Some("he-IL"));
        assert_eq!(Languages::default().document_language(), None);
    }

    #[test]
    fn a_language_of_the_upper_level_wins_over_the_lower_one_where_it_names_one() {
        let style = languages(Some("tr-TR"), None, None);
        let defaults = languages(Some("en-US"), Some("ja-JP"), None);
        let merged = style.over(defaults);
        assert_eq!(merged, languages(Some("tr-TR"), Some("ja-JP"), None));
    }
}
