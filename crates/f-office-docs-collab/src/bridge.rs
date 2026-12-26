//! The bridge between the edit engine's copy of a document and the shared document
//! (**Collaboration bridge**). It knows, for each block of the body, the engine's element and
//! the ID and the length of the block in the shared document's text, for each table its element
//! and the IDs of its rows, columns and cells, and for each cell its table and its key.
//!
//! A local commit goes into the shared document as the changes of the blocks that it touched:
//! the bridge finds the blocks of the body between the first and the last block that changed,
//! and the cells and the tables whose own elements changed, and writes the engine's content of
//! each over what the shared document holds there, character by character. A remote update
//! comes into the engine the other way: the bridge reads the blocks of the shared document
//! around the characters that the update changed, and makes the engine's blocks there hold
//! them with as few edits as it can, outside the engine's history, so that the layout lays out
//! only the paragraphs that changed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use f_office::transaction::{
    Affinity, Block, BlockChange, ChangeSet, Commit, Edit, EditPosition, GridSlot, NodeKey,
    PropertyOwner, SourceDocument, StoryKey,
};
use loro::{ContainerID, ContainerTrait, Index, LoroDoc, LoroText};

use crate::CollabError;
use crate::content::{BlockContent, BlockKind, Marks, complete, paragraph_of};
use crate::delta::CollabDelta;
use crate::diff::diff;
use crate::engine::{EngineBlock, block_node, engine_blocks, format_edits, text_edits};
use crate::store::{Story, TABLES, signed, stored_chars};
use crate::table::{
    CellKey, EngineTable, SharedTable, TableIds, cell_story, engine_table, ensure_cell_story,
    shared_table, table_ids, write_cell_entry, write_table,
};

/// The origin of the commits that write the engine's changes into the shared document, whose
/// events the bridge does not take back.
pub(crate) const ENGINE_ORIGIN: &str = "f-office/engine";

/// The edit engine as the bridge drives it: its source, and transactions outside its history.
pub(crate) trait EngineHost {
    /// The current version of the source.
    fn source(&self) -> &SourceDocument;

    /// Runs `edits` as one transaction outside the source's history.
    ///
    /// # Errors
    ///
    /// Returns the engine's refusal.
    fn transact(&mut self, edits: &[Edit]) -> Result<Commit, CollabError>;
}

impl EngineHost for SourceDocument {
    fn source(&self) -> &SourceDocument {
        self
    }

    fn transact(&mut self, edits: &[Edit]) -> Result<Commit, CollabError> {
        self.apply(edits, None, f_office::transaction::HistoryMode::Outside)
            .map_err(CollabError::from)
    }
}

/// A block of a story of the engine as the shared document holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    node: NodeKey,
    kind: BlockKind,
    /// The ID of its paragraph mark or of its table; none for a paragraph that the shared
    /// document holds without a paragraph mark.
    id: Option<String>,
    /// The number of its characters in the story's text.
    len: usize,
}

impl Entry {
    /// The entry of the engine's block `node`, which holds `content` as the shared document
    /// reads it.
    fn of(node: NodeKey, content: &BlockContent) -> Self {
        let (kind, id) = match content {
            BlockContent::Paragraph(paragraph) => (BlockKind::Paragraph, paragraph.id.clone()),
            BlockContent::Table(id) => (BlockKind::Table, id.clone()),
        };
        Self {
            node,
            kind,
            id,
            len: stored_chars(content).len(),
        }
    }

    /// The entry of an empty paragraph that the shared document does not hold.
    const fn implied(node: NodeKey) -> Self {
        Self {
            node,
            kind: BlockKind::Paragraph,
            id: None,
            len: 0,
        }
    }

    /// Whether the story's text ends it with a character of its own: a paragraph mark or a
    /// table's character.
    const fn ended(&self) -> bool {
        matches!(self.kind, BlockKind::Table) || self.id.is_some()
    }

    /// Whether it is a paragraph whose paragraph mark the story's text holds.
    const fn marked_paragraph(&self) -> bool {
        matches!(self.kind, BlockKind::Paragraph) && self.id.is_some()
    }

    /// The number of its characters before its paragraph mark, when the story's text holds
    /// one.
    const fn text_len(&self) -> usize {
        if self.id.is_some() {
            self.len.saturating_sub(1)
        } else {
            self.len
        }
    }

    /// The offset in it of the character `index` of the story's text, when it starts at the
    /// character `start` and the character falls in its text or at the end of it.
    fn offset_of(&self, start: usize, index: usize) -> Option<usize> {
        (start..=start + self.text_len())
            .contains(&index)
            .then(|| index - start)
    }
}

/// A table of the engine as the shared document holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Known {
    node: NodeKey,
    ids: TableIds,
}

/// Where a story of the engine stands: the body, or a table cell.
#[derive(Clone, Copy, Debug)]
enum Place {
    Body,
    Cell(NodeKey),
}

impl Place {
    /// The blocks of the story in `source`.
    fn blocks(self, source: &SourceDocument) -> Result<Vec<Block>, CollabError> {
        match self {
            Self::Body => Ok(source.body_blocks()),
            Self::Cell(cell) => Ok(source.cell_blocks(cell)?),
        }
    }
}

/// Whether the part `name` holds relationships.
fn relationships(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rels"))
}

/// Whether the edit `edit` leaves the blocks of its story as they were: text replaced within one
/// paragraph, or an object put into one.
fn keeps_blocks(edit: &Edit) -> bool {
    match edit {
        Edit::ReplaceText { range, .. } => range.start.paragraph == range.end.paragraph,
        Edit::InsertObject { .. } => true,
        _ => false,
    }
}

