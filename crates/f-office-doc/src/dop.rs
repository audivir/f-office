//! `[MS-DOC]` Document Properties (`DOP`, sections 2.7.2–2.7.15) and OOXML `word/settings.xml`
//! `<w:compat>` translation (`compatibilityMode = 11`).

use std::fmt::Write as _;

use crate::bytes::{read_u16, read_u32};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

const FLAG_FACING_PAGES: u16 = 1 << 0;
const FLAG_MIRROR_MARGINS: u16 = 1 << 1;
const FLAG_HAS_COPTS_EXT: u16 = 1 << 2;
const FLAG_USE_FE_LAYOUT: u16 = 1 << 3;
const FLAG_AUTO_HYPHEN: u16 = 1 << 4;
const FLAG_DO_NOT_HYPHENATE_CAPS: u16 = 1 << 5;
const FLAG_GUTTER_AT_TOP: u16 = 1 << 6;
const FLAG_HAS_DOP: u16 = 1 << 7;

/// `[MS-DOC]` section 2.7.5 (`Dop2000`): Word 2000+ compatibility bits (`copts[1]` bits 0..=15)
/// that Word defaults to `true` when opening a pre-Word-2000 (`12 <= lcbDop < 520`) document.
const WW8_DEFAULT_COPTS_EXT1: u32 = 0x0000_DFDF;

/// Modern Word 97+ default mask for the five negative-sense bits in `Copts60`/`Copts80`
/// (`fLeaveBackslashAlone` bit 12, `fExpShRtn` bit 13, `fDntULTrlSpc` bit 14,
/// `fDntBlnSbDbWid` bit 15, `fDontMakeSpaceForUL` bit 20). When set to `1`, the legacy
/// OOXML `<w:compat>` quirk is OFF; when `0`, the legacy quirk is ON.
const DEFAULT_COPTS80: u32 = (1 << 12) | (1 << 13) | (1 << 14) | (1 << 15) | (1 << 20);

/// Footnote or endnote placement and numbering properties shared between `DOP`
/// (`[MS-DOC]` sections 2.7.2 & 2.7.4) and `SEPX` (`[MS-DOC]` section 2.6.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NoteNumProps {
    /// Placement (`fpc`: `0=sectEnd, 1=pageBottom, 2=beneathText`; `epc`: `0=sectEnd, 3=docEnd`).
    pub(crate) pos: Option<u8>,
    /// Numbering format code (`MSONFC`, `[MS-DOC]` section 2.9.150).
    pub(crate) nfc: Option<u16>,
    /// Starting number (`nFtn` / `nEdn`, `>= 1`).
    pub(crate) start: Option<u16>,
    /// Restart mode (`rnc`: `0=continuous, 1=eachSect, 2=eachPage`).
    pub(crate) restart: Option<u8>,
}

/// Emits `<w:footnotePr>` or `<w:endnotePr>` in ECMA-376 `CT_FtnProps` / `CT_EdnProps` order
/// (`pos`, `numFmt`, `numStart`, `numRestart`) when at least one property is present.
pub(crate) fn emit_note_pr(xml: &mut String, tag: &str, props: NoteNumProps, is_endnote: bool) {
    let pos = props.pos.and_then(|v| match (is_endnote, v) {
        (_, 0) => Some("sectEnd"),
        (false, 1) => Some("pageBottom"),
        (false, 2) => Some("beneathText"),
        (true, 3) => Some("docEnd"),
        _ => None,
    });
    let fmt = props
        .nfc
        .and_then(|v| u8::try_from(v).ok())
        .map(crate::lists::ooxml_num_fmt);
    let start = props.start.filter(|&n| n > 0);
    let restart = props.restart.and_then(|v| match (is_endnote, v) {
        (_, 0) => Some("continuous"),
        (_, 1) => Some("eachSect"),
        (false, 2) => Some("eachPage"),
        _ => None,
    });
    if pos.is_none() && fmt.is_none() && start.is_none() && restart.is_none() {
        return;
    }
    let _ = write!(xml, "<w:{tag}>");
    if let Some(p) = pos {
        let _ = write!(xml, "<w:pos w:val=\"{p}\"/>");
    }
    if let Some(f) = fmt {
        let _ = write!(xml, "<w:numFmt w:val=\"{f}\"/>");
    }
    if let Some(s) = start {
        let _ = write!(xml, "<w:numStart w:val=\"{s}\"/>");
    }
    if let Some(r) = restart {
        let _ = write!(xml, "<w:numRestart w:val=\"{r}\"/>");
    }
    let _ = write!(xml, "</w:{tag}>");
}

