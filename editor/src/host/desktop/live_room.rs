//! The live room of a Drive file, as F-Office Desktop joins it, so that the desktop app and the
//! web app's tabs in one document see each other's avatars, carets and selections (live
//! presence) and edit one shared document together.
//!
//! A Drive window opens one WebSocket connection ([`super::websocket`]) to its file's room at
//! `/api/files/<handle>/ws`, with the account's session token as a bearer token. The room answers
//! the join with a `hello` that names the person's role, the session's own IDs and the number of
//! the file's newest version, and then a `presence_snapshot` with the room's other sessions. After
//! that it sends a `presence` for each session that comes or changes, a `presence_leave` for each
//! one that leaves, an `access` for each change of the person's role, and a message with the new
//! number for each new version of the file. It ends the connection of a person who lost access
//! with `revoked` and the close code 4403. The window sends a `presence` with the reader's
//! selection and the first line of the view, and a `ping` when the room was quiet for a while,
//! which the room answers with a `pong`. The messages of presence carry `schema_version` 1.
//!
//! The room also keeps the file's shared document, whose messages carry `schema_version` 1 and
//! their bytes in base64. After each hello the window asks with a `sync_step_1` for what its copy
//! of the shared document lacks, and the room answers with a `sync_step_2` that holds it: all of
//! the room's epoch for a window that holds none yet. The window sends each of its updates as an
//! `update` with an ID of its own, the room sends each update of another copy on to it, and a
//! `saved` names the window's updates that the room stored. A `checkpoint` says that the room
//! saved the shared document as the file's next revision, and an `epoch_reset` that a whole file
//! replaced the document, so that a new epoch of the shared document begins from that revision. A
//! room that keeps no shared document answers these messages with the error `crdt_unavailable`.
//!
//! A position is a byte offset of the body's flat text of one version of the file, and it travels
//! with the number of that version. The window shares positions, and draws the other sessions'
//! positions, only of the version that it shows with nothing unsaved. Each position may also
//! carry its **shared position** in the room's shared document, in standard base64
//! (`anchor_cursor` and `focus_cursor` of a selection, and `view_top_cursor`), which the window
//! draws where it names in its own copy; a room or a client that gives none leaves the offset
//! alone.
//!
//! The connection runs on a thread of its own ([`RoomLink`]), so that a slow network never holds
//! the window. The thread reads with a wait of one frame, 16 ms, and sends what the window queued
//! after each read; it puts what it hears in a queue that the window reads once a frame, since a
//! thread of its own never wakes a task of the UI thread. A connection that breaks or cannot open
//! joins again after a wait that starts at one second and doubles up to 30 seconds, as the web
//! app's does. A connection that hears nothing for 30 seconds pings the room, and one that hears
//! nothing for 75 seconds counts as broken. A connection stops for good when the person lost
//! access to the file, when the site refused the session, and when the room refused the join, as
//! for a file that the person cannot open.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui::Global;
use serde::Deserialize;
use serde_json::{Value, json};

use super::auth::{AppOrigin, SessionToken};
use super::ipc::CloudHandle;
use super::websocket::{self, CLOSE_NORMAL, Message, WebSocket, WsError};
use crate::host::log_error;
use crate::presence::{ActorKind, LocalPresence, Presence, Role, SharedPosition, SharedSelection};

/// The version of the room's messages of presence that this client speaks.
pub(super) const SCHEMA_VERSION: u64 = 1;

/// The close code with which the room ends the connection of a person who lost access.
pub(super) const ACCESS_REVOKED_CODE: u16 = 4403;

/// The version of the room's messages of the shared document that this client speaks.
pub(super) const SHARED_SCHEMA_VERSION: u64 = 1;

/// The code of the room's error for a message of the shared document in a room that keeps none.
const NO_SHARED_DOCUMENT: &str = "crdt_unavailable";

/// The message that asks the room for an answer.
const PING: &str = r#"{"type":"ping"}"#;

/// The times of a connection to the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RoomTimes {
    /// The longest wait of one read, after which the connection sends what the window queued.
    pub(super) read_wait: Duration,
    /// How often the window reads what the connection heard.
    pub(super) poll: Duration,
    /// How long the connection may hear nothing before it pings the room.
    pub(super) ping_after: Duration,
    /// How long it may hear nothing before it counts as broken.
    pub(super) dead_after: Duration,
    /// The wait before the first join again after a break, which doubles after each failed join.
    pub(super) first_wait: Duration,
    /// The longest wait before a join again.
    pub(super) most_wait: Duration,
}

impl Global for RoomTimes {}

/// The times of the app: reads of one frame, a ping after 30 s of quiet and a break after 75 s,
/// and the web app's waits of 1 s doubling up to 30 s before a join again.
pub(super) const ROOM_TIMES: RoomTimes = RoomTimes {
    read_wait: Duration::from_millis(16),
    poll: Duration::from_millis(16),
    ping_after: Duration::from_secs(30),
    dead_after: Duration::from_secs(75),
    first_wait: Duration::from_secs(1),
    most_wait: Duration::from_secs(30),
};

/// The address of the live room of the Drive file `handle` at `origin`: `wss://` for an
/// `https://` origin, and `ws://` for the loopback origin of local tests.
#[must_use]
pub(super) fn room_address(origin: &AppOrigin, handle: &CloudHandle) -> String {
    let url = origin.url(&format!("/api/files/{}/ws", handle.as_str()));
    if let Some(rest) = url.strip_prefix("https://") {
        return format!("wss://{rest}");
    }
    match url.strip_prefix("http://") {
        Some(rest) => format!("ws://{rest}"),
        None => url,
    }
}

/// The role of the room's name for it. `manager`, the owner's role, is [`Role::Owner`], and a name
/// that this client does not know is the lowest role, [`Role::Viewer`].
#[must_use]
pub(super) fn room_role(name: &str) -> Role {
    match name {
        "manager" => Role::Owner,
        "editor" => Role::Editor,
        "commenter" => Role::Commenter,
        _ => Role::Viewer,
    }
}

/// Whether `role` may save edits of the file.
#[must_use]
pub(super) const fn can_edit(role: Role) -> bool {
    matches!(role, Role::Owner | Role::Editor)
}

/// How the room names the person of a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PeerName {
    /// The person's name.
    Named(String),
    /// A visitor of a link who is not signed in, by the number that the room gave them.
    Guest(usize),
    /// A signed-in person who has set no name.
    Unnamed,
}

/// Another session of the room, as the room sends it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Peer {
    /// The session's ID in the room.
    pub(super) session_id: String,
    /// The ID of its person: the user's ID, or a visitor's own.
    pub(super) actor_id: String,
    /// How the room names the person.
    pub(super) name: PeerName,
    /// The address of the person's photo.
    pub(super) avatar_url: Option<String>,
    /// The person's color as `0xRRGGBB`.
    pub(super) color_rgb: u32,
    /// The person's role.
    pub(super) role: Role,
    /// Whether the session is a person's or an agent's.
    pub(super) kind: ActorKind,
    /// The version whose text the positions are offsets of, none with no position.
    pub(super) file_seq: Option<u64>,
    /// The session's selection, none for a session that shows no caret.
    pub(super) selection: Option<SharedSelection>,
    /// The byte at the start of the first line of the session's view.
    pub(super) view_top: Option<usize>,
    /// The shared position of that place.
    pub(super) view_top_cursor: Option<SharedPosition>,
    /// The milliseconds since its last action, when the room sent it.
    pub(super) inactive_ms: f64,
}

