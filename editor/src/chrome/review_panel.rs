//! The review panel: a column at the right of the pages with a card for each comment thread and
//! each tracked change of the document, in reading order, as Google Docs shows its cards beside
//! its pages, and the card of a new comment that `Ctrl+Alt+M` opens.
//!
//! A click on a card selects the text that it marks. A comment card holds the thread's comments
//! and, while it is the open card, a field for a reply; `Ctrl+Enter` posts the text of a field and
//! Escape leaves it. A suggestion card names its change and offers Accept and Reject; a deletion
//! of one author next to their insertion makes one card, Replace. Resolved threads wait in a group
//! at the end, which a click opens. Each card offers what the person's access and the editing mode
//! allow: Viewing changes nothing, a commenter suggests, comments and rejects their own changes,
//! and an editor reviews every change. Each author's avatar takes the color that the room gives
//! them, and an author who is not in the room takes a gray.

use std::cmp::Ordering;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, rgb,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Escape, InputEvent, Textarea, TextareaState},
};

use super::avatar_stack::{avatar_colors, initial};
use super::icons::Icon;
use super::{ChromeState, EditorShell, ReviewItems};
use crate::contract::{
    CommentThread, EditPosition, EditRange, EditingAccess, EditingMode, EditorCommand, Selection,
    ThreadComment, TrackedChange, TrackedChangeKind, UiDialog,
};
use crate::dates::utc_now_text;
use crate::i18n::{Arg, MessageKey, t, t_fmt};
use crate::theme::{self, ChromeTheme};

/// The width of a card, as Google Docs draws its comment cards.
pub const CARD_WIDTH: f32 = 282.0;

/// The space around the cards and between two of them.
const GAP: f32 = 8.0;

/// The round corners of a card.
const CARD_RADIUS: f32 = 12.0;

/// The side of an author's avatar on a card.
const AVATAR: f32 = 28.0;

/// The narrowest window that shows the panel: a narrower window leaves the pages its width.
pub const NARROWEST_WINDOW: f32 = 720.0;

/// The most characters of a change's text that its card shows.
const SHOWN_CHARACTERS: usize = 60;

/// The color of an author who is not in the room, as `0xRRGGBB`.
const NEUTRAL: u32 = 0x005f_6368;

/// One card of the review panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewEntry {
    /// The thread at this index of [`ReviewItems::threads`].
    Thread(usize),
    /// The change at this index of [`ReviewItems::changes`].
    Change {
        /// The change's index.
        change: usize,
        /// The index of the insertion that replaces the text of this deletion, for a deletion
        /// of one author right before an insertion of theirs.
        with: Option<usize>,
    },
}

/// The cards of `threads` and `changes` in reading order by `order`, the order of two places
/// of the source: a deletion of one author right before their insertion makes one card, and a
/// thread whose text was deleted comes last.
pub fn review_entries(
    threads: &[CommentThread],
    changes: &[TrackedChange],
    order: impl Fn(EditPosition, EditPosition) -> Ordering,
) -> Vec<ReviewEntry> {
    let mut placed: Vec<(Option<EditPosition>, ReviewEntry)> = Vec::new();
    let mut index = 0;
    while let Some(change) = changes.get(index) {
        let with = changes
            .get(index + 1)
            .filter(|next| replaces(change, next))
            .map(|_| index + 1);
        placed.push((
            Some(change.range.start),
            ReviewEntry::Change {
                change: index,
                with,
            },
        ));
        index += if with.is_some() { 2 } else { 1 };
    }
    for (index, thread) in threads.iter().enumerate() {
        placed.push((
            thread.range.map(|range| range.start),
            ReviewEntry::Thread(index),
        ));
    }
    placed.sort_by(|one, other| match (one.0, other.0) {
        (Some(one), Some(other)) => order(one, other),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });
    placed.into_iter().map(|(_, entry)| entry).collect()
}

/// Whether `insertion` replaces the text of `deletion`: one author's insertion that starts where
/// their deletion ends.
fn replaces(deletion: &TrackedChange, insertion: &TrackedChange) -> bool {
    let (end, start) = (deletion.range.end, insertion.range.start);
    deletion.kind == TrackedChangeKind::Deletion
        && insertion.kind == TrackedChangeKind::Insertion
        && deletion.author == insertion.author
        && end.paragraph == start.paragraph
        && end.offset == start.offset
}

