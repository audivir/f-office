use crate::codes;
use f_office_paint::{FillRule, ImageFormat, Item, PathCommand, Point, Rgb, Turn};
use f_office_units::Length;

use crate::{
    Drawing, FontHeight, Frame, Horizontal, RecordType, Spacing, Text, TextAlign, Vertical, Warning,
};

/// What an EMF file draws, without its warnings, for the tests that do not read them.
fn play(file: &[u8], frame: Frame) -> Option<Vec<Drawing>> {
    crate::play(file, frame).map(|played| played.value)
}

/// What a WMF file draws, without its warnings, for the tests that do not read them.
fn play_wmf(file: &[u8], frame: Frame) -> Option<Vec<Drawing>> {
    crate::play_wmf(file, frame).map(|played| played.value)
}

/// One record of the type with the fields after its type and size.
pub(crate) fn record(kind: u32, fields: &[u8]) -> Vec<u8> {
    let size = u32::try_from(8 + fields.len()).unwrap();
    assert_eq!(size % 4, 0);
    let mut out = Vec::new();
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(fields);
    out
}

pub(crate) fn le(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A header whose frame is 10 by 10 mm on a device of 10 pixels per millimeter, so that the
/// frame is 100 by 100 device pixels.
pub(crate) fn header() -> Vec<u8> {
    let mut fields = le(&[0, 0, 99, 99, 0, 0, 1000, 1000]);
    fields.extend_from_slice(&0x464D_4520_u32.to_le_bytes());
    fields.extend(le(&[0x10000, 0, 0]));
    fields.extend_from_slice(&[0; 4]);
    fields.extend(le(&[0, 0, 0, 100, 100, 10, 10]));
    record(1, &fields)
}

/// A file of the header, the records and the end-of-file record.
pub(crate) fn file(records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = header();
    for r in records {
        out.extend_from_slice(r);
    }
    out.extend(record(14, &le(&[0, 0, 0])));
    out
}

/// A frame of 100 by 200 pt at (10 pt, 20 pt), so that a device pixel is 1 pt across and 2 pt
/// down.
pub(crate) fn frame() -> Frame {
    Frame {
        x: pt(10),
        y: pt(20),
        width: pt(100),
        height: pt(200),
    }
}

fn pt(points: i64) -> Length {
    Length::from_points(points).unwrap()
}

fn at(x: i64, y: i64) -> Point {
    Point { x: pt(x), y: pt(y) }
}

#[test]
fn gives_the_size_of_the_header_frame() {
    // The header's frame is 1,000 hundredths of a millimeter each way: 10 mm.
    let ten_mm = Length::from_units(Length::UNITS_PER_INCH * 100 / 254);
    assert_eq!(crate::frame_size(&file(&[])), Some((ten_mm, ten_mm)));
    assert_eq!(crate::frame_size(b"not a metafile"), None);
}

#[test]
fn draws_nothing_with_the_pen_and_the_brush_under_the_mix_mode_that_draws_nothing() {
    let rectangle = record(43, &le(&[0, 0, 50, 50]));
    // EMR_SETROP2 with R2_NOP, the rectangle, then R2_COPYPEN and the rectangle again.
    let records = [
        record(20, &le(&[11])),
        rectangle.clone(),
        record(20, &le(&[13])),
        rectangle,
    ];
    let played = crate::play(&file(&records), frame()).unwrap();
    assert!(played.warnings.is_empty(), "{:?}", played.warnings);
    // Only the second rectangle: its fill and its outline.
    let [Drawing::Item(Item::Path(_)), Drawing::Item(Item::Path(_))] = played.value.as_slice()
    else {
        panic!("{:?}", played.value);
    };
}

#[test]
fn fills_and_strokes_a_rectangle_in_the_frame() {
    let drawings = play(&file(&[record(43, &le(&[0, 0, 50, 50]))]), frame()).unwrap();
    // The default brush is white and the default pen black and one device pixel wide.
    let [
        Drawing::Item(Item::Path(fill)),
        Drawing::Item(Item::Path(line)),
    ] = drawings.as_slice()
    else {
        panic!("{drawings:?}");
    };
    assert_eq!(
        fill.color,
        Rgb {
            r: 255,
            g: 255,
            b: 255
        }
    );
    assert_eq!(
        &fill.commands[..3],
        [
            PathCommand::MoveTo(at(10, 20)),
            PathCommand::LineTo(at(60, 20)),
            PathCommand::LineTo(at(60, 120)),
        ]
    );
    assert_eq!(
        (line.color, line.fill_rule),
        (Rgb { r: 0, g: 0, b: 0 }, FillRule::NonZero)
    );
    // Four bands and the miter joins of the four corners, of one closed outline each.
    let closes = line
        .commands
        .iter()
        .filter(|c| **c == PathCommand::Close)
        .count();
    assert_eq!(closes, 8);
}

#[test]
fn selects_brushes_and_pens_and_maps_a_window_to_a_viewport() {
    // A red brush, a null pen, and a window of 10 logical units on a viewport of 100 pixels.
    let records = [
        record(39, &le(&[1, 0, 0x0000_00FF, 0])),
        record(37, &le(&[1])),
        record(37, &1_u32.wrapping_shl(31).wrapping_add(8).to_le_bytes()),
        record(17, &le(&[8])),
        record(9, &le(&[10, 10])),
        record(11, &le(&[100, 100])),
        record(
            86,
            &[
                le(&[0, 0, 10, 10, 3]),
                [0, 0, 0, 0, 5, 0, 5, 0, 0, 0, 5, 0].to_vec(),
            ]
            .concat(),
        ),
    ];
    let drawings = play(&file(&records), frame()).unwrap();
    let [Drawing::Item(Item::Path(fill))] = drawings.as_slice() else {
        panic!("{drawings:?}");
    };
    assert_eq!(fill.color, Rgb { r: 255, g: 0, b: 0 });
    // Logical (5, 5) is device (50, 50), which is 50 pt across and 100 pt down in the frame.
    assert_eq!(
        fill.commands.get(1),
        Some(&PathCommand::LineTo(at(60, 120)))
    );
}

/// The fields of an `EMR_EXTCREATEFONTINDIRECTW` for object 2: a font of the face, height and
/// weight.
pub(crate) fn font(face: &str, height: i32, weight: i32) -> Vec<u8> {
    let mut fields = le(&[2, height, 0, 0, 0, weight]);
    fields.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0]);
    let mut name: Vec<u16> = face.encode_utf16().collect();
    name.resize(32, 0);
    fields.extend(name.iter().flat_map(|unit| unit.to_le_bytes()));
    fields
}

#[test]
fn gives_the_text_of_a_text_record_with_its_font() {
    let text: Vec<u16> = "Hi".encode_utf16().collect();
    // Bounds, graphics mode and scales, then the reference point, the count, the offset of the
    // string, the options, the rectangle and the offset of the advances.
    let mut fields = le(&[0, 0, 0, 0, 1, 0, 0]);
    fields.extend(le(&[20, 30, 2, 76, 0, 0, 0, 0, 0, 80]));
    fields.extend(text.iter().flat_map(|unit| unit.to_le_bytes()));
    fields.extend(le(&[6, 7]));
    let records = [
        record(82, &font("Arial", -12, 700)),
        record(37, &le(&[2])),
        record(24, &le(&[0x0000_FF00])),
        record(22, &le(&[0x18])),
        record(84, &fields),
    ];
    let drawings = play(&file(&records), frame()).unwrap();
    let units = |points: i64| pt(points).units();
    assert_eq!(
        drawings,
        [Drawing::Text(Text {
            text: "Hi".to_owned(),
            face: "Arial".to_owned(),
            height: FontHeight::Em(units(24)),
            logical_height: Some(12),
            weight: 700,
            italic: true,
            underline: false,
            strikeout: false,
            charset: 0,
            pitch_and_family: 0,
            color: Rgb { r: 0, g: 255, b: 0 },
            background: None,
            x: units(30),
            y: units(80),
            align: TextAlign {
                horizontal: Horizontal::Left,
                vertical: Vertical::Baseline,
            },
            // The frame stretches the picture twice as far down as across: the line is laid
            // out at the scale down the page, and the turn halves it across.
            spacing: Spacing::Given(vec![units(12), units(14)]),
            turn: Some(Turn {
                xx: Turn::SCALE / 2,
                yx: 0,
                xy: 0,
                yy: Turn::SCALE,
            }),
        })]
    );
}

