//! `[MS-ODRAW]` (Office Drawing Binary) and `[MS-DOC]` `PICF`/`FSPA`/`FTXBXS` parsers for
//! embedded inline pictures, floating images, basic shapes, and textboxes.

use std::io::Read as _;

use flate2::read::ZlibDecoder;

use crate::bytes::{read_i16, read_i32, read_u8, read_u16, read_u32};

const EMU_PER_TWIP: u64 = 635;
const MAX_ODRAW_DEPTH: usize = 32;
const MAX_ODRAW_RECORDS: usize = 16_384;
const MAX_BLIP_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SHAPES: usize = 4_096;

const REC_DGG_CONTAINER: u16 = 0xF000;
const REC_BSTORE_CONTAINER: u16 = 0xF001;
const REC_DG_CONTAINER: u16 = 0xF002;
const REC_SPGR_CONTAINER: u16 = 0xF003;
const REC_SP_CONTAINER: u16 = 0xF004;
const REC_FBSE: u16 = 0xF007;
const REC_SPGR: u16 = 0xF009;
const REC_FSP: u16 = 0xF00A;
const REC_FOPT: u16 = 0xF00B;
const REC_CHILD_ANCHOR: u16 = 0xF00F;
const REC_TERTIARY_FOPT: u16 = 0xF122;
const REC_BLIP_EMF: u16 = 0xF01A;
const REC_BLIP_WMF: u16 = 0xF01B;
const REC_BLIP_JPEG_1: u16 = 0xF01D;
const REC_BLIP_PNG: u16 = 0xF01E;
const REC_BLIP_DIB: u16 = 0xF01F;
const REC_BLIP_TIFF: u16 = 0xF029;
const REC_BLIP_JPEG_2: u16 = 0xF02A;

const FSPA_SIZE: usize = 26;
const FTXBXS_SIZE: usize = 22;

/// Image format supported by `[MS-ODRAW]` blips and F-Office's downstream decoders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageKind {
    Png,
    Jpeg,
    Gif,
    Bmp,
    Emf,
    Wmf,
}

impl ImageKind {
    pub(crate) const fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::Emf => "emf",
            Self::Wmf => "wmf",
        }
    }

    pub(crate) const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
            Self::Emf => "image/x-emf",
            Self::Wmf => "image/x-wmf",
        }
    }
}

/// Decoded image payload ready for `word/media/imageN.<ext>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlipData {
    pub(crate) kind: ImageKind,
    pub(crate) bytes: Vec<u8>,
}

/// OOXML `<a:srcRect>` crop fractions in 1/1000 of a percent (`100_000` = 100%).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CropRect {
    pub(crate) l: i32,
    pub(crate) t: i32,
    pub(crate) r: i32,
    pub(crate) b: i32,
}

/// Picture color adjustments decoded from `[MS-ODRAW]` `FOPT` properties (`0x0108`
/// `pictureContrast`, `0x0109` `pictureBrightness`, `0x013F` `fPictureGray`/`fPictureBiLevel`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BlipEffects {
    /// Raw 16.16 fixed-point `pictureContrast` (`0x0108`, `[MS-ODRAW]` section 2.3.23.6).
    pub(crate) contrast_fixed: Option<i32>,
    /// Raw 16.16 fixed-point `pictureBrightness` (`0x0109`, `[MS-ODRAW]` section 2.3.23.7).
    pub(crate) brightness_fixed: Option<i32>,
    /// `[MS-ODRAW]` section 2.3.23.16 `fPictureGray` -> `<a:grayscl/>`.
    pub(crate) grayscale: bool,
    /// `[MS-ODRAW]` section 2.3.23.16 `fPictureBiLevel` -> `<a:biLevel thresh="50000"/>`.
    pub(crate) bi_level: bool,
}

impl BlipEffects {
    /// Returns `(bright, contrast)` in OOXML thousandths of a percent (`-100_000..=100_000`)
    /// when non-zero, matching Word's VML/DrawingML luminance mapping.
    pub(crate) fn ooxml_lum(self) -> Option<(i32, i32)> {
        let bright = self.brightness_fixed.map_or(0, |raw| {
            let level = div_round_i128(i128::from(raw) * 100_000, 65_536);
            i32::try_from((level * 2).clamp(-100_000, 100_000)).unwrap_or(0)
        });
        let contrast = self.contrast_fixed.map_or(0, |raw| {
            let gain = div_round_i128(i128::from(raw) * 100_000, 65_536);
            if gain <= 0 {
                -100_000
            } else if gain <= 100_000 {
                i32::try_from(gain - 100_000).unwrap_or(-100_000)
            } else if gain >= 10_000_000 {
                100_000
            } else {
                let inv = div_round_i128(100_000 * 100_000, gain);
                i32::try_from((100_000 - inv).clamp(0, 100_000)).unwrap_or(100_000)
            }
        });
        (bright != 0 || contrast != 0).then_some((bright, contrast))
    }

    pub(crate) fn is_empty(self) -> bool {
        !self.grayscale && !self.bi_level && self.ooxml_lum().is_none()
    }
}

const fn div_round_i128(num: i128, den: i128) -> i128 {
    if num >= 0 {
        (num + den / 2) / den
    } else {
        (num - den / 2) / den
    }
}

/// Decoded inline picture (`PICF` + `OfficeArtInlineSpContainer` in the `Data` stream).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlinePicture {
    pub(crate) cx_emu: u64,
    pub(crate) cy_emu: u64,
    pub(crate) src_rect: Option<CropRect>,
    pub(crate) effects: BlipEffects,
    pub(crate) rot_60k: Option<i32>,
    pub(crate) flip_flags: u8,
    pub(crate) blip: BlipData,
}

/// The horizontal rule of an inline shape that names no picture (`PICF` +
/// `OfficeArtInlineSpContainer` in the `Data` stream): the size that the rule's own properties
/// give and the shape's properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineRule {
    pub(crate) cx_emu: u64,
    pub(crate) cy_emu: u64,
    pub(crate) shape: ShapeProps,
}

/// The properties of a horizontal rule (group shape properties), each `None` where
/// the shape leaves it out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RuleProps {
    /// Whether the shape is a horizontal rule (`fHorizRule` of the group booleans,
    /// `OPID 0x03BF`).
    pub(crate) on: Option<bool>,
    /// Whether a standard rule leaves out its engraved edge (`fNoshadeHR`).
    pub(crate) no_shade: Option<bool>,
    /// Whether the rule is a standard rule, with an engraved edge (`fStandardHR`).
    pub(crate) standard: Option<bool>,
    /// The rule's width in tenths of a percent of its room (`pctHR`, `OPID 0x0393`), 0 for
    /// the width of `width`.
    pub(crate) share: Option<u32>,
    /// The rule's place in its room (`alignHR`, `OPID 0x0394`): 0 left, 1 center, 2 right.
    pub(crate) align: Option<u32>,
    /// The rule's height in twips (`dxHeightHR`, `OPID 0x0395`).
    pub(crate) height: Option<u32>,
    /// The rule's width in twips where `share` is 0 (`dxWidthHR`, `OPID 0x0396`).
    pub(crate) width: Option<u32>,
}

/// Textbox body properties parsed from `OfficeArtFOPT` (`0x0081..=0x0088`, `0x00BF`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TextboxBodyProps {
    pub(crate) l_ins: Option<u32>,
    pub(crate) t_ins: Option<u32>,
    pub(crate) r_ins: Option<u32>,
    pub(crate) b_ins: Option<u32>,
    pub(crate) wrap_none: bool,
    pub(crate) auto_fit: bool,
    pub(crate) anchor: Option<&'static str>,
    pub(crate) vert: Option<&'static str>,
}

