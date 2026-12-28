//! Tests of the shared document and the room client: copies of one document that edit it at the
//! same time, take each other's updates in any order and end with the same document.

mod cases;
mod random;

use std::fmt::Write as _;

use f_office::transaction::{
    Affinity, Block, Commit, Edit, EditPosition, EditRange, HistoryMode, NewTable, NodeKey,
    PropertyElement, Refusal, RunProperty, SourceDocument,
};
use f_office::{BlankDocument, Limits, Target, blank_document};
use f_office_docs::editor::SourceHost;

use crate::content::paragraph_of;
use crate::doc::open_source;
use crate::{CollabDoc, CollabError, CollabHost};

/// A copy of the document in a room.
pub(super) type Client = CollabHost<SourceDocument>;

/// The width of the tables of the tests, in twentieths of a point.
const TABLE_WIDTH: u32 = 9000;

/// A document made from a blank document, with the paragraphs `paragraphs` and, after them, a
/// table of `table` rows and columns whose cells hold their row and column.
pub(super) fn document(paragraphs: &[&str], table: Option<(usize, usize)>) -> Vec<u8> {
    let blank = blank_document(&BlankDocument::default()).unwrap();
    let mut source = open_source(&blank).unwrap();
    for (index, text) in paragraphs.iter().enumerate() {
        if index > 0 {
            let last = body_paragraphs(&source)[index - 1];
            let end = source.text(last).unwrap().text().len();
            let at = EditPosition::new(last, end, Affinity::Before);
            source
                .apply(&[Edit::SplitParagraph { at }], None, HistoryMode::New)
                .unwrap();
        }
        let paragraph = body_paragraphs(&source)[index];
        let at = EditRange::caret(typing(&source, paragraph, 0));
        replace(&mut source, at, text);
    }
    if let Some((rows, columns)) = table {
        let last = *body_paragraphs(&source).last().unwrap();
        let end = source.text(last).unwrap().text().len();
        let at = EditPosition::new(last, end, Affinity::Before);
        let table = NewTable::new(rows, columns, TABLE_WIDTH);
        source
            .apply(&[Edit::InsertTable { at, table }], None, HistoryMode::New)
            .unwrap();
        let node = tables(&source)[0];
        let elements = source.table_elements(node).unwrap();
        for (row, cells) in elements.rows.iter().enumerate() {
            for (column, cell) in cells.cells.iter().enumerate() {
                let paragraph = cell_paragraphs(&source, cell.cell)[0];
                let at = EditRange::caret(typing(&source, paragraph, 0));
                replace(&mut source, at, &format!("r{row}c{column}"));
            }
        }
    }
    source.write_package(&blank, &Limits::default()).unwrap()
}

/// Replaces `range` of `source` with `text`, in the source's own history.
fn replace(source: &mut SourceDocument, range: EditRange, text: &str) {
    let edit = Edit::ReplaceText {
        range,
        text: text.to_owned(),
    };
    source.apply(&[edit], None, HistoryMode::New).unwrap();
}

/// The paragraphs of the body of `source`, outside its tables.
pub(super) fn body_paragraphs(source: &SourceDocument) -> Vec<NodeKey> {
    source
        .body_blocks()
        .into_iter()
        .filter_map(|block| match block {
            Block::Paragraph(node) => Some(node),
            _ => None,
        })
        .collect()
}

/// The tables of the body of `source`.
pub(super) fn tables(source: &SourceDocument) -> Vec<NodeKey> {
    source
        .body_blocks()
        .into_iter()
        .filter_map(|block| match block {
            Block::Table(node) => Some(node),
            _ => None,
        })
        .collect()
}

/// The paragraphs of the cell `cell` of `source`.
pub(super) fn cell_paragraphs(source: &SourceDocument, cell: NodeKey) -> Vec<NodeKey> {
    source
        .cell_blocks(cell)
        .unwrap()
        .into_iter()
        .filter_map(|block| match block {
            Block::Paragraph(node) => Some(node),
            _ => None,
        })
        .collect()
}

/// The texts of the paragraphs of the body of `source`, outside its tables.
pub(super) fn texts(source: &SourceDocument) -> Vec<String> {
    body_paragraphs(source)
        .into_iter()
        .map(|paragraph| source.text(paragraph).unwrap().text().to_owned())
        .collect()
}

