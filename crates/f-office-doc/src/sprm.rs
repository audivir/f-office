//! `[MS-DOC]` Single Property Modifier (`SPRM`, section 2.6) decoder and property models.

use crate::bytes::{read_i16, read_i32, read_u8, read_u16, read_u32, set_bit_flag};
use crate::table::{
    BorderDef, CellBorders, ShadingDef, parse_brc_new, parse_brc80, parse_shd_new, parse_shd80,
};

/// Legacy 16-color `Ico` palette, from 1 (black) to 16
/// (light gray); 0 is auto.
const ICO_PALETTE: [&str; 16] = [
    "000000", // 1: Black
    "0000FF", // 2: Blue
    "00FFFF", // 3: Cyan
    "00FF00", // 4: Green
    "FF00FF", // 5: Magenta
    "FF0000", // 6: Red
    "FFFF00", // 7: Yellow
    "FFFFFF", // 8: White
    "000080", // 9: DarkBlue
    "008080", // 10: DarkCyan
    "008000", // 11: DarkGreen
    "800080", // 12: DarkMagenta
    "800000", // 13: DarkRed
    "808000", // 14: DarkYellow
    "808080", // 15: DarkGray
    "C0C0C0", // 16: LightGray
];

/// `sprmCIco`, the text color as an index of [`ICO_PALETTE`].
const SPRM_C_ICO: u16 = 0x2A42;
/// `sprmCCv`, the text color as a `COLORREF`.
const SPRM_C_CV: u16 = 0x6870;

/// Highlight color names corresponding to `Ico` (`[MS-DOC]` `sprmCHighlight`).
const ICO_HIGHLIGHT: [Option<&str>; 17] = [
    None,
    Some("black"),
    Some("blue"),
    Some("cyan"),
    Some("green"),
    Some("magenta"),
    Some("red"),
    Some("yellow"),
    Some("white"),
    Some("darkBlue"),
    Some("darkCyan"),
    Some("darkGreen"),
    Some("darkMagenta"),
    Some("darkRed"),
    Some("darkYellow"),
    Some("darkGray"),
    Some("lightGray"),
];

/// Decoded `[MS-DOC]` `ToggleOperand` (section 2.2.2): explicit `Off` (`0x00`), explicit `On`
/// (`0x01`), or `Invert` (`0x81`, opposite of the inherited style value). `0x80` clears back to
/// `None` (inherit from style).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToggleVal {
    Off,
    On,
    Invert,
}

impl ToggleVal {
    /// Resolves this toggle against the boolean `inherited` from the style chain.
    pub(crate) const fn resolve(self, inherited: bool) -> bool {
        match self {
            Self::Off => false,
            Self::On => true,
            Self::Invert => !inherited,
        }
    }
}

/// The text color that a run or a style sets (`sprmCIco` or `sprmCCv`).
///
/// Auto is a color of its own: it hides the color of the style below, as the `w:color` value
/// `auto` of a DOCX run does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TextColor {
    /// The automatic color (`Ico` 0, or a `COLORREF` whose `fAuto` byte is `0xFF`).
    Auto,
    /// An RGB hex string (`RRGGBB`).
    Rgb(String),
}

impl TextColor {
    /// The `w:val` of the DOCX `w:color` element.
    pub(crate) fn ooxml_value(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Rgb(rgb) => rgb,
        }
    }
}

/// Decoded character run properties (`CHPX`, `[MS-DOC]` section 2.6.2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CharProps {
    pub(crate) istd: Option<u16>,
    pub(crate) bold: Option<ToggleVal>,
    pub(crate) bold_bi: Option<ToggleVal>,
    pub(crate) italic: Option<ToggleVal>,
    pub(crate) italic_bi: Option<ToggleVal>,
    pub(crate) strike: Option<ToggleVal>,
    pub(crate) dstrike: Option<ToggleVal>,
    pub(crate) small_caps: Option<ToggleVal>,
    pub(crate) caps: Option<ToggleVal>,
    pub(crate) vanish: Option<ToggleVal>,
    pub(crate) rtl: Option<ToggleVal>,
    /// Complex-script formatting flag (`sprmCFComplexScripts`, `0x0882`).
    pub(crate) cs: Option<ToggleVal>,
    /// Font slot hint (`sprmCFIdctHint`, `0x286F`: `0=default`, `1=eastAsia`, `2=cs`).
    pub(crate) font_hint: Option<u8>,
    /// Language IDs (`sprmCRgLid0`, `sprmCRgLid1`, `sprmCLidBi`).
    pub(crate) lid: Option<u16>,
    pub(crate) lid_fe: Option<u16>,
    pub(crate) lid_bi: Option<u16>,
    /// Underline style (`Kul`, `[MS-DOC]` section 2.9.126).
    pub(crate) kul: Option<u8>,
    /// Font size in half-points (`sprmCHps`).
    pub(crate) hps: Option<u16>,
    /// Complex-script font size in half-points (`sprmCHpsBi`).
    pub(crate) hps_bi: Option<u16>,
    /// Minimum font size for kerning in half-points (`sprmCKern`, `0x484B`).
    pub(crate) kern: Option<u16>,
    /// Vertical position offset in half-points (`sprmCHpsPos`, `0x4845`).
    pub(crate) pos_hps: Option<i16>,
    /// Superscript/subscript code (`Iss`: 0=normal, 1=super, 2=sub).
    pub(crate) iss: Option<u8>,
    /// Text color from `sprmCCv`, or from `sprmCIco` in a `grpprl` without `sprmCCv`.
    pub(crate) color: Option<TextColor>,
    /// Highlight color name from `sprmCHighlight`.
    pub(crate) highlight: Option<&'static str>,
    /// Font indices (`ftc`) into `SttbfFfn`.
    pub(crate) ftc_ascii: Option<u16>,
    pub(crate) ftc_fe: Option<u16>,
    pub(crate) ftc_other: Option<u16>,
    pub(crate) ftc_bi: Option<u16>,
    /// Character spacing adjustment in twips (`sprmCDxaSpace`).
    pub(crate) dxa_space: Option<i16>,
    /// Horizontal character scaling percentage (`sprmCCharScale`, `0x4852`, 100 = normal).
    pub(crate) char_scale: Option<u16>,
    /// Symbol character `(ftc, char_code)` from `sprmCSymbol` (`0x6A09`).
    pub(crate) symbol: Option<(u16, u16)>,
    /// Character shading (`sprmCShd80` `0x4806` / `sprmCShd` `0xCA71`).
    pub(crate) shading: Option<ShadingDef>,
    /// Character border (`sprmCBrc80` `0x6865` / `sprmCBrc` `0xCA72`).
    pub(crate) border: Option<BorderDef>,
    /// Tracked insertion (`sprmCFRMarkIns`, `0x0801`).
    pub(crate) ins_rmark: bool,
    /// Tracked deletion (`sprmCFRMarkDel`, `0x0800`).
    pub(crate) del_rmark: bool,
    /// Author index into `SttbfRMark` for insertion (`sprmCIbstRMark`, `0x4804`).
    pub(crate) ibst_rmark: Option<i16>,
    /// Author index into `SttbfRMark` for deletion (`sprmCIbstRMarkDel`, `0x4863`).
    pub(crate) ibst_rmark_del: Option<i16>,
    /// Packed `DTTM` timestamp for insertion (`sprmCDttmRMark`, `0x6805`).
    pub(crate) dttm_rmark: Option<u32>,
    /// Packed `DTTM` timestamp for deletion (`sprmCDttmRMarkDel`, `0x6864`).
    pub(crate) dttm_rmark_del: Option<u32>,
    /// Revision ID of the editing session that inserted the text (`sprmCRsidText`,
    /// `0x6816`).
    pub(crate) rsid_text: Option<u32>,
    /// Revision ID of the editing session that last changed the character properties
    /// (`sprmCRsidProp`, `0x6815`).
    pub(crate) rsid_prop: Option<u32>,
    /// Revision ID of the editing session that deleted the text (`sprmCRsidRMDel`,
    /// `0x6817`).
    pub(crate) rsid_del: Option<u32>,
    /// Special character flag (`sprmCFSpec`, `0x0855`) used by inline/floating drawings.
    pub(crate) spec: bool,
    /// Offset of `PICF` inside the `Data` stream (`sprmCPicLocation`, `0x6A03`).
    pub(crate) pic_location: Option<u32>,
    /// 0-based index into the `_PictureBullets` bookmark (`sprmCPbiIBullet`, `0x6887`).
    pub(crate) pic_bullet_idx: Option<i32>,
    /// Picture bullet flags (`sprmCPbiGrf`, `0x4888`, `[MS-DOC]` section 2.9.177: bit 0 `fPicBullet`).
    pub(crate) pic_bullet_flags: Option<u16>,
}

