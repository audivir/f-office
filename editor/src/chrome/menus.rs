//! The menu bar: File, Edit, View, Insert, Format, Tools and Help, built from the command table,
//! in the header's row under the document's title, as f-office.org draws its menu bar.
//!
//! Alt+Shift and a menu's letter opens the menu, the pointer over another title opens that menu
//! once one is open, Left and Right move between the menus, and Escape closes them. A menu with no
//! command that the view and its host support is not drawn.
//!
//! A menu that closes with no item chosen gives the focus back to the document, and so does an
//! item that the document carries out. An item that moves the focus on keeps it there: Rename
//! in the header's title field, and an item whose host takes the keyboard for a field or a
//! dialog of its own.
//!
//! A toggle or a choice that is on shows a check mark at its left: Bold and the other text
//! toggles, the alignment, the paragraph style, the lists, and the toggles and choices of View. A
//! menu with no item checked has no column for the mark, so its labels sit at its left edge.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, DismissEvent, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored,
    canvas, deferred, div, prelude::FluentBuilder as _, px,
};
use gpui_base::actions::{Cancel, SelectLeft, SelectRight};
use gpui_component::{
    Selectable as _,
    button::{Button, ButtonVariants as _},
    kbd::Kbd,
    menu::{PopupMenu, PopupMenuItem},
};

use super::browser_keys::KeyHost;
use super::command::{Command, has_pagination, pressed, subscript, superscript};
use super::command_table::{
    ClearRecentFiles, OpenRecentFile, RunCommand, TopMenu, row, rows, same_zoom, submenu_label,
};
use super::table_picker::TablePicker;
use super::{ChromeConfig, ChromeState, EditorShell, RecentDocument};
use crate::contract::{
    EditingMode, EditorCommand, HostAction, ListKind, SelectionFormat, SyncStatus,
};
use crate::i18n::{MessageKey, is_rtl, t};
use crate::theme::size;

/// The key context of the menu bar, where Left, Right and Escape move between the menus.
const MENU_BAR_CONTEXT: &str = "EditorMenuBar";

/// The space at each side of a menu's title inside its box (`px-1.5`), as f-office.org's menu
/// bar draws it.
const MENU_TEXT_INSET: f32 = 6.0;

/// The menu bar's state: the open menu and its popup.
#[derive(Default)]
pub(super) struct MenuBarState {
    open: Option<TopMenu>,
    popup: Option<Entity<PopupMenu>>,
    _dismiss: Option<Subscription>,
    insert_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl MenuBarState {
    /// Closes the open menu.
    pub(super) fn close(&mut self) {
        self.open = None;
        self.popup = None;
        self._dismiss = None;
    }

    /// The open menu.
    pub fn open(&self) -> Option<TopMenu> {
        self.open
    }

    /// Last painted window bounds of the `Insert` menu title button, if rendered.
    pub(super) fn insert_bounds(&self) -> Option<Bounds<Pixels>> {
        self.insert_bounds.get()
    }
}

/// One item of a menu, with the state that it shows now.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MenuEntry {
    command: Command,
    label: SharedString,
    path: &'static [&'static str],
    top_group: u8,
    group: u8,
    enabled: bool,
    checked: Option<bool>,
}

/// Whether the paragraphs can move left: not at the left margin, unless they are in a list, whose
/// items move up a level.
fn can_decrease_indent(format: &SelectionFormat) -> bool {
    format.list_kind.is_some() || format.indent_start_twips.is_none_or(|left| left > 0)
}

/// Whether the state allows a command: Cut without a selection, and a table command or a
/// setting of the border pen outside a table, show as off, as in Word.
pub(super) fn enabled(command: &Command, state: &ChromeState) -> bool {
    match command {
        Command::Editor(EditorCommand::Undo) => state.can_undo,
        Command::Editor(EditorCommand::Redo) => state.can_redo,
        Command::Editor(
            EditorCommand::Cut | EditorCommand::Copy | EditorCommand::DeleteSelection,
        ) => state.has_selection,
        Command::Editor(
            EditorCommand::EditTable(_)
            | EditorCommand::OpenTableProperties
            | EditorCommand::SetCellSize { .. }
            | EditorCommand::ApplyBorderPen(_)
            | EditorCommand::SetCellBorders { .. }
            | EditorCommand::SetBorderPenStyle(_)
            | EditorCommand::SetBorderPenWidth(_)
            | EditorCommand::SetBorderPenColor(_),
        ) => state.in_table,
        Command::Editor(EditorCommand::DecreaseIndent) => can_decrease_indent(&state.format),
        Command::Editor(EditorCommand::PasteFormatting) => state.has_copied_formatting,
        Command::Editor(EditorCommand::SetEditingMode(mode)) => state.access.allows(*mode),
        Command::Editor(EditorCommand::OpenCommentDraft) => {
            state.view.editing_mode != EditingMode::Viewing
        }
        _ => true,
    }
}

