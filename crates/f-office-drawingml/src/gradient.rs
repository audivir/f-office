//! Gradient fills (`a:gradFill`, ECMA-376 Part 1, 20.1.8.33) of a linear shade, which
//! F-Office paints as gradient items.

use f_office_paint::{FillRule, GradientItem, GradientStop, PathCommand, Point, Rgb};
use f_office_units::fixed::{ONE, rounded, sin_cos};
use f_office_units::scale::{DRAWING_WHOLE, FULL_TURN};
use f_office_units::{Edges, Length, div_round_i128};
use f_office_warnings::Warnings;
use f_office_xml::{Document, NodeId};

use crate::color::{
    ColorNames, DrawColor, PlaceholderModifiers, SchemeColors, WORD_2010, percentage,
};
use crate::{A, Warning, attribute_of, integer, integer_of};

mod curve;
#[cfg(test)]
mod tests;

/// The most stops (`a:gs`) of a gradient that F-Office reads; a gradient with more is not
/// painted.
const MOST_STOPS: usize = 256;

/// The most mirrored tiles expanded for a tiled linear gradient, bounding allocations for
/// nearly-zero `a:tileRect` dimensions.
const MAX_GRADIENT_TILES: i128 = 64;

/// The fewest stops of a gradient that F-Office paints.
const FEWEST_STOPS: usize = 2;

/// The largest size of a component of an axis direction in [`LinearGradient::axis`], so that
/// its products with lengths and with itself fit in an `i128`.
const DIRECTION_BITS: u32 = 31;

/// Boxed `<a:tileRect>` insets `[l, t, r, b]` in `DRAWING_WHOLE` units, keeping `LinearGradient`
/// compact.
type TileRect = Box<[i64; 4]>;

/// A gradient fill with a linear shade (`a:gradFill` with `a:lin`, or with no shade element on
/// a shape) that F-Office paints as Word does, between the colors of its stops along an axis at
/// its angle through the filled box: in straight lines, or along a smooth curve for a gradient
/// of two colors.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinearGradient {
    /// Its stops in the order of their places: each place on the axis in thousandths of a
    /// percent (`pos` of `a:gs`), from the axis' start (0) to its end (100,000), and its color.
    stops: Vec<(i64, DrawColor)>,
    /// The angle of its direction (`ang` of `a:lin`), in 60,000ths of a degree, clockwise from
    /// the page's x axis with y down: 90° runs from the top to the bottom.
    angle: i64,
    /// Whether the angle is that of a unit square stretched to the filled box (`scaled` of
    /// `a:lin`), rather than the angle in the box itself.
    scaled: bool,
    /// Whether the gradient rotates and flips with its shape (`rotWithShape`, true by default).
    rot_with_shape: bool,
    /// Optional non-zero `<a:tileRect>` insets `[l, t, r, b]` in `DRAWING_WHOLE` units for
    /// mirrored linear tiling on shapes (boxed to keep `LinearGradient` compact). Always `None`
    /// from [`Self::read`].
    tile_rect: Option<TileRect>,
}

impl LinearGradient {
    /// Reads the gradient fill `fill` (`a:gradFill`), with the warnings of its values in
    /// `warnings`. `None` for a gradient that F-Office does not paint: one with a path shade
    /// (`a:path`) or with no shade, one that tiles or flips (`a:tileRect` other than the whole
    /// box, `flip` other than `none`), an angle beyond the schema's, a stop whose place does not
    /// read or lies beyond the axis, whose color does not read, is not opaque or changes by a
    /// modifier that F-Office does not apply (such as `a:hueOff`), and fewer than two or more
    /// than 256 stops. A missing angle is 0, and a missing `scaled` is false.
    #[must_use]
    pub fn read(doc: &Document, fill: NodeId, warnings: &mut Warnings<Warning>) -> Option<Self> {
        let (angle, scaled, rot_with_shape) = read_linear_head(doc, fill, false, warnings)?;
        let stops = read_stops(doc, fill, true, warnings)?;
        Some(Self {
            stops,
            angle,
            scaled,
            rot_with_shape,
            tile_rect: None,
        })
    }

    /// The gradient run the other way: its colors from the axis' end to its start.
    #[must_use]
    pub fn reversed(mut self) -> Self {
        self.stops.reverse();
        for (place, _) in &mut self.stops {
            *place = DRAWING_WHOLE - *place;
        }
        self
    }

    /// Reads a Word 2010 text gradient fill (`w14:gradFill`, [MS-DOCX] 2.6.1), where elements
    /// and attributes carry the `w14` namespace (`w14:gsLst`, `w14:gs`, `w14:pos`, `w14:lin`,
    /// `w14:ang`, `w14:scaled`). Returns `None` for path shades (`w14:path`), translucent stops,
    /// unsupported modifiers, out-of-range angles or stop positions, or fewer than 2 / more than
    /// 256 stops.
    #[must_use]
    pub fn read_word2010(
        doc: &Document,
        fill: NodeId,
        warnings: &mut Warnings<Warning>,
    ) -> Option<Self> {
        let (angle, scaled) = read_word2010_head(doc, fill)?;
        let list = doc.child(fill, WORD_2010, "gsLst")?;
        let mut stops = Vec::new();
        for stop in doc
            .child_elements(list)
            .filter(|&node| doc.is(node, WORD_2010, "gs"))
        {
            if stops.len() == MOST_STOPS {
                return None;
            }
            let place = percentage(doc.attribute(stop, Some(WORD_2010), "pos")?)?;
            let (color, unread) =
                DrawColor::read_marked(doc, stop, ColorNames::Word2010, warnings)?;
            if !(0..=DRAWING_WHOLE).contains(&place) || unread || !color.opaque() {
                return None;
            }
            stops.push((place, color));
        }
        if stops.len() < FEWEST_STOPS {
            return None;
        }
        stops.sort_by_key(|&(place, _)| place);
        Some(Self {
            stops,
            angle,
            scaled,
            rot_with_shape: true,
            tile_rect: None,
        })
    }

