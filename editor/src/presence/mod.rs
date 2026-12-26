//! The presence of the other sessions in the document (**Presence**): who is in it, where the
//! caret and the selection of each session lie, and when the view shows each **name flag**, as
//! the collaborative UX spec gives them from its live measurement of Google Docs.
//!
//! The page gives the whole list of the other sessions at each change ([`Presences::set`]), as
//! its live room relays it, without the reader's own sessions. Each place of a session, an end
//! of its selection or the top of its view, is a byte offset of the body's flat text of the
//! version of the document that the view shows, and in a live room that keeps the document's
//! **shared document** also the place's **shared position** ([`SharedPosition`]), which names a
//! character beside the place in every copy. The view keeps the offsets of the text that it
//! shows: it reads each shared position in its own copy of the shared document when a list comes
//! and after each edit, the reader's or another writer's, and it moves a place that has none, or
//! whose character its copy does not hold yet, by the **flat text change** of the edit. The view
//! draws nothing for a position that its text does not hold.
//!
//! The model keeps the people in the order in which they came, so that the **avatar stack**
//! never jumps, and it notes for each session when its caret or selection last moved, which
//! times its flag. The page leaves a session's positions out while they are not of the version
//! that the view shows, as while the reader or that session holds unsaved edits; when they come
//! back, that is a move only if the session acted in the meantime, so that a save shows no flag
//! of a person who did nothing. Everything here is pure and takes the time as an argument in
//! milliseconds of [`crate::latency::now_ms`], so that tests can step the clock.

use std::ops::Range;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::contract::EditingAccess;

pub mod view;

pub use view::LocalPresence;

/// How long a person may go without an action before they are idle, in milliseconds: 10
/// minutes, as Google Docs marks a person idle.
pub const IDLE_AFTER_MS: f64 = 600_000.0;

/// The opacity of an idle person's avatar.
pub const IDLE_OPACITY: f32 = 0.5;

/// How long a flag takes to fade in after an update, in milliseconds.
pub const FLAG_FADE_IN_MS: f64 = 100.0;

/// How long after the last update a flag starts to fade out, in milliseconds.
pub const FLAG_HOLD_MS: f64 = 1_300.0;

/// How long a flag takes to fade out, in milliseconds; it is gone 1.5 s after the last update.
pub const FLAG_FADE_OUT_MS: f64 = 200.0;

/// How long before the moment that a session's positions went out of the page's list its last
/// action may seem to lie and still count as an action in the time without them, in
/// milliseconds. The page gives the time since each session's last action as the room measured
/// it when it sent its message, so the time that each message spent on the network moves that
/// action from one list to the next.
const ACTION_DRIFT_MS: f64 = 1_000.0;

/// How near the pointer must come to a remote caret to show its flag, in CSS pixels.
pub const HOVER_REACH: f64 = 6.0;

/// How long a person stays in the stack after their last session closes, in milliseconds, so
/// that a reload does not make the stack flicker.
pub const LEAVE_AFTER_MS: f64 = 10_000.0;

/// How long a new person's avatar takes to fade in, in milliseconds.
pub const ARRIVAL_FADE_MS: f64 = 150.0;

/// The most remote carets that the view draws: those of the sessions that acted last.
pub const MOST_CARETS: usize = 20;

/// The opacity of a remote selection's tint over the white page: 15% of the person's color.
pub const SELECTION_TINT: f32 = 0.15;

/// The height of a name flag, in CSS pixels; it does not scale with the zoom.
pub const FLAG_HEIGHT: f64 = 16.0;

/// The padding at each side of a flag's name, in CSS pixels.
pub const FLAG_PADDING: f64 = 6.0;

/// The size of a flag's text, in CSS pixels, on a line of [`FLAG_HEIGHT`].
pub const FLAG_TEXT_SIZE: f64 = 11.0;

/// The widest name of a flag, in CSS pixels; a longer name ends with an ellipsis.
pub const FLAG_NAME_WIDTH: f64 = 160.0;

/// The radius of a flag's top corners, in CSS pixels; its bottom corners are square.
pub const FLAG_CORNER: f64 = 4.0;

/// The space between a flag's bottom and its caret's top, in CSS pixels.
pub const FLAG_RISE: f64 = 1.0;

/// The space between two stacked flags, in CSS pixels.
pub const FLAG_STACK_GAP: f64 = 2.0;

/// The space that a flag keeps from the canvas's right edge, in CSS pixels.
pub const FLAG_EDGE_INSET: f64 = 4.0;

/// The flags that stack at one spot before a "+N" flag takes the place of the rest.
pub const FLAGS_AT_ONE_SPOT: usize = 2;

/// How near two carets of one line must be to stack their flags, in CSS pixels.
pub const SPOT_REACH: f64 = 4.0;

/// The size of the square at a remote caret's top while its flag is hidden, in CSS pixels.
pub const SQUARE_SIZE: f64 = 5.0;

/// How far the square starts above the caret's top, in CSS pixels.
pub const SQUARE_RISE: f64 = 2.0;

/// The radius of the square's right corners, in CSS pixels.
pub const SQUARE_CORNER: f64 = 2.0;

/// The lines above and below the reader's caret within which a remote flag hides while the
/// reader types.
pub const TYPING_LINES: f64 = 2.0;

/// Where a jump puts the person's caret, as a share of the canvas's height from its top.
pub const JUMP_HEIGHT: f64 = 1.0 / 3.0;

/// The share of the canvas's height at its top and at its bottom that follow mode keeps the
/// followed caret out of, so that it stays in the middle 60%.
pub const FOLLOW_MARGIN: f64 = 0.2;

/// A person's role on the document, which decides what the view draws of their session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The owner of the file.
    Owner,
    /// A person who can edit.
    Editor,
    /// A person who can comment.
    Commenter,
    /// A person who can only view, such as a visitor who is not signed in.
    Viewer,
}

impl Role {
    /// The role of the page's name for it (`owner`, `editor`, `commenter` or `viewer`).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "owner" => Some(Self::Owner),
            "editor" => Some(Self::Editor),
            "commenter" => Some(Self::Commenter),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }

    /// Whether the view draws the session's caret and selection: a viewer's never, because
    /// jump and follow go to the top of their view.
    #[must_use]
    pub const fn shows_caret(self) -> bool {
        !matches!(self, Self::Viewer)
    }

    /// What a person with the role may do with the document: an owner and an editor edit, a
    /// commenter suggests and comments, and a viewer views.
    #[must_use]
    pub const fn access(self) -> EditingAccess {
        match self {
            Self::Owner | Self::Editor => EditingAccess::Edit,
            Self::Commenter => EditingAccess::Comment,
            Self::Viewer => EditingAccess::View,
        }
    }
}

