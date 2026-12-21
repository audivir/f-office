//! Saving and exporting the document without holding up its editing or the drawing of its pages.
//!
//! Each save and each export works on one committed revision of the edit session
//! ([`DocumentRevision`]): the document as the last edit, undo or redo left it, without an input
//! method's composition. A host keeps an [`ExportTracker`] of the newest revision, the revision
//! that a save writes and the revision that the document's file holds, so that an edit made while
//! an older revision saves stays unsaved, and a save that fails leaves the document unsaved.
//!
//! - A [`DocxExportJob`] is the DOCX file of a revision, which the edit session writes alone, on
//!   the UI thread: it lays nothing out and updates no field, so it never waits for the layout of
//!   the pages after the viewport. The session's document cannot leave the UI thread, and a copy
//!   of it takes about as long as its file, so the file is written where the session lives and
//!   only its storing moves away.
//! - A [`PdfExportJob`] makes the PDF file of a revision: it lays out the whole DOCX file and
//!   writes its pages. It owns all that it holds, the file's bytes and the fonts, and reaches
//!   nothing of the editor, so it runs on any thread and answers with an [`ExportOutcome`]
//!   tagged with its revision.
//! - On the desktop, an [`ExportLane`] is a thread of its own that no page drawing shares: one
//!   stores a window's DOCX files in the order of its saves, and another makes its PDF files. In
//!   the browser, which gives the editor no thread, the PDF job and its outcome are the request
//!   and the answer of an export Worker, and the page's thread runs the job until that Worker
//!   exists.

use std::fmt;
#[cfg(not(target_family = "wasm"))]
use std::panic::AssertUnwindSafe;
#[cfg(not(target_family = "wasm"))]
use std::path::Path;
#[cfg(not(target_family = "wasm"))]
use std::sync::mpsc;

use f_office_docx::transaction::VersionId;
use f_office_fonts::FontDb;
#[cfg(not(target_family = "wasm"))]
use futures::channel::oneshot;

use crate::contract::{EditorSession, SourceHost};
use crate::doc::{DocSession, lay_out_file};
use crate::work::{self, Counter};

/// One committed revision of the edit session's document: the session's revision counter, which
/// each edit, undo and redo raises and nothing lowers (`EditorSession::revision`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentRevision(pub u64);

impl DocumentRevision {
    /// The revision of the document that `session` holds now.
    #[must_use]
    pub const fn of<H: SourceHost>(session: &EditorSession<H>) -> Self {
        Self(session.revision())
    }
}

/// The revisions of one document that its host keeps for its saves: the newest, the newest that
/// a save writes, and the newest that the document's file holds. Only the save of a revision
/// newer than the file's moves the file's revision, so a save that ends after a newer one, or
/// after a newer edit, never marks the newer edit saved.
///
/// When [`VersionId`]s are recorded (`*_version` methods), [`Self::is_dirty`] compares the
/// current content version against the saved/opened content version so undoing back to the
/// saved state clears dirty status, redoing marks it dirty again, and a branching edit after undo
/// allocates a fresh `VersionId` and stays dirty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportTracker {
    latest: DocumentRevision,
    latest_version: Option<VersionId>,
    saving: Option<DocumentRevision>,
    saved: DocumentRevision,
    saved_version: Option<VersionId>,
}

impl ExportTracker {
    /// The tracker of a document that its file holds as the document opened at `revision`, or of
    /// a new document, which has nothing to save until it is edited.
    #[must_use]
    pub const fn opened(revision: DocumentRevision) -> Self {
        Self {
            latest: revision,
            latest_version: None,
            saving: None,
            saved: revision,
            saved_version: None,
        }
    }

    /// The tracker of a document opened at `(revision, version)`, enabling exact undo-to-clean
    /// dirty tracking across edits, undo, redo, and branching edits.
    #[must_use]
    pub const fn opened_version(revision: DocumentRevision, version: VersionId) -> Self {
        Self {
            latest: revision,
            latest_version: Some(version),
            saving: None,
            saved: revision,
            saved_version: Some(version),
        }
    }

    /// Hears that the document reached `revision` by an edit, an undo or a redo.
    pub fn edited(&mut self, revision: DocumentRevision) {
        if revision > self.latest {
            self.latest = revision;
            self.latest_version = None;
        }
    }

