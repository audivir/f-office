//! The lengths that the chrome shows and reads, in the unit that the person chose
//! ([`MeasurementUnit`]): the dialogs' lengths as Word writes them (`1.25"`, `3.18 cm`,
//! `31.8 mm`), the lengths that the person types in any of Word's units, the paper sizes of Page
//! setup and the marks of the rulers. The spacing dialog's points (`12 pt`) and line multiples
//! (`3`) do not depend on the unit. The document keeps every length in twips, and a unit changes
//! only what the person sees and types.

use f_office_units::Length;
use gpui::{App, SharedString};

use super::command::Twips;
use crate::contract::MeasurementUnit;
use crate::i18n::{MessageKey, t};

/// Twips in an inch, as a fraction: 1440 / 1.
const TWIPS_PER_INCH: Ratio = Ratio(1440, 1);
/// Twips in a centimeter, as a fraction: an inch is 2.54 centimeters, so a centimeter is
/// 72000 / 127 twips.
const TWIPS_PER_CENTIMETER: Ratio = Ratio(72_000, 127);
/// Twips in a millimeter, as a fraction.
const TWIPS_PER_MILLIMETER: Ratio = Ratio(7_200, 127);
/// Twips in a point.
const TWIPS_PER_POINT: f64 = 20.0;
/// The line multiple of one line, in 240ths.
const LINE: f64 = 240.0;

/// The largest length that a field takes, in twips either way: 22 inches, Word's largest page
/// side.
pub const MAX_LENGTH: i32 = 31_680;
/// The largest spacing that a field takes, in points.
const MAX_POINTS: f64 = 1584.0;
/// The largest line multiple that a field takes.
const MAX_LINES: f64 = 132.0;

/// The units that the View menu and Page setup offer, in their order.
pub const UNITS: [MeasurementUnit; 3] = [
    MeasurementUnit::Inches,
    MeasurementUnit::Centimeters,
    MeasurementUnit::Millimeters,
];

/// A length as a fraction of whole numbers, so that a length converts between units with no
/// rounding until its last step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ratio(i64, i64);

impl Ratio {
    fn value(self) -> f64 {
        self.0 as f64 / self.1 as f64
    }
}

/// `numerator / denominator`, rounded to a whole number half away from zero; the denominator is
/// above zero.
fn rounded_div(numerator: i64, denominator: i64) -> i64 {
    let half = denominator / 2;
    if numerator >= 0 {
        (numerator + half) / denominator
    } else {
        -((-numerator + half) / denominator)
    }
}

/// What the chrome knows of a unit.
struct UnitForm {
    /// The unit's name in the command table's ids and the page's messages.
    name: &'static str,
    /// The unit's name in the menus and the Page setup dialog.
    label: &'static str,
    /// Twips in one of the unit.
    twips: Ratio,
    /// The unit's sign after a number.
    sign: &'static str,
    /// Whether a space comes between the number and the sign, as in `2.54 cm`; the inch sign
    /// follows its number directly, as in `1"`.
    spaced: bool,
    /// The decimals that a length shows at most.
    decimals: u32,
    /// The ruler's marks.
    marks: RulerMarks,
}

const INCHES: UnitForm = UnitForm {
    name: "in",
    label: "Inches (in)",
    twips: TWIPS_PER_INCH,
    sign: "\"",
    spaced: false,
    decimals: 2,
    marks: RulerMarks {
        major: TWIPS_PER_INCH,
        minors: 8,
        number_step: 1,
    },
};

const CENTIMETERS: UnitForm = UnitForm {
    name: "cm",
    label: "Centimeters (cm)",
    twips: TWIPS_PER_CENTIMETER,
    sign: "cm",
    spaced: true,
    decimals: 2,
    marks: RulerMarks {
        major: TWIPS_PER_CENTIMETER,
        minors: 4,
        number_step: 1,
    },
};

const MILLIMETERS: UnitForm = UnitForm {
    name: "mm",
    label: "Millimeters (mm)",
    twips: TWIPS_PER_MILLIMETER,
    sign: "mm",
    spaced: true,
    decimals: 1,
    marks: RulerMarks {
        major: TWIPS_PER_CENTIMETER,
        minors: 4,
        number_step: 10,
    },
};