/// What kind of **actor** a session is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActorKind {
    /// A person.
    Person,
    /// An AI agent, whose avatar is a square.
    Agent,
}

/// The most characters of a shared position in base64 that the hosts take from a page or a
/// room, several times the length of a real one.
pub const SHARED_POSITION_BASE64_MOST: usize = 256;

/// A **shared position** of the live room's shared document, as its bytes
/// (`CollabHost::encode_position`): a character of the shared document's text and a side of it,
/// which every copy that holds the character reads as the same place, also after the other
/// copies edited around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedPosition(Arc<[u8]>);

impl SharedPosition {
    /// The shared position of the bytes `bytes`.
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Arc::from(bytes))
    }

    /// Its bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The shared position of `text`, standard base64 with padding, as the borders of the hosts
    /// carry it; none for a text longer than [`SHARED_POSITION_BASE64_MOST`] or that is no
    /// base64 of some bytes.
    #[must_use]
    pub fn from_base64(text: &str) -> Option<Self> {
        if text.len() > SHARED_POSITION_BASE64_MOST {
            return None;
        }
        let bytes = STANDARD.decode(text).ok()?;
        (!bytes.is_empty()).then(|| Self::new(bytes))
    }

    /// The shared position in standard base64 with padding.
    #[must_use]
    pub fn to_base64(&self) -> String {
        STANDARD.encode(&self.0)
    }
}

/// The selection of a session: the place where it started and the place that moves, in either
/// order, as byte offsets of the body's flat text with their **shared positions** in a live
/// room's shared document, and the side of the focus at a wrap. The caret is at the focus, and a
/// collapsed selection is the caret alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedSelection {
    /// Where the selection started.
    pub anchor: usize,
    /// Where it ends, the caret's place.
    pub focus: usize,
    /// At a wrap, where one line ends and the next starts at the focus's byte, whether the
    /// caret belongs to the end of the line before, as after the End key, and not to the start
    /// of the next.
    pub focus_line_end: bool,
    /// The shared position of the anchor; none outside a live room that keeps a shared
    /// document, and from a session that gives none.
    pub anchor_cursor: Option<SharedPosition>,
    /// The shared position of the focus, as of the anchor.
    pub focus_cursor: Option<SharedPosition>,
}

impl SharedSelection {
    /// A caret alone at the byte `at`, at the start of its line at a wrap, with no shared
    /// position.
    #[must_use]
    pub const fn caret(at: usize) -> Self {
        Self {
            anchor: at,
            focus: at,
            focus_line_end: false,
            anchor_cursor: None,
            focus_cursor: None,
        }
    }

    /// The selected bytes in the order of the text, empty for a caret.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.focus)..self.anchor.max(self.focus)
    }

    /// Whether `other` selects the same bytes with its focus on the same side, by whatever
    /// shared positions.
    #[must_use]
    pub fn same_place(&self, other: &Self) -> bool {
        (self.anchor, self.focus, self.focus_line_end)
            == (other.anchor, other.focus, other.focus_line_end)
    }
}

/// One other session's presence, as the page gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
    /// The session's ID in the live room, one for each tab or window.
    pub session_id: String,
    /// The ID of the person or the agent, which one avatar stands for.
    pub actor_id: String,
    /// The name of the flag and the avatar's card, such as "Guest 1" for a visitor.
    pub display_name: String,
    /// The email address that the card shows, which the page gives only to people who hold a
    /// role on the file.
    pub email: Option<String>,
    /// The address of the person's photo.
    pub avatar_url: Option<String>,
    /// The person's color as `0xRRGGBB`, which the room gives at the join.
    pub color_rgb: u32,
    /// The person's role.
    pub role: Role,
    /// Whether the session is a person's or an agent's.
    pub kind: ActorKind,
    /// The session's selection.
    pub selection: Option<SharedSelection>,
    /// The byte of the body's flat text at the start of the first line of the session's view,
    /// which jump and follow go to for a viewer.
    pub view_top: Option<usize>,
    /// The shared position of the view's top, as of the selection's ends.
    pub view_top_cursor: Option<SharedPosition>,
    /// The milliseconds since the session's last action, when the page gave the presence.
    pub inactive_ms: f64,
}

impl Presence {
    /// Moves each place of the session by `map`, which takes the place's byte offset and its
    /// shared position, if the session gave one.
    pub fn map_positions(&mut self, map: impl Fn(usize, Option<&SharedPosition>) -> usize) {
        if let Some(selection) = &mut self.selection {
            selection.anchor = map(selection.anchor, selection.anchor_cursor.as_ref());
            selection.focus = map(selection.focus, selection.focus_cursor.as_ref());
        }
        if let Some(top) = self.view_top {
            self.view_top = Some(map(top, self.view_top_cursor.as_ref()));
        }
    }

    /// Whether `other` puts the session's selection and the top of its view at the same places,
    /// by whatever shared positions: a shared position that the session gives again for its
    /// place, after an edit around it, is no move.
    fn same_places(&self, other: &Self) -> bool {
        let selections = match (&self.selection, &other.selection) {
            (Some(one), Some(two)) => one.same_place(two),
            (one, two) => one.is_none() && two.is_none(),
        };
        selections && self.view_top == other.view_top
    }
}

/// A session that the model keeps: its presence and its times.
#[derive(Clone, Debug)]
struct Session {
    presence: Presence,
    /// When the session last acted.
    active_at: f64,
    /// When its caret or selection last moved, it came or a jump went to it, which shows its
    /// flag.
    moved_at: f64,
    /// Since when the page gives no position of the session, which holds while its positions are
    /// not of the version that the view shows; none while it gives one.
    away_since: Option<f64>,
}

impl Session {
    /// Whether `presence`, of a session that last acted at `active_at`, moves this session: a
    /// selection or a view top at other places than the last one, and a position again after a
    /// time without one only when the session acted in that time. A position that goes is no
    /// move.
    fn moved_by(&self, presence: &Presence, active_at: f64) -> bool {
        if presence.selection.is_none() && presence.view_top.is_none() {
            return false;
        }
        match self.away_since {
            Some(since) => active_at + ACTION_DRIFT_MS >= since,
            None => !self.presence.same_places(presence),
        }
    }
}

