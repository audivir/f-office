//! Tests of the kept heights of the footnote separators.

use f_office_fonts::{FamilyName, FontId};
use f_office_paint::Item;
use f_office_units::Length;
use f_office_warnings::Name;
use f_office_xml::{Document, Limits};

use super::Separator;
use crate::body::{Notes, Section, Sections};
use crate::layout::testing::base_context;
use crate::layout::{Context, Layout, SectionLayout};
use crate::ns::W;
use crate::quirks::{Quirks, SeparatorSpaceAfter};
use crate::reader::PartReader;
use crate::styles::{FontTable, NoteSeparators, Settings, Styles, Theme};
use crate::text::{Shaper, ShaperSettings};
use crate::{ChosenFace, FaceMetrics, Fonts, Warning};

/// One face of 1000 units to the em, which stands in for every family, so that each run of
/// a family gives a font note.
struct StandIn;

impl Fonts for StandIn {
    fn face(&self, _family: &FamilyName, _bold: bool, _italic: bool) -> Option<ChosenFace> {
        Some(ChosenFace {
            font: FontId::from_index(0),
            metrics: FaceMetrics {
                units_per_em: 1000,
                hhea_ascender: 800,
                hhea_descender: -200,
                hhea_line_gap: 0,
                typo_line_gap: 0,
                descent: 200,
                underline_position: -100,
                underline_thickness: 50,
                strikeout_position: 250,
                strikeout_thickness: 50,
                superscript_offset: 0,
                subscript_offset: 0,
                superscript_size: 0,
                subscript_size: 0,
                line_top: 800,
                script_top: 800,
                east_asian: false,
                average_width: 500,
                target_units_per_em: None,
                emoji_advance: None,
            },
            synthetic_bold: false,
            synthetic_italic: false,
            stands_in: true,
        })
    }

    fn glyph(&self, _font: FontId, ch: char) -> Option<u32> {
        Some(u32::from(ch))
    }

    fn advance(&self, _font: FontId, _glyph: u32) -> Option<u16> {
        Some(500)
    }
}

/// A separator of two paragraphs, whose runs ask for a family that the fonts stand in for.
fn separator() -> Notes {
    notes_of(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Asked" w:hAnsi="Asked"/><w:sz w:val="20"/></w:rPr><w:t>x</w:t></w:r></w:p><w:p><w:r><w:rPr><w:rFonts w:ascii="Asked" w:hAnsi="Asked"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
    )
}

/// Footnotes whose separator and continuation separator are the paragraphs `paragraphs`.
fn notes_of(paragraphs: &str) -> Notes {
    let xml = format!(r#"<w:footnote xmlns:w="{W}">{paragraphs}</w:footnote>"#);
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let blocks = crate::body::read_story(&mut PartReader::new(&doc), doc.root().unwrap());
    Notes {
        separator: blocks.clone(),
        continuation: blocks,
        ..Notes::default()
    }
}

/// Runs `check` on a layout of the body of a pass whose footnotes have the separators of
/// [`separator`].
fn with_layout(check: impl FnOnce(&mut Layout<'_>, &mut Layout<'_>)) {
    with_notes(separator(), check);
}

/// Runs `check` on two layouts of the body of a pass whose footnotes are `notes`.
fn with_notes(notes: Notes, check: impl FnOnce(&mut Layout<'_>, &mut Layout<'_>)) {
    with_notes_in(
        notes,
        (&Settings::default(), crate::grid::base_quirks()),
        check,
    );
}

/// Runs `check` on two layouts of the body of a pass whose footnotes are `notes`, under the
/// settings `settings` and with the quirks `quirks`.
fn with_notes_in(
    notes: Notes,
    (settings, quirks): (&Settings, Quirks),
    check: impl FnOnce(&mut Layout<'_>, &mut Layout<'_>),
) {
    let styles = Styles::default();
    let (theme, fonts) = (Theme::default(), FontTable::default());
    let context = Context {
        notes: std::rc::Rc::new(notes),
        quirks,
        ..base_context(&styles, settings)
    };
    let stories = context.for_stories();
    let sections = Sections::one(SectionLayout::plain(&Section::default(), 0));
    let layout = || {
        Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&StandIn, &theme, &fonts, &ShaperSettings::base()),
        )
    };
    check(&mut layout(), &mut layout());
}

/// Lays out `separator` three times from 0 in `repeated`, and checks that each layout gives
/// the items and the end of the first, and that each of three uses of its kept height in
/// `kept` gives that end.
fn uses_three_times(separator: Separator, repeated: &mut Layout<'_>, kept: &mut Layout<'_>) {
    let first = repeated.separator(separator, Length::ZERO);
    assert!(first.1 > Length::ZERO);
    for _ in 0..2 {
        assert_eq!(repeated.separator(separator, Length::ZERO), first);
    }
    for _ in 0..3 {
        assert_eq!(kept.separator_height(separator), first.1);
    }
}

#[test]
fn one_layout_of_a_separator_gives_the_items_end_and_warnings_of_each_repeated_layout() {
    with_layout(|repeated, kept| {
        uses_three_times(Separator::Normal, repeated, kept);
        uses_three_times(Separator::Continuation, repeated, kept);
        assert_eq!(kept.output.warnings, repeated.output.warnings);
        let notes = repeated.shaper.take_notes();
        assert!(!notes.substituted.is_empty());
        assert_eq!(kept.shaper.take_notes(), notes);
        assert_eq!(kept.output.notes.separators.len(), 2);
    });
}

