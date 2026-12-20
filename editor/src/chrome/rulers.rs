//! The rulers: the horizontal ruler with the section's left and right margins, the paragraph's
//! indents and its tab stops, and the vertical ruler with the top and bottom margins, both aligned
//! to the page at the current zoom.
//!
//! The rulers count in the view's unit ([`RulerMarks`]): a number at each inch with marks at each
//! 1/8 inch, a number at each centimeter with marks at each 0.25 cm, or a number at each 10 mm with
//! marks at each 2.5 mm, counted from the left or top margin.
//!
//! A drag moves a margin, an indent or a tab stop and snaps to the ruler's smallest mark; the
//! command goes to the view when the drag ends, so that a drag is one undo step. Dragging a tab
//! stop down off the ruler removes it. A click on the ruler opens a menu that adds a left, center
//! or right tab stop there.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, DismissEvent, DispatchPhase, Entity,
    Focusable as _, Hitbox, HitboxBehavior, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder,
    Pixels, Point, Styled as _, Subscription, Window, anchored, canvas, deferred, div, point, px,
    relative,
};
use gpui_component::menu::PopupMenu;

use super::command::{Command, Indents, Margins, RULER_TAB_KINDS, Twips, add_tab_label_for};
use super::command_table::RunCommand;
use super::measure::{MarkKind, RulerMarks};
use super::{ChromeState, EditorShell};
use crate::contract::{EditorCommand, MeasurementUnit, TabStop, TabStopKind};
use crate::i18n::{MessageKey, t};
use crate::theme::{ChromeTheme, Palette, size};

/// The narrowest text column that a margin drag leaves.
pub const MIN_COLUMN: Twips = Twips(360);
/// How far from a handle, in logical pixels, a press still takes it.
const REACH: f32 = 5.0;
/// How far below the ruler, in logical pixels, a dragged tab stop is removed.
const REMOVE_DISTANCE: f32 = 24.0;
/// How far the pointer moves, in logical pixels, before a press becomes a drag.
const DRAG_START: f32 = 3.0;
/// The length along the ruler, in logical pixels, of the box that centers a number on its place
/// and on the ruler's middle line, where the marks are; it holds three digits, as 210 of a
/// ruler in millimeters.
const NUMBER_BOX: f32 = 24.0;

/// The space between the end of the chrome's one line and the window's right edge, as that of
/// the toolbar.
const DIVIDER_END: f32 = 16.0;

/// The chrome's one line: along the bottom of the horizontal ruler, from the vertical ruler's
/// line to 16 pixels from the window's right edge, as Google Docs draws its one line under the
/// toolbar's row. The header, the menu bar and the toolbar have no line between them.
fn divider(color: Hsla) -> impl IntoElement {
    div()
        .debug_selector(|| "chrome-divider".to_owned())
        .absolute()
        .bottom_0()
        .left(px(size::RULER - 1.0))
        .right(px(DIVIDER_END))
        .h(px(1.0))
        .bg(color)
}

/// The page, its margins and the paragraph's indents and tab stops, as the rulers draw them.
#[derive(Clone, Debug, PartialEq)]
pub struct RulerGeometry {
    /// The page's left edge, in logical pixels from the document view's left edge.
    pub page_left: f32,
    /// The top edge of the page at the caret, in logical pixels from the document view's top edge.
    pub page_top: f32,
    /// Logical pixels per twip at the current zoom.
    pub scale: f32,
    /// The page's width.
    pub page_width: Twips,
    /// The page's height.
    pub page_height: Twips,
    /// The section's margins.
    pub margins: Margins,
    /// The paragraph's indents; `None` when the selected paragraphs differ, and the ruler shows
    /// no indent handles.
    pub indents: Option<Indents>,
    /// The paragraph's tab stops, by their place from the left margin.
    pub tab_stops: Vec<TabStop>,
    /// The unit that the rulers count in and that a drag snaps to.
    pub unit: MeasurementUnit,
}

/// A length of the contract's commands, which the chrome sends only when it changes.
fn changed(before: Twips, after: Twips) -> Option<i32> {
    (before != after).then_some(after.0)
}

/// The command that sets the margins that changed, or `None` when none did.
fn margins_command(before: Margins, after: Margins) -> Option<EditorCommand> {
    (before != after).then(|| EditorCommand::SetMargins {
        top_twips: changed(before.top, after.top),
        bottom_twips: changed(before.bottom, after.bottom),
        left_twips: changed(before.left, after.left),
        right_twips: changed(before.right, after.right),
    })
}

/// The command that sets the indents that changed, or `None` when none did.
fn indents_command(before: Indents, after: Indents) -> Option<EditorCommand> {
    (before != after).then(|| EditorCommand::SetIndents {
        left_twips: changed(before.left, after.left),
        right_twips: changed(before.right, after.right),
        first_line_twips: changed(before.first_line, after.first_line),
    })
}

impl RulerGeometry {
    /// The marks of the rulers.
    pub fn marks(&self) -> RulerMarks {
        RulerMarks::of(self.unit)
    }

    /// The width of the text column.
    pub fn column(&self) -> Twips {
        Twips(self.page_width.0 - self.margins.left.0 - self.margins.right.0)
    }

    /// The place, in twips from the page's left edge, of a point of the horizontal ruler.
    pub fn x_twips(&self, x: f32) -> Twips {
        Twips(((x - self.page_left) / self.scale).round() as i32)
    }

