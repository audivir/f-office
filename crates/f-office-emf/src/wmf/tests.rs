//! Tests of the WMF player's mapping: the map modes, the window and the viewport, their moves and
//! scales, and their save and restore. The frame of the tests is 100 by 200 pt at (10, 20), a
//! device of 133⅓ by 266⅔ pixels of 0.75 pt, and the placeable header's bounding box, the
//! window, is 0 to 100 on both axes.

use crate::codes;
use f_office_paint::{Item, PathCommand, Point, Rgb};
use f_office_units::Length;

use crate::Drawing;
use crate::Warning;
use crate::tests::{frame, wmf, wmf_record, wmf_type};

/// A point in points.
fn at(x: i64, y: i64) -> Point {
    let pt = |points| Length::from_points(points).unwrap();
    Point { x: pt(x), y: pt(y) }
}

/// The first corner and the corner across from it of each rectangle's fill (the default brush
/// is white), in order.
fn fills(file: &[u8]) -> Vec<(Point, Point)> {
    let white = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };
    fills_in(file, white)
}

/// The first corner and the corner across from it of each fill in `color`, in order.
fn fills_in(file: &[u8], color: Rgb) -> Vec<(Point, Point)> {
    crate::play_wmf(file, frame())
        .unwrap()
        .value
        .iter()
        .filter_map(|drawing| match drawing {
            Drawing::Item(Item::Path(path)) if path.color == color => {
                match (path.commands.first(), path.commands.get(2)) {
                    (Some(PathCommand::MoveTo(first)), Some(PathCommand::LineTo(across))) => {
                        Some((*first, *across))
                    }
                    _ => None,
                }
            }
            _ => None,
        })
        .collect()
}

/// `META_RECTANGLE` from (left, top) to (right, bottom), which the record gives as bottom,
/// right, top and left.
fn rectangle(left: i16, top: i16, right: i16, bottom: i16) -> Vec<u8> {
    wmf_record(0x041B, &[bottom, right, top, left])
}

/// A scale of the viewport draws the window smaller from the viewport's origin, and the restore
/// of the save before it brings the whole box back; a scale of the window draws it smaller too.
#[test]
fn scales_the_viewport_and_the_window_until_the_restore() {
    let file = wmf(&[
        wmf_record(0x001E, &[]),
        // The viewport by 1/2 down and by 1/4 across: y's denominator and numerator, then x's.
        wmf_record(0x0412, &[2, 1, 4, 1]),
        rectangle(0, 0, 100, 100),
        wmf_record(0x0127, &[-1]),
        rectangle(0, 0, 100, 100),
        // The window by 2 across, so that it draws half as wide.
        wmf_record(0x0410, &[1, 1, 1, 2]),
        rectangle(0, 0, 100, 100),
    ]);
    assert_eq!(
        fills(&file),
        [
            (at(10, 20), at(35, 120)),
            (at(10, 20), at(110, 220)),
            (at(10, 20), at(60, 220)),
        ]
    );
}

/// In `MM_TEXT` a logical unit is a device pixel of 0.75 pt, down the page, from the window's
/// origin, whatever the window's extent.
#[test]
fn draws_the_text_mode_in_device_pixels() {
    let file = wmf(&[
        wmf_record(0x0103, &[1]),
        // A window origin 4 to the left, as y and then x.
        wmf_record(0x020B, &[0, -4]),
        rectangle(0, 0, 4, 8),
    ]);
    assert_eq!(fills(&file), [(at(13, 20), at(16, 26))]);
}

/// The polygons of one `META_POLYPOLYGON` are one fill and one stroke, so that an inner square
/// leaves a hole in the outer one under the fill rule.
#[test]
fn fills_the_polygons_of_a_polypolygon_in_one_fill() {
    // Two polygons of 4 points: a square from 0 to 80, and one from 20 to 60 the other way.
    let file = wmf(&[wmf_record(
        0x0538,
        &[
            2, 4, 4, 0, 0, 80, 0, 80, 80, 0, 80, 20, 20, 20, 60, 60, 60, 60, 20,
        ],
    )]);
    let played = crate::play_wmf(&file, frame()).unwrap().value;
    // The fill and the stroke, the fill of two figures.
    let [
        Drawing::Item(Item::Path(one_fill)),
        Drawing::Item(Item::Path(_)),
    ] = played.as_slice()
    else {
        panic!("{played:?}");
    };
    let figures = one_fill
        .commands
        .iter()
        .filter(|command| matches!(command, PathCommand::MoveTo(_)))
        .count();
    assert_eq!(figures, 2);
}