/// Whether a menu item shows a check mark, for the items that can show one: a toggle shows it
/// while it is on, and a choice while it is the selection's.
pub fn checked(command: &Command, state: &ChromeState) -> Option<bool> {
    let Command::Editor(command) = command else {
        return None;
    };
    let view = &state.view;
    let format = &state.format;
    match command {
        EditorCommand::ToggleBold => Some(pressed(format.bold)),
        EditorCommand::ToggleItalic => Some(pressed(format.italic)),
        EditorCommand::ToggleUnderline => Some(pressed(format.underline)),
        EditorCommand::ToggleStrikethrough => Some(pressed(format.strike)),
        EditorCommand::ToggleSuperscript => Some(pressed(superscript(format))),
        EditorCommand::ToggleSubscript => Some(pressed(subscript(format))),
        EditorCommand::Align(alignment) => Some(format.alignment == Some(*alignment)),
        EditorCommand::ApplyStyle(style) => Some(format.style == Some(*style)),
        EditorCommand::ToggleNumberedList => Some(format.list_kind == Some(ListKind::Numbered)),
        EditorCommand::ToggleBulletedList => Some(format.list_kind == Some(ListKind::Bulleted)),
        EditorCommand::ToggleRuler => Some(view.show_ruler),
        EditorCommand::ToggleFormattingMarks => Some(view.show_formatting_marks),
        EditorCommand::SetZoom(level) => Some(same_zoom(view.zoom, *level)),
        EditorCommand::SetTheme(mode) => Some(view.theme == *mode),
        EditorCommand::SetMeasurementUnit(unit) => Some(view.unit == *unit),
        EditorCommand::SetLineSpacing(preset) => {
            Some(format.line_spacing == Some(preset.to_spacing()))
        }
        EditorCommand::TogglePagination(flag) => Some(has_pagination(format, *flag)),
        EditorCommand::SetColumns(columns) => Some(state.page_setup.columns == *columns),
        EditorCommand::TogglePaintFormat => Some(view.paint_format_active),
        EditorCommand::SetEditingMode(mode) => Some(view.editing_mode == *mode),
        EditorCommand::SetBorderPenStyle(style) => Some(view.border_pen.style == *style),
        EditorCommand::SetBorderPenWidth(width) => {
            Some(view.border_pen.width_eighth_points == *width)
        }
        EditorCommand::SetBorderPenColor(color) => Some(view.border_pen.color == *color),
        _ => None,
    }
}

/// The localized label of a menu item, for the items whose label follows the selection.
fn label(
    command: &Command,
    localized: SharedString,
    format: &SelectionFormat,
    cx: &App,
) -> SharedString {
    match command {
        Command::Editor(EditorCommand::ToggleSpaceBefore) if format.has_space_before => {
            t(cx, MessageKey::EditorCmdRemoveSpaceBefore)
        }
        Command::Editor(EditorCommand::ToggleSpaceAfter) if format.has_space_after => {
            t(cx, MessageKey::EditorCmdRemoveSpaceAfter)
        }
        _ => localized,
    }
}

/// Formats a recent document label for menus, appending the abbreviated parent folder only when
/// two recent entries share the same document title.
pub(super) fn recent_menu_label(doc: &RecentDocument, all: &[RecentDocument]) -> SharedString {
    let duplicate = all
        .iter()
        .filter(|other| other.title == doc.title)
        .take(2)
        .count()
        > 1;
    if duplicate && !doc.folder.is_empty() {
        format!("{} — {}", doc.title, doc.folder).into()
    } else {
        doc.title.clone()
    }
}

