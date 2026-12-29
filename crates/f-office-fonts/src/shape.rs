//! The glyphs of a text by the font's OpenType layout tables (`GSUB` and `GPOS`).
//!
//! This module is the only place that names the shaping crate. Layout and the outputs see
//! [`ShapeRequest`], [`ShapedGlyph`] and [`ShapeFailure`] only.

use std::fmt;

use harfrust::{Buffer, Direction, Feature, Language, Script, ShapeOptions, ShaperFont, Tag};
use skrifa::font::Font;
use skrifa::raw::TableProvider;
use skrifa::raw::types::Tag as TableTag;

use crate::face::Face;
use crate::{FontDb, FontId};

/// The tag of the Thai script in a face's layout tables.
const THAI_TABLE_SCRIPT: TableTag = TableTag::new(b"thai");

/// Declarative descriptor for one shaped writing system.
struct ScriptSpec {
    script: ShapedScript,
    harfrust: Script,
    direction: ShapeDirection,
    needs_dictionary_breaks: bool,
    ranges: &'static [(char, char)],
    excluded: &'static [(char, char)],
}

/// Fallback specification for Latin combining-mark clusters (not matched by [`ShapedScript::of`]
/// so plain ASCII runs stay on the fast cmap path).
const LATIN_SPEC: ScriptSpec = ScriptSpec {
    script: ShapedScript::Latin,
    harfrust: Script::LATIN,
    direction: ShapeDirection::LeftToRight,
    needs_dictionary_breaks: false,
    ranges: &[],
    excluded: &[],
};

/// Specification for emoji sequences (ZWJ ligatures, Fitzpatrick modifiers, regional flags,
/// keycaps, and variation-selector-16 clusters), grouped explicitly by callers.
const EMOJI_SPEC: ScriptSpec = ScriptSpec {
    script: ShapedScript::Emoji,
    harfrust: Script::COMMON,
    direction: ShapeDirection::LeftToRight,
    needs_dictionary_breaks: false,
    ranges: &[],
    excluded: &[],
};

