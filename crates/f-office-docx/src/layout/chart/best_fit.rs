//! The place of a flat pie's data label at the best fit, a pie's default position. Inside the
//! slice, the label's text counts as the box of each of its lines ([`FitText`]), so that a narrow
//! line leaves room beside it; a label of one line is the box of its text. A label whose text fits
//! its slice stands inside it, at the hung place: the text hangs from its hanging point on the
//! bisector, and that point stands its distance to the farthest corner of the line that reaches
//! farthest out along the bisector and [`CHART_PIE_BEST_FIT_CORNER_GAP`] inside the circle. In a
//! slice of half a turn or more, the hanging point is the point on the bisector nearest the
//! circle's center of the line that reaches nearest the center: its corner, or the middle of its
//! side on a bisector that points straight up, down, left or right. In a narrower slice, the text
//! stands across at equal clearance from the slice's two edges, each from the line nearest it, and
//! the hanging point is the slice's tip moved out along the bisector until the edges touch the
//! lines. A label whose hanging point there would not lie beyond the circle's center stands outside the
//! circle, with the corner of its box nearest the circle's center on the bisector,
//! [`CHART_PIE_BEST_FIT_OUTSIDE_GAP`] beyond the circle; near the top and the bottom the box
//! stands centered above or below that point instead, and near the sides with the middle of its
//! near side at it, where such a box leaves the circle clear. [`on_frame_pixels`] then puts the
//! top left corner of the same box on lines of the face's win line on whole pixels counted from the
//! chart's frame.
use f_office_paint::Point;
use f_office_units::fixed::{self, ONE, UNIT};
use f_office_units::scale::{PERCENT, QUARTER_TURN, THOUSANDTHS};
use f_office_units::{Edges, Length};

use crate::params::{
    CHART_PIE_3D_BEST_FIT_STEPS, CHART_PIE_BEST_FIT_CORNER_GAP, CHART_PIE_BEST_FIT_OUTSIDE_GAP,
    CHART_PIE_BEST_FIT_PIXELS_PER_INCH, CHART_PIE_INNER_END_GAP,
};

/// A direction on the page: its cosine and sine, in units of 2^-62, of an angle clockwise from
/// the right, with the y axis pointing down.
#[derive(Clone, Copy)]
struct Direction {
    x: i128,
    y: i128,
}

impl Direction {
    /// The direction at `angle`, in 60,000ths of a degree clockwise from the right.
    fn at(angle: i64) -> Self {
        let [sin, cos] = fixed::sin_cos(i128::from(angle) * ONE);
        Self { x: cos, y: sin }
    }
}

/// A place relative to the circle's center, in units of [`Length`].
#[derive(Clone, Copy, Debug)]
struct Offset {
    x: i128,
    y: i128,
}

impl Offset {
    /// The place `length` from the circle's center along `direction`.
    fn along(direction: Direction, length: i128) -> Self {
        Self {
            x: fixed::product(length, direction.x),
            y: fixed::product(length, direction.y),
        }
    }

    /// This place moved by `x` across and `y` down.
    const fn moved(self, x: i128, y: i128) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
        }
    }

    /// How far this place lies from the circle's center along `direction`.
    fn along_direction(self, direction: Direction) -> i128 {
        fixed::product(self.x, direction.x) + fixed::product(self.y, direction.y)
    }
}

/// The text of a pie's data label at the best fit: its width and height, and the box of each of
/// its lines that holds text, from the text's top left corner. An upright label's line boxes are
/// each a win line tall, a single line apart, from the left side to the right side of the line's
/// text; a turned label's text is one box.
pub(super) struct FitText {
    /// The text's width and height.
    pub(super) size: (Length, Length),
    /// The box of each line that holds text.
    pub(super) lines: Vec<Edges<Length>>,
}

/// The text of a label in units of [`Length`]: half its whole box, and the center of each line's
/// box from the text's center with half that box; the whole box alone for text without lines.
struct Text {
    whole: HalfBox,
    lines: Vec<(Offset, HalfBox)>,
}

impl Text {
    /// The text of `fit`.
    fn of(fit: &FitText) -> Self {
        let width = i128::from(fit.size.0.units());
        let height = i128::from(fit.size.1.units());
        let whole = HalfBox {
            across: fixed::rounded(width, 2),
            down: fixed::rounded(height, 2),
        };
        let mut lines: Vec<(Offset, HalfBox)> = fit
            .lines
            .iter()
            .map(|line| {
                let [left, top, right, bottom] = [line.left, line.top, line.right, line.bottom]
                    .map(|side| i128::from(side.units()));
                (
                    Offset {
                        x: fixed::rounded(left + right - width, 2),
                        y: fixed::rounded(top + bottom - height, 2),
                    },
                    HalfBox {
                        across: fixed::rounded(right - left, 2),
                        down: fixed::rounded(bottom - top, 2),
                    },
                )
            })
            .collect();
        if lines.is_empty() {
            lines.push((Offset { x: 0, y: 0 }, whole));
        }
        Self { whole, lines }
    }

    /// How far the text reaches from its center against `normal`: the most that a line's box
    /// reaches beyond its center less that center's distance along `normal`.
    fn reach(&self, normal: Direction) -> i128 {
        self.lines
            .iter()
            .map(|&(center, line)| line.reach(normal) - center.along_direction(normal))
            .max()
            .unwrap_or(0)
    }
}

/// Half the width and half the height of a label's text box, in units of [`Length`].
#[derive(Clone, Copy)]
struct HalfBox {
    across: i128,
    down: i128,
}

impl HalfBox {
    /// How far the box reaches from its center along `normal`.
    fn reach(self, normal: Direction) -> i128 {
        fixed::product(self.across, normal.x.abs()) + fixed::product(self.down, normal.y.abs())
    }

