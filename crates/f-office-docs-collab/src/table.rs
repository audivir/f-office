//! Tables in the shared document. A table is a map in the root map of tables: its properties,
//! the list of the IDs of its columns, each column's width, the list of the IDs of its rows,
//! each row's properties, and its cells, each found by the IDs of its row and of its first
//! column. The lists keep the ID of a removed column or row, and the map `gone` names it, so
//! that a cell or a merge that names it keeps its place among the columns or rows that another
//! copy adds at once.
//!
//! A cell that spans more than one column or row holds a merge record: the IDs of its last
//! column and its last row and a clock above the clock of every merge of the table that its
//! writer knew. Where two merges overlap, the one with the higher clock, then the one of the
//! higher actor, wins, and the cell of the other spans only its own column and row. A cell spans
//! the columns and rows between its first and its last that are not gone, so a column that
//! another copy adds inside a merged cell joins the cell, as in Word. Every copy works the grid
//! out of the same state in the same way, and so writes the same `w:tblGrid`, `w:gridSpan` and
//! `w:vMerge`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use f_office::transaction::{NodeKey, PropertyElement, Refusal, SourceDocument, VerticalMerge};
use loro::{Container, LoroList, LoroMap, LoroValue, ValueOrContainer};

use crate::CollabError;
use crate::content::Marks;
use crate::store::{Story, map_at, string_values};

/// The key of the properties of a table, a row or a cell.
const PROPERTIES: &str = "p";
/// The key of a table's list of column IDs.
const COLUMNS: &str = "columns";
/// The key of a table's map of column widths by column ID.
const WIDTHS: &str = "widths";
/// The key of a table's list of row IDs.
const ROWS: &str = "rows";
/// The key of a table's map of the IDs of its removed columns and rows.
const GONE: &str = "gone";
/// The key of a table's map of rows by row ID.
const ROW_DATA: &str = "row";
/// The key of a table's map of cells by the IDs of their row and their first column.
pub(crate) const CELLS: &str = "cells";
/// The key of a row's exceptions of the table's properties (`w:tblPrEx`).
const EXCEPTIONS: &str = "x";
/// The key of the count of a row's grid columns before its first cell (`w:gridBefore`).
const BEFORE: &str = "before";
/// The key of the count of a row's grid columns after its last cell (`w:gridAfter`).
const AFTER: &str = "after";
/// The key of a cell's merge record.
const MERGE: &str = "merge";
/// The separator of the parts of a cell's key and of a merge record.
const SEPARATOR: char = '\u{1f}';

/// The child of a cell's properties that the shared table leaves out, by local name: the older
/// merge across (`w:hMerge`), which a cell's place in the grid takes away.
const MERGE_ACROSS: [&str; 1] = ["hMerge"];

/// The IDs of a cell's row and of its first column.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct CellKey {
    pub(crate) row: String,
    pub(crate) column: String,
}

impl CellKey {
    /// The key of the cell in its table's map of cells.
    pub(crate) fn key(&self) -> String {
        format!("{}{SEPARATOR}{}", self.row, self.column)
    }

    /// The cell of the key `key` of a table's map of cells.
    pub(crate) fn parse(key: &str) -> Option<Self> {
        let (row, column) = key.split_once(SEPARATOR)?;
        Some(Self {
            row: row.to_owned(),
            column: column.to_owned(),
        })
    }
}

/// The properties `elements` as keys, but those whose local name is among `left_out`.
fn keys_of(elements: &[PropertyElement], left_out: &[&str]) -> Marks {
    elements
        .iter()
        .filter(|element| {
            let local = element.name.rsplit(':').next().unwrap_or(&element.name);
            !left_out.contains(&local)
        })
        .map(|element| (element.name.clone(), element.xml.clone()))
        .collect()
}

/// A table of the edit engine's source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EngineTable {
    pub(crate) properties: Marks,
    pub(crate) columns: Vec<u32>,
    pub(crate) rows: Vec<EngineRow>,
}

/// A row of a table of the edit engine's source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EngineRow {
    pub(crate) node: NodeKey,
    pub(crate) before: usize,
    pub(crate) after: usize,
    pub(crate) properties: Marks,
    pub(crate) exceptions: Marks,
    pub(crate) cells: Vec<EngineCell>,
}

