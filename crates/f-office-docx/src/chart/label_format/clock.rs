//! The number formats of a time: a clock of 24 hours or of two halves of the day, the hours since
//! the first midnight, and minutes with seconds.

use std::collections::BTreeSet;

use f_office_paint::Rgb;
use f_office_units::scale::TENTHS;

use super::super::Decimal;
use super::{LabelPiece, WrittenLabel, significant};
use crate::configuration::Region;
use crate::params::{
    CHART_FORMAT_RED, CHART_SIGNIFICANT_DIGITS, HOURS_PER_DAY, HOURS_PER_HALF_DAY, MINUTES_PER_HOUR,
};

/// The code of the machine's own long time, which Word writes for every code of the language
/// `F400`.
const LONG_TIME: &str = "h:mm:ss AM/PM";

/// The codes that stand for the region's own times, in either case and with or without a backslash
/// before the space.
const REGION_TIMES: [&str; 2] = ["h:mm AM/PM", LONG_TIME];

/// The language brackets that ask for the machine's own long time.
const LONG_TIME_LANGUAGES: [&str; 2] = ["[$-F400]", "[$-x-systime]"];

/// A format of a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TimeFormat {
    /// Its parts, in their order.
    parts: Vec<TimePart>,
    /// The color of the section (`[Red]`), or `None`.
    color: Option<Rgb>,
}

/// A part of a [`TimeFormat`]. A number is written with two digits when its `bool` is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimePart {
    /// The hours since midnight (`h`, `hh`).
    Hours(bool),
    /// All the hours (`[h]`, `[hh]`).
    Elapsed(bool),
    /// The minutes of the hour (`m`, `mm`).
    Minutes(bool),
    /// The seconds of the minute (`s`, `ss`).
    Seconds(bool),
    /// The name of the first and of the second half of the day (`AM/PM`), which makes the hours
    /// run from 12 to 11.
    Half([&'static str; 2]),
    /// A character between the numbers.
    Text(char),
}

/// The parts of a time whose letters count in either case.
const ANY_CASE: [(&str, TimePart); 9] = [
    ("AM/PM", TimePart::Half(["AM", "PM"])),
    ("[hh]", TimePart::Elapsed(true)),
    ("[h]", TimePart::Elapsed(false)),
    ("hh", TimePart::Hours(true)),
    ("h", TimePart::Hours(false)),
    ("mm", TimePart::Minutes(true)),
    ("m", TimePart::Minutes(false)),
    ("ss", TimePart::Seconds(true)),
    ("s", TimePart::Seconds(false)),
];

/// The parts that are written as the code has them.
const AS_WRITTEN: [(&str, TimePart); 5] = [
    ("A/P", TimePart::Half(["A", "P"])),
    ("a/p", TimePart::Half(["a", "p"])),
    (r"\ ", TimePart::Text(' ')),
    (" ", TimePart::Text(' ')),
    (":", TimePart::Text(':')),
];

impl TimePart {
    /// The part that `code` starts with, and the rest of the code.
    fn read(code: &str) -> Option<(Self, &str)> {
        let any_case = ANY_CASE.iter().find_map(|&(written, part)| {
            let (head, rest) = code.split_at_checked(written.len())?;
            head.eq_ignore_ascii_case(written).then_some((part, rest))
        });
        let as_written = || {
            let read = |&(written, part)| Some((part, code.strip_prefix(written)?));
            AS_WRITTEN.iter().find_map(read)
        };
        any_case.or_else(as_written)
    }

    /// The part with the names that `en-SG` has for the halves of the day.
    const fn in_singapore(self) -> Self {
        match self {
            Self::Half(_) => Self::Half(["am", "pm"]),
            other => other,
        }
    }

    /// The place of the part among the hours, the minutes and the seconds, or `None` for another
    /// part.
    const fn unit(self) -> Option<u8> {
        match self {
            Self::Hours(_) | Self::Elapsed(_) => Some(0),
            Self::Minutes(_) => Some(1),
            Self::Seconds(_) => Some(2),
            Self::Half(_) | Self::Text(_) => None,
        }
    }

    /// Writes the part of `time` to `out`, its hours on a clock of two halves when `halved`.
    fn write(self, time: DayTime, halved: bool, out: &mut String) {
        let half = u64::from(HOURS_PER_HALF_DAY);
        let hours = time.hours % u64::from(HOURS_PER_DAY);
        let (number, padded) = match self {
            Self::Hours(padded) if halved => (((hours + half - 1) % half) + 1, padded),
            Self::Hours(padded) => (hours, padded),
            Self::Elapsed(padded) => (time.hours, padded),
            Self::Minutes(padded) => (time.minutes, padded),
            Self::Seconds(padded) => (time.seconds, padded),
            Self::Half([first, second]) => {
                out.push_str(if hours < half { first } else { second });
                return;
            }
            Self::Text(ch) => {
                out.push(ch);
                return;
            }
        };
        let text = number.to_string();
        if padded && text.len() == 1 {
            out.push('0');
        }
        out.push_str(&text);
    }
}

impl TimeFormat {
    /// The format of the code `code`, which may start with `[Red]` and end with a section for text
    /// (`;@`), or `None` for a code that is no time or a time that F-Office does not write.
    pub(super) fn parse(code: &str) -> Option<Self> {
        let (color, rest) =
            strip_red_prefix(code).map_or((None, code), |after| (Some(CHART_FORMAT_RED), after));
        let mut rest = rest.strip_suffix(";@").unwrap_or(rest);
        let mut parts = Vec::new();
        while !rest.is_empty() {
            let (part, after) = TimePart::read(rest)?;
            parts.push(part);
            rest = after;
        }
        is_time(&parts).then_some(Self { parts, color })
    }

    /// The machine's own time that Word writes for `code` in `region`, or `None` for a code that
    /// is written as it stands: the long time for a code of the language `F400`, and the region's
    /// names of the halves of the day for the two codes that stand for its own times.
    pub(super) fn of_region(code: &str, region: Region) -> Option<Self> {
        let asks = |bracket: &&str| {
            code.split_at_checked(bracket.len())
                .is_some_and(|(head, _)| head.eq_ignore_ascii_case(bracket))
        };
        if LONG_TIME_LANGUAGES.iter().any(asks) {
            return Self::parse(LONG_TIME);
        }
        let plain = code.replace(r"\ ", " ");
        let own = (REGION_TIMES.iter()).any(|time| plain.eq_ignore_ascii_case(time));
        match region {
            Region::EnSg if own => {
                let time = Self::parse(code)?;
                let parts = time.parts.into_iter().map(TimePart::in_singapore);
                Some(Self {
                    parts: parts.collect(),
                    color: time.color,
                })
            }
            Region::EnUs | Region::EnSg => None,
        }
    }

    /// Formats a non-negative day fraction `value`, rounded to the nearest second before it is
    /// split into hours, minutes and seconds.
    pub(super) fn write(&self, value: Decimal) -> Option<WrittenLabel> {
        let time = DayTime::of(value)?;
        let halved = self
            .parts
            .iter()
            .any(|part| matches!(part, TimePart::Half(_)));
        let mut out = String::new();
        for part in &self.parts {
            part.write(time, halved, &mut out);
        }
        Some(WrittenLabel {
            pieces: vec![LabelPiece::Text(out)],
            color: self.color,
        })
    }
}

/// Whether `parts` are a time: a number at least, none of the parts
/// twice, no half of the day beside all the hours, and minutes only right after the hours or right
/// before the seconds, since the letter `m` is a month elsewhere.
fn is_time(parts: &[TimePart]) -> bool {
    let units: Vec<u8> = parts.iter().filter_map(|part| part.unit()).collect();
    let count = |kind: fn(&TimePart) -> bool| parts.iter().filter(|&part| kind(part)).count();
    let halves = count(|part| matches!(part, TimePart::Half(_)));
    let clock = halves == 0 || halves == 1 && count(|part| matches!(part, TimePart::Hours(_))) == 1;
    let once = units.iter().collect::<BTreeSet<_>>().len() == units.len();
    let minutes = !units.contains(&1)
        || units
            .windows(2)
            .any(|pair| pair == [0, 1] || pair == [1, 2]);
    clock && once && minutes && !units.is_empty()
}

/// The time of a value: its whole hours, and the minutes and seconds after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DayTime {
    hours: u64,
    minutes: u64,
    seconds: u64,
}

