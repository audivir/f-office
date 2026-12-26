//! Random sessions of several copies: people who type, delete, format, split and join
//! paragraphs, change tables and undo and redo, an agent whose edits of a file the room's copy
//! merges, and updates that arrive late, twice, out of order or never, and copies that go
//! offline and join again by their state vectors. At each checkpoint every copy holds the same
//! document, and its file opens again as that document.

use std::collections::VecDeque;

use f_office::LinkTarget;
use f_office::transaction::{
    Affinity, Block, Edit, EditPosition, EditRange, HistoryMode, NodeKey, ParagraphProperty,
    RunProperty, SourceDocument,
};
use f_office::{Alignment, Limits};
use f_office_docs::editor::SourceHost;

use super::{Room, document, tables};
use crate::doc::open_source;
use crate::{BatchId, CollabError};

/// The copies of a session: the room's copy, which merges the agent's edits, a browser and a
/// desktop.
const COPIES: usize = 3;
/// The sessions, each from its own seed.
const SESSIONS: u64 = 24;
/// The steps of a session.
const STEPS: usize = 90;
/// The steps between two checkpoints.
const CHECKPOINT: usize = 30;

/// A generator of random numbers from a seed (`SplitMix64`).
struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `count`, which is not zero.
    fn below(&mut self, count: usize) -> usize {
        usize::try_from(self.next() % count as u64).unwrap()
    }

    /// Whether an event of `percent` in a hundred happens.
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// The byte of the character `chars` of the text `text`.
fn byte(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(at, _)| at)
}

/// A random place in a random paragraph of `source`, of the body or of a cell.
fn place(seeded: &mut Seeded, source: &SourceDocument) -> (NodeKey, String, usize) {
    let paragraphs = source.paragraphs();
    let paragraph = paragraphs[seeded.below(paragraphs.len())];
    let text = source.text(paragraph).unwrap().text().to_owned();
    let at = seeded.below(text.chars().count() + 1);
    (paragraph, text, at)
}

/// A random range within one paragraph of `source`.
fn span(seeded: &mut Seeded, source: &SourceDocument) -> EditRange {
    let (paragraph, text, from) = place(seeded, source);
    let count = text.chars().count();
    let to = (from + 1 + seeded.below(12)).min(count);
    EditRange::new(
        EditPosition::new(paragraph, byte(&text, from), Affinity::After),
        EditPosition::new(paragraph, byte(&text, to), Affinity::Before),
    )
}

/// Two paragraphs of the body of `source`, one right after the other, if it has any.
fn neighbors(seeded: &mut Seeded, source: &SourceDocument) -> Option<(NodeKey, NodeKey)> {
    let blocks = source.body_blocks();
    let pairs: Vec<(NodeKey, NodeKey)> = blocks
        .windows(2)
        .filter_map(|pair| match pair {
            [Block::Paragraph(first), Block::Paragraph(second)] => Some((*first, *second)),
            _ => None,
        })
        .collect();
    (!pairs.is_empty()).then(|| pairs[seeded.below(pairs.len())])
}

/// A random cell of the first table of `source`, if it has one.
fn table_cell(seeded: &mut Seeded, source: &SourceDocument) -> Option<(NodeKey, usize)> {
    let table = *tables(source).first()?;
    let rows = source.table_elements(table).ok()?.rows;
    let row = &rows[seeded.below(rows.len())];
    let cell = row.cells.get(seeded.below(row.cells.len().max(1)))?;
    Some((cell.cell, rows.len()))
}

/// Text of one to four characters.
fn words(seeded: &mut Seeded) -> String {
    const LETTERS: [char; 8] = ['a', 'b', 'x', 'y', ' ', 'é', 'Q', '9'];
    (0..=seeded.below(4))
        .map(|_| LETTERS[seeded.below(LETTERS.len())])
        .collect()
}

/// A random run property.
fn run_property(seeded: &mut Seeded) -> RunProperty {
    match seeded.below(5) {
        0 => RunProperty::Bold(Some(seeded.chance(70))),
        1 => RunProperty::Italic(Some(true)),
        2 => RunProperty::Color(Some("FF0000".to_owned())),
        3 => RunProperty::Color(Some("0000FF".to_owned())),
        _ => RunProperty::Color(None),
    }
}

