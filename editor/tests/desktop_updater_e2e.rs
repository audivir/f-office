//! Cross-platform end-to-end updater tests for macOS `.app` bundles, Linux standalone tarballs,
//! Linux `.deb`/`.rpm` managed installs, and Windows standalone executables.
//!
//! Runs identically on macOS (`macos-15`), Linux (`ubuntu-24.04`), and Windows (`windows-latest`)
//! using real native test binaries compiled via `rustc -C opt-level=0` and a local loopback HTTP
//! server serving Ed25519-signed manifests and artifacts.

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
#[cfg(unix)]
use common::updater_harness::{pack_tar_gz, write_fake_macos_bundle};
use f_office_editor::channel::APP_VERSION;
use f_office_editor::chrome::{UpdateMode, UpdateStatus};
use f_office_editor::host::desktop::config::DesktopConfigStore;
use f_office_editor::host::desktop::platform::{
    DesktopPlatform, TempDesktopPlatform, TempUpdateBehavior,
};
use f_office_editor::host::desktop::update_controller::{
    DesktopUpdateGlobal, trigger_download_available, trigger_update_check,
};
use f_office_editor::host::desktop::updater::{
    InstallKind, ShadowedInstall, UpdateCheckOutcome, check_for_update, commit_staged_update,
    current_platform_target, detect_install_kind, detect_shadowed_install_for_channel,
    download_and_install_update, download_and_stage_update,
};
use gpui::TestAppContext;

fn wait_for_controller(cx: &mut TestAppContext) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        cx.run_until_parked();
        let in_flight = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().is_in_flight());
        if !in_flight {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for updater controller"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Verifies automatic background check + manual NotifyOnly check + stage + commit + `--self-check`
/// + rollback on broken N+1 for a standalone native executable (Linux/macOS/Windows `.exe`).
#[gpui::test]
fn e2e_standalone_binary_auto_manual_commit_and_rollback(cx: &mut TestAppContext) {
    let bins = compiled_binaries();
    let target = current_platform_target();
    let exe_name = format!("f-office-desktop{}", std::env::consts::EXE_SUFFIX);

    // --- 1. Automatic background check -> silent stage -> apply on quit -> verify v2 --self-check ---
    let root_auto = temp_dir("e2e-standalone-auto");
    let exe_auto = root_auto.join(&exe_name);
    write_native_executable(&exe_auto, &bins.v1);
    assert_eq!(run_probe_output(&exe_auto, &["--self-check"]), "ok 0.13.1");

    let server = LocalManifestServer::start(0x71);
    server.serve_signed_release(
        "99.0.0",
        "### Added\n- **Auto E2E**: Silent background update.",
        &[(&target, &exe_name, &bins.v2_good)],
    );

    let config = DesktopConfigStore::open_at(root_auto.join("config.json"));
    config.update(|c| c.update_mode = UpdateMode::Automatic);
    let platform = Arc::new(TempDesktopPlatform::new(root_auto.clone()));
    platform.set_update_behavior(TempUpdateBehavior::LiveConfig {
        install_kind: InstallKind::StandaloneBinary(exe_auto.clone()),
        config: server.update_config(),
    });
    cx.update(|cx| {
        cx.set_global(DesktopUpdateGlobal::new(
            config.clone(),
            Arc::clone(&platform) as Arc<dyn DesktopPlatform>,
            None,
            None,
            APP_VERSION,
        ));
        trigger_update_check(false, cx);
    });
    wait_for_controller(cx);
    let status = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone());
    assert!(
        matches!(status, UpdateStatus::ReadyToRestart { ref version, .. } if version.as_ref() == "99.0.0"),
        "expected ReadyToRestart, got {status:?}"
    );
    let committed = cx.update(|cx| {
        cx.global_mut::<DesktopUpdateGlobal>()
            .apply_staged_on_quit()
    });
    assert_eq!(committed, Some(Ok("99.0.0".to_owned())));
    assert_eq!(run_probe_output(&exe_auto, &["--self-check"]), "ok 99.0.0");
    assert_eq!(
        run_probe_output(&exe_auto, &["--version"]),
        "f-office 99.0.0"
    );

    // --- 2. Manual NotifyOnly check -> Download -> apply on quit -> verify v2 --self-check ---
    let root_manual = temp_dir("e2e-standalone-manual");
    let exe_manual = root_manual.join(&exe_name);
    write_native_executable(&exe_manual, &bins.v1);
    let config_m = DesktopConfigStore::open_at(root_manual.join("config.json"));
    config_m.update(|c| c.update_mode = UpdateMode::NotifyOnly);
    let platform_m = Arc::new(TempDesktopPlatform::new(root_manual.clone()));
    platform_m.set_update_behavior(TempUpdateBehavior::LiveConfig {
        install_kind: InstallKind::StandaloneBinary(exe_manual.clone()),
        config: server.update_config(),
    });
    cx.update(|cx| {
        cx.set_global(DesktopUpdateGlobal::new(
            config_m.clone(),
            Arc::clone(&platform_m) as Arc<dyn DesktopPlatform>,
            None,
            None,
            APP_VERSION,
        ));
        trigger_update_check(true, cx);
    });
    wait_for_controller(cx);
    assert!(matches!(
        cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone()),
        UpdateStatus::Available { ref version, .. } if version.as_ref() == "99.0.0"
    ));
    cx.update(trigger_download_available);
    wait_for_controller(cx);
    let committed = cx.update(|cx| {
        cx.global_mut::<DesktopUpdateGlobal>()
            .apply_staged_on_quit()
    });
    assert_eq!(committed, Some(Ok("99.0.0".to_owned())));
    assert_eq!(
        run_probe_output(&exe_manual, &["--self-check"]),
        "ok 99.0.0"
    );

    // --- 3. Broken N+1 fails `--self-check` and leaves v1 intact (rollback) ---
    let root_broken = temp_dir("e2e-standalone-rollback");
    let exe_broken = root_broken.join(&exe_name);
    write_native_executable(&exe_broken, &bins.v1);
    server.serve_signed_release(
        "99.0.0",
        "broken build",
        &[(&target, &exe_name, &bins.v2_broken)],
    );
    let outcome = check_for_update(APP_VERSION, &target, &server.update_config()).expect("check");
    let UpdateCheckOutcome::Available(avail) = outcome else {
        panic!("expected Available");
    };
    let err =
        download_and_install_update(&avail, &InstallKind::StandaloneBinary(exe_broken.clone()))
            .expect_err("broken N+1 must fail health check");
    assert!(
        err.to_string().contains("health check"),
        "expected health check error, got {err}"
    );
    assert_eq!(
        run_probe_output(&exe_broken, &["--self-check"]),
        "ok 0.13.1",
        "v1 must remain intact after broken N+1 rollback"
    );

    let _ = fs::remove_dir_all(&root_auto);
    let _ = fs::remove_dir_all(&root_manual);
    let _ = fs::remove_dir_all(&root_broken);
}