/// Paragraph line spacing (`LSPD`, `[MS-DOC]` section 2.9.131).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineSpacing {
    pub(crate) dya_line: i16,
    pub(crate) mult_linespace: bool,
}

/// One paragraph custom tab stop (`sprmPChgTabsPapx` / `sprmPChgTabs`, `[MS-DOC]` section 2.9.205).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabStop {
    pub(crate) pos: i16,
    /// OOXML `w:val` (`"left"`, `"center"`, `"right"`, `"decimal"`, `"bar"`, `"clear"`).
    pub(crate) val: &'static str,
    /// Optional OOXML `w:leader` (`"dot"`, `"hyphen"`, `"underscore"`, `"heavy"`, `"middleDot"`).
    pub(crate) leader: Option<&'static str>,
}

/// Paragraph positioning frame properties (`<w:framePr>`, `[MS-DOC]` section 2.6.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameProps {
    /// Positioning anchor code (`sprmPPc`, `0x261B`: bits 4..=5 = vert, bits 6..=7 = horz).
    pub(crate) pc: Option<u8>,
    /// Horizontal position (`sprmPDxaAbs`, `0x8418`).
    pub(crate) dxa_abs: Option<i16>,
    /// Vertical position (`sprmPDyaAbs`, `0x8419`).
    pub(crate) dya_abs: Option<i16>,
    /// Frame width in twips (`sprmPDxaWidth`, `0x841A`).
    pub(crate) dxa_width: Option<u16>,
    /// Frame height word (`sprmPWHeightAbs`, `0x442B`).
    pub(crate) w_height: Option<u16>,
    /// Horizontal distance from text (`sprmPDxaFromText`, `0x842F`).
    pub(crate) dxa_from_text: Option<u16>,
    /// Vertical distance from text (`sprmPDyaFromText`, `0x842E`).
    pub(crate) dya_from_text: Option<u16>,
    /// Text wrapping mode (`sprmPWr`, `0x2423`).
    pub(crate) wrap: Option<u8>,
}

impl FrameProps {
    /// Returns `true` when at least one frame positioning SPRM was set.
    pub(crate) const fn is_active(&self) -> bool {
        self.pc.is_some()
            || self.dxa_abs.is_some()
            || self.dya_abs.is_some()
            || self.dxa_width.is_some()
            || self.w_height.is_some()
    }
}

/// Decoded anchor pair from `sprmPPc` (`[MS-DOC]` section 2.6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PosAnchors {
    pub(crate) horizontal: &'static str,
    pub(crate) vertical: &'static str,
}

/// Decoded coordinate from `sprmPDxaAbs` or `sprmPDyaAbs`: either a named relative alignment or a
/// signed twip offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PosCoord {
    Align(&'static str),
    Offset(i16),
}

/// Decoded frame or floating-table position (anchors plus X/Y coordinates).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DecodedPos {
    pub(crate) anchors: Option<PosAnchors>,
    pub(crate) x: Option<PosCoord>,
    pub(crate) y: Option<PosCoord>,
}

/// Decodes `sprmPPc` anchor bits and `dxaAbs`/`dyaAbs` coordinates shared by paragraph frames
/// (`<w:framePr>`) and floating tables (`<w:tblpPr>`).
pub(crate) const fn decode_abs_pos(
    pc: Option<u8>,
    horiz_abs: Option<i16>,
    vert_abs: Option<i16>,
) -> DecodedPos {
    DecodedPos {
        anchors: match pc {
            Some(bits) => Some(decode_pc_anchors(bits)),
            None => None,
        },
        x: match horiz_abs {
            Some(raw) => Some(decode_x_coord(raw)),
            None => None,
        },
        y: match vert_abs {
            Some(raw) => Some(decode_y_coord(raw)),
            None => None,
        },
    }
}

const fn decode_pc_anchors(bits: u8) -> PosAnchors {
    PosAnchors {
        horizontal: match (bits >> 6) & 0x03 {
            0 => "text",
            1 => "margin",
            _ => "page",
        },
        vertical: match (bits >> 4) & 0x03 {
            0 => "margin",
            1 => "page",
            _ => "text",
        },
    }
}

const fn decode_x_coord(raw: i16) -> PosCoord {
    match raw {
        0 => PosCoord::Align("left"),
        -4 => PosCoord::Align("center"),
        -8 => PosCoord::Align("right"),
        -12 => PosCoord::Align("inside"),
        -16 => PosCoord::Align("outside"),
        r if r > 0 => PosCoord::Offset(r - 1),
        r => PosCoord::Offset(r),
    }
}

const fn decode_y_coord(raw: i16) -> PosCoord {
    match raw {
        -4 => PosCoord::Align("top"),
        -8 => PosCoord::Align("center"),
        -12 => PosCoord::Align("bottom"),
        -16 => PosCoord::Align("inside"),
        -20 => PosCoord::Align("outside"),
        r if r > 0 => PosCoord::Offset(r - 1),
        r => PosCoord::Offset(r),
    }
}

/// Paragraph borders (`sprmPBrc*`, `[MS-DOC]` section 2.6.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParaBorders {
    pub(crate) top: Option<BorderDef>,
    pub(crate) left: Option<BorderDef>,
    pub(crate) bottom: Option<BorderDef>,
    pub(crate) right: Option<BorderDef>,
    pub(crate) between: Option<BorderDef>,
    pub(crate) bar: Option<BorderDef>,
}

impl ParaBorders {
    pub(crate) const fn is_empty(&self) -> bool {
        self.top.is_none()
            && self.left.is_none()
            && self.bottom.is_none()
            && self.right.is_none()
            && self.between.is_none()
            && self.bar.is_none()
    }
}

