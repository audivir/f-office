//! Recursive OOXML `<w:tbl>` emitter supporting nested tables (`sprmPItap >= 2`),
//! column widths, horizontal/vertical merges, borders, shading, row heights, and header rows.

use std::fmt::Write as _;

use crate::emit::{DocModel, EmitState, ParaEntry, emit_paragraph_entry};
use crate::table::{
    BorderDef, CellBorders, CellDef, HorizMerge, TableBorders, TableRowProps, VertMerge,
    ooxml_tbl_jc, ooxml_valign,
};

/// Emits a contiguous sequence of paragraphs at table depth `>= depth` as `<w:tbl>...</w:tbl>`.
/// Returns the next paragraph index after this table.
pub(crate) fn emit_table_at_depth(
    xml: &mut String,
    doc: &DocModel,
    paras: &[ParaEntry<'_>],
    start: usize,
    depth: u32,
    state: &mut EmitState,
    in_main_story: bool,
) -> usize {
    let mut end = start;
    while let Some(p) = paras.get(end) {
        if p.props.table_depth() < depth {
            break;
        }
        end += 1;
    }
    let slice = paras.get(start..end).unwrap_or(&[]);
    let rows = split_table_rows(slice, depth);
    if rows.is_empty() {
        return end;
    }

    let first_props = rows.first().map(|r| &r.props);
    xml.push_str("<w:tbl>");
    emit_tbl_pr(xml, first_props);
    emit_tbl_grid(xml, &rows);
    for row in &rows {
        emit_row(xml, doc, row, depth, state, in_main_story);
    }
    xml.push_str("</w:tbl>");
    end
}

struct BuiltRow<'a> {
    props: TableRowProps,
    cells: Vec<&'a [ParaEntry<'a>]>,
}

fn split_table_rows<'a>(paras: &'a [ParaEntry<'a>], depth: u32) -> Vec<BuiltRow<'a>> {
    let mut rows = Vec::new();
    let mut cells: Vec<&'a [ParaEntry<'a>]> = Vec::new();
    let mut cell_start = 0usize;

    for (idx, para) in paras.iter().enumerate() {
        let p_depth = para.props.table_depth();
        if p_depth > depth {
            continue;
        }
        let is_row_end =
            (depth == 1 && para.props.is_ttp()) || (depth >= 2 && para.props.is_inner_ttp());
        let is_cell_end = (depth == 1 && para.is_cell_mark)
            || (depth >= 2 && para.props.is_inner_cell() && !is_row_end);

        if is_row_end {
            let props = TableRowProps::from_grpprl(&para.raw_grpprl);
            rows.push(BuiltRow {
                props,
                cells: std::mem::take(&mut cells),
            });
            cell_start = idx + 1;
        } else if is_cell_end {
            cells.push(paras.get(cell_start..=idx).unwrap_or(&[]));
            cell_start = idx + 1;
        }
    }

    if !cells.is_empty() {
        rows.push(BuiltRow {
            props: TableRowProps::default(),
            cells,
        });
    }
    rows
}

fn emit_tbl_pr(xml: &mut String, first: Option<&TableRowProps>) {
    xml.push_str("<w:tblPr>");
    if let Some(p) = first {
        if let Some(w) = p.width {
            let _ = write!(xml, "<w:tblW w:w=\"{}\" w:type=\"{}\"/>", w.w, w.kind);
        }
        if let Some(jc) = p.jc.and_then(ooxml_tbl_jc) {
            let _ = write!(xml, "<w:jc w:val=\"{jc}\"/>");
        }
        // In [MS-DOC], `centers[0]` is the left border edge; adding the cell's left margin
        // (`sprmTCellPaddingDefault` left if set, else `dxaGapHalf`, default 108 twips) yields
        // OOXML's `<w:tblInd>` (first-cell text start in compatibilityMode 11). Always emit
        // `<w:tblInd>` (including `0`) for left-aligned tables so mode 11 aligns text rather than
        // the grid edge to the margin.
        let gap_half = p.dxa_gap_half.unwrap_or(108);
        let left_margin = p
            .cell_margins
            .left
            .map_or(gap_half, |m| i16::try_from(m).unwrap_or(gap_half));
        if p.jc.unwrap_or(0) == 0
            && let Some(raw_left) = p.dxa_left.or(p.left_edge)
        {
            let ind = raw_left.saturating_add(left_margin);
            let _ = write!(xml, "<w:tblInd w:w=\"{ind}\" w:type=\"dxa\"/>");
        }
        if let Some(ref borders) = p.borders {
            emit_table_borders(xml, borders);
        }
        if let Some(autofit) = p.autofit {
            let mode = if autofit { "autofit" } else { "fixed" };
            let _ = write!(xml, "<w:tblLayout w:type=\"{mode}\"/>");
        }
        emit_table_cell_margins(xml, p);
    }
    xml.push_str("</w:tblPr>");
}

