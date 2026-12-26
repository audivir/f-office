//! Deterministic, seed-reproducible randomized stateful click-and-key fuzzer on the real mounted
//! `EditorShell -> HostedView -> EditorView` stack.
//!
//! Drives realistic mixed user workflows (typing, editing/navigation keys, Shift-selections,
//! single/double/triple clicks and drag selections, toolbar clicks, menu commands, right-click
//! `PageMenuItem` actions, `Shift+F10`, dialogs/popovers + `Escape`, zoom, table-cell `Tab`,
//! undo/redo, copy/cut/paste) from 5 varied initial document archetypes.
//!
//! Asserts strict invariants on EVERY tick:
//! - zero panics or GPUI re-entrancy errors
//! - same-tick chrome sync (`EditorShell::state` agrees with `EditorView` & `EditorSession`)
//! - valid UTF-8 & paragraph-boundary caret/selection invariants
//! - `PackageCheck` (0 findings) + DOCX save -> reopen text parity at checkpoints and end
//! - full undo -> redo roundtrip stability
//!
//! Default test (`real_shell_stateful_fuzzer_default_sweep`) runs 25 deterministic seeds x 50
//! steps (~2-3 s). Deep sweep (`real_shell_stateful_fuzzer_deep_sweep`, `#[ignore]`) is
//! configurable via `SHELL_FUZZ_SEEDS` (default 100) and `SHELL_FUZZ_STEPS` (default 150).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use f_office_docx::Target;
use f_office_docx::package_check::PackageCheck;
use f_office_editor::chrome::command::Command;
use f_office_editor::chrome::command_table::{ClearRecentFiles, OpenRecentFile, TopMenu};
use f_office_editor::chrome::toolbar::ToolbarGroup;
use f_office_editor::chrome::{ChromeTarget as _, EditorShell, bind_keys};
use f_office_editor::clipboard::PasteKind;
use f_office_editor::contract::{
    Alignment, BorderStyle, BuiltInStyle, CellBorderSides, DashStyle, DocHost as _, EditorCommand,
    FindQuery, HighlightColor, HostAction, HostActionKind, LineSpacingPreset, LineStyle,
    MeasurementUnit, NullHost, TableEdit, ThemeMode, ZoomLevel,
};
use f_office_editor::doc::load_native_system_fonts;
use f_office_editor::host::desktop::redline::COMPARE_DOCUMENTS_ITEM_ID;
use f_office_editor::host::desktop::updater::CHECK_FOR_UPDATES_ITEM_ID;
use f_office_editor::host::{HostedView, font_families, hosted_view, open_document};
use f_office_editor::view::{EditorView, PageMenuItem};
use f_office_fonts::FontDb;
use gpui::{
    ClipboardItem, Entity, Focusable as _, Modifiers, MouseButton, OperatingSystem, Pixels, Point,
    ScrollDelta, ScrollEvent, SharedString, TestAppContext, TouchPhase, VisualTestContext, point,
    px, size,
};

use crate::desktop_rig::{DesktopRig, open_desktop_rig};
use crate::support::{
    built, linked, plain, reset_hosted_document, secondary_key, selection, text, typed,
    verify_docx_package, word_key,
};

/// Tiny deterministic SplitMix64 PRNG (zero external dependencies, 100% reproducible by seed).
#[derive(Clone, Debug)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_add(0x9E37_79B9_7F4A_7C15))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % bound
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.usize(items.len())]
    }
}

#[derive(Clone, Copy, Debug)]
enum InitialDoc {
    Empty,
    Prose,
    NestedLists,
    Table,
    MixedFormat,
}

impl InitialDoc {
    const ALL: [Self; 5] = [
        Self::Empty,
        Self::Prose,
        Self::NestedLists,
        Self::Table,
        Self::MixedFormat,
    ];

    fn build(self) -> Vec<u8> {
        match self {
            Self::Empty => plain(&[""]),
            Self::Prose => plain(&[
                "First alpha, beta gamma.",
                "Second delta epsilon.",
                "Third zeta eta theta.",
                "Fourth iota kappa.",
            ]),
            Self::NestedLists => built(&[
                typed("Item one"),
                EditorCommand::ToggleBulletedList,
                EditorCommand::SplitParagraph,
                EditorCommand::IncreaseIndent,
                typed("Nested child"),
                EditorCommand::SplitParagraph,
                EditorCommand::DecreaseIndent,
                typed("Item two"),
                EditorCommand::SplitParagraph,
                EditorCommand::ToggleNumberedList,
                typed("Numbered one"),
            ]),
            Self::Table => built(&[
                typed("Before table"),
                EditorCommand::SplitParagraph,
                EditorCommand::InsertTable { rows: 2, cols: 2 },
                typed("R1C1"),
                EditorCommand::InsertTab,
                typed("R1C2"),
                EditorCommand::InsertTab,
                typed("R2C1"),
                EditorCommand::InsertTab,
                typed("R2C2"),
            ]),
            Self::MixedFormat => {
                let mut base = linked("Visit example site now", 6..13, "https://example.com");
                // Add a styled heading + formatted prose paragraph in a session.
                let mut session = f_office_editor::contract::EditorSession::from_docx_bytes(&base)
                    .expect("open linked");
                let _ = session.dispatch(EditorCommand::SelectAll);
                let _ = session.dispatch(EditorCommand::ToggleBold);
                let _ = session.dispatch(EditorCommand::SplitParagraph);
                let _ = session.dispatch(EditorCommand::ApplyStyle(BuiltInStyle::Heading(1)));
                let _ = session.dispatch(EditorCommand::InsertText("Heading Alpha".to_owned()));
                let _ = session.dispatch(EditorCommand::SplitParagraph);
                let _ = session.dispatch(EditorCommand::ToggleItalic);
                let _ = session.dispatch(EditorCommand::InsertText("Italic beta".to_owned()));
                base = session.to_docx_bytes().expect("save mixed");
                base
            }
        }
    }
}

/// Every action the fuzzer can execute, recorded verbatim for failure reproduction.
#[derive(Clone, Debug)]
enum Step {
    TypeText(&'static str),
    Key(&'static str),
    ClickOffset {
        offset: usize,
        clicks: u8,
    },
    DragOffsets {
        from: usize,
        to: usize,
    },
    ShellCommand(Command),
    ToolbarClick(ToolbarGroup, f32),
    PageMenuItem(PageMenuItem),
    RightClickAndEscape {
        offset: usize,
    },
    ShiftF10AndEscape,
    OpenMenuAndEscape(TopMenu),
    RulerMarginDrag {
        delta_px: f32,
    },
    CtrlWheelZoom {
        delta_y: f32,
    },
    InsertTableFlyout,
    FindAndReplaceCycle {
        needle: &'static str,
        replacement: &'static str,
        replace_all: bool,
    },
    LinkPopoverCycle {
        apply: bool,
    },
    ImeCycle {
        text: &'static str,
        commit: bool,
    },
    Escape,
}

#[derive(Default, Debug)]
struct SweepStats {
    clicks_hit: usize,
    drags_hit: usize,
    toolbar_clicks: usize,
    page_menu_runs: usize,
    right_clicks: usize,
    shift_f10_runs: usize,
    ruler_drags: usize,
    ctrl_wheel_zooms: usize,
    table_flyouts: usize,
    ime_runs: usize,
    table_edits: usize,
}

struct FuzzRig {
    shell: Entity<EditorShell>,
    hosted: Entity<HostedView<NullHost>>,
    view: Entity<EditorView>,
    shell_notifies: Rc<Cell<usize>>,
    fonts: FontDb,
    face_count: usize,
    checker: PackageCheck,
}

fn open_fuzz_rig<'a>(
    cx: &'a mut TestAppContext,
    docx: &[u8],
) -> (FuzzRig, &'a mut VisualTestContext) {
    cx.update(gpui_component::init);
    let (fonts, face_count) = load_native_system_fonts();
    let families = font_families(&fonts);
    let (doc, viewport) = open_document(docx, fonts.clone(), face_count).expect("document opens");
    let hosted_slot: Rc<RefCell<Option<Entity<HostedView<NullHost>>>>> = Rc::default();
    let kept = hosted_slot.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let hosted = hosted_view(doc, viewport, NullHost::default(), families, window, cx);
        let _ = bind_keys(&hosted, cx);
        let focus = hosted.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        *kept.borrow_mut() = Some(hosted.clone());
        EditorShell::new(hosted, window, cx)
    });
    cx.simulate_resize(size(px(1600.0), px(900.0)));
    cx.run_until_parked();
    let hosted = hosted_slot.borrow().clone().expect("HostedView created");
    let view = hosted.read_with(cx, |h, _| h.view().clone());
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let shell_notifies = Rc::new(Cell::new(0));
    let counter = shell_notifies.clone();
    cx.update(|_, cx| {
        cx.observe(&shell, move |_, _| {
            counter.set(counter.get() + 1);
        })
        .detach();
    });
    cx.run_until_parked();
    shell_notifies.set(0);
    let checker = PackageCheck::of(Target::default()).expect("default target package check");
    (
        FuzzRig {
            shell,
            hosted,
            view,
            shell_notifies,
            fonts,
            face_count,
            checker,
        },
        cx,
    )
}

