//! The tiles of a picture that fills a shape or a part of a chart (`a:tile` of `a:blipFill`).

use f_office_paint::{FillRule, Image, Item, PathCommand, Point, TilingItem};
use f_office_units::scale::DRAWING_WHOLE;
use f_office_units::{Edges, Length};
use f_office_xml::NodeId;

use super::natural::tile_size;
use crate::ns::A;
use crate::reader::PartReader;

/// Where the first tile lies along one side of the box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Align {
    /// At the left or the top.
    #[default]
    Start,
    /// In the middle.
    Middle,
    /// At the right or the bottom.
    End,
}

impl Align {
    /// How far a tile of `size` lies from the start of a side of `length`.
    fn offset(self, length: Length, size: Length) -> Length {
        match self {
            Self::Start => Length::ZERO,
            Self::Middle => (length - size).div_toward_zero(2),
            Self::End => length - size,
        }
    }
}

/// How a picture lies in tiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    /// The offset of the first tile, to the right and down (`tx`, `ty`).
    offset: (Length, Length),
    /// The size of a tile, across and down, in shares of the picture's own (`sx`, `sy`).
    scale: (i64, i64),
    /// The place of the first tile, across and down (`algn`).
    align: (Align, Align),
}

impl Tile {
    /// The first tile, of the size `size`, in the box `frame`.
    fn first(
        self,
        frame: Edges<Length>,
        (width, height): (Length, Length),
    ) -> Option<Edges<Length>> {
        let (across, down) = self.align;
        Edges::placed(
            frame.left + self.offset.0 + across.offset(frame.width(), width),
            frame.top + self.offset.1 + down.offset(frame.height(), height),
            width,
            height,
        )
    }

    /// The tiles of the picture fill `fill`, or `None` for one that is stretched (`a:stretch`).
    /// A fill that says neither lies in tiles of the picture's own size from the top left. The
    /// target mirrors no tile, whatever `flip` says.
    pub(crate) fn read(reader: &mut PartReader, fill: NodeId) -> Option<Self> {
        if reader.doc.child(fill, A, "stretch").is_some() {
            return None;
        }
        let Some(tile) = reader.doc.child(fill, A, "tile") else {
            return Some(Self {
                offset: (Length::ZERO, Length::ZERO),
                scale: (DRAWING_WHOLE, DRAWING_WHOLE),
                align: (Align::Start, Align::Start),
            });
        };
        let doc = reader.doc;
        let own = |name: &str| doc.attribute(tile, None, name);
        let align = match own("algn").unwrap_or("tl") {
            "t" => (Align::Middle, Align::Start),
            "tr" => (Align::End, Align::Start),
            "l" => (Align::Start, Align::Middle),
            "ctr" => (Align::Middle, Align::Middle),
            "r" => (Align::End, Align::Middle),
            "bl" => (Align::Start, Align::End),
            "b" => (Align::Middle, Align::End),
            "br" => (Align::End, Align::End),
            _ => (Align::Start, Align::Start),
        };
        let mut length = |name| reader.emu_length(tile, name).unwrap_or(Length::ZERO);
        let offset = (length("tx"), length("ty"));
        let share = |name| {
            own(name)
                .and_then(f_office_drawingml::color::percentage)
                .unwrap_or(DRAWING_WHOLE)
        };
        let scale = (share("sx"), share("sy"));
        Some(Self {
            offset,
            scale,
            align,
        })
    }

    /// The tiles of `image` in the box `frame`, or `None` for an image without pixels.
    pub(crate) fn item(self, image: Image, frame: Edges<Length>) -> Option<Item> {
        let first = self.first(frame, tile_size(&image, self.scale)?)?;
        let start = Point {
            x: frame.left,
            y: frame.top,
        };
        let others = [
            (frame.right, frame.top),
            (frame.right, frame.bottom),
            (frame.left, frame.bottom),
        ];
        let mut outline = vec![PathCommand::MoveTo(start)];
        outline.extend(others.map(|(x, y)| PathCommand::LineTo(Point { x, y })));
        outline.push(PathCommand::Close);
        Some(Item::Tiling(TilingItem::new(
            outline,
            FillRule::NonZero,
            Point {
                x: first.left,
                y: first.top,
            },
            (first.width(), first.height()),
            None,
            image,
        )))
    }
}
