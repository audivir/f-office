//! The Page setup dialog: the orientation, the paper size and the four margins of the document,
//! in the view's unit, with a list of the units that changes the view's unit and shows the
//! margins and the paper sizes in it at once. Margins that leave no room for text show a message
//! and keep the dialog open.

use gpui::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::{
    Sizable as _,
    input::Input,
    radio::{Radio, RadioGroup},
};

use super::{LengthField, choice_list, focus_field, labeled};
use crate::chrome::command::Command;
use crate::chrome::measure::{UNITS, paper_text, unit_label_for};
use crate::chrome::{ChromeState, EditorShell};
use crate::contract::{EditorCommand, MeasurementUnit, PageOrientation};
use crate::i18n::{MessageKey, t};

/// A paper size of the paper list, upright.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaperSize {
    /// The paper's name.
    pub name: &'static str,
    /// The width, in twips.
    pub width_twips: i32,
    /// The height, in twips.
    pub height_twips: i32,
}

/// The paper sizes that the list offers: the forms of Word's default printer setup.
pub const PAPER_SIZES: [PaperSize; 5] = [
    PaperSize {
        name: "Letter",
        width_twips: 12240,
        height_twips: 15840,
    },
    PaperSize {
        name: "Legal",
        width_twips: 12240,
        height_twips: 20160,
    },
    PaperSize {
        name: "A4",
        width_twips: 11906,
        height_twips: 16838,
    },
    PaperSize {
        name: "A5",
        width_twips: 8391,
        height_twips: 11906,
    },
    PaperSize {
        name: "Executive",
        width_twips: 10440,
        height_twips: 15120,
    },
];

/// How far a page side may be from a paper's side and still be that paper: half a millimeter.
const PAPER_SLACK: i32 = 14;

/// The paper of the list whose size a page has, upright or on its side.
pub fn paper_size_of(width_twips: i32, height_twips: i32) -> Option<usize> {
    let short = width_twips.min(height_twips);
    let long = width_twips.max(height_twips);
    PAPER_SIZES.iter().position(|paper| {
        (paper.width_twips - short).abs() <= PAPER_SLACK
            && (paper.height_twips - long).abs() <= PAPER_SLACK
    })
}

/// A paper's name in the list, with its size in the unit, such as `A4 (21 × 29.7 cm)`.
fn paper_label(paper: PaperSize, unit: MeasurementUnit) -> SharedString {
    format!(
        "{} ({})",
        paper.name,
        paper_text(paper.width_twips, paper.height_twips, unit)
    )
    .into()
}

/// The page's sides for an orientation: the long side across for landscape.
fn oriented(width: i32, height: i32, orientation: PageOrientation) -> (i32, i32) {
    let (short, long) = (width.min(height), width.max(height));
    match orientation {
        PageOrientation::Landscape => (long, short),
        _ => (short, long),
    }
}

/// The Page setup dialog's choices and fields.
pub(super) struct PageSetupForm {
    orientation: PageOrientation,
    /// The paper of the list, or none for the document's own size.
    paper: Option<usize>,
    /// The unit of the margins' fields and the paper sizes.
    unit: MeasurementUnit,
    top: LengthField,
    bottom: LengthField,
    left: LengthField,
    right: LengthField,
}

impl PageSetupForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EditorShell>) -> PageSetupForm {
        PageSetupForm {
            orientation: PageOrientation::Portrait,
            paper: None,
            unit: MeasurementUnit::Inches,
            top: LengthField::new(window, cx),
            bottom: LengthField::new(window, cx),
            left: LengthField::new(window, cx),
            right: LengthField::new(window, cx),
        }
    }

    /// The four margins' fields, top, bottom, left and right.
    fn margins_mut(&mut self) -> [&mut LengthField; 4] {
        [
            &mut self.top,
            &mut self.bottom,
            &mut self.left,
            &mut self.right,
        ]
    }
}

impl EditorShell {
    pub(super) fn open_page_setup(
        &mut self,
        state: &ChromeState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let setup = &state.page_setup;
        let form = &mut self.dialogs.page_setup;
        form.orientation = setup.orientation;
        form.paper = paper_size_of(setup.width_twips, setup.height_twips);
        form.unit = state.view.unit;
        let unit = form.unit;
        let margins = [
            setup.margin_top_twips,
            setup.margin_bottom_twips,
            setup.margin_left_twips,
            setup.margin_right_twips,
        ];
        for (field, twips) in form.margins_mut().into_iter().zip(margins) {
            field.show(Some(twips), unit, window, cx);
        }
        focus_field(&form.top.input, window, cx);
    }