/// A person or an agent of the stack: one or more sessions of one actor.
#[derive(Clone, Debug)]
struct Person {
    actor_id: String,
    /// When the person came.
    came_at: f64,
    /// When their last session closed, while they wait to leave the stack.
    left_at: Option<f64>,
    /// The presence of their most recently active session, which the avatar shows.
    last: Presence,
    /// When that session last acted.
    active_at: f64,
}

/// What the avatar stack shows of one person.
#[derive(Clone, Debug, PartialEq)]
pub struct Avatar {
    /// The person's actor ID.
    pub actor_id: String,
    /// The person's name.
    pub display_name: String,
    /// The email address that the card shows.
    pub email: Option<String>,
    /// The person's color as `0xRRGGBB`.
    pub color_rgb: u32,
    /// The person's role.
    pub role: Role,
    /// Whether it is a person or an agent.
    pub kind: ActorKind,
    /// Whether the person is idle: no action for [`IDLE_AFTER_MS`].
    pub idle: bool,
    /// Whether the person edits: their role shows a caret, which the card says as Editing and
    /// else as Viewing.
    pub editing: bool,
    /// The avatar's opacity: it fades in when the person comes, and an idle person's shows at
    /// [`IDLE_OPACITY`].
    pub opacity: f32,
}

/// A remote caret that the view draws: the session, its person's color, its selection, and its
/// flag's opacity.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownCaret {
    /// The session's ID.
    pub session_id: String,
    /// The name of its flag.
    pub display_name: String,
    /// The person's color as `0xRRGGBB`.
    pub color_rgb: u32,
    /// The selection, whose focus is the caret's place.
    pub selection: SharedSelection,
    /// The flag's opacity from its times, from 0 (hidden) to 1.
    pub flag: f32,
    /// When the session last acted, which orders the carets: the most recent on top.
    pub active_at: f64,
}

/// What the reader does that a remote flag yields to: where the reader's caret is and when they
/// last typed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReaderTyping {
    /// The top and the bottom of the reader's caret in the viewport, in CSS pixels.
    pub caret: (f64, f64),
    /// When the reader last typed.
    pub typed_at: f64,
}

/// The presences of the other sessions, with the times that the view keeps for them.
#[derive(Clone, Debug, Default)]
pub struct Presences {
    /// The sessions in the order of the page's list.
    sessions: Vec<Session>,
    /// The people in the order in which they came.
    people: Vec<Person>,
    /// The session that the pointer rests near, and the session that it last left with the time.
    hover: Hover,
    /// The person whom the view follows.
    following: Option<String>,
    /// Whether the flags fade; with reduced motion they show and go at once.
    fades: bool,
}

/// The pointer's place near the remote carets.
#[derive(Clone, Debug, Default)]
struct Hover {
    /// The session whose caret the pointer rests near.
    over: Option<String>,
    /// The session whose caret the pointer left last, and when.
    left: Option<(String, f64)>,
}

impl Presences {
    /// No other session, with fading flags.
    #[must_use]
    pub fn new() -> Self {
        Self {
            fades: true,
            ..Self::default()
        }
    }

    /// Whether the flags fade; reduced motion turns it off.
    pub const fn set_fades(&mut self, fades: bool) {
        self.fades = fades;
    }

    /// Takes the page's list of the other sessions at `now`, in place of the last one. A session
    /// that comes, or whose caret or selection moved, shows its flag. A session whose positions
    /// the page left out and gives again shows it only when it acted in that time, so that the
    /// positions that come back after a save are no move. A person who comes goes to the end of
    /// the stack; a person whose last session closed leaves the stack [`LEAVE_AFTER_MS`] later.
    /// Returns whether the followed person left, which stops follow mode.
    pub fn set(&mut self, list: Vec<Presence>, now: f64) -> bool {
        let mut sessions = Vec::with_capacity(list.len());
        for presence in list {
            let earlier = self
                .sessions
                .iter()
                .find(|session| session.presence.session_id == presence.session_id);
            let active_at = now - presence.inactive_ms.max(0.0);
            let moved = earlier.is_none_or(|session| session.moved_by(&presence, active_at));
            let moved_at = match earlier {
                Some(session) if !moved => session.moved_at,
                _ => now,
            };
            let placed = presence.selection.is_some() || presence.view_top.is_some();
            let away_since = (!placed).then(|| {
                earlier
                    .and_then(|session| session.away_since)
                    .unwrap_or(now)
            });
            sessions.push(Session {
                presence,
                active_at,
                moved_at,
                away_since,
            });
        }
        self.sessions = sessions;
        for person in &mut self.people {
            let last = self
                .sessions
                .iter()
                .filter(|session| session.presence.actor_id == person.actor_id)
                .max_by(|a, b| a.active_at.total_cmp(&b.active_at));
            match last {
                Some(session) => {
                    person.left_at = None;
                    person.last = session.presence.clone();
                    person.active_at = session.active_at;
                }
                None => {
                    person.left_at.get_or_insert(now);
                }
            }
        }
        for session in &self.sessions {
            let id = &session.presence.actor_id;
            if !self.people.iter().any(|person| &person.actor_id == id) {
                self.people.push(Person {
                    actor_id: id.clone(),
                    came_at: now,
                    left_at: None,
                    last: session.presence.clone(),
                    active_at: session.active_at,
                });
            }
        }
        self.prune(now);
        let left = self
            .following
            .as_ref()
            .is_some_and(|actor| !self.sessions.iter().any(|s| &s.presence.actor_id == actor));
        if left {
            self.following = None;
        }
        left
    }

    /// Lets the people go whose last session closed [`LEAVE_AFTER_MS`] before `now`.
    pub fn prune(&mut self, now: f64) {
        self.people.retain(|person| {
            person
                .left_at
                .is_none_or(|left| now - left < LEAVE_AFTER_MS)
        });
    }

