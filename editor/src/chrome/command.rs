//! The commands that the chrome sends and the names that it shows for them.
//!
//! The commands, the host actions and the formatting state come from the editor's contract
//! ([`crate::contract`]). This module adds what only the chrome needs: one type for a command of
//! either kind, the lengths of the rulers, the colors of Word's palettes, who is signed in, and the
//! names and menu orders of the contract's choices.

use gpui::{App, SharedString};

use crate::clipboard::PasteKind;
use crate::contract::{
    Alignment, BorderStyle, BuiltInStyle, BulletChoice, CellBorderSides, DashStyle, EditorCommand,
    FirstLine, HighlightColor, HostAction, LineSpacingPreset, LineStyle, ListKind, NumberingChoice,
    PaginationFlag, SelectionFormat, TabStopKind, ThemeMode, TriState, VerticalAlign, ZoomLevel,
};
use crate::i18n::{Arg, MessageKey, t, t_fmt};

/// A length in twentieths of a point, the unit of Word's file for indents, margins and tab stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Twips(pub i32);

impl Twips {
    /// The length in points.
    pub fn points(self) -> f32 {
        self.0 as f32 / 20.0
    }
}

/// A command of a menu, the toolbar or a key: one of the editor, a clipboard paste, one of the
/// host, or a menu item that the page which embeds the editor added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// A command of the document or the editor.
    Editor(EditorCommand),
    /// Pastes the platform clipboard into the document.
    Paste(PasteKind),
    /// An action of the host.
    Host(HostAction),
    /// The page's own menu item with this id ([`super::CustomItem`]), which the host carries
    /// out.
    Custom(SharedString),
    /// Quits the desktop application; omitted in the browser.
    Quit,
}

/// The families of commands that differ only in a value, such as the alignments; a page hides a
/// whole family, its menu items and its toolbar control, by the family's name.
pub const FAMILIES: [&str; 19] = [
    "zoom",
    "theme",
    "unit",
    "style",
    "align",
    "lineSpacing",
    "pagination",
    "numbering",
    "bullets",
    "columns",
    "fontFamily",
    "fontSize",
    "textColor",
    "highlight",
    "borders",
    "borderStyle",
    "borderWidth",
    "borderColor",
    "mode",
];

/// The family of a command that differs from others only in a value, such as `align` for every
/// alignment; the ids of the family's rows start with the family's name and a colon.
pub fn family(command: &Command) -> Option<&'static str> {
    use EditorCommand as E;
    let Command::Editor(command) = command else {
        return None;
    };
    Some(match command {
        E::SetZoom(_) => "zoom",
        E::SetTheme(_) => "theme",
        E::SetMeasurementUnit(_) => "unit",
        E::ApplyStyle(_) => "style",
        E::Align(_) => "align",
        E::SetLineSpacing(_) => "lineSpacing",
        E::TogglePagination(_) => "pagination",
        E::ApplyNumbering(_) => "numbering",
        E::ApplyBullets(_) => "bullets",
        E::SetColumns(_) => "columns",
        E::SetFontFamily(_) => "fontFamily",
        E::SetFontSize(_) => "fontSize",
        E::SetTextColor(_) => "textColor",
        E::SetHighlight(_) => "highlight",
        E::ApplyBorderPen(_) | E::SetCellBorders { .. } => "borders",
        E::SetBorderPenStyle(_) => "borderStyle",
        E::SetBorderPenWidth(_) => "borderWidth",
        E::SetBorderPenColor(_) => "borderColor",
        E::SetEditingMode(_) => "mode",
        _ => return None,
    })
}

// The names of the choices of the commands, as the ids of the command table and the page's
// messages write them (`align:center`, a format's `alignment: "center"`).

/// A theme choice's name, such as `dark`.
pub fn theme_name(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => "system",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    }
}

