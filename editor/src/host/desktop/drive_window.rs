//! The Drive windows of the desktop app: windows whose document is a Word file of the user's
//! Drive on f-office.org.
//!
//! A Drive window saves on its own, as Word does with AutoSave for a file in the cloud: a short
//! time after an edit, it saves the document as the next version of the file, made on the version
//! on which the window's document stands. Every few seconds, and when the window comes to the
//! front, it asks the site whether the file has a newer revision, and shows the newer version when
//! the window holds no unsaved edits. A newer version that comes while the window holds unsaved
//! edits, or a save that the site refuses because a newer change came first, is a conflict: the
//! edits stay in the window, no save goes to Drive, and the person reloads the latest version or
//! saves the edits as a copy. A save that fails for another reason, such as a lost connection,
//! tries again with the next edit or with Retry, and never on its own.
//!
//! A save can reach the site and its answer can still be lost on the way back. So the window
//! keeps the SHA-256 of the bytes of each save that failed: a newer version of the file that is
//! one of those saves, made on the window's version, is the window's own save, and the window
//! stands on it and goes on saving. It is no conflict, because nobody else changed the file.
//!
//! A window keeps no token: each call asks the account for the session of the moment. When the
//! person signs out, or the site ends the session, every Drive window stops at once and keeps its
//! document, with its unsaved edits, as a new document of this computer.
//!
//! A Drive window also joins its file's live room ([`room`]), which shows the other people in the
//! document and gives the person's role: a role below editor stops the saves, and a person who
//! loses access to the file leaves Drive as at a sign-out.
//!
//! When the room keeps the file's shared document, the window's document joins it ([`shared`]):
//! each edit goes to the room as an update, the other people's edits come in as they make them,
//! and the room's checkpoints save the file's versions, so the window saves no whole file and
//! downloads no newer version while its document follows the shared document.

mod room;
mod shared;

use std::time::Duration;

use f_office_docx::transaction::VersionId;
use gpui::{App, Context, Entity, PromptLevel, SharedString, Task, WeakEntity, Window};

use super::account;
use super::auth::{AppOrigin, AuthError, SessionToken};
use super::drive::{self, CloudFile, DriveItem, FIRST_SEQ, SavedVersion};
use super::ipc::CloudHandle;
use super::updater::sha256_hex;
use super::watcher::DiskWatchState;
use super::{
    AUTOSAVE_DEBOUNCE, AutoSaveState, DesktopHost, DesktopWindowEntry, DesktopWindows,
    continue_quit_sequence, finish_quit_sequence, replace_from_bytes, sanitize_title,
};
use crate::chrome::command_table::TopMenu;
use crate::chrome::{AccountNotice, CustomItem};
use crate::contract::SyncStatus;
use crate::export::{DocumentRevision, DocxExportJob};
use crate::host::message::strip_docx_extension;
use crate::host::{HostedView, log_error};
use crate::i18n::{Arg, MessageKey, t, t_fmt};
use crate::view::EditorView;

/// How often a Drive window asks the site whether its file changed.
pub(super) const DRIVE_CHECK_INTERVAL: Duration = Duration::from_secs(3);

/// The most failed saves that a Drive window remembers. A newer version of the file that is an
/// older failed save than these shows as a conflict.
const MAX_UNANSWERED_SAVES: usize = 8;

/// A version of a Word file of the user's Drive: the file's handle, the number of the version
/// and the revision that the site keeps of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DriveFile {
    /// The file's handle.
    pub(super) handle: CloudHandle,
    /// The number of the version.
    pub(super) seq: u64,
    /// The revision that the site keeps of the file.
    pub(super) revision: u64,
}

impl DriveFile {
    /// The version that `file` holds.
    #[must_use]
    pub(super) fn of(file: &CloudFile) -> Self {
        DriveFile {
            handle: file.item.handle.clone(),
            seq: file.seq,
            revision: file.item.revision,
        }
    }

    /// The first version of the new file `item`.
    fn uploaded(item: &DriveItem) -> Self {
        DriveFile {
            handle: item.handle.clone(),
            seq: FIRST_SEQ,
            revision: item.revision,
        }
    }
}

/// A save of a Drive window: the version of the file on which it was made, and the revision and
/// the version of the document that it holds.
#[derive(Clone, Copy, Debug)]
struct SentSave {
    base: u64,
    revision: DocumentRevision,
    version: VersionId,
}

/// A save whose answer did not come, with the SHA-256 of its bytes in hex: the site may keep it.
#[derive(Clone, Debug)]
struct UnansweredSave {
    sent: SentSave,
    digest: String,
}

/// The failed save of `unanswered` that the version `seq` of the file, whose bytes have the
/// SHA-256 `digest`, is: a save made on the version before it, with the same bytes.
fn unanswered_save_of(
    unanswered: &[UnansweredSave],
    seq: u64,
    digest: &str,
) -> Option<UnansweredSave> {
    unanswered
        .iter()
        .rev()
        .find(|save| save.sent.base.checked_add(1) == Some(seq) && save.digest == digest)
        .cloned()
}

/// What a save to Drive did.
struct SaveOutcome {
    /// The site's answer to the save.
    result: Result<SavedVersion, AuthError>,
    /// The SHA-256 of the saved bytes, in hex.
    digest: String,
    /// The failed earlier save that the site kept, and the version of the file that it made of
    /// it, when the site refused this save because of that version.
    kept: Option<(UnansweredSave, DriveFile)>,
}

/// Saves `bytes` as the next version of the Drive file `handle`, made on its version `base`.
/// When the site refuses the save because a newer version came first, and that version is one of
/// the failed earlier saves `unanswered`, the save goes again on that version.
fn save_on_drive(
    origin: &AppOrigin,
    token: &SessionToken,
    handle: &CloudHandle,
    bytes: &[u8],
    base: u64,
    unanswered: &[UnansweredSave],
) -> SaveOutcome {
    let refused = SaveOutcome {
        result: drive::save_cloud_file(origin, token, handle, bytes, base),
        digest: sha256_hex(bytes),
        kept: None,
    };
    if !matches!(refused.result, Err(AuthError::Conflict)) || unanswered.is_empty() {
        return refused;
    }
    let newest = match drive::fetch_cloud_file(origin, token, handle) {
        Ok(file) => file,
        // Whether the site keeps an earlier save is not known: the save failed as this call did.
        Err(error) => {
            return SaveOutcome {
                result: Err(error),
                ..refused
            };
        }
    };
    let Some(earlier) = unanswered_save_of(unanswered, newest.seq, &sha256_hex(&newest.bytes))
    else {
        return refused;
    };
    let result = if earlier.digest == refused.digest {
        // The site keeps these very bytes, so nothing is left to save.
        Ok(SavedVersion {
            seq: newest.seq,
            revision: newest.item.revision,
        })
    } else {
        drive::save_cloud_file(origin, token, handle, bytes, newest.seq)
    };
    SaveOutcome {
        result,
        kept: Some((earlier, DriveFile::of(&newest))),
        ..refused
    }
}

/// Where the saves of a Drive window stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SaveState {
    /// Each edit saves a short time after it.
    #[default]
    Going,
    /// The last save failed for a reason other than a newer change; the next edit or Retry saves
    /// again.
    Failed,
    /// A newer change of the file came first while the window held unsaved edits.
    Conflict,
}

/// What a window does once its edits are saved to Drive.
#[derive(Default)]
enum AfterSave {
    /// It stays open.
    #[default]
    Stay,
    /// It closes, as the person asked.
    Close,
    /// It goes on with quitting the app, with the windows that the quit has not asked yet.
    Quit(Vec<DesktopWindowEntry>),
}

/// What follows the end of a save.
enum SaveEnd {
    /// The window stays as it is.
    Nothing,
    /// The window closes.
    Close,
    /// The quit of the app goes on with these windows.
    ContinueQuit(Vec<DesktopWindowEntry>),
    /// The quit of the app stops, since the window's edits are not on Drive.
    StopQuit,
}

