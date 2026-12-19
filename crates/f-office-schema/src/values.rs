//! The values of the simple types: whether a value of an attribute or of an element's text is
//! one that its type allows, by the lexical forms of the types of XML Schema and by the facets
//! of the schemas, and the words that say which values a type allows.

use crate::model::{Builtin, Facet, Limit, Simple, SimpleForm, SimpleId};
use crate::pattern;
use crate::tables::SIMPLE;
use std::cmp::Ordering;

/// The most values of an enumeration that the words of a type name.
const LISTED_VALUES: usize = 12;

/// How a type treats the white space of a value before it reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Space {
    /// It keeps every character.
    Preserve,
    /// It drops leading and trailing white space and joins inner runs of it to one space.
    Collapse,
}

/// Whether `value` is a value of the simple type `id`.
pub(crate) fn allows(id: SimpleId, value: &str) -> bool {
    let Some(simple) = simple(id) else {
        return true;
    };
    let collapsed;
    let value = if space(id) == Space::Collapse {
        collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
        collapsed.as_str()
    } else {
        value
    };
    let strict = match &simple.form {
        SimpleForm::Builtin(builtin) => lexical(*builtin, value),
        SimpleForm::Restriction { base, facets } => {
            allows(*base, value) && facets.iter().all(|facet| holds(facet, *base, value))
        }
        SimpleForm::Union(members) => members.iter().any(|member| allows(*member, value)),
        SimpleForm::List(item) => value.split_whitespace().all(|part| allows(*item, part)),
    };
    strict || allows_decimal_measure(simple.name, value)
}

/// Whether `value` is a decimal measure (such as `80.0` or `-120.5`) accepted by Microsoft Word
/// and `f-office-docx` for WordprocessingML twip, half-point, and table-width types even though
/// the strict ECMA-376 XSD restricts unqualified numbers to integers (Google Docs routinely emits
/// decimal twips like `80.0` and `120.0`).
fn allows_decimal_measure(type_name: &str, value: &str) -> bool {
    match type_name {
        "ST_TwipsMeasure" | "ST_HpsMeasure" => is_decimal_measure(value, false),
        "ST_SignedTwipsMeasure" | "ST_SignedHpsMeasure" | "ST_MeasurementOrPercent" => {
            is_decimal_measure(value, true)
        }
        _ => false,
    }
}

/// Whether `value` is a decimal number `<digits>.<digits>` (with optional `+`, and `-` when
/// `signed`) whose integer part fits in `u64` (unsigned) or `i64` (signed).
fn is_decimal_measure(value: &str, signed: bool) -> bool {
    let (negative, unsigned) = if let Some(rest) = value.strip_prefix('-') {
        if !signed {
            return false;
        }
        (true, rest)
    } else {
        (false, value.strip_prefix('+').unwrap_or(value))
    };
    let Some((whole, fraction)) = unsigned.split_once('.') else {
        return false;
    };
    if whole.is_empty()
        || fraction.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    if signed {
        whole.parse::<u64>().is_ok_and(|n| {
            if negative {
                n <= i64::MIN.unsigned_abs()
            } else {
                n <= i64::MAX.unsigned_abs()
            }
        })
    } else {
        whole.parse::<u64>().is_ok()
    }
}

/// Parses the whole-twip part of an unsigned integer or decimal twip value (such as `"12240"` or
/// `"31681.0"`), dropping any fractional digits toward zero. Returns `None` for non-numeric text
/// or values with units.
pub(crate) fn unsigned_whole_twips(value: &str) -> Option<u64> {
    let value = value.trim();
    let unsigned = value.strip_prefix('+').unwrap_or(value);
    if let Some((whole, fraction)) = unsigned.split_once('.') {
        if whole.is_empty()
            || fraction.is_empty()
            || !whole.bytes().all(|b| b.is_ascii_digit())
            || !fraction.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        whole.parse::<u64>().ok()
    } else {
        unsigned.parse::<u64>().ok()
    }
}

/// The simple type at `id`.
fn simple(id: SimpleId) -> Option<&'static Simple> {
    SIMPLE.get(usize::from(id))
}

/// The type of XML Schema that the simple type `id` restricts, if it is a restriction or a
/// type of XML Schema.
fn builtin(id: SimpleId) -> Option<Builtin> {
    match &simple(id)?.form {
        SimpleForm::Builtin(builtin) => Some(*builtin),
        SimpleForm::Restriction { base, .. } => builtin(*base),
        SimpleForm::Union(_) | SimpleForm::List(_) => None,
    }
}