    /// Whether no other session is in the document and no person waits to leave the stack.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty() && self.people.is_empty()
    }

    /// Moves every place of the sessions by `map`, which takes the place's byte offset and its
    /// shared position, if the session gave one, as when the reader's edit or another writer's
    /// version changes the text before the page gives the places in the new text. A move of
    /// the places is no move of the sessions: it shows no flag.
    pub fn map_positions(&mut self, map: impl Fn(usize, Option<&SharedPosition>) -> usize) {
        for session in &mut self.sessions {
            session.presence.map_positions(&map);
        }
    }

    /// The avatars of the stack at `now`, in the order in which the people came.
    #[must_use]
    pub fn avatars(&self, now: f64) -> Vec<Avatar> {
        self.people
            .iter()
            .map(|person| {
                let idle = now - person.active_at >= IDLE_AFTER_MS;
                let arriving = if self.fades {
                    fraction(now - person.came_at, ARRIVAL_FADE_MS)
                } else {
                    1.0
                };
                let last = &person.last;
                Avatar {
                    actor_id: person.actor_id.clone(),
                    display_name: last.display_name.clone(),
                    email: last.email.clone(),
                    color_rgb: last.color_rgb,
                    role: last.role,
                    kind: last.kind,
                    idle,
                    editing: last.role.shows_caret(),
                    opacity: arriving * if idle { IDLE_OPACITY } else { 1.0 },
                }
            })
            .collect()
    }

    /// The remote carets that the view draws at `now`, the least recently active first, so that
    /// the most recent paints on top: of at most [`MOST_CARETS`] sessions that acted last, each
    /// of a role that shows its caret, with a selection and not idle. A session's flag yields
    /// to `reader`'s typing within [`TYPING_LINES`] lines of `caret_tops`, which gives the top
    /// and bottom in the viewport of the caret of each session's selection when it has one
    /// there.
    #[must_use]
    pub fn carets(
        &self,
        now: f64,
        reader: Option<ReaderTyping>,
        caret_tops: impl Fn(&SharedSelection) -> Option<(f64, f64)>,
    ) -> Vec<ShownCaret> {
        let mut shown: Vec<ShownCaret> = self
            .sessions
            .iter()
            .filter(|session| {
                session.presence.role.shows_caret() && now - session.active_at < IDLE_AFTER_MS
            })
            .filter_map(|session| {
                let selection = session.presence.selection.as_ref()?;
                let mut flag = self.flag_opacity(session, now);
                if let (Some(reader), Some((top, bottom))) = (reader, caret_tops(selection))
                    && reader_types_near(reader, (top, bottom), now)
                {
                    flag = 0.0;
                }
                Some(ShownCaret {
                    session_id: session.presence.session_id.clone(),
                    display_name: session.presence.display_name.clone(),
                    color_rgb: session.presence.color_rgb,
                    selection: selection.clone(),
                    flag,
                    active_at: session.active_at,
                })
            })
            .collect();
        shown.sort_by(|a, b| b.active_at.total_cmp(&a.active_at));
        shown.truncate(MOST_CARETS);
        shown.reverse();
        shown
    }

    /// The opacity of `session`'s flag at `now`: shown while the view follows its person or the
    /// pointer rests near it, faded in after each move and out from [`FLAG_HOLD_MS`] after it,
    /// and after the pointer leaves it as after a move that needs no fade-in.
    fn flag_opacity(&self, session: &Session, now: f64) -> f32 {
        let id = &session.presence.session_id;
        if self.following.as_ref() == Some(&session.presence.actor_id)
            || self.hover.over.as_ref() == Some(id)
        {
            return 1.0;
        }
        let moved = flag_curve(now - session.moved_at, self.fades);
        let hovered = self
            .hover
            .left
            .as_ref()
            .filter(|(left, _)| left == id)
            .map_or(0.0, |(_, at)| fade_out_curve(now - at, self.fades));
        moved.max(hovered)
    }

    /// Notes that the pointer rests near the caret of `session` at `now`, or near none.
    /// Returns whether that changed.
    pub fn hover(&mut self, session: Option<&str>, now: f64) -> bool {
        if self.hover.over.as_deref() == session {
            return false;
        }
        if let Some(left) = self.hover.over.take() {
            self.hover.left = Some((left, now));
        }
        self.hover.over = session.map(str::to_owned);
        true
    }

    /// Shows the flag of the most recently active session of the person `actor_id` as after an
    /// update, as a jump to them does, and returns that session's presence.
    pub fn jump(&mut self, actor_id: &str, now: f64) -> Option<Presence> {
        let session = self
            .sessions
            .iter_mut()
            .filter(|session| session.presence.actor_id == actor_id)
            .max_by(|a, b| a.active_at.total_cmp(&b.active_at))?;
        session.moved_at = now;
        Some(session.presence.clone())
    }

    /// The presence of the most recently active session of the person `actor_id`.
    #[must_use]
    pub fn last_of(&self, actor_id: &str) -> Option<&Presence> {
        self.sessions
            .iter()
            .filter(|session| session.presence.actor_id == actor_id)
            .max_by(|a, b| a.active_at.total_cmp(&b.active_at))
            .map(|session| &session.presence)
    }

    /// Follows the person `actor_id`, or nobody; returns whether that changed. A person who is
    /// not in the document cannot be followed.
    pub fn follow(&mut self, actor_id: Option<&str>) -> bool {
        let actor_id = actor_id.filter(|actor| {
            self.sessions
                .iter()
                .any(|session| session.presence.actor_id == *actor)
        });
        if self.following.as_deref() == actor_id {
            return false;
        }
        self.following = actor_id.map(str::to_owned);
        true
    }

    /// The person whom the view follows.
    #[must_use]
    pub fn following(&self) -> Option<&str> {
        self.following.as_deref()
    }

    /// The display name of the person `actor_id`, also while they wait to leave the stack.
    #[must_use]
    pub fn name_of(&self, actor_id: &str) -> Option<&str> {
        self.people
            .iter()
            .find(|person| person.actor_id == actor_id)
            .map(|person| person.last.display_name.as_str())
    }

    /// The next moment after `now` at which the drawing changes without a new list: a flag or
    /// an avatar that fades on (the next frame), a flag or a hover that ends, a person who goes
    /// idle or leaves the stack.
    #[must_use]
    pub fn next_change(&self, now: f64) -> Option<NextChange> {
        let mut fading = false;
        let mut at: Option<f64> = None;
        let mut take = |moment: f64| {
            if moment > now {
                at = Some(at.map_or(moment, |earlier: f64| earlier.min(moment)));
            }
        };
        for session in &self.sessions {
            let since = now - session.moved_at;
            if self.fades
                && (since < FLAG_FADE_IN_MS
                    || (FLAG_HOLD_MS..FLAG_HOLD_MS + FLAG_FADE_OUT_MS).contains(&since))
            {
                fading = true;
            }
            take(session.moved_at + FLAG_HOLD_MS);
            take(session.moved_at + FLAG_HOLD_MS + FLAG_FADE_OUT_MS);
            take(session.active_at + IDLE_AFTER_MS);
        }
        if let Some((_, left)) = &self.hover.left {
            let since = now - left;
            if self.fades && (FLAG_HOLD_MS..FLAG_HOLD_MS + FLAG_FADE_OUT_MS).contains(&since) {
                fading = true;
            }
            take(left + FLAG_HOLD_MS);
            take(left + FLAG_HOLD_MS + FLAG_FADE_OUT_MS);
        }
        for person in &self.people {
            if self.fades && now - person.came_at < ARRIVAL_FADE_MS {
                fading = true;
            }
            take(person.active_at + IDLE_AFTER_MS);
            if let Some(left) = person.left_at {
                take(left + LEAVE_AFTER_MS);
            }
        }
        if fading {
            Some(NextChange::NextFrame)
        } else {
            at.map(|at| NextChange::At(at - now))
        }
    }
}

