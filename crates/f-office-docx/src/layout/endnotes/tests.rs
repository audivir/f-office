//! Endnotes after the text: a page that they go on to starts with their continuation
//! separator. A page holds 64 lines of 200 twips from the top margin of 1440 twips.

use f_office_paint::DisplayList;

use crate::layout::testing::{Fake, base, find_all, p, rects};
use crate::testing::{WordParts, docx};

/// The endnotes part: a separator, a continuation separator with 300 twips after it, and
/// endnote 1, whose 80 paragraphs "e" go on to the next page.
fn endnotes() -> String {
    let separator = r#"<w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:endnote>"#;
    let continuation = r#"<w:endnote w:type="continuationSeparator" w:id="0"><w:p><w:pPr><w:spacing w:after="300"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:endnote>"#;
    let note = format!(r#"<w:endnote w:id="1">{}</w:endnote>"#, p("e").repeat(80));
    format!("{separator}{continuation}{note}")
}

/// Lays out a paragraph that references endnote 1, with the endnotes of [`endnotes`], in the
/// compatibility mode `mode` or in none.
fn laid_out(mode: Option<u32>) -> DisplayList {
    let body = r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#;
    let notes = endnotes();
    let mut builder =
        docx(body)
            .plain_styles()
            .word_part("t0", "endnotes", "endnotes.xml", "endnotes", &notes);
    if let Some(mode) = mode {
        let settings = format!(
            r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
        );
        builder = builder.word_part("t1", "settings", "settings.xml", "settings", &settings);
    }
    let bytes = builder.zip().unwrap();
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

#[test]
fn starts_a_page_of_endnotes_below_their_continuation_separator() {
    let list = laid_out(None);
    let on_second: Vec<i64> = find_all(&list, 'e')
        .into_iter()
        .filter(|glyph| glyph.0 == 1)
        .map(|glyph| glyph.2)
        .collect();
    // The separator's line of 200 twips and the 300 twips after it come first.
    assert_eq!(on_second.first(), Some(&base(1440 + 200 + 300)));
}

#[test]
fn draws_the_rule_above_endnotes_that_go_on_as_wide_as_the_column_in_every_mode() {
    let widths = |mode| -> Vec<i64> { rects(&laid_out(mode), 1).iter().map(|r| r.2).collect() };
    let column = widths(None);
    assert_eq!(column.len(), 1);
    // A rule of 2 inches, as the rule above the rest of a footnote in mode 15, is 600 of
    // these dots; the column is wider.
    assert!(column[0] > 600, "{column:?}");
    assert_eq!(widths(Some(15)), column);
}

/// Lays out a body with `body_xml`, an endnote separator with `(sep_before, sep_after)` twips,
/// and two endnotes (`note1` with `before=600, after=240`, `note2` with `before=360`) in
/// compatibility mode `mode`. Every paragraph uses an exact 240-twip line height (50 dots at
/// 300 dpi) so positions land on whole dots.
fn spaced_endnotes(mode: u32, body_xml: &str, sep_before: u32, sep_after: u32) -> DisplayList {
    let notes = format!(
        concat!(
            r#"<w:endnote w:type="separator" w:id="-1"><w:p><w:pPr>"#,
            r#"<w:spacing w:before="{sep_before}" w:after="{sep_after}" w:line="240" w:lineRule="exact"/>"#,
            r#"</w:pPr><w:r><w:separator/></w:r></w:p></w:endnote>"#,
            r#"<w:endnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:endnote>"#,
            r#"<w:endnote w:id="1"><w:p><w:pPr><w:spacing w:before="600" w:after="240" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p></w:endnote>"#,
            r#"<w:endnote w:id="2"><w:p><w:pPr><w:spacing w:before="360" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>y</w:t></w:r></w:p></w:endnote>"#,
        ),
        sep_before = sep_before,
        sep_after = sep_after,
    );
    let settings = format!(
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
    );
    let bytes = docx(body_xml)
        .plain_styles()
        .word_part("t0", "endnotes", "endnotes.xml", "endnotes", &notes)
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

#[test]
fn does_not_collapse_spacing_across_endnote_separator_boundaries() {
    // One 240-twip body line with 240 twips after, separator (before=360, line=240, after=480),
    // note1 (before=600, line=240, after=240), note2 (before=360, line=240).
    let body = concat!(
        r#"<w:p><w:pPr><w:spacing w:after="240" w:line="240" w:lineRule="exact"/></w:pPr>"#,
        r#"<w:r><w:t>a</w:t></w:r>"#,
        r#"<w:r><w:endnoteReference w:id="1"/></w:r>"#,
        r#"<w:r><w:endnoteReference w:id="2"/></w:r></w:p>"#,
    );
    let m15 = spaced_endnotes(15, body, 360, 480);
    let body_y = find_all(&m15, 'a')[0].2;
    // Mode 15 drops the separator's space before, adds sep.after + note1.before, and collapses
    // note1.after with note2.before.
    let dots = |twips: i64| twips * 300 / 1440;
    assert_eq!(
        find_all(&m15, 'x')[0].2 - body_y,
        dots(240 + 240 + 240 + 480 + 600)
    );
    assert_eq!(
        find_all(&m15, 'y')[0].2 - find_all(&m15, 'x')[0].2,
        dots(240 + 360)
    );

    // Mode 14 keeps body.after + sep.before as well as sep.after + note1.before.
    let m14 = spaced_endnotes(14, body, 360, 480);
    assert_eq!(
        find_all(&m14, 'x')[0].2 - find_all(&m15, 'x')[0].2,
        dots(360)
    );
}

#[test]
fn keeps_separator_space_before_on_next_page_in_mode_14_and_drops_it_in_mode_15() {
    // 63 body lines of 200 twips fill 12,600 of the 12,960-twip body area, leaving 360 twips:
    // the 240-twip separator plus its 480-twip space after overflows onto page 2.
    let first = concat!(
        r#"<w:p><w:r><w:t>a</w:t></w:r>"#,
        r#"<w:r><w:endnoteReference w:id="1"/></w:r>"#,
        r#"<w:r><w:endnoteReference w:id="2"/></w:r></w:p>"#,
    );
    let body = format!("{first}{}", p("b").repeat(62));
    let dots = |twips: i64| twips * 300 / 1440;

    let m15 = spaced_endnotes(15, &body, 360, 480);
    let x15 = find_all(&m15, 'x')[0];
    assert_eq!(x15.0, 1);

    let m14 = spaced_endnotes(14, &body, 360, 480);
    let x14 = find_all(&m14, 'x')[0];
    assert_eq!(x14.0, 1);
    assert_eq!(x14.2 - x15.2, dots(360));
}

fn continuation_notice_list(note_lines: usize, list_notice: bool) -> DisplayList {
    continuation_notice_layout(note_lines, list_notice).list
}

/// Lays out a paragraph that references endnote 2 of `note_lines` paragraphs "e", below a
/// separator and a continuation separator, with a continuation notice "C" of 400 twips that
/// the settings list when `list_notice` holds.
fn continuation_notice_layout(note_lines: usize, list_notice: bool) -> crate::LaidOut {
    let body = r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:endnoteReference w:id="2"/></w:r></w:p>"#;
    let sep = r#"<w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:endnote>"#;
    let csep = r#"<w:endnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:endnote>"#;
    let notice = r#"<w:endnote w:type="continuationNotice" w:id="1"><w:p><w:pPr><w:spacing w:before="200" w:after="200" w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:t>C</w:t></w:r></w:p></w:endnote>"#;
    let note = format!(
        r#"<w:endnote w:id="2">{}</w:endnote>"#,
        p("e").repeat(note_lines)
    );
    let notes = format!("{sep}{csep}{notice}{note}");
    let listed = if list_notice {
        r#"<w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/><w:endnote w:id="1"/></w:endnotePr>"#
    } else {
        r#"<w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr>"#
    };
    let bytes = docx(body)
        .plain_styles()
        .word_part("t0", "endnotes", "endnotes.xml", "endnotes", &notes)
        .word_part("t1", "settings", "settings.xml", "settings", listed)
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
}

#[test]
fn reserves_and_draws_listed_endnote_continuation_notice_on_continuing_pages() {
    // 64 lines fit on page 1 (1 body + 1 separator + 62 endnote lines). When 70 endnote lines
    // overflow page 1 and settings.xml lists the continuationNotice (before=200 + line=200 =
    // 400 twips = 2 lines, trailing after=200 excluded), page 1 keeps 60 endnote lines and draws
    // 'C' on page 1 below them (not on page 2).
    let listed = continuation_notice_list(70, true);
    let on_p1 = find_all(&listed, 'e').iter().filter(|g| g.0 == 0).count();
    let notices = find_all(&listed, 'C');
    assert_eq!((on_p1, notices.len(), notices[0].0), (60, 1, 0));
}

/// The lines of the continuation notice at the foot of an endnote page are lines of the
/// endnotes' text, as the separators' and the endnotes' are: the body's text holds only the
/// paragraph that references the endnote, which has an address.
#[test]
fn the_endnote_continuation_notice_is_text_of_the_endnotes() {
    use crate::TextStory;

    let laid = continuation_notice_layout(70, true);
    let body = laid.text_map.story(TextStory::Body);
    let texts: Vec<&str> = body
        .iter()
        .map(|paragraph| paragraph.text.as_str())
        .collect();
    assert_eq!(texts.len(), 1, "the body's text: {texts:?}");
    assert!(
        body.iter()
            .all(|paragraph| paragraph.head.address.is_some())
    );
    let endnotes = laid.text_map.story(TextStory::Endnotes);
    assert!(
        endnotes.iter().any(|paragraph| paragraph.text == "C"),
        "the endnotes' text holds the notice"
    );
}

#[test]
fn omits_unlisted_or_final_page_endnote_continuation_notice() {
    // Without settings.xml listing w:id="1", the notice is ignored and page 1 keeps all 62 lines.
    let unlisted = continuation_notice_list(70, false);
    let unlisted_p1 = find_all(&unlisted, 'e').iter().filter(|g| g.0 == 0).count();
    assert_eq!((unlisted_p1, find_all(&unlisted, 'C').len()), (62, 0));

    // When all 62 endnote lines fit on page 1 without the notice, the final page omits the notice
    // and keeps all 62 lines on page 1.
    let fits = continuation_notice_list(62, true);
    assert_eq!(
        (
            fits.pages().len(),
            find_all(&fits, 'e').len(),
            find_all(&fits, 'C').len()
        ),
        (1, 62, 0)
    );
}

/// Lays out `lines` body paragraphs, the first of which references endnote 1, with a separator
/// and a continuation separator of one exact line of 240 twips each and endnote 1 of one exact
/// line of 240 twips, in mode 15, with the quirk `EndnoteSeparatorKeep` at `variant`. Gives
/// the widths of the rules on the first two pages, in dots.
fn separator_rules(lines: usize, variant: &str) -> (Vec<i64>, Vec<i64>) {
    let exact =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr>"#;
    let notes = format!(
        concat!(
            r#"<w:endnote w:type="separator" w:id="-1"><w:p>{exact}<w:r><w:separator/></w:r></w:p></w:endnote>"#,
            r#"<w:endnote w:type="continuationSeparator" w:id="0"><w:p>{exact}<w:r><w:continuationSeparator/></w:r></w:p></w:endnote>"#,
            r#"<w:endnote w:id="1"><w:p>{exact}<w:r><w:t>x</w:t></w:r></w:p></w:endnote>"#,
        ),
        exact = exact,
    );
    let first = r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#;
    let body = format!("{first}{}", p("b").repeat(lines - 1));
    let settings = r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#;
    let bytes = docx(&body)
        .plain_styles()
        .word_part("t0", "endnotes", "endnotes.xml", "endnotes", &notes)
        .word_part("t1", "settings", "settings.xml", "settings", settings)
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        overrides: crate::profile::Overrides::default().with_quirk("EndnoteSeparatorKeep", variant),
        ..crate::Options::base()
    };
    let list = crate::layout_with_fonts(&package, (&Fake, &crate::ArtPictures::new()), &options)
        .unwrap()
        .value
        .list;
    let widths = |page: usize| -> Vec<i64> {
        if page < list.pages().len() {
            rects(&list, page).iter().map(|r| r.2).collect()
        } else {
            Vec::new()
        }
    };
    (widths(0), widths(1))
}

#[test]
fn moves_the_separator_with_the_first_endnote_on_a_target_that_keeps_them_together() {
    // 63 body lines of 200 twips leave 360 twips: the separator of 240 twips fits and the
    // endnote's line of 240 twips below it does not. A rule of 2 inches is 600 dots.
    let short = vec![600];
    let (first, second) = separator_rules(63, "Alone");
    assert_eq!(first, short);
    assert_eq!(second.len(), 1);
    assert!(second[0] > 600, "{second:?}");
    // The separator goes to the next page with the endnote, under its own short rule.
    assert_eq!(
        separator_rules(63, "WithFirstLines"),
        (Vec::new(), short.clone())
    );
    // 62 lines leave 560 twips, room for the separator and the line, and both targets keep
    // the separator on the first page.
    for variant in ["Alone", "WithFirstLines"] {
        assert_eq!(separator_rules(62, variant), (short.clone(), Vec::new()));
    }
}

/// Lays out a two-paragraph body with `Auto(360)` (1.5x) line spacing where paragraph 1 carries
/// `first_runs` (`10 pt` paragraph mark, `Fake` single line = 200 twips at `10 pt`, 400 twips at
/// `20 pt`) and paragraph 2 holds a single `10 pt` marker `'z'`, and returns the vertical gap from
/// paragraph 1's top margin to `'z'`'s baseline in 300-dpi dots.
fn multiple_spaced_note_ref_gap(mode: Option<u32>, first_runs: &str, footnote: bool) -> i64 {
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr>{runs}</w:p>"#,
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>z</w:t></w:r></w:p>"#,
        ),
        runs = first_runs,
    );
    let mut builder = docx(&body).plain_styles();
    builder = if footnote {
        builder.word_part(
            "t0",
            "footnotes",
            "footnotes.xml",
            "footnotes",
            r#"<w:footnote w:id="1"><w:p><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#,
        )
    } else {
        builder.word_part(
            "t0",
            "endnotes",
            "endnotes.xml",
            "endnotes",
            r#"<w:endnote w:id="1"><w:p><w:r><w:t>n</w:t></w:r></w:p></w:endnote>"#,
        )
    };
    if let Some(mode) = mode {
        let settings = format!(
            r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
        );
        builder = builder.word_part("t1", "settings", "settings.xml", "settings", &settings);
    }
    let bytes = builder.zip().unwrap();
    let list = layout_bytes(&bytes);
    find_all(&list, 'z')[0].2
}

