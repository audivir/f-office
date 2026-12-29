//! The lines that a line draws of its own: a note separator's rule, a horizontal rule, the bars
//! of fractions and radicals, a check box, and a tab's fill, underline and line through.

use f_office_paint::{
    FillRule, Group, GroupPlaces, Item, Opacity, PathCommand, PathItem, Point, Rect, Rgb, stroke,
};
use f_office_units::{Length, div_round, div_round_i128, saturated};

use crate::body::{HorizontalRule, InlineDrawing};
use crate::layout::floating::Size;

use crate::grid::{Device, LineRounding, Rounding};
use crate::layout::decisions::SingleUnderline;
use crate::layout::measure::bar_edges;
use crate::layout::pattern_fills::shading_fill_item;
use crate::layout::{Layout, decisions};
use crate::lines::{Piece, VinculumOf};
use crate::params;
use crate::props::{ShadingFill, Strike, Underline};
use crate::quirks::Quirks;
use crate::text::{Face, FaceIndex};

impl Layout<'_> {
    /// Draws the horizontal rule `rule`, the shape of `drawing`, in its room from `x`: from its
    /// place in the room ([`InlineDrawing::left`]) at its width, with its bottom
    /// `HORIZONTAL_RULE_MARGIN` above `bottom`, the bottom of its line's room, each in whole
    /// dots, and its top its height above that, in whole dots. Each edge goes to the nearest
    /// twip. A standard rule then paints its engraved edge inside its box, its height in whole
    /// dots high. No cell clip cuts a rule in a table cell: it keeps its place among the items,
    /// as a floating drawing behind the text does.
    pub(super) fn horizontal_rule(
        &mut self,
        drawing: &InlineDrawing,
        rule: HorizontalRule,
        x: Length,
        bottom: Length,
    ) {
        let device = self.device;
        let bottom = device.snap(bottom) - device.snap(params::HORIZONTAL_RULE_MARGIN);
        let height = device.snap(rule.height);
        let twip = |length: Length| length.nearest_whole(Length::UNITS_PER_TWIP);
        let left = twip(x + drawing.left);
        let right = twip(x + drawing.left + drawing.shape.width);
        let (top, bottom) = (twip(bottom - height), twip(bottom));
        let size = Size::new(right - left, bottom - top);
        let mut items = self.draw_sized((&drawing.shape, size), left, top);
        if rule.engraved {
            items.extend(engraved_edge((left, right), (bottom - height, bottom)));
        }
        self.items.push_drawing(items, false);
    }

    /// Draws a piece that paints lines of its own: a note separator's rule, a fraction's bar, a
    /// radical's or a bar structure's bar, a line of a border box, or a check box. A line of
    /// the content of a phantom that is not shown keeps its room and draws nothing, as the
    /// glyphs of that content do.
    pub(super) fn draw_lines_of(&mut self, piece: &Piece, x: Length, baseline: Length) {
        if let Piece::Bar { face, .. } | Piece::Vinculum { face, .. } | Piece::Diagonal { face, .. } =
            *piece
            && self
                .shaper
                .faces()
                .get(face)
                .is_some_and(|found| found.math.phantom)
        {
            return;
        }
        match *piece {
            Piece::Rule { face, width } => self.rule(face, (x, width), baseline),
            Piece::Bar { face, width } => self.fraction_bar(face, (x, width), baseline),
            Piece::Vinculum {
                face,
                width,
                drawn,
                of,
                ..
            } => self.vinculum((face, of), (x, width), drawn, baseline),
            Piece::Diagonal {
                face,
                width,
                bottom,
                top,
                thickness,
                rising,
            } => self.diagonal(face, (x, width), (bottom, top, thickness, rising), baseline),
            Piece::CheckBox { face, checked, .. } => self.check_box(face, x, baseline, checked),
            _ => {}
        }
    }

    /// Draws the bar of a stacked fraction from `x` with its width. Its middle lies at the
    /// math axis above the fraction's own baseline and it has the math font's fraction rule
    /// thickness, both at the size of the fraction's face; its top and its bottom lie on dots as
    /// the device places a fraction's bar (`gap_minimums::bar_edges`), and it is at least one
    /// dot thick, as every line of the text layout whose thickness comes from a font is. The fraction's baseline is the line's, raised or
    /// lowered as its face's glyphs are, so the bar of a fraction inside a part or a script
    /// stands on that part.
    fn fraction_bar(&mut self, face: FaceIndex, (x, width): (Length, Length), baseline: Length) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let (top, bottom) = bar_edges(&self.device, face.size);
        let own = baseline - self.device.face_rise(&face);
        self.items.push(Item::Rect(Rect {
            x,
            y: own - top,
            width,
            // The edges lie on dots, so only the floor can change the thickness. Where it acts,
            // its dot lies below the top edge and ends one dot below the bottom edge, from
            // which the denominator keeps its gap minimum (`gap_minimums::keep`).
            height: self
                .device
                .line_thickness(top - bottom, LineRounding::Nearest),
            color: face.color,
        }));
    }

    /// Draws the bar of a radical or of a bar structure, or a line of a border box, from `x`
    /// with its width, at its drawn place: its top lies `top` above the baseline of its face,
    /// and it is
    /// `thickness` thick in whole dots as the structure `of` and the target say
    /// (`decisions::vinculum_rounding`), and at least one dot.
    fn vinculum(
        &mut self,
        (face, of): (FaceIndex, VinculumOf),
        (x, width): (Length, Length),
        (top, thickness): (Length, Length),
        baseline: Length,
    ) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let own = baseline - self.device.face_rise(&face);
        self.items.push(Item::Rect(Rect {
            x,
            y: own - top,
            width,
            height: self.device.line_thickness(
                thickness,
                decisions::vinculum_rounding(&self.context.quirks, of),
            ),
            color: face.color,
        }));
    }

    /// Draws a diagonal strike across a border box (`strikeBLTR` or `strikeTLBR`) as a filled
    /// stroke of `thickness` between opposite corners of the box.
    fn diagonal(
        &mut self,
        face: FaceIndex,
        (x, width): (Length, Length),
        (bottom, top, thickness, rising): (Length, Length, Length, bool),
        baseline: Length,
    ) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let own = baseline - self.device.face_rise(&face);
        let thick = self.device.line_thickness(thickness, LineRounding::Nearest);
        let (y0, y1) = if rising {
            (own - bottom, own - top)
        } else {
            (own - top, own - bottom)
        };
        let (x0, x1) = (x, x + width);
        let ends = (Point { x: x0, y: y0 }, Point { x: x1, y: y1 });
        if let Some(commands) = stroke_outline(ends, thick) {
            self.items.push(Item::Path(PathItem {
                commands,
                color: face.color,
                fill_rule: FillRule::NonZero,
            }));
        }
    }

    /// Draws the rule of a note separator from `x` with its width, at the strikeout position
    /// and with the strikeout thickness of its face, at least one dot thick.
    fn rule(&mut self, face: FaceIndex, (x, width): (Length, Length), baseline: Length) {
        let Some(face) = self.shaper.faces().get(face).copied() else {
            return;
        };
        let top = baseline - face.scale(i64::from(face.metrics.strikeout_position));
        let thickness = face.scale(i64::from(face.metrics.strikeout_thickness));
        self.items.push(Item::Rect(Rect {
            x,
            y: self.device.snap(top),
            width,
            height: self.device.line_thickness(thickness, LineRounding::Nearest),
            color: face.color,
        }));
    }

    /// Draws the square of a check box form field. Its cell is as wide and as high as the
    /// single line of its face, with the cell's height in whole device units, and its top where
    /// the target's `CheckBoxTop` puts it: the face's ascent above the baseline, or the cell's
    /// height above the face's pixel depth below the baseline. Its strokes are `params::CHECK_BOX_STROKE` wide, to the
    /// nearest device dot. Its side between the middles of the strokes is the cell less three
    /// strokes, and one dot less on a target with `CheckBoxSide::ThreeStrokesAndDot`, and the
    /// square stands in the middle of the cell, with the middles of its strokes on whole device
    /// dots. A checked box also shows the cross that its target draws in it.
    fn check_box(&mut self, index: FaceIndex, x: Length, baseline: Length, checked: bool) {
        let Some(face) = self.shaper.faces().get(index).copied() else {
            return;
        };
        let stroke = self.device.snap(params::CHECK_BOX_STROKE);
        let cell = self.device.snap(face.line_height());
        // The side between the middles of the strokes: the outer edge lies one stroke inside
        // the cell on each side, and each middle half a stroke inside the outer edge.
        let three_strokes = cell - stroke * 2 - stroke;
        let side =
            decisions::check_box_side(&self.context.quirks, three_strokes, self.device.dots(1));
        // Half the room beside the side, in whole dots: the room is three strokes, so it is
        // never negative.
        let margin = self.device.floor((cell - side).div_toward_zero(2));
        let left = self.device.snap(x) + margin;
        // The face's depth in whole pixels at the device's pixels per em of its size, with the
        // room that a font made for East Asian text gets below that line, in whole pixels too.
        let pels = u16::try_from(self.device.count(face.size, Rounding::HalfUp)).ok();
        let depth = pels
            .and_then(|pels| self.shaper.whole_pixel_heights(index, pels))
            .map(|(height, depth)| depth + face.east_asian_pixel_room(height + depth));
        let cell_top = decisions::check_box_top(
            &self.context.quirks,
            &self.device,
            (baseline, face.ascent(), cell),
            depth,
        );
        let top = cell_top + margin;
        // The face's height in whole pixels with its external leading and the room that a font
        // made for East Asian text gets above that line, which the target may keep the
        // square's top below.
        let line_top = pels.and_then(|pels| {
            let (height, depth) = self.shaper.whole_pixel_heights(index, pels)?;
            let (leaded, _) = self.shaper.leaded_pixel_heights(index, pels)?;
            Some(leaded + face.east_asian_pixel_room(height + depth))
        });
        let drawn_top = decisions::check_box_square_top(
            &self.context.quirks,
            &self.device,
            (baseline, top, stroke),
            line_top,
        );
        let square = Rect {
            x: left,
            y: drawn_top,
            width: side,
            height: top + side - drawn_top,
            color: face.color,
        };
        self.check_box_square(square.clone(), stroke);
        if checked {
            self.check_box_cross(&square);
        }
    }

    /// Draws the square of a check box whose strokes, each `stroke` wide, have `square` as
    /// their middle lines. Where the target strokes the middle lines
    /// (`decisions::check_box_strokes`), the square is one rectangle in a group whose places
    /// say that the writer places its edges and then strokes it, with round corners. Else it is
    /// four filled bars: the two across the top and the bottom over the whole width and both
    /// strokes, and the two down the sides between them.
    fn check_box_square(&mut self, square: Rect, stroke: Length) {
        if let Some(places) = decisions::check_box_strokes(&self.context.quirks, stroke) {
            self.items.push(Item::Group(Group {
                items: vec![Item::Rect(square)],
                clip: None,
                places,
                opacity: Opacity::FULL,
                mask: None,
            }));
            return;
        }
        let Rect {
            x: left,
            y: top,
            width,
            height,
            color,
        } = square;
        let half = stroke.div_toward_zero(2);
        let bars = [
            (left - half, top - half, width + stroke, stroke),
            (left - half, top + height - half, width + stroke, stroke),
            (left - half, top + half, stroke, height - stroke),
            (left + width - half, top + half, stroke, height - stroke),
        ];
        self.items
            .extend(bars.into_iter().map(|(x, y, width, height)| {
                Item::Rect(Rect {
                    x,
                    y,
                    width,
                    height,
                    color,
                })
            }));
    }

    /// Draws the cross of a checked check box, whose square's strokes have `square` as their
    /// middle lines, where the target draws one: each of its strokes
    /// `params::CHECK_BOX_CROSS_STROKE` wide, to the nearest device dot, with butt ends, in the
    /// square's color. Where the target strokes the middle lines
    /// (`decisions::check_box_strokes`), each stroke is its middle line, a path from one end to
    /// the other, in a group whose places say that the writer places its ends and then strokes
    /// it. Else each stroke is its filled outline, in a group whose every point the writer
    /// places ([`GroupPlaces::Points`]). Either way the page offsets move the cross as they move
    /// the square.
    fn check_box_cross(&mut self, square: &Rect) {
        let corner = Point {
            x: square.x,
            y: square.y,
        };
        let Some(strokes) = decisions::check_box_cross(
            &self.context.quirks,
            &self.device,
            (corner, (square.width, square.height)),
        ) else {
            return;
        };
        let color = square.color;
        let thick = self.device.snap(params::CHECK_BOX_CROSS_STROKE);
        let filled = |commands| {
            Item::Path(PathItem {
                commands,
                color,
                fill_rule: FillRule::NonZero,
            })
        };
        let (items, places): (Vec<Item>, GroupPlaces) =
            match decisions::check_box_strokes(&self.context.quirks, thick) {
                Some(places) => (
                    strokes
                        .into_iter()
                        .map(|(from, to)| {
                            filled(vec![PathCommand::MoveTo(from), PathCommand::LineTo(to)])
                        })
                        .collect(),
                    places,
                ),
                None => (
                    strokes
                        .into_iter()
                        .filter_map(|ends| stroke_outline(ends, thick))
                        .map(filled)
                        .collect(),
                    GroupPlaces::Points,
                ),
            };
        if !items.is_empty() {
            self.items.push(Item::Group(Group {
                items,
                clip: None,
                places,
                opacity: Opacity::FULL,
                mask: None,
            }));
        }
    }

    /// Records the fill and underline and draws the line through of a tab's own run across the
    /// tab's width, also at the end of a line.
    pub(super) fn tab_marks(
        &mut self,
        index: FaceIndex,
        (x, width): (Length, Length),
        (baseline, band): (Length, Option<(Length, Length)>),
        marks: &mut LineMarks,
    ) {
        let Some(face) = self.shaper.faces().get(index).copied() else {
            marks.break_all();
            return;
        };
        if width <= Length::ZERO {
            return;
        }
        let span = (x, x + width);
        let fill_band = band.unwrap_or((baseline - face.ascent(), baseline + face.descent()));
        marks.push_background(face.background_fill(), span, fill_band);
        // A tab has no word under it, so an underline of words leaves it out and breaks spans.
        if matches!(face.lines.under, Underline::None | Underline::Words) {
            marks.break_underline();
        } else {
            let single = self.single_underline(index, &face);
            marks.push_underline(UnderlineSeg {
                kind: face.lines.under,
                color: face.underline_color(),
                span,
                baseline,
                single,
                room: self.underline_room(index, &face),
                rise: self.device.shift_dots(face.rise),
            });
        }
        let strikes = strike_lines(&self.device, &face, span, baseline);
        self.items.extend(strikes.into_iter().map(Item::Rect));
    }
}

