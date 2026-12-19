//! The stories of a redline's two packages, paired and compared (**Story pairing**).
//!
//! The body of the original's main part compares with the revised document's body, and the
//! header or footer of each section and slot (`default`, `first`, `even`) with the revised
//! document's header or footer of the same section and slot, never by the IDs of their
//! relationships. A header that only the revised document has comes into the original as a new
//! part with its content inserted and a reference from its section; one that only the original
//! has keeps its part with its content deleted. The notes whose references align compare as
//! stories, a new note's reference brings the note with its content inserted, and a note whose
//! reference goes has its content deleted. Each section whose properties change takes the
//! revised document's with a record of its own (`w:sectPrChange`).
//!
//! Every change of every story takes an ID above every `w:id` of both packages' stories, and
//! the content copied from the revised document names relationships, bookmarks, pictures and
//! notes of the original under new IDs where it needs them ([`Carry`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use f_office_opc::Relationship;
use f_office_xml::{Document as XmlDoc, NodeId, XmlPart};

use super::carry::Carry;
use super::compare::{Compare, Note, Shared, Side, needed};
use super::import::{Import, Packages, RELATIONSHIP_ATTRIBUTES};
use super::marked::{Mark, Marker, declaration, tags};
use super::markup::{Names, slice};
use super::stage::Stage;
use super::story::{Block, Source, canonical};
use super::write::{Edits, Marks, Renumber};
use super::{W_NS, controls, editable, package_error, part_error};
use crate::edit::{EditError, EditLimits, TrackChanges};

/// The slots of a section's headers and footers.
const SLOTS: [&str; 3] = ["default", "first", "even"];

/// The references of a section's headers and footers, with the ends of the types of their
/// relationships.
const REFERENCES: [(&str, &str); 2] = [
    ("headerReference", "/header"),
    ("footerReference", "/footer"),
];

/// The ends of the types of the relationships of a main part to its other stories.
pub(super) const STORIES: [&str; 5] =
    ["/header", "/footer", "/footnotes", "/endnotes", "/comments"];

/// The parts of notes: the end of the type of their relationship, and their notes.
const NOTES: [(&str, &str); 2] = [("/footnotes", "footnote"), ("/endnotes", "endnote")];

/// The children of a section's properties that its change does not record.
const SECTION_SKIP: [&str; 3] = ["headerReference", "footerReference", "sectPrChange"];

/// What the comparison of a redline's packages gives.
pub(super) enum Outcome {
    /// The original with the redline's changes.
    Edited(Vec<u8>),
    /// The original without its content controls that pair with none of the revised
    /// document's, to compare again.
    WithoutControls(Vec<u8>),
    /// No change.
    Unchanged,
}

/// One package of a redline, with its story parts read.
struct Docx<'a> {
    package: &'a f_office_opc::Package,
    main: &'a str,
    /// The story parts: the main part first, then the others of [`STORIES`], by name.
    parts: BTreeMap<String, XmlPart>,
    /// The relationships of each part, by its name.
    relationships: HashMap<String, Vec<Relationship>>,
}

impl<'a> Docx<'a> {
    /// The package `package` with its main part `main` and its other stories read within
    /// `limits`.
    fn read(
        package: &'a f_office_opc::Package,
        main: &'a str,
        limits: &EditLimits,
    ) -> Result<Self, EditError> {
        let mut docx = Self {
            package,
            main,
            parts: BTreeMap::new(),
            relationships: HashMap::new(),
        };
        let rels = docx.load_relationships(main)?;
        let mut names = vec![main.to_owned()];
        names.extend(
            (rels.iter())
                .filter(|rel| {
                    !rel.external && STORIES.iter().any(|end| rel.rel_type.ends_with(end))
                })
                .map(|rel| rel.target.clone()),
        );
        for name in names {
            let bytes = package.read_part(&name).map_err(package_error)?;
            if let Some(part) = editable(bytes.as_deref(), &limits.package.xml)? {
                docx.load_relationships(&name)?;
                docx.parts.insert(name, part);
            }
        }
        Ok(docx)
    }

