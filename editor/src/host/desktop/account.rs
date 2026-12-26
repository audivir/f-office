//! The account of the desktop app: the sign-in through the system browser, the session in the
//! system key store, the profile in the header, Sign out, and the `f-office://` links that the
//! system hands to the app.
//!
//! One account serves every window, as a GPUI [`Global`]. At start it reads the session from the
//! key store and asks the site for the profile. Sign in opens the site's sign-in page with a PKCE
//! challenge; the code comes back through the `f-office://auth/callback` link where the system
//! knows the app as the scheme's handler, through a listener on `127.0.0.1` otherwise, or as a
//! code that the person pastes. A link `f-office://open/<handle>` opens that Drive file in a
//! window, after a sign-in when nobody is signed in. The account also lists the folders of the
//! Drive for the Files panel, and gives the Drive windows the session of the moment. Every call
//! to the site runs off the UI thread, and no token, code or verifier reaches a log.

use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use f_office_fonts::FontDb;
use gpui::{App, Global, SharedString, WeakEntity};

use super::auth::{
    self, AccountUser, AppOrigin, AuthError, LOOPBACK_TTL, LoopbackCallback, Redirect, SIGN_IN_TTL,
    Session, SessionToken, SignInAttempt, SignInCode,
};
use super::config::{DesktopConfigStore, format_modified_time, parse_utc_time};
use super::drive::{self, CloudFile, DriveItem, DriveItemKind};
use super::drive_window::{activate_drive_window, detach_drive_windows, upload_queued};
use super::ipc::{CloudHandle, DeepLink};
use super::keychain::{SessionStore, StoredIn};
use super::platform::DesktopPlatform;
use super::update_controller::notify_desktop_windows;
use super::{DesktopHost, DesktopOs, DesktopWindows, open_cloud_document, sort_folder_entries};
use crate::channel::Channel;
use crate::chrome::{
    AccountAction, AccountNotice, AccountProfile, AccountState, AccountStatus, DriveFolder,
    FolderCrumb, FolderEntry, FolderEntryKind, FolderListing,
};
use crate::host::{HostedView, log_error};
use crate::i18n::{MessageKey, t};

/// What the account needs to open the file of a link in a window.
#[derive(Clone)]
pub struct CloudOpener {
    /// The fonts that lay out the document.
    pub fonts: FontDb,
    /// The number of faces in `fonts`.
    pub face_count: usize,
    /// The desktop configuration of the new window.
    pub config: DesktopConfigStore,
    /// The system that opens the browser.
    pub platform: Arc<dyn DesktopPlatform>,
}

/// Where the browser hands the sign-in code back to this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallbackRoute {
    /// The `f-office://auth/callback` link: the system knows this app as the scheme's handler.
    Scheme,
    /// A listener on `127.0.0.1`, for a build that the system does not know as the handler.
    Loopback,
}

/// The route of the build whose executable is `exe` on `os`: the link for the macOS app bundle,
/// whose `Info.plist` names the scheme, and for the Linux package's binary, whose desktop entry
/// names it; the listener for every other build, such as a build of a checkout.
#[must_use]
pub fn route_for(exe: &Path, os: DesktopOs, channel: Channel) -> CallbackRoute {
    let registered = match os {
        DesktopOs::MacOs => in_app_bundle(exe),
        DesktopOs::Unix => exe == Path::new(channel.meta().linux_desktop_bin),
        DesktopOs::Windows => false,
    };
    if registered {
        CallbackRoute::Scheme
    } else {
        CallbackRoute::Loopback
    }
}

/// Whether `exe` lies in the `Contents/MacOS` folder of an app bundle.
fn in_app_bundle(exe: &Path) -> bool {
    let names: Vec<String> = exe
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    names.windows(4).any(|parts| {
        matches!(parts, [bundle, contents, macos, _]
            if bundle.ends_with(".app") && contents == "Contents" && macos == "MacOS")
    })
}

/// The route of the running build.
fn current_route() -> CallbackRoute {
    std::env::current_exe().map_or(CallbackRoute::Loopback, |exe| {
        route_for(&exe, DesktopOs::current(), Channel::CURRENT)
    })
}

/// How often the app looks for the code that a loopback listener took.
const LOOPBACK_CHECK: Duration = Duration::from_millis(100);

/// Where a loopback listener's thread puts the code that it took, for the app to fetch: the
/// listener's thread never wakes a task of the UI thread.
type CodeSlot = Arc<Mutex<Option<SignInCode>>>;

/// A sign-in that waits for its code.
struct Pending {
    /// The sign-in's number, which a late answer of an earlier sign-in does not match.
    id: u64,
    attempt: Arc<SignInAttempt>,
    /// The listener of a loopback sign-in, which stops when the sign-in ends.
    _loopback: Option<LoopbackCallback>,
    /// Whether F-Office trades a code for a session now.
    busy: bool,
}

/// Where the account is.
enum Phase {
    /// The key store is still being read.
    Loading,
    /// Nobody is signed in.
    SignedOut,
    /// A sign-in waits for its code.
    SigningIn(Pending),
    /// Someone is signed in with `token`.
    SignedIn {
        token: SessionToken,
        profile: AccountProfile,
    },
}

/// The Drive folder that the Files panel shows, as far as the site has listed it.
#[derive(Default)]
struct DriveBrowser {
    /// The folders from the Drive's top folder down to the shown one, by handle and name; empty
    /// for the top folder.
    path: Vec<(CloudHandle, String)>,
    /// The shown folder's items, as the site ordered them.
    items: Vec<DriveItem>,
    /// Whether the app asks the site for the folder now.
    loading: bool,
    /// Whether the site did not list the folder at the last try.
    failed: bool,
    /// The number of the last listing that the app asked for: the answer of an earlier one is
    /// late and dropped.
    asked: u64,
}

