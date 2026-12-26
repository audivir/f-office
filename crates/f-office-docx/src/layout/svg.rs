//! Vector SVG pictures (`asvg:svgBlip` dual form and bare `.svg` blips).
//!
//! Lowers SVG pictures via `f-office-svg` into display-list vector items (`Path`, `Gradient`,
//! `Image`, `Group`) and shapes SVG `<text>` runs through the layout's own `Shaper`. When a
//! dual-blip SVG fails to parse or uses an unsupported feature (such as filters, masks, or
//! patterns), layout falls back cleanly to the paired raster image in `a:blip`.

use f_office_paint::{
    FillRule, Glyph as PaintGlyph, GlyphRun, Group, GroupClip, GroupPlaces, ImageFormat, Item,
    PathCommand, Point,
};
use f_office_svg::{Drawing, Frame, PlayOptions, SvgText, TextAnchor};
use f_office_units::{Length, div_round, div_round_i128};

use super::{Layout, decisions};
use crate::picture::Picture;
use crate::props::{FontRef, RunProps};

impl Layout<'_> {
    /// Plays an SVG picture (`asvg:svgBlip` or bare `.svg`) into a display-list group, or returns
    /// `None` when the picture is not an SVG or when a dual-blip SVG falls back to its paired
    /// raster image.
    pub(super) fn svg_picture_items(
        &mut self,
        picture: &Picture,
        x: Length,
        top: Length,
    ) -> Option<Vec<Item>> {
        let (svg_image, has_raster_fallback) = if let Some(svg) = picture.svg_image.as_ref() {
            let has_raster = picture
                .image
                .as_ref()
                .is_some_and(|img| img.format != ImageFormat::Svg);
            (svg, has_raster)
        } else {
            let svg = picture
                .image
                .as_ref()
                .filter(|img| img.format == ImageFormat::Svg)?;
            (svg, false)
        };

        if has_raster_fallback
            && matches!(
                self.story.as_ref().map(|story| &story.kind),
                Some(super::StoryKind::TextBox { in_group: true, .. })
            )
        {
            return None;
        }
        let whole = picture.whole(x, top)?;
        let shown = picture.shown(x, top)?;
        let frame = Frame {
            x: whole.left,
            y: whole.top,
            width: whole.width(),
            height: whole.height(),
        };
        let mut opts = PlayOptions::new()
            .with_opacity(picture.opacity)
            .with_color(picture.color.clone())
            .with_allow_opaque_blend(!has_raster_fallback)
            .with_allow_gradients(!has_raster_fallback);
        if let Some(turn) = picture.turn {
            let pivot = (
                shown.left + shown.width().div_round(2),
                shown.top + shown.height().div_round(2),
            );
            opts = opts.with_turn(turn, pivot);
        }
        let Some(bytes) = svg_image.load_bytes() else {
            return (!has_raster_fallback).then(Vec::new);
        };
        let frame = if decisions::insets_svg_emf_frame(&self.context.quirks) {
            svg_emf_inset_frame(&bytes, frame).unwrap_or(frame)
        } else {
            frame
        };
        let Ok(played) = f_office_svg::play(&bytes, frame, &opts) else {
            return (!has_raster_fallback).then(Vec::new);
        };
        self.output
            .warnings
            .extend(played.warnings, |warning| crate::Warning::Svg {
                part: picture.part.clone(),
                warning,
            });
        let items = self.svg_drawings(played.value);
        let clip = svg_shown_clip(picture, (x, top), shown);
        Some(vec![Item::Group(Group {
            items,
            clip,
            places: GroupPlaces::Own,
            opacity: f_office_paint::Opacity::FULL,
        })])
    }

    /// Lowers a list of [`Drawing`] values from `f-office-svg` into display-list items.
    fn svg_drawings(&mut self, drawings: Vec<Drawing>) -> Vec<Item> {
        let mut items = Vec::with_capacity(drawings.len());
        for drawing in drawings {
            match drawing {
                Drawing::Item(item) => items.push(item),
                Drawing::Text(text) => {
                    if let Some(item) = self.svg_text(&text) {
                        items.push(item);
                    }
                }
                Drawing::Clipped(clipped) => {
                    let inner = self.svg_drawings(clipped.drawings);
                    if !inner.is_empty() {
                        items.push(Item::Group(Group {
                            items: inner,
                            clip: Some(clipped.clip),
                            places: GroupPlaces::Own,
                            opacity: f_office_paint::Opacity::FULL,
                        }));
                    }
                }
                _ => {}
            }
        }
        items
    }

    /// Shapes one [`SvgText`] run using the document's font database and shaper.
    fn svg_text(&mut self, text: &SvgText) -> Option<Item> {
        if text.text.is_empty() || text.size <= Length::ZERO {
            return None;
        }
        let props = RunProps {
            font_ascii: Some(FontRef::Name(text.family.clone())),
            font_hansi: Some(FontRef::Name(text.family.clone())),
            bold: Some(text.bold),
            italic: Some(text.italic),
            size: Some(1),
            ..RunProps::default()
        };
        let face_idx = self.shaper.line_face(&props)?;
        let &found = self.shaper.faces().get(face_idx)?;
        let per_em = i64::from(found.metrics.units_per_em.max(1));
        let em = text.size.units();
        let fonts = self.shaper.fonts();
        let mut raw_glyphs: Vec<(u32, Length)> = Vec::new();
        let mut total = Length::ZERO;
        for ch in text.text.chars() {
            let gid = fonts.glyph(found.font, ch).unwrap_or(0);
            let adv_units = i64::from(fonts.advance(found.font, gid).unwrap_or(0));
            let adv = Length::from_units(div_round(adv_units * em, per_em));
            raw_glyphs.push((gid, total));
            total += adv;
        }
        if raw_glyphs.is_empty() {
            return None;
        }
        let anchor_shift = match text.anchor {
            TextAnchor::Middle => -total.div_round(2),
            TextAnchor::End => -total,
            _ => Length::ZERO,
        };
        let start_x = text.x + anchor_shift;
        let glyphs = raw_glyphs
            .into_iter()
            .map(|(id, offset)| PaintGlyph {
                id,
                x: start_x + offset,
                y: text.y,
                text_start: 0,
                text_end: 0,
            })
            .collect();
        // Word converts SVG <text> through its metafile path with space-only ToUnicode entries,
        // keeping the glyphs graphic-only rather than adding document text lines.
        Some(Item::Glyphs(GlyphRun {
            font: found.font,
            size: text.size,
            color: text.color,
            text: String::new(),
            glyphs,
            outline: None,
            filled: true,
            effect: false,
            turn: text.turn,
        }))
    }
}