#[test]
fn each_use_of_a_kept_separator_adds_its_notes_and_its_warnings_once_until_a_story_input_changes() {
    with_layout(|_, layout| {
        let height = layout.separator_height(Separator::Normal);
        let kept = &mut layout
            .output
            .notes
            .separators
            .get_mut(&Separator::Normal)
            .unwrap()
            .1;
        // A kept height that differs from a new layout's shows which one a use takes.
        kept.height = height + Length::from_units(1);
        let warning = Warning::FontSubstituted {
            asked: Name::new("a"),
            used: Some(Name::new("b")),
            version: None,
            layout: crate::SubstituteLayout::Widths,
        };
        kept.warnings.push(warning.clone());
        let notes = layout.shaper.take_notes();
        let mark = layout.mark();
        // The warnings of a separator count once, whatever the number of its uses.
        for _ in 0..2 {
            assert_eq!(
                layout.separator_height(Separator::Normal),
                height + Length::from_units(1)
            );
            let warnings: Vec<_> = layout.output.warnings.clone().into_iter().collect();
            assert_eq!(warnings, [(warning.clone(), 1)]);
            assert_eq!(layout.shaper.take_notes(), notes);
        }
        // A rewind takes them back with the layout after the mark, and the next use gives
        // them again.
        layout.rewind(&mark);
        assert!(layout.output.warnings.is_empty());
        layout.separator_height(Separator::Normal);
        let warnings: Vec<_> = layout.output.warnings.clone().into_iter().collect();
        assert_eq!(warnings, [(warning.clone(), 1)]);
        // Another section is another story input, so the separator is laid out again.
        layout.section.left += Length::from_units(1);
        assert_eq!(layout.separator_height(Separator::Normal), height);
    });
}

#[test]
fn a_listed_separator_keeps_the_space_after_its_last_paragraph_where_the_target_keeps_it() {
    let paragraph =
        r#"<w:p><w:pPr><w:spacing w:after="200"/></w:pPr><w:r><w:separator/></w:r></w:p>"#;
    let mut ends = Vec::new();
    let mut dot = Length::ZERO;
    for space in [SeparatorSpaceAfter::Dropped, SeparatorSpaceAfter::Kept] {
        for footnote_separators in [NoteSeparators::Own, NoteSeparators::Listed] {
            let settings = Settings {
                footnote_separators,
                ..Settings::default()
            };
            let quirks = crate::layout::testing::on_base_with(|p| p.with_variant(space)).1;
            with_notes_in(notes_of(paragraph), (&settings, quirks), |layout, kept| {
                let (_, end) = layout.separator(Separator::Normal, Length::ZERO);
                // The page's room for the separator is where its layout ends.
                assert_eq!(kept.separator_height(Separator::Normal), end);
                dot = layout.device.dots(1);
                ends.push(end);
            });
        }
    }
    // Only the listed separator of a target that keeps the space gives it room: 10 pt, which
    // the layout takes to the device's dots.
    let line = ends[0];
    assert_eq!(ends[..3], [line, line, line]);
    let after = Length::from_units(10 * Length::UNITS_PER_POINT);
    let off = (ends[3] - line - after).units().abs();
    assert!(off < dot.units(), "{:?}", ends[3] - line);
}

#[test]
fn draws_a_separator_rule_whose_strikeout_rounds_to_no_dot_one_dot_thick() {
    // The stand-in's strikeout is 1/20 em: at 10 pt 0.5 pt, about two dots, and at 1 pt
    // 0.05 pt, which rounds to no dot. The rule is then one dot thick, as every line of the
    // text layout whose thickness comes from a font is (`Device::line_thickness`).
    for (half_points, at_points) in [(2, 1), (20, 10)] {
        let paragraph = format!(
            r#"<w:p><w:r><w:rPr><w:sz w:val="{half_points}"/></w:rPr><w:separator/></w:r></w:p>"#
        );
        with_notes(notes_of(&paragraph), |layout, _| {
            let (items, _) = layout.separator(Separator::Normal, Length::ZERO);
            let heights: Vec<_> = items
                .iter()
                .filter_map(|item| match item {
                    Item::Rect(rect) => Some(rect.height),
                    _ => None,
                })
                .collect();
            let device = layout.device;
            let strikeout = Length::from_units(at_points * Length::UNITS_PER_POINT / 20);
            let rule = device.snap(strikeout).max(device.dots(1));
            assert_eq!(heights, [rule], "{half_points}");
            assert_eq!(device.snap(strikeout) == Length::ZERO, at_points == 1);
        });
    }
}

#[test]
fn note_separators_ignore_section_line_pitch() {
    let paragraph = r#"<w:p><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:separator/></w:r></w:p>"#;
    with_notes(notes_of(paragraph), |layout, kept| {
        let (_, natural_end) = layout.separator(Separator::Normal, Length::ZERO);
        let natural_height = kept.separator_height(Separator::Normal);
        assert_eq!(natural_end, natural_height);

        let pitch = Length::from_units(40 * Length::UNITS_PER_POINT);
        layout.section.line_pitch = Some(pitch);
        kept.section.line_pitch = Some(pitch);
        let (_, grid_end) = layout.separator(Separator::Normal, Length::ZERO);
        let grid_height = kept.separator_height(Separator::Normal);
        assert_eq!(grid_end, natural_end);
        assert_eq!(grid_height, natural_height);
        assert!(grid_height < pitch);
    });
}

