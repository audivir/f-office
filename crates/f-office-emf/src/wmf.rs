//! The decoder of WMF records (MS-WMF): each record becomes one [`Command`] for the player,
//! read once from its fields.
//!
//! A Windows Metafile has the same objects and drawings as an EMF file, in 16-bit records:
//! each record gives its size in 16-bit words and a function number, and many give their
//! points with y before x. A WMF file has no frame of its own. The player's device is the
//! picture's box at 96 pixels per inch, and the viewport fills that box from its corner until
//! a record changes it, so that in the mode that the player starts with, `MM_ANISOTROPIC`, the
//! window (`SetWindowOrg` and `SetWindowExt`, or the bounding box of the placeable header
//! before the file) fills the picture's box. The records of the map mode, the window and the
//! viewport change that mapping as MS-WMF says. An object takes the lowest free place in the
//! object table, which the records select and delete by that place.

use f_office_units::Length;

use crate::character_set::{self, CharacterSet};
use crate::codes;
use crate::command::{
    ArcKind, Bitmap, BoxFill, ClipChange, Combine, Command, Decoded, Draw, Font, GraphicsMode,
    Object, ObjectChange, Restore, Scale, Shape, TextClip, TextLine, TextUnits, bk_mode, brush,
    fill_mode, honour, kept, map_mode, mix_mode, pen, sourceless, text_align, text_background,
    window_extent,
};
use crate::emf::{self, FrameSpan};
use crate::geometry::{Part, Point, Rectangle, Size};
use crate::map::{Header, MapMode, Mapping, units_f64};
use crate::player::{Grid, Player, Strokes};
use crate::read::{Record, color};
use crate::{Drawing, Frame, RecordType, Warned, Warnings, dib};

/// The record types of MS-WMF 2.3 that draw or cut the drawing: the bitmap, drawing and
/// clipping records. An escape other than a comment counts too ([`draws`]). A record of one of
/// these types that the decoder does not read is a skipped record.
const DRAWS: &[u32] = &[
    // Bitmap records.
    codes::META_BITBLT,
    codes::META_DIBBITBLT,
    codes::META_STRETCHBLT,
    codes::META_DIBSTRETCHBLT,
    codes::META_SETDIBTODEV,
    codes::META_STRETCHDIB,
    // Drawing records.
    codes::META_ARC,
    codes::META_CHORD,
    codes::META_ELLIPSE,
    codes::META_EXTFLOODFILL,
    codes::META_EXTTEXTOUT,
    codes::META_FILLREGION,
    codes::META_FLOODFILL,
    codes::META_FRAMEREGION,
    codes::META_INVERTREGION,
    codes::META_LINETO,
    codes::META_PAINTREGION,
    codes::META_PATBLT,
    codes::META_PIE,
    codes::META_POLYLINE,
    codes::META_POLYGON,
    codes::META_POLYPOLYGON,
    codes::META_RECTANGLE,
    codes::META_ROUNDRECT,
    codes::META_SETPIXEL,
    codes::META_TEXTOUT,
    // Clipping records.
    codes::META_EXCLUDECLIPRECT,
    codes::META_INTERSECTCLIPRECT,
    codes::META_OFFSETCLIPRGN,
    codes::META_SELECTCLIPREGION,
];

/// Whether a record of a type that the decoder does not read would draw or cut the drawing.
fn draws(record: &Record<'_>) -> bool {
    match record.kind() {
        codes::META_ESCAPE => record.u16(6) != Some(codes::MFCOMMENT),
        kind => DRAWS.contains(&kind),
    }
}

/// The device pixels per inch of a WMF picture.
const PIXELS_PER_INCH: i64 = 96;

/// One device pixel of a WMF picture.
const PIXEL: Length = Length::from_units(Length::UNITS_PER_INCH / PIXELS_PER_INCH);

/// The millimeters of an inch.
const MM_PER_INCH: f64 = 25.4;

/// The pixels of a screen on which a WMF file's window is drawn: on each side, the whole pixels
/// that the window spans, the pixel of the screen at which the window's origin lies, counted from
/// the screen's pixel 0, and the steps of a pixel on which the screen puts the edges of the
/// file's rectangles, rounded rectangles and ellipses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScreenGrid {
    /// The whole pixels that the window spans, across and down.
    pub(crate) pixels: (u32, u32),
    /// The pixel at which the window's origin lies, across and down.
    pub(crate) start: (i64, i64),
    /// The steps of a pixel.
    pub(crate) steps: u32,
}

impl ScreenGrid {
    /// The grid of a window that spans `pixels` whole pixels across and down from its origin at
    /// the pixel `start`, with `steps` steps a pixel, or `None` when a count of pixels or the
    /// steps are zero.
    #[must_use]
    pub fn new(pixels: (u32, u32), start: (i64, i64), steps: u32) -> Option<Self> {
        (pixels.0 > 0 && pixels.1 > 0 && steps > 0).then_some(Self {
            pixels,
            start,
            steps,
        })
    }
}