/// The `hello` of the room.
#[derive(Deserialize)]
struct WireHello {
    seq: u64,
    role: String,
    session_id: String,
    actor_id: String,
}

/// A selection as the room sends it.
#[derive(Deserialize)]
struct WireSelection {
    anchor: usize,
    focus: usize,
    #[serde(default)]
    focus_line_end: bool,
    anchor_cursor: Option<String>,
    focus_cursor: Option<String>,
}

/// A session as the room sends it.
#[derive(Deserialize)]
struct WirePeer {
    session_id: String,
    actor_id: String,
    display_name: Option<String>,
    guest_number: Option<usize>,
    avatar_url: Option<String>,
    color_rgb: u32,
    file_seq: Option<u64>,
    selection: Option<WireSelection>,
    view_top: Option<usize>,
    view_top_cursor: Option<String>,
    role: String,
    #[serde(default)]
    is_agent: bool,
    #[serde(default)]
    inactive_ms: f64,
}

/// The session that `value` describes.
fn peer_of(value: Value) -> Result<Peer, String> {
    let wire: WirePeer = serde_json::from_value(value).map_err(|error| error.to_string())?;
    if wire.color_rgb > 0x00ff_ffff {
        return Err(format!("the color {} is no RGB color", wire.color_rgb));
    }
    let name = match (wire.display_name, wire.guest_number) {
        (Some(name), _) if !name.trim().is_empty() => PeerName::Named(name),
        (_, Some(number)) => PeerName::Guest(number),
        _ => PeerName::Unnamed,
    };
    Ok(Peer {
        session_id: wire.session_id,
        actor_id: wire.actor_id,
        name,
        // The room gives only https photos; the window loads no other address.
        avatar_url: wire.avatar_url.filter(|url| url.starts_with("https://")),
        color_rgb: wire.color_rgb,
        role: room_role(&wire.role),
        kind: if wire.is_agent {
            ActorKind::Agent
        } else {
            ActorKind::Person
        },
        file_seq: wire.file_seq,
        selection: wire.selection.map(|selection| SharedSelection {
            anchor: selection.anchor,
            focus: selection.focus,
            focus_line_end: selection.focus_line_end,
            anchor_cursor: shared_of(selection.anchor_cursor.as_deref()),
            focus_cursor: shared_of(selection.focus_cursor.as_deref()),
        }),
        view_top: wire.view_top,
        view_top_cursor: wire
            .view_top
            .and(shared_of(wire.view_top_cursor.as_deref())),
        inactive_ms: wire.inactive_ms,
    })
}

/// The shared position of the base64 `text`; none for none, and for a text that is no shared
/// position ([`SharedPosition::from_base64`]), whose place then has its offset alone.
fn shared_of(text: Option<&str>) -> Option<SharedPosition> {
    SharedPosition::from_base64(text?)
}

/// The sessions of the list `value`; a session that the client cannot read is left out.
fn peers_of(value: Value) -> Vec<Peer> {
    let Value::Array(items) = value else {
        log_error("the live room sent a snapshot with no list of sessions");
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| {
            peer_of(item)
                .map_err(|error| log_error(&format!("the live room sent a wrong session: {error}")))
                .ok()
        })
        .collect()
}

/// A message of the room that the client reads.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum RoomMessage {
    /// The room took the join.
    Hello {
        /// The number of the file's newest version.
        seq: u64,
        /// The person's role.
        role: Role,
        /// The session's own ID.
        session_id: String,
        /// The person's ID, whose sessions the window leaves out.
        actor_id: String,
    },
    /// The other sessions of the room at the join.
    Snapshot(Vec<Peer>),
    /// A session came or changed; boxed, as its shared positions make it the largest message.
    Presence(Box<Peer>),
    /// The session of this ID left.
    Leave(String),
    /// The room gave the person this role.
    Access(Role),
    /// The person lost access to the file; the room closes the connection next.
    Revoked,
    /// The file's newest version has this number, after an edit, a save or a store of the room.
    Version(u64),
    /// What the window's copy of the shared document lacked (`sync_step_2`).
    Synced {
        /// The file revision from which the room's epoch of the shared document began.
        epoch: u64,
        /// The file's revision now.
        file_revision: u64,
        /// The operations that the copy lacked, as one update: the whole epoch for a copy that
        /// asked with no epoch.
        update: Vec<u8>,
    },
    /// An update of another copy of the shared document.
    Update {
        /// The epoch of the shared document that the update belongs to.
        epoch: u64,
        /// The update.
        update: Vec<u8>,
    },
    /// The room stored the window's updates of these IDs.
    Saved(Vec<String>),
    /// The room saved the shared document as the file's revision `file_revision`.
    Checkpoint {
        /// The epoch of the shared document that the room saved.
        epoch: u64,
        /// The revision that the save made.
        file_revision: u64,
    },
    /// A whole file replaced the document, and the shared document's new epoch begins from it.
    EpochReset {
        /// The file revision from which the new epoch begins.
        epoch: u64,
        /// The file's revision now.
        file_revision: u64,
    },
    /// The room keeps no shared document, so the window saves whole files.
    NoSharedDocument,
    /// A message that the client does not need, such as the answer to a ping.
    Other,
}

impl RoomMessage {
    /// Whether the message is one of the shared document.
    #[must_use]
    pub(super) const fn is_shared(&self) -> bool {
        matches!(
            self,
            Self::Synced { .. }
                | Self::Update { .. }
                | Self::Saved(_)
                | Self::Checkpoint { .. }
                | Self::EpochReset { .. }
                | Self::NoSharedDocument
        )
    }
}