#[test]
fn gives_the_character_set_and_pitch_and_family_of_the_font_as_written() {
    let text: Vec<u16> = "Hi".encode_utf16().collect();
    let mut fields = le(&[0, 0, 0, 0, 1, 0, 0]);
    fields.extend(le(&[20, 30, 2, 76, 0, 0, 0, 0, 0, 0]));
    fields.extend(text.iter().flat_map(|unit| unit.to_le_bytes()));
    let mut font_fields = font("Arial", -12, 400);
    // `lfCharSet` (OEM) and `lfPitchAndFamily` (variable pitch, roman): after the object index
    // and the five 32-bit `LOGFONTW` fields come italic, underline, strikeout, then these at
    // the fourth and eighth byte.
    font_fields[27] = 255;
    font_fields[31] = 0x12;
    let records = [
        record(82, &font_fields),
        record(37, &le(&[2])),
        record(84, &fields),
    ];
    let drawings = play(&file(&records), frame()).unwrap();
    let [Drawing::Text(text)] = drawings.as_slice() else {
        panic!("one line of text: {drawings:?}");
    };
    assert_eq!((text.charset, text.pitch_and_family), (255, 0x12));
}

#[test]
fn turns_the_text_of_a_font_with_an_escapement() {
    let text: Vec<u16> = "Hi".encode_utf16().collect();
    let mut fields = le(&[0, 0, 0, 0, 1, 0, 0]);
    fields.extend(le(&[20, 30, 2, 76, 0, 0, 0, 0, 0, 80]));
    fields.extend(text.iter().flat_map(|unit| unit.to_le_bytes()));
    fields.extend(le(&[6, 7]));
    // An escapement and an orientation of 900: the baseline runs up the page.
    let mut turned = font("Arial", -12, 400);
    turned.splice(12..20, le(&[900, 900]));
    let records = [
        record(82, &turned),
        record(37, &le(&[2])),
        record(84, &fields),
    ];
    let drawings = play(&file(&records), frame()).unwrap();
    let [Drawing::Text(text)] = drawings.as_slice() else {
        panic!("{drawings:?}");
    };
    // A step along the baseline goes up, and a step down a glyph goes right. The frame
    // stretches the picture twice as far down as across, and the line is laid out at the
    // stretch across, that of the em's height, so that a step up goes twice as far.
    assert_eq!(
        text.turn,
        Some(Turn {
            xx: 0,
            yx: -2 * Turn::SCALE,
            xy: Turn::SCALE,
            yy: 0,
        })
    );
}

#[test]
fn turns_advanced_text_with_the_world_transform() {
    let text: Vec<u16> = "Hi".encode_utf16().collect();
    // The graphics mode GM_ADVANCED.
    let mut fields = le(&[0, 0, 0, 0, 2, 0, 0]);
    fields.extend(le(&[20, 30, 2, 76, 0, 0, 0, 0, 0, 80]));
    fields.extend(text.iter().flat_map(|unit| unit.to_le_bytes()));
    fields.extend(le(&[6, 7]));
    // A world transform that turns a step along x into a step up.
    let world: Vec<u8> = [0.0_f32, -1.0, 1.0, 0.0, 0.0, 0.0]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let records = [
        record(35, &world),
        record(82, &font("Arial", -12, 400)),
        record(37, &le(&[2])),
        record(84, &fields),
    ];
    let warned = super::emf::play(&file(&records), frame()).unwrap();
    assert!(warned.warnings.is_empty(), "{:?}", warned.warnings);
    let [Drawing::Text(text)] = warned.value.as_slice() else {
        panic!("{:?}", warned.value);
    };
    // The line runs up the page, where the frame stretches it twice as far, and a step down
    // a glyph goes right; the em's height across the baseline is 1 pt a logical unit.
    let units = |points: i64| pt(points).units();
    assert_eq!(
        (text.height, text.spacing.clone(), text.turn),
        (
            FontHeight::Em(units(12)),
            Spacing::Given(vec![units(6), units(7)]),
            Some(Turn {
                xx: 0,
                yx: -2 * Turn::SCALE,
                xy: Turn::SCALE,
                yy: 0,
            })
        )
    );
}

#[test]
fn draws_a_bitmap_as_a_bmp_image() {
    // A BITMAPINFOHEADER of 1 by 1 pixel at 24 bits, and one row of 4 bytes.
    let info = [le(&[40, 1, 1]), vec![1, 0, 24, 0], le(&[0, 4, 0, 0, 0, 0])].concat();
    // Bounds, then destination, source and the offsets and sizes of the header and the bits,
    // the usage, the raster operation SRCCOPY and the destination size.
    let mut fields = le(&[0, 0, 0, 0, 10, 10, 0, 0, 1, 1, 80, 40, 120, 4, 0]);
    fields.extend_from_slice(&0x00CC_0020_u32.to_le_bytes());
    fields.extend(le(&[20, 20]));
    fields.extend(&info);
    fields.extend_from_slice(&[0, 0, 255, 0]);
    let drawings = play(&file(&[record(81, &fields)]), frame()).unwrap();
    let [Drawing::Item(Item::Image(image))] = drawings.as_slice() else {
        panic!("{drawings:?}");
    };
    assert_eq!(image.image.format, ImageFormat::Bmp);
    assert_eq!(
        (image.x, image.y, image.width, image.height),
        (pt(20), pt(40), pt(20), pt(40))
    );
    assert_eq!(image.clip, None);
}

/// A bitmap whose rows do not fit in 32 bits is a skipped record: a height of `i32::MIN` has no
/// size, and a bottom-up bitmap has no top row for a source row of `i32::MIN`.
#[test]
fn a_bitmap_whose_rows_do_not_fit_is_a_skipped_record() {
    let stretched = |height: i32, source_row: i32| {
        let info = [
            le(&[40, 1, height]),
            vec![1, 0, 24, 0],
            le(&[0, 4, 0, 0, 0, 0]),
        ]
        .concat();
        let mut fields = le(&[0, 0, 0, 0, 10, 10, 0, source_row, 1, 1, 80, 40, 120, 4, 0]);
        fields.extend_from_slice(&0x00CC_0020_u32.to_le_bytes());
        fields.extend(le(&[20, 20]));
        fields.extend(&info);
        fields.extend_from_slice(&[0, 0, 255, 0]);
        crate::play(&file(&[record(81, &fields)]), frame()).unwrap()
    };
    for (height, source_row) in [(i32::MIN, 0), (1, i32::MIN)] {
        let played = stretched(height, source_row);
        assert_eq!(played.value, [], "height {height}, source row {source_row}");
        let warned: Vec<(Warning, u32)> = played
            .warnings
            .iter()
            .map(|(warning, count)| (warning.clone(), count))
            .collect();
        assert_eq!(
            warned,
            [(
                Warning::RecordSkipped {
                    record: RecordType::Emf(codes::EMR_STRETCHDIBITS)
                },
                1
            )]
        );
    }
    assert_eq!(stretched(1, 0).value.len(), 1);
}

/// What an `EMR_STRETCHDIBITS` of the header `info`, the bits `bits` and the color usage
/// `usage` draws, from its source `[0, 0, width, height]` to a box of 20 by 20 at (10, 10).
fn stretched_dib(
    info: &[u8],
    bits: &[u8],
    usage: i32,
    (width, height): (i32, i32),
) -> (Vec<Drawing>, Vec<(Warning, u32)>) {
    let info_len = i32::try_from(info.len()).unwrap();
    let bits_at = 80 + info_len;
    let bits_len = i32::try_from(bits.len()).unwrap();
    let mut fields = le(&[
        0, 0, 0, 0, 10, 10, 0, 0, width, height, 80, info_len, bits_at, bits_len, usage,
    ]);
    fields.extend_from_slice(&0x00CC_0020_u32.to_le_bytes());
    fields.extend(le(&[20, 20]));
    fields.extend_from_slice(info);
    fields.extend_from_slice(bits);
    fields.resize(fields.len().next_multiple_of(4), 0);
    let played = crate::play(&file(&[record(81, &fields)]), frame()).unwrap();
    let warned = played
        .warnings
        .iter()
        .map(|(warning, count)| (warning.clone(), count))
        .collect();
    (played.value, warned)
}

/// A bitmap with a core header of 12 bytes reads its 16-bit sizes, so its whole source fills
/// the box without a clip.
#[test]
fn draws_a_bitmap_of_a_core_header_from_its_16_bit_sizes() {
    let mut core = 12_u32.to_le_bytes().to_vec();
    for field in [2_u16, 1, 1, 24] {
        core.extend(field.to_le_bytes());
    }
    let (drawings, warnings) = stretched_dib(&core, &[0; 8], 0, (2, 1));
    let [Drawing::Item(Item::Image(image))] = drawings.as_slice() else {
        panic!("{drawings:?}");
    };
    assert_eq!(image.clip, None);
    assert_eq!((image.width, image.height), (pt(20), pt(40)));
    assert_eq!(warnings, []);
}

