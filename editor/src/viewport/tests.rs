//! The redraw plans of the viewport on edits that change more of a page than a band: Enter,
//! Backspace at the start of a paragraph, a line that wraps, and the pages whose background, page
//! border or size keeps their rows from moving. Each page that the viewport draws again by its
//! plan is the page drawn whole, byte for byte across the borders of its strips, except in rows
//! that moved by whole rows, which may differ by one level of a color channel. The tests give
//! the raster
//! worker's engine the viewport's raster requests, and the viewport the responses, on the test's
//! own thread.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use f_office_docs::Zoom;
use f_office_docx::blank::{BlankDocument, PageSize};
use f_office_opc::{Limits, write_new_package};
use f_office_raster::{RasterRequest, RasterResponse, RasterWorkerEngine};

use super::{STRIP_ROWS, Viewport};
use crate::contract::{
    Affinity, EditPosition, EditorCommand, NodeKey, PageOrientation, PageSetup, Selection,
};
use crate::doc::{DocSession, TAIL_SLICE_BUDGET, load_native_system_fonts};
use crate::perf::{DrawMode, DrawPlace, DrawTiming};

thread_local! {
    /// The raster worker's engine of the viewports of the test that runs on this thread.
    static ENGINE: RefCell<RasterWorkerEngine> = RefCell::new(RasterWorkerEngine::new());
}

/// Lines of exactly 12 pt, which are 32 rows of a drawing at 192 dpi.
pub(super) const EXACT: &str = r#"w:line="240" w:lineRule="exact""#;

/// Single lines of the font's own height, which is no whole number of rows at 192 dpi.
const SINGLE: &str = r#"w:line="240" w:lineRule="auto""#;

/// The rows that one line of [`EXACT`] spacing takes in a drawing at 192 dpi, at 100% on a screen
/// of 2 device pixels per CSS pixel.
const EXACT_LINE_ROWS: i64 = 32;

/// What a test document has besides its paragraphs.
#[derive(Clone, Copy)]
pub(super) enum Extra {
    None,
    /// A light page color, which Word shows on the screen.
    Background,
    /// A single line around the page.
    PageBorder,
}

/// A paragraph of `text` in 11 pt Liberation Sans, with no space before or after it and the line
/// spacing `spacing`.
fn paragraph(spacing: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {spacing}/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Liberation Sans" w:hAnsi="Liberation Sans"/><w:sz w:val="22"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    )
}

/// `count` paragraphs of one line each, with the line spacing `spacing`.
pub(super) fn lines(spacing: &str, count: usize) -> String {
    (0..count)
        .map(|index| {
            paragraph(
                spacing,
                &format!("Line {index:02}: the quick brown fox jumps."),
            )
        })
        .collect()
}

/// The part `xml` named `name` of a blank US Letter document whose body is `body`, with `extra`.
fn part(name: &str, xml: String, body: &str, extra: Extra) -> String {
    match (name, extra) {
        ("word/document.xml", Extra::Background) => xml.replacen("<w:p/>", body, 1).replacen(
            "<w:body>",
            r#"<w:background w:color="DDEEFF"/><w:body>"#,
            1,
        ),
        ("word/document.xml", Extra::PageBorder) => {
            let side = |side: &str| {
                format!(r#"<w:{side} w:val="single" w:sz="8" w:space="24" w:color="000000"/>"#)
            };
            let borders: String = ["top", "left", "bottom", "right"].map(side).concat();
            xml.replacen("<w:p/>", body, 1).replacen(
                "<w:cols ",
                &format!(r#"<w:pgBorders w:offsetFrom="page">{borders}</w:pgBorders><w:cols "#),
                1,
            )
        }
        ("word/document.xml", Extra::None) => xml.replacen("<w:p/>", body, 1),
        ("word/settings.xml", Extra::Background) => xml.replacen(
            r#"<w:zoom w:percent="100"/>"#,
            r#"<w:zoom w:percent="100"/><w:displayBackgroundShape/>"#,
            1,
        ),
        _ => xml,
    }
}

/// An edit session of a document of `body` with `extra`, and its viewport at 100% in a window of
/// 1280 by 800 CSS pixels of 2 device pixels each, with the pages that it shows drawn.
pub(super) fn open(body: &str, extra: Extra) -> (DocSession, Viewport) {
    open_parts(blank_parts(body, extra))
}

/// The parts of a blank US Letter document whose body is `body`, with `extra`.
fn blank_parts(body: &str, extra: Extra) -> Vec<(&'static str, String)> {
    let mut blank = BlankDocument::default();
    blank.page = PageSize::Letter;
    blank
        .parts()
        .expect("the blank document's parts")
        .into_iter()
        .map(|(name, xml)| (name, part(name, xml, body, extra)))
        .collect()
}

/// An edit session of the document of `parts`, and its viewport, as [`open`] gives them.
fn open_parts(parts: Vec<(&str, String)>) -> (DocSession, Viewport) {
    open_parts_with(parts, None)
}

/// An edit session of the document of `parts` whose layout opens in steps through the page after
/// `first_shown_page` where it can, or whole for `None`, and its viewport, as [`open`] gives
/// them.
fn open_parts_with(
    parts: Vec<(&str, String)>,
    first_shown_page: Option<usize>,
) -> (DocSession, Viewport) {
    let parts: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_bytes()))
        .collect();
    let docx = write_new_package(&parts, &Limits::default()).expect("a DOCX file");
    let (fonts, face_count) = load_native_system_fonts();
    let mut doc = DocSession::open_docx_bytes(fonts, face_count, &docx, first_shown_page)
        .expect("the file opens");
    let mut viewport = Viewport::open(&mut doc);
    viewport.resize(1280.0, 800.0, 2.0);
    draw_all(&mut doc, &mut viewport);
    (doc, viewport)
}

/// The response of the test thread's raster worker's engine to `request`.
pub(super) fn execute(request: RasterRequest) -> RasterResponse {
    ENGINE.with_borrow_mut(|engine| engine.execute(request, &|| Duration::ZERO))
}

/// Gives the test thread's engine the viewport's next raster requests and the viewport their
/// responses, as the view does with GPUI's background executor; returns the number of requests.
pub(super) fn draw_next(doc: &DocSession, viewport: &mut Viewport) -> usize {
    let requests = viewport.next_raster_requests(doc);
    let count = requests.len();
    for request in requests {
        viewport.take_raster_response(execute(request), 0.0);
    }
    count
}

/// Draws the viewport's pages, as the view does, until the core asks for no more.
pub(super) fn draw_all(doc: &mut DocSession, viewport: &mut Viewport) {
    for _ in 0..16 {
        if draw_next(doc, viewport) == 0 {
            return;
        }
        assert_eq!(viewport.draw_error(), None, "the page is drawn");
        drop(viewport.drawings_mut().take_retired());
        viewport.update();
    }
}

