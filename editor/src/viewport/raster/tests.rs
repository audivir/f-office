//! The raster lane of a viewport: a response of an earlier layout of its page, of an earlier
//! zoom or of an earlier worker goes unused before it makes an image, and a later layout stops
//! the task of a page that the viewer core does not ask for again; rapid zooms and edits keep
//! one draw request of each page waiting, at most [`TASKS_IN_FLIGHT`] tasks and the pixels that
//! the worker owes under [`OUTSTANDING_PIXEL_BYTES`]; each font file goes to the worker once;
//! and a worker that lacks a file, or a new worker after a stop, gets the files and draws the
//! pages again.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use f_office_docs::Zoom;
use f_office_raster::{RasterRequest, RasterWorkerEngine, ResourceDigest};

use super::{OUTSTANDING_PIXEL_BYTES, PageWork, RasterLane, Started, TASKS_IN_FLIGHT, Taken};
use crate::contract::EditorCommand;
use crate::doc::DocSession;
use crate::latency::FrameIdentity;
use crate::perf::DrawPlace;
use crate::viewport::tests::{
    EXACT, Extra, caret_at, draw_all, execute, largest_difference, lines, open,
};
use crate::viewport::{Strips, Viewport};

/// The strips of the viewport's drawing of the first page.
fn first_image(viewport: &Viewport) -> Strips {
    viewport
        .drawings()
        .drawing(0)
        .expect("a drawing of the first page")
        .strips()
        .clone()
}

/// The resolution of the viewport's drawing of the first page.
fn first_dpi(viewport: &Viewport) -> u32 {
    viewport
        .drawings()
        .drawing(0)
        .expect("a drawing of the first page")
        .dpi()
}

/// Types `text` at the caret and gives the viewport the layout.
fn type_text(doc: &mut DocSession, viewport: &mut Viewport, text: &str) {
    doc.dispatch(EditorCommand::InsertText(text.to_owned()))
        .expect("the edit");
    assert!(viewport.sync(doc), "a layout ran");
}

/// Gives the viewport the response of the test thread's engine to each of `requests`, which
/// must all go unused.
fn answer_unused(viewport: &mut Viewport, requests: Vec<RasterRequest>) {
    for request in requests {
        let identity = request.identity;
        let response = execute(request);
        assert!(
            !viewport.take_raster_response(response, 0.0),
            "the response to {identity:?} goes unused"
        );
    }
}

/// The resolution of the request of the first page among `requests`, the first that has it.
fn first_page_dpi(requests: &[RasterRequest]) -> u32 {
    requests
        .iter()
        .find(|request| request.identity.page_index == 0)
        .expect("a request of the first page")
        .identity
        .dpi
}

#[test]
fn responses_of_an_earlier_layout_of_the_page_go_unused() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 60), Extra::None);
    caret_at(&mut doc, &mut viewport, 0, 0);
    type_text(&mut doc, &mut viewport, "a");
    let earlier = viewport.next_raster_requests(&doc);
    first_page_dpi(&earlier);
    let shown = first_image(&viewport);

    type_text(&mut doc, &mut viewport, "b");
    answer_unused(&mut viewport, earlier);
    assert!(
        first_image(&viewport).same_as(&shown),
        "the page keeps the drawing that it shows"
    );
    assert_eq!(viewport.lane.outstanding, 0, "the worker owes no pixels");

    draw_all(&mut doc, &mut viewport);
    let largest = largest_difference(&doc, &viewport);
    assert_eq!(largest, 0, "the drawing has both letters, not {largest}");
}

#[test]
fn responses_of_an_earlier_zoom_go_unused() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 60), Extra::None);
    viewport.set_zoom(Zoom::Fixed(2.0), None);
    viewport.update();
    let earlier = viewport.next_raster_requests(&doc);
    let earlier_dpi = first_page_dpi(&earlier);
    let shown = first_image(&viewport);

    viewport.set_zoom(Zoom::Fixed(1.5), None);
    viewport.update();
    answer_unused(&mut viewport, earlier);
    assert!(
        first_image(&viewport).same_as(&shown),
        "the page keeps the drawing that it shows"
    );

    draw_all(&mut doc, &mut viewport);
    assert_ne!(first_dpi(&viewport), earlier_dpi, "the last zoom's drawing");
    assert!(first_dpi(&viewport) < earlier_dpi);
    let largest = largest_difference(&doc, &viewport);
    assert_eq!(largest, 0, "the drawing is the page, not {largest} off");
}

