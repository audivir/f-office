//! Fast single-paragraph read for a plain text edit inside one cell of a body table, avoiding
//! cloning and re-reading every cell of the whole `<w:tbl>` on each keystroke.

use f_office_xml::{CROSS_BLOCK_ELEMENTS, NodeKey, XmlPart};

use super::states::ReadingStates;
use super::{Window, takes_marks};
use crate::Error;
use crate::body::{Block, BufferOnly, Content, Paragraph, Run};
use crate::editable_layout::EditableLayoutEngine;
use crate::ns::{W, XML};
use crate::revisions::WaitingDeletion;
use crate::table::Table;
use crate::transaction::{BlockChange, ChangeSet};

/// One plain paragraph read again inside a cell of a body table.
pub(super) struct TableCellRead {
    pub(super) block: usize,
    pub(super) row: usize,
    pub(super) cell: usize,
    pub(super) para: usize,
    pub(super) paragraph: Paragraph,
}

/// Coordinates of an existing paragraph inside a body [`Table`].
struct CellParagraphPlace {
    row: usize,
    cell: usize,
    para: usize,
}

impl EditableLayoutEngine {
    /// When `changes` edits only a single plain `<w:p>` directly inside a `<w:tc>/<w:tr>/<w:tbl>`
    /// of `window` and neither the table's reading state nor any field/bookmark/revision context
    /// can be affected, reads only that `<w:p>` instead of re-reading the entire `<w:tbl>`.
    pub(super) fn read_table_cell_paragraph(
        &self,
        changes: &ChangeSet,
        window: &Window,
    ) -> Result<Option<TableCellRead>, Error> {
        let Some((block_idx, tbl_key, p_key)) = single_table_paragraph_edit(changes, window) else {
            return Ok(None);
        };
        let Some(Block::Table(old_table)) = self.parsed.body.blocks.get(block_idx) else {
            return Ok(None);
        };
        let part = self.projection.source.main();
        if !direct_cell_paragraph_without_xml_space(part, tbl_key, p_key) {
            return Ok(None);
        }
        let states = self
            .projection
            .windows
            .as_ref()
            .and_then(|windows| windows.states.as_ref());
        if !table_reading_state_quiet(states, tbl_key) {
            return Ok(None);
        }
        let Some(place) = find_cell_paragraph(old_table, part, p_key) else {
            return Ok(None);
        };
        let Some(Block::Paragraph(old_p)) = old_table
            .rows
            .get(place.row)
            .and_then(|row| row.cells.get(place.cell))
            .and_then(|cell| cell.blocks.get(place.para))
        else {
            return Ok(None);
        };
        if !first_cell_mark_unchanged(part, tbl_key, &place, old_p)
            || !is_plain_paragraph(old_p)
            || !is_plain_paragraph_xml(part, p_key)
            || table_has_fields(old_table)
        {
            return Ok(None);
        }
        let doc = part.document_of(p_key).map_err(Error::Xml)?;
        let Some(again) = self.parsed.read_children_again(&self.package, vec![doc])? else {
            return Ok(None);
        };
        if !again.settled || !again.ended.is_empty() || again.blocks.len() != 1 {
            return Ok(None);
        }
        let Some(Block::Paragraph(mut paragraph)) = again.blocks.into_iter().next() else {
            return Ok(None);
        };
        if paragraph.props.has_decimal_tab() != old_p.props.has_decimal_tab()
            || !is_plain_paragraph(&paragraph)
        {
            return Ok(None);
        }
        paragraph.id = old_p.id;
        Ok(Some(TableCellRead {
            block: block_idx,
            row: place.row,
            cell: place.cell,
            para: place.para,
            paragraph,
        }))
    }
}

/// Checks whether `changes` and `window` represent a single-node change inside a single-table
/// window, returning `(block_idx, tbl_key, changed_node)`.
fn single_table_paragraph_edit(
    changes: &ChangeSet,
    window: &Window,
) -> Option<(usize, NodeKey, NodeKey)> {
    let [tbl_key] = window.children.as_slice() else {
        return None;
    };
    if window.blocks.len() != 1 || window.places.len() != 1 {
        return None;
    }
    let [BlockChange::Changed { node: p_key }] = changes.blocks.as_slice() else {
        return None;
    };
    Some((window.blocks.start, *tbl_key, *p_key))
}

/// Verifies that `p_key` is a `<w:p>` directly inside `<w:tc>/<w:tr>/<w:tbl>`, that the cell holds
/// only `<w:tcPr>` and `<w:p>` children (so no sibling bookmark/comment/SDT marks flow into it),
/// and that none of `tbl`/`tr`/`tc` sets `xml:space`.
fn direct_cell_paragraph_without_xml_space(
    part: &XmlPart,
    tbl_key: NodeKey,
    p_key: NodeKey,
) -> bool {
    if !part.is(p_key, W, "p") {
        return false;
    }
    let Some(cell_node) = part.parent(p_key).filter(|key| part.is(*key, W, "tc")) else {
        return false;
    };
    let Some(row_node) = part.parent(cell_node).filter(|key| part.is(*key, W, "tr")) else {
        return false;
    };
    if part.parent(row_node) != Some(tbl_key) {
        return false;
    }
    let no_xml_space = [tbl_key, row_node, cell_node]
        .iter()
        .all(|node| part.attribute(*node, Some(XML), "space").is_none());
    let plain_cell_children = part.children(cell_node).all(|child| {
        part.name(child).is_none() || part.is(child, W, "tcPr") || part.is(child, W, "p")
    });
    no_xml_space && plain_cell_children
}

