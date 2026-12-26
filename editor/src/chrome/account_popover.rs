//! The account control of the desktop header and its popover, as f-office.org's header draws
//! them: a quiet Sign in button while nobody is signed in, and a round avatar with the person's
//! initial once someone is.
//!
//! Sign in opens the sign-in page of f-office.org in the browser and the popover under the
//! control, which says to finish there and has a field for the sign-in code that the browser
//! shows when the system did not hand the sign-in back to F-Office. The avatar opens the popover
//! with the person's name, address and Sign out.
//!
//! The chrome keeps no account: it reads [`AccountState`] from the host and sends each
//! [`AccountAction`] to it ([`super::ChromeTarget::account_action`]). The desktop host turns the
//! control on ([`super::ChromeConfig::in_app_account`]); a page that embeds the editor leaves it
//! off and draws its own.

use std::fmt;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, SharedString, Styled as _, Subscription, Window,
    div, px,
};
use gpui_base::actions::{Cancel, Confirm};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::{Escape, Input, InputEvent, InputState},
};

use super::dialogs;
use super::icons::Icon;
use super::{EditorShell, FolderListing, PopoverFocus, surface, tagged};
use crate::i18n::{Catalog, MessageKey, t};
use crate::theme::{ChromeTheme, size};

/// The popover's width: f-office.org's account menu is 15.5rem wide, and the sign-in content
/// needs the room of its code field.
const POPOVER_WIDTH: f32 = 288.0;

/// The space between the popover and the window's edge.
const POPOVER_EDGE_INSET: f32 = 12.0;

/// The side of the avatar in the popover's head (f-office.org's 2.25rem).
const AVATAR_LARGE: f32 = 36.0;

/// The height of an item of the popover (f-office.org's 2.125rem).
const ITEM_HEIGHT: f32 = 34.0;

/// The longest sign-in code accepted by the desktop sign-in flow (callback link or pasted code).
pub const MAX_SIGN_IN_CODE_LEN: usize = 256;

/// Who is signed in, as the site's profile names the person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountProfile {
    /// The person's name, when the site has one.
    pub display_name: Option<SharedString>,
    /// The person's address, when the site has one.
    pub email: Option<SharedString>,
}

impl AccountProfile {
    /// The person's name, else the address: what the popover's head says first.
    #[must_use]
    pub fn label(&self) -> Option<SharedString> {
        self.name().or_else(|| self.email.clone())
    }

    /// The name, when it has a letter that is not a space.
    fn name(&self) -> Option<SharedString> {
        self.display_name
            .as_ref()
            .map(|name| SharedString::from(name.trim().to_owned()))
            .filter(|name| !name.is_empty())
    }

    /// The letter of the avatar, as the site draws it: the first letter of the name, else of
    /// the address, in capitals, else `U`.
    #[must_use]
    pub fn initial(&self) -> SharedString {
        self.label()
            .and_then(|label| label.chars().next())
            .map_or_else(
                || SharedString::from("U"),
                |first| SharedString::from(first.to_uppercase().collect::<String>()),
            )
    }
}

/// Where the account of the desktop app is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountStatus {
    /// Nobody is signed in.
    SignedOut,
    /// A sign-in is open in the browser; `busy` while F-Office trades a sign-in code for a
    /// session with the site.
    SigningIn {
        /// Whether F-Office is trading a code now.
        busy: bool,
    },
    /// Someone is signed in.
    SignedIn(AccountProfile),
}

/// A short message of the account, which the toast shows once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountNotice {
    /// The site refused the sign-in code: it was used, too old or of another sign-in.
    CodeRejected,
    /// The sign-in stayed open longer than F-Office waits for it.
    SignInExpired,
    /// F-Office could not reach the site.
    Offline,
    /// The site gave an answer that F-Office cannot use.
    SignInFailed,
    /// The site ended the session, so nobody is signed in now.
    SessionEnded,
    /// The file of a link is gone, or the account may not open it.
    FileUnavailable,
    /// The file of a link is no Word document.
    NotWordFile,
    /// The sign-in worked, but F-Office could not keep it for the next start.
    NotKept,
    /// F-Office could not save a document to Drive as a new file.
    NotUploaded,
    /// The person lost access to a Drive file that a window showed, which keeps its document as
    /// a document of this computer.
    AccessEnded,
}

