use std::sync::Arc;

use f_office_jpeg::{Samples, coefficients, decode, encode};
use f_office_paint::{
    AlphaMix, ColorEffectsOrder, DisplayList, Image, ImageFault, ImageFormat, ImageItem, Item,
    LinearLimit, MAX_DECODED_BYTES, MAX_DECODED_BYTES_TO_WRITE_AGAIN, Opacity, Orientation, Page,
    PaletteClass, PictureCrop, Resampler, decode_file, testing::zero_png,
};

use super::{
    Resampling, Rewriting, cut, divided_by_alpha, edges_of, png_again, premultiplied,
    weighted_level,
};
use crate::{Length, Warning, Warnings};
use f_office_paint::image_header::{jpeg_header, png_header};

/// The filter's limit of a new writer, 2^17 source pixels.
const COUNT: LinearLimit = LinearLimit::Pixels(std::num::NonZeroU32::new(1 << 17).unwrap());

/// Writes the pictures again, without the warnings, for the tests that do not read them.
fn write_pictures_again(list: DisplayList, rewriting: Rewriting) -> DisplayList {
    super::write_pictures_again(list, rewriting, &mut Warnings::new())
}

/// The writer of JPEG files at quality 75, which keeps every picture's pixels, and its
/// warnings.
fn write_jpegs_again(list: DisplayList, quality: u8) -> (DisplayList, Warnings) {
    let quality = f_office_paint::JpegQuality::new(quality).unwrap();
    let mut warnings = Warnings::new();
    let list = super::write_pictures_again(
        list,
        rewriting(Some(quality), &|_, _, _| None),
        &mut warnings,
    );
    (list, warnings)
}

/// A writer that writes JPEG files at `quality`, crops no picture and resamples by
/// `resampling`.
fn rewriting(quality: Option<f_office_paint::JpegQuality>, resampling: Resampling) -> Rewriting {
    Rewriting {
        quality,
        jpeg_share: None,
        jpeg_sample: None,
        crop: PictureCrop::WholeFileUnderClip,
        alpha_mix: AlphaMix::Plain,
        color_effects: ColorEffectsOrder::AfterResampling,
        resampling,
    }
}

/// A page item that shows an image file.
fn picture(data: &Arc<[u8]>) -> Item {
    Item::Image(ImageItem {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::ZERO,
        height: Length::ZERO,
        clip: None,
        turn: None,
        image: Image::new(Arc::clone(data)),
    })
}

/// A page of `items`.
fn page(items: Vec<Item>) -> Page {
    Page::new(Length::ZERO, Length::ZERO, Orientation::Portrait, items)
}

/// The file of each picture of a page, in order.
fn files(page: &Page) -> Vec<Arc<[u8]>> {
    page.items()
        .iter()
        .filter_map(|item| match item {
            Item::Image(image) => image.image.load_bytes(),
            _ => None,
        })
        .collect()
}

#[test]
fn writes_each_jpeg_file_again_once_and_keeps_other_files() {
    let pixels = (0..24 * 16 * 3)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let fine: Arc<[u8]> = encode(&Samples::rgb((24, 16), pixels).unwrap(), 95)
        .unwrap()
        .into();
    let png: Arc<[u8]> = b"\x89PNG\r\n\x1a\n not read".as_slice().into();
    let broken: Arc<[u8]> = b"\xff\xd8\xff\xe0 cut short".as_slice().into();
    let group = Item::Group(f_office_paint::Group::new(vec![picture(&fine)]));
    let list = DisplayList::new(vec![
        page(vec![picture(&fine), picture(&png), picture(&broken), group]),
        page(vec![picture(&fine)]),
    ]);
    let (list, warnings) = write_jpegs_again(list, 75);
    // The JPEG file that does not decode keeps its file, with a warning.
    let format = ImageFormat::Jpeg;
    assert_eq!(
        warnings.into_iter().collect::<Vec<_>>(),
        [(Warning::PictureNotWrittenAgain { format }, 1)]
    );
    let first = files(&list.pages()[0]);
    let again = &first[0];
    // The quality-75 luma table starts with 8, and quality 95 with 2.
    assert_eq!(
        coefficients(again, MAX_DECODED_BYTES).unwrap()[0].table[0],
        8
    );
    assert_eq!(
        coefficients(&fine, MAX_DECODED_BYTES).unwrap()[0].table[0],
        2
    );
    assert!(Arc::ptr_eq(again, &files(&list.pages()[1])[0]));
    assert!(Arc::ptr_eq(&first[1], &png) && Arc::ptr_eq(&first[2], &broken));
    let Item::Group(group) = &list.pages()[0].items()[3] else {
        panic!("the group stays a group");
    };
    assert_eq!(group.items, vec![picture(&fine)]);
}

#[test]
fn writes_a_picture_in_a_group_of_the_page_as_the_page_s_own() {
    // A clip of the page that cuts a picture gives it no space of its own: the writer writes
    // its JPEG file again as it writes one on the page, and keeps the group and its clip.
    let fine = jpeg_file();
    let clip = f_office_paint::GroupClip::rect(
        Length::ZERO,
        Length::ZERO,
        Length::from_units(100),
        Length::from_units(50),
    );
    let group = f_office_paint::Group::of_page(vec![picture(&fine)], clip.clone());
    let (list, _) = write_jpegs_again(DisplayList::new(vec![page(vec![Item::Group(group)])]), 75);
    let Item::Group(group) = &list.pages()[0].items()[0] else {
        panic!("the group stays a group");
    };
    assert_eq!(
        (group.clip.as_ref(), group.places),
        (Some(&clip), f_office_paint::GroupPlaces::Page)
    );
    let [Item::Image(image)] = group.items.as_slice() else {
        panic!("the group holds the picture");
    };
    // The quality-75 luma table starts with 8, and quality 95 with 2.
    let bytes = image.image.load_bytes().unwrap();
    assert_eq!(
        coefficients(&bytes, MAX_DECODED_BYTES).unwrap()[0].table[0],
        8
    );
}

/// A JPEG file of 24 by 16 pixels at quality 95, with `segments` application segments of
/// 65,533 bytes after its start, which a reader skips.
fn padded_jpeg(segments: usize) -> Arc<[u8]> {
    let pixels = (0..24 * 16 * 3)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let file = encode(&Samples::rgb((24, 16), pixels).unwrap(), 95).unwrap();
    let (start, rest) = file.split_at(2);
    let mut padded = start.to_vec();
    for _ in 0..segments {
        // An APP1 marker and its length, which counts its own two bytes.
        padded.extend_from_slice(&[0xff, 0xe1, 0xff, 0xff]);
        padded.resize(padded.len() + 65_533, 0);
    }
    padded.extend_from_slice(rest);
    padded.into()
}

#[test]
fn reads_a_file_that_many_pages_show_once() {
    // 2,000 pages show one JPEG file of 1 MiB, and one more page shows a copy of its bytes in
    // an `Arc` of its own. A hash of the file and a read of its header for each use would read
    // about 2 · 2,000 MiB.
    const PAGES: usize = 2_000;
    let file = padded_jpeg(16);
    assert_eq!(
        jpeg_header(&file).map(|header| header.pixels),
        Some((24, 16))
    );
    let copy: Arc<[u8]> = file.to_vec().into();
    let mut pages: Vec<Page> = (0..PAGES).map(|_| page(vec![picture(&file)])).collect();
    pages.push(page(vec![picture(&copy)]));
    super::READ_BYTES.with(|read| read.set(0));
    let (list, warnings) = write_jpegs_again(DisplayList::new(pages), 75);
    let read = super::READ_BYTES.with(std::cell::Cell::get);
    // The hash of each of the two `Arc`s and the one header.
    assert!(read <= 3 * file.len(), "{read} bytes");
    assert_eq!(warnings.into_iter().count(), 0);
    // Every page, the copy's too, shows the one file written again.
    let again = Arc::clone(&files(&list.pages()[0])[0]);
    assert!(!Arc::ptr_eq(&again, &file));
    assert_eq!(list.pages().len(), PAGES + 1);
    assert!(
        list.pages()
            .iter()
            .all(|page| Arc::ptr_eq(&files(page)[0], &again))
    );
}

