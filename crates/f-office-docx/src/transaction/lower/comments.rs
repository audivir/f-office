//! The edits of comments (**Comment edit**), written as Word writes comment threads: a new
//! comment of the revision author on a range of the text, a reply in the thread of a comment,
//! the resolved state of a thread and the removal of a comment with its replies. The comments
//! part holds each comment's text, the main part its marks (the start and the end of its range
//! and the run of its reference), and the extended comments part the paragraph ID of each
//! comment's last paragraph with the ID of its parent and whether its thread is resolved
//! (`w15:commentEx`).

use std::collections::BTreeSet;

use f_office_xml::NodeKey;

use super::Work;
use super::revisions::comment_markup;
use super::revisions::text::new_text;
use super::tags::with_start_tag_attributes;
use crate::kinds;
use crate::ns::{self, MC, W, W14, W15};
use crate::text_source::SourcePosition;
use crate::transaction::markup::{elements, index_in_parent};
use crate::transaction::{BlockChange, EditPosition, EditRange, Refusal};

/// The marks of a comment in the main part.
const MARKS: [&str; 3] = ["commentRangeStart", "commentRangeEnd", "commentReference"];

/// A comment of the comments part, as the edits of its thread find it.
struct Found {
    /// The `w:comment` element.
    node: NodeKey,
    /// The paragraph ID of its last paragraph, if it has one.
    paragraph_id: Option<String>,
}

