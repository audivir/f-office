//! Shared headless desktop test harness (`EditorShell -> HostedView<DesktopHost> -> EditorView`)
//! backed by [`TempDesktopPlatform`] and an isolated temporary directory.
//!
//! Used by both `command_contract` and `stateful_fuzzer` so desktop contract checks and randomized
//! stateful fuzzing run 100% of real `DesktopHost` code (including macOS native menu builds and
//! deferred `schedule_refresh_native_menus` on Linux CI) with zero OS popups, zero network calls,
//! and zero writes outside the test's temp directory.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use f_office_docx::package_check::PackageCheck;
use f_office_editor::chrome::EditorShell;
use f_office_editor::chrome::browser_keys::{KeyHost, set_test_key_host};
use f_office_editor::contract::DocHost as _;
use f_office_editor::doc::load_native_system_fonts;
use f_office_editor::export::DocumentRevision;
use f_office_editor::host::desktop::config::DesktopConfigStore;
use f_office_editor::host::desktop::platform::TempDesktopPlatform;
use f_office_editor::host::desktop::watcher::FileFingerprint;
use f_office_editor::host::desktop::{DesktopHost, desktop_chrome_config_for, init_desktop_app};
use f_office_editor::host::{HostedView, font_families, hosted_view, open_document};
use f_office_editor::view::EditorView;
use f_office_fonts::FontDb;
use gpui::{
    AnyWindowHandle, Entity, OperatingSystem, TestAppContext, VisualContext as _,
    VisualTestContext, px, size,
};

use crate::support::{plain, reset_hosted_document, verify_docx_package};

static NEXT_RIG_ID: AtomicUsize = AtomicUsize::new(1);

/// Owns a unique temporary directory and removes it cleanly when dropped.
pub struct TempWorkspace {
    pub root: PathBuf,
}

impl TempWorkspace {
    pub fn new(prefix: &str) -> Self {
        let id = NEXT_RIG_ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("f-office-{prefix}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self { root }
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Real `EditorShell -> HostedView<DesktopHost> -> EditorView` mounted in a GPUI test window with
/// a deterministic [`TempDesktopPlatform`] and isolated [`DesktopConfigStore`].
pub struct DesktopRig {
    _workspace: TempWorkspace,
    pub main_window: AnyWindowHandle,
    pub shell: Entity<EditorShell>,
    pub hosted: Entity<HostedView<DesktopHost>>,
    pub view: Entity<EditorView>,
    pub platform: Arc<TempDesktopPlatform>,
    pub config: DesktopConfigStore,
    pub other_path: PathBuf,
    pub fonts: FontDb,
    pub face_count: usize,
}

/// Encodes a valid 2x2 RGBA PNG for deterministic `Insert image…` testing.
fn tiny_png_bytes() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([0x15, 0x60, 0x82, 0xFF]));
    let mut cursor = std::io::Cursor::new(Vec::new());
    img.write_to(&mut cursor, image::ImageFormat::Png)
        .expect("encode tiny PNG");
    cursor.into_inner()
}

/// Opens a full desktop window with `target_os` (`Mac` or `Linux`) simulated via
/// [`set_test_key_host`] so Linux CI exercises macOS native menu construction, `Cmd-*` bindings,
/// unified title bar, and deferred `schedule_refresh_native_menus`.
pub fn open_desktop_rig<'a>(
    cx: &'a mut TestAppContext,
    prefix: &str,
    target_os: OperatingSystem,
    initial_docx: &[u8],
) -> (DesktopRig, &'a mut VisualTestContext) {
    let workspace = TempWorkspace::new(prefix);
    let work_path = workspace.root.join("work.docx");
    let other_path = workspace.root.join("other.docx");
    let revised_path = workspace.root.join("revised.docx");
    let image_path = workspace.root.join("sample.png");
    let config_path = workspace.root.join("config.json");

    std::fs::write(&work_path, initial_docx).expect("write work.docx");
    std::fs::write(&other_path, plain(&["Other recent document."])).expect("write other.docx");
    std::fs::write(
        &revised_path,
        plain(&["Revised comparison document with tracked edits."]),
    )
    .expect("write revised.docx");
    std::fs::write(&image_path, tiny_png_bytes()).expect("write sample.png");

    let config = DesktopConfigStore::open_at(config_path);
    config.update(|cfg| {
        cfg.record_recent(&other_path);
        cfg.record_recent(&work_path);
    });

    let platform = Arc::new(TempDesktopPlatform::new(workspace.root.clone()));
    platform.set_default_open_docx(vec![other_path.clone()]);
    platform.set_default_compare_docx(Some(revised_path.clone()));
    platform.set_default_image(Some(image_path.clone()));

    cx.executor().allow_parking();
    cx.update(|cx| {
        init_desktop_app(cx);
        set_test_key_host(
            cx,
            KeyHost {
                os: target_os,
                browser: false,
            },
        );
    });

    let (fonts, face_count) = load_native_system_fonts();
    assert!(face_count > 0, "desktop tests need system fonts");
    let families = font_families(&fonts);
    let (doc, viewport) =
        open_document(initial_docx, fonts.clone(), face_count).expect("open initial docx");
    let revision = DocumentRevision::of(doc.session());
    let fingerprint = Some(FileFingerprint::from_bytes(&work_path, initial_docx));
    let is_mac = target_os == OperatingSystem::Mac;
    let host = DesktopHost::with_state(
        fonts.clone(),
        face_count,
        Some(work_path.clone()),
        revision,
        config.clone(),
        fingerprint,
    )
    .with_platform(
        Arc::clone(&platform) as Arc<dyn f_office_editor::host::desktop::platform::DesktopPlatform>
    )
    .with_chrome_config(desktop_chrome_config_for(is_mac));

    let hosted_slot: Rc<RefCell<Option<Entity<HostedView<DesktopHost>>>>> = Rc::default();
    let kept = hosted_slot.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let hosted = hosted_view(doc, viewport, host, families, window, cx);
        *kept.borrow_mut() = Some(hosted.clone());
        EditorShell::new(hosted, window, cx)
    });
    let main_window: AnyWindowHandle = cx.window_handle();
    cx.simulate_resize(size(px(1600.0), px(900.0)));
    cx.run_until_parked();

    let hosted = hosted_slot.borrow().clone().expect("HostedView created");
    let view = hosted.read_with(cx, |h, _| h.view().clone());
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();

    (
        DesktopRig {
            _workspace: workspace,
            main_window,
            shell,
            hosted,
            view,
            platform,
            config,
            other_path,
            fonts,
            face_count,
        },
        cx,
    )
}