/// A JPEG file of 40 by 20 pixels at quality 95.
fn jpeg_file() -> Arc<[u8]> {
    let pixels = (0..40 * 20 * 3)
        .map(|i| u8::try_from(i % 241).unwrap())
        .collect();
    encode(&Samples::rgb((40, 20), pixels).unwrap(), 95)
        .unwrap()
        .into()
}

/// A PNG file of 30 by 10 pixels of one color at half alpha.
fn png_file() -> Arc<[u8]> {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(30, 10, image::Rgba([10, 20, 30, 128]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png.into()
}

/// The pixel size in the header of the PNG file `data`.
fn png_size(data: &[u8]) -> Option<(usize, usize)> {
    png_header(data).map(|header| header.pixels)
}

#[test]
fn reads_the_pixel_size_from_the_header() {
    assert_eq!(
        jpeg_header(&jpeg_file()).map(|header| header.pixels),
        Some((40, 20))
    );
    assert_eq!(png_size(&png_file()), Some((30, 10)));
}

#[test]
fn resamples_the_pictures_that_the_writer_gives_a_size() {
    let (jpeg, png) = (jpeg_file(), png_file());
    let list = DisplayList::new(vec![page(vec![
        picture(&jpeg),
        picture(&png),
        picture(&jpeg),
    ])]);
    let list = write_pictures_again(
        list,
        rewriting(f_office_paint::JpegQuality::new(75), &|(w, h), _, _| {
            Some(((w / 2, h / 2), Resampler::Filter(COUNT)))
        }),
    );
    let written = files(&list.pages()[0]);
    let samples = decode(&written[0], MAX_DECODED_BYTES).unwrap();
    assert_eq!((samples.width(), samples.height()), (20, 10));
    assert!(Arc::ptr_eq(&written[0], &written[2]));
    let small = image::load_from_memory(&written[1]).unwrap().to_rgba8();
    assert_eq!(small.dimensions(), (15, 5));
    assert_eq!(small.get_pixel(3, 2).0, [10, 20, 30, 128]);
}

#[test]
fn resamples_png_files_without_a_jpeg_quality() {
    let (jpeg, png) = (jpeg_file(), png_file());
    let list = DisplayList::new(vec![page(vec![picture(&jpeg), picture(&png)])]);
    let list = write_pictures_again(
        list,
        rewriting(None, &|(w, h), _, _| {
            Some(((w / 2, h / 2), Resampler::Filter(COUNT)))
        }),
    );
    let written = files(&list.pages()[0]);
    assert!(Arc::ptr_eq(&written[0], &jpeg));
    assert_eq!(png_size(&written[1]), Some((15, 5)));
}

#[test]
fn gives_the_resampling_the_palette_class_and_resamples_as_it_says() {
    // The header and the palette of a 1-bit palette file of 4 by 4 pixels, with no data.
    let mut palette = b"\x89PNG\r\n\x1a\n".to_vec();
    let header = [0, 0, 0, 4, 0, 0, 0, 4, 1, 3, 0, 0, 0];
    for (kind, body) in [(b"IHDR", &header[..]), (b"PLTE", &[0, 0, 0, 255, 255, 255])] {
        palette.extend(u32::try_from(body.len()).unwrap().to_be_bytes());
        palette.extend(kind);
        palette.extend(body);
        palette.extend([0; 4]);
    }
    let palette: Arc<[u8]> = palette.into();
    // A stripe of black, white and black.
    let mut stripe = Vec::new();
    image::RgbImage::from_fn(3, 1, |x, _| image::Rgb([if x == 1 { 255 } else { 0 }; 3]))
        .write_to(
            &mut std::io::Cursor::new(&mut stripe),
            image::ImageFormat::Png,
        )
        .unwrap();
    let stripe: Arc<[u8]> = stripe.into();
    let classes = std::cell::RefCell::new(Vec::new());
    let resampling = |(width, _): (usize, usize), class, _: &ImageItem| {
        classes.borrow_mut().push(class);
        Some(((width * 2 / 3, 1), Resampler::CentrePixel))
    };
    let list = DisplayList::new(vec![page(vec![picture(&palette), picture(&stripe)])]);
    let list = write_pictures_again(list, rewriting(None, &resampling));
    assert_eq!(*classes.borrow(), [Some(PaletteClass::OneBit), None]);
    let written = files(&list.pages()[0]);
    // The palette file does not decode and stays; the stripe keeps its pixels 0 and 2, where
    // the filter would mix the white one in.
    assert!(Arc::ptr_eq(&written[0], &palette));
    let small = image::load_from_memory(&written[1]).unwrap().to_rgb8();
    assert_eq!(small.dimensions(), (2, 1));
    assert_eq!(small.into_raw(), [0; 6]);
}

#[test]
fn rounds_the_start_and_the_size_of_the_visible_part_to_the_nearest_pixel_a_half_up() {
    // A file of 240 by 180 pixels over 2,400 by 1,800 units, 10 units a pixel. The rectangle
    // and the clips are left, top, right and bottom edges in units.
    let rect = [0, 0, 2_400, 1_800];
    let part = |clip: [i64; 4]| edges_of(rect, clip, (240, 180));
    // Starts at 29.6 and 13.9 pixels with sizes of 202.4 and 121.1, and a start on a half,
    // 37.5, with a size of 165.
    assert_eq!(part([296, 139, 2_320, 1_350]), Some([30, 14, 232, 135]));
    assert_eq!(part([375, 0, 2_025, 1_800]), Some([38, 0, 203, 180]));
    // Starts at 10.6 and 10.4 with sizes of 89.8 and 90.2 keep 90 pixels each, where edges
    // rounded alone would keep 89 and 91.
    assert_eq!(part([106, 106, 1_004, 1_004]), Some([11, 11, 101, 101]));
    assert_eq!(part([104, 104, 1_006, 1_006]), Some([10, 10, 100, 100]));
    // A start of -0.4, and a crop below half a pixel, keep every pixel.
    assert_eq!(part([-4, 0, 2_400, 1_800]), Some([0, 0, 240, 180]));
    assert_eq!(part([1, 1, 2_399, 1_799]), Some([0, 0, 240, 180]));
}

#[test]
fn keeps_no_part_outside_the_file_or_without_a_whole_pixel() {
    let rect = [0, 0, 2_400, 1_800];
    let part = |clip: [i64; 4]| edges_of(rect, clip, (240, 180));
    // A part that starts before the file or ends after it (a start of -0.6, or a size of
    // 240.5), or holds no whole pixel.
    assert_eq!(part([-6, 0, 2_400, 1_800]), None);
    assert_eq!(part([0, 0, 2_405, 1_800]), None);
    assert_eq!(part([100, 0, 104, 1_800]), None);
    assert_eq!(edges_of([0, 0, 0, 1_800], [0, 0, 10, 10], (240, 180)), None);
}

#[test]
fn cuts_the_samples_of_a_part() {
    // A picture of 3 by 2 pixels with one sample each.
    let samples = [1, 2, 3, 4, 5, 6];
    assert_eq!(
        cut(&samples, (3, 2), 1, [1, 0, 3, 2]),
        Some(vec![2, 3, 5, 6])
    );
    assert_eq!(cut(&samples, (3, 2), 1, [0, 1, 1, 2]), Some(vec![4]));
    assert_eq!(cut(&samples, (3, 2), 1, [0, 0, 4, 2]), None);
    assert_eq!(cut(&samples[..4], (3, 2), 1, [0, 0, 3, 2]), None);
}

#[test]
fn reads_a_png_file_within_the_limit_that_it_is_given() {
    // The hand-written file is a PNG file that decodes.
    let small = zero_png(3, 2, 8).unwrap();
    let pixels = decode_file(&small, ImageFormat::Png, MAX_DECODED_BYTES)
        .unwrap()
        .to_rgba8();
    assert_eq!(pixels.dimensions(), (3, 2));
    assert!(pixels.pixels().all(|pixel| pixel.0 == [0; 4]));
    assert_eq!(
        decode_file(&small, ImageFormat::Png, 0).err(),
        Some(ImageFault::Limit)
    );
}

#[test]
fn keeps_a_png_file_whose_pixels_need_more_than_the_writers_limit_with_a_warning() {
    // 8,192 by 16,385 RGBA pixels need 32 KiB more than the writer's limit, and one row fewer
    // fits.
    let (width, height) = (8_192, 16_385);
    let bytes = |rows: u64| u64::from(width) * rows * 4;
    assert!(bytes(u64::from(height)) > MAX_DECODED_BYTES_TO_WRITE_AGAIN);
    assert!(bytes(u64::from(height) - 1) <= MAX_DECODED_BYTES_TO_WRITE_AGAIN);
    let large: Arc<[u8]> = zero_png(width, height, 8).unwrap().into();
    assert_eq!(png_size(&large), Some((8_192, 16_385)));
    // The outputs' smaller limit refuses it too.
    assert_eq!(
        decode_file(&large, ImageFormat::Png, MAX_DECODED_BYTES).err(),
        Some(ImageFault::Limit)
    );
    let list = DisplayList::new(vec![page(vec![picture(&large)])]);
    let mut warnings = Warnings::new();
    let list = super::write_pictures_again(
        list,
        rewriting(None, &|(w, h), _, _| {
            Some(((w / 2, h / 2), Resampler::Filter(COUNT)))
        }),
        &mut warnings,
    );
    assert!(Arc::ptr_eq(&files(&list.pages()[0])[0], &large));
    let format = ImageFormat::Png;
    assert_eq!(
        warnings.into_iter().collect::<Vec<_>>(),
        [(Warning::PictureNotWrittenAgain { format }, 1)]
    );
}

#[test]
fn weights_a_color_by_its_alpha_to_the_nearest_level() {
    let levels = [200 * 128, 255 * 255, 128, 127].map(weighted_level);
    assert_eq!(levels, [100, 255, 1, 0]);
    let pairs = [
        (
            premultiplied(vec![200, 10, 255, 128]),
            vec![100, 5, 128, 128],
        ),
        (
            divided_by_alpha(vec![100, 5, 128, 128]),
            vec![199, 10, 255, 128],
        ),
        (divided_by_alpha(vec![9, 9, 9, 0]), vec![0, 0, 0, 0]),
        // An opaque color keeps its level both ways.
        (
            divided_by_alpha(premultiplied(vec![7, 99, 254, 255])),
            vec![7, 99, 254, 255],
        ),
    ];
    for (got, expected) in pairs {
        assert_eq!(got, expected);
    }
    assert_eq!(divided_by_alpha(vec![1, 0, 0, 1]), vec![255, 0, 0, 1]);
}

/// The colors of a PNG file of RGBA pixels resampled by `png_again` to `size` with `mix`.
fn resampled_rgba(pixels: &image::RgbaImage, size: (usize, usize), mix: AlphaMix) -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let again = png_again(
        png.get_ref(),
        (None, Some((size, Resampler::Filter(COUNT)))),
        mix,
        PictureCrop::VisiblePart,
    )
    .unwrap();
    image::load_from_memory(&again)
        .unwrap()
        .to_rgba8()
        .into_raw()
}

#[test]
fn leaves_the_color_of_a_clear_pixel_out_of_a_weighted_mix() {
    // Red, red and a clear white pixel, resampled to two pixels: the second lies halfway
    // between the second red pixel and the clear one.
    let pixels = image::RgbaImage::from_fn(3, 1, |x, _| match x {
        2 => image::Rgba([255, 255, 255, 0]),
        _ => image::Rgba([255, 0, 0, 255]),
    });
    let plain = resampled_rgba(&pixels, (2, 1), AlphaMix::Plain);
    let weighted = resampled_rgba(&pixels, (2, 1), AlphaMix::Weighted);
    assert_eq!(plain, vec![255, 0, 0, 255, 255, 128, 128, 128]);
    assert_eq!(weighted, vec![255, 0, 0, 255, 255, 0, 0, 128]);
    // Under `AlphaMix::Weighted`, kept transparent images undergo Word's `/Matte [ 0 0 0 ]`
    // black-matte quantization (clear pixels zero out, semi-transparent colors quantize via
    // `floor(c * a / 255)`).
    assert_eq!(
        resampled_rgba(&pixels, (3, 1), AlphaMix::Weighted),
        vec![255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 0]
    );
    assert_eq!(
        resampled_rgba(&pixels, (3, 1), AlphaMix::Plain),
        pixels.into_raw()
    );
}

#[test]
fn applies_fixed_point_unpremultiply_and_black_matte_floor_quantization() {
    // Kept `(18, 14)` floors to `0` (`floor(18*14/255) = 0`), while `(182, 14)` floors to `9`
    // (`round(9*255/14) = 164`) and opaque `(200, 255)` is unchanged.
    assert_eq!(
        super::matte_black_quantize(vec![18, 182, 200, 14, 200, 100, 50, 255, 255, 128, 64, 0]),
        vec![0, 164, 182, 14, 200, 100, 50, 255, 0, 0, 0, 0]
    );
    // 16-bit fixed-point reciprocal on resampled `(cp=84, a=105)` gives `203`
    // (`(84 * ((255<<16)/105)) >> 16 = 203`), which then floors to `83` under `/Matte [0 0 0]`.
    assert_eq!(
        super::unpremultiply_fixed_point(vec![84, 12, 169, 105]),
        vec![203, 29, 255, 105]
    );
    assert_eq!(
        super::unpremultiply_fixed_point(vec![12, 0, 0, 36]),
        vec![84, 0, 0, 36]
    );
}

#[test]
fn maps_alpha_mod_fix_shares_with_16_bit_fixed_point() {
    for (share, expected) in [
        (10_000, 25),
        (25_000, 64),
        (30_000, 76),
        (35_000, 89),
        (50_000, 128),
        (60_000, 153),
        (70_000, 178),
        (75_000, 191),
        (90_000, 229),
        (99_900, 255),
    ] {
        assert_eq!(
            super::alpha_mod_factor(
                ImageFormat::Png,
                AlphaMix::Weighted,
                Opacity::clamped(share)
            ),
            Some(expected),
            "share={share}"
        );
    }
}

#[test]
fn bakes_alpha_mod_fix_using_two_step_weighted_pipeline() {
    assert_eq!(
        super::alpha_mod_factor(ImageFormat::Png, AlphaMix::Plain, Opacity::clamped(60_000)),
        None
    );
    assert_eq!(
        super::alpha_mod_factor(ImageFormat::Png, AlphaMix::Weighted, Opacity::FULL),
        None
    );
    assert_eq!(
        super::alpha_mod_factor(
            ImageFormat::Jpeg,
            AlphaMix::Weighted,
            Opacity::clamped(60_000)
        ),
        None
    );
    let factor = super::alpha_mod_factor(
        ImageFormat::Png,
        AlphaMix::Weighted,
        Opacity::clamped(60_000),
    )
    .unwrap_or(0);
    assert_eq!(factor, 153);
    // Straight RGBA -> apply_alpha_mod(153) -> PDF `/Matte [0 0 0]` floor matches Word exact.
    let baked = super::apply_alpha_mod(
        vec![237, 125, 49, 110, 47, 85, 151, 255, 255, 0, 128, 254],
        factor,
    );
    let (matte_rgb, matte_alpha) = super::premultiply_on_black(&baked);
    assert_eq!(matte_rgb, vec![60, 31, 11, 27, 50, 90, 150, 0, 75]);
    assert_eq!(matte_alpha, vec![66, 153, 152]);
}

#[test]
fn takes_a_part_of_the_mean_of_the_area_from_the_whole_file_at_its_scale() {
    // A column of 6 grays and its part of rows 1 to 5 written as 2 rows. Cut first, the area
    // mean gives 90 and 210. At the part's scale, the whole column goes to 3 rows (30, 150,
    // 240) and the written rows lie at 0.5 and 1.5 of them: 90 and 195. A part that the linear
    // interpolation resamples is cut first by both crops: 60 and 180.
    let grays = [0u8, 60, 120, 180, 240, 240];
    let pixels = image::RgbImage::from_fn(1, 6, |_, y| image::Rgb([grays[y as usize]; 3]));
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let area = LinearLimit::Pixels(std::num::NonZeroU32::new(1).unwrap());
    let written = |limit, crop| {
        let size = Some(((1, 2), Resampler::Filter(limit)));
        let again = png_again(
            png.get_ref(),
            (Some([0, 1, 1, 5]), size),
            AlphaMix::Plain,
            crop,
        );
        let rows = image::load_from_memory(&again.unwrap()).unwrap().to_rgb8();
        rows.pixels().map(|p| p.0[0]).collect::<Vec<_>>()
    };
    assert_eq!(written(area, PictureCrop::VisiblePart), vec![90, 210]);
    assert_eq!(
        written(area, PictureCrop::VisiblePartAtScale),
        vec![90, 195]
    );
    for crop in [PictureCrop::VisiblePart, PictureCrop::VisiblePartAtScale] {
        assert_eq!(written(COUNT, crop), vec![60, 180], "{crop:?}");
    }
}

/// A PNG file of 64 by 32 RGB pixels: noise from a fixed sequence, or one gray.
fn rgb_png(noisy: bool) -> Arc<[u8]> {
    band_png((64, 32), if noisy { 32 } else { 0 })
}

/// A PNG file of RGB pixels of `size`: noise from a fixed sequence in its first `rows` rows, and
/// one gray below them.
fn band_png(size: (u32, u32), rows: u32) -> Arc<[u8]> {
    let mut state = 12_345_u32;
    let image = image::RgbImage::from_fn(size.0, size.1, |_, y| {
        if y >= rows {
            return image::Rgb([128, 128, 128]);
        }
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let [red, green, blue, _] = state.to_be_bytes();
        image::Rgb([red, green, blue])
    });
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png.into()
}

#[test]
fn writes_an_opaque_png_picture_as_jpeg_below_its_share_of_the_color_under_flate() {
    let (noisy, flat, transparent) = (rgb_png(true), rgb_png(false), png_file());
    let list = DisplayList::new(vec![page(vec![
        picture(&noisy),
        picture(&flat),
        picture(&transparent),
    ])]);
    let share = |thousandths| Rewriting {
        jpeg_share: f_office_paint::JpegShare::new(thousandths),
        ..rewriting(f_office_paint::JpegQuality::new(75), &|_, _, _| None)
    };
    let formats = |list: &DisplayList| -> Vec<ImageFormat> {
        list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Image(image) => Some(image.image.format),
                _ => None,
            })
            .collect()
    };
    // Noise of 64 by 32 pixels takes about 6 KB under Flate and less than a third of that as a
    // quality-75 JPEG file; one gray takes far less under Flate than any JPEG file.
    let written = write_pictures_again(list.clone(), share(380));
    assert_eq!(
        formats(&written),
        [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::Png]
    );
    assert_eq!(files(&written.pages()[0])[1], flat);
    assert_eq!(files(&written.pages()[0])[2], transparent);
    // A share too small for the noise's JPEG file keeps it lossless.
    let kept = write_pictures_again(list, share(1));
    assert_eq!(files(&kept.pages()[0])[0], noisy);
}