    /// The place, in twips from the page's top edge, of a point of the vertical ruler.
    pub fn y_twips(&self, y: f32) -> Twips {
        Twips(((y - self.page_top) / self.scale).round() as i32)
    }

    /// The point of the horizontal ruler at a place from the page's left edge.
    pub fn x_of(&self, twips: Twips) -> f32 {
        self.page_left + twips.0 as f32 * self.scale
    }

    /// The point of the vertical ruler at a place from the page's top edge.
    pub fn y_of(&self, twips: Twips) -> f32 {
        self.page_top + twips.0 as f32 * self.scale
    }
}

/// A handle of the rulers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// The left margin's border.
    LeftMargin,
    /// The right margin's border.
    RightMargin,
    /// The first line indent, the top triangle.
    FirstLine,
    /// The hanging indent, the bottom triangle: the left indent without the first line.
    Hanging,
    /// The left indent, the box under the triangles: the left indent with the first line.
    LeftIndent,
    /// The right indent.
    RightIndent,
    /// The tab stop at a place from the left margin.
    Tab(Twips),
    /// The top margin's border.
    TopMargin,
    /// The bottom margin's border.
    BottomMargin,
}

impl Handle {
    /// Human-readable tooltip shown when hovering over this handle.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Handle::LeftMargin => "Left margin",
            Handle::RightMargin => "Right margin",
            Handle::FirstLine => "First line indent",
            Handle::Hanging => "Hanging indent",
            Handle::LeftIndent => "Left indent",
            Handle::RightIndent => "Right indent",
            Handle::Tab(_) => "Tab stop",
            Handle::TopMargin => "Top margin",
            Handle::BottomMargin => "Bottom margin",
        }
    }

    /// Localized tooltip shown when hovering over this handle.
    #[must_use]
    pub fn localized_label(self, cx: &gpui::App) -> gpui::SharedString {
        let key = match self {
            Handle::LeftMargin => MessageKey::EditorRulerLeftMargin,
            Handle::RightMargin => MessageKey::EditorRulerRightMargin,
            Handle::FirstLine => MessageKey::EditorRulerFirstLineIndent,
            Handle::Hanging => MessageKey::EditorRulerHangingIndent,
            Handle::LeftIndent => MessageKey::EditorRulerLeftIndent,
            Handle::RightIndent => MessageKey::EditorRulerRightIndent,
            Handle::Tab(_) => MessageKey::EditorRulerTabStop,
            Handle::TopMargin => MessageKey::EditorRulerTopMargin,
            Handle::BottomMargin => MessageKey::EditorRulerBottomMargin,
        };
        t(cx, key)
    }

    /// Pointer cursor shown while hovering or dragging this handle.
    #[must_use]
    pub const fn cursor(self) -> CursorStyle {
        match self {
            Handle::TopMargin | Handle::BottomMargin => CursorStyle::ResizeUpDown,
            Handle::LeftMargin
            | Handle::RightMargin
            | Handle::FirstLine
            | Handle::Hanging
            | Handle::LeftIndent
            | Handle::RightIndent
            | Handle::Tab(_) => CursorStyle::ResizeLeftRight,
        }
    }
}

/// Which ruler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// The horizontal ruler.
    Horizontal,
    /// The vertical ruler.
    Vertical,
}

/// Snaps a place to the ruler's nearest mark, counted from an origin.
fn snap_from(marks: &RulerMarks, place: Twips, origin: Twips) -> Twips {
    Twips(marks.snap(Twips(place.0 - origin.0)).0 + origin.0)
}

/// Where a handle sits, in twips from the page's left edge (horizontal handles) or top edge
/// (vertical handles); `None` for an indent handle when the ruler shows no indents.
pub fn handle_place(geometry: &RulerGeometry, handle: Handle) -> Option<Twips> {
    let margins = geometry.margins;
    let right_edge = geometry.page_width.0 - margins.right.0;
    let place = match handle {
        Handle::LeftMargin => margins.left.0,
        Handle::RightMargin => right_edge,
        Handle::FirstLine => {
            let indents = geometry.indents?;
            margins.left.0 + indents.left.0 + indents.first_line.0
        }
        Handle::Hanging | Handle::LeftIndent => margins.left.0 + geometry.indents?.left.0,
        Handle::RightIndent => right_edge - geometry.indents?.right.0,
        Handle::Tab(position) => margins.left.0 + position.0,
        Handle::TopMargin => margins.top.0,
        Handle::BottomMargin => geometry.page_height.0 - margins.bottom.0,
    };
    Some(Twips(place))
}

