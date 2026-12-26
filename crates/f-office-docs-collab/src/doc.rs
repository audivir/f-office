//! The shared document of one document (**Shared document**): its Loro document, which holds
//! the untouched bytes of the document's first version beside the body, and the changes that
//! each update made, for the bridge to the edit engine.
//!
//! Every copy can open the first version again and know its IDs: the first version's
//! operations are those of one fixed actor, written in one order with IDs counted from zero,
//! so that a copy writes the same operations into a document of its own and finds the same IDs
//! there. A copy that joins, and the export of a file, open the first version, find its IDs so,
//! and make it hold the current version with the few edits that lead there.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use f_office::transaction::SourceDocument;
use f_office::{Limits, Options, PreparedDocument};
use loro::{
    CommitOptions, ExportMode, Frontiers, IdSpan, LoroDoc, LoroValue, Subscription,
    ValueOrContainer, VersionVector,
};

use crate::CollabError;
use crate::bridge::{Bridge, ENGINE_ORIGIN};
use crate::delta::{CollabDelta, deltas_of};
use crate::store::{META, configure};

/// The form of the shared document that this version writes and reads.
const SCHEMA: i64 = 1;
/// The key of the form in the map of the document's own values.
const SCHEMA_KEY: &str = "schema";
/// The key of the bytes of the first version.
const BASE_KEY: &str = "base";
/// The actor of the operations of a document's first version.
const BASE_ACTOR: u64 = 0;
/// The origin of the commits of an agent's edits.
const AGENT_ORIGIN: &str = "f-office/agent";

/// What one change of the shared document made: its update, which the other copies import, and
/// its changes as this copy reads them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CollabChange {
    /// The update.
    pub update: Vec<u8>,
    /// The changes, in their order.
    pub deltas: Vec<CollabDelta>,
}

/// What an agent wrote into the shared document at once (**Agent batch**): the change, and the
/// name of its operations, which an undo of the batch alone names.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentBatch {
    /// The change.
    pub change: CollabChange,
    /// The name of its operations.
    pub id: BatchId,
}

/// The name of the operations of an **agent batch** (**Batch ID**): their actor, new for each
/// batch, and their counters, which a room keeps to undo the batch later.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct BatchId {
    /// The actor of the operations.
    pub actor: u64,
    /// The counters of the operations.
    pub counters: Range<i32>,
}

impl BatchId {
    /// The name of the operations of the actor `actor` with the counters `counters`.
    #[must_use]
    pub const fn new(actor: u64, counters: Range<i32>) -> Self {
        Self { actor, counters }
    }
}

/// The shared document of one document (**Shared document**).
pub struct CollabDoc {
    doc: LoroDoc,
    deltas: Arc<Mutex<Vec<CollabDelta>>>,
    _events: Subscription,
    next_id: u64,
    /// The operations that this copy has handed to the room or taken from it, by actor.
    handed: VersionVector,
}

impl std::fmt::Debug for CollabDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollabDoc")
            .field("actor", &self.doc.peer_id())
            .field("next_id", &self.next_id)
            .finish_non_exhaustive()
    }
}

impl CollabDoc {
    /// The shared document of the DOCX file `docx`, as its first version, with a new actor of
    /// its own for the edits after it.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::File`] for a file that the engine does not read,
    /// [`CollabError::TrackedChanges`] for a document that tracks its changes, and the CRDT's
    /// errors.
    pub fn from_docx(docx: &[u8]) -> Result<Self, CollabError> {
        let source = open_source(docx)?;
        let doc = LoroDoc::new();
        let actor = doc.peer_id();
        write_base(&doc, &source, docx)?;
        doc.set_peer_id(actor)?;
        Ok(Self::around(doc))
    }

