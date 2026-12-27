//! The pixels of a vertically reflected shape or text run: rasterizes its outlines with 8-sample
//! antialiasing, clips coverage above `clip_y`, applies the linear vertical opacity fade from
//! `fade_start_y` to `fade_end_y`, blurs with a separable Gaussian, and paints in one color.

use crate::params::{MOST_BLUR_PIXELS, MOST_STROKE_PIXELS};
use crate::shadow::{alpha, blur, pixels, rasterize_outline, rasterize_outlines};
use crate::soft_edge::sample_bilinear;
use crate::{
    ColoredLayer, DrawError, MaskFormat, Reflection, ReflectionContent, Rgba, SoftEdgeBorder,
    SurfaceReflection, WHOLE,
};

/// Draws a [`SurfaceReflection`] (raster picture or multi-color vector layers) into straight RGBA
/// pixels of size `(width, height)`.
pub(crate) fn draw_surface<F>(
    (width, height): (u32, u32),
    sr: &SurfaceReflection,
    max_bytes: u64,
    decode_rgba: F,
) -> Result<Vec<u8>, DrawError>
where
    F: FnOnce(MaskFormat, &[u8], u64) -> Result<Rgba, DrawError>,
{
    let columns = usize::try_from(width).map_err(|_| DrawError::Limit)?;
    let rows = usize::try_from(height).map_err(|_| DrawError::Limit)?;
    let sigma = pixels(sr.blur.0);
    if !(0.0..=MOST_BLUR_PIXELS).contains(&sigma) {
        return Err(DrawError::Unfit);
    }
    let mut premul = match &sr.content {
        ReflectionContent::Picture {
            format,
            data,
            crop,
            border,
            clip,
            pad_x,
            pad_y,
            content_width,
            content_height,
        } => {
            let spec = PictureMirrorSpec {
                crop: *crop,
                border: *border,
                clip: clip.as_ref(),
                box_px: [
                    pixels(pad_x.0),
                    pixels(pad_y.0),
                    pixels(content_width.0),
                    pixels(content_height.0),
                ],
            };
            let src = decode_rgba(*format, data, max_bytes)?;
            render_mirrored_picture((columns, rows), &src, &spec)?
        }
        ReflectionContent::Layers(layers) => render_layers((columns, rows), layers)?,
    };
    apply_vertical_fade(
        &mut premul,
        (columns, rows),
        pixels(sr.fade_start_y.0),
        pixels(sr.fade_end_y.0),
        (
            f64::from(sr.start_opacity.0.min(WHOLE)) / f64::from(WHOLE),
            f64::from(sr.end_opacity.0.min(WHOLE)) / f64::from(WHOLE),
        ),
    );
    if sigma > 0.0 {
        premul = blur_premultiplied(premul, (columns, rows), sigma);
    }
    Ok(unpremultiply(&premul))
}

struct PictureMirrorSpec<'a> {
    crop: [i32; 4],
    border: Option<SoftEdgeBorder>,
    clip: Option<&'a crate::Outline>,
    box_px: [f64; 4],
}

/// Writes one straight `[red, green, blue, alpha]` pixel into premultiplied float channels.
fn store_premultiplied(chs: &mut [Vec<f64>; 4], idx: usize, [red, green, blue, alpha]: [u8; 4]) {
    let alpha_f = f64::from(alpha) / 255.0;
    let values = [
        (f64::from(red) / 255.0) * alpha_f,
        (f64::from(green) / 255.0) * alpha_f,
        (f64::from(blue) / 255.0) * alpha_f,
        alpha_f,
    ];
    for (channel, value) in chs.iter_mut().zip(values) {
        if let Some(slot) = channel.get_mut(idx) {
            *slot = value;
        }
    }
}

struct MirrorInputs {
    src_size: (usize, usize),
    border: Option<(f64, [u8; 3])>,
}

