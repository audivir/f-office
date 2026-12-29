use super::{OpenLink, RunMarks, first_character_end};
use crate::body::links::{Hyperlink, LinkMark, LinkTarget};
use crate::body::{Content, Paragraph, Run};
use crate::item_sources::RunRange;
use crate::layout::RunSpan;
use crate::text_map::{LinkPlaces, StoryBookmark, StoryLink};

/// A run of the text `text`.
fn text(text: &str) -> Run {
    Run {
        content: vec![Content::Text(text.to_owned())],
        ..Run::default()
    }
}

/// A run without content that starts the text of a link to the bookmark `bookmark`.
fn start(bookmark: &str) -> Run {
    let link = Hyperlink {
        anchor: Some(bookmark.to_owned()),
        ..Hyperlink::default()
    };
    Run {
        links: vec![LinkMark::Start(Box::new(link))],
        ..Run::default()
    }
}

/// A run without content that ends the text of the innermost open link.
fn end() -> Run {
    Run {
        links: vec![LinkMark::End],
        ..Run::default()
    }
}

/// A paragraph of `runs`.
fn paragraph(runs: Vec<Run>) -> Paragraph {
    Paragraph {
        runs,
        ..Paragraph::empty()
    }
}

/// The spans of `(start, end, run)`.
fn spans(spans: &[(u32, u32, Option<u32>)]) -> Vec<RunSpan> {
    (spans.iter())
        .map(|&(start, end, run)| RunSpan { start, end, run })
        .collect()
}

/// The link to `bookmark` over the bytes `bytes` of a paragraph's text that spans the runs
/// `runs`.
fn link(bytes: (u32, u32), (first, last): (u32, u32), bookmark: &str) -> StoryLink {
    let runs = RunRange::new(first, last);
    StoryLink::new(bytes, runs, LinkTarget::Bookmark(bookmark.to_owned()), None)
}

#[test]
fn places_a_link_over_the_glyphs_of_its_runs_and_a_bookmark_at_the_next_glyph() {
    let bookmark = Run {
        content: vec![Content::Bookmark("after".to_owned())],
        ..Run::default()
    };
    let runs = vec![
        text("See "),
        start("there"),
        text("here"),
        end(),
        bookmark,
        text(" now"),
    ];
    let marks = RunMarks::of(&paragraph(runs), &mut Vec::new());
    let placed = marks.placed(
        &spans(&[(0, 4, Some(0)), (4, 8, Some(2)), (8, 12, Some(5))]),
        ("See here now", LinkPlaces::LineStarts),
    );
    assert_eq!(placed.0, [link((4, 8), (1, 3), "there")]);
    assert_eq!(placed.1, [StoryBookmark::new("after".to_owned(), 8)]);
}

#[test]
fn gives_nested_links_outer_first_and_leaves_out_a_link_without_glyphs() {
    let runs = vec![
        start("entry"),
        text("Entry\t"),
        start("page"),
        text("7"),
        end(),
        end(),
        start("empty"),
        end(),
    ];
    let marks = RunMarks::of(&paragraph(runs), &mut Vec::new());
    let placed = marks.placed(
        &spans(&[(0, 5, Some(1)), (6, 7, Some(3))]),
        ("Entry\t7", LinkPlaces::LineStarts),
    );
    assert_eq!(
        placed.0,
        [link((0, 7), (0, 5), "entry"), link((6, 7), (2, 4), "page")]
    );
}

#[test]
fn runs_a_link_on_into_the_next_paragraph_to_its_end() {
    let mut open: Vec<OpenLink> = Vec::new();
    let first = RunMarks::of(
        &paragraph(vec![text("ab"), start("on"), text("cd")]),
        &mut open,
    );
    assert_eq!(open.len(), 1);
    let second = RunMarks::of(&paragraph(vec![text("ef"), end(), text("gh")]), &mut open);
    assert_eq!(open, Vec::<OpenLink>::new());
    let line = spans(&[(0, 2, Some(0)), (2, 4, Some(2))]);
    assert_eq!(
        first.placed(&line, ("abcd", LinkPlaces::LineStarts)).0,
        [link((2, 4), (1, u32::MAX), "on")]
    );
    assert_eq!(
        second.placed(&line, ("efgh", LinkPlaces::LineStarts)).0,
        [link((0, 2), (0, 1), "on")]
    );
}

#[test]
fn places_a_bookmark_of_the_first_run_after_the_list_label_and_one_at_the_end_after_the_text() {
    let bookmark = |name: &str| Run {
        content: vec![Content::Bookmark(name.to_owned())],
        ..Run::default()
    };
    let runs = vec![bookmark("top"), text("abc"), bookmark("end")];
    let marks = RunMarks::of(&paragraph(runs), &mut Vec::new());
    let placed = marks.placed(
        &spans(&[(0, 2, None), (2, 5, Some(1))]),
        ("1.abc", LinkPlaces::LineStarts),
    );
    assert_eq!(
        placed.1,
        [
            StoryBookmark::new("top".to_owned(), 2),
            StoryBookmark::new("end".to_owned(), 5)
        ]
    );
    assert_eq!(placed.0, Vec::<StoryLink>::new());
}

#[test]
fn ends_a_custom_mark_after_its_first_character_and_within_its_bytes() {
    // The dagger takes 3 bytes, so the first character of the mark from byte 1 ends at 4.
    assert_eq!(first_character_end("a\u{2020}\u{2021}", 1, 7), 4);
    assert_eq!(first_character_end("abcd", 0, 4), 1);
    assert_eq!(first_character_end("abcd", 2, 2), 2);
    assert_eq!(first_character_end("ab", 5, 5), 5);
}
