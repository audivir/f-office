//! The language table of a layout: each language tag that the text of its runs and paragraph
//! marks takes, kept once, which the glyphs and the item sources name by its identifier.

use std::collections::HashMap;

use crate::item_sources::LanguageId;
use crate::props::RunProps;
use crate::table_slot::TableSlot;

use super::FontSide;

/// The language tags of a layout's text, each with its identifier.
#[derive(Debug, Default)]
pub(crate) struct LanguageTable {
    tags: Vec<Box<str>>,
    ids: HashMap<Box<str>, LanguageId>,
}

impl LanguageTable {
    /// The identifier of the language tag `tag`, which the table adds when it does not hold it
    /// yet; none when the table holds as many tags as an identifier can count.
    pub(crate) fn id(&mut self, tag: &str) -> Option<LanguageId> {
        if let Some(&id) = self.ids.get(tag) {
            return Some(id);
        }
        let id = LanguageId::new(TableSlot::of(self.tags.len())?);
        self.tags.push(tag.into());
        self.ids.insert(tag.into(), id);
        Some(id)
    }

    /// The table's language tags, in the order of their identifiers.
    pub(crate) fn tags(&self) -> Vec<String> {
        self.tags.iter().map(ToString::to_string).collect()
    }
}

/// The language tags that a run names for each kind of its text, as the markup writes them:
/// its Latin text (`w:lang w:val`), its East Asian text (`w:eastAsia`) and its complex script
/// text (`w:bidi`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunTags<'p> {
    /// The tag of the Latin text.
    pub(crate) latin: Option<&'p str>,
    /// The tag of the East Asian text.
    pub(crate) east_asian: Option<&'p str>,
    /// The tag of the complex script text.
    pub(crate) complex: Option<&'p str>,
}

impl<'p> RunTags<'p> {
    /// The tags of a run of the properties `props`.
    pub(crate) fn of(props: &'p RunProps) -> Self {
        Self {
            latin: props.lang.as_deref(),
            east_asian: props.east_asian_lang.as_deref(),
            complex: props.bidi_lang.as_deref(),
        }
    }
}

/// The languages of the text of one run, by the kind of its characters: its Latin text
/// (`w:lang w:val`), its East Asian text (`w:eastAsia`) and its complex script text
/// (`w:bidi`), each the region's language where the run names none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunLanguages {
    latin: Option<LanguageId>,
    east_asian: Option<LanguageId>,
    complex: Option<LanguageId>,
}

impl RunLanguages {
    /// The languages of a run whose text names the tags `tags` in the table `table`, where a
    /// kind of text whose language the run names none takes the region's tag `region`.
    pub(crate) fn of(tags: RunTags<'_>, table: &mut LanguageTable, region: &str) -> Self {
        let mut id = |tag: Option<&str>| table.id(tag.unwrap_or(region));
        Self {
            latin: id(tags.latin),
            east_asian: id(tags.east_asian),
            complex: id(tags.complex),
        }
    }

    /// The language of a character on the font side `side` of a run whose characters all take
    /// its complex script formatting when `all_complex`: the East Asian language on the East
    /// Asian side, the complex script language on the complex script side and for every open
    /// character of such a run, and the Latin language for the others.
    pub(crate) const fn of_side(self, side: FontSide, all_complex: bool) -> Option<LanguageId> {
        match side {
            FontSide::EastAsian => self.east_asian,
            FontSide::ComplexScript => self.complex,
            FontSide::Open if all_complex => self.complex,
            FontSide::HighAnsi | FontSide::Other | FontSide::Open => self.latin,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_each_tag_once_and_gives_a_kind_of_text_without_one_the_region() {
        let mut table = LanguageTable::default();
        let tags = RunTags {
            latin: Some("de-DE"),
            east_asian: None,
            complex: Some("ar-SA"),
        };
        let languages = RunLanguages::of(tags, &mut table, "en-SG");
        assert_eq!(RunLanguages::of(tags, &mut table, "en-SG"), languages);
        assert_eq!(table.tags(), ["de-DE", "en-SG", "ar-SA"]);
        let written = table.tags();
        let tag = |side, all_complex| {
            let id = languages.of_side(side, all_complex)?;
            written.get(id.index()).map(String::as_str)
        };
        assert_eq!(tag(FontSide::HighAnsi, false), Some("de-DE"));
        assert_eq!(tag(FontSide::Open, false), Some("de-DE"));
        assert_eq!(tag(FontSide::EastAsian, false), Some("en-SG"));
        assert_eq!(tag(FontSide::ComplexScript, false), Some("ar-SA"));
        assert_eq!(tag(FontSide::Open, true), Some("ar-SA"));
    }
}