/// Declarative table of all complex scripts routed through OpenType layout tables.
const SCRIPT_SPECS: &[ScriptSpec] = &[
    ScriptSpec {
        script: ShapedScript::Hebrew,
        harfrust: Script::HEBREW,
        direction: ShapeDirection::RightToLeft,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0591}', '\u{05F4}'), ('\u{FB1D}', '\u{FB4F}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Arabic,
        harfrust: Script::ARABIC,
        direction: ShapeDirection::RightToLeft,
        needs_dictionary_breaks: false,
        ranges: &[
            ('\u{0610}', '\u{06FF}'),
            ('\u{0750}', '\u{077F}'),
            ('\u{08A0}', '\u{08FF}'),
            ('\u{FB50}', '\u{FDCF}'),
            ('\u{FDF0}', '\u{FDFB}'),
            ('\u{FE70}', '\u{FEFC}'),
            ('\u{200C}', '\u{200D}'),
        ],
        // Punctuation, number signs and digits of the Arabic block.
        excluded: &[
            ('\u{0600}', '\u{060F}'),
            ('\u{061B}', '\u{061F}'),
            ('\u{0660}', '\u{066D}'),
            ('\u{06D4}', '\u{06D4}'),
            ('\u{06DD}', '\u{06DD}'),
            ('\u{06F0}', '\u{06F9}'),
        ],
    },
    ScriptSpec {
        script: ShapedScript::Devanagari,
        harfrust: Script::DEVANAGARI,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[
            ('\u{0900}', '\u{0963}'),
            ('\u{0971}', '\u{097F}'),
            ('\u{A8E0}', '\u{A8FF}'),
        ],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Bengali,
        harfrust: Script::BENGALI,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0980}', '\u{09E3}'), ('\u{09F0}', '\u{09FE}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Gurmukhi,
        harfrust: Script::GURMUKHI,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0A01}', '\u{0A5E}'), ('\u{0A70}', '\u{0A76}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Gujarati,
        harfrust: Script::GUJARATI,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0A81}', '\u{0AE3}'), ('\u{0AF0}', '\u{0AFF}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Oriya,
        harfrust: Script::ORIYA,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0B01}', '\u{0B63}'), ('\u{0B70}', '\u{0B77}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Tamil,
        harfrust: Script::TAMIL,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0B82}', '\u{0BD7}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Telugu,
        harfrust: Script::TELUGU,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0C00}', '\u{0C63}'), ('\u{0C77}', '\u{0C7F}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Kannada,
        harfrust: Script::KANNADA,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0C80}', '\u{0CE3}'), ('\u{0CF1}', '\u{0CF3}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Malayalam,
        harfrust: Script::MALAYALAM,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0D00}', '\u{0D63}'), ('\u{0D70}', '\u{0D7F}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Sinhala,
        harfrust: Script::SINHALA,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0D81}', '\u{0DF4}')],
        excluded: &[('\u{0DE6}', '\u{0DEF}')],
    },
    ScriptSpec {
        script: ShapedScript::Tibetan,
        harfrust: Script::TIBETAN,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: false,
        ranges: &[('\u{0F00}', '\u{0F1F}'), ('\u{0F35}', '\u{0FBC}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Thai,
        harfrust: Script::THAI,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: true,
        ranges: &[('\u{0E01}', '\u{0E3A}'), ('\u{0E40}', '\u{0E5B}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Lao,
        harfrust: Script::LAO,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: true,
        ranges: &[('\u{0E81}', '\u{0EDF}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Khmer,
        harfrust: Script::KHMER,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: true,
        ranges: &[('\u{1780}', '\u{17FF}'), ('\u{19E0}', '\u{19FF}')],
        excluded: &[],
    },
    ScriptSpec {
        script: ShapedScript::Myanmar,
        harfrust: Script::MYANMAR,
        direction: ShapeDirection::LeftToRight,
        needs_dictionary_breaks: true,
        ranges: &[
            ('\u{1000}', '\u{109F}'),
            ('\u{A9E0}', '\u{A9FF}'),
            ('\u{AA60}', '\u{AA7F}'),
        ],
        excluded: &[],
    },
];

fn in_ranges(ch: char, ranges: &[(char, char)]) -> bool {
    ranges
        .iter()
        .any(|&(start, end)| (start..=end).contains(&ch))
}

/// Whether `ch` is a Unicode combining diacritical mark that attaches to a preceding Latin,
/// Cyrillic, or Greek base character via OpenType `GPOS`/`GSUB`.
#[must_use]
pub fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

/// A script whose text goes through the font's layout tables. The set is closed: a
/// character of no listed script keeps the glyph that the font's character map gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ShapedScript {
    /// The Arabic script: its letters and marks in the blocks Arabic, Arabic Supplement,
    /// Arabic Extended-A and the two blocks of presentation forms.
    Arabic,
    /// The Devanagari script: its letters, vowel signs and marks in the blocks Devanagari and
    /// Devanagari Extended, which the font's tables join into conjuncts, half forms and the
    /// reph, and whose vowel signs they move before or over their consonants.
    Devanagari,
    /// The Hebrew script, including `niqqud` vowel points, `dagesh`, and cantillation marks.
    Hebrew,
    /// The Bengali (Bangla) script.
    Bengali,
    /// The Gurmukhi (Punjabi) script.
    Gurmukhi,
    /// The Gujarati script.
    Gujarati,
    /// The Oriya (Odia) script.
    Oriya,
    /// The Tamil script.
    Tamil,
    /// The Telugu script.
    Telugu,
    /// The Kannada script.
    Kannada,
    /// The Malayalam script.
    Malayalam,
    /// The Sinhala script.
    Sinhala,
    /// The Tibetan script.
    Tibetan,
    /// The Thai script.
    Thai,
    /// The Lao script.
    Lao,
    /// The Khmer script.
    Khmer,
    /// The Myanmar (Burmese) script.
    Myanmar,
    /// Latin, Cyrillic, or Greek base characters followed by combining diacritical marks.
    Latin,
    /// Emoji clusters (ZWJ sequences, Fitzpatrick modifiers, regional indicator flags, keycaps,
    /// and emoji presentation sequences).
    Emoji,
}

impl ShapedScript {
    fn spec(self) -> &'static ScriptSpec {
        if self == Self::Emoji {
            return &EMOJI_SPEC;
        }
        SCRIPT_SPECS
            .iter()
            .find(|spec| spec.script == self)
            .unwrap_or(&LATIN_SPEC)
    }

    /// The script of a character that goes through the layout tables, or nothing.
    ///
    /// Spaces, digits, script-neutral punctuation, and simple Latin/Cyrillic/Greek letters return
    /// `None` so simple runs stay on the fast cmap path. Zero-width joiner and non-joiner return
    /// `Some(ShapedScript::Arabic)` when standing alone; callers may extend a preceding shaped
    /// script stretch across them.
    #[must_use]
    pub fn of(ch: char) -> Option<Self> {
        // Fast path: basic ASCII and Latin-1 never require complex script shaping on their own.
        if ch <= '\u{0590}' {
            return None;
        }
        for spec in SCRIPT_SPECS {
            if in_ranges(ch, spec.ranges) && !in_ranges(ch, spec.excluded) {
                return Some(spec.script);
            }
        }
        None
    }

    /// The direction in which text of the script reads.
    #[must_use]
    pub fn direction(self) -> ShapeDirection {
        self.spec().direction
    }

    /// Whether words of this script have no inter-word spaces and require dictionary/LSTM line
    /// breaking.
    #[must_use]
    pub fn needs_dictionary_breaks(self) -> bool {
        self.spec().needs_dictionary_breaks
    }

    /// The script for the shaping crate.
    fn script(self) -> Script {
        self.spec().harfrust
    }

    /// The script for the shaping crate of a text of this script in the face `font`. Thai text
    /// in a face whose `GSUB` and `GPOS` tables hold no Thai script goes to the shaper as text
    /// of no script. The shaper then applies the face's own rules of the script that it finds,
    /// to the text as it stands: it splits no SARA AM that no rule of the face splits, and moves
    /// no NIKHAHIT before a tone mark. A face with a Thai script gets the shaping of Thai text.
    fn script_in(self, font: &Font) -> Script {
        if self == Self::Thai && !has_layout_script(font, THAI_TABLE_SCRIPT) {
            return Script::COMMON;
        }
        self.script()
    }
}

/// Whether the `GSUB` or the `GPOS` table of a face holds a script of the tag `tag`.
fn has_layout_script(font: &Font, tag: TableTag) -> bool {
    let tables = font.tables();
    let lists = [
        tables
            .gsub()
            .ok()
            .and_then(|table| table.script_list().ok()),
        tables
            .gpos()
            .ok()
            .and_then(|table| table.script_list().ok()),
    ];
    lists.iter().flatten().any(|list| {
        list.script_records()
            .iter()
            .any(|record| record.script_tag() == tag)
    })
}

/// The direction in which a shaped text reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShapeDirection {
    /// From left to right.
    LeftToRight,
    /// From right to left.
    RightToLeft,
}

/// A text to shape with one face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapeRequest<'a> {
    /// The characters, in the order of the text.
    pub text: &'a str,
    /// The script of the characters.
    pub script: ShapedScript,
    /// The direction in which the text reads.
    pub direction: ShapeDirection,
    /// The language tag of the text, such as `fa-IR`, when it has one. A font can hold
    /// other glyphs for a language.
    pub language: Option<&'a str>,
    /// The characters just around the text, which choose the joining forms of its first and
    /// last letters.
    pub context: ShapeContext<'a>,
}

/// The characters just before and just after a text to shape, in the order of the text. The
/// shaper reads them only to choose the joining forms of the text's first and last letters, so
/// that a word whose letters lie in two texts keeps them joined; no glyph stands for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShapeContext<'a> {
    /// The characters just before the text.
    pub before: &'a str,
    /// The characters just after the text.
    pub after: &'a str,
}