/// The form of a unit.
fn form(unit: MeasurementUnit) -> &'static UnitForm {
    match unit {
        MeasurementUnit::Centimeters => &CENTIMETERS,
        MeasurementUnit::Millimeters => &MILLIMETERS,
        // Inches, and any unit that a later contract adds before the chrome offers it.
        _ => &INCHES,
    }
}

/// A unit's name in the command table's ids and the page's messages: `in`, `cm` or `mm`.
pub fn unit_name(unit: MeasurementUnit) -> &'static str {
    form(unit).name
}

/// The unit of its name; none for a name that no unit has.
pub fn unit_of_name(name: &str) -> Option<MeasurementUnit> {
    UNITS.into_iter().find(|unit| unit_name(*unit) == name)
}

/// A unit's name in the menus and the Page setup dialog, such as `Centimeters (cm)`.
pub fn unit_label(unit: MeasurementUnit) -> &'static str {
    form(unit).label
}

/// A unit's localized name in the menus and the Page setup dialog.
#[must_use]
pub fn unit_label_for(unit: MeasurementUnit, cx: &App) -> SharedString {
    match unit {
        MeasurementUnit::Centimeters => t(cx, MessageKey::EditorUnitCentimetersLabel),
        MeasurementUnit::Millimeters => t(cx, MessageKey::EditorUnitMillimetersLabel),
        _ => t(cx, MessageKey::EditorUnitInchesLabel),
    }
}

/// `twips` divided by `per` (twips in one of a unit), with at most `decimals` decimals, rounded
/// half away from zero, and no trailing zeros.
fn short(twips: i64, per: Ratio, decimals: u32) -> String {
    let scale = 10_i64.pow(decimals);
    let scaled = rounded_div(twips * per.1 * scale, per.0);
    let whole = scaled.abs() / scale;
    let fraction = format!(
        "{:0width$}",
        scaled.abs() % scale,
        width = decimals as usize
    );
    let fraction = fraction.trim_end_matches('0');
    let sign = if scaled < 0 { "-" } else { "" };
    if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

/// A length in twips as a number of the unit, without its sign.
fn number_text(twips: i32, unit: MeasurementUnit) -> String {
    let form = form(unit);
    short(i64::from(twips), form.twips, form.decimals)
}

/// A length in twips in the unit, as Word writes it: `1.25"`, `3.18 cm`, `31.8 mm`.
pub fn length_text(twips: i32, unit: MeasurementUnit) -> String {
    let form = form(unit);
    let space = if form.spaced { " " } else { "" };
    format!("{}{space}{}", number_text(twips, unit), form.sign)
}

/// A paper's width and height in the unit, as Page setup's paper list writes them: `8.5" ×
/// 11"`, `21 × 29.7 cm`, `210 × 297 mm`.
pub fn paper_text(width_twips: i32, height_twips: i32, unit: MeasurementUnit) -> String {
    let form = form(unit);
    if form.spaced {
        format!(
            "{} × {}",
            number_text(width_twips, unit),
            length_text(height_twips, unit)
        )
    } else {
        format!(
            "{} × {}",
            length_text(width_twips, unit),
            length_text(height_twips, unit)
        )
    }
}

/// A length in twips as points: `12 pt`.
pub fn points_text(twips: u32) -> String {
    format!("{} pt", short(i64::from(twips), Ratio(20, 1), 2))
}

/// A line multiple in 240ths as lines: `3`.
pub fn lines_text(lines_240: i64) -> String {
    short(lines_240, Ratio(240, 1), 2)
}

/// A line height as points: `12 pt`.
pub fn height_text(height: Length) -> String {
    format!(
        "{} pt",
        short(height.units(), Ratio(Length::UNITS_PER_POINT, 1), 2)
    )
}

/// A number as the person types it, with a period or a comma before its decimals: `2.5` or
/// `2,5`. A number with both, or with two commas, which may group thousands, is no number.
fn number(text: &str) -> Option<f64> {
    let text = text.trim();
    let commas = text.matches(',').count();
    let text = match commas {
        0 => text.to_owned(),
        1 if !text.contains('.') => text.replace(',', "."),
        _ => return None,
    };
    let value: f64 = text.parse().ok()?;
    value.is_finite().then_some(value)
}

/// The number before a unit's sign, which may be left out, as `units` spells it; the sign's
/// letters in any case.
fn number_before(text: &str, units: &[&str]) -> Option<f64> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let without = units
        .iter()
        .find_map(|unit| lower.strip_suffix(unit).map(|rest| &text[..rest.len()]))
        .unwrap_or(text);
    number(without)
}

