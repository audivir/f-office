//! Word's words for a tracked change of formatting in its balloon (**Format words**), in the
//! language and the unit of measurement of Word on the machine that prints ([`FormatWords`]).
//!
//! Word names a property where the change sets it directly on one side and the text shows it
//! otherwise after the change, and a change of style by the style's name alone, without the
//! properties that the style brings. It names no property of the complex script, and a change
//! of the complex script's properties alone is no change. A change whose properties Word does
//! not describe still shows a balloon, with no words after the label.

use f_office_units::Length;
use f_office_units::scale::{LINE, PERCENT, TENTHS_OF_MM_PER_INCH};

use crate::numbering::{Format, LabelAlign, Level};
use crate::props::{
    Alignment, Color, Highlight, LineSpacing, ParaProps, RunProps, Strike, TabKind, TabStop,
    Underline, VerticalAlign,
};
use crate::quirks::{FormatUnit, FormatWords, LanguageNames, Quirks};

/// The family that Word takes for text whose font no property names.
const UNNAMED_FONT: &str = "Times New Roman";

/// The languages that Word names in a balloon, by their tags.
const LANGUAGES: [(&str, &str); 3] = [
    ("en-GB", "English (United Kingdom)"),
    ("fr-FR", "French (France)"),
    ("de-DE", "German (Germany)"),
];

/// One side of a change of formatting: the properties that the change sets directly, and the
/// properties that the text shows with its styles.
#[derive(Debug)]
pub(super) struct Side<'a, P> {
    /// The direct properties.
    pub(super) direct: &'a P,
    /// The properties after the cascade of the styles.
    pub(super) shown: &'a P,
}

// A side holds two references, which copy whatever the properties are.
impl<P> Clone for Side<'_, P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P> Copy for Side<'_, P> {}

/// Word's description of a change of formatting.
/// The regional settings of the machine that prints, in which Word writes its words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Wording {
    /// The language of the words.
    pub(super) words: FormatWords,
    /// Whether lengths are in centimetres and not in inches.
    pub(super) centimeters: bool,
    /// The names of languages.
    pub(super) names: LanguageNames,
    /// The decimal mark of numbers.
    pub(super) decimal_mark: char,
}

impl Wording {
    /// The wording of a target of the quirks `quirks` on a machine with `decimal_mark`.
    pub(super) const fn of(quirks: &Quirks, decimal_mark: char) -> Self {
        let words = quirks.format_words;
        let centimeters = match quirks.format_unit {
            FormatUnit::OfWords => matches!(words, FormatWords::UnitedKingdom),
            // quirk: FormatUnit::Centimeters (src/quirks.rs)
            FormatUnit::Centimeters => true,
            // quirk: FormatUnit::Inches (src/quirks.rs)
            FormatUnit::Inches => false,
        };
        Self {
            words,
            centimeters,
            names: quirks.language_names,
            decimal_mark,
        }
    }
}