/// The text of a change as its card shows it: a paragraph mark as `¶`, and at most
/// [`SHOWN_CHARACTERS`] characters, with an ellipsis after a longer text.
fn shown_text(text: &str) -> String {
    let mut shown: String = text
        .chars()
        .take(SHOWN_CHARACTERS)
        .map(|ch| match ch {
            '\n' | '\r' => '¶',
            '\t' => ' ',
            ch => ch,
        })
        .collect();
    if text.chars().nth(SHOWN_CHARACTERS).is_some() {
        shown.push('…');
    }
    shown
}

/// The words of a card for the change `change`, replaced by `with` when one is given.
fn change_words(change: &TrackedChange, with: Option<&TrackedChange>, cx: &App) -> SharedString {
    let text = shown_text(&change.text);
    let one = |key: MessageKey| t_fmt(cx, key, &[("text", Arg::Str(&text))]);
    match (change.kind, with) {
        (TrackedChangeKind::Deletion, Some(with)) => {
            let new = shown_text(&with.text);
            t_fmt(
                cx,
                MessageKey::EditorReviewReplace,
                &[("old", Arg::Str(&text)), ("new", Arg::Str(&new))],
            )
        }
        (TrackedChangeKind::Insertion, _) => one(MessageKey::EditorReviewAdd),
        (TrackedChangeKind::Deletion, None) => one(MessageKey::EditorReviewRemove),
        (TrackedChangeKind::MoveFrom | TrackedChangeKind::MoveTo, _) => {
            one(MessageKey::EditorReviewMove)
        }
        _ => t(cx, MessageKey::EditorReviewFormat),
    }
}

/// The date of a comment as its card shows it: the day and the time of `w:date`, in UTC.
fn shown_date(date: Option<&str>) -> Option<SharedString> {
    let date = date?;
    let day = date.get(..10)?;
    Some(match date.get(11..16) {
        Some(time) => format!("{day} {time}").into(),
        None => SharedString::from(day.to_owned()),
    })
}

/// What the person may do on the cards, from their access, the editing mode and their name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Allowed<'a> {
    /// Whether the mode changes the document: every mode but Viewing.
    changes: bool,
    /// Whether the person edits, and so reviews every change and comment.
    edits: bool,
    /// The person's name.
    me: Option<&'a str>,
}

impl<'a> Allowed<'a> {
    fn of(state: &'a ChromeState) -> Self {
        Allowed {
            changes: state.view.editing_mode != EditingMode::Viewing,
            edits: state.access == EditingAccess::Edit,
            me: state.review.author.as_deref(),
        }
    }

    /// Whether the person wrote what `author` wrote.
    fn own(self, author: &str) -> bool {
        self.me == Some(author)
    }

    fn comments(self) -> bool {
        self.changes
    }

    fn accepts(self) -> bool {
        self.changes && self.edits
    }

    fn rejects(self, author: &str) -> bool {
        self.changes && (self.edits || self.own(author))
    }

    fn deletes(self, comment: &ThreadComment) -> bool {
        self.changes && (self.edits || self.own(&comment.author))
    }
}

/// The fields of the panel and the card that is open.
pub(super) struct ReviewPanelState {
    /// The field of a new comment.
    draft: Entity<TextareaState>,
    /// The field of a reply to the open thread.
    reply: Entity<TextareaState>,
    /// The thread whose card is open, by the ID of its comment: its card shows the reply field.
    open: Option<String>,
    /// Whether the group of resolved threads is open.
    resolved_open: bool,
    _events: [Subscription; 2],
}

