//! `[MS-DOC]` Table properties (`TAPX`, section 2.6.5) and nested table structure grouping.

use crate::bytes::{read_i16, read_u8, read_u16, read_u32, set_bit_flag};
use crate::sprm::{Sprm, iter_sprms};

/// Legacy 16-color palette for `Brc80` / `Shd80` (`[MS-DOC]` section 2.9.115).
const ICO_HEX: [&str; 17] = [
    "auto", "000000", "0000FF", "00FFFF", "00FF00", "FF00FF", "FF0000", "FFFF00", "FFFFFF",
    "000080", "008080", "008000", "800080", "800000", "808000", "808080", "C0C0C0",
];

/// Decoded `[MS-DOC]` border (`Brc80` 4-byte or `Brc` 8-byte, section 2.9.17 / 2.9.18).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BorderDef {
    pub(crate) val: &'static str,
    pub(crate) sz: u8,
    pub(crate) space: u8,
    pub(crate) color: String,
}

impl BorderDef {
    /// Explicit `w:val="nil"` border (`Brc80Nil` / `BrcNil`), suppressing lower-level borders.
    pub(crate) fn nil() -> Self {
        Self {
            val: "nil",
            sz: 0,
            space: 0,
            color: "auto".to_owned(),
        }
    }
}

/// Six-edge table border set (`top`, `left`, `bottom`, `right`, `insideH`, `insideV`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TableBorders {
    pub(crate) top: Option<BorderDef>,
    pub(crate) left: Option<BorderDef>,
    pub(crate) bottom: Option<BorderDef>,
    pub(crate) right: Option<BorderDef>,
    pub(crate) inside_h: Option<BorderDef>,
    pub(crate) inside_v: Option<BorderDef>,
}

/// Four-edge cell border set (`top`, `left`, `bottom`, `right`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CellBorders {
    pub(crate) top: Option<BorderDef>,
    pub(crate) left: Option<BorderDef>,
    pub(crate) bottom: Option<BorderDef>,
    pub(crate) right: Option<BorderDef>,
}

/// Decoded cell, paragraph, or run shading (`Shd80` or `Shd`, section 2.9.245 / 2.9.246).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShadingDef {
    pub(crate) val: &'static str,
    pub(crate) color: String,
    pub(crate) fill: String,
}

impl ShadingDef {
    pub(crate) fn emit_xml(&self, xml: &mut String) {
        let _ = std::fmt::Write::write_fmt(
            xml,
            format_args!(
                "<w:shd w:val=\"{}\" w:color=\"{}\" w:fill=\"{}\"/>",
                self.val, self.color, self.fill
            ),
        );
    }
}

/// Horizontal merge state from `TCGRF.horzMerge` (`[MS-DOC]` section 2.9.298).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HorizMerge {
    #[default]
    None,
    /// First cell of a horizontal merge (`horzMerge == 1`).
    First,
    /// Subsequent cell merged into the preceding cell (`horzMerge == 2 || 3`).
    Continue,
}

/// Vertical merge state from `TCGRF.vertMerge` (`[MS-DOC]` section 2.9.298).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum VertMerge {
    #[default]
    None,
    /// First cell of a vertical merge (`vertMerge == 3`).
    Restart,
    /// Continuation of a vertical merge (`vertMerge == 1`).
    Continue,
}

/// Decoded single cell descriptor from `sprmTDefTable` (`TC80`, section 2.9.297).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CellDef {
    /// Cell width in twips (`rgdxaCenter[i+1] - rgdxaCenter[i]`).
    pub(crate) width: i16,
    pub(crate) horiz_merge: HorizMerge,
    pub(crate) vert_merge: VertMerge,
    /// `0=top`, `1=center`, `2=bottom`.
    pub(crate) vert_align: u8,
    pub(crate) no_wrap: bool,
    pub(crate) fit_text: bool,
    pub(crate) hide_mark: bool,
    pub(crate) pref_width: Option<TableWidth>,
    pub(crate) text_dir: Option<&'static str>,
    pub(crate) margins: CellMargins,
    pub(crate) borders: CellBorders,
    pub(crate) shading: Option<ShadingDef>,
}

/// Table preferred width (`sprmTTableWidth`, `0xF614`, `[MS-DOC]` section 2.9.98).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TableWidth {
    pub(crate) w: u16,
    /// OOXML `w:type` (`"nil"`, `"auto"`, `"pct"`, `"dxa"`).
    pub(crate) kind: &'static str,
}

/// Table default or per-cell margins (`sprmTCellPaddingDefault` `0xD634` / `sprmTCellPadding` `0xD632`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CellMargins {
    pub(crate) top: Option<u16>,
    pub(crate) left: Option<u16>,
    pub(crate) bottom: Option<u16>,
    pub(crate) right: Option<u16>,
}