/// The command that a drag of a handle to a place gives, snapped and kept inside the page, or
/// `None` when the drag changes nothing. `removed` is a tab stop dragged off the ruler.
pub fn drag_command(
    geometry: &RulerGeometry,
    handle: Handle,
    to: Twips,
    removed: bool,
) -> Option<EditorCommand> {
    let margins = geometry.margins;
    let page_width = geometry.page_width.0;
    let page_height = geometry.page_height.0;
    let marks = geometry.marks();
    let step = marks.step().0;
    match handle {
        Handle::LeftMargin => {
            let most = page_width - margins.right.0 - MIN_COLUMN.0;
            let left = marks.snap(to).0.clamp(0, most.max(0));
            let next = Margins {
                left: Twips(left),
                ..margins
            };
            margins_command(margins, next)
        }
        Handle::RightMargin => {
            let least = margins.left.0 + MIN_COLUMN.0;
            let edge = marks.snap(to).0.clamp(least.min(page_width), page_width);
            let next = Margins {
                right: Twips(page_width - edge),
                ..margins
            };
            margins_command(margins, next)
        }
        Handle::TopMargin => {
            let most = page_height - margins.bottom.0 - MIN_COLUMN.0;
            let top = marks.snap(to).0.clamp(0, most.max(0));
            let next = Margins {
                top: Twips(top),
                ..margins
            };
            margins_command(margins, next)
        }
        Handle::BottomMargin => {
            let least = margins.top.0 + MIN_COLUMN.0;
            let edge = marks.snap(to).0.clamp(least.min(page_height), page_height);
            let next = Margins {
                bottom: Twips(page_height - edge),
                ..margins
            };
            margins_command(margins, next)
        }
        Handle::FirstLine | Handle::Hanging | Handle::LeftIndent | Handle::RightIndent => {
            let indents = geometry.indents?;
            let place = snap_from(&marks, to, margins.left).0;
            let right_edge = page_width - margins.right.0 - indents.right.0;
            let line_start = margins.left.0 + indents.left.0 + indents.first_line.0;
            let left_start = margins.left.0 + indents.left.0;
            let mut next = indents;
            match handle {
                Handle::FirstLine => {
                    let start = place.clamp(0, (right_edge - step).max(0));
                    next.first_line = Twips(start - left_start);
                }
                Handle::Hanging => {
                    let start = place.clamp(0, (right_edge - step).max(0));
                    next.left = Twips(start - margins.left.0);
                    next.first_line = Twips(line_start - start);
                }
                Handle::LeftIndent => {
                    let shift_least = -left_start.min(line_start);
                    let shift_most = right_edge - step - left_start.max(line_start);
                    let shift =
                        (place - left_start).clamp(shift_least, shift_most.max(shift_least));
                    next.left = Twips(indents.left.0 + shift);
                }
                _ => {
                    let least = left_start.max(line_start) + step;
                    let edge = place.clamp(least.min(page_width), page_width);
                    next.right = Twips(page_width - margins.right.0 - edge);
                }
            }
            indents_command(indents, next)
        }
        Handle::Tab(from) => {
            if removed {
                return Some(EditorCommand::RemoveTabStop(from.0));
            }
            let position = Twips(snap_from(&marks, to, margins.left).0 - margins.left.0);
            let position = Twips(position.0.clamp(0, geometry.column().0.max(0)));
            (position != from).then_some(EditorCommand::MoveTabStop {
                from_twips: from.0,
                to_twips: position.0,
            })
        }
    }
}

/// The geometry with a command applied, for the drag's preview.
fn applied(geometry: &RulerGeometry, command: &EditorCommand) -> RulerGeometry {
    let mut next = geometry.clone();
    let set = |length: &mut Twips, value: &Option<i32>| {
        if let Some(value) = value {
            *length = Twips(*value);
        }
    };
    match command {
        EditorCommand::SetMargins {
            top_twips,
            bottom_twips,
            left_twips,
            right_twips,
        } => {
            set(&mut next.margins.top, top_twips);
            set(&mut next.margins.bottom, bottom_twips);
            set(&mut next.margins.left, left_twips);
            set(&mut next.margins.right, right_twips);
        }
        EditorCommand::SetIndents {
            left_twips,
            right_twips,
            first_line_twips,
        } => {
            if let Some(indents) = next.indents.as_mut() {
                set(&mut indents.left, left_twips);
                set(&mut indents.right, right_twips);
                set(&mut indents.first_line, first_line_twips);
            }
        }
        EditorCommand::MoveTabStop {
            from_twips,
            to_twips,
        } => {
            for stop in &mut next.tab_stops {
                if stop.position_twips == *from_twips {
                    stop.position_twips = *to_twips;
                }
            }
        }
        EditorCommand::RemoveTabStop(position) => {
            next.tab_stops
                .retain(|stop| stop.position_twips != *position);
        }
        _ => {}
    }
    next
}

/// The handle of the horizontal ruler under a point, in logical pixels from the ruler's top left:
/// the indent triangles and box first, then the tab stops, then the margins' borders.
pub fn hit_horizontal(geometry: &RulerGeometry, x: f32, y: f32) -> Option<Handle> {
    let near = |handle: Handle| {
        handle_place(geometry, handle)
            .is_some_and(|place| (geometry.x_of(place) - x).abs() <= REACH)
    };
    let ruler = size::RULER;
    let candidates: Vec<Handle> = if y < ruler * 0.4 {
        vec![Handle::FirstLine]
    } else if y >= ruler * 0.72 {
        vec![Handle::LeftIndent, Handle::RightIndent]
    } else {
        vec![Handle::Hanging, Handle::RightIndent]
    };
    if let Some(handle) = candidates.into_iter().find(|handle| near(*handle)) {
        return Some(handle);
    }
    if y >= ruler * 0.5
        && let Some(stop) = geometry
            .tab_stops
            .iter()
            .find(|stop| near(Handle::Tab(Twips(stop.position_twips))))
    {
        return Some(Handle::Tab(Twips(stop.position_twips)));
    }
    [Handle::LeftMargin, Handle::RightMargin]
        .into_iter()
        .find(|handle| near(*handle))
}