#[test]
fn keeps_a_picture_lossless_when_its_sample_falls_below_the_second_test() {
    // Noise in the first 32 of 128 rows of a picture 120 pixels wide: its quality-75 JPEG file
    // is far below 0.38 of its color under Flate, and its sample, four strips of noise, gives an
    // estimate of about 11.5 KB, the whole color's own size under Flate.
    let band = band_png((120, 128), 32);
    let list = DisplayList::new(vec![page(vec![picture(&band)])]);
    let tests = |floor| Rewriting {
        jpeg_share: f_office_paint::JpegShare::new(380),
        jpeg_sample: f_office_paint::JpegSample::new(535, floor, 500),
        ..rewriting(f_office_paint::JpegQuality::new(75), &|_, _, _| None)
    };
    let format = |list: &DisplayList| match list.pages()[0].items().first() {
        Some(Item::Image(image)) => Some(image.image.format),
        _ => None,
    };
    let lossless = write_pictures_again(list.clone(), tests(21_382));
    assert_eq!(format(&lossless), Some(ImageFormat::Png));
    assert_eq!(files(&lossless.pages()[0])[0], band);
    let jpeg = write_pictures_again(list.clone(), tests(1));
    assert_eq!(format(&jpeg), Some(ImageFormat::Jpeg));
    let first_alone = write_pictures_again(
        list,
        Rewriting {
            jpeg_sample: None,
            ..tests(1)
        },
    );
    assert_eq!(format(&first_alone), Some(ImageFormat::Jpeg));
}

