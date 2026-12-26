//! The command table: one row for each command that a menu item, a toolbar control or a key runs,
//! with its label, its keys and its place in the menus. The menu bar, the toolbar's tooltips, the
//! key bindings, the menu search and the Keyboard shortcuts dialog are all built from it.

use std::rc::Rc;
use std::sync::LazyLock;

use gpui::{
    Action, App, KeyBinding, KeyBindingContextPredicate, Keystroke, OperatingSystem, SharedString,
};
use gpui_base::actions::{Cancel, Confirm};

use super::ChromeConfig;
use super::browser_keys::KeyHost;
use super::command::{
    ALIGNMENTS, BORDER_ITEMS, BORDER_STYLES, BORDER_WIDTHS, BULLETS, COLUMN_COUNTS, Command,
    LINE_SPACINGS, MENU_STYLES, NUMBERINGS, PAGINATION_FLAGS, alignment_name, border_command,
    border_item_label, border_item_label_for, border_item_name, border_style_label,
    border_style_label_for, border_style_name, border_width_label, bullet_label, bullet_label_for,
    bullet_name, columns_label, columns_label_for, line_spacing_label, line_spacing_label_for,
    line_spacing_name, numbering_label, numbering_label_for, numbering_name, pagination_label,
    pagination_label_for, pagination_name, style_label, style_label_for, style_name, theme_name,
    zoom_name,
};
use super::measure::{UNITS, unit_label, unit_label_for, unit_name};
use super::palette::STANDARD_COLORS;
use super::{dialogs, find_bar, table_picker};
use crate::clipboard::PasteKind;
use crate::contract::{
    Alignment, BuiltInStyle, EditingMode, EditorCommand, HostAction, TableEdit, ThemeMode,
    ZoomLevel,
};
use crate::host::message::kind_name;
use crate::i18n::{MessageKey, t};

/// The key context of the editor's window, in which the table's keys are bound.
pub const CONTEXT: &str = "EditorShell";

/// The action that runs one command of the table.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = editor, no_json, no_register)]
pub struct RunCommand(pub Command);

/// The action that opens a menu of the menu bar.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = editor, no_json, no_register)]
pub struct OpenMenu(pub TopMenu);

/// The action that opens a recent local document by path (used by `File -> Open Recent`).
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = editor, no_json, no_register)]
pub struct OpenRecentFile(pub SharedString);

gpui::actions!(editor, [Quit, ClearRecentFiles]);

/// A menu of the menu bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TopMenu {
    /// File.
    File,
    /// Edit.
    Edit,
    /// View.
    View,
    /// Insert.
    Insert,
    /// Format.
    Format,
    /// Tools.
    Tools,
    /// Help.
    Help,
}

impl TopMenu {
    /// Every menu, in the order of the menu bar.
    pub const ALL: [TopMenu; 7] = [
        TopMenu::File,
        TopMenu::Edit,
        TopMenu::View,
        TopMenu::Insert,
        TopMenu::Format,
        TopMenu::Tools,
        TopMenu::Help,
    ];

    /// The menu's title.
    pub fn label(self) -> &'static str {
        match self {
            TopMenu::File => "File",
            TopMenu::Edit => "Edit",
            TopMenu::View => "View",
            TopMenu::Insert => "Insert",
            TopMenu::Format => "Format",
            TopMenu::Tools => "Tools",
            TopMenu::Help => "Help",
        }
    }

    /// The menu's [`MessageKey`] for UI localization.
    #[must_use]
    pub const fn label_key(self) -> MessageKey {
        match self {
            TopMenu::File => MessageKey::CommonFile,
            TopMenu::Edit => MessageKey::CommonEdit,
            TopMenu::View => MessageKey::CommonView,
            TopMenu::Insert => MessageKey::CommonInsert,
            TopMenu::Format => MessageKey::CommonFormat,
            TopMenu::Tools => MessageKey::CommonTools,
            TopMenu::Help => MessageKey::CommonHelp,
        }
    }

    /// The menu's localized title.
    #[must_use]
    pub fn localized_label(self, cx: &App) -> SharedString {
        t(cx, self.label_key())
    }

    /// The menu's name for a page that embeds the editor, such as `file`.
    pub fn name(self) -> &'static str {
        match self {
            TopMenu::File => "file",
            TopMenu::Edit => "edit",
            TopMenu::View => "view",
            TopMenu::Insert => "insert",
            TopMenu::Format => "format",
            TopMenu::Tools => "tools",
            TopMenu::Help => "help",
        }
    }

    /// The menu whose name is `name`.
    pub fn from_name(name: &str) -> Option<TopMenu> {
        TopMenu::ALL.into_iter().find(|menu| menu.name() == name)
    }

    /// The key that opens the menu, Alt+Shift and the menu's letter, as in Google Docs.
    pub fn key(self) -> &'static str {
        match self {
            TopMenu::File => "alt-shift-f",
            TopMenu::Edit => "alt-shift-e",
            TopMenu::View => "alt-shift-v",
            TopMenu::Insert => "alt-shift-i",
            TopMenu::Format => "alt-shift-o",
            TopMenu::Tools => "alt-shift-t",
            TopMenu::Help => "alt-shift-h",
        }
    }
}

/// Where a row shows in the menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuPlace {
    /// The menu of the menu bar.
    pub menu: TopMenu,
    /// The submenus from the menu down to the item; empty for an item of the menu itself.
    pub path: &'static [&'static str],
    /// The group of the menu's own items that the item or its submenu belongs to; a line
    /// separates groups.
    pub top_group: u8,
    /// The group inside the innermost submenu; a line separates groups.
    pub group: u8,
}

/// One row of the command table.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandRow {
    /// The command's name for a page that embeds the editor, which hides it or runs it by this
    /// name: the action's type for a host action, such as `share`, a name such as `bold` for a
    /// command of the editor, and the family's name and the value's for one value of a family,
    /// such as `align:center`.
    pub id: SharedString,
    /// The command.
    pub command: Command,
    /// Its name in the menus, the tooltips and the dialogs.
    pub label: SharedString,
    /// Its keys in GPUI's notation, the first one shown in the menus; `secondary` is Ctrl, or
    /// Cmd on macOS.
    pub keys: &'static [&'static str],
    /// Its place in the menus, if it has one.
    pub place: Option<MenuPlace>,
    /// Whether this command exists only in the desktop application (omitted in the browser).
    pub desktop_only: bool,
}

/// Every row of the table, in the order of the menus.
pub fn rows() -> &'static [CommandRow] {
    static ROWS: LazyLock<Vec<CommandRow>> = LazyLock::new(build_rows);
    &ROWS
}

/// The row of a command, if the table has one.
pub fn row(command: &Command) -> Option<&'static CommandRow> {
    rows().iter().find(|row| &row.command == command)
}

