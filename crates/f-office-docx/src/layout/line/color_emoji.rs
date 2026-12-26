//! Lowering OpenType color glyphs (`COLR`/`CPAL`, `CBDT`/`CBLC`, `sbix`) into display-list items.

use f_office_fonts::{
    ColorBitmap, ColorGlyph, ColorLayer, ColorPaint, ColorSource, ColorTransform, ColorVectorLayer,
};
use f_office_paint::{
    FillRule, Glyph, GlyphRun, GradientItem, GradientStop, Image, ImageItem, Item, PathCommand,
    PathItem, Point, Rgb,
};
use f_office_units::{Length, div_round, div_round_i128};

use crate::text::{ColorEmojiMode, Face};
use crate::{Fonts, OutlineCommand};

/// Emits `glyphs` into `items`, expanding OpenType color glyphs into layered glyph runs
/// (`COLR` v0), vector paths/gradients (`COLR` v1), or embedded PNG images (`CBDT`/`CBLC`/`sbix`)
/// when the face permits color emoji and the font carries color tables.
pub(super) fn expand_color_glyph_run(
    fonts: &dyn Fonts,
    face: &Face,
    glyphs: GlyphRun,
) -> Vec<Item> {
    if face.color_emoji != ColorEmojiMode::Color || !fonts.has_color_glyphs(glyphs.font) {
        return vec![Item::Glyphs(glyphs)];
    }
    let ppem = glyph_ppem(glyphs.size);
    if !glyphs
        .glyphs
        .iter()
        .any(|g| fonts.color_glyph(glyphs.font, g.id, ppem).is_some())
    {
        return vec![Item::Glyphs(glyphs)];
    }
    let mut items = Vec::new();
    let mut mono: Vec<Glyph> = Vec::new();
    for glyph in &glyphs.glyphs {
        if let Some(color_glyph) = fonts.color_glyph(glyphs.font, glyph.id, ppem) {
            flush_monochrome(&glyphs, &mut mono, &mut items);
            let text = glyphs.glyph_text(glyph).unwrap_or("");
            emit_one_color_glyph(fonts, face, &glyphs, glyph, text, color_glyph, &mut items);
        } else {
            mono.push(glyph.clone());
        }
    }
    flush_monochrome(&glyphs, &mut mono, &mut items);
    items
}

/// Flushes accumulated monochrome glyphs from `source` as a single [`Item::Glyphs`].
fn flush_monochrome(source: &GlyphRun, mono: &mut Vec<Glyph>, items: &mut Vec<Item>) {
    if mono.is_empty() {
        return;
    }
    let mut text = String::new();
    let mut rebuilt = Vec::with_capacity(mono.len());
    for g in mono.drain(..) {
        let slice = source.glyph_text(&g).unwrap_or("");
        let start = u32::try_from(text.len()).unwrap_or(0);
        text.push_str(slice);
        let end = u32::try_from(text.len()).unwrap_or(start);
        rebuilt.push(Glyph {
            text_start: start,
            text_end: end,
            ..g
        });
    }
    items.push(Item::Glyphs(GlyphRun {
        font: source.font,
        size: source.size,
        color: source.color,
        text,
        glyphs: rebuilt,
        outline: source.outline,
        filled: source.filled,
        effect: source.effect,
        turn: source.turn,
    }));
}

fn emit_one_color_glyph(
    fonts: &dyn Fonts,
    face: &Face,
    run: &GlyphRun,
    glyph: &Glyph,
    text: &str,
    color_glyph: ColorGlyph,
    items: &mut Vec<Item>,
) {
    match color_glyph {
        ColorGlyph::Layers(layers) => emit_colr_v0(run, glyph, text, &layers, items),
        ColorGlyph::Vectors(vectors) => {
            emit_colr_v1(fonts, face, run, glyph, text, &vectors, items);
        }
        ColorGlyph::Bitmap(bitmap) => emit_bitmap(run, glyph, text, bitmap, items),
        _ => emit_fallback_mono(run, glyph, text, items),
    }
}

