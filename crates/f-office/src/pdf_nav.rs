//! Builds deterministic PDF link annotations and document outline entries from a laid-out
//! [`Document`]'s text map and heading outline.

use std::collections::HashMap;

use f_office_docx::RunRange;
use f_office_paint::Turn;
use f_office_pdf::{
    PdfDestination, PdfLink, PdfLinkTarget, PdfNavigation, PdfOutlineItem, PdfRect,
};
use f_office_units::Length;

use crate::{
    Address, AddressStep, Document, LineTurn, LinkTarget, StoryParagraph, TextCluster, TextLine,
    TextStory,
};

/// Adjacent horizontal clusters within 0.05 pt on the same line merge into one link rectangle.
const MERGE_GAP_UNITS: i64 = Length::UNITS_PER_POINT / 20;

/// The hyperlinks and the note references of the paragraphs of the body and of the notes, with
/// the annotations of the PDF that cover their text, by the address of each paragraph: what
/// the structure of a tagged PDF needs to name each annotation by the element of its text.
#[derive(Debug, Default)]
pub(crate) struct ParagraphLinks(HashMap<Address, Vec<ParagraphLink>>);

/// One hyperlink or note reference of a paragraph: the runs of the paragraph that its text
/// spans, each of its annotations as its page and its place among the links of the navigation,
/// and for a note reference the story of its note.
#[derive(Debug)]
pub(crate) struct ParagraphLink {
    pub(crate) runs: RunRange,
    pub(crate) annotations: Vec<(usize, usize)>,
    pub(crate) note: Option<AddressStep>,
}

impl ParagraphLinks {
    /// The hyperlinks and the note references of the paragraph at `address`, in the order of
    /// their starts, a link before what lies inside it; none for a paragraph without one.
    pub(crate) fn of(&self, address: &Address) -> &[ParagraphLink] {
        self.0.get(address).map_or(&[], Vec::as_slice)
    }
}

/// What the link annotations of a paragraph's text cover, a hyperlink or a reference to a note:
/// the bytes of the text that show it, the runs of the paragraph that it spans, where its
/// annotations go, none for a link that goes nowhere that the PDF has, and for a note
/// reference the story of its note.
struct Covered {
    start_byte: u32,
    end_byte: u32,
    runs: RunRange,
    target: Option<PdfLinkTarget>,
    note: Option<AddressStep>,
}

/// Builds [`PdfNavigation`] (external URI links, internal bookmark destinations, the links of
/// note references to their notes, and heading outlines) from `document`'s laid-out text map
/// and outline, with the hyperlinks and the note references of the paragraphs of the body and
/// of the notes that its links cover.
pub(crate) fn build(document: &Document) -> (PdfNavigation, ParagraphLinks) {
    let page_count = document.page_count();
    if page_count == 0 {
        return (PdfNavigation::default(), ParagraphLinks::default());
    }
    let page_indices: Vec<usize> = (0..page_count).collect();
    let page_lines = document.text_maps(&page_indices);

    // Collect every distinct story present on any page in deterministic reading order.
    let mut stories: Vec<TextStory> = Vec::new();
    let mut story_paragraphs: HashMap<TextStory, Vec<StoryParagraph>> = HashMap::new();
    for lines in &page_lines {
        for line in lines {
            story_paragraphs.entry(line.story).or_insert_with(|| {
                stories.push(line.story);
                document.story_text(line.story)
            });
        }
    }

    let bookmarks = resolve_bookmarks(&stories, &story_paragraphs, &page_lines);
    let notes = note_destinations(&story_paragraphs, &page_lines);
    let (links, paragraph_links) =
        collect_links(&page_lines, &story_paragraphs, (&bookmarks, &notes));
    let outlines = collect_outlines(document, &story_paragraphs, &page_lines);

    (PdfNavigation::new(links, outlines), paragraph_links)
}

