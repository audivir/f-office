//! The chart text order: the order in which a line of a chart's text that holds Arabic or Hebrew
//! letters is drawn, and the pieces of the line that take the complex script face.
//!
//! Arabic and Hebrew letters run from right to left, Latin letters and the digits of a number,
//! with the separators between its digits, from left to right. A space or another character
//! without a direction takes the direction of the nearest letter before it, or the line's base
//! direction when no letter comes before it, so that a space after a right-to-left word stands
//! with that word. The line's base direction is that of its first letter, or from left to right
//! for rich text whose language is written from left to right. The runs then stand by the levels
//! of the Unicode Bidirectional Algorithm (UAX 9, rule L2).
//!
//! A character of the General Punctuation block, such as an en dash, takes the run's own (Latin)
//! face, also between right-to-left letters, and a space takes the face of the character before
//! it.

use std::ops::Range;

use unicode_bidi::{BidiClass, bidi_class};

use crate::props::ThemeBidiScript;

/// The direction of a character or of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// From left to right.
    Left,
    /// From right to left.
    Right,
}

/// The script of a right-to-left letter, which picks the theme's face for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LetterScript {
    /// Arabic letters (UAX 9 class AL).
    Arabic,
    /// Hebrew and other right-to-left letters (class R).
    Hebrew,
}

impl LetterScript {
    /// The script of `ch`, or `None` for a character that is no right-to-left letter.
    fn of(ch: char) -> Option<Self> {
        match bidi_class(ch) {
            BidiClass::AL => Some(Self::Arabic),
            BidiClass::R => Some(Self::Hebrew),
            _ => None,
        }
    }

    /// The theme's script whose face the letters take, as the language of the script names it.
    pub(super) fn theme_script(self) -> Option<ThemeBidiScript> {
        ThemeBidiScript::of(match self {
            Self::Arabic => "ar",
            Self::Hebrew => "he",
        })
    }
}

/// What a character is for the chart text order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A right-to-left letter of a script.
    RightLetter(LetterScript),
    /// A left-to-right letter, such as a Latin one.
    LeftLetter,
    /// A character of a number: a digit, a separator between two digits, or a terminator
    /// beside a number (UAX 9 rules W4 and W5).
    Number,
    /// A mark that joins the character before it (UAX 9 rule W1).
    Mark,
    /// Any other character: a space, punctuation, or a separator outside a number.
    Neutral,
}

/// A piece of a line in the chart text order: a range of the line's text with one level and one
/// face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    /// The piece's characters, a byte range of the line's text.
    pub(super) range: Range<usize>,
    /// Whether the piece stands from right to left: its level is odd, so its glyphs stand in
    /// the reverse of the text's order and its brackets are mirrored.
    pub(super) reversed: bool,
    /// The script whose complex script face the piece takes, or `None` for a piece in the
    /// run's own (Latin) face.
    pub(super) complex: Option<LetterScript>,
}

/// Whether `ch` is a character of the General Punctuation block (U+2000 to U+206F) other than a
/// space, such as an en dash or a quotation mark of that block.
fn general_punctuation(ch: char) -> bool {
    ('\u{2000}'..='\u{206F}').contains(&ch) && !ch.is_whitespace()
}

/// Whether `lang` names a language that is written from right to left.
fn right_to_left_language(lang: &str) -> bool {
    matches!(
        ThemeBidiScript::of(lang),
        Some(ThemeBidiScript::Complex(
            "Arab" | "Hebr" | "Syrc" | "Thaa" | "Uigh",
            _
        ))
    )
}

/// Whether `text` holds a right-to-left letter, so that it takes the chart text order.
pub(super) fn holds_right_to_left(text: &str) -> bool {
    text.chars().any(|ch| LetterScript::of(ch).is_some())
}

