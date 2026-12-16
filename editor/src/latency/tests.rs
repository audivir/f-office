//! The rules of the input ledger on frames that the tests make: when a canvas update shows an
//! input, how each input ends, and what the report counts.

use f_office_docx::transaction::VersionId;

use super::{
    CanvasFrame, CanvasPage, Disposition, FrameIdentity, HANDLER_SOURCE, InputLedger, Publication,
    RECORDS_KEPT, RasterEvent, command_name, event_input,
};
use crate::contract::{EditorCommand, EditorSession};

/// The versions of a blank document's source before and after an edit.
fn versions() -> (VersionId, VersionId) {
    let mut session = EditorSession::blank().expect("a blank document");
    let before = session.source().version();
    session
        .dispatch(EditorCommand::InsertText("a".to_owned()))
        .expect("the edit");
    (before, session.source().version())
}

/// A drawing of the layout revision `layout_revision` at the viewport generation `generation`, of
/// the first document epoch.
fn drawing(layout_revision: u64, generation: u64) -> CanvasPage {
    CanvasPage::Drawing(FrameIdentity {
        layout_revision,
        viewport_generation: generation,
        ..FrameIdentity::default()
    })
}

/// A frame of the first document epoch and viewport generation that shows `pages`.
fn frame(pages: Vec<(usize, CanvasPage)>) -> CanvasFrame {
    CanvasFrame {
        document_epoch: 0,
        viewport_generation: 0,
        pages,
    }
}

/// Types a letter at `at`, whose layout of the revision `layout_revision` changed page 1, and
/// after which the source's version is `version`; returns the input's number.
fn typed(ledger: &mut InputLedger, at: f64, layout_revision: u64, version: VersionId) -> u64 {
    let id = ledger.begin("keydown", at, at);
    ledger.command(at, &EditorCommand::InsertText("a".to_owned()));
    ledger.changed(version);
    let layout = Publication {
        document_epoch: 0,
        layout_revision,
        pages: vec![1],
    };
    ledger.published(at, &layout, version);
    id
}

#[test]
fn one_event_that_reaches_two_handlers_is_one_input() {
    let mut ledger = InputLedger::default();
    let first = ledger.begin("keydown", 10.0, 11.0);
    assert_eq!(ledger.begin("keydown", 10.0, 12.0), first);
    assert_ne!(ledger.begin("keydown", 13.0, 13.0), first);
    let handler = ledger.begin(HANDLER_SOURCE, 20.0, 20.0);
    assert_ne!(ledger.begin(HANDLER_SOURCE, 20.0, 20.0), handler);
}

#[test]
fn a_frame_shows_an_input_only_with_drawings_of_its_layout_and_of_the_frame_s_generation() {
    let (_, after) = versions();
    let mut ledger = InputLedger::default();
    typed(&mut ledger, 10.0, 5, after);
    let record = ledger.report(10.0).records.remove(0);
    let cases = [
        (vec![(0, drawing(0, 0)), (1, drawing(4, 0))], false),
        (vec![(1, drawing(5, 1))], false),
        (vec![(1, CanvasPage::Preview)], false),
        (vec![(1, CanvasPage::Blank)], false),
        (vec![(0, drawing(0, 1)), (1, drawing(5, 0))], false),
        (vec![(0, CanvasPage::Preview), (1, drawing(5, 0))], true),
        (vec![(0, CanvasPage::Blank), (1, drawing(6, 0))], true),
        (vec![(0, drawing(0, 0))], true),
    ];
    for (pages, shown) in cases {
        let frame = frame(pages);
        assert_eq!(record.shown_in(&frame), shown, "{frame:?}");
    }
    let mut other_document = frame(vec![(1, drawing(5, 0))]);
    other_document.document_epoch = 1;
    assert!(!record.shown_in(&other_document));
}

