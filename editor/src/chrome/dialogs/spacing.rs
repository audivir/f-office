//! The Custom spacing dialog: the line spacing (Single, 1.5 lines, Double, At least, Exactly or
//! Multiple, with its At value) and the space before and after the paragraphs, in points. An
//! empty field keeps the paragraphs' own value.

use gpui::{
    Context, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::{
    Sizable as _,
    input::{Input, InputState},
};

use super::{choice_list, field, focus_field, labeled, set_text, text_of};
use f_office_units::Length;

use crate::chrome::measure::{height_text, lines_text, parse_lines, parse_points, points_text};
use crate::chrome::{ChromeState, EditorShell};
use crate::contract::{EditorCommand, LineSpacing};
use crate::i18n::{MessageKey, t};

/// A choice of the Line spacing list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacingChoice {
    /// One line.
    Single,
    /// One and a half lines.
    OneAndHalf,
    /// Two lines.
    Double,
    /// At least a height in points.
    AtLeast,
    /// Exactly a height in points.
    Exactly,
    /// A multiple of one line.
    Multiple,
}

impl SpacingChoice {
    const ALL: [SpacingChoice; 6] = [
        SpacingChoice::Single,
        SpacingChoice::OneAndHalf,
        SpacingChoice::Double,
        SpacingChoice::AtLeast,
        SpacingChoice::Exactly,
        SpacingChoice::Multiple,
    ];

    fn label_for(self, cx: &gpui::App) -> SharedString {
        let key = match self {
            SpacingChoice::Single => MessageKey::EditorSpacingSingle,
            SpacingChoice::OneAndHalf => MessageKey::EditorDialogSpacingOneAndHalfLines,
            SpacingChoice::Double => MessageKey::EditorSpacingDouble,
            SpacingChoice::AtLeast => MessageKey::EditorDialogSpacingAtLeast,
            SpacingChoice::Exactly => MessageKey::EditorDialogSpacingExactly,
            SpacingChoice::Multiple => MessageKey::EditorDialogSpacingMultiple,
        };
        t(cx, key)
    }

    /// Whether the choice takes an At value in points; Multiple takes lines, the others none.
    fn in_points(self) -> bool {
        matches!(self, SpacingChoice::AtLeast | SpacingChoice::Exactly)
    }

    /// The At value that the choice starts with.
    fn default_at(self) -> String {
        match self {
            SpacingChoice::AtLeast | SpacingChoice::Exactly => points_text(240),
            SpacingChoice::Multiple => lines_text(720),
            SpacingChoice::Single | SpacingChoice::OneAndHalf | SpacingChoice::Double => {
                String::new()
            }
        }
    }
}

/// The list's choice for a line spacing, with the At value that it shows.
pub fn spacing_choice(spacing: LineSpacing) -> (SpacingChoice, String) {
    match spacing {
        LineSpacing::Auto(240) => (SpacingChoice::Single, String::new()),
        LineSpacing::Auto(360) => (SpacingChoice::OneAndHalf, String::new()),
        LineSpacing::Auto(480) => (SpacingChoice::Double, String::new()),
        LineSpacing::Auto(lines_240) => (SpacingChoice::Multiple, lines_text(lines_240)),
        LineSpacing::AtLeast(height) => (SpacingChoice::AtLeast, height_text(height)),
        LineSpacing::Exact(height) => (SpacingChoice::Exactly, height_text(height)),
    }
}

/// The line spacing of a choice and its At value, if the value is a length.
fn line_spacing(choice: SpacingChoice, at: &str) -> Option<LineSpacing> {
    Some(match choice {
        SpacingChoice::Single => LineSpacing::Auto(240),
        SpacingChoice::OneAndHalf => LineSpacing::Auto(360),
        SpacingChoice::Double => LineSpacing::Auto(480),
        SpacingChoice::AtLeast => LineSpacing::AtLeast(height_of(at)?),
        SpacingChoice::Exactly => LineSpacing::Exact(height_of(at)?),
        SpacingChoice::Multiple => LineSpacing::Auto(i64::from(parse_lines(at)?)),
    })
}

/// The line height that an At value in points gives.
fn height_of(at: &str) -> Option<Length> {
    Length::from_twips(i64::from(parse_points(at)?))
}

/// A field's spacing in points: none for an empty field, an error for text that is not one.
fn optional_points(text: &str) -> Result<Option<u32>, ()> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    parse_points(text).map(Some).ok_or(())
}

/// The Custom spacing dialog's fields.
pub(super) struct SpacingForm {
    /// The line spacing, or none when the paragraphs differ.
    choice: Option<SpacingChoice>,
    at: Entity<InputState>,
    before: Entity<InputState>,
    after: Entity<InputState>,
}

impl SpacingForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> SpacingForm {
        let at = field(window, cx);
        let before = field(window, cx);
        let after = field(window, cx);
        SpacingForm {
            choice: None,
            at,
            before,
            after,
        }
    }
}

