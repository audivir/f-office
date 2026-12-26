//! A stand-in for the site's desktop sign-in API on `127.0.0.1`, for the tests. It issues sign-in
//! codes for a PKCE challenge and a redirect, trades each code once for a session when the
//! verifier and the redirect match, and serves the profile, the sign-out and the Drive: the
//! folders and files that a test adds, their versions, saves on a version with the site's
//! refusal of a save on an older one, uploads and renames. It keeps every request line and
//! header so that a test can look for a secret in them. A test can also make the site keep a
//! save and close its connection with no answer, as a line that breaks on the way back does, and
//! run a step of its own when the site gets a sign-out. Its Word files have live rooms
//! ([`super::mock_room`]), which the site's user and the other people that a test adds join, and
//! which keep each file's shared document when a test asks: the room then saves it as the file's
//! next version before the site reads or replaces the file's bytes. When
//! a test takes the user's access away, the site answers for the files as for files that are not
//! there, and a test can make the site refuse the next joins of a room.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::mock_room::{self, MockRooms, RoomFile, RoomPerson};
use super::{AppOrigin, DOCX_MIME, SessionToken, s256_challenge};

/// The profile of the one user of the site.
pub(crate) const USER_NAME: &str = "Ada Lovelace";

/// The address of that user.
pub(crate) const USER_EMAIL: &str = "ada@example.com";

/// The ID of that user.
pub(crate) const USER_ID: &str = "user-1";

/// A Drive item of the site: a folder when `mime` is empty, else a file.
struct File {
    name: String,
    mime: String,
    bytes: Vec<u8>,
    /// The handle of the item's folder, none in the top folder.
    parent: Option<String>,
    /// The number of the file's version.
    seq: u64,
    /// The revision that the site keeps of the file.
    revision: u64,
    /// When the item was added, which orders the items of a folder.
    order: u64,
}

impl File {
    /// The item as the site's JSON describes it.
    fn view(&self, handle: &str) -> Value {
        let folder = self.mime.is_empty();
        json!({
            "id": handle,
            "name": self.name,
            "type": if folder { "folder" } else { "file" },
            "kind": if self.mime == DOCX_MIME { Value::from("word") } else { Value::Null },
            "mime_type": self.mime,
            "revision": self.revision,
            "size_bytes": self.bytes.len(),
            "updated_at": "2026-12-23T00:00:00.000Z",
            "expires_at": null,
            "trashed": false,
        })
    }
}

/// A step that a test runs when the site gets a sign-out.
type LogoutHook = Box<dyn FnMut() + Send>;

#[derive(Default)]
struct SiteState {
    /// Each open sign-in code with its challenge and redirect.
    codes: HashMap<String, (String, String)>,
    sessions: HashSet<String>,
    files: HashMap<String, File>,
    /// The request line and the headers of each request.
    heads: Vec<String>,
    /// The body of each request.
    bodies: Vec<String>,
    /// The number of codes issued.
    issued: u64,
    /// The number of sessions made.
    made: u64,
    /// The number of items added.
    added: u64,
    /// The number of saves still to keep with no answer.
    hang_ups: usize,
    /// The step that runs when the site gets a sign-out.
    on_logout: Option<LogoutHook>,
    /// The other people of the rooms, by their session tokens.
    room_people: HashMap<String, RoomPerson>,
    /// The role of each person on the files, by user ID: `manager` for the site's user when a
    /// test set none, and empty for a person with no access.
    roles: HashMap<String, String>,
    /// The number of joins of a room still to refuse as if no such file were there.
    refused_joins: usize,
}

impl SiteState {
    fn add(&mut self, handle: &str, name: &str, mime: &str, bytes: &[u8], parent: Option<&str>) {
        self.added += 1;
        let order = self.added;
        self.files.insert(
            handle.to_owned(),
            File {
                name: name.to_owned(),
                mime: mime.to_owned(),
                bytes: bytes.to_vec(),
                parent: parent.map(str::to_owned),
                seq: 0,
                revision: 1,
                order,
            },
        );
    }

    /// Whether the site's user holds a role on the files: the site answers for a file that the
    /// user has no access to as for one that is not there.
    fn user_has_access(&self) -> bool {
        self.roles.get(USER_ID).is_none_or(|role| !role.is_empty())
    }

