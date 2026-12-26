//! The presences in the document view: the other people's carets, flags and selections on the
//! pages, the jump to a person, **follow mode**, the reader's own shared position, and the
//! **scroll anchor** that keeps the reader's text in place when another writer's version of the
//! document comes.

use std::cell::OnceCell;
use std::sync::Arc;

use f_office_docs::{Rect, TextPlace, TextRange};
use f_office_docx::TextStory;
use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, TextRun, Window, div, px, rgb,
};

use super::{
    FLAG_CORNER, FLAG_HEIGHT, FLAG_NAME_WIDTH, FLAG_PADDING, FLAG_TEXT_SIZE, FlagCaret, FlagLabel,
    HOVER_REACH, NextChange, PlacedFlag, Presence, ReaderTyping, SharedPosition, SharedSelection,
    ShownCaret, follow_scroll, jump_scroll, place_flags,
};
use crate::contract::{EditPosition, EditRange};
use crate::doc::DocSession;
use crate::flat_text::{FlatText, FlatTextChange};
use crate::latency;
use crate::overlays::{MarkKind, RemoteCaret};
use crate::view::EditorView;

/// What the reader's own session shares with the live room: its selection and the top of its
/// view, as byte offsets of the body's flat text with their **shared positions** in the room's
/// shared document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalPresence {
    /// The selection, a caret when collapsed.
    pub selection: Option<SharedSelection>,
    /// The byte of the body's flat text on the first line of the view.
    pub view_top: Option<usize>,
    /// The shared position of that place; none outside a live room that keeps a shared
    /// document.
    pub view_top_cursor: Option<SharedPosition>,
}

/// The other people's carets, selections and flags of one frame.
#[derive(Default)]
pub(crate) struct RemoteDrawing {
    /// The marks of their selections, for the overlays.
    pub(crate) marks: Vec<(TextRange, MarkKind)>,
    /// Their carets, for the overlays.
    pub(crate) carets: Vec<RemoteCaret>,
    /// Their name flags, over the canvas.
    pub(crate) flags: Vec<AnyElement>,
}

/// The **scroll anchor** before another writer's version comes: the byte of the body's flat
/// text on the first line of the view and that line's top in the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollAnchor {
    at: usize,
    top: f64,
}

impl EditorView {
    /// Takes the page's list of the other sessions in the document, in place of the last one,
    /// and keeps the followed person's caret in view. Each place that a session gives with a
    /// shared position goes where that names in the document's copy of the room's shared
    /// document, also when the session gave it before an edit that the view shows already, and
    /// a place that the session moved only by such an edit is no move of it. With `fades` off,
    /// as for reduced motion, the flags show and go at once.
    pub fn set_remote_presences(
        &mut self,
        list: Vec<Presence>,
        fades: bool,
        cx: &mut Context<Self>,
    ) {
        let now = latency::now_ms();
        self.follow_presences(None);
        let list = list
            .into_iter()
            .map(|mut presence| {
                presence.map_positions(|at, shared| shared_offset(&self.doc, shared).unwrap_or(at));
                presence
            })
            .collect();
        self.presences.set_fades(fades);
        if self.presences.set(list, now) {
            self.following_changed = true;
        }
        self.keep_followed_in_view();
        cx.notify();
    }

    /// The presences of the other sessions.
    #[must_use]
    pub const fn presences(&self) -> &super::Presences {
        &self.presences
    }

    /// What the reader's session shares now: its selection, with the side of its focus at a
    /// wrap as the reader's own caret shows it, and the first line of its view, each with its
    /// shared position in a live room that keeps a shared document. Each shared position names
    /// the character on the side of the place that the session's own place keeps, so that
    /// another person who types at the reader's caret moves it in every copy as in the reader's
    /// own. While an input method composes, the text that it shows is not in the shared document
    /// yet, and the presence holds no shared position.
    #[must_use]
    pub fn local_presence(&self) -> LocalPresence {
        let (anchor, focus) = self.flat_selection();
        let focus_line_end = self
            .viewport
            .selection()
            .is_some_and(|(_, focus)| focus.line_end);
        let composing = self.doc.session().ime_composition().is_some();
        let shared = |position: EditPosition| {
            let bytes = (!composing).then(|| self.doc.encode_position(position))??;
            Some(SharedPosition::new(bytes))
        };
        let selection = self.doc.session().selection();
        let top = self.first_body_line();
        LocalPresence {
            selection: Some(SharedSelection {
                anchor,
                focus,
                focus_line_end,
                anchor_cursor: shared(selection.anchor),
                focus_cursor: shared(selection.focus),
            }),
            view_top: top.map(|(position, _)| self.flat_offset(position)),
            view_top_cursor: top.and_then(|(position, _)| shared(position)),
        }
    }