/// A cell of a row of a table of the edit engine's source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EngineCell {
    pub(crate) node: NodeKey,
    pub(crate) start: usize,
    pub(crate) span: usize,
    pub(crate) merge: VerticalMerge,
    pub(crate) properties: Marks,
}

/// The table `table` of the source `source`.
pub(crate) fn engine_table(
    source: &SourceDocument,
    table: NodeKey,
) -> Result<EngineTable, Refusal> {
    let elements = source.table_elements(table)?;
    Ok(EngineTable {
        properties: keys_of(&elements.properties, &[]),
        columns: elements.columns,
        rows: elements
            .rows
            .into_iter()
            .map(|row| EngineRow {
                node: row.row,
                before: row.before,
                after: row.after,
                properties: keys_of(&row.properties, &[]),
                exceptions: keys_of(&row.exceptions, &[]),
                cells: row
                    .cells
                    .into_iter()
                    .map(|cell| EngineCell {
                        node: cell.cell,
                        start: cell.start,
                        span: cell.span,
                        merge: cell.merge,
                        properties: keys_of(&cell.properties, &MERGE_ACROSS),
                    })
                    .collect(),
            })
            .collect(),
    })
}

/// A cell as the grid places it: the indexes of its first row and its first column, and the
/// rows and columns that it spans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Area {
    pub(crate) row: usize,
    pub(crate) column: usize,
    pub(crate) rows: usize,
    pub(crate) columns: usize,
}

/// The areas of the cells of `table` that do not continue a vertical merge, by the index of
/// their row and of the cell in it: a cell that starts a vertical merge spans the rows below
/// whose cell at the same columns continues it.
pub(crate) fn engine_areas(table: &EngineTable) -> BTreeMap<(usize, usize), Area> {
    let mut areas = BTreeMap::new();
    for (row_index, row) in table.rows.iter().enumerate() {
        for (cell_index, cell) in row.cells.iter().enumerate() {
            if cell.merge == VerticalMerge::Continue && continues(table, row_index, cell) {
                continue;
            }
            let mut rows = 1;
            if cell.merge == VerticalMerge::Restart {
                for below in table.rows.iter().skip(row_index + 1) {
                    let continued = below.cells.iter().any(|other| {
                        other.start == cell.start
                            && other.span == cell.span
                            && other.merge == VerticalMerge::Continue
                    });
                    if !continued {
                        break;
                    }
                    rows += 1;
                }
            }
            areas.insert(
                (row_index, cell_index),
                Area {
                    row: row_index,
                    column: cell.start,
                    rows,
                    columns: cell.span,
                },
            );
        }
    }
    areas
}

/// Whether the cell `cell` of the row `index` continues a vertical merge that a cell above it
/// at the same columns starts or continues.
fn continues(table: &EngineTable, index: usize, cell: &EngineCell) -> bool {
    index
        .checked_sub(1)
        .and_then(|above| table.rows.get(above))
        .is_some_and(|above| {
            above.cells.iter().any(|other| {
                other.start == cell.start
                    && other.span == cell.span
                    && other.merge != VerticalMerge::None
            })
        })
}

/// A slot of a row of the shared grid: a cell with the columns that it spans and its vertical
/// merge, and the key of the cell of the shared document that holds its content and its
/// properties, which a new empty cell of the grid may lack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SharedSlot {
    pub(crate) key: CellKey,
    pub(crate) start: usize,
    pub(crate) span: usize,
    pub(crate) merge: VerticalMerge,
    pub(crate) properties: Marks,
}

/// A row of the shared grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SharedRow {
    pub(crate) id: String,
    pub(crate) before: usize,
    pub(crate) after: usize,
    pub(crate) properties: Marks,
    pub(crate) exceptions: Marks,
    pub(crate) slots: Vec<SharedSlot>,
}

/// A table of the shared document with its merges resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SharedTable {
    pub(crate) properties: Marks,
    pub(crate) columns: Vec<String>,
    pub(crate) widths: Vec<u32>,
    pub(crate) rows: Vec<SharedRow>,
}

/// A merge record: the IDs of the last column and the last row of the merged cell, its clock
/// and the actor that wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    column: String,
    row: String,
    clock: u64,
    actor: u64,
}

