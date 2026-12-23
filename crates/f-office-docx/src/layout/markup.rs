//! Word's print with markup: when the body has comments, Word prints every page smaller, with a
//! markup area at its right side that holds the comments in balloons, and on a target that shows
//! them, the tracked changes of formatting too.

use std::collections::HashMap;
use std::rc::Rc;

use f_office_paint::{Item, Point, Rect, Rgb};
use f_office_units::scale::{LINE, TENTHS};
use f_office_units::{Length, div_round, div_round_i128};

use super::Layout;

mod fills;
mod formats;
mod round;
mod stack;
mod words;
use super::decisions::{BracketBar, MarkupFit, WordsSteps};
use crate::body::{Block, Content, ParagraphId, Run, RunRecord};
use crate::comments::Comments;
use crate::grid::{DOT, Device, Rounding};
use crate::lines::CommentIndex;
use crate::props::{FontRef, LineSpacing, RunProps};
use crate::styles::Styles;
use f_office_fonts::FontId;

use crate::params::{
    BALLOON_BOTTOM, BALLOON_PADDING, BALLOON_SIZE, BALLOON_START, BALLOON_TOP, BALLOON_WIDTH,
    MARKUP_FORM_SCALE_STEPS as FORM_STEPS, MARKUP_GRAY_START as GRAY_START,
    MARKUP_PAPER_MARGIN as PAPER_MARGIN, MARKUP_REACH, MARKUP_SCALE_STEPS as STEPS,
    MARKUP_TOP_OFFSET as TOP_OFFSET_TENTHS, MARKUP_X_PIVOT as X_PIVOT, MORE_BUTTON_WIDTH,
};

/// The style whose size balloon text has.
const BALLOON_STYLE: &str = "BalloonText";
/// The color of the markup area.
const GRAY: Rgb = rgb(crate::params::MARKUP_GRAY);

/// A color of red, green and blue.
const fn rgb([r, g, b]: [u8; 3]) -> Rgb {
    Rgb { r, g, b }
}

/// A distance of the markup, which the parameters give in dots of the base device.
const fn dots(dots: i64) -> Length {
    Length::from_units(dots * DOT)
}

/// The comments of a document, and the places of their anchors in the body.
#[derive(Clone, Debug)]
pub(super) struct CommentMarkup<'a> {
    comments: &'a Comments,
    /// Comment IDs in the order of their references.
    numbers: Vec<String>,
    /// The index of each comment ID in `numbers`.
    places: HashMap<String, CommentIndex>,
    /// The lines of the references, the last place that the body gave each one.
    anchors: Vec<Anchor>,
    /// Index of each comment anchor in `anchors`, keyed by `CommentIndex::get()`.
    anchor_slots: HashMap<usize, usize>,
    /// The places of the deleted table cells, the last place that the body gave each one.
    cells: Vec<CellAnchor>,
    /// Index of each deleted-cell anchor in `cells`, keyed by deletion ID.
    cell_slots: HashMap<String, usize>,
    /// The balloons of the changes of formatting of each body paragraph that has some.
    formats: HashMap<ParagraphId, Rc<[formats::FormatBalloon]>>,
    /// The lines of the changes of formatting, the first line of each in the last layout of
    /// its paragraph.
    format_anchors: Vec<formats::FormatAnchor>,
    /// Index of each formatting anchor in `format_anchors`, keyed by `(paragraph, slot)`.
    format_anchor_slots: HashMap<(ParagraphId, usize), usize>,
    /// The runs that comments' ranges hold, of each body paragraph that has some.
    ranges: HashMap<ParagraphId, fills::RangeRuns>,
    /// The fills of the comments' ranges on the body's lines, in the order of the lines, the
    /// last place that the body gave each one.
    fills: Vec<fills::LineFill>,
    /// Index of each fill in `fills`, keyed by `(comment_id, paragraph, line)`.
    fill_slots: HashMap<(String, ParagraphId, usize), usize>,
}

/// What the comments' record holds at a mark ([`super::columns::RowMark`]), which a rewind
/// takes back to: the number of comments numbered, and the anchors and deleted cells, whose
/// places a later line changes in place.
#[derive(Clone, Debug)]
pub(super) struct MarkupMark {
    numbers: usize,
    anchors: Vec<Anchor>,
    cells: Vec<CellAnchor>,
    format_anchors: Vec<formats::FormatAnchor>,
    fills: Vec<fills::LineFill>,
}

/// Owned, lifetime-free comment markup state preserved across incremental layout steps.
#[derive(Clone, Debug, Default)]
pub(super) struct CommentMarkupState {
    numbers: Vec<String>,
    places: HashMap<String, CommentIndex>,
    anchors: Vec<Anchor>,
    anchor_slots: HashMap<usize, usize>,
    cells: Vec<CellAnchor>,
    cell_slots: HashMap<String, usize>,
    formats: HashMap<ParagraphId, Rc<[formats::FormatBalloon]>>,
    format_anchors: Vec<formats::FormatAnchor>,
    format_anchor_slots: HashMap<(ParagraphId, usize), usize>,
    ranges: HashMap<ParagraphId, fills::RangeRuns>,
    fills: Vec<fills::LineFill>,
    fill_slots: HashMap<(String, ParagraphId, usize), usize>,
}

impl<'a> CommentMarkup<'a> {
    /// Detaches owned comment markup tracking from its borrowed [`Comments`] table.
    pub(super) fn into_state(self) -> CommentMarkupState {
        CommentMarkupState {
            numbers: self.numbers,
            places: self.places,
            anchors: self.anchors,
            anchor_slots: self.anchor_slots,
            cells: self.cells,
            cell_slots: self.cell_slots,
            formats: self.formats,
            format_anchors: self.format_anchors,
            format_anchor_slots: self.format_anchor_slots,
            ranges: self.ranges,
            fills: self.fills,
            fill_slots: self.fill_slots,
        }
    }

    /// Rehydrates comment markup tracking from detached state.
    pub(super) fn from_state(comments: &'a Comments, state: CommentMarkupState) -> Self {
        Self {
            comments,
            numbers: state.numbers,
            places: state.places,
            anchors: state.anchors,
            anchor_slots: state.anchor_slots,
            cells: state.cells,
            cell_slots: state.cell_slots,
            formats: state.formats,
            format_anchors: state.format_anchors,
            format_anchor_slots: state.format_anchor_slots,
            ranges: state.ranges,
            fills: state.fills,
            fill_slots: state.fill_slots,
        }
    }
}

impl CommentMarkup<'_> {
    /// Whether the paragraph `paragraph` holds a part of a comment's range.
    pub(super) fn holds_ranges(&self, paragraph: ParagraphId) -> bool {
        self.ranges.contains_key(&paragraph)
    }

    /// Notes what the record holds now.
    pub(super) fn mark(&self) -> MarkupMark {
        MarkupMark {
            numbers: self.numbers.len(),
            anchors: self.anchors.clone(),
            cells: self.cells.clone(),
            format_anchors: self.format_anchors.clone(),
            fills: self.fills.clone(),
        }
    }

    /// Takes back what the layout after `mark` numbered and placed.
    pub(super) fn rewind(&mut self, mark: &MarkupMark) {
        while self.numbers.len() > mark.numbers {
            if let Some(id) = self.numbers.pop() {
                self.places.remove(&id);
            }
        }
        self.anchors.clone_from(&mark.anchors);
        self.cells.clone_from(&mark.cells);
        self.format_anchors.clone_from(&mark.format_anchors);
        self.fills.clone_from(&mark.fills);
        self.rebuild_slots();
    }

    fn rebuild_slots(&mut self) {
        self.anchor_slots = self
            .anchors
            .iter()
            .enumerate()
            .map(|(slot, a)| (a.index.get(), slot))
            .collect();
        self.cell_slots = self
            .cells
            .iter()
            .enumerate()
            .map(|(slot, a)| (a.id.clone(), slot))
            .collect();
        self.format_anchor_slots = self
            .format_anchors
            .iter()
            .enumerate()
            .map(|(slot, a)| ((a.paragraph, a.slot), slot))
            .collect();
        self.fill_slots = self
            .fills
            .iter()
            .enumerate()
            .map(|(slot, f)| (f.key(), slot))
            .collect();
    }
}

/// Where a balloon's connector meets the text: the top and the bottom of the line of its anchor
/// on the page, the level of its connector there, and the place on the line of what the
/// balloon is for, or none for what has no place on the line, such as a change of a paragraph's
/// properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AnchorLine {
    /// The top of the line, from the top of the page.
    pub(super) top: Length,
    /// The bottom of the line's box, from the top of the page.
    pub(super) bottom: Length,
    /// The bottom of the line's fill of a comment's range (**Comment fill**), from the top of
    /// the page, where a connector meets an anchor with a place on the line.
    pub(super) level: Length,
    /// The place of the anchor across the page.
    pub(super) at: Option<Length>,
}

/// The places of a body line that its balloons' anchors and its comments' fills take: its top
/// and its bottom on the page, the top and the bottom of its fills, and the left and right
/// edges of its pieces in visual order, with the piece at each visual place.
pub(super) struct LineEdges<'l> {
    /// The top of the line, from the top of the page.
    pub(super) top: Length,
    /// The bottom of the line's box, from the top of the page.
    pub(super) bottom: Length,
    /// The top and the bottom of the line's fills of comments' ranges, and whether they reach
    /// over the spaces at the line's end.
    pub(super) fill: ((Length, Length), bool),
    /// The bar of the brackets of comments' ranges on the line, where its paragraph holds a
    /// part of a comment's range.
    pub(super) bracket: Option<BracketBar>,
    /// The left and right edges of the pieces, in visual order.
    pub(super) edges: &'l [(Length, Length)],
    /// The piece at each visual place, or empty when the orders are the same.
    pub(super) order: &'l [usize],
}