    /// Whether the box around `center` leaves the circle of `radius` clear.
    const fn beyond(self, center: Offset, radius: i128) -> bool {
        let x = nearest(center.x, self.across);
        let y = nearest(center.y, self.down);
        x * x + y * y >= radius * radius
    }
}

/// The coordinate nearest 0 of the span of half length `half` around `middle`.
const fn nearest(middle: i128, half: i128) -> i128 {
    if middle - half > 0 {
        middle - half
    } else if middle + half < 0 {
        middle + half
    } else {
        0
    }
}

/// The slice of a label: the directions of its bisector, of the clockwise side across it and
/// of its two edges' normals into the slice, half its swing, and the circle's radius.
struct Slice {
    out: Direction,
    side: Direction,
    edges: [Direction; 2],
    half_swing: i64,
    radius: i128,
}

impl Slice {
    /// The slice whose bisector lies at `bisector` and whose swing is `swing`, in 60,000ths of a
    /// degree, in a circle of `radius`.
    fn of(bisector: i64, swing: i64, radius: Length) -> Self {
        let half_swing = swing / 2;
        Self {
            out: Direction::at(bisector),
            side: Direction::at(bisector + QUARTER_TURN),
            edges: [
                Direction::at(bisector - half_swing + QUARTER_TURN),
                Direction::at(bisector + half_swing - QUARTER_TURN),
            ],
            half_swing,
            radius: i128::from(radius.units()),
        }
    }

    /// The offset across the bisector, toward the clockwise side, at which `text` stands at
    /// equal clearance from the two edges, in a slice of less than half a turn whose half swing
    /// has the cosine `cos`, above 0.
    fn across(&self, text: &Text, cos: i128) -> i128 {
        let [first, second] = self.edges.map(|edge| text.reach(edge));
        fixed::rounded((first - second) * UNIT, 2 * cos)
    }

    /// The place inside the slice of a label of `text`, or `None` where its lines there would
    /// cross an edge of the slice: the hung place, from the point on the bisector nearest the
    /// circle's center in a slice of half a turn or more, else from the slice's tip.
    fn inside(&self, text: &Text) -> Option<Offset> {
        let half = Direction::at(self.half_swing);
        let anchor = if half.x <= 0 {
            self.nearest(text)
        } else {
            self.tip(text, half)
        };
        self.hung(text, anchor)
    }

    /// The point of `text` on the bisector nearest the circle's center, from the text's center:
    /// the corner of the near line, or the middle of its side where the bisector points straight
    /// up, down, left or right. Near lines that reach equally near give the middle of their
    /// points.
    fn nearest(&self, text: &Text) -> Offset {
        let nearest: Vec<Offset> = self
            .near_lines(text)
            .into_iter()
            .map(|(center, line)| self.near_point(center, line))
            .collect();
        let count = i128::try_from(nearest.len()).unwrap_or(1);
        Offset {
            x: fixed::rounded(nearest.iter().map(|point| point.x).sum(), count),
            y: fixed::rounded(nearest.iter().map(|point| point.y).sum(), count),
        }
    }

    /// The near lines of `text`: the line boxes whose point nearest the circle's center along
    /// the bisector reaches nearest the center, more than one where they reach equally near.
    fn near_lines(&self, text: &Text) -> Vec<(Offset, HalfBox)> {
        let along = |&(center, line): &(Offset, HalfBox)| {
            self.near_point(center, line).along_direction(self.out)
        };
        let least = text.lines.iter().map(along).min().unwrap_or(0);
        text.lines
            .iter()
            .copied()
            .filter(|line| along(line) == least)
            .collect()
    }

    /// The point of the line box `line` around `center` nearest the circle's center along the
    /// bisector: its corner, or the middle of its side where the bisector points straight up,
    /// down, left or right.
    fn near_point(&self, center: Offset, line: HalfBox) -> Offset {
        center.moved(
            -self.out.x.signum() * line.across,
            -self.out.y.signum() * line.down,
        )
    }

    /// The slice's tip moved out along the bisector until its two edges touch the lines of `text`,
    /// from the text's center, in a slice whose half swing has the cosine and sine `half`, the
    /// cosine above 0. The text stands across at equal clearance from the edges
    /// ([`Self::across`]), and the tip lies behind its center along the bisector by the text's
    /// reach against the first edge's normal less the offset across times the cosine, over the
    /// sine.
    fn tip(&self, text: &Text, half: Direction) -> Offset {
        let across = self.across(text, half.x);
        let reach = text.reach(self.edges[0]);
        let back = fixed::rounded((reach - fixed::product(across, half.x)) * UNIT, half.y);
        Offset::along(self.out, -back).moved(
            -fixed::product(across, self.side.x),
            -fixed::product(across, self.side.y),
        )
    }

    /// The hung place of a label of `text` whose hanging point on the bisector lies at `anchor`
    /// from the text's center: that point stands its distance to the farthest corner of the line
    /// box that reaches farthest out along the bisector, or of the farthest of the lines that
    /// reach equally far, and [`CHART_PIE_BEST_FIT_CORNER_GAP`] inside the circle. Where a corner
    /// of a near line then stands farther from the circle's center than that, the farthest corner
    /// of that near line counts too. `None` where that point would not lie beyond the circle's
    /// center.
    fn hung(&self, text: &Text, anchor: Offset) -> Option<Offset> {
        let out = |&(center, line): &(Offset, HalfBox)| {
            center.along_direction(self.out) + line.reach(self.out)
        };
        let most = text.lines.iter().map(out).max()?;
        let leading: Vec<(Offset, HalfBox)> = text
            .lines
            .iter()
            .copied()
            .filter(|line| out(line) == most)
            .collect();
        let place = self.hung_from(&leading, anchor)?;
        let room = self.radius - i128::from(CHART_PIE_BEST_FIT_CORNER_GAP.units());
        let beyond: Vec<(Offset, HalfBox)> = self
            .near_lines(text)
            .into_iter()
            .filter(|&(center, line)| {
                let x = (place.x + center.x).abs() + line.across;
                let y = (place.y + center.y).abs() + line.down;
                x * x + y * y > room * room
            })
            .collect();
        if beyond.is_empty() {
            return Some(place);
        }
        self.hung_from(&[leading, beyond].concat(), anchor)
    }

