//! The toolbar: one row of formatting controls in groups, as in Google Docs.
//!
//! Each control shows the formatting at the caret or of the selection. When the window is too
//! narrow, whole groups move into the overflow button at the right end, the group of rank 1 first,
//! then rank 2 and so on, until the rest fits ([`fit`]). The groups without a rank never move.

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, Focusable as _, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenu},
    popover::Popover,
    tooltip::Tooltip,
};

use super::command::{
    ALIGNMENTS, BORDER_ITEMS, BORDER_STYLES, BORDER_WIDTHS, Command, HIGHLIGHTS, LINE_SPACINGS,
    Rgb, ThemeColorSlot, ThemeShade, border_command, border_item_label_for, border_style_label_for,
    border_width_label, highlight_label, pressed, style_label_for,
};
use super::command_table::{
    CONTEXT, EDITING_MODES, RunCommand, TopMenu, ZOOM_LEVELS, alignment_label, label_for,
    mode_label_for, same_zoom, submenu_label, zoom_label_for,
};
use super::icons::Icon;
use super::menus::{enabled, entries_under, fill};
use super::palette::{
    STANDARD_COLORS, ThemeColors, highlight_hsla, hsla, shade_label, shaded_rgb, shades,
    text_color_hsla,
};
use super::{ChromeState, EditorShell};
use crate::contract::{
    Alignment, BorderPen, BuiltInStyle, CellBorderSides, EditingMode, EditorCommand,
    HighlightColor, HostAction, LineSpacingPreset, ListKind, TriState, ZoomLevel,
};
use crate::i18n::{MessageKey, is_rtl, t};
use crate::theme::{ChromeTheme, Palette, size};

/// The space between two controls of a group.
const GAP: f32 = 2.0;
/// The width of the line between two groups, with its space on both sides.
const SEPARATOR: f32 = 13.0;
/// The space inside the toolbar at each end.
const PADDING: f32 = 8.0;
/// The space between the toolbar and the window's edges, as between Google Docs' toolbar and
/// its window's edges.
const MARGIN: f32 = 16.0;
/// The space below the toolbar's pill, above the ruler. With the header's 2 pixels below the menu
/// bar's row it keeps the space under the pill near the space over it, from the menu bar's text.
pub(super) const SPACE_BELOW: f32 = 6.0;
/// The space above the toolbar's pill when no header area lies over it, as when the menus are
/// hidden: the window's top edge does not touch the pill.
pub(super) const SPACE_ABOVE_ALONE: f32 = 6.0;
/// The width of the arrow part of a split button or a list.
const ARROW: f32 = 16.0;
/// The font sizes of the size list, in points, as in Google Docs.
pub const FONT_SIZES: [u32; 14] = [8, 9, 10, 11, 12, 14, 18, 24, 30, 36, 48, 60, 72, 96];

/// The styles of the toolbar's style list, which shows each in its own look.
const TOOLBAR_STYLES: [BuiltInStyle; 6] = [
    BuiltInStyle::Normal,
    BuiltInStyle::Title,
    BuiltInStyle::Subtitle,
    BuiltInStyle::Heading(1),
    BuiltInStyle::Heading(2),
    BuiltInStyle::Heading(3),
];
/// The smallest and the largest font size that Word takes, in points.
const FONT_SIZE_RANGE: (f32, f32) = (1.0, 1638.0);

/// A group of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolbarGroup {
    /// Undo and Redo.
    History,
    /// Print and the zoom box.
    Output,
    /// The styles list.
    Style,
    /// The font list.
    Font,
    /// The font size controls.
    Size,
    /// Bold, Italic and Underline.
    Emphasis,
    /// Text color and highlight color.
    Color,
    /// Insert link and image.
    Link,
    /// Alignment and line spacing.
    Paragraph,
    /// Numbered and bulleted lists.
    Lists,
    /// Decrease and increase indent.
    Indent,
    /// Clear formatting.
    Clear,
    /// The borders of table cells, which show while the selection is in a table.
    Table,
    /// Hide the menus.
    RightEnd,
}

impl ToolbarGroup {
    /// Every group, in the toolbar's order.
    pub const ALL: [ToolbarGroup; 14] = [
        ToolbarGroup::History,
        ToolbarGroup::Output,
        ToolbarGroup::Style,
        ToolbarGroup::Font,
        ToolbarGroup::Size,
        ToolbarGroup::Emphasis,
        ToolbarGroup::Color,
        ToolbarGroup::Link,
        ToolbarGroup::Paragraph,
        ToolbarGroup::Lists,
        ToolbarGroup::Indent,
        ToolbarGroup::Clear,
        ToolbarGroup::Table,
        ToolbarGroup::RightEnd,
    ];

    /// The rank in which the group moves into the overflow, 1 first; `None` for a group that never
    /// moves.
    pub fn rank(self) -> Option<u8> {
        match self {
            ToolbarGroup::History
            | ToolbarGroup::Size
            | ToolbarGroup::Emphasis
            | ToolbarGroup::RightEnd => None,
            ToolbarGroup::Clear => Some(1),
            ToolbarGroup::Indent => Some(2),
            ToolbarGroup::Lists => Some(3),
            ToolbarGroup::Paragraph => Some(4),
            ToolbarGroup::Link => Some(5),
            ToolbarGroup::Color => Some(6),
            ToolbarGroup::Output => Some(7),
            ToolbarGroup::Font => Some(8),
            ToolbarGroup::Style => Some(9),
            ToolbarGroup::Table => Some(10),
        }
    }

    /// The group's name, which its element carries for tests.
    pub fn name(self) -> &'static str {
        match self {
            ToolbarGroup::History => "history",
            ToolbarGroup::Output => "output",
            ToolbarGroup::Style => "style",
            ToolbarGroup::Font => "font",
            ToolbarGroup::Size => "size",
            ToolbarGroup::Emphasis => "emphasis",
            ToolbarGroup::Color => "color",
            ToolbarGroup::Link => "link",
            ToolbarGroup::Paragraph => "paragraph",
            ToolbarGroup::Lists => "lists",
            ToolbarGroup::Indent => "indent",
            ToolbarGroup::Clear => "clear",
            ToolbarGroup::Table => "table",
            ToolbarGroup::RightEnd => "right-end",
        }
    }

    /// The selector of the group's element in tests.
    pub fn selector(self) -> &'static str {
        match self {
            ToolbarGroup::History => "toolbar-history",
            ToolbarGroup::Output => "toolbar-output",
            ToolbarGroup::Style => "toolbar-style",
            ToolbarGroup::Font => "toolbar-font",
            ToolbarGroup::Size => "toolbar-size",
            ToolbarGroup::Emphasis => "toolbar-emphasis",
            ToolbarGroup::Color => "toolbar-color",
            ToolbarGroup::Link => "toolbar-link",
            ToolbarGroup::Paragraph => "toolbar-paragraph",
            ToolbarGroup::Lists => "toolbar-lists",
            ToolbarGroup::Indent => "toolbar-indent",
            ToolbarGroup::Clear => "toolbar-clear",
            ToolbarGroup::Table => "toolbar-table",
            ToolbarGroup::RightEnd => "toolbar-right-end",
        }
    }
}

/// A control of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// Print.
    Print,
    /// Paint format (Format Painter toggle).
    PaintFormat,
    /// The zoom box and its list.
    Zoom,
    /// The styles list.
    Style,
    /// The font list.
    Font,
    /// Decrease font size.
    Shrink,
    /// The font size box and its list.
    SizeBox,
    /// Increase font size.
    Grow,
    /// Bold.
    Bold,
    /// Italic.
    Italic,
    /// Underline.
    Underline,
    /// Text color palette button.
    TextColor,
    /// Highlight color palette button.
    Highlight,
    /// Insert link.
    Link,
    /// Insert image.
    Image,
    /// The alignment menu.
    Align,
    /// The line & paragraph spacing menu.
    LineSpacing,
    /// Numbered list, a split button with Word's numbering library.
    NumberedList,
    /// Bulleted list, a split button with Word's bullet library.
    BulletedList,
    /// Decrease indent.
    DecreaseIndent,
    /// Increase indent.
    IncreaseIndent,
    /// Clear formatting.
    ClearFormatting,
    /// The borders of the selected cells, a split button with Word's Borders list.
    Borders,
    /// The style of the border pen.
    LineStyle,
    /// The width of the border pen.
    LineWeight,
    /// The color of the border pen, with its palette.
    PenColor,
    /// The editing mode, a button with the menu of Editing, Suggesting and Viewing.
    Mode,
    /// Hide or show the menus.
    CompactChrome,
}