/// A color table of indices into the logical palette, which the player does not keep, is a
/// skipped record; a bitmap without a color table draws whatever its usage.
#[test]
fn skips_a_bitmap_whose_color_table_holds_palette_indices() {
    // A header of 1 by 1 pixel at `bits` bits whose color table has `used` colors.
    let header = |bits: u8, used: i32| {
        [
            le(&[40, 1, 1]),
            vec![1, 0, bits, 0],
            le(&[0, 4, 0, 0, used, 0]),
        ]
        .concat()
    };
    let paletted = [header(8, 1), vec![0; 4]].concat();
    let (drawings, warnings) = stretched_dib(&paletted, &[0; 4], 1, (1, 1));
    assert_eq!(drawings, []);
    assert_eq!(
        warnings,
        [(
            Warning::RecordSkipped {
                record: RecordType::Emf(codes::EMR_STRETCHDIBITS)
            },
            1
        )]
    );
    assert_eq!(stretched_dib(&paletted, &[0; 4], 0, (1, 1)).0.len(), 1);
    assert_eq!(stretched_dib(&header(24, 0), &[0; 4], 1, (1, 1)).0.len(), 1);
}

/// The points of the first outline of a path item, or of the first item that is a path.
fn first_points(drawings: &[Drawing]) -> Vec<Point> {
    drawings
        .iter()
        .find_map(|drawing| match drawing {
            Drawing::Item(Item::Path(path)) => Some(path),
            _ => None,
        })
        .map_or_default(|path| {
            path.commands
                .iter()
                .map_while(|command| match command {
                    PathCommand::MoveTo(p) | PathCommand::LineTo(p) => Some(*p),
                    _ => None,
                })
                .collect()
        })
}

#[test]
fn fills_a_path_of_lines_and_curves_and_strokes_it() {
    let records = [
        record(59, &[]),
        record(27, &le(&[0, 0])),
        record(54, &le(&[10, 0])),
        record(
            88,
            &[
                le(&[0, 0, 0, 0, 3]),
                [10, 0, 10, 0, 10, 0, 10, 0, 10, 0, 10, 0].to_vec(),
            ]
            .concat(),
        ),
        record(61, &[]),
        record(60, &[]),
        record(63, &le(&[0, 0, 0, 0])),
    ];
    let drawings = play(&file(&records), frame()).unwrap();
    // The fill and then the stroke, of one figure.
    assert_eq!(drawings.len(), 2);
    assert_eq!(
        first_points(&drawings).get(..2),
        Some(&[at(10, 20), at(20, 20)][..])
    );
    // A path that a record leaves without a use draws nothing.
    let unused = [record(59, &[]), record(54, &le(&[10, 0])), record(60, &[])];
    assert_eq!(play(&file(&unused), frame()).unwrap(), []);
}

#[test]
fn keeps_and_restores_the_state_with_its_world_transform() {
    // A world transform that doubles everything, kept by SaveDC and given up by RestoreDC.
    let double: Vec<u8> = [2.0_f32, 0.0, 0.0, 2.0, 0.0, 0.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut modify = double.clone();
    modify.extend(le(&[4]));
    let records = [
        record(33, &[]),
        record(36, &modify),
        record(43, &le(&[0, 0, 10, 10])),
        record(34, &le(&[-1])),
        record(43, &le(&[0, 0, 10, 10])),
    ];
    let drawings = play(&file(&records), frame()).unwrap();
    let corners: Vec<Point> = drawings
        .iter()
        .filter_map(|drawing| match drawing {
            Drawing::Item(Item::Path(path)) if path.fill_rule == FillRule::EvenOdd => {
                path.commands.get(2).and_then(|c| match c {
                    PathCommand::LineTo(p) => Some(*p),
                    _ => None,
                })
            }
            _ => None,
        })
        .collect();
    assert_eq!(corners, [at(30, 60), at(20, 40)]);
}

#[test]
fn counts_a_fixed_map_mode_up_the_page_in_its_units() {
    // MM_LOMETRIC: a tenth of a millimeter is one device pixel here, and y counts up.
    let records = [record(17, &le(&[2])), record(43, &le(&[0, 0, 10, -10]))];
    let drawings = play(&file(&records), frame()).unwrap();
    // Logical (10, -10) is 10 pixels across and down: 10 pt across and 20 pt down.
    assert_eq!(first_points(&drawings).get(2), Some(&at(20, 40)));
}

#[test]
fn fills_a_rectangle_with_the_brush_or_white_or_black_without_a_bitmap() {
    let blit = |operation: u32| {
        let mut fields = le(&[0, 0, 0, 0, 0, 0, 10, 10]);
        fields.extend_from_slice(&operation.to_le_bytes());
        fields.extend(le(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        record(76, &fields)
    };
    let colors: Vec<Rgb> = [0x00F0_0021, 0x00FF_0062, 0x0000_0042, 0x00CC_0020]
        .into_iter()
        .flat_map(|operation| play(&file(&[blit(operation)]), frame()).unwrap())
        .filter_map(|drawing| match drawing {
            Drawing::Item(Item::Path(path)) => Some(path.color),
            _ => None,
        })
        .collect();
    let (white, black) = (
        Rgb {
            r: 255,
            g: 255,
            b: 255,
        },
        Rgb { r: 0, g: 0, b: 0 },
    );
    // The default brush is white, and a copy without a bitmap draws nothing.
    assert_eq!(colors, [white, white, black]);
}

#[test]
fn needs_an_emf_header() {
    assert!(play(b"not a metafile", frame()).is_none());
    assert!(play(&record(14, &le(&[0, 0, 0])), frame()).is_none());
    // A record with a broken size ends the file.
    let mut broken = header();
    broken.extend(record(43, &le(&[0, 0, 50, 50])));
    broken.extend_from_slice(&[43, 0, 0, 0, 7, 0, 0, 0]);
    assert_eq!(play(&broken, frame()).unwrap().len(), 2);
}

/// The record type of a WMF function, given as one of the crate's codes.
pub(crate) fn wmf_type(function: u32) -> RecordType {
    RecordType::Wmf(u16::try_from(function).unwrap())
}

/// A WMF record of the function with its 16-bit parameters.
pub(crate) fn wmf_record(function: u16, params: &[i16]) -> Vec<u8> {
    let words = u32::try_from(3 + params.len()).unwrap();
    let mut out = words.to_le_bytes().to_vec();
    out.extend_from_slice(&function.to_le_bytes());
    out.extend(params.iter().flat_map(|p| p.to_le_bytes()));
    out
}

/// A WMF file with a placeable header whose bounding box is 0 to 100 on both axes, the
/// records and the end-of-file record.
pub(crate) fn wmf(records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = 0x9AC6_CDD7_u32.to_le_bytes().to_vec();
    out.extend(
        [0_i16, 0, 0, 100, 100, 1440, 0, 0, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes()),
    );
    out.extend(
        [1_u16, 9, 0x300, 0, 0, 1, 0, 0, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes()),
    );
    for r in records {
        out.extend_from_slice(r);
    }
    out.extend(wmf_record(0, &[]));
    out
}

/// A `META_CREATEFONTINDIRECT` of a face and height, regular, in the ANSI character set.
fn wmf_font(face: &str, height: i16) -> Vec<u8> {
    wmf_font_in(face.as_bytes(), height, 0)
}

/// A `META_CREATEFONTINDIRECT` of a face name's bytes and a height, regular, in the character
/// set `charset`.
pub(crate) fn wmf_font_in(face: &[u8], height: i16, charset: u8) -> Vec<u8> {
    let mut params = vec![
        height,
        0,
        0,
        0,
        400,
        0,
        i16::from_le_bytes([0, charset]),
        0,
        0,
    ];
    let mut name = face.to_vec();
    name.resize(32, 0);
    params.extend(
        name.chunks(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]])),
    );
    wmf_record(0x02FB, &params)
}