    /// The `(angle, scaled, rot_with_shape)` parameters of this linear gradient.
    pub(crate) const fn linear_params(&self) -> (i64, bool, bool) {
        (self.angle, self.scaled, self.rot_with_shape)
    }

    /// Resolves this linear gradient's `(axis, stops)` across `corners` against `scheme`,
    /// expanding mirrored tiles when `tile_rect` is set.
    pub(crate) fn resolve_in_corners(
        &self,
        corners: (Point, Point),
        scheme: &SchemeColors,
    ) -> Option<((Point, Point), Vec<GradientStop>)> {
        let Some(tile) = self.tile_rect.as_deref().copied() else {
            return Some((self.axis(corners)?, self.resolve_stops(scheme)?));
        };
        let colors = self
            .stops
            .iter()
            .map(|(place, color)| Some((*place, color.resolve(scheme)?.0)))
            .collect::<Option<Vec<_>>>()?;
        let base: Vec<GradientStop> = match two_colors(&colors) {
            Some(colors) => curve_direct_stops(&colors)
                .into_iter()
                .map(|(place, [r, g, b, _])| GradientStop::new(place, Rgb { r, g, b }))
                .collect(),
            None => colors
                .iter()
                .map(|&(place, rgb)| Some(GradientStop::new(u32::try_from(place * 10).ok()?, rgb)))
                .collect::<Option<Vec<_>>>()?,
        };
        tile_linear_axis(tile, (self.angle, self.scaled), corners, &base)
    }

    /// Resolves the gradient's stops against `scheme`, expanding a two-color gradient along
    /// Word's smooth curve and other gradients by straight linear stops.
    pub(crate) fn resolve_stops(&self, scheme: &SchemeColors) -> Option<Vec<GradientStop>> {
        let colors = self
            .stops
            .iter()
            .map(|(place, color)| Some((*place, color.resolve(scheme)?.0)))
            .collect::<Option<Vec<_>>>()?;
        match two_colors(&colors) {
            Some(colors) => Some(curve_stops(&colors)),
            None => colors
                .iter()
                .map(|&(place, rgb)| {
                    // A place of thousandths of a percent in millionths of the axis.
                    Some(GradientStop::new(u32::try_from(place * 10).ok()?, rgb))
                })
                .collect(),
        }
    }

    /// The gradient item that fills `commands` (with `fill_rule`) along the gradient's axis over
    /// the box from `top_left` to `bottom_right`, its colors resolved by `scheme`.
    #[must_use]
    pub fn fill_path(
        &self,
        commands: Vec<PathCommand>,
        fill_rule: FillRule,
        corners: (Point, Point),
        scheme: &SchemeColors,
    ) -> Option<GradientItem> {
        let stops = self.resolve_stops(scheme)?;
        let axis = self.axis(corners)?;
        Some(GradientItem::new(commands, fill_rule, axis, stops))
    }

    /// The gradient item that fills the box from `top_left` to `bottom_right` with the
    /// gradient, its colors resolved by `scheme`, with each stop at its place along the axis.
    /// A gradient of two colors, two stops at the axis' ends or three whose ends have one
    /// color, takes many stops instead, which follow the smooth curve between its colors with
    /// the middle color of three in the middle, as Word paints it.
    /// The axis runs through the box's middle in the gradient's direction, from the line across
    /// it through the corner where the direction starts to the line through the opposite
    /// corner; the direction is the angle's, or, for a scaled gradient, the angle's on a unit
    /// square stretched to the box. `None` when a stop's color is a theme color that `scheme`
    /// lacks, for a scaled gradient over a box with no width and no height, and for a box too
    /// large for the arithmetic.
    #[must_use]
    pub fn item(
        &self,
        (top_left, bottom_right): (Point, Point),
        scheme: &SchemeColors,
    ) -> Option<GradientItem> {
        let stops = self.resolve_stops(scheme)?;
        let (left, top, right, bottom) = (top_left.x, top_left.y, bottom_right.x, bottom_right.y);
        let corner = |x: Length, y: Length| Point { x, y };
        let commands = vec![
            PathCommand::MoveTo(corner(left, top)),
            PathCommand::LineTo(corner(right, top)),
            PathCommand::LineTo(corner(right, bottom)),
            PathCommand::LineTo(corner(left, bottom)),
            PathCommand::Close,
        ];
        let axis = self.axis((top_left, bottom_right))?;
        Some(GradientItem::new(commands, FillRule::NonZero, axis, stops))
    }

    /// The axis of the gradient over the box from `top_left` to `bottom_right`: through the
    /// box's middle in the gradient's direction, from the line across it through the corner
    /// where the direction starts to the line through the opposite corner. The direction is
    /// the angle's, or, for a scaled gradient, the angle's on a unit square stretched to the
    /// box, which has the direction (cos ÷ width, sin ÷ height). `None` for a scaled gradient
    /// over a box with no width and no height, which has no direction, and for a box too large
    /// for the arithmetic.
    fn axis(&self, corners: (Point, Point)) -> Option<(Point, Point)> {
        linear_axis(self.angle, self.scaled, corners)
    }
}