impl Control {
    /// Every control, in the toolbar's order.
    pub const ALL: [Control; 30] = [
        Control::Undo,
        Control::Redo,
        Control::Print,
        Control::PaintFormat,
        Control::Zoom,
        Control::Style,
        Control::Font,
        Control::Shrink,
        Control::SizeBox,
        Control::Grow,
        Control::Bold,
        Control::Italic,
        Control::Underline,
        Control::TextColor,
        Control::Highlight,
        Control::Link,
        Control::Image,
        Control::Align,
        Control::LineSpacing,
        Control::NumberedList,
        Control::BulletedList,
        Control::DecreaseIndent,
        Control::IncreaseIndent,
        Control::ClearFormatting,
        Control::Borders,
        Control::LineStyle,
        Control::LineWeight,
        Control::PenColor,
        Control::Mode,
        Control::CompactChrome,
    ];

    /// The control's group.
    pub fn group(self) -> ToolbarGroup {
        match self {
            Control::Undo | Control::Redo => ToolbarGroup::History,
            Control::Print | Control::PaintFormat | Control::Zoom => ToolbarGroup::Output,
            Control::Style => ToolbarGroup::Style,
            Control::Font => ToolbarGroup::Font,
            Control::Shrink | Control::SizeBox | Control::Grow => ToolbarGroup::Size,
            Control::Bold | Control::Italic | Control::Underline => ToolbarGroup::Emphasis,
            Control::TextColor | Control::Highlight => ToolbarGroup::Color,
            Control::Link | Control::Image => ToolbarGroup::Link,
            Control::Align | Control::LineSpacing => ToolbarGroup::Paragraph,
            Control::NumberedList | Control::BulletedList => ToolbarGroup::Lists,
            Control::DecreaseIndent | Control::IncreaseIndent => ToolbarGroup::Indent,
            Control::ClearFormatting => ToolbarGroup::Clear,
            Control::Borders | Control::LineStyle | Control::LineWeight | Control::PenColor => {
                ToolbarGroup::Table
            }
            Control::Mode | Control::CompactChrome => ToolbarGroup::RightEnd,
        }
    }

    /// The control's width in logical pixels.
    pub fn width(self) -> f32 {
        match self {
            Control::Style => 108.0,
            Control::Font => 148.0,
            Control::Zoom => 56.0 + ARROW,
            Control::SizeBox => 36.0 + ARROW,
            Control::LineStyle => 76.0,
            Control::LineWeight => 60.0,
            Control::Align
            | Control::NumberedList
            | Control::BulletedList
            | Control::Borders
            | Control::PenColor
            | Control::Mode => size::BUTTON + ARROW,
            _ => size::BUTTON,
        }
    }

    /// The commands that the control runs; it shows while the chrome offers one of them.
    fn commands(self) -> Vec<Command> {
        use EditorCommand as E;
        let editor = |commands: &mut dyn Iterator<Item = EditorCommand>| -> Vec<Command> {
            commands.map(Command::Editor).collect()
        };
        match self {
            Control::Zoom => editor(&mut ZOOM_LEVELS.into_iter().map(E::SetZoom)),
            Control::Style => editor(&mut TOOLBAR_STYLES.into_iter().map(E::ApplyStyle)),
            Control::Align => editor(&mut ALIGNMENTS.into_iter().map(E::Align)),
            Control::LineSpacing => editor(&mut LINE_SPACINGS.into_iter().map(E::SetLineSpacing)),
            Control::Borders => editor(&mut BORDER_ITEMS.concat().into_iter().map(border_command)),
            Control::LineStyle => editor(&mut BORDER_STYLES.into_iter().map(E::SetBorderPenStyle)),
            Control::LineWeight => editor(&mut BORDER_WIDTHS.into_iter().map(E::SetBorderPenWidth)),
            Control::Mode => editor(&mut EDITING_MODES.into_iter().map(E::SetEditingMode)),
            control => vec![control.command()],
        }
    }

    /// The command that runs the control, or the first of its family's.
    fn command(self) -> Command {
        use EditorCommand as E;
        Command::Editor(match self {
            Control::Undo => E::Undo,
            Control::Redo => E::Redo,
            Control::Print => return Command::Host(HostAction::Print),
            Control::PaintFormat => E::TogglePaintFormat,
            Control::Zoom => E::SetZoom(ZoomLevel::Percent(100)),
            Control::Style => E::ApplyStyle(BuiltInStyle::Normal),
            Control::Font => E::SetFontFamily(String::new()),
            Control::Shrink => E::ShrinkFontOnePoint,
            Control::SizeBox => E::SetFontSize(22),
            Control::Grow => E::GrowFontOnePoint,
            Control::Bold => E::ToggleBold,
            Control::Italic => E::ToggleItalic,
            Control::Underline => E::ToggleUnderline,
            Control::TextColor => E::SetTextColor(None),
            Control::Highlight => E::SetHighlight(None),
            Control::Link => E::OpenLinkPopover,
            Control::Image => E::OpenInsertImage,
            Control::Align => E::Align(Alignment::Start),
            Control::LineSpacing => E::SetLineSpacing(LineSpacingPreset::Single),
            Control::NumberedList => E::ToggleNumberedList,
            Control::BulletedList => E::ToggleBulletedList,
            Control::DecreaseIndent => E::DecreaseIndent,
            Control::IncreaseIndent => E::IncreaseIndent,
            Control::ClearFormatting => E::ClearFormatting,
            Control::Borders => border_command(Some(CellBorderSides::All)),
            Control::LineStyle => E::SetBorderPenStyle(None),
            Control::LineWeight => E::SetBorderPenWidth(BorderPen::default().width_eighth_points),
            Control::PenColor => E::SetBorderPenColor(None),
            Control::Mode => E::SetEditingMode(EditingMode::Editing),
            Control::CompactChrome => E::ToggleCompactChrome,
        })
    }
}

/// The icon of an editing mode.
pub fn mode_icon(mode: EditingMode) -> Icon {
    match mode {
        EditingMode::Suggesting => Icon::Suggest,
        EditingMode::Viewing => Icon::Eye,
        _ => Icon::Edit,
    }
}

/// The width of a group of controls.
pub fn group_width(controls: &[Control]) -> f32 {
    let widths: f32 = controls.iter().map(|control| control.width()).sum();
    widths + GAP * controls.len().saturating_sub(1) as f32
}

/// The width of the toolbar's row with some groups in the overflow.
pub fn row_width(groups: &[(ToolbarGroup, f32)], collapsed: &[ToolbarGroup]) -> f32 {
    let shown: Vec<f32> = groups
        .iter()
        .filter(|(group, _)| !collapsed.contains(group))
        .map(|(_, width)| *width)
        .collect();
    let mut width = 2.0 * PADDING
        + shown.iter().sum::<f32>()
        + SEPARATOR * shown.len().saturating_sub(1) as f32;
    if !collapsed.is_empty() {
        width += SEPARATOR + size::BUTTON;
    }
    width
}

