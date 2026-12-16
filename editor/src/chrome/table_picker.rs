//! The Google Docs-style Insert > Table grid picker flyout: a `10 × 8` interactive cell grid
//! showing the live `"C × R"` size readout (columns wide × rows tall, e.g. `"3 × 2"` = 3 columns
//! wide, 2 rows tall).
//!
//! It is rendered in two places with the exact same widget and state:
//! 1. As the flyout submenu right beside `Insert > Table ►` inside the `Insert` menu.
//! 2. As a non-modal anchored flyout when opened via Menu Search or `EditorCommand::OpenInsertTable`
//!    (`UiDialog::InsertTable`), with outside-click and Escape dismissal and no dimmed modal
//!    backdrop.
//!
//! Hovering or pressing arrow keys adjusts `(cols, rows)`; clicking a cell or pressing Enter
//! inserts `EditorCommand::InsertTable { rows, cols }`, closes the menu/flyout, and returns focus
//! to the document with the caret in cell `(0, 0)`.

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, actions, div,
    px,
};
use gpui_base::actions::{Cancel, Confirm};
use gpui_component::menu::PopupMenu;

use super::link_popover::below_box;
use super::{ChromeState, EditorShell, surface};
use crate::contract::EditorCommand;
use crate::theme::{ChromeTheme, size};

/// Key context active while the Insert > Table grid picker has focus.
pub const CONTEXT: &str = "EditorTablePicker";

/// Number of columns shown horizontally in the interactive grid picker.
pub const GRID_COLS: usize = 10;

/// Number of rows shown vertically in the interactive grid picker.
pub const GRID_ROWS: usize = 8;

/// Width and height in pixels of each cell square in the picker grid.
const CELL_PX: f32 = 18.0;

/// Gap in pixels between adjacent cells in the picker grid.
const CELL_GAP_PX: f32 = 3.0;

actions!(editor_table_picker, [GridUp, GridDown, GridLeft, GridRight]);

enum PickerMode {
    /// Standalone non-modal flyout (`UiDialog::InsertTable`), anchored below the `Insert` menu.
    Flyout,
    /// Submenu flyout right beside `Insert > Table ►` inside the `Insert` `PopupMenu`.
    Submenu { parent_menu: WeakEntity<PopupMenu> },
}

impl PickerMode {
    const fn is_submenu(&self) -> bool {
        matches!(self, Self::Submenu { .. })
    }
}

/// Interactive `10 × 8` `"C × R"` table size grid picker.
pub(super) struct TablePicker {
    shell: WeakEntity<EditorShell>,
    focus: FocusHandle,
    cols: usize,
    rows: usize,
    mode: PickerMode,
    _submenu_focus: Option<Subscription>,
}

impl TablePicker {
    pub(super) fn new(shell: WeakEntity<EditorShell>, cx: &mut Context<Self>) -> Self {
        Self {
            shell,
            focus: cx.focus_handle(),
            cols: 1,
            rows: 1,
            mode: PickerMode::Flyout,
            _submenu_focus: None,
        }
    }

    /// Current `(cols, rows)` highlighted in the picker, matching `"C × R"`.
    pub(super) const fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// Formatted `"C × R"` readout shown below the grid (e.g. `"3 × 2"`).
    pub(super) fn label(&self) -> String {
        format!("{} × {}", self.cols, self.rows)
    }

    /// Resets the grid selection to `1 × 1`.
    pub(super) fn reset(&mut self, cx: &mut Context<Self>) {
        self.cols = 1;
        self.rows = 1;
        cx.notify();
    }

