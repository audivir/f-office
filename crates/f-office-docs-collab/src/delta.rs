//! The changes that an update makes to the shared document, read from Loro's events in the form
//! that the bridge applies to the edit engine's copy.

use loro::event::{ContainerDiff, Diff};
use loro::{ContainerID, Index, TextDelta};

use crate::store::{BODY, BODY_PARAGRAPHS, STORY_PARAGRAPHS, STORY_TEXT, TABLES};
use crate::table::{CELLS, CellKey};

/// One change that an update made to the shared document (**Collab delta**), in the order of
/// the update's changes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CollabDelta {
    /// Characters of the body's text, in the text as the deltas before this one left it: from
    /// the character `start`, `removed` characters gave way to `inserted` characters. A change
    /// of the marks of characters only names them as both removed and inserted.
    Body {
        /// The first character.
        start: usize,
        /// The characters that went.
        removed: usize,
        /// The characters that came.
        inserted: usize,
    },
    /// The properties of the body's paragraph `id`.
    Paragraph {
        /// The paragraph's ID.
        id: String,
    },
    /// The grid or the properties of the table `id`, or of one of its rows or cells.
    Table {
        /// The table's ID.
        id: String,
    },
    /// The story of a cell: its text or the properties of its paragraphs.
    Cell {
        /// The ID of the cell's table.
        table: String,
        /// The ID of the cell's row.
        row: String,
        /// The ID of the cell's first column.
        column: String,
    },
    /// Something else of the document, which the copy reads again whole.
    Document,
}

/// The keys of the path of `diff` from its root, with the root's name first, and then the keys
/// of the changed entries of a map.
fn path_keys(diff: &ContainerDiff<'_>) -> Vec<String> {
    let mut keys = Vec::with_capacity(diff.path.len() + 1);
    match diff.path.first() {
        Some((ContainerID::Root { name, .. }, _)) => keys.push(name.to_string()),
        Some(_) => return keys,
        None => match diff.target {
            ContainerID::Root { name, .. } => keys.push(name.to_string()),
            ContainerID::Normal { .. } => return keys,
        },
    }
    for (_, index) in diff.path.iter().skip(1) {
        if let Index::Key(key) = index {
            keys.push(key.to_string());
        }
    }
    keys
}

/// Adds the changes that `diff` names to `deltas`.
pub(crate) fn deltas_of(diff: &ContainerDiff<'_>, deltas: &mut Vec<CollabDelta>) {
    let keys = path_keys(diff);
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    match (keys.as_slice(), &diff.diff) {
        ([BODY], Diff::Text(items)) => body_deltas(items, deltas),
        ([BODY_PARAGRAPHS], Diff::Map(map)) => deltas.extend(
            map.updated
                .keys()
                .map(|id| CollabDelta::Paragraph { id: id.to_string() }),
        ),
        ([BODY_PARAGRAPHS, id, ..], _) => deltas.push(CollabDelta::Paragraph {
            id: (*id).to_owned(),
        }),
        ([TABLES], Diff::Map(map)) => deltas.extend(
            map.updated
                .keys()
                .map(|id| CollabDelta::Table { id: id.to_string() }),
        ),
        (
            [
                TABLES,
                table,
                CELLS,
                cell,
                STORY_TEXT | STORY_PARAGRAPHS,
                ..,
            ],
            _,
        ) => {
            deltas.extend(cell_delta(table, cell));
        }
        // A cell that comes or goes, or whose own map changes, changes the table's grid and the
        // cell's story.
        ([TABLES, table, CELLS], Diff::Map(map)) => {
            deltas.push(CollabDelta::Table {
                id: (*table).to_owned(),
            });
            deltas.extend(
                map.updated
                    .keys()
                    .filter_map(|cell| cell_delta(table, cell)),
            );
        }
        ([TABLES, table, CELLS, cell], _) => {
            deltas.push(CollabDelta::Table {
                id: (*table).to_owned(),
            });
            deltas.extend(cell_delta(table, cell));
        }
        ([TABLES, table, ..], _) => deltas.push(CollabDelta::Table {
            id: (*table).to_owned(),
        }),
        _ => deltas.push(CollabDelta::Document),
    }
}