/// In `MM_LOMETRIC` a logical unit is a tenth of a millimeter of the device of 96 pixels per
/// inch, up the page, so 254 units are 72 pt; the viewport's origin moves it in device pixels.
#[test]
fn draws_a_metric_mode_in_millimeters_of_the_device_up_the_page() {
    let file = wmf(&[
        wmf_record(0x0103, &[2]),
        // A viewport origin of 4 pixels across and 8 down, as y and then x.
        wmf_record(0x020D, &[8, 4]),
        rectangle(0, 0, 254, -254),
    ]);
    assert_eq!(fills(&file), [(at(13, 26), at(85, 98))]);
}

/// A viewport extent in device pixels takes the place of the picture's box, and the moves of
/// the window's and the viewport's origins add to them.
#[test]
fn moves_the_origins_and_sets_the_viewport_extent() {
    let file = wmf(&[
        // A viewport of 40 by 80 pixels, as y and then x.
        wmf_record(0x020E, &[80, 40]),
        // The viewport's origin by 4 pixels across and 8 down, and the window's by 10 across.
        wmf_record(0x0211, &[8, 4]),
        wmf_record(0x020F, &[0, 10]),
        rectangle(10, 0, 60, 50),
    ]);
    assert_eq!(fills(&file), [(at(13, 26), at(28, 56))]);
}

/// The 16-bit words of `bytes`, which have an even length.
fn words(bytes: &[u8]) -> Vec<i16> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    assert_eq!(rest, b"");
    pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect()
}

/// A DIB of 4 by 4 pixels at 24 bits, bottom up, with a header of 40 bytes, as 16-bit words.
fn dib_4_by_4() -> Vec<i16> {
    let mut header: Vec<u8> = [40_i32, 4, 4]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    header.extend([1, 0, 24, 0]);
    header.extend([0_i32, 48, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()));
    header.extend([0; 48]);
    words(&header)
}

/// The raster operation SRCCOPY, low word first.
const SRCCOPY: [i16; 2] = [0x0020, 0x00CC];

/// `META_DIBBITBLT` copies its part from the source's offset: the part of 2 by 1 pixels from
/// column 1 and row 2 shows through a clip of the destination, and the image lies one pixel
/// left of the clip and one row above it, since a bottom-up bitmap's row 2 of 4 from the top
/// is the part's top row 1.
#[test]
fn copies_a_bitmap_from_the_source_offset_of_its_record() {
    // The raster operation, the source's y and x, the height and width, the destination's y
    // and x, and the DIB.
    let mut params = SRCCOPY.to_vec();
    params.extend([2, 1, 1, 2, 20, 10]);
    params.extend(dib_4_by_4());
    let drawn = crate::play_wmf(&wmf(&[wmf_record(0x0940, &params)]), frame()).unwrap();
    let [Drawing::Item(Item::Image(image))] = drawn.value.as_slice() else {
        panic!("{:?}", drawn.value);
    };
    let clip = image.clip.unwrap();
    let units = Length::units;
    assert_eq!(units(clip.x) - units(image.x), units(clip.width) / 2);
    assert_eq!(units(clip.y) - units(image.y), units(clip.height));
    assert_eq!(
        (image.width, image.height),
        (clip.width * 2, clip.height * 4)
    );
}

/// The raster operation PATCOPY, low word first.
const PATCOPY: [i16; 2] = [0x0021, 0x00F0];

/// `META_PATBLT` with `PATCOPY` fills its box, given as height, width, y and x, with the brush;
/// with an operation that reads a source, which it has not, it is a skipped record.
#[test]
fn fills_the_box_of_a_pattern_blit_with_the_brush() {
    let file = |operation: [i16; 2]| {
        let mut params = operation.to_vec();
        params.extend([60, 50, 20, 10]);
        wmf(&[wmf_record(0x061D, &params)])
    };
    // The window of 100 by 100 fills the frame of 100 by 200 pt at (10, 20).
    assert_eq!(fills(&file(PATCOPY)), [(at(20, 60), at(70, 180))]);
    let filled = crate::play_wmf(&file(PATCOPY), frame()).unwrap();
    assert_eq!(filled.warnings.iter().count(), 0);
    let skipped = crate::play_wmf(&file(SRCCOPY), frame()).unwrap();
    assert_eq!(skipped.value, []);
    let warned: Vec<Warning> = skipped
        .warnings
        .iter()
        .map(|(warning, _)| warning.clone())
        .collect();
    assert_eq!(
        warned,
        [Warning::RecordSkipped {
            record: wmf_type(codes::META_PATBLT)
        }]
    );
}

