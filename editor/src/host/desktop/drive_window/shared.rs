//! The shared document of a Drive window's live room ([`crate::host::desktop::live_room`]): the
//! window's document joins the room's shared document, so that the desktop app and the web app's
//! tabs edit the same Word file at the same time.
//!
//! After each hello the window asks the room for what its copy of the shared document lacks. The
//! first answer makes the room's shared document of the epoch the window's document, and after a
//! break of the connection the answer holds only what the copy lacked. The window takes its own
//! operations at once after a quiet moment and then at most once every [`TAKE_INTERVAL`], sends
//! each take as one update, and keeps the update until the room says that it stored it: an update
//! made while the connection is away waits for the next connection, and the window sends every
//! kept update again after each answer to its ask. The other copies' updates reach the document
//! as the room sends them on. The room's checkpoints save the shared document as the file's next
//! version, so the window saves no whole file while its document holds the shared document, and
//! the save indicator says that everything is saved once the room stored each of the window's
//! updates.
//!
//! A window joins only with nothing unsaved: edits made before the join, and a save of a whole
//! file that runs, go to Drive as a whole file first, and the window asks again after that save.
//! A whole file that replaces the document ends the room's epoch. A window with nothing unsaved
//! then joins the new epoch at once, and a window whose updates the room had not stored keeps its
//! edits and shows the conflict of a newer change, as a newer version does under unsaved edits:
//! the person reloads the latest version or saves the edits as a copy. A room that keeps no
//! shared document leaves the window on its saves of whole files.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use f_office_docs_collab::CollabDoc;
use gpui::{App, Context, Entity};

use super::{AfterSave, SaveEnd, SaveState, carry_out_save_end};
use crate::doc::DocSession;
use crate::export::{DocumentRevision, ExportTracker};
use crate::host::desktop::DesktopHost;
use crate::host::desktop::live_room::{RoomMessage, sync_message, update_message};
use crate::host::{HostedView, log_error};
use crate::i18n::MessageKey;
use crate::latency::now_ms;
use crate::view::EditorView;

/// The least time between two takes of the window's operations.
pub(super) const TAKE_INTERVAL: Duration = Duration::from_millis(50);

/// The window's copy of its room's shared document.
pub(in crate::host::desktop) struct SharedCopy {
    /// The epoch of the shared document that the window's document holds: the file revision from
    /// which it began. None before the join, after an epoch ended, and in a room that keeps no
    /// shared document.
    pub(super) epoch: Option<u64>,
    /// Whether an ask for what the copy lacks waits for its answer.
    pub(super) asking: bool,
    /// Whether the room keeps no shared document.
    off: bool,
    /// The window's updates that the room has not stored, oldest first, with their IDs.
    unsaved: Vec<(String, Vec<u8>)>,
    /// Whether a take of the window's operations waits for its time.
    take_waits: bool,
    /// When the window last took its operations.
    taken_at: Option<Instant>,
    /// The random part of the IDs of the window's updates.
    nonce: u32,
    /// The number of updates that the window made.
    made: u64,
}

impl SharedCopy {
    /// The copy of a window that holds no shared document yet.
    pub(super) fn new() -> Self {
        let mut nonce = [0_u8; 4];
        if let Err(error) = getrandom::fill(&mut nonce) {
            // The time and the count still tell the window's updates apart.
            log_error(&format!(
                "no random bytes for the room's update IDs: {error}"
            ));
        }
        Self {
            epoch: None,
            asking: false,
            off: false,
            unsaved: Vec::new(),
            take_waits: false,
            taken_at: None,
            nonce: u32::from_be_bytes(nonce),
            made: 0,
        }
    }

    /// A new ID of an update, unique across windows and sessions, which sorts by time.
    fn next_id(&mut self) -> String {
        self.made += 1;
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        format!("{millis:012x}-{:08x}-{:x}", self.nonce, self.made)
    }
}

impl DesktopHost {
    /// The window's copy of its room's shared document.
    fn shared_mut(&mut self) -> Option<&mut SharedCopy> {
        Some(&mut self.live_room_mut()?.shared)
    }

    /// Whether the window's document follows its room's shared document.
    pub(in crate::host::desktop) fn follows_room(&self) -> bool {
        self.drive
            .as_ref()
            .and_then(|binding| binding.room.as_ref())
            .is_some_and(|room| room.shared.epoch.is_some())
    }

