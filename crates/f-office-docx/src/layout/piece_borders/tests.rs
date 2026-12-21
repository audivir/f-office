//! Tests of the pieces of page borders.

use f_office_paint::{GroupPlaces, ImageFormat, Item};
use f_office_units::{Edges, Length};

use super::{Piece, piece_items, piece_runs};
use crate::art_pictures::ArtPictures;
use crate::body::PieceSide;
use crate::grid::{Device, base_device};
use crate::props::{Color, PieceStyle};

fn side(style: PieceStyle) -> PieceSide {
    PieceSide {
        style,
        size: 8,
        space: Length::ZERO,
        color: Color::Rgb([192, 0, 0]),
    }
}

fn dots(device: &Device, (left, top, right, bottom): (i64, i64, i64, i64)) -> Edges<Length> {
    Edges {
        left: device.dots(left),
        top: device.dots(top),
        right: device.dots(right),
        bottom: device.dots(bottom),
    }
}

/// The pieces of each side's run, in the order top, left, bottom, right.
fn pieces_of(
    sides: &Edges<Option<PieceSide>>,
    edges: Edges<Length>,
    width: Edges<Length>,
) -> Vec<Vec<Piece>> {
    piece_runs(sides, (edges, width), &base_device())
        .iter()
        .map(super::PieceRun::pieces)
        .collect()
}

#[test]
fn lays_out_the_corner_squares_and_the_tiles_of_each_side() {
    // Four sides of `doubleWave`, band and tile 43 dots, with outer edges at the dots 100 and
    // 400: each run goes from 143 to 357, four tiles and a last piece of 42 dots. The left and
    // the right side own the top corners, the bottom side both bottom corners, each square drawn
    // twice.
    let device = base_device();
    let sides = Edges::from([Some(side(PieceStyle::DoubleWave)); 4]);
    let pieces = pieces_of(
        &sides,
        dots(&device, (100, 100, 400, 400)),
        dots(&device, (43, 43, 43, 43)),
    );
    let run = [(143, 43), (186, 43), (229, 43), (272, 43), (315, 42)];
    let corner = |at| [(at, 43), (at, 43)];
    assert_eq!(pieces[0], run);
    assert_eq!(pieces[1], [corner(100).as_slice(), &run].concat());
    assert_eq!(
        pieces[2],
        [corner(100).as_slice(), &corner(357), &run].concat()
    );
    assert_eq!(pieces[3], [corner(100).as_slice(), &run].concat());
}

#[test]
fn ends_a_side_across_over_the_width_of_a_side_of_another_style() {
    // A top side of `doubleWave` and a right side of `wave`, band 25 and tile 50: the top side
    // runs from the left edge to the right side's inner edge and then tiles its width as a run
    // of its own; the right side runs from the top side's inner edge to the bottom edge.
    let device = base_device();
    let sides = Edges::from([
        None,
        Some(side(PieceStyle::DoubleWave)),
        Some(side(PieceStyle::Wave)),
        None,
    ]);
    let pieces = pieces_of(
        &sides,
        dots(&device, (100, 100, 400, 400)),
        dots(&device, (0, 43, 25, 0)),
    );
    let top: Vec<Piece> = (0..6)
        .map(|index| (100 + 43 * index, 43))
        .chain([(358, 17), (375, 25)])
        .collect();
    assert_eq!(pieces[0], top);
    let right: Vec<Piece> = (0..5)
        .map(|index| (143 + 50 * index, 50))
        .chain([(393, 7)])
        .collect();
    assert_eq!(pieces[1], right);
}

#[test]
fn draws_no_side_whose_masks_are_missing_and_names_its_style_once() {
    let device = base_device();
    let mut items = Vec::new();
    let missing = piece_items(
        &Edges::from([Some(side(PieceStyle::DoubleWave)); 4]),
        (
            dots(&device, (100, 100, 400, 400)),
            dots(&device, (43, 43, 43, 43)),
        ),
        &device,
        &ArtPictures::new(),
        &mut items,
    );
    assert_eq!(missing, [(PieceStyle::DoubleWave, 8)]);
    assert_eq!(items, Vec::<Item>::new());
}

#[test]
fn draws_each_piece_as_a_picture_in_a_group_that_the_writer_places() {
    // Outer edges at the dots 0 and 258 leave runs of four whole tiles, all at the start 0
    // modulo the tile, so one mask across and one down draw every piece: 4 tiles across at the
    // top, the left and the right side with the top corner twice, and the bottom side with
    // both corners twice, 24 pictures.
    let device = base_device();
    let mut pictures = ArtPictures::new();
    pictures
        .add(b"f-office border pieces 1\nstyle doubleWave 43\nmask across 0 43 2 2 90\nmask down 0 43 2 2 60\n")
        .unwrap();
    let mut items = Vec::new();
    let missing = piece_items(
        &Edges::from([Some(side(PieceStyle::DoubleWave)); 4]),
        (
            dots(&device, (0, 0, 258, 258)),
            dots(&device, (43, 43, 43, 43)),
        ),
        &device,
        &pictures,
        &mut items,
    );
    assert_eq!(missing, Vec::<(PieceStyle, u32)>::new());
    let [Item::Group(group)] = items.as_slice() else {
        panic!("one group of pieces");
    };
    assert_eq!(group.places, GroupPlaces::Points);
    assert_eq!(group.items.len(), 24);
    let Some(Item::Image(first)) = group.items.first() else {
        panic!("a picture first");
    };
    assert_eq!(first.image.format, ImageFormat::EffectPicture);
    assert_eq!(
        (first.x, first.y, first.width, first.height),
        (
            device.dots(43),
            device.dots(0),
            device.dots(43),
            device.dots(43)
        )
    );
}

#[test]
fn piece_strip_tiles_across_and_down_and_returns_none_when_masks_missing() {
    let device = base_device();
    let mut pictures = ArtPictures::new();
    pictures
        .add(b"f-office border pieces 1\nstyle doubleWave 43\nmask across 0 43 2 2 90\nmask down 0 43 2 2 60\n")
        .unwrap();
    let ps = side(PieceStyle::DoubleWave);
    let h = super::piece_strip(ps, dots(&device, (0, 0, 86, 43)), true, &device, &pictures);
    let v = super::piece_strip(ps, dots(&device, (0, 0, 43, 86)), false, &device, &pictures);
    for item in [h, v] {
        let Some(Item::Group(group)) = item else {
            panic!("expected tiled piece group");
        };
        assert_eq!(group.places, GroupPlaces::Points);
        assert_eq!(group.items.len(), 2);
    }
    assert!(
        super::piece_strip(
            ps,
            dots(&device, (0, 0, 86, 43)),
            true,
            &device,
            &ArtPictures::new(),
        )
        .is_none()
    );
}