impl ReviewPanelState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> ReviewPanelState {
        let draft_hint = t(cx, MessageKey::EditorReviewCommentPlaceholder);
        let reply_hint = t(cx, MessageKey::EditorReviewReplyPlaceholder);
        let field = |hint: SharedString, window: &mut Window, cx: &mut Context<EditorShell>| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .soft_wrap(true)
                    .auto_grow(1, 6)
                    .placeholder(hint)
            })
        };
        let draft = field(draft_hint, window, cx);
        let reply = field(reply_hint, window, cx);
        let draft_events = cx.subscribe_in(
            &draft,
            window,
            |shell: &mut EditorShell, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => shell.post_comment(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        let reply_events = cx.subscribe_in(
            &reply,
            window,
            |shell: &mut EditorShell, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => shell.post_reply(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        ReviewPanelState {
            draft,
            reply,
            open: None,
            resolved_open: false,
            _events: [draft_events, reply_events],
        }
    }

    /// Refreshes the fields' hints from the active UI locale catalog.
    pub(super) fn refresh_locale(&self, window: &mut Window, cx: &mut App) {
        let draft_hint = t(cx, MessageKey::EditorReviewCommentPlaceholder);
        let reply_hint = t(cx, MessageKey::EditorReviewReplyPlaceholder);
        self.draft.update(cx, |field, cx| {
            field.set_placeholder(draft_hint, window, cx)
        });
        self.reply.update(cx, |field, cx| {
            field.set_placeholder(reply_hint, window, cx)
        });
    }

    /// Whether one of the panel's fields has the focus.
    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.draft.focus_handle(cx).contains_focused(window, cx)
            || self.reply.focus_handle(cx).contains_focused(window, cx)
    }
}

/// Whether the panel shows for `state` in a window `width` pixels wide: the window is wide
/// enough, and the document has a card or a new comment's card is open.
pub(super) fn shows(state: &ChromeState, width: f32) -> bool {
    width >= NARROWEST_WINDOW
        && (state.view.active_dialog == Some(UiDialog::CommentDraft)
            || !state.review.threads.is_empty()
            || !state.review.changes.is_empty())
}

impl EditorShell {
    /// Opens the card of a new comment, which the view opened, with the focus in its field.
    pub(super) fn open_comment_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.review_panel.open = None;
        self.review_panel.draft.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Posts the new comment's text, if it has any, on the text that the draft selected, and
    /// closes the card; a refused comment keeps it.
    fn post_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.review_panel.draft.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let date = utc_now_text();
        let posted = self.run_editor(EditorCommand::AddComment { text, date }, window, cx);
        if posted.is_some() {
            self.review_panel
                .draft
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.close_dialog(window, cx);
        }
    }

    /// Closes the new comment's card without a comment.
    fn cancel_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.review_panel
            .draft
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.close_dialog(window, cx);
    }

    /// Posts the reply field's text, if it has any, to the open thread.
    fn post_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.review_panel.reply.read(cx).value().trim().to_owned();
        let Some(comment) = self.review_panel.open.clone() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let date = utc_now_text();
        let reply = EditorCommand::ReplyToComment {
            comment,
            text,
            date,
        };
        if self.run_editor(reply, window, cx).is_some() {
            self.review_panel
                .reply
                .update(cx, |field, cx| field.set_value("", window, cx));
        }
    }

    /// Leaves the reply field: the open card closes and the focus goes back to the document.
    fn leave_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.review_panel
            .reply
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.review_panel.open = None;
        self.focus_document(window, cx);
        cx.notify();
    }

    /// Opens the card of the thread of `comment` and selects the text that it marks.
    fn open_thread(
        &mut self,
        comment: String,
        range: Option<EditRange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(range) = range {
            self.run_editor(
                EditorCommand::SetSelection(Selection::of(range)),
                window,
                cx,
            );
        }
        if self.review_panel.open.as_ref() != Some(&comment) {
            self.review_panel
                .reply
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.review_panel.open = Some(comment);
        }
        self.review_panel.reply.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Selects the text of a change, as a click on its card does.
    fn select_change(&mut self, range: EditRange, window: &mut Window, cx: &mut Context<Self>) {
        self.review_panel.open = None;
        self.run_editor(
            EditorCommand::SetSelection(Selection::of(range)),
            window,
            cx,
        );
        self.focus_document(window, cx);
    }

    /// The review panel of `state`, none when it does not show.
    pub(super) fn render_review_panel(
        &self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !shows(state, f32::from(window.viewport_size().width)) {
            return None;
        }
        let review = &state.review;
        let allowed = Allowed::of(state);
        let colors = Colors::of(state, window);
        let mut panel = div()
            .id("review-panel")
            .debug_selector(|| "review-panel".to_owned())
            .flex_none()
            .w(px(CARD_WIDTH + 2.0 * GAP))
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .p(px(GAP));
        if state.view.active_dialog == Some(UiDialog::CommentDraft) {
            panel = panel.child(self.render_draft(allowed, &colors, cx));
        }
        let entries = &review.entries;
        let mut resolved = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            match *entry {
                ReviewEntry::Thread(thread) => {
                    let Some(found) = review.threads.get(thread) else {
                        continue;
                    };
                    if found.resolved {
                        resolved.push(thread);
                    } else {
                        panel = panel.child(self.render_thread(index, found, allowed, &colors, cx));
                    }
                }
                ReviewEntry::Change { change, with } => {
                    let Some(found) = review.changes.get(change) else {
                        continue;
                    };
                    let with = with.and_then(|with| review.changes.get(with));
                    panel =
                        panel.child(self.render_change(index, (found, with), allowed, &colors, cx));
                }
            }
        }
        if !resolved.is_empty() {
            panel = panel.child(self.render_resolved(&resolved, review, allowed, &colors, cx));
        }
        Some(panel.into_any_element())
    }

    /// The card of a new comment: the person's avatar, the field, and Cancel and Comment, which
    /// stays off while the field holds no text.
    fn render_draft(
        &self,
        allowed: Allowed<'_>,
        colors: &Colors<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let me = allowed.me.unwrap_or_default();
        let has_text = !self.review_panel.draft.read(cx).value().trim().is_empty();
        let buttons = div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(GAP))
            .child(named(
                "review-draft-cancel".to_owned(),
                Button::new("review-draft-cancel")
                    .ghost()
                    .small()
                    .label(t(cx, MessageKey::CommonCancel))
                    .on_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
                        shell.cancel_comment(window, cx);
                    })),
            ))
            .child(named(
                "review-draft-post".to_owned(),
                Button::new("review-draft-post")
                    .primary()
                    .small()
                    .disabled(!has_text || !allowed.comments())
                    .label(t(cx, MessageKey::EditorReviewPost))
                    .on_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
                        shell.post_comment(window, cx);
                    })),
            ));
        card(cx)
            .id("review-draft")
            .debug_selector(|| "review-draft".to_owned())
            .border_color(palette.ring.hsla())
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                shell.cancel_comment(window, cx);
            }))
            // A press outside the card closes it while its field is empty, and keeps a text that
            // the person has written.
            .on_mouse_down_out(cx.listener(|shell, _: &MouseDownEvent, window, cx| {
                if shell.review_panel.draft.read(cx).value().trim().is_empty() {
                    shell.close_dialog(window, cx);
                }
            }))
            .child(author_row(me, None, colors, cx))
            .child(field(&self.review_panel.draft, cx))
            .child(buttons)
            .into_any_element()
    }

    /// The card of an open thread: its comments, Resolve and the delete of each comment as the
    /// person may, and the reply field while it is the open card.
    fn render_thread(
        &self,
        index: usize,
        thread: &CommentThread,
        allowed: Allowed<'_>,
        colors: &Colors<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let id = thread.comment.id.clone();
        let open = self.review_panel.open.as_deref() == Some(id.as_str());
        let resolve = allowed.comments().then(|| {
            let id = id.clone();
            let button = icon_action(
                ("review-resolve", index),
                Icon::Check,
                t(cx, MessageKey::EditorReviewResolve),
                cx,
            )
            .on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
                let command = EditorCommand::ResolveComment {
                    comment: id.clone(),
                    resolved: true,
                };
                shell.run_editor(command, window, cx);
            }));
            named(format!("review-resolve-{index}"), button)
        });
        let mut body = card(cx)
            .id(("review-thread", index))
            .debug_selector(move || format!("review-thread-{index}"))
            .border_color(if open {
                palette.ring.hsla()
            } else {
                palette.border.hsla()
            });
        body = body.child(self.render_comments(thread, resolve, allowed, colors, cx));
        if thread.range.is_none() {
            body = body.child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground.hsla())
                    .child(t(cx, MessageKey::EditorReviewAnchorDeleted)),
            );
        }
        if open && allowed.comments() {
            let has_text = !self.review_panel.reply.read(cx).value().trim().is_empty();
            body = body
                .child(
                    div()
                        .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                            shell.leave_reply(window, cx);
                        }))
                        .child(field(&self.review_panel.reply, cx)),
                )
                .child(
                    div().flex().flex_row().justify_end().child(named(
                        format!("review-reply-{index}"),
                        Button::new(("review-reply", index))
                            .primary()
                            .small()
                            .disabled(!has_text)
                            .label(t(cx, MessageKey::EditorReviewReply))
                            .on_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
                                shell.post_reply(window, cx);
                            })),
                    )),
                );
        }
        let range = thread.range;
        body.on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
            shell.open_thread(id.clone(), range, window, cx);
        }))
        .into_any_element()
    }

    /// The comments of `thread`, the first with `action` beside its author, each with its date,
    /// its text and its delete as the person may.
    fn render_comments(
        &self,
        thread: &CommentThread,
        action: Option<gpui::Div>,
        allowed: Allowed<'_>,
        colors: &Colors<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let mut list = div().flex().flex_col().gap(px(GAP));
        let mut action = action;
        for comment in std::iter::once(&thread.comment).chain(&thread.replies) {
            let mut row = author_row(
                &comment.author,
                shown_date(comment.date.as_deref()),
                colors,
                cx,
            );
            if let Some(action) = action.take() {
                row = row.child(action);
            }
            if allowed.deletes(comment) {
                let id = comment.id.clone();
                let name = format!("review-delete-{id}");
                let button = icon_action(
                    SharedString::from(name.clone()),
                    Icon::Close,
                    t(cx, MessageKey::CommonDelete),
                    cx,
                )
                .on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
                    shell.run_editor(EditorCommand::DeleteComment(id.clone()), window, cx);
                }));
                row = row.child(named(name, button));
            }
            list = list.child(row).child(
                div()
                    .text_size(px(13.0))
                    .text_color(palette.foreground.hsla())
                    .child(SharedString::from(comment.text.clone())),
            );
        }
        list.into_any_element()
    }

    /// The card of a change, or of a deletion and the insertion `with` that replaces it, with
    /// Accept and Reject as the person may.
    fn render_change(
        &self,
        index: usize,
        (change, with): (&TrackedChange, Option<&TrackedChange>),
        allowed: Allowed<'_>,
        colors: &Colors<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let range = with.map_or(change.range, |with| {
            EditRange::new(change.range.start, with.range.end)
        });
        let mut row = author_row(
            &change.author,
            shown_date(change.date.as_deref()),
            colors,
            cx,
        );
        if allowed.accepts() {
            let button = icon_action(
                ("review-accept", index),
                Icon::Check,
                t(cx, MessageKey::EditorReviewAccept),
                cx,
            )
            .on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
                shell.run_editor(EditorCommand::AcceptChange(range), window, cx);
            }));
            row = row.child(named(format!("review-accept-{index}"), button));
        }
        if allowed.rejects(&change.author) {
            let button = icon_action(
                ("review-reject", index),
                Icon::Close,
                t(cx, MessageKey::EditorReviewReject),
                cx,
            )
            .on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
                shell.run_editor(EditorCommand::RejectChange(range), window, cx);
            }));
            row = row.child(named(format!("review-reject-{index}"), button));
        }
        card(cx)
            .id(("review-change", index))
            .debug_selector(move || format!("review-change-{index}"))
            .border_color(palette.border.hsla())
            .child(row)
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(palette.foreground.hsla())
                    .child(change_words(change, with, cx)),
            )
            .on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
                shell.select_change(range, window, cx);
            }))
            .into_any_element()
    }

    /// The group of resolved threads: a line with their number, which opens the group, and
    /// their cards with Reopen while it is open.
    fn render_resolved(
        &self,
        resolved: &[usize],
        review: &ReviewItems,
        allowed: Allowed<'_>,
        colors: &Colors<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let count = resolved.len();
        let open = self.review_panel.resolved_open;
        let mut group = div().flex().flex_col().gap(px(GAP)).child(named(
            "review-resolved".to_owned(),
            Button::new("review-resolved")
                .ghost()
                .small()
                .label(t_fmt(
                    cx,
                    MessageKey::EditorReviewResolved,
                    &[("count", Arg::Uint(count))],
                ))
                .on_click(cx.listener(|shell, _: &ClickEvent, _, cx| {
                    shell.review_panel.resolved_open = !shell.review_panel.resolved_open;
                    cx.notify();
                })),
        ));
        if !open {
            return group.into_any_element();
        }
        for thread in resolved {
            let Some(found) = review.threads.get(*thread) else {
                continue;
            };
            let index = *thread;
            let reopen = allowed.comments().then(|| {
                let id = found.comment.id.clone();
                let button = Button::new(("review-reopen", index))
                    .ghost()
                    .small()
                    .label(t(cx, MessageKey::EditorReviewReopen))
                    .on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
                        let command = EditorCommand::ResolveComment {
                            comment: id.clone(),
                            resolved: false,
                        };
                        shell.run_editor(command, window, cx);
                    }));
                named(format!("review-reopen-{index}"), button)
            });
            group = group.child(
                card(cx)
                    .id(("review-resolved-thread", index))
                    .debug_selector(move || format!("review-resolved-{index}"))
                    .border_color(palette.border.hsla())
                    .opacity(0.8)
                    .child(self.render_comments(found, reopen, allowed, colors, cx)),
            );
        }
        group.into_any_element()
    }
}

