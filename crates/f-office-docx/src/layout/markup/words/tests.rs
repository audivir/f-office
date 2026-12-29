//! Word's words for tracked changes of formatting, as Word for Windows prints them in their
//! balloons.

use f_office_units::Length;

use super::{Description, Side, Wording, list_words, paragraph_words, run_words};
use crate::numbering::{Format, LabelAlign, Level};
use crate::props::{
    Alignment, Color, FontRef, LineSpacing, ParaProps, RunProps, TabKind, TabMark, TabStop,
    Underline, VerticalAlign,
};
use crate::quirks::{FormatWords, LanguageNames};

/// The properties of the plain text of the designs: Calibri 11 pt for the Latin and the complex
/// script, with no East Asian font.
fn plain() -> RunProps {
    RunProps {
        font_ascii: Some(FontRef::Name("Calibri".to_owned())),
        font_hansi: Some(FontRef::Name("Calibri".to_owned())),
        font_cs: Some(Box::new(FontRef::Name("Calibri".to_owned()))),
        size: Some(22),
        size_cs: Some(22),
        ..RunProps::default()
    }
}

fn family(font: &FontRef) -> Option<String> {
    match font {
        FontRef::Name(name) => Some(name.clone()),
        _ => None,
    }
}

/// The two sides of a change whose properties are all direct.
fn sides<'a, P>(old: &'a P, new: &'a P) -> (Side<'a, P>, Side<'a, P>) {
    (
        Side {
            direct: old,
            shown: old,
        },
        Side {
            direct: new,
            shown: new,
        },
    )
}

/// The words of a run whose direct properties change from `old` to `new`, with no style.
fn run(old: &RunProps, new: &RunProps) -> Description {
    run_words(sides(old, new), Description::default(), &family)
}

fn words(description: &Description) -> String {
    let (label, words) = description.text();
    format!("{label}{words}")
}

/// `plain()` with `change`.
fn run_with(change: impl FnOnce(&mut RunProps)) -> RunProps {
    let mut props = plain();
    change(&mut props);
    props
}

#[test]
fn words_of_the_font_group() {
    let bold = run_with(|p| {
        p.bold = Some(true);
        p.bold_cs = Some(true);
    });
    assert_eq!(words(&run(&plain(), &bold)), "Formatted: Font: Bold");
    let arial = |cs: &str, east: Option<&str>| {
        run_with(|p| {
            p.font_ascii = Some(FontRef::Name("Arial".to_owned()));
            p.font_hansi = Some(FontRef::Name("Arial".to_owned()));
            p.font_cs = Some(Box::new(FontRef::Name(cs.to_owned())));
            p.font_east_asia = east.map(|name| Box::new(FontRef::Name(name.to_owned())));
        })
    };
    assert_eq!(
        words(&run(&plain(), &arial("Arial", None))),
        "Formatted: Font: (Default) Arial"
    );
    assert_eq!(
        words(&run(&plain(), &arial("Calibri", None))),
        "Formatted: Font: Arial"
    );
}

#[test]
fn words_of_the_size_and_the_east_asian_font() {
    let removed = RunProps {
        size: Some(22),
        size_cs: Some(22),
        ..RunProps::default()
    };
    assert_eq!(
        words(&run(&plain(), &removed)),
        "Formatted: Font: (Default) Times New Roman"
    );
    let size = |half_points| run_with(|p| p.size = Some(half_points));
    assert_eq!(words(&run(&plain(), &size(28))), "Formatted: Font: 14 pt");
    assert_eq!(words(&run(&plain(), &size(21))), "Formatted: Font: 10.5 pt");
    let without_size = run_with(|p| {
        p.size = None;
        p.size_cs = None;
    });
    assert_eq!(
        words(&run(&plain(), &without_size)),
        "Formatted: Font: 10 pt"
    );
    let bold_size = run_with(|p| {
        p.bold = Some(true);
        p.size = Some(28);
        p.size_cs = Some(28);
    });
    assert_eq!(
        words(&run(&plain(), &bold_size)),
        "Formatted: Font: 14 pt, Bold"
    );
    let mincho = run_with(|p| {
        p.font_east_asia = Some(Box::new(FontRef::Name("MS Mincho".to_owned())));
    });
    assert_eq!(words(&run(&plain(), &mincho)), "Formatted: Font:");
    let italic = run_with(|p| p.italic = Some(true));
    assert_eq!(
        words(&run(&italic, &plain())),
        "Formatted: Font: Not Italic"
    );
}