    fn load_relationships(&mut self, part: &str) -> Result<Vec<Relationship>, EditError> {
        let rels = (self.package.relationships(part))
            .map_err(package_error)?
            .relationships
            .clone();
        self.relationships.insert(part.to_owned(), rels.clone());
        Ok(rels)
    }

    fn rels(&self, part: &str) -> &[Relationship] {
        self.relationships
            .get(part)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// The target of the main part's first relationship whose type ends with `end`, when it is
    /// a story part that reads.
    fn related(&self, end: &str) -> Option<&str> {
        (self.rels(self.main).iter())
            .find(|rel| !rel.external && rel.rel_type.ends_with(end))
            .map(|rel| rel.target.as_str())
            .filter(|name| self.parts.contains_key(*name))
    }

    /// The highest numeric `w:id` of the stories.
    fn highest_id(&self) -> Option<u64> {
        let mut highest = None;
        for part in self.parts.values() {
            let doc = part.original();
            let mut stack: Vec<NodeId> = doc.root().into_iter().collect();
            while let Some(node) = stack.pop() {
                if let Some(id) = doc
                    .attribute(node, Some(W_NS), "id")
                    .and_then(|id| id.parse::<u64>().ok())
                {
                    highest = highest.max(Some(id));
                }
                stack.extend(doc.child_elements(node));
            }
        }
        highest
    }

    /// The key that each relationship of the part `part` compares by: the URI of an external
    /// target, else the bytes of the target part.
    fn targets(&self, part: &str) -> HashMap<String, String> {
        (self.rels(part).iter())
            .map(|rel| {
                let key = if rel.external {
                    format!("uri:{}", rel.target)
                } else {
                    let bytes = self.package.part(&rel.target).unwrap_or_default();
                    format!("part:{}:{:016x}", bytes.len(), fingerprint(bytes))
                };
                (rel.id.clone(), key)
            })
            .collect()
    }
}

/// A fingerprint of `bytes` that stays the same from run to run (FNV-1a).
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The sections of a body: the properties of each, in order, and the part of each header and
/// footer of its own, by kind and slot.
struct Section {
    node: NodeId,
    own: BTreeMap<(usize, usize), String>,
}

/// The sections of the body `body` of `doc`, whose relationships are `rels`.
fn sections(doc: &XmlDoc, body: NodeId, rels: &[Relationship]) -> Vec<Section> {
    let mut nodes = Vec::new();
    for child in doc.child_elements(body) {
        let inner = (doc.child(child, W_NS, "pPr")).and_then(|ppr| doc.child(ppr, W_NS, "sectPr"));
        if doc.is(child, W_NS, "p")
            && let Some(sect) = inner
        {
            nodes.push(sect);
        } else if doc.is(child, W_NS, "sectPr") {
            nodes.push(child);
        }
    }
    nodes
        .into_iter()
        .map(|node| Section {
            node,
            own: own_references(doc, node, rels),
        })
        .collect()
}

/// The parts of the headers and footers of the section `sect`, by kind and slot.
fn own_references(
    doc: &XmlDoc,
    sect: NodeId,
    rels: &[Relationship],
) -> BTreeMap<(usize, usize), String> {
    let mut own = BTreeMap::new();
    for child in doc.child_elements(sect) {
        let Some(kind) = REFERENCES
            .iter()
            .position(|(local, _)| doc.is(child, W_NS, local))
        else {
            continue;
        };
        let slot = doc
            .attribute(child, Some(W_NS), "type")
            .unwrap_or("default");
        let id = (RELATIONSHIP_ATTRIBUTES.iter())
            .find_map(|namespace| doc.attribute(child, Some(namespace), "id"));
        let target = id.and_then(|id| rels.iter().find(|rel| rel.id == id && !rel.external));
        if let (Some(slot), Some(target)) = (SLOTS.iter().position(|name| *name == slot), target) {
            own.insert((kind, slot), target.target.clone());
        }
    }
    own
}

/// The body of the main part `part`.
fn body(part: &XmlPart) -> Option<NodeId> {
    let doc = part.original();
    doc.child(doc.root().ok()?, W_NS, "body")
}

/// The note `local` of the notes part `part` whose `w:id` is `id`.
fn note_node(part: &XmlPart, local: &str, id: &str) -> Option<NodeId> {
    let doc = part.original();
    let root = doc.root().ok()?;
    doc.child_elements(root).find(|&note| {
        doc.is(note, W_NS, local) && doc.attribute(note, Some(W_NS), "id") == Some(id)
    })
}

/// The comparison of the stories of a redline's packages.
pub(super) fn compare(
    packages: &Packages<'_>,
    track: &TrackChanges,
    limits: &EditLimits,
) -> Result<Outcome, EditError> {
    let original = Docx::read(packages.original, packages.original_main, limits)?;
    let revised = Docx::read(packages.revised, packages.revised_main, limits)?;
    let above = original.highest_id().max(revised.highest_id());
    let mut carry = Carry::new(Import::new(packages)?);
    for part in original.parts.values() {
        carry.holds(part.original());
    }
    for (end, _) in NOTES {
        if original.related(end).is_none()
            && let Some(part) = revised
                .related(end)
                .and_then(|name| revised.parts.get(name))
        {
            carry.notes_of(part.original());
        }
    }
    let mut run = Run {
        original: &original,
        revised: &revised,
        shared: Shared {
            marks: Marks::new(&track.author, track.date.as_deref(), above),
            carry,
            next_move: 1,
            fault: None,
            limits: &limits.package.xml,
        },
        edits: BTreeMap::new(),
        dropped: BTreeMap::new(),
        notes: Vec::new(),
        compared: HashSet::new(),
        created: HashMap::new(),
        new_parts: Vec::new(),
    };
    run.stories()?;
    if let Some(error) = run.shared.fault.take() {
        return Err(error);
    }
    run.finish(packages)
}

/// What the comparison of the stories of a redline's packages holds as it runs.
struct Run<'d, 'a, 't> {
    original: &'d Docx<'a>,
    revised: &'d Docx<'a>,
    shared: Shared<'a, 't>,
    /// The edits of each of the original's parts, by its name.
    edits: BTreeMap<String, Edits>,
    /// The original's content controls that pair with none of the revised document's, by the
    /// name of their part.
    dropped: BTreeMap<String, Vec<NodeId>>,
    /// The notes whose references the comparisons found.
    notes: Vec<Note>,
    /// The headers and footers of the original that a comparison handled.
    compared: HashSet<String>,
    /// The new part and the ID of its relationship of each header and footer of the revised
    /// document that came into the original.
    created: HashMap<String, (String, String)>,
    /// The new story parts of the original, in the order they came.
    new_parts: Vec<String>,
}