/// The strings of the list `list`, in their order.
fn strings(list: Option<&LoroList>) -> Vec<String> {
    let Some(list) = list else {
        return Vec::new();
    };
    match list.get_value() {
        LoroValue::List(items) => items
            .iter()
            .filter_map(|item| match item {
                LoroValue::String(value) => Some(value.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The list at the key `key` of `map`, if any.
fn list_at(map: &LoroMap, key: &str) -> Option<LoroList> {
    match map.get(key)? {
        ValueOrContainer::Container(Container::List(found)) => Some(found),
        _ => None,
    }
}

/// The number at the key `key` of `map`, if any.
fn number_at(map: Option<&LoroMap>, key: &str) -> Option<i64> {
    match map?.get(key)? {
        ValueOrContainer::Value(LoroValue::I64(value)) => Some(value),
        _ => None,
    }
}

/// The keys of the map at the key `key` of `map`.
fn marks_at(map: Option<&LoroMap>, key: &str) -> Marks {
    map.and_then(|map| map_at(map, key))
        .map_or_else(Marks::new, |found| string_values(&found))
}

/// The keys of `map` that hold a value or a container.
fn keys(map: Option<&LoroMap>) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(map) = map {
        map.for_each(|key, _| keys.push(key.to_owned()));
    }
    keys
}

/// The merge record of the cell map `cell`, if any.
fn record_of(cell: &LoroMap) -> Option<Record> {
    let ValueOrContainer::Value(LoroValue::String(value)) = cell.get(MERGE)? else {
        return None;
    };
    let mut parts = value.split(SEPARATOR);
    let (Some(column), Some(row), Some(clock)) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    Some(Record {
        column: column.to_owned(),
        row: row.to_owned(),
        clock: clock.parse().ok()?,
        actor: cell.get_last_editor(MERGE).unwrap_or(0),
    })
}

/// The live IDs of a list of all IDs with the index of each among them, and the place of each
/// ID among all.
struct Sequence {
    live: Vec<String>,
    index: HashMap<String, usize>,
    place: HashMap<String, usize>,
}

impl Sequence {
    fn new(all: &[String], gone: &HashSet<String>) -> Self {
        let mut live = Vec::new();
        let mut index = HashMap::new();
        let mut place = HashMap::new();
        for (at, id) in all.iter().enumerate() {
            place.entry(id.clone()).or_insert(at);
            if !gone.contains(id) && !index.contains_key(id) {
                index.insert(id.clone(), live.len());
                live.push(id.clone());
            }
        }
        Self { live, index, place }
    }

    /// The indexes among the live IDs of those from `first` to `last` of all IDs, both
    /// included.
    fn live_between(&self, first: &str, last: &str) -> Vec<usize> {
        let (Some(from), Some(to)) = (self.place.get(first), self.place.get(last)) else {
            return Vec::new();
        };
        self.live
            .iter()
            .enumerate()
            .filter(|(_, id)| {
                self.place
                    .get(*id)
                    .is_some_and(|at| (*from..=*to).contains(at))
            })
            .map(|(index, _)| index)
            .collect()
    }
}

/// The grid that the merges resolve: which entry holds each slot, and the area of each entry
/// that holds slots.
struct Grid {
    owners: Vec<Vec<Option<usize>>>,
    areas: HashMap<usize, Area>,
}

/// The table `id` of the map of tables `tables` with its merges resolved, if it has one.
pub(crate) fn shared_table(tables: &LoroMap, id: &str) -> Option<SharedTable> {
    let map = map_at(tables, id)?;
    let gone: HashSet<String> = keys(map_at(&map, GONE).as_ref()).into_iter().collect();
    let columns = Sequence::new(&strings(list_at(&map, COLUMNS).as_ref()), &gone);
    let rows = Sequence::new(&strings(list_at(&map, ROWS).as_ref()), &gone);
    let widths_map = map_at(&map, WIDTHS);
    let widths = columns
        .live
        .iter()
        .map(|column| {
            number_at(widths_map.as_ref(), column)
                .and_then(|width| u32::try_from(width).ok())
                .unwrap_or(0)
        })
        .collect();
    let cells_map = map_at(&map, CELLS);
    let mut entries: Vec<(CellKey, LoroMap)> = Vec::new();
    for key in keys(cells_map.as_ref()) {
        if let (Some(cell), Some(found)) = (
            CellKey::parse(&key),
            cells_map.as_ref().and_then(|cells| map_at(cells, &key)),
        ) && rows.index.contains_key(&cell.row)
        {
            entries.push((cell, found));
        }
    }
    entries.sort_by(|(a, _), (b, _)| a.cmp(b));
    let grid = resolve(&entries, &columns, &rows);
    let row_data = map_at(&map, ROW_DATA);
    let shared_rows = rows
        .live
        .iter()
        .enumerate()
        .map(|(row_index, row_id)| {
            let data = row_data.as_ref().and_then(|data| map_at(data, row_id));
            row_of(
                &grid,
                row_index,
                (row_id, data.as_ref()),
                (&entries, &columns),
            )
        })
        .collect();
    Some(SharedTable {
        properties: marks_at(Some(&map), PROPERTIES),
        columns: columns.live,
        widths,
        rows: shared_rows,
    })
}

/// The grid of `rows` and `columns` that the cells `entries` hold: the merges by their clock
/// and their actor, highest first, then the cells that span one slot, each where no cell before
/// it took its slots.
fn resolve(entries: &[(CellKey, LoroMap)], columns: &Sequence, rows: &Sequence) -> Grid {
    let mut grid = Grid {
        owners: vec![vec![None; columns.live.len()]; rows.live.len()],
        areas: HashMap::new(),
    };
    let mut merges: Vec<(usize, Record)> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, (_, map))| record_of(map).map(|record| (index, record)))
        .collect();
    merges.sort_by_key(|(_, record)| Reverse((record.clock, record.actor)));
    for (index, record) in &merges {
        let Some((key, _)) = entries.get(*index) else {
            continue;
        };
        let spanned_columns = columns.live_between(&key.column, &record.column);
        let spanned_rows = rows.live_between(&key.row, &record.row);
        let (Some(first_column), Some(first_row)) = (spanned_columns.first(), spanned_rows.first())
        else {
            continue;
        };
        if rows.index.get(&key.row) != Some(first_row) {
            continue;
        }
        let area = Area {
            row: *first_row,
            column: *first_column,
            rows: spanned_rows.len(),
            columns: spanned_columns.len(),
        };
        take(&mut grid, area, *index);
    }
    for (index, (key, _)) in entries.iter().enumerate() {
        if grid.areas.contains_key(&index) {
            continue;
        }
        let (Some(row), Some(column)) = (rows.index.get(&key.row), columns.index.get(&key.column))
        else {
            continue;
        };
        let area = Area {
            row: *row,
            column: *column,
            rows: 1,
            columns: 1,
        };
        take(&mut grid, area, index);
    }
    grid
}

/// Gives the slots of `area` to the entry `owner` when no entry holds any of them yet.
fn take(grid: &mut Grid, area: Area, owner: usize) {
    let slots: Vec<(usize, usize)> = (area.row..area.row + area.rows)
        .flat_map(|row| (area.column..area.column + area.columns).map(move |column| (row, column)))
        .collect();
    let free = slots.iter().all(|(row, column)| {
        grid.owners
            .get(*row)
            .and_then(|cells| cells.get(*column))
            .is_some_and(Option::is_none)
    });
    if !free {
        return;
    }
    for (row, column) in slots {
        if let Some(slot) = grid
            .owners
            .get_mut(row)
            .and_then(|cells| cells.get_mut(column))
        {
            *slot = Some(owner);
        }
    }
    grid.areas.insert(owner, area);
}

/// The row `row_index` of the resolved grid `grid`, whose ID is `row_id` and whose map is
/// `data`: the grid columns before and after its cells, as many as the row's own counts give
/// and its cells leave free, and between them its slots, each cell that starts there or
/// continues a merge from above, and a new empty cell for each free slot, which is an empty cell
/// that no copy gave properties.
fn row_of(
    grid: &Grid,
    row_index: usize,
    (row_id, data): (&str, Option<&LoroMap>),
    (entries, columns): (&[(CellKey, LoroMap)], &Sequence),
) -> SharedRow {
    let width = columns.live.len();
    let row_owners = grid.owners.get(row_index).cloned().unwrap_or_default();
    let first = row_owners.iter().position(Option::is_some).unwrap_or(width);
    let last = row_owners
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |last| last + 1);
    let count = |key: &str| {
        number_at(data, key)
            .and_then(|count| usize::try_from(count).ok())
            .unwrap_or(0)
    };
    let before = count(BEFORE).min(first).min(width);
    let after = count(AFTER)
        .min(width.saturating_sub(last))
        .min(width - before);
    let end = width - after;
    let entry_of = |key: &CellKey| {
        entries
            .iter()
            .find(|(other, _)| other == key)
            .map(|(_, map)| map)
    };
    let mut slots = Vec::new();
    let mut column = before;
    while column < end {
        let owner = row_owners.get(column).copied().flatten();
        let placed = owner.and_then(|owner| Some((owner, *grid.areas.get(&owner)?)));
        let (key, span, merge) = match placed {
            Some((owner, area)) if area.row == row_index => {
                let key = entries.get(owner).map(|(key, _)| key.clone());
                let merge = if area.rows > 1 {
                    VerticalMerge::Restart
                } else {
                    VerticalMerge::None
                };
                (key, area.columns, merge)
            }
            Some((_, area)) => {
                let key = columns.live.get(area.column).map(|column| CellKey {
                    row: row_id.to_owned(),
                    column: column.clone(),
                });
                (key, area.columns, VerticalMerge::Continue)
            }
            None => (None, 1, VerticalMerge::None),
        };
        let key = key.unwrap_or_else(|| CellKey {
            row: row_id.to_owned(),
            column: columns.live.get(column).cloned().unwrap_or_default(),
        });
        let properties = marks_at(entry_of(&key), PROPERTIES);
        let span = span.max(1);
        slots.push(SharedSlot {
            key,
            start: column,
            span,
            merge,
            properties,
        });
        column += span;
    }
    SharedRow {
        id: row_id.to_owned(),
        before,
        after: width.saturating_sub(end),
        properties: marks_at(data, PROPERTIES),
        exceptions: marks_at(data, EXCEPTIONS),
        slots,
    }
}

/// The story of the cell `key` of the table `id`, if it has one.
pub(crate) fn cell_story(tables: &LoroMap, id: &str, key: &CellKey) -> Option<Story> {
    let cells = map_at(&map_at(tables, id)?, CELLS)?;
    Story::in_map(&map_at(&cells, &key.key())?)
}

/// The story of that cell, made when it has none.
pub(crate) fn ensure_cell_story(
    tables: &LoroMap,
    id: &str,
    key: &CellKey,
) -> Result<Story, CollabError> {
    let cells = tables
        .ensure_mergeable_map(id)?
        .ensure_mergeable_map(CELLS)?;
    Story::ensure_in(&cells.ensure_mergeable_map(&key.key())?)
}

/// The IDs of the rows and the columns of an engine's table in the shared document, and the
/// key of each of its cells.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TableIds {
    pub(crate) rows: Vec<String>,
    pub(crate) columns: Vec<String>,
    pub(crate) cells: HashMap<NodeKey, CellKey>,
}