/// Zooms and edits `rounds` times without an answer of the worker, and checks after each round
/// that one draw request of each page waits, that at most [`TASKS_IN_FLIGHT`] tasks wait for the
/// worker and that no task starts while the worker owes [`OUTSTANDING_PIXEL_BYTES`]. Returns
/// the requests and the number of rounds in which the pixels owed kept the tasks from starting.
fn zoom_and_type(
    doc: &mut DocSession,
    viewport: &mut Viewport,
    rounds: usize,
) -> (Vec<RasterRequest>, usize) {
    let zooms = [1.25, 0.75, 1.5, 1.0];
    let mut sent = Vec::new();
    let mut held = 0;
    for round in 0..rounds {
        viewport.set_zoom(Zoom::Fixed(zooms[round % zooms.len()]), None);
        type_text(doc, viewport, "z");
        let owed = viewport.lane.outstanding;
        let requests = viewport.next_raster_requests(doc);
        if owed >= OUTSTANDING_PIXEL_BYTES {
            assert!(requests.is_empty(), "no task starts in round {round}");
            held += 1;
        }
        assert!(viewport.lane.tasks.len() <= TASKS_IN_FLIGHT);
        let pages: HashSet<usize> = viewport
            .waiting
            .iter()
            .map(|request| request.page)
            .collect();
        assert_eq!(pages.len(), viewport.waiting.len(), "one request a page");
        sent.extend(requests);
    }
    (sent, held)
}

#[test]
fn rapid_zooms_and_edits_keep_the_tasks_and_the_pixels_owed_bounded() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 200), Extra::None);
    caret_at(&mut doc, &mut viewport, 0, 0);
    let (sent, held) = zoom_and_type(&mut doc, &mut viewport, 8);
    assert!(held > 0, "the pixels owed held the tasks back");

    for request in sent {
        viewport.take_raster_response(execute(request), 0.0);
    }
    assert_eq!(viewport.lane.outstanding, 0, "the worker owes no pixels");
    draw_all(&mut doc, &mut viewport);
    assert_eq!(first_dpi(&viewport), 192, "the drawing of the last zoom");
    let largest = largest_difference(&doc, &viewport);
    assert!(
        largest == 0,
        "the drawing has every edit, not {largest} off"
    );
}

/// The digests of the font files that `requests` send to the worker, which must each send a file
/// once.
fn font_files(requests: &[RasterRequest]) -> HashSet<ResourceDigest> {
    let mut digests = HashSet::new();
    for file in requests.iter().flat_map(|request| &request.font_files) {
        assert!(digests.insert(file.digest()), "a font file goes once");
    }
    digests
}

#[test]
fn each_font_file_goes_to_the_worker_once() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 60), Extra::None);
    viewport.restart_raster(DrawPlace::Thread);
    viewport.set_zoom(Zoom::Fixed(1.5), None);
    viewport.update();
    let first = viewport.next_raster_requests(&doc);
    assert!(
        !font_files(&first).is_empty(),
        "the new worker gets the fonts"
    );
    for request in first {
        viewport.take_raster_response(execute(request), 0.0);
    }

    caret_at(&mut doc, &mut viewport, 0, 0);
    type_text(&mut doc, &mut viewport, "a");
    viewport.set_zoom(Zoom::Fixed(1.25), None);
    viewport.update();
    let later = viewport.next_raster_requests(&doc);
    assert!(!later.is_empty(), "the edit and the zoom draw again");
    assert!(font_files(&later).is_empty(), "the worker holds the fonts");
}