/// What a local commit changed: blocks of the body, tables by their own elements, and cells.
#[derive(Default)]
struct Dirty {
    body: HashSet<NodeKey>,
    tables: BTreeSet<String>,
    cells: BTreeMap<(String, CellKey), NodeKey>,
}

/// What a remote update changed, from its deltas.
#[derive(Default)]
struct Work {
    /// The characters of the body's text that changed, in the text after the update: from the
    /// first to the end of the last.
    hull: Option<(usize, usize)>,
    paragraphs: BTreeSet<String>,
    tables: BTreeSet<String>,
    cells: BTreeSet<(String, CellKey)>,
    /// Whether the copy reads the whole document again.
    all: bool,
}

impl Work {
    fn of(deltas: &[CollabDelta]) -> Self {
        let mut work = Self::default();
        for delta in deltas {
            match delta {
                CollabDelta::Body {
                    start,
                    removed,
                    inserted,
                } => work.splice(*start, *removed, *inserted),
                CollabDelta::Paragraph { id } => {
                    work.paragraphs.insert(id.clone());
                }
                CollabDelta::Table { id } => {
                    work.tables.insert(id.clone());
                }
                CollabDelta::Cell { table, row, column } => {
                    work.cells.insert((
                        table.clone(),
                        CellKey {
                            row: row.clone(),
                            column: column.clone(),
                        },
                    ));
                }
                CollabDelta::Document => work.all = true,
            }
        }
        work
    }

    /// Takes in that `removed` characters from `start` gave way to `inserted`, in the text as
    /// the changes before left it.
    fn splice(&mut self, start: usize, removed: usize, inserted: usize) {
        let end = start + inserted;
        self.hull = Some(match self.hull {
            None => (start, end),
            Some((first, last)) => {
                let moved = |at: usize| {
                    if at <= start {
                        at
                    } else if at >= start + removed {
                        at - removed + inserted
                    } else {
                        start
                    }
                };
                (moved(first).min(start), moved(last).max(end))
            }
        });
    }
}

/// The ID that the bridge gives a new paragraph mark, table, row or column.
pub(crate) type Ids<'a> = &'a mut dyn FnMut() -> String;

/// The bridge of one copy (**Collaboration bridge**).
#[derive(Clone, Debug, Default)]
pub(crate) struct Bridge {
    body: Vec<Entry>,
    tables: HashMap<String, Known>,
    table_of: HashMap<NodeKey, String>,
    cells: HashMap<NodeKey, (String, CellKey)>,
}

impl Bridge {
    /// Writes the body of `source` and its tables into the empty shared document `doc`, and
    /// gives the bridge of the two. The same source and the same IDs give the same operations,
    /// so that each copy can know the IDs of a document's first version.
    pub(crate) fn import(
        doc: &LoroDoc,
        source: &SourceDocument,
        ids: Ids<'_>,
    ) -> Result<Self, CollabError> {
        let mut bridge = Self::default();
        let nodes = source.body_blocks();
        let story = Story::body(doc);
        let stored: &[BlockContent] = &[];
        let entries = bridge.write_story(
            (doc, source),
            &story,
            (0, stored),
            &nodes,
            (None, None),
            ids,
        )?;
        bridge.body = entries;
        Ok(bridge)
    }

    /// Makes the shared document `doc` hold the whole body of `source` and its tables, as the
    /// edits of an agent that wrote a new file do: each block that both share keeps its IDs,
    /// and the characters of the others change one by one.
    pub(crate) fn rewrite(
        doc: &LoroDoc,
        source: &SourceDocument,
        ids: Ids<'_>,
    ) -> Result<Self, CollabError> {
        let mut bridge = Self::default();
        let story = Story::body(doc);
        let stored = story.read_all()?;
        let nodes = source.body_blocks();
        let entries = bridge.write_story(
            (doc, source),
            &story,
            (0, &stored),
            &nodes,
            (None, None),
            ids,
        )?;
        bridge.body = entries;
        Ok(bridge)
    }

    /// Writes the changes `changes` of a commit of `source` into the shared document `doc`.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::NotShared`] for a commit that changed what the shared document
    /// does not hold: another story than the body, or a part other than relationships.
    pub(crate) fn write_commit(
        &mut self,
        doc: &LoroDoc,
        source: &SourceDocument,
        changes: &ChangeSet,
        ids: Ids<'_>,
    ) -> Result<(), CollabError> {
        if changes.story != StoryKey::Body || changes.parts.iter().any(|part| !relationships(part))
        {
            return Err(CollabError::NotShared);
        }
        let nodes = source.body_blocks();
        let body_nodes: HashSet<NodeKey> = self
            .body
            .iter()
            .map(|entry| entry.node)
            .chain(nodes.iter().copied().filter_map(block_node))
            .collect();
        let mut dirty = Dirty::default();
        let touched = changes
            .text
            .iter()
            .map(|change| change.paragraph)
            .chain(changes.blocks.iter().copied().map(BlockChange::node));
        for node in touched {
            self.classify(source, node, &body_nodes, &mut dirty);
        }
        self.write_body(doc, source, &nodes, &dirty.body, ids)?;
        for id in &dirty.tables {
            let Some(known) = self.tables.get(id).cloned() else {
                continue;
            };
            if !attached(source, known.node) {
                continue;
            }
            let cells: BTreeSet<CellKey> = dirty
                .cells
                .keys()
                .filter(|(table, _)| table == id)
                .map(|(_, key)| key.clone())
                .collect();
            self.write_table_of((doc, source), known.node, id, Some(&cells), ids)?;
        }
        for ((id, key), cell) in &dirty.cells {
            if !dirty.tables.contains(id) && attached(source, *cell) {
                self.write_cell((doc, source), id, key, *cell, ids)?;
            }
        }
        self.prune(source);
        Ok(())
    }