/// Optional top-level menu extras (table-size picker submenu, `File -> Open Recent` submenu,
/// and the document's action-context focus handle).
#[derive(Default)]
struct FillExtras<'a> {
    table_picker: Option<&'a Entity<TablePicker>>,
    recent_files: Option<&'a [RecentDocument]>,
    document_focus: Option<&'a FocusHandle>,
}

/// Adds the entries at one depth of a menu: the items, and a submenu for each run of entries
/// that share the next part of their path, with a line between groups.
pub(super) fn fill(
    menu: PopupMenu,
    entries: &[MenuEntry],
    depth: usize,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    fill_entries(menu, entries, depth, &FillExtras::default(), window, cx)
}

fn fill_entries(
    mut menu: PopupMenu,
    entries: &[MenuEntry],
    depth: usize,
    extras: &FillExtras<'_>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut last_group = None;
    let mut index = 0;
    while let Some(entry) = entries.get(index) {
        let group = if depth == 0 {
            entry.top_group
        } else {
            entry.group
        };
        if last_group.is_some_and(|last| last != group) {
            menu = menu.separator();
        }
        last_group = Some(group);
        match entry.path.get(depth) {
            Some(name) => {
                let end = entries
                    .iter()
                    .skip(index)
                    .position(|other| other.path.get(depth) != Some(name))
                    .map_or(entries.len(), |count| index + count);
                let children: Vec<MenuEntry> = entries
                    .get(index..end)
                    .map(<[MenuEntry]>::to_vec)
                    .unwrap_or_default();
                menu = menu.submenu(
                    submenu_label(name, cx),
                    window,
                    cx,
                    move |submenu, window, cx| fill(submenu, &children, depth + 1, window, cx),
                );
                index = end;
            }
            None => {
                if matches!(
                    entry.command,
                    Command::Editor(EditorCommand::OpenInsertTable)
                ) && let Some(picker) = extras.table_picker.cloned()
                {
                    let parent_menu = cx.entity().downgrade();
                    let document = extras.document_focus.cloned();
                    menu = menu.submenu(
                        entry.label.clone(),
                        window,
                        cx,
                        move |mut submenu, window, cx| {
                            if let Some(document) = document.clone() {
                                submenu = submenu.action_context(document);
                            }
                            let submenu_entity = cx.entity();
                            picker.update(cx, |picker, cx| {
                                picker.attach_submenu(
                                    parent_menu.clone(),
                                    &submenu_entity,
                                    window,
                                    cx,
                                );
                            });
                            let picker_for_render = picker.clone();
                            submenu.item(
                                PopupMenuItem::element(move |_, _| picker_for_render.clone())
                                    .disabled(true),
                            )
                        },
                    );
                    index += 1;
                    continue;
                }
                let action = Box::new(RunCommand(entry.command.clone()));
                if matches!(entry.command, Command::Paste(_)) {
                    let host = KeyHost::current(cx);
                    let kbd = row(&entry.command)
                        .and_then(|found| found.keys.first().copied())
                        .and_then(|key| host.keystrokes(key))
                        .and_then(|strokes| strokes.into_iter().next());
                    let label = entry.label.clone();
                    let label_render = label.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_6()
                                .w_full()
                                .child(label_render.clone())
                                .children(kbd.clone().map(Kbd::new))
                        })
                        .accessibility_label(label)
                        .action(action)
                        .disabled(!entry.enabled),
                    );
                    index += 1;
                    continue;
                }
                menu = match entry.checked {
                    Some(checked) => menu.menu_with_check_and_disabled(
                        entry.label.clone(),
                        checked,
                        action,
                        !entry.enabled,
                    ),
                    None => menu.menu_with_disabled(entry.label.clone(), action, !entry.enabled),
                };
                if depth == 0
                    && matches!(entry.command, Command::Host(HostAction::OpenFile))
                    && let Some(recent) = extras.recent_files
                {
                    let recent_owned = recent.to_vec();
                    let document = extras.document_focus.cloned();
                    menu = menu.submenu(
                        t(cx, MessageKey::EditorMenuOpenRecent),
                        window,
                        cx,
                        move |mut submenu, _, cx| {
                            if let Some(document) = document.clone() {
                                submenu = submenu.action_context(document);
                            }
                            if recent_owned.is_empty() {
                                submenu.item(
                                    PopupMenuItem::new(t(
                                        cx,
                                        MessageKey::EditorDocumentsEmptyTitle,
                                    ))
                                    .disabled(true),
                                )
                            } else {
                                for doc in &recent_owned {
                                    let label = recent_menu_label(doc, &recent_owned);
                                    submenu = submenu.menu_with_check(
                                        label,
                                        doc.is_current,
                                        Box::new(OpenRecentFile(doc.path.clone())),
                                    );
                                }
                                submenu.separator().menu(
                                    t(cx, MessageKey::EditorDocumentsClearRecent),
                                    Box::new(ClearRecentFiles),
                                )
                            }
                        },
                    );
                }
                index += 1;
            }
        }
    }
    menu
}