#[test]
fn plays_a_wmf_file_into_its_frame() {
    // A blue brush, a rectangle from (0, 0) to (50, 50) given as bottom, right, top, left,
    // and the text "A€" with advances.
    // Blue is the COLORREF 0x00FF0000: a low word of 0 and a high word of 0xFF.
    let records = [
        wmf_record(0x02FC, &[0, 0, 0x00FF, 0]),
        wmf_record(0x012D, &[0]),
        wmf_record(0x041B, &[50, 50, 0, 0]),
        wmf_font("Arial", -10),
        wmf_record(0x012D, &[1]),
        wmf_record(
            0x0A32,
            &[60, 20, 2, 0, i16::from_le_bytes([b'A', 0x80]), 4, 5],
        ),
    ];
    let drawings = play_wmf(&wmf(&records), frame()).unwrap();
    // The bounding box fills the frame of 100 by 200 pt: 1 pt across and 2 pt down.
    assert_eq!(first_points(&drawings).get(2), Some(&at(60, 120)));
    let fill = drawings.iter().find_map(|d| match d {
        Drawing::Item(Item::Path(path)) => Some(path.color),
        _ => None,
    });
    assert_eq!(fill, Some(Rgb { r: 0, g: 0, b: 255 }));
    let text = drawings.iter().find_map(|d| match d {
        Drawing::Text(text) => Some(text),
        Drawing::Item(_) | Drawing::Clipped(_) => None,
    });
    let text = text.unwrap();
    assert_eq!((text.text.as_str(), text.face.as_str()), ("A€", "Arial"));
    assert_eq!((text.x, text.y), (pt(30).units(), pt(140).units()));
    assert_eq!(text.height, FontHeight::Em(pt(20).units()));
    assert_eq!(
        text.spacing,
        Spacing::Given(vec![pt(4).units(), pt(5).units()])
    );
}

/// The text of each drawing, in order.
fn texts(drawings: &[Drawing]) -> Vec<(&str, &str)> {
    drawings
        .iter()
        .filter_map(|drawing| match drawing {
            Drawing::Text(text) => Some((text.text.as_str(), text.face.as_str())),
            Drawing::Item(_) | Drawing::Clipped(_) => None,
        })
        .collect()
}

/// A `META_TEXTOUT` of 8-bit text at (10, 10).
pub(crate) fn wmf_text_out(text: &[u8]) -> Vec<u8> {
    let mut bytes = text.to_vec();
    if bytes.len() % 2 == 1 {
        bytes.push(0);
    }
    let mut params = vec![i16::try_from(text.len()).unwrap()];
    params.extend(
        bytes
            .chunks(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]])),
    );
    params.extend([10, 10]);
    wmf_record(0x0521, &params)
}

/// WMF text reads in the code page of its font's character set (MS-WMF 2.3.3.5), and the face
/// name as Latin-1 (MS-WMF 2.2.1.2): the same bytes give Greek, Cyrillic and Western letters.
#[test]
fn decodes_wmf_text_in_the_code_page_of_its_font() {
    let records = [
        wmf_font_in(b"Arial", -10, 0xA1),
        wmf_record(0x012D, &[0]),
        wmf_text_out(&[0xC1, 0xE2]),
        wmf_font_in(b"Arial", -10, 0xCC),
        wmf_record(0x012D, &[1]),
        wmf_text_out(&[0xC1, 0xE2]),
        wmf_font_in(&[b'A', 0x80], -10, 0),
        wmf_record(0x012D, &[2]),
        wmf_text_out(&[0xC1, 0xE2]),
    ];
    let drawings = play_wmf(&wmf(&records), frame()).unwrap();
    assert_eq!(
        texts(&drawings),
        [
            ("\u{0391}\u{03B2}", "Arial"),
            ("\u{0411}\u{0432}", "Arial"),
            ("\u{00C1}\u{00E2}", "A\u{80}"),
        ]
    );
}

#[test]
fn needs_a_wmf_header() {
    assert!(play_wmf(b"not a metafile at all", frame()).is_none());
    // Without a placeable header, the window of the file fills the frame.
    let mut bare: Vec<u8> = [1_u16, 9, 0x300, 0, 0, 1, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    bare.extend(wmf_record(0x020C, &[10, 10]));
    bare.extend(wmf_record(0x041B, &[5, 5, 0, 0]));
    bare.extend(wmf_record(0, &[]));
    let drawings = play_wmf(&bare, frame()).unwrap();
    assert_eq!(first_points(&drawings).get(2), Some(&at(60, 120)));
}

/// The colors of the paths of the drawings, in order.
fn path_colors(drawings: &[Drawing]) -> Vec<Rgb> {
    drawings
        .iter()
        .filter_map(|drawing| match drawing {
            Drawing::Item(Item::Path(path)) => Some(path.color),
            _ => None,
        })
        .collect()
}

#[test]
fn counts_a_save_past_the_limit_without_its_state() {
    use crate::player::MAX_SAVED_STATES;
    // An EMR_CREATEBRUSHINDIRECT of a COLORREF at a place, and its EMR_SELECTOBJECT.
    let brush = |place: i32, color: i32| {
        [
            record(39, &le(&[place, 0, color, 0])),
            record(37, &le(&[place])),
        ]
    };
    let (save, restore) = (record(33, &[]), record(34, &le(&[-1])));
    let rectangle = record(43, &le(&[0, 0, 10, 10]));
    // The stock NULL_PEN, so that each rectangle gives one path, its fill.
    let mut records = vec![record(37, &(0x8000_0000_u32 | 8).to_le_bytes())];
    records.extend(brush(1, 0x0000_00FF));
    records.extend((0..MAX_SAVED_STATES).map(|_| save.clone()));
    records.extend(brush(2, 0x0000_FF00));
    records.push(save);
    records.extend(brush(3, 0x00FF_0000));
    records.extend([restore.clone(), rectangle.clone(), restore, rectangle]);
    let drawings = play(&file(&records), frame()).unwrap();
    // The save past the limit keeps no state, so its restore keeps the blue brush, and the
    // next restore goes back to the last save that kept its state, with the red brush.
    let (red, blue) = (Rgb { r: 255, g: 0, b: 0 }, Rgb { r: 0, g: 0, b: 255 });
    assert_eq!(path_colors(&drawings), [blue, red]);
}

#[test]
fn puts_a_wmf_object_at_the_lowest_free_place() {
    // A META_CREATEBRUSHINDIRECT whose COLORREF has the red and blue of the two values.
    let brush = |red: i16| wmf_record(0x02FC, &[0, red, 0, 0]);
    let select = |place: i16| wmf_record(0x012D, &[place]);
    let delete = |place: i16| wmf_record(0x01F0, &[place]);
    let rectangle = wmf_record(0x041B, &[50, 50, 0, 0]);
    // A null pen at place 0, and brushes at places 1, 2 and 3.
    let mut records = vec![wmf_record(0x02FA, &[5, 0, 0, 0, 0]), select(0)];
    records.extend([brush(1), brush(2), brush(3), delete(2), delete(1)]);
    // Places 1 and 2 are free again, and 4 is the first place that no object took.
    records.extend([brush(4), brush(5), brush(6)]);
    for place in [1, 2, 4, 3] {
        records.extend([select(place), rectangle.clone()]);
    }
    let drawings = play_wmf(&wmf(&records), frame()).unwrap();
    let reds: Vec<u8> = path_colors(&drawings).iter().map(|c| c.r).collect();
    assert_eq!(reds, [4, 5, 6, 3]);
}

/// MS-WMF names a saved state by its number with a positive count of `META_RESTOREDC`: the
/// first save is 1, and restoring it drops it and the saves after it. A count of a save that
/// was not made restores nothing.
#[test]
fn restores_the_wmf_save_that_a_positive_count_names() {
    let brush = |red: i16| wmf_record(0x02FC, &[0, red, 0, 0]);
    let select = |place: i16| wmf_record(0x012D, &[place]);
    let save = wmf_record(0x001E, &[]);
    let restore = |count: i16| wmf_record(0x0127, &[count]);
    let rectangle = wmf_record(0x041B, &[50, 50, 0, 0]);
    // A null pen at place 0, and brushes whose red is 1, 2 and 3 at places 1, 2 and 3.
    let mut records = vec![wmf_record(0x02FA, &[5, 0, 0, 0, 0]), select(0)];
    records.extend([brush(1), brush(2), brush(3)]);
    // Saves 1, 2 and 3 keep the brushes 1, 2 and 3.
    for place in 1..=3 {
        records.extend([select(place), save.clone()]);
    }
    // Save 1 comes back, where going back one save would give brush 3; then save 2 is gone.
    records.extend([restore(1), rectangle.clone(), restore(2), rectangle]);
    let drawings = play_wmf(&wmf(&records), frame()).unwrap();
    let reds: Vec<u8> = path_colors(&drawings).iter().map(|c| c.r).collect();
    assert_eq!(reds, [1, 1]);
}

#[test]
fn creates_objects_on_a_full_wmf_object_table_without_a_scan_for_each() {
    // META_CREATEPALETTE records of 3 words: 65,536 fill every place of the object table, and
    // the 100,000 after them find no place.
    let palette = wmf_record(0x00F7, &[]);
    let records: Vec<Vec<u8>> = (0..65_536 + 100_000).map(|_| palette.clone()).collect();
    let file = wmf(&records);
    crate::player::PLACE_STEPS.with(|steps| steps.set(0));
    assert!(play_wmf(&file, frame()).is_some());
    // Each create record looks at one place. A scan of the table for each would look at about
    // 65,536² / 2 places to fill it.
    let steps = crate::player::PLACE_STEPS.with(std::cell::Cell::get);
    assert!(steps <= records.len(), "{steps} steps");
}

/// Height in half-EMUs of the stroked path produced by a single horizontal line.
pub(crate) fn stroked_line_thickness(drawings: &[Drawing]) -> i64 {
    let [Drawing::Item(Item::Path(path))] = drawings else {
        panic!("expected one stroked path, got {drawings:?}");
    };
    let ys: Vec<i64> = path
        .commands
        .iter()
        .flat_map(PathCommand::points)
        .map(|p| p.y.units())
        .collect();
    ys.iter().copied().max().unwrap() - ys.iter().copied().min().unwrap()
}

#[test]
fn emf_cosmetic_and_sub_hairline_pens_use_scaled_0p14_pt_hairline() {
    // 1-inch (2540 hundredths of a mm) EMF at 96 dpi with a zero-width pen (EMR_CREATEPEN)
    // drawing a horizontal line across the middle.
    let make_emf = |dpi: i32, win_ext: i32, pen_width: i32| {
        let mut hdr = le(&[
            0,
            0,
            dpi,
            dpi, // rclBounds
            0,
            0,
            2540,
            2540, // rclFrame = 1 in x 1 in
            0x464D_4520,
            0x0001_0000,
            0,
            0,
        ]);
        hdr.extend_from_slice(&0_u16.to_le_bytes()); // handles (patched below)
        hdr.extend_from_slice(&0_u16.to_le_bytes());
        hdr.extend_from_slice(&le(&[0, 0, 0, dpi * 10, dpi * 10, 254, 254]));
        let mut recs = vec![
            record(17, &le(&[8])),                        // EMR_SETMAPMODE MM_ANISOTROPIC
            record(9, &le(&[win_ext, win_ext])),          // EMR_SETWINDOWEXTEX
            record(11, &le(&[dpi, dpi])),                 // EMR_SETVIEWPORTEXTEX
            record(38, &le(&[1, 0, pen_width, 0, 0])),    // EMR_CREATEPEN PS_SOLID black
            record(37, &le(&[1])),                        // EMR_SELECTOBJECT
            record(27, &le(&[win_ext / 4, win_ext / 2])), // EMR_MOVETOEX
            record(54, &le(&[(win_ext * 3) / 4, win_ext / 2])), // EMR_LINETO
            record(14, &le(&[0, 16, 20])),                // EMR_EOF
        ];
        let mut out = Vec::new();
        out.extend_from_slice(&record(1, &hdr));
        for rec in recs.drain(..) {
            out.extend_from_slice(&rec);
        }
        out
    };
    let inch = Length::from_units(Length::UNITS_PER_INCH);
    let one_in = Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: inch,
        height: inch,
    };
    let two_in = Frame {
        width: Length::from_units(Length::UNITS_PER_INCH * 2),
        height: Length::from_units(Length::UNITS_PER_INCH * 2),
        ..one_in
    };
    // 0.14 pt = 3,556 half-EMUs at 1x, 7,112 at 2x, regardless of reference DPI or window extent.
    assert_eq!(
        stroked_line_thickness(&play(&make_emf(96, 96, 0), one_in).unwrap()),
        3_556
    );
    assert_eq!(
        stroked_line_thickness(&play(&make_emf(600, 600, 0), one_in).unwrap()),
        3_556
    );
    assert_eq!(
        stroked_line_thickness(&play(&make_emf(96, 96, 0), two_in).unwrap()),
        7_112
    );
    // Thin non-zero pen (1 / 2880 in = 0.025 pt < 0.14 pt) clamps to 0.14 pt hairline.
    assert_eq!(
        stroked_line_thickness(&play(&make_emf(96, 2880, 1), one_in).unwrap()),
        3_556
    );
}