    /// Adds to `dirty` what the change of the element `node` changed: the table whose own
    /// element it is or holds it outside a cell, the cell whose story holds it, or the block of
    /// the body that holds it.
    fn classify(
        &self,
        source: &SourceDocument,
        node: NodeKey,
        body: &HashSet<NodeKey>,
        dirty: &mut Dirty,
    ) {
        let part = source.main();
        let mut at = Some(node);
        while let Some(current) = at {
            if let Some(id) = self.table_of.get(&current) {
                dirty.tables.insert(id.clone());
                return;
            }
            if let Some((id, key)) = self.cells.get(&current) {
                dirty.cells.insert((id.clone(), key.clone()), current);
                return;
            }
            if body.contains(&current) {
                dirty.body.insert(current);
                return;
            }
            at = part.parent(current);
        }
    }

    /// Writes the blocks of the body from the first that changed to the last into the shared
    /// document: those whose element is new, moved or in `dirty`.
    fn write_body(
        &mut self,
        doc: &LoroDoc,
        source: &SourceDocument,
        nodes: &[Block],
        dirty: &HashSet<NodeKey>,
        ids: Ids<'_>,
    ) -> Result<(), CollabError> {
        let keys: Vec<Option<NodeKey>> = nodes.iter().copied().map(block_node).collect();
        let same = |entry: &Entry, key: Option<&Option<NodeKey>>| {
            key.copied().flatten() == Some(entry.node) && !dirty.contains(&entry.node)
        };
        let mut first = 0;
        while let Some(entry) = self.body.get(first)
            && first < keys.len()
            && same(entry, keys.get(first))
        {
            first += 1;
        }
        let mut tail = 0;
        while tail < self.body.len() - first && tail < keys.len() - first {
            let old = self.body.get(self.body.len() - 1 - tail);
            let new = keys.get(keys.len() - 1 - tail);
            if !old.is_some_and(|entry| same(entry, new)) {
                break;
            }
            tail += 1;
        }
        if first == self.body.len() && first == keys.len() {
            return Ok(());
        }
        while first > 0 && !self.body.get(first - 1).is_some_and(Entry::ended) {
            first -= 1;
        }
        let (old_end, new_end) = (self.body.len() - tail, keys.len() - tail);
        let start = lengths(self.body.get(..first));
        let length = lengths(self.body.get(first..old_end));
        let story = Story::body(doc);
        let stored = story.read(start..start + length)?;
        let around = (
            first
                .checked_sub(1)
                .and_then(|index| self.body.get(index))
                .map(|entry| entry.kind),
            self.body.get(old_end).map(|entry| entry.kind),
        );
        let region = nodes.get(first..new_end).ok_or(CollabError::Diverged)?;
        let entries =
            self.write_story((doc, source), &story, (start, &stored), region, around, ids)?;
        self.body.splice(first..old_end, entries);
        Ok(())
    }

    /// Writes the engine's blocks `nodes`, which stand between blocks of the kinds `around`,
    /// into `story` over its blocks `stored` from the character `start`, writes each table
    /// among them that the shared document does not hold yet, and gives their entries.
    fn write_story(
        &mut self,
        (doc, source): (&LoroDoc, &SourceDocument),
        story: &Story,
        (start, stored): (usize, &[BlockContent]),
        nodes: &[Block],
        around: (Option<BlockKind>, Option<BlockKind>),
        ids: Ids<'_>,
    ) -> Result<Vec<Entry>, CollabError> {
        let engine = engine_blocks(source, nodes, &|node| self.table_of.get(&node).cloned())?;
        let held = held(&engine, around);
        let new: Vec<BlockContent> = engine
            .iter()
            .zip(&held)
            .filter(|(_, held)| **held)
            .map(|(block, _)| block.content.clone())
            .collect();
        let mut written = story.write(start, stored, &new, ids)?.into_iter();
        let mut entries = Vec::with_capacity(engine.len());
        let mut new_tables = Vec::new();
        for (block, held) in engine.iter().zip(held) {
            if !held {
                entries.push(Entry::implied(block.node));
                continue;
            }
            let content = written.next().ok_or(CollabError::Diverged)?;
            if let BlockContent::Table(Some(id)) = &content
                && self.table_of.get(&block.node) != Some(id)
            {
                new_tables.push((block.node, id.clone()));
            }
            entries.push(Entry::of(block.node, &content));
        }
        for (node, id) in new_tables {
            self.write_table_of((doc, source), node, &id, None, ids)?;
        }
        Ok(entries)
    }

