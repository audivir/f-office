//! Native macOS application menu bar built directly from the command table
//! ([`super::command_table`]).
//!
//! Follows Microsoft Word for Mac's menu conventions:
//! - Application menu (`F-Office`) first with `About F-Office`, `Services`, and `Quit F-Office`
//!   (`⌘Q`), omitting `About F-Office` from `Help`.
//! - Every `TopMenu` (`File`, `Edit`, `View`, `Insert`, `Format`, `Tools`, `Help`) with the same
//!   items, submenus (`MenuPlace::path`), and group separators (`top_group`, `group`) as the
//!   in-window menus, plus any desktop custom items (such as `Tools > Compare documents…`).
//! - GPUI automatically displays each item's first bound shortcut from the app keymap, and
//!   standard OS edit actions (`Cut`, `Copy`, `Paste`, `Select all`, `Undo`, `Redo`) carry their
//!   [`OsAction`] so macOS Open/Save dialogs keep standard text-editing shortcuts.

use gpui::{App, Menu, MenuItem, OsAction, SharedString, SystemMenuType};

use super::browser_keys::KeyHost;
use super::command::Command;
use super::command_table::{
    ClearRecentFiles, OpenRecentFile, Quit, RunCommand, TopMenu, row, rows, submenu_label,
};
use super::menus::recent_menu_label;
use super::{CHECK_FOR_UPDATES_ITEM_ID, ChromeConfig, RecentDocument};
use crate::channel::Channel;
use crate::clipboard::PasteKind;
use crate::contract::{EditorCommand, HostAction};
use crate::i18n::{MessageKey, t};

/// The name of the macOS application menu (displayed bold beside the Apple menu).
pub const APP_MENU_NAME: &str = Channel::CURRENT.app_name();

/// Group placed after every built-in group for host-added custom items.
const CUSTOM_GROUP: u8 = u8::MAX;

/// One flattened item to place into the native macOS menu tree.
struct NativeEntry {
    command: Command,
    label: SharedString,
    path: &'static [&'static str],
    top_group: u8,
    group: u8,
}

/// Builds the full native macOS menu bar from the command table for the given availability filter
/// and host configuration. No empty menu or empty submenu is emitted.
#[must_use]
pub fn build_macos_menus(
    available: &dyn Fn(&Command) -> bool,
    config: &ChromeConfig,
    host: KeyHost,
    cx: &App,
) -> Vec<Menu> {
    build_macos_menus_with_recent(available, config, host, &[], cx)
}

/// Builds the native macOS menu bar including the desktop `File -> Open Recent` submenu when
/// [`ChromeConfig::in_app_documents_panel`] is enabled.
#[must_use]
pub fn build_macos_menus_with_recent(
    available: &dyn Fn(&Command) -> bool,
    config: &ChromeConfig,
    host: KeyHost,
    recent: &[RecentDocument],
    cx: &App,
) -> Vec<Menu> {
    let mut menus = Vec::with_capacity(TopMenu::ALL.len() + 1);
    if let Some(app_menu) = build_app_menu(available, config, host, cx) {
        menus.push(app_menu);
    }
    for top in TopMenu::ALL {
        let entries = top_menu_entries(top, available, config, host, cx);
        let recent_for_menu =
            (top == TopMenu::File && config.in_app_documents_panel).then_some(recent);
        let items = build_level(&entries, 0, recent_for_menu, cx);
        if !items.is_empty() {
            menus.push(Menu::new(top.localized_label(cx)).items(items));
        }
    }
    menus
}

/// Applies the build-time channel app name to macOS app-menu labels (`About …`, `Quit …`)
/// while preserving localized Stable strings unchanged.
fn channel_app_label(label: SharedString) -> SharedString {
    if !Channel::CURRENT.is_preview() {
        return label;
    }
    if label.contains("F-Office") && !label.contains(APP_MENU_NAME) {
        return label.replace("F-Office", APP_MENU_NAME).into();
    }
    label
}

/// Builds the `F-Office` (or `F-Office Preview`) macOS application menu (`About …`,
/// `Check for updates…`, `Services`, `Quit …`), matching Word for Mac's application menu order.
fn build_app_menu(
    available: &dyn Fn(&Command) -> bool,
    config: &ChromeConfig,
    host: KeyHost,
    cx: &App,
) -> Option<Menu> {
    let mut items = Vec::new();
    let about_cmd = Command::Host(HostAction::About);
    if let Some(about_row) = row(&about_cmd)
        && host.offers_row(about_row.desktop_only)
        && available(&about_cmd)
    {
        items.push(MenuItem::action(
            channel_app_label(about_row.localized_label(cx)),
            RunCommand(about_cmd),
        ));
    }

    if let Some(check_item) = config.custom_item(CHECK_FOR_UPDATES_ITEM_ID) {
        let check_cmd = Command::Custom(check_item.id.clone());
        if available(&check_cmd) {
            items.push(MenuItem::action(
                check_item.localized_label(cx),
                RunCommand(check_cmd),
            ));
        }
    }

    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.push(MenuItem::os_submenu("Services", SystemMenuType::Services));

    if let Some(quit_row) = row(&Command::Quit)
        && host.offers_row(quit_row.desktop_only)
        && available(&Command::Quit)
    {
        items.push(MenuItem::separator());
        items.push(MenuItem::action(
            channel_app_label(quit_row.localized_label(cx)),
            Quit,
        ));
    }

    (!items.is_empty()).then(|| Menu::new(APP_MENU_NAME).items(items))
}

