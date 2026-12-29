//! The headless core of an editor session (**Document editor**): the one editable source of the
//! document that its host owns, the selection, the tracked ranges that a program holds, the
//! undo step that groups a program's edits, and the save. It knows no view, no zoom and no
//! dialog, so that a command, a server tool, a web worker and an editor's session change a
//! document through the same code.

use std::fmt;
use std::sync::Arc;

use f_office::transaction::{
    Commit, DocumentProtection, Edit, EditRange, HistoryMode, SourceDocument,
};
use f_office::{BlankDocument, Limits, Options, PreparedDocument, WriteError, blank_document};

use super::ranges::{Ends, TrackedRanges};
use super::session::OpenError;
use super::{EditRefusal, Selection, SourceHost};

/// Why a document editor saved nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SaveError {
    /// The document is open read-only ([`DocumentEditor::set_read_only`]).
    ReadOnly,
    /// The package could not be written.
    Write(WriteError),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadOnly => f.write_str("the document is open read-only"),
            Self::Write(error) => write!(f, "the document could not be written: {error}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// The edits of [`DocumentEditor::transaction`] so far.
#[derive(Debug, Default)]
struct Group {
    /// The commits of the edits as one, once one was made.
    commit: Option<Commit>,
}

/// A document that a program edits without a view (**Document editor**): the source that its
/// host `H` owns, the selection and the tracked ranges, which every transaction, undo and redo
/// moves with the text.
#[derive(Debug)]
pub struct DocumentEditor<H = SourceDocument> {
    pub(super) host: H,
    /// The package that the source was read from, which a save writes again with the changed
    /// parts.
    original: Arc<[u8]>,
    pub(super) selection: Selection,
    pub(super) ranges: TrackedRanges,
    pub(super) revision: u64,
    /// The step of the history that [`Self::transaction`] holds open.
    step: Option<Group>,
    read_only: bool,
}

impl DocumentEditor<SourceDocument> {
    /// The editor of the DOCX file `bytes`, whose source is its own host.
    ///
    /// # Errors
    ///
    /// Returns [`OpenError::Read`] when the file cannot be read, and [`OpenError::NoBody`] when
    /// its body holds no paragraph.
    pub fn from_docx_bytes(bytes: &[u8]) -> Result<Self, OpenError> {
        let source = PreparedDocument::open(bytes, &Options::default())
            .and_then(|prepared| prepared.source_document())
            .map_err(OpenError::Read)?;
        Self::new(source, bytes).map_err(|_| OpenError::NoBody)
    }

    /// The editor of a new blank document.
    ///
    /// # Errors
    ///
    /// Returns [`OpenError::Blank`] when the blank document cannot be made, and the errors of
    /// [`Self::from_docx_bytes`].
    pub fn blank() -> Result<Self, OpenError> {
        let bytes = blank_document(&BlankDocument::default()).map_err(OpenError::Blank)?;
        Self::from_docx_bytes(&bytes)
    }
}

impl<H: SourceHost> DocumentEditor<H> {
    /// The editor of the source that `host` owns, read from the package `original`, with the
    /// caret at the start of its body.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::InvalidPosition`] when the body holds no paragraph.
    pub fn new(host: H, original: impl Into<Arc<[u8]>>) -> Result<Self, EditRefusal> {
        let start = host.source().start().ok_or(EditRefusal::InvalidPosition)?;
        Ok(Self {
            host,
            original: original.into(),
            selection: Selection::caret(start),
            ranges: TrackedRanges::default(),
            revision: 0,
            step: None,
            read_only: false,
        })
    }

    /// The owner of the source.
    #[must_use]
    pub const fn host(&self) -> &H {
        &self.host
    }

    /// The current version of the source.
    #[must_use]
    pub fn source(&self) -> &SourceDocument {
        self.host.source()
    }

    /// The number of the editor's transactions, undos and redos, which rises with each.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// The caret or the selection.
    #[must_use]
    pub const fn selection(&self) -> Selection {
        self.selection
    }

    /// Whether the document is open read-only.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Opens the document read-only, or for writing. As in Word, a document that is open
    /// read-only still takes edits, and only [`Self::save`] refuses.
    pub const fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// The edits that the document's own protection leaves to a reader, none for a document
    /// that is not protected.
    #[must_use]
    pub fn protection(&self) -> Option<DocumentProtection> {
        self.source().protection()
    }

    /// The DOCX file of the current version, to write in the place of the file that was opened.
    ///
    /// # Errors
    ///
    /// Returns [`SaveError::ReadOnly`] while the document is open read-only, and the package
    /// writer's error.
    pub fn save(&self) -> Result<Vec<u8>, SaveError> {
        if self.read_only {
            return Err(SaveError::ReadOnly);
        }
        self.to_docx_bytes().map_err(SaveError::Write)
    }

    /// The DOCX file of the current version, to write as a copy: the package that the editor
    /// opened, with the main part and the parts that the transactions changed or added. Every
    /// other part, such as the VBA project of a macro-enabled document, keeps its bytes.
    ///
    /// # Errors
    ///
    /// Returns the package writer's error when the package cannot be written.
    pub fn to_docx_bytes(&self) -> Result<Vec<u8>, WriteError> {
        self.source()
            .write_package(&self.original, &Limits::default())
    }

    /// Runs `edits` with every transaction that it makes as one step of the history, so that
    /// one undo takes all of them back, also when `edits` stopped in the middle of its work. A
    /// transaction within another joins it.
    pub fn transaction<R>(&mut self, edits: impl FnOnce(&mut Self) -> R) -> R {
        self.grouped(edits).0
    }

    /// [`Self::transaction`], with the commits that it made as one, none when it changed
    /// nothing or joined another.
    pub(super) fn grouped<R>(&mut self, edits: impl FnOnce(&mut Self) -> R) -> (R, Option<Commit>) {
        if self.step.is_some() {
            return (edits(self), None);
        }
        self.step = Some(Group::default());
        let result = edits(self);
        let commit = self.step.take().and_then(|group| group.commit);
        (result, commit)
    }

    /// Makes the version before the last step of the history current again, with the selection
    /// before it.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::NothingToUndo`] when no step is left, [`EditRefusal::NotAllowed`]
    /// within a [`Self::transaction`], whose step is still open, and the host's failure.
    pub fn undo(&mut self) -> Result<(), EditRefusal> {
        self.undo_step().map(|_| ())
    }

    /// Makes the version after the last undone step current again, with the selection after it.
    ///
    /// # Errors
    ///
    /// Returns [`EditRefusal::NothingToRedo`] when no undone step is left,
    /// [`EditRefusal::NotAllowed`] within a [`Self::transaction`], and the host's failure.
    pub fn redo(&mut self) -> Result<(), EditRefusal> {
        self.redo_step().map(|_| ())
    }

    pub(super) fn undo_step(&mut self) -> Result<Commit, EditRefusal> {
        self.check_no_group()?;
        let commit = self
            .host
            .undo()
            .map_err(Into::into)?
            .ok_or(EditRefusal::NothingToUndo)?;
        self.after_history(&commit);
        Ok(commit)
    }

    pub(super) fn redo_step(&mut self) -> Result<Commit, EditRefusal> {
        self.check_no_group()?;
        let commit = self
            .host
            .redo()
            .map_err(Into::into)?
            .ok_or(EditRefusal::NothingToRedo)?;
        self.after_history(&commit);
        Ok(commit)
    }

    const fn check_no_group(&self) -> Result<(), EditRefusal> {
        if self.step.is_some() {
            return Err(EditRefusal::NotAllowed);
        }
        Ok(())
    }

    fn after_history(&mut self, commit: &Commit) {
        self.follow(commit);
        if let Some(selection) = commit.selection {
            self.selection = Selection::of(selection);
        }
    }

    /// Runs `edits` as one transaction with `before` the selection before it, recorded in the
    /// history as `mode` says, or in the open step of [`Self::transaction`], and moves the
    /// tracked ranges with it. The selection stays where it was: the caller moves it.
    pub(super) fn apply(
        &mut self,
        edits: &[Edit],
        before: EditRange,
        mode: HistoryMode,
    ) -> Result<Commit, EditRefusal> {
        let ends = self.ranges.before(edits, self.host.source());
        self.apply_moving(edits, (before, mode), ends)
    }

    /// Ends the composition that the source shows with `edits`, as one transaction with `before`
    /// the selection before it. The places of `edits` are places of the committed version, and
    /// the tracked ranges moved to the shown one as the composition started.
    pub(super) fn commit_composition(
        &mut self,
        edits: &[Edit],
        before: EditRange,
    ) -> Result<Commit, EditRefusal> {
        let ends = self.ranges.ends_now();
        self.apply_moving(edits, (before, HistoryMode::New), ends)
    }

    /// Shows `edits` as the composition of an input method over the committed version, which
    /// `starts` when the source shows none yet, and moves the tracked ranges with it.
    pub(super) fn compose(&mut self, edits: &[Edit], starts: bool) -> Result<Commit, EditRefusal> {
        let ends = if starts {
            self.ranges.before(edits, self.host.source())
        } else {
            self.ranges.ends_now()
        };
        let commit = self.host.compose(edits).map_err(Into::into)?;
        self.ranges.take(ends);
        self.follow(&commit);
        Ok(commit)
    }

    /// [`Self::apply`], where the tracked ranges have the ends `ends` before the edits insert
    /// their text.
    fn apply_moving(
        &mut self,
        edits: &[Edit],
        (before, mode): (EditRange, HistoryMode),
        ends: Ends,
    ) -> Result<Commit, EditRefusal> {
        let mode = match &self.step {
            Some(Group { commit: Some(_) }) => HistoryMode::Join,
            Some(Group { commit: None }) => HistoryMode::New,
            None => mode,
        };
        let commit = self
            .host
            .apply(edits, Some(before), mode)
            .map_err(Into::into)?;
        self.ranges.take(ends);
        self.follow(&commit);
        if let Some(group) = &mut self.step {
            group.commit = Some(match group.commit.take() {
                Some(earlier) => earlier.then(commit.clone()),
                None => commit.clone(),
            });
        }
        Ok(commit)
    }

    /// Moves the tracked ranges through `commit`, and counts a revision.
    pub(super) fn follow(&mut self, commit: &Commit) {
        self.revision += 1;
        self.ranges.follow(commit, self.host.source());
    }
}
