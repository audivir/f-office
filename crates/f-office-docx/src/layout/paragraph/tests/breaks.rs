//! The page break rules of paragraphs: lines below the bottom margin, widow control, page
//! breaks before, the paragraph that ends a section and chains of kept paragraphs. A page holds
//! 64 lines of 200 twips.

use crate::layout::testing::{
    NORMAL, base, filler, find, find_all, kept, lay_out, on_base_with, p, pages, pass_with,
};
use crate::numbering::Numbering;
use crate::quirks::{LeadingBreakSpace, LeadingPageBreak, PageBreakBeforeSpace};

#[test]
fn moves_a_paragraph_line_that_ends_below_the_bottom_margin() {
    let list = lay_out(&(filler(64) + &p("a")), NORMAL, None);
    assert_eq!(find(&list, 'a'), (1, 1440 * 1270, base(1440)));
    // A line that ends exactly at the bottom margin stays.
    let first = r#"<w:p><w:pPr><w:spacing w:before="160"/></w:pPr><w:r><w:t>q</w:t></w:r></w:p>"#;
    let list = lay_out(&(first.to_owned() + &filler(62) + &p("b")), NORMAL, None);
    assert_eq!(find(&list, 'b').0, 0);
}

#[test]
fn keeps_a_heading_with_the_lines_that_widow_control_keeps_together() {
    // 64 lines of 10 pt fit on a page. After 61 lines, the heading and two more lines fit.
    let filler = "<w:p><w:r><w:t>a</w:t></w:r></w:p>".repeat(61);
    let heading = "<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>H</w:t></w:r></w:p>";
    let page_of_heading = |lines: &[&str], props: &str| {
        let text = lines.join("</w:t><w:br/><w:t>");
        let body = format!(
            "{filler}{heading}<w:p><w:pPr>{props}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"
        );
        find(&lay_out(&body, NORMAL, None), 'H').0
    };
    // Three lines cannot split, so the heading moves with them.
    assert_eq!(page_of_heading(&["X", "Y", "Z"], ""), 1);
    // Four lines split two and two, so the heading stays.
    assert_eq!(page_of_heading(&["W", "X", "Y", "Z"], ""), 0);
    // Lines kept together move whole, and without widow control one line is enough.
    assert_eq!(page_of_heading(&["W", "X", "Y", "Z"], "<w:keepLines/>"), 1);
    let free = r#"<w:widowControl w:val="0"/>"#;
    assert_eq!(page_of_heading(&["X", "Y", "Z"], free), 0);
}

#[test]
fn splits_a_kept_paragraph_of_four_lines_at_the_foot_from_word_2013_mode() {
    // After 59 lines, the heading, the kept paragraph's four lines and no more fit.
    let heading = kept("H");
    let body = |props: &str| {
        let lines = "W</w:t><w:br/><w:t>X</w:t><w:br/><w:t>Y</w:t><w:br/><w:t>Z";
        let kept =
            format!("<w:p><w:pPr><w:keepNext/>{props}</w:pPr><w:r><w:t>{lines}</w:t></w:r></w:p>");
        filler(59) + &heading + &kept + &p("z")
    };
    // In mode 15, the last two lines go to the next page with the paragraph after them.
    assert_eq!(pages(&body(""), NORMAL, "HWXYZz"), [0, 0, 0, 1, 1, 1]);
    // Without widow control, only the last line goes.
    let free = r#"<w:widowControl w:val="0"/>"#;
    assert_eq!(pages(&body(free), NORMAL, "HWXYZz"), [0, 0, 0, 0, 1, 1]);
    // With its lines kept together, or in mode 12, the chain moves whole.
    assert_eq!(pages(&body("<w:keepLines/>"), NORMAL, "HWz"), [1, 1, 1]);
    let older = lay_out(&body(""), NORMAL, Some(12));
    assert_eq!(['H', 'W', 'z'].map(|ch| find(&older, ch).0), [1, 1, 1]);
    // In every mode, a kept paragraph whose lines run past the foot splits there.
    let lines = "W</w:t><w:br/><w:t>X</w:t><w:br/><w:t>Y</w:t><w:br/><w:t>Z";
    let past = filler(60)
        + &heading
        + &format!("<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>{lines}</w:t></w:r></w:p>")
        + &p("z");
    let older = lay_out(&past, NORMAL, Some(12));
    assert_eq!(
        ['H', 'W', 'X', 'Y', 'Z'].map(|ch| find(&older, ch).0),
        [0, 0, 0, 1, 1]
    );
}