/// The blocks of the body, its paragraphs and tables in their order: a paragraph by its
/// element, a table as none.
pub(super) fn body_blocks(doc: &DocSession) -> Vec<Option<NodeKey>> {
    let source = doc.source();
    let part = source.main();
    let mut blocks = Vec::new();
    let mut last_table = None;
    for paragraph in source.paragraphs() {
        match source.cell_of(paragraph) {
            None => {
                last_table = None;
                blocks.push(Some(paragraph));
            }
            Some(cell) => {
                let table = part.parent(cell).and_then(|row| part.parent(row));
                if table != last_table {
                    last_table = table;
                    blocks.push(None);
                }
            }
        }
    }
    blocks
}

/// The paragraph that is the body's block `block`.
pub(super) fn body_paragraph(doc: &DocSession, block: usize) -> NodeKey {
    body_blocks(doc)[block].expect("the block is a paragraph")
}

/// The place at byte `offset` of the paragraph `paragraph`.
pub(super) const fn at(paragraph: NodeKey, offset: usize) -> EditPosition {
    EditPosition::new(paragraph, offset, Affinity::After)
}

/// Puts the caret at byte `offset` of the body's block `block`.
pub(super) fn caret_at(doc: &mut DocSession, viewport: &mut Viewport, block: usize, offset: usize) {
    let paragraph = body_paragraph(doc, block);
    doc.dispatch(EditorCommand::SetSelection(Selection::caret(at(
        paragraph, offset,
    ))))
    .expect("the caret moves");
    viewport.sync(doc);
}

/// Runs `command` as the view runs an edit: the layout, the patches drawn at once in the frame of
/// the edit, then the raster worker. Returns the timing of the drawing of the first page that it
/// made, which must be the page drawn whole: byte for byte, or within one level of a color
/// channel where its rows moved.
fn edit(doc: &mut DocSession, viewport: &mut Viewport, command: EditorCommand) -> DrawTiming {
    let before = viewport.draw_timings().len();
    doc.dispatch(command).expect("the edit");
    assert!(viewport.sync(doc), "a layout ran");
    viewport.draw_changed_bands(doc);
    draw_all(doc, viewport);
    let timing = viewport
        .draw_timings()
        .iter()
        .skip(before)
        .find(|timing| timing.page == 0 && timing.mode != DrawMode::Preview)
        .copied()
        .expect("the edit draws the first page again");
    let largest = largest_difference(doc, viewport);
    let allowed = u8::from(timing.shift_rows != 0);
    assert!(
        largest <= allowed,
        "the drawing is the whole page within {allowed} levels, not {largest}: {timing:?}"
    );
    timing
}

/// The largest difference of one color channel between the viewport's drawing of the first page,
/// BGRA, and the page drawn whole, RGBA.
pub(super) fn largest_difference(doc: &DocSession, viewport: &Viewport) -> u8 {
    largest_difference_on(doc, viewport, 0)
}

/// The largest difference of one color channel between the viewport's drawing of page `index`,
/// BGRA, and the page drawn whole, RGBA.
fn largest_difference_on(doc: &DocSession, viewport: &Viewport, index: usize) -> u8 {
    let drawing = viewport
        .drawings()
        .drawing(index)
        .expect("a drawing of the page");
    let page = doc.engine_page(index).expect("the page");
    let whole = f_office_raster::render_page(page, doc.fonts(), drawing.dpi())
        .expect("the page is drawn whole")
        .value;
    let held = drawing.strips().pixels().expect("the drawing's pixels");
    assert_eq!(
        held.len(),
        whole.data().len(),
        "the drawing has the page's size"
    );
    held.as_chunks::<4>()
        .0
        .iter()
        .zip(whole.data().as_chunks::<4>().0)
        .flat_map(|(bgra, rgba)| {
            [2, 1, 0, 3]
                .into_iter()
                .zip(rgba)
                .map(|(channel, value)| bgra[channel].abs_diff(*value))
        })
        .max()
        .unwrap_or(0)
}

/// The BGRA pixel at the top left corner of the viewport's drawing of the first page.
fn corner(viewport: &Viewport) -> [u8; 4] {
    let drawing = viewport
        .drawings()
        .drawing(0)
        .expect("a drawing of the page");
    let row = drawing.strips().row(0).expect("the drawing's first row");
    row.as_chunks::<4>().0[0]
}

#[test]
fn enter_moves_the_lines_below_by_whole_rows_and_backspace_moves_them_back() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 40), Extra::None);
    caret_at(&mut doc, &mut viewport, 5, 10);

    let enter = edit(&mut doc, &mut viewport, EditorCommand::SplitParagraph);
    assert_eq!(enter.mode, DrawMode::ShiftBlit, "{enter:?}");
    assert_eq!(enter.shift_rows, EXACT_LINE_ROWS, "{enter:?}");
    assert_eq!(
        enter.place,
        DrawPlace::InFrame,
        "few rows are drawn at once: {enter:?}"
    );
    assert!(enter.drawn_rows * 8 < enter.kept_rows, "{enter:?}");
    assert!(
        enter.regions <= 2,
        "the new line's rows, the moved rows kept as crops: {enter:?}"
    );

    let backspace = edit(&mut doc, &mut viewport, EditorCommand::DeleteBackward);
    assert_eq!(backspace.mode, DrawMode::ShiftBlit, "{backspace:?}");
    assert_eq!(backspace.shift_rows, -EXACT_LINE_ROWS, "{backspace:?}");
    assert_eq!(backspace.place, DrawPlace::InFrame, "{backspace:?}");
}

#[test]
fn a_line_that_wraps_moves_the_lines_below_by_one_line() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 30), Extra::None);
    let end = "Line 07: the quick brown fox jumps.".len();
    caret_at(&mut doc, &mut viewport, 7, end);
    let tail = " Then it runs on with more words until the line has to wrap to the next one.";
    let wrap = edit(
        &mut doc,
        &mut viewport,
        EditorCommand::InsertText(tail.to_owned()),
    );
    assert_eq!(wrap.mode, DrawMode::ShiftBlit, "{wrap:?}");
    assert_eq!(wrap.shift_rows, EXACT_LINE_ROWS, "{wrap:?}");
}

#[test]
fn lines_of_no_whole_rows_keep_the_rows_above_the_edit_and_draw_the_rest() {
    let (mut doc, mut viewport) = open(&lines(SINGLE, 40), Extra::None);
    caret_at(&mut doc, &mut viewport, 20, 10);
    let enter = edit(&mut doc, &mut viewport, EditorCommand::SplitParagraph);
    assert_eq!(enter.mode, DrawMode::ShiftBlit, "{enter:?}");
    assert_eq!(enter.shift_rows, 0, "{enter:?}");
    assert!(enter.kept_rows > 0, "{enter:?}");
}

