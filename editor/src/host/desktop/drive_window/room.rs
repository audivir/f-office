//! The live room of a Drive window ([`crate::host::desktop::live_room`]): the window joins its
//! file's room when it becomes a Drive window, shares the reader's selection and view there, and
//! shows the room's other sessions in its document.
//!
//! The window shares positions, and draws the other sessions' positions, only of the version that
//! it shows with nothing unsaved. While it holds unsaved edits, or a save runs, it sends its view
//! without positions and draws the others' avatars without carets, and once a save or a newer
//! version makes the window stand on a version again, it says that version again with no action
//! of the person. A new version that the room names asks the site for it at once.
//!
//! The room's role decides the saves: a role below editor stops them, and the edits stay in the
//! window, and a role that allows edits again lets them go on. When the person loses access to the
//! file, the window leaves Drive and keeps its document, with its unsaved edits, as a new document
//! of this computer, as at a sign-out, and the account says why. The room says it while the window
//! is in it. When the access ended while the connection was away, the room refuses the next join,
//! and the window asks the site about the file at once: when the site says again that the file is
//! not available, the window leaves Drive in the same way, and else the room joins again after
//! its wait.
//!
//! The window's document also joins the room's shared document ([`super::shared`]), whose
//! messages go to it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use gpui::{App, Context, Entity, Window};

use super::shared::{SharedCopy, shared_heard};
use crate::host::desktop::auth::SessionToken;
use crate::host::desktop::live_room::{
    PeerName, ROOM_TIMES, RoomEnd, RoomEvent, RoomLink, RoomMessage, RoomPeople, RoomTimes,
    can_edit, presence_message, room_address,
};
use crate::host::desktop::{DesktopHost, account};
use crate::host::{HostedView, log_error};
use crate::i18n::{Arg, MessageKey, t, t_fmt};
use crate::latency;
use crate::presence::{LocalPresence, Presence, Role};
use crate::view::EditorView;

/// The number of the last room that a window joined, so that the events of an earlier room's
/// thread, which may come until it ends, change nothing.
static LAST_ROOM: AtomicU64 = AtomicU64::new(0);

/// The live room of a Drive window, which ends with the window's binding.
pub(in crate::host::desktop) struct LiveRoom {
    /// The room's number among the rooms of this run.
    id: u64,
    pub(super) link: RoomLink,
    /// The session with which the window joined, which a refusal of the session signs out.
    token: SessionToken,
    people: RoomPeople,
    /// Whether the room greeted the connection of now, so that presences and updates go on it.
    pub(super) greeted: bool,
    /// What the save indicator says while the connection is away and the room has not stored
    /// each of the window's edits, in the app's language.
    pub(super) away: Option<String>,
    /// The window's copy of the room's shared document.
    pub(super) shared: SharedCopy,
    /// The version that the last presence that the window sent named.
    sent_seq: Option<u64>,
    /// The version on which the view last drew the other sessions' positions.
    drawn_seq: Option<u64>,
    /// The person's role in the room, once the room has said it.
    role: Option<Role>,
}

/// The name of the person `name` in the app's language.
fn name_of(name: &PeerName, cx: &App) -> String {
    match name {
        PeerName::Named(name) => name.clone(),
        PeerName::Guest(number) => t_fmt(
            cx,
            MessageKey::EditorPresenceGuest,
            &[("number", Arg::Uint(*number))],
        )
        .to_string(),
        PeerName::Unnamed => t(cx, MessageKey::EditorPresenceUnnamed).to_string(),
    }
}

/// The events that the room's thread put in `heard` so far, and whether the thread ended.
fn heard_events(heard: &Receiver<RoomEvent>) -> (Vec<RoomEvent>, bool) {
    let mut events = Vec::new();
    loop {
        match heard.try_recv() {
            Ok(event) => events.push(event),
            Err(TryRecvError::Empty) => return (events, false),
            Err(TryRecvError::Disconnected) => return (events, true),
        }
    }
}

/// Gives the view `view` the other sessions `list`, in place of the last list.
fn show_people(view: &Entity<EditorView>, list: Vec<Presence>, cx: &mut App) {
    view.update(cx, |view, cx| view.set_remote_presences(list, true, cx));
}

/// Takes the event `event` of the room `id` into the Drive window `hosted`, when it is still
/// the window's room: a message of the shared document goes to the window's copy of it.
fn hosted_room_event(
    hosted: &mut HostedView<DesktopHost>,
    id: u64,
    event: RoomEvent,
    view: &Entity<EditorView>,
    window: &mut Window,
    cx: &mut Context<HostedView<DesktopHost>>,
) {
    match event {
        RoomEvent::Heard(message) if message.is_shared() => {
            let current = hosted
                .host_mut()
                .live_room_mut()
                .is_some_and(|room| room.id == id);
            if current {
                shared_heard(hosted, message, cx);
            }
        }
        event => hosted.host_mut().room_event(id, event, view, window, cx),
    }
}