    /// The hung place whose hanging point at `anchor` stands its distance to the farthest corner
    /// of `lines` and [`CHART_PIE_BEST_FIT_CORNER_GAP`] inside the circle, or `None` where that
    /// point would not lie beyond the circle's center.
    fn hung_from(&self, lines: &[(Offset, HalfBox)], anchor: Offset) -> Option<Offset> {
        let mut farthest = 0;
        for &(center, half) in lines {
            let wide = half.across + (center.x - anchor.x).abs();
            let tall = half.down + (center.y - anchor.y).abs();
            let square = u128::try_from(wide * wide + tall * tall).ok()?;
            farthest = farthest.max(fixed::root(square));
        }
        let reach = self.radius - farthest - i128::from(CHART_PIE_BEST_FIT_CORNER_GAP.units());
        (reach > 0).then(|| Offset::along(self.out, reach).moved(-anchor.x, -anchor.y))
    }

    /// The place outside the circle of a label of `text`: its box beside the point
    /// [`CHART_PIE_BEST_FIT_OUTSIDE_GAP`] beyond the circle on the bisector, centered above or
    /// below it, else with the middle of its near side at it, where that box leaves the circle
    /// clear, else with its corner nearest the circle's center at it.
    fn outside(&self, text: HalfBox) -> Offset {
        let gap = i128::from(CHART_PIE_BEST_FIT_OUTSIDE_GAP.units());
        let point = Offset::along(self.out, self.radius + gap);
        let (across, down) = (
            self.out.x.signum() * text.across,
            self.out.y.signum() * text.down,
        );
        let above = point.moved(0, down);
        let beside = point.moved(across, 0);
        if down != 0 && text.beyond(above, self.radius) {
            above
        } else if across != 0 && text.beyond(beside, self.radius) {
            beside
        } else {
            point.moved(across, down)
        }
    }
}

/// Whether a pie best-fit label fits inside its slice or falls back outside the pie, together
/// with the center of its text (without insets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BestFitPlace {
    Inside(Point),
    Outside(Point),
}

impl BestFitPlace {
    /// The text center, whether inside the slice or outside the pie.
    pub(super) const fn point(self) -> Point {
        match self {
            Self::Inside(point) | Self::Outside(point) => point,
        }
    }
}

/// The center of the text `text` (without insets) of a pie's data label at the best fit, on the
/// slice whose bisector lies at `bisector` and whose swing is `swing` (both in 60,000ths of a
/// degree clockwise from the right) in the circle around `center` of `radius`: inside the slice
/// where its lines fit it, else outside the circle by the box of the whole text. `None` when a
/// place leaves the range of a length.
pub(super) fn best_fit(
    (center, radius): (Point, Length),
    (bisector, swing): (i64, i64),
    text: &FitText,
) -> Option<Point> {
    best_fit_classified((center, radius), (bisector, swing), text).map(BestFitPlace::point)
}

/// Like [`best_fit`], also reporting whether `text` fit inside the slice or fell back outside.
pub(super) fn best_fit_classified(
    (center, radius): (Point, Length),
    (bisector, swing): (i64, i64),
    text: &FitText,
) -> Option<BestFitPlace> {
    let text = Text::of(text);
    let slice = Slice::of(bisector, swing, radius);
    let to_point = |place: Offset| {
        Some(Point {
            x: center.x + Length::from_units(i64::try_from(place.x).ok()?),
            y: center.y + Length::from_units(i64::try_from(place.y).ok()?),
        })
    };
    if let Some(place) = slice.inside(&text) {
        Some(BestFitPlace::Inside(to_point(place)?))
    } else {
        Some(BestFitPlace::Outside(to_point(slice.outside(text.whole))?))
    }
}

/// Unit radius on a 3-D pie's top face, in fixed-point parts (`10^6`).
const TOP_UNIT: i128 = (THOUSANDTHS as i128) * (THOUSANDTHS as i128);

/// Projective homography mapping a 3-D pie's top-face plane `(u, v)` (in [`TOP_UNIT`] slice-radius
/// parts, `u` right, `v` toward the viewer) onto page EMU coordinates `(px, py)`:
/// `px = cx + fx * u / (1 - k * v)`, `py = cy + fy * v / (1 - k * v)`.
#[derive(Clone, Copy)]
pub(super) struct TopPlane {
    cx: i128,
    cy: i128,
    fx: i128,
    fy: i128,
    k: i128,
}

impl TopPlane {
    /// Recovers the top-face homography from four projected unexploded top-face points: center
    /// `(0, 0)`, right `(1, 0)`, front `(0, 1)`, and back `(0, -1)`. Returns `None` when the
    /// projected top face has zero horizontal or vertical span.
    pub(super) fn from_cardinals(
        center: Point,
        right: Point,
        front: Point,
        back: Point,
    ) -> Option<Self> {
        let cx = i128::from(center.x.units());
        let cy = i128::from(center.y.units());
        let fx = i128::from(right.x.units()) - cx;
        let df = i128::from(front.y.units()) - cy;
        let db = cy - i128::from(back.y.units());
        if fx <= 0 || df <= 0 || db <= 0 {
            return None;
        }
        let sum = df + db;
        let k = fixed::rounded((df - db) * TOP_UNIT, sum);
        let fy = fixed::rounded(2 * df * db, sum);
        (fy > 0).then_some(Self { cx, cy, fx, fy, k })
    }