#[test]
fn adds_tall_note_reference_height_unscaled_before_mode_15() {
    // At 10 pt Fake has ascent 160 / descent 40 twips (single = 200 twips); at 20 pt it has
    // ascent 320 / descent 80 twips (single = 400 twips). Under 1.5x (Auto 360):
    // - Scaled (mode 15): p1 height = 1.5 * 400 = 600 twips.
    // - Unscaled note ref (modes < 15): 1.5 * 200 + rise (160) + drop (40) = 500 twips.
    let endnote_with_text = concat!(
        r#"<w:r><w:t>a</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:endnoteReference w:id="1"/></w:r>"#,
    );
    let footnote_with_text = concat!(
        r#"<w:r><w:t>a</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#,
    );
    let endnote_alone =
        r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:endnoteReference w:id="1"/></w:r>"#;

    for (runs, footnote) in [
        (endnote_with_text, false),
        (footnote_with_text, true),
        (endnote_alone, false),
    ] {
        assert_eq!(
            multiple_spaced_note_ref_gap(Some(15), runs, footnote),
            base(1440 + 600)
        );
        assert_eq!(
            multiple_spaced_note_ref_gap(Some(14), runs, footnote),
            base(1440 + 500)
        );
        assert_eq!(
            multiple_spaced_note_ref_gap(None, runs, footnote),
            base(1440 + 500)
        );
    }
}

