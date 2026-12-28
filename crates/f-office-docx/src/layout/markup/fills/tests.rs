//! The fills of the comments' ranges on the pages, in each variant of `CommentFill`, and their
//! brackets in each variant of `CommentBracket`.

use f_office_paint::{GroupPlaces, Item, PathCommand, Point, Rect};
use f_office_units::Length;

use crate::grid::DOT;
use crate::params::{BRACKET_LINE, CLOSING_BRACKET_GAP, OPENING_BRACKET_GAP};
use crate::testing::WordParts;

/// The page's size and margins of the test documents.
const SECTION: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#;

/// A run of `text`, with its spaces kept.
fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// The fills and the brackets on the first page of the document of `body`, whose comments
/// part holds the comment 1, on `target` with all markup, in the variant `variant` of
/// `CommentFill` and with brackets one dot wide over the line's box. The body has no comment
/// reference, so that the page shows no balloon and prints at its own size: the rectangles one
/// dot wide are the brackets, and the others the fills, which no other item of these pages
/// draws.
fn fills(
    body: &str,
    target: crate::profile::testing::Machine,
    variant: &str,
) -> (Vec<Rect>, Vec<Rect>) {
    rects(body, target, variant)
        .into_iter()
        .partition(|rect| rect.width != Length::from_units(DOT))
}

/// The rectangles on the first page of the document of `body`, as for [`fills`].
fn rects(body: &str, target: crate::profile::testing::Machine, variant: &str) -> Vec<Rect> {
    let quirks = [("CommentFill", variant), ("CommentBracket", "LineBoxDot")];
    items(body, target, &quirks)
        .into_iter()
        .filter_map(|item| match item {
            Item::Rect(rect) => Some(rect),
            _ => None,
        })
        .collect()
}

/// The items on the first page of the document of `body`, whose comments part holds the
/// comment 1, on `target` with all markup and the quirks' variants `quirks`, by their names.
fn items(
    body: &str,
    target: crate::profile::testing::Machine,
    quirks: &[(&str, &str)],
) -> Vec<Item> {
    let comments = r#"<w:comment w:id="1" w:author="Ann"><w:p/></w:comment>"#;
    let bytes = crate::testing::docx(&format!("{body}{SECTION}"))
        .word_part(
            "rIdComments",
            "comments",
            "comments.xml",
            "comments",
            comments,
        )
        .zip()
        .unwrap();
    let package = f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
    let options = crate::Options {
        configuration: target.configuration(),
        overrides: quirks
            .iter()
            .fold(target.overrides(), |overrides, (name, variant)| {
                overrides.with_quirk(name, variant)
            }),
        markup_mode: crate::revisions::MarkupMode::AllMarkup,
        ..crate::Options::default()
    };
    let pages = crate::layout(
        &package,
        (&crate::layout::testing::Fake, &crate::ArtPictures::new()),
        &options,
    )
    .unwrap()
    .value;
    pages.pages()[0].items().to_vec()
}

/// The fill of the comment's range and the brackets of the kind `PixelBar` on the first page
/// of the document of `body` on `target`, as for [`items`], with the text box's fill: each
/// bracket's bar and serifs, the bounds of each, left, top, right and bottom.
fn pixel_brackets(
    body: &str,
    target: crate::profile::testing::Machine,
) -> (Rect, Vec<[[Length; 4]; 3]>) {
    let quirks = [("CommentFill", "TextBox"), ("CommentBracket", "PixelBar")];
    let items = items(body, target, &quirks);
    let fill = items
        .iter()
        .find_map(|item| match item {
            Item::Rect(rect) => Some(rect.clone()),
            _ => None,
        })
        .unwrap();
    let bounds = |item: &Item| {
        let Item::Path(path) = item else {
            panic!("{item:?}");
        };
        let points: Vec<Point> = path.commands.iter().flat_map(PathCommand::points).collect();
        let (xs, ys) = (points.iter().map(|p| p.x), points.iter().map(|p| p.y));
        [
            xs.clone().min().unwrap(),
            ys.clone().min().unwrap(),
            xs.max().unwrap(),
            ys.max().unwrap(),
        ]
    };
    let brackets = items
        .iter()
        .filter_map(|item| match item {
            Item::Group(group) if group.places == GroupPlaces::Points => Some(group),
            _ => None,
        })
        .map(|group| {
            assert_eq!(group.items.len(), 3, "{group:?}");
            [
                bounds(&group.items[0]),
                bounds(&group.items[1]),
                bounds(&group.items[2]),
            ]
        })
        .collect();
    (fill, brackets)
}