/// The writes of the key store, in the order of the account's actions. Each write takes its
/// number on the UI thread, when its action happens, and runs off it; a write that would run
/// after a newer one is dropped, so that the late end of a sign-out never removes the session of
/// the sign-in that followed it.
struct StoreWriter {
    store: Arc<SessionStore>,
    /// The last number given to a write.
    given: AtomicU64,
    /// The number of the newest write that ran.
    newest: Mutex<u64>,
}

impl StoreWriter {
    fn new(store: Arc<SessionStore>) -> Self {
        Self {
            store,
            given: AtomicU64::new(0),
            newest: Mutex::new(0),
        }
    }

    /// The number of a new write, one higher than the last.
    fn next(&self) -> u64 {
        self.given.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Runs the write numbered `order` on the store, unless a newer write ran first; `None` when
    /// it is dropped.
    fn write<T>(&self, order: u64, write: impl FnOnce(&SessionStore) -> T) -> Option<T> {
        let mut newest = self.newest.lock().unwrap_or_else(PoisonError::into_inner);
        if order <= *newest {
            return None;
        }
        *newest = order;
        Some(write(&self.store))
    }
}

/// The account of the desktop app.
pub struct DesktopAccountGlobal {
    origin: AppOrigin,
    store: Arc<StoreWriter>,
    opener: CloudOpener,
    route: CallbackRoute,
    phase: Phase,
    /// The Drive files whose links came while nobody was signed in, which open after the
    /// sign-in.
    queued: Vec<CloudHandle>,
    /// The windows whose File > Save to Drive came while nobody was signed in, which save to
    /// Drive after the sign-in.
    queued_uploads: Vec<WeakEntity<HostedView<DesktopHost>>>,
    /// The Drive folder of the Files panel.
    drive: DriveBrowser,
    notice: Option<(u64, AccountNotice)>,
    /// The last number given to a sign-in or a notice.
    serial: u64,
}

impl Global for DesktopAccountGlobal {}

impl DesktopAccountGlobal {
    fn next_serial(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn notice(&mut self, notice: AccountNotice) {
        let serial = self.next_serial();
        self.notice = Some((serial, notice));
    }

    fn token(&self) -> Option<SessionToken> {
        match &self.phase {
            Phase::SignedIn { token, .. } => Some(token.clone()),
            _ => None,
        }
    }

    /// Ends the session here: nobody is signed in, the queued links and saves are dropped, and
    /// the Files panel forgets the Drive.
    fn sign_out_here(&mut self) {
        self.phase = Phase::SignedOut;
        self.queued.clear();
        self.queued_uploads.clear();
        self.drive = DriveBrowser::default();
    }
}

/// The account of the app, to change it.
fn account_mut(cx: &mut App) -> Option<&mut DesktopAccountGlobal> {
    if cx.has_global::<DesktopAccountGlobal>() {
        Some(cx.global_mut::<DesktopAccountGlobal>())
    } else {
        None
    }
}

/// The name of the signed-in person, as the site has it: none while nobody is signed in or the
/// site has no name of them.
pub(super) fn person_name(cx: &App) -> Option<String> {
    match &cx.try_global::<DesktopAccountGlobal>()?.phase {
        Phase::SignedIn { profile, .. } => profile.display_name.as_ref().map(ToString::to_string),
        _ => None,
    }
}

/// The account for the header's account control: `None` while the key store is still being
/// read, and on an app without the account.
#[must_use]
pub fn account_state(cx: &App) -> Option<AccountState> {
    let global = cx.try_global::<DesktopAccountGlobal>()?;
    let status = match &global.phase {
        Phase::Loading => return None,
        Phase::SignedOut => AccountStatus::SignedOut,
        Phase::SigningIn(pending) => AccountStatus::SigningIn { busy: pending.busy },
        Phase::SignedIn { profile, .. } => AccountStatus::SignedIn(profile.clone()),
    };
    Some(AccountState {
        status,
        notice: global.notice,
        drive: if matches!(global.phase, Phase::SignedIn { .. }) {
            drive_folder(&global.drive, cx)
        } else {
            DriveFolder::default()
        },
    })
}

/// The Drive folder of `browser` as the Files panel shows it: its Word files and folders, with
/// the breadcrumbs from the Drive's top folder, whose locator is empty.
fn drive_folder(browser: &DriveBrowser, cx: &App) -> DriveFolder {
    let locator = |handle: &CloudHandle| SharedString::from(handle.as_str().to_owned());
    let top = FolderCrumb {
        label: t(cx, MessageKey::EditorDocumentsDriveTab),
        path: SharedString::default(),
    };
    let crumbs = std::iter::once(top)
        .chain(browser.path.iter().map(|(handle, name)| FolderCrumb {
            label: SharedString::from(name.clone()),
            path: locator(handle),
        }))
        .collect();
    let current = browser
        .path
        .last()
        .map(|(handle, _)| locator(handle))
        .unwrap_or_default();
    let parent = match browser.path.len() {
        0 => None,
        depth => Some(
            depth
                .checked_sub(2)
                .and_then(|at| browser.path.get(at))
                .map(|(handle, _)| locator(handle))
                .unwrap_or_default(),
        ),
    };
    let now = SystemTime::now();
    let mut entries: Vec<FolderEntry> = browser
        .items
        .iter()
        .filter_map(|item| {
            let kind = match item.kind {
                DriveItemKind::Folder => FolderEntryKind::Folder,
                DriveItemKind::WordFile => FolderEntryKind::Document,
                DriveItemKind::OtherFile => return None,
            };
            let modified = item
                .updated_at
                .as_deref()
                .filter(|_| kind == FolderEntryKind::Document)
                .and_then(parse_utc_time)
                .map(|time| format_modified_time(time, now))
                .unwrap_or_default();
            Some(FolderEntry {
                path: locator(&item.handle),
                name: SharedString::from(item.name.clone()),
                kind,
                modified_label: SharedString::from(modified),
                is_current: false,
            })
        })
        .collect();
    sort_folder_entries(&mut entries);
    DriveFolder {
        listing: FolderListing {
            current,
            parent,
            crumbs,
            entries,
            error: browser
                .failed
                .then(|| t(cx, MessageKey::EditorDocumentsDriveFailed)),
        },
        loading: browser.loading,
    }
}

/// The site and the session of the moment, for a call of a Drive window; none while nobody is
/// signed in.
pub(super) fn drive_session(cx: &App) -> Option<(AppOrigin, SessionToken)> {
    let global = cx.try_global::<DesktopAccountGlobal>()?;
    Some((global.origin.clone(), global.token()?))
}

/// Hears that the site refused the session `token`: when it is still the session of the moment,
/// nobody is signed in any more.
pub(super) fn end_session_of(token: &SessionToken, cx: &mut App) {
    let current = cx
        .try_global::<DesktopAccountGlobal>()
        .and_then(DesktopAccountGlobal::token);
    if current.as_ref() == Some(token) {
        session_ended(cx);
        notify_desktop_windows(cx);
    }
}

/// Shows `notice` in the windows.
pub(super) fn show_notice(notice: AccountNotice, cx: &mut App) {
    if let Some(global) = account_mut(cx) {
        global.notice(notice);
    }
    notify_desktop_windows(cx);
}

/// Keeps the window of `hosted` to save to Drive after the sign-in that it starts.
pub(super) fn queue_upload(hosted: WeakEntity<HostedView<DesktopHost>>, cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        log_error("Save to Drive needs the desktop sign-in, which is off");
        return;
    };
    if !global
        .queued_uploads
        .iter()
        .any(|queued| queued.entity_id() == hosted.entity_id())
    {
        global.queued_uploads.push(hosted);
    }
    if matches!(global.phase, Phase::SignedOut) {
        begin_sign_in(cx);
    }
    notify_desktop_windows(cx);
}

/// Shows the Drive folder `target` in the Files panel: an empty target is the top folder, a
/// breadcrumb's folder goes back up, and a folder of the shown one goes down into it.
fn browse_drive(target: &str, cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    let browser = &mut global.drive;
    if target.is_empty() {
        browser.path.clear();
    } else if let Some(at) = browser
        .path
        .iter()
        .position(|(handle, _)| handle.as_str() == target)
    {
        browser.path.truncate(at + 1);
    } else if let Some(folder) = browser
        .items
        .iter()
        .find(|item| item.kind == DriveItemKind::Folder && item.handle.as_str() == target)
    {
        let step = (folder.handle.clone(), folder.name.clone());
        browser.path.push(step);
    } else {
        return;
    }
    browser.items.clear();
    list_drive(cx);
}

/// Asks the site for the items of the Drive folder that the Files panel shows, off the UI thread.
fn list_drive(cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    let Some(token) = global.token() else {
        return;
    };
    let browser = &mut global.drive;
    browser.asked += 1;
    browser.loading = true;
    browser.failed = false;
    let asked = browser.asked;
    let folder = browser.path.last().map(|(handle, _)| handle.clone());
    let origin = global.origin.clone();
    let session = token.clone();
    let task = cx
        .background_executor()
        .spawn(async move { drive::list_folder(&origin, &session, folder.as_ref()) });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| listed(asked, &token, result, cx));
    })
    .detach();
}