/// The place after the `chars` first characters of `paragraph` of `source`, on the side that
/// text typed there joins.
pub(super) fn typing(source: &SourceDocument, paragraph: NodeKey, chars: usize) -> EditPosition {
    let at = position_on(source, paragraph, chars, Affinity::Before);
    EditPosition::typing(paragraph, at.offset)
}

/// The place after the `chars` first characters of `paragraph` of `source`, on the side
/// `affinity`.
pub(super) fn position_on(
    source: &SourceDocument,
    paragraph: NodeKey,
    chars: usize,
    affinity: Affinity,
) -> EditPosition {
    let map = source.text(paragraph).unwrap();
    let text = map.text();
    let offset = text
        .char_indices()
        .nth(chars)
        .map_or(text.len(), |(at, _)| at);
    EditPosition::new(paragraph, offset, affinity)
}

/// The number of characters before `position` in its paragraph of `source`.
pub(super) fn chars_before(source: &SourceDocument, position: EditPosition) -> usize {
    let map = source.text(position.paragraph).unwrap();
    map.text()[..position.offset].chars().count()
}

/// The range of the body of `client` from character `from` of its paragraph `first` to
/// character `to` of its paragraph `last`: the place where text typed there goes when the two
/// are one.
pub(super) fn range(
    client: &Client,
    (first, from): (usize, usize),
    (last, to): (usize, usize),
) -> EditRange {
    let source = client.source();
    let paragraphs = body_paragraphs(source);
    if (first, from) == (last, to) {
        return EditRange::caret(typing(source, paragraphs[first], from));
    }
    EditRange::new(
        position_on(source, paragraphs[first], from, Affinity::After),
        position_on(source, paragraphs[last], to, Affinity::Before),
    )
}

/// Runs `edit` on `client` as a step of its own history.
pub(super) fn edit(client: &mut Client, edit: Edit) -> Commit {
    SourceHost::apply(client, &[edit], None, HistoryMode::New).unwrap()
}

/// Types `text` at character `at` of paragraph `paragraph` of the body of `client`.
pub(super) fn type_at(client: &mut Client, paragraph: usize, at: usize, text: &str) {
    let range = range(client, (paragraph, at), (paragraph, at));
    edit(
        client,
        Edit::ReplaceText {
            range,
            text: text.to_owned(),
        },
    );
}

/// Types `text` one character after the other at character `at` of paragraph `paragraph`,
/// each character after the one before it, or before it when `backward`.
pub(super) fn type_each(
    client: &mut Client,
    paragraph: usize,
    at: usize,
    text: &str,
    backward: bool,
) {
    for (index, ch) in text.chars().enumerate() {
        let place = if backward { at } else { at + index };
        type_at(client, paragraph, place, &ch.to_string());
    }
}

/// Deletes from character `from` of paragraph `first` to character `to` of paragraph `last` of
/// the body of `client`.
pub(super) fn delete(client: &mut Client, first: (usize, usize), last: (usize, usize)) {
    let range = range(client, first, last);
    edit(
        client,
        Edit::ReplaceText {
            range,
            text: String::new(),
        },
    );
}

/// Sets `properties` on characters `from` to `to` of paragraph `paragraph` of the body of
/// `client`.
pub(super) fn format(
    client: &mut Client,
    paragraph: usize,
    (from, to): (usize, usize),
    properties: Vec<RunProperty>,
) {
    let range = range(client, (paragraph, from), (paragraph, to));
    edit(client, Edit::SetRunProperties { range, properties });
}

/// Splits paragraph `paragraph` of the body of `client` after its character `at`.
pub(super) fn enter(client: &mut Client, paragraph: usize, at: usize) {
    let at = range(client, (paragraph, at), (paragraph, at)).start;
    edit(client, Edit::SplitParagraph { at });
}

/// The copies of one document in a room, each with its own actor.
pub(super) struct Room {
    pub(super) clients: Vec<Client>,
}