/// Floating anchor positioning & wrap overrides from `OfficeArtFOPT` / `TertiaryFOPT` (`0x0384..=0x0392`, `0x03BF`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AnchorOverrides {
    pub(crate) dist_l: Option<u32>,
    pub(crate) dist_t: Option<u32>,
    pub(crate) dist_r: Option<u32>,
    pub(crate) dist_b: Option<u32>,
    pub(crate) align_h: Option<&'static str>,
    pub(crate) rel_h: Option<&'static str>,
    pub(crate) align_v: Option<&'static str>,
    pub(crate) rel_v: Option<&'static str>,
    pub(crate) layout_in_cell: Option<bool>,
    pub(crate) allow_overlap: Option<bool>,
    pub(crate) behind_doc: Option<bool>,
    pub(crate) pseudo_inline: bool,
}

/// The shadow properties of a shape, each `None` where the shape
/// leaves it out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShadowProps {
    /// The kind of shadow (`shadowType`, `OPID 0x0200`).
    pub(crate) kind: Option<u32>,
    /// The shadow's `OfficeArtCOLORREF` (`shadowColor`, `OPID 0x0201`).
    pub(crate) color: Option<u32>,
    /// The shadow's opacity in 16.16 fixed point (`shadowOpacity`, `OPID 0x0204`).
    pub(crate) opacity_fixed: Option<u32>,
    /// How far the shadow lies right of the shape, in EMUs (`shadowOffsetX`, `OPID 0x0205`).
    pub(crate) offset_x_emu: Option<i32>,
    /// How far the shadow lies below the shape, in EMUs (`shadowOffsetY`, `OPID 0x0206`).
    pub(crate) offset_y_emu: Option<i32>,
    /// Whether the shape casts its shadow (`fShadow` of the shadow booleans, `OPID 0x023F`).
    pub(crate) on: Option<bool>,
}

/// The kind of shadow that lies at an offset from its shape (`msoshadowOffset`).
const OFFSET_SHADOW: u32 = 0;
/// The offset of a shadow across and down where the shape sets none: 2 pt.
const DEFAULT_SHADOW_OFFSET_EMU: i32 = 25_400;
/// The color of a shadow where the shape sets none, or sets one that names no color.
const DEFAULT_SHADOW_RGB: [u8; 3] = [0x80, 0x80, 0x80];
/// The full opacity in 16.16 fixed point.
const FULL_OPACITY: u32 = 65_536;
/// The flag of an `OfficeArtCOLORREF` whose low 16 bits name a color of the shape (`fSysIndex`).
const COLOR_SYS_INDEX: u32 = 0x1000_0000;

/// The shadow that a shape casts: a copy of the shape's fill and line, moved by its offsets, in
/// its color at its opacity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CastShadow {
    pub(crate) offset_x_emu: i32,
    pub(crate) offset_y_emu: i32,
    pub(crate) rgb: String,
    pub(crate) opacity_fixed: u32,
}

impl ShapeProps {
    /// The shadow that the shape casts: none unless it sets `fShadow` and its shadow lies at an
    /// offset, the default kind, and otherwise the offsets, color and opacity that it sets, each
    /// with its default.
    pub(crate) fn cast_shadow(&self) -> Option<CastShadow> {
        let shadow = self.shadow;
        if shadow.on != Some(true) || shadow.kind.is_some_and(|kind| kind != OFFSET_SHADOW) {
            return None;
        }
        let [r, g, b] = shadow
            .color
            .and_then(|color| self.shadow_rgb(color))
            .unwrap_or(DEFAULT_SHADOW_RGB);
        Some(CastShadow {
            offset_x_emu: shadow.offset_x_emu.unwrap_or(DEFAULT_SHADOW_OFFSET_EMU),
            offset_y_emu: shadow.offset_y_emu.unwrap_or(DEFAULT_SHADOW_OFFSET_EMU),
            rgb: format!("{r:02X}{g:02X}{b:02X}"),
            opacity_fixed: shadow
                .opacity_fixed
                .unwrap_or(FULL_OPACITY)
                .min(FULL_OPACITY),
        })
    }

    /// The color of the `OfficeArtCOLORREF` `color` of the shape's shadow: a direct color as
    /// it is, or, with `fSysIndex`, the shape's fill color (index
    /// `0xF0`), its line color (`0xF2`), its line color when it draws a line and else its fill
    /// color (`0xF1`), or its fill color when it fills and else its line color (`0xF7`), with
    /// the operation of bits 8 to 15 and the amount `p` of bits 16 to 23: none (0), darkening
    /// (1), each channel `c` to `c * p / 255`, or lightening (2), to `255 - (255 - c) * p / 255`.
    /// `None` for any other color or operation.
    fn shadow_rgb(&self, color: u32) -> Option<[u8; 3]> {
        if color & COLOR_SYS_INDEX == 0 {
            return decode_odraw_color(color).and_then(|hex| hex_rgb(&hex));
        }
        let of_line = match color & 0xFF {
            0xF0 => false,
            0xF1 => self.stroked != Some(false),
            0xF2 => true,
            0xF7 => self.filled == Some(false),
            _ => return None,
        };
        let base = if of_line {
            hex_rgb(self.line_rgb.as_deref().unwrap_or("000000"))
        } else {
            hex_rgb(self.fill_rgb.as_deref().unwrap_or("FFFFFF"))
        }?;
        let amount = u16::from(color.to_le_bytes()[2]);
        let change = |channel: u8| -> Option<u8> {
            let channel = u16::from(channel);
            match (color >> 8) & 0xFF {
                0 => u8::try_from(channel).ok(),
                1 => u8::try_from(channel * amount / 255).ok(),
                2 => u8::try_from(255 - (255 - channel) * amount / 255).ok(),
                _ => None,
            }
        };
        Some([change(base[0])?, change(base[1])?, change(base[2])?])
    }
}

/// The channels of the color `hex`, written `RRGGBB`.
fn hex_rgb(hex: &str) -> Option<[u8; 3]> {
    let channel = |at: usize| {
        hex.get(at..at + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
    };
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// Decoded floating shape properties from `OfficeArtSpContainer`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShapeProps {
    pub(crate) spid: u32,
    pub(crate) shape_type: u16,
    /// `FSP.grfPersistent` flip bits (`0x40 = flipH`, `0x80 = flipV`).
    pub(crate) flip_flags: u8,
    /// Rotation in 60,000ths of a degree (from fixed 16.16 `OPID 0x0004`).
    pub(crate) rot_60k: Option<i32>,
    /// 1-based blip store index (`pib`, `OPID 0x0104`).
    pub(crate) pib: Option<u32>,
    /// Textbox story identifier (`lTxid`, `OPID 0x0080`).
    pub(crate) txid: Option<u32>,
    /// Image crop fractions from `OPID 0x0100..=0x0103` (fixed 16.16).
    pub(crate) src_rect: Option<CropRect>,
    /// Picture luminance/grayscale/bi-level adjustments (`0x0108`, `0x0109`, `0x013F`).
    pub(crate) effects: BlipEffects,
    pub(crate) fill_rgb: Option<String>,
    /// Fill opacity in 16.16 fixed-point (`0..=65_536`, from `OPID 0x0182`).
    pub(crate) fill_opacity_fixed: Option<u32>,
    pub(crate) filled: Option<bool>,
    pub(crate) line_rgb: Option<String>,
    pub(crate) line_width_emu: Option<u32>,
    pub(crate) line_cmpd: Option<&'static str>,
    /// The preset dash of the line (`lineDashing`, `OPID 0x01CE`).
    pub(crate) line_dash: Option<&'static str>,
    /// The ends of the line and of its dashes (`lineEndCapStyle`, `OPID 0x01D7`).
    pub(crate) line_cap: Option<&'static str>,
    pub(crate) stroked: Option<bool>,
    pub(crate) shadow: ShadowProps,
    pub(crate) rule: RuleProps,
    /// `WordArt` text (`gtextUNICODE`, complex `OPID 0x00C0`) and font (`gtextFont`, `OPID 0x00C5`).
    pub(crate) gtext_unicode: Option<String>,
    pub(crate) gtext_font: Option<String>,
    /// The other `WordArt` properties of the shape.
    pub(crate) gtext: GtextProps,
    pub(crate) body: TextboxBodyProps,
    pub(crate) anchor: AnchorOverrides,
    /// Tight/through wrap polygon vertices from `pWrapPolygonVertices` (complex `OPID 0x0383`),
    /// in `0..=21600` wrap-polygon units.
    pub(crate) wrap_polygon: Vec<(i32, i32)>,
    /// Group-relative child bounds `(left, top, right, bottom)` from `OfficeArtChildAnchor` (`0xF00F`).
    pub(crate) child_anchor: Option<[i32; 4]>,
    /// Blip embedded directly inside this shape container (rare fallback).
    pub(crate) embedded_blip: Option<BlipData>,
    /// The adjust values of the shape's geometry (`adjustValue` to `adjust10Value`,
    /// `OPID 0x0147..=0x0150`), signed, on the grid of 21,600 units across the shape.
    pub(crate) adjusts: [Option<i32>; ADJUST_COUNT],
}

/// The `WordArt` properties of a shape besides its text and font:
/// the alignment of its rows (`gtextAlign`, `OPID 0x00C2`), its size (`gtextSize`, `OPID 0x00C3`,
/// in 16.16 fixed points) and its booleans (`OPID 0x00FF`), each with the bit that says that the
/// shape sets it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GtextProps {
    pub(crate) align: Option<u32>,
    pub(crate) size: Option<u32>,
    /// The values of the booleans, in their bits of the low 16 bits of `OPID 0x00FF`.
    pub(crate) flags: u16,
    /// The booleans that the shape sets: the fUse bits of `OPID 0x00FF`, 16 bits above their
    /// booleans.
    pub(crate) set: u16,
}