/// How the simple type `id` treats white space.
fn space(id: SimpleId) -> Space {
    match builtin(id) {
        Some(Builtin::String | Builtin::AnySimple) => Space::Preserve,
        _ => Space::Collapse,
    }
}

/// Whether `value` is in the lexical space of `builtin`.
fn lexical(builtin: Builtin, value: &str) -> bool {
    match builtin {
        Builtin::AnySimple | Builtin::String | Builtin::Token | Builtin::AnyUri => true,
        Builtin::NcName | Builtin::Id => is_name(value),
        Builtin::Language => is_language(value),
        Builtin::Boolean => matches!(value, "true" | "false" | "1" | "0"),
        Builtin::Decimal => is_decimal(value),
        Builtin::Double | Builtin::Float => is_float(value),
        Builtin::HexBinary => {
            value.len().is_multiple_of(2) && value.chars().all(|c| c.is_ascii_hexdigit())
        }
        Builtin::Base64Binary => is_base64(value),
        Builtin::DateTime => is_date_time(value),
        _ => integer_range(builtin).is_some_and(|(low, high)| {
            integer(value).is_some_and(|number| {
                low.is_none_or(|low| number >= low) && high.is_none_or(|high| number <= high)
            })
        }),
    }
}

/// The least and the most values of an integer type, none for no bound; none for a type that
/// is not one of integers.
fn integer_range(builtin: Builtin) -> Option<(Option<i128>, Option<i128>)> {
    let bounds = |low: i128, high: i128| Some((Some(low), Some(high)));
    match builtin {
        Builtin::Integer => Some((None, None)),
        Builtin::NonNegativeInteger => Some((Some(0), None)),
        Builtin::PositiveInteger => Some((Some(1), None)),
        Builtin::Long => bounds(i64::MIN.into(), i64::MAX.into()),
        Builtin::Int => bounds(i32::MIN.into(), i32::MAX.into()),
        Builtin::Short => bounds(i16::MIN.into(), i16::MAX.into()),
        Builtin::Byte => bounds(i8::MIN.into(), i8::MAX.into()),
        Builtin::UnsignedLong => bounds(0, u64::MAX.into()),
        Builtin::UnsignedInt => bounds(0, u32::MAX.into()),
        Builtin::UnsignedShort => bounds(0, u16::MAX.into()),
        Builtin::UnsignedByte => bounds(0, u8::MAX.into()),
        _ => None,
    }
}