    /// Hears that the document reached `(revision, version)` by an edit, an undo or a redo.
    pub fn edited_version(&mut self, revision: DocumentRevision, version: VersionId) {
        if revision >= self.latest {
            self.latest = revision;
            self.latest_version = Some(version);
        }
    }

    /// Hears that a save of `revision` started.
    pub fn save_started(&mut self, revision: DocumentRevision) {
        self.edited(revision);
        self.saving = Some(self.saving.map_or(revision, |saving| saving.max(revision)));
    }

    /// Hears that a save of `(revision, version)` started.
    pub fn save_started_version(&mut self, revision: DocumentRevision, version: VersionId) {
        self.edited_version(revision, version);
        self.saving = Some(self.saving.map_or(revision, |saving| saving.max(revision)));
    }

    /// Hears that the save of `revision` ended, `stored` when its file was stored. A stored
    /// revision newer than the file's becomes the file's; a save that failed changes nothing of
    /// what the file holds.
    pub fn save_finished(&mut self, revision: DocumentRevision, stored: bool) {
        self.save_finished_version(revision, None, stored);
    }

    /// Version-aware variant of [`Self::save_finished`].
    pub fn save_finished_version(
        &mut self,
        revision: DocumentRevision,
        version: Option<VersionId>,
        stored: bool,
    ) {
        if stored && revision >= self.saved {
            self.saved = revision;
            self.saved_version = version;
        }
        if self.saving == Some(revision) {
            self.saving = None;
        }
    }

    /// Whether the document has edits that its file does not hold.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        match (self.saved_version, self.latest_version) {
            (Some(saved_ver), Some(latest_ver)) => saved_ver != latest_ver,
            _ => self.saved.0 < self.latest.0,
        }
    }

    /// The newest revision of the document.
    #[must_use]
    pub const fn latest(&self) -> DocumentRevision {
        self.latest
    }

    /// The newest revision that a save writes now, none when no save runs.
    #[must_use]
    pub const fn saving(&self) -> Option<DocumentRevision> {
        self.saving
    }

    /// The revision that the document's file holds.
    #[must_use]
    pub const fn saved(&self) -> DocumentRevision {
        self.saved
    }
}

/// Why a save or an export failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportError {
    /// The edit session could not write the DOCX file.
    Docx(String),
    /// F-Office could not lay out the DOCX file.
    Layout(String),
    /// F-Office could not write the PDF file.
    Pdf(String),
    /// The host could not store the file.
    Store(String),
    /// The export lane stopped before it answered, as when its job panicked.
    LaneStopped,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Docx(error) => write!(f, "the DOCX file cannot be written: {error}"),
            Self::Layout(error) => write!(f, "the document cannot be laid out: {error}"),
            Self::Pdf(error) => write!(f, "F-Office cannot write the PDF: {error}"),
            Self::Store(error) => write!(f, "the file cannot be stored: {error}"),
            Self::LaneStopped => f.write_str("the export stopped before it answered"),
        }
    }
}

impl std::error::Error for ExportError {}

/// The answer of a save or an export: the revision that it worked on, and its result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportOutcome<T> {
    /// The revision that the job worked on.
    pub revision: DocumentRevision,
    /// What the job made, or why it failed.
    pub result: Result<T, ExportError>,
}

/// The DOCX file of one committed revision, which a host stores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocxExportJob {
    /// The revision that the file holds.
    pub revision: DocumentRevision,
    /// The file.
    pub bytes: Vec<u8>,
}

impl DocxExportJob {
    /// Writes the DOCX file of the revision that `session` holds, from the session alone: it lays
    /// nothing out and updates no field.
    ///
    /// # Errors
    ///
    /// [`ExportError::Docx`]: the session cannot write the file.
    pub fn capture<H: SourceHost>(session: &EditorSession<H>) -> Result<Self, ExportError> {
        let bytes = session
            .to_docx_bytes()
            .map_err(|error| ExportError::Docx(error.to_string()))?;
        work::count(Counter::SaveBytesWritten, bytes.len());
        Ok(Self {
            revision: DocumentRevision::of(session),
            bytes,
        })
    }

    /// Stores the file atomically at `path`, in place of what the path held.
    #[cfg(not(target_family = "wasm"))]
    #[must_use]
    pub fn write_file(self, path: &Path) -> ExportOutcome<()> {
        ExportOutcome {
            revision: self.revision,
            result: crate::host::desktop::atomic::write_atomic(path, &self.bytes)
                .map_err(|error| ExportError::Store(error.to_string())),
        }
    }
}