/// One segment of an underline span collected in visual order across a line's runs, tabs, and
/// inline objects.
#[derive(Clone, Copy)]
pub(super) struct UnderlineSeg {
    pub(super) kind: Underline,
    pub(super) color: Rgb,
    pub(super) span: (Length, Length),
    pub(super) baseline: Length,
    /// The single underline of the segment's run and its form ([`SingleUnderline`]).
    pub(super) single: SingleUnderline,
    /// The depth below the baseline in whole dots to which the box of a double underline may
    /// reach ([`decisions::underline_room`]), or `None` for no limit.
    pub(super) room: Option<Length>,
    /// Device-snapped upward baseline shift (`device.shift_dots(face.rise)`): positive for
    /// superscript/raised text, negative for subscript/lowered text, zero on the line baseline.
    pub(super) rise: Length,
}

#[derive(Clone, Copy)]
enum UnderlineItem {
    Seg(UnderlineSeg),
    Break,
}

#[derive(Clone, Copy)]
struct BgSpan {
    span: (Length, Length),
    band: (Length, Length),
    fill: ShadingFill,
}

#[derive(Clone, Copy)]
enum BackgroundItem {
    Span(BgSpan),
    Break,
}

/// One segment of a contiguous inline character border span on a visual line.
#[derive(Clone, Copy)]
pub(super) struct RunBorderSeg {
    pub(super) id: crate::text::RunBorderIndex,
    pub(super) border: crate::props::Border,
    pub(super) span: (Length, Length),
    /// Whether this segment (or the merged box containing it) holds at least one non-trailing
    /// glyph; trailing-spaces-only segments under `w:ulTrailSpace` extend an adjacent visible
    /// border box but do not draw a box on a spaces-only line.
    pub(super) has_visible: bool,
    pub(super) top: Length,
    pub(super) bottom: Length,
    pub(super) horiz_pad: Length,
    pub(super) vert_pad: Length,
    pub(super) clamp: Option<(Length, Length)>,
}

#[derive(Clone, Copy)]
enum RunBorderItem {
    Seg(RunBorderSeg),
    Break,
}

/// A merged closed outer box `(left, top, right, bottom)` for an inline character border span.
#[derive(Clone, Copy)]
pub(super) struct RunBorderBox {
    pub(super) border: crate::props::Border,
    pub(super) bounds: (Length, Length, Length, Length),
}

/// Deferred line-level run backgrounds, underlines, and inline character borders collected while
/// emitting a line.
///
/// Run highlights (`w:highlight`) and run shading (`w:rPr/w:shd`) paint across the line's unified
/// vertical band before all glyphs and inline objects on the line; contiguous same-color runs
/// merge into a single rectangle. Underlines unify across contiguous non-lowered (`rise >= 0`)
/// runs, tabs, and inline objects of the same underline style and baseline (and across contiguous
/// lowered segments sharing the same negative `rise`): within each group, only segments at the
/// group's lowest rise contribute to the width-weighted average `(above, thickness)`, placed at
/// `baseline - min_rise`, splitting rectangles only where the underline color changes. Contiguous
/// runs sharing the same resolved character border (`w:rPr/w:bdr`) merge into a single closed box
/// painted over backgrounds and text.
#[derive(Default)]
pub(super) struct LineMarks {
    bg_fills: Option<crate::layout::page_items::FillsEntry>,
    backgrounds: Vec<BackgroundItem>,
    underlines: Vec<UnderlineItem>,
    run_borders: Vec<RunBorderItem>,
}

impl LineMarks {
    pub(super) fn open(items: &mut crate::layout::page_items::PageItems, has_bg: bool) -> Self {
        Self {
            bg_fills: has_bg.then(|| items.open_fills()),
            backgrounds: Vec::new(),
            underlines: Vec::new(),
            run_borders: Vec::new(),
        }
    }