/// Emits `COLR` v0 stacked outline layers as native `Item::Glyphs` runs (text carried on the
/// first visible layer only so PDF search/copy never duplicates the emoji).
fn emit_colr_v0(
    run: &GlyphRun,
    glyph: &Glyph,
    text: &str,
    layers: &[ColorLayer],
    items: &mut Vec<Item>,
) {
    let mut emitted_text = false;
    for layer in layers {
        let (rgb, alpha) = resolve_color_source(layer.color, run.color);
        if alpha == 0 {
            continue;
        }
        let color = blend_over_white(rgb, alpha);
        let (layer_text, text_end) = if emitted_text {
            (String::new(), 0)
        } else {
            emitted_text = true;
            (text.to_owned(), u32::try_from(text.len()).unwrap_or(0))
        };
        items.push(Item::Glyphs(GlyphRun {
            font: run.font,
            size: run.size,
            color,
            text: layer_text,
            glyphs: vec![Glyph {
                id: layer.glyph,
                x: glyph.x,
                y: glyph.y,
                text_start: 0,
                text_end,
            }],
            outline: run
                .outline
                .map(|outline| f_office_paint::Outline { color, ..outline }),
            filled: true,
            effect: false,
            turn: run.turn,
        }));
    }
    if !emitted_text {
        emit_fallback_mono(run, glyph, text, items);
    }
}

/// Emits `COLR` v1 vector layers as `Item::Path` / `Item::Gradient` in exact font-unit scaled
/// coordinates, followed by invisible searchable text when `text` is non-empty.
fn emit_colr_v1(
    fonts: &dyn Fonts,
    face: &Face,
    run: &GlyphRun,
    glyph: &Glyph,
    text: &str,
    vectors: &[ColorVectorLayer],
    items: &mut Vec<Item>,
) {
    let em = i128::from(face.metrics.units_per_em.max(1));
    let size = i128::from(run.size.units());
    let mut drew_any = false;
    for layer in vectors {
        let Ok(outline) = fonts.outline(run.font, layer.glyph) else {
            continue;
        };
        let Some(commands) =
            transform_outline(&outline, layer.transform, (glyph.x, glyph.y), (size, em))
        else {
            continue;
        };
        if commands.is_empty() {
            continue;
        }
        if let Some(item) = paint_vector_layer(
            commands,
            &layer.paint,
            run.color,
            layer.transform,
            (glyph.x, glyph.y),
            (size, em),
        ) {
            items.push(item);
            drew_any = true;
        }
    }
    if drew_any {
        emit_invisible_text(run, glyph, text, items);
    } else {
        emit_fallback_mono(run, glyph, text, items);
    }
}

/// Emits an embedded `CBDT`/`CBLC` or `sbix` PNG strike as an [`Item::Image`].
fn emit_bitmap(
    run: &GlyphRun,
    glyph: &Glyph,
    text: &str,
    bitmap: ColorBitmap,
    items: &mut Vec<Item>,
) {
    let Some((raw_w, raw_h)) = bitmap.dimensions() else {
        emit_fallback_mono(run, glyph, text, items);
        return;
    };
    if raw_w == 0 || raw_h == 0 {
        emit_fallback_mono(run, glyph, text, items);
        return;
    }
    let ppem = i64::from(bitmap.ppem.max(1));
    let scale = |px: i64| Length::from_units(div_round(px * run.size.units(), ppem));
    let width = scale(i64::from(raw_w));
    let height = scale(i64::from(raw_h));
    let x = glyph.x + scale(i64::from(bitmap.origin_x));
    let y = if bitmap.origin_top_left {
        glyph.y - scale(i64::from(bitmap.origin_y))
    } else {
        glyph.y - scale(i64::from(bitmap.origin_y)) - height
    };
    items.push(Item::Image(ImageItem {
        x,
        y,
        width,
        height,
        clip: None,
        turn: run.turn,
        image: Image::new(bitmap.png),
    }));
    emit_invisible_text(run, glyph, text, items);
}

fn emit_fallback_mono(run: &GlyphRun, glyph: &Glyph, text: &str, items: &mut Vec<Item>) {
    let text_end = u32::try_from(text.len()).unwrap_or(0);
    items.push(Item::Glyphs(GlyphRun {
        font: run.font,
        size: run.size,
        color: run.color,
        text: text.to_owned(),
        glyphs: vec![Glyph {
            text_start: 0,
            text_end,
            ..glyph.clone()
        }],
        outline: run.outline,
        filled: run.filled,
        effect: run.effect,
        turn: run.turn,
    }));
}