/// Validates `src`'s dimensions and extracts any optional border `(width_px, rgb)`.
fn validate_mirror_inputs(
    src: &Rgba,
    border: Option<SoftEdgeBorder>,
) -> Result<MirrorInputs, DrawError> {
    let src_w = usize::try_from(src.width).map_err(|_| DrawError::Limit)?;
    let src_h = usize::try_from(src.height).map_err(|_| DrawError::Limit)?;
    let expected = src_w
        .checked_mul(src_h)
        .and_then(|count| count.checked_mul(4))
        .ok_or(DrawError::Limit)?;
    if src_w == 0 || src_h == 0 || src.pixels.len() != expected {
        return Err(DrawError::Unfit);
    }
    let resolved = border
        .map(|item| {
            let bw = pixels(item.width.0);
            if !(0.0..=MOST_STROKE_PIXELS).contains(&bw) {
                return Err(DrawError::Unfit);
            }
            Ok((bw, item.color))
        })
        .transpose()?;
    Ok(MirrorInputs {
        src_size: (src_w, src_h),
        border: resolved,
    })
}

/// Multiplies all premultiplied channels by the antialiased coverage mask of `clip`.
fn apply_clip_mask(
    chs: &mut [Vec<f64>; 4],
    size: (usize, usize),
    clip: &crate::Outline,
) -> Result<(), DrawError> {
    let mask = rasterize_outline(size, clip)?;
    for channel in chs {
        for (dst, &weight) in channel.iter_mut().zip(&mask) {
            *dst *= weight;
        }
    }
    Ok(())
}

/// Samples one pixel of the mirrored picture or its border at local offset `(local_x, local_y)`.
fn sample_mirrored_pixel(
    src: (&[u8], (usize, usize)),
    (local_x, local_y): (f64, f64),
    (cw, ch): (f64, f64),
    border: Option<(f64, [u8; 3])>,
    uv: [f64; 4],
) -> [u8; 4] {
    let bw = border.map_or(0.0, |(width, _)| width);
    let (inner_w, inner_h) = (cw - 2.0 * bw, ch - 2.0 * bw);
    let in_x = inner_w > 0.0 && local_x >= bw && local_x < cw - bw;
    let in_y = inner_h > 0.0 && local_y >= bw && local_y < ch - bw;
    if in_x && in_y {
        let sample_u = uv[0] + ((local_x - bw) / inner_w) * uv[1];
        let sample_v = uv[2] + (1.0 - (local_y - bw) / inner_h) * uv[3];
        sample_bilinear(src.0, src.1, (sample_u, sample_v))
    } else if let Some((_, color)) = border {
        [color[0], color[1], color[2], 255]
    } else {
        [0, 0, 0, 0]
    }
}

/// Resamples `src` vertically mirrored inside `spec.box_px = [pad_x, pad_y, cw, ch]`, with its
/// optional outside border and clip outline, returning premultiplied RGBA floats (`0.0..=1.0`).
#[expect(
    clippy::cast_precision_loss,
    reason = "picture dimensions are far below 2^52"
)]
fn render_mirrored_picture(
    (columns, rows): (usize, usize),
    src: &Rgba,
    spec: &PictureMirrorSpec<'_>,
) -> Result<[Vec<f64>; 4], DrawError> {
    let MirrorInputs { src_size, border } = validate_mirror_inputs(src, spec.border)?;
    let [pad_x, pad_y, cw, ch] = spec.box_px;
    let whole = f64::from(WHOLE);
    let [cl, ct, cr, cb] = spec.crop.map(f64::from);
    let uv = [
        cl / whole,
        (whole - cl - cr) / whole,
        ct / whole,
        (whole - ct - cb) / whole,
    ];
    let pixel_count = columns.checked_mul(rows).ok_or(DrawError::Limit)?;
    let mut chs = [
        vec![0.0; pixel_count],
        vec![0.0; pixel_count],
        vec![0.0; pixel_count],
        vec![0.0; pixel_count],
    ];
    for row in 0..rows {
        let local_y = (row as f64 + 0.5) - pad_y;
        if !(0.0..ch).contains(&local_y) {
            continue;
        }
        for col in 0..columns {
            let local_x = (col as f64 + 0.5) - pad_x;
            if !(0.0..cw).contains(&local_x) {
                continue;
            }
            let rgba = sample_mirrored_pixel(
                (&src.pixels, src_size),
                (local_x, local_y),
                (cw, ch),
                border,
                uv,
            );
            store_premultiplied(&mut chs, row * columns + col, rgba);
        }
    }
    if let Some(clip) = spec.clip {
        apply_clip_mask(&mut chs, (columns, rows), clip)?;
    }
    Ok(chs)
}