/// Verifies Linux standalone `.tar.gz` desktop tarball (`F-Office-99.0.0-linux-*.tar.gz`
/// containing `f-office-desktop`): check, download, extract, stage, commit, `--self-check`,
/// and rollback on broken N+1.
#[cfg(unix)]
#[gpui::test]
fn e2e_linux_standalone_tarball_install_and_rollback(cx: &mut TestAppContext) {
    let bins = compiled_binaries();
    let target = current_platform_target();
    let root = temp_dir("e2e-linux-tarball");
    let installed_bin = root.join("f-office-desktop");
    write_native_executable(&installed_bin, &bins.v1);

    let pack_good_dir = temp_dir("e2e-linux-tarball-pack-good");
    write_native_executable(&pack_good_dir.join("f-office-desktop"), &bins.v2_good);
    let good_tar = pack_tar_gz(&pack_good_dir, "f-office-desktop");

    let pack_bad_dir = temp_dir("e2e-linux-tarball-pack-bad");
    write_native_executable(&pack_bad_dir.join("f-office-desktop"), &bins.v2_broken);
    let bad_tar = pack_tar_gz(&pack_bad_dir, "f-office-desktop");

    let server = LocalManifestServer::start(0x72);
    let tar_name = format!("F-Office-99.0.0-{target}.tar.gz");
    server.serve_signed_release(
        "99.0.0",
        "### Added\n- **Linux standalone tarball**: Self-updates cleanly.",
        &[(&target, &tar_name, &good_tar)],
    );

    let config = DesktopConfigStore::open_at(root.join("config.json"));
    config.update(|c| c.update_mode = UpdateMode::Automatic);
    let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
    platform.set_update_behavior(TempUpdateBehavior::LiveConfig {
        install_kind: InstallKind::StandaloneBinary(installed_bin.clone()),
        config: server.update_config(),
    });
    cx.update(|cx| {
        cx.set_global(DesktopUpdateGlobal::new(
            config.clone(),
            Arc::clone(&platform) as Arc<dyn DesktopPlatform>,
            None,
            None,
            APP_VERSION,
        ));
        trigger_update_check(false, cx);
    });
    wait_for_controller(cx);
    assert!(matches!(
        cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone()),
        UpdateStatus::ReadyToRestart { ref version, .. } if version.as_ref() == "99.0.0"
    ));
    let committed = cx.update(|cx| {
        cx.global_mut::<DesktopUpdateGlobal>()
            .apply_staged_on_quit()
    });
    assert_eq!(committed, Some(Ok("99.0.0".to_owned())));
    assert_eq!(
        run_probe_output(&installed_bin, &["--self-check"]),
        "ok 99.0.0"
    );

    // Broken tarball must roll back and leave current binary intact.
    write_native_executable(&installed_bin, &bins.v1);
    server.serve_signed_release("99.0.0", "broken", &[(&target, &tar_name, &bad_tar)]);
    let outcome = check_for_update(APP_VERSION, &target, &server.update_config()).expect("check");
    let UpdateCheckOutcome::Available(avail) = outcome else {
        panic!("expected Available");
    };
    assert!(
        download_and_install_update(
            &avail,
            &InstallKind::StandaloneBinary(installed_bin.clone()),
        )
        .is_err()
    );
    assert_eq!(
        run_probe_output(&installed_bin, &["--self-check"]),
        "ok 0.13.1"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&pack_good_dir);
    let _ = fs::remove_dir_all(&pack_bad_dir);
}

