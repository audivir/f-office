//! The results of `DATE` and `TIME` fields: a local date and time written with a date and time
//! picture (`\@`).

use std::fmt::Write as _;

use crate::params::{
    DAYS_PER_WEEK, EXCEL_1900_EPOCH_YEAR, EXCEL_1900_LEAP_SERIAL, EXCEL_1904_EPOCH_YEAR,
    EXCEL_MAX_DATE_SERIAL, FULL_NAME_LETTERS, HOURS_PER_DAY, HOURS_PER_HALF_DAY, LEAP_YEAR_CYCLES,
    MARCH, MAX_DAY_OF_MONTH, MAX_SECONDS_PER_MINUTE, MAX_XSD_TZ_OFFSET_HOURS, MINUTES_PER_HOUR,
    MONTH_DAYS, MONTHS_PER_YEAR, SHORT_NAME_LETTERS, WEEKDAY_SHIFTS, YEAR_DIGITS,
    YEARS_PER_CENTURY,
};

/// The picture item of the half of the day in capitals; `am/pm` writes it in small letters.
const AM_PM: &str = "AM/PM";

/// A local date and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    /// The year, such as 2026.
    pub year: i32,
    /// The month, from 1 to 12.
    pub month: u8,
    /// The day of the month, from 1.
    pub day: u8,
    /// The hour, from 0 to 23.
    pub hour: u8,
    /// The minute, from 0 to 59.
    pub minute: u8,
    /// The second, from 0 to 59.
    pub second: u8,
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// How a language shortens the name of a month to letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ShortMonths {
    /// Each to its first three letters, as Windows does for `en-US` and `en-GB`.
    #[default]
    ThreeLetters,
    /// Each to its first three letters, but September to `Sept`, as Windows does for `en-SG` and
    /// `en-NZ`.
    Sept,
}

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The month of an English month name or its first three letters, from 1.
fn month_of(word: &str) -> Option<u8> {
    let word = word.trim_end_matches(['.', ',']).to_lowercase();
    let index = MONTHS.iter().position(|name| {
        let name = name.to_lowercase();
        word == name || (word.len() == SHORT_NAME_LETTERS && name.starts_with(&word))
    })?;
    u8::try_from(index + 1).ok()
}

/// Whether `year` is a Gregorian leap year.
const fn is_gregorian_leap(year: i32) -> bool {
    let (leap, century, cycle) = LEAP_YEAR_CYCLES;
    year.rem_euclid(leap) == 0 && (year.rem_euclid(century) != 0 || year.rem_euclid(cycle) == 0)
}

/// The days of the year `year` in the Gregorian calendar.
fn days_in_year(year: i32) -> i64 {
    let common: i64 = MONTH_DAYS.iter().map(|&d| i64::from(d)).sum();
    common + i64::from(is_gregorian_leap(year))
}

/// The days of the month `month` (1 to 12) of the year `year` in the Gregorian calendar, with
/// February's leap day; the most a month has for another month number.
pub(crate) fn days_in_month(year: i32, month: u8) -> u8 {
    let days = usize::from(month)
        .checked_sub(1)
        .and_then(|index| MONTH_DAYS.get(index).copied())
        .unwrap_or(MAX_DAY_OF_MONTH);
    let leap_day = usize::from(month) + 1 == MARCH && is_gregorian_leap(year);
    days + u8::from(leap_day)
}

/// Maps an Excel serial day (other than the 1900 leap bug serial) to `(epoch_year, days_offset)`.
const fn excel_serial_offset(serial: i64, date1904: bool) -> (i32, i64) {
    if date1904 {
        (EXCEL_1904_EPOCH_YEAR, serial)
    } else if serial > EXCEL_1900_LEAP_SERIAL {
        (EXCEL_1900_EPOCH_YEAR, serial - 2)
    } else {
        (EXCEL_1900_EPOCH_YEAR, serial - 1)
    }
}

