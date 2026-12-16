//! The editor page menu: a right click inside the selection keeps it and elsewhere places the
//! caret, and the menu that opens at the pointer runs its items at the selection, chosen here
//! with the menu's own keys.

use std::cell::RefCell;
use std::rc::Rc;

use f_office_editor::contract::{EditorCommand, HostAction, UiDialog};
use f_office_editor::view::{EditorView, PageMenuItem};
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext};

use crate::support::{
    bold_runs, caret_point, character_point, dispatch, linked, open, place_caret, plain, select,
    selection, text,
};

/// A right click at `at`, a press and a release of the secondary button, which opens the menu.
fn right_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

/// Chooses the item named `label` of the open menu with its keys: Down to each enabled item up
/// to it, which skips the disabled ones, and Enter.
fn choose(view: &Entity<EditorView>, cx: &mut VisualTestContext, label: &str) {
    let enabled: Vec<&'static str> = view.read_with(cx, |view, _| {
        view.page_menu()
            .into_iter()
            .flatten()
            .filter(|&(_, enabled)| enabled)
            .map(|(item, _)| item.label())
            .collect()
    });
    let downs = 1 + enabled
        .iter()
        .position(|&item| item == label)
        .unwrap_or_else(|| panic!("{label} is enabled in {enabled:?}"));
    cx.simulate_keystrokes(&vec!["down"; downs].join(" "));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

/// The labels of the menu's items, a group to a line, with the disabled ones in brackets.
fn labels(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |view, _| {
        view.page_menu()
            .into_iter()
            .map(|group| {
                group
                    .iter()
                    .map(|(item, enabled)| {
                        if *enabled {
                            item.label().to_owned()
                        } else {
                            format!("[{}]", item.label())
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .collect()
    })
}

/// The clipboard's plain text.
fn clipboard_text(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui::test]
fn a_right_click_inside_the_selection_keeps_it(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    let on_two = character_point(&view, cx, 5);
    select(&view, cx, 4, 7);
    right_click(cx, on_two);
    assert_eq!(selection(&view, cx), 4..7, "the selection stays");
    assert_eq!(
        labels(&view, cx),
        [
            "Cut, Copy, Paste, Paste without formatting, Delete",
            "Insert link",
            "Clear formatting"
        ]
    );
    cx.simulate_keystrokes("escape");
    cx.simulate_input("x");
    assert_eq!(
        text(&view, cx),
        "one x three",
        "Escape closes the menu and gives the page the keys again"
    );
}

#[gpui::test]
fn a_right_click_outside_the_selection_places_the_caret(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two three"]));
    let before_three = caret_point(&view, cx, 8);
    select(&view, cx, 0, 3);
    right_click(cx, before_three);
    assert_eq!(selection(&view, cx), 8..8, "the caret at the click");
    assert_eq!(
        labels(&view, cx),
        [
            "[Cut], [Copy], Paste, Paste without formatting",
            "Insert link",
            "Clear formatting"
        ],
        "no selection to cut or copy"
    );
}

#[gpui::test]
fn cut_copy_and_paste_from_the_page_menu(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two", "end"]));
    let on_two = character_point(&view, cx, 5);
    let after_end = caret_point(&view, cx, 11);
    let on_one = character_point(&view, cx, 1);

    select(&view, cx, 4, 7);
    right_click(cx, on_two);
    choose(&view, cx, "Cut");
    assert_eq!(text(&view, cx), "one \nend");
    assert_eq!(clipboard_text(cx).as_deref(), Some("two"));

    right_click(cx, after_end);
    choose(&view, cx, "Paste");
    assert_eq!(text(&view, cx), "one \nendtwo");

    select(&view, cx, 0, 3);
    right_click(cx, on_one);
    choose(&view, cx, "Copy");
    assert_eq!(clipboard_text(cx).as_deref(), Some("one"));
    assert_eq!(text(&view, cx), "one \nendtwo", "a copy changes nothing");
}

#[gpui::test]
fn paste_without_formatting_and_clear_formatting_from_the_page_menu(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one two", "end"]));
    let on_two = character_point(&view, cx, 5);
    let after_end = caret_point(&view, cx, 11);
    select(&view, cx, 4, 7);
    dispatch(&view, cx, EditorCommand::ToggleBold);
    dispatch(&view, cx, EditorCommand::Copy);
    assert_eq!(bold_runs(&view, cx), ["two"]);

    right_click(cx, after_end);
    choose(&view, cx, "Paste without formatting");
    assert_eq!(text(&view, cx), "one two\nendtwo");
    assert_eq!(bold_runs(&view, cx), ["two"], "the pasted text is plain");

    select(&view, cx, 4, 7);
    right_click(cx, on_two);
    choose(&view, cx, "Clear formatting");
    assert!(bold_runs(&view, cx).is_empty(), "the bold went");
    assert_eq!(selection(&view, cx), 4..7);
}

#[gpui::test]
fn the_page_menu_over_a_link_opens_copies_and_removes_it(cx: &mut TestAppContext) {
    let (view, cx) = open(
        cx,
        &linked("see example here", 4..11, "https://example.com/"),
    );
    let opened = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&opened);
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, action: &HostAction, _| {
            sink.borrow_mut().push(action.clone());
        })
        .detach();
    });
    let on_link = caret_point(&view, cx, 6);

    right_click(cx, on_link);
    assert_eq!(selection(&view, cx), 6..6, "the caret in the link");
    assert_eq!(
        labels(&view, cx),
        [
            "[Cut], [Copy], Paste, Paste without formatting",
            "Open link, Copy link, Edit link, Remove link",
            "Clear formatting"
        ]
    );
    choose(&view, cx, "Open link");
    assert_eq!(
        *opened.borrow(),
        [HostAction::OpenUrl {
            url: "https://example.com/".to_owned()
        }]
    );

    right_click(cx, on_link);
    choose(&view, cx, "Copy link");
    assert_eq!(clipboard_text(cx).as_deref(), Some("https://example.com/"));

    right_click(cx, on_link);
    choose(&view, cx, "Remove link");
    let items = view.read_with(cx, |view, _| view.page_menu());
    assert!(
        items
            .iter()
            .flatten()
            .any(|(item, _)| *item == PageMenuItem::InsertLink),
        "the caret is in no link now"
    );
    assert_eq!(text(&view, cx), "see example here", "the text stays");
}