impl<'l> LineEdges<'l> {
    /// The line from `top` down by `height`, whose comments' fills reach as `fill` says and
    /// whose brackets' bar is `bracket`, of the pieces with the `edges` in visual order and the
    /// `order` of the places.
    pub(super) fn new(
        (top, height): (Length, Length),
        (fill, bracket): (((Length, Length), bool), Option<BracketBar>),
        edges: &'l [(Length, Length)],
        order: &'l [usize],
    ) -> Self {
        Self {
            top,
            bottom: top + height,
            fill,
            bracket,
            edges,
            order,
        }
    }

    /// The line with the anchor at `at`.
    const fn line(&self, at: Option<Length>) -> AnchorLine {
        AnchorLine {
            top: self.top,
            bottom: self.bottom,
            level: self.fill.0.1,
            at,
        }
    }

    /// The left and right edges of the piece `own` of the line, by its place in the line's own
    /// order.
    fn piece(&self, own: usize) -> Option<(Length, Length)> {
        let visual = if self.order.is_empty() {
            own
        } else {
            self.order.iter().position(|&piece| piece == own)?
        };
        self.edges.get(visual).copied()
    }

    /// The left edge of the piece `own` of the line, by its place in the line's own order.
    fn left(&self, own: usize) -> Option<Length> {
        self.piece(own).map(|(left, _)| left)
    }

    /// The right end of the line's pieces.
    fn end(&self) -> Option<Length> {
        self.edges.iter().map(|&(_, right)| right).max()
    }
}

/// The first line of a deleted table cell, which shows a balloon of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CellAnchor {
    /// The ID of the deletion.
    id: String,
    /// The color of the deletion's author.
    color: Rgb,
    /// The page, from 0.
    page: usize,
    /// The cell's first line, with the left edge of its text as the anchor's place.
    line: AnchorLine,
}

/// The line that holds a comment's reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Anchor {
    /// The comment's index in `numbers`.
    index: CommentIndex,
    /// The page, from 0.
    page: usize,
    /// The line, with the reference's place on it.
    line: AnchorLine,
}

impl<'a> CommentMarkup<'a> {
    /// The markup of `comments`, with no reference and no anchor yet.
    pub(super) fn new(comments: &'a Comments) -> Self {
        Self {
            comments,
            numbers: Vec::new(),
            places: HashMap::new(),
            anchors: Vec::new(),
            anchor_slots: HashMap::new(),
            cells: Vec::new(),
            cell_slots: HashMap::new(),
            formats: HashMap::new(),
            format_anchors: Vec::new(),
            format_anchor_slots: HashMap::new(),
            ranges: HashMap::new(),
            fills: Vec::new(),
            fill_slots: HashMap::new(),
        }
    }

    /// The index of a comment by its ID, in the order of references, or none for a comment
    /// that the comments part does not have.
    pub(super) fn index(&mut self, id: &str) -> Option<CommentIndex> {
        if !self.comments.by_id.contains_key(id) {
            return None;
        }
        if let Some(&index) = self.places.get(id) {
            return Some(index);
        }
        let index = CommentIndex::new(self.numbers.len());
        self.numbers.push(id.to_owned());
        self.places.insert(id.to_owned(), index);
        Some(index)
    }

    /// The numbers in the comments' labels, in the order of `numbers`, found in one pass.
    /// Comments that answer no other comment are numbered from 1 in the order of their
    /// references. A reply has the number of the comment that it answers, "R", and its place
    /// in that thread, where the first comment is 1: "4R2" is the first reply to comment 4. A
    /// reply to a reply has 0 for the number of the comment that it answers.
    fn labels(&self) -> Vec<String> {
        let mut tops: HashMap<&str, usize> = HashMap::new();
        let mut replies: HashMap<&str, usize> = HashMap::new();
        self.numbers
            .iter()
            .map(|id| {
                if let Some(parent) = self.parent_of(id) {
                    let place = replies.entry(parent).or_insert(1);
                    *place += 1;
                    format!("{}R{place}", tops.get(parent).copied().unwrap_or(0))
                } else {
                    let number = tops.len() + 1;
                    tops.insert(id, number);
                    number.to_string()
                }
            })
            .collect()
    }

    /// Whether the pages show a balloon: for a comment with an anchor in the body that shows
    /// one, for a deleted table cell, or for a change of formatting.
    fn shows_a_balloon(&self) -> bool {
        self.comments.deleted_cells
            || !self.format_anchors.is_empty()
            || self.anchors.iter().any(|anchor| {
                self.numbers
                    .get(anchor.index.get())
                    .and_then(|id| self.comments.by_id.get(id))
                    .is_some_and(|comment| !comment.hidden)
            })
    }

    /// The ID of the comment that a comment answers. A comment whose reference comes before
    /// that of the comment that it answers counts as a comment of its own.
    fn parent_of(&self, id: &str) -> Option<&str> {
        let parent = self.comments.by_id.get(id)?.parent.as_deref()?;
        let place = |id: &str| self.places.get(id).copied();
        (place(parent)? < place(id)?).then_some(parent)
    }

    /// Records the line of a comment's anchor. A reference appears once in the body, so a later
    /// record comes from laying the same line out again, as a table does after it measures
    /// its rows, and replaces the earlier one.
    fn anchor(&mut self, anchor: Anchor) {
        if let Some(old) = self
            .anchor_slots
            .get(&anchor.index.get())
            .copied()
            .and_then(|slot| self.anchors.get_mut(slot))
        {
            *old = anchor;
        } else {
            self.anchor_slots
                .insert(anchor.index.get(), self.anchors.len());
            self.anchors.push(anchor);
        }
    }

    /// Records the first line of a deleted cell. A later record of the same deletion replaces
    /// the earlier one, as for a comment's anchor.
    fn cell_anchor(&mut self, anchor: CellAnchor) {
        if let Some(old) = self
            .cell_slots
            .get(&anchor.id)
            .copied()
            .and_then(|slot| self.cells.get_mut(slot))
        {
            *old = anchor;
        } else {
            self.cell_slots.insert(anchor.id.clone(), self.cells.len());
            self.cells.push(anchor);
        }
    }
}

/// The map from a page's own points to the paper: x' = x0 + x * scale, and the same for y from
/// y0, with the scale as a fraction, its numerator and its denominator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Transform {
    scale: (i64, i64),
    x0: Length,
    y0: Length,
}

impl Transform {
    /// The transform of a page of a width and height with a text column that ends at `right`,
    /// fitted on its paper as `fit` says. The page and the markup area reach `MARKUP_REACH`
    /// right of the text column.
    fn of(
        device: &Device,
        fit: MarkupFit,
        (width, height): (Length, Length),
        right: Length,
    ) -> Self {
        let (width, height) = (device.snap(width), device.snap(height));
        let span = (right + dots(MARKUP_REACH)).units().max(1);
        match fit {
            MarkupFit::PageInSteps => Self::in_steps(device, (width, height), span),
            // The span fills the form's width at the nearest whole step of the scale, from the
            // paper's left edge, and the page is centered on the form's height.
            MarkupFit::FormWidth {
                form: (across, down),
            } => {
                let steps = div_round(across.units() * FORM_STEPS, span);
                let page = Length::from_units(div_round(height.units() * steps, FORM_STEPS));
                Self {
                    scale: (steps, FORM_STEPS),
                    x0: Length::ZERO,
                    y0: (down - page).div_round(2),
                }
            }
        }
    }

    /// The transform of a page on itself: Word fits the page and the markup area, `span`
    /// half-EMUs wide, into the paper's width, less a margin, at a scale that is a whole number
    /// of steps below the fit, and centers the page on the paper's height at the fit itself.
    /// The fit and the top count in `i128`.
    fn in_steps(device: &Device, (width, height): (Length, Length), span: i64) -> Self {
        let fit = (
            i128::from((width - dots(PAPER_MARGIN)).units()),
            i128::from(span),
        );
        let steps = i64::try_from(i128::from(STEPS) * fit.0 / fit.1).unwrap_or(STEPS);
        let h = i128::from(height.units());
        let tenths = i128::from(TENTHS);
        let numerator =
            h * (fit.1 - fit.0) * tenths + i128::from(TOP_OFFSET_TENTHS * DOT) * 2 * fit.1;
        let top = i64::try_from(numerator / (2 * tenths * fit.1)).unwrap_or(0);
        Self {
            scale: (steps, STEPS),
            x0: dots(div_round(X_PIVOT * (STEPS - steps), STEPS)),
            y0: device.snap(Length::from_units(top)),
        }
    }

    fn x(self, v: Length) -> Length {
        self.x0 + self.len(v)
    }

    fn y(self, v: Length) -> Length {
        self.y0 + self.len(v)
    }

    /// A length on the paper, to the nearest half-EMU. The product counts in `i128`, and a
    /// length beyond an `i64` stays at its bound.
    fn len(self, v: Length) -> Length {
        let (numerator, denominator) = self.scale;
        bounded(div_round_i128(
            i128::from(v.units()) * i128::from(numerator),
            i128::from(denominator),
        ))
    }