/// Decoded paragraph properties (`PAPX`, `[MS-DOC]` section 2.6.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParaProps {
    pub(crate) istd: u16,
    /// Logical paragraph justification (`sprmPJc`, `0x2461`).
    pub(crate) jc: Option<u8>,
    /// Legacy physical paragraph justification (`sprmPJc80`, `0x2403`).
    pub(crate) jc_80: Option<u8>,
    /// Logical start indent (`sprmPDxaLeft`, `0x845E`).
    pub(crate) dxa_left: Option<i16>,
    /// Legacy physical left indent (`sprmPDxaLeft80`, `0x840F`).
    pub(crate) dxa_left_80: Option<i16>,
    /// Logical end indent (`sprmPDxaRight`, `0x845D`).
    pub(crate) dxa_right: Option<i16>,
    /// Legacy physical right indent (`sprmPDxaRight80`, `0x840E`).
    pub(crate) dxa_right_80: Option<i16>,
    pub(crate) dxa_left1: Option<i16>,
    pub(crate) dxc_left: Option<i16>,
    pub(crate) dxc_right: Option<i16>,
    pub(crate) dxc_left1: Option<i16>,
    pub(crate) dya_before: Option<u16>,
    pub(crate) dya_after: Option<u16>,
    pub(crate) dyl_before: Option<u16>,
    pub(crate) dyl_after: Option<u16>,
    pub(crate) before_auto: Option<bool>,
    pub(crate) after_auto: Option<bool>,
    pub(crate) contextual_spacing: Option<bool>,
    pub(crate) line_spacing: Option<LineSpacing>,
    pub(crate) keep_lines: Option<bool>,
    pub(crate) keep_next: Option<bool>,
    pub(crate) page_break_before: Option<bool>,
    pub(crate) widow_control: Option<bool>,
    pub(crate) suppress_line_numbers: Option<bool>,
    pub(crate) suppress_auto_hyphens: Option<bool>,
    pub(crate) kinsoku: Option<bool>,
    pub(crate) word_wrap: Option<bool>,
    pub(crate) overflow_punct: Option<bool>,
    pub(crate) top_line_punct: Option<bool>,
    pub(crate) auto_space_de: Option<bool>,
    pub(crate) auto_space_dn: Option<bool>,
    pub(crate) adjust_right_ind: Option<bool>,
    pub(crate) mirror_indents: Option<bool>,
    pub(crate) snap_to_grid: Option<bool>,
    pub(crate) bidi: Option<bool>,
    /// Vertical font alignment on line (`sprmPWAlignFont`, `0x4439`).
    pub(crate) text_align: Option<u16>,
    pub(crate) outline_lvl: Option<u8>,
    pub(crate) borders: ParaBorders,
    pub(crate) shading: Option<ShadingDef>,
    pub(crate) frame: FrameProps,
    /// Custom tab stops added or cleared by `sprmPChgTabsPapx` / `sprmPChgTabs`.
    pub(crate) tabs: Vec<TabStop>,
    /// Bitmask of table-membership SPRM flags (`FLAG_IN_TABLE`, `FLAG_TTP`, `FLAG_INNER_CELL`, `FLAG_INNER_TTP`).
    pub(crate) table_flags: u8,
    /// Table nesting depth (`sprmPItap`, `0x6649`); defaults to 1 if `in_table` is true.
    pub(crate) itap: Option<u32>,
    /// List level 0..=8 (`sprmPIlvl`, `0x260A`).
    pub(crate) ilvl: Option<u8>,
    /// 1-based list override index into `PlfLfo` (`sprmPIlfo`, `0x460B`).
    pub(crate) ilfo: Option<u16>,
}

const FLAG_IN_TABLE: u8 = 1 << 0;
const FLAG_TTP: u8 = 1 << 1;
const FLAG_INNER_CELL: u8 = 1 << 2;
const FLAG_INNER_TTP: u8 = 1 << 3;

impl ParaProps {
    pub(crate) const fn is_ttp(&self) -> bool {
        (self.table_flags & FLAG_TTP) != 0
    }

    pub(crate) const fn is_inner_cell(&self) -> bool {
        (self.table_flags & FLAG_INNER_CELL) != 0
    }

    pub(crate) const fn is_inner_ttp(&self) -> bool {
        (self.table_flags & FLAG_INNER_TTP) != 0
    }

    /// Resolves logical OOXML justification, flipping legacy physical `sprmPJc80` under `bidi`.
    pub(crate) const fn resolved_jc(&self, is_bidi: bool) -> Option<u8> {
        if self.jc.is_some() {
            return self.jc;
        }
        match (self.jc_80, is_bidi) {
            (Some(0), true) => Some(2),
            (Some(2), true) => Some(0),
            (jc, _) => jc,
        }
    }

    /// Resolves logical start indent (`w:ind/@w:left`), swapping legacy physical indents under `bidi`.
    pub(crate) const fn resolved_dxa_left(&self, is_bidi: bool) -> Option<i16> {
        if self.dxa_left.is_some() {
            return self.dxa_left;
        }
        if is_bidi {
            self.dxa_right_80
        } else {
            self.dxa_left_80
        }
    }

    /// Resolves logical end indent (`w:ind/@w:right`), swapping legacy physical indents under `bidi`.
    pub(crate) const fn resolved_dxa_right(&self, is_bidi: bool) -> Option<i16> {
        if self.dxa_right.is_some() {
            return self.dxa_right;
        }
        if is_bidi {
            self.dxa_left_80
        } else {
            self.dxa_right_80
        }
    }

    /// Effective table nesting depth (`0` outside tables, `1` outer table, `2+` nested).
    pub(crate) fn table_depth(&self) -> u32 {
        if let Some(d) = self.itap {
            d
        } else if (self.table_flags & (FLAG_INNER_CELL | FLAG_INNER_TTP)) != 0 {
            2
        } else {
            u32::from((self.table_flags & (FLAG_IN_TABLE | FLAG_TTP)) != 0)
        }
    }
}

/// Explicit uneven column definition (`sprmSDxaColWidth` / `sprmSDxaColSpacing`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ColDef {
    pub(crate) width: u16,
    pub(crate) space: u16,
}

const SECT_FLAG_TITLE_PAGE: u8 = 1 << 0;
const SECT_FLAG_PGN_RESTART: u8 = 1 << 1;
const SECT_FLAG_UNEVEN_COLS: u8 = 1 << 2;
const SECT_FLAG_BIDI: u8 = 1 << 3;
const SECT_FLAG_RTL_GUTTER: u8 = 1 << 4;
const SECT_FLAG_LINE_BETWEEN: u8 = 1 << 5;
const SECT_FLAG_NO_ENDNOTE: u8 = 1 << 6;

/// Decoded section properties (`SEPX`, `[MS-DOC]` section 2.6.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SectProps {
    pub(crate) xa_page: u16,
    pub(crate) ya_page: u16,
    /// `1` = portrait, `2` = landscape (`sprmSBOrientation`).
    pub(crate) orientation: u8,
    pub(crate) dxa_left: u16,
    pub(crate) dxa_right: u16,
    pub(crate) dya_top: i16,
    pub(crate) dya_bottom: i16,
    pub(crate) dza_gutter: u16,
    pub(crate) dya_hdr_top: u16,
    pub(crate) dya_hdr_bottom: u16,
    pub(crate) col_count: u16,
    pub(crate) col_space: u16,
    /// Per-column widths/spacings when `sprmSFEvenlySpaced == 0`.
    pub(crate) col_defs: Vec<ColDef>,
    /// Section break code (`sprmSBkc`: 0=continuous, 1=nextColumn, 2=nextPage, 3=evenPage, 4=oddPage).
    pub(crate) break_code: u8,
    /// Bitmask of `SECT_FLAG_TITLE_PAGE`, `SECT_FLAG_PGN_RESTART`, `SECT_FLAG_UNEVEN_COLS`, `SECT_FLAG_BIDI`.
    flags: u8,
    /// Starting page number when `pgn_restart` is true (`sprmSPgnStart97`, `0x501C`).
    pub(crate) pgn_start: Option<u16>,
    /// Page number format (`sprmSNfcPgn`, `0x300E`).
    pub(crate) nfc_pgn: Option<u8>,
    /// Vertical page alignment (`sprmSVjc`, `0x301A`).
    pub(crate) vjc: Option<u8>,
    /// Document grid line pitch in twips (`sprmSDyaLinePitch`, `0x9031`).
    pub(crate) dya_line_pitch: Option<u16>,
    /// Document grid character pitch (`sprmSDxtCharSpace`, `0x7030`).
    pub(crate) dxt_char_space: Option<i32>,
    /// Document grid mode (`sprmSClm`, `0x5032`: 0=default, 1=linesAndChars, 2=lines, 3=snapToChars).
    pub(crate) clm: Option<u16>,
    /// Page borders (`sprmSBrc*`) and properties (`sprmSPgbProp`, `0x522F`).
    pub(crate) page_borders: CellBorders,
    pub(crate) pgb_prop: Option<u16>,
    /// Line numbering (`sprmSNLnnMod` `0x5015`, `sprmSDxaLnn` `0x9016`, `sprmSLnc` `0x3013`, `sprmSLnnMin` `0x501B`).
    pub(crate) lnn_mod: Option<u16>,
    pub(crate) dxa_lnn: Option<u16>,
    pub(crate) lnc: Option<u8>,
    pub(crate) lnn_min: Option<u16>,
    /// Section text flow (`sprmSTextFlow`, `0x5033`: 0=lrTb, 1=tbRl, 3=btLr, 4=lrTbV, 5=tbRlV).
    pub(crate) text_flow: Option<u16>,
    /// Section-level footnote numbering overrides (`sprmSRncFtn`/`sprmSNFtn`/`sprmSNfcFtnRef`).
    pub(crate) footnote_pr: crate::dop::NoteNumProps,
    /// Section-level endnote numbering overrides (`sprmSRncEdn`/`sprmSNEdn`/`sprmSNfcEdnRef`).
    pub(crate) endnote_pr: crate::dop::NoteNumProps,
}