impl GtextProps {
    /// `gtextFItalic`.
    pub(crate) const ITALIC: u16 = 0x0010;
    /// `gtextFBold`.
    pub(crate) const BOLD: u16 = 0x0020;
    /// `gtextFBestFit`.
    pub(crate) const BEST_FIT: u16 = 0x0100;
    /// `gtextFShrinkFit`.
    pub(crate) const SHRINK_FIT: u16 = 0x0200;
    /// `gtextFStretch`.
    pub(crate) const STRETCH: u16 = 0x0400;
    /// `gtextFKern`.
    pub(crate) const KERN: u16 = 0x1000;
    /// `fGtext`.
    pub(crate) const ON: u16 = 0x4000;

    /// The value of the boolean `bit`, or `None` when the shape does not set it.
    pub(crate) const fn flag(&self, bit: u16) -> Option<bool> {
        if self.set & bit == 0 {
            None
        } else {
            Some(self.flags & bit != 0)
        }
    }

    /// Takes the booleans of the value `val` of `OPID 0x00FF` that its fUse bits set.
    fn take_flags(&mut self, val: u32) {
        let set = u16::try_from(val >> 16).unwrap_or(0);
        let flags = u16::try_from(val & 0xFFFF).unwrap_or(0);
        self.flags = (self.flags & !set) | (flags & set);
        self.set |= set;
    }
}

/// The number of adjust values that a shape can set.
pub(crate) const ADJUST_COUNT: usize = 10;
/// The property ID of the first adjust value (`adjustValue`).
const FIRST_ADJUST: u16 = 0x0147;

/// Decoded `[MS-ODRAW]` shape group (`OfficeArtSpgrContainer` `0xF003`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShapeGroup {
    pub(crate) head: ShapeProps,
    /// Child coordinate space `(left, top, right, bottom)` from `OfficeArtSpgr` (`0xF009`).
    pub(crate) rcg_bounds: [i32; 4],
    pub(crate) children: Vec<GroupChild>,
}

/// One member inside a [`ShapeGroup`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GroupChild {
    Shape(ShapeProps),
    Group(ShapeGroup),
}

/// Floating anchor from `PlcSpaMom` or `PlcSpaHdr` (`FSPA`, `[MS-DOC]` section 2.9.103).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FloatAnchor {
    pub(crate) cp: u32,
    pub(crate) spid: u32,
    pub(crate) left_emu: i64,
    pub(crate) top_emu: i64,
    pub(crate) cx_emu: u64,
    pub(crate) cy_emu: u64,
    pub(crate) rel_h: &'static str,
    pub(crate) rel_v: &'static str,
    pub(crate) wrap_mode: u8,
    pub(crate) wrap_side: &'static str,
    pub(crate) behind_doc: bool,
}

/// Textbox story range from `PlcftxbxTxt` or `PlcfHdrtxbxTxt` (`FTXBXS`, section 2.9.104).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TextboxStory {
    pub(crate) index_1based: u32,
    pub(crate) lid: u32,
    pub(crate) cp_start: u32,
    pub(crate) cp_end: u32,
}

/// All parsed `[MS-ODRAW]` blips, shapes, and shape groups from `DggInfo`.
#[derive(Clone, Debug, Default)]
pub(crate) struct DrawingStore {
    pub(crate) blips: Vec<Option<BlipData>>,
    pub(crate) shapes: Vec<ShapeProps>,
    pub(crate) groups: Vec<ShapeGroup>,
    /// The shape IDs of the shapes and groups at the top of each drawing, in the order of the
    /// drawing's records: a later one lies above an earlier one of its layer.
    pub(crate) stack: Vec<u32>,
}

impl DrawingStore {
    /// Parses `DggInfo` from the table stream (`fcDggInfo`/`lcbDggInfo`), optionally resolving
    /// delayed blip offsets against `word_doc`.
    pub(crate) fn parse(dgg_info: &[u8], word_doc: &[u8]) -> Self {
        let mut store = Self::default();
        if dgg_info.len() < 8 {
            return store;
        }
        let mut budget = MAX_ODRAW_RECORDS;
        let mut pos = 0usize;
        while pos + 8 <= dgg_info.len() && budget > 0 {
            if let Some((hdr, payload, next)) = read_record(dgg_info, pos) {
                match hdr.rec_type {
                    REC_DGG_CONTAINER => {
                        walk_dgg(&mut store, payload, word_doc, 0, &mut budget);
                        pos = next;
                        continue;
                    }
                    REC_DG_CONTAINER | REC_SPGR_CONTAINER | REC_SP_CONTAINER => {
                        walk_shapes(&mut store, payload, 0, &mut budget);
                        pos = next;
                        continue;
                    }
                    _ => {}
                }
            }
            // In Word's DggInfo, a 1-byte layer tag (0x00=main, 0x01=header) precedes each
            // OfficeArtDgContainer after the initial OfficeArtDggContainer.
            pos += 1;
        }
        store
    }

    pub(crate) fn shape_by_spid(&self, spid: u32) -> Option<&ShapeProps> {
        self.shapes.iter().find(|s| s.spid == spid)
    }

    pub(crate) fn group_by_spid(&self, spid: u32) -> Option<&ShapeGroup> {
        self.groups.iter().find(|g| g.head.spid == spid)
    }

    /// The place of the shape or group `spid` in the order of the drawings ([`Self::stack`]),
    /// or `None` when no drawing holds it at its top.
    pub(crate) fn stack_place(&self, spid: u32) -> Option<usize> {
        self.stack.iter().position(|&s| s == spid)
    }

    pub(crate) fn blip_by_pib(&self, pib: u32) -> Option<&BlipData> {
        let idx = usize::try_from(pib.checked_sub(1)?).ok()?;
        self.blips.get(idx)?.as_ref()
    }
}