    /// Writes the engine's table `node` into the shared table `id`: its grid, its properties
    /// and the story of each cell that is new or among `cells`, or of every cell without
    /// `cells`.
    fn write_table_of(
        &mut self,
        (doc, source): (&LoroDoc, &SourceDocument),
        node: NodeKey,
        id: &str,
        cells: Option<&BTreeSet<CellKey>>,
        ids: Ids<'_>,
    ) -> Result<(), CollabError> {
        let tables = doc.get_map(TABLES);
        let engine = engine_table(source, node)?;
        let known = self
            .tables
            .get(id)
            .filter(|known| known.node == node)
            .map_or_default(|known| known.ids.clone());
        let shared = shared_table(&tables, id);
        let table = table_ids(&engine, &known, shared.as_ref(), ids);
        let returned = write_table(&tables, id, &engine, &table)?;
        self.remember(node, id, &known, &table);
        for cell in engine.rows.iter().flat_map(|row| &row.cells) {
            let Some(key) = table.cells.get(&cell.node) else {
                continue;
            };
            let fresh = !known.cells.contains_key(&cell.node) || returned.contains(&key.key());
            if fresh || cells.is_none_or(|cells| cells.contains(key)) {
                self.write_cell((doc, source), id, key, cell.node, ids)?;
            }
        }
        Ok(())
    }

    /// Writes the story of the engine's cell `cell` into the story of the cell `key` of the
    /// shared table `id`.
    fn write_cell(
        &mut self,
        (doc, source): (&LoroDoc, &SourceDocument),
        id: &str,
        key: &CellKey,
        cell: NodeKey,
        ids: Ids<'_>,
    ) -> Result<(), CollabError> {
        let tables = doc.get_map(TABLES);
        if let Some(known) = self.tables.get(id) {
            let engine = engine_table(source, known.node)?;
            if let Some(found) = engine
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .find(|other| other.node == cell)
            {
                write_cell_entry(&tables, id, key, found)?;
            }
        }
        let story = ensure_cell_story(&tables, id, key)?;
        let stored = story.read_all()?;
        let nodes = source.cell_blocks(cell)?;
        self.write_story(
            (doc, source),
            &story,
            (0, &stored),
            &nodes,
            (None, None),
            ids,
        )?;
        Ok(())
    }

    /// Knows the engine's table `node` as the shared table `id` with the IDs `table`, and
    /// forgets the cells of the IDs `before` that it no longer holds.
    fn remember(&mut self, node: NodeKey, id: &str, before: &TableIds, table: &TableIds) {
        for cell in before.cells.keys() {
            if !table.cells.contains_key(cell) {
                self.cells.remove(cell);
            }
        }
        for (cell, key) in &table.cells {
            self.cells.insert(*cell, (id.to_owned(), key.clone()));
        }
        if let Some(old) = self.tables.get(id).map(|known| known.node)
            && old != node
        {
            self.table_of.remove(&old);
        }
        self.table_of.insert(node, id.to_owned());
        self.tables.insert(
            id.to_owned(),
            Known {
                node,
                ids: table.clone(),
            },
        );
    }