/// The row whose id is `id`, if the table has one.
pub fn row_with_id(id: &str) -> Option<&'static CommandRow> {
    rows().iter().find(|row| row.id == id)
}

/// The label of a command in the table, or an empty label.
pub fn label(command: &Command) -> SharedString {
    row(command)
        .map(|row| row.label.clone())
        .unwrap_or_default()
}

/// The localized label of a command in the table, or an empty label.
#[must_use]
pub fn label_for(command: &Command, cx: &App) -> SharedString {
    row(command)
        .map(|row| row.localized_label(cx))
        .unwrap_or_default()
}

/// Translates a submenu path segment from `MenuPlace::path` into the active UI locale.
#[must_use]
pub fn submenu_label(segment: &str, cx: &App) -> SharedString {
    let key = match segment {
        "Export" => Some(MessageKey::CommonExport),
        "Zoom" => Some(MessageKey::CommonZoom),
        "Theme" => Some(MessageKey::CommonTheme),
        "Measurement units" => Some(MessageKey::EditorMenuMeasurementUnits),
        "Break" => Some(MessageKey::EditorMenuBreak),
        "Text" => Some(MessageKey::EditorMenuText),
        "Size" => Some(MessageKey::EditorMenuSize),
        "Paragraph styles" => Some(MessageKey::EditorMenuParagraphStyles),
        "Align & indent" => Some(MessageKey::EditorMenuAlignIndent),
        "Line & paragraph spacing" => Some(MessageKey::EditorMenuLineSpacing),
        "Bullets & numbering" => Some(MessageKey::EditorMenuBulletsNumbering),
        "Numbering library" => Some(MessageKey::EditorMenuNumberingLibrary),
        "Bullet library" => Some(MessageKey::EditorMenuBulletLibrary),
        "Columns" => Some(MessageKey::EditorMenuColumns),
        "Table" => Some(MessageKey::EditorMenuTable),
        "Borders" => Some(MessageKey::EditorMenuBorders),
        "Line style" => Some(MessageKey::EditorMenuLineStyle),
        "Line weight" => Some(MessageKey::EditorMenuLineWeight),
        "Border color" => Some(MessageKey::EditorMenuBorderColor),
        "Mode" => Some(MessageKey::EditorMenuMode),
        _ => None,
    };
    match key {
        Some(key) => t(cx, key),
        None => SharedString::from(segment.to_owned()),
    }
}

impl CommandRow {
    /// Returns this command row's label in the active UI locale.
    #[must_use]
    pub fn localized_label(&self, cx: &App) -> SharedString {
        localized_command_label(&self.command, &self.label, cx)
    }
}

/// Resolves the localized label of `command`, falling back to `canonical` for numeric or color
/// entries (such as `50%`, `¼ pt`, or standard color swatches).
#[must_use]
pub fn localized_command_label(
    command: &Command,
    canonical: &SharedString,
    cx: &App,
) -> SharedString {
    use EditorCommand as E;
    match command {
        Command::Host(action) => {
            let key = match action {
                HostAction::NewDocument => Some(MessageKey::CommonNew),
                HostAction::OpenFile => Some(MessageKey::CommonOpenEllipsis),
                HostAction::DownloadDocx => Some(MessageKey::CommonDownloadDocx),
                HostAction::ExportPdf => Some(MessageKey::CommonExportPdf),
                HostAction::ExportDocx => Some(MessageKey::CommonExportDocx),
                HostAction::ExportText => Some(MessageKey::CommonExportText),
                HostAction::ExportMarkdown => Some(MessageKey::CommonExportMarkdown),
                HostAction::Print => Some(MessageKey::CommonPrintEllipsis),
                HostAction::MoveToTrash => Some(MessageKey::EditorCmdMoveToTrash),
                HostAction::CloseDocument => Some(MessageKey::CommonClose),
                HostAction::About => Some(MessageKey::CommonAboutFOffice),
                HostAction::Share => Some(MessageKey::CommonShare),
                _ => None,
            };
            key.map_or_else(|| canonical.clone(), |k| t(cx, k))
        }
        Command::Paste(PasteKind::Formatted) => t(cx, MessageKey::CommonPaste),
        Command::Paste(PasteKind::TextOnly) => t(cx, MessageKey::EditorCmdPasteWithoutFormatting),
        Command::Custom(_) | Command::Quit => canonical.clone(),
        Command::Editor(cmd) => match cmd {
            E::FocusTitle => t(cx, MessageKey::CommonRename),
            E::OpenPageSetup => t(cx, MessageKey::EditorCmdPageSetup),
            E::Undo => t(cx, MessageKey::CommonUndo),
            E::Redo => t(cx, MessageKey::CommonRedo),
            E::Cut => t(cx, MessageKey::CommonCut),
            E::Copy => t(cx, MessageKey::CommonCopy),
            E::SelectAll => t(cx, MessageKey::CommonSelectAll),
            E::DeleteSelection => t(cx, MessageKey::CommonDelete),
            E::OpenFind => t(cx, MessageKey::CommonFind),
            E::OpenReplace => t(cx, MessageKey::EditorCmdFindAndReplace),
            E::ToggleRuler => t(cx, MessageKey::EditorCmdShowRuler),
            E::ZoomIn => t(cx, MessageKey::CommonZoomIn),
            E::ZoomOut => t(cx, MessageKey::CommonZoomOut),
            E::SetZoom(level) => zoom_label_for(*level, cx),
            E::SetTheme(mode) => theme_label_for(*mode, cx),
            E::SetMeasurementUnit(unit) => unit_label_for(*unit, cx),
            E::ToggleCompactChrome => t(cx, MessageKey::EditorCmdHideMenus),
            E::OpenInsertImage => t(cx, MessageKey::EditorCmdImage),
            E::OpenInsertTable => t(cx, MessageKey::EditorCmdTable),
            E::OpenLinkPopover => t(cx, MessageKey::EditorCmdLink),
            E::InsertHorizontalLine => t(cx, MessageKey::EditorCmdHorizontalLine),
            E::InsertPageBreak => t(cx, MessageKey::EditorCmdPageBreak),
            E::InsertColumnBreak => t(cx, MessageKey::EditorCmdColumnBreak),
            E::ToggleBold => t(cx, MessageKey::EditorCmdBold),
            E::ToggleItalic => t(cx, MessageKey::EditorCmdItalic),
            E::ToggleUnderline => t(cx, MessageKey::EditorCmdUnderline),
            E::ToggleStrikethrough => t(cx, MessageKey::EditorCmdStrikethrough),
            E::ToggleSuperscript => t(cx, MessageKey::EditorCmdSuperscript),
            E::ToggleSubscript => t(cx, MessageKey::EditorCmdSubscript),
            E::GrowFontOnePoint => t(cx, MessageKey::EditorCmdIncreaseFontSize),
            E::ShrinkFontOnePoint => t(cx, MessageKey::EditorCmdDecreaseFontSize),
            E::ApplyStyle(style) => style_label_for(*style, cx),
            E::Align(alignment) => alignment_label_for(*alignment, cx),
            E::IncreaseIndent => t(cx, MessageKey::EditorCmdIncreaseIndent),
            E::DecreaseIndent => t(cx, MessageKey::EditorCmdDecreaseIndent),
            E::OpenIndentation => t(cx, MessageKey::EditorCmdIndentationOptions),
            E::SetLineSpacing(preset) => line_spacing_label_for(*preset, cx),
            E::ToggleSpaceBefore => t(cx, MessageKey::EditorCmdAddSpaceBefore),
            E::ToggleSpaceAfter => t(cx, MessageKey::EditorCmdAddSpaceAfter),
            E::OpenSpacing => t(cx, MessageKey::EditorCmdCustomSpacing),
            E::TogglePagination(flag) => pagination_label_for(*flag, cx),
            E::ToggleNumberedList => t(cx, MessageKey::EditorCmdNumberedList),
            E::ToggleBulletedList => t(cx, MessageKey::EditorCmdBulletedList),
            E::ApplyNumbering(choice) => numbering_label_for(*choice, cx),
            E::ApplyBullets(choice) => bullet_label_for(*choice, cx),
            E::SetColumns(count) => columns_label_for(*count, cx),
            E::TogglePaintFormat => t(cx, MessageKey::EditorCmdPaintFormat),
            E::CopyFormatting => t(cx, MessageKey::EditorCmdCopyFormatting),
            E::PasteFormatting => t(cx, MessageKey::EditorCmdPasteFormatting),
            E::EditTable(TableEdit::InsertRowAbove) => t(cx, MessageKey::EditorCmdInsertRowAbove),
            E::EditTable(TableEdit::InsertRowBelow) => t(cx, MessageKey::EditorCmdInsertRowBelow),
            E::EditTable(TableEdit::InsertColumnLeft) => {
                t(cx, MessageKey::EditorCmdInsertColumnLeft)
            }
            E::EditTable(TableEdit::InsertColumnRight) => {
                t(cx, MessageKey::EditorCmdInsertColumnRight)
            }
            E::EditTable(TableEdit::DeleteRow) => t(cx, MessageKey::EditorCmdDeleteRow),
            E::EditTable(TableEdit::DeleteColumn) => t(cx, MessageKey::EditorCmdDeleteColumn),
            E::EditTable(TableEdit::DeleteTable) => t(cx, MessageKey::EditorCmdDeleteTable),
            E::ApplyBorderPen(sides) => border_item_label_for(Some(*sides), cx),
            E::SetCellBorders { line: None, .. } => border_item_label_for(None, cx),
            E::SetBorderPenStyle(style) => border_style_label_for(*style, cx),
            E::SetBorderPenColor(None) => t(cx, MessageKey::EditorBorderAutomatic),
            E::OpenTableProperties => t(cx, MessageKey::EditorCmdTableProperties),
            E::ClearFormatting => t(cx, MessageKey::EditorCmdClearFormatting),
            E::OpenWordCount => t(cx, MessageKey::EditorCmdWordCount),
            E::OpenMenuSearch => t(cx, MessageKey::EditorCmdSearchMenus),
            E::OpenShortcuts => t(cx, MessageKey::CommonKeyboardShortcuts),
            E::SaveNow => t(cx, MessageKey::CommonSave),
            E::InsertLineBreak => t(cx, MessageKey::EditorCmdLineBreak),
            E::SetEditingMode(mode) => mode_label_for(*mode, cx),
            E::OpenCommentDraft => t(cx, MessageKey::EditorCmdComment),
            _ => canonical.clone(),
        },
    }
}