/// `META_EXTTEXTOUT` with `ETO_OPAQUE` fills its rectangle, given as left, top, right and
/// bottom, with the background color of `META_SETBKCOLOR`, also when it has no characters.
#[test]
fn fills_the_rectangle_of_an_opaque_text_with_the_background_color() {
    let red = Rgb { r: 255, g: 0, b: 0 };
    let file = wmf(&[
        // The color as a `ColorRef`, red in its low byte.
        wmf_record(0x0201, &[0x00FF, 0]),
        // The point as y and x, no characters, `ETO_OPAQUE` and the rectangle.
        wmf_record(0x0A32, &[0, 0, 0, 2, 10, 20, 60, 80]),
    ]);
    assert_eq!(fills_in(&file, red), [(at(20, 60), at(70, 180))]);
    assert_eq!(
        crate::play_wmf(&file, frame())
            .unwrap()
            .warnings
            .iter()
            .count(),
        0
    );
}

/// `META_STRETCHDIB` with a color table of palette indices, which the player does not keep, is
/// a skipped record.
#[test]
fn skips_a_stretched_bitmap_whose_colors_are_palette_indices() {
    let stretched = |usage: i16| {
        // The raster operation, the color usage, the source's height, width, y and x, the
        // destination's height, width, y and x, and the DIB of 8 bits with one color.
        let mut params = SRCCOPY.to_vec();
        params.extend([usage, 1, 1, 0, 0, 10, 10, 20, 10]);
        let mut header: Vec<u8> = [40_i32, 1, 1]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        header.extend([1, 0, 8, 0]);
        header.extend([0_i32, 4, 0, 0, 1, 0].iter().flat_map(|v| v.to_le_bytes()));
        header.extend([0; 8]);
        params.extend(words(&header));
        crate::play_wmf(&wmf(&[wmf_record(0x0F43, &params)]), frame()).unwrap()
    };
    let skipped = stretched(1);
    assert_eq!(skipped.value, []);
    let warned: Vec<(Warning, u32)> = skipped
        .warnings
        .iter()
        .map(|(warning, count)| (warning.clone(), count))
        .collect();
    assert_eq!(
        warned,
        [(
            Warning::RecordSkipped {
                record: wmf_type(codes::META_STRETCHDIB)
            },
            1
        )]
    );
    assert_eq!(stretched(0).value.len(), 1);
}

fn placeable_wmf(bbox: (i16, i16), inch: u16, records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&codes::META_PLACEABLE_KEY.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    for v in [0_i16, 0, bbox.0, bbox.1] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&inch.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&wmf(records)[22..]);
    out
}