    /// Forgets the tables and the cells that are no longer in the document.
    fn prune(&mut self, source: &SourceDocument) {
        let gone: Vec<String> = self
            .tables
            .iter()
            .filter(|(_, known)| !attached(source, known.node))
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            if let Some(known) = self.tables.remove(&id) {
                self.table_of.remove(&known.node);
                for cell in known.ids.cells.keys() {
                    self.cells.remove(cell);
                }
            }
        }
    }

    /// Makes the engine's document hold the changes `deltas` of the shared document `doc`,
    /// with transactions outside its history, and gives their commits.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::Diverged`] when the engine's document is not the one that the
    /// bridge knows, and the engine's refusals.
    pub(crate) fn apply(
        &mut self,
        doc: &LoroDoc,
        deltas: &[CollabDelta],
        host: &mut dyn EngineHost,
    ) -> Result<Vec<Commit>, CollabError> {
        let mut work = Work::of(deltas);
        if work.all {
            work.tables = shared_ids(doc);
        }
        let mut commits = Vec::new();
        let mut synced = HashSet::new();
        self.sync_body(doc, host, &work, (&mut commits, &mut synced))?;
        for id in &work.tables {
            let Some(known) = self.tables.get(id).cloned() else {
                continue;
            };
            if synced.contains(id) || !attached(host.source(), known.node) {
                continue;
            }
            let cells: BTreeSet<CellKey> = work
                .cells
                .iter()
                .filter(|(table, _)| table == id)
                .map(|(_, key)| key.clone())
                .collect();
            let cells = (!work.all).then_some(&cells);
            self.sync_table(
                doc,
                host,
                (id, known.node, cells),
                (&mut commits, &mut synced),
            )?;
        }
        for (id, key) in &work.cells {
            if work.tables.contains(id) || synced.contains(id) {
                continue;
            }
            let Some(cell) = self.cell_node(id, key) else {
                continue;
            };
            if attached(host.source(), cell) {
                self.sync_cell(doc, host, (id, key, cell), (&mut commits, &mut synced))?;
            }
        }
        self.prune(host.source());
        Ok(commits)
    }

    /// The engine's cell of the key `key` of the table `id`.
    fn cell_node(&self, id: &str, key: &CellKey) -> Option<NodeKey> {
        self.tables
            .get(id)?
            .ids
            .cells
            .iter()
            .find(|(_, other)| *other == key)
            .map(|(node, _)| *node)
    }

    /// Makes the blocks of the engine's body around the characters that `work` names hold the
    /// blocks of the shared document there.
    fn sync_body(
        &mut self,
        doc: &LoroDoc,
        host: &mut dyn EngineHost,
        work: &Work,
        done: (&mut Vec<Commit>, &mut HashSet<String>),
    ) -> Result<(), CollabError> {
        let story = Story::body(doc);
        let before = lengths(Some(&self.body));
        let shift = signed(story.len()) - signed(before);
        let Some((first, last)) = self.body_region(work, shift) else {
            return Ok(());
        };
        let start = lengths(self.body.get(..first));
        let length = lengths(self.body.get(first..last));
        let end = (start + length)
            .checked_add_signed(shift)
            .ok_or(CollabError::Diverged)?;
        let around = (
            first
                .checked_sub(1)
                .and_then(|index| self.body.get(index))
                .map(|entry| entry.kind),
            self.body.get(last).map(|entry| entry.kind),
        );
        let wanted = complete(around.0, story.read(start..end)?, around.1);
        let nodes = host.source().body_blocks();
        let known = nodes.len() == self.body.len()
            && nodes
                .iter()
                .zip(&self.body)
                .all(|(block, entry)| block_node(*block) == Some(entry.node));
        if !known {
            return Err(CollabError::Diverged);
        }
        let entries =
            self.sync_story(doc, host, (Place::Body, nodes, first, last), &wanted, done)?;
        self.body.splice(first..last, entries);
        Ok(())
    }

    /// The blocks of the body, from the first to the end of the last, whose characters or
    /// properties `work` names, grown so that the stretch starts at a paragraph after a block
    /// that the text ends, or at the story's start, and ends with a paragraph mark or at the
    /// story's end; `shift` is how far the update moved the end of the body's text.
    fn body_region(&self, work: &Work, shift: isize) -> Option<(usize, usize)> {
        let count = self.body.len();
        if work.all || (work.hull.is_none() && shift != 0) {
            return Some((0, count));
        }
        let (mut first, mut last) = work
            .hull
            .map_or((count, 0), |hull| self.hull_blocks(hull, shift));
        for index in work
            .paragraphs
            .iter()
            .filter_map(|id| self.paragraph_index(id))
        {
            first = first.min(index);
            last = last.max(index + 1);
        }
        (first < last).then(|| self.grown_to_paragraphs(first, last))
    }

    /// The blocks of the body from the one before the character `from` to the end of the one
    /// that holds the character `to`, which is in the text after an update that moved the end
    /// of the body's text by `shift`.
    fn hull_blocks(&self, (from, to): (usize, usize), shift: isize) -> (usize, usize) {
        let count = self.body.len();
        let mut starts = Vec::with_capacity(count);
        let mut at = 0;
        for entry in &self.body {
            starts.push(at);
            at += entry.len;
        }
        let total = at;
        let block_at = |place: usize| {
            (place < total).then(|| {
                starts
                    .partition_point(|start| *start <= place)
                    .saturating_sub(1)
            })
        };
        let to = to.checked_add_signed(-shift).unwrap_or(0);
        let first = from.checked_sub(1).map_or(0, |before| {
            block_at(before).unwrap_or(count.saturating_sub(1))
        });
        let last = block_at(to).map_or(count, |index| index + 1);
        (first, last)
    }

    /// The index of the body's block that is the paragraph with the ID `id`.
    fn paragraph_index(&self, id: &str) -> Option<usize> {
        self.body
            .iter()
            .position(|entry| entry.marked_paragraph() && entry.id.as_deref() == Some(id))
    }

    /// The blocks from `first` to `last`, grown so that they start at a paragraph after a block
    /// that the text ends, or at the story's start, and end with a paragraph mark or at the
    /// story's end.
    fn grown_to_paragraphs(&self, mut first: usize, mut last: usize) -> (usize, usize) {
        let count = self.body.len();
        let opens = |index: usize| {
            self.body
                .get(index)
                .is_some_and(|entry| matches!(entry.kind, BlockKind::Paragraph))
                && index
                    .checked_sub(1)
                    .and_then(|before| self.body.get(before))
                    .is_some_and(Entry::ended)
        };
        while first > 0 && !opens(first) {
            first -= 1;
        }
        let closed = |end: usize| {
            end.checked_sub(1)
                .and_then(|index| self.body.get(index))
                .is_some_and(Entry::marked_paragraph)
        };
        while last < count && !closed(last) {
            last += 1;
        }
        (first, last.min(count))
    }

    /// Makes the blocks from `first` to `last` of the engine's story at `place`, whose blocks
    /// are `before`, hold `wanted`: the text edits in one transaction, the formatting edits in a
    /// second, then the grid and the cells of each table there that the engine did not hold as
    /// that table. Gives the entries of the blocks.
    fn sync_story(
        &mut self,
        doc: &LoroDoc,
        host: &mut dyn EngineHost,
        (place, before, first, last): (Place, Vec<Block>, usize, usize),
        wanted: &[BlockContent],
        (commits, synced): (&mut Vec<Commit>, &mut HashSet<String>),
    ) -> Result<Vec<Entry>, CollabError> {
        let region = before.get(first..last).ok_or(CollabError::Diverged)?;
        let old = engine_blocks(host.source(), region, &|node| {
            self.table_of.get(&node).cloned()
        })?;
        let edits = text_edits(&old, wanted)?;
        if !edits.is_empty() {
            commits.push(host.transact(&edits)?);
        }
        // Edits within paragraphs leave the story's blocks as they were, so that the story is
        // read again only after edits that add, split, join or remove blocks.
        let count = before.len();
        let after = if edits.iter().all(keeps_blocks) {
            before
        } else {
            place.blocks(host.source())?
        };
        if after.len() + (last - first) != count + wanted.len() {
            return Err(CollabError::Diverged);
        }
        let region = after
            .get(first..first + wanted.len())
            .ok_or(CollabError::Diverged)?;
        let mut format = Vec::new();
        let mut tables = Vec::new();
        let mut entries = Vec::with_capacity(wanted.len());
        for (block, content) in region.iter().zip(wanted) {
            match (*block, content) {
                (Block::Paragraph(node), BlockContent::Paragraph(paragraph)) => {
                    let engine = paragraph_of(&host.source().paragraph_elements(node)?);
                    format.extend(format_edits(node, &engine, paragraph)?);
                }
                (Block::Table(node), BlockContent::Table(Some(id))) => {
                    tables.push((node, id.clone()));
                }
                _ => return Err(CollabError::Diverged),
            }
            let node = block_node(*block).ok_or(CollabError::Diverged)?;
            entries.push(Entry::of(node, content));
        }
        if !format.is_empty() {
            commits.push(host.transact(&format)?);
        }
        for (node, id) in tables {
            if self.table_of.get(&node) != Some(&id) {
                self.sync_table(doc, host, (&id, node, None), (commits, synced))?;
            }
        }
        Ok(entries)
    }

    /// Makes the engine's table `node` hold the shared table `id`: its rows, its grid, its
    /// properties, then the story of each cell that is new or among `cells`, or of every cell
    /// without `cells`.
    fn sync_table(
        &mut self,
        doc: &LoroDoc,
        host: &mut dyn EngineHost,
        (id, node, cells): (&str, NodeKey, Option<&BTreeSet<CellKey>>),
        (commits, synced): (&mut Vec<Commit>, &mut HashSet<String>),
    ) -> Result<(), CollabError> {
        synced.insert(id.to_owned());
        let known = self
            .tables
            .get(id)
            .filter(|known| known.node == node)
            .map_or_default(|known| known.ids.clone());
        let shared = shared_table(&doc.get_map(TABLES), id)
            .filter(|shared| !shared.rows.is_empty() && !shared.columns.is_empty());
        let Some(shared) = shared else {
            self.remember(node, id, &known, &known);
            return Ok(());
        };
        let engine = engine_table(host.source(), node)?;
        let edits = row_edits(&engine, &known, &shared)?;
        if !edits.is_empty() {
            commits.push(host.transact(&edits)?);
        }
        let engine = engine_table(host.source(), node)?;
        let edits = grid_edits(node, &engine, &known, &shared)?;
        if !edits.is_empty() {
            commits.push(host.transact(&edits)?);
        }
        let engine = engine_table(host.source(), node)?;
        let table = grid_ids(&engine, &shared)?;
        let edits = table_property_edits(node, &engine, &shared);
        if !edits.is_empty() {
            commits.push(host.transact(&edits)?);
        }
        self.remember(node, id, &known, &table);
        for (row, wanted) in engine.rows.iter().zip(&shared.rows) {
            for (cell, slot) in row.cells.iter().zip(&wanted.slots) {
                let fresh = !known.cells.contains_key(&cell.node);
                if fresh || cells.is_none_or(|cells| cells.contains(&slot.key)) {
                    self.sync_cell(doc, host, (id, &slot.key, cell.node), (commits, synced))?;
                }
            }
        }
        Ok(())
    }

    /// Makes the story of the engine's cell `cell` hold the story of the cell `key` of the
    /// shared table `id`.
    fn sync_cell(
        &mut self,
        doc: &LoroDoc,
        host: &mut dyn EngineHost,
        (id, key, cell): (&str, &CellKey, NodeKey),
        done: (&mut Vec<Commit>, &mut HashSet<String>),
    ) -> Result<(), CollabError> {
        let content = match cell_story(&doc.get_map(TABLES), id, key) {
            Some(story) => story.read_all()?,
            None => Vec::new(),
        };
        let wanted = complete(None, content, None);
        let blocks = host.source().cell_blocks(cell)?;
        let count = blocks.len();
        self.sync_story(
            doc,
            host,
            (Place::Cell(cell), blocks, 0, count),
            &wanted,
            done,
        )?;
        Ok(())
    }
}

