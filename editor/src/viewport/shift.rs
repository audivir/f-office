//! The redraw plan of a page whose layout changed in more than a band, such as after Enter or a
//! line that wraps: which rows of the page's earlier drawing stay where they are, which rows
//! move up or down by a whole number of rows, and which rows the rasterizer draws again.
//!
//! The plan compares the items of the page that the earlier drawing shows with the items of the
//! page now. A band of rows can be kept from the earlier drawing, as a crop of its strips, when
//! the items that can paint it now are, in painting order, the items that could paint its source
//! rows then, each moved by the same length: the rasterizer then gives the band the same pixels,
//! up to the rounding of its coordinates to 32-bit floats from another top row, one level of a
//! color channel. Each band is checked so before it is planned. A move must be a whole number of
//! rows at the drawing's resolution, since a glyph moved by part of a row covers other parts of
//! its pixels.
//!
//! The rows that an item can paint come from its outline's box: the boxes of its glyphs from
//! their outlines in the fonts, the points of its paths, its rectangle, with a margin of
//! [`ROOM_ROWS`] for the edge pixels that anti-aliasing touches. A gradient or a tiling never
//! moves: their structs can gain fields that place them, which the plan would not move.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use f_office::Page;
use f_office_fonts::{FontDb, FontId, OutlineError, PathCommand as GlyphCommand};
use f_office_paint::{
    Clip, Glyph, GlyphRun, Group, GroupClip, ImageItem, Item, PathCommand, PathItem, Point, Rect,
    Turn,
};
use f_office_units::Length;

/// Rows of margin above and below the box of an item, for the pixels that anti-aliasing touches
/// at its edges.
pub const ROOM_ROWS: i64 = 2;

/// Units of a [`Length`] in one inch.
const UNITS_PER_INCH: i128 = Length::UNITS_PER_INCH as i128;

/// How a miter join can reach past the outline of a glyph, in widths of the line along it: half
/// the miter limit of 10 that the rasterizer strokes with.
const MITER_REACH: i64 = 5;

/// The rows of pixels that an item can paint, from its top row to the row after its bottom row.
type Rows = Range<i64>;

/// What the plan holds of each item of a page: the rows that it can paint, or none for an item
/// that paints nothing, such as a space.
type ItemRows = Vec<Option<Rows>>;

/// The plan of a page's new drawing from its earlier drawing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedrawPlan {
    /// The rows of the earlier drawing that stay where they are.
    pub kept: Vec<Range<u32>>,
    /// The rows of the new drawing that come from rows of the earlier drawing a number of rows
    /// higher, which is negative for rows that come from lower rows.
    pub moved: Option<(Range<u32>, i64)>,
    /// The rows that the rasterizer draws again.
    pub drawn: Vec<Range<u32>>,
}

impl RedrawPlan {
    /// The number of rows that the rasterizer draws.
    #[must_use]
    pub fn drawn_rows(&self) -> u32 {
        self.drawn.iter().map(|rows| rows.end - rows.start).sum()
    }

    /// How many rows the moved rows moved down, 0 when no rows moved.
    #[must_use]
    pub fn shift_rows(&self) -> i64 {
        self.moved.as_ref().map_or(0, |&(_, shift)| shift)
    }
}

/// The boxes of the outlines of the glyphs that the plans met, in font units, so that each
/// outline is read once: left, bottom, right and top, with y growing upwards; none for a glyph
/// without an outline.
#[derive(Default)]
pub struct GlyphBoxes {
    boxes: HashMap<(FontId, u32), Option<[f32; 4]>>,
}

impl GlyphBoxes {
    /// The box of the outline of `glyph` of the font `font` of `fonts`; `Err` when the fonts
    /// have no such font or glyph, which the rasterizer refuses too.
    fn get(&mut self, fonts: &FontDb, font: FontId, glyph: u32) -> Result<Option<[f32; 4]>, ()> {
        if let Some(&known) = self.boxes.get(&(font, glyph)) {
            return Ok(known);
        }
        let found = match fonts.outline(font, glyph) {
            Ok(commands) => outline_box(&commands),
            Err(OutlineError::UnknownFont | OutlineError::UnknownGlyph) => return Err(()),
            // The rasterizer leaves out a glyph whose outline does not read.
            Err(_) => None,
        };
        self.boxes.insert((font, glyph), found);
        Ok(found)
    }
}

