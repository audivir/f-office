//! `foffice convert`: a PDF file of every page, or a PNG image of each page, written as files,
//! or, when the call names no output file or folder, page images that the result carries.

use std::io::Write as _;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use f_office::{Document, FontDatabase, Page};
use f_office_raster::{PixelRegion, RasterError, Rasterizer};
use serde::Serialize;

use crate::Done;
use crate::args::{ConvertArgs, MarkupArg, OutputKind, PageRange, PageRegion};
use crate::context::Context;
use crate::document;
use crate::failure::{Choice, ErrorKind, Failure, Piece, text};
use crate::files::{commit, png, prepare_outputs, stem, write_page_png, write_region_png};
use crate::limits::{MAX_DPI, check_dpi};
use crate::next::Next;
use crate::output::{Format, Notes, Out, escaped, stop_if_cancelled};
use crate::pages::{POINTS_PER_INCH, out_of_range, page_span};

/// The resolution of page images when a call names none, in pixels per inch.
pub(crate) const DEFAULT_DPI: u32 = 96;

/// The most page images that one result carries, so that one result does not fill the agent's
/// context: about 13,000 tokens of images at 96 pixels per inch.
pub(crate) const MAX_IMAGE_PAGES: usize = 8;

/// The highest resolution of images that a result carries, in pixels per inch: a US Letter page
/// is then 1,700 × 2,200 pixels, and clients scale larger images down.
pub(crate) const MAX_IMAGE_DPI: u32 = 200;

/// The sides of a US Letter page at [`MAX_IMAGE_DPI`], 1,700 × 2,200 pixels, whose pixels are
/// the most that the image of a page region has, at any resolution up to [`MAX_DPI`].
const REGION_PIXELS_AS: (u64, u64) = (1_700, 2_200);

/// What `convert` is asked for.
#[derive(Debug)]
pub(crate) struct ConvertRequest {
    /// The DOCX file.
    pub(crate) file: PathBuf,
    /// What to write.
    pub(crate) to: OutputKind,
    /// The PDF file to write, in place of `NAME.pdf` in `outdir`.
    pub(crate) out: Option<PathBuf>,
    /// The folder of the output files. Without it and without `out`, the result carries the
    /// page images, and no file is written.
    pub(crate) outdir: Option<PathBuf>,
    /// The pages of the page images, or every page.
    pub(crate) pages: Option<PageRange>,
    /// The resolution of the page images, in pixels per inch, when the call names one.
    pub(crate) dpi: Option<NonZeroU32>,
    /// The part of the one page of `pages` that the image shows, or the whole page.
    pub(crate) region: Option<PageRegion>,
    /// Markup display mode for tracked changes and comments.
    pub(crate) markup_mode: MarkupArg,
    /// Whether to write over output files that exist.
    pub(crate) overwrite: bool,
}

impl ConvertRequest {
    /// The request for one input file from `args`.
    pub(crate) fn of_single(file: PathBuf, args: &ConvertArgs) -> Self {
        Self {
            file,
            to: args.to,
            out: args.out.clone(),
            outdir: Some(args.outdir.clone()),
            pages: args.pages,
            dpi: args.dpi,
            region: args.region,
            markup_mode: args.markup_mode,
            overwrite: args.overwrite,
        }
    }
}

/// The reply of `convert`: the written files, or the size of each page image of the result.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct ConvertReply {
    /// The pages of the document.
    pub(crate) page_count: usize,
    /// The written files, in page order.
    pub(crate) files: Vec<WrittenFile>,
    /// The page images that the result carries, in page order, when the call names no output
    /// file or folder.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) pages: Vec<PageImage>,
    /// What the call wrote.
    #[serde(skip)]
    pub(crate) to: OutputKind,
}

/// The size of the image of one page that the result carries.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct PageImage {
    /// The page, from 1.
    pub(crate) page: usize,
    /// The width of its image, in pixels.
    pub(crate) width_px: u32,
    /// The height of its image, in pixels.
    pub(crate) height_px: u32,
    /// The part of the page that the image shows, in points from the page's top left corner,
    /// when the call names a region: the region widened to whole pixels and cut at the page's
    /// edges.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) region: Option<PageRegion>,
}

/// What `convert` gives: the reply and the next step, and the PNG file of each page image of
/// the reply's `pages`.
pub(crate) struct Converted {
    /// The reply and the next step.
    pub(crate) done: Done<ConvertReply>,
    /// The PNG file of each page image that the result carries, in page order.
    pub(crate) images: Vec<Vec<u8>>,
}