#[test]
fn inclusive_plain_span_adds_one_device_pixel_only_for_plain_gdi() {
    let rect = record(codes::EMR_RECTANGLE, &le(&[50, 50, 100, 100]));
    let brush = record(codes::EMR_CREATEBRUSHINDIRECT, &le(&[1, 0, 0, 0]));
    let select_brush = record(codes::EMR_SELECTOBJECT, &le(&[1]));
    let null_pen = record(
        codes::EMR_SELECTOBJECT,
        &le(&[0x8000_0008u32.cast_signed()]),
    );
    let base_recs = vec![brush, select_brush, null_pen, rect];

    let first_x = |emf_bytes: &[u8], span: crate::FrameSpan| -> i64 {
        let drawings = crate::play_with_span(emf_bytes, frame(), span)
            .unwrap()
            .value;
        for d in drawings {
            if let Drawing::Item(Item::Path(path)) = d
                && let Some(PathCommand::MoveTo(p)) = path.commands.first()
            {
                return p.x.units();
            }
        }
        panic!("expected filled rectangle path");
    };

    // Frame is 100x100 device pixels mapped into 100x200 pt starting at x=10 pt.
    // Under FrameSpan::Frame, x=50 maps to 10 + 50 = 60 pt.
    // Under FrameSpan::InclusivePlain, x=50 maps to 10 + 50 * 100 / 101 = 59.505 pt.
    let plain = file(&base_recs);
    let x_frame = first_x(&plain, crate::FrameSpan::Frame);
    let x_inc = first_x(&plain, crate::FrameSpan::InclusivePlain);
    assert_eq!(x_frame, pt(60).units());
    assert!(x_inc < x_frame - 10_000);

    // Adding a non-EMF+ comment keeps InclusivePlain active.
    let mut other_comment = base_recs.clone();
    let mut comment_data = le(&[4]);
    comment_data.extend_from_slice(b"TEST");
    other_comment.push(record(codes::EMR_COMMENT, &comment_data));
    assert_eq!(
        first_x(&file(&other_comment), crate::FrameSpan::InclusivePlain),
        x_inc
    );

    // Adding an EMF+ comment falls back to FrameSpan::WholePixels: on this frame of whole
    // pixels, the span alone.
    let mut emfplus = base_recs.clone();
    let mut plus_data = le(&[4]);
    plus_data.extend_from_slice(b"EMF+");
    emfplus.push(record(codes::EMR_COMMENT, &plus_data));
    assert_eq!(
        first_x(&file(&emfplus), crate::FrameSpan::InclusivePlain),
        x_frame
    );

    // Adding EMR_CREATEPALETTE or EMR_REALIZEPALETTE falls back to FrameSpan::WholePixels.
    let mut with_pal = base_recs.clone();
    with_pal.push(record(codes::EMR_REALIZEPALETTE, &[]));
    assert_eq!(
        first_x(&file(&with_pal), crate::FrameSpan::InclusivePlain),
        x_frame
    );

    // Adding a text record falls back to FrameSpan::WholePixels.
    let mut with_text = base_recs;
    with_text.push(record(codes::EMR_EXTTEXTOUTW, &le(&[0; 16])));
    assert_eq!(
        first_x(&file(&with_text), crate::FrameSpan::InclusivePlain),
        x_frame
    );
}

/// A file of a header whose frame is `right` by `bottom` hundredths of a millimeter on a device
/// of 10 pixels per millimeter, and the records.
fn file_with_frame(right: i32, bottom: i32, records: &[Vec<u8>]) -> Vec<u8> {
    let mut fields = le(&[0, 0, 99, 99, 0, 0, right, bottom]);
    fields.extend_from_slice(&0x464D_4520_u32.to_le_bytes());
    fields.extend(le(&[0x10000, 0, 0]));
    fields.extend_from_slice(&[0; 4]);
    fields.extend(le(&[0, 0, 0, 100, 100, 10, 10]));
    let mut out = record(1, &fields);
    for r in records {
        out.extend_from_slice(r);
    }
    out.extend(record(14, &le(&[0, 0, 0])));
    out
}

/// The records of a filled rectangle from device pixel 50 to 100 on both axes.
fn rectangle_records() -> Vec<Vec<u8>> {
    vec![
        record(codes::EMR_CREATEBRUSHINDIRECT, &le(&[1, 0, 0, 0])),
        record(codes::EMR_SELECTOBJECT, &le(&[1])),
        record(codes::EMR_RECTANGLE, &le(&[50, 50, 100, 100])),
    ]
}

/// The place in points of the corner of the first filled path that `file` draws with `span`.
fn corner(file: &[u8], span: crate::FrameSpan) -> (f64, f64) {
    let drawings = crate::play_with_span(file, frame(), span).unwrap().value;
    for d in drawings {
        if let Drawing::Item(Item::Path(path)) = d
            && let Some(PathCommand::MoveTo(p)) = path.commands.first()
        {
            return (p.x.points_f64(), p.y.points_f64());
        }
    }
    panic!("expected filled rectangle path");
}