impl DayTime {
    /// The time of `value` days, or `None` below zero.
    fn of(value: Decimal) -> Option<Self> {
        let seconds = rounded_day_seconds(value)?;
        let per_unit = u64::from(MINUTES_PER_HOUR);
        let minutes = seconds / per_unit;
        Some(Self {
            hours: minutes / per_unit,
            minutes: minutes % per_unit,
            seconds: seconds % per_unit,
        })
    }
}

/// Strips a leading case-insensitive `[Red]` token from `code`.
fn strip_red_prefix(code: &str) -> Option<&str> {
    let rest = code.strip_prefix('[')?;
    let (token, after) = rest.split_once(']')?;
    token.eq_ignore_ascii_case("Red").then_some(after)
}

/// Converts a non-negative day fraction `value` to total whole seconds, rounded half away from
/// zero after rounding to [`CHART_SIGNIFICANT_DIGITS`].
fn rounded_day_seconds(value: Decimal) -> Option<u64> {
    if value.digits < 0 {
        return None;
    }
    let value = significant(value, CHART_SIGNIFICANT_DIGITS)?;
    let secs_per_day =
        i128::from(HOURS_PER_DAY) * i128::from(MINUTES_PER_HOUR) * i128::from(MINUTES_PER_HOUR);
    let scaled = i128::from(value.digits).checked_mul(secs_per_day)?;
    if value.exponent >= 0 {
        let pow = i128::from(TENTHS).checked_pow(u32::try_from(value.exponent).ok()?)?;
        return u64::try_from(scaled.checked_mul(pow)?).ok();
    }
    let drop = u32::try_from(-value.exponent).ok()?;
    let Some(power) = i128::from(TENTHS).checked_pow(drop) else {
        return Some(0);
    };
    let rest = scaled % power;
    let rounded = (scaled / power) + i128::from(rest.checked_mul(2)? >= power);
    u64::try_from(rounded).ok()
}