/// The box of the points of a glyph's outline, control points too.
fn outline_box(commands: &[GlyphCommand]) -> Option<[f32; 4]> {
    let mut points = commands.iter().flat_map(|command| match *command {
        GlyphCommand::MoveTo(a) | GlyphCommand::LineTo(a) => vec![a],
        GlyphCommand::QuadTo(a, b) => vec![a, b],
        GlyphCommand::CubicTo(a, b, c) => vec![a, b, c],
        GlyphCommand::Close => Vec::new(),
    });
    let first = points.next()?;
    Some(
        points.fold([first.x, first.y, first.x, first.y], |[l, b, r, t], p| {
            [l.min(p.x), b.min(p.y), r.max(p.x), t.max(p.y)]
        }),
    )
}

/// The plan of the drawing at `dpi`, `height` rows tall, of the page `new` from the drawing of
/// the page `old`, with the glyphs of `fonts`; none when no row of the earlier drawing can be
/// used or the rows of an item cannot be found.
pub fn plan(
    (old, new): (&Page, &Page),
    (dpi, height): (u32, u32),
    fonts: &FontDb,
    glyphs: &mut GlyphBoxes,
) -> Option<RedrawPlan> {
    let mut measure = |page: &Page| -> Option<ItemRows> {
        page.items()
            .iter()
            .map(|item| item_rows(item, fonts, glyphs).map(|rows| rows.map(|r| to_rows(&r, dpi))))
            .collect()
    };
    let sides = Sides {
        old: old.items(),
        new: new.items(),
        old_rows: measure(old)?,
        new_rows: measure(new)?,
        dpi,
        height: i64::from(height),
    };
    sides.plan()
}

/// The items of both pages, the rows of each, and the drawing's resolution and height.
struct Sides<'a> {
    old: &'a [Item],
    new: &'a [Item],
    old_rows: ItemRows,
    new_rows: ItemRows,
    dpi: u32,
    height: i64,
}

impl Sides<'_> {
    fn plan(&self) -> Option<RedrawPlan> {
        let same = |(old, new): (&Item, &Item)| old == new;
        let prefix = self
            .old
            .iter()
            .zip(self.new)
            .take_while(|&pair| same(pair))
            .count();
        let room = self.old.len().min(self.new.len()) - prefix;
        let suffix = self
            .old
            .iter()
            .rev()
            .zip(self.new.iter().rev())
            .take(room)
            .take_while(|&pair| same(pair))
            .count();
        let old_changed = prefix..self.old.len() - suffix;
        let new_changed = prefix..self.new.len() - suffix;
        let Some(changed) = self.hull(&old_changed, &new_changed) else {
            let whole = std::iter::once(0..self.height).collect();
            return Some(self.finish(whole, None, Vec::new()));
        };
        let kept: Vec<Rows> = [0..changed.start, changed.end..self.height]
            .into_iter()
            .filter(|rows| !rows.is_empty() && self.copies(rows, 0, Length::ZERO))
            .collect();
        let moved = self.moved_band(&old_changed, &new_changed);
        let drawn = uncovered(0..self.height, &kept, moved.as_ref().map(|(rows, _)| rows));
        let drawn_rows: i64 = drawn.iter().map(|rows| rows.end - rows.start).sum();
        (drawn_rows < self.height).then(|| self.finish(kept, moved, drawn))
    }

    /// The plan of the rows `kept`, `moved` and `drawn`, in the drawing's rows.
    fn finish(&self, kept: Vec<Rows>, moved: Option<(Rows, i64)>, drawn: Vec<Rows>) -> RedrawPlan {
        let rows = |rows: Rows| to_u32(rows.start)..to_u32(rows.end);
        RedrawPlan {
            kept: kept.into_iter().map(rows).collect(),
            moved: moved.map(|(band, shift)| (rows(band), shift)),
            drawn: drawn.into_iter().map(rows).collect(),
        }
    }

    /// The rows, inside the drawing, that the items of `old_items` and `new_items` can paint,
    /// none when they paint nothing.
    fn hull(&self, old_items: &Range<usize>, new_items: &Range<usize>) -> Option<Rows> {
        let old = self.old_rows.get(old_items.clone()).unwrap_or_default();
        let new = self.new_rows.get(new_items.clone()).unwrap_or_default();
        let all = old.iter().chain(new).flatten();
        let top = all.clone().map(|rows| rows.start).min()?;
        let bottom = all.map(|rows| rows.end).max()?;
        Some(top.clamp(0, self.height)..bottom.clamp(0, self.height))
    }

    /// Whether the rows `band` of the new drawing are the rows `shift` higher of the earlier
    /// drawing: the items that can paint them, in painting order, are the items that could paint
    /// those rows, each moved down by `length`.
    fn copies(&self, band: &Rows, shift: i64, length: Length) -> bool {
        let source = band.start - shift..band.end - shift;
        if source.start < 0 || source.end > self.height {
            return false;
        }
        let new: Vec<&Item> = touching(self.new, &self.new_rows, band).collect();
        let old: Vec<&Item> = touching(self.old, &self.old_rows, &source).collect();
        new.len() == old.len()
            && old
                .iter()
                .zip(&new)
                .all(|(old, new)| moved_equals(old, new, length))
    }

    /// The band of rows of the new drawing that the longest run of changed items moved by the
    /// same whole number of rows can be kept from, with that number.
    fn moved_band(&self, old: &Range<usize>, new: &Range<usize>) -> Option<(Rows, i64)> {
        let run = longest_moved_run(self.old, old, self.new, new, self.dpi)?;
        let shift = whole_rows(run.length, self.dpi)?;
        let hull = self.hull(&run.new, &run.new)?;
        let mut taken: Vec<Rows> = Vec::new();
        for (index, rows) in self.new_rows.iter().enumerate() {
            if !run.new.contains(&index) {
                taken.extend(rows.clone());
            }
        }
        for (index, rows) in self.old_rows.iter().enumerate() {
            if !run.old.contains(&index) {
                taken.extend(
                    rows.clone()
                        .map(|rows| rows.start + shift..rows.end + shift),
                );
            }
        }
        let source = shift..self.height + shift;
        let room = hull.start.max(source.start)..hull.end.min(source.end);
        let band = widest_free(room, &taken)?;
        self.copies(&band, shift, run.length)
            .then_some((band, shift))
    }
}