/// The change of the story of the cell of the key `cell` of the table `table`, if the key is
/// one.
fn cell_delta(table: &str, cell: &str) -> Option<CollabDelta> {
    CellKey::parse(cell).map(|key| CollabDelta::Cell {
        table: table.to_owned(),
        row: key.row,
        column: key.column,
    })
}

/// The changes of the body's text that the items `items` of a text's event make.
fn body_deltas(items: &[TextDelta], deltas: &mut Vec<CollabDelta>) {
    let mut at = 0;
    for item in items {
        match item {
            TextDelta::Retain { retain, attributes } => {
                if attributes.as_ref().is_some_and(|marks| !marks.is_empty()) {
                    deltas.push(CollabDelta::Body {
                        start: at,
                        removed: *retain,
                        inserted: *retain,
                    });
                }
                at += retain;
            }
            TextDelta::Insert { insert, .. } => {
                let inserted = insert.chars().count();
                deltas.push(CollabDelta::Body {
                    start: at,
                    removed: 0,
                    inserted,
                });
                at += inserted;
            }
            TextDelta::Delete { delete } => deltas.push(CollabDelta::Body {
                start: at,
                removed: *delete,
                inserted: 0,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use loro::LoroDoc;

    use super::{CollabDelta, deltas_of};
    use crate::store::{BODY, TABLES, configure};
    use crate::table::{CellKey, ensure_cell_story};

    /// The deltas of the next events of `doc` after `change`, made on a copy and imported.
    fn imported(doc: &LoroDoc, change: impl FnOnce(&LoroDoc)) -> Vec<CollabDelta> {
        let other = LoroDoc::new();
        configure(&other);
        other
            .import(&doc.export(loro::ExportMode::all_updates()).unwrap())
            .unwrap();
        let before = other.oplog_vv();
        change(&other);
        other.commit();
        let update = other.export(loro::ExportMode::updates(&before)).unwrap();
        let found = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&found);
        let _subscription = doc.subscribe_root(Arc::new(move |event| {
            let mut deltas = sink.lock().unwrap();
            for diff in &event.events {
                deltas_of(diff, &mut deltas);
            }
        }));
        doc.import(&update).unwrap();
        found.lock().unwrap().clone()
    }

    #[test]
    fn the_events_of_an_update_name_the_body_and_the_cells_that_it_changed() {
        let doc = LoroDoc::new();
        configure(&doc);
        doc.get_text(BODY).insert(0, "aé¶b").unwrap();
        let key = CellKey {
            row: "r".to_owned(),
            column: "c".to_owned(),
        };
        ensure_cell_story(&doc.get_map(TABLES), "t", &key)
            .unwrap()
            .text
            .insert(0, "x")
            .unwrap();
        doc.commit();
        let deltas = imported(&doc, |other| {
            other.get_text(BODY).insert(2, "zz").unwrap();
            other.get_text(BODY).delete(5, 1).unwrap();
        });
        assert_eq!(
            deltas,
            [
                CollabDelta::Body {
                    start: 2,
                    removed: 0,
                    inserted: 2
                },
                CollabDelta::Body {
                    start: 5,
                    removed: 1,
                    inserted: 0
                },
            ]
        );
        let deltas = imported(&doc, |other| {
            let story = ensure_cell_story(&other.get_map(TABLES), "t", &key).unwrap();
            story.text.insert(1, "y").unwrap();
        });
        assert_eq!(
            deltas,
            [CollabDelta::Cell {
                table: "t".to_owned(),
                row: "r".to_owned(),
                column: "c".to_owned(),
            }]
        );
    }
}