/// Parses an inline `PICF` + `OfficeArtInlineSpContainer` at `pic_loc` in the `Data` stream.
pub(crate) fn parse_inline_picture(
    data_stream: &[u8],
    word_doc: &[u8],
    pic_loc: u32,
) -> Option<InlinePicture> {
    let rec = slice_picf_record(data_stream, pic_loc)?;
    let cb_header = usize::from(read_u16(rec, 4, "PICF cbHeader").ok()?);
    let mm = read_i16(rec, 6, "PICF mm").ok()?;
    let (width_emu, height_emu, mut src_rect) = compute_picf_extents(rec);
    let payload = picf_payload(rec, cb_header, mm)?;
    let blip = extract_picf_blip(payload, word_doc, mm)?;
    let mut rot_60k = None;
    let mut flip_flags = 0u8;
    let mut effects = BlipEffects::default();
    if (mm == 0x0064 || mm == 0x0066)
        && let Some((sp, _, _)) = extract_inline_sp(payload)
    {
        if src_rect.is_none() && sp.pib.is_some() {
            src_rect = sp.src_rect;
        }
        effects = sp.effects;
        rot_60k = sp.rot_60k;
        flip_flags = sp.flip_flags;
    }

    Some(InlinePicture {
        cx_emu: width_emu,
        cy_emu: height_emu,
        src_rect,
        effects,
        rot_60k,
        flip_flags,
        blip,
    })
}

/// Parses the horizontal rule of an inline `PICF` + `OfficeArtInlineSpContainer` at `pic_loc`
/// in the `Data` stream: `None` unless the `PICF` holds a shape whose group booleans set
/// `fHorizRule`. The rule's size is its `dxWidthHR` by its `dxHeightHR`, each 0 where the shape
/// leaves it out, whatever size the `PICF` gives.
pub(crate) fn parse_inline_rule(data_stream: &[u8], pic_loc: u32) -> Option<InlineRule> {
    let rec = slice_picf_record(data_stream, pic_loc)?;
    let cb_header = usize::from(read_u16(rec, 4, "PICF cbHeader").ok()?);
    let mm = read_i16(rec, 6, "PICF mm").ok()?;
    if mm != 0x0064 && mm != 0x0066 {
        return None;
    }
    let (shape, _, _) = extract_inline_sp(picf_payload(rec, cb_header, mm)?)?;
    if shape.rule.on != Some(true) {
        return None;
    }
    let emu = |twips: Option<u32>| u64::from(twips.unwrap_or(0)) * EMU_PER_TWIP;
    Some(InlineRule {
        cx_emu: emu(shape.rule.width),
        cy_emu: emu(shape.rule.height),
        shape,
    })
}

fn extract_inline_sp(payload: &[u8]) -> Option<(ShapeProps, Option<[i32; 4]>, u32)> {
    let (hdr, body, _) = read_record(payload, 0)?;
    if hdr.rec_type != REC_SP_CONTAINER {
        return None;
    }
    let mut budget = MAX_ODRAW_RECORDS;
    parse_sp_container(body, &mut budget)
}

fn slice_picf_record(data_stream: &[u8], pic_loc: u32) -> Option<&[u8]> {
    let start = usize::try_from(pic_loc).ok()?;
    let lcb = usize::try_from(read_i32(data_stream, start, "PICF lcb").ok()?).ok()?;
    if lcb < 68 {
        return None;
    }
    let end = start.checked_add(lcb)?.min(data_stream.len());
    let rec = data_stream.get(start..end)?;
    (rec.len() >= 68).then_some(rec)
}

fn picf_payload(rec: &[u8], cb_header: usize, mm: i16) -> Option<&[u8]> {
    let mut off = cb_header.max(68);
    if mm == 0x0066
        && let Ok(name_len) = read_u8(rec, off, "PICF cchName")
    {
        off = off.saturating_add(1 + usize::from(name_len));
    }
    rec.get(off..)
}

fn extract_picf_blip(payload: &[u8], word_doc: &[u8], mm: i16) -> Option<BlipData> {
    if mm == 0x0008 && payload.len() >= 18 {
        return Some(BlipData {
            kind: ImageKind::Wmf,
            bytes: payload.to_vec(),
        });
    }
    let mut budget = MAX_ODRAW_RECORDS;
    find_first_blip(payload, word_doc, 0, &mut budget)
}

fn compute_picf_extents(rec: &[u8]) -> (u64, u64, Option<CropRect>) {
    let dxa = i64::from(read_u16(rec, 28, "dxaGoal").unwrap_or(1440));
    let dya = i64::from(read_u16(rec, 30, "dyaGoal").unwrap_or(1440));
    let mx = i64::from(read_u16(rec, 32, "mx").unwrap_or(1000)).max(1);
    let my = i64::from(read_u16(rec, 34, "my").unwrap_or(1000)).max(1);
    let crop_l = i64::from(read_i16(rec, 36, "cropL").unwrap_or(0));
    let crop_t = i64::from(read_i16(rec, 38, "cropT").unwrap_or(0));
    let crop_r = i64::from(read_i16(rec, 40, "cropR").unwrap_or(0));
    let crop_b = i64::from(read_i16(rec, 42, "cropB").unwrap_or(0));

    let scaled_w = (dxa * mx) / 1000;
    let scaled_h = (dya * my) / 1000;
    let w_twips = (scaled_w - crop_l - crop_r).max(20);
    let h_twips = (scaled_h - crop_t - crop_b).max(20);
    let cx = u64::try_from(w_twips)
        .unwrap_or(1440)
        .saturating_mul(EMU_PER_TWIP);
    let cy = u64::try_from(h_twips)
        .unwrap_or(1440)
        .saturating_mul(EMU_PER_TWIP);
    let src_rect = if (crop_l | crop_t | crop_r | crop_b) != 0 && scaled_w > 0 && scaled_h > 0 {
        let pct = |c: i64, total: i64| i32::try_from((c * 100_000) / total).unwrap_or(0);
        Some(CropRect {
            l: pct(crop_l, scaled_w),
            t: pct(crop_t, scaled_h),
            r: pct(crop_r, scaled_w),
            b: pct(crop_b, scaled_h),
        })
    } else {
        None
    };
    (cx, cy, src_rect)
}

/// Parses `PlcSpaMom` or `PlcSpaHdr` (`FSPA`, 26 bytes per entry) into [`FloatAnchor`] entries.
pub(crate) fn parse_plc_spa(data: &[u8]) -> Vec<FloatAnchor> {
    let stride = 4 + FSPA_SIZE;
    if data.len() < 4 + stride || !(data.len() - 4).is_multiple_of(stride) {
        return Vec::new();
    }
    let count = ((data.len() - 4) / stride).min(MAX_SHAPES);
    let fspa_base = (count + 1) * 4;
    let mut out = Vec::with_capacity(count);

    for i in 0..count {
        let Ok(cp) = read_u32(data, i * 4, "PlcSpa cp") else {
            break;
        };
        let off = fspa_base + i * FSPA_SIZE;
        let Some(rec) = data.get(off..off + FSPA_SIZE) else {
            break;
        };
        if let Some(anchor) = decode_fspa(cp, rec) {
            out.push(anchor);
        }
    }
    out
}

fn decode_fspa(cp: u32, rec: &[u8]) -> Option<FloatAnchor> {
    let spid = read_u32(rec, 0, "FSPA spid").ok()?;
    let left = i64::from(read_i32(rec, 4, "FSPA xaLeft").ok()?);
    let top = i64::from(read_i32(rec, 8, "FSPA yaTop").ok()?);
    let right = i64::from(read_i32(rec, 12, "FSPA xaRight").ok()?);
    let bottom = i64::from(read_i32(rec, 16, "FSPA yaBottom").ok()?);
    let flags = read_u16(rec, 20, "FSPA flags").ok()?;

    let bx = (flags >> 1) & 0x03;
    let by = (flags >> 3) & 0x03;
    let wr = u8::try_from((flags >> 5) & 0x0F).unwrap_or(3);
    let wrk = (flags >> 9) & 0x0F;
    let behind_doc = (flags & 0x4000) != 0;

    // The box keeps the size that the file gives, also when a side is zero: a straight line
    // across the page has a box of no height, and a box made taller would draw it slanted.
    let w_twips = right.saturating_sub(left).max(0);
    let h_twips = bottom.saturating_sub(top).max(0);
    Some(FloatAnchor {
        cp,
        spid,
        left_emu: left.saturating_mul(i64::try_from(EMU_PER_TWIP).unwrap_or(635)),
        top_emu: top.saturating_mul(i64::try_from(EMU_PER_TWIP).unwrap_or(635)),
        cx_emu: u64::try_from(w_twips)
            .unwrap_or(1440)
            .saturating_mul(EMU_PER_TWIP),
        cy_emu: u64::try_from(h_twips)
            .unwrap_or(1440)
            .saturating_mul(EMU_PER_TWIP),
        rel_h: match bx {
            0 => "margin",
            1 => "page",
            3 => "character",
            _ => "column",
        },
        rel_v: match by {
            0 => "margin",
            1 => "page",
            3 => "line",
            _ => "paragraph",
        },
        wrap_mode: wr,
        wrap_side: match wrk {
            1 => "left",
            2 => "right",
            3 => "largest",
            _ => "bothSides",
        },
        behind_doc,
    })
}