/// The Drive file of a window and where its saves stand.
pub(super) struct DriveBinding {
    /// The version on which the window's document stands: the one that it opened, or the one that
    /// its last save made.
    file: DriveFile,
    state: SaveState,
    /// What the save indicator says of a failed save or a conflict, in the app's language.
    reason: Option<String>,
    /// The number of the saves and reloads so far: the answer of a check that one of them
    /// overtook is dropped.
    epoch: u64,
    /// Whether the window asks the site about a newer version now.
    checking: bool,
    /// Whether an edit asked for a save while a save ran, so that one more save follows it.
    follow_up: bool,
    /// Whether the conflict prompt is open.
    prompting: bool,
    after_save: AfterSave,
    /// The saves on `file` that failed, oldest first: the site may keep one of them.
    unanswered: Vec<UnansweredSave>,
    /// What the save indicator says while the person's role on the file allows no edits, in the
    /// app's language; the saves stop while it is there.
    view_only: Option<String>,
    /// Whether the site said that the file is not available to the person, in an answer to a
    /// check, a save or a join of the room: the next check that says it too ends the binding, and
    /// one that finds the file forgets it.
    said_unavailable: bool,
    /// The file's live room, which ends with the binding.
    room: Option<room::LiveRoom>,
    /// The loop that asks the site about newer versions, which ends with the binding.
    _checks: Option<Task<()>>,
}

impl DriveBinding {
    /// The binding of a window whose document stands on `file`.
    pub(super) fn new(file: DriveFile) -> Self {
        DriveBinding {
            file,
            state: SaveState::Going,
            reason: None,
            epoch: 0,
            checking: false,
            follow_up: false,
            prompting: false,
            after_save: AfterSave::Stay,
            unanswered: Vec::new(),
            view_only: None,
            said_unavailable: false,
            room: None,
            _checks: None,
        }
    }

    /// The file's handle.
    pub(super) fn handle(&self) -> &CloudHandle {
        &self.file.handle
    }

    /// Stops the saves at `state`, with the indicator's text of `key`.
    fn stop(&mut self, state: SaveState, key: MessageKey, cx: &App) {
        self.state = state;
        self.reason = Some(t(cx, key).to_string());
    }

    /// Makes the window's document stand on `file`, a version that holds the window's edits up
    /// to a save of its own, so that no earlier failed save matters any more.
    fn stand_on(&mut self, file: DriveFile) {
        self.file = file;
        self.unanswered.clear();
    }

    /// Remembers the failed save `save`, which the site may keep.
    fn remember_unanswered(&mut self, save: UnansweredSave) {
        if self.unanswered.len() == MAX_UNANSWERED_SAVES {
            self.unanswered.remove(0);
        }
        self.unanswered.push(save);
    }

    /// Ends the wait of a close or a quit for the window's edits to reach Drive, after the saves
    /// or the room stopped before they got there, and says what follows: the window stays open,
    /// and a quit stops, so that the next request to close or quit asks the person.
    fn end_wait(&mut self) -> SaveEnd {
        match std::mem::take(&mut self.after_save) {
            AfterSave::Quit(_) => SaveEnd::StopQuit,
            AfterSave::Stay | AfterSave::Close => SaveEnd::Nothing,
        }
    }
}

/// What a check found on the site.
enum Remote {
    /// The file has no newer revision than the window knows; its item as the site keeps it.
    Same(DriveItem),
    /// The file's newer revision, with the SHA-256 of its bytes in hex.
    Newer { file: CloudFile, digest: String },
}

impl DesktopHost {
    /// The handle of the window's Drive file, none for a window of another document.
    pub(super) fn drive_handle(&self) -> Option<&CloudHandle> {
        self.drive.as_ref().map(DriveBinding::handle)
    }

    /// The save indicator of a Drive window, and of a window whose document uploads to Drive;
    /// none for a window of a file of this computer.
    pub(super) fn drive_sync_status(&self) -> Option<SyncStatus> {
        if self.uploading_to_drive {
            return Some(SyncStatus::Saving);
        }
        let binding = self.drive.as_ref()?;
        let unsaved = self.saves.is_dirty() || self.saves.saving().is_some();
        // The edits of a window that follows the room's shared document wait for the connection.
        let away = binding
            .room
            .as_ref()
            .filter(|room| room.shared.epoch.is_some())
            .and_then(|room| room.away.clone());
        Some(match binding.state {
            SaveState::Failed | SaveState::Conflict => SyncStatus::NotSaved {
                reason: binding.reason.clone(),
            },
            SaveState::Going if unsaved && binding.view_only.is_some() => SyncStatus::NotSaved {
                reason: binding.view_only.clone(),
            },
            SaveState::Going if unsaved && away.is_some() => SyncStatus::NotSaved { reason: away },
            SaveState::Going if unsaved => SyncStatus::Saving,
            SaveState::Going => SyncStatus::Saved,
        })
    }

    /// Makes the window a Drive window whose document stands on `file`: it saves to Drive from
    /// now on and leaves the file of this computer, if it had one, untouched.
    pub(super) fn bind_drive(
        &mut self,
        file: DriveFile,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        self.cancel_autosave_timer();
        self.autosave = AutoSaveState::default();
        self.path = None;
        self.is_blank_untitled = false;
        self.disk_watch = DiskWatchState::new(None);
        self.drive = Some(DriveBinding::new(file));
        self.start_drive_checks(window, cx);
        crate::chrome::schedule_refresh_native_menus(cx);
    }

    /// Starts the loop that asks the site every [`DRIVE_CHECK_INTERVAL`] whether the window's
    /// Drive file changed, and joins the file's live room.
    pub(super) fn start_drive_checks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let checks = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(DRIVE_CHECK_INTERVAL).await;
                let alive = this
                    .update_in(cx, |hosted, window, cx| {
                        hosted.host_mut().check_drive(window, cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });
        if let Some(binding) = self.drive.as_mut() {
            binding._checks = Some(checks);
        }
        self.join_live_room(window, cx);
    }