/// The zoom levels of the View menu and the zoom list.
pub const ZOOM_LEVELS: [ZoomLevel; 7] = [
    ZoomLevel::FitWidth,
    ZoomLevel::Percent(50),
    ZoomLevel::Percent(75),
    ZoomLevel::Percent(100),
    ZoomLevel::Percent(125),
    ZoomLevel::Percent(150),
    ZoomLevel::Percent(200),
];

/// The name of a zoom level.
pub fn zoom_label(level: ZoomLevel) -> SharedString {
    match level.percent() {
        None => SharedString::new_static("Fit width"),
        Some(percent) => SharedString::from(format!("{percent}%")),
    }
}

/// The localized name of a zoom level.
#[must_use]
pub fn zoom_label_for(level: ZoomLevel, cx: &App) -> SharedString {
    match level.percent() {
        None => t(cx, MessageKey::CommonZoomFitWidth),
        Some(percent) => SharedString::from(format!("{percent}%")),
    }
}

/// Whether two zoom levels show the same zoom: 100% is the actual size.
pub fn same_zoom(one: ZoomLevel, other: ZoomLevel) -> bool {
    one.percent() == other.percent()
}

/// The editing modes of View > Mode and the mode menu, in their order.
pub const EDITING_MODES: [EditingMode; 3] = [
    EditingMode::Editing,
    EditingMode::Suggesting,
    EditingMode::Viewing,
];

/// The name of an editing mode for a page that embeds the editor, such as `suggesting`.
pub fn mode_name(mode: EditingMode) -> &'static str {
    match mode {
        EditingMode::Suggesting => "suggesting",
        EditingMode::Viewing => "viewing",
        _ => "editing",
    }
}

/// The name of an editing mode.
pub fn mode_label(mode: EditingMode) -> &'static str {
    match mode {
        EditingMode::Suggesting => "Suggesting",
        EditingMode::Viewing => "Viewing",
        _ => "Editing",
    }
}

/// The localized name of an editing mode.
#[must_use]
pub fn mode_label_for(mode: EditingMode, cx: &App) -> SharedString {
    t(
        cx,
        match mode {
            EditingMode::Suggesting => MessageKey::EditorModeSuggesting,
            EditingMode::Viewing => MessageKey::EditorModeViewing,
            _ => MessageKey::EditorModeEditing,
        },
    )
}

/// The key of an editing mode, as Google Docs binds it: Ctrl+Alt+Shift and Z, X or C (Cmd+Option+
/// Shift on a Mac).
fn mode_key(mode: EditingMode) -> &'static [&'static str] {
    match mode {
        EditingMode::Suggesting => &["secondary-alt-shift-x"],
        EditingMode::Viewing => &["secondary-alt-shift-c"],
        _ => &["secondary-alt-shift-z"],
    }
}

/// The name of a theme choice.
pub fn theme_label(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => "System",
        ThemeMode::Light => "Light",
        ThemeMode::Dark => "Dark",
    }
}