/// The message of the room's text `text`.
///
/// # Errors
///
/// The text is no JSON object with a type, a message of presence names another schema version,
/// a message lacks a field that its type needs, or the room answered with an error.
pub(super) fn parse_message(text: &str) -> Result<RoomMessage, String> {
    let mut value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| "a message with no type".to_owned())?
        .to_owned();
    let presence = matches!(
        kind.as_str(),
        "hello" | "presence_snapshot" | "presence" | "presence_leave"
    );
    if presence && value.get("schema_version").and_then(Value::as_u64) != Some(SCHEMA_VERSION) {
        return Err(format!("a {kind} message of another schema version"));
    }
    let mut take = |name: &str| value.get_mut(name).map_or(Value::Null, Value::take);
    let text_of = |value: &Value, name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("a {kind} message with no {name}"))
    };
    Ok(match kind.as_str() {
        "hello" => {
            let hello: WireHello =
                serde_json::from_value(value).map_err(|error| format!("a wrong hello: {error}"))?;
            RoomMessage::Hello {
                seq: hello.seq,
                role: room_role(&hello.role),
                session_id: hello.session_id,
                actor_id: hello.actor_id,
            }
        }
        "presence_snapshot" => RoomMessage::Snapshot(peers_of(take("sessions"))),
        "presence" => RoomMessage::Presence(Box::new(
            peer_of(take("session")).map_err(|error| format!("a wrong session: {error}"))?,
        )),
        "presence_leave" => RoomMessage::Leave(text_of(&value, "session_id")?),
        "access" => RoomMessage::Access(room_role(&text_of(&value, "role")?)),
        "revoked" => RoomMessage::Revoked,
        "ops" | "snapshot" | "state" => RoomMessage::Version(
            value
                .get("seq")
                .and_then(Value::as_u64)
                .ok_or_else(|| format!("a {kind} message with no seq"))?,
        ),
        "sync_step_2" | "update" | "saved" | "checkpoint" | "epoch_reset" => {
            shared_message(&kind, &value)?
        }
        "error" if value.get("code").and_then(Value::as_str) == Some(NO_SHARED_DOCUMENT) => {
            RoomMessage::NoSharedDocument
        }
        "error" => {
            return Err(format!(
                "the room answered with an error: {}",
                text_of(&value, "message")?
            ));
        }
        _ => RoomMessage::Other,
    })
}

/// The message of the shared document of the type `kind` that `value` holds.
///
/// # Errors
///
/// The message names another schema version, or lacks a field that its type needs.
fn shared_message(kind: &str, value: &Value) -> Result<RoomMessage, String> {
    if value.get("schema_version").and_then(Value::as_u64) != Some(SHARED_SCHEMA_VERSION) {
        return Err(format!("a {kind} message of another schema version"));
    }
    let revision = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("a {kind} message with no {name}"))
    };
    let bytes = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .and_then(|text| STANDARD.decode(text).ok())
            .ok_or_else(|| format!("a {kind} message with no {name} in base64"))
    };
    Ok(match kind {
        "sync_step_2" => {
            // The room's state vector is for a copy that sends what the room lacks; the window
            // sends again each update that the room has not stored instead.
            bytes("state_vector")?;
            RoomMessage::Synced {
                epoch: revision("base_file_revision")?,
                file_revision: revision("file_revision")?,
                update: bytes("update")?,
            }
        }
        "update" => RoomMessage::Update {
            epoch: revision("base_file_revision")?,
            update: bytes("update")?,
        },
        "saved" => RoomMessage::Saved(
            value
                .get("ids")
                .cloned()
                .and_then(|ids| serde_json::from_value(ids).ok())
                .ok_or_else(|| "a saved message with no list of IDs".to_owned())?,
        ),
        "checkpoint" => RoomMessage::Checkpoint {
            epoch: revision("base_file_revision")?,
            file_revision: revision("file_revision")?,
        },
        _ => RoomMessage::EpochReset {
            epoch: revision("base_file_revision")?,
            file_revision: revision("file_revision")?,
        },
    })
}

/// The client's `sync_step_1`: what its copy of the shared document of the epoch `epoch` holds,
/// as the state vector `state_vector`. A window with no epoch holds no shared document yet, and
/// asks with the state vector of an empty document for the whole of the room's epoch.
#[must_use]
pub(super) fn sync_message(epoch: Option<u64>, state_vector: &[u8]) -> String {
    json!({
        "type": "sync_step_1",
        "schema_version": SHARED_SCHEMA_VERSION,
        "base_file_revision": epoch,
        "state_vector": STANDARD.encode(state_vector),
    })
    .to_string()
}

/// The client's `update` of the shared document of the epoch `epoch`, which the room's `saved`
/// names by `id`.
#[must_use]
pub(super) fn update_message(epoch: u64, id: &str, update: &[u8]) -> String {
    json!({
        "type": "update",
        "schema_version": SHARED_SCHEMA_VERSION,
        "base_file_revision": epoch,
        "id": id,
        "update": STANDARD.encode(update),
    })
    .to_string()
}

/// The client's `presence` message: the reader's selection and the first line of the view
/// `local` as positions of the version `seq`, each with its shared position or `null`, none of
/// them with no version, and whether the person acted (`active`) or the window only says its
/// version again.
#[must_use]
pub(super) fn presence_message(seq: Option<u64>, local: &LocalPresence, active: bool) -> String {
    let selection = seq.and(local.selection.as_ref()).map(|selection| {
        json!({
            "anchor": selection.anchor,
            "focus": selection.focus,
            "focus_line_end": selection.focus_line_end,
            "anchor_cursor": base64_of(selection.anchor_cursor.as_ref()),
            "focus_cursor": base64_of(selection.focus_cursor.as_ref()),
        })
    });
    let view_top = seq.and(local.view_top);
    json!({
        "type": "presence",
        "schema_version": SCHEMA_VERSION,
        "file_seq": seq,
        "selection": selection,
        "view_top": view_top,
        "view_top_cursor": view_top.and(base64_of(local.view_top_cursor.as_ref())),
        "active": active,
    })
    .to_string()
}

/// A shared position as its standard base64, none for none.
fn base64_of(shared: Option<&SharedPosition>) -> Option<String> {
    shared.map(SharedPosition::to_base64)
}

/// The other sessions of the room as the window knows them, in the order in which they came,
/// without the sessions of the reader's own person: the reader's own avatar is the account's
/// control, and their other windows and tabs draw no caret here.
#[derive(Debug, Default)]
pub(super) struct RoomPeople {
    /// The reader's person, whom the hello names.
    own_actor: Option<String>,
    /// Each other session, with the time of its last action on [`crate::latency::now_ms`].
    sessions: Vec<(Peer, f64)>,
}

impl RoomPeople {
    /// Starts again after a hello for the person `actor_id`; the room's snapshot follows.
    pub(super) fn greet(&mut self, actor_id: String) {
        self.own_actor = Some(actor_id);
        self.sessions.clear();
    }

    /// Forgets every session, as when the connection broke.
    pub(super) fn clear(&mut self) {
        self.sessions.clear();
    }

    /// Takes the room's snapshot `peers`, heard at `now`, in place of the sessions.
    pub(super) fn take_snapshot(&mut self, peers: Vec<Peer>, now: f64) {
        self.sessions.clear();
        for peer in peers {
            self.take(peer, now);
        }
    }

    /// Takes the session `peer`, heard at `now`: a new one goes to the end, and a known one
    /// changes in its place.
    pub(super) fn take(&mut self, peer: Peer, now: f64) {
        if self.own_actor.as_deref() == Some(peer.actor_id.as_str()) {
            return;
        }
        let active_at = now - peer.inactive_ms;
        match self
            .sessions
            .iter_mut()
            .find(|(known, _)| known.session_id == peer.session_id)
        {
            Some(known) => *known = (peer, active_at),
            None => self.sessions.push((peer, active_at)),
        }
    }

