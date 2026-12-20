//! `[MS-DOC]` Table properties (`TAPX`, section 2.6.5) and nested table structure grouping.

use crate::bytes::{read_i16, read_u8, read_u16, read_u32};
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

/// Decoded cell shading (`Shd80` or `Shd`, section 2.9.245 / 2.9.246).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShadingDef {
    pub(crate) fill: String,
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
    pub(crate) borders: CellBorders,
    pub(crate) shading: Option<ShadingDef>,
}

/// Decoded table row properties (`TAPX`) attached to a row-ending paragraph mark.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TableRowProps {
    /// Table horizontal alignment (`0=left`, `1=center`, `2=right`).
    pub(crate) jc: Option<u8>,
    /// Row height in twips (`>0` = `atLeast`, `<0` = `exact`).
    pub(crate) dya_row_height: Option<i16>,
    /// Repeating table header row (`sprmTTableHeader`).
    pub(crate) header: bool,
    /// Prevent row split across pages (`sprmTCantSplit` / `sprmTCantSplit90`).
    pub(crate) cant_split: bool,
    /// Table-level borders (`sprmTTableBorders80` / `sprmTTableBorders`).
    pub(crate) borders: Option<TableBorders>,
    /// Per-cell definitions from `sprmTDefTable` + shading SPRMs.
    pub(crate) cells: Vec<CellDef>,
}

impl TableRowProps {
    /// Parses all table-row `SPRM`s from `grpprl`.
    pub(crate) fn from_grpprl(grpprl: &[u8]) -> Self {
        let mut props = Self::default();
        for sprm in iter_sprms(grpprl) {
            props.apply_sprm(sprm);
        }
        props
    }

    fn apply_sprm(&mut self, sprm: Sprm<'_>) {
        let op = sprm.operand;
        match sprm.opcode {
            0x5400 | 0x548A => {
                self.jc = read_u16(op, 0, "sprmTJc")
                    .ok()
                    .and_then(|v| u8::try_from(v).ok());
            }
            0x9407 => self.dya_row_height = read_i16(op, 0, "sprmTDyaRowHeight").ok(),
            0x3404 => self.header = read_u8(op, 0, "sprmTTableHeader").is_ok_and(|b| b != 0),
            0x3403 | 0x3466 => {
                self.cant_split = read_u8(op, 0, "sprmTCantSplit").is_ok_and(|b| b != 0);
            }
            0xD608 => self.apply_tdef_table(op),
            0xD605 => self.borders = parse_table_borders_80(op),
            0xD613 => self.borders = parse_table_borders_new(op),
            0xD609 => self.apply_shd_80(op),
            0xD612 | 0xD60C => self.apply_shd_new(op),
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
        self.cells.clear();
        for i in 0..count {
            let left = centers.get(i).copied().unwrap_or(0);
            let right = centers.get(i + 1).copied().unwrap_or(left);
            let width = right.saturating_sub(left).max(0);
            let cell = parse_tc80(op, tc_base + i * 20, width);
            self.cells.push(cell);
        }
    }

    fn apply_shd_80(&mut self, op: &[u8]) {
        let count = op.len() / 2;
        for i in 0..count {
            if let Ok(raw) = read_u16(op, i * 2, "Shd80")
                && let Some(cell) = self.cells.get_mut(i)
            {
                let ico_back = usize::from((raw >> 5) & 0x1F);
                if let Some(&hex) = ICO_HEX.get(ico_back)
                    && hex != "auto"
                {
                    cell.shading = Some(ShadingDef {
                        fill: hex.to_owned(),
                    });
                }
            }
        }
    }

    fn apply_shd_new(&mut self, op: &[u8]) {
        // Each Shd record is 10 bytes: cvFore (4) + cvBack (4) + ipat (2).
        let count = op.len() / 10;
        for i in 0..count {
            if let Ok(cv_back) = read_u32(op, i * 10 + 4, "Shd cvBack")
                && let Some(cell) = self.cells.get_mut(i)
                && let Some(hex) = colorref_hex(cv_back)
            {
                cell.shading = Some(ShadingDef { fill: hex });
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
    cell.borders = CellBorders {
        top: parse_brc80(op, off + 4),
        left: parse_brc80(op, off + 8),
        bottom: parse_brc80(op, off + 12),
        right: parse_brc80(op, off + 16),
    };
    cell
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

fn parse_brc80(data: &[u8], off: usize) -> Option<BorderDef> {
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

fn parse_brc_new(data: &[u8], off: usize) -> Option<BorderDef> {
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

/// Maps table `jc` (`0=left`, `1=center`, `2=right`) to OOXML `w:jc/@w:val`.
pub(crate) const fn ooxml_tbl_jc(jc: u8) -> Option<&'static str> {
    match jc {
        0 => Some("left"),
        1 => Some("center"),
        2 => Some("right"),
        _ => None,
    }
}
