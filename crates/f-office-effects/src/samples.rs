//! The samples of a picture: 8 in each pixel, at the standard places of eight-fold multisampling,
//! each holding the color of the nearest triangle that covers it, and the pixels that they make:
//! the mean color of a pixel's covered samples, and an alpha that says how many of the 8 the
//! triangles cover.

/// A point of the picture in pixels from its top left corner, with its distance from the
/// camera along the camera's axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Projected {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) depth: f64,
}

/// How a [`Triangle`] is shaded: one flat lit RGB color, a linear gradient sampled per covered
/// sample using perspective-correct vertex parameters `t` and a face brightness multiplier, or
/// the light of each corner blended across the triangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TriangleFill {
    Solid([u8; 3]),
    /// One color of this opacity over what the samples hold. Only for triangles that come after
    /// all that lie behind them.
    Clear([u8; 3], u8),
    Gradient {
        gradient: usize,
        t: [f64; 3],
        brightness: f64,
        /// The white part of the light, added to each channel.
        white: u8,
    },
    Lit([CornerLight; 3]),
    /// The pattern tile at the index `tile` of [`Inks::tiles`], each corner at its place `at` in
    /// the slice's texture, in pixels across and down.
    Tile {
        tile: usize,
        at: [[f64; 2]; 3],
        brightness: f64,
    },
}

/// What the triangles of a picture take their colors from, by index.
#[derive(Clone, Debug, Default)]
pub(crate) struct Inks<'a> {
    /// The stops of the gradients.
    pub(crate) gradients: Vec<&'a [crate::GradientStop]>,
    /// The pattern tiles.
    pub(crate) tiles: Vec<&'a crate::SliceTile>,
}

/// The light of one corner of a lit triangle, in levels of 0 to 255: the part of its fill that
/// it keeps, each channel, and the white of its highlight. Each part blends across the triangle
/// on its own, and a sample's color is their sum, at most 255.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CornerLight {
    pub(crate) colored: [f64; 3],
    pub(crate) white: f64,
}

/// One triangle of the picture with its shading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Triangle {
    pub(crate) corners: [Projected; 3],
    pub(crate) fill: TriangleFill,
}

impl Triangle {
    /// A flat-shaded triangle.
    pub(crate) const fn solid(corners: [Projected; 3], color: [u8; 3]) -> Self {
        Self {
            corners,
            fill: TriangleFill::Solid(color),
        }
    }
}

/// The bytes of one RGBA pixel.
pub(crate) const RGBA: u64 = 4;

/// The places of the samples in a pixel, in 16ths of a pixel from its center.
pub(crate) const PLACES: [(i8, i8); 8] = [
    (1, -3),
    (-1, 3),
    (5, 1),
    (-3, -5),
    (-5, 5),
    (-7, -1),
    (3, 7),
    (7, -7),
];

/// How far the samples of a pixel lie from its center up or down at most, in pixels.
const REACH: f64 = 7.0 / 16.0;

/// The alpha of a pixel by how many of its samples the triangles cover.
const ALPHA: [u8; 9] = [0, 32, 64, 96, 127, 159, 191, 223, 255];

/// How much nearer a translucent triangle must be than what a sample holds. The faces that lie one
/// over the other are a whole unit of inverse depth apart.
const HALF_AHEAD: f64 = 0.5;

/// One sample: the inverse depth of the nearest triangle that covers it, and its color.
#[derive(Clone, Copy)]
struct Sample {
    nearness: f64,
    color: Option<[u8; 3]>,
    alpha: u8,
}

impl Sample {
    /// The sample under `color` of the opacity `alpha`, at the inverse depth `nearness`.
    fn under(self, (color, alpha): ([u8; 3], u8), nearness: f64) -> Self {
        let Some(below) = self.color.filter(|_| alpha < u8::MAX) else {
            return Self {
                nearness,
                color: Some(color),
                alpha,
            };
        };
        let whole = f64::from(u8::MAX);
        let (over, rest) = (f64::from(alpha), f64::from(self.alpha));
        let shown = rest * (whole - over) / whole;
        let sum = over + shown;
        let mix = |above: u8, below: u8| {
            level((f64::from(above) * over + f64::from(below) * shown) / sum.max(1.0))
        };
        let mut mixed = color;
        for (channel, below) in mixed.iter_mut().zip(below) {
            *channel = mix(*channel, below);
        }
        Self {
            nearness,
            color: Some(mixed),
            alpha: level(sum),
        }
    }
}

/// The pixels of a picture of `size` that shows `triangles`, which take gradients and patterns
/// from `inks`.
pub(crate) fn draw_with_inks(
    (width, height): (u32, u32),
    triangles: &[Triangle],
    inks: &Inks<'_>,
) -> Vec<u8> {
    let columns = usize::try_from(width).unwrap_or(0);
    let rows = usize::try_from(height).unwrap_or(0);
    let mut samples = vec![
        Sample {
            nearness: 0.0,
            color: None,
            alpha: 0,
        };
        columns * rows * PLACES.len()
    ];
    for triangle in triangles {
        cover(triangle, (columns, rows), inks, &mut samples);
    }
    samples
        .as_chunks::<{ PLACES.len() }>()
        .0
        .iter()
        .flat_map(|pixel| resolve(pixel))
        .collect()
}