impl CellMargins {
    pub(crate) const fn is_empty(&self) -> bool {
        self.top.is_none() && self.left.is_none() && self.bottom.is_none() && self.right.is_none()
    }

    fn apply_mask(&mut self, grfbrc: u8, val: u16) {
        if (grfbrc & 0x01) != 0 {
            self.top = Some(val);
        }
        if (grfbrc & 0x02) != 0 {
            self.left = Some(val);
        }
        if (grfbrc & 0x04) != 0 {
            self.bottom = Some(val);
        }
        if (grfbrc & 0x08) != 0 {
            self.right = Some(val);
        }
    }
}

/// Floating table positioning properties (`<w:tblpPr>`, `[MS-DOC]` section 2.6.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FloatingTableProps {
    pub(crate) pc: Option<u8>,
    pub(crate) dxa_abs: Option<i16>,
    pub(crate) dya_abs: Option<i16>,
    pub(crate) left_from_text: Option<u16>,
    pub(crate) top_from_text: Option<u16>,
    pub(crate) right_from_text: Option<u16>,
    pub(crate) bottom_from_text: Option<u16>,
}

impl FloatingTableProps {
    pub(crate) const fn is_active(&self) -> bool {
        self.pc.is_some() || self.dxa_abs.is_some() || self.dya_abs.is_some()
    }
}

const TBL_FLAG_HEADER: u8 = 1 << 0;
const TBL_FLAG_CANT_SPLIT: u8 = 1 << 1;
const TBL_FLAG_BIDI: u8 = 1 << 2;
/// Effective `nFib` for Word 2000 (9.0), the last version of the rules of [`TableSprmRules::Word2000`].
const NFIB_WORD2000: u16 = 0x00D9;

/// How the file's Word version reads the table sprms whose meaning changed in Word 2002.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableSprmRules {
    /// Word 2000 and older: `sprmTFCantSplit90` (`0x3403`) takes effect, and `sprmTJc90`
    /// (`0x5400`) and `sprmTJc` (`0x548A`) both give the side of the page, the last one winning.
    Word2000,
    /// Word 2002 (`0x0101`) and later: `0x3403` and `0x5400` have no effect, and `0x548A` counts
    /// from the table's leading edge, as `w:jc` does.
    Word2002,
}

impl TableSprmRules {
    const fn of(fib_version: u16) -> Self {
        if fib_version <= NFIB_WORD2000 {
            Self::Word2000
        } else {
            Self::Word2002
        }
    }
}

/// Decoded table row properties (`TAPX`) attached to a row-ending paragraph mark.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TableRowProps {
    /// Table style index (`sprmTIstd`, `0x563A`).
    pub(crate) istd: Option<u16>,
    /// Table horizontal alignment counted from the table's leading edge, as `w:jc`
    /// (`0=left`, `1=center`, `2=right`).
    pub(crate) jc: Option<u8>,
    /// Preferred table width (`sprmTTableWidth`, `0xF614`).
    pub(crate) width: Option<TableWidth>,
    /// Explicit table indent in twips (`sprmTTableIndent`, `0xF661`).
    pub(crate) tbl_ind: Option<i16>,
    /// Width before first cell (`sprmTWidthBefore`, `0xF617`).
    pub(crate) width_before: Option<TableWidth>,
    /// Width after last cell (`sprmTWidthAfter`, `0xF618`).
    pub(crate) width_after: Option<TableWidth>,
    /// Exact column boundary positions (`rgdxaCenter`) from `sprmTDefTable`.
    pub(crate) centers: Vec<i16>,
    /// Left edge of first cell from `sprmTDefTable` (`centers[0]`).
    pub(crate) left_edge: Option<i16>,
    /// Explicit table left edge from `sprmTDxaLeft` (`0x9601`).
    pub(crate) dxa_left: Option<i16>,
    /// Half horizontal cell gap from `sprmTDxaGapHalf` (`0x9602`, default 108 twips).
    pub(crate) dxa_gap_half: Option<i16>,
    /// Explicit default cell padding from `sprmTCellPaddingDefault` (`0xD634`).
    pub(crate) cell_margins: CellMargins,
    /// Default cell spacing (`sprmTCellSpacingDefault`, `0xD633`).
    pub(crate) cell_spacing: Option<u16>,
    /// Table layout mode from `sprmTFAutofit` (`0x3615`): `Some(false)` = fixed, `Some(true)` = autofit.
    pub(crate) autofit: Option<bool>,
    /// Row height in twips (`>0` = `atLeast`, `<0` = `exact`).
    pub(crate) dya_row_height: Option<i16>,
    /// Bitmask of `TBL_FLAG_HEADER`, `TBL_FLAG_CANT_SPLIT`, `TBL_FLAG_BIDI`.
    flags: u8,
    /// Floating table properties (`sprmTPc`, `sprmTDxaAbs`, `sprmTDyaAbs`, etc.).
    pub(crate) floating: FloatingTableProps,
    /// Table-level borders (`sprmTTableBorders80` / `sprmTTableBorders`).
    pub(crate) borders: Option<TableBorders>,
    /// Table-wide default shading (`sprmTSetShdTable`, `0xD660`).
    pub(crate) shading: Option<ShadingDef>,
    /// Per-cell definitions from `sprmTDefTable` + per-cell SPRMs.
    pub(crate) cells: Vec<CellDef>,
}

