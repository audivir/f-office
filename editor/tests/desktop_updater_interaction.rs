//! Real desktop-window GPUI interaction tests for the desktop updater & About/Updates UI.
//!
//! Opens real desktop windows via [`open_window_with_platform`] (registering BOTH 1 window and 2
//! windows in `DesktopWindows`) and dispatches real menu commands and button clicks inside
//! `HostedView` update leases against a local signed HTTP manifest server. This catches any GPUI
//! double-update re-entrancy panic (such as the 0.13.1 macOS SIGABRT crash) before release on
//! macOS, Linux, and Windows.

#![cfg(not(target_family = "wasm"))]
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common {
    pub mod updater_harness;
}

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::updater_harness::{
    LocalManifestServer, compiled_binaries, run_probe_output, temp_dir, write_native_executable,
};
use f_office_editor::channel::APP_VERSION;
use f_office_editor::chrome::command::Command;
use f_office_editor::chrome::{
    AboutDialogView, EditorShell, UpdateMode, UpdatePillKind, UpdateStatus,
};
use f_office_editor::host::desktop::config::DesktopConfigStore;
use f_office_editor::host::desktop::open_window_with_platform;
use f_office_editor::host::desktop::platform::{
    DesktopPlatform, TempDesktopPlatform, TempUpdateBehavior,
};
use f_office_editor::host::desktop::update_controller::{
    DesktopUpdateGlobal, ensure_update_global,
};
use f_office_editor::host::desktop::updater::{
    CHECK_FOR_UPDATES_ITEM_ID, InstallKind, ShadowedInstall, WHATS_NEW_ITEM_ID,
    current_platform_target,
};
use f_office_fonts::FontDb;
use gpui::{
    AppContext as _, Modifiers, SharedString, TestAppContext, VisualTestContext, WindowHandle,
};

fn open_desktop_windows(
    count: usize,
    platform: &Arc<TempDesktopPlatform>,
    config: &DesktopConfigStore,
    cx: &mut TestAppContext,
) -> Vec<WindowHandle<EditorShell>> {
    cx.update(gpui_component::init);
    cx.update(|cx| {
        ensure_update_global(
            config.clone(),
            Arc::clone(platform) as Arc<dyn DesktopPlatform>,
            false,
            cx,
        );
    });
    let fonts = FontDb::new();
    for _ in 0..count {
        cx.update(|cx| {
            open_window_with_platform(
                &fonts,
                0,
                None,
                config.clone(),
                Arc::clone(platform) as Arc<dyn DesktopPlatform>,
                cx,
            );
        });
        cx.run_until_parked();
    }
    let handles: Vec<WindowHandle<EditorShell>> = cx
        .windows()
        .into_iter()
        .filter_map(|win| win.downcast::<EditorShell>())
        .collect();
    assert_eq!(
        handles.len(),
        count,
        "expected {count} open desktop windows"
    );
    handles
}

fn wait_until_idle(vcx: &mut VisualTestContext) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        vcx.run_until_parked();
        let in_flight = vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().is_in_flight());
        if !in_flight {
            let _ = vcx.refresh();
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for background update task"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn click_selector(vcx: &mut VisualTestContext, selector: &'static str) {
    vcx.refresh().expect("refresh before click");
    let bounds = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected rendered element `{selector}`"));
    vcx.simulate_click(bounds.center(), Modifiers::none());
    vcx.run_until_parked();
}