/// Marks the samples that `triangle` covers nearer than what they hold.
fn cover(
    triangle: &Triangle,
    (columns, rows): (usize, usize),
    inks: &Inks<'_>,
    samples: &mut [Sample],
) {
    let [a, b, c] = triangle.corners;
    let area = edge(a, b, (c.x, c.y));
    if area == 0.0 {
        return;
    }
    let Some((left, right, top, bottom)) = bounds(&triangle.corners, (columns, rows)) else {
        return;
    };
    for row in top..bottom {
        let Some((first, last)) = row_columns(&triangle.corners, row, (left, right)) else {
            continue;
        };
        for column in first..last {
            let first = (row * columns + column) * PLACES.len();
            if let Some(pixel) = samples.get_mut(first..first + PLACES.len()) {
                cover_pixel(triangle, area, (column, row), inks, pixel);
            }
        }
    }
}

/// Marks the samples `pixel` of the pixel at `column` and `row` that `triangle`, of twice the
/// signed area `area`, covers nearer than what they hold.
fn cover_pixel(
    triangle: &Triangle,
    area: f64,
    pixel_at: (usize, usize),
    inks: &Inks<'_>,
    pixel: &mut [Sample],
) {
    let [a, b, c] = triangle.corners;
    // A pattern gives a pixel one color, that of its center.
    let middle = matches!(triangle.fill, TriangleFill::Tile { .. }).then(|| {
        let center = at(pixel_at, (0, 0));
        let [wa, wb, wc] =
            [edge(b, c, center), edge(c, a, center), edge(a, b, center)].map(|w| w / area);
        let inv = [wa / a.depth, wb / b.depth, wc / c.depth];
        sample_color(triangle.fill, inv, inv[0] + inv[1] + inv[2], inks)
    });
    // The halves of a translucent face share the samples on their common side, which take it once.
    let ahead = match triangle.fill {
        TriangleFill::Clear(..) => HALF_AHEAD,
        _ => 0.0,
    };
    for (sample, place) in pixel.iter_mut().zip(PLACES) {
        let point = at(pixel_at, place);
        let [wa, wb, wc] =
            [edge(b, c, point), edge(c, a, point), edge(a, b, point)].map(|w| w / area);
        if wa < 0.0 || wb < 0.0 || wc < 0.0 {
            continue;
        }
        let inv = [wa / a.depth, wb / b.depth, wc / c.depth];
        let nearness = inv[0] + inv[1] + inv[2];
        if nearness > sample.nearness + ahead {
            let color = middle.unwrap_or_else(|| sample_color(triangle.fill, inv, nearness, inks));
            let alpha = match triangle.fill {
                TriangleFill::Clear(_, alpha) => alpha,
                _ => u8::MAX,
            };
            *sample = sample.under((color, alpha), nearness);
        }
    }
}

/// Evaluates the lit RGB color of `fill` for one covered sample with perspective weights `inv`.
fn sample_color(fill: TriangleFill, inv: [f64; 3], nearness: f64, inks: &Inks<'_>) -> [u8; 3] {
    match fill {
        TriangleFill::Solid(rgb) | TriangleFill::Clear(rgb, _) => rgb,
        TriangleFill::Gradient {
            gradient,
            t,
            brightness,
            white,
        } => {
            let param = (inv[0] * t[0] + inv[1] * t[1] + inv[2] * t[2]) / nearness;
            let stops = inks.gradients.get(gradient).copied().unwrap_or(&[]);
            let [r, g, b, _] = crate::gradient::sample_stops(stops, param);
            crate::pie::tone([r, g, b], brightness).map(|channel| channel.saturating_add(white))
        }
        TriangleFill::Tile {
            tile,
            at,
            brightness,
        } => {
            let place = |axis: fn(&[f64; 2]) -> f64| -> f64 {
                let parts = inv.iter().zip(&at).map(|(w, corner)| w * axis(corner));
                parts.sum::<f64>() / nearness
            };
            let place = [place(|p| p[0]), place(|p| p[1])];
            let color =
                (inks.tiles.get(tile)).map_or([0.0; 3], |tile| crate::pie::tile_color(tile, place));
            color.map(|channel| level(channel * brightness))
        }
        TriangleFill::Lit(corners) => {
            let weights = inv.map(|w| w / nearness);
            let blend = |part: fn(&CornerLight) -> f64| -> f64 {
                weights.iter().zip(&corners).map(|(w, c)| w * part(c)).sum()
            };
            let white = blend(|c| c.white);
            [
                level(blend(|c| c.colored[0]) + white),
                level(blend(|c| c.colored[1]) + white),
                level(blend(|c| c.colored[2]) + white),
            ]
        }
    }
}

