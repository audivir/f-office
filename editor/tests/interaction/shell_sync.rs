//! Full-stack synchronization tests across the real `EditorShell -> HostedView -> EditorView`
//! observer boundary: every `EditorView`-direct mutation (right-click page menu, pointer click
//! into/out of a table or onto formatted text, Ctrl+wheel zoom, Escape canceling Format Painter,
//! and direct paste) must notify `EditorShell` and update rendered chrome state on the same tick
//! without waiting for a second event.

use std::time::Duration;

use f_office_editor::chrome::command::Command;
use f_office_editor::clipboard::PasteKind;
use f_office_editor::contract::{EditorCommand, Fragment, TriState, UiDialog};
use f_office_editor::view::EditorView;
use f_office_editor::viewport::GESTURE_PAUSE_MS;
use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext,
    TouchPhase, VisualTestContext, point, px,
};

use crate::support::{
    caret_point, character_point, open_shell, paste_payload, place_caret, plain, select, text,
    with_body,
};

/// A right click at `at`, which opens `EditorView`'s page context menu.
fn right_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

/// Chooses the enabled item named `label` from `EditorView`'s open page context menu.
fn choose_page_menu_item(view: &Entity<EditorView>, cx: &mut VisualTestContext, label: &str) {
    let enabled: Vec<&'static str> = view.read_with(cx, |view, _| {
        view.page_menu()
            .into_iter()
            .flatten()
            .filter(|&(_, enabled)| enabled)
            .map(|(item, _)| item.label())
            .collect()
    });
    let downs = 1 + enabled
        .iter()
        .position(|&item| item == label)
        .unwrap_or_else(|| panic!("{label} is enabled in {enabled:?}"));
    cx.simulate_keystrokes(&vec!["down"; downs].join(" "));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

/// Builds a document with a 2x2 table ("A1" in cell 0,0) followed by a plain body paragraph.
fn doc_with_table_and_body() -> Vec<u8> {
    with_body(concat!(
        r"<w:tbl><w:tblGrid><w:gridCol w:w='4000'/><w:gridCol w:w='4000'/></w:tblGrid>",
        r"<w:tr><w:tc><w:p><w:r><w:t>CellA1</w:t></w:r></w:p></w:tc>",
        r"<w:tc><w:p><w:r><w:t>CellB1</w:t></w:r></w:p></w:tc></w:tr>",
        r"<w:tr><w:tc><w:p><w:r><w:t>CellA2</w:t></w:r></w:p></w:tc>",
        r"<w:tc><w:p><w:r><w:t>CellB2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
        r"<w:p><w:r><w:t>OutsideBody</w:t></w:r></w:p>",
    ))
}

/// Builds a document with a bold 24pt paragraph followed by a plain 11pt paragraph.
fn doc_with_bold_and_plain() -> Vec<u8> {
    with_body(concat!(
        r"<w:p><w:r><w:rPr><w:b/><w:sz w:val='48'/><w:szCs w:val='48'/></w:rPr><w:t>BoldTitle</w:t></w:r></w:p>",
        r"<w:p><w:r><w:rPr><w:sz w:val='22'/><w:szCs w:val='22'/></w:rPr><w:t>PlainBody</w:t></w:r></w:p>",
    ))
}

#[gpui::test]
fn right_click_table_properties_opens_dialog_in_real_shell_on_same_tick(cx: &mut TestAppContext) {
    let (rig, cx) = open_shell(cx, &doc_with_table_and_body());
    let in_cell = character_point(&rig.view, cx, 1);
    rig.take_shell_notifies();

    right_click(cx, in_cell);
    choose_page_menu_item(&rig.view, cx, "Table properties");

    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified immediately when EditorView runs Table properties"
    );
    assert_eq!(
        rig.shell
            .read_with(cx, |shell, cx| shell.state(cx).view.active_dialog),
        Some(UiDialog::TableProperties)
    );
    assert!(
        cx.debug_bounds("dialog").is_some(),
        "Table properties dialog must render immediately with no second event"
    );
    assert!(
        cx.debug_bounds("table-row-height").is_some(),
        "Table properties fields must render immediately"
    );
}

#[gpui::test]
fn right_click_insert_link_and_edit_items_sync_real_shell_immediately(cx: &mut TestAppContext) {
    let (rig, cx) = open_shell(cx, &plain(&["hello world"]));
    let on_world = character_point(&rig.view, cx, 7);
    select(&rig.view, cx, 6, 11);
    rig.take_shell_notifies();

    // Right-click -> Insert link opens the link popover in EditorShell immediately.
    right_click(cx, on_world);
    choose_page_menu_item(&rig.view, cx, "Insert link");
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified immediately on right-click Insert link"
    );
    assert!(
        cx.debug_bounds("link-popover").is_some(),
        "Link popover must render immediately after right-click Insert link"
    );

    // Close popover, then right-click -> Cut updates can_undo in EditorShell immediately.
    rig.shell.update_in(cx, |shell, window, cx| {
        shell.run(Command::Editor(EditorCommand::CloseDialog), window, cx);
    });
    cx.run_until_parked();
    let on_hello = character_point(&rig.view, cx, 2);
    select(&rig.view, cx, 0, 5);
    rig.take_shell_notifies();

    right_click(cx, on_hello);
    choose_page_menu_item(&rig.view, cx, "Cut");
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified immediately on right-click Cut"
    );
    assert!(
        rig.shell
            .read_with(cx, |shell, cx| shell.state(cx).can_undo),
        "Undo must be enabled in shell state after right-click Cut"
    );
}