    /// Projects top-face `(u, v)` (in [`TOP_UNIT`] parts) into page EMU `(px, py)`.
    fn project(self, u: i128, v: i128) -> Option<Offset> {
        let denom = TOP_UNIT - fixed::rounded(self.k * v, TOP_UNIT);
        if denom <= 0 {
            return None;
        }
        Some(Offset {
            x: self.cx + fixed::rounded(self.fx * u, denom),
            y: self.cy + fixed::rounded(self.fy * v, denom),
        })
    }

    /// Projects top-face `(u, v)` into a page [`Point`].
    fn project_point(self, u: i128, v: i128) -> Option<Point> {
        let pt = self.project(u, v)?;
        Some(Point {
            x: Length::from_units(i64::try_from(pt.x).ok()?),
            y: Length::from_units(i64::try_from(pt.y).ok()?),
        })
    }

    /// Unprojects page EMU `(px, py)` onto top-face `(u, v)` in [`TOP_UNIT`] parts.
    fn unproject(self, px: i128, py: i128) -> Option<Offset> {
        let dy = py - self.cy;
        let v_denom = self.fy * TOP_UNIT + self.k * dy;
        if v_denom <= 0 {
            return None;
        }
        let v = fixed::rounded(dy * TOP_UNIT * TOP_UNIT, v_denom);
        let numer = (px - self.cx) * (TOP_UNIT - fixed::rounded(self.k * v, TOP_UNIT));
        let u = fixed::rounded(numer, self.fx);
        Some(Offset { x: u, y: v })
    }
}

/// Computes the 3-D top-face anchor offset from the label center for a slice with bisector
/// direction `out`, perpendicular `side`, inward edge normals `edges`, and half-swing `half`.
fn anchor_3d(
    plane: TopPlane,
    (screen, exp, qc): (Offset, Offset, Offset),
    (out, side, edges, half): (Direction, Direction, [Direction; 2], Direction),
    (text, dqs): (&Text, &[Offset]),
) -> Option<Offset> {
    if half.x <= 0 {
        let near_pt = |center: Offset, line: HalfBox| {
            center.moved(-out.x.signum() * line.across, -out.y.signum() * line.down)
        };
        let least = text
            .lines
            .iter()
            .map(|&(center, line)| near_pt(center, line).along_direction(out))
            .min()
            .unwrap_or(0);
        let (mut sum_x, mut sum_y, mut count) = (0_i128, 0_i128, 0_i128);
        for &(center, line) in &text.lines {
            let pt = near_pt(center, line);
            if pt.along_direction(out) == least {
                sum_x += pt.x;
                sum_y += pt.y;
                count += 1;
            }
        }
        let count = count.max(1);
        let near_x = screen.x + fixed::rounded(sum_x, count);
        let near_y = screen.y + fixed::rounded(sum_y, count);
        let pt = plane.unproject(near_x, near_y)?;
        return Some(Offset {
            x: pt.x - exp.x - qc.x,
            y: pt.y - exp.y - qc.y,
        });
    }
    let reach = |normal: Direction| {
        dqs.iter()
            .map(|dq| -dq.along_direction(normal))
            .max()
            .unwrap_or(0)
    };
    let (r1, r2) = (reach(edges[0]), reach(edges[1]));
    let across = fixed::rounded((r1 - r2) * UNIT, 2 * half.x);
    let back = fixed::rounded((r1 - fixed::product(across, half.x)) * UNIT, half.y);
    Some(Offset::along(out, -back).moved(
        -fixed::product(across, side.x),
        -fixed::product(across, side.y),
    ))
}

/// Solves for the maximum reach along `out` so that every corner `dq` (shifted by `-anchor`) stays
/// inside the circle of radius `r_eff`, or `None` when no positive reach exists.
fn max_reach_in_circle(
    out: Direction,
    anchor: Offset,
    dqs: &[Offset],
    r_eff: i128,
) -> Option<i128> {
    let r2 = r_eff * r_eff;
    let mut reach = i128::MAX;
    for &dq in dqs {
        let wx = dq.x - anchor.x;
        let wy = dq.y - anchor.y;
        let proj = fixed::product(wx, out.x) + fixed::product(wy, out.y);
        let perp2 = wx * wx + wy * wy - proj * proj;
        if perp2 >= r2 {
            return None;
        }
        let rem = u128::try_from(r2 - perp2).ok()?;
        let root = fixed::root(rem);
        reach = reach.min(-proj + root);
    }
    (reach > 0 && reach < i128::MAX).then_some(reach)
}

