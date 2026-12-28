//! The owner of the editor's source in a live room (**Room client**): it hands each edit to the
//! source's own host, writes the commit into the shared document, makes the source hold the
//! updates of the other copies outside the history of the source, and undoes and redoes this
//! copy's own edits through the shared document, so that an undo never takes back what another
//! person wrote.

use f_office::transaction::{
    Affinity, Commit, Edit, EditPosition, EditRange, HistoryMode, SourceDocument,
};
use f_office_docs::editor::SourceHost;
use loro::cursor::{Cursor, Side};
use loro::{LoroDoc, UndoManager};

use crate::CollabError;
use crate::bridge::{Bridge, EngineHost};
use crate::delta::CollabDelta;
use crate::doc::{AgentBatch, BatchId, CollabDoc, base_bridge};

/// The most undos in a row that skip steps that changed nothing before an undo gives up.
const SKIPPED_STEPS: usize = 64;

/// The source host `H` as the bridge drives it.
struct Engine<'a, H>(&'a mut H);

impl<H: SourceHost> EngineHost for Engine<'_, H> {
    fn source(&self) -> &SourceDocument {
        self.0.source()
    }

    fn transact(&mut self, edits: &[Edit]) -> Result<Commit, CollabError> {
        self.0
            .apply(edits, None, HistoryMode::Outside)
            .map_err(|failure| CollabError::Engine(failure.into()))
    }
}

/// The owner of the editor's source in a live room (**Room client**).
pub struct CollabHost<H> {
    host: H,
    doc: CollabDoc,
    bridge: Bridge,
    undo: UndoManager,
    /// Whether the source shows the composition of an input method, which an update of another
    /// copy waits for.
    composing: bool,
    /// The updates of other copies that came while the source showed a composition, in their
    /// order.
    held: Vec<Vec<u8>>,
    /// Whether the person's own edits are to be tracked, as in Suggesting mode, which the
    /// shared document does not hold yet. The source host's own tracking stays off, so that the
    /// edits of other copies stay untracked, and each edit of the person is refused while it
    /// is on.
    tracking: bool,
    /// Why the source stopped following the shared document, after which the copy must join the
    /// room again ([`Self::failure`]).
    failure: Option<CollabError>,
}

impl<H: std::fmt::Debug> std::fmt::Debug for CollabHost<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollabHost")
            .field("host", &self.host)
            .field("doc", &self.doc)
            .finish_non_exhaustive()
    }
}

impl<H: SourceHost> CollabHost<H> {
    /// The room client of the source host `host`, whose source is the first version of `doc`
    /// ([`CollabDoc::base_docx`]) as it was read, unedited, and the commit that makes it hold
    /// the current version of `doc`, if that differs.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Diverged`] when the source is not that first version, and the
    /// engine's refusals.
    pub fn join(mut host: H, doc: CollabDoc) -> Result<(Self, Option<Commit>), CollabError> {
        host.set_own_tracking(false);
        let base = doc.base_docx()?;
        let mut bridge = base_bridge(host.source(), &base)?;
        let commits = bridge.apply(doc.loro(), &[CollabDelta::Document], &mut Engine(&mut host))?;
        let mut undo = UndoManager::new(doc.loro());
        undo.set_merge_interval(0);
        let client = Self {
            host,
            doc,
            bridge,
            undo,
            composing: false,
            held: Vec::new(),
            tracking: false,
            failure: None,
        };
        Ok((client, joined(commits)))
    }

    /// Why the source no longer follows the shared document, so that the copy must join the
    /// room again; none while it follows. A change of the shared document that the source could
    /// not take sets it, and so does an edit of the source that the shared document could not
    /// take. Each later update, take and shared position then fails with it.
    #[must_use]
    pub const fn failure(&self) -> Option<&CollabError> {
        self.failure.as_ref()
    }

    /// Fails with [`Self::failure`] when the source no longer follows the shared document.
    fn check_follows(&self) -> Result<(), CollabError> {
        match &self.failure {
            Some(failure) => Err(failure.clone()),
            None => Ok(()),
        }
    }