/// What one comparison found: the edits of its part, the notes of its note references and the
/// content controls that go.
struct Found {
    edits: Edits,
    notes: Vec<Note>,
    dropped: Vec<NodeId>,
}

impl Found {
    fn of(compare: Compare<'_, '_, '_>) -> Self {
        let Compare {
            mut edits,
            notes,
            dropped,
            subs,
            ..
        } = compare;
        for (node, markup) in subs {
            edits.replace(node, markup);
        }
        Self {
            edits,
            notes,
            dropped,
        }
    }
}

/// A story of a comparison: the part of each package and the container of each, the original's
/// first.
struct Story<'s> {
    parts: (&'s str, &'s str),
    roots: (NodeId, NodeId),
}

impl<'d, 'a, 't> Run<'d, 'a, 't> {
    /// Compares every story of the two packages and plans their edits.
    fn stories(&mut self) -> Result<(), EditError> {
        let (main, revised_main) = (self.original.main, self.revised.main);
        let (Some(old), Some(new)) = (
            self.original.parts.get(main),
            self.revised.parts.get(revised_main),
        ) else {
            return Err(super::import::unplaced());
        };
        let (Some(old_body), Some(new_body)) = (body(old), body(new)) else {
            return Ok(());
        };
        let old_sections = sections(old.original(), old_body, self.original.rels(main));
        let new_sections = sections(new.original(), new_body, self.revised.rels(revised_main));
        let mut subs = HashMap::new();
        for (one, two) in old_sections.iter().zip(&new_sections) {
            let added = self.headers(one, two)?;
            if let Some(markup) = self.section((old, new), (one.node, two.node), &added) {
                subs.insert(one.node, markup);
            }
        }
        let story = Story {
            parts: (main, revised_main),
            roots: (old_body, new_body),
        };
        self.story(&story, true, subs);
        self.compare_notes()
    }

