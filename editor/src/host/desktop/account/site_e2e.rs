//! The desktop sign-in, the Drive links and the Drive windows against a running copy of the
//! f-office.org site and a browser that plays the person. Nothing of the site's API is stood in
//! for: the app's own code signs in, keeps the session, follows the site's links through the
//! app's socket, opens, saves and uploads the files, and the site's own web editor reads and
//! changes them.
//!
//! A site driver, the program that `F_OFFICE_SITE_DRIVER` names, starts the site on the loopback
//! and the browser. It writes `{"event":"ready","origin":ORIGIN}` once the site answers, then
//! reads one JSON command per line and writes one JSON answer per line, `{"ok":true,...}` or
//! `{"ok":false,"error":...}`, and ends at the command `close`. Its commands:
//!
//! - `sign_in` with `url`, `email` and `wait`: opens the app's sign-in page `url`, signs the
//!   browser in by an email code when the page asks (`by_email`), and waits until the page hands
//!   the code to the app's listener (`wait` "loopback") or holds it (`wait` "page"). Then it gives
//!   the page's link that opens the app (`href`), the code that the page shows for a paste
//!   (`output`) and the code that its copy button copies (`copied`).
//! - `upload` with `name`, `base64url` and an optional `parent`: uploads a Word file to the
//!   browser user's Drive, into the folder `parent` when it is given, and gives its `handle` and
//!   the site's own link that opens it in the app (`link`).
//! - `folder` with `name`: makes a folder in the top folder of the browser user's Drive, and
//!   gives its `handle`.
//! - `web_open` with `handle` and `shows`: opens the file in the site's web editor and waits until
//!   the editor's text holds `shows`; gives the `text`.
//! - `web_type` with `handle` and `text`: types `text` at the start of the web editor's document
//!   and waits until the site keeps the editor's save (`revision`).
//! - `logout_all`: signs out every session of the browser's user (`revoked`).
//!
//! The tests run only when asked for:
//!
//! ```text
//! F_OFFICE_SITE_DRIVER=/path/to/driver cargo test --lib -- --ignored site_e2e
//! ```

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use f_office_fonts::FontDb;
use futures::StreamExt as _;
use futures::executor::block_on;
use gpui::{App, TestAppContext};
use serde_json::{Value, json};

use super::CallbackRoute;
use super::tests::{notice, signed_in, start, status, wait_for};
use super::{account_state, run_account_action};
use crate::chrome::{AccountAction, AccountNotice, AccountStatus};
use crate::contract::SyncStatus;
use crate::host::desktop::auth::{
    self, AppOrigin, AuthError, Redirect, SessionToken, SignInAttempt, SignInCode,
};
use crate::host::desktop::drive;
use crate::host::desktop::drive_window::tests::{
    Win, docx, drive_window, new_window, save_now, save_to_drive, shown_text, sync, text_in,
    text_of, title, type_in,
};
use crate::host::desktop::ipc::{
    CloudHandle, ForwardResult, LaunchRequest, SingleInstanceServer,
    try_forward_to_running_instance,
};
use crate::host::desktop::keychain::{SESSION_FILE_NAME, SessionStore};
use crate::host::desktop::{DesktopWindows, carry_out_launch, init_desktop_app};
use f_office_docs::editor::DocHost as _;

/// The variable that names the site driver.
const DRIVER_ENV: &str = "F_OFFICE_SITE_DRIVER";

/// The longest real time that a step of the site and the browser may take.
const WAIT: Duration = Duration::from_secs(60);

/// The email address of the browser's user.
const EMAIL: &str = "desktop@workerd.test";

/// The name of the uploaded Word file.
const FILE_NAME: &str = "Desktop E2E.docx";

/// The name of the Word file of the Drive windows' test, and of the folder that holds it.
const DRIVE_FILE: &str = "Drive E2E.docx";
const DRIVE_FOLDER: &str = "Desktop folder";