/// The colors of the authors on the cards: the room's color of each person by name, and the
/// theme, for the avatars' tints.
struct Colors<'a> {
    state: &'a ChromeState,
    dark: bool,
}

impl<'a> Colors<'a> {
    fn of(state: &'a ChromeState, window: &Window) -> Self {
        Colors {
            state,
            dark: theme::is_dark(state.view.theme, window.appearance()),
        }
    }

    /// The fill of `author`'s avatar and the color of its initial.
    fn avatar(&self, author: &str) -> (u32, u32) {
        let color = self
            .state
            .collaborators
            .iter()
            .find(|avatar| avatar.display_name == author)
            .map_or(NEUTRAL, |avatar| avatar.color_rgb);
        avatar_colors(color, self.dark)
    }
}

/// An empty card: a raised surface with round corners, a line around it and a shadow.
fn card(cx: &App) -> gpui::Div {
    let palette = ChromeTheme::palette(cx);
    div()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .w(px(CARD_WIDTH))
        .p(px(12.0))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .bg(palette.popover.hsla())
        .shadow_md()
}

/// The row of an author: their avatar, their name and the date of what they wrote, and room on
/// the right for the card's buttons.
fn author_row(
    author: &str,
    date: Option<SharedString>,
    colors: &Colors<'_>,
    cx: &App,
) -> gpui::Div {
    let palette = ChromeTheme::palette(cx);
    let (fill, ink) = colors.avatar(author);
    let face = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(AVATAR))
        .rounded(px(AVATAR / 2.0))
        .bg(rgb(fill))
        .text_color(Hsla::from(rgb(ink)))
        .text_size(px(AVATAR * 0.45))
        .font_weight(FontWeight::MEDIUM)
        .child(initial(author));
    let words = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(author.to_owned())),
        )
        .children(date.map(|date| {
            div()
                .text_size(px(11.0))
                .text_color(palette.muted_foreground.hsla())
                .child(date)
        }));
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .child(face)
        .child(words)
}

