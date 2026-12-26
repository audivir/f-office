//! The languages that a number format names in brackets (`[$-409]`, `[$-3010000]`), and the shape
//! that they give the digits of a label.

use crate::params::{CHART_NUMBER_SECTIONS, HEX_RADIX};

/// The digits in which a label writes its numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DigitShape(Option<Script>);

/// The digits of a script: the character at the place of its zero, and whether the script has a
/// zero of its own; without one, a label writes `0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Script {
    zero: char,
    has_zero: bool,
}

/// The digits by the first byte of a language code, from 2: Arabic, extended Arabic, Devanagari,
/// Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam, Thai, Lao, Tibetan,
/// Burmese, Ethiopic, Khmer and Mongolian.
const SCRIPTS: [Script; 18] = [
    whole('\u{0660}'),
    whole('\u{06F0}'),
    whole('\u{0966}'),
    whole('\u{09E6}'),
    whole('\u{0A66}'),
    whole('\u{0AE6}'),
    whole('\u{0B66}'),
    without_zero('\u{0BE6}'),
    whole('\u{0C66}'),
    whole('\u{0CE6}'),
    whole('\u{0D66}'),
    whole('\u{0E50}'),
    whole('\u{0ED0}'),
    whole('\u{0F20}'),
    whole('\u{1040}'),
    without_zero('\u{1368}'),
    whole('\u{17E0}'),
    whole('\u{1810}'),
];

/// A script with ten digits from `zero`.
const fn whole(zero: char) -> Script {
    Script {
        zero,
        has_zero: true,
    }
}

/// A script whose nine digits follow the character `zero`.
const fn without_zero(zero: char) -> Script {
    Script {
        zero,
        has_zero: false,
    }
}

impl DigitShape {
    /// The digits `0` to `9`.
    pub(crate) const PLAIN: Self = Self(None);

    /// The shape that the language code `code` gives, a hexadecimal number whose first byte of
    /// four names the digits; the digits `0` to `9` for a code without one, and for a name.
    fn of(code: &str) -> Self {
        let first = (u32::from_str_radix(code, HEX_RADIX).ok())
            .and_then(|code| code.to_be_bytes().first().copied());
        let script = first
            .and_then(|byte| usize::from(byte).checked_sub(2))
            .and_then(|at| SCRIPTS.get(at).copied());
        Self(script)
    }

    /// Whether the label writes the digits `0` to `9`.
    pub(crate) const fn is_plain(self) -> bool {
        self.0.is_none()
    }

    /// `text` with its digits `0` to `9` in this shape.
    pub(crate) fn shaped(self, text: String) -> String {
        let Some(script) = self.0 else {
            return text;
        };
        let shaped = |ch: char| {
            let digit = ch
                .is_ascii_digit()
                .then(|| u32::from(ch) - u32::from('0'))?;
            (digit > 0 || script.has_zero)
                .then(|| char::from_u32(u32::from(script.zero) + digit))
                .flatten()
        };
        text.chars().map(|ch| shaped(ch).unwrap_or(ch)).collect()
    }
}

/// The digits of each section of a format code that writes numbers.
pub(crate) type SectionDigits = [DigitShape; CHART_NUMBER_SECTIONS];

/// The format code `code` without the languages that it names in brackets (`[$-...]`), outside
/// quotes and escapes, and the digits of its sections. A language with digits of its own gives
/// them to its section and to the sections after it.
pub(crate) fn without_languages(code: &str) -> (String, SectionDigits) {
    let mut rest = code;
    let mut out = String::with_capacity(code.len());
    let mut digits = SectionDigits::default();
    let (mut quoted, mut section) = (false, 0);
    while let Some(ch) = rest.chars().next() {
        let named = rest.strip_prefix("[$-").filter(|_| !quoted);
        if let Some((language, after)) = named.and_then(|named| named.split_once(']')) {
            let given = DigitShape::of(language);
            if !given.is_plain() {
                digits.iter_mut().skip(section).for_each(|own| *own = given);
            }
            rest = after;
            continue;
        }
        quoted ^= ch == '"';
        section += usize::from(ch == ';' && !quoted);
        let escaped = ch == '\\' && !quoted;
        let taken = rest.chars().take(if escaped { 2 } else { 1 });
        let (head, tail) = rest.split_at(taken.map(char::len_utf8).sum());
        out.push_str(head);
        rest = tail;
    }
    (out, digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_languages_out_of_a_code_and_reads_their_digits() {
        for (code, rest, shown) in [
            ("[$-3010000]0", "0", "\u{6F1}\u{6F0}"),
            ("0.0[$-2000000]", "0.0", "\u{661}\u{660}"),
            ("[$-9000000]0", "0", "\u{BE7}0"),
            ("[$-14000000]0", "0", "10"),
            ("[$-409]0", "0", "10"),
            ("[$-xyz]0", "0", "10"),
            (r#""[$-3000000]"0"#, r#""[$-3000000]"0"#, "10"),
            (r"\[$-3000000]0", r"\[$-3000000]0", "10"),
            ("[$€-407]0", "[$€-407]0", "10"),
        ] {
            let (left, [shape, ..]) = without_languages(code);
            assert_eq!(
                (left.as_str(), shape.shaped("10".into()).as_str()),
                (rest, shown),
                "{code}"
            );
        }
    }

    #[test]
    fn gives_the_digits_to_the_section_of_a_language_and_the_later_ones() {
        let plain = |code| without_languages(code).1.map(DigitShape::is_plain);
        assert_eq!(plain("[$-3000000]0;0"), [false; 3]);
        assert_eq!(plain("0;[$-3000000]0;0"), [true, false, false]);
        assert_eq!(plain(r#"0";"[$-3000000]"#), [false; 3]);
    }
}
