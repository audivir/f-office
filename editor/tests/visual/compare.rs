//! The comparison of a scene's picture with its golden image, by image-compare's hybrid
//! comparison: the structure of the light by SSIM over windows of 8 by 8 pixels, and the
//! differences of color by their root mean square, each place on its own.

use image::{RgbImage, RgbaImage};
use image_compare::rgb_hybrid_compare;

/// The largest difference of one place of a picture from its golden image, as one minus the
/// similarity of its window, that still counts as the same picture: room for the antialiasing of
/// another build of the software renderer, below the difference of a caret one character away
/// (`a_caret_one_character_away_is_a_change` measures it).
pub const LARGEST_SAME_DIFFERENCE: f32 = 0.1;

/// How a scene's picture compares with its golden image.
pub enum Verdict {
    /// The picture is the golden image, within [`LARGEST_SAME_DIFFERENCE`].
    Same {
        /// The largest difference of one place.
        largest: f32,
    },
    /// The picture differs from the golden image.
    Changed {
        /// The largest difference of one place.
        largest: f32,
        /// The differences of each place: red for structure, green and blue for color, black
        /// where the pictures are the same.
        map: RgbaImage,
    },
    /// The golden image has another size than the picture.
    Resized {
        /// The size of the golden image, in pixels.
        golden: (u32, u32),
    },
    /// The scene has no golden image.
    New,
    /// The picture became the scene's golden image.
    Written,
}

impl Verdict {
    /// Whether the picture fails the test.
    pub fn fails(&self) -> bool {
        matches!(
            self,
            Verdict::Changed { .. } | Verdict::Resized { .. } | Verdict::New
        )
    }

    /// The verdict in a few words, for the contact sheet and the test's message.
    pub fn words(&self) -> String {
        match self {
            Verdict::Same { largest } => format!("same (largest difference {largest:.4})"),
            Verdict::Changed { largest, .. } => {
                format!("CHANGED (largest difference {largest:.4})")
            }
            Verdict::Resized { golden } => {
                format!("RESIZED (golden image {} x {})", golden.0, golden.1)
            }
            Verdict::New => "NEW (no golden image)".to_owned(),
            Verdict::Written => "written as the golden image".to_owned(),
        }
    }
}

/// The largest difference of one place between `first` and `second`, which have the same size,
/// read from the map of the differences in steps of 1/255, with the map.
pub fn differences(first: &RgbaImage, second: &RgbaImage) -> (f32, RgbaImage) {
    let similarity = rgb_hybrid_compare(&opaque(first), &opaque(second))
        .expect("the pictures have the same size");
    let map = similarity.image.to_color_map().to_rgba8();
    let largest = map
        .pixels()
        .flat_map(|pixel| [pixel.0[0], pixel.0[1], pixel.0[2]])
        .max()
        .unwrap_or(0);
    (f32::from(largest) / 255.0, map)
}

/// How `picture` compares with `golden`.
pub fn verdict(picture: &RgbaImage, golden: &RgbaImage) -> Verdict {
    if picture.dimensions() != golden.dimensions() {
        return Verdict::Resized {
            golden: golden.dimensions(),
        };
    }
    let (largest, map) = differences(picture, golden);
    if largest <= LARGEST_SAME_DIFFERENCE {
        Verdict::Same { largest }
    } else {
        Verdict::Changed { largest, map }
    }
}

/// The color of each pixel of `image`, whose windows are opaque.
fn opaque(image: &RgbaImage) -> RgbImage {
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [red, green, blue, _] = image.get_pixel(x, y).0;
        image::Rgb([red, green, blue])
    })
}