/// The share of a picture's box, across and down, that the viewport of a WMF file fills until a
/// record changes it, and where the viewport starts, as a share of the box right of and below
/// the box's top left corner; in the map mode that the player starts with, the window fills the
/// viewport. A share above one draws past the box's right or bottom edge, and a start below
/// zero starts left of or above the box. A share on a screen grid draws on the pixels of that
/// grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowShare {
    /// The share across, as a whole numerator and denominator in lowest terms.
    across: (u64, u64),
    /// The share down, as a whole numerator and denominator in lowest terms.
    down: (u64, u64),
    /// The start right of the box's left edge, as a signed whole numerator and a denominator in
    /// lowest terms.
    start_across: (i64, u64),
    /// The start below the box's top edge, as a signed whole numerator and a denominator in
    /// lowest terms.
    start_down: (i64, u64),
    /// The pixels of the screen on which the window is drawn, if any.
    screen: Option<ScreenGrid>,
}

impl WindowShare {
    /// The whole box, across and down, from its top left corner.
    pub const WHOLE: Self = Self {
        across: (1, 1),
        down: (1, 1),
        start_across: (0, 1),
        start_down: (0, 1),
        screen: None,
    };

    /// The share `across.0 / across.1` across and `down.0 / down.1` down from the box's top left
    /// corner, or `None` when a part of either is zero.
    #[must_use]
    pub fn new(across: (u64, u64), down: (u64, u64)) -> Option<Self> {
        let lowest = |(numerator, denominator): (u64, u64)| {
            let divisor = greatest_common_divisor(numerator, denominator);
            (numerator > 0 && denominator > 0).then(|| (numerator / divisor, denominator / divisor))
        };
        Some(Self {
            across: lowest(across)?,
            down: lowest(down)?,
            ..Self::WHOLE
        })
    }

    /// The same share, started `across.0 / across.1` of the box right of its left edge and
    /// `down.0 / down.1` of the box below its top edge, or `None` when a denominator is zero.
    #[must_use]
    pub fn starting_at(self, across: (i64, u64), down: (i64, u64)) -> Option<Self> {
        let lowest = |(numerator, denominator): (i64, u64)| {
            let divisor = greatest_common_divisor(numerator.unsigned_abs(), denominator);
            let numerator = numerator / i64::try_from(divisor).ok()?;
            (denominator > 0).then_some((numerator, denominator / divisor))
        };
        Some(Self {
            start_across: lowest(across)?,
            start_down: lowest(down)?,
            ..self
        })
    }

    /// The same share, drawn on the pixels of `grid`: the file's rectangles, rounded rectangles
    /// and ellipses put their edges on the grid's steps, and their right and bottom edges, on
    /// the screen, one pixel in.
    #[must_use]
    pub const fn on_screen(self, grid: ScreenGrid) -> Self {
        Self {
            screen: Some(grid),
            ..self
        }
    }

    /// The start across, as a share of the box.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "a share's parts are far below the 2^53 that an f64 holds exactly"
    )]
    pub fn start_across(self) -> f64 {
        self.start_across.0 as f64 / self.start_across.1 as f64
    }

    /// The start down, as a share of the box.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "a share's parts are far below the 2^53 that an f64 holds exactly"
    )]
    pub fn start_down(self) -> f64 {
        self.start_down.0 as f64 / self.start_down.1 as f64
    }

    /// The share across.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "a share's parts are far below the 2^53 that an f64 holds exactly"
    )]
    pub fn across(self) -> f64 {
        self.across.0 as f64 / self.across.1 as f64
    }

    /// The share down.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "a share's parts are far below the 2^53 that an f64 holds exactly"
    )]
    pub fn down(self) -> f64 {
        self.down.0 as f64 / self.down.1 as f64
    }
}

/// The greatest common divisor of `first` and `second`, Euclid's.
const fn greatest_common_divisor(mut first: u64, mut second: u64) -> u64 {
    while second != 0 {
        (first, second) = (second, first % second);
    }
    if first == 0 { 1 } else { first }
}

/// The size of a WMF file's placeable header: its bounding box in logical units, across and
/// down, the box's left and top edges, and its logical units an inch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlaceableSize {
    /// The bounding box's width, in logical units.
    pub across: u32,
    /// The bounding box's height, in logical units.
    pub down: u32,
    /// The bounding box's left edge, as the header gives it, in logical units.
    pub left: i16,
    /// The bounding box's top edge, as the header gives it, in logical units.
    pub top: i16,
    /// The logical units an inch.
    pub units_per_inch: u16,
}

/// The size of a WMF file with a placeable header. A file without a placeable header, or whose
/// bounding box or units an inch is zero, gives `None`.
#[must_use]
pub fn placeable_size(file: &[u8]) -> Option<PlaceableSize> {
    let whole = Record {
        record_type: RecordType::Wmf(0),
        bytes: file,
    };
    if whole.u32(0)? != codes::META_PLACEABLE_KEY {
        return None;
    }
    let side = |from: usize, to: usize| {
        let units = (i32::from(whole.i16(to)?) - i32::from(whole.i16(from)?)).unsigned_abs();
        (units > 0).then_some(units)
    };
    let units_per_inch = whole.u16(14)?;
    (units_per_inch > 0).then_some(PlaceableSize {
        across: side(6, 10)?,
        down: side(8, 12)?,
        left: whole.i16(6)?,
        top: whole.i16(8)?,
        units_per_inch,
    })
}