/// The handle of the vertical ruler under a point, in logical pixels from the ruler's top left.
pub fn hit_vertical(geometry: &RulerGeometry, y: f32) -> Option<Handle> {
    [Handle::TopMargin, Handle::BottomMargin]
        .into_iter()
        .find(|handle| {
            handle_place(geometry, *handle)
                .is_some_and(|place| (geometry.y_of(place) - y).abs() <= REACH)
        })
}

/// A press on a ruler: a drag of a handle, or a click that may open the tab menu.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Press {
    axis: Axis,
    handle: Option<Handle>,
    start: Point<Pixels>,
    at: Point<Pixels>,
    moved: bool,
    bounds: Bounds<Pixels>,
}

/// The tab menu open on the horizontal ruler.
struct TabMenu {
    at: Point<Pixels>,
    menu: Entity<PopupMenu>,
    _dismiss: Subscription,
}

/// The hovered handle of a ruler, for resize cursor and tooltip feedback.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HoveredHandle {
    axis: Axis,
    handle: Handle,
    at: Point<Pixels>,
}

/// The rulers' state: the press or drag in progress, the hovered handle, the open tab menu and
/// where the rulers are.
#[derive(Default)]
pub(super) struct RulerState {
    press: Option<Press>,
    hovered: Option<HoveredHandle>,
    tab_menu: Option<TabMenu>,
    horizontal: Rc<Cell<Option<Bounds<Pixels>>>>,
    vertical: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl EditorShell {
    /// The drag in progress, as the handle and the place it would go to; for tests and the guide.
    pub fn ruler_drag(&self, cx: &App) -> Option<(Handle, EditorCommand)> {
        let press = self.rulers.press?;
        let handle = press.handle?;
        if !press.moved {
            return None;
        }
        let geometry = self.state(cx).ruler;
        let (to, removed) = press_place(&geometry, &press);
        drag_command(&geometry, handle, to, removed).map(|command| (handle, command))
    }

    /// The geometry that the rulers draw: the view's, or the drag's preview.
    fn ruler_view(&self, geometry: &RulerGeometry, cx: &App) -> RulerGeometry {
        match self.ruler_drag(cx) {
            Some((_, command)) => applied(geometry, &command),
            None => geometry.clone(),
        }
    }

    fn ruler_mouse_down(
        &mut self,
        axis: Axis,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let geometry = self.state(cx).ruler;
        let local = position - bounds.origin;
        let handle = match axis {
            Axis::Horizontal => hit_horizontal(&geometry, f32::from(local.x), f32::from(local.y)),
            Axis::Vertical => hit_vertical(&geometry, f32::from(local.y)),
        };
        self.rulers.tab_menu = None;
        self.rulers.press = Some(Press {
            axis,
            handle,
            start: position,
            at: position,
            moved: false,
            bounds,
        });
        self.bars.notify_rulers(cx);
        cx.notify();
    }

    fn ruler_mouse_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(press) = self.rulers.press.as_mut() else {
            return;
        };
        press.at = position;
        let distance = (position.x - press.start.x)
            .abs()
            .max((position.y - press.start.y).abs());
        if f32::from(distance) >= DRAG_START {
            press.moved = true;
        }
        self.bars.notify_rulers(cx);
        cx.notify();
    }

