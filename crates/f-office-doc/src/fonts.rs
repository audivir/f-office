//! `[MS-DOC]` Font Table (`SttbfFfn`, section 2.9.273 and `FFN`, section 2.9.80).

use crate::Error;
use crate::bytes::{read_u8, read_u16, slice};

/// Fixed header size inside an `FFN` record before `xszFfn` (`[MS-DOC]` section 2.9.80).
/// Layout: `flags` (1) + `wWeight` (2) + `chs` (1) + `ixchSzAlt` (1) + `panose` (10) + `fs` (24) = 39 bytes.
const FFN_HEADER_BYTES: usize = 39;

/// One parsed font entry from `SttbfFfn`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FontEntry {
    /// Primary font family name (`xszFfn`).
    pub(crate) name: String,
    /// Optional alternate font family name (when `ixchSzAlt > 0`).
    pub(crate) alt_name: Option<String>,
    /// Legacy Windows character set (`chs`, e.g. `0x00` ANSI, `0x02` Symbol).
    pub(crate) charset: u8,
    /// Font family nibble (`ff` bits 4..=6 of byte 0).
    pub(crate) family: u8,
}

/// Parsed `[MS-DOC]` font table indexed by `ftc` (`0..fonts.len()`).
#[derive(Clone, Debug, Default)]
pub(crate) struct FontTable {
    entries: Vec<FontEntry>,
}

impl FontTable {
    /// Parses `SttbfFfn` bytes from the table stream.
    pub(crate) fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.is_empty() {
            return Ok(Self::default());
        }
        if data.len() < 4 {
            return Err(Error::Corrupt("SttbfFfn header truncated"));
        }
        let c_data = usize::from(read_u16(data, 0, "SttbfFfn cData")?);
        let mut pos = 4usize; // skip cData (u16) + cbExtra (u16)
        let mut entries = Vec::with_capacity(c_data);

        for _ in 0..c_data {
            if pos >= data.len() {
                break;
            }
            let cb_ffn_m1 = usize::from(read_u8(data, pos, "FFN cbFfnM1")?);
            pos += 1;
            let body = slice(data, pos, cb_ffn_m1, "FFN entry out of bounds")?;
            pos += cb_ffn_m1;
            if let Some(entry) = parse_ffn_body(body)? {
                entries.push(entry);
            }
        }
        Ok(Self { entries })
    }

    /// Looks up a font name by `ftc` index.
    pub(crate) fn name(&self, ftc: u16) -> Option<&str> {
        self.entries.get(usize::from(ftc)).map(|e| e.name.as_str())
    }

    /// Returns all parsed font entries.
    pub(crate) fn entries(&self) -> &[FontEntry] {
        &self.entries
    }
}

fn parse_ffn_body(body: &[u8]) -> Result<Option<FontEntry>, Error> {
    if body.len() < FFN_HEADER_BYTES {
        return Ok(None);
    }
    let flags = read_u8(body, 0, "FFN flags")?;
    let family = (flags >> 4) & 0x07;
    let charset = read_u8(body, 3, "FFN chs")?;
    let ixch_sz_alt = usize::from(read_u8(body, 4, "FFN ixchSzAlt")?);
    let name_bytes = body.get(FFN_HEADER_BYTES..).unwrap_or(&[]);

    let units_len = name_bytes.len() / 2;
    let mut units = Vec::with_capacity(units_len);
    for i in 0..units_len {
        units.push(read_u16(name_bytes, i * 2, "FFN name UTF-16")?);
    }

    let primary_end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    let name = String::from_utf16_lossy(units.get(..primary_end).unwrap_or(&[]));
    if name.is_empty() {
        return Ok(None);
    }

    let alt_name = if ixch_sz_alt > 0 && ixch_sz_alt < units.len() {
        let rest = units.get(ixch_sz_alt..).unwrap_or(&[]);
        let alt_end = rest.iter().position(|&u| u == 0).unwrap_or(rest.len());
        let alt = String::from_utf16_lossy(rest.get(..alt_end).unwrap_or(&[]));
        (!alt.is_empty()).then_some(alt)
    } else {
        None
    };

    Ok(Some(FontEntry {
        name,
        alt_name,
        charset,
        family,
    }))
}

/// Maps `[MS-DOC]` `FFN.ff` family nibble to an OOXML `w:family/@w:val`.
pub(crate) const fn ooxml_family(ff: u8) -> &'static str {
    match ff {
        1 => "roman",
        2 => "swiss",
        3 => "modern",
        4 => "script",
        5 => "decorative",
        _ => "auto",
    }
}