/// The groups that move into the overflow for a width: none when all fit, else the groups by rank,
/// 1 first, until the rest fits.
pub fn fit(groups: &[(ToolbarGroup, f32)], available: f32) -> Vec<ToolbarGroup> {
    let mut ranked: Vec<(u8, ToolbarGroup)> = groups
        .iter()
        .filter_map(|(group, _)| group.rank().map(|rank| (rank, *group)))
        .collect();
    ranked.sort_unstable_by_key(|(rank, _)| *rank);
    let mut collapsed = Vec::new();
    let mut next = ranked.into_iter();
    while row_width(groups, &collapsed) > available {
        match next.next() {
            Some((_, group)) => collapsed.push(group),
            None => break,
        }
    }
    collapsed
}

/// The width that the toolbar has in a window of the given width.
pub fn available_width(window_width: f32) -> f32 {
    window_width - 2.0 * MARGIN
}

/// How the zoom box shows a zoom.
pub fn zoom_text(level: ZoomLevel) -> SharedString {
    match level.percent() {
        None => "Fit".into(),
        Some(percent) => format!("{percent}%").into(),
    }
}

/// How the size box shows a size in half points; empty for a mixed size.
pub fn size_text(half_points: Option<u32>) -> SharedString {
    match half_points {
        None => SharedString::default(),
        Some(half) if half % 2 == 0 => format!("{}", half / 2).into(),
        Some(half) => format!("{}.5", half / 2).into(),
    }
}

/// The size in half points that a typed value in points asks for: Word takes 1 to 1638 points in
/// steps of a half point.
pub fn parse_size(text: &str) -> Option<u32> {
    let points: f32 = text.trim().parse().ok()?;
    if !(FONT_SIZE_RANGE.0..=FONT_SIZE_RANGE.1).contains(&points) {
        return None;
    }
    let half = (points * 2.0).round();
    Some(half as u32)
}

/// A popover of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Popup {
    TextColor,
    Highlight,
    Align,
    PenColor,
}

/// What a list's split button shows and runs.
struct ListButton {
    id: &'static str,
    icon: Icon,
    command: EditorCommand,
    pressed: bool,
    /// The Format submenu that the arrow shows as its menu.
    library: &'static str,
}

/// The toolbar's state: the size box, the open popover and the last border item.
pub(super) struct ToolbarState {
    size: Entity<InputState>,
    popup: Option<Popup>,
    overflow: bool,
    /// The item of the Borders list that the split button's main part runs: the last one run,
    /// and at first All borders.
    border_item: Option<CellBorderSides>,
    /// Whether the selection is in a table, which the table's group shows for.
    in_table: bool,
    _events: Subscription,
}

impl ToolbarState {
    pub(super) fn new(
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<EditorShell>,
    ) -> ToolbarState {
        let size_value = size_text(state.format.font_size_half_pt);
        let size = cx.new(|cx| InputState::new(window, cx).default_value(size_value));
        let size_events = cx.subscribe_in(
            &size,
            window,
            |shell: &mut EditorShell, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    shell.commit_size(window, cx);
                    shell.focus_document(window, cx);
                }
                InputEvent::Blur => shell.commit_size(window, cx),
                InputEvent::Change | InputEvent::Focus => {}
            },
        );
        ToolbarState {
            size,
            popup: None,
            overflow: false,
            border_item: Some(CellBorderSides::All),
            in_table: state.in_table,
            _events: size_events,
        }
    }

    /// Keeps the item of the Borders list that `command` runs, from the toolbar or a menu, for
    /// the split button's main part.
    pub(super) fn remember(&mut self, command: &Command) -> bool {
        if let Some(item) = BORDER_ITEMS
            .concat()
            .into_iter()
            .find(|item| *command == Command::Editor(border_command(*item)))
            && self.border_item != item
        {
            self.border_item = item;
            return true;
        }
        false
    }

    /// Shows the size of the selection, unless the user is typing in its box.
    pub(super) fn sync(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<EditorShell>,
    ) {
        self.in_table = state.in_table;
        set_unless_focused(
            &self.size,
            size_text(state.format.font_size_half_pt),
            window,
            cx,
        );
    }

    /// Whether the size box has the focus.
    pub(super) fn field_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.size.focus_handle(cx).contains_focused(window, cx)
    }
}

fn set_unless_focused(
    field: &Entity<InputState>,
    text: SharedString,
    window: &mut Window,
    cx: &mut Context<EditorShell>,
) {
    if field.focus_handle(cx).contains_focused(window, cx) || field.read(cx).value() == text {
        return;
    }
    field.update(cx, |input, cx| input.set_value(text, window, cx));
}

/// One swatch of a color palette.
fn swatch(
    id: impl Into<ElementId>,
    color: Hsla,
    name: SharedString,
    current: bool,
    palette: &Palette,
    pick: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let selector = name.clone();
    div()
        .id(id)
        .debug_selector(move || format!("swatch-{selector}"))
        .size(px(18.0))
        .flex_none()
        .bg(color)
        .border_1()
        .border_color(if current {
            palette.foreground.hsla()
        } else {
            palette.border.hsla()
        })
        .cursor_pointer()
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
        .on_click(move |_, window, cx| pick(window, cx))
}

