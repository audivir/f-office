//! The toast at the bottom center of the document view, for 4 seconds and with no button: the
//! refusal toast, which says in plain words why the document refused a change, the account
//! notice, which says once what went wrong with a sign-in or a link to a Drive file, and the
//! Drive notice, which says once that a file of this computer now saves to Drive, when the host's
//! sync status turns from Local to Saved, with or without Saving between them ([`Upload`]).

use std::time::Duration;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Task, Window, div, px,
};

use super::{AccountNotice, AccountState, ChromeState, EditorShell};
use crate::contract::{EditRefusal, SyncStatus};
use crate::i18n::{MessageKey, t};
use crate::theme::{ChromeTheme, size};

/// How long the toast shows.
pub const TOAST_TIME: Duration = Duration::from_secs(4);

/// How far a file of this computer is on its way to Drive, from the host's sync statuses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Upload {
    /// The document is no local file, or its upload failed.
    #[default]
    None,
    /// The document is a file of this computer.
    Local,
    /// The file of this computer is saving to Drive.
    Saving,
}

impl Upload {
    /// The step after the host's sync status `sync`, and whether the upload ends there, saved
    /// to Drive, which the Drive notice says.
    #[must_use]
    pub fn after(self, sync: &SyncStatus) -> (Upload, bool) {
        let on_its_way = self != Upload::None;
        match sync {
            SyncStatus::Local { .. } => (Upload::Local, false),
            SyncStatus::Saving if on_its_way => (Upload::Saving, false),
            SyncStatus::Saved => (Upload::None, on_its_way),
            _ => (Upload::None, false),
        }
    }
}

/// Whether a refusal shows a toast. Undo and Redo with no step say nothing, as in Word, where
/// their menu items and buttons are off.
pub fn shows_toast(refusal: &EditRefusal) -> bool {
    !matches!(
        refusal,
        EditRefusal::NothingToUndo | EditRefusal::NothingToRedo
    )
}

/// The refusal that the toast shows and the timer that ends it, and the Drive notice with its
/// timer.
#[derive(Default)]
pub(super) struct ToastState {
    shown: Option<EditRefusal>,
    _timer: Option<Task<()>>,
    /// How far a file of this computer is on its way to Drive.
    upload: Upload,
    /// The timer of the Drive notice while it shows.
    moved: Option<Task<()>>,
    /// The account notice while it shows, with its timer.
    account: Option<(AccountNotice, Task<()>)>,
    /// The serial number of the last account notice that this window showed or skipped.
    account_serial: u64,
}

impl ToastState {
    /// Skips the account notices up to now: a window that opens shows only the notices after
    /// it.
    pub(super) fn skip_account_notices(&mut self, account: Option<&AccountState>) {
        if let Some((serial, _)) = account.and_then(|account| account.notice) {
            self.account_serial = serial;
        }
    }
}

impl EditorShell {
    /// Shows a new refusal of the view for [`TOAST_TIME`], then asks the view to forget it.
    pub(super) fn toast_changed(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (upload, uploaded) = self.toast.upload.after(&state.sync);
        self.toast.upload = upload;
        if uploaded {
            self.toast.moved = Some(cx.spawn_in(window, async move |shell, cx| {
                cx.background_executor().timer(TOAST_TIME).await;
                shell
                    .update(cx, |shell, cx| {
                        shell.toast.moved = None;
                        cx.notify();
                    })
                    .ok();
            }));
        }
        if let Some((serial, notice)) = state.account.as_ref().and_then(|account| account.notice)
            && serial > self.toast.account_serial
        {
            self.toast.account_serial = serial;
            let timer = cx.spawn_in(window, async move |shell, cx| {
                cx.background_executor().timer(TOAST_TIME).await;
                shell
                    .update(cx, |shell, cx| {
                        shell.toast.account = None;
                        cx.notify();
                    })
                    .ok();
            });
            self.toast.account = Some((notice, timer));
        }
        let refusal = state.refusal.clone().filter(shows_toast);
        if refusal == self.toast.shown {
            return;
        }
        self.toast.shown = refusal;
        self.toast._timer = self.toast.shown.as_ref().map(|_| {
            cx.spawn_in(window, async move |shell, cx| {
                cx.background_executor().timer(TOAST_TIME).await;
                shell
                    .update_in(cx, |shell, window, cx| {
                        (shell.target.clear_refusal)(window, cx);
                    })
                    .ok();
            })
        });
    }

    pub(super) fn render_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let account = self.toast.account.as_ref().map(|(notice, _)| *notice);
        let message: SharedString = match (&self.toast.shown, account, &self.toast.moved) {
            (Some(refusal), _, _) => refusal.user_message().into(),
            (None, Some(notice), _) => t(cx, notice.message()),
            (None, None, Some(_)) => t(cx, MessageKey::EditorToastMovedToDrive),
            (None, None, None) => return None,
        };
        let palette = ChromeTheme::palette(cx);
        Some(
            div()
                .absolute()
                .bottom(px(24.0))
                .left_0()
                .right_0()
                .flex()
                .flex_row()
                .justify_center()
                .child(
                    div()
                        .id("toast")
                        .debug_selector(|| "toast".to_owned())
                        .max_w(px(560.0))
                        .px_4()
                        .py_2()
                        .rounded(px(size::RADIUS_CONTROL))
                        .shadow_lg()
                        .bg(palette.foreground.hsla())
                        .text_color(palette.background.hsla())
                        .child(message),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Upload;
    use crate::contract::SyncStatus;

    /// The notices that a run of sync statuses shows, from a start that is no local file.
    fn notices(statuses: &[SyncStatus]) -> usize {
        let mut upload = Upload::None;
        let mut shown = 0;
        for sync in statuses {
            let (next, uploaded) = upload.after(sync);
            upload = next;
            shown += usize::from(uploaded);
        }
        shown
    }

    #[test]
    fn the_drive_notice_shows_once_when_a_local_file_is_saved_to_drive() {
        let local = SyncStatus::Local {
            path: Some("plan.docx".to_owned()),
            modified: true,
        };
        let failed = SyncStatus::NotSaved { reason: None };
        use SyncStatus::{Saved, Saving};
        assert_eq!(notices(&[local.clone(), Saving, Saved, Saving, Saved]), 1);
        assert_eq!(notices(&[local.clone(), Saved]), 1);
        assert_eq!(notices(&[local.clone(), Saving, failed.clone(), Saved]), 0);
        assert_eq!(notices(&[local.clone(), local.clone()]), 0);
        assert_eq!(notices(&[Saved, Saving, Saved]), 0, "no local file moved");
        assert_eq!(notices(&[failed, local, Saving, Saved]), 1);
    }
}