    /// Forgets the session `session_id`, which left.
    pub(super) fn leave(&mut self, session_id: &str) {
        self.sessions
            .retain(|(peer, _)| peer.session_id != session_id);
    }

    /// The sessions for the view at `now`, each named by `name`: the positions only of the
    /// sessions that share them in the version `shown`, which the window shows with nothing
    /// unsaved, and none while it shows no such version.
    #[must_use]
    pub(super) fn presences(
        &self,
        shown: Option<u64>,
        now: f64,
        name: impl Fn(&PeerName) -> String,
    ) -> Vec<Presence> {
        self.sessions
            .iter()
            .map(|(peer, active_at)| {
                let located = shown.is_some() && peer.file_seq == shown;
                Presence {
                    session_id: peer.session_id.clone(),
                    actor_id: peer.actor_id.clone(),
                    display_name: name(&peer.name),
                    email: None,
                    avatar_url: peer.avatar_url.clone(),
                    color_rgb: peer.color_rgb,
                    role: peer.role,
                    kind: peer.kind,
                    selection: peer.selection.clone().filter(|_| located),
                    view_top: peer.view_top.filter(|_| located),
                    view_top_cursor: peer.view_top_cursor.clone().filter(|_| located),
                    inactive_ms: now - active_at,
                }
            })
            .collect()
    }
}

/// Why the connection to the room stopped for good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RoomEnd {
    /// The person lost access to the file.
    Revoked,
    /// The site refused the account's session.
    SessionEnded,
    /// The room refused the join with this HTTP status, as for a file that is no Word document.
    Refused(u16),
    /// The room's address cannot take a connection.
    WrongAddress,
}

/// What the connection tells the window.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum RoomEvent {
    /// A message of the room.
    Heard(RoomMessage),
    /// The connection broke or could not open; the client joins again after a wait.
    Lost,
    /// The room refused the join with this HTTP status because the file is not available to the
    /// person, as when they lost access to it while the connection was away; the client joins
    /// again after a wait, and the window asks the site whether the file is gone.
    Unavailable(u16),
    /// The connection stopped for good.
    Ended(RoomEnd),
}

/// The window's end of the connection to a room, which runs on a thread of its own. It sends the
/// texts that the window gives it while the connection is open, and the thread closes the
/// connection and ends once the link is dropped.
#[derive(Debug)]
pub(super) struct RoomLink {
    outbox: Sender<String>,
}

impl RoomLink {
    /// Joins the room at `url` with the session `token` on a new thread, which puts what it hears
    /// in `events` and joins again after each break, with the waits of `times`.
    pub(super) fn open(
        url: String,
        token: &SessionToken,
        times: RoomTimes,
        events: Sender<RoomEvent>,
    ) -> Self {
        let (outbox, queued) = mpsc::channel();
        let bearer = format!("Bearer {}", token.expose());
        let spawned = thread::Builder::new()
            .name("live-room".to_owned())
            .spawn(move || run_link(&url, &bearer, times, &queued, &events));
        if let Err(error) = spawned {
            log_error(&format!("the live room did not start: {error}"));
        }
        Self { outbox }
    }

    /// Sends `text` while the connection is open. A text that comes while it is away is dropped:
    /// the window sends its state again after the next hello.
    pub(super) fn send(&self, text: String) {
        // The thread ended only for good, and the window hears why.
        let _ = self.outbox.send(text);
    }
}

/// How a connection of a link ended.
enum Stop {
    /// The window dropped its link.
    Dropped,
    /// The connection stopped for good.
    Ended(RoomEnd),
    /// The room refused the join with this HTTP status, as for a file that is not available to
    /// the person.
    Unavailable(u16),
    /// The connection broke, for this reason.
    Lost(String),
}

/// The thread of a link: joins, reads and sends until the window drops its link or the room ends
/// the connection for good, and joins again after each break.
fn run_link(
    url: &str,
    bearer: &str,
    times: RoomTimes,
    outbox: &Receiver<String>,
    events: &Sender<RoomEvent>,
) {
    let mut waits = Waits::new(times);
    loop {
        let stop = match websocket::connect(url, &[("Authorization", bearer)], times.read_wait) {
            Ok(socket) => Connection {
                socket,
                times,
                outbox,
                events,
                waits: &mut waits,
            }
            .run(),
            Err(error) => stop_of_refusal(error),
        };
        let event = match stop {
            Stop::Dropped => return,
            Stop::Ended(end) => {
                let _ = events.send(RoomEvent::Ended(end));
                return;
            }
            Stop::Unavailable(status) => RoomEvent::Unavailable(status),
            Stop::Lost(why) => {
                log_error(&format!("the live room connection stopped: {why}"));
                RoomEvent::Lost
            }
        };
        if events.send(event).is_err() || !wait_out(waits.next(), outbox) {
            return;
        }
    }
}

/// How a join that failed with `error` stops: for good when the site refused the session or the
/// room refused the file, and with a join again after a wait for anything else, also when the
/// room said that the file is not available to the person, which a check of the window confirms
/// or not.
fn stop_of_refusal(error: WsError) -> Stop {
    match error {
        WsError::Refused(401) => Stop::Ended(RoomEnd::SessionEnded),
        WsError::Refused(400) => Stop::Ended(RoomEnd::Refused(400)),
        WsError::Refused(status @ (403 | 404)) => Stop::Unavailable(status),
        WsError::Address(_) => Stop::Ended(RoomEnd::WrongAddress),
        error => Stop::Lost(error.to_string()),
    }
}