/// Lays out a multi-column final section with 6 single-line paragraphs (`a`..`f`) and the given
/// endnote paragraphs under `mode`, returning `(x, y)` in 300-dpi dots for each requested marker.
fn multi_column_endnotes(
    mode: u32,
    cols: u32,
    endnote_paras: &[&str],
    markers: &[char],
) -> Vec<(i64, i64)> {
    use std::fmt::Write as _;

    let mut body = String::from(
        r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#,
    );
    for ch in ['b', 'c', 'd', 'e', 'f'] {
        let _ = write!(body, "<w:p><w:r><w:t>{ch}</w:t></w:r></w:p>");
    }
    let _ = write!(
        body,
        r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="{cols}" w:space="720"/></w:sectPr>"#
    );
    let mut notes = String::from(
        r#"<w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:endnote><w:endnote w:id="1">"#,
    );
    for para in endnote_paras {
        let _ = write!(notes, "<w:p><w:r><w:t>{para}</w:t></w:r></w:p>");
    }
    notes.push_str("</w:endnote>");
    let settings = format!(
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
    );
    let list = layout_endnote_doc(&body, &notes, &settings);
    markers
        .iter()
        .map(|&ch| {
            let hit = find_all(&list, ch)[0];
            (hit.1, hit.2)
        })
        .collect()
}