/// Computes the gradient axis for direction `(angle, scaled)` across `corners`.
pub(crate) fn linear_axis(
    angle: i64,
    scaled: bool,
    (top_left, bottom_right): (Point, Point),
) -> Option<(Point, Point)> {
    let width = i128::from((bottom_right.x - top_left.x).units());
    let height = i128::from((bottom_right.y - top_left.y).units());
    let [sin, cos] = sin_cos(i128::from(angle) * ONE);
    let (across, down) = if scaled {
        (cos * height, sin * width)
    } else {
        (cos, sin)
    };
    // Only the direction counts: the larger component moves below 2^31.
    let shift = (128
        - across
            .unsigned_abs()
            .max(down.unsigned_abs())
            .leading_zeros())
    .saturating_sub(DIRECTION_BITS);
    let (across, down) = (across >> shift, down >> shift);
    let square = across * across + down * down;
    if square == 0 {
        return None;
    }
    // The axis' length times the direction's length: times the direction, over the
    // direction's square, it is the axis from its middle to its end in doubled units.
    let reach = across
        .abs()
        .checked_mul(width.abs())?
        .checked_add(down.abs().checked_mul(height.abs())?)?;
    // The ends in doubled units from the doubled middle, so that an axis along an edge ends
    // on the box's edges.
    let offset = |component: i128| Some(rounded(component.checked_mul(reach)?, square));
    let (along, onto) = (offset(across)?, offset(down)?);
    let doubled = |low: Length, high: Length| i128::from(low.units()) + i128::from(high.units());
    let (x, y) = (
        doubled(top_left.x, bottom_right.x),
        doubled(top_left.y, bottom_right.y),
    );
    let point = |x: i128, y: i128| {
        Some(Point {
            x: Length::from_units(i64::try_from(rounded(x, 2)).ok()?),
            y: Length::from_units(i64::try_from(rounded(y, 2)).ok()?),
        })
    };
    let (start, end) = (point(x - along, y - onto)?, point(x + along, y + onto)?);
    Some((start, end))
}

/// Projects `corners` onto the single-tile gradient axis from `tile_rect` and expands stops
/// across the mirror-reflected tiles covering the box, as Word for Windows does. Returns `None`
/// for degenerate tiles or when more than `MAX_GRADIENT_TILES` tiles would be needed.
fn tile_linear_axis(
    tile: [i64; 4],
    (angle, scaled): (i64, bool),
    corners: (Point, Point),
    base_stops: &[GradientStop],
) -> Option<((Point, Point), Vec<GradientStop>)> {
    let tile_corners = tile_box(corners, tile)?;
    let (s0, e0) = linear_axis(angle, scaled, tile_corners)?;
    let (k_min, k_max, delta) = tile_span(corners, (s0, e0))?;
    let axis = (
        shift_point(s0, delta, k_min)?,
        shift_point(s0, delta, k_max + 1)?,
    );
    let stops = expanded_tile_stops(k_min, k_max, base_stops)?;
    Some((axis, stops))
}

/// Applies `<a:tileRect>` insets `[l, t, r, b]` (in `DRAWING_WHOLE` units) to `frame` edges.
pub(crate) fn tile_box_edges(frame: Edges<Length>, tile: [i64; 4]) -> Option<Edges<Length>> {
    let (tl, br) = tile_box(
        (
            Point {
                x: frame.left,
                y: frame.top,
            },
            Point {
                x: frame.right,
                y: frame.bottom,
            },
        ),
        tile,
    )?;
    if br.x <= tl.x || br.y <= tl.y {
        return None;
    }
    Some(Edges {
        left: tl.x,
        top: tl.y,
        right: br.x,
        bottom: br.y,
    })
}

/// Applies `<a:tileRect>` insets `[l, t, r, b]` (in `DRAWING_WHOLE` units) to `corners`.
fn tile_box((top_left, bottom_right): (Point, Point), tile: [i64; 4]) -> Option<(Point, Point)> {
    let width = i128::from((bottom_right.x - top_left.x).units());
    let height = i128::from((bottom_right.y - top_left.y).units());
    if width <= 0 || height <= 0 {
        return None;
    }
    let whole = i128::from(DRAWING_WHOLE);
    let edge = |origin: Length, span: i128, inset: i64, end: bool| -> Option<Length> {
        let delta = rounded(span.checked_mul(i128::from(inset))?, whole);
        let value = i128::from(origin.units()).checked_add(if end { -delta } else { delta })?;
        Some(Length::from_units(i64::try_from(value).ok()?))
    };
    let tile_tl = Point {
        x: edge(top_left.x, width, tile[0], false)?,
        y: edge(top_left.y, height, tile[1], false)?,
    };
    let tile_br = Point {
        x: edge(bottom_right.x, width, tile[2], true)?,
        y: edge(bottom_right.y, height, tile[3], true)?,
    };
    (tile_br.x > tile_tl.x && tile_br.y > tile_tl.y).then_some((tile_tl, tile_br))
}