/// The kind of each character of `chars`: numbers joined with their separators and
/// terminators, marks as they come.
fn kinds(chars: &[char]) -> Vec<Kind> {
    let classes: Vec<BidiClass> = chars.iter().map(|&ch| bidi_class(ch)).collect();
    let mut kinds: Vec<Kind> = chars
        .iter()
        .zip(&classes)
        .map(|(&ch, class)| match class {
            BidiClass::L => Kind::LeftLetter,
            BidiClass::EN | BidiClass::AN => Kind::Number,
            BidiClass::NSM => Kind::Mark,
            _ => LetterScript::of(ch).map_or(Kind::Neutral, Kind::RightLetter),
        })
        .collect();
    join_separators(&classes, &mut kinds);
    join_terminators(&classes, &mut kinds);
    kinds
}

/// Makes a separator between two digits (UAX 9 classes ES and CS between EN or AN) a part of
/// the number around it (rule W4).
fn join_separators(classes: &[BidiClass], kinds: &mut [Kind]) {
    let digit = |class: Option<&BidiClass>| matches!(class, Some(BidiClass::EN | BidiClass::AN));
    for at in 1..classes.len() {
        let separator = matches!(classes.get(at), Some(BidiClass::ES | BidiClass::CS));
        if separator
            && digit(classes.get(at - 1))
            && digit(classes.get(at + 1))
            && let Some(kind) = kinds.get_mut(at)
        {
            *kind = Kind::Number;
        }
    }
}

/// Makes each terminator beside a number (class ET, such as a percent sign), and the
/// terminators beside it in turn, a part of the number (rule W5).
fn join_terminators(classes: &[BidiClass], kinds: &mut [Kind]) {
    let terminator = |at: usize| classes.get(at) == Some(&BidiClass::ET);
    for at in 1..kinds.len() {
        if terminator(at)
            && kinds.get(at - 1) == Some(&Kind::Number)
            && let Some(kind) = kinds.get_mut(at)
        {
            *kind = Kind::Number;
        }
    }
    for at in (0..kinds.len().saturating_sub(1)).rev() {
        if terminator(at)
            && kinds.get(at + 1) == Some(&Kind::Number)
            && let Some(kind) = kinds.get_mut(at)
        {
            *kind = Kind::Number;
        }
    }
}

/// Whether `lang`, the language of a run of rich text, names a language that is written from
/// left to right.
fn left_to_right_language(lang: Option<&str>) -> bool {
    lang.is_some_and(|lang| !right_to_left_language(lang) && ThemeBidiScript::of(lang).is_some())
}

/// The line's base direction: from left to right for rich text in a language written from
/// left to right (`latin_run`), else the direction of its first letter, and from left to right
/// without one.
fn base(kinds: &[Kind], latin_run: bool) -> Side {
    if latin_run {
        return Side::Left;
    }
    kinds
        .iter()
        .find_map(|kind| match kind {
            Kind::RightLetter(_) => Some(Side::Right),
            Kind::LeftLetter => Some(Side::Left),
            _ => None,
        })
        .unwrap_or(Side::Left)
}

/// One character of a line with its level and its face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placed {
    level: u8,
    complex: Option<LetterScript>,
}

/// The face of the neutral character `ch` on the side `side` of a line, after the character
/// `before` (`None` at the line's start): the run's own face for a character of the
/// General Punctuation block and in rich text in a language written from left to right
/// (`latin_run`); for a space, the face of the character before it; else, and for a space at
/// the line's start, from right to left the face of the nearest right-to-left letter
/// (`nearest`), and from left to right the run's face.
fn neutral_face(
    ch: char,
    side: Side,
    before: Option<Placed>,
    latin_run: bool,
    nearest: impl FnOnce() -> Option<LetterScript>,
) -> Option<LetterScript> {
    if latin_run || general_punctuation(ch) {
        return None;
    }
    match (side, before) {
        (_, Some(before)) if ch.is_whitespace() => before.complex,
        (Side::Right, _) => nearest(),
        (Side::Left, _) => None,
    }
}