/// Plays a WMF file, with or without a placeable header, into `frame` and returns what it
/// draws, in order, with the warnings of what it left out. A file without a WMF header gives
/// `None`. Which records are left out depends on the file only, not on the frame.
#[must_use]
pub fn play_wmf(file: &[u8], frame: Frame) -> Option<Warned<Vec<Drawing>>> {
    play_wmf_with_span(file, frame, FrameSpan::Frame, WindowShare::WHOLE)
}

/// Plays a WMF file into `frame`, playing an embedded EMF stream carried in
/// `META_ESCAPE_ENHANCED_METAFILE` (`WMFC`, MS-WMF 2.3.6.2) with `emf_span` when one is present,
/// or the WMF records otherwise, with the viewport over `window` of the frame.
#[must_use]
pub fn play_wmf_with_span(
    file: &[u8],
    frame: Frame,
    emf_span: FrameSpan,
    window: WindowShare,
) -> Option<Warned<Vec<Drawing>>> {
    let (whole, placeable, wmf_stream, body) = validate_wmf_header(file)?;
    if let Some(embedded) = extract_wmfc_emf(wmf_stream, body)
        && let Some(played) = emf::play_with_span(&embedded, frame, emf_span)
    {
        return Some(played);
    }
    play_wmf_body(&whole, placeable, body, frame, emf_span, window)
}

/// Plays a WMF file's outer records directly into `frame`, ignoring any embedded `WMFC` EMF
/// stream, with `span` and the viewport over `window` of the frame.
#[must_use]
pub fn play_wmf_without_embedded(
    file: &[u8],
    frame: Frame,
    span: FrameSpan,
    window: WindowShare,
) -> Option<Warned<Vec<Drawing>>> {
    let (whole, placeable, _wmf_stream, body) = validate_wmf_header(file)?;
    play_wmf_body(&whole, placeable, body, frame, span, window)
}

/// Validates the optional Aldus placeable header and `META_HEADER`, returning
/// `(whole_record, is_placeable, wmf_stream_from_meta_header, record_body)`.
fn validate_wmf_header(file: &[u8]) -> Option<(Record<'_>, bool, &[u8], &[u8])> {
    let whole = Record {
        record_type: RecordType::Wmf(0),
        bytes: file,
    };
    let placeable = whole.u32(0)? == codes::META_PLACEABLE_KEY;
    let start = if placeable { 22 } else { 0 };
    // META_HEADER: a file in memory (1) or on disk (2), with a header of 9 words.
    if !matches!(whole.u16(start)?, 1 | 2) || whole.u16(start + 2)? != 9 {
        return None;
    }
    let wmf_stream = file.get(start..)?;
    let body = file.get(start + 18..)?;
    Some((whole, placeable, wmf_stream, body))
}

/// Plays the native WMF records in `body` into `frame` after `META_HEADER` validation, with the
/// viewport over `window` of the frame.
fn play_wmf_body(
    whole: &Record<'_>,
    placeable: bool,
    body: &[u8],
    frame: Frame,
    span: FrameSpan,
    window: WindowShare,
) -> Option<Warned<Vec<Drawing>>> {
    let pixel = units_f64(PIXEL);
    let (width, height) = (
        units_f64(frame.width) / pixel,
        units_f64(frame.height) / pixel,
    );
    // The map modes of fixed sizes count in millimeters of the device.
    let per_mm = units_f64(Length::from_units(Length::UNITS_PER_INCH)) / MM_PER_INCH / pixel;
    // With `MM_ANISOTROPIC`, the window fills the viewport, which is the share `window` of the
    // picture's box from the start that `window` gives.
    let picture = Size { width, height };
    let mut mapping = Mapping {
        mode: MapMode::Anisotropic,
        viewport_origin: Point::new(width * window.start_across(), height * window.start_down()),
        viewport_extent: Size {
            width: width * window.across(),
            height: height * window.down(),
        },
        window_extent: picture,
        ..Mapping::default()
    };
    let mut natural_size = None;
    if placeable {
        let p = placeable_header(whole)?;
        mapping.window_origin = p.origin;
        mapping.window_extent = p.extent;
        natural_size = p.natural_size;
    }
    let header = Header {
        frame: Rectangle {
            left: 0.0,
            top: 0.0,
            right: width,
            bottom: height,
        },
        pixels_per_mm: (per_mm, per_mm),
        natural_size,
    };
    let grid = window
        .screen
        .map(|screen| Grid::new(screen, mapping.viewport_origin, mapping.viewport_extent));
    let strokes = match span {
        FrameSpan::WholePixels => Strokes::Direct { pixel_lines: false },
        FrameSpan::Frame | FrameSpan::InclusivePlain => Strokes::Plain,
    };
    let mut player = Player::with_strokes(header, frame, mapping, strokes);
    if let Some(grid) = grid {
        player.draw_on(grid);
    }
    let mut ended = false;
    for record in records(body) {
        ended = record.kind() == codes::META_EOF;
        let decoded = decode(&record, player.warnings());
        player.play(record.record_type, decoded);
    }
    Some(player.finish(ended))
}