/// The items of the submenu with the given name, which a toolbar control shows as its own menu,
/// and the depth of that submenu in its menu.
pub(super) fn entries_under(
    shell: &EditorShell,
    menu: TopMenu,
    name: &str,
    state: &ChromeState,
    cx: &App,
) -> (Vec<MenuEntry>, usize) {
    let mut depth = 0;
    let entries = shell
        .menu_entries(menu, state, cx)
        .into_iter()
        .filter(
            |entry| match entry.path.iter().position(|part| *part == name) {
                Some(index) => {
                    depth = index + 1;
                    true
                }
                None => false,
            },
        )
        .collect();
    (entries, depth)
}

/// The group of the page's own items, after every group of the menu's own items.
const CUSTOM_GROUP: u8 = u8::MAX;

/// Builds the entries of a menu from the command table and the page's custom items, stably
/// sorted by `top_group`. `Save to Drive` is hidden whenever the window is already bound to Drive.
fn build_menu_entries(
    menu: TopMenu,
    state: &ChromeState,
    config: &ChromeConfig,
    available: impl Fn(&Command) -> bool,
    cx: &App,
) -> Vec<MenuEntry> {
    let table = rows().iter().filter_map(|row| {
        let place = row.place.filter(|place| place.menu == menu)?;
        if !available(&row.command) {
            return None;
        }
        Some(MenuEntry {
            command: row.command.clone(),
            label: label(&row.command, row.localized_label(cx), &state.format, cx),
            path: place.path,
            top_group: place.top_group,
            group: place.group,
            enabled: enabled(&row.command, state),
            checked: checked(&row.command, state),
        })
    });
    let page = config
        .custom_items()
        .iter()
        .filter(|item| {
            item.menu == menu
                && (item.id.as_ref() != super::SAVE_TO_DRIVE_ITEM_ID
                    || matches!(state.sync, SyncStatus::Local { .. }))
        })
        .map(|item| MenuEntry {
            command: Command::Custom(item.id.clone()),
            label: item.localized_label(cx),
            path: &[],
            top_group: item.top_group.unwrap_or(CUSTOM_GROUP),
            group: 0,
            enabled: true,
            checked: None,
        });
    let mut entries: Vec<MenuEntry> = table.chain(page).collect();
    entries.sort_by_key(|entry| entry.top_group);
    entries
}

impl EditorShell {
    /// The items of a menu that the chrome offers, with their state, and the page's own items
    /// placed in their assigned group or in a trailing group.
    fn menu_entries(&self, menu: TopMenu, state: &ChromeState, cx: &App) -> Vec<MenuEntry> {
        build_menu_entries(
            menu,
            state,
            self.config(),
            |cmd| self.available(cmd, cx),
            cx,
        )
    }

    /// The menus that hold at least one command that the chrome offers or an item of the page.
    pub fn menus(&self, cx: &App) -> Vec<TopMenu> {
        TopMenu::ALL
            .into_iter()
            .filter(|menu| {
                rows().iter().any(|row| {
                    row.place.is_some_and(|place| place.menu == *menu)
                        && self.available(&row.command, cx)
                }) || self
                    .config()
                    .custom_items()
                    .iter()
                    .any(|item| item.menu == *menu)
            })
            .collect()
    }

    /// The open menu of the menu bar.
    pub fn open_menu_title(&self) -> Option<TopMenu> {
        self.menu_bar.open()
    }