    pub(super) fn flush(
        &mut self,
        (device, quirks): (&Device, &Quirks),
        items: &mut crate::layout::page_items::PageItems,
    ) -> Vec<RunBorderBox> {
        if let Some(entry) = self.bg_fills.take() {
            let bgs = self.take_backgrounds(device);
            items.put_fills(entry, bgs);
        }
        items.extend(self.take_underlines(device, quirks));
        self.take_run_borders(device)
    }
    pub(super) fn push_background(
        &mut self,
        fill: Option<ShadingFill>,
        span: (Length, Length),
        band: (Length, Length),
    ) {
        if let Some(fill) = fill
            && span.1 > span.0
            && band.1 > band.0
        {
            self.backgrounds
                .push(BackgroundItem::Span(BgSpan { span, band, fill }));
        } else {
            self.backgrounds.push(BackgroundItem::Break);
        }
    }

    pub(super) fn push_underline(&mut self, seg: UnderlineSeg) {
        if seg.span.1 > seg.span.0 {
            self.underlines.push(UnderlineItem::Seg(seg));
        }
    }

    pub(super) fn break_background(&mut self) {
        self.backgrounds.push(BackgroundItem::Break);
    }

    pub(super) fn break_underline(&mut self) {
        self.underlines.push(UnderlineItem::Break);
    }

    pub(super) fn push_run_border(&mut self, seg: RunBorderSeg) {
        if seg.span.1 > seg.span.0 && !seg.border.is_none() {
            self.run_borders.push(RunBorderItem::Seg(seg));
        } else {
            self.run_borders.push(RunBorderItem::Break);
        }
    }

    pub(super) fn break_run_border(&mut self) {
        self.run_borders.push(RunBorderItem::Break);
    }

    pub(super) fn break_all(&mut self) {
        self.backgrounds.push(BackgroundItem::Break);
        self.underlines.push(UnderlineItem::Break);
        self.run_borders.push(RunBorderItem::Break);
    }

    /// Emits merged run-background rectangles snapped horizontally to the device grid.
    pub(super) fn take_backgrounds(&mut self, device: &Device) -> Vec<Item> {
        let mut rects = Vec::new();
        let mut current: Option<BgSpan> = None;
        for item in self.backgrounds.drain(..) {
            match item {
                BackgroundItem::Span(next) => match &mut current {
                    Some(cur) if cur.band == next.band && cur.fill == next.fill => {
                        cur.span.0 = cur.span.0.min(next.span.0);
                        cur.span.1 = cur.span.1.max(next.span.1);
                    }
                    _ => {
                        push_bg_rect(&mut rects, device, current.take());
                        current = Some(next);
                    }
                },
                BackgroundItem::Break => push_bg_rect(&mut rects, device, current.take()),
            }
        }
        push_bg_rect(&mut rects, device, current);
        rects
    }

    /// Emits unified underline items for every contiguous same-style, same-baseline span.
    pub(super) fn take_underlines(&mut self, device: &Device, quirks: &Quirks) -> Vec<Item> {
        let mut items = Vec::new();
        let mut group: Vec<UnderlineSeg> = Vec::new();
        for item in self.underlines.drain(..) {
            match item {
                UnderlineItem::Seg(seg) => {
                    let joins = group.last().is_some_and(|prev| {
                        prev.kind == seg.kind
                            && prev.baseline == seg.baseline
                            && ((prev.rise >= Length::ZERO && seg.rise >= Length::ZERO)
                                || prev.rise == seg.rise)
                    });
                    if !joins && !group.is_empty() {
                        flush_underline_group((device, quirks), &group, &mut items);
                        group.clear();
                    }
                    group.push(seg);
                }
                UnderlineItem::Break => {
                    flush_underline_group((device, quirks), &group, &mut items);
                    group.clear();
                }
            }
        }
        flush_underline_group((device, quirks), &group, &mut items);
        items
    }

    /// Merges contiguous same-border segments into closed outer boxes.
    fn take_run_borders(&mut self, device: &Device) -> Vec<RunBorderBox> {
        let mut boxes = Vec::new();
        let mut current: Option<RunBorderSeg> = None;
        for item in self.run_borders.drain(..) {
            match item {
                RunBorderItem::Seg(next) => match &mut current {
                    Some(cur) if cur.id == next.id => {
                        cur.span.0 = cur.span.0.min(next.span.0);
                        cur.span.1 = cur.span.1.max(next.span.1);
                        cur.has_visible |= next.has_visible;
                        cur.top = cur.top.min(next.top);
                        cur.bottom = cur.bottom.max(next.bottom);
                    }
                    _ => {
                        push_run_border_box(&mut boxes, device, current.take());
                        current = Some(next);
                    }
                },
                RunBorderItem::Break => push_run_border_box(&mut boxes, device, current.take()),
            }
        }
        push_run_border_box(&mut boxes, device, current);
        boxes
    }
}

fn push_run_border_box(
    out: &mut Vec<RunBorderBox>,
    device: &Device,
    pending: Option<RunBorderSeg>,
) {
    let Some(seg) = pending else {
        return;
    };
    if !seg.has_visible {
        return;
    }
    let left = device.snap(seg.span.0) - seg.horiz_pad;
    let right = device.snap(seg.span.1) + seg.horiz_pad;
    let mut top = device.snap(seg.top) - seg.vert_pad;
    let mut bottom = device.snap(seg.bottom) + seg.vert_pad;
    if let Some((line_top, line_bottom)) = seg.clamp {
        top = top.max(line_top);
        bottom = bottom.min(line_bottom);
    }
    if right > left && bottom > top {
        out.push(RunBorderBox {
            border: seg.border,
            bounds: (left, top, right, bottom),
        });
    }
}

fn push_bg_rect(out: &mut Vec<Item>, device: &Device, pending: Option<BgSpan>) {
    let Some(BgSpan {
        span: (start, end),
        band: (top, bottom),
        fill,
    }) = pending
    else {
        return;
    };
    let (left, right) = (device.snap(start), device.snap(end));
    if right > left && bottom > top {
        out.push(shading_fill_item(
            (left, top, right - left, bottom - top),
            fill,
        ));
    }
}

/// The width of a segment of an underline group, the weight of its lines in the group's.
fn seg_weight(seg: &UnderlineSeg) -> i128 {
    i128::from((seg.span.1 - seg.span.0).units())
}

/// Computes the lowest rise and the width-weighted single underline of a contiguous underline
/// group, its top, thickness and form, and the gap of the segments that carry one, weighting
/// only segments at the group's lowest rise (`min_rise`) when any have positive width.
fn unified_single(device: &Device, group: &[UnderlineSeg]) -> (Length, SingleUnderline) {
    let Some((first, rest)) = group.split_first() else {
        return (Length::ZERO, SingleUnderline::default());
    };
    if rest.is_empty() {
        return (first.rise, first.single);
    }
    let min_rise = group
        .iter()
        .filter(|s| s.span.1 > s.span.0)
        .map(|s| s.rise)
        .min()
        .unwrap_or(first.rise);
    let (mut sum_w, mut sums) = (0_i128, [0_i128; 3]);
    let (mut gap_w, mut gap_sum) = (0_i128, 0_i128);
    for seg in group.iter().filter(|seg| seg.rise == min_rise) {
        let w = seg_weight(seg);
        sum_w += w;
        let SingleUnderline {
            line: (above, thick),
            form,
            gap,
        } = seg.single;
        for (sum, value) in sums.iter_mut().zip([above, thick, form]) {
            *sum += w * i128::from(value.units());
        }
        if let Some(gap) = gap {
            gap_w += w;
            gap_sum += w * i128::from(gap.units());
        }
    }
    if sum_w <= 0 {
        return (min_rise, first.single);
    }
    let [above, thick, form] =
        sums.map(|sum| Length::from_units(saturated(div_round_i128(sum, sum_w))));
    (
        min_rise,
        SingleUnderline {
            line: (
                device.snap(above),
                device.line_thickness(thick, LineRounding::Nearest),
            ),
            form: device.snap(form),
            // The segments whose lines carry a gap give the group theirs, by their widths.
            gap: (gap_w > 0).then(|| Length::from_units(saturated(div_round_i128(gap_sum, gap_w)))),
        },
    )
}

/// The room of a contiguous underline group: the rooms of the segments at the group's lowest
/// rise `min_rise`, weighted by their widths as [`unified_single`] weights their single lines,
/// at the nearest dot; `None` where one of them has none.
fn unified_room(device: &Device, group: &[UnderlineSeg], min_rise: Length) -> Option<Length> {
    let (mut sum_w, mut sum_room) = (0_i128, 0_i128);
    for seg in group.iter().filter(|seg| seg.rise == min_rise) {
        let room = seg.room?;
        let w = seg_weight(seg);
        sum_w += w;
        sum_room += w * i128::from(room.units());
    }
    if sum_w <= 0 {
        return group.first().and_then(|seg| seg.room);
    }
    Some(device.snap(Length::from_units(saturated(div_round_i128(
        sum_room, sum_w,
    )))))
}

