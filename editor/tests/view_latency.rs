//! The work of an edit in the editor's view, which these tests count and never time: keys typed
//! through the platform's text input and pressed on the keyboard of a real [`EditorView`], at a
//! place of a kitchen-sink document's editing region, and the file that a save writes.
//!
//! The work of a local edit does not grow with the document. The kitchen-sink documents differ
//! only in the pages of padding before and after their region, so the same keys on a document of
//! 20 pages and on one of 200 pages take the same work of the view ([`f_office_editor::work`]) and
//! of the layout ([`f_office_docx::layout_work`]): a step whose work grows with the document
//! reads, draws or lays out more than its edit changed, such as the view's text read again from
//! every paragraph. After each step, the view's drawing of each page that it holds is the page
//! drawn whole, so that the work that the view leaves out is work that the page did not need.
//!
//! A counter of a step that today's editor lets grow stands in [`KNOWN_VIOLATIONS`] with its
//! cause. The test fails on a growth that the list lacks and on an entry that no longer grows, so
//! that a fix of a cause removes its entries and the list only shrinks.
//!
//! The tests build only with the work counters: in `editor/`,
//! `cargo test --features work-counters --test view_latency`.

#![cfg(not(target_family = "wasm"))]

#[path = "common/window.rs"]
mod window;

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

use f_office_editor::contract::{EditorCommand, FindQuery, ZoomLevel};
use f_office_editor::doc::{load_native_system_fonts, pixmap_to_render_image};
use f_office_editor::export::DocxExportJob;
use f_office_editor::view::EditorView;
use f_office_editor::viewport::SCROLL_SETTLE_MS;
use f_office_editor::work::view_work;
use f_office_fonts::FontDb;
use f_office_kitchen_sink::stress::Stress;
use f_office_kitchen_sink::{Anchor, kitchen_sink};
use gpui::{Entity, TestAppContext, VisualTestContext};

/// Carlito, the font of the synthetic documents, which their theme's minor font names through
/// its stand-in for Calibri, as the tests of the engine's work load it.
const CARLITO: &[u8] = include_bytes!(concat!(
    env!("F_OFFICE_UNIT_TEST_FONTS"),
    "/Carlito-Regular.ttf"
));

/// The pages of the two kitchen-sink documents.
const SIZES: [usize; 2] = [20, 200];

/// The counters of [`Work`], in its order: those of the view and its saves, of the layout, and
/// the bytes of the packages written.
const COUNTERS: [&str; 13] = [
    "text_bytes_rebuilt",
    "render_passes",
    "canvases_uploaded",
    "picture_files_sent",
    "save_bytes_written",
    "whole_layouts",
    "whole_reads",
    "paragraphs_visited",
    "blocks_visited",
    "pages_laid_out",
    "checkpoints_inspected",
    "text_map_entries_visited",
    "package_bytes_written",
];

/// The counters of the layout, which a step that only moves the caret leaves at 0.
const LAYOUT: [&str; 6] = [
    "whole_layouts",
    "whole_reads",
    "paragraphs_visited",
    "blocks_visited",
    "pages_laid_out",
    "checkpoints_inspected",
];

/// The work of the view, of its saves and of the layout on the test's thread, by [`COUNTERS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Work([u64; COUNTERS.len()]);

impl Work {
    /// The counts so far.
    fn now() -> Self {
        let view = view_work();
        let layout = f_office_docx::layout_work();
        Self([
            view.text_bytes_rebuilt,
            view.render_passes,
            view.canvases_uploaded,
            view.picture_files_sent,
            view.save_bytes_written,
            layout.whole_layouts,
            layout.whole_reads,
            layout.paragraphs_visited,
            layout.blocks_visited,
            layout.pages_laid_out,
            layout.checkpoints_inspected,
            layout.text_map_entries_visited,
            f_office_opc::package_work().bytes_written,
        ])
    }

    /// The work from `before` to `self`.
    fn since(self, before: Self) -> Self {
        Self(std::array::from_fn(|counter| {
            self.0[counter] - before.0[counter]
        }))
    }

    /// The count of the counter `name` of [`COUNTERS`].
    fn of(self, name: &str) -> u64 {
        COUNTERS
            .iter()
            .position(|&counter| counter == name)
            .map_or_else(|| panic!("no counter {name}"), |counter| self.0[counter])
    }
}

impl fmt::Display for Work {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, count) in COUNTERS.iter().zip(self.0) {
            write!(f, " {name}={count}")?;
        }
        Ok(())
    }
}

