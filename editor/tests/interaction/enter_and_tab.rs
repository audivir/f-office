//! The rows "Enter, Tab and Shift+Tab" of the contract's edge-case table.

use f_office_editor::contract::{Alignment, BuiltInStyle, EditorCommand};
use gpui::TestAppContext;

use crate::support::{
    alignments, built, dispatch, document, open, paragraphs, place_caret, plain, secondary_key,
    selection, text, typed, word_key,
};

/// E13.
#[gpui::test]
fn enter_splits_paragraph_keeping_properties(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &document(&[("abcd", Alignment::Center)]));
    place_caret(&view, cx, 2);
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&view, cx), "ab\ncd");
    assert_eq!(selection(&view, cx), 3..3);
    assert_eq!(
        alignments(&view, cx),
        [Some(Alignment::Center), Some(Alignment::Center)]
    );
}

/// E15.
#[gpui::test]
fn enter_at_paragraph_start_inserts_above(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &document(&[("abcd", Alignment::Center)]));
    place_caret(&view, cx, 0);
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&view, cx), "\nabcd");
    assert_eq!(
        selection(&view, cx),
        1..1,
        "the caret stays before the text"
    );
    assert_eq!(
        alignments(&view, cx),
        [Some(Alignment::Center), Some(Alignment::Center)]
    );
}

/// E19.
#[gpui::test]
fn shift_enter_inserts_line_break(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["abcd"]));
    place_caret(&view, cx, 2);
    cx.simulate_keystrokes("shift-enter");
    let line_breaks = view.read_with(cx, |view, _| {
        let source = view.session().source();
        let paragraphs = source.paragraphs();
        assert_eq!(paragraphs.len(), 1, "the paragraph stays one paragraph");
        // The breaks (`w:br`) of the paragraph's runs that name no other kind than a line.
        let part = source.main();
        let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        part.children(paragraphs[0])
            .filter(|&run| part.is(run, w, "r"))
            .flat_map(|run| part.children(run))
            .filter(|&child| part.is(child, w, "br"))
            .filter(|&child| {
                part.attribute(child, Some(w), "type")
                    .is_none_or(|kind| kind == "textWrapping")
            })
            .count()
    });
    assert_eq!(line_breaks, 1);
    assert_eq!(selection(&view, cx), 3..3);
}

/// E20.
#[gpui::test]
fn ctrl_enter_inserts_page_break(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["abcd"]));
    place_caret(&view, cx, 2);
    cx.simulate_keystrokes(&secondary_key("secondary-enter"));
    let pages = view.read_with(cx, |view, _| view.viewport().page_count());
    assert_eq!(pages, 2, "the text after the break starts the next page");
}

/// E25.
#[gpui::test]
fn tab_inside_text_inserts_tab(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["abcd"]));
    place_caret(&view, cx, 2);
    cx.simulate_keystrokes("tab");
    assert_eq!(text(&view, cx), "ab\tcd");
    assert_eq!(selection(&view, cx), 3..3);
}

/// E14.
#[gpui::test]
fn enter_after_heading_uses_next_style(cx: &mut TestAppContext) {
    let docx = built(&[
        EditorCommand::ApplyStyle(BuiltInStyle::Heading(1)),
        typed("Head"),
    ]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 4);
    cx.simulate_keystrokes("enter");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(paragraphs.len(), 2);
    assert_eq!(paragraphs[0].1.style_id.as_deref(), Some("Heading1"));
    assert!(
        matches!(paragraphs[1].1.style_id.as_deref(), None | Some("Normal")),
        "the new paragraph is Normal, not {:?}",
        paragraphs[1].1.style_id
    );
}

/// E16.
#[gpui::test]
fn enter_in_list_item_adds_item(cx: &mut TestAppContext) {
    let docx = built(&[typed("one"), EditorCommand::ToggleNumberedList]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 3);
    cx.simulate_keystrokes("enter");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(paragraphs.len(), 2);
    assert!(paragraphs[0].1.num_id.is_some());
    assert_eq!(
        paragraphs[1].1.num_id, paragraphs[0].1.num_id,
        "the same list"
    );
    assert_eq!(
        paragraphs[1].1.num_level, paragraphs[0].1.num_level,
        "the same level"
    );
}

/// A list of the item `one` and an empty item, at level 1 or with `nested` at level 2.
fn item_and_empty_item(nested: bool) -> Vec<u8> {
    let mut commands = vec![
        typed("one"),
        EditorCommand::ToggleBulletedList,
        EditorCommand::SplitParagraph,
    ];
    if nested {
        commands.push(EditorCommand::IncreaseIndent);
    }
    built(&commands)
}

/// E17.
#[gpui::test]
fn enter_in_empty_list_item_ends_list(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &item_and_empty_item(false));
    assert!(paragraphs(&view, cx)[1].1.num_id.is_some(), "an empty item");
    place_caret(&view, cx, 4);
    cx.simulate_keystrokes("enter");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(paragraphs.len(), 2, "no new paragraph");
    assert_eq!(
        paragraphs[1].1.num_id, None,
        "the paragraph leaves the list"
    );
}

