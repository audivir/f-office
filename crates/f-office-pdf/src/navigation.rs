//! PDF navigation metadata: clickable link annotations (external URIs and internal page
//! destinations) and hierarchical document outlines (bookmarks).

use std::io::Write;

#[cfg(feature = "development")]
use f_office_paint::ContentHasher;
use f_office_units::Length;
use pdf_writer::types::{ActionType, AnnotationType};
use pdf_writer::{Chunk, Finish, Name, Null, Rect, Ref, Str, TextStr};

use crate::stream::StreamPdf;
use crate::{Error, points};

/// A rectangle in page coordinates (from the page's top-left corner), in display-list units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfRect {
    /// Left edge of the rectangle.
    pub x: Length,
    /// Top edge of the rectangle.
    pub y: Length,
    /// Width of the rectangle.
    pub width: Length,
    /// Height of the rectangle.
    pub height: Length,
}

impl PdfRect {
    /// Creates a page rectangle at `(x, y)` with size `(width, height)`.
    #[must_use]
    pub const fn new(x: Length, y: Length, width: Length, height: Length) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// A target location inside the generated PDF document (zero-based page index plus optional
/// top-left coordinates in display-list units).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfDestination {
    /// Zero-based index of the destination page.
    pub page: usize,
    /// Optional horizontal offset from the page's left edge, in display-list units.
    pub left: Option<Length>,
    /// Optional vertical offset from the page's top edge, in display-list units.
    pub top: Option<Length>,
}

impl PdfDestination {
    /// Creates a destination pointing to `page` (counted from 0) at optional top-left
    /// coordinates `left` and `top`.
    #[must_use]
    pub const fn new(page: usize, left: Option<Length>, top: Option<Length>) -> Self {
        Self { page, left, top }
    }
}

/// Where activating a PDF link annotation navigates.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PdfLinkTarget {
    /// An external URI opened by the PDF viewer (`/S /URI`).
    Uri(String),
    /// An internal destination inside the same PDF document (`/S /GoTo`).
    Destination(PdfDestination),
}

/// A clickable link annotation rectangle placed on one PDF page.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfLink {
    /// Zero-based index of the page carrying this clickable region.
    pub page: usize,
    /// Clickable rectangle in page coordinates (from the page's top-left corner).
    pub rect: PdfRect,
    /// Where activating the link navigates.
    pub target: PdfLinkTarget,
}

impl PdfLink {
    /// Creates a clickable link on zero-based `page` covering `rect` and navigating to `target`.
    #[must_use]
    pub const fn new(page: usize, rect: PdfRect, target: PdfLinkTarget) -> Self {
        Self { page, rect, target }
    }
}

/// A heading entry in the PDF document outline (bookmarks panel).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfOutlineItem {
    /// Nesting level from 0 (top level) to 8.
    pub level: u8,
    /// Single-line bookmark title shown in the viewer's outline pane.
    pub title: String,
    /// Destination reached when selecting this outline entry.
    pub destination: PdfDestination,
}

impl PdfOutlineItem {
    /// Creates an outline entry at `level` with `title` jumping to `destination`.
    #[must_use]
    pub const fn new(level: u8, title: String, destination: PdfDestination) -> Self {
        Self {
            level,
            title,
            destination,
        }
    }
}

/// Clickable link annotations and document outline entries written alongside PDF pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfNavigation {
    /// Clickable link annotations, in reading order.
    pub links: Vec<PdfLink>,
    /// Document outline (bookmark tree) entries, in reading order.
    pub outlines: Vec<PdfOutlineItem>,
}

impl PdfNavigation {
    /// Creates a navigation bundle with `links` and `outlines`.
    #[must_use]
    pub const fn new(links: Vec<PdfLink>, outlines: Vec<PdfOutlineItem>) -> Self {
        Self { links, outlines }
    }

    /// Feeds every field of the links and the outline into `hasher` in canonical byte order,
    /// as [`f_office_paint::DisplayList::feed_content`] feeds the pages, so that a digest of
    /// both covers all that the writer takes from a laid-out document besides its fonts.
    #[cfg(feature = "development")]
    pub fn feed_content(&self, hasher: &mut impl ContentHasher) {
        let Self { links, outlines } = self;
        hasher.update_usize(links.len());
        for link in links {
            feed_link(hasher, link);
        }
        hasher.update_usize(outlines.len());
        for item in outlines {
            let PdfOutlineItem {
                level,
                title,
                destination,
            } = item;
            hasher.update(&[*level]);
            hasher.update_str(title);
            feed_destination(hasher, *destination);
        }
    }
}