/// The fill of a range over the last word of a paragraph and the space after it, in both
/// variants, on `target`, from the paragraph's properties `ppr`.
fn last_word_fills(ppr: &str, target: crate::profile::testing::Machine) -> (Rect, Rect) {
    let body = format!(
        r#"<w:p><w:pPr>{ppr}</w:pPr>{}<w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/></w:p>"#,
        run("aaa "),
        run("bbb ")
    );
    let one = |variant| {
        let (fills, brackets) = fills(&body, target, variant);
        assert_eq!(
            (fills.len(), brackets.len()),
            (1, 2),
            "{target:?} {variant}"
        );
        fills[0].clone()
    };
    (one("TextBox"), one("LineBox"))
}

#[test]
fn fills_a_range_on_its_line_without_the_spaces_at_the_line_end() {
    for target in crate::profile::testing::Machine::all() {
        let (text, line) = last_word_fills("", target);
        assert_eq!(text.x, line.x, "{target:?}");
        assert!(text.width < line.width, "{target:?}");
        assert!(text.height <= line.height, "{target:?}");
    }
}

#[test]
fn fills_the_text_of_a_double_line_and_the_whole_box_of_an_exact_one() {
    for target in crate::profile::testing::Machine::all() {
        let (text, line) =
            last_word_fills(r#"<w:spacing w:line="480" w:lineRule="auto"/>"#, target);
        assert!(text.height < line.height, "{target:?}");
        let (text, line) =
            last_word_fills(r#"<w:spacing w:line="600" w:lineRule="exact"/>"#, target);
        assert_eq!((text.y, text.height), (line.y, line.height), "{target:?}");
    }
}

#[test]
fn fills_a_range_without_the_space_before_its_reference_at_the_paragraph_end() {
    let reference = r#"<w:r><w:commentReference w:id="1"/></w:r>"#;
    let inside = format!(
        r#"<w:p>{}<w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/>{reference}</w:p>"#,
        run("aaa "),
        run("bbb ")
    );
    let outside = format!(
        r#"<w:p>{}<w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/>{}{reference}</w:p>"#,
        run("aaa "),
        run("bbb"),
        run(" ")
    );
    for target in crate::profile::testing::Machine::all() {
        let page = rects(&inside, target, "TextBox");
        assert!(!page.is_empty(), "{target:?}");
        assert_eq!(page, rects(&outside, target, "TextBox"), "{target:?}");
    }
}

#[test]
fn fills_nothing_of_an_empty_range() {
    let body = format!(
        r#"<w:p>{}<w:commentRangeStart w:id="1"/><w:commentRangeEnd w:id="1"/>{}</w:p>"#,
        run("aaa "),
        run("bbb")
    );
    for target in crate::profile::testing::Machine::all() {
        for variant in ["TextBox", "LineBox"] {
            let (fills, brackets) = fills(&body, target, variant);
            assert!(
                fills.is_empty() && brackets.is_empty(),
                "{target:?} {variant}"
            );
        }
    }
}

#[test]
fn brackets_a_range_over_paragraphs_at_its_first_and_its_last_line() {
    let body = format!(
        r#"<w:p>{}<w:commentRangeStart w:id="1"/>{}</w:p><w:p>{}<w:commentRangeEnd w:id="1"/>{}</w:p>"#,
        run("aaa "),
        run("bbb"),
        run("ccc"),
        run(" ddd")
    );
    for target in crate::profile::testing::Machine::all() {
        for variant in ["TextBox", "LineBox"] {
            let (fills, brackets) = fills(&body, target, variant);
            assert_eq!(
                (fills.len(), brackets.len()),
                (2, 2),
                "{target:?} {variant}"
            );
            let (first, last) = (&fills[0], &fills[1]);
            assert!(first.y < last.y, "{target:?} {variant}");
            assert_eq!(brackets[0].x, first.x, "{target:?} {variant}");
            assert_eq!(
                brackets[1].x + brackets[1].width,
                last.x + last.width,
                "{target:?} {variant}"
            );
        }
    }
}

/// A length of `hundredths` hundredths of a point, the tolerance of the writer's offsets.
fn hundredths(hundredths: i64) -> Length {
    Length::from_units(hundredths * Length::UNITS_PER_POINT / 100)
}

#[test]
fn draws_pixel_bars_outside_the_fill_with_serifs_into_the_range() {
    let body = format!(
        r#"<w:p>{}<w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/>{}</w:p>"#,
        run("aaa "),
        run("bbb"),
        run(" ccc")
    );
    for target in crate::profile::testing::Machine::all() {
        let (fill, brackets) = pixel_brackets(&body, target);
        let [opening, closing] = brackets.as_slice() else {
            panic!("{target:?} {brackets:?}");
        };
        let opening_left = fill.x - OPENING_BRACKET_GAP;
        let closing_left = fill.x + fill.width + CLOSING_BRACKET_GAP;
        check_pixel_bracket(opening, (opening_left, true), &fill, target);
        check_pixel_bracket(closing, (closing_left, false), &fill, target);
    }
}

/// Checks a bracket of the kind `PixelBar`, its bar's and serifs' bounds `bracket`, against its
/// bar's left edge `left`, whether it opens the range, and the range's fill `fill`.
fn check_pixel_bracket(
    bracket: &[[Length; 4]; 3],
    (left, opening): (Length, bool),
    fill: &Rect,
    target: crate::profile::testing::Machine,
) {
    let near = |a: Length, b: Length| (a - b).units().abs() <= hundredths(1).units();
    let [bar, top, bottom] = bracket;
    assert!(near(bar[0], left), "{target:?} {bracket:?} {fill:?}");
    assert!(
        near(bar[2] - bar[0], BRACKET_LINE),
        "{target:?} {bracket:?}"
    );
    // The bar lies inside the fill's height, and the serifs reach past its ends and into the
    // range.
    assert!(
        bar[1] > fill.y && bar[3] < fill.y + fill.height,
        "{target:?}"
    );
    assert!(
        top[1] < bar[1] && bottom[3] > bar[3],
        "{target:?} {bracket:?}"
    );
    for serif in [top, bottom] {
        let reach = if opening {
            serif[2] - bar[2]
        } else {
            bar[0] - serif[0]
        };
        assert!(reach > Length::ZERO, "{target:?} {bracket:?}");
    }
}

#[test]
fn closes_a_pixel_bar_after_the_space_that_the_fill_leaves_out() {
    let range = |text: &str| {
        format!(
            r#"<w:p>{}<w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/></w:p>"#,
            run("aaa "),
            run(text)
        )
    };
    for target in crate::profile::testing::Machine::all() {
        let (word_fill, word) = pixel_brackets(&range("bbb"), target);
        let (space_fill, space) = pixel_brackets(&range("bbb "), target);
        // The fill stops at the word in both, to a part of a dot; the closing bar follows the
        // range's space.
        let right = |fill: &Rect| fill.x + fill.width;
        let apart = (right(&word_fill) - right(&space_fill)).units().abs();
        assert!(apart < hundredths(10).units(), "{target:?}");
        let (word_bar, space_bar) = (word[1][0], space[1][0]);
        assert!(
            space_bar[0] > word_bar[2],
            "{target:?} {word_bar:?} {space_bar:?}"
        );
        assert_eq!(word[0], space[0], "{target:?}");
    }
}

#[test]
fn raises_pixel_bars_with_the_line_s_tallest_run_outside_the_range() {
    let line = |after: &str| {
        format!(
            r#"<w:p>{}<w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/>{after}</w:p>"#,
            run("aaa "),
            run("bbb")
        )
    };
    let tall =
        r#"<w:r><w:rPr><w:sz w:val="48"/></w:rPr><w:t xml:space="preserve"> ccc</w:t></w:r>"#;
    for target in crate::profile::testing::Machine::all() {
        let (_, plain) = pixel_brackets(&line(&run(" ccc")), target);
        let (_, raised) = pixel_brackets(&line(tall), target);
        let (plain, raised) = (plain[0][0], raised[0][0]);
        // The bar takes the tall run's heights in whole pixels, though the run lies outside the
        // range.
        assert!(
            raised[3] - raised[1] > plain[3] - plain[1],
            "{target:?} {plain:?} {raised:?}"
        );
    }
}
