//! The tracked ranges of a document editor beside what Word's own runs show: one undo step for
//! a program, the ranges and the session's selection while a person types and undoes, the
//! content that the places do not count, and the protection of a document.

use f_office::transaction::EditRange;

use super::*;

const TWO: &str =
    "<w:p><w:r><w:t>first words</w:t></w:r></w:p><w:p><w:r><w:t>second</w:t></w:r></w:p>";

const fn at(start: usize, end: usize) -> Utf16Range {
    Utf16Range { start, end }
}

fn editor_of(body: &str) -> DocumentEditor {
    DocumentEditor::from_docx_bytes(&package(body, &[])).unwrap()
}

/// An editor of two paragraphs whose settings part holds `settings`.
fn with_settings(settings: &str) -> DocumentEditor {
    let part = format!(
        r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{settings}</w:settings>"#
    );
    let docx = package(TWO, &[(Verb::Replace, "word/settings.xml", &part)]);
    DocumentEditor::from_docx_bytes(&docx).unwrap()
}

fn range_text(document: &DocumentEditor, range: RangeId) -> String {
    String::from_utf16(&document.range_text(range).unwrap()).unwrap()
}

fn whole_text(document: &DocumentEditor) -> String {
    document.source().plain_text(None)
}

#[test]
fn the_edits_of_a_program_are_one_step_of_the_history() {
    let mut document = editor_of(TWO);
    let opened = document.to_docx_bytes().unwrap();
    document.select(at(3, 3)).unwrap();
    let stopped: Result<(), RangeError> = document.transaction(|document| {
        let range = document.track_range(at(0, 5))?;
        document.set_range_text(range, "1st")?;
        document.set_range_bold(range, true)?;
        document.transaction(|document| document.set_range_text(range, "one\rtwo"))?;
        assert_eq!(document.undo(), Err(EditRefusal::NotAllowed));
        document.track_range(at(0, 99)).map(|_| ())
    });
    assert_eq!(stopped, Err(RangeError::OutOfRange));
    assert_eq!(whole_text(&document), "one\ntwo words\nsecond");
    document.undo().unwrap();
    assert_eq!(document.to_docx_bytes().unwrap(), opened);
    assert_eq!(document.selection_bounds(), Ok(at(3, 3)));
    assert_eq!(document.undo(), Err(EditRefusal::NothingToUndo));
    document.redo().unwrap();
    assert_eq!(whole_text(&document), "one\ntwo words\nsecond");
}

#[test]
fn an_edit_after_a_program_is_a_step_of_its_own() {
    let mut document = editor_of(TWO);
    let range = document.track_range(at(0, 5)).unwrap();
    document
        .transaction(|document| document.set_range_text(range, "1st"))
        .unwrap();
    document.set_range_text(range, "2nd").unwrap();
    document.undo().unwrap();
    assert_eq!(whole_text(&document), "1st words\nsecond");
}

#[test]
fn a_session_follows_a_program_and_the_ranges_follow_the_session() {
    let mut session = session_of(TWO);
    select(&mut session, 1, 0, 6);
    let range = session
        .edit_document(|document| {
            let range = document.track_range(at(12, 18)).unwrap();
            let first = document.track_range(at(0, 5)).unwrap();
            document.set_range_text(first, "1st").unwrap();
            document.release_range(first);
            range
        })
        .unwrap();
    assert_eq!(session.document().range_bounds(range), Ok(at(10, 16)));
    assert_eq!(session.document().selection_bounds(), Ok(at(10, 16)));
    select(&mut session, 0, 0, 0);
    type_text(&mut session, "The ");
    run(&mut session, EditorCommand::SplitParagraph);
    assert_eq!(session.document().range_bounds(range), Ok(at(15, 21)));
    run(&mut session, EditorCommand::Undo);
    run(&mut session, EditorCommand::Undo);
    assert_eq!(session.document().range_bounds(range), Ok(at(10, 16)));
    // Typed text over a selection moves a held range as a program's edit does.
    select(&mut session, 1, 2, 6);
    type_text(&mut session, "a");
    assert_eq!(session.document().range_bounds(range), Ok(at(10, 12)));
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Viewing),
    );
    let refused = session.edit_document(|document| document.held_ranges());
    assert_eq!(refused, Err(EditRefusal::NotAllowed));
}