#[test]
fn a_background_or_page_border_under_the_lines_keeps_them_from_moving() {
    for extra in [Extra::Background, Extra::PageBorder] {
        let (mut doc, mut viewport) = open(&lines(EXACT, 40), extra);
        if matches!(extra, Extra::Background) {
            assert_ne!(corner(&viewport), [255; 4], "the page color is drawn");
        }
        caret_at(&mut doc, &mut viewport, 20, 10);
        let enter = edit(&mut doc, &mut viewport, EditorCommand::SplitParagraph);
        assert_eq!(enter.mode, DrawMode::ShiftBlit, "{enter:?}");
        assert_eq!(enter.shift_rows, 0, "{enter:?}");
        assert!(enter.kept_rows > 0, "{enter:?}");
    }
}

#[test]
fn a_whole_drawing_in_strips_is_the_page_drawn_whole_at_each_zoom() {
    let (mut doc, mut viewport) = open(&lines(SINGLE, 60), Extra::Background);
    for zoom in [1.0, 1.25, 0.8, 1.5] {
        viewport.set_zoom(Zoom::Fixed(zoom), None);
        viewport.update();
        draw_all(&mut doc, &mut viewport);
        let drawing = viewport
            .drawings()
            .drawing(0)
            .expect("a drawing of the page");
        let strips = drawing.strips();
        let grid = strips.height().div_ceil(STRIP_ROWS) as usize;
        assert_eq!(
            strips.strips().len(),
            grid,
            "zoom {zoom}: a strip of each 256 rows"
        );
        assert_eq!(
            largest_difference(&doc, &viewport),
            0,
            "zoom {zoom}: every row, across the borders of the strips"
        );
    }
}

#[test]
fn a_keystroke_draws_its_band_alone_and_keeps_the_other_rows_as_crops() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 40), Extra::None);
    caret_at(&mut doc, &mut viewport, 5, 10);
    let drawing = |viewport: &Viewport| {
        viewport
            .drawings()
            .drawing(0)
            .expect("a drawing of the page")
            .strips()
            .clone()
    };
    let before = drawing(&viewport);
    let typed = edit(
        &mut doc,
        &mut viewport,
        EditorCommand::InsertText("x".to_owned()),
    );
    assert_eq!(typed.mode, DrawMode::Band, "{typed:?}");
    assert_eq!(typed.place, DrawPlace::InFrame, "{typed:?}");
    assert!((1..=2).contains(&typed.regions), "{typed:?}");
    assert!(typed.drawn_rows < 3 * 32, "a line and its room: {typed:?}");
    let after = drawing(&viewport);
    assert_eq!(typed.kept_rows, after.height() - typed.drawn_rows);
    let earlier = before.images();
    let images = after.images();
    let kept = images
        .iter()
        .filter(|image| earlier.iter().any(|old| Arc::ptr_eq(old, image)))
        .count();
    assert_eq!(kept, earlier.len(), "every earlier image still shows rows");
    assert_eq!(
        images.len(),
        earlier.len() + typed.regions as usize,
        "the regions drawn are the only new images"
    );
}

#[test]
fn a_new_page_size_draws_the_whole_page() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 40), Extra::None);
    let mut landscape = PageSetup::default();
    (landscape.width_twips, landscape.height_twips) = (15_840, 12_240);
    landscape.orientation = PageOrientation::Landscape;
    let turned = edit(
        &mut doc,
        &mut viewport,
        EditorCommand::SetPageSetup(landscape),
    );
    assert_eq!(turned.mode, DrawMode::Whole, "{turned:?}");
}

/// The modes of the drawings that the raster worker makes, up to 16 rounds.
pub(super) fn draw_modes(doc: &mut DocSession, viewport: &mut Viewport) -> Vec<DrawMode> {
    let before = viewport.draw_timings().len();
    draw_all(doc, viewport);
    viewport
        .draw_timings()
        .iter()
        .skip(before)
        .map(|timing| timing.mode)
        .collect()
}

#[test]
fn a_scroll_that_puts_off_the_drawings_makes_previews_until_it_settles() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 200), Extra::None);
    viewport.restart_raster(DrawPlace::UiThread);
    let first = viewport.wheel_scroll(0.0, 2400.0);
    let during = draw_modes(&mut doc, &mut viewport);
    assert!(!during.is_empty(), "the pages that come near get previews");
    assert!(
        during.iter().all(|&mode| mode == DrawMode::Preview),
        "{during:?}"
    );

    let last = viewport.wheel_scroll(0.0, 40.0);
    assert!(
        !viewport.end_scroll_after(first),
        "a later event keeps the scroll going"
    );
    assert!(
        viewport.end_scroll_after(last),
        "drawings wait for the scroll"
    );
    let after = draw_modes(&mut doc, &mut viewport);
    assert!(after.contains(&DrawMode::Whole), "{after:?}");
    assert!(!viewport.end_scroll_after(last), "the scroll ended once");
}

#[test]
fn a_scroll_draws_at_once_where_the_drawings_are_not_put_off() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 200), Extra::None);
    viewport.restart_raster(DrawPlace::Thread);
    viewport.wheel_scroll(0.0, 2400.0);
    let during = draw_modes(&mut doc, &mut viewport);
    assert!(during.contains(&DrawMode::Whole), "{during:?}");
}

/// Checks that the viewport's viewer, with the text map of each page that it lacks, gives what a
/// viewer opened cold from `doc` gives: the outline, the copy of the whole body, the matches of
/// each of `queries`, the links of the first page and the reading text of each page.
fn assert_matches_cold_viewer(
    doc: &DocSession,
    viewport: &Viewport,
    label: &str,
    queries: &[&str],
) {
    use f_office::TextStory;

    let mut ours = viewport.viewer.clone();
    let missing: Vec<usize> = (0..doc.layout_pages_count())
        .filter(|&page| !ours.has_page_text(page))
        .collect();
    for (&page, lines) in missing.iter().zip(&doc.text_maps(&missing)) {
        ours.set_page_text(page, lines);
    }
    let mut cold = f_office_docs::Viewer::new(doc.page_sizes(), doc.outline());
    cold.set_caret_mode(true);
    cold.resize(1280.0, 800.0, 2.0);
    cold.set_story_text(TextStory::Body, doc.story_text(TextStory::Body));
    for story in [TextStory::Footnotes, TextStory::Endnotes] {
        if doc.has_story(story) {
            cold.set_story_text(story, doc.story_text(story));
        }
    }
    let all_pages: Vec<usize> = (0..doc.layout_pages_count()).collect();
    for (page, lines) in all_pages.iter().zip(&doc.text_maps(&all_pages)) {
        cold.set_page_text(*page, lines);
    }
    assert_eq!(ours.outline(), cold.outline(), "{label}: the outline");
    ours.select_all();
    cold.select_all();
    assert_eq!(
        ours.selected_text(),
        cold.selected_text(),
        "{label}: the copy of the whole body"
    );
    for query in queries {
        assert_eq!(
            ours.find(query),
            cold.find(query),
            "{label}: the matches of {query:?}"
        );
    }
    assert_eq!(
        ours.page_links(0),
        cold.page_links(0),
        "{label}: the links of the first page"
    );
    for page in all_pages {
        assert_eq!(
            ours.reading_text(page),
            cold.reading_text(page),
            "{label}: the reading text of page {page}"
        );
    }
}