#[test]
fn the_newest_input_of_a_frame_is_presented_alone_and_the_others_coalesced() {
    let (_, after) = versions();
    let mut ledger = InputLedger::default();
    let ids: Vec<u64> = (1..=3)
        .map(|revision| typed(&mut ledger, 10.0 * revision as f64, revision, after))
        .collect();
    ledger.canvas_updated(50.0, &frame(vec![(1, drawing(2, 0))]));
    let shown = ledger.summary(50.0);
    assert_eq!(
        (shown.waiting, shown.shown, shown.unpresented),
        (1, 2, 1),
        "the frame of layout 2 shows the first two inputs, which wait for the rendering \
         opportunity, and not the third"
    );
    ledger.presented(66.0);
    let report = ledger.report(66.0);
    assert_eq!(
        report.summary.waiting, 1,
        "the third input waits for its layout"
    );
    ledger.canvas_updated(70.0, &frame(vec![(1, drawing(3, 0))]));
    ledger.presented(86.0);
    let report = ledger.report(86.0);
    let dispositions: Vec<Option<Disposition>> = ids
        .iter()
        .map(|&id| {
            report
                .records
                .iter()
                .find(|record| record.id == id)
                .and_then(|record| record.disposition)
        })
        .collect();
    assert_eq!(
        dispositions,
        [
            Some(Disposition::PresentedCoalesced),
            Some(Disposition::PresentedIndividually),
            Some(Disposition::PresentedIndividually),
        ]
    );
    let first = &report.records[0];
    assert_eq!(
        (
            first.input_to_canvas_update_ms(),
            first.input_to_visible_frame_ms()
        ),
        (Some(40.0), Some(56.0))
    );
    assert_eq!(
        first.presented_by.map(|identity| identity.layout_revision),
        Some(2)
    );
    assert!((report.summary.coalescing_rate - 1.0 / 3.0).abs() < 1e-9);
    assert_eq!((report.summary.unpresented, report.summary.waiting), (0, 0));
}

#[test]
fn an_input_that_changed_nothing_ends_at_the_next_frame_without_a_canvas_update() {
    let (_, after) = versions();
    let mut ledger = InputLedger::default();
    let still = ledger.begin("pointermove", 10.0, 11.0);
    assert!(
        ledger.unchanged(12.0),
        "a move that changed nothing waits for no canvas update"
    );
    let typed = typed(&mut ledger, 20.0, 1, after);
    assert!(
        !ledger.unchanged(21.0),
        "an input that changed the document waits for the drawings of its pages"
    );
    ledger.begin("pointermove", 22.0, 22.0);
    ledger.command(23.0, &EditorCommand::SelectAll);
    assert!(
        !ledger.unchanged(24.0),
        "an input that gave a command waits for a canvas update"
    );
    ledger.presented(26.0);
    let report = ledger.report(26.0);
    let record = report
        .records
        .iter()
        .find(|record| record.id == still)
        .expect("the move ended");
    assert_eq!(
        (
            record.disposition,
            record.input_to_canvas_update_ms(),
            record.input_to_visible_frame_ms()
        ),
        (
            Some(Disposition::PresentedIndividually),
            Some(2.0),
            Some(16.0)
        ),
        "the move ends at the next frame's presentation opportunity, as the canvas shows it"
    );
    assert_eq!(
        (
            report.summary.waiting,
            report.summary.count(Disposition::PresentedIndividually)
        ),
        (2, 1),
        "the letter {typed} and the command wait for their canvas updates"
    );
}

#[test]
fn the_raster_stamps_come_from_the_drawings_of_the_input_s_pages_and_document() {
    let (_, after) = versions();
    let mut ledger = InputLedger::default();
    let id = typed(&mut ledger, 10.0, 5, after);
    let drawn = |page, layout_revision, document_epoch| RasterEvent::Drawn {
        page,
        identity: FrameIdentity {
            document_epoch,
            layout_revision,
            ..FrameIdentity::default()
        },
        raster_ms: 7.0,
    };
    ledger.raster(
        12.0,
        &[
            RasterEvent::Submitted {
                page: 0,
                layout_revision: 5,
            },
            RasterEvent::Submitted {
                page: 1,
                layout_revision: 4,
            },
            drawn(1, 5, 1),
            drawn(0, 5, 0),
        ],
    );
    let stamps = ledger.report(12.0).records[0].stamps;
    assert_eq!(
        (stamps.raster_submitted_at, stamps.raster_ready_at),
        (None, None)
    );
    ledger.raster(
        14.0,
        &[RasterEvent::Submitted {
            page: 1,
            layout_revision: 5,
        }],
    );
    ledger.raster(
        16.0,
        &[RasterEvent::Submitted {
            page: 1,
            layout_revision: 6,
        }],
    );
    ledger.raster(30.0, &[drawn(1, 6, 0)]);
    let record = ledger.report(30.0).records.remove(0);
    assert_eq!(record.id, id);
    assert_eq!(
        (
            record.stamps.raster_submitted_at,
            record.stamps.raster_ready_at,
            record.worker_raster_ms
        ),
        (Some(14.0), Some(30.0), Some(7.0))
    );
}