/// Parses `PlcftxbxTxt` or `PlcfHdrtxbxTxt` (`FTXBXS`, 22 bytes per entry).
pub(crate) fn parse_plc_txbx(data: &[u8], story_base: u32) -> Vec<TextboxStory> {
    let stride = 4 + FTXBXS_SIZE;
    if data.len() < 4 + stride || !(data.len() - 4).is_multiple_of(stride) {
        return Vec::new();
    }
    let count = ((data.len() - 4) / stride).min(MAX_SHAPES);
    let ftx_base = (count + 1) * 4;
    let mut out = Vec::with_capacity(count);

    for i in 0..count {
        let Ok(cp0) = read_u32(data, i * 4, "PlcftxbxTxt cp0") else {
            break;
        };
        let Ok(cp1) = read_u32(data, (i + 1) * 4, "PlcftxbxTxt cp1") else {
            break;
        };
        let off = ftx_base + i * FTXBXS_SIZE;
        let lid = read_u32(data, off + 14, "FTXBXS lid").unwrap_or(0);
        if cp1 > cp0 {
            out.push(TextboxStory {
                index_1based: u32::try_from(i + 1).unwrap_or(1),
                lid,
                cp_start: story_base.saturating_add(cp0),
                cp_end: story_base.saturating_add(cp1),
            });
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
struct RecHeader {
    ver: u8,
    instance: u16,
    rec_type: u16,
}

fn read_record(data: &[u8], pos: usize) -> Option<(RecHeader, &[u8], usize)> {
    let ver_inst = read_u16(data, pos, "ODRAW ver/inst").ok()?;
    let rec_type = read_u16(data, pos + 2, "ODRAW recType").ok()?;
    let rec_len = usize::try_from(read_u32(data, pos + 4, "ODRAW recLen").ok()?).ok()?;
    let body_start = pos.checked_add(8)?;
    let body_end = body_start.checked_add(rec_len)?;
    let payload = data.get(body_start..body_end)?;
    let hdr = RecHeader {
        ver: u8::try_from(ver_inst & 0x000F).unwrap_or(0),
        instance: ver_inst >> 4,
        rec_type,
    };
    Some((hdr, payload, body_end))
}

fn walk_dgg(
    store: &mut DrawingStore,
    data: &[u8],
    word_doc: &[u8],
    depth: usize,
    budget: &mut usize,
) {
    if depth >= MAX_ODRAW_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() && *budget > 0 {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(data, pos) else {
            break;
        };
        if hdr.rec_type == REC_BSTORE_CONTAINER {
            walk_bstore(store, payload, word_doc, depth + 1, budget);
        }
        pos = next;
    }
}

fn walk_bstore(
    store: &mut DrawingStore,
    data: &[u8],
    word_doc: &[u8],
    depth: usize,
    budget: &mut usize,
) {
    if depth >= MAX_ODRAW_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() && *budget > 0 && store.blips.len() < MAX_SHAPES {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(data, pos) else {
            break;
        };
        if hdr.rec_type == REC_FBSE {
            store.blips.push(parse_fbse(payload, word_doc, budget));
        }
        pos = next;
    }
}

fn parse_fbse(payload: &[u8], word_doc: &[u8], budget: &mut usize) -> Option<BlipData> {
    if payload.len() < 36 {
        return None;
    }
    let fo_delay = usize::try_from(read_u32(payload, 28, "FBSE foDelay").ok()?).ok()?;
    let cb_name = usize::from(read_u8(payload, 33, "FBSE cbName").ok()?);
    let embedded_off = 36usize.saturating_add(cb_name);
    if let Some(rest) = payload.get(embedded_off..)
        && rest.len() >= 8
        && let Some(blip) = find_first_blip(rest, word_doc, 0, budget)
    {
        return Some(blip);
    }
    if fo_delay > 0
        && let Some(ext) = word_doc.get(fo_delay..)
        && let Some((hdr, blip_payload, _)) = read_record(ext, 0)
    {
        return decode_blip_record(hdr, blip_payload);
    }
    None
}

fn walk_shapes(store: &mut DrawingStore, data: &[u8], depth: usize, budget: &mut usize) {
    if depth >= MAX_ODRAW_DEPTH || store.shapes.len() + store.groups.len() >= MAX_SHAPES {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len()
        && *budget > 0
        && store.shapes.len() + store.groups.len() < MAX_SHAPES
    {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(data, pos) else {
            break;
        };
        match hdr.rec_type {
            REC_SP_CONTAINER => {
                if let Some((shape, _, _)) = parse_sp_container(payload, budget) {
                    store.stack.push(shape.spid);
                    store.shapes.push(shape);
                }
            }
            REC_DG_CONTAINER if hdr.ver == 0x0F => {
                walk_shapes(store, payload, depth + 1, budget);
            }
            REC_SPGR_CONTAINER if hdr.ver == 0x0F => {
                walk_spgr_container(store, payload, depth + 1, budget);
            }
            _ => {}
        }
        pos = next;
    }
}

fn walk_spgr_container(store: &mut DrawingStore, data: &[u8], depth: usize, budget: &mut usize) {
    let Some((first_hdr, first_payload, after_first)) = read_record(data, 0) else {
        return;
    };
    if first_hdr.rec_type != REC_SP_CONTAINER {
        walk_shapes(store, data, depth, budget);
        return;
    }
    let Some((head, spgr_bounds, grf)) = parse_sp_container(first_payload, budget) else {
        return;
    };
    // Bit 2 (`0x04`) = `fPatriarch`: root drawing layer container whose direct children are
    // top-level shapes and top-level user groups.
    if (grf & 0x04) != 0 {
        if let Some(rest) = data.get(after_first..) {
            walk_shapes(store, rest, depth, budget);
        }
        return;
    }
    let Some(rcg_bounds) = spgr_bounds.filter(|_| (grf & 0x01) != 0) else {
        store.stack.push(head.spid);
        store.shapes.push(head);
        if let Some(rest) = data.get(after_first..) {
            walk_shapes(store, rest, depth, budget);
        }
        return;
    };
    store.stack.push(head.spid);
    store.groups.push(build_shape_group(
        head,
        rcg_bounds,
        data.get(after_first..).unwrap_or(&[]),
        depth,
        budget,
    ));
}

fn parse_group_container(data: &[u8], depth: usize, budget: &mut usize) -> Option<ShapeGroup> {
    if depth >= MAX_ODRAW_DEPTH {
        return None;
    }
    let (first_hdr, first_payload, after_first) = read_record(data, 0)?;
    if first_hdr.rec_type != REC_SP_CONTAINER {
        return None;
    }
    let (head, spgr_bounds, grf) = parse_sp_container(first_payload, budget)?;
    let rcg_bounds = spgr_bounds.filter(|_| (grf & 0x01) != 0)?;
    Some(build_shape_group(
        head,
        rcg_bounds,
        data.get(after_first..).unwrap_or(&[]),
        depth,
        budget,
    ))
}

fn build_shape_group(
    head: ShapeProps,
    rcg_bounds: [i32; 4],
    rest: &[u8],
    depth: usize,
    budget: &mut usize,
) -> ShapeGroup {
    let mut children = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= rest.len() && *budget > 0 && children.len() < MAX_SHAPES {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(rest, pos) else {
            break;
        };
        match hdr.rec_type {
            REC_SP_CONTAINER => {
                if let Some((sp, _, _)) = parse_sp_container(payload, budget) {
                    children.push(GroupChild::Shape(sp));
                }
            }
            REC_SPGR_CONTAINER if hdr.ver == 0x0F => {
                if let Some(sub) = parse_group_container(payload, depth + 1, budget) {
                    children.push(GroupChild::Group(sub));
                }
            }
            _ => {}
        }
        pos = next;
    }
    ShapeGroup {
        head,
        rcg_bounds,
        children,
    }
}

fn read_rect_i32(body: &[u8]) -> Option<[i32; 4]> {
    if body.len() < 16 {
        return None;
    }
    Some([
        read_i32(body, 0, "rect l").ok()?,
        read_i32(body, 4, "rect t").ok()?,
        read_i32(body, 8, "rect r").ok()?,
        read_i32(body, 12, "rect b").ok()?,
    ])
}

fn parse_sp_container(
    payload: &[u8],
    budget: &mut usize,
) -> Option<(ShapeProps, Option<[i32; 4]>, u32)> {
    let mut shape = ShapeProps::default();
    let mut spgr_bounds = None;
    let mut fsp_grf = 0u32;
    let mut has_fsp = false;
    let mut pos = 0usize;
    while pos + 8 <= payload.len() && *budget > 0 {
        *budget -= 1;
        let Some((hdr, body, next)) = read_record(payload, pos) else {
            break;
        };
        match hdr.rec_type {
            REC_SPGR => spgr_bounds = read_rect_i32(body),
            REC_CHILD_ANCHOR => shape.child_anchor = read_rect_i32(body),
            REC_FSP if body.len() >= 8 => {
                shape.spid = read_u32(body, 0, "FSP spid").unwrap_or(0);
                fsp_grf = read_u32(body, 4, "FSP grfPersistent").unwrap_or(0);
                shape.flip_flags = u8::try_from(fsp_grf & 0xC0).unwrap_or(0);
                shape.shape_type = hdr.instance;
                has_fsp = true;
            }
            REC_FOPT | REC_TERTIARY_FOPT => apply_fopt(&mut shape, hdr.instance, body),
            t if is_blip_type(t) => {
                shape.embedded_blip = decode_blip_record(hdr, body);
            }
            _ => {}
        }
        pos = next;
    }
    has_fsp.then_some((shape, spgr_bounds, fsp_grf))
}

fn apply_fopt(shape: &mut ShapeProps, count: u16, body: &[u8]) {
    let entries = usize::from(count).min(body.len() / 6);
    let mut complex_off = entries * 6;
    for i in 0..entries {
        let off = i * 6;
        let Ok(raw_opid) = read_u16(body, off, "FOPT opid") else {
            break;
        };
        let Ok(val) = read_u32(body, off + 2, "FOPT op") else {
            break;
        };
        let pid = raw_opid & 0x3FFF;
        if (raw_opid & 0x8000) != 0 {
            let len = usize::try_from(val).unwrap_or(0);
            if let Some(end) = complex_off.checked_add(len)
                && let Some(raw) = body.get(complex_off..end)
            {
                apply_fopt_complex_prop(shape, pid, raw);
                complex_off = end;
            }
            continue;
        }
        apply_fopt_prop(shape, pid, val);
    }
}

fn apply_fopt_complex_prop(shape: &mut ShapeProps, pid: u16, raw: &[u8]) {
    if pid == 0x0383 {
        shape.wrap_polygon = parse_wrap_polygon_vertices(raw);
        return;
    }
    if pid != 0x00C0 && pid != 0x00C5 {
        return;
    }
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .take_while(|&u| u != 0)
        .collect();
    let s = String::from_utf16_lossy(&units);
    if !s.is_empty() {
        match pid {
            0x00C0 => shape.gtext_unicode = Some(s),
            0x00C5 => shape.gtext_font = Some(s),
            _ => {}
        }
    }
}

/// Decodes `[MS-ODRAW]` section 2.3.19.1 `pWrapPolygonVertices` (`IMsoArray` of 8-byte `(i32, i32)`
/// or 4-byte `(i16, i16)` points in `0..=21600` wrap-polygon coordinates).
fn parse_wrap_polygon_vertices(raw: &[u8]) -> Vec<(i32, i32)> {
    let (Ok(n_elems), Ok(cb_elem)) = (
        read_u16(raw, 0, "pWrapPolygonVertices nElems"),
        read_u16(raw, 4, "pWrapPolygonVertices cbElem"),
    ) else {
        return Vec::new();
    };
    let Some(data) = raw.get(6..) else {
        return Vec::new();
    };
    let elem_size = match cb_elem {
        8 => 8usize,
        4 | 0xFFF0 => 4usize,
        _ => return Vec::new(),
    };
    let count = usize::from(n_elems).min(data.len() / elem_size);
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let off = i * elem_size;
        let pair = if elem_size == 8 {
            read_i32(data, off, "wrapPoly x")
                .ok()
                .zip(read_i32(data, off + 4, "wrapPoly y").ok())
        } else {
            read_i16(data, off, "wrapPoly x16")
                .ok()
                .zip(read_i16(data, off + 2, "wrapPoly y16").ok())
                .map(|(x, y)| (i32::from(x), i32::from(y)))
        };
        if let Some(pt) = pair {
            pts.push(pt);
        }
    }
    pts
}

fn apply_fopt_prop(shape: &mut ShapeProps, pid: u16, val: u32) {
    apply_rule_prop(&mut shape.rule, pid, val);
    if apply_fopt_text_prop(&mut shape.body, pid, val)
        || apply_fopt_anchor_prop(&mut shape.anchor, pid, val)
        || apply_fopt_crop_prop(&mut shape.src_rect, pid, val)
        || apply_fopt_blip_effect(&mut shape.effects, pid, val)
    {
        return;
    }
    if let Some(adjust) = pid
        .checked_sub(FIRST_ADJUST)
        .and_then(|place| shape.adjusts.get_mut(usize::from(place)))
    {
        *adjust = Some(i32::from_ne_bytes(val.to_ne_bytes()));
        return;
    }
    match pid {
        0x0004 => shape.rot_60k = Some(fixed16_to_rot60k(val)),
        0x00C2 => shape.gtext.align = Some(val),
        0x00C3 => shape.gtext.size = Some(val),
        0x00FF => shape.gtext.take_flags(val),
        0x0080 => shape.txid = Some(val),
        0x0104 => shape.pib = Some(val),
        0x0181 => shape.fill_rgb = decode_odraw_color(val),
        0x0182 => shape.fill_opacity_fixed = Some(val.min(65_536)),
        0x01BF if (val & 0x0010_0000) != 0 => shape.filled = Some((val & 0x0010) != 0),
        0x01C0 => shape.line_rgb = decode_odraw_color(val),
        0x01CB => shape.line_width_emu = Some(val),
        0x01CD => {
            shape.line_cmpd = match val {
                0 => Some("sng"),
                1 => Some("dbl"),
                2 => Some("thickThin"),
                3 => Some("thinThick"),
                4 => Some("tri"),
                _ => None,
            };
        }
        // `lineDashing`. The join style of the line's corners (`lineJoinStyle`, `0x01D6`)
        // leaves the line unbroken.
        0x01CE => {
            shape.line_dash = match val {
                0 => Some("solid"),
                1 => Some("sysDash"),
                2 => Some("sysDot"),
                3 => Some("sysDashDot"),
                4 => Some("sysDashDotDot"),
                5 => Some("dot"),
                6 => Some("dash"),
                7 => Some("lgDash"),
                8 => Some("dashDot"),
                9 => Some("lgDashDot"),
                10 => Some("lgDashDotDot"),
                _ => None,
            };
        }
        // `lineEndCapStyle`: round, square or flat ends of the line and of each of its dashes.
        0x01D7 => {
            shape.line_cap = match val {
                0 => Some("rnd"),
                1 => Some("sq"),
                2 => Some("flat"),
                _ => None,
            };
        }
        0x01FF if (val & 0x0008_0000) != 0 => shape.stroked = Some((val & 0x0008) != 0),
        0x0200..=0x023F => apply_shadow_prop(&mut shape.shadow, pid, val),
        _ => {}
    }
}

/// Reads the horizontal rule property `pid` of the value `val` into `rule`: `pctHR`, `alignHR`,
/// `dxHeightHR` and `dxWidthHR`, and from the group booleans `fHorizRule`, `fNoshadeHR` and
/// `fStandardHR`, each where its fUse bit, 16 bits above it, sets it.
fn apply_rule_prop(rule: &mut RuleProps, pid: u16, val: u32) {
    let bit = |flag: u32| ((val >> 16) & flag != 0).then_some(val & flag != 0);
    match pid {
        0x0393 => rule.share = Some(val),
        0x0394 => rule.align = Some(val),
        0x0395 => rule.height = Some(val),
        0x0396 => rule.width = Some(val),
        0x03BF => {
            rule.on = bit(0x0800).or(rule.on);
            rule.no_shade = bit(0x1000).or(rule.no_shade);
            rule.standard = bit(0x2000).or(rule.standard);
        }
        _ => {}
    }
}

/// Reads the shadow property `pid` of the value `val` into
/// `shadow`: the kind, color, opacity and offsets, and `fShadow` where `fUsefShadow` sets it.
fn apply_shadow_prop(shadow: &mut ShadowProps, pid: u16, val: u32) {
    match pid {
        0x0200 => shadow.kind = Some(val),
        0x0201 => shadow.color = Some(val),
        0x0204 => shadow.opacity_fixed = Some(val),
        0x0205 => shadow.offset_x_emu = Some(val.cast_signed()),
        0x0206 => shadow.offset_y_emu = Some(val.cast_signed()),
        0x023F if (val & 0x0002_0000) != 0 => shadow.on = Some((val & 0x0002) != 0),
        _ => {}
    }
}

fn apply_fopt_blip_effect(effects: &mut BlipEffects, pid: u16, val: u32) -> bool {
    match pid {
        0x0108 => effects.contrast_fixed = Some(i32::from_ne_bytes(val.to_ne_bytes())),
        0x0109 => effects.brightness_fixed = Some(i32::from_ne_bytes(val.to_ne_bytes())),
        0x013F => {
            if (val & 0x0002_0000) != 0 {
                effects.grayscale = (val & 0x0002) != 0;
            }
            if (val & 0x0001_0000) != 0 {
                effects.bi_level = (val & 0x0001) != 0;
            }
        }
        _ => return false,
    }
    true
}

fn apply_fopt_text_prop(body: &mut TextboxBodyProps, pid: u16, val: u32) -> bool {
    match pid {
        0x0081 => body.l_ins = Some(val),
        0x0082 => body.t_ins = Some(val),
        0x0083 => body.r_ins = Some(val),
        0x0084 => body.b_ins = Some(val),
        0x0085 => body.wrap_none = val == 2,
        0x0087 => {
            body.anchor = match val {
                0 | 3 => Some("t"),
                1 | 4 => Some("ctr"),
                2 | 5 => Some("b"),
                _ => None,
            };
        }
        0x0088 => {
            body.vert = match val {
                1 | 3 => Some("eaVert"),
                2 => Some("vert270"),
                _ => None,
            };
        }
        0x00BF if (val & 0x0002_0000) != 0 => body.auto_fit = (val & 0x0002) != 0,
        _ => return false,
    }
    true
}

fn apply_fopt_anchor_prop(a: &mut AnchorOverrides, pid: u16, val: u32) -> bool {
    match pid {
        0x0384 => a.dist_l = Some(val),
        0x0385 => a.dist_t = Some(val),
        0x0386 => a.dist_r = Some(val),
        0x0387 => a.dist_b = Some(val),
        0x038F => a.align_h = odraw_pos_h(val),
        0x0390 => a.rel_h = odraw_rel_h(val),
        0x0391 => a.align_v = odraw_pos_v(val),
        0x0392 => a.rel_v = odraw_rel_v(val),
        0x03BF => apply_anchor_bool_flags(a, val),
        0x053F if (val & 0x0001_0000) != 0 => a.pseudo_inline = (val & 0x0001) != 0,
        _ => return false,
    }
    true
}

fn apply_anchor_bool_flags(a: &mut AnchorOverrides, val: u32) {
    if (val & 0x0200_0000) != 0 {
        a.allow_overlap = Some((val & 0x0200) != 0);
    }
    if (val & 0x0020_0000) != 0 {
        a.behind_doc = Some((val & 0x0020) != 0);
    }
    if (val & 0x8000_0000) != 0 {
        a.layout_in_cell = Some((val & 0x8000) != 0);
    }
}

fn apply_fopt_crop_prop(slot: &mut Option<CropRect>, pid: u16, val: u32) -> bool {
    let pct = fixed16_to_pct100k(val);
    let rect = slot.get_or_insert(CropRect {
        l: 0,
        t: 0,
        r: 0,
        b: 0,
    });
    match pid {
        0x0100 => rect.t = pct,
        0x0101 => rect.b = pct,
        0x0102 => rect.l = pct,
        0x0103 => rect.r = pct,
        _ => {
            if *rect
                == (CropRect {
                    l: 0,
                    t: 0,
                    r: 0,
                    b: 0,
                })
            {
                *slot = None;
            }
            return false;
        }
    }
    true
}

fn fixed16_to_pct100k(val: u32) -> i32 {
    let signed = i64::from(val.cast_signed());
    i32::try_from((signed * 100_000) / 65_536).unwrap_or(0)
}

fn fixed16_to_rot60k(val: u32) -> i32 {
    let signed = i64::from(val.cast_signed());
    i32::try_from((signed * 60_000) / 65_536).unwrap_or(0)
}

const fn odraw_pos_h(val: u32) -> Option<&'static str> {
    match val {
        1 => Some("left"),
        2 => Some("center"),
        3 => Some("right"),
        4 => Some("inside"),
        5 => Some("outside"),
        _ => None,
    }
}

const fn odraw_pos_v(val: u32) -> Option<&'static str> {
    match val {
        1 => Some("top"),
        2 => Some("center"),
        3 => Some("bottom"),
        4 => Some("inside"),
        5 => Some("outside"),
        _ => None,
    }
}

const fn odraw_rel_h(val: u32) -> Option<&'static str> {
    match val {
        0 => Some("margin"),
        1 => Some("page"),
        2 => Some("column"),
        3 => Some("character"),
        _ => None,
    }
}