#[test]
fn a_cancelled_composition_gives_the_ranges_back() {
    let mut session = session_of(TWO);
    let range = session
        .edit_document(|document| document.track_range(at(2, 8)).unwrap())
        .unwrap();
    select(&mut session, 0, 0, 5);
    let preedit = EditorCommand::ImePreedit {
        text: "xyz".to_owned(),
        cursor_utf8: None,
    };
    run(&mut session, preedit);
    assert_eq!(session.document().range_bounds(range), Ok(at(0, 6)));
    run(&mut session, EditorCommand::ImeCancel);
    assert_eq!(session.document().range_bounds(range), Ok(at(2, 8)));
}

#[test]
fn a_composition_moves_the_ranges_as_typed_text_does() {
    let mut session = session_of(TWO);
    let ranges = session
        .edit_document(|document| {
            [at(2, 8), at(6, 7), at(0, 11)].map(|range| document.track_range(range).unwrap())
        })
        .unwrap();
    select(&mut session, 0, 0, 5);
    for text in ["x", "xyzxyz", "xy"] {
        let preedit = EditorCommand::ImePreedit {
            text: text.to_owned(),
            cursor_utf8: None,
        };
        run(&mut session, preedit);
    }
    run(&mut session, EditorCommand::ImeCommit("abc".to_owned()));
    let found = ranges.map(|range| session.document().range_bounds(range).unwrap());
    assert_eq!(text(&session), "abc words\nsecond");
    assert_eq!(found, [at(0, 6), at(4, 5), at(0, 9)]);
}

#[test]
fn a_read_only_document_takes_edits_and_refuses_the_save() {
    let mut session = session_of(TWO);
    session.set_read_only(true);
    type_text(&mut session, "The ");
    let refused = session.dispatch(EditorCommand::SaveNow);
    assert_eq!(refused, Err(EditRefusal::ReadOnly));
    assert!(session.to_docx_bytes().is_ok());
}