/// Solves inside-slice best-fit placement on the 3-D pie's top face by iterating the unprojected
/// screen-space per-line box corners against the slice edges and the inner rim
/// `1 - CHART_PIE_INNER_END_GAP`.
fn inside_3d(
    plane: TopPlane,
    (bisector, swing): (i64, i64),
    exp: Offset,
    text: &Text,
) -> Option<Point> {
    let half_swing = swing / 2;
    let out = Direction::at(bisector);
    let side = Direction::at(bisector + QUARTER_TURN);
    let edges = [
        Direction::at(bisector - half_swing + QUARTER_TURN),
        Direction::at(bisector + half_swing - QUARTER_TURN),
    ];
    let half = Direction::at(half_swing);
    let (gap_num, gap_den) = CHART_PIE_INNER_END_GAP;
    let r_eff = TOP_UNIT - fixed::rounded(i128::from(gap_num) * TOP_UNIT, i128::from(gap_den));
    let mut qc = Offset::along(out, fixed::rounded(r_eff, 2));
    let mut corners = Vec::new();
    for &(center, line) in &text.lines {
        corners.extend([
            (center.x - line.across, center.y - line.down),
            (center.x + line.across, center.y - line.down),
            (center.x - line.across, center.y + line.down),
            (center.x + line.across, center.y + line.down),
        ]);
    }
    let mut dqs = Vec::with_capacity(corners.len());
    for _ in 0..CHART_PIE_3D_BEST_FIT_STEPS {
        let screen = plane.project(qc.x + exp.x, qc.y + exp.y)?;
        dqs.clear();
        for &(dx, dy) in &corners {
            let pt = plane.unproject(screen.x + dx, screen.y + dy)?;
            dqs.push(Offset {
                x: pt.x - exp.x - qc.x,
                y: pt.y - exp.y - qc.y,
            });
        }
        let anchor = anchor_3d(
            plane,
            (screen, exp, qc),
            (out, side, edges, half),
            (text, &dqs),
        )?;
        let reach = max_reach_in_circle(out, anchor, &dqs, r_eff)?;
        let next = Offset::along(out, reach).moved(-anchor.x, -anchor.y);
        let converged = (next.x - qc.x).abs() <= 1 && (next.y - qc.y).abs() <= 1;
        qc = next;
        if converged {
            break;
        }
    }
    plane.project_point(qc.x + exp.x, qc.y + exp.y)
}

/// Places a 3-D pie best-fit label outside the outer silhouette rim `silhouette`, stepping
/// [`CHART_PIE_BEST_FIT_OUTSIDE_GAP`] outward along the projected bisector ray and choosing
/// centered above/below, centered beside, or corner placement by testing clearance against the
/// top-face circle.
fn outside_3d(
    plane: TopPlane,
    bisector: i64,
    exp: Offset,
    silhouette: Point,
    whole: HalfBox,
) -> Option<Point> {
    let out = Direction::at(bisector);
    let center = plane.project(exp.x, exp.y)?;
    let rim = plane.project(
        fixed::product(TOP_UNIT, out.x) + exp.x,
        fixed::product(TOP_UNIT, out.y) + exp.y,
    )?;
    let (dx, dy) = (rim.x - center.x, rim.y - center.y);
    let len = fixed::root(u128::try_from(dx * dx + dy * dy).ok()?);
    if len <= 0 {
        return None;
    }
    let gap = i128::from(CHART_PIE_BEST_FIT_OUTSIDE_GAP.units());
    let (gx, gy) = (fixed::rounded(gap * dx, len), fixed::rounded(gap * dy, len));
    let pt_x = i128::from(silhouette.x.units()) + gx;
    let pt_y = i128::from(silhouette.y.units()) + gy;
    let (sx, sy) = (dx.signum(), dy.signum());
    let hx3 = fixed::rounded(whole.across * TOP_UNIT, plane.fx);
    let hy3 = fixed::rounded(whole.down * TOP_UNIT, plane.fy);
    let px3 = fixed::product(TOP_UNIT, out.x) + fixed::rounded(gx * TOP_UNIT, plane.fx);
    let py3 = fixed::product(TOP_UNIT, out.y) + fixed::rounded(gy * TOP_UNIT, plane.fy);
    let box3 = HalfBox {
        across: hx3,
        down: hy3,
    };
    let (cx, cy) = if sy != 0
        && box3.beyond(
            Offset {
                x: px3,
                y: py3 + sy * hy3,
            },
            TOP_UNIT,
        ) {
        (pt_x, pt_y + sy * whole.down)
    } else if sx != 0
        && box3.beyond(
            Offset {
                x: px3 + sx * hx3,
                y: py3,
            },
            TOP_UNIT,
        )
    {
        (pt_x + sx * whole.across, pt_y)
    } else {
        (pt_x + sx * whole.across, pt_y + sy * whole.down)
    };
    Some(Point {
        x: Length::from_units(i64::try_from(cx).ok()?),
        y: Length::from_units(i64::try_from(cy).ok()?),
    })
}

/// The center of the text `text` (without insets) of a 3-D pie's data label at the best fit, on
/// the slice whose bisector lies at `bisector`, swing is `swing`, pull-out is `explosion` percent,
/// and outer silhouette rim point is `silhouette`: inside the slice's top face when its unprojected
/// lines fit inside the slice edges and inner rim, else outside `silhouette` by the whole text box.
pub(super) fn best_fit_3d_classified(
    plane: TopPlane,
    (bisector, swing): (i64, i64),
    (explosion, silhouette): (u32, Point),
    text: &FitText,
) -> Option<BestFitPlace> {
    let text = Text::of(text);
    let out = Direction::at(bisector);
    let exp = Offset::along(
        out,
        fixed::rounded(i128::from(explosion) * TOP_UNIT, i128::from(PERCENT)),
    );
    if let Some(point) = inside_3d(plane, (bisector, swing), exp, &text) {
        Some(BestFitPlace::Inside(point))
    } else {
        Some(BestFitPlace::Outside(outside_3d(
            plane, bisector, exp, silhouette, text.whole,
        )?))
    }
}

/// The top left corner `corner` of a best-fit label's text box, moved onto whole pixels of
/// [`CHART_PIE_BEST_FIT_PIXELS_PER_INCH`] counted from the top left corner of the chart's `frame`.
/// Across, it goes to the pixel at or to the left of it. Down, its height above the frame's
/// bottom goes down to whole pixels, and it stands the frame's height, cut to whole pixels, less
/// that height below the frame's top; in a frame of whole pixels, that is the pixel at or below
/// it. `None` when a place leaves the range of a length.
pub(super) fn on_frame_pixels(corner: Point, frame: Edges<Length>) -> Option<Point> {
    let pixel = Length::UNITS_PER_INCH / CHART_PIE_BEST_FIT_PIXELS_PER_INCH;
    let left = corner.x.checked_sub(frame.left)?;
    let height = frame.bottom.checked_sub(frame.top)?;
    let above = frame.bottom.checked_sub(corner.y)?;
    let down = height
        .down_to_whole(pixel)
        .checked_sub(above.down_to_whole(pixel))?;
    Some(Point {
        x: frame.left.checked_add(left.down_to_whole(pixel))?,
        y: frame.top.checked_add(down)?,
    })
}

