//! Documents that the edit session builds, which the interaction and the visual tests share.

use f_office_editor::contract::{EditorCommand, EditorSession};

/// A document that `commands` of the edit session build from a blank one, in order.
pub fn built(commands: &[EditorCommand]) -> Vec<u8> {
    let mut session = EditorSession::blank().expect("a blank document");
    for command in commands {
        session
            .dispatch(command.clone())
            .unwrap_or_else(|refusal| panic!("the session runs {command:?}: {refusal}"));
    }
    session.to_docx_bytes().expect("a DOCX file")
}

/// The text of `text` as a command that types it.
pub fn typed(text: &str) -> EditorCommand {
    EditorCommand::InsertText(text.to_owned())
}