impl<'a> ShapeContext<'a> {
    /// The characters `before` and `after` a text.
    #[must_use]
    pub const fn new(before: &'a str, after: &'a str) -> Self {
        Self { before, after }
    }
}

/// One glyph of a shaped text, in font units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapedGlyph {
    /// The glyph ID in the font.
    pub glyph: u32,
    /// How far the line goes on after the glyph.
    pub advance: i32,
    /// Where the glyph's origin lies from its place in the line: to the right and up.
    pub offset: (i32, i32),
    /// The byte index in [`ShapeRequest::text`] of the first character that the glyph
    /// stands for. Glyphs of one group of characters share the index.
    pub cluster: usize,
}

/// Why a text has no shaped glyphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ShapeFailure {
    /// The caller has no shaper.
    NoShaper,
    /// The database has no face of that ID.
    UnknownFace,
    /// The shaper refused the text or the face.
    Refused,
}

impl fmt::Display for ShapeFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoShaper => "no shaper is available",
            Self::UnknownFace => "the face is not in the font database",
            Self::Refused => "the shaper refused the text or the face",
        })
    }
}

impl std::error::Error for ShapeFailure {}

impl FontDb {
    /// Returns the glyphs of a text by the layout tables of a face, in the order of the
    /// text: the first glyph stands for the first characters, also in a text that reads
    /// from right to left. The caller orders a line.
    ///
    /// # Errors
    ///
    /// Returns the cause when the face is unknown or when the shaper refuses the text or the
    /// face. The caller then draws the characters with the glyphs of the font's character
    /// map. A face without a `GSUB` and a `GPOS` table is no failure: the shaper then gives
    /// an Arabic letter the glyph of its presentation-form character, when the font has it.
    pub fn shape(
        &self,
        id: FontId,
        request: &ShapeRequest<'_>,
    ) -> Result<Vec<ShapedGlyph>, ShapeFailure> {
        let font = self
            .face(id)
            .and_then(Face::font)
            .ok_or(ShapeFailure::UnknownFace)?;
        let script = request.script.script_in(font);
        let font = ShaperFont::new(font);
        let mut buffer = Buffer::new();
        buffer.push_str(request.text);
        buffer.set_direction(match request.direction {
            ShapeDirection::LeftToRight => Direction::LeftToRight,
            ShapeDirection::RightToLeft => Direction::RightToLeft,
        });
        buffer.set_script(Some(script));
        buffer.set_language(request.language.and_then(Language::new));
        buffer.set_pre_context(request.context.before);
        buffer.set_post_context(request.context.after);
        let disable_kern = [Feature::new(Tag::new(b"kern"), 0, ..)];
        let options = if matches!(
            request.script,
            ShapedScript::Hebrew | ShapedScript::Latin | ShapedScript::Thai | ShapedScript::Lao
        ) {
            ShapeOptions::new().features(&disable_kern)
        } else {
            ShapeOptions::new()
        };
        harfrust::shape(&font, &mut buffer, options).map_err(|_| ShapeFailure::Refused)?;
        if !buffer.allocation_successful() {
            return Err(ShapeFailure::Refused);
        }
        let mut glyphs: Vec<ShapedGlyph> = buffer
            .glyph_infos()
            .iter()
            .zip(buffer.glyph_positions())
            .map(|(info, position)| ShapedGlyph {
                glyph: info.glyph_id,
                advance: position.x_advance,
                offset: (position.x_offset, position.y_offset),
                cluster: usize::try_from(info.cluster).unwrap_or(usize::MAX),
            })
            .collect();
        // The shaper gives a right-to-left text from the left of the line.
        if request.direction == ShapeDirection::RightToLeft {
            glyphs.reverse();
        }
        Ok(glyphs)
    }
}

