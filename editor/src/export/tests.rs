//! The saves and exports of one committed revision: the tracker keeps a newer edit unsaved, the
//! DOCX file needs no layout, the lanes answer with their revisions and do not wait for each
//! other, and a failed save leaves the document unsaved.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use futures::executor::block_on;

use super::{
    DocumentRevision, DocxExportJob, ExportError, ExportLane, ExportOutcome, ExportTracker,
    PdfExportJob, outcome_of,
};
use crate::contract::{EditorCommand, EditorSession};
use crate::doc::{DocSession, build_sample_docx, load_native_system_fonts};

/// How long a test waits for a lane's answer that must come while another lane is busy.
const ANSWER_WAIT: Duration = Duration::from_secs(30);

/// An edit session of `paragraphs`, whose pages nothing lays out.
fn session_of(paragraphs: &[&str]) -> EditorSession {
    let paragraphs: Vec<String> = paragraphs.iter().map(|text| (*text).to_owned()).collect();
    let file = build_sample_docx(&paragraphs).expect("the sample file");
    EditorSession::from_docx_bytes(&file).expect("the session")
}

/// Types `text` at the caret of `session`, and gives the revision of the edit.
fn type_text(session: &mut EditorSession, text: &str) -> DocumentRevision {
    session
        .dispatch(EditorCommand::InsertText(text.to_owned()))
        .expect("the edit");
    DocumentRevision::of(session)
}

/// The body text of the DOCX file `bytes`.
fn body_text(bytes: &[u8]) -> String {
    EditorSession::from_docx_bytes(bytes)
        .expect("the file opens")
        .source()
        .plain_text(None)
}

/// A path for one test's file in the system's temporary folder; the test removes the file.
fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "f-office-editor-export-{}-{name}.docx",
        std::process::id()
    ))
}

/// Stores `file` at `path` on `lane`, and waits for the answer.
fn store(lane: &mut ExportLane, file: DocxExportJob, path: &Path) -> ExportOutcome<()> {
    let path = path.to_path_buf();
    let revision = file.revision;
    block_on(outcome_of(
        revision,
        lane.run(move || file.write_file(&path)),
    ))
}

#[test]
fn a_save_of_an_older_revision_never_marks_a_newer_edit_saved() {
    let mut session = session_of(&["First paragraph"]);
    let opened = DocumentRevision::of(&session);
    let mut saves = ExportTracker::opened(opened);
    assert!(!saves.is_dirty());

    let first = type_text(&mut session, "Saved ");
    saves.edited(first);
    assert!(saves.is_dirty());
    let file = DocxExportJob::capture(&session).expect("the file");
    assert_eq!(file.revision, first);
    saves.save_started(file.revision);
    assert_eq!(saves.saving(), Some(first));

    // The person types on while the older revision is stored.
    let second = type_text(&mut session, "unsaved ");
    saves.edited(second);
    assert!(second > first);

    let path = temp_path("older-revision");
    let mut lane = ExportLane::new("test-file");
    let outcome = store(&mut lane, file, &path);
    assert_eq!(
        outcome,
        ExportOutcome {
            revision: first,
            result: Ok(())
        }
    );
    saves.save_finished(outcome.revision, outcome.result.is_ok());
    assert_eq!(saves.saved(), first);
    assert_eq!(saves.saving(), None);
    assert_eq!(saves.latest(), second);
    assert!(saves.is_dirty(), "the newer edit stays unsaved");
    let stored = body_text(&std::fs::read(&path).expect("the stored file"));
    assert!(stored.contains("Saved "), "{stored:?}");
    assert!(!stored.contains("unsaved"), "{stored:?}");

    // The save of the newer revision stores the newer edit too.
    let file = DocxExportJob::capture(&session).expect("the newer file");
    saves.save_started(file.revision);
    let outcome = store(&mut lane, file, &path);
    saves.save_finished(outcome.revision, outcome.result.is_ok());
    assert_eq!(saves.saved(), second);
    assert!(!saves.is_dirty());
    let stored = body_text(&std::fs::read(&path).expect("the stored file"));
    assert!(stored.contains("unsaved"), "{stored:?}");
    std::fs::remove_file(&path).expect("the test's file goes");
}

#[test]
fn saves_that_end_out_of_order_keep_the_newest_stored_revision() {
    let mut saves = ExportTracker::opened(DocumentRevision(0));
    saves.save_started(DocumentRevision(1));
    saves.save_started(DocumentRevision(2));
    assert_eq!(saves.latest(), DocumentRevision(2));
    assert_eq!(saves.saving(), Some(DocumentRevision(2)));

    // The newer save ends first, and the older one after it.
    saves.save_finished(DocumentRevision(2), true);
    assert_eq!(saves.saving(), None);
    saves.save_finished(DocumentRevision(1), true);
    assert_eq!(saves.saved(), DocumentRevision(2));
    assert!(!saves.is_dirty());

    // An older save that ends while a newer one runs leaves the newer one running.
    saves.edited(DocumentRevision(3));
    saves.save_started(DocumentRevision(3));
    saves.edited(DocumentRevision(4));
    saves.save_started(DocumentRevision(4));
    saves.save_finished(DocumentRevision(3), true);
    assert_eq!(saves.saving(), Some(DocumentRevision(4)));
    assert_eq!(saves.saved(), DocumentRevision(3));
    assert!(saves.is_dirty());
}