impl Default for SectProps {
    fn default() -> Self {
        // [MS-DOC] default US Letter page with Word 97-2003 default margins (1.25 in L/R, 1 in T/B).
        Self {
            xa_page: 12_240,
            ya_page: 15_840,
            orientation: 1,
            dxa_left: 1_800,
            dxa_right: 1_800,
            dya_top: 1_440,
            dya_bottom: 1_440,
            dza_gutter: 0,
            dya_hdr_top: 720,
            dya_hdr_bottom: 720,
            col_count: 1,
            col_space: 720,
            col_defs: Vec::new(),
            break_code: 2,
            flags: 0,
            pgn_start: None,
            nfc_pgn: None,
            vjc: None,
            dya_line_pitch: None,
            dxt_char_space: None,
            clm: None,
            page_borders: CellBorders::default(),
            pgb_prop: None,
            lnn_mod: None,
            dxa_lnn: None,
            lnc: None,
            lnn_min: None,
            text_flow: None,
            footnote_pr: crate::dop::NoteNumProps::default(),
            endnote_pr: crate::dop::NoteNumProps::default(),
        }
    }
}

impl SectProps {
    pub(crate) const fn title_page(&self) -> bool {
        (self.flags & SECT_FLAG_TITLE_PAGE) != 0
    }

    pub(crate) const fn pgn_restart(&self) -> bool {
        (self.flags & SECT_FLAG_PGN_RESTART) != 0
    }

    pub(crate) const fn uneven_cols(&self) -> bool {
        (self.flags & SECT_FLAG_UNEVEN_COLS) != 0
    }

    pub(crate) const fn bidi(&self) -> bool {
        (self.flags & SECT_FLAG_BIDI) != 0
    }

    pub(crate) const fn rtl_gutter(&self) -> bool {
        (self.flags & SECT_FLAG_RTL_GUTTER) != 0
    }

    pub(crate) const fn line_between(&self) -> bool {
        (self.flags & SECT_FLAG_LINE_BETWEEN) != 0
    }

    pub(crate) const fn no_endnote(&self) -> bool {
        (self.flags & SECT_FLAG_NO_ENDNOTE) != 0
    }
}

/// One decoded `SPRM` opcode and its raw operand slice.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sprm<'a> {
    pub(crate) opcode: u16,
    pub(crate) operand: &'a [u8],
}

/// Iterates over `SPRM`s inside a `grpprl` byte slice per `[MS-DOC]` section 2.6.1.
pub(crate) fn iter_sprms(grpprl: &[u8]) -> Vec<Sprm<'_>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 2 <= grpprl.len() {
        let Ok(opcode) = read_u16(grpprl, pos, "sprm opcode") else {
            break;
        };
        pos += 2;
        let spra = (opcode >> 13) & 0x07;
        let Some((op_start, op_len)) = sprm_operand_span(grpprl, pos, opcode, spra) else {
            break;
        };
        let Some(end) = op_start.checked_add(op_len) else {
            break;
        };
        let Some(operand) = grpprl.get(op_start..end) else {
            break;
        };
        out.push(Sprm { opcode, operand });
        pos = end;
    }
    out
}

fn sprm_operand_span(grpprl: &[u8], pos: usize, opcode: u16, spra: u16) -> Option<(usize, usize)> {
    match spra {
        0 | 1 => Some((pos, 1)),
        2 | 4 | 5 => Some((pos, 2)),
        3 => Some((pos, 4)),
        7 => Some((pos, 3)),
        6 => variable_sprm_span(grpprl, pos, opcode),
        _ => None,
    }
}

fn variable_sprm_span(grpprl: &[u8], pos: usize, opcode: u16) -> Option<(usize, usize)> {
    // sprmTDefTable (0xD608, [MS-DOC] section 2.9.286 TDefTableOperand):
    // 2-byte cb equals total TDefTableOperand size minus 1, so bytes after cb have length cb - 1.
    if opcode == 0xD608 {
        let cb = usize::from(read_u16(grpprl, pos, "sprmTDefTable cb").ok()?);
        return Some((pos + 2, cb.checked_sub(1)?));
    }
    let cb = usize::from(read_u8(grpprl, pos, "sprm var cb").ok()?);
    if opcode == 0xC615 && cb == 255 {
        return chg_tabs_extended_span(grpprl, pos);
    }
    Some((pos + 1, cb))
}

fn chg_tabs_extended_span(grpprl: &[u8], pos: usize) -> Option<(usize, usize)> {
    let c_del = usize::from(read_u8(grpprl, pos + 1, "sprmPChgTabs cDel").ok()?);
    let del_bytes = c_del.checked_mul(4)?;
    let add_off = pos.checked_add(2)?.checked_add(del_bytes)?;
    let c_add = usize::from(read_u8(grpprl, add_off, "sprmPChgTabs cAdd").ok()?);
    let add_bytes = c_add.checked_mul(3)?;
    let total = 2usize.checked_add(del_bytes)?.checked_add(add_bytes)?;
    Some((pos + 1, total))
}

/// Decodes a `[MS-DOC]` `ToggleOperand` byte (`0` = off, `1` = on, `128` = inherit, `129` = invert).
fn apply_toggle(slot: &mut Option<ToggleVal>, byte: u8) {
    match byte {
        0 => *slot = Some(ToggleVal::Off),
        1 => *slot = Some(ToggleVal::On),
        128 => *slot = None,
        129 => {
            *slot = match *slot {
                None => Some(ToggleVal::Invert),
                Some(ToggleVal::Invert) => None,
                Some(ToggleVal::On) => Some(ToggleVal::Off),
                Some(ToggleVal::Off) => Some(ToggleVal::On),
            };
        }
        _ => {}
    }
}

/// Shared `grpprl` application across character, paragraph, and section properties.
pub(crate) trait ApplySprm {
    /// Applies a single decoded [`Sprm`].
    fn apply_sprm(&mut self, sprm: Sprm<'_>);

    /// Applies every `SPRM` in `grpprl` in order.
    fn apply_grpprl(&mut self, grpprl: &[u8]) {
        for sprm in iter_sprms(grpprl) {
            self.apply_sprm(sprm);
        }
    }
}

impl ApplySprm for CharProps {
    /// Applies every `SPRM` in `grpprl` in order, except that `sprmCIco` counts for nothing in
    /// a `grpprl` that holds `sprmCCv`: Word takes the RGB color, before or after the palette
    /// color.
    fn apply_grpprl(&mut self, grpprl: &[u8]) {
        let sprms = iter_sprms(grpprl);
        let has_cv = sprms.iter().any(|sprm| sprm.opcode == SPRM_C_CV);
        for sprm in sprms {
            if !(has_cv && sprm.opcode == SPRM_C_ICO) {
                self.apply_sprm(sprm);
            }
        }
    }

