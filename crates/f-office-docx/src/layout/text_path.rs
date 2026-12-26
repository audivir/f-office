//! The letters of a VML text path, the text of `WordArt` or of a watermark, which fill the
//! shape's box or the band between the two rails of its shape type.

use f_office_drawingml::shape::turned_clockwise;
use f_office_paint::stroke::{cubic_points, quad_as_cubic, round_line};
use f_office_paint::{FillRule, Item, PathCommand, PathItem, Point, Rgb};
use f_office_units::scale::QUARTER_TURN;
use f_office_units::{Edges, Length, div_round_i128};

use crate::OutlineCommand;
use crate::floating::{TextPathAlign, TextPathFit, TextPathRails};
use crate::params::{
    VML_TEXT_PATH_INK_PAD, VML_TEXT_PATH_PIXELS_PER_INCH, VML_TEXT_PATH_THIRDS as THIRDS,
};

/// One letter of a row: its advance, the kerning that moves it and its outline, in whole font
/// units.
pub(super) struct Letter {
    /// The letter's advance.
    pub(super) advance: u16,
    /// The kerning of the pair of the letter before and this one, which moves this letter and
    /// the rest of the row; 0 for the first letter.
    pub(super) kerning: i32,
    /// Whether the letter is a space, where word justify adds width.
    pub(super) space: bool,
    /// The letter's outline, with y growing upwards from the baseline.
    pub(super) outline: Vec<OutlineCommand>,
}

/// The measures of the face that place the rows, in font units.
#[derive(Clone, Copy)]
pub(super) struct Measures {
    /// The face's units per em.
    pub(super) units_per_em: u16,
    /// The face's descent below the baseline.
    pub(super) descent: u16,
    /// The distance between the baselines of two rows.
    pub(super) line: u32,
}

/// How the rows fill the box: what of them fills it, how each row lies across the block, the
/// rails between which the block lies, and the turn of the whole about the box's center, in
/// 60,000ths of a degree clockwise.
#[derive(Clone, Copy)]
pub(super) struct Fill {
    pub(super) fit: TextPathFit,
    pub(super) align: TextPathAlign,
    pub(super) rails: TextPathRails,
    pub(super) rotation: i64,
    pub(super) font_size: Option<Length>,
}