fn load_fresh_doc(rig: &FuzzRig, cx: &mut VisualTestContext, docx: &[u8]) {
    reset_hosted_document(&rig.hosted, &rig.view, &rig.fonts, rig.face_count, docx, cx);
}

/// Maps a flat UTF-8 byte offset in the body to a visible window point inside the canvas without
/// mutating selection or triggering extra frames, using a non-empty 1-character `TextRange` box.
fn point_for_offset(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    offset: usize,
) -> Option<Point<Pixels>> {
    view.read_with(cx, |v, _| {
        let flat = v.snapshot().text.to_string();
        if flat.is_empty() {
            return None;
        }
        let (a, b) = if let Some(ch) = flat.get(offset..).and_then(|s| s.chars().next()) {
            if ch != '\n' {
                (offset, offset + ch.len_utf8())
            } else if let Some((prev, prev_ch)) = flat
                .get(..offset)
                .and_then(|s| s.char_indices().next_back())
            {
                if prev_ch != '\n' {
                    (prev, offset)
                } else {
                    return None;
                }
            } else {
                return None;
            }
        } else if let Some((prev, prev_ch)) = flat
            .get(..offset)
            .and_then(|s| s.char_indices().next_back())
        {
            if prev_ch != '\n' {
                (prev, offset)
            } else {
                return None;
            }
        } else {
            return None;
        };
        let p_a = v
            .doc()
            .text_place_of(v.doc().flat_offset_to_edit_position(a)?)?;
        let p_b = v
            .doc()
            .text_place_of(v.doc().flat_offset_to_edit_position(b)?)?;
        let range = f_office_docs::TextRange::between(p_a, p_b)?;
        let rect = v.viewport().range_boxes(range).into_iter().next()?;
        let bounds = v.canvas_bounds();
        let x = bounds.origin.x + px((rect.left + rect.width / 2.0) as f32);
        let y = bounds.origin.y + px((rect.top + rect.height / 2.0) as f32);
        bounds.contains(&point(x, y)).then_some(point(x, y))
    })
}

/// Picks a valid UTF-8 character boundary offset inside `flat`.
fn random_char_offset(rng: &mut Rng, flat: &str) -> usize {
    if flat.is_empty() {
        return 0;
    }
    let boundaries: Vec<usize> = flat
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(flat.len()))
        .collect();
    *rng.pick(&boundaries)
}

/// Checks every required invariant on the exact current tick (no extra keystrokes).
fn assert_shell_invariants(
    rig: &FuzzRig,
    cx: &mut VisualTestContext,
    seed: u64,
    doc_kind: InitialDoc,
    step_idx: usize,
    trace: &[Step],
) {
    let ctx = || format!("seed={seed} doc={doc_kind:?} step={step_idx}\ntrace={trace:#?}");

    // 1. Same-tick chrome sync: EditorShell state must match EditorView & EditorSession exactly.
    let shell_state = rig.shell.read_with(cx, |s, cx| s.state(cx));
    let (
        view_format,
        view_has_sel,
        view_in_table,
        view_can_undo,
        view_can_redo,
        view_state,
        view_pages,
        flat,
        sel_range,
        sel_raw,
    ) = rig.view.read_with(cx, |v, _| {
        let s = v.session();
        let sel = s.selection();
        let in_table = s.source().cell_of(sel.focus.paragraph).is_some();
        (
            v.selection_format(),
            !sel.is_collapsed(),
            in_table,
            s.can_undo(),
            s.can_redo(),
            s.view_state().clone(),
            v.viewport().page_count(),
            v.snapshot().text.to_string(),
            v.selection_range(),
            sel,
        )
    });

    assert_eq!(shell_state.format, view_format, "format desync\n{}", ctx());
    assert_eq!(
        shell_state.has_selection,
        view_has_sel,
        "has_selection desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.in_table,
        view_in_table,
        "in_table desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.can_undo,
        view_can_undo,
        "can_undo desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.can_redo,
        view_can_redo,
        "can_redo desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.view,
        view_state,
        "EditorViewState desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.pages.count,
        view_pages,
        "page count desync\n{}",
        ctx()
    );

    // Table toolbar group presence must stay synced with in_table on the same tick.
    let has_table_group = rig.shell.read_with(cx, |s, cx| {
        s.toolbar_groups(cx)
            .iter()
            .any(|(group, _)| *group == ToolbarGroup::Table)
    });
    assert_eq!(
        has_table_group,
        view_in_table,
        "ToolbarGroup::Table visibility desync with in_table\n{}",
        ctx()
    );

    // 2. Valid UTF-8 & paragraph-boundary selection invariants.
    assert!(
        sel_range.start <= sel_range.end && sel_range.end <= flat.len(),
        "selection_range {sel_range:?} out of bounds for len={}\n{}",
        flat.len(),
        ctx()
    );
    assert!(
        flat.is_char_boundary(sel_range.start) && flat.is_char_boundary(sel_range.end),
        "selection_range {sel_range:?} not on UTF-8 char boundary\n{}",
        ctx()
    );

    rig.view.read_with(cx, |v, _| {
        let source = v.session().source();
        for pos in [sel_raw.anchor, sel_raw.focus] {
            let para_text = source.text(pos.paragraph).unwrap_or_else(|e| {
                panic!(
                    "selection references dead paragraph {:?}: {e:?}\n{}",
                    pos.paragraph,
                    ctx()
                )
            });
            assert!(
                pos.offset <= para_text.text().len()
                    && para_text.text().is_char_boundary(pos.offset),
                "selection offset {} invalid for para len {}\n{}",
                pos.offset,
                para_text.text().len(),
                ctx()
            );
        }
        // Half-open trailing (next_para, 0) paragraph boundary invariant:
        let range = sel_raw.range(source);
        if range.start.paragraph != range.end.paragraph && range.end.offset == 0 {
            let formatted = source
                .formatted_paragraphs_of(range)
                .expect("formatted_paragraphs_of succeeds");
            assert!(
                !formatted.contains(&range.end.paragraph),
                "trailing (next_para, 0) leaked into formatted_paragraphs_of: {formatted:?}\n{}",
                ctx()
            );
        }
    });
}