#[test]
fn balances_multi_column_body_and_endnotes_in_mode_15_only() {
    // Mode 15 balances 6 body lines 3+3 (`a..c` in col 1, `d..f` in col 2), places the separator
    // in col 1 below them, and balances the 4 endnote paragraphs 2+2 (`p,q` in col 1, `r,s` in
    // col 2) level below the separator.
    let m15 = multi_column_endnotes(15, 2, &["p", "q", "r", "s"], &['a', 'd', 'p', 'r']);
    assert_eq!(
        (m15[0].1, m15[2].0, m15[3].0, m15[2].1),
        (m15[1].1, m15[0].0, m15[1].0, m15[3].1)
    );
    assert!(m15[1].0 > m15[0].0 && m15[2].1 > m15[0].1);

    // Mode 14 leaves both body and endnotes unbalanced in col 1.
    let m14 = multi_column_endnotes(14, 2, &["p", "q", "r", "s"], &['a', 'd', 'p', 'r']);
    assert_eq!(
        (m14[1].0, m14[2].0, m14[3].0),
        (m14[0].0, m14[0].0, m14[0].0)
    );
    assert!(m14[3].1 > m14[2].1);
}

#[test]
fn three_column_two_line_endnote_stays_in_first_column() {
    // Three columns with a single 2-line widow-controlled endnote paragraph must not skip col 1
    // when the initial mean height is smaller than one line.
    let long = format!("{} y", "x".repeat(26));
    let pts = multi_column_endnotes(15, 3, &[&long], &['a', 'x', 'y']);
    assert_eq!((pts[1].0, pts[2].0), (pts[0].0, pts[0].0));
    assert!(pts[2].1 > pts[1].1);
}