    /// The length on the page of a length `v` on the paper, to the nearest half-EMU, as
    /// [`Self::len`] counts.
    fn page_len(self, v: Length) -> Length {
        let (numerator, denominator) = self.scale;
        bounded(div_round_i128(
            i128::from(v.units()) * i128::from(denominator),
            i128::from(numerator.max(1)),
        ))
    }

    fn point(self, p: Point) -> Point {
        Point {
            x: self.x(p.x),
            y: self.y(p.y),
        }
    }

    /// An item on the paper: each of its places and lengths scaled from the page.
    fn item(self, mut item: Item) -> Item {
        item.map_places(|p| self.point(p), |v| self.len(v));
        item
    }
}

/// A length of `units` half-EMUs, or its bound where it lies beyond an `i64`.
fn bounded(units: i128) -> Length {
    Length::from_units(i64::try_from(units).unwrap_or(if units < 0 { i64::MIN } else { i64::MAX }))
}

/// The items of a page's body with the fills `fills` of the comments' ranges before its first
/// glyphs, so that the text and the drawings after it stand in front of them.
fn with_fills(mut body: Vec<Item>, fills: Vec<Item>) -> Vec<Item> {
    let at = body
        .iter()
        .position(|item| matches!(item, Item::Glyphs(_)))
        .unwrap_or(body.len());
    body.splice(at..at, fills);
    body
}

/// A filled rectangle.
const fn fill((x, y, width, height): (Length, Length, Length, Length), color: Rgb) -> Item {
    Item::Rect(Rect {
        x,
        y,
        width,
        height,
        color,
    })
}