/// A file that `convert` wrote.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub(crate) enum WrittenFile {
    /// The image of one page.
    Page {
        /// The file.
        path: PathBuf,
        /// The page, from 1.
        page: usize,
    },
    /// A PDF file of every page.
    Pdf {
        /// The file.
        path: PathBuf,
        /// The number of pages.
        pages: usize,
    },
    /// An OOXML DOCX file converted from a legacy `.doc` (or verified `.docx`).
    Docx {
        /// The file.
        path: PathBuf,
    },
}

/// Runs `foffice convert`.
///
/// # Errors
///
/// When [`execute`] or batch conversion fails.
pub(crate) fn run(args: &ConvertArgs, context: &Context, out: &mut Out<'_>) -> Result<(), Failure> {
    if let [single] = args.file.as_slice()
        && !context.files().is_folder(single)
    {
        let Converted { done, .. } = execute(
            &ConvertRequest::of_single(single.clone(), args),
            context,
            out,
        )?;
        print(&done.reply, out);
        if let Some(next) = &done.next {
            out.next(next.command_line());
        }
        return Ok(());
    }
    crate::convert_batch::run_batch(args, context, out)
}

/// Validates `--to` against `--pages`, `--dpi`, and `--out`.
pub(crate) fn validate_output_options(
    to: OutputKind,
    pages: Option<PageRange>,
    dpi: Option<NonZeroU32>,
    has_out: bool,
) -> Result<(), Failure> {
    if to != OutputKind::Png && pages.is_some() {
        let what = if to == OutputKind::Docx {
            "a DOCX file holds the whole document"
        } else {
            "a PDF file holds every page"
        };
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                Piece::Choice(Choice::Pages),
                text(format!(" chooses page images, and {what}: use ")),
                Piece::Choice(Choice::ToPng),
                text(", or leave out "),
                Piece::Choice(Choice::Pages),
            ],
        ));
    }
    if to != OutputKind::Png && dpi.is_some() {
        let what = if to == OutputKind::Docx {
            "a DOCX file has none"
        } else {
            "a PDF file has none"
        };
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                Piece::Choice(Choice::Dpi),
                text(format!(
                    " is the resolution of page images, and {what}: use "
                )),
                Piece::Choice(Choice::ToPng),
                text(", or leave out "),
                Piece::Choice(Choice::Dpi),
            ],
        ));
    }
    if to == OutputKind::Png && has_out {
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                Piece::Choice(Choice::Out),
                text(" names one PDF file: use "),
                Piece::Choice(Choice::Outdir),
                text(" DIR for PNG page images"),
            ],
        ));
    }
    Ok(())
}