/// The destination of each footnote and endnote that a page shows, by the story of the note:
/// the start of the first line of its first paragraph.
fn note_destinations(
    story_paragraphs: &HashMap<TextStory, Vec<StoryParagraph>>,
    page_lines: &[Vec<TextLine>],
) -> HashMap<AddressStep, PdfDestination> {
    let mut out = HashMap::new();
    for story in [TextStory::Footnotes, TextStory::Endnotes] {
        let Some(paragraphs) = story_paragraphs.get(&story) else {
            continue;
        };
        for (index, paragraph) in paragraphs.iter().enumerate() {
            let note = (paragraph.head.address.as_ref())
                .and_then(|address| address.steps().first().copied())
                .filter(|step| matches!(step, AddressStep::Footnote(_) | AddressStep::Endnote(_)));
            if let Some(note) = note.filter(|note| !out.contains_key(note))
                && let Some(destination) = find_offset_destination(page_lines, story, index, 0)
            {
                out.insert(note, destination);
            }
        }
    }
    out
}

/// What the link annotations of `paragraph` cover: its hyperlinks, which go to their targets
/// with the destinations of `bookmarks`, and its note references, which go to their notes'
/// destinations `notes`, in the order of their starts, a link before what lies inside it.
fn covered(
    paragraph: &StoryParagraph,
    (bookmarks, notes): (
        &HashMap<String, PdfDestination>,
        &HashMap<AddressStep, PdfDestination>,
    ),
) -> Vec<Covered> {
    let links = paragraph.links.iter().map(|link| Covered {
        start_byte: link.start_byte,
        end_byte: link.end_byte,
        runs: link.runs,
        target: annotation_target(&link.target, bookmarks),
        note: None,
    });
    let references = paragraph.note_references.iter().map(|reference| Covered {
        start_byte: reference.start_byte,
        end_byte: reference.end_byte,
        runs: RunRange::new(reference.run, reference.run),
        target: notes
            .get(&reference.note)
            .copied()
            .map(PdfLinkTarget::Destination),
        note: Some(reference.note),
    });
    let mut out: Vec<Covered> = links.chain(references).collect();
    out.sort_by_key(|covered| (covered.start_byte, std::cmp::Reverse(covered.end_byte)));
    out
}

/// Maps every bookmark name in the document (folded to Unicode lowercase) to the page and
/// top-left offset of the line holding its start byte.
fn resolve_bookmarks(
    stories: &[TextStory],
    story_paragraphs: &HashMap<TextStory, Vec<StoryParagraph>>,
    page_lines: &[Vec<TextLine>],
) -> HashMap<String, PdfDestination> {
    let mut out = HashMap::new();
    for &story in stories {
        let Some(paragraphs) = story_paragraphs.get(&story) else {
            continue;
        };
        for (para_idx, paragraph) in paragraphs.iter().enumerate() {
            for bookmark in &paragraph.bookmarks {
                let key = bookmark.name.to_lowercase();
                if out.contains_key(&key) {
                    continue;
                }
                if let Some(dest) =
                    find_offset_destination(page_lines, story, para_idx, bookmark.offset_byte)
                {
                    out.insert(key, dest);
                }
            }
        }
    }
    out
}

/// Finds the destination `(page, left, top)` of `(story, paragraph, offset_byte)` across pages.
fn find_offset_destination(
    page_lines: &[Vec<TextLine>],
    story: TextStory,
    paragraph: usize,
    offset_byte: u32,
) -> Option<PdfDestination> {
    let mut fallback: Option<PdfDestination> = None;
    for (page_idx, lines) in page_lines.iter().enumerate() {
        let mut matched: Option<&TextLine> = None;
        for line in lines {
            if line.story != story || line.paragraph != paragraph {
                continue;
            }
            if fallback.is_none() {
                let (left, top) = line_origin_on_page(line);
                fallback = Some(PdfDestination::new(page_idx, Some(left), Some(top)));
            }
            if line.start <= offset_byte && offset_byte <= line.end {
                matched = Some(line);
            }
        }
        if let Some(line) = matched {
            let (left, top) = line_origin_on_page(line);
            return Some(PdfDestination::new(page_idx, Some(left), Some(top)));
        }
    }
    fallback
}