    /// Compares the story `story`, with the markup `subs` in place of nodes of the original;
    /// paragraphs move when `moves`.
    fn story(&mut self, story: &Story<'_>, moves: bool, subs: HashMap<NodeId, String>) {
        let (original, revised) = (self.original, self.revised);
        let (Some(old), Some(new)) = (
            original.parts.get(story.parts.0),
            revised.parts.get(story.parts.1),
        ) else {
            return;
        };
        let old_targets = original.targets(story.parts.0);
        let new_targets = revised.targets(story.parts.1);
        let old_find = |id: &str| old_targets.get(id).cloned();
        let new_find = |id: &str| new_targets.get(id).cloned();
        let (old_root, new_root) = story.roots;
        let mut compare = Compare {
            old: Side {
                part: old,
                source: Source {
                    doc: old.original(),
                    targets: &old_find,
                },
            },
            new: Side {
                part: new,
                source: Source {
                    doc: new.original(),
                    targets: &new_find,
                },
            },
            part: story.parts.0,
            relationships: revised.rels(story.parts.1),
            names: Names::of(old.original(), old_root),
            scope: old.original().namespaces_in_scope(old_root),
            shared: &mut self.shared,
            edits: Edits::default(),
            notes: Vec::new(),
            dropped: Vec::new(),
            subs,
        };
        let old_blocks = compare.old.source.blocks(old_root);
        let new_blocks = compare.new.source.blocks(new_root);
        compare.blocks(&old_blocks, &new_blocks, old_root, moves);
        let found = Found::of(compare);
        self.keep(story.parts.0, found);
    }

    /// Keeps what a comparison found for the original's part `part`.
    fn keep(&mut self, part: &str, found: Found) {
        self.notes.extend(found.notes);
        if !found.dropped.is_empty() {
            self.dropped
                .entry(part.to_owned())
                .or_default()
                .extend(found.dropped);
        }
        self.edits
            .entry(part.to_owned())
            .or_default()
            .merge(found.edits);
    }

    /// Deletes the content of the story `root` of the original's part `part`.
    fn deleted_story(&mut self, part: &str, root: NodeId) {
        let original = self.original;
        let Some(old) = original.parts.get(part) else {
            return;
        };
        let targets = original.targets(part);
        let find = |id: &str| targets.get(id).cloned();
        let mut compare = Compare {
            old: Side {
                part: old,
                source: Source {
                    doc: old.original(),
                    targets: &find,
                },
            },
            new: Side {
                part: old,
                source: Source {
                    doc: old.original(),
                    targets: &find,
                },
            },
            part,
            relationships: &[],
            names: Names::of(old.original(), root),
            scope: old.original().namespaces_in_scope(root),
            shared: &mut self.shared,
            edits: Edits::default(),
            notes: Vec::new(),
            dropped: Vec::new(),
            subs: HashMap::new(),
        };
        let blocks = compare.old.source.blocks(root);
        compare.blocks(&blocks, &[], root, false);
        let found = Found::of(compare);
        self.keep(part, found);
    }