/// Takes the site's answer to the listing `asked`, unless a newer listing or another session
/// came since.
fn listed(
    asked: u64,
    token: &SessionToken,
    result: Result<Vec<DriveItem>, AuthError>,
    cx: &mut App,
) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    if global.drive.asked != asked || global.token().as_ref() != Some(token) {
        return;
    }
    global.drive.loading = false;
    match result {
        Ok(items) => global.drive.items = items,
        Err(AuthError::SessionEnded) => session_ended(cx),
        Err(error) => {
            log_error(&format!("cannot list the Drive folder: {error}"));
            global.drive.failed = true;
        }
    }
    notify_desktop_windows(cx);
}

/// Sets up the account of the app: the site from `F_OFFICE_APP_ORIGIN` or f-office.org, the
/// system key store of the channel, and the route of this build. An origin that the variable
/// names wrongly turns the account off, so that no sign-in reaches a site that nobody chose.
pub fn init_account(opener: CloudOpener, cx: &mut App) {
    if cx.has_global::<DesktopAccountGlobal>() {
        return;
    }
    let origin = match AppOrigin::from_env(|name| std::env::var(name).ok()) {
        Ok(origin) => origin,
        Err(error) => {
            log_error(&format!("desktop sign-in is off: {error}"));
            return;
        }
    };
    let store = Arc::new(SessionStore::system(Channel::CURRENT));
    start_account(origin, store, current_route(), opener, cx);
}

/// Sets up the account with the site `origin`, the key store `store` and the route `route`, and
/// reads the session from the store off the UI thread.
pub fn start_account(
    origin: AppOrigin,
    store: Arc<SessionStore>,
    route: CallbackRoute,
    opener: CloudOpener,
    cx: &mut App,
) {
    cx.set_global(DesktopAccountGlobal {
        origin,
        store: Arc::new(StoreWriter::new(Arc::clone(&store))),
        opener,
        route,
        phase: Phase::Loading,
        queued: Vec::new(),
        queued_uploads: Vec::new(),
        drive: DriveBrowser::default(),
        notice: None,
        serial: 0,
    });
    let load = cx.background_executor().spawn(async move { store.load() });
    cx.spawn(async move |cx| {
        let token = load.await;
        cx.update(|cx| loaded(token, cx));
    })
    .detach();
}

