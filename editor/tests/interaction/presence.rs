//! The other people of the live room in the view: their carets and name flags, the jump to a
//! person, follow mode and what ends it, the reader's presence that the host hears, and a new
//! version that keeps the reader's place.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use f_office_editor::chrome::EditorShell;
use f_office_editor::contract::{DocHost, HostAction, HostCapabilities, SyncStatus};
use f_office_editor::doc::{DocSession, load_native_system_fonts};
use f_office_editor::host::{AppHost, HostedView, font_families, hosted_view, open_document};
use f_office_editor::presence::{
    ActorKind, FLAG_HEIGHT, FLAG_RISE, LocalPresence, Presence, Role, SharedSelection,
};
use f_office_editor::view::EditorView;
use gpui::{
    Bounds, Entity, Focusable as _, Modifiers, Pixels, ScrollDelta, ScrollEvent, TestAppContext,
    TouchPhase, VisualTestContext, point, px, size,
};

use crate::support::{open, open_shell, place_caret, plain, selection, text};

/// A presence of the session `session_id` of the person `actor_id`, an editor, with the caret at
/// `caret`.
fn presence(session_id: &str, actor_id: &str, caret: usize) -> Presence {
    Presence {
        session_id: session_id.to_owned(),
        actor_id: actor_id.to_owned(),
        display_name: format!("Person {actor_id}"),
        email: None,
        avatar_url: None,
        color_rgb: 0x1a73e8,
        role: Role::Editor,
        kind: ActorKind::Person,
        selection: Some(SharedSelection::caret(caret)),
        view_top: None,
        view_top_cursor: None,
        inactive_ms: 0.0,
    }
}

/// A document of `count` numbered paragraphs, long enough to scroll.
fn long_document(count: usize) -> Vec<u8> {
    let paragraphs: Vec<String> = (1..=count)
        .map(|number| format!("Paragraph {number} of the test document."))
        .collect();
    let texts: Vec<&str> = paragraphs.iter().map(String::as_str).collect();
    plain(&texts)
}

/// The byte offset of `needle` in the body text.
fn offset_of(view: &Entity<EditorView>, cx: &mut VisualTestContext, needle: &str) -> usize {
    text(view, cx)
        .find(needle)
        .expect("the text holds the needle")
}

/// Draws the view again a few milliseconds later, so that a flag that came in this frame has
/// begun to fade in.
fn redraw(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    std::thread::sleep(Duration::from_millis(5));
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// The bounds of the name flag that the view draws for the session of `selector`
/// (`remote-flag-` and the session's ID).
fn flag_bounds(cx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector)
}

/// The top of the caret under the flag `flag`, which stands [`FLAG_RISE`] above it.
fn caret_top_under(flag: Bounds<Pixels>) -> f64 {
    f64::from(f32::from(flag.bottom())) + FLAG_RISE
}

fn canvas_height(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f64 {
    view.read_with(cx, |view, _| {
        f64::from(f32::from(view.canvas_bounds().size.height))
    })
}

/// An editor's caret shows its name flag right above it, 16 px high; a viewer's session shows no
/// caret and no flag.
#[gpui::test]
fn a_remote_caret_shows_its_flag_and_a_viewer_shows_none(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &long_document(8));
    let at = offset_of(&view, cx, "Paragraph 3");
    let mut viewer = presence("s2", "b", at);
    viewer.role = Role::Viewer;
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![presence("s1", "a", at), viewer], true, cx);
    });
    redraw(&view, cx);
    let flag = flag_bounds(cx, "remote-flag-s1").expect("the editor's flag shows");
    assert!(
        (f64::from(f32::from(flag.size.height)) - FLAG_HEIGHT).abs() < 0.5,
        "the flag is {:?} high",
        flag.size.height
    );
    assert!(
        flag_bounds(cx, "remote-flag-s2").is_none(),
        "a viewer has no flag"
    );
    // The flag stands on the caret: it is not the reader's own caret, which stays at the start.
    assert_eq!(selection(&view, cx), 0..0);
}

/// A jump to a person whose caret is out of view puts the caret one third down the view, and
/// shows the person's flag.
#[gpui::test]
fn a_jump_puts_the_caret_a_third_down_the_view(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &long_document(160));
    let at = offset_of(&view, cx, "Paragraph 90 ");
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![presence("s1", "a", at)], true, cx);
    });
    let before = view.read_with(cx, |view, _| view.scroll_y());
    let jumped = view.update(cx, |view, cx| view.jump_to_collaborator("a", cx));
    assert!(jumped, "the person has a caret to go to");
    redraw(&view, cx);
    let after = view.read_with(cx, |view, _| view.scroll_y());
    assert!(
        after > before,
        "the view scrolled down from {before} to {after}"
    );
    let flag = flag_bounds(cx, "remote-flag-s1").expect("the flag shows after the jump");
    let caret_top = caret_top_under(flag);
    let third = canvas_height(&view, cx) / 3.0;
    assert!(
        (caret_top - third).abs() < 2.0,
        "the caret's top is {caret_top}, one third down is {third}"
    );
    assert!(
        !view.update(cx, |view, cx| view.jump_to_collaborator("nobody", cx)),
        "a person who is not in the document has no place"
    );
}