/// A random edit of `source`, if one fits it.
fn random_edit(seeded: &mut Seeded, source: &SourceDocument) -> Option<Edit> {
    Some(match seeded.below(20) {
        0..=6 => {
            let (paragraph, text, at) = place(seeded, source);
            Edit::ReplaceText {
                range: EditRange::caret(EditPosition::typing(paragraph, byte(&text, at))),
                text: words(seeded),
            }
        }
        7..=9 => Edit::ReplaceText {
            range: span(seeded, source),
            text: if seeded.chance(30) {
                words(seeded)
            } else {
                String::new()
            },
        },
        10 => {
            let (first, second) = neighbors(seeded, source)?;
            let one = source.text(first).ok()?.text().to_owned();
            let two = source.text(second).ok()?.text().to_owned();
            let from = seeded.below(one.chars().count() + 1);
            let to = seeded.below(two.chars().count() + 1);
            Edit::ReplaceText {
                range: EditRange::new(
                    EditPosition::new(first, byte(&one, from), Affinity::After),
                    EditPosition::new(second, byte(&two, to), Affinity::Before),
                ),
                text: String::new(),
            }
        }
        11..=12 => Edit::SetRunProperties {
            range: span(seeded, source),
            properties: vec![run_property(seeded)],
        },
        13 => {
            let (paragraph, text, at) = place(seeded, source);
            Edit::SplitParagraph {
                at: EditPosition::typing(paragraph, byte(&text, at)),
            }
        }
        14 => {
            let (first, second) = neighbors(seeded, source)?;
            Edit::MergeParagraphs { first, second }
        }
        15 => {
            let (paragraph, _, _) = place(seeded, source);
            let at = EditPosition::new(paragraph, 0, Affinity::After);
            let property = if seeded.chance(50) {
                let alignment = [Alignment::Center, Alignment::End, Alignment::Both];
                ParagraphProperty::Alignment(Some(alignment[seeded.below(alignment.len())]))
            } else {
                ParagraphProperty::SpaceAfter(Some(u32::try_from(seeded.below(4)).unwrap() * 120))
            };
            Edit::SetParagraphProperties {
                range: EditRange::caret(at),
                properties: vec![property],
            }
        }
        16 => {
            let (cell, _) = table_cell(seeded, source)?;
            Edit::InsertRows {
                cell,
                below: seeded.chance(50),
                count: 1,
            }
        }
        17 => {
            let (cell, rows) = table_cell(seeded, source)?;
            if rows < 2 {
                return None;
            }
            Edit::DeleteRows {
                first: cell,
                last: cell,
            }
        }
        18 => {
            let (cell, _) = table_cell(seeded, source)?;
            Edit::InsertColumns {
                cell,
                right: seeded.chance(50),
                count: 1,
            }
        }
        _ => Edit::SetHyperlink {
            range: span(seeded, source),
            target: LinkTarget::External("https://example.com/".to_owned()),
            style: None,
            tooltip: None,
        },
    })
}

/// An update on its way from one copy to another.
struct Frame {
    to: usize,
    update: Vec<u8>,
}

/// An agent's edit of a file of the room's copy, which the room merges some steps later.
struct AgentJob {
    version: Vec<u8>,
    file: Vec<u8>,
}

/// One random session.
struct Session {
    seeded: Seeded,
    room: Room,
    frames: VecDeque<Frame>,
    offline: [bool; COPIES],
    agent: Option<AgentJob>,
    batches: Vec<BatchId>,
}

impl Session {
    fn new(seed: u64) -> Self {
        let docx = document(
            &["first paragraph", "", "third one", "the last"],
            Some((2, 2)),
        );
        Self {
            seeded: Seeded(seed),
            room: Room::new(&docx, &[0x11, 0x22, 0x33]),
            frames: VecDeque::new(),
            offline: [false; COPIES],
            agent: None,
            batches: Vec::new(),
        }
    }

    /// Puts the new updates of copy `from` on their way to the other copies.
    fn send(&mut self, from: usize) {
        for update in self.room.take(from) {
            for to in (0..COPIES).filter(|&to| to != from) {
                self.frames.push_back(Frame {
                    to,
                    update: update.clone(),
                });
            }
        }
    }

    /// One random step.
    fn step(&mut self) {
        let copy = self.seeded.below(COPIES);
        match self.seeded.below(20) {
            0..=8 => self.edit(copy),
            9..=13 => self.deliver(),
            14 => {
                let _ = SourceHost::undo(self.room.client(copy)).unwrap();
            }
            15 => {
                let _ = SourceHost::redo(self.room.client(copy)).unwrap();
            }
            16 => self.agent(),
            17 => {
                if let Some(batch) = self.batches.last().cloned()
                    && self.room.clients[copy].doc().holds_batch(&batch)
                {
                    self.room.client(copy).undo_agent_batch(&batch).unwrap();
                }
            }
            18 => self.offline[copy] = !self.offline[copy],
            _ => self.check_file(copy),
        }
        self.send(copy);
        self.send(0);
    }