/// The target of the link annotations of a hyperlink whose target is `target`: its address, or
/// the destination of its bookmark among `bookmarks`; none for an empty address, a bookmark that
/// `bookmarks` lacks or another kind of target.
fn annotation_target(
    target: &LinkTarget,
    bookmarks: &HashMap<String, PdfDestination>,
) -> Option<PdfLinkTarget> {
    match target {
        LinkTarget::External(uri) if !uri.is_empty() => Some(PdfLinkTarget::Uri(uri.clone())),
        LinkTarget::Bookmark(name) => bookmarks
            .get(&name.to_lowercase())
            .copied()
            .map(PdfLinkTarget::Destination),
        _ => None,
    }
}

/// Collects clickable link annotations on every page in deterministic reading order, of the
/// hyperlinks, which go to their targets with the destinations of `bookmarks`, and of the note
/// references, which go to their notes' destinations `notes`; with the hyperlinks and the note
/// references of the paragraphs of the body and of the notes that they cover.
fn collect_links(
    page_lines: &[Vec<TextLine>],
    story_paragraphs: &HashMap<TextStory, Vec<StoryParagraph>>,
    destinations: (
        &HashMap<String, PdfDestination>,
        &HashMap<AddressStep, PdfDestination>,
    ),
) -> (Vec<PdfLink>, ParagraphLinks) {
    let mut links = Vec::new();
    let mut paragraph_links = ParagraphLinks::default();
    // What the annotations of each paragraph cover, by its story and its place there.
    let mut covers: HashMap<(TextStory, usize), Vec<Covered>> = HashMap::new();
    for (page_idx, lines) in page_lines.iter().enumerate() {
        for line in lines {
            let Some(paragraph) = story_paragraphs
                .get(&line.story)
                .and_then(|paras| paras.get(line.paragraph))
            else {
                continue;
            };
            let paragraph_covers = covers
                .entry((line.story, line.paragraph))
                .or_insert_with(|| covered(paragraph, destinations));
            // The hyperlinks and note references of a paragraph of the body or of a note, whose
            // text the structure tags.
            let tagged = matches!(
                line.story,
                TextStory::Body | TextStory::Footnotes | TextStory::Endnotes
            );
            let mut own = (paragraph.head.address.as_ref())
                .filter(|_| tagged)
                .map(|address| {
                    paragraph_links.0.entry(address.clone()).or_insert_with(|| {
                        (paragraph_covers.iter())
                            .map(|covered| ParagraphLink {
                                runs: covered.runs,
                                annotations: Vec::new(),
                                note: covered.note,
                            })
                            .collect()
                    })
                });
            for (index, link) in paragraph_covers.iter().enumerate() {
                if link.start_byte >= line.end || line.start >= link.end_byte {
                    continue;
                }
                let Some(target) = &link.target else {
                    continue;
                };
                for rect in link_line_rects(line, link.start_byte, link.end_byte) {
                    if let Some(own) = own.as_mut().and_then(|own| own.get_mut(index)) {
                        own.annotations.push((page_idx, links.len()));
                    }
                    links.push(PdfLink::new(page_idx, rect, target.clone()));
                }
            }
        }
    }
    (links, paragraph_links)
}

/// Builds PDF outline entries from [`Document::outline`], attaching the laid-out vertical position
/// of each heading on its start page when present in the body text map.
fn collect_outlines(
    document: &Document,
    story_paragraphs: &HashMap<TextStory, Vec<StoryParagraph>>,
    page_lines: &[Vec<TextLine>],
) -> Vec<PdfOutlineItem> {
    let body_paragraphs = story_paragraphs.get(&TextStory::Body);
    let mut address_to_para: HashMap<&crate::Address, usize> = HashMap::new();
    if let Some(paragraphs) = body_paragraphs {
        for (idx, para) in paragraphs.iter().enumerate() {
            if let Some(ref addr) = para.head.address {
                address_to_para.entry(addr).or_insert(idx);
            }
        }
    }

    document
        .outline()
        .into_iter()
        .map(|entry| {
            let dest = address_to_para
                .get(&entry.address)
                .and_then(|&para_idx| {
                    page_lines.get(entry.page).and_then(|lines| {
                        lines
                            .iter()
                            .find(|line| {
                                line.story == TextStory::Body && line.paragraph == para_idx
                            })
                            .map(|line| {
                                let (left, top) = line_origin_on_page(line);
                                PdfDestination::new(entry.page, Some(left), Some(top))
                            })
                    })
                })
                .unwrap_or_else(|| PdfDestination::new(entry.page, None, None));
            PdfOutlineItem::new(entry.level, entry.text, dest)
        })
        .collect()
}