#[test]
fn the_strips_of_the_sample_start_at_sixteenths_of_the_height() {
    let starts = |height| {
        f_office_paint::JpegSample::strips(height)
            .map(|rows| (rows.start, rows.end))
            .collect::<Vec<_>>()
    };
    let tall = starts(320);
    assert_eq!(tall.len(), 16);
    assert_eq!(tall[1], (20, 28));
    assert_eq!(tall[15], (300, 308));
    // A picture below 128 rows has strips that overlap, and the last one ends at its bottom.
    let short = starts(40);
    assert_eq!(short[1], (2, 10));
    assert_eq!(short[15], (37, 40));
}

#[derive(Debug)]
struct CountingImageLoader {
    bytes: Arc<[u8]>,
    full_loads: std::sync::atomic::AtomicUsize,
    prefix_loads: std::sync::atomic::AtomicUsize,
}

impl f_office_paint::ImageLoader for CountingImageLoader {
    fn load(&self, _index: u32) -> Option<Arc<[u8]>> {
        self.full_loads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(Arc::clone(&self.bytes))
    }

    fn load_prefix(&self, _index: u32, max_bytes: usize) -> Option<Arc<[u8]>> {
        self.prefix_loads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let len = self.bytes.len().min(max_bytes);
        Some(Arc::from(&self.bytes[..len]))
    }
}