fn top_menu_entries(
    top: TopMenu,
    available: &dyn Fn(&Command) -> bool,
    config: &ChromeConfig,
    host: KeyHost,
    cx: &App,
) -> Vec<NativeEntry> {
    let mut entries: Vec<NativeEntry> = rows()
        .iter()
        .filter_map(|row| {
            let place = row.place.filter(|place| place.menu == top)?;
            // On macOS, About lives in the F-Office application menu (matching Word for Mac).
            if matches!(row.command, Command::Host(HostAction::About)) {
                return None;
            }
            if !host.offers_row(row.desktop_only) || !available(&row.command) {
                return None;
            }
            Some(NativeEntry {
                command: row.command.clone(),
                label: row.localized_label(cx),
                path: place.path,
                top_group: place.top_group,
                group: place.group,
            })
        })
        .collect();

    for item in config.custom_items().iter().filter(|item| item.menu == top) {
        // On macOS, Check for updates… lives right under About in the F-Office application menu.
        if item.id.as_ref() == CHECK_FOR_UPDATES_ITEM_ID {
            continue;
        }
        let command = Command::Custom(item.id.clone());
        if !available(&command) {
            continue;
        }
        entries.push(NativeEntry {
            command,
            label: item.localized_label(cx),
            path: &[],
            top_group: item.top_group.unwrap_or(CUSTOM_GROUP),
            group: 0,
        });
    }
    entries.sort_by_key(|entry| entry.top_group);
    entries
}

/// Converts a slice of [`NativeEntry`] items at submenu nesting `depth` into GPUI [`MenuItem`]s,
/// inserting separators only between distinct non-empty groups and skipping empty submenus.
fn build_level(
    entries: &[NativeEntry],
    depth: usize,
    recent: Option<&[RecentDocument]>,
    cx: &App,
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    let mut last_group = None;
    let mut index = 0;

    while let Some(entry) = entries.get(index) {
        let group = if depth == 0 {
            entry.top_group
        } else {
            entry.group
        };
        let is_open_file =
            depth == 0 && matches!(entry.command, Command::Host(HostAction::OpenFile));
        let next_item = match entry.path.get(depth) {
            Some(segment) => {
                let end = entries
                    .iter()
                    .skip(index)
                    .position(|other| other.path.get(depth) != Some(segment))
                    .map_or(entries.len(), |count| index + count);
                let children = entries
                    .get(index..end)
                    .map_or_else(Vec::new, |slice| build_level(slice, depth + 1, None, cx));
                index = end;
                if children.is_empty() {
                    None
                } else {
                    Some(MenuItem::submenu(
                        Menu::new(submenu_label(segment, cx)).items(children),
                    ))
                }
            }
            None => {
                index += 1;
                Some(leaf_menu_item(entry))
            }
        };

        if let Some(item) = next_item {
            if last_group.is_some_and(|prev| prev != group) && !items.is_empty() {
                items.push(MenuItem::separator());
            }
            last_group = Some(group);
            items.push(item);
            if is_open_file && let Some(recent) = recent {
                items.push(build_open_recent_submenu(recent, cx));
            }
        }
    }
    items
}

fn build_open_recent_submenu(recent: &[RecentDocument], cx: &App) -> MenuItem {
    let mut sub_items = Vec::new();
    if recent.is_empty() {
        sub_items.push(MenuItem::action(
            t(cx, MessageKey::EditorHeaderDocuments),
            RunCommand(Command::Host(HostAction::OpenDocumentList)),
        ));
    } else {
        for doc in recent {
            let label = recent_menu_label(doc, recent);
            sub_items.push(MenuItem::action(label, OpenRecentFile(doc.path.clone())));
        }
        sub_items.push(MenuItem::separator());
        sub_items.push(MenuItem::action(
            t(cx, MessageKey::EditorDocumentsClearRecent),
            ClearRecentFiles,
        ));
    }
    MenuItem::submenu(Menu::new(t(cx, MessageKey::EditorMenuOpenRecent)).items(sub_items))
}

fn leaf_menu_item(entry: &NativeEntry) -> MenuItem {
    if entry.command == Command::Quit {
        return MenuItem::action(entry.label.clone(), Quit);
    }
    let action = RunCommand(entry.command.clone());
    match os_action_for(&entry.command) {
        Some(os_action) => MenuItem::os_action(entry.label.clone(), action, os_action),
        None => MenuItem::action(entry.label.clone(), action),
    }
}

fn os_action_for(command: &Command) -> Option<OsAction> {
    match command {
        Command::Editor(EditorCommand::Cut) => Some(OsAction::Cut),
        Command::Editor(EditorCommand::Copy) => Some(OsAction::Copy),
        Command::Paste(PasteKind::Formatted) => Some(OsAction::Paste),
        Command::Editor(EditorCommand::SelectAll) => Some(OsAction::SelectAll),
        Command::Editor(EditorCommand::Undo) => Some(OsAction::Undo),
        Command::Editor(EditorCommand::Redo) => Some(OsAction::Redo),
        _ => None,
    }
}