/// E18: Enter on an empty nested list item promotes one level first; a second Enter exits the list.
#[gpui::test]
fn enter_in_empty_nested_list_item(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &item_and_empty_item(true));
    assert_eq!(
        paragraphs(&view, cx)[1].1.num_level,
        Some(1),
        "a nested item"
    );
    place_caret(&view, cx, 4);
    cx.simulate_keystrokes("enter");
    let promoted = paragraphs(&view, cx);
    assert_eq!(promoted.len(), 2, "no new paragraph");
    assert!(
        promoted[1].1.num_id.is_some(),
        "still in the list after first Enter"
    );
    assert_eq!(
        promoted[1].1.num_level.unwrap_or(0),
        0,
        "first Enter promotes one level"
    );
    cx.simulate_keystrokes("enter");
    let exited = paragraphs(&view, cx);
    assert_eq!(exited.len(), 2, "no new paragraph");
    assert_eq!(
        exited[1].1.num_id, None,
        "second Enter at level 0 leaves the list"
    );
}

/// E21.
#[gpui::test]
fn tab_at_list_item_start_demotes(cx: &mut TestAppContext) {
    let docx = built(&[
        typed("one"),
        EditorCommand::SplitParagraph,
        typed("two"),
        EditorCommand::SelectAll,
        EditorCommand::ToggleBulletedList,
    ]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 4);
    cx.simulate_keystrokes("tab");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(paragraphs[1].0, "two", "no tab character");
    assert_eq!(paragraphs[1].1.num_level, Some(1), "one level down");
}

/// E23.
#[gpui::test]
fn shift_tab_at_list_item_start_promotes(cx: &mut TestAppContext) {
    let docx = built(&[
        typed("one"),
        EditorCommand::ToggleBulletedList,
        EditorCommand::SplitParagraph,
        EditorCommand::IncreaseIndent,
        typed("two"),
    ]);
    let (view, cx) = open(cx, &docx);
    assert_eq!(
        paragraphs(&view, cx)[1].1.num_level,
        Some(1),
        "a nested item"
    );
    place_caret(&view, cx, 4);
    cx.simulate_keystrokes("shift-tab");
    let paragraphs = paragraphs(&view, cx);
    assert!(paragraphs[1].1.num_id.is_some(), "still an item");
    assert_eq!(paragraphs[1].1.num_level.unwrap_or(0), 0, "one level up");
}

/// E24: Shift+Tab at a top-level list item exits the list.
#[gpui::test]
fn shift_tab_at_top_level_list_item(cx: &mut TestAppContext) {
    let docx = built(&[typed("one"), EditorCommand::ToggleBulletedList]);
    let (view, cx) = open(cx, &docx);
    place_caret(&view, cx, 0);
    cx.simulate_keystrokes("shift-tab");
    let after = paragraphs(&view, cx);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].0, "one");
    assert_eq!(
        after[0].1.num_id, None,
        "Shift+Tab at level 0 leaves the list"
    );
}

/// E26.
#[gpui::test]
fn tab_at_paragraph_start_sets_first_line_indent(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["one"]));
    place_caret(&view, cx, 0);
    cx.simulate_keystrokes("tab");
    let paragraphs = paragraphs(&view, cx);
    assert_eq!(paragraphs[0].0, "one", "not a tab character");
    assert_eq!(
        paragraphs[0].1.indent_first_line_twips,
        Some(720),
        "one default tab stop"
    );
}