/// Returns `(k_min, k_max, (dx, dy))` for the integer range of tiles covering all four box corners.
fn tile_span(
    (top_left, bottom_right): (Point, Point),
    (s0, e0): (Point, Point),
) -> Option<(i128, i128, (i128, i128))> {
    let dx = i128::from((e0.x - s0.x).units());
    let dy = i128::from((e0.y - s0.y).units());
    let dd = dx.checked_mul(dx)?.checked_add(dy.checked_mul(dy)?)?;
    if dd == 0 {
        return None;
    }
    let (mut u_min, mut u_max) = (i128::MAX, i128::MIN);
    for cx in [top_left.x, bottom_right.x] {
        for cy in [top_left.y, bottom_right.y] {
            let ux = i128::from((cx - s0.x).units());
            let uy = i128::from((cy - s0.y).units());
            let u = ux.checked_mul(dx)?.checked_add(uy.checked_mul(dy)?)?;
            u_min = u_min.min(u);
            u_max = u_max.max(u);
        }
    }
    if u_max <= u_min {
        return None;
    }
    let (k_min, k_max) = (u_min.div_euclid(dd), (u_max - 1).div_euclid(dd));
    let count = k_max.checked_sub(k_min)?.checked_add(1)?;
    (count > 0 && count <= MAX_GRADIENT_TILES).then_some((k_min, k_max, (dx, dy)))
}

fn shift_point(base: Point, (dx, dy): (i128, i128), k: i128) -> Option<Point> {
    let x = i128::from(base.x.units()).checked_add(k.checked_mul(dx)?)?;
    let y = i128::from(base.y.units()).checked_add(k.checked_mul(dy)?)?;
    Some(Point {
        x: Length::from_units(i64::try_from(x).ok()?),
        y: Length::from_units(i64::try_from(y).ok()?),
    })
}

/// Repeats `base_stops` across tiles `k_min..=k_max`, mirroring odd-indexed tiles.
fn expanded_tile_stops(
    k_min: i128,
    k_max: i128,
    base_stops: &[GradientStop],
) -> Option<Vec<GradientStop>> {
    let count = k_max.checked_sub(k_min)?.checked_add(1)?;
    let end = i128::from(GradientStop::END);
    let denom = count.checked_mul(end)?;
    let mut stops = Vec::with_capacity(usize::try_from(count).ok()? * base_stops.len());
    for k in k_min..=k_max {
        push_tile_stops(
            &mut stops,
            base_stops,
            k - k_min,
            k.rem_euclid(2) == 1,
            denom,
        )?;
    }
    Some(stops)
}

fn push_tile_stops(
    out: &mut Vec<GradientStop>,
    base_stops: &[GradientStop],
    tile_idx: i128,
    mirrored: bool,
    denom: i128,
) -> Option<()> {
    let end = i128::from(GradientStop::END);
    for i in 0..base_stops.len() {
        let stop = base_stops.get(if mirrored {
            base_stops.len() - 1 - i
        } else {
            i
        })?;
        let local = if mirrored {
            end - i128::from(stop.place)
        } else {
            i128::from(stop.place)
        };
        let place = rounded((tile_idx * end + local).checked_mul(end)?, denom);
        out.push(GradientStop::new(
            u32::try_from(place.clamp(0, end)).ok()?,
            stop.color,
        ));
    }
    Some(())
}

/// The path geometry of a DrawingML `<a:path path="...">` gradient fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathGradientKind {
    /// Radial circle centered in the shape box (`path="circle"`).
    Circle,
    /// Rectangular Chebyshev gradient centered at `a:fillToRect` (`path="rect"`).
    Rect,
    /// Contour gradient following the shape's geometry (`path="shape"`).
    Shape,
}

/// The shade geometry of a shape gradient fill drawn as an effect picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectGradientKind {
    /// Linear shade (`a:lin`) with translucent stops.
    Linear { angle: i64, scaled: bool },
    /// Path shade (`a:path`) with its focus center `(cx, cy)` in `0..=100_000`.
    Path {
        kind: PathGradientKind,
        focus: (i64, i64),
    },
}

/// A shape gradient fill that renders as an effect picture: either a path gradient
/// (`circle`, `rect`, or `shape`) or a linear gradient with translucent stops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EffectGradient {
    stops: Vec<(i64, DrawColor)>,
    kind: EffectGradientKind,
    rot_with_shape: bool,
    /// Optional `<a:tileRect>` insets `[l, t, r, b]` in `DRAWING_WHOLE` units for radial circle
    /// gradients (`path="circle"`).
    tile_rect: Option<TileRect>,
}

impl EffectGradient {
    /// The shade geometry of this gradient.
    pub(crate) const fn kind(&self) -> EffectGradientKind {
        self.kind
    }

    /// Whether the gradient rotates and flips with its shape (`rotWithShape`).
    pub(crate) const fn rot_with_shape(&self) -> bool {
        self.rot_with_shape
    }

    /// Optional `<a:tileRect>` insets `[l, t, r, b]` in `DRAWING_WHOLE` units.
    pub(crate) fn tile_rect(&self) -> Option<[i64; 4]> {
        self.tile_rect.as_deref().copied()
    }

    /// Resolves the gradient's stops into `(place_millionths, [r, g, b, a])` entries against
    /// `scheme`. Opaque two-color path gradients expand along Word's gamma-2.2 smooth curve
    /// directly across `0..=1_000_000`; multi-stop and translucent gradients interpolate
    /// linearly in RGBA.
    pub(crate) fn resolve_stops(&self, scheme: &SchemeColors) -> Option<Vec<(u32, [u8; 4])>> {
        let mut resolved = Vec::with_capacity(self.stops.len());
        let mut all_opaque = true;
        for (place, color) in &self.stops {
            let (rgb, opacity) = color.resolve(scheme)?;
            let alpha = u8::try_from(div_round_i128(
                i128::from(opacity.share()) * 255,
                i128::from(DRAWING_WHOLE),
            ))
            .ok()?;
            if alpha < u8::MAX {
                all_opaque = false;
            }
            resolved.push((*place, rgb, alpha));
        }
        if all_opaque && matches!(self.kind, EffectGradientKind::Path { .. }) {
            let rgb_stops: Vec<(i64, Rgb)> = resolved
                .iter()
                .map(|&(place, rgb, _)| (place, rgb))
                .collect();
            if let Some(colors) = two_colors(&rgb_stops) {
                return Some(curve_direct_stops(&colors));
            }
        }
        resolved
            .iter()
            .map(|&(place, rgb, alpha)| {
                let place = u32::try_from(place * 10).ok()?;
                Some((place, [rgb.r, rgb.g, rgb.b, alpha]))
            })
            .collect()
    }
}