/// The theme choice of its name; none for a name that no choice has.
pub fn theme_of_name(name: &str) -> Option<ThemeMode> {
    [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
        .into_iter()
        .find(|mode| theme_name(*mode) == name)
}

/// A zoom level's name: `fitWidth`, or the percentage, such as `150`.
pub fn zoom_name(level: ZoomLevel) -> String {
    level
        .percent()
        .map_or_else(|| "fitWidth".to_owned(), |percent| percent.to_string())
}

/// A paragraph style's name, such as `heading1`.
pub fn style_name(style: BuiltInStyle) -> &'static str {
    match style {
        BuiltInStyle::Normal => "normal",
        BuiltInStyle::Title => "title",
        BuiltInStyle::Subtitle => "subtitle",
        BuiltInStyle::Heading(1) => "heading1",
        BuiltInStyle::Heading(2) => "heading2",
        BuiltInStyle::Heading(3) => "heading3",
        BuiltInStyle::Heading(4) => "heading4",
        BuiltInStyle::Heading(5) => "heading5",
        BuiltInStyle::Heading(6) => "heading6",
        BuiltInStyle::Heading(_) => "heading",
        BuiltInStyle::ListBullet => "listBullet",
        BuiltInStyle::Hyperlink => "hyperlink",
        BuiltInStyle::TableGrid => "tableGrid",
        _ => "style",
    }
}

/// An alignment's name, such as `center`.
pub fn alignment_name(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::Start => "left",
        Alignment::Center => "center",
        Alignment::End => "right",
        Alignment::Both => "justified",
        Alignment::ThaiDistribute => "thaiDistribute",
    }
}

/// A line spacing's name, such as `single` or `1.15`.
pub fn line_spacing_name(preset: LineSpacingPreset) -> &'static str {
    match preset {
        LineSpacingPreset::Single => "single",
        LineSpacingPreset::OnePointOneFive => "1.15",
        LineSpacingPreset::OnePointFive => "1.5",
        LineSpacingPreset::Double => "double",
        LineSpacingPreset::TwoPointFive => "2.5",
        LineSpacingPreset::Triple => "triple",
    }
}

/// A pagination flag's name, such as `keepWithNext`.
pub fn pagination_name(flag: PaginationFlag) -> &'static str {
    match flag {
        PaginationFlag::KeepWithNext => "keepWithNext",
        PaginationFlag::KeepLinesTogether => "keepLinesTogether",
        PaginationFlag::WidowOrphanControl => "widowOrphanControl",
        PaginationFlag::PageBreakBefore => "pageBreakBefore",
    }
}

/// A number format's name of the numbering library, such as `decimal`.
pub fn numbering_name(choice: NumberingChoice) -> &'static str {
    match choice {
        NumberingChoice::None => "none",
        NumberingChoice::Decimal => "decimal",
    }
}

/// A bullet's name of the bullet library, such as `disc`.
pub fn bullet_name(choice: BulletChoice) -> &'static str {
    match choice {
        BulletChoice::None => "none",
        BulletChoice::Disc => "disc",
    }
}

/// A kind of list's name: `bulleted` or `numbered`.
pub fn list_name(kind: ListKind) -> &'static str {
    match kind {
        ListKind::Bulleted => "bulleted",
        ListKind::Numbered => "numbered",
        _ => "list",
    }
}

/// The paragraph styles of the menus, in their order.
pub const MENU_STYLES: [BuiltInStyle; 9] = [
    BuiltInStyle::Normal,
    BuiltInStyle::Title,
    BuiltInStyle::Subtitle,
    BuiltInStyle::Heading(1),
    BuiltInStyle::Heading(2),
    BuiltInStyle::Heading(3),
    BuiltInStyle::Heading(4),
    BuiltInStyle::Heading(5),
    BuiltInStyle::Heading(6),
];

/// A style's name in the UI.
pub fn style_label(style: BuiltInStyle) -> &'static str {
    match style {
        BuiltInStyle::Normal => "Normal text",
        BuiltInStyle::Title => "Title",
        BuiltInStyle::Subtitle => "Subtitle",
        BuiltInStyle::Heading(1) => "Heading 1",
        BuiltInStyle::Heading(2) => "Heading 2",
        BuiltInStyle::Heading(3) => "Heading 3",
        BuiltInStyle::Heading(4) => "Heading 4",
        BuiltInStyle::Heading(5) => "Heading 5",
        BuiltInStyle::Heading(6) => "Heading 6",
        BuiltInStyle::Heading(_) => "Heading",
        BuiltInStyle::ListBullet => "List Bullet",
        BuiltInStyle::Hyperlink => "Hyperlink",
        BuiltInStyle::TableGrid => "Table Grid",
        _ => "Style",
    }
}