/// The level of `value`, rounded to the nearest and cut at 0 and 255.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to 0 to 255 before the cast"
)]
pub(crate) fn level(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

/// Twice the signed area of the triangle `from`, `to`, `point`.
fn edge(from: Projected, to: Projected, (x, y): (f64, f64)) -> f64 {
    (to.x - from.x) * (y - from.y) - (to.y - from.y) * (x - from.x)
}

/// The place of the sample at `place` in the pixel of `column` and `row`.
#[expect(
    clippy::cast_precision_loss,
    reason = "a pixel's column and row are far below 2^52"
)]
fn at((column, row): (usize, usize), (x, y): (i8, i8)) -> (f64, f64) {
    (
        column as f64 + 0.5 + f64::from(x) / 16.0,
        row as f64 + 0.5 + f64::from(y) / 16.0,
    )
}

/// The columns and rows of the pixels that `corners` may cover, from the first to past the
/// last, or `None` when they cover none of the picture's.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "the values are clamped to the picture's pixels before the cast"
)]
fn bounds(
    corners: &[Projected; 3],
    (columns, rows): (usize, usize),
) -> Option<(usize, usize, usize, usize)> {
    let xs = corners.map(|p| p.x);
    let ys = corners.map(|p| p.y);
    let low = |values: [f64; 3], most: usize| {
        values
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min)
            .floor()
            .clamp(0.0, most as f64) as usize
    };
    let high = |values: [f64; 3], most: usize| {
        (values
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)
            .floor()
            + 1.0)
            .clamp(0.0, most as f64) as usize
    };
    let (left, right) = (low(xs, columns), high(xs, columns));
    let (top, bottom) = (low(ys, rows), high(ys, rows));
    (left < right && top < bottom).then_some((left, right, top, bottom))
}

/// The columns of the pixels in `row`, within `left` to past `right`, whose samples
/// `corners` may cover: those within a pixel of where the triangle meets the band of the row's
/// samples. `None` when it meets none.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a row is far below 2^52, and the columns are clamped to the picture before the cast"
)]
fn row_columns(
    corners: &[Projected; 3],
    row: usize,
    (left, right): (usize, usize),
) -> Option<(usize, usize)> {
    let middle = row as f64 + 0.5;
    let (top, bottom) = (middle - REACH, middle + REACH);
    let mut xs = corners
        .iter()
        .filter(|p| (top..=bottom).contains(&p.y))
        .map(|p| p.x)
        .collect::<Vec<_>>();
    let sides = [(0, 1), (1, 2), (2, 0)];
    for (from, to) in sides.map(|(i, j)| (corners.get(i), corners.get(j))) {
        let (Some(from), Some(to)) = (from, to) else {
            continue;
        };
        let rise = to.y - from.y;
        for y in [top, bottom] {
            if (from.y - y) * (to.y - y) <= 0.0 && rise != 0.0 {
                xs.push(from.x + (to.x - from.x) * (y - from.y) / rise);
            }
        }
    }
    let low = xs.iter().copied().fold(f64::INFINITY, f64::min);
    let high = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if low > high {
        return None;
    }
    let first = (low.floor() - 1.0).clamp(left as f64, right as f64) as usize;
    let last = (high.floor() + 2.0).clamp(left as f64, right as f64) as usize;
    (first < last).then_some((first, last))
}

/// The RGBA pixel of the samples `pixel`, some of which are translucent: each counts by its
/// opacity.
fn resolve_clear(pixel: &[Sample]) -> [u8; 4] {
    let mut sums = [0.0; 3];
    let mut weight = 0.0;
    let mut count = 0.0;
    for sample in pixel {
        count += 1.0;
        let Some(color) = sample.color else {
            continue;
        };
        let alpha = f64::from(sample.alpha);
        weight += alpha;
        for (sum, channel) in sums.iter_mut().zip(color) {
            *sum += alpha * f64::from(channel);
        }
    }
    if weight == 0.0 {
        return [0; 4];
    }
    let [r, g, b] = sums.map(|sum| level(sum / weight));
    [r, g, b, level(weight / count)]
}

/// The RGBA pixel of the samples `pixel`.
fn resolve(pixel: &[Sample]) -> [u8; 4] {
    if (pixel.iter()).any(|sample| sample.color.is_some() && sample.alpha < u8::MAX) {
        return resolve_clear(pixel);
    }
    let mut sums = [0_u32; 3];
    let mut covered = 0_u8;
    for color in pixel.iter().filter_map(|s| s.color) {
        covered += 1;
        for (sum, channel) in sums.iter_mut().zip(color) {
            *sum += u32::from(channel);
        }
    }
    if covered == 0 {
        return [0; 4];
    }
    let count = u32::from(covered);
    let [r, g, b] = sums.map(|sum| u8::try_from((sum + count / 2) / count).unwrap_or(u8::MAX));
    let alpha = ALPHA.get(usize::from(covered)).copied().unwrap_or(u8::MAX);
    [r, g, b, alpha]
}