impl Room {
    /// A room of the document `docx` with one copy for each of `actors`, each joined from the
    /// snapshot of the shared document.
    pub(super) fn new(docx: &[u8], actors: &[u64]) -> Self {
        let snapshot = CollabDoc::from_docx(docx)
            .unwrap()
            .export_snapshot()
            .unwrap();
        let clients = actors.iter().map(|&actor| join(&snapshot, actor)).collect();
        Self { clients }
    }

    /// The copy `index`.
    pub(super) fn client(&mut self, index: usize) -> &mut Client {
        &mut self.clients[index]
    }

    /// The updates that copy `index` made since the last call.
    pub(super) fn take(&mut self, index: usize) -> Vec<Vec<u8>> {
        self.clients[index]
            .take_update()
            .unwrap()
            .into_iter()
            .collect()
    }

    /// Gives the updates `updates` to copy `index`.
    pub(super) fn deliver(&mut self, index: usize, updates: &[Vec<u8>]) {
        for update in updates {
            self.clients[index].apply_update(update).unwrap();
        }
    }

    /// Gives each copy the updates that every other copy made since the last call.
    pub(super) fn sync(&mut self) {
        let updates: Vec<Vec<Vec<u8>>> = (0..self.clients.len())
            .map(|index| self.take(index))
            .collect();
        for (from, sent) in updates.iter().enumerate() {
            for to in 0..self.clients.len() {
                if to != from {
                    self.deliver(to, sent);
                }
            }
        }
    }

    /// Checks that every copy holds the same shared document and the same source, and that the
    /// DOCX file of the current version opens again as that source.
    pub(super) fn check(&self) {
        let first = &self.clients[0];
        let state = first.doc().loro().get_deep_value();
        let content = dump(first.source());
        for (index, client) in self.clients.iter().enumerate().skip(1) {
            assert_eq!(client.doc().loro().get_deep_value(), state, "copy {index}");
            assert_eq!(dump(client.source()), content, "copy {index}");
        }
        let docx = first.doc().export_docx().unwrap();
        let findings =
            f_office::package_check::check(&docx, Target::default(), &Limits::default()).unwrap();
        assert!(
            findings.is_empty(),
            "the exported file has findings: {findings:?}"
        );
        let exported = open_source(&docx).unwrap();
        assert_eq!(dump(&exported), content, "the exported file");
    }
}

/// The copy of actor `actor` of the shared document of the snapshot `snapshot`, joined with a
/// source of the document's first version.
pub(super) fn join(snapshot: &[u8], actor: u64) -> Client {
    let mut doc = CollabDoc::load(snapshot).unwrap();
    doc.set_actor(actor).unwrap();
    let source = open_source(&doc.base_docx().unwrap()).unwrap();
    let (client, _) = CollabHost::join(source, doc).unwrap();
    client
}

/// What the body of `source` holds, written out without its nodes, so that two sources of one
/// content give one text.
pub(super) fn dump(source: &SourceDocument) -> String {
    let mut out = String::new();
    dump_blocks(source, &source.body_blocks(), 0, &mut out);
    out
}

/// Writes the blocks `blocks` of `source` into `out`, indented by `depth`.
fn dump_blocks(source: &SourceDocument, blocks: &[Block], depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    for block in blocks {
        match *block {
            Block::Paragraph(node) => {
                let paragraph = paragraph_of(&source.paragraph_elements(node).unwrap());
                writeln!(out, "{indent}p {:?}", paragraph.properties).unwrap();
                for run in &paragraph.runs {
                    let text: String = run.chars.iter().collect();
                    writeln!(out, "{indent}  {text:?} {:?}", run.marks).unwrap();
                }
            }
            Block::Table(node) => {
                let table = source.table_elements(node).unwrap();
                let properties = sorted(&table.properties);
                writeln!(out, "{indent}table {properties:?} {:?}", table.columns).unwrap();
                for row in &table.rows {
                    let (properties, exceptions) =
                        (sorted(&row.properties), sorted(&row.exceptions));
                    let (before, after) = (row.before, row.after);
                    writeln!(
                        out,
                        "{indent} row {before} {after} {properties:?} {exceptions:?}"
                    )
                    .unwrap();
                    for cell in &row.cells {
                        let properties = sorted(&cell.properties);
                        let (start, span, merge) = (cell.start, cell.span, cell.merge);
                        writeln!(
                            out,
                            "{indent}  cell {start} {span} {merge:?} {properties:?}"
                        )
                        .unwrap();
                        let blocks = source.cell_blocks(cell.cell).unwrap();
                        dump_blocks(source, &blocks, depth + 2, out);
                    }
                }
            }
            _ => writeln!(out, "{indent}other").unwrap(),
        }
    }
}