/// A style's localized name in the UI.
#[must_use]
pub fn style_label_for(style: BuiltInStyle, cx: &App) -> SharedString {
    match style {
        BuiltInStyle::Normal => t(cx, MessageKey::EditorStyleNormal),
        BuiltInStyle::Title => t(cx, MessageKey::EditorStyleTitle),
        BuiltInStyle::Subtitle => t(cx, MessageKey::EditorStyleSubtitle),
        BuiltInStyle::Heading(level @ 1..=6) => t_fmt(
            cx,
            MessageKey::EditorStyleHeadingLevel,
            &[("level", Arg::Uint(usize::from(level)))],
        ),
        BuiltInStyle::Heading(_) => t(cx, MessageKey::EditorStyleHeading),
        BuiltInStyle::ListBullet => t(cx, MessageKey::EditorStyleListBullet),
        BuiltInStyle::Hyperlink => t(cx, MessageKey::EditorStyleHyperlink),
        BuiltInStyle::TableGrid => t(cx, MessageKey::EditorStyleTableGrid),
        _ => SharedString::new_static(style_label(style)),
    }
}

/// The alignments of the menus, in their order.
pub const ALIGNMENTS: [Alignment; 4] = [
    Alignment::Start,
    Alignment::Center,
    Alignment::End,
    Alignment::Both,
];

/// The line spacings of the Line & paragraph spacing menu, in its order.
pub const LINE_SPACINGS: [LineSpacingPreset; 4] = [
    LineSpacingPreset::Single,
    LineSpacingPreset::OnePointOneFive,
    LineSpacingPreset::OnePointFive,
    LineSpacingPreset::Double,
];

/// A line spacing's name in the menu.
pub fn line_spacing_label(preset: LineSpacingPreset) -> &'static str {
    match preset {
        LineSpacingPreset::Single => "Single",
        LineSpacingPreset::OnePointOneFive => "1.15",
        LineSpacingPreset::OnePointFive => "1.5",
        LineSpacingPreset::Double => "Double",
        LineSpacingPreset::TwoPointFive => "2.5",
        LineSpacingPreset::Triple => "Triple",
    }
}

/// A line spacing's localized name in the menu.
#[must_use]
pub fn line_spacing_label_for(preset: LineSpacingPreset, cx: &App) -> SharedString {
    match preset {
        LineSpacingPreset::Single => t(cx, MessageKey::EditorSpacingSingle),
        LineSpacingPreset::Double => t(cx, MessageKey::EditorSpacingDouble),
        LineSpacingPreset::Triple => t(cx, MessageKey::EditorSpacingTriple),
        _ => SharedString::new_static(line_spacing_label(preset)),
    }
}

/// The column counts of the Format > Columns menu, in their order.
pub const COLUMN_COUNTS: [u8; 3] = [1, 2, 3];

/// A column count's label in the Format > Columns menu.
pub fn columns_label(columns: u8) -> &'static str {
    match columns {
        2 => "2 columns",
        3 => "3 columns",
        _ => "1 column",
    }
}

/// A column count's localized label in the Format > Columns menu.
#[must_use]
pub fn columns_label_for(columns: u8, cx: &App) -> SharedString {
    let count = usize::from(columns.max(1));
    t_fmt(
        cx,
        MessageKey::EditorColumnsCount,
        &[("count", Arg::Uint(count))],
    )
}

/// The pagination flags of the menu, in its order.
pub const PAGINATION_FLAGS: [PaginationFlag; 4] = [
    PaginationFlag::KeepWithNext,
    PaginationFlag::KeepLinesTogether,
    PaginationFlag::WidowOrphanControl,
    PaginationFlag::PageBreakBefore,
];

/// A pagination flag's name in the menu.
pub fn pagination_label(flag: PaginationFlag) -> &'static str {
    match flag {
        PaginationFlag::KeepWithNext => "Keep with next",
        PaginationFlag::KeepLinesTogether => "Keep lines together",
        PaginationFlag::WidowOrphanControl => "Widow/Orphan control",
        PaginationFlag::PageBreakBefore => "Page break before",
    }
}

/// A pagination flag's localized name in the menu.
#[must_use]
pub fn pagination_label_for(flag: PaginationFlag, cx: &App) -> SharedString {
    let key = match flag {
        PaginationFlag::KeepWithNext => MessageKey::EditorPaginationKeepWithNext,
        PaginationFlag::KeepLinesTogether => MessageKey::EditorPaginationKeepLinesTogether,
        PaginationFlag::WidowOrphanControl => MessageKey::EditorPaginationWidowOrphan,
        PaginationFlag::PageBreakBefore => MessageKey::EditorPaginationPageBreakBefore,
    };
    t(cx, key)
}