/// The level and the face of each character of `chars`, of the kinds `kinds`, in a line whose
/// base direction is `base`. A right-to-left letter stands at level 1 in its script's face. A
/// left-to-right letter stands at level 0, or 2 in a right-to-left line, in the run's face, and
/// so does a number at level 0; a number at level 2 takes the complex script face of the
/// right-to-left letter nearest to it. A neutral character takes the direction of the nearest
/// letter before it, or the base direction, and its face from [`neutral_face`].
fn placed(chars: &[char], kinds: &[Kind], base: Side, latin_run: bool) -> Vec<Placed> {
    let left_level = match base {
        Side::Left => 0,
        Side::Right => 2,
    };
    let scripts: Vec<Option<LetterScript>> = chars.iter().map(|&ch| LetterScript::of(ch)).collect();
    let nearest = |at: usize| {
        let before = scripts
            .get(..at)
            .and_then(|s| s.iter().rev().find_map(|s| *s));
        before.or_else(|| scripts.get(at..).and_then(|s| s.iter().find_map(|s| *s)))
    };
    let mut side = base;
    let mut out: Vec<Placed> = Vec::with_capacity(kinds.len());
    for (at, (kind, &ch)) in kinds.iter().zip(chars).enumerate() {
        let here = match kind {
            Kind::RightLetter(script) => {
                side = Side::Right;
                Placed {
                    level: 1,
                    complex: Some(*script),
                }
            }
            Kind::LeftLetter => {
                side = Side::Left;
                Placed {
                    level: left_level,
                    complex: None,
                }
            }
            Kind::Number => Placed {
                level: left_level,
                complex: if left_level > 0 { nearest(at) } else { None },
            },
            Kind::Mark => out.last().copied().unwrap_or(Placed {
                level: left_level,
                complex: None,
            }),
            Kind::Neutral => Placed {
                level: match side {
                    Side::Right => 1,
                    Side::Left => left_level,
                },
                complex: neutral_face(ch, side, out.last().copied(), latin_run, || nearest(at)),
            },
        };
        out.push(here);
    }
    out
}

/// The pieces of `text` in the chart text order, from left to right as they are drawn: each a
/// stretch of characters of one level and one face. `lang` is the language of a run of rich
/// text, `None` for a cached text.
pub(super) fn pieces(text: &str, lang: Option<&str>) -> Vec<Piece> {
    let chars: Vec<char> = text.chars().collect();
    let kinds = kinds(&chars);
    let latin_run = left_to_right_language(lang);
    let placed = placed(&chars, &kinds, base(&kinds, latin_run), latin_run);
    let mut pieces: Vec<(Piece, u8)> = Vec::new();
    let mut start = 0;
    for (ch, here) in chars.iter().zip(&placed) {
        let end = start + ch.len_utf8();
        match pieces.last_mut() {
            Some((piece, level)) if *level == here.level && piece.complex == here.complex => {
                piece.range.end = end;
            }
            _ => pieces.push((
                Piece {
                    range: start..end,
                    reversed: here.level % 2 == 1,
                    complex: here.complex,
                },
                here.level,
            )),
        }
        start = end;
    }
    let highest = pieces.iter().map(|(_, level)| *level).max().unwrap_or(0);
    for level in (1..=highest).rev() {
        let mut at = 0;
        while at < pieces.len() {
            if pieces.get(at).is_none_or(|(_, l)| *l < level) {
                at += 1;
                continue;
            }
            let end = pieces
                .get(at..)
                .and_then(|rest| rest.iter().position(|(_, l)| *l < level))
                .map_or(pieces.len(), |len| at + len);
            if let Some(run) = pieces.get_mut(at..end) {
                run.reverse();
            }
            at = end;
        }
    }
    pieces.into_iter().map(|(piece, _)| piece).collect()
}

/// Whether `ch` is a digit of the extended Arabic digits, in which Persian writes its numbers.
pub(super) const fn is_persian_digit(ch: char) -> bool {
    matches!(ch, '\u{06F0}'..='\u{06F9}')
}