    fn ruler_mouse_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(press) = self.rulers.press.take() else {
            return;
        };
        let geometry = self.state(cx).ruler;
        match press.handle {
            Some(handle) if press.moved => {
                let (to, removed) = press_place(&geometry, &press);
                if let Some(command) = drag_command(&geometry, handle, to, removed) {
                    self.run(Command::Editor(command), window, cx);
                }
            }
            None if !press.moved && press.axis == Axis::Horizontal => {
                self.open_tab_menu(&geometry, &press, window, cx);
            }
            _ => {}
        }
        self.bars.notify_rulers(cx);
        cx.notify();
    }

    fn open_tab_menu(
        &mut self,
        geometry: &RulerGeometry,
        press: &Press,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (place, _) = press_place(geometry, press);
        let left = geometry.margins.left;
        let position = Twips(snap_from(&geometry.marks(), place, left).0 - left.0);
        if position.0 < 0 || position > geometry.column() {
            return;
        }
        let add = Command::Editor(EditorCommand::AddTabStop(TabStopKind::Left, position.0));
        if !self.available(&add, cx) {
            return;
        }
        let document = self.target.focus.clone();
        let menu = PopupMenu::build(window, cx, move |mut menu, _, cx| {
            for kind in RULER_TAB_KINDS {
                menu = menu.menu(
                    add_tab_label_for(kind, cx),
                    Box::new(RunCommand(Command::Editor(EditorCommand::AddTabStop(
                        kind, position.0,
                    )))),
                );
            }
            menu.action_context(document.clone())
        });
        let dismiss = cx.subscribe_in(
            &menu,
            window,
            |shell: &mut EditorShell, _, _: &DismissEvent, window, cx| {
                shell.rulers.tab_menu = None;
                shell.focus_document(window, cx);
                shell.bars.notify_rulers(cx);
                cx.notify();
            },
        );
        menu.read(cx).focus_handle(cx).focus(window, cx);
        let at = point(press.start.x, press.bounds.bottom());
        self.rulers.tab_menu = Some(TabMenu {
            at,
            menu,
            _dismiss: dismiss,
        });
    }

    /// Whether the tab menu of the horizontal ruler is open.
    pub fn tab_menu_open(&self) -> bool {
        self.rulers.tab_menu.is_some()
    }

    /// The ruler handle currently under the pointer, if any.
    #[must_use]
    pub fn hovered_ruler_handle(&self) -> Option<Handle> {
        self.rulers.hovered.map(|hovered| hovered.handle)
    }

    fn ruler_hover(
        &mut self,
        axis: Axis,
        handle: Option<Handle>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let next = handle.map(|handle| HoveredHandle { axis, handle, at });
        let changed = match (self.rulers.hovered, next) {
            (Some(current), Some(next)) => {
                current.axis != next.axis || current.handle != next.handle
            }
            (Some(current), None) => current.axis == axis,
            (None, Some(_)) => true,
            (None, None) => false,
        };
        if changed {
            self.rulers.hovered = match next {
                Some(hovered) => Some(hovered),
                None if self.rulers.hovered.is_some_and(|cur| cur.axis == axis) => None,
                None => self.rulers.hovered,
            };
            self.bars.notify_rulers(cx);
            cx.notify();
        }
    }

    /// The canvas of one ruler: it draws the ruler and takes the presses and drags on it.
    fn ruler_canvas(
        &self,
        axis: Axis,
        geometry: RulerGeometry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = *ChromeTheme::palette(cx);
        let shell = cx.entity().downgrade();
        let drag_handle = self.rulers.press.and_then(|press| press.handle);
        let dragging = self.rulers.press.is_some();
        let slot = match axis {
            Axis::Horizontal => self.rulers.horizontal.clone(),
            Axis::Vertical => self.rulers.vertical.clone(),
        };
        canvas(
            move |bounds, window, _| {
                slot.set(Some(bounds));
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |bounds, hitbox: Hitbox, window, _| {
                match axis {
                    Axis::Horizontal => paint_horizontal(&geometry, bounds, &palette, window),
                    Axis::Vertical => paint_vertical(&geometry, bounds, &palette, window),
                }
                if let Some(handle) = drag_handle {
                    window.set_window_cursor_style(handle.cursor());
                } else if hitbox.is_hovered(window) {
                    let local = window.mouse_position() - bounds.origin;
                    let hovered = match axis {
                        Axis::Horizontal => {
                            hit_horizontal(&geometry, f32::from(local.x), f32::from(local.y))
                        }
                        Axis::Vertical => hit_vertical(&geometry, f32::from(local.y)),
                    };
                    if let Some(handle) = hovered {
                        window.set_cursor_style(handle.cursor(), &hitbox);
                    }
                }
                let down = shell.clone();
                let down_hitbox = hitbox.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !down_hitbox.is_hovered(window)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    down.update(cx, |shell, cx| {
                        shell.ruler_mouse_down(axis, bounds, event.position, cx);
                    })
                    .ok();
                });
                if dragging {
                    let moved = shell.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            moved
                                .update(cx, |shell, cx| shell.ruler_mouse_move(event.position, cx))
                                .ok();
                        }
                    });
                    let up = shell.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            up.update(cx, |shell, cx| shell.ruler_mouse_up(window, cx))
                                .ok();
                        }
                    });
                } else {
                    let hover_shell = shell.clone();
                    let hover_geometry = geometry.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        let hovered = if hitbox.is_hovered(window) {
                            let local = event.position - bounds.origin;
                            match axis {
                                Axis::Horizontal => hit_horizontal(
                                    &hover_geometry,
                                    f32::from(local.x),
                                    f32::from(local.y),
                                ),
                                Axis::Vertical => hit_vertical(&hover_geometry, f32::from(local.y)),
                            }
                        } else {
                            None
                        };
                        let at = match axis {
                            Axis::Horizontal => point(event.position.x, bounds.bottom() + px(4.0)),
                            Axis::Vertical => point(bounds.right() + px(4.0), event.position.y),
                        };
                        hover_shell
                            .update(cx, |shell, cx| shell.ruler_hover(axis, hovered, at, cx))
                            .ok();
                    });
                }
            },
        )
        .size_full()
    }

    fn render_ruler_tooltip(&self, axis: Axis, cx: &App) -> Option<AnyElement> {
        if self.rulers.press.is_some() || self.rulers.tab_menu.is_some() {
            return None;
        }
        let hovered = self.rulers.hovered.filter(|hovered| hovered.axis == axis)?;
        let palette = ChromeTheme::palette(cx);
        Some(
            deferred(
                anchored()
                    .position(hovered.at)
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        div()
                            .debug_selector(|| "ruler-tooltip".to_owned())
                            .px_2()
                            .py_1()
                            .rounded(px(size::RADIUS))
                            .bg(palette.popover.hsla())
                            .border_1()
                            .border_color(palette.border.hsla())
                            .shadow_sm()
                            .text_size(px(size::TEXT_SMALL))
                            .text_color(palette.foreground.hsla())
                            .whitespace_nowrap()
                            .child(hovered.handle.localized_label(cx)),
                    ),
            )
            .into_any_element(),
        )
    }

    pub(super) fn render_horizontal_ruler(
        &mut self,
        state: &ChromeState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let geometry = self.ruler_view(&state.ruler, cx);
        let numbers = ruler_numbers(&geometry, Axis::Horizontal, palette.muted_foreground.hsla());
        let menu = self.rulers.tab_menu.as_ref().map(|tab_menu| {
            deferred(
                anchored()
                    .position(tab_menu.at)
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        div()
                            .debug_selector(|| "tab-menu".to_owned())
                            .occlude()
                            .child(tab_menu.menu.clone()),
                    ),
            )
        });
        div()
            .relative()
            .flex()
            .flex_row()
            .flex_none()
            .h(px(size::RULER))
            .bg(palette.background.hsla())
            .child(div().w(px(size::RULER)).flex_none())
            .child(
                div()
                    .id("horizontal-ruler")
                    .debug_selector(|| "ruler-horizontal".to_owned())
                    .relative()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .child(self.ruler_canvas(Axis::Horizontal, geometry, cx))
                    .children(numbers)
                    .children(menu)
                    .children(self.render_ruler_tooltip(Axis::Horizontal, cx)),
            )
            .child(divider(palette.border.hsla()))
    }

    pub(super) fn render_vertical_ruler(
        &mut self,
        state: &ChromeState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let geometry = self.ruler_view(&state.ruler, cx);
        let numbers = ruler_numbers(&geometry, Axis::Vertical, palette.muted_foreground.hsla());
        div()
            .id("vertical-ruler")
            .debug_selector(|| "ruler-vertical".to_owned())
            .relative()
            .flex_none()
            .w(px(size::RULER))
            .h_full()
            .overflow_hidden()
            .bg(palette.background.hsla())
            .border_r_1()
            .border_color(palette.border.hsla())
            .child(self.ruler_canvas(Axis::Vertical, geometry, cx))
            .children(numbers)
            .children(self.render_ruler_tooltip(Axis::Vertical, cx))
    }

    /// The dotted guide line across the page while a handle is dragged.
    pub(super) fn render_ruler_guide(&self, state: &ChromeState, cx: &App) -> Option<AnyElement> {
        let (handle, command) = self.ruler_drag(cx)?;
        let preview = applied(&state.ruler, &command);
        let place = handle_place(
            &preview,
            match handle {
                Handle::Tab(_) => match command {
                    EditorCommand::MoveTabStop { to_twips, .. } => Handle::Tab(Twips(to_twips)),
                    _ => return None,
                },
                other => other,
            },
        )?;
        let palette = *ChromeTheme::palette(cx);
        let color = palette.foreground.hsla().opacity(0.6);
        let vertical_line = !matches!(handle, Handle::TopMargin | Handle::BottomMargin);
        let offset = if vertical_line {
            preview.x_of(place)
        } else {
            preview.y_of(place)
        };
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let (from, to) = if vertical_line {
                        let x = bounds.origin.x + px(offset);
                        (point(x, bounds.origin.y), point(x, bounds.bottom()))
                    } else {
                        let y = bounds.origin.y + px(offset);
                        (point(bounds.origin.x, y), point(bounds.right(), y))
                    };
                    let mut line = PathBuilder::stroke(px(1.0)).dash_array(&[px(3.0), px(3.0)]);
                    line.move_to(from);
                    line.line_to(to);
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }
}