impl EditorShell {
    fn commit_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state(cx);
        let typed = self.toolbar.size.read(cx).value();
        if let Some(half) = parse_size(&typed)
            && Some(half) != state.format.font_size_half_pt
        {
            self.run(
                Command::Editor(EditorCommand::SetFontSize(half)),
                window,
                cx,
            );
        }
        let shown = size_text(self.state(cx).format.font_size_half_pt);
        self.toolbar
            .size
            .update(cx, |input, cx| input.set_value(shown, window, cx));
    }

    fn set_popup(&mut self, popup: Option<Popup>, cx: &mut Context<Self>) {
        self.toolbar.popup = popup;
        self.bars.notify_toolbar(cx);
        cx.notify();
    }

    /// Closes the toolbar's popovers and its overflow, as a command run from one of them does.
    pub(super) fn close_toolbar_popups(&mut self, cx: &mut Context<Self>) {
        if self.toolbar.popup.is_none() && !self.toolbar.overflow {
            return;
        }
        self.toolbar.popup = None;
        self.toolbar.overflow = false;
        self.bars.notify_toolbar(cx);
        cx.notify();
    }

    /// Whether the toolbar's overflow is open.
    pub fn overflow_open(&self) -> bool {
        self.toolbar.overflow
    }

    /// Whether a popover of the toolbar is open: a color palette or the alignments.
    pub fn toolbar_popover_open(&self) -> bool {
        self.toolbar.popup.is_some()
    }

    /// Applies a text color from the palette.
    fn pick_text_color(
        &mut self,
        color: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_popup(None, cx);
        self.run(
            Command::Editor(EditorCommand::SetTextColor(color)),
            window,
            cx,
        );
    }

    /// Sets the border pen's color, `None` for automatic, from a color of the palette.
    fn pick_pen_color(
        &mut self,
        color: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rgb = color.as_deref().and_then(Rgb::from_hex).map(Rgb::bytes);
        if color.is_some() && rgb.is_none() {
            return;
        }
        self.set_popup(None, cx);
        self.run(
            Command::Editor(EditorCommand::SetBorderPenColor(rgb)),
            window,
            cx,
        );
    }

    /// Applies a highlight, or removes it, from the palette.
    fn pick_highlight(
        &mut self,
        color: Option<HighlightColor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_popup(None, cx);
        self.run(
            Command::Editor(EditorCommand::SetHighlight(color)),
            window,
            cx,
        );
    }

    /// The groups that the toolbar draws, with their widths.
    pub fn toolbar_groups(&self, cx: &App) -> Vec<(ToolbarGroup, f32)> {
        ToolbarGroup::ALL
            .into_iter()
            .filter_map(|group| {
                let controls = self.group_controls(group, cx);
                (!controls.is_empty()).then(|| (group, group_width(&controls)))
            })
            .collect()
    }

    /// The groups in the overflow at the window's width.
    pub fn collapsed_groups(&self, window: &Window, cx: &App) -> Vec<ToolbarGroup> {
        let width = f32::from(window.viewport_size().width);
        fit(&self.toolbar_groups(cx), available_width(width))
    }

    fn group_controls(&self, group: ToolbarGroup, cx: &App) -> Vec<Control> {
        if group == ToolbarGroup::Table && !self.toolbar.in_table {
            return Vec::new();
        }
        let unified = self.config().unified_titlebar;
        Control::ALL
            .into_iter()
            .filter(|control| {
                control.group() == group
                    && !(unified && *control == Control::Print)
                    && control
                        .commands()
                        .iter()
                        .any(|command| self.available(command, cx))
            })
            .collect()
    }

    fn command_button(
        &self,
        id: impl Into<ElementId>,
        command: Command,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> Button {
        let tooltip = label_for(&command, cx);
        let on = enabled(&command, state);
        let action = RunCommand(command.clone());
        Button::new(id)
            .ghost()
            .p_0()
            .h(px(size::BUTTON))
            .w(px(size::BUTTON))
            .disabled(!on)
            .tooltip_with_action(tooltip, &action, Some(CONTEXT))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.run(command.clone(), window, cx);
            }))
    }

    fn icon_button(
        &self,
        id: &'static str,
        icon: Icon,
        command: Command,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> Button {
        let palette = ChromeTheme::palette(cx);
        let color = if enabled(&command, state) {
            palette.foreground.hsla()
        } else {
            palette.muted_foreground.hsla().opacity(0.6)
        };
        self.command_button(id, command, state, cx)
            .child(icon.element(size::ICON, color))
    }

    fn arrow(&self, id: impl Into<ElementId>, tooltip: SharedString, cx: &App) -> Button {
        let palette = ChromeTheme::palette(cx);
        Button::new(id)
            .ghost()
            .p_0()
            .h(px(size::BUTTON))
            .w(px(ARROW))
            .tooltip(tooltip)
            .child(Icon::ChevronDown.element(12.0, palette.foreground.hsla()))
    }

    /// A list button: a label and an arrow that opens a menu. A label too long for the button
    /// ends in an ellipsis before the arrow.
    fn list_button(&self, id: &'static str, text: SharedString, width: f32, cx: &App) -> Button {
        let palette = ChromeTheme::palette(cx);
        Button::new(id)
            .ghost()
            .px_0()
            .h(px(size::BUTTON))
            .w(px(width))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .w_full()
                    .px_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(text),
                    )
                    .child(Icon::ChevronDown.element(12.0, palette.foreground.hsla())),
            )
    }

    /// The mode button: the icon of the editing mode and an arrow, which open the menu of the
    /// three modes, each off where the access does not allow it. Suggesting fills the button.
    fn render_mode(&self, state: &ChromeState, cx: &mut Context<Self>) -> AnyElement {
        use EditorCommand as E;
        let palette = ChromeTheme::palette(cx);
        let fg = palette.foreground.hsla();
        let current = state.view.editing_mode;
        let access = state.access;
        let document = self.target.focus.clone();
        let modes: Vec<EditingMode> = EDITING_MODES
            .into_iter()
            .filter(|mode| self.available(&Command::Editor(E::SetEditingMode(*mode)), cx))
            .collect();
        let button = Button::new("editing-mode")
            .ghost()
            .px_0()
            .h(px(size::BUTTON))
            .w(px(Control::Mode.width()))
            .when(current == EditingMode::Suggesting, |button| {
                button.bg(palette.suggesting.hsla())
            })
            .tooltip(mode_label_for(current, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .child(mode_icon(current).element(size::ICON, fg))
                    .child(Icon::ChevronDown.element(12.0, fg)),
            )
            .dropdown_menu(move |mut menu, _, cx| {
                menu = menu.action_context(document.clone());
                for mode in modes.iter().copied() {
                    menu = menu.menu_with_check_and_disabled(
                        mode_label_for(mode, cx),
                        mode == current,
                        Box::new(RunCommand(Command::Editor(E::SetEditingMode(mode)))),
                        !access.allows(mode),
                    );
                }
                menu
            });
        div()
            .flex_none()
            .debug_selector(|| "editing-mode".to_owned())
            .child(button)
            .into_any_element()
    }

    fn render_control(
        &self,
        control: Control,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use EditorCommand as E;
        let palette = ChromeTheme::palette(cx);
        let fg = palette.foreground.hsla();
        let format = &state.format;
        let document = self.target.focus.clone();
        match control {
            Control::Undo => self
                .icon_button("undo", Icon::Undo, Command::Editor(E::Undo), state, cx)
                .into_any_element(),
            Control::Redo => self
                .icon_button("redo", Icon::Redo, Command::Editor(E::Redo), state, cx)
                .into_any_element(),
            Control::Print => self
                .icon_button(
                    "print",
                    Icon::Print,
                    Command::Host(HostAction::Print),
                    state,
                    cx,
                )
                .into_any_element(),
            Control::PaintFormat => self
                .command_button(
                    "paint-format",
                    Command::Editor(E::TogglePaintFormat),
                    state,
                    cx,
                )
                .selected(state.view.paint_format_active)
                .child(Icon::PaintFormat.element(size::ICON, fg))
                .into_any_element(),
            Control::Zoom => {
                let current = state.view.zoom;
                let levels: Vec<ZoomLevel> = ZOOM_LEVELS
                    .into_iter()
                    .filter(|level| self.available(&Command::Editor(E::SetZoom(*level)), cx))
                    .collect();
                // The whole box opens the list, as Google Docs' zoom box does.
                self.list_button(
                    "zoom-list",
                    zoom_label_for(current, cx),
                    control.width(),
                    cx,
                )
                .tooltip(t(cx, MessageKey::CommonZoom))
                .dropdown_menu(move |mut menu, _, cx| {
                    menu = menu.action_context(document.clone());
                    for level in levels.iter().copied() {
                        menu = menu.menu_with_check(
                            zoom_label_for(level, cx),
                            same_zoom(current, level),
                            Box::new(RunCommand(Command::Editor(E::SetZoom(level)))),
                        );
                    }
                    menu
                })
                .into_any_element()
            }
            Control::Style => {
                let current = format.style;
                let text = current
                    .map(|style| style_label_for(style, cx))
                    .unwrap_or_default();
                let styles: Vec<BuiltInStyle> = TOOLBAR_STYLES
                    .into_iter()
                    .filter(|style| self.available(&Command::Editor(E::ApplyStyle(*style)), cx))
                    .collect();
                self.list_button("style-list", text, control.width(), cx)
                    .tooltip(t(cx, MessageKey::EditorToolbarStyles))
                    .dropdown_menu(move |mut menu, _, _| {
                        menu = menu.action_context(document.clone());
                        for style in styles.iter().copied() {
                            menu = menu.menu_element_with_check(
                                current == Some(style),
                                Box::new(RunCommand(Command::Editor(E::ApplyStyle(style)))),
                                move |_, cx| style_preview(style, cx),
                            );
                        }
                        menu
                    })
                    .into_any_element()
            }
            Control::Font => {
                let fonts = state.fonts.clone();
                let current = format.font_family.clone();
                let text = font_label(current.as_deref(), state.drawing_font.as_deref());
                self.list_button("font-list", text, control.width(), cx)
                    .tooltip(t(cx, MessageKey::EditorToolbarFont))
                    .dropdown_menu(move |menu, _, cx| {
                        font_menu(
                            menu.action_context(document.clone()),
                            &fonts,
                            current.as_deref(),
                            &cx.text_system().all_font_names(),
                            cx,
                        )
                    })
                    .into_any_element()
            }
            Control::Shrink => self
                .icon_button(
                    "shrink",
                    Icon::Minus,
                    Command::Editor(E::ShrinkFontOnePoint),
                    state,
                    cx,
                )
                .into_any_element(),
            Control::Grow => self
                .icon_button(
                    "grow",
                    Icon::Plus,
                    Command::Editor(E::GrowFontOnePoint),
                    state,
                    cx,
                )
                .into_any_element(),
            Control::SizeBox => {
                let current = format.font_size_half_pt;
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .w(px(control.width()))
                    .child(
                        div().w(px(36.0)).child(
                            Input::new(&self.toolbar.size)
                                .small()
                                .appearance(false)
                                .px_1(),
                        ),
                    )
                    .child(
                        self.arrow("size-list", "Font size".into(), cx)
                            .dropdown_menu(move |mut menu, _, _| {
                                menu = menu.action_context(document.clone());
                                for points in FONT_SIZES {
                                    let half = points * 2;
                                    menu = menu.menu_with_check(
                                        points.to_string(),
                                        current == Some(half),
                                        Box::new(RunCommand(Command::Editor(E::SetFontSize(half)))),
                                    );
                                }
                                menu
                            }),
                    )
                    .into_any_element()
            }
            Control::Bold => self.toggle(
                "bold",
                E::ToggleBold,
                format.bold,
                letter("B", fg).font_weight(FontWeight::BOLD),
                state,
                cx,
            ),
            Control::Italic => self.toggle(
                "italic",
                E::ToggleItalic,
                format.italic,
                letter("I", fg).italic(),
                state,
                cx,
            ),
            Control::Underline => self.toggle(
                "underline",
                E::ToggleUnderline,
                format.underline,
                letter("U", fg).underline(),
                state,
                cx,
            ),
            Control::TextColor => self.render_text_color(state, window, cx),
            Control::Highlight => self.render_highlight(state, window, cx),
            Control::Link => self
                .icon_button(
                    "link",
                    Icon::Link,
                    Command::Editor(E::OpenLinkPopover),
                    state,
                    cx,
                )
                .selected(format.active_link_url.is_some())
                .into_any_element(),
            Control::Image => self
                .icon_button(
                    "insert-image",
                    Icon::Image,
                    Command::Editor(E::OpenInsertImage),
                    state,
                    cx,
                )
                .into_any_element(),
            Control::Align => self.render_align(state, cx),
            Control::LineSpacing => {
                let (entries, depth) =
                    entries_under(self, TopMenu::Format, "Line & paragraph spacing", state, cx);
                Button::new("line-spacing")
                    .ghost()
                    .h(px(size::BUTTON))
                    .w(px(size::BUTTON))
                    .tooltip(t(cx, MessageKey::EditorMenuLineSpacing))
                    .child(Icon::LineSpacing.element(size::ICON, fg))
                    .dropdown_menu(move |menu, window, cx| {
                        fill(
                            menu.action_context(document.clone()),
                            &entries,
                            depth,
                            window,
                            cx,
                        )
                    })
                    .into_any_element()
            }
            Control::NumberedList => self.render_list(
                ListButton {
                    id: "numbered",
                    icon: Icon::NumberedList,
                    command: E::ToggleNumberedList,
                    pressed: format.list_kind == Some(ListKind::Numbered),
                    library: "Numbering library",
                },
                state,
                cx,
            ),
            Control::BulletedList => self.render_list(
                ListButton {
                    id: "bulleted",
                    icon: Icon::BulletedList,
                    command: E::ToggleBulletedList,
                    pressed: format.list_kind == Some(ListKind::Bulleted),
                    library: "Bullet library",
                },
                state,
                cx,
            ),
            Control::DecreaseIndent => self
                .icon_button(
                    "decrease-indent",
                    Icon::IndentDecrease,
                    Command::Editor(E::DecreaseIndent),
                    state,
                    cx,
                )
                .into_any_element(),
            Control::IncreaseIndent => self
                .icon_button(
                    "increase-indent",
                    Icon::IndentIncrease,
                    Command::Editor(E::IncreaseIndent),
                    state,
                    cx,
                )
                .into_any_element(),
            Control::ClearFormatting => self
                .icon_button(
                    "clear-formatting",
                    Icon::ClearFormatting,
                    Command::Editor(E::ClearFormatting),
                    state,
                    cx,
                )
                .into_any_element(),
            Control::Borders => self.render_borders(state, cx),
            Control::LineStyle => self.render_pen_list(
                ("line-style", "Line style"),
                border_style_label_for(state.view.border_pen.style, cx),
                control.width(),
                state,
                cx,
            ),
            Control::LineWeight => self.render_pen_list(
                ("line-weight", "Line weight"),
                SharedString::new_static(border_width_label(
                    state.view.border_pen.width_eighth_points,
                )),
                control.width(),
                state,
                cx,
            ),
            Control::PenColor => self.render_pen_color(state, cx),
            Control::Mode => self.render_mode(state, cx),
            Control::CompactChrome => {
                let (icon, tooltip) = if state.view.compact_chrome {
                    (Icon::ChevronDown, t(cx, MessageKey::EditorCmdShowMenus))
                } else {
                    (Icon::ChevronUp, t(cx, MessageKey::EditorCmdHideMenus))
                };
                self.command_button(
                    "compact-chrome",
                    Command::Editor(E::ToggleCompactChrome),
                    state,
                    cx,
                )
                .tooltip_with_action(
                    tooltip,
                    &RunCommand(Command::Editor(E::ToggleCompactChrome)),
                    Some(CONTEXT),
                )
                .child(icon.element(size::ICON, fg))
                .into_any_element()
            }
        }
    }

    fn toggle(
        &self,
        id: &'static str,
        command: EditorCommand,
        toggle: TriState,
        face: impl IntoElement,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.command_button(id, Command::Editor(command), state, cx)
            .selected(pressed(toggle))
            .child(face)
            .into_any_element()
    }

    fn render_text_color(
        &self,
        state: &ChromeState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let current = state.format.text_color_hex.clone();
        let bar = text_color_hsla(current.as_deref());
        let trigger = Button::new("text-color")
            .ghost()
            .p_0()
            .h(px(size::BUTTON))
            .w(px(Control::TextColor.width()))
            .tooltip(t(cx, MessageKey::EditorToolbarTextColor))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(letter("A", palette.foreground.hsla()).font_weight(FontWeight::BOLD))
                    .child(div().h(px(3.0)).w(px(14.0)).bg(bar)),
            );
        let shell = cx.entity().downgrade();
        let theme = state.theme_colors;
        self.popover(
            "text-color-palette",
            Popup::TextColor,
            trigger,
            cx,
            move |_, cx| {
                color_palette(
                    &shell,
                    (&theme, current.as_deref()),
                    EditorShell::pick_text_color,
                    cx,
                )
            },
        )
        .into_any_element()
    }

    fn render_highlight(
        &self,
        state: &ChromeState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let current = state.format.highlight;
        let bar = current.map_or(palette.border.hsla(), highlight_hsla);
        let trigger = Button::new("highlight")
            .ghost()
            .p_0()
            .h(px(size::BUTTON))
            .w(px(Control::Highlight.width()))
            .tooltip(t(cx, MessageKey::EditorToolbarHighlightColor))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(Icon::Highlight.element(14.0, palette.foreground.hsla()))
                    .child(div().h(px(3.0)).w(px(14.0)).bg(bar)),
            );
        let shell = cx.entity().downgrade();
        self.popover(
            "highlight-palette",
            Popup::Highlight,
            trigger,
            cx,
            move |window, cx| highlight_palette(&shell, current, window, cx),
        )
        .into_any_element()
    }

    /// The Borders split button: the main part runs the item of Word's Borders list that ran
    /// last, and the arrow opens the list (Format > Table > Borders).
    fn render_borders(&self, state: &ChromeState, cx: &mut Context<Self>) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let item = self.toolbar.border_item;
        let main = self
            .command_button("borders", Command::Editor(border_command(item)), state, cx)
            .tooltip(border_item_label_for(item, cx))
            .child(Icon::Borders.element(size::ICON, palette.foreground.hsla()));
        let (entries, depth) = entries_under(self, TopMenu::Format, "Borders", state, cx);
        let document = self.target.focus.clone();
        let arrow = self
            .arrow("borders-list", t(cx, MessageKey::EditorMenuBorders), cx)
            .disabled(!state.in_table)
            .dropdown_menu(move |menu, window, cx| {
                fill(
                    menu.action_context(document.clone()),
                    &entries,
                    depth,
                    window,
                    cx,
                )
            });
        split(main, arrow)
    }

    /// A list of the border pen's styles or widths: the pen's own as its label, and Format >
    /// Table's list of `name` as its menu.
    fn render_pen_list(
        &self,
        (id, name): (&'static str, &'static str),
        text: SharedString,
        width: f32,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (entries, depth) = entries_under(self, TopMenu::Format, name, state, cx);
        let document = self.target.focus.clone();
        self.list_button(id, text, width, cx)
            .tooltip(submenu_label(name, cx))
            .disabled(!state.in_table)
            .dropdown_menu(move |menu, window, cx| {
                fill(
                    menu.action_context(document.clone()),
                    &entries,
                    depth,
                    window,
                    cx,
                )
            })
            .into_any_element()
    }

    /// The border color: a borders grid over a bar of its color, which opens Word's palette.
    fn render_pen_color(&self, state: &ChromeState, cx: &mut Context<Self>) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let fg = palette.foreground.hsla();
        let color = state.view.border_pen.color.map(Rgb::from_bytes);
        let trigger = Button::new("pen-color")
            .ghost()
            .h(px(size::BUTTON))
            .w(px(Control::PenColor.width()))
            .tooltip(t(cx, MessageKey::EditorMenuBorderColor))
            .disabled(!state.in_table)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(Icon::Borders.element(14.0, fg))
                            .child(
                                div()
                                    .h(px(3.0))
                                    .w(px(14.0))
                                    .bg(text_color_hsla(color.map(Rgb::hex).as_deref())),
                            ),
                    )
                    .child(Icon::ChevronDown.element(12.0, fg)),
            );
        let shell = cx.entity().downgrade();
        let theme = state.theme_colors;
        let current = color.map(Rgb::hex);
        self.popover(
            "pen-color-palette",
            Popup::PenColor,
            trigger,
            cx,
            move |_, cx| {
                color_palette(
                    &shell,
                    (&theme, current.as_deref()),
                    EditorShell::pick_pen_color,
                    cx,
                )
            },
        )
        .into_any_element()
    }

    fn render_align(&self, state: &ChromeState, cx: &mut Context<Self>) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let fg = palette.foreground.hsla();
        let current = state.format.alignment;
        let alignments: Vec<Alignment> = ALIGNMENTS
            .into_iter()
            .filter(|alignment| {
                self.available(&Command::Editor(EditorCommand::Align(*alignment)), cx)
            })
            .collect();
        let trigger = Button::new("align")
            .ghost()
            .h(px(size::BUTTON))
            .w(px(Control::Align.width()))
            .tooltip(t(cx, MessageKey::EditorToolbarAlign))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        alignment_icon(current.unwrap_or(Alignment::Start)).element(size::ICON, fg),
                    )
                    .child(Icon::ChevronDown.element(12.0, fg)),
            );
        let shell = cx.entity().downgrade();
        self.popover("align-options", Popup::Align, trigger, cx, move |_, cx| {
            let palette = ChromeTheme::palette(cx);
            let fg = palette.foreground.hsla();
            div()
                .debug_selector(|| "align-options".to_owned())
                .flex()
                .flex_row()
                .gap(px(GAP))
                .children(alignments.iter().copied().map(|alignment| {
                    let shell = shell.clone();
                    let command = Command::Editor(EditorCommand::Align(alignment));
                    Button::new(alignment_label(alignment))
                        .ghost()
                        .h(px(size::BUTTON))
                        .w(px(size::BUTTON))
                        .selected(current == Some(alignment))
                        .tooltip_with_action(
                            label_for(&command, cx),
                            &RunCommand(command.clone()),
                            Some(CONTEXT),
                        )
                        .child(alignment_icon(alignment).element(size::ICON, fg))
                        .on_click(move |_, window, cx| {
                            let command = command.clone();
                            shell
                                .update(cx, |shell, cx| {
                                    shell.set_popup(None, cx);
                                    shell.run(command, window, cx);
                                })
                                .ok();
                        })
                }))
                .into_any_element()
        })
        .into_any_element()
    }

    fn render_list(
        &self,
        list: ListButton,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ListButton {
            id,
            icon,
            command,
            pressed,
            library,
        } = list;
        let palette = ChromeTheme::palette(cx);
        let main = self
            .command_button(id, Command::Editor(command), state, cx)
            .selected(pressed)
            .child(icon.element(size::ICON, palette.foreground.hsla()));
        let (entries, depth) = entries_under(self, TopMenu::Format, library, state, cx);
        if entries.is_empty() {
            return main.into_any_element();
        }
        let document = self.target.focus.clone();
        let arrow = self
            .arrow(
                SharedString::from(format!("{id}-library")),
                submenu_label(library, cx),
                cx,
            )
            .dropdown_menu(move |menu, window, cx| {
                fill(
                    menu.action_context(document.clone()),
                    &entries,
                    depth,
                    window,
                    cx,
                )
            });
        split(main, arrow)
    }

    /// A popover of the toolbar that the shell opens and closes.
    fn popover(
        &self,
        id: &'static str,
        popup: Popup,
        trigger: Button,
        cx: &mut Context<Self>,
        content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Popover {
        let shell = cx.entity().downgrade();
        Popover::new(id)
            .open(self.toolbar.popup == Some(popup))
            .on_open_change(move |open, _, cx| {
                let popup = open.then_some(popup);
                shell
                    .update(cx, |shell, cx| shell.set_popup(popup, cx))
                    .ok();
            })
            .trigger(trigger)
            .content(move |_, window, cx| content(window, cx))
    }

    fn render_group(
        &self,
        group: ToolbarGroup,
        window: &mut Window,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let controls = self.group_controls(group, cx);
        let width = group_width(&controls);
        let children: Vec<AnyElement> = controls
            .into_iter()
            .map(|control| self.render_control(control, state, window, cx))
            .collect();
        div()
            .id(group.name())
            .debug_selector(move || group.selector().to_owned())
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(GAP))
            .w(px(width))
            .children(children)
            .into_any_element()
    }

    /// The overflow button and the popover with the groups that do not fit. The popover draws the
    /// groups again at each frame, so that they show the selection's format and take clicks.
    fn render_overflow_button(&self, cx: &mut Context<Self>) -> Popover {
        let palette = ChromeTheme::palette(cx);
        let trigger = Button::new("overflow")
            .ghost()
            .p_0()
            .h(px(size::BUTTON))
            .w(px(size::BUTTON))
            .tooltip(t(cx, MessageKey::CommonMore))
            .child(Icon::MoreVertical.element(size::ICON, palette.foreground.hsla()));
        let opened = cx.entity().downgrade();
        let shell = cx.entity().downgrade();
        Popover::new("toolbar-overflow")
            .open(self.toolbar.overflow)
            .on_open_change(move |open, _, cx| {
                opened
                    .update(cx, |shell, cx| {
                        shell.toolbar.overflow = *open;
                        shell.toolbar.popup = None;
                        shell.bars.notify_toolbar(cx);
                        cx.notify();
                    })
                    .ok();
            })
            .trigger(trigger)
            .content(move |_, window, cx| {
                shell
                    .update(cx, |shell, cx| shell.render_overflow(window, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            })
    }

    /// The groups of the overflow, in the toolbar's order.
    fn render_overflow(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.state(cx);
        let rtl = is_rtl(cx);
        let border = ChromeTheme::palette(cx).border.hsla();
        let mut collapsed = self.collapsed_groups(window, cx);
        collapsed.sort_by_key(|group| ToolbarGroup::ALL.iter().position(|other| other == group));
        let panel = div()
            .debug_selector(|| "toolbar-overflow-panel".to_owned())
            .flex();
        let mut panel = if rtl {
            panel.flex_row_reverse()
        } else {
            panel.flex_row()
        }
        .items_center();
        for (index, group) in collapsed.into_iter().enumerate() {
            if index > 0 {
                panel = panel.child(separator(border));
            }
            panel = panel.child(self.render_group(group, window, &state, cx));
        }
        panel.into_any_element()
    }

    pub(super) fn render_toolbar(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = is_rtl(cx);
        let collapsed = self.collapsed_groups(window, cx);
        let shown: Vec<ToolbarGroup> = self
            .toolbar_groups(cx)
            .into_iter()
            .map(|(group, _)| group)
            .filter(|group| !collapsed.contains(group))
            .collect();
        let border = palette.border.hsla();
        let row = div()
            .id("toolbar")
            .debug_selector(|| "toolbar".to_owned())
            .flex();
        let mut row = if rtl {
            row.flex_row_reverse()
        } else {
            row.flex_row()
        }
        .flex_none()
        .items_center()
        .h(px(size::TOOLBAR))
        .mx(px(MARGIN))
        .mt(px(self.toolbar_top_margin(state)))
        .mb(px(SPACE_BELOW))
        .px(px(PADDING))
        .rounded(px(size::RADIUS * 2.0))
        .bg(palette.secondary.hsla())
        .overflow_hidden();
        let (right_end, groups): (Vec<ToolbarGroup>, Vec<ToolbarGroup>) = shown
            .into_iter()
            .partition(|group| *group == ToolbarGroup::RightEnd);
        for (index, group) in groups.iter().enumerate() {
            if index > 0 {
                row = row.child(separator(border));
            }
            row = row.child(self.render_group(*group, window, state, cx));
        }
        if !collapsed.is_empty() {
            row = row.child(separator(border)).child(
                div()
                    .debug_selector(|| "toolbar-overflow".to_owned())
                    .flex_none()
                    .child(self.render_overflow_button(cx)),
            );
        }
        if !right_end.is_empty() {
            row = row.child(div().flex_1());
        }
        for group in right_end {
            row = row
                .child(separator(border))
                .child(self.render_group(group, window, state, cx));
        }
        row
    }
}

/// The line between two groups.
fn separator(color: Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(SEPARATOR))
        .h(px(20.0))
        .flex()
        .justify_center()
        .child(div().w(px(1.0)).h_full().bg(color))
}