/// Computes merged clickable rectangles on `line` for the paragraph byte range `start_byte..end_byte`.
fn link_line_rects(line: &TextLine, start_byte: u32, end_byte: u32) -> Vec<PdfRect> {
    if line.height <= Length::ZERO {
        return Vec::new();
    }
    let mut spans: Vec<(Length, Length)> = Vec::new();
    for cluster in &line.clusters {
        if let Some((left, right)) = cluster_overlap(cluster, start_byte, end_byte) {
            spans.push((left, right));
        }
    }
    if spans.is_empty() {
        return Vec::new();
    }
    spans.sort_by_key(|&(left, right)| (left, right));

    let mut merged: Vec<(Length, Length)> = Vec::with_capacity(spans.len());
    for (left, right) in spans {
        if let Some(last) = merged.last_mut()
            && left.units() <= last.1.units().saturating_add(MERGE_GAP_UNITS)
        {
            last.1 = last.1.max(right);
        } else {
            merged.push((left, right));
        }
    }

    merged
        .into_iter()
        .filter_map(|(left, right)| {
            let width = right - left;
            if width <= Length::ZERO {
                return None;
            }
            Some(frame_rect_to_page(
                left,
                line.top,
                width,
                line.height,
                line.turn.as_ref(),
            ))
        })
        .collect()
}

/// Returns the horizontal `(left, right)` slice of `cluster` covered by `start_byte..end_byte`.
fn cluster_overlap(
    cluster: &TextCluster,
    start_byte: u32,
    end_byte: u32,
) -> Option<(Length, Length)> {
    if cluster.end <= start_byte || end_byte <= cluster.start {
        return None;
    }
    let left = cluster.left.min(cluster.right);
    let right = cluster.left.max(cluster.right);
    if right <= left {
        return None;
    }
    Some((left, right))
}

/// Maps the start of `line` (left, top) into page coordinates, accounting for rotated frames.
fn line_origin_on_page(line: &TextLine) -> (Length, Length) {
    let rect = frame_rect_to_page(
        line.left,
        line.top,
        Length::ZERO,
        line.height.max(Length::ZERO),
        line.turn.as_ref(),
    );
    (rect.x, rect.y)
}

/// Converts a rectangle in line-frame coordinates into an axis-aligned bounding rectangle on the
/// page, transforming all four corners when `turn` is present.
fn frame_rect_to_page(
    x: Length,
    y: Length,
    width: Length,
    height: Length,
    turn: Option<&LineTurn>,
) -> PdfRect {
    let Some(turn) = turn else {
        return PdfRect::new(x, y, width, height);
    };
    let [first, c1, c2, c3] = [
        turn_point(turn, x, y),
        turn_point(turn, x + width, y),
        turn_point(turn, x, y + height),
        turn_point(turn, x + width, y + height),
    ];
    let mut min_x = first.0;
    let mut max_x = first.0;
    let mut min_y = first.1;
    let mut max_y = first.1;
    for (cx, cy) in [c1, c2, c3] {
        min_x = min_x.min(cx);
        max_x = max_x.max(cx);
        min_y = min_y.min(cy);
        max_y = max_y.max(cy);
    }
    PdfRect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Applies `turn` to `(x, y)` in frame coordinates, returning page coordinates in `Length`.
fn turn_point(turn: &LineTurn, x: Length, y: Length) -> (Length, Length) {
    let dx = i128::from(x.units() - turn.from.0.units());
    let dy = i128::from(y.units() - turn.from.1.units());
    let scale = i128::from(Turn::SCALE);
    let px = (i128::from(turn.turn.xx) * dx + i128::from(turn.turn.xy) * dy) / scale;
    let py = (i128::from(turn.turn.yx) * dx + i128::from(turn.turn.yy) * dy) / scale;
    let out_x = turn
        .to
        .0
        .units()
        .saturating_add(i64::try_from(px).unwrap_or(0));
    let out_y = turn
        .to
        .1
        .units()
        .saturating_add(i64::try_from(py).unwrap_or(0));
    (Length::from_units(out_x), Length::from_units(out_y))
}
