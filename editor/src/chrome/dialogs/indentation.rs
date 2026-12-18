//! The Indentation options dialog: the left and right indents in the view's unit, and the
//! special indent of the first line (None, First line or Hanging) with its length. A field reads
//! a length in another unit when the person types the unit's sign. An empty field keeps the
//! paragraphs' own value.

use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::{Sizable as _, input::Input};

use super::{LengthField, choice_list, focus_field, labeled};
use crate::chrome::command::first_line_twips;
use crate::chrome::{ChromeState, EditorShell};
use crate::contract::{EditorCommand, MeasurementUnit};
use crate::i18n::{MessageKey, t};

/// The special indent of a paragraph's first line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    /// The first line starts at the left indent.
    None,
    /// The first line starts further right.
    FirstLine,
    /// The first line starts further left, and the other lines hang under it.
    Hanging,
}

impl Special {
    const ALL: [Special; 3] = [Special::None, Special::FirstLine, Special::Hanging];

    fn label_for(self, cx: &gpui::App) -> SharedString {
        let key = match self {
            Special::None => MessageKey::CommonNone,
            Special::FirstLine => MessageKey::EditorDialogIndentationFirstLine,
            Special::Hanging => MessageKey::EditorDialogIndentationHanging,
        };
        t(cx, key)
    }
}

/// The special indent of a first-line indent from the file: more than zero for a first-line
/// indent, less than zero for a hanging indent. Unknown when the paragraphs differ.
pub fn special_of(first_line_twips: Option<i32>) -> Option<(Special, i32)> {
    let first = first_line_twips?;
    Some(match first {
        0 => (Special::None, 0),
        first if first > 0 => (Special::FirstLine, first),
        first => (Special::Hanging, -first),
    })
}

/// The length that a new special indent starts with: half an inch, as in Word.
const DEFAULT_SPECIAL: i32 = 720;

/// The Indentation options dialog's fields.
pub(super) struct IndentationForm {
    /// The unit of the fields.
    unit: MeasurementUnit,
    left: LengthField,
    right: LengthField,
    special: Option<Special>,
    by: LengthField,
}

impl IndentationForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> IndentationForm {
        IndentationForm {
            unit: MeasurementUnit::Inches,
            left: LengthField::new(window, cx),
            right: LengthField::new(window, cx),
            special: Some(Special::None),
            by: LengthField::new(window, cx),
        }
    }
}

impl EditorShell {
    pub(super) fn open_indentation(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let format = &state.format;
        let form = &mut self.dialogs.indentation;
        form.unit = state.view.unit;
        let unit = form.unit;
        let special = special_of(first_line_twips(format));
        form.special = special.map(|(special, _)| special);
        let by = match special {
            Some((Special::FirstLine | Special::Hanging, by)) => Some(by),
            _ => None,
        };
        form.left.show(format.indent_start_twips, unit, window, cx);
        form.right.show(format.indent_end_twips, unit, window, cx);
        form.by.show(by, unit, window, cx);
        focus_field(&form.left.input, window, cx);
    }

    fn pick_special(&mut self, special: Special, window: &mut Window, cx: &mut Context<Self>) {
        let form = &mut self.dialogs.indentation;
        form.special = Some(special);
        let by = match special {
            Special::None => None,
            Special::FirstLine | Special::Hanging if form.by.is_empty(cx) => Some(DEFAULT_SPECIAL),
            Special::FirstLine | Special::Hanging => return,
        };
        form.by.show(by, form.unit, window, cx);
    }

    pub(super) fn apply_indentation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = &self.dialogs.indentation;
        let left = form.left.length(form.unit, cx);
        let right = form.right.length(form.unit, cx);
        let by = form.by.length(form.unit, cx);
        let first_line = match (form.special, by) {
            (_, Err(())) => Err(()),
            (None, _) => Ok(None),
            (Some(Special::None), _) => Ok(Some(0)),
            (Some(Special::FirstLine), Ok(by)) => by.map(Some).ok_or(()),
            (Some(Special::Hanging), Ok(by)) => by.map(|by| Some(-by)).ok_or(()),
        };
        let (Ok(left_twips), Ok(right_twips), Ok(first_line_twips)) = (left, right, first_line)
        else {
            self.dialog_message(t(cx, MessageKey::EditorDialogInvalidMeasurement), cx);
            return;
        };
        let command = EditorCommand::SetIndents {
            left_twips,
            right_twips,
            first_line_twips,
        };
        self.apply_from_dialog(command, window, cx);
    }

    pub(super) fn render_indentation(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let special = self.dialogs.indentation.special;
        let shown = special.map_or_else(SharedString::default, |s| s.label_for(cx));
        let list = choice_list(
            "indent-special",
            Special::ALL
                .iter()
                .map(|special| (*special, special.label_for(cx)))
                .collect(),
            special,
            shown,
            |shell, special, window, cx| shell.pick_special(special, window, cx),
            cx,
        );
        let form = &self.dialogs.indentation;
        let length = |id: &'static str, field: &LengthField, on: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .w(px(96.0))
                .child(Input::new(&field.input).small().disabled(!on))
        };
        let by_on = matches!(special, Some(Special::FirstLine | Special::Hanging));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(labeled(
                t(cx, MessageKey::EditorDialogIndentationLeft),
                length("indent-left", &form.left, true),
                cx,
            ))
            .child(labeled(
                t(cx, MessageKey::EditorDialogIndentationRight),
                length("indent-right", &form.right, true),
                cx,
            ))
            .child(labeled(
                t(cx, MessageKey::EditorDialogIndentationSpecial),
                list,
                cx,
            ))
            .child(labeled(
                t(cx, MessageKey::EditorDialogIndentationBy),
                length("indent-by", &form.by, by_on),
                cx,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Special, special_of};

    #[test]
    fn the_first_line_indent_gives_the_special_indent() {
        assert_eq!(special_of(Some(0)), Some((Special::None, 0)));
        assert_eq!(special_of(Some(720)), Some((Special::FirstLine, 720)));
        assert_eq!(special_of(Some(-360)), Some((Special::Hanging, 360)));
        assert_eq!(special_of(None), None);
    }
}