#[test]
fn lazy_images_defer_full_load_and_rewriting_until_requested() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use f_office_paint::{Image, ImageId, ImageLoader, ImageRef, next_store_id};

    let fine = jpeg_file();
    let loader = Arc::new(CountingImageLoader {
        bytes: Arc::clone(&fine),
        full_loads: AtomicUsize::new(0),
        prefix_loads: AtomicUsize::new(0),
    });
    let handle = ImageRef::new(
        ImageId::new(next_store_id(), 0),
        fine.len() as u64,
        Arc::clone(&loader) as Arc<dyn ImageLoader>,
    );
    let lazy_item = Item::Image(ImageItem {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_units(100),
        height: Length::from_units(100),
        clip: None,
        turn: None,
        image: Image::from_ref(ImageFormat::Jpeg, handle),
    });
    let (rewritten, warnings) = write_jpegs_again(
        DisplayList::new(vec![page(vec![lazy_item.clone()]), page(vec![lazy_item])]),
        75,
    );
    assert_eq!(
        (
            warnings.is_empty(),
            loader.full_loads.load(Ordering::SeqCst),
            loader.prefix_loads.load(Ordering::SeqCst),
        ),
        (true, 0, 1)
    );
    let [first, second] = [0, 1].map(|page_idx| match &rewritten.pages()[page_idx].items()[0] {
        Item::Image(item) => item,
        _ => panic!("expected image"),
    });
    assert_eq!(
        (
            first.image.data.is_lazy(),
            first.image.cache_key() == second.image.cache_key()
        ),
        (true, true)
    );
    let (bytes1, fmt1) = first.image.load_bytes_with_format().unwrap();
    let (bytes2, fmt2) = second.image.load_bytes_with_format().unwrap();
    assert_eq!(
        (
            fmt1,
            fmt2,
            loader.full_loads.load(Ordering::SeqCst),
            Arc::ptr_eq(&bytes1, &bytes2),
            coefficients(&bytes1, MAX_DECODED_BYTES).unwrap()[0].table[0],
        ),
        (ImageFormat::Jpeg, ImageFormat::Jpeg, 1, true, 8)
    );
}

#[test]
fn lazy_cropped_lossless_jpeg_keeps_clip_and_emits_warning() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use f_office_paint::{Clip, Image, ImageId, ImageLoader, ImageRef, JpegQuality, next_store_id};

    // Minimal valid lossless SOF3 JPEG header (100x80 pixels), which is not rewritable.
    let lossless_header: Arc<[u8]> = Arc::from(
        [
            0xFF, 0xD8, // SOI
            0xFF, 0xC3, 0x00, 0x11, // SOF3 (lossless), length 17
            0x08, // 8-bit precision
            0x00, 0x50, // height = 80
            0x00, 0x64, // width = 100
            0x03, // 3 components
            1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, // 3 components
            0xFF, 0xD9, // EOI
        ]
        .as_slice(),
    );
    let loader = Arc::new(CountingImageLoader {
        bytes: Arc::clone(&lossless_header),
        full_loads: AtomicUsize::new(0),
        prefix_loads: AtomicUsize::new(0),
    });
    let handle = ImageRef::new(
        ImageId::new(next_store_id(), 0),
        lossless_header.len() as u64,
        Arc::clone(&loader) as Arc<dyn ImageLoader>,
    );
    let clip = Clip {
        x: Length::from_units(10),
        y: Length::from_units(10),
        width: Length::from_units(50),
        height: Length::from_units(40),
    };
    let lazy_item = Item::Image(ImageItem {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_units(100),
        height: Length::from_units(80),
        clip: Some(clip),
        turn: None,
        image: Image::from_ref(ImageFormat::Jpeg, handle),
    });
    let mut warnings = Warnings::new();
    let rewritten = super::write_pictures_again(
        DisplayList::new(vec![page(vec![lazy_item])]),
        Rewriting {
            quality: Some(JpegQuality::new(75).unwrap()),
            jpeg_share: None,
            jpeg_sample: None,
            crop: PictureCrop::VisiblePart,
            alpha_mix: AlphaMix::Plain,
            color_effects: ColorEffectsOrder::AfterResampling,
            resampling: &|_, _, _| None,
        },
        &mut warnings,
    );
    let Item::Image(out) = &rewritten.pages()[0].items()[0] else {
        panic!("expected image");
    };
    assert_eq!(out.clip, Some(clip));
    assert_eq!(out.width, Length::from_units(100));
    assert_eq!(out.height, Length::from_units(80));
    assert_eq!(warnings.len(), 1);
    assert_eq!(loader.full_loads.load(Ordering::SeqCst), 0);
}

#[test]
fn rewrites_crops_and_resamples_four_component_cmyk_jpeg_to_rgb() {
    use f_office_jpeg::Channels;
    use f_office_paint::{Clip, Image, InkConversion, JpegQuality, files::four_component_jpeg};

    let cmyk: Arc<[u8]> = four_component_jpeg((64, 64), 0, None, |_, _| [!204, !51, !0, !0])
        .unwrap()
        .into();
    let mut img = Image::new(cmyk);
    img.inks = InkConversion::InkTable;
    let clip = Clip {
        x: Length::from_units(16),
        y: Length::from_units(16),
        width: Length::from_units(32),
        height: Length::from_units(32),
    };
    let item = Item::Image(ImageItem {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_units(64),
        height: Length::from_units(64),
        clip: Some(clip),
        turn: None,
        image: img,
    });
    let mut warnings = Warnings::new();
    let list = super::write_pictures_again(
        DisplayList::new(vec![page(vec![item])]),
        Rewriting {
            quality: Some(JpegQuality::new(75).unwrap()),
            jpeg_share: None,
            jpeg_sample: None,
            crop: PictureCrop::VisiblePart,
            alpha_mix: AlphaMix::Plain,
            color_effects: ColorEffectsOrder::AfterResampling,
            resampling: &|(w, h), _, _| Some(((w / 2, h / 2), Resampler::Filter(COUNT))),
        },
        &mut warnings,
    );
    assert!(warnings.is_empty());
    let Item::Image(out) = &list.pages()[0].items()[0] else {
        panic!("expected image");
    };
    assert_eq!(out.clip, None);
    let written = out.image.load_bytes().unwrap();
    let decoded = decode(&written, MAX_DECODED_BYTES).unwrap();
    assert_eq!(decoded.channels(), Channels::Rgb);
    assert_eq!((decoded.width(), decoded.height()), (16, 16));
}

fn step_jpeg() -> Arc<[u8]> {
    let mut raw_rgb = vec![0u8; 20 * 20 * 3];
    for y in 0..20 {
        for x in 10..20 {
            let idx = (y * 20 + x) * 3;
            raw_rgb[idx..idx + 3].copy_from_slice(&[200, 200, 200]);
        }
    }
    let samples =
        f_office_jpeg::Samples::new((20, 20), f_office_jpeg::Channels::Rgb, raw_rgb).unwrap();
    f_office_jpeg::encode(&samples, 95).unwrap().into()
}

#[test]
fn skips_lossy_jpeg_rewrite_and_subpixel_crops_color_effect_pictures() {
    use f_office_paint::{Clip, ColorEffect, Image, ImageColor, JpegQuality};

    let jpeg = step_jpeg();
    let lum = ImageColor::from_effects(vec![ColorEffect::Luminance {
        bright: -20_000,
        contrast: 40_000,
    }]);

    let mut uncropped = Image::new(Arc::clone(&jpeg));
    uncropped.color = lum.clone();
    let mut cropped = Image::new(Arc::clone(&jpeg));
    cropped.color = lum;
    let items = vec![
        Item::Image(ImageItem {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(200),
            height: Length::from_units(200),
            clip: None,
            turn: None,
            image: uncropped,
        }),
        Item::Image(ImageItem {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(200),
            height: Length::from_units(200),
            clip: Some(Clip {
                x: Length::from_units(25),
                y: Length::from_units(25),
                width: Length::from_units(100),
                height: Length::from_units(100),
            }),
            turn: None,
            image: cropped,
        }),
    ];

    let mut warnings = Warnings::new();
    let list = super::write_pictures_again(
        DisplayList::new(vec![page(items)]),
        Rewriting {
            quality: Some(JpegQuality::new(75).unwrap()),
            jpeg_share: None,
            jpeg_sample: None,
            crop: PictureCrop::VisiblePartAtScale,
            alpha_mix: AlphaMix::Plain,
            color_effects: ColorEffectsOrder::AfterResampling,
            resampling: &|_, _, _| None,
        },
        &mut warnings,
    );
    assert!(warnings.is_empty());

    let [Item::Image(out_uncropped), Item::Image(out_cropped)] = list.pages()[0].items() else {
        panic!("expected two image items");
    };
    assert_eq!(out_uncropped.image.format, ImageFormat::Jpeg);
    assert_eq!(
        out_uncropped.image.load_bytes().unwrap().as_ref(),
        jpeg.as_ref()
    );
    assert_eq!(out_cropped.clip, None);
    assert_eq!(out_cropped.image.format, ImageFormat::Png);
    let png_bytes = out_cropped.image.load_bytes().unwrap();
    let decoded = decode_file(&png_bytes, ImageFormat::Png, MAX_DECODED_BYTES)
        .unwrap()
        .to_rgb8();
    assert_eq!((decoded.width(), decoded.height()), (10, 10));
    let mid = decoded.get_pixel(7, 5)[0];
    assert!(
        (80..=125).contains(&mid),
        "expected sub-pixel interpolated step near 100, got {mid}"
    );
}