/// The label `text`, a number in Persian digits without a right-to-left letter, in the order in
/// which it is drawn from left to right. A number keeps its order, with the separators and the
/// percent sign that belong to it. What stands beside it, such as a minus sign or a bracket,
/// changes sides and is mirrored, up to a letter from left to right, after which the line runs
/// from left to right again until the next number.
pub(super) fn beside_persian_numbers(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut kinds = kinds(&chars);
    // The digits 0 to 9 are text of the format, and run as its letters do.
    for (kind, ch) in kinds.iter_mut().zip(&chars) {
        if ch.is_ascii_digit() {
            *kind = Kind::LeftLetter;
        }
    }
    let mut out = String::with_capacity(text.len());
    // The parts since the last letter, each a number or a character beside one.
    let mut parts: Vec<String> = Vec::new();
    let mut in_number = false;
    let mut after_letter = false;
    let flush = |parts: &mut Vec<String>, out: &mut String| {
        out.extend(parts.drain(..).rev());
    };
    for (&ch, kind) in chars.iter().zip(&kinds) {
        let number = *kind == Kind::Number;
        match (kind, parts.last_mut()) {
            (Kind::LeftLetter, _) => {
                flush(&mut parts, &mut out);
                out.push(ch);
                after_letter = true;
            }
            (Kind::Number, Some(last)) if in_number => last.push(ch),
            (Kind::Number, _) => {
                parts.push(ch.to_string());
                after_letter = false;
            }
            _ if after_letter => out.push(ch),
            _ => parts.push(crate::text::mirror(ch).to_string()),
        }
        in_number = number;
    }
    flush(&mut parts, &mut out);
    out
}

/// For each character of `shown`, the Persian sign whose glyph draws it: a decimal point and a
/// group separator between two Persian digits, and a percent sign after one.
pub(super) fn persian_signs(shown: &str) -> Vec<Option<char>> {
    let chars: Vec<char> = shown.chars().collect();
    let digit = |at: Option<usize>| {
        at.and_then(|at| chars.get(at))
            .is_some_and(|ch| is_persian_digit(*ch))
    };
    let sign = |(at, ch): (usize, &char)| {
        let (before, after) = (digit(at.checked_sub(1)), digit(at.checked_add(1)));
        match ch {
            '.' if before && after => Some('\u{066B}'),
            ',' if before && after => Some('\u{066C}'),
            '%' if before => Some('\u{066A}'),
            _ => None,
        }
    };
    chars.iter().enumerate().map(sign).collect()
}

#[cfg(test)]
mod tests {
    use super::{LetterScript, Piece, beside_persian_numbers, persian_signs, pieces};

    /// The pieces' texts as drawn, each reversed piece in the reverse of its order, with the
    /// script of each piece in the complex script face.
    fn drawn(text: &str, lang: Option<&str>) -> Vec<(String, Option<LetterScript>)> {
        pieces(text, lang)
            .into_iter()
            .map(
                |Piece {
                     range,
                     reversed,
                     complex,
                 }| {
                    let part = text.get(range).unwrap_or_default();
                    let shown = if reversed {
                        part.chars().rev().collect()
                    } else {
                        part.to_owned()
                    };
                    (shown, complex)
                },
            )
            .collect()
    }

    const AR: Option<LetterScript> = Some(LetterScript::Arabic);
    const HE: Option<LetterScript> = Some(LetterScript::Hebrew);

    #[test]
    fn takes_the_persian_signs_beside_persian_digits() {
        let signs = |text| {
            persian_signs(text)
                .into_iter()
                .flatten()
                .collect::<String>()
        };
        assert_eq!(signs("\u{6F1},\u{6F2}.\u{6F3}%"), "\u{66C}\u{66B}\u{66A}");
        assert_eq!(signs("\u{6F1}. %,\u{6F2}"), "");
        assert_eq!(signs("1,2.3%"), "");
    }