struct CellPaddingOp {
    first: u8,
    lim: u8,
    grfbrc: u8,
    val: u16,
}

enum CellBorderSpec {
    /// Clears any cell-level override so the edge inherits `<w:tblBorders>`.
    Inherit,
    /// Explicit cell-level border (`nil`, `none`, or visible line).
    Set(BorderDef),
}

impl CellBorderSpec {
    fn into_option(self) -> Option<BorderDef> {
        match self {
            Self::Inherit => None,
            Self::Set(b) => Some(b),
        }
    }
}

struct CellBorderOp {
    first: u8,
    lim: u8,
    grfbrc: u8,
    border: Option<BorderDef>,
}

impl TableRowProps {
    pub(crate) const fn header(&self) -> bool {
        (self.flags & TBL_FLAG_HEADER) != 0
    }

    pub(crate) const fn cant_split(&self) -> bool {
        (self.flags & TBL_FLAG_CANT_SPLIT) != 0
    }

    pub(crate) const fn bidi(&self) -> bool {
        (self.flags & TBL_FLAG_BIDI) != 0
    }

    /// Parses all table-row `SPRM`s from `grpprl` (style/default context).
    pub(crate) fn from_grpprl(grpprl: &[u8]) -> Self {
        Self::from_grpprl_for_version(grpprl, NFIB_WORD2000)
    }

    /// Parses all table-row `SPRM`s from `grpprl` using the document's effective `FIB` version.
    pub(crate) fn from_grpprl_for_version(grpprl: &[u8], fib_version: u16) -> Self {
        let mut props = Self::default();
        let mut cell_paddings = Vec::new();
        let mut cell_borders = Vec::new();
        let rules = TableSprmRules::of(fib_version);
        for sprm in iter_sprms(grpprl) {
            props.apply_sprm(sprm, rules, &mut cell_paddings, &mut cell_borders);
        }
        props.apply_deferred_cell_ops(&cell_paddings, &cell_borders);
        if rules == TableSprmRules::Word2000 && props.bidi() {
            // The side of the page of a right-to-left table, counted from its leading edge.
            props.jc = props.jc.map(mirrored_jc);
        }
        props
    }

    fn apply_deferred_cell_ops(&mut self, paddings: &[CellPaddingOp], borders: &[CellBorderOp]) {
        for op in paddings {
            let start = usize::from(op.first);
            let end = usize::from(op.lim).min(self.cells.len());
            for cell in self.cells.get_mut(start..end).into_iter().flatten() {
                cell.margins.apply_mask(op.grfbrc, op.val);
            }
        }
        for op in borders {
            let start = usize::from(op.first);
            let end = usize::from(op.lim).min(self.cells.len());
            for cell in self.cells.get_mut(start..end).into_iter().flatten() {
                apply_cell_border_mask(&mut cell.borders, op.grfbrc, op.border.as_ref());
            }
        }
    }

    fn apply_sprm(
        &mut self,
        sprm: Sprm<'_>,
        rules: TableSprmRules,
        paddings: &mut Vec<CellPaddingOp>,
        borders: &mut Vec<CellBorderOp>,
    ) {
        if self.apply_layout_sprm(sprm, rules) || self.apply_floating_sprm(sprm) {
            return;
        }
        let op = sprm.operand;
        match sprm.opcode {
            0xD634 => {
                if let Some((_, _, grfbrc, val)) = parse_cssa(op) {
                    self.cell_margins.apply_mask(grfbrc, val);
                }
            }
            0xD632 => {
                if let Some((first, lim, grfbrc, val)) = parse_cssa(op) {
                    paddings.push(CellPaddingOp {
                        first,
                        lim,
                        grfbrc,
                        val,
                    });
                }
            }
            0xD633 => {
                if let Some((_, _, _, val)) = parse_cssa(op) {
                    self.cell_spacing = Some(val);
                }
            }
            0xD608 => self.apply_tdef_table(op),
            0xD605 => self.borders = parse_table_borders_80(op),
            0xD613 => self.borders = parse_table_borders_new(op),
            0xD61A..=0xD61D => self.apply_cell_border_colors(sprm.opcode, op),
            0xD620 | 0xD62F => push_cell_border_op(borders, sprm.opcode == 0xD62F, op),
            0xD635 => self.apply_cell_width(op),
            0xD642 => self.apply_cell_hide_mark(op),
            0xD660 => self.shading = parse_shd_new(op, 0),
            0xD609 => self.apply_shd_80(op),
            0xD612 | 0xD60C | 0xD670 => self.apply_shd_new(op),
            _ => {}
        }
    }