fn layout_bytes(bytes: &[u8]) -> f_office_paint::DisplayList {
    let package = f_office_opc::Package::open(bytes, &f_office_opc::Limits::default()).unwrap();
    crate::layout_with_fonts(
        &package,
        (&Fake, &crate::ArtPictures::new()),
        &crate::Options::base(),
    )
    .unwrap()
    .value
    .list
}

/// Lays out a document with `body`, `endnotes`, and `settings` and returns the display list.
fn layout_endnote_doc(body: &str, endnotes: &str, settings: &str) -> f_office_paint::DisplayList {
    let bytes = docx(body)
        .plain_styles()
        .word_part("t0", "endnotes", "endnotes.xml", "endnotes", endnotes)
        .word_part("t1", "settings", "settings.xml", "settings", settings)
        .zip()
        .unwrap();
    layout_bytes(&bytes)
}

#[test]
fn places_endnotes_at_section_end_and_honors_no_endnote_deferral() {
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let notes = concat!(
        r#"<w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:endnote>"#,
        r#"<w:endnote w:id="1"><w:p><w:r><w:t>p</w:t></w:r></w:p></w:endnote>"#,
        r#"<w:endnote w:id="2"><w:p><w:r><w:t>q</w:t></w:r></w:p></w:endnote>"#,
    );
    let sect_end = r#"<w:endnotePr><w:pos w:val="sectEnd"/></w:endnotePr>"#;
    let s1 = |extra: &str| {
        format!(
            r#"<w:p><w:pPr><w:sectPr>{extra}{page}</w:sectPr></w:pPr><w:r><w:t>a</w:t></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#
        )
    };
    let tail = |extra: &str, text: &str, en: &str| {
        format!(
            r#"<w:p><w:r><w:t>{text}</w:t></w:r>{en}</w:p><w:sectPr>{extra}<w:type w:val="nextPage"/>{page}</w:sectPr>"#
        )
    };
    let ref2 = r#"<w:r><w:endnoteReference w:id="2"/></w:r>"#;

    // Basic sectEnd: S1 note `p` stays on page 0; S2 note `q` stays on page 1.
    let list = layout_endnote_doc(
        &format!("{}{}", s1(""), tail("", "b", ref2)),
        notes,
        sect_end,
    );
    assert_eq!(
        (
            list.pages().len(),
            find_all(&list, 'p')[0].0,
            find_all(&list, 'q')[0].0
        ),
        (2, 0, 1)
    );

    // `<w:noEndnote/>` on S1 defers `p` to S2; S3 without notes stays empty of notes.
    let mid = format!(
        r#"<w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/>{page}</w:sectPr></w:pPr><w:r><w:t>b</w:t></w:r>{ref2}</w:p>"#
    );
    let list = layout_endnote_doc(
        &format!("{}{mid}{}", s1("<w:noEndnote/>"), tail("", "c", "")),
        notes,
        sect_end,
    );
    assert_eq!(
        (
            list.pages().len(),
            find_all(&list, 'p')[0].0,
            find_all(&list, 'q')[0].0
        ),
        (3, 1, 1)
    );

    // Final section still flushes deferred endnotes even when it also sets `<w:noEndnote/>`.
    let list = layout_endnote_doc(
        &format!(
            "{}{}",
            s1("<w:noEndnote/>"),
            tail("<w:noEndnote/>", "b", "")
        ),
        notes,
        sect_end,
    );
    assert_eq!((list.pages().len(), find_all(&list, 'p')[0].0), (2, 1));

    // `settings.xml` governs `sectEnd` vs `docEnd`; section-level `endnotePr/pos` does not override.
    let list = layout_endnote_doc(
        &format!("{}{}", s1(sect_end), tail("", "b", ref2)),
        notes,
        "",
    );
    assert_eq!(
        (find_all(&list, 'p')[0].0, find_all(&list, 'q')[0].0),
        (1, 1)
    );
}