    /// The person whose session `token` is, with their role of now.
    fn room_person(&self, token: &str) -> Option<RoomPerson> {
        let person = if self.sessions.contains(token) {
            RoomPerson {
                user_id: USER_ID.to_owned(),
                name: Some(USER_NAME.to_owned()),
                role: String::new(),
            }
        } else {
            self.room_people.get(token)?.clone()
        };
        let role = self
            .roles
            .get(&person.user_id)
            .map_or("manager", String::as_str);
        Some(RoomPerson {
            role: role.to_owned(),
            ..person
        })
    }

    /// Makes `bytes` the next version of the file `handle`.
    fn change(&mut self, handle: &str, bytes: &[u8]) -> Option<&File> {
        let file = self.files.get_mut(handle)?;
        file.bytes = bytes.to_vec();
        file.seq += 1;
        file.revision += 1;
        Some(file)
    }
}

/// The site, which stops when it is dropped.
pub(crate) struct MockSite {
    addr: SocketAddr,
    state: Arc<Mutex<SiteState>>,
    rooms: Arc<Mutex<MockRooms>>,
    stop: Arc<AtomicBool>,
}

impl MockSite {
    /// Starts the site on a free port of `127.0.0.1`.
    pub(crate) fn start() -> Self {
        let listener =
            TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).expect("bind the site");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("address");
        let state = Arc::new(Mutex::new(SiteState::default()));
        let rooms = Arc::new(Mutex::new(MockRooms::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (thread_state, thread_rooms, thread_stop) =
            (Arc::clone(&state), Arc::clone(&rooms), Arc::clone(&stop));
        std::thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &thread_state, &thread_rooms),
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Self {
            addr,
            state,
            rooms,
            stop,
        }
    }

    /// The site's origin.
    pub(crate) fn origin(&self) -> AppOrigin {
        AppOrigin::parse(&format!("http://{}", self.addr)).expect("loopback origin")
    }

    /// Issues a sign-in code for the challenge and the redirect of a sign-in, as the site's
    /// `/auth/desktop` page does once the person signed in.
    pub(crate) fn issue_code(&self, challenge: &str, redirect_uri: &str) -> String {
        let mut state = self.state.lock().expect("lock");
        state.issued += 1;
        let code = format!("fo_dcode_{:0>32}", state.issued);
        state.codes.insert(
            code.clone(),
            (challenge.to_owned(), redirect_uri.to_owned()),
        );
        code
    }

    /// Makes a session of the user, as a sign-in does.
    pub(crate) fn session(&self) -> SessionToken {
        let mut state = self.state.lock().expect("lock");
        state.made += 1;
        let token = format!("fo_sess_{:0>43}", state.made);
        state.sessions.insert(token.clone());
        SessionToken::parse(&token).expect("token")
    }

    /// Adds a Drive file of the user in the top folder.
    pub(crate) fn add_file(&self, handle: &str, name: &str, mime: &str, bytes: &[u8]) {
        let mut state = self.state.lock().expect("lock");
        state.add(handle, name, mime, bytes, None);
    }

    /// Adds a Word file of the user in the folder `parent`.
    pub(crate) fn add_docx_in(&self, handle: &str, name: &str, bytes: &[u8], parent: &str) {
        let mut state = self.state.lock().expect("lock");
        state.add(handle, name, DOCX_MIME, bytes, Some(parent));
    }

    /// Adds a Drive folder of the user in the folder `parent`, or in the top folder.
    pub(crate) fn add_folder(&self, handle: &str, name: &str, parent: Option<&str>) {
        let mut state = self.state.lock().expect("lock");
        state.add(handle, name, "", &[], parent);
    }

    /// Changes the file `handle` as someone else does, such as the web app or an agent: its
    /// bytes become a new version, after a checkpoint of its room's shared document, and the
    /// shared document's new epoch begins from it.
    pub(crate) fn change_file(&self, handle: &str, bytes: &[u8]) {
        checkpoint(&self.state, &self.rooms, handle);
        let (seq, revision) = {
            let mut state = self.state.lock().expect("lock");
            let file = state.change(handle, bytes).expect("a file of the site");
            (file.seq, file.revision)
        };
        let mut rooms = self.rooms.lock().expect("lock");
        rooms.version(handle, seq);
        rooms.replaced(handle, bytes, revision);
    }