/// Composites colored vector layers back-to-front into premultiplied RGBA channels (`0.0..=1.0`).
fn render_layers(
    (columns, rows): (usize, usize),
    layers: &[ColoredLayer],
) -> Result<[Vec<f64>; 4], DrawError> {
    let n = columns.checked_mul(rows).ok_or(DrawError::Limit)?;
    let mut chs = [vec![0.0; n], vec![0.0; n], vec![0.0; n], vec![0.0; n]];
    for layer in layers {
        let cover = rasterize_outline((columns, rows), &layer.outline)?;
        let op = f64::from(layer.opacity.0.min(WHOLE)) / f64::from(WHOLE);
        let [sr, sg, sb] = layer.color.map(|c| f64::from(c) / 255.0);
        for (idx, &cov) in cover.iter().enumerate() {
            let sa = cov * op;
            if sa <= 0.0 {
                continue;
            }
            let inv = 1.0 - sa;
            if let Some(d) = chs[0].get_mut(idx) {
                *d = sr * sa + *d * inv;
            }
            if let Some(d) = chs[1].get_mut(idx) {
                *d = sg * sa + *d * inv;
            }
            if let Some(d) = chs[2].get_mut(idx) {
                *d = sb * sa + *d * inv;
            }
            if let Some(d) = chs[3].get_mut(idx) {
                *d = sa + *d * inv;
            }
        }
    }
    Ok(chs)
}

/// Scales all 4 premultiplied RGBA channels by the linear vertical opacity ramp.
#[expect(
    clippy::cast_precision_loss,
    reason = "row indices of an effect picture are far below 2^52"
)]
fn apply_vertical_fade(
    chs: &mut [Vec<f64>; 4],
    (columns, _rows): (usize, usize),
    fade_start: f64,
    fade_end: f64,
    (start_op, end_op): (f64, f64),
) {
    let span = fade_end - fade_start;
    let stride = columns.max(1);
    for ch in chs.iter_mut() {
        for (row, slice) in ch.chunks_mut(stride).enumerate() {
            let y = row as f64 + 0.5;
            let t = if span <= 0.0 {
                if y <= fade_start { 0.0 } else { 1.0 }
            } else {
                ((y - fade_start) / span).clamp(0.0, 1.0)
            };
            let w = start_op + (end_op - start_op) * t;
            for v in slice {
                *v *= w;
            }
        }
    }
}

/// Applies separable Gaussian blur independently to each premultiplied RGBA channel.
fn blur_premultiplied(
    [r, g, b, a]: [Vec<f64>; 4],
    size: (usize, usize),
    sigma: f64,
) -> [Vec<f64>; 4] {
    [
        blur(r, size, sigma),
        blur(g, size, sigma),
        blur(b, size, sigma),
        blur(a, size, sigma),
    ]
}