#[cfg(test)]
mod tests {
    use f_office_paint::Point;
    use f_office_units::scale::DEGREE;
    use f_office_units::{Edges, Length};

    use super::{
        BestFitPlace, FitText, TopPlane, best_fit, best_fit_3d_classified, on_frame_pixels,
    };

    /// A length of `hundredths` of a point.
    fn points(hundredths: i64) -> Length {
        Length::from_units(hundredths * Length::UNITS_PER_POINT / 100)
    }

    /// The center, in hundredths of a point, of a label of `text` (its width and height in
    /// hundredths of a point) on the slice of a circle of 137.75 pt around the origin whose
    /// bisector lies at `bisector` degrees clockwise from the right and whose swing is `swing`
    /// degrees.
    fn place(bisector: i64, swing: i64, (width, height): (i64, i64)) -> (i64, i64) {
        place_lines(bisector, swing, &[width], height)
    }

    /// The center, in hundredths of a point, of a label whose lines are `widths` wide, each
    /// `line` tall and a line apart, centered on each other, on the slice of [`place`].
    fn place_lines(bisector: i64, swing: i64, widths: &[i64], line: i64) -> (i64, i64) {
        let origin = Point {
            x: Length::ZERO,
            y: Length::ZERO,
        };
        let width = widths.iter().copied().max().unwrap_or(0);
        let count = i64::try_from(widths.len()).unwrap_or(0);
        let text = FitText {
            size: (points(width), points(line * count)),
            lines: (0..)
                .zip(widths)
                .map(|(idx, &own)| Edges {
                    left: points((width - own) / 2),
                    top: points(line * idx),
                    right: points(i64::midpoint(width, own)),
                    bottom: points(line * (idx + 1)),
                })
                .collect(),
        };
        let center = best_fit(
            (origin, points(13_775)),
            (bisector * DEGREE, swing * DEGREE),
            &text,
        )
        .unwrap_or(origin);
        let hundredths = |length: Length| length.units() * 100 / Length::UNITS_PER_POINT;
        (hundredths(center.x), hundredths(center.y))
    }

    /// Whether `found` lies within a hundredth of a point of `expected`.
    fn near(found: (i64, i64), expected: (i64, i64)) -> bool {
        (found.0 - expected.0).abs() <= 1 && (found.1 - expected.1).abs() <= 1
    }

    #[test]
    fn a_label_in_a_narrower_slice_stands_across_at_equal_clearance_and_hangs_from_the_tip() {
        // The bare text box stands across at equal clearance from the two edges; in a quarter
        // turn whose bisector lies at 45 degrees, its offset across is half the box's width less
        // its height. Along the bisector, it hangs from the slice's tip moved out until the edges
        // touch it.
        let short = (1_515, 1_216);
        let wide = (3_530, 1_216);
        assert!(
            near(place(-45, 90, short), (8_859, -8_710)),
            "{:?}",
            place(-45, 90, short)
        );
        assert!(
            near(place(-70, 30, short), (4_213, -11_821)),
            "{:?}",
            place(-70, 30, short)
        );
        assert!(
            near(place(-20, 60, wide), (10_976, -3_480)),
            "{:?}",
            place(-20, 60, wide)
        );
    }

    #[test]
    fn a_label_of_two_lines_stands_at_equal_clearance_by_the_box_of_each_line() {
        // A line 7.1 pt wide over a line 19 pt wide, each 13.43 pt tall, on a bisector that points
        // right. In a slice of 100 degrees the clearance from the upper edge comes from the upper
        // line's corner and from the lower edge from the lower line's corner, so the text rises
        // by (19 - 7.1) / 2 times the sine of 50 degrees plus 13.43 times its cosine, less
        // 2 x 13.43 times the cosine, over twice the cosine: 3.55 pt. The edges touch both corners
        // from the tip 17.81 pt behind the text's center, and the lower line's far corner stands
        // 29.04 pt from the tip, so the center stands 137.75 - 3.75 - 29.04 + 17.81 = 122.77 pt
        // out. A box of both lines would stand centered at 122.66 pt.
        let found = place_lines(0, 100, &[710, 1_900], 1_343);
        assert!(near(found, (12_277, -355)), "{found:?}");
        // In a slice of 150 degrees both clearances come from the wider line, which stands
        // centered on the bisector, half a line below the text's center.
        let found = place_lines(0, 150, &[710, 1_900], 1_343);
        assert!(near((0, found.1), (0, -672)), "{found:?}");
    }

    #[test]
    fn a_label_of_two_lines_hangs_from_the_line_nearest_the_center_and_the_line_farthest_out() {
        // On a bisector that points right in a slice of 220 degrees, the wider lower line reaches
        // nearest the center: the middle of its left side stands on the bisector, and its far
        // corners, 19 by 6.72 pt from that point, reach farthest out. The point stands 137.75 -
        // 3.75 - 20.15 = 113.85 pt out, and the text's center 9.5 pt beyond it and half a line
        // up.
        let found = place_lines(0, 220, &[710, 1_900], 1_343);
        assert!(near(found, (12_335, -672)), "{found:?}");
        // On a bisector that points up, the narrow upper line reaches farthest out: its corners
        // stand 3.55 by 26.86 pt from the middle of the lower line's bottom, 27.09 pt, where the
        // box of both lines would reach 28.49 pt.
        let found = place_lines(-90, 220, &[710, 1_900], 1_343);
        assert!(near(found, (0, -12_034)), "{found:?}");
    }