    /// Jumps to the person `actor_id`, at once and with no motion: the caret of an editor or a
    /// commenter stands one third down the canvas unless it is in view, and a viewer's view top
    /// goes to the canvas's top. Their flag shows as after an update; the reader's caret stays.
    /// Returns whether the view had a place to go to.
    pub fn jump_to_collaborator(&mut self, actor_id: &str, cx: &mut Context<Self>) -> bool {
        self.follow_presences(None);
        let Some(presence) = self.presences.jump(actor_id, latency::now_ms()) else {
            return false;
        };
        let jumped = self.go_to_presence(&presence, |caret, height| {
            jump_scroll((caret.top, caret.bottom()), height)
        });
        cx.notify();
        jumped
    }

    /// Follows the person `actor_id`, or stops following with none. A person who is not in the
    /// document cannot be followed. Returns whether follow mode changed.
    pub fn set_following(&mut self, actor_id: Option<&str>, cx: &mut Context<Self>) -> bool {
        if !self.presences.follow(actor_id) {
            return false;
        }
        self.following_changed = true;
        self.keep_followed_in_view();
        cx.notify();
        true
    }

    /// Stops follow mode, as Escape, a scroll, a click in the document and the reader's edit
    /// do; returns whether the view followed someone.
    pub(crate) fn stop_following(&mut self, cx: &mut Context<Self>) -> bool {
        if self.presences.following().is_none() {
            return false;
        }
        self.set_following(None, cx)
    }

    /// Takes whether follow mode changed since the last call, for the host to hear it.
    pub fn take_following_changed(&mut self) -> bool {
        std::mem::take(&mut self.following_changed)
    }

    /// Scrolls so that the followed person's caret stays in the middle 60% of the canvas, or
    /// for a viewer so that their view top is the canvas's top.
    fn keep_followed_in_view(&mut self) {
        self.follow_presences(None);
        let Some(presence) = self
            .presences
            .following()
            .and_then(|actor| self.presences.last_of(actor))
            .cloned()
        else {
            return;
        };
        self.go_to_presence(&presence, |caret, height| {
            follow_scroll((caret.top, caret.bottom()), height)
        });
    }

    /// Scrolls to `presence`: by `scroll` of its caret's box and the canvas's height for a
    /// session with a caret, or so that a viewer's view top is the canvas's top. Returns whether
    /// it had a place.
    fn go_to_presence(&mut self, presence: &Presence, scroll: impl Fn(Rect, f64) -> f64) -> bool {
        let caret = presence
            .role
            .shows_caret()
            .then_some(presence.selection.as_ref())
            .flatten();
        let before = self.viewport.scroll().1;
        if let Some(selection) = caret
            && let Some(place) = self.focus_place(selection)
            && let Some(caret) = self.bring_near(place)
        {
            // `scroll` judges the caret as the view before showed it, also when the view went
            // to the caret's page first: a caret on a far page was not in view.
            let moved = self.viewport.scroll().1 - before;
            let shown_before = Rect {
                top: caret.top + moved,
                ..caret
            };
            let dy = scroll(shown_before, self.viewport.viewport_height()) - moved;
            self.scroll_view_by(dy);
            return true;
        }
        if let Some(top) = presence.view_top
            && let Some(place) = self.body_place(top)
            && let Some(line) = self.bring_near(place)
        {
            self.scroll_view_by(line.top);
            return true;
        }
        false
    }

    /// Scrolls the view by `dy` CSS pixels and gives the core the text of the pages that come
    /// near.
    fn scroll_view_by(&mut self, dy: f64) {
        if dy.abs() > f64::EPSILON {
            self.viewport.scroll_by(0.0, dy);
        }
        self.viewport.ensure_near_text(&self.doc);
        self.viewport.update();
    }