#[test]
fn incremental_sync_matches_cold_viewport_across_edits_headings_links_search_and_undo_redo() {
    use f_office_docs::CaretMove;

    let mut body = String::new();
    body.push_str(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>"#,
    );
    for i in 0..80 {
        use std::fmt::Write;
        let _ = write!(
            body,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {EXACT}/></w:pPr><w:r><w:t>Alpha line {i:02} with needle word.</w:t></w:r></w:p>"#
        );
    }
    body.push_str(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>"#,
    );
    for i in 0..60 {
        use std::fmt::Write;
        let _ = write!(
            body,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {EXACT}/></w:pPr><w:r><w:t>Beta line {i:02} trailing text.</w:t></w:r></w:p>"#
        );
    }

    let (mut doc, mut viewport) = open(&body, Extra::None);
    assert!(doc.layout_pages_count() >= 3);
    // Near-page opening must not eagerly load far-off page text maps.
    let last_page = doc.layout_pages_count() - 1;
    assert!(!viewport.has_page_text(last_page));

    let assert_parity = |doc: &DocSession, viewport: &mut Viewport, label: &str| {
        assert_matches_cold_viewer(doc, viewport, label, &["needle", "Chapter Two"]);
    };

    assert_parity(&doc, &mut viewport, "after open");

    // 1. Single-line fast-path typing on page 0.
    caret_at(&mut doc, &mut viewport, 5, 5);
    doc.dispatch(EditorCommand::InsertText("XYZ ".to_owned()))
        .unwrap();
    assert!(viewport.sync(&mut doc));
    assert_parity(&doc, &mut viewport, "after fast typing");

    // 2. Enter split before Chapter Two (shifts Chapter Two address and page).
    doc.dispatch(EditorCommand::SplitParagraph).unwrap();
    assert!(viewport.sync(&mut doc));
    assert_parity(&doc, &mut viewport, "after enter split");

    // 3. Backspace merge back before Chapter Two.
    doc.dispatch(EditorCommand::DeleteBackward).unwrap();
    assert!(viewport.sync(&mut doc));
    assert_parity(&doc, &mut viewport, "after backspace merge");

    // 4. Insert a hyperlink on page 0 and verify link parity.
    let node = body_paragraph(&doc, 4);
    doc.dispatch(EditorCommand::SetSelection(Selection::new(
        at(node, 0),
        at(node, 5),
    )))
    .unwrap();
    doc.dispatch(EditorCommand::ApplyLink {
        url: "https://example.org/docs".to_owned(),
        text: None,
        tooltip: None,
    })
    .unwrap();
    assert!(viewport.sync(&mut doc));
    assert!(!viewport.viewer.page_links(0).is_empty());
    assert_parity(&doc, &mut viewport, "after apply link");

    // 5. Edit inside Chapter One heading (updates outline title).
    caret_at(&mut doc, &mut viewport, 0, "Chapter One".len());
    doc.dispatch(EditorCommand::InsertText(" Revised".to_owned()))
        .unwrap();
    assert!(viewport.sync(&mut doc));
    assert_eq!(viewport.viewer.outline()[0].text, "Chapter One Revised");
    assert_parity(&doc, &mut viewport, "after heading edit");

    // 6. Undo & Redo parity.
    doc.dispatch(EditorCommand::Undo).unwrap();
    assert!(viewport.sync(&mut doc));
    assert_eq!(viewport.viewer.outline()[0].text, "Chapter One");
    assert_parity(&doc, &mut viewport, "after undo");

    doc.dispatch(EditorCommand::Redo).unwrap();
    assert!(viewport.sync(&mut doc));
    assert_eq!(viewport.viewer.outline()[0].text, "Chapter One Revised");
    assert_parity(&doc, &mut viewport, "after redo");

    // 7. Caret movement (`StoryEnd` -> `StoryStart`) & `show_focus_in` load off-screen pages lazily.
    let sel = doc.session().selection();
    let places = doc
        .text_place_of(sel.anchor)
        .zip(doc.text_place_of(sel.focus));
    viewport.set_selection(places);
    viewport.ensure_caret_text(&doc, CaretMove::StoryEnd);
    assert!(viewport.move_caret(CaretMove::StoryEnd, false));
    viewport.show_focus_in(&doc);
    assert!(viewport.has_page_text(doc.layout_pages_count() - 1));
    assert!(viewport.focus_box().is_some());
    viewport.ensure_caret_text(&doc, CaretMove::StoryStart);
    assert!(viewport.move_caret(CaretMove::StoryStart, false));
    viewport.show_focus_in(&doc);
    assert!(viewport.focus_box().is_some());
}

/// `count` paragraphs of one line each of a numbered list, with the line spacing `spacing`.
fn list_items(spacing: &str, count: usize) -> String {
    (0..count)
        .map(|index| {
            format!(
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr><w:spacing w:before="0" w:after="0" {spacing}/></w:pPr><w:r><w:t xml:space="preserve">Item {index:03}: the quick brown fox jumps.</w:t></w:r></w:p>"#
            )
        })
        .collect()
}

/// Opens a document of `body` with every page's text map given, as after a scroll through it,
/// sets the viewport horizon on the first page, and runs Enter at the start of the first
/// paragraph as the view runs it: paragraphs wait after it.
fn enter_at_the_top_with_the_first_page_shown(body: &str) -> (DocSession, Viewport) {
    let (mut doc, mut viewport) = open(body, Extra::None);
    viewport.ensure_all_page_text(&doc);
    doc.set_viewport_horizon(Some(0));
    caret_at(&mut doc, &mut viewport, 0, 0);
    doc.dispatch(EditorCommand::SplitParagraph)
        .expect("the Enter");
    assert!(viewport.sync(&mut doc), "a layout ran");
    assert!(doc.pending_tail_page().is_some(), "paragraphs wait");
    (doc, viewport)
}