/// The driver of the site and the browser, a child process that takes one JSON command per line.
struct Site {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    origin: AppOrigin,
}

impl Site {
    /// Starts the site driver that [`DRIVER_ENV`] names, and waits until the site answers.
    fn start() -> Self {
        let driver = std::env::var_os(DRIVER_ENV)
            .unwrap_or_else(|| panic!("{DRIVER_ENV} must name the site driver"));
        let mut child = Command::new(driver)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the site driver");
        let input = child.stdin.take().expect("the driver's input");
        let mut output = BufReader::new(child.stdout.take().expect("the driver's output"));
        let ready = read_line(&mut output);
        let origin = ready["origin"]
            .as_str()
            .and_then(AppOrigin::parse)
            .expect("the site's origin on the loopback");
        Self {
            child,
            input: Some(input),
            output,
            origin,
        }
    }

    /// Sends `command` and gives the driver's answer, which must say that it worked.
    fn ask(&mut self, command: &Value) -> Value {
        let input = self.input.as_mut().expect("the driver's input is open");
        writeln!(input, "{command}").expect("send a command to the driver");
        let answer = read_line(&mut self.output);
        assert_eq!(
            answer["ok"], true,
            "the driver's {} failed: {}",
            command["cmd"], answer["error"]
        );
        answer
    }
}