const SECT_END_PAGE: &str = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
const SECT_END_NOTE_WITH_AFTER: &str = concat!(
    r#"<w:endnote w:type="separator" w:id="-1"><w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:separator/></w:r></w:p></w:endnote>"#,
    r#"<w:endnote w:id="1"><w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact" w:after="240"/></w:pPr><w:r><w:t>p</w:t></w:r></w:p></w:endnote>"#,
);
const SECT_END_SETTINGS_15: &str = concat!(
    r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#,
    r#"<w:endnotePr><w:pos w:val="sectEnd"/></w:endnotePr>"#,
);

#[test]
fn skips_empty_section_end_paragraph_and_preserves_body_spacing_across_section_endnotes() {
    let page = SECT_END_PAGE;
    let notes = SECT_END_NOTE_WITH_AFTER;
    let sect_end = SECT_END_SETTINGS_15;

    // Empty section-end paragraph adds 0 height above separator while its `after="240"` still
    // collapses S2's `before="240"` on page 2.
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact" w:after="0"/></w:pPr><w:r><w:t>a</w:t></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:spacing w:line="320" w:lineRule="atLeast" w:after="240"/><w:sectPr>{page}</w:sectPr></w:pPr></w:p>"#,
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact" w:before="240"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:type w:val="nextPage"/>{page}</w:sectPr>"#,
        ),
        page = page
    );
    let list = layout_endnote_doc(&body, notes, sect_end);
    assert_eq!(list.pages().len(), 2);
    // `a` and `b` both sit at the top of their respective pages (0 pt before `b`).
    assert_eq!(find_all(&list, 'a')[0].2, find_all(&list, 'b')[0].2);
    // `p` sits two 240-twip lines below `a` (separator + note, 0 height for empty sectPr para).
    assert_eq!(
        find_all(&list, 'p')[0].2 - find_all(&list, 'a')[0].2,
        480 * 300 / 1440
    );
}