/// A drawable shape gradient fill: opaque linear gradients paint as vector `GradientItem`s,
/// while path gradients and translucent linear gradients paint as effect pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShapeFillGradient {
    Linear(LinearGradient),
    Effect(EffectGradient),
}

impl ShapeFillGradient {
    /// Reads any drawable shape `a:gradFill`: opaque linear (`Linear`), translucent linear
    /// (`Effect`), or path (`circle`, `rect`, `shape` -> `Effect`).
    pub(crate) fn read_shape(
        doc: &Document,
        fill: NodeId,
        warnings: &mut Warnings<Warning>,
    ) -> Option<Self> {
        let (kind, rot_with_shape, tile_rect) = read_shape_head(doc, fill, warnings)?;
        let stops = read_stops(doc, fill, false, warnings)?;
        match kind {
            EffectGradientKind::Linear { angle, scaled }
                if stops.iter().all(|(_, color)| color.opaque()) =>
            {
                Some(Self::Linear(LinearGradient {
                    stops,
                    angle,
                    scaled,
                    rot_with_shape,
                    tile_rect,
                }))
            }
            kind if tile_rect.is_none()
                || matches!(
                    kind,
                    EffectGradientKind::Path {
                        kind: PathGradientKind::Circle,
                        ..
                    }
                ) =>
            {
                Some(Self::Effect(EffectGradient {
                    stops,
                    kind,
                    rot_with_shape,
                    tile_rect,
                }))
            }
            _ => None,
        }
    }

    /// Builds a drawable linear gradient from explicit `(place, color)` stops (`0..=100_000`),
    /// choosing vector `Linear` when every stop is opaque and `Effect` when any stop is translucent.
    pub(crate) fn from_linear(
        stops: Vec<(i64, DrawColor)>,
        angle: i64,
        scaled: bool,
        rot_with_shape: bool,
    ) -> Option<Self> {
        if stops.len() < FEWEST_STOPS || stops.len() > MOST_STOPS {
            return None;
        }
        if stops.iter().all(|(_, color)| color.opaque()) {
            Some(Self::Linear(LinearGradient {
                stops,
                angle,
                scaled,
                rot_with_shape,
                tile_rect: None,
            }))
        } else {
            Some(Self::Effect(EffectGradient {
                stops,
                kind: EffectGradientKind::Linear { angle, scaled },
                rot_with_shape,
                tile_rect: None,
            }))
        }
    }

    /// Builds a drawable rectangular Chebyshev path gradient centered at `focus` (`0..=100_000`).
    pub(crate) fn from_rect(
        stops: Vec<(i64, DrawColor)>,
        focus: (i64, i64),
        rot_with_shape: bool,
    ) -> Option<Self> {
        if stops.len() < FEWEST_STOPS || stops.len() > MOST_STOPS {
            return None;
        }
        Some(Self::Effect(EffectGradient {
            stops,
            kind: EffectGradientKind::Path {
                kind: PathGradientKind::Rect,
                focus,
            },
            rot_with_shape,
            tile_rect: None,
        }))
    }

    /// The color of the first stop (lowest position).
    pub(crate) fn first_color(&self) -> Option<DrawColor> {
        let stops = match self {
            Self::Linear(grad) => &grad.stops,
            Self::Effect(grad) => &grad.stops,
        };
        stops.first().map(|(_, color)| color.clone())
    }
}

/// The resolved spatial mapping of an effect-picture shape gradient in page coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedEffectGradientKind {
    /// Linear gradient axis from `start` to `end`.
    Linear {
        /// Axis start (`0%`).
        start: Point,
        /// Axis end (`100%`).
        end: Point,
    },
    /// Radial circle or ellipse centered at `center` with semi-axes `rx` and `ry`.
    Radial {
        /// Focus center (`0%`).
        center: Point,
        /// Horizontal semi-axis radius (`100%`).
        rx: Length,
        /// Vertical semi-axis radius (`100%`).
        ry: Length,
    },
    /// Rectangular Chebyshev gradient centered at `center` across `bounds`.
    Rect {
        /// Focus center (`0%`).
        center: Point,
        /// Gradient outer box (`100%`).
        bounds: Edges<Length>,
    },
    /// Shape-contour ray-to-boundary gradient centered at `center`.
    Shape {
        /// Focus center (`0%`).
        center: Point,
    },
}

/// A resolved path or translucent gradient fill for a placed shape, ready for layout to render
/// as an effect picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedEffectGradient {
    /// Spatial gradient mapping in page coordinates.
    pub kind: ResolvedEffectGradientKind,
    /// Sorted RGBA stops `(place_millionths, [r, g, b, a])`.
    pub stops: Vec<(u32, [u8; 4])>,
}

/// The colors of a gradient of two colors at the starts of its pieces and at its end, when
/// `stops`, each a place in thousandths of a percent and a color in the order of the places,
/// make one: two stops at the axis' start and end, or three whose first lies at the start and
/// last at the end in one color, with the middle one at any place between them, which Word
/// puts in the middle. `None` for every other gradient, which Word joins by straight lines.
fn two_colors(stops: &[(i64, Rgb)]) -> Option<Vec<Rgb>> {
    match *stops {
        [(0, first), (DRAWING_WHOLE, last)] => Some(vec![first, last]),
        [(0, first), (place, middle), (DRAWING_WHOLE, last)]
            if first == last && 0 < place && place < DRAWING_WHOLE =>
        {
            Some(vec![first, middle, last])
        }
        _ => None,
    }
}

