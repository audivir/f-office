//! Builds deterministic PDF link annotations and document outline entries from a laid-out
//! [`Document`]'s text map and heading outline.

use std::collections::HashMap;

use f_office_docx::RunRange;
use f_office_pdf::{
    PdfDestination, PdfLink, PdfLinkTarget, PdfNavigation, PdfOutlineItem, PdfRect,
};
use f_office_units::Length;

use crate::{
    Address, AddressStep, Document, LinkTarget, StoryParagraph, TextCluster, TextLine, TextStory,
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

    let pages = Pages {
        document,
        lines: &page_lines,
    };
    let bookmarks = resolve_bookmarks(&stories, &story_paragraphs, pages);
    let notes = note_destinations(&story_paragraphs, pages);
    let (links, paragraph_links) =
        collect_links(&page_lines, &story_paragraphs, (&bookmarks, &notes));
    let outlines = collect_outlines(document, &story_paragraphs, &page_lines);

    (PdfNavigation::new(links, outlines), paragraph_links)
}

/// The laid-out document and the text map of each of its pages, from which the destinations of
/// links come.
#[derive(Clone, Copy)]
struct Pages<'a> {
    document: &'a Document,
    lines: &'a [Vec<TextLine>],
}

/// The destination of each footnote and endnote that a page shows, by the story of the note:
/// the start of the text of its first paragraph.
fn note_destinations(
    story_paragraphs: &HashMap<TextStory, Vec<StoryParagraph>>,
    pages: Pages<'_>,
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
                && let Some(destination) =
                    find_offset_destination(pages, (story, index, 0), Destined::Note)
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
        end_byte: reference.link_end_byte,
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

/// Maps every bookmark name in the document (folded to Unicode lowercase) to the destination of
/// its start byte.
fn resolve_bookmarks(
    stories: &[TextStory],
    story_paragraphs: &HashMap<TextStory, Vec<StoryParagraph>>,
    pages: Pages<'_>,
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
                let place = (story, para_idx, bookmark.offset_byte);
                if let Some(dest) = find_offset_destination(pages, place, Destined::Bookmark) {
                    out.insert(key, dest);
                }
            }
        }
    }
    out
}

/// What a link goes to, which decides where its destination lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Destined {
    /// A note, by the start of its first paragraph.
    Note,
    /// A bookmark, by the byte where it starts.
    Bookmark,
}

/// Finds the destination `(page, left, top)` of `(story, paragraph, offset_byte)` across pages,
/// for a link to `target` there: the destination of the byte on the line that holds it, else
/// of the paragraph's first byte on its first line.
fn find_offset_destination(
    pages: Pages<'_>,
    (story, paragraph, offset_byte): (TextStory, usize, u32),
    target: Destined,
) -> Option<PdfDestination> {
    let destination = |page: usize, line: &TextLine, byte: u32| {
        let height = (pages.document.page_size(page)).map_or(Length::ZERO, |(_, height)| height);
        let text_map = &pages.document.text_map;
        let (left, top) = match target {
            Destined::Note => text_map.destination(line, byte, height),
            Destined::Bookmark => text_map.bookmark_destination(line, byte, height),
        };
        PdfDestination::new(page, Some(left), Some(top))
    };
    let mut fallback: Option<PdfDestination> = None;
    for (page_idx, lines) in pages.lines.iter().enumerate() {
        let mut matched: Option<&TextLine> = None;
        for line in lines {
            if line.story != story || line.paragraph != paragraph {
                continue;
            }
            if fallback.is_none() {
                fallback = Some(destination(page_idx, line, line.start));
            }
            if line.start <= offset_byte && offset_byte <= line.end {
                matched = Some(line);
            }
        }
        if let Some(line) = matched {
            return Some(destination(page_idx, line, offset_byte));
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
                (left, line.link_top),
                (width, line.top + line.height - line.link_top),
                line,
            ))
        })
        .collect()
}

/// Returns the horizontal `(left, right)` edges of the box of a link over `cluster` when
/// `start_byte..end_byte` covers it.
fn cluster_overlap(
    cluster: &TextCluster,
    start_byte: u32,
    end_byte: u32,
) -> Option<(Length, Length)> {
    if cluster.end <= start_byte || end_byte <= cluster.start {
        return None;
    }
    let left = cluster.link.0.min(cluster.link.1);
    let right = cluster.link.0.max(cluster.link.1);
    if right <= left {
        return None;
    }
    Some((left, right))
}

/// Maps the start of `line` (left, top) into page coordinates, accounting for rotated frames.
fn line_origin_on_page(line: &TextLine) -> (Length, Length) {
    let rect = frame_rect_to_page(
        (line.left, line.top),
        (Length::ZERO, line.height.max(Length::ZERO)),
        line,
    );
    (rect.x, rect.y)
}

/// Converts the rectangle at `(x, y)` of the size `(width, height)` in the frame of `line` into
/// an upright rectangle on the page, the box of its four corners when the frame is turned.
fn frame_rect_to_page(
    (x, y): (Length, Length),
    (width, height): (Length, Length),
    line: &TextLine,
) -> PdfRect {
    let Some(turn) = &line.turn else {
        return PdfRect::new(x, y, width, height);
    };
    let ((left, top), (width, height)) = turn.box_on_page((x, y), (width, height));
    PdfRect::new(left, top, width, height)
}