    /// Compares the headers and footers of the paired sections `one` and `two`; gives the
    /// references of the new headers and footers that the original's section gains.
    fn headers(&mut self, one: &Section, two: &Section) -> Result<String, EditError> {
        let mut added = String::new();
        let keys: HashSet<(usize, usize)> = one.own.keys().chain(two.own.keys()).copied().collect();
        let mut keys: Vec<(usize, usize)> = keys.into_iter().collect();
        keys.sort_unstable();
        for key in keys {
            match (one.own.get(&key), two.own.get(&key)) {
                (Some(a), Some(b)) => self.paired_header(a, b),
                (Some(a), None) => {
                    let original = self.original;
                    if self.compared.insert(a.clone())
                        && let Some(root) = original
                            .parts
                            .get(a)
                            .and_then(|part| part.original().root().ok())
                    {
                        self.deleted_story(a, root);
                    }
                }
                (None, Some(b)) => added.push_str(&self.new_header(one.node, key, b)?),
                (None, None) => {}
            }
        }
        Ok(added)
    }

    /// Compares the original's header or footer `a` with the revised document's `b`, once.
    fn paired_header(&mut self, a: &str, b: &str) {
        if !self.compared.insert(a.to_owned()) {
            return;
        }
        let roots = (self.original.parts.get(a), self.revised.parts.get(b));
        let roots = (roots.0, roots.1);
        let (Some(Ok(old_root)), Some(Ok(new_root))) = (
            roots.0.map(|part| part.original().root()),
            roots.1.map(|part| part.original().root()),
        ) else {
            return;
        };
        let story = Story {
            parts: (a, b),
            roots: (old_root, new_root),
        };
        self.story(&story, false, HashMap::new());
    }

    /// Brings the revised document's header or footer `b` into the original as a new part with
    /// its content inserted, once; gives its reference for the original's section `sect`, of
    /// the kind and slot `key`.
    fn new_header(
        &mut self,
        sect: NodeId,
        (kind, slot): (usize, usize),
        b: &str,
    ) -> Result<String, EditError> {
        let (original, revised) = (self.original, self.revised);
        let (Some(new), Some(old_main)) = (revised.parts.get(b), original.parts.get(original.main))
        else {
            return Ok(String::new());
        };
        let id = match self.created.get(b) {
            Some((_, id)) => id.clone(),
            None => {
                let rel_type = relationship_type(revised, b);
                let (name, id) =
                    (self.shared.carry.import).add_part(original.main, &rel_type, b, Vec::new())?;
                let content = self.inserted_part(new, &name, revised.rels(b))?;
                self.shared.carry.import.fill_part(&name, content);
                self.new_parts.push(name.clone());
                self.created.insert(b.to_owned(), (name, id.clone()));
                id
            }
        };
        let doc = old_main.original();
        let names = Names::of(doc, sect);
        let local = REFERENCES
            .get(kind)
            .map_or("headerReference", |(local, _)| *local);
        let slot = SLOTS.get(slot).copied().unwrap_or("default");
        let (r, declared) = relationship_prefix(doc, sect);
        let (w, a) = (&names.prefix, &names.attribute);
        Ok(format!(
            r#"<{w}{local}{}{declared} {a}type="{slot}" {r}:id="{id}"/>"#,
            names.declaration
        ))
    }

    /// The bytes of a new part of the original named `name`: the revised story part `new`, its
    /// content inserted, the last paragraph's mark kept, and its relationships `rels` carried
    /// into the new part.
    fn inserted_part(
        &mut self,
        new: &XmlPart,
        name: &str,
        rels: &[Relationship],
    ) -> Result<Vec<u8>, EditError> {
        let doc = new.original();
        let root = doc.root().map_err(part_error)?;
        let (open, close) = tags(new, root);
        let markup = format!("{open}{}{close}", self.inserted_content(new, root, &[]));
        let carried = (self.shared.carry).carried(
            &mut self.shared.marks,
            (name, rels),
            &markup,
            &[],
            self.shared.limits,
        )?;
        Ok(
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{carried}"#)
                .into_bytes(),
        )
    }