impl Bridge {
    /// The text of the story that holds the paragraph of `position` and the place of
    /// `position` among its characters.
    ///
    /// # Errors
    ///
    /// Returns [`CollabError::NotShared`] for a paragraph that the shared document does not
    /// hold.
    pub(crate) fn text_place(
        &self,
        doc: &LoroDoc,
        source: &SourceDocument,
        position: EditPosition,
    ) -> Result<(LoroText, usize), CollabError> {
        let paragraph = position.paragraph;
        let (text, entries) = if self.body.iter().any(|entry| entry.node == paragraph) {
            (Story::body(doc).text, self.body.clone())
        } else {
            let (id, key, cell) = self
                .cell_holding(source, paragraph)
                .ok_or(CollabError::NotShared)?;
            let story =
                cell_story(&doc.get_map(TABLES), &id, &key).ok_or(CollabError::NotShared)?;
            let entries = cell_entries(source, &story, cell)?;
            (story.text, entries)
        };
        let mut start = 0;
        for entry in &entries {
            if entry.node == paragraph {
                let own = source.text(paragraph)?;
                let chars = own
                    .text()
                    .get(..position.offset)
                    .ok_or(CollabError::NotShared)?
                    .chars()
                    .count();
                return Ok((text, start + chars));
            }
            start += entry.len;
        }
        Err(CollabError::NotShared)
    }