#[test]
fn resamples_turned_pictures_and_crops_orthogonal_turned_pictures() {
    use f_office_paint::{Clip, Image, JpegQuality, Turn};

    let jpeg = step_jpeg();
    // 1. 30-degree turned high-DPI JPEG gets resampled using its unrotated extent.
    let rot30 = Turn {
        xx: 866_025,
        xy: 500_000,
        yx: -500_000,
        yy: 866_025,
    };
    let item_rot = Item::Image(ImageItem {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_units(100),
        height: Length::from_units(100),
        clip: None,
        turn: Some(rot30),
        image: Image::new(Arc::clone(&jpeg)),
    });

    // 2. Horizontally flipped cropped PNG (20x20, flipH, cropped 25% left / 15% right -> 12x14)
    //    gets cut to its visible part in source image space and drops its clip.
    let flip_h = Turn {
        xx: -Turn::SCALE,
        xy: 0,
        yx: 0,
        yy: Turn::SCALE,
    };
    let png: Arc<[u8]> = zero_png(20, 20, 8).unwrap().into();
    // Whole image width = 200, clip = 120 centered 10 units left of image center -> in flipped
    // image space, clip center shifts 10 units right (cuts 5 px left, 3 px right -> 12 px wide).
    let item_flip = Item::Image(ImageItem {
        x: Length::from_units(0),
        y: Length::from_units(0),
        width: Length::from_units(200),
        height: Length::from_units(200),
        clip: Some(Clip {
            x: Length::from_units(30),
            y: Length::from_units(20),
            width: Length::from_units(120),
            height: Length::from_units(140),
        }),
        turn: Some(flip_h),
        image: Image::new(png),
    });

    let mut warnings = Warnings::new();
    let list = super::write_pictures_again(
        DisplayList::new(vec![page(vec![item_rot, item_flip])]),
        Rewriting {
            quality: Some(JpegQuality::new(75).unwrap()),
            jpeg_share: None,
            jpeg_sample: None,
            crop: PictureCrop::VisiblePartAtScale,
            alpha_mix: AlphaMix::Plain,
            color_effects: ColorEffectsOrder::AfterResampling,
            resampling: &|(w, h), _, item| {
                (item.width.units() == 100).then_some(((w / 2, h / 2), Resampler::Filter(COUNT)))
            },
        },
        &mut warnings,
    );
    assert!(warnings.is_empty());

    let [Item::Image(out_rot), Item::Image(out_flip)] = list.pages()[0].items() else {
        panic!("expected two image items");
    };
    let rot_decoded = decode(&out_rot.image.load_bytes().unwrap(), MAX_DECODED_BYTES).unwrap();
    assert_eq!((rot_decoded.width(), rot_decoded.height()), (10, 10));
    assert_eq!(out_rot.turn, Some(rot30));

    assert_eq!(out_flip.clip, None);
    assert_eq!(out_flip.turn, Some(flip_h));
    assert_eq!(
        (out_flip.x, out_flip.y, out_flip.width, out_flip.height),
        (
            Length::from_units(30),
            Length::from_units(20),
            Length::from_units(120),
            Length::from_units(140),
        )
    );
    let flip_decoded = decode_file(
        &out_flip.image.load_bytes().unwrap(),
        ImageFormat::Png,
        MAX_DECODED_BYTES,
    )
    .unwrap();
    assert_eq!((flip_decoded.width(), flip_decoded.height()), (12, 14));
}