impl Default for Wording {
    fn default() -> Self {
        Self {
            words: FormatWords::UnitedKingdom,
            centimeters: true,
            names: LanguageNames::Whole,
            decimal_mark: '.',
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Description {
    /// Whether Word counts it as a change, which a balloon shows.
    pub(super) changed: bool,
    /// Word's words for the properties that it changes, in Word's order.
    pub(super) words: Vec<String>,
    /// The language and the unit of the words.
    pub(super) language: Wording,
}

impl Description {
    /// A description without a change yet, in `language`.
    pub(super) fn of(language: Wording) -> Self {
        Self {
            language,
            ..Self::default()
        }
    }

    /// Notes a change, with its words if Word has any for it.
    pub(super) fn note(&mut self, words: Option<String>) {
        self.changed = true;
        self.words.extend(words);
    }

    /// The text of the balloon: the label and the words.
    pub(super) fn text(&self) -> (&'static str, String) {
        if self.words.is_empty() {
            ("Formatted", String::new())
        } else {
            ("Formatted:", format!(" {}", self.words.join(", ")))
        }
    }
}

/// The value of a property after a change, where the change sets it directly on a side and
/// the two sides show it differently, with `unset` the value of a property that no level sets.
fn changed<P, T: PartialEq + Clone>(
    (old, new): (Side<'_, P>, Side<'_, P>),
    get: impl Fn(&P) -> Option<T>,
    unset: &T,
) -> Option<T> {
    if get(old.direct).is_none() && get(new.direct).is_none() {
        return None;
    }
    let shown = |side: Side<'_, P>| get(side.shown).unwrap_or_else(|| unset.clone());
    let after = shown(new);
    (shown(old) != after).then_some(after)
}

/// The words of `language`: `british` or `american`.
const fn either(language: Wording, british: &'static str, american: &'static str) -> &'static str {
    match language.words {
        FormatWords::UnitedKingdom => british,
        // quirk: FormatWords::UnitedStates (src/quirks.rs)
        FormatWords::UnitedStates => american,
    }
}

/// A label and its value as Word writes them: a machine in the United States puts one more
/// space between them.
fn labeled(language: Wording, label: &str, value: &str) -> String {
    format!("{label}{}{value}", either(language, " ", "  "))
}

/// A length as Word writes it, without trailing zeros: to the nearest hundredth of a
/// centimetre, a half down, or of an inch, a half up.
fn measure(language: Wording, length: Length) -> String {
    if language.centimeters {
        // A hundredth of a centimetre is a tenth of a millimetre.
        let hundredth = Length::UNITS_PER_INCH / TENTHS_OF_MM_PER_INCH;
        format!(
            "{} cm",
            hundredths(language, nearest(length.units(), hundredth))
        )
    } else {
        let hundredth = f_office_units::div_round(length.units() * PERCENT, Length::UNITS_PER_INCH);
        format!("{}\"", hundredths(language, hundredth))
    }
}

/// The whole number of parts of `part` nearest to `units`, a half toward zero.
fn nearest(units: i64, part: i64) -> i64 {
    units.signum() * (2 * units.abs() + part - 1).div_euclid(2 * part)
}

/// A length in points as Word writes it: to the hundredth, without trailing zeros.
fn points(language: Wording, length: Length) -> String {
    format!(
        "{} pt",
        hundredths(
            language,
            f_office_units::div_round(length.units() * PERCENT, Length::UNITS_PER_POINT)
        )
    )
}

/// A count of hundredths as a decimal number without trailing zeros.
fn hundredths(language: Wording, count: i64) -> String {
    let sign = if count < 0 { "-" } else { "" };
    let hundred = PERCENT.unsigned_abs();
    let (whole, part) = (
        count.unsigned_abs() / hundred,
        count.unsigned_abs() % hundred,
    );
    let part = format!("{part:02}");
    match part.trim_end_matches('0') {
        "" => format!("{sign}{whole}"),
        part => format!("{sign}{whole}{}{part}", language.decimal_mark),
    }
}

/// A font size in half-points as Word writes it.
fn size(language: Wording, half_points: i64) -> String {
    let points = half_points / 2;
    if half_points % 2 == 0 {
        format!("{points} pt")
    } else {
        format!("{points}{}5 pt", language.decimal_mark)
    }
}

/// The name of a style as Word shows it, from its name as the part writes it: a name in small
/// letters alone, as the part writes Word's own styles such as "heading 1", with a capital at the
/// start of each word, and another name as written.
pub(super) fn style_name(written: &str) -> String {
    if written.chars().any(char::is_uppercase) {
        return written.to_owned();
    }
    written
        .split(' ')
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Word's name of a color.
fn color(language: Wording, color: Color) -> String {
    match (color, named_color(language, color)) {
        (_, Some(name)) => name.to_owned(),
        (Color::Auto, None) => "Auto".to_owned(),
        (Color::Rgb([red, green, blue]), None) => format!(
            "{}(RGB({red},{green},{blue}))",
            either(language, "Custom Colour ", "Custom Color")
        ),
    }
}

/// Word's name of a color in a pattern's words, which it gives for named colors only.
fn named_color(language: Wording, color: Color) -> Option<&'static str> {
    let Color::Rgb(rgb) = color else {
        return None;
    };
    let more: &[([u8; 3], &str)] = match language.words {
        FormatWords::UnitedKingdom => &[],
        FormatWords::UnitedStates => &crate::params::FORMAT_WORD_COLORS_UNITED_STATES,
    };
    crate::params::FORMAT_WORD_COLORS
        .iter()
        .chain(more)
        .find(|(named, _)| *named == rgb)
        .map(|(_, name)| *name)
}

/// The words of a change of a run's or a paragraph mark's properties, after those of
/// `description`, which holds the change of the character style where the change sets another
/// one. `family` gives the family name that a font reference stands for.
pub(super) fn run_words(
    sides: (Side<'_, RunProps>, Side<'_, RunProps>),
    mut description: Description,
    family: &dyn Fn(&crate::props::FontRef) -> Option<String>,
) -> Description {
    let language = description.language;
    if let Some(font) = font_words(sides, description.language, family) {
        description.note(Some(if font.is_empty() {
            "Font:".to_owned()
        } else {
            format!("Font: {}", font.join(", "))
        }));
    }
    if let Some(after) = changed(sides, |p| p.underline, &Underline::None) {
        description.note(underline(after).map(str::to_owned));
    }
    if let Some(after) = changed(sides, |p| p.color, &Color::Auto) {
        description.note(Some(format!(
            "{}: {}",
            either(language, "Font colour", "Font color"),
            color(language, after)
        )));
    }
    effect_words(sides, &mut description);
    fill_and_language_words(sides, &mut description);
    unworded_run_changes(sides, &mut description);
    description
}

/// The words of the font group, where it changes: the Latin font, the size, bold and italic.
/// A change of the East Asian font is a change of the group without words of its own, so that
/// it alone gives the group's name without words.
fn font_words(
    sides: (Side<'_, RunProps>, Side<'_, RunProps>),
    language: Wording,
    family: &dyn Fn(&crate::props::FontRef) -> Option<String>,
) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let named = |font: Option<&crate::props::FontRef>| {
        font.and_then(family)
            .unwrap_or_else(|| UNNAMED_FONT.to_owned())
    };
    let east_asian = changed(
        sides,
        |p| p.font_east_asia.as_deref().map(|font| named(Some(font))),
        &UNNAMED_FONT.to_owned(),
    );
    if let Some(latin) = changed(
        sides,
        |p| p.font_ascii.as_ref().map(|font| named(Some(font))),
        &UNNAMED_FONT.to_owned(),
    ) {
        // Word calls the Latin font the default one where the complex script takes it too.
        let complex = named(sides.1.shown.font_cs.as_deref());
        words.push(if complex == latin {
            format!("(Default) {latin}")
        } else {
            latin
        });
    }
    if let Some(after) = changed(sides, |p| p.size, &crate::params::DEFAULT_FONT_SIZE) {
        words.push(size(language, after));
    }
    for (get, name) in [
        (
            (|p: &RunProps| p.bold) as fn(&RunProps) -> Option<bool>,
            "Bold",
        ),
        (|p: &RunProps| p.italic, "Italic"),
    ] {
        if let Some(on) = changed(sides, get, &false) {
            words.push(if on {
                name.to_owned()
            } else {
                format!("Not {name}")
            });
        }
    }
    (!words.is_empty() || east_asian.is_some()).then_some(words)
}

/// Word's words for an underline, where it has some.
const fn underline(underline: Underline) -> Option<&'static str> {
    match underline {
        Underline::None => Some("No underline"),
        Underline::Single => Some("Underline"),
        Underline::Words => Some("Word underline"),
        Underline::Double => Some("Double underline"),
        _ => None,
    }
}

