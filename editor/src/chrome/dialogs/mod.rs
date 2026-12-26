//! The dialogs: Page setup, Word count, Indentation options, Custom spacing, Table properties,
//! Keyboard shortcuts and Search the menus.
//!
//! The view's state says which dialog is open ([`UiDialog`]); the chrome draws it over the
//! window. Each dialog is modal: it takes the focus into its first field, closes with Escape,
//! Cancel or a press on the dimmed window around it, and applies with Enter or OK. A press in the
//! dialog keeps it open, and a press outside the open menu of one of its list buttons closes only
//! that menu. Each OK or Apply is one undo step. A value that the document cannot take shows a
//! message and keeps the dialog open.

mod indentation;
mod menu_search;
mod page_setup;
mod shortcuts;
mod spacing;
mod table_properties;
mod word_count;

pub use menu_search::{menu_matches, menu_matches_for, menu_path_for};
pub use page_setup::{PAPER_SIZES, PaperSize, paper_size_of};
pub use shortcuts::{ShortcutLine, shortcut_sections, shortcut_sections_for};
pub use spacing::{SpacingChoice, spacing_choice};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_base::actions::{Cancel, Confirm};
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Escape, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
};

use super::icons::Icon;
use super::measure::{length_text, parse_length};
use super::{ChromeState, EditorShell, surface, tagged};
use crate::contract::{MeasurementUnit, UiDialog};
use crate::i18n::{MessageKey, t};
use crate::theme::{ChromeTheme, size};

/// The key context of the dialogs, the find bar and the link popover, where Escape cancels and
/// Enter applies.
pub const CONTEXT: &str = "EditorDialog";

/// Whether a dialog covers the window and takes every key: the dialogs, but not the find bar or
/// the link popover, which sit over the document view.
pub(super) fn is_modal(dialog: Option<UiDialog>) -> bool {
    matches!(
        dialog,
        Some(
            UiDialog::PageSetup
                | UiDialog::WordCount
                | UiDialog::Indentation
                | UiDialog::CustomSpacing
                | UiDialog::TableProperties
                | UiDialog::KeyboardShortcuts
                | UiDialog::MenuSearch
        )
    )
}

/// The fields of the dialogs.
pub(super) struct DialogsState {
    /// The dialog's surface, which holds the focus when the dialog has no field.
    focus: FocusHandle,
    page_setup: page_setup::PageSetupForm,
    indentation: indentation::IndentationForm,
    spacing: spacing::SpacingForm,
    table_properties: table_properties::TablePropertiesForm,
    shortcuts: shortcuts::ShortcutsForm,
    menu_search: menu_search::MenuSearchForm,
    /// A message that keeps the dialog open, such as for margins that leave no room for text.
    message: Option<SharedString>,
    /// Whether the menu of one of the dialog's list buttons is open: a press outside the menu
    /// then closes the menu alone, and the dialog stays.
    list_open: bool,
}

impl DialogsState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> DialogsState {
        DialogsState {
            focus: cx.focus_handle(),
            page_setup: page_setup::PageSetupForm::new(window, cx),
            indentation: indentation::IndentationForm::new(window, cx),
            spacing: spacing::SpacingForm::new(window, cx),
            table_properties: table_properties::TablePropertiesForm::new(window, cx),
            shortcuts: shortcuts::ShortcutsForm::new(window, cx),
            menu_search: menu_search::MenuSearchForm::new(window, cx),
            message: None,
            list_open: false,
        }
    }

    /// Refreshes dialog input placeholders from the active UI locale catalog.
    pub(super) fn refresh_locale(&self, window: &mut Window, cx: &mut App) {
        self.menu_search.refresh_locale(window, cx);
        self.shortcuts.refresh_locale(window, cx);
    }

    /// Whether the focus is in a dialog.
    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }
}

/// A text field of a dialog. Enter in it applies the dialog: the field passes the key on to the
/// dialog's binding of Enter.
fn field(window: &mut Window, cx: &mut Context<EditorShell>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx))
}

/// Sets a field's text.
fn set_text(
    input: &Entity<InputState>,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let text = text.into();
    input.update(cx, |input, cx| input.set_value(text, window, cx));
}

/// A length field of a dialog, in the unit that the view shows: its text field and the length
/// in twips that it last showed, which it gives back exactly while the person leaves its text as
/// it was, so that the unit's rounding never moves a length that the person did not change.
struct LengthField {
    input: Entity<InputState>,
    shown: Option<(SharedString, i32)>,
}

impl LengthField {
    fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> LengthField {
        LengthField {
            input: field(window, cx),
            shown: None,
        }
    }

    /// Shows `twips` in `unit`, or nothing, as for paragraphs whose lengths differ.
    fn show(
        &mut self,
        twips: Option<i32>,
        unit: MeasurementUnit,
        window: &mut Window,
        cx: &mut App,
    ) {
        let text = SharedString::from(
            twips
                .map(|twips| length_text(twips, unit))
                .unwrap_or_default(),
        );
        self.shown = twips.map(|twips| (text.clone(), twips));
        set_text(&self.input, text, window, cx);
    }