/// The count of the warnings of note marks that show 1 which a layout gives for a text box, or
/// a frame when `frame`, whose one paragraph holds the element `mark`: a layout of a footnote
/// when `in_footnote`, and of an endnote when `in_endnote`.
fn box_mark_warnings((in_footnote, in_endnote): (bool, bool), frame: bool, mark: &str) -> u32 {
    let xml =
        format!(r#"<w:footnote xmlns:w="{W}"><w:p><w:r><w:{mark}/></w:r></w:p></w:footnote>"#);
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let blocks = crate::body::read_story(&mut PartReader::new(&doc), doc.root().unwrap());
    let mut count = 0;
    with_layout(|layout, _| {
        layout.story = in_footnote.then(|| crate::layout::Story {
            kind: crate::layout::StoryKind::Footnote {
                id: crate::body::NoteId::of(1),
            },
            numbers: crate::layout::StoryNumbers::PAGE_ONE,
            list_start: None,
        });
        layout.endnote = in_endnote.then_some(crate::note_setup::NoteLabel::FIRST);
        let paragraphs = crate::body::all_paragraphs(&blocks);
        layout.warn_of_box_note_marks(paragraphs.iter().copied(), frame, "word/notes.xml");
        count = layout
            .output
            .warnings
            .iter()
            .filter(|(warning, _)| {
                matches!(
                    warning,
                    Warning::FeatureNotSupported {
                        feature: crate::Feature::NoteMarkInBox,
                        ..
                    }
                )
            })
            .map(|(_, count)| count)
            .sum();
    });
    count
}

#[test]
fn warns_of_a_note_mark_that_a_text_box_or_a_frame_of_its_note_shows_as_one() {
    // A text box of a footnote shows its footnote mark as 1, and so does a text box or a frame
    // of an endnote with its endnote mark.
    assert_eq!(box_mark_warnings((true, false), false, "footnoteRef"), 1);
    assert_eq!(box_mark_warnings((false, true), false, "endnoteRef"), 1);
    assert_eq!(box_mark_warnings((false, true), true, "endnoteRef"), 1);
    // A frame of a footnote takes the footnote's number, and a mark of the other kind, or a
    // box outside a note, gives no warning.
    assert_eq!(box_mark_warnings((true, false), true, "footnoteRef"), 0);
    assert_eq!(box_mark_warnings((true, false), false, "endnoteRef"), 0);
    assert_eq!(box_mark_warnings((false, false), false, "footnoteRef"), 0);
}

#[test]
fn places_beneath_text_footnotes_below_deepest_body_and_trailing_after() {
    let pt = |n: i64| Length::from_units(n * Length::UNITS_PER_POINT);
    let bottom = pt(690);
    let styles = Styles::default();
    let settings = Settings::default();
    let (theme, fonts) = (Theme::default(), FontTable::default());
    let context = Context {
        quirks: crate::grid::base_quirks(),
        ..base_context(&styles, &settings)
    };
    let stories = context.for_stories();

    let mut plain_section = SectionLayout::plain(&Section::default(), 0);
    plain_section.footnotes_beneath_text = false;
    let plain_sections = Sections::one(plain_section);
    let mut plain_layout = Layout::new(
        (&context, &stories),
        &plain_sections,
        Shaper::new(&StandIn, &theme, &fonts, &ShaperSettings::base()),
    );
    plain_layout.y = pt(120);
    assert_eq!(plain_layout.notes_top(bottom), bottom);

    let mut beneath_section = SectionLayout::plain(&Section::default(), 0);
    beneath_section.footnotes_beneath_text = true;
    let beneath_sections = Sections::one(beneath_section);
    let mut layout = Layout::new(
        (&context, &stories),
        &beneath_sections,
        Shaper::new(&StandIn, &theme, &fonts, &ShaperSettings::base()),
    );
    layout.y = pt(120);
    assert_eq!(layout.notes_top(bottom), pt(120));

    // Trailing paragraph space after pushes beneathText footnotes down.
    let props = crate::props::ParaProps {
        after: Some(pt(20)),
        ..Default::default()
    };
    layout.previous = Some(crate::layout::Previous::of(&props));
    assert_eq!(layout.notes_top(bottom), pt(140));

    // Deepest earlier column wins over a shorter later column.
    layout.column_ends = vec![pt(200), pt(120)];
    assert_eq!(layout.notes_top(bottom), pt(200));

    // Never drops below the bottom-margin limit.
    layout.y = pt(710);
    assert_eq!(layout.notes_top(bottom), bottom);
}

/// Lays out a document with `body_xml`, `footnotes_xml`, and compatibility mode `mode`, using
/// Letter page margins of 1440 twips (text area `1440..14400`, height `12960` twips = `648 pt`)
/// and a listed 240-twip exact footnote separator.
fn laid_out_footnotes(
    mode: u32,
    body_xml: &str,
    footnotes_xml: &str,
) -> f_office_paint::DisplayList {
    laid_out_footnotes_with_notice(mode, body_xml, footnotes_xml, false)
}

/// Lays out a complete DOCX body (including its own `w:sectPr`) with listed exact-240-twip
/// footnote separators, optional extra listed special footnote XML, and `w:compat` settings.
fn laid_out_notes_package(
    mode: u32,
    body_xml: &str,
    footnotes_xml: &str,
    extra_footnote_pr: &str,
    extra_compat: &str,
) -> f_office_paint::DisplayList {
    use crate::layout::testing::Fake;
    use crate::testing::{WordParts, docx};

    let sep = concat!(
        r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:pPr>"#,
        r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/>"#,
        r#"</w:pPr><w:r><w:separator/></w:r></w:p></w:footnote>"#,
        r#"<w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:pPr>"#,
        r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/>"#,
        r#"</w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"#,
    );
    let notes = format!("{sep}{footnotes_xml}");
    let settings = format!(
        concat!(
            r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/>{extra_footnote_pr}</w:footnotePr>"#,
            r#"<w:compat>{extra_compat}<w:compatSetting w:name="compatibilityMode" "#,
            r#"w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#,
        ),
        extra_footnote_pr = extra_footnote_pr,
        extra_compat = extra_compat,
        mode = mode,
    );
    let bytes = docx(body_xml)
        .plain_styles()
        .word_part("t0", "footnotes", "footnotes.xml", "footnotes", &notes)
        .word_part("t1", "settings", "settings.xml", "settings", &settings)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    crate::layout_with_fonts(
        &package,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value
    .list
}

fn laid_out_footnotes_with_notice(
    mode: u32,
    body_xml: &str,
    footnotes_xml: &str,
    list_notice: bool,
) -> f_office_paint::DisplayList {
    let notice_ref = if list_notice {
        r#"<w:footnote w:id="1"/>"#
    } else {
        ""
    };
    let sect = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#;
    laid_out_notes_package(
        mode,
        &format!("{body_xml}{sect}"),
        footnotes_xml,
        notice_ref,
        "",
    )
}

/// Builds a body with one exact 240-twip spacer paragraph with `before = spacer_before` twips,
/// followed by an exact 240-twip line referencing footnote 1, plus `extra` XML.
fn ref_body(spacer_before: u32, extra: &str) -> String {
    format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:before="{spacer_before}" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr>"#,
            r#"<w:r><w:t>r</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>{extra}"#,
        ),
        spacer_before = spacer_before,
        extra = extra,
    )
}