/// The double underline of a contiguous underline group on `baseline`: each segment at the
/// group's lowest rise `min_rise` gives its own two lines, from its own single line, form, gap
/// and room ([`double_lines`]). The group's upper line takes the top of theirs, its lines the
/// thickness of theirs, the space between its lines the space between theirs, and the band of
/// a thick line the height of theirs, each weighted by the segments' widths and at the nearest
/// dot; the lower line lies below the upper one by that thickness and that space.
fn unified_double(
    device: &Device,
    group: &[UnderlineSeg],
    (min_rise, baseline): (Length, Length),
) -> DoubleLines {
    let own = |seg: &UnderlineSeg| {
        let single = span_rect(device, seg.color, (seg.span, baseline), seg.single.line);
        DoubleLines::of_run(device, &single, (baseline, seg.single, seg.room))
    };
    let Some((first, rest)) = group.split_first() else {
        return DoubleLines::default();
    };
    if rest.is_empty() {
        return own(first);
    }
    let (mut sum_w, mut sums) = (0_i128, [0_i128; 4]);
    for seg in group.iter().filter(|seg| seg.rise == min_rise) {
        let w = seg_weight(seg);
        sum_w += w;
        let lines = own(seg);
        let gap = lines.lower - lines.upper - lines.each;
        for (sum, value) in sums
            .iter_mut()
            .zip([lines.upper, gap, lines.each, lines.band])
        {
            *sum += w * i128::from(value.units());
        }
    }
    if sum_w <= 0 {
        return own(first);
    }
    let [upper, gap, each, band] =
        sums.map(|sum| device.snap(Length::from_units(saturated(div_round_i128(sum, sum_w)))));
    DoubleLines {
        upper,
        lower: upper + each + gap,
        each,
        band,
    }
}

/// The wave underline geometry of a contiguous group of segments sharing a baseline, from each
/// segment's own [`DoubleLines`] box weighted by segment width at `min_rise` and snapped to the
/// nearest dot.
fn unified_wave(
    device: &Device,
    group: &[UnderlineSeg],
    (min_rise, baseline): (Length, Length),
) -> WaveLines {
    let own = |seg: &UnderlineSeg| {
        let single = span_rect(device, seg.color, (seg.span, baseline), seg.single.line);
        let double = DoubleLines::of_run(device, &single, (baseline, seg.single, seg.room));
        WaveLines::from_double(device, double)
    };
    let Some((first, rest)) = group.split_first() else {
        return WaveLines::default();
    };
    if rest.is_empty() {
        return own(first);
    }
    let (mut sum_w, mut sums) = (0_i128, [0_i128; 4]);
    for seg in group.iter().filter(|seg| seg.rise == min_rise) {
        let w = seg_weight(seg);
        sum_w += w;
        let wave = own(seg);
        for (sum, value) in
            sums.iter_mut()
                .zip([wave.top, wave.amp, wave.double_amp, wave.double_gap])
        {
            *sum += w * i128::from(value.units());
        }
    }
    if sum_w <= 0 {
        return own(first);
    }
    let [top, amp, double_amp, double_gap] =
        sums.map(|sum| device.snap(Length::from_units(saturated(div_round_i128(sum, sum_w)))));
    WaveLines {
        top,
        amp: amp.max(device.dots(1)),
        double_amp: double_amp.max(device.dots(1)),
        double_gap: double_gap.max(device.dots(1)),
    }
}

/// Emits underlines for one contiguous same-style, same-baseline `group`, sharing one unified
/// single line ([`unified_single`]), one double underline and one wave box at
/// `baseline - min_rise` across the whole group, and merging contiguous same-color sub-spans.
/// The double and wave underlines come from the segments' own lines ([`unified_double`],
/// [`unified_wave`]), or from the unified single line with the unified room
/// ([`unified_room`]), as the target draws a line across runs ([`decisions::joined_underline`]).
fn flush_underline_group(
    (device, quirks): (&Device, &Quirks),
    group: &[UnderlineSeg],
    out: &mut Vec<Item>,
) {
    let Some((first, rest)) = group.split_first() else {
        return;
    };
    let (min_rise, single) = unified_single(device, group);
    let kind = first.kind;
    let baseline = first.baseline - min_rise;
    let (double, wave) = decisions::joined_underline(
        quirks,
        (
            || {
                let double = unified_double(device, group, (min_rise, baseline));
                let wave = if is_wave(kind) {
                    unified_wave(device, group, (min_rise, baseline))
                } else {
                    WaveLines::default()
                };
                (double, wave)
            },
            || {
                let room = unified_room(device, group, min_rise);
                let line = span_rect(device, first.color, (first.span, baseline), single.line);
                let double = DoubleLines::of_run(device, &line, (baseline, single, room));
                let wave = WaveLines::from_double(device, double);
                (double, wave)
            },
        ),
    );
    let single = single.line;
    let mut color = first.color;
    let mut span = first.span;
    for seg in rest {
        if seg.color == color {
            span.0 = span.0.min(seg.span.0);
            span.1 = span.1.max(seg.span.1);
        } else {
            out.extend(underline_lines(
                device,
                (kind, color),
                (single, double, wave),
                span,
                baseline,
            ));
            color = seg.color;
            span = seg.span;
        }
    }
    out.extend(underline_lines(
        device,
        (kind, color),
        (single, double, wave),
        span,
        baseline,
    ));
}

impl Layout<'_> {
    /// The single underline of a run of `face`, the face `index`, in whole dots: from its
    /// `post` underline at the exact size or at a size in whole pixels per em, or from its pixel
    /// depth below the baseline at the device's size where the target places an East Asian
    /// face's line so ([`decisions::single_underline`]).
    pub(super) fn single_underline(&self, index: FaceIndex, face: &Face) -> SingleUnderline {
        let metrics = face.metrics;
        let line = (metrics.underline_position, metrics.underline_thickness);
        decisions::single_underline(
            &self.context.quirks,
            &self.device,
            (face.size, metrics.east_asian),
            |pels| match pels {
                None => font_line(&self.device, face, line),
                Some(pels) => pixel_line(&self.device, (pels, metrics.units_per_em), line),
            },
            |pels| {
                self.shaper
                    .whole_pixel_heights(index, pels)
                    .map(|(_, descent)| descent)
            },
        )
    }

    /// The depth below the baseline to which the box of a double underline of a run of `face`,
    /// the face `index`, may reach, from its pixel depth at the device's size where the target
    /// limits the box ([`decisions::underline_room`]).
    pub(super) fn underline_room(&self, index: FaceIndex, face: &Face) -> Option<Length> {
        decisions::underline_room(&self.context.quirks, &self.device, face.size, |pels| {
            self.shaper
                .whole_pixel_heights(index, pels)
                .map(|(_, descent)| descent)
        })
    }
}

/// Whether `kind` is one of the three wavy underline forms.
const fn is_wave(kind: Underline) -> bool {
    matches!(
        kind,
        Underline::Wave | Underline::WavyHeavy | Underline::WavyDouble
    )
}

/// The items of an underline of `kind` and `color` over `span` on `baseline`, from its single
/// line in whole dots, its double underline ([`DoubleLines`]) and its wave box ([`WaveLines`]).
fn underline_lines(
    device: &Device,
    (kind, color): (Underline, Rgb),
    (single, double, wave): ((Length, Length), DoubleLines, WaveLines),
    span: (Length, Length),
    baseline: Length,
) -> Vec<Item> {
    let single = span_rect(device, color, (span, baseline), single);
    let mut items = Vec::new();
    // quirk: UnderlineForms (src/quirks.rs), which gives the kinds that reach here.
    match kind {
        Underline::None => {}
        Underline::Single | Underline::Words => {
            items.push(Item::Rect(single));
        }
        Underline::Double => items.extend(double.lines(&single, baseline).map(Item::Rect)),
        Underline::Thick => items.push(Item::Rect(double.band(&single, baseline))),
        Underline::Wave | Underline::WavyHeavy | Underline::WavyDouble => {
            items.extend(wave_items(device, (kind, color), wave, span, baseline));
        }
        kind => {
            let (pattern, heavy) = dashes(kind);
            let band = if heavy {
                double.band(&single, baseline)
            } else {
                single
            };
            items.extend(
                dashed(device, &band, span, pattern)
                    .into_iter()
                    .map(Item::Rect),
            );
        }
    }
    items
}

/// The strikethrough rectangles of a run of `face` over `span` on `baseline`.
pub(super) fn strike_lines(
    device: &Device,
    face: &Face,
    span: (Length, Length),
    baseline: Length,
) -> Vec<Rect> {
    if !face.lines.through.is_on() {
        return Vec::new();
    }
    let metrics = face.metrics;
    let place = font_line(
        device,
        face,
        (metrics.strikeout_position, metrics.strikeout_thickness),
    );
    let own = baseline - device.face_rise(face);
    let line = span_rect(device, face.color, (span, own), place);
    match face.lines.through {
        Strike::Double => vec![
            Rect {
                y: line.y - line.height,
                ..line
            },
            Rect {
                y: line.y + line.height,
                ..line
            },
        ],
        Strike::Single | Strike::None => vec![line],
    }
}

/// The two lines of a double underline, from the single underline `single` of the same run on
/// `baseline`, drawn from `line` ([`SingleUnderline`]) and the room of its box `room`
/// ([`UnderlineSeg::room`]). A line with a gap ([`SingleUnderline::gap`]) gives them itself:
/// the upper one is the single line, and the lower one, as thick, lies below it by its
/// thickness and the gap rounded up to whole dots, less a slack of a part of a dot
/// ([`params::UNDERLINE_GAP_SLACK`]). Every other line gives them the box that
/// [`double_box`] places from its form ([`SingleUnderline::form`]).
/// Counts whole device dots in `length`, rounding toward zero.
fn dots_of(device: &Device, length: Length) -> i64 {
    device.count(length, Rounding::TowardZero)
}