/// The words of the effects of a run, after its font group, its underline and its color: the
/// strikethrough, the capitals, the superscript and the spacing of its characters.
fn effect_words(sides: (Side<'_, RunProps>, Side<'_, RunProps>), description: &mut Description) {
    let language = description.language;
    if let Some(after) = changed(sides, |p| p.strike, &Strike::None) {
        description.note(match after {
            Strike::Single => Some("Strikethrough".to_owned()),
            Strike::Double => Some("Double strikethrough".to_owned()),
            Strike::None => None,
        });
    }
    for (get, name) in [
        (
            (|p: &RunProps| p.caps) as fn(&RunProps) -> Option<bool>,
            "All caps",
        ),
        (|p: &RunProps| p.small_caps, "Small caps"),
    ] {
        if let Some(on) = changed(sides, get, &false) {
            description.note(on.then(|| name.to_owned()));
        }
    }
    if let Some(after) = changed(sides, |p| p.vertical, &VerticalAlign::Baseline) {
        description.note((after == VerticalAlign::Superscript).then(|| "Superscript".to_owned()));
    }
    if let Some(after) = changed(sides, |p| p.spacing, &Length::ZERO) {
        description.note(
            (after > Length::ZERO)
                .then(|| labeled(language, "Expanded by", &points(language, after))),
        );
    }
}