    /// The caret box in the viewport of `place`, after a scroll to its page when that page is
    /// away from the viewport.
    fn bring_near(&mut self, place: TextPlace) -> Option<Rect> {
        if let Some(caret) = self.viewport.caret_box_at(place) {
            return Some(caret);
        }
        let page = self
            .doc
            .first_page_of_paragraph(place.story, place.at.paragraph)?;
        let count = self.viewport.page_count();
        let pages: Vec<usize> = [page.saturating_sub(1), page, page + 1]
            .into_iter()
            .filter(|&page| page < count)
            .collect();
        self.viewport.ensure_page_text(&self.doc, &pages);
        self.viewport.go_to_page(page);
        self.viewport.ensure_near_text(&self.doc);
        self.viewport.update();
        self.viewport.caret_box_at(place)
    }

    /// The text place of the byte `at` of the body's flat text; none for a byte past its end.
    fn body_place(&self, at: usize) -> Option<TextPlace> {
        if at > self.doc.flat_text().len() {
            return None;
        }
        let position = self.doc.flat_offset_to_edit_position(at)?;
        self.doc.text_place_of(position)
    }

    /// The text place of the focus of `selection`, on its side at a wrap; none for a byte past
    /// the text's end.
    fn focus_place(&self, selection: &SharedSelection) -> Option<TextPlace> {
        Some(TextPlace {
            line_end: selection.focus_line_end,
            ..self.body_place(selection.focus)?
        })
    }

    /// The caret box in the viewport of the focus of `selection`, on a page near the viewport
    /// whose text the core has.
    fn remote_caret_box(&self, selection: &SharedSelection) -> Option<Rect> {
        self.viewport.caret_box_at(self.focus_place(selection)?)
    }

    /// The **scroll anchor**: the first line of the body on the screen, by a byte of the body's
    /// flat text on it, and that line's top in the viewport.
    pub(crate) fn scroll_anchor(&self) -> Option<ScrollAnchor> {
        let (position, top) = self.first_body_line()?;
        Some(ScrollAnchor {
            at: self.flat_offset(position),
            top,
        })
    }

    /// The first line of the body on the screen, by a position of the body's text on it, and
    /// that line's top in the viewport.
    fn first_body_line(&self) -> Option<(EditPosition, f64)> {
        let (place, top) = self.viewport.first_line(|place| {
            place.story == TextStory::Body && self.doc.edit_position_of(place).is_some()
        })?;
        Some((self.doc.edit_position_of(place)?, top))
    }

    /// Moves the places that the view keeps of the earlier version `earlier` through `change`,
    /// the change from it to the body's text now, as when another writer's version of the
    /// document came: the other people's places, and the scroll so that the line of `anchor`
    /// stays at its height. The reader's selection moves with its text in
    /// [`crate::host::HostedView::replace_document`].
    pub(crate) fn keep_places_through(
        &mut self,
        earlier: &Arc<FlatText>,
        change: FlatTextChange,
        anchor: Option<ScrollAnchor>,
    ) {
        self.follow_presences(Some((earlier, change)));
        self.viewport.ensure_near_text(&self.doc);
        self.viewport.update();
        let Some(anchor) = anchor else {
            return;
        };
        if let Some(place) = self.body_place(change.map(anchor.at))
            && let Some(line) = self.bring_near(place)
        {
            self.scroll_view_by(line.top - anchor.top);
        }
    }

    /// Moves the other people's places from the body's text whose offsets they are to the text
    /// that the view shows now, as after the reader's edit or another writer's version: a place
    /// with a shared position goes where that names in the document's copy of the room's shared
    /// document, and any other place by the flat text change between the two texts, which
    /// `known` gives with the earlier text when the caller found it. The move is no move of the
    /// sessions, so it shows no flag.
    pub(crate) fn follow_presences(&mut self, known: Option<(&Arc<FlatText>, FlatTextChange)>) {
        let text = Arc::clone(self.doc.flat_text());
        let earlier = std::mem::replace(&mut self.presence_text, Arc::clone(&text));
        if Arc::ptr_eq(&earlier, &text) {
            return;
        }
        let change = OnceCell::new();
        let doc = &self.doc;
        self.presences.map_positions(|at, shared| {
            shared_offset(doc, shared).unwrap_or_else(|| {
                let change = change.get_or_init(|| match known {
                    Some((from, change)) if Arc::ptr_eq(from, &earlier) => change,
                    _ => FlatTextChange::between(&earlier, &text),
                });
                change.map(at)
            })
        });
    }