/// Parsed `[MS-DOC]` Document Properties subset for `word/settings.xml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DocProps {
    /// Default tab stop width in twips (`DopBase.dxaTab`, default 720 = 0.5 in).
    pub(crate) dxa_tab: u16,
    /// Hyphenation zone in twips (`DopBase.dxaHotZ`).
    pub(crate) dxa_hot_z: u16,
    /// Consecutive hyphenation limit (`DopBase.cConsecHypLim`, 0 = unlimited).
    pub(crate) c_consec_hyp_lim: u16,
    /// Bitmask of `FLAG_*` document booleans.
    flags: u16,
    /// `DopTypography` flags (`[MS-DOC]` section 2.7.10, offset 90) when `Dop97+` is present.
    dop_typo: Option<u16>,
    /// Document-level footnote placement and numbering (`DopBase` / `Dop97`).
    pub(crate) footnote_pr: NoteNumProps,
    /// Document-level endnote placement and numbering (`DopBase` / `Dop97`).
    pub(crate) endnote_pr: NoteNumProps,
    /// Word 95/97 compatibility bitmask (`Copts80`, offset 84 or `Copts60` at offset 8).
    pub(crate) copts80: u32,
    /// Word 2000–2003 extended compatibility bitmask (`Copts` bytes 4..8, offset 512).
    pub(crate) copts_ext1: u32,
    /// Word 2003 extended compatibility bitmask (`Copts` bytes 8..12, offset 516).
    pub(crate) copts_ext2: u32,
    /// Document East Asian language ID (`FibRgW97.lidFE`, `[MS-DOC]` section 2.5.5).
    pub(crate) lid_fe: u16,
}

impl Default for DocProps {
    fn default() -> Self {
        Self {
            dxa_tab: 720,
            dxa_hot_z: 0,
            c_consec_hyp_lim: 0,
            flags: 0,
            dop_typo: None,
            footnote_pr: NoteNumProps::default(),
            endnote_pr: NoteNumProps::default(),
            copts80: DEFAULT_COPTS80,
            copts_ext1: 0,
            copts_ext2: 0,
            lid_fe: 0,
        }
    }
}

impl DocProps {
    const fn has_flag(&self, bit: u16) -> bool {
        (self.flags & bit) != 0
    }

    fn set_flag(&mut self, bit: u16, on: bool) {
        if on {
            self.flags |= bit;
        } else {
            self.flags &= !bit;
        }
    }

    /// Parses `[MS-DOC]` `Dop` bytes from the table stream (`fcDop`/`lcbDop`).
    pub(crate) fn parse(data: &[u8]) -> Self {
        let mut props = Self::default();
        if data.len() < 12 {
            return props;
        }
        props.set_flag(FLAG_HAS_DOP, true);
        props.set_flag(
            FLAG_FACING_PAGES,
            (data.first().copied().unwrap_or(0) & 0x01) != 0,
        );
        let flags_off4 = read_u16(data, 4, "DopBase flags4").unwrap_or(0);
        props.set_flag(FLAG_AUTO_HYPHEN, (flags_off4 & 0x1000) != 0);
        props.set_flag(FLAG_DO_NOT_HYPHENATE_CAPS, (flags_off4 & 0x0800) == 0);
        let flags_off6 = read_u16(data, 6, "DopBase flags6").unwrap_or(0);
        props.set_flag(FLAG_MIRROR_MARGINS, (flags_off6 & 0x0020) != 0);
        let copts60 = read_u16(data, 8, "DopBase copts60").unwrap_or(0);
        props.dxa_tab = read_u16(data, 10, "DopBase dxaTab").unwrap_or(720);
        if data.len() >= 18 {
            props.dxa_hot_z = read_u16(data, 14, "DopBase dxaHotZ").unwrap_or(0);
            props.c_consec_hyp_lim = read_u16(data, 16, "DopBase cConsecHypLim").unwrap_or(0);
        }
        if data.len() >= 84
            && let Ok(flags_off82) = read_u16(data, 82, "DopBase flags82")
        {
            props.set_flag(FLAG_GUTTER_AT_TOP, (flags_off82 & 0x8000) != 0);
        }
        props.copts80 = u32::from(copts60);
        props.parse_note_props(data);
        props.parse_extended(data, copts60);
        props
    }

