//! Serial numeric date axes (`<c:dateAx>`, ECMA-376 Part 1, 21.2.2.40): calendar time-unit
//! slots, Excel date format codes (`mmm-yy`, `mmm yyyy`, `yyyy-mm`, `m/d/yyyy`, `d-mmm-yy`,
//! `mm/dd/yyyy`, etc.), and series scatter onto the uniform calendar grid.

use std::fmt::Write as _;

use f_office_units::scale::TENTHS;
use f_office_xml::{Document, NodeId};

use super::error_bars::{ErrorBarValue, ErrorBars};
use super::label_format::{DigitShape, without_languages};
use super::{
    Axis, AxisKind, CategoryCache, ChartReason, ChartSeries, Decimal, FormatCode, LabelPlace,
    LabelPosition, PlotRules, Series, SeriesFill, SeriesLabels, Values, own, plain_written,
    val_case,
};
use crate::configuration::Region;
use crate::dates::{DateTime, ShortMonths, days_in_month};
use crate::params::{
    CHART_DATE_AUTO_MAX_TICKS, DAYS_PER_WEEK, FULL_NAME_LETTERS, MAX_CHART_DATE_SLOTS,
    MONTHS_PER_YEAR, SHORT_NAME_LETTERS, YEAR_DIGITS, YEARS_PER_CENTURY,
};
use crate::reader::PartReader;

/// `ST_TimeUnit` (ECMA-376 Part 1, 21.2.3.49): base, major, or minor unit of a `<c:dateAx>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TimeUnit {
    /// Whole calendar days (`days`).
    Days,
    /// Whole calendar months (`months`).
    Months,
    /// Whole calendar years (`years`).
    Years,
}

/// `ST_TimeUnit` lookup table.
const TIME_UNITS: &Values<TimeUnit> = &Values::new(&[
    own("days", TimeUnit::Days),
    own("months", TimeUnit::Months),
    own("years", TimeUnit::Years),
]);

/// Reads an optional `ST_TimeUnit` child (`baseTimeUnit`, `majorTimeUnit`, `minorTimeUnit`).
pub(super) fn read_time_unit(
    reader: &mut PartReader,
    node: NodeId,
    name: &str,
) -> Option<TimeUnit> {
    val_case(reader, node, name, TIME_UNITS)
}

/// Reads the raw `formatCode` attribute of `<c:numFmt>` on `axis`, regardless of `sourceLinked`.
pub(super) fn axis_num_fmt(doc: &Document, axis: NodeId) -> Option<FormatCode> {
    let fmt = doc.child(axis, crate::ns::C, "numFmt")?;
    let code = doc.attribute(fmt, None, "formatCode")?;
    (!code.is_empty()).then(|| FormatCode(code.to_owned()))
}

/// Parsed pure-date Excel number format code for `<c:dateAx>` category labels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DateFormat {
    parts: Vec<DatePart>,
    short_months: ShortMonths,
    digits: DigitShape,
}

/// One token in a [`DateFormat`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum DatePart {
    Day(usize),
    Month(usize),
    Year(usize),
    Literal(String),
}

impl DatePart {
    /// Whether the part writes the name of a day or a month, not a number or a text.
    const fn is_name(&self) -> bool {
        !matches!(
            self,
            Self::Day(..=2) | Self::Month(..=2) | Self::Year(_) | Self::Literal(_)
        )
    }
}

impl DateFormat {
    /// Parses a pure Excel date format code (such as `mmm-yy`, `mmm yyyy`, `yyyy-mm`, `m/d/yyyy`,
    /// `d-mmm-yy`, `mm/dd/yyyy`, `[$-409]mmm-yy;@`), returning `None` for non-date, time,
    /// numeric, non-English locale, or unsupported codes. A code that names no language takes the
    /// month names of the machine's `region`, and two codes stand for the region's own dates
    /// ([`region_code`]).
    pub(super) fn parse(raw: &str, region: Region) -> Option<Self> {
        let primary = strip_trailing_text_section(raw)?;
        let language = date_language(primary)?;
        let (written, [digits, ..]) = without_languages(primary);
        let body = region_code(&written, language, region).unwrap_or(&written);
        let short_months = language.short_months(region);
        let chars: Vec<char> = body.chars().collect();
        let mut parts = Vec::new();
        let mut has_field = false;
        let mut i = 0;
        while let Some(&ch) = chars.get(i) {
            i = parse_date_token(&chars, i, ch, &mut parts, &mut has_field)?;
        }
        let known = language != DateLanguage::Other || !parts.iter().any(DatePart::is_name);
        (has_field && known).then_some(Self {
            parts,
            short_months,
            digits,
        })
    }