impl Layout<'_> {
    /// Records the comment references, the fills of the comments' ranges and the changes of
    /// formatting of the body line `index`, from 0, of the paragraph `paragraph`, its last line
    /// where `last` says so, whose places on the current page are `edges`.
    pub(super) fn note_comments(
        &mut self,
        line: &crate::lines::Line,
        (paragraph, index, last): (ParagraphId, usize, bool),
        edges: &LineEdges<'_>,
    ) {
        let page = self.output.pages.len();
        for (own, placed) in line.placed.iter().enumerate() {
            if let crate::lines::Piece::Comment(index) = placed.piece {
                let line = edges.line(edges.left(own));
                self.comment_markup.anchor(Anchor { index, page, line });
            }
        }
        self.comment_markup
            .note_fills(line, (paragraph, index), (page, edges));
        self.comment_markup
            .note_format_lines(line, (paragraph, index, last), (page, edges));
    }

    /// Records a deleted table cell on the page `page`, whose first line reaches from the cell's
    /// top `top` to the bottom of the box of the placed line `first`, the first that the cell
    /// placed, with its anchor at the left edge of that line's text; or to `top`, without an
    /// anchor's place, where the cell placed none.
    pub(super) fn note_deleted_cell(
        &mut self,
        deletion: &crate::table::CellDeletion,
        (page, top, first): (usize, Length, usize),
    ) {
        let first = self.output.placed.get(first);
        let bottom = first.map_or(top, |line| line.top + line.height);
        let line = AnchorLine {
            top,
            bottom,
            level: bottom,
            at: first.map(|line| line.text.left),
        };
        let color = rgb(self.context.authors.markup(&deletion.author).text);
        self.comment_markup.cell_anchor(CellAnchor {
            id: deletion.id.clone(),
            color,
            page,
            line,
        });
    }

    /// Prints the pages with markup when the body has comment anchors: each page smaller, with
    /// the markup area and the balloons of the comments whose anchors are on it. The fills of
    /// the comments' ranges stand behind the text of each page, also of a page printed at its
    /// own size where no anchor shows a balloon.
    pub(super) fn print_markup(&mut self) {
        // quirk: CommentMarkup::PrintsMarkupArea (src/quirks.rs). A target that prints without markup
        // reads no comments and no deleted cells, so that no anchor shows a balloon.
        if !self.comment_markup.shows_a_balloon() {
            if self.comment_markup.fills.is_empty() {
                return;
            }
            // Each page is printed at its own size, on the paper as it is.
            let fill_index =
                fills::FillIndex::build(&self.comment_markup.fills, self.output.pages.len());
            let fills: Vec<Vec<Item>> = (0..self.output.pages.len())
                .map(|page| self.fill_items(&fill_index, page, None))
                .collect();
            if fills.iter().any(|items| !items.is_empty()) {
                let pages = std::mem::take(&mut self.output.pages);
                self.output.pages = pages
                    .into_iter()
                    .zip(fills)
                    .map(|(page, fills)| page.map_items(|body| with_fills(body, fills)))
                    .collect();
            }
            return;
        }
        let labels = self.comment_markup.labels();
        let sizes: Vec<(Length, Length)> = self
            .output
            .pages
            .iter()
            .map(|page| (page.width(), page.height()))
            .collect();
        let fill_index = fills::FillIndex::build(&self.comment_markup.fills, sizes.len());
        let balloon_index = PageBalloonsIndex::build(&self.comment_markup, sizes.len());
        let mut fronts = Vec::with_capacity(sizes.len());
        let mut fills = Vec::with_capacity(sizes.len());
        for (index, (width, height)) in sizes.into_iter().enumerate() {
            let section = self.section_of(self.page_info(index).section);
            // The markup scales the page as the layout device has it, on its grid; the page
            // itself keeps its exact size for the target's PDF writer.
            let (width, height) = (self.device.snap(width), self.device.snap(height));
            let right = self.device.snap(width - section.right);
            let fit = super::decisions::markup_fit(
                &self.context.quirks,
                (width, height),
                section.orientation,
                self.device.dot_size().dots_per_inch(),
            );
            let t = Transform::of(&self.device, fit, (width, height), right);
            fills.push(self.fill_items(&fill_index, index, Some(t)));
            let gray = (
                right + dots(GRAY_START),
                Length::ZERO,
                dots(MARKUP_REACH - GRAY_START),
                height,
            );
            let round = super::decisions::round_balloons(&self.context.quirks);
            let gray = match round {
                None => gray,
                Some(round) => (
                    right + round.gray_start,
                    Length::ZERO,
                    dots(MARKUP_REACH) - round.gray_start,
                    height,
                ),
            };
            let mut items = vec![fill(gray, GRAY)];
            let page = (index, right, &section);
            items.extend(match round {
                None => self.balloons(page, &balloon_index, &labels),
                Some(round) => self.round_balloons(page, &balloon_index, &labels, (t, round)),
            });
            fronts.push((items, t));
        }
        // The records of each page's lines go with their glyphs, in one pass over all lines.
        self.scale_placed_lines(&fronts);
        // Each page keeps its exact size, with the markup area and the balloons behind its own
        // items, and all of them on the paper.
        let pages = std::mem::take(&mut self.output.pages);
        self.output.pages = pages
            .into_iter()
            .zip(fronts.into_iter().zip(fills))
            .map(|(page, ((mut items, t), fills))| {
                page.map_items(|body| {
                    items.extend(with_fills(body, fills));
                    items.into_iter().map(|item| t.item(item)).collect()
                })
            })
            .collect();
    }

    fn scale_placed_lines(&mut self, fronts: &[(Vec<Item>, Transform)]) {
        for line in &mut self.output.placed {
            let Some(&(_, t)) = fronts.get(line.page) else {
                continue;
            };
            line.markup_scale = Some(t.scale);
            // A turned line keeps the places of its frame, and the frame lands on the paper.
            if let Some(turn) = &mut line.text.turn {
                turn.to = (t.x(turn.to.0), t.y(turn.to.1));
                continue;
            }
            let top = t.y(line.top);
            let base = t.y(line.top + line.baseline);
            let bottom = t.y(line.top + line.height);
            (line.top, line.baseline, line.height) = (top, base - top, bottom - top);
            line.text.map_across(|x| t.x(x));
        }
    }

    /// The balloons of the comments, the deleted cells and the changes of formatting whose
    /// anchors are on a page, with the line of each anchor, its text, its fill and its line's
    /// color, from the top down.
    fn page_balloons(
        &mut self,
        page: usize,
        by_page: &PageBalloonsIndex,
        labels: &[String],
    ) -> Vec<Balloon> {
        // A deleted table cell's balloon is white with a line in its author's color, and
        // stacks with the comments' balloons.
        let comment_slots = by_page.anchors.get(page).map_or(&[][..], Vec::as_slice);
        let comments = comment_slots.iter().filter_map(|&slot| {
            let a = self.comment_markup.anchors.get(slot)?;
            let id = self.comment_markup.numbers.get(a.index.get())?;
            let colors = self.context.authors.comment_markup(id);
            Some(Balloon {
                anchor: a.line,
                kind: BalloonKind::Comment,
                blocks: self.balloon_text(a.index, labels)?,
                fill: rgb(colors.fill),
                line: rgb(colors.line),
            })
        });
        let cell_slots = by_page.cells.get(page).map_or(&[][..], Vec::as_slice);
        let cells = cell_slots.iter().filter_map(|&slot| {
            let a = self.comment_markup.cells.get(slot)?;
            Some(Balloon {
                anchor: a.line,
                kind: BalloonKind::DeletedCell,
                blocks: self.cell_balloon_text(),
                fill: Rgb::WHITE,
                line: a.color,
            })
        });
        // A change of formatting's balloon is white with a line in its author's color too.
        let format_slots = by_page.formats.get(page).map_or(&[][..], Vec::as_slice);
        let formats = format_slots.iter().filter_map(|&slot| {
            let a = self.comment_markup.format_anchors.get(slot)?;
            let balloon = self.comment_markup.formats.get(&a.paragraph)?.get(a.slot)?;
            Some(Balloon {
                anchor: a.line,
                kind: if balloon.own.is_some() {
                    BalloonKind::Deletion
                } else {
                    BalloonKind::Change
                },
                blocks: self.format_balloon_text(balloon),
                fill: Rgb::WHITE,
                line: balloon.color,
            })
        });
        let mut balloons: Vec<_> = comments.chain(cells).chain(formats).collect();
        balloons.sort_by_key(|b| b.anchor.top);
        balloons
    }

    /// The balloons of a page from the top down, each laid out in `column` at its place in
    /// `room` ([`stack::stack`]). Each balloon is laid out first where it starts without the
    /// page's margins, at the top of its anchor's line or the room's gap below the balloon above
    /// it; a balloon that the margins move or cut is laid out again at its place, with the items
    /// of the lines that it shows.
    fn stacked_balloons(
        &mut self,
        (page, by_page, labels): (usize, &PageBalloonsIndex, &[String]),
        column: &crate::body::Section,
        (room, paper): (stack::Room, Option<Transform>),
    ) -> Vec<Stacked> {
        let balloons = self.page_balloons(page, by_page, labels);
        let mut found = Vec::with_capacity(balloons.len());
        let mut needs = Vec::with_capacity(balloons.len());
        let mut bottom: Option<Length> = None;
        // the letters of a comment and of deleted text step as the body's do.
        let steps = |kind: BalloonKind| paper.filter(|_| kind.holds_words_only());
        for balloon in balloons {
            let anchor = balloon.anchor.top;
            let story = (self.balloon_story(balloon.kind, paper), steps(balloon.kind));
            let top = bottom.map_or(anchor, |bottom| anchor.max(bottom + room.gap));
            let inside = top + room.above;
            let (text, end, bottoms) = self.story_lines_in(column, &balloon.blocks, inside, story);
            bottom = Some(end + room.below);
            needs.push(stack::Need {
                anchor,
                lines: text_lines(&bottoms, inside, end),
            });
            found.push(Stacked {
                balloon,
                top,
                text,
                end,
                cut: false,
            });
        }
        let places = stack::stack(&needs, room);
        for ((stacked, need), place) in found.iter_mut().zip(&needs).zip(places) {
            let cut = place.lines < need.lines.len();
            if place.top == stacked.top && !cut {
                continue;
            }
            let inside = place.top + room.above;
            let kind = stacked.balloon.kind;
            let story = (self.balloon_story(kind, paper), steps(kind));
            let (text, end, bottoms) =
                self.story_lines_again(column, &stacked.balloon.blocks, inside, story);
            let lines = text_lines(&bottoms, inside, end);
            let shown = place
                .lines
                .checked_sub(1)
                .and_then(|last| lines.get(last))
                .map_or(end, |&text| inside + text);
            stacked.top = place.top;
            stacked.text = if cut {
                (text.into_iter())
                    .filter(|item| item.first_place().is_none_or(|p| p.y < shown))
                    .collect()
            } else {
                text
            };
            stacked.end = shown;
            stacked.cut = cut;
        }
        found
    }

    /// The square balloons of a page whose text column ends at `right`, from the top down. A
    /// balloon starts at the top of its anchor's line, or below the balloon above it, and the
    /// page's margins move and cut the stack ([`stack::stack`]).
    fn balloons(
        &mut self,
        (page, right, section): (usize, Length, &crate::body::Section),
        by_page: &PageBalloonsIndex,
        labels: &[String],
    ) -> Vec<Item> {
        let mut items = Vec::new();
        let left = right + dots(BALLOON_START);
        let draw_connectors = self.context.markup_mode == crate::revisions::MarkupMode::AllMarkup;
        let column = balloon_column(section, (left, dots(BALLOON_WIDTH - 2 * BALLOON_PADDING)));
        let room = stack::Room {
            top: section.top,
            bottom: section.height - section.bottom,
            above: dots(BALLOON_TOP),
            below: dots(BALLOON_BOTTOM),
            gap: Length::ZERO,
        };
        for Stacked {
            balloon,
            top,
            text,
            end,
            ..
        } in self.stacked_balloons((page, by_page, labels), &column, (room, None))
        {
            let end = end + room.below;
            let balloon_box = (left, top, dots(BALLOON_WIDTH), end - top);
            if draw_connectors {
                items.extend(connector_line(
                    &self.device,
                    right,
                    left,
                    balloon.anchor.top,
                    top,
                    balloon.line,
                ));
            }
            items.push(fill(balloon_box, balloon.fill));
            items.extend(outline(&self.device, balloon_box, balloon.line));
            items.extend(text);
        }
        items
    }

    /// The round balloons of a page whose text column ends at `right` and that the paper holds
    /// by `t`, from the top down, at the places `round`. A balloon's line starts at the top of
    /// its anchor's line, or the places' gap below the line of the balloon above it, and the
    /// page's margins move and cut the stack ([`stack::stack`]); a balloon that shows only a part
    /// of its text has a button at its bottom right corner ([`round::more_button`]). The anchor
    /// of a change or a deleted cell has a triangle at the end of its connector, and a deleted
    /// cell's balloon, connector and triangle take the color `DELETED_CELL_COLOR`.
    fn round_balloons(
        &mut self,
        (page, right, section): (usize, Length, &crate::body::Section),
        by_page: &PageBalloonsIndex,
        labels: &[String],
        (t, round): (Transform, super::decisions::RoundPlaces),
    ) -> Vec<Item> {
        let sizes = round::RoundSizes::of(t, round.strokes);
        let mut items = Vec::new();
        let left = right + round.left;
        let draw_connectors = self.context.markup_mode == crate::revisions::MarkupMode::AllMarkup;
        let column = balloon_column(section, (left, round.text_width));
        let room = stack::Room {
            top: section.top,
            bottom: section.height - section.bottom,
            above: dots(BALLOON_TOP),
            below: round.bottom,
            gap: round.gap,
        };
        for Stacked {
            balloon,
            top,
            text,
            end,
            cut,
        } in self.stacked_balloons((page, by_page, labels), &column, (room, Some(t)))
        {
            let Balloon {
                anchor,
                kind,
                fill: color,
                line,
                ..
            } = balloon;
            let line = match kind {
                BalloonKind::DeletedCell => rgb(crate::params::DELETED_CELL_COLOR),
                BalloonKind::Comment | BalloonKind::Change | BalloonKind::Deletion => line,
            };
            let marked = kind != BalloonKind::Comment;
            if draw_connectors {
                let corner = Point { x: left, y: top };
                items.extend(round::connector(
                    right,
                    corner,
                    anchor,
                    sizes,
                    (line, marked),
                ));
            }
            let edges = (left, top, left + round.width, end + room.below);
            items.extend(round::balloon(edges, (round.radius, sizes), (color, line)));
            items.extend(text);
            if cut {
                let button = round::button_edges((edges.2, edges.3));
                items.extend(round::more_button(button, sizes));
                let start = round::button_text((button.0, button.3), sizes);
                items.extend(self.button_text(section, round.button_face, start));
            }
        }
        items
    }

    /// The items `text` of a balloon that holds only Word's own words and that this layout laid
    /// out, written for the paper that holds the page by `t` as the target says
    /// ([`BalloonSteps`](crate::quirks::BalloonSteps)): each line keeps its start, and each
    /// glyph follows the one before it by that one's width.
    pub(super) fn on_paper(&mut self, mut text: Vec<Item>, t: Transform) -> Vec<Item> {
        let steps = super::decisions::words_steps(&self.context.quirks);
        let Some(size) = self.balloon_size() else {
            return text;
        };
        // the baseline, the end and the glyph of the glyph before.
        let mut before: Option<(Length, Length, (FontId, u32))> = None;
        for item in &mut text {
            let Item::Glyphs(run) = item else { continue };
            if steps == WordsSteps::FineDots {
                run.size = FINE_DOT * fine_dots(size);
            }
            for glyph in &mut run.glyphs {
                let this = (run.font, glyph.id);
                if let Some((baseline, end, last)) = before
                    && baseline == glyph.y
                {
                    glyph.x = end + self.kerning_on_paper(steps, (last, this), size);
                }
                before = (self.width_on_paper(steps, this, size, t))
                    .map(|width| (glyph.y, glyph.x + width, this));
            }
        }
        text
    }

    /// The size of the text of a balloon that holds only Word's own words.
    fn balloon_size(&self) -> Option<Length> {
        Length::from_half_points(label_props(self.styles, "").size.unwrap_or(BALLOON_SIZE))
    }

    /// The dots per em of the paper that holds the page by `t` for text of the size `size` on the
    /// page: the size on the paper counts in whole twips.
    fn paper_dots(&self, size: Length, t: Transform) -> i64 {
        let twips = div_round(t.len(size).units(), Length::UNITS_PER_TWIP);
        let size = Length::from_units(twips * Length::UNITS_PER_TWIP);
        self.device.count(size, Rounding::HalfUp)
    }

    /// The width on the page of the glyph `glyph` of the font `font` at the size `size` as the
    /// target steps Word's own words on the paper that holds the page by `t`.
    fn width_on_paper(
        &self,
        steps: WordsSteps,
        (font, glyph): (FontId, u32),
        size: Length,
        t: Transform,
    ) -> Option<Length> {
        match steps {
            WordsSteps::Page => None,
            WordsSteps::PaperDots => {
                let per_em = self.paper_dots(size, t);
                let dots = self.shaper.width_in_dots(font, glyph, per_em)?;
                Some(t.page_len(self.device.dots(dots)))
            }
            WordsSteps::FineDots => (self.shaper)
                .listed_width(font, glyph, fine_dots(size))
                .map(|dots| FINE_DOT * dots),
        }
    }

    /// The kerning on the page between two glyphs of one font at the size `size`, where the
    /// target kerns Word's own words.
    fn kerning_on_paper(
        &self,
        steps: WordsSteps,
        ((font, left), (other, right)): ((FontId, u32), (FontId, u32)),
        size: Length,
    ) -> Length {
        if steps != WordsSteps::FineDots || font != other {
            return Length::ZERO;
        }
        let per_em = fine_dots(size);
        FINE_DOT * self.shaper.kerning_in_dots(font, (left, right), per_em)
    }

    /// The story of the balloon of the kind `kind`, with the steps of Word's own words on `paper`.
    fn balloon_story(&self, kind: BalloonKind, paper: Option<Transform>) -> super::Story {
        if !kind.holds_words_only() {
            return BALLOON;
        }
        let steps = (paper.zip(self.balloon_size())).map(|(t, size)| {
            let per_em = self.paper_dots(size, t);
            let em = t.page_len(self.device.dots(per_em));
            (per_em, div_round(em.units() * 1_000, size.units().max(1)))
        });
        super::Story {
            kind: super::StoryKind::BalloonWords { steps },
            numbers: super::StoryNumbers::PAGE_ONE,
        }
    }

    /// The text "..." of the button of a round balloon that shows only a part of its text, in
    /// the family `face` at the balloon size, its first character's origin at `left` on the
    /// baseline `baseline`, which lies on the device's dots.
    fn button_text(
        &mut self,
        section: &crate::body::Section,
        face: &str,
        (left, baseline): (Length, Length),
    ) -> Vec<Item> {
        let runs = vec![text_run(button_props(face), "...".to_owned())];
        let blocks = balloon_blocks(&[self.label_paragraph(runs)], BALLOON_SIZE);
        let mut column = balloon_column(
            section,
            (left, MORE_BUTTON_WIDTH - dots(2 * BALLOON_PADDING)),
        );
        column.left = left;
        let (mut items, _) = self.story_in(&column, &blocks, Length::ZERO, BALLOON);
        let origin = items.iter().find_map(|item| match item {
            Item::Glyphs(run) => run.glyphs.first().map(|glyph| (glyph.x, glyph.y)),
            _ => None,
        });
        let (right, down) = origin.map_or((Length::ZERO, Length::ZERO), |(x, y)| {
            (left - x, self.device.snap(baseline) - y)
        });
        for item in &mut items {
            item.map_places(
                |p| Point {
                    x: p.x + right,
                    y: p.y + down,
                },
                |v| v,
            );
        }
        items
    }

    /// The text of a balloon: the comment's paragraphs at the balloon size, the first one
    /// after the label "Commented [initials number]: " in the bold face that the target gives
    /// it, with the number of `labels` ([`CommentMarkup::labels`]). The label is a run of the
    /// first paragraph, or a label of it where the target lays it out as a list label
    /// (`CommentLabel`).
    fn balloon_text(&self, index: CommentIndex, labels: &[String]) -> Option<Vec<Block>> {
        let id = self.comment_markup.numbers.get(index.get())?;
        let comment = self
            .comment_markup
            .comments
            .by_id
            .get(id)
            .filter(|c| !c.hidden)?;
        let form = super::decisions::comment_label(&self.context.quirks);
        let props = self.label_props(form.family);
        let blocks = balloon_blocks(&comment.blocks, props.size.unwrap_or(BALLOON_SIZE));
        let label = format!(
            "Commented [{}{}]: ",
            comment.initials,
            labels.get(index.get()).map_or("", String::as_str)
        );
        let run = Run {
            label: form.label,
            ..text_run(props, label)
        };
        let mut blocks = blocks;
        let first = blocks.iter_mut().find_map(|b| match b {
            Block::Paragraph(p) => Some(p),
            Block::Table(_) => None,
        })?;
        first.runs.insert(0, run);
        Some(blocks)
    }

    /// The properties of a balloon's label ([`label_props`]).
    fn label_props(&self, family: &str) -> RunProps {
        label_props(self.styles, family)
    }

    /// The text of the balloon of a deleted table cell: the label "Deleted Cells".
    fn cell_balloon_text(&self) -> Vec<Block> {
        let props = self.label_props(super::decisions::comment_label(&self.context.quirks).family);
        let size = props.size.unwrap_or(BALLOON_SIZE);
        let runs = vec![text_run(props, "Deleted Cells".to_owned())];
        balloon_blocks(&[self.label_paragraph(runs)], size)
    }

    /// A paragraph of a balloon's own text, of `runs`.
    fn label_paragraph(&self, runs: Vec<Run>) -> Block {
        Block::Paragraph(crate::body::Paragraph {
            id: self.context.balloon_label,
            props: Rc::new(crate::props::ParaProps {
                before: Some(Length::ZERO),
                ..crate::props::ParaProps::default()
            }),
            runs,
            source: crate::source_span::SourceSpan::NONE,
        })
    }
}

