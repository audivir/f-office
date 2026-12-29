//! Paragraphs laid out with the fake fonts of the layout test harness: kerning, lists, line
//! heights, positional tabs, frames, text boxes, hidden marks, page breaks and the bars of
//! fractions.

use f_office_paint::{DisplayList, Painted};
use f_office_units::Length;

use crate::body::{Body, Sections};
use crate::grid::DOT;
use crate::layout::testing::{
    self, AnchoredShape, DEEP, EAST_ASIAN_FAKE, Fake, FakeMath, LETTER, NORMAL, ShapeText, TALL,
    base, base_context, du, find, find_all, lay_out, p, parse, table,
};
use crate::layout::{Context, Layout, SectionLayout};
use crate::ns::W;
use crate::numbering::Numbering;
use crate::quirks::{BodyFieldResults, ListLevelReading};
use crate::reader::PartReader;
use crate::styles::{FontTable, Settings, SideMargins, Styles, Theme};
use crate::text::{Shaper, ShaperSettings};

#[test]
fn draws_a_text_box_that_fits_its_text_as_tall_as_the_text() {
    // A box that says it is 100 pt tall, with insets of 3.6 pt, holds one 10 pt line of the
    // fake font and 10 pt of space after it.
    let text_box = |fit: &str| {
        let body = format!(
            r#"<wps:bodyPr lIns="45720" tIns="45720" rIns="45720" bIns="45720">{fit}</wps:bodyPr>"#
        );
        let shape = AnchoredShape {
            across: ("margin", 0),
            down: ("margin", 0),
            size: (2_540_000, 1_270_000),
            wrap: "<wp:wrapNone/>",
            outline: Some(12_700),
            text: Some(ShapeText {
                blocks: r#"<w:p><w:pPr><w:spacing w:after="200"/></w:pPr><w:r><w:t>Box</w:t></w:r></w:p>"#,
                body: &body,
            }),
        };
        format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing())
    };
    let outline_height = |list: &DisplayList| {
        list.pages()[0]
            .items()
            .iter()
            .find_map(|item| match item {
                f_office_paint::Item::Path(path) => {
                    let ys: Vec<i64> = path
                        .commands
                        .iter()
                        .filter_map(|c| match c {
                            f_office_paint::PathCommand::MoveTo(p)
                            | f_office_paint::PathCommand::LineTo(p) => Some(p.y.units()),
                            _ => None,
                        })
                        .collect();
                    Some(ys.iter().max()? - ys.iter().min()?)
                }
                _ => None,
            })
            .unwrap()
    };
    let point = Length::from_points(1).unwrap().units();
    // The outline runs 0.5 pt outside the box on each side.
    let fixed = outline_height(&lay_out(&text_box(""), "", None));
    assert_eq!(fixed, 101 * point);
    // Fitting: 3.6 pt, the 12 pt line of the fake font at 10 pt, 10 pt of space after, 3.6 pt.
    let fitted = outline_height(&lay_out(&text_box("<a:spAutoFit/>"), "", None));
    assert!(fitted < 40 * point, "{fitted}");
    assert!(fitted > 25 * point, "{fitted}");
}

#[test]
fn an_inline_text_box_that_fits_its_text_takes_the_room_of_its_text() {
    // Where the letter below an inline box of one line lies, for a box `height` EMU tall in the
    // file.
    let below = |height: i64, fit: &str| {
        let inline = format!(
            r#"<w:p><w:r><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wp:inline><wp:extent cx="2540000" cy="{height}"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="{height}"/></a:xfrm><a:prstGeom prst="rect"/></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>B</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr lIns="0" tIns="45720" rIns="0" bIns="45720">{fit}</wps:bodyPr></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:p><w:r><w:t>L</w:t></w:r></w:p>"#
        );
        let list = lay_out(&(inline + LETTER), "", None);
        (find(&list, 'B').2, find(&list, 'L').2)
    };
    let (low, tall) = (127_000, 1_270_000);
    assert_eq!(below(low, "<a:spAutoFit/>"), below(tall, "<a:spAutoFit/>"));
    assert!(below(low, "").1 < below(low, "<a:spAutoFit/>").1);
    assert!(below(tall, "").1 > below(tall, "<a:spAutoFit/>").1);
}

#[test]
fn a_page_keeps_a_text_box_that_fits_its_text_by_its_fitted_height() {
    // A box with square wrap reaches past the foot of the page, which moves it up.
    let line = |height: i64, fit: &str| {
        let body = format!(r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0">{fit}</wps:bodyPr>"#);
        let boxed = AnchoredShape {
            across: ("margin", 0),
            down: ("paragraph", 8_890_000),
            size: (2_540_000, height),
            wrap: r#"<wp:wrapSquare wrapText="bothSides"/>"#,
            outline: None,
            text: Some(ShapeText {
                blocks: "<w:p><w:r><w:t>B</w:t></w:r></w:p>",
                body: &body,
            }),
        };
        let list = lay_out(
            &format!("<w:p><w:r>{}</w:r></w:p>{LETTER}", boxed.drawing()),
            "",
            None,
        );
        find(&list, 'B')
    };
    let (low, tall) = (635_000, 1_270_000);
    assert_eq!(line(low, "<a:spAutoFit/>"), line(tall, "<a:spAutoFit/>"));
    assert!(line(tall, "").2 < line(low, "").2);
    assert!(line(low, "").2 < line(low, "<a:spAutoFit/>").2);
}

#[test]
fn hangs_no_punctuation_in_a_text_box() {
    // Four cells of 5 pt fill a line of 20 pt, and the comma after them hangs past it in the
    // body. In a text box it takes the cell before it to the next line.
    let text = |right: u32| {
        format!(
            r#"<w:p><w:pPr><w:ind w:right="{right}"/><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:rFonts w:hint="eastAsia"/><w:lang w:eastAsia="ja-JP"/></w:rPr><w:t>永永永永、国国</w:t></w:r></w:p>"#
        )
    };
    let boxed = AnchoredShape {
        across: ("margin", 0),
        down: ("margin", 0),
        size: (254_000, 1_270_000),
        wrap: "<wp:wrapNone/>",
        outline: None,
        text: Some(ShapeText {
            blocks: &text(0),
            body: r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#,
        }),
    };
    let styles = format!(
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:eastAsia="{EAST_ASIAN_FAKE}"/><w:lang w:eastAsia="ja-JP"/></w:rPr></w:rPrDefault></w:docDefaults>"#
    );
    let comma_below = |body: &str| {
        let list = lay_out(&(body.to_owned() + LETTER), &styles, None);
        find(&list, '、').2 != find(&list, '永').2
    };
    assert!(!comma_below(&text(8_960)));
    assert!(comma_below(&format!(
        "<w:p><w:r>{}</w:r></w:p>",
        boxed.drawing()
    )));
}

#[test]
fn draws_a_text_box_whose_body_does_not_wrap_as_wide_as_its_widest_line() {
    // A box of 100 pt with insets of 7.2 pt and an outline of 1 pt holds a centered line of
    // `letters` letters of 5 pt and a centered "B".
    let text_box = |wrap: &str, letters: usize| {
        let body = format!(
            r#"<wps:bodyPr wrap="{wrap}" lIns="91440" tIns="45720" rIns="91440" bIns="45720"/>"#
        );
        let blocks = format!(
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>{}</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
            "A".repeat(letters)
        );
        let shape = AnchoredShape {
            across: ("margin", 0),
            down: ("margin", 0),
            size: (1_270_000, 1_270_000),
            wrap: "<wp:wrapNone/>",
            outline: Some(12_700),
            text: Some(ShapeText {
                blocks: &blocks,
                body: &body,
            }),
        };
        lay_out(
            &format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing()),
            "",
            None,
        )
    };
    let outline_width = |list: &DisplayList| {
        list.pages()[0]
            .items()
            .iter()
            .find_map(|item| match item {
                f_office_paint::Item::Path(path) => {
                    let xs: Vec<i64> = path
                        .commands
                        .iter()
                        .filter_map(|c| match c {
                            f_office_paint::PathCommand::MoveTo(p)
                            | f_office_paint::PathCommand::LineTo(p) => Some(p.x.units()),
                            _ => None,
                        })
                        .collect();
                    Some(xs.iter().max()? - xs.iter().min()?)
                }
                _ => None,
            })
            .unwrap()
    };
    let point = Length::UNITS_PER_POINT;
    let rows = |list: &DisplayList| {
        let mut ys: Vec<i64> = find_all(list, 'A').iter().map(|&(_, _, y)| y).collect();
        ys.dedup();
        ys.len()
    };
    // A box that wraps keeps its width and breaks its 200 pt of letters into lines.
    let square = text_box("square", 40);
    assert_eq!(outline_width(&square), 101 * point);
    assert!(rows(&square) > 1);
    // A box that does not wrap keeps them on one line and grows by their width: 20 more
    // letters make it 100 pt wider.
    let unbroken = text_box("none", 40);
    assert_eq!(rows(&unbroken), 1);
    assert_eq!(
        outline_width(&unbroken) - outline_width(&text_box("none", 20)),
        100 * point
    );
    // The "B" centers on the widest line, 97.5 pt after the line's start.
    let start = find(&unbroken, 'A').1;
    let shift = find(&unbroken, 'B').1 - start;
    assert!((shift - 195 * point / 2).abs() <= DOT, "{shift}");
}

/// The place and turn of the glyph "A" in a text box of the preset `preset`, 100 by 200 pt at
/// the margin's corner, without an outline, with the insets 3, 6, 12 and 24 pt on its left, top,
/// right and bottom sides, the attributes `xfrm` on its `a:xfrm` and the body's `vert`.
fn boxed_glyph(preset: &str, xfrm: &str, vert: &str) -> (i64, i64, Option<f_office_paint::Turn>) {
    boxed_glyphs((preset, xfrm, vert), "A")
        .into_iter()
        .find(|glyph| glyph.0 == 'A')
        .map(|(_, x, y, turn)| (x, y, turn))
        .unwrap()
}

/// The first character, origin and run turn of each glyph of `text`, in a text box of the
/// preset, transform and body `vert` of [`boxed_glyph`].
fn boxed_glyphs(
    (preset, xfrm, vert): (&str, &str, &str),
    text: &str,
) -> Vec<(char, i64, i64, Option<f_office_paint::Turn>)> {
    use crate::ns::{A, WP, WPS};
    let shape = format!(
        r#"<w:drawing><wp:anchor xmlns:wp="{WP}" behindDoc="0" distL="0" distR="0" distT="0" distB="0"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="1270000" cy="2540000"/><wp:wrapNone/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:xfrm {xfrm}/><a:prstGeom prst="{preset}"/></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr vert="{vert}" lIns="38100" tIns="76200" rIns="152400" bIns="304800"/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing>"#
    );
    let list = lay_out(&format!("<w:p><w:r>{shape}</w:r></w:p>"), "", None);
    list.pages()[0]
        .painted()
        .iter()
        .flat_map(|item| match item {
            Painted::Glyphs(run) => run
                .glyphs
                .iter()
                .filter_map(|glyph| {
                    let ch = run.glyph_text(glyph)?.chars().next()?;
                    Some((ch, glyph.x.units(), glyph.y.units(), run.turn))
                })
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn stands_the_east_asian_glyphs_of_an_east_asian_vertical_text_box_upright() {
    use crate::layout::table::DOWN;
    let upright = f_office_paint::Turn {
        xx: f_office_paint::Turn::SCALE,
        yx: 0,
        xy: 0,
        yy: f_office_paint::Turn::SCALE,
    };
    let glyphs = |vert: &str| boxed_glyphs(("rect", "", vert), "A\u{65E5}B");
    let turns = |vert: &str| glyphs(vert).iter().map(|g| (g.0, g.3)).collect::<Vec<_>>();
    // In `vert` every glyph turns with the line; in `eaVert` the ideograph stands upright.
    assert_eq!(
        turns("vert"),
        [
            ('A', Some(DOWN)),
            ('\u{65E5}', Some(DOWN)),
            ('B', Some(DOWN))
        ]
    );
    assert_eq!(
        turns("eaVert"),
        [
            ('A', Some(DOWN)),
            ('\u{65E5}', Some(upright)),
            ('B', Some(DOWN))
        ]
    );
    // The Latin glyphs lie where `vert` puts them; the ideograph's origin moves left of the
    // baseline, by half an em less the line's axis, and down from its pen by its face's top.
    let (turned, stood) = (glyphs("vert"), glyphs("eaVert"));
    assert_eq!((turned[0], turned[2]), (stood[0], stood[2]));
    let (pen, upright) = (turned[1], stood[1]);
    assert!(upright.1 < pen.1, "{pen:?} {upright:?}");
    assert!(upright.2 > pen.2, "{pen:?} {upright:?}");
}

#[test]
fn turns_the_text_of_a_text_box_whose_body_or_shape_turns_it() {
    use crate::layout::table::{DOWN, UP};
    let text_box = |xfrm: &str, vert: &str| boxed_glyph("rect", xfrm, vert);
    let point = Length::UNITS_PER_POINT;
    let near = |value: i64, want: i64| (value - want).abs() <= 2 * DOT;
    let (left, _, upright) = text_box("", "horz");
    let (down_x, down_y, down) = text_box("", "vert");
    let (up_x, up_y, up) = text_box("", "vert270");
    let (shape_x, shape_y, with_shape) = text_box(r#"rot="5400000""#, "horz");
    assert_eq!(
        (upright, down, up, with_shape),
        (None, Some(DOWN), Some(UP), Some(DOWN))
    );
    // Text that runs down starts below the top inset, and text that runs up above the bottom
    // inset, 200 - 6 - 24 pt further down.
    assert!(near(up_y - down_y, 170 * point), "{down_y} {up_y}");
    // The first line of text that runs down lies inside the right inset, and of text that
    // runs up inside the left inset, an ascent from each: their sum across is the box's left
    // side twice, its width, less the right inset and plus the left one.
    let side = left - 3 * point;
    assert!(
        near(down_x + up_x - 2 * side, 91 * point),
        "{down_x} {up_x} {side}"
    );
    // A shape turned a quarter turn about its centre shows its box 200 pt wide and 100 pt high,
    // from 50 pt left of its left side and 50 pt down. Its text turns with it: it starts 3 pt
    // below the box's top, the left inset turned, and its first line lies inside the top inset,
    // 6 pt from the box's right side, 150 pt right of the left side.
    assert!(near(shape_y - down_y, 47 * point), "{shape_y} {down_y}");
    assert!(near(shape_x - down_x, 56 * point), "{shape_x} {down_x}");
}

#[test]
fn lays_out_the_text_of_a_mirrored_shape_in_its_mirrored_text_rectangle_and_turns_it_down() {
    let text_box = |preset: &str, xfrm: &str| boxed_glyph(preset, xfrm, "horz");
    let point = Length::UNITS_PER_POINT;
    let near = |value: i64, want: i64| (value - want).abs() <= 2 * DOT;
    let (plain_x, plain_y, plain) = text_box("homePlate", "");
    let (across_x, across_y, across) = text_box("homePlate", r#"flipH="1""#);
    let (left, _, _) = text_box("rect", "");
    let (down_x, _, down) = text_box("rect", r#"flipV="1""#);
    assert_eq!(
        (plain, across, down),
        (None, None, crate::picture::turn(2, [false, false]))
    );
    // The text rectangle of a home plate 100 pt wide ends half its height's point short of
    // its right side, 25 pt; mirrored across, it starts 25 pt from the left side.
    assert!(near(across_x - plain_x, 25 * point), "{plain_x} {across_x}");
    assert_eq!(across_y, plain_y);
    // Turned by a half turn about the box's centre, the glyph starts 3 pt left of the box's
    // right side: its places across sum to the box's left side twice and its width.
    let side = left - 3 * point;
    assert!(
        near(down_x + left, 2 * side + 100 * point),
        "{left} {down_x} {side}"
    );
}

/// A text box at the margin's corner for the tests of its text anchor: `height` pt high, with
/// insets of `inset` EMU above and below and an outline of `outline` EMU, holding a line of
/// exactly 12 pt for each letter, the last with `after` twips after it.
#[derive(Clone, Copy)]
struct AnchoredBox<'a> {
    height: i64,
    inset: i64,
    outline: i64,
    after: i64,
    fit: &'a str,
    letters: &'a str,
    /// Blocks after the letters' paragraphs.
    after_letters: &'a str,
}

impl AnchoredBox<'_> {
    /// A box of 100 pt with insets of 3.6 pt, an outline of 1 pt and two lines.
    const PLAIN: Self = AnchoredBox {
        height: 100,
        inset: 45_720,
        outline: 12_700,
        after: 0,
        fit: "",
        letters: "AB",
        after_letters: "",
    };

    fn xml(self, anchor: &str) -> String {
        use std::fmt::Write as _;
        let last = self.letters.chars().count() - 1;
        let mut lines = String::new();
        for (i, c) in self.letters.chars().enumerate() {
            let after = if i == last { self.after } else { 0 };
            let _ = write!(
                lines,
                r#"<w:p><w:pPr><w:spacing w:after="{after}" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>{c}</w:t></w:r></w:p>"#
            );
        }
        lines.push_str(self.after_letters);
        let (inset, fit) = (self.inset, self.fit);
        let body = format!(
            r#"<wps:bodyPr lIns="91440" tIns="{inset}" rIns="91440" bIns="{inset}" anchor="{anchor}">{fit}</wps:bodyPr>"#
        );
        let shape = AnchoredShape {
            across: ("margin", 0),
            down: ("margin", 0),
            size: (2_540_000, self.height * 12_700),
            wrap: "<wp:wrapNone/>",
            outline: (self.outline != 0).then_some(self.outline),
            text: Some(ShapeText {
                blocks: &lines,
                body: &body,
            }),
        };
        format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing())
    }

    /// How far down the text lies with `anchor`, in device dots, from where the same box puts
    /// it at the top.
    fn shift(self, anchor: &str) -> i64 {
        let baseline = |anchor| find(&lay_out(&self.xml(anchor), "", None), 'A').2;
        baseline(anchor) - baseline("t")
    }
}

/// Whether a shift in device dots lies within a dot of a length in units.
fn near(shift: i64, units: i64) -> bool {
    (shift - f_office_units::div_round(units, DOT)).abs() <= 1
}

#[test]
fn moves_the_text_of_a_text_box_down_by_the_room_that_its_anchor_names() {
    let plain = AnchoredBox::PLAIN;
    let point = Length::UNITS_PER_POINT;
    let inset = plain.inset * Length::UNITS_PER_EMU;
    // The room lies inside the insets and half the outline's width at the top and at the
    // bottom: 100 − 7.2 − 1 pt, less two lines of 12 pt.
    let room = 100 * point - 2 * inset - point - 24 * point;
    assert!(near(plain.shift("b"), room));
    assert!(near(plain.shift("ctr"), room / 2));
    // Without insets the room grows by both insets, and without an outline by its width.
    assert!(near(
        AnchoredBox { inset: 0, ..plain }.shift("b"),
        room + 2 * inset
    ));
    assert!(near(
        AnchoredBox {
            outline: 0,
            ..plain
        }
        .shift("b"),
        room + point
    ));
    // The space after the last paragraph counts as text: 10 pt after leaves 10 pt less room.
    let after = AnchoredBox {
        after: 200,
        ..plain
    };
    assert!(near(after.shift("b"), room - 10 * point));
}

#[test]
fn keeps_the_text_of_a_text_box_at_the_top_when_the_box_has_no_room_below_it() {
    // Text taller than its box stays at the top, and a box that fits its text has no room.
    let tall = AnchoredBox {
        height: 60,
        letters: "ABCDEFGH",
        ..AnchoredBox::PLAIN
    };
    assert_eq!(tall.shift("b"), 0);
    assert_eq!(tall.shift("ctr"), 0);
    let fitted = AnchoredBox {
        fit: "<a:spAutoFit/>",
        ..AnchoredBox::PLAIN
    };
    assert_eq!(fitted.shift("b"), 0);
}

/// The layout, on a target with the text box clip `clip`, of a box 30 pt high with insets of
/// 3.6 pt and an outline of 1 pt: its text area is 21.8 pt high, so the first 12 pt line fits,
/// the second crosses the area's bottom and the third lies below it. A last paragraph holds an
/// inline shape with an outline.
/// A paragraph holding one inline ellipse drawing.
fn inline_ellipse() -> String {
    use crate::ns::{A, WP, WPS};
    format!(
        r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="127000" cy="127000"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="ellipse"/><a:ln w="12700"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

fn cut_box(clip: crate::quirks::TextBoxClip) -> DisplayList {
    let shape = inline_ellipse();
    let xml = AnchoredBox {
        height: 30,
        letters: "ABC",
        after_letters: &shape,
        ..AnchoredBox::PLAIN
    }
    .xml("t");
    let target = testing::on_base_with(|p| p.with_variant(clip));
    testing::pass_with(&xml, ("", None), None, Numbering::default(), target).list
}

/// The groups among the items of the first page of `list`.
fn page_groups(list: &DisplayList) -> Vec<f_office_paint::Group> {
    list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Group(group) => Some(group.clone()),
            _ => None,
        })
        .collect()
}

/// The text of the glyph runs among `items`.
fn letters_of(items: &[f_office_paint::Item]) -> String {
    items
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Glyphs(run) => Some(run.text.clone()),
            _ => None,
        })
        .collect()
}

/// The paths among `items`.
fn paths_of(items: &[f_office_paint::Item]) -> Vec<f_office_paint::Item> {
    items
        .iter()
        .filter(|item| matches!(item, f_office_paint::Item::Path(_)))
        .cloned()
        .collect()
}

/// The top left and the bottom right corner of the box around the points of `commands`.
fn corners_of(
    commands: &[f_office_paint::PathCommand],
) -> (f_office_paint::Point, f_office_paint::Point) {
    use f_office_paint::{PathCommand, Point};
    let points: Vec<Point> = commands.iter().flat_map(PathCommand::points).collect();
    let x = points.iter().map(|p| p.x);
    let y = points.iter().map(|p| p.y);
    let (left, right) = (x.clone().min().unwrap(), x.max().unwrap());
    let (top, bottom) = (y.clone().min().unwrap(), y.max().unwrap());
    (
        Point { x: left, y: top },
        Point {
            x: right,
            y: bottom,
        },
    )
}

#[test]
fn cuts_the_text_of_a_text_box_at_its_text_area_on_a_target_that_cuts_it() {
    use crate::quirks::TextBoxClip;
    use f_office_paint::GroupPlaces;
    let overflow = cut_box(TextBoxClip::Overflow);
    assert_eq!(page_groups(&overflow), []);
    let cut = cut_box(TextBoxClip::InsideOutline);
    let [group] = page_groups(&cut).try_into().unwrap();
    // The letters of every line lie in the group, which holds the page's items: the writer
    // places them as the page's.
    assert_eq!(letters_of(&group.items), "ABC");
    assert_eq!(letters_of(cut.pages()[0].items()), "");
    assert_eq!(group.places, GroupPlaces::Page);
    // The paths of the box and of the inline shape stay outside the group, uncut, as they are
    // on a target that does not cut the text.
    assert_eq!(paths_of(&group.items), []);
    let uncut = paths_of(overflow.pages()[0].items());
    assert_eq!(uncut.len(), 2);
    assert_eq!(paths_of(cut.pages()[0].items()), uncut);
}

#[test]
fn cuts_the_cells_of_a_table_in_a_text_box_also_at_the_text_box_s_clip() {
    use crate::quirks::{CellClip, TextBoxClip};
    use f_office_paint::Item;
    let table = testing::table("", &[1000], &[("", &[&p("D")])]);
    let xml = AnchoredBox {
        height: 30,
        letters: "A",
        after_letters: &table,
        ..AnchoredBox::PLAIN
    }
    .xml("t");
    let target = testing::on_base_with(|p| {
        p.with_variant(TextBoxClip::InsideOutline)
            .with_variant(CellClip::InsideLines)
    });
    let list = testing::pass_with(&xml, ("", None), None, Numbering::default(), target).list;
    // The cell's group lies in the text box's group, so that both clips cut the cell's text.
    let [group] = page_groups(&list).try_into().unwrap();
    assert_eq!(letters_of(&group.items), "A");
    let cells: Vec<_> = group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Group(cell) => Some(letters_of(&cell.items)),
            _ => None,
        })
        .collect();
    assert_eq!(cells, ["D"]);
}

#[test]
fn puts_the_clip_of_a_text_box_inside_its_outline_and_its_insets() {
    use crate::quirks::TextBoxClip;
    use f_office_paint::Item;
    // The clip lies half the outline inside the box across and the insets and half the
    // outline inside it down; the outline's path runs half its width outside the box.
    let cut = cut_box(TextBoxClip::InsideOutline);
    let [group] = page_groups(&cut).try_into().unwrap();
    let outline = cut.pages()[0]
        .items()
        .iter()
        .find_map(|item| match item {
            Item::Path(path) => Some(corners_of(&path.commands)),
            _ => None,
        })
        .unwrap();
    let twips = |twips: i64| Length::from_twips(twips).unwrap();
    let clip = corners_of(&group.clip.unwrap().commands);
    assert_eq!(clip.0.x - outline.0.x, twips(20));
    assert_eq!(clip.0.y - outline.0.y, twips(92));
    assert_eq!(outline.1.x - clip.1.x, twips(20));
    assert_eq!(outline.1.y - clip.1.y, twips(92));
}

#[test]
fn keeps_uncut_items_in_paint_order_inside_a_clipped_text_box() {
    use crate::quirks::TextBoxClip;
    use f_office_paint::Item;
    let middle = format!("{}<w:p><w:r><w:t>Z</w:t></w:r></w:p>", inline_ellipse());
    let xml = AnchoredBox {
        height: 60,
        letters: "A",
        after_letters: &middle,
        ..AnchoredBox::PLAIN
    }
    .xml("t");
    let target = testing::on_base_with(|p| p.with_variant(TextBoxClip::InsideOutline));
    let list = testing::pass_with(&xml, ("", None), None, Numbering::default(), target).list;
    let items = list.pages()[0].items();
    let a_at = items
        .iter()
        .position(|item| matches!(item, Item::Group(group) if letters_of(&group.items) == "A"))
        .expect("first clipped group");
    let z_at = items
        .iter()
        .position(|item| matches!(item, Item::Group(group) if letters_of(&group.items) == "Z"))
        .expect("second clipped group");
    let shape_at = items[a_at..z_at]
        .iter()
        .position(|item| matches!(item, Item::Path(_)));
    assert!(
        shape_at.is_some(),
        "uncut item between A and Z must stay between their clipped groups"
    );
}

#[test]
fn omits_clipped_text_when_text_box_clip_is_empty() {
    use crate::quirks::TextBoxClip;
    // Box height 6 pt with default 3.6 pt top and bottom insets + 1 pt outline has a negative
    // clip height (6 - 7.2 - 1 = -2.2 pt).
    let xml = AnchoredBox {
        height: 6,
        letters: "ABC",
        ..AnchoredBox::PLAIN
    }
    .xml("t");
    let cut_target = testing::on_base_with(|p| p.with_variant(TextBoxClip::InsideOutline));
    let cut_pass = testing::pass_with(&xml, ("", None), None, Numbering::default(), cut_target);
    assert_eq!(page_groups(&cut_pass.list), []);
    assert_eq!(letters_of(cut_pass.list.pages()[0].items()), "");
    assert_eq!(paths_of(cut_pass.list.pages()[0].items()).len(), 1);

    // TextBoxClip::Overflow still draws the text and records the text box line.
    let overflow_target = testing::on_base_with(|p| p.with_variant(TextBoxClip::Overflow));
    let overflow_pass = testing::pass_with(
        &xml,
        ("", None),
        None,
        Numbering::default(),
        overflow_target,
    );
    assert_eq!(letters_of(overflow_pass.list.pages()[0].items()), "ABC");
    assert_eq!(cut_pass.lines.len() + 3, overflow_pass.lines.len());
}

#[test]
fn leaves_out_the_lines_and_cells_outside_the_page_on_targets_that_leave_them_out() {
    // A text box at (x, y) pt from the page's corner, 72 pt wide and `height` pt high, with no
    // insets but `inset` pt at the bottom, with the blocks `lines`, or one paragraph for each
    // letter.
    let boxed = |(x, y): (i64, i64), (height, inset): (i64, i64), lines: &str| {
        let emu = |points: i64| points * 12_700;
        let (x, y, height, inset) = (emu(x), emu(y), emu(height), emu(inset));
        let body = format!(r#"<wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="{inset}"/>"#);
        let shape = AnchoredShape {
            across: ("page", x),
            down: ("page", y),
            size: (emu(72), height),
            wrap: "<wp:wrapNone/>",
            outline: None,
            text: Some(ShapeText {
                blocks: lines,
                body: &body,
            }),
        };
        format!("<w:p><w:r>{}</w:r></w:p>", shape.drawing())
    };
    let text_box = |(x, y): (i64, i64), (height, inset): (i64, i64), letters: &str| {
        let lines: String = letters.chars().map(|c| p(&c.to_string())).collect();
        boxed((x, y), (height, inset), &lines)
    };
    // Lines of 10 or 12 pt from 25 pt above the page: `A` and `B` lie wholly above it, `C`
    // crosses its top and `D` lies inside. `E` and `I` lie wholly above the page in boxes that
    // reach 6 pt into it; the text area of `E` ends 2 pt above the page, and that of `I` 6 pt
    // into it. From 775 pt, `F` lies inside, `G` crosses the bottom and `H` lies below it. `R`
    // lies wholly right of the page; `S` lies right of it in a box that reaches 6 pt into it;
    // `M` lies inside.
    let mut body = text_box((200, -25), (50, 0), "ABCD");
    body += &text_box((100, -30), (36, 8), "E");
    body += &text_box((400, -30), (36, 0), "I");
    body += &text_box((300, 775), (50, 0), "FGH");
    body += &text_box((620, 100), (36, 0), "R");
    body += &text_box((606, 160), (36, 0), "S");
    body += &text_box((250, 400), (36, 0), "M");
    // The same from 775 pt in the rows of a table, one letter in each, which a target that
    // cuts table cells puts into the groups of the cells' clips:
    // `J` lies inside, `K` crosses the bottom and
    // `L` lies below it.
    let (j, k, l) = (p("J"), p("K"), p("L"));
    let rows = [
        ("", &[j.as_str()][..]),
        ("", &[k.as_str()]),
        ("", &[l.as_str()]),
    ];
    body += &boxed((450, 775), (50, 0), &table("", &[1440], &rows));
    // A table indented 3 inches left of the margin of 1 inch: the cell of `X` lies wholly left
    // of the page, the cell of `Y` reaches into it, and the cell of `Z` lies inside.
    body += &table(
        r#"<w:tblInd w:w="-4320" w:type="dxa"/><w:tblLayout w:type="fixed"/>"#,
        &[2000, 2000, 2000],
        &[("", &[&p("X"), &p("Y"), &p("Z")])],
    );
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let mut seen = Vec::new();
    for target in crate::profile::testing::Machine::all() {
        let quirk = target.profile().unwrap().quirks().off_page_objects;
        let options = crate::Options {
            configuration: target.configuration(),
            overrides: target.overrides(),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        let drawn: String = "ABCDEFGHIRSMXYZJKL"
            .chars()
            .filter(|&c| !find_all(&list, c).is_empty())
            .collect();
        let expected = match quirk {
            crate::quirks::OffPageObjects::Drawn => "ABCDEFGHIRSMXYZJKL",
            crate::quirks::OffPageObjects::LeftOut => "ABCDFGISMYZJK",
        };
        assert_eq!(drawn, expected, "{target}");
        seen.push(quirk);
    }
    assert!(seen.contains(&crate::quirks::OffPageObjects::Drawn));
    assert!(seen.contains(&crate::quirks::OffPageObjects::LeftOut));
}

#[test]
fn keeps_the_records_of_a_text_box_in_a_row_whose_cells_get_fills() {
    // A text box anchored in the second cell of a row whose first cell is shaded. The row
    // inserts the fill of the first cell under its content after the cells' lines are placed,
    // and the text box's lines join the page as a whole, so no move of the page's items
    // applies to their records.
    let text_box = AnchoredBox::PLAIN.xml("t");
    let shaded = format!(
        r#"<w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/></w:tcPr>{}"#,
        p("Shaded")
    );
    let body = table(
        "",
        &[3000, 3000],
        &[("", &[shaded.as_str(), text_box.as_str()])],
    );
    let pass = testing::pass_with_header(&body, NORMAL, None, None);
    let boxed: Vec<_> = pass
        .lines
        .iter()
        .filter(|line| line.story == crate::layout::LineStory::TextBox)
        .collect();
    assert_eq!(boxed.len(), 2);
    assert!(
        boxed
            .iter()
            .all(|line| line.item == crate::layout::FirstItem::Carried)
    );
}

#[test]
fn records_the_lines_of_frames_as_lines_of_the_story_that_holds_them() {
    use crate::layout::LineStory;
    use crate::lines::Step;
    let framed = r#"<w:p><w:pPr><w:framePr w:w="2000" w:hAnchor="page" w:x="8000" w:yAlign="bottom"/></w:pPr><w:r><w:t>ab</w:t></w:r></w:p>"#;
    let pass = testing::pass_with_header(&format!("{framed}{}", p("c")), "", None, Some(framed));
    let steps = |story: LineStory| -> Vec<Vec<Step>> {
        pass.lines
            .iter()
            .filter(|line| line.story == story)
            .map(|line| line.steps.clone())
            .collect()
    };
    let frame = vec![Step::Start, Step::Glyph];
    assert_eq!(steps(LineStory::Header), vec![frame.clone()]);
    assert_eq!(steps(LineStory::Body), vec![frame, vec![Step::Start]]);
    assert!(
        pass.lines
            .iter()
            .filter(|line| line.steps.len() == 2)
            .all(|line| line.item == crate::layout::FirstItem::Carried)
    );
}

#[test]
fn records_what_lies_before_each_drawn_glyph() {
    use crate::lines::Step;
    let body = r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">ab c</w:t><w:tab/><w:t>d</w:t></w:r></w:p>"#;
    let pass = testing::pass_with_header(body, "", None, None);
    let line = &pass.lines[0];
    assert_eq!(line.alignment, crate::props::Alignment::Center);
    assert_eq!(
        line.steps,
        vec![Step::Start, Step::Glyph, Step::Space, Step::Tab]
    );
}

#[test]
fn names_aligned_tabs_and_a_tab_that_starts_the_line() {
    use crate::lines::Step;
    // A center stop at 1 inch and a right stop at 4 inches; the third tab goes to a default
    // stop past them. The second line starts with a tab to a default stop.
    let body = concat!(
        r#"<w:p><w:pPr><w:tabs><w:tab w:val="center" w:pos="1440"/><w:tab w:val="right" w:pos="5760"/></w:tabs></w:pPr>"#,
        r#"<w:r><w:tab/><w:t>a</w:t><w:tab/><w:t>b</w:t><w:tab/><w:t>c</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:tab/><w:t>d</w:t></w:r></w:p>"#,
    );
    let pass = testing::pass_with_header(body, "", None, None);
    assert_eq!(
        pass.lines[0].steps,
        vec![Step::AlignedTab, Step::AlignedTab, Step::Tab]
    );
    assert_eq!(pass.lines[1].steps, vec![Step::Tab]);
}

#[test]
fn lays_out_no_tab_in_hidden_text() {
    // A hidden tab and word before a left stop at 1,100 twips leave the visible word at the
    // paragraph's start, as the word alone stands.
    let x_of_y = |hidden: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="1100"/></w:tabs></w:pPr>{hidden}<w:r><w:t>Y</w:t></w:r></w:p>"#
        );
        find(&lay_out(&body, "", None), 'Y').1
    };
    assert_eq!(
        x_of_y(r"<w:r><w:rPr><w:vanish/></w:rPr><w:tab/><w:t>X</w:t></w:r>"),
        x_of_y("")
    );
    assert!(x_of_y("<w:r><w:tab/></w:r>") > x_of_y(""));
}

#[test]
fn kerns_a_pair_across_two_runs_of_the_same_font_and_size() {
    // A run of "V" and a run of "A". At 10 pt, -100 of 1000 units is -1 pt.
    let x_of_a = |second: &str| {
        let body = format!(
            r#"<w:p><w:r><w:rPr><w:kern w:val="2"/></w:rPr><w:t>V</w:t></w:r><w:r><w:rPr>{second}</w:rPr><w:t>A</w:t></w:r></w:p>"#
        );
        find(&lay_out(&body, "", None), 'A').1
    };
    let plain = x_of_a("");
    let kerned = x_of_a(r#"<w:kern w:val="2"/>"#);
    assert_eq!(plain - kerned, Length::from_points(1).unwrap().units());
    // Another size or a tab in between keeps the pair apart.
    assert_eq!(x_of_a(r#"<w:kern w:val="2"/><w:sz w:val="24"/>"#), plain);
    let body = r#"<w:p><w:r><w:rPr><w:kern w:val="2"/></w:rPr><w:t>V</w:t><w:tab/><w:t>A</w:t></w:r></w:p>"#;
    let with_tab = lay_out(body, "", None);
    let body = r"<w:p><w:r><w:t>V</w:t><w:tab/><w:t>A</w:t></w:r></w:p>";
    assert_eq!(find(&with_tab, 'A'), find(&lay_out(body, "", None), 'A'));
}

/// Lays out the paragraphs of `body` with a numbering whose list 2 has a decimal level with a
/// left indent of 720 and a hanging indent of 360 twips, and the run properties `label_run`.
fn lay_out_numbered(body: &str, label_run: &str, settings: &Settings) -> DisplayList {
    lay_out_numbered_with(body, "", label_run, settings)
}

/// Lays out paragraphs as `lay_out_numbered` does, with more elements `level` in the level.
fn lay_out_numbered_with(
    body: &str,
    level: &str,
    label_run: &str,
    settings: &Settings,
) -> DisplayList {
    lay_out_numbered_styled(
        body,
        level,
        label_run,
        settings,
        ("", ListLevelReading::AsWritten),
    )
}

/// Lays out paragraphs as `lay_out_numbered_with` does, with the styles `styles`, whose list
/// levels and those of the body read as `reading` says.
fn lay_out_numbered_styled(
    body: &str,
    level: &str,
    label_run: &str,
    settings: &Settings,
    styled: (&str, ListLevelReading),
) -> DisplayList {
    lay_out_labeled(body, ("%1.", level, label_run), settings, styled)
}

/// Lays out paragraphs as `lay_out_numbered_styled` does, with the level text `text` in place
/// of "%1.".
fn lay_out_labeled(
    body: &str,
    (text, level, label_run): (&str, &str, &str),
    settings: &Settings,
    styled: (&str, ListLevelReading),
) -> DisplayList {
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="{text}"/>{level}<w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:rPr>{label_run}</w:rPr></w:lvl></w:abstractNum><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    lay_out_with_numbering_settings(body, &numbering, settings, styled)
}

/// Lays out `body` with explicit `numbering` XML, `settings`, and `(styles, reading)`.
fn lay_out_with_numbering_settings(
    body: &str,
    numbering_xml: &str,
    settings: &Settings,
    (styles, reading): (&str, ListLevelReading),
) -> DisplayList {
    let numbering = parse(numbering_xml);
    let body_doc = parse(&format!(r#"<w:body xmlns:w="{W}">{body}</w:body>"#));
    let body = Body::read(
        &mut PartReader::new(&body_doc)
            .with_list_levels(crate::reader::settings::ListLevels::with_reading(reading)),
        body_doc.root().unwrap(),
        (
            crate::reader::settings::ReaderSettings::base()
                .with_body_results(BodyFieldResults::ComputesFields)
                .with_section_ends(crate::quirks::ContinuousSectionEnd::OnlyBlockKeepsLine),
            settings.mode_rules,
        ),
    );
    let styles_doc = parse(&format!(
        r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault/><w:pPrDefault/></w:docDefaults>{styles}</w:styles>"#
    ));
    let styles = Styles::read(
        &mut PartReader::new(&styles_doc)
            .with_list_levels(crate::reader::settings::ListLevels::with_reading(reading)),
        styles_doc.root().unwrap(),
    );
    let (theme, fonts) = (Theme::default(), FontTable::default());
    let context = Context {
        numbering: std::rc::Rc::new(Numbering::read(
            &mut PartReader::new(&numbering),
            numbering.root().unwrap(),
            crate::reader::settings::ReaderSettings::with_built_in_list(
                crate::quirks::BuiltInList::WithoutPart,
            ),
        )),
        ..base_context(&styles, settings)
    };
    let stories = context.for_stories();
    let section = &body.sections.last().section;
    let sections = Sections::one(SectionLayout::plain(section, body.blocks.len()));
    Layout::new(
        (&context, &stories),
        &sections,
        Shaper::new(&Fake, &theme, &fonts, &ShaperSettings::base()),
    )
    .run_with_wraps(&body)
    .list
}

/// A numbered paragraph of the text "X".
const NUMBERED_X: &str = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>X</w:t></w:r></w:p>"#;

#[test]
fn starts_page_numbers_with_the_number_of_the_last_chapter_heading() {
    // "heading 1" is numbered with list 2, so the second heading is chapter 2.
    let heading = r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr></w:style>"#;
    let titled = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let field = r#"<w:p><w:fldSimple w:instr="PAGE"><w:r><w:t>9</w:t></w:r></w:fldSimple></w:p>"#;
    // The text of the PAGE field, the last run of the page.
    let page = |numbers: &str, styles: &str| {
        let body = format!(
            "{}{}{field}<w:sectPr><w:pgNumType {numbers}/></w:sectPr>",
            titled("A"),
            titled("B")
        );
        let list = lay_out_numbered_styled(
            &body,
            "",
            "",
            &Settings::default(),
            (styles, ListLevelReading::AsWritten),
        );
        list.pages()[0]
            .items()
            .iter()
            .rev()
            .find_map(|item| match item {
                f_office_paint::Item::Glyphs(run) => Some(run.text.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    assert_eq!(page(r#"w:chapStyle="1" w:chapSep="colon""#, heading), "2:1");
    assert_eq!(page(r#"w:chapStyle="1""#, heading), "2-1");
    // Without a numbered heading of that style, and without w:chapStyle, the page number
    // stands alone.
    assert_eq!(page(r#"w:chapStyle="1""#, ""), "1");
    assert_eq!(page(r#"w:start="1""#, heading), "1");
}

#[test]
fn numbers_body_lines_in_the_left_margin() {
    let p = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let suppressed = r"<w:p><w:pPr><w:suppressLineNumbers/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>";
    let cell = format!(
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"2000\"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>",
        p("C")
    );
    // Lines 1 to 4 are "A", the empty paragraph, "D" and "E", and every second one shows.
    let body = format!(
        "{}<w:p/>{suppressed}{cell}{}{}<w:sectPr><w:lnNumType w:countBy=\"2\" w:distance=\"200\"/></w:sectPr>",
        p("A"),
        p("D"),
        p("E")
    );
    let list = lay_out(&body, NORMAL, None);
    let twips = |n: i64| n * Length::UNITS_PER_TWIP;
    // A digit is 100 twips wide, so it starts 300 twips left of the 1440 twip margin.
    let two = find_all(&list, '2');
    assert_eq!(two.len(), 1);
    assert_eq!(two[0].1, twips(1140));
    let four = find(&list, '4');
    assert_eq!((four.1, four.2), (twips(1140), find(&list, 'E').2));
    assert!(find_all(&list, '1').is_empty() && find_all(&list, '3').is_empty());
    // By default the count starts again on each page.
    let body = format!(
        "{}<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>B</w:t></w:r></w:p><w:sectPr><w:lnNumType w:countBy=\"1\"/></w:sectPr>",
        p("A")
    );
    let pages: Vec<usize> = find_all(&lay_out(&body, NORMAL, None), '1')
        .iter()
        .map(|found| found.0)
        .collect();
    assert_eq!(pages, [0, 1]);
}

#[test]
fn numbers_a_line_after_the_largest_start_with_the_largest_number() {
    let body = r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:sectPr><w:lnNumType w:countBy="1" w:start="9223372036854775807"/></w:sectPr>"#;
    let list = lay_out(body, NORMAL, None);
    let texts: Vec<String> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Glyphs(run) => Some(run.text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.contains(&i64::MAX.to_string()), "{texts:?}");
}

#[test]
fn the_empty_paragraph_that_ends_a_section_has_no_line_number_and_no_count() {
    let p = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let end = |runs: &str| {
        format!(
            r#"<w:p><w:pPr><w:sectPr><w:lnNumType w:countBy="1" w:restart="continuous"/></w:sectPr></w:pPr>{runs}</w:p>"#
        )
    };
    let last = r#"<w:sectPr><w:lnNumType w:countBy="1" w:restart="continuous"/></w:sectPr>"#;
    let count = |body: &str, digit: char| find_all(&lay_out(body, NORMAL, None), digit).len();
    // "A" is line 1, the empty paragraph at the section's end is no line, and "B" in the
    // next section is line 2.
    let body = format!("{}{}{}{last}", p("A"), end(""), p("B"));
    assert_eq!((count(&body, '2'), count(&body, '3')), (1, 0));
    // With text, the paragraph that ends the section is line 2, and "B" is line 3.
    let body = format!(
        "{}{}{}{last}",
        p("A"),
        end("<w:r><w:t>C</w:t></w:r>"),
        p("B")
    );
    assert_eq!((count(&body, '2'), count(&body, '3')), (1, 1));
    // So it is with one space.
    let space = r#"<w:r><w:t xml:space="preserve"> </w:t></w:r>"#;
    let body = format!("{}{}{}{last}", p("A"), end(space), p("B"));
    assert_eq!((count(&body, '2'), count(&body, '3')), (1, 1));
}

#[test]
fn empty_section_end_numbers_when_alone() {
    let p = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let end = |attrs: &str| {
        format!(
            r#"<w:p><w:pPr><w:sectPr>{attrs}<w:lnNumType w:countBy="1" w:restart="continuous"/></w:sectPr></w:pPr></w:p>"#
        )
    };
    let last = r#"<w:sectPr><w:lnNumType w:countBy="1" w:restart="continuous"/></w:sectPr>"#;
    let count = |body: &str, mode: Option<u32>, digit: char| {
        find_all(&lay_out(body, NORMAL, mode), digit).len()
    };

    // Sole empty paragraph of a section counts and draws line 1 in every compatibility mode.
    let alone_body = format!("{}{}{last}", end(""), p("B"));
    let cont_alone = format!(
        "{}<w:p><w:pPr><w:sectPr/></w:pPr></w:p>{}{}{last}",
        p("A"),
        end(r#"<w:type w:val="continuous"/>"#),
        p("B")
    );
    for mode in [Some(12), Some(14), Some(15)] {
        assert_eq!(
            (count(&alone_body, mode, '1'), count(&alone_body, mode, '2')),
            (1, 1)
        );
        assert_eq!(
            (count(&cont_alone, mode, '1'), count(&cont_alone, mode, '2')),
            (1, 1)
        );
    }
}

#[test]
fn empty_section_end_numbers_after_table_only_in_mode_15() {
    let p = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let tbl = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
    let end = r#"<w:p><w:pPr><w:sectPr><w:lnNumType w:countBy="1" w:restart="continuous"/></w:sectPr></w:pPr></w:p>"#;
    let last = r#"<w:sectPr><w:lnNumType w:countBy="1" w:restart="continuous"/></w:sectPr>"#;
    let count = |body: &str, mode: Option<u32>, digit: char| {
        find_all(&lay_out(body, NORMAL, mode), digit).len()
    };

    // After a table, mode 15 numbers the empty section end while modes 12 and 14 do not.
    let after_tbl = format!("{tbl}{end}{}{last}", p("B"));
    assert_eq!(
        (
            count(&after_tbl, Some(15), '1'),
            count(&after_tbl, Some(15), '2')
        ),
        (1, 1)
    );
    for mode in [Some(12), Some(14)] {
        assert_eq!(
            (count(&after_tbl, mode, '1'), count(&after_tbl, mode, '2')),
            (1, 0)
        );
    }

    // Preceded by a paragraph then a table: mode 15 draws 1, 2 (section end), 3 (B).
    let p_then_tbl = format!("{}{tbl}{end}{}{last}", p("A"), p("B"));
    assert_eq!(
        (
            count(&p_then_tbl, Some(15), '2'),
            count(&p_then_tbl, Some(15), '3')
        ),
        (1, 1)
    );
}

/// The step from "L" to "N", in dots, on the base with the variant `ends` of the quirk
/// `ContinuousSectionEnd`, with `before` and the paragraph "L" before the empty paragraph that
/// ends a section of one column before a continuous section, or with no paragraph between "L"
/// and "N" when `end` is none. `end` gives the empty paragraph's space after, its properties
/// and its content, and `numbering` the lists of a numbering part.
fn section_end_step(
    (ends, mode): (crate::quirks::ContinuousSectionEnd, Option<u32>),
    (before, line_after): (&str, u32),
    end: Option<(u32, &str, &str)>,
    (next_before, numbering): (u32, &str),
) -> i64 {
    let spaced = |before: u32, after: u32, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="{before}" w:after="{after}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let end = end.map_or(String::new(), |(after, props, content)| {
        format!(
            r#"<w:p><w:pPr>{props}<w:spacing w:before="360" w:after="{after}"/><w:sectPr/></w:pPr>{content}</w:p>"#
        )
    });
    let body = format!(
        r#"{}{before}{end}{}<w:sectPr><w:type w:val="continuous"/></w:sectPr>"#,
        spaced(0, line_after, "L"),
        spaced(next_before, 0, "N")
    );
    let numbering = read_test_numbering(numbering);
    let target = testing::on_base_with(|p| p.with_variant(ends));
    let list = testing::pass_with(&body, (NORMAL, mode), None, numbering, target).list;
    find(&list, 'N').2 - find(&list, 'L').2
}

/// Lays out a section of two columns that ends at a continuous section break, on a page
/// 20,000 pt high: "A", "B" and "C", each one exact line of `points` points, then "D", one exact
/// line of 1 pt, so that the limit of balanced columns grows by 1 pt. Gives whether each
/// paragraph is in the first column, and the counts of the warnings of the trial limit.
fn balanced_columns(points: i64) -> ([bool; 4], u32) {
    let line = |text: char, twips: i64, section: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{twips}" w:lineRule="exact"/>{section}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let page = r#"<w:pgSz w:w="12240" w:h="400000"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let columns = format!(r#"<w:sectPr>{page}<w:cols w:num="2" w:space="720"/></w:sectPr>"#);
    let body = format!(
        r#"{}{}{}{}<w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr>"#,
        line('A', points * 20, ""),
        line('B', points * 20, ""),
        line('C', points * 20, ""),
        line('D', 20, &columns),
    );
    let pass = testing::pass_with(
        &body,
        (NORMAL, None),
        None,
        Numbering::default(),
        testing::on_base(),
    );
    let first = find(&pass.list, 'A').1;
    let in_first = ['A', 'B', 'C', 'D'].map(|ch| find(&pass.list, ch).1 == first);
    let trials = pass
        .warnings
        .iter()
        .filter(|(warning, _)| {
            matches!(
                warning,
                crate::Warning::LimitReached {
                    limit: crate::warnings::Limit::BalanceTrials,
                    ..
                }
            )
        })
        .map(|(_, count)| count)
        .sum();
    (in_first, trials)
}

#[test]
fn balances_columns_within_the_trial_limit_and_keeps_them_as_they_fill_past_it() {
    // Lines of 2,000 pt fit when the limit has grown from the mean of 3,000 pt to 4,000 pt,
    // after about 1,000 trials: "A" and "B" in the first column, "C" and "D" in the second.
    assert_eq!(balanced_columns(2_000), ([true, true, false, false], 0));
    // Lines of 5,000 pt would need about 2,500 trials, more than the limit: the columns stay
    // as they fill, all four paragraphs in the first column, with the warning.
    let (in_first, trials) = balanced_columns(5_000);
    assert_eq!(in_first, [true; 4]);
    assert!(trials > 0);
}

#[test]
fn balances_the_last_page_of_columns_that_start_on_an_earlier_page_where_the_target_does() {
    use crate::quirks::LastPageBalance::{LastPage, OnePage};
    // Columns of three exact lines of 100 pt on each page: "A" to "F" fill the first page,
    // "G" and "H" go on to the second, and a continuous section with "N" follows. Gives the
    // page and the x of "G" and "H" and the baseline of "N".
    let layout = |balance| {
        let line = |text: char, section: &str| {
            format!(
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="2000" w:lineRule="exact"/>{section}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
            )
        };
        let page = r#"<w:pgSz w:w="12240" w:h="8880"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
        let columns = format!(r#"<w:sectPr>{page}<w:cols w:num="2" w:space="720"/></w:sectPr>"#);
        let lines: String = "ABCDEFG".chars().map(|ch| line(ch, "")).collect();
        let body = format!(
            r#"{lines}{}{}<w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr>"#,
            line('H', &columns),
            line('N', ""),
        );
        let target = testing::on_base_with(|p| p.with_variant(balance));
        let list =
            testing::pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
        let (g, h, n) = (find(&list, 'G'), find(&list, 'H'), find(&list, 'N'));
        ((g.0, g.1), (h.0, h.1), n.2)
    };
    let (g, h, n) = layout(LastPage);
    let (plain_g, plain_h, plain_n) = layout(OnePage);
    // Both stay on the second page; balanced, "H" goes to the second column, and "N" starts
    // one line higher, below "G".
    assert_eq!((g.0, h.0, plain_g.0, plain_h.0), (1, 1, 1, 1));
    assert_eq!(plain_g.1, plain_h.1);
    assert!(h.1 > g.1);
    assert_eq!(g, plain_g);
    assert!(n < plain_n);
}

#[test]
fn balances_a_paragraph_that_moves_whole_onto_the_last_page_and_respects_keep_lines() {
    use crate::quirks::LastPageBalance::LastPage;
    let page = r#"<w:pgSz w:w="12240" w:h="8880"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let columns = format!(r#"<w:sectPr>{page}<w:cols w:num="2" w:space="720"/></w:sectPr>"#);
    let fill = |ch: char| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="2000" w:lineRule="exact"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
        )
    };
    let end_p = format!("<w:p><w:pPr>{columns}</w:pPr></w:p>");
    let after = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>N</w:t></w:r></w:p><w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr>"#
    );
    let run = |extra_ppr: &str| {
        // 5 lines of 100 pt fill col 1 (3) and 2/3 of col 2, leaving 100 pt (room for 1 line).
        // A 4-line paragraph (60 pt each) moves whole to page 2 via orphan control.
        let five: String = "ABCDE".chars().map(fill).collect();
        let para = format!(
            r#"<w:p><w:pPr>{extra_ppr}<w:spacing w:before="0" w:after="0" w:line="1200" w:lineRule="exact"/></w:pPr><w:r><w:t>P</w:t><w:br/><w:t>Q</w:t><w:br/><w:t>R</w:t><w:br/><w:t>S</w:t></w:r></w:p>"#
        );
        let body = format!("{five}{para}{end_p}{after}");
        let target = testing::on_base_with(|p| p.with_variant(LastPage));
        testing::pass_with(
            &body,
            (NORMAL, Some(14)),
            None,
            Numbering::default(),
            target,
        )
        .list
    };
    // Without keepLines: P and Q stand in page 2 col 1, R and S balance into page 2 col 2.
    let balanced = run("");
    assert_eq!(
        ['P', 'Q', 'R', 'S'].map(|c| find(&balanced, c).0),
        [1, 1, 1, 1]
    );
    assert!(find(&balanced, 'R').1 > find(&balanced, 'P').1);
    assert_eq!(find(&balanced, 'R').2, find(&balanced, 'P').2);
    // With keepLines: all four lines stay together in page 2 col 1.
    let kept = run("<w:keepLines/>");
    assert_eq!(['P', 'Q', 'R', 'S'].map(|c| find(&kept, c).0), [1, 1, 1, 1]);
    assert_eq!(find(&kept, 'R').1, find(&kept, 'P').1);
}

/// Columns that fill the page, of exact lines of 100 pt: three fill the first column, or two
/// below "T" of a section of one column when `title` holds, and "D", with 20 pt before, starts
/// the second. Gives the page, x and baseline of "A" and "D".
fn column_top(
    space: crate::quirks::ColumnTopSpace,
    title: bool,
) -> ((usize, i64, i64), (usize, i64, i64)) {
    let line = |text: char, before: u32, section: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="{before}" w:after="0" w:line="2000" w:lineRule="exact"/>{section}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let page = r#"<w:pgSz w:w="12240" w:h="8880"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let (start, lines) = if title {
        (line('T', 0, &format!("<w:sectPr>{page}</w:sectPr>")), "AB")
    } else {
        (String::new(), "ABC")
    };
    let lines: String = lines.chars().map(|ch| line(ch, 0, "")).collect();
    let body = format!(
        r#"{start}{lines}{}<w:sectPr><w:type w:val="continuous"/>{page}<w:cols w:num="2" w:space="720"/></w:sectPr>"#,
        line('D', 400, ""),
    );
    let target = testing::on_base_with(|p| p.with_variant(space));
    let list = testing::pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    (find(&list, 'A'), find(&list, 'D'))
}

#[test]
fn leaves_out_the_space_before_at_the_top_of_a_column_at_the_page_top_where_the_target_does() {
    use crate::quirks::ColumnTopSpace::{GoesAtPageTop, Stays};
    let (a, d) = column_top(GoesAtPageTop, false);
    let (kept_a, kept_d) = column_top(Stays, false);
    let (below_a, below_d) = column_top(GoesAtPageTop, true);
    // At the page top, "D" starts the second column level with "A" where the space goes, and
    // below it where it stays.
    assert_eq!((a.0, d.0, d.2, kept_a), (0, 0, a.2, a));
    assert!(d.1 > a.1 && kept_d.2 > a.2);
    // Below "T", the second column's top is not the page's, and "D" keeps the space.
    assert!(below_d.1 > below_a.1 && below_d.2 > below_a.2);
    assert_eq!(column_top(Stays, true), (below_a, below_d));
}

#[test]
fn leaves_out_column_break_space_before_at_page_top_in_mode_15() {
    use crate::quirks::ColumnTopSpace::{GoesAtPageTop, Stays};
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let run = |mode: u32, space: crate::quirks::ColumnTopSpace, mid_page: bool| {
        let lead = if mid_page {
            format!("<w:p><w:pPr><w:sectPr>{page}</w:sectPr></w:pPr><w:r><w:t>T</w:t></w:r></w:p>")
        } else {
            String::new()
        };
        let body = format!(
            r#"{lead}<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="400"/></w:pPr><w:r><w:br w:type="column"/></w:r><w:r><w:t>D</w:t></w:r></w:p><w:p><w:pPr><w:sectPr><w:type w:val="continuous"/>{page}<w:cols w:num="2" w:space="720"/></w:sectPr></w:pPr></w:p><w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr>"#
        );
        let target = testing::on_base_with(|p| p.with_variant(space));
        let list = testing::pass_with(
            &body,
            (NORMAL, Some(mode)),
            None,
            Numbering::default(),
            target,
        )
        .list;
        (find(&list, 'A').2, find(&list, 'D').2)
    };
    // Mode 15 with GoesAtPageTop drops the carried space before at a page-top column,
    // while keeping it in mode 14, in mid-page columns, and under Stays.
    let (a15, d15) = run(15, GoesAtPageTop, false);
    assert_eq!(d15, a15);
    let (a14, d14) = run(14, GoesAtPageTop, false);
    assert!(d14 > a14);
    let (am, dm) = run(15, GoesAtPageTop, true);
    assert!(dm > am);
    let (as_, ds) = run(15, Stays, false);
    assert!(ds > as_);
}

#[test]
fn empty_column_break_at_page_or_column_bottom_breaks_once_without_blank_overflow() {
    let sect_one = r#"<w:sectPr><w:pgSz w:w="12240" w:h="5000"/><w:pgMar w:top="1000" w:right="1440" w:bottom="1000" w:left="1440"/></w:sectPr>"#;
    let sect_two = r#"<w:sectPr><w:pgSz w:w="12240" w:h="5000"/><w:pgMar w:top="1000" w:right="1440" w:bottom="1000" w:left="1440"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#;
    let line = r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>L</w:t></w:r></w:p>"#;
    // 12 exact 240-twip lines = 2880 twips out of 3000 twips body height, leaving 6 pt (< 1 line).
    let filler = line.repeat(12);
    let leading = r#"<w:p><w:r><w:br w:type="column"/></w:r><w:r><w:t>Z</w:t></w:r></w:p>"#;
    let standalone =
        r#"<w:p><w:r><w:br w:type="column"/></w:r></w:p><w:p><w:r><w:t>Z</w:t></w:r></w:p>"#;
    let layout = |body: &str, mode: Option<u32>| {
        testing::pass_with(
            body,
            (NORMAL, mode),
            None,
            Numbering::default(),
            testing::on_base_with(Clone::clone),
        )
        .list
    };
    for (mode, tail) in [
        (None, leading),
        (None, standalone),
        (Some(15), leading),
        (Some(15), standalone),
    ] {
        let list = layout(&format!("{filler}{tail}{sect_one}"), mode);
        assert_eq!((list.pages().len(), find(&list, 'Z').0), (2, 1));
    }
    for mode in [None, Some(15)] {
        let list = layout(&format!("{filler}{leading}{sect_two}"), mode);
        let (page, x, _) = find(&list, 'Z');
        assert_eq!((list.pages().len(), page), (1, 0));
        assert!(x > 250 * Length::UNITS_PER_POINT);
    }
    let kept = format!(
        "{}{}",
        line.repeat(11),
        r#"<w:p><w:pPr><w:keepNext/><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>K</w:t></w:r></w:p>"#,
    );
    let list = layout(&format!("{kept}{leading}{sect_one}"), None);
    assert_eq!(
        (list.pages().len(), find(&list, 'K').0, find(&list, 'Z').0),
        (2, 0, 1)
    );
}

#[test]
fn starts_unbalanced_continuous_columns_level_below_preceding_space_after() {
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let s1 = format!(
        r#"<w:p><w:pPr><w:spacing w:after="240"/><w:sectPr>{page}</w:sectPr></w:pPr><w:r><w:t>T</w:t></w:r></w:p>"#
    );
    let col2 = r#"<w:p><w:r><w:br w:type="column"/><w:t>D</w:t></w:r></w:p>"#;
    let s2 = format!(
        r#"<w:sectPr><w:type w:val="continuous"/>{page}<w:cols w:num="2" w:space="720"/></w:sectPr>"#
    );

    // First block is a table: column 2 starts level with the table below S1's space_after.
    let tbl = testing::table("", &[4000], &[("", &[&p("A")])]);
    let list_tbl = lay_out(&(s1.clone() + &tbl + col2 + &s2), NORMAL, None);
    let (a, d) = (find(&list_tbl, 'A'), find(&list_tbl, 'D'));
    assert!(d.1 > a.1 && d.2 == a.2, "table: a={a:?} d={d:?}");

    // First block is a paragraph with before > after: column 2 starts below S1's after, while
    // column 1 also takes the excess before - after.
    let p_a = r#"<w:p><w:pPr><w:spacing w:before="360"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#;
    let list_p = lay_out(&(s1 + p_a + col2 + &s2), NORMAL, None);
    let (pa, pd) = (find(&list_p, 'A'), find(&list_p, 'D'));
    assert!(pd.1 > pa.1 && pa.2 > pd.2, "para: pa={pa:?} pd={pd:?}");
    assert_eq!(pd.2, a.2, "col 2 top matches after-only baseline");
}

/// The page and the baseline in dots of "A", which has 12 pt before it, after a table whose
/// rows all went, in a document of the mode `mode` on a target with the variant `top`. The
/// table stands at a section's top after "T" (`start` "section"), after a page break ("break"),
/// at the document's top ("body") or below the line "T" ("middle").
fn deleted_table_top(top: crate::quirks::DeletedTableTop, mode: u32, start: &str) -> (usize, i64) {
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let first = match start {
        "section" => {
            format!("<w:p><w:pPr><w:sectPr>{page}</w:sectPr></w:pPr><w:r><w:t>T</w:t></w:r></w:p>")
        }
        "break" => r#"<w:p><w:r><w:t>T</w:t><w:br w:type="page"/></w:r></w:p>"#.to_owned(),
        "middle" => "<w:p><w:r><w:t>T</w:t></w:r></w:p>".to_owned(),
        _ => String::new(),
    };
    let body = format!(
        r#"{first}<w:tbl><w:tblPr/><w:tblGrid/></w:tbl><w:p><w:pPr><w:spacing w:before="240" w:after="0"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:sectPr>{page}</w:sectPr>"#
    );
    let target = testing::on_base_with(|p| p.with_variant(top));
    let list = testing::pass_with(
        &body,
        (NORMAL, Some(mode)),
        None,
        Numbering::default(),
        target,
    )
    .list;
    let (page, _, y) = find(&list, 'A');
    (page, y)
}

#[test]
fn a_table_whose_rows_all_went_at_the_page_top_leaves_the_space_before_by_the_mode() {
    use crate::quirks::DeletedTableTop::{AsTable, ByMode};
    let kept = deleted_table_top(AsTable, 15, "section");
    let gone = deleted_table_top(ByMode, 14, "section");
    // Before mode 15, "A" has no space before at a section's top; from mode 15 it keeps it.
    assert_eq!((gone.0, kept.0), (1, 1));
    assert!(gone.1 < kept.1);
    assert_eq!(deleted_table_top(ByMode, 15, "section"), kept);
    // At the document's top likewise, and after a page break the space goes in both modes.
    let body = (
        deleted_table_top(ByMode, 14, "body").1,
        deleted_table_top(ByMode, 15, "body").1,
    );
    assert_eq!(body, (gone.1, kept.1));
    assert_eq!(deleted_table_top(ByMode, 15, "break"), gone);
    assert_eq!(deleted_table_top(AsTable, 15, "break"), kept);
    // Below a line, the table keeps its place in every mode.
    assert_eq!(
        deleted_table_top(ByMode, 14, "middle"),
        deleted_table_top(AsTable, 14, "middle")
    );
}

/// The bottom border of 5 pt of space and 1.5 pt of width, the spacing of exactly 15 pt and no
/// widow control of the bordered paragraphs of [`foot_border_page`].
const FOOT_BORDERED: &str = r#"<w:pPr><w:widowControl w:val="0"/><w:pBdr><w:bottom w:val="single" w:sz="12" w:space="5" w:color="000000"/></w:pBdr><w:spacing w:before="0" w:after="0" w:line="300" w:lineRule="exact"/></w:pPr>"#;

/// The forms of the bordered line "B" in [`foot_border_page`].
#[derive(Clone, Copy)]
enum FootForm {
    /// "B" is a paragraph of one line.
    OneLine,
    /// "B" is the first line of a paragraph of two lines, a line break and "C" after it.
    TwoLines,
    /// "B" is a paragraph of one line, and a paragraph "C" with the same border follows it in
    /// one group.
    Group,
}

/// The page of the line "B" of exactly 15 pt with a bottom border of 5 pt of space and 1.5 pt of
/// width, of the form `form`, below a line "S" of exactly `spacer` twips at the top of a page
/// 648 pt high, in the compatibility mode `mode`, on a target with the variant `room`.
fn foot_border_page(
    room: crate::quirks::FootBorderRoom,
    (mode, spacer): (Option<u32>, u32),
    form: FootForm,
) -> usize {
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let bordered = match form {
        FootForm::OneLine => format!("<w:p>{FOOT_BORDERED}<w:r><w:t>B</w:t></w:r></w:p>"),
        FootForm::TwoLines => {
            format!("<w:p>{FOOT_BORDERED}<w:r><w:t>B</w:t><w:br/><w:t>C</w:t></w:r></w:p>")
        }
        FootForm::Group => format!(
            "<w:p>{FOOT_BORDERED}<w:r><w:t>B</w:t></w:r></w:p><w:p>{FOOT_BORDERED}<w:r><w:t>C</w:t></w:r></w:p>"
        ),
    };
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{spacer}" w:lineRule="exact"/></w:pPr><w:r><w:t>S</w:t></w:r></w:p>{bordered}<w:sectPr>{page}</w:sectPr>"#
    );
    let target = testing::on_base_with(|p| p.with_variant(room));
    let list = testing::pass_with(&body, (NORMAL, mode), None, Numbering::default(), target).list;
    find(&list, 'B').0
}

#[test]
fn a_last_line_at_the_foot_needs_room_for_its_bottom_border_where_the_target_does() {
    use crate::quirks::FootBorderRoom::{Fits, Hangs};
    let page = |room, spacer| foot_border_page(room, (Some(15), spacer), FootForm::OneLine);
    // 632 pt above "B" leave 1 pt below its box: the border's 6.5 pt do not fit.
    assert_eq!(page(Hangs, 12_640), 0);
    assert_eq!(page(Fits, 12_640), 1);
    // 626 pt leave 7 pt, and the border fits on the page in both.
    assert_eq!(page(Fits, 12_520), 0);
    assert_eq!(page(Hangs, 12_520), 0);
}

#[test]
fn each_line_at_the_foot_needs_room_for_the_bottom_border_below_mode_15() {
    use crate::quirks::FootBorderRoom::{Fits, Hangs};
    // 632 pt above "B" leave 1 pt below its box, and "C" goes to the next page.
    let page = |room, mode, form| foot_border_page(room, (mode, 12_640), form);
    let two = FootForm::TwoLines;
    let pages = [None, Some(11), Some(12), Some(14), Some(15)].map(|mode| page(Fits, mode, two));
    assert_eq!(pages, [1, 1, 1, 1, 0]);
    assert_eq!(page(Hangs, Some(12), two), 0);
    // A paragraph of a group draws no bottom line, and needs no room for it.
    assert_eq!(page(Fits, Some(12), FootForm::Group), 0);
    // 626 pt leave 7 pt, and the border's 6.5 pt fit below "B".
    assert_eq!(foot_border_page(Fits, (Some(12), 12_520), two), 0);
}

/// The page of the line "L" of automatic spacing of 0.8 lines, without widow control, below a
/// line "S" of exactly `spacer` twips at the top of a page 648 pt high, on a target with the
/// variant `foot`.
fn low_multiple_foot_page(foot: crate::quirks::LowMultipleFoot, spacer: u32) -> usize {
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#;
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{spacer}" w:lineRule="exact"/></w:pPr><w:r><w:t>S</w:t></w:r></w:p><w:p><w:pPr><w:widowControl w:val="0"/><w:spacing w:before="0" w:after="0" w:line="192" w:lineRule="auto"/></w:pPr><w:r><w:t>L</w:t></w:r></w:p><w:sectPr>{page}</w:sectPr>"#
    );
    let target = testing::on_base_with(|p| p.with_variant(foot));
    let list = testing::pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    )
    .list;
    find(&list, 'L').0
}

#[test]
fn a_line_below_single_spacing_stays_at_the_foot_when_its_box_fits_where_the_target_keeps_it_so() {
    use crate::quirks::LowMultipleFoot;
    let kept = |foot, room: u32| low_multiple_foot_page(foot, 12_960 - room) == 0;
    // Rooms above the bottom margin from 4 pt to 20 pt, in steps of half a point.
    let rooms: Vec<u32> = (8..=40).map(|half| half * 10).collect();
    let by_box: Vec<bool> = rooms
        .iter()
        .map(|&r| kept(LowMultipleFoot::Box, r))
        .collect();
    let by_single: Vec<bool> = rooms
        .iter()
        .map(|&r| kept(LowMultipleFoot::SingleLine, r))
        .collect();
    // A room that holds the whole single line holds the box too.
    assert!(by_box.iter().zip(&by_single).all(|(&b, &s)| b || !s));
    // The box is a fifth shorter than the single line: some rooms hold only the box, and the
    // target that keeps the line by its box keeps it there.
    assert!(
        by_box
            .iter()
            .zip(&by_single)
            .filter(|&(&b, &s)| b && !s)
            .count()
            >= 2
    );
    // 4 pt hold neither, and 20 pt both.
    assert_eq!((by_box[0], by_single[0]), (false, false));
    assert_eq!((by_box[32], by_single[32]), (true, true));
}

#[test]
fn a_short_inline_object_alone_on_a_grid_ends_at_its_baseline_without_font_descent() {
    // A 10 pt (127,000 EMU) inline object alone in a 16 pt paragraph on a 15.6 pt (312 twip)
    // grid centers at baseline = 10 + (15.6 - 10) / 2 = 12.8 pt (256 twips). With 13 pt (260
    // twips) of room left on page 1, the object stays on page 1 (so the following marker "M" sits
    // at the top of page 2), whereas with 12.5 pt (250 twips) it moves to page 2 and pushes "M"
    // down by one grid step (65 dots at 300 dpi). Holds for both automatic and at-least spacing,
    // while an underlined object keeps the paragraph mark's font descent.
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:docGrid w:type="lines" w:linePitch="312"/>"#;
    let inline = r#"<w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="457200" cy="127000"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:docPr id="1" name="R1"/><wp:cNvGraphicFramePr/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="457200" cy="127000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#;
    let marker_y = |spacing: &str, extra_rpr: &str, room: u32| {
        let spacer = 12_960 - room;
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{spacer}" w:lineRule="exact"/></w:pPr><w:r><w:t>S</w:t></w:r></w:p><w:p><w:pPr><w:widowControl w:val="0"/><w:spacing w:before="0" w:after="0" {spacing}/><w:rPr><w:sz w:val="32"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="32"/>{extra_rpr}</w:rPr>{inline}</w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="700" w:lineRule="exact"/></w:pPr><w:r><w:t>M</w:t></w:r></w:p><w:sectPr>{page}</w:sectPr>"#
        );
        let list = testing::pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            testing::on_base_with(|p| {
                p.with_variant(crate::quirks::UnderlinedObjectRoom::FontDescent)
            }),
        )
        .list;
        find(&list, 'M')
    };
    for spacing in [
        r#"w:line="100" w:lineRule="atLeast""#,
        r#"w:line="240" w:lineRule="auto""#,
    ] {
        let (p_fits, _, y_fits) = marker_y(spacing, "", 260);
        let (p_moves, _, y_moves) = marker_y(spacing, "", 250);
        assert_eq!((p_fits, p_moves), (1, 1), "{spacing}");
        assert!(
            y_moves > y_fits + 60,
            "{spacing}: y_fits={y_fits} y_moves={y_moves}"
        );
        // With a single underline, the font descent pushes the same 260-twip room onto page 2.
        let (p_ul, _, y_ul) = marker_y(spacing, r#"<w:u w:val="single"/>"#, 260);
        assert_eq!(p_ul, 1, "{spacing} underlined");
        assert!(
            y_ul > y_fits + 60,
            "{spacing} underlined: y_fits={y_fits} y_ul={y_ul}"
        );
    }
}

#[test]
fn the_empty_paragraph_that_ends_a_section_takes_part_in_the_spacing_without_a_line() {
    use crate::quirks::ContinuousSectionEnd::{KeepsSpacesWithoutLine, OnlyBlockKeepsLine};
    let step = |ends, line_after, end: Option<(u32, &str)>, next_before| {
        let end = end.map(|(after, content)| (after, "", content));
        section_end_step((ends, None), ("", line_after), end, (next_before, ""))
    };
    let dots = |twips: i64| twips * 50 / 240;
    // The space after of "L" stays, and "N" has its whole space before beyond the empty
    // paragraph's space after of 0; the empty paragraph's space before does nothing.
    let joins = KeepsSpacesWithoutLine;
    assert_eq!(
        step(joins, 240, Some((0, "")), 240) - step(joins, 240, None, 240),
        dots(240)
    );
    // With 18 pt after the empty paragraph, the 12 pt before "N" lie within it.
    assert_eq!(
        step(joins, 120, Some((360, "")), 240) - step(joins, 120, None, 240),
        -dots(120)
    );
    // A paragraph of a bookmark takes no line either.
    let bookmark = r#"<w:bookmarkStart w:id="0" w:name="m"/><w:bookmarkEnd w:id="0"/>"#;
    assert_eq!(
        step(joins, 0, Some((0, bookmark)), 0),
        step(joins, 0, None, 0)
    );
    // With the other variant, the empty paragraph has no part in the spacing, and a paragraph
    // of a bookmark keeps its line.
    let base = OnlyBlockKeepsLine;
    assert_eq!(
        step(base, 240, Some((0, "")), 240),
        step(base, 240, None, 240)
    );
    assert!(step(base, 0, Some((0, bookmark)), 0) > step(base, 0, None, 0));
}

const SECTION_END_NUMBERING: &str = r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>"#;
const SECTION_END_LABEL: &str = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr>"#;
const SECTION_END_BOOKMARK: &str =
    r#"<w:bookmarkStart w:id="1" w:name="b"/><w:bookmarkEnd w:id="1"/>"#;

fn single_cell_table() -> String {
    table(
        "",
        &[2000],
        &[("", &["<w:p><w:r><w:t>T</w:t></w:r></w:p>"])],
    )
}

#[test]
fn a_continuous_section_end_shows_nothing_with_a_label_or_a_border() {
    // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
    use crate::quirks::ContinuousSectionEnd::KeepsSpacesWithoutLine;
    let joins = (KeepsSpacesWithoutLine, Some(15));
    let border =
        r#"<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="000000"/></w:pBdr>"#;
    let none = r#"<w:pBdr><w:bottom w:val="none" w:sz="0" w:space="0" w:color="auto"/></w:pBdr>"#;
    let with = |before: &str, props: &str| {
        section_end_step(
            joins,
            (before, 0),
            Some((0, props, "")),
            (0, SECTION_END_NUMBERING),
        )
    };
    let without =
        |before: &str| section_end_step(joins, (before, 0), None, (0, SECTION_END_NUMBERING));
    // After a paragraph, the empty paragraph has no line, with a list label or a border too.
    assert_eq!(with("", ""), without(""));
    assert_eq!(with("", none), without(""));
    assert_eq!(with("", SECTION_END_LABEL), without(""));
    assert_eq!(with("", border), without(""));
    // It is in no group of borders: a paragraph before it with the same border draws its
    // bottom line below itself, as without the empty paragraph.
    let bordered = format!("<w:p><w:pPr>{border}</w:pPr><w:r><w:t>B</w:t></w:r></w:p>");
    assert_eq!(with(&bordered, border), without(&bordered));
    assert!(without(&bordered) > without(""));
}

#[test]
fn a_continuous_section_end_after_a_table_keeps_its_line_in_mode_15_only() {
    // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
    use crate::quirks::ContinuousSectionEnd::KeepsSpacesWithoutLine;
    let cell = single_cell_table();
    let step =
        |mode, end| section_end_step((KeepsSpacesWithoutLine, mode), (&cell, 0), end, (0, ""));
    let end = Some((0, "", ""));
    let bookmarked = Some((0, "", SECTION_END_BOOKMARK));
    assert!(step(Some(15), end) > step(Some(15), None));
    assert!(step(Some(15), bookmarked) > step(Some(15), None));
    assert_eq!(step(Some(14), end), step(Some(14), None));
    assert_eq!(step(Some(14), bookmarked), step(Some(14), None));
    assert_eq!(step(None, end), step(None, None));
    assert_eq!(step(None, bookmarked), step(None, None));
}

fn items_contain_color(items: &[f_office_paint::Item], color: f_office_paint::Rgb) -> bool {
    items.iter().any(|item| match item {
        f_office_paint::Item::Rect(r) => r.color == color,
        f_office_paint::Item::Path(p) => p.color == color,
        f_office_paint::Item::Group(g) => items_contain_color(&g.items, color),
        _ => false,
    })
}

#[test]
fn floating_only_continuous_section_end_drops_line_below_mode_15_and_keeps_drawing() {
    // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
    use crate::quirks::ContinuousSectionEnd::KeepsSpacesWithoutLine;
    let float_run = r#"<w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="1" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="228600"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="1" name="S1"/><wp:cNvGraphicFramePr/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="228600"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="1F4E79"/></a:solidFill><a:ln><a:noFill/></a:ln></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#;
    let border =
        r#"<w:pBdr><w:bottom w:val="single" w:sz="12" w:space="4" w:color="FF0000"/></w:pBdr>"#;
    let run = |mode: Option<u32>, pre: &str, p2_after: i64, p2_ppr: &str, p2_inner: &str| {
        let body = format!(
            r#"{pre}<w:p><w:pPr><w:spacing w:after="{p2_after}"/>{p2_ppr}<w:sectPr/></w:pPr>{p2_inner}</w:p><w:p><w:pPr><w:spacing w:before="360"/></w:pPr><w:r><w:t>C</w:t></w:r></w:p><w:sectPr><w:type w:val="continuous"/></w:sectPr>"#
        );
        let target = testing::on_base_with(|p| p.with_variant(KeepsSpacesWithoutLine));
        testing::pass_with(&body, (NORMAL, mode), None, Numbering::default(), target).list
    };
    let c_y = |list: &DisplayList| find(list, 'C').2;
    let blue = f_office_paint::Rgb::from_hex("1F4E79").unwrap();
    let has_blue_rect = |list: &DisplayList| items_contain_color(list.pages()[0].items(), blue);
    let p1 = r#"<w:p><w:pPr><w:spacing w:after="120"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#;
    let empty_m14 = run(Some(14), p1, 200, "", "");
    let float_m14 = run(Some(14), p1, 200, border, float_run);
    let float_m11 = run(Some(11), p1, 200, "", float_run);
    let float_m15 = run(Some(15), p1, 200, "", float_run);
    let space_m11 = run(
        Some(11),
        p1,
        200,
        "",
        &format!(r#"{float_run}<w:r><w:t xml:space="preserve"> </w:t></w:r>"#),
    );
    // Below mode 15, floating-only continuous end drops its line & border and matches empty
    // continuous-end spacing while still drawing the anchored shape.
    assert_eq!(
        (c_y(&float_m14), c_y(&float_m11)),
        (c_y(&empty_m14), c_y(&empty_m14))
    );
    assert!(has_blue_rect(&float_m14) && has_blue_rect(&float_m11));
    // Mode 15 and space + floating both keep the paragraph's line height.
    assert!(c_y(&float_m15) > c_y(&empty_m14) && c_y(&space_m11) > c_y(&empty_m14));
    // Alone in its section keeps its line even in mode 11.
    let alone_m11 = run(Some(11), "", 0, "", float_run);
    let alone_empty_m11 = run(Some(11), "", 0, "", "");
    assert_eq!(
        (c_y(&alone_m11), has_blue_rect(&alone_m11)),
        (c_y(&alone_empty_m11), true)
    );
}

#[test]
fn continuous_section_end_skips_numbering_and_borders_after_table_and_when_alone() {
    // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
    use crate::quirks::ContinuousSectionEnd::KeepsSpacesWithoutLine;
    use crate::quirks::SectionEndBorders::Dropped;
    let border =
        r#"<w:pBdr><w:bottom w:val="single" w:sz="24" w:space="4" w:color="FF0000"/></w:pBdr>"#;
    let cell = single_cell_table();
    let run = |mode: u32, pre: &str, end_ppr: &str, end_inner: &str| {
        let body = format!(
            r#"{pre}<w:p><w:pPr>{end_ppr}<w:sectPr/></w:pPr>{end_inner}</w:p><w:p><w:pPr>{SECTION_END_LABEL}</w:pPr><w:r><w:t>N</w:t></w:r></w:p><w:sectPr><w:type w:val="continuous"/></w:sectPr>"#
        );
        let num = read_test_numbering(SECTION_END_NUMBERING);
        let target =
            testing::on_base_with(|p| p.with_variant(KeepsSpacesWithoutLine).with_variant(Dropped));
        testing::pass_with(&body, (NORMAL, Some(mode)), None, num, target).list
    };
    // Empty and bookmark-only after a table or alone skip list counting in both mode 11 and 15.
    for (mode, pre, inner) in [
        (11, cell.as_str(), ""),
        (11, cell.as_str(), SECTION_END_BOOKMARK),
        (15, cell.as_str(), ""),
        (15, cell.as_str(), SECTION_END_BOOKMARK),
        (11, "", ""),
        (15, "", SECTION_END_BOOKMARK),
    ] {
        let list = run(mode, pre, SECTION_END_LABEL, inner);
        assert_eq!(
            (find_all(&list, '1').len(), find_all(&list, '2').len()),
            (1, 0),
            "mode={mode} pre_len={} inner={inner}: expected 1. only",
            pre.len()
        );
    }
    // Non-empty (single space) after a table draws 1. and counts the next item as 2.
    for mode in [11, 15] {
        let list = run(
            mode,
            &cell,
            SECTION_END_LABEL,
            r#"<w:r><w:t xml:space="preserve"> </w:t></w:r>"#,
        );
        assert_eq!(
            (find_all(&list, '1').len(), find_all(&list, '2').len()),
            (1, 1),
            "mode={mode} space control: expected 1. and 2."
        );
    }
    // Mode-15 kept empty section-end after a table drops its paragraph border.
    let bordered = run(15, &cell, border, "");
    let plain = run(15, &cell, "", "");
    assert_eq!(find(&bordered, 'N'), find(&plain, 'N'));
}

#[test]
fn after_a_continuous_section_end_the_rest_of_the_space_before_starts_the_next_page() {
    // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
    use crate::quirks::ContinuousSectionEnd::{KeepsSpacesWithoutLine, OnlyBlockKeepsLine};
    // 64 lines fill the first page, so "N" starts page 2 with the 48 twips of its space before
    // beyond the empty paragraph's 240 after: 10 dots below the top margin.
    let body = format!(
        r#"{}<w:p><w:pPr><w:spacing w:after="240"/><w:sectPr/></w:pPr></w:p><w:p><w:pPr><w:spacing w:before="288"/></w:pPr><w:r><w:t>N</w:t></w:r></w:p><w:sectPr><w:type w:val="continuous"/></w:sectPr>"#,
        testing::filler(64)
    );
    let place = |ends| {
        let target = testing::on_base_with(|p| p.with_variant(ends));
        let list = testing::pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        find(&list.list, 'N')
    };
    assert_eq!(
        place(KeepsSpacesWithoutLine),
        (1, 1440 * 1270, base(1440) + 10)
    );
    // With the other variant, the empty paragraph takes no room and "N" has no space there.
    assert_eq!(place(OnlyBlockKeepsLine), (1, 1440 * 1270, base(1440)));
}

#[test]
fn an_empty_section_end_with_its_line_before_a_continuous_section_stays_at_a_full_pages_foot() {
    use crate::quirks::ContinuousSectionEnd::{KeepsSpacesWithoutLine, OnlyBlockKeepsLine};
    use crate::quirks::SectionEndFoot::{Moves, Stays};
    // 64 lines fill the first page; a section whose only block is an empty paragraph, which
    // keeps its line, follows them before the continuous section of "N".
    let continuous = r#"<w:sectPr><w:type w:val="continuous"/></w:sectPr>"#;
    let body = format!(
        "{}<w:p><w:pPr><w:sectPr/></w:pPr></w:p><w:p><w:pPr>{continuous}</w:pPr></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>{continuous}",
        testing::filler(64)
    );
    let place = |ends, foot| {
        let target = testing::on_base_with(|p| p.with_variant(ends).with_variant(foot));
        let list = testing::pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        find(&list.list, 'N')
    };
    // The empty paragraph stays at the foot of page 1, and "N" starts page 2 at its top.
    let top = (1, 1440 * 1270, base(1440));
    assert_eq!(place(KeepsSpacesWithoutLine, Stays), top);
    assert_eq!(place(OnlyBlockKeepsLine, Stays), top);
    // Else the empty paragraph takes the first line of page 2, and "N" stands below it.
    let (page, _, y) = place(KeepsSpacesWithoutLine, Moves);
    assert!(page == 1 && y > base(1440), "{y}");
}

#[test]
fn after_a_continuous_section_end_a_kept_paragraph_keeps_the_rest_of_its_space_on_the_next_page() {
    // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
    use crate::quirks::ContinuousSectionEnd::KeepsSpacesWithoutLine;
    // "N" fits below 60 lines, but "M", which it is kept with, does not when it has 200 pt
    // before; then the chain starts page 2, and "N" keeps there the 48 twips of its space
    // before beyond the empty paragraph's 240 after: 10 dots below the top margin.
    let body = |keep: &str, m_before: u32| {
        format!(
            r#"{}<w:p><w:pPr><w:spacing w:after="240"/><w:sectPr/></w:pPr></w:p><w:p><w:pPr>{keep}<w:spacing w:before="288"/></w:pPr><w:r><w:t>N</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="{m_before}"/></w:pPr><w:r><w:t>M</w:t></w:r></w:p><w:sectPr><w:type w:val="continuous"/></w:sectPr>"#,
            testing::filler(60)
        )
    };
    let place = |body: &str| {
        let target = testing::on_base_with(|p| p.with_variant(KeepsSpacesWithoutLine));
        let list = testing::pass_with(body, (NORMAL, None), None, Numbering::default(), target);
        find(&list.list, 'N')
    };
    assert_eq!(place(&body("", 4000)).0, 0);
    assert_eq!(
        place(&body("<w:keepNext/>", 4000)),
        (1, 1440 * 1270, base(1440) + 10)
    );
    // The room test of the chain gives "N" the same rest of 48 twips above it as its layout,
    // not the whole 288: then "M" with 300 twips before fits below "N", and the chain stays
    // where it stands without the keep.
    assert_eq!(place(&body("<w:keepNext/>", 300)), place(&body("", 300)));
}

#[test]
fn continuous_section_end_drops_trailing_break_line_and_after_before_mode_15() {
    // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
    use crate::quirks::ContinuousSectionEnd::KeepsSpacesWithoutLine;
    let dots = |twips: i64| twips * 50 / 240;
    let gap = |mode: Option<u32>, tail: &str, next: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:after="240" w:line="240" w:lineRule="exact"/><w:sectPr/></w:pPr><w:r><w:t>A</w:t></w:r>{tail}</w:p>{next}<w:sectPr><w:type w:val="continuous"/></w:sectPr>"#
        );
        let target = testing::on_base_with(|p| p.with_variant(KeepsSpacesWithoutLine));
        let list = testing::pass_with(&body, (NORMAL, mode), None, Numbering::default(), target);
        find(&list.list, 'B').2 - find(&list.list, 'A').2
    };
    let next_p = |before: u32| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="{before}" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#
        )
    };
    let next_tbl = table(
        "",
        &[2000],
        &[(
            "",
            &[
                r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
            ],
        )],
    );
    let br = "<w:r><w:br/></w:r>";
    let br2 = format!("{br}{br}");
    let br_sp = format!(r#"{br}<w:r><w:t xml:space="preserve"> </w:t></w:r>"#);
    let one_line = dots(240);
    let p0 = next_p(0);
    let p120 = next_p(120);
    let p288 = next_p(288);
    let cases = [
        (Some(14), "", p0.as_str(), one_line + dots(240)),
        // In mode 14, trailing `<w:br/>` drops the empty line and `after` before a paragraph or table.
        (Some(14), br, p0.as_str(), one_line),
        (Some(14), br, next_tbl.as_str(), one_line),
        // The next paragraph keeps only the excess of its `before` beyond the dropped `after`.
        (Some(14), br, p120.as_str(), one_line),
        (Some(14), br, p288.as_str(), one_line + dots(48)),
        // Double `<w:br/>` drops only the final empty line (idempotent).
        (Some(14), br2.as_str(), p0.as_str(), one_line * 2),
        // A trailing space after `<w:br/>` keeps the final line and `after`.
        (
            Some(14),
            br_sp.as_str(),
            p0.as_str(),
            one_line * 2 + dots(240),
        ),
        // In mode 15, both the trailing empty line and `after` stay.
        (Some(15), br, p0.as_str(), one_line * 2 + dots(240)),
        (Some(15), br, next_tbl.as_str(), one_line * 2 + dots(240)),
    ];
    for (mode, tail, next, expected) in cases {
        assert_eq!(gap(mode, tail, next), expected);
    }
}

/// The counts of the warnings of picture bullets of a body of two paragraphs of a bullet list
/// whose level asks for the picture bullet `picture`, of which the numbering part has the
/// picture bullet 0.
fn picture_bullet_warnings(picture: &str) -> u32 {
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}"><w:numPicBullet w:numPicBulletId="0"><w:pict/></w:numPicBullet><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/><w:lvlPicBulletId w:val="{picture}"/></w:lvl></w:abstractNum><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    let doc = parse(&numbering);
    let numbering = Numbering::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::ReaderSettings::with_built_in_list(
            crate::quirks::BuiltInList::WithoutPart,
        ),
    );
    let item = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#;
    let body = format!("{item}{item}<w:sectPr/>");
    let pass = testing::pass_with(&body, (NORMAL, None), None, numbering, testing::on_base());
    pass.warnings
        .iter()
        .filter(|(warning, _)| {
            matches!(
                warning,
                crate::Warning::FeatureNotSupported {
                    feature: crate::Feature::PictureBullet,
                    ..
                }
            )
        })
        .map(|(_, count)| count)
        .sum()
}

#[test]
fn warns_of_a_picture_bullet_once_for_each_paragraph_that_shows_it() {
    assert_eq!(picture_bullet_warnings("0"), 2);
    // A level whose picture bullet the part does not have shows its text.
    assert_eq!(picture_bullet_warnings("5"), 0);
}

#[test]
fn draws_a_picture_bullet_scaled_from_label_font_size_without_warning() {
    use f_office_paint::Item;
    // Minimal 1x1 valid GIF header (64x32 aspect in logical screen descriptor).
    let gif_2x1: Vec<u8> = b"GIF89a\x40\x00\x20\x00\x00\x00\x00;".to_vec();
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:numPicBullet w:numPicBulletId="0"><w:pict><v:shape style="width:24pt;height:12pt"><v:imagedata r:id="rId1"/></v:shape></w:pict></w:numPicBullet><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/><w:lvlPicBulletId w:val="0"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    let doc = parse(&numbering);
    let mut numbering = Numbering::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::ReaderSettings::with_built_in_list(
            crate::quirks::BuiltInList::WithoutPart,
        ),
    );
    numbering.attach_images(&mut |_| Some(f_office_paint::Image::new(gif_2x1.clone())));
    let body = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr><w:rPr><w:sz w:val="24"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>A</w:t></w:r></w:p><w:sectPr/>"#;
    let pass = testing::pass_with(body, (NORMAL, None), None, numbering, testing::on_base());
    let bullet_warns: u32 = pass
        .warnings
        .iter()
        .filter(|(w, _)| {
            matches!(
                w,
                crate::Warning::FeatureNotSupported {
                    feature: crate::Feature::PictureBullet,
                    ..
                }
            )
        })
        .map(|(_, c)| c)
        .sum();
    assert_eq!(bullet_warns, 0);
    let image = pass.list.pages()[0]
        .items()
        .iter()
        .find_map(|item| match item {
            Item::Image(img) => Some(img),
            _ => None,
        })
        .expect("expected picture bullet image item");
    // At 12 pt (sz=24), target height is 12/2 - 1 = 5 pt -> ~5.04 pt; 2:1 aspect -> ~9.96 pt.
    assert!(
        (image.height.units() - Length::from_points(5).unwrap().units()).abs()
            <= Length::UNITS_PER_DOT
    );
    assert!(
        (image.width.units() - Length::from_points(10).unwrap().units()).abs()
            <= Length::UNITS_PER_DOT
    );
}

fn picture_bullet_numbering(label_sz: u32, shape_pt: &str) -> Numbering {
    // 14x14 GIF at 96 dpi -> natural height 10.50 pt (87.50 dots at 600 dpi).
    let gif_14x14: Vec<u8> = b"GIF89a\x0e\x00\x0e\x00\x00\x00\x00;".to_vec();
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:numPicBullet w:numPicBulletId="0"><w:pict><v:shape style="width:{shape_pt};height:{shape_pt}"><v:imagedata r:id="rId1"/></v:shape></w:pict></w:numPicBullet><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/><w:lvlPicBulletId w:val="0"/><w:pPr><w:ind w:left="360" w:hanging="240"/></w:pPr><w:rPr><w:sz w:val="{label_sz}"/></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    let doc = parse(&numbering);
    let mut num = Numbering::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::ReaderSettings::with_built_in_list(
            crate::quirks::BuiltInList::WithoutPart,
        ),
    );
    num.attach_images(&mut |_| Some(f_office_paint::Image::new(gif_14x14.clone())));
    num
}

fn pass_text_baselines(pass: &crate::layout::Pass) -> Vec<i64> {
    pass.list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Glyphs(g) => g.glyphs.first().map(|glyph| glyph.y.units()),
            _ => None,
        })
        .collect()
}

fn pass_image_bottoms(pass: &crate::layout::Pass) -> Vec<i64> {
    pass.list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            f_office_paint::Item::Image(img) => Some((img.y + img.height).units()),
            _ => None,
        })
        .collect()
}

#[test]
fn empty_picture_bullet_keeps_text_descent_and_scales_multiple_spacing() {
    let styles = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults>"#;
    let bullet_p = |text: &str, spacing: &str| {
        let run = if text.is_empty() {
            String::new()
        } else {
            format!("<w:r><w:t>{text}</w:t></w:r>")
        };
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>{spacing}</w:pPr>{run}</w:p>"#
        )
    };
    let plain_p = |text: &str, spacing: &str| {
        format!("<w:p><w:pPr>{spacing}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
    };
    let sp0 = r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>"#;
    let sp_mult = r#"<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="auto"/>"#;
    let on_win = || testing::on_base_with(|p| p.with_variant(crate::quirks::ObjectAscent::Ascent));
    let run_pair = |label_sz: u32, spacing: &str| {
        let body_empty = format!(
            "{}{}{}{}<w:sectPr/>",
            plain_p("A", spacing),
            bullet_p("B", spacing),
            bullet_p("", spacing),
            plain_p("C", spacing),
        );
        let body_full = format!(
            "{}{}{}{}<w:sectPr/>",
            plain_p("A", spacing),
            bullet_p("B", spacing),
            bullet_p("D", spacing),
            plain_p("C", spacing),
        );
        let p_empty = testing::pass_with(
            &body_empty,
            (styles, None),
            None,
            picture_bullet_numbering(label_sz, "10.5pt"),
            on_win(),
        );
        let p_full = testing::pass_with(
            &body_full,
            (styles, None),
            None,
            picture_bullet_numbering(label_sz, "10.5pt"),
            on_win(),
        );
        (p_empty, p_full)
    };

    // Mid-height (9.50 pt, between Fake 10 pt ascent 8 pt and single line 10 pt), tall
    // (16 pt > single), and short (6 pt < ascent) empty picture-bullet paragraphs match non-empty
    // bulleted paragraphs in both bullet baseline and subsequent paragraph position.
    for (sz, label) in [(23, "mid-9.5pt"), (36, "tall-16pt"), (16, "short-6pt")] {
        let (p_empty, p_full) = run_pair(sz, sp0);
        assert_eq!(
            pass_image_bottoms(&p_empty),
            pass_image_bottoms(&p_full),
            "bullet baseline mismatch for {label}"
        );
        assert_eq!(
            pass_text_baselines(&p_empty)[2],
            pass_text_baselines(&p_full)[3],
            "following paragraph y mismatch for {label}"
        );
    }

    // Under 1.5x multiple spacing, an empty mid-height (9.50 pt) picture-bullet paragraph scales
    // the full (bullet + descent) single line, so C sits +0.72 pt lower than after a non-empty
    // bulleted line (which keeps the 1.50 pt bullet rise above text unscaled).
    let (p_empty_mult, p_full_mult) = run_pair(23, sp_mult);
    assert!(
        pass_text_baselines(&p_empty_mult)[2] - pass_text_baselines(&p_full_mult)[3]
            >= Length::from_points(7).unwrap().units() / 10,
        "empty 1.5x picture bullet should scale full bullet+descent line"
    );
}

#[test]
fn picture_bullet_accumulates_unsnapped_height_across_paragraphs() {
    use std::fmt::Write as _;
    let styles = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults>"#;
    let sp0 = r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>"#;
    let mut body = format!("<w:p><w:pPr>{sp0}</w:pPr><w:r><w:t>S</w:t></w:r></w:p>");
    for i in 0..20 {
        let _ = write!(
            body,
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>{sp0}</w:pPr><w:r><w:t>L{i}</w:t></w:r></w:p>"#
        );
    }
    body.push_str("<w:sectPr/>");
    let on_win = testing::on_base_with(|p| p.with_variant(crate::quirks::ObjectAscent::Ascent));
    let pass = testing::pass_with(
        &body,
        (styles, None),
        None,
        picture_bullet_numbering(25, "10.5pt"),
        on_win,
    );
    let ys = pass_text_baselines(&pass);
    assert_eq!(ys.len(), 21);
    let span_19 = ys[20] - ys[1];
    // Fake 10 pt descent is 2 pt (200/1000 em), so exact step is 10.50 + 2.00 = 12.50 pt
    // (19 * 12.50 = 237.50 pt), whereas dot-snapping 10.50 -> 10.56 would give 238.64 pt.
    let expected = 19
        * (Length::from_points(12).unwrap().units() + Length::from_points(1).unwrap().units() / 2);
    assert!(
        (span_19 - expected).abs() <= Length::from_points(1).unwrap().units() / 4,
        "19-step span ({span_19}) should match unsnapped 237.50 pt ({expected})"
    );
}

#[test]
fn a_numbered_paragraph_that_ends_a_section_counts_once_in_its_list() {
    let numbered = |text: &str, section: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr>{section}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let final_section = r#"<w:sectPr><w:type w:val="continuous"/></w:sectPr>"#;
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    // "A" is 1, "C", which ends a section of one or of two columns before a continuous
    // section, is 2, and "B" is 3.
    for columns in ["", r#"<w:cols w:num="2"/>"#] {
        let body = format!(
            "{}{}{}{final_section}",
            numbered("A", ""),
            numbered("C", &format!("<w:sectPr>{columns}</w:sectPr>")),
            numbered("B", "")
        );
        let list = testing::lay_out_with_numbering(&body, &numbering);
        assert_eq!(
            (find_all(&list, '3').len(), find_all(&list, '4').len()),
            (1, 0)
        );
    }
}

#[test]
fn a_section_starts_on_the_page_of_a_break_that_holds_only_line_numbers() {
    let p = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    // "A" is line 1 and the line of the page break line 2. The empty paragraph that ends the
    // numbered section comes after the break, and its number would be the only thing on the
    // new page. The next section starts on that page, and the number 3 is not drawn.
    let body = format!(
        "{}<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p><w:p><w:pPr><w:sectPr><w:lnNumType w:countBy=\"1\"/></w:sectPr></w:pPr></w:p>{}<w:sectPr/>",
        p("A"),
        p("B")
    );
    let list = lay_out(&body, NORMAL, None);
    assert_eq!(list.pages().len(), 2);
    assert_eq!(find(&list, 'B').0, 1);
    let pages = |digit: char| -> Vec<usize> {
        find_all(&list, digit).iter().map(|found| found.0).collect()
    };
    assert_eq!(
        (pages('1'), pages('2'), pages('3')),
        (vec![0], vec![0], vec![])
    );
}

#[test]
fn continuous_sections_update_line_numbers_mid_page() {
    let p = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let texts = |body: &str, page: usize| -> Vec<String> {
        lay_out(body, NORMAL, None).pages()[page]
            .items()
            .iter()
            .filter_map(|item| match item {
                f_office_paint::Item::Glyphs(run) => Some(run.text.clone()),
                _ => None,
            })
            .collect()
    };
    let cont = "<w:type w:val=\"continuous\"/>";
    // Off -> on -> off mid-page draws numbers only for the middle section.
    let body = format!(
        "{}<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>\
         {}<w:p><w:pPr><w:sectPr>{cont}<w:lnNumType w:countBy=\"1\"/></w:sectPr></w:pPr><w:r><w:t>B</w:t></w:r></w:p>\
         {}<w:sectPr>{cont}</w:sectPr>",
        p("S1"),
        p("S2"),
        p("S3")
    );
    let page0 = texts(&body, 0);
    assert!(page0.contains(&"1".to_string()) && page0.contains(&"2".to_string()));
    assert!(!page0.contains(&"3".to_string()));

    // Mid-page restart="newSection" resets immediately and continues across a page break.
    let body = format!(
        "<w:p><w:pPr><w:sectPr><w:lnNumType w:countBy=\"1\"/></w:sectPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p>\
         {}<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>C</w:t></w:r></w:p>\
         <w:sectPr>{cont}<w:lnNumType w:countBy=\"1\" w:restart=\"newSection\"/></w:sectPr>",
        p("B")
    );
    let list = lay_out(&body, NORMAL, None);
    let ones: Vec<usize> = find_all(&list, '1').iter().map(|found| found.0).collect();
    let twos: Vec<usize> = find_all(&list, '2').iter().map(|found| found.0).collect();
    assert_eq!((ones, twos), (vec![0, 0], vec![1]));

    // Mid-page restart="continuous" keeps counting; restart="newPage" keeps the page's start
    // offset until the next page.
    let body = format!(
        "<w:p><w:pPr><w:sectPr><w:lnNumType w:countBy=\"1\"/></w:sectPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p>\
         <w:p><w:pPr><w:sectPr>{cont}<w:lnNumType w:countBy=\"1\" w:restart=\"continuous\"/></w:sectPr></w:pPr><w:r><w:t>B</w:t></w:r></w:p>\
         {}<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>D</w:t></w:r></w:p>\
         <w:sectPr>{cont}<w:lnNumType w:countBy=\"1\" w:restart=\"newPage\" w:start=\"10\"/></w:sectPr>",
        p("C")
    );
    let page0 = texts(&body, 0);
    let page1 = texts(&body, 1);
    assert!(
        page0.contains(&"1".to_string())
            && page0.contains(&"2".to_string())
            && page0.contains(&"3".to_string())
    );
    assert!(page1.contains(&"11".to_string()));
}

#[test]
fn a_section_starts_on_the_page_of_a_break_that_holds_only_an_empty_shaded_paragraph() {
    // The empty paragraph that ends the section after the page break is shaded white or gray.
    // Its fill keeps the next section off the new page no more than its line number would:
    // the next section starts on that page, and the fill is not drawn.
    for fill in ["FFFFFF", "D9D9D9"] {
        let body = format!(
            r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="{fill}"/><w:sectPr/></w:pPr></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p><w:sectPr/>"#
        );
        let list = lay_out(&body, NORMAL, None);
        assert_eq!(list.pages().len(), 2, "{fill}");
        assert_eq!(find(&list, 'B').0, 1, "{fill}");
    }
}

#[test]
fn the_fill_of_a_paragraph_in_a_cell_lies_above_a_drawing_behind_the_text_that_it_anchors() {
    // The page's items in the order of painting, with the items of each group in its place.
    fn painted(items: &[f_office_paint::Item], out: &mut Vec<char>) {
        for item in items {
            match item {
                f_office_paint::Item::Group(group) => painted(&group.items, out),
                f_office_paint::Item::Path(_) => out.push('d'),
                f_office_paint::Item::Rect(rect)
                    if rect.color
                        == (f_office_paint::Rgb {
                            r: 0xD9,
                            g: 0xD9,
                            b: 0xD9,
                        }) =>
                {
                    out.push('f');
                }
                _ => {}
            }
        }
    }
    // In a table cell, a gray paragraph anchors an outlined drawing behind the text, and a
    // plain paragraph after it anchors another. The fill comes after the first drawing and
    // before the second, which no fill of its own paragraph covers.
    let behind = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", 0),
        size: (635_000, 254_000),
        wrap: "<wp:wrapNone/>",
        outline: Some(12_700),
        text: None,
    }
    .drawing()
    .replace(r#"behindDoc="0""#, r#"behindDoc="1""#);
    let cell = format!(
        r#"<w:p><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/></w:pPr><w:r>{behind}</w:r><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r>{behind}</w:r><w:r><w:t>B</w:t></w:r></w:p>"#
    );
    let body = format!(
        "{}<w:p/><w:sectPr/>",
        table("", &[3000], &[("", &[cell.as_str()])])
    );
    let list = lay_out(&body, NORMAL, None);
    let mut order = Vec::new();
    painted(list.pages()[0].items(), &mut order);
    assert_eq!(order.into_iter().collect::<String>(), "dfd");
}

#[test]
fn a_level_that_reads_as_none_by_its_octet_shows_no_number_at_the_margin() {
    // The list defines level 0 only, with a left indent of 720 twips. Read as written, 9 falls
    // to level 0; read by its octet, 9 has no number and no indent, and 265 reads as 9 does.
    let x = |value: &str, reading| {
        let body = format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{value}"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>X</w:t></w:r></w:p>"#
        );
        let list = lay_out_numbered_styled(&body, "", "", &Settings::default(), ("", reading));
        (find_all(&list, '1').len(), find(&list, 'X').1)
    };
    let twips = |n: i64| (1440 + n) * Length::UNITS_PER_TWIP;
    assert_eq!(x("9", ListLevelReading::AsWritten), (1, twips(720)));
    for value in ["9", "265", "-245"] {
        assert_eq!(
            x(value, ListLevelReading::ByOctet),
            (0, twips(0)),
            "{value}"
        );
    }
    // 256 and 15 read as level 0 by their octets, as 0 does.
    for value in ["0", "256", "15"] {
        assert_eq!(
            x(value, ListLevelReading::ByOctet),
            (1, twips(720)),
            "{value}"
        );
    }
}

#[test]
fn removing_a_style_list_drops_the_style_indents() {
    // "Bullet" puts its paragraphs in list 2 with a hanging indent of its own, "Plain" has the
    // same indent and no list, and "Cleared*" styles cancel numbering inside the style chain.
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:styleId="Bullet"><w:pPr><w:numPr><w:numId w:val="2"/></w:numPr><w:ind w:left="357" w:right="500" w:hanging="357"/></w:pPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Plain"><w:pPr><w:ind w:left="357" w:right="500" w:hanging="357"/></w:pPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="ClearedBullet"><w:basedOn w:val="Bullet"/><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="ClearedPlain"><w:basedOn w:val="Plain"/><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="ClearedWithOwn"><w:basedOn w:val="Bullet"/><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr><w:ind w:left="720"/></w:pPr></w:style>"#,
    );
    let x = |style: &str, direct_num: &str, ind: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{direct_num}{ind}</w:pPr><w:r><w:t>X</w:t></w:r></w:p>"#
        );
        let list = lay_out_numbered_styled(
            &body,
            "",
            "",
            &Settings::default(),
            (styles, ListLevelReading::AsWritten),
        );
        find(&list, 'X').1
    };
    let zero = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="0"/></w:numPr>"#;
    let twips = |n: i64| (1440 + n) * Length::UNITS_PER_TWIP;
    // Direct and style-level `w:numId="0"` reset inherited left and first-line indents whether or
    // not any ancestor names a list, keeping only `w:ind` set at that layer.
    for (style, direct_num, ind, want) in [
        ("Bullet", zero, r#"<w:ind w:left="357"/>"#, 357),
        ("Bullet", zero, "", 0),
        ("Plain", zero, r#"<w:ind w:left="357"/>"#, 357),
        ("Plain", zero, "", 0),
        ("ClearedBullet", "", "", 0),
        ("ClearedPlain", "", "", 0),
        ("ClearedWithOwn", "", "", 720),
    ] {
        assert_eq!(x(style, direct_num, ind), twips(want), "{style}");
    }
    // Inherited right indent is preserved when `w:numId="0"` clears left and first-line indents.
    assert_eq!(
        x("ClearedPlain", "", r#"<w:jc w:val="right"/>"#),
        x("Plain", "", r#"<w:jc w:val="right"/>"#),
    );
}

#[test]
fn ends_or_centers_a_label_at_the_start_of_the_first_line() {
    // The label "1." is 200 twips wide and the first line starts at 360 twips, so the label
    // starts at 360, at 260 when centered there and at 160 when it ends there. The text
    // after the tab starts at the left indent of 720 twips in each case.
    let at = |level: &str| {
        let list = lay_out_numbered_with(NUMBERED_X, level, "", &Settings::default());
        (find(&list, '1').1, find(&list, 'X').1)
    };
    let twips = |n: i64| (1440 + n) * Length::UNITS_PER_TWIP;
    assert_eq!(at(""), (twips(360), twips(720)));
    assert_eq!(at(r#"<w:lvlJc w:val="center"/>"#), (twips(260), twips(720)));
    assert_eq!(at(r#"<w:lvlJc w:val="right"/>"#), (twips(160), twips(720)));
}

#[test]
fn starts_the_text_of_a_legacy_level_at_its_indent_from_the_label() {
    // The label "1." starts at 360 twips and is 200 twips wide. The text starts the legacy
    // indent after the label's start, or the legacy space after its end, without a tab.
    let text_at = |legacy: &str| {
        let list = lay_out_numbered_with(NUMBERED_X, legacy, "", &Settings::default());
        find(&list, 'X').1
    };
    let twips = |n: i64| (1440 + n) * Length::UNITS_PER_TWIP;
    let indent = r#"<w:legacy w:legacy="1" w:legacySpace="0" w:legacyIndent="400"/>"#;
    assert_eq!(text_at(indent), twips(760));
    let space = r#"<w:legacy w:legacy="1" w:legacySpace="50" w:legacyIndent="100"/>"#;
    assert_eq!(text_at(space), twips(610));
}

#[test]
fn leaves_out_automatic_space_only_above_the_first_paragraph_even_when_it_is_empty() {
    let auto = r#"<w:pPr><w:spacing w:beforeAutospacing="1" w:afterAutospacing="1"/></w:pPr>"#;
    // Each paragraph's automatic space after follows its line, so the baseline sits the fake
    // font's ascent of 8 pt, 33.33 device dots rounded to 33, below the line's top.
    let spaced = |top: i64| top * Length::UNITS_PER_TWIP / DOT + 33;
    let first = format!("<w:p>{auto}<w:r><w:t>A</w:t></w:r></w:p>");
    assert_eq!(find(&lay_out(&first, "", None), 'A').2, spaced(1440));
    // The empty first paragraph is 200 twips tall, and 14 pt (280 twips) of automatic space
    // come before the second one.
    let after_empty = format!("<w:p>{auto}</w:p><w:p>{auto}<w:r><w:t>X</w:t></w:r></w:p>");
    assert_eq!(
        find(&lay_out(&after_empty, "", None), 'X').2,
        spaced(1440 + 200 + 280)
    );
}

#[test]
fn keeps_automatic_space_before_after_a_nested_table_inside_a_cell() {
    let auto = r#"<w:pPr><w:spacing w:beforeAutospacing="1"/></w:pPr>"#;
    let tbl_pr = r#"<w:tblPr><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>"#;
    let nested = format!(
        "<w:tbl>{tbl_pr}<w:tr><w:tc><w:p><w:r><w:t>N</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"
    );
    let cell = |inner: &str| {
        let body = format!("<w:tbl>{tbl_pr}<w:tr><w:tc>{inner}</w:tc></w:tr></w:tbl>");
        lay_out(&body, "", None)
    };
    let at_top = cell(&format!("<w:p>{auto}<w:r><w:t>X</w:t></w:r></w:p>"));
    let after_nested = cell(&format!("{nested}<w:p>{auto}<w:r><w:t>X</w:t></w:r></w:p>"));
    let after_p_and_nested = cell(&format!(
        "<w:p><w:r><w:t>P</w:t></w:r></w:p>{nested}<w:p>{auto}<w:r><w:t>X</w:t></w:r></w:p>"
    ));
    // At the top of a cell, automatic space before is dropped; after a nested table, the 14 pt
    // (280 twip) automatic space is kept, whether or not a paragraph preceded the nested table.
    let gap = |list: &DisplayList, a: char, b: char| find(list, b).2 - find(list, a).2;
    assert_eq!(find(&at_top, 'X').2, base(1440));
    assert_eq!(gap(&after_nested, 'N', 'X'), du(200 + 280));
    assert_eq!(gap(&after_p_and_nested, 'N', 'X'), du(200 + 280));
    // Contextual spacing after a nested table still compares against the preceding style and drops.
    let ctx = r#"<w:pPr><w:spacing w:before="280"/><w:contextualSpacing/></w:pPr>"#;
    let after_nested_ctx = cell(&format!(
        "<w:p><w:r><w:t>P</w:t></w:r></w:p>{nested}<w:p>{ctx}<w:r><w:t>X</w:t></w:r></w:p>"
    ));
    assert_eq!(gap(&after_nested_ctx, 'N', 'X'), du(200));
}

#[test]
fn a_last_line_whose_space_after_the_next_paragraph_removes_takes_the_single_rules() {
    // Two paragraphs of one style with 10 pt after. Where the space after follows the first
    // line, its baseline sits the rounded ascent of 33 device dots below its top at 1440
    // twips. Where contextual spacing removes the space, the line takes the single rules: the
    // descent, rounded to 8 dots, above the exact bottom 41.67 dots below the top.
    let spaced = |top: i64| du(top) + 33;
    let pair = |mark: &str| {
        let props = format!(r#"<w:pPr><w:spacing w:after="200"/>{mark}</w:pPr>"#);
        format!(
            "<w:p>{props}<w:r><w:t>A</w:t></w:r></w:p><w:p>{props}<w:r><w:t>B</w:t></w:r></w:p>"
        )
    };
    let kept = lay_out(&pair(""), "", None);
    assert_eq!(find(&kept, 'A').2, spaced(1440));
    assert_eq!(find(&kept, 'B').2, spaced(1440 + 200 + 200));
    let removed = lay_out(&pair("<w:contextualSpacing/>"), "", None);
    assert_eq!(find(&removed, 'A').2, base(1440));
    assert_eq!(base(1440), spaced(1440) + 1);
    // The last paragraph, which no paragraph follows, keeps its space after.
    assert_eq!(find(&removed, 'B').2, spaced(1440 + 200));
}

#[test]
fn an_empty_line_takes_its_height_from_the_line_break_that_ends_it() {
    // "A" is 10 pt, and a 20 pt run has two breaks before "B". The first line keeps its
    // 10 pt, the empty line is 20 pt tall, and "B" rises 16 pt above its baseline.
    let body = r#"<w:p><w:r><w:t>A</w:t></w:r><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:br/><w:br/><w:t>B</w:t></w:r></w:p>"#;
    let list = lay_out(body, "", None);
    let gap = find(&list, 'B').2 - find(&list, 'A').2;
    let points = |n: i64| f_office_units::div_round(n * Length::UNITS_PER_POINT, DOT);
    assert!((gap - points(2 + 20 + 16)).abs() <= 1, "{gap}");
}

#[test]
fn a_comment_reference_mark_sizes_its_line_and_draws_nothing() {
    // "A" is 10 pt, and a 20 pt run holds only the reference mark of a comment. The line is
    // 20 pt tall, so "B" starts 400 twips down, and the mark draws no glyph.
    let body = format!(
        r#"<w:p><w:r><w:t>A</w:t></w:r><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:annotationRef/></w:r></w:p>{}"#,
        p("B")
    );
    let list = lay_out(&body, "", None);
    assert_eq!(find(&list, 'B').2, base(1440 + 400));
    assert_eq!(find_all(&list, 'A').len(), 1);
}

#[test]
fn a_list_label_sizes_the_ascent_of_its_line_but_not_its_descent() {
    // The label is 20 pt and the text 10 pt, so the line rises 16 pt above its baseline and
    // goes 2 pt below it, and the next 10 pt line has its baseline 8 pt lower again.
    let body = format!("{NUMBERED_X}{}", p("Y"));
    let list = lay_out_numbered(&body, r#"<w:sz w:val="40"/>"#, &Settings::default());
    // Baselines are in device dots, and 10 pt are 41.67 of them.
    let ten_points = |gap: i64| (gap * DOT - 10 * Length::UNITS_PER_POINT).abs() <= DOT;
    let (x, y) = (find(&list, 'X').2, find(&list, 'Y').2);
    assert!(ten_points(y - x), "{}", y - x);
    assert_eq!(x, find(&list, '1').2);
    // A line that holds only the label takes its descent from the paragraph mark.
    let empty =
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr></w:p>"#;
    let list = lay_out_numbered(
        &format!("{empty}{}", p("Y")),
        r#"<w:sz w:val="40"/>"#,
        &Settings::default(),
    );
    let gap = find(&list, 'Y').2 - find(&list, '1').2;
    assert!(ten_points(gap), "{gap}");
}

#[test]
fn a_list_label_of_spaces_sizes_its_line_as_a_label_of_ink_does() {
    // A 20 pt label of one space or three spaces raises the line of a 10 pt "X" as the
    // label "1." does, and so does the line of such a label alone, before a 10 pt "Y".
    let empty =
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr></w:p>"#;
    let places = |text: &str| {
        let lay_out = |body: &str| {
            lay_out_labeled(
                body,
                (text, "", r#"<w:sz w:val="40"/>"#),
                &Settings::default(),
                ("", ListLevelReading::AsWritten),
            )
        };
        let item = lay_out(&format!("{NUMBERED_X}{}", p("Y")));
        let alone = lay_out(&format!("{}{empty}{}", p("A"), p("Y")));
        (
            find(&item, 'X').2,
            find(&alone, 'Y').2 - find(&alone, 'A').2,
        )
    };
    let ink = places("%1.");
    assert_eq!(places(" "), ink);
    assert_eq!(places("   "), ink);
    // Without a label, the text's own 10 pt line sizes the line.
    assert!(places("").0 < ink.0, "{:?} {ink:?}", places(""));
}

#[test]
fn an_empty_list_item_takes_its_ascent_from_the_taller_of_its_label_and_mark() {
    // A 20 pt paragraph mark with a 10 pt list label on an empty list item rises by the 20 pt
    // mark's ascent (16 pt) rather than the smaller 10 pt label's ascent (8 pt), so its baseline
    // lies 16 pt below the line above's bottom (18 pt below an earlier 10 pt baseline).
    let empty = concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr>"#,
        r#"<w:rPr><w:sz w:val="40"/></w:rPr></w:pPr></w:p>"#,
    );
    let body = format!("{}{empty}{}", p("A"), p("B"));
    let list = lay_out_numbered(&body, r#"<w:sz w:val="20"/>"#, &Settings::default());
    let (a, label, b) = (find(&list, 'A').2, find(&list, '1').2, find(&list, 'B').2);
    // A is 10 pt (2 pt descent), empty item has 20 pt mark (16 pt ascent + 4 pt descent), B has
    // 8 pt ascent: A -> label is 18 pt, label -> B is 12 pt.
    let near = |gap: i64, pts: i64| (gap * DOT - pts * Length::UNITS_PER_POINT).abs() <= DOT;
    assert!(near(label - a, 18), "A->label gap: {}", label - a);
    assert!(near(b - label, 12), "label->B gap: {}", b - label);
}

#[test]
fn a_list_label_descent_sizes_its_line_where_the_target_counts_it() {
    use crate::quirks::ListLabelDescent;
    // The label is 20 pt and the text 10 pt: where the label's descent counts, the line goes
    // its 4 pt below the baseline, not the text's 2 pt, and the next line comes 2 pt lower,
    // also below a line that holds only the label.
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}">{}</w:numbering>"#,
        testing::LARGE_LABELS
    );
    let empty =
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr></w:p>"#;
    let gap = |body: &str, from: char, variant| {
        let list = testing::lay_out_with_numbering_as(body, &numbering, variant);
        find(&list, 'Y').2 - find(&list, from).2
    };
    let two_points = |more: i64| (more * DOT - 2 * Length::UNITS_PER_POINT).abs() <= DOT;
    for (body, from) in [
        (format!("{NUMBERED_X}{}", p("Y")), 'X'),
        (format!("{empty}{}", p("Y")), '1'),
    ] {
        let left = gap(&body, from, ListLabelDescent::LeftOutOfLine);
        let counted = gap(&body, from, ListLabelDescent::Counted);
        assert!(two_points(counted - left), "{from}: {left} {counted}");
    }
}

#[test]
fn a_list_label_alone_rises_with_the_spacing_where_the_target_scales_it() {
    use crate::quirks::LabelAloneRise;
    // The label is 20 pt, 16 pt of it above the baseline, and the mark 10 pt, 8 pt: where the
    // spacing scales the label's rise on a line that holds only the label, 1.5 lines put half
    // of its 8 pt more between the plain lines around it, and single spacing puts nothing.
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}">{}</w:numbering>"#,
        testing::LARGE_LABELS
    );
    let step = |line: u32, variant| {
        let empty = format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr></w:p>"#
        );
        let body = format!("{}{empty}{}", p("X"), p("Y"));
        let list = testing::lay_out_with_numbering_as(&body, &numbering, variant);
        find(&list, 'Y').2 - find(&list, 'X').2
    };
    for (line, more) in [(360, 4), (240, 0)] {
        let unscaled = step(line, LabelAloneRise::Unscaled);
        let scaled = step(line, LabelAloneRise::Scaled);
        let wanted = more * Length::UNITS_PER_POINT;
        assert!(
            ((scaled - unscaled) * DOT - wanted).abs() <= DOT,
            "{line}: {unscaled} {scaled}"
        );
    }
}

/// The x in units of the text after the label of a numbered paragraph with a left indent of
/// 720 and a hanging indent of 360 twips, with default tab stops every 708 twips.
fn text_after_label(indent_is_numbering_tab_stop: bool) -> i64 {
    let settings = Settings {
        default_tab_stop: Length::from_twips(708).unwrap(),
        indent_is_numbering_tab_stop,
        ..Settings::default()
    };
    let list = lay_out_numbered(NUMBERED_X, "", &settings);
    find(&list, 'X').1 - find(&list, '1').1
}

#[test]
fn a_list_label_tab_skips_the_indent_when_the_document_turns_that_off() {
    // The label starts at 360 twips and ends before 708, so the tab goes to the indent at 720,
    // or without it to the default stop at 708: 360 and 348 twips after the label's start.
    assert_eq!(text_after_label(true), 360 * Length::UNITS_PER_TWIP);
    assert_eq!(text_after_label(false), 348 * Length::UNITS_PER_TWIP);
}

#[test]
fn no_tab_hang_ind_suppresses_hanging_indent_tab_stop_below_mode_15() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::styles::CompatFlag;

    let body = r#"<w:p><w:pPr><w:ind w:left="1000" w:hanging="1000"/></w:pPr><w:r><w:t>C.</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>X</w:t></w:r></w:p>"#;
    let x_offset = |mode: CompatibilityMode, no_tab_hang_ind: CompatFlag| {
        let settings = Settings {
            default_tab_stop: Length::from_twips(720).unwrap(),
            mode_rules: ModeRules::of(mode),
            no_tab_hang_ind,
            ..Settings::default()
        };
        let list = lay_out_numbered(body, "", &settings);
        find(&list, 'X').1 - find(&list, 'C').1
    };
    let cases = [
        (CompatibilityMode::read(Some(11)), CompatFlag::Off, 1000),
        (CompatibilityMode::read(Some(11)), CompatFlag::On, 720),
        (CompatibilityMode::Mode14, CompatFlag::On, 720),
        (CompatibilityMode::Mode15, CompatFlag::On, 1000),
    ];
    for (mode, flag, want_twips) in cases {
        assert_eq!(
            x_offset(mode, flag),
            want_twips * Length::UNITS_PER_TWIP,
            "{mode:?} {flag:?}"
        );
    }
    // Also suppresses the hanging-indent tab stop on a list paragraph below mode 15 even without
    // `w:doNotUseIndentAsNumberingTabStop`.
    let list_settings = Settings {
        default_tab_stop: Length::from_twips(708).unwrap(),
        mode_rules: ModeRules::of(CompatibilityMode::read(Some(11))),
        no_tab_hang_ind: CompatFlag::On,
        ..Settings::default()
    };
    let list = lay_out_numbered(NUMBERED_X, "", &list_settings);
    assert_eq!(
        find(&list, 'X').1 - find(&list, '1').1,
        348 * Length::UNITS_PER_TWIP
    );
}

/// The x in twips of the first glyph of "a", "b" and "c" on three pages, with a left margin of
/// 1440 twips, a gutter of 432 and a right margin of 2304, and the first page numbered
/// `first`.
fn page_lefts(side_margins: SideMargins, first: u32) -> Vec<i64> {
    let settings = Settings {
        side_margins,
        ..Settings::default()
    };
    let next = |text: &str| {
        format!("<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
    };
    let body = format!(
        r#"{}{}{}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="2304" w:bottom="1440" w:left="1440" w:gutter="432"/><w:pgNumType w:start="{first}"/></w:sectPr>"#,
        p("a"),
        next("b"),
        next("c")
    );
    let list = lay_out_numbered(&body, "", &settings);
    ['a', 'b', 'c']
        .iter()
        .enumerate()
        .map(|(page, ch)| {
            let (on, x, _) = find(&list, *ch);
            assert_eq!(on, page);
            x / Length::UNITS_PER_TWIP
        })
        .collect()
}

#[test]
fn mirrors_the_side_margins_of_pages_with_even_numbers() {
    // Odd pages start at the left margin and the gutter, 1872 twips; even pages at the right
    // margin, 2304 twips.
    assert_eq!(page_lefts(SideMargins::Mirrored, 1), [1872, 2304, 1872]);
    assert_eq!(page_lefts(SideMargins::Mirrored, 2), [2304, 1872, 2304]);
    assert_eq!(page_lefts(SideMargins::Section, 2), [1872, 1872, 1872]);
    // Portrait book-fold omits the gutter without swapping side margins.
    assert_eq!(page_lefts(SideMargins::BookFold, 1), [1440, 1440, 1440]);
}

#[test]
fn swaps_landscape_side_margins_and_places_gutter_on_inside_under_book_fold() {
    let lefts = |side_margins: SideMargins| {
        let settings = Settings {
            side_margins,
            ..Settings::default()
        };
        let next = |text: &str| {
            format!("<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
        };
        let body = format!(
            r#"{}{}{}<w:sectPr><w:pgSz w:w="8419" w:h="11906" w:orient="landscape"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="720" w:gutter="360"/></w:sectPr>"#,
            p("a"),
            next("b"),
            next("c")
        );
        let list = lay_out_numbered(&body, "", &settings);
        ['a', 'b', 'c']
            .iter()
            .enumerate()
            .map(|(page, ch)| {
                let (on, x, _) = find(&list, *ch);
                assert_eq!(on, page);
                x / Length::UNITS_PER_TWIP
            })
            .collect::<Vec<_>>()
    };
    // BookFold: inside (right + gutter = 1800) on left of odd pages, outside (720) on even.
    assert_eq!(lefts(SideMargins::BookFold), [1800, 720, 1800]);
    // BookFoldReverse: outside (720) on left of odd pages, inside (1800) on even.
    assert_eq!(lefts(SideMargins::BookFoldReverse), [720, 1800, 720]);
    // Plain landscape section: left + gutter (1080) on every page.
    assert_eq!(lefts(SideMargins::Section), [1080, 1080, 1080]);
}

#[test]
fn flips_inside_and_outside_horizontal_frame_alignment_on_even_pages() {
    let frame = |align: &str, ch: &str| {
        format!(
            r#"<w:p><w:pPr><w:framePr w:w="1440" w:wrap="around" w:vAnchor="text" w:hAnchor="margin" w:xAlign="{align}" w:y="1"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
        )
    };
    let page_two = "<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>2</w:t></w:r></w:p>";
    let body = format!(
        "{}{}{}{}{}{}",
        p("1"),
        frame("outside", "A"),
        frame("inside", "B"),
        page_two,
        frame("outside", "C"),
        frame("inside", "D"),
    );
    // Letter page (12240 twips) with 1440-twip margins: left edge = 1440, right frame start = 9360.
    let list = lay_out(&body, NORMAL, None);
    let at = |ch: char| {
        let (page, x, _) = find(&list, ch);
        (page, x / Length::UNITS_PER_TWIP)
    };
    assert_eq!(at('A'), (0, 9360));
    assert_eq!(at('B'), (0, 1440));
    assert_eq!(at('C'), (1, 1440));
    assert_eq!(at('D'), (1, 9360));
}

#[test]
fn sizes_an_empty_paragraph_by_the_character_style_of_its_mark() {
    let styles = r#"<w:style w:type="character" w:styleId="Big"><w:rPr><w:sz w:val="40"/></w:rPr></w:style>"#;
    let body = format!(
        r#"<w:p><w:pPr><w:rPr><w:rStyle w:val="Big"/></w:rPr></w:pPr></w:p>{}"#,
        p("B")
    );
    // The empty line is 20 pt (400 twips) tall, so "B" starts 400 twips down.
    assert_eq!(find(&lay_out(&body, styles, None), 'B').2, base(1440 + 400));
}

#[test]
fn lines_text_up_at_positional_tabs_on_the_margins() {
    let ptab = |alignment: &str| {
        format!(r#"<w:ptab w:relativeTo="margin" w:alignment="{alignment}" w:leader="none"/>"#)
    };
    let body = format!(
        "<w:p><w:r><w:t>a</w:t>{}<w:t>c</w:t>{}<w:t>b</w:t></w:r></w:p>",
        ptab("center"),
        ptab("right")
    );
    let list = lay_out(&body, NORMAL, None);
    // The text column runs from 1440 to 10800 twips, and glyphs are 100 twips wide: "c" is
    // centered at 6120, and "b" ends at the right margin.
    assert_eq!(find(&list, 'c').1, 6070 * Length::UNITS_PER_TWIP);
    assert_eq!(find(&list, 'b').1, 10_700 * Length::UNITS_PER_TWIP);
}

#[test]
fn stacks_paragraphs_in_frames_that_lie_in_place() {
    let framed = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:framePr w:wrap="auto" w:vAnchor="margin" w:hAnchor="text" w:xAlign="left" w:yAlign="inline"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let list = lay_out(&format!("{}{}", framed("a"), framed("b")), NORMAL, None);
    // Lines of 200 twips from the top margin at 1440 twips, one below the other.
    assert_eq!(find(&list, 'a').2, base(1440));
    assert_eq!(find(&list, 'b').2, base(1640));
}

#[test]
fn stacks_neighbor_paragraphs_with_equal_frames_in_one_frame() {
    let framed = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:framePr w:w="2000" w:hAnchor="page" w:x="8000" w:yAlign="bottom"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let list = lay_out(&format!("{}{}", framed("a"), framed("b")), NORMAL, None);
    // One frame of two 200 twip lines, which ends at the bottom margin at 14400 twips, 8000
    // twips from the page's left edge on the device grid.
    let (page, x, y) = find(&list, 'a');
    assert_eq!((page, y), (0, base(14_000)));
    assert!((x - 8000 * Length::UNITS_PER_TWIP).abs() < DOT, "{x}");
    assert_eq!(find(&list, 'b').2, base(14_200));
}

#[test]
fn flows_text_beside_a_frame_that_it_wraps_around() {
    // A frame 2000 twips wide at the left margin and 1440 twips from the top of the page,
    // with text wrapping around it.
    let frame = r#"<w:p><w:pPr><w:framePr w:w="2000" w:wrap="around" w:hAnchor="page" w:vAnchor="page" w:x="1440" w:y="1440"/></w:pPr><w:r><w:t>f</w:t></w:r></w:p>"#;
    let list = lay_out(&format!("{frame}{}", p("q")), NORMAL, None);
    assert_eq!(find(&list, 'f').2, base(1440));
    // The line beside the frame starts at its right edge.
    let (_, x, y) = find(&list, 'q');
    assert_eq!(y, base(1440));
    assert!((x - 3440 * Length::UNITS_PER_TWIP).abs() < DOT, "{x}");
}

/// A paragraph of 80 words that anchors at its top a box 2 inches wide and half an inch high,
/// from 234 pt across the page, at the middle of the column, with the given wrap and no
/// distances.
fn beside_a_middle_box(wrap: &str) -> DisplayList {
    let words = vec!["zz"; 80].join(" ");
    let shape = AnchoredShape {
        across: ("page", 2_971_800),
        down: ("paragraph", 0),
        size: (1_828_800, 457_200),
        wrap,
        outline: None,
        text: None,
    };
    let body = format!(
        "<w:p><w:r>{}<w:t>{words}</w:t></w:r></w:p>",
        shape.drawing()
    );
    lay_out(&body, NORMAL, None)
}

/// The x of each glyph of the first line, left and right of the box of [`beside_a_middle_box`]:
/// how many lie left of it, how many right of it, and how many on it.
fn sides_of_the_first_line(list: &DisplayList) -> (usize, usize, usize) {
    let glyphs = find_all(list, 'z');
    let first = glyphs.iter().map(|g| g.2).min().unwrap();
    let point = Length::from_points(1).unwrap().units();
    let (left, right) = (234 * point, 378 * point);
    let line: Vec<i64> = glyphs
        .iter()
        .filter(|g| g.2 == first)
        .map(|g| g.1)
        .collect();
    (
        line.iter().filter(|&&x| x < left).count(),
        line.iter().filter(|&&x| x >= right).count(),
        line.iter().filter(|&&x| (left..right).contains(&x)).count(),
    )
}

#[test]
fn flows_a_line_on_the_sides_that_a_square_wrap_names() {
    let square = |sides: &str| {
        sides_of_the_first_line(&beside_a_middle_box(&format!(
            r#"<wp:wrapSquare wrapText="{sides}"/>"#
        )))
    };
    // Both sides: the line fills the piece left of the box, then goes on right of it.
    let (left, right, on) = square("bothSides");
    assert!(left > 0 && right > 0 && on == 0, "{left} {right} {on}");
    // The wider piece, of two equal ones the left one, and the named sides.
    assert!(matches!(square("largest"), (1.., 0, 0)));
    assert!(matches!(square("left"), (1.., 0, 0)));
    assert!(matches!(square("right"), (0, 1.., 0)));
}

#[test]
fn keeps_a_line_to_the_widest_piece_beside_a_polygon_that_is_not_its_bounds() {
    let tight = |points: &str| {
        sides_of_the_first_line(&beside_a_middle_box(&format!(
            r#"<wp:wrapTight wrapText="bothSides"><wp:wrapPolygon edited="0">{points}</wp:wrapPolygon></wp:wrapTight>"#
        )))
    };
    // A rectangle on the box's edges lets the line flow on both sides.
    let rectangle = r#"<wp:start x="0" y="0"/><wp:lineTo x="0" y="21600"/><wp:lineTo x="21600" y="21600"/><wp:lineTo x="21600" y="0"/><wp:lineTo x="0" y="0"/>"#;
    let (left, right, on) = tight(rectangle);
    assert!(left > 0 && right > 0 && on == 0, "{left} {right} {on}");
    // Beside a triangle with the same bounds, the line takes the right one of the two equal
    // pieces.
    let triangle = r#"<wp:start x="10800" y="0"/><wp:lineTo x="0" y="21600"/><wp:lineTo x="21600" y="21600"/><wp:lineTo x="10800" y="0"/>"#;
    assert!(matches!(tight(triangle), (0, 1.., 0)));
}

#[test]
fn flows_a_line_on_both_sides_of_a_centered_frame_or_floating_table() {
    // An object 2000 twips wide at the middle of the page, from about 5120 to 7120 twips, and
    // a paragraph that flows around it: its first line holds words on both sides and none on
    // it.
    let words = p(&vec!["qq"; 60].join(" "));
    let frame = r#"<w:p><w:pPr><w:framePr w:w="2000" w:wrap="around" w:hAnchor="page" w:vAnchor="page" w:x="5120" w:y="1440"/></w:pPr><w:r><w:t>f</w:t></w:r></w:p>"#;
    let floating = table(
        r#"<w:tblpPr w:horzAnchor="page" w:tblpX="5120" w:vertAnchor="page" w:tblpY="1440"/><w:tblW w:w="2000" w:type="dxa"/>"#,
        &[2000],
        &[("", &[&p("f")])],
    );
    for object in [frame.to_owned(), floating] {
        let list = lay_out(&format!("{object}{words}"), NORMAL, None);
        let glyphs = find_all(&list, 'q');
        let first = glyphs.iter().map(|g| g.2).min().unwrap();
        let line: Vec<i64> = glyphs
            .iter()
            .filter(|g| g.2 == first)
            .map(|g| g.1)
            .collect();
        let twips = |t: i64| t * Length::UNITS_PER_TWIP;
        // The table's cell margins move its edges by a tenth of an inch at most.
        assert!(line.iter().any(|&x| x < twips(5000)), "{object}");
        assert!(line.iter().any(|&x| x > twips(7000)), "{object}");
        assert!(
            !line
                .iter()
                .any(|&x| (twips(5200)..twips(6900)).contains(&x)),
            "{object}"
        );
    }
}

#[test]
fn an_empty_paragraph_with_a_hidden_mark_takes_no_room() {
    let styles =
        r#"<w:style w:type="character" w:styleId="Hidden"><w:rPr><w:vanish/></w:rPr></w:style>"#;
    let empty = |mark: &str| format!("<w:p><w:pPr><w:rPr>{mark}</w:rPr></w:pPr></w:p>");
    // Hidden by the mark's character style and by the mark itself; the third mark turns its
    // style's hiding off again, so that paragraph keeps its line.
    let body = [
        p("A"),
        empty(r#"<w:rStyle w:val="Hidden"/>"#),
        empty("<w:vanish/>"),
        empty(r#"<w:rStyle w:val="Hidden"/><w:vanish w:val="0"/>"#),
        p("B"),
    ]
    .concat();
    let shown = [p("A"), empty(""), p("B")].concat();
    let b = |body: &str| find(&lay_out(body, styles, None), 'B');
    assert_eq!(b(&body), b(&shown));
    // In a table cell, the last paragraph ends the cell and keeps its line.
    let cell = |last: &str| table("", &[2000], &[("", &[&format!("{}{last}", p("A"))])]);
    let after = |last: &str| {
        find(
            &lay_out(&format!("{}{}", cell(last), p("B")), styles, None),
            'B',
        )
    };
    assert_eq!(after(&empty("<w:vanish/>")), after(&empty("")));
}

#[test]
fn an_empty_paragraph_after_a_hidden_mark_joins_the_paragraph_before_it() {
    // "A" has a hidden mark and 400 twips of space after it; the paragraph after it holds only
    // a space and has 100 twips after it. Joined, they take one line, which the second one's
    // space after follows, as after a paragraph "A" with 100 twips after it.
    let hidden = r#"<w:p><w:pPr><w:spacing w:after="400"/><w:rPr><w:vanish/></w:rPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#;
    let blank = r#"<w:p><w:pPr><w:spacing w:after="100"/></w:pPr><w:r><w:t xml:space="preserve"> </w:t></w:r></w:p>"#;
    let shown = r#"<w:p><w:pPr><w:spacing w:after="100"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#;
    let b = |body: &str| find(&lay_out(body, NORMAL, None), 'B');
    assert_eq!(
        b(&[hidden, blank, &p("B")].concat()),
        b(&[shown, &p("B")].concat())
    );
    // Without the hidden mark, the paragraph of a space keeps its own line.
    let visible = hidden.replace("<w:vanish/>", "");
    assert!(b(&[&visible, blank, &p("B")].concat()).2 > b(&[shown, &p("B")].concat()).2);

    // Intermediate empty or hidden-only paragraphs whose marks are hidden do not break the join.
    let mid_empty = r#"<w:p><w:pPr><w:spacing w:before="240" w:after="480"/><w:rPr><w:vanish/></w:rPr></w:pPr></w:p>"#;
    let mid_hidden = r"<w:p><w:pPr><w:rPr><w:vanish/></w:rPr></w:pPr><w:r><w:rPr><w:vanish/></w:rPr><w:t>H</w:t></w:r></w:p>";
    assert_eq!(
        b(&[hidden, mid_empty, mid_hidden, blank, &p("B")].concat()),
        b(&[shown, &p("B")].concat())
    );
    // When the lead's mark is visible, intermediate empty hidden paragraphs still do not cause a join.
    assert!(b(&[&visible, mid_empty, blank, &p("B")].concat()).2 > b(&[shown, &p("B")].concat()).2);
}

#[test]
fn a_header_whose_last_paragraph_hides_its_mark_ends_without_its_space_after_on_a_target_that_asks()
{
    use crate::quirks::HiddenHeaderFooterEnd;
    // A header of four lines of 200 twips from the 720 twip header distance ends at 1520
    // twips, below the 1440 twip top margin, and its 400 twips of space after take the body
    // down to 1920. A target that drops the space after of a last paragraph with a hidden
    // mark starts the body at 1520; a mark that shows keeps it on every target.
    let header = |mark: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:after="400"/><w:rPr>{mark}</w:rPr></w:pPr><w:r><w:t>h</w:t><w:br/><w:t>i</w:t><w:br/><w:t>j</w:t><w:br/><w:t>k</w:t></w:r></w:p>"#
        )
    };
    for (end, hidden) in [
        (HiddenHeaderFooterEnd::KeepsSpaceAfter, 1920),
        (HiddenHeaderFooterEnd::DropsSpaceAfter, 1520),
    ] {
        let target = testing::on_base_with(|p| p.with_variant(end));
        let body_top = |mark: &str| {
            let header = header(mark);
            let pass = testing::pass_with(
                &p("b"),
                (NORMAL, None),
                Some(&header),
                Numbering::default(),
                target,
            );
            find(&pass.list, 'b').2
        };
        assert_eq!(body_top("<w:vanish/>"), base(hidden), "{end:?}");
        assert_eq!(body_top(""), base(1920), "{end:?}");
    }
}

#[test]
fn a_page_break_at_the_end_of_the_document_starts_no_page() {
    let last = r#"<w:p><w:r><w:t>a</w:t><w:br w:type="page"/></w:r></w:p>"#;
    assert_eq!(lay_out(last, NORMAL, None).pages().len(), 1);
    // An empty paragraph after the break goes onto the next page, which then stays.
    let then_empty = format!("{last}<w:p/>");
    assert_eq!(lay_out(&then_empty, NORMAL, None).pages().len(), 2);
}

#[test]
fn draws_a_check_box_field_as_a_square_as_wide_as_its_line() {
    let check_box = |check_box: &str| {
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:checkBox>{check_box}</w:checkBox></w:ffData></w:fldChar></w:r><w:r><w:instrText xml:space="preserve"> FORMCHECKBOX </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>Y</w:t></w:r></w:p>"#
        )
    };
    let bars = |list: &DisplayList| {
        let mut sizes: Vec<(i64, i64)> = testing::rects(list, 0)
            .into_iter()
            .map(|(_, _, width, height)| (width, height))
            .collect();
        sizes.sort_unstable();
        sizes
    };
    let point = Length::from_points(1).unwrap().units();
    let plain = lay_out(&p("Y"), "", None);
    let auto = lay_out(&check_box("<w:sizeAuto/>"), "", None);
    // The fake font's single line at 10 pt is 10 pt, which is the box's advance.
    assert_eq!(find(&auto, 'Y').1 - find(&plain, 'Y').1, 10 * point);
    // The line rounds to 42 device dots, so the side between the middles of the strokes of
    // 3 units is 33 units: bars of 36 by 3 units across and 3 by 30 units down.
    assert_eq!(bars(&auto), [(3, 30), (3, 30), (36, 3), (36, 3)]);
    // A box of its own size takes the line of that size: 20 pt, 83 device dots.
    let sized = lay_out(&check_box(r#"<w:size w:val="40"/>"#), "", None);
    assert_eq!(find(&sized, 'Y').1 - find(&plain, 'Y').1, 20 * point);
    assert_eq!(bars(&sized), [(3, 71), (3, 71), (77, 3), (77, 3)]);
}

/// The rectangles that a list's first page draws, as the left edge, the width and the height of
/// each, in units: each filled rectangle as it stands, and each rectangle of a group of middle
/// lines of strokes (`GroupPlaces::MiddleLines`) grown by half the group's stroke width on every
/// side, to the outer edges of its strokes.
fn drawn_rects(list: &DisplayList) -> Vec<(i64, i64, i64)> {
    use f_office_paint::{GroupPlaces, Item};
    let mut rects = Vec::new();
    for item in list.pages()[0].items() {
        match item {
            Item::Rect(r) => rects.push((r.x.units(), r.width.units(), r.height.units())),
            Item::Group(group) => {
                let GroupPlaces::MiddleLines { width } = group.places else {
                    continue;
                };
                let half = width.units() / 2;
                rects.extend(group.items.iter().filter_map(|item| match item {
                    Item::Rect(r) => Some((
                        r.x.units() - half,
                        r.width.units() + width.units(),
                        r.height.units() + width.units(),
                    )),
                    _ => None,
                }));
            }
            _ => {}
        }
    }
    rects
}

/// The widths and heights of the rectangles of a list's first page, in units, in order.
fn rect_sizes(list: &DisplayList) -> Vec<(i64, i64)> {
    let mut sizes: Vec<(i64, i64)> = drawn_rects(list)
        .into_iter()
        .map(|(_, width, height)| (width, height))
        .collect();
    sizes.sort_unstable();
    sizes
}

/// The widths and heights of the rectangles of a check box square on a target's `device` with
/// its `quirks`, in units, in order, for a field that starts in a run of 10 pt and whose code
/// run sets 20 pt, in the fake font, whose single line is its size: four bars where the target
/// fills them, and one square to the outer edges of its strokes where the target strokes the
/// square's middle lines.
fn check_box_rects(
    device: &crate::grid::Device,
    quirks: &crate::quirks::Quirks,
) -> Vec<(i64, i64)> {
    use crate::quirks::{CheckBoxSide, CheckBoxStrokes, ComputedFieldFormat};
    let point = Length::from_points(1).unwrap();
    let cell = device.snap(match quirks.computed_field_format {
        ComputedFieldFormat::CodeRun => point * 20,
        ComputedFieldFormat::ResultRun => point * 10,
    });
    // Strokes of 0.72 pt to the nearest dot, and the side between their middles.
    let stroke = device.snap(Length::from_units(point.units() * 72 / 100));
    let side = match quirks.check_box_side {
        CheckBoxSide::ThreeStrokes => cell - stroke * 3,
        CheckBoxSide::ThreeStrokesAndDot => cell - stroke * 3 - device.dots(1),
    };
    let (across, down) = ((side + stroke).units(), (side - stroke).units());
    let stroke = stroke.units();
    match quirks.check_box_strokes {
        CheckBoxStrokes::Outlines => vec![
            (stroke, down),
            (stroke, down),
            (across, stroke),
            (across, stroke),
        ],
        CheckBoxStrokes::MiddleLines => vec![(across, across)],
    }
}

#[test]
fn draws_a_check_box_with_the_stroke_side_and_sizing_run_of_each_target() {
    use crate::quirks::{CheckBoxSide, CheckBoxStrokes, ComputedFieldFormat};
    // The field starts in a run of 10 pt, and the run of its code sets 20 pt.
    let body = concat!(
        r#"<w:p><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:fldChar w:fldCharType="begin"><w:ffData><w:checkBox><w:sizeAuto/></w:checkBox></w:ffData></w:fldChar></w:r>"#,
        r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:instrText xml:space="preserve"> FORMCHECKBOX </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>Y</w:t></w:r></w:p>"#
    );
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let bytes = crate::tests::package(body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let (mut sides, mut formats, mut strokes) = (Vec::new(), Vec::new(), Vec::new());
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let options = crate::Options {
            configuration: target.configuration(),
            overrides: target.overrides(),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        let expected = check_box_rects(&profile.device(), &profile.quirks());
        assert_eq!(rect_sizes(&list), expected, "{target}");
        sides.push(profile.quirks().check_box_side);
        formats.push(profile.quirks().computed_field_format);
        strokes.push(profile.quirks().check_box_strokes);
    }
    assert_holds_each(
        &strokes,
        &[CheckBoxStrokes::Outlines, CheckBoxStrokes::MiddleLines],
    );
    assert_holds_each(
        &sides,
        &[CheckBoxSide::ThreeStrokes, CheckBoxSide::ThreeStrokesAndDot],
    );
    assert_holds_each(
        &formats,
        &[ComputedFieldFormat::CodeRun, ComputedFieldFormat::ResultRun],
    );
}

/// Asserts that the values that the targets `held` hold each of `variants`, so that a test that
/// runs on every target covers every variant.
fn assert_holds_each<T: PartialEq + std::fmt::Debug>(held: &[T], variants: &[T]) {
    for variant in variants {
        assert!(held.contains(variant), "no target holds {variant:?}");
    }
}

#[test]
fn draws_a_check_box_of_a_right_to_left_paragraph_where_each_target_puts_it() {
    use crate::quirks::{CheckBoxSide, RightToLeftCheckBoxPlace};
    // A right-to-left paragraph that holds only a check box of 10 pt, whose runs are right to
    // left.
    let rpr = r#"<w:rPr><w:rtl/><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr>"#;
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r>{rpr}<w:fldChar w:fldCharType="begin"><w:ffData><w:checkBox><w:sizeAuto/></w:checkBox></w:ffData></w:fldChar></w:r>"#,
            r#"<w:r>{rpr}<w:instrText xml:space="preserve"> FORMCHECKBOX </w:instrText></w:r>"#,
            r#"<w:r>{rpr}<w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        ),
        rpr = rpr
    );
    // Letter paper with margins of 1 inch: the line ends at 540 pt.
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let point = Length::from_points(1).unwrap();
    let line_end = point * 540;
    let mut places = Vec::new();
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let (device, quirks) = (profile.device(), profile.quirks());
        let options = crate::Options {
            configuration: target.configuration(),
            overrides: target.overrides(),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        // The fake font's single line is its size, which is the box's cell.
        let cell = device.snap(point * 10);
        let stroke = device.snap(Length::from_units(point.units() * 72 / 100));
        let side = match quirks.check_box_side {
            CheckBoxSide::ThreeStrokes => cell - stroke * 3,
            CheckBoxSide::ThreeStrokesAndDot => cell - stroke * 3 - device.dots(1),
        };
        let left = drawn_rects(&list)
            .into_iter()
            .map(|(x, _, _)| Length::from_units(x))
            .min()
            .unwrap();
        match quirks.right_to_left_check_box_place {
            // The square stands in its room, which ends at the line's end.
            RightToLeftCheckBoxPlace::InRoom => {
                assert!(left + side + stroke <= line_end, "{target}");
            }
            // The square starts right of the room's right end, the line's end.
            RightToLeftCheckBoxPlace::PastRoom => assert!(left > line_end, "{target}"),
        }
        places.push(quirks.right_to_left_check_box_place);
    }
    assert!(places.contains(&RightToLeftCheckBoxPlace::InRoom));
    assert!(places.contains(&RightToLeftCheckBoxPlace::PastRoom));
}

#[test]
fn counts_check_box_widths_at_center_right_and_decimal_tab_stops() {
    let cb = concat!(
        r#"<w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:checkBox><w:sizeAuto/></w:checkBox></w:ffData></w:fldChar></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> FORMCHECKBOX </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    );
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;
    let lay_out_win = |body: &str| {
        let bytes = crate::tests::package(body, "", page);
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let options = crate::Options {
            configuration: crate::Configuration::of(crate::Target::default()),
            ..crate::Options::default()
        };
        crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value
    };
    let para = |kind: &str, pos: u32, runs: &str| {
        format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="{kind}" w:pos="{pos}"/></w:tabs></w:pPr><w:r><w:tab/></w:r>{runs}</w:p>"#
        )
    };
    let text = |s: &str| format!(r#"<w:r><w:t xml:space="preserve">{s}</w:t></w:r>"#);
    // Center and right tabs: `cb + "AB"` and `"AB" + cb` span the same whole-dot width, so
    // `"A"` after `cb` sits `cb`'s snapped cell width right of `"A"` before `cb`.
    let win = crate::profile::Profile::of(crate::Target::default())
        .unwrap()
        .device();
    let cb_dots = win.snap(Length::from_points(10).unwrap()).units();
    for (kind, pos) in [("center", 4000), ("right", 6000)] {
        let before = lay_out_win(&para(kind, pos, &format!("{cb}{}", text("AB"))));
        let after = lay_out_win(&para(kind, pos, &format!("{}{cb}", text("AB"))));
        let plain = lay_out_win(&para(kind, pos, &text("AB")));
        assert!(
            find(&after, 'A').1 < find(&plain, 'A').1,
            "{kind} shifts left for trailing box"
        );
        assert_eq!(
            find(&before, 'A').1 - find(&after, 'A').1,
            cb_dots,
            "{kind} matches box step"
        );
    }
    // Center tab with a check box between glyphs: `"A"` and `"B"` stay separated by `"A"` + box.
    let middle = lay_out_win(&para(
        "center",
        4000,
        &format!("{}{cb}{}", text("A"), text("B")),
    ));
    let glyph_step = find(&lay_out_win(&para("left", 4000, &text("AB"))), 'B').1
        - find(&lay_out_win(&para("left", 4000, &text("AB"))), 'A').1;
    assert_eq!(
        find(&middle, 'B').1 - find(&middle, 'A').1,
        glyph_step + cb_dots
    );
    // Decimal tab: a leading check box shifts `"1"` left by the box width so `'.'` stays at the stop.
    let dec_box = lay_out_win(&para("decimal", 4000, &format!("{cb}{}", text("1.2"))));
    let dec_plain = lay_out_win(&para("decimal", 4000, &text("1.2")));
    assert_eq!(find(&dec_box, '.').1, find(&dec_plain, '.').1);
}

#[test]
fn ends_the_underline_of_a_run_at_a_tab_of_another_run() {
    let underlined = r#"<w:rPr><w:u w:val="single"/></w:rPr>"#;
    let body = format!(
        r"<w:p><w:r>{underlined}<w:t>ab</w:t></w:r><w:r><w:tab/></w:r><w:r>{underlined}<w:t>cd</w:t></w:r></w:p>"
    );
    let lines = |body: &str| {
        let list = lay_out(body, "", None);
        let mut widths: Vec<i64> = testing::rects(&list, 0)
            .into_iter()
            .map(|(_, _, width, _)| width)
            .collect();
        widths.sort_unstable();
        widths
    };
    // Two lines, one under each text, and none under the tab between them.
    let split = lines(&body);
    assert_eq!(split.len(), 2, "{split:?}");
    // An underlined tab merges with the two underlined runs into one continuous underline.
    let joined = lines(&body.replace(
        "<w:r><w:tab/></w:r>",
        &format!("<w:r>{underlined}<w:tab/></w:r>"),
    ));
    assert_eq!(joined.len(), 1, "{joined:?}");
    assert!(joined[0] > split.iter().sum::<i64>());
}

#[test]
fn draws_a_list_label_without_the_underline_of_its_paragraph_mark() {
    use crate::ns::W;
    // An underlined mark underlines the text after the label but not the label, and a level
    // whose own run properties underline it does underline the label.
    let numbering = |level_rpr: &str| {
        format!(
            r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:suff w:val="space"/>{level_rpr}</w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
        )
    };
    let body = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:rPr><w:u w:val="single"/></w:rPr></w:pPr><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>Name</w:t></w:r></w:p>"#;
    // Where the underline starts, and the device dot nearest to where the text starts.
    let starts = |level_rpr: &str| {
        let list = testing::lay_out_with_numbering(body, &numbering(level_rpr));
        let line = testing::rects(&list, 0).iter().map(|r| r.0).min().unwrap();
        (line, f_office_units::div_round(find(&list, 'N').1, DOT))
    };
    let (line, text) = starts("");
    assert_eq!(line, text);
    let (line, text) = starts(r#"<w:rPr><w:u w:val="single"/></w:rPr>"#);
    assert!(line < text, "{line} {text}");
}

#[test]
fn draws_a_list_label_without_pair_kerning() {
    use crate::ns::W;
    // Pair kerning from either the paragraph mark or the numbering level's own run properties
    // never kerns the list label, while the body run on the same line still kerns.
    let numbering = |level_rpr: &str| {
        format!(
            r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="VA%1."/><w:suff w:val="space"/>{level_rpr}</w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
        )
    };
    let measure = |kern_xml: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:rPr>{kern_xml}</w:rPr></w:pPr><w:r><w:rPr>{kern_xml}</w:rPr><w:t>VA</w:t></w:r></w:p>"#
        );
        let level_rpr = if kern_xml.is_empty() {
            String::new()
        } else {
            format!("<w:rPr>{kern_xml}</w:rPr>")
        };
        let list = testing::lay_out_with_numbering(&body, &numbering(&level_rpr));
        let vs = find_all(&list, 'V');
        let a_s = find_all(&list, 'A');
        assert_eq!((vs.len(), a_s.len()), (2, 2));
        (a_s[0].1 - vs[0].1, a_s[1].1 - vs[1].1)
    };
    let (plain_label, plain_body) = measure("");
    let (kerned_label, kerned_body) = measure(r#"<w:kern w:val="2"/>"#);
    assert_eq!(kerned_label, plain_label);
    assert!(kerned_body < plain_body, "{kerned_body} < {plain_body}");
}

fn empty_label_numbering(num_fmt: &str, level_pprs: &[&str]) -> String {
    use std::fmt::Write as _;
    let mut xml = format!(r#"<w:numbering xmlns:w="{W}">"#);
    for (idx, ppr) in level_pprs.iter().enumerate() {
        let ppr_xml = if ppr.is_empty() {
            String::new()
        } else {
            format!("<w:pPr>{ppr}</w:pPr>")
        };
        let _ = write!(
            xml,
            r#"<w:abstractNum w:abstractNumId="{idx}"><w:lvl w:ilvl="0"><w:numFmt w:val="{num_fmt}"/><w:lvlText w:val=""/><w:suff w:val="tab"/>{ppr_xml}</w:lvl></w:abstractNum>"#
        );
    }
    for idx in 0..level_pprs.len() {
        let id = idx + 1;
        let _ = write!(
            xml,
            r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{idx}"/></w:num>"#
        );
    }
    xml.push_str("</w:numbering>");
    xml
}

#[test]
fn empty_list_label_tab_requires_first_line_indent() {
    let numbering = empty_label_numbering(
        "decimal",
        &[
            "",
            r#"<w:ind w:left="720" w:hanging="360"/>"#,
            r#"<w:ind w:left="720"/>"#,
        ],
    );
    let body = concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>C</w:t></w:r></w:p>"#,
    );
    let list = testing::lay_out_with_numbering(body, &numbering);
    let ax = find(&list, 'A').1;
    let bx = find(&list, 'B').1;
    let cx = find(&list, 'C').1;
    // A has left=0 hanging=0 (no tab jump); B (left=720 hanging=360) tabs to left=720;
    // C (left=720 hanging=0) stays at left=720 without jumping another 36 pt.
    assert_eq!(bx - ax, 720 * Length::UNITS_PER_TWIP);
    assert_eq!(cx, bx);
}

#[test]
fn empty_list_label_tab_emits_below_mode_15_when_indent_numbering_tab_is_disabled() {
    use crate::mode::{CompatibilityMode, ModeRules};
    use crate::styles::CompatFlag;
    use std::fmt::Write as _;

    let numbering = empty_label_numbering(
        "none",
        &[
            r#"<w:tabs><w:tab w:val="num" w:pos="360"/></w:tabs>"#,
            "",
            r#"<w:tabs><w:tab w:val="num" w:pos="0"/></w:tabs>"#,
        ],
    );
    let body = [(1, 'A'), (2, 'B'), (3, 'C')].into_iter().fold(
        String::from(r"<w:p><w:r><w:t>O</w:t></w:r></w:p>"),
        |mut acc, (id, ch)| {
            let _ = write!(
                acc,
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{id}"/></w:numPr></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
            );
            acc
        },
    );
    let offsets = |mode: CompatibilityMode, indent_tab: bool, no_hang: CompatFlag| {
        let settings = Settings {
            default_tab_stop: Length::from_twips(720).unwrap(),
            mode_rules: ModeRules::of(mode),
            indent_is_numbering_tab_stop: indent_tab,
            no_tab_hang_ind: no_hang,
            ..Settings::default()
        };
        let list = lay_out_with_numbering_settings(
            &body,
            &numbering,
            &settings,
            ("", ListLevelReading::AsWritten),
        );
        let origin = find(&list, 'O').1;
        (
            find(&list, 'A').1 - origin,
            find(&list, 'B').1 - origin,
            find(&list, 'C').1 - origin,
        )
    };
    let u = Length::UNITS_PER_TWIP;
    for mode in [CompatibilityMode::read(Some(11)), CompatibilityMode::Mode14] {
        assert_eq!(offsets(mode, false, CompatFlag::Off), (360 * u, 720 * u, 0));
        assert_eq!(offsets(mode, true, CompatFlag::On), (360 * u, 720 * u, 0));
        assert_eq!(offsets(mode, true, CompatFlag::Off), (0, 0, 0));
    }
    assert_eq!(
        offsets(CompatibilityMode::Mode15, false, CompatFlag::Off),
        (0, 0, 0)
    );
    assert_eq!(
        offsets(CompatibilityMode::Mode15, true, CompatFlag::On),
        (0, 0, 0)
    );
}

#[test]
fn fills_a_shaded_paragraph_out_to_its_side_borders() {
    let shaded = |borders: &str| {
        format!(
            r#"<w:p><w:pPr>{borders}<w:shd w:val="clear" w:color="auto" w:fill="306785"/></w:pPr><w:r><w:t>Name</w:t></w:r></w:p>"#
        )
    };
    // The fill is the widest rectangle of the page, in device dots.
    let fill_width = |body: &str| {
        let list = lay_out(body, "", None);
        testing::rects(&list, 0).iter().map(|r| r.2).max().unwrap()
    };
    let plain = fill_width(&shaded(""));
    let side = r#"w:val="single" w:sz="4" w:space="6" w:color="000000""#;
    let boxed = fill_width(&shaded(&format!(
        r"<w:pBdr><w:left {side}/><w:right {side}/></w:pBdr>"
    )));
    // 6 pt of space at each side is 25 device dots.
    assert!(boxed >= plain + 2 * 25, "{plain} {boxed}");
}

#[test]
fn a_shaded_body_paragraph_fills_out_to_the_reach_of_its_border_lines() {
    let shaded = r#"<w:p><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="306785"/><w:ind w:left="723" w:right="1442"/></w:pPr><w:r><w:t>Name</w:t></w:r></w:p>"#;
    // The fill's left end and the first glyph's dot, in device dots.
    let ends = |body: &str| {
        let list = lay_out(body, "", None);
        let fill = testing::rects(&list, 0)
            .into_iter()
            .max_by_key(|r| r.2)
            .unwrap();
        (fill.0, f_office_units::div_round(find(&list, 'N').1, DOT))
    };
    // 1.5 pt, rounded down to whole device dots of 0.24 pt, is 6 units.
    let (fill, text) = ends(shaded);
    assert_eq!(fill, text - 6);
    // In a table cell with room inside its margins/indents, the fill also reaches 6 dots past
    // the indent.
    let cell = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/></w:tcPr>{shaded}</w:tc></w:tr></w:tbl><w:p/>"#
    );
    let (fill, text) = ends(&cell);
    assert_eq!(fill, text - 6);
}

#[test]
fn a_shaded_cell_paragraph_clamps_to_cell_inner_edges_and_spaced_boxes() {
    let shaded_zero = r#"<w:p><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="306785"/></w:pPr><w:r><w:t>X</w:t></w:r></w:p>"#;
    let shaded_neg = r#"<w:p><w:pPr><w:ind w:left="-200" w:right="-200"/><w:shd w:val="clear" w:color="auto" w:fill="306785"/></w:pPr><w:r><w:t>X</w:t></w:r></w:p>"#;
    let fill_color = f_office_paint::Rgb {
        r: 48,
        g: 103,
        b: 133,
    };
    let find_fill = |body: &str| {
        let list = lay_out(body, "", None);
        let mut found = None;
        for item in list.pages()[0].items() {
            match item {
                f_office_paint::Item::Rect(r) if r.color == fill_color => {
                    found = Some((r.x.units(), (r.x + r.width).units()));
                }
                f_office_paint::Item::Group(g) => {
                    for inner in &g.items {
                        if let f_office_paint::Item::Rect(r) = inner
                            && r.color == fill_color
                        {
                            found = Some((r.x.units(), (r.x + r.width).units()));
                        }
                    }
                }
                _ => {}
            }
        }
        found.expect("shaded paragraph rect")
    };
    // Borderless cell with 0 margins: fill stops at cell grid edges (left=72 pt, right=252 pt).
    let zero_mar = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="3600" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>
           <w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid>
           <w:tr><w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/>
           <w:tcMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tcMar>
           </w:tcPr>{shaded_zero}</w:tc></w:tr></w:tbl><w:p/>"#
    );
    let (l0, r0) = find_fill(&zero_mar);
    let col_left = Length::from_points(72).unwrap().units();
    let col_right = Length::from_points(252).unwrap().units();
    assert!(
        (l0 - col_left).abs() <= DOT,
        "left clamped: {l0} vs {col_left}"
    );
    assert!(
        (r0 - col_right).abs() <= DOT,
        "right clamped: {r0} vs {col_right}"
    );

    // Negative indent (-200 twips) in a cell with 108-twip margins still clamps to the cell's
    // 180 pt grid width rather than extending past the cell edges (the table shifts left by its
    // 108-twip cell margin so the cell text aligns with the page margin).
    let neg_ind = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="3600" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>
           <w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid>
           <w:tr><w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/>
           <w:tcMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tcMar>
           </w:tcPr>{shaded_neg}</w:tc></w:tr></w:tbl><w:p/>"#
    );
    let (ln, rn) = find_fill(&neg_ind);
    // The cell's left edge lies 22.5 dots left of the margin's dot, on half a dot, which
    // `LeftTableHalves::AwayFromEdge` rounds to the dot below, so the fill is one dot wider than
    // in the cell at the margin; a fill that the cell did not clamp would be wider by the 92
    // twips of the indent past the cell's margin.
    assert_eq!(rn - ln, r0 - l0 + DOT);

    // Spaced table (tblCellSpacing=80, single sz=12 borders): negative indent clamps inside spaced box.
    let spaced = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="3600" w:type="dxa"/><w:tblLayout w:type="fixed"/>
           <w:tblCellSpacing w:w="80" w:type="dxa"/>
           <w:tblBorders>
             <w:top w:val="single" w:sz="12" w:color="404040"/>
             <w:left w:val="single" w:sz="12" w:color="404040"/>
             <w:bottom w:val="single" w:sz="12" w:color="404040"/>
             <w:right w:val="single" w:sz="12" w:color="404040"/>
           </w:tblBorders></w:tblPr>
           <w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid>
           <w:tr><w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/>
           <w:tcMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tcMar>
           </w:tcPr>{shaded_neg}</w:tc></w:tr></w:tbl><w:p/>"#
    );
    let (ls, rs) = find_fill(&spaced);
    // Clamped inside the spaced cell box: 2 * (2 * 4 pt spacing + 1.5 pt border) ≈ 19 pt narrower
    // than the unspaced 180 pt cell despite -200 twip negative indents on both sides.
    assert!(
        rs - ls < (r0 - l0) - Length::from_points(15).unwrap().units(),
        "spaced fill width {} should be clamped inside spaced box (< {} - 15 pt)",
        rs - ls,
        r0 - l0
    );
}

#[test]
fn a_right_to_left_paragraph_counts_its_fill_ends_from_the_column_right_edge() {
    // A left-to-right paragraph indented 723 and 1,442 twips, a right-to-left one with the
    // same indents on the same sides of the page (in it, `w:left` indents the right side), and
    // a right-to-left one without indents.
    let shaded = |bidi: &str, ind: &str| {
        format!(
            r#"<w:p><w:pPr>{bidi}<w:shd w:val="clear" w:color="auto" w:fill="306785"/><w:ind {ind}/></w:pPr><w:r><w:t>ab</w:t></w:r></w:p>"#
        )
    };
    let body = shaded("", r#"w:left="723" w:right="1442""#)
        + &shaded("<w:bidi/>", r#"w:left="1442" w:right="723""#)
        + &shaded("<w:bidi/>", r#"w:left="0""#);
    // The fills' left and right ends in the order of the paragraphs, on a page of `width`
    // twips with a left margin of `left`, for each target, with its device, the dot by which
    // a right-to-left line's glyphs lie right of their steps (one where the glyphs take the
    // edge steps) and the column's right edge in half-EMUs.
    let fills = |width: i64, left: i64| {
        let page = format!(
            r#"<w:pgSz w:w="{width}" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="{left}" w:header="720" w:footer="720" w:gutter="0"/>"#
        );
        let bytes = crate::tests::package(&body, "", &page);
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        crate::profile::testing::Machine::all()
            .map(|target| {
                let device = target.profile().unwrap().device();
                let options = crate::Options {
                    configuration: target.configuration(),
                    overrides: target.overrides(),
                    ..crate::Options::default()
                };
                let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
                    .unwrap()
                    .value;
                let ends: Vec<(i64, i64)> = list.pages()[0]
                    .items()
                    .iter()
                    .filter_map(|item| match item {
                        f_office_paint::Item::Rect(r) => {
                            Some((r.x.units(), r.x.units() + r.width.units()))
                        }
                        f_office_paint::Item::Glyphs(_)
                        | f_office_paint::Item::Path(_)
                        | f_office_paint::Item::Gradient(_)
                        | f_office_paint::Item::Tiling(_)
                        | f_office_paint::Item::Image(_)
                        | f_office_paint::Item::Group(_) => None,
                    })
                    .collect();
                assert_eq!(ends.len(), 3, "{target} {ends:?}");
                let steps = matches!(device.advances(), crate::grid::Advances::RightEdge { .. });
                let dot = if steps { device.dots(1).units() } else { 0 };
                let edge = Length::from_twips(width - 1440).unwrap().units();
                (target, device, dot, edge, ends)
            })
            .collect::<Vec<_>>()
    };
    // On a page of 8.5 inches with margins of one inch, both edges of the column lie on dots
    // of every device. There the right-to-left ends mirror the left-to-right ones, and lie one
    // dot further right where the glyphs take the edge steps, as the glyphs of a right-to-left
    // line do. The paragraph without indents gives the reach past the right edge.
    let (mut reaches, mut stepped) = (Vec::new(), false);
    for (target, _, dot, edge, ends) in fills(12240, 1440) {
        let (ltr, rtl) = (ends[0], ends[1]);
        assert_eq!((rtl.0 - ltr.0, rtl.1 - ltr.1), (dot, dot), "{target}");
        reaches.push(ends[2].1 - edge - dot);
        stepped |= dot > 0;
    }
    assert!(stepped);
    assert!(reaches.iter().all(|&reach| reach > 0), "{reaches:?}");
    // With a page of 11,906 twips and a left margin of 1,417, the right edge, 10,466 twips,
    // lies between dots on every device, and counted from the left edge it would land on
    // another dot on the device of 600 dots per inch. The right end of the paragraph without
    // indents lies on
    // the dot of the right edge, the glyphs' dot further right, and out by the same reach.
    for ((target, device, dot, edge, ends), reach) in fills(11906, 1417).into_iter().zip(reaches) {
        let right = device.snap(Length::from_units(edge)).units();
        assert_eq!(ends[2].1, right + dot + reach, "{target} {ends:?}");
    }
}

/// The fake fonts as the target's own faces, whose instructions give each glyph the device
/// width of its advance with the fraction of a dot taken off.
struct OwnFaces;

impl crate::Fonts for OwnFaces {
    fn face(
        &self,
        family: &f_office_fonts::FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        Fake.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Fake.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Fake.advance(font, glyph)
    }

    fn target_face(&self, _font: f_office_fonts::FontId) -> Option<(String, String)> {
        Some(("Fake".to_owned(), "1".to_owned()))
    }

    fn device_width(&self, font: f_office_fonts::FontId, glyph: u32, ppem: u16) -> Option<i32> {
        let units = i32::from(Fake.advance(font, glyph)?);
        Some(units * i32::from(ppem) / 1000)
    }
}

/// The fake fonts as the target's own faces, whose instructions give the period a device width
/// two dots wider than its advance at the size in whole dots per em, and every other glyph the
/// device width of [`OwnFaces`].
struct WideDots;

impl crate::Fonts for WideDots {
    fn face(
        &self,
        family: &f_office_fonts::FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        Fake.face(family, bold, italic)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Fake.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Fake.advance(font, glyph)
    }

    fn target_face(&self, font: f_office_fonts::FontId) -> Option<(String, String)> {
        OwnFaces.target_face(font)
    }

    fn device_width(&self, font: f_office_fonts::FontId, glyph: u32, ppem: u16) -> Option<i32> {
        let wider = if Some(glyph) == Fake.glyph(font, '.') {
            2
        } else {
            0
        };
        Some(OwnFaces.device_width(font, glyph, ppem)? + wider)
    }
}

#[test]
fn steps_a_leader_as_the_quirk_says() {
    // A dot leader at 11 pt, 91.67 dots per em on a device of 600 dots per inch, which the
    // device takes as 92 whole dots: the period, 500 of 1,000 units, is 46 dots wide there, and
    // the fonts' instructions make it 48. Under `LeaderSteps::DeviceWidths`, on a target that
    // steps glyphs by whole dots, the leader's grid steps by its device width at the size in
    // whole dots per em; under `LeaderSteps::Advance` by the advance rounded to the target's
    // leader step, 46 dots.
    let body = r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="8640"/></w:tabs></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r></w:p>"#;
    let size = Length::from_units(11 * Length::UNITS_PER_POINT);
    let mut stepped = false;
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let device = profile.device();
        let step = common_dot_step(&wide_dots_page(body, target));
        if let Some(width) = device_leader_step(&profile, &device, size) {
            assert!(
                (step - width).abs() <= 1,
                "{target}: {step} against {width}"
            );
            stepped = true;
        } else {
            let advance = Length::from_units(size.units() / 2);
            assert_eq!(step, device.leader_step(advance).units(), "{target}");
        }
    }
    assert!(stepped);
}

#[test]
fn starts_a_leader_at_the_dot_of_its_tab() {
    // A letter b at 11 pt that starts 26.25 dots past the margin, on the dot 626 from the
    // page's left edge on a device of 600 dots per inch: its exact advance, 45.83 dots, ends it
    // at 672.08 dots, just past the leader cell at 672 dots (14 steps of the period's device
    // width, 48 dots). The device gives the tab, as a glyph after the letter, the letter's dot
    // and its step of 46 dots: 672. Under `LeaderEnds::DrawnText` the leader starts at that
    // cell, 46 dots after the letter; with the tab's exact span it would start at the next
    // cell, 94 dots after it.
    let body = r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="8640"/></w:tabs><w:ind w:left="63"/></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>b</w:t><w:tab/><w:t>b</w:t></w:r></w:p>"#;
    for (target, device) in drawn_leader_targets() {
        let page = wide_dots_page(body, target);
        let first = find_all(&page, '.')
            .iter()
            .map(|&(_, x, _)| x)
            .min()
            .unwrap();
        let letter = find_all(&page, 'b')
            .iter()
            .map(|&(_, x, _)| x)
            .min()
            .unwrap();
        let expected = device.dots(46).units();
        assert!(
            (first - letter - expected).abs() < device.dots(1).units(),
            "{target}: {} against {expected}",
            first - letter
        );
    }
}

#[test]
fn ends_a_leader_on_the_dot_of_the_text_after_its_tab() {
    // A left stop 8,351 twips past the margin puts the letter b at 4,079.58 dots from the
    // page's left edge on a device of 600 dots per inch, and on the dot 4,080: 85 steps of the
    // period's device width, 48 dots. Under `LeaderEnds::DrawnText` the leader's last cell
    // ends on that dot, 48 dots before the letter; with the tab's exact span the cell before
    // it would be the last, 96 dots before the letter.
    let body = r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:leader="dot" w:pos="8351"/></w:tabs></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r></w:p>"#;
    for (target, device) in drawn_leader_targets() {
        let page = wide_dots_page(body, target);
        let last = find_all(&page, '.')
            .iter()
            .map(|&(_, x, _)| x)
            .max()
            .unwrap();
        let after = find_all(&page, 'b')[0].1;
        let expected = device.dots(48).units();
        assert!(
            (after - last - expected).abs() < device.dots(1).units(),
            "{target}: {} against {expected}",
            after - last
        );
    }
}

#[test]
fn ends_a_leader_with_no_text_after_its_tab_on_the_dot_of_its_stop() {
    // A right stop 8,466 twips past the margin lies at 4,127.5 dots from the page's left edge
    // on a device of 600 dots per inch, half a dot before the end of the period cell 85 (48
    // dots each). The line starts 18 twips, 7.5 dots, past the margin, and the device takes
    // that start to the dot below; it converts the stop's own distance from the column's edge
    // to the dot above, 4,128. Under `LeaderEnds::DrawnText` the leader ends there, so its last
    // cell is cell 85; from the line's start plus the stop's distance from it, the leader would
    // end at 4,127 and its last cell would be cell 84.
    let body = r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="8466"/></w:tabs><w:ind w:left="18"/></w:pPr><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>b</w:t><w:tab/></w:r></w:p>"#;
    for (target, device) in drawn_leader_targets() {
        let page = wide_dots_page(body, target);
        let last = find_all(&page, '.')
            .iter()
            .map(|&(_, x, _)| x)
            .max()
            .unwrap();
        let step = device.dots(48).units();
        let cell = (last + step / 2).div_euclid(step);
        assert_eq!(cell, 85, "{target}: the last cell starts at {last}");
    }
}

/// The display list of the body `body` on a Letter page with margins of 1 inch, laid out for
/// `target` with the fonts of [`WideDots`].
fn wide_dots_page(body: &str, target: crate::profile::testing::Machine) -> DisplayList {
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        configuration: target.configuration(),
        overrides: target.overrides(),
        ..crate::Options::default()
    };
    crate::layout(&package, (&WideDots, &crate::ArtPictures::new()), &options)
        .unwrap()
        .value
}

/// The targets, with their devices, that step glyphs by whole dots and draw a leader between
/// the drawn places of the text around its tab (`LeaderEnds::DrawnText`).
fn drawn_leader_targets() -> Vec<(crate::profile::testing::Machine, crate::grid::Device)> {
    let targets: Vec<_> = crate::profile::testing::Machine::all()
        .filter_map(|target| {
            let profile = target.profile().ok()?;
            let device = profile.device();
            let whole_dots = matches!(device.advances(), crate::grid::Advances::RightEdge { .. });
            let drawn = profile.quirks().leader_ends == crate::quirks::LeaderEnds::DrawnText;
            (whole_dots && drawn).then_some((target, device))
        })
        .collect();
    assert_ne!(
        targets.len(),
        0,
        "no target draws a leader between drawn places"
    );
    targets
}

/// The most common step between consecutive periods of `list`. A new text object of the PDF
/// writer moves a few of the characters off a leader's grid, within the half-EMU of rounding
/// each place once from the writer's exact sum.
fn common_dot_step(list: &DisplayList) -> i64 {
    let dots: Vec<i64> = find_all(list, '.').iter().map(|&(_, x, _)| x).collect();
    assert!(dots.len() > 32);
    let mut counts = std::collections::BTreeMap::<i64, usize>::new();
    for pair in dots.windows(2) {
        *counts.entry(pair[1] - pair[0]).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&(_, count)| count)
        .map_or(0, |(step, _)| step)
}

/// The step of a leader of periods of [`WideDots`] at `size` under
/// `LeaderSteps::DeviceWidths` on a target that steps glyphs by whole dots: half an em in whole
/// dots and 2 dots. `None` on another target.
fn device_leader_step(
    profile: &crate::profile::Profile,
    device: &crate::grid::Device,
    size: Length,
) -> Option<i64> {
    let whole_dots = matches!(device.advances(), crate::grid::Advances::RightEdge { .. });
    let measured = profile.quirks().leader_steps == crate::quirks::LeaderSteps::DeviceWidths;
    (whole_dots && measured).then(|| {
        let per_em = device.count(size, crate::grid::Rounding::HalfUp);
        device.dots(per_em / 2 + 2).units()
    })
}

#[test]
fn steps_the_glyphs_of_right_to_left_text_as_the_quirk_says() {
    // The same bold glyph twelve times at 11.5 pt, in a left-to-right paragraph and in a
    // right-to-left one. Its advance, 600 of 1,000 units, is 6.9 pt, which the device widths
    // take down to whole dots where a dot is not a tenth of a point. Under
    // `RightToLeftSteps::DeviceWidths` the right-to-left glyphs step as the left-to-right
    // ones; under `RightToLeftSteps::Nearest` they step by their advance at the nearest dot,
    // which no device width enters.
    let run = |rtl: &str, ch: char| {
        let text: String = std::iter::repeat_n(ch, 12).collect();
        format!(
            r#"<w:r><w:rPr>{rtl}<w:b/><w:bCs/><w:sz w:val="23"/><w:szCs w:val="23"/></w:rPr><w:t>{text}</w:t></w:r>"#
        )
    };
    let body = format!(
        "<w:p>{}</w:p><w:p><w:pPr><w:bidi/></w:pPr>{}</w:p>",
        run("", 'a'),
        run("<w:rtl/>", '\u{5d0}')
    );
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    // The steps from each glyph to the next in reading order, in units: from left to right
    // for 'a', from right to left for the Hebrew letter.
    let steps = |list: &DisplayList, ch: char| -> Vec<i64> {
        let mut xs: Vec<i64> = find_all(list, ch).iter().map(|&(_, x, _)| x).collect();
        xs.sort_unstable();
        let mut steps: Vec<i64> = xs.windows(2).map(|pair| pair[1] - pair[0]).collect();
        if ch != 'a' {
            steps.reverse();
        }
        steps
    };
    let mut stepped = Vec::new();
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let device = profile.device();
        if !matches!(device.advances(), crate::grid::Advances::RightEdge { .. }) {
            continue;
        }
        let quirk = profile.quirks().right_to_left_steps;
        let options = crate::Options {
            configuration: target.configuration(),
            overrides: target.overrides(),
            ..crate::Options::default()
        };
        let with = |fonts: &dyn crate::Fonts| {
            crate::layout(&package, (fonts, &crate::ArtPictures::new()), &options).unwrap()
        };
        let (own, fake) = (with(&OwnFaces).value, with(&Fake).value);
        // The device widths change the left-to-right steps. The right-to-left glyphs, which all
        // have one width, step as the left-to-right ones do, or the same with either faces'
        // device widths, within the half-EMU of rounding each place once from the writer's
        // exact sum.
        assert_ne!(steps(&own, 'a'), steps(&fake, 'a'), "{target}");
        let hebrew = '\u{5d0}';
        assert!(
            right_to_left_steps_hold(
                quirk,
                (&steps(&own, hebrew), &steps(&fake, hebrew)),
                &steps(&own, 'a')
            ),
            "{target}"
        );
        stepped.push(quirk);
    }
    assert!(stepped.contains(&crate::quirks::RightToLeftSteps::Nearest));
}

/// Whether the right-to-left steps with the target's own faces and with the fake faces
/// (`own`, `fake`) are those that `quirk` says beside the left-to-right steps `ltr` with the
/// own faces: the left-to-right steps, or, by the advance at the nearest dot, the same with
/// either faces and not the left-to-right steps.
fn right_to_left_steps_hold(
    quirk: crate::quirks::RightToLeftSteps,
    (own, fake): (&[i64], &[i64]),
    ltr: &[i64],
) -> bool {
    match quirk {
        crate::quirks::RightToLeftSteps::DeviceWidths => within_one(own, ltr),
        crate::quirks::RightToLeftSteps::Nearest => within_one(own, fake) && !within_one(own, ltr),
    }
}

/// The targets whose right-to-left lines start on whole dots, each with its device's dot.
fn right_to_left_whole_dots_targets() -> Vec<(crate::profile::testing::Machine, i64)> {
    crate::profile::testing::Machine::all()
        .filter_map(|target| {
            let profile = target.profile().unwrap();
            let quirks = profile.quirks();
            (quirks.right_to_left_line_start == crate::quirks::RightToLeftLineStart::WholeDots
                && quirks.aligned_ends == crate::quirks::AlignedEnds::OnDots)
                .then(|| (target, profile.device().dots(1).units()))
        })
        .collect()
}

/// The places of the glyphs of `letters` in the layout of `package` for `target`, by line from
/// the top, and in each line from the left.
fn letter_lines(
    package: &f_office_opc::Package,
    target: crate::profile::testing::Machine,
    letters: &[char],
) -> Vec<Vec<i64>> {
    letter_lines_in(package, target, target.overrides(), letters)
}

/// The places of the glyphs of `letters` in the layout of `package` for `target` with the
/// development override `overrides`, by line from the top, and in each line from the left.
fn letter_lines_in(
    package: &f_office_opc::Package,
    target: crate::profile::testing::Machine,
    overrides: crate::profile::Overrides,
    letters: &[char],
) -> Vec<Vec<i64>> {
    let options = crate::Options {
        configuration: target.configuration(),
        overrides,
        ..crate::Options::default()
    };
    let list = crate::layout(package, (&Fake, &crate::ArtPictures::new()), &options)
        .unwrap()
        .value;
    let mut lines: std::collections::BTreeMap<i64, Vec<i64>> = std::collections::BTreeMap::new();
    for &ch in letters {
        for (_, x, y) in find_all(&list, ch) {
            lines.entry(y).or_default().push(x);
        }
    }
    lines
        .into_values()
        .map(|mut xs| {
            xs.sort_unstable();
            xs
        })
        .collect()
}

/// The three Hebrew letters of the right-to-left tests.
const HEBREW: [char; 3] = ['\u{5d0}', '\u{5d1}', '\u{5d2}'];

/// A package of `body` on a Letter page with margins of 1 inch.
fn letter_page(body: &str) -> f_office_opc::Package {
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(body, "", page);
    f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap()
}

#[test]
fn a_start_aligned_right_to_left_line_keeps_the_places_of_its_end_aligned_twin() {
    // Two right-to-left paragraphs with one text of two lines at 9.5 pt, whose advances are
    // not whole dots: start-aligned, at the right margin, and then end-aligned, at the left one.
    // A start at the line's exact place would move the steps of the first line too.
    let text = "\u{5d0}\u{5d1}\u{5d2} ".repeat(27);
    let paragraph = |jc: &str| {
        format!(
            r#"<w:p><w:pPr><w:bidi/>{jc}</w:pPr><w:r><w:rPr><w:rtl/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };
    let package = letter_page(&(paragraph("") + &paragraph(r#"<w:jc w:val="end"/>"#)));
    let targets = right_to_left_whole_dots_targets();
    assert_ne!(targets, []);
    for (target, dot) in targets {
        let lines = letter_lines(&package, target, &HEBREW);
        assert_eq!(lines.len(), 4, "{target}");
        // The start-aligned first line, which does not end its paragraph, takes the places of
        // its end-aligned twin, moved right by whole dots.
        let (start, end) = (&lines[0], &lines[2]);
        assert_eq!(start.len(), end.len(), "{target}");
        let moves: Vec<i64> = start.iter().zip(end).map(|(s, e)| s - e).collect();
        assert!(moves.iter().all(|&m| m == moves[0]), "{target} {moves:?}");
        assert!(moves[0] > 0 && moves[0] % dot == 0, "{target} {moves:?}");
    }
}

#[test]
fn a_centered_right_to_left_paragraph_puts_only_its_last_line_on_dots() {
    // A centered right-to-left paragraph of two lines at 9.5 pt, whose advances are not whole
    // dots, with an end indent of 2 twips. With `RightToLeftCenteredLine::OnDots` its last line
    // moves as a whole by whole dots from where it lies with `Exact`. Its first line, which
    // does not end the paragraph, keeps its places, where the rule of the last line would move
    // it.
    let text = "\u{5d0}\u{5d1}\u{5d2} ".repeat(29);
    let package = letter_page(&format!(
        r#"<w:p><w:pPr><w:bidi/><w:ind w:right="2"/><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:rtl/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    ));
    let targets: Vec<(crate::profile::testing::Machine, i64)> = right_to_left_whole_dots_targets()
        .into_iter()
        .filter(|&(target, _)| {
            target
                .profile()
                .unwrap()
                .quirks()
                .right_to_left_centered_line
                == crate::quirks::RightToLeftCenteredLine::OnDots
        })
        .collect();
    assert_ne!(targets, []);
    for (target, dot) in targets {
        let on_dots = letter_lines(&package, target, &HEBREW);
        let exact = target
            .overrides()
            .with_quirk("RightToLeftCenteredLine", "Exact");
        let exact = letter_lines_in(&package, target, exact, &HEBREW);
        assert_eq!(on_dots.len(), 2, "{target}");
        assert_eq!(on_dots[0], exact[0], "{target}");
        let (last, before) = (&on_dots[1], &exact[1]);
        assert_eq!(last.len(), before.len(), "{target}");
        let moves: Vec<i64> = last.iter().zip(before).map(|(a, b)| a - b).collect();
        assert!(moves.iter().all(|&m| m == moves[0]), "{target} {moves:?}");
        assert!(moves[0] != 0 && moves[0] % dot == 0, "{target} {moves:?}");
    }
}

#[test]
fn rtl_character_spacing_stays_outside_own_span_and_steps_separately() {
    // Two start-aligned right-to-left Hebrew lines in 12 pt: one with w:spacing="0" and one with
    // w:spacing="-25" (-1.25 pt = -10.417 dots at 600 DPI). The first glyph in reading order
    // (visually rightmost) must stay anchored at the right margin rather than shifting by
    // -snap(spacing), and each reading-order step between glyphs must separate the glyph's own
    // advance from w:spacing via `GlyphExtra`.
    let make_para = |spacing: &str| {
        format!(
            r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/>{spacing}<w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr><w:t>&#x05D0;&#x05D1;&#x05D2;&#x05D0;&#x05D1;&#x05D2;</w:t></w:r></w:p>"#
        )
    };
    let package = letter_page(&(make_para("") + &make_para(r#"<w:spacing w:val="-25"/>"#)));
    let targets = right_to_left_whole_dots_targets();
    assert_ne!(targets, []);
    for (target, dot) in targets {
        let lines = letter_lines(&package, target, &HEBREW);
        assert_eq!(lines.len(), 2, "{target}");
        let (plain, spaced) = (&lines[0], &lines[1]);
        assert_eq!(plain.len(), 6, "{target}");
        assert_eq!(spaced.len(), 6, "{target}");
        // Rightmost glyph (reading-order first) keeps its margin anchor when w:spacing changes:
        // previously `own` included `glyph.spacing`, shifting it by +10 dots (+1.20 pt).
        let right_diff = (spaced[5] - plain[5]).abs();
        assert!(
            right_diff <= dot,
            "{target}: rightmost glyph shifted by {} dots (plain={}, spaced={})",
            right_diff / dot,
            plain[5],
            spaced[5]
        );
        // Each adjacent step in the spaced line shrinks by ~10 dots (-1.25 pt) compared with the
        // plain line.
        let plain_span = plain[5] - plain[0];
        let spaced_span = spaced[5] - spaced[0];
        let shrink_dots = (plain_span - spaced_span) / dot;
        assert!(
            (48..=54).contains(&shrink_dots),
            "{target}: expected ~52 dots shrink across 5 steps, got {shrink_dots}"
        );
    }
}

#[test]
fn the_spaces_that_start_a_start_aligned_right_to_left_line_keep_their_room() {
    // A start-aligned right-to-left paragraph of two lines at 9.5 pt that starts with two
    // spaces. They lie at the right end of its first line, which moves by the free whole dots
    // after its written text, the spaces included.
    let text = "\u{5d0}\u{5d1}\u{5d2} ".repeat(27);
    let package = letter_page(&format!(
        r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr><w:t xml:space="preserve">  {text}</w:t></w:r></w:p>"#
    ));
    // The column's right edge, and the width of a glyph of the fake font at 9.5 pt.
    let (edge, glyph) = (
        540 * Length::UNITS_PER_POINT,
        Length::UNITS_PER_POINT * 95 / 20,
    );
    let targets = right_to_left_whole_dots_targets();
    assert_ne!(targets, []);
    for (target, dot) in targets {
        let lines = letter_lines(&package, target, &HEBREW);
        let right = lines[0].last().unwrap() + glyph;
        // The two spaces keep their room at the right end: the letters end at least their
        // width, less two dots, left of the edge. The device's steps of the line take the rest,
        // which is less than a third glyph.
        assert!(
            right <= edge - 2 * glyph + 2 * dot,
            "{target} {}",
            edge - right
        );
        assert!(right > edge - 3 * glyph, "{target} {}", edge - right);
    }
}

#[test]
fn a_start_indent_that_keeps_the_dot_of_its_right_edge_keeps_a_right_to_left_line_in_place() {
    // Two start-aligned right-to-left paragraphs with one text of two lines on an A4 page,
    // whose column's right edge lies 0.83 dot past a dot at 600 dots per inch. Their start
    // indents of 720 and 721 twips are 300 and 300.42 dots, which both go to the dot 300, so
    // the column's right edge less that dot gives one edge. The column's width less each indent
    // goes to two dots, 3,461 and 3,460, which would move the second line a dot left.
    let text = "\u{5d0}\u{5d1}\u{5d2} ".repeat(27);
    let paragraph = |start: u32| {
        format!(
            r#"<w:p><w:pPr><w:bidi/><w:ind w:left="{start}"/></w:pPr><w:r><w:rPr><w:rtl/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };
    let page = r#"<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(&(paragraph(720) + &paragraph(721)), "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let targets: Vec<crate::profile::testing::Machine> = right_to_left_whole_dots_targets()
        .into_iter()
        .map(|(target, _)| target)
        .filter(|&target| {
            target.profile().unwrap().quirks().right_to_left_line_edge
                == crate::quirks::RightToLeftLineEdge::FromColumnRight
        })
        .collect();
    assert_ne!(targets, []);
    for target in targets {
        let lines = letter_lines(&package, target, &HEBREW);
        assert_eq!(lines.len(), 4, "{target}");
        // The first lines, which do not end their paragraphs, take the same places.
        assert_eq!(lines[0], lines[2], "{target}");
    }
}

#[test]
fn a_justified_right_to_left_line_moves_up_to_the_dot_of_its_right_edge() {
    // A justified right-to-left paragraph at 12 pt on an A4 page, and the same text
    // start-aligned. The page's column and the start indent of 613 twips end off the dots of
    // 600 dots per inch. Placed from its exact edges, the stretched first line would fill its
    // space from the dot of the space's left edge, 600, with its glyphs a dot right of it. Drawn
    // from that dot, its device steps end one dot past the dot of its right edge, so the line
    // moves one dot left, and its glyphs lie from the dot 600 on.
    let text = "\u{5d0}\u{5d1}\u{5d2} ".repeat(40);
    let paragraph = |jc: &str| {
        format!(
            r#"<w:p><w:pPr><w:bidi/><w:ind w:left="613"/>{jc}</w:pPr><w:r><w:rPr><w:rtl/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };
    let page = r#"<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let body = paragraph(r#"<w:jc w:val="both"/>"#) + &paragraph("");
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let targets: Vec<(crate::profile::testing::Machine, i64)> = right_to_left_whole_dots_targets()
        .into_iter()
        .filter(|&(target, _)| {
            target
                .profile()
                .unwrap()
                .quirks()
                .right_to_left_justified_line
                == crate::quirks::RightToLeftJustifiedLine::EndsAtEdge
        })
        .collect();
    assert_ne!(targets, []);
    for (target, dot) in targets {
        let lines = letter_lines(&package, target, &HEBREW);
        assert_eq!(lines.len() % 2, 0, "{target}");
        let (justified, twin) = (&lines[0], &lines[lines.len() / 2]);
        // The glyphs of the fake font lie a fixed part of a dot past their steps, which the
        // twin's places, whole dots from the dot of its start, show.
        let past = twin[0].rem_euclid(dot);
        assert_eq!(
            justified[0] - past,
            600 * dot,
            "{target} {}",
            justified[0] - past
        );
    }
}

#[test]
fn a_justified_right_to_left_line_before_a_soft_break_moves_up_to_its_right_edge_with_its_stretch()
{
    // A justified right-to-left paragraph whose first line, of three words of the fake font at
    // 12 pt, ends in a soft line break with no space before it, and a justified paragraph of
    // 40 such words whose first line ends in a space. Both first lines stretch their spaces to
    // fill the column, so where a line moves from the dot where its steps end to the dot of
    // its right edge, both start at the same dot: the steps of the short line end with the
    // stretch of its spaces, though no trailing space gives their end.
    let word = "\u{5d0}\u{5d1}\u{5d2}";
    let run = |text: &str| {
        format!(
            r#"<w:r><w:rPr><w:rtl/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
        )
    };
    let paragraph =
        |runs: String| format!(r#"<w:p><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr>{runs}</w:p>"#);
    let broken = run(&[word; 3].join(" ")) + "<w:r><w:br/></w:r>" + &run(word);
    let body = paragraph(broken) + &paragraph(run(&[word; 40].join(" ")));
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let targets: Vec<crate::profile::testing::Machine> = crate::profile::testing::Machine::all()
        .filter(|&target| {
            target
                .profile()
                .unwrap()
                .quirks()
                .right_to_left_justified_line
                == crate::quirks::RightToLeftJustifiedLine::EndsAtEdge
        })
        .collect();
    assert_ne!(targets, []);
    for target in targets {
        let dot = target.profile().unwrap().device().dots(1).units();
        let lines = letter_lines(&package, target, &HEBREW);
        assert_eq!(lines[0].len(), 9, "{target}");
        let moved = lines[0][0] - lines[2][0];
        assert!(moved.abs() <= dot, "{target} {moved}");
    }
}

#[test]
fn swaps_the_indents_of_a_right_to_left_paragraph() {
    let x = |bidi: &str, ind: &str| {
        let body =
            format!(r"<w:p><w:pPr>{bidi}<w:ind {ind}/></w:pPr><w:r><w:t>ab</w:t></w:r></w:p>");
        find(&lay_out(&body, NORMAL, Some(15)), 'a').1
    };
    let twips = |t: i64| t * Length::UNITS_PER_TWIP;
    let rtl = |ind: &str| x("<w:bidi/>", ind);
    let start = rtl(r#"w:left="0""#);
    // The short line starts at the right. `w:left` indents that side, and `w:right` the left
    // side, which the line does not reach.
    assert_eq!(rtl(r#"w:left="1440""#), start - twips(1440));
    assert_eq!(rtl(r#"w:right="1440""#), start);
    // The first line's indent lies at the right too, and a hanging one reaches out there.
    assert_eq!(rtl(r#"w:firstLine="720""#), start - twips(720));
    assert_eq!(rtl(r#"w:left="720" w:hanging="360""#), start - twips(360));
    // A left-to-right paragraph keeps `w:left` at the left.
    let ltr = x("", r#"w:left="0""#);
    assert_eq!(x("", r#"w:left="1440""#), ltr + twips(1440));
}

/// Twelve right-aligned lines with the right indent 721 twips and the left indents 720 to 731
/// twips, each a twelfth of a dot further right.
fn twelve_right_aligned_lines() -> String {
    (720..732)
        .map(|left| {
            format!(
                r#"<w:p><w:pPr><w:ind w:left="{left}" w:right="721"/><w:jc w:val="right"/></w:pPr><w:r><w:t>AB</w:t></w:r></w:p>"#
            )
        })
        .collect::<Vec<_>>()
        .concat()
}

/// Lays out `body` on an A4 page with side margins of 851 twips, 354.58 dots at 600 dots per
/// inch, for each target whose aligned lines start on whole dots and take the right edge of
/// their space from the column's edge, and checks that the twelve lines of
/// [`twelve_right_aligned_lines`] in it start on one dot.
fn assert_the_twelve_lines_start_on_one_dot(body: &str) {
    let page = r#"<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="851" w:bottom="1440" w:left="851" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let quirks = profile.quirks();
        if quirks.aligned_ends != crate::quirks::AlignedEnds::OnDots
            || quirks.aligned_line_edge != crate::quirks::AlignedLineEdge::FromColumnEdge
        {
            continue;
        }
        let options = crate::Options {
            configuration: target.configuration(),
            overrides: target.overrides(),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        let unit = profile.device().dots(1).units();
        // A glyph's place is its dot plus the writer's offset, which is under a dot.
        let starts: Vec<i64> = find_all(&list, 'A').iter().map(|a| a.1 / unit).collect();
        assert_eq!(starts.len(), 12, "{target:?}");
        assert!(
            starts.iter().all(|&s| s == starts[0]),
            "{target:?} {starts:?}"
        );
    }
}

#[test]
fn a_right_aligned_line_ends_on_an_edge_that_its_left_indent_does_not_move() {
    assert_the_twelve_lines_start_on_one_dot(&twelve_right_aligned_lines());
}

#[test]
fn a_right_aligned_line_of_a_table_cell_ends_on_an_edge_that_its_left_indent_does_not_move() {
    // The same lines in the one cell of a table without lines, whose text edge lies at no
    // whole dot either: the page's margin of 851 twips and the cell's left margin of 113 twips.
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="113" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="9000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl><w:p/>"#,
        twelve_right_aligned_lines()
    );
    assert_the_twelve_lines_start_on_one_dot(&body);
}

#[test]
fn a_right_aligned_and_a_centered_line_keep_the_glyph_places_of_the_left_aligned_line() {
    let aligned = |jc: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:jc w:val="{jc}"/></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };
    let body = p("ABCABCABC")
        + &aligned("right", "ABCABCABC")
        + &aligned("center", "ABCABCABC")
        + &aligned("right", "XY  ");
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1417" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        let options = crate::Options {
            configuration: target.configuration(),
            overrides: target.overrides(),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        let (a, c) = (find_all(&list, 'A'), find_all(&list, 'C'));
        assert_eq!((a.len(), c.len()), (9, 9));
        if profile.quirks().aligned_ends != crate::quirks::AlignedEnds::OnDots {
            continue;
        }
        let unit = profile.device().dots(1).units();
        // The lines of the three alignments start at the glyphs 0, 3 and 6. A glyph's place
        // is its dot plus the writer's offset, which is under a dot.
        let (left, right, center) = (a[0].1 / unit, a[3].1 / unit, a[6].1 / unit);
        let offsets = |from: usize| -> Vec<i64> {
            (0..3)
                .flat_map(|k| [a[from + k].1 - a[from].1, c[from + k].1 - a[from].1])
                .collect()
        };
        // Each place is the half-EMU nearest the writer's exact place, so an offset from the
        // line's start may differ by one half-EMU.
        assert!(within_one(&offsets(3), &offsets(0)));
        assert!(within_one(&offsets(6), &offsets(0)));
        assert_eq!(center - left, (right - left) / 2);
        // A shorter line with trailing spaces starts further right.
        assert!(find_all(&list, 'X')[0].1 / unit > right);
    }
}

#[test]
fn starts_the_text_after_a_right_or_a_center_stop_as_an_aligned_line() {
    // The left margin and the stop lie on dots of each device (1,440 and 4,320 twips), and
    // the fake glyphs of 10 pt are 5 pt wide, which is not a whole number of dots at 600 dots
    // per inch. Paragraph 1: a right stop, then "KL" and two spaces. Paragraph 2: "MN" and
    // two spaces, right-aligned in a space that ends at the stop. Paragraph 3: a center stop,
    // then "PQ". Paragraph 4: a right stop, then "RS". Paragraph 5: a center stop, then the
    // reference mark of a comment, a piece without a glyph or a width, and "UV". Paragraphs 6
    // and 7: a right stop, then "YZ" and a no-break space, and "GHJ".
    let tabbed = |kind: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="{kind}" w:pos="4320"/></w:tabs></w:pPr><w:r><w:tab/><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };
    let body = tabbed("right", "KL  ")
        + r#"<w:p><w:pPr><w:ind w:right="5040"/><w:jc w:val="right"/></w:pPr><w:r><w:t xml:space="preserve">MN  </w:t></w:r></w:p>"#
        + &tabbed("center", "PQ")
        + &tabbed("right", "RS")
        + r#"<w:p><w:pPr><w:tabs><w:tab w:val="center" w:pos="4320"/></w:tabs></w:pPr><w:r><w:tab/><w:annotationRef/><w:t>UV</w:t></w:r></w:p>"#
        + &tabbed("right", "YZ&#160;")
        + &tabbed("right", "GHJ");
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        if profile.quirks().aligned_ends != crate::quirks::AlignedEnds::OnDots {
            continue;
        }
        let options = crate::Options {
            configuration: target.configuration(),
            overrides: target.overrides(),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        let unit = profile.device().dots(1).units();
        // A glyph's place is its dot plus the writer's offset, which is under a dot.
        let dot = |ch: char| find(&list, ch).1 / unit;
        let stop = (1440 + 4320) * Length::UNITS_PER_TWIP / unit;
        // The text after the right stop ends on the stop's dot, where the right-aligned line
        // ends: at its first trailing space, which the steps put a dot past the exact end.
        assert_eq!(dot('K'), dot('M'), "{target:?}");
        // The text after the center stop starts half of its written width, rounded down, left
        // of the stop's dot. The written width of "PQ" is that of "RS" after the right stop.
        let width = stop - dot('R');
        assert_eq!(dot('P'), stop - width / 2, "{target:?} {width}");
        // The text whose width a stop takes ends at the first piece that is not a glyph. After
        // the mark, no text is left to center, and "UV" starts on the stop.
        assert_eq!(dot('U'), stop, "{target:?}");
        // Only the space U+0020 trails: a no-break space at the end is written text, as wide
        // as a letter of the fake font.
        assert_eq!(dot('Y'), dot('G'), "{target:?}");
    }
}

#[test]
fn ends_an_aligned_line_of_only_a_label_and_its_tab_at_the_dot_after_the_tab() {
    // Empty list paragraphs, whose line is the label "AB1" of three fake glyphs of 10 pt and
    // the tab after it, which ends at the default stop of 36 pt: centered, then right-aligned,
    // with right indents of 0 to 11 twips, which move the space's right edge across dots. The
    // margin of 1,440 twips lies on dot 600 at 600 dots per inch.
    let numbering = parse(&format!(
        r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="AB%1"/></w:lvl></w:abstractNum><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    ));
    let label = |jc: &str, right: u32| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr><w:ind w:left="0" w:right="{right}" w:firstLine="0"/><w:jc w:val="{jc}"/></w:pPr></w:p>"#
        )
    };
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        if profile.quirks().aligned_tab_end != crate::quirks::AlignedTabEnd::StopDot {
            continue;
        }
        let unit = profile.device().dots(1).units();
        let start = 1440 * Length::UNITS_PER_TWIP / unit;
        let places = |right: u32, variant| {
            let body = label("center", right) + &label("right", right);
            let aligned = profile.with_variant(variant);
            let (device, quirks) = (aligned.device(), aligned.quirks());
            let lists = Numbering::read(
                &mut PartReader::new(&numbering),
                numbering.root().unwrap(),
                crate::reader::settings::ReaderSettings::with_built_in_list(
                    crate::quirks::BuiltInList::WithoutPart,
                ),
            );
            let list = testing::pass_with(&body, ("", None), None, lists, (device, quirks)).list;
            match find_all(&list, 'A')[..] {
                [centered, right_aligned] => (centered.1 / unit, right_aligned.1 / unit),
                _ => panic!("{target:?}: two labels"),
            }
        };
        for right in 0..12 {
            // The right-aligned line moves by the free whole dots between the dot after its
            // tab and the space's right edge, and the centered one by half of them, rounded
            // down.
            let (centered, right_aligned) = places(right, crate::quirks::AlignedTabEnd::StopDot);
            assert_eq!(
                centered - start,
                (right_aligned - start) / 2,
                "{target:?} {right}"
            );
        }
        // Without the end, the centered line keeps its exact start, 1,799.58 dots right of
        // the margin with a right indent of 2 twips, on the dot above.
        let stopped = places(2, crate::quirks::AlignedTabEnd::StopDot).0;
        let unended = places(2, crate::quirks::AlignedTabEnd::Unended).0;
        assert_eq!(
            (stopped - start, unended - start),
            (1799, 1800),
            "{target:?}"
        );
    }
}

#[test]
fn lands_the_text_after_a_tab_in_a_centered_line_where_a_start_aligned_line_lands_it() {
    // The left margin of 1,701 twips lies three quarters of a dot past a dot at 600 dots per
    // inch, and the left stop at 851 twips a third of a dot past one. Both paragraphs have a
    // first-line indent of 567 twips and hold two fake glyphs of 5 pt, a tab and two more;
    // the first is centered, the second start-aligned.
    let paragraph = |jc: &str, text: (&str, &str)| {
        format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="851"/></w:tabs><w:ind w:firstLine="567"/>{jc}</w:pPr><w:r><w:t>{}</w:t><w:tab/><w:t>{}</w:t></w:r></w:p>"#,
            text.0, text.1
        )
    };
    let body = paragraph(r#"<w:jc w:val="center"/>"#, ("AB", "CD")) + &paragraph("", ("EF", "GH"));
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1701" w:bottom="1440" w:left="1701" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let bytes = crate::tests::package(&body, "", page);
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    for target in crate::profile::testing::Machine::all() {
        let profile = target.profile().unwrap();
        if profile.quirks().aligned_line_segments
            != crate::quirks::AlignedLineSegments::FromExactStart
        {
            continue;
        }
        let options = crate::Options {
            configuration: target.configuration(),
            overrides: target.overrides(),
            ..crate::Options::default()
        };
        let list = crate::layout(&package, (&Fake, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        let unit = profile.device().dots(1).units();
        // A glyph's place is its dot plus the writer's offset, which is under a dot.
        let dot = |ch: char| find(&list, ch).1 / unit;
        // The start-aligned line lands the text after the tab on the dot of the stop's exact
        // place, the dot of the margin plus the stop's distance from it, and the centered line
        // lands it as far from its first glyph.
        assert_eq!(dot('C') - dot('A'), dot('G') - dot('E'), "{target:?}");
        assert!(dot('A') > dot('E'), "{target:?}");
    }
}

#[test]
fn draws_the_bar_of_a_fraction_in_a_part_at_the_axis_above_that_part() {
    // At 10 pt, the inline fraction x over (y, then a over b). Each bar's middle lies on the
    // axis, 585/2048 of its fraction's size, above its fraction's own baseline: the line's
    // for the outer bar at 10 pt, and the denominator's for the inner bar at the
    // denominator's 7 pt. The bar's top and bottom lie on dots, so its middle lies within a
    // dot of the axis.
    let math = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let r = |text: &str| format!("<m:r><m:rPr><m:nor/></m:rPr><m:t>{text}</m:t></m:r>");
    let f = |num: &str, den: &str| format!("<m:f><m:num>{num}</m:num><m:den>{den}</m:den></m:f>");
    let denominator = r("y") + &f(&r("a"), &r("b"));
    let body = format!(
        r#"<w:p><w:r><w:t>A</w:t></w:r><m:oMath xmlns:m="{math}">{}</m:oMath></w:p>"#,
        f(&r("x"), &denominator)
    );
    let list = lay_out(&body, "", None);
    let mut bars = testing::rects(&list, 0);
    bars.sort_by_key(|&(_, _, width, _)| std::cmp::Reverse(width));
    let [
        (_, outer_top, _, outer_height),
        (_, inner_top, _, inner_height),
    ] = bars[..]
    else {
        panic!("{bars:?}");
    };
    // In half dots, so that a bar's middle is whole.
    let axis = |half_points: i64| {
        let size = Length::from_half_points(half_points).unwrap().units();
        f_office_units::div_round(2 * f_office_units::div_round(size * 585, 2048), DOT)
    };
    let (line, part) = (2 * find(&list, 'A').2, 2 * find(&list, 'y').2);
    let outer = 2 * outer_top + outer_height;
    let inner = 2 * inner_top + inner_height;
    assert!((line - axis(20) - outer).abs() <= 2, "{line} {outer}");
    assert!((part - axis(14) - inner).abs() <= 2, "{part} {inner}");
    // The denominator lies below the line, so its bar lies below the outer bar's.
    assert!(part > line && inner > outer, "{outer} {inner}");
}

#[test]
fn draws_the_bar_of_a_fraction_whose_edges_round_to_one_dot_one_dot_thick() {
    // The bar takes the size of the fraction's control properties. At 1 pt it is 133/2048 pt
    // thick, about a quarter of a dot, and its top and its bottom round to the same dot; it is
    // drawn one dot thick, as every line of the text layout whose thickness comes from a font
    // is (`Device::line_thickness`). At 10 pt it is 0.65 pt, from 2.53 to 3.18 pt above the
    // baseline, and its edges round to 11 and 13 dots.
    let math = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    for (half_points, dots) in [(2, 1), (20, 2)] {
        let size = format!(r#"<w:rPr><w:sz w:val="{half_points}"/></w:rPr>"#);
        let r = |text: &str| format!("<m:r><m:rPr><m:nor/></m:rPr>{size}<m:t>{text}</m:t></m:r>");
        let body = format!(
            r#"<w:p><w:r><w:t>A</w:t></w:r><m:oMath xmlns:m="{math}"><m:f><m:fPr><m:ctrlPr>{size}</m:ctrlPr></m:fPr><m:num>{}</m:num><m:den>{}</m:den></m:f></m:oMath></w:p>"#,
            r("x"),
            r("y")
        );
        let list = lay_out(&body, "", None);
        let [(_, _, _, height)] = testing::rects(&list, 0)[..] else {
            panic!("{:?}", testing::rects(&list, 0));
        };
        assert_eq!(height, dots, "{half_points}");
    }
}

#[test]
fn moves_a_part_whose_ink_comes_closer_to_the_bar_than_the_gap_minimum() {
    // At 10 pt, a fraction whose numerator, x and a glyph that reaches far down, and whose
    // denominator, y and a glyph that reaches far up, both cross the bar at the shifts. Each
    // part moves away from the bar until its ink keeps the gap minimum from the bar's edge,
    // to the nearest dot: 133/2048 of 10 pt in a line, where the parts are at 7 pt, and
    // 260/2048 of 10 pt in a display, where they keep 10 pt.
    let math = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let r = |text: String| format!("<m:r><m:rPr><m:nor/></m:rPr><m:t>{text}</m:t></m:r>");
    let fraction = format!(
        "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
        r(format!("x{DEEP}")),
        r(format!("y{TALL}"))
    );
    let line = format!(
        r#"<w:p><w:r><w:t>A</w:t></w:r><m:oMath xmlns:m="{math}">{fraction}</m:oMath></w:p>"#
    );
    let display = format!(
        r#"<w:p><m:oMathPara xmlns:m="{math}"><m:oMath>{fraction}</m:oMath></m:oMathPara></w:p>"#
    );
    let pt = |points: i64| points * Length::UNITS_PER_POINT;
    for (body, part, gap) in [(line, pt(7), 133), (display, pt(10), 260)] {
        let list = lay_out(&body, "", None);
        let [(_, top, _, height)] = testing::rects(&list, 0)[..] else {
            panic!("{:?}", testing::rects(&list, 0));
        };
        let minimum = f_office_units::div_round(pt(10) * gap, 2048 * DOT);
        let reach = |units: i64| f_office_units::div_round(part * units, 1000 * DOT);
        // Down the page: the numerator's ink ends DEEP's depth below its baseline, and the
        // denominator's starts TALL's height above its own.
        let numerator = find(&list, 'x').2 + reach(900);
        let denominator = find(&list, 'y').2 - reach(1900);
        assert!(
            (top - numerator - minimum).abs() <= 1,
            "{top} {numerator} {minimum}"
        );
        assert!(
            (denominator - (top + height) - minimum).abs() <= 1,
            "{top} {height} {denominator} {minimum}"
        );
    }
}

#[test]
fn moves_the_parts_of_a_fraction_without_a_bar_apart_by_halves_of_the_shortfall_of_their_gap() {
    // At 10 pt, an upper part that reaches far down and a lower part that reaches far up: at
    // their shifts the inks cross. Each moves by half of the shortfall, so that the inks keep
    // 400/2048 of 10 pt between them in a line, where the parts are at 7 pt, and 660/2048 in a
    // display, where they keep 10 pt.
    let math = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let r = |text: String| format!("<m:r><m:rPr><m:nor/></m:rPr><m:t>{text}</m:t></m:r>");
    let fraction = format!(
        r#"{}<m:f><m:fPr><m:type m:val="noBar"/></m:fPr><m:num>{}</m:num><m:den>{}</m:den></m:f>"#,
        r("b".to_owned()),
        r(format!("{DEEP}")),
        r(format!("{TALL}"))
    );
    let line = format!(
        r#"<w:p><w:r><w:t>A</w:t></w:r><m:oMath xmlns:m="{math}">{fraction}</m:oMath></w:p>"#
    );
    let display = format!(
        r#"<w:p><m:oMathPara xmlns:m="{math}"><m:oMath>{fraction}</m:oMath></m:oMathPara></w:p>"#
    );
    let pt = |points: i64| points * Length::UNITS_PER_POINT;
    let dots = |size: i64, units: i64, em: i64| f_office_units::div_round(size * units, em * DOT);
    let cases = [
        (
            line,
            pt(7),
            400,
            crate::params::MATH_STACK_TOP_SHIFT_UP,
            crate::params::MATH_STACK_BOTTOM_SHIFT_DOWN,
        ),
        (
            display,
            pt(10),
            660,
            crate::params::MATH_NUMERATOR_DISPLAY_SHIFT_UP,
            crate::params::MATH_DENOMINATOR_DISPLAY_SHIFT_DOWN,
        ),
    ];
    for (body, part, minimum, up, down) in cases {
        let list = lay_out(&body, "", None);
        let (base, upper, lower) = (find(&list, 'b').2, find(&list, DEEP).2, find(&list, TALL).2);
        let gap = (lower - dots(part, 1900, 1000)) - (upper + dots(part, 900, 1000));
        let minimum = dots(pt(10), minimum, 2048);
        assert!((gap - minimum).abs() <= 2, "{gap} {minimum}");
        let rise = base - upper - dots(pt(10), up.0, up.1);
        let drop = lower - base - dots(pt(10), down.0, down.1);
        assert!(drop > 0 && (drop - rise).abs() <= 2, "{drop} {rise}");
    }
}

#[test]
fn moves_the_scripts_of_one_base_apart_by_halves_of_the_shortfall_of_their_gap() {
    // At 10 pt, a base with a subscript that reaches far up and a superscript that reaches far
    // down, both at 7 pt: at their shifts the inks cross. The subscript drops and the
    // superscript rises by half of the shortfall each, so that the inks keep 300/2048 of 10 pt
    // between them, to the nearest dot.
    let math = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let r = |text: String| format!("<m:r><m:rPr><m:nor/></m:rPr><m:t>{text}</m:t></m:r>");
    let pair = format!(
        "<m:sSubSup><m:e>{}</m:e><m:sub>{}</m:sub><m:sup>{}</m:sup></m:sSubSup>",
        r("b".to_owned()),
        r(format!("{TALL}")),
        r(format!("{DEEP}"))
    );
    let body =
        format!(r#"<w:p><w:r><w:t>A</w:t></w:r><m:oMath xmlns:m="{math}">{pair}</m:oMath></w:p>"#);
    let list = lay_out(&body, "", None);
    let pt = |points: i64| points * Length::UNITS_PER_POINT;
    let dots = |size: i64, units: i64, em: i64| f_office_units::div_round(size * units, em * DOT);
    let (base, sub, sup) = (find(&list, 'b').2, find(&list, TALL).2, find(&list, DEEP).2);
    // Down the page: the subscript's ink starts TALL's height above its baseline, and the
    // superscript's ends DEEP's depth below its own.
    let gap = (sub - dots(pt(7), 1900, 1000)) - (sup + dots(pt(7), 900, 1000));
    let minimum = dots(pt(10), 300, 2048);
    assert!((gap - minimum).abs() <= 2, "{gap} {minimum}");
    let drop = sub - base - dots(pt(10), 418, 2048);
    let rise = base - sup - dots(pt(10), 750, 2048);
    assert!(drop > 0 && (drop - rise).abs() <= 2, "{drop} {rise}");
}

#[test]
fn inline_fraction_bar_face_contributes_to_multiple_line_spacing() {
    let math = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let sz40 = r#"<w:rPr><w:sz w:val="40"/><w:szCs w:val="40"/></w:rPr>"#;
    let frac = format!(
        "<m:f><m:fPr><m:ctrlPr>{sz40}</m:ctrlPr></m:fPr><m:num><m:r>{sz40}<m:t>a</m:t></m:r></m:num><m:den><m:r>{sz40}<m:t>b</m:t></m:r></m:den></m:f>"
    );
    let step = |line: i64| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr><w:r><w:t>A</w:t></w:r><m:oMath xmlns:m="{math}">{frac}</m:oMath></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p>"#
        );
        let list = lay_out(&body, "", None);
        find(&list, 'B').2 - find(&list, 'A').2
    };
    let single = step(240);
    let one_and_half = step(360);
    // At 1.5x multiple spacing, the 20 pt fraction bar face adds 0.5x of a 20 pt line (~10+ pt),
    // significantly more than 0.5x of the 10 pt text run (~5-6 pt).
    let pt = |points: i64| f_office_units::div_round(points * Length::UNITS_PER_POINT, DOT);
    assert!(
        one_and_half - single > pt(9),
        "expected >9 pt extra for 20 pt fraction at 1.5x, got {} dots",
        one_and_half - single
    );
}

#[test]
fn gives_a_line_the_room_of_the_ink_of_its_inline_scripts_on_a_target_that_asks() {
    use crate::quirks::ScriptRoom;
    let math = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let r = |text: &str| format!("<m:r><m:t>{text}</m:t></m:r>");
    // The distances in dots from the baseline of a plain line to that of a line of text with
    // the equation `equation`, and from that line to the plain line after it, with the fake
    // fonts that have a `MATH` table, on a target with the quirk variant `variant`.
    let distances = |equation: &str, variant: ScriptRoom| {
        let body = format!(
            r#"{}<w:p><w:r><w:t>A</w:t></w:r><m:oMath xmlns:m="{math}">{equation}</m:oMath></w:p>{}"#,
            p("Top"),
            p("End")
        );
        let (device, quirks) = testing::on_base_with(|p| p.with_variant(variant));
        let shaper = ShaperSettings::base_with(|p| p.with_variant(variant));
        let target = (device, quirks, crate::layout::EarlierPass::default());
        let fonts = (&FakeMath as &dyn crate::Fonts, shaper);
        let pass = testing::pass_on(
            &body,
            ("", None),
            None,
            Numbering::default(),
            target,
            &fonts,
        );
        let line = find(&pass.list, 'A').2;
        (
            line - find(&pass.list, 'T').2,
            find(&pass.list, 'E').2 - line,
        )
    };
    let plain = distances(&r("x"), ScriptRoom::FontLines);
    let superscript = format!(
        "<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>",
        r("x"),
        r("x")
    );
    let subscript = format!(
        "<m:sSub><m:e>{}</m:e><m:sub>{}</m:sub></m:sSub>",
        r("x"),
        r("(")
    );
    // The other variant gives neither the base run nor the scripts room of their own.
    assert_eq!(distances(&superscript, ScriptRoom::FontLines), plain);
    assert_eq!(distances(&subscript, ScriptRoom::FontLines), plain);
    // Under `ScriptRoom::Ink`, a base run in a font with a `MATH` table also expands the line's
    // ascent by its ink plus `MathLeading` (700/1000 * 10 + 150/1000 * 10 = 8.5 pt > 8 pt), while
    // `x`'s descent stays within the line's descent.
    let ink_plain = distances(&r("x"), ScriptRoom::Ink);
    assert!(
        ink_plain.0 > plain.0 && ink_plain.1 == plain.1,
        "{ink_plain:?} {plain:?}"
    );
    // At 10 pt, the scripts are at 7 pt. The superscript rises 750/2048 of 10 pt, to the
    // nearest dot, and its ink reaches 700/1000 of 7 pt above its baseline, with MathLeading,
    // 150/1000 of 10 pt, over it: beyond the line's ascent of 8 pt. The subscript drops
    // 418/2048 of 10 pt, and its parenthesis reaches 250/1000 of 7 pt below its baseline:
    // beyond the line's descent of 2 pt. Each other side keeps the room of the font's lines.
    // The baselines lie on whole dots, so each distance is within a dot of its room.
    let pt = |points: i64| points * Length::UNITS_PER_POINT;
    let dots = |units: i64| f_office_units::div_round(units, DOT);
    let rise = dots(f_office_units::div_round(pt(10) * 750, 2048)) * DOT;
    let above = rise + pt(7) * 7 / 10 + pt(10) * 15 / 100 - pt(8);
    let drop = dots(f_office_units::div_round(pt(10) * 418, 2048)) * DOT;
    let below = drop + pt(7) / 4 - pt(2);
    let (up, down) = distances(&superscript, ScriptRoom::Ink);
    assert!(
        (up - plain.0 - dots(above)).abs() <= 1,
        "{up} {plain:?} {above}"
    );
    assert!((down - ink_plain.1).abs() <= 1, "{down} {ink_plain:?}");
    let (up, down) = distances(&subscript, ScriptRoom::Ink);
    assert!((up - ink_plain.0).abs() <= 1, "{up} {ink_plain:?}");
    assert!(
        (down - plain.1 - dots(below)).abs() <= 1,
        "{down} {plain:?} {below}"
    );
}

#[test]
fn an_inline_object_moves_with_its_raised_or_lowered_run_and_its_line_holds_it() {
    use crate::ns::{A, WP, WPS};
    // A shape 30 pt tall in a run raised by `half_points`, beside a letter of the fake font at
    // 10 pt (8 pt above the baseline and 2 pt below it), above a paragraph of another letter:
    // the baselines of both letters in device dots, and the top of the shape in units.
    let laid = |half_points: i64| {
        let body = format!(
            r#"<w:p><w:r><w:rPr><w:position w:val="{half_points}"/></w:rPr><w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="127000" cy="381000"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/><a:ln w="12700"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r><w:r><w:t>a</w:t></w:r></w:p>{}"#,
            p("b")
        );
        let list = lay_out(&body, "", None);
        (
            find(&list, 'a').2,
            find(&list, 'b').2,
            testing::shape_top(&list),
        )
    };
    // The test device has dots of 0.24 pt.
    let six_points = 25;
    let (a, b, top) = laid(0);
    // Lowered by 6 pt, the shape reaches 24 pt above the baseline and 6 pt below it: the
    // baseline rises by 6 pt, and the line ends at the shape's bottom, 2 pt above the plain
    // line's end below the letter's descent. The shape stays where it was.
    let (lowered_a, lowered_b, lowered_top) = laid(-12);
    assert_eq!(lowered_a, a - six_points);
    assert_eq!(lowered_b, b - 8);
    assert_eq!(lowered_top, top);
    // Lowered by 12 pt, the baseline rises by 12 pt, and the line still ends at the shape's
    // bottom.
    let (deeper_a, deeper_b, _) = laid(-24);
    assert_eq!((deeper_a, deeper_b), (a - 2 * six_points, lowered_b));
    // Raised by 6 pt, it reaches 36 pt above the baseline: the baseline and the next line go
    // down by 6 pt, and the shape stays at the line's top.
    let (raised_a, raised_b, raised_top) = laid(12);
    assert_eq!(raised_a, a + six_points);
    assert_eq!(raised_b, b + six_points);
    assert_eq!(raised_top, top);
}

#[test]
fn a_lowered_object_in_multiple_spacing_keeps_the_extra_space_below_its_depth() {
    use crate::ns::{A, WP, WPS};
    // A shape 8 pt tall in a run lowered by `half_points`, beside a letter of the fake font at
    // 10 pt (8 pt above the baseline and 2 pt below it), in a paragraph of spacing 1.5, above a
    // paragraph of another letter: the baselines of both letters in device dots.
    let laid = |half_points: i64| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:position w:val="{half_points}"/></w:rPr><w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="127000" cy="101600"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r><w:r><w:t>a</w:t></w:r></w:p>{}"#,
            p("b")
        );
        let list = lay_out(&body, "", None);
        (find(&list, 'a').2, find(&list, 'b').2)
    };
    // The test device has dots of 0.24 pt.
    let six_points = 25;
    let (a, b) = laid(0);
    // Lowered by 8 pt, the shape reaches 6 pt below the letter's descent: the baseline stays,
    // and the next line goes down by those 6 pt, as the half line of spacing 1.5 stays below
    // the shape.
    let (lowered_a, lowered_b) = laid(-16);
    assert_eq!(lowered_a, a);
    assert!((lowered_b - b - six_points).abs() <= 1, "{b} {lowered_b}");
}

/// A paragraph of automatic spacing `line` that holds an inline shape 10 pt wide and `height`
/// EMU tall, in a run lowered by `lowered` half-points where given, then the letter `letter` in a
/// run of its own where given.
fn shape_paragraph(line: u32, lowered: Option<i32>, height: i64, letter: Option<char>) -> String {
    use crate::ns::{A, WP, WPS};
    let run = lowered.map_or_else(String::new, |half_points| {
        format!(r#"<w:rPr><w:position w:val="-{half_points}"/></w:rPr>"#)
    });
    let after = letter.map_or_else(String::new, |c| format!("<w:r><w:t>{c}</w:t></w:r>"));
    format!(
        r#"<w:p><w:pPr><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr><w:r>{run}<w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="127000" cy="{height}"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>{after}</w:p>"#
    )
}

/// The baselines of the letters `a` and `b` of `body` in device dots, laid out with the variant
/// `rule` of `ObjectAscent`, and with the part of a multiple spacing above single spacing below
/// the line's descent.
fn ascent_baselines(body: &str, rule: crate::quirks::ObjectAscent) -> (i64, i64) {
    use crate::quirks::MultipleBaseline;
    let target = testing::on_base_with(|p| {
        p.with_variant(rule)
            .with_variant(MultipleBaseline::DescentAboveExtra)
    });
    let list = testing::pass_with(body, (NORMAL, None), None, Numbering::default(), target);
    (find(&list.list, 'a').2, find(&list.list, 'b').2)
}

#[test]
fn a_lowered_object_above_the_ascent_moves_the_baseline_where_the_target_counts_the_ascent() {
    use crate::quirks::ObjectAscent::{Ascent, SingleLine};
    // A shape 11.5 pt tall in a run lowered by 2 pt, beside a letter of the fake font at 10 pt
    // (8 pt above the baseline and 2 pt below it), in a paragraph of automatic spacing `line`,
    // above a paragraph of another letter: its part above the baseline, 9.5 pt, is taller than
    // the letter's ascent and shorter than its single line of 10 pt.
    let laid = |rule, line: u32| {
        let body = format!(
            "{}{}",
            shape_paragraph(line, Some(4), 146_050, Some('a')),
            p("b")
        );
        ascent_baselines(&body, rule)
    };
    // Counted against the ascent, the part puts the baseline 1.5 pt (6.25 dots of the test
    // device) lower, and the next line goes 1.5 pt down too: in single spacing, and unscaled in
    // spacing above it.
    for line in [240, 276, 480] {
        let (a, b) = laid(SingleLine, line);
        let (counted_a, counted_b) = laid(Ascent, line);
        assert!((counted_a - a - 6).abs() <= 1, "{line}: {a} {counted_a}");
        assert!((counted_b - b - 6).abs() <= 1, "{line}: {b} {counted_b}");
    }
}

#[test]
fn an_object_not_lowered_above_the_ascent_moves_the_baseline_where_the_target_counts_the_ascent() {
    use crate::quirks::ObjectAscent::{Ascent, SingleLine};
    // A shape 9.5 pt tall in a run that is not lowered, beside a letter of the fake font at
    // 10 pt, in a paragraph of automatic spacing `line`, above a paragraph of another letter:
    // the shape is taller than the letter's ascent and shorter than its single line.
    let laid = |rule, line: u32| {
        let body = format!(
            "{}{}",
            shape_paragraph(line, None, 120_650, Some('a')),
            p("b")
        );
        ascent_baselines(&body, rule)
    };
    // Counted against the ascent, the shape moves both baselines 1.5 pt down, unscaled.
    for line in [240, 276, 480] {
        let (a, b) = laid(SingleLine, line);
        let (counted_a, counted_b) = laid(Ascent, line);
        assert!((counted_a - a - 6).abs() <= 1, "{line}: {a} {counted_a}");
        assert!((counted_b - b - 6).abs() <= 1, "{line}: {b} {counted_b}");
    }
}

#[test]
fn an_object_not_lowered_alone_on_its_line_keeps_the_single_line_where_the_target_counts_the_ascent()
 {
    use crate::quirks::ObjectAscent::{Ascent, SingleLine};
    // The same shape alone in its paragraph, whose mark takes the fake font at 10 pt, between
    // two paragraphs of a letter: the line of the shape does not grow on either variant.
    for line in [240, 360, 480] {
        let body = format!(
            "{}{}{}",
            p("a"),
            shape_paragraph(line, None, 120_650, None),
            p("b")
        );
        assert_eq!(
            ascent_baselines(&body, SingleLine),
            ascent_baselines(&body, Ascent),
            "{line}"
        );
    }
}

fn inline_rect_xml(cy: i64) -> String {
    use crate::ns::{A, WP, WPS};
    format!(
        r#"<w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="127000" cy="{cy}"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#
    )
}

#[test]
fn at_least_text_with_inline_object_keeps_descent_below_baseline() {
    use crate::quirks::ObjectAscent::{Ascent, SingleLine};
    // Fake font at 10 pt has ascent 8 pt and descent 2 pt (1 pt = 4.1667 dots on the test device).
    let at_least_para = |twips: u32, cy: i64, text: Option<char>| {
        let after = text.map_or_else(String::new, |c| format!("<w:r><w:t>{c}</w:t></w:r>"));
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="{twips}" w:lineRule="atLeast"/></w:pPr><w:r>{}</w:r>{after}</w:p>"#,
            inline_rect_xml(cy)
        )
    };
    // Tall 20 pt (254_000 EMU) inline object + text under atLeast 10 pt (200) and 21 pt (420):
    // line height is 20 + 2 = 22 pt (baseline 20 pt), while atLeast 25 pt (500) keeps 25 pt
    // (baseline 23 pt, 3 pt = 12.5 dots deeper).
    let (a10, b10) = ascent_baselines(
        &format!("{}{}", at_least_para(200, 254_000, Some('a')), p("b")),
        Ascent,
    );
    let (a21, b21) = ascent_baselines(
        &format!("{}{}", at_least_para(420, 254_000, Some('a')), p("b")),
        Ascent,
    );
    let (a25, b25) = ascent_baselines(
        &format!("{}{}", at_least_para(500, 254_000, Some('a')), p("b")),
        Ascent,
    );
    assert_eq!(
        (a10, b10),
        (a21, b21),
        "atLeast 10 pt and 21 pt both grow to H + descent"
    );
    assert!(
        (a25 - a10 - 12).abs() <= 1,
        "atLeast 25 pt sits 3 pt deeper: {a10} -> {a25}"
    );
    assert!(
        (b25 - b10 - 12).abs() <= 1,
        "follower sits 3 pt deeper: {b10} -> {b25}"
    );

    // Alone without text under atLeast 21 pt (420): no text descent is added, so it is 1 pt
    // shorter than the 22 pt text+object line.
    let (_, b_alone) = ascent_baselines(
        &format!("{}{}{}", p("a"), at_least_para(420, 254_000, None), p("b")),
        Ascent,
    );
    let (_, b_with_text) = ascent_baselines(
        &format!(
            "{}{}{}",
            p("a"),
            at_least_para(420, 254_000, Some('x')),
            p("b")
        ),
        Ascent,
    );
    assert!(
        (b_with_text - b_alone - 4).abs() <= 1,
        "text+object adds descent (22 pt) over object alone (21 pt): {b_alone} vs {b_with_text}"
    );

    // Intermediate 9.5 pt (120_650 EMU) object + text under atLeast 5 pt (100) and 11 pt (220):
    // under ObjectAscent::Ascent the line grows to 9.5 + 2 = 11.5 pt.
    for (twips, expected_dots) in [(100, 6), (220, 2)] {
        let body = format!("{}{}", at_least_para(twips, 120_650, Some('a')), p("b"));
        let (a_single, b_single) = ascent_baselines(&body, SingleLine);
        let (a_ascent, b_ascent) = ascent_baselines(&body, Ascent);
        assert!(
            (a_ascent - a_single - expected_dots).abs() <= 1,
            "{twips}: {a_single} -> {a_ascent}"
        );
        assert!(
            (b_ascent - b_single - expected_dots).abs() <= 1,
            "{twips}: {b_single} -> {b_ascent}"
        );
    }
}

#[test]
fn sub_single_auto_and_raised_inline_object_above_ascent_rise_with_text_only() {
    use crate::quirks::ObjectAscent::{Ascent, SingleLine};
    // Sub-single multiple spacing (0.75x = 180) with a 9.5 pt object beside text:
    // ObjectAscent::Ascent adds the 1.5 pt rise (~6 dots) unscaled.
    let sub_single = format!(
        "{}{}",
        shape_paragraph(180, None, 120_650, Some('a')),
        p("b")
    );
    let (a_s, b_s) = ascent_baselines(&sub_single, SingleLine);
    let (a_a, b_a) = ascent_baselines(&sub_single, Ascent);
    assert!((a_a - a_s - 6).abs() <= 1, "sub-single a: {a_s} -> {a_a}");
    assert!((b_a - b_s - 6).abs() <= 1, "sub-single b: {b_s} -> {b_a}");

    // Raised +1.5 pt (w:position 3) 8 pt object (top 9.5 pt > ascent 8 pt):
    // rises with text, does not rise when alone on its line.
    let raised_para = |text: Option<char>| {
        let after = text.map_or_else(String::new, |c| format!("<w:r><w:t>{c}</w:t></w:r>"));
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:position w:val="3"/></w:rPr>{}</w:r>{after}</w:p>"#,
            inline_rect_xml(101_600)
        )
    };
    let with_text = format!("{}{}", raised_para(Some('a')), p("b"));
    let (first_single, next_single) = ascent_baselines(&with_text, SingleLine);
    let (first_ascent, next_ascent) = ascent_baselines(&with_text, Ascent);
    assert!(
        (first_ascent - first_single - 6).abs() <= 1,
        "raised with text a: {first_single} -> {first_ascent}"
    );
    assert!(
        (next_ascent - next_single - 6).abs() <= 1,
        "raised with text b: {next_single} -> {next_ascent}"
    );

    let alone = format!("{}{}{}", p("a"), raised_para(None), p("b"));
    assert_eq!(
        ascent_baselines(&alone, SingleLine),
        ascent_baselines(&alone, Ascent),
        "raised object alone does not lift the line"
    );
}

#[test]
fn object_run_face_sizes_short_inline_objects_in_mode_15_only() {
    use crate::quirks::ObjectLineMultiple::{Mark, ObjectRun};
    let layout_baselines =
        |body: &str, variant: crate::quirks::ObjectLineMultiple, mode: Option<u32>| {
            let target = testing::on_base_with(|p| p.with_variant(variant));
            let pass = testing::pass_with(body, (NORMAL, mode), None, Numbering::default(), target);
            (find(&pass.list, 'a').2, find(&pass.list, 'b').2)
        };
    // The fake font has single line equal to font size (ascent 80%, descent 20%).
    // 1. Short object (4 pt = 50_800 EMU) alone in a 10 pt run under a 20 pt mark:
    //    mode 15 ObjectRun uses 10 pt; mode 14 and Mark use 20 pt.
    let short_alone = format!(
        r#"{}<w:p><w:pPr><w:rPr><w:sz w:val="40"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="20"/></w:rPr>{}</w:r></w:p>{}"#,
        p("a"),
        inline_rect_xml(50_800),
        p("b")
    );
    let (a15, b15) = layout_baselines(&short_alone, ObjectRun, Some(15));
    let (a14, b14) = layout_baselines(&short_alone, ObjectRun, Some(14));
    let (amk, bmk) = layout_baselines(&short_alone, Mark, Some(15));
    assert_eq!((a14, b14), (amk, bmk));
    // 10 pt shorter on the 300 dpi (0.24 pt/dot) test device is ~41-42 dots.
    assert!((b14 - b15 - 42).abs() <= 1, "{a15} {b15} vs {a14} {b14}");

    // 2. Medium object (16 pt = 203_200 EMU) alone in a 10 pt run under a 20 pt mark:
    //    mode 15 ObjectRun uses 16 pt (4 pt shorter than 20 pt mark = ~16-17 dots).
    let med_alone = format!(
        r#"{}<w:p><w:pPr><w:rPr><w:sz w:val="40"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="20"/></w:rPr>{}</w:r></w:p>{}"#,
        p("a"),
        inline_rect_xml(203_200),
        p("b")
    );
    let (_, b15_m) = layout_baselines(&med_alone, ObjectRun, Some(15));
    let (_, b14_m) = layout_baselines(&med_alone, ObjectRun, Some(14));
    assert!((b14_m - b15_m - 17).abs() <= 1, "{b15_m} vs {b14_m}");

    // 3. Short object (4 pt) in a 20 pt run beside 10 pt text at 1.5x spacing:
    //    mode 15 ObjectRun expands the single line to 20 pt (30 pt at 1.5x) while keeping the
    //    10 pt text descent (baseline 18 pt below top = 10 pt lower than mode 14's 8 pt).
    let beside_text = format!(
        r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>a</w:t></w:r><w:r><w:rPr><w:sz w:val="40"/></w:rPr>{}</w:r></w:p>{}"#,
        inline_rect_xml(50_800),
        p("b")
    );
    let (first_15, next_15) = layout_baselines(&beside_text, ObjectRun, Some(15));
    let (first_14, next_14) = layout_baselines(&beside_text, ObjectRun, Some(14));
    // Baseline moves down 10 pt (~42 dots); next line moves down 15 pt (30 - 15 = 15 pt ~ 62-63 dots).
    assert!(
        (first_15 - first_14 - 42).abs() <= 1,
        "{first_15} vs {first_14}"
    );
    assert!(
        (next_15 - next_14 - 63).abs() <= 1,
        "{next_15} vs {next_14}"
    );
}

#[test]
fn wrapped_tall_inline_object_omits_multiple_spacing_before_mode_15() {
    use crate::ns::{A, WP, WPS};
    use crate::quirks::ObjectLineMultiple::ObjectRun;
    let wide = format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="{WP}" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="5300000" cy="1270000"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    );
    let lay = |body: &str, mode: u32| {
        let target = testing::on_base_with(|p| p.with_variant(ObjectRun));
        testing::pass_with(
            body,
            (NORMAL, Some(mode)),
            None,
            Numbering::default(),
            target,
        )
        .list
    };
    let wrapped = |line: u32| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr>{wide}<w:r><w:t>cccccccccccc</w:t></w:r></w:p>"#
        )
    };
    let br_after = format!(
        r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr>{wide}<w:r><w:br/></w:r><w:r><w:t>cccccccccccc</w:t></w:r></w:p>"#
    );
    let standalone = format!(
        r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr>{wide}</w:p><w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:t>cccccccccccc</w:t></w:r></w:p>"#
    );

    // Mode 14 soft-wrapped tall inline object omits extra 1.5x spacing (matches 1.0x single).
    let m14_wrap = find(&lay(&wrapped(360), 14), 'c').2;
    let m14_single = find(&lay(&wrapped(240), 14), 'c').2;
    assert_eq!(m14_wrap, m14_single, "{m14_wrap} vs {m14_single}");

    // Mode 15 wrapped, mode 14 explicit <w:br/>, mode 14 standalone paragraph, and mode 14
    // wrapped lines that also hold a tab or space all keep 1.5x.
    let tab_before = format!(
        r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:tab/></w:r>{wide}<w:r><w:t>cccccccccccc</w:t></w:r></w:p>"#
    );
    let space_after = format!(
        r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/></w:pPr>{wide}<w:r><w:t xml:space="preserve"> cccccccccccc</w:t></w:r></w:p>"#
    );
    let m15_wrap = find(&lay(&wrapped(360), 15), 'c').2;
    let m14_br = find(&lay(&br_after, 14), 'c').2;
    let m14_alone = find(&lay(&standalone, 14), 'c').2;
    let m14_tab = find(&lay(&tab_before, 14), 'c').2;
    let m14_space = find(&lay(&space_after, 14), 'c').2;
    assert!(m15_wrap > m14_wrap, "{m15_wrap} vs {m14_wrap}");
    assert_eq!(m14_br, m15_wrap);
    assert_eq!(m14_alone, m15_wrap);
    assert_eq!(m14_tab, m15_wrap);
    assert_eq!(m14_space, m15_wrap);
}

fn lowered_object_beside_text(spacing: &str, pos: i32, mode: u32) -> (i64, i64) {
    use crate::quirks::ObjectLineMultiple::ObjectRun;
    let body = format!(
        r#"<w:p><w:pPr>{spacing}</w:pPr><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>a</w:t></w:r><w:r><w:rPr><w:sz w:val="40"/><w:position w:val="{pos}"/></w:rPr>{}</w:r></w:p>{}"#,
        inline_rect_xml(127_000),
        p("b")
    );
    let target = testing::on_base_with(|p| p.with_variant(ObjectRun));
    let pass = testing::pass_with(
        &body,
        (NORMAL, Some(mode)),
        None,
        Numbering::default(),
        target,
    );
    (find(&pass.list, 'a').2, find(&pass.list, 'b').2)
}

#[test]
fn lowered_object_run_shares_expanded_line_height_beside_text() {
    // 10 pt text (ascent 8, descent 2) beside a 10 pt inline rect in a 20 pt run (single 20).
    let (a0, b0) = lowered_object_beside_text("", 0, 15);
    // Lowered 6 pt (pos -12): baseline rises 4 pt (~17 dots) while total height stays 20 pt.
    let (a6, b6) = lowered_object_beside_text("", -12, 15);
    assert!((a0 - a6 - 17).abs() <= 1, "{a0} vs {a6}");
    assert_eq!(b6, b0);
    // Lowered 15 pt (pos -30): clamped at text ascent 8 pt (10 pt higher, ~42 dots),
    // total height grows by 3 pt (~13 dots) to 23 pt.
    let (a15, b15) = lowered_object_beside_text("", -30, 15);
    assert!((a0 - a15 - 42).abs() <= 1, "{a0} vs {a15}");
    assert!((b15 - b0 - 13).abs() <= 1, "{b15} vs {b0}");
}

#[test]
fn lowered_object_run_at_least_and_mode_14() {
    let at_least = r#"<w:spacing w:line="600" w:lineRule="atLeast"/>"#;
    let (al0, bl0) = lowered_object_beside_text(at_least, 0, 15);
    let (al6, bl6) = lowered_object_beside_text(at_least, -12, 15);
    assert!((al0 - al6 - 17).abs() <= 1, "{al0} vs {al6}");
    assert_eq!(bl6, bl0);
    // Mode 14 ignores the object run face: baseline stays at text ascent (8 pt), height 14 pt.
    let (_, b0) = lowered_object_beside_text("", 0, 15);
    let (a15, _) = lowered_object_beside_text("", -30, 15);
    let (a14, b14) = lowered_object_beside_text("", -12, 14);
    assert!((a14 - a15).abs() <= 1, "{a14} vs {a15}");
    assert!((b0 - b14 - 25).abs() <= 1, "{b0} vs {b14}");
}

#[test]
fn lowered_object_run_shares_single_line_when_alone() {
    use crate::quirks::ObjectLineMultiple::ObjectRun;
    let rect = inline_rect_xml(127_000);
    let next_y = |pos: i32| {
        let body = format!(
            r#"<w:p><w:r><w:rPr><w:sz w:val="40"/><w:position w:val="{pos}"/></w:rPr>{rect}</w:r></w:p>{}"#,
            p("b")
        );
        let target = testing::on_base_with(|p| p.with_variant(ObjectRun));
        let pass = testing::pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        );
        find(&pass.list, 'b').2
    };
    // 20 pt run (ascent 16, descent 4) with a 10 pt rect lowered by 6 pt stays 20 pt tall.
    assert_eq!(next_y(-12), next_y(0));
}

#[test]
fn pre_mode_15_object_line_uses_non_trailing_blank_faces() {
    use crate::quirks::ObjectLineMultiple::ObjectRun;
    let rect = inline_rect_xml(1_270_000);
    let pic = format!(r#"<w:r><w:rPr><w:sz w:val="56"/></w:rPr>{rect}</w:r>"#);
    let sp = r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t xml:space="preserve"> </w:t></w:r>"#;
    let tab = r#"<w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:tab/></w:r>"#;

    let next_y = |mode: Option<u32>, runs: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="360" w:lineRule="auto"/><w:rPr><w:sz w:val="56"/></w:rPr></w:pPr>{runs}</w:p>{}"#,
            p("b")
        );
        let target = testing::on_base_with(|p| p.with_variant(ObjectRun));
        let pass = testing::pass_with(&body, (NORMAL, mode), None, Numbering::default(), target);
        find(&pass.list, 'b').2
    };

    let between = format!("{pic}{sp}{pic}");
    let leading = format!("{sp}{pic}");
    let trailing = format!("{pic}{sp}");
    let tab_between = format!("{pic}{tab}{pic}");
    let tab_trailing = format!("{pic}{tab}");

    let y_between_11 = next_y(Some(11), &between);
    let y_alone_11 = next_y(Some(11), &pic);
    assert!(y_alone_11 - y_between_11 > 20);
    for (mode, runs, expect) in [
        (Some(14), between.as_str(), y_between_11),
        (None, between.as_str(), y_between_11),
        (Some(11), leading.as_str(), y_between_11),
        (Some(11), tab_between.as_str(), y_between_11),
        (Some(11), trailing.as_str(), y_alone_11),
        (Some(11), tab_trailing.as_str(), y_alone_11),
        (Some(15), between.as_str(), y_alone_11),
    ] {
        assert_eq!(next_y(mode, runs), expect, "mode={mode:?}");
    }
}

#[test]
fn a_shifted_run_adds_its_shift_once_in_multiple_spacing_where_the_target_counts_it_once() {
    use crate::quirks::RaisedRunSpacing::{Once, Scaled};
    // A letter of the fake font at 10 pt (8 pt above the baseline and 2 pt below it) and one in
    // a run raised or lowered by `half_points`, in a paragraph of spacing `line`, above a
    // paragraph of another letter: the baselines of both letters in device dots.
    let laid = |rule, line: u32, half_points: i32| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr><w:r><w:t>a</w:t></w:r><w:r><w:rPr><w:position w:val="{half_points}"/></w:rPr><w:t>c</w:t></w:r></w:p>{}"#,
            p("b")
        );
        let target = testing::on_base_with(|p| p.with_variant(rule));
        let list = testing::pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        (find(&list.list, 'a').2, find(&list.list, 'b').2)
    };
    // The test device has dots of 0.24 pt, so 3 pt are 12.5 dots.
    for half_points in [6, -6] {
        // In single spacing the variants agree.
        assert_eq!(laid(Scaled, 240, half_points), laid(Once, 240, half_points));
        // In double spacing, a raising or lowering of 3 pt comes twice when the spacing scales
        // it and once when it does not: the first letter stays, and the next paragraph comes
        // 3 pt higher.
        let (a, b) = laid(Scaled, 480, half_points);
        let (once_a, once_b) = laid(Once, 480, half_points);
        assert_eq!(once_a, a, "{half_points}");
        assert!((b - once_b - 12).abs() <= 1, "{half_points}: {b} {once_b}");
    }
    // A paragraph whose text is all lowered alike has no shift room: the variants agree.
    let alike = |rule| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="480" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:position w:val="-6"/></w:rPr><w:t>ac</w:t></w:r></w:p>{}"#,
            p("b")
        );
        let target = testing::on_base_with(|p| p.with_variant(rule));
        let list = testing::pass_with(&body, (NORMAL, None), None, Numbering::default(), target);
        (find(&list.list, 'a').2, find(&list.list, 'b').2)
    };
    assert_eq!(alike(Scaled), alike(Once));
}

/// [`Fake`] fonts in which the family `Fake Deep` ascends 600 of the em's 1000 units and
/// descends 400: its single line is as tall as the others', and lies lower.
struct FakeDeep;

impl crate::Fonts for FakeDeep {
    fn face(
        &self,
        family: &f_office_fonts::FamilyName,
        bold: bool,
        italic: bool,
    ) -> Option<crate::ChosenFace> {
        let mut face = Fake.face(family, bold, italic)?;
        if family.is("Fake Deep") {
            face.font = f_office_fonts::FontId::from_index(face.font.index() + 4);
            let metrics = &mut face.metrics;
            (metrics.hhea_ascender, metrics.hhea_descender) = (600, -400);
            (metrics.line_top, metrics.script_top, metrics.descent) = (600, 600, 400);
        }
        Some(face)
    }

    fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
        Fake.glyph(font, ch)
    }

    fn advance(&self, font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
        Fake.advance(font, glyph)
    }
}

#[test]
fn a_line_of_two_fonts_adds_its_face_room_once_in_multiple_spacing_where_the_target_counts_it_once()
{
    use crate::quirks::FaceRoomSpacing::{Once, Scaled};
    // A letter of the fake font at 10 pt (8 pt above the baseline and 2 pt below it) and one of
    // `second` at 10 pt, in a paragraph of spacing `line`, above a paragraph of another letter:
    // the baselines of both letters in device dots.
    let laid = |rule, line: u32, second: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr><w:r><w:t>a</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="{second}" w:hAnsi="{second}"/></w:rPr><w:t>c</w:t></w:r></w:p>{}"#,
            p("b")
        );
        let (device, quirks) = testing::on_base_with(|p| p.with_variant(rule));
        let target = (device, quirks, crate::layout::EarlierPass::default());
        let fonts = (&FakeDeep as &dyn crate::Fonts, ShaperSettings::base());
        let list = testing::pass_on(
            &body,
            (NORMAL, None),
            None,
            Numbering::default(),
            target,
            &fonts,
        );
        (find(&list.list, 'a').2, find(&list.list, 'b').2)
    };
    // The box of the two faces is 12 pt, 8 pt above the baseline and 4 pt below it, and the
    // single line of each is 10 pt, so the face room is 2 pt. The test device has dots of
    // 0.24 pt, so 2 pt are 8.33 dots.
    // In single spacing the variants agree.
    assert_eq!(laid(Scaled, 240, "Fake Deep"), laid(Once, 240, "Fake Deep"));
    // In double spacing, the room comes twice when the spacing scales it and once when it does
    // not: the first letter stays, and the next paragraph comes 2 pt higher.
    let (a, b) = laid(Scaled, 480, "Fake Deep");
    let (once_a, once_b) = laid(Once, 480, "Fake Deep");
    assert_eq!(once_a, a);
    assert!((b - once_b - 8).abs() <= 1, "{b} {once_b}");
    // Two faces of one shape have no face room: the variants agree.
    assert_eq!(laid(Scaled, 480, "Other"), laid(Once, 480, "Other"));
}

const MATH: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

/// A math run of `text`.
fn math_run(text: &str) -> String {
    format!("<m:r><m:t>{text}</m:t></m:r>")
}

/// The display list of a 10 pt line of text with the equation `equation`, with the fonts
/// `fonts`.
fn equation_list(equation: &str, fonts: &dyn crate::Fonts) -> DisplayList {
    equation_list_on(equation, fonts, crate::profile::Profile::clone)
}

/// The display list of a 10 pt line of text with the equation `equation`, with the fonts
/// `fonts`, on the test device with the quirk variants of `change`, in the layout and in the
/// shaper alike.
fn equation_list_on(
    equation: &str,
    fonts: &dyn crate::Fonts,
    change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
) -> DisplayList {
    let body = format!(
        r#"<w:p><w:r><w:t>A</w:t></w:r><m:oMath xmlns:m="{MATH}">{equation}</m:oMath></w:p>"#
    );
    let profile = change(&crate::profile::Profile::base());
    let target = (
        profile.device(),
        profile.quirks(),
        crate::layout::EarlierPass::default(),
    );
    let fonts = (fonts, ShaperSettings::base_with(|_| profile.clone()));
    testing::pass_on(
        &body,
        ("", None),
        None,
        Numbering::default(),
        target,
        &fonts,
    )
    .list
}

/// The display list of the equation `equation` as a display, with the fonts [`FakeMath`].
fn display_equation_list(equation: &str) -> DisplayList {
    let body = format!(
        r#"<w:p><m:oMathPara xmlns:m="{MATH}"><m:oMath>{equation}</m:oMath></m:oMathPara></w:p>"#
    );
    let (device, quirks) = testing::on_base();
    let target = (device, quirks, crate::layout::EarlierPass::default());
    let fonts = (&FakeMath as &dyn crate::Fonts, ShaperSettings::base());
    testing::pass_on(
        &body,
        ("", None),
        None,
        Numbering::default(),
        target,
        &fonts,
    )
    .list
}

/// The glyph ID of the first root sign of a display list.
fn root_sign_glyph(list: &DisplayList) -> Option<u32> {
    list.pages()[0]
        .painted()
        .into_iter()
        .find_map(|item| match item {
            f_office_paint::Painted::Glyphs(run) => run
                .glyphs
                .iter()
                .find(|g| run.glyph_text(g).unwrap().starts_with('\u{221A}'))
                .map(|g| g.id),
            _ => None,
        })
}

/// A length in whole points, in units.
fn points(points: i64) -> i64 {
    points * Length::UNITS_PER_POINT
}

/// A length in units, to the nearest device dot.
fn nearest_dots(units: i64) -> i64 {
    f_office_units::div_round(units, DOT)
}

#[test]
fn draws_a_root_sign_with_a_bar_over_its_element() {
    let root = format!("<m:rad><m:e>{}</m:e></m:rad>", math_run("x"));
    let list = equation_list(&root, &FakeMath);
    // x's ink, from 0 to 7 pt, with the gap of 1 pt and the bar of 0.5 pt, needs 8.5 pt: the
    // root sign's own glyph, 10 pt tall, draws.
    assert_eq!(root_sign_glyph(&list), Some(0x221A));
    // The bar runs from the end of the sign over x's advance, 5 pt, 0.5 pt thick, with its top
    // at the top of the sign's ink, 7.5 pt above the sign's baseline. The rectangles' edges are
    // in whole dots, down.
    let (_, sign_x, sign_line) = find(&list, '\u{221A}');
    let (_, x_at, _) = find(&list, '\u{1D465}');
    assert_eq!(x_at, sign_x + points(5));
    let [(left, top, width, height)] = testing::rects(&list, 0)[..] else {
        panic!("not one bar");
    };
    assert_eq!((left, width), (x_at / DOT, points(5) / DOT));
    assert_eq!(height, nearest_dots(points(1) / 2));
    let bar_top = sign_line - nearest_dots(points(15) / 2);
    assert!((top - bar_top).abs() <= 1, "{top} {bar_top}");
    // The middle of the sign's ink, 2.5 pt above its baseline, lies the bar's thickness above
    // the middle of the element's height, from 0 to 7 pt: the sign rises 1.5 pt.
    let rise = find(&list, 'A').2 - sign_line;
    assert!((rise - nearest_dots(points(3) / 2)).abs() <= 1, "{rise}");
}

#[test]
fn picks_the_root_sign_with_the_display_gap_at_the_outermost_level_of_a_display() {
    let root = format!("<m:rad><m:e>{}</m:e></m:rad>", math_run("x"));
    // x's ink, from 0 to 7 pt, with the bar of 0.5 pt: inside a line of text, with the gap of
    // 1 pt, it needs 8.5 pt and the sign's own glyph, 10 pt tall, draws; in a display, with the
    // display's gap of 4 pt, it needs 11.5 pt and the variant 16 pt tall draws.
    assert_eq!(
        root_sign_glyph(&equation_list(&root, &FakeMath)),
        Some(0x221A)
    );
    assert_eq!(root_sign_glyph(&display_equation_list(&root)), Some(8000));
    // A root in a display fraction's numerator stands in text style and keeps the line's gap.
    let x = math_run("x");
    let fraction = format!("<m:f><m:num>{root}</m:num><m:den>{x}</m:den></m:f>");
    assert_eq!(
        root_sign_glyph(&display_equation_list(&fraction)),
        Some(0x221A)
    );
}

#[test]
fn raises_a_display_root_sign_to_keep_the_display_gap_over_its_element() {
    let root = format!("<m:rad><m:e>{}</m:e></m:rad>", math_run("("));
    // The parenthesis's ink, from -2.5 to 7.5 pt, needs the variant 16 pt tall, with ink from
    // -5 to 11 pt, inside a line of text and in a display. The sign's place puts the middle of
    // its ink, 3 pt above its baseline, the bar's thickness above the element's middle, at 3 pt:
    // the sign stays on the element's baseline, and the bar's bottom lies 3 pt over the
    // element's top.
    let inline = equation_list(&root, &FakeMath);
    let rise = find(&inline, '(').2 - find(&inline, '\u{221A}').2;
    assert!(rise.abs() <= 1, "{rise}");
    // In a display that leaves less than the display's gap of 4 pt, so the sign rises 1 pt.
    let display = display_equation_list(&root);
    let rise = find(&display, '(').2 - find(&display, '\u{221A}').2;
    assert!((rise - nearest_dots(points(1))).abs() <= 1, "{rise}");
}

#[test]
fn measures_a_radical_in_a_radical_to_the_white_space_over_its_bar() {
    let inner = format!("<m:rad><m:e>{}</m:e></m:rad>", math_run("x"));
    let list = display_equation_list(&format!("<m:rad><m:e>{inner}</m:e></m:rad>"));
    // In a display, the inner root of x draws the variant 16 pt tall and rises 1 pt, so its
    // ink runs from -4 pt to the top of its bar at 12 pt. The outer root's element reaches
    // from there to the 0.5 pt of white space over that bar, 12.5 pt, and the outer root draws
    // the variant 24 pt tall, with ink from -9 to 15 pt. Its place by the middle of the
    // element's height would raise it 1.75 pt, which leaves less than the display's gap of
    // 4 pt and the bar's 0.5 pt over 12.5 pt, so it rises 2 pt, where the element's ink alone
    // would raise it 1.5 pt.
    let signs = find_all(&list, '\u{221A}');
    let [(_, _, outer), (_, _, inner)] = signs[..] else {
        panic!("{signs:?}");
    };
    let baseline = find(&list, '\u{1D465}').2;
    assert_eq!(baseline - inner, nearest_dots(points(1)));
    assert_eq!(baseline - outer, nearest_dots(points(2)));
}

#[test]
fn draws_a_root_sign_in_whole_dots_and_keeps_the_room_of_its_line() {
    use crate::quirks::RootSignPlace;
    // The root of x inside a 10 pt line of text: its sign and bar reach above the text, so
    // they give the line its room above the baseline. A target that draws the sign in whole
    // dots draws it at another place than the layout's, but the line keeps the room of the
    // layout's place: the text before the equation stands on the same baseline.
    let root = format!("<m:rad><m:e>{}</m:e></m:rad>", math_run("x"));
    let on =
        |variant: RootSignPlace| equation_list_on(&root, &FakeMath, |p| p.with_variant(variant));
    let (nearest, whole) = (on(RootSignPlace::Nearest), on(RootSignPlace::WholeDots));
    assert_eq!(find(&nearest, 'A').2, find(&whole, 'A').2);
    assert_ne!(find(&nearest, '\u{221A}').2, find(&whole, '\u{221A}').2);
}

#[test]
fn nested_radicals_propagate_exact_box_under_whole_dots() {
    use crate::quirks::RootSignPlace;
    // Under RootSignPlace::WholeDots, each inner radical passes its unrounded exact_box (derived
    // from box_dots, not snapped rise or drawn_rise) to its enclosing radical. Here three nested
    // radicals at 10 pt with FakeMath keep exact whole-dot places on both variants and keep the
    // baseline unchanged between RootSignPlace::Nearest and RootSignPlace::WholeDots.
    let inner = format!("<m:rad><m:e>{}</m:e></m:rad>", math_run("x"));
    let middle = format!("<m:rad><m:e>{inner}</m:e></m:rad>");
    let outer = format!("<m:rad><m:e>{middle}</m:e></m:rad>");
    let body = format!(
        r#"<w:p><m:oMathPara xmlns:m="{MATH}"><m:oMath>{outer}</m:oMath></m:oMathPara></w:p>"#
    );
    let run = |variant: RootSignPlace| {
        let profile = crate::profile::Profile::base().with_variant(variant);
        let target = (
            profile.device(),
            profile.quirks(),
            crate::layout::EarlierPass::default(),
        );
        let fonts = (
            &FakeMath as &dyn crate::Fonts,
            ShaperSettings::base_with(|_| profile.clone()),
        );
        testing::pass_on(
            &body,
            ("", None),
            None,
            Numbering::default(),
            target,
            &fonts,
        )
        .list
    };
    let (nearest, whole) = (run(RootSignPlace::Nearest), run(RootSignPlace::WholeDots));
    let rises = |list: &DisplayList| {
        let signs = find_all(list, '\u{221A}');
        let [(_, _, out_y), (_, _, mid_y), (_, _, in_y)] = signs[..] else {
            panic!("{signs:?}");
        };
        let baseline = find(list, '\u{1D465}').2;
        (baseline - out_y, baseline - mid_y, baseline - in_y)
    };
    assert_eq!(find(&nearest, '\u{1D465}').2, find(&whole, '\u{1D465}').2);
    assert_eq!(rises(&nearest), (29, 8, 4));
    assert_eq!(rises(&whole), (29, 8, 4));
}

#[test]
fn measures_a_bar_structure_in_a_radical_by_the_box_of_the_structure_or_the_bar_ink() {
    use crate::quirks::RadicalBarStructures;
    use testing::FakeScripts;
    // The root of x with a bar over it and with a bar under it, inside a 10 pt line of text. x's
    // ink runs from 0 to 7 pt, and the bar lies the gap of 1 pt from it and is 0.5 pt thick, so
    // the bar's ink reaches 8.5 pt over x or 1.5 pt under it. By that ink the element with the
    // radical's gap of 1 pt and its bar of 0.5 pt needs 10 pt, and the sign's own glyph, 10 pt
    // tall, draws. The box of the structure holds 0.5 pt of white space more over an overbar
    // and under an underbar: the element needs 10.5 pt, and the variant 16 pt tall draws.
    for side in ["top", "bot"] {
        let bar = format!(
            "<m:bar><m:barPr><m:pos m:val=\"{side}\"/></m:barPr><m:e>{}</m:e></m:bar>",
            math_run("x")
        );
        let root = format!("<m:rad><m:e>{bar}</m:e></m:rad>");
        let glyph = |variant: RadicalBarStructures| {
            root_sign_glyph(&equation_list_on(&root, &FakeScripts, |p| {
                p.with_variant(variant)
            }))
        };
        assert_eq!(glyph(RadicalBarStructures::Ink), Some(0x221A), "{side}");
        assert_eq!(glyph(RadicalBarStructures::Boxes), Some(8000), "{side}");
    }
}

#[test]
fn keeps_the_gap_minimum_over_a_radical_in_a_denominator_from_the_room_over_its_bar() {
    // A display fraction of 1 over the root of a parenthesis at 10 pt: the root draws the
    // variant 16 pt tall, and at the denominator's shift its bar comes closer to the fraction's
    // bar than the display's gap minimum, 260/2048 of 10 pt. The denominator moves down until
    // the radical's box, its bar with the 0.5 pt of white space over it, keeps that gap, to the
    // nearest dot.
    let root = format!("<m:rad><m:e>{}</m:e></m:rad>", math_run("("));
    let fraction = format!(
        "<m:f><m:num>{}</m:num><m:den>{root}</m:den></m:f>",
        math_run("1")
    );
    let list = display_equation_list(&fraction);
    let [
        (_, fraction_top, _, fraction_height),
        (_, radical_top, _, _),
    ] = testing::rects(&list, 0)[..]
    else {
        panic!("{:?}", testing::rects(&list, 0));
    };
    let minimum = f_office_units::div_round(points(10) * 260, 2048 * DOT);
    let gap = radical_top - (fraction_top + fraction_height);
    assert!(
        (gap - minimum - nearest_dots(points(1) / 2)).abs() <= 1,
        "{gap} {minimum}"
    );
}

#[test]
fn draws_a_taller_root_sign_over_a_fraction_and_raises_a_degree() {
    let x = math_run("x");
    let fraction = format!("<m:f><m:num>{x}</m:num><m:den>{x}</m:den></m:f>");
    let over = equation_list(&format!("<m:rad><m:e>{fraction}</m:e></m:rad>"), &FakeMath);
    assert!(matches!(root_sign_glyph(&over), Some(8000 | 8001)));
    // A degree at 6 pt, 3 pt wide, rises to 60 % of the sign's ink height above its bottom,
    // and the sign starts 3 pt left of the degree's end, at the degree's start.
    let three = math_run("3");
    let cube = format!("<m:rad><m:deg>{three}</m:deg><m:e>{x}</m:e></m:rad>");
    let list = equation_list(&cube, &FakeMath);
    let (_, three_x, three_line) = find(&list, '3');
    let (_, sign_x, sign_line) = find(&list, '\u{221A}');
    assert_eq!(sign_x, three_x);
    let low = sign_line + nearest_dots(points(10) / 4);
    let high = sign_line - nearest_dots(points(15) / 2);
    let degree_line = low - (low - high) * 60 / 100;
    assert!(
        (three_line - degree_line).abs() <= 1,
        "{three_line} {degree_line}"
    );
}

#[test]
fn fraction_degree_aligns_its_bottom_rather_than_numerator_baseline() {
    let num = math_run("n");
    let den = math_run("2");
    let x = math_run("x");
    let frac = format!("<m:f><m:num>{num}</m:num><m:den>{den}</m:den></m:f>");
    let rad = format!("<m:rad><m:deg>{frac}</m:deg><m:e>{x}</m:e></m:rad>");
    let list = equation_list(&rad, &FakeMath);
    let (_, _, num_line) = find(&list, '\u{1D45B}');
    let (_, _, den_line) = find(&list, '2');
    let (_, _, sign_line) = find(&list, '\u{221A}');
    // The denominator (not the numerator) sits at 60 % of the sign's ink height above its bottom.
    let low = sign_line + nearest_dots(points(10) / 4);
    let high = sign_line - nearest_dots(points(15) / 2);
    let degree_line = low - (low - high) * 60 / 100;
    assert!(
        (den_line - degree_line).abs() <= 2,
        "den={den_line} num={num_line} target={degree_line}"
    );
    assert!(num_line < den_line, "num={num_line} den={den_line}");
}

#[test]
fn keeps_the_root_sign_in_a_font_without_the_radical_constants() {
    let root = format!("<m:rad><m:e>{}</m:e></m:rad>", math_run("x"));
    let plain = equation_list(&root, &testing::Fake);
    assert_eq!(root_sign_glyph(&plain), Some(0x221A));
    assert_eq!(testing::rects(&plain, 0), []);
}

#[test]
fn empty_unhidden_radical_degree_reserves_placeholder_room_without_drawing_it() {
    let x = math_run("x");
    let hidden = format!(
        r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>{x}</m:e></m:rad>"#
    );
    let empty = format!("<m:rad><m:deg/><m:e>{x}</m:e></m:rad>");
    let hidden_list = equation_list(&hidden, &FakeMath);
    let empty_list = equation_list(&empty, &FakeMath);
    let (_, hidden_sign_x, _) = find(&hidden_list, '\u{221A}');
    let (_, empty_sign_x, _) = find(&empty_list, '\u{221A}');
    // FakeMath has kern_before = 0.5 pt, U+2B1A at 6 pt = 3 pt, kern_after = -3 pt -> +0.5 pt net.
    assert_eq!(empty_sign_x, hidden_sign_x + points(1) / 2);
    let drew_placeholder = empty_list.pages()[0].painted().into_iter().any(|item| {
        matches!(
            item,
            f_office_paint::Painted::Glyphs(run)
                if run.glyphs.iter().any(|g| run.glyph_text(g) == Some("\u{2B1A}"))
        )
    });
    assert!(!drew_placeholder, "phantom placeholder must not draw ink");
}

#[test]
fn a_phantom_that_is_not_shown_draws_no_line_of_its_content() {
    // A fraction of x over x and a radical of x in a phantom. Shown, the phantom draws the bar
    // of the fraction and the bar of the radical; not shown, with or without its width, it
    // draws neither.
    let x = math_run("x");
    let content = format!(
        r#"<m:f><m:num>{x}</m:num><m:den>{x}</m:den></m:f><m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>{x}</m:e></m:rad>"#
    );
    let lines = |settings: &str| {
        let equation =
            format!("<m:phant><m:phantPr>{settings}</m:phantPr><m:e>{content}</m:e></m:phant>");
        testing::rects(&equation_list(&equation, &FakeMath), 0).len()
    };
    assert_eq!(lines(""), 2);
    assert_eq!(lines(r#"<m:show m:val="0"/>"#), 0);
    assert_eq!(lines(r#"<m:show m:val="0"/><m:zeroWid/>"#), 0);
}

#[test]
fn the_letter_before_a_phantom_takes_its_italic_correction() {
    use testing::{FakeScripts, MATH_X};
    // At 10 pt, x followed directly by 2 in the next math run skips the italic correction (5 pt),
    // while a zero-width hidden phantom closes x's italic box before 2 (6 pt).
    let (x, two) = (math_run("x"), math_run("2"));
    let gap = |between: &str| {
        let list = equation_list(&format!("{x}{between}{two}"), &FakeScripts);
        find(&list, '2').1 - find(&list, MATH_X).1
    };
    let phantom = format!(
        r#"<m:phant><m:phantPr><m:show m:val="0"/><m:zeroWid/></m:phantPr><m:e>{x}</m:e></m:phant>"#
    );
    let plain = gap("");
    assert!((plain - points(5)).abs() <= DOT, "plain {plain}");
    let boxed = gap(&phantom);
    assert!((boxed - points(6)).abs() <= DOT, "phantom {boxed}");
}

#[test]
fn starts_scripts_by_the_corners_of_their_base_and_leaves_a_space_after_them() {
    use testing::{FakeScripts, MATH_X};
    let (x, two) = (math_run("x"), math_run("2"));
    let plus = math_run("+");
    let place = |structure: &str, fonts: &dyn crate::Fonts| {
        let script = structure[1..].to_lowercase();
        let equation = format!(
            "<m:{structure}><m:e>{x}</m:e><m:{script}>{two}</m:{script}></m:{structure}>{plus}"
        );
        let list = equation_list(&equation, fonts);
        let base = find(&list, MATH_X).1;
        (find(&list, '2').1 - base, find(&list, '+').1 - base)
    };
    // How far the script and the plus sign after it move from their places in a font without
    // the script values of a `MATH` table.
    let moves = |structure: &str| {
        let (start, after) = place(structure, &FakeScripts);
        let (plain_start, plain_after) = place(structure, &FakeMath);
        (start - plain_start, after - plain_after)
    };
    let near =
        |found: i64, expected: i64| assert!((found - expected).abs() <= DOT, "{found} {expected}");
    // At 10 pt, a superscript starts after x's italic correction, 1 pt, and its top right
    // kern, 0.5 pt; a subscript starts x's bottom right kern at the subscript's ink top, 1 pt,
    // to the left, the larger of that and the 3 pt at x's ink bottom. The space after the
    // script, 2 pt, comes before the plus sign.
    let (start, after) = moves("sSup");
    near(start, points(3) / 2);
    near(after, points(3) / 2 + points(2));
    let (start, after) = moves("sSub");
    near(start, -points(1));
    near(after, -points(1) + points(2));
}

#[test]
fn raises_the_superscript_of_a_base_that_ends_in_normal_text_by_the_box_of_the_base() {
    use testing::FakeMathText;
    // At 10 pt, a base with the superscript 2. The glyph C, of a math run or of normal text,
    // reaches 7 pt up, and the glyph g of normal text 5 pt. A base that ends in a run of normal
    // text (`m:nor`) in a font without a `MATH` table is a box around all its glyphs, so the
    // superscript's baseline stands at most 290/1000 of the base's size below the top of the
    // base's ink, 4.1 pt above the baseline when the base holds C. A base that ends in a math
    // run, or in normal text in the math font, is no box, and its superscript keeps its own
    // shift, as the box of g alone gives it too.
    let rise = |base: &str| {
        let equation = format!(
            "<m:sSup><m:e>{base}</m:e><m:sup>{}</m:sup></m:sSup>",
            math_run("2")
        );
        let list = equation_list(&equation, &FakeMathText);
        find(&list, 'A').2 - find(&list, '2').2
    };
    let normal = |text: &str| format!("<m:r><m:rPr><m:nor/></m:rPr><m:t>{text}</m:t></m:r>");
    let top = nearest_dots(points(7) - points(29) / 10);
    let math = rise(&math_run("C"));
    for (base, raised) in [
        (normal("C"), true),
        (normal("Cg"), true),
        (normal("C") + &normal("g"), true),
        (math_run("C") + &normal("g"), true),
        (normal("g"), false),
        (normal("C") + &math_run("x"), false),
        (
            r#"<m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t>C</m:t></m:r>"#.to_owned(),
            false,
        ),
    ] {
        let rise = rise(&base);
        if raised {
            assert!((rise - top).abs() <= 1, "{base}: {rise} {top}");
            assert!(math < rise, "{base}: {math} {rise}");
        } else {
            assert_eq!(rise, math, "{base}");
        }
    }
}

/// The rise of the pre-superscript 2 and the drop of the pre-subscript 1 before the base `base`,
/// from the line of a 10 pt line of text, under the pre-script box `variant`.
fn pre_script_places(base: &str, variant: crate::quirks::PreScriptBox) -> (i64, i64) {
    let equation = format!(
        "<m:sPre><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{base}</m:e></m:sPre>",
        math_run("1"),
        math_run("2")
    );
    let list = equation_list_on(&equation, &testing::FakeMathText, |p| {
        p.with_variant(variant)
    });
    let line = find(&list, 'A').2;
    (line - find(&list, '2').2, find(&list, '1').2 - line)
}

/// A run of normal text (`m:nor`) of `text` in the run's own font, which has no `MATH` table.
fn normal_run(text: &str) -> String {
    format!("<m:r><m:rPr><m:nor/></m:rPr><m:t>{text}</m:t></m:r>")
}

/// Brackets (`m:d`) around the math run `text`, at their base glyph.
fn bracketed(text: &str) -> String {
    format!(
        r#"<m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/></m:dPr><m:e>{}</m:e></m:d>"#,
        math_run(text)
    )
}

#[test]
fn boxes_a_pre_script_base_that_starts_with_normal_text_under_its_variant() {
    use crate::quirks::PreScriptBox::FirstRunNormalText;
    // At 10 pt, a base whose first run, beside the pre-scripts, is normal text in a font without
    // a `MATH` table is a box, whatever its last run is: the pre-superscript rises clear of the
    // top of C, whose ink reaches 7 pt up, and the pre-subscript drops clear of the bottom of g,
    // whose ink of normal text reaches 2 pt down, also when brackets at their base glyph, which
    // make no box of their own, end the base. A base whose first run is a math run, or normal
    // text in the math font, is no box by its normal text.
    let (math_rise, math_drop) = pre_script_places(&math_run("C"), FirstRunNormalText);
    for base in [
        normal_run("C"),
        normal_run("gC"),
        normal_run("C") + &math_run("x"),
        normal_run("C") + &bracketed("x"),
    ] {
        let (rise, _) = pre_script_places(&base, FirstRunNormalText);
        assert!(math_rise < rise, "{base}: {math_rise} {rise}");
    }
    for base in [normal_run("g"), normal_run("g") + &math_run("x")] {
        let (_, drop) = pre_script_places(&base, FirstRunNormalText);
        assert!(math_drop < drop, "{base}: {math_drop} {drop}");
    }
    for base in [
        math_run("x") + &normal_run("C"),
        math_run("x") + &normal_run("C") + &math_run("x"),
        math_run("C") + &bracketed("x"),
        r#"<m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t>C</m:t></m:r>"#.to_owned(),
    ] {
        let places = pre_script_places(&base, FirstRunNormalText);
        assert_eq!(places, (math_rise, math_drop), "{base}");
    }
}

#[test]
fn boxes_no_pre_script_base_of_normal_text_under_structure_or_delimiters() {
    use crate::quirks::PreScriptBox::StructureOrDelimiters;
    // Under `StructureOrDelimiters`, a base of normal text is no box, and its pre-scripts stand
    // where those of a math run stand, whatever its first or last run is.
    let math = pre_script_places(&math_run("C"), StructureOrDelimiters);
    for base in [
        normal_run("C"),
        normal_run("g"),
        normal_run("gC"),
        normal_run("C") + &math_run("x"),
        normal_run("C") + &bracketed("x"),
    ] {
        assert_eq!(
            pre_script_places(&base, StructureOrDelimiters),
            math,
            "{base}"
        );
    }
}

#[test]
fn ends_a_script_after_the_italic_correction_of_its_last_glyph() {
    use testing::{FakeScripts, MATH_X};
    // x to the power of x, and x to the power of 2, each followed by a plus sign: the glyphs
    // of x and 2 have the same advance, and only x has an italic correction, 100 units.
    // The step from the script's start to the plus sign, and the script's size.
    let step = |script: &str, glyph: char| {
        let equation = format!(
            "<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>{}",
            math_run("x"),
            math_run(script),
            math_run("+")
        );
        let list = equation_list(&equation, &FakeScripts);
        let start = find_all(&list, glyph).last().unwrap().1;
        let size = list.pages()[0]
            .painted()
            .iter()
            .rev()
            .find_map(|item| match item {
                Painted::Glyphs(run) if run.text.starts_with(glyph) => Some(run.size),
                _ => None,
            })
            .unwrap();
        (find(&list, '+').1 - start, size)
    };
    let ((slanted, size), (upright, _)) = (step("x", MATH_X), step("2", '2'));
    let italic = size.units() / 10;
    assert!(
        (slanted - upright - italic).abs() <= DOT,
        "{slanted} {upright} {italic}"
    );
}

#[test]
fn ends_a_bar_and_a_root_past_the_italic_correction_that_a_subscript_on_an_overbar_gives_back() {
    use testing::{FakeScripts, MATH_X};
    let x = math_run("x");
    let bar = format!("<m:bar><m:barPr><m:pos m:val=\"top\"/></m:barPr><m:e>{x}</m:e></m:bar>");
    let root =
        format!("<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e>{x}</m:e></m:rad>");
    // The step from the first x to the first glyph `ch` after it.
    let step = |equation: &str, ch: char| {
        let list = equation_list(equation, &FakeScripts);
        let from = find_all(&list, MATH_X)[0].1;
        let to = find_all(&list, ch)
            .into_iter()
            .map(|(_, x, _)| x)
            .find(|&at| at > from)
            .unwrap();
        to - from
    };
    // x's italic correction, a tenth of its size: an x after a plain x stands at its advance,
    // and one after a bar or a root over x at the bar's end, past the correction.
    let size = equation_list(&x, &FakeScripts).pages()[0]
        .painted()
        .iter()
        .find_map(|item| match item {
            Painted::Glyphs(run) => Some(run.size),
            _ => None,
        })
        .unwrap();
    let italic = size.units() / 10;
    let plain = step(&format!("{x}{x}"), MATH_X);
    for structure in [&bar, &root] {
        let after = step(&format!("{structure}{x}"), MATH_X);
        assert!(
            (after - plain - italic).abs() <= DOT,
            "{after} {plain} {italic}"
        );
    }
    // A subscript on a bar over x starts at x's advance, a superscript at the bar's end; on a
    // root both start at the bar's end.
    let script = |base: &str, kind: &str, side: &str| {
        step(
            &format!(
                "<m:{kind}><m:e>{base}</m:e><m:{side}>{}</m:{side}></m:{kind}>",
                math_run("2")
            ),
            '2',
        )
    };
    let (sub, sup) = (script(&bar, "sSub", "sub"), script(&bar, "sSup", "sup"));
    assert!((sup - sub - italic).abs() <= DOT, "{sup} {sub} {italic}");
    let (sub, sup) = (script(&root, "sSub", "sub"), script(&root, "sSup", "sup"));
    assert!((sup - sub).abs() <= DOT, "{sup} {sub}");
    // Scripts on an underbar under x start where they start on x alone, by x's corners.
    let under = bar.replace("top", "bot");
    for (kind, side) in [("sSub", "sub"), ("sSup", "sup")] {
        let (on_bar, alone) = (script(&under, kind, side), script(&x, kind, side));
        assert!((on_bar - alone).abs() <= DOT, "{kind} {on_bar} {alone}");
    }
}

#[test]
fn drops_the_italic_correction_before_an_ordinary_run_and_keeps_it_at_structure_boundaries() {
    use testing::{FakeScripts, MATH_X};
    const MATH_Y: char = '\u{1D466}';
    let step = |equation: &str, ch: char| {
        let list = equation_list(equation, &FakeScripts);
        find_all(&list, ch)[0].1 - find_all(&list, MATH_X)[0].1
    };
    let plain = step(&math_run("x2"), '2');
    // Adjacent math runs share the same italic-correction rule as one run before ordinary glyphs.
    let joined_digit = step(&format!("{}{}", math_run("x"), math_run("2")), '2');
    assert_eq!(joined_digit, plain);
    let plain_word = format!(
        r#"{}<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>a</m:t></m:r>"#,
        math_run("x")
    );
    assert_eq!(step(&plain_word, 'a'), plain);
    // Normal text (`m:nor`) inside an equation also drops the italic correction, even in another
    // font without a MATH table.
    let normal_other_font = format!(
        r#"{}<m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii="Plain" w:hAnsi="Plain"/></w:rPr><m:t>a</m:t></m:r>"#,
        math_run("x")
    );
    assert!((step(&normal_other_font, 'a') - plain).abs() <= DOT);
    // Math structures close the preceding slanted glyph's italic box before their content starts,
    // and `m:acc` closes its base before the run after it.
    let bar = format!(
        r#"{}<m:bar><m:barPr><m:pos m:val="top"/></m:barPr><m:e>{}</m:e></m:bar>"#,
        math_run("x"),
        math_run("x")
    );
    let list = equation_list(&bar, &FakeScripts);
    let xs = find_all(&list, MATH_X);
    assert!(xs[1].1 - xs[0].1 - plain > DOT, "{xs:?} {plain}");
    let after_acc = format!(
        r#"<m:acc><m:accPr><m:chr m:val="^"/></m:accPr><m:e>{}</m:e></m:acc>{}"#,
        math_run("x"),
        math_run("y")
    );
    assert!(step(&after_acc, MATH_Y) - plain > DOT);
    // When `m:acc` serves as a script's base, its trailing shift is handed back to `scripts` so
    // the subscript does not pick up the italic correction.
    let sub_of = |base: &str| {
        let eq = format!(
            "<m:sSubSup><m:e>{base}</m:e><m:sub>{}</m:sub><m:sup>{}</m:sup></m:sSubSup>",
            math_run("1"),
            math_run("2")
        );
        step(&eq, '1')
    };
    let acc_x = format!(
        r#"<m:acc><m:accPr><m:chr m:val="^"/></m:accPr><m:e>{}</m:e></m:acc>"#,
        math_run("x")
    );
    assert_eq!(sub_of(&acc_x), sub_of(&math_run("x")));
    let before_lim = format!(
        r"{}<m:limLow><m:e>{}</m:e><m:lim>{}</m:lim></m:limLow>",
        math_run("x"),
        math_run("y"),
        math_run("1")
    );
    assert!(step(&before_lim, MATH_Y) - plain > DOT);
}

#[test]
fn keeps_the_italic_correction_before_ascii_tilde_caret_and_underscore() {
    use testing::{FakeScripts, MATH_X};
    let step = |equation: &str, ch: char| {
        let list = equation_list(equation, &FakeScripts);
        find_all(&list, ch)[0].1 - find_all(&list, MATH_X)[0].1
    };
    let plain = step(&math_run("x2"), '2');
    for (sym, ch) in [("~", '~'), ("^", '^'), ("_", '_')] {
        let same = step(&math_run(&format!("x{sym}")), ch);
        let split = step(&format!("{}{}", math_run("x"), math_run(sym)), ch);
        assert!(same - plain > DOT, "same-run {sym}");
        assert_eq!(
            split, same,
            "split-run {sym} must not double-apply italic correction"
        );
    }
}

#[test]
fn keeps_the_italic_correction_at_spre_end_and_matrix_start() {
    use testing::{FakeScripts, MATH_X};
    const MATH_Y: char = '\u{1D466}';
    let step = |equation: &str, ch: char| {
        let list = equation_list(equation, &FakeScripts);
        find_all(&list, ch)[0].1 - find_all(&list, MATH_X)[0].1
    };
    let plain = step(&format!("{}{}", math_run("x"), math_run("y")), MATH_Y);
    let spre_end = format!(
        "<m:sPre><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{}</m:e></m:sPre>{}",
        math_run("1"),
        math_run("2"),
        math_run("x"),
        math_run("y")
    );
    assert!(step(&spre_end, MATH_Y) - plain > DOT);
    let before_matrix = format!(
        "{}<m:m><m:mr><m:e>{}</m:e></m:mr></m:m>",
        math_run("x"),
        math_run("y")
    );
    assert!(step(&before_matrix, MATH_Y) - plain > DOT);
    let after_matrix = format!(
        "<m:m><m:mr><m:e>{}</m:e></m:mr></m:m>{}",
        math_run("x"),
        math_run("y")
    );
    assert!(step(&after_matrix, MATH_Y) - plain > DOT);
}

#[test]
fn keeps_the_italic_correction_of_an_element_before_a_smaller_character_of_its_delimiter() {
    use crate::quirks::GrownDelimiters;
    use testing::{FakeScripts, MATH_X};
    // e to the power of (x|x) and of (2|2): the elements take text style around the
    // delimiter's characters in script style, the glyphs of x and 2 have the same advance, and
    // only x has an italic correction, 100 units. The steps from each element to the
    // character after it, and the size of the elements.
    let steps = |element: &str, glyph: char| {
        let element = format!("<m:e>{}</m:e>", math_run(element));
        let equation = format!(
            "<m:sSup><m:e>{}</m:e><m:sup><m:d>{element}{element}</m:d></m:sup></m:sSup>",
            math_run("e")
        );
        let list = equation_list_on(&equation, &FakeScripts, |p| {
            p.with_variant(GrownDelimiters::Variant)
        });
        let starts = find_all(&list, glyph);
        let size = list.pages()[0]
            .painted()
            .iter()
            .find_map(|item| match item {
                Painted::Glyphs(run) if run.text.starts_with(glyph) => Some(run.size),
                _ => None,
            })
            .unwrap();
        let steps = [
            find(&list, '|').1 - starts[0].1,
            find(&list, ')').1 - starts[1].1,
        ];
        (steps, size)
    };
    let ((slanted, size), (upright, _)) = (steps("x", MATH_X), steps("2", '2'));
    let italic = size.units() / 10;
    for (slanted, upright) in slanted.into_iter().zip(upright) {
        assert!(
            (slanted - upright - italic).abs() <= DOT,
            "{slanted} {upright} {italic}"
        );
    }
}

#[test]
fn a_later_column_on_half_a_dot_takes_the_dot_of_its_parts_before_mode_15() {
    // quirk: ColumnEdgeHalves::ColumnParts (src/quirks.rs)
    use crate::quirks::ColumnEdgeHalves::{self, ColumnParts, WholeEdge};
    use crate::quirks::{ColumnWidths, LineStartHalves};
    // Two columns of 4,104 twips, 1,027 apart, from a left margin of 1,127 twips: the second
    // column's edge, 6,258 twips, is 2,607.5 dots. Its parts, the margin and the first
    // column's width with its space (5,131 twips), each round up in 1/65536 pt, so their sum
    // takes dot 2,608; the whole edge rounds down and takes dot 2,607.
    let body = r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:br w:type="column"/><w:t>B</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1878" w:bottom="1440" w:left="1127" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:num="2" w:space="1027"/></w:sectPr>"#;
    let dots = |edge: ColumnEdgeHalves, mode, ch| {
        let target = crate::layout::testing::target_at(600, |p| {
            p.with_variant(LineStartHalves::FixedPoint)
                .with_variant(ColumnWidths::WholeTwips)
                .with_variant(edge)
        });
        let device = target.0;
        let pass = testing::pass_with(body, ("", Some(mode)), None, Numbering::default(), target);
        let (page, x, _) = find(&pass.list, ch);
        (page, x / device.dots(1).units(), x % device.dots(1).units())
    };
    for mode in [11, 12, 14] {
        assert_eq!(dots(ColumnParts, mode, 'B'), (0, 2_608, 0));
    }
    assert_eq!(dots(ColumnParts, 15, 'B'), (0, 2_607, 0));
    assert_eq!(dots(WholeEdge, 14, 'B'), (0, 2_607, 0));
    // The first column's edge, the margin alone, takes the same dot under both variants.
    assert_eq!(dots(ColumnParts, 14, 'A'), dots(WholeEdge, 14, 'A'));
}

#[test]
fn lays_out_a_text_box_s_text_in_one_column_whatever_the_section_s_columns() {
    // quirk: TextBoxColumns::OneColumn (src/quirks.rs)
    use crate::quirks::TextBoxColumns::{self, OneColumn, SectionColumns};
    // A box 200 pt wide at the margin's corner with a right-aligned letter: in one column the
    // letter ends at the right of the box's text area; in the first of the section's columns
    // it ends further left.
    let shape = AnchoredShape {
        across: ("margin", 0),
        down: ("margin", 0),
        size: (2_540_000, 1_270_000),
        wrap: "<wp:wrapNone/>",
        outline: None,
        text: Some(ShapeText {
            blocks: r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>R</w:t></w:r></w:p>"#,
            body: "<wps:bodyPr/>",
        }),
    };
    let x = |variant: TextBoxColumns, columns: u32| {
        let body = format!(
            r#"<w:p><w:r>{}</w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:num="{columns}" w:space="720"/></w:sectPr>"#,
            shape.drawing()
        );
        let target = testing::on_base_with(|p| p.with_variant(variant));
        let pass = testing::pass_with(&body, ("", None), None, Numbering::default(), target);
        find(&pass.list, 'R').1
    };
    assert_eq!(x(OneColumn, 2), x(OneColumn, 1));
    assert_eq!(x(OneColumn, 3), x(OneColumn, 1));
    assert!(x(SectionColumns, 2) < x(SectionColumns, 1));
    assert_eq!(x(SectionColumns, 1), x(OneColumn, 1));
}

#[test]
fn lays_the_columns_of_a_right_to_left_section_out_from_the_right_margin() {
    // quirk: RightToLeftSectionColumns::FromRight (src/quirks.rs)
    use crate::quirks::RightToLeftSectionColumns::{self, FromLeft, FromRight};
    // Two equal columns of 4,320 twips with 720 between them on a text area from 1,440 to
    // 10,800 twips: the letter A of the first column, then B after a column break.
    let x = |variant: RightToLeftSectionColumns, bidi: &str, letter: char| {
        let body = format!(
            r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:br w:type="column"/><w:t>B</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:num="2" w:space="720"/>{bidi}</w:sectPr>"#
        );
        let target = testing::on_base_with(|p| p.with_variant(variant));
        let pass = testing::pass_with(&body, ("", None), None, Numbering::default(), target);
        find(&pass.list, letter).1
    };
    let twips = |t: i64| t * Length::UNITS_PER_TWIP;
    let near = |a: i64, b: i64| (a - b).abs() <= Length::UNITS_PER_POINT;
    assert!(near(x(FromRight, "<w:bidi/>", 'A'), twips(6_480)));
    assert!(near(x(FromRight, "<w:bidi/>", 'B'), twips(1_440)));
    assert_eq!(x(FromLeft, "<w:bidi/>", 'A'), x(FromRight, "", 'A'));
    assert!(near(x(FromRight, "", 'B'), twips(6_480)));
}

#[test]
fn gives_a_hidden_paragraphs_border_to_the_shaded_paragraph_after_it_from_mode_15() {
    // quirk: HiddenMarkBorders::ByMode (src/quirks.rs)
    use crate::quirks::HiddenMarkBorders::{self, ByMode, Dropped};
    use f_office_paint::{Item, Rgb};
    // A paragraph of hidden text with a hidden mark and a bottom border of 0.75 pt with 1 pt of
    // space, before a paragraph that shows text, shaded or plain.
    let hidden = r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="000000"/></w:pBdr><w:rPr><w:vanish/></w:rPr></w:pPr><w:r><w:rPr><w:vanish/></w:rPr><w:t>H</w:t></w:r></w:p>"#;
    let black_lines = |variant: HiddenMarkBorders, mode: u32, shaded: bool| {
        let shading = if shaded {
            r#"<w:pPr><w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/></w:pPr>"#
        } else {
            ""
        };
        let body = format!(
            "<w:p><w:r><w:t>A</w:t></w:r></w:p>{hidden}<w:p>{shading}<w:r><w:t>B</w:t></w:r></w:p><w:p><w:r><w:t>C</w:t></w:r></w:p>"
        );
        let target = testing::target_at(600, |p| p.with_variant(variant));
        let pass = testing::pass_with(&body, ("", Some(mode)), None, Numbering::default(), target);
        pass.list.pages()[0]
            .items()
            .iter()
            .filter(|item| matches!(item, Item::Rect(r) if r.color == Rgb::BLACK))
            .count()
    };
    assert_eq!(black_lines(ByMode, 15, true), 1);
    // Before mode 15, before a plain paragraph and where the target drops the borders: none.
    assert_eq!(black_lines(ByMode, 14, true), 0);
    assert_eq!(black_lines(ByMode, 15, false), 0);
    assert_eq!(black_lines(Dropped, 15, true), 0);
}

#[test]
fn draws_the_line_between_two_columns_that_hold_text_where_the_target_draws_it() {
    // quirk: ColumnSeparator::SpaceMiddle (src/quirks.rs)
    use crate::quirks::ColumnSeparator::{self, NotDrawn, SpaceMiddle};
    use f_office_paint::Item;
    // Two equal columns of 4,320 twips with 720 between them on a text area from 1,440 to
    // 10,800 twips: the space's middle lies at 6,120 twips, dot 2,550 at 600 dots per inch.
    // The first column holds two lines of exactly 14 pt and the second, after a column break
    // at the end of the second line, one; without the break, the first column holds all three.
    let exact =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="280" w:lineRule="exact"/></w:pPr>"#;
    let rects = |variant: ColumnSeparator, sep: &str, broken: bool| {
        let column_break = if broken {
            r#"<w:br w:type="column"/>"#
        } else {
            ""
        };
        let body = format!(
            r#"<w:p>{exact}<w:r><w:t>A</w:t></w:r></w:p><w:p>{exact}<w:r><w:t>A</w:t>{column_break}</w:r></w:p><w:p>{exact}<w:r><w:t>B</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:num="2" w:space="720"{sep}/></w:sectPr>"#
        );
        let target = testing::target_at(600, |p| p.with_variant(variant));
        let dot = target.0.dots(1).units();
        let pass = testing::pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
        pass.list.pages()[0]
            .items()
            .iter()
            .filter_map(|item| match item {
                Item::Rect(r) => Some([r.x, r.y, r.width, r.height].map(|v| v.units() / dot)),
                Item::Glyphs(_)
                | Item::Path(_)
                | Item::Gradient(_)
                | Item::Tiling(_)
                | Item::Image(_)
                | Item::Group(_) => None,
            })
            .collect::<Vec<_>>()
    };
    let sep = r#" w:sep="1""#;
    // Six dots wide from three dots left of the middle, from the top margin, dot 600, to the
    // dot nearest to the bottom of the first column's second line, 100 pt.
    assert_eq!(rects(SpaceMiddle, sep, true), [[2_547, 600, 6, 233]]);
    let none: [[i64; 4]; 0] = [];
    assert_eq!(rects(NotDrawn, sep, true), none);
    assert_eq!(rects(SpaceMiddle, "", true), none);
    // The second column holds no text: no line.
    assert_eq!(rects(SpaceMiddle, sep, false), none);
}

#[test]
fn a_line_at_a_wrap_edge_takes_the_dot_of_the_edge_on_a_target_that_counts_from_it() {
    // quirk: WrapEdgeDot::WrapEdge (src/quirks.rs)
    use crate::quirks::WrapEdgeDot::{self, ColumnAndDistance, WrapEdge};
    // A left margin of 1,208 twips, 503.33 dots, and a box with square wrap from it, 692 twips
    // wide, so its wrap edge lies at 1,900 twips, 791.67 dots: the line beside it takes dot 792
    // from the edge as one length, and dot 503 plus dot 288 from the column's edge and the
    // distance. The line below the box starts at the margin's dot under both.
    let shape = AnchoredShape {
        across: ("margin", 0),
        down: ("margin", 0),
        size: (439_420, 457_200),
        wrap: testing::SQUARE_WRAP,
        outline: None,
        text: None,
    };
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:after="1440"/></w:pPr><w:r>{}</w:r><w:r><w:t>W</w:t></w:r></w:p><w:p><w:r><w:t>K</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1208" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
        shape.drawing()
    );
    let dots = |variant: WrapEdgeDot, ch| {
        let target = crate::layout::testing::target_at(600, |p| p.with_variant(variant));
        let device = target.0;
        let pass = testing::pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
        let (page, x, _) = find(&pass.list, ch);
        (page, x / device.dots(1).units())
    };
    assert_eq!(dots(WrapEdge, 'W'), (0, 792));
    assert_eq!(dots(ColumnAndDistance, 'W'), (0, 791));
    assert_eq!(dots(WrapEdge, 'K'), (0, 503));
    assert_eq!(dots(ColumnAndDistance, 'K'), (0, 503));
}

#[test]
fn a_line_beside_a_drawing_on_its_left_keeps_only_a_first_line_indent_past_the_wrap_edge() {
    // Two paragraphs with a left indent of 720 twips, each anchoring at its top a box with
    // square wrap from the margin (1,440 twips), 1,440 twips wide, so the wrap edge lies at
    // 2,880 twips, dot 1,200: the first with a first-line indent of 360 twips, the second, on
    // the next page, with a hanging indent of 360 twips, each with a line break. The first line
    // of the first starts at the wrap edge plus its first-line indent, dot 1,350; every other
    // line beside a box starts at the wrap edge. With the indents counted past the wrap edge,
    // they would start at dots 1,650, 1,500, 1,350 and 1,500.
    let body = two_paragraphs_beside_a_box(
        914_400,
        (
            r#"<w:ind w:left="720" w:firstLine="360"/>"#,
            r#"<w:ind w:left="720" w:hanging="360"/>"#,
        ),
    );
    assert_eq!(
        dots_at_600(&body, &['W', 'K', 'V', 'Z']),
        [(0, 1_350), (0, 1_200), (1, 1_200), (1, 1_200)]
    );
}

/// Two paragraphs on a Letter page with margins of 1 inch, each anchoring at its top a box 0.5
/// inch high and `width` EMU wide with square wrap at the margin: the first with the indent
/// `first` and the letters "W" and "K" on two lines, the second on the next page with the
/// indent `second` and the letters "V" and "Z" on two lines.
fn two_paragraphs_beside_a_box(width: i64, (first, second): (&str, &str)) -> String {
    let drawing = AnchoredShape {
        across: ("margin", 0),
        down: ("paragraph", 0),
        size: (width, 457_200),
        wrap: testing::SQUARE_WRAP,
        outline: None,
        text: None,
    }
    .drawing();
    format!(
        "<w:p><w:pPr>{first}</w:pPr><w:r>{drawing}</w:r><w:r><w:t>W</w:t><w:br/><w:t>K</w:t></w:r></w:p><w:p><w:pPr><w:pageBreakBefore/>{second}</w:pPr><w:r>{drawing}</w:r><w:r><w:t>V</w:t><w:br/><w:t>Z</w:t></w:r></w:p>{}",
        testing::LETTER
    )
}

#[test]
fn a_first_line_moves_to_the_wrap_edge_plus_its_kept_start_where_that_passes_its_start_on_a_target_that_tests_it()
 {
    // quirk: WrapEdgeMove::KeptPastStart (src/quirks.rs)
    use crate::quirks::WrapEdgeMove::{self, EdgePastStart, KeptPastStart};
    // A box with square wrap from the margin (1,440 twips, dot 600), 480 twips wide, so the wrap
    // edge lies at 1,920 twips, dot 800, at the top of two paragraphs with a line break each:
    // the first with a first-line indent of 720 twips, whose first line starts at dot 900, right
    // of the edge, and the second, on the next page, with a left indent of 1,440 twips and a
    // hanging indent of 360 twips, whose first line starts at dot 1,050. Where the edge plus the
    // kept start moves a line, the first line of the first starts at the edge plus its first-line
    // indent, dot 1,100, in modes 14 and 15; the hanging first line, which keeps its whole start
    // past the edge only below mode 15, at dot 1,250 in mode 14. Where only an edge right of the
    // line's start moves it, both first lines keep their starts. The later lines start at the
    // edge, dot 800, and at the left indent, dot 1,200, under both.
    let body = two_paragraphs_beside_a_box(
        304_800,
        (
            r#"<w:ind w:left="0" w:firstLine="720"/>"#,
            r#"<w:ind w:left="1440" w:hanging="360"/>"#,
        ),
    );
    let dots = |variant: WrapEdgeMove, mode: u32| {
        dots_at_600_with(
            &body,
            Some(mode),
            |p| p.with_variant(variant),
            &['W', 'K', 'V', 'Z'],
        )
    };
    assert_eq!(
        dots(KeptPastStart, 14),
        [(0, 1_100), (0, 800), (1, 1_250), (1, 1_200)]
    );
    assert_eq!(
        dots(KeptPastStart, 15),
        [(0, 1_100), (0, 800), (1, 1_050), (1, 1_200)]
    );
    for mode in [14, 15] {
        assert_eq!(
            dots(EdgePastStart, mode),
            [(0, 900), (0, 800), (1, 1_050), (1, 1_200)]
        );
    }
}

#[test]
fn a_first_line_beside_a_frame_from_mode_15_moves_to_the_wrap_edge_plus_its_first_line_indent_on_a_target_that_tests_it()
 {
    // quirk: WrapEdgeMove::KeptPastStart (src/quirks.rs)
    use crate::quirks::WrapEdgeMove::{self, EdgePastStart, KeptPastStart};
    // A frame of 480 twips at the margin (1,440 twips, dot 600) with text around it, so that its
    // wrap edge lies at 1,920 twips, dot 800, and beside it a paragraph with a left indent of 240
    // twips, a first-line indent of 720 twips and a line break: its first line starts at dot
    // 1,000, right of the edge. In mode 15, where a frame keeps only the first-line indent past
    // its edge, the first line starts at the edge plus that indent, dot 1,100, where the edge plus
    // the kept start moves a line, and keeps its start otherwise; the second line starts at the
    // edge under both.
    let body = r#"<w:p><w:pPr><w:framePr w:w="480" w:h="1440" w:hRule="exact" w:wrap="around" w:vAnchor="text" w:hAnchor="margin" w:x="0" w:y="0"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p><w:p><w:pPr><w:ind w:left="240" w:firstLine="720"/></w:pPr><w:r><w:t>W</w:t><w:br/><w:t>K</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let dots = |variant: WrapEdgeMove| {
        dots_at_600_with(body, Some(15), |p| p.with_variant(variant), &['W', 'K'])
    };
    assert_eq!(dots(KeptPastStart), [(0, 1_100), (0, 800)]);
    assert_eq!(dots(EdgePastStart), [(0, 1_000), (0, 800)]);
}

#[test]
fn a_line_beside_a_frame_on_its_left_keeps_its_whole_start_before_mode_15_and_first_line_indent_from_mode_15()
 {
    // A frame of 2,880 twips from the page's left edge, with text around it, and a paragraph
    // beside it with a left indent of 720 twips, a first-line indent of 360 twips and a line
    // break: the frame's wrap edge lies at 2,880 twips, dot 1,200. Below mode 15, each line keeps
    // its whole start past it (dots 1,650 and 1,500); from mode 15 on, frames follow the same
    // `FirstLineIndent` rule as floating tables and drawings (dots 1,350 and 1,200).
    let body = r#"<w:p><w:pPr><w:framePr w:w="2880" w:h="1440" w:hRule="exact" w:wrap="around" w:vAnchor="text" w:hAnchor="page" w:x="0" w:y="0"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p><w:p><w:pPr><w:ind w:left="720" w:firstLine="360"/></w:pPr><w:r><w:t>W</w:t><w:br/><w:t>K</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    assert_eq!(
        dots_at_600_mode(body, Some(14), &['W', 'K']),
        [(0, 1_650), (0, 1_500)]
    );
    assert_eq!(dots_at_600(body, &['W', 'K']), [(0, 1_350), (0, 1_200)]);
}

/// The page and the dot from the page's left edge of the first glyph of each of `chars` in
/// `body`, laid out for the target's profile at 600 dots an inch.
fn dots_at_600(body: &str, chars: &[char]) -> Vec<(usize, i64)> {
    dots_at_600_mode(body, Some(15), chars)
}

fn dots_at_600_mode(body: &str, mode: Option<u32>, chars: &[char]) -> Vec<(usize, i64)> {
    dots_at_600_with(body, mode, crate::profile::Profile::clone, chars)
}

/// The page and the dot from the page's left edge of the first glyph of each of `chars` in
/// `body`, laid out at 600 dots an inch in compatibility mode `mode` for the profile that
/// `change` makes of the test device.
fn dots_at_600_with(
    body: &str,
    mode: Option<u32>,
    change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
    chars: &[char],
) -> Vec<(usize, i64)> {
    let target = testing::target_at(600, change);
    let dot = target.0.dots(1).units();
    let pass = testing::pass_with(body, ("", mode), None, Numbering::default(), target);
    chars
        .iter()
        .map(|&ch| {
            let (page, x, _) = find(&pass.list, ch);
            (page, x / dot)
        })
        .collect()
}

#[test]
fn omitted_frame_v_anchor_defaults_to_margin_and_uses_text_at_zero_before_mode_15() {
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1000" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let spacer = r#"<w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>S</w:t></w:r></w:p>"#;
    // Omitted vAnchor with explicit y=200 anchors to margin (1000 + 200 = 1200 twips) in both modes.
    let body_y = format!(
        r#"{spacer}<w:p><w:pPr><w:framePr w:w="400" w:h="400" w:hRule="exact" w:wrap="around" w:hAnchor="margin" w:y="200"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p>{sect}"#
    );
    for mode in [Some(12), Some(15)] {
        let list = lay_out(&body_y, NORMAL, mode);
        let (_, _, fy) = find(&list, 'F');
        assert!((fy - base(1200)).abs() < 2 * DOT, "mode={mode:?} fy={fy}");
    }
    // Omitted vAnchor with omitted y resolves to Text in mode 12 (below spacer) and Margin in mode 15.
    let body_zero = format!(
        r#"{spacer}<w:p><w:pPr><w:framePr w:w="400" w:h="400" w:hRule="exact" w:wrap="around" w:hAnchor="margin"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p>{sect}"#
    );
    let m12 = lay_out(&body_zero, NORMAL, Some(12));
    let m15 = lay_out(&body_zero, NORMAL, Some(15));
    assert!(find(&m12, 'F').2 > find(&m12, 'S').2);
    assert!((find(&m15, 'F').2 - base(1000)).abs() < 2 * DOT);
}

#[test]
fn empty_auto_width_frame_wraps_text_by_pilcrow_advance() {
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1000" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let body = format!(
        r#"<w:p><w:pPr><w:framePr w:wrap="around" w:hAnchor="margin" w:vAnchor="margin" w:y="1"/></w:pPr></w:p><w:p><w:r><w:t>A</w:t></w:r></w:p>{sect}"#
    );
    let list = lay_out(&body, NORMAL, None);
    let (_, x, _) = find(&list, 'A');
    let margin_left = 1440 * Length::UNITS_PER_TWIP;
    // Empty auto-width frame uses the paragraph mark (`¶`) advance plus room (> 4 pt, < 10 pt).
    let shift = x - margin_left;
    assert!(
        shift > Length::from_points(4).unwrap().units()
            && shift < Length::from_points(10).unwrap().units(),
        "unexpected empty frame wrap shift: {shift}"
    );
}

#[test]
fn frame_wraps_ignore_paragraph_spacing_and_shift_narrow_hanging_first_line_before_mode_15() {
    let sect = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1000" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    // Narrow 20pt left frame (400 twips) beside a hanging-indent paragraph (L=1200, hanging=600,
    // so L1 start=600 > 400 and L2 start=1200 > 400). Before mode 15, L1 shifts to edge + start
    // (1000 twips from margin) while L2 stays at 1200 twips; from mode 15 on, neither shifts.
    let narrow_body = format!(
        r#"<w:p><w:pPr><w:framePr w:w="400" w:h="800" w:hRule="exact" w:wrap="around" w:hAnchor="margin" w:vAnchor="margin" w:y="1"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p><w:p><w:pPr><w:ind w:left="1200" w:hanging="600"/></w:pPr><w:r><w:t>A</w:t><w:br/><w:t>B</w:t></w:r></w:p>{sect}"#
    );
    let m12 = dots_at_600_mode(&narrow_body, Some(12), &['A', 'B']);
    let m15 = dots_at_600_mode(&narrow_body, Some(15), &['A', 'B']);
    // Margin = 1440 twips = 600 dots; +1000 twips = 1017 dots; +600 twips = 850 dots; +1200 = 1100 dots.
    assert!((m12[0].1 - 1017).abs() <= 2, "m12={m12:?}");
    assert!((m12[1].1 - 1100).abs() <= 2, "m12={m12:?}");
    assert!((m15[0].1 - 850).abs() <= 2, "m15={m15:?}");
    assert!((m15[1].1 - 1100).abs() <= 2, "m15={m15:?}");

    // Paragraph spaceAfter reaching down into a frame below the line must NOT wrap the line.
    let spacing_body = format!(
        r#"<w:p><w:pPr><w:framePr w:w="1440" w:h="400" w:hRule="exact" w:wrap="around" w:hAnchor="margin" w:vAnchor="margin" w:y="600"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="1200"/></w:pPr><w:r><w:t>Q</w:t></w:r></w:p>{sect}"#
    );
    let q = dots_at_600_mode(&spacing_body, Some(12), &['Q']);
    assert!((q[0].1 - 600).abs() <= 1, "spaceAfter wrapped frame: {q:?}");
}

#[test]
fn margin_anchored_header_frame_wraps_body_text_for_around_and_not_beside_but_not_none() {
    let header_with = |wrap: &str| {
        format!(
            r#"<w:p><w:pPr><w:framePr w:w="1440" w:h="400" w:hRule="exact" w:wrap="{wrap}" w:hAnchor="margin" w:vAnchor="margin" w:y="1"/></w:pPr><w:r><w:t>H</w:t></w:r></w:p><w:p><w:r><w:t>P</w:t></w:r></w:p>"#
        )
    };
    let body = p("B");
    let around =
        testing::lay_out_with_header(&body, NORMAL, Some(15), Some(&header_with("around")));
    let not_beside =
        testing::lay_out_with_header(&body, NORMAL, Some(15), Some(&header_with("notBeside")));
    let none = testing::lay_out_with_header(&body, NORMAL, Some(15), Some(&header_with("none")));

    let margin_left = 1440 * Length::UNITS_PER_TWIP;
    let (_, none_x, none_y) = find(&none, 'B');
    let (_, around_x, around_y) = find(&around, 'B');
    let (_, nb_x, nb_y) = find(&not_beside, 'B');
    assert!((none_x - margin_left).abs() < DOT);
    // `around` shifts the body line right by the 72 pt frame width on the same baseline.
    assert!((around_x - (margin_left + 1440 * Length::UNITS_PER_TWIP)).abs() < 2 * DOT);
    assert!((around_y - none_y).abs() < DOT);
    // `notBeside` pushes the body line below the 20 pt (400 twip) frame at the left margin.
    assert!((nb_x - margin_left).abs() < DOT);
    assert!(
        (nb_y - base(1440 + 400)).abs() <= 2,
        "nb_y={nb_y} none_y={none_y}"
    );
}

/// The top and the height of a box in the middle of a Letter page, beside lines 15 to 32, in
/// points from the page's top edge.
const MIDDLE_BOX: (i64, i64) = (246, 200);

/// The top and the height of a box whose bottom lies between the tops of the last two lines
/// of a Letter page, so that only the page's last line has the column's whole width below it.
const FOOT_BOX: (i64, i64) = (450, 252);

/// The lines on each page of one paragraph of `words` words "x" on lines of exactly 12 pt,
/// beside a box with a square wrap at `place` (its top and height in points) on a Letter page,
/// half the column wide, under the widow forecast `variant`.
fn lines_beside_a_box(
    variant: crate::quirks::WidowForecast,
    place: (i64, i64),
    words: usize,
) -> Vec<usize> {
    const EMU_PER_PT: i64 = 12_700;
    let (top, height) = place;
    let shape = AnchoredShape {
        across: ("page", 300 * EMU_PER_PT),
        down: ("page", top * EMU_PER_PT),
        size: (300 * EMU_PER_PT, height * EMU_PER_PT),
        wrap: testing::SQUARE_WRAP,
        outline: None,
        text: None,
    };
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r>{}</w:r><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
        shape.drawing(),
        "x ".repeat(words)
    );
    let target = testing::target_at(600, |p| p.with_variant(variant));
    let pass = testing::pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
    let lines: std::collections::BTreeSet<(usize, i64)> = find_all(&pass.list, 'x')
        .into_iter()
        .map(|(page, _, y)| (page, y))
        .collect();
    let mut pages = Vec::new();
    for (page, _) in lines {
        pages.resize(pages.len().max(page + 1), 0);
        if let Some(count) = pages.get_mut(page) {
            *count += 1;
        }
    }
    pages
}

/// The most words of [`lines_beside_a_box`] that fit on page 1 beside the box at `place` under
/// the forecast at the column's whole width, and one more.
fn words_at_the_page_end(place: (i64, i64)) -> (usize, usize) {
    use crate::quirks::WidowForecast::WholeWidth;
    let (mut fits, mut over) = (1, 6_000);
    assert_eq!(lines_beside_a_box(WholeWidth, place, fits).len(), 1);
    assert!(lines_beside_a_box(WholeWidth, place, over).len() > 1);
    while over - fits > 1 {
        let words = usize::midpoint(fits, over);
        if lines_beside_a_box(WholeWidth, place, words).len() == 1 {
            fits = words;
        } else {
            over = words;
        }
    }
    (fits, over)
}

#[test]
fn moves_the_line_before_a_last_line_that_a_wrap_pushes_alone_to_the_next_page_where_the_target_counts_wrapped_lines()
 {
    // quirk: WidowForecast::AsWrapped (src/quirks.rs)
    use crate::quirks::WidowForecast::{AsWrapped, WholeWidth};
    // The fewest words that reach page 2 beside the box: at the column's whole width they
    // would fit on page 1, so the forecast of the paragraph's start finds no widow break.
    let (fits, over) = words_at_the_page_end(MIDDLE_BOX);
    let whole = lines_beside_a_box(WholeWidth, MIDDLE_BOX, over);
    let wrapped = lines_beside_a_box(AsWrapped, MIDDLE_BOX, over);
    // The last line goes alone to page 2 under the forecast at the whole width; counted as the
    // box breaks the lines, the line before it goes with it.
    assert_eq!(whole.get(1), Some(&1));
    assert_eq!(
        wrapped,
        vec![whole.first().copied().unwrap_or_default() - 1, 2]
    );
    // One word fewer fits on page 1 under both.
    assert_eq!(lines_beside_a_box(AsWrapped, MIDDLE_BOX, fits).len(), 1);
}

#[test]
fn keeps_on_the_page_a_paragraph_whose_forecast_line_breaks_again_below_the_box_where_the_target_counts_wrapped_lines()
 {
    // quirk: WidowForecast::AsWrapped (src/quirks.rs)
    use crate::quirks::WidowForecast::AsWrapped;
    // Beside the box, the paragraph's narrow lines would put its last line alone on page 2,
    // but the line before it stands below the box and breaks again at the column's whole
    // width, where the paragraph fits on page 1: every paragraph that fits there under the
    // forecast at the whole width fits there as the box breaks its lines too.
    let (fits, _) = words_at_the_page_end(FOOT_BOX);
    for words in fits.saturating_sub(60)..=fits {
        assert_eq!(
            lines_beside_a_box(AsWrapped, FOOT_BOX, words).len(),
            1,
            "{words} words"
        );
    }
}

/// The top and the height of a box that reaches from line 38 of a Letter page down to its
/// bottom margin, in points from the page's top edge.
const BOTTOM_BOX: (i64, i64) = (520, 200);

#[test]
fn moves_the_line_before_narrow_lines_that_make_one_line_at_the_next_page_width_where_the_target_counts_wrapped_lines()
 {
    // quirk: WidowForecast::AsWrapped (src/quirks.rs)
    use crate::quirks::WidowForecast::{AsWrapped, WholeWidth};
    // Past what page 1 holds, each count of words up to a whole line's makes one line on page
    // 2 at its whole width, where the forecast at the whole width leaves it alone. Beside the
    // box the same words make one narrow line or more, so the forecast as the box breaks the
    // lines must count them at page 2's width to move the line before them in every case.
    let (_, over) = words_at_the_page_end(BOTTOM_BOX);
    let mut checked = 0;
    for words in over..over + 200 {
        let whole = lines_beside_a_box(WholeWidth, BOTTOM_BOX, words);
        if whole.get(1) != Some(&1) {
            break;
        }
        let wrapped = lines_beside_a_box(AsWrapped, BOTTOM_BOX, words);
        let first = whole.first().copied().unwrap_or_default();
        assert_eq!(wrapped.first(), Some(&(first - 1)), "{words} words");
        assert_eq!(wrapped.len(), 2, "{words} words");
        checked += 1;
    }
    assert!(checked > 1, "{checked} counts of words");
}

/// Whether `a` and `b` have one length and their numbers differ by at most one each.
fn within_one(a: &[i64], b: &[i64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1)
}

fn narrow_wrap_anchor(x_pt: i64, width_pt: i64) -> String {
    const EMU_PER_PT: i64 = 12_700;
    let shape = AnchoredShape {
        across: ("column", x_pt * EMU_PER_PT),
        down: ("paragraph", 0),
        size: (width_pt * EMU_PER_PT, 48 * EMU_PER_PT),
        wrap: testing::SQUARE_WRAP,
        outline: None,
        text: None,
    };
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/></w:pPr><w:r>{}</w:r></w:p>"#,
        shape.drawing()
    )
}

fn read_test_numbering(inner: &str) -> Numbering {
    let xml = format!(r#"<w:numbering xmlns:w="{W}">{inner}</w:numbering>"#);
    let doc = parse(&xml);
    Numbering::read(
        &mut PartReader::new(&doc),
        doc.root().unwrap(),
        crate::reader::settings::ReaderSettings::base(),
    )
}

const LETTER_ONE_INCH_SECT: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

#[test]
fn list_label_beside_narrow_wrap_moves_below_unless_empty() {
    let numbering = read_test_numbering(
        r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
           <w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:suff w:val="space"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
           <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
           <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>"#,
    );
    let anchor = narrow_wrap_anchor(0, 444);
    for num_id in [1, 2] {
        let body = format!(
            r#"{anchor}<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num_id}"/></w:numPr></w:pPr><w:r><w:t>Superlongword rest</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#
        );
        let pass = testing::pass_with(
            &body,
            ("", Some(15)),
            None,
            numbering.clone(),
            testing::on_base(),
        );
        let (_, lx, ly) = find(&pass.list, '1');
        let (_, bx, by) = find(&pass.list, 'S');
        assert_eq!(ly, by, "num_id={num_id}: label and body share one baseline");
        assert!(lx < bx && lx < Length::from_points(120).unwrap().units());
    }
    let empty = format!(
        r#"{anchor}<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr></w:p>{LETTER_ONE_INCH_SECT}"#
    );
    let pass = testing::pass_with(&empty, ("", Some(15)), None, numbering, testing::on_base());
    assert!(find(&pass.list, '1').1 > Length::from_points(500).unwrap().units());
}

#[test]
fn leading_tab_and_middle_wrap_list_label_do_not_orphan_prefix() {
    let anchor = narrow_wrap_anchor(0, 444);
    let tabbed = format!(
        "{anchor}<w:p><w:r><w:tab/><w:t>Superlongword rest</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"
    );
    let pass = testing::pass_with(
        &tabbed,
        ("", Some(15)),
        None,
        Numbering::default(),
        testing::on_base(),
    );
    let (_, sx, sy) = find(&pass.list, 'S');
    assert!(sy * DOT > Length::from_points(120).unwrap().units());
    assert!(
        sx >= Length::from_points(107).unwrap().units()
            && sx <= Length::from_points(109).unwrap().units()
    );

    let mid_numbering = read_test_numbering(
        r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="0" w:hanging="0"/></w:pPr></w:lvl></w:abstractNum>
           <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>"#,
    );
    let mid_body = format!(
        r#"{}<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Superlongword rest</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#,
        narrow_wrap_anchor(24, 180)
    );
    let pass = testing::pass_with(
        &mid_body,
        ("", Some(15)),
        None,
        mid_numbering,
        testing::on_base(),
    );
    let (_, lx, ly) = find(&pass.list, '1');
    let (_, bx, by) = find(&pass.list, 'S');
    assert_eq!(ly, by);
    assert!(ly * DOT < Length::from_points(110).unwrap().units());
    assert!(lx > Length::from_points(270).unwrap().units() && bx > lx);
}

#[test]
fn leading_spaces_and_first_of_two_tabs_stay_beside_narrow_wrap() {
    let anchor = narrow_wrap_anchor(0, 444);
    let spaced = format!(
        r#"{anchor}<w:p><w:r><w:t xml:space="preserve">   Superlongword rest</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#
    );
    let pass = testing::pass_with(
        &spaced,
        ("", Some(15)),
        None,
        Numbering::default(),
        testing::on_base(),
    );
    let (_, sx, sy) = find(&pass.list, 'S');
    assert!(sy * DOT > Length::from_points(120).unwrap().units());
    assert!(
        sx >= Length::from_points(71).unwrap().units()
            && sx <= Length::from_points(73).unwrap().units()
    );

    let two_tabs = format!(
        "{anchor}<w:p><w:r><w:tab/><w:tab/><w:t>Superlongword rest</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"
    );
    let pass = testing::pass_with(
        &two_tabs,
        ("", Some(15)),
        None,
        Numbering::default(),
        testing::on_base(),
    );
    let (_, tx, ty) = find(&pass.list, 'S');
    assert!(ty * DOT > Length::from_points(120).unwrap().units());
    assert!(
        tx >= Length::from_points(107).unwrap().units()
            && tx <= Length::from_points(109).unwrap().units()
    );
}

fn wrap_anchor_with(x_pt: i64, width_pt: i64, height_pt: i64, wrap: &str) -> String {
    const EMU_PER_PT: i64 = 12_700;
    let shape = AnchoredShape {
        across: ("column", x_pt * EMU_PER_PT),
        down: ("paragraph", 0),
        size: (width_pt * EMU_PER_PT, height_pt * EMU_PER_PT),
        wrap,
        outline: None,
        text: None,
    };
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/></w:pPr><w:r>{}</w:r></w:p>"#,
        shape.drawing()
    )
}

fn inline_rect_run(width_pt: i64, height_pt: i64) -> String {
    use crate::ns::{A, WP, WPS};
    let (cx, cy) = (width_pt * 12_700, height_pt * 12_700);
    format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="{WP}"><wp:extent cx="{cx}" cy="{cy}"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="cccccc"/></a:solidFill></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

fn wide_word_beside_wrap(
    x_pt: i64,
    width_pt: i64,
    height_pt: i64,
    wrap: &str,
    compat: u32,
) -> (i64, i64) {
    use crate::quirks::BlockedLines;
    let long_word = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="72"/><w:szCs w:val="72"/></w:rPr><w:t>{}</w:t></w:r></w:p><w:p><w:r><w:t>E</w:t></w:r></w:p>"#,
        "W".repeat(16)
    );
    let body = format!(
        "{}{long_word}{LETTER_ONE_INCH_SECT}",
        wrap_anchor_with(x_pt, width_pt, height_pt, wrap)
    );
    let pass = testing::pass_with(
        &body,
        ("", Some(compat)),
        None,
        Numbering::default(),
        testing::on_base_with(|p| p.with_variant(BlockedLines::LineSteps)),
    );
    let (_, x, y) = find(&pass.list, 'W');
    (x, y * DOT)
}

/// The baseline of the line "E" below a box as wide as the column, 30.5 pt high, with a square
/// wrap, placed 2 pt below the top of the paragraph that anchors it, an empty paragraph of 1 pt
/// at the body's top, as a VML shape without an outline when `vml` holds and else as a
/// DrawingML one, in the compatibility mode `compat`, on a target that steps a line beside a
/// tight or through wrap.
fn line_below_full_width_square(vml: bool, compat: u32) -> i64 {
    use crate::quirks::BlockedLines;
    let drawing = if vml {
        concat!(
            r#"<w:pict xmlns:v="urn:schemas-microsoft-com:vml" xmlns:w10="urn:schemas-microsoft-com:office:word">"#,
            r#"<v:rect style="position:absolute;margin-left:0;margin-top:2pt;width:500pt;height:30.5pt;"#,
            r#"mso-position-horizontal-relative:text;mso-position-vertical-relative:text" filled="f" stroked="f">"#,
            r#"<w10:wrap type="square"/></v:rect></w:pict>"#,
        )
        .to_owned()
    } else {
        AnchoredShape {
            across: ("column", 0),
            down: ("paragraph", 2 * 12_700),
            size: (500 * 12_700, 30 * 12_700 + 6_350),
            wrap: testing::SQUARE_WRAP,
            outline: None,
            text: None,
        }
        .drawing()
    };
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/></w:pPr><w:r>{drawing}</w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>E</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#
    );
    let pass = testing::pass_with(
        &body,
        ("", Some(compat)),
        None,
        Numbering::default(),
        testing::on_base_with(|p| p.with_variant(BlockedLines::LineSteps)),
    );
    let (_, _, y) = find(&pass.list, 'E');
    y * DOT
}

#[test]
fn puts_a_line_below_a_full_width_square_wrap_in_every_mode() {
    let pt = |n: i64| Length::from_points(n).unwrap().units();
    // The box reaches from 74 pt to 104.5 pt and blocks the line "E" at 73 pt. Beside a square
    // wrap the line goes to the box's bottom, also on a target that steps a line beside a tight
    // or through wrap: for a DrawingML and a VML shape, in modes 11 and 15.
    let drawing_ml_11 = line_below_full_width_square(false, 11);
    assert!(drawing_ml_11 > pt(104) && drawing_ml_11 < pt(118));
    for (vml, compat) in [(false, 15), (true, 11), (true, 15)] {
        assert_eq!(line_below_full_width_square(vml, compat), drawing_ml_11);
    }
}

#[test]
fn wrap_square_multi_piece_wide_word_overflow_follows_compat_mode() {
    let pt = |n: i64| Length::from_points(n).unwrap().units();
    // Centered 200x20 pt box (two 134 pt pieces): mode 15 drops to box bottom (~92 pt),
    // mode 12 steps down by one line height (~41 pt), and a 60 pt box in mode 12 takes two steps.
    let (w15_x, w15_y) = wide_word_beside_wrap(134, 200, 20, testing::SQUARE_WRAP, 15);
    let (w12_x, w12_y) = wide_word_beside_wrap(134, 200, 20, testing::SQUARE_WRAP, 12);
    let (_, tall_y) = wide_word_beside_wrap(134, 200, 60, testing::SQUARE_WRAP, 12);
    assert!(w15_x < pt(75) && w12_x < pt(75));
    assert!(w15_y > pt(85) && w15_y < pt(140));
    assert!(w12_y > w15_y + pt(10));
    assert!(tall_y > w12_y + pt(30));
}

#[test]
fn wrap_square_single_piece_wide_word_overflow_follows_wrap_kind_and_mode() {
    use std::fmt::Write as _;
    let pt = |n: i64| Length::from_points(n).unwrap().units();
    let mut poly = String::from(r#"<wp:start x="0" y="0"/>"#);
    for (x, y) in [(0, 21600), (21600, 21600), (21600, 0), (0, 0)] {
        let _ = write!(poly, r#"<wp:lineTo x="{x}" y="{y}"/>"#);
    }
    let tight_wrap = format!(
        r#"<wp:wrapTight wrapText="bothSides"><wp:wrapPolygon edited="0">{poly}</wp:wrapPolygon></wp:wrapTight>"#
    );
    // Single-piece left box (138 pt right piece): mode 15 drops below, mode 12 splits beside
    // wrapSquare, and mode 12 steps below rectangular wrapTight.
    let (lm15_x, _) = wide_word_beside_wrap(0, 330, 33, testing::SQUARE_WRAP, 15);
    let (lm12_x, _) = wide_word_beside_wrap(0, 330, 33, testing::SQUARE_WRAP, 12);
    let (tm12_x, _) = wide_word_beside_wrap(0, 330, 33, &tight_wrap, 12);
    assert!(lm15_x < pt(75));
    assert!(lm12_x > pt(390));
    assert!(tm12_x < pt(75));
}

#[test]
fn wrap_square_inline_object_overflow_follows_compat_mode() {
    let pt = |n: i64| Length::from_points(n).unwrap().units();
    let inline_para = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>{}</w:p><w:p><w:r><w:t>E</w:t></w:r></w:p>"#,
        inline_rect_run(300, 140)
    );
    // Centered 200x33 pt box + 300x140 pt inline drawing:
    // - Mode 15 drops the inline drawing below the box (E shifts down by ~33 pt).
    // - Mode 12 keeps the inline drawing at the paragraph top (E stays ~33 pt higher).
    let centered = format!(
        "{}{inline_para}{LETTER_ONE_INCH_SECT}",
        wrap_anchor_with(134, 200, 33, testing::SQUARE_WRAP)
    );
    let m15 = testing::pass_with(
        &centered,
        ("", Some(15)),
        None,
        Numbering::default(),
        testing::on_base(),
    );
    let m12 = testing::pass_with(
        &centered,
        ("", Some(12)),
        None,
        Numbering::default(),
        testing::on_base(),
    );
    let (_, _, e15) = find(&m15.list, 'E');
    let (_, _, e12) = find(&m12.list, 'E');
    assert!(
        e15 * DOT > e12 * DOT + pt(25),
        "mode 15 drops wide inline object below wrapSquare while mode 12 keeps it: e15={}, e12={}",
        e15 * DOT,
        e12 * DOT
    );

    // Full-width 468x33 pt box (no free pieces): even mode 12 drops the inline drawing below.
    let fullwidth = format!(
        "{}{inline_para}{LETTER_ONE_INCH_SECT}",
        wrap_anchor_with(0, 468, 33, testing::SQUARE_WRAP)
    );
    let fw12 = testing::pass_with(
        &fullwidth,
        ("", Some(12)),
        None,
        Numbering::default(),
        testing::on_base(),
    );
    let (_, _, efw) = find(&fw12.list, 'E');
    assert!(
        efw * DOT > e12 * DOT + pt(25),
        "full-width box still drops inline object in mode 12: efw={}, e12={}",
        efw * DOT,
        e12 * DOT
    );
}

#[test]
fn bidi_paragraph_mark_and_break_take_complex_script_size() {
    use crate::quirks::MarkFace;
    let measure_gap = |middle: &str, mark_face| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>{middle}<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#
        );
        let (device, mut quirks) = testing::on_base();
        quirks.mark_face = mark_face;
        let pass = testing::pass_with(
            &body,
            ("", Some(15)),
            None,
            Numbering::default(),
            (device, quirks),
        );
        let (_, _, ya) = find(&pass.list, 'A');
        let (_, _, yb) = find(&pass.list, 'B');
        (yb - ya) * DOT
    };
    let ltr_empty = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="24"/><w:szCs w:val="40"/></w:rPr></w:pPr></w:p>"#;
    let bidi_empty = r#"<w:p><w:pPr><w:bidi/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="24"/><w:szCs w:val="40"/></w:rPr></w:pPr></w:p>"#;
    let bidi_no_szcs = r#"<w:p><w:pPr><w:bidi/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="40"/></w:rPr></w:pPr></w:p>"#;
    let bidi_break = r#"<w:p><w:pPr><w:bidi/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="24"/><w:szCs w:val="40"/></w:rPr><w:br/></w:r></w:p>"#;
    let ltr_break = r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="24"/><w:szCs w:val="40"/></w:rPr><w:br/></w:r></w:p>"#;

    let cf = MarkFace::ComplexFormatting;
    let ascii = MarkFace::Ascii;
    // Direct w:bidi without w:rtl/w:cs sizes the empty paragraph at w:szCs (20 pt > 12 pt).
    assert!(measure_gap(bidi_empty, cf) > measure_gap(ltr_empty, cf));
    // Absent w:szCs on a w:bidi empty paragraph falls back to default 10 pt, not w:sz (20 pt).
    assert!(measure_gap(bidi_no_szcs, cf) < measure_gap(bidi_empty, cf));
    // A manual line break in a w:bidi paragraph also takes its run's w:szCs.
    assert!(measure_gap(bidi_break, cf) > measure_gap(ltr_break, cf));
    // MarkFace::Ascii keeps the ASCII w:sz on every case.
    assert_eq!(
        measure_gap(bidi_empty, ascii),
        measure_gap(ltr_empty, ascii)
    );
    assert_eq!(
        measure_gap(bidi_break, ascii),
        measure_gap(ltr_break, ascii)
    );
}

fn wrap_in_gap_place(
    mode: u32,
    wrap: &str,
    width_pt: i64,
    pos_v_pt: i64,
    (p1_after, p2_before): (i64, i64),
    target_text: &str,
) -> ((i64, i64), (i64, i64)) {
    use crate::quirks::BlockedLines;
    const EMU_PER_PT: i64 = 12_700;
    let shape = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", pos_v_pt * EMU_PER_PT),
        size: (width_pt * EMU_PER_PT, 2 * EMU_PER_PT),
        wrap,
        outline: None,
        text: None,
    };
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="{p1_after}" w:line="280" w:lineRule="exact"/></w:pPr><w:r>{}</w:r><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="{p2_before}" w:after="0" w:line="280" w:lineRule="exact"/></w:pPr><w:r><w:t>{target_text}</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#,
        shape.drawing()
    );
    let pass = testing::pass_with(
        &body,
        ("", Some(mode)),
        None,
        Numbering::default(),
        testing::on_base_with(|p| p.with_variant(BlockedLines::LineSteps)),
    );
    let (_, ax, ay) = find(&pass.list, 'A');
    let first_ch = target_text.chars().next().unwrap();
    let (_, tx, ty) = find(&pass.list, first_ch);
    ((ax, ay * DOT), (tx, ty * DOT))
}

#[test]
fn non_polygon_wraps_in_space_before_and_legacy_space_after() {
    let pt = |n: i64| Length::from_points(n).unwrap().units();
    let tb = "<wp:wrapTopAndBottom/>";
    let sq = testing::SQUARE_WRAP;
    let tight = r#"<wp:wrapTight wrapText="bothSides"><wp:wrapPolygon edited="0"><wp:start x="0" y="0"/><wp:lineTo x="0" y="21600"/><wp:lineTo x="21600" y="21600"/><wp:lineTo x="21600" y="0"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon></wp:wrapTight>"#;

    // 1. wrapTopAndBottom & full-width wrapSquare inside own_space_before push Target down in modes 14 & 15;
    //    narrow wrapSquare wraps horizontally; wrapTight ignores spaceBefore.
    let (_, (_, tb14_y)) = wrap_in_gap_place(14, tb, 468, 18, (0, 240), "T");
    let (_, (_, tb15_y)) = wrap_in_gap_place(15, tb, 468, 18, (0, 240), "T");
    let (_, (_, sq15_y)) = wrap_in_gap_place(15, sq, 468, 18, (0, 240), "T");
    let (_, (nsq_x, nsq_y)) = wrap_in_gap_place(15, sq, 144, 18, (0, 240), "T");
    let (_, (tight_x, tight_y)) = wrap_in_gap_place(14, tight, 144, 18, (0, 240), "T");
    let (_, (_, over_y)) = wrap_in_gap_place(15, sq, 360, 18, (0, 240), &"W".repeat(24));

    assert_eq!((tb14_y, sq15_y, over_y), (tb15_y, tb15_y, tb15_y));
    assert!(tb15_y > tight_y + pt(5));
    assert!(nsq_x > tight_x + pt(140) && nsq_y == tight_y);

    // 2. Partial collapse (after=4 pt, before=12 pt -> own_before=8 pt): band in P1's after is
    //    ignored in mode 15, band in own_before shifts by own_before (8 pt).
    let (_, (_, in_after_y)) = wrap_in_gap_place(15, tb, 468, 15, (80, 240), "T");
    let (_, (_, in_own_y)) = wrap_in_gap_place(15, tb, 468, 20, (80, 240), "T");
    assert!(in_after_y == tight_y && in_own_y > tight_y + pt(3) && in_own_y < tb15_y);

    // 3. Space after (12 pt): mode 14 pushes Anchor below the band in its spaceAfter; mode 15 does not.
    let ((_, a14_y), _) = wrap_in_gap_place(14, tb, 468, 18, (240, 0), "T");
    let ((_, a15_y), _) = wrap_in_gap_place(15, tb, 468, 18, (240, 0), "T");
    assert!(a14_y > a15_y + pt(18));
}

#[test]
fn short_inline_object_alone_sits_at_line_bottom_without_descent() {
    use crate::quirks::UnderlinedObjectRoom;
    let pt = |n: i64| Length::from_points(n).unwrap().units();
    let shape_top = |line_twips: i64, rule: &str, rpr: &str, extra: &str| {
        let obj = inline_rect_run(72, 4).replace("<w:r>", &format!("<w:r><w:rPr>{rpr}</w:rPr>"));
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="44"/></w:rPr><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{line_twips}" w:lineRule="{rule}"/><w:rPr><w:sz w:val="44"/></w:rPr></w:pPr>{obj}{extra}</w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:sz w:val="44"/></w:rPr><w:t>C</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#
        );
        let pass = testing::pass_with(
            &body,
            ("", Some(15)),
            None,
            Numbering::default(),
            testing::on_base_with(|p| p.with_variant(UnderlinedObjectRoom::FontDescent)),
        );
        pass.list
            .pages()
            .first()
            .and_then(|p| {
                p.items().iter().find_map(|item| match item {
                    f_office_paint::Item::Path(path) => {
                        Some(corners_of(&path.commands).0.y.units())
                    }
                    _ => None,
                })
            })
            .unwrap()
    };
    let sz = r#"<w:sz w:val="44"/>"#;
    let sz_u = r#"<w:sz w:val="44"/><w:u w:val="single"/>"#;
    let txt = r#"<w:r><w:rPr><w:sz w:val="44"/></w:rPr><w:t>x</w:t></w:r>"#;
    let nbsp =
        "<w:r><w:rPr><w:sz w:val=\"44\"/></w:rPr><w:t xml:space=\"preserve\">\u{00A0}</w:t></w:r>";

    let top_auto = shape_top(240, "auto", sz, "");
    let top_mult = shape_top(360, "auto", sz, "");
    let top_text = shape_top(240, "auto", sz, txt);
    let top_nbsp = shape_top(240, "auto", sz, nbsp);
    let top_under = shape_top(240, "auto", sz_u, "");
    let top_at30 = shape_top(600, "atLeast", sz, "");
    let top_at30_txt = shape_top(600, "atLeast", sz, txt);

    // Short non-underlined inline object alone sits lower (at single-line / atLeast bottom without
    // font descent) than when paired with text, a non-breaking space, or an underline; 1.5x keeps
    // the single-line bottom.
    assert_eq!(
        (top_auto, top_text, top_nbsp),
        (top_mult, top_under, top_text)
    );
    assert!(top_auto > top_text + pt(3) && top_at30 > top_at30_txt + pt(3));
}

#[test]
fn underlined_tall_inline_object_adds_descent_to_multiple_and_at_least_lines() {
    use crate::quirks::UnderlinedObjectRoom;
    let measure = |line_twips: i64, rule: &str, underlined: bool| {
        let u = if underlined {
            r#"<w:u w:val="single"/>"#
        } else {
            ""
        };
        let obj = inline_rect_run(72, 60).replace(
            "<w:r>",
            &format!(r#"<w:r><w:rPr><w:sz w:val="28"/>{u}</w:rPr>"#),
        );
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{line_twips}" w:lineRule="{rule}"/><w:rPr><w:sz w:val="28"/>{u}</w:rPr></w:pPr>{obj}</w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>C</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#
        );
        let pass = testing::pass_with(
            &body,
            ("", Some(15)),
            None,
            Numbering::default(),
            testing::on_base_with(|p| p.with_variant(UnderlinedObjectRoom::FontDescent)),
        );
        testing::find(&pass.list, 'C').2
    };
    let single_u = measure(240, "auto", true);
    let single_plain = measure(240, "auto", false);
    let descent = single_u - single_plain;
    assert!(descent > 0);
    // Multiple spacing adds the unscaled descent on top of the multiple-spacing leading.
    for mult in [288, 360, 480] {
        let diff = measure(mult, "auto", true) - measure(mult, "auto", false);
        assert!(
            diff.abs_diff(descent) <= 1,
            "mult={mult} diff={diff} descent={descent}"
        );
    }
    // AtLeast below the tall object's height also reserves the underline's font descent.
    let at_least_diff = measure(600, "atLeast", true) - measure(600, "atLeast", false);
    assert!(
        at_least_diff.abs_diff(descent) <= 1,
        "at_least_diff={at_least_diff} descent={descent}"
    );
}

#[test]
fn at_least_line_spacing_keeps_below_text_drop_for_stacked_fractions() {
    let frac = r#"<w:r><w:t>x</w:t></w:r><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath>"#;
    let measure = |line_twips: i64, rule: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{line_twips}" w:lineRule="{rule}"/></w:pPr>{frac}</w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>C</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#
        );
        let list = lay_out(&body, NORMAL, Some(15));
        // Baseline positions in device dots (1/600 in = 0.12 pt).
        (find(&list, 'A').2, find(&list, 'x').2, find(&list, 'C').2)
    };
    let (a_auto, x_auto, c_auto) = measure(240, "auto");
    let (a_13, x_13, c_13) = measure(260, "atLeast");
    let (a_48, x_48, c_48) = measure(960, "atLeast");
    let (_a_ex, x_ex, c_ex) = measure(960, "exact");

    // atLeast <= single + drop matches single spacing (auto 240) with below-text drop included.
    assert_eq!((a_13, x_13, c_13), (a_auto, x_auto, c_auto));
    // atLeast 48 pt (> single + drop) caps line height at 48 pt and keeps the same descent + drop
    // below the fraction baseline as auto 240 (within 1 device dot).
    assert_eq!(a_48, a_auto);
    assert!(((c_48 - x_48) - (c_auto - x_auto)).abs() <= 1);
    assert!((c_48 - c_auto) > 80);
    // exact 48 pt ignores below-text drop (uses 4/5 baseline, placing x higher than atLeast 48 pt).
    assert_eq!(c_ex, c_48);
    assert!(x_ex < x_48 - 10);
}

#[test]
fn opposite_direction_trailing_spaces_keep_run_level_on_hard_ended_lines_only() {
    use crate::quirks::RightToLeftEndSpace::{ParagraphLevel, RunLevelBesideLeftToRight};
    let first_x = |body: &str, variant, ch: char| {
        let (device, mut quirks) = testing::on_base();
        quirks.right_to_left_end_space = variant;
        let pass = testing::pass_with(
            &format!("{body}{LETTER_ONE_INCH_SECT}"),
            ("", Some(15)),
            None,
            Numbering::default(),
            (device, quirks),
        );
        find(&pass.list, ch).1
    };

    // w:bidi centered paragraph with LTR-only runs: trailing spaces before <w:br/> and at </w:p>
    // shift left under RunLevelBesideLeftToRight, while a wrapped line drops the wrap space.
    let bidi_br = r#"<w:p><w:pPr><w:bidi/><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">Ab </w:t></w:r><w:r><w:br/></w:r><w:r><w:t xml:space="preserve">Cd </w:t></w:r></w:p>"#;
    let bidi_br_clean = r#"<w:p><w:pPr><w:bidi/><w:jc w:val="center"/></w:pPr><w:r><w:t>Ab</w:t></w:r><w:r><w:br/></w:r><w:r><w:t>Cd</w:t></w:r></w:p>"#;
    assert!(
        first_x(bidi_br, RunLevelBesideLeftToRight, 'A')
            < first_x(bidi_br_clean, RunLevelBesideLeftToRight, 'A')
    );
    assert!(
        first_x(bidi_br, RunLevelBesideLeftToRight, 'C')
            < first_x(bidi_br_clean, RunLevelBesideLeftToRight, 'C')
    );
    assert_eq!(
        first_x(bidi_br, ParagraphLevel, 'A'),
        first_x(bidi_br_clean, ParagraphLevel, 'A')
    );

    // Control: LTR paragraph with LTR runs drops trailing spaces before <w:br/> under both variants.
    let ltr_br = r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">Ab </w:t></w:r><w:r><w:br/></w:r><w:r><w:t>Cd</w:t></w:r></w:p>"#;
    let ltr_br_clean = r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Ab</w:t></w:r><w:r><w:br/></w:r><w:r><w:t>Cd</w:t></w:r></w:p>"#;
    assert_eq!(
        first_x(ltr_br, RunLevelBesideLeftToRight, 'A'),
        first_x(ltr_br_clean, RunLevelBesideLeftToRight, 'A')
    );

    // Wrapped w:bidi paragraph with LTR-only runs drops trailing wrap space under both variants.
    let long_words = "W ".to_owned() + &"word ".repeat(30);
    let bidi_wrap = format!(
        r#"<w:p><w:pPr><w:bidi/><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">{long_words}</w:t></w:r></w:p>"#
    );
    assert_eq!(
        first_x(&bidi_wrap, RunLevelBesideLeftToRight, 'W'),
        first_x(&bidi_wrap, ParagraphLevel, 'W')
    );
}

#[test]
fn wrapped_rtl_letter_end_spaces_kept_before_mode_15_beside_ltr_only() {
    use crate::quirks::RightToLeftEndSpace::{ParagraphLevel, RunLevelBesideLeftToRight};
    let line_x = |body: &str, mode: Option<u32>, variant, ch: char| {
        let (device, mut quirks) = testing::on_base();
        quirks.right_to_left_end_space = variant;
        let pass = testing::pass_with(
            &format!("{body}{LETTER_ONE_INCH_SECT}"),
            ("", mode),
            None,
            Numbering::default(),
            (device, quirks),
        );
        find(&pass.list, ch).1
    };

    // Long Hebrew sequence in a run without w:rtl, prefixed with `-` (level-0 piece) so line 1
    // wraps between Hebrew words. Modes 12 and 14 keep the trailing wrap space beside `-`
    // (moving the first Hebrew word right by one space), while mode 15 and ParagraphLevel drop it.
    let heb = "\u{05D0}\u{05D1}\u{05D2}\u{05D3} ".repeat(24) + "\u{05D4}\u{05D5}";
    let prefixed = format!(r#"<w:p><w:r><w:t xml:space="preserve">-{heb}</w:t></w:r></w:p>"#);
    let m12_x = line_x(&prefixed, Some(12), RunLevelBesideLeftToRight, '\u{05D0}');
    let m14_x = line_x(&prefixed, Some(14), RunLevelBesideLeftToRight, '\u{05D0}');
    let m15_x = line_x(&prefixed, Some(15), RunLevelBesideLeftToRight, '\u{05D0}');
    let para_x = line_x(&prefixed, Some(12), ParagraphLevel, '\u{05D0}');
    assert_eq!(m12_x, m14_x);
    assert!(m12_x > m15_x);
    assert_eq!(m15_x, para_x);

    // Without a level-0 piece, the wrapped trailing space lands at visual index 0 and is not kept.
    let bare = format!(r#"<w:p><w:r><w:t xml:space="preserve">{heb}</w:t></w:r></w:p>"#);
    assert_eq!(
        line_x(&bare, Some(12), RunLevelBesideLeftToRight, '\u{05D0}'),
        line_x(&bare, Some(15), RunLevelBesideLeftToRight, '\u{05D0}')
    );

    // Hard breaks (<w:br/>) and paragraph ends without w:rtl drop trailing spaces in all modes.
    let br = r#"<w:p><w:r><w:t xml:space="preserve">-&#x05D0;&#x05D1; </w:t></w:r><w:r><w:br/></w:r><w:r><w:t>&#x05D2;&#x05D3;</w:t></w:r></w:p>"#;
    assert_eq!(
        line_x(br, Some(12), RunLevelBesideLeftToRight, '\u{05D0}'),
        line_x(br, Some(15), RunLevelBesideLeftToRight, '\u{05D0}')
    );
}

#[test]
fn space_before_combining_mark_stays_fixed_on_justified_and_wrapped_lines() {
    let pass_of = |body: &str| {
        testing::pass_with(
            &format!("{body}{LETTER_ONE_INCH_SECT}"),
            ("", Some(15)),
            None,
            Numbering::default(),
            testing::on_base(),
        )
    };

    // Justified line with `A A \u{0301}C ...` keeps the space before U+0301 at its natural width
    // (narrower than the stretched space between A and A), both in one run and across runs.
    let tail = " word ".repeat(14) + "extraordinarilylongwordthatwraps";
    let same_run = format!(
        r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t xml:space="preserve">A B &#x0301;C{tail}</w:t></w:r></w:p>"#
    );
    let cross_run = format!(
        r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t xml:space="preserve">A B </w:t></w:r><w:r><w:t xml:space="preserve">&#x0301;C{tail}</w:t></w:r></w:p>"#
    );
    let control = format!(
        r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t xml:space="preserve">A B&#x0301; C{tail}</w:t></w:r></w:p>"#
    );
    let same = pass_of(&same_run);
    let cross = pass_of(&cross_run);
    let ctrl = pass_of(&control);
    let gap_ab = find(&same.list, 'B').1 - find(&same.list, 'A').1;
    let gap_b_mark = find(&same.list, '\u{0301}').1 - find(&same.list, 'B').1;
    assert!(gap_b_mark < gap_ab);
    assert_eq!(find(&same.list, 'C').1, find(&cross.list, 'C').1);
    assert!(find(&ctrl.list, 'C').1 > find(&same.list, 'C').1);

    // Trailing `space + combining mark` is not stripped on right-aligned lines.
    let marked_end = r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t xml:space="preserve">Alpha &#x0301;</w:t></w:r></w:p>"#;
    let clean_end = r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>Alpha</w:t></w:r></w:p>"#;
    assert!(find(&pass_of(marked_end).list, 'A').1 < find(&pass_of(clean_end).list, 'A').1);
}

#[test]
fn strips_trailing_en_em_quarter_and_ideographic_spaces_when_aligning() {
    let first_x = |body: &str, ch: char| {
        let pass = testing::pass_with(
            &format!("{body}{LETTER_ONE_INCH_SECT}"),
            ("", Some(15)),
            None,
            Numbering::default(),
            testing::on_base(),
        );
        find(&pass.list, ch).1
    };

    let center = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };
    let right_tab = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="6000"/></w:tabs></w:pPr><w:r><w:tab/></w:r><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };

    let base_center = first_x(&center("Alpha"), 'A');
    let base_tab = first_x(&right_tab("Alpha"), 'A');
    for ch in ['\u{2002}', '\u{2003}', '\u{2005}', '\u{3000}'] {
        assert_eq!(
            first_x(&center(&format!("Alpha{ch}{ch}{ch}")), 'A'),
            base_center,
            "centered trailing U+{:04X}",
            ch as u32
        );
        assert_eq!(
            first_x(&right_tab(&format!("Alpha{ch}{ch}{ch}")), 'A'),
            base_tab,
            "right-tab trailing U+{:04X}",
            ch as u32
        );
    }
    // Non-stripped Unicode spaces (e.g. U+00A0, U+2004) remain in the aligned width.
    for ch in ['\u{00A0}', '\u{2004}'] {
        assert!(
            first_x(&center(&format!("Alpha{ch}{ch}{ch}")), 'A') < base_center,
            "non-stripped centered U+{:04X}",
            ch as u32
        );
    }
    // Leading U+2002 stays in the centered width while trailing U+2002 is stripped.
    assert!(first_x(&center("\u{2002}Alpha\u{2002}\u{2002}"), 'A') > base_center);
}

#[test]
fn keeps_formtext_en_spaces_visible_when_aligning() {
    let first_x = |body: &str, ch: char| {
        let pass = testing::pass_with(
            &format!("{body}{LETTER_ONE_INCH_SECT}"),
            ("", Some(15)),
            None,
            Numbering::default(),
            testing::on_base(),
        );
        find(&pass.list, ch).1
    };
    let base_center = first_x(
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Alpha</w:t></w:r></w:p>"#,
        'A',
    );
    let field_center = |instr: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Alpha</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t xml:space="preserve">{text}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        )
    };
    assert!(first_x(&field_center("FORMTEXT", "\u{2002}\u{2002}\u{2002}"), 'A') < base_center);
    assert_eq!(
        first_x(&field_center("FORMTEXT", "\u{2003}\u{2003}\u{2003}"), 'A'),
        base_center
    );
    assert_eq!(
        first_x(
            &field_center("MERGEFIELD Name", "\u{2002}\u{2002}\u{2002}"),
            'A'
        ),
        base_center
    );
    // Opposite-direction LTR run in a <w:bidi/> paragraph keeps trailing U+2002 under
    // RunLevelBesideLeftToRight.
    let bidi_x = |body: &str| {
        let (device, mut quirks) = testing::on_base();
        quirks.right_to_left_end_space =
            crate::quirks::RightToLeftEndSpace::RunLevelBesideLeftToRight;
        let pass = testing::pass_with(
            &format!("{body}{LETTER_ONE_INCH_SECT}"),
            ("", Some(15)),
            None,
            Numbering::default(),
            (device, quirks),
        );
        find(&pass.list, 'A').1
    };
    let bidi_en = r#"<w:p><w:pPr><w:bidi/><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">Alpha&#x2002;&#x2002;</w:t></w:r></w:p>"#;
    let bidi_clean =
        r#"<w:p><w:pPr><w:bidi/><w:jc w:val="center"/></w:pPr><w:r><w:t>Alpha</w:t></w:r></w:p>"#;
    assert!(bidi_x(bidi_en) < bidi_x(bidi_clean));
}

#[test]
fn checks_narrowest_wrap_strip_against_unindented_column_bounds() {
    // Letter with 634 dxa left/right margins gives a 10,972 dxa column. A centered 9,365 dxa
    // floating table with 180 dxa side distances leaves 623.5 dxa (31.2 pt > 18 pt) strips.
    let sect = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="720" w:right="634" w:bottom="720" w:left="634"/></w:sectPr>"#;
    let rows = "<w:tr><w:tc><w:tcPr><w:tcW w:w=\"9365\" w:type=\"dxa\"/></w:tcPr><w:p><w:r><w:t>R</w:t></w:r></w:p></w:tc></w:tr>".repeat(6);
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="margin" w:tblpXSpec="center" w:tblpY="83"/><w:tblW w:w="9365" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="9365"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let run = |mode: u32, after: &str| {
        let body = format!("<w:p><w:r><w:t>T</w:t></w:r></w:p>{table}{after}{sect}");
        testing::pass_with(
            &body,
            ("", Some(mode)),
            None,
            Numbering::default(),
            testing::on_base(),
        )
        .list
    };
    let empties = |ind: &str| {
        format!("<w:p><w:pPr><w:ind {ind}/></w:pPr></w:p>").repeat(7)
            + "<w:p><w:r><w:t>A</w:t></w:r></w:p>"
    };
    let first_line = empties(r#"w:right="352" w:firstLine="720""#);
    let left_only = empties(r#"w:left="720" w:right="352""#);
    let m14_first = find(&run(14, &first_line), 'A').2;
    let m15_first = find(&run(15, &first_line), 'A').2;
    let m15_left = find(&run(15, &left_only), 'A').2;
    // Mode 14 keeps the 7 indented empty paragraphs beside the table; mode 15 pushes firstLine
    // below the table (both strips negative) while keeping left-only on the right strip.
    assert!(
        m15_first - m14_first > du(1000),
        "{m14_first} vs {m15_first}"
    );
    assert_eq!(m15_left, m14_first);
    // In mode 14, a single-character word stays beside the table while a multi-character word
    // splits on the zero-width strip and steps down below the table.
    let one = r#"<w:p><w:pPr><w:ind w:right="352" w:firstLine="720"/></w:pPr><w:r><w:t>X</w:t></w:r></w:p>"#;
    let word = r#"<w:p><w:pPr><w:ind w:right="352" w:firstLine="720"/></w:pPr><w:r><w:t>Hello</w:t></w:r></w:p>"#;
    assert!(find(&run(14, word), 'H').2 - find(&run(14, one), 'X').2 > du(1000));
}

#[test]
fn empty_continuous_section_end_stays_over_floating_wraps_and_balanced_columns_keep_placed_end() {
    let sect = |cols: usize, continuous: bool| {
        let kind = if continuous {
            r#"<w:type w:val="continuous"/>"#
        } else {
            ""
        };
        format!(
            r#"<w:sectPr>{kind}<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="{cols}" w:space="720"/></w:sectPr>"#
        )
    };
    let rows = r#"<w:tr><w:trPr><w:trHeight w:val="400" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>R</w:t></w:r></w:p></w:tc></w:tr>"#.repeat(3);
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblpPr w:leftFromText="141" w:rightFromText="141" w:vertAnchor="page" w:horzAnchor="page" w:tblpX="1440" w:tblpY="1920"/><w:tblW w:w="9360" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="9360"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let run = |mode: u32, body: &str| testing::passes_mode(body, Some(mode)).list;
    let two_col = format!(
        "<w:p><w:r><w:t>1</w:t></w:r></w:p><w:p><w:r><w:t>2</w:t></w:r></w:p><w:p><w:r><w:t>3</w:t></w:r></w:p><w:p><w:r><w:t>4</w:t></w:r></w:p><w:p><w:pPr>{}</w:pPr></w:p>",
        sect(2, false)
    );
    // An alone empty paragraph ending a continuous section stays at its flow position instead of
    // wrapping below the floating table; balanced columns above record their placed end rather
    // than the abandoned wrap-cleared y of a line that moved to column 2.
    let alone_empty = format!(
        "{two_col}<w:p><w:pPr>{}</w:pPr></w:p>{table}<w:p><w:r><w:t>A</w:t></w:r></w:p>{}",
        sect(1, true),
        sect(1, true)
    );
    let alone_text = format!(
        "{two_col}<w:p><w:pPr>{}</w:pPr><w:r><w:t>S</w:t></w:r></w:p>{table}<w:p><w:r><w:t>A</w:t></w:r></w:p>{}",
        sect(1, true),
        sect(1, true)
    );
    for mode in [12, 15] {
        let empty_y = find(&run(mode, &alone_empty), 'A').2;
        let text_list = run(mode, &alone_text);
        let sec_y = find(&text_list, 'S').2;
        let text_y = find(&text_list, 'A').2;
        // With an empty continuous section end, A starts directly below the floating table (where
        // S stands when the section-end paragraph has text and wraps below the table).
        assert_eq!(empty_y, sec_y, "mode {mode}");
        assert!(text_y > empty_y, "mode {mode}: {text_y} vs {empty_y}");
    }
    // Same-section ordinary empty paragraph still wraps below the floating table.
    let same_sec = format!(
        "<w:p><w:r><w:t>1</w:t></w:r></w:p><w:p><w:r><w:t>2</w:t></w:r></w:p><w:p/>{table}<w:p><w:r><w:t>A</w:t></w:r></w:p>{}",
        sect(1, false)
    );
    assert!(find(&run(12, &same_sec), 'A').2 > find(&run(12, &alone_empty), 'A').2);
}

#[test]
fn section_break_after_page_break_keeps_space_before_beyond_space_after() {
    let sect = |kind: &str| {
        format!(
            r#"<w:sectPr><w:type w:val="{kind}"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#
        )
    };
    let h1 = r#"<w:p><w:pPr><w:spacing w:before="240" w:after="0"/></w:pPr><w:r><w:t>H</w:t></w:r></w:p>"#;
    let y_of = |mode: u32, body: &str| find(&testing::passes_mode(body, Some(mode)).list, 'H').2;
    let plain_page_break = format!(
        r#"<w:p><w:r><w:t>P</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="40"/></w:pPr><w:r><w:br w:type="page"/></w:r></w:p>{h1}{}"#,
        sect("nextPage")
    );
    let plain_section = format!(
        r#"<w:p><w:r><w:t>P</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="40"/>{}</w:pPr></w:p>{h1}{}"#,
        sect("nextPage"),
        sect("nextPage")
    );
    let br_and_next = format!(
        r#"<w:p><w:r><w:t>P</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="40"/>{}</w:pPr><w:r><w:br w:type="page"/></w:r></w:p>{h1}{}"#,
        sect("nextPage"),
        sect("nextPage")
    );
    let text_br_and_next = format!(
        r#"<w:p><w:r><w:t>P</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="40"/>{}</w:pPr><w:r><w:t>E</w:t></w:r><w:r><w:br w:type="page"/></w:r></w:p>{h1}{}"#,
        sect("nextPage"),
        sect("nextPage")
    );
    let br_and_cont = format!(
        r#"<w:p><w:r><w:t>P</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="40"/>{}</w:pPr><w:r><w:br w:type="page"/></w:r></w:p>{h1}{}"#,
        sect("nextPage"),
        sect("continuous")
    );
    for mode in [12, 14, 15] {
        let top = y_of(mode, &plain_page_break);
        let kept = y_of(mode, &plain_section);
        assert!(kept > top, "mode {mode}: {kept} vs {top}");
        assert_eq!(y_of(mode, &br_and_next), kept, "mode {mode}");
        assert_eq!(y_of(mode, &text_br_and_next), kept, "mode {mode}");
        assert_eq!(y_of(mode, &br_and_cont), kept, "mode {mode}");
    }
}

#[test]
fn top_and_between_paragraph_borders_move_below_full_width_wraps() {
    const EMU_PER_PT: i64 = 12_700;
    let pt = |n: i64| Length::from_points(n).unwrap().units();
    let bdr = r#"<w:pBdr><w:top w:val="single" w:sz="24" w:space="6" w:color="000000"/><w:bottom w:val="single" w:sz="24" w:space="6" w:color="000000"/></w:pBdr>"#;
    let between = r#"<w:pBdr><w:top w:val="single" w:sz="24" w:space="6" w:color="000000"/><w:bottom w:val="single" w:sz="24" w:space="6" w:color="000000"/><w:between w:val="single" w:sz="24" w:space="6" w:color="000000"/></w:pBdr>"#;
    let place = |mode: u32,
                 wrap: &str,
                 (width_pt, y_pt): (i64, i64),
                 (p1_bdr, p2_bdr): (&str, &str),
                 before: i64| {
        let shape = AnchoredShape {
            across: ("margin", 0),
            down: ("margin", y_pt * EMU_PER_PT),
            size: (width_pt * EMU_PER_PT, 30 * EMU_PER_PT),
            wrap,
            outline: None,
            text: None,
        };
        let body = format!(
            r#"<w:p><w:pPr>{p1_bdr}<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r>{}</w:r><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr>{p2_bdr}<w:spacing w:before="{before}" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#,
            shape.drawing()
        );
        let pass = testing::pass_with(
            &body,
            ("", Some(mode)),
            None,
            Numbering::default(),
            testing::on_base_with(|p| p.with_variant(crate::quirks::BetweenBorders::Drawn)),
        );
        let (_, x, y) = find(&pass.list, 'B');
        (x, y * DOT)
    };

    for (mode, wrap) in [
        (14, testing::SQUARE_WRAP),
        (15, testing::SQUARE_WRAP),
        (14, "<wp:wrapTopAndBottom/>"),
        (15, "<wp:wrapTopAndBottom/>"),
    ] {
        let (_, plain_y) = place(mode, wrap, (468, 15), ("", ""), 0);
        let (_, bordered_y) = place(mode, wrap, (468, 15), ("", bdr), 0);
        let (_, spaced_y) = place(mode, wrap, (468, 15), ("", bdr), 200);
        assert!(
            (bordered_y - plain_y - pt(9)).abs() <= DOT,
            "mode {mode} {wrap}: {}",
            bordered_y - plain_y
        );
        assert!(
            (spaced_y - bordered_y - pt(10)).abs() <= DOT,
            "mode {mode} {wrap}: {}",
            spaced_y - bordered_y
        );
    }

    // Narrow wrapSquare keeps the bordered paragraph beside it rather than pushing it below.
    let (wide_x, wide_y) = place(15, testing::SQUARE_WRAP, (468, 15), ("", bdr), 0);
    let (narrow_x, narrow_y) = place(15, testing::SQUARE_WRAP, (150, 15), ("", bdr), 0);
    assert!(narrow_x > wide_x + pt(140) && narrow_y < wide_y - pt(20));

    // A w:between border drops its leading space when pushed below a full-width wrap, adding
    // only width + space (9 pt) below the wrap bottom.
    let (_, plain_y) = place(15, testing::SQUARE_WRAP, (468, 22), ("", ""), 0);
    let (_, between_y) = place(15, testing::SQUARE_WRAP, (468, 22), (between, between), 0);
    assert!(
        (between_y - plain_y - pt(9)).abs() <= DOT,
        "between delta: {}",
        between_y - plain_y
    );
}

#[test]
fn auto_line_spacing_page_fit_includes_below_text_drop() {
    let frac = r#"<w:r><w:t>X</w:t></w:r><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath>"#;
    // Measure the fraction line's `single + drop` height in twips via `A`, `B` (plain), `X` (frac),
    // and `C` (plain): `(C - B) - (B - A)` equals the fraction line's full height (`single + drop`).
    let probe = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>{frac}</w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:t>C</w:t></w:r></w:p>{LETTER_ONE_INCH_SECT}"#
    );
    let probe_list = lay_out(&probe, NORMAL, Some(15));
    let plain_h = find(&probe_list, 'B').2 - find(&probe_list, 'A').2;
    let frac_h = (find(&probe_list, 'C').2 - find(&probe_list, 'B').2) - plain_h;
    let frac_twips = (frac_h * DOT) / Length::UNITS_PER_TWIP;
    // Under both single (240) and multiple (276, 1.15x) automatic spacing, the page-bottom fit
    // threshold includes the fraction's below-text drop (`single + drop`) while allowing multiple
    // spacing's extra leading above single spacing to extend into the bottom margin.
    let page_of_x = |line_val: i64, rem_twips: i64| {
        use std::fmt::Write;
        let fill = 12_960 - rem_twips;
        let mut body = String::new();
        for _ in 0..(fill / 1000) {
            body.push_str(r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="1000" w:lineRule="exact"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p>"#);
        }
        if fill % 1000 > 0 {
            let _ = write!(
                body,
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{}" w:lineRule="exact"/></w:pPr><w:r><w:t>F</w:t></w:r></w:p>"#,
                fill % 1000
            );
        }
        let _ = write!(
            body,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{line_val}" w:lineRule="auto"/></w:pPr>{frac}</w:p>{LETTER_ONE_INCH_SECT}"#
        );
        find(&lay_out(&body, NORMAL, Some(15)), 'X').0
    };
    let just_below = frac_twips - 20;
    let just_above = frac_twips + 10;
    assert_eq!(page_of_x(240, just_below), 1);
    assert_eq!(page_of_x(240, just_above), 0);
    assert_eq!(page_of_x(276, just_below), 1);
    assert_eq!(page_of_x(276, just_above), 0);
}

#[test]
fn continuous_section_end_drops_trailing_page_break_before_mode_15() {
    use crate::quirks::ContinuousSectionEnd::KeepsSpacesWithoutLine;

    let sect = |kind: &str, cols: u32| {
        format!(
            r#"<w:sectPr><w:type w:val="{kind}"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="{cols}" w:space="720"/></w:sectPr>"#
        )
    };
    let target = testing::on_base_with(|p| p.with_variant(KeepsSpacesWithoutLine));
    let place = |mode: Option<u32>, s0: &str, p2: &str, s1: &str| {
        let body = format!(
            "<w:p><w:r><w:t>B</w:t></w:r></w:p><w:p><w:pPr>{s0}</w:pPr>{p2}</w:p><w:p><w:r><w:t>A</w:t></w:r></w:p>{s1}"
        );
        let pass = testing::pass_with(&body, ("", mode), None, Numbering::default(), target);
        let a = find(&pass.list, 'A');
        (a.0, a.2)
    };
    let br = r#"<w:r><w:br w:type="page"/></w:r>"#;
    let c1 = sect("continuous", 1);
    let c2 = sect("continuous", 2);
    let np = sect("nextPage", 1);
    let m14_lone = place(Some(14), &c1, br, &c1);
    let m12_lone = place(Some(12), &c1, br, &c1);
    let m15_lone = place(Some(15), &c1, br, &c1);
    let m14_text_before = place(Some(14), &c1, &format!("<w:r><w:t>M</w:t></w:r>{br}"), &c1);
    let m14_text_after = place(Some(14), &c1, &format!("{br}<w:r><w:t>M</w:t></w:r>"), &c1);
    let m14_two_breaks = place(Some(14), &c1, &format!("{br}{br}"), &c1);
    let m14_next_page = place(Some(14), &c1, br, &np);
    let m14_two_col = place(Some(14), &c2, br, &c1);
    assert_eq!(
        (
            m14_lone.0,
            m12_lone.0,
            m15_lone.0,
            m14_text_before.0,
            m14_text_after.0,
            m14_two_breaks.0,
            m14_next_page.0,
            m14_two_col.0,
        ),
        (0, 0, 1, 0, 1, 1, 1, 0)
    );
    assert!(m14_two_breaks.1 > m15_lone.1);
    assert!(m14_two_col.1 < m14_lone.1);
}

/// The device dot in units, the places in units of the glyphs of the first line of a paragraph
/// aligned `thaiDistribute` with a right indent of 3 pt in compatibility mode 14 that repeats
/// `unit`, on the profile of a target whose device steps glyphs by whole dots
/// (`GridAdvances::RightEdgeSteps`) with the variant `slots`, and the step from the first glyph
/// of its last line to the second.
fn thai_mode_14_places(unit: &str, slots: crate::quirks::ThaiDeviceSlots) -> (i64, Vec<i64>, i64) {
    let text = unit.repeat(200);
    let body = format!(
        r#"<w:p><w:pPr><w:ind w:right="60"/><w:jc w:val="thaiDistribute"/></w:pPr><w:r><w:rPr><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
    );
    let steps = crate::profile::testing::Machine::all()
        .map(|target| target.profile().unwrap())
        .find(|profile| {
            profile.quirks().grid_advances == crate::quirks::GridAdvances::RightEdgeSteps
        })
        .expect("a target steps glyphs by whole dots");
    let profile = steps.with_variant(slots);
    let target = (profile.device(), profile.quirks());
    let dot = target.0.dots(1).units();
    let pass = testing::pass_with(&body, ("", Some(14)), None, Numbering::default(), target);
    let mut lines: Vec<(i64, Vec<i64>)> = Vec::new();
    for item in pass.list.pages()[0].painted() {
        let Painted::Glyphs(run) = item else { continue };
        for glyph in &run.glyphs {
            let y = glyph.y.units();
            match lines.iter_mut().find(|(at, _)| *at == y) {
                Some((_, xs)) => xs.push(glyph.x.units()),
                None => lines.push((y, vec![glyph.x.units()])),
            }
        }
    }
    lines.sort_unstable();
    let last = &lines.last().unwrap().1;
    (dot, lines[0].1.clone(), last[1] - last[0])
}

#[test]
fn spreads_the_room_of_a_justified_thai_line_below_mode_15_over_its_cluster_gaps() {
    use crate::quirks::ThaiDeviceSlots::{ClusterGaps, StretchedSpaces};
    let (dot, spread, width) = thai_mode_14_places("\u{0E01}", ClusterGaps);
    let steps: Vec<i64> = spread.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let gaps = i64::try_from(steps.len()).unwrap();
    // The writer places each glyph a few units off its dot, so the extra of each step over the
    // device width counts in dots rounded.
    let extras: Vec<i64> = steps
        .iter()
        .map(|step| (step - width + dot / 2).div_euclid(dot))
        .collect();
    let room = extras.iter().sum::<i64>();
    assert!(room > 0, "{steps:?}");
    // Each glyph steps by its device width, and the k-th gap takes a dot where the even share
    // k × room / gaps of the line's room rounded down rises.
    for (k, extra) in (1..).zip(&extras) {
        assert_eq!(
            *extra,
            k * room / gaps - (k - 1) * room / gaps,
            "{k} {extras:?}"
        );
    }
    // The other variant keeps each gap's share rounded.
    assert_ne!(thai_mode_14_places("\u{0E01}", StretchedSpaces).1, spread);
}

fn script_justified_letter_xs(
    jc: Option<&str>,
    bidi: bool,
    sz: u32,
    text: &str,
) -> (i64, Vec<(i64, i64)>) {
    let profile = crate::profile::Profile::of(crate::Target::default()).unwrap();
    let dot = profile.device().dots(1).units();
    let target = (profile.device(), profile.quirks());
    let jc_xml = jc.map_or(String::new(), |v| format!(r#"<w:jc w:val="{v}"/>"#));
    let bidi_xml = if bidi { "<w:bidi/>" } else { "" };
    let rtl_xml = if bidi { "<w:rtl/>" } else { "" };
    let body = format!(
        r#"<w:p><w:pPr>{bidi_xml}{jc_xml}</w:pPr><w:r><w:rPr><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/>{rtl_xml}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    );
    let pass = testing::pass_with(&body, ("", Some(15)), None, Numbering::default(), target);
    let mut out = Vec::new();
    for item in pass.list.pages()[0].painted() {
        let Painted::Glyphs(run) = item else { continue };
        for glyph in &run.glyphs {
            if !run.glyph_text(glyph).unwrap_or("").trim().is_empty() {
                out.push((glyph.y.units() / DOT, glyph.x.units()));
            }
        }
    }
    (dot, out)
}

fn script_justified_span(jc: Option<&str>, bidi: bool, sz: u32, text: &str) -> (i64, i64, i64) {
    let (dot, pts) = script_justified_letter_xs(jc, bidi, sz, text);
    let mut xs: Vec<i64> = pts.into_iter().map(|(_, x)| x).collect();
    xs.sort_unstable();
    (dot, *xs.first().unwrap(), *xs.last().unwrap())
}

#[test]
fn script_justified_last_lines_step_words_forward() {
    // 11 pt (sz=22 -> drawn at 11.04 pt, > nominal): EdgeCheck pulls start/both lines back, while
    // lowKashida, mediumKashida, highKashida, and thaiDistribute never pull back inside words or
    // at word starts, producing a strictly wider span.
    let latin = "aaaaaa aaaaaa aaaaaa aaaaaa aaaaaa aaaaaa";
    let (dot, omit_l, omit_r) = script_justified_span(None, false, 22, latin);
    let (_, both_l, both_r) = script_justified_span(Some("both"), false, 22, latin);
    let (_, low_l, low_r) = script_justified_span(Some("lowKashida"), false, 22, latin);
    assert_eq!((omit_l, omit_r), (both_l, both_r));
    for jc in ["mediumKashida", "highKashida", "thaiDistribute"] {
        let (_, l, r) = script_justified_span(Some(jc), false, 22, latin);
        assert_eq!((low_l, low_r), (l, r));
    }
    assert!(low_r - low_l > omit_r - omit_l);

    // 12.5 pt (sz=25 -> 104 ppem, drawn 52 dots < nominal 52.0833 dots per 500-unit glyph):
    // both ordinary spaces and NBSP (U+00A0) trigger word-start forward snaps so they land on the
    // same device dot, ahead of an uninterrupted no-space word of the same length.
    let latin_long = "aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa";
    let latin_nbsp = latin_long.replace(' ', "\u{00A0}");
    let latin_joined = latin_long.replace(' ', "a");
    let (_, _, sp_r) = script_justified_span(Some("lowKashida"), false, 25, latin_long);
    let (_, _, nbsp_r) = script_justified_span(Some("lowKashida"), false, 25, &latin_nbsp);
    let (_, _, joined_r) = script_justified_span(Some("lowKashida"), false, 25, &latin_joined);
    assert!((sp_r - nbsp_r).abs() < dot, "sp={sp_r} nbsp={nbsp_r}");
    assert!(
        nbsp_r - joined_r >= dot * 2,
        "nbsp={nbsp_r} joined={joined_r}"
    );
}

#[test]
fn script_justified_last_lines_anchor_rtl_edges() {
    // RTL last line with trailing space keeps its rightmost letter anchored at the same edge, and
    // an LTR paragraph with an RTL stretch keeps its visual left edge anchored at the left margin.
    let rtl_plain = "\u{0627}\u{0628}\u{062A} \u{0627}\u{0628}\u{062A} \u{0627}\u{0628}\u{062A} \u{0627}\u{0628}\u{062A}";
    let rtl_trail = format!("{rtl_plain} ");
    let (dot, _, plain_r) = script_justified_span(Some("lowKashida"), true, 22, rtl_plain);
    let (_, _, trail_r) = script_justified_span(Some("lowKashida"), true, 22, &rtl_trail);
    // The writer writes the trailing space first in the text object of the line's leftmost
    // glyph (RightToLeftEndSpaceObject::LeftmostObject), and its adjustment to the first letter
    // is a whole thousandth of the em: the letters may move by up to half of one, in units.
    let half_thousandth_of_the_em = 11 * 25_400 / 2000;
    assert!(
        (plain_r - trail_r).abs() <= half_thousandth_of_the_em,
        "{plain_r} {trail_r}"
    );
    let (_, ar_omit_l, ar_omit_r) = script_justified_span(None, false, 22, rtl_plain);
    let (_, ar_low_l, ar_low_r) = script_justified_span(Some("lowKashida"), false, 22, rtl_plain);
    assert!((ar_low_l - ar_omit_l).abs() <= dot);
    assert!(ar_low_r >= ar_omit_r);
}

#[test]
fn script_justified_nonlast_lines_step_words_without_edge_check() {
    let two_line = "aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa";
    let first_line_word_span = |jc: &str| {
        let (_, pts) = script_justified_letter_xs(Some(jc), false, 22, two_line);
        let first_y = pts.iter().map(|&(y, _)| y).min().unwrap();
        let last_y = pts.iter().map(|&(y, _)| y).max().unwrap();
        assert!(last_y > first_y, "expected two lines for {jc}");
        let line1: Vec<i64> = pts
            .into_iter()
            .filter_map(|(y, x)| (y == first_y).then_some(x))
            .collect();
        line1[9] - line1[0]
    };
    assert!(first_line_word_span("lowKashida") > first_line_word_span("both"));
    assert_eq!(
        first_line_word_span("lowKashida"),
        first_line_word_span("thaiDistribute")
    );
}

#[test]
fn paginates_many_repeated_page_breaks_in_one_paragraph() {
    let breaks = r#"<w:br w:type="page"/>"#.repeat(2_048);
    let many_body = format!("<w:p><w:r>{breaks}<w:t>Z</w:t></w:r></w:p>");
    let plain_body = "<w:p><w:r><w:t>Z</w:t></w:r></w:p>";
    let target = testing::on_base();
    let many = testing::pass_with(
        &many_body,
        (NORMAL, None),
        None,
        Numbering::default(),
        target,
    )
    .list;
    let plain = testing::pass_with(
        plain_body,
        (NORMAL, None),
        None,
        Numbering::default(),
        target,
    )
    .list;
    assert_eq!(many.pages().len(), 2_049);
    let (page, x, y) = find(&many, 'Z');
    let (_, plain_x, plain_y) = find(&plain, 'Z');
    assert_eq!(page, 2_048);
    assert_eq!((x, y), (plain_x, plain_y));
}