/// Takes the session that the key store held, and asks the site whose it is.
fn loaded(token: Option<SessionToken>, cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    if !matches!(global.phase, Phase::Loading) {
        return;
    }
    match token {
        Some(token) => {
            global.phase = Phase::SignedIn {
                token: token.clone(),
                profile: AccountProfile::default(),
            };
            refresh_profile(token, cx);
            open_queued(cx);
            list_drive(cx);
        }
        None => {
            global.phase = Phase::SignedOut;
            if !global.queued.is_empty() {
                begin_sign_in(cx);
            }
        }
    }
    notify_desktop_windows(cx);
}

/// Asks the site for the profile of `token`: a session that the site ended signs out here, and
/// a site out of reach keeps the session.
fn refresh_profile(token: SessionToken, cx: &mut App) {
    let Some(global) = cx.try_global::<DesktopAccountGlobal>() else {
        return;
    };
    let origin = global.origin.clone();
    let asked = token.clone();
    let task = cx
        .background_executor()
        .spawn(async move { auth::fetch_profile(&origin, &asked) });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let Some(global) = account_mut(cx) else {
                return;
            };
            if global.token().as_ref() != Some(&token) {
                return;
            }
            match result {
                Ok(user) => {
                    global.phase = Phase::SignedIn {
                        token,
                        profile: profile_of(&user),
                    };
                }
                Err(AuthError::SessionEnded) => {
                    session_ended(cx);
                }
                Err(error) => log_error(&format!("cannot read the account: {error}")),
            }
            notify_desktop_windows(cx);
        });
    })
    .detach();
}

/// The profile that the header shows of `user`.
fn profile_of(user: &AccountUser) -> AccountProfile {
    AccountProfile {
        display_name: user.display_name.clone().map(SharedString::from),
        email: user.email.clone().map(SharedString::from),
    }
}

/// The site ended the session: signs out here, ends the Drive windows, wipes the key store and
/// says so.
fn session_ended(cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    global.sign_out_here();
    global.notice(AccountNotice::SessionEnded);
    detach_drive_windows(cx);
    wipe_store(cx);
}

/// Removes the session from the key store, off the UI thread.
fn wipe_store(cx: &mut App) {
    let Some(global) = cx.try_global::<DesktopAccountGlobal>() else {
        return;
    };
    let store = Arc::clone(&global.store);
    let order = store.next();
    cx.background_executor()
        .spawn(async move { forget_session(&store, order) })
        .detach();
}

/// Removes the session from the key store as its write `order`.
fn forget_session(store: &StoreWriter, order: u64) {
    if let Some(Err(error)) = store.write(order, SessionStore::clear) {
        log_error(&format!(
            "cannot remove the sign-in from this computer: {error}"
        ));
    }
}

/// Carries out an action of the header's account control.
pub fn run_account_action(action: AccountAction, cx: &mut App) {
    match action {
        AccountAction::SignIn => begin_sign_in(cx),
        AccountAction::CancelSignIn => cancel_sign_in(cx),
        AccountAction::SubmitCode(text) => submit_code(&text, cx),
        AccountAction::SignOut => sign_out(cx),
        AccountAction::BrowseDrive(target) => browse_drive(&target, cx),
        AccountAction::RefreshDrive => list_drive(cx),
        AccountAction::OpenDriveFile(handle) => match CloudHandle::parse(&handle) {
            Some(handle) => open_link(handle, cx),
            None => log_error("the Files panel named a Drive file of another form"),
        },
    }
    notify_desktop_windows(cx);
}

/// Opens the site's sign-in page in the browser for a new sign-in, with the route of this build;
/// a listener that cannot start leaves the code to be pasted.
fn begin_sign_in(cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    if matches!(global.phase, Phase::Loading | Phase::SignedIn { .. }) {
        return;
    }
    let now = Instant::now();
    let redirect = match global.route {
        CallbackRoute::Scheme => Redirect::Scheme,
        CallbackRoute::Loopback => Redirect::Manual,
    };
    let attempt = match SignInAttempt::start(redirect, now) {
        Ok(attempt) => attempt,
        Err(error) => {
            log_error(&format!("cannot start the sign-in: {error}"));
            global.notice(AccountNotice::SignInFailed);
            return;
        }
    };
    let id = global.next_serial();
    let mut loopback = None;
    let slot = CodeSlot::default();
    let attempt = if global.route == CallbackRoute::Loopback {
        let taken = Arc::clone(&slot);
        match LoopbackCallback::start(attempt.state().clone(), LOOPBACK_TTL, move |code| {
            if let Ok(mut taken) = taken.lock() {
                *taken = Some(code);
            }
        }) {
            Ok(listener) => {
                let port = listener.port();
                loopback = Some(listener);
                attempt.with_redirect(Redirect::Loopback(port))
            }
            Err(error) => {
                log_error(&format!("cannot listen for the sign-in: {error}"));
                attempt
            }
        }
    } else {
        attempt
    };
    let url = attempt.authorize_url(&global.origin, &auth::device_label());
    let listens = loopback.is_some();
    global.phase = Phase::SigningIn(Pending {
        id,
        attempt: Arc::new(attempt),
        _loopback: loopback,
        busy: false,
    });
    let platform = Arc::clone(&global.opener.platform);
    platform.open_url(&url, cx);
    if listens {
        fetch_loopback_code(id, slot, cx);
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SIGN_IN_TTL).await;
        cx.update(|cx| expire(id, cx));
    })
    .detach();
}

/// Looks every [`LOOPBACK_CHECK`] for the code that the listener of the sign-in `id` took, and
/// trades it once it is there, while the sign-in waits.
fn fetch_loopback_code(id: u64, slot: CodeSlot, cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOPBACK_CHECK).await;
            let code = slot.lock().ok().and_then(|mut taken| taken.take());
            let waits = cx.update(|cx| {
                if let Some(code) = &code {
                    exchange(id, code, cx);
                }
                account_mut(cx).is_some_and(
                    |global| matches!(&global.phase, Phase::SigningIn(pending) if pending.id == id),
                )
            });
            if code.is_some() || !waits {
                break;
            }
        }
    })
    .detach();
}