/// The stops of a gradient through `colors`, from [`two_colors`], as Word samples it: the
/// colors at the [`curve::PIECE_STEPS`] places of each piece between two colors and at the
/// end, each at the place that Word's samples of two tiles, the first mirrored, give it in the
/// second tile, which covers the box.
fn curve_stops(colors: &[Rgb]) -> Vec<GradientStop> {
    let count = curve::PIECE_STEPS * colors.len().saturating_sub(1) + 1;
    let mut stops = Vec::with_capacity(count);
    for (piece, pair) in colors.windows(2).enumerate() {
        let [from, to] =
            [pair.first(), pair.last()].map(|color| color.copied().unwrap_or(Rgb::BLACK));
        // A piece after the first starts with the color that ends the one before it.
        let first = usize::from(piece > 0);
        for step in first..=curve::PIECE_STEPS {
            let rgb = Rgb {
                r: curve::channel(from.r, to.r, step),
                g: curve::channel(from.g, to.g, step),
                b: curve::channel(from.b, to.b, step),
            };
            let place = sample_place(piece * curve::PIECE_STEPS + step, count);
            stops.push(GradientStop::new(place, rgb));
        }
    }
    stops
}

/// Samples `colors` (from [`two_colors`]) directly across `0..=1_000_000` (without linear's
/// mirrored-tile offset), matching Word's 256-entry Type 0 radial/path curve table.
fn curve_direct_stops(colors: &[Rgb]) -> Vec<(u32, [u8; 4])> {
    let count = curve::PIECE_STEPS * colors.len().saturating_sub(1) + 1;
    let last = u64::try_from(count.saturating_sub(1)).unwrap_or(1).max(1);
    let end = u64::from(GradientStop::END);
    let mut stops = Vec::with_capacity(count);
    for (piece, pair) in colors.windows(2).enumerate() {
        let [from, to] =
            [pair.first(), pair.last()].map(|color| color.copied().unwrap_or(Rgb::BLACK));
        let first = usize::from(piece > 0);
        for step in first..=curve::PIECE_STEPS {
            let idx = u64::try_from(piece * curve::PIECE_STEPS + step).unwrap_or(last);
            let place = u32::try_from((idx * end * 2 + last) / (last * 2))
                .map_or(GradientStop::END, |p| p.min(GradientStop::END));
            stops.push((
                place,
                [
                    curve::channel(from.r, to.r, step),
                    curve::channel(from.g, to.g, step),
                    curve::channel(from.b, to.b, step),
                    u8::MAX,
                ],
            ));
        }
    }
    stops
}

/// The place, in millionths of the axis, of the sample `index` of the `count` of a tile that
/// is the second of two over twice the axis, the first mirrored: (2 index + 1) / (2 count - 1)
/// of the axis, rounded to the nearest, so that the last sample lies at the axis' end.
fn sample_place(index: usize, count: usize) -> u32 {
    let (Ok(index), Ok(count)) = (u64::try_from(index), u64::try_from(count)) else {
        return GradientStop::END;
    };
    let (part, whole) = (2 * index + 1, (2 * count).saturating_sub(1).max(1));
    let end = u64::from(GradientStop::END);
    u32::try_from((2 * part * end + whole) / (2 * whole))
        .map_or(GradientStop::END, |place| place.min(GradientStop::END))
}

/// Reads and sorts the `a:gs` stops inside `a:gsLst` of `fill`.
fn read_stops(
    doc: &Document,
    fill: NodeId,
    require_opaque: bool,
    warnings: &mut Warnings<Warning>,
) -> Option<Vec<(i64, DrawColor)>> {
    let list = doc.child(fill, A, "gsLst")?;
    let mut stops = Vec::new();
    for stop in doc
        .child_elements(list)
        .filter(|&node| doc.is(node, A, "gs"))
    {
        if stops.len() == MOST_STOPS {
            return None;
        }
        let place = attribute_of(doc, stop, "pos", percentage, warnings)?;
        let (color, unread) = DrawColor::read_marked(doc, stop, ColorNames::DrawingMl, warnings)?;
        if !(0..=DRAWING_WHOLE).contains(&place) || unread || (require_opaque && !color.opaque()) {
            return None;
        }
        stops.push((place, color));
    }
    if stops.len() < FEWEST_STOPS {
        return None;
    }
    stops.sort_by_key(|&(place, _)| place);
    Some(stops)
}

/// Reads the linear-shade `(angle, scaled)` header of a Word 2010 `w14:gradFill`, returning
/// `None` for `<w14:path>` or an out-of-range angle.
fn read_word2010_head(doc: &Document, fill: NodeId) -> Option<(i64, bool)> {
    if doc.child(fill, WORD_2010, "path").is_some() {
        return None;
    }
    let Some(shade) = doc.child(fill, WORD_2010, "lin") else {
        return Some((0, false));
    };
    let angle = match doc.attribute(shade, Some(WORD_2010), "ang") {
        Some(text) => integer(text)?,
        None => 0,
    };
    if !(0..FULL_TURN).contains(&angle) {
        return None;
    }
    let scaled = doc
        .attribute(shade, Some(WORD_2010), "scaled")
        .is_some_and(crate::boolean);
    Some((angle, scaled))
}