impl AccountNotice {
    /// The key of the notice's text.
    #[must_use]
    pub const fn message(self) -> MessageKey {
        match self {
            AccountNotice::CodeRejected => MessageKey::EditorAccountNoticeCodeRejected,
            AccountNotice::SignInExpired => MessageKey::EditorAccountNoticeExpired,
            AccountNotice::Offline => MessageKey::EditorAccountNoticeOffline,
            AccountNotice::SignInFailed => MessageKey::EditorAccountNoticeFailed,
            AccountNotice::SessionEnded => MessageKey::EditorAccountNoticeSessionEnded,
            AccountNotice::FileUnavailable => MessageKey::EditorAccountNoticeFileUnavailable,
            AccountNotice::NotWordFile => MessageKey::EditorAccountNoticeNotWordFile,
            AccountNotice::NotUploaded => MessageKey::EditorAccountNoticeNotUploaded,
            AccountNotice::AccessEnded => MessageKey::EditorAccountNoticeAccessEnded,
            AccountNotice::NotKept => MessageKey::EditorAccountNoticeNotKept,
        }
    }
}

/// What the account control shows: the status, and the last notice with its serial number,
/// which grows by one with each notice, so that a window shows each notice once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountState {
    /// Where the account is.
    pub status: AccountStatus,
    /// The last notice and its serial number.
    pub notice: Option<(u64, AccountNotice)>,
    /// The folder of the user's Drive that the Files panel shows, empty while nobody is signed
    /// in.
    pub drive: DriveFolder,
}

/// A folder of the user's Drive, as the Drive tab of the Files panel shows it: its items and
/// breadcrumbs, by the handles of the site, with an empty locator for the Drive's top folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriveFolder {
    /// The folder's items and breadcrumbs, and the reason when the site did not list them.
    pub listing: FolderListing,
    /// Whether the app is asking the site for the folder's items.
    pub loading: bool,
}

/// What the person asks of the account control.
#[derive(Clone, PartialEq, Eq)]
pub enum AccountAction {
    /// Opens the sign-in page in the browser.
    SignIn,
    /// Ends the open sign-in.
    CancelSignIn,
    /// Signs in with the sign-in code that the person pasted.
    SubmitCode(String),
    /// Signs out and ends the session on the site.
    SignOut,
    /// Lists the Drive folder of this handle, or the Drive's top folder for an empty one.
    BrowseDrive(SharedString),
    /// Lists the shown Drive folder again.
    RefreshDrive,
    /// Opens the Drive file of this handle in a window that saves to Drive.
    OpenDriveFile(SharedString),
}

impl fmt::Debug for AccountAction {
    /// Leaves the code out, so that no log holds it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AccountAction::SignIn => "SignIn",
            AccountAction::CancelSignIn => "CancelSignIn",
            AccountAction::SubmitCode(_) => "SubmitCode(..)",
            AccountAction::SignOut => "SignOut",
            AccountAction::BrowseDrive(_) => "BrowseDrive(..)",
            AccountAction::RefreshDrive => "RefreshDrive",
            AccountAction::OpenDriveFile(_) => "OpenDriveFile(..)",
        })
    }
}

/// The code that a pasted text holds: the text without spaces at its ends, when it is one word
/// of at most [`MAX_SIGN_IN_CODE_LEN`] characters.
#[must_use]
pub fn pasted_code(text: &str) -> Option<String> {
    let code = text.trim();
    (!code.is_empty()
        && code.chars().count() <= MAX_SIGN_IN_CODE_LEN
        && !code.chars().any(char::is_whitespace))
    .then(|| code.to_owned())
}

/// The popover's state: whether it is open, its focus and the code field.
pub(super) struct AccountPopoverState {
    popover: PopoverFocus,
    code: Entity<InputState>,
    /// The status that the shell saw last, so that the popover closes once a sign-in that it
    /// showed ends signed in.
    seen: Option<AccountStatus>,
    _events: Subscription,
}

impl AccountPopoverState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> Self {
        let placeholder = t(cx, MessageKey::EditorAccountCodePlaceholder);
        let code = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        // Enter in the field reaches the popover's binding of Enter, which signs in.
        let events = cx.subscribe_in(
            &code,
            window,
            |_: &mut EditorShell, _, event: &InputEvent, _, cx: &mut Context<EditorShell>| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            },
        );
        Self {
            popover: PopoverFocus::new(cx),
            code,
            seen: None,
            _events: events,
        }
    }

    pub(super) const fn popover(&self) -> &PopoverFocus {
        &self.popover
    }

    /// Refreshes the field's placeholder from the active UI locale catalog.
    pub(super) fn refresh_locale(&self, window: &mut Window, cx: &mut Context<EditorShell>) {
        let placeholder = t(cx, MessageKey::EditorAccountCodePlaceholder);
        self.code.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }
}