/// In a table cell the menu adds the table's inserts and deletes, which change the rows, the
/// columns and the table at the caret's cell, each in one undo step.
#[gpui::test]
fn the_page_menu_in_a_table_cell_inserts_and_deletes_rows_columns_and_the_table(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, &plain(&["After"]));
    place_caret(&view, cx, 0);
    dispatch(&view, cx, EditorCommand::InsertTable { rows: 2, cols: 2 });
    cx.simulate_input("A1");
    let on_a1 = character_point(&view, cx, 0);
    right_click(cx, on_a1);
    assert_eq!(
        labels(&view, cx),
        [
            "[Cut], [Copy], Paste, Paste without formatting",
            "Insert link",
            "Insert row above, Insert row below, Insert column left, Insert column right",
            "Delete row, Delete column, Delete table",
            "Table properties",
            "Clear formatting"
        ]
    );
    choose(&view, cx, "Insert row below");
    assert_eq!(
        (text(&view, cx), selection(&view, cx)),
        ("A1\n\n\n\n\n\nAfter".to_owned(), 4..4),
        "a row below, with the caret in its cell below A1"
    );
    let on_a1 = character_point(&view, cx, 0);
    right_click(cx, on_a1);
    choose(&view, cx, "Insert column right");
    assert_eq!(
        (text(&view, cx), selection(&view, cx)),
        ("A1\n\n\n\n\n\n\n\n\nAfter".to_owned(), 3..3),
        "a column right of A1, with the caret in its first cell"
    );
    let on_a1 = character_point(&view, cx, 0);
    right_click(cx, on_a1);
    choose(&view, cx, "Delete column");
    assert_eq!(
        (text(&view, cx), selection(&view, cx)),
        ("\n\n\n\n\n\nAfter".to_owned(), 0..0),
        "A1's column goes"
    );
    let in_first_cell = caret_point(&view, cx, 0);
    right_click(cx, in_first_cell);
    choose(&view, cx, "Delete table");
    assert_eq!(
        (text(&view, cx), selection(&view, cx)),
        ("After".to_owned(), 0..0)
    );

    let on_after = character_point(&view, cx, 0);
    right_click(cx, on_after);
    assert_eq!(
        labels(&view, cx),
        [
            "[Cut], [Copy], Paste, Paste without formatting",
            "Insert link",
            "Clear formatting"
        ],
        "no table items outside a table"
    );
    cx.simulate_keystrokes("escape");
    let mut undone = Vec::new();
    for _ in 0..4 {
        dispatch(&view, cx, EditorCommand::Undo);
        undone.push(text(&view, cx));
    }
    assert_eq!(
        undone,
        [
            "\n\n\n\n\n\nAfter",
            "A1\n\n\n\n\n\n\n\n\nAfter",
            "A1\n\n\n\n\n\nAfter",
            "A1\n\n\n\nAfter"
        ]
    );
}

/// In a table cell the menu's Table properties opens the dialog of the cell size.
#[gpui::test]
fn the_page_menu_in_a_table_cell_opens_table_properties(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["After"]));
    place_caret(&view, cx, 0);
    dispatch(&view, cx, EditorCommand::InsertTable { rows: 2, cols: 2 });
    let in_first_cell = caret_point(&view, cx, 0);
    right_click(cx, in_first_cell);
    choose(&view, cx, "Table properties");
    let dialog = view.read_with(cx, |view, _| view.session().view_state().active_dialog);
    assert_eq!(dialog, Some(UiDialog::TableProperties));
}