/// An edit of a step, as the person makes it.
#[derive(Clone, Debug)]
enum Step {
    /// Text typed through the platform's text input.
    Type(&'static str),
    /// Keys pressed on the keyboard, as GPUI writes them.
    Press(&'static str),
    /// A command of the chrome, such as Bold, which its button and its shortcut run.
    Chrome(EditorCommand),
}

impl Step {
    /// Whether the step only moves the caret.
    fn moves_caret(&self) -> bool {
        matches!(self, Self::Press("left" | "right"))
    }

    /// The largest difference of one color channel that the view's drawings may keep from the
    /// pages drawn whole after the step: none, or one level where the step can move the lines
    /// below it, whose rows the view moves by whole rows and the rasterizer draws at places that
    /// it rounds to 32-bit floats.
    fn drift(&self) -> u8 {
        u8::from(matches!(self, Self::Press("enter" | "backspace")))
    }
}

/// The steps at the prose paragraph's anchor, each with its name in messages and in
/// [`KNOWN_VIOLATIONS`], before the last letter of its word: two typed letters and a Backspace,
/// the caret moved left and back, Bold of the word and back, which a caret inside a word gives
/// the whole word, and Enter, which moves the lines below it, and the Backspace that joins the
/// paragraphs again.
const PROSE_STEPS: [(&str, Step); 9] = [
    ("type a", Step::Type("a")),
    ("type b", Step::Type("b")),
    ("delete b", Step::Press("backspace")),
    ("caret left", Step::Press("left")),
    ("caret right", Step::Press("right")),
    ("bold", Step::Chrome(EditorCommand::ToggleBold)),
    ("bold off", Step::Chrome(EditorCommand::ToggleBold)),
    ("split", Step::Press("enter")),
    ("join", Step::Press("backspace")),
];

/// The steps in a cell of the region's table, which runs over two pages: a typed digit and its
/// Backspace, and Enter, which makes the row taller and moves the rows below it, and the
/// Backspace that joins the cell's paragraphs again.
const CELL_STEPS: [(&str, Step); 4] = [
    ("type 7", Step::Type("7")),
    ("delete 7", Step::Press("backspace")),
    ("split", Step::Press("enter")),
    ("join", Step::Press("backspace")),
];

/// After a layout off the fast path, the editor builds the outline again, and finds the first
/// page of each heading by a walk of the body's lines in the text map up to its last heading.
const OUTLINE: &str = "the outline finds the page of each heading by a walk of the body's lines";

/// The layout from a page checkpoint searches every checkpoint of the document in order, for the
/// one to start from and for the place where the new pages meet the old ones (the cause of the
/// same growth in the tests of the engine's work, `properties/tests/latency_tiers.rs`).
const CHECKPOINTS: &str = "the layout searches every page checkpoint in order";

/// The growths of today's editor that the test knows: the anchor, the step's name, the counter
/// that grows from 20 to 200 pages and the cause. The test fails on a growth outside this list
/// and on an entry of this list that no longer grows, so that the list only shrinks.
const KNOWN_VIOLATIONS: &[(&str, &str, &str, &str)] = &[
    ("Prose", "split", "checkpoints_inspected", CHECKPOINTS),
    ("Prose", "split", "text_map_entries_visited", OUTLINE),
    ("Prose", "join", "checkpoints_inspected", CHECKPOINTS),
    ("Prose", "join", "text_map_entries_visited", OUTLINE),
    ("TableCell", "split", "checkpoints_inspected", CHECKPOINTS),
    ("TableCell", "split", "text_map_entries_visited", OUTLINE),
    ("TableCell", "join", "checkpoints_inspected", CHECKPOINTS),
    ("TableCell", "join", "text_map_entries_visited", OUTLINE),
];

/// The fonts of the tests: the system's open fonts, whose faces draw the Chinese and the Arabic
/// of the stress documents, and Carlito, the font of the synthetic documents.
fn fonts() -> (FontDb, usize) {
    let (mut fonts, faces) = load_native_system_fonts();
    let added = fonts.add_font(CARLITO.to_vec()).expect("Carlito loads");
    (fonts, faces + added.len())
}

/// Makes `step` in the editor `view` and waits until its work is done.
fn make(view: &Entity<EditorView>, cx: &mut VisualTestContext, step: &Step) {
    match step {
        Step::Type(text) => cx.simulate_input(text),
        Step::Press(keys) => cx.simulate_keystrokes(keys),
        Step::Chrome(command) => {
            view.update(cx, |view, cx| view.dispatch(command.clone(), cx))
                .expect("the session runs the command");
        }
    }
    cx.run_until_parked();
}

/// The place of the editor's body text before the last letter of the word of `anchor`.
fn inside(view: &Entity<EditorView>, cx: &mut VisualTestContext, anchor: Anchor) -> usize {
    let text = view.read_with(cx, |view, _| view.snapshot().text.to_string());
    let marker = anchor.marker();
    text.find(marker)
        .map(|start| start + marker.len() - 1)
        .unwrap_or_else(|| panic!("the document holds the anchor {marker}"))
}

/// The pages of which the view holds a drawing, and the largest difference of one color channel
/// between those drawings and the pages drawn whole at the drawings' resolutions.
fn drawings_against_whole(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> (usize, u8) {
    view.read_with(cx, |view, _| {
        let (viewport, doc) = (view.viewport(), view.doc());
        let mut drawn = 0;
        let mut largest = 0;
        for page in 0..viewport.page_count() {
            let Some(drawing) = viewport.drawings().drawing(page) else {
                continue;
            };
            let whole = f_office_raster::render_page(
                doc.engine_page(page).expect("the page"),
                doc.fonts(),
                drawing.dpi(),
            )
            .expect("the page is drawn whole");
            let whole = pixmap_to_render_image(&whole.value).expect("an image");
            let whole = whole.as_bytes(0).expect("the whole page's pixels");
            let held = drawing.strips().pixels().expect("the drawing's pixels");
            assert_eq!(held.len(), whole.len(), "page {page} has the page's size");
            let page_largest = held
                .iter()
                .zip(whole)
                .map(|(held, whole)| held.abs_diff(*whole))
                .max()
                .unwrap_or(0);
            drawn += 1;
            largest = largest.max(page_largest);
        }
        (drawn, largest)
    })
}

/// The pages that the kitchen-sink document of `pages` pages has in an editor in a window of
/// `cx`, and the work of each of `steps` there, before the last letter of the word of `anchor`,
/// after the steps once to warm the editor's caches. After each step, the view's drawings are
/// the pages drawn whole within the step's drift. The window closes after the steps.
fn steps_work(
    cx: &mut TestAppContext,
    pages: usize,
    anchor: Anchor,
    steps: &[(&str, Step)],
) -> (usize, Vec<Work>) {
    let document = kitchen_sink(pages).expect("the kitchen-sink document");
    let (view, cx) = window::open(cx, &document.docx, fonts());
    let laid_out = view.read_with(cx, |view, _| view.doc().layout_pages_count());
    let at = inside(&view, cx, anchor);
    view.update(cx, |view, cx| view.set_selection(at, at, cx));
    cx.run_until_parked();
    for (_, step) in steps {
        make(&view, cx, step);
    }
    let work = steps
        .iter()
        .map(|(name, step)| {
            let before = Work::now();
            make(&view, cx, step);
            let work = Work::now().since(before);
            let (drawn, largest) = drawings_against_whole(&view, cx);
            assert!(drawn > 0, "{anchor:?} {name}: the view holds a drawing");
            assert!(
                largest <= step.drift(),
                "{anchor:?} {name}: the drawings are the pages drawn whole within {} levels, not \
                 {largest}",
                step.drift()
            );
            work
        })
        .collect();
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    (laid_out, work)
}

#[gpui::test]
fn an_edit_in_the_view_does_the_same_work_on_20_and_on_200_pages(cx: &mut TestAppContext) {
    let mut grown = BTreeSet::new();
    for (anchor, steps) in [
        (Anchor::Prose, &PROSE_STEPS[..]),
        (Anchor::TableCell, &CELL_STEPS[..]),
    ] {
        let [(small_pages, small), (large_pages, large)] =
            SIZES.map(|pages| steps_work(cx, pages, anchor, steps));
        assert_eq!(
            large_pages - small_pages,
            SIZES[1] - SIZES[0],
            "the documents differ in their pages of padding alone"
        );
        for ((&(label, ref step), small), large) in steps.iter().zip(small).zip(large) {
            if step.moves_caret() {
                for counter in LAYOUT {
                    assert_eq!(
                        small.of(counter),
                        0,
                        "{anchor:?} {label} lays nothing out: {counter}:{small}"
                    );
                }
            } else {
                assert!(
                    small.of("render_passes") > 0
                        && small.of("text_bytes_rebuilt") > 0
                        && small.of("canvases_uploaded") > 0,
                    "{anchor:?} {label} reads its paragraph again, draws the view and hands the \
                     window the changed part of its page:{small}"
                );
            }
            for counter in [
                "whole_layouts",
                "whole_reads",
                "picture_files_sent",
                "save_bytes_written",
                "package_bytes_written",
            ] {
                assert_eq!(
                    small.of(counter),
                    0,
                    "{anchor:?} {label}: {counter}:{small}"
                );
            }
            for counter in COUNTERS {
                if small.of(counter) != large.of(counter) {
                    eprintln!(
                        "{anchor:?} {label}: {counter} grows from {} on 20 pages to {} on 200 pages",
                        small.of(counter),
                        large.of(counter)
                    );
                    grown.insert((format!("{anchor:?}"), label, counter));
                }
            }
        }
    }
    let known: BTreeSet<(String, &str, &str)> = KNOWN_VIOLATIONS
        .iter()
        .map(|&(anchor, label, counter, _)| (anchor.to_owned(), label, counter))
        .collect();
    assert_eq!(
        grown, known,
        "the growths of the steps' work from 20 to 200 pages against the known violations"
    );
}

/// Waits until the view's drawings after a scroll or a zoom are done.
fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor()
        .advance_clock(Duration::from_millis(SCROLL_SETTLE_MS + 1));
    cx.run_until_parked();
}

/// Scrolls the view by `step` pixels at a time until it moves no more, settling at each place.
fn scroll_to_the_end(view: &Entity<EditorView>, cx: &mut VisualTestContext, step: f32) {
    loop {
        let before = view.read_with(cx, |view, _| view.scroll_y());
        view.update(cx, |view, cx| view.scroll_by(step, cx));
        settle(cx);
        if view.read_with(cx, |view, _| view.scroll_y()) == before {
            break;
        }
    }
}

#[gpui::test]
fn each_picture_file_goes_to_the_raster_worker_once(cx: &mut TestAppContext) {
    let stress = Stress::FloatingPictures;
    let [_, pictures, _] = stress.scales();
    let document = stress.document(pictures).expect("the stress document");
    let before = Work::now();
    let (view, cx) = window::open(cx, &document.docx, fonts());
    let pages = view.read_with(cx, |view, _| view.doc().layout_pages_count());
    assert!(pages > 2, "the pictures fill {pages} pages");
    // Every page is drawn on the way down and again on the way up, at two zooms.
    for zoom in [ZoomLevel::Percent(150), ZoomLevel::Percent(100)] {
        view.update(cx, |view, cx| view.set_zoom(zoom, cx));
        settle(cx);
        scroll_to_the_end(&view, cx, 300.0);
        scroll_to_the_end(&view, cx, -300.0);
    }
    let work = Work::now().since(before);
    assert_eq!(
        work.of("picture_files_sent"),
        u64::try_from(pictures).expect("a count"),
        "each of the {pictures} picture files goes to the raster worker once:{work}"
    );
}

#[gpui::test]
fn a_save_writes_the_file_once_and_lays_nothing_out(cx: &mut TestAppContext) {
    let document = kitchen_sink(SIZES[0]).expect("the kitchen-sink document");
    let (view, cx) = window::open(cx, &document.docx, fonts());
    cx.simulate_input("a");
    let before = Work::now();
    let file = view
        .read_with(cx, |view, _| DocxExportJob::capture(view.session()))
        .expect("the file");
    cx.run_until_parked();
    let work = Work::now().since(before);
    let length = u64::try_from(file.bytes.len()).expect("a length");
    assert_eq!(
        work.of("save_bytes_written"),
        length,
        "the save writes its file once"
    );
    for counter in COUNTERS {
        if !matches!(counter, "save_bytes_written" | "package_bytes_written") {
            assert_eq!(
                work.of(counter),
                0,
                "the save lays out, reads and draws nothing: {counter}"
            );
        }
    }
}

/// The word of the search, which starts each paragraph of the kitchen-sink documents' padding,
/// so that the documents of more pages hold more of its matches.
const SEARCHED: &str = "Padding";

/// The matches of a search for [`SEARCHED`] from the start of the kitchen-sink document of
/// `pages` pages in an editor in a window of `cx`, and the maps of paragraphs that a frame of the
/// view then builds, which marks the matches on the pages near the viewport.
fn search_frame_work(cx: &mut TestAppContext, pages: usize) -> (usize, u64) {
    let document = kitchen_sink(pages).expect("the kitchen-sink document");
    let (view, cx) = window::open(cx, &document.docx, fonts());
    view.update(cx, |view, cx| view.set_selection(0, 0, cx));
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        view.dispatch(
            EditorCommand::SetFindQuery(FindQuery::new(SEARCHED.to_owned())),
            cx,
        )
    })
    .expect("the session searches");
    cx.run_until_parked();
    let matches = view.read_with(cx, |view, _| view.session().find_matches().len());
    let before = view_work();
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let after = view_work();
    assert!(
        after.render_passes > before.render_passes,
        "{pages} pages: the view renders a frame"
    );
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    (
        matches,
        after.paragraph_maps_built - before.paragraph_maps_built,
    )
}

#[gpui::test]
fn a_frame_of_a_search_maps_the_same_matches_on_20_and_on_200_pages(cx: &mut TestAppContext) {
    let [(small_matches, small), (large_matches, large)] =
        SIZES.map(|pages| search_frame_work(cx, pages));
    assert!(
        large_matches > 5 * small_matches,
        "the document of {} pages holds many more matches: {large_matches} against \
         {small_matches}",
        SIZES[1]
    );
    assert!(small > 0, "the frame maps the matches near the viewport");
    assert_eq!(
        small, large,
        "a frame maps the matches on the pages near the viewport alone, whatever the matches of \
         the whole document"
    );
}