#[test]
fn undo_back_to_clean_state_clears_dirty_while_redo_and_branching_edits_stay_dirty() {
    let mut session = session_of(&["Initial"]);
    let opened_rev = DocumentRevision::of(&session);
    let opened_ver = session.source().version();
    let mut saves = ExportTracker::opened_version(opened_rev, opened_ver);
    assert!(!saves.is_dirty());

    // Type -> dirty.
    let first_rev = type_text(&mut session, "A");
    let first_ver = session.source().version();
    saves.edited_version(first_rev, first_ver);
    assert!(saves.is_dirty());

    // Undo back to initial version -> clean again!
    session.dispatch(EditorCommand::Undo).expect("undo");
    saves.edited_version(DocumentRevision::of(&session), session.source().version());
    assert!(!saves.is_dirty(), "undo to initial version must be clean");

    // Redo -> dirty again!
    session.dispatch(EditorCommand::Redo).expect("redo");
    saves.edited_version(DocumentRevision::of(&session), session.source().version());
    assert!(saves.is_dirty(), "redo past initial version must be dirty");

    // Undo back to clean, then make a branching edit at the same depth -> still dirty!
    session.dispatch(EditorCommand::Undo).expect("undo");
    saves.edited_version(DocumentRevision::of(&session), session.source().version());
    assert!(!saves.is_dirty());
    let branch_rev = type_text(&mut session, "B");
    let branch_ver = session.source().version();
    assert_ne!(branch_ver, first_ver);
    saves.edited_version(branch_rev, branch_ver);
    assert!(
        saves.is_dirty(),
        "branching edit after undo must allocate a new version and stay dirty"
    );

    // Save at branch_ver -> clean; edit -> dirty; undo to branch_ver -> clean; undo past
    // saved point -> dirty; redo back to branch_ver -> clean.
    saves.save_started_version(branch_rev, branch_ver);
    saves.save_finished_version(branch_rev, Some(branch_ver), true);
    assert!(!saves.is_dirty());

    session.break_undo_coalescing();
    let after_save_rev = type_text(&mut session, "C");
    let after_save_ver = session.source().version();
    saves.edited_version(after_save_rev, after_save_ver);
    assert!(saves.is_dirty());

    session
        .dispatch(EditorCommand::Undo)
        .expect("undo to saved");
    saves.edited_version(DocumentRevision::of(&session), session.source().version());
    assert!(!saves.is_dirty(), "undo to saved version must be clean");

    session
        .dispatch(EditorCommand::Undo)
        .expect("undo past saved");
    saves.edited_version(DocumentRevision::of(&session), session.source().version());
    assert!(
        saves.is_dirty(),
        "undo past saved version must be dirty again"
    );

    session
        .dispatch(EditorCommand::Redo)
        .expect("redo to saved");
    saves.edited_version(DocumentRevision::of(&session), session.source().version());
    assert!(!saves.is_dirty(), "redo to saved version must be clean");
}

#[test]
fn a_docx_job_writes_the_committed_revision_without_any_layout() {
    // The session has no layout engine at all: nothing lays out its pages, its fields or the
    // pages after a viewport.
    let mut session = session_of(&["Body text", "A second paragraph"]);
    let revision = type_text(&mut session, "Edited ");
    let file = DocxExportJob::capture(&session).expect("the file");
    assert_eq!(file.revision, revision);
    let text = body_text(&file.bytes);
    assert!(text.starts_with("Edited Body text"), "{text:?}");
    assert!(text.contains("A second paragraph"), "{text:?}");
}