#[gpui::test]
fn clicking_into_and_out_of_table_syncs_toolbar_table_group_immediately(cx: &mut TestAppContext) {
    let (rig, cx) = open_shell(cx, &doc_with_table_and_body());
    // Compute points in cell ("CellA1") and outside body ("OutsideBody").
    let full = text(&rig.view, cx);
    let cell_idx = full.find("CellA1").expect("table cell text");
    let body_idx = full.find("OutsideBody").expect("body text");
    let cell_pt = character_point(&rig.view, cx, cell_idx + 1);
    let body_pt = character_point(&rig.view, cx, body_idx + 1);

    // Start outside the table via shell command so toolbar-table starts hidden.
    cx.simulate_click(body_pt, Modifiers::none());
    cx.run_until_parked();
    rig.shell.update_in(cx, |shell, window, cx| {
        shell.run(Command::Editor(EditorCommand::CloseDialog), window, cx);
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("toolbar-table").is_none(),
        "toolbar-table starts hidden when caret is outside table"
    );
    rig.take_shell_notifies();

    // Direct pointer click into table cell must show toolbar-table on the same tick.
    cx.simulate_click(cell_pt, Modifiers::none());
    cx.run_until_parked();
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified on direct click into table cell"
    );
    assert!(
        cx.debug_bounds("toolbar-table").is_some(),
        "toolbar-table must appear immediately when clicking into a table"
    );

    // Direct pointer click back out to body paragraph must hide toolbar-table on the same tick.
    cx.simulate_click(body_pt, Modifiers::none());
    cx.run_until_parked();
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified on direct click out of table"
    );
    assert!(
        cx.debug_bounds("toolbar-table").is_none(),
        "toolbar-table must disappear immediately when clicking out of a table"
    );
}

#[gpui::test]
fn clicking_between_bold_and_plain_text_syncs_shell_format_immediately(cx: &mut TestAppContext) {
    let (rig, cx) = open_shell(cx, &doc_with_bold_and_plain());
    let full = text(&rig.view, cx);
    let bold_idx = full.find("BoldTitle").expect("bold paragraph");
    let plain_idx = full.find("PlainBody").expect("plain paragraph");
    let bold_pt = character_point(&rig.view, cx, bold_idx + 2);
    let plain_pt = character_point(&rig.view, cx, plain_idx + 2);

    // Click plain text first, then reset observer counter.
    cx.simulate_click(plain_pt, Modifiers::none());
    cx.run_until_parked();
    rig.take_shell_notifies();

    // Click onto bold 24pt text directly on EditorView.
    cx.simulate_click(bold_pt, Modifiers::none());
    cx.run_until_parked();
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified immediately when clicking onto bold text"
    );
    let bold_state = rig.shell.read_with(cx, |shell, cx| shell.state(cx));
    assert_eq!(bold_state.format.bold, TriState::On);
    assert_eq!(bold_state.format.font_size_half_pt, Some(48));

    // Click back onto plain 11pt text.
    cx.simulate_click(plain_pt, Modifiers::none());
    cx.run_until_parked();
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified immediately when clicking onto plain text"
    );
    let plain_state = rig.shell.read_with(cx, |shell, cx| shell.state(cx));
    assert_eq!(plain_state.format.bold, TriState::Off);
    assert_eq!(plain_state.format.font_size_half_pt, Some(22));
}

#[gpui::test]
fn ctrl_wheel_zoom_escape_paint_format_and_paste_sync_real_shell_immediately(
    cx: &mut TestAppContext,
) {
    let (rig, cx) = open_shell(cx, &plain(&["hello world"]));

    // 1. Ctrl+wheel zoom directly on EditorView canvas.
    let middle = rig
        .view
        .read_with(cx, |view, _| view.canvas_bounds().center());
    rig.take_shell_notifies();
    cx.simulate_event(ScrollEvent {
        position: middle,
        delta: ScrollDelta::Pixels(point(px(0.0), px(40.0))),
        modifiers: Modifiers::control(),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    cx.executor()
        .advance_clock(Duration::from_millis(GESTURE_PAUSE_MS + 1));
    cx.run_until_parked();
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified immediately on Ctrl+wheel zoom"
    );
    let zoomed = rig
        .shell
        .read_with(cx, |shell, cx| shell.state(cx).pages.zoom_percent);
    assert_ne!(zoomed, 100, "zoom must reflect Ctrl+wheel gesture");

    // 2. Escape canceling Format Painter directly in EditorView::on_key_down.
    rig.shell.update_in(cx, |shell, window, cx| {
        shell.run(
            Command::Editor(EditorCommand::TogglePaintFormat),
            window,
            cx,
        );
    });
    cx.run_until_parked();
    assert!(
        rig.shell
            .read_with(cx, |shell, cx| shell.state(cx).view.paint_format_active),
        "Format Painter must start armed"
    );
    rig.take_shell_notifies();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified immediately when Escape cancels Format Painter"
    );
    assert!(
        !rig.shell
            .read_with(cx, |shell, cx| shell.state(cx).view.paint_format_active),
        "Format Painter must disarm on Escape"
    );

    // 3. Direct paste into EditorView updates EditorShell (undo enabled) on the same tick.
    let at_start = caret_point(&rig.view, cx, 0);
    cx.simulate_click(at_start, Modifiers::none());
    cx.run_until_parked();
    place_caret(&rig.view, cx, 0);
    rig.take_shell_notifies();

    paste_payload(
        &rig.view,
        cx,
        Fragment::plain("Pasted "),
        PasteKind::Formatted,
    );
    assert!(
        rig.take_shell_notifies() > 0,
        "EditorShell must be notified immediately on direct paste"
    );
    assert!(
        rig.shell
            .read_with(cx, |shell, cx| shell.state(cx).can_undo),
        "Undo must be enabled in shell state after direct paste"
    );
}