impl DesktopHost {
    /// The window's live room, none for a window of another document and while no session is
    /// there.
    pub(super) fn live_room_mut(&mut self) -> Option<&mut LiveRoom> {
        self.drive.as_mut()?.room.as_mut()
    }

    /// The person's role in the window's live room, once the room has said it.
    pub(in crate::host::desktop) fn room_role(&self) -> Option<Role> {
        self.drive.as_ref()?.room.as_ref()?.role
    }

    /// The version that the window shows with nothing unsaved: none for a window of another
    /// document, while it holds unsaved edits and while a save runs.
    fn shown_seq(&self) -> Option<u64> {
        let binding = self.drive.as_ref()?;
        let unsaved = self.saves.is_dirty() || self.saves.saving().is_some();
        (!unsaved).then_some(binding.file.seq)
    }

    /// Joins the live room of the window's Drive file, in place of the room that it was in.
    pub(in crate::host::desktop) fn join_live_room(
        &mut self,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let times = cx.try_global::<RoomTimes>().copied().unwrap_or(ROOM_TIMES);
        let session = account::drive_session(cx);
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        binding.room = None;
        // The view drops the people of the room that the window was in.
        cx.defer_in(window, |hosted, _, cx| {
            let view = hosted.view().clone();
            show_people(&view, Vec::new(), cx);
        });
        let Some((origin, token)) = session else {
            return;
        };
        let id = LAST_ROOM.fetch_add(1, Ordering::Relaxed) + 1;
        let (events, heard) = mpsc::channel();
        let link = RoomLink::open(
            room_address(&origin, binding.handle()),
            &token,
            times,
            events,
        );
        binding.room = Some(LiveRoom {
            id,
            link,
            token,
            people: RoomPeople::default(),
            greeted: false,
            away: None,
            shared: SharedCopy::new(),
            sent_seq: None,
            drawn_seq: None,
            role: None,
        });
        // The window reads what the room's thread heard once a frame; the reads end when the
        // thread does, after the binding dropped the room or the room ended for good.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(times.poll).await;
                let (events, ended) = heard_events(&heard);
                if !events.is_empty() {
                    let current = this.update_in(cx, |hosted, window, cx| {
                        let view = hosted.view().clone();
                        for event in events {
                            hosted_room_event(hosted, id, event, &view, window, cx);
                        }
                        let host = hosted.host_mut();
                        let current = host.live_room_mut().is_some_and(|room| room.id == id);
                        // The room may have given a new role, or ended with its role.
                        hosted.take_person(cx);
                        current
                    });
                    if !matches!(current, Ok(true)) {
                        break;
                    }
                }
                if ended {
                    break;
                }
            }
        })
        .detach();
    }

    /// Takes the event `event` of the room `id`, when it is still the window's room.
    fn room_event(
        &mut self,
        id: u64,
        event: RoomEvent,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let Some(room) = self.live_room_mut().filter(|room| room.id == id) else {
            return;
        };
        match event {
            RoomEvent::Heard(message) => self.room_heard(message, view, window, cx),
            RoomEvent::Lost | RoomEvent::Unavailable(_) => {
                room.greeted = false;
                room.shared.asking = false;
                room.away = Some(t(cx, MessageKey::EditorDriveNotSavedFailed).to_string());
                room.people.clear();
                self.show_room_people(view, cx);
                // A close or a quit that waited for the room to store the window's updates gets
                // no answer on this connection.
                if self.follows_room() {
                    self.end_drive_wait(cx);
                }
                if let RoomEvent::Unavailable(status) = event {
                    log_error(&format!(
                        "the live room said with HTTP {status} that the file is not available"
                    ));
                    self.hear_file_unavailable(window, cx);
                }
            }
            RoomEvent::Ended(end) => self.room_ended(end, view, cx),
        }
    }

    /// Takes the room's message `message`.
    fn room_heard(
        &mut self,
        message: RoomMessage,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let now = latency::now_ms();
        let Some(room) = self.live_room_mut() else {
            return;
        };
        match message {
            RoomMessage::Hello {
                seq,
                role,
                actor_id,
                ..
            } => {
                room.greeted = true;
                room.away = None;
                room.people.greet(actor_id);
                self.take_room_role(role, view, cx);
                // A reader who did nothing yet shares where the window opened.
                if self.local_presence.is_none() {
                    self.local_presence = Some(view.read(cx).local_presence());
                }
                self.share_room_presence(false);
                self.room_version(seq, window, cx);
                self.ask_room(view, cx);
            }
            RoomMessage::Snapshot(peers) => room.people.take_snapshot(peers, now),
            RoomMessage::Presence(peer) => room.people.take(*peer, now),
            RoomMessage::Leave(session_id) => room.people.leave(&session_id),
            RoomMessage::Access(role) => {
                self.take_room_role(role, view, cx);
                return;
            }
            RoomMessage::Version(seq) => {
                self.room_version(seq, window, cx);
                return;
            }
            // The messages of the shared document go to the window's copy of it.
            RoomMessage::Synced { .. }
            | RoomMessage::Update { .. }
            | RoomMessage::Saved(_)
            | RoomMessage::Checkpoint { .. }
            | RoomMessage::EpochReset { .. }
            | RoomMessage::NoSharedDocument
            | RoomMessage::Revoked
            | RoomMessage::Other => return,
        }
        self.show_room_people(view, cx);
    }

    /// Hears that the file's newest version is `seq`: a version newer than the window's asks the
    /// site for it now, without waiting for the next check. A window that follows the room's
    /// shared document has that version already, which a checkpoint of the room made.
    fn room_version(&mut self, seq: u64, window: &mut Window, cx: &mut Context<HostedView<Self>>) {
        let follows = self.follows_room();
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        if follows {
            binding.file.seq = binding.file.seq.max(seq);
        } else if binding.file.seq < seq {
            self.check_drive(window, cx);
        }
    }

    /// Takes the role `role` that the room gives the person: the document's access follows it,
    /// a role below editor stops the window's saves, and a role that allows edits lets them go
    /// on and saves what waits.
    fn take_room_role(
        &mut self,
        role: Role,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if let Some(room) = self.live_room_mut() {
            room.role = Some(role);
        }
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        if can_edit(role) {
            let resumed = binding.view_only.take().is_some();
            if resumed && self.saves.is_dirty() {
                self.drive_edited(view, cx);
            }
        } else if binding.view_only.is_none() {
            binding.view_only = Some(t(cx, MessageKey::EditorDriveNotSavedViewOnly).to_string());
            self.cancel_autosave_timer();
        }
        cx.notify();
    }

    /// Ends the window's room, which stopped for good as `end` says.
    fn room_ended(
        &mut self,
        end: RoomEnd,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let Some(LiveRoom { token, shared, .. }) =
            self.drive.as_mut().and_then(|binding| binding.room.take())
        else {
            return;
        };
        show_people(view, Vec::new(), cx);
        // A close or a quit that waited for the room to store the window's updates gets no
        // answer from it now.
        if shared.epoch.is_some() {
            self.end_drive_wait(cx);
        }
        match end {
            RoomEnd::Revoked => self.lose_drive_access(cx),
            RoomEnd::SessionEnded => {
                cx.defer(move |cx| account::end_session_of(&token, cx));
            }
            RoomEnd::Refused(status) => {
                log_error(&format!(
                    "the live room refused the window with HTTP {status}"
                ));
            }
            RoomEnd::WrongAddress => log_error("the live room's address takes no connection"),
        }
    }

    /// Gives the view the room's other sessions, with their positions in the version that the
    /// window shows.
    fn show_room_people(&mut self, view: &Entity<EditorView>, cx: &mut Context<HostedView<Self>>) {
        let shown = self.shown_seq();
        let Some(room) = self.live_room_mut() else {
            return;
        };
        room.drawn_seq = shown;
        let list = room
            .people
            .presences(shown, latency::now_ms(), |name| name_of(name, cx));
        show_people(view, list, cx);
    }

    /// Sends the reader's selection and view to the room, as positions of the version that the
    /// window shows; `active` says that the person acted.
    fn share_room_presence(&mut self, active: bool) {
        let shown = self.shown_seq();
        let Some(local) = self.local_presence.clone() else {
            return;
        };
        let Some(room) = self.live_room_mut().filter(|room| room.greeted) else {
            return;
        };
        room.sent_seq = shown;
        room.link.send(presence_message(shown, &local, active));
    }

    /// Hears what the reader's session shares now, which the view gives at most once every
    /// [`crate::host::PRESENCE_SEND_MS`].
    pub(in crate::host::desktop) fn local_presence_changed(&mut self, presence: LocalPresence) {
        self.local_presence = Some(presence);
        self.share_room_presence(true);
    }

    /// Hears that the version that the window shows with nothing unsaved may have changed, as
    /// after an edit, a save or a newer version: the other sessions' positions draw on that
    /// version, and the reader's go again on it.
    pub(in crate::host::desktop) fn room_moved(
        &mut self,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let shown = self.shown_seq();
        let Some(room) = self.live_room_mut() else {
            return;
        };
        let (redraw, resend) = (room.drawn_seq != shown, room.sent_seq != shown);
        if redraw {
            self.show_room_people(view, cx);
        }
        if resend {
            self.share_room_presence(false);
        }
    }
}