/// A split button: the main part and the arrow part side by side.
fn split(main: Button, arrow: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .child(main)
        .child(arrow)
        .into_any_element()
}

/// A letter as a toolbar face, such as the B of Bold.
fn letter(text: &'static str, color: Hsla) -> gpui::Div {
    div().text_size(px(15.0)).text_color(color).child(text)
}

/// The icon of an alignment.
fn alignment_icon(alignment: Alignment) -> Icon {
    match alignment {
        Alignment::Start => Icon::AlignLeft,
        Alignment::Center => Icon::AlignCenter,
        Alignment::End => Icon::AlignRight,
        Alignment::Both | Alignment::ThaiDistribute => Icon::AlignJustify,
    }
}

/// A style's name drawn in a look of its own, for the styles list.
fn style_preview(style: BuiltInStyle, cx: &App) -> Div {
    let (text_size, weight) = match style {
        BuiltInStyle::Title => (24.0, FontWeight::NORMAL),
        BuiltInStyle::Subtitle => (16.0, FontWeight::NORMAL),
        BuiltInStyle::Heading(1) => (20.0, FontWeight::NORMAL),
        BuiltInStyle::Heading(2) => (17.0, FontWeight::NORMAL),
        BuiltInStyle::Heading(3) => (15.0, FontWeight::SEMIBOLD),
        BuiltInStyle::Heading(4)
        | BuiltInStyle::Heading(5)
        | BuiltInStyle::Heading(6)
        | BuiltInStyle::Normal
        | BuiltInStyle::ListBullet => (14.0, FontWeight::NORMAL),
        _ => (14.0, FontWeight::NORMAL),
    };
    div()
        .debug_selector(|| "style-preview".to_owned())
        .text_size(px(text_size))
        .font_weight(weight)
        .child(style_label_for(style, cx))
}