    #[test]
    fn puts_signs_and_brackets_beside_persian_numbers_on_the_other_side() {
        for (text, shown) in [
            ("-\u{6F6}\u{6F7}.\u{6F8}", "\u{6F6}\u{6F7}.\u{6F8}-"),
            ("(\u{6F6}\u{6F8})", "(\u{6F6}\u{6F8})"),
            ("(\u{6F6}", "\u{6F6})"),
            ("no 7 \u{6F1}\u{6F2}", "no 7 \u{6F1}\u{6F2}"),
            ("-\u{6F6}\u{6F0}%", "\u{6F6}\u{6F0}%-"),
            (
                "-\u{6F6}.\u{6F8}E+\u{6F0}\u{6F1}",
                "\u{6F6}.\u{6F8}-E+\u{6F0}\u{6F1}",
            ),
            (
                "\u{6F2}\u{6F0}/\u{6F3}/\u{6F1}",
                "\u{6F2}\u{6F0}/\u{6F3}/\u{6F1}",
            ),
        ] {
            assert_eq!(beside_persian_numbers(text), shown);
        }
    }

    #[test]
    fn reverses_a_line_of_right_to_left_words() {
        assert_eq!(drawn("نمو الإنتاج", None), [("جاتنإلا ومن".to_owned(), AR)]);
        assert_eq!(drawn("דוח שנתי", None), [("יתנש חוד".to_owned(), HE)]);
    }

    #[test]
    fn puts_a_number_left_of_the_words_of_a_right_to_left_line() {
        assert_eq!(
            drawn("من 15 إلى 24", None),
            [
                ("24".to_owned(), AR),
                (" ىلإ ".to_owned(), AR),
                ("15".to_owned(), AR),
                (" نم".to_owned(), AR),
            ]
        );
        assert_eq!(
            drawn("نمو 15%", None),
            [("15%".to_owned(), AR), (" ومن".to_owned(), AR)]
        );
        assert_eq!(
            drawn("דוח-שנתי 2024-2023", Some("he-IL")),
            [("2024-2023".to_owned(), HE), (" יתנש-חוד".to_owned(), HE),]
        );
    }

    #[test]
    fn keeps_the_numbers_and_spaces_of_rich_text_in_a_left_to_right_language_in_its_face() {
        assert_eq!(
            drawn("النتائج 2024", Some("en-US")),
            [
                (" ".to_owned(), None),
                ("جئاتنلا".to_owned(), AR),
                ("2024".to_owned(), None),
            ]
        );
        assert_eq!(
            drawn("דוח שנתי", Some("en-US")),
            [
                ("יתנש".to_owned(), HE),
                (" ".to_owned(), None),
                ("חוד".to_owned(), HE),
            ]
        );
        assert_eq!(drawn("2022", None), [("2022".to_owned(), None)]);
    }

    #[test]
    fn draws_general_punctuation_in_the_latin_face_and_a_space_in_the_face_before_it() {
        assert_eq!(
            drawn("شمال – جنوب", None),
            [
                ("بونج".to_owned(), AR),
                (" –".to_owned(), None),
                (" لامش".to_owned(), AR),
            ]
        );
        assert_eq!(
            drawn("الشرق –الغرب", None),
            [
                ("برغلا".to_owned(), AR),
                ("–".to_owned(), None),
                (" قرشلا".to_owned(), AR),
            ]
        );
        assert_eq!(
            drawn("الشمال – (الجنوب)", None),
            [
                (")بونجلا(".to_owned(), AR),
                (" –".to_owned(), None),
                (" لامشلا".to_owned(), AR),
            ]
        );
        assert_eq!(
            drawn("צפון – דרום", None),
            [
                ("םורד".to_owned(), HE),
                (" –".to_owned(), None),
                (" ןופצ".to_owned(), HE),
            ]
        );
    }

    #[test]
    fn puts_a_space_with_the_letter_before_it() {
        assert_eq!(
            drawn("AB الوسط CD", None),
            [
                ("AB ".to_owned(), None),
                (" طسولا".to_owned(), AR),
                ("CD".to_owned(), None),
            ]
        );
        assert_eq!(
            drawn("المجموع Total", None),
            [("Total".to_owned(), None), (" عومجملا".to_owned(), AR)]
        );
        assert_eq!(
            drawn("Total סך הכל", None),
            [("Total ".to_owned(), None), ("לכה ךס".to_owned(), HE)]
        );
    }
}