/// The localized name of a theme choice.
#[must_use]
pub fn theme_label_for(mode: ThemeMode, cx: &App) -> SharedString {
    match mode {
        ThemeMode::System => t(cx, MessageKey::CommonThemeSystem),
        ThemeMode::Light => t(cx, MessageKey::CommonThemeLight),
        ThemeMode::Dark => t(cx, MessageKey::CommonThemeDark),
    }
}

/// The name of an alignment.
pub fn alignment_label(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::Start => "Left",
        Alignment::Center => "Center",
        Alignment::End => "Right",
        Alignment::Both => "Justified",
        Alignment::ThaiDistribute => "Thai distributed",
    }
}

/// The localized name of an alignment.
#[must_use]
pub fn alignment_label_for(alignment: Alignment, cx: &App) -> SharedString {
    match alignment {
        Alignment::Start => t(cx, MessageKey::EditorAlignLeft),
        Alignment::Center => t(cx, MessageKey::EditorAlignCenter),
        Alignment::End => t(cx, MessageKey::EditorAlignRight),
        Alignment::Both => t(cx, MessageKey::EditorAlignJustified),
        Alignment::ThaiDistribute => t(cx, MessageKey::EditorAlignThaiDistribute),
    }
}

fn alignment_key(alignment: Alignment) -> &'static [&'static str] {
    match alignment {
        Alignment::Start => &["secondary-shift-l"],
        Alignment::Center => &["secondary-shift-e"],
        Alignment::End => &["secondary-shift-r"],
        Alignment::Both => &["secondary-shift-j"],
        Alignment::ThaiDistribute => &[],
    }
}

fn style_key(style: BuiltInStyle) -> &'static [&'static str] {
    match style {
        BuiltInStyle::Normal => &["secondary-alt-0"],
        BuiltInStyle::Title | BuiltInStyle::Subtitle | BuiltInStyle::ListBullet => &[],
        BuiltInStyle::Heading(1) => &["secondary-alt-1"],
        BuiltInStyle::Heading(2) => &["secondary-alt-2"],
        BuiltInStyle::Heading(3) => &["secondary-alt-3"],
        BuiltInStyle::Heading(4) => &["secondary-alt-4"],
        BuiltInStyle::Heading(5) => &["secondary-alt-5"],
        BuiltInStyle::Heading(6) => &["secondary-alt-6"],
        _ => &[],
    }
}

/// A builder of rows that keeps the place of the rows that follow.
struct Rows {
    rows: Vec<CommandRow>,
    place: Option<MenuPlace>,
}

impl Rows {
    fn at(&mut self, menu: TopMenu, path: &'static [&'static str], top_group: u8, group: u8) {
        self.place = Some(MenuPlace {
            menu,
            path,
            top_group,
            group,
        });
    }

    fn nowhere(&mut self) {
        self.place = None;
    }

    fn add(
        &mut self,
        id: impl Into<SharedString>,
        command: Command,
        label: impl Into<SharedString>,
        keys: &'static [&'static str],
    ) {
        self.rows.push(CommandRow {
            id: id.into(),
            command,
            label: label.into(),
            keys,
            place: self.place,
            desktop_only: false,
        });
    }

    fn desktop_only(
        &mut self,
        id: impl Into<SharedString>,
        command: Command,
        label: impl Into<SharedString>,
        keys: &'static [&'static str],
    ) {
        self.rows.push(CommandRow {
            id: id.into(),
            command,
            label: label.into(),
            keys,
            place: self.place,
            desktop_only: true,
        });
    }

    fn editor(
        &mut self,
        id: impl Into<SharedString>,
        command: EditorCommand,
        label: &'static str,
        keys: &'static [&'static str],
    ) {
        self.add(id, Command::Editor(command), label, keys);
    }

    /// A row of a host action, whose id is the action's name in the host's messages, the type
    /// that the page's `onAction` gets.
    fn host(&mut self, action: HostAction, label: &'static str, keys: &'static [&'static str]) {
        self.add(kind_name(action.kind()), Command::Host(action), label, keys);
    }
}

/// The rows of Format > Table's border lists, as Word's Borders, Line style, Line weight and Pen
/// color lists: the items of the Borders list in their groups, the pen's styles and widths, and
/// its automatic color and Word's standard colors, which the toolbar's palette also offers with
/// the theme's colors. The group of a submenu's first row is the submenu's group in Format >
/// Table.
fn table_border_rows(r: &mut Rows) {
    use EditorCommand as E;
    use TopMenu::Format;
    for (group, items) in (2..).zip(BORDER_ITEMS) {
        r.at(Format, &["Table", "Borders"], 2, group);
        for item in items.iter().copied() {
            r.editor(
                format!("borders:{}", border_item_name(item)),
                border_command(item),
                border_item_label(item),
                &[],
            );
        }
    }
    r.at(Format, &["Table", "Line style"], 2, 2);
    for style in BORDER_STYLES {
        r.editor(
            format!("borderStyle:{}", border_style_name(style)),
            E::SetBorderPenStyle(style),
            border_style_label(style),
            &[],
        );
    }
    r.at(Format, &["Table", "Line weight"], 2, 2);
    for width in BORDER_WIDTHS {
        r.editor(
            format!("borderWidth:{width}"),
            E::SetBorderPenWidth(width),
            border_width_label(width),
            &[],
        );
    }
    r.at(Format, &["Table", "Border color"], 2, 2);
    r.editor(
        "borderColor:automatic",
        E::SetBorderPenColor(None),
        "Automatic",
        &[],
    );
    r.at(Format, &["Table", "Border color"], 2, 3);
    for (color, name) in STANDARD_COLORS {
        r.editor(
            format!("borderColor:{}", color.hex()),
            E::SetBorderPenColor(Some(color.bytes())),
            name,
            &[],
        );
    }
}