/// The PDF file of one committed revision, to make: the revision's DOCX file and the fonts that
/// lay it out. It owns all that it holds and reaches nothing of the editor.
#[derive(Clone)]
pub struct PdfExportJob {
    revision: DocumentRevision,
    docx: Vec<u8>,
    fonts: FontDb,
}

impl PdfExportJob {
    /// The job of the revision that `doc` holds, with its fonts; the DOCX file is written as for a
    /// save ([`DocxExportJob::capture`]), without the layout of the pages.
    ///
    /// # Errors
    ///
    /// [`ExportError::Docx`]: the session cannot write the file.
    pub fn capture(doc: &DocSession) -> Result<Self, ExportError> {
        let docx = doc
            .build_docx_bytes()
            .map_err(|error| ExportError::Docx(format!("{error:#}")))?;
        Ok(Self {
            revision: DocumentRevision::of(doc.session()),
            docx,
            fonts: doc.fonts().clone(),
        })
    }

    /// The revision that the PDF file shows.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    /// Lays out the whole DOCX file and writes its pages, with their links and the outline.
    #[must_use]
    pub fn run(self) -> ExportOutcome<Vec<u8>> {
        let result = lay_out_file(&self.docx, &self.fonts)
            .map_err(|error| ExportError::Layout(format!("{error:#}")))
            .and_then(|document| {
                document
                    .write_pdf()
                    .map(|pdf| pdf.value)
                    .map_err(|error| ExportError::Pdf(error.to_string()))
            });
        ExportOutcome {
            revision: self.revision,
            result,
        }
    }
}

/// A job of an export lane.
#[cfg(not(target_family = "wasm"))]
type LaneJob = Box<dyn FnOnce() + Send>;

/// A thread of its own that runs jobs one at a time, in the order given, and that no page drawing
/// shares. It starts at its first job; a job that panics gives no answer, and the lane goes on
/// with the next job. The thread ends when the lane is dropped and its jobs are done.
#[cfg(not(target_family = "wasm"))]
pub struct ExportLane {
    name: &'static str,
    jobs: Option<mpsc::Sender<LaneJob>>,
}

#[cfg(not(target_family = "wasm"))]
impl ExportLane {
    /// A lane whose thread is named after `name`; it starts no thread yet.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self { name, jobs: None }
    }

    /// Runs `job` on the lane after the jobs given before it. The receiver answers the job's
    /// value, or is canceled when the lane gives no answer: the job panicked, or the thread could
    /// not start.
    pub fn run<T: Send + 'static>(
        &mut self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (answer, answered) = oneshot::channel();
        let job: LaneJob = Box::new(move || {
            // The receiver may be gone, as when its window closed; the job is done anyway.
            let _ = answer.send(job());
        });
        if self.jobs.is_none() {
            self.jobs = self.start();
        }
        if let Some(jobs) = &self.jobs
            && jobs.send(job).is_err()
        {
            // The thread is gone: the job and its answer are dropped, and the next job starts a
            // new thread.
            self.jobs = None;
        }
        answered
    }

    /// Starts the lane's thread, none when the system refuses a thread.
    fn start(&self) -> Option<mpsc::Sender<LaneJob>> {
        let (jobs, queue) = mpsc::channel::<LaneJob>();
        std::thread::Builder::new()
            .name(format!("f-office-{}", self.name))
            .spawn(move || {
                for job in queue {
                    // A panic drops the job's answer, which cancels its receiver; the panic hook
                    // has printed it.
                    let _ = std::panic::catch_unwind(AssertUnwindSafe(job));
                }
            })
            .ok()?;
        Some(jobs)
    }
}

/// The outcome that `answered` gives for `revision`, or [`ExportError::LaneStopped`] when the
/// lane gave no answer.
#[cfg(not(target_family = "wasm"))]
pub async fn outcome_of<T>(
    revision: DocumentRevision,
    answered: oneshot::Receiver<ExportOutcome<T>>,
) -> ExportOutcome<T> {
    answered.await.unwrap_or_else(|_| ExportOutcome {
        revision,
        result: Err(ExportError::LaneStopped),
    })
}

#[cfg(test)]
#[cfg(not(target_family = "wasm"))]
mod tests;