#[cfg(test)]
impl DesktopHost {
    /// Whether the window's room greeted its connection of now.
    pub(in crate::host::desktop) fn room_greeted(&self) -> bool {
        self.drive
            .as_ref()
            .and_then(|binding| binding.room.as_ref())
            .is_some_and(|room| room.greeted)
    }

    /// Whether the person's role on the window's Drive file allows no edits.
    pub(in crate::host::desktop) fn view_only(&self) -> bool {
        self.drive
            .as_ref()
            .is_some_and(|binding| binding.view_only.is_some())
    }
}

#[cfg(test)]
pub(in crate::host::desktop) mod tests {
    use std::time::{Duration, Instant};

    use gpui::{App, TestAppContext};
    use serde_json::{Value, json};

    use crate::chrome::AccountNotice;
    use crate::contract::{EditingMode, EditorCommand, SyncStatus};
    use crate::host::desktop::account::tests::notice;
    use crate::host::desktop::auth::mock_site::{MockSite, USER_ID, USER_NAME};
    use crate::host::desktop::auth::{DOCX_MIME, SessionToken};
    use crate::host::desktop::drive_window::tests::{
        PLAN, WAIT, Win, docx, open_from_panel, pass, shown_text, signed_in_app, sync, text_of,
        type_in,
    };
    use crate::host::desktop::ipc::CloudHandle;
    use crate::host::desktop::live_room::{RoomTimes, room_address};
    use crate::host::desktop::websocket::{self, Message, WebSocket};
    use crate::host::desktop::{AUTOSAVE_DEBOUNCE, DesktopWindows, continue_quit_sequence};
    use crate::latency;
    use crate::presence::{FLAG_FADE_IN_MS, FLAG_HOLD_MS, Presence, Role};
    use f_office_docs::editor::DocHost as _;