/// The paths of the letters of `rows` as they fill the box `frame` by `fill`: one path in
/// `color` for each letter with an outline, filled by the even-odd rule, and, with `line`, the
/// outline of each such letter stroked in that color and width, with round ends and joins.
///
/// The rows lie one `measures.line` apart, each letter at its pen, which the advances and the kerning
/// move. The fit [`TextPathFit::Em`] takes each row's advances across and the em down, from the
/// first row's ascent to the last row's descent. The fit [`TextPathFit::Ink`] takes each row from
/// the left of its first letter's ink to the right of its last letter's, where a letter without
/// an outline, such as a space, counts its advance, and the block down from the top to the bottom
/// of all the letters' ink, each quadratic curve raised to its cubic curve, with
/// [`VML_TEXT_PATH_INK_PAD`] more to the right of each row and below the block. The block is as
/// wide as its widest row, and each other row lies across it by `fill`'s alignment. A point that
/// lies its share `u` across the block and its share `w` up from the block's bottom lands `w` of
/// the way from the point `u` along the bottom rail to the point `u` along the top rail, and the
/// whole then turns clockwise about the box's center. `None` when a point lands beyond the range
/// of a length.
pub(super) fn letter_items(
    rows: &[Vec<Letter>],
    measures: Measures,
    frame: Edges<Length>,
    fill: Fill,
    (color, line): (Rgb, Option<(Rgb, Length)>),
) -> Option<(Vec<Item>, Vec<Item>)> {
    let (mut filled, mut stroked) = (Vec::new(), Vec::new());
    let fit = if fill.font_size.is_some() {
        TextPathFit::Em
    } else {
        fill.fit
    };
    let (Some(block), Some(place)) = (Block::of(rows, measures, fit), Place::new(frame, fill))
    else {
        return Some((filled, stroked));
    };
    let unfit = fill
        .font_size
        .and_then(|size| UnfitRail::new(&place, &block, measures.units_per_em, size, fill.align));
    if fill.font_size.is_some() && unfit.is_none() {
        return Some((filled, stroked));
    }
    for (row, (letters, span)) in rows.iter().zip(&block.spans).enumerate() {
        let mut at = LetterAt {
            pen: 0,
            row: i64::try_from(row).ok()?,
            index: 0,
            spaces: 0,
        };
        for letter in letters {
            at.pen += i64::from(letter.kerning);
            let point = |[x, y]: [i32; 2]| {
                let (u, w) =
                    block.shares(span, fill.align, &at, [x, y].map(|v| THIRDS * i64::from(v)));
                match unfit {
                    Some(rail) => rail.point(&place, u, w),
                    None => place.point(u, w),
                }
            };
            let commands = letter
                .outline
                .iter()
                .map(|command| {
                    Some(match *command {
                        OutlineCommand::MoveTo(p) => PathCommand::MoveTo(point(p)?),
                        OutlineCommand::LineTo(p) => PathCommand::LineTo(point(p)?),
                        OutlineCommand::QuadTo(c, p) => PathCommand::QuadTo(point(c)?, point(p)?),
                        OutlineCommand::CubicTo(c, d, p) => {
                            PathCommand::CubicTo(point(c)?, point(d)?, point(p)?)
                        }
                        OutlineCommand::Close => PathCommand::Close,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            if !commands.is_empty() {
                if let Some((line_color, width)) = line {
                    stroked.push(Item::Path(PathItem {
                        commands: outline_stroke(&commands, width.div_round(2)),
                        color: line_color,
                        fill_rule: FillRule::NonZero,
                    }));
                }
                filled.push(Item::Path(PathItem {
                    commands,
                    color,
                    fill_rule: FillRule::EvenOdd,
                }));
            }
            at.pen += i64::from(letter.advance);
            at.index += 1;
            at.spaces += i64::from(letter.space);
        }
    }
    Some((filled, stroked))
}

/// Where a letter lies: its pen in its row, in font units, its row and its index in the row,
/// from 0, and the number of spaces before it in the row.
struct LetterAt {
    pen: i64,
    row: i64,
    index: i64,
    spaces: i64,
}

/// One row across, in thirds of font units: where it starts and ends, and its counts of letters
/// and of spaces.
struct Span {
    start: i64,
    end: i64,
    letters: i64,
    spaces: i64,
}

impl Span {
    /// The span of the row `letters`, whose baseline lies `baseline` thirds of font units above
    /// the first row's, for the fit `fit`: its advances for [`TextPathFit::Em`], and for
    /// [`TextPathFit::Ink`] its letters' ink, or the advance of a letter without an outline,
    /// with [`VML_TEXT_PATH_INK_PAD`] more to the right. The fit [`TextPathFit::Ink`] also widens
    /// `ink`, the bottom and the top of the ink of the rows, to this row's ink.
    fn of(letters: &[Letter], fit: TextPathFit, baseline: i64, ink: &mut [i64; 2]) -> Self {
        let (mut start, mut end) = (i64::MAX, i64::MIN);
        let mut pen: i64 = 0;
        for letter in letters {
            pen += i64::from(letter.kerning);
            let advance = i64::from(letter.advance);
            if fit == TextPathFit::Ink {
                let [left, right] = match ink_box(&letter.outline) {
                    Some([left, low, right, high]) => {
                        ink[0] = ink[0].min(baseline + low);
                        ink[1] = ink[1].max(baseline + high);
                        [THIRDS * pen + left, THIRDS * pen + right]
                    }
                    None => [THIRDS * pen, THIRDS * (pen + advance)],
                };
                start = start.min(left);
                end = end.max(right);
            }
            pen += advance;
        }
        let (start, end) = match fit {
            TextPathFit::Em => (0, THIRDS * pen),
            TextPathFit::Ink if start <= end => (start, end + THIRDS * VML_TEXT_PATH_INK_PAD),
            TextPathFit::Ink => (0, 0),
        };
        Self {
            start,
            end,
            letters: count(letters.len()),
            spaces: count(letters.iter().filter(|letter| letter.space).count()),
        }
    }
}

/// The count `n` as an `i64`, which holds the length of every list.
fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The block of the rows, in thirds of font units, with y growing upwards from the first row's
/// baseline: each row's span, the width of the widest one, the block's top and bottom, and the
/// distance between two rows' baselines.
struct Block {
    spans: Vec<Span>,
    width: i64,
    top: i64,
    bottom: i64,
    line: i64,
}

impl Block {
    /// The block of `rows` for the fit `fit`, or `None` when it has no width or no height. The
    /// fit [`TextPathFit::Em`] spans down from the first row's ascent, the em less the descent,
    /// to the last row's descent; [`TextPathFit::Ink`] from the top of the rows' ink to its
    /// bottom, with [`VML_TEXT_PATH_INK_PAD`] more below.
    fn of(rows: &[Vec<Letter>], measures: Measures, fit: TextPathFit) -> Option<Self> {
        let line = THIRDS * i64::from(measures.line);
        let mut ink = [i64::MAX, i64::MIN];
        let spans: Vec<Span> = (0_i64..)
            .zip(rows)
            .map(|(row, letters)| Span::of(letters, fit, -line.saturating_mul(row), &mut ink))
            .collect();
        let descent = THIRDS * i64::from(measures.descent);
        let [bottom, top] = match fit {
            TextPathFit::Em => {
                let below = count(rows.len()).saturating_sub(1);
                [
                    -descent - line.saturating_mul(below),
                    THIRDS * i64::from(measures.units_per_em) - descent,
                ]
            }
            TextPathFit::Ink => [
                ink[0].saturating_sub(THIRDS * VML_TEXT_PATH_INK_PAD),
                ink[1],
            ],
        };
        let width = spans
            .iter()
            .map(|span| span.end - span.start)
            .max()
            .unwrap_or(0);
        (width > 0 && top > bottom).then_some(Self {
            spans,
            width,
            top,
            bottom,
            line,
        })
    }

    /// The shares of the point `[x, y]` of the letter at `at` in the row of `span`, in thirds of
    /// font units from the letter's origin, each as a numerator and a denominator: its share
    /// across the block, as `align` lays the row across it, and its share up from the block's
    /// bottom. Letter justify and word justify share the room that the row lacks equally among
    /// the gaps before its letters or before its spaces, and a row without such a gap lies
    /// centered.
    fn shares(
        &self,
        span: &Span,
        align: TextPathAlign,
        at: &LetterAt,
        [x, y]: [i64; 2],
    ) -> ([i128; 2], [i128; 2]) {
        let across = i128::from(THIRDS * at.pen + x - span.start);
        let (width, row) = (i128::from(self.width), i128::from(span.end - span.start));
        let missing = width - row;
        let (gaps, before) = match align {
            TextPathAlign::LetterJustify => (span.letters - 1, at.index),
            TextPathAlign::WordJustify => (span.spaces, at.spaces),
            _ => (0, 0),
        };
        let u = match align {
            TextPathAlign::Left => [across, width],
            TextPathAlign::Right => [across + missing, width],
            TextPathAlign::Stretch if row > 0 => [across, row],
            TextPathAlign::LetterJustify | TextPathAlign::WordJustify if gaps > 0 => {
                let gaps = i128::from(gaps);
                [across * gaps + i128::from(before) * missing, width * gaps]
            }
            _ => [2 * across + missing, 2 * width],
        };
        let up = i128::from(y - self.line * at.row - self.bottom);
        (u, [up, i128::from(self.top - self.bottom)])
    }
}

/// The box of the ink of `outline`, in thirds of font units: its left, bottom, right and top,
/// from the points of the outline and the control points of its curves, each quadratic curve
/// raised to its cubic curve. `None` for an outline without a point.
fn ink_box(outline: &[OutlineCommand]) -> Option<[i64; 4]> {
    let mut points: Vec<[i64; 2]> = Vec::new();
    let mut at = [0, 0];
    let third = |[x, y]: [i32; 2]| [THIRDS * i64::from(x), THIRDS * i64::from(y)];
    for command in outline {
        match *command {
            OutlineCommand::MoveTo(p) | OutlineCommand::LineTo(p) => {
                at = third(p);
                points.push(at);
            }
            OutlineCommand::QuadTo(c, p) => {
                // The cubic curve's controls lie two thirds of the way from each end to `c`.
                let c = third(c);
                let end = third(p);
                let raised =
                    |from: [i64; 2]| [(from[0] + 2 * c[0]) / THIRDS, (from[1] + 2 * c[1]) / THIRDS];
                points.extend([raised(at), raised(end), end]);
                at = end;
            }
            OutlineCommand::CubicTo(c, d, p) => {
                at = third(p);
                points.extend([third(c), third(d), at]);
            }
            OutlineCommand::Close => {}
        }
    }
    let xs = points.iter().map(|p| p[0]);
    let ys = points.iter().map(|p| p[1]);
    Some([xs.clone().min()?, ys.clone().min()?, xs.max()?, ys.max()?])
}

/// The place of the block on the page: the box `frame`, the rails that the block lies between,
/// and the turn of the whole about the box's center.
struct Place {
    left: i128,
    top: i128,
    width: i128,
    height: i128,
    rails: TextPathRails,
    center: [i64; 2],
    rotation: i64,
}

impl Place {
    /// The place of the block in `frame` by `fill`'s rails and turn; `None` for rails in a
    /// space without width or height.
    fn new(frame: Edges<Length>, fill: Fill) -> Option<Self> {
        if fill.rails.size.iter().any(|&side| side <= 0) {
            return None;
        }
        let (left, top, right, bottom) = (
            frame.left.units(),
            frame.top.units(),
            frame.right.units(),
            frame.bottom.units(),
        );
        Some(Self {
            left: i128::from(left),
            top: i128::from(top),
            width: i128::from(right - left),
            height: i128::from(bottom - top),
            rails: fill.rails,
            center: [left + (right - left) / 2, top + (bottom - top) / 2],
            rotation: fill.rotation,
        })
    }

    /// The point on the page of the shares `u` across and `w` up of the block, each a numerator
    /// and a denominator: the point `u` along the bottom rail less `w` of the way from it to the
    /// point `u` along the top rail, each rounded to the nearest unit on its own, then turned.
    /// `None` when the point lands beyond the range of a length.
    fn point(&self, [un, ud]: [i128; 2], [wn, wd]: [i128; 2]) -> Option<Point> {
        let [[t0x, t0y], [t1x, t1y]] = self.rails.top.map(|p| p.map(i128::from));
        let [[b0x, b0y], [b1x, b1y]] = self.rails.bottom.map(|p| p.map(i128::from));
        let [across, down] = self.rails.size.map(i128::from);
        let axis = |origin: i128, extent: i128, size: i128, [b0, b1, t0, t1]: [i128; 4]| {
            let on_bottom = div_round_i128((b0 * ud + un * (b1 - b0)) * extent, size * ud);
            let rise = div_round_i128(
                wn * ((b0 - t0) * ud + un * ((b1 - b0) - (t1 - t0))) * extent,
                size * ud * wd,
            );
            i64::try_from(origin + on_bottom - rise).ok()
        };
        let x = axis(self.left, self.width, across, [b0x, b1x, t0x, t1x])?;
        let y = axis(self.top, self.height, down, [b0y, b1y, t0y, t1y])?;
        let [x, y] = turned_clockwise([x, y], self.center, self.rotation)?;
        Some(Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        })
    }
}

/// Placement of an unstretched (`fitshape` off) text path block at its CSS font size along the
/// shape's top/single rail using exact integer math.
#[derive(Clone, Copy)]
struct UnfitRail {
    p0x: i128,
    p0y: i128,
    dx: i128,
    dy: i128,
    rail_len: i128,
    start: i128,
    block_w: i128,
    block_h: i128,
}

impl UnfitRail {
    fn new(
        place: &Place,
        block: &Block,
        units_per_em: u16,
        font_size: Length,
        align: TextPathAlign,
    ) -> Option<Self> {
        let [[t0x, t0y], [t1x, t1y]] = place.rails.top.map(|p| p.map(i128::from));
        let [across, down] = place.rails.size.map(i128::from);
        let p0x = place.left + div_round_i128(t0x * place.width, across);
        let p0y = place.top + div_round_i128(t0y * place.height, down);
        let p1x = place.left + div_round_i128(t1x * place.width, across);
        let p1y = place.top + div_round_i128(t1y * place.height, down);
        let dx = p1x - p0x;
        let dy = p1y - p0y;
        let len_sq = dx
            .unsigned_abs()
            .checked_mul(dx.unsigned_abs())?
            .checked_add(dy.unsigned_abs().checked_mul(dy.unsigned_abs())?)?;
        let rail_len = i128::try_from(len_sq.isqrt()).ok()?;
        if rail_len <= 0 || units_per_em == 0 {
            return None;
        }
        let scale_num = i128::from(font_size.units());
        let scale_den = i128::from(THIRDS * i64::from(units_per_em));
        let block_w = div_round_i128(i128::from(block.width) * scale_num, scale_den);
        let block_h = div_round_i128(i128::from(block.top - block.bottom) * scale_num, scale_den);
        let start = match align {
            TextPathAlign::Left => 0,
            TextPathAlign::Right => rail_len - block_w,
            _ => (rail_len - block_w) / 2,
        };
        Some(Self {
            p0x,
            p0y,
            dx,
            dy,
            rail_len,
            start,
            block_w,
            block_h,
        })
    }

    fn point(self, place: &Place, [un, ud]: [i128; 2], [wn, wd]: [i128; 2]) -> Option<Point> {
        let along = self.start + div_round_i128(un * self.block_w, ud);
        let up = div_round_i128((2 * wn - wd) * self.block_h, 2 * wd);
        let x =
            i64::try_from(self.p0x + div_round_i128(along * self.dx + up * self.dy, self.rail_len))
                .ok()?;
        let y =
            i64::try_from(self.p0y + div_round_i128(along * self.dy - up * self.dx, self.rail_len))
                .ok()?;
        let [x, y] = turned_clockwise([x, y], place.center, place.rotation)?;
        Some(Point {
            x: Length::from_units(x),
            y: Length::from_units(y),
        })
    }
}

/// The outline of the stroke along each contour of the path `commands`, `half` thick on each
/// side, with round ends and joins: each curve in straight pieces, a quadratic one as its cubic
/// curve.
fn outline_stroke(commands: &[PathCommand], half: Length) -> Vec<PathCommand> {
    let mut stroke = Vec::new();
    let mut contour: Vec<Point> = Vec::new();
    for command in commands {
        let at = contour.last().copied();
        match (*command, at) {
            (PathCommand::MoveTo(p), _) => {
                stroke.extend(round_line(&contour, half));
                contour = vec![p];
            }
            (PathCommand::LineTo(p), _) => contour.push(p),
            (PathCommand::QuadTo(c, p), Some(start)) => {
                contour.extend(cubic_points(quad_as_cubic(start, c, p)));
            }
            (PathCommand::CubicTo(c, d, p), Some(start)) => {
                contour.extend(cubic_points([start, c, d, p]));
            }
            (PathCommand::Close, _) => {
                contour.extend(contour.first().copied());
                stroke.extend(round_line(&contour, half));
                contour.clear();
            }
            _ => {}
        }
    }
    stroke.extend(round_line(&contour, half));
    stroke
}

/// How far the box that an alignment of the line aligns reaches past the shape's box `frame`
/// on each side, in place of the shape's effect extent: the box that holds both the box of the
/// line's letters `items`, as [`letter_items`] turns them by `rotation` ([`letters_box`]), and
/// `frame` turned by the nearest whole quarter turn of `rotation`, a half to the next turn, so
/// that its width and height swap from 45 degrees up to 135 and from 225 degrees up to 315. A
/// side of that box inside the frame reaches a negative length.
pub(super) fn aligned_extents(
    items: &[Item],
    frame: Edges<Length>,
    rotation: i64,
) -> Edges<Length> {
    let (left, top, right, bottom) = (
        frame.left.units(),
        frame.top.units(),
        frame.right.units(),
        frame.bottom.units(),
    );
    let center = [left + (right - left) / 2, top + (bottom - top) / 2];
    let (width, height) = (right - left, bottom - top);
    let (across, down) = if swaps_sides(rotation) {
        (height, width)
    } else {
        (width, height)
    };
    let mut aligned = Ink {
        left: center[0] - across / 2,
        top: center[1] - down / 2,
        right: center[0] - across / 2 + across,
        bottom: center[1] - down / 2 + down,
    };
    if let Some(letters) = letters_box(items, frame) {
        aligned.join(&letters);
    }
    Edges {
        left: Length::from_units(left - aligned.left),
        top: Length::from_units(top - aligned.top),
        right: Length::from_units(aligned.right - right),
        bottom: Length::from_units(aligned.bottom - bottom),
    }
}

/// The box of the letters `items` that an alignment counts: the box of the points of their
/// outlines, the control points off the curves too, with each quadratic curve first raised to
/// the cubic curve that draws it ([`quad_as_cubic`]); each of its edges then goes outward to a
/// whole pixel of [`VML_TEXT_PATH_PIXELS_PER_INCH`], counted from the top left corner of the
/// shape's box `frame` before its turn. `None` when the letters have no point.
fn letters_box(items: &[Item], frame: Edges<Length>) -> Option<Ink> {
    let mut ink = Ink {
        left: i64::MAX,
        top: i64::MAX,
        right: i64::MIN,
        bottom: i64::MIN,
    };
    for item in items {
        let Item::Path(path) = item else {
            continue;
        };
        let mut at = None;
        for command in &path.commands {
            if let (PathCommand::QuadTo(control, end), Some(start)) = (*command, at) {
                for point in quad_as_cubic(start, control, end) {
                    ink.take(point);
                }
                at = Some(end);
                continue;
            }
            for point in command.points() {
                ink.take(point);
                at = Some(point);
            }
        }
    }
    if ink.left > ink.right {
        return None;
    }
    let pixel = Length::UNITS_PER_INCH / VML_TEXT_PATH_PIXELS_PER_INCH;
    let (left, top) = (frame.left, frame.top);
    let down = |value: i64, from: Length| {
        (from + Length::from_units(value - from.units()).down_to_whole(pixel)).units()
    };
    let up = |value: i64, from: Length| {
        (from + Length::from_units(value - from.units()).up_to_whole(pixel)).units()
    };
    Some(Ink {
        left: down(ink.left, left),
        top: down(ink.top, top),
        right: up(ink.right, left),
        bottom: up(ink.bottom, top),
    })
}

/// Whether the nearest whole quarter turn of `rotation`, in 60,000ths of a degree, a half to the
/// next turn, is an odd one, which swaps a box's width and height.
const fn swaps_sides(rotation: i64) -> bool {
    (rotation.rem_euclid(2 * QUARTER_TURN) + QUARTER_TURN / 2) / QUARTER_TURN == 1
}

/// A box of points, in half-EMUs.
struct Ink {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Ink {
    /// Takes the point `point`.
    fn take(&mut self, point: Point) {
        let (x, y) = (point.x.units(), point.y.units());
        self.left = self.left.min(x);
        self.right = self.right.max(x);
        self.top = self.top.min(y);
        self.bottom = self.bottom.max(y);
    }

    /// Takes the box `other`.
    fn join(&mut self, other: &Self) {
        self.left = self.left.min(other.left);
        self.top = self.top.min(other.top);
        self.right = self.right.max(other.right);
        self.bottom = self.bottom.max(other.bottom);
    }
}

#[cfg(test)]
mod tests {
    use super::{Fill, Letter, Measures, aligned_extents, letter_items, swaps_sides};
    use crate::OutlineCommand;
    use crate::floating::{TextPathAlign, TextPathFit, TextPathRails};
    use f_office_paint::{Item, PathCommand, Point, Rgb};
    use f_office_units::scale::QUARTER_TURN;
    use f_office_units::{Edges, Length};

    /// A letter that is a square of 100 font units on the baseline, with an advance of 200 and
    /// the kerning `kerning`.
    fn square(kerning: i32) -> Letter {
        Letter {
            advance: 200,
            kerning,
            space: false,
            outline: vec![
                OutlineCommand::MoveTo([0, 0]),
                OutlineCommand::LineTo([100, 0]),
                OutlineCommand::LineTo([100, 100]),
                OutlineCommand::Close,
            ],
        }
    }

    /// A row of `count` squares.
    fn squares(count: usize) -> Vec<Letter> {
        (0..count).map(|_| square(0)).collect()
    }

    /// An em of 1,000 units with a descent of 200, and rows 1,200 units apart.
    const MEASURES: Measures = Measures {
        units_per_em: 1_000,
        descent: 200,
        line: 1_200,
    };

    /// The fit of the advances and the em to the whole box, centered and turned by `rotation`.
    const fn em_fill(rotation: i64) -> Fill {
        Fill {
            fit: TextPathFit::Em,
            align: TextPathAlign::Center,
            rails: TextPathRails::BOX,
            rotation,
            font_size: None,
        }
    }

    /// The filled paths of `rows` in `frame` by `fill`.
    fn filled(rows: &[Vec<Letter>], frame: Edges<Length>, fill: Fill) -> Vec<Item> {
        letter_items(rows, MEASURES, frame, fill, (Rgb::BLACK, None))
            .map_or_else(Vec::new, |found| found.0)
    }

    /// The points of each path of `items`, in hundredths of a point.
    fn points(items: &[Item]) -> Vec<Vec<(i64, i64)>> {
        let point = |p: Point| (p.x.units() / 254, p.y.units() / 254);
        items
            .iter()
            .map(|item| match item {
                Item::Path(path) => path
                    .commands
                    .iter()
                    .flat_map(PathCommand::points)
                    .map(point)
                    .collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// The box from the top left corner (`left`, `top`) to the bottom right corner (`right`,
    /// `bottom`), in points.
    fn frame_of(left: i64, top: i64, right: i64, bottom: i64) -> Edges<Length> {
        let pt = |points: i64| Length::from_units(points * 25_400);
        Edges {
            left: pt(left),
            top: pt(top),
            right: pt(right),
            bottom: pt(bottom),
        }
    }

    fn frame() -> Edges<Length> {
        frame_of(100, 200, 500, 300)
    }

    #[test]
    fn stretches_the_advances_across_the_box_and_the_em_to_its_height() {
        // An em of 1,000 units in a box 100 pt tall: 1 unit is 0.1 pt down, and the advances
        // of 400 units fill 400 pt, 1 pt each. The baseline lies 200 units, 20 pt, above the
        // box's bottom.
        assert_eq!(
            points(&filled(&[squares(2)], frame(), em_fill(0))),
            [
                vec![(10_000, 28_000), (20_000, 28_000), (20_000, 27_000)],
                vec![(30_000, 28_000), (40_000, 28_000), (40_000, 27_000)],
            ]
        );
    }

    #[test]
    fn turns_the_text_clockwise_about_the_center_of_the_box() {
        // The box's center is (300, 250); a quarter turn clockwise takes (100, 280) to (270, 50).
        let points = points(&filled(&[squares(2)], frame(), em_fill(QUARTER_TURN)));
        assert_eq!(points[0][0], (27_000, 5_000));
        assert_eq!(points[1][1], (27_000, 35_000));
    }

    #[test]
    fn fits_the_ink_of_the_letters_with_a_font_unit_more_right_and_below() {
        // The squares' ink spans 300 units across and 100 down, and 301 by 101 with the pad of
        // 1 unit, so that in a box of 301 by 101 pt each unit is 1 pt: the ink's top meets the
        // box's top and its left the box's left, and it ends 1 pt inside the right and bottom.
        let fill = Fill {
            fit: TextPathFit::Ink,
            ..em_fill(0)
        };
        assert_eq!(
            points(&filled(&[squares(2)], frame_of(0, 0, 301, 101), fill)),
            [
                vec![(0, 10_000), (10_000, 10_000), (10_000, 0)],
                vec![(20_000, 10_000), (30_000, 10_000), (30_000, 0)],
            ]
        );
        // A space at the end counts its advance across, and nothing down.
        let space = Letter {
            advance: 99,
            kerning: 0,
            space: true,
            outline: Vec::new(),
        };
        let mut row = squares(2);
        row.push(space);
        let points = points(&filled(&[row], frame_of(0, 0, 500, 101), fill));
        assert_eq!(points[1][1], (30_000, 10_000));
    }

    #[test]
    fn lays_the_letters_between_the_rails_of_the_shape_type() {
        // The rails of the type 172 at its default adjust value: the top one rises from
        // (0, 12000) to (21600, 0) and the bottom one from (0, 21600) to (21600, 9600), in a box
        // of 216 pt, 100 units a point. The first square's corner on the baseline lies 0.2 of
        // the em up at the left end: 21600 less 0.2 of 9600 is 19680 units, 196.8 pt. The second
        // square's top right corner lies 0.75 across and 0.3 up: from (16200, 12600) on the
        // bottom rail towards (16200, 3000) on the top one, 9720 units, 97.2 pt.
        let fill = Fill {
            rails: TextPathRails::new(
                [[0, 12_000], [21_600, 0]],
                [[0, 21_600], [21_600, 9_600]],
                [21_600, 21_600],
            ),
            ..em_fill(0)
        };
        let points = points(&filled(&[squares(2)], frame_of(0, 0, 216, 216), fill));
        assert_eq!(points[0][0], (0, 19_680));
        assert_eq!(points[1][2], (16_200, 9_720));
    }

    #[test]
    fn lays_each_row_across_the_block_by_its_alignment() {
        // The second row of two squares is 400 units wide in a block of 800, 1 pt a unit, and
        // lies 1,200 units below the first; the em fit spans from 800 units above the first
        // baseline to 200 below the second, 2,200 units in 220 pt.
        let left_of_second_row = |align, count| {
            let fill = Fill {
                align,
                ..em_fill(0)
            };
            let items = filled(
                &[squares(4), squares(count)],
                frame_of(0, 0, 800, 220),
                fill,
            );
            points(&items)[4..]
                .iter()
                .map(|letter| letter[0])
                .collect::<Vec<_>>()
        };
        let at = |x: i64| (x * 100, 20_000);
        assert_eq!(
            left_of_second_row(TextPathAlign::Center, 2),
            [at(200), at(400)]
        );
        assert_eq!(left_of_second_row(TextPathAlign::Left, 2), [at(0), at(200)]);
        assert_eq!(
            left_of_second_row(TextPathAlign::Right, 2),
            [at(400), at(600)]
        );
        // Stretch spreads the row's own 400 units across the 800 of the block.
        assert_eq!(
            left_of_second_row(TextPathAlign::Stretch, 2),
            [at(0), at(400)]
        );
        // Letter justify gives the second letter the whole missing 400 units.
        assert_eq!(
            left_of_second_row(TextPathAlign::LetterJustify, 2),
            [at(0), at(600)]
        );
        // Word justify finds no space, and a row of one letter no gap: both lie centered.
        assert_eq!(
            left_of_second_row(TextPathAlign::WordJustify, 2),
            [at(200), at(400)]
        );
        assert_eq!(
            left_of_second_row(TextPathAlign::LetterJustify, 1),
            [at(300)]
        );
    }

    #[test]
    fn moves_a_letter_and_the_rest_of_its_row_by_its_kerning() {
        // The second square moves 50 units closer, and the row's advances shrink to 350 units.
        let row = vec![square(0), square(-50), square(0)];
        let points = points(&filled(&[row], frame_of(0, 0, 550, 100), em_fill(0)));
        assert_eq!(
            [points[0][0].0, points[1][0].0, points[2][0].0],
            [0, 15_000, 35_000]
        );
    }

    #[test]
    fn strokes_the_outline_of_each_letter_with_its_line() {
        let red = Rgb { r: 255, g: 0, b: 0 };
        let width = Length::from_units(2 * 25_400);
        let found = letter_items(
            &[squares(2)],
            MEASURES,
            frame(),
            em_fill(0),
            (Rgb::BLACK, Some((red, width))),
        );
        let (filled, stroked) = found.unwrap_or_default();
        assert_eq!((filled.len(), stroked.len()), (2, 2));
        // The stroke reaches 1 pt, half its width, past the corners of the first square, from
        // (100, 270) to (200, 280).
        let stroke = &points(&stroked)[0];
        let xs = stroke.iter().map(|p| p.0);
        let ys = stroke.iter().map(|p| p.1);
        assert_eq!(
            [xs.clone().min(), ys.clone().min(), xs.max(), ys.max()],
            [Some(9_900), Some(26_900), Some(20_100), Some(28_100)]
        );
        assert!(
            stroked
                .iter()
                .all(|item| matches!(item, Item::Path(path) if path.color == red))
        );
    }

    /// The extents of `edges` in whole points: left, top, right and bottom.
    fn in_points(edges: Edges<Length>) -> [i64; 4] {
        [edges.left, edges.top, edges.right, edges.bottom].map(|side| side.units() / 25_400)
    }

    /// One letter of `outline` with an advance of 200.
    fn letter(outline: Vec<OutlineCommand>) -> Vec<Vec<Letter>> {
        vec![vec![Letter {
            advance: 200,
            kerning: 0,
            space: false,
            outline,
        }]]
    }

    #[test]
    fn aligns_a_line_inside_its_box_by_the_box() {
        let items = filled(&[squares(2)], frame(), em_fill(0));
        assert_eq!(in_points(aligned_extents(&items, frame(), 0)), [0, 0, 0, 0]);
        // A letter 1,100 units tall reaches 30 pt above the box.
        let tall = letter(vec![
            OutlineCommand::MoveTo([0, 0]),
            OutlineCommand::LineTo([0, 1_100]),
            OutlineCommand::Close,
        ]);
        let items = filled(&tall, frame(), em_fill(0));
        assert_eq!(
            in_points(aligned_extents(&items, frame(), 0)),
            [0, 30, 0, 0]
        );
        // An arch whose control point lies 2,300 units up counts by the control points of its
        // cubic curve, two thirds of the way up, 1,533.3 units: 173.3 pt above the box's bottom
        // with the descent, 73.3 pt above the box, and 98 pixels, 73.5 pt, on whole pixels;
        // not the curve's top, 35 pt, or its control point, 150 pt.
        let arch = letter(vec![
            OutlineCommand::MoveTo([0, 0]),
            OutlineCommand::QuadTo([50, 2_300], [100, 0]),
            OutlineCommand::Close,
        ]);
        let items = filled(&arch, frame(), em_fill(0));
        assert_eq!(
            in_hundredths(aligned_extents(&items, frame(), 0)),
            [0, 7_350, 0, 0]
        );
    }

    /// The extents of `edges` in hundredths of a point: left, top, right and bottom.
    fn in_hundredths(edges: Edges<Length>) -> [i64; 4] {
        [edges.left, edges.top, edges.right, edges.bottom].map(|side| side.units() / 254)
    }

    #[test]
    fn grows_the_letters_box_to_whole_pixels_from_the_corner_of_the_box() {
        // A bar 1,101 units tall reaches 30.1 pt above the box, whose top lies 200 pt down
        // the page, and 41 whole pixels of 0.75 pt counted from that top: 30.75 pt. Pixels
        // counted from the page's top would end 30.5 pt above it.
        let extents = |reach: i32| {
            let bar = letter(vec![
                OutlineCommand::MoveTo([0, 0]),
                OutlineCommand::LineTo([0, reach]),
                OutlineCommand::LineTo([10, reach]),
                OutlineCommand::Close,
            ]);
            let items = filled(&bar, frame(), em_fill(0));
            in_hundredths(aligned_extents(&items, frame(), 0))
        };
        assert_eq!(extents(1_101), [0, 3_075, 0, 0]);
        // A bar that ends on a whole pixel keeps its place.
        assert_eq!(extents(1_100), [0, 3_000, 0, 0]);
        // Letters inside the box leave it as it is.
        assert_eq!(extents(700), [0, 0, 0, 0]);
    }

    #[test]
    fn swaps_the_box_from_the_nearest_odd_quarter_turn() {
        // Turned by a quarter turn, the 400 by 100 pt box aligns as 100 by 400 pt about its
        // center, and the letters lie inside that.
        let items = filled(&[squares(2)], frame(), em_fill(QUARTER_TURN));
        let extents = aligned_extents(&items, frame(), QUARTER_TURN);
        assert_eq!(in_points(extents), [-150, 150, -150, 150]);
        let degrees = |degrees: i64| swaps_sides(degrees * QUARTER_TURN / 90);
        assert_eq!(
            [44, 45, 134, 135, 224, 225, 314, 315, -45, -46].map(degrees),
            [
                false, true, true, false, false, true, true, false, false, true
            ]
        );
    }

    #[test]
    fn unfit_rail_places_em_block_at_font_size_aligned_on_single_rail() {
        let mid_rail = TextPathRails::new(
            [[0, 10_800], [21_600, 10_800]],
            [[0, 10_800], [21_600, 10_800]],
            [21_600, 21_600],
        );
        let box_at = |align: TextPathAlign| {
            let fill = Fill {
                fit: TextPathFit::Em,
                align,
                rails: mid_rail,
                rotation: 0,
                font_size: Length::from_points(20),
            };
            let pts: Vec<(i64, i64)> = points(&filled(&[squares(2)], frame(), fill))
                .into_iter()
                .flatten()
                .collect();
            let (xs, ys): (Vec<_>, Vec<_>) = pts.into_iter().unzip();
            [
                *xs.iter().min().unwrap(),
                *ys.iter().min().unwrap(),
                *xs.iter().max().unwrap(),
                *ys.iter().max().unwrap(),
            ]
        };
        // Frame x=[100,500], y=[200,300] (rail y=250). At 20pt/1000upm (0.02pt/u),
        // total advance 400u = 8pt (ink 300u = 6pt), baseline = 250 + 6 = 256pt.
        assert_eq!(
            box_at(TextPathAlign::Center),
            [29_600, 25_400, 30_200, 25_600]
        );
        assert_eq!(
            box_at(TextPathAlign::Left),
            [10_000, 25_400, 10_600, 25_600]
        );
        assert_eq!(
            box_at(TextPathAlign::Right),
            [49_200, 25_400, 49_800, 25_600]
        );
    }
}