/// The items of `items` whose rows `rows` meet `band`, in painting order.
fn touching<'a>(
    items: &'a [Item],
    rows: &'a [Option<Rows>],
    band: &'a Rows,
) -> impl Iterator<Item = &'a Item> {
    items
        .iter()
        .zip(rows)
        .filter(|(_, rows)| {
            rows.as_ref()
                .is_some_and(|rows| rows.start < band.end && rows.end > band.start)
        })
        .map(|(item, _)| item)
}

/// The widest band of `room` that meets none of `taken`.
fn widest_free(room: Rows, taken: &[Rows]) -> Option<Rows> {
    let mut cuts: Vec<&Rows> = taken
        .iter()
        .filter(|rows| rows.start < room.end && rows.end > room.start)
        .collect();
    cuts.sort_by_key(|rows| rows.start);
    let end = room.end..room.end;
    let mut best: Option<Rows> = None;
    let mut start = room.start;
    for cut in cuts.into_iter().chain(std::iter::once(&end)) {
        let free = start..cut.start.min(room.end);
        if free.end > free.start
            && best
                .as_ref()
                .is_none_or(|best| free.end - free.start > best.end - best.start)
        {
            best = Some(free);
        }
        start = start.max(cut.end);
    }
    best
}

/// The rows of `whole` that neither `kept` nor `moved` covers, as bands in order.
fn uncovered(whole: Rows, kept: &[Rows], moved: Option<&Rows>) -> Vec<Rows> {
    let mut covered: Vec<&Rows> = kept.iter().chain(moved).collect();
    covered.sort_by_key(|rows| rows.start);
    let mut bands = Vec::new();
    let mut start = whole.start;
    for rows in covered {
        if rows.start > start {
            bands.push(start..rows.start);
        }
        start = start.max(rows.end);
    }
    if start < whole.end {
        bands.push(start..whole.end);
    }
    bands
}

/// A run of items of the earlier page that the new page holds in the same order, each moved
/// down by `length`.
struct MovedRun {
    old: Range<usize>,
    new: Range<usize>,
    length: Length,
}

