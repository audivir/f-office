//! The contact sheet of the visual tests: every scene's picture on one page with its name, what
//! it shows and its verdict, and the map of the differences next to a changed picture, so that a
//! person reads the state of the editor's canvas at a glance.

use std::sync::Arc;

use gpui::{
    Context, Hsla, IntoElement, ParentElement as _, Pixels, Render, RenderImage, Size, Styled as _,
    Window, div, img, px, rgb, size,
};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use crate::compare::Verdict;
use crate::painter::{LABEL_FONT, SCENE_WINDOW};
use crate::scenes::Scene;

/// The scenes on one row of the sheet.
const COLUMNS: usize = 3;
/// The space between tiles and around them, in logical pixels.
const GAP: f32 = 16.0;
/// The height of a tile's lines of words, in logical pixels.
const WORDS_HEIGHT: f32 = 44.0;
/// How much smaller than its window a scene's picture is on the sheet.
const SHRINK: f32 = 2.0;

/// One scene on the sheet.
pub struct Tile {
    name: &'static str,
    shows: &'static str,
    words: String,
    fails: bool,
    picture: Arc<RenderImage>,
    map: Option<Arc<RenderImage>>,
}

impl Tile {
    /// The tile of `scene`, whose picture is `picture` and whose verdict is `verdict`.
    pub fn new(scene: &Scene, picture: &RgbaImage, verdict: &Verdict) -> Self {
        Self {
            name: scene.name,
            shows: scene.shows,
            words: verdict.words(),
            fails: verdict.fails(),
            picture: render_image(picture),
            map: match verdict {
                Verdict::Changed { map, .. } => Some(render_image(map)),
                _ => None,
            },
        }
    }
}

/// The contact sheet of `tiles`.
pub struct ContactSheet {
    tiles: Vec<Tile>,
}

impl ContactSheet {
    /// The sheet of `tiles`, in their order.
    pub fn new(tiles: Vec<Tile>) -> Self {
        Self { tiles }
    }

    /// The size of the sheet's window: [`COLUMNS`] tiles a row, a changed tile as wide as two.
    pub fn size(&self) -> Size<Pixels> {
        let slots: usize = self
            .tiles
            .iter()
            .map(|tile| if tile.map.is_some() { 2 } else { 1 })
            .sum();
        let rows = slots.div_ceil(COLUMNS).max(1);
        let tile = tile_size();
        let width = GAP + COLUMNS as f32 * (f32::from(tile.width) + GAP);
        let height = GAP + rows as f32 * (f32::from(tile.height) + WORDS_HEIGHT + GAP);
        size(px(width), px(height))
    }
}

impl Render for ContactSheet {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tile = tile_size();
        div()
            .size_full()
            .bg(rgb(0x00e8_e8e8))
            .p(px(GAP))
            .flex()
            .flex_wrap()
            .gap(px(GAP))
            .font_family(LABEL_FONT)
            .text_size(px(13.0))
            .text_color(rgb(0x0020_2020))
            .children(self.tiles.iter().map(|scene| {
                let border: Hsla = if scene.fails {
                    rgb(0x00d0_2020).into()
                } else {
                    rgb(0x00a0_a0a0).into()
                };
                let picture = |image: &Arc<RenderImage>| {
                    img(image.clone())
                        .w(tile.width)
                        .h(tile.height)
                        .border_1()
                        .border_color(border)
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(GAP))
                            .child(picture(&scene.picture))
                            .children(scene.map.as_ref().map(picture)),
                    )
                    .child(format!("{}: {}", scene.name, scene.words))
                    .child(div().text_color(rgb(0x0060_6060)).child(scene.shows))
            }))
    }
}

/// The size of a scene's picture on the sheet.
fn tile_size() -> Size<Pixels> {
    size(
        px(f32::from(SCENE_WINDOW.width) / SHRINK),
        px(f32::from(SCENE_WINDOW.height) / SHRINK),
    )
}

/// `image` as an image that GPUI draws, whose pixels are in BGRA order.
fn render_image(image: &RgbaImage) -> Arc<RenderImage> {
    let mut bgra = image.clone();
    for pixel in bgra.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(smallvec![Frame::new(bgra)]))
}