#[test]
fn an_undo_supersedes_the_waiting_edits_that_it_took_back() {
    let (before, after) = versions();
    let mut ledger = InputLedger::default();
    let edit = typed(&mut ledger, 10.0, 1, after);
    let scroll = ledger.begin("wheel", 15.0, 15.0);
    let undo = ledger.begin("keydown", 20.0, 20.0);
    ledger.command(20.0, &EditorCommand::Undo);
    ledger.changed(before);
    let layout = Publication {
        document_epoch: 0,
        layout_revision: 2,
        pages: vec![1],
    };
    ledger.published(20.0, &layout, before);
    let report = ledger.report(20.0);
    let disposition = |id| {
        report
            .records
            .iter()
            .find(|record| record.id == id)
            .and_then(|record| record.disposition)
    };
    assert_eq!(disposition(edit), Some(Disposition::Superseded));
    assert_eq!((disposition(scroll), disposition(undo)), (None, None));
    assert_eq!(report.summary.unpresented, 3);
}

#[test]
fn the_cancel_of_a_composition_cancels_the_compositions_before_it() {
    let (_, after) = versions();
    let mut ledger = InputLedger::default();
    let composing = ledger.begin("compositionupdate", 10.0, 10.0);
    let preedit = EditorCommand::ImePreedit {
        text: "ka".to_owned(),
        cursor_utf8: None,
    };
    ledger.command(10.0, &preedit);
    ledger.changed(after);
    let typing = typed(&mut ledger, 15.0, 1, after);
    let cancel = ledger.begin("compositionend", 20.0, 20.0);
    ledger.command(20.0, &EditorCommand::ImeCancel);
    ledger.changed(after);
    let report = ledger.report(20.0);
    let disposition = |id| {
        report
            .records
            .iter()
            .find(|record| record.id == id)
            .and_then(|record| record.disposition)
    };
    assert_eq!(disposition(composing), Some(Disposition::Cancelled));
    assert_eq!((disposition(typing), disposition(cancel)), (None, None));
}

#[test]
fn a_new_document_cancels_every_input_that_waits_and_its_frames_show_the_new_epoch() {
    let (_, after) = versions();
    let mut ledger = InputLedger::default();
    let presenting = typed(&mut ledger, 10.0, 1, after);
    let waiting = typed(&mut ledger, 12.0, 2, after);
    ledger.canvas_updated(14.0, &frame(vec![(1, drawing(1, 0))]));
    ledger.new_document(1);
    let opened = ledger.begin(HANDLER_SOURCE, 20.0, 20.0);
    let report = ledger.report(20.0);
    assert_eq!(report.summary.count(Disposition::Cancelled), 2);
    for id in [presenting, waiting] {
        let record = report.records.iter().find(|record| record.id == id);
        assert_eq!(
            record.and_then(|record| record.disposition),
            Some(Disposition::Cancelled)
        );
    }
    let canvas_update = |ledger: &mut InputLedger, at: f64| {
        let report = ledger.report(at);
        let record = report.records.iter().find(|record| record.id == opened);
        record.and_then(|record| record.stamps.canvas_updated_at)
    };
    let mut next = frame(Vec::new());
    ledger.canvas_updated(30.0, &next);
    assert_eq!(
        canvas_update(&mut ledger, 30.0),
        None,
        "a frame of the document before"
    );
    next.document_epoch = 1;
    ledger.canvas_updated(31.0, &next);
    assert_eq!(canvas_update(&mut ledger, 31.0), Some(31.0));
}