#[test]
fn a_worker_that_lacks_the_fonts_gets_them_with_the_drawing_asked_again() {
    let (doc, mut viewport) = open(&lines(EXACT, 60), Extra::None);
    viewport.set_zoom(Zoom::Fixed(1.5), None);
    viewport.update();
    let mut lacking = RasterWorkerEngine::new();
    let no_time = || Duration::ZERO;
    let requests = viewport.next_raster_requests(&doc);
    assert!(
        font_files(&requests).is_empty(),
        "the client sent the fonts at the opening"
    );
    for request in requests {
        let response = lacking.execute(request, &no_time);
        assert!(
            !viewport.take_raster_response(response, 0.0),
            "the worker lacks the fonts"
        );
    }
    assert!(!viewport.lane.has_task(0), "the drawing waits again");

    let again = viewport.next_raster_requests(&doc);
    assert!(
        !font_files(&again).is_empty(),
        "the fonts go with the drawing"
    );
    let ended: usize = again
        .into_iter()
        .map(|request| lacking.execute(request, &no_time))
        .map(|response| usize::from(viewport.take_raster_response(response, 0.0)))
        .sum();
    assert!(ended > 0, "the worker draws the page");
    assert_eq!(viewport.draw_error(), None);
    assert!(first_dpi(&viewport) > 192, "the drawing of the zoom");
    let largest = largest_difference(&doc, &viewport);
    assert_eq!(largest, 0, "the drawing is the page, not {largest} off");
}

#[test]
fn a_worker_on_the_ui_thread_after_a_stop_draws_the_pages_again() {
    let (mut doc, mut viewport) = open(&lines(EXACT, 60), Extra::None);
    // A new worker first, so that the earlier worker's requests have the IDs of the next one's.
    viewport.restart_raster(DrawPlace::Thread);
    viewport.set_zoom(Zoom::Fixed(1.5), None);
    viewport.update();
    let earlier = viewport.next_raster_requests(&doc);
    let shown = first_image(&viewport);

    viewport.restart_raster(DrawPlace::UiThread);
    assert_eq!(viewport.raster_place(), DrawPlace::UiThread);
    let again = viewport.next_raster_requests(&doc);
    assert!(
        !font_files(&again).is_empty(),
        "the new worker gets the fonts"
    );
    let pages: HashSet<u32> = again
        .iter()
        .map(|request| request.identity.page_index)
        .collect();
    assert_eq!(
        pages.len(),
        1,
        "the UI thread draws one page between frames"
    );

    answer_unused(&mut viewport, earlier);
    assert!(first_image(&viewport).same_as(&shown));
    let ended: usize = again
        .into_iter()
        .map(|request| usize::from(viewport.take_raster_response(execute(request), 0.0)))
        .sum();
    assert_eq!(ended, 1, "the new worker's drawing ends");
    draw_all(&mut doc, &mut viewport);
    assert!(first_dpi(&viewport) > 192, "the drawing of the zoom");
    let largest = largest_difference(&doc, &viewport);
    assert_eq!(largest, 0, "the drawing is the page, not {largest} off");
}

#[test]
fn a_later_layout_stops_the_task_of_a_page_that_the_core_does_not_ask_for_again() {
    let (doc, _viewport) = open(&lines(EXACT, 60), Extra::None);
    let page = doc.engine_page(0).expect("the first page").clone();
    let mut lane = RasterLane::new(DrawPlace::Thread);
    let work = PageWork {
        index: 0,
        identity: FrameIdentity {
            layout_revision: 1,
            ..FrameIdentity::default()
        },
        page: Arc::new(page),
        drawing: None,
        preview: true,
    };
    let Started::Sent(requests) = lane.start(work, doc.fonts()) else {
        panic!("the preview needs the worker");
    };
    lane.page_changed(0, 2);
    assert!(!lane.has_task(0), "the later layout stops the task");
    for request in requests {
        assert!(matches!(lane.take(execute(request), 0.0), Taken::Nothing));
    }
    assert_eq!(lane.outstanding, 0, "the worker owes no pixels");
    assert!(lane.has_room(), "the task holds no room");
}