/// Runs the full interactive updater flow (Check for updates, UpdateMode switching, Download in
/// Notify-only mode, What's New, Restart to update, Network error, Bad signature) with
/// `window_count` desktop windows registered in `DesktopWindows`.
fn exercise_full_desktop_updater_flow(window_count: usize, cx: &mut TestAppContext) {
    let root = temp_dir(&format!("interaction-{window_count}win"));
    let exe_name = format!("f-office-desktop{}", std::env::consts::EXE_SUFFIX);
    let exe_path = root.join(&exe_name);
    let bins = compiled_binaries();
    write_native_executable(&exe_path, &bins.v1);

    let server = LocalManifestServer::start(0x42);
    let target = current_platform_target();
    let config = DesktopConfigStore::open_at(root.join("config.json"));
    let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
    platform.set_update_behavior(TempUpdateBehavior::LiveConfig {
        install_kind: InstallKind::StandaloneBinary(exe_path.clone()),
        config: server.update_config(),
    });

    // 1. Up-to-date signed manifest.
    server.serve_signed_release(APP_VERSION, "### Fixed\n- Baseline.", &[]);
    let handles = open_desktop_windows(window_count, &platform, &config, cx);
    let primary = handles[0];
    let mut vcx = VisualTestContext::from_window(primary.into(), cx);

    // Dispatch REAL `Help -> Check for updates…` inside EditorShell/HostedView update lease.
    vcx.update_window(primary.into(), |root_view, window, cx| {
        let shell = root_view
            .downcast::<EditorShell>()
            .expect("root is EditorShell");
        shell.update(cx, |shell, cx| {
            shell.run(
                Command::Custom(SharedString::new_static(CHECK_FOR_UPDATES_ITEM_ID)),
                window,
                cx,
            );
        });
    })
    .expect("dispatch Check for updates");
    wait_until_idle(&mut vcx);

    let status = vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
    assert_eq!(status, UpdateStatus::UpToDate);
    assert!(
        primary
            .read_with(&vcx, |shell, _| shell.about_dialog_open())
            .expect("read shell"),
        "Check for updates must open the About & Updates dialog"
    );

    // 2. Toggle all 3 UpdateMode buttons inside the real About dialog (NotifyOnly, Off, Automatic,
    //    then back to NotifyOnly) with `window_count` windows in DesktopWindows -> zero panic.
    click_selector(&mut vcx, "about-mode-notify");
    assert_eq!(
        vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().mode()),
        UpdateMode::NotifyOnly
    );
    click_selector(&mut vcx, "about-mode-off");
    assert_eq!(
        vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().mode()),
        UpdateMode::Off
    );
    click_selector(&mut vcx, "about-mode-automatic");
    assert_eq!(
        vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().mode()),
        UpdateMode::Automatic
    );
    click_selector(&mut vcx, "about-mode-notify");
    assert_eq!(
        vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().mode()),
        UpdateMode::NotifyOnly
    );

    // 3. Network error (HTTP 500) via real `about-action-check` button click.
    server.serve_network_error();
    click_selector(&mut vcx, "about-action-check");
    wait_until_idle(&mut vcx);
    let status = vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
    assert!(
        matches!(status, UpdateStatus::Error { .. }),
        "expected Error on HTTP 500, got {status:?}"
    );

    // 4. Bad Ed25519 signature via real `about-action-check` button click.
    server.serve_bad_signature("99.0.0");
    click_selector(&mut vcx, "about-action-check");
    wait_until_idle(&mut vcx);
    let status = vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
    assert!(
        matches!(status, UpdateStatus::Error { ref message } if message.to_ascii_lowercase().contains("signature")),
        "expected signature error, got {status:?}"
    );

    // 5. Update available in NotifyOnly mode -> click Download -> ReadyToRestart -> click Restart.
    server.serve_signed_release(
        "99.0.0",
        "### Added\n- **Zero-crash updater**: Re-entrancy fixed.\n\n### Fixed\n- Linux manifest.",
        &[(&target, &exe_name, &bins.v2_good)],
    );
    click_selector(&mut vcx, "about-action-check");
    wait_until_idle(&mut vcx);
    let snap = vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().snapshot());
    assert!(
        matches!(snap.status, UpdateStatus::Available { ref version, .. } if version.as_ref() == "99.0.0"),
        "expected Available 99.0.0, got {:?}",
        snap.status
    );
    assert_eq!(snap.status.pill_kind(), Some(UpdatePillKind::Available));
    assert_eq!(snap.releases[0].version.as_ref(), "99.0.0");
    assert_eq!(
        snap.releases[0].highlights[0].title.as_ref(),
        "Zero-crash updater"
    );

    // Click Download & install inside the dialog -> downloads, verifies, probes --self-check, stages!
    click_selector(&mut vcx, "about-action-download");
    wait_until_idle(&mut vcx);
    let status = vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
    assert!(
        matches!(status, UpdateStatus::ReadyToRestart { ref version, .. } if version.as_ref() == "99.0.0"),
        "expected ReadyToRestart 99.0.0, got {status:?}"
    );
    assert_eq!(status.pill_kind(), Some(UpdatePillKind::ReadyToRestart));

    // 6. Dispatch REAL `Help -> What's New` command inside EditorShell -> opens What's New tab.
    vcx.update_window(primary.into(), |root_view, window, cx| {
        let shell = root_view
            .downcast::<EditorShell>()
            .expect("root is EditorShell");
        shell.update(cx, |shell, cx| {
            shell.run(
                Command::Custom(SharedString::new_static(WHATS_NEW_ITEM_ID)),
                window,
                cx,
            );
        });
    })
    .expect("dispatch What's New");
    vcx.run_until_parked();
    assert_eq!(
        primary
            .read_with(&vcx, |shell, _| shell.about_dialog_view())
            .expect("read dialog view"),
        AboutDialogView::WhatsNew
    );
    // Switch back to About & Updates tab and click Restart to update.
    click_selector(&mut vcx, "about-tab-about");
    click_selector(&mut vcx, "about-action-restart");
    vcx.run_until_parked();
    // Apply staged update cleanly (TestAppContext::quit does not terminate process; verify swap).
    assert_eq!(run_probe_output(&exe_path, &["--self-check"]), "ok 99.0.0");

    let _ = fs::remove_dir_all(&root);
}