#[test]
fn footnote_trailing_after_slack_fits_in_mode_14_not_15() {
    use crate::layout::testing::find_all;

    let dots = |twips: i64| (twips * 300 + 720) / 1440;
    // Text area 1440..14400: spacer + ref line (240) ends at 13600, leaving 800 twips.
    // Footnote = separator (240) + note (240) + trailing after (480) = 960 twips.
    let body = ref_body(11680, "");
    let note = concat!(
        r#"<w:footnote w:id="1"><w:p><w:pPr>"#,
        r#"<w:spacing w:before="0" w:after="480" w:line="240" w:lineRule="exact"/>"#,
        r#"</w:pPr><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#,
    );

    // Mode 15 requires full trailing after: ref line and footnote both move to page 2.
    let list_15 = laid_out_footnotes(15, &body, note);
    assert_eq!(
        (find_all(&list_15, 'r')[0].0, find_all(&list_15, 'n')[0].0),
        (1, 1)
    );

    // Mode 14 overlaps trailing after (160 twips of slack): separator starts at y = 13600,
    // so the note line starts 480 twips below the ref line top.
    let list_14 = laid_out_footnotes(14, &body, note);
    let (ref_14, note_14) = (find_all(&list_14, 'r')[0], find_all(&list_14, 'n')[0]);
    assert_eq!((ref_14.0, note_14.0), (0, 0));
    assert_eq!(note_14.2 - ref_14.2, dots(480));
}

#[test]
fn later_body_line_does_not_overlap_footnote_trailing_after() {
    use crate::layout::testing::find_all;

    let dots = |twips: i64| (twips * 300 + 720) / 1440;
    let note = concat!(
        r#"<w:footnote w:id="1"><w:p><w:pPr>"#,
        r#"<w:spacing w:before="0" w:after="480" w:line="240" w:lineRule="exact"/>"#,
        r#"</w:pPr><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#,
    );
    // Ref line ends at 13360 (room 1040 >= 960, so note sits 560 twips below ref). The next
    // body line (240 twips) brings no footnotes, so it checks full notes height and moves to p2.
    let body_later = ref_body(
        11440,
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>z</w:t></w:r></w:p>"#,
    );
    let list_later = laid_out_footnotes(14, &body_later, note);
    let (ref_later, note_later) = (find_all(&list_later, 'r')[0], find_all(&list_later, 'n')[0]);
    assert_eq!(
        (ref_later.0, note_later.0, find_all(&list_later, 'z')[0].0),
        (0, 0, 1)
    );
    assert_eq!(note_later.2 - ref_later.2, dots(560));
}

#[test]
fn split_footnote_keeps_paragraph_boundary_after_and_respects_keep_lines() {
    use crate::layout::testing::find_all;

    let dots = |twips: i64| (twips * 300 + 720) / 1440;

    // Room below ref line = 1200 twips (60 pt): ref line starts at 12960, ends at 13200.
    // Footnote has p1 (1 line = 240 twips, after = 360 twips) and p2 (6 lines of 240 twips with
    // keepLines, before = 480 twips). Because p2 has keepLines, the footnote must split after p1.
    // On page 1, p1 keeps its own 360-twip after (ignoring p2's 480-twip before), so p1 sits at
    // 14400 - 360 - 240 = 13800 twips (840 twips below ref line 12960) in both modes 14 and 15.
    let body = ref_body(11280, "");
    let long_p2 = "w ".repeat(260);
    let note = format!(
        concat!(
            r#"<w:footnote w:id="1">"#,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="360" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>p</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:keepLines/><w:spacing w:before="480" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>{long_p2}</w:t></w:r></w:p>"#,
            r#"</w:footnote>"#,
        ),
        long_p2 = long_p2,
    );

    for mode in [14, 15] {
        let list = laid_out_footnotes(mode, &body, &note);
        let ref_g = find_all(&list, 'r')[0];
        let p1 = find_all(&list, 'p')[0];
        assert_eq!(p1.0, 0, "mode {mode}");
        assert_eq!(p1.2 - ref_g.2, dots(840), "mode {mode}");
        let p2_pages: Vec<_> = find_all(&list, 'w').into_iter().map(|g| g.0).collect();
        assert!(p2_pages.iter().all(|&p| p == 1), "mode {mode}");
    }

    // Without keepLines, when room is 840 twips (ref line starts at 13320, ends at 13560), a
    // 4-line single-paragraph footnote with after = 360 splits mid-paragraph after line 2 and
    // keeps zero after at the bottom of page 1 (line 2 at 14400 - 240 = 14160, 840 twips below
    // ref line 13320).
    let body_mid = ref_body(11640, "");
    let note_mid = format!(
        concat!(
            r#"<w:footnote w:id="1"><w:p><w:pPr>"#,
            r#"<w:spacing w:before="0" w:after="360" w:line="240" w:lineRule="exact"/>"#,
            r#"</w:pPr><w:r><w:t>{}</w:t></w:r></w:p></w:footnote>"#,
        ),
        "m ".repeat(180),
    );
    let list_mid = laid_out_footnotes(15, &body_mid, &note_mid);
    let ref_mid = find_all(&list_mid, 'r')[0];
    let p1_m_ys: Vec<i64> = find_all(&list_mid, 'm')
        .into_iter()
        .filter(|g| g.0 == 0)
        .map(|g| g.2)
        .collect();
    assert_eq!(p1_m_ys.iter().copied().max(), Some(ref_mid.2 + dots(840)));
}