/// The place that a press points at, and whether a tab stop is dragged off the ruler.
fn press_place(geometry: &RulerGeometry, press: &Press) -> (Twips, bool) {
    let local = press.at - press.bounds.origin;
    match press.axis {
        Axis::Horizontal => {
            let below = f32::from(press.at.y - press.bounds.bottom());
            (
                geometry.x_twips(f32::from(local.x)),
                below > REMOVE_DISTANCE,
            )
        }
        Axis::Vertical => (geometry.y_twips(f32::from(local.y)), false),
    }
}

/// The origin and the length of a ruler: the left margin and the page's width, or the top
/// margin and the page's height.
fn extent(geometry: &RulerGeometry, axis: Axis) -> (Twips, Twips) {
    match axis {
        Axis::Horizontal => (geometry.margins.left, geometry.page_width),
        Axis::Vertical => (geometry.margins.top, geometry.page_height),
    }
}

/// The ruler's numbers in its unit, counted from the left or top margin, each centered on its
/// place along the ruler and on the ruler's middle line across it, where the marks are.
fn ruler_numbers(geometry: &RulerGeometry, axis: Axis, color: Hsla) -> Vec<AnyElement> {
    let marks = geometry.marks();
    let (origin, length) = extent(geometry, axis);
    marks
        .steps(origin, length)
        .filter(|n| *n != 0 && marks.kind(*n) == MarkKind::Number)
        .map(|n| {
            let place = Twips(origin.0 + marks.mark(n).0);
            let label = marks.number(n).to_string();
            let number = div()
                .absolute()
                .flex()
                .items_center()
                .justify_center()
                .line_height(relative(1.0))
                .text_size(px(size::TEXT_SMALL))
                .text_color(color)
                .child(label);
            let number = match axis {
                Axis::Horizontal => number
                    .top_0()
                    .h_full()
                    .w(px(NUMBER_BOX))
                    .left(px(geometry.x_of(place) - NUMBER_BOX / 2.0)),
                Axis::Vertical => number
                    .left_0()
                    .w_full()
                    .h(px(NUMBER_BOX))
                    .top(px(geometry.y_of(place) - NUMBER_BOX / 2.0)),
            };
            number.into_any_element()
        })
        .collect()
}

fn fill_rect(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla) {
    window.paint_quad(gpui::fill(bounds, color));
}

