//! The side lines and the shading of a paragraph that runs from one page onto the next, which
//! a target draws on each part of it or on its last part only.
//! And the page on which a paragraph whose last line ends with a page break closes, where the
//! top line of a paragraph stands that keep lines together moves whole to the next page, what
//! a paragraph that holds a page break alone draws of its borders, and where the box of a
//! paragraph that starts with a page break starts.

use crate::layout::testing::{NORMAL, filler, find, on_base_with, pass_with, rects};
use crate::numbering::Numbering;
use crate::quirks::{
    LeadingBreakBorders, LeadingPageBreak, LonePageBreakBorders, MovedBoxTop, PageBreakEnd,
    ParagraphPartFrames,
};
use f_office_paint::DisplayList;

/// A rectangle of a page in device dots: x, y, width and height, as `rects` gives it.
type Rect = (i64, i64, i64, i64);

/// The text of a paragraph of six lines, one letter each, with a line break between them.
const LINES: &str = "U</w:t><w:br/><w:t>V</w:t><w:br/><w:t>W</w:t><w:br/><w:t>X</w:t><w:br/><w:t>Y</w:t><w:br/><w:t>Z";

/// The rectangles of the first two pages, each sorted, and the page and baseline of each line
/// of a paragraph of six lines with the properties `props`, without widow control, after 60
/// lines that leave room for four of its lines on the first page, laid out under `rule`.
fn split(props: &str, rule: ParagraphPartFrames) -> ([Vec<Rect>; 2], Vec<(usize, i64)>) {
    let props = format!(r#"<w:widowControl w:val="0"/>{props}"#);
    six_lines(&props, |p| p.with_variant(rule))
}

/// The rectangles of the first two pages, each sorted, and the page and baseline of each line
/// of a paragraph of six lines with the properties `props`, after 60 lines that leave room
/// for four of its lines on the first page, laid out for the base target with the quirks that
/// `change` sets.
fn six_lines(
    props: &str,
    change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
) -> ([Vec<Rect>; 2], Vec<(usize, i64)>) {
    let paragraph = format!("<w:p><w:pPr>{props}</w:pPr><w:r><w:t>{LINES}</w:t></w:r></w:p>");
    let body = filler(60) + &paragraph;
    let target = on_base_with(change);
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let lines = "UVWXYZ"
        .chars()
        .map(|ch| {
            let (page, _, baseline) = find(&list, ch);
            (page, baseline)
        })
        .collect();
    let pages = [0, 1].map(|page| {
        let mut drawn = rects(&list, page);
        drawn.sort_unstable();
        drawn
    });
    (pages, lines)
}

/// Side lines of `single` 1 pt wide, 4 pt from the text, and a gray fill.
const FRAMED: &str = r#"<w:pBdr><w:left w:val="single" w:sz="8" w:space="4"/><w:right w:val="single" w:sz="8" w:space="4"/></w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#;

#[test]
fn draws_the_side_lines_and_shading_of_each_part_where_the_target_does() {
    let ([last_first, last_second], lines) = split(FRAMED, ParagraphPartFrames::LastPart);
    let ([each_first, each_second], each_lines) = split(FRAMED, ParagraphPartFrames::EachPart);
    // Four lines stay on the first page and two go to the second, under both rules.
    let pages: Vec<usize> = lines.iter().map(|line| line.0).collect();
    assert_eq!(pages, [0, 0, 0, 0, 1, 1]);
    assert_eq!(lines, each_lines);
    // The last part is drawn the same: its fill and its two side lines.
    assert_eq!(last_second.len(), 3, "{last_second:?}");
    assert_eq!(last_second, each_second);
    // The first part has nothing on the last part's target, and its own fill and side lines
    // on the other.
    assert!(last_first.is_empty(), "{last_first:?}");
    assert_eq!(each_first.len(), 3, "{each_first:?}");
    assert_part_spans(&each_first, (lines[0].1, lines[3].1));
    // The side lines and the fill of both parts have the same places across.
    let across = |drawn: &[Rect]| drawn.iter().map(|r| (r.0, r.2)).collect::<Vec<_>>();
    assert_eq!(across(&each_first), across(&each_second));
}

/// Asserts that each piece of a part runs from above the baseline `first` of its first line
/// down to below the baseline `last` of its last line, by less than a line of 10 pt (41.67
/// dots), and that all of them end at one bottom.
fn assert_part_spans(part: &[Rect], (first, last): (i64, i64)) {
    let bottoms: Vec<i64> = part.iter().map(|r| r.1 + r.3).collect();
    let tops_above = part.iter().all(|r| r.1 < first);
    assert!(tops_above, "{part:?}");
    assert!(
        bottoms.windows(2).all(|pair| pair[0] == pair[1]),
        "{part:?}"
    );
    let bottom = bottoms[0];
    assert!(bottom > last && bottom - last < 42, "{bottom} {last}");
}

#[test]
fn leaves_a_split_paragraph_without_side_lines_or_shading_as_it_was() {
    let border = r#"<w:pBdr><w:top w:val="single" w:sz="8" w:space="1"/></w:pBdr>"#;
    for props in ["", border] {
        assert_eq!(
            split(props, ParagraphPartFrames::LastPart),
            split(props, ParagraphPartFrames::EachPart),
            "{props}"
        );
    }
}

/// A box of `single` 1 pt wide, 1 pt from the text above and below and 4 pt at the sides.
const BOX: &str = r#"<w:pBdr><w:top w:val="single" w:sz="8" w:space="1"/><w:left w:val="single" w:sz="8" w:space="4"/><w:bottom w:val="single" w:sz="8" w:space="1"/><w:right w:val="single" w:sz="8" w:space="4"/></w:pBdr>"#;

/// The rectangles of the first two pages, each sorted, and the page and baseline of "N", of a
/// paragraph "B" with the properties `props` whose line ends with a page break, before a
/// paragraph "N", laid out under `rule`.
fn break_end(props: &str, rule: PageBreakEnd) -> ([Vec<Rect>; 2], (usize, i64)) {
    let body = format!(
        r#"<w:p><w:pPr>{props}</w:pPr><w:r><w:t>B</w:t><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>"#
    );
    let target = on_base_with(|p| p.with_variant(rule));
    let list = pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list;
    let (page, _, baseline) = find(&list, 'N');
    let pages = [0, 1].map(|page| {
        let mut drawn = rects(&list, page);
        drawn.sort_unstable();
        drawn
    });
    (pages, (page, baseline))
}

#[test]
fn closes_a_paragraph_that_a_page_break_ends_on_the_page_of_the_break_where_the_target_does() {
    let ([first, second], next) = break_end(BOX, PageBreakEnd::BreakPage);
    // The box closes under "B": its four lines stand on the first page, none on the second.
    assert_eq!(first.len(), 4, "{first:?}");
    assert!(second.is_empty(), "{second:?}");
    // "N" starts the second page where it does after a paragraph without a border.
    let (_, plain) = break_end("", PageBreakEnd::BreakPage);
    assert_eq!(next, plain);
    assert_eq!(next.0, 1);
    assert_eq!(break_end("", PageBreakEnd::NextPage).1, plain);
    // The earlier layout closes the box at the top of the second page, above "N".
    let ([_, second], later) = break_end(BOX, PageBreakEnd::NextPage);
    assert_ne!(second, Vec::<Rect>::new());
    assert!(later.0 == 1 && later.1 > plain.1, "{later:?} {plain:?}");
}

#[test]
fn counts_the_bookmark_of_a_paragraph_of_a_page_break_on_the_page_that_it_starts() {
    let body = r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="m"/><w:bookmarkEnd w:id="0"/><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>"#;
    for rule in [PageBreakEnd::NextPage, PageBreakEnd::BreakPage] {
        let target = on_base_with(|p| p.with_variant(rule));
        let pass = pass_with(body, (NORMAL, None), None, Numbering::default(), target);
        assert_eq!(
            pass.bookmarks
                .get(&crate::bookmark::BookmarkKey::new("m"))
                .map(String::as_str),
            Some("2"),
            "{rule:?}"
        );
    }
}

/// The rectangles of the first two pages and the page and baseline of each line of a box of
/// six lines kept together (`w:keepLines`), after 60 lines that leave room for four of them on
/// the first page, laid out under `rule`.
fn kept_box(rule: MovedBoxTop) -> ([Vec<Rect>; 2], Vec<(usize, i64)>) {
    six_lines(&format!("<w:keepLines/>{BOX}"), |p| p.with_variant(rule))
}

#[test]
fn leaves_the_top_line_of_a_box_that_keep_lines_moves_whole_at_the_foot_in_the_earlier_layout() {
    let ([first, _], lines) = kept_box(MovedBoxTop::Foot);
    // Keep lines together moves all six lines to the second page, and the top line stays at
    // the foot of the first.
    let pages: Vec<usize> = lines.iter().map(|line| line.0).collect();
    assert_eq!(pages, [1; 6]);
    assert_ne!(first, Vec::<Rect>::new());
}

#[test]
fn takes_the_top_line_of_a_box_that_keep_lines_moves_whole_where_the_target_does() {
    let ([_, foot_second], foot_lines) = kept_box(MovedBoxTop::Foot);
    let ([first, second], lines) = kept_box(MovedBoxTop::WithParagraph);
    // Nothing stays on the first page; the second holds the top line too, above the lines,
    // and each line stands on the second page lower by the top line's room.
    assert_eq!(first, Vec::<Rect>::new());
    assert_eq!(
        second.len(),
        foot_second.len() + 1,
        "{second:?} {foot_second:?}"
    );
    let top = second.iter().map(|r| r.1).min();
    assert!(top.is_some_and(|top| top < lines[0].1), "{second:?}");
    let lower = lines
        .iter()
        .zip(&foot_lines)
        .all(|(rule, foot)| rule.0 == 1 && rule.1 > foot.1);
    assert!(lower, "{lines:?} {foot_lines:?}");
}

#[test]
fn keeps_the_top_line_of_a_box_that_widow_control_splits_under_both_rules() {
    let foot = six_lines(BOX, |p| p.with_variant(MovedBoxTop::Foot));
    // The box splits: some of its lines stay on the first page.
    assert!(foot.1.iter().any(|line| line.0 == 0), "{:?}", foot.1);
    assert_eq!(
        foot,
        six_lines(BOX, |p| p.with_variant(MovedBoxTop::WithParagraph))
    );
}

/// A paragraph that holds a page break alone, with the properties `props`, in a run whose
/// properties are `run`.
fn lone_break(props: &str, run: &str) -> String {
    format!(r#"<w:p><w:pPr>{props}</w:pPr><w:r>{run}<w:br w:type="page"/></w:r></w:p>"#)
}

/// A paragraph of one letter with the properties `props`.
fn letter(props: &str, letter: char) -> String {
    format!("<w:p><w:pPr>{props}</w:pPr><w:r><w:t>{letter}</w:t></w:r></w:p>")
}

/// The rectangles of the first two pages of `body`, each sorted, laid out with page breaks
/// that close their paragraphs on the page of the break and under `rule`.
fn lone_pages(body: &str, rule: LonePageBreakBorders) -> [Vec<Rect>; 2] {
    let target = on_base_with(|p| p.with_variant(PageBreakEnd::BreakPage).with_variant(rule));
    let list = pass_with(body, (NORMAL, None), None, Numbering::default(), target).list;
    [0, 1].map(|page| {
        let mut drawn = rects(&list, page);
        drawn.sort_unstable();
        drawn
    })
}

#[test]
fn draws_no_border_line_of_a_lone_page_break_where_the_target_does() {
    // A box around a paragraph of a page break alone, after a plain paragraph, with the break
    // in a plain run and after a hidden run of text.
    for run in ["", "<w:rPr><w:vanish/></w:rPr><w:t>H</w:t></w:r><w:r>"] {
        let body = letter("", 'A') + &lone_break(BOX, run) + &letter("", 'N');
        let [drawn, _] = lone_pages(&body, LonePageBreakBorders::Drawn);
        assert_eq!(drawn.len(), 4, "{drawn:?}");
        let [first, second] = lone_pages(&body, LonePageBreakBorders::Dropped);
        assert_eq!([first, second], [Vec::<Rect>::new(), Vec::new()]);
    }
}

/// The count of horizontal lines among `drawn`: rectangles wider than high.
fn horizontal(drawn: &[Rect]) -> usize {
    drawn.iter().filter(|r| r.2 > r.3).count()
}

#[test]
fn ends_the_group_before_a_lone_page_break_and_goes_on_with_it_after_where_the_target_does() {
    let body = letter(BOX, 'A') + &lone_break(BOX, "") + &letter(BOX, 'N');
    // The earlier layout joins the lone page break into the box of "A", open at the foot of
    // the first page with its top line alone; "N" goes on with it on the second, with its
    // sides and bottom line.
    let [first, second] = lone_pages(&body, LonePageBreakBorders::Drawn);
    assert_eq!(horizontal(&first), 1, "{first:?}");
    assert_eq!(second.len(), 3, "{second:?}");
    // The target closes the box of "A" on the first page with its bottom line, and "N" goes
    // on with the group on the second as before, without a top line.
    let [closed, after] = lone_pages(&body, LonePageBreakBorders::Dropped);
    assert_eq!([closed.len(), horizontal(&closed)], [4, 2], "{closed:?}");
    assert_eq!(after, second);
}

#[test]
fn fills_a_shaded_lone_page_break_as_without_borders_where_the_target_does() {
    let shading = r#"<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#;
    let body = |props: &str| letter("", 'A') + &lone_break(props, "") + &letter("", 'N');
    let boxed = body(&format!("{BOX}{shading}"));
    let [fill, _] = lone_pages(&body(shading), LonePageBreakBorders::Dropped);
    assert_eq!(fill.len(), 1, "{fill:?}");
    assert_eq!(lone_pages(&boxed, LonePageBreakBorders::Dropped)[0], fill);
    assert_ne!(lone_pages(&boxed, LonePageBreakBorders::Drawn)[0], fill);
}

#[test]
fn keeps_the_borders_of_a_page_break_after_text_under_both_rules() {
    let body = letter("", 'A')
        + &format!(
            r#"<w:p><w:pPr>{BOX}</w:pPr><w:r><w:t>B</w:t><w:br w:type="page"/></w:r></w:p>"#
        )
        + &letter("", 'N');
    let drawn = lone_pages(&body, LonePageBreakBorders::Drawn);
    assert_eq!(drawn[0].len(), 4, "{drawn:?}");
    assert_eq!(drawn, lone_pages(&body, LonePageBreakBorders::Dropped));
}

/// A paragraph with the properties `props` that starts with a page break and holds `text`
/// after it.
fn lead_break(props: &str, text: &str) -> String {
    format!(r#"<w:p><w:pPr>{props}</w:pPr><w:r><w:br w:type="page"/><w:t>{text}</w:t></w:r></w:p>"#)
}

/// The layout of `body` in the compatibility mode `mode`, with page breaks that close their
/// paragraphs on the page of the break, the first line of a paragraph after the leading page
/// breaks that the mode gives, the side lines and shading of each part of a paragraph, and
/// under `rule`.
fn lead_list(body: &str, mode: u32, rule: LeadingBreakBorders) -> DisplayList {
    let target = on_base_with(|p| {
        p.with_variant(PageBreakEnd::BreakPage)
            .with_variant(LeadingPageBreak::AfterBreak)
            .with_variant(ParagraphPartFrames::EachPart)
            .with_variant(rule)
    });
    pass_with(
        body,
        (NORMAL, Some(mode)),
        None,
        Numbering::default(),
        target,
    )
    .list
}

/// The rectangles of the first two pages of `body`, each sorted, laid out as [`lead_list`]
/// lays it out.
fn lead_pages(body: &str, mode: u32, rule: LeadingBreakBorders) -> [Vec<Rect>; 2] {
    let list = lead_list(body, mode, rule);
    [0, 1].map(|page| {
        let mut drawn = rects(&list, page);
        drawn.sort_unstable();
        drawn
    })
}

#[test]
fn starts_the_box_of_a_leading_page_break_on_the_next_page_where_the_target_does() {
    let body = letter("", 'A') + &lead_break(BOX, "B") + &letter("", 'N');
    for mode in [15, 12] {
        // The earlier layout draws the top line and the side lines around the line of the
        // break, and the box goes on around "B" on the next page without a top line.
        let [first, second] = lead_pages(&body, mode, LeadingBreakBorders::FromBreakLine);
        assert_eq!(
            [horizontal(&first), horizontal(&second)],
            [1, 1],
            "{first:?}"
        );
        // The target draws nothing on the page of the break, and a closed box around "B".
        let [none, closed] = lead_pages(&body, mode, LeadingBreakBorders::AfterBreakLine);
        assert_eq!(none, Vec::<Rect>::new());
        assert_eq!([closed.len(), horizontal(&closed)], [4, 2], "{closed:?}");
        // "B" stands lower there, below the box's top line.
        let [earlier, after] = [
            LeadingBreakBorders::FromBreakLine,
            LeadingBreakBorders::AfterBreakLine,
        ]
        .map(|rule| find(&lead_list(&body, mode, rule), 'B'));
        assert!(after.0 == 1 && after.2 > earlier.2, "{earlier:?} {after:?}");
    }
}

#[test]
fn ends_the_group_before_a_leading_page_break_where_the_target_does() {
    let body = letter(BOX, 'A') + &lead_break(BOX, "B") + &letter(BOX, 'N');
    // The earlier layout joins the line of the break into the box of "A", open at the foot of
    // the first page, and the box goes on around "B" and "N" with their bottom line.
    let [first, second] = lead_pages(&body, 15, LeadingBreakBorders::FromBreakLine);
    assert_eq!(
        [horizontal(&first), horizontal(&second)],
        [1, 1],
        "{first:?}"
    );
    // The target closes the box of "A" on the first page with its bottom line, and starts the
    // box of "B" on the second with its top line; "N" goes on with it.
    let [closed, after] = lead_pages(&body, 15, LeadingBreakBorders::AfterBreakLine);
    assert_eq!([closed.len(), horizontal(&closed)], [4, 2], "{closed:?}");
    assert_eq!(horizontal(&after), 2, "{after:?}");
}

#[test]
fn fills_the_line_of_a_shaded_leading_page_break_as_without_borders_where_the_target_does() {
    let shading = r#"<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#;
    let body = |props: &str| letter("", 'A') + &lead_break(props, "B") + &letter("", 'N');
    let boxed = body(&format!("{BOX}{shading}"));
    let [fill, _] = lead_pages(&body(shading), 15, LeadingBreakBorders::AfterBreakLine);
    assert_eq!(fill.len(), 1, "{fill:?}");
    let after = lead_pages(&boxed, 15, LeadingBreakBorders::AfterBreakLine);
    assert_eq!(after[0], fill);
    let earlier = lead_pages(&boxed, 15, LeadingBreakBorders::FromBreakLine);
    assert_ne!(earlier[0], fill);
}

#[test]
fn draws_the_top_line_of_a_box_of_two_page_breaks_from_mode_15_where_the_target_does() {
    let breaks = r#"<w:r><w:br w:type="page"/><w:br w:type="page"/></w:r>"#;
    let body =
        letter("", 'A') + &format!("<w:p><w:pPr>{BOX}</w:pPr>{breaks}</w:p>") + &letter("", 'N');
    let tops = [15, 12].map(|mode| {
        let [first, second] = lead_pages(&body, mode, LeadingBreakBorders::AfterBreakLine);
        assert_eq!(first, Vec::<Rect>::new());
        horizontal(&second)
    });
    // From mode 15, the second break's line is the paragraph's first line, so its box closes
    // with its top line; before mode 15, the paragraph has no first line after its breaks.
    assert_eq!(tops, [2, 1]);
}

#[test]
fn draws_the_top_line_above_the_text_after_two_page_breaks_where_the_target_does() {
    let breaks = r#"<w:r><w:br w:type="page"/><w:br w:type="page"/><w:t>B</w:t></w:r>"#;
    let body =
        letter("", 'A') + &format!("<w:p><w:pPr>{BOX}</w:pPr>{breaks}</w:p>") + &letter("", 'N');
    let [(late, late_b), (early, early_b)] = [15, 12].map(|mode| {
        let list = lead_list(&body, mode, LeadingBreakBorders::AfterBreakLine);
        let counts = [1, 2].map(|page| {
            let drawn = rects(&list, page);
            [drawn.len(), horizontal(&drawn)]
        });
        (counts, find(&list, 'B'))
    });
    // From mode 15, the second break's line is the paragraph's first line: the box starts
    // there with its top line and closes around "B" on the next page with its bottom line.
    assert_eq!(late, [[3, 1], [3, 1]]);
    // Before mode 15, "B" is the paragraph's first line: the second break's line draws the
    // side lines alone, and the box starts again above "B" with its top line.
    assert_eq!(early, [[2, 0], [4, 2]]);
    // "B" stands lower there, below the top line.
    assert!(
        late_b.0 == 2 && early_b.0 == 2 && early_b.2 > late_b.2,
        "{late_b:?} {early_b:?}"
    );
}