fn double_lines(
    device: &Device,
    single: &Rect,
    (baseline, line, room): (Length, SingleUnderline, Option<Length>),
) -> (Rect, Rect) {
    if let Some(gap) = line.gap {
        let lower = Rect {
            y: single.y
                + single.height
                + device.dots(device.count(gap - params::UNDERLINE_GAP_SLACK, Rounding::Up)),
            ..*single
        };
        return (single.clone(), lower);
    }
    let form = line.form;
    let below = dots_of(device, single.y - baseline);
    let thick = dots_of(device, single.height);
    let gap = dots_of(device, device.snap(params::UNDERLINE_DOUBLE_GAP));
    let (upper, each, bottom) = double_box(
        (dots_of(device, -form), below, thick),
        gap,
        room.map(|r| dots_of(device, r)),
    );
    let at = |dots: i64| baseline + device.dots(dots);
    (
        Rect {
            y: at(upper),
            height: device.dots(each),
            ..*single
        },
        Rect {
            y: at(bottom - each),
            height: device.dots(each),
            ..*single
        },
    )
}

/// The box of a double underline in whole dots below the baseline: the upper line's top, each
/// line's thickness and the lower line's bottom, from the single underline of the same run,
/// its form's top `form` dots below the baseline, its top `below` dots below the baseline and
/// `thick` dots thick. The box takes its form from the single line's form: each line is
/// `ceil(s / 2)` thick for a single line `s` thick, the upper one's top lies `ceil(f / 2)` below
/// the baseline for a form `f` below it, and the lower one's bottom lies at the form's bottom,
/// or lower where the lines would lie closer than `gap`. With a `room`, the box reaches no lower
/// than the room or the single line's bottom, whichever is lower: a box that reaches lower
/// rises, its height kept, until its bottom lies there, and where it would then rise above the
/// baseline, it lies from the baseline down to there: each line loses a dot for every three
/// dots, or part of three, by which `2 * each + gap` exceeds that height, and the gap takes the
/// rest, each line at least one dot thick and no thicker than before.
fn double_box(
    (form, below, thick): (i64, i64, i64),
    gap: i64,
    room: Option<i64>,
) -> (i64, i64, i64) {
    let each = thick - thick.div_euclid(2);
    let top = form - form.div_euclid(2);
    let bottom = (form + thick).max(top + 2 * each + gap);
    let Some(room) = room.map(|room| room.max(below + thick)) else {
        return (top, each, bottom);
    };
    if bottom <= room {
        (top, each, bottom)
    } else if bottom - top <= room {
        (room - (bottom - top), each, room)
    } else {
        let parts = params::UNDERLINE_THIN_BOX_PARTS;
        (
            0,
            (room - gap + each).div_euclid(parts).min(each).max(1),
            room,
        )
    }
}

/// The two lines of a double underline: the tops of the upper and the lower line below the
/// baseline, and the thickness of each; and the height of the band that a thick underline, and
/// the heavy kinds, fill from the upper line's top. For one run the band reaches the lower
/// line's top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DoubleLines {
    upper: Length,
    lower: Length,
    each: Length,
    band: Length,
}

impl DoubleLines {
    /// The double underline of one run from its single underline `single` on the baseline of
    /// `at` ([`double_lines`]).
    fn of_run(
        device: &Device,
        single: &Rect,
        at: (Length, SingleUnderline, Option<Length>),
    ) -> Self {
        let baseline = at.0;
        let (upper, lower) = double_lines(device, single, at);
        Self {
            upper: upper.y - baseline,
            lower: lower.y - baseline,
            each: upper.height,
            band: lower.y - upper.y,
        }
    }

    /// The two lines under the span of `single`, a line on `baseline`.
    fn lines(self, single: &Rect, baseline: Length) -> [Rect; 2] {
        [self.upper, self.lower].map(|top| Rect {
            y: baseline + top,
            height: self.each,
            ..*single
        })
    }

    /// The band of a thick underline under the span of `single`, a line on `baseline`.
    fn band(self, single: &Rect, baseline: Length) -> Rect {
        Rect {
            y: baseline + self.upper,
            height: self.band,
            ..*single
        }
    }
}

/// The vertical centerline geometry of a wavy underline below the baseline, derived from the
/// run's [`DoubleLines`] box `[upper, lower + each]` of height `box_h` in whole dots:
///
/// - `top` is `double.upper`;
/// - `amp` is `max(1, floor(box_h / 2) - 1)` for `wave` and `wavyHeavy`, so the centerline
///   oscillates between `top` and `top + amp`;
/// - for `wavyDouble`, two in-phase waves share the band: each has amplitude
///   `double_amp = max(1, floor(amp / 2) - 1)`, separated by
///   `double_gap = max(1, amp - 2 * double_amp)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WaveLines {
    top: Length,
    amp: Length,
    double_amp: Length,
    double_gap: Length,
}

impl WaveLines {
    /// Derives the wave centerline geometry of one run from its double-underline box `double`.
    fn from_double(device: &Device, double: DoubleLines) -> Self {
        let box_h = dots_of(device, double.lower + double.each - double.upper);
        let amp = (box_h.div_euclid(2) - 1).max(1);
        let double_amp = (amp.div_euclid(2) - 1).max(1);
        let double_gap = (amp - 2 * double_amp).max(1);
        Self {
            top: double.upper,
            amp: device.dots(amp),
            double_amp: device.dots(double_amp),
            double_gap: device.dots(double_gap),
        }
    }
}

/// Emits the stroked cubic-spline path items for a wavy underline of `kind` and `color` over
/// `span` on `baseline`.
fn wave_items(
    device: &Device,
    (kind, color): (Underline, Rgb),
    wave: WaveLines,
    span: (Length, Length),
    baseline: Length,
) -> Vec<Item> {
    let x0 = device.snap(span.0);
    let x1 = device.snap(span.1);
    if x1 <= x0 {
        return Vec::new();
    }
    let width = match kind {
        Underline::WavyHeavy => device.snap(params::UNDERLINE_WAVY_HEAVY_WIDTH),
        _ => device.snap(params::UNDERLINE_WAVE_WIDTH),
    };
    let half = width.div_toward_zero(2).max(Length::from_units(1));
    let mut items = Vec::new();
    match kind {
        Underline::WavyDouble => {
            let upper_top = baseline + wave.top;
            let upper_bot = upper_top + wave.double_amp;
            let lower_top = upper_bot + wave.double_gap;
            let lower_bot = lower_top + wave.double_amp;
            for band in [(upper_top, upper_bot), (lower_top, lower_bot)] {
                if let Some(item) = wave_stroke(device, (x0, x1), band, half, color) {
                    items.push(item);
                }
            }
        }
        Underline::Wave | Underline::WavyHeavy => {
            let top = baseline + wave.top;
            let bot = top + wave.amp;
            if let Some(item) = wave_stroke(device, (x0, x1), (top, bot), half, color) {
                items.push(item);
            }
        }
        _ => {}
    }
    items
}

/// Builds one page-phase-locked wavy underline path over snapped `[x0, x1]` oscillating between
/// `(top, bot)` with half-stroke-width `half`.
///
/// Zigzag vertices lie at `x_k = k * UNDERLINE_WAVE_HALF_PERIOD` in whole dots (even `k` at
/// `top`, odd `k` at `bot`), linearly clipped at `x0` and `x1`, smoothed by a cardinal spline
/// (`UNDERLINE_WAVE_SPLINE_PARTS`), and expanded with flat caps and round joins.
fn wave_stroke(
    device: &Device,
    (x0, x1): (Length, Length),
    (top, bot): (Length, Length),
    half: Length,
    color: Rgb,
) -> Option<Item> {
    let hp_dots = dots_of(device, device.snap(params::UNDERLINE_WAVE_HALF_PERIOD)).max(1);
    let x0_dots = dots_of(device, x0);
    let x1_dots = dots_of(device, x1);
    if x1_dots <= x0_dots {
        return None;
    }
    let top_dots = dots_of(device, top);
    let bot_dots = dots_of(device, bot);
    let grid_y = |k: i64| {
        if k.rem_euclid(2) == 0 {
            top_dots
        } else {
            bot_dots
        }
    };
    let interp_y = |x_dots: i64| {
        let k = x_dots.div_euclid(hp_dots);
        let rem = x_dots.rem_euclid(hp_dots);
        let y0 = grid_y(k);
        let y1 = grid_y(k + 1);
        y0 + div_round((y1 - y0) * rem, hp_dots)
    };

    let first_k = x0_dots.div_euclid(hp_dots) + 1;
    let last_k = (x1_dots - 1).div_euclid(hp_dots);
    let mut vertices = Vec::new();
    vertices.push(Point {
        x: x0,
        y: device.dots(interp_y(x0_dots)),
    });
    for k in first_k..=last_k {
        vertices.push(Point {
            x: device.dots(k * hp_dots),
            y: device.dots(grid_y(k)),
        });
    }
    vertices.push(Point {
        x: x1,
        y: device.dots(interp_y(x1_dots)),
    });

    let parts = params::UNDERLINE_WAVE_SPLINE_PARTS;
    let last = vertices.len().saturating_sub(1);
    let mut polyline = Vec::new();
    let &first = vertices.first()?;
    polyline.push(first);
    for i in 0..last {
        let (Some(&prev), Some(&start), Some(&end), Some(&next)) = (
            vertices.get(i.saturating_sub(1)),
            vertices.get(i),
            vertices.get(i + 1),
            vertices.get((i + 2).min(last)),
        ) else {
            break;
        };
        let c1 = Point {
            x: start.x + (end.x - prev.x).div_round(parts),
            y: start.y + (end.y - prev.y).div_round(parts),
        };
        let c2 = Point {
            x: end.x - (next.x - start.x).div_round(parts),
            y: end.y - (next.y - start.y).div_round(parts),
        };
        polyline.extend(stroke::cubic_points([start, c1, c2, end]));
    }
    let commands = wave_ribbon(&polyline, half);
    if commands.is_empty() {
        return None;
    }
    Some(Item::Path(PathItem {
        commands,
        color,
        fill_rule: FillRule::NonZero,
    }))
}