/// Checks DOCX save -> PackageCheck (0 findings) -> reopen roundtrip text parity.
fn assert_docx_roundtrip(
    rig: &FuzzRig,
    cx: &mut VisualTestContext,
    seed: u64,
    doc_kind: InitialDoc,
    label: &str,
    trace: &[Step],
) {
    let (bytes, live_text) = rig.view.read_with(cx, |v, _| {
        let bytes = v
            .session()
            .to_docx_bytes()
            .unwrap_or_else(|e| panic!("to_docx_bytes failed ({label}) seed={seed} doc={doc_kind:?}: {e:?}\ntrace={trace:#?}"));
        let text = v.snapshot().text.to_string();
        (bytes, text)
    });
    let reopened = verify_docx_package(
        &bytes,
        &rig.checker,
        &rig.fonts,
        rig.face_count,
        &format!("{label} seed={seed} doc={doc_kind:?}\ntrace={trace:#?}"),
    );
    let reopened_flat = reopened.flat_text();
    let reopened_text = reopened_flat
        .get(0..reopened_flat.len())
        .unwrap_or_default();
    assert_eq!(
        reopened_text, live_text,
        "reopened DOCX text drifted ({label}) seed={seed} doc={doc_kind:?}\ntrace={trace:#?}"
    );
}

fn generate_step(rng: &mut Rng, rig: &FuzzRig, cx: &mut VisualTestContext) -> Step {
    // If a dialog, popover, or context menu is open, dismiss it 70% of the time so we keep
    // exercising document edits cleanly.
    let (active_dialog, popover_open, menu_open, in_table, flat, table_count) =
        rig.view.read_with(cx, |v, _| {
            let s = v.session();
            let in_table = s.source().cell_of(s.selection().focus.paragraph).is_some();
            let table_count = s
                .source()
                .paragraphs()
                .iter()
                .filter(|p| s.source().cell_of(**p).is_some())
                .count();
            (
                s.view_state().active_dialog,
                false,
                v.page_menu_open(),
                in_table,
                v.snapshot().text.to_string(),
                table_count,
            )
        });
    let popover_open = popover_open || rig.shell.read_with(cx, |s, _| s.toolbar_popover_open());
    if (active_dialog.is_some() || popover_open || menu_open) && rng.usize(10) < 8 {
        return Step::Escape;
    }

    match rng.usize(100) {
        // Typing (20%)
        0..=19 => {
            const WORDS: &[&str] = &[
                "hello ",
                "world",
                "foo, bar.",
                "café ",
                "naïve ",
                "123 ",
                "—",
                "€42",
                "a",
            ];
            Step::TypeText(rng.pick(WORDS))
        }
        // Editing & navigation keys including Shift-selections & PageUp/PageDown (24%)
        20..=43 => {
            const KEYS: &[&str] = &[
                "enter",
                "shift-enter",
                "backspace",
                "delete",
                "word-backspace",
                "word-delete",
                "tab",
                "shift-tab",
                "left",
                "right",
                "up",
                "down",
                "word-left",
                "word-right",
                "word-up",
                "word-down",
                "home",
                "end",
                "secondary-home",
                "secondary-end",
                "pageup",
                "pagedown",
                "shift-left",
                "shift-right",
                "shift-up",
                "shift-down",
                "word-shift-left",
                "word-shift-right",
                "shift-home",
                "shift-end",
                "shift-pageup",
                "shift-pagedown",
                "secondary-b",
                "secondary-i",
                "secondary-u",
                "secondary-]",
                "secondary-[",
                "secondary-shift-.",
                "secondary-shift-,",
                "secondary-z",
                "secondary-y",
            ];
            Step::Key(rng.pick(KEYS))
        }
        // Pointer single/double/triple click & drag selections (14%)
        44..=53 => {
            let offset = random_char_offset(rng, &flat);
            let clicks = match rng.usize(6) {
                0..=2 => 1,
                3..=4 => 2,
                _ => 3,
            };
            Step::ClickOffset { offset, clicks }
        }
        54..=57 => {
            let from = random_char_offset(rng, &flat);
            let to = random_char_offset(rng, &flat);
            Step::DragOffsets { from, to }
        }
        // Ruler drag, Ctrl+wheel zoom, and Insert Table flyout keyboard selection (6%)
        58..=59 => Step::RulerMarginDrag {
            delta_px: *rng.pick(&[-18.0, 18.0, 36.0]),
        },
        60..=61 => Step::CtrlWheelZoom {
            delta_y: *rng.pick(&[-120.0, 120.0]),
        },
        62 if !in_table && table_count < 8 => Step::InsertTableFlyout,
        // Formatting, lists, styles, colors, zoom, clipboard, layout, dialogs, table edits (22%)
        62..=84 => {
            use EditorCommand as E;
            if in_table && rng.usize(2) == 0 {
                let table_cmds = [
                    Command::Editor(E::SetBorderPenColor(Some([0xC0, 0x00, 0x00]))),
                    Command::Editor(E::SetBorderPenWidth(12)),
                    Command::Editor(E::SetBorderPenStyle(Some(BorderStyle::Dashes(
                        DashStyle::Dashed,
                    )))),
                    Command::Editor(E::SetBorderPenStyle(Some(BorderStyle::Lines(
                        LineStyle::Single,
                    )))),
                    Command::Editor(E::ApplyBorderPen(CellBorderSides::All)),
                    Command::Editor(E::EditTable(TableEdit::InsertRowAbove)),
                    Command::Editor(E::EditTable(TableEdit::InsertRowBelow)),
                    Command::Editor(E::EditTable(TableEdit::InsertColumnLeft)),
                    Command::Editor(E::EditTable(TableEdit::InsertColumnRight)),
                    Command::Editor(E::EditTable(TableEdit::DeleteRow)),
                    Command::Editor(E::EditTable(TableEdit::DeleteColumn)),
                    Command::Editor(E::EditTable(TableEdit::DeleteTable)),
                    Command::Editor(E::OpenTableProperties),
                ];
                return Step::ShellCommand(rng.pick(&table_cmds).clone());
            }
            let mut cmds: Vec<Command> = vec![
                Command::Editor(E::ToggleBold),
                Command::Editor(E::ToggleItalic),
                Command::Editor(E::ToggleUnderline),
                Command::Editor(E::ToggleStrikethrough),
                Command::Editor(E::GrowFontOnePoint),
                Command::Editor(E::ShrinkFontOnePoint),
                Command::Editor(E::SetTextColor(Some("156082".to_owned()))),
                Command::Editor(E::SetTextColor(None)),
                Command::Editor(E::SetHighlight(Some(HighlightColor::Yellow))),
                Command::Editor(E::SetHighlight(None)),
                Command::Editor(E::Align(Alignment::Start)),
                Command::Editor(E::Align(Alignment::Center)),
                Command::Editor(E::Align(Alignment::End)),
                Command::Editor(E::Align(Alignment::Both)),
                Command::Editor(E::ApplyStyle(BuiltInStyle::Normal)),
                Command::Editor(E::ApplyStyle(BuiltInStyle::Heading(1))),
                Command::Editor(E::ApplyStyle(BuiltInStyle::Heading(2))),
                Command::Editor(E::SetLineSpacing(LineSpacingPreset::Single)),
                Command::Editor(E::SetLineSpacing(LineSpacingPreset::OnePointFive)),
                Command::Editor(E::ToggleSpaceBefore),
                Command::Editor(E::ToggleSpaceAfter),
                Command::Editor(E::ToggleBulletedList),
                Command::Editor(E::ToggleNumberedList),
                Command::Editor(E::IncreaseIndent),
                Command::Editor(E::DecreaseIndent),
                Command::Editor(E::InsertHorizontalLine),
                Command::Editor(E::InsertPageBreak),
                Command::Editor(E::InsertColumnBreak),
                Command::Editor(E::SetColumns(1)),
                Command::Editor(E::SetColumns(2)),
                Command::Editor(E::ClearFormatting),
                Command::Editor(E::TogglePaintFormat),
                Command::Editor(E::CopyFormatting),
                Command::Editor(E::PasteFormatting),
                Command::Editor(E::ToggleRuler),
                Command::Editor(E::ToggleCompactChrome),
                Command::Editor(E::SetTheme(ThemeMode::Light)),
                Command::Editor(E::SetTheme(ThemeMode::Dark)),
                Command::Editor(E::SetMeasurementUnit(MeasurementUnit::Inches)),
                Command::Editor(E::SetMeasurementUnit(MeasurementUnit::Centimeters)),
                Command::Editor(E::SetZoom(ZoomLevel::Percent(75))),
                Command::Editor(E::SetZoom(ZoomLevel::Percent(100))),
                Command::Editor(E::SetZoom(ZoomLevel::Percent(125))),
                Command::Editor(E::ZoomIn),
                Command::Editor(E::ZoomOut),
                Command::Editor(E::OpenPageSetup),
                Command::Editor(E::OpenIndentation),
                Command::Editor(E::OpenSpacing),
                Command::Editor(E::OpenWordCount),
                Command::Editor(E::OpenMenuSearch),
                Command::Editor(E::OpenShortcuts),
                Command::Editor(E::SelectAll),
                Command::Editor(E::Copy),
                Command::Editor(E::Cut),
                Command::Paste(PasteKind::Formatted),
                Command::Paste(PasteKind::TextOnly),
                Command::Editor(E::Undo),
                Command::Editor(E::Redo),
            ];
            if !in_table && table_count < 8 {
                cmds.push(Command::Editor(E::InsertTable { rows: 2, cols: 2 }));
            }
            Step::ShellCommand(rng.pick(&cmds).clone())
        }
        // Direct toolbar button clicks (3%)
        85..=87 => {
            let choices = [
                (ToolbarGroup::Emphasis, 14.0), // Bold
                (ToolbarGroup::Emphasis, 44.0), // Italic
                (ToolbarGroup::Size, 14.0),     // -1 pt
                (ToolbarGroup::Color, 14.0),    // Text color palette
                (ToolbarGroup::Color, 44.0),    // Highlight palette
            ];
            let &(group, dx) = rng.pick(&choices);
            Step::ToolbarClick(group, dx)
        }
        // Right-click PageMenuItem, real right-click mouse event, Shift+F10, or TopMenu (7%)
        88..=94 => match rng.usize(4) {
            0 => Step::ShiftF10AndEscape,
            1 => Step::RightClickAndEscape {
                offset: random_char_offset(rng, &flat),
            },
            2 => Step::OpenMenuAndEscape(*rng.pick(&TopMenu::ALL)),
            _ => {
                let enabled: Vec<PageMenuItem> = rig.view.read_with(cx, |v, _| {
                    v.page_menu()
                        .into_iter()
                        .flatten()
                        .filter(|(item, on)| *on && !matches!(item, PageMenuItem::OpenLink(_)))
                        .map(|(item, _)| item)
                        .collect()
                });
                if enabled.is_empty() {
                    Step::Escape
                } else {
                    Step::PageMenuItem(rng.pick(&enabled).clone())
                }
            }
        },
        // Find & Replace cycle (2%)
        95..=96 => {
            const NEEDLES: &[&str] = &["a", "alpha", "beta", "R1"];
            const REPLACES: &[&str] = &["z", "omega", "cell"];
            Step::FindAndReplaceCycle {
                needle: rng.pick(NEEDLES),
                replacement: rng.pick(REPLACES),
                replace_all: rng.usize(2) == 0,
            }
        }
        // IME composition commit / cancel (2%)
        97..=98 => Step::ImeCycle {
            text: rng.pick(&["café", "naïve", "über"]),
            commit: rng.usize(2) == 0,
        },
        // Link popover cycle (1%)
        _ => Step::LinkPopoverCycle {
            apply: rng.usize(2) == 0,
        },
    }
}