#[cfg(feature = "development")]
fn feed_link(hasher: &mut impl ContentHasher, link: &PdfLink) {
    let PdfLink { page, rect, target } = link;
    hasher.update_usize(*page);
    let PdfRect {
        x,
        y,
        width,
        height,
    } = *rect;
    for length in [x, y, width, height] {
        hasher.update(&length.units().to_le_bytes());
    }
    match target {
        PdfLinkTarget::Uri(uri) => {
            hasher.update(&[0]);
            hasher.update_str(uri);
        }
        PdfLinkTarget::Destination(destination) => {
            hasher.update(&[1]);
            feed_destination(hasher, *destination);
        }
    }
}

#[cfg(feature = "development")]
fn feed_destination(hasher: &mut impl ContentHasher, destination: PdfDestination) {
    let PdfDestination { page, left, top } = destination;
    hasher.update_usize(page);
    for length in [left, top] {
        match length {
            Some(length) => {
                hasher.update(&[1]);
                hasher.update(&length.units().to_le_bytes());
            }
            None => hasher.update(&[0]),
        }
    }
}

/// Writes an explicit `/XYZ` destination array `[page_ref /XYZ left top null]` into `array`,
/// converting top-left display-list coordinates to PDF bottom-left points while keeping zoom
/// `null` so jumping never overrides the viewer's zoom level.
fn write_xyz_dest(
    mut array: pdf_writer::Array<'_>,
    page_ref: Ref,
    dest: PdfDestination,
    page_height: Length,
) {
    array.item(page_ref);
    array.item(Name(b"XYZ"));
    match dest.left {
        Some(left) => {
            array.item(points(left));
        }
        None => {
            array.item(Null);
        }
    }
    match dest.top {
        Some(top) => {
            array.item(points(page_height - top));
        }
        None => {
            array.item(Null);
        }
    }
    array.item(Null);
    array.finish();
}

/// Converts a top-left display-list rectangle on a page of height `page_height` into a valid
/// PDF bottom-left `Rect`, returning `None` when the rectangle is empty or non-finite.
pub(crate) fn link_pdf_rect(rect: PdfRect, page_height: Length) -> Option<Rect> {
    let x1 = points(rect.x.min(rect.x + rect.width));
    let x2 = points(rect.x.max(rect.x + rect.width));
    let y_top = points(page_height - rect.y.min(rect.y + rect.height));
    let y_bot = points(page_height - rect.y.max(rect.y + rect.height));
    if !(x1.is_finite()
        && x2.is_finite()
        && y_bot.is_finite()
        && y_top.is_finite()
        && x2 > x1
        && y_top > y_bot)
    {
        return None;
    }
    Some(Rect::new(x1, y_bot, x2, y_top))
}

/// The rectangle of the link annotation of `link` on its page, where the pages have the heights
/// `page_heights`, when the link gets one: when its page is one of them, it has an area there,
/// and it goes to a non-empty address or to a page among them.
pub(crate) fn annotation_rect(link: &PdfLink, page_heights: &[Length]) -> Option<Rect> {
    let page_height = *page_heights.get(link.page)?;
    let goes = match &link.target {
        PdfLinkTarget::Uri(uri) => !uri.is_empty(),
        PdfLinkTarget::Destination(dest) => dest.page < page_heights.len(),
    };
    goes.then(|| link_pdf_rect(link.rect, page_height))
        .flatten()
}

