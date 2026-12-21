//! Recursive OOXML `<w:tbl>` emitter supporting nested tables (`sprmPItap >= 2`),
//! column widths, horizontal/vertical merges, borders, shading, row heights, and header rows.

use std::fmt::Write as _;

use f_office_xml::escaped;

use crate::emit::{DocModel, EmitState, ParaEntry, emit_paragraph_entry};
use crate::styles::StyleSheet;
use crate::table::{
    BorderDef, CellBorders, CellDef, CellMargins, FloatingTableProps, HorizMerge, TableBorders,
    TableRowProps, TableWidth, VertMerge, ooxml_tbl_jc, ooxml_valign,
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

    let grid_edges = collect_unified_grid_edges(&rows);
    let first_props = rows.first().map(|r| &r.props);
    let leftmost_props = rows
        .iter()
        .filter(|r| !r.props.centers.is_empty())
        .min_by_key(|r| r.props.centers.first().copied().unwrap_or(i16::MAX))
        .map(|r| &r.props)
        .or(first_props);
    xml.push_str("<w:tbl>");
    emit_tbl_pr(
        xml,
        first_props,
        leftmost_props,
        grid_edges.first().copied(),
        &doc.styles,
    );
    emit_tbl_grid(xml, &rows, &grid_edges);
    let all_auto = first_props
        .is_some_and(|p| p.autofit == Some(true) && p.width.is_none_or(|w| w.kind == "auto"))
        && !rows.is_empty()
        && rows.iter().all(|r| {
            !r.props.cells.is_empty()
                && r.props
                    .cells
                    .iter()
                    .all(|c| c.pref_width.is_some_and(|w| w.kind == "auto"))
        });
    let prev_suppress_frame = state.suppress_frame_pr;
    if first_props.is_some_and(|p| p.floating.is_active()) {
        state.suppress_frame_pr = true;
    }
    for row in &rows {
        emit_row(
            xml,
            doc,
            row,
            first_props,
            &grid_edges,
            (depth, in_main_story, all_auto),
            state,
        );
    }
    state.suppress_frame_pr = prev_suppress_frame;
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

/// Emits `<w:tblPr>` for a table style definition (`<w:style w:type="table">`).
pub(crate) fn emit_style_tbl_pr(xml: &mut String, p: &TableRowProps) {
    let mut inner = String::new();
    if let Some(ind) = p.tbl_ind {
        let _ = write!(inner, "<w:tblInd w:w=\"{ind}\" w:type=\"dxa\"/>");
    }
    if let Some(ref borders) = p.borders {
        emit_table_borders(&mut inner, borders);
    }
    if let Some(ref shd) = p.shading {
        let _ = write!(
            inner,
            "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>",
            shd.fill
        );
    }
    emit_table_cell_margins(&mut inner, p);
    if !inner.is_empty() {
        xml.push_str("<w:tblPr>");
        xml.push_str(&inner);
        xml.push_str("</w:tblPr>");
    }
}

fn emit_tbl_pr(
    xml: &mut String,
    first: Option<&TableRowProps>,
    leftmost: Option<&TableRowProps>,
    grid_left: Option<i16>,
    styles: &StyleSheet,
) {
    xml.push_str("<w:tblPr>");
    if let Some(p) = first {
        emit_tbl_pr_head(xml, p, styles);
        emit_tbl_ind(xml, p, leftmost.unwrap_or(p), grid_left);
        if let Some(ref borders) = p.borders {
            emit_table_borders(xml, borders);
        }
        if let Some(ref shd) = p.shading {
            let _ = write!(
                xml,
                "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>",
                shd.fill
            );
        }
        let layout_mode = if p.autofit == Some(true) {
            "autofit"
        } else {
            "fixed"
        };
        let _ = write!(xml, "<w:tblLayout w:type=\"{layout_mode}\"/>");
        emit_table_cell_margins(xml, p);
    }
    xml.push_str("</w:tblPr>");
}

fn emit_tbl_pr_head(xml: &mut String, p: &TableRowProps, styles: &StyleSheet) {
    if let Some(istd) = p.istd
        && let Some(id) = styles.style_id(istd)
    {
        let _ = write!(xml, "<w:tblStyle w:val=\"{}\"/>", escaped(&id));
    }
    if p.floating.is_active() {
        emit_tblp_pr(xml, &p.floating);
    }
    if p.bidi() {
        xml.push_str("<w:bidiVisual/>");
    }
    if let Some(w) = p.width {
        let _ = write!(xml, "<w:tblW w:w=\"{}\" w:type=\"{}\"/>", w.w, w.kind);
    }
    if let Some(jc) = p.jc.and_then(ooxml_tbl_jc) {
        let _ = write!(xml, "<w:jc w:val=\"{jc}\"/>");
    }
    if let Some(sp) = p.cell_spacing {
        let _ = write!(xml, "<w:tblCellSpacing w:w=\"{sp}\" w:type=\"dxa\"/>");
    }
}

fn emit_tbl_ind(
    xml: &mut String,
    first: &TableRowProps,
    leftmost: &TableRowProps,
    grid_left: Option<i16>,
) {
    if first.jc.unwrap_or(0) != 0 {
        return;
    }
    if let Some(ind) = leftmost.tbl_ind.or(first.tbl_ind) {
        let _ = write!(xml, "<w:tblInd w:w=\"{ind}\" w:type=\"dxa\"/>");
        return;
    }
    // Fallback when `sprmTTableIndent` (`0xF661`) is absent: `centers[0]` is the left border edge,
    // so adding the first cell's effective left margin yields OOXML `<w:tblInd>`.
    let gap_half = leftmost.dxa_gap_half.unwrap_or(108);
    let left_margin = leftmost
        .cells
        .first()
        .and_then(|c| c.margins.left)
        .or(leftmost.cell_margins.left)
        .map_or(gap_half, |m| i16::try_from(m).unwrap_or(gap_half));
    if let Some(raw_left) = leftmost.dxa_left.or(grid_left).or(leftmost.left_edge) {
        let ind = raw_left.saturating_add(left_margin);
        let _ = write!(xml, "<w:tblInd w:w=\"{ind}\" w:type=\"dxa\"/>");
    }
}

fn emit_tblp_pr(xml: &mut String, f: &FloatingTableProps) {
    xml.push_str("<w:tblpPr");
    if let Some(v) = f.left_from_text {
        let _ = write!(xml, " w:leftFromText=\"{v}\"");
    }
    if let Some(v) = f.right_from_text {
        let _ = write!(xml, " w:rightFromText=\"{v}\"");
    }
    if let Some(v) = f.top_from_text {
        let _ = write!(xml, " w:topFromText=\"{v}\"");
    }
    if let Some(v) = f.bottom_from_text {
        let _ = write!(xml, " w:bottomFromText=\"{v}\"");
    }
    emit_tblp_anchors(xml, f);
    xml.push_str("/>");
}

fn emit_tblp_anchors(xml: &mut String, f: &FloatingTableProps) {
    if let Some(pc) = f.pc {
        let h_anchor = match (pc >> 6) & 0x03 {
            0 => "text",
            1 => "margin",
            _ => "page",
        };
        let v_anchor = match (pc >> 4) & 0x03 {
            0 => "margin",
            1 => "page",
            _ => "text",
        };
        let _ = write!(
            xml,
            " w:vertAnchor=\"{v_anchor}\" w:horzAnchor=\"{h_anchor}\""
        );
    }
    if let Some(x) = f.dxa_abs {
        emit_tblp_coord(
            xml,
            "tblpX",
            x,
            &[
                (0, "left"),
                (-4, "center"),
                (-8, "right"),
                (-12, "inside"),
                (-16, "outside"),
            ],
        );
    }
    if let Some(y) = f.dya_abs {
        emit_tblp_coord(
            xml,
            "tblpY",
            y,
            &[
                (-4, "top"),
                (-8, "center"),
                (-12, "bottom"),
                (-16, "inside"),
                (-20, "outside"),
            ],
        );
    }
}

fn emit_tblp_coord(xml: &mut String, attr: &str, raw: i16, specials: &[(i16, &str)]) {
    if let Some(&(_, align)) = specials.iter().find(|&&(code, _)| code == raw) {
        let _ = write!(xml, " w:{attr}Spec=\"{align}\"");
    } else if raw > 0 {
        let _ = write!(xml, " w:{attr}=\"{}\"", raw - 1);
    } else {
        let _ = write!(xml, " w:{attr}=\"{raw}\"");
    }
}

fn effective_table_cell_margins(p: &TableRowProps) -> CellMargins {
    let default_lr = p
        .dxa_gap_half
        .map(|g| u16::try_from(g.max(0)).unwrap_or(108));
    CellMargins {
        top: p.cell_margins.top,
        left: p.cell_margins.left.or(default_lr),
        bottom: p.cell_margins.bottom,
        right: p.cell_margins.right.or(default_lr),
    }
}

fn emit_table_cell_margins(xml: &mut String, p: &TableRowProps) {
    let m = effective_table_cell_margins(p);
    emit_margins_element(xml, "w:tblCellMar", &m);
}

fn emit_tbl_pr_ex(xml: &mut String, row: &TableRowProps, base: &TableRowProps) {
    let mut inner = String::new();
    if row.jc != base.jc {
        let jc = row.jc.and_then(ooxml_tbl_jc).unwrap_or("left");
        let _ = write!(inner, "<w:jc w:val=\"{jc}\"/>");
    }
    if row.cell_spacing != base.cell_spacing {
        let sp = row.cell_spacing.unwrap_or(0);
        let _ = write!(inner, "<w:tblCellSpacing w:w=\"{sp}\" w:type=\"dxa\"/>");
    }
    if row.borders != base.borders {
        emit_table_borders_diff(&mut inner, row.borders.as_ref(), base.borders.as_ref());
    }
    if row.shading != base.shading {
        let fill = row.shading.as_ref().map_or("auto", |s| s.fill.as_str());
        let _ = write!(
            inner,
            "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{fill}\"/>"
        );
    }
    let row_m = effective_table_cell_margins(row);
    let base_m = effective_table_cell_margins(base);
    if row_m != base_m {
        let resolved = CellMargins {
            top: row_m.top.or_else(|| base_m.top.map(|_| 0)),
            left: row_m.left.or_else(|| base_m.left.map(|_| 108)),
            bottom: row_m.bottom.or_else(|| base_m.bottom.map(|_| 0)),
            right: row_m.right.or_else(|| base_m.right.map(|_| 108)),
        };
        emit_margins_element(&mut inner, "w:tblCellMar", &resolved);
    }
    if !inner.is_empty() {
        xml.push_str("<w:tblPrEx>");
        xml.push_str(&inner);
        xml.push_str("</w:tblPrEx>");
    }
}

fn emit_table_borders_diff(
    xml: &mut String,
    row: Option<&TableBorders>,
    base: Option<&TableBorders>,
) {
    let mut inner = String::new();
    let emit_side = |out: &mut String, tag: &str, r: Option<&BorderDef>, b: Option<&BorderDef>| {
        if let Some(border) = r {
            emit_border(out, tag, Some(border));
        } else if b.is_some() {
            let _ = write!(
                out,
                "<{tag} w:val=\"none\" w:sz=\"0\" w:space=\"0\" w:color=\"auto\"/>"
            );
        }
    };
    emit_side(
        &mut inner,
        "w:top",
        row.and_then(|x| x.top.as_ref()),
        base.and_then(|x| x.top.as_ref()),
    );
    emit_side(
        &mut inner,
        "w:left",
        row.and_then(|x| x.left.as_ref()),
        base.and_then(|x| x.left.as_ref()),
    );
    emit_side(
        &mut inner,
        "w:bottom",
        row.and_then(|x| x.bottom.as_ref()),
        base.and_then(|x| x.bottom.as_ref()),
    );
    emit_side(
        &mut inner,
        "w:right",
        row.and_then(|x| x.right.as_ref()),
        base.and_then(|x| x.right.as_ref()),
    );
    emit_side(
        &mut inner,
        "w:insideH",
        row.and_then(|x| x.inside_h.as_ref()),
        base.and_then(|x| x.inside_h.as_ref()),
    );
    emit_side(
        &mut inner,
        "w:insideV",
        row.and_then(|x| x.inside_v.as_ref()),
        base.and_then(|x| x.inside_v.as_ref()),
    );
    if !inner.is_empty() {
        xml.push_str("<w:tblBorders>");
        xml.push_str(&inner);
        xml.push_str("</w:tblBorders>");
    }
}

fn emit_margins_element(xml: &mut String, tag: &str, m: &CellMargins) {
    if m.is_empty() {
        return;
    }
    let _ = write!(xml, "<{tag}>");
    if let Some(v) = m.top {
        let _ = write!(xml, "<w:top w:w=\"{v}\" w:type=\"dxa\"/>");
    }
    if let Some(v) = m.left {
        let _ = write!(xml, "<w:left w:w=\"{v}\" w:type=\"dxa\"/>");
    }
    if let Some(v) = m.bottom {
        let _ = write!(xml, "<w:bottom w:w=\"{v}\" w:type=\"dxa\"/>");
    }
    if let Some(v) = m.right {
        let _ = write!(xml, "<w:right w:w=\"{v}\" w:type=\"dxa\"/>");
    }
    let _ = write!(xml, "</{tag}>");
}

fn is_valid_centers(cs: &[i16]) -> bool {
    cs.len() >= 2 && cs.windows(2).all(|w| matches!(w, [a, b] if b >= a))
}

fn collect_unified_grid_edges(rows: &[BuiltRow<'_>]) -> Vec<i16> {
    let mut edges = Vec::new();
    for row in rows {
        if is_valid_centers(&row.props.centers) {
            edges.extend_from_slice(&row.props.centers);
        }
    }
    edges.sort_unstable();
    edges.dedup();
    edges
}

fn emit_tbl_grid(xml: &mut String, rows: &[BuiltRow<'_>], grid_edges: &[i16]) {
    let widths: Vec<u16> = if grid_edges.len() >= 2 {
        grid_edges
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(u16::try_from(b.saturating_sub(*a).max(1)).unwrap_or(1440)),
                _ => None,
            })
            .collect()
    } else {
        collect_grid_widths(rows)
    };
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

struct RowGridBounds {
    grid_before: usize,
    w_before: Option<TableWidth>,
    grid_after: usize,
    w_after: Option<TableWidth>,
}

fn fallback_row_bounds(props: &TableRowProps) -> RowGridBounds {
    RowGridBounds {
        grid_before: 0,
        w_before: props.width_before.filter(|w| w.w > 0),
        grid_after: 0,
        w_after: props.width_after.filter(|w| w.w > 0),
    }
}

fn compute_row_grid_bounds(props: &TableRowProps, grid_edges: &[i16]) -> RowGridBounds {
    let (Some(&grid_left), Some(&grid_right)) = (grid_edges.first(), grid_edges.last()) else {
        return fallback_row_bounds(props);
    };
    let (Some(&first_edge), Some(&last_edge)) = (props.centers.first(), props.centers.last())
    else {
        return fallback_row_bounds(props);
    };
    if grid_edges.len() < 2 || !is_valid_centers(&props.centers) {
        return fallback_row_bounds(props);
    }
    let grid_before = grid_edges.binary_search(&first_edge).unwrap_or(0);
    let w_before = edge_width_or(grid_before, first_edge, grid_left, props.width_before);
    let total_cols = grid_edges.len() - 1;
    let last_col = grid_edges.binary_search(&last_edge).unwrap_or(total_cols);
    let grid_after = total_cols.saturating_sub(last_col);
    let w_after = edge_width_or(grid_after, grid_right, last_edge, props.width_after);
    RowGridBounds {
        grid_before,
        w_before,
        grid_after,
        w_after,
    }
}

fn edge_width_or(
    count: usize,
    hi: i16,
    lo: i16,
    fallback: Option<TableWidth>,
) -> Option<TableWidth> {
    if count > 0 {
        let diff = u16::try_from(hi.saturating_sub(lo).max(0)).unwrap_or(0);
        (diff > 0).then_some(TableWidth {
            w: diff,
            kind: "dxa",
        })
    } else {
        fallback.filter(|w| w.w > 0)
    }
}

fn emit_row(
    xml: &mut String,
    doc: &DocModel,
    row: &BuiltRow<'_>,
    base_props: Option<&TableRowProps>,
    grid_edges: &[i16],
    (depth, in_main_story, auto_table): (u32, bool, bool),
    state: &mut EmitState,
) {
    xml.push_str("<w:tr>");
    if let Some(base) = base_props {
        emit_tbl_pr_ex(xml, &row.props, base);
    }
    let bounds = compute_row_grid_bounds(&row.props, grid_edges);
    emit_tr_pr(xml, &row.props, &bounds);

    let cell_defs = &row.props.cells;
    let total = row.cells.len().max(cell_defs.len());
    let mut i = 0usize;
    while i < total {
        let def = cell_defs.get(i);
        if def.is_some_and(|d| d.horiz_merge == HorizMerge::Continue) {
            i += 1;
            continue;
        }
        let merge_span = count_horizontal_span(cell_defs, i);
        let grid_span = compute_cell_grid_span(&row.props.centers, grid_edges, i, merge_span);
        let width_sum = sum_span_width(cell_defs, i, merge_span);
        let cell_paras = row.cells.get(i).copied().unwrap_or(&[]);
        emit_cell(
            xml,
            doc,
            cell_paras,
            def,
            (grid_span, width_sum, auto_table),
            (depth, in_main_story),
            state,
        );
        i += merge_span;
    }
    xml.push_str("</w:tr>");
}

fn compute_cell_grid_span(
    centers: &[i16],
    grid_edges: &[i16],
    start: usize,
    merge_span: usize,
) -> usize {
    if grid_edges.len() >= 2
        && let (Some(c0), Some(c1)) = (centers.get(start), centers.get(start + merge_span))
        && let (Ok(g0), Ok(g1)) = (grid_edges.binary_search(c0), grid_edges.binary_search(c1))
        && g1 > g0
    {
        return g1 - g0;
    }
    merge_span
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

fn emit_tr_pr(xml: &mut String, props: &TableRowProps, bounds: &RowGridBounds) {
    let has_bounds = bounds.grid_before > 0
        || bounds.w_before.is_some()
        || bounds.grid_after > 0
        || bounds.w_after.is_some();
    if !props.cant_split() && !props.header() && props.dya_row_height.is_none() && !has_bounds {
        return;
    }
    xml.push_str("<w:trPr>");
    emit_tr_pr_bounds(xml, bounds);
    if props.cant_split() {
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
    if props.header() {
        xml.push_str("<w:tblHeader/>");
    }
    xml.push_str("</w:trPr>");
}

fn emit_tr_pr_bounds(xml: &mut String, bounds: &RowGridBounds) {
    if bounds.grid_before > 0 {
        let _ = write!(xml, "<w:gridBefore w:val=\"{}\"/>", bounds.grid_before);
    }
    if let Some(w) = bounds.w_before {
        let _ = write!(xml, "<w:wBefore w:w=\"{}\" w:type=\"{}\"/>", w.w, w.kind);
    }
    if bounds.grid_after > 0 {
        let _ = write!(xml, "<w:gridAfter w:val=\"{}\"/>", bounds.grid_after);
    }
    if let Some(w) = bounds.w_after {
        let _ = write!(xml, "<w:wAfter w:w=\"{}\" w:type=\"{}\"/>", w.w, w.kind);
    }
}

fn emit_cell(
    xml: &mut String,
    doc: &DocModel,
    cell_paras: &[ParaEntry<'_>],
    def: Option<&CellDef>,
    (span, width, auto_table): (usize, Option<u32>, bool),
    (depth, in_main_story): (u32, bool),
    state: &mut EmitState,
) {
    xml.push_str("<w:tc>");
    emit_tc_pr(xml, def, span, width, auto_table);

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

fn emit_tc_pr(
    xml: &mut String,
    def: Option<&CellDef>,
    span: usize,
    width: Option<u32>,
    auto_table: bool,
) {
    let mut inner = String::new();
    let pref = def
        .and_then(|d| d.pref_width)
        .filter(|pw| pw.kind != "auto" || auto_table);
    if span == 1
        && let Some(pw) = pref
    {
        let _ = write!(inner, "<w:tcW w:w=\"{}\" w:type=\"{}\"/>", pw.w, pw.kind);
    } else if let Some(w) = width {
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
    if d.no_wrap {
        inner.push_str("<w:noWrap/>");
    }
    emit_margins_element(inner, "w:tcMar", &d.margins);
    if let Some(dir) = d.text_dir {
        let _ = write!(inner, "<w:textDirection w:val=\"{dir}\"/>");
    }
    if d.fit_text {
        inner.push_str("<w:tcFitText/>");
    }
    if let Some(va) = ooxml_valign(d.vert_align) {
        let _ = write!(inner, "<w:vAlign w:val=\"{va}\"/>");
    }
    if d.hide_mark {
        inner.push_str("<w:hideMark/>");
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

pub(crate) fn emit_border(xml: &mut String, tag: &str, border: Option<&BorderDef>) {
    if let Some(b) = border {
        let _ = write!(
            xml,
            "<{tag} w:val=\"{}\" w:sz=\"{}\" w:space=\"{}\" w:color=\"{}\"/>",
            b.val, b.sz, b.space, b.color
        );
    }
}