fn execute_step(rig: &FuzzRig, cx: &mut VisualTestContext, step: &Step, stats: &mut SweepStats) {
    match step {
        Step::TypeText(s) => {
            let doc_focused =
                cx.update(|window, cx| rig.view.read(cx).focus_handle(cx).is_focused(window));
            if !doc_focused {
                cx.update(|window, cx| {
                    let focus = rig.view.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                });
            }
            cx.simulate_input(s);
            cx.run_until_parked();
        }
        Step::Key(k) => {
            let resolved = word_key(&secondary_key(k));
            cx.simulate_keystrokes(&resolved);
            cx.run_until_parked();
        }
        Step::ClickOffset { offset, clicks } => {
            if let Some(pt) = point_for_offset(&rig.view, cx, *offset) {
                for _ in 0..*clicks {
                    cx.simulate_click(pt, Modifiers::none());
                }
                cx.run_until_parked();
                stats.clicks_hit += 1;
            }
        }
        Step::DragOffsets { from, to } => {
            let p1 = point_for_offset(&rig.view, cx, *from);
            let p2 = point_for_offset(&rig.view, cx, *to);
            if let (Some(p1), Some(p2)) = (p1, p2) {
                cx.simulate_mouse_down(p1, MouseButton::Left, Modifiers::none());
                cx.simulate_mouse_move(p2, MouseButton::Left, Modifiers::none());
                cx.simulate_mouse_up(p2, MouseButton::Left, Modifiers::none());
                cx.run_until_parked();
                stats.drags_hit += 1;
            }
        }
        Step::ShellCommand(cmd) => {
            if matches!(cmd, Command::Paste(_)) && cx.read_from_clipboard().is_none() {
                cx.write_to_clipboard(ClipboardItem::new_string("clip".to_owned()));
            }
            if matches!(cmd, Command::Editor(EditorCommand::EditTable(_))) {
                stats.table_edits += 1;
            }
            cx.update(|window, cx| {
                rig.shell
                    .update(cx, |shell, cx| shell.run(cmd.clone(), window, cx));
            });
            cx.run_until_parked();
        }
        Step::ToolbarClick(group, dx) => {
            if let Some(bounds) = cx.debug_bounds(group.selector()) {
                let x = (bounds.left() + px(*dx)).min(bounds.right() - px(2.0));
                cx.simulate_click(point(x, bounds.center().y), Modifiers::none());
                cx.run_until_parked();
                stats.toolbar_clicks += 1;
            }
        }
        Step::PageMenuItem(item) => {
            if matches!(
                item,
                PageMenuItem::Paste | PageMenuItem::PasteWithoutFormatting
            ) && cx.read_from_clipboard().is_none()
            {
                cx.write_to_clipboard(ClipboardItem::new_string("clip".to_owned()));
            }
            cx.update(|window, cx| {
                rig.view.update(cx, |view, cx| {
                    view.run_page_menu_item(item.clone(), window, cx);
                });
            });
            cx.run_until_parked();
            stats.page_menu_runs += 1;
        }
        Step::RightClickAndEscape { offset } => {
            if let Some(pt) = point_for_offset(&rig.view, cx, *offset) {
                cx.simulate_mouse_down(pt, MouseButton::Right, Modifiers::none());
                cx.simulate_mouse_up(pt, MouseButton::Right, Modifiers::none());
                cx.run_until_parked();
                cx.simulate_keystrokes("escape");
                cx.run_until_parked();
                stats.right_clicks += 1;
            }
        }
        Step::ShiftF10AndEscape => {
            cx.update(|window, cx| {
                let focus = rig.view.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            });
            cx.simulate_keystrokes("shift-f10");
            cx.run_until_parked();
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            stats.shift_f10_runs += 1;
        }
        Step::OpenMenuAndEscape(menu) => {
            cx.update(|window, cx| {
                rig.shell
                    .update(cx, |shell, cx| shell.open_menu(*menu, window, cx));
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        }
        Step::RulerMarginDrag { delta_px } => {
            if let Some(h_ruler) = cx.debug_bounds("ruler-horizontal") {
                let start_x = rig.shell.read_with(cx, |shell, cx| {
                    let g = shell.state(cx).ruler;
                    h_ruler.left() + px(g.x_of(g.margins.left))
                });
                let y = h_ruler.top() + px(14.0);
                let start = point(start_x, y);
                let end = point(start_x + px(*delta_px), y);
                cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
                cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
                cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
                cx.run_until_parked();
                stats.ruler_drags += 1;
            }
        }
        Step::CtrlWheelZoom { delta_y } => {
            let center = rig.view.read_with(cx, |v, _| v.canvas_bounds().center());
            rig.shell_notifies.set(0);
            cx.simulate_event(ScrollEvent {
                position: center,
                delta: ScrollDelta::Pixels(point(px(0.0), px(*delta_y))),
                modifiers: Modifiers::control(),
                touch_phase: TouchPhase::Moved,
                ..ScrollEvent::default()
            });
            cx.run_until_parked();
            assert!(
                rig.shell_notifies.get() > 0,
                "Ctrl+wheel zoom must notify EditorShell on the same tick"
            );
            stats.ctrl_wheel_zooms += 1;
        }
        Step::InsertTableFlyout => {
            cx.update(|window, cx| {
                rig.shell.update(cx, |shell, cx| {
                    shell.run(Command::Editor(EditorCommand::OpenInsertTable), window, cx);
                });
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("down right enter");
            cx.run_until_parked();
            stats.table_flyouts += 1;
        }
        Step::FindAndReplaceCycle {
            needle,
            replacement,
            replace_all,
        } => {
            let replace_cmd = if *replace_all {
                Command::Editor(EditorCommand::ReplaceAll((*replacement).to_owned()))
            } else {
                Command::Editor(EditorCommand::ReplaceCurrent((*replacement).to_owned()))
            };
            for cmd in [
                Command::Editor(EditorCommand::OpenReplace),
                Command::Editor(EditorCommand::SetFindQuery(FindQuery::new(
                    (*needle).to_owned(),
                ))),
                Command::Editor(EditorCommand::FindNext),
                replace_cmd,
                Command::Editor(EditorCommand::CloseFind),
            ] {
                cx.update(|window, cx| {
                    rig.shell.update(cx, |shell, cx| shell.run(cmd, window, cx));
                });
                cx.run_until_parked();
            }
        }
        Step::ImeCycle { text, commit } => {
            let preedit = Command::Editor(EditorCommand::ImePreedit {
                text: (*text).to_owned(),
                cursor_utf8: Some(text.len()),
            });
            let finish = if *commit {
                Command::Editor(EditorCommand::ImeCommit((*text).to_owned()))
            } else {
                Command::Editor(EditorCommand::ImeCancel)
            };
            for cmd in [preedit, finish] {
                cx.update(|window, cx| {
                    rig.shell.update(cx, |shell, cx| shell.run(cmd, window, cx));
                });
                cx.run_until_parked();
            }
            stats.ime_runs += 1;
        }
        Step::LinkPopoverCycle { apply } => {
            cx.update(|window, cx| {
                rig.shell.update(cx, |shell, cx| {
                    shell.run(Command::Editor(EditorCommand::OpenLinkPopover), window, cx);
                });
            });
            cx.run_until_parked();
            if *apply {
                cx.update(|window, cx| {
                    rig.shell.update(cx, |shell, cx| {
                        shell.run(
                            Command::Editor(EditorCommand::ApplyLink {
                                url: "example.com".to_owned(),
                                text: None,
                                tooltip: None,
                            }),
                            window,
                            cx,
                        );
                    });
                });
                cx.run_until_parked();
            }
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        }
        Step::Escape => {
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
            if rig
                .shell
                .read_with(cx, |s, cx| s.state(cx).view.active_dialog.is_none())
            {
                cx.update(|window, cx| {
                    let focus = rig.view.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                });
                cx.run_until_parked();
            }
        }
    }
}

/// Runs undo until `can_undo == false`, then redoes the exact same number of steps back to
/// `end_text` (preserving any pre-existing redo entries from earlier `Ctrl+Z` steps), asserting
/// invariants at every step and exact text parity on return.
fn assert_undo_redo_roundtrip(
    rig: &FuzzRig,
    cx: &mut VisualTestContext,
    seed: u64,
    doc_kind: InitialDoc,
    trace: &[Step],
) {
    // Close any open dialog/popover before testing undo/redo.
    let mut discard = SweepStats::default();
    execute_step(rig, cx, &Step::Escape, &mut discard);
    let end_text = text(&rig.view, cx);
    let mut undone = 0usize;
    while rig.view.read_with(cx, |v, _| v.session().can_undo()) {
        cx.update(|window, cx| {
            rig.shell.update(cx, |shell, cx| {
                shell.run(Command::Editor(EditorCommand::Undo), window, cx);
            });
        });
        cx.run_until_parked();
        undone += 1;
        assert!(
            undone <= trace.len() * 4 + 32,
            "undo loop did not converge seed={seed} doc={doc_kind:?}\ntrace={trace:#?}"
        );
        assert_shell_invariants(rig, cx, seed, doc_kind, trace.len() + undone, trace);
    }
    for step_back in 0..undone {
        assert!(
            rig.view.read_with(cx, |v, _| v.session().can_redo()),
            "can_redo became false at redo {step_back}/{undone} seed={seed} doc={doc_kind:?}\ntrace={trace:#?}"
        );
        cx.update(|window, cx| {
            rig.shell.update(cx, |shell, cx| {
                shell.run(Command::Editor(EditorCommand::Redo), window, cx);
            });
        });
        cx.run_until_parked();
        assert_shell_invariants(
            rig,
            cx,
            seed,
            doc_kind,
            trace.len() + undone + step_back + 1,
            trace,
        );
    }
    assert_eq!(
        text(&rig.view, cx),
        end_text,
        "undo->redo roundtrip drifted text seed={seed} doc={doc_kind:?}\ntrace={trace:#?}"
    );
    let _ = selection(&rig.view, cx);
}

fn run_sweep(cx: &mut TestAppContext, seeds: u64, steps_per_seed: usize, checkpoint_every: usize) {
    let docs: Vec<(InitialDoc, Vec<u8>)> = InitialDoc::ALL
        .into_iter()
        .map(|kind| (kind, kind.build()))
        .collect();
    let (rig, cx) = open_fuzz_rig(cx, &docs[0].1);
    let mut stats = SweepStats::default();

    for seed in 0..seeds {
        let (doc_kind, docx) = &docs[(seed as usize) % docs.len()];
        load_fresh_doc(&rig, cx, docx);
        let mut rng = Rng::new(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) ^ 0x2026_1216);
        let mut trace = Vec::with_capacity(steps_per_seed);

        assert_shell_invariants(&rig, cx, seed, *doc_kind, 0, &trace);

        for step_idx in 0..steps_per_seed {
            let step = generate_step(&mut rng, &rig, cx);
            trace.push(step.clone());
            execute_step(&rig, cx, &step, &mut stats);
            assert_shell_invariants(&rig, cx, seed, *doc_kind, step_idx + 1, &trace);

            if checkpoint_every > 0 && (step_idx + 1) % checkpoint_every == 0 {
                assert_docx_roundtrip(&rig, cx, seed, *doc_kind, "checkpoint", &trace);
            }
        }

        assert_docx_roundtrip(&rig, cx, seed, *doc_kind, "final", &trace);
        assert_undo_redo_roundtrip(&rig, cx, seed, *doc_kind, &trace);
    }

    assert!(
        stats.clicks_hit > 0,
        "expected real pointer clicks: {stats:?}"
    );
    assert!(
        stats.drags_hit > 0,
        "expected real pointer drags: {stats:?}"
    );
    assert!(
        stats.toolbar_clicks > 0,
        "expected toolbar clicks: {stats:?}"
    );
    assert!(
        stats.page_menu_runs > 0,
        "expected page menu runs: {stats:?}"
    );
    assert!(stats.right_clicks > 0, "expected right clicks: {stats:?}");
    assert!(
        stats.shift_f10_runs > 0,
        "expected Shift+F10 runs: {stats:?}"
    );
    assert!(stats.ruler_drags > 0, "expected ruler drags: {stats:?}");
    assert!(
        stats.ctrl_wheel_zooms > 0,
        "expected Ctrl+wheel zooms: {stats:?}"
    );
    assert!(stats.table_flyouts > 0, "expected table flyouts: {stats:?}");
    assert!(stats.ime_runs > 0, "expected IME runs: {stats:?}");
    assert!(stats.table_edits > 0, "expected table edits: {stats:?}");
}

/// Fast deterministic sweep (10 seeds across all 5 document archetypes x 30 steps + full
/// checkpoint/final DOCX `PackageCheck` + reopen + undo/redo roundtrip) run in normal CI (~4 s).
#[gpui::test]
fn real_shell_stateful_fuzzer_default_sweep(cx: &mut TestAppContext) {
    run_sweep(cx, 10, 30, 15);
}

/// Deep configurable sweep for nightly / local bug hunting:
/// `SHELL_FUZZ_SEEDS=100 SHELL_FUZZ_STEPS=150 cargo test --test interaction real_shell_stateful_fuzzer_deep_sweep -- --ignored --nocapture`
#[gpui::test]
#[ignore = "deep stateful fuzz sweep; configure with SHELL_FUZZ_SEEDS and SHELL_FUZZ_STEPS"]
fn real_shell_stateful_fuzzer_deep_sweep(cx: &mut TestAppContext) {
    let seeds = std::env::var("SHELL_FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(100);
    let steps = std::env::var("SHELL_FUZZ_STEPS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(150);
    run_sweep(cx, seeds, steps, 30);
}

/// Actions exercised by the desktop stateful fuzzer on the real
/// `EditorShell -> HostedView<DesktopHost> -> EditorView` stack.
#[derive(Clone, Debug)]
enum DesktopStep {
    TypeText(&'static str),
    ShellCommand(Command),
    TitleRenameCommit(&'static str),
    TitleRenameCancel(&'static str),
    TitlebarOpen,
    TitlebarSave,
    TitlebarPrint,
    ToggleAutoSave,
    DocumentsPanel(DocumentsPanelAction),
    HeaderThemeToggle,
    OpenRecentAction { clear: bool },
    CompareDocuments,
    CheckForUpdates,
    PickImage,
    OpenUrl,
    CloseDocumentGuard,
    Escape,
}

#[derive(Clone, Copy, Debug)]
enum DocumentsPanelAction {
    SwitchTabsAndEscape,
    OpenRecentRow,
    RemoveRecentRow,
    ClearRecent,
}

#[derive(Default, Debug)]
struct DesktopSweepStats {
    reached_host_actions: HashSet<HostActionKind>,
    title_renames: usize,
    title_cancels: usize,
    titlebar_opens: usize,
    titlebar_saves: usize,
    titlebar_prints: usize,
    autosave_flushes: usize,
    documents_panel_runs: usize,
    open_recent_runs: usize,
    compare_runs: usize,
    update_checks: usize,
    insert_images: usize,
}

fn assert_desktop_invariants(
    rig: &DesktopRig,
    cx: &mut VisualTestContext,
    seed: u64,
    step_idx: usize,
    trace: &[DesktopStep],
) {
    let ctx = || format!("desktop seed={seed} step={step_idx}\ntrace={trace:#?}");
    let shell_state = rig.shell.read_with(cx, |s, cx| s.state(cx));
    let (view_format, view_has_sel, view_in_table, view_can_undo, view_can_redo, flat, sel_range) =
        rig.view.read_with(cx, |v, _| {
            let s = v.session();
            let sel = s.selection();
            (
                v.selection_format(),
                !sel.is_collapsed(),
                s.source().cell_of(sel.focus.paragraph).is_some(),
                s.can_undo(),
                s.can_redo(),
                v.snapshot().text.to_string(),
                v.selection_range(),
            )
        });
    let host_title = rig.current_title(cx);
    let host_autosave = rig.hosted.read_with(cx, |h, _| h.auto_save_enabled());

    assert_eq!(shell_state.format, view_format, "format desync\n{}", ctx());
    assert_eq!(
        shell_state.has_selection,
        view_has_sel,
        "has_selection desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.in_table,
        view_in_table,
        "in_table desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.can_undo,
        view_can_undo,
        "can_undo desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.can_redo,
        view_can_redo,
        "can_redo desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.title.as_ref(),
        host_title.as_str(),
        "title desync\n{}",
        ctx()
    );
    assert_eq!(
        shell_state.auto_save,
        host_autosave,
        "auto_save desync\n{}",
        ctx()
    );
    assert!(
        sel_range.start <= sel_range.end && sel_range.end <= flat.len(),
        "selection_range out of bounds\n{}",
        ctx()
    );
    assert!(
        flat.is_char_boundary(sel_range.start) && flat.is_char_boundary(sel_range.end),
        "selection_range not on UTF-8 boundary\n{}",
        ctx()
    );
}

fn generate_desktop_step(
    rng: &mut Rng,
    rig: &DesktopRig,
    cx: &mut VisualTestContext,
) -> DesktopStep {
    if rig.shell.read_with(cx, |s, _| {
        s.documents_panel_open() || s.connect_agent_popover_open()
    }) {
        return DesktopStep::Escape;
    }
    let has_dialog = rig
        .view
        .read_with(cx, |v, _| v.session().view_state().active_dialog.is_some());
    if has_dialog && rng.usize(10) < 8 {
        return DesktopStep::Escape;
    }

    match rng.usize(100) {
        // Typing + document edits (20%)
        0..=19 => {
            const WORDS: &[&str] = &["alpha ", "beta ", "gamma.", "café ", "123 ", "note "];
            DesktopStep::TypeText(rng.pick(WORDS))
        }
        // Core editor commands + undo/redo/formatting (18%)
        20..=37 => {
            use EditorCommand as E;
            let cmds = [
                Command::Editor(E::ToggleBold),
                Command::Editor(E::ToggleItalic),
                Command::Editor(E::ToggleUnderline),
                Command::Editor(E::SplitParagraph),
                Command::Editor(E::Align(Alignment::Center)),
                Command::Editor(E::Align(Alignment::Start)),
                Command::Editor(E::ToggleBulletedList),
                Command::Editor(E::ToggleNumberedList),
                Command::Editor(E::SetZoom(ZoomLevel::Percent(125))),
                Command::Editor(E::SetZoom(ZoomLevel::Percent(100))),
                Command::Editor(E::SetTheme(ThemeMode::Dark)),
                Command::Editor(E::SetTheme(ThemeMode::Light)),
                Command::Editor(E::Undo),
                Command::Editor(E::Redo),
                Command::Editor(E::SaveNow),
            ];
            DesktopStep::ShellCommand(rng.pick(&cmds).clone())
        }
        // Header title rename commit & cancel (10%)
        38..=43 => {
            const NAMES: &[&str] = &[
                "draft-one",
                "quarterly-brief",
                "meeting-notes",
                "contract-v2",
                "spec-final",
            ];
            DesktopStep::TitleRenameCommit(rng.pick(NAMES))
        }
        44..=47 => DesktopStep::TitleRenameCancel("discarded-edit"),
        // Titlebar buttons: Open, Save, Print, AutoSave, Theme (15%)
        48..=50 => DesktopStep::TitlebarOpen,
        51..=53 => DesktopStep::TitlebarSave,
        54..=56 => DesktopStep::TitlebarPrint,
        57..=60 => DesktopStep::ToggleAutoSave,
        61..=62 => DesktopStep::HeaderThemeToggle,
        // Documents panel flows (9%)
        63..=71 => {
            let flow = *rng.pick(&[
                DocumentsPanelAction::SwitchTabsAndEscape,
                DocumentsPanelAction::OpenRecentRow,
                DocumentsPanelAction::RemoveRecentRow,
                DocumentsPanelAction::ClearRecent,
            ]);
            DesktopStep::DocumentsPanel(flow)
        }
        // Desktop HostActions: New, Open, DownloadDocx, ExportPdf/Docx/Text/Md, About,
        // CloseDocument guard, Connect agent (closed by the next step's Escape), OpenUrl (20%)
        72..=91 => match rng.usize(11) {
            0 => DesktopStep::ShellCommand(Command::Host(HostAction::NewDocument)),
            1 => DesktopStep::ShellCommand(Command::Host(HostAction::OpenFile)),
            2 => DesktopStep::ShellCommand(Command::Host(HostAction::DownloadDocx)),
            3 => DesktopStep::ShellCommand(Command::Host(HostAction::ExportPdf)),
            4 => DesktopStep::ShellCommand(Command::Host(HostAction::ExportDocx)),
            5 => DesktopStep::ShellCommand(Command::Host(HostAction::ExportText)),
            6 => DesktopStep::ShellCommand(Command::Host(HostAction::ExportMarkdown)),
            7 => DesktopStep::ShellCommand(Command::Host(HostAction::About)),
            8 => DesktopStep::CloseDocumentGuard,
            9 => DesktopStep::ShellCommand(Command::Host(HostAction::ConnectAgent)),
            _ => DesktopStep::OpenUrl,
        },
        // Open Recent actions, Compare Documents, Check for Updates, Insert Image (8%)
        92..=93 => DesktopStep::OpenRecentAction {
            clear: rng.usize(3) == 0,
        },
        94..=95 => DesktopStep::CompareDocuments,
        96..=97 => DesktopStep::CheckForUpdates,
        _ => DesktopStep::PickImage,
    }
}

fn execute_desktop_step(
    rig: &DesktopRig,
    cx: &mut VisualTestContext,
    step: &DesktopStep,
    stats: &mut DesktopSweepStats,
) {
    match step {
        DesktopStep::TypeText(s) => {
            cx.update(|window, cx| {
                let focus = rig.view.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            });
            cx.simulate_input(s);
            rig.drain(cx);
        }
        DesktopStep::ShellCommand(cmd) => {
            if let Command::Host(action) = cmd {
                stats.reached_host_actions.insert(action.kind());
            }
            cx.update(|window, cx| {
                rig.shell
                    .update(cx, |shell, cx| shell.run(cmd.clone(), window, cx));
            });
            rig.drain(cx);
            let _ = rig.dismiss_prompts(cx, "OK");
            let _ = rig.close_extra_windows(cx);
        }
        DesktopStep::TitleRenameCommit(name) => {
            if let Some(bounds) = cx.debug_bounds("title") {
                cx.simulate_click(bounds.center(), Modifiers::none());
                cx.run_until_parked();
                cx.simulate_keystrokes(&secondary_key("secondary-a"));
                cx.simulate_input(name);
                cx.simulate_keystrokes("enter");
                rig.drain(cx);
                stats.title_renames += 1;
                stats
                    .reached_host_actions
                    .insert(HostActionKind::RenameDocument);
            }
        }
        DesktopStep::TitleRenameCancel(name) => {
            if let Some(bounds) = cx.debug_bounds("title") {
                cx.simulate_click(bounds.center(), Modifiers::none());
                cx.run_until_parked();
                cx.simulate_input(name);
                cx.simulate_keystrokes("escape");
                rig.drain(cx);
                stats.title_cancels += 1;
            }
        }
        DesktopStep::TitlebarOpen => {
            if let Some(bounds) = cx.debug_bounds("titlebar-open") {
                cx.simulate_click(bounds.center(), Modifiers::none());
                rig.drain(cx);
                let _ = rig.close_extra_windows(cx);
                stats.titlebar_opens += 1;
                stats.reached_host_actions.insert(HostActionKind::OpenFile);
            }
        }
        DesktopStep::TitlebarSave => {
            if let Some(bounds) = cx.debug_bounds("titlebar-save") {
                cx.simulate_click(bounds.center(), Modifiers::none());
                rig.drain(cx);
                stats.titlebar_saves += 1;
            }
        }
        DesktopStep::TitlebarPrint => {
            if let Some(bounds) = cx.debug_bounds("titlebar-print") {
                cx.simulate_click(bounds.center(), Modifiers::none());
                rig.drain(cx);
                let _ = rig.dismiss_prompts(cx, "OK");
                stats.titlebar_prints += 1;
                stats.reached_host_actions.insert(HostActionKind::Print);
            }
        }
        DesktopStep::ToggleAutoSave => {
            if let Some(bounds) = cx.debug_bounds("header-autosave") {
                let switch_pt = point(bounds.right() - px(14.0), bounds.center().y);
                cx.simulate_click(switch_pt, Modifiers::none());
                rig.drain(cx);
                if rig.hosted.read_with(cx, |h, _| h.auto_save_enabled()) == Some(true) {
                    rig.view.update(cx, |v, cx| {
                        let _ = v.dispatch(EditorCommand::InsertText(" a".to_owned()), cx);
                    });
                    cx.run_until_parked();
                    cx.background_executor
                        .advance_clock(Duration::from_millis(1600));
                    rig.drain(cx);
                    stats.autosave_flushes += 1;
                }
            }
        }
        DesktopStep::DocumentsPanel(action) => {
            rig.seed_recent_other();
            if let Some(files_btn) = cx.debug_bounds("header-files") {
                cx.simulate_click(files_btn.center(), Modifiers::none());
                rig.drain(cx);
                stats
                    .reached_host_actions
                    .insert(HostActionKind::OpenDocumentList);
                stats.documents_panel_runs += 1;
                match action {
                    DocumentsPanelAction::SwitchTabsAndEscape => {
                        if let Some(files) = cx.debug_bounds("documents-tab-files") {
                            cx.simulate_click(files.center(), Modifiers::none());
                            cx.run_until_parked();
                        }
                        if let Some(folder) = cx.debug_bounds("documents-folder-row-0") {
                            cx.simulate_click(folder.center(), Modifiers::none());
                            cx.run_until_parked();
                        }
                        if let Some(up) = cx.debug_bounds("documents-folder-up") {
                            cx.simulate_click(up.center(), Modifiers::none());
                            cx.run_until_parked();
                        }
                        if let Some(recent) = cx.debug_bounds("documents-tab-recent") {
                            cx.simulate_click(recent.center(), Modifiers::none());
                            cx.run_until_parked();
                        }
                        cx.simulate_keystrokes("escape");
                        rig.drain(cx);
                    }
                    DocumentsPanelAction::OpenRecentRow => {
                        if let Some(row) = cx.debug_bounds("documents-recent-row-0") {
                            cx.simulate_click(row.center(), Modifiers::none());
                            rig.drain(cx);
                            let _ = rig.close_extra_windows(cx);
                        } else {
                            cx.simulate_keystrokes("escape");
                            rig.drain(cx);
                        }
                    }
                    DocumentsPanelAction::RemoveRecentRow => {
                        if let Some(remove) = cx.debug_bounds("documents-recent-remove-0") {
                            cx.simulate_click(remove.center(), Modifiers::none());
                            rig.drain(cx);
                        }
                        cx.simulate_keystrokes("escape");
                        rig.drain(cx);
                    }
                    DocumentsPanelAction::ClearRecent => {
                        if let Some(clear) = cx.debug_bounds("documents-clear-recent") {
                            cx.simulate_click(clear.center(), Modifiers::none());
                            rig.drain(cx);
                        }
                        cx.simulate_keystrokes("escape");
                        rig.drain(cx);
                    }
                }
            }
        }
        DesktopStep::HeaderThemeToggle => {
            if let Some(btn) = cx.debug_bounds("header-theme") {
                cx.simulate_click(btn.center(), Modifiers::none());
                cx.run_until_parked();
                cx.simulate_keystrokes("escape");
                rig.drain(cx);
            }
        }
        DesktopStep::OpenRecentAction { clear } => {
            rig.seed_recent_other();
            if *clear {
                cx.update(|window, cx| {
                    window.dispatch_action(Box::new(ClearRecentFiles), cx);
                });
            } else {
                let path = SharedString::from(rig.other_path.to_string_lossy().into_owned());
                cx.update(|window, cx| {
                    window.dispatch_action(Box::new(OpenRecentFile(path)), cx);
                });
            }
            rig.drain(cx);
            let _ = rig.close_extra_windows(cx);
            stats.open_recent_runs += 1;
        }
        DesktopStep::CompareDocuments => {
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
            let _ = rig.dismiss_prompts(cx, "OK");
            let _ = rig.close_extra_windows(cx);
            stats.compare_runs += 1;
        }
        DesktopStep::CheckForUpdates => {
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
            let _ = rig.dismiss_prompts(cx, "OK");
            stats.update_checks += 1;
        }
        DesktopStep::PickImage => {
            cx.update(|window, cx| {
                rig.shell.update(cx, |shell, cx| {
                    shell.run(Command::Editor(EditorCommand::OpenInsertImage), window, cx);
                });
            });
            rig.drain(cx);
            stats.insert_images += 1;
        }
        DesktopStep::OpenUrl => {
            cx.update(|window, cx| {
                rig.shell.update(cx, |shell, cx| {
                    shell.run(
                        Command::Host(HostAction::OpenUrl {
                            url: "https://example.com/fuzz".to_owned(),
                        }),
                        window,
                        cx,
                    );
                });
            });
            rig.drain(cx);
            stats.reached_host_actions.insert(HostActionKind::OpenUrl);
        }
        DesktopStep::CloseDocumentGuard => {
            // Make dirty first so CloseDocument exercises the real close-guard prompt and Cancel
            // keeps the fuzz window open cleanly.
            rig.view.update(cx, |v, cx| {
                let _ = v.dispatch(EditorCommand::InsertText("!".to_owned()), cx);
            });
            rig.drain(cx);
            cx.update(|window, cx| {
                rig.shell.update(cx, |shell, cx| {
                    shell.run(Command::Host(HostAction::CloseDocument), window, cx);
                });
            });
            rig.drain(cx);
            assert!(
                cx.has_pending_prompt(),
                "dirty CloseDocument must trigger close-guard prompt"
            );
            let _ = rig.dismiss_prompts(cx, "Cancel");
            stats
                .reached_host_actions
                .insert(HostActionKind::CloseDocument);
        }
        DesktopStep::Escape => {
            cx.simulate_keystrokes("escape");
            rig.drain(cx);
        }
    }
}

fn run_desktop_sweep(cx: &mut TestAppContext, seeds: u64, steps_per_seed: usize) {
    let docs: Vec<(InitialDoc, Vec<u8>)> = InitialDoc::ALL
        .into_iter()
        .map(|kind| (kind, kind.build()))
        .collect();
    let checker = PackageCheck::of(Target::default()).expect("default target package check");
    let (rig, cx) = open_desktop_rig(cx, "desktop-fuzz-mac", OperatingSystem::Mac, &docs[1].1);
    let desktop_caps = rig.hosted.read_with(cx, |h, _| h.host().capabilities());
    let mut stats = DesktopSweepStats::default();

    for seed in 0..seeds {
        let (_, docx) = &docs[(seed as usize) % docs.len()];
        rig.reset_document(cx, docx);
        let mut rng = Rng::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2026_1221);
        let mut trace = Vec::with_capacity(steps_per_seed);

        assert_desktop_invariants(&rig, cx, seed, 0, &trace);

        for step_idx in 0..steps_per_seed {
            let step = generate_desktop_step(&mut rng, &rig, cx);
            trace.push(step.clone());
            execute_desktop_step(&rig, cx, &step, &mut stats);
            assert_desktop_invariants(&rig, cx, seed, step_idx + 1, &trace);
        }

        // Save cleanly and validate both live bytes and persisted on-disk DOCX via PackageCheck.
        cx.update(|window, cx| {
            rig.shell.update(cx, |shell, cx| {
                shell.run(Command::Editor(EditorCommand::SaveNow), window, cx);
            });
        });
        rig.drain(cx);
        if let Some(path) = rig.current_path(cx) {
            rig.assert_valid_docx_file(&path, &checker, &format!("desktop-fuzz-seed-{seed}"));
        }
    }

    // Mandatory runtime coverage gate across the desktop stateful fuzz sweep.
    let missing_host_actions: Vec<HostActionKind> = HostActionKind::ALL
        .into_iter()
        .filter(|kind| desktop_caps.supports(*kind) && !stats.reached_host_actions.contains(kind))
        .collect();
    assert!(
        missing_host_actions.is_empty(),
        "Desktop stateful fuzzer did not reach all desktop HostActionKind::ALL variants: {missing_host_actions:?}\nstats={stats:?}"
    );
    assert!(stats.title_renames > 0, "expected title renames: {stats:?}");
    assert!(stats.title_cancels > 0, "expected title cancels: {stats:?}");
    assert!(
        stats.titlebar_opens > 0,
        "expected titlebar opens: {stats:?}"
    );
    assert!(
        stats.titlebar_saves > 0,
        "expected titlebar saves: {stats:?}"
    );
    assert!(
        stats.titlebar_prints > 0,
        "expected titlebar prints: {stats:?}"
    );
    assert!(
        stats.autosave_flushes > 0,
        "expected autosave flushes: {stats:?}"
    );
    assert!(
        stats.documents_panel_runs > 0,
        "expected Documents panel runs: {stats:?}"
    );
    assert!(
        stats.open_recent_runs > 0,
        "expected Open Recent runs: {stats:?}"
    );
    assert!(
        stats.compare_runs > 0,
        "expected Compare documents runs: {stats:?}"
    );
    assert!(
        stats.update_checks > 0,
        "expected Check for updates runs: {stats:?}"
    );
    assert!(
        stats.insert_images > 0,
        "expected Insert image runs: {stats:?}"
    );
}

/// Fast deterministic desktop stateful fuzz sweep on the real macOS-mode `DesktopHost` stack
/// (10 seeds x 40 steps, draining deferred GPUI tasks + export lanes after every step and
/// asserting 100% coverage of desktop `HostActionKind::ALL` + desktop UI workflows).
#[gpui::test]
fn desktop_macos_stateful_fuzzer_default_sweep(cx: &mut TestAppContext) {
    run_desktop_sweep(cx, 10, 40);
}

/// Deep configurable desktop stateful fuzz sweep:
/// `DESKTOP_FUZZ_SEEDS=60 DESKTOP_FUZZ_STEPS=120 cargo test --test interaction desktop_macos_stateful_fuzzer_deep_sweep -- --ignored --nocapture`
#[gpui::test]
#[ignore = "deep desktop stateful fuzz sweep; configure with DESKTOP_FUZZ_SEEDS and DESKTOP_FUZZ_STEPS"]
fn desktop_macos_stateful_fuzzer_deep_sweep(cx: &mut TestAppContext) {
    let seeds = std::env::var("DESKTOP_FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(60);
    let steps = std::env::var("DESKTOP_FUZZ_STEPS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(120);
    run_desktop_sweep(cx, seeds, steps);
}