/// Runs the idle slices, each followed by the viewport's sync as the view runs it, until no
/// paragraph waits, and checks the viewport after each slice with `check`; returns the number of
/// slices.
fn run_idle_slices(
    doc: &mut DocSession,
    viewport: &mut Viewport,
    mut check: impl FnMut(&DocSession, &Viewport, &str),
) -> usize {
    let mut slices = 0;
    while doc.step_tail_reflow(TAIL_SLICE_BUDGET) > 0 {
        viewport.sync(doc);
        slices += 1;
        check(doc, viewport, &format!("after slice {slices}"));
    }
    slices
}

/// Checks that the session maps the start and the end of each body paragraph, by the paragraph
/// heads of the layout's text, to places of the viewer's text between which the viewer holds
/// that paragraph's text, past its list label, and the start back to the same position.
fn assert_heads_match_the_viewer(doc: &DocSession, viewport: &Viewport, label: &str) {
    let mut viewer = viewport.viewer.clone();
    let source = doc.source();
    for (block, paragraph) in source.paragraphs().into_iter().enumerate() {
        let text = source.text(paragraph).expect("the paragraph's text");
        let text = text.text();
        let start = at(paragraph, 0);
        let end = EditPosition::new(paragraph, text.len(), Affinity::Before);
        let (first, last) = doc
            .text_place_of(start)
            .zip(doc.text_place_of(end))
            .unwrap_or_else(|| panic!("{label}: paragraph {block} maps to the pages' text"));
        assert_eq!(
            first.at.paragraph, block,
            "{label}: the story paragraph of block {block}"
        );
        viewer.set_selection_places(Some((first, last)));
        assert_eq!(
            viewer.selected_text(),
            text,
            "{label}: the viewer's text of paragraph {block} between its mapped places"
        );
        assert_eq!(
            doc.edit_position_of(first),
            Some(start),
            "{label}: the start of paragraph {block} mapped back"
        );
    }
}

/// An Enter at the top of a long document, with the first page shown, gives the viewer the
/// paragraphs of the pages that it laid out while the paragraphs after the next page wait, and
/// the viewer's body story still holds every paragraph; the session maps each paragraph by its
/// head to the viewer's text of it while paragraphs wait and after each idle slice, and after the
/// slices the viewer copies, finds and reads every page as a viewer opened cold does.
#[test]
fn an_enter_while_paragraphs_wait_gives_the_viewer_the_paragraphs_of_its_pages() {
    use f_office::TextStory;

    let (mut doc, mut viewport) = enter_at_the_top_with_the_first_page_shown(&lines(SINGLE, 400));
    assert_spliced(&viewport, "the Enter");
    let blocks = doc.source().paragraphs().len();
    assert_eq!(
        viewport.viewer.story_paragraph_count(TextStory::Body),
        blocks
    );
    assert_matches_cold_viewer(
        &doc,
        &viewport,
        "while paragraphs wait",
        &["Line 399", "fox"],
    );
    assert_heads_match_the_viewer(&doc, &viewport, "while paragraphs wait");
    run_idle_slices(&mut doc, &mut viewport, assert_heads_match_the_viewer);
    assert_matches_cold_viewer(&doc, &viewport, "after the slices", &["Line 399", "fox"]);
}

/// An Enter in a numbered list renumbers the items after it; the items that wait keep the labels
/// of their last layout until a slice lays them out, and each idle slice gives the viewer the
/// text of the paragraphs that it laid out with their new labels. While paragraphs wait and after
/// each slice, the viewer copies, finds and reads every page as a viewer opened from the layout
/// does, and the session maps each paragraph by its head to the viewer's text of it.
#[test]
fn a_list_enter_while_paragraphs_wait_gives_the_new_labels_after_each_slice() {
    let (mut doc, mut viewport) =
        enter_at_the_top_with_the_first_page_shown(&list_items(SINGLE, 400));
    assert_matches_cold_viewer(&doc, &viewport, "while paragraphs wait", &["Item 399"]);
    assert_heads_match_the_viewer(&doc, &viewport, "while paragraphs wait");
    let slices = run_idle_slices(&mut doc, &mut viewport, |doc, viewport, label| {
        assert_matches_cold_viewer(doc, viewport, label, &["Item 399"]);
        assert_heads_match_the_viewer(doc, viewport, label);
    });
    assert!(slices > 0, "paragraphs waited for the slices");
    assert_matches_cold_viewer(&doc, &viewport, "after the slices", &["400.", "Item 399"]);
}

/// A long document opened in steps from its first page shows the pages through the page after
/// it at once; the paragraphs after them lie on no page and out of the viewer's text. Each idle
/// slice, followed by the viewport's sync, adds pages and their paragraphs, and after each the
/// viewer copies, finds and reads every page as a viewer opened cold from the session does; after
/// the slices the viewer holds every paragraph, as after a whole open, and the session maps each
/// paragraph by its head to the viewer's text of it.
#[test]
fn a_document_opened_in_steps_gives_the_viewer_its_paragraphs_slice_by_slice() {
    use f_office::TextStory;

    let body = lines(SINGLE, 400);
    let (whole, _) = open(&body, Extra::None);
    let (mut doc, mut viewport) = open_parts_with(blank_parts(&body, Extra::None), Some(0));
    let paragraphs = doc.source().paragraphs().len();
    assert!(doc.pending_tail_page().is_some(), "paragraphs wait");
    assert!(doc.layout_waits(), "the layout of pages waits");
    assert!(doc.layout_pages_count() < whole.layout_pages_count());
    assert!(viewport.viewer.story_paragraph_count(TextStory::Body) < paragraphs);
    assert_matches_cold_viewer(&doc, &viewport, "at the open", &["Line 01", "fox"]);
    let slices = run_idle_slices(&mut doc, &mut viewport, |doc, viewport, label| {
        assert_matches_cold_viewer(doc, viewport, label, &["fox"]);
    });
    assert!(slices > 0, "paragraphs waited for the slices");
    assert!(!doc.layout_waits(), "no layout waits after the slices");
    assert_eq!(doc.layout_pages_count(), whole.layout_pages_count());
    assert_eq!(
        viewport.viewer.story_paragraph_count(TextStory::Body),
        paragraphs
    );
    assert_heads_match_the_viewer(&doc, &viewport, "after the slices");
    assert_matches_cold_viewer(&doc, &viewport, "after the slices", &["Line 399", "fox"]);
}