/// Follow mode keeps the followed caret in the middle of the view as it moves, and a scroll of
/// the reader's own ends it.
#[gpui::test]
fn follow_mode_keeps_the_caret_in_view_until_the_reader_scrolls(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &long_document(160));
    let first = offset_of(&view, cx, "Paragraph 2 ");
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![presence("s1", "a", first)], true, cx);
    });
    assert!(view.update(cx, |view, cx| view.set_following(Some("a"), cx)));
    assert!(view.update(cx, |view, _| view.take_following_changed()));
    let far = offset_of(&view, cx, "Paragraph 120 ");
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![presence("s1", "a", far)], true, cx);
    });
    redraw(&view, cx);
    let height = canvas_height(&view, cx);
    let flag = flag_bounds(cx, "remote-flag-s1").expect("the followed caret is in view");
    let caret_top = caret_top_under(flag);
    assert!(
        caret_top >= height * 0.2 - 1.0 && caret_top <= height * 0.8,
        "the caret's top {caret_top} lies in the middle 60% of {height}"
    );

    let middle = view.read_with(cx, |view, _| view.canvas_bounds().center());
    cx.simulate_event(ScrollEvent {
        position: middle,
        delta: ScrollDelta::Pixels(point(px(0.0), px(-40.0))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    cx.run_until_parked();
    let following = view.read_with(cx, |view, _| {
        view.presences().following().map(str::to_owned)
    });
    assert_eq!(following, None);
    assert!(view.update(cx, |view, _| view.take_following_changed()));
}

/// Escape ends follow mode, and a person who is not in the document cannot be followed.
#[gpui::test]
fn escape_ends_follow_mode(cx: &mut TestAppContext) {
    let (rig, cx) = open_shell(cx, &long_document(8));
    let view = rig.view.clone();
    let at = offset_of(&view, cx, "Paragraph 5");
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![presence("s1", "a", at)], true, cx);
    });
    assert!(!view.update(cx, |view, cx| view.set_following(Some("nobody"), cx)));
    assert!(view.update(cx, |view, cx| view.set_following(Some("a"), cx)));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let following = view.read_with(cx, |view, _| {
        view.presences().following().map(str::to_owned)
    });
    assert_eq!(following, None);
}

/// What the host of the tests hears: each presence of the reader that the view shares, and each
/// change of follow mode.
#[derive(Clone, Default)]
struct PresenceHost {
    shared: Rc<RefCell<Vec<LocalPresence>>>,
    follows: Rc<RefCell<Vec<Option<String>>>>,
}

impl DocHost for PresenceHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities::desktop()
    }

    fn document_title(&self) -> &str {
        "Presence"
    }

    fn sync_status(&self) -> SyncStatus {
        SyncStatus::Saved
    }

    fn send_action(&mut self, action: HostAction) {
        let _ = action;
    }

    fn save_docx(&mut self, bytes: &[u8]) -> Result<(), String> {
        let _ = bytes;
        Ok(())
    }
}

impl AppHost for PresenceHost {
    fn hears_fonts_needed(&self) -> bool {
        false
    }

    fn hears_presence(&self) -> bool {
        true
    }

    fn presence_changed(&mut self, presence: &LocalPresence) {
        self.shared.borrow_mut().push(presence.clone());
    }

    fn following_changed(&mut self, actor_id: Option<&str>) {
        self.follows.borrow_mut().push(actor_id.map(str::to_owned));
    }
}

/// The editor chrome over a hosted view of `docx` with `host`, in a wide focused window.
fn open_hosted<'a>(
    cx: &'a mut TestAppContext,
    docx: &[u8],
    host: PresenceHost,
) -> (
    Entity<HostedView<PresenceHost>>,
    Entity<EditorView>,
    &'a mut VisualTestContext,
) {
    cx.update(gpui_component::init);
    let (fonts, face_count) = load_native_system_fonts();
    assert!(face_count > 0, "the tests need fonts");
    let families = font_families(&fonts);
    let (doc, viewport) = open_document(docx, fonts, face_count).expect("the document opens");
    let slot: Rc<RefCell<Option<Entity<HostedView<PresenceHost>>>>> = Rc::default();
    let kept = slot.clone();
    let (_shell, cx) = cx.add_window_view(move |window, cx| {
        let hosted = hosted_view(doc, viewport, host, families, window, cx);
        let focus = hosted.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        *kept.borrow_mut() = Some(hosted.clone());
        EditorShell::new(hosted, window, cx)
    });
    cx.simulate_resize(size(px(1600.0), px(900.0)));
    cx.run_until_parked();
    let hosted = slot
        .borrow()
        .clone()
        .expect("the window made the hosted view");
    let view = hosted.read_with(cx, |hosted, _| hosted.view().clone());
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    (hosted, view, cx)
}

