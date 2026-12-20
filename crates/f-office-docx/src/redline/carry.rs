//! The carry of markup copied from the revised document into the original (**Relationship
//! importer**): each relationship that the markup names comes into the original's part where
//! the markup goes ([`Import`]), each bookmark whose ID the original holds takes a new ID, and
//! so does each picture whose `wp:docPr` ID the original holds, since both must be unique in
//! the document, and each note reference names a new note of the original, which the redline
//! adds with the revised note's content.

use std::collections::{HashMap, HashSet};

use f_office_opc::Relationship;
use f_office_xml::{Document as XmlDoc, Limits};

use super::RedlineFault;
use super::import::{Import, RELATIONSHIP_ATTRIBUTES};
use super::markup::{ElementAttribute, PayloadXml, attributes};
use super::part_error;
use super::write::Changes;
use crate::ns::{W, W_STRICT};

/// `WordprocessingDrawing` namespaces (transitional and strict) for `wp:docPr/@id`.
const WP_NAMESPACES: [&str; 2] = [
    "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
    "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing",
];

/// A note that the redline adds to the original: of the endnotes when `endnote`, its ID in the
/// original and the ID of the revised note whose content it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NewNote {
    pub(super) endnote: bool,
    pub(super) id: String,
    pub(super) revised: String,
}

/// The carry of copied markup into the original.
pub(super) struct Carry<'a> {
    pub(super) import: Import<'a>,
    /// The IDs of the original's bookmarks, and the new ID of each copied bookmark by its ID.
    bookmarks: HashSet<String>,
    bookmark_ids: HashMap<String, String>,
    /// The IDs of the original's pictures and of the copied ones, and the next new one.
    drawings: HashSet<String>,
    next_drawing: u64,
    /// The next ID of a new footnote and of a new endnote, and the new notes.
    next_note: [u64; 2],
    pub(super) notes: Vec<NewNote>,
}

impl<'a> Carry<'a> {
    pub(super) fn new(import: Import<'a>) -> Self {
        Self {
            import,
            bookmarks: HashSet::new(),
            bookmark_ids: HashMap::new(),
            drawings: HashSet::new(),
            next_drawing: 1,
            next_note: [1, 1],
            notes: Vec::new(),
        }
    }

    /// Takes in the IDs of the bookmarks, pictures and notes of the original's part `doc`.
    pub(super) fn holds(&mut self, doc: &XmlDoc) {
        let Ok(root) = doc.root() else {
            return;
        };
        for attribute in attributes(doc, root) {
            if is_bookmark_id(&attribute) {
                self.bookmarks.insert(attribute.value);
            } else if is_drawing_id(&attribute) {
                let number = attribute.value.parse::<u64>().unwrap_or(0);
                self.next_drawing = self.next_drawing.max(number.saturating_add(1));
                self.drawings.insert(attribute.value);
            } else {
                self.note_held(&attribute);
            }
        }
    }

    /// Takes in the IDs of the notes of the revised notes part `doc`, which comes into an
    /// original that has no notes part of its kind, so that no new note takes the ID of one of
    /// its special notes.
    pub(super) fn notes_of(&mut self, doc: &XmlDoc) {
        let Ok(root) = doc.root() else {
            return;
        };
        for attribute in attributes(doc, root) {
            self.note_held(&attribute);
        }
    }

    /// Takes in the ID of a note when `attribute` is the ID of one.
    fn note_held(&mut self, attribute: &ElementAttribute) {
        if let Some(endnote) = note_kind(attribute, &["footnote", "endnote"]) {
            let number = attribute.value.parse::<i64>().unwrap_or(0);
            let next = u64::try_from(number.saturating_add(1)).unwrap_or(1);
            let slot = self.next_note(endnote);
            *slot = (*slot).max(next);
        }
    }

    /// The next ID of a new endnote when `endnote`, else of a new footnote.
    fn next_note(&mut self, endnote: bool) -> &mut u64 {
        let [footnote, endnote_id] = &mut self.next_note;
        if endnote { endnote_id } else { footnote }
    }