#[gpui::test]
fn desktop_updater_interaction_single_window_zero_reentrancy_panic(cx: &mut TestAppContext) {
    exercise_full_desktop_updater_flow(1, cx);
}

#[gpui::test]
fn desktop_updater_interaction_two_windows_zero_reentrancy_panic(cx: &mut TestAppContext) {
    exercise_full_desktop_updater_flow(2, cx);
}

fn verify_linux_package_manager_flow(
    manager: &'static str,
    upgrade_cmd: &'static str,
    cx: &mut TestAppContext,
) {
    let root = temp_dir(&format!("managed-{manager}"));
    let server = LocalManifestServer::start(0x55);
    let config = DesktopConfigStore::open_at(root.join("config.json"));
    let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
    platform.set_update_behavior(TempUpdateBehavior::LiveConfig {
        install_kind: InstallKind::ManagedByPackageManager {
            manager,
            upgrade_command: upgrade_cmd,
            binary: PathBuf::from("/usr/libexec/f-office-desktop"),
        },
        config: server.update_config(),
    });

    let handles = open_desktop_windows(1, &platform, &config, cx);
    let primary = handles[0];
    let mut vcx = VisualTestContext::from_window(primary.into(), cx);

    // 1. Up-to-date signed manifest with ONLY macos-aarch64 artifact (NO linux artifact!) -> UpToDate!
    server.serve_signed_release(
        APP_VERSION,
        "### Fixed\n- Current release.",
        &[("macos-aarch64", "F-Office-macos.tar.gz", b"dummy-mac")],
    );
    vcx.update_window(primary.into(), |root_view, window, cx| {
        let shell = root_view
            .downcast::<EditorShell>()
            .expect("root is EditorShell");
        shell.update(cx, |shell, cx| {
            shell.run(
                Command::Custom(SharedString::new_static(CHECK_FOR_UPDATES_ITEM_ID)),
                window,
                cx,
            );
        });
    })
    .expect("dispatch Check for updates");
    wait_until_idle(&mut vcx);
    let status = vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
    assert_eq!(status, UpdateStatus::UpToDate, "{manager} up-to-date");

    // 2. Newer signed manifest with ONLY macos-aarch64 artifact (NO linux artifact!) ->
    //    ManagedByPackageManager { latest_version: Some("99.2.0") } + release notes + Copy button!
    server.serve_signed_release(
        "99.2.0",
        "### Added\n- **Linux auto-check**: Verifies signed manifest cleanly.",
        &[("macos-aarch64", "F-Office-macos.tar.gz", b"dummy-mac")],
    );
    click_selector(&mut vcx, "about-action-check");
    wait_until_idle(&mut vcx);
    let snap = vcx.read(|cx| cx.global::<DesktopUpdateGlobal>().snapshot());
    assert_eq!(
        snap.status,
        UpdateStatus::ManagedByPackageManager {
            manager: SharedString::new_static(manager),
            upgrade_command: SharedString::new_static(upgrade_cmd),
            latest_version: Some("99.2.0".into()),
        }
    );
    assert_eq!(snap.status.pill_kind(), Some(UpdatePillKind::Available));
    assert_eq!(snap.releases[0].version.as_ref(), "99.2.0");
    assert_eq!(
        snap.releases[0].highlights[0].title.as_ref(),
        "Linux auto-check"
    );
    vcx.refresh().expect("render managed update UI");
    assert!(vcx.debug_bounds("about-action-copy-cmd").is_some());
    assert!(vcx.debug_bounds("about-managed-command").is_some());

    let _ = fs::remove_dir_all(&root);
}