/// Verifies the exact release `.tar.gz` member layout produced by `build_packages.py --tarball`
/// (`./f-office-desktop` inside `F-Office-99.0.0-<target>.tar.gz`) end-to-end through
/// `check_for_update` -> `stage_verified_update` -> `--self-check` -> `commit_staged_update` ->
/// `--version`.
#[cfg(unix)]
#[test]
fn e2e_linux_dot_slash_tarball_stage_self_check_commit_version() {
    let bins = compiled_binaries();
    let target = current_platform_target();
    let root = temp_dir("e2e-linux-dotslash-tarball");
    let installed_bin = root.join("f-office-desktop");
    write_native_executable(&installed_bin, &bins.v1);
    assert_eq!(
        run_probe_output(&installed_bin, &["--version"]),
        "f-office 0.13.1"
    );

    // Pack `./f-office-desktop` explicitly, matching `build_packages.py::_make_tar_gz`.
    let pack_dir = temp_dir("e2e-linux-dotslash-pack");
    write_native_executable(&pack_dir.join("f-office-desktop"), &bins.v2_good);
    let tar_bytes = pack_tar_gz(&pack_dir, "./f-office-desktop");

    let server = LocalManifestServer::start(0x75);
    let tar_name = format!("F-Office-99.0.0-{target}.tar.gz");
    server.serve_signed_release(
        "99.0.0",
        "### Fixed\n- Linux ./f-office-desktop tarball unpacking.",
        &[(&target, &tar_name, &tar_bytes)],
    );

    let outcome =
        check_for_update(APP_VERSION, &target, &server.update_config()).expect("check update");
    let UpdateCheckOutcome::Available(avail) = outcome else {
        panic!("expected Available, got {outcome:?}");
    };

    let staged = download_and_stage_update(
        &avail,
        &InstallKind::StandaloneBinary(installed_bin.clone()),
    )
    .expect("stage verified ./f-office-desktop tarball");
    assert!(staged.staged_path.is_file());
    assert_eq!(
        run_probe_output(&staged.staged_path, &["--self-check"]),
        "ok 99.0.0"
    );
    // Installed v1 remains untouched until commit.
    assert_eq!(
        run_probe_output(&installed_bin, &["--version"]),
        "f-office 0.13.1"
    );

    let applied = commit_staged_update(&staged).expect("commit staged update");
    assert_eq!(applied.version, "99.0.0");
    assert_eq!(
        run_probe_output(&installed_bin, &["--version"]),
        "f-office 99.0.0"
    );
    assert_eq!(
        run_probe_output(&installed_bin, &["--self-check"]),
        "ok 99.0.0"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&pack_dir);
}