/// The signs of the units that a length field reads, each with the twips of one of the unit:
/// the inch (`"`, `”`, `″` and `in`), the centimeter, the millimeter and the point. The longer
/// sign of two that end alike comes first.
const SIGNS: [(&str, Ratio); 7] = [
    ("\"", TWIPS_PER_INCH),
    ("\u{201d}", TWIPS_PER_INCH),
    ("\u{2033}", TWIPS_PER_INCH),
    ("in", TWIPS_PER_INCH),
    ("cm", TWIPS_PER_CENTIMETER),
    ("mm", TWIPS_PER_MILLIMETER),
    ("pt", Ratio(20, 1)),
];

/// The length that the person typed, in twips, as Word reads a length field: a number with the
/// sign of any unit that Word reads (`"`, `in`, `cm`, `mm`, `pt`) is in that unit whatever unit
/// the field shows, and a number without a sign is in `unit`. The decimals follow a period or a
/// comma. None for text that is no length or for a length beyond 22 inches either way.
pub fn parse_length(text: &str, unit: MeasurementUnit) -> Option<i32> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let (number_part, twips_per) = SIGNS
        .iter()
        .find_map(|(sign, twips)| {
            lower
                .strip_suffix(sign)
                .map(|rest| (&text[..rest.len()], *twips))
        })
        .unwrap_or((text, form(unit).twips));
    let twips = (number(number_part)? * twips_per.value()).round();
    (twips.abs() <= f64::from(MAX_LENGTH)).then_some(twips as i32)
}

/// Points as twips, from 0 to 1584 points.
pub fn parse_points(text: &str) -> Option<u32> {
    let value = number_before(text, &["pt"])?;
    (0.0..=MAX_POINTS)
        .contains(&value)
        .then(|| (value * TWIPS_PER_POINT).round() as u32)
}

/// Lines as 240ths of a line, above 0 and up to 132 lines.
pub fn parse_lines(text: &str) -> Option<u32> {
    let value = number_before(text, &["lines", "li"])?;
    (value > 0.0 && value <= MAX_LINES).then(|| (value * LINE).round() as u32)
}

/// The marks of a ruler in a unit: a number at each major step, counted from the margin, and
/// the marks between them, the middle one longer. A drag on the ruler snaps to its marks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RulerMarks {
    /// The length between two numbers, in twips: an inch, or a centimeter for centimeters and
    /// for millimeters.
    major: Ratio,
    /// The steps between two numbers: eighths of an inch, or quarters of a centimeter (2.5 mm).
    minors: i32,
    /// The number at the first major step: 1, or 10 for millimeters.
    number_step: i32,
}

/// The kind of a mark of a ruler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    /// A major step, which shows its number in place of a mark.
    Number,
    /// The middle between two numbers: a long mark.
    Half,
    /// Another mark: a short one.
    Minor,
}

impl RulerMarks {
    /// The marks of a unit's ruler.
    pub fn of(unit: MeasurementUnit) -> RulerMarks {
        form(unit).marks
    }

    /// The length of `n` steps, rounded to twips as Word rounds a length that it stores.
    pub fn mark(&self, n: i32) -> Twips {
        let Ratio(twips, per) = self.major;
        Twips(rounded_div(i64::from(n) * twips, per * i64::from(self.minors)) as i32)
    }

    /// The smallest step, to which a drag snaps: 1/8 inch, 0.25 cm or 2.5 mm.
    pub fn step(&self) -> Twips {
        self.mark(1)
    }

    /// The mark nearest a length, a half step away from zero.
    pub fn snap(&self, length: Twips) -> Twips {
        let Ratio(twips, per) = self.major;
        let steps = rounded_div(i64::from(length.0) * per * i64::from(self.minors), twips);
        self.mark(steps as i32)
    }

    /// The steps from `-origin` to `length - origin`: the marks of a ruler of `length` whose
    /// count starts at `origin`, as from the left margin.
    pub fn steps(&self, origin: Twips, length: Twips) -> std::ops::RangeInclusive<i32> {
        let Ratio(twips, per) = self.major;
        let steps_of = |length: i32| {
            (i64::from(length) * per * i64::from(self.minors)).div_euclid(twips) as i32
        };
        -steps_of(origin.0)..=steps_of(length.0 - origin.0)
    }