#[test]
fn preserves_continuous_endnote_spacing_and_keeps_trailing_page_break_section_endnotes() {
    let page = SECT_END_PAGE;
    let notes = SECT_END_NOTE_WITH_AFTER;
    let sect_end = SECT_END_SETTINGS_15;

    // Before a continuous section break, endnotes appear inline and `endnote.after` + `next.before`
    // do not collapse.
    let cont = format!(
        concat!(
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact" w:after="0"/><w:sectPr>{page}</w:sectPr></w:pPr><w:r><w:t>a</w:t></w:r><w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact" w:before="240"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr>"#,
        ),
        page = page
    );
    let list = layout_endnote_doc(&cont, notes, sect_end);
    assert_eq!(list.pages().len(), 1);
    let (ya, yp, yb) = (
        find_all(&list, 'a')[0].2,
        find_all(&list, 'p')[0].2,
        find_all(&list, 'b')[0].2,
    );
    assert_eq!(yp - ya, 480 * 300 / 1440);
    // `p` line (240 twips) + `en1.after` (240 twips) + `b.before` (240 twips) = 720 twips (150 dots).
    assert_eq!(yb - yp, 720 * 300 / 1440);

    // Trailing explicit page break before empty section-end paragraph keeps S1 endnotes on page 0.
    let trailing_br = format!(
        concat!(
            r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:endnoteReference w:id="1"/></w:r><w:r><w:br w:type="page"/></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:sectPr>{page}</w:sectPr></w:pPr></w:p>"#,
            r#"<w:p><w:r><w:t>b</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:type w:val="nextPage"/>{page}</w:sectPr>"#,
        ),
        page = page
    );
    let list = layout_endnote_doc(&trailing_br, notes, sect_end);
    assert_eq!(list.pages().len(), 2);
    assert_eq!(find_all(&list, 'p')[0].0, 0);
    assert_eq!(find_all(&list, 'b')[0].0, 1);
}