/// The pages of the lines "x" of a paragraph of six lines that starts with the reference "r", and
/// the pages of the lines "m" of its footnote of `lines` lines, below a spacer of `spacer` twips.
/// The paragraph has the property `keeps`. Each line and the separator are 240 twips high.
fn six_lines_with_note(spacer: u32, keeps: &str, lines: usize) -> (usize, Vec<usize>, Vec<usize>) {
    use crate::layout::testing::find_all;

    let exact = r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/>"#;
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:before="{spacer}" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr>{keeps}{exact}</w:pPr><w:r><w:t>r</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r>{more}</w:p>"#,
        ),
        spacer = spacer,
        keeps = keeps,
        exact = exact,
        more = "<w:r><w:br/><w:t>x</w:t></w:r>".repeat(5),
    );
    let note = format!(
        r#"<w:footnote w:id="1"><w:p><w:pPr>{exact}</w:pPr><w:r>{}</w:r></w:p></w:footnote>"#,
        vec!["<w:t>m</w:t>"; lines].join("<w:br/>"),
    );
    let list = laid_out_footnotes(15, &body, &note);
    let pages = |letter| -> Vec<usize> {
        let found = find_all(&list, letter);
        found.into_iter().map(|glyph| glyph.0).collect()
    };
    (pages('r')[0], pages('x'), pages('m'))
}

#[test]
fn breaks_a_footnote_with_room_whole_for_the_lines_that_stay_together() {
    // The text area is 12960 twips high. The line "r" ends at 12400 twips from the page's top:
    // the separator and seven lines need 1920 twips, and 80 of the 2000 below it are left.
    let widow = six_lines_with_note(10480, "", 7);
    assert_eq!(widow, (0, vec![0, 1, 1, 1, 1], vec![0, 0, 0, 0, 0, 1, 1]));
    let kept = six_lines_with_note(10480, "<w:keepLines/>", 7);
    assert_eq!(kept, (0, vec![0; 5], vec![0, 0, 1, 1, 1, 1, 1]));
    // Without widow control the first line stays alone above the whole footnote.
    let free = six_lines_with_note(10480, r#"<w:widowControl w:val="0"/>"#, 7);
    assert_eq!(free, (0, vec![1; 5], vec![0; 7]));
    // A footnote of three lines does not break, and the paragraph moves.
    let whole = six_lines_with_note(11440, "", 3);
    assert_eq!(whole, (1, vec![1; 5], vec![1; 3]));
}

#[test]
fn a_kept_heading_goes_with_the_paragraph_whose_footnote_has_no_room() {
    use crate::layout::testing::find_all;

    let exact = r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/>"#;
    let note = format!(
        r#"<w:footnote w:id="1"><w:p><w:pPr>{exact}</w:pPr><w:r>{}</w:r></w:p></w:footnote>"#,
        ["<w:t>m</w:t>"; 3].join("<w:br/>"),
    );
    // The lines "h", "r" and "x" end 2400 twips below the spacer and the page's top. The
    // separator and the three lines of the footnote need 960 of the 14400 twips above the margin.
    for (spacer, page) in [(11000, 0), (11100, 1)] {
        let body = format!(
            concat!(
                r#"<w:p><w:pPr><w:spacing w:before="{spacer}" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:keepNext/>{exact}</w:pPr><w:r><w:t>h</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr>{exact}</w:pPr><w:r><w:t>r</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:br/><w:t>x</w:t></w:r></w:p>"#,
            ),
            spacer = spacer,
            exact = exact,
        );
        let list = laid_out_footnotes(15, &body, &note);
        let pages = ['h', 'r', 'x', 'm'].map(|letter| find_all(&list, letter)[0].0);
        assert_eq!(pages, [page; 4], "spacer {spacer}");
    }
}

#[test]
fn moved_cant_split_row_rewinds_footnotes_from_old_page() {
    use crate::layout::testing::find_all;

    // Page text area is 12960 twips (1440..14400). Fill 11520 twips (48 lines * 240 twips),
    // then add a cantSplit 10-line row (2400 twips) referencing footnote 1: the row moves whole
    // to page 2 and footnote 1 must appear ONLY on page 2, never leaked onto page 1.
    let pre = "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"240\" w:lineRule=\"exact\"/></w:pPr><w:r><w:t>p</w:t></w:r></w:p>".repeat(48);
    let cell_lines = format!(
        "{}{}",
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>r</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>c</w:t></w:r></w:p>"#.repeat(9),
    );
    let body = format!(
        "{pre}<w:tbl><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr><w:tcW w:w=\"9360\" w:type=\"dxa\"/></w:tcPr>{cell_lines}</w:tc></w:tr></w:tbl>"
    );
    let note = r#"<w:footnote w:id="1"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>f</w:t></w:r></w:p></w:footnote>"#;
    let list = laid_out_footnotes(15, &body, note);
    let f_pages: Vec<_> = find_all(&list, 'f').into_iter().map(|g| g.0).collect();
    assert_eq!(f_pages, vec![1]);
}

#[test]
fn split_row_places_footnotes_on_their_own_pages() {
    use crate::layout::testing::find_all;

    // 70-line splitting row (16800 twips > 12960): line 5 references fn1 ('a'), line 65
    // references fn2 ('b'). fn1 must stay on page 1 (page 0) and fn2 must appear ONLY on page 2.
    let mut cell = String::new();
    for i in 1..=70 {
        let fref = match i {
            5 => r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#,
            65 => r#"<w:r><w:footnoteReference w:id="2"/></w:r>"#,
            _ => "",
        };
        cell.push_str(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>x</w:t></w:r>"#,
        );
        cell.push_str(fref);
        cell.push_str("</w:p>");
    }
    let body = format!(
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w=\"9360\" w:type=\"dxa\"/></w:tcPr>{cell}</w:tc></w:tr></w:tbl>"
    );
    let notes = concat!(
        r#"<w:footnote w:id="1"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p></w:footnote>"#,
        r#"<w:footnote w:id="2"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p></w:footnote>"#,
    );
    for mode in [14, 15] {
        let list = laid_out_footnotes(mode, &body, notes);
        let a_pages: Vec<_> = find_all(&list, 'a').into_iter().map(|g| g.0).collect();
        let b_pages: Vec<_> = find_all(&list, 'b').into_iter().map(|g| g.0).collect();
        assert_eq!(a_pages, vec![0], "mode {mode}");
        assert_eq!(b_pages, vec![1], "mode {mode}");
    }
}

#[test]
fn mode_15_forced_split_whole_row_defers_first_part_footnotes() {
    use crate::layout::testing::find_all;

    // Oversized 70-line row at the top of page 1 with w:cantSplit (or leading w:keepNext):
    // line 20 references fn1 ('a'). In mode 15, part 0 defers fn1 onto page 2 (page 1); in
    // mode 14, fn1 stays on page 1 (page 0).
    let mut cell = String::new();
    for i in 1..=70 {
        let fref = if i == 20 {
            r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#
        } else {
            ""
        };
        cell.push_str(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>x</w:t></w:r>"#,
        );
        cell.push_str(fref);
        cell.push_str("</w:p>");
    }
    let body = format!(
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr><w:tcW w:w=\"9360\" w:type=\"dxa\"/></w:tcPr>{cell}</w:tc></w:tr></w:tbl>"
    );
    let note = r#"<w:footnote w:id="1"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p></w:footnote>"#;
    let pages_15: Vec<_> = find_all(&laid_out_footnotes(15, &body, note), 'a')
        .into_iter()
        .map(|g| g.0)
        .collect();
    let pages_14: Vec<_> = find_all(&laid_out_footnotes(14, &body, note), 'a')
        .into_iter()
        .map(|g| g.0)
        .collect();
    assert_eq!(pages_15, vec![1]);
    assert_eq!(pages_14, vec![0]);
}

/// A body whose second line, "r", refers to three footnotes and has `room` twips below it, in
/// lines of 240 twips: the footnote "p" of one line, "q" of three lines without widow control,
/// and "z" of one line, all of exact 240-twip lines.
fn three_notes(room: u32) -> (String, String) {
    let exact = r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/>"#;
    let before = 12960 - 480 - room;
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:before="{before}" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr>{exact}</w:pPr><w:r><w:t>r</w:t></w:r>"#,
            r#"<w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:footnoteReference w:id="2"/></w:r>"#,
            r#"<w:r><w:footnoteReference w:id="3"/></w:r></w:p>"#,
        ),
        before = before,
        exact = exact,
    );
    let note = |id: u32, text: &str| {
        format!(
            r#"<w:footnote w:id="{id}"><w:p><w:pPr><w:widowControl w:val="0"/>{exact}</w:pPr><w:r>{text}</w:r></w:p></w:footnote>"#
        )
    };
    let notes = [
        note(1, "<w:t>p</w:t>"),
        note(2, "<w:t>q</w:t><w:br/><w:t>q</w:t><w:br/><w:t>q</w:t>"),
        note(3, "<w:t>z</w:t>"),
    ]
    .concat();
    (body, notes)
}