/// The names and markup of `elements`, in the order of their names.
fn sorted(elements: &[PropertyElement]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = elements
        .iter()
        .map(|element| (element.name.clone(), element.xml.clone()))
        .collect();
    pairs.sort();
    pairs
}

#[test]
fn a_copy_that_joins_holds_the_first_version_and_its_file() {
    let docx = document(&["one", "two three"], Some((2, 2)));
    let room = Room::new(&docx, &[1, 2]);
    room.check();
    let original = open_source(&docx).unwrap();
    assert_eq!(dump(room.clients[0].source()), dump(&original));
}

#[test]
fn typed_text_reaches_the_other_copy_and_the_file() {
    let docx = document(&["one", "two three"], None);
    let mut room = Room::new(&docx, &[1, 2]);
    type_at(room.client(0), 1, 3, " and a half");
    room.sync();
    room.check();
    assert_eq!(
        texts(room.clients[1].source()),
        ["one", "two and a half three"]
    );
}

#[test]
fn a_copy_hands_over_each_of_its_operations_once() {
    let docx = document(&["one"], None);
    let mut room = Room::new(&docx, &[1, 2]);
    assert!(
        room.take(0).is_empty(),
        "a copy that just joined has nothing to hand over"
    );
    type_at(room.client(0), 0, 3, " a");
    assert!(room.client(0).doc().has_new_operations());
    let from_first = room.take(0);
    assert_eq!(
        (from_first.len(), room.client(0).doc().has_new_operations()),
        (1, false)
    );
    assert!(
        room.take(0).is_empty(),
        "a take hands each operation over once"
    );
    room.deliver(1, &from_first);
    room.check();
}

#[test]
fn a_copy_hands_back_none_of_the_operations_that_it_took() {
    let docx = document(&["one"], None);
    let mut room = Room::new(&docx, &[1, 2]);
    type_at(room.client(0), 0, 3, " a");
    let from_first = room.take(0);
    room.deliver(1, &from_first);
    assert!(!room.client(1).doc().has_new_operations());
    assert!(
        room.take(1).is_empty(),
        "a copy hands back nothing that it took"
    );
    type_at(room.client(1), 0, 0, "b ");
    let from_second = room.take(1);
    assert_eq!(from_second.len(), 1);
    room.deliver(0, &from_second);
    room.check();
}

#[test]
fn a_copy_joins_from_an_update_of_the_whole_document() {
    let docx = document(&["one", "two three"], Some((2, 2)));
    let mut room = Room::new(&docx, &[1, 2]);
    type_at(room.client(0), 1, 3, " four");
    room.sync();
    let whole = room.clients[0]
        .doc()
        .export_updates_since(&CollabDoc::empty_state_vector())
        .unwrap();
    room.clients.push(join(&whole, 3));
    room.check();
    type_at(room.client(2), 0, 0, "zero ");
    room.sync();
    room.check();
}

#[test]
fn a_copy_refuses_its_own_edits_while_they_are_to_be_tracked() {
    let docx = document(&["one"], None);
    let mut room = Room::new(&docx, &[1, 2]);
    let suggesting = room.client(0);
    SourceHost::set_own_tracking(suggesting, true);
    let edit = Edit::ReplaceText {
        range: range(suggesting, (0, 3), (0, 3)),
        text: " a".to_owned(),
    };
    let refused = SourceHost::apply(suggesting, &[edit], None, HistoryMode::New);
    assert!(matches!(refused, Err(CollabError::TrackedChanges)));
    type_at(room.client(1), 0, 0, "zero ");
    room.sync();
    room.check();
    let source = room.clients[0].source();
    assert_eq!(
        (
            texts(source),
            source.own_tracking(),
            source.tracked_changes().len()
        ),
        (vec!["zero one".to_owned()], false, 0),
        "the other copy's edit comes in untracked"
    );
    SourceHost::set_own_tracking(room.client(0), false);
    type_at(room.client(0), 0, 8, " a");
    room.sync();
    room.check();
}