    fn apply_cell_border_colors(&mut self, opcode: u16, op: &[u8]) {
        let count = (op.len() / 4).min(self.cells.len());
        for i in 0..count {
            let Ok(cv) = read_u32(op, i * 4, "cell border color") else {
                break;
            };
            let Some(hex) = colorref_hex(cv) else {
                continue;
            };
            let Some(cell) = self.cells.get_mut(i) else {
                break;
            };
            let slot = match opcode {
                0xD61A => &mut cell.borders.top,
                0xD61B => &mut cell.borders.left,
                0xD61C => &mut cell.borders.bottom,
                _ => &mut cell.borders.right,
            };
            if let Some(b) = slot.as_mut()
                && b.val != "nil"
            {
                b.color = hex;
            }
        }
    }

    fn apply_cell_width(&mut self, op: &[u8]) {
        let (Ok(first), Ok(lim)) = (
            read_u8(op, 0, "TCellWidth itcFirst"),
            read_u8(op, 1, "TCellWidth itcLim"),
        ) else {
            return;
        };
        let Some(rest) = op.get(2..) else {
            return;
        };
        let Some(tw) = parse_fts_width(rest) else {
            return;
        };
        let start = usize::from(first);
        let end = usize::from(lim).min(self.cells.len());
        for cell in self.cells.get_mut(start..end).into_iter().flatten() {
            cell.pref_width = Some(tw);
        }
    }

    fn apply_cell_hide_mark(&mut self, op: &[u8]) {
        let (Ok(first), Ok(lim), Ok(val)) = (
            read_u8(op, 0, "TCellFHideMark itcFirst"),
            read_u8(op, 1, "TCellFHideMark itcLim"),
            read_u8(op, 2, "TCellFHideMark fHideMark"),
        ) else {
            return;
        };
        let start = usize::from(first);
        let end = usize::from(lim).min(self.cells.len());
        for cell in self.cells.get_mut(start..end).into_iter().flatten() {
            cell.hide_mark = val != 0;
        }
    }

    fn apply_layout_sprm(&mut self, sprm: Sprm<'_>, rules: TableSprmRules) -> bool {
        let op = sprm.operand;
        let word2000 = rules == TableSprmRules::Word2000;
        match sprm.opcode {
            0x563A => self.istd = read_u16(op, 0, "sprmTIstd").ok(),
            0x5400 if word2000 => self.jc = read_jc(op, "sprmTJc90"),
            0x548A => self.jc = read_jc(op, "sprmTJc"),
            0x9407 => self.dya_row_height = read_i16(op, 0, "sprmTDyaRowHeight").ok(),
            0x9601 => self.dxa_left = read_i16(op, 0, "sprmTDxaLeft").ok(),
            0x9602 => self.dxa_gap_half = read_i16(op, 0, "sprmTDxaGapHalf").ok(),
            0x3615 => self.autofit = read_u8(op, 0, "sprmTFAutofit").ok().map(|b| b != 0),
            0xF614 => self.width = parse_fts_width(op),
            0xF617 => self.width_before = parse_fts_width(op),
            0xF618 => self.width_after = parse_fts_width(op),
            0xF661 => self.apply_table_indent(op),
            0x3404 => set_bit_flag(
                &mut self.flags,
                TBL_FLAG_HEADER,
                read_u8(op, 0, "sprmTTableHeader").is_ok_and(|b| b != 0),
            ),
            0x3466 => set_bit_flag(
                &mut self.flags,
                TBL_FLAG_CANT_SPLIT,
                read_u8(op, 0, "sprmTFCantSplit").is_ok_and(|b| b != 0),
            ),
            0x3403 if word2000 => set_bit_flag(
                &mut self.flags,
                TBL_FLAG_CANT_SPLIT,
                read_u8(op, 0, "sprmTFCantSplit90").is_ok_and(|b| b != 0),
            ),
            0x560B => set_bit_flag(
                &mut self.flags,
                TBL_FLAG_BIDI,
                read_u16(op, 0, "sprmTFBiDi").is_ok_and(|v| v != 0),
            ),
            _ => return false,
        }
        true
    }