/// The IDs of the rows and the columns of the engine's table `table`: each row and column by
/// the key that the copy knows in `known` for a cell there, and else, when the copy knows no
/// cell and the shared table `shared` has as many as the engine's table, by their place in it;
/// any other row or column takes a new ID from `new_id`.
pub(crate) fn table_ids(
    table: &EngineTable,
    known: &TableIds,
    shared: Option<&SharedTable>,
    new_id: &mut dyn FnMut() -> String,
) -> TableIds {
    let by_place = |count: usize, ids: Option<Vec<String>>| {
        ids.filter(|ids| ids.len() == count && known.cells.is_empty())
    };
    let shared_rows = by_place(
        table.rows.len(),
        shared.map(|shared| shared.rows.iter().map(|row| row.id.clone()).collect()),
    );
    let mut rows: Vec<String> = Vec::with_capacity(table.rows.len());
    for (index, row) in table.rows.iter().enumerate() {
        let id = row
            .cells
            .iter()
            .find_map(|cell| known.cells.get(&cell.node))
            .map(|key| key.row.clone())
            .or_else(|| shared_rows.as_ref().and_then(|ids| ids.get(index).cloned()))
            .filter(|id| !rows.contains(id))
            .unwrap_or_else(&mut *new_id);
        rows.push(id);
    }
    let mut columns: Vec<Option<String>> = vec![None; table.columns.len()];
    for cell in table.rows.iter().flat_map(|row| &row.cells) {
        if let Some(key) = known.cells.get(&cell.node)
            && let Some(slot) = columns.get_mut(cell.start)
            && slot.is_none()
            && known.columns.contains(&key.column)
        {
            *slot = Some(key.column.clone());
        }
    }
    if columns.iter().all(Option::is_none)
        && let Some(ids) = by_place(
            table.columns.len(),
            shared.map(|shared| shared.columns.clone()),
        )
    {
        columns = ids.into_iter().map(Some).collect();
    }
    let mut seen: HashSet<String> = HashSet::new();
    let columns: Vec<String> = columns
        .into_iter()
        .map(|column| {
            let id = column
                .filter(|id| !seen.contains(id))
                .unwrap_or_else(&mut *new_id);
            seen.insert(id.clone());
            id
        })
        .collect();
    let mut cells = HashMap::new();
    for (row, row_id) in table.rows.iter().zip(&rows) {
        for cell in &row.cells {
            if let Some(column) = columns.get(cell.start) {
                cells.insert(
                    cell.node,
                    CellKey {
                        row: row_id.clone(),
                        column: column.clone(),
                    },
                );
            }
        }
    }
    TableIds {
        rows,
        columns,
        cells,
    }
}