/// The integer `value`: an optional sign and decimal digits. A number beyond the range of
/// `i128` reads as the nearest bound of that range, which lies beyond every bound of a type.
fn integer(value: &str) -> Option<i128> {
    let (negative, digits) = match value.as_bytes().first() {
        Some(b'-') => (true, value.get(1..)?),
        Some(b'+') => (false, value.get(1..)?),
        _ => (false, value),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = digits.parse::<i128>().unwrap_or(i128::MAX);
    Some(if negative { -number } else { number })
}

/// Whether `value` is a decimal number: an optional sign, digits and an optional fraction.
fn is_decimal(value: &str) -> bool {
    let unsigned = value.strip_prefix(['-', '+']).unwrap_or(value);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    !(whole.is_empty() && fraction.is_empty())
        && digits(whole)
        && digits(fraction)
        && unsigned != "."
}

/// Whether `value` is a floating-point number: a decimal with an optional exponent, or one of
/// `INF`, `-INF`, `+INF` and `NaN`.
fn is_float(value: &str) -> bool {
    if matches!(value, "INF" | "-INF" | "+INF" | "NaN") {
        return true;
    }
    let (mantissa, exponent) = value.split_once(['e', 'E']).unwrap_or((value, "0"));
    is_decimal(mantissa) && integer(exponent).is_some()
}

/// Whether `value` is Base64 text: groups of four of its characters, with white space between
/// them and `=` only at the end.
fn is_base64(value: &str) -> bool {
    let text: Vec<u8> = value.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let body = text
        .iter()
        .position(|&b| b == b'=')
        .map_or(text.as_slice(), |end| text.get(..end).unwrap_or(&[]));
    let padding = text.len() - body.len();
    text.len().is_multiple_of(4)
        && padding <= 2
        && text.iter().skip(body.len()).all(|&b| b == b'=')
        && body
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

/// Whether `value` is a name without a colon (`NCName`): a letter or `_`, then letters,
/// digits, `.`, `-` and `_`. A character beyond ASCII counts as a letter.
fn is_name(value: &str) -> bool {
    let mut chars = value.chars();
    let start = |c: char| c.is_alphabetic() || c == '_' || !c.is_ascii();
    let rest = |c: char| start(c) || c.is_ascii_digit() || c == '.' || c == '-';
    chars.next().is_some_and(start) && chars.all(rest)
}

/// Whether `value` is a language tag: letters, then parts of letters and digits after `-`,
/// each of one to eight characters; or empty, which `xml:lang` allows.
fn is_language(value: &str) -> bool {
    value.is_empty()
        || value.split('-').enumerate().all(|(index, part)| {
            (1..=8).contains(&part.len())
                && part.chars().all(|c| {
                    if index == 0 {
                        c.is_ascii_alphabetic()
                    } else {
                        c.is_ascii_alphanumeric()
                    }
                })
        })
}

/// Whether `value` is a date and time: `YYYY-MM-DDThh:mm:ss`, with an optional fraction of a
/// second and an optional zone of `Z` or `±hh:mm`.
fn is_date_time(value: &str) -> bool {
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let Some((date, time)) = unsigned.split_once('T') else {
        return false;
    };
    let time = time
        .strip_suffix('Z')
        .or_else(|| zone_cut(time))
        .unwrap_or(time);
    let (clock, fraction) = time.split_once('.').unwrap_or((time, "0"));
    fields(date, '-', &[(4, 0, 9999), (2, 1, 12), (2, 1, 31)])
        && fields(clock, ':', &[(2, 0, 24), (2, 0, 59), (2, 0, 60)])
        && !fraction.is_empty()
        && fraction.bytes().all(|b| b.is_ascii_digit())
}

/// The time `time` without its zone `±hh:mm`, if it ends with one.
fn zone_cut(time: &str) -> Option<&str> {
    let cut = time.len().checked_sub(6)?;
    let zone = time.get(cut..)?;
    let sign = zone.starts_with(['+', '-']);
    (sign && fields(zone.get(1..)?, ':', &[(2, 0, 14), (2, 0, 59)])).then(|| time.get(..cut))?
}

/// Whether `text` is fields separated by `separator`, each of the digits and range of its
/// entry of `shapes`: its least number of digits, its least and its most value.
fn fields(text: &str, separator: char, shapes: &[(usize, u32, u32)]) -> bool {
    let parts: Vec<&str> = text.split(separator).collect();
    parts.len() == shapes.len()
        && parts
            .iter()
            .zip(shapes)
            .all(|(part, &(digits, low, high))| {
                part.len() >= digits
                    && part.bytes().all(|b| b.is_ascii_digit())
                    && part
                        .parse::<u32>()
                        .is_ok_and(|number| (low..=high).contains(&number))
            })
}

/// Whether the facet `facet` of a restriction of the type `base` holds for `value`.
fn holds(facet: &Facet, base: SimpleId, value: &str) -> bool {
    match facet {
        Facet::Enumeration(values) => values.contains(&value),
        Facet::Pattern(patterns) => patterns
            .iter()
            .any(|pattern| pattern::matches(pattern, value).unwrap_or(true)),
        Facet::MinInclusive(limit) => compare(value, *limit).is_some_and(Ordering::is_ge),
        Facet::MaxInclusive(limit) => compare(value, *limit).is_some_and(Ordering::is_le),
        Facet::MinExclusive(limit) => compare(value, *limit).is_some_and(Ordering::is_gt),
        Facet::MaxExclusive(limit) => compare(value, *limit).is_some_and(Ordering::is_lt),
        Facet::Length(length) => length_of(base, value) == *length as usize,
        Facet::MinLength(length) => length_of(base, value) >= *length as usize,
        Facet::MaxLength(length) => length_of(base, value) <= *length as usize,
    }
}

/// How the number `value` compares with `limit`; none when it is no number.
#[expect(
    clippy::cast_precision_loss,
    reason = "the integer limits of the schemas lie within 2^53 of 0, where f64 holds each integer"
)]
fn compare(value: &str, limit: Limit) -> Option<Ordering> {
    if let (Some(number), Limit::Integer(limit)) = (integer(value), limit) {
        return Some(number.cmp(&i128::from(limit)));
    }
    let number = value.parse::<f64>().ok()?;
    let limit = match limit {
        Limit::Integer(limit) => limit as f64,
        Limit::Decimal(limit) => limit,
    };
    number.partial_cmp(&limit)
}

/// The length of `value` of a restriction of `base`: bytes for binary data, characters else.
fn length_of(base: SimpleId, value: &str) -> usize {
    match builtin(base) {
        Some(Builtin::HexBinary) => value.len() / 2,
        Some(Builtin::Base64Binary) => {
            let text = value
                .bytes()
                .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
                .count();
            text * 3 / 4
        }
        _ => value.chars().count(),
    }
}