/// Reads the linear-shade parameters `(angle, scaled, rot_with_shape)` of `a:gradFill`,
/// returning `None` for `<a:path>`, tiled/flipped fills, out-of-range angles, or an omitted
/// `<a:lin>` when `allow_omitted_lin` is false.
fn read_linear_head(
    doc: &Document,
    fill: NodeId,
    allow_omitted_lin: bool,
    warnings: &mut Warnings<Warning>,
) -> Option<(i64, bool, bool)> {
    if doc.child(fill, A, "path").is_some() || !whole_tile(doc, fill) {
        return None;
    }
    let (angle, scaled) = read_linear_shade(doc, fill, allow_omitted_lin, warnings)?;
    let rot_with_shape = doc
        .attribute(fill, None, "rotWithShape")
        .is_none_or(crate::boolean);
    Some((angle, scaled, rot_with_shape))
}

/// Reads a shape `a:gradFill`'s shade kind (`a:path` or `a:lin` / omitted), `rotWithShape`,
/// and any non-zero `<a:tileRect>` insets (for opaque linear shades).
fn read_shape_head(
    doc: &Document,
    fill: NodeId,
    warnings: &mut Warnings<Warning>,
) -> Option<(EffectGradientKind, bool, Option<TileRect>)> {
    let tile_rect = read_tile_rect(doc, fill, warnings).ok()?;
    let rot_with_shape = doc
        .attribute(fill, None, "rotWithShape")
        .is_none_or(crate::boolean);
    if let Some(path) = doc.child(fill, A, "path") {
        let flips = doc
            .attribute(fill, None, "flip")
            .is_some_and(|flip| flip != "none");
        if flips {
            return None;
        }
        let kind = match doc.attribute(path, None, "path") {
            Some("circle") => PathGradientKind::Circle,
            Some("rect") => PathGradientKind::Rect,
            Some("shape") => PathGradientKind::Shape,
            _ => return None,
        };
        if tile_rect.is_some() && kind != PathGradientKind::Circle {
            return None;
        }
        let focus = read_fill_to_rect(doc, path, warnings);
        return Some((
            EffectGradientKind::Path { kind, focus },
            rot_with_shape,
            tile_rect.filter(|_| kind == PathGradientKind::Circle),
        ));
    }
    if tile_rect.is_none() && !whole_tile(doc, fill) {
        return None;
    }
    let (angle, scaled) = read_linear_shade(doc, fill, true, warnings)?;
    if let Some(tile) = tile_rect.as_deref().copied()
        && tile_exceeds_limit(tile, angle, scaled)
    {
        return None;
    }
    Some((
        EffectGradientKind::Linear { angle, scaled },
        rot_with_shape,
        tile_rect,
    ))
}

/// Returns `true` when a tiled linear gradient is provably guaranteed to need more than
/// `MAX_GRADIENT_TILES` tiles regardless of the shape's box size.
fn tile_exceeds_limit(tile: [i64; 4], angle: i64, scaled: bool) -> bool {
    let whole = i128::from(DRAWING_WHOLE);
    let tile_w = whole.saturating_sub(i128::from(tile[0]) + i128::from(tile[2]));
    let tile_h = whole.saturating_sub(i128::from(tile[1]) + i128::from(tile[3]));
    if tile_w <= 0 || tile_h <= 0 {
        return true;
    }
    let axis_aligned = angle % (FULL_TURN / 4) == 0;
    if scaled || axis_aligned {
        let unit = (
            Point {
                x: Length::ZERO,
                y: Length::ZERO,
            },
            Point {
                x: Length::from_units(10_000_000),
                y: Length::from_units(10_000_000),
            },
        );
        return tile_box(unit, tile)
            .and_then(|tile_corners| linear_axis(angle, scaled, tile_corners))
            .and_then(|axis| tile_span(unit, axis))
            .is_none();
    }
    tile_w
        .checked_mul(MAX_GRADIENT_TILES)
        .is_some_and(|span| span < whole)
        && tile_h
            .checked_mul(MAX_GRADIENT_TILES)
            .is_some_and(|span| span < whole)
}

/// Reads the `(angle, scaled)` attributes of `<a:lin>` inside `fill`.
fn read_linear_shade(
    doc: &Document,
    fill: NodeId,
    allow_omitted_lin: bool,
    warnings: &mut Warnings<Warning>,
) -> Option<(i64, bool)> {
    match doc.child(fill, A, "lin") {
        Some(shade) => {
            let angle = integer_of(doc, shade, "ang", warnings).unwrap_or(0);
            if !(0..FULL_TURN).contains(&angle) {
                return None;
            }
            let scaled = doc
                .attribute(shade, None, "scaled")
                .is_some_and(crate::boolean);
            Some((angle, scaled))
        }
        None if allow_omitted_lin => Some((0, false)),
        None => None,
    }
}

/// Reads `<a:tileRect>` insets `[l, t, r, b]` in `DRAWING_WHOLE` units, returning `Ok(None)` when
/// absent or all zero and `Err(())` for invalid syntax or non-positive tile dimensions.
fn read_tile_rect(
    doc: &Document,
    fill: NodeId,
    warnings: &mut Warnings<Warning>,
) -> Result<Option<TileRect>, ()> {
    let Some(tile) = doc.child(fill, A, "tileRect") else {
        return Ok(None);
    };
    let mut sides = [0i64; 4];
    for (slot, name) in sides.iter_mut().zip(["l", "t", "r", "b"]) {
        if doc.attribute(tile, None, name).is_some() {
            *slot = attribute_of(doc, tile, name, percentage, warnings).ok_or(())?;
        }
    }
    if sides == [0; 4] {
        return Ok(None);
    }
    if sides[0]
        .checked_add(sides[2])
        .is_none_or(|sum| sum >= DRAWING_WHOLE)
        || sides[1]
            .checked_add(sides[3])
            .is_none_or(|sum| sum >= DRAWING_WHOLE)
    {
        return Err(());
    }
    Ok(Some(Box::new(sides)))
}