/// Ends the sign-in `id` when it still waits after [`SIGN_IN_TTL`].
fn expire(id: u64, cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    if matches!(&global.phase, Phase::SigningIn(pending) if pending.id == id && !pending.busy) {
        global.sign_out_here();
        global.notice(AccountNotice::SignInExpired);
        notify_desktop_windows(cx);
    }
}

/// Ends the open sign-in and drops the links that waited for it.
fn cancel_sign_in(cx: &mut App) {
    if let Some(global) = account_mut(cx)
        && matches!(global.phase, Phase::SigningIn(_))
    {
        global.sign_out_here();
    }
}

/// Signs in with a code that the person pasted; a text without the form of a code says so and
/// keeps the sign-in open.
fn submit_code(text: &str, cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    let Phase::SigningIn(pending) = &global.phase else {
        return;
    };
    let id = pending.id;
    match SignInCode::parse(text.trim()) {
        Some(code) => exchange(id, &code, cx),
        None => global.notice(AccountNotice::CodeRejected),
    }
}

/// Takes the `f-office://auth/callback` link of the sign-in: its state must be the open
/// sign-in's, within [`SIGN_IN_TTL`]. A link with another state, or with no sign-in open, does
/// nothing, so that no page can end or steer a sign-in.
fn take_callback(code: &str, state: &str, cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    let Phase::SigningIn(pending) = &global.phase else {
        log_error("a sign-in link came with no sign-in open");
        return;
    };
    let id = pending.id;
    if pending.attempt.is_expired(Instant::now()) {
        global.sign_out_here();
        global.notice(AccountNotice::SignInExpired);
        return;
    }
    if pending
        .attempt
        .accept_callback(state, Instant::now())
        .is_err()
    {
        log_error("a sign-in link came with the state of another sign-in");
        return;
    }
    match SignInCode::parse(code) {
        Some(code) => exchange(id, &code, cx),
        None => {
            global.sign_out_here();
            global.notice(AccountNotice::CodeRejected);
        }
    }
}

/// Trades `code` for a session of the sign-in `id`, off the UI thread.
fn exchange(id: u64, code: &SignInCode, cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    let Phase::SigningIn(pending) = &mut global.phase else {
        return;
    };
    if pending.id != id || pending.busy {
        return;
    }
    pending.busy = true;
    let attempt = Arc::clone(&pending.attempt);
    let origin = global.origin.clone();
    let code = code.clone();
    let task = cx
        .background_executor()
        .spawn(async move { auth::exchange_code(&origin, &code, &attempt, &auth::device_label()) });
    notify_desktop_windows(cx);
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| exchanged(id, result, cx));
    })
    .detach();
}

/// Ends the sign-in `id` with the site's answer to its code.
fn exchanged(id: u64, result: Result<Session, AuthError>, cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    if !matches!(&global.phase, Phase::SigningIn(pending) if pending.id == id) {
        return;
    }
    match result {
        Ok(session) => {
            global.phase = Phase::SignedIn {
                token: session.token.clone(),
                profile: profile_of(&session.user),
            };
            keep_session(session.token, cx);
            open_queued(cx);
            list_drive(cx);
            raise_app(cx);
        }
        Err(AuthError::Network(detail)) => {
            log_error(&format!("cannot reach the site to sign in: {detail}"));
            if let Phase::SigningIn(pending) = &mut global.phase {
                pending.busy = false;
            }
            global.notice(AccountNotice::Offline);
        }
        Err(AuthError::CodeRejected) => {
            global.sign_out_here();
            global.notice(AccountNotice::CodeRejected);
        }
        Err(error) => {
            log_error(&format!("cannot sign in: {error}"));
            global.sign_out_here();
            global.notice(AccountNotice::SignInFailed);
        }
    }
    notify_desktop_windows(cx);
}

/// Keeps the session in the key store off the UI thread; says so when neither the key store
/// nor the private file could keep it.
fn keep_session(token: SessionToken, cx: &mut App) {
    let Some(global) = cx.try_global::<DesktopAccountGlobal>() else {
        return;
    };
    let store = Arc::clone(&global.store);
    let order = store.next();
    let task = cx
        .background_executor()
        .spawn(async move { store.write(order, |store| store.save(&token)) });
    cx.spawn(async move |cx| {
        let saved = task.await;
        cx.update(|cx| match saved {
            // `None`: a newer write, such as the sign-out that followed, ran first.
            None | Some(Ok(StoredIn::Keyring | StoredIn::File)) => {}
            Some(Err(error)) => {
                log_error(&format!(
                    "cannot keep the sign-in on this computer: {error}"
                ));
                if let Some(global) = account_mut(cx) {
                    global.notice(AccountNotice::NotKept);
                }
                notify_desktop_windows(cx);
            }
        });
    })
    .detach();
}

/// Signs out: nobody is signed in here at once and the Drive windows end. Off the UI thread, the
/// key store forgets the session first, and the site ends it after.
fn sign_out(cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    let token = global.token();
    global.sign_out_here();
    let origin = global.origin.clone();
    let store = Arc::clone(&global.store);
    let order = store.next();
    detach_drive_windows(cx);
    cx.background_executor()
        .spawn(async move {
            forget_session(&store, order);
            if let Some(token) = token
                && let Err(error) = auth::revoke_session(&origin, &token)
            {
                log_error(&format!("cannot end the session on the site: {error}"));
            }
        })
        .detach();
}

/// Carries out the `f-office://` links that the system handed to the app, and brings the app
/// to the front.
pub fn handle_deep_links(links: Vec<DeepLink>, cx: &mut App) {
    if !cx.has_global::<DesktopAccountGlobal>() {
        log_error("an f-office link came, but desktop sign-in is off");
        return;
    }
    for link in links {
        match link {
            DeepLink::AuthCallback { code, state } => take_callback(&code, &state, cx),
            DeepLink::OpenCloudFile(handle) => open_link(handle, cx),
        }
    }
    raise_app(cx);
    notify_desktop_windows(cx);
}

