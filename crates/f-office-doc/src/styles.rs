//! `[MS-DOC]` Style Sheet (`STSH`, section 2.9.271, and `STD`, section 2.9.262).

use crate::Error;
use crate::bytes::{read_u16, records_that_fit, slice};
use crate::sprm::{ApplySprm, CharProps, ParaProps};
use crate::table::TableRowProps;

const ISTD_NIL: u16 = 0x0FFF;
const STK_PARAGRAPH: u8 = 1;
const STK_CHARACTER: u8 = 2;
const STK_TABLE: u8 = 3;

/// Style kind (`STD.stdf.stk`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StyleKind {
    Paragraph,
    Character,
    Table,
}

/// One parsed `[MS-DOC]` style definition (`STD`).
#[derive(Clone, Debug)]
pub(crate) struct StyleDef {
    pub(crate) istd: u16,
    pub(crate) kind: StyleKind,
    pub(crate) name: String,
    pub(crate) based_on: Option<u16>,
    pub(crate) next: Option<u16>,
    pub(crate) para: ParaProps,
    pub(crate) char_props: CharProps,
    pub(crate) table: Option<TableRowProps>,
}

/// Parsed `[MS-DOC]` style sheet (`STSH`).
#[derive(Clone, Debug, Default)]
pub(crate) struct StyleSheet {
    /// Default ASCII font index (`STSHI.rgftcStandardChpStsh[0]`).
    pub(crate) default_ftc_ascii: Option<u16>,
    /// Default East Asian font index (`STSHI.rgftcStandardChpStsh[1]`).
    pub(crate) default_ftc_fe: Option<u16>,
    /// Default other font index (`STSHI.rgftcStandardChpStsh[2]`).
    pub(crate) default_ftc_other: Option<u16>,
    /// Default complex-script font index (`STSHI.rgftcStandardChpStsh[3]`).
    pub(crate) default_ftc_bi: Option<u16>,
    /// Styles indexed by `istd` (`None` for empty slots or non-para/char/table styles).
    styles: Vec<Option<StyleDef>>,
    /// Collision-free OOXML `w:styleId` per `istd`.
    style_ids: Vec<Option<String>>,
}

impl StyleSheet {
    /// Parses `STSH` bytes from the table stream.
    pub(crate) fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.is_empty() {
            return Ok(Self::default());
        }
        let cb_stshi = usize::from(read_u16(data, 0, "STSH cbStshi")?);
        let stshi = slice(data, 2, cb_stshi, "STSHI out of bounds")?;
        if stshi.len() < 4 {
            return Err(Error::Corrupt("STSHI shorter than 4 bytes"));
        }
        let cstd = usize::from(read_u16(stshi, 0, "STSHI cstd")?);
        let cb_std_base = usize::from(read_u16(stshi, 2, "STSHI cbSTDBaseInFile")?);
        if cb_std_base < 6 {
            return Err(Error::Corrupt("STSHI cbSTDBaseInFile too small"));
        }
        let (default_ftc_ascii, default_ftc_fe, default_ftc_other) = if stshi.len() >= 18 {
            (
                Some(read_u16(stshi, 12, "STSHI ftcAsci")?),
                Some(read_u16(stshi, 14, "STSHI ftcFE")?),
                Some(read_u16(stshi, 16, "STSHI ftcOther")?),
            )
        } else {
            (None, None, None)
        };
        let default_ftc_bi = (stshi.len() >= 20)
            .then(|| read_u16(stshi, 18, "STSHI ftcBi").ok())
            .flatten();

        let mut pos = 2 + cb_stshi;
        // Each `LPStd` takes at least its 2-byte `cbStd`.
        let mut styles =
            Vec::with_capacity(records_that_fit(cstd, data.len().saturating_sub(pos), 2));

        for idx in 0..cstd {
            if pos + 2 > data.len() {
                break;
            }
            let cb_std = usize::from(read_u16(data, pos, "LPStd cbStd")?);
            pos += 2;
            if cb_std == 0 {
                styles.push(None);
                continue;
            }
            let std_bytes = slice(data, pos, cb_std, "LPStd body out of bounds")?;
            pos += cb_std;
            let istd = u16::try_from(idx).map_err(|_| Error::Corrupt("istd overflow"))?;
            styles.push(parse_std(istd, std_bytes, cb_std_base)?);
        }

        let style_ids = assign_unique_style_ids(&styles);

