//! The parameter registry of the effect pictures: every decimal number that they use, except the
//! numbers of plain geometry and pixel arithmetic (0, 0.5, 1, 2, 3, 4, 100 and 255) and guards
//! of at most a millionth against a division by zero, and the whole numbers that were chosen to
//! match Word.
//!
//! The doc comment of each constant says what the value is and ends with its unit and its
//! status. The statuses are:
//!
//! - `derived`: it follows from units or other parameters.
//! - `fitted`: empirical target-matching value.
//! - `limit`: a value of F-Office itself that does not model Word, such as the widest blur that
//!   it draws or the order in which it draws faces of one depth.

use crate::DEGREE;
use crate::bevel::{LightSpec, PhongLight, RigSpec};

// The light rigs and the cross-sections of a shape's bevel.

/// The three lights of the rig `threePt`, for a shape seen from the front and for one seen in
/// an isometric view. The highlight of each falls off with the eighth power of the cosine, and
/// a face without light is black.
///
/// - unit: a direction to the right, up and out of the shape; shares of the fill and of white
/// - status: fitted
pub const THREE_PT_LIGHTS: [PhongLight; 3] = [
    PhongLight {
        dir: [-0.28141, 0.70367, 0.65243],
        diffuse: 1.0553,
        specular: 0.3268,
    },
    PhongLight {
        dir: [-0.28883, -0.59524, -0.74984],
        diffuse: 0.9951,
        specular: 0.2714,
    },
    PhongLight {
        dir: [0.22733, -0.72970, 0.64487],
        diffuse: 0.5312,
        specular: 0.1340,
    },
];

/// The rig `flat`: nearly the whole fill without light, and a faint highlight at the upper right
/// and at the lower left.
///
/// - unit: directions to the right, up and toward the viewer; shares of the fill and of white;
///   powers of the cosine
/// - status: fitted
pub const FLAT_RIG: RigSpec = RigSpec {
    ambient: 0.992,
    lights: [
        LightSpec {
            dir: [0.45, 0.45, 0.77],
            diffuse: 0.0,
            specular: 0.07,
            shininess: 48.0,
        },
        LightSpec {
            dir: [-0.45, -0.45, 0.77],
            diffuse: 0.0,
            specular: 0.01,
            shininess: 48.0,
        },
    ],
};

/// The rig `balanced`: a strong light from the upper left and a weak one from the lower right.
///
/// - unit: directions to the right, up and toward the viewer; shares of the fill and of white;
///   powers of the cosine
/// - status: fitted
pub const BALANCED_RIG: RigSpec = RigSpec {
    ambient: 0.32,
    lights: [
        LightSpec {
            dir: [-0.35, 0.65, 0.67],
            diffuse: 0.68,
            specular: 0.22,
            shininess: 24.0,
        },
        LightSpec {
            dir: [0.40, -0.55, 0.73],
            diffuse: 0.30,
            specular: 0.06,
            shininess: 24.0,
        },
    ],
};

/// The least radicand `1 - (1 - u)^2` of the bevel `circle`, which bounds its slope at the edge.
///
/// - unit: square of a share of the bevel's width
/// - status: fitted
pub const CIRCLE_RADICAND_FLOOR: f64 = 0.02;

/// The least radicand `1 - (1 - u)^2` of the bevel `softRound`, which bounds its slope at the
/// edge.
///
/// - unit: square of a share of the bevel's width
/// - status: fitted
pub const SOFT_ROUND_RADICAND_FLOOR: f64 = 0.015;

/// The slope of the bevel `softRound` as a share of that of `circle`.
///
/// - unit: share
/// - status: fitted
pub const SOFT_ROUND_SLOPE_SCALE: f64 = 0.85;

/// Where the outer ramp of the bevel `relaxedInset` ends, inward from the edge.
///
/// - unit: share of the bevel's width
/// - status: fitted
pub const RELAXED_INSET_OUTER_END: f64 = 0.35;

/// The slope of the outer ramp of the bevel `relaxedInset` at the edge.
///
/// - unit: share of the bevel's height over its width
/// - status: fitted
pub const RELAXED_INSET_OUTER_SLOPE: f64 = 1.2;

/// Where the flat shelf of the bevel `relaxedInset` ends and its groove begins, inward from the
/// edge.
///
/// - unit: share of the bevel's width
/// - status: fitted
pub const RELAXED_INSET_SHELF_END: f64 = 0.50;

/// The steepest slope of the groove of the bevel `relaxedInset`.
///
/// - unit: share of the bevel's height over its width
/// - status: fitted
pub const RELAXED_INSET_GROOVE_SLOPE: f64 = 2.2;