/// The bullets of the bullet library, in the order of Word's library: None first.
pub const BULLETS: [BulletChoice; 2] = [BulletChoice::None, BulletChoice::Disc];

/// A bullet's name in the menu.
pub fn bullet_label(choice: BulletChoice) -> &'static str {
    match choice {
        BulletChoice::None => "None",
        BulletChoice::Disc => "Filled round bullet",
    }
}

/// A bullet's localized name in the menu.
#[must_use]
pub fn bullet_label_for(choice: BulletChoice, cx: &App) -> SharedString {
    match choice {
        BulletChoice::None => t(cx, MessageKey::CommonNone),
        BulletChoice::Disc => t(cx, MessageKey::EditorBulletFilledRound),
    }
}

/// The formats of the numbering library, in the order of Word's library: None first.
pub const NUMBERINGS: [NumberingChoice; 2] = [NumberingChoice::None, NumberingChoice::Decimal];

/// A number format's name in the menu: its first three numbers.
pub fn numbering_label(choice: NumberingChoice) -> &'static str {
    match choice {
        NumberingChoice::None => "None",
        NumberingChoice::Decimal => "1. 2. 3.",
    }
}

/// A number format's localized name in the menu.
#[must_use]
pub fn numbering_label_for(choice: NumberingChoice, cx: &App) -> SharedString {
    match choice {
        NumberingChoice::None => t(cx, MessageKey::CommonNone),
        NumberingChoice::Decimal => SharedString::new_static(numbering_label(choice)),
    }
}

/// The kinds of tab stop that the ruler's menu adds, in its order.
pub const RULER_TAB_KINDS: [TabStopKind; 3] =
    [TabStopKind::Left, TabStopKind::Center, TabStopKind::Right];

/// The name of the ruler's menu item that adds a tab stop of a kind.
pub fn add_tab_label(kind: TabStopKind) -> &'static str {
    match kind {
        TabStopKind::Left => "Add left tab stop",
        TabStopKind::Center => "Add center tab stop",
        TabStopKind::Right => "Add right tab stop",
        TabStopKind::Decimal => "Add decimal tab stop",
        TabStopKind::Bar => "Add bar tab stop",
        _ => "Add tab stop",
    }
}

/// The localized name of the ruler's menu item that adds a tab stop of a kind.
#[must_use]
pub fn add_tab_label_for(kind: TabStopKind, cx: &App) -> SharedString {
    match kind {
        TabStopKind::Left => t(cx, MessageKey::EditorRulerAddLeftTab),
        TabStopKind::Center => t(cx, MessageKey::EditorRulerAddCenterTab),
        TabStopKind::Right => t(cx, MessageKey::EditorRulerAddRightTab),
        _ => SharedString::new_static(add_tab_label(kind)),
    }
}

/// The items of Word's Borders list, in its groups: one side of the cells; No border (`None`),
/// the cells' every side, their outline and the lines between them; and the lines between them
/// across and down.
pub const BORDER_ITEMS: [&[Option<CellBorderSides>]; 3] = [
    &[
        Some(CellBorderSides::Bottom),
        Some(CellBorderSides::Top),
        Some(CellBorderSides::Left),
        Some(CellBorderSides::Right),
    ],
    &[
        None,
        Some(CellBorderSides::All),
        Some(CellBorderSides::Outside),
        Some(CellBorderSides::Inside),
    ],
    &[
        Some(CellBorderSides::InsideHorizontal),
        Some(CellBorderSides::InsideVertical),
    ],
];

/// The command of an item of the Borders list: the pen on the item's sides of the selected
/// cells, or for No border no line on any of their sides.
pub fn border_command(item: Option<CellBorderSides>) -> EditorCommand {
    match item {
        Some(sides) => EditorCommand::ApplyBorderPen(sides),
        None => EditorCommand::SetCellBorders {
            sides: CellBorderSides::All,
            line: None,
        },
    }
}