    /// Makes the rooms keep each file's shared document, as the site's rooms do.
    pub(crate) fn keep_shared_documents(&self) {
        self.rooms.lock().expect("lock").keep_shared();
    }

    /// Makes the rooms hold back the `saved` of each new update, or send the held ones.
    pub(crate) fn hold_room_saves(&self, hold: bool) {
        self.rooms.lock().expect("lock").hold_saves(hold);
    }

    /// Saves the shared document of the room of the file `handle` as the file's next version,
    /// when it holds updates that no checkpoint saved, as the room does after a while.
    pub(crate) fn checkpoint_room(&self, handle: &str) {
        checkpoint(&self.state, &self.rooms, handle);
    }

    /// The Word file of the shared document of the room of the file `handle` as it is now.
    pub(crate) fn shared_document(&self, handle: &str) -> Option<Vec<u8>> {
        self.rooms.lock().expect("lock").shared_docx(handle)
    }

    /// Adds a person other than the site's user, who joins the rooms with the role `role` and
    /// the session that this gives.
    pub(crate) fn add_room_person(&self, user_id: &str, name: &str, role: &str) -> SessionToken {
        let mut state = self.state.lock().expect("lock");
        state.made += 1;
        let token = format!("fo_sess_{:0>43}", state.made);
        let person = RoomPerson {
            user_id: user_id.to_owned(),
            name: Some(name.to_owned()),
            role: String::new(),
        };
        state.room_people.insert(token.clone(), person);
        state.roles.insert(user_id.to_owned(), role.to_owned());
        SessionToken::parse(&token).expect("token")
    }

    /// Gives the person `user_id` the role `role` on every file, as a change of sharing does:
    /// their open sessions hear it.
    pub(crate) fn set_room_role(&self, user_id: &str, role: &str) {
        self.state
            .lock()
            .expect("lock")
            .roles
            .insert(user_id.to_owned(), role.to_owned());
        self.rooms.lock().expect("lock").set_role(user_id, role);
    }

    /// Takes away the access of the person `user_id`: their open sessions hear it, and their
    /// joins are refused.
    pub(crate) fn revoke_room_access(&self, user_id: &str) {
        self.state
            .lock()
            .expect("lock")
            .roles
            .insert(user_id.to_owned(), String::new());
        self.rooms.lock().expect("lock").revoke(user_id);
    }

    /// Refuses the next `count` joins of a room with 404, as a site that answers wrongly for a
    /// moment does.
    pub(crate) fn refuse_room_joins(&self, count: usize) {
        self.state.lock().expect("lock").refused_joins = count;
    }

    /// Breaks the room connections of the person `user_id`, as a lost network does.
    pub(crate) fn break_room_connections(&self, user_id: &str) {
        self.rooms.lock().expect("lock").break_connections(user_id);
    }

    /// The number of open room sessions of the person `user_id`.
    pub(crate) fn room_sessions_of(&self, user_id: &str) -> usize {
        self.rooms.lock().expect("lock").sessions_of(user_id)
    }

    /// The messages that the room sessions of the person `user_id` sent.
    pub(crate) fn room_heard_from(&self, user_id: &str) -> Vec<Value> {
        self.rooms.lock().expect("lock").heard_from_person(user_id)
    }

    /// Keeps each of the next `count` saves of a file, and closes its connection with no
    /// answer.
    pub(crate) fn hang_up_after_saves(&self, count: usize) {
        self.state.lock().expect("lock").hang_ups = count;
    }

    /// Runs `hook` each time the site gets a sign-out, before it ends the session.
    pub(crate) fn on_logout(&self, hook: impl FnMut() + Send + 'static) {
        self.state.lock().expect("lock").on_logout = Some(Box::new(hook));
    }

    /// The bytes and the version of the file `handle`.
    pub(crate) fn file(&self, handle: &str) -> Option<(Vec<u8>, u64)> {
        let state = self.state.lock().expect("lock");
        let file = state.files.get(handle)?;
        Some((file.bytes.clone(), file.seq))
    }