/// Writes the files of `request`, or draws its page images into the result when it names no
/// output file or folder, with the warnings on `notes`.
///
/// # Errors
///
/// When the request asks for pages of a PDF file or for one file of page images, the document
/// does not open, the pages are out of range, the files cannot be made, or an output file exists
/// without `overwrite` or cannot be written; when a region is not one box on the one page of
/// the request's pages or has more pixels than the image of a region may have; and for page
/// images in the result, when the request asks for a PDF file, for more than
/// [`MAX_IMAGE_PAGES`] pages or a resolution above [`MAX_IMAGE_DPI`] for whole pages.
pub(crate) fn execute(
    request: &ConvertRequest,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Converted, Failure> {
    validate_output_options(
        request.to,
        request.pages,
        request.dpi,
        request.out.is_some(),
    )?;
    check_region(request)?;
    let outdir = match (&request.outdir, &request.out) {
        (Some(outdir), _) => outdir.clone(),
        (None, Some(out)) => folder_of(out),
        (None, None) => return draw_into_result(request, context, notes),
    };
    if let Some(dpi) = request.dpi {
        check_dpi(dpi, MAX_DPI)?;
    }
    context.files().check_allowed(&request.file)?;
    (context.files()).check_allowed(request.out.as_deref().unwrap_or(&outdir))?;
    let stem = stem(&request.file);
    if request.to == OutputKind::Docx {
        let files = write_docx(request, &outdir, &stem, context, notes)?;
        let next_file = files
            .first()
            .map_or_else(|| request.file.clone(), |f| f.path().clone());
        return Ok(Converted {
            done: Done {
                reply: ConvertReply {
                    page_count: 0,
                    files,
                    pages: Vec::new(),
                    to: request.to,
                },
                next: Some(Next::Read { file: next_file }),
            },
            images: Vec::new(),
        });
    }
    let document =
        document::open_with_markup(&request.file, request.markup_mode.into(), context, notes)?;
    let files = match request.to {
        OutputKind::Pdf => write_pdf(&document, request, &outdir, &stem, context, notes)?,
        OutputKind::Png => write_page_images(&document, request, (&outdir, &stem), context, notes)?,
        OutputKind::Docx => Vec::new(),
    };
    Ok(Converted {
        done: Done {
            reply: ConvertReply {
                page_count: document.page_count(),
                files,
                pages: Vec::new(),
                to: request.to,
            },
            next: Some(Next::Read {
                file: request.file.clone(),
            }),
        },
        images: Vec::new(),
    })
}

/// The folder of the file `path`: its parent, or the working folder.
fn folder_of(path: &Path) -> PathBuf {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf()
}

/// Draws the pages of `request` as PNG images that the result carries, and writes no file, with
/// the warnings and the progress on `notes`.
fn draw_into_result(
    request: &ConvertRequest,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Converted, Failure> {
    if request.to != OutputKind::Png {
        let what = if request.to == OutputKind::Docx {
            "a DOCX file"
        } else {
            "a PDF file"
        };
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                text(format!("{what} goes to a file: give ")),
                Piece::Choice(Choice::Out),
                text(" or "),
                Piece::Choice(Choice::Outdir),
            ],
        ));
    }
    let dpi = request
        .dpi
        .unwrap_or(NonZeroU32::new(DEFAULT_DPI).unwrap_or(NonZeroU32::MIN));
    let most_dpi = if request.region.is_some() {
        MAX_DPI
    } else {
        MAX_IMAGE_DPI
    };
    check_dpi(dpi, most_dpi)?;
    if let Some(pages) = request.pages {
        check_image_pages(pages.last().get() - pages.first().get() + 1)?;
    }
    context.files().check_allowed(&request.file)?;
    let document =
        document::open_with_markup(&request.file, request.markup_mode.into(), context, notes)?;
    let count = document.page_count();
    let span = page_span(request.pages, count)?;
    let total = span.clone().count();
    check_image_pages(total)?;
    let next = PageRange::new(*span.start(), *span.end()).map(|pages| Next::ReadPages {
        file: request.file.clone(),
        pages,
    });
    let fonts = document.fonts();
    let mut rasterizer = Rasterizer::new();
    let mut pages = Vec::with_capacity(total);
    let mut images = Vec::with_capacity(total);
    for number in span {
        stop_if_cancelled(notes)?;
        let page = number
            .checked_sub(1)
            .and_then(|index| document.page(index))
            .ok_or_else(|| out_of_range(number, count))?;
        let (image, file) = draw_image(
            &mut rasterizer,
            (page, number),
            fonts,
            (dpi.get(), request.region),
            notes,
        )?;
        pages.push(image);
        images.push(file);
        notes.progress(pages.len(), total);
    }
    Ok(Converted {
        done: Done {
            reply: ConvertReply {
                page_count: count,
                files: Vec::new(),
                pages,
                to: request.to,
            },
            next,
        },
        images,
    })
}

/// Draws `page`, the page `number`, with `fonts` at `dpi`, or only its part `region`, as an image
/// that a result carries: its size and its PNG file, with the warnings on `notes`.
fn draw_image(
    rasterizer: &mut Rasterizer,
    (page, number): (&Page, usize),
    fonts: &FontDatabase,
    (dpi, region): (u32, Option<PageRegion>),
    notes: &mut dyn Notes,
) -> Result<(PageImage, Vec<u8>), Failure> {
    let pixels = (region.map(|region| region_pixels(region, (page, number), dpi))).transpose()?;
    let drawn = match pixels {
        Some(pixels) => rasterizer.render_region(page, fonts, pixels, dpi),
        None => rasterizer.render_page(page, fonts, dpi),
    }
    .map_err(|error| cannot_draw(number, dpi, &error))?;
    notes.drawing_warnings(&drawn.warnings);
    let image = PageImage {
        page: number,
        width_px: drawn.value.width(),
        height_px: drawn.value.height(),
        region: pixels.map(|pixels| shown_part(pixels, dpi)),
    };
    Ok((image, png(&drawn.value, number)?))
}