/// The properties of a balloon's label in a document with `styles`. Balloon text has the size
/// of the "Balloon Text" style when the document has that style, and else 9 pt. The label has
/// that style's font in bold, and else the family `family` in bold.
fn label_props(styles: &Styles, family: &str) -> RunProps {
    let style = styles
        .has(BALLOON_STYLE)
        .then(|| styles.paragraph(Some(BALLOON_STYLE), None).1);
    let size = style.as_ref().and_then(|s| s.size).unwrap_or(BALLOON_SIZE);
    let fallback = Some(FontRef::Name(family.to_owned()));
    let (font_ascii, font_hansi) = match style {
        Some(s) => (
            s.font_ascii.or_else(|| fallback.clone()),
            s.font_hansi.or(fallback),
        ),
        None => (fallback.clone(), fallback),
    };
    RunProps {
        font_ascii,
        font_hansi,
        bold: Some(true),
        size: Some(size),
        ..RunProps::default()
    }
}

/// The properties of the text "..." of the button of a round balloon that shows only a part of
/// its text: the family `face` at the balloon size.
fn button_props(face: &str) -> RunProps {
    let face = Some(FontRef::Name(face.to_owned()));
    RunProps {
        font_ascii: face.clone(),
        font_hansi: face,
        size: Some(BALLOON_SIZE),
        ..RunProps::default()
    }
}

/// The kinds of balloon that a document holds, whose own text the layout writes with all
/// markup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BalloonKinds {
    /// Comments or deleted table cells, whose balloons have a label.
    pub(crate) labels: bool,
    /// Tracked changes of formatting, whose balloons say the change.
    pub(crate) formats: bool,
    /// Deleted text, which balloons show where the target takes it out of the text.
    pub(crate) deletions: bool,
}

/// The properties of the text that the layout writes itself into the balloons of `kinds` in a
/// document with `styles`, for the target of `quirks`: the label of a comment's or a deleted
/// cell's balloon, the text "..." of the button of a round balloon that shows only a part of its
/// text, and the words of a change of formatting's balloon where the target shows those
/// balloons. Their family is one that the document need not name, such as the one that Word for
/// Windows writes its own text in, so the fonts that a document needs hold it too.
pub(crate) fn balloon_text_props(
    styles: &Styles,
    quirks: &crate::quirks::Quirks,
    kinds: BalloonKinds,
) -> Vec<RunProps> {
    let label = (kinds.labels).then(|| super::decisions::comment_label(quirks).family);
    let format = (kinds.formats)
        .then(|| super::decisions::format_balloon_font(quirks))
        .flatten()
        .or_else(|| {
            (kinds.deletions && quirks.deletion_balloons == crate::quirks::DeletionBalloons::Shown)
                .then(|| super::decisions::comment_label(quirks).family)
        });
    let button = (kinds.labels)
        .then(|| super::decisions::round_balloons(quirks))
        .flatten()
        .map(|round| button_props(round.button_face));
    (label.into_iter().chain(format))
        .map(|family| label_props(styles, family))
        .chain(button)
        .collect()
}

/// A run of a balloon's own text: `text` in the properties `props`.
fn text_run(props: RunProps, text: String) -> Run {
    Run {
        style: None,
        props,
        content: vec![Content::Text(text)],
        revisions: Default::default(),
        starts_buffer: false,
        buffer_only: crate::body::BufferOnly::default(),
        record: RunRecord::default(),
        code_format: None,
        links: Vec::new(),
        bookmarked: Vec::new(),
        display_align: None,
        format_change: None,
        deletion: None,
        comments: Vec::new(),
        label: false,
        nested_paragraph: None,
        source: crate::source_span::SourceSpan::NONE,
    }
}