    /// The field's length: the length that it showed while its text is unchanged, the length
    /// that the person typed, read in `unit` unless it names its own unit ([`parse_length`]), or
    /// none for an empty field. An error for text that is no length.
    fn length(&self, unit: MeasurementUnit, cx: &App) -> Result<Option<i32>, ()> {
        let text = text_of(&self.input, cx);
        if let Some((shown, twips)) = &self.shown
            && *shown == text
        {
            return Ok(Some(*twips));
        }
        if text.trim().is_empty() {
            return Ok(None);
        }
        parse_length(&text, unit).map(Some).ok_or(())
    }

    /// Shows the field's length, read in `from`, in the unit `to`. An empty field stays empty,
    /// and text that is no length stays for the person to correct.
    fn convert(
        &mut self,
        from: MeasurementUnit,
        to: MeasurementUnit,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Ok(Some(twips)) = self.length(from, cx) {
            self.show(Some(twips), to, window, cx);
        }
    }

    /// Whether the field is empty.
    fn is_empty(&self, cx: &App) -> bool {
        text_of(&self.input, cx).trim().is_empty()
    }
}

/// Puts the focus in a field with its text selected.
fn focus_field(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    input.update(cx, |input, cx| {
        input.focus(window, cx);
        input.select_all(window, cx);
    });
}

/// A field's text.
fn text_of(input: &Entity<InputState>, cx: &App) -> SharedString {
    input.read(cx).value()
}

/// A row of a dialog: a label and a control.
fn labeled(label: impl Into<SharedString>, control: impl gpui::IntoElement, cx: &App) -> gpui::Div {
    let palette = ChromeTheme::palette(cx);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            div()
                .w(px(108.0))
                .flex_none()
                .text_color(palette.muted_foreground.hsla())
                .child(label.into()),
        )
        .child(control)
}