        Ok(Self {
            default_ftc_ascii,
            default_ftc_fe,
            default_ftc_other,
            default_ftc_bi,
            styles,
            style_ids,
        })
    }

    /// Iterates over all defined styles in `istd` order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &StyleDef> {
        self.styles.iter().filter_map(Option::as_ref)
    }

    /// Returns the unique OOXML `w:styleId` for `istd`, if that style exists.
    pub(crate) fn style_id(&self, istd: u16) -> Option<String> {
        self.style_ids
            .get(usize::from(istd))
            .and_then(Option::as_ref)
            .cloned()
    }

    /// Returns the unique OOXML `w:styleId` for `istd` only when its `STD.stdf.stk` matches
    /// `kind` (prevents emitting a character style in `<w:pStyle>` or vice versa).
    pub(crate) fn style_id_of_kind(&self, istd: u16, kind: StyleKind) -> Option<String> {
        let def = self.styles.get(usize::from(istd))?.as_ref()?;
        (def.kind == kind).then(|| self.style_id(istd)).flatten()
    }

    /// Resolves inherited toggle booleans across the `based_on` style chain for a paragraph style
    /// `para_istd` and optional character style `char_istd`.
    pub(crate) fn inherited_toggles(
        &self,
        para_istd: Option<u16>,
        char_istd: Option<u16>,
    ) -> InheritedToggles {
        let mut out = InheritedToggles::default();
        if let Some(p) = para_istd {
            self.apply_style_toggles(p, &mut out);
        }
        if let Some(c) = char_istd {
            self.apply_style_toggles(c, &mut out);
        }
        out
    }

    fn apply_style_toggles(&self, start_istd: u16, out: &mut InheritedToggles) {
        let mut chain = Vec::new();
        let mut cur = Some(start_istd);
        while let Some(id) = cur {
            if chain.len() >= 32 || chain.contains(&id) {
                break;
            }
            let Some(def) = self.styles.get(usize::from(id)).and_then(Option::as_ref) else {
                break;
            };
            chain.push(id);
            cur = def.based_on;
        }
        for id in chain.into_iter().rev() {
            if let Some(def) = self.styles.get(usize::from(id)).and_then(Option::as_ref) {
                out.apply(&def.char_props);
            }
        }
    }

    /// Resolves whether a paragraph style inherits right-to-left (`bidi`) direction.
    pub(crate) fn inherited_bidi(&self, start_istd: u16) -> bool {
        let mut bidi = false;
        for def in self.style_chain(start_istd) {
            if let Some(v) = def.para.bidi {
                bidi = v;
            }
        }
        bidi
    }

    /// Resolves whether a paragraph style inherits `(beforeAutospacing, afterAutospacing)`.
    pub(crate) fn inherited_auto_spacing(&self, start_istd: u16) -> (bool, bool) {
        let mut before = false;
        let mut after = false;
        for def in self.style_chain(start_istd) {
            if let Some(b) = def.para.before_auto {
                before = b;
            }
            if let Some(a) = def.para.after_auto {
                after = a;
            }
        }
        (before, after)
    }

    fn style_chain(&self, start_istd: u16) -> Vec<&StyleDef> {
        let mut chain = Vec::new();
        let mut cur = Some(start_istd);
        while let Some(id) = cur {
            if chain.len() >= 32 || chain.contains(&id) {
                break;
            }
            let Some(def) = self.styles.get(usize::from(id)).and_then(Option::as_ref) else {
                break;
            };
            chain.push(id);
            cur = def.based_on;
        }
        chain
            .into_iter()
            .rev()
            .filter_map(|id| self.styles.get(usize::from(id)).and_then(Option::as_ref))
            .collect()
    }
}

/// Resolved boolean toggle bitmask inherited from the style chain (for `ToggleOperand` `0x81`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct InheritedToggles(u16);

impl InheritedToggles {
    pub(crate) const BOLD: u16 = 1 << 0;
    pub(crate) const BOLD_BI: u16 = 1 << 1;
    pub(crate) const ITALIC: u16 = 1 << 2;
    pub(crate) const ITALIC_BI: u16 = 1 << 3;
    pub(crate) const STRIKE: u16 = 1 << 4;
    pub(crate) const DSTRIKE: u16 = 1 << 5;
    pub(crate) const SMALL_CAPS: u16 = 1 << 6;
    pub(crate) const CAPS: u16 = 1 << 7;
    pub(crate) const VANISH: u16 = 1 << 8;
    pub(crate) const RTL: u16 = 1 << 9;
    pub(crate) const CS: u16 = 1 << 10;

    pub(crate) const fn has(self, flag: u16) -> bool {
        (self.0 & flag) != 0
    }

    fn apply(&mut self, c: &CharProps) {
        let entries = [
            (Self::BOLD, c.bold),
            (Self::BOLD_BI, c.bold_bi),
            (Self::ITALIC, c.italic),
            (Self::ITALIC_BI, c.italic_bi),
            (Self::STRIKE, c.strike),
            (Self::DSTRIKE, c.dstrike),
            (Self::SMALL_CAPS, c.small_caps),
            (Self::CAPS, c.caps),
            (Self::VANISH, c.vanish),
            (Self::RTL, c.rtl),
            (Self::CS, c.cs),
        ];
        for (flag, toggle) in entries {
            if let Some(v) = toggle {
                if v.resolve(self.has(flag)) {
                    self.0 |= flag;
                } else {
                    self.0 &= !flag;
                }
            }
        }
    }
}

