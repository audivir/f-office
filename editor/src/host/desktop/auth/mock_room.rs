//! A stand-in for the live rooms of the test site ([`super::mock_site::MockSite`]), as the site's
//! room of a Word file works: it takes the WebSocket joins of `/api/files/<handle>/ws`, greets
//! each with a hello and the room's other sessions, tells the others that it came, and relays
//! each presence, with the time since that session's last action, and each leave to the other
//! sessions of the file. A test changes a person's role, takes their access away, names a new
//! version, or breaks a person's connections.
//!
//! When a test asks for it, the rooms also keep each file's shared document, as the site's room
//! does: a `sync_step_1` gets a `sync_step_2` with what the session's copy lacks, and an update
//! goes on to the other sessions at once and then gets its `saved`, which a test can hold back.
//! A checkpoint saves the shared document as the file's next version, and a whole file that
//! replaces the file begins a new epoch, which every session hears as an `epoch_reset`. Rooms
//! that keep no shared document answer its messages with the error `crdt_unavailable`.

use std::collections::HashMap;
use std::io::Write as _;
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use f_office_docs_collab::CollabDoc;
use serde_json::{Value, json};

use crate::host::desktop::websocket::tests::{ServerReader, server_text};
use crate::host::desktop::websocket::{Opcode, accept_of, encode_frame};

/// The colors that the room gives, in turn.
const COLORS: [u32; 3] = [0x00d1_3438, 0x0000_78d4, 0x005c_2e91];

/// A person who joins a room: the user's ID, their name, and their role on the file.
#[derive(Clone, Debug)]
pub(crate) struct RoomPerson {
    pub(crate) user_id: String,
    pub(crate) name: Option<String>,
    pub(crate) role: String,
}

/// A session of a room.
struct Member {
    session_id: String,
    handle: String,
    person: RoomPerson,
    color: u32,
    /// The end of the connection that the room writes to.
    stream: TcpStream,
    /// What the session shares: its version, its selection and its view.
    shared: Value,
    /// When the session joined or last sent a presence of an action.
    active_at: Instant,
}