    /// The kind of the `n`th mark from the origin.
    pub fn kind(&self, n: i32) -> MarkKind {
        if n % self.minors == 0 {
            MarkKind::Number
        } else if n % (self.minors / 2) == 0 {
            MarkKind::Half
        } else {
            MarkKind::Minor
        }
    }

    /// The number that the `n`th mark shows, a major step: its count from the origin, either
    /// way, in the unit's own count (10, 20 … for millimeters).
    pub fn number(&self, n: i32) -> i32 {
        n.abs() / self.minors * self.number_step
    }
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::{
        MarkKind, RulerMarks, UNITS, height_text, length_text, lines_text, paper_text,
        parse_length, parse_lines, parse_points, points_text, unit_label, unit_name, unit_of_name,
    };
    use crate::chrome::command::Twips;
    use crate::contract::MeasurementUnit::{Centimeters, Inches, Millimeters};

    #[test]
    fn lengths_show_as_word_writes_them_in_each_unit() {
        assert_eq!(length_text(1440, Inches), "1\"");
        assert_eq!(length_text(1800, Inches), "1.25\"");
        assert_eq!(length_text(-360, Inches), "-0.25\"");
        assert_eq!(length_text(0, Inches), "0\"");
        assert_eq!(length_text(1440, Centimeters), "2.54 cm");
        assert_eq!(length_text(567, Centimeters), "1 cm");
        assert_eq!(length_text(11906, Centimeters), "21 cm");
        assert_eq!(length_text(16838, Centimeters), "29.7 cm");
        assert_eq!(length_text(1800, Centimeters), "3.18 cm");
        assert_eq!(length_text(1440, Millimeters), "25.4 mm");
        assert_eq!(length_text(11906, Millimeters), "210 mm");
        assert_eq!(length_text(16838, Millimeters), "297 mm");
        assert_eq!(length_text(-720, Millimeters), "-12.7 mm");
        assert_eq!(length_text(1800, Millimeters), "31.8 mm");
        assert_eq!(length_text(-1800, Centimeters), "-3.18 cm");
        assert_eq!(points_text(240), "12 pt");
        assert_eq!(points_text(130), "6.5 pt");
        assert_eq!(lines_text(720), "3");
        assert_eq!(lines_text(276), "1.15");
        let twips = |twips| Length::from_twips(twips).unwrap_or_default();
        assert_eq!(height_text(twips(240)), "12 pt");
        assert_eq!(height_text(twips(130)), "6.5 pt");
    }

    #[test]
    fn papers_show_their_sides_in_each_unit() {
        assert_eq!(paper_text(12240, 15840, Inches), "8.5\" × 11\"");
        assert_eq!(paper_text(12240, 15840, Centimeters), "21.59 × 27.94 cm");
        assert_eq!(paper_text(11906, 16838, Inches), "8.27\" × 11.69\"");
        assert_eq!(paper_text(11906, 16838, Centimeters), "21 × 29.7 cm");
        assert_eq!(paper_text(11906, 16838, Millimeters), "210 × 297 mm");
    }

    #[test]
    fn a_length_reads_in_the_unit_of_its_sign_or_else_of_the_field() {
        assert_eq!(parse_length("1.25\"", Centimeters), Some(1800));
        assert_eq!(parse_length(" 1.25 in", Millimeters), Some(1800));
        assert_eq!(parse_length("1\u{201d}", Centimeters), Some(1440));
        assert_eq!(parse_length("2.5 cm", Inches), Some(1417));
        assert_eq!(parse_length("2.54cm", Inches), Some(1440));
        assert_eq!(parse_length("25 mm", Inches), Some(1417));
        assert_eq!(parse_length("25.4 MM", Centimeters), Some(1440));
        assert_eq!(parse_length("72 pt", Centimeters), Some(1440));
        assert_eq!(parse_length("1\"", Millimeters), Some(1440));
        assert_eq!(parse_length("0.5", Inches), Some(720));
        assert_eq!(parse_length("1", Centimeters), Some(567));
        assert_eq!(parse_length("10", Millimeters), Some(567));
        assert_eq!(parse_length("-0.25\"", Inches), Some(-360));
        assert_eq!(parse_length("wide", Inches), None);
        assert_eq!(parse_length("cm", Centimeters), None);
        assert_eq!(parse_length("", Inches), None);
    }