/// A list button of a dialog: it shows the current choice and opens a menu of the choices. A pick
/// runs `pick` on the shell.
fn choice_list<T: Copy + PartialEq + 'static>(
    id: &'static str,
    choices: Vec<(T, SharedString)>,
    current: Option<T>,
    shown: SharedString,
    pick: fn(&mut EditorShell, T, &mut Window, &mut Context<EditorShell>),
    cx: &mut Context<EditorShell>,
) -> gpui::Div {
    let palette = ChromeTheme::palette(cx);
    let shell = cx.entity().downgrade();
    let opened = shell.clone();
    let button = Button::new(id)
        .outline()
        .small()
        .w(px(160.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .child(div().overflow_hidden().whitespace_nowrap().child(shown))
                .child(Icon::ChevronDown.element(12.0, palette.foreground.hsla())),
        )
        .dropdown_menu(move |mut menu, _, _| {
            for (choice, label) in &choices {
                let choice = *choice;
                let shell = shell.clone();
                menu = menu.item(
                    PopupMenuItem::new(label.clone())
                        .checked(current == Some(choice))
                        .on_click(move |_, window, cx| {
                            shell
                                .update(cx, |shell, cx| {
                                    pick(shell, choice, window, cx);
                                    cx.notify();
                                })
                                .ok();
                        }),
                );
            }
            menu
        })
        .on_open_change(move |open, _, cx| {
            opened
                .update(cx, |shell, _| shell.dialogs.list_open = *open)
                .ok();
        });
    tagged(id, button)
}

impl EditorShell {
    /// Fills a dialog that the view opened from the document's state and puts the focus in its
    /// first field.
    pub(super) fn open_dialog(
        &mut self,
        dialog: UiDialog,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dialogs.message = None;
        self.dialogs.list_open = false;
        match dialog {
            UiDialog::PageSetup => self.open_page_setup(state, window, cx),
            UiDialog::Indentation => self.open_indentation(state, window, cx),
            UiDialog::CustomSpacing => self.open_spacing(state, window, cx),
            UiDialog::TableProperties => self.open_table_properties(state, window, cx),
            UiDialog::KeyboardShortcuts => self.open_shortcuts(window, cx),
            UiDialog::MenuSearch => self.open_menu_search(window, cx),
            UiDialog::WordCount
            | UiDialog::FocusTitle
            | UiDialog::Find
            | UiDialog::FindAndReplace
            | UiDialog::LinkPopover
            | UiDialog::InsertTable
            | UiDialog::CommentDraft => self.dialogs.focus.focus(window, cx),
        }
    }

    /// Applies the open dialog: Enter, OK or Apply.
    fn confirm_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog {
            Some(UiDialog::PageSetup) => self.apply_page_setup(window, cx),
            Some(UiDialog::Indentation) => self.apply_indentation(window, cx),
            Some(UiDialog::CustomSpacing) => self.apply_spacing(window, cx),
            Some(UiDialog::TableProperties) => self.apply_table_properties(window, cx),
            Some(UiDialog::MenuSearch) => self.run_menu_search_row(None, window, cx),
            Some(UiDialog::WordCount | UiDialog::KeyboardShortcuts) => {
                self.close_dialog(window, cx);
            }
            _ => {}
        }
    }

    /// Shows a message in the open dialog and keeps it open.
    fn dialog_message(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.dialogs.message = Some(message.into());
        cx.notify();
    }

    /// Applies a change of the document from a dialog and closes it; a refused change keeps the
    /// dialog open with the refusal's words.
    fn apply_from_dialog(
        &mut self,
        command: crate::contract::EditorCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.run_editor(command, window, cx).is_some() {
            self.close_dialog(window, cx);
        } else if let Some(refusal) = self.state(cx).refusal {
            self.dialog_message(refusal.user_message(), cx);
        }
    }

    pub(super) fn render_dialog(
        &mut self,
        dialog: UiDialog,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, width, body, footer) = match dialog {
            UiDialog::PageSetup => (
                t(cx, MessageKey::EditorDialogPageSetupTitle),
                420.0,
                self.render_page_setup(cx),
                self.ok_cancel(t(cx, MessageKey::CommonOk), cx),
            ),
            UiDialog::WordCount => (
                t(cx, MessageKey::EditorDialogWordCountTitle),
                360.0,
                self.render_word_count(state, cx),
                self.close_only(cx),
            ),
            UiDialog::Indentation => (
                t(cx, MessageKey::EditorDialogIndentationTitle),
                400.0,
                self.render_indentation(cx),
                self.ok_cancel(t(cx, MessageKey::CommonApply), cx),
            ),
            UiDialog::CustomSpacing => (
                t(cx, MessageKey::EditorDialogSpacingTitle),
                400.0,
                self.render_spacing(cx),
                self.ok_cancel(t(cx, MessageKey::CommonApply), cx),
            ),
            UiDialog::TableProperties => (
                t(cx, MessageKey::EditorDialogTablePropertiesTitle),
                360.0,
                self.render_table_properties(cx),
                self.ok_cancel(t(cx, MessageKey::CommonOk), cx),
            ),
            UiDialog::KeyboardShortcuts => (
                t(cx, MessageKey::EditorDialogShortcutsTitle),
                560.0,
                self.render_shortcuts(state, window, cx),
                self.close_only(cx),
            ),
            UiDialog::MenuSearch => (
                t(cx, MessageKey::EditorCmdSearchMenus),
                520.0,
                self.render_menu_search(state, cx),
                None,
            ),
            UiDialog::FocusTitle
            | UiDialog::Find
            | UiDialog::FindAndReplace
            | UiDialog::LinkPopover
            | UiDialog::InsertTable
            | UiDialog::CommentDraft => return div().into_any_element(),
        };
        let palette = ChromeTheme::palette(cx);
        let message = self.dialogs.message.clone().map(|message| {
            div()
                .id("dialog-message")
                .debug_selector(|| "dialog-message".to_owned())
                .text_color(palette.destructive.hsla())
                .child(message)
        });
        div()
            .id("dialog-backdrop")
            .debug_selector(|| "dialog-backdrop".to_owned())
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.32))
            // The dialog over the backdrop takes the presses on it, so this hears only the
            // presses around it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, window, cx| {
                    if !shell.dialogs.list_open {
                        shell.close_dialog(window, cx);
                    }
                }),
            )
            .flex()
            .items_center()
            .justify_center()
            .child(
                surface(cx)
                    .id("dialog")
                    .debug_selector(|| "dialog".to_owned())
                    .occlude()
                    .key_context(CONTEXT)
                    .track_focus(&self.dialogs.focus)
                    .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                        shell.close_dialog(window, cx);
                    }))
                    .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                        shell.close_dialog(window, cx);
                    }))
                    .on_action(cx.listener(|shell, _: &Confirm, window, cx| {
                        shell.confirm_dialog(window, cx);
                    }))
                    .w(px(width))
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .text_color(palette.foreground.hsla())
                    .text_size(px(size::TEXT))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(body)
                    .children(message)
                    .children(footer),
            )
            .into_any_element()
    }

    /// The footer of a dialog that applies: Cancel and OK or Apply.
    fn ok_cancel(&self, ok: SharedString, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap_2()
                .child(tagged(
                    "dialog-cancel",
                    Button::new("dialog-cancel")
                        .outline()
                        .label(t(cx, MessageKey::CommonCancel))
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.close_dialog(window, cx);
                        })),
                ))
                .child(tagged(
                    "dialog-ok",
                    Button::new("dialog-ok")
                        .primary()
                        .label(ok)
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.confirm_dialog(window, cx);
                        })),
                ))
                .into_any_element(),
        )
    }

    /// The footer of a dialog that only shows: Close.
    fn close_only(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .child(tagged(
                    "dialog-close",
                    Button::new("dialog-close")
                        .primary()
                        .label(t(cx, MessageKey::CommonClose))
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.close_dialog(window, cx);
                        })),
                ))
                .into_any_element(),
        )
    }
}
