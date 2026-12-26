//! The other people's carets in a live room that keeps the document's shared document: the
//! reader's typing before a caret keeps it on its character, a presence that comes late or early
//! lands on the character that its shared position names, the reader's own presence names its
//! places so that another copy reads them back, and a caret that only the reader's edit moved
//! shows no flag.

use std::time::Duration;

use f_office_docs_collab::CollabDoc;
use f_office_editor::contract::{Affinity, EditPosition, EditRange, EditorCommand, Selection};
use f_office_editor::doc::{DocSession, load_native_system_fonts};
use f_office_editor::presence::{
    ActorKind, FLAG_FADE_OUT_MS, FLAG_HOLD_MS, Presence, Role, SharedPosition, SharedSelection,
};
use f_office_editor::view::EditorView;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::support::{place_caret, plain, text};
use crate::window::open_session;

/// The paragraphs of the room's document.
const PARAGRAPHS: [&str; 3] = [
    "First paragraph of the room.",
    "Second paragraph of the room.",
    "Third paragraph of the room.",
];

/// The shared document of the room of the test document, as the room hands it to a copy that
/// joins.
fn room_state() -> Vec<u8> {
    CollabDoc::from_docx(&plain(&PARAGRAPHS))
        .expect("the document is a shared document")
        .export_snapshot()
        .expect("the room writes its document")
}

/// A copy of the room's document `state`, as another person's editor holds it.
fn join(state: &[u8]) -> DocSession {
    let (fonts, face_count) = load_native_system_fonts();
    DocSession::open_room(fonts, face_count, state, None).expect("the copy joins the room")
}

/// The reader's editor of a copy of the room's document `state`.
fn open_room<'a>(
    cx: &'a mut TestAppContext,
    state: &[u8],
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let (view, cx) = open_session(cx, join(state));
    assert!(view.read_with(cx, |view, _| view.doc().in_room()));
    (view, cx)
}

/// The body text of `doc`.
fn doc_text(doc: &DocSession) -> String {
    let flat = doc.flat_text();
    flat.get(0..flat.len()).expect("the body text")
}

/// The byte of the body text of `doc` after the first `needle`.
fn after(doc: &DocSession, needle: &str) -> usize {
    doc_text(doc)
        .find(needle)
        .expect("the text holds the needle")
        + needle.len()
}

/// The shared position of the byte `at` of the body text of `doc`, as a caret there gives it.
fn shared_at(doc: &DocSession, at: usize) -> SharedPosition {
    let position = doc
        .flat_offset_to_edit_position(at)
        .expect("a place of the body");
    SharedPosition::new(doc.encode_position(position).expect("a place of the room"))
}

/// The byte of the body text of `doc` at the place that `shared` names now.
fn offset_of_shared(doc: &DocSession, shared: &SharedPosition) -> usize {
    let position = doc
        .resolve_position(shared.bytes())
        .expect("the copy holds the character");
    doc.edit_position_to_flat_offset(position)
}

/// The presence of the session `session_id` of the person `actor_id`, an editor, with the caret
/// at the byte `at`, and with its shared position when `shared` is given.
fn caret_at(
    session_id: &str,
    actor_id: &str,
    at: usize,
    shared: Option<SharedPosition>,
) -> Presence {
    Presence {
        session_id: session_id.to_owned(),
        actor_id: actor_id.to_owned(),
        display_name: format!("Person {actor_id}"),
        email: None,
        avatar_url: None,
        color_rgb: 0x1a73e8,
        role: Role::Editor,
        kind: ActorKind::Person,
        selection: Some(SharedSelection {
            anchor_cursor: shared.clone(),
            focus_cursor: shared,
            ..SharedSelection::caret(at)
        }),
        view_top: None,
        view_top_cursor: None,
        inactive_ms: 0.0,
    }
}

/// The caret that the reader's view keeps of the person `actor_id`.
fn caret_of(view: &Entity<EditorView>, cx: &mut VisualTestContext, actor_id: &str) -> usize {
    view.read_with(cx, |view, _| {
        view.presences()
            .last_of(actor_id)
            .and_then(|presence| presence.selection.as_ref())
            .map(|selection| selection.focus)
            .expect("the person has a caret")
    })
}

/// The character of the reader's body text at the byte `at`.
fn char_at(view: &Entity<EditorView>, cx: &mut VisualTestContext, at: usize) -> Option<char> {
    text(view, cx)
        .get(at..)
        .and_then(|rest| rest.chars().next())
}

/// The character of the reader's body text at the caret of the person `actor_id`.
fn char_of(view: &Entity<EditorView>, cx: &mut VisualTestContext, actor_id: &str) -> Option<char> {
    let at = caret_of(view, cx, actor_id);
    char_at(view, cx, at)
}

