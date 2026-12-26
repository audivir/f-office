//! Exhaustive real-shell "No Dead Controls" contract and Google Docs UX regression tests.
//!
//! Runs every command in [`f_office_editor::chrome::command_table::rows`], every right-click
//! [`PageMenuItem`], and every Phase 1 Google Docs UX flow through the real
//! `EditorShell -> HostedView -> EditorView` stack so no dead control, broken observer seam, or
//! Windows/macOS shortcut drift can slip through.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::time::Duration;

use f_office_docx::Target;
use f_office_docx::package_check::PackageCheck;
use f_office_editor::chrome::UpdateStatus;
use f_office_editor::chrome::browser_keys::KeyHost;
use f_office_editor::chrome::command::Command;
use f_office_editor::chrome::command_table::{
    ClearRecentFiles, OpenRecentFile, Quit, TopMenu, key_bindings, row_with_id, rows,
};
use f_office_editor::chrome::dialogs::{menu_matches, shortcut_sections};
use f_office_editor::chrome::rulers::Handle;
use f_office_editor::chrome::toolbar::ToolbarGroup;
use f_office_editor::chrome::{ChromeConfig, ChromeTarget as _, EditorShell, bind_keys};
use f_office_editor::clipboard::PasteKind;
use f_office_editor::contract::{
    Alignment, BorderStyle, BuiltInStyle, CaretMove, DocHost, EditingMode, EditorCommand,
    HostAction, HostActionKind, HostCapabilities, LineSpacingPreset, MeasurementUnit,
    NumberingChoice, SyncStatus, ThemeMode, UiDialog, ZoomLevel,
};
use f_office_editor::doc::load_native_system_fonts;
use f_office_editor::host::desktop::drive_window::SAVE_TO_DRIVE_ITEM_ID;
use f_office_editor::host::desktop::platform::TempUpdateBehavior;
use f_office_editor::host::desktop::redline::COMPARE_DOCUMENTS_ITEM_ID;
use f_office_editor::host::desktop::update_controller::DesktopUpdateGlobal;
use f_office_editor::host::desktop::updater::{CHECK_FOR_UPDATES_ITEM_ID, WHATS_NEW_ITEM_ID};
use f_office_editor::host::{AppHost, HostedView, font_families, hosted_view, open_document};
use f_office_editor::view::{EditorView, INPUT_SHORTCUTS, KeyAction, PageMenuItem, editing_key};
use f_office_fonts::FontDb;
use gpui::{
    ClipboardItem, Context, CursorStyle, Entity, Focusable as _, Keystroke, Modifiers,
    OperatingSystem, SharedString, TestAppContext, VisualTestContext, Window, point, px, size,
};

use crate::desktop_rig::open_desktop_rig;
use crate::support::{
    built, linked, open_shell, place_caret, plain, reset_hosted_document, secondary_key, select,
    selection, text, typed,
};

/// Recording host that claims full capabilities so every host action and file-picker command
/// in `command_table::rows()` is exercised and verified.
struct RecordingHost {
    actions: Rc<RefCell<Vec<HostAction>>>,
    saved: Rc<Cell<usize>>,
    picked_image: Rc<Cell<usize>>,
}

struct RecordingHandles {
    actions: Rc<RefCell<Vec<HostAction>>>,
    saved: Rc<Cell<usize>>,
    picked_image: Rc<Cell<usize>>,
}

impl RecordingHost {
    fn new() -> (Self, RecordingHandles) {
        let actions = Rc::new(RefCell::new(Vec::new()));
        let saved = Rc::new(Cell::new(0));
        let picked_image = Rc::new(Cell::new(0));
        (
            Self {
                actions: actions.clone(),
                saved: saved.clone(),
                picked_image: picked_image.clone(),
            },
            RecordingHandles {
                actions,
                saved,
                picked_image,
            },
        )
    }
}

impl DocHost for RecordingHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            share: true,
            connect_agent: true,
            open_document_list: true,
            print: true,
            move_to_trash: true,
        }
    }

    fn document_title(&self) -> &str {
        "Contract Doc"
    }

    fn sync_status(&self) -> SyncStatus {
        SyncStatus::Saved
    }

    fn send_action(&mut self, action: HostAction) {
        self.actions.borrow_mut().push(action);
    }

    fn save_docx(&mut self, _bytes: &[u8]) -> Result<(), String> {
        self.saved.set(self.saved.get() + 1);
        Ok(())
    }
}

impl AppHost for RecordingHost {
    fn pick_image(
        &mut self,
        _view: &Entity<EditorView>,
        _window: &mut Window,
        _cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        self.picked_image.set(self.picked_image.get() + 1);
        true
    }
}

struct RecordedShell {
    shell: Entity<EditorShell>,
    hosted: Entity<HostedView<RecordingHost>>,
    view: Entity<EditorView>,
    actions: Rc<RefCell<Vec<HostAction>>>,
    saved: Rc<Cell<usize>>,
    picked_image: Rc<Cell<usize>>,
    quits: Rc<Cell<usize>>,
}

fn open_recorded_shell<'a>(
    cx: &'a mut TestAppContext,
    docx: &[u8],
    fonts: &FontDb,
    face_count: usize,
) -> (RecordedShell, &'a mut VisualTestContext) {
    let quits = Rc::new(Cell::new(0));
    let quits_action = Rc::clone(&quits);
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.on_action(move |_: &Quit, _| {
            quits_action.set(quits_action.get() + 1);
        });
    });
    let families = font_families(fonts);
    let (doc, viewport) = open_document(docx, fonts.clone(), face_count).expect("document opens");
    let (host, handles) = RecordingHost::new();
    let RecordingHandles {
        actions,
        saved,
        picked_image,
    } = handles;
    let hosted_slot: Rc<RefCell<Option<Entity<HostedView<RecordingHost>>>>> = Rc::default();
    let kept_hosted = hosted_slot.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let hosted = hosted_view(doc, viewport, host, families, window, cx);
        let _ = bind_keys(&hosted, cx);
        let focus = hosted.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        *kept_hosted.borrow_mut() = Some(hosted.clone());
        EditorShell::new(hosted, window, cx)
    });
    cx.simulate_resize(size(px(1600.0), px(900.0)));
    cx.run_until_parked();
    let hosted = hosted_slot.borrow().clone().expect("HostedView created");
    let view = hosted.read_with(cx, |h, _| h.view().clone());
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    (
        RecordedShell {
            shell,
            hosted,
            view,
            actions,
            saved,
            picked_image,
            quits,
        },
        cx,
    )
}

fn reset_shell_document(
    rig: &RecordedShell,
    cx: &mut VisualTestContext,
    docx: &[u8],
    fonts: &FontDb,
    face_count: usize,
) {
    reset_hosted_document(&rig.hosted, &rig.view, fonts, face_count, docx, cx);
}

fn run_shell_command(shell: &Entity<EditorShell>, cx: &mut VisualTestContext, command: Command) {
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| shell.run(command, window, cx));
    });
    cx.run_until_parked();
}

