//! Expected Word behavior across 35 programs that edit a document through its ranges, checked
//! against tracked ranges for the same steps: the text, the bold characters, the selection and the
//! held range after them, the values that the program read, and the saved document opened again.

use super::*;

/// A program: it edits the document, notes what it reads, and gives the range that it holds.
type Program = fn(&mut Macro) -> Result<Option<RangeId>, RangeError>;

/// A document that a program edits, and what the program noted.
struct Macro {
    document: DocumentEditor,
    notes: String,
}

impl Macro {
    fn range(&mut self, start: usize, end: usize) -> Result<RangeId, RangeError> {
        self.document.track_range(Utf16Range { start, end })
    }

    fn put(&mut self, start: usize, end: usize, text: &str) -> Result<RangeId, RangeError> {
        let range = self.range(start, end)?;
        self.document.set_range_text(range, text)?;
        Ok(range)
    }

    fn set_bold(&mut self, start: usize, end: usize, on: bool) -> Result<(), RangeError> {
        let range = self.range(start, end)?;
        self.document.set_range_bold(range, on)?;
        assert!(self.document.release_range(range));
        Ok(())
    }

    fn bold(&mut self, start: usize, end: usize) -> Result<TriState, RangeError> {
        let range = self.range(start, end)?;
        self.document.range_bold(range)
    }

    fn note(&mut self, text: impl std::fmt::Display) {
        self.notes.push_str(&text.to_string());
        self.notes.push(';');
    }

    fn note_text(&mut self, range: RangeId) -> Result<(), RangeError> {
        let text = self.document.range_text(range)?;
        self.note(String::from_utf16_lossy(&text));
        Ok(())
    }

    fn note_length(&mut self, range: RangeId) -> Result<(), RangeError> {
        let length = self.document.range_text(range)?.len();
        self.note(length);
        Ok(())
    }

    /// Notes the number of the error that Word gives where the editor gives `result`.
    fn note_error<T: std::fmt::Debug>(&mut self, result: Result<T, RangeError>) {
        let number = match result {
            Ok(_) => 0,
            Err(RangeError::OutOfRange) => 4608,
            Err(RangeError::Released) => 5825,
            Err(RangeError::Protected) => 6124,
            Err(other) => panic!("{other:?}"),
        };
        self.note(number);
    }
}

/// How Word had the document open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Writable,
    ReadOnly,
    Protected,
}

/// A program and what Word had after it.
struct Case {
    name: &'static str,
    text: &'static str,
    /// The caret before the program.
    caret: usize,
    open: Open,
    program: Program,
    /// What the program noted.
    notes: &'static str,
    /// The text after it, with the end of each paragraph as `\r`.
    after: &'static str,
    /// `b` for each unit of the text that is bold, `-` for each other one.
    bold: &'static str,
    /// The caret after it.
    caret_after: usize,
    /// Where the range that the program holds lies.
    held: Option<(usize, usize)>,
}

/// The document `text`, whose paragraphs `\r` parts, with the settings `settings`.
fn document(text: &str, settings: &str) -> DocumentEditor {
    let inner = text.replace('\r', "</w:t></w:r></w:p><w:p><w:r><w:t>");
    let body = format!("<w:p><w:r><w:t>{inner}</w:t></w:r></w:p>");
    let settings = format!(
        r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{settings}</w:settings>"#
    );
    let docx = package(&body, &[(Verb::Replace, "word/settings.xml", &settings)]);
    DocumentEditor::from_docx_bytes(&docx).unwrap()
}

/// The text of `document`, and for each of its units whether it is bold.
fn content(document: &mut DocumentEditor) -> (String, String) {
    let end = document.text_units().unwrap();
    let whole = document.track_range(Utf16Range { start: 0, end }).unwrap();
    let text = String::from_utf16(&document.range_text(whole).unwrap()).unwrap();
    document.release_range(whole);
    let bold = (0..end)
        .map(|start| {
            let unit = document
                .track_range(Utf16Range {
                    start,
                    end: start + 1,
                })
                .unwrap();
            let bold = document.range_bold(unit).unwrap();
            document.release_range(unit);
            match bold {
                TriState::On => 'b',
                TriState::Off => '-',
                _ => '?',
            }
        })
        .collect();
    (text, bold)
}

/// The document of `case` as Word had it open, with its caret.
fn opened(case: &Case) -> DocumentEditor {
    let settings = if case.open == Open::Protected {
        r#"<w:documentProtection w:edit="readOnly" w:enforcement="1"/>"#
    } else {
        ""
    };
    let mut document = document(case.text, settings);
    document.set_read_only(case.open == Open::ReadOnly);
    document.select(caret(case.caret)).unwrap();
    document
}

/// The empty range at `at`.
const fn caret(at: usize) -> Utf16Range {
    Utf16Range { start: at, end: at }
}