#[gpui::test]
fn column_break_horizontal_line_columns_and_paint_format_interaction(cx: &mut TestAppContext) {
    use f_office_editor::contract::{Alignment, TriState};
    use gpui::Modifiers;

    let (view, cx) = open(cx, &plain(&["First para", "Second para"]));

    // 1. Ctrl+Shift+Enter (Cmd+Shift+Enter on macOS) inserts a column break and lays out cleanly.
    place_caret(&view, cx, 5);
    cx.simulate_keystrokes(&secondary_key("secondary-shift-enter"));
    let bytes = view.read_with(cx, |view, _| view.doc().session().to_docx_bytes().unwrap());
    let pkg = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let doc_xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    assert!(doc_xml.contains(r#"<w:br w:type="column"/>"#));

    // 2. Format > Columns (2 -> 3 -> 1) triggers structural relayout and undo cleanly.
    view.update(cx, |view, cx| {
        view.dispatch(EditorCommand::SetColumns(2), cx).unwrap();
    });
    assert_eq!(
        view.read_with(cx, |view, _| {
            let session = view.doc().session();
            session
                .source()
                .page_setup(session.selection().focus)
                .columns
        }),
        2
    );
    view.update(cx, |view, cx| {
        view.dispatch(EditorCommand::SetColumns(3), cx).unwrap();
        view.dispatch(EditorCommand::Undo, cx).unwrap();
    });
    assert_eq!(
        view.read_with(cx, |view, _| {
            let session = view.doc().session();
            session
                .source()
                .page_setup(session.selection().focus)
                .columns
        }),
        2
    );
    view.update(cx, |view, cx| {
        view.dispatch(EditorCommand::SetColumns(1), cx).unwrap();
    });

    // 3. InsertHorizontalLine adds horizontal rule paragraph and lays out live.
    let before_blocks = view.read_with(cx, |view, _| view.doc().source().paragraphs().len());
    view.update(cx, |view, cx| {
        view.dispatch(EditorCommand::InsertHorizontalLine, cx)
            .unwrap();
    });
    assert!(view.read_with(cx, |view, _| view.doc().source().paragraphs().len()) > before_blocks);

    // 4. Format Painter one-shot mode: Escape cancels without editing; clicking applies & disarms.
    let (view, cx) = open(cx, &plain(&["BoldTitle", "PlainTarget"]));
    view.update(cx, |view, cx| {
        view.set_selection(0, 9, cx);
        view.dispatch(EditorCommand::ToggleBold, cx).unwrap();
        view.dispatch(EditorCommand::Align(Alignment::Center), cx)
            .unwrap();
        view.dispatch(EditorCommand::TogglePaintFormat, cx).unwrap();
    });
    assert!(view.read_with(cx, |view, _| {
        view.doc().session().view_state().paint_format_active
    }));
    cx.simulate_keystrokes("escape");
    assert!(!view.read_with(cx, |view, _| {
        view.doc().session().view_state().paint_format_active
    }));

    // Re-arm and click inside "PlainTarget" -> paints bold + center alignment and disarms.
    view.update(cx, |view, cx| {
        view.dispatch(EditorCommand::TogglePaintFormat, cx).unwrap();
    });
    let on_target = crate::support::character_point(&view, cx, 13);
    cx.simulate_click(on_target, Modifiers::none());
    assert!(!view.read_with(cx, |view, _| {
        view.doc().session().view_state().paint_format_active
    }));
    let fmt = view.read_with(cx, |view, _| view.selection_format());
    assert_eq!(fmt.bold, TriState::On);
    assert_eq!(fmt.alignment, Some(Alignment::Center));

    // One Undo restores PlainTarget cleanly.
    view.update(cx, |view, cx| {
        view.dispatch(EditorCommand::Undo, cx).unwrap();
    });
    let undone = view.read_with(cx, |view, _| view.selection_format());
    assert_eq!(undone.bold, TriState::Off);
    assert_eq!(undone.alignment, Some(Alignment::Start));
}

/// Tab in a table cell selects the next cell's contents and Shift+Tab the previous cell's, as in
/// Word; Tab in the last cell adds a row, a copy of the last, and moves into its first cell in
/// one undo step.
#[gpui::test]
fn tab_moves_through_table_cells_and_adds_a_row_after_the_last(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &plain(&["After"]));
    place_caret(&view, cx, 0);
    dispatch(&view, cx, EditorCommand::InsertTable { rows: 2, cols: 2 });
    cx.simulate_input("A1");
    cx.simulate_keystrokes("tab");
    assert_eq!(
        selection(&view, cx),
        3..3,
        "the caret in the empty cell (0, 1)"
    );
    cx.simulate_input("B1");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(
        selection(&view, cx),
        0..2,
        "Shift+Tab selects the contents of cell (0, 0)"
    );
    cx.simulate_keystrokes("tab");
    assert_eq!(
        selection(&view, cx),
        3..5,
        "Tab selects the contents of cell (0, 1)"
    );
    cx.simulate_keystrokes("tab tab");
    assert_eq!(selection(&view, cx), 7..7, "the caret in the last cell");

    cx.simulate_keystrokes("tab");
    let (layout_error, laid_out_paragraphs) = view.read_with(cx, |view, _| {
        (
            view.doc().layout_error().map(str::to_owned),
            view.doc().story_text(f_office::TextStory::Body).len(),
        )
    });
    assert_eq!(
        (
            text(&view, cx),
            selection(&view, cx),
            layout_error,
            laid_out_paragraphs
        ),
        ("A1\nB1\n\n\n\n\nAfter".to_owned(), 8..8, None, 7),
        "a third row, with the caret in its first cell"
    );
    cx.simulate_input("C1");
    cx.simulate_keystrokes(&word_key("word-tab"));
    assert_eq!(
        text(&view, cx),
        "A1\nB1\n\n\nC1\t\n\nAfter",
        "Ctrl+Tab types a tab character in a cell, as in Word"
    );

    for _ in 0..3 {
        dispatch(&view, cx, EditorCommand::Undo);
    }
    assert_eq!(
        (text(&view, cx), selection(&view, cx)),
        ("A1\nB1\n\n\nAfter".to_owned(), 7..7),
        "after the tab and the typing, one Undo takes the row away and gives back the caret in the last cell"
    );
}