/// The words of a run's highlight, its shading and its language, after its effects.
fn fill_and_language_words(
    sides: (Side<'_, RunProps>, Side<'_, RunProps>),
    description: &mut Description,
) {
    let language = description.language;
    if let Some(after) = changed(sides, |p| p.highlight, &Highlight::None) {
        description.note((after != Highlight::None).then(|| "Highlight".to_owned()));
    }
    if let Some(after) = changed(sides, |p| p.shading, &Color::Auto) {
        description
            .note(named_color(language, after).map(|name| format!("Pattern: Clear ({name})")));
    }
    if let Some(after) = changed(sides, |p| p.lang.clone(), &Box::from("")) {
        description.note(
            LANGUAGES
                .iter()
                .find(|(tag, _)| tag.eq_ignore_ascii_case(&after))
                .map(|(tag, name)| match (language.names, *tag) {
                    // quirk: LanguageNames::Short (src/quirks.rs)
                    (LanguageNames::Short, "en-GB") => "English (UK)".to_owned(),
                    _ => (*name).to_owned(),
                }),
        );
    }
}

/// The changes of a run's properties that Word counts but that have no words here.
fn unworded_run_changes(
    sides: (Side<'_, RunProps>, Side<'_, RunProps>),
    description: &mut Description,
) {
    let any = [
        changed(sides, |p| p.east_asian_language.map(Some), &None).is_some(),
        changed(sides, |p| p.kern, &0).is_some(),
        changed(sides, |p| p.scale, &PERCENT).is_some(),
        changed(sides, |p| p.position, &Length::ZERO).is_some(),
        changed(sides, |p| p.hidden, &false).is_some(),
        changed(sides, |p| p.emboss, &false).is_some(),
        changed(sides, |p| p.imprint, &false).is_some(),
        changed(sides, |p| p.legacy_outline, &false).is_some(),
        changed(sides, |p| p.legacy_shadow, &false).is_some(),
        changed(sides, |p| p.underline_color, &Color::Auto).is_some(),
        changed(sides, |p| p.border.clone().map(Some), &None).is_some(),
    ];
    if any.contains(&true) {
        description.changed = true;
    }
}

/// The words of a change of a paragraph's properties, after those of `description`, which holds
/// the changes of the paragraph style and of the list where the change sets other ones.
pub(super) fn paragraph_words(
    sides: (Side<'_, ParaProps>, Side<'_, ParaProps>),
    mut description: Description,
) -> Description {
    let language = description.language;
    if let Some(after) = changed(sides, |p| p.alignment, &Alignment::Start) {
        description.note(alignment(language, after).map(str::to_owned));
    }
    indent_words(sides, &mut description);
    spacing_words(sides, &mut description);
    flag_words(sides, &mut description);
    tab_words(sides, &mut description);
    if let Some(after) = changed(sides, |p| p.shading, &Color::Auto) {
        description
            .note(named_color(language, after).map(|name| format!("Pattern: Clear ({name})")));
    }
    let any = [
        changed(sides, |p| p.borders.clone().map(Some), &None).is_some(),
        changed(
            sides,
            |p| p.adjust_right_indent.as_ref().map(|s| s.value),
            &true,
        )
        .is_some(),
        changed(sides, |p| p.auto_space_digits, &true).is_some(),
        changed(sides, |p| p.page_break_before, &false).is_some(),
        changed(sides, |p| p.bidi, &false).is_some(),
        changed(sides, |p| p.snap_to_grid, &true).is_some(),
        changed(sides, |p| p.kinsoku, &true).is_some(),
        changed(sides, |p| p.word_wrap, &true).is_some(),
        changed(sides, |p| p.suppress_line_numbers, &false).is_some(),
        changed(sides, |p| p.suppress_auto_hyphens, &false).is_some(),
        changed(sides, |p| p.frame.clone().map(Some), &None).is_some(),
    ];
    if any.contains(&true) {
        description.changed = true;
    }
    description
}

