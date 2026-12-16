//! The clipboard router's browser side: the copy writes its formats in the browser's own copy
//! event, and the browser's paste event and its asynchronous clipboard give a paste the formats
//! of the clipboard and its picture. A drop of a picture file on GPUI's canvas brings its file in
//! the same kind of transfer, which GPUI's web platform does not deliver.
//!
//! The browser's copy and paste events reach every format by its type, the internal fragment's
//! own type too, with no permission prompt; GPUI's web clipboard writes and reads plain text
//! only.

use std::cell::Cell;
use std::future::Future;
use std::rc::Rc;

use gpui::{Pixels, Point, point, px};
use js_sys::{Array, Promise, Reflect, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, ClipboardEvent, ClipboardItem, DataTransfer, Document, DragEvent, EventTarget, File,
    HtmlCanvasElement, HtmlDocument,
};

use super::{HTML_TYPE, TEXT_TYPE, is_empty, payload_of_types, typed_formats};
use crate::contract::Fragment;
use crate::pictures::is_picture_type;

/// The page's document.
fn document() -> Option<Document> {
    web_sys::window()?.document()
}

/// Writes the formats of a copy in a copy event that the browser runs at once, from the key or
/// the click that asked for the copy; false when the browser runs none or takes not even the
/// plain text.
pub(crate) fn write(payload: &Fragment) -> bool {
    let Some(document) = document() else {
        return false;
    };
    let formats: Vec<(&'static str, String)> = typed_formats(payload)
        .into_iter()
        .map(|(kind, text)| (kind, text.to_owned()))
        .collect();
    let written = Rc::new(Cell::new(false));
    let wrote = Rc::clone(&written);
    let on_copy = Closure::<dyn FnMut(ClipboardEvent)>::new(move |event: ClipboardEvent| {
        let Some(data) = event.clipboard_data() else {
            return;
        };
        let mut text_written = false;
        for (kind, text) in &formats {
            let set = data.set_data(kind, text).is_ok();
            text_written |= set && *kind == TEXT_TYPE;
        }
        if text_written {
            event.prevent_default();
            wrote.set(true);
        }
    });
    let target: &EventTarget = document.as_ref();
    let listener = on_copy.as_ref().unchecked_ref();
    if target
        .add_event_listener_with_callback_and_bool("copy", listener, true)
        .is_err()
    {
        return false;
    }
    let ran = document
        .dyn_ref::<HtmlDocument>()
        .and_then(|document| document.exec_command("copy").ok())
        .unwrap_or(false);
    // The removal of a listener that was added with the same callback and phase cannot fail.
    let _ = target.remove_event_listener_with_callback_and_bool("copy", listener, true);
    ran && written.get()
}

/// The listener of the browser's paste events while the editor lives, which takes a paste with
/// a format of the clipboard or a picture file when `on_paste` takes it; it stops listening when
/// dropped.
pub(crate) struct PasteListener {
    document: Document,
    on_paste: Closure<dyn FnMut(ClipboardEvent)>,
}

impl PasteListener {
    /// Listens to the paste events of the page before they reach the page's elements, and gives
    /// `on_paste` the clipboard's formats and its first picture file; when it takes them, the
    /// event ends there, and the browser pastes nothing of its own.
    pub(crate) fn new(
        mut on_paste: impl FnMut(Fragment, Option<File>) -> bool + 'static,
    ) -> Option<Self> {
        let document = document()?;
        let on_paste = Closure::<dyn FnMut(ClipboardEvent)>::new(move |event: ClipboardEvent| {
            let Some(data) = event.clipboard_data() else {
                return;
            };
            let payload = payload_of_types(|kind| data.get_data(kind).ok());
            let picture = first_picture(&data);
            if (!is_empty(&payload) || picture.is_some()) && on_paste(payload, picture) {
                event.prevent_default();
                event.stop_propagation();
            }
        });
        let target: &EventTarget = document.as_ref();
        target
            .add_event_listener_with_callback_and_bool(
                "paste",
                on_paste.as_ref().unchecked_ref(),
                true,
            )
            .ok()?;
        Some(Self { document, on_paste })
    }
}

impl Drop for PasteListener {
    fn drop(&mut self) {
        let target: &EventTarget = self.document.as_ref();
        let _ = target.remove_event_listener_with_callback_and_bool(
            "paste",
            self.on_paste.as_ref().unchecked_ref(),
            true,
        );
    }
}

/// Starts a read of the browser's asynchronous clipboard, which a paste from a menu needs, at
/// once, so that the click that asked for it allows it; none where the page has no clipboard,
/// as outside a secure context. The read gives the HTML, the plain text and the file of the first
/// picture: the browser's asynchronous clipboard does not give the internal fragment's own type.
pub(crate) fn read() -> Option<impl Future<Output = Option<(Fragment, Option<Vec<u8>>)>>> {
    let navigator = web_sys::window()?.navigator();
    let clipboard = Reflect::get(navigator.as_ref(), &"clipboard".into()).ok()?;
    if clipboard.is_undefined() || clipboard.is_null() {
        return None;
    }
    let read = navigator.clipboard().read();
    Some(async move {
        let items = JsFuture::from(read).await.ok()?;
        let mut found = Found::default();
        for item in Array::from(&items).iter() {
            found.read(&item.unchecked_into()).await;
        }
        found.into_clipboard()
    })
}

/// The first format of each type that a read of the asynchronous clipboard found.
#[derive(Default)]
struct Found {
    html: Option<String>,
    text: Option<String>,
    picture: Option<Vec<u8>>,
}

impl Found {
    /// Reads the formats of the clipboard item `item` whose type it has not found yet.
    async fn read(&mut self, item: &ClipboardItem) {
        let types: Vec<String> = item.types().iter().filter_map(|t| t.as_string()).collect();
        for kind in types {
            match kind.as_str() {
                HTML_TYPE if self.html.is_none() => self.html = read_type(item, &kind).await,
                TEXT_TYPE if self.text.is_none() => self.text = read_type(item, &kind).await,
                other if self.picture.is_none() && is_picture_type(other) => {
                    self.picture = read_blob(item, other).await;
                }
                _ => {}
            }
        }
    }

    /// The formats and the picture found, none when the clipboard held neither.
    fn into_clipboard(self) -> Option<(Fragment, Option<Vec<u8>>)> {
        let Self {
            html,
            text,
            picture,
        } = self;
        let payload = payload_of_types(|kind| match kind {
            HTML_TYPE => html.clone(),
            TEXT_TYPE => text.clone(),
            _ => None,
        });
        (!is_empty(&payload) || picture.is_some()).then_some((payload, picture))
    }
}

/// The text of the format of type `kind` of a clipboard item of the browser.
async fn read_type(item: &ClipboardItem, kind: &str) -> Option<String> {
    let blob: Blob = JsFuture::from(item.get_type(kind))
        .await
        .ok()?
        .unchecked_into();
    let text: Promise = blob.text();
    JsFuture::from(text).await.ok()?.as_string()
}

/// The bytes of the format of type `kind` of a clipboard item of the browser.
async fn read_blob(item: &ClipboardItem, kind: &str) -> Option<Vec<u8>> {
    let blob: Blob = JsFuture::from(item.get_type(kind))
        .await
        .ok()?
        .unchecked_into();
    blob_bytes(&blob).await
}

/// The bytes of the browser's blob `blob`, such as a file that a picker, a paste or a drop gave;
/// none when the browser cannot read it.
pub(crate) async fn blob_bytes(blob: &Blob) -> Option<Vec<u8>> {
    let buffer = JsFuture::from(blob.array_buffer()).await.ok()?;
    Some(Uint8Array::new(&buffer).to_vec())
}

/// The first picture file that the browser's transfer `data` holds, of a type that the editor
/// inserts ([`is_picture_type`]).
fn first_picture(data: &DataTransfer) -> Option<File> {
    let files = data.files()?;
    (0..files.length())
        .filter_map(|index| files.item(index))
        .find(|file| is_picture_type(&file.type_()))
}

/// The listener of the browser's drop events while the editor lives, which takes a drop of a
/// picture file on GPUI's canvas when `on_drop` takes it, with the drop's point in the canvas's
/// CSS pixels, as GPUI's web platform places its pointer; it stops listening when dropped. A drop
/// elsewhere, or of other files, goes on to the page, which can open a document from it.
pub(crate) struct DropListener {
    document: Document,
    on_drop: Closure<dyn FnMut(DragEvent)>,
}

impl DropListener {
    /// Listens to the drop events of the page before they reach the page's elements; when
    /// `on_drop` takes a picture file, the event ends there.
    pub(crate) fn new(
        mut on_drop: impl FnMut(Point<Pixels>, File) -> bool + 'static,
    ) -> Option<Self> {
        let document = document()?;
        let on_drop = Closure::<dyn FnMut(DragEvent)>::new(move |event: DragEvent| {
            let on_canvas = event
                .target()
                .is_some_and(|target| target.is_instance_of::<HtmlCanvasElement>());
            let picture = event.data_transfer().as_ref().and_then(first_picture);
            let (Some(file), true) = (picture, on_canvas) else {
                return;
            };
            let at = point(px(event.offset_x() as f32), px(event.offset_y() as f32));
            if on_drop(at, file) {
                event.prevent_default();
                event.stop_propagation();
            }
        });
        let target: &EventTarget = document.as_ref();
        target
            .add_event_listener_with_callback_and_bool(
                "drop",
                on_drop.as_ref().unchecked_ref(),
                true,
            )
            .ok()?;
        Some(Self { document, on_drop })
    }
}

impl Drop for DropListener {
    fn drop(&mut self) {
        let target: &EventTarget = self.document.as_ref();
        let _ = target.remove_event_listener_with_callback_and_bool(
            "drop",
            self.on_drop.as_ref().unchecked_ref(),
            true,
        );
    }
}