/// Expands a left-to-right curve `points` into a single simple closed outline `half` wide on
/// each side, with flat ends perpendicular to the start and end tangents.
///
/// Using one simple outline rather than overlapping per-segment quads and discs avoids
/// multi-winding over-darkening under analytical anti-aliasing for thin (`0.24 pt`) waves.
/// Inner-side cusp loops on steep heavy waves (`half > radius of curvature`) are trimmed by
/// keeping each side's x-coordinate non-decreasing at crossing points.
fn wave_ribbon(points: &[Point], half: Length) -> Vec<PathCommand> {
    if points.len() < 2 {
        return Vec::new();
    }
    let last = points.len() - 1;
    let mut upper = Vec::with_capacity(points.len());
    let mut lower = Vec::with_capacity(points.len());
    for (i, &p) in points.iter().enumerate() {
        let (Some(&from), Some(&to)) = (
            points.get(i.saturating_sub(1)),
            points.get((i + 1).min(last)),
        ) else {
            continue;
        };
        let dx = i128::from((to.x - from.x).units());
        let dy = i128::from((to.y - from.y).units());
        let len = (dx * dx + dy * dy).isqrt();
        if len == 0 {
            continue;
        }
        let h = i128::from(half.units());
        // Upward normal (smaller y on the page) for left-to-right tangent (dx, dy): (+dy, -dx).
        let nx = Length::from_units(saturated(div_round_i128(dy * h, len)));
        let ny = Length::from_units(saturated(div_round_i128(-dx * h, len)));
        upper.push(Point {
            x: p.x + nx,
            y: p.y + ny,
        });
        lower.push(Point {
            x: p.x - nx,
            y: p.y - ny,
        });
    }
    let upper = trim_cusps(upper, true);
    let lower = trim_cusps(lower, false);
    let Some((&first, rest)) = upper.split_first() else {
        return Vec::new();
    };
    if rest.is_empty() || lower.len() < 2 {
        return Vec::new();
    }
    let mut commands = Vec::with_capacity(upper.len() + lower.len() + 1);
    commands.push(PathCommand::MoveTo(first));
    for &p in rest {
        commands.push(PathCommand::LineTo(p));
    }
    for &p in lower.iter().rev() {
        commands.push(PathCommand::LineTo(p));
    }
    commands.push(PathCommand::Close);
    commands
}