/// Word's words for an alignment, where it has some.
const fn alignment(language: Wording, alignment: Alignment) -> Option<&'static str> {
    match alignment {
        Alignment::Start => Some("Left"),
        Alignment::Center => Some(either(language, "Centred", "Centered")),
        Alignment::End => Some("Right"),
        Alignment::Both => Some("Justified"),
        Alignment::ThaiDistribute => None,
    }
}

/// The words of the indents: "Indent:" with the start of the first line, the first line's or
/// the hanging indent, and the right indent on its own.
fn indent_words(sides: (Side<'_, ParaProps>, Side<'_, ParaProps>), description: &mut Description) {
    let language = description.language;
    let measured =
        |label: &str, length: Length| labeled(language, label, &measure(language, length));
    let first = |p: &ParaProps| p.indent_first.unwrap_or(Length::ZERO);
    let set = |p: &ParaProps| p.indent_left.or(p.indent_first);
    // Word's left indent of a paragraph with a hanging indent is the start of its first line.
    let left = |p: &ParaProps| {
        set(p).map(|_| p.indent_left.unwrap_or(Length::ZERO) + first(p).min(Length::ZERO))
    };
    let mut words = Vec::new();
    if let Some(after) = changed(sides, left, &Length::ZERO) {
        words.push(measured("Left:", after));
    }
    let line = |p: &ParaProps| set(p).map(|_| first(p).max(Length::ZERO));
    if let Some(after) = changed(sides, line, &Length::ZERO) {
        words.push(measured("First line:", after));
    }
    let hanging = |p: &ParaProps| set(p).map(|_| (-first(p)).max(Length::ZERO));
    if let Some(after) = changed(sides, hanging, &Length::ZERO) {
        words.push(measured("Hanging:", after));
    }
    if !words.is_empty() {
        description.note(Some(format!("Indent: {}", words.join(", "))));
    }
    if let Some(after) = changed(sides, |p| p.indent_right, &Length::ZERO) {
        description.note(Some(measured("Right:", after)));
    }
}

/// The words of the space before and after the paragraph and of its line spacing.
fn spacing_words(sides: (Side<'_, ParaProps>, Side<'_, ParaProps>), description: &mut Description) {
    let language = description.language;
    let before = changed(sides, |p| p.before, &Length::ZERO);
    if let Some(before) = before {
        description.note(Some(labeled(
            language,
            "Space Before:",
            &points(language, before),
        )));
    }
    if let Some(after) = changed(sides, |p| p.after, &Length::ZERO) {
        // Word names the space once for both sides.
        let label = if before.is_some() {
            "After:"
        } else {
            "Space After:"
        };
        description.note(Some(labeled(language, label, &points(language, after))));
    }
    if let Some(after) = changed(sides, |p| p.line, &LineSpacing::SINGLE) {
        description.note(Some(labeled(
            language,
            "Line spacing:",
            &line_spacing(language, after),
        )));
    }
}

/// Word's words for a line spacing.
fn line_spacing(language: Wording, line: LineSpacing) -> String {
    match line {
        LineSpacing::Auto(n) if n == LINE + LINE / 2 => {
            format!("1{}5 lines", language.decimal_mark)
        }
        LineSpacing::Auto(n) if n == LINE => "single".to_owned(),
        LineSpacing::Auto(n) if n == LINE * 2 => "Double".to_owned(),
        LineSpacing::Auto(n) => format!(
            "Multiple {} li",
            hundredths(language, f_office_units::div_round(n * PERCENT, LINE))
        ),
        LineSpacing::Exact(height) => format!("Exactly {}", points(language, height)),
        LineSpacing::AtLeast(height) => format!("At least {}", points(language, height)),
    }
}