#[test]
fn wmf_cosmetic_and_sub_hairline_pens_use_scaled_0p14_pt_hairline() {
    let make = |bbox: (i16, i16), inch: u16, win: (i16, i16), pen_w: i16| {
        placeable_wmf(
            bbox,
            inch,
            &[
                wmf_record(0x020B, &[0, 0]),
                wmf_record(0x020C, &[win.1, win.0]),
                wmf_record(0x02FA, &[0, pen_w, 0, 0, 0]),
                wmf_record(0x012D, &[0]),
                wmf_record(0x0214, &[win.1 / 2, win.0 / 4]),
                wmf_record(0x0213, &[win.1 / 2, (win.0 * 3) / 4]),
            ],
        )
    };
    let line_thickness = |bytes: &[u8], width_units: i64| {
        let f = crate::Frame {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(width_units),
            height: Length::from_units(width_units),
        };
        let drawings = crate::play_wmf(bytes, f).unwrap().value;
        crate::tests::stroked_line_thickness(&drawings)
    };
    let inch = Length::UNITS_PER_INCH;
    // 0.14 pt = 3,556 half-EMUs at 1x, 7,112 at 2x, 1,778 at 0.5x, independent of inch/window.
    assert_eq!(
        line_thickness(&make((72, 72), 72, (72, 72), 0), inch),
        3_556
    );
    assert_eq!(
        line_thickness(&make((72, 72), 72, (72, 72), 0), inch * 2),
        7_112
    );
    assert_eq!(
        line_thickness(&make((72, 72), 72, (72, 72), 0), inch / 2),
        1_778
    );
    assert_eq!(
        line_thickness(&make((72, 72), 72, (2880, 2880), 0), inch),
        3_556
    );
    assert_eq!(
        line_thickness(&make((1440, 1440), 1440, (1440, 1440), 0), inch),
        3_556
    );
    // Thin non-zero pen (1 / 2880 in = 0.025 pt < 0.14 pt) clamps to 0.14 pt.
    assert_eq!(
        line_thickness(&make((72, 72), 72, (2880, 2880), 1), inch),
        3_556
    );
    // Normal 1 pt pen (1 / 72 in = 25,400 half-EMUs) stays 1 pt.
    assert_eq!(
        line_thickness(&make((72, 72), 72, (72, 72), 1), inch),
        25_400
    );
}

fn wmfc_escape_record(chunk: &[u8], total: u32, count: u32, remaining: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(38 + chunk.len() + 1);
    payload.extend_from_slice(&0x000F_u16.to_le_bytes()); // MFCOMMENT
    let byte_count = u16::try_from(34 + chunk.len()).unwrap();
    payload.extend_from_slice(&byte_count.to_le_bytes());
    payload.extend_from_slice(b"WMFC");
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&0x0001_0000_u32.to_le_bytes());
    payload.extend_from_slice(&0_u16.to_le_bytes()); // Checksum patched below
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&count.to_le_bytes());
    let cur = u32::try_from(chunk.len()).unwrap();
    payload.extend_from_slice(&cur.to_le_bytes());
    payload.extend_from_slice(&remaining.to_le_bytes());
    payload.extend_from_slice(&total.to_le_bytes());
    payload.extend_from_slice(chunk);
    if payload.len() % 2 == 1 {
        payload.push(0);
    }
    let words = u32::try_from(3 + payload.len() / 2).unwrap();
    let mut rec = Vec::with_capacity(6 + payload.len());
    rec.extend_from_slice(&words.to_le_bytes());
    rec.extend_from_slice(&0x0626_u16.to_le_bytes());
    rec.extend_from_slice(&payload);
    rec
}

fn patch_wmfc_checksum(wmf_bytes: &mut [u8], valid: bool) {
    let sum = wmf_bytes[22..]
        .as_chunks::<2>()
        .0
        .iter()
        .fold(0_u16, |acc, pair| {
            acc.wrapping_add(u16::from_le_bytes(*pair))
        });
    let csum = if valid {
        0_u16.wrapping_sub(sum)
    } else {
        0_u16.wrapping_sub(sum).wrapping_add(1)
    };
    wmf_bytes[62..64].copy_from_slice(&csum.to_le_bytes());
}

fn green_rect_emf() -> Vec<u8> {
    let brush = crate::tests::record(
        codes::EMR_CREATEBRUSHINDIRECT,
        &crate::tests::le(&[1, 0, 0x003C_AA1E, 0]),
    );
    let select_brush = crate::tests::record(codes::EMR_SELECTOBJECT, &crate::tests::le(&[1]));
    let select_null_pen =
        crate::tests::record(codes::EMR_SELECTOBJECT, &0x8000_0008_u32.to_le_bytes());
    let rect = crate::tests::record(codes::EMR_RECTANGLE, &crate::tests::le(&[10, 10, 90, 70]));
    crate::tests::file(&[brush, select_brush, select_null_pen, rect])
}

