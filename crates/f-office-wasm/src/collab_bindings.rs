//! The live room's `wasm-bindgen` bindings: [`JsSharedDocument`] and [`JsAgentBatch`], wrapping
//! the shared document of `f-office-docs-collab` ([`CollabDoc`]) in the same WebAssembly module
//! as [`crate::JsRenderer`], so that the room on the server and a page load the CRDT of a
//! document, exchange its updates and write its checkpoints without a second module.

use f_office_docs_collab::{AgentBatch, BatchId, CollabDoc};
use wasm_bindgen::prelude::*;

use crate::docs_bindings::js;

/// The shared document that `state` holds, whose first version is the `.docx` file `base`, or
/// why it is none.
fn loaded(state: &[u8], base: &[u8]) -> Result<CollabDoc, String> {
    let doc = CollabDoc::load(state).map_err(|error| error.to_string())?;
    if doc.base_docx().map_err(|error| error.to_string())? != base {
        return Err("the state's first version is another file than the one given".to_owned());
    }
    Ok(doc)
}

/// The shared document of one document for JavaScript, as [`CollabDoc`] says.
#[wasm_bindgen(js_name = SharedDocument)]
#[derive(Debug)]
pub struct JsSharedDocument(CollabDoc);

#[wasm_bindgen(js_class = SharedDocument)]
impl JsSharedDocument {
    /// The shared document of the `.docx` file `docx`, as its first version
    /// ([`CollabDoc::from_docx`]).
    ///
    /// # Errors
    ///
    /// Throws for a file that the engine does not read, and for a document that tracks its
    /// changes.
    #[wasm_bindgen(js_name = fromDocx)]
    pub fn from_docx(docx: &[u8]) -> Result<Self, JsError> {
        CollabDoc::from_docx(docx).map(Self).map_err(js)
    }

    /// The shared document that `state` holds, whose first version is the `.docx` file `base`
    /// ([`CollabDoc::load`]): a snapshot, or an update of its whole history.
    ///
    /// # Errors
    ///
    /// Throws for bytes that are no state of a shared document, for a state of another form,
    /// and for a state whose first version is another file than `base`.
    pub fn load(state: &[u8], base: &[u8]) -> Result<Self, JsError> {
        loaded(state, base)
            .map(Self)
            .map_err(|error| JsError::new(&error))
    }

    /// The actor of this copy's own operations.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn actor(&self) -> u64 {
        self.0.actor()
    }

    /// Makes `actor`, which the room gave at the join, the actor of this copy's own operations
    /// ([`CollabDoc::set_actor`]).
    ///
    /// # Errors
    ///
    /// Throws for an actor that the CRDT refuses.
    #[wasm_bindgen(js_name = setActor)]
    pub fn set_actor(&mut self, actor: u64) -> Result<(), JsError> {
        self.0.set_actor(actor).map_err(js)
    }

    /// The operations that this copy holds, by actor (the **state vector**), which another copy
    /// answers with [`Self::missing`].
    #[wasm_bindgen(js_name = stateVector)]
    #[must_use]
    pub fn state_vector(&self) -> Vec<u8> {
        self.0.export_state_vector()
    }

    /// The update of the operations that this copy holds and the copy of the state vector
    /// `state_vector` lacks.
    ///
    /// # Errors
    ///
    /// Throws for bytes that are no state vector.
    pub fn missing(&self, state_vector: &[u8]) -> Result<Vec<u8>, JsError> {
        self.0.export_updates_since(state_vector).map_err(js)
    }

    /// Takes the update `update` of another copy, and gives whether it held an operation that
    /// this copy did not hold.
    ///
    /// # Errors
    ///
    /// Throws for bytes that are no update.
    pub fn apply(&mut self, update: &[u8]) -> Result<bool, JsError> {
        let before = self.0.export_version();
        self.0.apply_update(update).map_err(js)?;
        Ok(self.0.export_version() != before)
    }

    /// The stored state of the whole document, which [`Self::load`] takes and a checkpoint
    /// keeps.
    ///
    /// # Errors
    ///
    /// Throws the CRDT's error.
    pub fn snapshot(&self) -> Result<Vec<u8>, JsError> {
        self.0.export_snapshot().map_err(js)
    }

    /// The `.docx` file of the current version, with every part that the shared document does
    /// not hold as the first version had it ([`CollabDoc::export_docx`]).
    ///
    /// # Errors
    ///
    /// Throws when the engine refuses a change that leads from the first version to the
    /// current one.
    #[wasm_bindgen(js_name = exportDocx)]
    pub fn export_docx(&self) -> Result<Vec<u8>, JsError> {
        self.0.export_docx().map_err(js)
    }

    /// The current version (the **shared version**), which an agent names as the version that
    /// it read.
    #[must_use]
    pub fn version(&self) -> Vec<u8> {
        self.0.export_version()
    }

    /// Writes the `.docx` file `docx`, which an agent made from the document as it was at the
    /// version `version`, as the agent's change ([`CollabDoc::merge_agent_docx`]).
    ///
    /// # Errors
    ///
    /// Throws for bytes that are no version of this document, and for a file that the engine
    /// does not read.
    #[wasm_bindgen(js_name = mergeAgentDocx)]
    pub fn merge_agent_docx(
        &mut self,
        version: &[u8],
        docx: &[u8],
    ) -> Result<JsAgentBatch, JsError> {
        self.0
            .merge_agent_docx(version, docx)
            .map(JsAgentBatch)
            .map_err(js)
    }

    /// Whether this copy holds every operation of the agent's batch of the actor `actor` with
    /// the counters from `counter_start` to `counter_end`, which its undo needs.
    #[wasm_bindgen(js_name = holdsBatch)]
    #[must_use]
    pub fn holds_batch(&self, actor: u64, counter_start: i32, counter_end: i32) -> bool {
        self.0
            .holds_batch(&BatchId::new(actor, counter_start..counter_end))
    }

    /// Undoes the agent's batch of the actor `actor` with the counters from `counter_start` to
    /// `counter_end` alone, and gives the update of the undo ([`CollabDoc::undo_agent_batch`]).
    ///
    /// # Errors
    ///
    /// Throws the CRDT's error, also for a batch that this copy does not hold.
    #[wasm_bindgen(js_name = undoAgentBatch)]
    pub fn undo_agent_batch(
        &mut self,
        actor: u64,
        counter_start: i32,
        counter_end: i32,
    ) -> Result<Vec<u8>, JsError> {
        self.0
            .undo_agent_batch(&BatchId::new(actor, counter_start..counter_end))
            .map(|change| change.update)
            .map_err(js)
    }
}