#[test]
fn no_change_of_the_complex_script_or_of_a_value_shown_already() {
    for changed in [
        run_with(|p| p.bold_cs = Some(true)),
        run_with(|p| p.size_cs = Some(28)),
        run_with(|p| p.font_cs = Some(Box::new(FontRef::Name("Arial".to_owned())))),
        run_with(|p| p.color = Some(Color::Auto)),
    ] {
        assert_eq!(run(&plain(), &changed), Description::default());
    }
}

#[test]
fn words_of_colors_underlines_and_effects() {
    let cases = [
        (
            run_with(|p| p.color = Some(Color::Rgb([0x1F, 0x38, 0x64]))),
            "Font colour: Custom Colour (RGB(31,56,100))",
        ),
        (
            run_with(|p| p.color = Some(Color::Rgb([0xFF, 0, 0]))),
            "Font colour: Red",
        ),
        (
            run_with(|p| p.underline = Some(Underline::Double)),
            "Double underline",
        ),
        (
            run_with(|p| p.underline = Some(Underline::Words)),
            "Word underline",
        ),
        (run_with(|p| p.caps = Some(true)), "All caps"),
        (run_with(|p| p.small_caps = Some(true)), "Small caps"),
        (
            run_with(|p| p.double_strike = Some(true)),
            "Double strikethrough",
        ),
        (
            run_with(|p| p.vertical = Some(VerticalAlign::Superscript)),
            "Superscript",
        ),
        (
            run_with(|p| p.spacing = Length::from_twips(20)),
            "Expanded by  1 pt",
        ),
        (
            run_with(|p| p.shading = Some(Color::Rgb([0xFF, 0xFF, 0]))),
            "Pattern: Clear (Yellow)",
        ),
        (
            run_with(|p| p.lang = Some(Box::from("fr-FR"))),
            "French (France)",
        ),
    ];
    for (props, expected) in cases {
        assert_eq!(
            words(&run(&plain(), &props)),
            format!("Formatted: {expected}")
        );
    }
    let red = run_with(|p| p.color = Some(Color::Rgb([0xFF, 0, 0])));
    assert_eq!(words(&run(&red, &plain())), "Formatted: Font colour: Auto");
    let underlined = run_with(|p| p.underline = Some(Underline::Single));
    assert_eq!(
        words(&run(&underlined, &plain())),
        "Formatted: No underline"
    );
}

#[test]
fn a_change_of_style_names_the_style_alone() {
    let strong = run_with(|p| p.bold = Some(true));
    let direct = plain();
    let (old, _) = sides(&direct, &direct);
    let new = Side {
        direct: &direct,
        shown: &strong,
    };
    let mut style = Description::default();
    style.note(Some("Strong".to_owned()));
    let description = run_words((old, new), style, &family);
    assert_eq!(words(&description), "Formatted: Strong");
}

#[test]
fn shows_word_s_own_style_names_with_capitals() {
    assert_eq!(super::style_name("heading 1"), "Heading 1");
    assert_eq!(super::style_name("Strong"), "Strong");
    assert_eq!(super::style_name("My style"), "My style");
}

/// The words of a paragraph whose direct properties change from `old` to `new`.
fn paragraph(old: &ParaProps, new: &ParaProps) -> String {
    words(&paragraph_words(sides(old, new), Description::default()))
}

fn twips(twips: i64) -> Option<Length> {
    Length::from_twips(twips)
}

/// `ParaProps::default()` with `change`.
fn paragraph_with(change: impl FnOnce(&mut ParaProps)) -> ParaProps {
    let mut props = ParaProps::default();
    change(&mut props);
    props
}