    /// The content of the story `root` of the revised part `new`, inserted, with its last
    /// paragraph's mark kept and the declarations `declarations`.
    fn inserted_content(
        &mut self,
        new: &XmlPart,
        root: NodeId,
        declarations: &[(String, String)],
    ) -> String {
        let doc = new.original();
        let names = Names::of(doc, root);
        let find = |_: &str| None;
        let blocks = Source {
            doc,
            targets: &find,
        }
        .blocks(root);
        let last = blocks.last().map(Block::node);
        let mut marker = Marker {
            part: new,
            names: &names,
            marks: &mut self.shared.marks,
            declarations,
            subs: None,
        };
        let mut markup = String::new();
        for &child in doc.children(root) {
            let block = blocks.iter().any(|block| block.node() == child);
            markup.push_str(
                &match (block, Some(child) == last && doc.is(child, W_NS, "p")) {
                    (true, true) => marker.paragraph(child, Mark::Inserted, true, None),
                    (true, false) => marker.block(child, Mark::Inserted),
                    (false, _) => marker.copy(child),
                },
            );
        }
        markup
    }

    /// The markup of the original's section `sects.0` with the properties of the revised
    /// section `sects.1` and a record of its own when they differ, and with the references
    /// `added`; none when it stays.
    fn section(
        &mut self,
        (old, new): (&XmlPart, &XmlPart),
        (one, two): (NodeId, NodeId),
        added: &str,
    ) -> Option<String> {
        let (old_doc, new_doc) = (old.original(), new.original());
        let changed =
            canonical(old_doc, one, &SECTION_SKIP) != canonical(new_doc, two, &SECTION_SKIP);
        if !changed && added.is_empty() {
            return None;
        }
        let children = |part: &XmlPart, node: NodeId, references: bool| -> String {
            let doc = part.original();
            (doc.children(node).iter().copied())
                .filter(|&child| {
                    let reference = REFERENCES
                        .iter()
                        .any(|(local, _)| doc.is(child, W_NS, local));
                    reference == references && !doc.is(child, W_NS, "sectPrChange")
                })
                .filter_map(|child| slice(part, child))
                .collect()
        };
        let names = Names::of(old_doc, one);
        let w = names.prefix.clone();
        let (open, close) = tags(old, one);
        let references = children(old, one, true);
        let own = children(old, one, false);
        if !changed {
            return Some(format!("{open}{references}{added}{own}{close}"));
        }
        let scope = old_doc.namespaces_in_scope(one);
        let declarations: String = needed(new_doc, two, &scope, false)
            .iter()
            .map(declaration)
            .collect();
        let open = match open.strip_suffix('>') {
            Some(head) => format!("{head}{declarations}>"),
            None => open,
        };
        let revised = children(new, two, false);
        let record = self.shared.marks.wrap(
            &names,
            "sectPrChange",
            &format!("<{w}sectPr>{own}</{w}sectPr>"),
        );
        Some(format!("{open}{references}{added}{revised}{record}{close}"))
    }

    /// Compares the notes that the stories' references pair, deletes the content of the notes
    /// whose references go, and brings the new notes into the original with their content
    /// inserted.
    fn compare_notes(&mut self) -> Result<(), EditError> {
        let notes = std::mem::take(&mut self.notes);
        for note in &notes {
            self.note(note);
        }
        for (endnote, (end, local)) in [false, true].into_iter().zip(NOTES) {
            self.new_notes(endnote, end, local)?;
        }
        Ok(())
    }