/// The failure of the page `number`, which cannot be drawn at `dpi` for `error`.
fn cannot_draw(number: usize, dpi: u32, error: &RasterError) -> Failure {
    Failure::of(
        ErrorKind::Render,
        vec![
            text(format!(
                "page {number} cannot be drawn at {dpi} pixels per inch: {error}: choose a lower "
            )),
            Piece::Choice(Choice::Dpi),
            text(", or report the file to F-Office"),
        ],
    )
}

/// Checks that the region of `request`, when it names one, is a part of one page image.
fn check_region(request: &ConvertRequest) -> Result<(), Failure> {
    if request.region.is_none() {
        return Ok(());
    }
    if request.to != OutputKind::Png {
        let what = if request.to == OutputKind::Docx {
            "a DOCX file holds the whole document"
        } else {
            "a PDF file holds whole pages"
        };
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                Piece::Choice(Choice::Region),
                text(format!(" is a part of a page image, and {what}: use ")),
                Piece::Choice(Choice::ToPng),
                text(", or leave out "),
                Piece::Choice(Choice::Region),
            ],
        ));
    }
    if (request.pages).is_some_and(|pages| pages.first() == pages.last()) {
        return Ok(());
    }
    Err(Failure::of(
        ErrorKind::Usage,
        vec![
            Piece::Choice(Choice::Region),
            text(" is a part of one page: give "),
            Piece::Choice(Choice::Pages),
            text(" with one page"),
        ],
    ))
}

/// The pixels at `dpi` of `region` on `page`, the page `number`: each pixel that the box
/// touches, cut at the page's edges.
///
/// # Errors
///
/// When the box is not finite or has no width or height, lies outside the page, or has more
/// pixels than a US Letter page at [`MAX_IMAGE_DPI`].
fn region_pixels(
    region: PageRegion,
    (page, number): (&Page, usize),
    dpi: u32,
) -> Result<PixelRegion, Failure> {
    let PageRegion {
        left_pt,
        top_pt,
        width_pt,
        height_pt,
    } = region;
    let finite = [left_pt, top_pt, width_pt, height_pt]
        .iter()
        .all(|value| value.is_finite());
    if !finite || width_pt <= 0.0 || height_pt <= 0.0 {
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                Piece::Choice(Choice::Region),
                text(format!(
                    " of {left_pt}, {top_pt}, {width_pt} and {height_pt} points is not a box: \
                     give finite numbers and a width and a height above 0"
                )),
            ],
        ));
    }
    let (page_width, page_height) =
        f_office_raster::page_size(page, dpi).map_err(|error| cannot_draw(number, dpi, &error))?;
    // Multiplied before the division, so that a box of whole points at a whole resolution
    // gives whole pixels without a rounding error.
    let edge = |points: f64, round: fn(f64) -> f64, side: u32| {
        let pixels = points * f64::from(dpi) / POINTS_PER_INCH;
        whole_pixels(round(pixels).clamp(0.0, f64::from(side)))
    };
    let (left, right) = (
        edge(left_pt, f64::floor, page_width),
        edge(left_pt + width_pt, f64::ceil, page_width),
    );
    let (top, bottom) = (
        edge(top_pt, f64::floor, page_height),
        edge(top_pt + height_pt, f64::ceil, page_height),
    );
    if right <= left || bottom <= top {
        return Err(Failure::of(
            ErrorKind::Usage,
            vec![
                Piece::Choice(Choice::Region),
                text(format!(
                    " lies outside page {number}, which is {} × {} points: give a box on the \
                     page, in points from its top left corner",
                    page.width().points_f64(),
                    page.height().points_f64()
                )),
            ],
        ));
    }
    let (width, height) = (right - left, bottom - top);
    let (most_width, most_height) = REGION_PIXELS_AS;
    if u64::from(width) * u64::from(height) > most_width * most_height {
        return Err(Failure::of(
            ErrorKind::LimitExceeded,
            vec![
                text(format!(
                    "the region is {width} × {height} pixels at {dpi} pixels per inch, more than \
                     the pixels of a page of {most_width} × {most_height} that the image of a \
                     region may have: give a smaller "
                )),
                Piece::Choice(Choice::Region),
                text(" or a lower "),
                Piece::Choice(Choice::Dpi),
            ],
        ));
    }
    Ok(PixelRegion {
        x: left,
        y: top,
        width,
        height,
    })
}