#[test]
fn keeps_the_space_before_a_page_break_before_in_word_2010_mode() {
    let body = r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:pageBreakBefore/><w:spacing w:before="240"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#;
    let top = |mode: u32| {
        let list = lay_out(body, NORMAL, Some(mode));
        let b = find(&list, 'B');
        assert_eq!(b.0, 1);
        b.2
    };
    // 12 pt is 50 device dots of 0.24 pt.
    assert_eq!(top(14) - top(15), 50);
}

#[test]
fn keeps_only_the_space_before_above_the_space_after_at_a_page_break_before_in_word_2010_mode() {
    let top = |after: u32, mode: u32, variant: PageBreakBeforeSpace| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:after="{after}"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:pageBreakBefore/><w:spacing w:before="240"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#
        );
        let target = on_base_with(|p| p.with_variant(variant));
        let list = pass_with(
            &body,
            (NORMAL, Some(mode)),
            None,
            Numbering::default(),
            target,
        )
        .list;
        let b = find(&list, 'B');
        assert_eq!(b.0, 1);
        b.2
    };
    let (all, above) = (
        PageBreakBeforeSpace::KeepsSpaceBefore,
        PageBreakBeforeSpace::AboveSpaceAfter,
    );
    // Of 12 pt before, a space after of 6 pt leaves 6 pt, 25 device dots of 0.24 pt, and the
    // other variant keeps all 12 pt.
    assert_eq!(top(120, 14, above) - top(120, 15, above), 25);
    assert_eq!(top(120, 14, all) - top(120, 15, all), 50);
    // A space after of 15 pt leaves none.
    assert_eq!(top(300, 14, above), top(300, 15, above));
}

#[test]
fn keeps_the_space_before_above_the_space_after_after_leading_page_breaks_in_word_2010_mode() {
    // The text `B` follows `breaks` page breaks at the start of its paragraph, which has 12 pt
    // before, after a paragraph with the space after `after`. Its first line comes after the
    // breaks, as on the target of the rule.
    let top = |after: u32, breaks: usize, (mode, variant): (u32, LeadingBreakSpace)| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:after="{after}"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="240"/></w:pPr><w:r>{}<w:t>B</w:t></w:r></w:p>"#,
            r#"<w:br w:type="page"/>"#.repeat(breaks)
        );
        let target = on_base_with(|p| {
            p.with_variant(LeadingPageBreak::AfterBreak)
                .with_variant(variant)
        });
        let list = pass_with(
            &body,
            (NORMAL, Some(mode)),
            None,
            Numbering::default(),
            target,
        )
        .list;
        let b = find(&list, 'B');
        assert_eq!(b.0, breaks);
        b.2
    };
    let (above_break, kept) = (
        LeadingBreakSpace::AboveBreak,
        LeadingBreakSpace::AboveSpaceAfter,
    );
    // Of 12 pt before, a space after of 6 pt leaves 6 pt, 25 device dots of 0.24 pt, after one
    // break and after two; mode 15 and the other variant keep none.
    for breaks in [1, 2] {
        assert_eq!(
            top(120, breaks, (14, kept)) - top(120, breaks, (15, kept)),
            25
        );
        assert_eq!(
            top(120, breaks, (14, above_break)),
            top(120, breaks, (15, above_break))
        );
    }
    // A space after of 15 pt leaves none.
    assert_eq!(top(300, 1, (14, kept)), top(300, 1, (15, kept)));
}