/// Reads the focus center `(cx, cy)` in `0..=100_000` from `<a:fillToRect>` inside `<a:path>`,
/// defaulting to `(50_000, 50_000)` when `<a:fillToRect>` is omitted.
fn read_fill_to_rect(doc: &Document, path: NodeId, warnings: &mut Warnings<Warning>) -> (i64, i64) {
    let half = DRAWING_WHOLE / 2;
    let Some(rect) = doc.child(path, A, "fillToRect") else {
        return (half, half);
    };
    let mut side = |name: &str| attribute_of(doc, rect, name, percentage, warnings).unwrap_or(0);
    let (l, t, r, b) = (side("l"), side("t"), side("r"), side("b"));
    let cx = i64::midpoint(l, DRAWING_WHOLE - r).clamp(0, DRAWING_WHOLE);
    let cy = i64::midpoint(t, DRAWING_WHOLE - b).clamp(0, DRAWING_WHOLE);
    (cx, cy)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ThemeStopColor {
    Fixed(DrawColor),
    Placeholder(PlaceholderModifiers),
}

/// A gradient fill defined in a theme's format scheme (`a:fillStyleLst` or `a:bgFillStyleLst`),
/// whose stops may use either concrete colors or the placeholder color (`phClr`) with
/// [`PlaceholderModifiers`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemeGradient {
    stops: Vec<(i64, ThemeStopColor)>,
    kind: EffectGradientKind,
    rot_with_shape: bool,
    tile_rect: Option<TileRect>,
}

impl ThemeGradient {
    /// Reads a drawable gradient fill element (`a:gradFill`) of a theme's format scheme.
    pub(crate) fn read(doc: &Document, fill: NodeId) -> Option<Self> {
        if !doc.is(fill, A, "gradFill") {
            return None;
        }
        let mut warnings = Warnings::new();
        let (kind, rot_with_shape, tile_rect) = read_shape_head(doc, fill, &mut warnings)?;
        let list = doc.child(fill, A, "gsLst")?;
        let mut stops = Vec::new();
        for stop in doc
            .child_elements(list)
            .filter(|&node| doc.is(node, A, "gs"))
        {
            if stops.len() == MOST_STOPS {
                return None;
            }
            let place = attribute_of(doc, stop, "pos", percentage, &mut warnings)?;
            if !(0..=DRAWING_WHOLE).contains(&place) {
                return None;
            }
            let color = if let Some(modifiers) =
                PlaceholderModifiers::read_child(doc, stop, &mut warnings)
            {
                ThemeStopColor::Placeholder(modifiers)
            } else {
                let (color, unread) =
                    DrawColor::read_marked(doc, stop, ColorNames::DrawingMl, &mut warnings)?;
                if unread {
                    return None;
                }
                ThemeStopColor::Fixed(color)
            };
            stops.push((place, color));
        }
        if stops.len() < FEWEST_STOPS {
            return None;
        }
        stops.sort_by_key(|&(place, _)| place);
        Some(Self {
            stops,
            kind,
            rot_with_shape,
            tile_rect,
        })
    }

    /// Resolves this theme gradient for a shape whose `a:fillRef` holds `reference_color`.
    pub(crate) fn resolve(&self, reference_color: Option<&DrawColor>) -> Option<ShapeFillGradient> {
        let mut stops = Vec::with_capacity(self.stops.len());
        for (place, stop) in &self.stops {
            let color = match stop {
                ThemeStopColor::Fixed(color) => color.clone(),
                ThemeStopColor::Placeholder(modifiers) => {
                    reference_color?.clone().in_place_of(*modifiers)
                }
            };
            stops.push((*place, color));
        }
        match self.kind {
            EffectGradientKind::Linear { angle, scaled }
                if stops.iter().all(|(_, color)| color.opaque()) =>
            {
                Some(ShapeFillGradient::Linear(LinearGradient {
                    stops,
                    angle,
                    scaled,
                    rot_with_shape: self.rot_with_shape,
                    tile_rect: self.tile_rect.clone(),
                }))
            }
            kind if self.tile_rect.is_none()
                || matches!(
                    kind,
                    EffectGradientKind::Path {
                        kind: PathGradientKind::Circle,
                        ..
                    }
                ) =>
            {
                Some(ShapeFillGradient::Effect(EffectGradient {
                    stops,
                    kind,
                    rot_with_shape: self.rot_with_shape,
                    tile_rect: self.tile_rect.clone(),
                }))
            }
            _ => None,
        }
    }
}

/// Whether the gradient fill `fill` fills the box once, as Word paints it: without a flip
/// (`flip` missing or `none`) and with a tile of the whole box (`a:tileRect` missing, or with
/// no inset on any side).
fn whole_tile(doc: &Document, fill: NodeId) -> bool {
    let flips = doc
        .attribute(fill, None, "flip")
        .is_some_and(|flip| flip != "none");
    let tiled = doc.child(fill, A, "tileRect").is_some_and(|tile| {
        ["l", "t", "r", "b"].iter().any(|side| {
            doc.attribute(tile, None, side)
                .is_some_and(|inset| percentage(inset) != Some(0))
        })
    });
    !flips && !tiled
}