/// `value`, a whole number of pixels from 0 to a side of a page, as an integer.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is a whole number from 0 to a side of a page in pixels, which is a u32"
)]
fn whole_pixels(value: f64) -> u32 {
    value as u32
}

/// The part of a page that the pixels `pixels` at `dpi` show, in points from the page's top
/// left corner.
fn shown_part(pixels: PixelRegion, dpi: u32) -> PageRegion {
    let points = |pixels: u32| f64::from(pixels) * POINTS_PER_INCH / f64::from(dpi);
    PageRegion {
        left_pt: points(pixels.x),
        top_pt: points(pixels.y),
        width_pt: points(pixels.width),
        height_pt: points(pixels.height),
    }
}

/// Checks that `total` page images fit in one result.
fn check_image_pages(total: usize) -> Result<(), Failure> {
    if total <= MAX_IMAGE_PAGES {
        return Ok(());
    }
    Err(Failure::of(
        ErrorKind::LimitExceeded,
        vec![
            text(format!(
                "{total} pages are more than the {MAX_IMAGE_PAGES} page images of one result: \
                 give fewer "
            )),
            Piece::Choice(Choice::Pages),
            text(" and call again for the rest, or give "),
            Piece::Choice(Choice::Outdir),
            text(" to write them as files"),
        ],
    ))
}

fn output_unwritable(path: &Path, error: &std::io::Error) -> Failure {
    Failure::new(
        ErrorKind::OutputUnwritable,
        format!("cannot write {}: {error}", path.display()),
    )
}