fn polygon(window: &mut Window, points: &[Point<Pixels>], color: Hsla) {
    let mut path = PathBuilder::fill();
    path.add_polygon(points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// The length across the ruler of a mark: 6 pixels at the middle between two numbers, 3 at the
/// others, and none where a number stands.
fn mark_length(kind: MarkKind) -> Option<f32> {
    match kind {
        MarkKind::Number => None,
        MarkKind::Half => Some(6.0),
        MarkKind::Minor => Some(3.0),
    }
}

/// Draws the horizontal ruler on the chrome's background, with no band behind the page or its
/// text column, as Google Docs draws it: the marks of its unit, the indent handles and the tab
/// stops.
fn paint_horizontal(
    geometry: &RulerGeometry,
    bounds: Bounds<Pixels>,
    palette: &Palette,
    window: &mut Window,
) {
    let height = f32::from(bounds.size.height);
    let x = |twips: Twips| bounds.origin.x + px(geometry.x_of(twips));
    let tick = palette.muted_foreground.hsla();
    let marks = geometry.marks();
    let (origin, length) = extent(geometry, Axis::Horizontal);
    for n in marks.steps(origin, length) {
        let Some(tall) = mark_length(marks.kind(n)) else {
            continue;
        };
        let at = x(Twips(origin.0 + marks.mark(n).0));
        let middle = bounds.origin.y + px(height / 2.0);
        fill_rect(
            window,
            Bounds::new(
                point(at, middle - px(tall / 2.0)),
                gpui::size(px(1.0), px(tall)),
            ),
            tick,
        );
    }
    let marker = palette.primary.hsla();
    if let Some(indents) = geometry.indents {
        let half = px(5.0);
        let first_line = x(Twips(
            geometry.margins.left.0 + indents.left.0 + indents.first_line.0,
        ));
        let left = x(Twips(geometry.margins.left.0 + indents.left.0));
        let right = x(Twips(
            geometry.page_width.0 - geometry.margins.right.0 - indents.right.0,
        ));
        let y0 = bounds.origin.y;
        polygon(
            window,
            &[
                point(first_line - half, y0),
                point(first_line + half, y0),
                point(first_line, y0 + px(height * 0.4)),
            ],
            marker,
        );
        let mid = y0 + px(height * 0.45);
        let low = y0 + px(height * 0.72);
        polygon(
            window,
            &[
                point(left, mid),
                point(left + half, low),
                point(left - half, low),
            ],
            marker,
        );
        fill_rect(
            window,
            Bounds::new(
                point(left - half, low + px(1.0)),
                gpui::size(half * 2.0, px(height * 0.24)),
            ),
            marker,
        );
        polygon(
            window,
            &[
                point(right, mid),
                point(right + half, low),
                point(right - half, low),
            ],
            marker,
        );
    }
    for stop in &geometry.tab_stops {
        let at = x(Twips(geometry.margins.left.0 + stop.position_twips));
        let base = bounds.origin.y + px(height - 4.0);
        let stem = Bounds::new(point(at, base - px(6.0)), gpui::size(px(1.5), px(6.0)));
        fill_rect(window, stem, tick);
        let foot = match stop.kind {
            TabStopKind::Left => Bounds::new(point(at, base), gpui::size(px(6.0), px(1.5))),
            TabStopKind::Center | TabStopKind::Decimal => {
                Bounds::new(point(at - px(3.0), base), gpui::size(px(7.5), px(1.5)))
            }
            TabStopKind::Right => {
                Bounds::new(point(at - px(4.5), base), gpui::size(px(6.0), px(1.5)))
            }
            // A bar tab stop draws its stem alone, and a stop that clears draws nothing.
            _ => continue,
        };
        fill_rect(window, foot, tick);
        if stop.kind == TabStopKind::Decimal {
            let dot = Bounds::new(
                point(at + px(3.0), base - px(4.0)),
                gpui::size(px(1.5), px(1.5)),
            );
            fill_rect(window, dot, tick);
        }
    }
}

/// Draws the vertical ruler on the chrome's background, with no band behind the page or its text
/// column, as Google Docs draws it: the marks of its unit.
fn paint_vertical(
    geometry: &RulerGeometry,
    bounds: Bounds<Pixels>,
    palette: &Palette,
    window: &mut Window,
) {
    let width = f32::from(bounds.size.width);
    let y = |twips: Twips| bounds.origin.y + px(geometry.y_of(twips));
    let tick = palette.muted_foreground.hsla();
    let marks = geometry.marks();
    let (origin, length) = extent(geometry, Axis::Vertical);
    for n in marks.steps(origin, length) {
        let Some(tall) = mark_length(marks.kind(n)) else {
            continue;
        };
        let at = y(Twips(origin.0 + marks.mark(n).0));
        let middle = bounds.origin.x + px(width / 2.0);
        fill_rect(
            window,
            Bounds::new(
                point(middle - px(tall / 2.0), at),
                gpui::size(px(tall), px(1.0)),
            ),
            tick,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EditorCommand, Handle, Indents, Margins, MeasurementUnit, RulerGeometry, TabStop,
        TabStopKind, Twips, drag_command, hit_horizontal, hit_vertical,
    };

    fn letter() -> RulerGeometry {
        RulerGeometry {
            page_left: 100.0,
            page_top: 20.0,
            scale: 96.0 / 1440.0,
            page_width: Twips(12240),
            page_height: Twips(15840),
            margins: Margins {
                left: Twips(1440),
                right: Twips(1440),
                top: Twips(1440),
                bottom: Twips(1440),
            },
            indents: Some(Indents::default()),
            tab_stops: vec![TabStop::new(2880, TabStopKind::Left)],
            unit: MeasurementUnit::Inches,
        }
    }

    /// An A4 page with margins of 2.5 cm, as Word writes them, in the unit `unit`.
    fn a4(unit: MeasurementUnit) -> RulerGeometry {
        RulerGeometry {
            page_width: Twips(11906),
            page_height: Twips(16838),
            margins: Margins {
                left: Twips(1417),
                right: Twips(1417),
                top: Twips(1417),
                bottom: Twips(1417),
            },
            unit,
            ..letter()
        }
    }

    #[test]
    fn a_drag_snaps_to_a_quarter_centimeter_in_centimeters() {
        let geometry = a4(MeasurementUnit::Centimeters);
        // 3.1 cm from the page's edge snaps to 3 cm.
        assert_eq!(
            drag_command(&geometry, Handle::LeftMargin, Twips(1758), false),
            Some(EditorCommand::SetMargins {
                top_twips: None,
                bottom_twips: None,
                left_twips: Some(1701),
                right_twips: None,
            })
        );
        // A tab stop snaps to the marks counted from the left margin: 2.5 cm and 0.4 cm from it
        // goes to 2.5 cm and 0.5 cm (1417 + 283 twips).
        assert_eq!(
            drag_command(
                &geometry,
                Handle::Tab(Twips(2880)),
                Twips(1417 + 227),
                false
            ),
            Some(EditorCommand::MoveTabStop {
                from_twips: 2880,
                to_twips: 283,
            })
        );
    }

    #[test]
    fn a_drag_snaps_to_two_and_a_half_millimeters_in_millimeters() {
        let geometry = a4(MeasurementUnit::Millimeters);
        // 4 mm under the top margin snaps to 5 mm under it.
        let command = drag_command(&geometry, Handle::TopMargin, Twips(1417 + 227), false);
        assert_eq!(
            command,
            Some(EditorCommand::SetMargins {
                top_twips: Some(1701),
                bottom_twips: None,
                left_twips: None,
                right_twips: None,
            })
        );
    }

    #[test]
    fn a_margin_drag_snaps_to_an_eighth_inch_and_sends_that_margin_only() {
        let geometry = letter();
        assert_eq!(
            drag_command(&geometry, Handle::LeftMargin, Twips(1700), false),
            Some(EditorCommand::SetMargins {
                top_twips: None,
                bottom_twips: None,
                left_twips: Some(1620),
                right_twips: None,
            })
        );
    }

    #[test]
    fn the_hanging_triangle_keeps_the_first_line_in_place() {
        let geometry = letter();
        let command = drag_command(&geometry, Handle::Hanging, Twips(1440 + 360), false);
        assert_eq!(
            command,
            Some(EditorCommand::SetIndents {
                left_twips: Some(360),
                right_twips: None,
                first_line_twips: Some(-360),
            })
        );
    }

    #[test]
    fn the_left_box_moves_both_lines() {
        let mut geometry = letter();
        geometry.indents = Some(Indents {
            left: Twips(360),
            right: Twips(0),
            first_line: Twips(-360),
        });
        let command = drag_command(&geometry, Handle::LeftIndent, Twips(1440 + 720), false);
        assert_eq!(
            command,
            Some(EditorCommand::SetIndents {
                left_twips: Some(720),
                right_twips: None,
                first_line_twips: None,
            })
        );
    }

    #[test]
    fn a_tab_stop_moves_or_goes_when_dragged_off() {
        let geometry = letter();
        assert_eq!(
            drag_command(
                &geometry,
                Handle::Tab(Twips(2880)),
                Twips(1440 + 3250),
                false
            ),
            Some(EditorCommand::MoveTabStop {
                from_twips: 2880,
                to_twips: 3240,
            })
        );
        assert_eq!(
            drag_command(&geometry, Handle::Tab(Twips(2880)), Twips(0), true),
            Some(EditorCommand::RemoveTabStop(2880))
        );
    }

    #[test]
    fn a_drag_that_changes_nothing_gives_no_command() {
        let geometry = letter();
        assert_eq!(
            drag_command(&geometry, Handle::LeftMargin, Twips(1450), false),
            None
        );
    }

    #[test]
    fn a_margin_drag_keeps_a_text_column() {
        let geometry = letter();
        let command = drag_command(&geometry, Handle::LeftMargin, Twips(12000), false);
        let Some(EditorCommand::SetMargins {
            left_twips: Some(left),
            ..
        }) = command
        else {
            panic!("expected the left margin, got {command:?}");
        };
        assert_eq!(12240 - left - 1440, 360);
    }

    #[test]
    fn presses_find_the_handles() {
        let geometry = letter();
        let margin_x = geometry.x_of(Twips(1440));
        assert_eq!(
            hit_horizontal(&geometry, margin_x, 2.0),
            Some(Handle::FirstLine)
        );
        assert_eq!(
            hit_horizontal(&geometry, margin_x, 14.0),
            Some(Handle::Hanging)
        );
        assert_eq!(
            hit_horizontal(&geometry, margin_x, 22.0),
            Some(Handle::LeftIndent)
        );
        let tab_x = geometry.x_of(Twips(1440 + 2880));
        assert_eq!(
            hit_horizontal(&geometry, tab_x, 20.0),
            Some(Handle::Tab(Twips(2880)))
        );
        let top_y = geometry.y_of(Twips(1440));
        assert_eq!(hit_vertical(&geometry, top_y), Some(Handle::TopMargin));
        assert_eq!(hit_vertical(&geometry, top_y + 40.0), None);
    }
}