    fn apply_sprm(&mut self, sprm: Sprm<'_>) {
        if self.apply_toggle_sprm(sprm) {
            return;
        }
        let op = sprm.operand;
        match sprm.opcode {
            0x2A33 => self.reset_formatting(),
            0x4A30 => {
                if let Ok(istd) = read_u16(op, 0, "sprmCIstd") {
                    self.reset_formatting();
                    self.istd = Some(istd);
                }
            }
            0x2A3E => self.kul = read_u8(op, 0, "sprmCKul").ok(),
            0x4A43 => self.hps = read_u16(op, 0, "sprmCHps").ok(),
            0x4A61 => self.hps_bi = read_u16(op, 0, "sprmCHpsBi").ok(),
            0x484B => self.kern = read_u16(op, 0, "sprmCKern").ok(),
            0x4845 => self.pos_hps = read_i16(op, 0, "sprmCHpsPos").ok(),
            0x2A48 => self.iss = read_u8(op, 0, "sprmCIss").ok(),
            SPRM_C_ICO => self.apply_ico(op),
            SPRM_C_CV => self.apply_cv(op),
            0x2A0C => self.apply_highlight(op),
            0x4A4F => self.ftc_ascii = read_u16(op, 0, "sprmCRgFtc0").ok(),
            0x4A3D => {
                if let Ok(ftc) = read_u16(op, 0, "sprmCFtcDefault") {
                    self.ftc_ascii.get_or_insert(ftc);
                    self.ftc_fe.get_or_insert(ftc);
                    self.ftc_other.get_or_insert(ftc);
                }
            }
            0x4A50 => self.ftc_fe = read_u16(op, 0, "sprmCRgFtc1").ok(),
            0x4A51 => self.ftc_other = read_u16(op, 0, "sprmCRgFtc2").ok(),
            0x4A5E => self.ftc_bi = read_u16(op, 0, "sprmCFtcBi").ok(),
            0x286F => self.font_hint = read_u8(op, 0, "sprmCFIdctHint").ok(),
            0x4A41 | 0x486D | 0x4873 => self.lid = read_u16(op, 0, "sprmCRgLid0").ok(),
            0x486E | 0x4874 => self.lid_fe = read_u16(op, 0, "sprmCRgLid1").ok(),
            0x485F => self.lid_bi = read_u16(op, 0, "sprmCLidBi").ok(),
            0x8840 => self.dxa_space = read_i16(op, 0, "sprmCDxaSpace").ok(),
            0x4852 => self.char_scale = read_u16(op, 0, "sprmCCharScale").ok(),
            0x6A09 => {
                if let (Ok(ftc), Ok(ch)) = (
                    read_u16(op, 0, "sprmCSymbol ftc"),
                    read_u16(op, 2, "sprmCSymbol xch"),
                ) {
                    self.symbol = Some((ftc, ch));
                }
            }
            0x4806 => self.shading = parse_shd80(op, 0),
            0xCA71 => self.shading = parse_shd_new(op, 0),
            0x6865 => self.border = parse_brc80(op, 0),
            0xCA72 => self.border = parse_brc_new(op, 0),
            0x0801 => self.ins_rmark = read_u8(op, 0, "sprmCFRMarkIns").is_ok_and(|b| b != 0),
            0x0800 => self.del_rmark = read_u8(op, 0, "sprmCFRMarkDel").is_ok_and(|b| b != 0),
            0x4804 => self.ibst_rmark = read_i16(op, 0, "sprmCIbstRMark").ok(),
            0x4863 => self.ibst_rmark_del = read_i16(op, 0, "sprmCIbstRMarkDel").ok(),
            0x6805 => self.dttm_rmark = read_u32(op, 0, "sprmCDttmRMark").ok(),
            0x6864 => self.dttm_rmark_del = read_u32(op, 0, "sprmCDttmRMarkDel").ok(),
            0x6816 => self.rsid_text = read_u32(op, 0, "sprmCRsidText").ok(),
            0x6815 => self.rsid_prop = read_u32(op, 0, "sprmCRsidProp").ok(),
            0x6817 => self.rsid_del = read_u32(op, 0, "sprmCRsidRMDel").ok(),
            0x0855 => self.spec = read_u8(op, 0, "sprmCFSpec").is_ok_and(|b| b != 0),
            0x6A03 => self.pic_location = read_u32(op, 0, "sprmCPicLocation").ok(),
            0x6887 => self.pic_bullet_idx = read_i32(op, 0, "sprmCPbiIBullet").ok(),
            0x4888 => self.pic_bullet_flags = read_u16(op, 0, "sprmCPbiGrf").ok(),
            _ => {}
        }
    }
}

impl CharProps {
    /// Returns the 0-based picture bullet index when `sprmCPbiGrf` bit 0 (`fPicBullet`) is set
    /// and `sprmCPbiIBullet` holds a non-negative index.
    pub(crate) fn pic_bullet_id(&self) -> Option<usize> {
        let flags = self.pic_bullet_flags?;
        if (flags & 0x0001) == 0 {
            return None;
        }
        usize::try_from(self.pic_bullet_idx?).ok()
    }
    /// Resets visual character formatting back to inherited defaults per `[MS-DOC]` section 2.6.1
    /// (`sprmCPlain` `0x2A33` and `sprmCIstd` `0x4A30`), preserving structural flags (`fSpec`,
    /// `pic_location`, `symbol`) and revision metadata.
    fn reset_formatting(&mut self) {
        let preserved = Self {
            symbol: self.symbol,
            ins_rmark: self.ins_rmark,
            del_rmark: self.del_rmark,
            ibst_rmark: self.ibst_rmark,
            ibst_rmark_del: self.ibst_rmark_del,
            dttm_rmark: self.dttm_rmark,
            dttm_rmark_del: self.dttm_rmark_del,
            rsid_text: self.rsid_text,
            rsid_prop: self.rsid_prop,
            rsid_del: self.rsid_del,
            spec: self.spec,
            pic_location: self.pic_location,
            ..Self::default()
        };
        *self = preserved;
    }

    fn apply_toggle_sprm(&mut self, sprm: Sprm<'_>) -> bool {
        let slot = match sprm.opcode {
            0x0835 => &mut self.bold,
            0x085C => &mut self.bold_bi,
            0x0836 => &mut self.italic,
            0x085D => &mut self.italic_bi,
            0x0837 => &mut self.strike,
            0x2A53 => &mut self.dstrike,
            0x083A => &mut self.small_caps,
            0x083B => &mut self.caps,
            0x083C => &mut self.vanish,
            0x085A => &mut self.rtl,
            0x0882 => &mut self.cs,
            _ => return false,
        };
        if let Ok(b) = read_u8(sprm.operand, 0, "sprm toggle") {
            apply_toggle(slot, b);
        }
        true
    }

    fn apply_ico(&mut self, op: &[u8]) {
        if let Ok(ico) = read_u8(op, 0, "sprmCIco") {
            self.color = match ico {
                0 => Some(TextColor::Auto),
                _ => ICO_PALETTE
                    .get(usize::from(ico) - 1)
                    .map(|rgb| TextColor::Rgb((*rgb).to_owned())),
            };
        }
    }

    fn apply_cv(&mut self, op: &[u8]) {
        // COLORREF: byte 0 = R, byte 1 = G, byte 2 = B, byte 3 = 0x00 (or 0xFF for auto).
        if let Ok(cv) = read_u32(op, 0, "sprmCCv") {
            let f_auto = (cv >> 24) & 0xFF;
            self.color = Some(if f_auto == 0xFF {
                TextColor::Auto
            } else {
                let r = cv & 0xFF;
                let g = (cv >> 8) & 0xFF;
                let b = (cv >> 16) & 0xFF;
                TextColor::Rgb(format!("{r:02X}{g:02X}{b:02X}"))
            });
        }
    }