    fn parse_note_props(&mut self, data: &[u8]) {
        // [MS-DOC] section 2.7.2 `DopBase`:
        // offset 0 bits 5..=6 = `fpc` (0=sectEnd, 1=pageBottom [default], 2=beneathText);
        // offset 2 bits 0..=1 = `rncFtn` (0=continuous, 1=eachSect, 2=eachPage),
        // offset 2 bits 2..=15 = `nFtn` (default 1).
        let w0 = read_u16(data, 0, "DopBase flags0").unwrap_or(0);
        let fpc = ((w0 >> 5) & 0x03) as u8;
        self.footnote_pr.pos = (fpc == 0 || fpc == 2).then_some(fpc);
        let w2 = read_u16(data, 2, "DopBase rncFtn/nFtn").unwrap_or(0);
        let rnc_ftn = (w2 & 0x03) as u8;
        self.footnote_pr.restart = (rnc_ftn == 1 || rnc_ftn == 2).then_some(rnc_ftn);
        self.footnote_pr.start = (w2 >> 2 > 1).then_some(w2 >> 2);
        self.parse_endnote_and_note_fmts(data);
    }

    fn parse_endnote_and_note_fmts(&mut self, data: &[u8]) {
        if data.len() < 56 {
            return;
        }
        let w52 = read_u16(data, 52, "DopBase rncEdn/nEdn").unwrap_or(0);
        self.endnote_pr.restart = ((w52 & 0x03) == 1).then_some(1);
        self.endnote_pr.start = (w52 >> 2 > 1).then_some(w52 >> 2);
        let w54 = read_u16(data, 54, "DopBase epc/nfcRef1").unwrap_or(3);
        self.endnote_pr.pos = (w54.trailing_zeros() >= 2).then_some(0);
        let (nfc_ftn, nfc_edn) = if data.len() >= 496 {
            (
                read_u16(data, 492, "Dop97 nfcFtnRef").unwrap_or(0),
                read_u16(data, 494, "Dop97 nfcEdnRef").unwrap_or(2),
            )
        } else {
            let e1 = (w54 >> 6) & 0x0F;
            ((w54 >> 2) & 0x0F, if e1 == 0 { 2 } else { e1 })
        };
        self.footnote_pr.nfc = (nfc_ftn != 0).then_some(nfc_ftn);
        self.endnote_pr.nfc = (nfc_edn != 2).then_some(nfc_edn);
    }

    fn parse_extended(&mut self, data: &[u8], copts60: u16) {
        if data.len() >= 88
            && let Ok(c80) = read_u32(data, 84, "Dop95 copts80")
        {
            self.copts80 = c80 | u32::from(copts60);
        }
        if data.len() >= 92
            && let Ok(typo) = read_u16(data, 90, "Dop97 DopTypography flags")
        {
            self.dop_typo = Some(typo);
        }
        if data.len() < 520 {
            return;
        }
        if let Ok(flags2k) = read_u16(data, 506, "Dop2000 flags") {
            self.set_flag(FLAG_USE_FE_LAYOUT, (flags2k & (1 << 13)) != 0);
        }
        if let Ok(c0) = read_u32(data, 508, "Dop2000 copts[0]") {
            self.copts80 |= c0;
        }
        if let Ok(c1) = read_u32(data, 512, "Dop2000 copts[1]") {
            self.copts_ext1 = c1;
            self.set_flag(FLAG_HAS_COPTS_EXT, true);
        }
        if let Ok(c2) = read_u32(data, 516, "Dop2000 copts[2]") {
            self.copts_ext2 = c2;
        }
    }

    /// Attaches the document East Asian language ID (`FibRgW97.lidFE`).
    pub(crate) const fn with_lid_fe(mut self, lid_fe: u16) -> Self {
        self.lid_fe = lid_fe;
        self
    }