    /// The times of the room in a test: short reads and polls, and waits before a join again
    /// that a test sees.
    pub(in crate::host::desktop) const TEST_TIMES: RoomTimes = RoomTimes {
        read_wait: Duration::from_millis(5),
        poll: Duration::from_millis(10),
        ping_after: Duration::from_secs(60),
        dead_after: Duration::from_secs(120),
        first_wait: Duration::from_millis(50),
        most_wait: Duration::from_millis(200),
    };

    /// The app's time that each round of [`settle`] lets pass.
    pub(in crate::host::desktop) const ROUND: Duration = Duration::from_millis(20);

    /// The other person of the tests, who joins from a tab of the web app.
    pub(in crate::host::desktop) const GRACE: &str = "user-2";

    /// A tab of the web app in the room of a file, as another browser joins it: it shares a
    /// caret and keeps the room's sessions as it hears them.
    struct Tab {
        socket: WebSocket,
        sessions: Vec<Value>,
        heard: Vec<Value>,
    }

    impl Tab {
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
                sessions: Vec::new(),
                heard: Vec::new(),
            }
        }

        /// Shares the selection from `anchor` to `focus` of the version `seq`, as an action of
        /// the person.
        fn share(&mut self, seq: u64, anchor: usize, focus: usize) {
            self.send_presence(seq, (anchor, focus), true);
        }

        /// Shares the selection from `anchor` to `focus` of the version `seq` with no action, as
        /// the tab does when it takes a new version.
        fn share_again(&mut self, seq: u64, anchor: usize, focus: usize) {
            self.send_presence(seq, (anchor, focus), false);
        }

        fn send_presence(&mut self, seq: u64, (anchor, focus): (usize, usize), active: bool) {
            let message = json!({
                "type": "presence",
                "schema_version": 1,
                "file_seq": seq,
                "selection": { "anchor": anchor, "focus": focus, "focus_line_end": false },
                "view_top": 0,
                "active": active,
            });
            self.socket
                .send_text(&message.to_string())
                .expect("the tab sends");
        }

        /// Reads what came.
        fn read(&mut self) {
            loop {
                match self.socket.read() {
                    Ok(Some(Message::Text(text))) => {
                        self.take(serde_json::from_str(&text).expect("JSON"));
                    }
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => return,
                }
            }
        }

        fn take(&mut self, message: Value) {
            match message["type"].as_str() {
                Some("presence_snapshot") => {
                    self.sessions = message["sessions"].as_array().cloned().unwrap_or_default();
                }
                Some("presence") => {
                    let session = message["session"].clone();
                    self.sessions
                        .retain(|known| known["session_id"] != session["session_id"]);
                    self.sessions.push(session);
                }
                Some("presence_leave") => self
                    .sessions
                    .retain(|known| known["session_id"] != message["session_id"]),
                _ => {}
            }
            self.heard.push(message);
        }

        /// The last session of the person `actor` in the room, as the tab knows it.
        fn person(&self, actor: &str) -> Option<&Value> {
            self.sessions
                .iter()
                .rev()
                .find(|session| session["actor_id"] == actor)
        }

        /// Whether the person `actor` shares the selection from `anchor` to `focus` of `seq`,
        /// with the caret at the start of the next line at a wrap; the shared positions beside
        /// the offsets do not count.
        fn sees(&self, actor: &str, seq: u64, anchor: usize, focus: usize) -> bool {
            self.person(actor).is_some_and(|session| {
                let selection = &session["selection"];
                session["file_seq"] == json!(seq)
                    && selection["anchor"] == json!(anchor)
                    && selection["focus"] == json!(focus)
                    && selection["focus_line_end"] == json!(false)
            })
        }
    }

    /// The window's last session of the person `actor`.
    fn shown(cx: &App, win: &Win, actor: &str) -> Option<Presence> {
        win.view.read(cx).presences().last_of(actor).cloned()
    }

    /// The selection that the window draws for the person `actor`.
    fn caret_of(cx: &App, win: &Win, actor: &str) -> Option<(usize, usize)> {
        shown(cx, win, actor)?
            .selection
            .map(|selection| (selection.anchor, selection.focus))
    }

    /// The opacity at `now` of the name flag of the person `actor` in the window.
    fn flag_of(cx: &App, win: &Win, actor: &str, now: f64) -> Option<f32> {
        let session = shown(cx, win, actor)?.session_id;
        win.view
            .read(cx)
            .presences()
            .carets(now, None, |_| None)
            .into_iter()
            .find(|caret| caret.session_id == session)
            .map(|caret| caret.flag)
    }

    /// Whether the window holds a Drive binding.
    fn on_drive(cx: &mut TestAppContext, win: &Win) -> bool {
        cx.read(|cx| win.hosted.read(cx).host().drive_handle().is_some())
    }

    /// Runs the app, a round of [`ROUND`] at a time, until `done` holds, while the threads of the
    /// rooms and the site answer, for at most [`WAIT`] of real time.
    pub(in crate::host::desktop) fn settle(
        cx: &mut TestAppContext,
        mut done: impl FnMut(&App) -> bool,
    ) {
        let deadline = Instant::now() + WAIT;
        loop {
            cx.run_until_parked();
            if cx.read(|cx| done(cx)) {
                return;
            }
            assert!(Instant::now() < deadline, "the room did not get there");
            std::thread::sleep(Duration::from_millis(5));
            cx.executor().advance_clock(ROUND);
        }
    }

    /// A signed-in app on `site` with the Drive window of [`PLAN`] in its room, and a tab of
    /// Grace in the same room when `with_tab`.
    fn in_room(cx: &mut TestAppContext, site: &MockSite, with_tab: bool) -> (Win, Option<Tab>) {
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        let grace = site.add_room_person(GRACE, "Grace Hopper", "editor");
        signed_in_app(cx, site);
        cx.update(|cx| cx.set_global(TEST_TIMES));
        let win = open_from_panel(cx, PLAN);
        let tab = with_tab.then(|| Tab::join(site, &grace, PLAN));
        (win, tab)
    }

    /// Selects from `anchor` to `head` in the window, as the reader does.
    fn select(cx: &mut TestAppContext, win: &Win, anchor: usize, head: usize) {
        let view = win.view.clone();
        win.window
            .update(cx, |_, _, cx| {
                view.update(cx, |view, cx| view.set_selection(anchor, head, cx));
            })
            .expect("select");
        cx.run_until_parked();
    }

    /// The joins of the room that reached the site.
    fn joins(site: &MockSite) -> usize {
        site.heads()
            .iter()
            .filter(|head| {
                head.lines()
                    .next()
                    .is_some_and(|line| line.contains("/ws "))
            })
            .count()
    }

    #[gpui::test]
    fn a_drive_window_and_a_web_tab_see_each_others_carets_names_roles_and_leave(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, tab) = in_room(cx, &site, true);
        let mut tab = tab.expect("a tab");

        // The tab's caret shows in the window, with Grace's name and role.
        tab.share(0, 2, 6);
        settle(cx, |cx| caret_of(cx, &win, GRACE) == Some((2, 6)));
        let grace = cx.read(|cx| shown(cx, &win, GRACE)).expect("Grace");
        assert_eq!(grace.display_name, "Grace Hopper");
        assert_eq!(grace.role, Role::Editor);

        // The window's caret reaches the tab, with the reader's name, on the version it shows.
        select(cx, &win, 1, 4);
        settle(cx, |_| {
            tab.read();
            tab.sees(USER_ID, 0, 1, 4)
        });
        let own = tab.person(USER_ID).expect("the window's session");
        assert_eq!(own["display_name"], json!(USER_NAME));
        assert_eq!(own["role"], json!("manager"));

        // A viewer shows no caret: the tab hears its new role, and the room's session of Grace
        // comes without a selection.
        site.set_room_role(GRACE, "viewer");
        settle(cx, |cx| {
            shown(cx, &win, GRACE).is_some_and(|grace| grace.role == Role::Viewer)
        });
        assert_eq!(cx.read(|cx| caret_of(cx, &win, GRACE)), None);
        // The room sends the tab its new role on the tab's own connection, which may come after
        // the window has heard of it.
        settle(cx, |_| {
            tab.read();
            tab.heard
                .contains(&json!({ "type": "access", "role": "viewer" }))
        });

        // The tab leaves, and the window forgets its session.
        drop(tab);
        settle(cx, |cx| shown(cx, &win, GRACE).is_none());
    }

    #[gpui::test]
    fn positions_go_and_draw_only_on_the_version_that_the_window_shows_with_nothing_unsaved(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, tab) = in_room(cx, &site, true);
        let mut tab = tab.expect("a tab");
        tab.share(0, 2, 6);
        settle(cx, |cx| caret_of(cx, &win, GRACE) == Some((2, 6)));

        // An edit that is not saved yet: the window shares its view with no positions, and it
        // draws Grace's avatar with no caret.
        type_in(cx, &win, "Mine ");
        settle(cx, |cx| {
            tab.read();
            let away = tab.person(USER_ID).is_some_and(|session| {
                session["file_seq"].is_null() && session["selection"].is_null()
            });
            away && shown(cx, &win, GRACE).is_some_and(|grace| grace.selection.is_none())
        });

        // The save makes version 1, which the window names again with no action of the reader;
        // Grace's caret of version 0 stays hidden until her tab shares one of version 1.
        settle(cx, |_| {
            tab.read();
            tab.sees(USER_ID, 1, 5, 5)
        });
        let (bytes, seq) = site.file(PLAN).expect("the file");
        assert_eq!(seq, 1);
        assert!(text_of(&bytes).starts_with("Mine First"));
        assert_eq!(cx.read(|cx| caret_of(cx, &win, GRACE)), None);
        tab.share(1, 3, 3);
        settle(cx, |cx| caret_of(cx, &win, GRACE) == Some((3, 3)));
    }

    #[gpui::test]
    fn a_save_of_the_reader_shows_no_flag_of_a_person_who_did_not_act(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let (win, tab) = in_room(cx, &site, true);
        let mut tab = tab.expect("a tab");
        let quiet =
            |cx: &App, at: f64| flag_of(cx, &win, GRACE, at).is_some_and(|flag| flag.abs() < 1e-6);
        // Grace's move shows her flag, which goes after its time.
        tab.share(0, 2, 6);
        settle(cx, |cx| caret_of(cx, &win, GRACE) == Some((2, 6)));
        settle(cx, |cx| quiet(cx, latency::now_ms()));

        // The reader's edit leaves her position out until its save makes version 1. Her tab takes
        // that version and says her position in it again, with no action of hers.
        type_in(cx, &win, "Mine ");
        settle(cx, |_| {
            tab.read();
            tab.sees(USER_ID, 1, 5, 5)
        });
        tab.share_again(1, 7, 11);
        settle(cx, |cx| caret_of(cx, &win, GRACE) == Some((7, 11)));
        let now = latency::now_ms();
        for at in [now, now + FLAG_FADE_IN_MS, now + FLAG_HOLD_MS] {
            assert!(cx.read(|cx| quiet(cx, at)), "a flag at {at}");
        }

        // A move of hers shows it again.
        tab.share(1, 8, 8);
        settle(cx, |cx| caret_of(cx, &win, GRACE) == Some((8, 8)));
        let at = latency::now_ms() + FLAG_FADE_IN_MS;
        let flag = cx.read(|cx| flag_of(cx, &win, GRACE, at));
        assert!(
            flag.is_some_and(|flag| (flag - 1.0).abs() < 1e-6),
            "{flag:?}"
        );
    }

    #[gpui::test]
    fn a_role_below_editor_keeps_the_edits_in_the_window_and_an_editor_role_saves_them(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, _) = in_room(cx, &site, false);
        site.set_room_role(USER_ID, "commenter");
        settle(cx, |cx| win.hosted.read(cx).host().view_only());

        type_in(cx, &win, "Mine ");
        for _ in 0..3 {
            pass(cx, AUTOSAVE_DEBOUNCE);
        }
        assert_eq!(site.file(PLAN).expect("the file").1, 0, "nothing saved");
        assert!(matches!(
            sync(cx, &win),
            SyncStatus::NotSaved { reason: Some(_) }
        ));

        site.set_room_role(USER_ID, "editor");
        settle(cx, |_| site.file(PLAN).is_some_and(|(_, seq)| seq == 1));
        settle(cx, |cx| {
            win.hosted.read(cx).host().sync_status() == SyncStatus::Saved
        });
        let (bytes, _) = site.file(PLAN).expect("the file");
        assert!(text_of(&bytes).contains("Mine"));
    }

    #[gpui::test]
    fn a_quit_stops_when_the_save_after_its_save_cannot_start(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let (win, _) = in_room(cx, &site, false);
        settle(cx, |_| site.room_sessions_of(USER_ID) == 1);
        type_in(cx, &win, "Mine ");

        // The quit's save runs, and before it ends the person types again and the room makes
        // them a viewer, so that the save of the later edit cannot start.
        let entries = cx.read(|cx| cx.global::<DesktopWindows>().entries.clone());
        let (hosted, view) = (win.hosted.clone(), win.view.clone());
        cx.update(|cx| {
            cx.global_mut::<DesktopWindows>().quitting = true;
            continue_quit_sequence(entries, cx);
            view.update(cx, |view, cx| {
                let _ = view.dispatch(EditorCommand::InsertText("Later ".to_owned()), cx);
            });
            hosted.update(cx, |hosted, cx| {
                hosted.host_mut().take_room_role(Role::Viewer, &view, cx);
            });
        });
        settle(cx, |_| site.file(PLAN).is_some_and(|(_, seq)| seq == 1));
        cx.run_until_parked();

        // The quit stops, and the later edit stays in the window.
        assert!(!cx.read(|cx| cx.global::<DesktopWindows>().quitting));
        assert!(!cx.has_pending_prompt());
        let (bytes, _) = site.file(PLAN).expect("the file");
        assert!(text_of(&bytes).contains("Mine") && !text_of(&bytes).contains("Later"));
        assert!(shown_text(cx, &win).contains("Later"));
    }

    #[gpui::test]
    fn a_revocation_ends_the_windows_drive_binding_and_keeps_its_edits(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let (win, tab) = in_room(cx, &site, true);
        let mut tab = tab.expect("a tab");
        settle(cx, |_| {
            tab.read();
            tab.person(USER_ID).is_some()
        });

        // A viewer only views. A commenter's edit becomes their suggestion, which stays in the
        // window because the role saves none, and then the access ends.
        let mode = |cx: &App| win.view.read(cx).session().editing_mode();
        site.set_room_role(USER_ID, "viewer");
        settle(cx, |cx| win.hosted.read(cx).host().view_only());
        settle(cx, |cx| mode(cx) == EditingMode::Viewing);
        type_in(cx, &win, "Not ");
        assert!(
            shown_text(cx, &win).starts_with("First"),
            "a viewer types nothing"
        );
        site.set_room_role(USER_ID, "commenter");
        settle(cx, |cx| mode(cx) == EditingMode::Suggesting);
        type_in(cx, &win, "Mine ");
        site.revoke_room_access(USER_ID);
        settle(cx, |cx| win.hosted.read(cx).host().drive_handle().is_none());
        assert_eq!(notice(cx), Some(AccountNotice::AccessEnded));
        assert!(shown_text(cx, &win).starts_with("Mine First"));
        assert_eq!(
            sync(cx, &win),
            SyncStatus::Local {
                path: None,
                modified: true
            }
        );
        assert_eq!(cx.read(|cx| shown(cx, &win, GRACE)), None);

        // The tab sees the window leave, and the window joins no more.
        settle(cx, |_| {
            tab.read();
            tab.person(USER_ID).is_none()
        });
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(10));
            pass(cx, Duration::from_millis(200));
        }
        assert_eq!(site.room_sessions_of(USER_ID), 0);
        assert_eq!(joins(&site), 2, "the window's join and the tab's");
    }

    #[gpui::test]
    fn an_access_that_ended_while_the_connection_was_away_ends_the_drive_binding_at_the_join(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, _) = in_room(cx, &site, false);
        settle(cx, |_| site.room_sessions_of(USER_ID) == 1);
        // A commenter's edit becomes their suggestion, which stays in the window because the role
        // saves none.
        site.set_room_role(USER_ID, "commenter");
        settle(cx, |cx| {
            win.view.read(cx).session().editing_mode() == EditingMode::Suggesting
        });
        type_in(cx, &win, "Mine ");

        // The network drops the connection, and the access ends while it is away. The room
        // refuses the join again, and the check that this starts at once says the same, well
        // before two checks of the loop could.
        site.break_room_connections(USER_ID);
        site.revoke_room_access(USER_ID);
        let mut rounds = 0;
        while on_drive(cx, &win) {
            rounds += 1;
            assert!(rounds < 100, "the window waited for the checks");
            std::thread::sleep(Duration::from_millis(5));
            pass(cx, ROUND);
        }
        assert_eq!(notice(cx), Some(AccountNotice::AccessEnded));
        assert!(shown_text(cx, &win).starts_with("Mine First"));
        assert_eq!(
            sync(cx, &win),
            SyncStatus::Local {
                path: None,
                modified: true
            }
        );

        // The window joins no more.
        let after = joins(&site);
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(10));
            pass(cx, Duration::from_millis(200));
        }
        assert_eq!(joins(&site), after);
        assert_eq!(site.room_sessions_of(USER_ID), 0);
    }

    #[gpui::test]
    fn a_refused_join_of_a_file_that_is_there_keeps_the_binding_and_joins_again(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let (win, _) = in_room(cx, &site, false);
        settle(cx, |_| site.room_sessions_of(USER_ID) == 1);

        // The site answers one join again with 404 as if the file were gone. The check finds the
        // file, and the room joins again after its wait.
        site.refuse_room_joins(1);
        site.break_room_connections(USER_ID);
        settle(cx, |_| {
            joins(&site) == 3 && site.room_sessions_of(USER_ID) == 1
        });
        assert!(on_drive(cx, &win));
        assert_eq!(notice(cx), None);
    }

    #[gpui::test]
    fn a_broken_connection_joins_again_and_shares_the_caret_again(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let (win, tab) = in_room(cx, &site, true);
        let mut tab = tab.expect("a tab");
        tab.share(0, 2, 6);
        select(cx, &win, 1, 4);
        settle(cx, |cx| {
            tab.read();
            tab.sees(USER_ID, 0, 1, 4) && caret_of(cx, &win, GRACE) == Some((2, 6))
        });
        let first = tab.person(USER_ID).expect("the window")["session_id"].clone();

        // The network drops the window's connection: the window joins again after its first
        // wait, in a new session, shares its caret again and sees the tab from the snapshot.
        site.break_room_connections(USER_ID);
        settle(cx, |cx| {
            tab.read();
            let again = tab
                .person(USER_ID)
                .is_some_and(|session| session["session_id"] != first);
            again && tab.sees(USER_ID, 0, 1, 4) && caret_of(cx, &win, GRACE) == Some((2, 6))
        });
        assert_eq!(site.room_sessions_of(USER_ID), 1);
        assert_eq!(joins(&site), 3);
    }

    #[gpui::test]
    fn the_readers_other_sessions_draw_nothing_in_the_window(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let (win, tab) = in_room(cx, &site, true);
        let mut grace = tab.expect("a tab");

        // The reader's own tab shares a caret, which reaches the room before Grace's does.
        let mut own = Tab::join(&site, &site.session(), PLAN);
        own.share(0, 2, 6);
        settle(cx, |_| {
            site.room_heard_from(USER_ID)
                .iter()
                .any(|message| message["selection"]["anchor"] == json!(2))
        });
        grace.share(0, 3, 3);
        settle(cx, |cx| caret_of(cx, &win, GRACE) == Some((3, 3)));
        assert_eq!(cx.read(|cx| shown(cx, &win, USER_ID)), None);
        let people = cx.read(|cx| {
            win.view
                .read(cx)
                .presences()
                .avatars(crate::latency::now_ms())
                .len()
        });
        assert_eq!(people, 1);
    }

    #[gpui::test]
    fn a_new_version_that_the_room_names_shows_before_the_next_check(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let (win, _) = in_room(cx, &site, false);

        // Each check asks the site; the next check is a full interval after one.
        let before = site.heads().len();
        settle(cx, |_| site.heads().len() > before);
        site.change_file(PLAN, &docx("Web edit"));
        let mut rounds = 0;
        while !shown_text(cx, &win).starts_with("Web edit") {
            rounds += 1;
            assert!(rounds < 100, "the new version waited for the check");
            std::thread::sleep(Duration::from_millis(5));
            pass(cx, ROUND);
        }
    }
}