/// The longest run of the items `old_range` of `old` that `new` holds among `new_range`, each
/// moved by one length that is a whole number of rows at `dpi`, other than none.
fn longest_moved_run(
    old: &[Item],
    old_range: &Range<usize>,
    new: &[Item],
    new_range: &Range<usize>,
    dpi: u32,
) -> Option<MovedRun> {
    let mut by_shape: HashMap<u64, Vec<usize>> = HashMap::new();
    for index in old_range.clone() {
        if let Some(item) = old.get(index) {
            by_shape.entry(shape(item)).or_default().push(index);
        }
    }
    let mut best: Option<MovedRun> = None;
    let mut at = new_range.start;
    while at < new_range.end {
        let found = new
            .get(at)
            .and_then(|item| by_shape.get(&shape(item)))
            .into_iter()
            .flatten()
            .filter_map(|&from| run_from(old, (from, old_range.end), new, (at, new_range.end), dpi))
            .max_by_key(|run| run.new.len());
        let step = found.as_ref().map_or(1, |run| run.new.len());
        if found.as_ref().map(|run| run.new.len()) > best.as_ref().map(|run| run.new.len()) {
            best = found;
        }
        at += step;
    }
    best
}

/// The run of items from `old[from]` and `new[at]`, before the ends `old_end` and `new_end`,
/// that are each moved by the length that moves the first, when that length is a whole number
/// of rows at `dpi` other than none.
fn run_from(
    old: &[Item],
    (from, old_end): (usize, usize),
    new: &[Item],
    (at, new_end): (usize, usize),
    dpi: u32,
) -> Option<MovedRun> {
    let length = anchor(new.get(at)?)? - anchor(old.get(from)?)?;
    if length == Length::ZERO || whole_rows(length, dpi).is_none() {
        return None;
    }
    let count = old
        .get(from..old_end)?
        .iter()
        .zip(new.get(at..new_end)?)
        .take_while(|(old, new)| moved_equals(old, new, length))
        .count();
    (count > 0).then(|| MovedRun {
        old: from..from + count,
        new: at..at + count,
        length,
    })
}

/// The number of rows at `dpi` that `length` is, when it is a whole number of them.
fn whole_rows(length: Length, dpi: u32) -> Option<i64> {
    let scaled = i128::from(length.units()) * i128::from(dpi);
    (scaled % UNITS_PER_INCH == 0).then(|| i64::try_from(scaled / UNITS_PER_INCH).ok())?
}

/// The rows of pixels at `dpi` that the vertical extent `extent`, in units, touches, with a
/// margin of [`ROOM_ROWS`].
fn to_rows(extent: &Range<i64>, dpi: u32) -> Rows {
    let scale = |units: i64| i128::from(units) * i128::from(dpi);
    let top = scale(extent.start).div_euclid(UNITS_PER_INCH);
    let bottom = -(-scale(extent.end)).div_euclid(UNITS_PER_INCH);
    row(top) - ROOM_ROWS..row(bottom) + ROOM_ROWS
}

/// A row as an `i64`, which every row of a page that the rasterizer can draw is.
fn row(value: i128) -> i64 {
    let most = i128::from(i64::MAX / 4);
    i64::try_from(value.clamp(-most, most)).unwrap_or_default()
}

/// A row as an index of the drawing's rows, which the plan keeps inside the drawing.
fn to_u32(row: i64) -> u32 {
    u32::try_from(row.max(0)).unwrap_or(u32::MAX)
}

/// Whether `new` is `old` moved down by `length`.
fn moved_equals(old: &Item, new: &Item, length: Length) -> bool {
    if length == Length::ZERO {
        return old == new;
    }
    moved(old, length).is_some_and(|moved| moved == *new)
}