    /// `markup`, copied from the revised part whose relationships are `rels` into the
    /// original's part `part`, where the namespaces `scope` are in scope, naming the original's
    /// relationships, bookmarks, pictures and notes.
    ///
    /// # Errors
    ///
    /// Returns [`RedlineFault`] when a relationship's part does not come into the original, or
    /// when a new value does not go into the markup.
    pub(super) fn carried(
        &mut self,
        marks: &mut Changes<'_>,
        (part, rels): (&str, &[Relationship]),
        markup: &str,
        scope: &[(String, String)],
        limits: &Limits,
    ) -> Result<String, RedlineFault> {
        let Some(payload) = PayloadXml::read(markup, scope, limits) else {
            return Ok(markup.to_owned());
        };
        let named = payload.attributes();
        let mut values: Vec<(&ElementAttribute, String)> = Vec::new();
        for attribute in &named {
            if let Some(value) = self.value(marks, (part, rels), attribute)?
                && value != attribute.value
            {
                values.push((attribute, value));
            }
        }
        if values.is_empty() {
            return Ok(markup.to_owned());
        }
        payload.with_values(&values).map_err(part_error)
    }

    /// The value in the original of the copied attribute `attribute`, when it names something
    /// of the document.
    fn value(
        &mut self,
        marks: &mut Changes<'_>,
        (part, rels): (&str, &[Relationship]),
        attribute: &ElementAttribute,
    ) -> Result<Option<String>, RedlineFault> {
        let value = &attribute.value;
        if (attribute.namespace.as_deref()).is_some_and(|ns| RELATIONSHIP_ATTRIBUTES.contains(&ns))
        {
            return match rels.iter().find(|rel| rel.id == *value) {
                Some(rel) => self.import.relationship(part, rel).map(Some),
                None => Ok(None),
            };
        }
        if is_bookmark_id(attribute) {
            return Ok(Some(self.bookmark(marks, value)));
        }
        if is_drawing_id(attribute) {
            return Ok(Some(self.drawing(value)));
        }
        let kinds = ["footnoteReference", "endnoteReference"];
        Ok(note_kind(attribute, &kinds).map(|endnote| self.note(endnote, value)))
    }

    /// The ID in the original of the copied bookmark `id`: a new one when the original holds
    /// `id`.
    fn bookmark(&mut self, marks: &mut Changes<'_>, id: &str) -> String {
        if let Some(held) = self.bookmark_ids.get(id) {
            return held.clone();
        }
        let new = if self.bookmarks.contains(id) {
            marks.id().to_string()
        } else {
            id.to_owned()
        };
        self.bookmarks.insert(new.clone());
        self.bookmark_ids.insert(id.to_owned(), new.clone());
        new
    }

    /// The ID in the original of a copied picture of the ID `id`: a new one when the original
    /// or an earlier copy holds `id`.
    fn drawing(&mut self, id: &str) -> String {
        if self.drawings.insert(id.to_owned()) {
            return id.to_owned();
        }
        loop {
            let candidate = self.next_drawing.to_string();
            self.next_drawing = self.next_drawing.saturating_add(1);
            if self.drawings.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    /// The ID of the new note of the original, an endnote when `endnote`, that holds the
    /// content of the revised note `revised`.
    fn note(&mut self, endnote: bool, revised: &str) -> String {
        if let Some(note) =
            (self.notes.iter()).find(|note| note.endnote == endnote && note.revised == revised)
        {
            return note.id.clone();
        }
        let slot = self.next_note(endnote);
        let id = slot.to_string();
        *slot = slot.saturating_add(1);
        self.notes.push(NewNote {
            endnote,
            id: id.clone(),
            revised: revised.to_owned(),
        });
        id
    }
}

fn is_w_namespace(ns: Option<&str>) -> bool {
    matches!(ns, Some(W | W_STRICT))
}

fn is_bookmark_id(attr: &ElementAttribute) -> bool {
    is_w_namespace(attr.element_namespace.as_deref())
        && matches!(attr.element_local.as_str(), "bookmarkStart" | "bookmarkEnd")
        && is_w_namespace(attr.namespace.as_deref())
        && attr.local == "id"
}

fn is_drawing_id(attr: &ElementAttribute) -> bool {
    (attr.element_namespace.as_deref()).is_some_and(|ns| WP_NAMESPACES.contains(&ns))
        && attr.element_local == "docPr"
        && attr.namespace.is_none()
        && attr.local == "id"
}

/// Whether the attribute `attr` is the `w:id` of an element of `locals`, the first a kind of
/// footnote and the second of endnote: true for the second.
fn note_kind(attr: &ElementAttribute, locals: &[&str; 2]) -> Option<bool> {
    let [footnote, endnote] = locals;
    let held = is_w_namespace(attr.element_namespace.as_deref())
        && is_w_namespace(attr.namespace.as_deref())
        && attr.local == "id";
    match attr.element_local.as_str() {
        local if held && local == *footnote => Some(false),
        local if held && local == *endnote => Some(true),
        _ => None,
    }
}