    /// Whether the window holds edits that are not on Drive, or a save of a whole file runs.
    fn holds_unsaved(&self) -> bool {
        self.saves.is_dirty() || self.saves.saving().is_some() || self.uploading_to_drive
    }

    /// Asks the room for what the window's copy of the shared document lacks, when the room
    /// greeted the connection, keeps a shared document and no ask waits. A window that holds no
    /// shared document yet asks only with nothing unsaved and no conflict open, since the join
    /// replaces its document.
    pub(in crate::host::desktop) fn ask_room(&mut self, view: &Entity<EditorView>, cx: &App) {
        let unsaved = self.holds_unsaved();
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        let conflict = binding.state == SaveState::Conflict;
        let Some(room) = binding.room.as_mut() else {
            return;
        };
        if !room.greeted || room.shared.off || room.shared.asking {
            return;
        }
        let vector = match room.shared.epoch {
            Some(_) => view.read(cx).doc().room_state_vector(),
            None if unsaved || conflict => return,
            None => CollabDoc::empty_state_vector(),
        };
        room.shared.asking = true;
        room.link.send(sync_message(room.shared.epoch, &vector));
    }

    /// Hears an edit of the window's document while it follows the room's shared document: the
    /// person's operations go to the room as an update soon, and a change that only other copies
    /// made leaves nothing unsaved.
    pub(in crate::host::desktop) fn shared_edited(
        &mut self,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if view.read(cx).doc().room_update_waits() {
            self.take_later(cx);
        } else {
            self.room_settled(view, cx);
        }
    }