    /// Whether the format writes a space, at which a label can break.
    fn has_space(&self) -> bool {
        (self.parts.iter())
            .any(|part| matches!(part, DatePart::Literal(text) if text.contains(' ')))
    }

    /// Formats Excel serial day `serial` under `date1904` into a label string.
    pub(super) fn format_serial(&self, serial: i64, date1904: bool) -> Option<String> {
        let dt = DateTime::from_excel_serial(serial, date1904)?;
        let mut out = String::new();
        for part in &self.parts {
            write_date_part((dt, self.short_months), part, &mut out);
        }
        Some(self.digits.shaped(out))
    }
}

/// Splits optional trailing `;@` (or empty) text section from a date format code.
fn strip_trailing_text_section(raw: &str) -> Option<&str> {
    let mut parts = raw.split(';');
    let first = parts.next()?.trim();
    if first.is_empty() {
        return None;
    }
    for extra in parts {
        let trimmed = extra.trim();
        if !trimmed.is_empty() && trimmed != "@" {
            return None;
        }
    }
    Some(first)
}

/// The language that a date format code names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DateLanguage {
    /// None: the region of the machine gives it.
    Region,
    /// The region's long date (`[$-F800]`, `[$-x-sysdate]`).
    RegionLongDate,
    /// The English of one country, with the way in which it shortens the month names.
    English(ShortMonths),
    /// Another language, whose names of months and days F-Office does not know. It changes
    /// nothing in a date of numbers.
    Other,
}

impl DateLanguage {
    /// How the language shortens the month names on a machine in `region`.
    const fn short_months(self, region: Region) -> ShortMonths {
        match (self, region) {
            (Self::English(short), _) => short,
            (_, Region::EnUs) => ShortMonths::ThreeLetters,
            (_, Region::EnSg) => ShortMonths::Sept,
        }
    }
}

/// The code of the date that Word writes for `code` in the order of the machine's `region`: its
/// short date for `m/d/yyyy` without a language, and its long date for a code whose language
/// asks for it. `None` when Word writes the code as it stands, as `en-US` does with both.
fn region_code(code: &str, language: DateLanguage, region: Region) -> Option<&'static str> {
    match (region, language) {
        (Region::EnSg, DateLanguage::Region) if code.eq_ignore_ascii_case("m/d/yyyy") => {
            Some("d/m/yyyy")
        }
        (Region::EnSg, DateLanguage::RegionLongDate) => Some("dddd, d mmmm yyyy"),
        (Region::EnUs | Region::EnSg, _) => None,
    }
}

/// The language that the last `[$...]` bracket of `code` names, or `None` for a bracket that is no
/// language.
fn date_language(code: &str) -> Option<DateLanguage> {
    let mut brackets = code.split('[').skip(1);
    brackets.try_fold(DateLanguage::Region, |_, rest| {
        date_bracket(rest.split_once(']')?.0)
    })
}

/// The language of the bracket token `token` inside `[...]`, or `None` for a token that names
/// none.
fn date_bracket(token: &str) -> Option<DateLanguage> {
    let rest = token.strip_prefix('$')?;
    if rest.is_empty() {
        return Some(DateLanguage::Region);
    }
    match rest.strip_prefix('-')?.to_ascii_lowercase().as_str() {
        // The United States, Great Britain, Australia and Canada.
        "409" | "0409" | "809" | "0809" | "c09" | "0c09" | "1009" | "en-us" | "en-gb" | "en-au"
        | "en-ca" => Some(DateLanguage::English(ShortMonths::ThreeLetters)),
        // New Zealand and Ireland.
        "1409" | "1809" => Some(DateLanguage::English(ShortMonths::Sept)),
        "f800" | "x-sysdate" => Some(DateLanguage::RegionLongDate),
        _ => Some(DateLanguage::Other),
    }
}