/// When the drawing of the presences changes next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NextChange {
    /// At the next frame, while something fades.
    NextFrame,
    /// After these milliseconds.
    At(f64),
}

/// The opacity of a flag `since` milliseconds after the update that showed it: it fades in
/// over [`FLAG_FADE_IN_MS`], holds until [`FLAG_HOLD_MS`] and fades out over
/// [`FLAG_FADE_OUT_MS`]; without fades it shows at once and goes at the end.
#[must_use]
pub fn flag_curve(since: f64, fades: bool) -> f32 {
    if since < 0.0 {
        return 0.0;
    }
    let fade_in = if fades {
        fraction(since, FLAG_FADE_IN_MS)
    } else {
        1.0
    };
    fade_in.min(fade_out_curve(since, fades))
}

/// The opacity of a flag `since` milliseconds after the moment that showed it without a
/// fade-in: whole until [`FLAG_HOLD_MS`], then fading out over [`FLAG_FADE_OUT_MS`], or gone at
/// once at the end without fades.
fn fade_out_curve(since: f64, fades: bool) -> f32 {
    let end = FLAG_HOLD_MS + FLAG_FADE_OUT_MS;
    if !(0.0..end).contains(&since) {
        0.0
    } else if !fades || since < FLAG_HOLD_MS {
        1.0
    } else {
        1.0 - fraction(since - FLAG_HOLD_MS, FLAG_FADE_OUT_MS)
    }
}

/// `part` of `whole` as a share from 0 to 1.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a share from 0 to 1 fits an f32"
)]
fn fraction(part: f64, whole: f64) -> f32 {
    (part / whole).clamp(0.0, 1.0) as f32
}

/// Whether the reader typed in the last flag time and their caret lies within
/// [`TYPING_LINES`] lines of the remote caret from `top` to `bottom`, a line being the remote
/// caret's height.
fn reader_types_near(reader: ReaderTyping, (top, bottom): (f64, f64), now: f64) -> bool {
    let line = (bottom - top).max(1.0);
    let reach = TYPING_LINES * line;
    now - reader.typed_at < FLAG_HOLD_MS + FLAG_FADE_OUT_MS
        && reader.caret.1 > top - reach
        && reader.caret.0 < bottom + reach
}

/// A remote caret's box in the viewport and the width of its flag, for [`place_flags`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlagCaret {
    /// The caret's left edge, in CSS pixels of the viewport.
    pub left: f64,
    /// The caret's top.
    pub top: f64,
    /// The caret's bottom.
    pub bottom: f64,
    /// The width of the flag with the caret's name, its padding included.
    pub width: f64,
}

/// What a placed flag holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagLabel {
    /// The name of the caret of this index of the list.
    Name(usize),
    /// "+N" for the carets at one spot past the first [`FLAGS_AT_ONE_SPOT`].
    More(usize),
}

/// A flag's place in the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedFlag {
    /// What it holds.
    pub label: FlagLabel,
    /// The caret whose spot it stands at, an index of the list.
    pub caret: usize,
    /// Its left edge, in CSS pixels of the viewport.
    pub left: f64,
    /// Its top.
    pub top: f64,
    /// Its width.
    pub width: f64,
    /// Whether it stands below its caret, because above it would pass the canvas's top.
    pub below: bool,
}

/// Places the flags of `carets`, the least recently active first, in a canvas `canvas_width`
/// wide. A flag's bottom stands [`FLAG_RISE`] above its caret's top and its left edge on the
/// caret's. Carets within [`SPOT_REACH`] of each other on one line share a spot, where the flags
/// stack upward [`FLAG_STACK_GAP`] apart, the most recently active nearest the caret, and from
/// the third a "+N" flag of `more_width(N)` takes the place of the rest. A stack whose top would
/// pass the canvas's top goes below the caret, and a flag whose right end would pass the
/// canvas's right edge moves left until it ends [`FLAG_EDGE_INSET`] inside.
#[must_use]
pub fn place_flags(
    carets: &[FlagCaret],
    canvas_width: f64,
    mut more_width: impl FnMut(usize) -> f64,
) -> Vec<PlacedFlag> {
    let mut spots: Vec<Vec<usize>> = Vec::new();
    for at in (0..carets.len()).rev() {
        let Some(caret) = carets.get(at) else {
            continue;
        };
        let spot = spots.iter_mut().find(|spot| {
            spot.first()
                .and_then(|&first| carets.get(first))
                .is_some_and(|first| {
                    (first.left - caret.left).abs() <= SPOT_REACH
                        && caret.top < first.bottom
                        && first.top < caret.bottom
                })
        });
        match spot {
            Some(spot) => spot.push(at),
            None => spots.push(vec![at]),
        }
    }
    let mut placed = Vec::new();
    for spot in spots {
        let Some(base) = spot.first().and_then(|&first| carets.get(first)) else {
            continue;
        };
        let mut labels: Vec<(FlagLabel, f64)> = spot
            .iter()
            .take(FLAGS_AT_ONE_SPOT)
            .filter_map(|&at| Some((FlagLabel::Name(at), carets.get(at)?.width)))
            .collect();
        if spot.len() > FLAGS_AT_ONE_SPOT {
            let rest = spot.len() - FLAGS_AT_ONE_SPOT;
            labels.push((FlagLabel::More(rest), more_width(rest)));
        }
        let count = labels.len() as f64;
        let height = count * FLAG_HEIGHT + (count - 1.0).max(0.0) * FLAG_STACK_GAP;
        let below = base.top - FLAG_RISE - height < 0.0;
        for (step, (label, width)) in labels.into_iter().enumerate() {
            let step = step as f64 * (FLAG_HEIGHT + FLAG_STACK_GAP);
            let top = if below {
                base.bottom + FLAG_RISE + step
            } else {
                base.top - FLAG_RISE - FLAG_HEIGHT - step
            };
            let most_left = canvas_width - FLAG_EDGE_INSET - width;
            let caret = match label {
                FlagLabel::Name(at) => at,
                FlagLabel::More(_) => spot.first().copied().unwrap_or_default(),
            };
            let left = carets.get(caret).map_or(base.left, |caret| caret.left);
            placed.push(PlacedFlag {
                label,
                caret,
                left: left.min(most_left).max(0.0),
                top,
                width,
                below,
            });
        }
    }
    placed
}