impl Drop for Site {
    /// Asks the driver to close the browser and the site, and stops it when it has not ended
    /// after [`WAIT`].
    fn drop(&mut self) {
        if let Some(mut input) = self.input.take() {
            let _ = writeln!(input, "{}", json!({ "cmd": "close" }));
        }
        let deadline = Instant::now() + WAIT;
        while matches!(self.child.try_wait(), Ok(None)) {
            if Instant::now() > deadline {
                let _ = self.child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.wait();
    }
}

/// One JSON line of the driver.
fn read_line(output: &mut BufReader<ChildStdout>) -> Value {
    let mut line = String::new();
    output.read_line(&mut line).expect("read the driver");
    assert!(!line.is_empty(), "the site's driver ended");
    serde_json::from_str(&line).expect("the driver writes JSON lines")
}

/// A new folder of the test that only the user can open, as the app's own folders are.
fn private_folder(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "f-office-site-e2e-{label}-{}-{:?}",
        std::process::id(),
        Instant::now()
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("make the test's folder");
    dir
}

/// A session store with no keyring, so that the token goes to the file `session-token` of
/// `folder`, as on a system where no keyring answers.
fn file_store(folder: &Path) -> Arc<SessionStore> {
    Arc::new(SessionStore::new(
        None,
        Some(folder.join(SESSION_FILE_NAME)),
    ))
}

/// The page that the app's browser opened last.
fn opened_page(platform: &crate::host::desktop::platform::TempDesktopPlatform) -> String {
    platform
        .snapshot()
        .opened_urls
        .last()
        .cloned()
        .expect("the app opened the sign-in page")
}

/// Whether a window of the app has the title `title`.
fn has_window(cx: &App, title: &str) -> bool {
    cx.try_global::<DesktopWindows>().is_some_and(|windows| {
        windows
            .entries
            .iter()
            .filter_map(|entry| entry.hosted.upgrade())
            .any(|hosted| hosted.read(cx).host().document_title() == title)
    })
}

/// Hands `url` to a second start of the app, as the system does with a link, which forwards it
/// over the app's socket in `folder`, and carries out what the running app received.
fn launch_with(cx: &mut TestAppContext, folder: &Path, url: &str, fonts: &(FontDb, usize)) {
    let socket = folder.join("instance.sock");
    let (server, mut received) =
        SingleInstanceServer::bind(socket.clone()).expect("the running app's socket");
    let launch = LaunchRequest::from_args(&[url.to_owned()], folder);
    assert_eq!(
        launch.links.len(),
        1,
        "the site's link is a link of the app"
    );
    assert!(launch.paths.is_empty());
    assert_eq!(
        try_forward_to_running_instance(&socket, &launch),
        ForwardResult::Forwarded
    );
    let request = block_on(received.next()).expect("the running app received the launch");
    assert_eq!(request, launch);
    drop(server);
    let (font_db, face_count) = fonts;
    cx.update(|cx| {
        carry_out_launch(
            font_db,
            *face_count,
            request,
            crate::host::desktop::config::DesktopConfigStore::ephemeral(),
            cx,
        );
    });
}

/// The Drive handle of the driver's answer.
fn handle_in(answer: &Value) -> CloudHandle {
    CloudHandle::parse(answer["handle"].as_str().expect("the handle"))
        .expect("a handle of 22 characters")
}

/// The text and the version that the site keeps of the Drive file `handle`.
fn on_site(origin: &AppOrigin, token: &SessionToken, handle: &CloudHandle) -> (String, u64) {
    let file = drive::fetch_cloud_file(origin, token, handle).expect("the file");
    (text_of(&file.bytes), file.seq)
}

/// The names in the top folder of the Drive of `token`'s user.
fn top_names(origin: &AppOrigin, token: &SessionToken) -> Vec<String> {
    drive::list_folder(origin, token, None)
        .expect("the top folder")
        .into_iter()
        .map(|item| item.name)
        .collect()
}

/// The names that the Files panel lists once the folder that it asked the site for has come.
fn panel_names(cx: &mut TestAppContext) -> Vec<String> {
    wait_for(cx, WAIT, |cx| {
        account_state(cx).is_some_and(|account| !account.drive.loading)
    });
    cx.read(|cx| {
        account_state(cx)
            .map(|account| {
                account
                    .drive
                    .listing
                    .entries
                    .iter()
                    .map(|entry| entry.name.to_string())
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Whether the window's save state is `want`.
fn sync_is(cx: &App, win: &Win, want: &SyncStatus) -> bool {
    win.hosted.read(cx).host().sync_status() == *want
}

/// Whether the window's save state says that an edit is not saved.
fn not_saved(cx: &App, win: &Win) -> bool {
    matches!(
        win.hosted.read(cx).host().sync_status(),
        SyncStatus::NotSaved { .. }
    )
}

/// The Drive file that the window shows, if it shows one.
fn shown_file(cx: &TestAppContext, win: &Win) -> Option<CloudHandle> {
    cx.read(|cx| win.hosted.read(cx).host().drive_handle().cloned())
}

/// Signs the app in by the loopback, the browser signing in by an email code when it is not
/// signed in yet, and gives the token that `store` keeps.
fn sign_in(
    cx: &mut TestAppContext,
    site: &mut Site,
    platform: &crate::host::desktop::platform::TempDesktopPlatform,
    store: &SessionStore,
) -> SessionToken {
    cx.update(|cx| run_account_action(AccountAction::SignIn, cx));
    let page = opened_page(platform);
    site.ask(&json!({
        "cmd": "sign_in", "url": page, "email": EMAIL, "wait": "loopback",
    }));
    wait_for(cx, WAIT, signed_in);
    kept(store)
}

/// The session token that `store` keeps.
fn kept(store: &SessionStore) -> SessionToken {
    store.load().expect("the store keeps the session")
}

/// Whether the site refuses `token` as a session that ended.
fn ended(origin: &AppOrigin, token: &SessionToken) -> bool {
    matches!(
        auth::fetch_profile(origin, token),
        Err(AuthError::SessionEnded)
    )
}

#[gpui::test]
#[ignore = "needs the site driver that F_OFFICE_SITE_DRIVER names"]
fn a_loopback_sign_in_opens_the_sites_link_to_a_drive_file_and_sign_out_ends_the_session(
    cx: &mut TestAppContext,
) {
    let mut site = Site::start();
    let folder = private_folder("loopback");
    let store = file_store(&folder);
    let fonts = crate::doc::load_native_system_fonts();
    cx.update(init_desktop_app);
    let platform = start(
        cx,
        site.origin.clone(),
        &store,
        CallbackRoute::Loopback,
        fonts.clone(),
    );
    assert_eq!(status(cx), Some(AccountStatus::SignedOut));

    // Sign in opens the site's page, where the person signs in by an email code, and the page
    // hands the code to the app's listener.
    cx.update(|cx| run_account_action(AccountAction::SignIn, cx));
    let page = opened_page(&platform);
    assert!(page.starts_with(&site.origin.url("/auth/desktop?")));
    let answer = site.ask(&json!({
        "cmd": "sign_in", "url": page, "email": EMAIL, "wait": "loopback",
    }));
    assert_eq!(answer["by_email"], true);
    wait_for(cx, WAIT, signed_in);
    let email = match status(cx) {
        Some(AccountStatus::SignedIn(profile)) => profile.email,
        other => panic!("not signed in: {other:?}"),
    };
    assert_eq!(email.as_deref(), Some(EMAIL));

    // The token is in the owner-only file, and it reads the account.
    let token = kept(&store);
    assert!(token.expose().starts_with("fo_sess_"));
    let mode = std::fs::metadata(folder.join(SESSION_FILE_NAME))
        .expect("the token's file")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let user = auth::fetch_profile(&site.origin, &token).expect("the account");
    assert_eq!(user.email.as_deref(), Some(EMAIL));

    // A Word file that the person uploads in the browser opens in the app from the site's own
    // link, which a second start of the app forwards over the app's socket.
    let bytes =
        f_office::blank_document(&f_office::BlankDocument::default()).expect("a blank document");
    let uploaded = site.ask(&json!({
        "cmd": "upload", "name": FILE_NAME, "base64url": auth::base64url(&bytes),
    }));
    let link = uploaded["link"]
        .as_str()
        .expect("the site's link")
        .to_owned();
    assert!(link.starts_with("f-office://open/"), "{link}");
    launch_with(cx, &folder, &link, &fonts);
    let stem = FILE_NAME.trim_end_matches(".docx");
    wait_for(cx, WAIT, |cx| has_window(cx, stem));
    assert_eq!(notice(cx), None);

    // The app read the exact bytes that the browser uploaded.
    let handle = handle_in(&uploaded);
    let file = drive::fetch_cloud_file(&site.origin, &token, &handle).expect("the file");
    assert_eq!(file.item.name, FILE_NAME);
    assert_eq!(file.bytes, bytes);

    // Sign out ends the session on the site and wipes the file.
    cx.update(|cx| run_account_action(AccountAction::SignOut, cx));
    assert_eq!(status(cx), Some(AccountStatus::SignedOut));
    let token_file = folder.join(SESSION_FILE_NAME);
    wait_for(cx, WAIT, |_| !token_file.exists());
    wait_for(cx, WAIT, |_| ended(&site.origin, &token));
    assert_eq!(store.load(), None);
}

#[gpui::test]
#[ignore = "needs the site driver that F_OFFICE_SITE_DRIVER names"]
fn the_sites_callback_link_and_pasted_codes_sign_in_and_sign_out_everywhere_ends_each_session(
    cx: &mut TestAppContext,
) {
    let mut site = Site::start();
    let folder = private_folder("scheme");
    let store = file_store(&folder);
    let fonts = crate::doc::load_native_system_fonts();
    cx.update(init_desktop_app);
    let platform = start(
        cx,
        site.origin.clone(),
        &store,
        CallbackRoute::Scheme,
        fonts.clone(),
    );

    // The page of a packaged app hands the code on by the app's link, which the system gives
    // to a second start of the app; its copy button copies the same code.
    cx.update(|cx| run_account_action(AccountAction::SignIn, cx));
    let page = opened_page(&platform);
    let answer = site.ask(&json!({
        "cmd": "sign_in", "url": page, "email": EMAIL, "wait": "page",
    }));
    let href = answer["href"]
        .as_str()
        .expect("the page's Open F-Office link")
        .to_owned();
    assert!(href.starts_with(auth::SCHEME_REDIRECT_URI), "{href}");
    let copied = answer["copied"]
        .as_str()
        .expect("the copied code")
        .to_owned();
    assert!(
        href.contains(&format!("code={copied}")),
        "the link carries the copied code"
    );
    launch_with(cx, &folder, &href, &fonts);
    wait_for(cx, WAIT, signed_in);
    let first = kept(&store);

    // After a sign out, the code that the person pastes signs in again; the browser is still
    // signed in, so the page asks for no email.
    cx.update(|cx| run_account_action(AccountAction::SignOut, cx));
    wait_for(cx, WAIT, |_| ended(&site.origin, &first));
    cx.update(|cx| run_account_action(AccountAction::SignIn, cx));
    let page = opened_page(&platform);
    let answer = site.ask(&json!({
        "cmd": "sign_in", "url": page, "email": EMAIL, "wait": "page",
    }));
    assert_eq!(answer["by_email"], false);
    let pasted = answer["copied"]
        .as_str()
        .expect("the copied code")
        .to_owned();
    cx.update(|cx| run_account_action(AccountAction::SubmitCode(format!(" {pasted}\n")), cx));
    wait_for(cx, WAIT, signed_in);
    let second = kept(&store);
    assert_ne!(second, first);

    // The paste address of the contract: the page shows the code, and the app trades it once.
    let attempt = SignInAttempt::start(Redirect::Manual, Instant::now()).expect("a sign-in");
    let page = attempt.authorize_url(&site.origin, &auth::device_label());
    assert!(
        page.contains("urn%3Aietf%3Awg%3Aoauth%3A2.0%3Aoob"),
        "{page}"
    );
    let answer = site.ask(&json!({
        "cmd": "sign_in", "url": page, "email": EMAIL, "wait": "page",
    }));
    assert_eq!(answer["href"], Value::Null, "a paste page opens no link");
    let shown = answer["output"]
        .as_str()
        .expect("the shown code")
        .trim()
        .to_owned();
    assert_eq!(shown, answer["copied"].as_str().unwrap_or_default());
    let code = SignInCode::parse(&shown).expect("a sign-in code");
    let session = auth::exchange_code(&site.origin, &code, &attempt, &auth::device_label())
        .expect("the trade of the pasted code");
    assert_eq!(session.user.email.as_deref(), Some(EMAIL));
    assert!(matches!(
        auth::exchange_code(&site.origin, &code, &attempt, &auth::device_label()),
        Err(AuthError::CodeRejected)
    ));

    // Sign out everywhere in the browser ends both desktop sessions, and the app, at its next
    // start, says that the session ended and forgets it.
    let answer = site.ask(&json!({ "cmd": "logout_all" }));
    assert!(
        answer["revoked"].as_u64().unwrap_or_default() >= 3,
        "{answer}"
    );
    assert!(ended(&site.origin, &second));
    assert!(ended(&site.origin, &session.token));
    start(
        cx,
        site.origin.clone(),
        &store,
        CallbackRoute::Scheme,
        fonts,
    );
    wait_for(cx, WAIT, |cx| {
        matches!(
            super::account_state(cx).map(|account| account.status),
            Some(AccountStatus::SignedOut)
        )
    });
    assert_eq!(notice(cx), Some(AccountNotice::SessionEnded));
    assert_eq!(store.load(), None);
}

#[gpui::test]
#[ignore = "needs the site driver that F_OFFICE_SITE_DRIVER names"]
fn drive_windows_save_to_the_site_take_the_web_editors_changes_and_end_with_the_session(
    cx: &mut TestAppContext,
) {
    let mut site = Site::start();
    let folder = private_folder("drive");
    let store = file_store(&folder);
    let fonts = crate::doc::load_native_system_fonts();
    cx.update(init_desktop_app);
    let platform = start(
        cx,
        site.origin.clone(),
        &store,
        CallbackRoute::Loopback,
        fonts.clone(),
    );
    let origin = site.origin.clone();
    let token = sign_in(cx, &mut site, &platform, &store);

    // The Files panel lists the folders and Word files of the person's Drive, down and up.
    let made = site.ask(&json!({ "cmd": "folder", "name": DRIVE_FOLDER }));
    let shelf = handle_in(&made);
    let uploaded = site.ask(&json!({
        "cmd": "upload", "name": DRIVE_FILE, "parent": shelf.as_str(),
        "base64url": auth::base64url(&docx("First line")),
    }));
    let handle = handle_in(&uploaded);
    cx.update(|cx| run_account_action(AccountAction::RefreshDrive, cx));
    assert!(panel_names(cx).contains(&DRIVE_FOLDER.to_owned()));
    cx.update(|cx| run_account_action(AccountAction::BrowseDrive(shelf.as_str().into()), cx));
    assert_eq!(panel_names(cx), [DRIVE_FILE]);
    let crumbs = cx.read(|cx| {
        account_state(cx).map(|account| {
            account
                .drive
                .listing
                .crumbs
                .iter()
                .map(|crumb| crumb.label.to_string())
                .collect::<Vec<_>>()
        })
    });
    assert_eq!(
        crumbs.unwrap_or_default().last().map(String::as_str),
        Some(DRIVE_FOLDER)
    );
    cx.update(|cx| run_account_action(AccountAction::BrowseDrive("".into()), cx));
    assert!(panel_names(cx).contains(&DRIVE_FOLDER.to_owned()));

    // The site's own link opens the file in a Drive window, which says Saved.
    let link = uploaded["link"]
        .as_str()
        .expect("the site's link")
        .to_owned();
    launch_with(cx, &folder, &link, &fonts);
    wait_for(cx, WAIT, |cx| drive_window(cx, handle.as_str()).is_some());
    let win = cx
        .read(|cx| drive_window(cx, handle.as_str()))
        .expect("the Drive window");
    assert_eq!(sync(cx, &win), SyncStatus::Saved);
    assert!(shown_text(cx, &win).contains("First line"));

    // An edit in the app goes to the site, and the site's web editor shows it.
    type_in(cx, &win, "Desktop words ");
    assert_eq!(sync(cx, &win), SyncStatus::Saving);
    wait_for(cx, WAIT, |cx| sync_is(cx, &win, &SyncStatus::Saved));
    let (text, seq) = on_site(&origin, &token, &handle);
    assert!(
        text.contains("Desktop words") && text.contains("First line"),
        "{text}"
    );
    assert_eq!(seq, drive::FIRST_SEQ + 1);
    let web = site.ask(&json!({
        "cmd": "web_open", "handle": handle.as_str(), "shows": "Desktop words",
    }));
    assert!(
        web["text"]
            .as_str()
            .unwrap_or_default()
            .contains("First line")
    );

    // An edit in the web editor shows in the app's window at its next check.
    site.ask(&json!({ "cmd": "web_type", "handle": handle.as_str(), "text": "Web words " }));
    wait_for(cx, WAIT, |cx| text_in(cx, &win).contains("Web words"));
    assert!(shown_text(cx, &win).contains("Desktop words"));
    assert_eq!(sync(cx, &win), SyncStatus::Saved);

    // When the web editor saves under an edit of the app that is not saved yet, the site refuses
    // the app's save: the site keeps the web editor's change and the window keeps its own edit,
    // and a copy saves it as a new file in the top folder.
    type_in(cx, &win, "Mine ");
    site.ask(&json!({ "cmd": "web_type", "handle": handle.as_str(), "text": "Theirs " }));
    wait_for(cx, WAIT, |cx| not_saved(cx, &win));
    let (text, _) = on_site(&origin, &token, &handle);
    assert!(text.contains("Theirs") && !text.contains("Mine"), "{text}");
    assert!(shown_text(cx, &win).contains("Mine"));
    save_now(cx, &win);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save a copy");
    let stem = DRIVE_FILE.trim_end_matches(".docx");
    wait_for(cx, WAIT, |cx| {
        win.hosted.read(cx).host().document_title() == format!("{stem} (copy)")
            && sync_is(cx, &win, &SyncStatus::Saved)
    });
    let copy = shown_file(cx, &win).expect("the copy's Drive file");
    assert_ne!(copy, handle);
    assert!(on_site(&origin, &token, &copy).0.contains("Mine"));
    assert!(top_names(&origin, &token).contains(&format!("{stem} (copy).docx")));
    assert!(!on_site(&origin, &token, &handle).0.contains("Mine"));

    // Save to Drive uploads a new document of the app to the top folder, and its window goes
    // on with that file.
    let local = new_window(cx, &platform, &fonts.0, fonts.1);
    type_in(cx, &local, "Local words");
    save_to_drive(cx, &local);
    wait_for(cx, WAIT, |cx| {
        local.hosted.read(cx).host().drive_handle().is_some()
            && sync_is(cx, &local, &SyncStatus::Saved)
    });
    let new_file = shown_file(cx, &local).expect("the uploaded file");
    assert!(
        on_site(&origin, &token, &new_file)
            .0
            .contains("Local words")
    );
    assert!(top_names(&origin, &token).contains(&format!("{}.docx", title(cx, &local))));

    // Sign out everywhere in the browser ends the app's session too: the next save of the app
    // finds it ended, every Drive window turns into a document of this computer with its edits,
    // and the app calls the site no more.
    type_in(cx, &local, " unsaved");
    let answer = site.ask(&json!({ "cmd": "logout_all" }));
    assert!(
        answer["revoked"].as_u64().unwrap_or_default() >= 2,
        "{answer}"
    );
    wait_for(cx, WAIT, |cx| {
        matches!(
            account_state(cx).map(|account| account.status),
            Some(AccountStatus::SignedOut)
        )
    });
    wait_for(cx, WAIT, |cx| {
        local.hosted.read(cx).host().drive_handle().is_none()
            && win.hosted.read(cx).host().drive_handle().is_none()
    });
    assert_eq!(notice(cx), Some(AccountNotice::SessionEnded));
    assert!(shown_text(cx, &local).contains("unsaved"));
    assert!(matches!(
        sync(cx, &local),
        SyncStatus::Local { modified: true, .. }
    ));
    assert_eq!(store.load(), None);
    assert!(ended(&origin, &token));

    // After a new sign-in, a file opened from the Files panel is a Drive window again; the
    // app's Sign out ends it at once, clears the panel and ends the session on the site.
    let token = sign_in(cx, &mut site, &platform, &store);
    cx.update(|cx| run_account_action(AccountAction::OpenDriveFile(handle.as_str().into()), cx));
    wait_for(cx, WAIT, |cx| drive_window(cx, handle.as_str()).is_some());
    let again = cx
        .read(|cx| drive_window(cx, handle.as_str()))
        .expect("the Drive window");
    assert!(shown_text(cx, &again).contains("Theirs"));
    cx.update(|cx| run_account_action(AccountAction::SignOut, cx));
    cx.run_until_parked();
    assert_eq!(shown_file(cx, &again), None);
    let drive = cx.read(|cx| account_state(cx).map(|account| account.drive));
    assert_eq!(drive, Some(Default::default()));
    wait_for(cx, WAIT, |_| ended(&origin, &token));
    assert_eq!(store.load(), None);
}