    /// Emits a schema-valid `word/settings.xml` preserving `dxaTab`, `CT_Compat` flags in
    /// ECMA-376 sequence order, Word 2003 `compatibilityMode = 11`, and `w:themeFontLang`.
    pub(crate) fn emit_settings_xml(&self) -> String {
        let mut xml = String::with_capacity(512);
        let _ = write!(
            xml,
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <w:settings xmlns:w=\"{W_NS}\">"
        );
        if self.has_flag(FLAG_MIRROR_MARGINS) {
            xml.push_str("<w:mirrorMargins/>");
        }
        if self.has_flag(FLAG_GUTTER_AT_TOP) {
            xml.push_str("<w:gutterAtTop/>");
        }
        let _ = write!(xml, "<w:defaultTabStop w:val=\"{}\"/>", self.dxa_tab);
        self.emit_hyphenation_settings(&mut xml);
        if self.has_flag(FLAG_FACING_PAGES) {
            xml.push_str("<w:evenAndOddHeaders/>");
        }
        self.emit_typography_settings(&mut xml);
        emit_note_pr(&mut xml, "footnotePr", self.footnote_pr, false);
        emit_note_pr(&mut xml, "endnotePr", self.endnote_pr, true);
        xml.push_str("<w:compat>");
        self.emit_compat_flags(&mut xml);
        xml.push_str(
            "<w:compatSetting w:name=\"compatibilityMode\" \
             w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"11\"/>\
             </w:compat>",
        );
        if let Some(tag) = crate::sprm::lcid_to_bcp47(self.lid_fe) {
            let _ = write!(xml, "<w:themeFontLang w:eastAsia=\"{tag}\"/>");
        }
        xml.push_str("</w:settings>");
        xml
    }

    fn emit_hyphenation_settings(&self, xml: &mut String) {
        if self.has_flag(FLAG_AUTO_HYPHEN) {
            xml.push_str("<w:autoHyphenation/>");
        }
        if self.c_consec_hyp_lim > 0 {
            let _ = write!(
                xml,
                "<w:consecutiveHyphenLimit w:val=\"{}\"/>",
                self.c_consec_hyp_lim
            );
        }
        if self.dxa_hot_z > 0 {
            let _ = write!(xml, "<w:hyphenationZone w:val=\"{}\"/>", self.dxa_hot_z);
        }
        if self.has_flag(FLAG_DO_NOT_HYPHENATE_CAPS) {
            xml.push_str("<w:doNotHyphenateCaps/>");
        }
    }

    fn emit_typography_settings(&self, xml: &mut String) {
        let Some(typo) = self.dop_typo else {
            return;
        };
        // [MS-DOC] section 2.7.10 `DopTypography`:
        // bit 0 = `fKerningPunct` (0 => `<w:noPunctuationKerning/>`),
        // bits 1..=2 = `iJustification` (0=doNotCompress, 1=compressPunctuation,
        // 2=compressPunctuationAndJapaneseKana),
        // bits 3..=4 = `iLevelOfKinsoku` (1 => `<w:strictFirstAndLastChars/>`).
        if (typo & 0x0001) == 0 {
            xml.push_str("<w:noPunctuationKerning/>");
        }
        let spacing_ctrl = match (typo >> 1) & 0x0003 {
            1 => "compressPunctuation",
            2 => "compressPunctuationAndJapaneseKana",
            _ => "doNotCompress",
        };
        let _ = write!(xml, "<w:characterSpacingControl w:val=\"{spacing_ctrl}\"/>");
        if ((typo >> 3) & 0x0003) == 1 {
            xml.push_str("<w:strictFirstAndLastChars/>");
        }
    }