    #[test]
    fn a_length_reads_a_decimal_comma_but_no_grouping() {
        assert_eq!(parse_length("2,54 cm", Inches), Some(1440));
        assert_eq!(parse_length("2,5", Centimeters), Some(1417));
        assert_eq!(parse_length("1.000,5 mm", Inches), None);
        assert_eq!(parse_length("1,000,5", Inches), None);
        assert_eq!(parse_points("6,5"), Some(130));
    }

    #[test]
    fn a_length_stays_within_22_inches_either_way() {
        assert_eq!(parse_length("22", Inches), Some(31_680));
        assert_eq!(parse_length("-22\"", Centimeters), Some(-31_680));
        assert_eq!(parse_length("23", Inches), None);
        assert_eq!(parse_length("55.88", Centimeters), Some(31_680));
        assert_eq!(parse_length("56 cm", Inches), None);
        assert_eq!(parse_length("559 mm", Inches), None);
        assert_eq!(parse_length("1584 pt", Inches), Some(31_680));
        assert_eq!(parse_length("1585 pt", Inches), None);
    }

    #[test]
    fn spacing_reads_with_or_without_its_unit() {
        assert_eq!(parse_points("12 pt"), Some(240));
        assert_eq!(parse_points("6.5"), Some(130));
        assert_eq!(parse_points("-1"), None);
        assert_eq!(parse_lines("3"), Some(720));
        assert_eq!(parse_lines("3 li"), Some(720));
        assert_eq!(parse_lines("0"), None);
    }

    #[test]
    fn each_unit_has_its_name_and_label() {
        for unit in UNITS {
            assert_eq!(unit_of_name(unit_name(unit)), Some(unit));
        }
        assert_eq!(unit_name(Centimeters), "cm");
        assert_eq!(unit_label(Millimeters), "Millimeters (mm)");
        assert_eq!(unit_of_name("pt"), None);
    }

    #[test]
    fn the_ruler_marks_eighths_of_an_inch() {
        let marks = RulerMarks::of(Inches);
        assert_eq!(marks.step(), Twips(180));
        assert_eq!(marks.mark(8), Twips(1440));
        assert_eq!(marks.kind(8), MarkKind::Number);
        assert_eq!(marks.kind(4), MarkKind::Half);
        assert_eq!(marks.kind(3), MarkKind::Minor);
        assert_eq!(marks.number(-16), 2);
        assert_eq!(marks.snap(Twips(89)), Twips(0));
        assert_eq!(marks.snap(Twips(90)), Twips(180));
        assert_eq!(marks.snap(Twips(1500)), Twips(1440));
        assert_eq!(marks.snap(Twips(-90)), Twips(-180));
        assert_eq!(marks.snap(Twips(-89)), Twips(0));
        // A Letter page from its left margin of one inch.
        assert_eq!(marks.steps(Twips(1440), Twips(12240)), -8..=60);
    }

    #[test]
    fn the_ruler_marks_quarters_of_a_centimeter() {
        let marks = RulerMarks::of(Centimeters);
        assert_eq!(marks.step(), Twips(142));
        assert_eq!(marks.mark(2), Twips(283));
        assert_eq!(marks.mark(4), Twips(567));
        assert_eq!(marks.mark(84), Twips(11906), "21 cm, the width of A4");
        assert_eq!(marks.kind(4), MarkKind::Number);
        assert_eq!(marks.kind(2), MarkKind::Half);
        assert_eq!(marks.kind(1), MarkKind::Minor);
        assert_eq!(marks.number(12), 3);
        assert_eq!(marks.snap(Twips(600)), Twips(567));
        assert_eq!(marks.snap(Twips(1440)), Twips(1417), "2.5 cm");
        // An A4 page from its left margin of 2.5 cm.
        assert_eq!(marks.steps(Twips(1417), Twips(11906)), -9..=74);
    }

    #[test]
    fn the_millimeter_ruler_numbers_each_ten_millimeters() {
        let marks = RulerMarks::of(Millimeters);
        assert_eq!(marks.step(), Twips(142), "2.5 mm");
        assert_eq!(marks.mark(4), Twips(567), "10 mm");
        assert_eq!(marks.kind(2), MarkKind::Half, "5 mm");
        assert_eq!(marks.number(4), 10);
        assert_eq!(marks.number(-8), 20);
        assert_eq!(marks.snap(Twips(100)), Twips(142));
    }
}
