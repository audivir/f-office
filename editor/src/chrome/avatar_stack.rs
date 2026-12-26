//! The **avatar stack** of the header: one avatar for each other person in the document, in the
//! order in which they came, before Share, as the collaborative UX spec gives it from its live
//! measurement of Google Docs. A click on an avatar jumps to the person, a hover of 300 ms opens
//! their card with Follow, and the people that do not fit go to a "+N" chip, or below 720 px to
//! one people button, whose list holds everyone.

use std::time::Duration;

use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, rgb,
};
use gpui_component::{
    button::{Button, ButtonRounded, ButtonVariants as _},
    hover_card::HoverCard,
    live_region::LiveRegion,
    popover::Popover,
    scroll::ScrollableElement as _,
};

use super::{ChromeState, EditorShell, PresenceAction};
use crate::i18n::{Arg, Catalog, MessageKey, t, t_fmt};
use crate::presence::{ActorKind, Avatar, Role};
use crate::theme::{ChromeTheme, is_dark};

/// The side of an avatar in the web header and the desktop's classic header, in pixels.
const AVATAR: f32 = 32.0;

/// The side of an avatar in the desktop's title bar.
const AVATAR_COMPACT: f32 = 24.0;

/// The height of an avatar's hit area in the headers, whose width is the avatar's.
const HIT_HEIGHT: f32 = 40.0;

/// The side of an avatar's hit area in the desktop's title bar.
const HIT_COMPACT: f32 = 28.0;

/// The space between two avatars of the stack, which do not overlap.
const AVATAR_GAP: f32 = 6.0;

/// The radius of the corners of an agent's square avatar.
const AGENT_CORNER: f32 = 6.0;

/// The width of the ring around the avatar of the person whom the view follows.
const RING: f32 = 2.0;

/// The narrowest window that shows the most avatars, in pixels.
const WIDE_WINDOW: f32 = 1024.0;

/// The narrowest window that shows avatars; a narrower one shows one people button.
const MEDIUM_WINDOW: f32 = 720.0;

/// How long the pointer rests on an avatar before its card opens.
const CARD_DELAY: Duration = Duration::from_millis(300);

/// How long the card stays after the pointer leaves the avatar and the card.
const CARD_CLOSE_DELAY: Duration = Duration::from_millis(80);

/// The width of an avatar's card.
const CARD_WIDTH: f32 = 280.0;

/// The width of the list of everyone.
const LIST_WIDTH: f32 = 325.0;

/// The height of a row of the list.
const LIST_ROW: f32 = 48.0;

/// The side of a row's avatar.
const LIST_AVATAR: f32 = 24.0;

/// The rows that the list shows before it scrolls.
const LIST_ROWS: f32 = 8.0;

/// The color of an avatar's initial in the dark theme, on the half tint of the person's color.
const DARK_INITIAL: u32 = 0x001d_1d1f;

/// How many avatars the stack shows in a window `width` pixels wide, before the "+N" chip: 4
/// from 1,024 px (3 in the desktop's title bar, `compact`), 2 from 720 px, and none below, where
/// one people button with the count stands for everyone.
#[must_use]
pub fn shown_avatars(width: f32, compact: bool) -> usize {
    if width >= WIDE_WINDOW {
        if compact { 3 } else { 4 }
    } else if width >= MEDIUM_WINDOW {
        2
    } else {
        0
    }
}

/// The fill of an avatar of `color_rgb` and the color of its initial: the color with a white
/// initial in the light theme, and in the dark theme a tint of half the color and half white
/// with a dark initial, which reads on the dark header.
#[must_use]
pub fn avatar_colors(color_rgb: u32, dark: bool) -> (u32, u32) {
    if !dark {
        return (color_rgb, 0x00ff_ffff);
    }
    let half = |shift: u32| (((color_rgb >> shift) & 0xff) + 0xff) / 2;
    ((half(16) << 16) | (half(8) << 8) | half(0), DARK_INITIAL)
}

/// The first letter of `name`, in upper case, which an avatar without a photo shows.
pub(super) fn initial(name: &str) -> SharedString {
    name.chars()
        .find(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_uppercase().collect::<String>())
        .unwrap_or_default()
        .into()
}

