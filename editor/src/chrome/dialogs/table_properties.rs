//! The Table properties dialog: the height of the selection's rows and the width of the cells of
//! its first row, in the view's unit, as the boxes of Word's cell size set them. The fields start
//! at the size of the cell at the selection's focus; a field that the person leaves as it was,
//! or empties, keeps the cells' own size. A field reads a length in another unit when the person
//! types the unit's sign.

use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::{Sizable as _, input::Input};

use super::{LengthField, focus_field, labeled};
use crate::chrome::{CellSize, ChromeState, EditorShell};
use crate::contract::{EditorCommand, MeasurementUnit};
use crate::i18n::{MessageKey, t};

/// The Table properties dialog's fields.
pub(super) struct TablePropertiesForm {
    /// The unit of the fields.
    unit: MeasurementUnit,
    height: LengthField,
    width: LengthField,
    /// The size that the fields showed when the dialog opened.
    shown: Option<CellSize>,
}

impl TablePropertiesForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> TablePropertiesForm {
        TablePropertiesForm {
            unit: MeasurementUnit::Inches,
            height: LengthField::new(window, cx),
            width: LengthField::new(window, cx),
            shown: None,
        }
    }
}

/// A field's length when it differs from the length `before` that it showed, as a size of the
/// document; an error for a length below zero.
fn changed(length: Option<i32>, before: Option<i32>) -> Result<Option<u32>, ()> {
    match length.filter(|length| Some(*length) != before) {
        Some(length) => u32::try_from(length).map(Some).map_err(|_| ()),
        None => Ok(None),
    }
}

impl EditorShell {
    pub(super) fn open_table_properties(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = &mut self.dialogs.table_properties;
        form.unit = state.view.unit;
        form.shown = state.cell_size;
        let size = state.cell_size;
        let unit = form.unit;
        let height = size.and_then(|size| size.height_twips);
        form.height.show(height, unit, window, cx);
        form.width
            .show(size.map(|size| size.width_twips), unit, window, cx);
        focus_field(&form.height.input, window, cx);
    }

    pub(super) fn apply_table_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = &self.dialogs.table_properties;
        let shown = form.shown;
        let height = (form.height.length(form.unit, cx))
            .and_then(|height| changed(height, shown.and_then(|size| size.height_twips)));
        let width = (form.width.length(form.unit, cx))
            .and_then(|width| changed(width, shown.map(|size| size.width_twips)));
        let (Ok(height_twips), Ok(width_twips)) = (height, width) else {
            self.dialog_message(t(cx, MessageKey::EditorDialogInvalidMeasurement), cx);
            return;
        };
        if height_twips.is_none() && width_twips.is_none() {
            self.close_dialog(window, cx);
            return;
        }
        let command = EditorCommand::SetCellSize {
            height_twips,
            width_twips,
        };
        self.apply_from_dialog(command, window, cx);
    }

    pub(super) fn render_table_properties(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let form = &self.dialogs.table_properties;
        let length = |id: &'static str, field: &LengthField| {
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .w(px(96.0))
                .child(Input::new(&field.input).small())
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(labeled(
                t(cx, MessageKey::EditorDialogTablePropertiesRowHeight),
                length("table-row-height", &form.height),
                cx,
            ))
            .child(labeled(
                t(cx, MessageKey::EditorDialogTablePropertiesColumnWidth),
                length("table-column-width", &form.width),
                cx,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::changed;

    #[test]
    fn only_a_length_that_the_person_changed_goes_to_the_document() {
        assert_eq!(changed(Some(720), Some(720)), Ok(None));
        assert_eq!(changed(None, Some(720)), Ok(None), "an empty field");
        assert_eq!(changed(Some(1440), Some(720)), Ok(Some(1440)));
        assert_eq!(changed(Some(1440), None), Ok(Some(1440)));
        assert_eq!(changed(Some(-1), None), Err(()));
    }
}