impl EditorShell {
    pub(super) fn open_spacing(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = &mut self.dialogs.spacing;
        let (choice, at) = match state.format.line_spacing.map(spacing_choice) {
            Some((choice, at)) => (Some(choice), at),
            None => (None, String::new()),
        };
        form.choice = choice;
        set_text(&form.at, at, window, cx);
        let points = |twips: Option<u32>| twips.map(points_text).unwrap_or_default();
        set_text(
            &form.before,
            points(state.format.space_before_twips),
            window,
            cx,
        );
        set_text(
            &form.after,
            points(state.format.space_after_twips),
            window,
            cx,
        );
        focus_field(&form.before, window, cx);
    }

    fn pick_spacing(&mut self, choice: SpacingChoice, window: &mut Window, cx: &mut Context<Self>) {
        let form = &mut self.dialogs.spacing;
        let same_unit = form
            .choice
            .is_some_and(|before| (before.in_points() && choice.in_points()) || before == choice);
        form.choice = Some(choice);
        if !same_unit {
            set_text(&form.at, choice.default_at(), window, cx);
        }
    }

    pub(super) fn apply_spacing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = &self.dialogs.spacing;
        let spacing = match form.choice {
            None => Ok(None),
            Some(choice) => line_spacing(choice, &text_of(&form.at, cx))
                .map(Some)
                .ok_or(()),
        };
        let before = optional_points(&text_of(&form.before, cx));
        let after = optional_points(&text_of(&form.after, cx));
        let (Ok(line_spacing), Ok(space_before_twips), Ok(space_after_twips)) =
            (spacing, before, after)
        else {
            self.dialog_message(t(cx, MessageKey::EditorDialogInvalidMeasurement), cx);
            return;
        };
        let command = EditorCommand::SetParagraphSpacing {
            line_spacing,
            space_before_twips,
            space_after_twips,
        };
        self.apply_from_dialog(command, window, cx);
    }

    pub(super) fn render_spacing(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let choice = self.dialogs.spacing.choice;
        let shown = choice.map_or_else(SharedString::default, |c| c.label_for(cx));
        let list = choice_list(
            "spacing-line",
            SpacingChoice::ALL
                .iter()
                .map(|choice| (*choice, choice.label_for(cx)))
                .collect(),
            choice,
            shown,
            |shell, choice, window, cx| shell.pick_spacing(choice, window, cx),
            cx,
        );
        let at_on = choice.is_some_and(|choice| !choice.default_at().is_empty());
        let form = &self.dialogs.spacing;
        let length = |id: &'static str, input: &Entity<InputState>, on: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .w(px(96.0))
                .child(Input::new(input).small().disabled(!on))
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(labeled(
                t(cx, MessageKey::EditorDialogSpacingLineSpacing),
                list,
                cx,
            ))
            .child(labeled(
                t(cx, MessageKey::EditorDialogSpacingAt),
                length("spacing-at", &form.at, at_on),
                cx,
            ))
            .child(labeled(
                t(cx, MessageKey::EditorDialogSpacingBefore),
                length("spacing-before", &form.before, true),
                cx,
            ))
            .child(labeled(
                t(cx, MessageKey::EditorDialogSpacingAfter),
                length("spacing-after", &form.after, true),
                cx,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::{SpacingChoice, line_spacing, spacing_choice};
    use crate::contract::LineSpacing;

    /// A line height of `twips`.
    fn twips(twips: i64) -> Length {
        Length::from_twips(twips).unwrap_or_default()
    }

    #[test]
    fn the_list_names_the_paragraphs_line_spacing() {
        let auto = LineSpacing::Auto;
        assert_eq!(spacing_choice(auto(240)).0, SpacingChoice::Single);
        assert_eq!(spacing_choice(auto(360)).0, SpacingChoice::OneAndHalf);
        assert_eq!(spacing_choice(auto(480)).0, SpacingChoice::Double);
        assert_eq!(
            spacing_choice(auto(276)),
            (SpacingChoice::Multiple, "1.15".to_owned())
        );
        assert_eq!(
            spacing_choice(LineSpacing::Exact(twips(300))),
            (SpacingChoice::Exactly, "15 pt".to_owned())
        );
    }

    #[test]
    fn a_choice_and_its_value_give_the_line_spacing() {
        assert_eq!(
            line_spacing(SpacingChoice::Multiple, "3"),
            Some(LineSpacing::Auto(720))
        );
        assert_eq!(
            line_spacing(SpacingChoice::AtLeast, "12 pt"),
            Some(LineSpacing::AtLeast(twips(240)))
        );
        assert_eq!(
            line_spacing(SpacingChoice::Double, ""),
            Some(LineSpacing::Auto(480))
        );
        assert_eq!(line_spacing(SpacingChoice::Exactly, "tall"), None);
    }
}