fn emit_invisible_text(run: &GlyphRun, glyph: &Glyph, text: &str, items: &mut Vec<Item>) {
    if text.is_empty() {
        return;
    }
    let text_end = u32::try_from(text.len()).unwrap_or(0);
    items.push(Item::Glyphs(GlyphRun {
        font: run.font,
        size: run.size,
        color: run.color,
        text: text.to_owned(),
        glyphs: vec![Glyph {
            text_start: 0,
            text_end,
            ..glyph.clone()
        }],
        outline: None,
        filled: false,
        effect: false,
        turn: run.turn,
    }));
}

fn paint_vector_layer(
    commands: Vec<PathCommand>,
    paint: &ColorPaint,
    foreground: Rgb,
    transform: ColorTransform,
    origin: (Length, Length),
    scale: (i128, i128),
) -> Option<Item> {
    match paint {
        ColorPaint::Solid(source) => {
            let (rgb, alpha) = resolve_color_source(*source, foreground);
            (alpha > 0).then(|| {
                Item::Path(PathItem {
                    commands,
                    color: blend_over_white(rgb, alpha),
                    fill_rule: FillRule::NonZero,
                })
            })
        }
        ColorPaint::LinearGradient { start, end, stops } => {
            let start_pt = place_point(*start, transform, origin, scale)?;
            let end_pt = place_point(*end, transform, origin, scale)?;
            let converted: Vec<GradientStop> = stops
                .iter()
                .map(|s| {
                    let (rgb, alpha) = resolve_color_source(s.color, foreground);
                    GradientStop::new(
                        s.offset_ppm.min(GradientStop::END),
                        blend_over_white(rgb, alpha),
                    )
                })
                .collect();
            if converted.len() < 2 {
                return converted.first().map(|s| {
                    Item::Path(PathItem {
                        commands,
                        color: s.color,
                        fill_rule: FillRule::NonZero,
                    })
                });
            }
            Some(Item::Gradient(GradientItem::new(
                commands,
                FillRule::NonZero,
                (start_pt, end_pt),
                converted,
            )))
        }
        ColorPaint::RadialGradient { stops, .. } => stops.first().and_then(|s| {
            let (rgb, alpha) = resolve_color_source(s.color, foreground);
            (alpha > 0).then(|| {
                Item::Path(PathItem {
                    commands,
                    color: blend_over_white(rgb, alpha),
                    fill_rule: FillRule::NonZero,
                })
            })
        }),
        _ => None,
    }
}

fn transform_outline(
    outline: &[OutlineCommand],
    transform: ColorTransform,
    origin: (Length, Length),
    scale: (i128, i128),
) -> Option<Vec<PathCommand>> {
    outline
        .iter()
        .map(|cmd| {
            Some(match *cmd {
                OutlineCommand::MoveTo([x, y]) => {
                    PathCommand::MoveTo(place_point((x, y), transform, origin, scale)?)
                }
                OutlineCommand::LineTo([x, y]) => {
                    PathCommand::LineTo(place_point((x, y), transform, origin, scale)?)
                }
                OutlineCommand::QuadTo([cx, cy], [x, y]) => PathCommand::QuadTo(
                    place_point((cx, cy), transform, origin, scale)?,
                    place_point((x, y), transform, origin, scale)?,
                ),
                OutlineCommand::CubicTo([cx0, cy0], [cx1, cy1], [x, y]) => PathCommand::CubicTo(
                    place_point((cx0, cy0), transform, origin, scale)?,
                    place_point((cx1, cy1), transform, origin, scale)?,
                    place_point((x, y), transform, origin, scale)?,
                ),
                OutlineCommand::Close => PathCommand::Close,
            })
        })
        .collect()
}

fn place_point(
    (u, v): (i32, i32),
    transform: ColorTransform,
    (ox, oy): (Length, Length),
    (size, em): (i128, i128),
) -> Option<Point> {
    let (tu, tv) = transform.apply_point(u, v);
    let dx = i64::try_from(div_round_i128(i128::from(tu) * size, em)).ok()?;
    let dy = i64::try_from(div_round_i128(i128::from(tv) * size, em)).ok()?;
    Some(Point {
        x: ox + Length::from_units(dx),
        y: oy - Length::from_units(dy),
    })
}