/// Converts premultiplied RGBA floats (`0.0..=1.0`) back to straight `[u8; 4]` RGBA bytes.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0.0..=255.0 before casting"
)]
fn unpremultiply([r, g, b, a]: &[Vec<f64>; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(a.len() * 4);
    let to_u8 = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    for (((&pr, &pg), &pb), &pa) in r.iter().zip(g).zip(b).zip(a) {
        if pa > 1e-6 {
            out.extend_from_slice(&[to_u8(pr / pa), to_u8(pg / pa), to_u8(pb / pa), to_u8(pa)]);
        } else {
            out.extend_from_slice(&[0, 0, 0, 0]);
        }
    }
    out
}

/// The RGBA pixels of `reflection` in a picture of `size`.
#[expect(
    clippy::cast_precision_loss,
    reason = "row indices of an effect picture are far below 2^52"
)]
pub(crate) fn draw(
    (width, height): (u32, u32),
    reflection: &Reflection,
) -> Result<Vec<u8>, DrawError> {
    let columns = usize::try_from(width).map_err(|_| DrawError::Limit)?;
    let rows = usize::try_from(height).map_err(|_| DrawError::Limit)?;
    let sigma = pixels(reflection.blur.0);
    if !(0.0..=MOST_BLUR_PIXELS).contains(&sigma) {
        return Err(DrawError::Unfit);
    }
    let mut raw = rasterize_outlines((columns, rows), &reflection.outlines)?;
    let clip_y = pixels(reflection.clip_y.0);
    let fade_start = pixels(reflection.fade_start_y.0);
    let fade_end = pixels(reflection.fade_end_y.0);
    let start_op = f64::from(reflection.start_opacity.0.min(WHOLE)) / f64::from(WHOLE);
    let end_op = f64::from(reflection.end_opacity.0.min(WHOLE)) / f64::from(WHOLE);
    let fade_span = fade_end - fade_start;
    for (row, slice) in raw.chunks_mut(columns.max(1)).enumerate() {
        let y_bot = (row + 1) as f64;
        let clip_frac = (y_bot - clip_y).clamp(0.0, 1.0);
        let y = row as f64 + 0.5;
        let t = if fade_span <= 0.0 {
            if y <= fade_start { 0.0 } else { 1.0 }
        } else {
            ((y - fade_start) / fade_span).clamp(0.0, 1.0)
        };
        let weight = clip_frac * (start_op + (end_op - start_op) * t);
        for cover in slice {
            *cover *= weight;
        }
    }
    let covers = blur(raw, (columns, rows), sigma);
    let [red, green, blue] = reflection.color;
    let whole = u64::from(WHOLE);
    Ok(covers
        .into_iter()
        .flat_map(|cover| [red, green, blue, alpha(cover, whole)])
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FillRule, Outline, Picture, PixelLength, Place, SUBPIXELS, Scene, Segment, Share};

    fn px(v: i64) -> PixelLength {
        PixelLength(v * SUBPIXELS)
    }

    #[test]
    fn clips_above_clip_y_and_fades_linearly_downward() {
        let rect = Outline {
            rule: FillRule::NonZero,
            stroke: PixelLength::ZERO,
            segments: vec![
                Segment::MoveTo(Place { x: px(0), y: px(0) }),
                Segment::LineTo(Place { x: px(4), y: px(0) }),
                Segment::LineTo(Place {
                    x: px(4),
                    y: px(10),
                }),
                Segment::LineTo(Place {
                    x: px(0),
                    y: px(10),
                }),
                Segment::Close,
            ],
        };
        let pic = Picture {
            width: 4,
            height: 10,
            scene: Scene::Reflection(Reflection {
                outlines: vec![rect],
                blur: PixelLength::ZERO,
                clip_y: px(2),
                fade_start_y: px(2),
                fade_end_y: px(10),
                start_opacity: Share(WHOLE),
                end_opacity: Share(0),
                color: [200, 10, 20],
            }),
        };
        let encoded = pic.encode();
        let rgba = crate::draw(&encoded, 1 << 20).unwrap();
        let alpha_at = |row: usize| rgba.pixels[(row * 4 + 1) * 4 + 3];
        assert_eq!(alpha_at(0), 0);
        assert_eq!(alpha_at(1), 0);
        assert!(alpha_at(2) > 220);
        assert!(alpha_at(5) > alpha_at(7));
        assert!(alpha_at(9) < 30);
    }

    #[test]
    fn surface_reflection_mirrors_picture_and_fades_with_border_and_blur() {
        let src_pixels: Vec<u8> = [
            [255, 0, 0, 255],
            [255, 0, 0, 255],
            [0, 0, 255, 255],
            [0, 0, 255, 255],
        ]
        .into_iter()
        .flatten()
        .collect();
        let pic = Picture {
            width: 8,
            height: 8,
            scene: Scene::SurfaceReflection(SurfaceReflection {
                content: ReflectionContent::Picture {
                    format: MaskFormat::Png,
                    data: vec![1, 2, 3],
                    crop: [0; 4],
                    border: Some(SoftEdgeBorder {
                        width: px(1),
                        color: [0, 255, 0],
                    }),
                    clip: None,
                    pad_x: px(1),
                    pad_y: px(1),
                    content_width: px(6),
                    content_height: px(6),
                },
                blur: PixelLength(SUBPIXELS / 2),
                fade_start_y: px(1),
                fade_end_y: px(7),
                start_opacity: Share(WHOLE / 2),
                end_opacity: Share(0),
            }),
        };
        let encoded = pic.encode();
        assert_eq!(crate::bytes::read(&encoded), Some(pic));
        let rgba = crate::draw_with_rgba(&encoded, 1 << 20, |_, _, _| {
            Ok(Rgba {
                width: 2,
                height: 2,
                pixels: src_pixels.clone(),
            })
        })
        .unwrap();
        let pixel = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 8 + x) * 4;
            [
                rgba.pixels[i],
                rgba.pixels[i + 1],
                rgba.pixels[i + 2],
                rgba.pixels[i + 3],
            ]
        };
        // Top of reflection samples the bottom (blue) half of the source, with green border at y=1.
        assert!(pixel(4, 1)[1] > pixel(4, 1)[0]);
        assert!(pixel(4, 2)[2] > pixel(4, 2)[0]);
        // Fades downward toward zero.
        assert!(pixel(4, 2)[3] > pixel(4, 5)[3]);
    }

    #[test]
    fn surface_reflection_composites_layers_and_round_trips() {
        let box_outline = |x0, y0, x1, y1| Outline {
            rule: FillRule::NonZero,
            stroke: PixelLength::ZERO,
            segments: vec![
                Segment::MoveTo(Place {
                    x: px(x0),
                    y: px(y0),
                }),
                Segment::LineTo(Place {
                    x: px(x1),
                    y: px(y0),
                }),
                Segment::LineTo(Place {
                    x: px(x1),
                    y: px(y1),
                }),
                Segment::LineTo(Place {
                    x: px(x0),
                    y: px(y1),
                }),
                Segment::Close,
            ],
        };
        let pic = Picture {
            width: 6,
            height: 6,
            scene: Scene::SurfaceReflection(SurfaceReflection {
                content: ReflectionContent::Layers(vec![
                    ColoredLayer {
                        outline: box_outline(0, 0, 6, 6),
                        color: [0, 0, 200],
                        opacity: Share(WHOLE),
                    },
                    ColoredLayer {
                        outline: box_outline(2, 0, 4, 6),
                        color: [200, 0, 0],
                        opacity: Share(WHOLE),
                    },
                ]),
                blur: PixelLength::ZERO,
                fade_start_y: px(0),
                fade_end_y: px(6),
                start_opacity: Share(WHOLE),
                end_opacity: Share(WHOLE / 10),
            }),
        };
        let encoded = pic.encode();
        assert_eq!(crate::bytes::read(&encoded), Some(pic));
        let rgba = crate::draw(&encoded, 1 << 20).unwrap();
        let pixel = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 6 + x) * 4;
            [
                rgba.pixels[i],
                rgba.pixels[i + 1],
                rgba.pixels[i + 2],
                rgba.pixels[i + 3],
            ]
        };
        assert_eq!([pixel(0, 0)[0], pixel(0, 0)[2]], [0, 200]);
        assert_eq!([pixel(3, 0)[0], pixel(3, 0)[2]], [200, 0]);
        assert!(pixel(3, 0)[3] > pixel(3, 5)[3]);
        assert!(pixel(3, 5)[3] >= 20);
    }
}