    /// Prepares the picker as the standalone non-modal flyout (`UiDialog::InsertTable`) and focuses
    /// it for keyboard navigation.
    pub(super) fn attach_flyout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cols = 1;
        self.rows = 1;
        self.mode = PickerMode::Flyout;
        self._submenu_focus = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Prepares the picker as the `Insert > Table ►` submenu flyout and forwards focus synchronously
    /// whenever keyboard navigation or a click activates the submenu.
    pub(super) fn attach_submenu(
        &mut self,
        parent_menu: WeakEntity<PopupMenu>,
        submenu: &Entity<PopupMenu>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cols = 1;
        self.rows = 1;
        self.mode = PickerMode::Submenu { parent_menu };
        self._submenu_focus =
            Some(
                cx.observe_in(submenu, window, |picker, submenu, window, cx| {
                    if submenu.read(cx).focus_handle(cx).is_focused(window) {
                        picker.focus.focus(window, cx);
                    }
                }),
            );
        cx.notify();
    }

    fn set_size(&mut self, cols: usize, rows: usize, cx: &mut Context<Self>) {
        let cols = cols.clamp(1, GRID_COLS);
        let rows = rows.clamp(1, GRID_ROWS);
        if (self.cols, self.rows) != (cols, rows) {
            self.cols = cols;
            self.rows = rows;
            cx.notify();
        }
    }

    fn hover_cell(
        &mut self,
        cols: usize,
        rows: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_size(cols, rows, cx);
        if !self.focus.is_focused(window) {
            self.focus.focus(window, cx);
        }
    }

    fn step(
        &mut self,
        delta_cols: isize,
        delta_rows: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if delta_cols < 0
            && self.cols == 1
            && let PickerMode::Submenu { parent_menu } = &self.mode
        {
            if let Some(parent) = parent_menu.upgrade() {
                parent.update(cx, |menu, cx| {
                    menu.focus_handle(cx).focus(window, cx);
                    cx.notify();
                });
            }
            return;
        }
        let next_cols = self
            .cols
            .saturating_add_signed(delta_cols)
            .clamp(1, GRID_COLS);
        let next_rows = self
            .rows
            .saturating_add_signed(delta_rows)
            .clamp(1, GRID_ROWS);
        self.set_size(next_cols, next_rows, cx);
    }

    fn pick_cell(&mut self, cols: usize, rows: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.set_size(cols, rows, cx);
        let from_submenu = self.mode.is_submenu();
        let (cols, rows) = (self.cols, self.rows);
        let _ = self.shell.update(cx, |shell, cx| {
            shell.pick_table(rows, cols, from_submenu, window, cx);
        });
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_cell(self.cols, self.rows, window, cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from_submenu = self.mode.is_submenu();
        let _ = self.shell.update(cx, |shell, cx| {
            shell.cancel_table_picker(from_submenu, window, cx);
        });
    }
}

impl Render for TablePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ChromeTheme::palette(cx);
        let (sel_cols, sel_rows) = self.size();
        let active_bg = palette.primary.hsla().opacity(0.18);
        let active_border = palette.primary.hsla();
        let idle_bg = palette.background.hsla();
        let idle_border = palette.border.hsla();

        let mut grid = div()
            .id("insert-table-grid")
            .debug_selector(|| "insert-table-grid".to_owned())
            .flex()
            .flex_col()
            .gap(px(CELL_GAP_PX));

        for r in 1..=GRID_ROWS {
            let mut row_el = div().flex().flex_row().gap(px(CELL_GAP_PX));
            for c in 1..=GRID_COLS {
                let active = c <= sel_cols && r <= sel_rows;
                let cell = div()
                    .id(("insert-table-cell", c * 100 + r))
                    .debug_selector(move || format!("insert-table-cell-{c}x{r}"))
                    .w(px(CELL_PX))
                    .h(px(CELL_PX))
                    .rounded(px(2.0))
                    .border_1()
                    .bg(if active { active_bg } else { idle_bg })
                    .border_color(if active { active_border } else { idle_border })
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_hover(cx.listener(move |picker, hovered: &bool, window, cx| {
                        if *hovered {
                            picker.hover_cell(c, r, window, cx);
                        }
                    }))
                    .on_click(cx.listener(move |picker, _, window, cx| {
                        cx.stop_propagation();
                        picker.pick_cell(c, r, window, cx);
                    }));
                row_el = row_el.child(cell);
            }
            grid = grid.child(row_el);
        }