    /// The handles and names of the files in the folder `parent`, or in the top folder.
    pub(crate) fn names_in(&self, parent: Option<&str>) -> Vec<(String, String)> {
        let state = self.state.lock().expect("lock");
        let mut items: Vec<(&String, &File)> = state
            .files
            .iter()
            .filter(|(_, file)| file.parent.as_deref() == parent)
            .collect();
        items.sort_by_key(|(_, file)| file.order);
        items
            .into_iter()
            .map(|(handle, file)| (handle.clone(), file.name.clone()))
            .collect()
    }

    /// The number of sessions that the site holds.
    pub(crate) fn sessions(&self) -> usize {
        self.state.lock().expect("lock").sessions.len()
    }

    /// Ends every session, as the site does when the person signs out on another device.
    pub(crate) fn end_sessions(&self) {
        self.state.lock().expect("lock").sessions.clear();
    }

    /// The request lines and headers that the site got.
    pub(crate) fn heads(&self) -> Vec<String> {
        self.state.lock().expect("lock").heads.clone()
    }

    /// The bodies of the requests that the site got.
    pub(crate) fn bodies(&self) -> Vec<String> {
        self.state.lock().expect("lock").bodies.clone()
    }
}

impl Drop for MockSite {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Reads one request and answers it; a join of a file's live room goes to the room.
fn serve(stream: TcpStream, state: &Mutex<SiteState>, rooms: &Arc<Mutex<MockRooms>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(&stream);
    let mut head = String::new();
    let mut length = 0_usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
        head.push_str(&line);
    }
    if let Some(handle) = room_of(&head) {
        let handle = handle.to_owned();
        drop(reader);
        serve_room(stream, &head, &handle, state, rooms);
        return;
    }
    let mut body = vec![0_u8; length];
    let _ = reader.read_exact(&mut body);
    // The room saves its shared document before the file's bytes are read or replaced.
    if let Some(handle) = content_of(&head) {
        checkpoint(state, rooms, handle);
    }
    let answer = route(&head, &body, state);
    if let Some(changed) = &answer.changed {
        let mut rooms = rooms.lock().expect("lock");
        rooms.version(&changed.handle, changed.seq);
        rooms.replaced(&changed.handle, &changed.bytes, changed.revision);
    }
    if answer.hang_up {
        return;
    }
    write_answer(stream, &answer);
}

/// The file whose bytes the request `head` reads or replaces: `/api/files/<handle>/content`.
fn content_of(head: &str) -> Option<&str> {
    let mut words = head.split_ascii_whitespace();
    let (method, target) = (words.next()?, words.next()?);
    let handle = target
        .strip_prefix("/api/files/")?
        .strip_suffix("/content")?;
    matches!(method, "GET" | "PUT").then_some(handle)
}

/// Saves the shared document of the room of the file `handle` as the file's next version, when
/// it holds updates that no checkpoint saved, and tells the room's sessions.
fn checkpoint(state: &Mutex<SiteState>, rooms: &Mutex<MockRooms>, handle: &str) {
    let Some(bytes) = rooms.lock().expect("lock").checkpoint(handle) else {
        return;
    };
    let saved = {
        let mut state = state.lock().expect("lock");
        state
            .change(handle, &bytes)
            .map(|file| (file.seq, file.revision))
    };
    if let Some((seq, revision)) = saved {
        rooms
            .lock()
            .expect("lock")
            .checkpointed(handle, revision, seq);
    }
}

/// The file whose live room the request `head` joins: a WebSocket upgrade of
/// `GET /api/files/<handle>/ws`.
fn room_of(head: &str) -> Option<&str> {
    let target = head.strip_prefix("GET ")?.split_ascii_whitespace().next()?;
    let handle = target.strip_prefix("/api/files/")?.strip_suffix("/ws")?;
    header(head, "upgrade")
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
        .then_some(handle)
}