    /// Keeps `failure` as the reason why the source no longer follows the shared document, unless
    /// an earlier one is kept.
    fn keep_failure(&mut self, failure: CollabError) {
        self.failure.get_or_insert(failure);
    }

    /// The result `taken` of a change of the shared document that the source follows: each
    /// error but that of bytes that are no update leaves the source behind the shared document.
    fn followed<T>(&mut self, taken: Result<T, CollabError>) -> Result<T, CollabError> {
        taken.inspect_err(|error| {
            if *error != CollabError::Malformed {
                self.keep_failure(error.clone());
            }
        })
    }

    /// The source host.
    pub const fn host(&self) -> &H {
        &self.host
    }

    /// The source host, for what it does beside the transactions of the source, such as its
    /// layout. A transaction made through it does not reach the shared document.
    pub const fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// The shared document.
    pub const fn doc(&self) -> &CollabDoc {
        &self.doc
    }

    /// Takes the update `update` of another copy into the shared document and the source, and
    /// gives the commit that changed the source, if it changed. While the source shows the
    /// composition of an input method, the update waits, and [`Self::release_held`] takes it
    /// after the composition.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Malformed`] for bytes that are no update, which change nothing,
    /// and [`Self::failure`] once the source no longer follows the shared document. Each other
    /// error, such as [`CollabError::Diverged`] when the source is not the one that the room
    /// client knows, becomes that failure, so that the copy must join again.
    pub fn apply_update(&mut self, update: &[u8]) -> Result<Option<Commit>, CollabError> {
        self.check_follows()?;
        if self.composing {
            LoroDoc::decode_import_blob_meta(update, false).map_err(|_| CollabError::Malformed)?;
            self.held.push(update.to_vec());
            return Ok(None);
        }
        let taken = self
            .doc
            .apply_update(update)
            .and_then(|deltas| self.follow(&deltas));
        self.followed(taken)
    }

    /// Whether updates of other copies wait for the end of a composition.
    #[must_use]
    pub fn holds_updates(&self) -> bool {
        !self.held.is_empty()
    }

    /// Takes the updates of other copies that waited for a composition, once the source shows
    /// none, into the shared document and the source, in their order, and gives the commit
    /// that changed the source, if it changed.
    ///
    /// # Errors
    ///
    /// As [`Self::apply_update`]; the updates after a refused one are dropped, and the copy
    /// must join again.
    pub fn release_held(&mut self) -> Result<Option<Commit>, CollabError> {
        self.check_follows()?;
        if self.composing {
            return Ok(None);
        }
        let mut commits = Vec::new();
        for update in std::mem::take(&mut self.held) {
            let taken = self
                .doc
                .apply_update(&update)
                .and_then(|deltas| self.follow(&deltas));
            commits.extend(self.followed(taken)?);
        }
        Ok(joined(commits))
    }

    /// The operations that this copy made since it last handed them over, as one update for
    /// the room ([`CollabDoc::take_update`]): the person's own edits and undos, and the batches
    /// of agents that it merged.
    ///
    /// # Errors
    ///
    /// Returns [`Self::failure`] once the source no longer follows the shared document, so that
    /// no update of a copy that must join again reaches the room, and the CRDT's error.
    pub fn take_update(&mut self) -> Result<Option<Vec<u8>>, CollabError> {
        self.check_follows()?;
        self.doc.take_update()
    }

    /// Writes the DOCX file `docx`, which an agent made from the document as it was at the
    /// version `version`, as the agent's change ([`CollabDoc::merge_agent_docx`]), makes the
    /// source hold it, and hands its update over with this copy's own operations ([`Self::take_update`]). The change is no step
    /// of this copy's history: the agent's batch has an undo of its own.
    ///
    /// # Errors
    ///
    /// As [`CollabDoc::merge_agent_docx`] and [`Self::apply_update`].
    pub fn merge_agent_docx(
        &mut self,
        version: &[u8],
        docx: &[u8],
    ) -> Result<(AgentBatch, Option<Commit>), CollabError> {
        self.check_follows()?;
        let batch = self.doc.merge_agent_docx(version, docx)?;
        let taken = self.follow(&batch.change.deltas);
        let commit = self.followed(taken)?;
        Ok((batch, commit))
    }