    pub(super) fn apply_page_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut setup = self.state(cx).page_setup;
        let form = &self.dialogs.page_setup;
        let margins = [&form.top, &form.bottom, &form.left, &form.right]
            .map(|field| field.length(form.unit, cx).ok().flatten());
        let [Some(top), Some(bottom), Some(left), Some(right)] = margins else {
            self.dialog_message(t(cx, MessageKey::EditorDialogInvalidMeasurement), cx);
            return;
        };
        let (width, height) = match form.paper.and_then(|index| PAPER_SIZES.get(index)) {
            Some(paper) => (paper.width_twips, paper.height_twips),
            None => (setup.width_twips, setup.height_twips),
        };
        (setup.width_twips, setup.height_twips) = oriented(width, height, form.orientation);
        setup.orientation = form.orientation;
        setup.margin_top_twips = top;
        setup.margin_bottom_twips = bottom;
        setup.margin_left_twips = left;
        setup.margin_right_twips = right;
        // The session checks the setup and refuses one that Word refuses; the dialog then stays
        // open with the refusal's words.
        self.apply_from_dialog(EditorCommand::SetPageSetup(setup), window, cx);
    }

    fn pick_paper(&mut self, paper: Option<usize>, _: &mut Window, _: &mut Context<Self>) {
        self.dialogs.page_setup.paper = paper;
    }

    /// Shows the margins and the paper sizes in `unit`, with the person's changes of the
    /// margins, and makes it the view's unit, as View > Measurement units does.
    fn pick_unit(&mut self, unit: MeasurementUnit, window: &mut Window, cx: &mut Context<Self>) {
        let form = &mut self.dialogs.page_setup;
        let from = form.unit;
        form.unit = unit;
        for field in form.margins_mut() {
            field.convert(from, unit, window, cx);
        }
        self.run_editor(EditorCommand::SetMeasurementUnit(unit), window, cx);
    }

    pub(super) fn render_page_setup(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let form = &self.dialogs.page_setup;
        let landscape = form.orientation == PageOrientation::Landscape;
        let orientation = RadioGroup::horizontal("page-orientation")
            .selected_index(Some(usize::from(landscape)))
            .child(Radio::new("portrait").label(t(cx, MessageKey::EditorDialogPageSetupPortrait)))
            .child(Radio::new("landscape").label(t(cx, MessageKey::EditorDialogPageSetupLandscape)))
            .on_click(cx.listener(|shell, index: &usize, _, cx| {
                shell.dialogs.page_setup.orientation = if *index == 0 {
                    PageOrientation::Portrait
                } else {
                    PageOrientation::Landscape
                };
                cx.notify();
            }));
        let unit = form.unit;
        let mut choices: Vec<(Option<usize>, SharedString)> = PAPER_SIZES
            .iter()
            .enumerate()
            .map(|(index, paper)| (Some(index), paper_label(*paper, unit)))
            .collect();
        let shown = match form.paper.and_then(|index| PAPER_SIZES.get(index)) {
            Some(paper) => SharedString::new_static(paper.name),
            None => {
                let custom = t(cx, MessageKey::EditorDialogPageSetupCustomSize);
                choices.push((None, custom.clone()));
                custom
            }
        };
        let paper = choice_list(
            "page-paper",
            choices,
            Some(form.paper),
            shown,
            |shell, paper, window, cx| shell.pick_paper(paper, window, cx),
            cx,
        );
        // The list of units is a control of View > Measurement units, which a page may hide.
        let units = self
            .available(
                &Command::Editor(EditorCommand::SetMeasurementUnit(unit)),
                cx,
            )
            .then(|| {
                let list = choice_list(
                    "page-units",
                    UNITS
                        .into_iter()
                        .map(|unit| (unit, unit_label_for(unit, cx)))
                        .collect(),
                    Some(unit),
                    unit_label_for(unit, cx),
                    |shell, unit, window, cx| shell.pick_unit(unit, window, cx),
                    cx,
                );
                labeled(t(cx, MessageKey::EditorDialogPageSetupUnits), list, cx)
            });
        let form = &self.dialogs.page_setup;
        let margin = |label: SharedString, id: &'static str, field: &LengthField| {
            labeled(
                label,
                div()
                    .id(id)
                    .debug_selector(move || id.to_owned())
                    .w(px(96.0))
                    .child(Input::new(&field.input).small()),
                cx,
            )
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(labeled(
                t(cx, MessageKey::EditorDialogPageSetupOrientation),
                orientation,
                cx,
            ))
            .child(labeled(
                t(cx, MessageKey::EditorDialogPageSetupPaperSize),
                paper,
                cx,
            ))
            .children(units)
            .child(margin(
                t(cx, MessageKey::EditorDialogPageSetupTop),
                "margin-top",
                &form.top,
            ))
            .child(margin(
                t(cx, MessageKey::EditorDialogPageSetupBottom),
                "margin-bottom",
                &form.bottom,
            ))
            .child(margin(
                t(cx, MessageKey::EditorDialogPageSetupLeft),
                "margin-left",
                &form.left,
            ))
            .child(margin(
                t(cx, MessageKey::EditorDialogPageSetupRight),
                "margin-right",
                &form.right,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{PAPER_SIZES, oriented, paper_label, paper_size_of};
    use crate::contract::MeasurementUnit::{Centimeters, Inches, Millimeters};
    use crate::contract::PageOrientation;

    #[test]
    fn the_paper_list_shows_the_sizes_in_the_unit() {
        let [letter, _, a4, ..] = PAPER_SIZES;
        assert_eq!(paper_label(a4, Centimeters).as_ref(), "A4 (21 × 29.7 cm)");
        assert_eq!(paper_label(a4, Millimeters).as_ref(), "A4 (210 × 297 mm)");
        assert_eq!(paper_label(a4, Inches).as_ref(), "A4 (8.27\" × 11.69\")");
        assert_eq!(
            paper_label(letter, Inches).as_ref(),
            "Letter (8.5\" × 11\")"
        );
        assert_eq!(
            paper_label(letter, Centimeters).as_ref(),
            "Letter (21.59 × 27.94 cm)"
        );
    }

    #[test]
    fn a_page_is_a_paper_of_the_list_in_either_orientation() {
        assert_eq!(paper_size_of(12240, 15840), Some(0));
        assert_eq!(paper_size_of(15840, 12240), Some(0));
        assert_eq!(paper_size_of(11906, 16838), Some(2));
        assert_eq!(paper_size_of(11900, 16840), Some(2));
        assert_eq!(paper_size_of(10000, 10000), None);
        assert_eq!(PAPER_SIZES.len(), 5);
    }

    #[test]
    fn landscape_puts_the_long_side_across() {
        assert_eq!(
            oriented(12240, 15840, PageOrientation::Landscape),
            (15840, 12240)
        );
        assert_eq!(
            oriented(15840, 12240, PageOrientation::Portrait),
            (12240, 15840)
        );
    }
}