/// Extracts an embedded EMF carried across `META_ESCAPE_ENHANCED_METAFILE` (`WMFC`,
/// MS-WMF 2.3.6.2) comment chunks in a WMF record stream when the MS-WMF 16-bit word checksum
/// over `wmf_stream` (starting at `META_HEADER`, excluding any placeable header) sums to 0.
fn extract_wmfc_emf(wmf_stream: &[u8], body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut expected_total: Option<usize> = None;
    let mut expected_chunks: Option<u32> = None;
    let mut seen_chunks = 0_u32;
    for record in records(body) {
        let Some((chunk, total, count)) = wmfc_chunk(&record) else {
            if seen_chunks > 0 {
                break;
            }
            continue;
        };
        if seen_chunks == 0 {
            if total == 0 || total > body.len() || count == 0 {
                return None;
            }
            // MS-WMF 2.3.6.2: the sum of all 16-bit words of the WMF (excluding the placeable
            // header) must be 0 mod 65536 for the embedded EMF to be valid.
            let word_sum = wmf_stream
                .as_chunks::<2>()
                .0
                .iter()
                .fold(0_u16, |acc, pair| {
                    acc.wrapping_add(u16::from_le_bytes(*pair))
                });
            if word_sum != 0 {
                return None;
            }
            expected_total = Some(total);
            expected_chunks = Some(count);
            out.reserve(total);
        } else if expected_total != Some(total) || expected_chunks != Some(count) {
            return None;
        }
        out.extend_from_slice(chunk);
        seen_chunks += 1;
        if Some(seen_chunks) == expected_chunks {
            break;
        }
    }
    (seen_chunks > 0 && Some(seen_chunks) == expected_chunks && Some(out.len()) == expected_total)
        .then_some(out)
}

/// Parses one `META_ESCAPE_ENHANCED_METAFILE` (`WMFC`, MS-WMF 2.3.6.2) record chunk, returning
/// `(payload_bytes, total_emf_size, total_chunk_count)`.
fn wmfc_chunk<'a>(record: &Record<'a>) -> Option<(&'a [u8], usize, u32)> {
    if record.kind() != codes::META_ESCAPE || record.u16(6) != Some(codes::MFCOMMENT) {
        return None;
    }
    if record.bytes.get(10..14) != Some(b"WMFC") {
        return None;
    }
    if record.u32(14) != Some(1) || record.u32(18) != Some(0x0001_0000) || record.u32(24) != Some(0)
    {
        return None;
    }
    let count = record.u32(28)?;
    let chunk_size = usize::try_from(record.u32(32)?).ok()?;
    let total = usize::try_from(record.u32(40)?).ok()?;
    let chunk = record.bytes.get(44..44_usize.checked_add(chunk_size)?)?;
    Some((chunk, total, count))
}

/// Fields read from a WMF Aldus placeable header.
struct PlaceableHeader {
    origin: Point,
    extent: Size,
    natural_size: Option<(f64, f64)>,
}

/// The origin, logical extent, and natural physical size (in half-EMUs) of a placeable header.
fn placeable_header(header: &Record<'_>) -> Option<PlaceableHeader> {
    let side = |at| header.i16(at).map(f64::from);
    let (left, top, right, bottom) = (side(6)?, side(8)?, side(10)?, side(12)?);
    let extent = Size::new(right - left, bottom - top);
    let inch = f64::from(header.u16(14)?);
    let units_per_inch = units_f64(Length::from_units(Length::UNITS_PER_INCH));
    let natural_size = (inch > 0.0 && extent.width.abs() > 0.0 && extent.height.abs() > 0.0)
        .then_some((
            extent.width.abs() / inch * units_per_inch,
            extent.height.abs() / inch * units_per_inch,
        ));
    Some(PlaceableHeader {
        origin: Point::new(left, top),
        extent,
        natural_size,
    })
}

/// Whether the WMF file `file`, with or without a placeable header, creates a palette
/// (`META_CREATEPALETTE`) before its end.
#[must_use]
pub fn creates_palette(file: &[u8]) -> bool {
    let start = if file.get(..4) == Some(&codes::META_PLACEABLE_KEY.to_le_bytes()[..]) {
        22
    } else {
        0
    };
    file.get(start + 18..)
        .is_some_and(|body| records(body).any(|record| record.kind() == codes::META_CREATEPALETTE))
}