impl EditorShell {
    /// The avatar stack of `state`'s other people, none when nobody else is in the document;
    /// `compact` in the desktop's title bar.
    pub(super) fn render_avatar_stack(
        &self,
        state: &ChromeState,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if state.collaborators.is_empty() {
            return None;
        }
        let rtl = Catalog::global(cx).is_rtl();
        let width = f32::from(window.viewport_size().width);
        let shown = shown_avatars(width, compact).min(state.collaborators.len());
        let row = div()
            .debug_selector(|| "avatar-stack".to_owned())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(AVATAR_GAP));
        let mut row = if rtl {
            row.flex_row_reverse()
        } else {
            row.flex_row()
        };
        for (at, avatar) in state.collaborators.iter().take(shown).enumerate() {
            let following = state.following.as_deref() == Some(avatar.actor_id.as_str());
            row = row.child(self.render_avatar(avatar, at, following, compact, window, cx));
        }
        let rest = state.collaborators.len() - shown;
        if rest > 0 {
            row = row.child(self.render_people_list(state, rest, shown == 0, compact, cx));
        }
        if let Some(actor) = &state.following
            && let Some(avatar) = state
                .collaborators
                .iter()
                .find(|avatar| avatar.actor_id == actor.as_ref())
        {
            let said = t_fmt(
                cx,
                MessageKey::EditorPresenceFollowing,
                &[("name", Arg::Str(&avatar.display_name))],
            );
            row = row.child(LiveRegion::new("presence-following", said));
        }
        Some(row)
    }

    /// The avatar of `avatar`, the `at`th of the stack: a click jumps to the person, and a
    /// hover opens their card.
    fn render_avatar(
        &self,
        avatar: &Avatar,
        at: usize,
        following: bool,
        compact: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let side = if compact { AVATAR_COMPACT } else { AVATAR };
        let (hit_width, hit_height) = if compact {
            (HIT_COMPACT, HIT_COMPACT)
        } else {
            (AVATAR, HIT_HEIGHT)
        };
        let dark = is_dark(self.state(cx).view.theme, window.appearance());
        let face = avatar_face(avatar, side, dark);
        let face = if following {
            face.border(px(RING))
                .border_color(palette.foreground.hsla())
        } else {
            face
        };
        let actor = SharedString::from(avatar.actor_id.clone());
        let jump = actor.clone();
        let trigger = Button::new(("avatar", at))
            .ghost()
            .p_0()
            .w(px(hit_width))
            .h(px(hit_height))
            .rounded(ButtonRounded::Size(px(hit_width / 2.0)))
            .opacity(avatar.opacity)
            .child(face)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.run_presence_action(PresenceAction::Jump(jump.clone()), window, cx);
            }));
        let card = avatar.clone();
        let shell = cx.entity().downgrade();
        HoverCard::new(("avatar-card", at))
            .open_delay(CARD_DELAY)
            .close_delay(CARD_CLOSE_DELAY)
            .trigger(
                div()
                    .debug_selector(move || format!("avatar-{at}"))
                    .child(trigger),
            )
            .content(move |_, _window, cx| {
                shell
                    .update(cx, |shell, cx| shell.render_card(&card, following, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .into_any_element()
    }

    /// The card of `avatar`: the name, the email address when the page gave it, the role, what
    /// the person does now, and Follow or Stop following.
    fn render_card(&self, avatar: &Avatar, following: bool, cx: &mut Context<Self>) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let role = t(cx, role_key(avatar.role));
        let doing = t(cx, doing_key(avatar));
        let actor = SharedString::from(avatar.actor_id.clone());
        let (label, action) = if following {
            (
                t(cx, MessageKey::EditorPresenceStopFollowing),
                PresenceAction::Follow(None),
            )
        } else {
            (
                t(cx, MessageKey::EditorPresenceFollow),
                PresenceAction::Follow(Some(actor)),
            )
        };
        let mut card = div()
            .debug_selector(|| "avatar-card".to_owned())
            .w(px(CARD_WIDTH))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(4.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(SharedString::from(avatar.display_name.clone())),
            );
        if let Some(email) = &avatar.email {
            card = card.child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground.hsla())
                    .child(SharedString::from(email.clone())),
            );
        }
        card.child(
            div()
                .text_size(px(12.0))
                .text_color(palette.muted_foreground.hsla())
                .child(SharedString::from(format!("{role} · {doing}"))),
        )
        .child(
            Button::new("avatar-card-follow")
                .ghost()
                .mt(px(4.0))
                .label(label)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.run_presence_action(action.clone(), window, cx);
                })),
        )
        .into_any_element()
    }

    /// The "+N" chip of the `rest` people that the stack does not show, or with `everyone` the
    /// people button with the count, and the list of everyone that a click on it opens.
    fn render_people_list(
        &self,
        state: &ChromeState,
        rest: usize,
        everyone: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let side = if compact { AVATAR_COMPACT } else { AVATAR };
        let count = state.collaborators.len();
        let label = if everyone {
            t_fmt(
                cx,
                MessageKey::EditorPresencePeople,
                &[("count", Arg::Uint(count))],
            )
        } else {
            t_fmt(
                cx,
                MessageKey::EditorPresenceMore,
                &[("count", Arg::Uint(rest))],
            )
        };
        let chip = Button::new("avatar-more")
            .ghost()
            .h(px(side))
            .min_w(px(side))
            .px(px(if everyone { 10.0 } else { 0.0 }))
            .rounded(ButtonRounded::Size(px(side / 2.0)))
            .bg(palette.secondary.hsla())
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .label(label);
        let people = state.collaborators.clone();
        let following = state.following.clone();
        let shell = cx.entity().downgrade();
        Popover::new("avatar-list")
            .trigger(chip)
            .content(move |_, _window, cx| {
                let people = people.clone();
                let following = following.clone();
                shell
                    .update(cx, |shell, cx| {
                        shell.render_people_rows(&people, following.as_deref(), cx)
                    })
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .into_any_element()
    }

    /// The list of everyone in the document, in the order in which they came: a row of 48 px
    /// for each, with the avatar, the name, and Idle for an idle person; a click on a row jumps
    /// to the person, and the row's Follow button, shown on hover, follows them.
    fn render_people_rows(
        &self,
        people: &[Avatar],
        following: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let idle = t(cx, MessageKey::EditorPresenceIdle);
        let follow = t(cx, MessageKey::EditorPresenceFollow);
        let stop = t(cx, MessageKey::EditorPresenceStopFollowing);
        let rows: Vec<AnyElement> = people
            .iter()
            .enumerate()
            .map(|(at, person)| {
                let actor = SharedString::from(person.actor_id.clone());
                let jump = actor.clone();
                let followed = following == Some(person.actor_id.as_str());
                let action = if followed {
                    PresenceAction::Follow(None)
                } else {
                    PresenceAction::Follow(Some(actor))
                };
                let group = SharedString::from(format!("avatar-row-{at}"));
                let mut row = div()
                    .id(("avatar-row", at))
                    .group(group.clone())
                    .debug_selector(move || format!("avatar-row-{at}"))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .h(px(LIST_ROW))
                    .px(px(12.0))
                    .rounded(px(6.0))
                    .hover(|style| style.bg(palette.accent.hsla()))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.run_presence_action(PresenceAction::Jump(jump.clone()), window, cx);
                    }))
                    .child(div().opacity(person.opacity).child(avatar_face(
                        person,
                        LIST_AVATAR,
                        false,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(14.0))
                            .child(SharedString::from(person.display_name.clone())),
                    );
                if person.idle {
                    row = row.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(palette.muted_foreground.hsla())
                            .child(idle.clone()),
                    );
                }
                row.child(
                    div()
                        .opacity(if followed { 1.0 } else { 0.0 })
                        .group_hover(group, |style| style.opacity(1.0))
                        .child(
                            Button::new(("avatar-row-follow", at))
                                .ghost()
                                .label(if followed {
                                    stop.clone()
                                } else {
                                    follow.clone()
                                })
                                .on_click(cx.listener(move |shell, _, window, cx| {
                                    cx.stop_propagation();
                                    shell.run_presence_action(action.clone(), window, cx);
                                })),
                        ),
                )
                .into_any_element()
            })
            .collect();
        div()
            .debug_selector(|| "avatar-list".to_owned())
            .w(px(LIST_WIDTH))
            .max_h(px(LIST_ROWS * LIST_ROW))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .children(rows)
            .into_any_element()
    }

    /// Carries out an action of the avatar stack on the document view.
    pub(super) fn run_presence_action(
        &mut self,
        action: PresenceAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        (self.target.presence_action)(action, window, cx);
        self.bars.notify_header(cx);
        cx.notify();
    }
}