    /// Compares or deletes the note `note`.
    fn note(&mut self, note: &Note) {
        let (endnote, old_id, new_id) = match note {
            Note::Paired { endnote, old, new } => (*endnote, old, Some(new)),
            Note::Deleted { endnote, old } => (*endnote, old, None),
        };
        let [footnotes, endnotes] = NOTES;
        let (end, local) = if endnote { endnotes } else { footnotes };
        let Some(a) = self.original.related(end) else {
            return;
        };
        let Some(old_root) = self
            .original
            .parts
            .get(a)
            .and_then(|part| note_node(part, local, old_id))
        else {
            return;
        };
        let paired = new_id.and_then(|id| {
            let b = self.revised.related(end)?;
            Some((b, note_node(self.revised.parts.get(b)?, local, id)?))
        });
        match paired {
            Some((b, new_root)) => {
                let story = Story {
                    parts: (a, b),
                    roots: (old_root, new_root),
                };
                self.story(&story, false, HashMap::new());
            }
            None => self.deleted_story(a, old_root),
        }
    }

    /// Brings the new notes of the kind `endnote`, of the notes part whose relationship's type
    /// ends with `end`, into the original with their content inserted: into the original's
    /// notes part, or into a new one with the revised part's special notes.
    fn new_notes(&mut self, endnote: bool, end: &str, local: &str) -> Result<(), EditError> {
        let (original, revised) = (self.original, self.revised);
        let new_ones: Vec<_> = (self.shared.carry.notes.iter())
            .filter(|note| note.endnote == endnote)
            .cloned()
            .collect();
        let Some(b) = revised.related(end).filter(|_| !new_ones.is_empty()) else {
            return Ok(());
        };
        let Some(new) = revised.parts.get(b) else {
            return Ok(());
        };
        let new_root = new.original().root().map_err(part_error)?;
        let held = (original.related(end))
            .and_then(|name| Some((name, original.parts.get(name)?.original().root().ok()?)));
        let (name, scope) = match held {
            Some((name, root)) => (
                name.to_owned(),
                original
                    .parts
                    .get(name)
                    .map(|part| part.original().namespaces_in_scope(root))
                    .unwrap_or_default(),
            ),
            None => {
                let rel_type = relationship_type(revised, b);
                let (name, _) =
                    self.shared
                        .carry
                        .import
                        .add_part(original.main, &rel_type, b, Vec::new())?;
                (name, new.original().namespaces_in_scope(new_root))
            }
        };
        let mut markup = String::new();
        for note in &new_ones {
            if let Some(node) = note_node(new, local, &note.revised) {
                let one = self.new_note(new, node, &note.id, &scope);
                let carried = (self.shared.carry).carried(
                    &mut self.shared.marks,
                    (&name, revised.rels(b)),
                    &one,
                    &scope,
                    self.shared.limits,
                )?;
                markup.push_str(&carried);
            }
        }
        match held {
            Some((_, root)) => self.edits.entry(name).or_default().last(root, &markup),
            None => {
                let doc = new.original();
                let (open, close) = tags(new, new_root);
                let special: String = (doc.child_elements(new_root))
                    .filter(|&child| doc.attribute(child, Some(W_NS), "type").is_some())
                    .filter_map(|child| slice(new, child))
                    .collect();
                let xml = format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{open}{special}{markup}{close}"#
                );
                self.shared.carry.import.fill_part(&name, xml.into_bytes());
                self.new_parts.push(name);
            }
        }
        Ok(())
    }

    /// The markup of the revised note `node` of the notes part `new` as the new note `id` of
    /// the original, its content inserted, where the namespaces `scope` are in scope.
    fn new_note(
        &mut self,
        new: &XmlPart,
        node: NodeId,
        id: &str,
        scope: &[(String, String)],
    ) -> String {
        let doc = new.original();
        let declarations = needed(doc, node, scope, true);
        let names = Names::of(doc, node);
        let (open, close) = tags(new, node);
        let open = super::marked::declared(
            doc,
            node,
            &renumbered(&open, &names.attribute, id),
            &declarations,
        );
        format!("{open}{}{close}", self.inserted_content(new, node, &[]))
    }

    /// Writes the edits into the original's parts and stages them with the new parts and
    /// relationships, with the IDs of the changes numbered in the order of the document; or,
    /// when a comparison found content controls that pair with none, takes those out of the
    /// original to compare again.
    fn finish(self, packages: &Packages<'_>) -> Result<Outcome, EditError> {
        let Self {
            original,
            edits,
            dropped,
            mut shared,
            new_parts,
            ..
        } = self;
        let mut stage = Stage::new(packages.original_docx, packages.original);
        if !dropped.is_empty() {
            return without_controls(original, dropped, stage);
        }
        if edits.values().all(Edits::is_empty) && shared.carry.import.adds_nothing() {
            return Ok(Outcome::Unchanged);
        }
        let mut written = Vec::new();
        for (name, edits) in edits {
            let Some(part) = original.parts.get(&name).filter(|_| !edits.is_empty()) else {
                continue;
            };
            let mut part = part.clone();
            edits
                .write(&mut part, &mut shared.marks)
                .map_err(part_error)?;
            written.push((name, part));
        }
        written.sort_by_key(|(name, _)| name != original.main);
        let mut renumber = Renumber::new(shared.marks.given());
        for (name, mut part) in written {
            renumber.part(&mut part).map_err(part_error)?;
            stage.edited(&name, part);
        }
        let import = &mut shared.carry.import;
        for name in new_parts {
            if let Some(mut part) = editable(import.part_data(&name), shared.limits)? {
                renumber.part(&mut part).map_err(part_error)?;
                import.fill_part(&name, part.to_bytes());
            }
        }
        shared.carry.import.stage(&mut stage)?;
        Ok(stage.written()?.map_or(Outcome::Unchanged, Outcome::Edited))
    }
}