/// A comment's paragraphs as a balloon shows them: single-spaced, at the balloon size in
/// half-points, and without space after any of them.
fn balloon_blocks(comment: &[Block], size: i64) -> Vec<Block> {
    let mut blocks = comment.to_vec();
    // The reference mark sizes the line of the label only in a comment without text.
    let has_text = blocks.iter().any(|block| match block {
        Block::Paragraph(paragraph) => paragraph
            .runs
            .iter()
            .flat_map(|run| &run.content)
            .any(|content| matches!(content, Content::Text(text) if !text.is_empty())),
        Block::Table(_) => true,
    });
    for block in &mut blocks {
        if let Block::Paragraph(paragraph) = block {
            // Balloon lines are single-spaced, whatever the paragraph's style asks, and no
            // paragraph keeps space after it, so the next one and the end of the balloon
            // follow its last line.
            let props = std::rc::Rc::make_mut(&mut paragraph.props);
            props.line = Some(LineSpacing::Auto(LINE));
            props.after = Some(Length::ZERO);
            props.after_auto = Some(false);
            // The paragraph mark takes the balloon size too, which sizes an empty paragraph.
            props.mark.size = Some(size);
            props.mark.size_cs = Some(size);
            for run in &mut paragraph.runs {
                run.props.size = Some(size);
                run.props.size_cs = Some(size);
                if has_text {
                    run.content
                        .retain(|content| *content != Content::CommentMark);
                }
            }
        }
    }
    blocks
}

/// The text column of a balloon whose left side is at `left`: a section of one column with
/// its margins around the balloon's inside.
/// The text column of a balloon whose left side is at `left`, `width` wide from
/// `BALLOON_PADDING` inside that side.
fn balloon_column(
    section: &crate::body::Section,
    (left, width): (Length, Length),
) -> crate::body::Section {
    let mut column = *section;
    column.left = left + dots(BALLOON_PADDING);
    column.right = Length::ZERO;
    column.width = column.left + width;
    column.columns = crate::body::Columns {
        count: 1,
        space: Length::ZERO,
        widths: None,
        separator: false,
    };
    column
}

/// Balloon anchor indices grouped by page so per-page markup assembly runs in linear time.
struct PageBalloonsIndex {
    anchors: Vec<Vec<usize>>,
    cells: Vec<Vec<usize>>,
    formats: Vec<Vec<usize>>,
}

impl PageBalloonsIndex {
    fn build(markup: &CommentMarkup<'_>, pages: usize) -> Self {
        let mut anchors = vec![Vec::new(); pages];
        for (slot, a) in markup.anchors.iter().enumerate() {
            if let Some(bucket) = anchors.get_mut(a.page) {
                bucket.push(slot);
            }
        }
        let mut cells = vec![Vec::new(); pages];
        for (slot, a) in markup.cells.iter().enumerate() {
            if let Some(bucket) = cells.get_mut(a.page) {
                bucket.push(slot);
            }
        }
        let mut formats = vec![Vec::new(); pages];
        for (slot, a) in markup.format_anchors.iter().enumerate() {
            if let Some(bucket) = formats.get_mut(a.page) {
                bucket.push(slot);
            }
        }
        Self {
            anchors,
            cells,
            formats,
        }
    }
}

/// A balloon of a page.
struct Balloon {
    /// The line of its anchor.
    anchor: AnchorLine,
    /// What it shows.
    kind: BalloonKind,
    /// Its text.
    blocks: Vec<Block>,
    /// Its fill.
    fill: Rgb,
    /// The color of its line and of its connector.
    line: Rgb,
}

/// What a balloon shows, which sets the mark at its anchor and, on a page of round balloons,
/// its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BalloonKind {
    /// A comment, whose anchor has no mark.
    Comment,
    /// A change of formatting of a run, of a paragraph mark or of a paragraph, whose anchor
    /// has a triangle.
    Change,
    /// Deleted text, whose anchor has a triangle.
    Deletion,
    /// A deleted table cell, whose anchor has a triangle, and which takes the color
    /// `DELETED_CELL_COLOR` on a page of round balloons.
    DeletedCell,
}

impl BalloonKind {
    /// Whether the balloon holds only words that Word writes itself, and no text of the
    /// document.
    const fn holds_words_only(self) -> bool {
        matches!(self, Self::Change | Self::DeletedCell)
    }
}

/// The story of a balloon's text, whose fields count no pages.
/// A balloon of a page at its place: its top, the items of the lines of its text that it shows,
/// the bottom of those lines, and whether it shows only a part of its text.
struct Stacked {
    balloon: Balloon,
    top: Length,
    text: Vec<Item>,
    end: Length,
    cut: bool,
}

/// The bottom of each line of a balloon's text below the top of its text `inside`, from the
/// bottoms `bottoms` of its lines on the page, the last one at the end `end` of its text; one
/// line that ends there for text without lines.
fn text_lines(bottoms: &[Length], inside: Length, end: Length) -> Vec<Length> {
    let mut lines: Vec<Length> = bottoms.iter().map(|&bottom| bottom - inside).collect();
    match lines.last_mut() {
        Some(last) => *last = end - inside,
        None => lines.push(end - inside),
    }
    lines
}

const BALLOON: super::Story = super::Story {
    kind: super::StoryKind::Balloon,
    numbers: super::StoryNumbers::PAGE_ONE,
};

/// The dot of [`WordsSteps::FineDots`]: 1/600 inch.
pub(super) const FINE_DOT: Length =
    Length::from_units(Length::UNITS_PER_INCH / crate::params::BALLOON_WORDS_DOTS_PER_INCH);

/// The whole dots of [`FINE_DOT`] nearest to `size`.
fn fine_dots(size: Length) -> i64 {
    div_round(size.units(), FINE_DOT.units())
}

/// Connects a comment anchor at the text column's right edge `right` to the balloon's left edge
/// `left`, stepping vertically at the gray markup area boundary when the balloon sits below or
/// above its anchor line.
fn connector_line(
    device: &Device,
    right: Length,
    left: Length,
    anchor: Length,
    balloon_top: Length,
    color: Rgb,
) -> Vec<Item> {
    let stroke = device.dots(1);
    let y_anchor = anchor + dots(BALLOON_TOP);
    let y_balloon = balloon_top + dots(BALLOON_TOP);
    let width = left - right;
    if width <= Length::ZERO {
        return Vec::new();
    }
    if y_balloon == y_anchor {
        return vec![fill((right, y_anchor, width, stroke), color)];
    }
    let elbow = right + dots(GRAY_START);
    let left_run = (elbow - right).max(Length::ZERO);
    let right_run = (left - elbow).max(Length::ZERO);
    let (high, low) = (y_anchor.min(y_balloon), y_anchor.max(y_balloon));
    vec![
        fill((right, y_anchor, left_run, stroke), color),
        fill((elbow, high, stroke, low - high + stroke), color),
        fill((elbow, y_balloon, right_run, stroke), color),
    ]
}