    /// Takes the window's operations at once after a quiet moment, and else [`TAKE_INTERVAL`]
    /// after the last take.
    fn take_later(&mut self, cx: &mut Context<HostedView<Self>>) {
        let now = cx.background_executor().now();
        let Some(shared) = self.shared_mut() else {
            return;
        };
        if shared.take_waits {
            return;
        }
        shared.take_waits = true;
        let wait = shared.taken_at.map_or(Duration::ZERO, |at| {
            (at + TAKE_INTERVAL).saturating_duration_since(now)
        });
        cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let _ = this.update(cx, |hosted, cx| {
                let view = hosted.view().clone();
                hosted.host_mut().take_now(&view, cx);
            });
        })
        .detach();
    }

    /// Takes the window's operations now and sends them to the room as one update, which the
    /// window keeps until the room stored it. Says whether updates of the window wait for the
    /// room on a connection that the room greeted.
    pub(in crate::host::desktop) fn take_now(
        &mut self,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        let now = cx.background_executor().now();
        let Some(shared) = self.shared_mut() else {
            return false;
        };
        shared.take_waits = false;
        shared.taken_at = Some(now);
        let Some(epoch) = shared.epoch else {
            return false;
        };
        match view.update(cx, |view, _| view.take_room_update()) {
            Ok(Some(update)) if !update.is_empty() => {
                if let Some(room) = self.live_room_mut() {
                    let id = room.shared.next_id();
                    if room.greeted && !room.shared.asking {
                        room.link.send(update_message(epoch, &id, &update));
                    }
                    room.shared.unsaved.push((id, update));
                }
                cx.notify();
            }
            Ok(_) => self.room_settled(view, cx),
            Err(error) => {
                log_error(&format!("the room's update was not written: {error:#}"));
                self.leave_epoch(view, cx);
                return false;
            }
        }
        self.live_room_mut()
            .is_some_and(|room| room.greeted && !room.shared.unsaved.is_empty())
    }

    /// Marks the window's document saved once the room stored each of its updates and no
    /// operation waits to be taken, and carries out what waited for that, such as a close.
    fn room_settled(&mut self, view: &Entity<EditorView>, cx: &mut Context<HostedView<Self>>) {
        let doc = view.read(cx).doc();
        let (waits, revision, version) = (
            doc.room_update_waits(),
            DocumentRevision::of(doc.session()),
            doc.source().version(),
        );
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        let Some(room) = binding.room.as_ref() else {
            return;
        };
        let shared = &room.shared;
        if shared.epoch.is_none() || waits || shared.take_waits || !shared.unsaved.is_empty() {
            return;
        }
        let end = match std::mem::take(&mut binding.after_save) {
            AfterSave::Stay => SaveEnd::Nothing,
            AfterSave::Close => SaveEnd::Close,
            AfterSave::Quit(rest) => SaveEnd::ContinueQuit(rest),
        };
        self.saves = ExportTracker::opened_version(revision, version);
        cx.notify();
        self.room_moved(view, cx);
        if !matches!(end, SaveEnd::Nothing) {
            let this = cx.weak_entity();
            cx.defer(move |cx| carry_out_save_end(&this, end, cx));
        }
    }

    /// Leaves the epoch of the shared document that the window's document holds, after the
    /// room's epoch ended or the copy stopped following it. A window with nothing unsaved asks
    /// for the room's epoch of now, which its document joins, and one whose updates the room had
    /// not stored keeps its edits and shows the conflict of a newer change, which also ends a
    /// close or a quit that waited for the room to store them.
    fn leave_epoch(&mut self, view: &Entity<EditorView>, cx: &mut Context<HostedView<Self>>) {
        let waits = view.read(cx).doc().room_update_waits();
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        let Some(room) = binding.room.as_mut() else {
            return;
        };
        let shared = &mut room.shared;
        let left = shared.epoch.take().is_some();
        let unstored = waits || shared.take_waits || !shared.unsaved.is_empty();
        shared.asking = false;
        shared.unsaved.clear();
        if left && unstored {
            binding.stop(
                SaveState::Conflict,
                MessageKey::EditorDriveNotSavedConflict,
                cx,
            );
            self.cancel_autosave_timer();
            self.end_drive_wait(cx);
            cx.notify();
            return;
        }
        self.ask_room(view, cx);
    }

    /// Takes the room's update `update` of another copy, when it belongs to the epoch that the
    /// window's document holds.
    fn take_other_update(
        &mut self,
        epoch: u64,
        update: &[u8],
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if self
            .shared_mut()
            .is_none_or(|shared| shared.epoch != Some(epoch))
        {
            return;
        }
        if let Err(error) = view.update(cx, |view, cx| view.apply_room_update(update, cx)) {
            log_error(&format!("the room's update was not taken: {error:#}"));
            self.leave_epoch(view, cx);
        }
    }

    /// Hears that the room stored the window's updates `ids`.
    fn room_saved(
        &mut self,
        ids: &[String],
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let Some(shared) = self.shared_mut() else {
            return;
        };
        shared.unsaved.retain(|(id, _)| !ids.contains(id));
        self.room_settled(view, cx);
        cx.notify();
    }

    /// Hears that a checkpoint saved the shared document of the epoch `epoch` as the file's
    /// revision `file_revision`.
    fn room_checkpoint(&mut self, epoch: u64, file_revision: u64) {
        if self
            .shared_mut()
            .is_none_or(|shared| shared.epoch != Some(epoch))
        {
            return;
        }
        if let Some(binding) = self.drive.as_mut() {
            binding.file.revision = binding.file.revision.max(file_revision);
        }
    }

    /// Hears that a whole file replaced the document, so that the room's new epoch begins from
    /// the file's revision `epoch`.
    fn epoch_reset(
        &mut self,
        epoch: u64,
        file_revision: u64,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        binding.file.revision = binding.file.revision.max(file_revision);
        if self
            .shared_mut()
            .is_some_and(|shared| shared.epoch == Some(epoch))
        {
            return;
        }
        self.leave_epoch(view, cx);
    }

    /// Hears that the room keeps no shared document: the window saves whole files, and edits
    /// that the room did not store go to Drive as a whole file.
    fn no_shared_document(
        &mut self,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let Some(shared) = self.shared_mut() else {
            return;
        };
        shared.off = true;
        shared.asking = false;
        shared.epoch = None;
        shared.unsaved.clear();
        if self.saves.is_dirty() {
            self.drive_edited(view, cx);
        }
    }
}