/// A field of the panel, with round ends as Google Docs draws its comment field.
fn field(state: &Entity<TextareaState>, cx: &App) -> AnyElement {
    let palette = ChromeTheme::palette(cx);
    div()
        .rounded(px(18.0))
        .border_1()
        .border_color(palette.input.hsla())
        .px(px(12.0))
        .py(px(6.0))
        .child(
            Textarea::new(state)
                .appearance(false)
                .bordered(false)
                .small()
                .w_full(),
        )
        .into_any_element()
}

/// `control` in a box that the tests find by `name`.
fn named(name: String, control: impl IntoElement) -> gpui::Div {
    div()
        .flex_none()
        .debug_selector(move || name)
        .child(control)
}

/// A small round button of a card with an icon and a tooltip.
fn icon_action(id: impl Into<ElementId>, icon: Icon, tooltip: SharedString, cx: &App) -> Button {
    let palette = ChromeTheme::palette(cx);
    Button::new(id)
        .ghost()
        .p_0()
        .h(px(28.0))
        .w(px(28.0))
        .tooltip(tooltip)
        .child(icon.element(16.0, palette.foreground.hsla()))
}

#[cfg(test)]
mod tests {
    use super::{ReviewEntry, shown_date, shown_text};
    use crate::chrome::ReviewItems;
    use crate::contract::{
        Affinity, EditPosition, EditingMode, EditorCommand, EditorSession, Selection,
        TrackedChangeKind,
    };