/// An idle slice of a document opened in steps from its first page changes pages far below the
/// viewport at the first page, none near it, so the view asks for no frame for it; a letter typed
/// on the first page changes a page near the viewport.
#[test]
fn an_idle_slice_far_below_the_viewport_changes_no_page_near_it() {
    let body = lines(SINGLE, 400);
    let (mut doc, mut viewport) = open_parts_with(blank_parts(&body, Extra::None), Some(0));
    assert!(
        doc.step_tail_reflow(TAIL_SLICE_BUDGET) > 0,
        "a slice laid out pages"
    );
    assert!(
        viewport.sync(&mut doc),
        "the viewport took the slice's pages"
    );
    assert!(
        !viewport.changed_a_page_near(),
        "the slice changed no page near the viewport"
    );
    caret_at(&mut doc, &mut viewport, 0, 0);
    doc.dispatch(EditorCommand::InsertText("x".to_owned()))
        .expect("the letter");
    assert!(viewport.sync(&mut doc), "the viewport took the edit");
    assert!(
        viewport.changed_a_page_near(),
        "the letter changed the first page"
    );
}

/// One idle slice that lays out many pages of a document opened in steps builds the session's
/// body text once, after its last page, and not once for each page.
#[cfg(feature = "work-counters")]
#[test]
fn an_idle_slice_builds_the_body_text_once_for_all_its_pages() {
    let body = lines(SINGLE, 400);
    let (mut doc, _viewport) = open_parts_with(blank_parts(&body, Extra::None), Some(0));
    let before = crate::work::view_work().body_texts_built;
    let pages = doc.step_tail_reflow(Duration::from_secs(3600));
    assert!(pages > 1, "the slice laid out {pages} pages");
    assert!(
        !doc.layout_waits(),
        "the slice laid out every page that waited"
    );
    assert_eq!(crate::work::view_work().body_texts_built - before, 1);
}

/// Fast-path typing inside an existing paragraph does not rebuild `BodyText` across the whole
/// document, while keeping `FlatText` text and word counts in exact sync.
#[cfg(feature = "work-counters")]
#[test]
fn fast_path_typing_does_not_rebuild_body_text() {
    let body = lines(SINGLE, 20);
    let (mut doc, mut viewport) = open_parts_with(blank_parts(&body, Extra::None), None);
    caret_at(&mut doc, &mut viewport, 0, 0);
    let before = crate::work::view_work().body_texts_built;
    let words_before = doc.flat_text().word_count().words;
    doc.dispatch(EditorCommand::InsertText("hello ".to_owned()))
        .expect("insert word");
    assert!(
        doc.last_update().is_some_and(|u| u.fast_path),
        "single-line insert must take fast path"
    );
    assert_eq!(
        crate::work::view_work().body_texts_built - before,
        0,
        "fast-path typing must not rebuild BodyText"
    );
    assert_eq!(doc.flat_text().word_count().words, words_before + 1);
    assert!(doc.flat_text().get(0..6).as_deref() == Some("hello "));
}

/// The paragraphs of the cells of the body's first table, in their reading order.
fn cell_paragraphs(doc: &DocSession) -> Vec<NodeKey> {
    let source = doc.source();
    let part = source.main();
    let table_of = |paragraph| {
        source
            .cell_of(paragraph)
            .and_then(|cell| part.parent(cell))
            .and_then(|row| part.parent(row))
    };
    let paragraphs = source.paragraphs();
    let first = paragraphs
        .iter()
        .find_map(|&paragraph| table_of(paragraph))
        .expect("a table");
    paragraphs
        .into_iter()
        .filter(|&paragraph| table_of(paragraph) == Some(first))
        .collect()
}

/// Runs `command` at byte `offset` of the cell paragraph `cell` and the viewport's sync after it.
fn cell_edit(
    doc: &mut DocSession,
    viewport: &mut Viewport,
    (cell, offset): (NodeKey, usize),
    command: EditorCommand,
) {
    doc.dispatch(EditorCommand::SetSelection(Selection::caret(at(
        cell, offset,
    ))))
    .expect("the caret moves");
    viewport.sync(doc);
    doc.dispatch(command).expect("the cell edit");
    assert!(viewport.sync(doc), "a layout ran");
}

/// Checks that the viewport's last sync gave the viewer a splice of the body's story, as after an
/// edit that stays in its paragraphs: some of the story's paragraphs, fewer than half of them.
fn assert_spliced(viewport: &Viewport, label: &str) {
    use f_office::TextStory;

    let took = viewport.last_sync_timing().story_paragraphs;
    let story = viewport.viewer.story_paragraph_count(TextStory::Body);
    assert!(
        took > 0 && took * 2 < story,
        "{label}: the viewer took {took} of the {story} paragraphs of the body"
    );
}

/// A keystroke, two Enters and a Backspace in a cell of a table that spans pages, on the page that
/// the viewport shows, give the viewer the paragraphs of the pages that each laid out, with the
/// paragraphs of the cell that it changed, as a splice of the body's story, and not the whole
/// story: after an Enter, the paragraph of the cell after the two parts takes its new place in
/// the cell, and after each edit the viewer copies, finds and reads every page as a viewer opened
/// cold does.
#[test]
fn a_cell_edit_gives_the_viewer_a_splice_of_the_paragraphs_of_its_pages() {
    use f_office::TextStory;

    let (mut doc, mut viewport) = open(&lines(EXACT, 400), Extra::None);
    viewport.ensure_all_page_text(&doc);
    caret_at(&mut doc, &mut viewport, 1, 0);
    doc.dispatch(EditorCommand::InsertTable { rows: 20, cols: 4 })
        .expect("the table");
    for (index, cell) in cell_paragraphs(&doc).into_iter().enumerate() {
        doc.dispatch(EditorCommand::SetSelection(Selection::caret(at(cell, 0))))
            .expect("the caret moves");
        doc.dispatch(EditorCommand::InsertText(format!(
            "Cell {index:02} of the long table, with words that wrap to more lines in its narrow \
             column of the page."
        )))
        .expect("the cell's text");
    }
    viewport.sync(&mut doc);
    while doc.step_tail_reflow(TAIL_SLICE_BUDGET) > 0 {
        viewport.sync(&mut doc);
    }
    assert!(
        doc.layout_pages_count() > 2,
        "the table and the lines fill pages"
    );
    let paragraphs = viewport.viewer.story_paragraph_count(TextStory::Body);
    let cell = cell_paragraphs(&doc)[60];
    // The viewport shows the page of the cell, so that the layout of an edit that moves the
    // lines after it lays out that page and the next, and the paragraphs after them wait.
    let shown = doc
        .text_place_of(at(cell, 0))
        .and_then(|place| doc.first_page_of_paragraph(TextStory::Body, place.at.paragraph));
    assert!(shown.is_some(), "the cell lies on a page");
    doc.set_viewport_horizon(shown);
    let queries = ["Cellx", "Cell 61", "long"];

    cell_edit(
        &mut doc,
        &mut viewport,
        (cell, 4),
        EditorCommand::InsertText("x".to_owned()),
    );
    assert_spliced(&viewport, "the keystroke");
    assert_matches_cold_viewer(&doc, &viewport, "after the keystroke", &queries);

    // "Cellx 60" and " of the long table".
    cell_edit(
        &mut doc,
        &mut viewport,
        (cell, 8),
        EditorCommand::SplitParagraph,
    );
    assert_spliced(&viewport, "the first Enter");
    assert_matches_cold_viewer(&doc, &viewport, "after the first Enter", &queries);

    // "Ce", "llx 60" and the part after them, whose place in the cell moves.
    cell_edit(
        &mut doc,
        &mut viewport,
        (cell, 2),
        EditorCommand::SplitParagraph,
    );
    assert_spliced(&viewport, "the second Enter");
    assert_eq!(
        viewport.viewer.story_paragraph_count(TextStory::Body),
        paragraphs + 2
    );
    assert_matches_cold_viewer(&doc, &viewport, "after the second Enter", &queries);

    let second = cell_paragraphs(&doc)[61];
    cell_edit(
        &mut doc,
        &mut viewport,
        (second, 0),
        EditorCommand::DeleteBackward,
    );
    assert_spliced(&viewport, "the Backspace");
    assert_eq!(
        viewport.viewer.story_paragraph_count(TextStory::Body),
        paragraphs + 1
    );
    assert_matches_cold_viewer(&doc, &viewport, "after the Backspace", &queries);
}