fn build_rows() -> Vec<CommandRow> {
    use EditorCommand as E;
    use TopMenu::{Edit, File, Format, Help, Insert, Tools, View};

    let mut r = Rows {
        rows: Vec::new(),
        place: None,
    };

    // The File menu of f-office.org's viewer, with Save (and desktop Save to Drive) right after
    // Open, Page setup before Print, and Move to trash before Close.
    r.at(File, &[], 0, 0);
    r.host(HostAction::NewDocument, "New", &[]);
    r.host(HostAction::OpenFile, "Open…", &["secondary-o"]);
    r.at(File, &[], 1, 0);
    r.editor("save", E::SaveNow, "Save", &["secondary-s"]);
    r.at(File, &[], 2, 0);
    r.editor("rename", E::FocusTitle, "Rename", &[]);
    r.host(HostAction::DownloadDocx, "Download (.docx)", &[]);
    r.at(File, &["Export"], 2, 0);
    r.host(HostAction::ExportPdf, "PDF Document (.pdf)", &[]);
    r.host(HostAction::ExportDocx, "Microsoft Word (.docx)", &[]);
    r.host(HostAction::ExportText, "Plain Text (.txt)", &[]);
    r.host(HostAction::ExportMarkdown, "Markdown (.md)", &[]);
    r.at(File, &[], 3, 0);
    r.editor("pageSetup", E::OpenPageSetup, "Page setup", &[]);
    r.host(HostAction::Print, "Print…", &["secondary-p"]);
    r.at(File, &[], 4, 0);
    r.host(HostAction::MoveToTrash, "Move to trash", &[]);
    r.host(HostAction::CloseDocument, "Close", &[]);

    r.at(Edit, &[], 0, 0);
    r.editor("undo", E::Undo, "Undo", &["secondary-z"]);
    r.editor(
        "redo",
        E::Redo,
        "Redo",
        &["secondary-y", "secondary-shift-z"],
    );
    r.at(Edit, &[], 1, 0);
    r.editor("cut", E::Cut, "Cut", &["secondary-x", "shift-delete"]);
    r.editor(
        "copy",
        E::Copy,
        "Copy",
        &["secondary-c", "secondary-insert"],
    );
    r.add(
        "paste",
        Command::Paste(PasteKind::Formatted),
        "Paste",
        &["secondary-v", "shift-insert"],
    );
    r.add(
        "pasteWithoutFormatting",
        Command::Paste(PasteKind::TextOnly),
        "Paste without formatting",
        &["secondary-shift-v"],
    );
    r.at(Edit, &[], 2, 0);
    r.editor("selectAll", E::SelectAll, "Select all", &["secondary-a"]);
    r.editor("delete", E::DeleteSelection, "Delete", &[]);
    r.at(Edit, &[], 3, 0);
    r.editor("find", E::OpenFind, "Find", &["secondary-f"]);
    r.editor(
        "findAndReplace",
        E::OpenReplace,
        "Find and replace",
        &["secondary-h"],
    );

    // View > Mode, with Google Docs' keys: Editing, Suggesting and Viewing.
    r.at(View, &["Mode"], 0, 0);
    for mode in EDITING_MODES {
        r.editor(
            format!("mode:{}", mode_name(mode)),
            E::SetEditingMode(mode),
            mode_label(mode),
            mode_key(mode),
        );
    }
    r.at(View, &[], 0, 0);
    r.editor("showRuler", E::ToggleRuler, "Show ruler", &[]);
    r.at(View, &["Zoom"], 1, 0);
    r.editor(
        "zoomIn",
        E::ZoomIn,
        "Zoom in",
        &["secondary-=", "secondary-+"],
    );
    r.editor("zoomOut", E::ZoomOut, "Zoom out", &["secondary--"]);
    // The 100% row is the actual size, with its key.
    r.at(View, &["Zoom"], 1, 1);
    for level in ZOOM_LEVELS {
        let keys: &'static [&'static str] = if level == ZoomLevel::Percent(100) {
            &["secondary-0"]
        } else {
            &[]
        };
        r.add(
            format!("zoom:{}", zoom_name(level)),
            Command::Editor(E::SetZoom(level)),
            zoom_label(level),
            keys,
        );
    }
    r.at(View, &["Theme"], 1, 0);
    for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
        r.editor(
            format!("theme:{}", theme_name(mode)),
            E::SetTheme(mode),
            theme_label(mode),
            &[],
        );
    }
    r.at(View, &["Measurement units"], 1, 0);
    for unit in UNITS {
        r.editor(
            format!("unit:{}", unit_name(unit)),
            E::SetMeasurementUnit(unit),
            unit_label(unit),
            &[],
        );
    }
    r.at(View, &[], 1, 0);
    r.editor(
        "hideMenus",
        E::ToggleCompactChrome,
        "Hide the menus",
        &["secondary-shift-f"],
    );

    r.at(Insert, &[], 0, 0);
    r.editor("insertImage", E::OpenInsertImage, "Image", &[]);
    r.editor("insertTable", E::OpenInsertTable, "Table", &[]);
    r.editor("insertLink", E::OpenLinkPopover, "Link", &["secondary-k"]);
    r.editor(
        "horizontalLine",
        E::InsertHorizontalLine,
        "Horizontal line",
        &[],
    );
    r.at(Insert, &["Break"], 0, 0);
    r.editor(
        "pageBreak",
        E::InsertPageBreak,
        "Page break",
        &["secondary-enter"],
    );
    r.editor(
        "columnBreak",
        E::InsertColumnBreak,
        "Column break",
        &["secondary-shift-enter"],
    );
    r.at(Insert, &[], 1, 0);
    r.editor(
        "comment",
        E::OpenCommentDraft,
        "Comment",
        &["secondary-alt-m"],
    );

    r.at(Format, &["Text"], 0, 0);
    r.editor("bold", E::ToggleBold, "Bold", &["secondary-b"]);
    r.editor("italic", E::ToggleItalic, "Italic", &["secondary-i"]);
    r.editor(
        "underline",
        E::ToggleUnderline,
        "Underline",
        &["secondary-u"],
    );
    r.editor(
        "strikethrough",
        E::ToggleStrikethrough,
        "Strikethrough",
        &["alt-shift-5"],
    );
    r.editor(
        "superscript",
        E::ToggleSuperscript,
        "Superscript",
        &["secondary-."],
    );
    r.editor(
        "subscript",
        E::ToggleSubscript,
        "Subscript",
        &["secondary-,"],
    );
    r.at(Format, &["Text", "Size"], 0, 0);
    r.editor(
        "increaseFontSize",
        E::GrowFontOnePoint,
        "Increase font size",
        &["secondary-shift-.", "secondary->"],
    );
    r.editor(
        "decreaseFontSize",
        E::ShrinkFontOnePoint,
        "Decrease font size",
        &["secondary-shift-,", "secondary-<"],
    );
    r.at(Format, &["Paragraph styles"], 0, 0);
    for style in MENU_STYLES {
        r.editor(
            format!("style:{}", style_name(style)),
            E::ApplyStyle(style),
            style_label(style),
            style_key(style),
        );
    }
    r.at(Format, &["Align & indent"], 0, 0);
    for alignment in ALIGNMENTS {
        r.editor(
            format!("align:{}", alignment_name(alignment)),
            E::Align(alignment),
            alignment_label(alignment),
            alignment_key(alignment),
        );
    }
    r.at(Format, &["Align & indent"], 0, 1);
    r.editor(
        "increaseIndent",
        E::IncreaseIndent,
        "Increase indent",
        &["secondary-]"],
    );
    r.editor(
        "decreaseIndent",
        E::DecreaseIndent,
        "Decrease indent",
        &["secondary-["],
    );
    r.at(Format, &["Align & indent"], 0, 2);
    r.editor(
        "indentationOptions",
        E::OpenIndentation,
        "Indentation options",
        &[],
    );
    r.at(Format, &["Line & paragraph spacing"], 0, 0);
    for preset in LINE_SPACINGS {
        r.editor(
            format!("lineSpacing:{}", line_spacing_name(preset)),
            E::SetLineSpacing(preset),
            line_spacing_label(preset),
            &[],
        );
    }
    r.at(Format, &["Line & paragraph spacing"], 0, 1);
    r.editor(
        "spaceBefore",
        E::ToggleSpaceBefore,
        "Add space before paragraph",
        &[],
    );
    r.editor(
        "spaceAfter",
        E::ToggleSpaceAfter,
        "Add space after paragraph",
        &[],
    );
    r.at(Format, &["Line & paragraph spacing"], 0, 2);
    r.editor("customSpacing", E::OpenSpacing, "Custom spacing", &[]);
    r.at(Format, &["Line & paragraph spacing"], 0, 3);
    for flag in PAGINATION_FLAGS {
        r.editor(
            format!("pagination:{}", pagination_name(flag)),
            E::TogglePagination(flag),
            pagination_label(flag),
            &[],
        );
    }
    r.at(Format, &["Bullets & numbering"], 0, 0);
    r.editor(
        "numberedList",
        E::ToggleNumberedList,
        "Numbered list",
        &["secondary-shift-7"],
    );
    r.editor(
        "bulletedList",
        E::ToggleBulletedList,
        "Bulleted list",
        &["secondary-shift-8"],
    );
    r.at(Format, &["Bullets & numbering", "Numbering library"], 0, 0);
    for choice in NUMBERINGS {
        r.editor(
            format!("numbering:{}", numbering_name(choice)),
            E::ApplyNumbering(choice),
            numbering_label(choice),
            &[],
        );
    }
    r.at(Format, &["Bullets & numbering", "Bullet library"], 0, 0);
    for choice in BULLETS {
        r.editor(
            format!("bullets:{}", bullet_name(choice)),
            E::ApplyBullets(choice),
            bullet_label(choice),
            &[],
        );
    }
    r.at(Format, &["Columns"], 0, 0);
    for count in COLUMN_COUNTS {
        r.editor(
            format!("columns:{count}"),
            E::SetColumns(count),
            columns_label(count),
            &[],
        );
    }
    r.at(Format, &[], 1, 0);
    r.editor("paintFormat", E::TogglePaintFormat, "Paint format", &[]);
    r.editor(
        "copyFormatting",
        E::CopyFormatting,
        "Copy formatting",
        &["secondary-alt-c"],
    );
    r.editor(
        "pasteFormatting",
        E::PasteFormatting,
        "Paste formatting",
        &["secondary-alt-v"],
    );
    r.at(Format, &["Table"], 2, 0);
    r.editor(
        "insertRowAbove",
        E::EditTable(TableEdit::InsertRowAbove),
        "Insert row above",
        &[],
    );
    r.editor(
        "insertRowBelow",
        E::EditTable(TableEdit::InsertRowBelow),
        "Insert row below",
        &[],
    );
    r.editor(
        "insertColumnLeft",
        E::EditTable(TableEdit::InsertColumnLeft),
        "Insert column left",
        &[],
    );
    r.editor(
        "insertColumnRight",
        E::EditTable(TableEdit::InsertColumnRight),
        "Insert column right",
        &[],
    );
    r.at(Format, &["Table"], 2, 1);
    r.editor(
        "deleteRow",
        E::EditTable(TableEdit::DeleteRow),
        "Delete row",
        &[],
    );
    r.editor(
        "deleteColumn",
        E::EditTable(TableEdit::DeleteColumn),
        "Delete column",
        &[],
    );
    r.editor(
        "deleteTable",
        E::EditTable(TableEdit::DeleteTable),
        "Delete table",
        &[],
    );
    table_border_rows(&mut r);
    r.at(Format, &["Table"], 2, 3);
    r.editor(
        "tableProperties",
        E::OpenTableProperties,
        "Table properties",
        &[],
    );
    r.at(Format, &[], 3, 0);
    r.editor(
        "clearFormatting",
        E::ClearFormatting,
        "Clear formatting",
        &["secondary-\\"],
    );

    r.at(Tools, &[], 0, 0);
    r.editor(
        "wordCount",
        E::OpenWordCount,
        "Word count",
        &["secondary-shift-c"],
    );

    r.at(Help, &[], 0, 0);
    r.editor(
        "searchMenus",
        E::OpenMenuSearch,
        "Search the menus",
        &["alt-/"],
    );
    r.editor(
        "keyboardShortcuts",
        E::OpenShortcuts,
        "Keyboard shortcuts",
        &["secondary-/"],
    );
    r.host(HostAction::About, "About F-Office", &[]);

    // The header's buttons and keys without a menu item.
    r.nowhere();
    r.host(HostAction::Share, "Share", &[]);
    r.editor(
        "lineBreak",
        E::InsertLineBreak,
        "Line break",
        &["shift-enter"],
    );
    r.desktop_only("quit", Command::Quit, "Quit F-Office", &["secondary-q"]);

    r.rows
}