#[test]
fn a_page_break_in_a_paragraph_without_text_drops_the_space_before_above_its_space_after() {
    use crate::quirks::{DroppedSpaceBox, SingleBaseline};
    // The page break sits in a paragraph without text with the space after `after`, or at the
    // end of the text of a paragraph without space after when `after` is `None`. The paragraph
    // `B` after it has the space before `before`.
    let baseline = |after: Option<u32>, before: u32, variant: DroppedSpaceBox| {
        let page_break = r#"<w:r><w:br w:type="page"/></w:r>"#;
        let breaks = match after {
            Some(after) => format!(
                r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="{after}"/></w:pPr>{page_break}</w:p>"#
            ),
            None => format!(r"<w:p><w:r><w:t>A</w:t></w:r>{page_break}</w:p>"),
        };
        let body = format!(
            r#"{breaks}<w:p><w:pPr><w:spacing w:before="{before}"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#
        );
        let target = on_base_with(|p| {
            p.with_variant(SingleBaseline::RoundedDescentBelowSpace)
                .with_variant(variant)
        });
        let list = pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        )
        .list;
        let b = find(&list, 'B');
        assert_eq!(b.0, 1);
        b.2
    };
    let (held, left) = (DroppedSpaceBox::HeldAbove, DroppedSpaceBox::LeftOut);
    // 280 twips before, 200 after: 80 twips (16.67 dots) are dropped. The box of the line of
    // 41.67 dots holds them above the body's top of 300 dots: 58.33 dots round down to 58 below
    // its top at 283.33, dot 283, and the baseline lies the rounded descent of 8 dots above
    // its bottom, at 333. Without them, the line's height rounds up, and the baseline lies the
    // rounded descent above its exact bottom at 341.67: 333.67, dot 334.
    assert_eq!(baseline(Some(200), 280, held), 333);
    assert_eq!(baseline(Some(200), 280, left), 334);
    assert_eq!(baseline(Some(0), 80, held), 333);
    assert_eq!(baseline(Some(200), 0, held), 334);
    // A space before no larger than the space after drops nothing.
    assert_eq!(baseline(Some(200), 200, held), 334);
    // A page break at the end of a paragraph with text leaves the space out.
    assert_eq!(baseline(None, 80, held), 334);
}

#[test]
fn keeps_no_room_for_the_empty_paragraph_that_ends_a_section() {
    // After 61 lines, the three kept lines fill the page. The empty paragraph that ends the
    // section stays on the page anyway, so the kept lines need no room for it.
    let filler = "<w:p><w:r><w:t>a</w:t></w:r></w:p>".repeat(61);
    let kept = "<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>K</w:t></w:r></w:p>".repeat(3);
    let body = format!(
        "{filler}{kept}<w:p><w:pPr><w:sectPr/></w:pPr></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p><w:sectPr/>"
    );
    let pages: Vec<usize> = find_all(&lay_out(&body, NORMAL, None), 'K')
        .iter()
        .map(|found| found.0)
        .collect();
    assert_eq!(pages, [0, 0, 0]);
}

#[test]
fn ends_a_chain_at_a_page_break_in_a_kept_paragraph() {
    // A paragraph with `marks` that holds `text` and then a page break.
    let breaks = |marks: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr>{marks}</w:pPr><w:r><w:t>{text}</w:t><w:br w:type="page"/></w:r></w:p>"#
        )
    };
    let after = kept("x") + &kept("y") + &p("z");
    // A kept paragraph of only a page break on the page's 63rd line stays there, and the
    // chain after it starts the next page, which it does not leave empty.
    let body = filler(62) + &breaks("<w:keepNext/>", "") + &after;
    assert_eq!(pages(&body, NORMAL, "xz"), [1, 1]);
    let body = filler(62) + &breaks("<w:keepNext/><w:keepLines/>", "") + &after;
    assert_eq!(pages(&body, NORMAL, "xz"), [1, 1]);
    // The same with text before the break.
    let body = filler(62) + &breaks("<w:keepNext/>", "k") + &after;
    assert_eq!(pages(&body, NORMAL, "kxz"), [0, 1, 1]);
    // A kept paragraph before it needs room for itself and the break's line only.
    let body = filler(61) + &kept("k") + &breaks("<w:keepNext/>", "") + &after;
    assert_eq!(pages(&body, NORMAL, "kxz"), [0, 1, 1]);
}