impl EditorShell {
    /// Whether the account popover is open.
    #[must_use]
    pub fn account_popover_open(&self) -> bool {
        self.account_popover.popover.is_open()
    }

    /// Opens the account popover under the header's account control, and closes the menus and
    /// the other popovers of the header.
    pub fn open_account_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_bar.close();
        self.close_toolbar_popups(cx);
        if self.documents_panel.popover().is_open() {
            self.close_documents_panel(window, cx);
        }
        if self.connect_agent_popover.popover().is_open() {
            self.close_connect_agent_popover(window, cx);
        }
        self.account_popover.popover.open = true;
        self.account_popover.popover.focus.focus(window, cx);
        self.bars.notify_header(cx);
        cx.notify();
    }

    /// Closes the account popover, empties its field and gives the focus back to the document.
    pub fn close_account_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.account_popover.popover.open {
            return;
        }
        self.account_popover.popover.open = false;
        self.account_popover
            .code
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.focus_document(window, cx);
        self.bars.notify_header(cx);
        cx.notify();
    }

    /// Sends an action to the host.
    fn account_action(
        &mut self,
        action: AccountAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        (self.target.account_action)(action, window, cx);
    }

    /// Sign in from the header: opens the sign-in in the browser and the popover that waits for
    /// it.
    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.account_action(AccountAction::SignIn, window, cx);
        self.open_account_popover(window, cx);
    }

    /// Ends the open sign-in and closes the popover.
    fn cancel_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.account_action(AccountAction::CancelSignIn, window, cx);
        self.close_account_popover(window, cx);
    }

    /// Signs in with the code in the field, when it holds one.
    fn submit_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.account_popover.code.read(cx).value();
        let Some(code) = pasted_code(&text) else {
            return;
        };
        self.account_popover
            .code
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.account_action(AccountAction::SubmitCode(code), window, cx);
        cx.notify();
    }

    /// Signs out and closes the popover.
    fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.account_action(AccountAction::SignOut, window, cx);
        self.close_account_popover(window, cx);
    }

    /// Follows a new account status: the popover closes once the sign-in that it showed ends
    /// signed in, so that the document has the keys again.
    pub(super) fn account_changed(
        &mut self,
        account: Option<&AccountState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let status = account.map(|account| account.status.clone());
        let before = std::mem::replace(&mut self.account_popover.seen, status.clone());
        if before == status {
            return;
        }
        let signed_in = matches!(status, Some(AccountStatus::SignedIn(_)));
        let was_signing_in = matches!(before, Some(AccountStatus::SigningIn { .. }));
        if signed_in && was_signing_in {
            self.close_account_popover(window, cx);
        }
        if status.is_none() {
            self.close_account_popover(window, cx);
        }
    }

    /// The account control at the end of the header: Sign in, or the avatar of who is signed
    /// in.
    pub(super) fn render_account_control(
        &self,
        account: &AccountState,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        match &account.status {
            AccountStatus::SignedIn(profile) => {
                let label = t(cx, MessageKey::EditorAccountAccount);
                let tooltip = match (profile.name(), &profile.email) {
                    (Some(name), Some(email)) => format!("{name} ({email})"),
                    (name, email) => name
                        .or_else(|| email.clone())
                        .map_or_else(|| label.to_string(), |who| who.to_string()),
                };
                tagged(
                    "header-account",
                    Button::new("header-account")
                        .ghost()
                        .p_0()
                        .size(px(size::BUTTON))
                        .rounded(ButtonRounded::Size(px(size::BUTTON / 2.0)))
                        .tooltip(tooltip)
                        .on_click(cx.listener(|shell, _, window, cx| {
                            if shell.account_popover.popover.is_open() {
                                shell.close_account_popover(window, cx);
                            } else {
                                shell.open_account_popover(window, cx);
                            }
                        }))
                        .child(avatar(profile, size::BUTTON - 2.0, cx)),
                )
            }
            AccountStatus::SignedOut | AccountStatus::SigningIn { .. } => {
                let label = t(cx, MessageKey::EditorAccountSignIn);
                tagged(
                    "header-sign-in",
                    Button::new("header-sign-in")
                        .ghost()
                        .h(px(size::BUTTON))
                        .px(px(10.0))
                        .rounded(ButtonRounded::Size(px(size::BUTTON / 2.0)))
                        .border_1()
                        .border_color(palette.border.hsla())
                        .tooltip(label.clone())
                        .on_click(cx.listener(|shell, _, window, cx| {
                            if shell.account_popover.popover.is_open() {
                                shell.close_account_popover(window, cx);
                            } else if matches!(
                                shell.frame_state(cx).account.map(|account| account.status),
                                Some(AccountStatus::SigningIn { .. })
                            ) {
                                shell.open_account_popover(window, cx);
                            } else {
                                shell.sign_in(window, cx);
                            }
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.foreground.hsla())
                                .child(Icon::Person.element(14.0, palette.muted_foreground.hsla()))
                                .child(label),
                        ),
                )
            }
        }
    }

    /// The popover under the account control, with a click catcher around it and no dark
    /// backdrop, as the other popovers of the header.
    pub(super) fn render_account_popover(
        &mut self,
        account: Option<&AccountState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let top = if self.config().unified_titlebar {
            size::UNIFIED_TITLEBAR + 4.0
        } else {
            size::HEADER + 4.0
        };
        let content = match account.map(|account| &account.status) {
            Some(AccountStatus::SignedIn(profile)) => self.render_signed_in(profile, cx),
            Some(AccountStatus::SigningIn { busy }) => self.render_signing_in(*busy, cx),
            Some(AccountStatus::SignedOut) | None => self.render_signed_out(cx),
        };
        let card = surface(cx)
            .id("account-popover")
            .debug_selector(|| "account-popover".to_owned())
            .absolute()
            .top(px(top))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .key_context(dialogs::CONTEXT)
            .track_focus(&self.account_popover.popover.focus)
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                shell.close_account_popover(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.close_account_popover(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Confirm, window, cx| {
                shell.submit_code(window, cx);
            }))
            .w(px(POPOVER_WIDTH))
            .rounded(px(12.0))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_color(palette.foreground.hsla())
            .text_size(px(size::TEXT))
            .child(content);
        let card = if rtl {
            card.left(px(POPOVER_EDGE_INSET))
        } else {
            card.right(px(POPOVER_EDGE_INSET))
        };
        div()
            .id("account-backdrop")
            .debug_selector(|| "account-backdrop".to_owned())
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, window, cx| {
                    shell.close_account_popover(window, cx);
                }),
            )
            .child(card)
            .into_any_element()
    }

    /// The head with the avatar, the name and the address, and Sign out under it.
    fn render_signed_in(&self, profile: &AccountProfile, cx: &mut Context<Self>) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let label = profile
            .label()
            .unwrap_or_else(|| t(cx, MessageKey::EditorAccountAccount));
        let mut who = div().flex().flex_col().min_w_0().child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_ellipsis()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(label),
        );
        if profile.name().is_some()
            && let Some(email) = profile.email.clone()
        {
            who = who.child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground.hsla())
                    .text_ellipsis()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(email),
            );
        }
        let head = div()
            .debug_selector(|| "account-head".to_owned())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .px_3()
            .py_3()
            .border_b_1()
            .border_color(palette.border.hsla())
            .child(avatar(profile, AVATAR_LARGE, cx))
            .child(who);
        let sign_out = tagged(
            "account-sign-out",
            Button::new("account-sign-out")
                .ghost()
                .w_full()
                .h(px(ITEM_HEIGHT))
                .px_3()
                .rounded(ButtonRounded::Size(px(6.0)))
                .on_click(cx.listener(|shell, _, window, cx| shell.sign_out(window, cx)))
                .child(
                    div()
                        .w_full()
                        .text_size(px(size::TEXT))
                        .child(t(cx, MessageKey::EditorAccountSignOut)),
                ),
        );
        div()
            .flex()
            .flex_col()
            .child(head)
            .child(div().p_1().child(sign_out))
    }

    /// The open sign-in: finish in the browser, or paste the code that it shows.
    fn render_signing_in(&self, busy: bool, cx: &mut Context<Self>) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let waiting = if busy {
            MessageKey::EditorAccountSigningIn
        } else {
            MessageKey::EditorAccountWaiting
        };
        let has_code = pasted_code(&self.account_popover.code.read(cx).value()).is_some();
        let cancel = tagged(
            "account-cancel",
            Button::new("account-cancel")
                .ghost()
                .small()
                .h(px(28.0))
                .px(px(12.0))
                .rounded(ButtonRounded::Size(px(7.0)))
                .on_click(cx.listener(|shell, _, window, cx| shell.cancel_sign_in(window, cx)))
                .child(t(cx, MessageKey::CommonCancel)),
        );
        let submit = tagged(
            "account-submit-code",
            Button::new("account-submit-code")
                .primary()
                .small()
                .h(px(28.0))
                .px(px(12.0))
                .rounded(ButtonRounded::Size(px(7.0)))
                .disabled(busy || !has_code)
                .on_click(cx.listener(|shell, _, window, cx| shell.submit_code(window, cx)))
                .child(t(cx, MessageKey::EditorAccountSignIn)),
        );
        let buttons = div().flex().justify_end().gap(px(8.0));
        let buttons = if rtl {
            buttons.flex_row_reverse().child(cancel).child(submit)
        } else {
            buttons.flex_row().child(cancel).child(submit)
        };
        div()
            .debug_selector(|| "account-signing-in".to_owned())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px_3()
            .py_3()
            .child(title(cx))
            .child(note(t(cx, waiting), cx))
            .child(note(t(cx, MessageKey::EditorAccountPasteNote), cx))
            .child(
                div().debug_selector(|| "account-code".to_owned()).child(
                    Input::new(&self.account_popover.code)
                        .small()
                        .disabled(busy),
                ),
            )
            .child(buttons)
            .text_color(palette.foreground.hsla())
    }

    /// Nobody is signed in: what signing in gives, and Sign in.
    fn render_signed_out(&self, cx: &mut Context<Self>) -> gpui::Div {
        let sign_in = tagged(
            "account-sign-in",
            Button::new("account-sign-in")
                .primary()
                .small()
                .h(px(28.0))
                .px(px(12.0))
                .rounded(ButtonRounded::Size(px(7.0)))
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.account_action(AccountAction::SignIn, window, cx);
                }))
                .child(t(cx, MessageKey::EditorAccountSignIn)),
        );
        div()
            .debug_selector(|| "account-signed-out".to_owned())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px_3()
            .py_3()
            .child(title(cx))
            .child(note(t(cx, MessageKey::EditorAccountSignInNote), cx))
            .child(div().flex().flex_row().justify_end().child(sign_in))
    }
}