/// Runs `case` and checks each expected outcome.
fn check(case: &Case) {
    let name = case.name;
    let mut program = Macro {
        document: opened(case),
        notes: String::new(),
    };
    let before = program.document.to_docx_bytes().unwrap();
    let held = (case.program)(&mut program).unwrap();
    assert_eq!(program.notes, case.notes, "{name}: notes");
    let mut document = program.document;
    let held = held.map(|range| document.range_bounds(range).unwrap());
    let expected = case.held.map(|(start, end)| Utf16Range { start, end });
    assert_eq!(held, expected, "{name}: held range");
    let selection = document.selection_bounds();
    assert_eq!(selection, Ok(caret(case.caret_after)), "{name}: selection");
    let expected = (case.after.to_owned(), case.bold.to_owned());
    assert_eq!(content(&mut document), expected, "{name}: content");
    let copy = document.to_docx_bytes().unwrap();
    let mut reopened = DocumentEditor::from_docx_bytes(&copy).unwrap();
    assert_eq!(content(&mut reopened), expected, "{name}: reopened");
    let saved = match case.open {
        Open::Writable => Ok(copy),
        Open::ReadOnly => Err(SaveError::ReadOnly),
        Open::Protected => Ok(before),
    };
    assert_eq!(document.save(), saved, "{name}: save");
}

/// The case `name` on the writable document `draft` with the caret at its end.
const fn case(name: &'static str, program: Program) -> Case {
    Case {
        name,
        text: "draft",
        caret: 5,
        open: Open::Writable,
        program,
        notes: "",
        after: "",
        bold: "",
        caret_after: 0,
        held: None,
    }
}

fn macro_of_the_guide(run: &mut Macro) -> Result<Option<RangeId>, RangeError> {
    run.put(0, 5, "Done")?;
    run.set_bold(0, 4, true)?;
    Ok(None)
}

fn replace_and_read(run: &mut Macro) -> Result<Option<RangeId>, RangeError> {
    let range = run.range(0, 5)?;
    run.note_text(range)?;
    run.document.set_range_text(range, "Done")?;
    run.note_text(range)?;
    Ok(Some(range))
}

fn edit_refused(run: &mut Macro) -> Result<Option<RangeId>, RangeError> {
    let range = run.range(0, 5)?;
    let text = run.document.set_range_text(range, "x");
    run.note_error(text);
    let bold = run.document.set_range_bold(range, true);
    run.note_error(bold);
    run.note_text(range)?;
    Ok(Some(range))
}

#[test]
fn programs_that_edit_one_range_do_what_word_did() {
    let cases = [
        Case {
            after: "Done\r",
            bold: "bbbb-",
            ..case("macro", macro_of_the_guide)
        },
        Case {
            notes: "draft;Done;",
            after: "Done\r",
            bold: "-----",
            held: Some((0, 4)),
            ..case("replace-and-read", replace_and_read)
        },
        Case {
            caret: 3,
            notes: "draft;Done;",
            after: "Done\r",
            bold: "-----",
            held: Some((0, 4)),
            ..case("selection-inside", replace_and_read)
        },
        Case {
            notes: ";--;",
            after: "dr--aft\r",
            bold: "--------",
            caret_after: 7,
            held: Some((2, 4)),
            ..case("insert", |run| {
                let range = run.range(2, 2)?;
                run.note_text(range)?;
                run.document.set_range_text(range, "--")?;
                run.note_text(range)?;
                Ok(Some(range))
            })
        },
        Case {
            after: "xydraft\r",
            bold: "bbbb----",
            caret_after: 7,
            held: Some((0, 2)),
            ..case("insert-at-start", |run| {
                run.set_bold(0, 2, true)?;
                run.put(0, 0, "xy").map(Some)
            })
        },
        Case {
            after: "drxyaft\r",
            bold: "bbbb----",
            caret_after: 7,
            held: Some((2, 4)),
            ..case("insert-after-bold", |run| {
                run.set_bold(0, 2, true)?;
                run.put(2, 2, "xy").map(Some)
            })
        },
        Case {
            after: "drxyaft\r",
            bold: "----bbb-",
            caret_after: 7,
            held: Some((2, 4)),
            ..case("insert-before-bold", |run| {
                run.set_bold(2, 5, true)?;
                run.put(2, 2, "xy").map(Some)
            })
        },
    ];
    cases.iter().for_each(check);
}