#[test]
fn words_of_alignments_indents_and_spacing() {
    let plain = ParaProps::default();
    let fifteen = Length::from_twips(300).unwrap_or_default();
    let cases = vec![
        (
            paragraph_with(|p| p.alignment = Some(Alignment::Center)),
            "Centred",
        ),
        (
            paragraph_with(|p| p.alignment = Some(Alignment::Both)),
            "Justified",
        ),
        (
            paragraph_with(|p| p.alignment = Some(Alignment::End)),
            "Right",
        ),
        (
            paragraph_with(|p| p.indent_left = twips(720)),
            "Indent: Left:  1.27 cm",
        ),
        (
            paragraph_with(|p| p.indent_first = twips(720)),
            "Indent: First line:  1.27 cm",
        ),
        (
            paragraph_with(|p| {
                p.indent_left = twips(720);
                p.indent_first = twips(-360);
            }),
            "Indent: Left:  0.63 cm, Hanging:  0.63 cm",
        ),
        (
            paragraph_with(|p| p.indent_right = twips(720)),
            "Right:  1.27 cm",
        ),
        (
            paragraph_with(|p| p.before = twips(240)),
            "Space Before:  12 pt",
        ),
        (
            paragraph_with(|p| p.line = Some(LineSpacing::Exact(fifteen))),
            "Line spacing:  Exactly 15 pt",
        ),
        (
            paragraph_with(|p| p.line = Some(LineSpacing::AtLeast(fifteen))),
            "Line spacing:  At least 15 pt",
        ),
        (
            paragraph_with(|p| p.line = Some(LineSpacing::Auto(276))),
            "Line spacing:  Multiple 1.15 li",
        ),
        (
            paragraph_with(|p| {
                p.before = twips(120);
                p.line = Some(LineSpacing::Auto(360));
            }),
            "Space Before:  6 pt, Line spacing:  1.5 lines",
        ),
        (
            paragraph_with(|p| {
                p.after = twips(240);
                p.indent_left = twips(720);
                p.alignment = Some(Alignment::Center);
            }),
            "Centred, Indent: Left:  1.27 cm, Space After:  12 pt",
        ),
        (
            paragraph_with(|p| p.keep_next = Some(true)),
            "Keep with next",
        ),
    ];
    for (props, expected) in cases {
        assert_eq!(paragraph(&plain, &props), format!("Formatted: {expected}"));
    }
    let centered = paragraph_with(|p| p.alignment = Some(Alignment::Center));
    let left = paragraph_with(|p| p.alignment = Some(Alignment::Start));
    assert_eq!(paragraph(&centered, &left), "Formatted: Left");
    let indented = paragraph_with(|p| p.indent_left = twips(720));
    assert_eq!(
        paragraph(&indented, &plain),
        "Formatted: Indent: Left:  0 cm"
    );
    let after = paragraph_with(|p| p.after = twips(240));
    let no_after = paragraph_with(|p| p.after = twips(0));
    assert_eq!(
        paragraph(&after, &no_after),
        "Formatted: Space After:  0 pt"
    );
    let single = paragraph_with(|p| p.line = Some(LineSpacing::SINGLE));
    assert_eq!(
        paragraph_words(sides(&plain, &single), Description::default()),
        Description::default()
    );
    let adjusted = paragraph_with(|p| {
        p.adjust_right_indent = Some(crate::props::SetIn {
            value: false,
            part: std::rc::Rc::new(f_office_warnings::Name::from("word/document.xml")),
        });
    });
    assert_eq!(paragraph(&plain, &adjusted), "Formatted");
}

/// A tab stop at `twips` of the kind `kind`, with the leader `leader`.
fn stop(twips: i64, kind: TabKind, leader: Option<char>) -> TabMark {
    TabMark::Stop(TabStop {
        position: Length::from_twips(twips).unwrap_or_default(),
        kind,
        leader,
    })
}