#[test]
fn new_paragraphs_look_like_the_first_replaced_character() {
    let mut document = editor_of(concat!(
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>ab</w:t></w:r>"#,
        "<w:r><w:rPr><w:b/></w:rPr><w:t>cd</w:t></w:r><w:r><w:t>ef</w:t></w:r></w:p>"
    ));
    let range = document.track_range(at(2, 5)).unwrap();
    document.set_range_text(range, "1\r\r2\u{B}\t3").unwrap();
    assert_eq!(range_text(&document, range), "1\r\r2\u{B}\t3");
    assert_eq!(whole_text(&document), "ab1\n\n2\n\t3f");
    assert_eq!(document.range_bold(range), Ok(TriState::On));
    let last = document.track_range(at(9, 10)).unwrap();
    assert_eq!(range_text(&document, last), "f");
    assert_eq!(document.range_bold(last), Ok(TriState::Off));
    let saved = document.to_docx_bytes().unwrap();
    let xml = String::from_utf8(document.source().main().to_bytes()).unwrap();
    assert_eq!(xml.matches(r#"<w:jc w:val="center"/>"#).count(), 3);
    assert_eq!(
        whole_text(&DocumentEditor::from_docx_bytes(&saved).unwrap()),
        "ab1\n\n2\n\t3f"
    );
}

#[test]
fn a_range_with_the_end_of_a_paragraph_joins_it_to_the_next() {
    let mut document = editor_of(TWO);
    let next = document.track_range(at(12, 18)).unwrap();
    let range = document.track_range(at(6, 12)).unwrap();
    assert_eq!(range_text(&document, range), "words\r");
    document.set_range_text(range, "").unwrap();
    assert_eq!(whole_text(&document), "first second");
    assert_eq!(document.range_bounds(range), Ok(at(6, 6)));
    assert_eq!(document.range_bounds(next), Ok(at(6, 12)));
}

#[test]
fn the_end_of_the_last_paragraph_takes_bold() {
    let mut document = editor_of(TWO);
    let end = document.text_units().unwrap();
    let mark = document.track_range(at(end - 1, end)).unwrap();
    assert_eq!(document.range_bold(mark), Ok(TriState::Off));
    document.set_range_bold(mark, true).unwrap();
    assert_eq!(document.range_bold(mark), Ok(TriState::On));
    let more = document.track_range(at(end - 2, end)).unwrap();
    assert_eq!(document.range_bold(more), Ok(TriState::Mixed));
    document.set_range_bold(more, false).unwrap();
    assert_eq!(document.range_bold(more), Ok(TriState::Off));
}

#[test]
fn a_place_inside_a_character_moves_with_it_and_goes_with_it() {
    let mut document = editor_of("<w:p><w:r><w:t>a\u{1F600}b</w:t></w:r></w:p>");
    let half = document.track_range(at(2, 4)).unwrap();
    let refused = document.set_range_text(half, "x");
    let halved = RangeError::Unsupported(UnsupportedRange::HalfCharacter);
    assert_eq!(refused, Err(halved));
    let before = document.track_range(at(1, 1)).unwrap();
    document.set_range_text(before, "\u{1F600}").unwrap();
    assert_eq!(document.range_bounds(half), Ok(at(4, 6)));
    let face = document.track_range(at(3, 5)).unwrap();
    document.set_range_text(face, "").unwrap();
    assert_eq!(document.range_bounds(half), Ok(at(3, 4)));
}

#[test]
fn places_behind_a_table_or_a_field_are_not_counted() {
    let plain = "<w:p><w:r><w:t>ab</w:t></w:r></w:p>";
    let cell = format!("<w:tc><w:tcPr/>{plain}</w:tc>");
    let table = format!("<w:tbl><w:tblPr/><w:tblGrid/><w:tr>{cell}{cell}</w:tr></w:tbl>");
    let field = r#"<w:p><w:fldSimple w:instr="PAGE"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#;
    let not_counted = RangeError::Unsupported(UnsupportedRange::Place);
    for object in [table.as_str(), field] {
        let mut document = editor_of(&format!("{plain}{object}{plain}"));
        assert_eq!(document.text_units(), Err(not_counted.clone()));
        let range = document.track_range(at(0, 3)).unwrap();
        assert_eq!(range_text(&document, range), "ab\r");
        assert_eq!(document.track_range(at(0, 4)), Err(not_counted.clone()));
        // A range of the source is held there, and takes edits.
        let last = *document.source().paragraphs().last().unwrap();
        let held = document
            .track_edit_range(EditRange::new(
                EditPosition::new(last, 0, Affinity::After),
                EditPosition::new(last, 1, Affinity::Before),
            ))
            .unwrap();
        document.set_range_text(held, "long ").unwrap();
        assert!(whole_text(&document).ends_with("long b"));
        assert_eq!(document.range_bounds(held), Err(not_counted.clone()));
    }
}

#[test]
fn a_range_says_why_it_does_nothing() {
    let mut document = editor_of(TWO);
    let range = document.track_range(at(0, 5)).unwrap();
    let control = RangeError::Unsupported(UnsupportedRange::ControlCharacter);
    assert_eq!(document.set_range_text(range, "a\nb"), Err(control));
    let empty = document.track_range(at(1, 1)).unwrap();
    assert_eq!(document.set_range_bold(empty, true), Ok(()));
    assert_eq!(document.revision(), 0);
    assert!(document.release_range(range));
    assert!(!document.release_range(range));
    assert_eq!(document.range_text(range), Err(RangeError::Released));
}

#[test]
fn the_kind_of_a_protection_says_which_edits_a_range_takes() {
    let kind = |edit: &str, enforced: &str| {
        let mut document = with_settings(&format!(
            r#"<w:documentProtection w:edit="{edit}" w:enforcement="{enforced}"/>"#
        ));
        let range = document.track_range(at(0, 5)).unwrap();
        document.set_range_text(range, "x")
    };
    for edit in ["readOnly", "comments", "forms"] {
        assert_eq!(kind(edit, "1"), Err(RangeError::Protected), "{edit}");
        assert_eq!(kind(edit, "0"), Ok(()), "{edit}");
    }
    let tracked = RangeError::Unsupported(UnsupportedRange::TrackedOnly);
    assert_eq!(kind("trackedChanges", "1"), Err(tracked));
}

#[test]
fn a_document_that_tracks_changes_records_the_edits_of_a_range() {
    let mut session = EditorSession::from_docx_bytes(&package(TWO, &[])).unwrap();
    session.set_revision_author(Some("A writer".to_owned()));
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Suggesting),
    );
    session
        .edit_document(|document| {
            let range = document.track_range(at(0, 5)).unwrap();
            document.set_range_text(range, "1st\r2nd").unwrap();
            // The deleted text stays in the file and is no text of the document, so the places
            // from that paragraph on do not count.
            let not_counted = RangeError::Unsupported(UnsupportedRange::Place);
            assert_eq!(document.range_text(range), Err(not_counted));
        })
        .unwrap();
    assert_eq!(text(&session), "1st\n2nd words\nsecond");
    let xml = main_xml(&session);
    assert!(
        xml.contains("<w:ins ") && xml.contains("<w:delText"),
        "{xml}"
    );
}