    /// A session of one paragraph with `text`, whose writer is named, and whose text shows the
    /// tracked changes as the editor's pages do ([`crate::doc::editing_options`]).
    fn session(text: &str) -> EditorSession {
        let bytes = f_office::blank_document(&f_office::BlankDocument::default())
            .expect("a blank document");
        let mut options = f_office::Options::default();
        options.markup_mode = crate::doc::editing_options().markup_mode;
        let source = f_office::PreparedDocument::open(&bytes, &options)
            .and_then(|prepared| prepared.source_document())
            .expect("the document reads");
        let mut session = EditorSession::new(source, bytes).expect("the document edits");
        session
            .dispatch(EditorCommand::InsertText(text.to_owned()))
            .expect("the text goes in");
        session.set_revision_author(Some("Ada".to_owned()));
        session
    }

    /// Selects the bytes from `start` to `end` of the one paragraph.
    fn select(session: &mut EditorSession, start: usize, end: usize) {
        let first = session.source().paragraphs()[0];
        let selection = Selection::new(
            EditPosition::new(first, start, Affinity::After),
            EditPosition::new(first, end, Affinity::After),
        );
        session
            .dispatch(EditorCommand::SetSelection(selection))
            .expect("the selection moves");
    }

    fn run(session: &mut EditorSession, command: EditorCommand) {
        session.dispatch(command).expect("the command runs");
    }