#[test]
fn replacements_at_the_edge_of_bold_text_do_what_word_did() {
    let cases = [
        Case {
            after: "drXY\r",
            bold: "bbbb-",
            caret_after: 2,
            held: Some((2, 4)),
            ..case("replace-out-of-bold", |run| {
                run.set_bold(0, 3, true)?;
                run.put(2, 5, "XY").map(Some)
            })
        },
        Case {
            after: "dXY\r",
            bold: "----",
            caret_after: 1,
            held: Some((1, 3)),
            ..case("replace-into-bold", |run| {
                run.set_bold(3, 5, true)?;
                run.put(1, 5, "XY").map(Some)
            })
        },
        Case {
            notes: "0;",
            after: "dt\r",
            bold: "b--",
            caret_after: 2,
            held: Some((1, 1)),
            ..case("replace-with-nothing", |run| {
                run.set_bold(0, 3, true)?;
                let range = run.put(1, 4, "")?;
                run.note_length(range)?;
                Ok(Some(range))
            })
        },
    ];
    cases.iter().for_each(check);
}

#[test]
fn programs_on_paragraphs_do_what_word_did() {
    let two = |name, program| Case {
        text: "draft\rsecond",
        ..case(name, program)
    };
    let cases = [
        Case {
            caret: 3,
            notes: "On;",
            after: "draft\rxysecond\r",
            bold: "------bbbbbbbb-",
            caret_after: 3,
            held: Some((6, 8)),
            ..two("insert-at-paragraph-start", |run| {
                run.set_bold(6, 12, true)?;
                let bold = run.bold(6, 6)?;
                run.note(format!("{bold:?}"));
                run.put(6, 6, "xy").map(Some)
            })
        },
        Case {
            caret: 12,
            after: "Done\rsecond\r",
            bold: "bbbb--------",
            caret_after: 11,
            ..two("separate-paragraph", macro_of_the_guide)
        },
        Case {
            caret: 2,
            notes: "second;",
            after: "draft\r2nd\r",
            bold: "------bbb-",
            caret_after: 2,
            held: Some((6, 9)),
            ..two("second-paragraph", |run| {
                let range = run.range(6, 12)?;
                run.note_text(range)?;
                run.document.set_range_text(range, "2nd")?;
                run.set_bold(6, 9, true)?;
                Ok(Some(range))
            })
        },
        Case {
            notes: "3;",
            after: "dr1\r2ft\r",
            bold: "--------",
            caret_after: 7,
            held: Some((2, 5)),
            ..case("insert-paragraph", |run| {
                let range = run.put(2, 3, "1\r2")?;
                run.note_length(range)?;
                Ok(Some(range))
            })
        },
        Case {
            notes: "6;5;",
            after: "Done\r",
            bold: "-----",
            held: Some((0, 5)),
            ..case("replace-final-mark", |run| {
                let range = run.range(0, 6)?;
                run.note_length(range)?;
                run.document.set_range_text(range, "Done")?;
                run.note_length(range)?;
                Ok(Some(range))
            })
        },
    ];
    cases.iter().for_each(check);
}

#[test]
fn programs_on_pairs_of_units_do_what_word_did() {
    let face = |name, program| Case {
        text: "a\u{1F600}b",
        caret: 4,
        ..case(name, program)
    };
    let cases = [
        Case {
            notes: "2;b;z;",
            after: "azb\r",
            bold: "--b-",
            caret_after: 3,
            held: Some((1, 2)),
            ..face("astral", |run| {
                let range = run.range(1, 3)?;
                run.note_length(range)?;
                let last = run.range(3, 4)?;
                run.note_text(last)?;
                run.set_bold(3, 4, true)?;
                run.document.set_range_text(range, "z")?;
                run.note_text(range)?;
                Ok(Some(range))
            })
        },
        Case {
            notes: "1;",
            after: "a\u{1F600}b\r",
            bold: "-----",
            caret_after: 4,
            held: Some((1, 2)),
            ..face("half-of-astral", |run| {
                let range = run.range(1, 2)?;
                run.note_length(range)?;
                Ok(Some(range))
            })
        },
    ];
    cases.iter().for_each(check);
}