/// Streams the link annotation objects of the links `links` of one page, each with its place
/// among the links of the navigation and, when an element of the structure names it, its key
/// in the parent tree (`/StructParent`), and returns the place and the indirect reference of
/// each annotation in order.
pub(crate) fn emit_page_links<W: Write>(
    links: &[(usize, &PdfLink, Option<i32>)],
    page_refs: &[Ref],
    page_heights: &[Length],
    pdf: &mut StreamPdf<'_, W>,
) -> Result<Vec<(usize, Ref)>, Error> {
    let mut annot_refs = Vec::with_capacity(links.len());
    for &(place, link, key) in links {
        let Some(pdf_rect) = annotation_rect(link, page_heights) else {
            continue;
        };
        let mut chunk = Chunk::new();
        let annot_ref;
        match &link.target {
            PdfLinkTarget::Uri(uri) => {
                annot_ref = pdf.alloc();
                let mut annot = chunk.annotation(annot_ref);
                annot
                    .subtype(AnnotationType::Link)
                    .rect(pdf_rect)
                    .border(0.0, 0.0, 0.0, None);
                if let Some(key) = key {
                    annot.struct_parent(key);
                }
                annot
                    .action()
                    .action_type(ActionType::Uri)
                    .uri(Str(uri.as_bytes()));
                annot.finish();
            }
            PdfLinkTarget::Destination(dest) => {
                let (Some(&target_ref), Some(&target_height)) =
                    (page_refs.get(dest.page), page_heights.get(dest.page))
                else {
                    continue;
                };
                annot_ref = pdf.alloc();
                let mut annot = chunk.annotation(annot_ref);
                annot
                    .subtype(AnnotationType::Link)
                    .rect(pdf_rect)
                    .border(0.0, 0.0, 0.0, None);
                if let Some(key) = key {
                    annot.struct_parent(key);
                }
                let mut action = annot.action();
                action.action_type(ActionType::GoTo);
                write_xyz_dest(
                    action.insert(Name(b"D")).array(),
                    target_ref,
                    *dest,
                    target_height,
                );
                action.finish();
                annot.finish();
            }
        }
        pdf.emit(annot_ref, &chunk)?;
        annot_refs.push((place, annot_ref));
    }
    Ok(annot_refs)
}

struct OutlineNode<'a> {
    pdf_ref: Ref,
    title: &'a str,
    target_page_ref: Ref,
    target_page_height: Length,
    destination: PdfDestination,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// Streams a hierarchical PDF `/Outlines` bookmark tree and returns its root `Ref`, or `None`
/// when `items` contains no valid entry.
pub(crate) fn emit_outlines<W: Write>(
    items: &[PdfOutlineItem],
    page_refs: &[Ref],
    page_heights: &[Length],
    pdf: &mut StreamPdf<'_, W>,
) -> Result<Option<Ref>, Error> {
    let valid = valid_outline_items(items, page_refs, page_heights);
    if valid.is_empty() {
        return Ok(None);
    }

    let root_ref = pdf.alloc();
    let (nodes, top_level) = build_outline_tree(&valid, pdf);
    let descendants = count_descendants(&nodes);
    let (prev_of, next_of) = build_sibling_links(&nodes, &top_level);

    emit_outline_root(root_ref, &nodes, &top_level, pdf)?;
    for (idx, node) in nodes.iter().enumerate() {
        emit_outline_item(
            node,
            root_ref,
            &nodes,
            prev_of.get(idx).copied().flatten(),
            next_of.get(idx).copied().flatten(),
            descendants.get(idx).copied().unwrap_or(0),
            pdf,
        )?;
    }

    Ok(Some(root_ref))
}

fn valid_outline_items<'a>(
    items: &'a [PdfOutlineItem],
    page_refs: &[Ref],
    page_heights: &[Length],
) -> Vec<(&'a PdfOutlineItem, Ref, Length)> {
    items
        .iter()
        .filter_map(|item| {
            if item.title.is_empty() {
                return None;
            }
            let &target_ref = page_refs.get(item.destination.page)?;
            let &target_height = page_heights.get(item.destination.page)?;
            Some((item, target_ref, target_height))
        })
        .collect()
}