/// Advances `rem` zero-based days from `Jan 1` of `epoch` into `(year, month, day)`.
fn advance_days_to_ymd(epoch: i32, mut rem: i64) -> Option<(i32, u8, u8)> {
    let mut year = epoch;
    while rem >= days_in_year(year) {
        rem -= days_in_year(year);
        year = year.checked_add(1)?;
    }
    let mut month = 1_u8;
    while month < MONTHS_PER_YEAR && rem >= i64::from(days_in_month(year, month)) {
        rem -= i64::from(days_in_month(year, month));
        month += 1;
    }
    Some((year, month, u8::try_from(rem + 1).ok()?))
}

/// Zero-based day count from `Jan 1` of `epoch` to `(year, month, day)`, or `None` if invalid.
fn days_since_epoch(epoch: i32, year: i32, month: u8, day: u8) -> Option<i64> {
    if year < epoch
        || !(1..=MONTHS_PER_YEAR).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
    {
        return None;
    }
    let mut days = 0_i64;
    for y in epoch..year {
        days = days.checked_add(days_in_year(y))?;
    }
    for m in 1..month {
        days = days.checked_add(i64::from(days_in_month(year, m)))?;
    }
    days.checked_add(i64::from(day - 1))
}

/// A day of the month, possibly followed by a comma.
fn day_of(word: &str) -> Option<u8> {
    word.trim_end_matches(',').parse().ok()
}

/// The year, month and day of an ISO 8601 date, such as `2023-04-20`.
fn iso_date(text: &str) -> Option<(i32, u8, u8)> {
    let mut parts = text.split('T').next()?.split('-');
    let year = parts.next()?.parse().ok()?;
    Some((
        year,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ))
}

/// Returns whether `value` is a valid OOXML `w:date` (`xsd:dateTime`) timestamp:
/// `YYYY-MM-DDThh:mm:ss(.s+)?(Z|[+-]hh:mm)?`.
pub(crate) fn is_valid_xsd_datetime(value: &str) -> bool {
    let Some((date_part, rest)) = value.split_once('T') else {
        return false;
    };
    if !is_valid_xsd_date(date_part) {
        return false;
    }
    let Some((time_part, tz_part)) = split_xsd_timezone(rest) else {
        return false;
    };
    is_valid_xsd_time(time_part) && is_valid_xsd_tz(tz_part)
}