#[test]
fn docx_and_pdf_jobs_on_their_lanes_answer_with_their_revisions() {
    let (fonts, face_count) = load_native_system_fonts();
    let paragraphs = vec!["Export lanes".to_owned(), "A second paragraph.".to_owned()];
    let mut doc = DocSession::new(fonts, face_count, paragraphs).expect("the document");
    let opened = DocumentRevision::of(doc.session());
    doc.dispatch(EditorCommand::InsertText("PDF ".to_owned()))
        .expect("the edit");
    let pdf_job = PdfExportJob::capture(&doc).expect("the PDF job");
    let pdf_revision = pdf_job.revision();
    assert!(pdf_revision > opened);
    doc.dispatch(EditorCommand::InsertText("New ".to_owned()))
        .expect("the edit");
    let file = DocxExportJob::capture(doc.session()).expect("the file");
    let file_revision = file.revision;
    assert!(file_revision > pdf_revision);

    let (mut file_lane, mut pdf_lane) = (ExportLane::new("test-file"), ExportLane::new("test-pdf"));
    let pdf = pdf_lane.run(move || pdf_job.run());
    let path = temp_path("both-lanes");
    let stored = store(&mut file_lane, file, &path);
    let pdf = block_on(outcome_of(pdf_revision, pdf));

    assert_eq!(
        stored,
        ExportOutcome {
            revision: file_revision,
            result: Ok(())
        }
    );
    assert_eq!(pdf.revision, pdf_revision);
    let pdf = pdf.result.expect("the PDF file");
    assert!(pdf.starts_with(b"%PDF-"), "not a PDF file");
    let stored = body_text(&std::fs::read(&path).expect("the stored file"));
    assert!(stored.starts_with("PDF New Export lanes"), "{stored:?}");
    std::fs::remove_file(&path).expect("the test's file goes");
}

#[test]
fn a_save_ends_while_the_pdf_lane_is_busy() {
    let (mut file_lane, mut pdf_lane) = (ExportLane::new("test-file"), ExportLane::new("test-pdf"));
    let (release, released) = mpsc::channel::<()>();
    // A PDF job that runs until the test releases it.
    let busy = pdf_lane.run(move || released.recv().is_ok());

    let session = session_of(&["Saved while an export runs"]);
    let file = DocxExportJob::capture(&session).expect("the file");
    let revision = file.revision;
    let path = temp_path("busy-pdf-lane");
    let (done, finished) = mpsc::channel();
    let target = path.clone();
    let _answer = file_lane.run(move || done.send(file.write_file(&target)));
    let stored = finished
        .recv_timeout(ANSWER_WAIT)
        .expect("the save ends while the PDF lane is busy");
    assert_eq!(
        stored,
        ExportOutcome {
            revision,
            result: Ok(())
        }
    );

    release.send(()).expect("the PDF job waits");
    assert_eq!(block_on(busy), Ok(true));
    std::fs::remove_file(&path).expect("the test's file goes");
}

#[test]
fn one_lane_stores_the_saves_of_a_file_in_their_order() {
    let mut session = session_of(&["Ordered saves"]);
    let mut lane = ExportLane::new("test-file");
    let path = temp_path("ordered");
    type_text(&mut session, "one ");
    let older = DocxExportJob::capture(&session).expect("the older file");
    type_text(&mut session, "two ");
    let newer = DocxExportJob::capture(&session).expect("the newer file");
    let newer_bytes = newer.bytes.clone();
    let (older_path, newer_path) = (path.clone(), path.clone());
    let first = lane.run(move || older.write_file(&older_path));
    let second = lane.run(move || newer.write_file(&newer_path));
    // Waiting for the second answer first: the lane runs the older save first anyway.
    assert!(block_on(second).expect("the newer save").result.is_ok());
    assert!(block_on(first).expect("the older save").result.is_ok());
    assert_eq!(std::fs::read(&path).expect("the stored file"), newer_bytes);
    std::fs::remove_file(&path).expect("the test's file goes");
}

#[test]
fn a_failed_save_keeps_the_document_unsaved() {
    let mut session = session_of(&["Unsaved"]);
    let opened = DocumentRevision::of(&session);
    let mut saves = ExportTracker::opened(opened);
    let revision = type_text(&mut session, "edit ");
    saves.edited(revision);
    let file = DocxExportJob::capture(&session).expect("the file");
    saves.save_started(file.revision);

    // A folder that does not exist: the file cannot be stored.
    let missing = std::env::temp_dir()
        .join(format!(
            "f-office-editor-export-{}-missing",
            std::process::id()
        ))
        .join("file.docx");
    let mut lane = ExportLane::new("test-file");
    let outcome = store(&mut lane, file, &missing);
    assert_eq!(outcome.revision, revision);
    assert!(
        matches!(outcome.result, Err(ExportError::Store(_))),
        "{outcome:?}"
    );
    saves.save_finished(outcome.revision, outcome.result.is_ok());
    assert!(saves.is_dirty());
    assert_eq!(saves.saved(), opened);
    assert_eq!(saves.saving(), None);
}

#[test]
fn a_job_that_panics_answers_that_the_lane_stopped_and_the_lane_goes_on() {
    let mut lane = ExportLane::new("test-panic");
    let revision = DocumentRevision(7);
    let stopped = lane.run(|| -> ExportOutcome<()> { panic!("an export job fails") });
    assert_eq!(
        block_on(outcome_of(revision, stopped)),
        ExportOutcome {
            revision,
            result: Err(ExportError::LaneStopped)
        }
    );
    assert_eq!(block_on(lane.run(|| 42)), Ok(42));
}