/// Removes inner-side offset cusp loops along a left-to-right offset curve. When `keep_min_y`
/// is true (the upper boundary, where cusps poke downward at troughs), points folded backward in
/// `x` are replaced by the envelope with smaller `y`; when false (the lower boundary, where
/// cusps poke upward at crests), larger `y` is kept.
fn trim_cusps(points: Vec<Point>, keep_min_y: bool) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for p in points {
        while let Some(&prev) = out.last() {
            if p.x >= prev.x {
                break;
            }
            if let Some(&before) = out.len().checked_sub(2).and_then(|idx| out.get(idx)) {
                // Replace a backward fold with its outer-envelope y at the shared x.
                if (keep_min_y && p.y <= prev.y) || (!keep_min_y && p.y >= prev.y) {
                    out.pop();
                    if before.x <= p.x {
                        break;
                    }
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        if let Some(&prev) = out.last()
            && p.x < prev.x
        {
            continue;
        }
        out.push(p);
    }
    out
}

/// The row of dots and dashes of a dotted or dashed kind of underline, as lengths that are on
/// and off in turn from the run's start, and whether the kind is heavy, drawn in the band of a
/// thick underline.
const fn dashes(kind: Underline) -> (&'static [Length], bool) {
    match kind {
        Underline::DottedHeavy => (&params::UNDERLINE_DOTTED, true),
        Underline::Dash => (&params::UNDERLINE_DASH, false),
        Underline::DashedHeavy => (&params::UNDERLINE_DASH, true),
        Underline::DashLong => (&params::UNDERLINE_DASH_LONG, false),
        Underline::DashLongHeavy => (&params::UNDERLINE_DASH_LONG, true),
        Underline::DotDash => (&params::UNDERLINE_DOT_DASH, false),
        Underline::DashDotHeavy => (&params::UNDERLINE_DOT_DASH, true),
        Underline::DotDotDash => (&params::UNDERLINE_DOT_DOT_DASH, false),
        Underline::DashDotDotHeavy => (&params::UNDERLINE_DOT_DOT_DASH, true),
        // A dotted underline, and the kinds that draw no row.
        _ => (&params::UNDERLINE_DOTTED, false),
    }
}

/// The pieces of `band` that `pattern` draws over `span`: lengths on and off in turn from the
/// span's start, each end on the nearest dot, the last piece cut at the span's end.
fn dashed(device: &Device, band: &Rect, span: (Length, Length), pattern: &[Length]) -> Vec<Rect> {
    let mut rects = Vec::new();
    let end = device.snap(span.1);
    let mut at = device.snap(span.0);
    if pattern.iter().all(|&length| length <= Length::ZERO) {
        return rects;
    }
    for (index, &length) in pattern.iter().enumerate().cycle() {
        if at >= end {
            break;
        }
        let next = device.snap(at + length).min(end);
        if index % 2 == 0 && next > at {
            rects.push(Rect {
                x: at,
                width: next - at,
                ..*band
            });
        }
        at = next.max(at + device.dots(1));
    }
    rects
}

/// The top above the baseline and the thickness of a line whose top is `position` font units
/// of `face` above the baseline and which is `thickness` font units thick. Word puts its top
/// and its thickness on whole device dots, and a line is at least one device dot thick.
fn font_line(device: &Device, face: &Face, (position, thickness): (i16, i16)) -> (Length, Length) {
    (
        device.snap(face.scale(i64::from(position))),
        device.line_thickness(face.scale(i64::from(thickness)), LineRounding::Nearest),
    )
}

/// The top above the baseline and the thickness, in whole dots of `device`, of a line of a face
/// whose em of `units_per_em` font units is `pels` dots, from its top `position` above the
/// baseline and its `thickness` in font units: the top above the baseline and the thickness each
/// scaled to the nearest dot, a half up, so that a top below the baseline half a dot between two
/// dots takes the dot nearer the baseline, and at least one dot thick.
fn pixel_line(
    device: &Device,
    (pels, units_per_em): (u16, u16),
    (position, thickness): (i16, i16),
) -> (Length, Length) {
    let (pels, em) = (i64::from(pels), i64::from(units_per_em.max(1)));
    let above = div_round(i64::from(position) * pels, em);
    let thick = div_round(i64::from(thickness) * pels, em).max(1);
    (device.dots(above), device.dots(thick))
}

/// A line of `color` from `start` to `end` whose top lies `above` the baseline and which is
/// `thickness` thick, both in whole dots. Word puts the line's ends on the nearest device dots
/// of the page.
fn span_rect(
    device: &Device,
    color: Rgb,
    ((start, end), baseline): ((Length, Length), Length),
    (above, thickness): (Length, Length),
) -> Rect {
    let top = baseline - above;
    let (start, end) = (device.snap(start), device.snap(end));
    Rect {
        x: start,
        y: top,
        width: end - start,
        height: thickness,
        color,
    }
}

/// The engraved edge of a standard horizontal rule inside the box from `left` to `right` and
/// from `top` to `bottom`: sides `HORIZONTAL_RULE_EDGE` wide, dark along the top and the left,
/// light along the right and the bottom, the top over the corners at the top and the bottom
/// over the corners at the bottom, painted last.
fn engraved_edge(
    (left, right): (Length, Length),
    (top, bottom): (Length, Length),
) -> impl Iterator<Item = Item> {
    let edge = params::HORIZONTAL_RULE_EDGE;
    let [dark, light] = [
        params::HORIZONTAL_RULE_DARK_EDGE,
        params::HORIZONTAL_RULE_LIGHT_EDGE,
    ]
    .map(|[r, g, b]| Rgb { r, g, b });
    let across = right - left;
    let side = bottom - top - edge - edge;
    [
        (left, top, across, edge, dark),
        (left, top + edge, edge, side, dark),
        (right - edge, top + edge, edge, side, light),
        (left, bottom - edge, across, edge, light),
    ]
    .into_iter()
    .filter(|&(_, _, width, height, _)| width > Length::ZERO && height > Length::ZERO)
    .map(|(x, y, width, height, color)| {
        Item::Rect(Rect {
            x,
            y,
            width,
            height,
            color,
        })
    })
}

/// The outline of a straight stroke `thick` wide with butt ends between the two `ends`: the
/// rectangle whose middle line joins them, its corners to the nearest unit. A stroke without
/// length has none.
fn stroke_outline((from, to): (Point, Point), thick: Length) -> Option<Vec<PathCommand>> {
    let dx = i128::from((to.x - from.x).units());
    let dy = i128::from((to.y - from.y).units());
    let len = i128::try_from((dx * dx + dy * dy).unsigned_abs().isqrt()).unwrap_or(0);
    if len <= 0 {
        return None;
    }
    let half = i128::from(thick.div_toward_zero(2).units());
    let scale = |v: i128| {
        let num = v * half;
        let rounded = if num >= 0 {
            (num + len / 2) / len
        } else {
            (num - len / 2) / len
        };
        Length::from_units(i64::try_from(rounded).unwrap_or(0))
    };
    let (nx, ny) = (scale(-dy), scale(dx));
    // Each end moved half the width to one side of the stroke, and to the other.
    let left = |end: Point| Point {
        x: end.x + nx,
        y: end.y + ny,
    };
    let right = |end: Point| Point {
        x: end.x - nx,
        y: end.y - ny,
    };
    Some(vec![
        PathCommand::MoveTo(left(from)),
        PathCommand::LineTo(left(to)),
        PathCommand::LineTo(right(to)),
        PathCommand::LineTo(right(from)),
        PathCommand::Close,
    ])
}

#[cfg(test)]
mod tests {
    use f_office_paint::{Item, Rect, Rgb};
    use f_office_units::Length;

    use super::{
        DoubleLines, UnderlineSeg, WaveLines, dashed, double_box, double_lines, pixel_line,
        unified_double, unified_wave, wave_items,
    };
    use crate::grid::Device;
    use crate::layout::decisions::SingleUnderline;
    use crate::params;
    use crate::props::{Strike, Underline};
    use crate::quirks::UnderlineForms;
    use crate::text::RunLines;

    /// A device of 600 dots per inch, whose dot is 0.12 pt.
    fn device() -> Device {
        Device::per_inch(600).unwrap()
    }

    /// A single underline from 0 to 72 pt, `below` dots below the baseline 0 and `thick` dots
    /// thick.
    fn single(below: i64, thick: i64) -> Rect {
        let dot = device().dots(1);
        Rect {
            x: Length::ZERO,
            y: dot * below,
            width: Length::from_points(72).unwrap(),
            height: dot * thick,
            color: Rgb::BLACK,
        }
    }

    /// The top and the thickness of a rectangle in dots.
    fn band(rect: &Rect) -> (i64, i64) {
        let dot = device().dots(1).units();
        (rect.y.units() / dot, rect.height.units() / dot)
    }

    /// The place of a double underline's box on the baseline 0, its single line's form `form`
    /// dots below the baseline, with a `room` in dots.
    fn at(form: i64, room: Option<i64>) -> (Length, SingleUnderline, Option<Length>) {
        let dot = device().dots(1);
        let line = SingleUnderline {
            form: -(dot * form),
            ..SingleUnderline::default()
        };
        (Length::ZERO, line, room.map(|room| dot * room))
    }

    /// The place of the double underline of a line that carries the gap `twips` on the
    /// baseline 0, with a `room` of 4 dots that it does not take.
    fn at_gap(twips: i64) -> (Length, SingleUnderline, Option<Length>) {
        let line = SingleUnderline {
            gap: Length::from_twips(twips),
            ..SingleUnderline::default()
        };
        (Length::ZERO, line, Some(device().dots(4)))
    }

    /// The band of the thick underline of one run on the baseline of `at`.
    fn thick_line(
        device: &Device,
        single: &Rect,
        at: (Length, SingleUnderline, Option<Length>),
    ) -> Rect {
        DoubleLines::of_run(device, single, at).band(single, at.0)
    }

    /// A segment of a double underline on the baseline 0, `width` points wide, whose single
    /// line lies `below` dots below the baseline and is `thick` dots thick, with the form of its
    /// box `form` dots below the baseline and the gap `gap` in twips.
    fn seg(width: i64, (below, thick): (i64, i64), form: i64, gap: Option<i64>) -> UnderlineSeg {
        let dot = device().dots(1);
        UnderlineSeg {
            kind: Underline::Double,
            color: Rgb::BLACK,
            span: (Length::ZERO, Length::from_points(width).unwrap()),
            baseline: Length::ZERO,
            single: SingleUnderline {
                line: (-(dot * below), dot * thick),
                form: -(dot * form),
                gap: gap.and_then(Length::from_twips),
            },
            room: None,
            rise: Length::ZERO,
        }
    }

    #[test]
    fn averages_the_double_lines_of_each_run_of_a_joined_line() {
        // A run whose line carries a gap: 36 dots below and 10 thick, a gap of 24 twips, 10
        // dots; its lines lie at 36 and 56, 10 apart. A run of a box: 21 below and 10 thick, the
        // form at 21; each line 5 thick, the box from 11 to 31, its lines at 11 and 26, 10 apart.
        let joined = [seg(20, (36, 10), 36, Some(24)), seg(10, (21, 10), 21, None)];
        let lines = unified_double(&device(), &joined, (Length::ZERO, Length::ZERO));
        let dot = device().dots(1);
        // By the widths, 2 to 1: the upper line at 27.67, each 8.33 thick, 10 apart; the lower
        // line at 28 + 8 + 10. A thick line's band of 20 and 15 dots: 18.33, 18.
        assert_eq!(
            lines,
            DoubleLines {
                upper: dot * 28,
                lower: dot * 46,
                each: dot * 8,
                band: dot * 18,
            }
        );
        // Spaces of 10 and 8 dots, 1 to 2: 8.67, 9 dots.
        let spaced = [seg(10, (36, 10), 36, Some(24)), seg(20, (12, 6), 12, None)];
        let lines = unified_double(&device(), &spaced, (Length::ZERO, Length::ZERO));
        // The box of the second: each 3, from 6 to max(18, 6 + 6 + 8) = 20, its lines at 6 and
        // 17, 8 apart. Upper (36 + 2 * 6) / 3 = 16; each (10 + 6) / 3 = 5.33, 5; the band of a
        // thick line (20 + 2 * 11) / 3 = 14, one dot less than the lower line's top less the
        // upper one's.
        assert_eq!(
            lines,
            DoubleLines {
                upper: dot * 16,
                lower: dot * (16 + 5 + 9),
                each: dot * 5,
                band: dot * 14,
            }
        );
        // One run keeps its own lines.
        let own = unified_double(&device(), &joined[..1], (Length::ZERO, Length::ZERO));
        assert_eq!(
            (own.upper, own.lower, own.each),
            (dot * 36, dot * 56, dot * 10)
        );
    }

    #[test]
    fn draws_the_double_and_thick_lines_of_a_line_with_a_gap_from_the_line_itself() {
        // FangSong at 10.5 pt: the line 12 dots below and 5 thick, its gap 11 twips, 4.58 dots,
        // 5 rounded up. The upper line is the single line, the lower one lies 10 dots lower.
        let (upper, lower) = double_lines(&device(), &single(12, 5), at_gap(11));
        assert_eq!((band(&upper), band(&lower)), ((12, 5), (22, 5)));
        // At 22 pt: 9 thick, a gap of 22 twips, 9.17 dots, 10 rounded up.
        let (upper, lower) = double_lines(&device(), &single(22, 9), at_gap(22));
        assert_eq!((band(&upper), band(&lower)), ((22, 9), (41, 9)));
        // The thick line fills the band from the upper line's top to the lower line's top.
        assert_eq!(
            band(&thick_line(&device(), &single(22, 9), at_gap(22))),
            (22, 19)
        );
        // At 17 pt: 7 thick, a gap of 17 twips, 7.08 dots, a twelfth of a dot past 7: it keeps 7.
        let (upper, lower) = double_lines(&device(), &single(27, 7), at_gap(17));
        assert_eq!((band(&upper), band(&lower)), ((27, 7), (41, 7)));
    }

    #[test]
    fn puts_a_double_underline_in_a_box_from_half_the_single_lines_place() {
        // A single line 10 dots below the baseline and 6 thick: each line 3 thick, the upper
        // one at 5, and the lower one moved down to keep the gap of 8 dots.
        let (upper, lower) = double_lines(&device(), &single(10, 6), at(10, None));
        assert_eq!((band(&upper), band(&lower)), ((5, 3), (16, 3)));
        // 22 dots below and 10 thick: the lower line ends at the single line's bottom.
        let (upper, lower) = double_lines(&device(), &single(22, 10), at(22, None));
        assert_eq!((band(&upper), band(&lower)), ((11, 5), (27, 5)));
        // A thick line reaches from the upper line's top to the lower line's top.
        assert_eq!(
            band(&thick_line(&device(), &single(10, 6), at(10, None))),
            (5, 11)
        );
        assert_eq!(
            band(&thick_line(&device(), &single(22, 10), at(22, None))),
            (11, 16)
        );
        assert_eq!(
            device().snap(params::UNDERLINE_DOUBLE_GAP),
            device().dots(1) * 8
        );
    }

    #[test]
    fn lifts_a_double_underlines_box_into_its_room() {
        // Arial bold at 10 pt: the single line 9 dots below and 9 thick, a room of 19 dots. The
        // form's box from 5 to 23 rises by 4, its height kept.
        assert_eq!(double_box((9, 9, 9), 8, Some(19)), (1, 5, 19));
        assert_eq!(double_box((9, 9, 9), 8, None), (5, 5, 23));
        // A room that the form's box fits keeps the form.
        assert_eq!(double_box((9, 9, 6), 8, Some(20)), (5, 3, 19));
        // A room above the single line's bottom ends at the single line's bottom.
        assert_eq!(double_box((12, 12, 2), 8, Some(11)), (4, 1, 14));
        // The thick line keeps its place in the box.
        assert_eq!(
            band(&thick_line(&device(), &single(9, 9), at(9, Some(19)))),
            (1, 13)
        );
    }

    #[test]
    fn takes_a_double_underlines_box_from_the_single_lines_form() {
        // Courier New bold at 9.5 pt: the single line's form 18 dots below and 8 thick, raised to
        // 16 below to end at the room of 24 dots. The form's box from 9 to 26 rises by 2, to
        // 7; the box of the raised line would lie from 8.
        assert_eq!(double_box((18, 16, 8), 8, Some(24)), (7, 4, 24));
        // At 12.5 pt: the form 24 below and 10 thick, the room 31; the box from 12 to 34 rises
        // by 3.
        assert_eq!(double_box((24, 21, 10), 8, Some(31)), (9, 5, 31));
        let (upper, lower) = double_lines(&device(), &single(16, 8), at(18, Some(24)));
        assert_eq!((band(&upper), band(&lower)), ((7, 4), (20, 4)));
    }

    #[test]
    fn thins_a_double_underline_whose_box_its_room_cannot_hold() {
        // A box that the room cannot hold lies from the baseline to the room's end, with thinner
        // lines: a box of 2-dot lines, 12 dots deep, is one dot too deep for 11 dots of room, so
        // each line loses a dot and the gap grows to 9; one of 4-dot lines in 15 dots likewise.
        assert_eq!(double_box((5, 5, 4), 8, Some(11)), (0, 1, 11));
        assert_eq!(double_box((7, 7, 7), 8, Some(15)), (0, 3, 15));
        // A box of 3-dot lines, 14 dots deep, is three dots too deep for 11: each line and the
        // gap lose one dot.
        assert_eq!(double_box((4, 4, 5), 8, Some(11)), (0, 2, 11));
        // Snap ITC at 4.5 pt: a box of 4-dot lines, 16 dots deep, is six dots too deep for its
        // room of 10, so each line and the gap lose two.
        assert_eq!(double_box((5, 3, 7), 8, Some(10)), (0, 2, 10));
        // Each line is at least one dot thick.
        assert_eq!(double_box((3, 3, 3), 8, Some(8)), (0, 1, 8));
    }

    #[test]
    fn scales_a_faces_line_at_whole_pixels_per_em() {
        let dot = device().dots(1);
        // 217 and 150 units of an em of 2048 at 79 pixels per em are 8.37 and 5.79 pixels.
        assert_eq!(
            pixel_line(&device(), (79, 2048), (-217, 150)),
            (-(dot * 8), dot * 6)
        );
        // A top 12.5 pixels below the baseline lies at 12, nearer the baseline, and a line
        // keeps at least one dot.
        assert_eq!(
            pixel_line(&device(), (25, 2048), (-1024, 1)),
            (-(dot * 12), dot)
        );
        // A thickness of 12.5 pixels rounds up.
        assert_eq!(
            pixel_line(&device(), (25, 2048), (-1024, 1024)),
            (-(dot * 12), dot * 13)
        );
    }

    #[test]
    fn draws_a_row_of_dots_from_the_runs_start_and_cuts_the_last_at_its_end() {
        let ten = Length::from_points(10).unwrap();
        let dots = dashed(
            &device(),
            &single(10, 6),
            (Length::ZERO, ten),
            &params::UNDERLINE_DOTTED,
        );
        let dot = device().dots(1).units();
        let pieces: Vec<(i64, i64)> = dots
            .iter()
            .map(|rect| (rect.x.units() / dot, (rect.x + rect.width).units() / dot))
            .collect();
        // 1.44 pt is 12 dots on and 12 off; 10 pt is 83 and a third dots, 83 on the device.
        assert_eq!(pieces, [(0, 12), (24, 36), (48, 60), (72, 83)]);
    }

    #[test]
    fn draws_every_kind_as_a_single_line_unless_the_target_draws_each_form() {
        let drawn = |lines, forms| {
            crate::text::ShaperSettings::base_with(|p| p.with_variant(forms))
                .run_lines(lines, false)
        };
        let lines = |kind, forms| drawn((Some(kind), Some(Strike::Double)), forms);
        let all_single = lines(Underline::DotDash, UnderlineForms::AllSingle);
        assert_eq!(
            (all_single.under, all_single.through),
            (Underline::Single, Strike::Single)
        );
        let by_kind = lines(Underline::DotDash, UnderlineForms::ByKind);
        assert_eq!(
            (by_kind.under, by_kind.through),
            (Underline::DotDash, Strike::Double)
        );
        // Waves keep their own kind under ByKind and stay single under AllSingle; no line stays none.
        assert_eq!(
            lines(Underline::Wave, UnderlineForms::ByKind).under,
            Underline::Wave
        );
        assert_eq!(
            lines(Underline::WavyHeavy, UnderlineForms::ByKind).under,
            Underline::WavyHeavy
        );
        assert_eq!(
            lines(Underline::WavyDouble, UnderlineForms::ByKind).under,
            Underline::WavyDouble
        );
        assert_eq!(
            lines(Underline::WavyDouble, UnderlineForms::AllSingle).under,
            Underline::Single
        );
        assert_eq!(
            drawn((None, Some(Strike::None)), UnderlineForms::ByKind),
            RunLines::default()
        );
    }

    #[test]
    fn derives_wave_and_wavy_double_bands_from_double_box() {
        let dev = device();
        let dot = dev.dots(1).units();
        let dots_of = |l: Length| l.units() / dot;
        let check = |upper: i64, box_h: i64, exp: (i64, i64, i64, i64)| {
            let dbl = DoubleLines {
                upper: dev.dots(upper),
                lower: dev.dots(upper + box_h - 2),
                each: dev.dots(2),
                band: dev.dots(box_h - 2),
            };
            let w = WaveLines::from_double(&dev, dbl);
            assert_eq!(
                (
                    dots_of(w.top),
                    dots_of(w.amp),
                    dots_of(w.double_amp),
                    dots_of(w.double_gap),
                ),
                exp,
                "upper={upper} box_h={box_h}"
            );
        };
        // Small boxes clamp double_amp and double_gap to 1 dot:
        check(0, 7, (0, 2, 1, 1));
        check(9, 9, (9, 3, 1, 1));
        // Typical Latin and East Asian boxes (8 to 72 pt):
        check(4, 12, (4, 5, 1, 3));
        check(5, 14, (5, 6, 2, 2));
        check(12, 15, (12, 6, 2, 2));
        check(6, 16, (6, 7, 2, 3));
        check(22, 28, (22, 13, 5, 3));
        check(27, 56, (27, 27, 12, 3));
    }

    fn path_y_bounds_in_dots(item: &Item, dot: i64) -> (i64, i64) {
        let Item::Path(path) = item else {
            panic!("expected path item");
        };
        let mut min_y = i64::MAX;
        let mut max_y = i64::MIN;
        for cmd in &path.commands {
            for p in cmd.points() {
                min_y = min_y.min(p.y.units());
                max_y = max_y.max(p.y.units());
            }
        }
        (min_y / dot, max_y / dot)
    }

    #[test]
    fn emits_one_or_two_paths_for_wave_kinds_locked_to_page_grid() {
        let dev = device();
        let wave = WaveLines {
            top: dev.dots(5),
            amp: dev.dots(6),
            double_amp: dev.dots(2),
            double_gap: dev.dots(2),
        };
        let baseline = dev.dots(100);
        let span = (dev.dots(600), dev.dots(650));
        let single_wave = wave_items(&dev, (Underline::Wave, Rgb::BLACK), wave, span, baseline);
        assert_eq!(single_wave.len(), 1);
        assert_eq!(
            wave_items(
                &dev,
                (Underline::WavyHeavy, Rgb::BLACK),
                wave,
                span,
                baseline
            )
            .len(),
            1
        );
        assert_eq!(
            wave_items(
                &dev,
                (Underline::WavyDouble, Rgb::BLACK),
                wave,
                span,
                baseline
            )
            .len(),
            2
        );
        // Centerline [105..111] +/- 1 dot = [104..112].
        assert_eq!(
            path_y_bounds_in_dots(&single_wave[0], dev.dots(1).units()),
            (104, 112)
        );
    }

    #[test]
    fn emits_steep_heavy_wave_within_stroke_bounds() {
        let dev = device();
        let steep = WaveLines {
            top: dev.dots(27),
            amp: dev.dots(27),
            double_amp: dev.dots(12),
            double_gap: dev.dots(3),
        };
        let items = wave_items(
            &dev,
            (Underline::WavyHeavy, Rgb::BLACK),
            steep,
            (dev.dots(600), dev.dots(650)),
            dev.dots(100),
        );
        assert_eq!(items.len(), 1);
        // Centerline [127..154] +/- 4 dots = [123..158].
        assert_eq!(
            path_y_bounds_in_dots(&items[0], dev.dots(1).units()),
            (123, 158)
        );
    }

    #[test]
    fn unifies_joined_wave_segments_by_width_weight() {
        let dev = device();
        let dot = dev.dots(1).units();
        let dots_of = |l: Length| l.units() / dot;
        // Two segments on the same baseline:
        // - seg A (width 40 pt): single (7, 3) -> double box [4..16] (h=12) -> wave (4, amp=5, a2=1, gap=3)
        // - seg B (width 80 pt): single (13, 9) -> double box [7..25] (h=18) -> wave (7, amp=8, a2=3, gap=2)
        // Width-weighted: top=6, amp=7, double_amp=2, double_gap=2 (not gap=3 from amp=7 alone).
        let joined = [seg(40, (7, 3), 7, None), seg(80, (13, 9), 13, None)];
        let joined = unified_wave(&dev, &joined, (Length::ZERO, Length::ZERO));
        assert_eq!(
            (
                dots_of(joined.top),
                dots_of(joined.amp),
                dots_of(joined.double_amp),
                dots_of(joined.double_gap),
            ),
            (6, 7, 2, 2)
        );
    }
}