#[test]
fn words_of_flags_and_tab_stops() {
    let plain = ParaProps::default();
    let cases = [
        (
            paragraph_with(|p| p.widow_control = Some(false)),
            "No widow/orphan control",
        ),
        (
            paragraph_with(|p| p.contextual_spacing = Some(true)),
            "Don't add space between paragraphs of the same style",
        ),
        (
            paragraph_with(|p| p.keep_lines = Some(true)),
            "Keep lines together",
        ),
        (paragraph_with(|p| p.outline_level = Some(0)), "Level 1"),
        (
            paragraph_with(|p| p.auto_space_latin = Some(false)),
            "Don't adjust space between Latin and Asian text",
        ),
        (
            paragraph_with(|p| p.shading = Some(Color::Rgb([0xFF, 0xFF, 0]))),
            "Pattern: Clear (Yellow)",
        ),
        (
            paragraph_with(|p| {
                p.tabs = vec![
                    stop(4680, TabKind::Center, None),
                    stop(9360, TabKind::Right, None),
                ];
            }),
            "Tab stops:  8.25 cm, Centred +  16.51 cm, Right",
        ),
        (
            paragraph_with(|p| p.tabs = vec![stop(4320, TabKind::Decimal, Some('.'))]),
            "Tab stops:  7.62 cm, Decimal aligned,Leader: \u{2026}",
        ),
    ];
    for (props, expected) in cases {
        assert_eq!(paragraph(&plain, &props), format!("Formatted: {expected}"));
    }
    let tabbed = paragraph_with(|p| p.tabs = vec![stop(2880, TabKind::Left, None)]);
    assert_eq!(
        paragraph(&tabbed, &plain),
        "Formatted: Tab stops: Not at  5.08 cm"
    );
    assert_eq!(
        paragraph(&plain, &tabbed),
        "Formatted: Tab stops:  5.08 cm, Left"
    );
}

#[test]
fn words_of_numbers_and_bullets() {
    let level = |format| Level {
        start: 1,
        format,
        text: String::new(),
        legal: false,
        suffix: crate::numbering::Suffix::Tab,
        align: LabelAlign::Left,
        para: ParaProps {
            indent_left: twips(720),
            indent_first: twips(-360),
            ..ParaProps::default()
        },
        run: RunProps::default(),
        picture: None,
    };
    assert_eq!(
        list_words(Wording::default(), &level(Format::Decimal), 0).as_deref(),
        Some(
            "Numbered + Level: 1 + Numbering Style: 1, 2, 3, \u{2026} + Start at: 1 + \
             Alignment: Left + Aligned at:  0.63 cm + Indent at:  1.27 cm"
        )
    );
    assert_eq!(
        list_words(Wording::default(), &level(Format::Bullet), 0).as_deref(),
        Some("Bulleted + Level: 1 + Aligned at:  0.63 cm + Indent at:  1.27 cm")
    );
}

#[test]
fn names_underline_before_color_and_drops_repeated_space_label() {
    let plain_run = plain();
    let underlined_red = run_with(|p| {
        p.color = Some(Color::Rgb([0xFF, 0, 0]));
        p.underline = Some(Underline::Single);
    });
    assert_eq!(
        words(&run(&plain_run, &underlined_red)),
        "Formatted: Underline, Font colour: Red"
    );

    let plain_para = ParaProps::default();
    let both = paragraph_with(|p| {
        p.before = twips(100);
        p.after = twips(160);
    });
    assert_eq!(
        paragraph(&plain_para, &both),
        "Formatted: Space Before:  5 pt, After:  8 pt"
    );
    let double = paragraph_with(|p| p.line = Some(LineSpacing::Auto(480)));
    assert_eq!(
        paragraph(&plain_para, &double),
        "Formatted: Line spacing:  Double"
    );
    let one_half = paragraph_with(|p| p.line = Some(LineSpacing::Auto(360)));
    let single = paragraph_with(|p| p.line = Some(LineSpacing::Auto(240)));
    assert_eq!(
        paragraph(&one_half, &single),
        "Formatted: Line spacing:  single"
    );
}