fn build_outline_tree<'a, W: Write>(
    valid: &[(&'a PdfOutlineItem, Ref, Length)],
    pdf: &mut StreamPdf<'_, W>,
) -> (Vec<OutlineNode<'a>>, Vec<usize>) {
    let mut nodes: Vec<OutlineNode<'a>> = Vec::with_capacity(valid.len());
    let mut top_level: Vec<usize> = Vec::new();
    let mut stack: Vec<(usize, u8)> = Vec::new();

    for &(item, target_page_ref, target_page_height) in valid {
        while stack.last().is_some_and(|&(_, level)| level >= item.level) {
            stack.pop();
        }
        let parent = stack.last().map(|&(idx, _)| idx);
        let idx = nodes.len();
        nodes.push(OutlineNode {
            pdf_ref: pdf.alloc(),
            title: &item.title,
            target_page_ref,
            target_page_height,
            destination: item.destination,
            parent,
            children: Vec::new(),
        });
        if let Some(parent_idx) = parent {
            if let Some(parent_node) = nodes.get_mut(parent_idx) {
                parent_node.children.push(idx);
            }
        } else {
            top_level.push(idx);
        }
        stack.push((idx, item.level));
    }
    (nodes, top_level)
}

fn count_descendants(nodes: &[OutlineNode<'_>]) -> Vec<usize> {
    let mut descendants = vec![0_usize; nodes.len()];
    for idx in (0..nodes.len()).rev() {
        let count: usize = nodes.get(idx).map_or(0, |node| {
            node.children
                .iter()
                .map(|&child| 1 + descendants.get(child).copied().unwrap_or(0))
                .sum()
        });
        if let Some(slot) = descendants.get_mut(idx) {
            *slot = count;
        }
    }
    descendants
}

fn build_sibling_links(
    nodes: &[OutlineNode<'_>],
    top_level: &[usize],
) -> (Vec<Option<Ref>>, Vec<Option<Ref>>) {
    let mut prev_of: Vec<Option<Ref>> = vec![None; nodes.len()];
    let mut next_of: Vec<Option<Ref>> = vec![None; nodes.len()];
    link_siblings(top_level, nodes, &mut prev_of, &mut next_of);
    for node in nodes {
        link_siblings(&node.children, nodes, &mut prev_of, &mut next_of);
    }
    (prev_of, next_of)
}

fn emit_outline_root<W: Write>(
    root_ref: Ref,
    nodes: &[OutlineNode<'_>],
    top_level: &[usize],
    pdf: &mut StreamPdf<'_, W>,
) -> Result<(), Error> {
    let total_count =
        i32::try_from(nodes.len()).map_err(|_| Error::Write("too many outline entries".into()))?;
    if let (Some(&first_idx), Some(&last_idx)) = (top_level.first(), top_level.last())
        && let (Some(first_node), Some(last_node)) = (nodes.get(first_idx), nodes.get(last_idx))
    {
        let mut root_chunk = Chunk::new();
        root_chunk
            .outline(root_ref)
            .first(first_node.pdf_ref)
            .last(last_node.pdf_ref)
            .count(total_count);
        pdf.emit(root_ref, &root_chunk)?;
    }
    Ok(())
}

fn emit_outline_item<W: Write>(
    node: &OutlineNode<'_>,
    root_ref: Ref,
    nodes: &[OutlineNode<'_>],
    prev: Option<Ref>,
    next: Option<Ref>,
    descendant_count: usize,
    pdf: &mut StreamPdf<'_, W>,
) -> Result<(), Error> {
    let parent_ref = node
        .parent
        .and_then(|parent_idx| nodes.get(parent_idx))
        .map_or(root_ref, |parent_node| parent_node.pdf_ref);
    let mut chunk = Chunk::new();
    let mut item = chunk.outline_item(node.pdf_ref);
    item.title(TextStr(node.title)).parent(parent_ref);
    if let Some(prev_ref) = prev {
        item.prev(prev_ref);
    }
    if let Some(next_ref) = next {
        item.next(next_ref);
    }
    if let (Some(&first_child), Some(&last_child)) = (node.children.first(), node.children.last())
        && let (Some(first_node), Some(last_node)) = (nodes.get(first_child), nodes.get(last_child))
    {
        let child_count = i32::try_from(descendant_count)
            .map_err(|_| Error::Write("too many outline entries".into()))?;
        item.first(first_node.pdf_ref)
            .last(last_node.pdf_ref)
            .count(child_count);
    }
    write_xyz_dest(
        item.insert(Name(b"Dest")).array(),
        node.target_page_ref,
        node.destination,
        node.target_page_height,
    );
    item.finish();
    pdf.emit(node.pdf_ref, &chunk)
}

fn link_siblings(
    siblings: &[usize],
    nodes: &[OutlineNode<'_>],
    prev_of: &mut [Option<Ref>],
    next_of: &mut [Option<Ref>],
) {
    for pair in siblings.windows(2) {
        if let [left_idx, right_idx] = *pair
            && let (Some(left), Some(right)) = (nodes.get(left_idx), nodes.get(right_idx))
        {
            if let Some(slot) = next_of.get_mut(left_idx) {
                *slot = Some(right.pdf_ref);
            }
            if let Some(slot) = prev_of.get_mut(right_idx) {
                *slot = Some(left.pdf_ref);
            }
        }
    }
}