    /// The place of the source at the character `index` of the text `container`, on the side
    /// `affinity`: in the paragraph that holds it, or at the start of the paragraph after a
    /// table's character.
    pub(crate) fn source_place(
        &self,
        doc: &LoroDoc,
        source: &SourceDocument,
        (container, index): (&ContainerID, usize),
        affinity: Affinity,
    ) -> Option<EditPosition> {
        let entries = self.story_entries(doc, source, container)?;
        let mut start = 0;
        let mut after_table = false;
        for entry in &entries {
            let paragraph = matches!(entry.kind, BlockKind::Paragraph);
            match (paragraph, entry.offset_of(start, index)) {
                (true, _) if after_table => {
                    return paragraph_place(source, entry.node, 0, affinity);
                }
                (true, Some(offset)) => {
                    return paragraph_place(source, entry.node, offset, affinity);
                }
                (true, None) => {}
                (false, _) => after_table |= start == index,
            }
            start += entry.len;
        }
        None
    }

    /// The entries of the story whose text is `container`: the body's, or a cell's.
    fn story_entries(
        &self,
        doc: &LoroDoc,
        source: &SourceDocument,
        container: &ContainerID,
    ) -> Option<Vec<Entry>> {
        if *container == Story::body(doc).text.id() {
            return Some(self.body.clone());
        }
        let keys = path_keys(&doc.get_path_to_container(container)?);
        let [tables, id, cells, key, ..] = keys.as_slice() else {
            return None;
        };
        if tables != TABLES || cells != crate::table::CELLS {
            return None;
        }
        let key = CellKey::parse(key)?;
        let cell = self.cell_node(id, &key)?;
        let story = cell_story(&doc.get_map(TABLES), id, &key)?;
        cell_entries(source, &story, cell).ok()
    }

    /// The cell that holds the paragraph `paragraph` of `source`, with its table's ID and its
    /// key.
    fn cell_holding(
        &self,
        source: &SourceDocument,
        paragraph: NodeKey,
    ) -> Option<(String, CellKey, NodeKey)> {
        let part = source.main();
        let mut at = part.parent(paragraph);
        while let Some(current) = at {
            if let Some((id, key)) = self.cells.get(&current) {
                return Some((id.clone(), key.clone(), current));
            }
            at = part.parent(current);
        }
        None
    }
}

/// The place of `source` after the character `offset` of the paragraph `paragraph`, on the
/// side `affinity`, or at its end when it holds fewer characters.
fn paragraph_place(
    source: &SourceDocument,
    paragraph: NodeKey,
    offset: usize,
    affinity: Affinity,
) -> Option<EditPosition> {
    let text = source.text(paragraph).ok()?;
    let bytes = text
        .text()
        .char_indices()
        .nth(offset)
        .map_or(text.text().len(), |(byte, _)| byte);
    Some(EditPosition::new(paragraph, bytes, affinity))
}

/// The entries of the engine's cell `cell`, whose story in the shared document is `story`.
fn cell_entries(
    source: &SourceDocument,
    story: &Story,
    cell: NodeKey,
) -> Result<Vec<Entry>, CollabError> {
    let wanted = complete(None, story.read_all()?, None);
    let nodes = source.cell_blocks(cell)?;
    if nodes.len() != wanted.len() {
        return Err(CollabError::Diverged);
    }
    nodes
        .iter()
        .zip(&wanted)
        .map(|(block, content)| {
            block_node(*block)
                .map(|node| Entry::of(node, content))
                .ok_or(CollabError::Diverged)
        })
        .collect()
}

/// The keys of the path `path` from its root, with the root's name first.
fn path_keys(path: &[(ContainerID, Index)]) -> Vec<String> {
    let mut keys = Vec::with_capacity(path.len() + 1);
    if let Some((ContainerID::Root { name, .. }, _)) = path.first() {
        keys.push(name.to_string());
    }
    for (_, index) in path.iter().skip(1) {
        if let Index::Key(key) = index {
            keys.push(key.to_string());
        }
    }
    keys
}

/// The sum of the lengths of `entries`.
fn lengths(entries: Option<&[Entry]>) -> usize {
    entries.map_or(0, |entries| entries.iter().map(|entry| entry.len).sum())
}

/// Whether the element `node` is in the current version of `source`'s main part.
fn attached(source: &SourceDocument, node: NodeKey) -> bool {
    let part = source.main();
    let Ok(root) = part.root_element() else {
        return false;
    };
    let mut at = Some(node);
    while let Some(current) = at {
        if current == root {
            return true;
        }
        at = part.parent(current);
    }
    false
}

/// The IDs of the tables of the shared document `doc`.
fn shared_ids(doc: &LoroDoc) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    doc.get_map(TABLES).for_each(|key, _| {
        ids.insert(key.to_owned());
    });
    ids
}

/// Whether the shared document holds each of the engine's blocks `blocks`, which stand between
/// blocks of the kinds `around`: all but an empty paragraph without properties where the shared
/// document reads one without holding it, between two tables, after a table at the end of the
/// story and alone in a story.
fn held(
    blocks: &[EngineBlock],
    (previous, next): (Option<BlockKind>, Option<BlockKind>),
) -> Vec<bool> {
    let kinds: Vec<BlockKind> = blocks.iter().map(|block| block.content.kind()).collect();
    blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let BlockContent::Paragraph(paragraph) = &block.content else {
                return true;
            };
            if paragraph.len() > 0 || !paragraph.properties.is_empty() {
                return true;
            }
            let before = match index.checked_sub(1) {
                Some(index) => kinds.get(index).copied(),
                None => previous,
            };
            let after = if index + 1 == blocks.len() {
                next
            } else {
                kinds.get(index + 1).copied()
            };
            !matches!(
                (before, after),
                (Some(BlockKind::Table), Some(BlockKind::Table) | None) | (None, None)
            )
        })
        .collect()
}

