//! The benchmark hooks of the live room, only in a build with the feature `bench`: another copy
//! of the room's shared document in the same module, whose keystrokes give the updates that the
//! controlled browser runs hand to the editor's document through [`super::collab_apply_update`],
//! as the room hands over another person's edits. [`bench_room_state`] makes the room's shared
//! document of the editor's document, [`bench_room_writer`] opens the other copy, and
//! [`bench_room_keystroke`] types in it and gives the update.

use std::cell::RefCell;

use f_office_docs_collab::CollabDoc;
use js_sys::Uint8Array;
use wasm_bindgen::prelude::*;

use super::{PAGE_FONTS, after_current_event, with_application};
use crate::contract::{EditRange, EditorCommand};
use crate::doc::DocSession;
use crate::host::web::hosted_docx;

/// The other copy of the room's shared document, and the text after which it types.
struct Writer {
    doc: DocSession,
    marker: String,
}

thread_local! {
    /// The other copy that [`bench_room_writer`] opened.
    static WRITER: RefCell<Option<Writer>> = const { RefCell::new(None) };
}

/// The shared document of a room that starts from the editor's document as it is now, as the
/// room hands it to a copy that joins.
///
/// # Errors
///
/// The editor has not started, or its document cannot be written or is no shared document.
#[wasm_bindgen]
pub async fn bench_room_state() -> Result<Uint8Array, JsValue> {
    after_current_event().await?;
    let docx = with_application(hosted_docx)?;
    let state = CollabDoc::from_docx(&docx)
        .and_then(|doc| doc.export_snapshot())
        .map_err(|err| JsValue::from_str(&format!("the room's document: {err}")))?;
    Ok(Uint8Array::from(state.as_slice()))
}

/// Opens the other copy of the room's shared document `state`, laid out whole, which types after
/// the first `marker` of its body text, or at the start of its body when the text holds none.
///
/// # Errors
///
/// The editor has not started, or `state` is no shared document whose file the editor can lay
/// out.
#[wasm_bindgen]
pub async fn bench_room_writer(state: Vec<u8>, marker: String) -> Result<(), JsValue> {
    after_current_event().await?;
    let (fonts, face_count) = PAGE_FONTS
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    let doc = DocSession::open_room(fonts, face_count, &state, None)
        .map_err(|err| JsValue::from_str(&format!("{err:#}")))?;
    WRITER.with(|slot| *slot.borrow_mut() = Some(Writer { doc, marker }));
    Ok(())
}

/// Types `text` in the other copy after its marker, and gives the update of the keystroke.
///
/// # Errors
///
/// No other copy is open, its body has no place there, it refuses the text, or it writes no
/// update.
#[wasm_bindgen]
pub fn bench_room_keystroke(text: String) -> Result<Uint8Array, JsValue> {
    WRITER.with(|slot| {
        let mut slot = slot.borrow_mut();
        let writer = slot
            .as_mut()
            .ok_or_else(|| JsValue::from_str("no other copy is open"))?;
        let flat = writer.doc.flat_text();
        let at = flat
            .get(0..flat.len())
            .and_then(|body| {
                body.find(&writer.marker)
                    .map(|start| start + writer.marker.len())
            })
            .unwrap_or(0);
        let position = writer
            .doc
            .flat_offset_to_edit_position(at)
            .ok_or_else(|| JsValue::from_str("the other copy's body has no place to type"))?;
        writer
            .doc
            .dispatch(EditorCommand::ReplaceRange {
                range: EditRange::caret(position),
                text,
            })
            .map_err(|err| JsValue::from_str(&format!("the other copy refuses the text: {err}")))?;
        let update = writer
            .doc
            .take_room_update()
            .map_err(|err| JsValue::from_str(&format!("{err:#}")))?
            .ok_or_else(|| JsValue::from_str("the other copy made no operation"))?;
        Ok(Uint8Array::from(update.as_slice()))
    })
}