    fn apply_floating_sprm(&mut self, sprm: Sprm<'_>) -> bool {
        let op = sprm.operand;
        match sprm.opcode {
            0x360D => self.floating.pc = read_u8(op, 0, "sprmTPc").ok(),
            0x940E => self.floating.dxa_abs = read_i16(op, 0, "sprmTDxaAbs").ok(),
            0x940F => self.floating.dya_abs = read_i16(op, 0, "sprmTDyaAbs").ok(),
            0x9410 => self.floating.left_from_text = read_u16(op, 0, "sprmTDxaFromText").ok(),
            0x9411 => self.floating.top_from_text = read_u16(op, 0, "sprmTDyaFromText").ok(),
            0x941E => {
                self.floating.right_from_text = read_u16(op, 0, "sprmTDxaFromTextRight").ok();
            }
            0x941F => {
                self.floating.bottom_from_text = read_u16(op, 0, "sprmTDyaFromTextBottom").ok();
            }
            _ => return false,
        }
        true
    }

    fn apply_table_indent(&mut self, op: &[u8]) {
        let (Ok(fts), Ok(w)) = (
            read_u8(op, 0, "sprmTTableIndent fts"),
            read_i16(op, 1, "sprmTTableIndent w"),
        ) else {
            return;
        };
        match fts {
            0 => self.tbl_ind = Some(0),
            3 => self.tbl_ind = Some(w),
            _ => {}
        }
    }

    fn apply_tdef_table(&mut self, op: &[u8]) {
        let Ok(itc_mac) = read_u8(op, 0, "TDefTable itcMac") else {
            return;
        };
        let count = usize::from(itc_mac);
        let mut centers = Vec::with_capacity(count + 1);
        for i in 0..=count {
            let Ok(val) = read_i16(op, 1 + i * 2, "TDefTable dxaCenter") else {
                return;
            };
            centers.push(val);
        }
        let tc_base = 1 + (count + 1) * 2;
        self.left_edge = centers.first().copied();
        self.cells.clear();
        for i in 0..count {
            let left = centers.get(i).copied().unwrap_or(0);
            let right = centers.get(i + 1).copied().unwrap_or(left);
            let width = right.saturating_sub(left).max(0);
            let cell = parse_tc80(op, tc_base + i * 20, width);
            self.cells.push(cell);
        }
        self.centers = centers;
    }

    fn apply_shd_80(&mut self, op: &[u8]) {
        let count = op.len() / 2;
        for i in 0..count {
            if let Some(shd) = parse_shd80(op, i * 2)
                && let Some(cell) = self.cells.get_mut(i)
            {
                cell.shading = Some(shd);
            }
        }
    }

    fn apply_shd_new(&mut self, op: &[u8]) {
        // Each Shd record is 10 bytes: cvFore (4) + cvBack (4) + ipat (2).
        let count = op.len() / 10;
        for i in 0..count {
            if let Some(shd) = parse_shd_new(op, i * 10)
                && let Some(cell) = self.cells.get_mut(i)
            {
                cell.shading = Some(shd);
            }
        }
    }
}

fn parse_tc80(op: &[u8], off: usize, width: i16) -> CellDef {
    let mut cell = CellDef {
        width,
        ..CellDef::default()
    };
    let Ok(grf) = read_u16(op, off, "TC80 grf") else {
        return cell;
    };
    cell.horiz_merge = match grf & 0x0003 {
        1 => HorizMerge::First,
        2 | 3 => HorizMerge::Continue,
        _ => HorizMerge::None,
    };
    cell.vert_merge = match (grf >> 5) & 0x0003 {
        1 => VertMerge::Continue,
        2 | 3 => VertMerge::Restart,
        _ => VertMerge::None,
    };
    cell.vert_align = u8::try_from((grf >> 7) & 0x0003).unwrap_or(0);
    // TCGRF bits 9..11 (`ftsWidth`): record explicit `auto` (`1`) cells
    // so autofit auto-width tables let layout size columns from content rather than freezing
    // `rgdxaCenter` as fixed `dxa` preferred widths.
    let fts_width = (grf >> 9) & 0x0007;
    if fts_width == 1 {
        cell.pref_width = Some(TableWidth { w: 0, kind: "auto" });
    }
    cell.fit_text = (grf & 0x1000) != 0;
    cell.no_wrap = (grf & 0x2000) != 0;
    cell.text_dir = match (grf >> 2) & 0x0007 {
        0x01 => Some("tbRl"),
        0x03 => Some("btLr"),
        0x05 => Some("tbRlV"),
        _ => None,
    };
    cell.borders = CellBorders {
        top: parse_cell_brc80(op, off + 4).and_then(CellBorderSpec::into_option),
        left: parse_cell_brc80(op, off + 8).and_then(CellBorderSpec::into_option),
        bottom: parse_cell_brc80(op, off + 12).and_then(CellBorderSpec::into_option),
        right: parse_cell_brc80(op, off + 16).and_then(CellBorderSpec::into_option),
    };
    cell
}