    fn apply_highlight(&mut self, op: &[u8]) {
        if let Ok(ico) = read_u8(op, 0, "sprmCHighlight") {
            self.highlight = ICO_HIGHLIGHT.get(usize::from(ico)).copied().flatten();
        }
    }
}

impl ApplySprm for ParaProps {
    fn apply_sprm(&mut self, sprm: Sprm<'_>) {
        if self.apply_indent_spacing_sprm(sprm)
            || self.apply_border_shd_frame_sprm(sprm)
            || self.apply_flag_sprm(sprm)
        {
            return;
        }
        let op = sprm.operand;
        match sprm.opcode {
            0x4600 => {
                if let Ok(istd) = read_u16(op, 0, "sprmPIstd") {
                    self.istd = istd;
                }
            }
            0x2403 => self.jc_80 = read_u8(op, 0, "sprmPJc80").ok(),
            0x2461 => self.jc = read_u8(op, 0, "sprmPJc").ok(),
            0x4439 => self.text_align = read_u16(op, 0, "sprmPWAlignFont").ok(),
            0x2640 => self.outline_lvl = read_u8(op, 0, "sprmPOutlineLvl").ok(),
            0x2416 | 0x2417 | 0x6649 | 0x244B | 0x244C | 0x260A | 0x460B => {
                self.apply_table_list_sprm(sprm);
            }
            0xC60D => self.apply_chg_tabs(op, false),
            0xC615 => self.apply_chg_tabs(op, true),
            _ => {}
        }
    }
}

impl ParaProps {
    fn apply_indent_spacing_sprm(&mut self, sprm: Sprm<'_>) -> bool {
        let op = sprm.operand;
        match sprm.opcode {
            0x840F => self.dxa_left_80 = read_i16(op, 0, "sprmPDxaLeft80").ok(),
            0x845E => self.dxa_left = read_i16(op, 0, "sprmPDxaLeft").ok(),
            0x840E => self.dxa_right_80 = read_i16(op, 0, "sprmPDxaRight80").ok(),
            0x845D => self.dxa_right = read_i16(op, 0, "sprmPDxaRight").ok(),
            0x8411 | 0x8460 => self.dxa_left1 = read_i16(op, 0, "sprmPDxaLeft1").ok(),
            0x4456 => self.dxc_left = read_i16(op, 0, "sprmPDxcLeft").ok(),
            0x4455 => self.dxc_right = read_i16(op, 0, "sprmPDxcRight").ok(),
            0x4457 => self.dxc_left1 = read_i16(op, 0, "sprmPDxcLeft1").ok(),
            0xA413 => {
                self.dya_before = read_u16(op, 0, "sprmPDyaBefore").ok();
                self.before_auto = Some(false);
            }
            0xA414 => {
                self.dya_after = read_u16(op, 0, "sprmPDyaAfter").ok();
                self.after_auto = Some(false);
            }
            0x4458 => {
                self.dyl_before = read_u16(op, 0, "sprmPDylBefore").ok();
                self.before_auto = Some(false);
            }
            0x4459 => {
                self.dyl_after = read_u16(op, 0, "sprmPDylAfter").ok();
                self.after_auto = Some(false);
            }
            0x6412 => {
                if let (Ok(dya_line), Ok(f_mult)) = (
                    read_i16(op, 0, "LSPD dyaLine"),
                    read_u16(op, 2, "LSPD fMult"),
                ) {
                    self.line_spacing = Some(LineSpacing {
                        dya_line,
                        mult_linespace: f_mult != 0,
                    });
                }
            }
            _ => return false,
        }
        true
    }

    fn apply_border_shd_frame_sprm(&mut self, sprm: Sprm<'_>) -> bool {
        let op = sprm.operand;
        match sprm.opcode {
            0x261B => self.frame.pc = read_u8(op, 0, "sprmPPc").ok(),
            0x8418 => self.frame.dxa_abs = read_i16(op, 0, "sprmPDxaAbs").ok(),
            0x8419 => self.frame.dya_abs = read_i16(op, 0, "sprmPDyaAbs").ok(),
            0x841A => self.frame.dxa_width = read_u16(op, 0, "sprmPDxaWidth").ok(),
            0x442B => self.frame.w_height = read_u16(op, 0, "sprmPWHeightAbs").ok(),
            0x842E => self.frame.dya_from_text = read_u16(op, 0, "sprmPDyaFromText").ok(),
            0x842F => self.frame.dxa_from_text = read_u16(op, 0, "sprmPDxaFromText").ok(),
            0x2423 => self.frame.wrap = read_u8(op, 0, "sprmPWr").ok(),
            0x442D => self.shading = parse_shd80(op, 0),
            0xC64D => self.shading = parse_shd_new(op, 0),
            0x6424 => self.borders.top = parse_brc80(op, 0),
            0x6425 => self.borders.left = parse_brc80(op, 0),
            0x6426 => self.borders.bottom = parse_brc80(op, 0),
            0x6427 => self.borders.right = parse_brc80(op, 0),
            0x6428 => self.borders.between = parse_brc80(op, 0),
            0x6429 => self.borders.bar = parse_brc80(op, 0),
            0xC64E => self.borders.top = parse_brc_new(op, 0),
            0xC64F => self.borders.left = parse_brc_new(op, 0),
            0xC650 => self.borders.bottom = parse_brc_new(op, 0),
            0xC651 => self.borders.right = parse_brc_new(op, 0),
            0xC652 => self.borders.between = parse_brc_new(op, 0),
            0xC653 => self.borders.bar = parse_brc_new(op, 0),
            _ => return false,
        }
        true
    }

    fn apply_flag_sprm(&mut self, sprm: Sprm<'_>) -> bool {
        let slot = match sprm.opcode {
            0x2405 => &mut self.keep_lines,
            0x2406 => &mut self.keep_next,
            0x2407 => &mut self.page_break_before,
            0x240C => &mut self.suppress_line_numbers,
            0x242A => &mut self.suppress_auto_hyphens,
            0x2431 => &mut self.widow_control,
            0x2433 => &mut self.kinsoku,
            0x2434 => &mut self.word_wrap,
            0x2435 => &mut self.overflow_punct,
            0x2436 => &mut self.top_line_punct,
            0x2437 => &mut self.auto_space_de,
            0x2438 => &mut self.auto_space_dn,
            0x2441 => &mut self.bidi,
            // [MS-DOC] section 2.6.3: `sprmPFUsePgsuSettings` (`0x2447`) -> `w:snapToGrid`,
            // `sprmPFMirrorIndents` (`0x2470`) -> `w:mirrorIndents`.
            0x2447 => &mut self.snap_to_grid,
            0x2448 => &mut self.adjust_right_ind,
            0x245B => &mut self.before_auto,
            0x245C => &mut self.after_auto,
            0x246D => &mut self.contextual_spacing,
            0x2470 => &mut self.mirror_indents,
            _ => return false,
        };
        *slot = read_u8(sprm.operand, 0, "para flag").ok().map(|b| b != 0);
        true
    }
    fn apply_chg_tabs(&mut self, op: &[u8], with_close_tol: bool) {
        // [MS-DOC] section 2.6.1: `sprmPChgTabsPapx` (`0xC60D`, `!with_close_tol`) specifies the
        // full PAPX tab-stop modification table, superseding any earlier `0xC60D` in the same
        // `grpprl`; `sprmPChgTabs` (`0xC615`, `with_close_tol`) applies incremental deltas.
        if !with_close_tol {
            self.tabs.clear();
        }
        let Ok(c_del) = read_u8(op, 0, "chgTabs itbdDelMax") else {
            return;
        };
        let n_del = usize::from(c_del);
        for i in 0..n_del {
            if let Ok(pos) = read_i16(op, 1 + i * 2, "chgTabs dxaDel") {
                self.tabs.retain(|t| t.pos != pos);
                self.tabs.push(TabStop {
                    pos,
                    val: "clear",
                    leader: None,
                });
            }
        }
        let del_bytes = if with_close_tol { n_del * 4 } else { n_del * 2 };
        let add_off = 1 + del_bytes;
        let Ok(c_add) = read_u8(op, add_off, "chgTabs itbdAddMax") else {
            return;
        };
        let n_add = usize::from(c_add);
        let pos_base = add_off + 1;
        let tbd_base = pos_base + n_add * 2;
        for i in 0..n_add {
            let Ok(pos) = read_i16(op, pos_base + i * 2, "chgTabs dxaAdd") else {
                break;
            };
            let tbd = read_u8(op, tbd_base + i, "chgTabs tbd").unwrap_or(0);
            let Some(val) = ooxml_tab_jc(tbd & 0x07) else {
                continue;
            };
            let leader = ooxml_tab_leader((tbd >> 3) & 0x07);
            self.tabs.retain(|t| t.pos != pos);
            self.tabs.push(TabStop { pos, val, leader });
        }
    }