/// Opens the Drive file of a link in a Drive window, or brings the window that shows it to the
/// front, or keeps the link for after the sign-in that it starts.
fn open_link(handle: CloudHandle, cx: &mut App) {
    if activate_drive_window(&handle, cx) {
        return;
    }
    let Some(global) = account_mut(cx) else {
        return;
    };
    if let Some(token) = global.token() {
        fetch(handle, token, cx);
        return;
    }
    if !global.queued.contains(&handle) {
        global.queued.push(handle);
    }
    if matches!(global.phase, Phase::SignedOut) {
        begin_sign_in(cx);
    }
}

/// Opens the files whose links waited for the sign-in, and saves to Drive the windows whose
/// Save to Drive waited for it.
fn open_queued(cx: &mut App) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    let Some(token) = global.token() else {
        return;
    };
    let uploads = std::mem::take(&mut global.queued_uploads);
    for handle in std::mem::take(&mut global.queued) {
        fetch(handle, token.clone(), cx);
    }
    for hosted in uploads {
        upload_queued(&hosted, cx);
    }
}

/// Downloads the Drive file `handle` off the UI thread and opens it in a window.
fn fetch(handle: CloudHandle, token: SessionToken, cx: &mut App) {
    let Some(global) = cx.try_global::<DesktopAccountGlobal>() else {
        return;
    };
    let origin = global.origin.clone();
    let asked = token.clone();
    let wanted = handle.clone();
    let task = cx
        .background_executor()
        .spawn(async move { drive::fetch_cloud_file(&origin, &asked, &wanted) });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| fetched(handle, &token, result, cx));
    })
    .detach();
}

/// Opens the downloaded file, or says why it did not come; a session that the site ended keeps
/// the link for after a new sign-in.
fn fetched(
    handle: CloudHandle,
    token: &SessionToken,
    result: Result<CloudFile, AuthError>,
    cx: &mut App,
) {
    let Some(global) = account_mut(cx) else {
        return;
    };
    let notice = match result {
        Ok(file) => {
            let opener = global.opener.clone();
            if !activate_drive_window(&handle, cx) {
                open_cloud_document(
                    &opener.fonts,
                    opener.face_count,
                    &file,
                    opener.config,
                    opener.platform,
                    cx,
                );
            }
            None
        }
        Err(AuthError::SessionEnded) => {
            if global.token().as_ref() == Some(token) {
                session_ended(cx);
                if let Some(global) = account_mut(cx) {
                    global.queued.push(handle);
                }
                begin_sign_in(cx);
            }
            None
        }
        Err(AuthError::NotWordFile) => Some(AccountNotice::NotWordFile),
        Err(AuthError::Network(detail)) => {
            log_error(&format!("cannot reach the site for a file: {detail}"));
            Some(AccountNotice::Offline)
        }
        Err(error) => {
            log_error(&format!("cannot open the file of a link: {error}"));
            Some(AccountNotice::FileUnavailable)
        }
    };
    if let Some(notice) = notice
        && let Some(global) = account_mut(cx)
    {
        global.notice(notice);
    }
    notify_desktop_windows(cx);
}

/// Brings the app and its active window, else its newest window, to the front.
fn raise_app(cx: &mut App) {
    cx.activate(true);
    let windows: Vec<gpui::AnyWindowHandle> = cx
        .try_global::<DesktopWindows>()
        .map(|windows| windows.entries.iter().map(|entry| entry.window).collect())
        .unwrap_or_default();
    let active = windows.iter().copied().find(|window| {
        window
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false)
    });
    if let Some(window) = active.or_else(|| windows.last().copied()) {
        let _ = window.update(cx, |_, window, _| window.activate_window());
    }
}

#[cfg(test)]
#[cfg(unix)]
mod site_e2e;

#[cfg(test)]
pub(super) mod tests {
    use std::collections::HashMap;
    use std::io::{Read as _, Write as _};
    use std::net::TcpStream;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use f_office_fonts::FontDb;
    use gpui::{App, TestAppContext};

    use super::{
        CallbackRoute, CloudOpener, SessionToken, StoreWriter, account_state, handle_deep_links,
        route_for, run_account_action, start_account,
    };
    use crate::channel::Channel;
    use crate::chrome::{AccountAction, AccountNotice, AccountStatus};
    use crate::host::desktop::DesktopOs;
    use crate::host::desktop::auth;
    use crate::host::desktop::auth::AppOrigin;
    use crate::host::desktop::auth::mock_site::{MockSite, USER_NAME};
    use crate::host::desktop::config::DesktopConfigStore;
    use crate::host::desktop::ipc::{CloudHandle, DeepLink};
    use crate::host::desktop::keychain::{MemoryKeyring, SessionStore};
    use crate::host::desktop::platform::TempDesktopPlatform;

    /// The account's status.
    pub(in crate::host::desktop) fn status(cx: &TestAppContext) -> Option<AccountStatus> {
        cx.read(|cx| account_state(cx).map(|account| account.status))
    }

    /// The account's last notice.
    pub(in crate::host::desktop) fn notice(cx: &TestAppContext) -> Option<AccountNotice> {
        cx.read(|cx| {
            account_state(cx)
                .and_then(|account| account.notice)
                .map(|(_, n)| n)
        })
    }

    /// Runs the app until `done` holds, while the threads of the listener and the site answer,
    /// for at most `limit` of real time.
    pub(in crate::host::desktop) fn wait_for(
        cx: &mut TestAppContext,
        limit: Duration,
        done: impl Fn(&App) -> bool,
    ) {
        let deadline = Instant::now() + limit;
        loop {
            cx.run_until_parked();
            if cx.read(|cx| done(cx)) {
                return;
            }
            assert!(Instant::now() < deadline, "the account did not get there");
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(super::LOOPBACK_CHECK);
        }
    }