/// The keystrokes of a key in GPUI's notation, such as `secondary-shift-m`, to compare two keys;
/// `secondary` reads as Ctrl, as on Windows, so that two keys that are one on a platform are one
/// here.
///
/// # Errors
///
/// A keystroke of the key does not parse.
pub fn parse_key(key: &str) -> Result<Vec<Keystroke>, String> {
    let keystrokes = key
        .split_whitespace()
        .map(|part| Keystroke::parse_with_os(part, OperatingSystem::Windows))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("the key {key} does not parse: {error}"))?;
    if keystrokes.is_empty() {
        return Err("a key needs a keystroke".to_owned());
    }
    Ok(keystrokes)
}

/// A navigation or dismissal key binding scoped to a specific chrome dialog or overlay context.
pub struct ContextKeySpec {
    /// Key string in GPUI notation (loaded through [`KeyBinding::load`]).
    pub key: &'static str,
    /// GPUI key context name (such as [`dialogs::CONTEXT`]).
    pub context: &'static str,
    action: fn() -> Box<dyn Action>,
}

/// Every dialog, popover, and overlay navigation key binding loaded alongside the command table.
#[must_use]
pub fn context_key_specs() -> &'static [ContextKeySpec] {
    static SPECS: &[ContextKeySpec] = &[
        ContextKeySpec {
            key: "escape",
            context: dialogs::CONTEXT,
            action: || Cancel.boxed_clone(),
        },
        ContextKeySpec {
            key: "enter",
            context: dialogs::CONTEXT,
            action: || Confirm { secondary: false }.boxed_clone(),
        },
        ContextKeySpec {
            key: "up",
            context: table_picker::CONTEXT,
            action: || table_picker::GridUp.boxed_clone(),
        },
        ContextKeySpec {
            key: "down",
            context: table_picker::CONTEXT,
            action: || table_picker::GridDown.boxed_clone(),
        },
        ContextKeySpec {
            key: "left",
            context: table_picker::CONTEXT,
            action: || table_picker::GridLeft.boxed_clone(),
        },
        ContextKeySpec {
            key: "right",
            context: table_picker::CONTEXT,
            action: || table_picker::GridRight.boxed_clone(),
        },
        ContextKeySpec {
            key: "enter",
            context: table_picker::CONTEXT,
            action: || Confirm { secondary: false }.boxed_clone(),
        },
        ContextKeySpec {
            key: "escape",
            context: table_picker::CONTEXT,
            action: || Cancel.boxed_clone(),
        },
        ContextKeySpec {
            key: "escape",
            context: find_bar::CONTEXT,
            action: || Cancel.boxed_clone(),
        },
        ContextKeySpec {
            key: "enter",
            context: find_bar::CONTEXT,
            action: || find_bar::NextMatch.boxed_clone(),
        },
        ContextKeySpec {
            key: "shift-enter",
            context: find_bar::CONTEXT,
            action: || find_bar::PreviousMatch.boxed_clone(),
        },
    ];
    SPECS
}