/// Takes the room's message `message` of the shared document into the Drive window `hosted`.
pub(super) fn shared_heard(
    hosted: &mut HostedView<DesktopHost>,
    message: RoomMessage,
    cx: &mut Context<HostedView<DesktopHost>>,
) {
    let view = hosted.view().clone();
    let host = hosted.host_mut();
    match message {
        RoomMessage::Synced {
            epoch,
            file_revision,
            update,
        } => synced(hosted, epoch, file_revision, &update, cx),
        RoomMessage::Update { epoch, update } => host.take_other_update(epoch, &update, &view, cx),
        RoomMessage::Saved(ids) => host.room_saved(&ids, &view, cx),
        RoomMessage::Checkpoint {
            epoch,
            file_revision,
        } => host.room_checkpoint(epoch, file_revision),
        RoomMessage::EpochReset {
            epoch,
            file_revision,
        } => host.epoch_reset(epoch, file_revision, &view, cx),
        RoomMessage::NoSharedDocument => host.no_shared_document(&view, cx),
        _ => {}
    }
}

/// What a window does with the room's answer to its ask.
enum Answer {
    /// It joins the room's epoch: the answer holds the whole shared document.
    Join,
    /// It takes the operations that its copy lacked.
    Catch,
    /// It drops the answer: it holds unsaved edits or a conflict, or the answer is of another
    /// epoch than the one it holds.
    Drop,
}

/// Takes the room's answer to the window's ask: what its copy of the shared document of the
/// epoch `epoch` lacked, `update`, while the file is at its revision `file_revision`. The window
/// sends its kept updates again after it.
fn synced(
    hosted: &mut HostedView<DesktopHost>,
    epoch: u64,
    file_revision: u64,
    update: &[u8],
    cx: &mut Context<HostedView<DesktopHost>>,
) {
    let view = hosted.view().clone();
    let host = hosted.host_mut();
    let unsaved = host.holds_unsaved();
    let conflict = host
        .drive
        .as_ref()
        .is_some_and(|binding| binding.state == SaveState::Conflict);
    let Some(shared) = host.shared_mut() else {
        return;
    };
    shared.asking = false;
    let answer = match shared.epoch {
        None if unsaved || conflict => Answer::Drop,
        None => Answer::Join,
        Some(held) if held == epoch => Answer::Catch,
        Some(_) => Answer::Drop,
    };
    match answer {
        Answer::Drop => return,
        Answer::Join => {
            if !join_epoch(hosted, update, cx) {
                if let Some(shared) = hosted.host_mut().shared_mut() {
                    shared.off = true;
                }
                return;
            }
        }
        Answer::Catch => {
            if let Err(error) = view.update(cx, |view, cx| view.apply_room_update(update, cx)) {
                log_error(&format!("the room's answer was not taken: {error:#}"));
                hosted.host_mut().leave_epoch(&view, cx);
                return;
            }
        }
    }
    let host = hosted.host_mut();
    if let Some(binding) = host.drive.as_mut() {
        binding.file.revision = binding.file.revision.max(file_revision);
    }
    if let Some(room) = host.live_room_mut() {
        room.shared.epoch = Some(epoch);
        if room.greeted {
            for (id, kept) in &room.shared.unsaved {
                room.link.send(update_message(epoch, id, kept));
            }
        }
    }
    host.room_settled(&view, cx);
    host.room_moved(&view, cx);
    cx.notify();
}