/// The pages of the line "r" and of the lines of the footnotes "p", "q" and "z" of
/// [`three_notes`] with `room` twips below "r", in the compatibility mode `mode`.
fn three_note_pages(mode: u32, room: u32) -> [Vec<usize>; 4] {
    use crate::layout::testing::find_all;

    let (body, notes) = three_notes(room);
    let list = laid_out_footnotes(mode, &body, &notes);
    ['r', 'p', 'q', 'z'].map(|ch| find_all(&list, ch).into_iter().map(|g| g.0).collect())
}

#[test]
fn below_mode_15_a_line_keeps_its_first_footnote_and_carries_the_later_ones() {
    // Room for the separator, "p" and half a line: "q" and "z" go on whole.
    let carried = [vec![0], vec![0], vec![1, 1, 1], vec![1]];
    // Room for one line more: "q" breaks after its first line, and "z" goes on whole.
    let broken = [vec![0], vec![0], vec![0, 1, 1], vec![1]];
    // No room for "p": the line goes with its footnotes.
    let moved = [vec![1], vec![1], vec![1, 1, 1], vec![1]];
    for mode in [12, 14] {
        assert_eq!(three_note_pages(mode, 600), carried, "mode {mode}");
        assert_eq!(three_note_pages(mode, 840), broken, "mode {mode}");
        assert_eq!(three_note_pages(mode, 360), moved, "mode {mode}");
    }
    for room in [360, 600, 840] {
        assert_eq!(three_note_pages(15, room), moved, "room {room}");
    }
}

#[test]
fn carried_footnotes_follow_the_rest_at_the_foot_of_the_next_page() {
    use crate::layout::testing::find_all;

    let (body, notes) = three_notes(840);
    let list = laid_out_footnotes(12, &body, &notes);
    let on_next = |ch: char| -> Vec<i64> {
        find_all(&list, ch)
            .into_iter()
            .filter(|g| g.0 == 1)
            .map(|g| g.2)
            .collect()
    };
    let (q, z) = (on_next('q'), on_next('z'));
    // The two lines of the rest of "q", then "z", each 240 twips below the line before.
    let step = (240 * 300 + 720) / 1440;
    assert_eq!(q.len(), 2);
    assert_eq!(q[1] - q[0], step);
    assert_eq!(z, vec![q[1] + step]);
}