/// Hands the reader's operations since its last take to `to`.
fn hand_over_from_view(view: &Entity<EditorView>, cx: &mut VisualTestContext, to: &mut DocSession) {
    let update = view
        .update(cx, |view, _| view.take_room_update())
        .expect("the reader writes its update")
        .expect("the reader made operations");
    assert!(to.apply_room_update(&update).expect("the copy takes it"));
}

/// The reader's typing before another person's caret, letter by letter, keeps the caret on its
/// character at each letter, for a caret with its shared position and for one with its byte
/// offset alone, as an editor of an older version gives it.
#[gpui::test]
fn typing_before_a_remote_caret_keeps_it_on_its_character(cx: &mut TestAppContext) {
    let state = room_state();
    let other = join(&state);
    let (view, cx) = open_room(cx, &state);
    let shared_caret = after(&other, "Third ");
    let plain_caret = after(&other, "Second ");
    let presences = vec![
        caret_at(
            "s1",
            "shared",
            shared_caret,
            Some(shared_at(&other, shared_caret)),
        ),
        caret_at("s2", "plain", plain_caret, None),
    ];
    view.update(cx, |view, cx| {
        view.set_remote_presences(presences, true, cx)
    });
    assert_eq!(char_of(&view, cx, "shared"), Some('p'));
    assert_eq!(char_of(&view, cx, "plain"), Some('p'));

    place_caret(&view, cx, 0);
    for (typed, letter) in "Hello ".chars().enumerate() {
        cx.simulate_input(&letter.to_string());
        let moved = typed + 1;
        assert_eq!(caret_of(&view, cx, "shared"), shared_caret + moved);
        assert_eq!(caret_of(&view, cx, "plain"), plain_caret + moved);
    }
    assert!(text(&view, cx).starts_with("Hello First"));
    assert_eq!(char_of(&view, cx, "shared"), Some('p'));
    assert_eq!(char_of(&view, cx, "plain"), Some('p'));

    // A new paragraph before both carets keeps them too.
    cx.simulate_keystrokes("enter");
    assert_eq!(char_of(&view, cx, "shared"), Some('p'));
    assert_eq!(char_of(&view, cx, "plain"), Some('p'));
}

/// The reader's typing at another person's caret moves the caret as that person's own editor
/// moves it, so that the person's next presence finds the caret where the reader's view has it.
#[gpui::test]
fn typing_at_a_remote_caret_moves_it_as_its_own_editor_does(cx: &mut TestAppContext) {
    let state = room_state();
    let mut other = join(&state);
    let (view, cx) = open_room(cx, &state);
    let at = after(&other, "Second ");
    let position = other
        .flat_offset_to_edit_position(at)
        .expect("a place of the body");
    other
        .dispatch(EditorCommand::SetSelection(Selection::caret(position)))
        .expect("the other editor places its caret");
    let own = other.session().selection().focus;
    let shared = SharedPosition::new(other.encode_position(own).expect("a place of the room"));
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![caret_at("s1", "b", at, Some(shared))], true, cx);
    });

    place_caret(&view, cx, at);
    cx.simulate_input("XY");
    hand_over_from_view(&view, cx, &mut other);
    let theirs = other.edit_position_to_flat_offset(other.session().selection().focus);
    assert_eq!(doc_text(&other), text(&view, cx));
    assert_eq!(caret_of(&view, cx, "b"), theirs);
}

/// A presence that another person sent before the reader's latest edit, and one whose
/// character the reader's copy does not hold yet, each land on the character that their shared
/// position names: the first at once, and the second when the update that wrote its character
/// comes.
#[gpui::test]
fn a_late_or_an_early_presence_lands_on_its_character(cx: &mut TestAppContext) {
    let state = room_state();
    let mut other = join(&state);
    let (view, cx) = open_room(cx, &state);
    let at = after(&other, "Third ");
    let first = shared_at(&other, at);
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![caret_at("s1", "b", at, Some(first.clone()))], true, cx);
    });

    // The reader types "x", which reaches the other copy, and then "y", which does not yet.
    place_caret(&view, cx, 0);
    cx.simulate_input("x");
    hand_over_from_view(&view, cx, &mut other);
    cx.simulate_input("y");
    // The other copy's presence of its caret, sent after "x" and before "y": its byte offset is
    // one short of the reader's text, and its shared position, written again, names the same
    // character.
    let then = offset_of_shared(&other, &first);
    assert_eq!(then, at + 1);
    let late = caret_at("s1", "b", then, Some(shared_at(&other, then)));
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![late], true, cx)
    });
    assert_eq!(caret_of(&view, cx, "b"), at + 2);
    assert_eq!(char_at(&view, cx, at + 2), Some('p'));

    // The other person types at the start of the second paragraph; their presence, whose caret
    // keeps to the last character that they typed, comes before the update with their text,
    // and the caret lands after their text once the update comes.
    let second = after(&other, "room.\n");
    let start = other
        .flat_offset_to_edit_position(second)
        .expect("a place of the body");
    other
        .dispatch(EditorCommand::ReplaceRange {
            range: EditRange::caret(start),
            text: "B!".to_owned(),
        })
        .expect("the other editor types");
    let typed_end = second + "B!".len();
    let after_typed = other
        .flat_offset_to_edit_position(typed_end)
        .expect("a place of the body");
    let end = EditPosition::new(after_typed.paragraph, after_typed.offset, Affinity::Before);
    let typed = SharedPosition::new(other.encode_position(end).expect("a place of the room"));
    let unknown = view.read_with(cx, |view, _| view.doc().resolve_position(typed.bytes()));
    assert_eq!(unknown, None, "the reader's copy lacks the typed character");
    let early = caret_at("s1", "b", typed_end, Some(typed));
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![early], true, cx)
    });
    let update = other
        .take_room_update()
        .expect("the copy writes its update")
        .expect("the copy made operations");
    assert!(
        view.update(cx, |view, cx| view.apply_room_update(&update, cx))
            .expect("the reader takes the update")
    );
    let caret = caret_of(&view, cx, "b");
    let shown = text(&view, cx);
    assert_eq!(
        shown.get(..caret).map(|before| before.ends_with("B!")),
        Some(true)
    );
    assert_eq!(char_at(&view, cx, caret), Some('S'));
}