/// Waits `wait`, dropping what the window queued meanwhile; false when the window dropped its
/// link.
fn wait_out(wait: Duration, outbox: &Receiver<String>) -> bool {
    let end = Instant::now() + wait;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match outbox.recv_timeout(left) {
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => return true,
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// The waits before a join again: the first wait, doubled after each join that fails up to the
/// longest wait, and the first wait again after a hello.
struct Waits {
    next: Duration,
    times: RoomTimes,
}

impl Waits {
    fn new(times: RoomTimes) -> Self {
        Self {
            next: times.first_wait,
            times,
        }
    }

    /// The wait before the next join.
    fn next(&mut self) -> Duration {
        let wait = self.next;
        self.next = wait.saturating_mul(2).min(self.times.most_wait);
        wait
    }

    /// Starts the waits again, after a join that the room took.
    fn reset(&mut self) {
        self.next = self.times.first_wait;
    }
}

/// One open connection of a link.
struct Connection<'a> {
    socket: WebSocket,
    times: RoomTimes,
    outbox: &'a Receiver<String>,
    events: &'a Sender<RoomEvent>,
    waits: &'a mut Waits,
}

impl Connection<'_> {
    /// Reads and sends until the connection ends.
    fn run(mut self) -> Stop {
        let mut heard_at = Instant::now();
        let mut pinged = false;
        loop {
            match self.socket.read() {
                Ok(Some(message)) => {
                    heard_at = Instant::now();
                    pinged = false;
                    if let Some(stop) = self.take(message) {
                        return stop;
                    }
                }
                Ok(None) => {}
                Err(error) => return Stop::Lost(error.to_string()),
            }
            if let Some(stop) = self.send_queued() {
                return stop;
            }
            let quiet = heard_at.elapsed();
            if quiet >= self.times.dead_after {
                return Stop::Lost("the room stopped answering".to_owned());
            }
            if quiet >= self.times.ping_after && !pinged {
                if let Err(error) = self.socket.send_text(PING) {
                    return Stop::Lost(error.to_string());
                }
                pinged = true;
            }
        }
    }

    /// Takes the room's message `message`, and says how the connection stops when it does.
    fn take(&mut self, message: Message) -> Option<Stop> {
        let text = match message {
            Message::Text(text) => text,
            Message::Binary(_) => return None,
            Message::Close {
                code: Some(ACCESS_REVOKED_CODE),
                ..
            } => return Some(Stop::Ended(RoomEnd::Revoked)),
            Message::Close { code, reason } => {
                return Some(Stop::Lost(format!(
                    "the room closed the connection with {code:?} {reason}"
                )));
            }
        };
        match parse_message(&text) {
            Ok(RoomMessage::Revoked) => {
                let _ = self.socket.close(CLOSE_NORMAL, "access_revoked");
                Some(Stop::Ended(RoomEnd::Revoked))
            }
            Ok(message) => {
                if matches!(message, RoomMessage::Hello { .. }) {
                    self.waits.reset();
                }
                if self.events.send(RoomEvent::Heard(message)).is_err() {
                    let _ = self.socket.close(CLOSE_NORMAL, "closed");
                    return Some(Stop::Dropped);
                }
                None
            }
            Err(error) => {
                log_error(&format!(
                    "the live room sent what F-Office cannot read: {error}"
                ));
                None
            }
        }
    }

    /// Sends what the window queued, and says how the connection stops when it does.
    fn send_queued(&mut self) -> Option<Stop> {
        loop {
            match self.outbox.try_recv() {
                Ok(text) => {
                    if let Err(error) = self.socket.send_text(&text) {
                        return Some(Stop::Lost(error.to_string()));
                    }
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    let _ = self.socket.close(CLOSE_NORMAL, "closed");
                    return Some(Stop::Dropped);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::{
        PeerName, RoomEnd, RoomEvent, RoomLink, RoomMessage, RoomPeople, RoomTimes, Waits,
        can_edit, parse_message, presence_message, room_address, room_role, sync_message,
        update_message,
    };
    use crate::host::desktop::auth::{AppOrigin, SessionToken};
    use crate::host::desktop::ipc::CloudHandle;
    use crate::host::desktop::websocket::tests::{
        ServerReader, accept_handshake, read_request_head, server_text,
    };
    use crate::host::desktop::websocket::{Opcode, close_of, encode_frame};
    use crate::presence::{
        ActorKind, LocalPresence, Role, SHARED_POSITION_BASE64_MOST, SharedPosition,
        SharedSelection,
    };

    /// The times of a test: short reads, waits that a test sees, and no ping or break unless a
    /// test asks for one.
    const FAST: RoomTimes = RoomTimes {
        read_wait: Duration::from_millis(5),
        poll: Duration::from_millis(5),
        ping_after: Duration::from_secs(60),
        dead_after: Duration::from_secs(120),
        first_wait: Duration::from_millis(20),
        most_wait: Duration::from_millis(80),
    };

    /// The longest real time that a step of a test may take.
    const STEP: Duration = Duration::from_secs(5);

    fn token() -> SessionToken {
        SessionToken::parse(&format!("fo_sess_{}", "a".repeat(43))).expect("a token")
    }

    /// A session as the room sends it, of the person `actor` on the version `seq`.
    fn session(id: &str, actor: &str, seq: Option<u64>) -> Value {
        json!({
            "session_id": id,
            "actor_id": actor,
            "display_name": "Grace",
            "guest_number": null,
            "avatar_url": "https://photos.example/grace.png",
            "color_rgb": 0x0000_78d4,
            "file_seq": seq,
            "selection": { "anchor": 2, "focus": 5, "focus_line_end": true },
            "view_top": 1,
            "role": "editor",
            "is_agent": false,
            "inactive_ms": 250,
        })
    }

    fn hello(actor: &str, role: &str) -> String {
        json!({
            "type": "hello",
            "schema_version": 1,
            "seq": 3,
            "role": role,
            "session_id": "session-1",
            "actor_id": actor,
            "color_rgb": 0x00d1_3438,
        })
        .to_string()
    }

    fn peer(id: &str, actor: &str, seq: Option<u64>) -> super::Peer {
        match parse_message(
            &json!({ "type": "presence", "schema_version": 1,
            "session": session(id, actor, seq) })
            .to_string(),
        ) {
            Ok(RoomMessage::Presence(peer)) => *peer,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_rooms_messages_read_as_what_the_window_needs() {
        assert_eq!(
            parse_message(&hello("user-1", "manager")),
            Ok(RoomMessage::Hello {
                seq: 3,
                role: Role::Owner,
                session_id: "session-1".to_owned(),
                actor_id: "user-1".to_owned(),
            })
        );
        let grace = peer("session-2", "user-2", Some(3));
        assert_eq!(grace.name, PeerName::Named("Grace".to_owned()));
        assert_eq!(grace.role, Role::Editor);
        assert_eq!(grace.kind, ActorKind::Person);
        assert_eq!(grace.color_rgb, 0x0000_78d4);
        assert_eq!(
            grace.selection,
            Some(SharedSelection {
                anchor: 2,
                focus: 5,
                focus_line_end: true,
                anchor_cursor: None,
                focus_cursor: None,
            })
        );
        assert_eq!((grace.file_seq, grace.view_top), (Some(3), Some(1)));
        assert_eq!(grace.view_top_cursor, None);

        // A snapshot leaves out a session that the client cannot read.
        let snapshot = json!({ "type": "presence_snapshot", "schema_version": 1,
            "sessions": [session("session-2", "user-2", Some(3)), { "session_id": "x" }] });
        assert_eq!(
            parse_message(&snapshot.to_string()),
            Ok(RoomMessage::Snapshot(vec![grace]))
        );
        let leave = json!({ "type": "presence_leave", "schema_version": 1, "session_id": "s" });
        assert_eq!(
            parse_message(&leave.to_string()),
            Ok(RoomMessage::Leave("s".to_owned()))
        );
        assert_eq!(
            parse_message(r#"{"type":"access","role":"commenter"}"#),
            Ok(RoomMessage::Access(Role::Commenter))
        );
        assert_eq!(
            parse_message(r#"{"type":"revoked"}"#),
            Ok(RoomMessage::Revoked)
        );
        for kind in ["ops", "snapshot", "state"] {
            let text = json!({ "type": kind, "seq": 7, "actor": "a", "count": 1, "revision": 2 });
            assert_eq!(
                parse_message(&text.to_string()),
                Ok(RoomMessage::Version(7)),
                "{kind}"
            );
        }
        assert_eq!(parse_message(r#"{"type":"pong"}"#), Ok(RoomMessage::Other));

        // What the client cannot take is an error, and so is the room's own error.
        for wrong in [
            r#"{"type":"error","message":"rate_limited"}"#.to_owned(),
            hello("user-1", "editor").replace("\"schema_version\":1", "\"schema_version\":2"),
            json!({ "type": "presence", "session": session("s", "u", None) }).to_string(),
            r#"{"type":"presence","schema_version":1,"session":{"session_id":"s"}}"#.to_owned(),
            r#"{"type":"ops"}"#.to_owned(),
            r#"{"type":"access"}"#.to_owned(),
            r#"{"seq":1}"#.to_owned(),
            "[]".to_owned(),
            "no JSON".to_owned(),
        ] {
            assert!(parse_message(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_shared_documents_messages_carry_their_bytes_in_base64() {
        let read = |value: Value| parse_message(&value.to_string());
        assert_eq!(
            read(
                json!({ "type": "sync_step_2", "schema_version": 1, "base_file_revision": 4,
                "file_revision": 6, "update": "AQID", "state_vector": "" })
            ),
            Ok(RoomMessage::Synced {
                epoch: 4,
                file_revision: 6,
                update: vec![1, 2, 3],
            })
        );
        assert_eq!(
            read(
                json!({ "type": "update", "schema_version": 1, "base_file_revision": 4,
                "update": "/w==", "actor_type": "human", "actor_id": "user-2" })
            ),
            Ok(RoomMessage::Update {
                epoch: 4,
                update: vec![0xff],
            })
        );
        assert_eq!(
            read(json!({ "type": "saved", "schema_version": 1, "ids": ["a", "b"] })),
            Ok(RoomMessage::Saved(vec!["a".to_owned(), "b".to_owned()]))
        );
        assert_eq!(
            read(
                json!({ "type": "checkpoint", "schema_version": 1, "base_file_revision": 4,
                "file_revision": 7 })
            ),
            Ok(RoomMessage::Checkpoint {
                epoch: 4,
                file_revision: 7,
            })
        );
        assert_eq!(
            read(
                json!({ "type": "epoch_reset", "schema_version": 1, "base_file_revision": 8,
                "file_revision": 8 })
            ),
            Ok(RoomMessage::EpochReset {
                epoch: 8,
                file_revision: 8,
            })
        );
        assert_eq!(
            read(json!({ "type": "error", "code": "crdt_unavailable", "message": "none" })),
            Ok(RoomMessage::NoSharedDocument)
        );
        for wrong in [
            json!({ "type": "update", "schema_version": 2, "base_file_revision": 4,
                "update": "AQID" }),
            json!({ "type": "update", "schema_version": 1, "update": "AQID" }),
            json!({ "type": "update", "schema_version": 1, "base_file_revision": 4,
                "update": "not base64!" }),
            json!({ "type": "sync_step_2", "schema_version": 1, "base_file_revision": 4,
                "file_revision": 6, "update": "AQID" }),
            json!({ "type": "saved", "schema_version": 1, "ids": [1] }),
            json!({ "type": "epoch_reset", "schema_version": 1, "base_file_revision": 8 }),
            json!({ "type": "error", "code": "read_only", "message": "You can only view." }),
        ] {
            assert!(read(wrong.clone()).is_err(), "{wrong}");
        }

        let ask: Value = serde_json::from_str(&sync_message(None, &[0, 9])).expect("JSON");
        assert_eq!(
            ask,
            json!({ "type": "sync_step_1", "schema_version": 1, "base_file_revision": null,
                "state_vector": "AAk=" })
        );
        let sent: Value =
            serde_json::from_str(&update_message(4, "id-1", &[1, 2, 3])).expect("JSON");
        assert_eq!(
            sent,
            json!({ "type": "update", "schema_version": 1, "base_file_revision": 4,
                "id": "id-1", "update": "AQID" })
        );
    }

    #[test]
    fn a_session_is_named_by_its_name_its_guest_number_or_neither() {
        let named = |name: Value, guest: Value| {
            let mut value = session("s", "u", None);
            value["display_name"] = name;
            value["guest_number"] = guest;
            let text = json!({ "type": "presence", "schema_version": 1, "session": value });
            match parse_message(&text.to_string()) {
                Ok(RoomMessage::Presence(peer)) => peer.name,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            named(json!("Grace"), json!(2)),
            PeerName::Named("Grace".to_owned())
        );
        assert_eq!(named(json!(null), json!(2)), PeerName::Guest(2));
        assert_eq!(named(json!("  "), json!(null)), PeerName::Unnamed);

        // Only an https photo loads, and a color above 0xFFFFFF is no color.
        let mut value = session("s", "u", None);
        value["avatar_url"] = json!("http://photos.example/grace.png");
        let text = json!({ "type": "presence", "schema_version": 1, "session": value });
        match parse_message(&text.to_string()) {
            Ok(RoomMessage::Presence(peer)) => assert_eq!(peer.avatar_url, None),
            other => panic!("{other:?}"),
        }
        value["color_rgb"] = json!(0x0100_0000);
        let text = json!({ "type": "presence", "schema_version": 1, "session": value });
        assert!(parse_message(&text.to_string()).is_err());
    }

    #[test]
    fn roles_map_to_the_editors_and_only_editors_and_owners_save() {
        assert_eq!(room_role("manager"), Role::Owner);
        assert_eq!(room_role("editor"), Role::Editor);
        assert_eq!(room_role("commenter"), Role::Commenter);
        assert_eq!(room_role("viewer"), Role::Viewer);
        assert_eq!(room_role("someone new"), Role::Viewer);
        assert!(can_edit(Role::Owner) && can_edit(Role::Editor));
        assert!(!can_edit(Role::Commenter) && !can_edit(Role::Viewer));
    }

    #[test]
    fn the_room_of_a_file_is_at_its_ws_address() {
        let handle = CloudHandle::parse("PlanPlanPlanPlanPlan01").expect("a handle");
        let site = AppOrigin::parse("https://docs.example").expect("an origin");
        assert_eq!(
            room_address(&site, &handle),
            "wss://docs.example/api/files/PlanPlanPlanPlanPlan01/ws"
        );
        let local = AppOrigin::parse("http://127.0.0.1:8787").expect("an origin");
        assert_eq!(
            room_address(&local, &handle),
            "ws://127.0.0.1:8787/api/files/PlanPlanPlanPlanPlan01/ws"
        );
    }

    /// A session's places carry their shared positions in base64; a text that is no shared
    /// position leaves its place the offset alone, and a view top's shared position goes with
    /// the view top.
    #[test]
    fn a_session_carries_the_shared_positions_of_its_places() {
        let read = |session: Value| match parse_message(
            &json!({ "type": "presence", "schema_version": 1, "session": session }).to_string(),
        ) {
            Ok(RoomMessage::Presence(peer)) => *peer,
            other => panic!("{other:?}"),
        };
        let mut value = session("session-2", "user-2", Some(3));
        value["selection"]["anchor_cursor"] = json!("AAEC");
        value["selection"]["focus_cursor"] = json!("BAUG");
        value["view_top_cursor"] = json!("Bwg=");
        let grace = read(value.clone());
        let selection = grace.selection.expect("a selection");
        assert_eq!(
            selection.anchor_cursor,
            Some(SharedPosition::new(vec![0, 1, 2]))
        );
        assert_eq!(
            selection.focus_cursor,
            Some(SharedPosition::new(vec![4, 5, 6]))
        );
        assert_eq!(grace.view_top_cursor, Some(SharedPosition::new(vec![7, 8])));

        value["selection"]["anchor_cursor"] = json!("not base64!");
        value["selection"]["focus_cursor"] = json!("A".repeat(SHARED_POSITION_BASE64_MOST + 4));
        value["view_top"] = Value::Null;
        let lost = read(value.clone());
        let selection = lost.selection.expect("the selection stays");
        assert_eq!((selection.anchor, selection.focus), (2, 5));
        assert_eq!(
            (selection.anchor_cursor, selection.focus_cursor),
            (None, None)
        );
        assert_eq!((lost.view_top, lost.view_top_cursor), (None, None));

        // A shared position that is no text is a wrong session, which the client leaves out.
        value["view_top_cursor"] = json!(7);
        let snapshot = json!({ "type": "presence_snapshot", "schema_version": 1,
            "sessions": [value] });
        assert_eq!(
            parse_message(&snapshot.to_string()),
            Ok(RoomMessage::Snapshot(Vec::new()))
        );
    }

    #[test]
    fn a_presence_carries_positions_only_with_a_version() {
        let mut local = LocalPresence {
            selection: Some(SharedSelection {
                focus: 9,
                focus_line_end: true,
                ..SharedSelection::caret(4)
            }),
            view_top: Some(2),
            view_top_cursor: None,
        };
        let sent: Value =
            serde_json::from_str(&presence_message(Some(6), &local, true)).expect("JSON");
        assert_eq!(
            sent,
            json!({ "type": "presence", "schema_version": 1, "file_seq": 6,
                "selection": { "anchor": 4, "focus": 9, "focus_line_end": true,
                    "anchor_cursor": null, "focus_cursor": null },
                "view_top": 2, "view_top_cursor": null, "active": true })
        );
        // In a room that keeps a shared document, each place carries its shared position.
        if let Some(selection) = &mut local.selection {
            selection.anchor_cursor = Some(SharedPosition::new(vec![0, 1, 2]));
            selection.focus_cursor = Some(SharedPosition::new(vec![4, 5, 6]));
        }
        local.view_top_cursor = Some(SharedPosition::new(vec![7, 8]));
        let shared: Value =
            serde_json::from_str(&presence_message(Some(6), &local, true)).expect("JSON");
        assert_eq!(
            shared,
            json!({ "type": "presence", "schema_version": 1, "file_seq": 6,
                "selection": { "anchor": 4, "focus": 9, "focus_line_end": true,
                    "anchor_cursor": "AAEC", "focus_cursor": "BAUG" },
                "view_top": 2, "view_top_cursor": "Bwg=", "active": true })
        );
        let away: Value =
            serde_json::from_str(&presence_message(None, &local, false)).expect("JSON");
        assert_eq!(
            away,
            json!({ "type": "presence", "schema_version": 1, "file_seq": null,
                "selection": null, "view_top": null, "view_top_cursor": null,
                "active": false })
        );
        // The room's own message of the session reads back as the places that the window gave.
        let mut session = session("session-2", "user-2", Some(6));
        session["selection"] = shared["selection"].clone();
        session["view_top"] = shared["view_top"].clone();
        session["view_top_cursor"] = shared["view_top_cursor"].clone();
        let back = match parse_message(
            &json!({ "type": "presence", "schema_version": 1, "session": session }).to_string(),
        ) {
            Ok(RoomMessage::Presence(peer)) => *peer,
            other => panic!("{other:?}"),
        };
        assert_eq!(back.selection, local.selection);
        assert_eq!(
            (back.view_top, back.view_top_cursor),
            (local.view_top, local.view_top_cursor)
        );
    }

    #[test]
    fn the_people_leave_out_the_readers_person_and_draw_positions_of_the_shown_version() {
        let name = |name: &PeerName| match name {
            PeerName::Named(name) => name.clone(),
            PeerName::Guest(number) => format!("guest {number}"),
            PeerName::Unnamed => "unnamed".to_owned(),
        };
        let ids = |people: &RoomPeople, shown| {
            people
                .presences(shown, 2_000.0, name)
                .into_iter()
                .map(|presence| (presence.session_id, presence.selection.is_some()))
                .collect::<Vec<_>>()
        };
        let mut people = RoomPeople::default();
        people.greet("user-1".to_owned());
        people.take_snapshot(
            vec![
                peer("session-2", "user-2", Some(4)),
                peer("session-3", "user-1", Some(4)),
                peer("session-4", "user-3", Some(3)),
            ],
            1_000.0,
        );
        // The reader's other session is left out, and a session of another version shows no
        // caret; while the window shows no version, nobody does.
        assert_eq!(
            ids(&people, Some(4)),
            [
                ("session-2".to_owned(), true),
                ("session-4".to_owned(), false)
            ]
        );
        assert!(ids(&people, None).iter().all(|(_, located)| !located));
        let first = people.presences(Some(4), 2_000.0, name).remove(0);
        assert_eq!(first.display_name, "Grace");
        assert_eq!(first.view_top, Some(1));
        assert!(
            (first.inactive_ms - 1_250.0).abs() < 1e-9,
            "{}",
            first.inactive_ms
        );

        // A change stays in its place, a new session goes to the end, and a leave takes it out.
        people.take(peer("session-2", "user-2", Some(3)), 1_500.0);
        people.take(peer("session-5", "user-4", Some(4)), 1_500.0);
        assert_eq!(
            ids(&people, Some(4)),
            [
                ("session-2".to_owned(), false),
                ("session-4".to_owned(), false),
                ("session-5".to_owned(), true)
            ]
        );
        people.leave("session-4");
        people.take(peer("session-6", "user-1", Some(4)), 1_500.0);
        assert_eq!(ids(&people, Some(4)).len(), 2);
        people.clear();
        assert!(ids(&people, Some(4)).is_empty());
    }

    #[test]
    fn the_waits_double_up_to_the_longest_and_start_again_after_a_hello() {
        let mut waits = Waits::new(FAST);
        let ms = |wait: Duration| wait.as_millis();
        assert_eq!(
            [waits.next(), waits.next(), waits.next(), waits.next()].map(ms),
            [20, 40, 80, 80]
        );
        waits.reset();
        assert_eq!(ms(waits.next()), 20);
    }

    /// A room on the loopback, and the address of its file.
    fn room() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        (
            listener,
            format!("ws://{address}/api/files/PlanPlanPlanPlanPlan01/ws"),
        )
    }

    /// Takes the next join of `listener`.
    fn join(listener: &TcpListener) -> (TcpStream, String) {
        let (mut stream, _) = listener.accept().expect("a join");
        let head = accept_handshake(&mut stream);
        (stream, head)
    }

    /// Answers the next join of `listener` with the HTTP status line `status`.
    fn refuse(listener: &TcpListener, status: &str) {
        let (mut stream, _) = listener.accept().expect("a join");
        read_request_head(&mut stream);
        let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n");
        stream.write_all(answer.as_bytes()).expect("answer");
    }

    fn event(events: &Receiver<RoomEvent>) -> RoomEvent {
        events.recv_timeout(STEP).expect("an event")
    }

    /// The client's next frame of a text or a close, as JSON or as the close's code.
    fn frame(reader: &mut ServerReader, stream: &mut TcpStream) -> Result<Value, Option<u16>> {
        loop {
            let frame = reader.next(stream).expect("a frame");
            match frame.opcode {
                Opcode::Text => return Ok(serde_json::from_slice(&frame.payload).expect("JSON")),
                Opcode::Close => return Err(close_of(&frame.payload).expect("a close").0),
                _ => {}
            }
        }
    }

    /// The thread of a link ended, with no event left.
    fn ended(events: &Receiver<RoomEvent>) {
        assert_eq!(
            events.recv_timeout(STEP),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_link_joins_with_the_bearer_tells_what_it_hears_and_sends_what_the_window_queues() {
        let (listener, url) = room();
        let (events, heard) = mpsc::channel();
        let link = RoomLink::open(url, &token(), FAST, events);
        let (mut stream, head) = join(&listener);
        assert!(head.starts_with("GET /api/files/PlanPlanPlanPlanPlan01/ws HTTP/1.1\r\n"));
        let bearer = format!("Authorization: Bearer {}\r\n", token().expose());
        assert!(head.contains(&bearer));

        stream
            .write_all(&server_text(&hello("user-1", "editor")))
            .expect("hello");
        assert!(matches!(
            event(&heard),
            RoomEvent::Heard(RoomMessage::Hello {
                seq: 3,
                role: Role::Editor,
                ..
            })
        ));
        let sent = presence_message(Some(3), &LocalPresence::default(), true);
        link.send(sent.clone());
        let mut reader = ServerReader::new();
        let expected: Value = serde_json::from_str(&sent).expect("JSON");
        assert_eq!(frame(&mut reader, &mut stream), Ok(expected));

        // A dropped link closes its connection as a normal close, and its thread ends.
        drop(link);
        assert_eq!(frame(&mut reader, &mut stream), Err(Some(1000)));
        ended(&heard);
    }

    #[test]
    fn a_link_joins_again_after_each_break_and_a_revocation_ends_it() {
        let (listener, url) = room();
        let (events, heard) = mpsc::channel();
        let _link = RoomLink::open(url, &token(), FAST, events);

        // The room closes the connection, as when it must read the person's access again.
        let (mut stream, _) = join(&listener);
        stream
            .write_all(&server_text(&hello("user-1", "editor")))
            .expect("hello");
        assert!(matches!(
            event(&heard),
            RoomEvent::Heard(RoomMessage::Hello { .. })
        ));
        let mut close = 1012_u16.to_be_bytes().to_vec();
        close.extend_from_slice(b"access_unread");
        stream
            .write_all(&encode_frame(Opcode::Close, &close, None))
            .expect("close");
        assert_eq!(event(&heard), RoomEvent::Lost);

        // The network drops the next connection with no close.
        let (stream, _) = join(&listener);
        drop(stream);
        assert_eq!(event(&heard), RoomEvent::Lost);

        // The person loses access: the client closes, and the link ends for good.
        let (mut stream, _) = join(&listener);
        stream
            .write_all(&server_text(&hello("user-1", "viewer")))
            .expect("hello");
        assert!(matches!(
            event(&heard),
            RoomEvent::Heard(RoomMessage::Hello { .. })
        ));
        stream
            .write_all(&server_text(r#"{"type":"revoked"}"#))
            .expect("revoked");
        assert_eq!(event(&heard), RoomEvent::Ended(RoomEnd::Revoked));
        assert_eq!(
            frame(&mut ServerReader::new(), &mut stream),
            Err(Some(1000))
        );
        ended(&heard);
    }

    #[test]
    fn a_quiet_room_gets_a_ping_counts_as_broken_and_a_4403_close_ends_the_link() {
        let (listener, url) = room();
        let (events, heard) = mpsc::channel();
        let times = RoomTimes {
            ping_after: Duration::from_millis(50),
            dead_after: Duration::from_millis(300),
            ..FAST
        };
        let _link = RoomLink::open(url, &token(), times, events);
        let (mut stream, _) = join(&listener);
        let mut reader = ServerReader::new();
        assert_eq!(
            frame(&mut reader, &mut stream),
            Ok(json!({ "type": "ping" }))
        );
        assert_eq!(event(&heard), RoomEvent::Lost);

        // The room's own close with 4403 ends the link as a revocation does.
        let (mut stream, _) = join(&listener);
        let mut close = 4403_u16.to_be_bytes().to_vec();
        close.extend_from_slice(b"access_revoked");
        stream
            .write_all(&encode_frame(Opcode::Close, &close, None))
            .expect("close");
        assert_eq!(event(&heard), RoomEvent::Ended(RoomEnd::Revoked));
        ended(&heard);
    }

    #[test]
    fn a_refused_join_ends_the_link_or_joins_again_by_its_status() {
        let (listener, url) = room();
        let (events, heard) = mpsc::channel();
        let _link = RoomLink::open(url.clone(), &token(), FAST, events);
        refuse(&listener, "503 Service Unavailable");
        assert_eq!(event(&heard), RoomEvent::Lost);
        // A file that is not available to the person: the window hears it, and the link joins
        // again after its wait.
        refuse(&listener, "404 Not Found");
        assert_eq!(event(&heard), RoomEvent::Unavailable(404));
        refuse(&listener, "403 Forbidden");
        assert_eq!(event(&heard), RoomEvent::Unavailable(403));
        refuse(&listener, "400 Bad Request");
        assert_eq!(event(&heard), RoomEvent::Ended(RoomEnd::Refused(400)));
        ended(&heard);

        let (events, heard) = mpsc::channel();
        let _link = RoomLink::open(url, &token(), FAST, events);
        refuse(&listener, "401 Unauthorized");
        assert_eq!(event(&heard), RoomEvent::Ended(RoomEnd::SessionEnded));
        ended(&heard);

        // An address that is no room takes no connection.
        let (events, heard) = mpsc::channel();
        let _link = RoomLink::open("ws://docs.example/ws".to_owned(), &token(), FAST, events);
        assert_eq!(event(&heard), RoomEvent::Ended(RoomEnd::WrongAddress));
        ended(&heard);
    }
}