#[cfg(test)]
mod thai_tests;

#[cfg(test)]
mod tests {
    use super::{
        ShapeContext, ShapeDirection, ShapeFailure, ShapeRequest, ShapedScript, is_combining_mark,
    };
    use crate::tests::CARLITO;
    use crate::{FontDb, FontId};

    fn request(text: &str, direction: ShapeDirection) -> ShapeRequest<'_> {
        ShapeRequest {
            text,
            script: ShapedScript::Arabic,
            direction,
            language: None,
            context: ShapeContext::default(),
        }
    }

    /// Carlito with the tables of `tags` renamed, so that the font seems to lack them.
    fn without_tables(tags: &[&[u8; 4]]) -> Vec<u8> {
        let mut data = CARLITO.to_vec();
        let count = usize::from(u16::from_be_bytes([data[4], data[5]]));
        for record in 0..count {
            let at = 12 + record * 16;
            if tags.iter().any(|tag| data[at..at + 4] == tag[..]) {
                data[at..at + 4].copy_from_slice(b"zzzz");
            }
        }
        data
    }

    #[test]
    fn maps_complex_script_characters_to_their_shaped_script() {
        let arabic = [
            'ب', 'ـ', '\u{064E}', 'پ', '\u{FE8F}', '\u{200D}', '\u{200C}',
        ];
        assert!(
            arabic
                .into_iter()
                .all(|ch| ShapedScript::of(ch) == Some(ShapedScript::Arabic))
        );
        let unshaped = [' ', '7', '٧', '۷', '،', '؟', 'a', '-', '\u{200F}', '।', '१'];
        assert!(
            unshaped
                .into_iter()
                .all(|ch| ShapedScript::of(ch).is_none())
        );
        assert!(is_combining_mark('\u{0301}') && is_combining_mark('\u{0323}'));
        assert!(!is_combining_mark('e'));
    }

    #[test]
    fn maps_hebrew_indic_and_tibetan_scripts_with_directions() {
        let samples = [
            ('क', ShapedScript::Devanagari, ShapeDirection::LeftToRight),
            ('א', ShapedScript::Hebrew, ShapeDirection::RightToLeft),
            (
                '\u{05B8}',
                ShapedScript::Hebrew,
                ShapeDirection::RightToLeft,
            ),
            ('ব', ShapedScript::Bengali, ShapeDirection::LeftToRight),
            ('ਪ', ShapedScript::Gurmukhi, ShapeDirection::LeftToRight),
            ('ગ', ShapedScript::Gujarati, ShapeDirection::LeftToRight),
            ('ଓ', ShapedScript::Oriya, ShapeDirection::LeftToRight),
            ('த', ShapedScript::Tamil, ShapeDirection::LeftToRight),
            ('త', ShapedScript::Telugu, ShapeDirection::LeftToRight),
            ('ಕ', ShapedScript::Kannada, ShapeDirection::LeftToRight),
            ('മ', ShapedScript::Malayalam, ShapeDirection::LeftToRight),
            ('ස', ShapedScript::Sinhala, ShapeDirection::LeftToRight),
            ('བ', ShapedScript::Tibetan, ShapeDirection::LeftToRight),
            ('ก', ShapedScript::Thai, ShapeDirection::LeftToRight),
            ('ກ', ShapedScript::Lao, ShapeDirection::LeftToRight),
            ('ក', ShapedScript::Khmer, ShapeDirection::LeftToRight),
            ('က', ShapedScript::Myanmar, ShapeDirection::LeftToRight),
        ];
        for (ch, script, dir) in samples {
            assert_eq!(ShapedScript::of(ch), Some(script), "{ch:?}");
            assert_eq!(script.direction(), dir, "{script:?}");
            let needs_dict = matches!(
                script,
                ShapedScript::Thai
                    | ShapedScript::Lao
                    | ShapedScript::Khmer
                    | ShapedScript::Myanmar
            );
            assert_eq!(script.needs_dictionary_breaks(), needs_dict, "{script:?}");
        }
        assert_eq!(ShapedScript::of('\u{0E3F}'), None);
    }

    #[test]
    fn gives_the_glyphs_in_the_order_of_the_text_in_both_directions() {
        let mut db = FontDb::new();
        let id = db.add_font(CARLITO.to_vec()).unwrap()[0];
        let ids = ['o', 'x'].map(|ch| db.glyph_id(id, ch).unwrap());
        for direction in [ShapeDirection::LeftToRight, ShapeDirection::RightToLeft] {
            let glyphs = db.shape(id, &request("ox", direction)).unwrap();
            assert_eq!(glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), ids);
            assert_eq!(glyphs.iter().map(|g| g.cluster).collect::<Vec<_>>(), [0, 1]);
            assert!(glyphs.iter().all(|g| g.advance > 0 && g.offset == (0, 0)));
        }
    }

    #[test]
    fn shapes_a_face_without_layout_tables_by_its_character_map() {
        let mut db = FontDb::new();
        let bare = db.add_font(without_tables(&[b"GSUB", b"GPOS"])).unwrap()[0];
        let ids = ['o', 'x'].map(|ch| db.glyph_id(bare, ch).unwrap());
        let glyphs = db
            .shape(bare, &request("ox", ShapeDirection::RightToLeft))
            .unwrap();
        assert_eq!(glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn says_why_a_text_has_no_shaped_glyphs() {
        let db = FontDb::new();
        let text = request("ox", ShapeDirection::LeftToRight);
        let unknown = FontId::from_index(7);
        assert_eq!(db.shape(unknown, &text), Err(ShapeFailure::UnknownFace));
        assert_eq!(
            ShapeFailure::UnknownFace.to_string(),
            "the face is not in the font database"
        );
    }
}