/// The face of `avatar` at `side` pixels: the initial on the person's color, round for a person
/// and a square with rounded corners for an agent.
fn avatar_face(avatar: &Avatar, side: f32, dark: bool) -> Div {
    let (fill, ink) = avatar_colors(avatar.color_rgb, dark);
    let corner = match avatar.kind {
        ActorKind::Person => side / 2.0,
        ActorKind::Agent => AGENT_CORNER,
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(px(corner))
        .bg(rgb(fill))
        .text_color(Hsla::from(rgb(ink)))
        .text_size(px(side * 0.45))
        .font_weight(FontWeight::MEDIUM)
        .child(initial(&avatar.display_name))
}

/// The card's word for `role`.
const fn role_key(role: Role) -> MessageKey {
    match role {
        Role::Owner => MessageKey::EditorPresenceOwner,
        Role::Editor => MessageKey::EditorPresenceCanEdit,
        Role::Commenter => MessageKey::EditorPresenceCanComment,
        Role::Viewer => MessageKey::EditorPresenceCanView,
    }
}

/// The card's word for what `avatar`'s person does now: Idle after 10 minutes without an
/// action, else Editing or Viewing by their role.
const fn doing_key(avatar: &Avatar) -> MessageKey {
    if avatar.idle {
        MessageKey::EditorPresenceIdle
    } else if avatar.editing {
        MessageKey::EditorPresenceEditing
    } else {
        MessageKey::EditorPresenceViewing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_width_decides_how_many_avatars_show() {
        assert_eq!(shown_avatars(1_280.0, false), 4);
        assert_eq!(shown_avatars(1_024.0, true), 3);
        assert_eq!(shown_avatars(1_023.0, false), 2);
        assert_eq!(shown_avatars(720.0, true), 2);
        assert_eq!(shown_avatars(719.0, false), 0);
    }

    #[test]
    fn the_dark_theme_tints_the_avatar_and_darkens_the_initial() {
        assert_eq!(
            avatar_colors(0x00ca_5010, false),
            (0x00ca_5010, 0x00ff_ffff)
        );
        assert_eq!(
            avatar_colors(0x00ca_5010, true),
            (0x00e4_a787, DARK_INITIAL)
        );
        assert_eq!(initial("ana"), SharedString::from("A"));
        assert_eq!(initial("  42"), SharedString::from("4"));
    }
}