/// An EMF+ comment record holding the EMF+ records `plus`, each a type, its flags and its data.
fn plus_comment(plus: &[(u16, u16, &[u8])]) -> Vec<u8> {
    let mut payload = b"EMF+".to_vec();
    for (kind, flags, data) in plus {
        payload.extend_from_slice(&kind.to_le_bytes());
        payload.extend_from_slice(&flags.to_le_bytes());
        payload.extend_from_slice(&u32::try_from(12 + data.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(data);
    }
    let mut fields = le(&[i32::try_from(payload.len()).unwrap()]);
    fields.extend(payload);
    record(codes::EMR_COMMENT, &fields)
}

#[test]
fn whole_pixels_put_the_span_on_its_nearest_whole_pixels_and_one_of_a_box_of_the_span_and_one() {
    let records = rectangle_records();
    // The frame of 100 by 200 pt at (10 pt, 20 pt) holds a span f that fills n + 1 pixels of
    // f + 1: device pixel 50 lies at 50 (n + 1) / (f (f + 1)) of the box.
    let place =
        |origin: f64, size: f64, f: f64, n: f64| origin + 50.0 * size * (n + 1.0) / (f * (f + 1.0));
    let close = |(x, y): (f64, f64), (ex, ey): (f64, f64)| {
        assert!(
            (x - ex).abs() < 1e-4 && (y - ey).abs() < 1e-4,
            "{x} {y} against {ex} {ey}"
        );
    };
    // 100.5 by 100.6 pixels: the half rounds down to 100, and 100.6 rounds up to 101.
    let fraction = file_with_frame(1005, 1006, &records);
    close(
        corner(&fraction, crate::FrameSpan::WholePixels),
        (
            place(10.0, 100.0, 100.5, 100.0),
            place(20.0, 200.0, 100.6, 101.0),
        ),
    );
    // The span alone puts device pixel 50 at 50 / f of the box.
    close(
        corner(&fraction, crate::FrameSpan::Frame),
        (10.0 + 50.0 * 100.0 / 100.5, 20.0 + 50.0 * 200.0 / 100.6),
    );
    // A frame of whole pixels keeps the span alone.
    let whole = file_with_frame(1000, 1000, &records);
    assert_eq!(
        corner(&whole, crate::FrameSpan::WholePixels),
        corner(&whole, crate::FrameSpan::Frame)
    );
    // A file with text on the plain path takes the whole pixels.
    let mut with_text = records;
    with_text.push(record(codes::EMR_EXTTEXTOUTW, &le(&[0; 16])));
    let text = file_with_frame(1005, 1006, &with_text);
    assert_eq!(
        corner(&text, crate::FrameSpan::InclusivePlain),
        corner(&text, crate::FrameSpan::WholePixels)
    );
}

#[test]
fn gdi_records_that_stand_in_for_drawing_emf_plus_records_keep_the_span_alone() {
    // An EMF+ `FillRects` record of one rectangle of a solid color, and a `GetDC` record. The
    // files hold no EMF+ header, so the EMF+ player does not take them.
    let mut fill = le(&[0xFF00_8000_u32.cast_signed(), 1]);
    for side in [0.0_f32, 0.0, 4.0, 4.0] {
        fill.extend_from_slice(&side.to_le_bytes());
    }
    let fill_rects = (0x400A, 0x8000, fill.as_slice());
    let get_dc = (0x4004, 0, [].as_slice());
    let with = |plus: &[(u16, u16, &[u8])]| {
        let mut out = vec![plus_comment(plus)];
        out.extend(rectangle_records());
        file_with_frame(1005, 1006, &out)
    };
    let whole = corner(
        &file_with_frame(1005, 1006, &rectangle_records()),
        crate::FrameSpan::WholePixels,
    );
    // The GDI records after EMF+ records that draw stand in for them: the span alone.
    let standing_in = with(&[fill_rects]);
    for span in [
        crate::FrameSpan::WholePixels,
        crate::FrameSpan::InclusivePlain,
    ] {
        assert_eq!(
            corner(&standing_in, span),
            corner(&standing_in, crate::FrameSpan::Frame)
        );
    }
    assert_ne!(corner(&standing_in, crate::FrameSpan::Frame), whole);
    // The same GDI records in the section of a GetDC record: the whole pixels.
    let section = with(&[fill_rects, get_dc]);
    assert_eq!(corner(&section, crate::FrameSpan::WholePixels), whole);
    assert_eq!(corner(&section, crate::FrameSpan::InclusivePlain), whole);
    // EMF+ records that draw nothing: the whole pixels.
    let state = with(&[get_dc]);
    assert_eq!(corner(&state, crate::FrameSpan::WholePixels), whole);
}

#[test]
fn emf_solid_line_honors_endcap_flat_round_and_square() {
    let measure = |cap_flag: u32| -> (i64, i64, bool) {
        let style = (codes::PS_GEOMETRIC | cap_flag).cast_signed();
        // EMR_EXTCREATEPEN: ihPen(1), offBmi(0), cbBmi(0), offBits(0), cbBits(0),
        // style, width(10), brushStyle(0=BS_SOLID), color(0), hatch(0), numEntries(0).
        let recs = vec![
            record(
                codes::EMR_EXTCREATEPEN,
                &le(&[1, 0, 0, 0, 0, style, 10, 0, 0, 0, 0]),
            ),
            record(codes::EMR_SELECTOBJECT, &le(&[1])),
            record(codes::EMR_MOVETOEX, &le(&[20, 50])),
            record(codes::EMR_LINETO, &le(&[80, 50])),
        ];
        let bytes = file(&recs);
        let box_100 = Frame {
            x: Length::ZERO,
            y: Length::ZERO,
            width: pt(100),
            height: pt(100),
        };
        let drawings = play(&bytes, box_100).unwrap();
        let mut min_x = i64::MAX;
        let mut max_x = i64::MIN;
        let mut has_curve = false;
        for d in drawings {
            if let Drawing::Item(Item::Path(path)) = d {
                for cmd in path.commands {
                    match cmd {
                        PathCommand::MoveTo(p) | PathCommand::LineTo(p) => {
                            min_x = min_x.min(p.x.units());
                            max_x = max_x.max(p.x.units());
                        }
                        PathCommand::CubicTo(a, b, c) => {
                            has_curve = true;
                            for p in [a, b, c] {
                                min_x = min_x.min(p.x.units());
                                max_x = max_x.max(p.x.units());
                            }
                        }
                        PathCommand::QuadTo(a, b) => {
                            has_curve = true;
                            for p in [a, b] {
                                min_x = min_x.min(p.x.units());
                                max_x = max_x.max(p.x.units());
                            }
                        }
                        PathCommand::Close => {}
                    }
                }
            }
        }
        (min_x, max_x, has_curve)
    };

    let (flat_min, flat_max, flat_curve) = measure(codes::PS_ENDCAP_FLAT);
    let (round_min, round_max, round_curve) = measure(0);
    let (sq_min, sq_max, sq_curve) = measure(codes::PS_ENDCAP_SQUARE);

    // Line spans x=20..80 with stroke width 10 (half=5).
    assert_eq!((flat_min, flat_max), (pt(20).units(), pt(80).units()));
    assert!(!flat_curve);
    assert_eq!((round_min, round_max), (pt(15).units(), pt(85).units()));
    assert!(round_curve);
    assert_eq!((sq_min, sq_max), (pt(15).units(), pt(85).units()));
    assert!(!sq_curve);
}

/// The top of the ink of what `records` draw with pen 1 on a frame of 100 pt, where a device
/// pixel is 1 pt, in points.
fn top_of_stroke(pen: Vec<u8>, figure: Vec<u8>) -> f64 {
    let bytes = file(&[pen, record(codes::EMR_SELECTOBJECT, &le(&[1])), figure]);
    let box_100 = Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: pt(100),
        height: pt(100),
    };
    let mut top = i64::MAX;
    for drawing in play(&bytes, box_100).unwrap() {
        if let Drawing::Item(Item::Path(path)) = drawing {
            for command in path.commands {
                let points = match command {
                    PathCommand::MoveTo(p) | PathCommand::LineTo(p) => vec![p],
                    PathCommand::CubicTo(a, b, c) => vec![a, b, c],
                    PathCommand::QuadTo(a, b) => vec![a, b],
                    PathCommand::Close => vec![],
                };
                top = points.iter().map(|p| p.y.units()).fold(top, i64::min);
            }
        }
    }
    crate::map::units_f64(Length::from_units(top)) / crate::map::units_f64(pt(1))
}

/// A polyline or polygon record of `kind` through `points` in device pixels.
fn poly_record(kind: u32, points: &[(i32, i32)]) -> Vec<u8> {
    let mut fields = vec![0, 0, 100, 100, i32::try_from(points.len()).unwrap()];
    fields.extend(points.iter().flat_map(|&(x, y)| [x, y]));
    record(kind, &le(&fields))
}

#[test]
fn emf_strokes_join_each_corner_by_the_pen_and_cut_a_long_miter() {
    // An extended pen of flat ends and the join of `join`, `width` pixels wide.
    let ext = |join: u32, width: i32| {
        let style = (codes::PS_GEOMETRIC | codes::PS_ENDCAP_FLAT | join).cast_signed();
        record(
            codes::EMR_EXTCREATEPEN,
            &le(&[1, 0, 0, 0, 0, style, width, 0, 0, 0, 0]),
        )
    };
    let plain = record(codes::EMR_CREATEPEN, &le(&[1, 0, 10, 0, 0]));
    // A corner of 90 degrees at (50, 30) whose outer bisector points up the page.
    let corner = [(20, 60), (50, 30), (80, 60)];
    let open = || poly_record(codes::EMR_POLYLINE, &corner);
    let near = |measured: f64, expected: f64| (measured - expected).abs() < 0.001;
    let half_diagonal = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    // A miter reaches the half width over sin 45 degrees past the corner, a bevel the half width
    // times sin 45 degrees, and a round join the half width.
    let miter = top_of_stroke(ext(codes::PS_JOIN_MITER, 10), open());
    assert!(
        near(miter, 30.0 - 5.0 / std::f64::consts::FRAC_1_SQRT_2),
        "{miter}"
    );
    let bevel = top_of_stroke(ext(codes::PS_JOIN_BEVEL, 10), open());
    assert!(near(bevel, 30.0 - half_diagonal), "{bevel}");
    let round = top_of_stroke(ext(0, 10), open());
    assert!(near(round, 25.0), "{round}");
    // A pen that states no join draws miters, also at the closing corner of a polygon.
    assert!(near(top_of_stroke(plain.clone(), open()), miter));
    let closed = poly_record(codes::EMR_POLYGON, &[(50, 30), (80, 60), (20, 60)]);
    assert!(near(top_of_stroke(plain, closed), miter));
    // A miter of a corner of 3.8 degrees would reach 30 half widths; it is cut at 10.
    let sharp = poly_record(codes::EMR_POLYLINE, &[(48, 90), (50, 30), (52, 90)]);
    let cut = top_of_stroke(ext(codes::PS_JOIN_MITER, 4), sharp);
    assert!(near(cut, 10.0), "{cut}");
}

/// The `(left, top, right, bottom)` bounds in points of the first path drawn by `records` in a
/// 100 by 100 pt box on a 100 by 100 pixel device (1 device pixel = 1 pt) under `span`.
fn stroke_box(records: &[Vec<u8>], span: crate::FrameSpan) -> Option<(f64, f64, f64, f64)> {
    let bytes = file_with_frame(1000, 1000, records);
    let box_100 = Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: pt(100),
        height: pt(100),
    };
    let drawings = crate::play_with_span(&bytes, box_100, span)?.value;
    let path = drawings.into_iter().find_map(|d| match d {
        Drawing::Item(Item::Path(p)) => Some(p),
        _ => None,
    })?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for cmd in path.commands {
        let pts = match cmd {
            PathCommand::MoveTo(p) | PathCommand::LineTo(p) => vec![p],
            PathCommand::CubicTo(a, b, c) => vec![a, b, c],
            PathCommand::QuadTo(a, b) => vec![a, b],
            PathCommand::Close => vec![],
        };
        for p in pts {
            min_x = min_x.min(p.x.units());
            min_y = min_y.min(p.y.units());
            max_x = max_x.max(p.x.units());
            max_y = max_y.max(p.y.units());
        }
    }
    let to_pt =
        |u: i64| crate::map::units_f64(Length::from_units(u)) / crate::map::units_f64(pt(1));
    Some((to_pt(min_x), to_pt(min_y), to_pt(max_x), to_pt(max_y)))
}