/// Verifies macOS `.app` bundle layout (`F-Office.app/Contents/MacOS/f-office-desktop` packed in
/// `.tar.gz`): automatic check, `.F-Office.app.new.noindex` staging, atomic swap, `--self-check`,
/// and rollback on broken N+1.
#[cfg(unix)]
#[gpui::test]
fn e2e_macos_app_bundle_tarball_install_and_rollback(cx: &mut TestAppContext) {
    let bins = compiled_binaries();
    let target = current_platform_target();
    let root = temp_dir("e2e-macos-bundle");
    let bundle = write_fake_macos_bundle(&root, "F-Office.app", &bins.v1);
    let bundle_exe = bundle
        .join("Contents")
        .join("MacOS")
        .join("f-office-desktop");
    assert_eq!(
        run_probe_output(&bundle_exe, &["--self-check"]),
        "ok 0.13.1"
    );

    let pack_good = temp_dir("e2e-macos-pack-good");
    write_fake_macos_bundle(&pack_good, "F-Office.app", &bins.v2_good);
    let good_tar = pack_tar_gz(&pack_good, "F-Office.app");

    let pack_bad = temp_dir("e2e-macos-pack-bad");
    write_fake_macos_bundle(&pack_bad, "F-Office.app", &bins.v2_broken);
    let bad_tar = pack_tar_gz(&pack_bad, "F-Office.app");

    let server = LocalManifestServer::start(0x73);
    let tar_name = format!("F-Office-99.0.0-{target}.tar.gz");
    server.serve_signed_release(
        "99.0.0",
        "### Added\n- **macOS bundle E2E**: Atomic .app swap.",
        &[(&target, &tar_name, &good_tar)],
    );

    let install_kind = InstallKind::MacOsAppBundle {
        bundle: bundle.clone(),
        executable: bundle_exe.clone(),
    };
    let config = DesktopConfigStore::open_at(root.join("config.json"));
    config.update(|c| c.update_mode = UpdateMode::Automatic);
    let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
    platform.set_update_behavior(TempUpdateBehavior::LiveConfig {
        install_kind: install_kind.clone(),
        config: server.update_config(),
    });

    cx.update(|cx| {
        cx.set_global(DesktopUpdateGlobal::new(
            config.clone(),
            Arc::clone(&platform) as Arc<dyn DesktopPlatform>,
            None,
            None,
            APP_VERSION,
        ));
        trigger_update_check(false, cx);
    });
    wait_for_controller(cx);
    assert!(root.join(".F-Office.app.new.noindex").is_dir());
    let committed = cx.update(|cx| {
        cx.global_mut::<DesktopUpdateGlobal>()
            .apply_staged_on_quit()
    });
    assert_eq!(committed, Some(Ok("99.0.0".to_owned())));
    assert_eq!(
        run_probe_output(&bundle_exe, &["--self-check"]),
        "ok 99.0.0"
    );

    // Rollback on broken N+1 bundle leaves v1 intact.
    let _ = fs::remove_dir_all(&bundle);
    write_fake_macos_bundle(&root, "F-Office.app", &bins.v1);
    server.serve_signed_release("99.0.0", "broken", &[(&target, &tar_name, &bad_tar)]);
    let outcome = check_for_update(APP_VERSION, &target, &server.update_config()).expect("check");
    let UpdateCheckOutcome::Available(avail) = outcome else {
        panic!("expected Available");
    };
    assert!(download_and_install_update(&avail, &install_kind).is_err());
    assert_eq!(
        run_probe_output(&bundle_exe, &["--self-check"]),
        "ok 0.13.1"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&pack_good);
    let _ = fs::remove_dir_all(&pack_bad);
}