/// Makes the room's shared document of the update `state`, which holds all of it, the document
/// of the window `hosted`, with nothing unsaved; false, with the document left as it was, when
/// `state` does not open.
fn join_epoch(
    hosted: &mut HostedView<DesktopHost>,
    state: &[u8],
    cx: &mut Context<HostedView<DesktopHost>>,
) -> bool {
    let (fonts, face_count) = {
        let host = hosted.host();
        (host.fonts.clone(), host.face_count)
    };
    let opened_at = now_ms();
    match DocSession::open_room(fonts, face_count, state, Some(0)) {
        Ok(doc) => {
            hosted.replace_document(doc, opened_at, cx);
            true
        }
        Err(error) => {
            log_error(&format!(
                "the room's shared document did not open: {error:#}"
            ));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use f_office_docs_collab::CollabDoc;
    use f_office_fonts::FontDb;
    use gpui::{App, TestAppContext};
    use serde_json::{Value, json};

    use crate::chrome::ChromeTarget as _;
    use crate::contract::SyncStatus;
    use crate::doc::DocSession;
    use crate::host::desktop::auth::mock_site::{MockSite, USER_ID};
    use crate::host::desktop::auth::{DOCX_MIME, SessionToken};
    use crate::host::desktop::drive_window::room::tests::{GRACE, TEST_TIMES, settle};
    use crate::host::desktop::drive_window::tests::{
        PLAN, Win, docx, open_from_panel, pass, save_now, shown_text, signed_in_app, sync, text_in,
        text_of, type_in,
    };
    use crate::host::desktop::ipc::CloudHandle;
    use crate::host::desktop::live_room::room_address;
    use crate::host::desktop::websocket::{self, Message, WebSocket};
    use crate::host::desktop::{AUTOSAVE_DEBOUNCE, DesktopWindows, request_quit};
    use f_office_docs::editor::DocHost as _;

    /// A tab of the web app that edits the room's shared document as the site's tabs do: it
    /// asks for what its copy lacks after each hello, joins the epoch of the first answer, takes
    /// the other copies' updates and joins again after an epoch reset.
    struct SharedTab {
        socket: WebSocket,
        doc: Option<DocSession>,
        epoch: Option<u64>,
        made: u32,
    }

    impl SharedTab {
        fn join(site: &MockSite, token: &SessionToken, handle: &str) -> Self {
            let handle = CloudHandle::parse(handle).expect("a handle");
            let bearer = format!("Bearer {}", token.expose());
            let socket = websocket::connect(
                &room_address(&site.origin(), &handle),
                &[("Authorization", &bearer)],
                Duration::from_millis(5),
            )
            .expect("the tab joins");
            Self {
                socket,
                doc: None,
                epoch: None,
                made: 0,
            }
        }

        fn send(&mut self, message: &Value) {
            self.socket
                .send_text(&message.to_string())
                .expect("the tab sends");
        }

        /// Asks the room for what the tab's copy lacks.
        fn ask(&mut self) {
            let vector = self
                .doc
                .as_ref()
                .map_or_else(CollabDoc::empty_state_vector, DocSession::room_state_vector);
            let message = json!({
                "type": "sync_step_1",
                "schema_version": 1,
                "base_file_revision": self.epoch,
                "state_vector": STANDARD.encode(vector),
            });
            self.send(&message);
        }

        /// Reads what came.
        fn read(&mut self) {
            loop {
                match self.socket.read() {
                    Ok(Some(Message::Text(text))) => {
                        self.take(&serde_json::from_str(&text).expect("JSON"));
                    }
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => return,
                }
            }
        }

        fn take(&mut self, message: &Value) {
            let bytes = |name: &str| {
                STANDARD
                    .decode(message[name].as_str().expect("base64"))
                    .expect("bytes")
            };
            let epoch = message["base_file_revision"].as_u64();
            match message["type"].as_str() {
                Some("hello") => self.ask(),
                Some("sync_step_2") => match self.doc.as_mut() {
                    Some(doc) if self.epoch == epoch => {
                        doc.apply_room_update(&bytes("update"))
                            .expect("the tab takes the answer");
                    }
                    _ => {
                        let doc = DocSession::open_room(FontDb::new(), 0, &bytes("update"), None)
                            .expect("the tab joins the epoch");
                        self.doc = Some(doc);
                        self.epoch = epoch;
                    }
                },
                Some("update") if self.epoch.is_some() && self.epoch == epoch => {
                    if let Some(doc) = self.doc.as_mut() {
                        doc.apply_room_update(&bytes("update"))
                            .expect("the tab takes the update");
                    }
                }
                Some("epoch_reset") => {
                    self.doc = None;
                    self.epoch = None;
                    self.ask();
                }
                _ => {}
            }
        }

        /// Types `text` at the start of the tab's document and sends it as an update.
        fn type_text(&mut self, text: &str) {
            let doc = self.doc.as_mut().expect("the tab joined");
            doc.replace_byte_range(0..0, text).expect("the tab types");
            let update = doc
                .take_room_update()
                .expect("the tab's update")
                .expect("an update");
            self.made += 1;
            let message = json!({
                "type": "update",
                "schema_version": 1,
                "base_file_revision": self.epoch,
                "id": format!("tab-{}", self.made),
                "update": STANDARD.encode(update),
            });
            self.send(&message);
        }

        /// The text of the tab's document, once it joined.
        fn text(&self) -> Option<String> {
            let text = self.doc.as_ref()?.write_text().ok()?;
            Some(String::from_utf8_lossy(&text).into_owned())
        }
    }

    /// Whether the window's document follows its room's shared document.
    fn follows(cx: &App, win: &Win) -> bool {
        win.hosted.read(cx).host().follows_room()
    }

    /// Whether the window says that everything is saved.
    fn saved(cx: &App, win: &Win) -> bool {
        win.hosted.read(cx).host().sync_status() == SyncStatus::Saved
    }

    /// The text of the room's shared document of [`PLAN`].
    fn shared_text(site: &MockSite) -> String {
        text_of(&site.shared_document(PLAN).expect("the shared document"))
    }

    /// A signed-in app on `site`, whose rooms keep shared documents, with the Drive window of
    /// [`PLAN`] joined to its room's shared document, and Grace's session token.
    fn shared_room(cx: &mut TestAppContext, site: &MockSite) -> (Win, SessionToken) {
        site.keep_shared_documents();
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        let grace = site.add_room_person(GRACE, "Grace Hopper", "editor");
        signed_in_app(cx, site);
        cx.update(|cx| cx.set_global(TEST_TIMES));
        let win = open_from_panel(cx, PLAN);
        settle(cx, |cx| follows(cx, &win));
        (win, grace)
    }

    /// Breaks the window's connection and runs the app until the window heard of it, before it
    /// joins the room again.
    fn break_connection(cx: &mut TestAppContext, site: &MockSite, win: &Win) {
        site.break_room_connections(USER_ID);
        settle(cx, |cx| !win.hosted.read(cx).host().room_greeted());
    }

    /// Asks the app to quit, as the Quit menu does.
    fn quit(cx: &mut TestAppContext) {
        cx.update(request_quit);
        cx.run_until_parked();
    }

    /// Whether the app is quitting.
    fn quitting(cx: &TestAppContext) -> bool {
        cx.read(|cx| cx.global::<DesktopWindows>().quitting)
    }

    /// Whether the window is open.
    fn open(cx: &TestAppContext, win: &Win) -> bool {
        let id = win.window.window_id();
        cx.read(|cx| cx.windows().iter().any(|open| open.window_id() == id))
    }

    #[gpui::test]
    fn a_drive_window_and_a_web_tab_edit_one_shared_document(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let (win, grace) = shared_room(cx, &site);
        assert_eq!(sync(cx, &win), SyncStatus::Saved);
        let mut tab = SharedTab::join(&site, &grace, PLAN);
        settle(cx, |_| {
            tab.read();
            tab.text().is_some()
        });

        // The window's edit reaches the tab, and the tab's edit reaches the window.
        type_in(cx, &win, "Mine ");
        settle(cx, |_| {
            tab.read();
            tab.text().is_some_and(|text| text.contains("Mine "))
        });
        tab.type_text("Grace ");
        settle(cx, |cx| {
            text_in(cx, &win).contains("Grace ") && saved(cx, &win)
        });
        tab.read();
        let text = shown_text(cx, &win);
        assert!(
            text.contains("Mine ") && text.contains("First line"),
            "{text}"
        );
        assert_eq!(tab.text(), Some(text.clone()));
        assert_eq!(shared_text(&site), text);

        // The window saved no whole file: the room's checkpoint saves the shared document as the
        // file's next version, and the window goes on in the room without loading it again.
        assert!(!site.heads().iter().any(|head| head.starts_with("PUT ")));
        assert_eq!(site.file(PLAN).expect("the file").1, 0);
        site.checkpoint_room(PLAN);
        let (bytes, seq) = site.file(PLAN).expect("the file");
        assert_eq!((text_of(&bytes), seq), (text.clone(), 1));
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(10));
            pass(cx, Duration::from_millis(100));
        }
        assert!(cx.read(|cx| follows(cx, &win)));
        assert_eq!(sync(cx, &win), SyncStatus::Saved);
        assert_eq!(shown_text(cx, &win), text);
        type_in(cx, &win, "More ");
        settle(cx, |_| {
            tab.read();
            tab.text().is_some_and(|text| text.contains("More "))
        });
    }

    #[gpui::test]
    fn edits_made_while_the_connection_is_away_reach_the_room_after_the_join_again(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, grace) = shared_room(cx, &site);
        let mut tab = SharedTab::join(&site, &grace, PLAN);
        settle(cx, |_| {
            tab.read();
            tab.text().is_some()
        });

        // The network drops the window's connection, and both people type on: the window says
        // that its edits are only on this computer.
        break_connection(cx, &site, &win);
        type_in(cx, &win, "Away ");
        assert!(matches!(
            sync(cx, &win),
            SyncStatus::NotSaved { reason: Some(_) }
        ));
        tab.type_text("Grace ");

        // The window joins again, takes what its copy lacked, sends its kept edit, and both
        // copies end equal.
        settle(cx, |cx| {
            text_in(cx, &win).contains("Grace ") && saved(cx, &win)
        });
        settle(cx, |_| {
            tab.read();
            tab.text().is_some_and(|text| text.contains("Away "))
        });
        let text = shown_text(cx, &win);
        assert_eq!(tab.text(), Some(text.clone()));
        assert_eq!(shared_text(&site), text);
    }

    #[gpui::test]
    fn an_update_whose_saved_was_lost_goes_again_and_the_room_keeps_it_once(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, _) = shared_room(cx, &site);

        // The room stores the window's update and its `saved` is lost with the connection.
        site.hold_room_saves(true);
        type_in(cx, &win, "Mine ");
        settle(cx, |_| shared_text(&site).contains("Mine "));
        assert_eq!(sync(cx, &win), SyncStatus::Saving);
        break_connection(cx, &site, &win);
        site.hold_room_saves(false);

        // The window sends the update again after its join, and the room says at once that it
        // holds it.
        settle(cx, |cx| saved(cx, &win));
        let text = shared_text(&site);
        assert_eq!(text.matches("Mine ").count(), 1, "{text}");
        assert_eq!(shown_text(cx, &win), text);

        // A close waits for the room's `saved` of the last edit.
        site.hold_room_saves(true);
        type_in(cx, &win, "Last ");
        let hosted = win.hosted.clone();
        let closes = win
            .window
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| hosted.request_close(window, cx))
            })
            .expect("close");
        assert!(!closes, "the window waits for the room");
        settle(cx, |_| shared_text(&site).contains("Last "));
        let closed = win.window.window_id();
        assert!(cx.read(|cx| cx.windows().iter().any(|open| open.window_id() == closed)));
        site.hold_room_saves(false);
        settle(cx, |cx| {
            cx.windows().iter().all(|open| open.window_id() != closed)
        });
        assert!(!cx.has_pending_prompt());
    }

    #[gpui::test]
    fn a_quit_that_waits_for_the_room_stops_when_the_connection_breaks_or_the_epoch_ends(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, _) = shared_room(cx, &site);

        // The quit waits for the room's `saved` of the last edit, and the network drops the
        // connection: the quit stops, and the window keeps the edit.
        site.hold_room_saves(true);
        type_in(cx, &win, "Mine ");
        quit(cx);
        settle(cx, |_| shared_text(&site).contains("Mine "));
        assert!(quitting(cx), "the quit waits for the room");
        break_connection(cx, &site, &win);
        assert!(!quitting(cx));
        assert!(!cx.has_pending_prompt());

        // The window joins again and the room stores the edit, and nothing of the old quit goes
        // on.
        site.hold_room_saves(false);
        settle(cx, |cx| saved(cx, &win));
        assert!(!quitting(cx));
        assert!(open(cx, &win));

        // Again, and a whole file replaces the document before the room stores the edit: the
        // window shows the conflict, the quit stops, and the next quit asks the person.
        site.hold_room_saves(true);
        type_in(cx, &win, "More ");
        quit(cx);
        settle(cx, |_| shared_text(&site).contains("More "));
        assert!(quitting(cx), "the quit waits for the room");
        site.change_file(PLAN, &docx("Replaced"));
        settle(cx, |cx| !follows(cx, &win));
        assert!(!quitting(cx));
        quit(cx);
        assert!(cx.has_pending_prompt(), "the quit asks about the edits");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!quitting(cx));
        assert!(shown_text(cx, &win).contains("More "));
        site.hold_room_saves(false);
    }

    #[gpui::test]
    fn a_close_that_waits_for_the_room_ends_when_the_connection_breaks(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let (win, _) = shared_room(cx, &site);

        // The close waits for the room's `saved` of the last edit, and the network drops the
        // connection.
        site.hold_room_saves(true);
        type_in(cx, &win, "Last ");
        let hosted = win.hosted.clone();
        let closes = win
            .window
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| hosted.request_close(window, cx))
            })
            .expect("close");
        assert!(!closes, "the window waits for the room");
        settle(cx, |_| shared_text(&site).contains("Last "));
        break_connection(cx, &site, &win);

        // The window joins again and the room stores the edit: the window stays open, since the
        // person may have gone on in it.
        site.hold_room_saves(false);
        settle(cx, |cx| saved(cx, &win));
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(10));
            pass(cx, Duration::from_millis(100));
        }
        assert!(open(cx, &win));
        assert!(!cx.has_pending_prompt());
    }

    #[gpui::test]
    fn a_whole_file_that_replaces_the_document_begins_an_epoch_that_the_window_joins(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, grace) = shared_room(cx, &site);
        let mut tab = SharedTab::join(&site, &grace, PLAN);
        settle(cx, |_| {
            tab.read();
            tab.text().is_some()
        });

        site.change_file(PLAN, &docx("Replaced"));
        settle(cx, |cx| {
            text_in(cx, &win).starts_with("Replaced") && follows(cx, &win)
        });
        assert_eq!(sync(cx, &win), SyncStatus::Saved);
        settle(cx, |_| {
            tab.read();
            tab.text().is_some_and(|text| text.starts_with("Replaced"))
        });

        // The window's next edit goes to the new epoch.
        type_in(cx, &win, "Mine ");
        settle(cx, |cx| saved(cx, &win));
        assert!(shared_text(&site).starts_with("Mine Replaced"));
        settle(cx, |_| {
            tab.read();
            tab.text()
                .is_some_and(|text| text.starts_with("Mine Replaced"))
        });
    }

    #[gpui::test]
    fn a_whole_file_that_replaces_unstored_edits_is_a_conflict_that_keeps_them(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, _) = shared_room(cx, &site);

        // The window's edit waits for the connection while a whole file replaces the document.
        break_connection(cx, &site, &win);
        type_in(cx, &win, "Mine ");
        site.change_file(PLAN, &docx("Replaced"));

        // At its join the window hears that its epoch ended: it keeps its edit and shows the
        // conflict, and nothing of the new version is lost.
        settle(cx, |cx| {
            !follows(cx, &win)
                && matches!(
                    win.hosted.read(cx).host().sync_status(),
                    SyncStatus::NotSaved { .. }
                )
        });
        assert!(shown_text(cx, &win).starts_with("Mine First"));
        assert!(shared_text(&site).starts_with("Replaced"));
        pass(cx, AUTOSAVE_DEBOUNCE);
        assert_eq!(site.file(PLAN).expect("the file").1, 1);

        // Reload latest drops the edit and joins the new epoch.
        save_now(cx, &win);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Reload latest");
        settle(cx, |cx| {
            text_in(cx, &win).starts_with("Replaced") && follows(cx, &win) && saved(cx, &win)
        });
    }

    #[gpui::test]
    fn a_room_that_keeps_no_shared_document_leaves_the_window_on_whole_file_saves(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        signed_in_app(cx, &site);
        cx.update(|cx| cx.set_global(TEST_TIMES));
        let win = open_from_panel(cx, PLAN);
        let asks = |site: &MockSite| {
            site.room_heard_from(USER_ID)
                .iter()
                .filter(|message| message["type"] == json!("sync_step_1"))
                .count()
        };
        settle(cx, |_| asks(&site) == 1);

        // The window saves its edit as a whole file and asks the room no more.
        type_in(cx, &win, "Mine ");
        pass(cx, AUTOSAVE_DEBOUNCE);
        settle(cx, |cx| {
            site.file(PLAN).is_some_and(|(_, seq)| seq == 1) && saved(cx, &win)
        });
        let (bytes, _) = site.file(PLAN).expect("the file");
        assert!(text_of(&bytes).starts_with("Mine First"));
        assert!(!cx.read(|cx| follows(cx, &win)));
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(10));
            pass(cx, Duration::from_millis(100));
        }
        assert_eq!(asks(&site), 1);
    }
}
