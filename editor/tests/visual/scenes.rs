//! The scenes of the visual tests: scripted states of the editor view, each a document that the
//! edit session builds and what the person does to it before the picture.

use f_office_editor::contract::{BuiltInStyle, EditorCommand, FindQuery, ThemeMode, ZoomLevel};
use f_office_editor::theme;
use f_office_editor::view::EditorView;
use gpui::{Context, EntityInputHandler as _, Window, WindowAppearance};

use crate::documents::{built, typed};

/// A scripted state of the editor view.
pub struct Scene {
    /// The scene's name, which also names its golden image.
    pub name: &'static str,
    /// What the scene shows, in a few words, for the contact sheet.
    pub shows: &'static str,
    /// The scene's document.
    pub document: fn() -> Vec<u8>,
    /// What the person does to the editor of the document once its pages are drawn.
    pub act: fn(&mut EditorView, &mut Window, &mut Context<EditorView>),
    /// Whether the person then right-clicks in the middle of the selection's first box, or on
    /// the caret, which opens the editor page menu.
    pub menu: bool,
}

/// The paragraphs of the text scenes.
const TEXT: [&str; 3] = [
    "The quick brown fox jumps over the lazy dog.",
    "Pack my box with five dozen liquor jugs.",
    "How vexingly quick daft zebras jump!",
];

/// The paragraphs of [`TEXT`], built through the edit session.
fn text() -> Vec<u8> {
    let mut commands = Vec::new();
    for (index, paragraph) in TEXT.iter().enumerate() {
        if index > 0 {
            commands.push(EditorCommand::SplitParagraph);
        }
        commands.push(typed(paragraph));
    }
    built(&commands)
}

/// The byte offset of `at` in paragraph `paragraph` of [`TEXT`], in the body text whose
/// paragraphs end with a line end.
fn offset(paragraph: usize, at: usize) -> usize {
    TEXT[..paragraph]
        .iter()
        .map(|text| text.len() + 1)
        .sum::<usize>()
        + at
}

/// The names of the scenes of [`all`] whose pages show their drawings with nothing over them
/// but the caret: text at 100%, 150% and 50%, and a heading and a list.
const DRAWN: [&str; 4] = [
    "caret-in-text",
    "heading-and-list",
    "zoom-150",
    "two-pages-at-50",
];

/// The scenes whose pages show their drawings with nothing over them but the caret: those of
/// [`DRAWN`], and a letter typed into a drawn page, which redraws the rows of its line and keeps
/// the other rows of the page as crops of the earlier drawing's strips.
pub fn drawn() -> Vec<Scene> {
    let typed_letter = Scene {
        name: "typed-letter",
        shows: "A letter typed inside a word of a drawn page",
        document: text,
        act: |view, window, cx| {
            view.set_selection(offset(1, 9), offset(1, 9), cx);
            view.replace_text_in_range(None, "x", window, cx);
        },
        menu: false,
    };
    all()
        .into_iter()
        .filter(|scene| DRAWN.contains(&scene.name))
        .chain([typed_letter])
        .collect()
}

/// Every scene, in the order of the contact sheet.
pub fn all() -> Vec<Scene> {
    vec![
        Scene {
            name: "blank-page",
            shows: "A blank document, the caret at its start",
            document: || built(&[]),
            act: |_, _, _| {},
            menu: false,
        },
        Scene {
            name: "caret-in-text",
            shows: "The caret inside a word",
            document: text,
            act: |view, _, cx| view.set_selection(offset(0, 10), offset(0, 10), cx),
            menu: false,
        },
        Scene {
            name: "selection-across-paragraphs",
            shows: "A selection from the first paragraph into the third",
            document: text,
            act: |view, _, cx| view.set_selection(offset(0, 4), offset(2, 12), cx),
            menu: false,
        },
        Scene {
            name: "input-method-composition",
            shows: "Japanese text in composition, underlined, at the caret",
            document: || built(&[typed("Type here: ")]),
            act: |view, window, cx| {
                view.set_selection(11, 11, cx);
                view.replace_and_mark_text_in_range(None, "にほんご", None, window, cx);
            },
            menu: false,
        },
        Scene {
            name: "heading-and-list",
            shows: "A Heading 1 and a bulleted list, the caret in the second item",
            document: || {
                built(&[
                    EditorCommand::ApplyStyle(BuiltInStyle::Heading(1)),
                    typed("Shopping"),
                    EditorCommand::SplitParagraph,
                    typed("Bread"),
                    EditorCommand::ToggleBulletedList,
                    EditorCommand::SplitParagraph,
                    typed("Milk"),
                    EditorCommand::SplitParagraph,
                    typed("Apples"),
                ])
            },
            act: |view, _, cx| view.set_selection(17, 17, cx),
            menu: false,
        },
        Scene {
            name: "zoom-150",
            shows: "The text at 150% zoom, the caret inside a word",
            document: text,
            act: |view, _, cx| {
                view.set_zoom(ZoomLevel::Percent(150), cx);
                view.set_selection(offset(1, 9), offset(1, 9), cx);
            },
            menu: false,
        },
        Scene {
            name: "find-matches",
            shows: "Every match of \"qu\" marked, the second one current and selected",
            document: text,
            act: |view, _, cx| {
                let query = FindQuery::new("qu".to_owned());
                for command in [EditorCommand::SetFindQuery(query), EditorCommand::FindNext] {
                    view.dispatch(command, cx).expect("the session finds");
                }
            },
            menu: false,
        },
        Scene {
            name: "dark-theme",
            shows: "The dark theme: a dark desk around white paper",
            document: text,
            act: |view, _, cx| {
                theme::apply(ThemeMode::Dark, WindowAppearance::Light, cx);
                view.set_selection(offset(0, 10), offset(0, 10), cx);
            },
            menu: false,
        },
        Scene {
            name: "two-pages-at-50",
            shows: "Two pages at 50% zoom, a page break between them",
            document: || {
                built(&[
                    typed("The first page."),
                    EditorCommand::InsertPageBreak,
                    typed("The second page."),
                ])
            },
            act: |view, _, cx| view.set_zoom(ZoomLevel::Percent(50), cx),
            menu: false,
        },
        Scene {
            name: "page-menu",
            shows: "A right click on a selected word: the page menu at the pointer",
            document: text,
            act: |view, _, cx| view.set_selection(offset(0, 4), offset(0, 9), cx),
            menu: true,
        },
    ]
}