/// The name of an item of the Borders list, such as `insideHorizontal`, or `none`.
pub fn border_item_name(item: Option<CellBorderSides>) -> &'static str {
    match item {
        None => "none",
        Some(CellBorderSides::All) => "all",
        Some(CellBorderSides::Outside) => "outside",
        Some(CellBorderSides::Inside) => "inside",
        Some(CellBorderSides::Top) => "top",
        Some(CellBorderSides::Bottom) => "bottom",
        Some(CellBorderSides::Left) => "left",
        Some(CellBorderSides::Right) => "right",
        Some(CellBorderSides::InsideHorizontal) => "insideHorizontal",
        Some(CellBorderSides::InsideVertical) => "insideVertical",
        Some(_) => "sides",
    }
}

/// The name of an item of the Borders list in the menu, as Word names it.
pub fn border_item_label(item: Option<CellBorderSides>) -> &'static str {
    match item {
        None => "No border",
        Some(CellBorderSides::All) => "All borders",
        Some(CellBorderSides::Outside) => "Outside borders",
        Some(CellBorderSides::Inside) => "Inside borders",
        Some(CellBorderSides::Top) => "Top border",
        Some(CellBorderSides::Bottom) => "Bottom border",
        Some(CellBorderSides::Left) => "Left border",
        Some(CellBorderSides::Right) => "Right border",
        Some(CellBorderSides::InsideHorizontal) => "Inside horizontal border",
        Some(CellBorderSides::InsideVertical) => "Inside vertical border",
        Some(_) => "Borders",
    }
}

/// The localized name of an item of the Borders list in the menu.
#[must_use]
pub fn border_item_label_for(item: Option<CellBorderSides>, cx: &App) -> SharedString {
    let key = match item {
        None => MessageKey::EditorBorderNone,
        Some(CellBorderSides::All) => MessageKey::EditorBorderAll,
        Some(CellBorderSides::Outside) => MessageKey::EditorBorderOutside,
        Some(CellBorderSides::Inside) => MessageKey::EditorBorderInside,
        Some(CellBorderSides::Top) => MessageKey::EditorBorderTop,
        Some(CellBorderSides::Bottom) => MessageKey::EditorBorderBottom,
        Some(CellBorderSides::Left) => MessageKey::EditorBorderLeft,
        Some(CellBorderSides::Right) => MessageKey::EditorBorderRight,
        Some(CellBorderSides::InsideHorizontal) => MessageKey::EditorBorderInsideHorizontal,
        Some(CellBorderSides::InsideVertical) => MessageKey::EditorBorderInsideVertical,
        Some(_) => MessageKey::EditorMenuBorders,
    };
    t(cx, key)
}

/// The styles of the border pen, in the order of Word's Line style list: no line first.
pub const BORDER_STYLES: [Option<BorderStyle>; 5] = [
    None,
    Some(BorderStyle::Lines(LineStyle::Single)),
    Some(BorderStyle::Dashes(DashStyle::Dotted)),
    Some(BorderStyle::Dashes(DashStyle::Dashed)),
    Some(BorderStyle::Lines(LineStyle::Double)),
];

/// The name of a style of the border pen, as Word's file writes it (`ST_Border`), or `none`.
pub fn border_style_name(style: Option<BorderStyle>) -> &'static str {
    style.map_or("none", BorderStyle::name)
}

/// The name of a style of the border pen in the menu.
pub fn border_style_label(style: Option<BorderStyle>) -> &'static str {
    match style {
        None => "No border",
        Some(BorderStyle::Lines(LineStyle::Single)) => "Solid",
        Some(BorderStyle::Dashes(DashStyle::Dotted)) => "Dotted",
        Some(BorderStyle::Dashes(DashStyle::Dashed)) => "Dashed",
        Some(BorderStyle::Lines(LineStyle::Double)) => "Double",
        Some(_) => "Line",
    }
}

/// The localized name of a style of the border pen in the menu.
#[must_use]
pub fn border_style_label_for(style: Option<BorderStyle>, cx: &App) -> SharedString {
    match style {
        None => t(cx, MessageKey::EditorBorderNone),
        Some(BorderStyle::Lines(LineStyle::Single)) => t(cx, MessageKey::EditorBorderStyleSolid),
        Some(BorderStyle::Dashes(DashStyle::Dotted)) => t(cx, MessageKey::EditorBorderStyleDotted),
        Some(BorderStyle::Dashes(DashStyle::Dashed)) => t(cx, MessageKey::EditorBorderStyleDashed),
        Some(BorderStyle::Lines(LineStyle::Double)) => t(cx, MessageKey::EditorBorderStyleDouble),
        Some(_) => SharedString::new_static(border_style_label(style)),
    }
}