fn parse_fts_width(op: &[u8]) -> Option<TableWidth> {
    let fts = read_u8(op, 0, "FtsWWidth fts").ok()?;
    let w = read_u16(op, 1, "FtsWWidth w").ok()?;
    let kind = match fts {
        0 => "nil",
        1 => "auto",
        2 => "pct",
        3 => "dxa",
        _ => return None,
    };
    Some(TableWidth { w, kind })
}

fn parse_cssa(op: &[u8]) -> Option<(u8, u8, u8, u16)> {
    // CSSA (6 bytes): itcFirst(1), itcLim(1), grfbrc(1), ftsWidth(1), wWidth(2).
    let first = read_u8(op, 0, "CSSA itcFirst").ok()?;
    let lim = read_u8(op, 1, "CSSA itcLim").ok()?;
    let grfbrc = read_u8(op, 2, "CSSA grfbrc").ok()?;
    let fts = read_u8(op, 3, "CSSA ftsWidth").ok()?;
    let w = read_u16(op, 4, "CSSA wWidth").ok()?;
    let val = match fts {
        0 => 0,
        3 => w,
        _ => return None,
    };
    Some((first, lim, grfbrc, val))
}

fn push_cell_border_op(out: &mut Vec<CellBorderOp>, is_new: bool, op: &[u8]) {
    let (Ok(first), Ok(lim), Ok(grfbrc)) = (
        read_u8(op, 0, "SetBrc itcFirst"),
        read_u8(op, 1, "SetBrc itcLim"),
        read_u8(op, 2, "SetBrc grfbrc"),
    ) else {
        return;
    };
    let parsed = if is_new {
        parse_cell_brc_new(op, 3)
    } else {
        parse_cell_brc80(op, 3)
    };
    if let Some(spec) = parsed {
        out.push(CellBorderOp {
            first,
            lim,
            grfbrc,
            border: spec.into_option(),
        });
    }
}

fn apply_cell_border_mask(borders: &mut CellBorders, grfbrc: u8, b: Option<&BorderDef>) {
    if (grfbrc & 0x01) != 0 {
        borders.top = b.cloned();
    }
    if (grfbrc & 0x02) != 0 {
        borders.left = b.cloned();
    }
    if (grfbrc & 0x04) != 0 {
        borders.bottom = b.cloned();
    }
    if (grfbrc & 0x08) != 0 {
        borders.right = b.cloned();
    }
}

fn parse_table_borders_80(op: &[u8]) -> Option<TableBorders> {
    if op.len() < 24 {
        return None;
    }
    Some(TableBorders {
        top: parse_brc80(op, 0),
        left: parse_brc80(op, 4),
        bottom: parse_brc80(op, 8),
        right: parse_brc80(op, 12),
        inside_h: parse_brc80(op, 16),
        inside_v: parse_brc80(op, 20),
    })
}

fn parse_table_borders_new(op: &[u8]) -> Option<TableBorders> {
    if op.len() < 48 {
        return None;
    }
    Some(TableBorders {
        top: parse_brc_new(op, 0),
        left: parse_brc_new(op, 8),
        bottom: parse_brc_new(op, 16),
        right: parse_brc_new(op, 24),
        inside_h: parse_brc_new(op, 32),
        inside_v: parse_brc_new(op, 40),
    })
}

pub(crate) fn parse_shd80(data: &[u8], off: usize) -> Option<ShadingDef> {
    let raw = read_u16(data, off, "Shd80").ok()?;
    let ico_fore = usize::from(raw & 0x1F);
    let ico_back = usize::from((raw >> 5) & 0x1F);
    let ipat = (raw >> 10) & 0x3F;
    let val = ipat_to_shd_val(ipat)?;
    let color = ICO_HEX.get(ico_fore).copied().unwrap_or("auto");
    let fill = ICO_HEX.get(ico_back).copied().unwrap_or("auto");
    if val == "clear" && fill == "auto" {
        return None;
    }
    Some(ShadingDef {
        val,
        color: color.to_owned(),
        fill: fill.to_owned(),
    })
}