    #[test]
    fn a_label_of_two_lines_hangs_by_the_near_lines_corner_when_that_corner_pokes_out() {
        // On a bisector that points down and right in a slice of 220 degrees, a line 42.6 pt wide
        // over a line 19.01 pt wide, each 13.43 pt tall: the upper line holds the hanging point,
        // its top left corner, and the lower line reaches farthest out along the bisector. Hung
        // by the lower line's far corner, 40.87 pt from that point, the upper line's far corner
        // would stand 134.34 pt from the center, beyond the 134 pt of the circle less the gap,
        // so the label hangs by the upper line's far corner, 44.67 pt from the point.
        let found = place_lines(45, 220, &[4_260, 1_901], 1_343);
        assert!(near(found, (8_447, 7_660)), "{found:?}");
        // A line 33 pt wide over a line 16.5 pt wide, each 11 pt tall: at the lower line's place
        // the upper line's far corner stands 132.91 pt from the center, inside the circle less
        // the gap, and the label keeps that place.
        let found = place_lines(45, 220, &[3_300, 1_650], 1_100);
        assert!(near(found, (8_784, 8_234)), "{found:?}");
    }

    #[test]
    fn a_centered_label_hangs_from_the_tip_at_its_distance_to_the_far_corners() {
        // A box of 35.3 by 12.16 pt centered on an upright bisector of a slice of 130 degrees:
        // the edges touch its lower corners from the tip 8.23 pt below its lower side and 26.97 pt
        // from its upper corners, so the tip stands 137.75 - 26.97 - 3.75 = 107.03 pt out and
        // the box's center 121.34 pt.
        let found = place(-90, 130, (3_530, 1_216));
        assert!(near(found, (0, -12_134)), "{found:?}");
    }

    #[test]
    fn a_label_in_a_wide_slice_hangs_from_its_near_corner() {
        // A box of 10 by 11 pt has a diagonal of 14.87 pt, so its near corner stands
        // 137.75 - 14.87 - 3.75 = 119.13 pt out on the bisector, and the box lies beyond it.
        let box_size = (1_000, 1_100);
        let down_right = place(45, 220, box_size);
        let up_left = place(200, 200, box_size);
        assert!(
            near(down_right, (8_424 + 500, 8_424 + 550)),
            "{down_right:?}"
        );
        assert!(near(up_left, (-11_195 - 500, -4_075 - 550)), "{up_left:?}");
    }

    #[test]
    fn a_label_on_an_upright_or_level_bisector_hangs_from_the_middle_of_its_side() {
        // Straight up, the middle of the box's lower side lies on the bisector, 12.08 pt from
        // the upper corners: it stands 137.75 - 12.08 - 3.75 = 121.92 pt out. Straight right,
        // the middle of its left side lies 11.41 pt from the right corners.
        let box_size = (1_000, 1_100);
        let up = place(-90, 220, box_size);
        let right = place(0, 200, box_size);
        assert!(near(up, (0, -12_192 - 550)), "{up:?}");
        assert!(near(right, (12_259 + 500, 0)), "{right:?}");
    }

    #[test]
    fn a_label_that_does_not_fit_stands_outside_by_its_near_corner() {
        // The point 2.1 pt beyond the circle on the bisector at 45 degrees lies 98.89 pt across
        // and up; the box's near corner stands there.
        let found = place(-45, 6, (3_530, 1_216));
        assert!(near(found, (9_889 + 1_765, -9_889 - 608)), "{found:?}");
    }

    #[test]
    fn puts_the_corner_on_whole_pixels_of_the_frame() {
        let frame = Edges {
            left: points(7_200),
            top: points(8_543),
            right: points(50_400),
            bottom: points(37_343),
        };
        // A corner 10.3 pt right of the frame's left side and 20.1 pt below its top: 13.73 and
        // 26.8 pixels.
        let corner = Point {
            x: points(7_200 + 1_030),
            y: points(8_543 + 2_010),
        };
        let moved = on_frame_pixels(corner, frame);
        // It goes across to 13 pixels (9.75 pt) and down to 27 pixels (20.25 pt).
        assert_eq!(
            moved,
            Some(Point {
                x: points(7_200 + 975),
                y: points(8_543 + 2_025),
            })
        );
        // A corner already on whole pixels stays.
        assert_eq!(on_frame_pixels(moved.unwrap_or(corner), frame), moved);
    }

    #[test]
    fn counts_the_corner_down_from_the_frames_bottom() {
        // A frame 288.45 pt (384.6 pixels) tall.
        let frame = Edges {
            left: points(7_200),
            top: points(8_543),
            right: points(50_400),
            bottom: points(8_543 + 28_845),
        };
        // A corner 19.8 pt (26.4 pixels) below the top stands 358.2 pixels above the bottom,
        // which go down to 358, so it goes to 384 less 358, 26 pixels (19.5 pt) below the top.
        let corner = Point {
            x: points(7_200 + 1_030),
            y: points(8_543 + 1_980),
        };
        assert_eq!(
            on_frame_pixels(corner, frame),
            Some(Point {
                x: points(7_200 + 975),
                y: points(8_543 + 1_950),
            })
        );
    }

    #[test]
    fn near_the_top_and_the_side_the_box_centers_on_the_point() {
        let wide = (3_530, 1_216);
        let top = place(-90, 6, wide);
        let side = place(0, 6, wide);
        assert!(near(top, (0, -13_985 - 608)), "{top:?}");
        assert!(near(side, (13_985 + 1_765, 0)), "{side:?}");
    }