/// Verifies Linux `.deb` / `.rpm` managed install against a signed manifest with zero Linux
/// standalone artifact entries (both UpToDate and Available with cached release notes, plus
/// `detect_install_kind` classification for `/usr/libexec/f-office-desktop`).
#[gpui::test]
fn e2e_linux_managed_deb_rpm_manifest_check(cx: &mut TestAppContext) {
    let server = LocalManifestServer::start(0x74);
    for (manager, has_apt, has_rpm, upgrade_cmd) in [
        (
            "apt",
            true,
            false,
            f_office_editor::channel::Channel::CURRENT.apt_upgrade_command(),
        ),
        (
            "dnf",
            false,
            true,
            f_office_editor::channel::Channel::CURRENT.dnf_upgrade_command(),
        ),
    ] {
        let detected = detect_install_kind(
            std::path::Path::new("/usr/libexec/f-office-desktop"),
            "linux",
            has_apt,
            has_rpm,
        );
        assert_eq!(
            detected,
            InstallKind::ManagedByPackageManager {
                manager,
                upgrade_command: upgrade_cmd,
                binary: PathBuf::from("/usr/libexec/f-office-desktop"),
            }
        );

        let root = temp_dir(&format!("e2e-managed-{manager}"));
        let config = DesktopConfigStore::open_at(root.join("config.json"));
        let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
        platform.set_update_behavior(TempUpdateBehavior::LiveConfig {
            install_kind: detected,
            config: server.update_config(),
        });

        server.serve_signed_release(APP_VERSION, "current", &[]);
        cx.update(|cx| {
            cx.set_global(DesktopUpdateGlobal::new(
                config.clone(),
                Arc::clone(&platform) as Arc<dyn DesktopPlatform>,
                None,
                None,
                APP_VERSION,
            ));
            trigger_update_check(true, cx);
        });
        wait_for_controller(cx);
        assert_eq!(
            cx.read(|cx| cx.global::<DesktopUpdateGlobal>().status().clone()),
            UpdateStatus::UpToDate
        );

        server.serve_signed_release(
            "99.3.0",
            "### Added\n- **Linux repos**: Signed apt and dnf packages.\n\n### Fixed\n- Managed package update notes.",
            &[],
        );
        cx.update(|cx| trigger_update_check(true, cx));
        wait_for_controller(cx);
        let snap = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().snapshot());
        assert_eq!(
            snap.status,
            UpdateStatus::ManagedByPackageManager {
                manager: manager.into(),
                upgrade_command: upgrade_cmd.into(),
                latest_version: Some("99.3.0".into()),
            }
        );
        assert_eq!(snap.releases[0].version.as_ref(), "99.3.0");
        assert_eq!(snap.releases[0].highlights[0].title.as_ref(), "Linux repos");
        assert_eq!(
            snap.releases[0].also_fixed[0].as_ref(),
            "Managed package update notes."
        );
        let _ = fs::remove_dir_all(&root);
    }
}

/// Verifies Linux shadowed/duplicate install detection end-to-end from filesystem paths through
/// `DesktopUpdateGlobal::snapshot()`.
#[gpui::test]
fn e2e_linux_shadowed_install_detection_surfaces_in_about_snapshot(cx: &mut TestAppContext) {
    let root = temp_dir("e2e-linux-shadowed");
    let local_bin = root.join(".local/bin/f-office-desktop");
    let sys_bin = root.join("usr/libexec/f-office-desktop");
    write_native_executable(&local_bin, b"#!/bin/sh\necho v1\n");
    write_native_executable(&sys_bin, b"#!/bin/sh\necho v2\n");

    let detected = detect_shadowed_install_for_channel(
        f_office_editor::channel::Channel::Stable,
        &local_bin,
        "linux",
        &sys_bin,
        sys_bin.is_file(),
        true,
        false,
    )
    .expect("must detect shadowed standalone binary");
    assert_eq!(
        detected,
        ShadowedInstall {
            running_executable: local_bin.clone(),
            system_executable: sys_bin.clone(),
        }
    );

    let config = DesktopConfigStore::open_at(root.join("config.json"));
    let platform = Arc::new(TempDesktopPlatform::new(root.clone()));
    platform.set_shadowed_install(Some(detected));
    cx.update(|cx| {
        cx.set_global(DesktopUpdateGlobal::new(
            config.clone(),
            Arc::clone(&platform) as Arc<dyn DesktopPlatform>,
            None,
            None,
            APP_VERSION,
        ));
    });
    let snap = cx.read(|cx| cx.global::<DesktopUpdateGlobal>().snapshot());
    let notice = snap
        .shadowed_install
        .expect("About snapshot must expose shadowed install notice");
    assert_eq!(
        notice.running_executable.as_ref(),
        local_bin.display().to_string()
    );
    assert_eq!(
        notice.system_executable.as_ref(),
        sys_bin.display().to_string()
    );

    let _ = fs::remove_dir_all(&root);
}