impl DesktopRig {
    /// Drains both export worker lanes (`file_lane` & `pdf_lane`) and all queued GPUI foreground
    /// / background tasks so deferred panics, native menu refreshes, saves, and prints settle
    /// immediately.
    pub fn drain(&self, cx: &mut VisualTestContext) {
        cx.run_until_parked();
        self.hosted
            .update(cx, |h, _| h.host_mut().wait_for_exports());
        cx.run_until_parked();
    }

    /// Answers any pending modal GPUI prompts with `preferred` (falling back to `"OK"` or
    /// `"Cancel"` if needed) and returns how many prompts were dismissed.
    pub fn dismiss_prompts(&self, cx: &mut VisualTestContext, preferred: &str) -> usize {
        let mut count = 0;
        while cx.has_pending_prompt() {
            cx.simulate_prompt_answer(preferred);
            cx.run_until_parked();
            count += 1;
            assert!(count <= 16, "unexpectedly stuck prompt loop");
        }
        count
    }

    /// Closes any child desktop windows opened beyond `self.main_window` (for example by
    /// `NewDocument`, `OpenFile`, `Compare documents…`, or `OpenRecentFile`) and returns how many
    /// extra windows were closed.
    pub fn close_extra_windows(&self, cx: &mut VisualTestContext) -> usize {
        let extras: Vec<AnyWindowHandle> = cx
            .windows()
            .into_iter()
            .filter(|handle| *handle != self.main_window)
            .collect();
        let closed = extras.len();
        for handle in extras {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        if closed > 0 {
            cx.run_until_parked();
        }
        closed
    }

    /// Resets transient chrome state (dialogs, panels, zoom, ruler, theme) and replaces the
    /// active document body with `docx`.
    pub fn reset_document(&self, cx: &mut VisualTestContext, docx: &[u8]) {
        let _ = self.dismiss_prompts(cx, "Cancel");
        let _ = self.close_extra_windows(cx);
        cx.update(|window, cx| {
            self.shell.update(cx, |shell, cx| {
                shell.close_documents_panel(window, cx);
            });
        });
        reset_hosted_document(
            &self.hosted,
            &self.view,
            &self.fonts,
            self.face_count,
            docx,
            cx,
        );
        self.drain(cx);
    }

    /// Re-seeds `other.docx` into recent documents (useful after testing Clear Recent).
    pub fn seed_recent_other(&self) {
        self.config
            .update(|cfg| cfg.record_recent(&self.other_path));
    }

    /// Returns the currently active on-disk path held by `DesktopHost`.
    pub fn current_path(&self, cx: &mut VisualTestContext) -> Option<PathBuf> {
        self.hosted
            .read_with(cx, |h, _| h.host().path().map(Path::to_path_buf))
    }

    /// Returns the current title held by `DesktopHost`.
    pub fn current_title(&self, cx: &mut VisualTestContext) -> String {
        self.hosted
            .read_with(cx, |h, _| h.host().document_title().to_owned())
    }

    /// Verifies that `path` on disk is a valid `.docx` passing [`PackageCheck`] with 0 findings
    /// and reopening cleanly into a [`DocSession`].
    pub fn assert_valid_docx_file(&self, path: &Path, checker: &PackageCheck, label: &str) {
        let bytes = std::fs::read(path).unwrap_or_else(|err| {
            panic!(
                "failed to read saved DOCX {} ({label}): {err}",
                path.display()
            )
        });
        let _ = verify_docx_package(
            &bytes,
            checker,
            &self.fonts,
            self.face_count,
            &format!("{} ({label})", path.display()),
        );
    }
}