#[test]
fn leading_page_break_near_page_foot_ends_keep_next_chain_without_blank_page() {
    // Fill page 1 so 12 pt remains (less than a 30 pt spaced paragraph), then test:
    // 1) a keepNext paragraph starting with a leading page break + text,
    // 2) a keepNext paragraph followed by a paragraph starting with a leading page break + text.
    let spaced = r#"<w:spacing w:before="240" w:after="60" w:line="360" w:lineRule="exact"/>"#;
    let body_lead = filler(62)
        + &format!(
            r#"<w:p><w:pPr><w:keepNext/>{spaced}</w:pPr><w:r><w:br w:type="page"/></w:r><w:r><w:t>h</w:t></w:r></w:p>"#
        )
        + &p("b");
    assert_eq!(pages(&body_lead, NORMAL, "hb"), [1, 1]);

    let body_prev = filler(62)
        + &kept("k")
        + &format!(
            r#"<w:p><w:pPr>{spaced}</w:pPr><w:r><w:br w:type="page"/></w:r><w:r><w:t>n</w:t></w:r></w:p>"#
        );
    assert_eq!(pages(&body_prev, NORMAL, "kn"), [0, 1]);
}

#[test]
fn splits_page_break_and_paragraph_mark_before_word_2013_mode() {
    use crate::body::Body;
    use crate::layout::testing::{Fake, base_context, parse, sections_of};
    use crate::layout::{Context, Layout, Stories};
    use crate::ns::W;
    use crate::reader::PartReader;
    use crate::styles::{FontTable, Settings, Styles, Theme};
    use crate::text::{Shaper, ShaperSettings};

    let run = |body_xml: &str, mode: Option<u32>| {
        let mode_xml = mode.map_or_else(String::new, |m| {
            format!(
                r#"<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{m}"/>"#
            )
        });
        let settings_xml = format!(
            r#"<w:settings xmlns:w="{W}"><w:compat><w:splitPgBreakAndParaMark/>{mode_xml}</w:compat></w:settings>"#
        );
        let settings_doc = parse(&settings_xml);
        let settings = Settings::read(
            &mut PartReader::new(&settings_doc),
            settings_doc.root().unwrap(),
        );
        let doc = parse(&format!(r#"<w:body xmlns:w="{W}">{body_xml}</w:body>"#));
        let quirks = crate::grid::base_quirks();
        let body = Body::read(
            &mut PartReader::new(&doc),
            doc.root().unwrap(),
            (
                crate::reader::settings::ReaderSettings::of(&quirks)
                    .with_body_results(crate::quirks::BodyFieldResults::ComputesFields),
                settings.mode_rules,
            ),
        );
        let styles = Styles::default();
        let (theme, fonts) = (Theme::default(), FontTable::default());
        let context = Context {
            quirks,
            ..base_context(&styles, &settings)
        };
        let stories = context.for_stories();
        let sections = sections_of(&body, &Stories::default());
        Layout::new(
            (&context, &stories),
            &sections,
            Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
        )
        .run_with_wraps(&body)
        .list
    };

    // Mid-page lone page break: below mode 15 (and with no mode), the mark takes one line at
    // the top of page 2; in mode 15 the option is ignored.
    let two_lines = r"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p>";
    let first_line_y = find(&run(two_lines, Some(15)), 'A').2;
    let second_line_y = find(&run(two_lines, Some(15)), 'B').2;
    let mid = r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p>"#;
    let m15 = find(&run(mid, Some(15)), 'B');
    let m14 = find(&run(mid, Some(14)), 'B');
    let none = find(&run(mid, None), 'B');
    assert_eq!((m15.0, m14.0, none.0), (1, 1, 1));
    assert_eq!(m15.2, first_line_y);
    assert_eq!(m14.2, second_line_y);
    assert_eq!(none.2, second_line_y);

    // At the bottom of a full 64-line page: the split break stays on page 1 instead of wrapping
    // to page 2 and leaving page 2 blank, so `B` lands on page 2 below the split mark line.
    let foot = filler(64)
        + r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p>"#;
    let foot_none = find(&run(&foot, None), 'B');
    assert_eq!(foot_none.0, 1);
    assert_eq!(foot_none.2, none.2);
}

fn header_band() -> String {
    use crate::layout::testing::AnchoredShape;
    // Header top-and-bottom band at y = 665..735 pt (page bottom is 720 pt).
    // 59 lines of 10 pt fill 72..662 pt; the 60th line (662..672) hits the band and overflows.
    let drawing = AnchoredShape {
        across: ("margin", 0),
        down: ("page", 8_445_500),
        size: (5_943_600, 889_000),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    }
    .drawing();
    format!("<w:p><w:r>{drawing}</w:r></w:p>")
}

#[test]
fn widow_keep_lines_and_keep_next_forecast_across_wrap_bands() {
    use crate::layout::testing::lay_out_with_header;

    let band_header = header_band();

    // 3-line paragraph after 58 lines: X fits (652..662), Y hits band.
    // Mode 15 moves all 3 lines to page 2; mode 14 leaves X on page 1.
    let three =
        filler(58) + "<w:p><w:r><w:t>X</w:t><w:br/><w:t>Y</w:t><w:br/><w:t>Z</w:t></w:r></w:p>";
    let modern_widow = lay_out_with_header(&three, NORMAL, Some(15), Some(&band_header));
    let legacy_widow = lay_out_with_header(&three, NORMAL, Some(14), Some(&band_header));
    assert_eq!(['X', 'Y', 'Z'].map(|c| find(&modern_widow, c).0), [1, 1, 1]);
    assert_eq!(['X', 'Y', 'Z'].map(|c| find(&legacy_widow, c).0), [0, 1, 1]);

    // 4-line keepLines paragraph after 57 lines: W, X fit above 665, Y hits band.
    // Both mode 15 and mode 14 move the whole paragraph to page 2.
    let keep_lines = filler(57)
        + "<w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>W</w:t><w:br/><w:t>X</w:t><w:br/><w:t>Y</w:t><w:br/><w:t>Z</w:t></w:r></w:p>";
    let modern_lines = lay_out_with_header(&keep_lines, NORMAL, Some(15), Some(&band_header));
    let legacy_lines = lay_out_with_header(&keep_lines, NORMAL, Some(14), Some(&band_header));
    assert_eq!(
        ['W', 'X', 'Y', 'Z'].map(|c| find(&modern_lines, c).0),
        [1, 1, 1, 1]
    );
    assert_eq!(
        ['W', 'X', 'Y', 'Z'].map(|c| find(&legacy_lines, c).0),
        [1, 1, 1, 1]
    );

    // keepNext heading + 3-line paragraph after 57 lines: H and X fit above 665, Y hits band.
    // Mode 15 moves H and X..Z to page 2; mode 14 keeps H and X on page 1.
    let keep_next = filler(57)
        + &kept("H")
        + "<w:p><w:r><w:t>X</w:t><w:br/><w:t>Y</w:t><w:br/><w:t>Z</w:t></w:r></w:p>";
    let modern_next = lay_out_with_header(&keep_next, NORMAL, Some(15), Some(&band_header));
    let legacy_next = lay_out_with_header(&keep_next, NORMAL, Some(14), Some(&band_header));
    assert_eq!(
        ['H', 'X', 'Y', 'Z'].map(|c| find(&modern_next, c).0),
        [1, 1, 1, 1]
    );
    assert_eq!(
        ['H', 'X', 'Y', 'Z'].map(|c| find(&legacy_next, c).0),
        [0, 0, 1, 1]
    );
}

#[test]
fn split_table_cell_keeps_continuation_page_outer_wrap_bands() {
    use crate::layout::testing::lay_out_with_header;
    use crate::quirks::LaterPartWidows;

    let band_header = header_band();
    // 59 lines on page 1 + 58 lines on page 2 = 117 filler lines before X/Y/Z inside one cell.
    let cell =
        filler(117) + "<w:p><w:r><w:t>X</w:t><w:br/><w:t>Y</w:t><w:br/><w:t>Z</w:t></w:r></w:p>";
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="9360"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/></w:tcPr>{cell}</w:tc></w:tr></w:tbl>"#
    );

    // Mode 15 with LaterPartWidows::Applied: page 2 keeps the header band and widow control moves
    // all 3 lines (X, Y, Z) onto page 3 (0-based page 2).
    let m15 = pass_with(
        &body,
        (NORMAL, Some(15)),
        Some(&band_header),
        Numbering::default(),
        on_base_with(|p| p.with_variant(LaterPartWidows::Applied)),
    )
    .list;
    assert_eq!(['X', 'Y', 'Z'].map(|c| find(&m15, c).0), [2, 2, 2]);

    // Mode 14: page 2 still keeps the header band, so X stays on page 2 while Y and Z move to page 3,
    // both under AtTop and under InsideHeight (where page-starting rows stay above the band
    // instead of looping onto new empty pages).
    let m14 = lay_out_with_header(&body, NORMAL, Some(14), Some(&band_header));
    assert_eq!(['X', 'Y', 'Z'].map(|c| find(&m14, c).0), [1, 2, 2]);
    let m14_inside = pass_with(
        &body,
        (NORMAL, Some(14)),
        Some(&band_header),
        Numbering::default(),
        on_base_with(|p| p.with_variant(crate::quirks::InlineTableWraps::InsideHeight)),
    )
    .list;
    assert_eq!(['X', 'Y', 'Z'].map(|c| find(&m14_inside, c).0), [1, 2, 2]);
}

#[test]
fn continuation_column_widow_control_moves_remaining_lines_to_next_page() {
    // 64 lines of 10 pt fit on a page. After 62 filler lines, a continuous 2-column section
    // leaves room for 2 lines per column on page 1.
    let sect1 = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:space="720"/></w:sectPr>"#;
    let sect2 = r#"<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#;
    let prefix = format!(
        "{}<w:p><w:pPr>{sect1}</w:pPr><w:r><w:t>a</w:t></w:r></w:p>",
        filler(61)
    );
    let tail = format!("{}{sect2}", filler(4));
    let five = "<w:p><w:r><w:t>A</w:t><w:br/><w:t>B</w:t><w:br/><w:t>C</w:t><w:br/><w:t>D</w:t><w:br/><w:t>E</w:t></w:r></w:p>";
    // With widow control on, A and B stay in page 1 col 1, col 2 stays empty, and C..E move to page 2.
    let on = lay_out(&format!("{prefix}{five}{tail}"), NORMAL, Some(14));
    assert_eq!(
        ['A', 'B', 'C', 'D', 'E'].map(|c| find(&on, c).0),
        [0, 0, 1, 1, 1]
    );
    // Without widow control, C and D fill page 1 col 2 and E stands alone on page 2.
    let five_off = r#"<w:p><w:pPr><w:widowControl w:val="0"/></w:pPr><w:r><w:t>A</w:t><w:br/><w:t>B</w:t><w:br/><w:t>C</w:t><w:br/><w:t>D</w:t><w:br/><w:t>E</w:t></w:r></w:p>"#;
    let off = lay_out(&format!("{prefix}{five_off}{tail}"), NORMAL, Some(15));
    assert_eq!(
        ['A', 'B', 'C', 'D', 'E'].map(|c| find(&off, c).0),
        [0, 0, 0, 0, 1]
    );
}

#[test]
fn continuation_column_and_page_widow_splits_prevent_lone_widows() {
    // 64 lines per page: 62 filler lines + 67-line paragraph -> 2 on page 1, 63 on page 2, 2 on page 3.
    let mut runs = String::from("<w:t>A</w:t><w:br/><w:t>B</w:t>");
    for _ in 0..63 {
        runs.push_str("<w:br/><w:t>m</w:t>");
    }
    runs.push_str("<w:br/><w:t>Y</w:t><w:br/><w:t>Z</w:t>");
    let one_col = format!("{}{}<w:p><w:r>{runs}</w:r></w:p>", filler(62), "");
    let multi = lay_out(&one_col, NORMAL, Some(15));
    assert_eq!(
        ['A', 'B', 'Y', 'Z'].map(|c| find(&multi, c).0),
        [0, 0, 2, 2]
    );

    // Explicit column break before the last line keeps it in column 2 (not skipped to page 2).
    let two_col = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#;
    let explicit = format!(
        r#"<w:p><w:r><w:t>A</w:t><w:br/><w:t>B</w:t><w:br w:type="column"/><w:t>C</w:t></w:r></w:p>{two_col}"#
    );
    let exp_out = lay_out(&explicit, NORMAL, Some(15));
    assert_eq!(['A', 'B', 'C'].map(|c| find(&exp_out, c).0), [0, 0, 0]);
    assert!(find(&exp_out, 'C').1 > find(&exp_out, 'A').1);

    // Short 2-column page (body = 400 twips = 2 lines) with 3-line paragraph:
    // A, B stay on empty page 1 col 1; lone overflow widow C skips page 1 col 2 to page 2 col 1.
    let short_sect = r#"<w:sectPr><w:pgSz w:w="12240" w:h="3280"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#;
    let short_doc = format!(
        "<w:p><w:r><w:t>A</w:t><w:br/><w:t>B</w:t><w:br/><w:t>C</w:t></w:r></w:p>{short_sect}"
    );
    let short_out = lay_out(&short_doc, NORMAL, Some(15));
    assert_eq!(['A', 'B', 'C'].map(|c| find(&short_out, c).0), [0, 0, 1]);
}

#[test]
fn drops_list_label_on_page_break_only_paragraphs() {
    use crate::layout::testing::find_all;
    use crate::quirks::LeadingPageBreak;

    let num_xml = concat!(
        r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0">"#,
        r#"<w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/>"#,
        r#"<w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr>"#,
        r#"</w:lvl></w:abstractNum>"#,
        r#"<w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#,
    );
    let num_doc =
        f_office_xml::Document::parse(num_xml.as_bytes(), &f_office_xml::Limits::default())
            .unwrap();
    let numbering = Numbering::read(
        &mut crate::reader::PartReader::new(&num_doc),
        num_doc.root().unwrap(),
        crate::ReaderSettings::base(),
    );
    let num_p = |inner: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>{inner}</w:p>"#
        )
    };
    let after = on_base_with(|p| p.with_variant(LeadingPageBreak::AfterBreak));
    let on_line = on_base_with(|p| p.with_variant(LeadingPageBreak::OnBreakLine));

    // One or two lone page breaks drop label "2." in every mode while keeping the counter step.
    for breaks in [
        r#"<w:r><w:br w:type="page"/></w:r>"#,
        r#"<w:r><w:br w:type="page"/></w:r><w:r><w:br w:type="page"/></w:r>"#,
        r#"<w:r><w:br w:type="page"/></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>x</w:t></w:r>"#,
    ] {
        let body = format!(
            "{}{}{}",
            num_p("<w:r><w:t>A</w:t></w:r>"),
            num_p(breaks),
            num_p("<w:r><w:t>B</w:t></w:r>"),
        );
        for mode in [Some(15), Some(14), Some(12), None] {
            let list = pass_with(&body, (NORMAL, mode), None, numbering.clone(), after).list;
            assert_eq!(find_all(&list, '1').len(), 1, "{breaks} mode={mode:?}");
            assert_eq!(find_all(&list, '2').len(), 0, "{breaks} mode={mode:?}");
            assert_eq!(find_all(&list, '3').len(), 1, "{breaks} mode={mode:?}");
        }
        // OnBreakLine keeps the label.
        let kept = pass_with(&body, (NORMAL, Some(15)), None, numbering.clone(), on_line).list;
        assert_eq!(find_all(&kept, '2').len(), 1, "{breaks} on_line");
    }

    // Vanished text before the page break keeps the label on page 1.
    let hid_before = format!(
        "{}{}{}",
        num_p("<w:r><w:t>A</w:t></w:r>"),
        num_p(
            r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>x</w:t></w:r><w:r><w:br w:type="page"/></w:r>"#
        ),
        num_p("<w:r><w:t>B</w:t></w:r>"),
    );
    let kept = pass_with(&hid_before, (NORMAL, Some(15)), None, numbering, after).list;
    assert_eq!(find_all(&kept, '2').len(), 1);
}