/// What an agent wrote into the shared document at once, for JavaScript, as [`AgentBatch`]
/// says.
#[wasm_bindgen(js_name = AgentBatch)]
#[derive(Debug)]
pub struct JsAgentBatch(AgentBatch);

#[wasm_bindgen(js_class = AgentBatch)]
impl JsAgentBatch {
    /// The update of the batch, which the room sends to the other copies.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn update(&self) -> Vec<u8> {
        self.0.change.update.clone()
    }

    /// The actor of the batch's operations.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn actor(&self) -> u64 {
        self.0.id.actor
    }

    /// The counter of the batch's first operation.
    #[wasm_bindgen(getter, js_name = counterStart)]
    #[must_use]
    pub fn counter_start(&self) -> i32 {
        self.0.id.counters.start
    }

    /// The counter after the batch's last operation.
    #[wasm_bindgen(getter, js_name = counterEnd)]
    #[must_use]
    pub fn counter_end(&self) -> i32 {
        self.0.id.counters.end
    }
}

#[cfg(test)]
mod tests {
    use f_office::transaction::{Affinity, Block, Edit, EditPosition, EditRange, HistoryMode};
    use f_office::{BlankDocument, Limits, Options, PreparedDocument, blank_document};

    use f_office_docs_collab::CollabDoc;

    use super::{JsAgentBatch, JsSharedDocument, loaded};

    /// The file `docx` with `text` typed at the start of its first paragraph.
    fn typed(docx: &[u8], text: &str) -> Vec<u8> {
        let mut source = PreparedDocument::open(docx, &Options::default())
            .and_then(|prepared| prepared.source_document())
            .unwrap();
        let Some(Block::Paragraph(paragraph)) = source.body_blocks().first().copied() else {
            panic!("the blank document starts with no paragraph");
        };
        let at = EditRange::caret(EditPosition::new(paragraph, 0, Affinity::After));
        let edit = Edit::ReplaceText {
            range: at,
            text: text.to_owned(),
        };
        source.apply(&[edit], None, HistoryMode::New).unwrap();
        source.write_package(docx, &Limits::default()).unwrap()
    }

    /// Two shared documents of a blank file, the second loaded from the first's snapshot, and
    /// the batch of an agent's edit merged into the first.
    fn two_with_an_agent_batch(docx: &[u8]) -> (JsSharedDocument, JsSharedDocument, JsAgentBatch) {
        let mut first = JsSharedDocument::from_docx(docx).unwrap();
        first.set_actor(1).unwrap();
        let mut second = JsSharedDocument::load(&first.snapshot().unwrap(), docx).unwrap();
        second.set_actor(2).unwrap();
        let read = first.version();
        let agent = first
            .merge_agent_docx(&read, &typed(&first.export_docx().unwrap(), "agent"))
            .unwrap();
        (first, second, agent)
    }

    #[test]
    fn two_shared_documents_meet_through_their_updates_and_write_the_same_file() {
        let docx = blank_document(&BlankDocument::default()).unwrap();
        let (first, mut second, agent) = two_with_an_agent_batch(&docx);
        let (actor, start, end) = (agent.actor(), agent.counter_start(), agent.counter_end());
        assert!(end > start);
        assert!(!second.holds_batch(actor, start, end));
        let missing = first.missing(&second.state_vector()).unwrap();
        assert!(second.apply(&missing).unwrap());
        assert!(!second.apply(&missing).unwrap());
        assert!(second.holds_batch(actor, start, end));
        assert_eq!(second.export_docx().unwrap(), first.export_docx().unwrap());
    }

    #[test]
    fn the_undo_of_an_agent_batch_reaches_the_other_shared_document_and_a_join() {
        let docx = blank_document(&BlankDocument::default()).unwrap();
        let (mut first, mut second, agent) = two_with_an_agent_batch(&docx);
        second
            .apply(&first.missing(&second.state_vector()).unwrap())
            .unwrap();
        let undo = second
            .undo_agent_batch(agent.actor(), agent.counter_start(), agent.counter_end())
            .unwrap();
        assert!(first.apply(&undo).unwrap());
        assert_eq!(first.export_docx().unwrap(), second.export_docx().unwrap());
        assert_eq!(first.export_docx().unwrap(), docx_of(&docx));
        let whole = first.missing(&CollabDoc::empty_state_vector()).unwrap();
        let joined = JsSharedDocument::load(&whole, &docx).unwrap();
        assert_eq!(joined.export_docx().unwrap(), first.export_docx().unwrap());
        assert!(loaded(&whole, &typed(&docx, "other")).is_err());
    }

    /// The file that a shared document of `docx` writes before any edit.
    fn docx_of(docx: &[u8]) -> Vec<u8> {
        JsSharedDocument::from_docx(docx)
            .unwrap()
            .export_docx()
            .unwrap()
    }
}