pub(crate) fn parse_shd_new(data: &[u8], off: usize) -> Option<ShadingDef> {
    let cv_fore = read_u32(data, off, "Shd cvFore").ok()?;
    let cv_back = read_u32(data, off + 4, "Shd cvBack").ok()?;
    let ipat = read_u16(data, off + 8, "Shd ipat").ok()?;
    let val = ipat_to_shd_val(ipat)?;
    let color = colorref_hex(cv_fore).unwrap_or_else(|| "auto".to_owned());
    let fill = colorref_hex(cv_back).unwrap_or_else(|| "auto".to_owned());
    if val == "clear" && fill == "auto" {
        return None;
    }
    Some(ShadingDef { val, color, fill })
}

/// Maps `[MS-DOC]` section 2.9.124 `Ipat` shading pattern index to ECMA-376 `ST_Shd`.
const fn ipat_to_shd_val(ipat: u16) -> Option<&'static str> {
    match ipat {
        0x0001 => Some("solid"),
        0x0002 | 0x0023 => Some("pct5"),
        0x0003 | 0x0024 => Some("pct10"),
        0x0004 | 0x0027 => Some("pct20"),
        0x0005 | 0x0028 => Some("pct25"),
        0x0006 | 0x0029 => Some("pct30"),
        0x0007 => Some("pct40"),
        0x0008 | 0x002F => Some("pct50"),
        0x0009 | 0x0032 => Some("pct60"),
        0x000A | 0x0036 => Some("pct70"),
        0x000B | 0x0037 => Some("pct75"),
        0x000C | 0x0038 => Some("pct80"),
        0x000D | 0x003B => Some("pct90"),
        0x000E => Some("horzStripe"),
        0x000F => Some("vertStripe"),
        0x0010 => Some("reverseDiagStripe"),
        0x0011 => Some("diagStripe"),
        0x0012 => Some("horzCross"),
        0x0013 => Some("diagCross"),
        0x0014 => Some("thinHorzStripe"),
        0x0015 => Some("thinVertStripe"),
        0x0016 => Some("thinReverseDiagStripe"),
        0x0017 => Some("thinDiagStripe"),
        0x0018 => Some("thinHorzCross"),
        0x0019 => Some("thinDiagCross"),
        0x0025 => Some("pct12"),
        0x0026 => Some("pct15"),
        0x002A | 0x002B => Some("pct35"),
        0x002C => Some("pct37"),
        0x002D | 0x002E => Some("pct45"),
        0x0030 | 0x0031 => Some("pct55"),
        0x0033 => Some("pct62"),
        0x0034 | 0x0035 => Some("pct65"),
        0x0039 => Some("pct85"),
        0x003A => Some("pct87"),
        0x003C | 0x003D => Some("pct95"),
        0xFFFF => None,
        _ => Some("clear"),
    }
}

/// Decodes a cell-level `Brc80` (`TC80` / `sprmTSetBrc80`, `[MS-DOC]` section 2.9.18).
///
/// Returns `None` if truncated or unrecognized, `Some(CellBorderSpec::Inherit)` for `0x0000_0000`
/// (clear cell override and inherit table borders), `Some(CellBorderSpec::Set(BorderDef::nil()))`
/// for `0xFFFF_FFFF` (`Brc80Nil`, suppressing lower-level table borders), or `Some(Set(def))`.
fn parse_cell_brc80(data: &[u8], off: usize) -> Option<CellBorderSpec> {
    let raw = read_u32(data, off, "Brc80").ok()?;
    if raw == 0 {
        return Some(CellBorderSpec::Inherit);
    }
    if raw == 0xFFFF_FFFF {
        return Some(CellBorderSpec::Set(BorderDef::nil()));
    }
    parse_brc80(data, off).map(CellBorderSpec::Set)
}

/// Decodes a cell-level 8-byte `Brc` (`sprmTSetBrc`, `[MS-DOC]` section 2.9.17).
///
/// Returns `None` if truncated or unrecognized, `Some(CellBorderSpec::Inherit)` for an empty
/// default `Brc` (`brcType == 0`, `sz == 0`, `space == 0`, default/auto `cv` — clears cell
/// override back to inheriting table borders), `Some(CellBorderSpec::Set(BorderDef::nil()))` for
/// `BrcNil` (`sz == 0xFF` and `brcType == 0xFF`), or `Some(Set(def))` otherwise.
fn parse_cell_brc_new(data: &[u8], off: usize) -> Option<CellBorderSpec> {
    let cv = read_u32(data, off, "Brc cv").ok()?;
    let sz = read_u8(data, off + 4, "Brc dptLineWidth").ok()?;
    let brc_type = read_u8(data, off + 5, "Brc brcType").ok()?;
    let space = read_u8(data, off + 6, "Brc dptSpace").ok()? & 0x1F;
    if brc_type == 0xFF && sz == 0xFF {
        return Some(CellBorderSpec::Set(BorderDef::nil()));
    }
    if brc_type == 0 && sz == 0 && space == 0 && (cv == 0 || ((cv >> 24) & 0xFF) == 0xFF) {
        return Some(CellBorderSpec::Inherit);
    }
    parse_brc_new(data, off).map(CellBorderSpec::Set)
}