impl Work<'_> {
    /// Adds a comment of the revision author with the text `text` and the date `date` on
    /// `range`: the start of its range before the range's first character, its end and the run
    /// of its reference after the range's last one, and its text and its entry in the comments
    /// parts, which the edit makes when the source has none.
    pub(super) fn add_comment(
        &mut self,
        range: EditRange,
        text: &str,
        date: Option<&str>,
    ) -> Result<(), Refusal> {
        let author = self.revision_author()?;
        for at in [range.start, range.end] {
            let map = self.text_map(at.paragraph)?;
            super::check_range(&map, &(at.offset..at.offset))?;
        }
        let id = self
            .numbers
            .take_annotation()
            .ok_or(Refusal::NoFreeNumber)?;
        let paragraph_id = self
            .numbers
            .take_paragraph_id()
            .ok_or(Refusal::NoFreeNumber)?;
        let w = self.main_prefix()?;
        self.put_mark(
            range.end,
            &format!(
                r#"<{w}:commentRangeEnd {w}:id="{id}"/><{w}:r><{w}:commentReference {w}:id="{id}"/></{w}:r>"#
            ),
        )?;
        self.put_mark(
            range.start,
            &format!(r#"<{w}:commentRangeStart {w}:id="{id}"/>"#),
        )?;
        self.write_comment(id, (author, date), text, &paragraph_id)?;
        self.write_extended(&paragraph_id, None)
    }

    /// Adds a reply of the revision author with the text `text` and the date `date` to the
    /// thread of the comment `comment`, as Word does: its marks right after those of the
    /// comment, and its entry with the paragraph ID of the comment as its parent.
    pub(super) fn reply_to_comment(
        &mut self,
        comment: &str,
        text: &str,
        date: Option<&str>,
    ) -> Result<(), Refusal> {
        let author = self.revision_author()?;
        let parent = self.find_comment(comment)?;
        let parent_id = match parent.paragraph_id {
            Some(id) => id,
            None => self.give_paragraph_id(parent.node)?,
        };
        let id = self
            .numbers
            .take_annotation()
            .ok_or(Refusal::NoFreeNumber)?;
        let paragraph_id = self
            .numbers
            .take_paragraph_id()
            .ok_or(Refusal::NoFreeNumber)?;
        let w = self.main_prefix()?;
        let marks = self.marks_of(&BTreeSet::from([comment.to_owned()]));
        for mark in marks {
            let (local, after) = if self.part.is(mark, W, "commentReference") {
                let run = self
                    .part
                    .parent(mark)
                    .filter(|run| self.part.is(*run, W, "r"))
                    .unwrap_or(mark);
                (
                    format!(r#"<{w}:r><{w}:commentReference {w}:id="{id}"/></{w}:r>"#),
                    run,
                )
            } else {
                let name = if self.part.is(mark, W, "commentRangeStart") {
                    "commentRangeStart"
                } else {
                    "commentRangeEnd"
                };
                (format!(r#"<{w}:{name} {w}:id="{id}"/>"#), mark)
            };
            let parent_node = self.part.parent(after).ok_or(Refusal::NotEditable)?;
            let index = index_in_parent(&self.part, after).ok_or(Refusal::NotEditable)?;
            self.part
                .replace_children(parent_node, index + 1..index + 1, &local)?;
            self.record_paragraph_of(parent_node);
        }
        self.write_comment(id, (author, date), text, &paragraph_id)?;
        self.write_extended(&paragraph_id, Some(&parent_id))
    }

    /// Marks the thread of the comment `comment` resolved, or open again, in its entry of the
    /// extended comments part (`w15:done`), which the edit adds when the comment has none.
    pub(super) fn resolve_comment(&mut self, comment: &str, resolved: bool) -> Result<(), Refusal> {
        let found = self.find_comment(comment)?;
        let paragraph_id = match found.paragraph_id {
            Some(id) => id,
            None => self.give_paragraph_id(found.node)?,
        };
        let name = self.extended_part()?;
        let part = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        let entry = elements(part).find(|node| {
            part.is(*node, W15, "commentEx")
                && part.attribute(*node, Some(W15), "paraId") == Some(paragraph_id.as_str())
        });
        let done = if resolved { "1" } else { "0" };
        if let Some(entry) = entry {
            part.set_attribute(entry, Some(W15), "done", done)?;
            return Ok(());
        }
        let x = prefix_of(part, W15)?;
        let resolved_entry =
            format!(r#"<{x}:commentEx {x}:paraId="{paragraph_id}" {x}:done="{done}"/>"#);
        append_child(part, &resolved_entry)
    }

    /// Removes the comment `comment` with every reply of its thread: their text, their marks
    /// and their entries of the extended comments part.
    pub(super) fn delete_comment(&mut self, comment: &str) -> Result<(), Refusal> {
        let found = self.find_comment(comment)?;
        let (ids, paragraph_ids) = self.thread_of(comment, found.paragraph_id)?;
        for mark in self.marks_of(&ids) {
            let gone = if self.part.is(mark, W, "commentReference") {
                self.part
                    .parent(mark)
                    .filter(|run| {
                        self.part.is(*run, W, "r")
                            && self
                                .part
                                .children(*run)
                                .filter(|child| self.part.name(*child).is_some())
                                .all(|child| child == mark || self.part.is(child, W, "rPr"))
                    })
                    .unwrap_or(mark)
            } else {
                mark
            };
            if let Some(parent) = self.part.parent(gone) {
                self.record_paragraph_of(parent);
            }
            self.remove(gone)?;
        }
        let comments = self.comments_part()?;
        let part = self.parts.xml_mut(&comments).ok_or(Refusal::NoSuchPart)?;
        let gone: Vec<NodeKey> = elements(part)
            .filter(|node| {
                part.is(*node, W, "comment")
                    && part
                        .attribute(*node, Some(W), "id")
                        .is_some_and(|id| ids.contains(id))
            })
            .collect();
        for node in gone {
            remove_node(part, node)?;
        }
        if let Some(name) = self.parts.part_by_type(ns::REL_COMMENTS_EXTENDED) {
            let part = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
            let gone: Vec<NodeKey> = elements(part)
                .filter(|node| {
                    part.is(*node, W15, "commentEx")
                        && part
                            .attribute(*node, Some(W15), "paraId")
                            .is_some_and(|id| paragraph_ids.contains(id))
                })
                .collect();
            for node in gone {
                remove_node(part, node)?;
            }
        }
        Ok(())
    }

    /// The prefix of the main part's WordprocessingML elements.
    fn main_prefix(&self) -> Result<String, Refusal> {
        prefix_of(&self.part, W)
    }

    /// Puts the marks `xml` at `at`: among the children of the first element from the place up
    /// that is no run and no tracked change, which split there.
    fn put_mark(&mut self, at: EditPosition, xml: &str) -> Result<(), Refusal> {
        let map = self.text_map(at.paragraph)?;
        let place = map
            .position(at.offset, at.affinity)
            .ok_or(Refusal::OffText)?;
        let (container, index) = match place {
            SourcePosition::Text { node, .. } => {
                let (index, piece) = super::piece_of(&map, node)?;
                let container = self.part.parent(piece.node).ok_or(Refusal::NotEditable)?;
                let local = at.offset - piece.start;
                (container, self.split_piece(&map, index, local)?)
            }
            SourcePosition::Beside { element, after } => {
                let container = self.part.parent(element).ok_or(Refusal::NotEditable)?;
                let index = index_in_parent(&self.part, element).ok_or(Refusal::NotEditable)?;
                (container, index + usize::from(after))
            }
            SourcePosition::Empty { paragraph } => (paragraph, self.part.child_count(paragraph)),
        };
        let host = self.lifted_host(container)?;
        let index = if host == container {
            index
        } else {
            self.split_up(container, index, host)?
        };
        self.part.replace_children(host, index..index, xml)?;
        self.changes
            .record(BlockChange::Changed { node: at.paragraph });
        Ok(())
    }

    /// Records a change of the paragraph that holds `node`, or is it.
    fn record_paragraph_of(&mut self, node: NodeKey) {
        let mut at = Some(node);
        while let Some(current) = at {
            if self.part.is(current, W, "p") {
                self.changes.record(BlockChange::Changed { node: current });
                return;
            }
            at = self.part.parent(current);
        }
    }

    /// The marks in the main part of the comments `ids`.
    fn marks_of(&self, ids: &BTreeSet<String>) -> Vec<NodeKey> {
        elements(&self.part)
            .filter(|node| {
                MARKS.iter().any(|local| self.part.is(*node, W, local))
                    && self
                        .part
                        .attribute(*node, Some(W), "id")
                        .is_some_and(|id| ids.contains(id))
            })
            .collect()
    }

    /// The name of the comments part, which the edit adds when the source has none.
    fn comments_part(&mut self) -> Result<String, Refusal> {
        match self.parts.part_by_type(ns::REL_COMMENTS) {
            Some(name) => Ok(name),
            None => self.add_word_part(kinds::COMMENTS),
        }
    }

    /// The name of the extended comments part, which the edit adds when the source has none.
    fn extended_part(&mut self) -> Result<String, Refusal> {
        if let Some(name) = self.parts.part_by_type(ns::REL_COMMENTS_EXTENDED) {
            return Ok(name);
        }
        let name = self.word_part_name("commentsExtended");
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<w15:commentsEx xmlns:w15=\"{W15}\"></w15:commentsEx>"
        );
        self.parts.add_xml(&name, &xml)?;
        self.parts
            .ensure_override(&name, kinds::COMMENTS_EXTENDED_CONTENT_TYPE)?;
        self.parts
            .add_relationship(kinds::COMMENTS_EXTENDED_RELATIONSHIP, &name, false)?;
        Ok(name)
    }

    /// The comment `comment` of the comments part.
    fn find_comment(&self, comment: &str) -> Result<Found, Refusal> {
        let name = self
            .parts
            .part_by_type(ns::REL_COMMENTS)
            .ok_or(Refusal::NoSuchElement)?;
        let part = self.parts.xml(&name).ok_or(Refusal::NoSuchPart)?;
        let node = elements(part)
            .find(|node| {
                part.is(*node, W, "comment")
                    && part.attribute(*node, Some(W), "id") == Some(comment)
            })
            .ok_or(Refusal::NoSuchElement)?;
        let paragraph_id = last_paragraph(part, node)
            .and_then(|paragraph| part.attribute(paragraph, Some(W14), "paraId"))
            .map(str::to_owned);
        Ok(Found { node, paragraph_id })
    }

    /// Gives the last paragraph of the comment `node`, which has no paragraph ID, a new one,
    /// and gives it: as an attribute where a prefix binds `w14` there, or else in the
    /// paragraph's start tag written again with the declarations that Word writes on a comment's
    /// paragraph.
    fn give_paragraph_id(&mut self, node: NodeKey) -> Result<String, Refusal> {
        let id = self
            .numbers
            .take_paragraph_id()
            .ok_or(Refusal::NoFreeNumber)?;
        let name = self.comments_part()?;
        let part = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        let paragraph = last_paragraph(part, node).ok_or(Refusal::NotEditable)?;
        if part.qualified_name(paragraph, W14, "paraId").is_some() {
            part.set_attribute(paragraph, Some(W14), "paraId", &id)?;
            return Ok(id);
        }
        let bytes = part.node_bytes(paragraph);
        let ignorable = if part.attribute(paragraph, Some(MC), "Ignorable").is_some() {
            String::new()
        } else {
            format!(r#" xmlns:mc="{MC}" mc:Ignorable="w14""#)
        };
        let xml = with_start_tag_attributes(
            &bytes,
            0..bytes.len(),
            &format!(r#" xmlns:w14="{W14}"{ignorable} w14:paraId="{id}""#),
        );
        let parent = part.parent(paragraph).ok_or(Refusal::NotEditable)?;
        let index = index_in_parent(part, paragraph).ok_or(Refusal::NotEditable)?;
        part.replace_children(parent, index..index + 1, &xml)?;
        Ok(id)
    }

    /// The IDs and the paragraph IDs of the comment `comment`, whose last paragraph has the
    /// paragraph ID `paragraph_id`, and of every reply of its thread, by the parents of the
    /// entries of the extended comments part.
    fn thread_of(
        &self,
        comment: &str,
        paragraph_id: Option<String>,
    ) -> Result<(BTreeSet<String>, BTreeSet<String>), Refusal> {
        let mut ids = BTreeSet::from([comment.to_owned()]);
        let mut paragraph_ids: BTreeSet<String> = paragraph_id.into_iter().collect();
        let Some(extended) = self.parts.part_by_type(ns::REL_COMMENTS_EXTENDED) else {
            return Ok((ids, paragraph_ids));
        };
        let extended = self.parts.xml(&extended).ok_or(Refusal::NoSuchPart)?;
        let parents: Vec<(String, String)> = elements(extended)
            .filter(|node| extended.is(*node, W15, "commentEx"))
            .filter_map(|node| {
                let own = extended.attribute(node, Some(W15), "paraId")?;
                let parent = extended.attribute(node, Some(W15), "paraIdParent")?;
                Some((own.to_owned(), parent.to_owned()))
            })
            .collect();
        loop {
            let more: Vec<String> = parents
                .iter()
                .filter(|(own, parent)| {
                    paragraph_ids.contains(parent) && !paragraph_ids.contains(own)
                })
                .map(|(own, _)| own.clone())
                .collect();
            if more.is_empty() {
                break;
            }
            paragraph_ids.extend(more);
        }
        let name = self
            .parts
            .part_by_type(ns::REL_COMMENTS)
            .ok_or(Refusal::NoSuchElement)?;
        let part = self.parts.xml(&name).ok_or(Refusal::NoSuchPart)?;
        for node in elements(part).filter(|node| part.is(*node, W, "comment")) {
            let in_thread = last_paragraph(part, node)
                .and_then(|paragraph| part.attribute(paragraph, Some(W14), "paraId"))
                .is_some_and(|id| paragraph_ids.contains(id));
            if let (true, Some(id)) = (in_thread, part.attribute(node, Some(W), "id")) {
                ids.insert(id.to_owned());
            }
        }
        Ok((ids, paragraph_ids))
    }

    /// Writes the comment `id` of `author` on `date`, with the text `text` in one paragraph
    /// of the paragraph ID `paragraph_id`, after the last comment of the comments part.
    fn write_comment(
        &mut self,
        id: u64,
        (author, date): (&str, Option<&str>),
        text: &str,
        paragraph_id: &str,
    ) -> Result<(), Refusal> {
        let name = self.comments_part()?;
        let part = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        let w = prefix_of(part, W)?;
        let declares_w14 = prefix_of(part, W14).map_or(true, |prefix| prefix != "w14");
        let content = if text.is_empty() {
            String::new()
        } else {
            format!("<{w}:r>{}</{w}:r>", new_text(&w, text))
        };
        let xml = comment_markup(
            &w,
            (id, author, date, None),
            paragraph_id,
            declares_w14,
            &content,
        );
        append_child(part, &xml)
    }

    /// Writes the entry of the comment whose last paragraph has the paragraph ID
    /// `paragraph_id`, a reply in the thread of the comment of the paragraph ID `parent` when
    /// there is one, open, after the last entry of the extended comments part.
    fn write_extended(&mut self, paragraph_id: &str, parent: Option<&str>) -> Result<(), Refusal> {
        let name = self.extended_part()?;
        let part = self.parts.xml_mut(&name).ok_or(Refusal::NoSuchPart)?;
        let x = prefix_of(part, W15)?;
        let parent = parent.map_or_default(|parent| format!(r#" {x}:paraIdParent="{parent}""#));
        append_child(
            part,
            &format!(r#"<{x}:commentEx {x}:paraId="{paragraph_id}"{parent} {x}:done="0"/>"#),
        )
    }
}

/// The prefix that binds the namespace `namespace` at the root of `part`.
fn prefix_of(part: &f_office_xml::XmlPart, namespace: &str) -> Result<String, Refusal> {
    let root = part.root_element()?;
    part.qualified_name(root, namespace, "x")
        .and_then(|name| name.strip_suffix(":x").map(str::to_owned))
        .ok_or_else(|| Refusal::Xml(f_office_xml::Error::UnboundNamespace(namespace.to_owned())))
}

/// The last paragraph of the comment `comment`.
fn last_paragraph(part: &f_office_xml::XmlPart, comment: NodeKey) -> Option<NodeKey> {
    part.children(comment)
        .filter(|child| part.is(*child, W, "p"))
        .last()
}

/// Appends `xml` to the children of the root of `part`.
fn append_child(part: &mut f_office_xml::XmlPart, xml: &str) -> Result<(), Refusal> {
    let root = part.root_element()?;
    let count = part.child_count(root);
    part.replace_children(root, count..count, xml)?;
    Ok(())
}

/// Removes the element `node` from `part`.
fn remove_node(part: &mut f_office_xml::XmlPart, node: NodeKey) -> Result<(), Refusal> {
    let parent = part.parent(node).ok_or(Refusal::NoSuchElement)?;
    let index = index_in_parent(part, node).ok_or(Refusal::NoSuchElement)?;
    part.replace_children(parent, index..index + 1, "")?;
    Ok(())
}