#[test]
fn keeps_display_equation_own_space_before_on_natural_page_overflow() {
    let m_ns = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
    // 64 lines of 200 twips fit on a page. 63 filler lines plus a paragraph with after=120 (6 pt)
    // leave no room for a following paragraph with before=360 (18 pt).
    let prev = r#"<w:p><w:pPr><w:spacing w:after="120"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let disp = format!(
        r#"<w:p><w:pPr><w:spacing w:before="360" w:after="120"/></w:pPr><m:oMathPara {m_ns}><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara></w:p>"#
    );
    let plain = r#"<w:p><w:pPr><w:spacing w:before="360" w:after="120"/></w:pPr><w:r><w:t>X</w:t></w:r></w:p>"#;
    let inline = format!(
        r#"<w:p><w:pPr><w:spacing w:before="360" w:after="120"/></w:pPr><w:r><w:t>I</w:t></w:r><m:oMath {m_ns}><m:r><m:t>x</m:t></m:r></m:oMath></w:p>"#
    );
    for mode in [Some(12), Some(15)] {
        let disp_list = lay_out(&(filler(63) + prev + &disp), NORMAL, mode);
        let plain_list = lay_out(&(filler(63) + prev + plain), NORMAL, mode);
        let inline_list = lay_out(&(filler(63) + prev + &inline), NORMAL, mode);
        let eq = find(&disp_list, '\u{1D465}');
        let pl = find(&plain_list, 'X');
        let inl = find(&inline_list, 'I');
        assert_eq!((eq.0, pl.0, inl.0), (1, 1, 1));
        // 18 pt - 6 pt = 12 pt = 50 device dots of 0.24 pt kept on the display equation only.
        assert_eq!(eq.2 - pl.2, 50, "mode={mode:?}");
        assert_eq!(inl.2, pl.2, "mode={mode:?}");
    }
    // With prev after=0, the full 18 pt = 75 device dots stay above the display equation.
    let zero_after = lay_out(&(filler(64) + &disp), NORMAL, Some(15));
    let plain_zero = lay_out(&(filler(64) + plain), NORMAL, Some(15));
    assert_eq!(
        find(&zero_after, '\u{1D465}').2 - find(&plain_zero, 'X').2,
        75
    );
}