#[test]
fn an_update_waits_for_the_composition_of_an_input_method() {
    let docx = document(&["one two"], None);
    let mut room = Room::new(&docx, &[1, 2]);
    type_at(room.client(1), 0, 0, "zero ");
    let from_second = room.take(1);
    let composing = room.client(0);
    let at = range(composing, (0, 7), (0, 7));
    let edit = Edit::ReplaceText {
        range: at,
        text: "\u{3042}".to_owned(),
    };
    SourceHost::compose(composing, std::slice::from_ref(&edit)).unwrap();
    let applied: Vec<_> = from_second
        .iter()
        .map(|update| composing.apply_update(update).unwrap())
        .collect();
    assert!(applied.iter().all(Option::is_none), "the update waits");
    assert_eq!(
        (composing.holds_updates(), texts(composing.source())),
        (true, vec!["one two\u{3042}".to_owned()]),
        "the composition stays shown"
    );
    assert!(
        composing.release_held().unwrap().is_none(),
        "nothing is taken while it is shown"
    );
    SourceHost::apply(composing, &[edit], None, HistoryMode::New).unwrap();
    assert_eq!(
        (
            composing.release_held().unwrap().is_some(),
            composing.holds_updates()
        ),
        (true, false)
    );
    room.sync();
    room.check();
    assert_eq!(texts(room.clients[1].source()), ["zero one two\u{3042}"]);
}

/// A source host that refuses its next transaction when told to, as an engine does that cannot
/// lay out a version.
#[derive(Debug)]
struct Refusing {
    source: SourceDocument,
    refuse: bool,
}

impl SourceHost for Refusing {
    type Failure = Refusal;

    fn source(&self) -> &SourceDocument {
        &self.source
    }

    fn apply(
        &mut self,
        edits: &[Edit],
        selection: Option<EditRange>,
        mode: HistoryMode,
    ) -> Result<Commit, Refusal> {
        if std::mem::take(&mut self.refuse) {
            return Err(Refusal::NotEditable);
        }
        SourceHost::apply(&mut self.source, edits, selection, mode)
    }

    fn undo(&mut self) -> Result<Option<Commit>, Refusal> {
        SourceHost::undo(&mut self.source)
    }

    fn redo(&mut self) -> Result<Option<Commit>, Refusal> {
        SourceHost::redo(&mut self.source)
    }

    fn compose(&mut self, edits: &[Edit]) -> Result<Commit, Refusal> {
        SourceHost::compose(&mut self.source, edits)
    }

    fn end_composition(&mut self) -> Result<Option<Commit>, Refusal> {
        SourceHost::end_composition(&mut self.source)
    }

    fn set_revision_author(&mut self, author: Option<String>) {
        SourceHost::set_revision_author(&mut self.source, author);
    }

    fn set_own_tracking(&mut self, on: bool) {
        SourceHost::set_own_tracking(&mut self.source, on);
    }
}

/// The copy of actor `actor` of the shared document of the snapshot `snapshot`, as [`join`]
/// makes it, whose source host refuses a transaction when told to.
fn join_refusing(snapshot: &[u8], actor: u64) -> CollabHost<Refusing> {
    let mut doc = CollabDoc::load(snapshot).unwrap();
    doc.set_actor(actor).unwrap();
    let source = open_source(&doc.base_docx().unwrap()).unwrap();
    let host = Refusing {
        source,
        refuse: false,
    };
    let (client, _) = CollabHost::join(host, doc).unwrap();
    client
}

/// Types `text` after the `chars` first characters of the first paragraph of `client`.
fn type_in_refusing(
    client: &mut CollabHost<Refusing>,
    chars: usize,
    text: &str,
) -> Result<Commit, CollabError> {
    let paragraph = body_paragraphs(client.source())[0];
    let range = EditRange::caret(typing(client.source(), paragraph, chars));
    let edit = Edit::ReplaceText {
        range,
        text: text.to_owned(),
    };
    SourceHost::apply(client, &[edit], None, HistoryMode::New)
}