/// The edits that make the rows of the engine's table `engine`, whose IDs `known` holds, the
/// rows of `shared`: new rows go in next to their neighbors before the rows that went are
/// removed, so that the table keeps a row.
fn row_edits(
    engine: &EngineTable,
    known: &TableIds,
    shared: &SharedTable,
) -> Result<Vec<Edit>, CollabError> {
    let old: Vec<String> = if known.rows.len() == engine.rows.len() {
        known.rows.clone()
    } else {
        (0..engine.rows.len())
            .map(|index| format!("\u{0}{index}"))
            .collect()
    };
    let wanted: Vec<String> = shared.rows.iter().map(|row| row.id.clone()).collect();
    let first_cell = |index: usize| {
        engine
            .rows
            .get(index)
            .and_then(|row| row.cells.first())
            .map(|cell| cell.node)
            .ok_or(CollabError::Diverged)
    };
    let mut edits = Vec::new();
    for change in diff(&old, &wanted).into_iter().rev() {
        let count = change.insert.len();
        if count > 0 {
            let (cell, below) = match change.old.checked_sub(1) {
                Some(before) => (first_cell(before)?, true),
                None => (first_cell(change.old)?, false),
            };
            edits.push(Edit::InsertRows { cell, below, count });
        }
        if change.delete > 0 {
            edits.push(Edit::DeleteRows {
                first: first_cell(change.old)?,
                last: first_cell(change.old + change.delete - 1)?,
            });
        }
    }
    Ok(edits)
}

/// The edits that make the columns of the engine's table `node`, `engine`, and the cells of each
/// of its rows those of `shared`, each cell of the engine that the shared table holds by its
/// key kept and the others new.
fn grid_edits(
    node: NodeKey,
    engine: &EngineTable,
    known: &TableIds,
    shared: &SharedTable,
) -> Result<Vec<Edit>, CollabError> {
    if engine.rows.len() != shared.rows.len() {
        return Err(CollabError::Diverged);
    }
    let mut edits = Vec::new();
    if engine.columns != shared.widths {
        edits.push(Edit::SetGridColumns {
            table: node,
            widths: shared.widths.clone(),
        });
    }
    for (row, wanted) in engine.rows.iter().zip(&shared.rows) {
        let slots: Vec<GridSlot> = wanted
            .slots
            .iter()
            .map(|slot| {
                let cell = row
                    .cells
                    .iter()
                    .find(|cell| known.cells.get(&cell.node) == Some(&slot.key))
                    .map(|cell| cell.node);
                GridSlot::new(cell, slot.span, slot.merge)
            })
            .collect();
        let same = row.before == wanted.before
            && row.after == wanted.after
            && row.cells.len() == slots.len()
            && row.cells.iter().zip(&slots).all(|(cell, slot)| {
                slot.cell == Some(cell.node) && cell.span == slot.span && cell.merge == slot.merge
            });
        if !same {
            edits.push(Edit::SetRowGrid {
                row: row.node,
                before: wanted.before,
                cells: slots,
                after: wanted.after,
            });
        }
    }
    Ok(edits)
}

/// The IDs of the engine's table `engine` once it holds the grid of `shared`.
fn grid_ids(engine: &EngineTable, shared: &SharedTable) -> Result<TableIds, CollabError> {
    let mut cells = HashMap::new();
    for (row, wanted) in engine.rows.iter().zip(&shared.rows) {
        if row.cells.len() != wanted.slots.len() {
            return Err(CollabError::Diverged);
        }
        for (cell, slot) in row.cells.iter().zip(&wanted.slots) {
            cells.insert(cell.node, slot.key.clone());
        }
    }
    Ok(TableIds {
        rows: shared.rows.iter().map(|row| row.id.clone()).collect(),
        columns: shared.columns.clone(),
        cells,
    })
}

/// The edits that make the properties of the engine's table `node`, `engine`, of its rows and of
/// its cells those of `shared`, whose grid it holds.
fn table_property_edits(node: NodeKey, engine: &EngineTable, shared: &SharedTable) -> Vec<Edit> {
    let mut edits = owner_edits(
        PropertyOwner::Table(node),
        &engine.properties,
        &shared.properties,
    );
    for (row, wanted) in engine.rows.iter().zip(&shared.rows) {
        edits.extend(owner_edits(
            PropertyOwner::Row(row.node),
            &row.properties,
            &wanted.properties,
        ));
        edits.extend(owner_edits(
            PropertyOwner::RowExceptions(row.node),
            &row.exceptions,
            &wanted.exceptions,
        ));
        for (cell, slot) in row.cells.iter().zip(&wanted.slots) {
            edits.extend(owner_edits(
                PropertyOwner::Cell(cell.node),
                &cell.properties,
                &slot.properties,
            ));
        }
    }
    edits
}

/// The edits that make the properties `current` of `owner` the properties `wanted`.
fn owner_edits(owner: PropertyOwner, current: &Marks, wanted: &Marks) -> Vec<Edit> {
    let mut edits = Vec::new();
    for (name, markup) in wanted {
        if current.get(name) != Some(markup) {
            edits.push(Edit::SetPropertyElement {
                owner,
                name: name.clone(),
                xml: Some(markup.clone()),
            });
        }
    }
    for name in current.keys() {
        if !wanted.contains_key(name) {
            edits.push(Edit::SetPropertyElement {
                owner,
                name: name.clone(),
                xml: None,
            });
        }
    }
    edits
}