/// The outline of a balloon: four lines of one device dot.
fn outline(
    device: &Device,
    (x, y, width, height): (Length, Length, Length, Length),
    color: Rgb,
) -> Vec<Item> {
    let line = device.dots(1);
    vec![
        fill((x, y, width, line), color),
        fill((x, y + height - line, width, line), color),
        fill((x, y, line, height), color),
        fill((x + width - line, y, line, height), color),
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        Anchor, AnchorLine, CellAnchor, CommentMarkup, MarkupFit, Transform, balloon_blocks,
    };
    use crate::body::{Block, Content, Paragraph, Run, RunRecord};
    use crate::comments::{Comment, Comments};
    use crate::grid::DOT;
    use crate::lines::CommentIndex;
    use crate::props::{LineSpacing, RunProps};
    use crate::testing::WordParts;
    use f_office_paint::{Item, PathCommand, Rgb};
    use f_office_units::Length;
    use f_office_units::scale::LINE;

    /// Twips in units.
    const TWIP: i64 = 1_270;

    /// An anchor line at the top of the page, without height or place.
    const LINE_AT_TOP: AnchorLine = AnchorLine {
        top: Length::ZERO,
        bottom: Length::ZERO,
        level: Length::ZERO,
        at: None,
    };

    /// The scale steps, x offset and top of a page that prints on itself, in device dots, from
    /// its size and right margin in twips.
    fn transform(width: i64, height: i64, right: i64) -> (i64, i64, i64) {
        let twips = |n: i64| Length::from_units(n * TWIP);
        let t = Transform::of(
            &crate::grid::base_device(),
            MarkupFit::PageInSteps,
            (twips(width), twips(height)),
            twips(width - right),
        );
        assert_eq!(t.scale.1, 300);
        (t.scale.0, t.x0.units() / DOT, t.y0.units() / DOT)
    }

    /// The transform of a page of a size and right margin in twips that fills the width of the
    /// paper form `form`.
    fn on_form(width: i64, height: i64, right: i64, form: (Length, Length)) -> Transform {
        let twips = |n: i64| Length::from_units(n * TWIP);
        Transform::of(
            &crate::grid::base_device(),
            MarkupFit::FormWidth { form },
            (twips(width), twips(height)),
            twips(width - right),
        )
    }

    #[test]
    fn fills_the_width_of_the_paper_form_and_centers_the_page_on_its_height() {
        let points = |n: i64| Length::from_units(n * Length::UNITS_PER_POINT);
        let mm = |n: i64| Length::from_units(n * 72_000);
        let a4 = (mm(210), mm(297));
        // Word's prints on Letter and on A4 with margins of 1 and 0.5 inches: the scale is the
        // nearest whole number of 1/600, below the exact fit of 455.36 and 452.26 and above that
        // of 432.55.
        let letter = on_form(12_240, 15_840, 1_440, (points(612), points(792)));
        assert_eq!(letter.scale, (455, 600));
        assert_eq!(letter.x0, Length::ZERO);
        assert_eq!(letter.y0, points(792 * 145).div_round(1_200));
        assert_eq!(on_form(11_906, 16_838, 1_440, a4).scale, (452, 600));
        assert_eq!(on_form(11_906, 16_838, 720, a4).scale, (433, 600));
        // a page 6 by 11 inches on A4 is centered on A4's height.
        let narrow = on_form(8_640, 15_840, 1_440, a4);
        let (steps, whole) = narrow.scale;
        let drawn = (points(792) * steps).div_round(whole);
        assert_eq!(narrow.y0, (mm(297) - drawn).div_round(2));
    }

    #[test]
    fn fits_the_page_and_the_markup_area_into_the_paper() {
        // US Letter with right margins of 1, 0.75 and 1.25 inches, A4, and A4 landscape, as
        // Word's PDFs draw them.
        assert_eq!(transform(12_240, 15_840, 1_440), (224, 4, 416));
        assert_eq!(transform(12_240, 15_840, 1_080), (219, 4, 443));
        assert_eq!(transform(12_240, 15_840, 1_800), (229, 4, 388));
        assert_eq!(transform(11_906, 16_838, 1_440), (223, 4, 452));
        assert_eq!(transform(16_838, 11_906, 1_440).0, 241);
        assert_eq!(transform(16_838, 11_906, 1_440).1, 3);
    }

    #[test]
    fn takes_back_the_numbers_and_places_that_a_trial_gave() {
        let by_id = ["a", "b"]
            .into_iter()
            .map(|id| (id.to_owned(), Comment::default()))
            .collect();
        let comments = Comments {
            by_id,
            deleted_cells: false,
        };
        let mut markup = CommentMarkup::new(&comments);
        let first = markup.index("a");
        markup.anchor(Anchor {
            index: first.unwrap(),
            page: 0,
            line: LINE_AT_TOP,
        });
        let mark = markup.mark();
        // The trial numbers a second comment and moves the first one's anchor.
        markup.index("b");
        markup.anchor(Anchor {
            index: first.unwrap(),
            page: 1,
            line: LINE_AT_TOP,
        });
        markup.rewind(&mark);
        assert_eq!(markup.labels(), ["1"]);
        assert_eq!(markup.anchors.first().map(|anchor| anchor.page), Some(0));
        // A comment numbered after the rewind takes the second number again.
        assert_eq!(markup.index("b"), Some(CommentIndex::new(1)));
    }

    #[test]
    fn takes_back_at_a_row_mark_the_comments_that_a_row_trial_numbered_and_placed() {
        crate::layout::testing::with_layout(|layout| {
            let mark = layout.row_mark();
            layout.comment_markup.numbers.push("a".to_owned());
            let index = CommentIndex::new(0);
            layout.comment_markup.places.insert("a".to_owned(), index);
            layout.comment_markup.anchor(Anchor {
                index,
                page: 0,
                line: LINE_AT_TOP,
            });
            layout.back_to_row_mark(&mark);
            assert_eq!(layout.comment_markup.numbers, Vec::<String>::new());
            assert!(layout.comment_markup.places.is_empty());
            assert_eq!(layout.comment_markup.anchors, Vec::new());
        });
    }

    #[test]
    fn numbers_replies_after_the_comments_that_they_answer() {
        let comment = |parent: Option<&str>| Comment {
            parent: parent.map(str::to_owned),
            ..Comment::default()
        };
        let by_id = [
            ("a", comment(None)),
            ("b", comment(None)),
            ("c", comment(Some("b"))),
            ("d", comment(Some("b"))),
            ("e", comment(None)),
            // A reply whose reference comes before its comment's counts as a comment.
            ("f", comment(Some("g"))),
            ("g", comment(None)),
        ]
        .into_iter()
        .map(|(id, c)| (id.to_owned(), c))
        .collect();
        let comments = Comments {
            by_id,
            deleted_cells: false,
        };
        let mut markup = CommentMarkup::new(&comments);
        for id in ["a", "b", "c", "d", "e", "f", "g", "missing"] {
            markup.index(id);
        }
        assert_eq!(markup.labels(), ["1", "2", "2R2", "2R3", "3", "4", "5"]);
        assert_eq!(markup.index("missing"), None);
    }

    #[test]
    fn keeps_the_reference_mark_only_in_a_comment_without_text() {
        let paragraph = |content: Vec<Content>| {
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    style: None,
                    props: RunProps::default(),
                    content,
                    revisions: Default::default(),
                    starts_buffer: false,
                    buffer_only: crate::body::BufferOnly::default(),
                    record: RunRecord::default(),
                    code_format: None,
                    links: Vec::new(),
                    bookmarked: Vec::new(),
                    display_align: None,
                    format_change: None,
                    deletion: None,
                    comments: Vec::new(),
                    label: false,
                    nested_paragraph: None,
                    source: crate::source_span::SourceSpan::NONE,
                }],
                ..Paragraph::empty()
            })
        };
        let marks = |blocks: &[Block]| -> usize {
            blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Paragraph(p) => Some(p),
                    Block::Table(_) => None,
                })
                .flat_map(|p| &p.runs)
                .flat_map(|r| &r.content)
                .filter(|c| **c == Content::CommentMark)
                .count()
        };
        let size = crate::params::BALLOON_SIZE;
        let empty = balloon_blocks(&[paragraph(vec![Content::CommentMark])], size);
        assert_eq!(marks(&empty), 1);
        let text = vec![Content::CommentMark, Content::Text("a".to_owned())];
        let with_text = balloon_blocks(&[paragraph(text)], size);
        assert_eq!(marks(&with_text), 0);
        let Some(Block::Paragraph(p)) = with_text.first() else {
            panic!("a paragraph");
        };
        assert_eq!(p.props.line, Some(LineSpacing::Auto(LINE)));
        assert_eq!(p.props.after, Some(Length::ZERO));
        assert_eq!(p.runs.first().and_then(|r| r.props.size), Some(size));
    }

    #[test]
    fn lays_out_every_balloon_paragraph_without_space_after_at_the_balloon_size() {
        // Every paragraph of a comment, not only the last, loses its space after, and an empty
        // paragraph's mark takes the balloon size.
        let paragraph = |content: Vec<Content>| {
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    style: None,
                    props: RunProps::default(),
                    content,
                    revisions: Default::default(),
                    starts_buffer: false,
                    buffer_only: crate::body::BufferOnly::default(),
                    record: RunRecord::default(),
                    code_format: None,
                    links: Vec::new(),
                    bookmarked: Vec::new(),
                    display_align: None,
                    format_change: None,
                    deletion: None,
                    comments: Vec::new(),
                    label: false,
                    nested_paragraph: None,
                    source: crate::source_span::SourceSpan::NONE,
                }],
                ..Paragraph::empty()
            })
        };
        let size = crate::params::BALLOON_SIZE;
        let blocks = balloon_blocks(
            &[
                paragraph(vec![Content::Text("a".to_owned())]),
                paragraph(Vec::new()),
                paragraph(vec![Content::Text("b".to_owned())]),
            ],
            size,
        );
        for block in &blocks {
            let Block::Paragraph(p) = block else {
                panic!("a paragraph");
            };
            assert_eq!(p.props.after, Some(Length::ZERO));
            assert_eq!(p.props.mark.size, Some(size));
        }
    }

    #[test]
    fn prints_markup_only_for_a_comment_that_shows_a_balloon() {
        let comment = |hidden: bool| Comment {
            hidden,
            ..Comment::default()
        };
        let by_id = [("a", comment(true)), ("b", comment(false))]
            .into_iter()
            .map(|(id, c)| (id.to_owned(), c))
            .collect();
        let comments = Comments {
            by_id,
            deleted_cells: false,
        };
        let mut markup = CommentMarkup::new(&comments);
        let anchor = |index: CommentIndex| Anchor {
            index,
            page: 0,
            line: LINE_AT_TOP,
        };
        // No anchor, and an anchor of a hidden comment only, show no balloon.
        assert!(!markup.shows_a_balloon());
        let hidden = markup.index("a").unwrap();
        markup.anchor(anchor(hidden));
        assert!(!markup.shows_a_balloon());
        // An anchor of a comment that shows does.
        let shown = markup.index("b").unwrap();
        markup.anchor(anchor(shown));
        assert!(markup.shows_a_balloon());
        // A deleted table cell shows a balloon of its own, without any comment.
        let deleted_cells = Comments {
            deleted_cells: true,
            ..Comments::default()
        };
        let cells = CommentMarkup::new(&deleted_cells);
        assert!(cells.shows_a_balloon());
    }

    #[test]
    fn keeps_the_last_place_of_each_deleted_cell() {
        let comments = Comments::default();
        let mut markup = CommentMarkup::new(&comments);
        let anchor = |id: &str, top: i64| CellAnchor {
            id: id.to_owned(),
            color: Rgb::BLACK,
            page: 0,
            line: AnchorLine {
                top: Length::from_units(top),
                bottom: Length::from_units(top),
                level: Length::from_units(top),
                at: None,
            },
        };
        markup.cell_anchor(anchor("1", 10));
        markup.cell_anchor(anchor("2", 20));
        // A table lays a row out again after it measures it, and the later place counts.
        markup.cell_anchor(anchor("1", 30));
        let tops: Vec<i64> = markup.cells.iter().map(|a| a.line.top.units()).collect();
        assert_eq!(tops, [30, 20]);
    }

    #[test]
    fn connector_line_draws_straight_and_stepped_elbows() {
        let device = crate::grid::base_device();
        let right = Length::from_points(540).unwrap();
        let left = right + super::dots(super::BALLOON_START);
        let anchor = Length::from_points(100).unwrap();
        let straight = super::connector_line(
            &device,
            right,
            left,
            anchor,
            anchor,
            super::rgb(crate::params::BALLOON_LINE),
        );
        assert_eq!(straight.len(), 1);
        let stepped = super::connector_line(
            &device,
            right,
            left,
            anchor,
            Length::from_points(140).unwrap(),
            super::rgb(crate::params::BALLOON_LINE),
        );
        assert_eq!(stepped.len(), 3);
    }

    /// The items of the first page of a document of one comment, whose text, paragraph mark and
    /// anchor are in Arial, on `target` with all markup and the quirks' variants `overrides`, in
    /// the fonts `fonts`.
    fn comment_page(
        target: crate::Target,
        overrides: crate::profile::Overrides,
        fonts: &dyn crate::Fonts,
    ) -> Vec<Item> {
        comment_page_of(target, overrides, fonts, 1)
    }

    /// The items of the first page of [`comment_page`] with a comment of `paragraphs`
    /// paragraphs.
    fn comment_page_of(
        target: crate::Target,
        overrides: crate::profile::Overrides,
        fonts: &dyn crate::Fonts,
        paragraphs: usize,
    ) -> Vec<Item> {
        let arial = r#"<w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/></w:rPr>"#;
        let section = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#;
        let body = format!(
            r#"<w:p><w:r>{arial}<w:t>x</w:t></w:r><w:r>{arial}<w:commentReference w:id="1"/></w:r></w:p>{section}"#
        );
        let paragraph = format!("<w:p><w:pPr>{arial}</w:pPr><w:r>{arial}<w:t>y</w:t></w:r></w:p>");
        let comments = format!(
            r#"<w:comment w:id="1" w:author="Ann" w:initials="A">{}</w:comment>"#,
            paragraph.repeat(paragraphs)
        );
        let bytes = crate::testing::docx(&body)
            .word_part(
                "rIdComments",
                "comments",
                "comments.xml",
                "comments",
                &comments,
            )
            .zip()
            .unwrap();
        let package =
            f_office_opc::Package::open(&bytes, &f_office_opc::Limits::default()).unwrap();
        let options = crate::Options {
            configuration: crate::Configuration::of(target),
            overrides,
            markup_mode: crate::revisions::MarkupMode::AllMarkup,
            ..crate::Options::default()
        };
        let pages = crate::layout(&package, (fonts, &crate::ArtPictures::new()), &options)
            .unwrap()
            .value;
        pages.pages()[0].items().to_vec()
    }

    /// The points that a path's outlines run through.
    fn path_points(commands: &[PathCommand]) -> impl Iterator<Item = f_office_paint::Point> + '_ {
        commands.iter().filter_map(|command| match command {
            PathCommand::MoveTo(p)
            | PathCommand::LineTo(p)
            | PathCommand::QuadTo(_, p)
            | PathCommand::CubicTo(_, _, p) => Some(*p),
            PathCommand::Close => None,
        })
    }

    /// The heights of the points that a path's outlines run through.
    fn path_heights(commands: &[PathCommand]) -> impl Iterator<Item = Length> + '_ {
        path_points(commands).map(|p| p.y)
    }

    /// The lowest point of the shapes but the markup area on the first page of [`comment_page`]
    /// in the variant `variant` of `CommentLabel`, where the faces of `family` reach `ascent`
    /// and `descent` units of the em's 1000: the bottom of the comment's balloon.
    fn balloon_bottom(
        target: crate::Target,
        variant: &str,
        (family, ascent, descent): (&'static str, u16, u16),
    ) -> Length {
        let overrides = crate::profile::Overrides::default().with_quirk("CommentLabel", variant);
        let fonts = crate::layout::testing::Heights {
            family,
            ascent,
            descent,
        };
        comment_page(target, overrides, &fonts)
            .iter()
            .filter_map(|item| match item {
                Item::Rect(rect) if rect.color != super::GRAY => Some(rect.y + rect.height),
                Item::Path(path) => path_heights(&path.commands).max(),
                _ => None,
            })
            .max()
            .unwrap()
    }

    #[test]
    fn sizes_a_balloons_line_by_its_labels_ascent_and_by_its_descent_only_where_it_is_text() {
        let forms = [
            ("SegoeLabel", "Segoe UI", false),
            ("TimesText", "Times New Roman", true),
        ];
        for target in crate::Target::all() {
            for (variant, family, descent_counts) in forms {
                let plain = balloon_bottom(target, variant, (family, 800, 200));
                let tall = balloon_bottom(target, variant, (family, 1_000, 200));
                let deep = balloon_bottom(target, variant, (family, 800, 400));
                assert!(tall > plain, "{target:?} {variant}: {tall:?} {plain:?}");
                assert_eq!(deep > plain, descent_counts, "{target:?} {variant}");
            }
        }
    }

    /// The lowest baseline of the glyphs of `items`.
    fn lowest_baseline(items: &[Item]) -> Length {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs(run) => run.glyphs.iter().map(|glyph| glyph.y).max(),
                _ => None,
            })
            .max()
            .unwrap()
    }

    /// The number of black paths of `items`, such as the line of the button of a round balloon
    /// that shows only a part of its text, and of the glyphs of runs of dots only, such as the
    /// text "..." in it.
    fn button_parts(items: &[Item]) -> (usize, usize) {
        let lines = (items.iter())
            .filter(|item| matches!(item, Item::Path(path) if path.color == Rgb::BLACK))
            .count();
        let dots = (items.iter())
            .filter_map(|item| match item {
                Item::Glyphs(run) if run.text.chars().all(|c| c == '.') => Some(run.glyphs.len()),
                _ => None,
            })
            .sum();
        (lines, dots)
    }

    #[test]
    fn keeps_the_lines_of_a_balloon_taller_than_the_page_that_fit_above_its_bottom_margin() {
        // The paper is as high as the page, which the markup shrinks on it: a balloon whose
        // text ends at the page's bottom margin ends above the paper's bottom.
        let paper = Length::from_units(11 * Length::UNITS_PER_INCH);
        for target in crate::Target::all() {
            for (shape, button) in [
                ("Round", (1, 3)),
                ("RoundOnDots", (1, 3)),
                ("Square", (0, 0)),
            ] {
                let overrides = crate::profile::Overrides::default()
                    .with_quirk("BalloonShape", shape)
                    .with_quirk("CommentLabel", "SegoeLabel");
                let fonts = &crate::layout::testing::Fake;
                let short = comment_page_of(target, overrides.clone(), fonts, 1);
                let long = comment_page_of(target, overrides, fonts, 200);
                assert!(
                    lowest_baseline(&long) < paper,
                    "{target:?} {shape}: {:?}",
                    lowest_baseline(&long)
                );
                assert!(lowest_baseline(&long) > lowest_baseline(&short));
                assert_eq!(button_parts(&short), (0, 0), "{target:?} {shape}");
                assert_eq!(button_parts(&long), button, "{target:?} {shape}");
            }
        }
    }

    #[test]
    fn leaves_the_room_above_a_round_balloons_first_line_below_its_last_line() {
        for target in crate::Target::all() {
            let overrides = crate::profile::Overrides::default()
                .with_quirk("BalloonShape", "Round")
                .with_quirk("CommentLabel", "SegoeLabel");
            let items = comment_page(target, overrides, &crate::layout::testing::Fake);
            // The balloon's fill is the filled path that starts highest: the connector starts
            // below the balloon's top.
            let fill = items
                .iter()
                .filter_map(|item| match item {
                    Item::Path(path) if path.fill_rule == f_office_paint::FillRule::NonZero => {
                        Some(path)
                    }
                    _ => None,
                })
                .min_by_key(|path| path_heights(&path.commands).min())
                .unwrap();
            let top = path_heights(&fill.commands).min().unwrap();
            let bottom = path_heights(&fill.commands).max().unwrap();
            let left = path_points(&fill.commands).map(|p| p.x).min().unwrap();
            let (baseline, size) = items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs(run) => run.glyphs.first().map(|glyph| (glyph, run.size)),
                    _ => None,
                })
                .filter(|(glyph, _)| glyph.x > left && top < glyph.y && glyph.y < bottom)
                .map(|(glyph, size)| (glyph.y, size))
                .min()
                .unwrap();
            // The fake faces reach 800 of the em's 1000 units above the baseline and 200 below
            // it, at the drawn size of the balloon's text on the paper.
            let (ascent, descent) = ((size * 4).div_round(5), size.div_round(5));
            let above = baseline - ascent - top;
            let below = bottom - baseline - descent;
            // The baseline lies on the device's dots, so the rooms differ by less than one.
            let apart = above.max(below) - above.min(below);
            assert!(
                apart < Length::from_units(DOT),
                "{target:?}: {above:?} {below:?}"
            );
        }
    }
}