#[gpui::test]
fn linux_apt_package_manager_verifies_signed_manifest_without_linux_artifact(
    cx: &mut TestAppContext,
) {
    verify_linux_package_manager_flow(
        "apt",
        "sudo apt update && sudo apt install --only-upgrade f-office",
        cx,
    );
}

#[gpui::test]
fn linux_dnf_package_manager_verifies_signed_manifest_without_linux_artifact(
    cx: &mut TestAppContext,
) {
    verify_linux_package_manager_flow("dnf", "sudo dnf upgrade f-office", cx);
}

#[gpui::test]
fn desktop_about_dialog_surfaces_shadowed_install_notice_with_unclipped_bounds(
    cx: &mut TestAppContext,
) {
    let root = temp_dir("interaction-shadowed-bounds");
    let config = DesktopConfigStore::open_at(root.join("config.json"));
    let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
    platform.set_shadowed_install(Some(ShadowedInstall {
        running_executable: PathBuf::from("/home/alice/.local/bin/f-office-desktop"),
        system_executable: PathBuf::from("/usr/libexec/f-office-desktop"),
    }));

    let handles = open_desktop_windows(1, &platform, &config, cx);
    let primary = handles[0];
    let mut vcx = VisualTestContext::from_window(primary.into(), cx);

    vcx.update_window(primary.into(), |root_view, window, cx| {
        let shell = root_view
            .downcast::<EditorShell>()
            .expect("root is EditorShell");
        shell.update(cx, |shell, cx| {
            shell.run(
                Command::Host(f_office_editor::contract::HostAction::About),
                window,
                cx,
            );
        });
    })
    .expect("open About dialog");
    vcx.run_until_parked();
    vcx.refresh().expect("render About dialog");

    let dialog = vcx
        .debug_bounds("about-updates-dialog")
        .expect("about-updates-dialog rendered");
    for selector in [
        "about-app-name",
        "about-app-version",
        "about-shadowed-install-notice",
        "about-update-status",
        "about-app-tagline",
        "about-dialog-close",
    ] {
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected `{selector}` to be rendered"));
        assert!(
            f32::from(bounds.size.width) > 0.0 && f32::from(bounds.size.height) > 0.0,
            "`{selector}` has zero area: {bounds:?}"
        );
        assert!(
            bounds.left() >= dialog.left() - gpui::px(1.0)
                && bounds.right() <= dialog.right() + gpui::px(1.0)
                && bounds.top() >= dialog.top() - gpui::px(1.0)
                && bounds.bottom() <= dialog.bottom() + gpui::px(1.0),
            "`{selector}` ({bounds:?}) escaped dialog ({dialog:?})"
        );
    }

    let _ = fs::remove_dir_all(&root);
}