/// Whether `file`'s only drawing record is a single non-NOP bitmap (`META_STRETCHDIB`,
/// `META_DIBSTRETCHBLT`, or `META_DIBBITBLT`) covering its window within one logical unit on every
/// edge, without decoding any DIB bytes or allocating a frame. Returns `false` for non-WMF inputs,
/// files with an active embedded `WMFC` EMF stream (unless `skip_embedded` is `true`), clips,
/// additional drawing records, or unsupported mapping/state-stack changes.
#[must_use]
pub fn single_bitmap_covers_window(file: &[u8], skip_embedded: bool) -> bool {
    let Some((whole, placeable, wmf_stream, body)) = validate_wmf_header(file) else {
        return false;
    };
    if !skip_embedded && extract_wmfc_emf(wmf_stream, body).is_some() {
        return false;
    }
    let (mut win_org, mut win_ext) = if placeable {
        let (Some(left), Some(top), Some(right), Some(bottom)) = (
            whole.i16(6).map(i32::from),
            whole.i16(8).map(i32::from),
            whole.i16(10).map(i32::from),
            whole.i16(12).map(i32::from),
        ) else {
            return false;
        };
        (Some((left, top)), Some((right - left, bottom - top)))
    } else {
        (None, None)
    };
    let mut seen_bitmap: Option<BitmapSnapshot> = None;
    for record in records(body) {
        let kind = record.kind();
        if kind == codes::META_EOF {
            break;
        }
        match kind {
            codes::META_SETWINDOWORG => {
                let (Some(y), Some(x)) =
                    (record.i16(6).map(i32::from), record.i16(8).map(i32::from))
                else {
                    return false;
                };
                win_org = Some((x, y));
            }
            codes::META_SETWINDOWEXT => {
                let (Some(h), Some(w)) =
                    (record.i16(6).map(i32::from), record.i16(8).map(i32::from))
                else {
                    return false;
                };
                win_ext = Some((w, h));
            }
            codes::META_SETMAPMODE => {
                if record.u16(6).map(u32::from) != Some(codes::MM_ANISOTROPIC) {
                    return false;
                }
            }
            codes::META_OFFSETWINDOWORG
            | codes::META_SCALEWINDOWEXT
            | codes::META_SETVIEWPORTORG
            | codes::META_SETVIEWPORTEXT
            | codes::META_OFFSETVIEWPORTORG
            | codes::META_SCALEVIEWPORTEXT
            | codes::META_SAVEDC
            | codes::META_RESTOREDC => return false,
            codes::META_STRETCHDIB | codes::META_DIBSTRETCHBLT | codes::META_DIBBITBLT => {
                match scan_single_bitmap_rect(&record) {
                    BitmapScan::NoOp => {}
                    BitmapScan::Rect(rect) => {
                        let (Some(org), Some(ext)) = (win_org, win_ext) else {
                            return false;
                        };
                        if seen_bitmap.is_some() {
                            return false;
                        }
                        seen_bitmap = Some(BitmapSnapshot { org, ext, rect });
                    }
                    BitmapScan::Unsupported => return false,
                }
            }
            _ if draws(&record) => return false,
            _ => {}
        }
    }
    let Some(BitmapSnapshot {
        org: (wx, wy),
        ext: (ww, wh),
        rect: (bx, by, bw, bh),
    }) = seen_bitmap
    else {
        return false;
    };
    ww > 0
        && wh > 0
        && (bx - wx).abs() <= 1
        && (by - wy).abs() <= 1
        && ((bx + bw) - (wx + ww)).abs() <= 1
        && ((by + bh) - (wy + wh)).abs() <= 1
}

struct BitmapSnapshot {
    org: (i32, i32),
    ext: (i32, i32),
    rect: (i32, i32, i32, i32),
}

enum BitmapScan {
    NoOp,
    Rect((i32, i32, i32, i32)),
    Unsupported,
}

/// Parses a bitmap record's destination rectangle `(x, y, width, height)` without decoding DIB
/// bytes.
fn scan_single_bitmap_rect(record: &Record<'_>) -> BitmapScan {
    let Some(op) = record.u32(6) else {
        return BitmapScan::Unsupported;
    };
    if op == codes::ROP_NOP {
        return BitmapScan::NoOp;
    }
    if Draw::of(op).is_none() {
        return BitmapScan::Unsupported;
    }
    let [x, y, w, h] = match record.kind() {
        codes::META_STRETCHDIB => [26, 24, 22, 20],
        codes::META_DIBSTRETCHBLT => [24, 22, 20, 18],
        codes::META_DIBBITBLT => [20, 18, 16, 14],
        _ => return BitmapScan::Unsupported,
    };
    let (Some(bx), Some(by), Some(bw), Some(bh)) = (
        record.i16(x).map(i32::from),
        record.i16(y).map(i32::from),
        record.i16(w).map(i32::from),
        record.i16(h).map(i32::from),
    ) else {
        return BitmapScan::Unsupported;
    };
    if bw > 0 && bh > 0 {
        BitmapScan::Rect((bx, by, bw, bh))
    } else {
        BitmapScan::Unsupported
    }
}

/// The records of a WMF file after its header, up to and with `META_EOF`.
fn records(file: &[u8]) -> impl Iterator<Item = Record<'_>> {
    let mut offset = 0usize;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        // The rest of the file read as one record, for the size and the function of the next.
        let head = Record {
            record_type: RecordType::Wmf(0),
            bytes: file.get(offset..)?,
        };
        let words = usize::try_from(head.u32(0)?).ok()?;
        let function = head.u16(4)?;
        if words < 3 {
            return None;
        }
        let bytes = file.get(offset..offset.checked_add(words.checked_mul(2)?)?)?;
        offset += words * 2;
        done = u32::from(function) == codes::META_EOF;
        Some(Record {
            record_type: RecordType::Wmf(function),
            bytes,
        })
    })
}

/// A box that a record gives as bottom, right, top and left.
fn box_at(record: &Record<'_>, offset: usize) -> Option<Rectangle> {
    let side = |at| record.i16(offset + at).map(f64::from);
    Some(Rectangle {
        left: side(6)?,
        top: side(4)?,
        right: side(2)?,
        bottom: side(0)?,
    })
}