/// Checks that the table's tree-mode reading state (when present) has no open comments, fields,
/// waiting deletions, or marked tracked/cross-block content.
fn table_reading_state_quiet(states: Option<&ReadingStates>, tbl_key: NodeKey) -> bool {
    let Some(states) = states else {
        return true;
    };
    if states.marked(&[tbl_key]) {
        return false;
    }
    let Some(state) = states.get(tbl_key) else {
        return false;
    };
    let quiet = |s: &super::states::ReadingState| {
        s.comments.is_empty() && s.fields == 0 && s.deleted == WaitingDeletion::default()
    };
    quiet(&state.entry) && quiet(&state.exit)
}

/// Locates `p_key` among the direct paragraph blocks of `table`'s cells.
fn find_cell_paragraph(
    table: &Table,
    part: &XmlPart,
    p_key: NodeKey,
) -> Option<CellParagraphPlace> {
    for (row_at, row) in table.rows.iter().enumerate() {
        for (cell_at, cell) in row.cells.iter().enumerate() {
            for (para_at, block) in cell.blocks.iter().enumerate() {
                if let Block::Paragraph(para) = block
                    && para.source.key(part) == Some(p_key)
                {
                    return Some(CellParagraphPlace {
                        row: row_at,
                        cell: cell_at,
                        para: para_at,
                    });
                }
            }
        }
    }
    None
}

/// Ensures editing the very first paragraph of the first cell cannot flip [`takes_marks`].
fn first_cell_mark_unchanged(
    part: &XmlPart,
    tbl_key: NodeKey,
    place: &CellParagraphPlace,
    old_p: &Paragraph,
) -> bool {
    if (place.row, place.cell, place.para) != (0, 0, 0) {
        return true;
    }
    let had_text = old_p
        .runs
        .iter()
        .any(|run| run.content.iter().any(|c| matches!(c, Content::Text(_))));
    had_text && takes_marks(part, tbl_key)
}

/// Whether a parsed paragraph carries only simple inline text/tab/break runs without links,
/// comments, fields, buffer-only marks, or opening-SDT captures.
fn is_plain_paragraph(paragraph: &Paragraph) -> bool {
    paragraph.props.first_cp_indent.is_none() && paragraph.runs.iter().all(is_plain_run)
}

/// Whether a single parsed run is plain text/tab/line-break content without cross-block state.
fn is_plain_run(run: &Run) -> bool {
    run.links.is_empty()
        && run.comments.is_empty()
        && run.buffer_only == BufferOnly::default()
        && run.format_change.is_none()
        && run.code_format.is_none()
        && run.nested_paragraph.is_none()
        && run
            .content
            .iter()
            .all(|c| matches!(c, Content::Text(_) | Content::Tab | Content::LineBreak))
}

/// Rejects any element in `p_key`'s subtree that requires cross-block, field, revision, hyperlink,
/// drawing, math, alternate-content, or section context.
fn is_plain_paragraph_xml(part: &XmlPart, p_key: NodeKey) -> bool {
    const DISALLOWED_W: &[&str] = &[
        "fldChar",
        "fldSimple",
        "instrText",
        "delInstrText",
        "hyperlink",
        "sdt",
        "sectPr",
        "commentReference",
        "footnoteReference",
        "endnoteReference",
        "pict",
        "drawing",
        "object",
        "txbxContent",
        "subDoc",
    ];
    let mut stack = vec![p_key];
    while let Some(at) = stack.pop() {
        let Some(name) = part.name(at) else {
            continue;
        };
        if name.namespace != Some(W) {
            return false;
        }
        let local = name.local;
        if local == "shapetype"
            || crate::revisions::TRACKED.contains(&local)
            || CROSS_BLOCK_ELEMENTS.contains(&local)
            || DISALLOWED_W.contains(&local)
        {
            return false;
        }
        stack.extend(part.children(at));
    }
    true
}

/// Whether any cell in `table` holds a field whose value (such as a table formula) could depend on
/// another cell's text.
fn table_has_fields(table: &Table) -> bool {
    table.rows.iter().flat_map(|row| &row.cells).any(|cell| {
        cell.blocks.iter().any(|block| match block {
            Block::Paragraph(para) => para.runs.iter().any(|run| {
                run.content.iter().any(|c| {
                    matches!(
                        c,
                        Content::FieldBegin
                            | Content::FieldCode(_)
                            | Content::FieldSeparate
                            | Content::FieldEnd
                            | Content::PageNumber
                            | Content::PageCount
                            | Content::PageRef(_)
                            | Content::NumberRef(_)
                    )
                })
            }),
            Block::Table(inner) => table_has_fields(inner),
        })
    })
}