/// The original without its content controls `dropped`, by the name of their part.
fn without_controls(
    original: &Docx<'_>,
    dropped: BTreeMap<String, Vec<NodeId>>,
    mut stage: Stage<'_>,
) -> Result<Outcome, EditError> {
    for (name, nodes) in dropped {
        let Some(part) = original.parts.get(&name) else {
            continue;
        };
        let mut part = part.clone();
        let doc = part.original().clone();
        let spans = (nodes.iter())
            .map(|&node| doc.span(node))
            .collect::<Result<Vec<_>, _>>()
            .map_err(part_error)?;
        controls::unwrap(&mut part, spans).map_err(part_error)?;
        stage.edited(&name, part);
    }
    let docx = stage.written()?.ok_or_else(super::import::unplaced)?;
    Ok(Outcome::WithoutControls(docx))
}

/// The type of the relationship of the revised main part to its part `part`.
fn relationship_type(revised: &Docx<'_>, part: &str) -> String {
    (revised.rels(revised.main).iter())
        .find(|rel| rel.target == part)
        .map(|rel| rel.rel_type.clone())
        .unwrap_or_default()
}

/// The start tag `open` with the value of its attribute `{prefix}id` set to `id`.
fn renumbered(open: &str, prefix: &str, id: &str) -> String {
    for quote in ['"', '\''] {
        let key = format!(" {prefix}id={quote}");
        if let Some(at) = open.find(&key) {
            let start = at + key.len();
            if let Some(len) = open.get(start..).and_then(|rest| rest.find(quote)) {
                return format!(
                    "{}{}{}",
                    &open[..start],
                    f_office_xml::escaped(id),
                    &open[start + len..]
                );
            }
        }
    }
    open.to_owned()
}

/// The prefix of the relationships namespace in scope at `node` of `doc`, and a declaration of
/// it when none is.
fn relationship_prefix(doc: &XmlDoc, node: NodeId) -> (String, String) {
    let held = (doc.namespaces_in_scope(node).into_iter()).find(|(prefix, uri)| {
        !prefix.is_empty() && RELATIONSHIP_ATTRIBUTES.contains(&uri.as_str())
    });
    match held {
        Some((prefix, _)) => (prefix, String::new()),
        None => {
            let [uri, _] = RELATIONSHIP_ATTRIBUTES;
            ("r".to_owned(), format!(r#" xmlns:r="{uri}""#))
        }
    }
}
