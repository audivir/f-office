//! The pictures that come into the pages: the file that Insert > Image picks, the picture of a
//! clipboard that holds no text of its own, which a paste inserts as Word does, and a picture
//! file dropped on the pages, which goes where it is dropped: the caret moves to the place of
//! the text nearest to the drop's point, and the picture goes in there.

use std::path::Path;

use gpui::{Context, ExternalPaths, Pixels, Point, Window};

use crate::clipboard::{self, PasteKind};
use crate::contract::{EditRefusal, EditorCommand, Fragment};
use crate::pictures::is_picture_path;
use crate::view::EditorView;
use crate::viewport::paint::viewport_point;

impl EditorView {
    /// Inserts the picture of the image file `bytes`, named `filename`, at the session's
    /// selection, as Insert > Image does; a refusal of the session, such as for a file of
    /// another format, shows as the view's refusal.
    pub fn insert_picture(
        &mut self,
        bytes: Vec<u8>,
        filename: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .dispatch(EditorCommand::InsertImage { bytes, filename }, cx)
            .is_ok()
        {
            window.notify_text_input_changed(&self.focus_handle);
        }
    }

    /// Inserts the picture of the file at `path`, named by its file name; a file that does not
    /// read shows as the view's refusal.
    pub fn insert_picture_path(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filename = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        match std::fs::read(path) {
            Ok(bytes) => self.insert_picture(bytes, filename, window, cx),
            Err(error) => {
                let name = path.display().to_string();
                self.picture_unread(&name, &error.to_string(), cx);
            }
        }
    }

    /// Shows that the picture file `name` did not read, for the reason `reason`.
    fn picture_unread(&mut self, name: &str, reason: &str, cx: &mut Context<Self>) {
        let message = format!("the picture file {name} does not read: {reason}");
        self.refuse(EditRefusal::InvalidArgument(message), cx);
    }

    /// Pastes what the clipboard holds, its formats `payload` and the file of its picture
    /// `picture`, the paste `kind`'s way: the picture when [`clipboard::pastes_picture`] says
    /// so, else the formats.
    pub fn paste_clipboard(
        &mut self,
        payload: Fragment,
        picture: Option<Vec<u8>>,
        kind: PasteKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match picture.filter(|_| clipboard::pastes_picture(&payload, kind)) {
            Some(bytes) => self.insert_picture(bytes, None, window, cx),
            None => self.paste_payload(payload, kind, window, cx),
        }
    }

    /// Puts the caret where a picture dropped at the window point `position` goes: the place of
    /// the text nearest to it, as Word's caret follows a dragged file. False when the point lies
    /// outside the pages' canvas, where a drop inserts nothing.
    fn caret_to_drop(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let bounds = self.canvas_bounds();
        if !bounds.contains(&position) {
            return false;
        }
        self.begin_input();
        window.focus(&self.focus_handle, cx);
        self.commit_composition(window, cx);
        self.place_caret_at(viewport_point(bounds.origin, position), window);
        self.caret_visible = true;
        true
    }

    /// Inserts the first picture file of the files that the platform drops on the pages, at the
    /// drop's point; files of other kinds are left alone. The browser's drops come through
    /// [`EditorView::drop_from_browser`], since GPUI's web platform gives a drop no paths.
    pub(crate) fn on_drop_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = paths.paths().iter().find(|path| is_picture_path(path)) else {
            return;
        };
        if self.caret_to_drop(window.mouse_position(), window, cx) {
            self.insert_picture_path(path, window, cx);
        }
    }
}

#[cfg(target_family = "wasm")]
impl EditorView {
    /// Inserts the picture of the browser's file `file`, named `filename`, once the browser has
    /// read it; a file that does not read shows as the view's refusal.
    pub(crate) fn insert_picture_file(
        &mut self,
        file: web_sys::File,
        filename: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let bytes = clipboard::web::blob_bytes(&file).await;
            this.update_in(cx, |view, window, cx| match bytes {
                Some(bytes) => view.insert_picture(bytes, filename, window, cx),
                None => view.picture_unread(&file.name(), "the browser cannot read it", cx),
            })
            .ok();
        })
        .detach();
    }

    /// Takes the browser's paste event, of the clipboard's formats `payload` and its picture
    /// file `picture`, while the view has the focus: the picture when
    /// [`clipboard::pastes_picture`] says so, else the formats. False when the view does not
    /// have the focus or pastes nothing, so that the paste goes on to the page.
    pub(crate) fn paste_from_browser(
        &mut self,
        payload: Fragment,
        picture: Option<web_sys::File>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.focus_handle.is_focused(window) {
            return false;
        }
        let kind = self.take_paste_kind();
        match picture.filter(|_| clipboard::pastes_picture(&payload, kind)) {
            Some(file) => self.insert_picture_file(file, None, window, cx),
            None if clipboard::is_empty(&payload) => return false,
            None => self.paste_payload(payload, kind, window, cx),
        }
        true
    }

    /// Takes the browser's drop of the picture file `file` at the window point `position`: the
    /// caret goes to the drop's point and the picture in there. False for a drop outside the
    /// pages' canvas.
    pub(crate) fn drop_from_browser(
        &mut self,
        position: Point<Pixels>,
        file: web_sys::File,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.caret_to_drop(position, window, cx) {
            return false;
        }
        let filename = Some(file.name());
        self.insert_picture_file(file, filename, window, cx);
        true
    }

    /// Listens to the browser's drops of picture files on the canvas while the view lives.
    pub(crate) fn listen_for_drops(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drop_listener.is_some() {
            return;
        }
        let mut async_window = window.to_async(cx);
        let view = cx.entity().downgrade();
        self.drop_listener = clipboard::web::DropListener::new(move |position, file| {
            async_window
                .update(|window, cx| {
                    view.update(cx, |view, cx| {
                        view.drop_from_browser(position, file, window, cx)
                    })
                    .unwrap_or(false)
                })
                .unwrap_or(false)
        });
    }
}