fn wmf_with_wmfc(chunks: &[&[u8]], valid_checksum: bool) -> Vec<u8> {
    let total = u32::try_from(chunks.iter().map(|c| c.len()).sum::<usize>()).unwrap();
    let count = u32::try_from(chunks.len()).unwrap();
    let mut remaining = total;
    let mut recs = Vec::new();
    for chunk in chunks {
        remaining -= u32::try_from(chunk.len()).unwrap();
        recs.push(wmfc_escape_record(chunk, total, count, remaining));
    }
    // Red WMF fallback rectangle.
    recs.push(wmf_record(0x020B, &[0, 0]));
    recs.push(wmf_record(0x020C, &[80, 100]));
    recs.push(wmf_record(
        0x02FC,
        &[0, 0x28D2_u16.cast_signed(), 0x0028, 0],
    )); // RGB(210, 40, 40)
    recs.push(wmf_record(0x012D, &[0]));
    recs.push(wmf_record(0x02FA, &[5, 0, 0, 0, 0])); // PS_NULL
    recs.push(wmf_record(0x012D, &[1]));
    recs.push(wmf_record(0x041B, &[60, 80, 20, 20]));
    let mut file = placeable_wmf((100, 80), 96, &recs);
    patch_wmfc_checksum(&mut file, valid_checksum);
    file
}

fn first_fill_rgb(drawings: &[crate::Drawing]) -> Rgb {
    for d in drawings {
        if let crate::Drawing::Item(Item::Path(path)) = d {
            return path.color;
        }
    }
    panic!("no filled path found");
}

#[test]
fn wmfc_plays_embedded_emf_across_chunks_and_honors_checksum() {
    let emf = green_rect_emf();
    let mid = (emf.len() / 2) & !1;
    let single = wmf_with_wmfc(&[&emf], true);
    let multi = wmf_with_wmfc(&[&emf[..mid], &emf[mid..]], true);
    let bad = wmf_with_wmfc(&[&emf], false);

    let green = Rgb {
        r: 30,
        g: 170,
        b: 60,
    };
    let red = Rgb {
        r: 210,
        g: 40,
        b: 40,
    };

    let single_frame = crate::play_wmf_with_span(
        &single,
        frame(),
        crate::FrameSpan::Frame,
        crate::WindowShare::WHOLE,
    )
    .unwrap()
    .value;
    let single_inc = crate::play_wmf_with_span(
        &single,
        frame(),
        crate::FrameSpan::InclusivePlain,
        crate::WindowShare::WHOLE,
    )
    .unwrap()
    .value;
    let multi_frame = crate::play_wmf_with_span(
        &multi,
        frame(),
        crate::FrameSpan::Frame,
        crate::WindowShare::WHOLE,
    )
    .unwrap()
    .value;
    let bad_frame = crate::play_wmf_with_span(
        &bad,
        frame(),
        crate::FrameSpan::Frame,
        crate::WindowShare::WHOLE,
    )
    .unwrap()
    .value;

    assert_eq!(first_fill_rgb(&single_frame), green);
    assert_eq!(first_fill_rgb(&multi_frame), green);
    assert_eq!(first_fill_rgb(&bad_frame), red);
    assert_ne!(single_frame, single_inc);
}

/// A window share draws the window over that share of the box from its top left corner, and
/// a share above one past the box's right or bottom edge.
#[test]
fn draws_the_window_over_its_share_of_the_box() {
    let file = placeable_wmf((100, 200), 72, &[rectangle(0, 0, 100, 200)]);
    let share = crate::WindowShare::new((3, 2), (1, 2)).unwrap();
    let drawn = crate::play_wmf_with_span(&file, frame(), crate::FrameSpan::Frame, share)
        .unwrap()
        .value;
    let corners: Vec<(Point, Point)> = drawn
        .iter()
        .filter_map(|drawing| match drawing {
            Drawing::Item(Item::Path(path)) => {
                match (path.commands.first(), path.commands.get(2)) {
                    (Some(PathCommand::MoveTo(first)), Some(PathCommand::LineTo(across))) => {
                        Some((*first, *across))
                    }
                    _ => None,
                }
            }
            _ => None,
        })
        .collect();
    // The frame is 100 by 200 pt at (10, 20): the window fills 150 by 100 pt of it. The fill
    // comes first, then the default pen's outline.
    assert_eq!(corners.first(), Some(&(at(10, 20), at(160, 120))));
    assert_eq!(crate::WindowShare::new((0, 1), (1, 1)), None);
    assert_eq!(crate::WindowShare::new((1, 1), (1, 0)), None);
    assert_eq!(
        crate::WindowShare::new((6, 4), (2, 4)),
        crate::WindowShare::new((3, 2), (1, 2))
    );
}