/// The words of the flags of a paragraph.
fn flag_words(sides: (Side<'_, ParaProps>, Side<'_, ParaProps>), description: &mut Description) {
    for (get, unset, on, off) in [
        (
            (|p: &ParaProps| p.widow_control) as fn(&ParaProps) -> Option<bool>,
            true,
            None,
            Some("No widow/orphan control"),
        ),
        (
            |p: &ParaProps| p.keep_next,
            false,
            Some("Keep with next"),
            None,
        ),
        (
            |p: &ParaProps| p.keep_lines,
            false,
            Some("Keep lines together"),
            None,
        ),
        (
            |p: &ParaProps| p.contextual_spacing,
            false,
            Some("Don't add space between paragraphs of the same style"),
            None,
        ),
        (
            |p: &ParaProps| p.auto_space_latin,
            true,
            None,
            Some("Don't adjust space between Latin and Asian text"),
        ),
    ] {
        if let Some(after) = changed(sides, get, &unset) {
            description.note((if after { on } else { off }).map(str::to_owned));
        }
    }
    let body = crate::params::BODY_TEXT_OUTLINE_LEVEL;
    if let Some(after) = changed(sides, |p| p.outline_level, &body) {
        description.note((after < body).then(|| format!("Level {}", after + 1)));
    }
}

/// The words of the tab stops: "Tab stops:" with each stop that the change adds, and "Not at"
/// each that it removes, joined by "+".
fn tab_words(sides: (Side<'_, ParaProps>, Side<'_, ParaProps>), description: &mut Description) {
    let language = description.language;
    let (old, new) = sides;
    if old.direct.tabs.is_empty() && new.direct.tabs.is_empty() {
        return;
    }
    let stops = |p: &ParaProps| -> Vec<TabStop> {
        p.tabs
            .iter()
            .filter_map(crate::props::TabMark::stop)
            .collect()
    };
    let (before, after) = (stops(old.shown), stops(new.shown));
    let mut words = Vec::new();
    let mut known = true;
    for stop in after.iter().filter(|stop| !before.contains(stop)) {
        match stop_words(language, *stop) {
            Some(text) => words.push(text),
            None => known = false,
        }
    }
    for stop in before
        .iter()
        .filter(|stop| !after.iter().any(|s| s.position == stop.position))
    {
        words.push(labeled(
            language,
            "Not at",
            &measure(language, stop.position),
        ));
    }
    if words.is_empty() && known {
        return;
    }
    description
        .note((known && !words.is_empty()).then(|| format!("Tab stops: {}", words.join(" + "))));
}

/// Word's words for a tab stop, where it has some.
fn stop_words(language: Wording, stop: TabStop) -> Option<String> {
    let kind = match stop.kind {
        TabKind::Left => "Left",
        TabKind::Center => either(language, "Centred", "Centered"),
        TabKind::Right => "Right",
        TabKind::Decimal => "Decimal aligned",
    };
    let leader = match stop.leader {
        None => String::new(),
        Some('.') => ",Leader: \u{2026}".to_owned(),
        Some(_) => return None,
    };
    Some(format!(
        "{}{}, {kind}{leader}",
        either(language, "", " "),
        measure(language, stop.position)
    ))
}

/// The words of a list's level: numbers with their style, their start and their alignment, or
/// bullets, and where the number and the text start; or none where Word's words for the level
/// are not known.
pub(super) fn list_words(language: Wording, level: &Level, index: usize) -> Option<String> {
    let left = level.para.indent_left.unwrap_or(Length::ZERO);
    let first = level.para.indent_first.unwrap_or(Length::ZERO);
    let places = format!(
        "{} + {}",
        labeled(language, "Aligned at:", &measure(language, left + first)),
        labeled(language, "Indent at:", &measure(language, left))
    );
    let level_number = index + 1;
    match level.format {
        Format::Bullet => Some(format!("Bulleted + Level: {level_number} + {places}")),
        Format::Decimal if level.align == LabelAlign::Left => Some(format!(
            "Numbered + Level: {level_number} + Numbering Style: 1, 2, 3, \u{2026} + Start at: {} + Alignment: Left + {places}",
            level.start
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