/// `item` moved down by `length`; none for an item that the plan never moves.
fn moved(item: &Item, length: Length) -> Option<Item> {
    let down = |y: Length| y + length;
    let point = |p: Point| Point {
        x: p.x,
        y: down(p.y),
    };
    let path = |commands: &[PathCommand]| -> Vec<PathCommand> {
        commands
            .iter()
            .map(|&command| {
                let mut command = command;
                for p in command.points_mut() {
                    *p = point(*p);
                }
                command
            })
            .collect()
    };
    Some(match item {
        Item::Glyphs(run) => {
            let GlyphRun {
                font,
                size,
                color,
                text,
                glyphs,
                outline,
                filled,
                effect,
                turn,
            } = run;
            Item::Glyphs(GlyphRun {
                font: *font,
                size: *size,
                color: *color,
                text: text.clone(),
                glyphs: glyphs
                    .iter()
                    .map(|glyph| moved_glyph(glyph, length))
                    .collect(),
                outline: *outline,
                filled: *filled,
                effect: *effect,
                turn: *turn,
            })
        }
        Item::Rect(Rect {
            x,
            y,
            width,
            height,
            color,
        }) => Item::Rect(Rect {
            x: *x,
            y: down(*y),
            width: *width,
            height: *height,
            color: *color,
        }),
        Item::Path(PathItem {
            commands,
            color,
            fill_rule,
        }) => Item::Path(PathItem {
            commands: path(commands),
            color: *color,
            fill_rule: *fill_rule,
        }),
        Item::Image(image) => Item::Image(moved_image(image, length)),
        Item::Group(Group {
            items,
            clip,
            places,
            opacity,
            mask: None,
        }) => Item::Group(Group {
            items: items
                .iter()
                .map(|item| moved(item, length))
                .collect::<Option<Vec<Item>>>()?,
            clip: clip.as_ref().map(|clip| {
                let GroupClip {
                    commands,
                    fill_rule,
                } = clip;
                GroupClip {
                    commands: path(commands),
                    fill_rule: *fill_rule,
                }
            }),
            places: *places,
            opacity: *opacity,
            mask: None,
        }),
        // A gradient, a tiling and a group with a soft mask are drawn again, not moved.
        Item::Gradient(_) | Item::Tiling(_) | Item::Group(_) => return None,
    })
}

/// `image` moved down by `length`.
fn moved_image(image: &ImageItem, length: Length) -> ImageItem {
    let ImageItem {
        x,
        y,
        width,
        height,
        clip,
        turn,
        image,
    } = image;
    ImageItem {
        x: *x,
        y: *y + length,
        width: *width,
        height: *height,
        clip: clip.map(
            |Clip {
                 x,
                 y,
                 width,
                 height,
             }| Clip {
                x,
                y: y + length,
                width,
                height,
            },
        ),
        turn: *turn,
        image: image.clone(),
    }
}

/// `glyph` moved down by `length`.
fn moved_glyph(glyph: &Glyph, length: Length) -> Glyph {
    let Glyph {
        id,
        x,
        y,
        text_start,
        text_end,
    } = glyph;
    Glyph {
        id: *id,
        x: *x,
        y: *y + length,
        text_start: *text_start,
        text_end: *text_end,
    }
}

/// The y of a place of `item` that moves with it: the baseline of its first glyph, its top, its
/// first point; none for an item without one or that the plan never moves.
fn anchor(item: &Item) -> Option<Length> {
    match item {
        Item::Glyphs(run) => run.glyphs.first().map(|glyph| glyph.y),
        Item::Rect(rect) => Some(rect.y),
        Item::Path(path) => path
            .commands
            .iter()
            .flat_map(PathCommand::points)
            .next()
            .map(|p| p.y),
        Item::Image(image) => Some(image.y),
        Item::Group(group) => group.items.iter().find_map(anchor),
        Item::Gradient(_) | Item::Tiling(_) => None,
    }
}

/// A hash of what of `item` stays when it moves down: two items that differ only by a move
/// down have one shape, so that the plan compares in full only items of one shape.
fn shape(item: &Item) -> u64 {
    let mut hasher = DefaultHasher::new();
    let base = anchor(item).unwrap_or(Length::ZERO);
    std::mem::discriminant(item).hash(&mut hasher);
    match item {
        Item::Glyphs(run) => {
            (run.font, run.size, run.color, &run.text).hash(&mut hasher);
            for glyph in &run.glyphs {
                (glyph.id, glyph.x, glyph.y - base).hash(&mut hasher);
            }
        }
        Item::Rect(rect) => (rect.x, rect.width, rect.height, rect.color).hash(&mut hasher),
        Item::Path(path) => {
            path.color.hash(&mut hasher);
            for p in path.commands.iter().flat_map(PathCommand::points) {
                (p.x, p.y - base).hash(&mut hasher);
            }
        }
        Item::Image(image) => (image.x, image.width, image.height).hash(&mut hasher),
        Item::Group(group) => group.items.len().hash(&mut hasher),
        Item::Gradient(_) | Item::Tiling(_) => {}
    }
    hasher.finish()
}