/// The title of the sign-in content.
fn title(cx: &App) -> gpui::Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(14.0))
        .child(t(cx, MessageKey::EditorAccountSignInTitle))
}

/// A line of the popover in the muted text color.
fn note(text: SharedString, cx: &App) -> gpui::Div {
    div()
        .text_size(px(12.5))
        .text_color(ChromeTheme::palette(cx).muted_foreground.hsla())
        .child(text)
}

/// A round avatar with the person's initial in the primary colors, as the site draws it when
/// the person has no photo.
fn avatar(profile: &AccountProfile, side: f32, cx: &App) -> gpui::Div {
    let palette = ChromeTheme::palette(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(px(side / 2.0))
        .bg(palette.primary.hsla())
        .text_color(palette.primary_foreground.hsla())
        .text_size(px(side * 0.4))
        .font_weight(FontWeight::SEMIBOLD)
        .child(profile.initial())
}

#[cfg(test)]
mod tests {
    use super::{AccountAction, AccountProfile, pasted_code};

    fn profile(name: Option<&str>, email: Option<&str>) -> AccountProfile {
        AccountProfile {
            display_name: name.map(|name| name.to_owned().into()),
            email: email.map(|email| email.to_owned().into()),
        }
    }

    #[test]
    fn the_avatar_letter_follows_the_site() {
        assert_eq!(profile(Some("ada lovelace"), None).initial().as_ref(), "A");
        assert_eq!(
            profile(Some("  "), Some("bob@example.com"))
                .initial()
                .as_ref(),
            "B"
        );
        assert_eq!(
            profile(None, Some("émile@example.com")).initial().as_ref(),
            "É"
        );
        assert_eq!(profile(None, None).initial().as_ref(), "U");
        assert_eq!(
            profile(Some(" Ada "), Some("a@example.com"))
                .label()
                .as_deref(),
            Some("Ada")
        );
        assert_eq!(
            profile(Some(""), Some("a@example.com")).label().as_deref(),
            Some("a@example.com")
        );
    }

    #[test]
    fn a_pasted_code_is_one_word_without_its_spaces() {
        assert_eq!(
            pasted_code("  fo_dcode_abc \n").as_deref(),
            Some("fo_dcode_abc")
        );
        assert_eq!(pasted_code(""), None);
        assert_eq!(pasted_code("  "), None);
        assert_eq!(pasted_code("fo_dcode_a b"), None);
        assert_eq!(pasted_code(&"a".repeat(257)), None);
        assert!(pasted_code(&"a".repeat(256)).is_some());
    }

    #[test]
    fn the_debug_form_of_an_action_hides_the_code() {
        let shown = format!(
            "{:?}",
            AccountAction::SubmitCode("fo_dcode_secret".to_owned())
        );
        assert_eq!(shown, "SubmitCode(..)");
    }
}