fn resolve_color_source(source: ColorSource, foreground: Rgb) -> (Rgb, u8) {
    match source {
        ColorSource::Fixed(rgba) => (
            Rgb {
                r: rgba.r,
                g: rgba.g,
                b: rgba.b,
            },
            rgba.a,
        ),
        ColorSource::Foreground { alpha } => (foreground, alpha),
        _ => (foreground, u8::MAX),
    }
}

/// `color` with the opacity `alpha` over white.
pub(in crate::layout) fn blend_over_white(color: Rgb, alpha: u8) -> Rgb {
    if alpha == u8::MAX {
        return color;
    }
    let full = u16::from(u8::MAX);
    let half = full / 2;
    let mix = |channel: u8| -> u8 {
        let a = u16::from(alpha);
        let blended = (u16::from(channel) * a + full * (full - a) + half) / full;
        u8::try_from(blended.min(full)).unwrap_or(u8::MAX)
    };
    Rgb {
        r: mix(color.r),
        g: mix(color.g),
        b: mix(color.b),
    }
}

fn glyph_ppem(size: Length) -> u16 {
    let pts = size.units().max(0) / Length::UNITS_PER_POINT;
    u16::try_from(pts.clamp(1, i64::from(u16::MAX))).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use f_office_fonts::{
        ColorBitmap, ColorGlyph, ColorGradientStop, ColorLayer, ColorPaint, ColorRgba, ColorSource,
        ColorTransform, ColorVectorLayer, FamilyName, FontId, OutlineError,
    };
    use f_office_paint::{Glyph, GlyphRun, Item, Outline, Rgb};
    use f_office_units::Length;

    use super::expand_color_glyph_run;
    use crate::text::{ColorEmojiMode, Face};
    use crate::{ChosenFace, Fonts, OutlineCommand};

    struct ColorStubFonts {
        has_color: bool,
        color_glyphs: HashMap<u32, ColorGlyph>,
        outlines: HashMap<u32, Vec<OutlineCommand>>,
    }

    impl Fonts for ColorStubFonts {
        fn face(&self, _family: &FamilyName, _bold: bool, _italic: bool) -> Option<ChosenFace> {
            None
        }

        fn glyph(&self, _font: FontId, _ch: char) -> Option<u32> {
            None
        }

        fn advance(&self, _font: FontId, _glyph: u32) -> Option<u16> {
            Some(0)
        }

        fn outline(&self, _font: FontId, glyph: u32) -> Result<Vec<OutlineCommand>, OutlineError> {
            self.outlines
                .get(&glyph)
                .cloned()
                .ok_or(OutlineError::NoOutlines)
        }

        fn has_color_glyphs(&self, _font: FontId) -> bool {
            self.has_color
        }

        fn color_glyph(&self, _font: FontId, glyph: u32, _ppem: u16) -> Option<ColorGlyph> {
            self.color_glyphs.get(&glyph).cloned()
        }
    }

    fn sample_face(mode: ColorEmojiMode) -> Face {
        let mut face = Face::for_tests(Length::from_units(12 * Length::UNITS_PER_POINT));
        face.color_emoji = mode;
        face
    }

    fn sample_run(id: u32, text: &str, outline: Option<Outline>) -> GlyphRun {
        GlyphRun {
            font: FontId::from_index(0),
            size: Length::from_units(12 * Length::UNITS_PER_POINT),
            color: Rgb {
                r: 0x10,
                g: 0x20,
                b: 0x30,
            },
            text: text.to_owned(),
            glyphs: vec![Glyph {
                id,
                x: Length::from_units(100 * Length::UNITS_PER_POINT),
                y: Length::from_units(200 * Length::UNITS_PER_POINT),
                text_start: 0,
                text_end: u32::try_from(text.len()).unwrap_or(0),
            }],
            outline,
            filled: true,
            effect: false,
            turn: None,
        }
    }

    #[test]
    fn expands_colr_v0_layers_preserving_single_text_copy_and_bold_outline() {
        let mut color_glyphs = HashMap::new();
        color_glyphs.insert(
            42,
            ColorGlyph::Layers(vec![
                ColorLayer::new(100, ColorSource::Fixed(ColorRgba::new(255, 180, 0, 255))),
                ColorLayer::new(101, ColorSource::Foreground { alpha: 255 }),
            ]),
        );
        let fonts = ColorStubFonts {
            has_color: true,
            color_glyphs,
            outlines: HashMap::new(),
        };
        let bold = Some(Outline {
            width: Length::from_units(100),
            color: Rgb { r: 0, g: 0, b: 0 },
            join: f_office_paint::Join::Round,
        });
        let items = expand_color_glyph_run(
            &fonts,
            &sample_face(ColorEmojiMode::Color),
            sample_run(42, "😀", bold),
        );
        let summary: Vec<(u32, String, Rgb, Option<Rgb>)> = items
            .into_iter()
            .map(|item| match item {
                Item::Glyphs(run) => (
                    run.glyphs[0].id,
                    run.text,
                    run.color,
                    run.outline.map(|o| o.color),
                ),
                other => panic!("expected glyph run, got {other:?}"),
            })
            .collect();
        let gold = Rgb {
            r: 255,
            g: 180,
            b: 0,
        };
        let fg = Rgb {
            r: 0x10,
            g: 0x20,
            b: 0x30,
        };
        assert_eq!(
            summary,
            vec![
                (100, "😀".to_owned(), gold, Some(gold)),
                (101, String::new(), fg, Some(fg)),
            ]
        );
    }

    #[test]
    fn monochrome_mode_keeps_original_glyph_run() {
        let mut color_glyphs = HashMap::new();
        color_glyphs.insert(
            42,
            ColorGlyph::Layers(vec![ColorLayer::new(
                100,
                ColorSource::Fixed(ColorRgba::new(255, 0, 0, 255)),
            )]),
        );
        let fonts = ColorStubFonts {
            has_color: true,
            color_glyphs,
            outlines: HashMap::new(),
        };
        let items = expand_color_glyph_run(
            &fonts,
            &sample_face(ColorEmojiMode::Monochrome),
            sample_run(42, "😀", None),
        );
        assert_eq!(items.len(), 1);
        let Item::Glyphs(run) = &items[0] else {
            panic!("expected monochrome glyph run");
        };
        assert_eq!(run.glyphs[0].id, 42);
    }

    #[test]
    fn expands_colr_v1_vectors_with_searchable_text() {
        let mut color_glyphs = HashMap::new();
        color_glyphs.insert(
            50,
            ColorGlyph::Vectors(vec![ColorVectorLayer::new(
                200,
                ColorTransform::IDENTITY,
                ColorPaint::LinearGradient {
                    start: (0, 0),
                    end: (1000, 1000),
                    stops: vec![
                        ColorGradientStop::new(
                            0,
                            ColorSource::Fixed(ColorRgba::new(255, 0, 0, 255)),
                        ),
                        ColorGradientStop::new(
                            1_000_000,
                            ColorSource::Fixed(ColorRgba::new(0, 0, 255, 255)),
                        ),
                    ],
                },
            )]),
        );
        let mut outlines = HashMap::new();
        outlines.insert(
            200,
            vec![
                OutlineCommand::MoveTo([0, 0]),
                OutlineCommand::LineTo([500, 0]),
                OutlineCommand::LineTo([500, 500]),
                OutlineCommand::Close,
            ],
        );
        let fonts = ColorStubFonts {
            has_color: true,
            color_glyphs,
            outlines,
        };
        let items = expand_color_glyph_run(
            &fonts,
            &sample_face(ColorEmojiMode::Color),
            sample_run(50, "🎨", None),
        );
        assert!(matches!(
            items.as_slice(),
            [Item::Gradient(_), Item::Glyphs(run)] if !run.filled && run.text == "🎨"
        ));
    }

    #[test]
    fn expands_bitmap_strike_with_searchable_text() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&13_u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&64_u32.to_be_bytes());
        png.extend_from_slice(&64_u32.to_be_bytes());
        let mut color_glyphs = HashMap::new();
        color_glyphs.insert(
            51,
            ColorGlyph::Bitmap(ColorBitmap::new(png, 64, (0, 64), (64, 64), true)),
        );
        let fonts = ColorStubFonts {
            has_color: true,
            color_glyphs,
            outlines: HashMap::new(),
        };
        let items = expand_color_glyph_run(
            &fonts,
            &sample_face(ColorEmojiMode::Color),
            sample_run(51, "🖼", None),
        );
        assert!(matches!(
            items.as_slice(),
            [Item::Image(_), Item::Glyphs(run)] if !run.filled && run.text == "🖼"
        ));
    }
}