/// The widths of the border pen in eighths of a point, in the order of Word's Line weight list.
pub const BORDER_WIDTHS: [u8; 9] = [2, 4, 6, 8, 12, 18, 24, 36, 48];

/// The name of a width of the border pen in the menu, in points, as Word writes it.
pub fn border_width_label(eighth_points: u8) -> &'static str {
    match eighth_points {
        2 => "¼ pt",
        4 => "½ pt",
        6 => "¾ pt",
        8 => "1 pt",
        12 => "1½ pt",
        18 => "2¼ pt",
        24 => "3 pt",
        36 => "4½ pt",
        48 => "6 pt",
        _ => "Line weight",
    }
}

/// Word's 15 highlight colors, in the order of Word's palette.
pub const HIGHLIGHTS: [HighlightColor; 15] = [
    HighlightColor::Yellow,
    HighlightColor::Green,
    HighlightColor::Cyan,
    HighlightColor::Magenta,
    HighlightColor::Blue,
    HighlightColor::Red,
    HighlightColor::DarkBlue,
    HighlightColor::DarkCyan,
    HighlightColor::DarkGreen,
    HighlightColor::DarkMagenta,
    HighlightColor::DarkRed,
    HighlightColor::DarkYellow,
    HighlightColor::DarkGray,
    HighlightColor::LightGray,
    HighlightColor::Black,
];

/// A highlight color's name in Word's palette.
pub fn highlight_label(color: HighlightColor) -> &'static str {
    match color {
        HighlightColor::Yellow => "Yellow",
        HighlightColor::Green => "Bright green",
        HighlightColor::Cyan => "Turquoise",
        HighlightColor::Magenta => "Pink",
        HighlightColor::Blue => "Blue",
        HighlightColor::Red => "Red",
        HighlightColor::DarkBlue => "Dark blue",
        HighlightColor::DarkCyan => "Teal",
        HighlightColor::DarkGreen => "Green",
        HighlightColor::DarkMagenta => "Violet",
        HighlightColor::DarkRed => "Dark red",
        HighlightColor::DarkYellow => "Dark yellow",
        HighlightColor::DarkGray => "Gray 50%",
        HighlightColor::LightGray => "Gray 25%",
        HighlightColor::Black => "Black",
        HighlightColor::White => "White",
        _ => "Highlight",
    }
}

/// The color that Word draws for a highlight, from the canonical `ST_HighlightColor` table in
/// `f-office-docx`.
pub fn highlight_rgb(color: HighlightColor) -> Rgb {
    let [r, g, b] = color.rgb();
    Rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
}

/// Whether a toggle of the selection's formatting shows as pressed: only when the whole selection
/// has the property.
pub fn pressed(state: TriState) -> bool {
    state == TriState::On
}

/// Whether the selection's text is raised as superscript: on, off, or mixed.
pub fn superscript(format: &SelectionFormat) -> TriState {
    vertically(format, VerticalAlign::Superscript)
}

/// Whether the selection's text is lowered as subscript: on, off, or mixed.
pub fn subscript(format: &SelectionFormat) -> TriState {
    vertically(format, VerticalAlign::Subscript)
}

/// Whether the selection's text takes the vertical alignment `align`: on, off, or mixed.
fn vertically(format: &SelectionFormat, align: VerticalAlign) -> TriState {
    match format.vertical_align {
        Some(own) if own == align => TriState::On,
        Some(_) => TriState::Off,
        None => TriState::Mixed,
    }
}

/// The indent of the first line of the paragraphs against their other lines in twips, as the
/// dialogs and rulers show it: positive for a first-line indent, negative for a hanging one
/// (`None` when mixed).
pub fn first_line_twips(format: &SelectionFormat) -> Option<i32> {
    let twips = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
    format.first_line.and_then(|first| match first {
        FirstLine::Indent(length) => Some(twips(length)),
        FirstLine::Hanging(length) => Some(-twips(length)),
        _ => None,
    })
}

/// Whether the paragraphs have one pagination flag.
pub fn has_pagination(format: &SelectionFormat, flag: PaginationFlag) -> bool {
    match flag {
        PaginationFlag::KeepWithNext => format.keep_with_next,
        PaginationFlag::KeepLinesTogether => format.keep_lines_together,
        PaginationFlag::WidowOrphanControl => format.widow_control,
        PaginationFlag::PageBreakBefore => format.page_break_before,
    }
}