    #[test]
    fn the_cards_follow_the_text_and_a_deletion_before_its_insertion_makes_one_card() {
        let mut session = session("one two three");
        run(
            &mut session,
            EditorCommand::SetEditingMode(EditingMode::Suggesting),
        );
        select(&mut session, 13, 13);
        run(&mut session, EditorCommand::InsertText(" four".to_owned()));
        select(&mut session, 4, 7);
        run(&mut session, EditorCommand::InsertText("2".to_owned()));
        select(&mut session, 0, 3);
        run(
            &mut session,
            EditorCommand::AddComment {
                text: "first".to_owned(),
                date: None,
            },
        );
        let items = ReviewItems::of(&session);
        let kinds: Vec<(TrackedChangeKind, &str)> = items
            .changes
            .iter()
            .map(|change| (change.kind, change.text.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                (TrackedChangeKind::Deletion, "two"),
                (TrackedChangeKind::Insertion, "2"),
                (TrackedChangeKind::Insertion, " four"),
            ]
        );
        assert_eq!(items.author.as_deref(), Some("Ada"));
        assert_eq!(
            items.entries,
            [
                ReviewEntry::Thread(0),
                ReviewEntry::Change {
                    change: 0,
                    with: Some(1),
                },
                ReviewEntry::Change {
                    change: 2,
                    with: None,
                },
            ]
        );
    }

    #[test]
    fn a_deletion_and_an_insertion_of_two_authors_make_two_cards() {
        let mut session = session("one two");
        run(
            &mut session,
            EditorCommand::SetEditingMode(EditingMode::Suggesting),
        );
        select(&mut session, 4, 7);
        run(&mut session, EditorCommand::DeleteBackward);
        session.set_revision_author(Some("Grace".to_owned()));
        run(&mut session, EditorCommand::InsertText("2".to_owned()));
        let items = ReviewItems::of(&session);
        assert_eq!(items.changes.len(), 2, "{:?}", items.changes);
        assert_eq!(
            items.entries,
            [
                ReviewEntry::Change {
                    change: 0,
                    with: None,
                },
                ReviewEntry::Change {
                    change: 1,
                    with: None,
                },
            ]
        );
    }

    #[test]
    fn a_card_shows_a_paragraph_mark_and_ends_a_long_text_in_an_ellipsis() {
        assert_eq!(shown_text("one\ntwo\tthree"), "one\u{b6}two three");
        let long = "a".repeat(61);
        assert_eq!(shown_text(&long), format!("{}\u{2026}", "a".repeat(60)));
        assert_eq!(shown_text(&"a".repeat(60)), "a".repeat(60));
    }

    #[test]
    fn a_date_shows_its_day_and_its_minute() {
        assert_eq!(
            shown_date(Some("2026-12-25T10:11:12Z")).as_deref(),
            Some("2026-12-25 10:11")
        );
        assert_eq!(
            shown_date(Some("2026-12-25")).as_deref(),
            Some("2026-12-25")
        );
        assert_eq!(shown_date(Some("late")), None);
        assert_eq!(shown_date(None), None);
    }
}