/// Consumes one token at `chars[i]` into `parts`, returning the next index.
fn parse_date_token(
    chars: &[char],
    i: usize,
    ch: char,
    parts: &mut Vec<DatePart>,
    has_field: &mut bool,
) -> Option<usize> {
    match ch {
        '\\' => {
            let escaped = *chars.get(i + 1)?;
            parts.push(DatePart::Literal(escaped.to_string()));
            Some(i + 2)
        }
        '_' => {
            let _ = *chars.get(i + 1)?;
            parts.push(DatePart::Literal(" ".to_owned()));
            Some(i + 2)
        }
        '"' => {
            let tail = chars.get(i + 1..)?;
            let rel = tail.iter().position(|&c| c == '"')?;
            let text: String = tail.get(..rel)?.iter().collect();
            parts.push(DatePart::Literal(text));
            Some(i + rel + 2)
        }
        '-' | '/' | '.' | ',' | ' ' | '\'' => {
            parts.push(DatePart::Literal(ch.to_string()));
            Some(i + 1)
        }
        'd' | 'D' | 'm' | 'M' | 'y' | 'Y' => {
            let lower = ch.to_ascii_lowercase();
            let run = chars
                .get(i..)?
                .iter()
                .take_while(|c| c.to_ascii_lowercase() == lower)
                .count();
            let part = date_field_part(lower, run)?;
            *has_field = true;
            parts.push(part);
            Some(i + run)
        }
        _ => None,
    }
}

/// Maps a run of `run` copies of `'d'`, `'m'`, or `'y'` into a [`DatePart`].
const fn date_field_part(ch: char, run: usize) -> Option<DatePart> {
    match ch {
        'd' if run >= 1 && run <= FULL_NAME_LETTERS => Some(DatePart::Day(run)),
        'm' if run >= 1 && run <= FULL_NAME_LETTERS + 1 => Some(DatePart::Month(run)),
        'y' if run == 2 || run == SHORT_NAME_LETTERS || run == YEAR_DIGITS => {
            Some(DatePart::Year(run))
        }
        _ => None,
    }
}

/// Writes one [`DatePart`] for `dt` onto `out`.
fn write_date_part((dt, short_months): (DateTime, ShortMonths), part: &DatePart, out: &mut String) {
    match part {
        DatePart::Day(1) => {
            let _ = write!(out, "{}", dt.day);
        }
        DatePart::Day(2) => {
            let _ = write!(out, "{:02}", dt.day);
        }
        DatePart::Day(n) => out.push_str(&dt.weekday_name(*n)),
        DatePart::Month(1) => {
            let _ = write!(out, "{}", dt.month);
        }
        DatePart::Month(2) => {
            let _ = write!(out, "{:02}", dt.month);
        }
        DatePart::Month(n) if *n == FULL_NAME_LETTERS + 1 => {
            out.push_str(&dt.month_name(1, short_months));
        }
        DatePart::Month(n) => out.push_str(&dt.month_name(*n, short_months)),
        DatePart::Year(2) => {
            let yy = dt.year.rem_euclid(YEARS_PER_CENTURY);
            let _ = write!(out, "{yy:02}");
        }
        DatePart::Year(_) => {
            let _ = write!(out, "{:04}", dt.year);
        }
        DatePart::Literal(text) => out.push_str(text),
    }
}

/// Truncates/floors a [`Decimal`] to its whole integer part (`floor(d)`), or `None` on overflow.
pub(super) fn decimal_floor_int(value: Decimal) -> Option<i64> {
    let digits = i128::from(value.digits);
    let whole = if value.exponent >= 0 {
        let pow = i128::from(TENTHS).checked_pow(u32::try_from(value.exponent).ok()?)?;
        digits.checked_mul(pow)?
    } else {
        let drop = u32::try_from(-value.exponent).ok()?;
        match i128::from(TENTHS).checked_pow(drop) {
            Some(pow) => digits.div_euclid(pow),
            None => i128::from(-(i8::from(digits < 0))),
        }
    };
    i64::try_from(whole).ok()
}

/// Maps an Excel serial day `serial` to a monotone integer slot index in `unit`.
fn date_slot(serial: i64, unit: TimeUnit, date1904: bool) -> Option<i64> {
    let dt = DateTime::from_excel_serial(serial, date1904)?;
    match unit {
        TimeUnit::Days => Some(serial),
        TimeUnit::Months => {
            Some(i64::from(dt.year) * i64::from(MONTHS_PER_YEAR) + i64::from(dt.month - 1))
        }
        TimeUnit::Years => Some(i64::from(dt.year)),
    }
}