/// Makes the list `list` of all IDs, of which those named in `gone` are removed, hold the live
/// IDs `wanted` in their order: a live ID that `wanted` leaves out is named in `gone`, an ID of
/// the list that `wanted` holds again is named there no more, and a new ID goes right after the
/// ID before it in `wanted`.
fn write_sequence(list: &LoroList, gone: &LoroMap, wanted: &[String]) -> Result<(), CollabError> {
    let mut all = strings(Some(list));
    let gone_ids: HashSet<String> = keys(Some(gone)).into_iter().collect();
    let wanted_ids: HashSet<&String> = wanted.iter().collect();
    for id in &all {
        if !gone_ids.contains(id) && !wanted_ids.contains(id) {
            gone.insert(id, true)?;
        }
    }
    let mut previous: Option<usize> = None;
    for id in wanted {
        if let Some(at) = all.iter().position(|other| other == id) {
            if gone_ids.contains(id) {
                gone.delete(id)?;
            }
            previous = Some(at);
            continue;
        }
        let at = previous.map_or(0, |previous| previous + 1);
        list.insert(at, id.as_str())?;
        all.insert(at, id.clone());
        previous = Some(at);
    }
    Ok(())
}

/// Makes the count at the key `key` of `map` hold `count`, where no value counts none.
fn write_count(map: &LoroMap, key: &str, count: usize) -> Result<(), CollabError> {
    let wanted = i64::try_from(count).unwrap_or(i64::MAX);
    if number_at(Some(map), key).unwrap_or(0) != wanted {
        map.insert(key, wanted)?;
    }
    Ok(())
}