/// Answers the join of the live room of the file `handle`: the room takes a person with a role
/// on a Word file, and the site refuses the others as the site's room does.
fn serve_room(
    stream: TcpStream,
    head: &str,
    handle: &str,
    state: &Mutex<SiteState>,
    rooms: &Arc<Mutex<MockRooms>>,
) {
    let joined = {
        let mut state = state.lock().expect("lock");
        state.heads.push(head.to_owned());
        let person = header(head, "authorization")
            .and_then(|value| value.strip_prefix("Bearer "))
            .and_then(|token| state.room_person(token));
        let refused = state.refused_joins > 0;
        state.refused_joins = state.refused_joins.saturating_sub(1);
        match (person, state.files.get(handle).filter(|_| !refused)) {
            (None, _) => Err(("401 Unauthorized", "no_session")),
            (_, None) => Err(("404 Not Found", "not_found")),
            (Some(person), _) if person.role.is_empty() => Err(("403 Forbidden", "no_access")),
            (Some(_), Some(file)) if file.mime != DOCX_MIME => {
                Err(("400 Bad Request", "not_a_word_file"))
            }
            (Some(person), Some(file)) => Ok((
                person,
                RoomFile {
                    bytes: file.bytes.clone(),
                    seq: file.seq,
                    revision: file.revision,
                },
            )),
        }
    };
    match joined {
        Ok((person, file)) => {
            let key = header(head, "sec-websocket-key").unwrap_or_default();
            mock_room::join(rooms, stream, key, handle, person, &file);
        }
        Err((status, error)) => {
            write_answer(stream, &json_answer(status, &json!({ "error": error })))
        }
    }
}

/// Writes `answer` on `stream`.
fn write_answer(stream: TcpStream, answer: &Answer) {
    let mut stream = stream;
    let seq = answer
        .seq
        .map(|seq| format!("X-Seq: {seq}\r\n"))
        .unwrap_or_default();
    let reply = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{seq}\
         Connection: close\r\n\r\n",
        answer.status,
        answer.content_type,
        answer.body.len()
    );
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.write_all(&answer.body);
}

/// The site's answer to one request.
struct Answer {
    status: &'static str,
    content_type: String,
    body: Vec<u8>,
    /// The version that the `X-Seq` header names.
    seq: Option<u64>,
    /// Whether the site closes the connection with no answer.
    hang_up: bool,
    /// The file that the request replaced, which its room hears.
    changed: Option<Changed>,
}

/// A file that a request replaced as a whole.
struct Changed {
    handle: String,
    /// Its new version.
    seq: u64,
    /// Its new revision.
    revision: u64,
    /// Its new bytes.
    bytes: Vec<u8>,
}

/// A JSON answer.
fn json_answer(status: &'static str, value: &Value) -> Answer {
    Answer {
        status,
        content_type: "application/json".to_owned(),
        body: value.to_string().into_bytes(),
        seq: None,
        hang_up: false,
        changed: None,
    }
}

/// The value of the header `name` of the request `head`.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