    /// Notes that the pointer moved to `at` of the viewport: a remote caret within
    /// [`HOVER_REACH`] of it shows its flag. Repaints when that changed.
    pub(crate) fn hover_remote_carets(&mut self, at: (f64, f64), cx: &mut Context<Self>) {
        if self.presences.is_empty() {
            return;
        }
        let now = latency::now_ms();
        let near = self
            .presences
            .carets(now, None, |_| None)
            .into_iter()
            .rev()
            .find(|caret| {
                self.remote_caret_box(&caret.selection)
                    .is_some_and(|caret| {
                        (at.0 - caret.left).abs() <= HOVER_REACH
                            && at.1 >= caret.top - HOVER_REACH
                            && at.1 <= caret.bottom() + HOVER_REACH
                    })
            })
            .map(|caret| caret.session_id);
        if self.presences.hover(near.as_deref(), now) {
            cx.notify();
        }
    }

    /// What the reader does that a remote flag yields to: their caret's box and when they last
    /// typed.
    fn reader_typing(&self) -> Option<ReaderTyping> {
        let typed_at = self.reader_typed_at?;
        let caret = self.viewport.focus_box()?;
        Some(ReaderTyping {
            caret: (caret.top, caret.bottom()),
            typed_at,
        })
    }

    /// The other people's selections, carets and flags of this frame, and a wake for the next
    /// change of their drawing.
    pub(crate) fn remote_drawing(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RemoteDrawing {
        let now = latency::now_ms();
        self.presences.prune(now);
        if self.presences.is_empty() {
            return RemoteDrawing::default();
        }
        self.follow_presences(None);
        let reader = self.reader_typing();
        let shown: Vec<ShownCaret> = self.presences.carets(now, reader, |selection| {
            self.remote_caret_box(selection)
                .map(|caret| (caret.top, caret.bottom()))
        });
        let text_len = self.doc.flat_text().len();
        let (ranges, colors): (Vec<EditRange>, Vec<u32>) = shown
            .iter()
            .filter_map(|caret| {
                let range = caret.selection.range();
                if range.is_empty() || range.end > text_len {
                    return None;
                }
                let start = self.doc.flat_offset_to_edit_position(range.start)?;
                let end = self.doc.flat_offset_to_edit_position(range.end)?;
                Some((EditRange::new(start, end), caret.color_rgb))
            })
            .unzip();
        let marks = self
            .doc
            .text_ranges_of(&ranges)
            .into_iter()
            .zip(colors)
            .filter_map(|(range, color_rgb)| Some((range?, MarkKind::Remote { color_rgb })))
            .collect();
        let boxes: Vec<Option<Rect>> = shown
            .iter()
            .map(|caret| self.remote_caret_box(&caret.selection))
            .collect();
        let carets = shown
            .iter()
            .zip(&boxes)
            .filter_map(|(caret, place)| {
                Some(RemoteCaret::of(
                    (*place)?,
                    caret.color_rgb,
                    caret.flag <= 0.0,
                ))
            })
            .collect();
        let flags = self.flag_elements(&shown, &boxes, window);
        self.wake_for_presences(now, window, cx);
        RemoteDrawing {
            marks,
            carets,
            flags,
        }
    }

    /// The name flags of `shown`, whose caret boxes `boxes` holds, as elements placed over the
    /// canvas.
    fn flag_elements(
        &self,
        shown: &[ShownCaret],
        boxes: &[Option<Rect>],
        window: &mut Window,
    ) -> Vec<AnyElement> {
        let flagged: Vec<(usize, Rect)> = shown
            .iter()
            .zip(boxes)
            .enumerate()
            .filter(|(_, (caret, _))| caret.flag > 0.0)
            .filter_map(|(at, (_, place))| Some((at, (*place)?)))
            .collect();
        let carets: Vec<FlagCaret> = flagged
            .iter()
            .filter_map(|&(at, place)| {
                let name = &shown.get(at)?.display_name;
                Some(FlagCaret {
                    left: place.left,
                    top: place.top,
                    bottom: place.bottom(),
                    width: flag_width(name, window),
                })
            })
            .collect();
        let width = f64::from(f32::from(self.canvas_bounds().size.width));
        place_flags(&carets, width, |rest| flag_width(&more_label(rest), window))
            .into_iter()
            .filter_map(|flag| {
                let &(at, _) = flagged.get(flag.caret)?;
                let caret = shown.get(at)?;
                let label = match flag.label {
                    FlagLabel::Name(_) => SharedString::from(caret.display_name.clone()),
                    FlagLabel::More(rest) => SharedString::from(more_label(rest)),
                };
                Some(flag_element(&flag, label, caret, &caret.session_id))
            })
            .collect()
    }

    /// Asks for the next frame while a flag or an avatar fades, or for a repaint at the next
    /// moment that the presences change without a new list, such as a flag that ends or a
    /// person who goes idle.
    fn wake_for_presences(&mut self, now: f64, window: &mut Window, cx: &mut Context<Self>) {
        match self.presences.next_change(now) {
            Some(NextChange::NextFrame) => window.request_animation_frame(),
            Some(NextChange::At(after_ms)) => {
                let at = now + after_ms;
                if self
                    .presence_wake_at
                    .is_some_and(|earlier| earlier <= at && earlier > now)
                {
                    return;
                }
                self.presence_wake_at = Some(at);
                let delay = std::time::Duration::from_secs_f64(after_ms.max(0.0) / 1000.0);
                self.presence_wake = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    this.update(cx, |view, cx| {
                        view.presence_wake_at = None;
                        cx.notify();
                    })
                    .ok();
                }));
            }
            None => {}
        }
    }
}