/// Inverse of [`date_slot`]: canonical Excel serial day (day 1 for months/years) for `slot`.
fn slot_serial(slot: i64, unit: TimeUnit, date1904: bool) -> Option<i64> {
    match unit {
        TimeUnit::Days => {
            DateTime::from_excel_serial(slot, date1904)?;
            Some(slot)
        }
        TimeUnit::Months => {
            let mpy = i64::from(MONTHS_PER_YEAR);
            let year = i32::try_from(slot.div_euclid(mpy)).ok()?;
            let month = u8::try_from(slot.rem_euclid(mpy) + 1).ok()?;
            DateTime {
                year,
                month,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
            }
            .to_excel_serial(date1904)
        }
        TimeUnit::Years => {
            let year = i32::try_from(slot).ok()?;
            DateTime {
                year,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
            }
            .to_excel_serial(date1904)
        }
    }
}

/// Output of expanding a serial numeric `<c:dateAx>` onto a uniform calendar-slot grid.
pub(super) struct ExpandedDateAxis {
    pub(super) category_names: Vec<String>,
    pub(super) label_skip: Option<u32>,
    pub(super) empty_date_slots: Vec<Vec<bool>>,
    pub(super) major_ticks: Vec<usize>,
    pub(super) raw_point_labels: Vec<String>,
}

/// Returns whether the first series carries numeric categories (`<c:cat><c:numRef>` or `<c:numLit>`)
/// with at least one non-blank entry.
pub(super) fn has_numeric_categories(series: &[ChartSeries]) -> bool {
    series.first().is_some_and(|s| {
        matches!(
            &s.categories,
            CategoryCache::Numbers { points, .. } if points.iter().any(Option::is_some)
        )
    })
}

/// Whether `axis` is a supported serial numeric `<c:dateAx>` under `rules`.
pub(super) fn is_numeric_date_axis(
    axis: &Axis,
    numeric_categories: bool,
    rules: PlotRules,
) -> bool {
    axis.kind == AxisKind::Date
        && numeric_categories
        && rules.draws_style_look()
        && axis.scaling.log_base.is_none()
        && axis.major_unit.is_none_or(Decimal::is_positive)
        && axis
            .scaling
            .min
            .zip(axis.scaling.max)
            .is_none_or(|(lo, hi)| lo <= hi)
}

/// Whether `axis` is a serial numeric `<c:dateAx>` over the categories of `series` that writes
/// its labels in a date format without a space, under `rules`.
pub(super) fn writes_unspaced_dates(axis: &Axis, series: &[ChartSeries], rules: PlotRules) -> bool {
    let code = effective_date_format_code(axis, series.first().map(|first| &first.categories));
    is_numeric_date_axis(axis, has_numeric_categories(series), rules)
        && DateFormat::parse(&code.0, rules.region()).is_some_and(|format| !format.has_space())
}

/// Expands `series` (and `error_bars`) onto the uniform calendar grid of `axis`, returning the
/// slot count, formatted category labels, optional explicit tick skip, and per-series empty-slot
/// masks for connecting line series across unpopulated date gaps.
pub(super) fn expand_date_axis(
    axis: &Axis,
    raw_categories: &[CategoryCache],
    series: &mut [Series],
    error_bars: &mut [Option<ErrorBars>],
    (date_1904, rules): (bool, PlotRules),
) -> Result<ExpandedDateAxis, ChartReason> {
    let base_unit = axis.base_time_unit.unwrap_or(TimeUnit::Days);
    let series_slots = collect_series_slots(raw_categories, base_unit, date_1904)?;
    let (min_slot, max_slot) = resolve_slot_bounds(axis, &series_slots, base_unit, date_1904)?;
    let count = usize::try_from(max_slot.checked_sub(min_slot).ok_or(ChartReason::Axes)? + 1)
        .ok()
        .filter(|&n| n > 0 && n <= MAX_CHART_DATE_SLOTS)
        .ok_or(ChartReason::Axes)?;
    let (label_skip, tick_mask, major_ticks) =
        resolve_major_ticks(axis, (min_slot, max_slot, count), base_unit, date_1904)?;
    let format_code = effective_date_format_code(axis, raw_categories.first());
    let raw_point_labels = format_raw_point_labels(
        series_slots.first().map_or(&[], Vec::as_slice),
        (base_unit, date_1904),
        &format_code,
        rules,
    )?;
    let category_names = if axis.deleted || axis.labels == LabelPosition::None {
        vec![String::new(); count]
    } else {
        format_slot_labels(
            (min_slot, count),
            (base_unit, date_1904),
            tick_mask.as_deref(),
            &format_code,
            rules,
        )?
    };
    let mut empty_date_slots = Vec::with_capacity(series.len());
    for (idx, one) in series.iter_mut().enumerate() {
        let slots = series_slots
            .get(idx)
            .or_else(|| series_slots.first())
            .ok_or(ChartReason::Axes)?;
        let empty = scatter_series(
            one,
            error_bars.get_mut(idx).and_then(Option::as_mut),
            slots,
            min_slot,
            count,
        )?;
        empty_date_slots.push(empty);
    }
    Ok(ExpandedDateAxis {
        category_names,
        label_skip,
        empty_date_slots,
        major_ticks,
        raw_point_labels,
    })
}