/// A line of exactly 12 pt that shows the number of its page in a `PAGE` field.
fn page_number_line(index: usize) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {EXACT}/></w:pPr><w:r><w:t xml:space="preserve">Line {index:03} on page </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#
    )
}

/// An Enter on the first page shown, in a document that holds a content control, which the
/// editor keeps whole, and lines that show their page numbers in fields: the line that the Enter
/// moves to the next page shows its new page number, which the viewer takes with the paragraphs
/// of the pages that the layout changed, and the viewer takes a splice of the body's story, not
/// the whole story.
#[test]
fn an_enter_gives_the_viewer_the_new_page_numbers_of_the_lines_on_its_pages() {
    use f_office::TextStory;

    let mut body = String::from(r#"<w:sdt><w:sdtPr><w:id w:val="7"/></w:sdtPr><w:sdtContent>"#);
    body.push_str(&paragraph(EXACT, "Inside a content control"));
    body.push_str("</w:sdtContent></w:sdt>");
    for index in 0..400 {
        body.push_str(&if index == 10 {
            paragraph(EXACT, "The line of the Enter")
        } else {
            page_number_line(index)
        });
    }
    let (mut doc, mut viewport) = open(&body, Extra::None);
    viewport.ensure_all_page_text(&doc);
    let on_the_first_page = |doc: &DocSession| {
        doc.story_text(TextStory::Body)
            .iter()
            .filter(|paragraph| paragraph.text.ends_with("page 1"))
            .count()
    };
    let before = on_the_first_page(&doc);
    doc.set_viewport_horizon(Some(0));
    caret_at(&mut doc, &mut viewport, 11, 4);
    doc.dispatch(EditorCommand::SplitParagraph)
        .expect("the Enter");
    assert!(viewport.sync(&mut doc), "a layout ran");
    assert_eq!(
        on_the_first_page(&doc),
        before - 1,
        "the last line of the first page moves to the next page"
    );
    assert_spliced(&viewport, "the Enter");
    assert_matches_cold_viewer(
        &doc,
        &viewport,
        "after the Enter",
        &["page 1", "page 2", "page 3", "Enter"],
    );
}

/// The parts of a blank document whose body is `body` and whose footnotes are `notes`, numbered
/// again on each page.
fn parts_with_footnotes(body: &str, notes: &str) -> Vec<(&'static str, String)> {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let mut parts = blank_parts(body, Extra::None);
    for (name, xml) in &mut parts {
        let (from, to) = match *name {
            "[Content_Types].xml" => (
                "</Types>",
                r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#,
            ),
            "word/_rels/document.xml.rels" => (
                "</Relationships>",
                r#"<Relationship Id="rIdFootnotes" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#,
            ),
            "word/document.xml" => (
                "<w:sectPr>",
                r#"<w:sectPr><w:footnotePr><w:numRestart w:val="eachPage"/></w:footnotePr>"#,
            ),
            _ => continue,
        };
        assert!(xml.contains(from), "{name} holds {from}");
        *xml = xml.replacen(from, to, 1);
    }
    parts.push((
        "word/footnotes.xml",
        format!(
            r#"<w:footnotes xmlns:w="{W}"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>{notes}</w:footnotes>"#
        ),
    ));
    parts
}

/// A keystroke and then an Enter near the top of the first page, in a document with footnotes
/// that are numbered again on each page: after the keystroke, which changes its page alone, the
/// viewer takes a splice of the body's story and the notes of that page; after the Enter, which
/// moves the lines and the notes of every later page, it takes the paragraphs and the notes of
/// those pages. After each, the viewer keeps every note, and copies, finds and reads every page
/// as a viewer opened cold does.
#[test]
fn edits_in_a_document_with_notes_give_the_viewer_the_paragraphs_and_notes_of_their_pages() {
    use std::fmt::Write as _;

    use f_office::TextStory;

    let mut body = String::new();
    let mut notes = String::new();
    for index in 0..200 {
        let reference = if index % 25 == 20 {
            let id = index / 25 + 1;
            let _ = write!(
                notes,
                r#"<w:footnote w:id="{id}"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> Note {id} of the lines.</w:t></w:r></w:p></w:footnote>"#
            );
            format!(
                r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#
            )
        } else {
            String::new()
        };
        let _ = write!(
            body,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" {EXACT}/></w:pPr><w:r><w:t xml:space="preserve">Line {index:03} of the notes.</w:t></w:r>{reference}</w:p>"#
        );
    }
    let (mut doc, mut viewport) = open_parts(parts_with_footnotes(&body, &notes));
    assert!(doc.has_notes(), "the document has notes");
    viewport.ensure_all_page_text(&doc);
    let queries = ["Note 1", "Note 8", "Line 003", "of the lines"];
    for (label, command) in [
        ("the keystroke", EditorCommand::InsertText("x".to_owned())),
        ("the Enter", EditorCommand::SplitParagraph),
    ] {
        caret_at(&mut doc, &mut viewport, 3, 4);
        doc.dispatch(command).expect("the edit");
        assert!(viewport.sync(&mut doc), "{label}: a layout ran");
        if label == "the keystroke" {
            assert_spliced(&viewport, label);
        }
        assert_eq!(
            viewport.viewer.story_paragraph_count(TextStory::Footnotes),
            8,
            "{label}: the viewer keeps every note"
        );
        assert_matches_cold_viewer(&doc, &viewport, label, &queries);
    }
}

/// The selection from the start of the body's block `block` to the end of its last block.
fn from_block_to_the_end(doc: &DocSession, block: usize) -> Selection {
    let blocks = body_blocks(doc);
    let last = blocks
        .last()
        .copied()
        .flatten()
        .expect("the last block is a paragraph");
    let length = doc.source().text(last).expect("its text").text().len();
    Selection::new(
        at(body_paragraph(doc, block), 0),
        EditPosition::new(last, length, Affinity::Before),
    )
}

/// The raster requests of the drawing of page `index`, which the core asks for once the viewport
/// shows the page, with the requests of the other pages that it asks for with it.
fn requests_of_page(doc: &DocSession, viewport: &mut Viewport, index: usize) -> Vec<RasterRequest> {
    viewport.go_to_page(index);
    viewport.update();
    let requests = viewport.next_raster_requests(doc);
    assert!(
        requests
            .iter()
            .any(|request| request.identity.page_index as usize == index),
        "the viewport asks for a drawing of page {index}"
    );
    requests
}

/// A page that a layout takes away and a later layout gives back takes a layout revision
/// of its own, never one that it had before, and the drawing of the page that the worker made
/// for its earlier layout goes unused: the drawing that the page shows after the layouts is the
/// page drawn whole.
#[test]
fn a_page_that_a_layout_gives_back_takes_a_new_revision_and_no_drawing_of_its_earlier_layout() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 150), Extra::None);
    let pages = doc.layout_pages_count();
    assert!(pages >= 3, "the document has {pages} pages");
    let last = pages - 1;
    caret_at(&mut doc, &mut viewport, 0, 0);
    doc.dispatch(EditorCommand::SplitParagraph)
        .expect("the Enter");
    assert!(viewport.sync(&mut doc), "a layout ran");
    let before = viewport.page_versions[last].layout_revision;
    assert!(before > 0, "the Enter changed the last page");
    let requests = requests_of_page(&doc, &mut viewport, last);
    doc.dispatch(EditorCommand::SetSelection(from_block_to_the_end(&doc, 40)))
        .expect("the selection");
    viewport.sync(&mut doc);
    doc.dispatch(EditorCommand::DeleteSelection)
        .expect("the deletion");
    assert!(viewport.sync(&mut doc), "a layout ran");
    assert!(
        doc.layout_pages_count() <= last,
        "the deletion takes the last page away"
    );
    doc.dispatch(EditorCommand::Undo).expect("the undo");
    assert!(viewport.sync(&mut doc), "a layout ran");
    assert_eq!(
        doc.layout_pages_count(),
        pages,
        "the undo gives the pages back"
    );
    assert!(
        viewport.page_versions[last].layout_revision > before,
        "the page given back takes a new revision, not {} after {before}",
        viewport.page_versions[last].layout_revision
    );
    for request in requests {
        assert!(
            !viewport.take_raster_response(execute(request), 0.0),
            "a drawing of the earlier layout goes unused"
        );
    }
    viewport.go_to_page(last);
    viewport.update();
    draw_all(&mut doc, &mut viewport);
    let largest = largest_difference_on(&doc, &viewport, last);
    assert_eq!(largest, 0, "the drawing is the page, not {largest} off");
}