/// The vertical extent, in units from the page's top, that `item` can paint; `Some(None)` for
/// an item that paints nothing, and none when a glyph's font or glyph is not in `fonts`.
fn item_rows(item: &Item, fonts: &FontDb, glyphs: &mut GlyphBoxes) -> Option<Option<Range<i64>>> {
    Some(match item {
        Item::Glyphs(run) => run_extent(run, fonts, glyphs)?,
        Item::Rect(rect) => Some(span(rect.y, rect.height)),
        Item::Path(path) => points_extent(&path.commands),
        Item::Gradient(gradient) => points_extent(&gradient.commands),
        Item::Tiling(tiling) => points_extent(&tiling.commands),
        Item::Image(image) => Some(image_extent(image)),
        Item::Group(group) => {
            let mut extent: Option<Range<i64>> = None;
            for item in &group.items {
                extent = union(extent, item_rows(item, fonts, glyphs)?);
            }
            extent
        }
    })
}

/// The extent of the side `length` long from `start`, whichever way it goes.
fn span(start: Length, length: Length) -> Range<i64> {
    let (a, b) = (start.units(), start.units().saturating_add(length.units()));
    a.min(b)..a.max(b)
}

/// The extent that holds both extents.
fn union(a: Option<Range<i64>>, b: Option<Range<i64>>) -> Option<Range<i64>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.start.min(b.start)..a.end.max(b.end)),
        (a, b) => a.or(b),
    }
}

/// The vertical extent of the points of `commands`, control points too.
fn points_extent(commands: &[PathCommand]) -> Option<Range<i64>> {
    commands
        .iter()
        .flat_map(PathCommand::points)
        .map(|point| point.y.units())
        .fold(None, |extent: Option<Range<i64>>, y| {
            Some(extent.map_or(y..y, |extent| extent.start.min(y)..extent.end.max(y)))
        })
}

/// The vertical extent of `image`'s rectangle, turned about its centre.
fn image_extent(image: &ImageItem) -> Range<i64> {
    let height = image.height.units().abs();
    let Some(turn) = image.turn else {
        return span(image.y, image.height);
    };
    let half = |length: i64, entry: i32| {
        (i128::from(length) * i128::from(entry).abs()).div_euclid(i128::from(Turn::SCALE)) / 2 + 1
    };
    let reach = half(image.width.units().abs(), turn.yx) + half(height, turn.yy);
    let centre = i128::from(image.y.units()) + i128::from(image.height.units()) / 2;
    let row = |at: i128| i64::try_from(at).unwrap_or(0);
    row(centre - reach)..row(centre + reach)
}

/// The vertical extent that the glyphs of `run` can paint, from the boxes of their outlines,
/// turned as the run turns them, and the line along them; `Some(None)` for a run whose glyphs
/// paint nothing, and none when a font or glyph is not in `fonts`.
fn run_extent(
    run: &GlyphRun,
    fonts: &FontDb,
    glyphs: &mut GlyphBoxes,
) -> Option<Option<Range<i64>>> {
    let per_em = f64::from(fonts.metrics(run.font)?.units_per_em);
    // Units of the page per unit of the font.
    let scale = run.size.units() as f64 / per_em;
    let [_, yx, _, yy] = run.turn.map_or([0.0, 0.0, 0.0, 1.0], |turn| {
        [turn.xx, turn.yx, turn.xy, turn.yy].map(|entry| f64::from(entry) / f64::from(Turn::SCALE))
    });
    let reach = run.outline.map_or(0, |line| {
        line.width.units().abs().saturating_mul(MITER_REACH)
    });
    let mut extent: Option<Range<i64>> = None;
    for glyph in &run.glyphs {
        let Some([left, bottom, right, top]) = glyphs.get(fonts, run.font, glyph.id).ok()? else {
            continue;
        };
        // A point of the outline `u` across and `v` up lands `yx u - yy v` below the origin.
        let downs = [(left, bottom), (left, top), (right, bottom), (right, top)]
            .map(|(u, v)| (yx * f64::from(u) - yy * f64::from(v)) * scale);
        let low = downs.iter().copied().fold(f64::INFINITY, f64::min).floor() as i64;
        let high = downs
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil() as i64;
        let y = glyph.y.units();
        extent = union(extent, Some(y + low - reach - 1..y + high + reach + 1));
    }
    Some(extent)
}