    /// Emits OOXML `<w:compat>` child flags strictly in ECMA-376 `CT_Compat` schema order.
    fn emit_compat_flags(&self, xml: &mut String) {
        let has_ext = self.has_flag(FLAG_HAS_COPTS_EXT);
        let eff_ext1 = if has_ext {
            self.copts_ext1
        } else if self.has_flag(FLAG_HAS_DOP) {
            WW8_DEFAULT_COPTS_EXT1
        } else {
            0
        };
        let b80 = |bit: u32| (self.copts80 & (1u32 << bit)) != 0;
        let b1 = |bit: u32| (eff_ext1 & (1u32 << bit)) != 0;
        let b2 = |bit: u32| has_ext && (self.copts_ext2 & (1u32 << bit)) != 0;

        let flags: &[(&str, bool)] = &[
            ("wpJustification", b80(30)),
            ("noTabHangInd", b80(0)),
            ("noLeading", b80(19)),
            // [MS-DOC] sections 2.7.12-2.7.13: bits 12..15 and 20 are negative-sense
            // (`1` = Word 97+ default behavior, `0` = legacy compatibility quirk enabled).
            ("spaceForUL", !b80(20)),
            ("noColumnBalance", b80(5)),
            ("balanceSingleByteDoubleByteWidth", !b80(15)),
            ("noExtraLineSpacing", b80(27)),
            ("doNotLeaveBackslashAlone", !b80(12)),
            ("ulTrailSpace", !b80(14)),
            ("doNotExpandShiftReturn", !b80(13)),
            ("spacingInWholePoints", b80(17)),
            ("lineWrapLikeWord6", b80(25)),
            ("printBodyTextBeforeHeader", b80(18)),
            ("printColBlack", b80(4)),
            ("wpSpaceWidth", b80(29)),
            ("showBreaksInFrames", b80(10)),
            ("subFontBySize", b80(24)),
            ("suppressBottomSpacing", b80(28)),
            ("suppressTopSpacing", b80(7)),
            ("suppressSpacingAtTopOfPage", b80(16)),
            ("suppressTopSpacingWP", b80(22)),
            ("suppressSpBfAfterPgBrk", b80(2)),
            ("swapBordersFacingPages", b80(11)),
            ("convMailMergeEsc", b80(6)),
            ("truncateFontHeightsLikeWP6", b80(23)),
            ("mwSmallCaps", b80(21)),
            ("usePrinterMetrics", b80(31)),
            ("doNotSuppressParagraphBorders", b80(26)),
            ("wrapTrailSpaces", b80(3)),
            ("footnoteLayoutLikeWW8", b1(1)),
            ("shapeLayoutLikeWW8", b1(0)),
            ("alignTablesRowByRow", b1(6)),
            ("forgetLastTabAlignment", b1(4)),
            // OOXML adjustLineHeightInTable is the inverse of fDontAdjustLineHeightInTable (b1(3)).
            ("adjustLineHeightInTable", has_ext && !b1(3)),
            ("autoSpaceLikeWord95", b1(5)),
            ("noSpaceRaiseLower", b80(1)),
            ("doNotUseHTMLParagraphAutoSpacing", b1(2)),
            ("layoutRawTableWidth", b1(7)),
            ("layoutTableRowsApart", b1(8)),
            ("useWord97LineBreakRules", b1(9)),
            ("doNotBreakWrappedTables", b1(10)),
            ("doNotSnapToGridInCell", b1(11)),
            ("selectFldWithFirstOrLastChar", b1(12)),
            ("applyBreakingRules", b1(13)),
            ("doNotWrapTextWithPunct", b1(14)),
            ("doNotUseEastAsianBreakRules", b1(15)),
            ("useWord2002TableStyleRules", b1(16)),
            ("growAutofit", b1(17)),
            ("useFELayout", self.has_flag(FLAG_USE_FE_LAYOUT)),
            ("useNormalStyleForList", b1(18)),
            ("doNotUseIndentAsNumberingTabStop", b1(19)),
            ("useAltKinsokuLineBreakRules", b1(20)),
            ("allowSpaceOfSameStyleInTable", b1(21)),
            ("doNotSuppressIndentation", b1(22)),
            ("doNotAutofitConstrainedTables", b1(23)),
            ("autofitToFirstFixedWidthCell", b1(24)),
            ("underlineTabInNumList", b1(25)),
            ("displayHangulFixedWidth", b1(26)),
            // Word for Windows always splits a manual page break (0x0C) from its trailing
            // paragraph mark (0x0D) in binary .doc regardless of `lcbDop` or `copts[1]` bit 27.
            ("splitPgBreakAndParaMark", true),
            ("doNotVertAlignCellWithSp", b1(28)),
            ("doNotBreakConstrainedForcedTable", b1(29)),
            ("doNotVertAlignInTxbx", b1(30)),
            ("useAnsiKerningPairs", b1(31)),
            ("cachedColBalance", b2(0)),
        ];

        for &(name, enabled) in flags {
            if enabled {
                let _ = write!(xml, "<w:{name}/>");
            }
        }
    }
}
