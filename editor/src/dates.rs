//! Calendar dates of the clock: the date of a day count since the Unix epoch, and the time now in
//! the form that a comment's `w:date` holds, such as `2026-12-25T10:11:12Z`.

use web_time::{SystemTime, UNIX_EPOCH};

/// The seconds of a day.
const DAY_SECONDS: u64 = 86_400;

/// Converts days since Unix epoch (`1970-01-01`) to `(year, month 1..=12, day 1..=31)` using
/// Howard Hinnant's civil-from-days algorithm (pure integer math, zero external dependencies).
#[must_use]
pub const fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

/// The UTC time `seconds` after the Unix epoch, to the second, as Word writes the date of a
/// comment or a tracked change: `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn utc_text(seconds: u64) -> String {
    let days = i64::try_from(seconds / DAY_SECONDS).unwrap_or(i64::MAX / 2);
    let (year, month, day) = civil_from_days(days);
    let rest = seconds % DAY_SECONDS;
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The time now on the clock of the computer or the browser, as [`utc_text`] writes it; none
/// when the clock stands before the Unix epoch.
#[must_use]
pub fn utc_now_text() -> Option<String> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    Some(utc_text(since.as_secs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_takes_the_form_of_a_comment_date() {
        assert_eq!(utc_text(0), "1970-01-01T00:00:00Z");
        // 2026-12-25 10:11:12 UTC.
        assert_eq!(utc_text(1_798_193_472), "2026-12-25T10:11:12Z");
        // The last second of a leap day.
        assert_eq!(utc_text(951_868_799), "2000-02-29T23:59:59Z");
    }
}