#[test]
fn an_edit_that_the_source_refuses_changes_nothing_and_the_copy_goes_on() {
    let docx = document(&["one"], None);
    let snapshot = CollabDoc::from_docx(&docx)
        .unwrap()
        .export_snapshot()
        .unwrap();
    let mut copy = join_refusing(&snapshot, 2);
    copy.host_mut().refuse = true;
    assert!(type_in_refusing(&mut copy, 3, " a").is_err());
    assert_eq!(copy.failure(), None);
    assert_eq!(copy.take_update(), Ok(None));
    type_in_refusing(&mut copy, 3, " a").unwrap();
    assert!(copy.take_update().unwrap().is_some());
}

#[test]
fn an_update_that_the_source_cannot_take_makes_the_copy_join_again() {
    let docx = document(&["one"], None);
    let mut room = Room::new(&docx, &[1]);
    let snapshot = CollabDoc::from_docx(&docx)
        .unwrap()
        .export_snapshot()
        .unwrap();
    let mut copy = join_refusing(&snapshot, 2);
    type_in_refusing(&mut copy, 3, " a").unwrap();
    assert!(copy.take_update().unwrap().is_some());

    // The shared document takes an update of the other copy, and the source refuses the
    // transaction that would make it hold it: the source stays behind.
    type_at(room.client(0), 0, 0, "zero ");
    let updates = room.take(0);
    copy.host_mut().refuse = true;
    let refused = copy.apply_update(&updates[0]).unwrap_err();
    assert_eq!(copy.failure(), Some(&refused));
    assert_eq!(texts(copy.source()), ["one a"]);

    // The copy hands nothing over, takes nothing more and names no shared position, so that
    // it joins the room again.
    assert_eq!(copy.take_update(), Err(refused.clone()));
    assert_eq!(copy.apply_update(&updates[0]), Err(refused.clone()));
    let paragraph = body_paragraphs(copy.source())[0];
    let at = typing(copy.source(), paragraph, 0);
    assert_eq!(copy.encode_position(at), Err(refused));
}

#[test]
fn an_undo_that_the_source_cannot_follow_makes_the_copy_join_again() {
    let docx = document(&["one"], None);
    let snapshot = CollabDoc::from_docx(&docx)
        .unwrap()
        .export_snapshot()
        .unwrap();
    let mut copy = join_refusing(&snapshot, 1);
    type_in_refusing(&mut copy, 3, " a").unwrap();
    assert!(copy.take_update().unwrap().is_some());

    // The undo changes the shared document first, and the source refuses to follow it: the
    // source keeps the edit that the shared document undid, and the undo reaches no other copy.
    copy.host_mut().refuse = true;
    let refused = SourceHost::undo(&mut copy).unwrap_err();
    assert_eq!(copy.failure(), Some(&refused));
    assert_eq!(texts(copy.source()), ["one a"]);
    assert_eq!(copy.take_update(), Err(refused));
}

#[test]
fn agent_batch_calls_refuse_once_the_source_no_longer_follows() {
    let docx = document(&["one"], None);
    let mut room = Room::new(&docx, &[1]);
    let snapshot = CollabDoc::from_docx(&docx)
        .unwrap()
        .export_snapshot()
        .unwrap();
    let mut copy = join_refusing(&snapshot, 2);
    let version = copy.doc().export_version();
    let edited = copy.doc().export_docx().unwrap();
    let (batch, _) = copy.merge_agent_docx(&version, &edited).unwrap();
    let _ = copy.take_update().unwrap();

    // Diverge the copy so its source stays behind the shared document.
    type_at(room.client(0), 0, 0, "zero ");
    let updates = room.take(0);
    copy.host_mut().refuse = true;
    let refused = copy.apply_update(&updates[0]).unwrap_err();
    assert_eq!(copy.failure(), Some(&refused));

    let doc_version_before = copy.doc().export_version();
    assert_eq!(
        copy.merge_agent_docx(&version, &edited).unwrap_err(),
        refused
    );
    assert_eq!(copy.undo_agent_batch(&batch.id).unwrap_err(), refused);
    assert_eq!(copy.doc().export_version(), doc_version_before);
}