const fn odraw_rel_v(val: u32) -> Option<&'static str> {
    match val {
        0 => Some("margin"),
        1 => Some("page"),
        2 => Some("paragraph"),
        3 => Some("line"),
        _ => None,
    }
}

fn decode_odraw_color(val: u32) -> Option<String> {
    // High byte flags: 0x08/0x10 = palette/system index; 0x00/0x02 = direct 0x00BBGGRR.
    if (val >> 24) & 0x08 != 0 {
        return None;
    }
    let r = val & 0xFF;
    let g = (val >> 8) & 0xFF;
    let b = (val >> 16) & 0xFF;
    Some(format!("{r:02X}{g:02X}{b:02X}"))
}

fn find_first_blip(
    data: &[u8],
    word_doc: &[u8],
    depth: usize,
    budget: &mut usize,
) -> Option<BlipData> {
    if depth >= MAX_ODRAW_DEPTH {
        return None;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() && *budget > 0 {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(data, pos) else {
            break;
        };
        if is_blip_type(hdr.rec_type)
            && let Some(blip) = decode_blip_record(hdr, payload)
        {
            return Some(blip);
        }
        if hdr.rec_type == REC_FBSE
            && let Some(blip) = parse_fbse(payload, word_doc, budget)
        {
            return Some(blip);
        }
        if hdr.ver == 0x0F
            && let Some(blip) = find_first_blip(payload, word_doc, depth + 1, budget)
        {
            return Some(blip);
        }
        pos = next;
    }
    None
}

const fn is_blip_type(rec_type: u16) -> bool {
    matches!(
        rec_type,
        REC_BLIP_EMF
            | REC_BLIP_WMF
            | REC_BLIP_JPEG_1
            | REC_BLIP_PNG
            | REC_BLIP_DIB
            | REC_BLIP_TIFF
            | REC_BLIP_JPEG_2
    )
}

fn decode_blip_record(hdr: RecHeader, payload: &[u8]) -> Option<BlipData> {
    match hdr.rec_type {
        REC_BLIP_PNG | REC_BLIP_JPEG_1 | REC_BLIP_JPEG_2 | REC_BLIP_DIB | REC_BLIP_TIFF => {
            decode_bitmap_blip(hdr, payload)
        }
        REC_BLIP_EMF => decode_metafile_blip(hdr, payload, ImageKind::Emf, 0x03D5),
        REC_BLIP_WMF => decode_metafile_blip(hdr, payload, ImageKind::Wmf, 0x0217),
        _ => None,
    }
}

fn decode_bitmap_blip(hdr: RecHeader, payload: &[u8]) -> Option<BlipData> {
    let two_uids = matches!(
        (hdr.rec_type, hdr.instance),
        (REC_BLIP_PNG, 0x06E1)
            | (REC_BLIP_JPEG_1, 0x046B)
            | (REC_BLIP_JPEG_2, 0x06E3)
            | (REC_BLIP_DIB, 0x07A9)
            | (REC_BLIP_TIFF, 0x06E5)
    );
    let skip = if two_uids { 33 } else { 17 };
    let raw = payload.get(skip..)?;
    if raw.is_empty() || u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_BLIP_BYTES {
        return None;
    }
    if hdr.rec_type == REC_BLIP_DIB {
        let bmp = wrap_dib_as_bmp(raw)?;
        return Some(BlipData {
            kind: ImageKind::Bmp,
            bytes: bmp,
        });
    }
    let kind = sniff_bitmap_kind(raw, hdr.rec_type);
    Some(BlipData {
        kind,
        bytes: raw.to_vec(),
    })
}

fn sniff_bitmap_kind(raw: &[u8], rec_type: u16) -> ImageKind {
    if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageKind::Png
    } else if raw.starts_with(b"\xFF\xD8\xFF") {
        ImageKind::Jpeg
    } else if raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a") {
        ImageKind::Gif
    } else if raw.starts_with(b"BM") {
        ImageKind::Bmp
    } else if matches!(rec_type, REC_BLIP_JPEG_1 | REC_BLIP_JPEG_2) {
        ImageKind::Jpeg
    } else {
        ImageKind::Png
    }
}