/// Makes the map at the key `key` of `parent` hold the keys `wanted` with their values.
fn write_marks(parent: &LoroMap, key: &str, wanted: &Marks) -> Result<(), CollabError> {
    let stored = marks_at(Some(parent), key);
    if &stored == wanted {
        return Ok(());
    }
    let map = parent.ensure_mergeable_map(key)?;
    for (name, value) in wanted {
        if stored.get(name) != Some(value) {
            map.insert(name, value.as_str())?;
        }
    }
    for name in stored.keys() {
        if !wanted.contains_key(name) {
            map.delete(name)?;
        }
    }
    Ok(())
}

/// Makes the shared table `id` of `tables` hold the engine's table `table` with the IDs `ids`:
/// its properties, its lists of rows and columns, its widths, the properties of each row and of
/// each cell, and the merges of its cells. A cell of a live row and a live column of the shared
/// table that the engine's table neither holds nor covers with a merged cell goes. Gives the keys
/// of the cells that had no entry before, whose stories the caller writes: the stories of the
/// cells are the caller's, and an entry that went and comes back holds the story that it held.
pub(crate) fn write_table(
    tables: &LoroMap,
    id: &str,
    table: &EngineTable,
    ids: &TableIds,
) -> Result<HashSet<String>, CollabError> {
    let map = tables.ensure_mergeable_map(id)?;
    write_marks(&map, PROPERTIES, &table.properties)?;
    let gone = map.ensure_mergeable_map(GONE)?;
    write_sequence(&map.ensure_mergeable_list(COLUMNS)?, &gone, &ids.columns)?;
    write_sequence(&map.ensure_mergeable_list(ROWS)?, &gone, &ids.rows)?;
    let widths = map.ensure_mergeable_map(WIDTHS)?;
    for (column, width) in ids.columns.iter().zip(&table.columns) {
        if number_at(Some(&widths), column) != Some(i64::from(*width)) {
            widths.insert(column, i64::from(*width))?;
        }
    }
    let row_data = map.ensure_mergeable_map(ROW_DATA)?;
    let cells = map.ensure_mergeable_map(CELLS)?;
    let held: HashSet<String> = keys(Some(&cells)).into_iter().collect();
    let mut written: HashSet<String> = HashSet::new();
    let mut fresh = HashSet::new();
    for (row, row_id) in table.rows.iter().zip(&ids.rows) {
        let data = row_data.ensure_mergeable_map(row_id)?;
        write_marks(&data, PROPERTIES, &row.properties)?;
        write_marks(&data, EXCEPTIONS, &row.exceptions)?;
        write_count(&data, BEFORE, row.before)?;
        write_count(&data, AFTER, row.after)?;
        for cell in &row.cells {
            let Some(key) = ids.cells.get(&cell.node) else {
                continue;
            };
            let entry = cells.ensure_mergeable_map(&key.key())?;
            write_marks(&entry, PROPERTIES, &cell.properties)?;
            if !held.contains(&key.key()) {
                fresh.insert(key.key());
            }
            written.insert(key.key());
        }
    }
    written.extend(covered(table, ids));
    let live_rows: HashSet<&String> = ids.rows.iter().collect();
    let live_columns: HashSet<&String> = ids.columns.iter().collect();
    for key in held {
        let live = CellKey::parse(&key).is_some_and(|cell| {
            live_rows.contains(&cell.row) && live_columns.contains(&cell.column)
        });
        if live && !written.contains(&key) {
            cells.delete(&key)?;
        }
    }
    write_merges(tables, id, table, ids)?;
    Ok(fresh)
}

