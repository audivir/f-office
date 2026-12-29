//! Word's objects on small documents: the host by itself, Word's recorded runs, and the real
//! engine when the environment names its file.

mod host;
mod real;
mod recorded;

use f_office_docs::editor::{DocumentEditor, TriState, Utf16Range};
use f_office_docx::testing::{WordParts as _, docx};
use f_office_macros::*;

use crate::*;

/// The document `text`, whose paragraphs `\r` parts, protected against changes or not.
fn document(text: &str, is_protected: bool) -> DocumentEditor {
    let inner = text.replace('\r', "</w:t></w:r></w:p><w:p><w:r><w:t>");
    let mut package = docx(&format!("<w:p><w:r><w:t>{inner}</w:t></w:r></w:p>"));
    if is_protected {
        let protection = r#"<w:documentProtection w:edit="readOnly" w:enforcement="1"/>"#;
        package = package.word_part("s", "settings", "settings.xml", "settings", protection);
    }
    DocumentEditor::from_docx_bytes(&package.zip().unwrap()).unwrap()
}

/// The text of `document`, and `b` for each of its units that is bold and `-` for each other.
fn content(document: &mut DocumentEditor) -> (String, String) {
    let end = document.text_units().unwrap();
    let whole = document.track_range(Utf16Range { start: 0, end }).unwrap();
    let text = String::from_utf16(&document.range_text(whole).unwrap()).unwrap();
    document.release_range(whole);
    let bold = (0..end).map(|start| {
        let bounds = Utf16Range {
            start,
            end: start + 1,
        };
        let unit = document.track_range(bounds).unwrap();
        let bold = document.range_bold(unit).unwrap();
        document.release_range(unit);
        if bold == TriState::On { 'b' } else { '-' }
    });
    let bold = bold.collect();
    (text, bold)
}