/// Lays out a body with a footnote of `note_lines` exact 240-twip lines (and `room` twips below
/// the reference line) with a `continuationNotice` of `notice_body`, optionally listed under
/// `settings.xml` `<w:footnotePr>`.
fn footnote_notice_list(
    room: u32,
    note_lines: usize,
    notice_body: &str,
    list_notice: bool,
) -> f_office_paint::DisplayList {
    let exact = r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/>"#;
    let body = ref_body(12960 - 480 - room, "").replace(r#"w:id="1""#, r#"w:id="2""#);
    let note_ps =
        format!("<w:p><w:pPr>{exact}</w:pPr><w:r><w:t>q</w:t></w:r></w:p>").repeat(note_lines);
    let footnotes = format!(
        r#"<w:footnote w:type="continuationNotice" w:id="1">{notice_body}</w:footnote><w:footnote w:id="2">{note_ps}</w:footnote>"#
    );
    laid_out_footnotes_with_notice(15, &body, &footnotes, list_notice)
}

#[test]
fn listed_footnote_continuation_notice_reserves_full_height_and_draws_on_split() {
    use crate::layout::testing::find_all;
    // Notice takes before=240 + line=240 + after=240 = 720 twips (3 lines of 240 twips).
    // Room = 1440 twips = separator (240) + 5 lines without notice, or separator (240) + 2 lines + notice (720).
    let notice = r#"<w:p><w:pPr><w:spacing w:before="240" w:after="240" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>C</w:t></w:r></w:p>"#;
    let listed = footnote_notice_list(1440, 8, notice, true);
    let p1_q = find_all(&listed, 'q')
        .into_iter()
        .filter(|g| g.0 == 0)
        .count();
    let c_pages: Vec<usize> = find_all(&listed, 'C').into_iter().map(|g| g.0).collect();
    assert_eq!((p1_q, c_pages), (2, vec![0]));
}

#[test]
fn omits_unlisted_or_unsplit_footnote_continuation_notice() {
    use crate::layout::testing::find_all;
    let notice = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>C</w:t></w:r></w:p>"#;
    let unlisted = footnote_notice_list(1440, 8, notice, false);
    let unsplit = footnote_notice_list(1440, 5, notice, true);
    assert_eq!(
        (
            find_all(&unlisted, 'q')
                .into_iter()
                .filter(|g| g.0 == 0)
                .count(),
            find_all(&unlisted, 'C').len(),
            unsplit.pages().len(),
            find_all(&unsplit, 'C').len(),
        ),
        (5, 0, 1, 0)
    );
}

const LETTER_PAGE: &str = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;

const TWO_SHORT_NOTES: &str = concat!(
    r#"<w:footnote w:id="1"><w:p><w:r><w:t>f</w:t></w:r></w:p></w:footnote>"#,
    r#"<w:footnote w:id="2"><w:p><w:r><w:t>g</w:t></w:r></w:p></w:footnote>"#,
);

/// Builds a two-section body whose first section has paragraph `A` referencing footnote 1 (with
/// optional `s1_sect_extra` inside its `w:sectPr`), followed by continuous section 2 holding `s2`.
fn two_section_body(s1_sect_extra: &str, s2: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:sectPr>{s1_sect_extra}{LETTER_PAGE}</w:sectPr></w:pPr><w:r><w:t>A</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>{s2}<w:sectPr><w:type w:val="continuous"/>{LETTER_PAGE}</w:sectPr>"#
    )
}

/// Lays out a two-section body with optional `footnoteLayoutLikeWW8` and footnotes.
fn laid_out_continuous_sections(
    mode: u32,
    ww8: bool,
    body_xml: &str,
    footnotes_xml: &str,
) -> f_office_paint::DisplayList {
    let ww8_xml = if ww8 {
        "<w:footnoteLayoutLikeWW8/>"
    } else {
        ""
    };
    laid_out_notes_package(mode, body_xml, footnotes_xml, "", ww8_xml)
}

#[test]
fn continuous_section_with_page_bottom_footnotes_breaks_without_ww8_before_mode_15() {
    use crate::layout::testing::find;
    let body = two_section_body("", r"<w:p><w:r><w:t>B</w:t></w:r></w:p>");
    let cases = [
        (11, false, 1),
        (14, false, 1),
        (11, true, 0),
        (15, false, 0),
    ];
    for (mode, ww8, expected_page) in cases {
        let list = laid_out_continuous_sections(mode, ww8, &body, TWO_SHORT_NOTES);
        assert_eq!(find(&list, 'B').0, expected_page, "mode={mode} ww8={ww8}");
    }
}

#[test]
fn footnote_layout_like_ww8_moves_later_section_footnote_blocks_to_next_page() {
    use crate::layout::testing::find;
    let plain_and_note = r#"<w:p><w:r><w:t>B</w:t></w:r></w:p><w:p><w:r><w:t>C</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#;
    let kept_and_note = r#"<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>B</w:t></w:r></w:p><w:p><w:r><w:t>C</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#;
    let table_with_note = concat!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="9360"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>C</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p></w:tc></w:tr>"#,
        r#"</w:tbl>"#,
    );
    // An explicit page break before footnote 2 keeps text before the break on page 0.
    let break_before_note = r#"<w:p><w:r><w:t>B</w:t><w:br w:type="page"/><w:t>C</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#;
    let checks = [
        (11, plain_and_note, (0, 1)),
        (15, plain_and_note, (0, 0)),
        (11, kept_and_note, (1, 1)),
        (11, table_with_note, (1, 1)),
        (11, break_before_note, (0, 1)),
    ];
    for (mode, s2, expected) in checks {
        let list =
            laid_out_continuous_sections(mode, true, &two_section_body("", s2), TWO_SHORT_NOTES);
        assert_eq!((find(&list, 'B').0, find(&list, 'C').0), expected);
    }

    // A multi-column section with pageBottom footnotes breaks to a new page even with ww8=ON.
    let two_col = r#"<w:cols w:num="2" w:space="720"/>"#;
    let list = laid_out_continuous_sections(
        14,
        true,
        &two_section_body(two_col, r"<w:p><w:r><w:t>B</w:t></w:r></w:p>"),
        TWO_SHORT_NOTES,
    );
    assert_eq!(find(&list, 'B').0, 1);
}

#[test]
fn continuous_section_flushes_beneath_text_footnotes_before_mode_15() {
    use crate::layout::testing::find;
    let beneath = r#"<w:footnotePr><w:pos w:val="beneathText"/></w:footnotePr>"#;
    let s2 = r#"<w:p><w:r><w:t>B</w:t></w:r></w:p><w:p><w:r><w:t>C</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#;
    let body = two_section_body(beneath, s2);
    let off = laid_out_continuous_sections(11, false, &body, TWO_SHORT_NOTES);
    let on = laid_out_continuous_sections(11, true, &body, TWO_SHORT_NOTES);
    assert_eq!(
        (find(&off, 'f').0, find(&off, 'B').0, find(&off, 'C').0),
        (0, 0, 0)
    );
    assert!(find(&off, 'f').2 < find(&off, 'B').2);
    assert!(find(&off, 'g').2 > find(&off, 'C').2 * 3);
    assert_eq!(
        (find(&on, 'f').0, find(&on, 'B').0, find(&on, 'C').0),
        (0, 0, 1)
    );
    assert!(find(&on, 'f').2 < find(&on, 'B').2);
}