/// Writes an OOXML DOCX file of `request.file` (converting a legacy Word 97-2003 `.doc` input
/// via [`f_office::doc_to_docx`], or validating an existing `.docx`) to `request.out` or
/// `STEM.docx` in `outdir`.
pub(crate) fn write_docx(
    request: &ConvertRequest,
    outdir: &Path,
    stem: &str,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Vec<WrittenFile>, Failure> {
    let (dir, path) = match &request.out {
        Some(path) => (folder_of(path), path.clone()),
        None => (outdir.to_path_buf(), outdir.join(format!("{stem}.docx"))),
    };
    let raw = document::read(&request.file, context)?;
    let docx_bytes = if f_office::is_ole_compound_file(&raw) {
        f_office::doc_to_docx(&raw)
            .map_err(|error| Failure::of_package(&request.file, &f_office::Error::Doc(error)))?
    } else {
        let layered = context.layered()?;
        let opened = f_office::UnlaidDocument::open(&raw, &f_office::Options::default())
            .map_err(|error| Failure::of_document(&request.file, &error, layered))?;
        notes.warnings(&opened.warnings);
        raw
    };
    let files = context.files();
    prepare_outputs(files, std::slice::from_ref(&path), &dir, request.overwrite)?;
    let mut stage = files.stage();
    let mut writer = stage
        .create(&path)
        .map_err(|error| output_unwritable(&path, &error))?;
    writer
        .write_all(&docx_bytes)
        .map_err(|error| output_unwritable(&path, &error))?;
    writer
        .flush()
        .map_err(|error| output_unwritable(&path, &error))?;
    drop(writer);
    stop_if_cancelled(notes)?;
    commit(stage)?;
    Ok(vec![WrittenFile::Docx { path }])
}

/// Writes the PDF file of `document` to `request.out`, or to `STEM.pdf` in `outdir`, with the
/// warnings of the writer on `notes`.
pub(crate) fn write_pdf(
    document: &Document,
    request: &ConvertRequest,
    outdir: &Path,
    stem: &str,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Vec<WrittenFile>, Failure> {
    let (dir, path) = match &request.out {
        Some(path) => (folder_of(path), path.clone()),
        None => (outdir.to_path_buf(), outdir.join(format!("{stem}.pdf"))),
    };
    let files = context.files();
    prepare_outputs(files, std::slice::from_ref(&path), &dir, request.overwrite)?;
    let mut stage = files.stage();
    let mut writer = stage
        .create(&path)
        .map_err(|error| output_unwritable(&path, &error))?;
    let pdf = match document.write_pdf_to(&mut writer) {
        Ok(pdf) => pdf,
        Err(error) => {
            return Err(Failure::of_document(
                &request.file,
                &error,
                context.layered()?,
            ));
        }
    };
    writer
        .flush()
        .map_err(|error| output_unwritable(&path, &error))?;
    drop(writer);
    stop_if_cancelled(notes)?;
    commit(stage)?;
    notes.warnings(&pdf.warnings);
    Ok(vec![WrittenFile::Pdf {
        path,
        pages: document.page_count(),
    }])
}

/// Renders and streams each requested page image, or the image of the request's region, directly
/// to the file store in `outdir`, named after `stem`, without buffering all PNG files in memory,
/// checking existing files up front so `--overwrite` rules remain atomic.
pub(crate) fn write_page_images(
    document: &Document,
    request: &ConvertRequest,
    (outdir, stem): (&Path, &str),
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Vec<WrittenFile>, Failure> {
    let fonts = document.fonts();
    let count = document.page_count();
    let span = page_span(request.pages, count)?;
    let digits = count.to_string().len();
    let targets: Vec<(usize, PathBuf)> = span
        .map(|number| (number, outdir.join(format!("{stem}-{number:0digits$}.png"))))
        .collect();
    let paths: Vec<PathBuf> = targets.iter().map(|(_, path)| path.clone()).collect();
    let files = context.files();
    prepare_outputs(files, &paths, outdir, request.overwrite)?;

    let dpi = request.dpi.map_or(DEFAULT_DPI, NonZeroU32::get);
    let mut rasterizer = Rasterizer::new();
    let mut reported = Vec::with_capacity(targets.len());
    let mut stage = files.stage();
    let total = targets.len();
    for (number, path) in targets {
        stop_if_cancelled(notes)?;
        let page = number
            .checked_sub(1)
            .and_then(|index| document.page(index))
            .ok_or_else(|| out_of_range(number, count))?;
        let warnings = match request.region {
            Some(region) => write_region_png(
                (&mut *stage, &path),
                page,
                fonts,
                (dpi, region_pixels(region, (page, number), dpi)?),
                (&request.file, number),
                &mut rasterizer,
            )?,
            None => write_page_png(
                (&mut *stage, &path),
                page,
                fonts,
                dpi,
                (&request.file, number),
                &mut rasterizer,
            )?,
        };
        notes.drawing_warnings(&warnings);
        reported.push(WrittenFile::Page { path, page: number });
        notes.progress(reported.len(), total);
    }
    stop_if_cancelled(notes)?;
    commit(stage)?;
    Ok(reported)
}

/// Writes the reply in the format of `out`.
pub(crate) fn print(reply: &ConvertReply, out: &mut Out<'_>) {
    match out.format {
        Format::Json => out.reply(reply),
        Format::Quiet => {
            for file in &reply.files {
                out.data(file.path().display());
            }
        }
        Format::Agent => {
            out.data(match reply.to {
                OutputKind::Pdf => "path\tpages",
                OutputKind::Png => "path\tpage",
                OutputKind::Docx => "path",
            });
            for file in &reply.files {
                match file {
                    WrittenFile::Page { path, page } => {
                        let path = path.to_string_lossy();
                        out.data(format_args!("{}\t{page}", escaped(&path)));
                    }
                    WrittenFile::Pdf { path, pages } => {
                        let path = path.to_string_lossy();
                        out.data(format_args!("{}\t{pages}", escaped(&path)));
                    }
                    WrittenFile::Docx { path } => {
                        let path = path.to_string_lossy();
                        out.data(escaped(&path));
                    }
                }
            }
        }
        Format::Human => {
            let p = out.palette();
            for file in &reply.files {
                match file {
                    WrittenFile::Page { path, page } => {
                        out.data(format_args!(
                            "{}  {}",
                            p.success(path.display()),
                            p.dim(format_args!("page {page}"))
                        ));
                    }
                    WrittenFile::Pdf { path, pages } => {
                        out.data(format_args!(
                            "{}  {}",
                            p.success(path.display()),
                            p.dim(format_args!("{pages} pages"))
                        ));
                    }
                    WrittenFile::Docx { path } => {
                        out.data(format_args!(
                            "{}  {}",
                            p.success(path.display()),
                            p.dim("docx")
                        ));
                    }
                }
            }
        }
    }
}

impl WrittenFile {
    /// The file's path.
    pub(crate) const fn path(&self) -> &PathBuf {
        match self {
            Self::Page { path, .. } | Self::Pdf { path, .. } | Self::Docx { path } => path,
        }
    }
}