fn assign_unique_style_ids(styles: &[Option<StyleDef>]) -> Vec<Option<String>> {
    let mut used = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(styles.len());
    for slot in styles {
        let Some(def) = slot else {
            out.push(None);
            continue;
        };
        let base = make_style_id(def.istd, &def.name);
        let id = if used.insert(base.to_ascii_lowercase()) {
            base
        } else {
            let disambiguated = format!("Style{}", def.istd);
            used.insert(disambiguated.to_ascii_lowercase());
            disambiguated
        };
        out.push(Some(id));
    }
    out
}

fn parse_std(istd: u16, bytes: &[u8], cb_base: usize) -> Result<Option<StyleDef>, Error> {
    if bytes.len() < cb_base {
        return Ok(None);
    }
    let w1 = read_u16(bytes, 2, "StdfBase word1")?;
    let w2 = read_u16(bytes, 4, "StdfBase word2")?;
    let stk = u8::try_from(w1 & 0x000F).unwrap_or(0);
    let kind = match stk {
        STK_PARAGRAPH => StyleKind::Paragraph,
        STK_CHARACTER => StyleKind::Character,
        STK_TABLE => StyleKind::Table,
        _ => return Ok(None),
    };
    let based_on_raw = (w1 >> 4) & 0x0FFF;
    let based_on = (based_on_raw != ISTD_NIL && based_on_raw != istd).then_some(based_on_raw);
    let cupx = usize::from(w2 & 0x000F);
    let next_raw = (w2 >> 4) & 0x0FFF;
    let next = (next_raw != ISTD_NIL).then_some(next_raw);

    let (name, mut pos) = parse_xstz_name(bytes, cb_base)?;
    let (para, char_props, table) = parse_upx_list(bytes, &mut pos, kind, cupx)?;

    let display_name = if name.is_empty() {
        if istd == 0 {
            "Normal".to_owned()
        } else {
            format!("Style{istd}")
        }
    } else {
        name
    };

    Ok(Some(StyleDef {
        istd,
        kind,
        name: display_name,
        based_on,
        next,
        para,
        char_props,
        table,
    }))
}

fn parse_xstz_name(bytes: &[u8], start: usize) -> Result<(String, usize), Error> {
    if start + 2 > bytes.len() {
        return Ok((String::new(), bytes.len()));
    }
    let cch = usize::from(read_u16(bytes, start, "STD xstzName cch")?);
    let str_start = start + 2;
    let byte_len = cch.saturating_mul(2);
    let raw = slice(bytes, str_start, byte_len, "STD xstzName chars")?;
    let mut units = Vec::with_capacity(cch);
    for i in 0..cch {
        units.push(read_u16(raw, i * 2, "STD name char")?);
    }
    let name = String::from_utf16_lossy(&units);
    // Advance past chars + 2-byte null terminator.
    let next_pos = (str_start + byte_len + 2).min(bytes.len());
    Ok((name, next_pos))
}

fn parse_upx_list(
    bytes: &[u8],
    pos: &mut usize,
    kind: StyleKind,
    cupx: usize,
) -> Result<(ParaProps, CharProps, Option<TableRowProps>), Error> {
    let mut para = ParaProps::default();
    let mut char_props = CharProps::default();
    let mut table = None;

    for idx in 0..cupx {
        if *pos + 2 > bytes.len() {
            break;
        }
        let cb_upx = usize::from(read_u16(bytes, *pos, "UPX cbUpx")?);
        *pos += 2;
        let upx = slice(bytes, *pos, cb_upx, "UPX body out of bounds")?;
        // Each UPX is padded to an even byte boundary inside STD.
        let padded = (cb_upx + 1) & !1;
        *pos = (*pos + padded).min(bytes.len());

        match (kind, idx) {
            (StyleKind::Paragraph, 0) | (StyleKind::Table, 1) => {
                if upx.len() >= 2 {
                    para.istd = read_u16(upx, 0, "UpxPapx istd")?;
                    if let Some(grpprl) = upx.get(2..) {
                        para.apply_grpprl(grpprl);
                    }
                }
            }
            (StyleKind::Paragraph, 1) | (StyleKind::Character, 0) | (StyleKind::Table, 2) => {
                char_props.apply_grpprl(upx);
            }
            (StyleKind::Table, 0) => {
                table = Some(TableRowProps::from_grpprl(upx));
            }
            _ => {}
        }
    }
    Ok((para, char_props, table))
}

/// Builds a deterministic, XML-safe OOXML `w:styleId` from `istd` and style name.
pub(crate) fn make_style_id(istd: u16, name: &str) -> String {
    if istd == 0 || name.eq_ignore_ascii_case("Normal") {
        return "Normal".to_owned();
    }
    let cleaned: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    if cleaned.is_empty() {
        format!("Style{istd}")
    } else {
        cleaned
    }
}