#[test]
fn a_range_in_a_removed_table_goes_to_the_text_after_it() {
    let mut session = session_of(&format!(
        "{TWO}<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"900\"/></w:tblGrid><w:tr><w:tc><w:tcPr/><w:p/></w:tc></w:tr></w:tbl><w:p/>"
    ));
    let cell = place(&session, 2, 0);
    let held = session
        .edit_document(|document| document.track_edit_range(EditRange::caret(cell)).unwrap())
        .unwrap();
    select(&mut session, 2, 0, 0);
    run(
        &mut session,
        EditorCommand::EditTable(TableEdit::DeleteTable),
    );
    assert_eq!(session.document().range_bounds(held), Ok(at(19, 19)));
}

/// New text at an end of a range widens it, and an end of another range where the text goes in
/// stays in front of it.
#[test]
fn text_goes_in_at_either_end_of_a_range() {
    // The side, the range, then the text, the range and the ranges 0 to 3 and 3 to 5 after it.
    let cases = [
        (
            RangeSide::End,
            at(1, 3),
            "firXYst",
            at(1, 5),
            at(0, 3),
            at(3, 7),
        ),
        (
            RangeSide::Start,
            at(3, 5),
            "firXYst",
            at(3, 7),
            at(0, 3),
            at(3, 7),
        ),
        (
            RangeSide::End,
            at(3, 3),
            "firXYst",
            at(3, 5),
            at(0, 3),
            at(3, 7),
        ),
        (
            RangeSide::Start,
            at(3, 3),
            "firXYst",
            at(3, 5),
            at(0, 3),
            at(3, 7),
        ),
    ];
    for (side, bounds, text, widened, before, after) in cases {
        let mut document = editor_of("<w:p><w:r><w:t>first</w:t></w:r></w:p>");
        let range = document.track_range(bounds).unwrap();
        let others = [at(0, 3), at(3, 5)].map(|other| document.track_range(other).unwrap());
        document.insert_at_range(range, side, "XY").unwrap();
        assert_eq!(whole_text(&document), text);
        assert_eq!(document.range_bounds(range), Ok(widened), "{side:?}");
        let moved = others.map(|other| document.range_bounds(other).unwrap());
        assert_eq!(moved, [before, after], "{side:?}");
        assert_eq!(document.held_ranges(), 3);
        document.undo().unwrap();
        assert_eq!(whole_text(&document), "first");
    }
}

#[test]
fn text_after_the_last_paragraph_goes_in_before_its_end() {
    let mut document = editor_of(TWO);
    let whole = document.track_range(at(0, 19)).unwrap();
    document
        .insert_at_range(whole, RangeSide::End, " one\rthird")
        .unwrap();
    assert_eq!(whole_text(&document), "first words\nsecond one\nthird");
    assert_eq!(document.range_bounds(whole), Ok(at(0, 29)));

    // The end of a paragraph that is not the last is the start of the next one.
    let first = document.track_range(at(0, 12)).unwrap();
    document
        .insert_at_range(first, RangeSide::End, "the ")
        .unwrap();
    assert_eq!(whole_text(&document), "first words\nthe second one\nthird");
    assert_eq!(document.range_bounds(first), Ok(at(0, 16)));
}

#[test]
fn a_refused_insert_holds_no_other_range() {
    let protection = r#"<w:documentProtection w:edit="readOnly" w:enforcement="1"/>"#;
    let mut document = with_settings(protection);
    let range = document.track_range(at(0, 5)).unwrap();
    let refused = document.insert_at_range(range, RangeSide::End, "XY");
    assert_eq!(refused, Err(RangeError::Protected));
    assert_eq!(document.range_bounds(range), Ok(at(0, 5)));
    assert_eq!(document.held_ranges(), 1);
}

#[test]
fn a_range_moves_without_its_text_and_a_second_one_goes_its_own_way() {
    let mut document = editor_of(TWO);
    let range = document.track_range(at(1, 3)).unwrap();
    let copy = document.duplicate_range(range).unwrap();
    document.move_range(copy, at(12, 18)).unwrap();
    assert_eq!(document.range_bounds(range), Ok(at(1, 3)));
    assert_eq!(range_text(&document, copy), "second");
    assert_eq!(
        document.move_range(copy, at(5, 99)),
        Err(RangeError::OutOfRange)
    );
    assert_eq!(document.held_ranges(), 2);
    document.release_range(copy);
    assert_eq!(document.duplicate_range(copy), Err(RangeError::Released));
    assert_eq!(
        document.move_range(copy, at(0, 1)),
        Err(RangeError::Released)
    );
}