fn assert_box_close(got: (f64, f64, f64, f64), exp: (f64, f64, f64, f64)) {
    assert!(
        (got.0 - exp.0).abs() < 0.01
            && (got.1 - exp.1).abs() < 0.01
            && (got.2 - exp.2).abs() < 0.01
            && (got.3 - exp.3).abs() < 0.01,
        "got {got:?}, expected {exp:?}"
    );
}

fn line_to_records(a: (i32, i32), b: (i32, i32)) -> Vec<Vec<u8>> {
    vec![
        record(codes::EMR_MOVETOEX, &le(&[a.0, a.1])),
        record(codes::EMR_LINETO, &le(&[b.0, b.1])),
    ]
}

fn create_pen_records(width: i32) -> Vec<Vec<u8>> {
    vec![
        record(codes::EMR_CREATEPEN, &le(&[1, 0, width, 0, 0])),
        record(codes::EMR_SELECTOBJECT, &le(&[1])),
    ]
}

#[test]
fn direct_gdi_emf_draws_basic_thin_open_lines_over_pixel_centers() {
    // CreatePen(0), CreatePen(1), and stock BLACK_PEN all draw [6, 26) x [8, 9] under WholePixels.
    for pen in [create_pen_records(0), create_pen_records(1), Vec::new()] {
        let mut recs = pen;
        recs.extend(line_to_records((6, 8), (26, 8)));
        assert_box_close(
            stroke_box(&recs, crate::FrameSpan::WholePixels).unwrap(),
            (6.0, 8.0, 26.0, 9.0),
        );
    }

    // 1-step LineTo((6, 14) -> (7, 14)) collapses to a 1x1 square dot [6, 7] x [14, 15].
    let mut one_step = create_pen_records(1);
    one_step.extend(line_to_records((6, 14), (7, 14)));
    assert_box_close(
        stroke_box(&one_step, crate::FrameSpan::WholePixels).unwrap(),
        (6.0, 14.0, 7.0, 15.0),
    );

    // Reverse LineTo((26, 20) -> (6, 20)) excludes pixel 6 and covers [7, 27] x [20, 21].
    let mut reverse = create_pen_records(1);
    reverse.extend(line_to_records((26, 20), (6, 20)));
    assert_box_close(
        stroke_box(&reverse, crate::FrameSpan::WholePixels).unwrap(),
        (7.0, 20.0, 27.0, 21.0),
    );

    // Polyline keeps flat ends at pixel centers without last-pixel exclusion: [6.5, 26.5] x [20, 21].
    let mut poly = create_pen_records(1);
    poly.push(poly_record(codes::EMR_POLYLINE, &[(6, 20), (26, 20)]));
    assert_box_close(
        stroke_box(&poly, crate::FrameSpan::WholePixels).unwrap(),
        (6.5, 20.0, 26.5, 21.0),
    );

    // Under MM_ANISOTROPIC 0.5x (win 200x200 -> vp 100x100), CreatePen(1) still draws pixel lines
    // with width 0.5 device pixels and stops 1 logical unit (0.5 px) before end:
    // start center (6.5, 8.5) - half 0.25 = 6.25; end center (26.0, 8.5) + half 0.25 = 26.25.
    let mut aniso_half = vec![
        record(
            codes::EMR_SETMAPMODE,
            &le(&[codes::MM_ANISOTROPIC.cast_signed()]),
        ),
        record(codes::EMR_SETWINDOWEXTEX, &le(&[200, 200])),
        record(codes::EMR_SETVIEWPORTEXTEX, &le(&[100, 100])),
    ];
    aniso_half.extend(create_pen_records(1));
    aniso_half.extend(line_to_records((12, 16), (52, 16)));
    assert_box_close(
        stroke_box(&aniso_half, crate::FrameSpan::WholePixels).unwrap(),
        (6.25, 8.25, 26.25, 8.75),
    );
}