    /// Runs the app until `done` holds, for at most 5 seconds.
    fn wait_until(cx: &mut TestAppContext, done: impl Fn(&App) -> bool) {
        wait_for(cx, Duration::from_secs(5), done);
    }

    pub(in crate::host::desktop) fn signed_in(cx: &App) -> bool {
        matches!(
            account_state(cx).map(|account| account.status),
            Some(AccountStatus::SignedIn(_))
        )
    }

    /// The account of a test app on the site of `origin`, with the key store `store`, the fonts
    /// `fonts` for the documents that it opens and a browser that only records.
    pub(in crate::host::desktop) fn start(
        cx: &mut TestAppContext,
        origin: AppOrigin,
        store: &Arc<SessionStore>,
        route: CallbackRoute,
        fonts: (FontDb, usize),
    ) -> Arc<TempDesktopPlatform> {
        let root = std::env::temp_dir().join(format!(
            "f-office-account-{}-{:?}",
            std::process::id(),
            Instant::now()
        ));
        let platform = Arc::new(TempDesktopPlatform::new(root));
        let (fonts, face_count) = fonts;
        let opener = CloudOpener {
            fonts,
            face_count,
            config: DesktopConfigStore::ephemeral(),
            platform: Arc::clone(&platform)
                as Arc<dyn crate::host::desktop::platform::DesktopPlatform>,
        };
        let store = Arc::clone(store);
        cx.update(|cx| start_account(origin, store, route, opener, cx));
        cx.run_until_parked();
        platform
    }

