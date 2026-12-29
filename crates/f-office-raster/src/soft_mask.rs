//! The share at which a soft mask shows its group at each pixel, from the drawn picture of the
//! mask's items.
//!
//! A luminosity mask's items paint over its opaque backdrop, and each pixel's share is the gray
//! of its color by PDF's conversion of a color in `DeviceRGB` to `DeviceGray`: 0.30 of red, 0.59
//! of green and 0.11 of blue. An alpha mask's items paint over nothing, and each pixel's share is
//! how much of it they cover.

use f_office_paint::{MaskKind, Rgb};
use vello_cpu::color::{AlphaColor, Srgb};

/// The color on which the items of a mask of `kind` paint: the opaque backdrop of a luminosity
/// mask, or nothing for an alpha mask.
pub(crate) fn ground(kind: MaskKind, backdrop: Rgb) -> AlphaColor<Srgb> {
    match kind {
        MaskKind::Alpha => AlphaColor::TRANSPARENT,
        // A luminosity mask.
        _ => AlphaColor::from_rgb8(backdrop.r, backdrop.g, backdrop.b),
    }
}

/// The share of each pixel of `picture`, the drawn items of a mask of `kind` on their
/// [`ground`], in rows from the top.
pub(crate) fn shares(picture: &vello_cpu::Pixmap, kind: MaskKind) -> Vec<u8> {
    picture
        .data()
        .iter()
        .map(|pixel| match kind {
            MaskKind::Alpha => pixel.a,
            // A luminosity mask, whose pixels are opaque.
            _ => gray(pixel.r, pixel.g, pixel.b),
        })
        .collect()
}

/// The gray of a color in `DeviceRGB` by PDF's conversion to `DeviceGray`, rounded to the nearest
/// value.
fn gray(r: u8, g: u8, b: u8) -> u8 {
    let weighted = 30 * u32::from(r) + 59 * u32::from(g) + 11 * u32::from(b);
    u8::try_from((weighted + 50) / 100).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use super::gray;

    #[test]
    fn grays_by_the_pdf_conversion() {
        assert_eq!(gray(0, 0, 0), 0);
        assert_eq!(gray(255, 255, 255), 255);
        assert_eq!(gray(255, 0, 0), 77);
        assert_eq!(gray(0, 255, 0), 150);
        assert_eq!(gray(0, 0, 255), 28);
        assert_eq!(gray(128, 128, 128), 128);
    }
}