/// The font box's text: the selection's family, and in brackets the family whose face draws it
/// when that is another family, such as "Arial [Arimo CF]", or "[missing]" when no face of this
/// computer's fonts draws it. The family alone shows only when its own face draws it, and
/// nothing shows when the selection has more than one family.
pub fn font_label(family: Option<&str>, drawing: Option<&str>) -> SharedString {
    match (family, drawing) {
        (None, _) => SharedString::default(),
        (Some(family), Some(drawing)) if drawing.eq_ignore_ascii_case(family) => {
            family.to_owned().into()
        }
        (Some(family), Some(drawing)) => format!("{family} [{drawing}]").into(),
        (Some(family), None) => format!("{family} [missing]").into(),
    }
}

/// The font list: the theme's fonts, the fonts used last, then every font, as Word lists them.
/// Each font shows in the face that draws it in the document, where `held`, the families of the
/// window's text system, holds that face; else in the list's own face. The window's text system
/// cannot draw a family that it does not hold, and on the web it holds only the faces that the
/// page gave the editor. On the right of a font that another family draws in its place, the
/// row names that family in parentheses, in the muted text of the controls, such as
/// "(Tinos CF)" for Times New Roman.
fn font_menu(
    mut menu: PopupMenu,
    fonts: &super::FontChoices,
    current: Option<&str>,
    held: &[String],
    cx: &App,
) -> PopupMenu {
    let is_current = |name: &SharedString| current == Some(name.as_ref());
    let row = |menu: PopupMenu, name: &SharedString, role: Option<SharedString>, checked: bool| {
        let action = Box::new(RunCommand(Command::Editor(EditorCommand::SetFontFamily(
            name.to_string(),
        ))));
        let face = fonts
            .faces
            .get(name)
            .and_then(|face| held_family(face, held));
        let stand_in = fonts.stand_ins.get(name).cloned();
        let name = name.clone();
        menu.menu_element_with_check(checked, action, move |_, cx| {
            font_row(&name, role.as_deref(), face.clone(), stand_in.as_ref(), cx)
        })
    };
    menu = menu
        .scrollable(true)
        .max_h(px(420.0))
        .label(t(cx, MessageKey::EditorToolbarThemeFonts));
    menu = row(
        menu,
        &fonts.headings,
        Some(t(cx, MessageKey::EditorToolbarHeadingsRole)),
        is_current(&fonts.headings),
    );
    menu = row(
        menu,
        &fonts.body,
        Some(t(cx, MessageKey::EditorToolbarBodyRole)),
        is_current(&fonts.body) && !is_current(&fonts.headings),
    );
    for (title, names) in [
        (t(cx, MessageKey::EditorToolbarRecentFonts), &fonts.recent),
        (t(cx, MessageKey::EditorToolbarAllFonts), &fonts.all),
    ] {
        if names.is_empty() {
            continue;
        }
        menu = menu.separator().label(title);
        for name in names {
            menu = row(menu, name, None, is_current(name));
        }
    }
    menu
}