/// Makes the entry of the cell `key` of the shared table `id` hold the properties of the
/// engine's cell `cell`, and no merge record when the cell spans one slot, if the entry was
/// gone: an entry that went and comes back holds what it held before it went. Gives whether
/// the entry was gone.
pub(crate) fn write_cell_entry(
    tables: &LoroMap,
    id: &str,
    key: &CellKey,
    cell: &EngineCell,
) -> Result<bool, CollabError> {
    let cells = tables
        .ensure_mergeable_map(id)?
        .ensure_mergeable_map(CELLS)?;
    if map_at(&cells, &key.key()).is_some() {
        return Ok(false);
    }
    let entry = cells.ensure_mergeable_map(&key.key())?;
    write_marks(&entry, PROPERTIES, &cell.properties)?;
    if cell.span == 1 && cell.merge == VerticalMerge::None && record_of(&entry).is_some() {
        entry.delete(MERGE)?;
    }
    Ok(true)
}

/// The keys of the slots that the merged cells of the engine's table `table` with the IDs `ids`
/// cover. Their cells stay in the shared table, hidden under the merge, so that they come back
/// with their stories when a merge of another copy that overlaps wins.
fn covered(table: &EngineTable, ids: &TableIds) -> Vec<String> {
    let mut keys = Vec::new();
    for area in engine_areas(table).into_values() {
        for row in ids.rows.iter().skip(area.row).take(area.rows) {
            for column in ids.columns.iter().skip(area.column).take(area.columns) {
                let key = CellKey {
                    row: row.clone(),
                    column: column.clone(),
                };
                keys.push(key.key());
            }
        }
    }
    keys
}