#[test]
fn uses_the_machines_decimal_mark_and_rounds_centimetres_half_toward_zero() {
    let twips = |count: i64| Length::from_units(count * Length::UNITS_PER_TWIP);
    let texts = [100, 333, 360, 500, -100].map(|n| super::measure(Wording::default(), twips(n)));
    // 0.176, 0.587, 0.635, 0.882 and -0.176 cm.
    assert_eq!(
        texts,
        ["0.18 cm", "0.59 cm", "0.63 cm", "0.88 cm", "-0.18 cm"]
    );

    let new_para = paragraph_with(|p| {
        p.indent_left = Length::from_twips(720);
        p.line = Some(LineSpacing::Auto(360));
        p.before = Length::from_twips(210);
    });
    assert_eq!(
        words(&paragraph_words(
            sides(&ParaProps::default(), &new_para),
            Description::of(Wording {
                decimal_mark: ',',
                ..Wording::default()
            }),
        )),
        "Formatted: Indent: Left:  1,27 cm, Space Before:  10,5 pt, Line spacing:  1,5 lines"
    );

    let new_run = run_with(|p| {
        p.size = Some(27);
        p.color = Some(Color::Rgb([0x80, 0x80, 0x80]));
    });
    assert_eq!(
        words(&run_words(
            sides(&plain(), &new_run),
            Description::of(Wording {
                decimal_mark: ',',
                ..Wording::default()
            }),
            &family,
        )),
        "Formatted: Font: 13,5 pt, Font colour: Grey"
    );
}

#[test]
fn words_of_a_machine_in_the_united_states() {
    type Change = fn(&mut ParaProps);
    let american = || {
        Description::of(Wording {
            words: FormatWords::UnitedStates,
            centimeters: false,
            names: LanguageNames::Short,
            ..Wording::default()
        })
    };
    let words_of = |change: Change| {
        let new = paragraph_with(change);
        words(&paragraph_words(
            sides(&ParaProps::default(), &new),
            american(),
        ))
    };
    let cases: [(Change, &str); 5] = [
        (|p| p.alignment = Some(Alignment::Center), "Centered"),
        (
            |p| {
                p.indent_left = twips(567);
                p.indent_first = twips(100);
                p.indent_right = twips(333);
            },
            "Indent: Left:  0.39\", First line:  0.07\", Right:  0.23\"",
        ),
        (
            |p| {
                p.before = twips(100);
                p.after = twips(160);
            },
            "Space Before:  5 pt, After:  8 pt",
        ),
        (
            |p| p.line = Some(LineSpacing::Auto(480)),
            "Line spacing:  Double",
        ),
        (
            |p| p.tabs = [stop(1440, TabKind::Center, None)].into(),
            "Tab stops:  1\", Centered",
        ),
    ];
    for (change, expected) in cases {
        assert_eq!(words_of(change), format!("Formatted: {expected}"));
    }
    let run_words_of = |color: [u8; 3]| {
        let new = run_with(|p| p.color = Some(Color::Rgb(color)));
        words(&run_words(sides(&plain(), &new), american(), &family))
    };
    assert_eq!(
        run_words_of([0xC0, 0, 0]),
        "Formatted: Font color: Dark Red"
    );
    assert_eq!(
        run_words_of([18, 52, 86]),
        "Formatted: Font color: Custom Color(RGB(18,52,86))"
    );
}

#[test]
fn lengths_and_numbers_follow_the_regional_settings_and_not_the_words() {
    let metric = || {
        Description::of(Wording {
            words: FormatWords::UnitedStates,
            decimal_mark: ',',
            ..Wording::default()
        })
    };
    let new = paragraph_with(|p| {
        p.indent_left = twips(720);
        p.line = Some(LineSpacing::Auto(360));
        p.before = twips(210);
    });
    assert_eq!(
        words(&paragraph_words(
            sides(&ParaProps::default(), &new),
            metric()
        )),
        "Formatted: Indent: Left:  1,27 cm, Space Before:  10,5 pt, Line spacing:  1,5 lines"
    );
    let new = run_with(|p| {
        p.size = Some(27);
        p.lang = Some("en-GB".into());
    });
    assert_eq!(
        words(&run_words(sides(&plain(), &new), metric(), &family)),
        "Formatted: Font: 13,5 pt, English (United Kingdom)"
    );
}