/// One row of the font list: the font `name` in the face `face`, or in the list's own face
/// without one, then the theme's `role` of it, such as "(Body)", and on the right the family
/// `stand_in` that draws it in its place, in parentheses and the muted text of the controls.
fn font_row(
    name: &SharedString,
    role: Option<&str>,
    face: Option<SharedString>,
    stand_in: Option<&SharedString>,
    cx: &App,
) -> Div {
    let muted = ChromeTheme::palette(cx).muted_foreground.hsla();
    div()
        .flex()
        .flex_row()
        .flex_1()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_row()
                .gap_1()
                .child(
                    div()
                        .debug_selector(|| format!("font-name-{name}"))
                        .when_some(face, |item, face| item.font_family(face))
                        .child(name.clone()),
                )
                .when_some(role, |item, role| item.child(format!("({role})"))),
        )
        .when_some(stand_in, |item, stand_in| {
            item.child(
                div()
                    .debug_selector(|| format!("font-stand-in-{name}"))
                    .text_color(muted)
                    .child(stand_in_label(stand_in)),
            )
        })
}

/// The text that the font list shows on the right of a font that the family `stand_in` draws in
/// its place: the family in parentheses, such as "(Tinos CF)".
pub fn stand_in_label(stand_in: &str) -> SharedString {
    format!("({stand_in})").into()
}