#[test]
fn a_range_collapses_to_either_end() {
    let mut document = editor_of(TWO);
    // The last range holds the end of the last paragraph, and then lies before it.
    let cases = [
        (at(1, 3), RangeSide::Start, 1),
        (at(1, 3), RangeSide::End, 3),
        (at(0, 12), RangeSide::End, 12),
        (at(12, 19), RangeSide::End, 18),
    ];
    for (bounds, side, place) in cases {
        let range = document.track_range(bounds).unwrap();
        document.collapse_range(range, side).unwrap();
        assert_eq!(document.range_bounds(range), Ok(at(place, place)));
    }
}

#[test]
fn italic_and_bold_do_not_change_each_other() {
    let mut document = editor_of(TWO);
    let [bold, italic] = [at(0, 5), at(3, 8)].map(|part| document.track_range(part).unwrap());
    document.set_range_bold(bold, true).unwrap();
    document.set_range_italic(italic, true).unwrap();
    let states = |document: &DocumentEditor, range| {
        let bold = document.range_bold(range).unwrap();
        (bold, document.range_italic(range).unwrap())
    };
    let (on, off, mixed) = (TriState::On, TriState::Off, TriState::Mixed);
    assert_eq!(states(&document, bold), (on, mixed));
    assert_eq!(states(&document, italic), (mixed, on));
    document.set_range_italic(bold, false).unwrap();
    assert_eq!(states(&document, bold), (on, off));

    // The end of the last paragraph has a look of its own.
    let end = document.track_range(at(18, 19)).unwrap();
    document.set_range_italic(end, true).unwrap();
    assert_eq!(states(&document, end), (off, on));
}

/// The underline, the size and the font of `range`.
fn font_of(
    document: &DocumentEditor,
    range: RangeId,
) -> (Option<Underline>, Option<u32>, Option<String>) {
    (
        document.range_underline(range).unwrap(),
        document.range_font_size(range).unwrap(),
        document.range_font(range).unwrap(),
    )
}

#[test]
fn a_font_reads_as_it_was_set_and_shows_where_it_differs() {
    let mut document = editor_of(TWO);
    let [part, whole] = [at(0, 5), at(0, 19)].map(|place| document.track_range(place).unwrap());
    assert_eq!(font_of(&document, whole).0, Some(Underline::None));
    let set = |document: &mut DocumentEditor, range| {
        document.set_range_underline(range, Underline::Double)?;
        document.set_range_font_size(range, 29)?;
        document.set_range_font(range, "Courier New")
    };
    set(&mut document, part).unwrap();
    let new = (
        Some(Underline::Double),
        Some(29),
        Some("Courier New".to_owned()),
    );
    assert_eq!(font_of(&document, part), new);
    assert_eq!(font_of(&document, whole), (None, None, None));

    // The whole text has the end of the last paragraph too.
    set(&mut document, whole).unwrap();
    assert_eq!(font_of(&document, whole), new);
}

/// The font of the end of the last paragraph changes in the Latin slots only.
#[test]
fn the_last_end_of_a_paragraph_keeps_its_other_fonts() {
    let mut document = editor_of(
        r#"<w:p><w:pPr><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:cs="David"/></w:rPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#,
    );
    let mark = document.track_range(at(3, 4)).unwrap();
    document.set_range_font(mark, "Courier New").unwrap();
    let paragraph = document.source().paragraphs()[0];
    let format = document.source().mark_format(paragraph).unwrap();
    assert_eq!(format.font_family.as_deref(), Some("Courier New"));
    assert_eq!(format.complex_font_family.as_deref(), Some("David"));
}

#[test]
fn a_range_touches_the_paragraphs_that_it_holds_a_part_of() {
    let mut document = editor_of(TWO);
    let [first, second] = [at(0, 12), at(12, 19)];
    let cases = [
        (at(0, 19), vec![first, second]),
        (at(11, 13), vec![first, second]),
        (at(3, 12), vec![first]),
        (at(11, 12), vec![first]),
        (at(11, 11), vec![first]),
        (at(12, 12), vec![second]),
        (at(18, 19), vec![second]),
    ];
    for (place, paragraphs) in cases {
        let range = document.track_range(place).unwrap();
        assert_eq!(
            document.range_paragraphs(range),
            Ok(paragraphs),
            "{place:?}"
        );
    }
}