    /// Undoes the agent's batch `batch` alone ([`CollabDoc::undo_agent_batch`]) as one step of
    /// this copy's history, which an undo takes back, and makes the source hold the change.
    ///
    /// # Errors
    ///
    /// As [`CollabDoc::undo_agent_batch`] and [`Self::apply_update`].
    pub fn undo_agent_batch(&mut self, batch: &BatchId) -> Result<Option<Commit>, CollabError> {
        self.check_follows()?;
        self.undo.group_end();
        let change = self.doc.undo_agent_batch(batch)?;
        let taken = self.follow(&change.deltas);
        self.followed(taken)
    }

    /// Makes the source hold the changes `deltas` of the shared document.
    fn follow(&mut self, deltas: &[CollabDelta]) -> Result<Option<Commit>, CollabError> {
        if deltas.is_empty() {
            return Ok(None);
        }
        let commits = self
            .bridge
            .apply(self.doc.loro(), deltas, &mut Engine(&mut self.host))?;
        // A transaction of the source takes back the composition that it showed.
        self.composing &= commits.is_empty();
        Ok(joined(commits))
    }

    /// The shared position of `position` (**Shared position**): the place in the shared
    /// document's text that keeps its characters' neighbors while others edit around it, for a
    /// person's caret, selection or comment that other copies show.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::NotShared`] for a place in a paragraph that the shared document
    /// does not hold, such as in a header, and [`Self::failure`] once the source no longer
    /// follows the shared document.
    pub fn encode_position(&self, position: EditPosition) -> Result<Vec<u8>, CollabError> {
        self.check_follows()?;
        let source = self.host.source();
        let (text, index) = self.bridge.text_place(self.doc.loro(), source, position)?;
        // A shared position names a character and its side: the character before the place,
        // on its right, for a place that keeps the text before it, and else the character
        // after the place, on its left, so that text typed at the place by others goes after or
        // before it.
        let (index, side) = match index.checked_sub(1) {
            Some(before) if position.affinity == Affinity::Before => (before, Side::Right),
            _ => (index, Side::Left),
        };
        let cursor = text.get_cursor(index, side).ok_or(CollabError::NotShared)?;
        Ok(cursor.encode())
    }

    /// The place of the source that the shared position `shared` names now; none when its text
    /// is gone. A shared position whose character is deleted names the place of that
    /// character.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Malformed`] for bytes that are no shared position, and
    /// [`Self::failure`] once the source no longer follows the shared document.
    pub fn resolve_position(&self, shared: &[u8]) -> Result<Option<EditPosition>, CollabError> {
        self.check_follows()?;
        let cursor = Cursor::decode(shared).map_err(|_| CollabError::Malformed)?;
        let Ok(found) = self.doc.loro().get_cursor_pos(&cursor) else {
            return Ok(None);
        };
        let (index, affinity) = if cursor.side == Side::Right {
            let after = usize::from(found.current.side == Side::Right);
            (found.current.pos + after, Affinity::Before)
        } else {
            (found.current.pos, Affinity::After)
        };
        Ok(self.bridge.source_place(
            self.doc.loro(),
            self.host.source(),
            (&cursor.container, index),
            affinity,
        ))
    }

    /// The shared range of `range`: the shared positions of its start and its end.
    ///
    /// # Errors
    ///
    /// As [`Self::encode_position`].
    pub fn encode_range(&self, range: EditRange) -> Result<(Vec<u8>, Vec<u8>), CollabError> {
        Ok((
            self.encode_position(range.start)?,
            self.encode_position(range.end)?,
        ))
    }