/// What a WMF record asks of the player, with the warnings of its fields; `None` when it
/// does not read.
pub(crate) fn decode<'a>(record: &Record<'a>, warnings: &mut Warnings) -> Option<Decoded<'a>> {
    let word = |at| record.u16(at).map(u32::from);
    let command = match record.kind() {
        // The mapping (MS-WMF 2.3.5), each point as y and then x.
        codes::META_SETMAPMODE => word(6).map(|mode| map_mode(warnings, record.record_type, mode)),
        codes::META_SETWINDOWORG => yx(record, 6).map(Command::WindowOrigin),
        codes::META_SETWINDOWEXT => {
            extent(record, 6).map(|extent| window_extent(warnings, record.record_type, extent))
        }
        codes::META_SETVIEWPORTORG => yx(record, 6).map(Command::ViewportOrigin),
        codes::META_SETVIEWPORTEXT => extent(record, 6).map(Command::ViewportExtent),
        codes::META_OFFSETWINDOWORG => yx(record, 6).map(Command::MoveWindowOrigin),
        codes::META_OFFSETVIEWPORTORG => yx(record, 6).map(Command::MoveViewportOrigin),
        codes::META_SCALEWINDOWEXT => scale(record).map(Command::ScaleWindowExtent),
        codes::META_SCALEVIEWPORTEXT => scale(record).map(Command::ScaleViewportExtent),
        // The colors, the modes, the position and the saved states.
        codes::META_SETPOLYFILLMODE => {
            word(6).map(|mode| fill_mode(warnings, record.record_type, mode))
        }
        codes::META_SETROP2 => word(6).map(|mode| mix_mode(warnings, record.record_type, mode)),
        codes::META_SETTEXTALIGN => {
            word(6).map(|flags| text_align(warnings, record.record_type, flags))
        }
        codes::META_SETTEXTCOLOR => record.u32(6).map(|value| Command::TextColor(color(value))),
        codes::META_SETBKCOLOR => record
            .u32(6)
            .map(|value| Command::BackgroundColor(color(value))),
        codes::META_MOVETO => yx(record, 6).map(Command::MoveTo),
        codes::META_SAVEDC => Some(Command::Save),
        codes::META_RESTOREDC => record.i16(6).and_then(Restore::wmf).map(Command::Restore),
        codes::META_SETBKMODE => word(6).map(|mode| bk_mode(warnings, record.record_type, mode)),
        // Modes that the player does not keep: it adds no space after each character, draws left
        // to right and adds no space to the break characters, whose count comes before their
        // extra space.
        codes::META_SETTEXTCHAREXTRA => return record.i16(6).map(|extra| kept(extra == 0)),
        codes::META_SETLAYOUT => {
            return word(6).map(|layout| kept(layout & codes::LAYOUT_RTL == 0));
        }
        codes::META_SETTEXTJUSTIFICATION => return record.i16(8).map(|extra| kept(extra == 0)),
        // The objects, each at the lowest free place of the object table.
        codes::META_CREATEPENINDIRECT => create_pen(record, warnings),
        codes::META_CREATEBRUSHINDIRECT => create_brush(record, warnings),
        codes::META_CREATEFONTINDIRECT => create_font(record, warnings),
        codes::META_CREATEPALETTE | codes::META_CREATEREGION => Some(lowest_free(Object::Other)),
        codes::META_CREATEPATTERNBRUSH | codes::META_DIBCREATEPATTERNBRUSH => {
            Some(Command::Object(ObjectChange::PatternInFreePlace))
        }
        codes::META_SELECTOBJECT => word(6).map(ObjectChange::Select).map(Command::Object),
        codes::META_DELETEOBJECT => record
            .u16(6)
            .map(ObjectChange::DeleteAndFree)
            .map(Command::Object),
        // Lines, polygons, rectangles, ellipses, arcs, and clips.
        codes::META_LINETO => yx(record, 6).map(|to| Command::Shape(Shape::LineTo(vec![to]))),
        codes::META_POLYGON => points(record).map(|points| figure(points, true)),
        codes::META_POLYLINE => points(record).map(|points| figure(points, false)),
        codes::META_POLYPOLYGON => polygons(record),
        codes::META_RECTANGLE | codes::META_ROUNDRECT => rectangle(record),
        codes::META_ELLIPSE => box_at(record, 6).map(Shape::Ellipse).map(Command::Shape),
        codes::META_ARC => arc(record, ArcKind::Open),
        codes::META_CHORD => arc(record, ArcKind::Chord),
        codes::META_PIE => arc(record, ArcKind::Pie),
        codes::META_INTERSECTCLIPRECT => {
            box_at(record, 6).map(|rectangle| Command::Clip(ClipChange::Intersect(rectangle)))
        }
        // MS-WMF 2.3.4.9: handle 0 removes the clipping region unconditionally (even when object
        // table slot 0 holds a pen, brush, or region); non-zero region handles stay skipped.
        codes::META_SELECTCLIPREGION => match record.u16(6)? {
            0 => Some(Command::Clip(ClipChange::Region {
                combine: Some(Combine::Replace),
                region: None,
            })),
            _ => return Some(Decoded::Skipped),
        },
        codes::META_SETPIXEL => Some(Command::FillBox {
            corners: Rectangle::at(yx(record, 10)?, Size::new(1.0, 1.0)),
            fill: BoxFill::Color(color(record.u32(6)?)),
        }),
        // Bitmaps and text.
        codes::META_STRETCHDIB => {
            word(10).and_then(|usage| bitmap(record, 28, [26, 24, 22, 20], [18, 16, 14, 12], usage))
        }
        codes::META_DIBSTRETCHBLT => {
            let rgb = codes::DIB_RGB_COLORS;
            bitmap(record, 26, [24, 22, 20, 18], [16, 14, 12, 10], rgb)
        }
        // The source has the destination's width and height.
        codes::META_DIBBITBLT => {
            let rgb = codes::DIB_RGB_COLORS;
            bitmap(record, 22, [20, 18, 16, 14], [12, 10, 16, 14], rgb)
        }
        codes::META_PATBLT => pattern_blit(record),
        codes::META_TEXTOUT => text_out(record),
        codes::META_EXTTEXTOUT => ext_text_out(record),
        _ if draws(record) => return Some(Decoded::Skipped),
        _ => return Some(Decoded::Ignored),
    };
    command.map(Decoded::Command)
}