#[test]
fn direct_gdi_emf_skips_pixel_lines_for_thick_extended_and_path_strokes() {
    // CreatePen(2) does NOT draw pixel lines: flat ends at (6, 8)..(26, 8), width 2 -> [6, 26] x [7, 9].
    let mut w2 = create_pen_records(2);
    w2.extend(line_to_records((6, 8), (26, 8)));
    assert_box_close(
        stroke_box(&w2, crate::FrameSpan::WholePixels).unwrap(),
        (6.0, 7.0, 26.0, 9.0),
    );

    // ExtCreatePen(PS_GEOMETRIC, w=1, FLAT) does NOT draw pixel lines: [6, 26] x [7.5, 8.5].
    let style = (codes::PS_GEOMETRIC | codes::PS_ENDCAP_FLAT).cast_signed();
    let mut geom = vec![
        record(
            codes::EMR_EXTCREATEPEN,
            &le(&[1, 0, 0, 0, 0, style, 1, 0, 0, 0, 0]),
        ),
        record(codes::EMR_SELECTOBJECT, &le(&[1])),
    ];
    geom.extend(line_to_records((6, 8), (26, 8)));
    assert_box_close(
        stroke_box(&geom, crate::FrameSpan::WholePixels).unwrap(),
        (6.0, 7.5, 26.0, 8.5),
    );

    // ExtCreatePen(PS_COSMETIC, w=1) does NOT draw pixel lines and uses flat ends + 0.14 pt hairline.
    let mut cosm = vec![
        record(
            codes::EMR_EXTCREATEPEN,
            &le(&[1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]),
        ),
        record(codes::EMR_SELECTOBJECT, &le(&[1])),
    ];
    cosm.extend(line_to_records((6, 8), (26, 8)));
    let cosm_box = stroke_box(&cosm, crate::FrameSpan::WholePixels).unwrap();
    assert!((cosm_box.0 - 6.0).abs() < 0.01 && (cosm_box.2 - 26.0).abs() < 0.01);
    assert!(
        (cosm_box.3 - cosm_box.1) < 0.5,
        "expected hairline, got {cosm_box:?}"
    );

    // BeginPath / LineTo / StrokePath with CreatePen(1) does NOT shift to pixel centers.
    let mut path = create_pen_records(1);
    path.push(record(codes::EMR_BEGINPATH, &[]));
    path.extend(line_to_records((6, 8), (26, 8)));
    path.push(record(codes::EMR_ENDPATH, &[]));
    path.push(record(codes::EMR_STROKEPATH, &le(&[0, 0, 100, 100])));
    assert_box_close(
        stroke_box(&path, crate::FrameSpan::WholePixels).unwrap(),
        (6.0, 7.5, 26.0, 8.5),
    );

    // Under FrameSpan::Frame, CreatePen(1) keeps round caps at (6, 8)..(26, 8).
    let mut frame_line = create_pen_records(1);
    frame_line.extend(line_to_records((6, 8), (26, 8)));
    assert_box_close(
        stroke_box(&frame_line, crate::FrameSpan::Frame).unwrap(),
        (5.5, 7.5, 26.5, 8.5),
    );
}

#[test]
fn direct_gdi_emf_ta_center_truncates_half_logical_advance() {
    let make_text = |adv: i32| {
        let mut body = le(&[
            0, 0, 100, 100, // bounds
            1,   // GM_COMPATIBLE
            100, 100, // exScale, eyScale (unused)
            50, 50, // reference point
            1,  // nChars
            76, // offString (header 8 + 68)
            0,  // fOptions
            0, 0, 0, 0,  // rcl
            80, // offDx (76 + 2 bytes UTF-16 + 2 pad)
        ]);
        body.extend_from_slice(&(u16::from(b'7')).to_le_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(&adv.to_le_bytes());
        record(codes::EMR_EXTTEXTOUTW, &body)
    };
    let run = |adv: i32, span: crate::FrameSpan| -> f64 {
        let mut font_fields = vec![1, -12, 0, 0, 0, 0, 400];
        let mut font = le(&font_fields);
        font.extend_from_slice(&[0; 8]);
        let mut face = [0u16; 32];
        for (i, ch) in "Arial".encode_utf16().enumerate() {
            face[i] = ch;
        }
        for u in face {
            font.extend_from_slice(&u.to_le_bytes());
        }
        font.extend_from_slice(&[0; 256]);
        let _ = &mut font_fields;
        let recs = vec![
            record(codes::EMR_EXTCREATEFONTINDIRECTW, &font),
            record(codes::EMR_SELECTOBJECT, &le(&[1])),
            record(
                codes::EMR_SETTEXTALIGN,
                &le(&[(codes::TA_CENTER | codes::TA_BASELINE).cast_signed()]),
            ),
            make_text(adv),
        ];
        let bytes = file_with_frame(1000, 1000, &recs);
        let box_100 = Frame {
            x: Length::ZERO,
            y: Length::ZERO,
            width: pt(100),
            height: pt(100),
        };
        let drawings = crate::play_with_span(&bytes, box_100, span).unwrap().value;
        let t = drawings
            .into_iter()
            .find_map(|d| match d {
                Drawing::Text(t) => Some(t),
                _ => None,
            })
            .unwrap();
        crate::map::units_f64(Length::from_units(t.x)) / crate::map::units_f64(pt(1))
    };

    // Odd logical advance 7: Direct GDI adds +0.5 so downstream `x - 7/2` lands at `50 - 3 = 47`.
    assert!((run(7, crate::FrameSpan::WholePixels) - 50.5).abs() < 0.001);
    // Even logical advance 8: no half-unit adjustment (`50 - 4 = 46`).
    assert!((run(8, crate::FrameSpan::WholePixels) - 50.0).abs() < 0.001);
    // FrameSpan::Frame leaves the reference point unadjusted.
    assert!((run(7, crate::FrameSpan::Frame) - 50.0).abs() < 0.001);
}

/// Width and height in points of every filled path item in `drawings`.
pub(crate) fn path_boxes_pt(drawings: &[Drawing]) -> Vec<(f64, f64)> {
    drawings
        .iter()
        .filter_map(|d| match d {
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
                let dx = crate::map::units_f64(Length::from_units(
                    *xs.iter().max()? - *xs.iter().min()?,
                )) / 25_400.0;
                let dy = crate::map::units_f64(Length::from_units(
                    *ys.iter().max()? - *ys.iter().min()?,
                )) / 25_400.0;
                Some((dx, dy))
            }
            _ => None,
        })
        .collect()
}

/// Plain EMF strokes stretch anisotropically with `(frame.height / nat_h) / (frame.width / nat_w)`,
/// and keep the Form-space X scale even when a world transform rotates the figure by 90 degrees.
#[test]
fn emf_strokes_stretch_anisotropically_and_preserve_form_scale_under_world_rotation() {
    let make = |rotate_90: bool| {
        let mut hdr = le(&[
            0,
            0,
            192,
            192, // rclBounds (2 in at 96 dpi)
            0,
            0,
            5080,
            5080, // rclFrame = 2 in x 2 in (144 x 144 pt)
            0x464D_4520,
            0x0001_0000,
            0,
            0,
        ]);
        hdr.extend_from_slice(&2_u16.to_le_bytes());
        hdr.extend_from_slice(&0_u16.to_le_bytes());
        hdr.extend_from_slice(&le(&[0, 0, 0, 960, 960, 254, 254]));
        let mut recs = vec![
            record(17, &le(&[8])),              // MM_ANISOTROPIC
            record(9, &le(&[1000, 1000])),      // SetWindowExtEx
            record(11, &le(&[192, 192])),       // SetViewportExtEx
            record(38, &le(&[1, 0, 20, 0, 0])), // CreatePen w=20
            record(37, &le(&[1])),              // SelectObject
        ];
        if rotate_90 {
            let mut xf = Vec::new();
            for f in [0.0_f32, 1.0, -1.0, 0.0, 1000.0, 0.0] {
                xf.extend_from_slice(&f.to_le_bytes());
            }
            recs.push(record(codes::EMR_SETWORLDTRANSFORM, &xf));
        }
        // Horizontal logical line (becomes vertical on page when rotated 90 deg)
        recs.push(record(27, &le(&[100, 500])));
        recs.push(record(54, &le(&[900, 500])));
        // Vertical logical line (becomes horizontal on page when rotated 90 deg)
        recs.push(record(27, &le(&[500, 100])));
        recs.push(record(54, &le(&[500, 900])));
        recs.push(record(14, &le(&[0, 16, 20])));
        let mut out = record(1, &hdr);
        for rec in recs {
            out.extend_from_slice(&rec);
        }
        out
    };
    let box_144x288 = Frame {
        x: Length::ZERO,
        y: Length::ZERO,
        width: pt(144),
        height: pt(288),
    };
    let boxes = |rotate_90: bool| path_boxes_pt(&play(&make(rotate_90), box_144x288).unwrap());

    // Unrotated: 1st line is horizontal (dy = 5.76 pt), 2nd line is vertical (dx = 2.88 pt).
    let unrot = boxes(false);
    assert!(
        (unrot[0].1 - 5.76).abs() < 0.01 && (unrot[1].0 - 2.88).abs() < 0.01,
        "{unrot:?}"
    );

    // Rotated 90 deg: 1st line is now vertical on page (dx = 2.88 pt), 2nd is horizontal (dy = 5.76 pt).
    // Without dividing y by stretch in `iso.scale_x()`, both would double to 5.76 / 11.52 pt!
    let rot = boxes(true);
    assert!(
        (rot[0].0 - 2.88).abs() < 0.01 && (rot[1].1 - 5.76).abs() < 0.01,
        "{rot:?}"
    );
}