/// Converts each series' numeric category cache into calendar slot indices in `unit`.
fn collect_series_slots(
    raw_categories: &[CategoryCache],
    unit: TimeUnit,
    date1904: bool,
) -> Result<Vec<Vec<Option<i64>>>, ChartReason> {
    let mut all: Vec<Vec<Option<i64>>> = Vec::with_capacity(raw_categories.len());
    for cache in raw_categories {
        let CategoryCache::Numbers { points, .. } = cache else {
            if matches!(cache, CategoryCache::Omitted)
                && let Some(first) = all.first()
            {
                all.push(first.clone());
                continue;
            }
            return Err(ChartReason::Axes);
        };
        let mut slots = Vec::with_capacity(points.len());
        for pt in points {
            match pt {
                Some(dec) => {
                    let serial = decimal_floor_int(*dec).ok_or(ChartReason::Axes)?;
                    let slot = date_slot(serial, unit, date1904).ok_or(ChartReason::Axes)?;
                    slots.push(Some(slot));
                }
                None => slots.push(None),
            }
        }
        all.push(slots);
    }
    Ok(all)
}

/// Resolves `[min_slot, max_slot]` from data bounds and explicit `<c:scaling>` `min`/`max`.
fn resolve_slot_bounds(
    axis: &Axis,
    series_slots: &[Vec<Option<i64>>],
    unit: TimeUnit,
    date1904: bool,
) -> Result<(i64, i64), ChartReason> {
    let mut data_min = None::<i64>;
    let mut data_max = None::<i64>;
    for slots in series_slots {
        for &slot in slots.iter().flatten() {
            data_min = Some(data_min.map_or(slot, |cur| cur.min(slot)));
            data_max = Some(data_max.map_or(slot, |cur| cur.max(slot)));
        }
    }
    let (data_min, data_max) = (
        data_min.ok_or(ChartReason::Axes)?,
        data_max.ok_or(ChartReason::Axes)?,
    );
    let bound_slot = |dec: Option<Decimal>, fallback: i64| -> Result<i64, ChartReason> {
        match dec {
            Some(d) => {
                let serial = decimal_floor_int(d).ok_or(ChartReason::Axes)?;
                date_slot(serial, unit, date1904).ok_or(ChartReason::Axes)
            }
            None => Ok(fallback),
        }
    };
    let min_slot = bound_slot(axis.scaling.min, data_min)?;
    let max_slot = bound_slot(axis.scaling.max, data_max)?;
    if min_slot > max_slot || data_min < min_slot || data_max > max_slot {
        return Err(ChartReason::Axes);
    }
    Ok((min_slot, max_slot))
}

/// Automatic `(major_unit, major_time_unit)` for a daily `<c:dateAx>` when `<c:majorUnit>` is
/// omitted: picks the finest calendar step in Word's sequence (`1d, 2d, 7d, 1mo, 2mo, 3mo, 6mo,
/// 1yr, 2yr, 5yr, 10yr`) whose major tick count across `[min_slot, max_slot]` stays within
/// [`CHART_DATE_AUTO_MAX_TICKS`].
fn auto_daily_major_step(
    (min_slot, max_slot, count): (i64, i64, usize),
    date1904: bool,
) -> Option<(u32, TimeUnit)> {
    let week = DAYS_PER_WEEK.unsigned_abs();
    let half_year = u32::from(MONTHS_PER_YEAR / 2);
    let quarter_year = half_year / 2;
    let decade = u32::try_from(TENTHS).unwrap_or(1);
    let half_decade = decade / 2;
    let ladder = [
        (1, TimeUnit::Days),
        (2, TimeUnit::Days),
        (week, TimeUnit::Days),
        (1, TimeUnit::Months),
        (2, TimeUnit::Months),
        (quarter_year, TimeUnit::Months),
        (half_year, TimeUnit::Months),
        (1, TimeUnit::Years),
        (2, TimeUnit::Years),
        (half_decade, TimeUnit::Years),
        (decade, TimeUnit::Years),
    ];
    let span = max_slot.saturating_sub(min_slot);
    for (step, unit) in ladder {
        let ticks = match unit {
            TimeUnit::Days => usize::try_from(span / i64::from(step) + 1).unwrap_or(usize::MAX),
            TimeUnit::Months | TimeUnit::Years => {
                calendar_day_tick_mask((min_slot, max_slot, count), step, unit, date1904)
                    .map_or(usize::MAX, |(_, edges)| edges.len())
            }
        };
        if ticks <= CHART_DATE_AUTO_MAX_TICKS {
            return if step == 1 && unit == TimeUnit::Days {
                None
            } else {
                Some((step, unit))
            };
        }
    }
    Some((decade, TimeUnit::Years))
}