fn emit_table_cell_margins(xml: &mut String, p: &TableRowProps) {
    let default_lr = p
        .dxa_gap_half
        .map(|g| u16::try_from(g.max(0)).unwrap_or(108));
    let top = p.cell_margins.top;
    let left = p.cell_margins.left.or(default_lr);
    let bottom = p.cell_margins.bottom;
    let right = p.cell_margins.right.or(default_lr);
    if top.is_none() && left.is_none() && bottom.is_none() && right.is_none() {
        return;
    }
    xml.push_str("<w:tblCellMar>");
    if let Some(v) = top {
        let _ = write!(xml, "<w:top w:w=\"{v}\" w:type=\"dxa\"/>");
    }
    if let Some(v) = left {
        let _ = write!(xml, "<w:left w:w=\"{v}\" w:type=\"dxa\"/>");
    }
    if let Some(v) = bottom {
        let _ = write!(xml, "<w:bottom w:w=\"{v}\" w:type=\"dxa\"/>");
    }
    if let Some(v) = right {
        let _ = write!(xml, "<w:right w:w=\"{v}\" w:type=\"dxa\"/>");
    }
    xml.push_str("</w:tblCellMar>");
}

fn emit_tbl_grid(xml: &mut String, rows: &[BuiltRow<'_>]) {
    let widths = collect_grid_widths(rows);
    xml.push_str("<w:tblGrid>");
    for w in widths {
        let _ = write!(xml, "<w:gridCol w:w=\"{w}\"/>");
    }
    xml.push_str("</w:tblGrid>");
}

fn collect_grid_widths(rows: &[BuiltRow<'_>]) -> Vec<u16> {
    let best = rows
        .iter()
        .max_by_key(|r| r.props.cells.len())
        .map(|r| &r.props.cells);
    if let Some(cells) = best
        && !cells.is_empty()
    {
        return cells
            .iter()
            .map(|c| u16::try_from(c.width.max(120)).unwrap_or(1440))
            .collect();
    }
    let cols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(1).max(1);
    vec![2400; cols]
}

fn emit_row(
    xml: &mut String,
    doc: &DocModel,
    row: &BuiltRow<'_>,
    depth: u32,
    state: &mut EmitState,
    in_main_story: bool,
) {
    xml.push_str("<w:tr>");
    emit_tr_pr(xml, &row.props);

    let cell_defs = &row.props.cells;
    let total = row.cells.len().max(cell_defs.len());
    let mut i = 0usize;
    while i < total {
        let def = cell_defs.get(i);
        if def.is_some_and(|d| d.horiz_merge == HorizMerge::Continue) {
            i += 1;
            continue;
        }
        let span = count_horizontal_span(cell_defs, i);
        let width_sum = sum_span_width(cell_defs, i, span);
        let cell_paras = row.cells.get(i).copied().unwrap_or(&[]);
        emit_cell(
            xml,
            doc,
            cell_paras,
            def,
            (span, width_sum),
            (depth, in_main_story),
            state,
        );
        i += span;
    }
    xml.push_str("</w:tr>");
}

fn count_horizontal_span(defs: &[CellDef], start: usize) -> usize {
    if !defs
        .get(start)
        .is_some_and(|d| d.horiz_merge == HorizMerge::First)
    {
        return 1;
    }
    let mut span = 1usize;
    while let Some(next) = defs.get(start + span) {
        if next.horiz_merge == HorizMerge::Continue {
            span += 1;
        } else {
            break;
        }
    }
    span
}

fn sum_span_width(defs: &[CellDef], start: usize, span: usize) -> Option<u32> {
    let mut total = 0u32;
    let mut any = false;
    for j in start..(start + span) {
        if let Some(d) = defs.get(j)
            && d.width > 0
        {
            total += u32::try_from(d.width).unwrap_or(0);
            any = true;
        }
    }
    any.then_some(total)
}

fn emit_tr_pr(xml: &mut String, props: &TableRowProps) {
    if !props.cant_split && !props.header && props.dya_row_height.is_none() {
        return;
    }
    xml.push_str("<w:trPr>");
    if props.cant_split {
        xml.push_str("<w:cantSplit/>");
    }
    if let Some(h) = props.dya_row_height
        && h != 0
    {
        let (val, rule) = if h < 0 {
            (h.unsigned_abs(), "exact")
        } else {
            (h.unsigned_abs(), "atLeast")
        };
        let _ = write!(xml, "<w:trHeight w:val=\"{val}\" w:hRule=\"{rule}\"/>");
    }
    if props.header {
        xml.push_str("<w:tblHeader/>");
    }
    xml.push_str("</w:trPr>");
}

fn emit_cell(
    xml: &mut String,
    doc: &DocModel,
    cell_paras: &[ParaEntry<'_>],
    def: Option<&CellDef>,
    (span, width): (usize, Option<u32>),
    (depth, in_main_story): (u32, bool),
    state: &mut EmitState,
) {
    xml.push_str("<w:tc>");
    emit_tc_pr(xml, def, span, width);

    let mut idx = 0usize;
    let mut ended_with_para = false;
    while idx < cell_paras.len() {
        let Some(p) = cell_paras.get(idx) else {
            break;
        };
        if p.props.table_depth() > depth {
            idx = emit_table_at_depth(xml, doc, cell_paras, idx, depth + 1, state, in_main_story);
            ended_with_para = false;
        } else {
            emit_paragraph_entry(xml, doc, p, state, in_main_story);
            ended_with_para = true;
            idx += 1;
        }
    }
    // ECMA-376 requires every <w:tc> to end with a <w:p> element.
    if !ended_with_para {
        xml.push_str("<w:p/>");
    }
    xml.push_str("</w:tc>");
}

fn emit_tc_pr(xml: &mut String, def: Option<&CellDef>, span: usize, width: Option<u32>) {
    let mut inner = String::new();
    if let Some(w) = width {
        let _ = write!(inner, "<w:tcW w:w=\"{w}\" w:type=\"dxa\"/>");
    }
    if span > 1 {
        let _ = write!(inner, "<w:gridSpan w:val=\"{span}\"/>");
    }
    if let Some(d) = def {
        emit_tc_def_props(&mut inner, d);
    }
    if !inner.is_empty() {
        xml.push_str("<w:tcPr>");
        xml.push_str(&inner);
        xml.push_str("</w:tcPr>");
    }
}

fn emit_tc_def_props(inner: &mut String, d: &CellDef) {
    match d.vert_merge {
        VertMerge::Restart => inner.push_str("<w:vMerge w:val=\"restart\"/>"),
        VertMerge::Continue => inner.push_str("<w:vMerge/>"),
        VertMerge::None => {}
    }
    emit_cell_borders(inner, &d.borders);
    if let Some(ref shd) = d.shading {
        let _ = write!(
            inner,
            "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>",
            shd.fill
        );
    }
    if let Some(va) = ooxml_valign(d.vert_align) {
        let _ = write!(inner, "<w:vAlign w:val=\"{va}\"/>");
    }
}

fn emit_table_borders(xml: &mut String, b: &TableBorders) {
    let mut inner = String::new();
    emit_border(&mut inner, "w:top", b.top.as_ref());
    emit_border(&mut inner, "w:left", b.left.as_ref());
    emit_border(&mut inner, "w:bottom", b.bottom.as_ref());
    emit_border(&mut inner, "w:right", b.right.as_ref());
    emit_border(&mut inner, "w:insideH", b.inside_h.as_ref());
    emit_border(&mut inner, "w:insideV", b.inside_v.as_ref());
    if !inner.is_empty() {
        xml.push_str("<w:tblBorders>");
        xml.push_str(&inner);
        xml.push_str("</w:tblBorders>");
    }
}

fn emit_cell_borders(xml: &mut String, b: &CellBorders) {
    let mut inner = String::new();
    emit_border(&mut inner, "w:top", b.top.as_ref());
    emit_border(&mut inner, "w:left", b.left.as_ref());
    emit_border(&mut inner, "w:bottom", b.bottom.as_ref());
    emit_border(&mut inner, "w:right", b.right.as_ref());
    if !inner.is_empty() {
        xml.push_str("<w:tcBorders>");
        xml.push_str(&inner);
        xml.push_str("</w:tcBorders>");
    }
}

fn emit_border(xml: &mut String, tag: &str, border: Option<&BorderDef>) {
    if let Some(b) = border {
        let _ = write!(
            xml,
            "<{tag} w:val=\"{}\" w:sz=\"{}\" w:space=\"{}\" w:color=\"{}\"/>",
            b.val, b.sz, b.space, b.color
        );
    }
}