/// The byte of the body's flat text of `doc` at the place that `shared` names in the document's
/// copy of the live room's shared document; none for no shared position, for a document in no
/// such room, and for a character that the copy does not hold yet.
fn shared_offset(doc: &DocSession, shared: Option<&SharedPosition>) -> Option<usize> {
    let position = doc.resolve_position(shared?.bytes())?;
    doc.flat_text().held_offset(position)
}

/// The label of the flag that stands for `rest` more carets at one spot.
fn more_label(rest: usize) -> String {
    format!("+{rest}")
}

/// The width of a flag with `label`: the label in the flag's text, at most
/// [`FLAG_NAME_WIDTH`], with [`FLAG_PADDING`] at each side.
fn flag_width(label: &str, window: &mut Window) -> f64 {
    let mut font = window.text_style().font();
    font.weight = FontWeight::MEDIUM;
    let run = TextRun {
        len: label.len(),
        font,
        color: Hsla::white(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = SharedString::from(label.to_owned());
    let line = window
        .text_system()
        .shape_line(text, px(FLAG_TEXT_SIZE as f32), &[run], None);
    f64::from(f32::from(line.width)).min(FLAG_NAME_WIDTH) + 2.0 * FLAG_PADDING
}

/// The flag element of `flag`, with `label` on the color of `caret`: white text of
/// [`FLAG_TEXT_SIZE`] on a line of [`FLAG_HEIGHT`], its corners away from the caret rounded.
fn flag_element(
    flag: &PlacedFlag,
    label: SharedString,
    caret: &ShownCaret,
    id: &str,
) -> AnyElement {
    let corner = px(FLAG_CORNER as f32);
    let element = div()
        .absolute()
        .left(px(flag.left as f32))
        .top(px(flag.top as f32))
        .w(px(flag.width as f32))
        .h(px(FLAG_HEIGHT as f32))
        .px(px(FLAG_PADDING as f32))
        .bg(rgb(caret.color_rgb))
        .text_color(Hsla::white())
        .text_size(px(FLAG_TEXT_SIZE as f32))
        .line_height(px(FLAG_HEIGHT as f32))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .opacity(caret.flag)
        .debug_selector({
            let id = format!("remote-flag-{id}");
            move || id.clone()
        })
        .child(label);
    let element = if flag.below {
        element.rounded_b(corner)
    } else {
        element.rounded_t(corner)
    };
    element.into_any_element()
}