/// Resolves explicit or automatic `majorUnit` / `majorTimeUnit` into `(label_skip, tick_mask,
/// major_tick_edges)`: either a uniform `tickLblSkip` or a per-slot tick visibility mask (when
/// stepping months/years on a daily base axis), plus the boundary indices `0..=count` where major
/// ticks stand.
#[allow(clippy::type_complexity)]
fn resolve_major_ticks(
    axis: &Axis,
    (min_slot, max_slot, count): (i64, i64, usize),
    base_unit: TimeUnit,
    date1904: bool,
) -> Result<(Option<u32>, Option<Vec<bool>>, Vec<usize>), ChartReason> {
    let (step, major_unit) = match axis.major_unit {
        Some(unit_dec) => {
            let step = decimal_floor_int(unit_dec)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&v| v >= 1)
                .ok_or(ChartReason::Axes)?;
            (step, axis.major_time_unit.unwrap_or(base_unit))
        }
        None if axis.label_skip.is_none() && base_unit == TimeUnit::Days => {
            let Some(auto) = auto_daily_major_step((min_slot, max_slot, count), date1904) else {
                return Ok((None, None, Vec::new()));
            };
            auto
        }
        None => return Ok((axis.label_skip, None, Vec::new())),
    };
    match (base_unit, major_unit) {
        (TimeUnit::Days, TimeUnit::Days)
        | (TimeUnit::Months, TimeUnit::Months)
        | (TimeUnit::Years, TimeUnit::Years) => {
            let stride = usize::try_from(step).map_err(|_| ChartReason::Axes)?;
            let ticks = if stride > 1 {
                (0..=count).step_by(stride).collect()
            } else {
                Vec::new()
            };
            Ok((Some(step), None, ticks))
        }
        (TimeUnit::Months, TimeUnit::Years) => {
            let months = step
                .checked_mul(u32::from(MONTHS_PER_YEAR))
                .ok_or(ChartReason::Axes)?;
            let stride = usize::try_from(months).map_err(|_| ChartReason::Axes)?;
            let ticks = (0..=count).step_by(stride).collect();
            Ok((Some(months), None, ticks))
        }
        (TimeUnit::Days, TimeUnit::Months | TimeUnit::Years) => {
            let (mask, ticks) =
                calendar_day_tick_mask((min_slot, max_slot, count), step, major_unit, date1904)?;
            Ok((None, Some(mask), ticks))
        }
        _ => Err(ChartReason::Axes),
    }
}