/// A point that a record gives with y first, as `META_MOVETO` does.
fn yx(record: &Record<'_>, offset: usize) -> Option<Point> {
    let (y, x) = (record.i16(offset)?, record.i16(offset + 2)?);
    Some(Point::new(f64::from(x), f64::from(y)))
}

/// An extent that a record gives with its height first, as `META_SETWINDOWEXT` does.
fn extent(record: &Record<'_>, offset: usize) -> Option<Size> {
    yx(record, offset).map(|Point { x, y }| Size::new(x, y))
}

/// The scale of `META_SCALEWINDOWEXT` and `META_SCALEVIEWPORTEXT`: the height by the first
/// fraction and the width by the second, each given as its denominator and then its numerator.
/// A denominator of 0 gives `None`.
fn scale(record: &Record<'_>) -> Option<Scale> {
    let fraction = |at| {
        let denominator = record.i16(at)?;
        let numerator = record.i16(at + 2)?;
        (denominator != 0).then(|| f64::from(numerator) / f64::from(denominator))
    };
    Some(Scale {
        width: fraction(10)?,
        height: fraction(6)?,
    })
}

/// `META_CREATEPENINDIRECT`: style, width and color.
fn create_pen(record: &Record<'_>, warnings: &mut Warnings) -> Option<Command<'static>> {
    let (style, width) = (u32::from(record.u16(6)?), f64::from(record.i16(8)?));
    let object = Object::Pen(pen(
        warnings,
        record.record_type,
        style,
        width,
        record.u32(12),
    ));
    Some(lowest_free(object))
}

/// `META_CREATEBRUSHINDIRECT`: style and color.
fn create_brush(record: &Record<'_>, warnings: &mut Warnings) -> Option<Command<'static>> {
    let style = u32::from(record.u16(6)?);
    let object = Object::Brush(brush(warnings, record.record_type, style, record.u32(8)));
    Some(lowest_free(object))
}

/// `META_CREATEFONTINDIRECT`. The width and a character set that MS-WMF does not name warn.
fn create_font(record: &Record<'_>, warnings: &mut Warnings) -> Option<Command<'static>> {
    let honoured = record.i16(8)? == 0 && CharacterSet::names(record.u8(19)?);
    honour(warnings, record.record_type, honoured);
    let font = font(record)?;
    Some(lowest_free(Object::Font(font)))
}

/// The creation of `object` at the lowest free place of the object table.
fn lowest_free(object: Object) -> Command<'static> {
    Command::Object(ObjectChange::CreateInFreePlace(object))
}

/// The points of `META_POLYGON` and `META_POLYLINE`: their count, then each as x and y.
fn points(record: &Record<'_>) -> Option<Vec<Point>> {
    record.points_at(8, usize::from(record.u16(6)?), true)
}

/// One figure through `points`, closed for a polygon.
fn figure(points: Vec<Point>, closed: bool) -> Command<'static> {
    Command::Shape(Shape::Figures {
        figures: vec![points],
        closed,
    })
}

/// `META_POLYPOLYGON`: the number of polygons, the points of each, and the points; the
/// polygons before one that does not read, with the record cut there.
fn polygons(record: &Record<'_>) -> Option<Command<'static>> {
    let polygons = usize::from(record.u16(6)?);
    let counts: Vec<usize> = (0..polygons)
        .map(|index| record.u16(8 + 2 * index).map(usize::from))
        .collect::<Option<_>>()?;
    let mut offset = 8 + 2 * polygons;
    let mut read = Vec::new();
    let mut cut = false;
    for count in counts {
        let Some(points) = record.points_at(offset, count, true) else {
            cut = true;
            break;
        };
        offset += 4 * count;
        read.push(points);
    }
    let polygons = read;
    Some(Command::Shape(Shape::Polygons { polygons, cut }))
}

/// `META_RECTANGLE`: the box; `META_ROUNDRECT`: the height and the width of the corners, then
/// the box.
fn rectangle(record: &Record<'_>) -> Option<Command<'static>> {
    let round = record.kind() == codes::META_ROUNDRECT;
    let corners = box_at(record, if round { 10 } else { 6 })?;
    let ellipse = if round {
        Size::new(f64::from(record.i16(8)?), f64::from(record.i16(6)?))
    } else {
        Size::new(0.0, 0.0)
    };
    Some(Command::Shape(Shape::RoundRect { corners, ellipse }))
}

/// `META_ARC`, `META_CHORD`, and `META_PIE`: end point (y, x), start point (y, x), then box.
fn arc(record: &Record<'_>, kind: ArcKind) -> Option<Command<'static>> {
    Some(Command::Shape(Shape::Arc {
        end: yx(record, 6)?,
        start: yx(record, 10)?,
        corners: box_at(record, 14)?,
        kind,
    }))
}

/// A bitmap record: the offset of its DIB, the offsets of the destination's x, y, width and
/// height and of the source's, and the color usage of its color table; `None` for another
/// raster operation than a copy and those that combine the source with what lies under it.
fn bitmap<'a>(
    record: &Record<'a>,
    at: usize,
    [x, y, width, height]: [usize; 4],
    [sx, sy, sw, sh]: [usize; 4],
    usage: u32,
) -> Option<Command<'a>> {
    let op = record.u32(6)?;
    if op == codes::ROP_NOP {
        return Some(Command::NoOp);
    }
    let draw = Draw::of(op)?;
    let field = |offset| record.i16(offset).map(i32::from);
    let length = |offset| field(offset).map(f64::from);
    let corner = Point::new(length(x)?, length(y)?);
    let size = Size::new(length(width)?, length(height)?);
    let shown = Part {
        x: field(sx)?,
        y: field(sy)?,
        width: field(sw)?,
        height: field(sh)?,
    };
    let (info, bits) = dib::split(record.bytes.get(at..)?)?;
    Some(Command::Bitmap {
        corners: Rectangle::at(corner, size),
        bitmap: Bitmap { info, bits, usage },
        source: Some(shown),
        draw,
    })
}

/// `META_PATBLT`: the raster operation, then the height, the width, y and x of the box, which
/// the operation fills with the brush or combines without a source.
fn pattern_blit(record: &Record<'_>) -> Option<Command<'static>> {
    let corners = Rectangle::at(yx(record, 14)?, extent(record, 10)?);
    sourceless(record.u32(6)?, corners)
}

/// `META_TEXTOUT`: the count, the text, and then the point.
fn text_out<'a>(record: &Record<'a>) -> Option<Command<'a>> {
    let count = usize::from(record.u16(6)?);
    let bytes = record.bytes.get(8..8 + count)?;
    let reference = yx(record, 8 + count + count % 2)?;
    Some(Command::Text(TextLine {
        text: TextUnits::Narrow(bytes),
        reference,
        advances: None,
        clip: TextClip::Whole,
        background: None,
        mode: GraphicsMode::Compatible,
    }))
}

/// `META_EXTTEXTOUT`: the point, the count, the options, a rectangle when the options ask for
/// one, the text, and the advances when the record has room for them. The player draws the
/// text without the clip of its rectangle, and with `ETO_OPAQUE` the background color fills the
/// rectangle first.
fn ext_text_out<'a>(record: &Record<'a>) -> Option<Command<'a>> {
    let reference = yx(record, 6)?;
    let count = usize::from(record.u16(10)?);
    // These two options come with a rectangle.
    let options = u32::from(record.u16(12)?);
    let boxed = codes::ETO_OPAQUE | codes::ETO_CLIPPED;
    let start = if options & boxed == 0 { 14 } else { 22 };
    // The rectangle is a `Rect`: left, top, right and bottom.
    let side = |at| record.i16(at).map(f64::from);
    let rect = match (side(14), side(16), side(18), side(20)) {
        (Some(left), Some(top), Some(right), Some(bottom)) if start == 22 => Some(Rectangle {
            left,
            top,
            right,
            bottom,
        }),
        _ => None,
    };
    let background = rect.and_then(|rectangle| text_background(options, rectangle));
    let bytes = record.bytes.get(start..start + count)?;
    let after = start + count + count % 2;
    let advances: Option<Vec<f64>> = (0..count)
        .map(|index| record.i16(after + 2 * index).map(f64::from))
        .collect();
    let clip = match rect.filter(|_| options & codes::ETO_CLIPPED != 0) {
        Some(rectangle) => TextClip::Inside(rectangle),
        None => TextClip::Whole,
    };
    Some(Command::Text(TextLine {
        text: TextUnits::Narrow(bytes),
        reference,
        advances,
        clip,
        background,
        mode: GraphicsMode::Compatible,
    }))
}

/// `META_CREATEFONTINDIRECT`: a `LOGFONT` with an 8-bit face name, which MS-WMF 2.2.1.2 gives
/// as Latin-1.
fn font(record: &Record<'_>) -> Option<Font> {
    let face: Vec<u8> = record
        .bytes
        .get(24..)?
        .iter()
        .take(32)
        .take_while(|byte| **byte != 0)
        .copied()
        .collect();
    Some(Font {
        face: character_set::latin1(&face),
        height: i32::from(record.i16(6)?),
        escapement: i32::from(record.i16(10)?),
        weight: i32::from(record.i16(14)?),
        italic: record.u8(16)? != 0,
        underline: record.u8(17)? != 0,
        strikeout: record.u8(18)? != 0,
        charset: CharacterSet::of(record.u8(19)?),
        charset_value: record.u8(19)?,
        pitch_and_family: record.u8(23)?,
    })
}

#[cfg(test)]
mod tests;