/// The words that say which values the simple type `id` allows, such as "one of `left`,
/// `center` and `right`" or "a whole number from 0 to 255".
pub(crate) fn describe(id: SimpleId) -> String {
    let Some(simple) = simple(id) else {
        return "text".to_owned();
    };
    match &simple.form {
        SimpleForm::Builtin(builtin) => builtin_words(*builtin).to_owned(),
        SimpleForm::Restriction { base, facets } => restriction_words(*base, facets),
        SimpleForm::Union(members) => {
            let mut words: Vec<String> = Vec::new();
            for member in *members {
                let member = describe(*member);
                if !words.contains(&member) {
                    words.push(member);
                }
            }
            words.join(", or ")
        }
        SimpleForm::List(item) => format!("a list of {}, separated by spaces", describe(*item)),
    }
}

/// The words of a restriction of `base` by `facets`.
fn restriction_words(base: SimpleId, facets: &[Facet]) -> String {
    if let Some(Facet::Enumeration(values)) =
        facets.iter().find(|f| matches!(f, Facet::Enumeration(_)))
    {
        return enumeration_words(values);
    }
    if let Some(Facet::Pattern(patterns)) = facets.iter().find(|f| matches!(f, Facet::Pattern(_))) {
        let patterns: Vec<String> = patterns.iter().map(|p| format!("`{p}`")).collect();
        return format!("text that matches {}", patterns.join(" or "));
    }
    let mut words = describe(base);
    for facet in facets {
        let part = match facet {
            Facet::MinInclusive(limit) => format!(" of at least {}", limit_words(*limit)),
            Facet::MaxInclusive(limit) => format!(" of at most {}", limit_words(*limit)),
            Facet::MinExclusive(limit) => format!(" above {}", limit_words(*limit)),
            Facet::MaxExclusive(limit) => format!(" below {}", limit_words(*limit)),
            Facet::Length(length) => format!(" of length {length}"),
            Facet::MinLength(length) => format!(" of length at least {length}"),
            Facet::MaxLength(length) => format!(" of length at most {length}"),
            Facet::Enumeration(_) | Facet::Pattern(_) => String::new(),
        };
        words.push_str(&part);
    }
    words
}

/// The words of an enumeration of `values`.
fn enumeration_words(values: &[&str]) -> String {
    let quoted: Vec<String> = (values.iter().take(LISTED_VALUES))
        .map(|v| format!("`{v}`"))
        .collect();
    match (quoted.split_last(), values.len() > LISTED_VALUES) {
        (Some((only, [])), _) => only.clone(),
        (Some((last, rest)), false) => format!("one of {} and {last}", rest.join(", ")),
        (_, true) => format!("one of {}, … ({} values)", quoted.join(", "), values.len()),
        (None, _) => "no value".to_owned(),
    }
}

/// The number `limit` as words.
fn limit_words(limit: Limit) -> String {
    match limit {
        Limit::Integer(number) => number.to_string(),
        Limit::Decimal(number) => number.to_string(),
    }
}

/// The words of the values of `builtin`.
const fn builtin_words(builtin: Builtin) -> &'static str {
    match builtin {
        Builtin::AnySimple | Builtin::String | Builtin::Token => "text",
        Builtin::NcName | Builtin::Id => "a name without a colon",
        Builtin::AnyUri => "a URI",
        Builtin::Language => "a language tag",
        Builtin::Boolean => "`true`, `false`, `1` or `0`",
        Builtin::Integer => "a whole number",
        Builtin::NonNegativeInteger => "a whole number of 0 or more",
        Builtin::PositiveInteger => "a whole number of 1 or more",
        Builtin::Long => "a whole number of 64 bits",
        Builtin::Int => "a whole number of 32 bits",
        Builtin::Short => "a whole number of 16 bits",
        Builtin::Byte => "a whole number of 8 bits",
        Builtin::UnsignedLong => "a whole number of 0 or more of 64 bits",
        Builtin::UnsignedInt => "a whole number of 0 or more of 32 bits",
        Builtin::UnsignedShort => "a whole number of 0 or more of 16 bits",
        Builtin::UnsignedByte => "a whole number of 0 or more of 8 bits",
        Builtin::Decimal => "a decimal number",
        Builtin::Double | Builtin::Float => "a number",
        Builtin::HexBinary => "hexadecimal digits",
        Builtin::Base64Binary => "Base64 text",
        Builtin::DateTime => "a date and time",
    }
}

/// The name of the simple type `id`, such as `ST_Jc`.
pub(crate) fn name(id: SimpleId) -> &'static str {
    simple(id).map_or("", |simple| simple.name)
}

#[cfg(test)]
mod tests;