impl Member {
    /// The session as the other sessions get it, with the time since its last action as the room
    /// measures it now; a viewer's shares no selection.
    fn view(&self) -> Value {
        let field = |name: &str| self.shared.get(name).cloned().unwrap_or(Value::Null);
        let selection = if self.person.role == "viewer" {
            Value::Null
        } else {
            field("selection")
        };
        json!({
            "session_id": self.session_id,
            "actor_id": self.person.user_id,
            "display_name": self.person.name,
            "guest_number": null,
            "avatar_url": null,
            "color_rgb": self.color,
            "file_seq": field("file_seq"),
            "selection": selection,
            "view_top": field("view_top"),
            "view_top_cursor": field("view_top_cursor"),
            "role": self.person.role,
            "is_agent": false,
            "inactive_ms": u64::try_from(self.active_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    fn send(&mut self, message: &Value) {
        let _ = self.stream.write_all(&server_text(&message.to_string()));
    }

    /// Closes the connection with `code` and `reason`.
    fn close(&mut self, code: u16, reason: &str) {
        let mut payload = code.to_be_bytes().to_vec();
        payload.extend_from_slice(reason.as_bytes());
        let _ = self
            .stream
            .write_all(&encode_frame(Opcode::Close, &payload, None));
    }
}

/// The message of the session `view`.
fn presence_of(view: Value) -> Value {
    json!({ "type": "presence", "schema_version": 1, "session": view })
}

/// The room's error of the kind `code`.
fn error_of(code: &str) -> Value {
    json!({ "type": "error", "code": code, "message": code })
}

/// The shared document of a file's room, in one epoch.
struct SharedDoc {
    /// The file revision from which the epoch began.
    base: u64,
    /// The file's revision now.
    revision: u64,
    doc: CollabDoc,
    /// Whether the document holds updates that no checkpoint saved.
    waiting: bool,
}

impl SharedDoc {
    /// A new epoch, which begins from the file `bytes` at its revision `revision`.
    fn new(bytes: &[u8], revision: u64) -> Self {
        Self {
            base: revision,
            revision,
            doc: CollabDoc::from_docx(bytes).expect("a shared document of the file"),
            waiting: false,
        }
    }

    /// The `epoch_reset` that a session of an older epoch gets.
    fn reset(&self) -> Value {
        json!({
            "type": "epoch_reset",
            "schema_version": 1,
            "base_file_revision": self.base,
            "file_revision": self.revision,
        })
    }
}

/// The bytes of the base64 field `name` of `message`.
fn bytes_of(message: &Value, name: &str) -> Option<Vec<u8>> {
    STANDARD.decode(message.get(name)?.as_str()?).ok()
}

/// The sessions of the rooms, and what each sent.
#[derive(Default)]
pub(crate) struct MockRooms {
    members: Vec<Member>,
    made: usize,
    /// Each message that a session sent, with its person's user ID.
    heard: Vec<(String, Value)>,
    /// The shared document of each file's room, by the file's handle, when the rooms keep them.
    shared: Option<HashMap<String, SharedDoc>>,
    /// Whether the rooms hold back the `saved` of each new update.
    hold_saves: bool,
    /// The held `saved` messages, each with the session that waits for it.
    held: Vec<(String, Value)>,
}

impl MockRooms {
    /// Sends `message` to the sessions of the file `handle` other than `except`.
    fn tell_others(&mut self, except: &str, handle: &str, message: &Value) {
        for member in &mut self.members {
            if member.session_id != except && member.handle == handle {
                member.send(message);
            }
        }
    }

    /// Takes the session `session_id` out, and tells the others that it left.
    fn leave(&mut self, session_id: &str) {
        let Some(at) = self
            .members
            .iter()
            .position(|member| member.session_id == session_id)
        else {
            return;
        };
        let member = self.members.remove(at);
        let message = json!({
            "type": "presence_leave",
            "schema_version": 1,
            "session_id": session_id,
        });
        self.tell_others(session_id, &member.handle, &message);
    }

    /// Takes the message `message` of the session `session_id`.
    fn heard_from(&mut self, session_id: &str, message: Value) {
        let Some(member) = self
            .members
            .iter_mut()
            .find(|member| member.session_id == session_id)
        else {
            return;
        };
        self.heard
            .push((member.person.user_id.clone(), message.clone()));
        match message.get("type").and_then(Value::as_str) {
            Some("ping") => member.send(&json!({ "type": "pong" })),
            Some("presence") => {
                // A presence is an action unless it says that it is none.
                if message.get("active") != Some(&Value::Bool(false)) {
                    member.active_at = Instant::now();
                }
                member.shared = json!({
                    "file_seq": message.get("file_seq"),
                    "selection": message.get("selection"),
                    "view_top": message.get("view_top"),
                    "view_top_cursor": message.get("view_top_cursor"),
                });
                let (view, handle) = (member.view(), member.handle.clone());
                self.tell_others(session_id, &handle, &presence_of(view));
            }
            Some("sync_step_1") => {
                let handle = member.handle.clone();
                let answer = self.sync_answer(&handle, &message);
                self.tell(session_id, &answer);
            }
            Some("update") => {
                let (handle, person) = (member.handle.clone(), member.person.clone());
                if let Some(answer) = self.take_update(session_id, &handle, &person, &message) {
                    self.tell(session_id, &answer);
                }
            }
            _ => {}
        }
    }

    /// Sends `message` to the session `session_id`.
    fn tell(&mut self, session_id: &str, message: &Value) {
        if let Some(member) = self
            .members
            .iter_mut()
            .find(|member| member.session_id == session_id)
        {
            member.send(message);
        }
    }

    /// The answer to the `sync_step_1` `message` in the room of the file `handle`: what the
    /// session's copy lacks, or the epoch of now for a session of an older one.
    fn sync_answer(&mut self, handle: &str, message: &Value) -> Value {
        let Some(shared) = self.shared.as_ref() else {
            return error_of("crdt_unavailable");
        };
        let Some(shared) = shared.get(handle) else {
            return error_of("not_found");
        };
        let asked = message.get("base_file_revision").and_then(Value::as_u64);
        if asked.is_some_and(|asked| asked != shared.base) {
            return shared.reset();
        }
        let Some(vector) = bytes_of(message, "state_vector") else {
            return error_of("invalid_update");
        };
        let Ok(update) = shared.doc.export_updates_since(&vector) else {
            return error_of("invalid_update");
        };
        json!({
            "type": "sync_step_2",
            "schema_version": 1,
            "base_file_revision": shared.base,
            "file_revision": shared.revision,
            "update": STANDARD.encode(update),
            "state_vector": STANDARD.encode(shared.doc.export_state_vector()),
        })
    }

    /// Takes the update `message` of the session `session_id` of `person` in the room of the
    /// file `handle`: a new one goes on to the other sessions and gets its `saved`, held when a
    /// test holds them, and one that the room holds already gets its `saved` at once. Gives the
    /// answer that the session gets now.
    fn take_update(
        &mut self,
        session_id: &str,
        handle: &str,
        person: &RoomPerson,
        message: &Value,
    ) -> Option<Value> {
        let Some(shared) = self.shared.as_mut() else {
            return Some(error_of("crdt_unavailable"));
        };
        let Some(shared) = shared.get_mut(handle) else {
            return Some(error_of("not_found"));
        };
        if !matches!(person.role.as_str(), "editor" | "manager") {
            return Some(error_of("read_only"));
        }
        if message.get("base_file_revision").and_then(Value::as_u64) != Some(shared.base) {
            return Some(shared.reset());
        }
        let (Some(update), Some(id)) = (
            bytes_of(message, "update"),
            message.get("id").and_then(Value::as_str),
        ) else {
            return Some(error_of("invalid_update"));
        };
        let saved = json!({ "type": "saved", "schema_version": 1, "ids": [id] });
        let before = shared.doc.export_state_vector();
        if shared.doc.apply_update(&update).is_err() {
            return Some(error_of("invalid_update"));
        }
        if shared.doc.export_state_vector() == before {
            return Some(saved);
        }
        shared.waiting = true;
        let relayed = json!({
            "type": "update",
            "schema_version": 1,
            "base_file_revision": shared.base,
            "update": message.get("update"),
            "actor_type": "human",
            "actor_id": person.user_id,
        });
        self.tell_others(session_id, handle, &relayed);
        if self.hold_saves {
            self.held.push((session_id.to_owned(), saved));
            return None;
        }
        Some(saved)
    }

    /// Keeps each file's shared document from now on, as the site's room does.
    pub(crate) fn keep_shared(&mut self) {
        self.shared.get_or_insert_with(HashMap::new);
    }

    /// Opens the shared document of the file `handle` from its bytes `bytes` at its revision
    /// `revision`, unless the room keeps one already or keeps none.
    fn open_shared(&mut self, handle: &str, bytes: &[u8], revision: u64) {
        if let Some(shared) = self.shared.as_mut() {
            shared
                .entry(handle.to_owned())
                .or_insert_with(|| SharedDoc::new(bytes, revision));
        }
    }

    /// Holds back the `saved` of each new update from now on, or sends the held ones and holds
    /// no more.
    pub(crate) fn hold_saves(&mut self, hold: bool) {
        self.hold_saves = hold;
        if !hold {
            for (session_id, saved) in std::mem::take(&mut self.held) {
                self.tell(&session_id, &saved);
            }
        }
    }

    /// The Word file of the shared document of the file `handle` for a checkpoint, when it holds
    /// updates that no checkpoint saved.
    pub(crate) fn checkpoint(&mut self, handle: &str) -> Option<Vec<u8>> {
        let shared = self.shared.as_mut()?.get_mut(handle)?;
        if !shared.waiting {
            return None;
        }
        shared.waiting = false;
        Some(
            shared
                .doc
                .export_docx()
                .expect("the shared document's file"),
        )
    }

    /// Hears that a checkpoint saved the shared document of the file `handle` as its revision
    /// `revision` and its version `seq`, and tells the file's sessions.
    pub(crate) fn checkpointed(&mut self, handle: &str, revision: u64, seq: u64) {
        let Some(shared) = self
            .shared
            .as_mut()
            .and_then(|shared| shared.get_mut(handle))
        else {
            return;
        };
        shared.revision = revision;
        let message = json!({
            "type": "checkpoint",
            "schema_version": 1,
            "base_file_revision": shared.base,
            "file_revision": revision,
        });
        self.tell_others("", handle, &message);
        self.version(handle, seq);
    }

    /// Hears that the whole file `bytes` replaced the file `handle` as its revision `revision`:
    /// a new epoch of its shared document begins from it, and every session hears it.
    pub(crate) fn replaced(&mut self, handle: &str, bytes: &[u8], revision: u64) {
        let Some(shared) = self.shared.as_mut() else {
            return;
        };
        let epoch = SharedDoc::new(bytes, revision);
        let reset = epoch.reset();
        shared.insert(handle.to_owned(), epoch);
        self.tell_others("", handle, &reset);
    }

    /// The Word file of the shared document of the file `handle` as it is now.
    pub(crate) fn shared_docx(&self, handle: &str) -> Option<Vec<u8>> {
        let shared = self.shared.as_ref()?.get(handle)?;
        Some(
            shared
                .doc
                .export_docx()
                .expect("the shared document's file"),
        )
    }

    /// Gives `role` to the person `user_id` in every room, and tells their sessions and the
    /// others, as a change of sharing does.
    pub(crate) fn set_role(&mut self, user_id: &str, role: &str) {
        let mut changed = Vec::new();
        for member in &mut self.members {
            if member.person.user_id == user_id {
                role.clone_into(&mut member.person.role);
                member.send(&json!({ "type": "access", "role": role }));
                changed.push((
                    member.session_id.clone(),
                    member.handle.clone(),
                    member.view(),
                ));
            }
        }
        for (session_id, handle, view) in changed {
            self.tell_others(&session_id, &handle, &presence_of(view));
        }
    }

    /// Takes away the access of the person `user_id`: each of their sessions hears `revoked`
    /// and closes with 4403, and the others hear that it left.
    pub(crate) fn revoke(&mut self, user_id: &str) {
        let ids: Vec<String> = self
            .members
            .iter_mut()
            .filter(|member| member.person.user_id == user_id)
            .map(|member| {
                member.send(&json!({ "type": "revoked" }));
                member.close(4403, "access_revoked");
                member.session_id.clone()
            })
            .collect();
        for id in ids {
            self.leave(&id);
        }
    }

    /// Breaks the connections of the person `user_id`, as a lost network does.
    pub(crate) fn break_connections(&mut self, user_id: &str) {
        let ids: Vec<String> = self
            .members
            .iter()
            .filter(|member| member.person.user_id == user_id)
            .map(|member| {
                let _ = member.stream.shutdown(Shutdown::Both);
                member.session_id.clone()
            })
            .collect();
        for id in ids {
            self.leave(&id);
        }
    }

    /// Tells the sessions of the file `handle` that its newest version is `seq`.
    pub(crate) fn version(&mut self, handle: &str, seq: u64) {
        let message = json!({ "type": "ops", "seq": seq, "actor": "tab", "count": 0 });
        self.tell_others("", handle, &message);
    }

    /// The number of open sessions of the person `user_id`.
    pub(crate) fn sessions_of(&self, user_id: &str) -> usize {
        self.members
            .iter()
            .filter(|member| member.person.user_id == user_id)
            .count()
    }

    /// The messages that the sessions of the person `user_id` sent.
    pub(crate) fn heard_from_person(&self, user_id: &str) -> Vec<Value> {
        self.heard
            .iter()
            .filter(|(from, _)| from == user_id)
            .map(|(_, message)| message.clone())
            .collect()
    }
}

/// The file of a room as a join finds it: its bytes, its version and its revision.
pub(super) struct RoomFile {
    pub(super) bytes: Vec<u8>,
    pub(super) seq: u64,
    pub(super) revision: u64,
}

/// Takes the join of `stream`, whose handshake has the key `key`, into the room of the file
/// `handle`, which is `file` now, for `person`, and reads its messages on a thread of its own.
pub(super) fn join(
    rooms: &Arc<Mutex<MockRooms>>,
    mut stream: TcpStream,
    key: &str,
    handle: &str,
    person: RoomPerson,
    file: &RoomFile,
) {
    let answer = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\n\r\n",
        accept_of(key)
    );
    let _ = stream.set_read_timeout(None);
    let (Ok(()), Ok(reader)) = (stream.write_all(answer.as_bytes()), stream.try_clone()) else {
        return;
    };
    let session_id = {
        let mut state = rooms.lock().expect("lock");
        state.open_shared(handle, &file.bytes, file.revision);
        state.made += 1;
        let session_id = format!("session-{}", state.made);
        let mut member = Member {
            session_id: session_id.clone(),
            handle: handle.to_owned(),
            color: COLORS[state.made % COLORS.len()],
            person,
            stream,
            shared: json!({}),
            active_at: Instant::now(),
        };
        member.send(&json!({
            "type": "hello",
            "schema_version": 1,
            "seq": file.seq,
            "role": member.person.role,
            "session_id": session_id,
            "actor_id": member.person.user_id,
            "color_rgb": member.color,
        }));
        let others: Vec<Value> = state
            .members
            .iter()
            .filter(|other| other.handle == handle)
            .map(Member::view)
            .collect();
        member.send(&json!({
            "type": "presence_snapshot",
            "schema_version": 1,
            "sessions": others,
        }));
        let came = presence_of(member.view());
        state.tell_others(&session_id, handle, &came);
        state.members.push(member);
        session_id
    };
    let rooms = Arc::clone(rooms);
    std::thread::spawn(move || listen(&rooms, reader, &session_id));
}

/// Reads the messages of the session `session_id` on `stream` until it closes.
fn listen(rooms: &Mutex<MockRooms>, mut stream: TcpStream, session_id: &str) {
    let mut reader = ServerReader::new();
    while let Some(frame) = reader.next(&mut stream) {
        match frame.opcode {
            Opcode::Text => {
                let message = serde_json::from_slice(&frame.payload).unwrap_or(Value::Null);
                rooms.lock().expect("lock").heard_from(session_id, message);
            }
            Opcode::Close => break,
            _ => {}
        }
    }
    rooms.lock().expect("lock").leave(session_id);
}