/// Prepares non-default preconditions on `view` for commands that would otherwise be a no-op (for
/// example setting zoom to 125% before testing `zoom:100`, or placing the caret inside a table for
/// table commands), so EVERY command in `command_table::rows()` must produce an observable effect.
fn prepare_for_command_on_view(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    command: &Command,
) {
    use EditorCommand as E;
    let dispatch = |cmd: EditorCommand, cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| {
            let _ = view.dispatch(cmd, cx);
        });
        cx.run_until_parked();
    };
    // Every row starts in Editing, which a row of the mode menu may have left: the new document
    // of each row keeps the view's settings, the mode too.
    dispatch(E::SetEditingMode(EditingMode::Editing), cx);
    match command {
        Command::Paste(_) => {
            cx.write_to_clipboard(ClipboardItem::new_string("pasted".to_owned()));
        }
        Command::Editor(E::Copy) => {
            cx.write_to_clipboard(ClipboardItem::new_string("stale".to_owned()));
        }
        Command::Editor(E::Undo) => {
            dispatch(E::InsertText("x".to_owned()), cx);
        }
        Command::Editor(E::Redo) => {
            dispatch(E::InsertText("x".to_owned()), cx);
            dispatch(E::Undo, cx);
        }
        Command::Editor(E::SetZoom(ZoomLevel::Percent(100))) => {
            dispatch(E::SetZoom(ZoomLevel::Percent(125)), cx);
        }
        Command::Editor(E::SetTheme(ThemeMode::System)) => {
            dispatch(E::SetTheme(ThemeMode::Dark), cx);
        }
        Command::Editor(E::SetMeasurementUnit(MeasurementUnit::Inches)) => {
            dispatch(E::SetMeasurementUnit(MeasurementUnit::Centimeters), cx);
        }
        Command::Editor(E::ApplyStyle(BuiltInStyle::Normal)) => {
            dispatch(E::ApplyStyle(BuiltInStyle::Heading(1)), cx);
        }
        Command::Editor(E::Align(Alignment::Start)) => {
            dispatch(E::Align(Alignment::Center), cx);
        }
        Command::Editor(E::DecreaseIndent) => {
            dispatch(E::IncreaseIndent, cx);
        }
        Command::Editor(E::SetLineSpacing(LineSpacingPreset::Single)) => {
            dispatch(E::SetLineSpacing(LineSpacingPreset::Double), cx);
        }
        Command::Editor(E::ApplyNumbering(NumberingChoice::None)) => {
            dispatch(E::ToggleNumberedList, cx);
        }
        Command::Editor(E::ApplyBullets(f_office_editor::contract::BulletChoice::None)) => {
            dispatch(E::ToggleBulletedList, cx);
        }
        Command::Editor(E::SetColumns(1)) => {
            dispatch(E::SetColumns(2), cx);
        }
        Command::Editor(E::PasteFormatting) => {
            dispatch(E::ToggleBold, cx);
            dispatch(E::CopyFormatting, cx);
            select(view, cx, 6, 10);
        }
        Command::Editor(E::ClearFormatting) => {
            dispatch(E::ToggleBold, cx);
        }
        Command::Editor(E::SetBorderPenStyle(Some(BorderStyle::Lines(_)))) => {
            dispatch(E::SetBorderPenStyle(None), cx);
        }
        Command::Editor(E::SetBorderPenWidth(4)) => {
            dispatch(E::SetBorderPenWidth(12), cx);
        }
        Command::Editor(E::SetBorderPenColor(None)) => {
            dispatch(E::SetBorderPenColor(Some([0xC0, 0x00, 0x00])), cx);
        }
        Command::Editor(E::SetEditingMode(EditingMode::Editing)) => {
            dispatch(E::SetEditingMode(EditingMode::Suggesting), cx);
        }
        _ => {}
    }
}

fn prepare_for_command(rig: &RecordedShell, cx: &mut VisualTestContext, command: &Command) {
    prepare_for_command_on_view(&rig.view, cx, command);
}

fn is_table_command(command: &Command) -> bool {
    matches!(
        command,
        Command::Editor(
            EditorCommand::EditTable(_)
                | EditorCommand::OpenTableProperties
                | EditorCommand::ApplyBorderPen(_)
                | EditorCommand::SetCellBorders { .. }
                | EditorCommand::SetBorderPenStyle(_)
                | EditorCommand::SetBorderPenWidth(_)
                | EditorCommand::SetBorderPenColor(_)
        )
    )
}

#[derive(Clone, PartialEq, Debug)]
struct ShellSnapshot {
    revision: u64,
    selection: std::ops::Range<usize>,
    view_state: f_office_editor::contract::EditorViewState,
    has_copied_formatting: bool,
    host_actions: usize,
    saved: usize,
    picked_image: usize,
    quits: usize,
    clipboard: Option<String>,
    doc_focused: bool,
}

fn snapshot(rig: &RecordedShell, cx: &mut VisualTestContext) -> ShellSnapshot {
    let (revision, view_state, has_copied_formatting) = rig.view.read_with(cx, |view, _| {
        let s = view.session();
        (
            s.revision(),
            s.view_state().clone(),
            s.has_copied_formatting(),
        )
    });
    ShellSnapshot {
        revision,
        selection: selection(&rig.view, cx),
        view_state,
        has_copied_formatting,
        host_actions: rig.actions.borrow().len(),
        saved: rig.saved.get(),
        picked_image: rig.picked_image.get(),
        quits: rig.quits.get(),
        clipboard: cx.read_from_clipboard().and_then(|item| item.text()),
        doc_focused: cx.update(|window, cx| rig.view.read(cx).focus_handle(cx).is_focused(window)),
    }
}

/// Exhaustive "No Dead Controls" test: iterates EVERY row in `command_table::rows()` on the real
/// `EditorShell -> HostedView -> EditorView` stack and verifies that every command produces a real
/// observable effect. Also asserts dead `showFormattingMarks` is absent.
#[gpui::test]
fn every_command_table_row_has_real_observable_effect_in_shell(cx: &mut TestAppContext) {
    assert!(
        row_with_id("showFormattingMarks").is_none(),
        "dead View > Show non-printing characters must not be in command_table"
    );
    let prose_docx = plain(&["alpha beta gamma"]);
    let table_docx = built(&[
        EditorCommand::InsertTable { rows: 2, cols: 2 },
        typed("cell"),
    ]);
    let (fonts, face_count) = load_native_system_fonts();
    let (rig, cx) = open_recorded_shell(cx, &prose_docx, &fonts, face_count);

    for row in rows() {
        let docx = if is_table_command(&row.command) {
            &table_docx
        } else {
            &prose_docx
        };
        reset_shell_document(&rig, cx, docx, &fonts, face_count);
        if is_table_command(&row.command) {
            place_caret(&rig.view, cx, 1);
        } else {
            select(&rig.view, cx, 0, 5);
        }
        prepare_for_command(&rig, cx, &row.command);
        let before = snapshot(&rig, cx);
        run_shell_command(&rig.shell, cx, row.command.clone());
        let after = snapshot(&rig, cx);

        assert_ne!(
            before, after,
            "command row `{}` ({}) produced NO observable effect in real EditorShell!",
            row.id, row.label
        );
    }

    // Exercise the non-menu HostActions (OpenDocumentList, RenameDocument, ConnectAgent, OpenUrl)
    // and assert 100% coverage of `HostActionKind::ALL` across the full-capability host contract.
    for extra in [
        HostAction::OpenDocumentList,
        HostAction::RenameDocument {
            title: "Renamed Contract".to_owned(),
        },
        HostAction::ConnectAgent,
        HostAction::OpenUrl {
            url: "https://example.com".to_owned(),
        },
    ] {
        run_shell_command(&rig.shell, cx, Command::Host(extra));
    }
    let reached: HashSet<HostActionKind> =
        rig.actions.borrow().iter().map(HostAction::kind).collect();
    let missing: Vec<HostActionKind> = HostActionKind::ALL
        .into_iter()
        .filter(|kind| !reached.contains(kind))
        .collect();
    assert!(
        missing.is_empty(),
        "HostActionKind::ALL coverage gate failed on RecordingHost; unreached variants: {missing:?}"
    );
}