/// Builds a minimal uncompressed bottom-up Windows BMP (1-, 4-, or 24-bpp).
fn test_bmp(
    width: u32,
    height: u32,
    bpp: u16,
    palette: &[[u8; 4]],
    pixel_bytes: &[u8],
) -> Arc<[u8]> {
    let offset = 14_u32 + 40_u32 + u32::try_from(palette.len() * 4).unwrap();
    let size = offset + u32::try_from(pixel_bytes.len()).unwrap();
    let mut out = Vec::with_capacity(usize::try_from(size).unwrap());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(&40_u32.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&bpp.to_le_bytes());
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&u32::try_from(palette.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    for entry in palette {
        out.extend_from_slice(entry);
    }
    out.extend_from_slice(pixel_bytes);
    out.into()
}

/// Builds a 24-bpp photographic-noise BMP whose Flate stream is much larger than q75 JPEG.
fn noisy_rgb_bmp(width: u32, height: u32) -> Arc<[u8]> {
    let stride = (usize::try_from(width).unwrap() * 3).div_ceil(4) * 4;
    let mut pixels = vec![0_u8; stride * usize::try_from(height).unwrap()];
    let mut state = 0x1234_5678_u32;
    for y in 0..usize::try_from(height).unwrap() {
        for x in 0..usize::try_from(width).unwrap() {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let off = y * stride + x * 3;
            pixels[off] = u8::try_from((state >> 24) & 0xFF).unwrap();
            pixels[off + 1] = u8::try_from((state >> 16) & 0xFF).unwrap();
            pixels[off + 2] = u8::try_from((state >> 8) & 0xFF).unwrap();
        }
    }
    test_bmp(width, height, 24, &[], &pixels)
}

#[test]
fn parses_bmp_headers_and_palette_classes() {
    let mono = test_bmp(16, 8, 1, &[[0, 0, 0, 0], [255, 255, 255, 0]], &[0; 32]);
    let color4 = test_bmp(16, 8, 4, &[[0, 0, 0, 0], [20, 40, 200, 0]], &[0; 64]);
    let gray4 = test_bmp(16, 8, 4, &[[0, 0, 0, 0], [128, 128, 128, 0]], &[0; 64]);
    let rgb24 = noisy_rgb_bmp(16, 8);

    let h_mono = super::Header::of(&mono, ImageFormat::Bmp);
    let h_color4 = super::Header::of(&color4, ImageFormat::Bmp);
    let h_gray4 = super::Header::of(&gray4, ImageFormat::Bmp);
    let h_rgb = super::Header::of(&rgb24, ImageFormat::Bmp);

    assert_eq!(
        (h_mono.pixels, h_mono.palette, h_mono.png_rgb),
        (Some((16, 8)), Some(PaletteClass::OneBit), false)
    );
    assert_eq!(
        (h_color4.pixels, h_color4.palette, h_color4.png_rgb),
        (Some((16, 8)), Some(PaletteClass::FourBitColor), false)
    );
    assert_eq!(
        (h_gray4.pixels, h_gray4.palette, h_gray4.png_rgb),
        (Some((16, 8)), None, false)
    );
    assert_eq!(
        (h_rgb.pixels, h_rgb.palette, h_rgb.png_rgb),
        (Some((16, 8)), None, true)
    );
}

#[test]
fn rewrites_bmp_and_metafile_dib_pictures_like_png() {
    use f_office_paint::{Group, Image, JpegQuality, JpegShare};

    let mono = test_bmp(12, 8, 1, &[[0, 0, 0, 0], [255, 255, 255, 0]], &[0xAA; 32]);
    let photo = noisy_rgb_bmp(64, 32);
    let flat = test_bmp(64, 32, 24, &[], &[180_u8; 64 * 3 * 32]);

    let make_item = |bytes: Arc<[u8]>| {
        Item::Image(ImageItem {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(100),
            height: Length::from_units(100),
            clip: None,
            turn: None,
            image: Image::new(bytes),
        })
    };
    let metafile = Item::Group(Group::new(vec![
        make_item(Arc::clone(&mono)),
        make_item(Arc::clone(&photo)),
    ]));
    let list = DisplayList::new(vec![page(vec![metafile, make_item(Arc::clone(&flat))])]);
    let mut warnings = Warnings::new();
    let out = super::write_pictures_again(
        list,
        Rewriting {
            quality: Some(JpegQuality::new(75).unwrap()),
            jpeg_share: Some(JpegShare::new(380).unwrap()),
            jpeg_sample: None,
            crop: PictureCrop::VisiblePartAtScale,
            alpha_mix: AlphaMix::Plain,
            color_effects: ColorEffectsOrder::AfterResampling,
            resampling: &|(w, h), palette, _| {
                (palette == Some(PaletteClass::OneBit))
                    .then_some(((w / 2, h), Resampler::CentrePixel))
            },
        },
        &mut warnings,
    );
    assert!(warnings.is_empty());

    let [Item::Group(group), Item::Image(out_flat)] = out.pages()[0].items() else {
        panic!("expected metafile group and flat BMP");
    };
    let [Item::Image(out_mono), Item::Image(out_photo)] = group.items.as_slice() else {
        panic!("expected two metafile DIBs");
    };
    assert_eq!(out_mono.image.format, ImageFormat::Png);
    let mono_img = decode_file(
        &out_mono.image.load_bytes().unwrap(),
        ImageFormat::Png,
        MAX_DECODED_BYTES,
    )
    .unwrap();
    assert_eq!((mono_img.width(), mono_img.height()), (6, 8));
    assert_eq!(out_photo.image.format, ImageFormat::Jpeg);
    assert_eq!(out_flat.image.format, ImageFormat::Bmp);
}

#[test]
fn writes_pictures_and_metafile_dibs_inside_clipped_table_cells() {
    use f_office_paint::{Group, GroupClip, GroupPlaces, Image, JpegQuality, JpegShare};

    let fine = jpeg_file();
    let photo = noisy_rgb_bmp(64, 32);
    let dib = Item::Group(Group::new(vec![Item::Image(ImageItem {
        x: Length::ZERO,
        y: Length::ZERO,
        width: Length::from_units(100),
        height: Length::from_units(100),
        clip: None,
        turn: None,
        image: Image::new(photo),
    })]));
    let clip = GroupClip::rect(
        Length::ZERO,
        Length::ZERO,
        Length::from_units(100),
        Length::from_units(50),
    );
    let cell = Item::Group(Group::of_cell(vec![picture(&fine), dib], clip.clone()));
    let mut warnings = Warnings::new();
    let out = super::write_pictures_again(
        DisplayList::new(vec![page(vec![cell])]),
        Rewriting {
            quality: Some(JpegQuality::new(75).unwrap()),
            jpeg_share: Some(JpegShare::new(380).unwrap()),
            jpeg_sample: None,
            crop: PictureCrop::VisiblePartAtScale,
            alpha_mix: AlphaMix::Plain,
            color_effects: ColorEffectsOrder::AfterResampling,
            resampling: &|_, _, _| None,
        },
        &mut warnings,
    );
    assert!(warnings.is_empty());

    let [Item::Group(cell)] = out.pages()[0].items() else {
        panic!("expected cell group");
    };
    assert_eq!(
        (cell.clip.as_ref(), cell.places),
        (Some(&clip), GroupPlaces::Cell)
    );
    let [Item::Image(out_jpeg), Item::Group(out_metafile)] = cell.items.as_slice() else {
        panic!("expected JPEG and metafile inside cell group");
    };
    let jpeg_bytes = out_jpeg.image.load_bytes().unwrap();
    assert_eq!(
        coefficients(&jpeg_bytes, MAX_DECODED_BYTES).unwrap()[0].table[0],
        8
    );
    let [Item::Image(out_dib)] = out_metafile.items.as_slice() else {
        panic!("expected DIB inside metafile group");
    };
    assert_eq!(out_dib.image.format, ImageFormat::Jpeg);
}

/// Builds a 128x64 noisy opaque GIF and a 128x64 noisy RGB TIFF.
fn noisy_gif_and_tiff() -> (Vec<u8>, Vec<u8>) {
    let mut rgba = vec![0_u8; 128 * 64 * 4];
    let mut rgb = vec![0_u8; 128 * 64 * 3];
    let mut state = 0x517C_C1B7_u32;
    for idx in 0..128 * 64 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let r = u8::try_from((state >> 24) & 0xFF).unwrap();
        let g = u8::try_from((state >> 16) & 0xFF).unwrap();
        let b = u8::try_from((state >> 8) & 0xFF).unwrap();
        rgba[idx * 4..idx * 4 + 4].copy_from_slice(&[r, g, b, 255]);
        rgb[idx * 3..idx * 3 + 3].copy_from_slice(&[r, g, b]);
    }
    let mut gif_bytes = Vec::new();
    {
        let mut enc = image::codecs::gif::GifEncoder::new(&mut gif_bytes);
        enc.encode_frame(image::Frame::new(
            image::RgbaImage::from_raw(128, 64, rgba).unwrap(),
        ))
        .unwrap();
    }
    let mut tiff_bytes = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::tiff::TiffEncoder::new(std::io::Cursor::new(&mut tiff_bytes)),
        &rgb,
        128,
        64,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    (gif_bytes, tiff_bytes)
}

#[test]
fn parses_and_rewrites_gif_and_tiff_pictures() {
    use f_office_paint::{Image, JpegQuality, JpegShare};

    let (gif_bytes, tiff_bytes) = noisy_gif_and_tiff();
    let h_gif = super::Header::of(&gif_bytes, ImageFormat::Gif);
    let h_tiff = super::Header::of(&tiff_bytes, ImageFormat::Tiff);
    assert_eq!(
        (h_gif.pixels, h_gif.palette, h_gif.png_rgb),
        (Some((128, 64)), None, true)
    );
    assert_eq!(
        (h_tiff.pixels, h_tiff.palette, h_tiff.png_rgb),
        (Some((128, 64)), None, true)
    );

    let make = |bytes: Vec<u8>| {
        Item::Image(ImageItem {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(100),
            height: Length::from_units(100),
            clip: None,
            turn: None,
            image: Image::new(bytes),
        })
    };
    let mut warnings = Warnings::new();
    let out = super::write_pictures_again(
        DisplayList::new(vec![page(vec![make(gif_bytes), make(tiff_bytes)])]),
        Rewriting {
            quality: Some(JpegQuality::new(75).unwrap()),
            jpeg_share: Some(JpegShare::new(450).unwrap()),
            jpeg_sample: None,
            crop: PictureCrop::VisiblePartAtScale,
            alpha_mix: AlphaMix::Plain,
            color_effects: ColorEffectsOrder::AfterResampling,
            resampling: &|(w, h), _, _| Some(((w / 2, h / 2), Resampler::Filter(COUNT))),
        },
        &mut warnings,
    );
    assert!(warnings.is_empty());
    let [Item::Image(out_gif), Item::Image(out_tiff)] = out.pages()[0].items() else {
        panic!("expected two images");
    };
    assert_eq!(out_gif.image.format, ImageFormat::Jpeg);
    assert_eq!(out_tiff.image.format, ImageFormat::Jpeg);
    let dec_gif = decode(&out_gif.image.load_bytes().unwrap(), MAX_DECODED_BYTES).unwrap();
    let dec_tiff = decode(&out_tiff.image.load_bytes().unwrap(), MAX_DECODED_BYTES).unwrap();
    assert_eq!((dec_gif.width(), dec_gif.height()), (64, 32));
    assert_eq!((dec_tiff.width(), dec_tiff.height()), (64, 32));
}