    /// A random edit of copy `copy`.
    fn edit(&mut self, copy: usize) {
        let client = self.room.client(copy);
        let Some(edit) = random_edit(&mut self.seeded, client.source()) else {
            return;
        };
        match SourceHost::apply(client, &[edit], None, HistoryMode::New) {
            Ok(_) | Err(CollabError::Engine(_)) => {}
            Err(error) => panic!("the edit failed: {error:?}"),
        }
    }

    /// Gives one update on its way to its copy: the first, or another out of order; once, or
    /// twice; or drops it.
    fn deliver(&mut self) {
        let waiting: Vec<usize> = (0..self.frames.len())
            .filter(|&index| !self.offline[self.frames[index].to])
            .collect();
        if waiting.is_empty() {
            return;
        }
        let index = if self.seeded.chance(70) {
            waiting[0]
        } else {
            waiting[self.seeded.below(waiting.len())]
        };
        let Some(frame) = self.frames.remove(index) else {
            return;
        };
        if self.seeded.chance(5) {
            return;
        }
        self.room
            .client(frame.to)
            .apply_update(&frame.update)
            .unwrap();
        if self.seeded.chance(10) {
            self.frames.push_back(frame);
        }
    }

    /// Starts an agent's edit of the room's copy's file, or merges the one that waits.
    fn agent(&mut self) {
        if let Some(job) = self.agent.take() {
            let (batch, _) = self
                .room
                .client(0)
                .merge_agent_docx(&job.version, &job.file)
                .unwrap();
            self.batches.push(batch.id);
            return;
        }
        let doc = self.room.clients[0].doc();
        let version = doc.export_version();
        let file = doc.export_docx().unwrap();
        let mut source = open_source(&file).unwrap();
        for _ in 0..=self.seeded.below(4) {
            if let Some(edit) = random_edit(&mut self.seeded, &source) {
                let _ = source.apply(&[edit], None, HistoryMode::New);
            }
        }
        let file = source.write_package(&file, &Limits::default()).unwrap();
        self.agent = Some(AgentJob { version, file });
    }

    /// Checks that the file of copy `copy` opens again as the document that the copy shows.
    fn check_file(&self, copy: usize) {
        let client = &self.room.clients[copy];
        let file = open_source(&client.doc().export_docx().unwrap()).unwrap();
        assert_eq!(
            super::dump(&file),
            super::dump(client.source()),
            "copy {copy}"
        );
    }

    /// Brings every copy online and gives each the operations that it lacks by its state
    /// vector, as copies that join a room again do, and checks that all hold one document.
    fn checkpoint(&mut self) {
        self.offline = [false; COPIES];
        for to in 0..COPIES {
            for from in (0..COPIES).filter(|&from| from != to) {
                let known = self.room.clients[to].doc().export_state_vector();
                let missing = self.room.clients[from]
                    .doc()
                    .export_updates_since(&known)
                    .unwrap();
                self.room.client(to).apply_update(&missing).unwrap();
            }
        }
        for copy in 0..COPIES {
            self.room.take(copy);
        }
        self.room.check();
    }
}

/// Writes the file `docx` of the checkpoint after step `step` of the session of seed `seed`
/// into the folder that the variable `F_OFFICE_COLLAB_CHECKPOINTS` names, if it names one, so
/// that Word can open the files of every checkpoint.
fn keep_checkpoint(seed: u64, step: usize, docx: &[u8]) {
    if let Some(folder) = std::env::var_os("F_OFFICE_COLLAB_CHECKPOINTS") {
        let path = std::path::Path::new(&folder).join(format!("room-{seed:02}-{step:03}.docx"));
        std::fs::write(path, docx).unwrap();
    }
}

#[test]
fn random_sessions_end_with_one_document_on_every_copy() {
    for seed in 0..SESSIONS {
        let run = std::panic::catch_unwind(|| {
            let mut session = Session::new(0xC011_AB00 + seed);
            for step in 1..=STEPS {
                session.step();
                if step % CHECKPOINT == 0 {
                    session.checkpoint();
                    keep_checkpoint(
                        seed,
                        step,
                        &session.room.clients[0].doc().export_docx().unwrap(),
                    );
                }
            }
        });
        assert!(run.is_ok(), "the random session of seed {seed} failed");
    }
}