// The light of the flat faces of a 3-D column figure.

/// The share of each channel of a fill that a flat face keeps without light.
///
/// - unit: share
/// - status: fitted
pub const COLUMN_FACE_AMBIENT: f64 = 0.4;

/// The share of each channel of a fill that the light adds where it meets a flat face head on.
///
/// - unit: share
/// - status: fitted
pub const COLUMN_FACE_DIFFUSE: f64 = 0.75;

/// The direction toward the light of the flat faces before it is made of length one: to the
/// right, up and toward the viewer.
///
/// - unit: a direction to the right, up and away from the viewer
/// - status: fitted
pub const COLUMN_FACE_TOWARD_LIGHT: [f64; 3] = [0.4, 0.6, -1.0];

/// The white part where the light that a flat face mirrors meets the viewer head on.
///
/// - unit: levels of 0 to 255
/// - status: fitted
pub const COLUMN_FACE_HIGHLIGHT: f64 = 57.33;

/// The power of the cosine by which the white part of a flat face falls off away from its
/// middle.
///
/// - unit: power
/// - status: fitted
pub const COLUMN_FACE_SHININESS: u32 = 8;

/// The steps in which a lit flat face keeps each channel, from none to a full channel.
///
/// - unit: steps
/// - status: fitted
pub const COLUMN_FACE_STEPS: u16 = 128;

// The light and the facets of the curved sides of round and pointed 3-D columns.

/// The share of each channel of a fill that a corner of a curved side keeps without light.
///
/// - unit: share
/// - status: fitted
pub const COLUMN_CURVE_AMBIENT: f64 = 0.3895;

/// The share of each channel of a fill that the light adds where it meets a curved side head on.
///
/// - unit: share
/// - status: fitted
pub const COLUMN_CURVE_DIFFUSE: f64 = 0.7543;

/// How far the direction toward the light of a curved side turns to the right of the direction
/// toward the viewer: 21.75 degrees.
///
/// - unit: sixty-thousandths of a degree
/// - status: fitted
pub const COLUMN_CURVE_LIGHT_TURN: i64 = 21 * DEGREE + 3 * DEGREE / 4;

/// How far the direction toward the light of a curved side rises above the direction toward the
/// viewer: 29.5 degrees.
///
/// - unit: sixty-thousandths of a degree
/// - status: fitted
pub const COLUMN_CURVE_LIGHT_RISE: i64 = 29 * DEGREE + DEGREE / 2;

/// The white of a highlight where the light that a curved side mirrors meets the viewer head on.
///
/// - unit: levels of 0 to 255
/// - status: fitted
pub const COLUMN_CURVE_HIGHLIGHT: f64 = 56.29;

/// The power of the cosine by which a highlight of a curved side falls off away from its middle.
///
/// - unit: power
/// - status: fitted
pub const COLUMN_CURVE_SHININESS: f64 = 8.1;

/// The angle of one facet of a round column's side: 10 degrees.
///
/// - unit: sixty-thousandths of a degree
/// - status: fitted
pub const COLUMN_FACET: i64 = 10 * DEGREE;

// The light of a 3-D pie, and the texture of a slice with a pattern.

/// The share of a pie face's color that it keeps without light.
///
/// - unit: share
/// - status: fitted
pub const PIE_AMBIENT: f64 = 0.3895;

/// The size of each part of a pie's light: to the right, up the picture and away from the
/// viewer.
///
/// - unit: share of the color
/// - status: fitted
pub const PIE_LIGHT_PART: f64 = 0.4355;

/// A tile's side in a slice's texture: 6 pt at 200 pixels per inch.
///
/// - unit: pixels of the texture
/// - status: derived
pub const PIE_TILE: f64 = 50.0 / 3.0;

/// The longest box side in the picture that a texture of [`PIE_TEXTURE_ACROSS`] by
/// [`PIE_TEXTURE_DOWN`] pixels serves. Twice the side takes twice the pixels.
///
/// - unit: pixels of the picture
/// - status: fitted
pub const PIE_TEXTURE_BOX: f64 = 320.5;

/// The pixels across the texture of a box side up to [`PIE_TEXTURE_BOX`].
///
/// - unit: pixels of the texture
/// - status: fitted
pub const PIE_TEXTURE_ACROSS: f64 = 1_024.0;

/// The pixels down the texture of a box side up to [`PIE_TEXTURE_BOX`].
///
/// - unit: pixels of the texture
/// - status: fitted
pub const PIE_TEXTURE_DOWN: f64 = 256.0;