/// An undo while paragraphs wait for their layout takes a new layout revision for the pages
/// that it changes, so that the drawings that the worker made for the undone Enter go unused, and
/// after the idle slices the viewer holds the text and the pages of a viewer opened cold.
#[test]
fn an_undo_while_paragraphs_wait_takes_no_drawing_of_the_undone_layout() {
    let (mut doc, mut viewport) = enter_at_the_top_with_the_first_page_shown(&lines(SINGLE, 400));
    let requests = requests_of_page(&doc, &mut viewport, 0);
    let entered = viewport.page_versions[0].layout_revision;
    doc.dispatch(EditorCommand::Undo).expect("the undo");
    assert!(viewport.sync(&mut doc), "a layout ran");
    assert!(
        viewport.page_versions[0].layout_revision > entered,
        "the undo changes the first page"
    );
    for request in requests {
        assert!(
            !viewport.take_raster_response(execute(request), 0.0),
            "a drawing of the undone layout goes unused"
        );
    }
    viewport.go_to_page(0);
    viewport.update();
    draw_all(&mut doc, &mut viewport);
    let largest = largest_difference(&doc, &viewport);
    assert_eq!(largest, 0, "the drawing is the page, not {largest} off");
    run_idle_slices(&mut doc, &mut viewport, assert_heads_match_the_viewer);
    assert_eq!(doc.pending_tail_page(), None, "no paragraph waits");
    assert_matches_cold_viewer(&doc, &viewport, "after the undo", &["Line 00:", "Line 399"]);
}

/// In frameless paper-only mode, page 0 fills `(0, 0, width, height)` edge-to-edge at `FitWidth`,
/// ignores scroll and zoom changes, and maps viewport coordinates directly onto the page.
#[test]
fn paper_only_fills_viewport_edge_to_edge_and_ignores_scroll_and_zoom() {
    let (_doc, mut viewport) =
        open_parts(blank_parts(&paragraph(SINGLE, "Hello paper"), Extra::None));
    viewport.set_paper_only(true);
    let width = 612.0;
    let height = 792.0;
    viewport.resize(width, height, 2.0);
    let place = viewport.page_box(0).expect("page 0 placed");
    assert!(place.left.abs() < 1e-6, "left was {}", place.left);
    assert!(place.top.abs() < 1e-6, "top was {}", place.top);
    assert!(
        (place.width - width).abs() < 1e-6,
        "width was {}",
        place.width
    );
    assert!(
        (place.height - height).abs() < 1e-6,
        "height was {}",
        place.height
    );
    let zoom = viewport.zoom();
    viewport.scroll_by(0.0, 200.0);
    viewport.set_zoom(Zoom::Fixed(2.0), None);
    viewport.zoom_in(None);
    viewport.zoom_out(None);
    assert!((viewport.zoom() - zoom).abs() < 1e-9);
    assert_eq!(viewport.scroll(), (0.0, 0.0));
    let at = viewport
        .page_point_at((width / 2.0, height / 2.0))
        .expect("hit");
    assert_eq!(at.page, 0);
    assert!((at.x - 306.0).abs() < 0.5, "x was {}", at.x);
    assert!((at.y - 396.0).abs() < 0.5, "y was {}", at.y);
}