/// A window share that starts away from the box's corner draws the window from that start, and
/// a start below zero left of or above the box.
#[test]
fn draws_the_window_from_its_start() {
    let file = placeable_wmf((100, 200), 72, &[rectangle(0, 0, 100, 200)]);
    let share = crate::WindowShare::WHOLE
        .starting_at((1, 10), (-1, 20))
        .unwrap();
    let drawn = crate::play_wmf_with_span(&file, frame(), crate::FrameSpan::Frame, share)
        .unwrap()
        .value;
    let first = drawn.iter().find_map(|drawing| match drawing {
        Drawing::Item(Item::Path(path)) => match (path.commands.first(), path.commands.get(2)) {
            (Some(PathCommand::MoveTo(first)), Some(PathCommand::LineTo(across))) => {
                Some((*first, *across))
            }
            _ => None,
        },
        _ => None,
    });
    // The frame is 100 by 200 pt at (10, 20): the window starts 10 pt right of it and 10 pt
    // above it, and fills its size.
    assert_eq!(first, Some((at(20, 10), at(120, 210))));
    assert_eq!(
        crate::WindowShare::WHOLE.starting_at((2, 20), (-3, 60)),
        crate::WindowShare::WHOLE.starting_at((1, 10), (-1, 20))
    );
    assert_eq!(crate::WindowShare::WHOLE.starting_at((1, 0), (0, 1)), None);
}

/// The size of a placeable file is its bounding box and its units an inch, and a file without a
/// placeable header has none.
#[test]
fn gives_the_size_of_a_placeable_file() {
    let file = placeable_wmf((1_000, 800), 1_440, &[rectangle(0, 0, 1_000, 800)]);
    assert_eq!(
        crate::placeable_size(&file),
        Some(crate::PlaceableSize {
            across: 1_000,
            down: 800,
            left: 0,
            top: 0,
            units_per_inch: 1_440,
        })
    );
    // The helper's file without its placeable header of 22 bytes.
    assert_eq!(
        crate::placeable_size(&wmf(&[rectangle(0, 0, 10, 10)])[22..]),
        None
    );
}