#[test]
fn an_input_that_no_frame_shows_times_out() {
    let (_, after) = versions();
    let mut ledger = InputLedger::new(100.0);
    typed(&mut ledger, 10.0, 1, after);
    assert_eq!(ledger.summary(110.0).waiting, 1);
    let report = ledger.report(110.5);
    assert_eq!(
        (
            report.summary.count(Disposition::TimedOut),
            report.summary.unpresented
        ),
        (1, 1)
    );
    assert_eq!(report.records[0].disposition, Some(Disposition::TimedOut));
}

#[test]
fn the_ledger_keeps_the_records_of_its_last_inputs_and_counts_all() {
    let mut ledger = InputLedger::new(1.0);
    for _ in 0..RECORDS_KEPT + 3 {
        ledger.begin(HANDLER_SOURCE, 0.0, 0.0);
    }
    let report = ledger.report(10.0);
    assert_eq!(report.records.len(), RECORDS_KEPT);
    assert_eq!(report.records[0].id, 4);
    assert_eq!(
        report.summary.count(Disposition::TimedOut),
        u64::try_from(RECORDS_KEPT + 3).expect("a count")
    );
}

#[test]
fn a_command_s_name_holds_none_of_its_text() {
    assert_eq!(
        command_name(&EditorCommand::InsertText("private words".to_owned())),
        "InsertText"
    );
    assert_eq!(command_name(&EditorCommand::Undo), "Undo");
    let preedit = EditorCommand::ImePreedit {
        text: "secret".to_owned(),
        cursor_utf8: Some(2),
    };
    assert_eq!(command_name(&preedit), "ImePreedit");
}

#[test]
fn the_summary_counts_the_waiting_inputs_as_unpresented_and_names_the_last_presented() {
    let (_, after) = versions();
    let mut ledger = InputLedger::default();
    typed(&mut ledger, 10.0, 1, after);
    let second = typed(&mut ledger, 20.0, 2, after);
    ledger.canvas_updated(30.0, &frame(vec![(1, drawing(2, 0))]));
    ledger.presented(40.0);
    typed(&mut ledger, 50.0, 3, after);
    let summary = ledger.summary(60.0);
    assert_eq!(summary.count(Disposition::PresentedIndividually), 1);
    assert_eq!(summary.count(Disposition::PresentedCoalesced), 1);
    assert_eq!(summary.waiting, 1);
    assert_eq!(summary.unpresented, 1);
    assert!((summary.coalescing_rate - 0.5).abs() < 1e-9);
    let last = summary.last_presented.expect("a presented input");
    assert_eq!(last.id, second);
    assert_eq!(last.input_to_visible_frame_ms(), Some(20.0));
}

#[test]
fn a_key_s_text_input_composition_and_paste_belong_to_the_input_of_its_keydown() {
    let mut key_down = None;
    assert_eq!(
        event_input("keydown", 10.0, &mut key_down),
        Some(("keydown", 10.0))
    );
    for kind in [
        "beforeinput",
        "input",
        "compositionstart",
        "compositionupdate",
        "compositionend",
        "paste",
        "cut",
    ] {
        assert_eq!(
            event_input(kind, 12.0, &mut key_down),
            Some(("keydown", 10.0)),
            "{kind}"
        );
    }
    assert_eq!(
        event_input("pointerdown", 13.0, &mut key_down),
        Some(("pointerdown", 13.0))
    );
    assert_eq!(
        event_input("keydown", 20.0, &mut key_down),
        Some(("keydown", 20.0)),
        "a key's repeat is an input of its own"
    );
    assert_eq!(
        event_input("input", 21.0, &mut key_down),
        Some(("keydown", 20.0))
    );
    assert_eq!(event_input("keyup", 30.0, &mut key_down), None);
    assert_eq!(
        event_input("input", 40.0, &mut key_down),
        Some(("input", 40.0)),
        "an input after the key's release, as from a dictation, is an input of its own"
    );
}