/// The square at the top of a remote caret whose flag is hidden: its left edge on the caret's,
/// from [`SQUARE_RISE`] above the caret's top, as a box `(left, top, size)` of the viewport.
#[must_use]
pub fn square_of(caret_left: f64, caret_top: f64) -> (f64, f64, f64) {
    (caret_left, caret_top - SQUARE_RISE, SQUARE_SIZE)
}

/// The scroll in CSS pixels, down for a positive number, that puts a caret from `top` to
/// `bottom` of the viewport one third down a canvas `height` tall, unless it lies in the
/// canvas whole.
#[must_use]
pub fn jump_scroll((top, bottom): (f64, f64), height: f64) -> f64 {
    if top >= 0.0 && bottom <= height {
        0.0
    } else {
        top - height * JUMP_HEIGHT
    }
}

/// The least scroll in CSS pixels, down for a positive number, that keeps a caret from `top` to
/// `bottom` of the viewport in the middle 60% of a canvas `height` tall.
#[must_use]
pub fn follow_scroll((top, bottom): (f64, f64), height: f64) -> f64 {
    let (from, to) = (height * FOLLOW_MARGIN, height * (1.0 - FOLLOW_MARGIN));
    // A caret taller than the middle band keeps its top at the band's top.
    if bottom - top > to - from || top < from {
        top - from
    } else if bottom > to {
        bottom - to
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_gives_its_access() {
        assert_eq!(Role::Owner.access(), EditingAccess::Edit);
        assert_eq!(Role::Editor.access(), EditingAccess::Edit);
        assert_eq!(Role::Commenter.access(), EditingAccess::Comment);
        assert_eq!(Role::Viewer.access(), EditingAccess::View);
    }

    fn presence(session: &str, actor: &str, focus: Option<usize>) -> Presence {
        Presence {
            session_id: session.to_owned(),
            actor_id: actor.to_owned(),
            display_name: format!("Person {actor}"),
            email: None,
            avatar_url: None,
            color_rgb: 0x00a3_5a00,
            role: Role::Editor,
            kind: ActorKind::Person,
            selection: focus.map(SharedSelection::caret),
            view_top: None,
            view_top_cursor: None,
            inactive_ms: 0.0,
        }
    }

    fn no_tops(_: &SharedSelection) -> Option<(f64, f64)> {
        None
    }

    #[test]
    fn a_flag_fades_in_holds_and_is_gone_at_one_and_a_half_seconds() {
        assert!((flag_curve(0.0, true) - 0.0).abs() < 1e-6);
        assert!((flag_curve(50.0, true) - 0.5).abs() < 1e-6);
        assert!((flag_curve(100.0, true) - 1.0).abs() < 1e-6);
        assert!((flag_curve(1_299.0, true) - 1.0).abs() < 1e-6);
        assert!((flag_curve(1_400.0, true) - 0.5).abs() < 1e-6);
        assert!(flag_curve(1_500.0, true).abs() < 1e-6);
        assert!(flag_curve(-1.0, true).abs() < 1e-6);
        // Reduced motion shows and hides it at once.
        assert!((flag_curve(0.0, false) - 1.0).abs() < 1e-6);
        assert!((flag_curve(1_499.0, false) - 1.0).abs() < 1e-6);
        assert!(flag_curve(1_500.0, false).abs() < 1e-6);
    }

    #[test]
    fn a_move_shows_the_flag_again_and_a_still_caret_keeps_its_time() {
        let mut presences = Presences::new();
        presences.set(vec![presence("s1", "a", Some(4))], 0.0);
        let flag = |presences: &Presences, now| presences.carets(now, None, no_tops)[0].flag;
        assert!((flag(&presences, 500.0) - 1.0).abs() < 1e-6);
        // The same place again does not move the flag's time.
        presences.set(vec![presence("s1", "a", Some(4))], 1_000.0);
        assert!(flag(&presences, 1_600.0).abs() < 1e-6);
        // A move shows it again.
        presences.set(vec![presence("s1", "a", Some(5))], 2_000.0);
        assert!((flag(&presences, 2_050.0) - 0.5).abs() < 1e-6);
    }

    /// The presence of the session `s1` of `a` at `focus`, which last acted `inactive_ms` ago.
    fn acted(focus: Option<usize>, inactive_ms: f64) -> Presence {
        Presence {
            inactive_ms,
            ..presence("s1", "a", focus)
        }
    }

    #[test]
    fn a_position_that_comes_back_with_no_action_shows_no_flag() {
        let mut presences = Presences::new();
        let flag = |presences: &Presences, now| presences.carets(now, None, no_tops)[0].flag;
        presences.set(vec![acted(Some(4), 0.0)], 0.0);
        // The reader types, and the page leaves the position out during the flag's time; the
        // save gives it back, moved by the reader's text, with no action of the session.
        presences.set(vec![acted(None, 1_100.0)], 1_100.0);
        presences.set(vec![acted(Some(9), 1_200.0)], 1_200.0);
        assert!((flag(&presences, 1_250.0) - 1.0).abs() < 1e-6);
        assert!(flag(&presences, 1_500.0).abs() < 1e-6);
        // Later, the same again: the flag stays out.
        presences.set(vec![acted(None, 5_000.0)], 5_000.0);
        presences.set(vec![acted(Some(14), 8_000.0)], 8_000.0);
        assert!(flag(&presences, 8_000.0).abs() < 1e-6);
        assert!(flag(&presences, 8_050.0).abs() < 1e-6);
        assert!(flag(&presences, 9_000.0).abs() < 1e-6);
    }

    #[test]
    fn a_session_that_acted_while_its_position_was_away_shows_its_flag_when_it_comes_back() {
        let mut presences = Presences::new();
        let flag = |presences: &Presences, now| presences.carets(now, None, no_tops)[0].flag;
        presences.set(vec![acted(Some(4), 0.0)], 0.0);
        // The reader's edit leaves the position out, and the session moves meanwhile.
        presences.set(vec![acted(None, 5_000.0)], 5_000.0);
        presences.set(vec![acted(None, 0.0)], 6_000.0);
        presences.set(vec![acted(Some(9), 2_000.0)], 8_000.0);
        assert!((flag(&presences, 8_050.0) - 0.5).abs() < 1e-6);

        // The session's own typing leaves its position out until its save, and the time of that
        // action comes 30 ms earlier in a later list, as a faster message gives it.
        presences.set(vec![acted(None, 0.0)], 20_000.0);
        presences.set(vec![acted(Some(30), 3_030.0)], 23_000.0);
        assert!((flag(&presences, 23_050.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn people_keep_the_order_in_which_they_came_and_leave_ten_seconds_after_their_last_session() {
        let mut presences = Presences::new();
        presences.set(vec![presence("s1", "a", None)], 0.0);
        presences.set(
            vec![presence("s2", "b", None), presence("s1", "a", None)],
            100.0,
        );
        let order = |presences: &Presences, now| -> Vec<String> {
            presences
                .avatars(now)
                .into_iter()
                .map(|avatar| avatar.actor_id)
                .collect()
        };
        assert_eq!(order(&presences, 200.0), ["a", "b"]);
        // A reload closes a's session and opens another within ten seconds.
        presences.set(vec![presence("s2", "b", None)], 1_000.0);
        assert_eq!(order(&presences, 5_000.0), ["a", "b"]);
        presences.set(
            vec![presence("s2", "b", None), presence("s3", "a", None)],
            6_000.0,
        );
        assert_eq!(order(&presences, 20_000.0), ["a", "b"]);
        // b leaves for good.
        presences.set(vec![presence("s3", "a", None)], 30_000.0);
        presences.prune(39_999.0);
        assert_eq!(order(&presences, 39_999.0), ["a", "b"]);
        presences.prune(40_000.0);
        assert_eq!(order(&presences, 40_000.0), ["a"]);
    }

    #[test]
    fn an_idle_person_shows_at_half_opacity_and_loses_the_caret() {
        let mut presences = Presences::new();
        let mut idle = presence("s1", "a", Some(3));
        idle.inactive_ms = IDLE_AFTER_MS;
        presences.set(vec![idle, presence("s2", "b", Some(9))], 1_000.0);
        // After the avatars' arrival fade.
        let avatars = presences.avatars(1_000.0 + ARRIVAL_FADE_MS);
        assert!(avatars[0].idle);
        assert!((avatars[0].opacity - IDLE_OPACITY).abs() < 1e-6);
        assert!(!avatars[1].idle);
        let carets = presences.carets(1_000.0, None, no_tops);
        assert_eq!(carets.len(), 1);
        assert_eq!(carets[0].session_id, "s2");
    }

    #[test]
    fn a_viewer_has_no_caret_and_at_most_twenty_carets_draw() {
        let mut presences = Presences::new();
        let mut list: Vec<Presence> = (0..25)
            .map(|at| {
                let mut one = presence(&format!("s{at}"), &format!("a{at}"), Some(at));
                one.inactive_ms = f64::from(u32::try_from(at).unwrap());
                one
            })
            .collect();
        list[0].role = Role::Viewer;
        presences.set(list, 1_000.0);
        let carets = presences.carets(1_000.0, None, no_tops);
        assert_eq!(carets.len(), MOST_CARETS);
        // The most recent paints last, on top; the viewer s0 draws nothing.
        assert_eq!(carets.last().unwrap().session_id, "s1");
        assert!(carets.iter().all(|caret| caret.session_id != "s0"));
    }

    #[test]
    fn a_flag_hides_while_the_reader_types_within_two_lines() {
        let mut presences = Presences::new();
        presences.set(vec![presence("s1", "a", Some(3))], 0.0);
        let near = ReaderTyping {
            caret: (130.0, 150.0),
            typed_at: 400.0,
        };
        let line = |_: &SharedSelection| Some((100.0, 120.0));
        assert!(presences.carets(500.0, Some(near), line)[0].flag.abs() < 1e-6);
        let far = ReaderTyping {
            caret: (200.0, 220.0),
            ..near
        };
        assert!((presences.carets(500.0, Some(far), line)[0].flag - 1.0).abs() < 1e-6);
        let long_ago = ReaderTyping {
            typed_at: -2_000.0,
            ..near
        };
        assert!((presences.carets(500.0, Some(long_ago), line)[0].flag - 1.0).abs() < 1e-6);
    }

    #[test]
    fn hover_and_follow_show_the_flag() {
        let mut presences = Presences::new();
        presences.set(vec![presence("s1", "a", Some(3))], 0.0);
        let flag = |presences: &Presences, now| presences.carets(now, None, no_tops)[0].flag;
        assert!(flag(&presences, 5_000.0).abs() < 1e-6);
        assert!(presences.hover(Some("s1"), 5_000.0));
        assert!((flag(&presences, 9_000.0) - 1.0).abs() < 1e-6);
        assert!(presences.hover(None, 9_000.0));
        assert!((flag(&presences, 10_200.0) - 1.0).abs() < 1e-6);
        assert!(flag(&presences, 10_500.0).abs() < 1e-6);
        assert!(presences.follow(Some("a")));
        assert!((flag(&presences, 20_000.0) - 1.0).abs() < 1e-6);
        // The followed person's leaving stops follow mode.
        assert!(presences.set(Vec::new(), 21_000.0));
        assert_eq!(presences.following(), None);
    }

    #[test]
    fn a_jump_shows_the_flag_of_the_persons_last_active_session() {
        let mut presences = Presences::new();
        let mut older = presence("s1", "a", Some(3));
        older.inactive_ms = 5_000.0;
        presences.set(vec![older, presence("s2", "a", Some(8))], 10_000.0);
        let jumped = presences.jump("a", 20_000.0).unwrap();
        assert_eq!(jumped.session_id, "s2");
        let carets = presences.carets(20_050.0, None, no_tops);
        let s2 = carets
            .iter()
            .find(|caret| caret.session_id == "s2")
            .unwrap();
        assert!((s2.flag - 0.5).abs() < 1e-6);
        assert_eq!(presences.avatars(20_050.0).len(), 1);
    }

    #[test]
    fn flags_stack_at_one_spot_and_keep_inside_the_canvas() {
        let caret = |left: f64, top: f64| FlagCaret {
            left,
            top,
            bottom: top + 20.0,
            width: 80.0,
        };
        // Three carets at one spot, the last the most recent, and one apart.
        let carets = [
            caret(100.0, 200.0),
            caret(102.0, 200.0),
            caret(101.0, 200.0),
            caret(400.0, 200.0),
        ];
        let placed = place_flags(&carets, 1_000.0, |_| 30.0);
        let tops: Vec<(FlagLabel, f64)> =
            placed.iter().map(|flag| (flag.label, flag.top)).collect();
        assert_eq!(
            tops,
            [
                (FlagLabel::Name(3), 183.0),
                (FlagLabel::Name(2), 183.0),
                (FlagLabel::Name(1), 165.0),
                (FlagLabel::More(1), 147.0),
            ]
        );
        // Near the top the flag goes below the caret; near the right edge it moves left.
        let edge = place_flags(&[caret(990.0, 5.0)], 1_000.0, |_| 30.0);
        assert!(edge[0].below);
        assert!((edge[0].top - 26.0).abs() < 1e-9);
        assert!((edge[0].left - 916.0).abs() < 1e-9);
    }

    #[test]
    fn a_jump_puts_the_caret_a_third_down_unless_it_is_in_view_and_follow_keeps_the_middle() {
        assert!(jump_scroll((100.0, 120.0), 600.0).abs() < 1e-9);
        assert!((jump_scroll((900.0, 920.0), 600.0) - 700.0).abs() < 1e-9);
        assert!((jump_scroll((-300.0, -280.0), 600.0) + 500.0).abs() < 1e-9);
        assert!(follow_scroll((300.0, 320.0), 600.0).abs() < 1e-9);
        assert!((follow_scroll((500.0, 520.0), 600.0) - 40.0).abs() < 1e-9);
        assert!((follow_scroll((50.0, 70.0), 600.0) + 70.0).abs() < 1e-9);
    }

    #[test]
    fn a_new_version_moves_the_shared_positions() {
        let mut presences = Presences::new();
        presences.set(vec![presence("s1", "a", Some(10))], 0.0);
        presences.map_positions(|at, _| at + 5);
        assert_eq!(presences.carets(0.0, None, no_tops)[0].selection.focus, 15);
    }

    #[test]
    fn the_readers_typing_before_a_caret_moves_it_and_its_echo_shows_no_flag() {
        let flag = |presences: &Presences, now| presences.carets(now, None, no_tops)[0].flag;
        let mut typed = Presences::new();
        typed.set(vec![presence("s1", "a", Some(10))], 0.0);
        // The reader types one byte before the caret: the caret stays on its character.
        typed.map_positions(|at, _| at + 1);
        assert_eq!(typed.carets(0.0, None, no_tops)[0].selection.focus, 11);
        // The session's next presence gives the place in the new text, which is no move.
        typed.set(vec![presence("s1", "a", Some(11))], 2_000.0);
        assert!(flag(&typed, 2_050.0).abs() < 1e-6);
        // Without the reader's move, the same presence is a move, which shows the flag.
        let mut still = Presences::new();
        still.set(vec![presence("s1", "a", Some(10))], 0.0);
        still.set(vec![presence("s1", "a", Some(11))], 2_000.0);
        assert!((flag(&still, 2_050.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_new_shared_position_of_the_same_place_is_no_move() {
        let at = |focus: usize, cursor: u8| {
            let mut one = presence("s1", "a", Some(focus));
            if let Some(selection) = &mut one.selection {
                selection.focus_cursor = Some(SharedPosition::new(vec![cursor]));
            }
            one
        };
        let mut presences = Presences::new();
        presences.set(vec![at(10, 1)], 0.0);
        presences.set(vec![at(10, 2)], 2_000.0);
        let carets = presences.carets(2_050.0, None, no_tops);
        assert!(carets[0].flag.abs() < 1e-6);
        assert_eq!(
            carets[0].selection.focus_cursor,
            Some(SharedPosition::new(vec![2]))
        );
    }

    #[test]
    fn the_places_move_with_their_shared_positions() {
        let mut presences = Presences::new();
        let mut one = presence("s1", "a", Some(4));
        if let Some(selection) = &mut one.selection {
            selection.anchor = 2;
            selection.focus_cursor = Some(SharedPosition::new(vec![7]));
        }
        one.view_top = Some(1);
        one.view_top_cursor = Some(SharedPosition::new(vec![8]));
        presences.set(vec![one], 0.0);
        // A place with a shared position goes where it names, and one without moves by the
        // change.
        presences.map_positions(|at, cursor| match cursor.map(SharedPosition::bytes) {
            Some([7]) => 40,
            Some([8]) => 30,
            _ => at + 100,
        });
        let caret = &presences.carets(0.0, None, no_tops)[0];
        assert_eq!((caret.selection.anchor, caret.selection.focus), (102, 40));
        assert_eq!(
            presences.last_of("a").and_then(|one| one.view_top),
            Some(30)
        );
    }

    #[test]
    fn a_shared_position_reads_from_base64_within_its_limit() {
        let shared = SharedPosition::new(vec![0, 1, 2, 250, 255]);
        let text = shared.to_base64();
        assert_eq!(text, "AAEC+v8=");
        assert_eq!(SharedPosition::from_base64(&text), Some(shared));
        assert_eq!(SharedPosition::from_base64(""), None);
        assert_eq!(SharedPosition::from_base64("not base64!"), None);
        let longest = "A".repeat(SHARED_POSITION_BASE64_MOST);
        assert!(SharedPosition::from_base64(&longest).is_some());
        let longer = "A".repeat(SHARED_POSITION_BASE64_MOST + 4);
        assert_eq!(SharedPosition::from_base64(&longer), None);
    }
}