#[test]
fn programs_that_fail_or_only_read_do_what_word_did() {
    let cases = [
        Case {
            caret: 2,
            notes: "4608;",
            after: "draft\r",
            bold: "------",
            caret_after: 2,
            ..case("insert-after-final-mark", |run| {
                let range = run.range(6, 6);
                run.note_error(range);
                Ok(None)
            })
        },
        Case {
            notes: "On;Off;Mixed;On;Off;",
            after: "draft\r",
            bold: "-b-bb-",
            caret_after: 5,
            ..case("bold-values", |run| {
                run.set_bold(0, 2, true)?;
                for (start, end) in [(0, 2), (3, 5), (0, 5), (1, 1), (4, 4)] {
                    let bold = run.bold(start, end)?;
                    run.note(format!("{bold:?}"));
                }
                run.set_bold(3, 5, true)?;
                run.set_bold(0, 1, false)?;
                Ok(None)
            })
        },
        Case {
            notes: "4608;4608;4608;0;",
            after: "Draft\r",
            bold: "------",
            caret_after: 5,
            held: Some((0, 1)),
            // Word's program also asks for a range from -1, which the type of the places rules
            // out here.
            ..case("invalid-range", |run| {
                for (start, end) in [(0, 99), (0, 7), (3, 1)] {
                    let range = run.range(start, end);
                    run.note_error(range);
                }
                let range = run.range(0, 1)?;
                let text = run.document.set_range_text(range, "D");
                run.note_error(text);
                Ok(Some(range))
            })
        },
        Case {
            open: Open::ReadOnly,
            notes: "0;0;x;",
            after: "x\r",
            bold: "b-",
            held: Some((0, 1)),
            ..case("read-only", edit_refused)
        },
        Case {
            open: Open::Protected,
            notes: "6124;0;draft;",
            after: "draft\r",
            bold: "------",
            caret_after: 5,
            held: Some((0, 5)),
            ..case("protected", edit_refused)
        },
        // A program that closes the document lets its ranges go. The document of the editor
        // stays, where Word's went.
        Case {
            notes: "5825;5825;",
            after: "draft\r",
            bold: "------",
            caret_after: 5,
            ..case("closed-document", |run| {
                let range = run.range(0, 5)?;
                run.document.release_ranges();
                let text = run.document.set_range_text(range, "late");
                run.note_error(text);
                let bold = run.document.range_bold(range);
                run.note_error(bold);
                Ok(None)
            })
        },
    ];
    cases.iter().for_each(check);
}

/// Holds the range `held` of `draft` and puts `text` in place of the range `edited`.
macro_rules! hold_and_edit {
    ($held:expr, $edited:expr, $text:expr) => {
        |run| {
            let (held, edited): ((usize, usize), (usize, usize)) = ($held, $edited);
            let range = run.range(held.0, held.1)?;
            run.put(edited.0, edited.1, $text)?;
            Ok(Some(range))
        }
    };
}

/// The name, the program, the caret before, the text, the caret and the held range after.
type Moved = (
    &'static str,
    Program,
    usize,
    &'static str,
    usize,
    (usize, usize),
);

fn check_moved(cases: &[Moved]) {
    for &(name, program, caret, after, caret_after, held) in cases {
        check(&Case {
            caret,
            after,
            bold: "-----------".get(..after.len()).unwrap(),
            caret_after,
            held: Some(held),
            ..case(name, program)
        });
    }
}

#[test]
fn a_held_range_moves_as_word_moved_it_beside_an_edit() {
    check_moved(&[
        (
            "other-range-moves",
            hold_and_edit!((3, 5), (0, 1), "Dddd"),
            5,
            "Ddddraft\r",
            8,
            (6, 8),
        ),
        (
            "held-insert-at-start",
            hold_and_edit!((2, 4), (2, 2), "XY"),
            4,
            "drXYaft\r",
            6,
            (2, 6),
        ),
        (
            "held-insert-at-end",
            hold_and_edit!((2, 4), (4, 4), "XY"),
            4,
            "drafXYt\r",
            4,
            (2, 4),
        ),
        (
            "held-insert-inside",
            hold_and_edit!((1, 4), (2, 2), "XY"),
            2,
            "drXYaft\r",
            2,
            (1, 6),
        ),
        (
            "held-empty-insert",
            hold_and_edit!((2, 2), (2, 2), "XY"),
            3,
            "drXYaft\r",
            5,
            (2, 2),
        ),
        (
            "held-replace-before",
            hold_and_edit!((2, 4), (1, 2), "XYZ"),
            2,
            "dXYZaft\r",
            1,
            (1, 6),
        ),
        (
            "held-replace-after",
            hold_and_edit!((2, 4), (4, 5), "XYZ"),
            4,
            "drafXYZ\r",
            4,
            (2, 4),
        ),
    ]);
}

#[test]
fn a_held_range_moves_as_word_moved_it_under_an_edit() {
    check_moved(&[
        (
            "held-replace-over-start",
            hold_and_edit!((2, 4), (1, 3), "XYZ"),
            1,
            "dXYZft\r",
            1,
            (1, 5),
        ),
        (
            "held-replace-over-end",
            hold_and_edit!((2, 4), (3, 5), "XYZ"),
            0,
            "draXYZ\r",
            0,
            (2, 3),
        ),
        (
            "held-replace-around",
            hold_and_edit!((2, 4), (1, 5), "XYZ"),
            5,
            "dXYZ\r",
            1,
            (1, 1),
        ),
        (
            "held-replace-same",
            hold_and_edit!((2, 4), (2, 4), "XYZ"),
            3,
            "drXYZt\r",
            2,
            (2, 2),
        ),
        (
            "held-replace-inside",
            hold_and_edit!((1, 5), (2, 4), "XYZ"),
            1,
            "drXYZt\r",
            1,
            (1, 6),
        ),
    ]);
}