/// The answer to a request.
fn route(head: &str, body: &[u8], state: &Mutex<SiteState>) -> Answer {
    let mut state = state.lock().expect("lock");
    state.heads.push(head.to_owned());
    state
        .bodies
        .push(String::from_utf8_lossy(body).into_owned());
    let mut words = head.split_ascii_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let bearer = header(head, "authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::to_owned);
    let signed_in = bearer
        .as_ref()
        .is_some_and(|token| state.sessions.contains(token));
    let access = state.user_has_access();
    let not_found = || json_answer("404 Not Found", &json!({ "error": "not_found" }));
    match (method, path) {
        ("POST", "/api/auth/desktop/exchange") => exchange(&mut state, body),
        ("GET", "/api/me") if signed_in => {
            json_answer("200 OK", &json!({ "user": user(), "limits": {} }))
        }
        ("POST", "/api/auth/logout") if signed_in => {
            if let Some(hook) = state.on_logout.as_mut() {
                hook();
            }
            if let Some(token) = bearer {
                state.sessions.remove(&token);
            }
            json_answer("200 OK", &json!({ "ok": true }))
        }
        (_, path) if path.starts_with("/api/") && !signed_in => {
            json_answer("401 Unauthorized", &json!({ "error": "no_session" }))
        }
        ("GET", "/api/files") => {
            let parent = query.strip_prefix("parent=");
            if parent.is_some_and(|folder| !state.files.contains_key(folder)) {
                return not_found();
            }
            let mut items: Vec<(&String, &File)> = state
                .files
                .iter()
                .filter(|(_, file)| file.parent.as_deref() == parent)
                .collect();
            items.sort_by_key(|(_, file)| file.order);
            let files: Vec<Value> = items
                .into_iter()
                .map(|(handle, file)| file.view(handle))
                .collect();
            json_answer("200 OK", &json!({ "files": files }))
        }
        ("POST", "/api/files") => {
            let name = header(head, "x-file-name")
                .map(percent_decode)
                .unwrap_or_default();
            let parent = header(head, "x-parent").map(str::to_owned);
            state.added += 1;
            let handle = format!("NewFileNewFileNew{:0>5}", state.added);
            state.add(&handle, &name, DOCX_MIME, body, parent.as_deref());
            let view = state.files.get(&handle).map(|file| file.view(&handle));
            json_answer("201 Created", &view.unwrap_or(Value::Null))
        }
        ("PUT", path) if path.starts_with("/api/files/") && path.ends_with("/content") => {
            let handle = path
                .trim_start_matches("/api/files/")
                .trim_end_matches("/content");
            let base = header(head, "x-base-seq").and_then(|value| value.parse::<u64>().ok());
            let Some(file) = state.files.get(handle).filter(|_| access) else {
                return not_found();
            };
            match base {
                None => json_answer("400 Bad Request", &json!({ "error": "bad_header" })),
                Some(base) if base != file.seq => {
                    json_answer("409 Conflict", &json!({ "error": "conflict" }))
                }
                Some(_) => {
                    let hang_up = state.hang_ups > 0;
                    state.hang_ups = state.hang_ups.saturating_sub(1);
                    let file = state.change(handle, body).expect("the file");
                    let mut view = file.view(handle);
                    view["seq"] = Value::from(file.seq);
                    Answer {
                        hang_up,
                        changed: Some(Changed {
                            handle: handle.to_owned(),
                            seq: file.seq,
                            revision: file.revision,
                            bytes: body.to_vec(),
                        }),
                        ..json_answer("200 OK", &view)
                    }
                }
            }
        }
        ("PATCH", path) if path.starts_with("/api/nodes/") => {
            let handle = path.trim_start_matches("/api/nodes/");
            let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let Some(file) = state.files.get_mut(handle).filter(|_| access) else {
                return not_found();
            };
            if let Some(name) = request.get("name").and_then(Value::as_str) {
                name.clone_into(&mut file.name);
            }
            json_answer("200 OK", &file.view(handle))
        }
        ("GET", path) if path.starts_with("/api/files/") => {
            let rest = path.trim_start_matches("/api/files/");
            let (handle, content) = match rest.strip_suffix("/content") {
                Some(handle) => (handle, true),
                None => (rest, false),
            };
            match state.files.get(handle).filter(|_| access) {
                None => not_found(),
                Some(file) if content => Answer {
                    status: "200 OK",
                    content_type: file.mime.clone(),
                    body: file.bytes.clone(),
                    seq: Some(file.seq),
                    hang_up: false,
                    changed: None,
                },
                Some(file) => json_answer("200 OK", &file.view(handle)),
            }
        }
        _ => not_found(),
    }
}

/// The answer to a code exchange: a new session when the code, its verifier and its redirect
/// match.
fn exchange(state: &mut SiteState, body: &[u8]) -> Answer {
    let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let field = |name: &str| request.get(name).and_then(Value::as_str).unwrap_or("");
    let granted = state
        .codes
        .remove(field("code"))
        .is_some_and(|(challenge, redirect)| {
            s256_challenge(field("code_verifier")) == challenge
                && field("redirect_uri") == redirect
                && !field("device_label").is_empty()
        });
    if !granted {
        return json_answer("400 Bad Request", &json!({ "error": "invalid_grant" }));
    }
    state.made += 1;
    let token = format!("fo_sess_{:0>43}", state.made);
    state.sessions.insert(token.clone());
    json_answer(
        "200 OK",
        &json!({
            "token": token,
            "expires_at": "2027-01-23T00:00:00.000Z",
            "user": user(),
        }),
    )
}

/// `value` with its percent-encoded bytes decoded.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (byte, hex) {
            (b'%', Some(decoded)) => {
                out.push(decoded);
                at += 3;
            }
            _ => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The site's user, as `/api/me` and the exchange give it.
fn user() -> Value {
    json!({
        "id": "user-1",
        "display_name": USER_NAME,
        "email": USER_EMAIL,
        "avatar_url": null,
        "type": "user",
        "plan": "free",
    })
}
