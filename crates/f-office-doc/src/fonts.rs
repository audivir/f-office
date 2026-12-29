//! `[MS-DOC]` Font Table (`SttbfFfn`, section 2.9.273 and `FFN`, section 2.9.80).

use crate::Error;
use crate::bytes::{read_u8, read_u16, read_u32, records_that_fit, slice};

/// Fixed header size inside an `FFN` record before `xszFfn` (`[MS-DOC]` section 2.9.80).
/// Layout: `flags` (1) + `wWeight` (2) + `chs` (1) + `ixchSzAlt` (1) + `panose` (10) + `fs` (24) = 39 bytes.
const FFN_HEADER_BYTES: usize = 39;

/// Parsed `FONTSIGNATURE` (`[MS-DOC]` section 2.9.80 `fs`, 24 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FontSignature {
    pub(crate) usb: [u32; 4],
    pub(crate) csb: [u32; 2],
}

impl FontSignature {
    pub(crate) const fn is_non_zero(&self) -> bool {
        self.usb[0] != 0
            || self.usb[1] != 0
            || self.usb[2] != 0
            || self.usb[3] != 0
            || self.csb[0] != 0
            || self.csb[1] != 0
    }
}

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
    /// Pitch request (`prq` bits 0..=1 of byte 0: 0=default, 1=fixed, 2=variable).
    pub(crate) pitch: u8,
    /// 10-byte PANOSE classification (`panose`, offset 5..15), when any byte is non-zero.
    pub(crate) panose: Option<[u8; 10]>,
    /// Unicode subset & code-page bitfields (`fs`, offset 15..39), when non-zero.
    pub(crate) sig: Option<FontSignature>,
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
        // Each `FFN` takes at least its 1-byte `cbFfnM1`.
        let mut entries = Vec::with_capacity(records_that_fit(c_data, data.len() - pos, 1));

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
    let pitch = flags & 0x03;
    let family = (flags >> 4) & 0x07;
    let charset = read_u8(body, 3, "FFN chs")?;
    let ixch_sz_alt = usize::from(read_u8(body, 4, "FFN ixchSzAlt")?);
    let panose_raw: [u8; 10] = body
        .get(5..15)
        .and_then(|s| s.try_into().ok())
        .unwrap_or([0; 10]);
    let panose = panose_raw.iter().any(|&b| b != 0).then_some(panose_raw);
    let sig_raw = FontSignature {
        usb: [
            read_u32(body, 15, "FFN usb0")?,
            read_u32(body, 19, "FFN usb1")?,
            read_u32(body, 23, "FFN usb2")?,
            read_u32(body, 27, "FFN usb3")?,
        ],
        csb: [
            read_u32(body, 31, "FFN csb0")?,
            read_u32(body, 35, "FFN csb1")?,
        ],
    };
    let sig = sig_raw.is_non_zero().then_some(sig_raw);
    let name_bytes = body.get(FFN_HEADER_BYTES..).unwrap_or(&[]);

    let units_len = name_bytes.len() / 2;
    let mut units = Vec::with_capacity(units_len);
    for i in 0..units_len {
        units.push(read_u16(name_bytes, i * 2, "FFN name UTF-16")?);
    }

    let primary_end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    let raw_name = sanitize_font_name(units.get(..primary_end).unwrap_or(&[]));

    let raw_alt = if ixch_sz_alt > 0 && ixch_sz_alt < units.len() {
        let rest = units.get(ixch_sz_alt..).unwrap_or(&[]);
        let alt_end = rest.iter().position(|&u| u == 0).unwrap_or(rest.len());
        let alt = sanitize_font_name(rest.get(..alt_end).unwrap_or(&[]));
        (!alt.is_empty()).then_some(alt)
    } else {
        None
    };

    let (name, alt_name) = if !raw_name.is_empty() {
        (raw_name, raw_alt)
    } else if let Some(alt) = raw_alt {
        (alt, None)
    } else {
        return Ok(None);
    };

    Ok(Some(FontEntry {
        name,
        alt_name,
        charset,
        family,
        pitch,
        panose,
        sig,
    }))
}

/// Strips XML-1.0-illegal control characters (`< 0x20`) from a decoded `FFN` font name.
fn sanitize_font_name(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
        .chars()
        .filter(|&c| c >= ' ')
        .collect()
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

/// Maps `[MS-DOC]` `FFN.prq` pitch bits (`0..=2`) to an OOXML `w:pitch/@w:val`.
pub(crate) const fn ooxml_pitch(prq: u8) -> Option<&'static str> {
    match prq {
        1 => Some("fixed"),
        2 => Some("variable"),
        _ => None,
    }
}