/// The perimeter of the circle of diameter 1 by which the texture passes a slice's top face:
/// that of 32 chords.
///
/// - unit: widths of the slice's box
/// - status: fitted
pub const PIE_TEXTURE_PERIMETER: f64 = 3.1365;

/// Where the first whole tile starts in a slice's texture, across and down.
///
/// - unit: pixels of the texture
/// - status: fitted
pub const PIE_TEXTURE_FIRST: [f64; 2] = [8.5, 13.2];

/// The part of the texture across at which the middle of a slice's box lies on the top face.
///
/// - unit: share of the texture's width
/// - status: fitted
pub const PIE_TEXTURE_MIDDLE: f64 = 0.159_16;

// Units and limits of the drawing itself.

/// The width or the height of a column's front in the units of a gradient's axis.
///
/// - unit: hundred-thousandths of the front
/// - status: derived
pub const WHOLE_FRONT: f64 = 100_000.0;

/// The end of a gradient's axis in the units of its stops' positions.
///
/// - unit: millionths of the axis
/// - status: derived
pub const GRADIENT_STOP_END: f64 = 1_000_000.0;

/// The parts of a pixel's side in which the places of its samples are given.
///
/// - unit: parts of a pixel
/// - status: derived
pub const SAMPLE_PARTS: f64 = 16.0;

/// How far the samples of a pixel lie from its center up or down at most.
///
/// - unit: pixels
/// - status: derived
pub const SAMPLE_REACH: f64 = 7.0 / SAMPLE_PARTS;

/// How far a blur reaches at each side. The standard deviation of a shadow's blur is a third of
/// its radius, so the blur ends at the radius.
///
/// - unit: standard deviations
/// - status: derived
pub const BLUR_REACH: f64 = 3.0;

/// The widest standard deviation of a blur.
///
/// - unit: pixels
/// - status: limit
pub const MOST_BLUR_PIXELS: f64 = 4_096.0;

/// The widest stroke along an outline.
///
/// - unit: pixels
/// - status: limit
pub const MOST_STROKE_PIXELS: f64 = 4_096.0;

/// A squared distance above that of any two pixels of a picture, for a pixel without an edge.
///
/// - unit: square pixels
/// - status: limit
pub const FAR_DISTANCE_SQUARED: f64 = 1e18;

/// The rows of buckets by which an isometric picture finds the edges near a pixel.
///
/// - unit: buckets
/// - status: limit
pub const EDGE_BUCKET_COUNT: f64 = 256.0;

/// The exponent from which `exp(-x)` counts as 0, below the least number of an `f64`.
///
/// - unit: exponent
/// - status: limit
pub const EXP_UNDERFLOW: f64 = 750.0;

/// How far wall fills lie behind the wall borders, gridlines and columns of the same place.
///
/// - unit: share of the diagonal of the 3-D box
/// - status: limit
pub const WALL_DEPTH_BIAS: f64 = 2.0e-3;

/// How far wall borders lie behind the gridlines and columns of the same place.
///
/// - unit: share of the diagonal of the 3-D box
/// - status: limit
pub const BORDER_DEPTH_BIAS: f64 = 1.2e-3;

/// How far gridlines lie behind the columns of the same place.
///
/// - unit: share of the diagonal of the 3-D box
/// - status: limit
pub const LINE_DEPTH_BIAS: f64 = 6.0e-4;

/// The distance of the viewer of an orthographic view, in the longest sides of the 3-D box, so
/// far that the inverse of the depth is linear across a triangle.
///
/// - unit: longest sides of the box
/// - status: limit
pub const ORTHO_DEPTH_SIDES: f64 = 1.0e4;

/// What the distance of the viewer of an orthographic view has beside [`ORTHO_DEPTH_SIDES`], so
/// that a box without a size has a depth.
///
/// - unit: pixels
/// - status: limit
pub const ORTHO_DEPTH_LEAST: f64 = 10.0;

/// Where the free facets and strokes of an oblique figure start in the slot of depth that they
/// share.
///
/// - unit: share of the slot
/// - status: limit
pub const OBLIQUE_DEPTH_START: f64 = 0.05;

/// The part of the slot of depth over which the free facets and strokes of an oblique figure
/// spread.
///
/// - unit: share of the slot
/// - status: limit
pub const OBLIQUE_DEPTH_SPAN: f64 = 0.85;

/// The least depth of a free facet or stroke of an oblique figure.
///
/// - unit: share of the slot
/// - status: limit
pub const OBLIQUE_DEPTH_LEAST: f64 = 1e-4;

/// How far a free stroke of an oblique figure moves from the facets of the same place.
///
/// - unit: share of the slot
/// - status: limit
pub const OBLIQUE_STROKE_BIAS: f64 = -0.004;