    /// The query of the sign-in page that the browser opened last, decoded.
    fn sign_in_page(platform: &TempDesktopPlatform) -> HashMap<String, String> {
        let url = platform
            .snapshot()
            .opened_urls
            .last()
            .cloned()
            .expect("the browser opened the sign-in page");
        let (_, query) = url.split_once('?').expect("query");
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(name, value)| {
                let value = value
                    .replace("%3A", ":")
                    .replace("%2F", "/")
                    .replace("%20", " ")
                    .replace("%28", "(")
                    .replace("%29", ")");
                (name.to_owned(), value)
            })
            .collect()
    }

    /// No fonts, for the tests that open no document.
    fn no_fonts() -> (FontDb, usize) {
        (FontDb::default(), 0)
    }

    /// Signs in to `site` with a code that the person pastes from the site's page.
    pub(in crate::host::desktop) fn sign_in_by_paste(
        cx: &mut TestAppContext,
        site: &MockSite,
        platform: &TempDesktopPlatform,
    ) {
        cx.update(|cx| run_account_action(AccountAction::SignIn, cx));
        let page = sign_in_page(platform);
        let code = site.issue_code(&page["code_challenge"], &page["redirect_uri"]);
        cx.update(|cx| run_account_action(AccountAction::SubmitCode(code), cx));
        wait_until(cx, signed_in);
    }

    /// A key store in memory.
    pub(in crate::host::desktop) fn memory_store() -> Arc<SessionStore> {
        Arc::new(SessionStore::new(
            Some(Box::new(MemoryKeyring::new(true))),
            None,
        ))
    }

    #[gpui::test]
    fn a_loopback_sign_in_keeps_the_session_and_sign_out_ends_it(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let store = memory_store();
        let platform = start(
            cx,
            site.origin(),
            &store,
            CallbackRoute::Loopback,
            no_fonts(),
        );
        assert_eq!(status(cx), Some(AccountStatus::SignedOut));

        cx.update(|cx| run_account_action(AccountAction::SignIn, cx));
        assert_eq!(status(cx), Some(AccountStatus::SigningIn { busy: false }));
        let page = sign_in_page(&platform);
        assert!(
            platform.snapshot().opened_urls[0].starts_with(&site.origin().url("/auth/desktop?"))
        );
        assert_eq!(page["code_challenge_method"], "S256");
        assert_eq!(page["device_label"], auth::device_label());
        let redirect = page["redirect_uri"].clone();
        let port: u16 = redirect
            .strip_prefix("http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix("/callback"))
            .and_then(|port| port.parse().ok())
            .expect("a loopback redirect");

        // The site issues the code, and the browser follows the redirect to the listener.
        let code = site.issue_code(&page["code_challenge"], &redirect);
        let mut browser = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        write!(
            browser,
            "GET /callback?code={code}&state={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            page["state"]
        )
        .expect("send");
        let mut answer = String::new();
        let _ = browser.read_to_string(&mut answer);
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        wait_until(cx, signed_in);
        let name = status(cx).and_then(|status| match status {
            AccountStatus::SignedIn(profile) => profile.display_name,
            _ => None,
        });
        assert_eq!(name.as_deref(), Some(USER_NAME));
        assert_eq!(site.sessions(), 1);
        assert!(store.load().is_some(), "the session is kept");

        cx.update(|cx| run_account_action(AccountAction::SignOut, cx));
        assert_eq!(status(cx), Some(AccountStatus::SignedOut));
        cx.run_until_parked();
        assert_eq!(store.load(), None);
        assert_eq!(site.sessions(), 0);
    }

    #[gpui::test]
    fn sign_out_clears_the_key_store_before_it_ends_the_session_on_the_site(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let store = memory_store();
        let platform = start(cx, site.origin(), &store, CallbackRoute::Scheme, no_fonts());
        sign_in_by_paste(cx, &site, &platform);
        wait_until(cx, |_| store.load().is_some());

        // What the key store held when the site got the sign-out.
        let held = Arc::new(Mutex::new(None));
        site.on_logout({
            let (store, held) = (Arc::clone(&store), Arc::clone(&held));
            move || *held.lock().expect("lock") = Some(store.load())
        });
        cx.update(|cx| run_account_action(AccountAction::SignOut, cx));
        cx.run_until_parked();
        assert_eq!(*held.lock().expect("lock"), Some(None));
        assert_eq!(site.sessions(), 0);
    }

    #[test]
    fn a_write_of_the_key_store_that_runs_late_never_undoes_a_newer_one() {
        let store = memory_store();
        let writer = StoreWriter::new(Arc::clone(&store));
        let token = SessionToken::parse(&format!("fo_sess_{:0>43}", 7)).expect("token");

        // A sign-out takes its number, then a new sign-in, whose write runs first.
        let sign_out = writer.next();
        let sign_in = writer.next();
        let saved = writer.write(sign_in, |store| store.save(&token));
        assert!(matches!(saved, Some(Ok(_))));
        assert!(writer.write(sign_out, SessionStore::clear).is_none());
        assert_eq!(store.load(), Some(token));

        // A write that comes after the newest runs.
        let later = writer.next();
        assert!(matches!(
            writer.write(later, SessionStore::clear),
            Some(Ok(()))
        ));
        assert_eq!(store.load(), None);
    }

    #[gpui::test]
    fn a_link_waits_for_the_sign_in_that_only_its_own_callback_ends(cx: &mut TestAppContext) {
        let site = MockSite::start();
        let store = memory_store();
        let platform = start(cx, site.origin(), &store, CallbackRoute::Scheme, no_fonts());
        let gone = CloudHandle::parse("GoneGoneGoneGoneGone01").expect("handle");

        // A link to a Drive file while nobody is signed in starts the sign-in.
        cx.update(|cx| handle_deep_links(vec![DeepLink::OpenCloudFile(gone.clone())], cx));
        assert_eq!(status(cx), Some(AccountStatus::SigningIn { busy: false }));
        let page = sign_in_page(&platform);
        assert_eq!(page["redirect_uri"], auth::SCHEME_REDIRECT_URI);

        // A callback with another state, and a pasted text that is no code, end nothing.
        let code = site.issue_code(&page["code_challenge"], &page["redirect_uri"]);
        cx.update(|cx| {
            handle_deep_links(
                vec![DeepLink::AuthCallback {
                    code: code.clone(),
                    state: "W".repeat(43),
                }],
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(status(cx), Some(AccountStatus::SigningIn { busy: false }));
        assert_eq!(site.sessions(), 0);
        cx.update(|cx| run_account_action(AccountAction::SubmitCode("not a code".into()), cx));
        assert_eq!(notice(cx), Some(AccountNotice::CodeRejected));
        assert_eq!(status(cx), Some(AccountStatus::SigningIn { busy: false }));

        // The sign-in's own callback signs in, and the waiting link's file, which is gone, says so.
        cx.update(|cx| {
            handle_deep_links(
                vec![DeepLink::AuthCallback {
                    code: code.clone(),
                    state: page["state"].clone(),
                }],
                cx,
            );
        });
        wait_until(cx, signed_in);
        cx.run_until_parked();
        assert_eq!(notice(cx), Some(AccountNotice::FileUnavailable));
        assert_eq!(site.sessions(), 1);
        assert_eq!(platform.snapshot().opened_urls.len(), 1);

        // The same callback again finds no sign-in open and changes nothing.
        cx.update(|cx| {
            handle_deep_links(
                vec![DeepLink::AuthCallback {
                    code,
                    state: page["state"].clone(),
                }],
                cx,
            );
        });
        cx.run_until_parked();
        assert!(cx.read(signed_in));
        assert_eq!(site.sessions(), 1);
    }

    #[gpui::test]
    fn a_pasted_code_signs_in_and_a_session_that_the_site_ended_signs_out_at_start(
        cx: &mut TestAppContext,
    ) {
        let site = MockSite::start();
        let store = memory_store();
        let platform = start(cx, site.origin(), &store, CallbackRoute::Scheme, no_fonts());
        cx.update(|cx| run_account_action(AccountAction::SignIn, cx));
        let page = sign_in_page(&platform);
        let code = site.issue_code(&page["code_challenge"], &page["redirect_uri"]);
        cx.update(|cx| {
            run_account_action(AccountAction::SubmitCode(format!("  {code}\n")), cx);
        });
        wait_until(cx, signed_in);
        cx.run_until_parked();
        let kept = store.load().expect("the session is kept");

        // A new start finds the session and asks the site whose it is.
        start(cx, site.origin(), &store, CallbackRoute::Scheme, no_fonts());
        assert!(cx.read(signed_in));
        assert_eq!(store.load(), Some(kept));

        // A start after the site ended the session signs out and forgets it.
        site.end_sessions();
        start(cx, site.origin(), &store, CallbackRoute::Scheme, no_fonts());
        assert_eq!(status(cx), Some(AccountStatus::SignedOut));
        assert_eq!(notice(cx), Some(AccountNotice::SessionEnded));
        assert_eq!(store.load(), None);
    }

    #[test]
    fn only_a_build_that_the_system_knows_takes_the_link_back() {
        let bundle = Path::new("/Applications/F-Office.app/Contents/MacOS/f-office-desktop");
        assert_eq!(
            route_for(bundle, DesktopOs::MacOs, Channel::Stable),
            CallbackRoute::Scheme
        );
        let checkout = Path::new("/home/user/f-office/target/debug/f-office-editor");
        assert_eq!(
            route_for(checkout, DesktopOs::MacOs, Channel::Stable),
            CallbackRoute::Loopback
        );
        let package = Path::new(Channel::Stable.meta().linux_desktop_bin);
        assert_eq!(
            route_for(package, DesktopOs::Unix, Channel::Stable),
            CallbackRoute::Scheme
        );
        assert_eq!(
            route_for(package, DesktopOs::Unix, Channel::Preview),
            CallbackRoute::Loopback
        );
        assert_eq!(
            route_for(checkout, DesktopOs::Unix, Channel::Stable),
            CallbackRoute::Loopback
        );
        assert_eq!(
            route_for(bundle, DesktopOs::Windows, Channel::Stable),
            CallbackRoute::Loopback
        );
    }
}