    #[test]
    fn top_plane_round_trips_perspective_and_orthographic_points() {
        let center = Point {
            x: points(28_800),
            y: points(19_400),
        };
        let persp = TopPlane::from_cardinals(
            center,
            Point {
                x: points(45_800),
                y: points(19_400),
            },
            Point {
                x: points(28_800),
                y: points(28_900),
            },
            Point {
                x: points(28_800),
                y: points(12_600),
            },
        )
        .expect("valid perspective top plane");
        for (u, v) in [(500_000, 400_000), (-750_000, -600_000), (0, 900_000)] {
            let projected = persp.project(u, v).expect("in front of horizon");
            let recovered = persp
                .unproject(projected.x, projected.y)
                .expect("invertible");
            assert!((recovered.x - u).abs() <= 20, "{recovered:?} vs ({u}, {v})");
            assert!((recovered.y - v).abs() <= 20, "{recovered:?} vs ({u}, {v})");
        }
        let ortho = TopPlane::from_cardinals(
            center,
            Point {
                x: points(45_800),
                y: points(19_400),
            },
            Point {
                x: points(28_800),
                y: points(27_900),
            },
            Point {
                x: points(28_800),
                y: points(10_900),
            },
        )
        .expect("valid orthographic top plane");
        assert_eq!(ortho.k, 0);
        let p = ortho.project(600_000, -500_000).expect("projected");
        let r = ortho.unproject(p.x, p.y).expect("unprojected");
        assert!((r.x - 600_000).abs() <= 10 && (r.y + 500_000).abs() <= 10);
    }

    #[test]
    fn best_fit_3d_places_inside_on_top_face_and_outside_beyond_silhouette() {
        let center = Point {
            x: points(28_800),
            y: points(19_400),
        };
        let plane = TopPlane::from_cardinals(
            center,
            Point {
                x: points(45_800),
                y: points(19_400),
            },
            Point {
                x: points(28_800),
                y: points(28_900),
            },
            Point {
                x: points(28_800),
                y: points(12_600),
            },
        )
        .expect("valid plane");
        let small = FitText {
            size: (points(1_000), points(1_100)),
            lines: Vec::new(),
        };
        // Wide 90-degree front slice fits inside the top face (above the 289 pt top rim).
        let front_sil = Point {
            x: points(28_800),
            y: points(32_900),
        };
        let BestFitPlace::Inside(inside) =
            best_fit_3d_classified(plane, (90 * DEGREE, 90 * DEGREE), (0, front_sil), &small)
                .expect("inside placement")
        else {
            panic!("expected inside placement");
        };
        assert!(
            inside.y > center.y && inside.y < points(28_900),
            "{inside:?}"
        );

        // Narrow 10-degree front slice with wide 2-line label falls outside below front_sil (329 pt).
        let wide = FitText {
            size: (points(4_200), points(2_320)),
            lines: Vec::new(),
        };
        let BestFitPlace::Outside(outside) =
            best_fit_3d_classified(plane, (90 * DEGREE, 10 * DEGREE), (0, front_sil), &wide)
                .expect("outside placement")
        else {
            panic!("expected outside placement");
        };
        assert!(outside.y > front_sil.y + points(1_160), "{outside:?}");
        assert!((outside.x - center.x).units().abs() < points(50).units());

        // Exploded slice shifts the inside label further outward along the bisector.
        let exploded = best_fit_3d_classified(
            plane,
            (0, 90 * DEGREE),
            (20, points_xy(45_800, 19_400)),
            &small,
        )
        .expect("exploded placement")
        .point();
        let unexploded = best_fit_3d_classified(
            plane,
            (0, 90 * DEGREE),
            (0, points_xy(45_800, 19_400)),
            &small,
        )
        .expect("unexploded placement")
        .point();
        assert!(exploded.x > unexploded.x, "{exploded:?} vs {unexploded:?}");
    }

    #[test]
    fn best_fit_3d_uses_per_line_boxes() {
        let center = points_xy(28_800, 19_400);
        let plane = TopPlane::from_cardinals(
            center,
            points_xy(45_800, 19_400),
            points_xy(28_800, 28_900),
            points_xy(28_800, 11_700),
        )
        .expect("valid plane");
        let front_sil = points_xy(28_800, 32_900);
        // Per-line boxes allow a 2-line label with a wide top line and narrow bottom line to
        // sit closer to the front bottom rim than its whole bounding rectangle would allow.
        let line_h = points(1_100);
        let top_w = points(7_500);
        let bot_w = points(1_700);
        let pad = (top_w - bot_w).div_toward_zero(2);
        let per_line = FitText {
            size: (top_w, line_h * 2),
            lines: vec![
                Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: top_w,
                    bottom: line_h,
                },
                Edges {
                    left: pad,
                    top: line_h,
                    right: pad + bot_w,
                    bottom: line_h * 2,
                },
            ],
        };
        let whole_only = FitText {
            size: (top_w, line_h * 2),
            lines: Vec::new(),
        };
        let BestFitPlace::Inside(by_lines) =
            best_fit_3d_classified(plane, (90 * DEGREE, 90 * DEGREE), (0, front_sil), &per_line)
                .expect("per-line inside placement")
        else {
            panic!("expected per-line inside placement");
        };
        let BestFitPlace::Inside(by_whole) = best_fit_3d_classified(
            plane,
            (90 * DEGREE, 90 * DEGREE),
            (0, front_sil),
            &whole_only,
        )
        .expect("whole-box inside placement") else {
            panic!("expected whole-box inside placement");
        };
        assert!(by_lines.y > by_whole.y, "{by_lines:?} vs {by_whole:?}");
    }

    fn points_xy(x: i64, y: i64) -> Point {
        Point {
            x: points(x),
            y: points(y),
        }
    }
}