    fn apply_table_list_sprm(&mut self, sprm: Sprm<'_>) {
        let op = sprm.operand;
        match sprm.opcode {
            0x2416 => {
                set_bit_flag(
                    &mut self.table_flags,
                    FLAG_IN_TABLE,
                    read_u8(op, 0, "sprmPFInTable").is_ok_and(|b| b != 0),
                );
            }
            0x2417 => {
                set_bit_flag(
                    &mut self.table_flags,
                    FLAG_TTP,
                    read_u8(op, 0, "sprmPFTtp").is_ok_and(|b| b != 0),
                );
            }
            0x6649 => self.itap = read_u32(op, 0, "sprmPItap").ok(),
            0x244B => {
                set_bit_flag(
                    &mut self.table_flags,
                    FLAG_INNER_CELL,
                    read_u8(op, 0, "sprmPFInnerTableCell").is_ok_and(|b| b != 0),
                );
            }
            0x244C => {
                set_bit_flag(
                    &mut self.table_flags,
                    FLAG_INNER_TTP,
                    read_u8(op, 0, "sprmPFInnerTtp").is_ok_and(|b| b != 0),
                );
            }
            0x260A => self.ilvl = read_u8(op, 0, "sprmPIlvl").ok(),
            0x460B => self.ilfo = read_u16(op, 0, "sprmPIlfo").ok(),
            _ => {}
        }
    }
}

impl ApplySprm for SectProps {
    fn apply_sprm(&mut self, sprm: Sprm<'_>) {
        if self.apply_u16_sprm(sprm)
            || self.apply_col_border_sprm(sprm)
            || self.apply_note_sprm(sprm)
        {
            return;
        }
        let op = sprm.operand;
        match sprm.opcode {
            0x301D => {
                self.orientation = read_u8(op, 0, "sprmSBOrientation").unwrap_or(self.orientation);
            }
            0x3009 => self.break_code = read_u8(op, 0, "sprmSBkc").unwrap_or(self.break_code),
            0x300A => set_bit_flag(
                &mut self.flags,
                SECT_FLAG_TITLE_PAGE,
                read_u8(op, 0, "sprmSFTitlePage").is_ok_and(|b| b != 0),
            ),
            0x3011 => set_bit_flag(
                &mut self.flags,
                SECT_FLAG_PGN_RESTART,
                read_u8(op, 0, "sprmSFPgnRestart").is_ok_and(|b| b != 0),
            ),
            0x3019 => set_bit_flag(
                &mut self.flags,
                SECT_FLAG_LINE_BETWEEN,
                read_u8(op, 0, "sprmSLBetween").is_ok_and(|b| b != 0),
            ),
            0x3228 => set_bit_flag(
                &mut self.flags,
                SECT_FLAG_BIDI,
                read_u8(op, 0, "sprmSFBiDi").is_ok_and(|b| b != 0),
            ),
            0x322A => set_bit_flag(
                &mut self.flags,
                SECT_FLAG_RTL_GUTTER,
                read_u8(op, 0, "sprmSFRTLGutter").is_ok_and(|b| b != 0),
            ),
            0x5033 => self.text_flow = read_u16(op, 0, "sprmSTextFlow").ok(),
            0x501C => self.pgn_start = read_u16(op, 0, "sprmSPgnStart97").ok(),
            0x5015 => self.lnn_mod = read_u16(op, 0, "sprmSNLnnMod").ok(),
            0x9016 => self.dxa_lnn = read_u16(op, 0, "sprmSDxaLnn").ok(),
            0x3013 => self.lnc = read_u8(op, 0, "sprmSLnc").ok(),
            0x501B => self.lnn_min = read_u16(op, 0, "sprmSLnnMin").ok(),
            0x300E => self.nfc_pgn = read_u8(op, 0, "sprmSNfcPgn").ok(),
            0x301A => self.vjc = read_u8(op, 0, "sprmSVjc").ok(),
            0x9031 => self.dya_line_pitch = read_u16(op, 0, "sprmSDyaLinePitch").ok(),
            0x7030 => self.dxt_char_space = read_i32(op, 0, "sprmSDxtCharSpace").ok(),
            0x5032 => self.clm = read_u16(op, 0, "sprmSClm").ok(),
            0x9023 => self.dya_top = read_i16(op, 0, "sprmSDyaTop").unwrap_or(self.dya_top),
            0x9024 => {
                self.dya_bottom = read_i16(op, 0, "sprmSDyaBottom").unwrap_or(self.dya_bottom);
            }
            _ => {}
        }
    }
}

impl SectProps {
    fn apply_note_sprm(&mut self, sprm: Sprm<'_>) -> bool {
        let op = sprm.operand;
        match sprm.opcode {
            0x3012 => set_bit_flag(
                &mut self.flags,
                SECT_FLAG_NO_ENDNOTE,
                read_u8(op, 0, "sprmSFEndnote").is_ok_and(|b| b == 0),
            ),
            0x303C => self.footnote_pr.restart = read_u8(op, 0, "sprmSRncFtn").ok(),
            0x303E => self.endnote_pr.restart = read_u8(op, 0, "sprmSRncEdn").ok(),
            0x503F => {
                self.footnote_pr.start = read_u16(op, 0, "sprmSNFtn").ok().filter(|&n| n > 0);
            }
            0x5040 => self.footnote_pr.nfc = read_u16(op, 0, "sprmSNfcFtnRef").ok(),
            0x5041 => {
                self.endnote_pr.start = read_u16(op, 0, "sprmSNEdn").ok().filter(|&n| n > 0);
            }
            0x5042 => self.endnote_pr.nfc = read_u16(op, 0, "sprmSNfcEdnRef").ok(),
            _ => return false,
        }
        true
    }

    fn apply_col_border_sprm(&mut self, sprm: Sprm<'_>) -> bool {
        let op = sprm.operand;
        match sprm.opcode {
            0x500B => {
                if let Ok(v) = read_u16(op, 0, "sprmSCcolumns") {
                    self.col_count = v.saturating_add(1);
                }
            }
            0x3005 => set_bit_flag(
                &mut self.flags,
                SECT_FLAG_UNEVEN_COLS,
                read_u8(op, 0, "sprmSFEvenlySpaced").is_ok_and(|b| b == 0),
            ),
            0xF203 | 0xF204 => self.apply_col_metric(sprm.opcode == 0xF203, op),
            0x522F => self.pgb_prop = read_u16(op, 0, "sprmSPgbProp").ok(),
            0x702B => self.page_borders.top = parse_brc80(op, 0),
            0x702C => self.page_borders.left = parse_brc80(op, 0),
            0x702D => self.page_borders.bottom = parse_brc80(op, 0),
            0x702E => self.page_borders.right = parse_brc80(op, 0),
            0xD234 => self.page_borders.top = parse_brc_new(op, 0),
            0xD235 => self.page_borders.left = parse_brc_new(op, 0),
            0xD236 => self.page_borders.bottom = parse_brc_new(op, 0),
            0xD237 => self.page_borders.right = parse_brc_new(op, 0),
            _ => return false,
        }
        true
    }