    /// Hears an edit of a Drive window: an edit after a failed save makes the saves go on, and
    /// the save follows a short time after the last edit. An edit during a conflict, or while the
    /// person's role allows no edits, stays in the window. In a window that follows the room's
    /// shared document, the edit goes to the room instead.
    pub(super) fn drive_edited(
        &mut self,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if self.follows_room() {
            self.shared_edited(view, cx);
            return;
        }
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        if binding.view_only.is_some() {
            return;
        }
        match binding.state {
            SaveState::Conflict => return,
            SaveState::Failed => {
                binding.state = SaveState::Going;
                binding.reason = None;
            }
            SaveState::Going => {}
        }
        let view = view.clone();
        self.autosave_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DEBOUNCE).await;
            let _ = this.update(cx, |hosted, cx| {
                // No close or quit waits for this save.
                let _ = hosted.host_mut().save_to_drive(&view, cx);
            });
        }));
    }

    /// Saves a Drive window now, as Save and Retry ask: a conflict opens its prompt, and a failed
    /// save tries again. Nothing saves while the person's role allows no edits.
    pub(super) fn save_drive_now(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        if binding.state == SaveState::Conflict {
            self.prompt_drive_conflict(view, window, cx);
            return;
        }
        if binding.view_only.is_some() {
            return;
        }
        binding.state = SaveState::Going;
        binding.reason = None;
        self.cancel_autosave_timer();
        // No close or quit waits for this save.
        let _ = self.save_to_drive(view, cx);
        cx.notify();
    }

    /// Saves the document's newest revision to Drive, on the version on which the window's
    /// document stands, unless a conflict holds the saves; a save that comes while another runs
    /// follows it. Says whether a save runs now: one that this call started, or one that ran
    /// already. None runs when nothing is unsaved, the person's role allows no edits, no session
    /// is there or the document cannot be written. A window that follows the room's shared
    /// document sends its edits to the room now instead, and its save runs while the room has
    /// not stored them on a connection that it greeted.
    #[must_use]
    fn save_to_drive(
        &mut self,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        if self.follows_room() {
            return self.take_now(view, cx);
        }
        let saving = self.saves.saving().is_some();
        let dirty = self.saves.is_dirty();
        let Some(binding) = self.drive.as_mut() else {
            return false;
        };
        if binding.state == SaveState::Conflict || binding.view_only.is_some() {
            return false;
        }
        if saving {
            binding.follow_up = true;
            return true;
        }
        if !dirty {
            return false;
        }
        let Some((origin, token)) = account::drive_session(cx) else {
            return false;
        };
        let version = view.read(cx).doc().source().version();
        let job = match DocxExportJob::capture(view.read(cx).session()) {
            Ok(job) => job,
            Err(error) => {
                log_error(&format!("the document was not saved to Drive: {error}"));
                binding.stop(SaveState::Failed, MessageKey::EditorDriveNotSavedFailed, cx);
                return false;
            }
        };
        binding.follow_up = false;
        binding.epoch += 1;
        let sent = SentSave {
            base: binding.file.seq,
            revision: job.revision,
            version,
        };
        let handle = binding.file.handle.clone();
        let unanswered = binding.unanswered.clone();
        self.saves.save_started_version(sent.revision, sent.version);
        let bytes = job.bytes;
        let asked = token.clone();
        let task = cx.background_executor().spawn(async move {
            save_on_drive(&origin, &asked, &handle, &bytes, sent.base, &unanswered)
        });
        let view = view.clone();
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let end = this.update(cx, |hosted, cx| {
                let host = hosted.host_mut();
                let end = host.saved_to_drive(&view, sent, outcome, token, cx);
                host.room_moved(&view, cx);
                // A window that waited with its join for its edits to reach Drive asks now.
                host.ask_room(&view, cx);
                end
            });
            if let Ok(end) = end {
                cx.update(|cx| carry_out_save_end(&this, end, cx));
            }
        })
        .detach();
        true
    }

    /// Hears what the save `sent` did, and says what follows.
    fn saved_to_drive(
        &mut self,
        view: &Entity<EditorView>,
        sent: SentSave,
        outcome: SaveOutcome,
        token: SessionToken,
        cx: &mut Context<HostedView<Self>>,
    ) -> SaveEnd {
        let SaveOutcome {
            result,
            digest,
            kept,
        } = outcome;
        if let Some((earlier, _)) = &kept {
            self.saves.save_finished_version(
                earlier.sent.revision,
                Some(earlier.sent.version),
                true,
            );
        }
        self.saves
            .save_finished_version(sent.revision, Some(sent.version), result.is_ok());
        let dirty = self.saves.is_dirty();
        let Some(binding) = self.drive.as_mut() else {
            return SaveEnd::Nothing;
        };
        cx.notify();
        if let Some((_, file)) = kept {
            // The site kept a failed earlier save, and this save went on the version of it.
            binding.stand_on(file);
        }
        let stored = match result {
            Ok(saved) => {
                binding.file.seq = saved.seq;
                binding.file.revision = binding.file.revision.max(saved.revision);
                binding.unanswered.clear();
                binding.state = SaveState::Going;
                binding.reason = None;
                true
            }
            Err(AuthError::Conflict) => {
                binding.stop(
                    SaveState::Conflict,
                    MessageKey::EditorDriveNotSavedConflict,
                    cx,
                );
                false
            }
            Err(AuthError::SessionEnded) => {
                cx.defer(move |cx| account::end_session_of(&token, cx));
                false
            }
            Err(AuthError::FileUnavailable) => {
                // The site answered and kept nothing; the next check asks whether the person lost
                // the file.
                log_error("the site refused the save to Drive: the file is not available");
                binding.said_unavailable = true;
                binding.stop(SaveState::Failed, MessageKey::EditorDriveNotSavedFailed, cx);
                false
            }
            Err(error) => {
                log_error(&format!("the document was not saved to Drive: {error}"));
                binding.stop(SaveState::Failed, MessageKey::EditorDriveNotSavedFailed, cx);
                // The save may have reached the site with its answer lost on the way back.
                let base = binding.file.seq;
                binding.remember_unanswered(UnansweredSave {
                    sent: SentSave { base, ..sent },
                    digest,
                });
                false
            }
        };
        if !stored {
            return binding.end_wait();
        }
        if dirty {
            // An edit came during the save: its own timer saves it, unless it asked already, or
            // the window waits to close. A wait whose next save cannot start ends, as when the
            // person's role allows no edits any more.
            if (binding.follow_up || !matches!(binding.after_save, AfterSave::Stay))
                && !self.save_to_drive(view, cx)
            {
                return self
                    .drive
                    .as_mut()
                    .map_or(SaveEnd::Nothing, DriveBinding::end_wait);
            }
            return SaveEnd::Nothing;
        }
        match std::mem::take(&mut binding.after_save) {
            AfterSave::Stay => SaveEnd::Nothing,
            AfterSave::Close => SaveEnd::Close,
            AfterSave::Quit(rest) => SaveEnd::ContinueQuit(rest),
        }
    }

    /// Asks the site whether the window's Drive file has a newer revision, unless a save, a
    /// check or a conflict is open. A window that follows the room's shared document asks only
    /// for the file's name and revision: the room brings the newer versions' edits, and a read
    /// of the file's bytes would make the room save its shared document as a version.
    pub(super) fn check_drive(&mut self, window: &mut Window, cx: &mut Context<HostedView<Self>>) {
        let follows = self.follows_room();
        let saving = self.saves.saving().is_some() || self.uploading_to_drive;
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        if binding.checking || saving || binding.state == SaveState::Conflict {
            return;
        }
        let Some((origin, token)) = account::drive_session(cx) else {
            return;
        };
        binding.checking = true;
        let (epoch, known) = (binding.epoch, binding.file.revision);
        let handle = binding.file.handle.clone();
        let asked = token.clone();
        let task = cx.background_executor().spawn(async move {
            let item = drive::fetch_item(&origin, &asked, &handle)?;
            if item.revision <= known || follows {
                return Ok(Remote::Same(item));
            }
            let file = drive::fetch_cloud_file(&origin, &asked, &handle)?;
            let digest = sha256_hex(&file.bytes);
            Ok(Remote::Newer { file, digest })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |hosted, window, cx| {
                checked_drive(hosted, epoch, result, token, window, cx);
            });
        })
        .detach();
    }

    /// Hears that the site said that the window's Drive file is not available to the person, as
    /// a join of the room did, and asks the site about the file at once: a check that says it
    /// too ends the binding.
    fn hear_file_unavailable(&mut self, window: &mut Window, cx: &mut Context<HostedView<Self>>) {
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        binding.said_unavailable = true;
        self.check_drive(window, cx);
    }

    /// Ends the window's Drive binding after the person lost access to the file: the saves and
    /// checks stop, and the window keeps its document, with its unsaved edits, as a new document
    /// of this computer.
    fn lose_drive_access(&mut self, cx: &mut Context<HostedView<Self>>) {
        let Some(mut binding) = self.drive.take() else {
            return;
        };
        self.cancel_autosave_timer();
        if matches!(binding.end_wait(), SaveEnd::StopQuit) {
            cx.defer(|cx| finish_quit_sequence(cx, false));
        }
        account::show_notice(AccountNotice::AccessEnded, cx);
        crate::chrome::schedule_refresh_native_menus(cx);
        cx.notify();
    }

    /// Ends the wait of a close or a quit for the window's edits to reach Drive
    /// ([`DriveBinding::end_wait`]), after the room stopped before it stored them: the window
    /// stays open, and a quit stops after the effects of the moment.
    fn end_drive_wait(&mut self, cx: &mut Context<HostedView<Self>>) {
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        if matches!(binding.end_wait(), SaveEnd::StopQuit) {
            cx.defer(|cx| finish_quit_sequence(cx, false));
        }
    }

    /// Takes the name that the site keeps of the window's Drive file as its title.
    fn take_drive_name(&mut self, name: &str, window: &mut Window) {
        if let Some(title) = sanitize_title(name)
            && title != self.title
        {
            self.title = title;
            window.set_window_title(&self.title);
        }
    }

    /// Asks whether to reload the latest version of the window's Drive file, dropping the edits,
    /// or to save the edits as a copy on Drive.
    fn prompt_drive_conflict(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let Some(binding) = self.drive.as_mut() else {
            return;
        };
        if binding.prompting {
            return;
        }
        binding.prompting = true;
        let title = t_fmt(
            cx,
            MessageKey::EditorDriveConflictTitle,
            &[("title", Arg::Str(&self.title))],
        );
        let detail = t(cx, MessageKey::EditorDriveConflictDetail);
        let buttons = [
            t(cx, MessageKey::EditorDriveReloadLatest),
            t(cx, MessageKey::EditorDriveSaveCopy),
            t(cx, MessageKey::CommonCancel),
        ];
        let labels: Vec<&str> = buttons.iter().map(|label| label.as_ref()).collect();
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&*detail),
            labels.as_slice(),
            cx,
        );
        let view = view.clone();
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.ok();
            let _ = this.update_in(cx, |hosted, window, cx| {
                let host = hosted.host_mut();
                if let Some(binding) = host.drive.as_mut() {
                    binding.prompting = false;
                }
                match choice {
                    Some(0) => host.reload_latest_from_drive(window, cx),
                    Some(1) => host.save_copy_to_drive(&view, window, cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Downloads the latest version of the window's Drive file and shows it, dropping the
    /// window's unsaved edits.
    fn reload_latest_from_drive(
        &mut self,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let Some(binding) = self.drive.as_ref() else {
            return;
        };
        let Some((origin, token)) = account::drive_session(cx) else {
            return;
        };
        let handle = binding.file.handle.clone();
        let asked = token.clone();
        let task = cx
            .background_executor()
            .spawn(async move { drive::fetch_cloud_file(&origin, &asked, &handle) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |hosted, window, cx| match result {
                Ok(file) if hosted.host().drive.is_some() => {
                    show_drive_version(hosted, &file, window, cx);
                }
                Ok(_) => {}
                Err(error) => drive_call_failed(error, token, cx),
            });
        })
        .detach();
    }

    /// Saves the document as a new Word file of the Drive's top folder, named as a copy of the
    /// window's file, and makes the window the copy's Drive window.
    fn save_copy_to_drive(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let name = t_fmt(
            cx,
            MessageKey::EditorDriveCopyName,
            &[("name", Arg::Str(&self.title))],
        );
        self.upload_to_drive(&format!("{name}.docx"), view, window, cx);
    }

    /// Saves the window's document to Drive, as File > Save to Drive asks: a Drive window saves
    /// now, and another window uploads its document as a new Word file of the Drive's top folder
    /// and becomes that file's Drive window, after a sign-in when nobody is signed in. The file
    /// of this computer stays untouched.
    pub(super) fn save_window_to_drive(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if self.drive.is_some() {
            self.save_drive_now(view, window, cx);
            return;
        }
        if account::drive_session(cx).is_none() {
            account::queue_upload(cx.weak_entity(), cx);
            return;
        }
        let name = format!("{}.docx", strip_docx_extension(&self.title));
        self.upload_to_drive(&name, view, window, cx);
    }

    /// Uploads the document as the new Word file `name` of the Drive's top folder, and makes the
    /// window that file's Drive window once the site keeps it.
    fn upload_to_drive(
        &mut self,
        name: &str,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        if self.uploading_to_drive {
            return;
        }
        let Some((origin, token)) = account::drive_session(cx) else {
            return;
        };
        let version = view.read(cx).doc().source().version();
        let job = match DocxExportJob::capture(view.read(cx).session()) {
            Ok(job) => job,
            Err(error) => {
                log_error(&format!("the document was not saved to Drive: {error}"));
                account::show_notice(AccountNotice::NotUploaded, cx);
                return;
            }
        };
        let revision = job.revision;
        self.saves.save_started_version(revision, version);
        self.uploading_to_drive = true;
        cx.notify();
        let bytes = job.bytes;
        let name = name.to_owned();
        let asked = token.clone();
        let task = cx
            .background_executor()
            .spawn(async move { drive::upload_to_drive(&origin, &asked, &name, &bytes, None) });
        let view = view.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |hosted, window, cx| {
                let host = hosted.host_mut();
                host.uploading_to_drive = false;
                let current = account::drive_session(cx).is_some_and(|(_, now)| now == token);
                let stored = result.is_ok() && current;
                host.saves
                    .save_finished_version(revision, Some(version), stored);
                match result {
                    Ok(item) if current => {
                        host.bind_drive(DriveFile::uploaded(&item), window, cx);
                        host.take_drive_name(&item.name, window);
                        if host.saves.is_dirty() {
                            host.drive_edited(&view, cx);
                        }
                    }
                    Ok(_) => {}
                    Err(error) => drive_call_failed(error, token, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Renames the window's Drive file to `title` with the `.docx` extension; the window shows
    /// the new title at once, and the old one again when the site refuses the rename.
    pub(super) fn rename_on_drive(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let (Some(stem), Some(binding)) = (sanitize_title(title), self.drive.as_ref()) else {
            return;
        };
        let Some((origin, token)) = account::drive_session(cx) else {
            return;
        };
        let handle = binding.file.handle.clone();
        let name = format!("{stem}.docx");
        let old = std::mem::replace(&mut self.title, stem);
        window.set_window_title(&self.title);
        let asked = token.clone();
        let task = cx
            .background_executor()
            .spawn(async move { drive::rename_drive_item(&origin, &asked, &handle, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |hosted, window, cx| {
                let host = hosted.host_mut();
                match result {
                    Ok(item) => host.take_drive_name(&item.name, window),
                    Err(error) => {
                        log_error(&format!("the file was not renamed on Drive: {error}"));
                        host.title = old;
                        window.set_window_title(&host.title);
                        if error == AuthError::SessionEnded {
                            cx.defer(move |cx| account::end_session_of(&token, cx));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Hears a request to close a Drive window: one with nothing unsaved closes at once, and one
    /// whose saves go on closes once its edits are on Drive. `None` for a window that is no Drive
    /// window, or whose saves stopped, which asks as a window of this computer does.
    pub(super) fn request_drive_close(
        &mut self,
        view: &Entity<EditorView>,
        cx: &mut Context<HostedView<Self>>,
    ) -> Option<bool> {
        let unsaved = self.saves.is_dirty() || self.saves.saving().is_some();
        let binding = self.drive.as_mut()?;
        if !unsaved {
            return Some(true);
        }
        if binding.state != SaveState::Going || binding.view_only.is_some() {
            return None;
        }
        self.cancel_autosave_timer();
        if !self.save_to_drive(view, cx) {
            return None;
        }
        self.drive.as_mut()?.after_save = AfterSave::Close;
        Some(false)
    }

    /// Takes a Drive window whose saves go on into the quit of the app: it saves its edits and
    /// then goes on with the windows `rest`. Gives `rest` back for a window that asks as a
    /// window of this computer does: one whose saves stopped, and one whose save cannot start,
    /// as when the document cannot be written.
    pub(super) fn save_drive_before_quit(
        &mut self,
        view: &Entity<EditorView>,
        rest: Vec<DesktopWindowEntry>,
        cx: &mut Context<HostedView<Self>>,
    ) -> Result<(), Vec<DesktopWindowEntry>> {
        if self
            .drive
            .as_ref()
            .is_none_or(|binding| binding.state != SaveState::Going || binding.view_only.is_some())
        {
            return Err(rest);
        }
        self.cancel_autosave_timer();
        if !self.save_to_drive(view, cx) {
            return Err(rest);
        }
        match self.drive.as_mut() {
            Some(binding) => {
                binding.after_save = AfterSave::Quit(rest);
                Ok(())
            }
            None => Err(rest),
        }
    }

    /// Whether the window holds edits that are not on Drive or in its file.
    pub(super) fn has_unsaved_edits(&self) -> bool {
        self.saves.is_dirty() || (self.drive.is_some() && self.saves.saving().is_some())
    }
}

/// Hears the answer of a check of the Drive window `hosted`: a newer version that is a failed save
/// of the window is its own, another newer version shows when the window holds no unsaved edits,
/// and is a conflict when it does.
fn checked_drive(
    hosted: &mut HostedView<DesktopHost>,
    epoch: u64,
    result: Result<Remote, AuthError>,
    token: SessionToken,
    window: &mut Window,
    cx: &mut Context<HostedView<DesktopHost>>,
) {
    let host = hosted.host_mut();
    let unsaved = host.saves.is_dirty() || host.saves.saving().is_some();
    let Some(binding) = host.drive.as_mut() else {
        return;
    };
    binding.checking = false;
    if binding.epoch != epoch {
        return;
    }
    match &result {
        Ok(_) => binding.said_unavailable = false,
        Err(AuthError::FileUnavailable) => {
            // The site said it before, in a check, a save or a join of the room: the person lost
            // the file. Else the next check asks again.
            if std::mem::replace(&mut binding.said_unavailable, true) {
                host.lose_drive_access(cx);
            }
            return;
        }
        Err(_) => {}
    }
    if let Ok(Remote::Newer { file, digest }) = &result
        && let Some(earlier) = unanswered_save_of(&binding.unanswered, file.seq, digest)
    {
        take_unanswered_save(hosted, earlier, file, window, cx);
        cx.notify();
        return;
    }
    match result {
        Ok(Remote::Same(item)) => {
            binding.file.revision = binding.file.revision.max(item.revision);
            host.take_drive_name(&item.name, window);
        }
        Ok(Remote::Newer { file, .. }) if file.seq <= binding.file.seq => {
            binding.file.revision = file.item.revision;
            host.take_drive_name(&file.item.name, window);
        }
        Ok(Remote::Newer { .. }) if unsaved => {
            binding.stop(
                SaveState::Conflict,
                MessageKey::EditorDriveNotSavedConflict,
                cx,
            );
            host.cancel_autosave_timer();
        }
        Ok(Remote::Newer { file, .. }) => show_drive_version(hosted, &file, window, cx),
        Err(AuthError::SessionEnded) => {
            cx.defer(move |cx| account::end_session_of(&token, cx));
        }
        // The site is out of reach or answered wrongly: the next check asks again.
        Err(_) => {}
    }
    cx.notify();
}

/// Shows `file`, a version of the Drive file of the window `hosted`, in place of its document;
/// the window then stands on that version with nothing unsaved.
fn show_drive_version(
    hosted: &mut HostedView<DesktopHost>,
    file: &CloudFile,
    window: &mut Window,
    cx: &mut Context<HostedView<DesktopHost>>,
) {
    if !replace_from_bytes(hosted, &file.bytes, cx) {
        return;
    }
    let host = hosted.host_mut();
    host.cancel_autosave_timer();
    if let Some(binding) = host.drive.as_mut() {
        binding.stand_on(DriveFile::of(file));
        binding.state = SaveState::Going;
        binding.reason = None;
        binding.epoch += 1;
    }
    host.take_drive_name(&file.item.name, window);
    let view = hosted.view().clone();
    let host = hosted.host_mut();
    host.room_moved(&view, cx);
    // The window stands on a version with nothing unsaved, so its document may join the room's
    // shared document.
    host.ask_room(&view, cx);
}

/// Takes `file`, a newer version of the Drive file of the window `hosted`, as the window's failed
/// save `earlier`, which the site kept although its answer was lost: the window stands on it, and
/// the edits made after that save go to Drive on it.
fn take_unanswered_save(
    hosted: &mut HostedView<DesktopHost>,
    earlier: UnansweredSave,
    file: &CloudFile,
    window: &mut Window,
    cx: &mut Context<HostedView<DesktopHost>>,
) {
    let view = hosted.view().clone();
    let host = hosted.host_mut();
    host.saves
        .save_finished_version(earlier.sent.revision, Some(earlier.sent.version), true);
    if let Some(binding) = host.drive.as_mut() {
        binding.stand_on(DriveFile::of(file));
        binding.state = SaveState::Going;
        binding.reason = None;
    }
    host.take_drive_name(&file.item.name, window);
    // No close or quit waits at a check.
    let _ = host.save_to_drive(&view, cx);
    host.room_moved(&view, cx);
}

/// Hears that a Drive call of the session `token` failed: a session that the site ended signs
/// out, and other failures say so.
fn drive_call_failed(error: AuthError, token: SessionToken, cx: &mut App) {
    let notice = match error {
        AuthError::SessionEnded => {
            cx.defer(move |cx| account::end_session_of(&token, cx));
            return;
        }
        AuthError::Network(detail) => {
            log_error(&format!("cannot reach the site for Drive: {detail}"));
            AccountNotice::Offline
        }
        error => {
            log_error(&format!("the document was not saved to Drive: {error}"));
            AccountNotice::NotUploaded
        }
    };
    account::show_notice(notice, cx);
}

/// Carries out what follows the end of a save of the window `this`.
fn carry_out_save_end(this: &WeakEntity<HostedView<DesktopHost>>, end: SaveEnd, cx: &mut App) {
    let close = |cx: &mut App| {
        let _ = this.update(cx, |hosted, _| {
            hosted.host_mut().close_guard.confirm_close()
        });
    };
    match end {
        SaveEnd::Nothing => {}
        SaveEnd::Close => {
            close(cx);
            if let Some(window) = window_of(this, cx) {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        }
        SaveEnd::ContinueQuit(rest) => {
            close(cx);
            continue_quit_sequence(rest, cx);
        }
        SaveEnd::StopQuit => finish_quit_sequence(cx, false),
    }
}

/// The window of the host `this`.
fn window_of(
    this: &WeakEntity<HostedView<DesktopHost>>,
    cx: &App,
) -> Option<gpui::AnyWindowHandle> {
    cx.try_global::<DesktopWindows>()?
        .entries
        .iter()
        .find(|entry| entry.hosted.entity_id() == this.entity_id())
        .map(|entry| entry.window)
}

/// The open windows with their hosts.
fn hosted_windows(cx: &App) -> Vec<(gpui::AnyWindowHandle, Entity<HostedView<DesktopHost>>)> {
    cx.try_global::<DesktopWindows>()
        .map(|windows| {
            windows
                .entries
                .iter()
                .filter_map(|entry| Some((entry.window, entry.hosted.upgrade()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// Brings the Drive window of `handle` to the front; `false` when no window shows that file.
pub(super) fn activate_drive_window(handle: &CloudHandle, cx: &mut App) -> bool {
    let found = hosted_windows(cx)
        .into_iter()
        .find(|(_, hosted)| hosted.read(cx).host().drive_handle() == Some(handle));
    let Some((window, _)) = found else {
        return false;
    };
    window
        .update(cx, |_, window, _| window.activate_window())
        .is_ok()
}

/// Saves the window of `hosted` to Drive, as its File > Save to Drive asked before the sign-in
/// that has just ended.
pub(super) fn upload_queued(hosted: &WeakEntity<HostedView<DesktopHost>>, cx: &mut App) {
    let (Some(entity), Some(window)) = (hosted.upgrade(), window_of(hosted, cx)) else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        entity.update(cx, |hosted, cx| {
            let view = hosted.view().clone();
            hosted.host_mut().save_window_to_drive(&view, window, cx);
        });
    });
}

/// Ends every Drive window after the sign-out: each stops its saves and checks and keeps its
/// document, with its unsaved edits, as a new document of this computer. Runs after the effects
/// of the moment, so that no window's host is in use.
pub(super) fn detach_drive_windows(cx: &mut App) {
    cx.defer(|cx| {
        let mut stop_quit = false;
        for (_, hosted) in hosted_windows(cx) {
            hosted.update(cx, |hosted, cx| {
                let view = hosted.view().clone();
                let host = hosted.host_mut();
                if let Some(mut binding) = host.drive.take() {
                    host.cancel_autosave_timer();
                    stop_quit |= matches!(binding.end_wait(), SaveEnd::StopQuit);
                    // The window leaves its file's live room, and with it the room's people.
                    view.update(cx, |view, cx| {
                        view.set_remote_presences(Vec::new(), true, cx)
                    });
                    cx.notify();
                }
            });
        }
        if stop_quit {
            finish_quit_sequence(cx, false);
        }
    });
}

/// The id of the desktop's `File -> Save to Drive` menu item.
pub use crate::chrome::SAVE_TO_DRIVE_ITEM_ID;

/// Builds the desktop's `File -> Save to Drive` menu item.
#[must_use]
pub(super) fn save_to_drive_item() -> CustomItem {
    CustomItem {
        id: SharedString::new_static(SAVE_TO_DRIVE_ITEM_ID),
        menu: TopMenu::File,
        top_group: Some(1),
        label: SharedString::new_static("Save to Drive"),
        key: None,
    }
}

#[cfg(test)]
pub(in crate::host::desktop) mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use f_office_fonts::FontDb;
    use gpui::{AnyWindowHandle, App, Entity, TestAppContext};

    use super::{AUTOSAVE_DEBOUNCE, DRIVE_CHECK_INTERVAL, SAVE_TO_DRIVE_ITEM_ID};
    use crate::chrome::{
        AccountAction, AccountNotice, AccountStatus, ChromeTarget as _, FolderEntryKind,
    };
    use crate::contract::{EditorCommand, SyncStatus};
    use crate::doc::DocSession;
    use crate::export::DocxExportJob;
    use crate::host::desktop::account::tests::{
        memory_store, notice, sign_in_by_paste, start, status, wait_for,
    };
    use crate::host::desktop::account::{CallbackRoute, account_state, run_account_action};
    use crate::host::desktop::auth::DOCX_MIME;
    use crate::host::desktop::auth::mock_site::MockSite;
    use crate::host::desktop::config::DesktopConfigStore;
    use crate::host::desktop::platform::{DesktopPlatform, TempDesktopPlatform};
    use crate::host::desktop::{
        DesktopHost, DesktopWindows, continue_quit_sequence, init_desktop_app,
        open_window_with_platform,
    };
    use crate::host::{AppHost as _, HostedView};
    use crate::view::EditorView;
    use f_office_docs::editor::DocHost as _;

    pub(in crate::host::desktop) const PLAN: &str = "PlanPlanPlanPlanPlan01";

    /// The longest real time that a step may take.
    pub(in crate::host::desktop) const WAIT: Duration = Duration::from_secs(10);

    /// A Word file whose one paragraph is `text`.
    pub(in crate::host::desktop) fn docx(text: &str) -> Vec<u8> {
        let doc = DocSession::new(FontDb::new(), 0, vec![text.to_owned()]).expect("a document");
        DocxExportJob::capture(doc.session())
            .expect("its file")
            .bytes
    }

    /// The text of the Word file `bytes`.
    pub(in crate::host::desktop) fn text_of(bytes: &[u8]) -> String {
        let doc = DocSession::open_docx_bytes(FontDb::new(), 0, bytes, None).expect("a document");
        String::from_utf8_lossy(&doc.write_text().expect("its text")).into_owned()
    }

    /// The site's text and version of the file `handle`.
    fn on_site(site: &MockSite, handle: &str) -> (String, u64) {
        let (bytes, seq) = site.file(handle).expect("the site keeps the file");
        (text_of(&bytes), seq)
    }

    /// A signed-in app on the mock site, and the browser that it opens pages in.
    pub(in crate::host::desktop) fn signed_in_app(
        cx: &mut TestAppContext,
        site: &MockSite,
    ) -> Arc<TempDesktopPlatform> {
        cx.update(init_desktop_app);
        let platform = start(
            cx,
            site.origin(),
            &memory_store(),
            CallbackRoute::Scheme,
            (FontDb::new(), 0),
        );
        sign_in_by_paste(cx, site, &platform);
        platform
    }

    /// A window of the app.
    pub(in crate::host::desktop) struct Win {
        pub(in crate::host::desktop) window: AnyWindowHandle,
        pub(in crate::host::desktop) hosted: Entity<HostedView<DesktopHost>>,
        pub(in crate::host::desktop) view: Entity<EditorView>,
    }

    /// The windows of the app.
    pub(in crate::host::desktop) fn windows(cx: &App) -> Vec<Win> {
        cx.try_global::<DesktopWindows>()
            .map(|windows| {
                windows
                    .entries
                    .iter()
                    .filter_map(|entry| {
                        Some(Win {
                            window: entry.window,
                            hosted: entry.hosted.upgrade()?,
                            view: entry.view.upgrade()?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The Drive window of `handle`, if one is open.
    pub(in crate::host::desktop) fn drive_window(cx: &App, handle: &str) -> Option<Win> {
        windows(cx).into_iter().find(|win| {
            win.hosted
                .read(cx)
                .host()
                .drive_handle()
                .is_some_and(|open| open.as_str() == handle)
        })
    }

    /// Opens the Drive file `handle` from the Files panel and gives its window, once the file's
    /// live room greeted it.
    pub(in crate::host::desktop) fn open_from_panel(cx: &mut TestAppContext, handle: &str) -> Win {
        cx.update(|cx| run_account_action(AccountAction::OpenDriveFile(handle.into()), cx));
        wait_for(cx, WAIT, |cx| {
            drive_window(cx, handle).is_some_and(|win| win.hosted.read(cx).host().room_greeted())
        });
        cx.read(|cx| drive_window(cx, handle))
            .expect("the Drive window")
    }

    pub(in crate::host::desktop) fn sync(cx: &TestAppContext, win: &Win) -> SyncStatus {
        cx.read(|cx| win.hosted.read(cx).host().sync_status())
    }

    pub(in crate::host::desktop) fn title(cx: &TestAppContext, win: &Win) -> String {
        cx.read(|cx| win.hosted.read(cx).host().document_title().to_owned())
    }

    pub(in crate::host::desktop) fn text_in(cx: &App, win: &Win) -> String {
        let text = win.view.read(cx).doc().write_text().expect("the text");
        String::from_utf8_lossy(&text).into_owned()
    }

    pub(in crate::host::desktop) fn shown_text(cx: &TestAppContext, win: &Win) -> String {
        cx.read(|cx| text_in(cx, win))
    }

    /// Types `text` into the window.
    pub(in crate::host::desktop) fn type_in(cx: &mut TestAppContext, win: &Win, text: &str) {
        let view = win.view.clone();
        win.window
            .update(cx, |_, _, cx| {
                view.update(cx, |view, cx| {
                    let _ = view.dispatch(EditorCommand::InsertText(text.to_owned()), cx);
                });
            })
            .expect("type");
        cx.run_until_parked();
    }

    /// Saves the window as Save and Retry do.
    pub(in crate::host::desktop) fn save_now(cx: &mut TestAppContext, win: &Win) {
        let hosted = win.hosted.clone();
        win.window
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    let view = hosted.view().clone();
                    hosted.host_mut().save_document(&view, window, cx);
                });
            })
            .expect("save");
        cx.run_until_parked();
    }

    /// Opens a window of a new document, as File > New does, and gives it.
    pub(in crate::host::desktop) fn new_window(
        cx: &mut TestAppContext,
        platform: &Arc<TempDesktopPlatform>,
        fonts: &FontDb,
        face_count: usize,
    ) -> Win {
        let shared: Arc<dyn DesktopPlatform> = Arc::clone(platform) as Arc<dyn DesktopPlatform>;
        let before = cx.read(windows).len();
        cx.update(|cx| {
            open_window_with_platform(
                fonts,
                face_count,
                None,
                DesktopConfigStore::ephemeral(),
                shared,
                cx,
            );
        });
        cx.run_until_parked();
        let mut open = cx.read(windows);
        assert_eq!(open.len(), before + 1, "a new window opened");
        open.pop().expect("the new document's window")
    }

    /// Runs File > Save to Drive in the window.
    pub(in crate::host::desktop) fn save_to_drive(cx: &mut TestAppContext, win: &Win) {
        let hosted = win.hosted.clone();
        win.window
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    let view = hosted.view().clone();
                    hosted
                        .host_mut()
                        .carry_out_custom(SAVE_TO_DRIVE_ITEM_ID, &view, window, cx);
                });
            })
            .expect("save to Drive");
        cx.run_until_parked();
    }

    /// Lets the time of `step` pass.
    pub(in crate::host::desktop) fn pass(cx: &mut TestAppContext, step: Duration) {
        cx.executor().advance_clock(step);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_drive_window_saves_each_edit_on_its_version_and_shows_a_newer_one(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        signed_in_app(cx, &site);
        let win = open_from_panel(cx, PLAN);
        assert_eq!(title(cx, &win), "Plan");
        assert_eq!(sync(cx, &win), SyncStatus::Saved);
        assert_eq!(cx.read(|cx| win.hosted.read(cx).auto_save_enabled()), None);

        // An edit saves a short time after it, as version 1.
        type_in(cx, &win, "Mine ");
        assert_eq!(sync(cx, &win), SyncStatus::Saving);
        pass(cx, AUTOSAVE_DEBOUNCE);
        wait_for(cx, WAIT, |_| on_site(&site, PLAN).1 == 1);
        let saved = on_site(&site, PLAN).0;
        assert!(
            saved.contains("Mine") && saved.contains("First line"),
            "{saved}"
        );
        assert_eq!(sync(cx, &win), SyncStatus::Saved);

        // A newer version that someone else saved shows in the window at the next check.
        site.change_file(PLAN, &docx("Web edit"));
        pass(cx, DRIVE_CHECK_INTERVAL);
        wait_for(cx, WAIT, |cx| text_in(cx, &win).starts_with("Web edit"));
        assert_eq!(sync(cx, &win), SyncStatus::Saved);

        // The next edit saves on that version.
        type_in(cx, &win, "Again ");
        pass(cx, AUTOSAVE_DEBOUNCE);
        wait_for(cx, WAIT, |_| on_site(&site, PLAN).1 == 3);
        let saved = on_site(&site, PLAN).0;
        assert!(
            saved.contains("Again") && saved.starts_with("Web e"),
            "{saved}"
        );

        // A link to the open file brings its window to the front and opens no second one.
        let count = cx.read(|cx| windows(cx).len());
        cx.update(|cx| run_account_action(AccountAction::OpenDriveFile(PLAN.into()), cx));
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| windows(cx).len()), count);

        // Closing with an edit that is not saved yet saves it, then closes.
        type_in(cx, &win, "Last ");
        let hosted = win.hosted.clone();
        let closes = win
            .window
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| hosted.request_close(window, cx))
            })
            .expect("close");
        assert!(!closes, "the window waits for its save");
        let closed = win.window.window_id();
        wait_for(cx, WAIT, |cx| {
            cx.windows().iter().all(|open| open.window_id() != closed)
        });
        assert!(on_site(&site, PLAN).0.contains("Last"));
        assert!(!cx.has_pending_prompt());

        let token = site.session();
        for head in site.heads() {
            assert!(
                !head
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .contains(token.expose())
            );
        }
    }

    #[gpui::test]
    fn a_newer_change_under_unsaved_edits_is_a_conflict_that_a_copy_or_a_reload_ends(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        signed_in_app(cx, &site);
        let win = open_from_panel(cx, PLAN);

        // Someone else saves before the window's edit: the site refuses the window's save, and
        // nothing of the other change is lost.
        type_in(cx, &win, "Mine ");
        site.change_file(PLAN, &docx("Web edit"));
        pass(cx, AUTOSAVE_DEBOUNCE);
        wait_for(cx, WAIT, |cx| {
            drive_window(cx, PLAN).is_some_and(|win| {
                matches!(
                    win.hosted.read(cx).host().sync_status(),
                    SyncStatus::NotSaved { .. }
                )
            })
        });
        let (text, seq) = on_site(&site, PLAN);
        assert!(text.starts_with("Web edit") && seq == 1, "{text} {seq}");

        // Edits during the conflict stay in the window.
        type_in(cx, &win, "More ");
        pass(cx, AUTOSAVE_DEBOUNCE + DRIVE_CHECK_INTERVAL);
        assert_eq!(on_site(&site, PLAN).1, 1);

        // Save asks; a copy keeps the edits as a new file, and the window goes on with it.
        save_now(cx, &win);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Save a copy");
        wait_for(cx, WAIT, |_| site.names_in(None).len() == 2);
        let (copy, name) = site.names_in(None).pop().expect("the copy");
        assert_eq!(name, "Plan (copy).docx");
        let copied = on_site(&site, &copy).0;
        assert!(
            copied.contains("More") && copied.contains("Mine"),
            "{copied}"
        );
        assert_eq!(title(cx, &win), "Plan (copy)");
        assert_eq!(sync(cx, &win), SyncStatus::Saved);
        assert_eq!(on_site(&site, PLAN).1, 1);

        // In a new window of the file, Reload latest drops the edits of a conflict.
        let other = open_from_panel(cx, PLAN);
        type_in(cx, &other, "Lost ");
        site.change_file(PLAN, &docx("Second web edit"));
        pass(cx, AUTOSAVE_DEBOUNCE);
        wait_for(cx, WAIT, |cx| {
            drive_window(cx, PLAN).is_some_and(|win| {
                matches!(
                    win.hosted.read(cx).host().sync_status(),
                    SyncStatus::NotSaved { .. }
                )
            })
        });
        save_now(cx, &other);
        cx.simulate_prompt_answer("Reload latest");
        wait_for(cx, WAIT, |cx| {
            text_in(cx, &other).starts_with("Second web edit")
        });
        assert_eq!(sync(cx, &other), SyncStatus::Saved);
        assert_eq!(on_site(&site, PLAN).1, 2);
    }

    #[gpui::test]
    fn a_save_whose_answer_is_lost_is_the_windows_own_version_and_no_conflict(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        signed_in_app(cx, &site);
        let win = open_from_panel(cx, PLAN);
        let not_saved = |cx: &TestAppContext| matches!(sync(cx, &win), SyncStatus::NotSaved { .. });

        // The site keeps the save, and the connection closes before the answer comes: the save
        // fails, and the next check finds that the site's new version is the window's own.
        site.hang_up_after_saves(1);
        type_in(cx, &win, "Mine ");
        save_now(cx, &win);
        assert!(not_saved(cx));
        assert_eq!(on_site(&site, PLAN).1, 1);
        pass(cx, DRIVE_CHECK_INTERVAL);
        wait_for(cx, WAIT, |cx| {
            win.hosted.read(cx).host().sync_status() == SyncStatus::Saved
        });
        assert_eq!(
            on_site(&site, PLAN).1,
            1,
            "the same bytes are not saved again"
        );

        // Again, and an edit comes before the check: the site refuses its save on the old
        // version, and the save goes again on the version that the lost save made.
        site.hang_up_after_saves(1);
        type_in(cx, &win, "Again ");
        save_now(cx, &win);
        assert!(not_saved(cx));
        type_in(cx, &win, "Later ");
        save_now(cx, &win);
        assert_eq!(sync(cx, &win), SyncStatus::Saved);
        let (text, seq) = on_site(&site, PLAN);
        assert_eq!(seq, 3);
        assert!(text.contains("Later") && text.contains("Again"), "{text}");
        assert!(!cx.has_pending_prompt());

        // A lost save that someone else's change followed is still a conflict.
        site.hang_up_after_saves(1);
        type_in(cx, &win, "Lost ");
        save_now(cx, &win);
        site.change_file(PLAN, &docx("Web edit"));
        type_in(cx, &win, "Mine again ");
        save_now(cx, &win);
        assert!(not_saved(cx));
        assert_eq!(on_site(&site, PLAN).1, 5);
        pass(cx, DRIVE_CHECK_INTERVAL);
        assert!(not_saved(cx), "the conflict holds");
        assert_eq!(on_site(&site, PLAN).1, 5);
    }

    #[gpui::test]
    fn a_quit_whose_drive_save_cannot_start_asks_and_its_cancel_ends_the_quit(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        signed_in_app(cx, &site);
        let win = open_from_panel(cx, PLAN);
        type_in(cx, &win, "Mine ");

        // The quit comes before the window hears that the session ended, so that no save can
        // start: the quit asks as it does for a file of this computer.
        let entries = cx.read(|cx| cx.global::<DesktopWindows>().entries.clone());
        cx.update(|cx| {
            run_account_action(AccountAction::SignOut, cx);
            cx.global_mut::<DesktopWindows>().quitting = true;
            continue_quit_sequence(entries, cx);
        });
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "the quit asks about the edits");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!cx.read(|cx| cx.global::<DesktopWindows>().quitting));
        assert!(shown_text(cx, &win).contains("Mine"));
    }

    #[gpui::test]
    fn sign_out_ends_every_drive_window_and_keeps_its_unsaved_edits(cx: &mut TestAppContext) {
        let site = MockSite::start();
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        signed_in_app(cx, &site);
        let win = open_from_panel(cx, PLAN);
        type_in(cx, &win, "Mine ");

        cx.update(|cx| run_account_action(AccountAction::SignOut, cx));
        cx.run_until_parked();
        assert_eq!(status(cx), Some(AccountStatus::SignedOut));
        assert_eq!(
            cx.read(|cx| win.hosted.read(cx).host().drive_handle().cloned()),
            None
        );
        assert_eq!(
            sync(cx, &win),
            SyncStatus::Local {
                path: None,
                modified: true
            }
        );
        assert!(shown_text(cx, &win).contains("Mine"));
        let drive = cx.read(|cx| account_state(cx).map(|account| account.drive));
        assert_eq!(drive, Some(Default::default()));

        // No call of the window reaches the site after the sign-out.
        let calls = site.heads().len();
        for _ in 0..4 {
            pass(cx, DRIVE_CHECK_INTERVAL);
        }
        assert_eq!(site.heads().len(), calls);
        assert_eq!(on_site(&site, PLAN).1, 0);
    }

    #[gpui::test]
    fn a_session_that_the_site_ended_stops_the_saves_at_once(cx: &mut TestAppContext) {
        let site = MockSite::start();
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("First line"));
        signed_in_app(cx, &site);
        let win = open_from_panel(cx, PLAN);
        site.end_sessions();
        type_in(cx, &win, "Mine ");
        pass(cx, AUTOSAVE_DEBOUNCE);
        wait_for(cx, WAIT, |cx| {
            matches!(
                account_state(cx).map(|account| account.status),
                Some(AccountStatus::SignedOut)
            )
        });
        cx.run_until_parked();
        assert_eq!(notice(cx), Some(AccountNotice::SessionEnded));
        assert_eq!(
            cx.read(|cx| win.hosted.read(cx).host().drive_handle().cloned()),
            None
        );
        let calls = site.heads().len();
        type_in(cx, &win, "More ");
        for _ in 0..4 {
            pass(cx, AUTOSAVE_DEBOUNCE + DRIVE_CHECK_INTERVAL);
        }
        assert_eq!(site.heads().len(), calls, "no save or check tries again");
    }

    #[gpui::test]
    fn save_to_drive_uploads_a_new_document_after_the_sign_in_that_it_starts(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        cx.update(init_desktop_app);
        let platform = start(
            cx,
            site.origin(),
            &memory_store(),
            CallbackRoute::Scheme,
            (FontDb::new(), 0),
        );
        let win = new_window(cx, &platform, &FontDb::new(), 0);
        type_in(cx, &win, "Local words");

        // Save to Drive while nobody is signed in starts the sign-in, and the upload follows it.
        save_to_drive(cx, &win);
        assert_eq!(status(cx), Some(AccountStatus::SigningIn { busy: false }));
        sign_in_by_paste(cx, &site, &platform);
        wait_for(cx, WAIT, |_| site.names_in(None).len() == 1);
        let (handle, name) = site.names_in(None).pop().expect("the upload");
        assert_eq!(name, format!("{}.docx", title(cx, &win)));
        assert!(on_site(&site, &handle).0.contains("Local words"));
        wait_for(cx, WAIT, |cx| drive_window(cx, &handle).is_some());
        assert_eq!(sync(cx, &win), SyncStatus::Saved);

        // Its edits go to the new Drive file from now on.
        type_in(cx, &win, " and more");
        pass(cx, AUTOSAVE_DEBOUNCE);
        wait_for(cx, WAIT, |_| on_site(&site, &handle).1 == 1);
        assert!(on_site(&site, &handle).0.contains("and more"));

        // A rename in the title bar renames the file on Drive.
        let hosted = win.hosted.clone();
        win.window
            .update(cx, |_, window, cx| {
                hosted.update(cx, |hosted, cx| {
                    hosted.host_mut().rename_on_drive("Renamed", window, cx);
                });
            })
            .expect("rename");
        wait_for(cx, WAIT, |_| {
            site.names_in(None).first().map(|(_, name)| name.as_str()) == Some("Renamed.docx")
        });
        assert_eq!(title(cx, &win), "Renamed");
    }

    #[gpui::test]
    fn the_files_panel_lists_the_drive_folders_and_word_files_down_and_up(cx: &mut TestAppContext) {
        let site = MockSite::start();
        site.add_folder("WorkWorkWorkWorkWork01", "Work", None);
        site.add_file(PLAN, "Plan.docx", DOCX_MIME, &docx("Plan"));
        site.add_file(
            "ScanScanScanScanScan01",
            "Scan.pdf",
            "application/pdf",
            b"%PDF",
        );
        site.add_docx_in(
            "NoteNoteNoteNoteNote01",
            "Note.docx",
            &docx("Note"),
            "WorkWorkWorkWorkWork01",
        );
        signed_in_app(cx, &site);
        let listing = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.read(|cx| account_state(cx).map(|account| account.drive.listing))
                .expect("the account")
        };
        wait_for(cx, WAIT, |cx| {
            account_state(cx).is_some_and(|account| !account.drive.listing.entries.is_empty())
        });
        let top = listing(cx);
        let entries: Vec<(&str, FolderEntryKind)> = top
            .entries
            .iter()
            .map(|entry| (entry.name.as_ref(), entry.kind))
            .collect();
        assert_eq!(
            entries,
            [
                ("Work", FolderEntryKind::Folder),
                ("Plan.docx", FolderEntryKind::Document)
            ]
        );
        assert_eq!(top.crumbs.len(), 1);
        assert_eq!((top.current.as_ref(), top.parent), ("", None));

        cx.update(|cx| {
            run_account_action(
                AccountAction::BrowseDrive("WorkWorkWorkWorkWork01".into()),
                cx,
            );
        });
        wait_for(cx, WAIT, |cx| {
            account_state(cx).is_some_and(|account| !account.drive.loading)
        });
        let work = listing(cx);
        assert_eq!(work.entries.len(), 1);
        assert_eq!(work.entries[0].name.as_ref(), "Note.docx");
        let crumbs: Vec<&str> = work
            .crumbs
            .iter()
            .map(|crumb| crumb.label.as_ref())
            .collect();
        assert_eq!(crumbs, ["F-Office Drive", "Work"]);
        assert_eq!(work.parent.as_deref(), Some(""));

        cx.update(|cx| run_account_action(AccountAction::BrowseDrive("".into()), cx));
        wait_for(cx, WAIT, |cx| {
            account_state(cx).is_some_and(|account| account.drive.listing.entries.len() == 2)
        });
        assert_eq!(listing(cx).crumbs.len(), 1);
    }
}