#[test]
fn a_display_equation_keeps_its_space_before_after_a_page_break() {
    let m_ns = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
    let second = |ppr: &str, content: &str| {
        format!(
            r#"<w:p><w:pPr>{ppr}<w:spacing w:before="360" w:after="0"/></w:pPr>{content}</w:p>"#
        )
    };
    let equation =
        format!("<m:oMathPara {m_ns}><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara>");
    let first = |after: u32, content: &str| {
        format!(r#"<w:p><w:pPr><w:spacing w:after="{after}"/></w:pPr><w:r>{content}</w:r></w:p>"#)
    };
    let page_break = r#"<w:br w:type="page"/>"#;
    // 18 pt is 75 device dots of 0.24 pt, and 12 pt is 50.
    for (after, kept) in [(0, 75), (120, 50), (480, 0)] {
        for (before, ppr) in [
            (first(after, page_break), ""),
            (first(after, &format!("<w:t>a</w:t>{page_break}")), ""),
            (first(after, "<w:t>a</w:t>"), "<w:pageBreakBefore/>"),
        ] {
            let (_, _, at_equation) = find(
                &lay_out(
                    &(before.clone() + &second(ppr, &equation)),
                    NORMAL,
                    Some(15),
                ),
                '\u{1D465}',
            );
            let text = second(ppr, "<w:r><w:t>X</w:t></w:r>");
            let (_, _, at_text) = find(&lay_out(&(before.clone() + &text), NORMAL, Some(15)), 'X');
            assert_eq!(at_equation - at_text, kept, "{before}");
        }
    }
}