fn parse_exact_digits<T: std::str::FromStr>(s: &str, len: usize) -> Option<T> {
    (s.len() == len && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

fn is_valid_xsd_date(date: &str) -> bool {
    let mut parts = date.split('-');
    let (Some(y), Some(m), Some(d), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Some(year), Some(month), Some(day)) = (
        parse_exact_digits::<i32>(y, YEAR_DIGITS),
        parse_exact_digits::<u8>(m, 2),
        parse_exact_digits::<u8>(d, 2),
    ) else {
        return false;
    };
    year > 0
        && (1..=MONTHS_PER_YEAR).contains(&month)
        && day >= 1
        && day <= days_in_month(year, month)
}

fn split_xsd_timezone(rest: &str) -> Option<(&str, &str)> {
    if let Some(time) = rest.strip_suffix('Z') {
        return Some((time, "Z"));
    }
    if let Some(pos) = rest.rfind(['+', '-']) {
        return Some((rest.get(..pos)?, rest.get(pos..)?));
    }
    Some((rest, ""))
}

fn is_valid_xsd_time(time: &str) -> bool {
    let hms = match time.split_once('.') {
        Some((hms, frac)) => {
            if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            hms
        }
        None => time,
    };
    let mut parts = hms.split(':');
    let (Some(h), Some(m), Some(s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Some(hour), Some(minute), Some(second)) = (
        parse_exact_digits::<u8>(h, 2),
        parse_exact_digits::<u8>(m, 2),
        parse_exact_digits::<u8>(s, 2),
    ) else {
        return false;
    };
    hour < HOURS_PER_DAY && minute < MINUTES_PER_HOUR && second < MINUTES_PER_HOUR
}

fn is_valid_xsd_tz(tz: &str) -> bool {
    if tz.is_empty() || tz == "Z" {
        return true;
    }
    let Some(offset) = tz.strip_prefix(['+', '-']) else {
        return false;
    };
    let Some((h, m)) = offset.split_once(':') else {
        return false;
    };
    let (Some(hh), Some(mm)) = (
        parse_exact_digits::<u8>(h, 2),
        parse_exact_digits::<u8>(m, 2),
    ) else {
        return false;
    };
    (hh < MAX_XSD_TZ_OFFSET_HOURS && mm < MINUTES_PER_HOUR)
        || (hh == MAX_XSD_TZ_OFFSET_HOURS && mm == 0)
}

/// The picture of a `DATE` field without a `\@` switch.
pub const DATE_PICTURE: &str = "M/d/yyyy";

/// The picture of a `TIME` field without a `\@` switch.
pub const TIME_PICTURE: &str = "h:mm AM/PM";

/// The picture of a `SAVEDATE` or `PRINTDATE` field without a `\@` switch, on a target that
/// shows its date and time: the time of a save or print has whole minutes, so its seconds are
/// written as `00`.
pub const SAVED_DATE_PICTURE: &str = "M/d/yyyy h:mm:'00' AM/PM";

/// The picture of a date property that a `DOCPROPERTY` field without a `\@` switch shows, on a
/// target that writes such a property as its local date.
pub const PROPERTY_DATE_PICTURE: &str = "d/M/yyyy";

impl DateTime {
    /// The date of this time, taken as UTC, in a time zone `zone_minutes` east of UTC (west when
    /// it is negative), at midnight: the day before or after when the zone moves the time past
    /// midnight, by as many days as it moves it.
    #[must_use]
    pub fn local_date(self, zone_minutes: i32) -> Self {
        let per_hour = i32::from(MINUTES_PER_HOUR);
        let minutes = i32::from(self.hour) * per_hour + i32::from(self.minute);
        let days = (minutes + zone_minutes).div_euclid(i32::from(HOURS_PER_DAY) * per_hour);
        let mut date = Self {
            hour: 0,
            minute: 0,
            second: 0,
            ..self
        };
        for _ in 0..days.unsigned_abs() {
            date = if days > 0 {
                date.next_day()
            } else {
                date.day_before()
            };
        }
        date
    }

    /// The same time on the next day of the Gregorian calendar.
    fn next_day(self) -> Self {
        if self.day < days_in_month(self.year, self.month) {
            Self {
                day: self.day + 1,
                ..self
            }
        } else if self.month < MONTHS_PER_YEAR {
            Self {
                month: self.month + 1,
                day: 1,
                ..self
            }
        } else {
            Self {
                year: self.year.saturating_add(1),
                month: 1,
                day: 1,
                ..self
            }
        }
    }

    /// The same time on the day before, in the Gregorian calendar.
    fn day_before(self) -> Self {
        if self.day > 1 {
            Self {
                day: self.day - 1,
                ..self
            }
        } else if self.month > 1 {
            let month = self.month - 1;
            Self {
                month,
                day: days_in_month(self.year, month),
                ..self
            }
        } else {
            let year = self.year.saturating_sub(1);
            Self {
                year,
                month: MONTHS_PER_YEAR,
                day: days_in_month(year, MONTHS_PER_YEAR),
                ..self
            }
        }
    }

    /// Reads a time in UTC written as ISO 8601, such as `2018-12-28T13:00:00Z`, the form of
    /// `vt:filetime` values.
    #[must_use]
    pub fn parse_utc(text: &str) -> Option<Self> {
        let text = text.trim().strip_suffix('Z')?;
        let (date, time) = text.split_once('T')?;
        let mut date = date.split('-');
        let mut time = time.split(':');
        let next = |part: Option<&str>| part.and_then(|p| p.split('.').next()?.parse().ok());
        let year: i32 = date.next()?.parse().ok()?;
        let parsed = Self {
            year,
            month: next(date.next())?,
            day: next(date.next())?,
            hour: next(time.next())?,
            minute: next(time.next())?,
            second: next(time.next()).unwrap_or(0),
        };
        let valid = (1..=MONTHS_PER_YEAR).contains(&parsed.month)
            && (1..=MAX_DAY_OF_MONTH).contains(&parsed.day)
            && parsed.hour < HOURS_PER_DAY
            && parsed.minute < MINUTES_PER_HOUR
            && parsed.second < MAX_SECONDS_PER_MINUTE;
        valid.then_some(parsed)
    }

    /// Reads a date written as text: "20 April 2023" or "20 Apr 2023", "April 20, 2023", or
    /// "2023-04-20". The time is midnight.
    #[must_use]
    pub fn parse_text(text: &str) -> Option<Self> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let (year, month, day) = match words.as_slice() {
            [d, m, y] if day_of(d).is_some() => (y.parse().ok()?, month_of(m)?, day_of(d)?),
            [m, d, y] => (y.parse().ok()?, month_of(m)?, day_of(d)?),
            [iso] => iso_date(iso)?,
            _ => return None,
        };
        let valid = (1..=MONTHS_PER_YEAR).contains(&month) && (1..=MAX_DAY_OF_MONTH).contains(&day);
        valid.then_some(Self {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
        })
    }

    /// The day of the week, from 0 for Sunday, in the Gregorian calendar, also before its
    /// start, for every year of 32 bits.
    fn weekday(self) -> usize {
        // Sakamoto's method for the Gregorian calendar, in `i64`, so that the sum of a year at
        // either end of `i32` fits, with divisions that round down, so that a year before 1
        // keeps the calendar's cycle of 400 years.
        let month = usize::from(self.month.clamp(1, MONTHS_PER_YEAR));
        let year = i64::from(self.year) - i64::from(month < MARCH);
        let shift = i64::from(WEEKDAY_SHIFTS.get(month - 1).copied().unwrap_or(0));
        let (leap, century, cycle) = LEAP_YEAR_CYCLES;
        let years = |cycle: i32| year.div_euclid(i64::from(cycle));
        let day = year + years(leap) - years(century) + years(cycle) + shift + i64::from(self.day);
        usize::try_from(day.rem_euclid(i64::from(DAYS_PER_WEEK))).unwrap_or(0)
    }

    /// Converts an Excel serial date day (`serial`) in either the 1900 (`date1904 = false`) or
    /// 1904 (`date1904 = true`) date base system into a [`DateTime`] at midnight, or `None` when
    /// `serial` lies outside Excel's valid date range.
    #[must_use]
    pub(crate) fn from_excel_serial(serial: i64, date1904: bool) -> Option<Self> {
        let min = i64::from(!date1904);
        if serial < min || serial > EXCEL_MAX_DATE_SERIAL {
            return None;
        }
        if !date1904 && serial == EXCEL_1900_LEAP_SERIAL {
            return Some(Self::midnight(EXCEL_1900_EPOCH_YEAR, 2, MONTH_DAYS[1] + 1));
        }
        let (epoch, rem) = excel_serial_offset(serial, date1904);
        let (year, month, day) = advance_days_to_ymd(epoch, rem)?;
        Some(Self::midnight(year, month, day))
    }

    /// Converts this calendar date into an Excel serial date day in the 1900 (`date1904 = false`)
    /// or 1904 (`date1904 = true`) system, or `None` before the system's epoch.
    #[must_use]
    pub(crate) fn to_excel_serial(self, date1904: bool) -> Option<i64> {
        if !date1904
            && self.year == EXCEL_1900_EPOCH_YEAR
            && self.month == 2
            && self.day == days_in_month(EXCEL_1900_EPOCH_YEAR, 2) + 1
        {
            return Some(EXCEL_1900_LEAP_SERIAL);
        }
        let epoch = if date1904 {
            EXCEL_1904_EPOCH_YEAR
        } else {
            EXCEL_1900_EPOCH_YEAR
        };
        let days = days_since_epoch(epoch, self.year, self.month, self.day)?;
        Some(if date1904 {
            days
        } else {
            let base = days + 1;
            base + i64::from(base >= EXCEL_1900_LEAP_SERIAL)
        })
    }

    const fn midnight(year: i32, month: u8, day: u8) -> Self {
        Self {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
        }
    }

    /// The English name of this date's month (`count`: 1 = single letter, 3 = 3-letter
    /// abbreviation as `short` shortens it, >= 4 = full name).
    #[must_use]
    pub(crate) fn month_name(self, count: usize, short: ShortMonths) -> String {
        let index = usize::from(self.month.clamp(1, MONTHS_PER_YEAR)) - 1;
        let full = MONTHS.get(index).copied().unwrap_or("");
        if count >= FULL_NAME_LETTERS {
            full.to_owned()
        } else if count == SHORT_NAME_LETTERS && full == "September" && short == ShortMonths::Sept {
            "Sept".to_owned()
        } else {
            full.chars().take(count).collect()
        }
    }

    /// The English name of this date's weekday (`count`: 3 = 3-letter abbreviation, >= 4 = full).
    #[must_use]
    pub(crate) fn weekday_name(self, count: usize) -> String {
        let full = DAYS.get(self.weekday()).copied().unwrap_or("");
        if count >= FULL_NAME_LETTERS {
            full.to_owned()
        } else {
            full.chars().take(count).collect()
        }
    }

    /// Writes the date and time with a date and time picture: `d`, `dd`, `ddd` and `dddd` for
    /// the day and its name, `M` to `MMMM` for the month, `yy` and `yyyy` for the year, `h`,
    /// `hh`, `H` and `HH` for the hour, `m` and `mm` for the minute, `s` and `ss` for the
    /// second, and `AM/PM` or `am/pm`. Text in single quotes and other characters stay as they
    /// are.
    #[must_use]
    pub fn write(self, picture: &str) -> String {
        let chars: Vec<char> = picture.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while let Some(&ch) = chars.get(i) {
            let rest = chars.get(i..).unwrap_or_default();
            let run = rest.iter().take_while(|&&c| c == ch).count();
            let starts = |text: &str, lower: bool| {
                let text = text
                    .chars()
                    .map(|c| if lower { c.to_ascii_lowercase() } else { c });
                rest.iter().copied().take(AM_PM.len()).eq(text)
            };
            if ch == '\'' {
                let end = chars
                    .get(i + 1..)
                    .and_then(|tail| tail.iter().position(|&c| c == '\''))
                    .map_or(chars.len(), |p| i + 1 + p);
                out.extend(chars.get(i + 1..end).unwrap_or_default());
                i = end + 1;
                continue;
            }
            if starts(AM_PM, false) || starts(AM_PM, true) {
                let pm = self.hour >= HOURS_PER_HALF_DAY;
                let text = match (pm, ch == 'A') {
                    (true, true) => "PM",
                    (false, true) => "AM",
                    (true, false) => "pm",
                    (false, false) => "am",
                };
                out.push_str(text);
                i += AM_PM.len();
                continue;
            }
            let wrote = self.field(ch, run, &mut out);
            if wrote {
                i += run;
            } else {
                // Each letter of a run that is no picture item stays as it is. Only the last
                // one can start `AM/PM`, so the others go at once, and the last one goes
                // through the loop again: the run's letters are counted once.
                let kept = run.saturating_sub(1).max(1);
                out.extend(std::iter::repeat_n(ch, kept));
                i += kept;
            }
        }
        out
    }

    /// Writes one picture item of `count` letters `ch`, and returns whether it is one.
    fn field(self, ch: char, count: usize, out: &mut String) -> bool {
        let number = |out: &mut String, value: u32, width: usize| {
            let _ = write!(out, "{value:0width$}");
        };
        let name = |names: &[&str], index: usize, count: usize| {
            let full = names.get(index).copied().unwrap_or("");
            if count == SHORT_NAME_LETTERS {
                full.chars().take(SHORT_NAME_LETTERS).collect()
            } else {
                full.to_owned()
            }
        };
        let hour12 = match self.hour % HOURS_PER_HALF_DAY {
            0 => HOURS_PER_HALF_DAY,
            h => h,
        };
        match (ch, count) {
            ('d', 1 | 2) => number(out, u32::from(self.day), count),
            ('d', _) => out.push_str(&name(&DAYS, self.weekday(), count.min(FULL_NAME_LETTERS))),
            ('M', 1 | 2) => number(out, u32::from(self.month), count),
            ('M', _) => {
                let index = usize::from(self.month.clamp(1, MONTHS_PER_YEAR)) - 1;
                out.push_str(&name(&MONTHS, index, count.min(FULL_NAME_LETTERS)));
            }
            ('y', 1 | 2) => number(
                out,
                self.year.rem_euclid(YEARS_PER_CENTURY).unsigned_abs(),
                2,
            ),
            ('y', _) => number(out, self.year.unsigned_abs(), YEAR_DIGITS),
            ('h', _) => number(out, u32::from(hour12), count.min(2)),
            ('H', _) => number(out, u32::from(self.hour), count.min(2)),
            ('m', _) => number(out, u32::from(self.minute), count.min(2)),
            ('s', _) => number(out, u32::from(self.second), count.min(2)),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::DateTime;

    fn date(year: i32, month: u8, day: u8, hour: u8) -> DateTime {
        DateTime {
            year,
            month,
            day,
            hour,
            minute: 0,
            second: 0,
        }
    }

    #[test]
    fn reads_times_of_date_properties() {
        let utc = DateTime::parse_utc("2018-12-28T13:00:00Z");
        assert_eq!(utc, Some(date(2018, 12, 28, 13)));
        assert_eq!(DateTime::parse_utc("2018-12-28"), None);
        assert_eq!(DateTime::parse_utc("2018-13-28T13:00:00Z"), None);
    }

    #[test]
    fn takes_the_date_of_a_utc_time_in_a_zone_at_midnight() {
        let at = |year, month, day, hour, minute| DateTime {
            year,
            month,
            day,
            hour,
            minute,
            second: 30,
        };
        let day = |year, month, day| date(year, month, day, 0);
        let cases = [
            // Two times early in a UTC day and one late in it, 8 hours east of UTC.
            (at(2026, 1, 15, 3, 30), 480, day(2026, 1, 15)),
            (at(2026, 7, 15, 3, 30), 480, day(2026, 7, 15)),
            (at(2026, 1, 15, 23, 30), 480, day(2026, 1, 16)),
            // The next day ends a month, a year, and February in leap and common years.
            (at(2026, 12, 31, 20, 0), 480, day(2027, 1, 1)),
            (at(2024, 2, 28, 16, 0), 480, day(2024, 2, 29)),
            (at(2023, 2, 28, 16, 0), 480, day(2023, 3, 1)),
            (at(1900, 2, 28, 16, 0), 480, day(1900, 3, 1)),
            (at(2000, 2, 28, 16, 0), 480, day(2000, 2, 29)),
            (at(2026, 4, 30, 15, 59), 480, day(2026, 4, 30)),
            // West of UTC, the day before.
            (at(2026, 3, 1, 2, 0), -300, day(2026, 2, 28)),
            (at(2024, 3, 1, 2, 0), -300, day(2024, 2, 29)),
            (at(2026, 1, 1, 1, 0), -300, day(2025, 12, 31)),
            (at(2026, 5, 1, 4, 59), -300, day(2026, 4, 30)),
            (at(2026, 5, 1, 5, 0), -300, day(2026, 5, 1)),
            // UTC itself drops the time only.
            (at(2026, 1, 15, 23, 59), 0, day(2026, 1, 15)),
        ];
        for (utc, zone, local) in cases {
            assert_eq!(utc.local_date(zone), local, "{utc:?} {zone}");
        }
        assert_eq!(
            day(2026, 1, 15)
                .local_date(480)
                .write(super::PROPERTY_DATE_PICTURE),
            "15/1/2026"
        );
    }

    #[test]
    fn reads_dates_written_as_text() {
        for text in [
            "20 April 2023",
            "20 Apr 2023",
            "April 20, 2023",
            "2023-04-20",
        ] {
            assert_eq!(
                DateTime::parse_text(text),
                Some(date(2023, 4, 20, 0)),
                "{text}"
            );
        }
        for text in ["Unknown", "20 Avril 2023", "32 April 2023", "April"] {
            assert_eq!(DateTime::parse_text(text), None, "{text}");
        }
        assert_eq!(date(2023, 4, 20, 0).write("dd/MM/yyyy"), "20/04/2023");
    }

    const PRINTED: DateTime = DateTime {
        year: 2026,
        month: 9,
        day: 25,
        hour: 14,
        minute: 33,
        second: 2,
    };

    #[test]
    fn writes_dates_and_times_with_pictures() {
        let cases = [
            ("dddd, MMMM d, yyyy", "Friday, September 25, 2026"),
            ("d MMMM yyyy", "25 September 2026"),
            ("yyyy", "2026"),
            ("M/d/yyyy", "9/25/2026"),
            ("dd/MM/yy", "25/09/26"),
            ("ddd d MMM", "Fri 25 Sep"),
            ("dd/MM/yyyy H:mm:ss", "25/09/2026 14:33:02"),
            ("d/M/yyyy h:mm AM/PM", "25/9/2026 2:33 PM"),
            ("h:mm am/pm", "2:33 pm"),
            ("'Week of' d MMMM", "Week of 25 September"),
            ("d.M.yyyy", "25.9.2026"),
            // Letters that are no picture item stay, and the last of a run can start AM/PM.
            ("xxAAAM/PM zz", "xxAAPM zz"),
            ("aaam/pm aAM/PM", "aapm aPM"),
            ("AAM/P", "AA9/P"),
            // A save or print date without a picture, in whole minutes.
            (super::SAVED_DATE_PICTURE, "9/25/2026 2:33:00 PM"),
        ];
        for (picture, text) in cases {
            assert_eq!(PRINTED.write(picture), text, "{picture}");
        }
    }

    #[test]
    fn finds_the_day_of_the_week() {
        let day = |year, month, day| DateTime {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
        };
        assert_eq!(day(2026, 9, 25).write("dddd"), "Friday");
        assert_eq!(day(2000, 1, 1).write("dddd"), "Saturday");
        assert_eq!(day(2024, 2, 29).write("dddd"), "Thursday");
        assert_eq!(day(2026, 11, 5).write("dddd"), "Thursday");
    }

    #[test]
    fn finds_the_day_of_the_week_at_the_ends_of_32_bits_and_before_the_year_1() {
        let day = |year, month, day| DateTime {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
        };
        // The calendar repeats every 400 years: these are the days of 1 January 47, 1 January
        // 352, 31 December 47, and 1 January and 1 March 399.
        assert_eq!(day(i32::MAX, 1, 1).write("dddd"), "Tuesday");
        assert_eq!(day(i32::MIN, 1, 1).write("dddd"), "Tuesday");
        assert_eq!(day(i32::MAX, 12, 31).write("dddd"), "Tuesday");
        assert_eq!(day(-1, 1, 1).write("dddd"), "Friday");
        assert_eq!(day(-1, 3, 1).write("dddd"), "Monday");
    }

    #[test]
    fn converts_excel_1900_serial_dates() {
        let day = |y, m, d| DateTime::midnight(y, m, d);
        assert_eq!(DateTime::from_excel_serial(0, false), None);
        let cases = [
            (1, day(1900, 1, 1)),
            (59, day(1900, 2, 28)),
            (60, day(1900, 2, 29)),
            (61, day(1900, 3, 1)),
            (45292, day(2024, 1, 1)),
            (45351, day(2024, 2, 29)),
            (45627, day(2024, 12, 1)),
        ];
        for (serial, expected) in cases {
            assert_eq!(DateTime::from_excel_serial(serial, false), Some(expected));
            assert_eq!(expected.to_excel_serial(false), Some(serial));
        }
    }

    #[test]
    fn converts_excel_1904_serial_dates() {
        let day = |y, m, d| DateTime::midnight(y, m, d);
        assert_eq!(DateTime::from_excel_serial(-1, true), None);
        let cases = [(0, day(1904, 1, 1)), (43830, day(2024, 1, 1))];
        for (serial, expected) in cases {
            assert_eq!(DateTime::from_excel_serial(serial, true), Some(expected));
            assert_eq!(expected.to_excel_serial(true), Some(serial));
        }
    }
}