/// Placeable and non-placeable WMF strokes match Word's GDI (`FrameSpan::WholePixels`, VML) and
/// GDI+ (`FrameSpan::InclusivePlain` / `FrameSpan::Frame`, DrawingML) anisotropic stretch and
/// hairline rules.
#[test]
fn wmf_strokes_stretch_anisotropically_with_frame_and_use_x_axis_pen_width() {
    let measure_vh = |bytes: &[u8], w_pt: i64, h_pt: i64, span: crate::FrameSpan| -> (f64, f64) {
        let f = crate::Frame {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(w_pt * 25_400),
            height: Length::from_units(h_pt * 25_400),
        };
        let drawings = crate::play_wmf_with_span(bytes, f, span, crate::WindowShare::WHOLE)
            .unwrap()
            .value;
        let mut thicknesses = drawings.iter().filter_map(|d| match d {
            Drawing::Item(Item::Path(path)) => {
                let xs: Vec<i64> = path
                    .commands
                    .iter()
                    .flat_map(PathCommand::points)
                    .map(|p| p.x.units())
                    .collect();
                let ys: Vec<i64> = path
                    .commands
                    .iter()
                    .flat_map(PathCommand::points)
                    .map(|p| p.y.units())
                    .collect();
                let (min_x, max_x) = (*xs.iter().min()?, *xs.iter().max()?);
                let (min_y, max_y) = (*ys.iter().min()?, *ys.iter().max()?);
                let dx = (max_x - min_x) as f64 / 25_400.0;
                let dy = (max_y - min_y) as f64 / 25_400.0;
                Some((dx, dy))
            }
            _ => None,
        });
        // First stroke is horizontal (thickness = dy), second is vertical (thickness = dx).
        let h_thick = thicknesses.next().unwrap().1;
        let v_thick = thicknesses.next().unwrap().0;
        (v_thick, h_thick)
    };
    let lines = |win: (i16, i16), pen_w: i16| {
        vec![
            wmf_record(0x0103, &[8]), // MM_ANISOTROPIC
            wmf_record(0x020B, &[0, 0]),
            wmf_record(0x020C, &[win.1, win.0]),
            wmf_record(0x02FA, &[0, pen_w, 0, 0, 0]),
            wmf_record(0x012D, &[0]),
            wmf_record(0x0214, &[win.1 / 2, win.0 / 10]),
            wmf_record(0x0213, &[win.1 / 2, (win.0 / 10) * 9]),
            wmf_record(0x0214, &[win.1 / 10, win.0 / 2]),
            wmf_record(0x0213, &[(win.1 / 10) * 9, win.0 / 2]),
        ]
    };
    let vml = crate::FrameSpan::WholePixels;
    let dml = crate::FrameSpan::InclusivePlain;

    // VML placeable 2x2 in (144x144 pt) stretched to 144x288 pt: V = 2.88 pt, H = 5.76 pt (2:1).
    let place_tall = placeable_wmf((1_000, 1_000), 500, &lines((1_000, 1_000), 20));
    let (v, h) = measure_vh(&place_tall, 144, 288, vml);
    assert!((v - 2.88).abs() < 0.01 && (h - 5.76).abs() < 0.01, "got ({v}, {h})");

    // VML placeable 2x2 in at natural 144x144 pt with anisotropic window 1000x2000:
    // GDI maps lopnWidth.x = 20 along X (2.88 pt) in Form space -> BOTH axes 2.88 pt.
    // DrawingML (GDI+) strokes in logical space -> V = 2.88 pt, H = 1.44 pt.
    let aniso_win = placeable_wmf((1_000, 1_000), 500, &lines((1_000, 2_000), 20));
    let (v, h) = measure_vh(&aniso_win, 144, 144, vml);
    assert!((v - 2.88).abs() < 0.01 && (h - 2.88).abs() < 0.01, "vml aniso: ({v}, {h})");
    let (v, h) = measure_vh(&aniso_win, 144, 144, dml);
    assert!((v - 2.88).abs() < 0.01 && (h - 1.44).abs() < 0.01, "dml aniso: ({v}, {h})");

    // Small-window hairline (nat 90x90, win 100x100 -> 1 lu = 0.90 pt, box 270x90):
    // VML (GDI) uses 1 logical unit -> V = 2.70 pt, H = 0.90 pt.
    // DrawingML (GDI+) uses 0.14 pt Form hairline -> V = 0.42 pt, H = 0.14 pt.
    let small_hair = placeable_wmf((900, 900), 720, &lines((100, 100), 0));
    let (v, h) = measure_vh(&small_hair, 270, 90, vml);
    assert!((v - 2.70).abs() < 0.01 && (h - 0.90).abs() < 0.01, "vml hair: ({v}, {h})");
    let (v, h) = measure_vh(&small_hair, 270, 90, dml);
    assert!((v - 0.42).abs() < 0.005 && (h - 0.14).abs() < 0.005, "dml hair: ({v}, {h})");

    // VML sub-hairline (nat 72x72, win 5000x5000 -> 1 lu = 0.0144 pt < 0.14 pt, box 72x144):
    // clamps to natural 0.14 pt hairline -> V = 0.14 pt, H = 0.28 pt.
    let sub_hair = placeable_wmf((720, 720), 720, &lines((5_000, 5_000), 0));
    let (v, h) = measure_vh(&sub_hair, 72, 144, vml);
    assert!((v - 0.14).abs() < 0.005 && (h - 0.28).abs() < 0.005, "vml subhair: ({v}, {h})");

    // Non-placeable WMF (strip 22-byte placeable header), win 1000x2000 in 100x300 pt box:
    // stretch = (300/2000)/(100/1000) = 1.5 -> pen_w = 20 gives V = 2.0 pt, H = 3.0 pt.
    let nonplace = &placeable_wmf((1_000, 2_000), 500, &lines((1_000, 2_000), 20))[22..];
    let (v, h) = measure_vh(nonplace, 100, 300, vml);
    assert!((v - 2.0).abs() < 0.01 && (h - 3.0).abs() < 0.01, "got ({v}, {h})");

    // Non-placeable hairline (pen_w = 0) in 100x300 pt box: 1 logical unit -> V = 0.10, H = 0.15.
    let nonplace_hair = &placeable_wmf((1_000, 2_000), 500, &lines((1_000, 2_000), 0))[22..];
    let (v, h) = measure_vh(nonplace_hair, 100, 300, vml);
    assert!((v - 0.10).abs() < 0.005 && (h - 0.15).abs() < 0.005, "got ({v}, {h})");
}