fn wrap_dib_as_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = read_u32(dib, 0, "BITMAPINFOHEADER biSize").ok()?;
    let bit_count = read_u16(dib, 14, "BITMAPINFOHEADER biBitCount").ok()?;
    let clr_used = read_u32(dib, 32, "BITMAPINFOHEADER biClrUsed").ok()?;
    let palette_entries = if clr_used > 0 {
        clr_used
    } else if bit_count <= 8 {
        1u32.checked_shl(u32::from(bit_count)).unwrap_or(0)
    } else {
        0
    };
    let pixel_off = 14u32
        .checked_add(header_size)?
        .checked_add(palette_entries.checked_mul(4)?)?;
    let file_size = 14u32.checked_add(u32::try_from(dib.len()).ok()?)?;

    let mut out = Vec::with_capacity(14 + dib.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixel_off.to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

/// Aldus `META_PLACEABLE` magic key (MS-WMF 2.3.2.3).
const WMF_PLACEABLE_KEY: [u8; 4] = 0x9AC6_CDD7_u32.to_le_bytes();

/// Hundredths of a millimeter per inch (`25.4 * 100`).
const WMF_HUNDREDTHS_MM_PER_INCH: u16 = 2_540;

/// EMUs per hundredth of a millimeter (`914_400 / 2_540`).
const EMUS_PER_HUNDREDTH_MM: i64 = 360;

/// Wraps a bare WMF stream in a 22-byte Aldus `META_PLACEABLE` header using `pt_size_emu`
/// (from `OfficeArtMetafileHeader.ptSize`, in EMUs), clamped to `i16::MAX` hundredths of a
/// millimeter as Word for Windows does when opening legacy `.doc` WMF blips.
fn wrap_wmf_placeable(raw_wmf: Vec<u8>, pt_size_emu: (i32, i32)) -> Vec<u8> {
    if raw_wmf.starts_with(&WMF_PLACEABLE_KEY) || pt_size_emu.0 <= 0 || pt_size_emu.1 <= 0 {
        return raw_wmf;
    }
    let to_hmm = |emu: i32| -> i16 {
        let hmm = (i64::from(emu) + EMUS_PER_HUNDREDTH_MM / 2) / EMUS_PER_HUNDREDTH_MM;
        i16::try_from(hmm.clamp(1, i64::from(i16::MAX))).unwrap_or(i16::MAX)
    };
    let right = to_hmm(pt_size_emu.0);
    let bottom = to_hmm(pt_size_emu.1);
    let words: [u16; 10] = [
        u16::from_le_bytes([WMF_PLACEABLE_KEY[0], WMF_PLACEABLE_KEY[1]]),
        u16::from_le_bytes([WMF_PLACEABLE_KEY[2], WMF_PLACEABLE_KEY[3]]),
        0, // HWmf
        0, // BoundingBox.Left
        0, // BoundingBox.Top
        right.cast_unsigned(),
        bottom.cast_unsigned(),
        WMF_HUNDREDTHS_MM_PER_INCH,
        0, // Reserved (low)
        0, // Reserved (high)
    ];
    let checksum = words.iter().fold(0u16, |acc, &w| acc ^ w);
    let mut out = Vec::with_capacity(22 + raw_wmf.len());
    for word in words {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&raw_wmf);
    out
}

fn decompress_metafile_body(raw: &[u8], compression: u8) -> Option<Vec<u8>> {
    if compression == 0 {
        let mut decoder = ZlibDecoder::new(raw).take(MAX_BLIP_BYTES + 1);
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).ok()?;
        (u64::try_from(out.len()).unwrap_or(u64::MAX) <= MAX_BLIP_BYTES).then_some(out)
    } else if compression == 254 {
        (u64::try_from(raw.len()).unwrap_or(u64::MAX) <= MAX_BLIP_BYTES).then(|| raw.to_vec())
    } else {
        None
    }
}

fn decode_metafile_blip(
    hdr: RecHeader,
    payload: &[u8],
    kind: ImageKind,
    two_uid_inst: u16,
) -> Option<BlipData> {
    let uid_bytes = if hdr.instance == two_uid_inst { 32 } else { 16 };
    // OfficeArtMetafileHeader is 34 bytes: cb(4) + rcBounds(16) + ptSize(8) + cbSave(4) + comp(1) + filter(1)
    let hdr_end = uid_bytes + 34;
    let pt_w = read_i32(payload, uid_bytes + 20, "metafile ptSize.x").ok()?;
    let pt_h = read_i32(payload, uid_bytes + 24, "metafile ptSize.y").ok()?;
    let compression = read_u8(payload, uid_bytes + 32, "metafile compression").ok()?;
    let raw = payload.get(hdr_end..)?;
    if raw.is_empty() {
        return None;
    }
    let bytes = decompress_metafile_body(raw, compression)?;
    let bytes = if kind == ImageKind::Wmf {
        wrap_wmf_placeable(bytes, (pt_w, pt_h))
    } else {
        bytes
    };
    Some(BlipData { kind, bytes })
}