/// Builds a boolean mask over `count` daily slots and boundary tick edges (`0..=count`) stepped by
/// `step` `major_unit`s starting from `min_slot`.
fn calendar_day_tick_mask(
    (min_slot, max_slot, count): (i64, i64, usize),
    step: u32,
    major_unit: TimeUnit,
    date1904: bool,
) -> Result<(Vec<bool>, Vec<usize>), ChartReason> {
    let start = DateTime::from_excel_serial(min_slot, date1904).ok_or(ChartReason::Axes)?;
    let mut mask = vec![false; count];
    let mut ticks = Vec::new();
    let step_i64 = i64::from(step);
    let mpy = i64::from(MONTHS_PER_YEAR);
    let start_months = i64::from(start.year) * mpy + i64::from(start.month - 1);
    for k in 0..=count {
        let k_i64 = i64::try_from(k).map_err(|_| ChartReason::Axes)?;
        let (year, month) = match major_unit {
            TimeUnit::Months => {
                let m = start_months
                    .checked_add(k_i64 * step_i64)
                    .ok_or(ChartReason::Axes)?;
                (
                    i32::try_from(m.div_euclid(mpy)).map_err(|_| ChartReason::Axes)?,
                    u8::try_from(m.rem_euclid(mpy) + 1).map_err(|_| ChartReason::Axes)?,
                )
            }
            TimeUnit::Years => (
                start
                    .year
                    .checked_add(i32::try_from(k_i64 * step_i64).map_err(|_| ChartReason::Axes)?)
                    .ok_or(ChartReason::Axes)?,
                start.month,
            ),
            TimeUnit::Days => return Err(ChartReason::Axes),
        };
        let dt = DateTime {
            year,
            month,
            day: start.day.min(days_in_month(year, month)),
            hour: 0,
            minute: 0,
            second: 0,
        };
        let Some(serial) = dt.to_excel_serial(date1904) else {
            break;
        };
        let Some(edge) = usize::try_from(serial - min_slot).ok() else {
            continue;
        };
        if edge > count {
            break;
        }
        ticks.push(edge);
        if serial <= max_slot
            && let Some(slot) = mask.get_mut(edge)
        {
            *slot = true;
        }
    }
    Ok((mask, ticks))
}

/// Chooses the effective format code for a `<c:dateAx>`: own unlinked `c:numFmt`, else cache
/// `c:formatCode` when non-General, else linked `c:numFmt/@formatCode`, else `"General"`.
fn effective_date_format_code(axis: &Axis, first: Option<&CategoryCache>) -> FormatCode {
    if let Some(own) = &axis.own_format {
        return own.clone();
    }
    if let Some(CategoryCache::Numbers { format, .. }) = first
        && !format.is_general()
    {
        return format.clone();
    }
    if let Some(linked) = &axis.raw_format {
        return linked.clone();
    }
    FormatCode::general()
}

/// Formatter for one `<c:dateAx>` slot (either a parsed [`DateFormat`] or a general number format).
enum SlotFormatter {
    Date(DateFormat),
    Number(super::LabelFormat),
}

impl SlotFormatter {
    fn of(format_code: &FormatCode, rules: PlotRules) -> Result<Self, ChartReason> {
        if let Some(df) = DateFormat::parse(&format_code.0, rules.region()) {
            Ok(Self::Date(df))
        } else {
            Ok(Self::Number(
                format_code
                    .decided(rules, LabelPlace::CategoryAxis)
                    .ok_or(ChartReason::OtherNumberFormat)?,
            ))
        }
    }

    fn format_slot(
        &self,
        slot: i64,
        (unit, date1904): (TimeUnit, bool),
    ) -> Result<String, ChartReason> {
        let serial = slot_serial(slot, unit, date1904).ok_or(ChartReason::Axes)?;
        match self {
            Self::Date(df) => df.format_serial(serial, date1904).ok_or(ChartReason::Axes),
            Self::Number(nf) => {
                let dec = Decimal {
                    digits: serial,
                    exponent: 0,
                };
                plain_written(&nf.write(dec).ok_or(ChartReason::OtherNumberFormat)?)
                    .ok_or(ChartReason::OtherNumberFormat)
            }
        }
    }
}

/// Formats the raw populated data points of series 0 for a single-series varied `<c:dateAx>`
/// legend.
fn format_raw_point_labels(
    slots: &[Option<i64>],
    (unit, date1904): (TimeUnit, bool),
    format_code: &FormatCode,
    rules: PlotRules,
) -> Result<Vec<String>, ChartReason> {
    let fmt = SlotFormatter::of(format_code, rules)?;
    let mut out = Vec::with_capacity(slots.len());
    for slot in slots.iter().flatten().copied() {
        out.push(fmt.format_slot(slot, (unit, date1904))?);
    }
    Ok(out)
}

/// Formats the `count` calendar slot labels starting at `min_slot`.
fn format_slot_labels(
    (min_slot, count): (i64, usize),
    (unit, date1904): (TimeUnit, bool),
    tick_mask: Option<&[bool]>,
    format_code: &FormatCode,
    rules: PlotRules,
) -> Result<Vec<String>, ChartReason> {
    let fmt = SlotFormatter::of(format_code, rules)?;
    let mut labels = Vec::with_capacity(count);
    for k in 0..count {
        if tick_mask.is_some_and(|mask| !mask.get(k).copied().unwrap_or(false)) {
            labels.push(String::new());
            continue;
        }
        let slot = min_slot + i64::try_from(k).map_err(|_| ChartReason::Axes)?;
        labels.push(fmt.format_slot(slot, (unit, date1904))?);
    }
    Ok(labels)
}