/// Exercises every right-click [`PageMenuItem`] (text selection, link, table) on the real
/// `EditorShell` stack, verifying both the document/host effect and `EditorShell` notification,
/// plus `Shift+F10` keyboard context menu trigger.
#[gpui::test]
fn every_page_menu_item_and_shift_f10_work_in_real_shell(cx: &mut TestAppContext) {
    // 1. Selection items including Delete + Shift+F10.
    let (rig, cx) = open_shell(cx, &plain(&["alpha beta"]));
    select(&rig.view, cx, 0, 5);
    let items = rig.view.read_with(cx, |view, _| view.page_menu());
    assert!(
        items
            .iter()
            .flatten()
            .any(|(item, enabled)| *item == PageMenuItem::Delete && *enabled),
        "Delete appears and is enabled in right-click menu when text is selected"
    );
    rig.take_shell_notifies();
    cx.update(|window, cx| {
        rig.view.update(cx, |view, cx| {
            view.run_page_menu_item(PageMenuItem::Delete, window, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(text(&rig.view, cx), " beta");
    assert!(
        rig.take_shell_notifies() > 0,
        "PageMenuItem::Delete notifies EditorShell"
    );

    // Shift+F10 opens the keyboard context menu on Windows/Linux (unbound on macOS).
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    if cfg!(target_os = "macos") {
        assert!(
            !rig.view.read_with(cx, |view, _| view.page_menu_open()),
            "Shift+F10 does not open the page context menu on macOS"
        );
    } else {
        assert!(
            rig.view.read_with(cx, |view, _| view.page_menu_open()),
            "Shift+F10 opens the page context menu"
        );
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(
            !rig.view.read_with(cx, |view, _| view.page_menu_open()),
            "Escape closes keyboard page context menu"
        );
    }

    // 2. Link menu items (OpenLink, CopyLink, EditLink, RemoveLink).
    let (fonts, face_count) = load_native_system_fonts();
    let (rig, cx) = open_recorded_shell(
        cx,
        &linked("click here", 0..5, "https://example.com"),
        &fonts,
        face_count,
    );
    place_caret(&rig.view, cx, 2);
    for item in [
        PageMenuItem::OpenLink("https://example.com".to_owned()),
        PageMenuItem::CopyLink,
        PageMenuItem::EditLink,
        PageMenuItem::RemoveLink,
    ] {
        let before = snapshot(&rig, cx);
        cx.update(|window, cx| {
            rig.view.update(cx, |view, cx| {
                view.run_page_menu_item(item.clone(), window, cx);
            });
        });
        cx.run_until_parked();
        let after = snapshot(&rig, cx);
        assert_ne!(before, after, "PageMenuItem::{item:?} had no effect");
    }

    // 3. Table menu items.
    let table_docx = built(&[
        EditorCommand::InsertTable { rows: 2, cols: 2 },
        typed("cell"),
    ]);
    for item in [
        PageMenuItem::InsertRowAbove,
        PageMenuItem::InsertRowBelow,
        PageMenuItem::InsertColumnLeft,
        PageMenuItem::InsertColumnRight,
        PageMenuItem::DeleteRow,
        PageMenuItem::DeleteColumn,
        PageMenuItem::DeleteTable,
        PageMenuItem::TableProperties,
    ] {
        let (rig, cx) = open_recorded_shell(cx, &table_docx, &fonts, face_count);
        place_caret(&rig.view, cx, 1);
        let before = snapshot(&rig, cx);
        cx.update(|window, cx| {
            rig.view.update(cx, |view, cx| {
                view.run_page_menu_item(item.clone(), window, cx);
            });
        });
        cx.run_until_parked();
        let after = snapshot(&rig, cx);
        assert_ne!(before, after, "PageMenuItem::{item:?} had no effect");
    }
}

/// Verifies the Windows/Linux and macOS Google Docs shortcut contract across `command_table`,
/// `editing_key`, `shortcut_sections`, `menu_matches`, and `key_bindings` (including browser
/// reservation filtering and keeping Paste out of GPUI's keymap for native browser paste).
#[gpui::test]
fn google_docs_win_and_mac_shortcut_contract(cx: &mut TestAppContext) {
    assert_eq!(
        row_with_id("increaseIndent").map(|r| r.keys),
        Some(&["secondary-]"][..])
    );
    assert_eq!(
        row_with_id("decreaseIndent").map(|r| r.keys),
        Some(&["secondary-["][..])
    );
    assert_eq!(
        row_with_id("increaseFontSize").map(|r| (&r.command, r.keys)),
        Some((
            &Command::Editor(EditorCommand::GrowFontOnePoint),
            &["secondary-shift-.", "secondary->"][..]
        ))
    );
    assert_eq!(
        row_with_id("decreaseFontSize").map(|r| (&r.command, r.keys)),
        Some((
            &Command::Editor(EditorCommand::ShrinkFontOnePoint),
            &["secondary-shift-,", "secondary-<"][..]
        ))
    );
    assert_eq!(
        row_with_id("paste").map(|r| (&r.command, r.keys, r.place.map(|p| p.menu))),
        Some((
            &Command::Paste(PasteKind::Formatted),
            &["secondary-v", "shift-insert"][..],
            Some(TopMenu::Edit)
        ))
    );
    assert_eq!(
        row_with_id("pasteWithoutFormatting").map(|r| (
            &r.command,
            r.keys,
            r.place.map(|p| p.menu)
        )),
        Some((
            &Command::Paste(PasteKind::TextOnly),
            &["secondary-shift-v"][..],
            Some(TopMenu::Edit)
        ))
    );

    // Paste must appear in Menu Search and Keyboard Shortcuts, yet NOT be bound in GPUI's keymap
    // so wasm32 browser paste events fire natively without permission prompts.
    let paste_matches = menu_matches("paste without", &|_| true);
    assert_eq!(paste_matches.len(), 1);
    assert_eq!(paste_matches[0].id.as_ref(), "pasteWithoutFormatting");

    let web_bindings = cx.update(|cx| {
        key_bindings(
            &|_| true,
            ChromeConfig::full_ref(),
            KeyHost {
                os: OperatingSystem::Mac,
                browser: true,
            },
            cx,
        )
        .expect("bindings build")
    });
    let cmd_v = Keystroke::parse("cmd-v").expect("cmd-v");
    let cmd_shift_v = Keystroke::parse("cmd-shift-v").expect("cmd-shift-v");
    let cmd_q = Keystroke::parse("cmd-q").expect("cmd-q");
    assert!(
        web_bindings.iter().all(|b| {
            b.keystrokes()
                .iter()
                .all(|k| k.inner() != &cmd_v && k.inner() != &cmd_shift_v && k.inner() != &cmd_q)
        }),
        "Command::Paste and Command::Quit must not register GPUI keymap bindings in the browser"
    );

    // Both Win/Linux and macOS shortcut dialogs include Navigation + Editing input shortcuts.
    for os in [OperatingSystem::Windows, OperatingSystem::Mac] {
        let host = KeyHost { os, browser: false };
        let sections = shortcut_sections("", host, &|_| true);
        let labels: Vec<String> = sections
            .iter()
            .flat_map(|(_, lines)| lines.iter().map(|l| l.label.to_string()))
            .collect();
        assert!(labels.contains(&"Paste".to_owned()), "Paste on {os:?}");
        assert!(
            labels.contains(&"Paste without formatting".to_owned()),
            "Paste without formatting on {os:?}"
        );
        assert!(
            labels.contains(&"Move by word".to_owned()),
            "Move by word on {os:?}"
        );
        assert!(
            labels.contains(&"Page up or down".to_owned()),
            "Page up or down on {os:?}"
        );
        if os == OperatingSystem::Mac {
            assert!(labels.contains(&"Delete to line start".to_owned()));
        } else {
            assert!(labels.contains(&"Open context menu".to_owned()));
        }
    }

    // Every INPUT_SHORTCUTS entry maps cleanly in `editing_key`.
    for entry in INPUT_SHORTCUTS {
        for key in entry.win_keys {
            let stroke = Keystroke::parse(key).expect("win key");
            assert!(editing_key(&stroke, false).is_some(), "win {key}");
        }
        for key in entry.mac_keys {
            let stroke = Keystroke::parse(key).expect("mac key");
            assert!(editing_key(&stroke, true).is_some(), "mac {key}");
        }
    }
    assert_eq!(
        editing_key(&Keystroke::parse("cmd-shift-v").unwrap(), true),
        Some(KeyAction::Paste(PasteKind::TextOnly))
    );
    assert_eq!(
        editing_key(&Keystroke::parse("alt-left").unwrap(), true),
        Some(KeyAction::Move {
            motion: CaretMove::WordLeft,
            extend: false
        })
    );

    // Every platform-resolved helper key maps to the exact same KeyAction on macOS and Win/Linux.
    for spec in [
        "secondary-v",
        "secondary-shift-v",
        "secondary-enter",
        "secondary-shift-enter",
        "secondary-home",
        "secondary-end",
    ] {
        let win_str = crate::support::secondary_key_for(spec, false);
        let mac_str = crate::support::secondary_key_for(spec, true);
        let win = Keystroke::parse_with_os(&win_str, gpui::OperatingSystem::Linux).unwrap();
        let mac = Keystroke::parse_with_os(&mac_str, gpui::OperatingSystem::Mac).unwrap();
        let win_action = editing_key(&win, false);
        assert!(win_action.is_some(), "win {spec}");
        assert_eq!(win_action, editing_key(&mac, true), "parity for {spec}");
    }
    for spec in [
        "word-left",
        "word-right",
        "word-up",
        "word-down",
        "word-shift-left",
        "word-shift-right",
        "word-backspace",
        "word-delete",
        "word-tab",
    ] {
        let win_str = crate::support::word_key_for(spec, false);
        let mac_str = crate::support::word_key_for(spec, true);
        let win = Keystroke::parse_with_os(&win_str, gpui::OperatingSystem::Linux).unwrap();
        let mac = Keystroke::parse_with_os(&mac_str, gpui::OperatingSystem::Mac).unwrap();
        let win_action = editing_key(&win, false);
        assert!(win_action.is_some(), "win {spec}");
        assert_eq!(win_action, editing_key(&mac, true), "parity for {spec}");
    }
}

/// Verifies the Phase 1 Google Docs UX quick wins end-to-end in the real `EditorShell`:
/// - #1 table border pen immediate-apply
/// - #7 PageUp / PageDown & Shift+PageDown
/// - #10 single-click Text Color & Highlight palettes
/// - #18 Find bar prefill from selection & Find -> Replace toggle button
/// - #20 Link popover Escape restores prior collapsed caret
/// - #21 Ruler hover resize cursor & tooltip
#[gpui::test]
fn google_docs_ux_quick_wins_in_real_shell(cx: &mut TestAppContext) {
    // #1: Table border pen settings immediately apply to selected cell(s) (document revision bumps).
    let table_docx = built(&[
        EditorCommand::InsertTable { rows: 2, cols: 2 },
        typed("cell"),
    ]);
    let (rig, cx) = open_shell(cx, &table_docx);
    place_caret(&rig.view, cx, 1);
    let rev0 = rig.view.read_with(cx, |v, _| v.session().revision());
    run_shell_command(
        &rig.shell,
        cx,
        Command::Editor(EditorCommand::SetBorderPenColor(Some([0xC0, 0x00, 0x00]))),
    );
    let rev1 = rig.view.read_with(cx, |v, _| v.session().revision());
    assert!(
        rev1 > rev0,
        "picking border color inside a table immediately updates table borders"
    );

    // #10: Clicking Text Color opens palette directly without mutating text color to red.
    let (rig, cx) = open_shell(cx, &plain(&["alpha beta gamma"]));
    select(&rig.view, cx, 0, 5);
    let rev_before_color = rig.view.read_with(cx, |v, _| v.session().revision());
    let color_group = cx
        .debug_bounds(ToolbarGroup::Color.selector())
        .expect("color group visible");
    cx.simulate_click(
        point(color_group.left() + px(14.0), color_group.center().y),
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(
        rig.shell.read_with(cx, |s, _| s.toolbar_popover_open()),
        "single-click on Text Color opens the palette"
    );
    assert_eq!(
        rig.view.read_with(cx, |v, _| v.session().revision()),
        rev_before_color,
        "clicking Text Color must not immediately turn text red before a swatch is picked"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // #18: Find prefills selected word and exposes the Replace toggle button.
    select(&rig.view, cx, 6, 10);
    run_shell_command(&rig.shell, cx, Command::Editor(EditorCommand::OpenFind));
    assert_eq!(
        rig.shell.read_with(cx, |s, cx| s.state(cx).find.matches),
        1,
        "opening Find with 'beta' selected prefills the query and finds 1 match"
    );
    let replace_btn = cx
        .debug_bounds("find-open-replace")
        .expect("Find bar shows Replace toggle button");
    cx.simulate_click(replace_btn.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        rig.shell
            .read_with(cx, |s, cx| s.state(cx).view.active_dialog),
        Some(UiDialog::FindAndReplace),
        "clicking Replace on the Find bar expands into Find and Replace"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // #20: Link popover Escape restores prior collapsed caret instead of leaving word selected.
    place_caret(&rig.view, cx, 2);
    assert_eq!(selection(&rig.view, cx), 2..2);
    run_shell_command(
        &rig.shell,
        cx,
        Command::Editor(EditorCommand::OpenLinkPopover),
    );
    assert_eq!(
        selection(&rig.view, cx),
        0..5,
        "opening Link popover auto-selects the word around the caret"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(
        selection(&rig.view, cx),
        2..2,
        "canceling Link popover with Escape restores the collapsed caret"
    );

    // #21: Ruler hover over left margin sets ResizeLeftRight cursor and shows tooltip.
    let h_ruler = cx
        .debug_bounds("ruler-horizontal")
        .expect("horizontal ruler visible");
    let margin_x = rig.shell.read_with(cx, |shell, cx| {
        let g = shell.state(cx).ruler;
        h_ruler.left() + px(g.x_of(g.margins.left))
    });
    cx.simulate_mouse_move(
        point(margin_x, h_ruler.top() + px(14.0)),
        None,
        Modifiers::none(),
    );
    cx.run_until_parked();
    let hovered = rig.shell.read_with(cx, |s, _| s.hovered_ruler_handle());
    assert!(
        matches!(hovered, Some(Handle::Hanging | Handle::LeftMargin)),
        "hovering at left margin hits margin/indent handle, got {hovered:?}"
    );
    assert_eq!(hovered.unwrap().cursor(), CursorStyle::ResizeLeftRight);
    assert!(
        cx.debug_bounds("ruler-tooltip").is_some(),
        "hovering a ruler handle renders the ruler tooltip"
    );

    // #7: PageDown moves caret down on a tall multi-line document, and Shift+PageDown extends.
    let lines: Vec<String> = (0..80)
        .map(|i| format!("Line {i:02} sample text"))
        .collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (rig, cx) = open_shell(cx, &plain(&refs));
    place_caret(&rig.view, cx, 0);
    cx.simulate_keystrokes("pagedown");
    cx.run_until_parked();
    let after_pgdn = selection(&rig.view, cx);
    assert!(
        after_pgdn.start > 100 && after_pgdn.start == after_pgdn.end,
        "PageDown moves collapsed caret down by a viewport: {after_pgdn:?}"
    );
    cx.simulate_keystrokes("shift-pagedown");
    cx.run_until_parked();
    let after_shift_pgdn = selection(&rig.view, cx);
    assert!(
        after_shift_pgdn.end > after_pgdn.start && after_shift_pgdn.start == after_pgdn.start,
        "Shift+PageDown extends selection downward: {after_shift_pgdn:?}"
    );
}

#[derive(Clone, PartialEq, Debug)]
struct DesktopShellSnapshot {
    revision: u64,
    sync_status: SyncStatus,
    selection: std::ops::Range<usize>,
    view_state: f_office_editor::contract::EditorViewState,
    has_copied_formatting: bool,
    clipboard: Option<String>,
    doc_focused: bool,
    open_docx_calls: usize,
    compare_docx_calls: usize,
    insert_image_calls: usize,
    save_paths: usize,
    opened_urls: usize,
    printed: usize,
    update_checks: usize,
    windows: usize,
    pending_prompt: bool,
    about_dialog_open: bool,
}

fn desktop_snapshot(
    rig: &crate::desktop_rig::DesktopRig,
    cx: &mut VisualTestContext,
) -> DesktopShellSnapshot {
    let (revision, view_state, has_copied_formatting) = rig.view.read_with(cx, |view, _| {
        let s = view.session();
        (
            s.revision(),
            s.view_state().clone(),
            s.has_copied_formatting(),
        )
    });
    let sync_status = rig.hosted.read_with(cx, |h, _| h.host().sync_status());
    let about_dialog_open = rig
        .shell
        .read_with(cx, |shell, _| shell.about_dialog_open());
    let plat = rig.platform.snapshot();
    DesktopShellSnapshot {
        revision,
        sync_status,
        selection: selection(&rig.view, cx),
        view_state,
        has_copied_formatting,
        clipboard: cx.read_from_clipboard().and_then(|item| item.text()),
        doc_focused: cx.update(|window, cx| rig.view.read(cx).focus_handle(cx).is_focused(window)),
        open_docx_calls: plat.open_docx_calls,
        compare_docx_calls: plat.compare_docx_calls,
        insert_image_calls: plat.insert_image_calls,
        save_paths: plat.save_paths.len(),
        opened_urls: plat.opened_urls.len(),
        printed: plat.printed.len(),
        update_checks: plat.update_checks.len(),
        windows: cx.windows().len(),
        pending_prompt: cx.has_pending_prompt(),
        about_dialog_open,
    }
}

/// Mandatory 100% desktop coverage gate on the real `EditorShell -> HostedView<DesktopHost> ->
/// EditorView` stack under macOS desktop `KeyHost` + `TempDesktopPlatform`.
///
/// Fails CI immediately if a new desktop-supported `command_table::rows()` entry, a new
/// `HostActionKind` variant, or a new desktop custom menu item is added without being reached.
#[gpui::test]
fn desktop_macos_command_contract_and_100_percent_coverage_gate(cx: &mut TestAppContext) {
    let prose_docx = plain(&["alpha beta gamma"]);
    let table_docx = built(&[
        EditorCommand::InsertTable { rows: 2, cols: 2 },
        typed("cell"),
    ]);
    let checker = PackageCheck::of(Target::default()).expect("default target package check");
    let (rig, cx) = open_desktop_rig(
        cx,
        "desktop-contract-mac",
        OperatingSystem::Mac,
        &prose_docx,
    );

    assert!(
        cx.debug_bounds("unified-titlebar").is_some(),
        "macOS desktop must render the unified title bar"
    );
    assert!(
        cx.debug_bounds("unified-menu-bar").is_none(),
        "macOS desktop must omit the in-window menu bar row when native menus are active"
    );

    let desktop_caps = rig.hosted.read_with(cx, |h, _| h.host().capabilities());
    let mut reached_command_ids: BTreeSet<String> = BTreeSet::new();
    let mut reached_host_actions: HashSet<HostActionKind> = HashSet::new();
    let mut reached_custom_ids: BTreeSet<String> = BTreeSet::new();

    // 1. Every desktop-supported `command_table::rows()` entry on real DesktopHost.
    for row in rows() {
        if row.id == "hideMenus" {
            // `ToggleCompactChrome` is intentionally disabled on macOS desktop (`menu_bar == false`);
            // covered by `desktop_linux_unified_titlebar_and_compact_chrome_contract`.
            continue;
        }
        if let Command::Host(ref action) = row.command
            && !desktop_caps.supports(action.kind())
        {
            continue;
        }

        let docx = if is_table_command(&row.command) {
            &table_docx
        } else {
            &prose_docx
        };
        rig.reset_document(cx, docx);
        if is_table_command(&row.command) {
            place_caret(&rig.view, cx, 1);
        } else {
            select(&rig.view, cx, 0, 5);
        }
        prepare_for_command_on_view(&rig.view, cx, &row.command);

        // SaveNow, CloseDocument, and Quit need a dirty document so SaveNow clears `modified`
        // and CloseDocument/Quit exercise the real Save / Don't Save / Cancel guard prompt.
        let needs_dirty_guard = matches!(
            row.command,
            Command::Host(HostAction::CloseDocument) | Command::Quit
        );
        if needs_dirty_guard || matches!(row.command, Command::Editor(EditorCommand::SaveNow)) {
            rig.view.update(cx, |v, cx| {
                let _ = v.dispatch(EditorCommand::InsertText("!".to_owned()), cx);
            });
            rig.drain(cx);
        }

        let before = desktop_snapshot(&rig, cx);
        let save_count_before = rig.platform.snapshot().save_paths.len();
        cx.update(|window, cx| {
            rig.shell
                .update(cx, |shell, cx| shell.run(row.command.clone(), window, cx));
        });
        rig.drain(cx);
        let after = desktop_snapshot(&rig, cx);

        assert_ne!(
            before, after,
            "desktop command `{}` ({}) produced NO observable effect on real DesktopHost",
            row.id, row.label
        );

        // Verify export payloads actually landed on disk cleanly.
        if matches!(
            row.command,
            Command::Host(
                HostAction::DownloadDocx
                    | HostAction::ExportDocx
                    | HostAction::ExportPdf
                    | HostAction::ExportText
                    | HostAction::ExportMarkdown
            )
        ) {
            let plat = rig.platform.snapshot();
            assert!(
                plat.save_paths.len() > save_count_before,
                "export `{}` must prompt for a save path",
                row.id
            );
            let saved_path = plat
                .save_paths
                .last()
                .and_then(Option::as_ref)
                .expect("TempDesktopPlatform returned save path");
            let bytes = std::fs::read(saved_path).unwrap_or_else(|err| {
                panic!(
                    "export `{}` did not write {}: {err}",
                    row.id,
                    saved_path.display()
                )
            });
            assert!(!bytes.is_empty(), "export `{}` wrote empty file", row.id);
            match row.command {
                Command::Host(HostAction::ExportPdf) => {
                    assert!(bytes.starts_with(b"%PDF-"), "PDF export header");
                }
                Command::Host(HostAction::DownloadDocx | HostAction::ExportDocx) => {
                    rig.assert_valid_docx_file(saved_path, &checker, row.id.as_ref());
                }
                _ => {}
            }
        }

        if needs_dirty_guard {
            assert!(
                cx.has_pending_prompt(),
                "`{}` must open the unsaved-changes guard prompt",
                row.id
            );
            assert_eq!(rig.dismiss_prompts(cx, "Cancel"), 1);
            assert!(
                cx.windows().contains(&rig.main_window),
                "cancelling `{}` guard must keep the main window open",
                row.id
            );
        } else if matches!(row.command, Command::Host(HostAction::About)) {
            assert!(
                rig.shell
                    .read_with(cx, |shell, _| shell.about_dialog_open()),
                "About must open the in-app About & Updates dialog"
            );
            cx.simulate_keystrokes("escape");
            rig.drain(cx);
            assert!(
                !rig.shell
                    .read_with(cx, |shell, _| shell.about_dialog_open()),
                "Escape must close the in-app About & Updates dialog"
            );
        }
        let _ = rig.dismiss_prompts(cx, "OK");
        let _ = rig.close_extra_windows(cx);

        reached_command_ids.insert(row.id.to_string());
        if let Command::Host(ref action) = row.command {
            reached_host_actions.insert(action.kind());
        }
    }

    // 2. Header title box: click + type + Escape cancels; click + type + Enter renames on disk
    //    and schedules deferred macOS native menu refresh without a double-lease panic.
    rig.reset_document(cx, &prose_docx);
    let initial_title = rig.current_title(cx);
    let title_bounds = cx.debug_bounds("title").expect("title box visible");
    cx.simulate_click(title_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    cx.simulate_input("discarded-title");
    cx.simulate_keystrokes("escape");
    rig.drain(cx);
    assert_eq!(
        rig.current_title(cx),
        initial_title,
        "Escape in title box must cancel rename"
    );

    let title_bounds = cx.debug_bounds("title").expect("title box visible");
    cx.simulate_click(title_bounds.center(), Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes(&secondary_key("secondary-a"));
    cx.simulate_input("contract-renamed");
    cx.simulate_keystrokes("enter");
    rig.drain(cx);
    assert_eq!(
        rig.current_title(cx),
        "contract-renamed",
        "Enter in title box must commit HostAction::RenameDocument"
    );
    let renamed_path = rig.current_path(cx).expect("renamed document has path");
    assert!(
        renamed_path.is_file(),
        "renamed file must exist on disk at {}",
        renamed_path.display()
    );
    reached_host_actions.insert(HostActionKind::RenameDocument);

    // 3. Unified title bar buttons: Open, Save, Print, AutoSave toggle + debounce flush, Folder,
    //    Theme.
    let open_before = rig.platform.snapshot().open_docx_calls;
    let open_btn = cx
        .debug_bounds("titlebar-open")
        .expect("titlebar-open visible");
    cx.simulate_click(open_btn.center(), Modifiers::none());
    rig.drain(cx);
    assert_eq!(rig.platform.snapshot().open_docx_calls, open_before + 1);
    assert!(
        rig.close_extra_windows(cx) >= 1,
        "titlebar-open must open the picked DOCX in a desktop window"
    );

    // Edit and save via titlebar-save.
    rig.view.update(cx, |v, cx| {
        let _ = v.dispatch(EditorCommand::InsertText(" saved-via-btn".to_owned()), cx);
    });
    rig.drain(cx);
    let save_btn = cx
        .debug_bounds("titlebar-save")
        .expect("titlebar-save visible");
    cx.simulate_click(save_btn.center(), Modifiers::none());
    rig.drain(cx);
    let current_path = rig.current_path(cx).expect("active path after save");
    rig.assert_valid_docx_file(&current_path, &checker, "titlebar-save");

    // Print via titlebar-print.
    let printed_before = rig.platform.snapshot().printed.len();
    let print_btn = cx
        .debug_bounds("titlebar-print")
        .expect("titlebar-print visible");
    cx.simulate_click(print_btn.center(), Modifiers::none());
    rig.drain(cx);
    assert_eq!(rig.platform.snapshot().printed.len(), printed_before + 1);

    // Local AutoSave switch: default OFF -> click ON -> edit -> advance debounce timer -> saved ->
    // click OFF.
    assert_eq!(
        rig.hosted.read_with(cx, |h, _| h.auto_save_enabled()),
        Some(false)
    );
    let autosave_bounds = cx
        .debug_bounds("header-autosave")
        .expect("header-autosave visible");
    let switch_pt = point(
        autosave_bounds.right() - px(14.0),
        autosave_bounds.center().y,
    );
    cx.simulate_click(switch_pt, Modifiers::none());
    rig.drain(cx);
    assert_eq!(
        rig.hosted.read_with(cx, |h, _| h.auto_save_enabled()),
        Some(true),
        "clicking AutoSave switch turns local AutoSave ON"
    );
    rig.view.update(cx, |v, cx| {
        let _ = v.dispatch(EditorCommand::InsertText(" autosaved".to_owned()), cx);
    });
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(Duration::from_millis(1600));
    rig.drain(cx);
    rig.assert_valid_docx_file(&current_path, &checker, "autosave-debounce");
    cx.simulate_click(switch_pt, Modifiers::none());
    rig.drain(cx);
    assert_eq!(
        rig.hosted.read_with(cx, |h, _| h.auto_save_enabled()),
        Some(false),
        "clicking AutoSave switch again turns local AutoSave OFF"
    );

    // Header Folder button (`HostAction::OpenDocumentList`) -> in-app Documents panel actions.
    rig.seed_recent_other();
    let files_btn = cx
        .debug_bounds("header-files")
        .expect("header-files visible");
    cx.simulate_click(files_btn.center(), Modifiers::none());
    rig.drain(cx);
    assert!(
        rig.shell.read_with(cx, |s, _| s.documents_panel_open()),
        "header-files must open the in-app Documents panel"
    );
    reached_host_actions.insert(HostActionKind::OpenDocumentList);

    // Switch to Files tab (in-UI local folder explorer), drill into a subfolder, go back up,
    // open a file from Files, and switch back to Recent.
    let nested_dir = rig.platform.root_dir().join("sub-folder");
    std::fs::create_dir_all(&nested_dir).expect("nested folder");
    let nested_doc = nested_dir.join("nested.docx");
    std::fs::copy(&rig.other_path, &nested_doc).expect("copy docx into nested folder");

    let files_tab = cx
        .debug_bounds("documents-tab-files")
        .expect("Files tab visible");
    cx.simulate_click(files_tab.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("documents-files-pane").is_some());
    assert!(cx.debug_bounds("documents-breadcrumbs").is_some());
    let subfolder_row = cx
        .debug_bounds("documents-folder-row-0")
        .expect("subfolder visible in Files explorer");
    cx.simulate_click(subfolder_row.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("documents-file-row-0").is_some());
    let up_btn = cx
        .debug_bounds("documents-folder-up")
        .expect("folder up button visible");
    cx.simulate_click(up_btn.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("documents-folder-row-0").is_some());
    let recent_tab = cx
        .debug_bounds("documents-tab-recent")
        .expect("Recent tab visible");
    cx.simulate_click(recent_tab.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("documents-recent-list").is_some());

    // Open a recent document row -> opens child window and closes panel.
    let row0 = cx
        .debug_bounds("documents-recent-row-0")
        .expect("recent row 0 visible");
    cx.simulate_click(row0.center(), Modifiers::none());
    rig.drain(cx);
    assert!(!rig.shell.read_with(cx, |s, _| s.documents_panel_open()));
    let _ = rig.close_extra_windows(cx);

    // Reopen panel -> remove one recent entry without deleting disk file -> Clear recent -> Escape.
    rig.seed_recent_other();
    let files_btn = cx
        .debug_bounds("header-files")
        .expect("header-files visible");
    cx.simulate_click(files_btn.center(), Modifiers::none());
    cx.run_until_parked();
    let remove0 = cx
        .debug_bounds("documents-recent-remove-0")
        .expect("remove button visible");
    cx.simulate_click(remove0.center(), Modifiers::none());
    rig.drain(cx);
    assert!(
        rig.other_path.is_file(),
        "removing from recent files must never delete the file on disk"
    );
    if let Some(clear_btn) = cx.debug_bounds("documents-clear-recent") {
        cx.simulate_click(clear_btn.center(), Modifiers::none());
        rig.drain(cx);
    }
    assert!(cx.debug_bounds("documents-empty").is_some());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!rig.shell.read_with(cx, |s, _| s.documents_panel_open()));

    // Header Theme button opens & Escape dismisses cleanly.
    let theme_btn = cx
        .debug_bounds("header-theme")
        .expect("header-theme visible");
    cx.simulate_click(theme_btn.center(), Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // 4. `File -> Open Recent` actions (`OpenRecentFile`, `ClearRecentFiles`).
    rig.seed_recent_other();
    let other_str = SharedString::from(rig.other_path.to_string_lossy().into_owned());
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(OpenRecentFile(other_str)), cx);
    });
    rig.drain(cx);
    assert!(
        rig.close_extra_windows(cx) >= 1,
        "OpenRecentFile action must open the target recent document"
    );
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(ClearRecentFiles), cx);
    });
    rig.drain(cx);
    assert!(
        rig.hosted
            .read_with(cx, |h, _| h.recent_documents().is_empty()),
        "ClearRecentFiles action must empty recent documents"
    );

    // 5. Desktop custom menu items: Compare documents… and Check for updates…
    let compare_before = rig.platform.snapshot().compare_docx_calls;
    cx.update(|window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                Command::Custom(SharedString::from(COMPARE_DOCUMENTS_ITEM_ID)),
                window,
                cx,
            );
        });
    });
    rig.drain(cx);
    assert_eq!(
        rig.platform.snapshot().compare_docx_calls,
        compare_before + 1
    );
    assert!(
        rig.close_extra_windows(cx) >= 1,
        "Compare documents… must open a redline child window"
    );
    reached_custom_ids.insert(COMPARE_DOCUMENTS_ITEM_ID.to_owned());

    let updates_before = rig.platform.snapshot().update_checks.len();
    cx.update(|window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                Command::Custom(SharedString::from(CHECK_FOR_UPDATES_ITEM_ID)),
                window,
                cx,
            );
        });
    });
    rig.drain(cx);
    assert_eq!(
        rig.platform.snapshot().update_checks.len(),
        updates_before + 1
    );
    assert!(
        rig.shell
            .read_with(cx, |shell, _| shell.about_dialog_open()),
        "Check for updates must open the in-app About & Updates dialog"
    );
    assert!(
        cx.update(|_, cx| {
            matches!(
                cx.global::<DesktopUpdateGlobal>().status(),
                UpdateStatus::UpToDate
            )
        }),
        "Up-to-date update status recorded"
    );
    cx.simulate_keystrokes("escape");
    rig.drain(cx);

    // Also verify package-manager-managed update path via TempDesktopPlatform.
    rig.platform
        .set_update_behavior(TempUpdateBehavior::ManagedByPackageManager {
            manager: "apt",
            upgrade_command: "sudo apt update && sudo apt upgrade f-office",
            binary: std::path::PathBuf::from("/usr/libexec/f-office-desktop"),
            latest_version: Some("99.0.0".to_owned()),
            notes: "- Package update".to_owned(),
        });
    cx.update(|window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                Command::Custom(SharedString::from(CHECK_FOR_UPDATES_ITEM_ID)),
                window,
                cx,
            );
        });
    });
    rig.drain(cx);
    assert!(
        rig.shell
            .read_with(cx, |shell, _| shell.about_dialog_open()),
        "Managed apt update check must open the in-app About & Updates dialog"
    );
    assert!(
        cx.update(|_, cx| {
            matches!(
                cx.global::<DesktopUpdateGlobal>().status(),
                UpdateStatus::ManagedByPackageManager { manager, .. } if manager.as_ref() == "apt"
            )
        }),
        "Managed apt update status recorded"
    );
    cx.simulate_keystrokes("escape");
    rig.drain(cx);
    rig.platform
        .set_update_behavior(TempUpdateBehavior::UpToDate);
    reached_custom_ids.insert(CHECK_FOR_UPDATES_ITEM_ID.to_owned());

    // Also verify What's New custom menu item opens the About & Updates dialog.
    cx.update(|window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                Command::Custom(SharedString::from(WHATS_NEW_ITEM_ID)),
                window,
                cx,
            );
        });
    });
    rig.drain(cx);
    assert!(
        rig.shell
            .read_with(cx, |shell, _| shell.about_dialog_open()),
        "What's New must open the in-app About & Updates dialog"
    );
    cx.simulate_keystrokes("escape");
    rig.drain(cx);
    assert!(
        !rig.shell
            .read_with(cx, |shell, _| shell.about_dialog_open()),
        "Escape must close the What's New dialog"
    );
    reached_custom_ids.insert(WHATS_NEW_ITEM_ID.to_owned());

    // Save to Drive on an app without the account keeps the document a file of this computer
    // and opens no window.
    cx.update(|window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                Command::Custom(SharedString::from(SAVE_TO_DRIVE_ITEM_ID)),
                window,
                cx,
            );
        });
    });
    rig.drain(cx);
    assert!(matches!(
        rig.hosted.read_with(cx, |h, _| h.host().sync_status()),
        SyncStatus::Local { .. }
    ));
    assert_eq!(rig.close_extra_windows(cx), 0);
    reached_custom_ids.insert(SAVE_TO_DRIVE_ITEM_ID.to_owned());

    // 6. `HostAction::OpenUrl` via hyperlink PageMenuItem::OpenLink.
    rig.reset_document(cx, &linked("click here", 0..5, "https://example.com"));
    place_caret(&rig.view, cx, 2);
    let urls_before = rig.platform.snapshot().opened_urls.len();
    cx.update(|window, cx| {
        rig.view.update(cx, |view, cx| {
            view.run_page_menu_item(
                PageMenuItem::OpenLink("https://example.com".to_owned()),
                window,
                cx,
            );
        });
    });
    rig.drain(cx);
    let plat = rig.platform.snapshot();
    assert_eq!(plat.opened_urls.len(), urls_before + 1);
    assert_eq!(
        plat.opened_urls.last().map(String::as_str),
        Some("https://example.com")
    );
    reached_host_actions.insert(HostActionKind::OpenUrl);

    // 6b. `ConnectAgent`: desktop supports the in-app Connect Agent popover; verify opening via
    //     `EditorShell::run` and dismissing cleanly with `Escape`.
    assert!(desktop_caps.supports(HostActionKind::ConnectAgent));
    cx.update(|window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(Command::Host(HostAction::ConnectAgent), window, cx);
        });
    });
    rig.drain(cx);
    assert!(
        rig.shell
            .read_with(cx, |shell, _| shell.connect_agent_popover_open()),
        "ConnectAgent should open the desktop Connect Agent popover"
    );
    cx.simulate_keystrokes("escape");
    rig.drain(cx);
    assert!(
        !rig.shell
            .read_with(cx, |shell, _| shell.connect_agent_popover_open()),
        "Escape should dismiss the desktop Connect Agent popover"
    );
    reached_host_actions.insert(HostActionKind::ConnectAgent);

    // 7. Non-desktop HostActions (`Share`, `MoveToTrash`): verify capability is false and direct
    //    dispatch is a safe non-panicking no-op.
    for action in [HostAction::Share, HostAction::MoveToTrash] {
        assert!(!desktop_caps.supports(action.kind()));
        cx.update(|window, cx| {
            rig.hosted.update(cx, |hosted, cx| {
                hosted.host_action(action, window, cx);
            });
        });
        rig.drain(cx);
    }

    // 8. MANDATORY 100% RUNTIME COVERAGE GATE:
    //    - Every desktop-supported `command_table::rows()` ID (except Linux-only `hideMenus`)
    //    - Every desktop-supported `HostActionKind::ALL` variant
    //    - Every custom item registered in `DesktopHost::chrome_config()`
    let missing_rows: Vec<&str> = rows()
        .iter()
        .filter(|row| row.id != "hideMenus")
        .filter(|row| match &row.command {
            Command::Host(action) => desktop_caps.supports(action.kind()),
            _ => true,
        })
        .filter(|row| !reached_command_ids.contains(row.id.as_ref()))
        .map(|row| row.id.as_ref())
        .collect();
    assert!(
        missing_rows.is_empty(),
        "Desktop command_table 100% coverage gate failed; unreached command IDs: {missing_rows:?}"
    );

    let missing_host_actions: Vec<HostActionKind> = HostActionKind::ALL
        .into_iter()
        .filter(|kind| desktop_caps.supports(*kind) && !reached_host_actions.contains(kind))
        .collect();
    assert!(
        missing_host_actions.is_empty(),
        "Desktop HostActionKind::ALL 100% coverage gate failed; unreached desktop variants: {missing_host_actions:?}"
    );

    let registered_custom: Vec<String> = rig.hosted.read_with(cx, |h, _| {
        h.chrome_config()
            .custom_items()
            .iter()
            .map(|item| item.id.to_string())
            .collect()
    });
    let missing_custom: Vec<&str> = registered_custom
        .iter()
        .filter(|id| !reached_custom_ids.contains(id.as_str()))
        .map(String::as_str)
        .collect();
    assert!(
        missing_custom.is_empty(),
        "Desktop custom menu item 100% coverage gate failed; unreached custom IDs: {missing_custom:?}"
    );
}