/// Makes the merge records of the shared table `id` give the merges of the engine's table
/// `table` with the IDs `ids`: a merge that the shared table does not resolve as the engine's
/// table holds it takes a new record, whose clock is above every clock of the table, and a cell
/// that spans one slot loses its record.
fn write_merges(
    tables: &LoroMap,
    id: &str,
    table: &EngineTable,
    ids: &TableIds,
) -> Result<(), CollabError> {
    let Some(map) = map_at(tables, id) else {
        return Ok(());
    };
    let cells = map.ensure_mergeable_map(CELLS)?;
    let mut clock = 0;
    for key in keys(Some(&cells)) {
        if let Some(record) = map_at(&cells, &key).as_ref().and_then(record_of) {
            clock = clock.max(record.clock);
        }
    }
    let resolved = shared_table(tables, id);
    for ((row_index, cell_index), area) in engine_areas(table) {
        let Some(cell) = table
            .rows
            .get(row_index)
            .and_then(|row| row.cells.get(cell_index))
        else {
            continue;
        };
        let Some(key) = ids.cells.get(&cell.node) else {
            continue;
        };
        let Some(entry) = map_at(&cells, &key.key()) else {
            continue;
        };
        let merged = area.rows > 1 || area.columns > 1;
        if !merged {
            if record_of(&entry).is_some() {
                entry.delete(MERGE)?;
            }
            continue;
        }
        if resolved
            .as_ref()
            .is_some_and(|shared| area_of(shared, key) == Some(area))
        {
            continue;
        }
        let (Some(last_column), Some(last_row)) = (
            ids.columns.get(area.column + area.columns - 1),
            ids.rows.get(area.row + area.rows - 1),
        ) else {
            continue;
        };
        clock += 1;
        entry.insert(
            MERGE,
            format!("{last_column}{SEPARATOR}{last_row}{SEPARATOR}{clock}"),
        )?;
    }
    Ok(())
}

/// The area that the cell `key` takes in the resolved table `shared`, if it starts a cell there.
fn area_of(shared: &SharedTable, key: &CellKey) -> Option<Area> {
    let row_index = shared.rows.iter().position(|row| row.id == key.row)?;
    let slot = shared
        .rows
        .get(row_index)?
        .slots
        .iter()
        .find(|slot| &slot.key == key && slot.merge != VerticalMerge::Continue)?;
    let rows = 1 + shared
        .rows
        .iter()
        .skip(row_index + 1)
        .take_while(|row| {
            slot.merge == VerticalMerge::Restart
                && row.slots.iter().any(|other| {
                    other.merge == VerticalMerge::Continue
                        && other.start == slot.start
                        && other.span == slot.span
                })
        })
        .count();
    Some(Area {
        row: row_index,
        column: slot.start,
        rows,
        columns: slot.span,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use loro::LoroDoc;

    use super::{CellKey, GONE, Sequence, keys, strings, write_sequence};

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_sequence_keeps_its_removed_ids_in_their_places() {
        let doc = LoroDoc::new();
        let map = doc.get_map("t");
        let list = map.ensure_mergeable_list("columns").unwrap();
        let gone = map.ensure_mergeable_map(GONE).unwrap();
        write_sequence(&list, &gone, &ids(&["a", "b", "c"])).unwrap();
        write_sequence(&list, &gone, &ids(&["a", "x", "c"])).unwrap();
        let all = strings(Some(&list));
        assert_eq!(all, ids(&["a", "x", "b", "c"]));
        let gone_ids: HashSet<String> = keys(Some(&gone)).into_iter().collect();
        let sequence = Sequence::new(&all, &gone_ids);
        assert_eq!(sequence.live, ids(&["a", "x", "c"]));
        assert_eq!(sequence.live_between("a", "c"), [0, 1, 2]);
        assert_eq!(sequence.live_between("b", "b"), Vec::<usize>::new());
        write_sequence(&list, &gone, &ids(&["b", "c"])).unwrap();
        let gone_ids: HashSet<String> = keys(Some(&gone)).into_iter().collect();
        assert_eq!(
            Sequence::new(&strings(Some(&list)), &gone_ids).live,
            ids(&["b", "c"])
        );
    }

    #[test]
    fn a_cell_key_reads_back() {
        let key = CellKey {
            row: "r1".to_owned(),
            column: "c2".to_owned(),
        };
        assert_eq!(CellKey::parse(&key.key()), Some(key));
    }
}