/// Insets an SVG [`Frame`] to match the Word for Windows 600 DPI US Letter EMF Form `XObject`
/// bounding box (`SVG_EMF_BOX_X`, `SVG_EMF_BOX_Y`), using `ceil` of the SVG viewport CSS pixel
/// dimensions and pure `i128` integer arithmetic.
fn svg_emf_inset_frame(bytes: &[u8], frame: Frame) -> Option<Frame> {
    let info = f_office_svg::inspect(bytes).ok()?;
    let w_px = svg_ceil_px(info.width_px)?;
    let h_px = svg_ceil_px(info.height_px)?;
    let (x, width) = svg_inset_axis(frame.x, frame.width, w_px, crate::params::SVG_EMF_BOX_X)?;
    let (y, height) = svg_inset_axis(frame.y, frame.height, h_px, crate::params::SVG_EMF_BOX_Y)?;
    Some(Frame {
        x,
        y,
        width,
        height,
    })
}

fn svg_ceil_px(value: f32) -> Option<i128> {
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let ceiled = f64::from(value.ceil());
    if ceiled > f64::from(u32::MAX) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "verified finite, positive, and at most u32::MAX"
    )]
    let px = ceiled as u32;
    Some(i128::from(px.max(1)))
}

fn svg_inset_axis(
    origin: Length,
    span: Length,
    px: i128,
    (dot, hm, pad): (i128, i128, i128),
) -> Option<(Length, Length)> {
    let exact = dot.checked_mul(px)?;
    let bbox = ((exact + hm - 1) / hm).checked_mul(hm)?.checked_add(dot)?;
    let span_u = i128::from(span.units());
    let shift = div_round_i128(span_u.checked_mul(pad)?, bbox);
    let inner = div_round_i128(span_u.checked_mul(exact)?, bbox);
    Some((
        origin + Length::from_units(i64::try_from(shift).ok()?),
        Length::from_units(i64::try_from(inner).ok()?),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insets_svg_frame_to_himetric_emf_bbox() {
        let frame = Frame {
            x: Length::from_units(0),
            y: Length::from_units(0),
            width: Length::from_units(3_200_400),
            height: Length::from_units(1_600_200),
        };
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="120" viewBox="0 0 240 120"/>"#;
        let inset = svg_emf_inset_frame(svg, frame).expect("valid SVG");
        // 240 x 120: BBox = 17361/600 x 11269/775 pt; pad_left = 51/600, pad_top = 66/775.
        assert_eq!(
            inset.x.units(),
            i64::try_from(div_round_i128(3_200_400 * 51, 17_361)).unwrap_or(0)
        );
        assert_eq!(
            inset.width.units(),
            i64::try_from(div_round_i128(3_200_400 * 17_280, 17_361)).unwrap_or(0)
        );
        assert_eq!(
            inset.y.units(),
            i64::try_from(div_round_i128(1_600_200 * 66, 11_269)).unwrap_or(0)
        );
        assert_eq!(
            inset.height.units(),
            i64::try_from(div_round_i128(1_600_200 * 11_160, 11_269)).unwrap_or(0)
        );
        // Fractional dimensions ceil to integer pixels before HIMETRIC rounding (123.5 -> 124).
        let frac = br#"<svg xmlns="http://www.w3.org/2000/svg" width="123.5" height="67.5" viewBox="0 0 123.5 67.5"/>"#;
        let frac_inset = svg_emf_inset_frame(frac, frame).expect("valid fractional SVG");
        assert_eq!(
            frac_inset.width.units(),
            i64::try_from(div_round_i128(3_200_400 * (72 * 124), 9_014)).unwrap_or(0)
        );
        assert_eq!(
            frac_inset.height.units(),
            i64::try_from(div_round_i128(1_600_200 * (93 * 68), 6_429)).unwrap_or(0)
        );
    }
}

/// Builds the picture's shown clip rectangle rotated by `picture.turn` when present.
fn svg_shown_clip(
    picture: &Picture,
    (x, top): (Length, Length),
    shown: f_office_units::Edges<Length>,
) -> Option<GroupClip> {
    let mut commands = vec![
        PathCommand::MoveTo(Point {
            x: shown.left,
            y: shown.top,
        }),
        PathCommand::LineTo(Point {
            x: shown.right,
            y: shown.top,
        }),
        PathCommand::LineTo(Point {
            x: shown.right,
            y: shown.bottom,
        }),
        PathCommand::LineTo(Point {
            x: shown.left,
            y: shown.bottom,
        }),
        PathCommand::Close,
    ];
    if picture.turn.is_some() {
        picture.turn_commands(x, top, &mut commands)?;
    }
    Some(GroupClip {
        commands,
        fill_rule: FillRule::NonZero,
    })
}