    fn apply_col_metric(&mut self, is_width: bool, op: &[u8]) {
        let (Ok(idx), Ok(val)) = (read_u8(op, 0, "col idx"), read_u16(op, 1, "col val")) else {
            return;
        };
        let i = usize::from(idx);
        if i >= 45 {
            return;
        }
        if self.col_defs.len() <= i {
            self.col_defs.resize(i + 1, ColDef::default());
        }
        if let Some(col) = self.col_defs.get_mut(i) {
            if is_width {
                col.width = val;
            } else {
                col.space = val;
            }
        }
    }

    fn apply_u16_sprm(&mut self, sprm: Sprm<'_>) -> bool {
        let slot = match sprm.opcode {
            0xB01F => &mut self.xa_page,
            0xB020 => &mut self.ya_page,
            0xB021 => &mut self.dxa_left,
            0xB022 => &mut self.dxa_right,
            0xB025 => &mut self.dza_gutter,
            0xB017 => &mut self.dya_hdr_top,
            0xB018 => &mut self.dya_hdr_bottom,
            0x900C => &mut self.col_space,
            _ => return false,
        };
        if let Ok(v) = read_u16(sprm.operand, 0, "sepx u16") {
            *slot = v;
        }
        true
    }
}

/// Maps `[MS-DOC]` `sprmCFIdctHint` (`0x286F`) to OOXML `w:rFonts/@w:hint`.
pub(crate) const fn ooxml_font_hint(hint: u8) -> Option<&'static str> {
    match hint {
        0 => Some("default"),
        1 => Some("eastAsia"),
        2 => Some("cs"),
        _ => None,
    }
}

/// Maps `[MS-DOC]` `sprmPWAlignFont` (`0x4439`) to OOXML `w:textAlignment/@w:val`.
pub(crate) const fn ooxml_text_alignment(val: u16) -> Option<&'static str> {
    match val {
        0 => Some("top"),
        1 => Some("center"),
        2 => Some("baseline"),
        3 => Some("bottom"),
        4 => Some("auto"),
        _ => None,
    }
}

/// Maps a Windows `LCID` (`[MS-LCID]`) to a BCP-47 tag for OOXML `<w:lang>`.
pub(crate) const fn lcid_to_bcp47(lcid: u16) -> Option<&'static str> {
    match lcid {
        0x0401 => Some("ar-SA"),
        0x0C01 => Some("ar-EG"),
        0x0402 => Some("bg-BG"),
        0x0404 => Some("zh-TW"),
        0x0804 => Some("zh-CN"),
        0x0C04 => Some("zh-HK"),
        0x0405 => Some("cs-CZ"),
        0x0406 => Some("da-DK"),
        0x0407 => Some("de-DE"),
        0x0408 => Some("el-GR"),
        0x0409 => Some("en-US"),
        0x0809 => Some("en-GB"),
        0x0C09 => Some("en-AU"),
        0x040A | 0x0C0A => Some("es-ES"),
        0x040B => Some("fi-FI"),
        0x040C => Some("fr-FR"),
        0x040D => Some("he-IL"),
        0x040E => Some("hu-HU"),
        0x0410 => Some("it-IT"),
        0x0411 => Some("ja-JP"),
        0x0412 => Some("ko-KR"),
        0x0413 => Some("nl-NL"),
        0x0414 => Some("nb-NO"),
        0x0415 => Some("pl-PL"),
        0x0416 => Some("pt-BR"),
        0x0816 => Some("pt-PT"),
        0x0418 => Some("ro-RO"),
        0x0419 => Some("ru-RU"),
        0x041A => Some("hr-HR"),
        0x041B => Some("sk-SK"),
        0x041D => Some("sv-SE"),
        0x041E => Some("th-TH"),
        0x041F => Some("tr-TR"),
        0x0420 => Some("ur-PK"),
        0x0422 => Some("uk-UA"),
        0x0424 => Some("sl-SI"),
        0x0425 => Some("et-EE"),
        0x0426 => Some("lv-LV"),
        0x0427 => Some("lt-LT"),
        0x0429 => Some("fa-IR"),
        0x042A => Some("vi-VN"),
        0x0439 => Some("hi-IN"),
        _ => primary_lcid_to_bcp47(lcid & 0x03FF),
    }
}

const fn primary_lcid_to_bcp47(primary: u16) -> Option<&'static str> {
    match primary {
        0x01 => Some("ar-SA"),
        0x04 => Some("zh-CN"),
        0x07 => Some("de-DE"),
        0x09 => Some("en-US"),
        0x0A => Some("es-ES"),
        0x0C => Some("fr-FR"),
        0x16 => Some("pt-PT"),
        0x1A => Some("sr-Latn-RS"),
        _ => None,
    }
}

/// Maps `[MS-DOC]` `Kul` underline code to an OOXML `w:u/@w:val`.
pub(crate) const fn ooxml_underline(kul: u8) -> Option<&'static str> {
    match kul {
        0 => Some("none"),
        1 => Some("single"),
        2 => Some("words"),
        3 => Some("double"),
        4 => Some("dotted"),
        6 => Some("thick"),
        7 => Some("dash"),
        9 => Some("dotDash"),
        10 => Some("dotDotDash"),
        11 => Some("wave"),
        _ => None,
    }
}

/// Maps `[MS-DOC]` paragraph justification `jc` (`sprmPJc` `0x2461`) to an OOXML `w:jc/@w:val`.
pub(crate) const fn ooxml_jc(jc: u8) -> Option<&'static str> {
    match jc {
        0 => Some("left"),
        1 => Some("center"),
        2 => Some("right"),
        3 => Some("both"),
        4 => Some("distribute"),
        5 => Some("mediumKashida"),
        7 => Some("highKashida"),
        8 => Some("lowKashida"),
        9 => Some("thaiDistribute"),
        _ => None,
    }
}

/// Maps `[MS-DOC]` `sprmSBkc` section break code to an OOXML `w:type/@w:val`.
pub(crate) const fn ooxml_sect_type(bkc: u8) -> &'static str {
    match bkc {
        0 => "continuous",
        1 => "nextColumn",
        3 => "evenPage",
        4 => "oddPage",
        _ => "nextPage",
    }
}

/// Maps `[MS-DOC]` `sprmSNfcPgn` to an OOXML `w:pgNumType/@w:fmt` value.
pub(crate) const fn ooxml_pgn_fmt(nfc: u8) -> Option<&'static str> {
    match nfc {
        0 => Some("decimal"),
        1 => Some("upperRoman"),
        2 => Some("lowerRoman"),
        3 => Some("upperLetter"),
        4 => Some("lowerLetter"),
        _ => None,
    }
}

/// Maps `[MS-DOC]` `sprmSVjc` vertical alignment to an OOXML `w:vAlign/@w:val` value.
pub(crate) const fn ooxml_sect_vjc(vjc: u8) -> Option<&'static str> {
    match vjc {
        0 => Some("top"),
        1 => Some("center"),
        2 => Some("both"),
        3 => Some("bottom"),
        _ => None,
    }
}

/// Maps `[MS-DOC]` `sprmSClm` document grid mode to an OOXML `w:docGrid/@w:type`.
pub(crate) const fn ooxml_doc_grid_type(clm: u16) -> Option<&'static str> {
    match clm {
        1 => Some("linesAndChars"),
        2 => Some("lines"),
        3 => Some("snapToChars"),
        _ => None,
    }
}

const fn ooxml_tab_jc(jc: u8) -> Option<&'static str> {
    match jc {
        0 => Some("left"),
        1 => Some("center"),
        2 => Some("right"),
        3 => Some("decimal"),
        4 => Some("bar"),
        6 => Some("num"),
        _ => None,
    }
}

const fn ooxml_tab_leader(tlc: u8) -> Option<&'static str> {
    match tlc {
        1 => Some("dot"),
        2 => Some("hyphen"),
        3 => Some("underscore"),
        4 => Some("heavy"),
        5 => Some("middleDot"),
        _ => None,
    }
}