    /// Opens a menu of the menu bar with the focus in it.
    pub fn open_menu(&mut self, menu: TopMenu, window: &mut Window, cx: &mut Context<Self>) {
        if !self.menus(cx).contains(&menu) {
            return;
        }
        let state = self.state(cx);
        let entries = self.menu_entries(menu, &state, cx);
        let document = self.target.focus.clone();
        let table_picker = (menu == TopMenu::Insert).then(|| {
            self.table_picker.update(cx, |picker, cx| {
                picker.reset(cx);
            });
            self.table_picker.clone()
        });
        let recent_files = (menu == TopMenu::File && self.config().in_app_documents_panel)
            .then(|| (self.target.recent_documents)(cx));
        let popup = PopupMenu::build(window, cx, move |popup, window, cx| {
            let extras = FillExtras {
                table_picker: table_picker.as_ref(),
                recent_files: recent_files.as_deref(),
                document_focus: Some(&document),
            };
            fill_entries(popup, &entries, 0, &extras, window, cx)
                .action_context(document.clone())
                .accessibility_label(menu.localized_label(cx))
        });
        // The popup gives the focus back to the document itself, its action context, before it
        // runs an item and when it closes with none, so its close leaves the focus where the
        // item put it: in the header's title field, or with the host for its own field.
        let dismiss = cx.subscribe_in(
            &popup,
            window,
            |shell: &mut EditorShell, _, _: &DismissEvent, _, cx| {
                shell.menu_bar.close();
                shell.bars.notify_header(cx);
                cx.notify();
            },
        );
        popup.read(cx).focus_handle(cx).focus(window, cx);
        self.menu_bar.open = Some(menu);
        self.menu_bar.popup = Some(popup);
        self.menu_bar._dismiss = Some(dismiss);
        self.bars.notify_header(cx);
        cx.notify();
    }

    fn toggle_menu(&mut self, menu: TopMenu, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_bar.open == Some(menu) {
            self.menu_bar.close();
            self.focus_document(window, cx);
            self.bars.notify_header(cx);
            cx.notify();
        } else {
            self.open_menu(menu, window, cx);
        }
    }

    fn step_menu(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.menu_bar.open else {
            return;
        };
        let menus = self.menus(cx);
        let Some(index) = menus.iter().position(|menu| *menu == open) else {
            return;
        };
        let count = menus.len();
        let next = if forward {
            (index + 1) % count
        } else {
            (index + count - 1) % count
        };
        if let Some(menu) = menus.get(next).copied() {
            self.open_menu(menu, window, cx);
        }
    }