    /// Writes the commit `commit`, which the source host made, into the shared document as one
    /// step of this copy's history, or as part of the last when `mode` joins it.
    fn write(&mut self, commit: &Commit, mode: HistoryMode) -> Result<(), CollabError> {
        if mode != HistoryMode::Join {
            self.undo.group_end();
            self.undo.group_start()?;
        }
        let written = {
            let (doc, mut ids) = self.doc.with_ids();
            self.bridge
                .write_commit(doc, self.host.source(), &commit.changes, &mut ids)
        };
        self.doc.commit_engine();
        written
    }

    /// Undoes or redoes this copy's last step through `step`, skipping steps that changed
    /// nothing, and makes the source hold the change. The step changes the shared document
    /// first, so that each of its errors leaves the source behind it.
    fn step(
        &mut self,
        step: fn(&mut UndoManager) -> loro::LoroResult<bool>,
        left: fn(&UndoManager) -> bool,
    ) -> Result<Option<Commit>, CollabError> {
        self.undo.group_end();
        for _ in 0..SKIPPED_STEPS {
            if !left(&self.undo) {
                return Ok(None);
            }
            let stepped = step(&mut self.undo).map_err(CollabError::from);
            if self.followed(stepped)? {
                let deltas = self.doc.take_deltas();
                let taken = self.follow(&deltas);
                return self.followed(taken);
            }
        }
        Ok(None)
    }
}

impl<H: SourceHost> SourceHost for CollabHost<H> {
    type Failure = CollabError;

    fn source(&self) -> &SourceDocument {
        self.host.source()
    }

    fn east_asian_family(&self, family: &str) -> Option<bool> {
        self.host.east_asian_family(family)
    }

    fn apply(
        &mut self,
        edits: &[Edit],
        selection: Option<EditRange>,
        mode: HistoryMode,
    ) -> Result<Commit, CollabError> {
        if self.tracking {
            return Err(CollabError::TrackedChanges);
        }
        let commit = self
            .host
            .apply(edits, selection, HistoryMode::New)
            .map_err(|failure| CollabError::Engine(failure.into()))?;
        self.composing = false;
        let Err(error) = self.write(&commit, mode) else {
            return Ok(commit);
        };
        // The source takes the edit back. The shared document took nothing of a change that it
        // does not hold, and after any other error it may hold a part of the edit.
        if let Err(failure) = self.host.undo() {
            self.keep_failure(CollabError::Engine(failure.into()));
        } else if error != CollabError::NotShared {
            self.keep_failure(error.clone());
        }
        Err(error)
    }

    fn undo(&mut self) -> Result<Option<Commit>, CollabError> {
        self.step(UndoManager::undo, UndoManager::can_undo)
    }

    fn redo(&mut self) -> Result<Option<Commit>, CollabError> {
        self.step(UndoManager::redo, UndoManager::can_redo)
    }

    fn compose(&mut self, edits: &[Edit]) -> Result<Commit, CollabError> {
        if self.tracking {
            return Err(CollabError::TrackedChanges);
        }
        let commit = self
            .host
            .compose(edits)
            .map_err(|failure| CollabError::Engine(failure.into()))?;
        self.composing = true;
        Ok(commit)
    }

    fn end_composition(&mut self) -> Result<Option<Commit>, CollabError> {
        let commit = self
            .host
            .end_composition()
            .map_err(|failure| CollabError::Engine(failure.into()))?;
        self.composing = false;
        Ok(commit)
    }

    fn set_revision_author(&mut self, author: Option<String>) {
        self.host.set_revision_author(author);
    }

    /// Keeps the source host's own tracking off and records the switch: while it is on, each
    /// edit of the person is refused ([`CollabError::TrackedChanges`]).
    fn set_own_tracking(&mut self, on: bool) {
        self.tracking = on;
    }

    fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }
}

/// The commits `commits`, one after the other, as one.
fn joined(commits: Vec<Commit>) -> Option<Commit> {
    commits.into_iter().reduce(Commit::then)
}
