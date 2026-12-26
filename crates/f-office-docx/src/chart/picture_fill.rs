//! The picture that fills a chart's plot area or its whole frame (`a:blipFill` of `c:spPr`):
//! stretched over the box, or laid in tiles from one of its corners,
//! its edges or its middle.

use f_office_paint::{Group, Item};
use f_office_units::{Edges, Length};
use f_office_xml::NodeId;

use crate::ns::C;
use crate::picture::Picture;
use crate::reader::PartReader;

/// A picture fill of a chart's plot area or frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureFill {
    /// The picture, whose frame is not that of the fill, with its tiles.
    picture: Picture,
    /// The insets of a picture without tiles, shares of the box (`a:fillRect`).
    insets: Edges<i64>,
}

impl PictureFill {
    /// The picture fill of the shape properties `props`, or `None` for another fill and for one
    /// without an embedded picture, which warns. A fill that says neither how it stretches nor how it tiles
    /// lies in tiles.
    fn read(reader: &mut PartReader, props: Option<NodeId>) -> Option<Self> {
        let doc = reader.doc;
        let fill = f_office_drawingml::shape::picture_fill(doc, props?)?;
        let Some((picture, insets)) = Picture::of_fill(reader, fill) else {
            reader.warn_of_picture_fill(props);
            return None;
        };
        Some(Self { picture, insets })
    }

    /// The relationship ID of the picture.
    pub(crate) fn embed(&self) -> &str {
        &self.picture.embed
    }

    /// Gives the fill the image that its relationship names.
    pub(crate) fn give_image(&mut self, image: Option<f_office_paint::Image>) {
        self.picture.image = image;
    }

    /// The fill of the box `frame`, or `None` without an image that draws. A stretched picture is
    /// a group of its own, as the target writes the picture of a fill as the file stores it.
    pub(crate) fn item(&self, frame: Edges<Length>) -> Option<Item> {
        let size = (frame.width(), frame.height());
        let item = (self.picture.filling(size, self.insets)?).item(frame.left, frame.top)?;
        Some(match item {
            Item::Image(_) => Item::Group(Group::new(vec![item])),
            tiles => tiles,
        })
    }
}

/// The picture fills of a chart's plot area and of its frame.
pub(crate) type Fills = (Option<Box<PictureFill>>, Option<Box<PictureFill>>);

/// The picture fills of the chart part `space` (`c:chartSpace`).
pub(crate) fn read(reader: &mut PartReader, space: NodeId) -> Fills {
    let doc = reader.doc;
    let plot = (doc.child(space, C, "chart"))
        .and_then(|chart| doc.child(chart, C, "plotArea"))
        .and_then(|plot| doc.child(plot, C, "spPr"));
    let area = doc.child(space, C, "spPr");
    let mut fill = |props| PictureFill::read(reader, props).map(Box::new);
    (fill(plot), fill(area))
}

#[cfg(test)]
mod tests {
    use f_office_paint::Image;
    use f_office_xml::{Document, Limits};

    use super::*;
    use crate::ns::{A, R};

    /// The start of a PNG file of 40 by 20 pixels without a density: its header alone.
    fn image() -> Image {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(40_u32.to_be_bytes());
        png.extend(20_u32.to_be_bytes());
        png.extend([8, 2, 0, 0, 0, 0, 0, 0, 0]);
        png.extend(b"\0\0\0\0IDAT\0\0\0\0");
        Image::new(png)
    }

    fn points(count: i64) -> Length {
        Length::from_half_points(2 * count).unwrap()
    }

    /// The item of the fill with the cover `cover` in a box of 100 by 50 pt at (10, 20) pt.
    fn item(cover: &str) -> Item {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}" xmlns:r="{R}"><c:spPr><a:blipFill><a:blip r:embed="rId1"/>{cover}</a:blipFill></c:spPr></c:chartSpace>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let (_, area) = read(&mut PartReader::new(&doc), doc.root().unwrap());
        let mut fill = area.unwrap();
        assert_eq!(fill.embed(), "rId1");
        fill.give_image(Some(image()));
        let frame = Edges::placed(points(10), points(20), points(100), points(50)).unwrap();
        fill.item(frame).unwrap()
    }

    #[test]
    fn lays_the_first_tile_at_its_place_at_the_size_of_the_picture() {
        // 40 by 20 pixels at 96 per inch are 30 by 15 pt.
        let cases = [
            ("", (10, 20), (30, 15)),
            ("<a:tile/>", (10, 20), (30, 15)),
            (r#"<a:tile flip="xy" algn="tl"/>"#, (10, 20), (30, 15)),
            (r#"<a:tile sx="200000" sy="40000"/>"#, (10, 20), (60, 6)),
            (
                r#"<a:tile tx="63500" ty="-25400" algn="br"/>"#,
                (85, 53),
                (30, 15),
            ),
            (r#"<a:tile sy="200000" algn="ctr"/>"#, (45, 30), (30, 30)),
        ];
        for (cover, corner, size) in cases {
            let Item::Tiling(tiles) = item(cover) else {
                panic!("no tiles for {cover}")
            };
            let pair = |(a, b)| (points(a), points(b));
            assert_eq!((tiles.x, tiles.y), pair(corner), "{cover}");
            assert_eq!((tiles.width, tiles.height), pair(size), "{cover}");
            assert_eq!(tiles.commands.len(), 5);
        }
    }

    #[test]
    fn warns_of_a_picture_fill_without_an_embedded_picture() {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:spPr><a:blipFill><a:blip/></a:blipFill></c:spPr></c:chartSpace>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        let mut reader = PartReader::new(&doc);
        assert_eq!(read(&mut reader, doc.root().unwrap()), (None, None));
        let kinds: Vec<_> = (reader.drawing_warnings().iter())
            .map(|(warning, count)| (warning.kind(), count))
            .collect();
        assert_eq!(kinds, [("drawingml-picture-fill-not-supported", 1)]);
    }

    #[test]
    fn stretches_the_picture_between_its_insets_in_a_group_of_its_own() {
        let cover = r#"<a:stretch><a:fillRect l="10000" t="20000" r="30000"/></a:stretch>"#;
        let Item::Group(group) = item(cover) else {
            panic!("no group")
        };
        let [Item::Image(picture)] = group.items.as_slice() else {
            panic!("no picture")
        };
        assert_eq!((picture.x, picture.y), (points(20), points(30)));
        assert_eq!((picture.width, picture.height), (points(60), points(40)));
    }
}