#[test]
fn continuous_section_after_splitting_footnote_finishes_continuation_page_first() {
    use crate::layout::testing::{find, find_all};
    let exact = r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/>"#;
    // Room below ref line = 1440 twips (separator 240 + 5 lines of footnote 1); 8-line footnote
    // splits 5 lines on page 0 and 3 lines on page 1. Continuous section 2 starts on page 2.
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:before="11040" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr>{exact}<w:sectPr>{pg}</w:sectPr></w:pPr><w:r><w:t>r</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#,
            r#"<w:p><w:pPr>{exact}</w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:type w:val="continuous"/>{pg}</w:sectPr>"#,
        ),
        exact = exact,
        pg = LETTER_PAGE,
    );
    let note_ps = format!("<w:p><w:pPr>{exact}</w:pPr><w:r><w:t>q</w:t></w:r></w:p>").repeat(8);
    let notes = format!(r#"<w:footnote w:id="1">{note_ps}</w:footnote>"#);
    for (mode, ww8) in [(11, true), (11, false), (15, false)] {
        let list = laid_out_continuous_sections(mode, ww8, &body, &notes);
        let on_page = |pg| {
            find_all(&list, 'q')
                .into_iter()
                .filter(|g| g.0 == pg)
                .count()
        };
        assert_eq!(
            (on_page(0), on_page(1), find(&list, 'B').0),
            (5, 3, 2),
            "mode={mode} ww8={ww8}"
        );
    }
}

#[test]
fn footnote_autospacing_and_adjacent_gap_collapse_match_word() {
    use crate::layout::testing::find;
    let body = format!(
        r#"<w:p><w:r><w:t>T</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:footnoteReference w:id="3"/></w:r></w:p><w:sectPr>{LETTER_PAGE}</w:sectPr>"#
    );
    let auto = r#"<w:spacing w:before="100" w:after="100" w:beforeAutospacing="1" w:afterAutospacing="1"/>"#;
    let none = r#"<w:spacing w:before="0" w:after="0"/>"#;
    let notes_of = |s1: &str, s2: &str, s3: &str| {
        format!(
            concat!(
                r#"<w:footnote w:id="1"><w:p><w:pPr>{s1}</w:pPr><w:r><w:t>X</w:t></w:r></w:p></w:footnote>"#,
                r#"<w:footnote w:id="2"><w:p><w:pPr>{s2}</w:pPr><w:r><w:t>Y</w:t></w:r></w:p></w:footnote>"#,
                r#"<w:footnote w:id="3"><w:p><w:pPr>{s3}</w:pPr><w:r><w:t>Z</w:t></w:r></w:p></w:footnote>"#,
            ),
            s1 = s1,
            s2 = s2,
            s3 = s3,
        )
    };
    let ys_with = |mode: u32, s1: &str, s2: &str, s3: &str, compat: &str, opts: &crate::Options| {
        use crate::layout::testing::Fake;
        use crate::testing::{WordParts, docx};
        let sep = concat!(
            r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:separator/></w:r></w:p></w:footnote>"#,
            r#"<w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"#,
        );
        let notes = format!("{sep}{}", notes_of(s1, s2, s3));
        let settings = format!(
            r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr><w:compat>{compat}<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
        );
        let bytes = docx(&body)
            .plain_styles()
            .word_part("t0", "footnotes", "footnotes.xml", "footnotes", &notes)
            .word_part("t1", "settings", "settings.xml", "settings", &settings)
            .zip()
            .unwrap();
        let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let list = crate::layout_with_fonts(&pkg, (&Fake, &crate::ArtPictures::new()), opts)
            .unwrap()
            .value
            .list;
        (find(&list, 'X').2, find(&list, 'Y').2, find(&list, 'Z').2)
    };
    let ys = |mode: u32, s1: &str, s2: &str, s3: &str, compat: &str| {
        ys_with(mode, s1, s2, s3, compat, &crate::Options::default())
    };

    let to_dots = |pt: i64| (pt * 300 + 36) / 72;
    let base = ys(11, none, none, none, "");
    let rises = |cur: (i64, i64, i64)| (base.0 - cur.0, base.1 - cur.1, base.2 - cur.2);
    let assert_near = |actual: (i64, i64, i64), expected_pt: (i64, i64, i64), label: &str| {
        let exp = (
            to_dots(expected_pt.0),
            to_dots(expected_pt.1),
            to_dots(expected_pt.2),
        );
        assert!(
            (actual.0 - exp.0).abs() <= 2
                && (actual.1 - exp.1).abs() <= 2
                && (actual.2 - exp.2).abs() <= 2,
            "{label}: got {actual:?} dots, expected ~{exp:?} dots ({expected_pt:?} pt)"
        );
    };

    // N1 auto: beforeAutospacing dropped below separator, afterAutospacing adds 14 pt before N2.
    assert_near(rises(ys(11, auto, none, none, "")), (14, 0, 0), "N1 auto");
    // N1 + N2 auto: adjacent 14 pt spaces collapse to max(14, 14) = 14 pt.
    assert_near(
        rises(ys(11, auto, auto, none, "")),
        (28, 14, 0),
        "N1+N2 collapse",
    );
    // N1 + N3 auto (mode 15): 14 pt after N1, 14 pt before N3, 14 pt after N3.
    assert_near(
        rises(ys(15, auto, none, auto, "")),
        (42, 28, 14),
        "N1+N3 mode 15",
    );
    // Explicit after=10pt + before=8pt collapse to max(10, 8) = 10 pt.
    assert_near(
        rises(ys(
            11,
            r#"<w:spacing w:before="0" w:after="200"/>"#,
            r#"<w:spacing w:before="160" w:after="0"/>"#,
            none,
            "",
        )),
        (10, 0, 0),
        "explicit after+before collapse",
    );
    // doNotUseHTMLParagraphAutoSpacing: 5 pt fixed spacing (after N1, before N3, after N3).
    assert_near(
        rises(ys(
            11,
            auto,
            none,
            auto,
            "<w:doNotUseHTMLParagraphAutoSpacing/>",
        )),
        (15, 10, 5),
        "fixed auto spacing",
    );
}