/// Verifies Linux desktop unified title bar + slim menu bar row + `ToggleCompactChrome`
/// (`hideMenus`), completing 100% `command_table::rows()` coverage across macOS + Linux desktop.
#[gpui::test]
fn desktop_linux_unified_titlebar_and_compact_chrome_contract(cx: &mut TestAppContext) {
    let (rig, cx) = open_desktop_rig(
        cx,
        "desktop-contract-linux",
        OperatingSystem::Linux,
        &plain(&["Linux desktop menu bar"]),
    );
    assert!(
        cx.debug_bounds("unified-titlebar").is_some(),
        "Linux desktop must render unified title bar"
    );
    assert!(
        cx.debug_bounds("unified-menu-bar").is_some(),
        "Linux desktop must render slim menu bar below unified title bar"
    );
    cx.update(|window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                Command::Editor(EditorCommand::ToggleCompactChrome),
                window,
                cx,
            );
        });
    });
    rig.drain(cx);
    assert!(
        cx.debug_bounds("unified-titlebar").is_some(),
        "compact chrome on Linux must NEVER hide the window title bar"
    );
    assert!(
        cx.debug_bounds("unified-menu-bar").is_none(),
        "compact chrome on Linux must collapse the slim menu bar row"
    );
    cx.update(|window, cx| {
        rig.shell.update(cx, |shell, cx| {
            shell.run(
                Command::Editor(EditorCommand::ToggleCompactChrome),
                window,
                cx,
            );
        });
    });
    rig.drain(cx);
    assert!(
        cx.debug_bounds("unified-menu-bar").is_some(),
        "toggling compact chrome again restores the slim menu bar row"
    );
}