    /// The menu bar's row, which the header draws under the document's title.
    pub(super) fn render_menu_bar(
        &mut self,
        _: &ChromeState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl(cx);
        let titles: Vec<AnyElement> = self
            .menus(cx)
            .into_iter()
            .map(|menu| self.render_menu_title(menu, rtl, cx))
            .collect();
        let bar = div()
            .id("menu-bar")
            .debug_selector(|| "menu-bar".to_owned())
            .key_context(MENU_BAR_CONTEXT)
            .on_action(cx.listener(|shell, _: &SelectLeft, window, cx| {
                // In RTL, Left moves visually left to the next menu; in LTR, to the previous menu.
                shell.step_menu(is_rtl(cx), window, cx);
            }))
            .on_action(cx.listener(|shell, _: &SelectRight, window, cx| {
                // In RTL, Right moves visually right to the previous menu; in LTR, to the next menu.
                shell.step_menu(!is_rtl(cx), window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.menu_bar.close();
                shell.focus_document(window, cx);
                shell.bars.notify_header(cx);
                cx.notify();
            }))
            .flex();
        let bar = if rtl {
            bar.flex_row_reverse()
        } else {
            bar.flex_row()
        };
        bar.flex_none()
            .items_center()
            .h(px(size::MENU_ROW))
            .gap_0p5()
            .children(titles)
    }

    fn render_menu_title(&self, menu: TopMenu, rtl: bool, cx: &mut Context<Self>) -> AnyElement {
        let is_open = self.menu_bar.open == Some(menu);
        let popup = self.menu_bar.popup.clone().filter(|_| is_open);
        div()
            .id(menu.label())
            .debug_selector(move || format!("menu-{}", menu.label()))
            .relative()
            .when(menu == TopMenu::Insert, |title| {
                let insert_bounds = Rc::clone(&self.menu_bar.insert_bounds);
                title.child(
                    canvas(
                        move |bounds, _, _| {
                            insert_bounds.set(Some(bounds));
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .child(
                Button::new(menu.label())
                    .ghost()
                    .h(px(size::MENU_ROW))
                    .px(px(MENU_TEXT_INSET))
                    .rounded(px(size::RADIUS_CONTROL - 2.0))
                    .text_size(px(size::TEXT))
                    .label(menu.localized_label(cx))
                    .selected(is_open)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |shell, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            shell.toggle_menu(menu, window, cx);
                        }),
                    )
                    .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                        if !matches!(event, ClickEvent::Mouse(_)) {
                            shell.toggle_menu(menu, window, cx);
                        }
                    })),
            )
            .on_hover(cx.listener(move |shell, hovered: &bool, window, cx| {
                let other_open = shell.menu_bar.open.is_some_and(|open| open != menu);
                if *hovered && other_open {
                    shell.open_menu(menu, window, cx);
                }
            }))
            .when_some(popup, |title, popup| {
                let menu_popup = div()
                    .debug_selector(|| "menu-popup".to_owned())
                    .occlude()
                    .top_1()
                    .child(popup);
                if rtl {
                    title.child(
                        div().absolute().right_0().top_full().child(deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.0))
                                .child(menu_popup),
                        )),
                    )
                } else {
                    title.child(deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.0))
                            .child(menu_popup),
                    ))
                }
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::chrome::{CustomItem, SAVE_TO_DRIVE_ITEM_ID, test_chrome_state};

    #[gpui::test]
    fn file_menu_orders_save_and_save_to_drive_in_group_one_and_hides_drive_item_when_bound(
        cx: &mut TestAppContext,
    ) {
        let mut config = ChromeConfig::full();
        config
            .add_item(CustomItem {
                id: SharedString::new_static(SAVE_TO_DRIVE_ITEM_ID),
                menu: TopMenu::File,
                top_group: Some(1),
                label: SharedString::new_static("Save to Drive"),
                key: None,
            })
            .expect("saveToDrive item");
        let state = test_chrome_state("Draft", None);

        let local_entries: Vec<(String, u8)> = cx.read(|cx| {
            build_menu_entries(TopMenu::File, &state, &config, |cmd| !config.hides(cmd), cx)
                .into_iter()
                .filter(|entry| entry.path.is_empty())
                .map(|entry| (entry.label.to_string(), entry.top_group))
                .collect()
        });
        assert_eq!(
            local_entries,
            vec![
                ("New".to_owned(), 0),
                ("Open…".to_owned(), 0),
                ("Save".to_owned(), 1),
                ("Save to Drive".to_owned(), 1),
                ("Rename".to_owned(), 2),
                ("Download (.docx)".to_owned(), 2),
                ("Page setup".to_owned(), 3),
                ("Print…".to_owned(), 3),
                ("Move to trash".to_owned(), 4),
                ("Close".to_owned(), 4),
            ]
        );

        for bound_sync in [SyncStatus::Saved, SyncStatus::Saving] {
            let mut bound_state = state.clone();
            bound_state.sync = bound_sync;
            let bound_entries: Vec<String> = cx.read(|cx| {
                build_menu_entries(
                    TopMenu::File,
                    &bound_state,
                    &config,
                    |cmd| !config.hides(cmd),
                    cx,
                )
                .into_iter()
                .filter(|entry| entry.path.is_empty())
                .map(|entry| entry.label.to_string())
                .collect()
            });
            assert!(
                !bound_entries.iter().any(|label| label == "Save to Drive"),
                "Save to Drive must be hidden on Drive-bound windows"
            );
            assert!(
                bound_entries.iter().any(|label| label == "Save"),
                "Save remains visible on Drive-bound windows"
            );
        }

        // Web viewers that hide SaveNow omit Save cleanly without disturbing other groups.
        let mut hidden_save = ChromeConfig::full();
        hidden_save.hide("save").expect("save command id");
        let web_entries: Vec<String> = cx.read(|cx| {
            build_menu_entries(
                TopMenu::File,
                &state,
                &hidden_save,
                |cmd| !hidden_save.hides(cmd),
                cx,
            )
            .into_iter()
            .filter(|entry| entry.path.is_empty())
            .map(|entry| entry.label.to_string())
            .collect()
        });
        assert!(!web_entries.iter().any(|label| label == "Save"));
    }
}