    /// The shared document that `state` holds, with a new actor of its own: a snapshot
    /// ([`Self::export_snapshot`]), or an update of its whole history, as a room gives a copy
    /// that joins with an empty state vector ([`Self::empty_state_vector`]). It holds every
    /// operation of `state` as handed over.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Malformed`] for bytes that are no such state, and
    /// [`CollabError::Schema`] for a shared document of a form that this version does not read.
    pub fn load(state: &[u8]) -> Result<Self, CollabError> {
        let doc = LoroDoc::new();
        configure(&doc);
        let status = doc.import(state).map_err(|_| CollabError::Malformed)?;
        if status.pending.is_some() {
            return Err(CollabError::Malformed);
        }
        let Some(ValueOrContainer::Value(LoroValue::I64(schema))) =
            doc.get_map(META).get(SCHEMA_KEY)
        else {
            return Err(CollabError::Malformed);
        };
        if schema != SCHEMA {
            return Err(CollabError::Schema(schema));
        }
        Ok(Self::around(doc))
    }

    /// The copy of `doc`, which takes the changes of its updates.
    fn around(doc: LoroDoc) -> Self {
        let deltas = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&deltas);
        let events = doc.subscribe_root(Arc::new(move |event| {
            if event.origin == ENGINE_ORIGIN {
                return;
            }
            let mut deltas = sink.lock().unwrap_or_else(PoisonError::into_inner);
            for diff in &event.events {
                deltas_of(diff, &mut deltas);
            }
        }));
        let handed = doc.oplog_vv();
        Self {
            doc,
            deltas,
            _events: events,
            next_id: 0,
            handed,
        }
    }

    /// The whole shared document, for a copy that joins or for the store of a room.
    ///
    /// # Errors
    ///
    /// Returns the CRDT's error.
    pub fn export_snapshot(&self) -> Result<Vec<u8>, CollabError> {
        Ok(self.doc.export(ExportMode::Snapshot)?)
    }

    /// The operations that this copy holds, by actor (**State vector**), which another copy
    /// answers with the update of the operations that this copy lacks.
    #[must_use]
    pub fn export_state_vector(&self) -> Vec<u8> {
        self.doc.oplog_vv().encode()
    }

    /// The state vector of a copy that holds nothing yet, with which a copy asks a room for
    /// the whole document before it joins.
    #[must_use]
    pub fn empty_state_vector() -> Vec<u8> {
        VersionVector::new().encode()
    }

    /// Whether this copy made operations that it has not handed over ([`Self::take_update`]).
    #[must_use]
    pub fn has_new_operations(&self) -> bool {
        self.doc.oplog_vv() != self.handed
    }

    /// The operations that this copy made since it last handed its operations over, as one
    /// update for the room: its own and those of the agents' batches that it merged, and none
    /// that it took from another copy; `None` when there are none.
    ///
    /// # Errors
    ///
    /// Returns the CRDT's error.
    pub fn take_update(&mut self) -> Result<Option<Vec<u8>>, CollabError> {
        let held = self.doc.oplog_vv();
        if held == self.handed {
            return Ok(None);
        }
        let update = self.doc.export(ExportMode::updates(&self.handed))?;
        self.handed = held;
        Ok(Some(update))
    }

    /// The update of the operations that this copy holds and the copy of the state vector
    /// `state_vector` lacks.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Malformed`] for bytes that are no state vector.
    pub fn export_updates_since(&self, state_vector: &[u8]) -> Result<Vec<u8>, CollabError> {
        let known = VersionVector::decode(state_vector).map_err(|_| CollabError::Malformed)?;
        Ok(self.doc.export(ExportMode::updates(&known))?)
    }

    /// The current version (**Shared version**): the last operations that it holds, which an agent
    /// names as the version that it read.
    #[must_use]
    pub fn export_version(&self) -> Vec<u8> {
        self.doc.oplog_frontiers().encode()
    }

    /// Takes the update `update` of another copy, and gives the changes that it made. An update
    /// that this copy holds already changes nothing, and one that needs operations that this
    /// copy lacks waits for them.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Malformed`] for bytes that are no update.
    pub fn apply_update(&mut self, update: &[u8]) -> Result<Vec<CollabDelta>, CollabError> {
        let before = self.doc.oplog_vv();
        self.doc
            .import(update)
            .map_err(|_| CollabError::Malformed)?;
        // What the update brought is the room's: it needs no handing over. An actor whose
        // operations this copy still has to hand over keeps them.
        for (actor, counter) in self.doc.oplog_vv().iter() {
            let handed = self.handed.get(actor).copied().unwrap_or(0);
            if handed >= before.get(actor).copied().unwrap_or(0) {
                self.handed.insert(*actor, *counter);
            }
        }
        Ok(self.take_deltas())
    }

    /// The bytes of the document's first version.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Malformed`] when the shared document holds none.
    pub fn base_docx(&self) -> Result<Vec<u8>, CollabError> {
        match self.doc.get_map(META).get(BASE_KEY) {
            Some(ValueOrContainer::Value(LoroValue::Binary(bytes))) => Ok(bytes.to_vec()),
            _ => Err(CollabError::Malformed),
        }
    }

    /// The DOCX file of the current version: the first version's package, whose parts the
    /// shared document does not hold keep their bytes, with the main part of the current
    /// version.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::File`] when the file cannot be read or written, and
    /// [`CollabError::Diverged`] when the first version does not lead to the current one.
    pub fn export_docx(&self) -> Result<Vec<u8>, CollabError> {
        let base = self.base_docx()?;
        let mut source = open_source(&base)?;
        let mut bridge = base_bridge(&source, &base)?;
        bridge.apply(&self.doc, &[CollabDelta::Document], &mut source)?;
        source
            .write_package(&base, &Limits::default())
            .map_err(|error| CollabError::File(error.to_string()))
    }

    /// The actor of this copy's operations.
    #[must_use]
    pub fn actor(&self) -> u64 {
        self.doc.peer_id()
    }

    /// Makes `actor` the actor of this copy's next operations, as a room gives each copy its
    /// own. Two copies that write with the same actor break the shared document.
    ///
    /// # Errors
    ///
    /// Returns the CRDT's error for the actor of the first version and for an actor that it
    /// refuses.
    pub fn set_actor(&mut self, actor: u64) -> Result<(), CollabError> {
        if actor == BASE_ACTOR {
            return Err(CollabError::Crdt(
                "the actor of the first version".to_owned(),
            ));
        }
        self.doc.set_peer_id(actor)?;
        self.next_id = 0;
        Ok(())
    }

    /// Writes the DOCX file `docx`, which an agent made from the document as it was at the
    /// version `version`, as the agent's change: each character that the agent changed from
    /// that version, so that what others wrote since stays where it is.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Malformed`] for bytes that are no version of this document, and
    /// the errors of [`Self::from_docx`].
    pub fn merge_agent_docx(
        &mut self,
        version: &[u8],
        docx: &[u8],
    ) -> Result<AgentBatch, CollabError> {
        let read = Frontiers::decode(version).map_err(|_| CollabError::Malformed)?;
        let fork = self.doc.fork_at(&read)?;
        configure(&fork);
        let source = open_source(docx)?;
        let actor = fork.peer_id();
        let mut counter = 0u64;
        let mut ids = || {
            let id = format!("{actor:x}.{counter}");
            counter += 1;
            id
        };
        Bridge::rewrite(&fork, &source, &mut ids)?;
        fork.commit_with(CommitOptions::new().origin(AGENT_ORIGIN));
        let before = self.doc.oplog_vv();
        let update = fork.export(ExportMode::updates(&before))?;
        self.doc
            .import_with(&update, AGENT_ORIGIN)
            .map_err(|_| CollabError::Malformed)?;
        let after = self.doc.oplog_vv();
        let counter_of = |vv: &VersionVector| vv.get(&actor).copied().unwrap_or(0);
        Ok(AgentBatch {
            change: CollabChange {
                update,
                deltas: self.take_deltas(),
            },
            id: BatchId::new(actor, counter_of(&before)..counter_of(&after)),
        })
    }

    /// Whether this copy holds every operation of the agent's batch `batch`, which an undo of
    /// the batch needs.
    #[must_use]
    pub fn holds_batch(&self, batch: &BatchId) -> bool {
        self.doc
            .oplog_vv()
            .get(&batch.actor)
            .is_some_and(|counter| *counter >= batch.counters.end)
    }

    /// Undoes the agent's batch `batch` alone: each of its operations that later changes left
    /// in effect, as this copy's operations.
    ///
    /// # Errors
    ///
    /// Returns the CRDT's error, also for a batch that this copy does not hold
    /// ([`Self::holds_batch`]).
    pub fn undo_agent_batch(&mut self, batch: &BatchId) -> Result<CollabChange, CollabError> {
        let before = self.doc.oplog_vv();
        let span = IdSpan::new(batch.actor, batch.counters.start, batch.counters.end);
        self.doc.set_next_commit_origin(AGENT_ORIGIN);
        let commit =
            self.doc
                .inner()
                .undo_internal(span, &mut HashMap::default(), None, &mut |_| {})?;
        drop(commit);
        self.doc
            .commit_with(CommitOptions::new().origin(AGENT_ORIGIN));
        Ok(CollabChange {
            update: self.doc.export(ExportMode::updates(&before))?,
            deltas: self.take_deltas(),
        })
    }

    /// The Loro document.
    pub(crate) const fn loro(&self) -> &LoroDoc {
        &self.doc
    }

    /// The changes that the updates and the undos made since the last call.
    pub(crate) fn take_deltas(&self) -> Vec<CollabDelta> {
        std::mem::take(&mut *self.deltas.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The Loro document and the source of the IDs of this copy's new paragraph marks, tables,
    /// rows and columns: its actor and a count.
    pub(crate) fn with_ids(&mut self) -> (&LoroDoc, impl FnMut() -> String + '_) {
        let actor = self.doc.peer_id();
        let next = &mut self.next_id;
        let ids = move || {
            let id = format!("{actor:x}.{next}");
            *next += 1;
            id
        };
        (&self.doc, ids)
    }

    /// Commits what this copy wrote of the engine's changes.
    pub(crate) fn commit_engine(&self) {
        self.doc
            .commit_with(CommitOptions::new().origin(ENGINE_ORIGIN));
    }
}

/// The edit engine's source of the DOCX file `docx`.
///
/// # Errors
///
/// Returns [`CollabError::File`] for a file that the engine does not read, and
/// [`CollabError::TrackedChanges`] for a document that tracks its changes.
pub(crate) fn open_source(docx: &[u8]) -> Result<SourceDocument, CollabError> {
    let source = PreparedDocument::open(docx, &Options::default())
        .and_then(|prepared| prepared.source_document())
        .map_err(|error| CollabError::File(error.to_string()))?;
    if source.tracks_revisions() {
        return Err(CollabError::TrackedChanges);
    }
    Ok(source)
}

/// Writes the first version, `source` read from `docx`, into the empty document `doc` as the
/// actor of the first version, and gives the bridge of the two.
fn write_base(doc: &LoroDoc, source: &SourceDocument, docx: &[u8]) -> Result<Bridge, CollabError> {
    configure(doc);
    doc.set_peer_id(BASE_ACTOR)?;
    let meta = doc.get_map(META);
    meta.insert(SCHEMA_KEY, SCHEMA)?;
    meta.insert(BASE_KEY, LoroValue::Binary(docx.to_vec().into()))?;
    let mut counter = 0u64;
    let mut ids = || {
        let id = format!("{BASE_ACTOR:x}.{counter}");
        counter += 1;
        id
    };
    let bridge = Bridge::import(doc, source, &mut ids)?;
    doc.commit_with(CommitOptions::new().origin(ENGINE_ORIGIN));
    Ok(bridge)
}

/// The bridge of the source `source` of the first version `docx` and of every shared document
/// of it, found by writing the first version into a document of its own.
pub(crate) fn base_bridge(source: &SourceDocument, docx: &[u8]) -> Result<Bridge, CollabError> {
    write_base(&LoroDoc::new(), source, docx)
}