/// The family `family` as `held`, the families of the window's text system, spells it, or none
/// where the text system does not hold it.
fn held_family(family: &str, held: &[String]) -> Option<SharedString> {
    held.iter()
        .find(|name| name.eq_ignore_ascii_case(family))
        .map(|name| SharedString::from(name.clone()))
}

/// What a color palette does with the color picked, as six hexadecimal digits, or `None` for
/// Automatic.
type PickColor = fn(&mut EditorShell, Option<String>, &mut Window, &mut Context<EditorShell>);

/// A color palette of Word, for the text color and the border pen's color: Automatic, the theme
/// colors with their tints and shades, and the standard colors, with `current` framed.
fn color_palette(
    shell: &WeakEntity<EditorShell>,
    (theme, current): (&ThemeColors, Option<&str>),
    pick_color: PickColor,
    cx: &mut App,
) -> AnyElement {
    let palette = ChromeTheme::palette(cx);
    let pick = |color: Option<String>| {
        let shell = shell.clone();
        move |window: &mut Window, cx: &mut App| {
            let color = color.clone();
            shell
                .update(cx, |shell, cx| pick_color(shell, color, window, cx))
                .ok();
        }
    };
    let automatic = {
        let pick = pick(None);
        div()
            .id("automatic")
            .flex()
            .items_center()
            .gap_2()
            .px_1()
            .cursor_pointer()
            .rounded(px(size::RADIUS_CONTROL))
            .hover(|style| style.bg(palette.accent.hsla()))
            .child(div().size(px(14.0)).bg(hsla(super::palette::AUTOMATIC)))
            .child(t(cx, MessageKey::EditorBorderAutomatic))
            .on_click(move |_, window, cx| pick(window, cx))
    };
    let column = |slot: ThemeColorSlot| {
        let base = theme.get(slot);
        let mut cells = vec![ThemeShade::Base];
        cells.extend(shades(base));
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children(cells.into_iter().map(|shade| {
                let rgb = shaded_rgb(base, shade);
                let hex = rgb.hex();
                swatch(
                    SharedString::from(format!("theme-{}-{shade:?}", slot.label())),
                    hsla(rgb),
                    shade_label(slot, shade).into(),
                    current == Some(hex.as_str()),
                    palette,
                    pick(Some(hex)),
                )
            }))
    };
    let standard = STANDARD_COLORS.into_iter().map(|(rgb, name)| {
        let hex = rgb.hex();
        swatch(
            SharedString::from(format!("standard-{name}")),
            hsla(rgb),
            name.into(),
            current == Some(hex.as_str()),
            palette,
            pick(Some(hex)),
        )
    });
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(automatic)
        .child(
            div()
                .text_size(px(12.0))
                .child(t(cx, MessageKey::EditorToolbarThemeColors)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.0))
                .children(ThemeColorSlot::ALL.into_iter().map(column)),
        )
        .child(
            div()
                .text_size(px(12.0))
                .child(t(cx, MessageKey::EditorToolbarStandardColors)),
        )
        .child(div().flex().flex_row().gap(px(4.0)).children(standard))
        .into_any_element()
}

/// The highlight palette: Word's 15 highlight colors and No Color.
fn highlight_palette(
    shell: &WeakEntity<EditorShell>,
    current: Option<HighlightColor>,
    _: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let palette = ChromeTheme::palette(cx);
    let pick = |color: Option<HighlightColor>| {
        let shell = shell.clone();
        move |window: &mut Window, cx: &mut App| {
            shell
                .update(cx, |shell, cx| shell.pick_highlight(color, window, cx))
                .ok();
        }
    };
    let rows = HIGHLIGHTS.chunks(5).map(|row| {
        div()
            .flex()
            .flex_row()
            .gap(px(4.0))
            .children(row.iter().map(|color| {
                swatch(
                    SharedString::from(format!("highlight-{}", highlight_label(*color))),
                    highlight_hsla(*color),
                    highlight_label(*color).into(),
                    current == Some(*color),
                    palette,
                    pick(Some(*color)),
                )
            }))
    });
    let none = {
        let pick = pick(None);
        div()
            .id("no-highlight")
            .px_1()
            .cursor_pointer()
            .rounded(px(size::RADIUS_CONTROL))
            .hover(|style| style.bg(palette.accent.hsla()))
            .child(t(cx, MessageKey::EditorToolbarNoColor))
            .on_click(move |_, window, cx| pick(window, cx))
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .children(rows)
        .child(none)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        Control, ToolbarGroup, fit, font_label, group_width, parse_size, row_width, size_text,
        stand_in_label,
    };

    /// The font list names a stand-in in parentheses.
    #[test]
    fn the_font_list_names_a_stand_in_in_parentheses() {
        assert_eq!(stand_in_label("Tinos CF").as_ref(), "(Tinos CF)");
        assert_eq!(
            stand_in_label("Liberation Sans").as_ref(),
            "(Liberation Sans)"
        );
    }

    /// The font box names the stand-in that draws a family, and the family alone only when its
    /// own face draws it.
    #[test]
    fn the_font_box_names_the_stand_in() {
        assert_eq!(
            font_label(Some("Arial"), Some("Arimo CF")).as_ref(),
            "Arial [Arimo CF]"
        );
        assert_eq!(
            font_label(Some("Calibri"), Some("Celeborn CF")).as_ref(),
            "Calibri [Celeborn CF]"
        );
        assert_eq!(font_label(Some("Arial"), Some("Arial")).as_ref(), "Arial");
        assert_eq!(font_label(Some("Arial"), Some("arial")).as_ref(), "Arial");
        assert_eq!(
            font_label(Some("Wingbats"), None).as_ref(),
            "Wingbats [missing]"
        );
        assert_eq!(font_label(None, Some("Arimo CF")).as_ref(), "");
    }

    fn all_groups() -> Vec<(ToolbarGroup, f32)> {
        ToolbarGroup::ALL
            .into_iter()
            .map(|group| {
                let controls: Vec<Control> = Control::ALL
                    .into_iter()
                    .filter(|control| control.group() == group)
                    .collect();
                (group, group_width(&controls))
            })
            .collect()
    }

    #[test]
    fn groups_move_by_rank_until_the_rest_fits() {
        let groups = all_groups();
        let natural = row_width(&groups, &[]);
        assert!(fit(&groups, natural).is_empty());
        let collapsed = fit(&groups, natural - 1.0);
        assert_eq!(collapsed.first(), Some(&ToolbarGroup::Clear));
        let tight = fit(&groups, 0.0);
        let stay = [
            ToolbarGroup::History,
            ToolbarGroup::Size,
            ToolbarGroup::Emphasis,
            ToolbarGroup::RightEnd,
        ];
        for group in stay {
            assert!(!tight.contains(&group), "{group:?} never moves");
        }
        assert_eq!(
            tight.len(),
            ToolbarGroup::ALL.len() - stay.len(),
            "every other group moves"
        );
    }

    #[test]
    fn sizes_are_points_in_half_point_steps() {
        assert_eq!(parse_size("11"), Some(22));
        assert_eq!(parse_size("10.5"), Some(21));
        assert_eq!(parse_size("10.3"), Some(21));
        assert_eq!(parse_size("1638"), Some(3276));
        assert_eq!(parse_size("0.5"), None);
        assert_eq!(parse_size("1639"), None);
        assert_eq!(size_text(Some(21)), "10.5");
        assert_eq!(size_text(Some(22)), "11");
        assert_eq!(size_text(None), "");
    }
}