/// A color in RGB, as Word's file writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub u32);

impl Rgb {
    /// The color as Word's file writes it: six hexadecimal digits, `RRGGBB`.
    pub fn hex(self) -> String {
        format!("{:06X}", self.0 & 0x00FF_FFFF)
    }

    /// The color of its red, green and blue bytes.
    pub fn from_bytes([red, green, blue]: [u8; 3]) -> Rgb {
        Rgb(u32::from_be_bytes([0, red, green, blue]))
    }

    /// The color's red, green and blue bytes.
    pub fn bytes(self) -> [u8; 3] {
        let [_, red, green, blue] = self.0.to_be_bytes();
        [red, green, blue]
    }

    /// The color of six hexadecimal digits, `RRGGBB`.
    pub fn from_hex(hex: &str) -> Option<Rgb> {
        if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok().map(Rgb)
    }
}

/// A color of the document theme's color scheme, in the order of Word's palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeColorSlot {
    /// Background 1 (`bg1`).
    Background1,
    /// Text 1 (`tx1`).
    Text1,
    /// Background 2 (`bg2`).
    Background2,
    /// Text 2 (`tx2`).
    Text2,
    /// Accent 1.
    Accent1,
    /// Accent 2.
    Accent2,
    /// Accent 3.
    Accent3,
    /// Accent 4.
    Accent4,
    /// Accent 5.
    Accent5,
    /// Accent 6.
    Accent6,
}

impl ThemeColorSlot {
    /// Every slot, in the order of Word's palette.
    pub const ALL: [ThemeColorSlot; 10] = [
        ThemeColorSlot::Background1,
        ThemeColorSlot::Text1,
        ThemeColorSlot::Background2,
        ThemeColorSlot::Text2,
        ThemeColorSlot::Accent1,
        ThemeColorSlot::Accent2,
        ThemeColorSlot::Accent3,
        ThemeColorSlot::Accent4,
        ThemeColorSlot::Accent5,
        ThemeColorSlot::Accent6,
    ];

    /// The slot's name in the palette.
    pub fn label(self) -> &'static str {
        match self {
            ThemeColorSlot::Background1 => "Background 1",
            ThemeColorSlot::Text1 => "Text 1",
            ThemeColorSlot::Background2 => "Background 2",
            ThemeColorSlot::Text2 => "Text 2",
            ThemeColorSlot::Accent1 => "Accent 1",
            ThemeColorSlot::Accent2 => "Accent 2",
            ThemeColorSlot::Accent3 => "Accent 3",
            ThemeColorSlot::Accent4 => "Accent 4",
            ThemeColorSlot::Accent5 => "Accent 5",
            ThemeColorSlot::Accent6 => "Accent 6",
        }
    }
}

/// A tint or shade of a theme color, as Word's palette offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeShade {
    /// The theme color itself.
    Base,
    /// Lighter by a percentage.
    Lighter(u8),
    /// Darker by a percentage.
    Darker(u8),
}

/// A section's page margins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Margins {
    /// The left margin.
    pub left: Twips,
    /// The right margin.
    pub right: Twips,
    /// The top margin.
    pub top: Twips,
    /// The bottom margin.
    pub bottom: Twips,
}

/// A paragraph's indents, as Word's file holds them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Indents {
    /// The left indent, from the left margin.
    pub left: Twips,
    /// The right indent, from the right margin.
    pub right: Twips,
    /// The first line's place from the left indent: more than zero for a first line indent, less
    /// than zero for a hanging indent.
    pub first_line: Twips,
}

#[cfg(test)]
mod tests {
    use super::Rgb;

    #[test]
    fn colors_go_to_and_from_word_s_hex() {
        assert_eq!(Rgb(0xC00000).hex(), "C00000");
        assert_eq!(Rgb(0x00B0F0).hex(), "00B0F0");
        assert_eq!(Rgb::from_hex("00B0F0"), Some(Rgb(0x00B0F0)));
        assert_eq!(Rgb::from_hex("auto"), None);
        assert_eq!(Rgb::from_hex("12345"), None);
        assert_eq!(Rgb::from_hex("+12345"), None);
    }
}