        div()
            .id("insert-table-picker")
            .debug_selector(|| "insert-table-picker".to_owned())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|picker, _: &GridUp, window, cx| {
                picker.step(0, -1, window, cx);
            }))
            .on_action(cx.listener(|picker, _: &GridDown, window, cx| {
                picker.step(0, 1, window, cx);
            }))
            .on_action(cx.listener(|picker, _: &GridLeft, window, cx| {
                picker.step(-1, 0, window, cx);
            }))
            .on_action(cx.listener(|picker, _: &GridRight, window, cx| {
                picker.step(1, 0, window, cx);
            }))
            .on_action(cx.listener(|picker, _: &Confirm, window, cx| {
                picker.confirm(window, cx);
            }))
            .on_action(cx.listener(|picker, _: &Cancel, window, cx| {
                picker.cancel(window, cx);
            }))
            .py_2()
            .px_1()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(grid)
            .child(
                div()
                    .id("insert-table-size")
                    .debug_selector(|| "insert-table-size".to_owned())
                    .text_size(px(size::TEXT))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.foreground.hsla())
                    .child(self.label()),
            )
    }
}

impl EditorShell {
    /// Current `(cols, rows)` highlighted in the Insert > Table grid picker (matching `"C × R"`).
    #[must_use]
    pub fn insert_table_size(&self, cx: &App) -> (usize, usize) {
        self.table_picker.read(cx).size()
    }

    /// Live `"C × R"` dimension readout shown below the Insert > Table grid picker.
    #[must_use]
    pub fn insert_table_label(&self, cx: &App) -> String {
        self.table_picker.read(cx).label()
    }

    /// Opens the standalone non-modal table picker flyout (`UiDialog::InsertTable`).
    pub(super) fn open_table_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.table_picker.update(cx, |picker, cx| {
            picker.attach_flyout(window, cx);
        });
    }

    /// Inserts a `rows` × `cols` table from either the `Insert > Table ►` submenu or the
    /// standalone flyout, closes the picker, and returns focus to the document.
    pub(super) fn pick_table(
        &mut self,
        rows: usize,
        cols: usize,
        from_submenu: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_submenu {
            self.menu_bar.close();
            self.run_editor(EditorCommand::InsertTable { rows, cols }, window, cx);
            self.focus_document(window, cx);
            cx.notify();
        } else if self
            .run_editor(EditorCommand::InsertTable { rows, cols }, window, cx)
            .is_some()
        {
            self.close_dialog(window, cx);
        }
    }

    /// Dismisses the table picker without mutating the document and returns focus to the document.
    pub(super) fn cancel_table_picker(
        &mut self,
        from_submenu: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_submenu {
            self.menu_bar.close();
            self.focus_document(window, cx);
            cx.notify();
        } else {
            self.close_dialog(window, cx);
        }
    }

    /// Renders the standalone non-modal table picker flyout (`UiDialog::InsertTable`), anchored
    /// directly below the `Insert` menu button when visible or at the top of the canvas otherwise.
    pub(super) fn render_table_picker_flyout(
        &mut self,
        state: &ChromeState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let anchor = (self.draws_header_area(state) && self.target.config.menu_bar)
            .then(|| self.menu_bar.insert_bounds())
            .flatten();
        let flyout = surface(cx)
            .id("insert-table-flyout")
            .debug_selector(|| "insert-table-flyout".to_owned())
            .on_mouse_down_out(cx.listener(|shell, _: &MouseDownEvent, window, cx| {
                shell.close_dialog(window, cx);
            }))
            .py_1()
            .px_2()
            .child(self.table_picker.clone());
        below_box(anchor, flyout)
    }
}