/// Scatters one series' values, point labels, per-point bar fills, and custom error bars from raw
/// point indices onto `0..count` calendar slots, returning a boolean mask of unpopulated slots.
fn scatter_series(
    one: &mut Series,
    error_bar: Option<&mut ErrorBars>,
    slots: &[Option<i64>],
    min_slot: i64,
    count: usize,
) -> Result<Vec<bool>, ChartReason> {
    let mut scattered = vec![None; count];
    let mut empty = vec![true; count];
    let mut mapping: Vec<Option<usize>> = vec![None; one.values.len()];
    for (i, (&val, slot_opt)) in one.values.iter().zip(slots).enumerate() {
        let Some(slot) = *slot_opt else {
            continue;
        };
        let target = usize::try_from(slot - min_slot).map_err(|_| ChartReason::Axes)?;
        let Some(dest) = scattered.get_mut(target) else {
            return Err(ChartReason::Axes);
        };
        let Some(is_empty) = empty.get_mut(target) else {
            return Err(ChartReason::Axes);
        };
        if !*is_empty && val.is_some() {
            return Err(ChartReason::Axes);
        }
        *dest = val;
        *is_empty = false;
        if let Some(slot_map) = mapping.get_mut(i) {
            *slot_map = Some(target);
        }
    }
    one.values = scattered;
    remap_series_extras(one, error_bar, &mapping, count);
    Ok(empty)
}

/// Remaps per-point label overrides/formats, bar fills, and custom error bars using `mapping`.
fn remap_series_extras(
    one: &mut Series,
    error_bar: Option<&mut ErrorBars>,
    mapping: &[Option<usize>],
    count: usize,
) {
    let remap_idx = |idx: usize| mapping.get(idx).copied().flatten();
    if let SeriesLabels::Values(labels) = &mut one.labels {
        labels.point_formats = std::mem::take(&mut labels.point_formats)
            .into_iter()
            .filter_map(|(i, f)| Some((remap_idx(i)?, f)))
            .collect();
        labels.point_overrides = std::mem::take(&mut labels.point_overrides)
            .into_iter()
            .filter_map(|(i, ov)| Some((remap_idx(i)?, ov)))
            .collect();
    }
    remap_series_fill(&mut one.fill, mapping, count);
    if let Some(eb) = error_bar {
        remap_error_bars(eb, mapping, count);
    }
}

/// Remaps per-point fill vectors on `fill` onto `0..count` slots using `mapping`.
fn remap_series_fill(fill: &mut SeriesFill, mapping: &[Option<usize>], count: usize) {
    match fill {
        SeriesFill::Points(colors) => {
            if let Some(first) = colors.first().cloned() {
                let mut out = vec![first; count];
                for (i, c) in colors.iter().enumerate() {
                    if let Some(dest) = mapping
                        .get(i)
                        .copied()
                        .flatten()
                        .and_then(|t| out.get_mut(t))
                    {
                        *dest = c.clone();
                    }
                }
                *colors = out;
            }
        }
        SeriesFill::BarPoints { base, points, .. } => {
            let mut out = vec![(**base).clone(); count];
            for (i, p) in points.iter().enumerate() {
                if let Some(dest) = mapping
                    .get(i)
                    .copied()
                    .flatten()
                    .and_then(|t| out.get_mut(t))
                {
                    *dest = p.clone();
                }
            }
            *points = out;
        }
        SeriesFill::Color(_)
        | SeriesFill::Gradient(_)
        | SeriesFill::Pattern(_)
        | SeriesFill::None => {}
    }
}

/// Remaps custom per-point error-bar arrays onto `0..count` slots using `mapping`.
fn remap_error_bars(eb: &mut ErrorBars, mapping: &[Option<usize>], count: usize) {
    let ErrorBarValue::Custom { plus, minus } = &mut eb.value else {
        return;
    };
    for vec in [plus, minus] {
        let mut out = vec![None; count];
        for (i, &v) in vec.iter().enumerate() {
            if let Some(dest) = mapping
                .get(i)
                .copied()
                .flatten()
                .and_then(|t| out.get_mut(t))
            {
                *dest = v;
            }
        }
        *vec = out;
    }
}