/// The reader's presence in a room names its caret and the top of its view by shared positions,
/// which another copy reads back as the same places.
#[gpui::test]
fn the_readers_presence_names_its_places_for_the_other_copies(cx: &mut TestAppContext) {
    let state = room_state();
    let other = join(&state);
    let (view, cx) = open_room(cx, &state);
    let at = after(&other, "Second paragraph");
    place_caret(&view, cx, at);
    let local = view.read_with(cx, |view, _| view.local_presence());
    let selection = local.selection.expect("the reader shares a selection");
    let focus = selection
        .focus_cursor
        .expect("the caret has a shared position");
    let anchor = selection
        .anchor_cursor
        .expect("the anchor has a shared position");
    assert_eq!(offset_of_shared(&other, &focus), at);
    assert_eq!(offset_of_shared(&other, &anchor), at);
    let top = local
        .view_top
        .expect("the reader shares the top of the view");
    let top_cursor = local
        .view_top_cursor
        .expect("the top of the view has a shared position");
    assert_eq!(offset_of_shared(&other, &top_cursor), top);
}

/// A caret that the reader's typing moved shows no flag when the person's next presence gives
/// it at its new place, by its shared position or by its byte offset alone, while a person who
/// moved shows theirs.
#[gpui::test]
fn a_caret_that_only_the_readers_typing_moved_shows_no_flag(cx: &mut TestAppContext) {
    let state = room_state();
    let mut other = join(&state);
    let (view, cx) = open_room(cx, &state);
    let shared_caret = after(&other, "Third ");
    let plain_caret = after(&other, "Second ");
    let mover = after(&other, "First ");
    let first = shared_at(&other, shared_caret);
    view.update(cx, |view, cx| {
        view.set_remote_presences(
            vec![
                caret_at("s1", "shared", shared_caret, Some(first.clone())),
                caret_at("s2", "plain", plain_caret, None),
                caret_at("s3", "mover", mover, None),
            ],
            false,
            cx,
        );
    });
    // Each flag shows after the presences come, and is gone after its time.
    std::thread::sleep(Duration::from_millis(
        (FLAG_HOLD_MS + FLAG_FADE_OUT_MS) as u64 + 100,
    ));
    place_caret(&view, cx, 0);
    cx.simulate_input("Hi ");
    hand_over_from_view(&view, cx, &mut other);
    let moved = |at: usize| at + "Hi ".len();
    let again = offset_of_shared(&other, &first);
    assert_eq!(again, moved(shared_caret));
    view.update(cx, |view, cx| {
        view.set_remote_presences(
            vec![
                caret_at("s1", "shared", again, Some(shared_at(&other, again))),
                caret_at("s2", "plain", moved(plain_caret), None),
                caret_at("s3", "mover", moved(mover) + 2, None),
            ],
            false,
            cx,
        );
    });
    let flags: Vec<(String, f32)> = view.read_with(cx, |view, _| {
        view.presences()
            .carets(f_office_editor::latency::now_ms(), None, |_| None)
            .into_iter()
            .map(|caret| (caret.session_id, caret.flag))
            .collect()
    });
    let flag = |session: &str| {
        flags
            .iter()
            .find(|(id, _)| id == session)
            .map(|(_, flag)| *flag)
            .expect("the session has a caret")
    };
    assert!(flag("s1").abs() < 1e-6, "{flags:?}");
    assert!(flag("s2").abs() < 1e-6, "{flags:?}");
    assert!((flag("s3") - 1.0).abs() < 1e-6, "{flags:?}");
}