pub(crate) fn parse_brc80(data: &[u8], off: usize) -> Option<BorderDef> {
    let raw = read_u32(data, off, "Brc80").ok()?;
    if raw == 0 || raw == 0xFFFF_FFFF {
        return None;
    }
    let sz = u8::try_from(raw & 0xFF).unwrap_or(0);
    let brc_type = u8::try_from((raw >> 8) & 0xFF).unwrap_or(0);
    let ico = usize::from(u8::try_from((raw >> 16) & 0xFF).unwrap_or(0));
    let space = u8::try_from((raw >> 24) & 0x1F).unwrap_or(0);
    let val = brc_type_name(brc_type)?;
    let color = ICO_HEX.get(ico).copied().unwrap_or("auto").to_owned();
    Some(BorderDef {
        val,
        sz,
        space,
        color,
    })
}

pub(crate) fn parse_brc_new(data: &[u8], off: usize) -> Option<BorderDef> {
    let cv = read_u32(data, off, "Brc cv").ok()?;
    let sz = read_u8(data, off + 4, "Brc dptLineWidth").ok()?;
    let brc_type = read_u8(data, off + 5, "Brc brcType").ok()?;
    let space = read_u8(data, off + 6, "Brc dptSpace").ok()? & 0x1F;
    if brc_type == 0xFF {
        return None;
    }
    let val = brc_type_name(brc_type)?;
    let color = colorref_hex(cv).unwrap_or_else(|| "auto".to_owned());
    Some(BorderDef {
        val,
        sz,
        space,
        color,
    })
}

fn colorref_hex(cv: u32) -> Option<String> {
    if ((cv >> 24) & 0xFF) == 0xFF {
        return None;
    }
    let r = cv & 0xFF;
    let g = (cv >> 8) & 0xFF;
    let b = (cv >> 16) & 0xFF;
    Some(format!("{r:02X}{g:02X}{b:02X}"))
}

const fn brc_type_name(code: u8) -> Option<&'static str> {
    match code {
        0 => Some("none"),
        1 | 2 => Some("single"),
        3 => Some("double"),
        6 => Some("dotted"),
        7 => Some("dashed"),
        8 => Some("dotDash"),
        9 => Some("dotDotDash"),
        10 => Some("triple"),
        11 => Some("thinThickSmallGap"),
        12 => Some("thickThinSmallGap"),
        13 => Some("thinThickThinSmallGap"),
        14 => Some("thinThickMediumGap"),
        15 => Some("thickThinMediumGap"),
        16 => Some("thinThickThinMediumGap"),
        17 => Some("thinThickLargeGap"),
        18 => Some("thickThinLargeGap"),
        19 => Some("thinThickThinLargeGap"),
        20 => Some("wave"),
        21 => Some("doubleWave"),
        24 => Some("threeDEmboss"),
        25 => Some("threeDEngrave"),
        26 => Some("outset"),
        27 => Some("inset"),
        _ => None,
    }
}

/// Maps `TC80.vertAlign` (`0=top`, `1=center`, `2=bottom`) to OOXML `w:vAlign/@w:val`.
pub(crate) const fn ooxml_valign(va: u8) -> Option<&'static str> {
    match va {
        1 => Some("center"),
        2 => Some("bottom"),
        _ => None,
    }
}

fn read_jc(op: &[u8], name: &'static str) -> Option<u8> {
    read_u16(op, 0, name)
        .ok()
        .and_then(|v| u8::try_from(v).ok())
}

/// The table `jc` of the other side: `left` and `right` swap, and `center` stays.
const fn mirrored_jc(jc: u8) -> u8 {
    match jc {
        0 => 2,
        2 => 0,
        other => other,
    }
}

/// Maps table `jc` (`0=left`, `1=center`, `2=right`) to OOXML `w:jc/@w:val`.
pub(crate) const fn ooxml_tbl_jc(jc: u8) -> Option<&'static str> {
    match jc {
        0 => Some("left"),
        1 => Some("center"),
        2 => Some("right"),
        _ => None,
    }
}