/// The host hears the reader's caret as a shared position, and each start and end of follow
/// mode.
#[gpui::test]
fn the_host_hears_the_readers_presence_and_follow_mode(cx: &mut TestAppContext) {
    let host = PresenceHost::default();
    let (shared, follows) = (host.shared.clone(), host.follows.clone());
    let (_hosted, view, cx) = open_hosted(cx, &long_document(8), host);
    let at = offset_of(&view, cx, "Paragraph 4");
    place_caret(&view, cx, at);
    // The host hears at most one presence in 50 ms of the wall clock, and then the last one.
    std::thread::sleep(Duration::from_millis(60));
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    let last = shared
        .borrow()
        .last()
        .cloned()
        .expect("the host heard a presence");
    assert_eq!(last.selection, Some(SharedSelection::caret(at)));
    assert!(
        last.view_top.is_some(),
        "the presence holds the view's first line"
    );

    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![presence("s1", "a", 0)], true, cx);
        view.set_following(Some("a"), cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| view.set_following(None, cx));
    cx.run_until_parked();
    assert_eq!(*follows.borrow(), [Some("a".to_owned()), None]);
}

/// A new version of the document, as another writer's edit gives it, keeps the reader's caret on
/// its text: an edit before the caret moves the caret by the text that it added.
#[gpui::test]
fn a_new_version_keeps_the_readers_caret_on_its_text(cx: &mut TestAppContext) {
    let (hosted, view, cx) = open_hosted(cx, &long_document(8), PresenceHost::default());
    let at = offset_of(&view, cx, "Paragraph 6");
    place_caret(&view, cx, at);
    let mut paragraphs: Vec<String> = (1..=8)
        .map(|number| format!("Paragraph {number} of the test document."))
        .collect();
    paragraphs.insert(1, "A paragraph that another writer added.".to_owned());
    let texts: Vec<&str> = paragraphs.iter().map(String::as_str).collect();
    let (fonts, face_count) = load_native_system_fonts();
    let doc = DocSession::open_docx_bytes(fonts, face_count, &plain(&texts), None)
        .expect("the new version opens");
    hosted.update(cx, |hosted, cx| hosted.replace_document(doc, 0.0, cx));
    cx.run_until_parked();
    let moved = offset_of(&view, cx, "Paragraph 6");
    assert!(
        moved > at,
        "the text of the caret moved from {at} to {moved}"
    );
    assert_eq!(selection(&view, cx), moved..moved);
}

/// At a wrap, the reader's presence says on which side of the wrap their caret is, and another
/// editor's caret shows on that side: after End at the end of the line, a caret at the start of
/// the next line in the same byte.
#[gpui::test]
fn a_caret_at_a_wrap_shows_on_its_side(cx: &mut TestAppContext) {
    let paragraph = "The live room shows where the other people of the document write. ".repeat(10);
    let (view, cx) = open(cx, &plain(&[paragraph.trim_end()]));
    place_caret(&view, cx, 0);
    cx.simulate_keystrokes("end");
    let shared = view
        .read_with(cx, |view, _| view.local_presence().selection)
        .expect("the reader shares a selection");
    assert!(
        shared.focus > 0 && shared.focus_line_end,
        "End puts the caret at the end of the first line: {shared:?}"
    );
    // The same byte set by its offset alone is the start of the next line.
    place_caret(&view, cx, shared.focus);
    let at_start = view.read_with(cx, |view, _| view.local_presence().selection);
    assert_eq!(at_start, Some(SharedSelection::caret(shared.focus)));
    let mut at_line_start = presence("s2", "b", shared.focus);
    at_line_start.color_rgb = 0xd93025;
    let mut at_line_end = presence("s1", "a", shared.focus);
    at_line_end.selection = Some(shared);
    view.update(cx, |view, cx| {
        view.set_remote_presences(vec![at_line_end, at_line_start], true, cx);
    });
    redraw(&view, cx);
    let end = caret_top_under(flag_bounds(cx, "remote-flag-s1").expect("the first flag shows"));
    let start = caret_top_under(flag_bounds(cx, "remote-flag-s2").expect("the second flag shows"));
    assert!(
        start - end > 8.0,
        "the caret at the line's end stands one line above the one at the next line's start: {end} and {start}"
    );
}