fn noisy_transparent_pngs(width: u32, height: u32) -> (Arc<[u8]>, Arc<[u8]>) {
    use image::{ImageEncoder, Rgba, RgbaImage};

    let mut rgba_img = RgbaImage::new(width, height);
    let mut state = 1_234_567_u32;
    let mut next = || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ((state >> 16) & 0xFF) as u8
    };
    let mut gray_alpha = Vec::with_capacity((width * height * 2) as usize);
    for row in 0..height {
        for col in 0..width {
            let (red, green, blue) = (next(), next(), next());
            let alpha = match col {
                0..16 => 0,
                16..32 => 128,
                _ => 255,
            };
            let pixel = if alpha == 0 {
                Rgba([180, 120, 60, 0])
            } else {
                Rgba([red, green, blue, alpha])
            };
            rgba_img.put_pixel(col, row, pixel);
            gray_alpha.extend_from_slice(&[red, alpha]);
        }
    }
    let mut rgba_bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut rgba_bytes)
        .write_image(&rgba_img, width, height, image::ExtendedColorType::Rgba8)
        .unwrap();
    let mut ga_bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut ga_bytes)
        .write_image(&gray_alpha, width, height, image::ExtendedColorType::La8)
        .unwrap();
    (rgba_bytes.into(), ga_bytes.into())
}

#[test]
fn writes_transparent_rgba_and_gray_alpha_pngs_via_premultiplied_jpeg_below_share() {
    let (width, height) = (96u32, 64u32);
    let (rgba_arc, ga_arc) = noisy_transparent_pngs(width, height);
    let list = DisplayList::new(vec![page(vec![picture(&rgba_arc), picture(&ga_arc)])]);
    let opts = Rewriting {
        jpeg_share: f_office_paint::JpegShare::new(380),
        ..rewriting(f_office_paint::JpegQuality::new(75), &|_, _, _| None)
    };
    let written = write_pictures_again(list, opts);
    let out_files = files(&written.pages()[0]);
    // Both transparent noisy PNGs are rewritten through black-premultiplied JPEG + un-premultiplied
    // back to RGBA PNG, preserving the exact alpha channel while zeroing alpha==0 RGB.
    assert_ne!(out_files[0], rgba_arc);
    assert_ne!(out_files[1], ga_arc);
    let dec = image::load_from_memory(&out_files[0]).unwrap().to_rgba8();
    assert_eq!(dec.dimensions(), (width, height));
    assert_eq!(dec.get_pixel(4, 4).0, [0, 0, 0, 0]);
    assert_eq!(dec.get_pixel(24, 32).0[3], 128);
    assert_eq!(dec.get_pixel(64, 32).0[3], 255);
}

/// A PNG file of 8 by 2 RGB pixels in columns of one pixel, dark and light by turns.
fn stripes_png() -> Arc<[u8]> {
    let image = image::RgbImage::from_fn(8, 2, |x, _| {
        image::Rgb(if x % 2 == 0 { [60; 3] } else { [200; 3] })
    });
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png.into()
}

#[test]
fn applies_color_effects_before_or_after_resampling_as_the_writer_says() {
    use f_office_paint::{ColorEffect, ImageColor};

    let black_and_white =
        ImageColor::from_effects(vec![ColorEffect::BiLevel { threshold: 50_000 }]);
    let area = LinearLimit::Pixels(std::num::NonZeroU32::new(1).unwrap());
    let written = |order| {
        let mut image = Image::new(stripes_png());
        image.color = black_and_white.clone();
        let item = Item::Image(ImageItem {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(64),
            height: Length::from_units(16),
            clip: None,
            turn: None,
            image,
        });
        let list = write_pictures_again(
            DisplayList::new(vec![page(vec![item])]),
            Rewriting {
                color_effects: order,
                ..rewriting(None, &|(w, h), _, _| {
                    Some(((w / 2, h / 2), Resampler::Filter(area)))
                })
            },
        );
        let Item::Image(out) = &list.pages()[0].items()[0] else {
            panic!("the picture stays a picture");
        };
        let file = out.image.load_bytes().unwrap();
        let samples = decode_file(&file, ImageFormat::Png, MAX_DECODED_BYTES)
            .unwrap()
            .to_rgb8();
        assert_eq!(samples.dimensions(), (4, 1));
        (out.image.color.clone(), samples.into_raw())
    };
    // Black and white first: each written pixel is the mean of a black and a white column, a
    // middle gray, and the picture draws with no effect left.
    let (color, samples) = written(ColorEffectsOrder::BeforeResampling);
    assert_eq!(color, ImageColor::Original);
    assert!(samples.iter().all(|level| (127..=128).contains(level)));
    // The resampling first: the mean of the two columns, which the effect turns white as the
    // picture is drawn.
    let (color, samples) = written(ColorEffectsOrder::AfterResampling);
    assert_eq!(color, black_and_white);
    assert!(samples.iter().all(|&level| level == 130));
}

#[test]
fn vml_color_effects_keep_whole_pixel_crop_and_round_luminance() {
    use f_office_paint::{Clip, ColorEffect, Image, ImageColor};

    // 8x2 RGB PNG: left half dark (15, 15, 15), right half bright (152, 152, 152).
    let raw = image::RgbImage::from_fn(8, 2, |x, _| {
        let v = if x < 4 { 15 } else { 152 };
        image::Rgb([v, v, v])
    });
    let mut png = Vec::new();
    raw.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let png: Arc<[u8]> = png.into();

    let wash = vec![ColorEffect::Luminance {
        bright: 70_000,
        contrast: -70_000,
    }];
    let render_crop = |color: ImageColor| {
        let mut image = Image::new(Arc::clone(&png));
        image.color = color;
        let item = Item::Image(ImageItem {
            x: Length::ZERO,
            y: Length::ZERO,
            width: Length::from_units(80),
            height: Length::from_units(20),
            // Crop left = 1.5 px, right = 1.5 px (fractional bounds [1.5, 0.0, 6.5, 2.0]).
            clip: Some(Clip {
                x: Length::from_units(15),
                y: Length::ZERO,
                width: Length::from_units(50),
                height: Length::from_units(20),
            }),
            turn: None,
            image,
        });
        let list = write_pictures_again(
            DisplayList::new(vec![page(vec![item])]),
            Rewriting {
                crop: PictureCrop::VisiblePartAtScale,
                color_effects: ColorEffectsOrder::BeforeResampling,
                ..rewriting(None, &|_, _, _| None)
            },
        );
        let Item::Image(out) = &list.pages()[0].items()[0] else {
            panic!("expected image item");
        };
        let bytes = out.image.load_bytes().unwrap();
        let mut rgba = decode_file(&bytes, ImageFormat::Png, MAX_DECODED_BYTES)
            .unwrap()
            .to_rgba8();
        out.image.color.apply(rgba.as_mut());
        assert_eq!(rgba.dimensions(), (5, 2));
        (0..5).map(|x| rgba.get_pixel(x, 0)[0]).collect::<Vec<_>>()
    };

    // VML whole-pixel crop starts at round(1.5)=2 with width 5 -> [15, 15, 152, 152, 152],
    // rounded half-up under washout -> 210 and 251 with zero sub-pixel blur.
    assert_eq!(
        render_crop(ImageColor::from_vml_effects(wash.clone())),
        vec![210, 210, 251, 251, 251]
    );
    // DrawingML fractional crop sub-pixel blurs across the step edge and truncates luminance.
    let dml = render_crop(ImageColor::from_effects(wash));
    assert_eq!(dml[0], 209);
    assert_eq!(dml[4], 250);
    assert_ne!(dml[2], 250);
}