/// Loads the dialog, popover, and overlay navigation key bindings through [`KeyBinding::load`].
pub fn context_key_bindings(cx: &App) -> anyhow::Result<Vec<KeyBinding>> {
    let mut bindings = Vec::with_capacity(context_key_specs().len());
    for spec in context_key_specs() {
        let predicate = Rc::new(KeyBindingContextPredicate::parse(spec.context)?);
        bindings.push(KeyBinding::load(
            spec.key,
            (spec.action)(),
            Some(predicate),
            false,
            None,
            cx,
        )?);
    }
    Ok(bindings)
}

/// The key bindings of the rows whose command `available` accepts, of the page's own menu items,
/// and, with the menu bar, the keys that open the menus, in the editor's key context (and global
/// context for desktop-only application commands such as Quit); in a browser, none of the
/// desktop-only commands or keys that the browser keeps for itself ([`KeyHost`]).
pub fn key_bindings(
    available: &dyn Fn(&Command) -> bool,
    config: &ChromeConfig,
    host: KeyHost,
    cx: &App,
) -> anyhow::Result<Vec<KeyBinding>> {
    let predicate = Rc::new(KeyBindingContextPredicate::parse(CONTEXT)?);
    let bind =
        |key: &str, action: Box<dyn Action>, context: Option<Rc<KeyBindingContextPredicate>>| {
            KeyBinding::load(key, action, context, false, None, cx)
        };
    let mut bindings = Vec::new();
    for row in rows().iter().filter(|row| {
        host.offers_row(row.desktop_only)
            && available(&row.command)
            && (!host.browser || !matches!(row.command, Command::Paste(_)))
    }) {
        for key in row.keys.iter().filter(|key| host.editor_takes(key)) {
            if row.command == Command::Quit {
                bindings.push(bind(key, Quit.boxed_clone(), None)?);
            } else {
                bindings.push(bind(
                    key,
                    RunCommand(row.command.clone()).boxed_clone(),
                    Some(predicate.clone()),
                )?);
            }
        }
    }
    for item in config.custom_items() {
        if let Some(key) = item.key.as_deref().filter(|key| host.editor_takes(key)) {
            let command = Command::Custom(item.id.clone());
            bindings.push(bind(
                key,
                RunCommand(command).boxed_clone(),
                Some(predicate.clone()),
            )?);
        }
    }
    if config.menu_bar {
        for menu in TopMenu::ALL
            .into_iter()
            .filter(|menu| host.editor_takes(menu.key()))
        {
            bindings.push(bind(
                menu.key(),
                OpenMenu(menu).boxed_clone(),
                Some(predicate.clone()),
            )?);
        }
    }
    Ok(bindings)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::super::command::{FAMILIES, family};
    use super::{Command, EditorCommand, TopMenu, parse_key, row_with_id, rows};
    use crate::contract::{BorderStyle, CellBorderSides, DashStyle, MeasurementUnit};

    #[test]
    fn every_row_has_its_own_id_in_its_family() {
        let mut seen = HashSet::new();
        for row in rows() {
            assert!(
                seen.insert(row.id.clone()),
                "two rows have the id {}",
                row.id
            );
            assert_eq!(
                row_with_id(&row.id).map(|found| &found.command),
                Some(&row.command)
            );
            assert!(
                !FAMILIES.contains(&row.id.as_ref()),
                "{} is a family's name",
                row.id
            );
            match family(&row.command) {
                Some(family) => {
                    let value = row
                        .id
                        .strip_prefix(family)
                        .and_then(|rest| rest.strip_prefix(':'));
                    assert!(
                        value.is_some_and(|value| !value.is_empty()),
                        "{} is not in {family}",
                        row.id
                    );
                }
                None => assert!(!row.id.contains(':'), "{} names no family", row.id),
            }
        }
    }

    #[test]
    fn every_key_parses_and_the_menus_read_back_by_name() {
        for row in rows() {
            for key in row.keys {
                assert!(parse_key(key).is_ok(), "{key} parses");
            }
        }
        assert!(parse_key("").is_err());
        for menu in TopMenu::ALL {
            assert_eq!(TopMenu::from_name(menu.name()), Some(menu));
        }
        assert_eq!(TopMenu::from_name("File"), None, "names are lowercase");
    }

    #[test]
    fn every_command_has_one_row() {
        let mut seen = Vec::new();
        for row in rows() {
            assert!(
                !seen.contains(&row.command),
                "two rows for {:?}",
                row.command
            );
            seen.push(row.command.clone());
        }
    }

    #[test]
    fn no_key_runs_two_commands() {
        let mut seen = HashSet::new();
        for row in rows() {
            for key in row.keys {
                assert!(seen.insert(*key), "key {key} has two rows");
            }
        }
        for menu in TopMenu::ALL {
            assert!(seen.insert(menu.key()), "key {} has two rows", menu.key());
        }
    }

    #[test]
    fn every_command_and_context_key_parses_and_is_unique_per_platform() {
        use std::collections::HashMap;

        use gpui::{Keystroke, OperatingSystem};

        use super::{CONTEXT, context_key_specs};

        let parse_for = |key: &str, os: OperatingSystem| -> Vec<Keystroke> {
            let strokes = key
                .split_whitespace()
                .map(|part| Keystroke::parse_with_os(part, os))
                .collect::<Result<Vec<_>, _>>()
                .unwrap_or_else(|err| panic!("key {key:?} failed to parse on {os:?}: {err}"));
            assert!(!strokes.is_empty(), "empty key on {os:?}");
            strokes
        };

        for os in [
            OperatingSystem::Mac,
            OperatingSystem::Windows,
            OperatingSystem::Linux,
        ] {
            let mut by_context: HashMap<Option<&'static str>, HashMap<Vec<Keystroke>, String>> =
                HashMap::new();
            let mut register = |context: Option<&'static str>, key: &str, owner: String| {
                let strokes = parse_for(key, os);
                let bucket = by_context.entry(context).or_default();
                if let Some(prev) = bucket.insert(strokes, owner.clone()) {
                    panic!(
                        "duplicate key {key:?} on {os:?} in context {context:?}: {prev} vs {owner}"
                    );
                }
            };

            for row in rows() {
                let context = (row.command != Command::Quit).then_some(CONTEXT);
                for key in row.keys {
                    register(context, key, format!("row:{}", row.id));
                }
            }
            for menu in TopMenu::ALL {
                register(Some(CONTEXT), menu.key(), format!("menu:{}", menu.name()));
            }
            for spec in context_key_specs() {
                register(
                    Some(spec.context),
                    spec.key,
                    format!("context:{}:{}", spec.context, spec.key),
                );
            }

            // Global (None-context) bindings must not collide with any scoped context binding.
            if let Some(global) = by_context.get(&None) {
                for (context, bucket) in &by_context {
                    if context.is_none() {
                        continue;
                    }
                    for (strokes, global_owner) in global {
                        if let Some(scoped_owner) = bucket.get(strokes) {
                            panic!(
                                "global key {strokes:?} ({global_owner}) collides with \
                                 {context:?} ({scoped_owner}) on {os:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The labels of the rows in a menu or submenu, in their order.
    fn labels(menu: TopMenu, path: &[&str]) -> Vec<String> {
        rows()
            .iter()
            .filter(|row| {
                row.place
                    .is_some_and(|place| place.menu == menu && place.path == path)
            })
            .map(|row| row.label.to_string())
            .collect()
    }

    /// View > Measurement units offers Word's three units, each by its id in the family `unit`.
    #[test]
    fn view_offers_the_three_measurement_units() {
        assert_eq!(
            labels(TopMenu::View, &["Measurement units"]),
            ["Inches (in)", "Centimeters (cm)", "Millimeters (mm)"]
        );
        for (id, unit) in [
            ("unit:in", MeasurementUnit::Inches),
            ("unit:cm", MeasurementUnit::Centimeters),
            ("unit:mm", MeasurementUnit::Millimeters),
        ] {
            assert_eq!(
                row_with_id(id).map(|row| &row.command),
                Some(&Command::Editor(EditorCommand::SetMeasurementUnit(unit))),
                "{id}"
            );
        }
    }

    /// File, View > Zoom and Help hold f-office.org's items in its order, with Download beside
    /// Export, and the 100% zoom is the actual size, with its key.
    #[test]
    fn the_file_zoom_and_help_menus_are_the_site_s() {
        assert_eq!(
            labels(TopMenu::File, &[]),
            [
                "New",
                "Open…",
                "Save",
                "Rename",
                "Download (.docx)",
                "Page setup",
                "Print…",
                "Move to trash",
                "Close"
            ]
        );
        assert_eq!(
            labels(TopMenu::File, &["Export"]),
            [
                "PDF Document (.pdf)",
                "Microsoft Word (.docx)",
                "Plain Text (.txt)",
                "Markdown (.md)"
            ]
        );
        assert_eq!(
            labels(TopMenu::View, &["Zoom"]),
            [
                "Zoom in",
                "Zoom out",
                "Fit width",
                "50%",
                "75%",
                "100%",
                "125%",
                "150%",
                "200%"
            ]
        );
        let actual_size = rows()
            .iter()
            .find(|row| row.id == "zoom:100")
            .map(|row| row.keys);
        assert_eq!(actual_size, Some(&["secondary-0"][..]));
        assert_eq!(
            labels(TopMenu::Help, &[]),
            ["Search the menus", "Keyboard shortcuts", "About F-Office"]
        );
    }

    /// Format > Table offers Word's Borders list in its groups, with No border, and the border
    /// pen's styles, widths and colors, each by its id in its family.
    #[test]
    fn format_table_offers_word_s_border_lists() {
        assert_eq!(
            labels(TopMenu::Format, &["Table", "Borders"]),
            [
                "Bottom border",
                "Top border",
                "Left border",
                "Right border",
                "No border",
                "All borders",
                "Outside borders",
                "Inside borders",
                "Inside horizontal border",
                "Inside vertical border"
            ]
        );
        assert_eq!(
            labels(TopMenu::Format, &["Table", "Line style"]),
            ["No border", "Solid", "Dotted", "Dashed", "Double"]
        );
        assert_eq!(
            labels(TopMenu::Format, &["Table", "Line weight"]),
            [
                "¼ pt", "½ pt", "¾ pt", "1 pt", "1½ pt", "2¼ pt", "3 pt", "4½ pt", "6 pt"
            ]
        );
        let colors = labels(TopMenu::Format, &["Table", "Border color"]);
        assert_eq!(colors.len(), 11, "{colors:?}");
        assert_eq!(colors.first().map(String::as_str), Some("Automatic"));
        for (id, command) in [
            (
                "borders:none",
                EditorCommand::SetCellBorders {
                    sides: CellBorderSides::All,
                    line: None,
                },
            ),
            (
                "borders:insideHorizontal",
                EditorCommand::ApplyBorderPen(CellBorderSides::InsideHorizontal),
            ),
            (
                "borderStyle:dashed",
                EditorCommand::SetBorderPenStyle(Some(BorderStyle::Dashes(DashStyle::Dashed))),
            ),
            ("borderWidth:12", EditorCommand::SetBorderPenWidth(12)),
            ("tableProperties", EditorCommand::OpenTableProperties),
            (
                "borderColor:C00000",
                EditorCommand::SetBorderPenColor(Some([0xC0, 0x00, 0x00])),
            ),
        ] {
            assert_eq!(
                row_with_id(id).map(|row| &row.command),
                Some(&Command::Editor(command)),
                "{id}"
            );
        }
    }

    #[test]
    fn the_browser_keys_of_word_are_not_taken() {
        let taken: Vec<&str> = rows()
            .iter()
            .flat_map(|row| row.keys.iter().copied())
            .collect();
        for key in [
            "secondary-r",
            "secondary-l",
            "secondary-j",
            "secondary-e",
            "secondary-n",
        ] {
            assert!(!taken.contains(&key), "{key} belongs to the browser");
        }
        let bold = rows()
            .iter()
            .find(|row| row.command == Command::Editor(EditorCommand::ToggleBold));
        assert_eq!(bold.map(|row| row.keys), Some(&["secondary-b"][..]));
    }
}
