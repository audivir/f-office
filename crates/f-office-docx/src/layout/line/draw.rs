//! Drawing a line: its glyph runs, where the PDF writer draws each glyph, and its inline
//! pictures, drawings and leaders.

use f_office_paint::{
    FillRule, Glyph as PaintGlyph, GlyphRun, Group, GroupPlaces, Item, Join, Outline, PathItem,
    Point, Turn,
};
use f_office_units::Length;
use f_office_units::scale::THOUSANDTHS;

use super::Origin;
use super::aligned_tabs::TabTexts;
use super::bold_outline::BoldOutline;
use super::rules;
use super::shadow_path::{self, DevicePlace};
use super::shift::{inner_mark_shrink_leading, inner_mark_shrink_trailing};
use crate::character_class::CharacterClass;
use crate::grid::{self, Device, Exact, Rounding};
use crate::item_sources::{Figure, ItemSource, LanguageId, RunRange};
use crate::layout::floating::Size;
use crate::layout::horizontal_runs::{self, HorizontalPlace};
use crate::layout::metafile::PictureCut;
use crate::layout::table::after;
use crate::layout::{CellGlyphs, Layout, TurnedGlyphs, Within, decisions};
use crate::lines::{Line, Piece, Placed, Step, is_space, is_trailing_space};
use crate::params;
use crate::props::TabKind;
use crate::text::BoldDrawing;
use crate::text::{
    DrawnTextFill, Face, FaceIndex, FontSide, HorizontalPart, LINE_END_HYPHEN, NON_BREAKING_HYPHEN,
    TextRelief,
};

mod language_parts;
mod split;

use language_parts::LanguageParts;
use split::{SplitEdge, SplitRuns};

/// The visual order of a line's pieces as [`crate::layout::bidi::visual`] produced it, along
/// with the logical (reading-order) bounds that decide which spaces a justified line stretches.
#[derive(Clone, Copy)]
pub(super) struct VisualOrder<'a> {
    /// For each piece in visual order, whether it lies at a right-to-left bidi level (empty
    /// when every piece is left to right).
    pub(super) rtl: &'a [bool],
    /// For each piece in visual order, its resolved UAX 9 bidi level (`0` for left-to-right
    /// base, `1` for right-to-left, `2` for embedded left-to-right inside right-to-left, etc.;
    /// empty when every piece lies at level `0`).
    pub(super) levels: &'a [u8],
    /// How many pieces at the start of the visual line hold its written text.
    pub(super) written: usize,
    /// For each visual piece, its index in the logical (reading-order) line; empty when visual
    /// order equals logical order.
    pub(super) logical: &'a [usize],
    /// `(first_stretched, last_visible)` of the logical (reading-order) line, before bidi
    /// reordering.
    pub(super) stretched_bounds: (usize, Option<usize>),
    /// In a right-to-left paragraph, how many pieces at the visual end are the line's spaces
    /// at its end, in reading order; none in a left-to-right paragraph.
    pub(super) end_spaces: usize,
}

impl VisualOrder<'_> {
    /// Visual order for a purely left-to-right line whose visual and logical orders match.
    pub(super) fn ltr(line: &Line) -> Self {
        Self {
            rtl: &[],
            levels: &[],
            written: line.written(),
            logical: &[],
            stretched_bounds: (line.first_stretched(), line.last_visible()),
            end_spaces: 0,
        }
    }

    fn level(self, visual_index: usize) -> u8 {
        self.levels.get(visual_index).copied().unwrap_or(0)
    }

    fn logical_index(self, visual_index: usize) -> usize {
        self.logical
            .get(visual_index)
            .copied()
            .unwrap_or(visual_index)
    }

    fn is_adjusted(self, piece: &Piece, visual_index: usize, shrinking: bool) -> bool {
        Line::is_adjusted_space(
            piece,
            self.logical_index(visual_index),
            self.stretched_bounds,
            shrinking,
        )
    }

    fn is_stretched(self, piece: &Piece, visual_index: usize) -> bool {
        self.is_adjusted(piece, visual_index, false)
    }
}

impl Layout<'_> {
    /// Whether the glyph at `place` starts a piece of its paragraph's text, counted from
    /// `from`, and with it a new text object. When `self.text_piece_length` is `None`
    /// (pre-mode-15 shaded or bordered paragraph), no piece starts a text object.
    fn starts_piece(&self, place: crate::text::TextPlace, from: (u32, u32)) -> bool {
        self.text_piece_length
            .is_some_and(|length| place.starts_piece(from, length))
    }

    /// Whether the PDF writer counts `glyph` as the start of a run of text in reading order: at
    /// a run of the document, at a piece of its paragraph's text counted from `from`, and
    /// after a format character that the shaper leaves out where the target starts a text
    /// object there.
    fn starts_text(&self, glyph: &crate::text::Glyph, from: (u32, u32)) -> bool {
        self.device.writer_run_start(
            glyph.starts_run || self.starts_piece(glyph.place, from),
            glyph.left_out_before,
        )
    }

    /// Draws a line of a paragraph from `origin`, in the visual order of its paragraph's
    /// direction.
    pub(super) fn emit_visual(
        &mut self,
        line: &Line,
        origin: &Origin,
    ) -> (DrawnSteps, Option<Length>) {
        let stretched_bounds = (line.first_stretched(), line.last_visible());
        let units = decisions::mixed_run_units(&self.context.quirks);
        let visual = crate::layout::bidi::visual(line, origin.right_to_left.is_some(), units);
        let order = VisualOrder {
            rtl: &visual.right_to_left,
            levels: &visual.levels,
            written: visual.written,
            logical: &visual.order,
            stretched_bounds,
            end_spaces: visual.end_spaces,
        };
        let (mut drawn, end) = self.emit(&visual.line, order, origin);
        drawn.order = visual.order;
        (drawn, end)
    }

    /// Draws the pieces of a line in visual order from `origin`, where `order` gives each
    /// piece's bidi direction, the written piece count, and the logical stretched-space bounds.
    /// Returns what lies before each glyph that it draws and the glyph's character spacing,
    /// with the place where the device's steps end the line's written text (`None` on a
    /// target that keeps the PDF writer's steps). The glyph places count in `Length` up to the
    /// writer's steps ([`drawn_x`]) and the device's steps ([`EdgeGlyphs`]), which count in
    /// half-EMUs as the grid does.
    pub(super) fn emit(
        &mut self,
        line: &Line,
        order: VisualOrder<'_>,
        origin: &Origin,
    ) -> (DrawnSteps, Option<Length>) {
        let tabs = self.tab_texts(line, order, origin);
        let (drawn, end, _) = self.emit_with(line, order, origin, tabs);
        (drawn, end)
    }

    /// Tells the device's steps where `glyph`, whose exact place is `x` and whose advance is
    /// `advance`, goes where they start again before it or step from the glyph before in
    /// another way: when it enters a `w:fitText` span ([`Self::step_fit_text_start`]), when it
    /// is the first glyph of an equation's math text after spaces of the equation
    /// ([`Self::step_equation_space`]), and when it follows a glyph of the same equation's math
    /// text ([`Self::step_equation_run`]).
    fn step_glyph_start(&self, edge_steps: &mut EdgeGlyphs, glyph: &crate::text::Glyph) {
        Self::step_fit_text_start(edge_steps, glyph.fit_text);
        self.step_equation_run(edge_steps, glyph);
        self.step_equation_space(edge_steps, glyph);
    }

    /// Tells the device's steps how `glyph` steps when it is a glyph of an equation (math text or
    /// `m:nor`) after another glyph of the equation's run (`Device::in_equation_run`), and keeps
    /// in `edge_steps` where the glyph stands in the run. A run starts at an equation glyph after
    /// other text, after a space of the equation, at the line's first glyph or where the steps
    /// start again; the whole dots, a half up, by which its first glyph lies from its exact place
    /// give the frame of its later glyphs.
    fn step_equation_run(&self, edge_steps: &mut EdgeGlyphs, glyph: &crate::text::Glyph) {
        if edge_steps.run == EquationRun::First
            && let Some((exact, at)) = edge_steps.edge.last_placed()
        {
            let shift = self.device.count(at - exact, crate::grid::Rounding::HalfUp);
            edge_steps.run = EquationRun::After(self.device.dots(shift));
        }
        let kind = self.drawn_kind(glyph);
        let in_equation = matches!(
            kind,
            DrawnBefore::Equation | DrawnBefore::NormalMath | DrawnBefore::EquationTypedSpace
        );
        let cur_delimiter = if in_equation {
            self.shaper
                .faces()
                .get(glyph.face)
                .map_or(crate::props::MathDelimiter::None, |face| {
                    face.math.delimiter
                })
        } else {
            crate::props::MathDelimiter::None
        };
        let prev_delimiter = std::mem::replace(&mut edge_steps.prev_math_delimiter, cur_delimiter);
        let prev_phantom_exit = std::mem::replace(
            &mut edge_steps.prev_phantom_edge,
            if in_equation {
                glyph.math_marks.phantom_edge()
            } else {
                crate::text::PhantomEdge::None
            },
        )
        .is_exit();
        let cur_phantom_enter = in_equation && glyph.math_marks.phantom_edge().is_enter();
        let prev_italic = std::mem::replace(
            &mut edge_steps.prev_math_italic,
            if in_equation {
                glyph.math_italic
            } else {
                Length::ZERO
            },
        );
        edge_steps.run = match (in_equation, edge_steps.before, edge_steps.run) {
            (
                true,
                DrawnBefore::Equation | DrawnBefore::NormalMath | DrawnBefore::EquationTypedSpace,
                EquationRun::After(shift),
            ) => {
                let entering_typed_space = kind == DrawnBefore::EquationTypedSpace
                    && edge_steps.before != DrawnBefore::EquationTypedSpace;
                let leaving_typed_space = kind != DrawnBefore::EquationTypedSpace
                    && edge_steps.before == DrawnBefore::EquationTypedSpace;
                let boundary = Self::equation_boundary(
                    (prev_delimiter, cur_delimiter),
                    (entering_typed_space, leaving_typed_space),
                    (cur_phantom_enter, prev_phantom_exit),
                );
                let script_lead = edge_steps.take_script_lead();
                self.device.in_equation_run(
                    &mut edge_steps.edge,
                    crate::grid::EquationRunStep {
                        shift,
                        prev_delimiter: prev_delimiter != crate::props::MathDelimiter::None,
                        prev_italic,
                        boundary,
                        script_lead,
                    },
                );
                EquationRun::After(shift)
            }
            (true, _, _) => EquationRun::First,
            (false, _, _) => EquationRun::Outside,
        };
    }

    /// Selects the boundary rule for stepping between `prev_delimiter` and `cur_delimiter`
    /// across typed-space and phantom transitions inside an equation run.
    fn equation_boundary(
        (prev_delimiter, cur_delimiter): (crate::props::MathDelimiter, crate::props::MathDelimiter),
        (entering_typed_space, leaving_typed_space): (bool, bool),
        (cur_phantom_enter, prev_phantom_exit): (bool, bool),
    ) -> crate::grid::EquationBoundary {
        use crate::grid::EquationBoundary;
        use crate::props::MathDelimiter;
        if cur_delimiter == MathDelimiter::FuncOpen || cur_phantom_enter {
            EquationBoundary::SnapExact
        } else if entering_typed_space {
            EquationBoundary::ClampOrSnapItalic
        } else if cur_delimiter.is_open()
            || prev_delimiter == MathDelimiter::Close
            || leaving_typed_space
        {
            EquationBoundary::ClampForward
        } else if prev_phantom_exit {
            EquationBoundary::ClampAfterItalic
        } else {
            EquationBoundary::None
        }
    }

    /// Snaps the next glyph to the nearest exact device dot when entering a `w:fitText` span
    /// `current`, and keeps the span in `edge_steps`.
    fn step_fit_text_start(edge_steps: &mut EdgeGlyphs, current: Option<std::num::NonZeroU16>) {
        if current != edge_steps.fit_text && current.is_some() {
            edge_steps.edge.at_nearest_exact();
        }
        edge_steps.fit_text = current;
    }

    /// Tells the device's steps where `glyph` goes when it is the first glyph of an equation
    /// (math text or `m:nor`) after spaces of the equation (`Device::after_equation_spaces`) or
    /// after other text (`Device::after_text`), and keeps in `edge_steps` what `glyph` is.
    fn step_equation_space(&self, edge_steps: &mut EdgeGlyphs, glyph: &crate::text::Glyph) {
        let drawn = self.drawn_kind(glyph);
        let edge = &mut edge_steps.edge;
        match (std::mem::replace(&mut edge_steps.before, drawn), drawn) {
            (
                DrawnBefore::EquationAutoSpace,
                DrawnBefore::Equation | DrawnBefore::NormalMath | DrawnBefore::EquationTypedSpace,
            ) => {
                self.device.after_equation_spaces(edge);
            }
            (
                DrawnBefore::Text | DrawnBefore::Nothing,
                DrawnBefore::Equation
                | DrawnBefore::EquationAutoSpace
                | DrawnBefore::EquationTypedSpace
                | DrawnBefore::NormalMath,
            ) => {
                edge_steps.equation = self.device.after_text(edge).map(|before| EquationSteps {
                    before,
                    first: None,
                });
            }
            _ => {}
        }
    }

    /// What `glyph` is for the steps around an equation: a glyph of an equation's math text, an
    /// automatic or typed breakable space of it, normal text (`m:nor`) inside an equation, or
    /// other text outside an equation.
    fn drawn_kind(&self, glyph: &crate::text::Glyph) -> DrawnBefore {
        let math = self.shaper.faces().get(glyph.face).map(|face| face.math);
        DrawnBefore::of(
            math,
            glyph.ch.is_whitespace(),
            glyph.equation_text == crate::text::EquationText::TypedSpace,
        )
    }

    /// Ends the equation that the steps go across as one piece of whole dots
    /// (`Device::after_text`) where `glyph`, whose exact place is `x`, is the first
    /// glyph of other text after it, before anything else tells the steps about `glyph`.
    fn step_equation_end(
        &self,
        edge_steps: &mut EdgeGlyphs,
        glyph: &crate::text::Glyph,
        x: Length,
    ) {
        edge_steps.note_equation_start();
        if matches!(
            edge_steps.before,
            DrawnBefore::Equation
                | DrawnBefore::EquationAutoSpace
                | DrawnBefore::EquationTypedSpace
                | DrawnBefore::NormalMath
        ) && self.drawn_kind(glyph) == DrawnBefore::Text
        {
            edge_steps.end_equation(&self.device, x);
        }
    }

    /// Builds the [`EdgeGlyphs`] state for a line, dropping the horizontal page-start offset
    /// inside turned table cells whose along-line axis turns onto the page's vertical axis.
    fn edge_glyphs_for_line(
        &self,
        line: &Line,
        order: VisualOrder<'_>,
        origin: &Origin,
        tabs: TabTexts,
    ) -> EdgeGlyphs {
        let mut edge_steps = EdgeGlyphs::of_line(&self.device, (origin, line, order), tabs);
        if self.column.cell.is_some()
            && matches!(self.column.within, Within::TurnedFrame(..))
            && decisions::page_dots_turn(&self.context.quirks, ()).is_some()
        {
            edge_steps.without_start_offset();
        }
        edge_steps
    }

    /// Draws the pieces of a line as [`Self::emit`] does, where `tabs` finds or places the
    /// text after its tabs to right and center stops, and returns it with what `emit` returns.
    pub(super) fn emit_with(
        &mut self,
        line: &Line,
        order: VisualOrder<'_>,
        origin: &Origin,
        tabs: TabTexts,
    ) -> (DrawnSteps, Option<Length>, TabTexts) {
        let (rtl, written) = (order.rtl, order.written);
        self.east_asian_axis = self.east_asian_axis(line);
        // A run's fill and lines span the glyphs before the spaces at the line's visual end.
        let spanned = line.written();
        let (run, drawn): (Option<RunBuilder>, Option<Drawn>) = (None, None);
        let objects = grid::TextObjects::default();
        let mut edge_steps = self.edge_glyphs_for_line(line, order, origin, tabs);
        let (steps, parts) = (Steps::default(), LigatureParts::default());
        let departures = self.width_departures(line, order, origin.space_extra);
        let exact = self.line_exact_places(line, order, origin, &departures);
        let line_marks = self.open_line_marks(line, &exact, origin);
        edge_steps.left_ends = self.left_end_spaces(line, (order, &exact), origin, &edge_steps);
        let trailing = self.trailing_space(line, (&exact, rtl), origin);
        let stretches = self.right_to_left_stretches(line, &exact, order, origin.mark);
        let device_stretches =
            self.ltr_device_stretches(line, order, origin, &exact, (&edge_steps, &stretches));
        let marks = self.object_marks(line, (rtl, &stretches), origin, &edge_steps);
        let stretches = stretches.into_iter().peekable();
        let from_right = RightToLeftPlaces::of(line.placed.len());
        self.glyph_places.clear();
        // Whether the glyph before lies in right-to-left text, and whether it starts a run or
        // a piece of the text.
        let before: Option<(bool, bool)> = None;
        // A run that waits for the place of the next run's first glyph ([`Self::end_run`]).
        let to_next = decisions::run_marks_follow_steps(&self.context.quirks, rtl.contains(&true));
        let ended_before: Option<RunBuilder> = None;
        let ctx = LineEmitCtx {
            line,
            order,
            origin,
            exact: exact.as_slice(),
            written,
            spanned,
            to_next,
            trailing,
            marks: &marks,
        };
        let mut st = LineEmitState {
            edge_steps,
            steps,
            objects,
            device_stretches,
            stretches,
            from_right,
            parts,
            run,
            drawn,
            line_marks,
            before,
            ended_before,
        };
        for (index, (placed, &(x, stretch))) in line.placed.iter().zip(&exact).enumerate() {
            self.emit_placed_piece(&ctx, &mut st, (index, placed, x, stretch));
        }
        let close = (st.steps, st.edge_steps, st.line_marks);
        let closed = self.close_line(line, &exact, st.run, close, origin, written);
        self.east_asian_axis = None;
        closed
    }

    /// Emits one placed piece of a line, stepping unshown `m:phant` glyphs without drawing ink.
    fn emit_placed_piece(
        &mut self,
        ctx: &LineEmitCtx<'_>,
        st: &mut LineEmitState,
        (index, placed, x, stretch): (usize, &Placed, Length, Length),
    ) {
        let rtl = ctx.order.rtl;
        st.device_stretches.note_piece(&placed.piece);
        let adjusted = ctx.origin.space_extra != Length::ZERO
            && ctx
                .order
                .is_adjusted(&placed.piece, index, ctx.origin.space_extra < Length::ZERO);
        st.steps.piece(placed, adjusted);
        let st_next = (
            &mut st.edge_steps,
            &mut st.steps,
            &mut st.objects,
            &mut st.device_stretches,
        );
        let ro_next = (&st.from_right, ctx.trailing, &st.parts, ctx.marks);
        let out_next = (&mut st.run, &mut st.drawn, &mut st.line_marks);
        let Some(glyph) = self.next_drawn_glyph(
            (ctx.line, ctx.origin, index, placed, x, stretch),
            st_next,
            ro_next,
            out_next,
        ) else {
            return;
        };
        st.edge_steps.at_label(glyph.label, st.run.as_mut());
        let in_rtl = rtl.get(index) == Some(&true);
        if st.parts.take(&glyph, in_rtl, st.run.as_mut()) {
            return;
        }
        let marks_of = (&mut st.edge_steps, &mut st.line_marks, &mut st.ended_before);
        let ends = (&glyph, in_rtl, ctx.to_next && index < ctx.spanned);
        if self.end_run(&mut st.run, ends, ctx.origin, marks_of) {
            st.drawn = None;
        }
        let (size, em, stand_in) = self.face_numbers(&glyph);
        // quirk: GridAdvances (src/quirks.rs), whose variant the device carries.
        // In a face that stands in for the named font, a size off the grid keeps its exact places.
        let off_grid = self.device.snap(size) != size;
        let text_start = self.starts_text(&glyph, ctx.origin.text_from);
        let right_to_left = st.edge_steps.numbers.is_some() && in_rtl;
        // The writer ends a text object where the language of the text changes.
        let starts = (st.run.as_ref())
            .is_none_or(|run| run.languages.changes(glyph.place.language))
            || visual_start(text_start, right_to_left, st.before);
        st.before = Some((right_to_left, text_start));
        ctx.marks
            .tell(index, &mut st.objects, &mut st.edge_steps.objects);
        self.step_equation_end(&mut st.edge_steps, &glyph, x);
        let first_in_run = (starts, st.run.is_none());
        if self.starts_object(&mut st.objects, &mut st.steps, &glyph, first_in_run) {
            st.drawn = None;
        }
        if let Some(s) = st
            .stretches
            .next_if(|s| s.glyphs.first().is_some_and(|g| g.piece == index))
        {
            st.edge_steps
                .place_stretch(&self.device, &s, &mut st.from_right);
        }
        let previous = st.drawn.filter(|_| !stand_in || !off_grid);
        let stepped = st.edge_steps.numbers.is_some() && st.from_right.place(index).is_none();
        let pdf_steps = drawn_x(&self.device, previous, (x, placed.advance), (size, em));
        let place_ctx = (ctx.line, ctx.origin, index, placed, &glyph);
        let place_flags = (x, size, stretch, starts, ctx.marks, right_to_left);
        let place_st = (
            &mut st.edge_steps,
            &mut st.steps,
            &mut st.device_stretches,
            &st.from_right,
            ctx.trailing,
            &st.parts,
        );
        let at = self.place_line_glyph(
            place_ctx,
            place_flags,
            place_st,
            st.run.as_mut(),
            pdf_steps.at,
        );
        let flags = (index >= ctx.written, index >= ctx.spanned);
        let info = (
            x,
            at,
            size,
            in_rtl,
            right_to_left,
            stepped,
            pdf_steps,
            flags,
        );
        let fin_st = (
            &mut st.edge_steps,
            &mut st.steps,
            &mut st.parts,
            &mut st.run,
            &mut st.drawn,
            &mut st.line_marks,
        );
        self.finish_drawn_glyph(
            (ctx.line, ctx.exact, ctx.origin, index, placed, &glyph),
            info,
            (st.from_right.take_check(index), st.ended_before.take()),
            fin_st,
        );
    }

    /// Ends `run` before `glyph`, which lies in text that reads from the right when `in_rtl`,
    /// where the glyph is not the run's, and says whether it did. When `to_next`, where the
    /// run's fills and lines follow the steps of the line's glyphs and the glyph is no space at
    /// the line's end, the run goes to `waiting`, to be drawn with its fills and lines to the
    /// glyph's place once the line has placed it ([`Self::flush_to_step`]); else it is drawn
    /// now.
    fn end_run(
        &mut self,
        run: &mut Option<RunBuilder>,
        (glyph, in_rtl, to_next): (&crate::text::Glyph, bool, bool),
        origin: &Origin,
        (edge_steps, marks, waiting): (
            &mut EdgeGlyphs,
            &mut rules::LineMarks,
            &mut Option<RunBuilder>,
        ),
    ) -> bool {
        if run.as_ref().is_none_or(|r| r.takes(glyph)) {
            return false;
        }
        edge_steps.finish(run.as_mut());
        let ended = run
            .take()
            .and_then(|r| edge_steps.split.end(r, (glyph, in_rtl)));
        if to_next {
            *waiting = ended;
        } else {
            self.flush(ended, origin, Some(marks));
        }
        true
    }

    /// Draws `ended`, a run that waited for the next run's first glyph, the piece `index` of
    /// `line` placed at `at` on the device, with its fills and lines to the end of the cell of
    /// its last glyph: that place, or past it by as much as that cell, the glyph's exact place in
    /// `exact` with its advance and what the line adds after it, reaches past the next glyph's
    /// exact place, where that glyph gives up a blank before its place.
    fn flush_to_step(
        &mut self,
        ended: Option<RunBuilder>,
        (line, exact, index, at): (&Line, &[(Length, Length)], usize, Length),
        origin: &Origin,
        marks: &mut rules::LineMarks,
    ) {
        if let Some(mut ended) = ended {
            let past = ended
                .last_piece()
                .map_or(Length::ZERO, |last| cell_past(line, exact, (last, index)));
            ended.step_edges.1 = Some(at + past);
            self.flush(Some(ended), origin, Some(marks));
        }
    }

    /// Whether `placed` ends an active equation span before the piece is handled.
    fn ends_equation_at(placed: &Placed, edge_steps: &EdgeGlyphs) -> bool {
        let keeps_script_cursor = matches!(edge_steps.script_shift, ScriptShiftState::Pending(_))
            && matches!(placed.piece, Piece::Shift(_));
        placed.advance != Length::ZERO
            && !matches!(placed.piece, Piece::Glyph(_))
            && !keeps_script_cursor
    }

    /// Handles tabs, inline objects, rules, and non-glyph gaps for `placed` at `(index, x)`,
    /// returning `Some(glyph)` when the piece is a drawn glyph that the caller should emit.
    fn emit_piece_prefix(
        &mut self,
        (index, placed, x): (usize, &Placed, Length),
        origin: &Origin,
        (edge_steps, steps, objects): (&mut EdgeGlyphs, &mut Steps, &mut grid::TextObjects),
        (run, drawn, line_marks): (
            &mut Option<RunBuilder>,
            &mut Option<Drawn>,
            &mut rules::LineMarks,
        ),
    ) -> Option<crate::text::Glyph> {
        if Self::ends_equation_at(placed, edge_steps) {
            edge_steps.note_equation_start();
            edge_steps.end_equation(&self.device, x);
        }
        let handled_tab = self.tab(
            (index, placed, x),
            origin,
            (edge_steps, steps),
            run,
            line_marks,
        );
        let glyph = self.drawn_glyph(&placed.piece);
        let is_hidden_phantom = self.hidden_phantom_glyph(&placed.piece).is_some();
        if glyph.is_none() && !handled_tab && placed.advance != Length::ZERO {
            if run.is_some() {
                edge_steps.finish(run.as_mut());
            }
            self.flush_at_text_end(run.take(), origin, (edge_steps, line_marks));
            match placed.piece {
                Piece::Object { .. } => {}
                Piece::BorderPad(_) => {
                    // Keep the character border open across its closing pad before trailing
                    // spaces so `w:ulTrailSpace` extends the same box over them; distinct
                    // borders or unbordered runs still break it.
                    line_marks.break_background();
                    line_marks.break_underline();
                }
                _ => line_marks.break_all(),
            }
        }
        self.draw_object_and_lines(&placed.piece, x, origin, edge_steps, line_marks);
        if glyph.is_none() && !is_hidden_phantom {
            edge_steps.note_object_start(&self.device, (index, placed, x));
            *drawn = None;
            objects.restart();
            let step = self.object_step(placed);
            edge_steps.gap(&self.device, (index, placed, origin), step, run.as_mut());
        } else if is_hidden_phantom {
            objects.restart();
        }
        glyph
    }

    /// Ends the drawing of `line` from `origin`, whose pieces lie at `exact` and whose first
    /// `written` pieces are written: draws its last `run`, its unified backgrounds and
    /// underlines, and its tab texts, and returns its drawn steps with the edges of its pieces,
    /// where its drawn text ends, and its tab texts.
    fn close_line(
        &mut self,
        line: &Line,
        exact: &[(Length, Length)],
        mut run: Option<RunBuilder>,
        (mut steps, mut edge_steps, mut line_marks): (Steps, EdgeGlyphs, rules::LineMarks),
        origin: &Origin,
        written: usize,
    ) -> (DrawnSteps, Option<Length>, TabTexts) {
        edge_steps.finish(run.as_mut());
        self.flush_at_text_end(run, origin, (&mut edge_steps, &mut line_marks));
        let run_borders = line_marks.flush((&self.device, &self.context.quirks), &mut self.items);
        for run_border in run_borders {
            self.draw_run_border_box(run_border.border, run_border.bounds);
        }
        edge_steps.tabs.close(&self.device, &edge_steps.edge);
        let last_object = written
            .checked_sub(1)
            .and_then(|last| line.placed.get(last).map(|placed| (last, placed)))
            .filter(|(_, placed)| matches!(placed.piece, Piece::Object { .. }));
        // A line whose written text ends with an inline object ends where the target ends it
        // after the object (`decisions::aligned_object_end`); with the object alone, the line
        // has no glyph before it and no end.
        let end = match last_object {
            Some((last, placed)) => edge_steps
                .object_start
                .filter(|&(index, _)| index == last)
                .and_then(|(_, before)| {
                    let step = self.object_step(placed);
                    decisions::aligned_object_end(
                        &self.context.quirks,
                        &self.device,
                        (before, placed.advance, step),
                    )
                }),
            None => edge_steps.end(&self.device, written_end(line, exact, (origin.x, written))),
        }
        .or_else(|| self.check_box_end(line, exact, written));
        steps.drawn.edges = piece_edges(line, exact, std::mem::take(&mut self.glyph_places));
        steps.drawn.link_edges = decisions::link_box_pad(&self.context.quirks)
            .map_or_else(Vec::new, |pad| piece_link_edges(line, exact, pad));
        (steps.drawn, end, edge_steps.tabs)
    }

    /// The end of the written text of `line`, whose pieces lie at `exact` and whose first
    /// `written` pieces are written, when those pieces hold no glyph and end with a check box:
    /// where the target ends such a line (`decisions::aligned_check_box_end`). A line with a
    /// glyph, or with another last piece, has none here.
    fn check_box_end(
        &self,
        line: &Line,
        exact: &[(Length, Length)],
        written: usize,
    ) -> Option<Length> {
        let pieces = line.placed.get(..written)?;
        if pieces
            .iter()
            .any(|placed| matches!(placed.piece, Piece::Glyph(_)))
        {
            return None;
        }
        let last = written.checked_sub(1)?;
        let (placed, &(x, _)) = pieces.get(last).zip(exact.get(last))?;
        let Piece::CheckBox { width, .. } = placed.piece else {
            return None;
        };
        decisions::aligned_check_box_end(&self.context.quirks, &self.device, (x, width))
    }

    /// The size of the face of `glyph`, its units per em and whether it stands in for the named
    /// font: zero, 1 and false for a face that the shaper does not hold.
    fn face_numbers(&self, glyph: &crate::text::Glyph) -> (Length, i64, bool) {
        self.shaper
            .faces()
            .get(glyph.face)
            .map_or((Length::ZERO, 1, false), |face| {
                (
                    face.size,
                    i64::from(face.metrics.units_per_em),
                    face.standing.font,
                )
            })
    }

    /// Writes `glyph`, of the line's piece `index`, at `at` into the line's run, which it starts
    /// when there is none, after the line's [`LeftEndSpaces`] that stand before it, and joins the
    /// ligature's parts to it; `edge_steps` notes the place first when the piece comes `after`
    /// the line's written text. The glyph trails the line's last visible glyph when `trailing`. A
    /// left end space itself is written before the leftmost glyph, not at its own place.
    fn write_glyph(
        &self,
        (line, index, placed, glyph): (&Line, usize, &Placed, &crate::text::Glyph),
        (at, size, right_to_left): (Length, Length, bool),
        (after, trailing): (bool, bool),
        (run, parts, edge_steps): (&mut Option<RunBuilder>, &mut LigatureParts, &mut EdgeGlyphs),
    ) {
        edge_steps.after_written(after, at);
        if edge_steps.left_ends.moves(index) {
            return;
        }
        // A run that starts inside a split cluster starts its fill and lines there.
        let builder = run.get_or_insert_with(|| RunBuilder {
            split: (edge_steps.split.take_left(), None),
            ..RunBuilder::new(glyph.face)
        });
        builder.note_language(glyph.place.language);
        edge_steps
            .left_ends
            .write_before(index, (line, placed), builder);
        if glyph.marks_only() {
            builder.widen(glyph.ch, (at, at), trailing);
            return;
        }
        let mut blank_mark = false;
        match edge_steps.rtl_lead.take() {
            Some(RtlLeadAction::Emit {
                ch,
                id,
                at: lead_at,
                shifted_mark,
            }) => {
                builder.push_with_text((ch, ch, id, None), lead_at, placed, true);
                if shifted_mark {
                    blank_mark = true;
                } else {
                    parts.take_first();
                }
            }
            Some(RtlLeadAction::BlankMark) => blank_mark = true,
            Some(RtlLeadAction::TakePart) => {
                parts.take_first();
            }
            None => {}
        }
        let id = self.shaper.drawn_id(glyph).0;
        builder.note_label(glyph.label);
        builder.note_run(glyph.place.run);
        if blank_mark {
            builder.push_with_text((glyph.ch, ' ', id, Some(index)), at, placed, trailing);
        } else {
            builder.push((glyph.ch, id, Some(index)), at, placed, trailing);
        }
        if glyph.horizontal.is_some() {
            let shaping = (self.shaper.faces(), &self.device);
            builder
                .horizontal
                .extend(horizontal_runs::place_in(&line.placed, index, shaping));
        }
        builder.shift_last(self.placement(glyph, (placed.advance, size), right_to_left));
        parts.join_to(builder);
    }

    /// How far the device draws `glyph` off its step, of `advance` in its line at `size`: its
    /// shaped placement as [`Device::placement`] takes it, in right-to-left text or not.
    fn placement(
        &self,
        glyph: &crate::text::Glyph,
        (advance, size): (Length, Length),
        right_to_left: bool,
    ) -> (Length, Length) {
        let placed = grid::PlacedGlyph {
            right_to_left,
            advance,
            own: self.shaper.own_advance(glyph).unwrap_or(Length::ZERO),
            size,
        };
        self.device.placement(glyph.offset, placed)
    }

    /// Updates `edge_steps` for a scaled run (`w:w`): its text matrix horizontal scale ratio
    /// (`Device::glyph_scale_ratio`).
    fn set_scaled_glyph(
        &self,
        edge_steps: &mut EdgeGlyphs,
        glyph: &crate::text::Glyph,
        size: Length,
    ) {
        edge_steps.glyph_x_scale = self.shaper.faces().get(glyph.face).and_then(|f| {
            self.device
                .glyph_scale_ratio(self.device.snap(size), &f.metrics, f.scale)
        });
    }

    /// What the device steps in whole dots on its own after `glyph`: the character spacing that
    /// the glyph carries, the pair kerning of a kerned run that steps so
    /// ([`crate::text::Shaper::kerning_on_its_own`]), and any East Asian auto-space stepped on its
    /// own (`EastAsianAutoSpace::AverageWidthHalf`).
    fn steps_extra(&self, glyph: &crate::text::Glyph) -> Length {
        glyph.spacing + self.shaper.kerning_on_its_own(glyph) + glyph.auto_space
    }

    /// Hands `edge_steps` the device step and any leading punctuation-compression shift of
    /// `glyph` at `index` of `line`.
    fn tell_glyph_step(
        &self,
        edge_steps: &mut EdgeGlyphs,
        line: &Line,
        origin: &Origin,
        (glyph, size, index): (&crate::text::Glyph, Length, usize),
    ) {
        edge_steps.tell(self.device_step(glyph, size), index);
        edge_steps
            .edge
            .with_leading_shift(inner_mark_shrink_leading(
                line,
                index,
                origin.mark_shrink,
                origin.mark_shares,
            ));
    }

    /// The [`crate::grid::GlyphExtra`] carried by `glyph` at `index` of `line` with justified
    /// share `stretch`, keeping any justified East Asian auto-space adjustment summed into
    /// `spacing` alongside `glyph.auto_space`.
    fn glyph_extra(
        &self,
        line: &Line,
        origin: &Origin,
        (glyph, index, stretch): (&crate::text::Glyph, usize, Length),
    ) -> crate::grid::GlyphExtra {
        let auto_delta = origin.auto_space.before(line, index + 1);
        let (spacing, doubled_cell) =
            if glyph.run_spacing != Length::ZERO && glyph.spacing == glyph.run_spacing * 2 {
                (
                    self.shaper.kerning_on_its_own(glyph) + glyph.auto_space + auto_delta,
                    glyph.run_spacing,
                )
            } else {
                (self.steps_extra(glyph) + auto_delta, Length::ZERO)
            };
        let extra = crate::grid::GlyphExtra::of(stretch - auto_delta, spacing)
            .with_doubled_cell(doubled_cell);
        let doubled_pitch = glyph.grid_pitch != Length::ZERO
            && self.settings.full_width_spacing == crate::styles::FullWidthSpacing::Twice
            && !glyph.punctuation_half.is_shortened()
            && self.shaper.is_full_width_cell(glyph)
            && !self.shaper.takes_half_cell(glyph);
        let extra = extra.with_cell_sides((glyph.cell_lead, glyph.cell_trail));
        if doubled_pitch {
            extra.with_doubled_grid_pitch(glyph.grid_pitch)
        } else {
            extra.with_grid_pitch(glyph.grid_pitch)
        }
    }

    /// The width of `glyphs` on the device when each lies one step after the glyph before and
    /// no edge check moves one: the sum of their steps ([`grid::EdgeSteps::alone_step`]), each
    /// with the bias of the device's steps unless its face steps without it.
    pub(super) fn alone_width(&self, glyphs: &[crate::text::Glyph]) -> Length {
        let bias = match self.device.advances() {
            crate::grid::Advances::RightEdge { bias, .. } => bias,
            crate::grid::Advances::PdfSteps => Length::ZERO,
        };
        glyphs.iter().fold(Length::ZERO, |width, glyph| {
            let (size, _, _) = self.face_numbers(glyph);
            let step = self.device_step(glyph, size);
            let bias = if step.without_bias {
                Length::ZERO
            } else {
                bias
            };
            let measured = step.measured.map(|(dots, _)| dots);
            width + grid::EdgeSteps::alone_step(&self.device, (size, glyph.advance), measured, bias)
        })
    }

    /// How the device steps `glyph` at `size` ([`DeviceStep`]): by the target's device width in
    /// dots with the glyph's advance, for a face whose instructions give it
    /// ([`crate::text::Shaper::device_width`]), whether without the bias
    /// ([`crate::text::Shaper::steps_without_bias`]), and what rounding took from the glyph's
    /// advance, which the edge check counts in its exact places
    /// ([`crate::text::Shaper::advance_rounding`]). The size in dots per em is the size that
    /// the device draws.
    fn device_step(&self, glyph: &crate::text::Glyph, size: Length) -> DeviceStep {
        let per_em = self.device.count(size, Rounding::HalfUp);
        let without_bias = self.shaper.steps_without_bias(glyph.face, glyph.ch);
        // The shaper gives the glyph's advance in half-EMUs.
        let measured = if let Some(dots) =
            self.shaper
                .scaled_device_width(glyph, (size.units(), per_em), without_bias)
        {
            let alone = glyph.advance
                - self.steps_extra(glyph)
                - glyph.grid_pitch
                - glyph.cell_lead
                - glyph.cell_trail;
            Some((dots, alone))
        } else {
            self.shaper
                .device_width(
                    glyph.face,
                    glyph.ch,
                    self.shaper.width_glyph(glyph),
                    (size.units(), per_em),
                )
                .map(|(dots, advance)| (dots, Length::from_units(advance)))
        };
        // quirk: SyntheticBoldWidth (src/quirks.rs): a synthetic bold glyph's extra, which the
        // edge check and the segment rule count, and the ease of one dot by which its edge
        // check moves it right sooner, in a turned frame as on a horizontal line.
        let counted_extra = self.shaper.bold_counted_extra(glyph);
        let synthetic_bold = self.shaper.is_synthetic_bold_glyph(glyph);
        DeviceStep {
            size,
            measured,
            without_bias,
            rounding: self.shaper.advance_rounding(glyph),
            spacing: glyph.spacing,
            counted_extra,
            short_ease: if synthetic_bold && counted_extra.is_some() {
                self.device.dots(1)
            } else {
                Length::ZERO
            },
        }
    }

    /// What each piece of `line` takes beyond the equal share `each` of the line's stretched
    /// spaces ([`width_departures`]), where the target shares the free space by the spaces'
    /// widths first and the mode rules let it; before `WIDTH_SHARE_MODE` with East Asian run
    /// defaults, stretched spaces water-fill their deficits below each face's `OS/2`
    /// `xAvgCharWidth` first ([`average_width_departures`]). Nothing elsewhere, where each space
    /// takes the same share.
    fn width_departures(&self, line: &Line, order: VisualOrder<'_>, each: Length) -> Vec<Length> {
        decisions::width_first_share(&self.context.quirks, || {
            if self.uses_width_share_mode() {
                width_departures(line, order, each, |piece| self.legacy_space_kerning(&piece))
            } else if self
                .shaper
                .names_east_asian_default(self.styles.default_run())
            {
                average_width_departures(line, order, each, |piece| {
                    self.space_average_width(&piece)
                })
            } else {
                Vec::new()
            }
        })
        .unwrap_or_default()
    }

    /// Scaled `OS/2` `xAvgCharWidth` of a stretched space's face, or `None` when unavailable.
    fn space_average_width(&self, piece: &Piece) -> Option<Length> {
        let Piece::Glyph(glyph) = piece else {
            return None;
        };
        self.shaper.scaled_average_width(glyph.face)
    }

    /// Pair kerning applied to a stretched space from a legacy `kern` table (a face without `GPOS`
    /// kerning), or zero for unkerned and `GPOS`-kerned spaces.
    pub(super) fn legacy_space_kerning(&self, piece: &Piece) -> Length {
        match piece {
            Piece::Glyph(glyph)
                if glyph.kerning != Length::ZERO && self.shaper.legacy_kerning_face(glyph.face) =>
            {
                glyph.kerning
            }
            _ => Length::ZERO,
        }
    }

    /// Computes exact whole-dot stretches of the slots of a pre-Mode-15 non-last script-justified
    /// LTR line (`LineSteps::WordStartsDeviceSpaces`), its stretched spaces or the gaps between
    /// its Thai clusters ([`decisions::device_slots`]), wrapped in a [`DeviceStretchCursor`].
    fn ltr_device_stretches(
        &self,
        line: &Line,
        order: VisualOrder<'_>,
        origin: &Origin,
        exact: &[(Length, Length)],
        (edge_steps, stretches): (&EdgeGlyphs, &[Stretch]),
    ) -> DeviceStretchCursor {
        let slots =
            decisions::device_slots(&self.context.quirks, origin.gap_extra.shares_thai_gaps());
        let Some(numbers) = edge_steps.numbers else {
            return DeviceStretchCursor::new(Vec::new());
        };
        if origin.line_steps != super::LineSteps::WordStartsDeviceSpaces
            || slots == decisions::DeviceSlots::None
            || (slots == decisions::DeviceSlots::StretchedSpaces
                && origin.space_extra == Length::ZERO)
            || !stretches.is_empty()
            || order.written == 0
        {
            return DeviceStretchCursor::new(Vec::new());
        }
        let natural = self.measure_ltr_natural_slots(line, order, origin, exact, (numbers, slots));
        let Some(exact_end) = natural.exact_end else {
            return DeviceStretchCursor::new(Vec::new());
        };
        if natural.slots.is_empty() {
            return DeviceStretchCursor::new(Vec::new());
        }
        let total_dots = room_dots(&self.device, slots, origin, (exact_end, natural.end_dot));
        // The segment of the device's own edge check: the line's numbers hold a limit and a
        // segment that never stop its steps, because such a line steps without it.
        let segment = match self.device.advances() {
            crate::grid::Advances::RightEdge { segment, .. } => segment,
            crate::grid::Advances::PdfSteps => Length::ZERO,
        };
        let dots = match (slots, natural.start_dot, natural.start_exact) {
            (decisions::DeviceSlots::ClusterGaps, Some(start), _) if total_dots >= 0 => {
                placed_slot_dots(total_dots, start, &natural.slots)
            }
            (decisions::DeviceSlots::ClusterGaps, Some(start), Some(exact)) => pulled_slot_dots(
                &self.device,
                total_dots,
                (start, exact),
                (&natural.slots, &natural.drifts),
                (params::THAI_SLOT_AHEAD, segment),
            ),
            _ => script_justified_space_dots(&self.device, total_dots, &natural.slots, false),
        };
        let mut out = vec![None; line.placed.len()];
        for (&(piece_index, _, _), &extra_dots) in natural.slots.iter().zip(&dots) {
            let (Some(slot), Some(&(_, stretch))) =
                (out.get_mut(piece_index), exact.get(piece_index))
            else {
                continue;
            };
            // The slot's whole dots take the place of the part of its stretch that the line
            // spreads, and the rest of its stretch stays.
            let spread = self
                .slot_stretch(line, order, origin, (piece_index, stretch, slots))
                .unwrap_or(stretch);
            *slot = Some(stretch - spread + self.device.dots(extra_dots));
        }
        DeviceStretchCursor::new(out)
    }

    /// The part of the stretch `stretch` of the piece at `index` of `line` that a pre-Mode-15
    /// non-last script-justified line with the slots `slots` spreads in whole dots, or `None`
    /// where the piece is no slot of the line: the whole stretch of a stretched space, or the
    /// share of the gap after the piece between Thai clusters.
    fn slot_stretch(
        &self,
        line: &Line,
        order: VisualOrder<'_>,
        origin: &Origin,
        (index, stretch, slots): (usize, Length, decisions::DeviceSlots),
    ) -> Option<Length> {
        let placed = line.placed.get(index)?;
        match slots {
            decisions::DeviceSlots::None => None,
            decisions::DeviceSlots::StretchedSpaces => order
                .is_adjusted(&placed.piece, index, origin.space_extra < Length::ZERO)
                .then_some(stretch),
            decisions::DeviceSlots::ClusterGaps => {
                origin
                    .gap_extra
                    .thai_share(line, index + 1, self.shaper.faces())
            }
        }
    }

    /// Tells `edge_steps` about `glyph` at piece `index` and places it on the device grid,
    /// falling back to `fallback_at` when the line keeps the PDF writer's steps.
    fn place_line_glyph(
        &self,
        (line, origin, index, placed, glyph): (&Line, &Origin, usize, &Placed, &crate::text::Glyph),
        (x, size, stretch, starts, marks, right_to_left): (
            Length,
            Length,
            Length,
            bool,
            &ObjectMarks,
            bool,
        ),
        (edge_steps, steps, device_stretches, from_right, trailing, parts): (
            &mut EdgeGlyphs,
            &mut Steps,
            &mut DeviceStretchCursor,
            &RightToLeftPlaces,
            Option<(usize, TrailingEnd)>,
            &LigatureParts,
        ),
        run: Option<&mut RunBuilder>,
        fallback_at: Length,
    ) -> Length {
        let ltr_stepped = from_right.place(index).is_none();
        // A glyph of right-to-left text took its device step in its stretch's steps.
        if ltr_stepped {
            self.tell_glyph_step(edge_steps, line, origin, (glyph, size, index));
        }
        edge_steps.last_glyph = steps.trailing(glyph, index, trailing);
        self.set_scaled_glyph(edge_steps, glyph, size);
        self.step_glyph_start(edge_steps, glyph);
        let (step_x, step_stretch) = device_stretches.step(index, x, stretch, ltr_stepped);
        let rtl_lead = self.rtl_lead_candidate(
            glyph,
            size,
            right_to_left,
            from_right.slot_left(index),
            parts,
        );
        edge_steps
            .place(
                &self.device,
                (step_x, placed.advance, size, step_stretch),
                (
                    self.glyph_chars(&placed.piece, glyph),
                    glyph.side,
                    starts,
                    self.shaper.drawn_id(glyph).1,
                    self.glyph_extra(line, origin, (glyph, index, step_stretch)),
                ),
                (
                    index,
                    from_right.place(index),
                    marks.is_off_baseline(index),
                    rtl_lead,
                ),
                run,
            )
            .unwrap_or(fallback_at)
    }

    /// Builds a leading space candidate for the first visual glyph of a right-to-left text
    /// object when it is a zero-advance shifted mark or a baseline ligature with waiting parts.
    fn rtl_lead_candidate(
        &self,
        glyph: &crate::text::Glyph,
        size: Length,
        right_to_left: bool,
        slot_left: Option<Length>,
        parts: &LigatureParts,
    ) -> Option<RtlLeadCandidate> {
        if !right_to_left || !self.device.writes_left_end_spaces() {
            return None;
        }
        let slot_left = slot_left?;
        let (ch, shifted_mark) = if glyph.advance == Length::ZERO
            && glyph.offset != (Length::ZERO, Length::ZERO)
            && glyph.source == crate::text::GlyphSource::Text
            && !glyph.ch.is_whitespace()
        {
            (glyph.ch, true)
        } else {
            let ch = parts.peek_first()?;
            (ch, false)
        };
        let space = self.shaper.glyph(glyph.face, ' ')?;
        let (id, written) = self.shaper.drawn_id(&space);
        Some(RtlLeadCandidate {
            slot_left,
            ch,
            shifted_mark,
            space: StepsEndSpace {
                id,
                advance: space.advance,
                size,
                written,
            },
        })
    }

    /// Simulates pure unchecked device steps (with the line's slots `slots` unstretched) across
    /// `0..order.written` to measure each slot's natural dot after it and unstretched exact end,
    /// plus the natural device dots of the line's first glyph and of its end, and the exact end
    /// of the written line.
    fn measure_ltr_natural_slots(
        &self,
        line: &Line,
        order: VisualOrder<'_>,
        origin: &Origin,
        exact: &[(Length, Length)],
        (numbers, slots): ((Length, Length, Length), decisions::DeviceSlots),
    ) -> NaturalSlots {
        let mut edge = crate::grid::EdgeSteps::default();
        edge.hands_on_start(origin.starts_at_indent);
        let mut after_label = false;
        let mut cum_stretch = Length::ZERO;
        let mut spaces = Vec::new();
        let mut drifts = Vec::new();
        let mut drift = Exact::ZERO;
        let mut last_exact_end = None;
        let mut start_dot = None;
        let mut start_exact = None;
        for (index, (placed, &(x, stretch))) in line
            .placed
            .iter()
            .take(order.written)
            .zip(exact)
            .enumerate()
        {
            last_exact_end = Some(x + placed.advance + stretch);
            let Some(glyph) = self.drawn_glyph(&placed.piece) else {
                self.step_natural_gap(&mut edge, placed, origin, &mut after_label);
                continue;
            };
            if glyph.part {
                continue;
            }
            if after_label && !glyph.label {
                edge.tab();
            }
            after_label = glyph.label;
            let (size, _, _) = self.face_numbers(&glyph);
            edge.at_size(size, self.device.snap(size));
            self.device_step(&glyph, size).tell(&mut edge);
            edge.with_leading_shift(inner_mark_shrink_leading(
                line,
                index,
                origin.mark_shrink,
                origin.mark_shares,
            ));
            let unstretched_x = x - cum_stretch;
            let slot = self.slot_stretch(line, order, origin, (index, stretch, slots));
            let step_stretch = stretch - slot.unwrap_or(Length::ZERO);
            let extra = self.glyph_extra(line, origin, (&glyph, index, step_stretch));
            edge.with_extra(extra);
            let at = edge.place(
                &self.device,
                numbers,
                unstretched_x,
                placed.advance + step_stretch,
            );
            start_dot.get_or_insert(at);
            start_exact.get_or_insert(unstretched_x);
            if extra != crate::grid::GlyphExtra::NONE {
                edge.after_extra(extra);
            }
            drift = drift.plus(
                self.shaper
                    .advance_rounding(&glyph)
                    .map_or(Exact::ZERO, |(lost, per)| Exact::new(lost, per)),
            );
            if let Some(slot) = slot {
                let mut probe = edge;
                let exact_after = unstretched_x + placed.advance + step_stretch;
                let after_dot = probe.place(&self.device, numbers, exact_after, Length::ZERO);
                spaces.push((index, after_dot, exact_after));
                drifts.push(drift);
                cum_stretch += slot;
            }
        }
        let natural_end_dot = last_exact_end.map_or(Length::ZERO, |end| {
            let mut probe = edge;
            probe.place(&self.device, numbers, end - cum_stretch, Length::ZERO)
        });
        NaturalSlots {
            slots: spaces,
            drifts,
            start_dot,
            start_exact,
            end_dot: natural_end_dot,
            exact_end: last_exact_end,
        }
    }

    /// Steps a non-glyph gap piece during the natural device-width pre-pass.
    fn step_natural_gap(
        &self,
        edge: &mut crate::grid::EdgeSteps,
        placed: &Placed,
        origin: &Origin,
        after_label: &mut bool,
    ) {
        if placed.advance == Length::ZERO {
            return;
        }
        let is_tab = std::mem::take(after_label)
            || matches!(
                placed.piece,
                Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
            );
        if is_tab {
            edge.tab();
            edge.with_stop_nudge(
                stop_nudge(&self.device, (origin.start, origin.own), placed) + origin.segment_rest,
            );
        } else if let Some(step) = self.object_step(placed) {
            edge.after_inline_object(&self.device, step);
        } else {
            edge.gap(&self.device);
        }
    }

    /// The index of the line's last visible piece and what moves its glyph at the line's right
    /// edge: either the trailing space after it (`AlignedEnds::OnDots`, or
    /// `SpacedLastGlyph::EdgeLimit` after stretched spaces) on a filled justified line with
    /// stretched spaces, or the line's snapped right edge dot (`AlignedEnds::OnDots`) on a filled
    /// justified East Asian line without stretched spaces. `exact` holds the exact places of the
    /// line's pieces, and `rtl` says for each whether it lies in right-to-left text. What comes
    /// right before the glyph decides which rule moves it ([`Steps::trailing`]).
    fn trailing_space(
        &self,
        line: &Line,
        (exact, rtl): (&[(Length, Length)], &[bool]),
        origin: &Origin,
    ) -> Option<(usize, TrailingEnd)> {
        let ltr_justified = origin.right_to_left.is_none()
            && origin.narrowing.is_none()
            && origin.line_steps != super::LineSteps::WordStartsDeviceSpaces;
        let in_rtl = |at: usize| rtl.get(at) == Some(&true);
        if origin.space_extra != Length::ZERO {
            let index = self
                .device
                .last_glyph_to_move(line.last_visible())
                .filter(|_| ltr_justified)?;
            let last = line
                .placed
                .get(index)
                .filter(|_| !in_rtl(index) && !in_rtl(index + 1))?;
            self.drawn_glyph(&last.piece)?;
            let next = line.placed.get(index + 1).filter(|p| is_space(&p.piece))?;
            let space = self.drawn_glyph(&next.piece).filter(|space| !space.part)?;
            let &(x, _) = exact.get(index + 1)?;
            let step = self.device_step(&space, self.size_of(&space));
            return Some((
                index,
                TrailingEnd::Space(TrailingSpace {
                    x,
                    end: x + origin.space_rest + (line.fit_width() - line.width()),
                    edge: origin.edge,
                    advance: next.advance,
                    spacing: space.spacing,
                    grid_pitch: space.grid_pitch,
                    step,
                }),
            ));
        }
        let east_asian_filled = origin.gap_extra.width > Length::ZERO
            || (origin.alignment == super::OriginAlignment::Justified
                && !origin.mark_shrink.is_zero());
        if !ltr_justified
            || !self.device.aligns_on_dots()
            || !east_asian_filled
            || origin.gap_extra.shares_thai_gaps()
        {
            return None;
        }
        let index = line.last_visible()?;
        let last = line.placed.get(index).filter(|_| !in_rtl(index))?;
        self.drawn_glyph(&last.piece)?;
        let end = origin.room_right - origin.grid_shift;
        let end_dot = origin.edge + self.device.snap(self.device.line_start(end - origin.edge));
        let hang = Self::east_asian_end_hang(
            line.hung,
            last.advance,
            super::end_mark_blank(line, self.mark_sides()),
            origin.x + line.fit_width() - end,
        );
        Some((index, TrailingEnd::EastAsianEnd(end_dot + hang)))
    }

    /// How much of the final glyph's advance hangs past the line's room on a justified East Asian
    /// line: the full advance when the line already hangs or overflows past the mark's blank right
    /// half, the blank right half when only that half overflows, and zero otherwise.
    const fn east_asian_end_hang(
        hung: bool,
        advance: Length,
        blank: Length,
        over: Length,
    ) -> Length {
        if hung || (blank.units() > 0 && over.units() > blank.units()) {
            advance
        } else if blank.units() > 0 && over.units() > 0 {
            blank
        } else {
            Length::ZERO
        }
    }

    /// The spaces at the end of `line`, of a right-to-left paragraph drawn from `origin`, that
    /// the PDF writer writes at the line's left, first in the text object of its leftmost glyph,
    /// where the device does so ([`Device::writes_left_end_spaces`]) and that glyph is
    /// right-to-left text and the last of the line's written text in reading order: the spaces
    /// after it in its face, from the first, with the exact places and justified shares `exact`
    /// of the line's pieces, and the face's space that marks where the line's steps end. On a
    /// justified line whose spaces stretch or shrink, the first space's slot ends where the
    /// line's left edge gives ([`LeftEndSpaces::edge_end`]). None on a target that keeps the PDF
    /// writer's steps (`edge_steps` has no numbers).
    fn left_end_spaces(
        &self,
        line: &Line,
        (order, exact): (VisualOrder<'_>, &[(Length, Length)]),
        origin: &Origin,
        edge_steps: &EdgeGlyphs,
    ) -> LeftEndSpaces {
        let count = line.placed.len();
        let content = count.saturating_sub(order.end_spaces);
        if edge_steps.numbers.is_none()
            || !self.device.writes_left_end_spaces()
            || origin.right_to_left.is_none()
            || content == 0
            || order.rtl.first() != Some(&true)
            || order.logical_index(0) + 1 != content
        {
            return LeftEndSpaces::default();
        }
        let Some(first) = line.placed.first().and_then(|p| self.drawn_glyph(&p.piece)) else {
            return LeftEndSpaces::default();
        };
        let spaces = (content..count)
            .map_while(|index| self.left_end_space(line, (index, &first), (order, exact), origin))
            .collect();
        let (size, _, _) = self.face_numbers(&first);
        let steps_end = self.shaper.glyph(first.face, ' ').map(|space| {
            let (id, written) = self.shaper.drawn_id(&space);
            StepsEndSpace {
                id,
                advance: space.advance,
                size,
                written,
            }
        });
        // A justified line whose spaces stretch or shrink ends the first space's slot on the dot
        // of its exact left edge from the page's edge, which its glyphs lie right of as every
        // glyph of the line lies right of its steps.
        let edge_end = (origin.space_extra != Length::ZERO).then(|| {
            self.device
                .snap(self.device.line_start(self.column.left + origin.start))
                + self.device.dots(params::RIGHT_TO_LEFT_LINE_DOTS)
        });
        LeftEndSpaces {
            before: Some(0),
            spaces,
            steps_end,
            edge_end,
            ..LeftEndSpaces::default()
        }
    }

    /// The line's piece `index` as one of its [`LeftEndSpaces`], where it is drawn in the face
    /// of `first`, the line's leftmost glyph, and does not start text that the writer starts an
    /// object at: it steps on in reading order after the line's last glyph, at the line's
    /// paragraph level, from its exact place and justified share in `exact`.
    fn left_end_space(
        &self,
        line: &Line,
        (index, first): (usize, &crate::text::Glyph),
        (order, exact): (VisualOrder<'_>, &[(Length, Length)]),
        origin: &Origin,
    ) -> Option<LeftEndSpace> {
        let placed = line.placed.get(index)?;
        let glyph = self.drawn_glyph(&placed.piece)?;
        let &(x, stretch) = exact.get(index)?;
        if glyph.face != first.face || self.starts_text(&glyph, origin.text_from) {
            return None;
        }
        let (size, _, _) = self.face_numbers(&glyph);
        let (id, written) = self.shaper.drawn_id(&glyph);
        let stepped = StretchGlyph {
            piece: index,
            logical: order.logical_index(index),
            level: 1,
            x,
            advance: placed.advance + stretch,
            stretch,
            spacing: self.steps_extra(&glyph) + glyph.cell_lead + glyph.cell_trail,
            grid_pitch: glyph.grid_pitch,
            device: self.device_step(&glyph, self.size_of(&glyph)),
            legacy_dash: false,
            is_space: is_word_space(glyph.ch),
            right: glyph.offset.0,
        };
        Some(LeftEndSpace {
            ch: glyph.ch,
            id,
            stepped,
            size,
            written,
        })
    }

    /// The size of the face of `glyph`, or zero when the shaper has no such face.
    fn size_of(&self, glyph: &crate::text::Glyph) -> Length {
        self.shaper
            .faces()
            .get(glyph.face)
            .map_or(Length::ZERO, |face| face.size)
    }

    /// The pieces of `line` whose text-object boundaries come from reading-order counting in
    /// each of its `stretches` of right-to-left text ([`Device::right_to_left_object_starts`]),
    /// where `from` is the text place at which the line's text starts.
    fn right_to_left_object_marks(
        &self,
        line: &Line,
        stretches: &[Stretch],
        from: (u32, u32),
    ) -> RtlObjectMarks {
        let mut marks = RtlObjectMarks::of(line.placed.len());
        for stretch in stretches {
            for rtl_slice in stretch
                .glyphs
                .split(|g| g.level % 2 == 0)
                .filter(|s| !s.is_empty())
            {
                let drawn: Vec<Option<crate::text::Glyph>> = rtl_slice
                    .iter()
                    .map(|g| {
                        line.placed
                            .get(g.piece)
                            .and_then(|placed| self.drawn_glyph(&placed.piece))
                    })
                    .collect();
                let glyphs: Vec<(char, FontSide, bool)> = drawn
                    .iter()
                    .enumerate()
                    .map(|(at, glyph)| {
                        let Some(glyph) = glyph else {
                            return ('\0', FontSide::Open, false);
                        };
                        let face_change = drawn
                            .get(at + 1)
                            .and_then(|next| next.as_ref())
                            .is_some_and(|next| next.face != glyph.face);
                        (
                            self.writer_char(glyph),
                            self.device.writer_side(glyph.side),
                            face_change || self.starts_text(glyph, from),
                        )
                    })
                    .collect();
                let starts = self.device.right_to_left_object_starts(&glyphs);
                if !starts.reading_order {
                    continue;
                }
                for ((g, full), after_spaces) in
                    rtl_slice.iter().zip(starts.full).zip(starts.after_spaces)
                {
                    if let Some(mark) = marks.reading_order.get_mut(g.piece) {
                        *mark = true;
                    }
                    if full && let Some(mark) = marks.full.get_mut(g.piece) {
                        *mark = true;
                    }
                    if after_spaces && let Some(mark) = marks.after_spaces.get_mut(g.piece) {
                        *mark = true;
                    }
                }
            }
        }
        marks
    }

    /// Where the PDF writer starts text objects on `line` beside the starts that its drawing
    /// finds glyph by glyph: after a full object or leading spaces in reading order
    /// ([`Self::right_to_left_object_marks`]), and at each glyph of an object of right-to-left
    /// text with a glyph one dot or more off the baseline ([`Device::object_per_glyph`],
    /// [`off_baseline_marks`]). `rtl` says for each piece whether it lies in right-to-left text,
    /// `stretches` are the line's stretches of such text, and `edge_steps` says whether the line
    /// takes the device's steps.
    fn object_marks(
        &self,
        line: &Line,
        (rtl, stretches): (&[bool], &[Stretch]),
        origin: &Origin,
        edge_steps: &EdgeGlyphs,
    ) -> ObjectMarks {
        let rtl_marks = self.right_to_left_object_marks(line, stretches, origin.text_from);
        let steps = edge_steps.numbers.is_some();
        let pieces: Vec<ObjectPiece> = (line.placed.iter().enumerate())
            .map(|(index, placed)| {
                let glyph = self.drawn_glyph(&placed.piece);
                match (placed.piece, glyph) {
                    (
                        Piece::Tab(Some(_))
                        | Piece::LabelTab(Some(_))
                        | Piece::PositionTab(Some(_), _),
                        _,
                    ) => ObjectPiece::Tab,
                    (_, None) => ObjectPiece::Gap,
                    (_, Some(glyph)) => {
                        let in_rtl = rtl.get(index) == Some(&true);
                        let right_to_left = steps && in_rtl;
                        let (size, _, _) = self.face_numbers(&glyph);
                        let legacy_dash = self.legacy_rtl_dash(glyph.ch);
                        let facts = ObjectGlyph {
                            face: glyph.face,
                            ch: self.writer_char(&glyph),
                            side: self.device.writer_side(glyph.side),
                            right_to_left,
                            text_start: self.starts_text(&glyph, origin.text_from),
                            language: glyph.place.language,
                            equation: self.writer_equation_kind(&glyph),
                            off: (self.device).object_per_glyph(
                                glyph.offset.1,
                                size,
                                (right_to_left, legacy_dash),
                            ),
                        };
                        if glyph.part {
                            ObjectPiece::Part {
                                in_rtl,
                                glyph: facts,
                            }
                        } else {
                            ObjectPiece::Glyph(facts)
                        }
                    }
                }
            })
            .collect();
        let off_baseline = off_baseline_marks(&pieces, &rtl_marks);
        let kinds = (pieces.iter())
            .map(|piece| match *piece {
                ObjectPiece::Glyph(glyph) | ObjectPiece::Part { glyph, .. } => glyph.equation,
                ObjectPiece::Tab | ObjectPiece::Gap => grid::EquationKind::Open,
            })
            .collect();
        ObjectMarks {
            rtl: rtl_marks,
            off_baseline,
            kinds,
        }
    }

    /// Whether `ch` uses Word's pre-Mode-15 breaking-dash path in right-to-left text.
    fn legacy_rtl_dash(&self, ch: char) -> bool {
        self.settings.mode_rules.draws_legacy_rtl_dash(ch)
    }

    fn stretch_after(
        &self,
        placed: &Placed,
        advance: Length,
        glyph: Option<&crate::text::Glyph>,
        (mark, past_written): (bool, bool),
    ) -> After {
        let trailing_end = mark && past_written && is_trailing_space(&placed.piece);
        glyph.filter(|g| !g.part).map_or_else(
            || After::from_gap(&placed.piece),
            |g| After::Glyph(advance, self.device_step(g, self.size_of(g)), trailing_end),
        )
    }

    /// The stretches of right-to-left text (and any embedded left-to-right runs at bidi level
    /// `>= 1` within them) on a line, where `order` gives each piece's bidi level and logical
    /// index, and `mark` says that the line ends its paragraph. A piece with a width that is not
    /// a drawn glyph ends a stretch, as it ends the steps of left-to-right text.
    fn right_to_left_stretches(
        &self,
        line: &Line,
        exact: &[(Length, Length)],
        order: VisualOrder<'_>,
        mark: bool,
    ) -> Vec<Stretch> {
        if order.levels.is_empty() {
            return Vec::new();
        }
        let mut stretches: Vec<Stretch> = Vec::new();
        let mut open = false;
        for (index, (placed, &(x, stretch))) in line.placed.iter().zip(exact).enumerate() {
            let glyph = self.drawn_glyph(&placed.piece);
            let advance = placed.advance + stretch;
            let gap = glyph.is_none() && placed.advance != Length::ZERO;
            let level = order.level(index);
            if level == 0 || gap {
                if let Some(last) = stretches.last_mut().filter(|_| open) {
                    last.next = self.stretch_after(
                        placed,
                        advance,
                        glyph.as_ref(),
                        (mark, index >= order.written),
                    );
                }
                open = false;
                continue;
            }
            let Some(glyph) = glyph.filter(|glyph| !glyph.part) else {
                continue;
            };
            let glyph = StretchGlyph {
                piece: index,
                logical: order.logical_index(index),
                level,
                x,
                advance,
                stretch,
                spacing: self.steps_extra(&glyph) + glyph.cell_lead + glyph.cell_trail,
                grid_pitch: glyph.grid_pitch,
                device: self.device_step(&glyph, self.size_of(&glyph)),
                legacy_dash: level % 2 == 1 && self.legacy_rtl_dash(glyph.ch),
                is_space: is_word_space(glyph.ch),
                right: glyph.offset.0,
            };
            match stretches.last_mut() {
                Some(last) if open => last.glyphs.push(glyph),
                _ => stretches.push(Stretch {
                    glyphs: vec![glyph],
                    next: if mark { After::Mark } else { After::Other },
                }),
            }
            open = true;
        }
        // A pure-LTR span (all glyphs at even bidi level, e.g., Latin-only text inside a `w:bidi`
        // paragraph) has no right-to-left text to mirror and stays on the line's normal LTR steps.
        stretches.retain(|stretch| stretch.glyphs.iter().any(|glyph| glyph.level % 2 == 1));
        stretches
    }

    /// The equation kind that `TextObjects` reads for `glyph`, of a math run when its face is
    /// one of an equation's math text (`Device::writer_equation_kind`).
    fn writer_equation_kind(&self, glyph: &crate::text::Glyph) -> grid::EquationKind {
        let math = self
            .shaper
            .faces()
            .get(glyph.face)
            .is_some_and(|face| face.math.is_equation());
        self.device.writer_equation_kind(glyph.ch, math)
    }

    /// Whether the piece `piece` is a space that trails off its line, the character of `glyph`
    /// and the character that the PDF writer writes for it ([`Self::writer_char`]), as
    /// [`EdgeGlyphs::place`] takes them.
    fn glyph_chars(&self, piece: &Piece, glyph: &crate::text::Glyph) -> (bool, char, char) {
        (is_trailing_space(piece), glyph.ch, self.writer_char(glyph))
    }

    /// The character that `TextObjects` reads for `glyph`: in a run with an active character
    /// border (`w:rPr/w:bdr` visible or `w:frame="1"`) or word-only underline
    /// (`w:u w:val="words"`), Word writes each space as its own text object, like a no-break
    /// space.
    fn writer_char(&self, glyph: &crate::text::Glyph) -> char {
        let ch = self.device.writer_char(glyph.ch);
        if ch == ' '
            && self.shaper.faces().get(glyph.face).is_some_and(|face| {
                face.border == crate::text::RunBorder::Active
                    || face.lines.under == crate::props::Underline::Words
            })
        {
            '\u{a0}'
        } else {
            ch
        }
    }

    /// Whether the writer starts a text object at `glyph`, where `starts` says that the glyph
    /// starts a run of the document or of the line and `glyph_run` a run of the line's glyphs;
    /// `steps` records why.
    fn starts_object(
        &self,
        objects: &mut crate::grid::TextObjects,
        steps: &mut Steps,
        glyph: &crate::text::Glyph,
        (starts, glyph_run): (bool, bool),
    ) -> bool {
        let started = objects.starts(
            self.writer_char(glyph),
            self.device.writer_side(glyph.side),
            starts,
        );
        if started {
            steps.object_started(objects.reason(), glyph_run, glyph);
        }
        started
    }

    /// Flushes waiting run marks, records stepping results, writes `glyph`, and notes splits.
    fn finish_drawn_glyph(
        &mut self,
        (line, exact, origin, index, placed, glyph): (
            &Line,
            &[(Length, Length)],
            &Origin,
            usize,
            &Placed,
            &crate::text::Glyph,
        ),
        (x, at, size, in_rtl, right_to_left, stepped, pdf_steps, flags): (
            Length,
            Length,
            Length,
            bool,
            bool,
            bool,
            Drawn,
            (bool, bool),
        ),
        (check, ended_before): (Option<grid::EdgeCheck>, Option<RunBuilder>),
        (edge_steps, steps, parts, run, drawn, line_marks): (
            &mut EdgeGlyphs,
            &mut Steps,
            &mut LigatureParts,
            &mut Option<RunBuilder>,
            &mut Option<Drawn>,
            &mut rules::LineMarks,
        ),
    ) {
        self.flush_to_step(ended_before, (line, exact, index, at), origin, line_marks);
        let records = edge_steps.records(stepped, check);
        *drawn = Some(Drawn { at, ..pdf_steps });
        if stepped {
            steps.placed(edge_steps.edge.started(), glyph.ch.is_whitespace());
        }
        steps.glyph(glyph, (x, at), records);
        self.write_glyph(
            (line, index, placed, glyph),
            (at, size, right_to_left),
            flags,
            (run, parts, edge_steps),
        );
        let split = ((glyph, in_rtl), (at, placed.advance));
        self.note_split(split, run, origin, (edge_steps, line_marks));
    }

    /// Emits any non-glyph prefix for `placed`, stepping unshown `m:phant` glyphs without ink,
    /// and returns `Some(glyph)` when the piece should be drawn.
    fn next_drawn_glyph(
        &mut self,
        (line, origin, index, placed, x, stretch): (&Line, &Origin, usize, &Placed, Length, Length),
        (edge_steps, steps, objects, device_stretches): (
            &mut EdgeGlyphs,
            &mut Steps,
            &mut grid::TextObjects,
            &mut DeviceStretchCursor,
        ),
        (from_right, trailing, parts, marks): (
            &RightToLeftPlaces,
            Option<(usize, TrailingEnd)>,
            &LigatureParts,
            &ObjectMarks,
        ),
        (run, drawn, line_marks): (
            &mut Option<RunBuilder>,
            &mut Option<Drawn>,
            &mut rules::LineMarks,
        ),
    ) -> Option<crate::text::Glyph> {
        if let Some(glyph) = self.emit_piece_prefix(
            (index, placed, x),
            origin,
            (edge_steps, steps, objects),
            (run, drawn, line_marks),
        ) {
            return Some(glyph);
        }
        self.step_hidden_phantom(
            (line, origin, index, placed, x, stretch),
            marks,
            (
                edge_steps,
                steps,
                device_stretches,
                from_right,
                trailing,
                parts,
            ),
        );
        None
    }

    /// Steps an unshown `m:phant` glyph through device edge tracking without emitting ink.
    fn step_hidden_phantom(
        &self,
        (line, origin, index, placed, x, stretch): (&Line, &Origin, usize, &Placed, Length, Length),
        marks: &ObjectMarks,
        (edge_steps, steps, device_stretches, from_right, trailing, parts): (
            &mut EdgeGlyphs,
            &mut Steps,
            &mut DeviceStretchCursor,
            &RightToLeftPlaces,
            Option<(usize, TrailingEnd)>,
            &LigatureParts,
        ),
    ) {
        let Some(phantom) = self.hidden_phantom_glyph(&placed.piece) else {
            return;
        };
        let (size, _, _) = self.face_numbers(&phantom);
        self.step_equation_end(edge_steps, &phantom, x);
        self.place_line_glyph(
            (line, origin, index, placed, &phantom),
            (x, size, stretch, false, marks, false),
            (
                edge_steps,
                steps,
                device_stretches,
                from_right,
                trailing,
                parts,
            ),
            None,
            x,
        );
    }

    /// The glyph of a piece, when it belongs to an unshown equation phantom (`m:phant` with
    /// `m:show` off): the line draws no ink for it, yet still steps its device edge as Word does.
    /// Empty-slot placeholders (`PhantomEdge::None`) are excluded.
    fn hidden_phantom_glyph(&self, piece: &Piece) -> Option<crate::text::Glyph> {
        let Piece::Glyph(glyph) = *piece else {
            return None;
        };
        if !glyph.math_marks.phantom_edge().in_phantom() {
            return None;
        }
        let phantom = self
            .shaper
            .faces()
            .get(glyph.face)
            .is_some_and(|face| face.math.phantom);
        phantom.then_some(glyph)
    }

    /// The glyph of a piece, when the line draws it. The text of a phantom of an equation that
    /// is not shown takes its room and draws nothing.
    fn drawn_glyph(&self, piece: &Piece) -> Option<crate::text::Glyph> {
        let Piece::Glyph(glyph) = *piece else {
            return None;
        };
        let phantom = self
            .shaper
            .faces()
            .get(glyph.face)
            .is_some_and(|face| face.math.phantom);
        (!phantom).then_some(glyph)
    }

    /// Paints the picture of an inline object that starts at `x`, with the bottom of the
    /// object's box on the exact baseline, or raised or lowered with its run.
    fn picture(&mut self, piece: &Piece, x: Length, origin: &Origin) {
        let Piece::Object {
            width,
            height,
            raised,
            picture: Some(index),
            run_face,
            label,
            ..
        } = *piece
        else {
            return;
        };
        let Some(picture) = self.output.pictures.get(index).cloned() else {
            return;
        };
        // Inline VML pictures (`<w:pict>` and `<w:object>`) follow their run's script shift
        // (`w:vertAlign` subscript/superscript) in addition to `w:position`, without changing line
        // height. DrawingML `<wp:inline>` pictures ignore `w:vertAlign`.
        let script_rise = if picture.from_vml {
            run_face
                .and_then(|face| self.shaper.faces().get(face))
                .map_or(Length::ZERO, |face| face.rise)
        } else {
            Length::ZERO
        };
        let shift = raised + script_rise;
        let align_shift = self.centered_middle.map_or(Length::ZERO, |middle| {
            self.object_centered_shift(middle, height)
        });
        // A picture stands on the exact baseline and starts at the exact place of its line,
        // neither of which lands on the device grid, unless its image lies on the device's dots.
        let top = origin.unrounded_baseline + align_shift - height - shift;
        // On a centered or right-aligned line that the device moved, the target may keep a
        // DrawingML picture at its place in the line laid out from the exact start.
        let moved = decisions::aligned_picture_shift(
            &self.context.quirks,
            (origin.aligned_move, picture.from_vml),
        );
        let exact_x = x + origin.grid_shift + moved;
        let upright = match self.column.within {
            Within::TurnedFrame(_, turn, _) => {
                decisions::upright_picture(&self.context.quirks, turn)
            }
            Within::Page | Within::Cell(..) => None,
        };
        // A picture in a text box or frame clips immediately to the box's text area; in a table
        // cell, `CellClips` clips it to the device-snapped cell box; elsewhere it clips to its
        // paragraph's full vertical band on this page/column once the paragraph finishes, on a
        // target that cuts inline pictures. A VML picture or the picture of an OLE object takes
        // none of these cuts: it shows whole, and no cell clip cuts it, as none cuts a floating
        // drawing in the cell.
        let cut = !picture.from_vml;
        let story = self.story.as_ref().map(|story| &story.kind);
        let in_cell = self.column.cell.is_some();
        let device = &self.device;
        let box_cut = cut
            .then(|| {
                decisions::inline_picture_cut(&self.context.quirks, || match story {
                    Some(
                        crate::layout::StoryKind::TextBox { inside, .. }
                        | crate::layout::StoryKind::Frame { inside, .. },
                    ) => inside.map(|edges| PictureCut::Box(edges).snapped(device)),
                    _ => None,
                })
            })
            .flatten();
        let defer_paragraph = cut
            && box_cut.is_none()
            && !in_cell
            && decisions::inline_picture_cut(&self.context.quirks, || Some(())).is_some();
        let shown = self.show_figure(picture.figure().filter(|_| !label));
        let base = self.items.len();
        let (items, pending) = match upright {
            Some(turn) => (
                self.upright_picture(&picture, (exact_x, top, width, height), turn),
                None,
            ),
            None if picture.lies_on_device_dots() => {
                let bottom = origin.baseline - shift;
                let (drawn, dot_shift) =
                    self.picture_on_dots(&picture, (x, bottom), (top, box_cut));
                let clip = defer_paragraph
                    .then(|| {
                        self.paragraph_picture_clip(
                            base,
                            drawn.image,
                            drawn.bounds,
                            Some(dot_shift),
                        )
                    })
                    .flatten();
                (drawn.items, clip)
            }
            None => {
                let drawn = self.picture_items_in(&picture, exact_x, top, box_cut);
                let clip = defer_paragraph
                    .then(|| self.paragraph_picture_clip(base, drawn.image, drawn.bounds, None))
                    .flatten();
                (drawn.items, clip)
            }
        };
        if in_cell && !cut {
            self.items.push_drawing(items, false);
        } else {
            self.items.extend(items);
        }
        if let Some(shown) = shown {
            self.items.set_source(shown);
        }
        if let Some(clip) = pending {
            self.items.push_paragraph_picture(clip);
        }
    }

    /// Makes the items that come next show the figure `figure` of the paragraph whose items
    /// the layout adds, when there is one and the items are a paragraph's, and gives the item
    /// source that it replaces, which the caller sets back after the figure's items.
    fn show_figure(&mut self, figure: Option<Figure>) -> Option<ItemSource> {
        let figure = figure.filter(|_| self.items.shows_paragraph())?;
        let id = self.output.add_figure(figure)?;
        Some(self.items.show_figure(id))
    }

    /// Builds a deferred paragraph-band clip (plus optional multi-column gutter forwarding) for a
    /// DrawingML inline picture laid out outside a text box, frame, or table cell under
    /// `InlinePictureClip::LineBox`.
    fn paragraph_picture_clip(
        &self,
        base: usize,
        image: std::ops::Range<usize>,
        bounds: Option<f_office_units::Edges<Length>>,
        dot_shift: Option<(Length, Length)>,
    ) -> Option<crate::layout::page_items::ParagraphPictureClip> {
        if image.is_empty() {
            return None;
        }
        let column = (self.story.is_none() && self.columns.len() >= 2).then_some(self.column_index);
        Some(crate::layout::page_items::ParagraphPictureClip {
            entries: (base + image.start)..(base + image.end),
            bounds: bounds?,
            dot_shift,
            column,
        })
    }

    /// Draws a picture whose image lies on the device's dots (`Picture::lies_on_device_dots`): its
    /// left edge on the dot of its place `x` on its line, its bottom on the dot of `bottom`, the
    /// line's baseline on the device with the picture's drop and raise, and its width and
    /// height in the nearest whole dots, a half up; then each edge in the nearest twip, a half
    /// up. Returns the drawn items together with the `(top, bottom)` shift from the exact place
    /// so deferred paragraph cuts move with the picture's own edges.
    fn picture_on_dots(
        &mut self,
        picture: &crate::picture::Picture,
        (x, bottom): (Length, Length),
        (exact_top, band): (Length, Option<PictureCut>),
    ) -> (crate::layout::metafile::DrawnPicture, (Length, Length)) {
        let device = self.device;
        let (left, bottom) = (device.snap(x), device.snap(bottom));
        let (right, top) = (
            left + device.snap(picture.width),
            bottom - device.snap(picture.height),
        );
        let [left, top, right, bottom] =
            [left, top, right, bottom].map(|edge| edge.nearest_whole(Length::UNITS_PER_TWIP));
        let mut drawn = picture.clone();
        (drawn.width, drawn.height) = (right - left, bottom - top);
        let exact_top = exact_top + picture.top;
        let exact_bottom = exact_top + picture.height;
        let shift = (top - exact_top, bottom - exact_bottom);
        let band = band.map(|band| band.moved(shift));
        (
            self.picture_items_in(&drawn, left - picture.left, top - picture.top, band),
            shift,
        )
    }

    /// Draws a picture in the frame of a turned cell whose turn onto the page is `turn`, in its
    /// room from `(x, top)`, `width` long on its line and `height` across it, which takes the
    /// picture's height along the line and its width across. The picture stays upright on the
    /// page, and the frame's turn moves only its centre, so its own box is drawn about the
    /// centre of its room. For text that reads up the room lies at its mirror place along the
    /// frame: as far from the frame's end as the line puts it from the start.
    fn upright_picture(
        &mut self,
        picture: &crate::picture::Picture,
        (x, top, width, height): (Length, Length, Length, Length),
        turn: f_office_paint::Turn,
    ) -> Vec<Item> {
        let half = |length: Length| length.div_toward_zero(2);
        let along = x + half(width);
        let along = if turn == crate::layout::table::UP {
            self.column.left + self.column.left + self.column.width - along
        } else {
            along
        };
        // The picture's own box is as wide as its room is high, and as high as the room is
        // long.
        self.picture_items(
            picture,
            along - half(height),
            top + half(height) - half(width),
        )
    }

    /// Draws any inline picture, inline drawing, or rule/line piece at `(x, origin)`, aligning
    /// check boxes with `edge_steps` and recording inline-object backgrounds and underlines. A
    /// line of a right-to-left paragraph draws a check box's square where the target puts it
    /// against its room ([`decisions::right_to_left_check_box_x`]).
    fn draw_object_and_lines(
        &mut self,
        piece: &Piece,
        x: Length,
        origin: &Origin,
        edge_steps: &mut EdgeGlyphs,
        marks: &mut rules::LineMarks,
    ) {
        let x = edge_steps.piece_x(&self.device, piece, x);
        self.record_object_marks(piece, x, origin, marks);
        self.picture(piece, x, origin);
        self.inline_drawing(piece, x, origin);
        let lines_x = match *piece {
            Piece::CheckBox { width, .. } if origin.right_to_left.is_some() => {
                decisions::right_to_left_check_box_x(&self.context.quirks, x, width)
            }
            _ => x,
        };
        self.draw_lines_of(piece, lines_x, origin.baseline);
    }

    /// Records a non-rule inline object's run background and underline into `marks`, or breaks
    /// contiguous spans when the object has no run background or underline.
    fn record_object_marks(
        &self,
        piece: &Piece,
        x: Length,
        origin: &Origin,
        marks: &mut rules::LineMarks,
    ) {
        let Piece::Object {
            width,
            drawing,
            run_face,
            ..
        } = *piece
        else {
            return;
        };
        let is_rule =
            drawing.is_some_and(|i| self.output.drawing(i).is_some_and(|d| d.rule.is_some()));
        if is_rule || width <= Length::ZERO {
            marks.break_all();
            return;
        }
        let Some((index, face)) =
            run_face.and_then(|i| self.shaper.faces().get(i).copied().map(|f| (i, f)))
        else {
            marks.break_all();
            return;
        };
        let span = (x, x + width);
        let band = self.run_background_band(None, origin, origin.baseline, &face);
        marks.push_background(face.background_fill(), span, band);
        if face.lines.under == crate::props::Underline::None {
            marks.break_underline();
        } else {
            let single = self.single_underline(index, &face);
            marks.push_underline(rules::UnderlineSeg {
                kind: face.lines.under,
                color: face.underline_color(),
                span,
                baseline: origin.baseline,
                single,
                room: self.underline_room(index, &face),
                rise: self.device.face_rise(&face),
            });
        }
    }

    /// Whether any piece on `line` has a face carrying a run highlight or run shading.
    fn line_has_run_background(&self, line: &Line) -> bool {
        let faces = self.shaper.faces();
        line.placed.iter().any(|placed| {
            let face = match placed.piece {
                Piece::Glyph(g) => Some(g.face),
                Piece::Tab(f) | Piece::LabelTab(f) | Piece::PositionTab(f, _) => f,
                Piece::Object { run_face, .. } => run_face,
                _ => None,
            };
            face.and_then(|i| faces.get(i))
                .is_some_and(|f| f.background_fill().is_some())
        })
    }

    /// Opens line-level deferred marks and records any full-equation outer backgrounds or borders
    /// lifted from an `m:oMath`'s first top-level item.
    fn open_line_marks(
        &mut self,
        line: &Line,
        exact: &[(Length, Length)],
        origin: &Origin,
    ) -> rules::LineMarks {
        let has_bg = self.line_has_run_background(line);
        let mut marks = rules::LineMarks::open(&mut self.items, has_bg);
        self.record_equation_outer_marks(line, exact, origin, has_bg, &mut marks);
        marks
    }

    /// Emits full-equation outer backgrounds or borders for any `m:oMath` on `line` whose first
    /// top-level item carries run shading, highlight, or a character border. Painted before
    /// per-run backgrounds so inner run highlights and shadings layer cleanly on top.
    fn record_equation_outer_marks(
        &self,
        line: &Line,
        exact: &[(Length, Length)],
        origin: &Origin,
        has_bg: bool,
        marks: &mut rules::LineMarks,
    ) {
        if !has_bg && !self.shaper.has_run_borders() {
            return;
        }
        let Some(band) = origin.highlight_band else {
            return;
        };
        let faces = self.shaper.faces();
        let mut active: Option<OuterEquationMark> = None;
        for (placed, &(x, _)) in line.placed.iter().zip(exact) {
            self.step_outer_equation_mark(&mut active, (placed, x), &faces, band, marks);
        }
        self.flush_outer_equation_mark(&mut active, band, marks);
    }

    fn step_outer_equation_mark(
        &self,
        active: &mut Option<OuterEquationMark>,
        (placed, x): (&Placed, Length),
        faces: &crate::text::Faces,
        band: (Length, Length),
        marks: &mut rules::LineMarks,
    ) {
        let piece_face_span = match placed.piece {
            Piece::Glyph(glyph) => Some((glyph.face, x, x + placed.advance)),
            Piece::Bar { face, width } | Piece::Vinculum { face, width, .. } => {
                Some((face, x, x + width))
            }
            Piece::BorderPad(pad) => {
                if let Some(cur) = active.as_mut()
                    && matches!(cur.kind, OuterMarkKind::Bg(_))
                {
                    cur.extend(x, x + pad);
                }
                return;
            }
            Piece::Shift(_)
            | Piece::ScriptPart(_)
            | Piece::Diagonal { .. }
            | Piece::Strut(_)
            | Piece::MathStrut(_) => {
                return;
            }
            _ => {
                self.flush_outer_equation_mark(active, band, marks);
                return;
            }
        };
        let Some((face_id, start, end)) = piece_face_span else {
            return;
        };
        let Some(face) = faces.get(face_id) else {
            self.flush_outer_equation_mark(active, band, marks);
            return;
        };
        match face.math.outer {
            crate::props::EquationOuter::FirstBg | crate::props::EquationOuter::FirstBorder => {
                if active.as_ref().is_some_and(|cur| cur.seen_following) {
                    self.flush_outer_equation_mark(active, band, marks);
                }
                if let Some(cur) = active.as_mut() {
                    cur.extend(start, end);
                } else if let Some(kind) = self.outer_mark_kind(face) {
                    *active = Some(OuterEquationMark {
                        kind,
                        start,
                        end,
                        seen_following: false,
                    });
                }
            }
            crate::props::EquationOuter::Following => {
                if let Some(cur) = active.as_mut() {
                    cur.extend(start, end);
                    cur.seen_following = true;
                }
            }
            crate::props::EquationOuter::Outside | crate::props::EquationOuter::Inside => {
                self.flush_outer_equation_mark(active, band, marks);
            }
        }
    }

    fn outer_mark_kind(&self, face: &Face) -> Option<OuterMarkKind> {
        match face.math.outer {
            crate::props::EquationOuter::FirstBg => face.background_fill().map(OuterMarkKind::Bg),
            crate::props::EquationOuter::FirstBorder => {
                let id = face.border_spec?;
                let border = self.shaper.run_border(id)?;
                Some(OuterMarkKind::Border(id, border, face.background_fill()))
            }
            _ => None,
        }
    }

    fn flush_outer_equation_mark(
        &self,
        slot: &mut Option<OuterEquationMark>,
        band: (Length, Length),
        marks: &mut rules::LineMarks,
    ) {
        let Some(mark) = slot.take() else {
            return;
        };
        if mark.end <= mark.start {
            return;
        }
        match mark.kind {
            OuterMarkKind::Bg(fill) => {
                marks.push_background(Some(fill), (mark.start, mark.end), band);
                marks.break_all();
            }
            OuterMarkKind::Border(id, border, bg) => {
                if let Some(fill) = bg {
                    marks.push_background(Some(fill), (mark.start, mark.end), band);
                    marks.break_all();
                }
                let horiz_pad =
                    self.device
                        .snap(crate::layout::paragraph::box_corners::math_run_border_pad(
                            border,
                        ));
                marks.push_run_border(rules::RunBorderSeg {
                    id,
                    border,
                    span: (mark.start, mark.end),
                    has_visible: true,
                    top: band.0,
                    bottom: band.1,
                    horiz_pad,
                    vert_pad: Length::ZERO,
                    clamp: None,
                });
                marks.break_run_border();
            }
        }
    }

    /// Tight glyph-ink vertical `(top, bottom)` band of a math run, snapped to whole device dots
    /// around the run's drawn baseline and always including the baseline itself.
    fn math_run_ink_band(
        &self,
        run: &RunBuilder,
        face: &Face,
        baseline: Length,
    ) -> Option<(Length, Length)> {
        let mut low = Length::ZERO;
        let mut high = Length::ZERO;
        let mut any = false;
        for glyph in &run.glyphs {
            if let Some((g_low, g_high)) = self.shaper.glyph_ink_dots(run.face, glyph.id) {
                low = low.min(g_low);
                high = high.max(g_high);
                any = true;
            }
        }
        if !any {
            return None;
        }
        let glyph_baseline = baseline - self.device.face_rise(face);
        Some((glyph_baseline - high, glyph_baseline - low))
    }

    /// The `(top, bottom)` vertical band for a run's highlight or shading: tight glyph-ink band
    /// for runs inside an `m:oMath` equation, or the line's unified band unless the run is
    /// vertically shifted by `centered_middle` or has no line band.
    fn run_background_band(
        &self,
        run: Option<&RunBuilder>,
        origin: &Origin,
        baseline: Length,
        face: &Face,
    ) -> (Length, Length) {
        let base_band = if face.math.outer.in_equation() {
            run.and_then(|run| self.math_run_ink_band(run, face, baseline))
        } else if self.centered_middle.is_none() {
            origin.highlight_band
        } else {
            None
        };
        if let Some((mut top, mut bottom)) = base_band {
            if face.background_source != crate::text::BackgroundSource::Highlight
                && let Some(id) = face.border_spec
                && let Some(border) = self.shaper.run_border(id)
            {
                let pad =
                    crate::layout::paragraph::box_corners::run_border_pad(&self.device, border);
                if bottom - top > pad * 2 {
                    top += pad;
                    bottom -= pad;
                }
            }
            return (top, bottom);
        }
        (baseline - face.ascent(), baseline + face.descent())
    }

    /// Exact piece places for `line`, advancing text pieces after each inline object that the
    /// device's right-edge steps go across by its whole-dot device step ([`Self::object_step`]).
    /// Tabs reset the accumulated shift to their absolute stop, and inline objects keep their
    /// unshifted line positions for drawing.
    fn line_exact_places(
        &self,
        line: &Line,
        order: VisualOrder<'_>,
        origin: &Origin,
        departures: &[Length],
    ) -> Vec<(Length, Length)> {
        let mut exact = exact_places(
            line,
            order,
            origin,
            departures,
            self.shaper.faces(),
            !self.device.aligns_on_dots(),
        );
        let mut shift = Length::ZERO;
        for (placed, (x, _)) in line.placed.iter().zip(&mut exact) {
            if matches!(
                placed.piece,
                Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
            ) {
                shift = Length::ZERO;
            } else if !matches!(placed.piece, Piece::Object { .. }) {
                *x += shift;
            }
            if let Some(step) = self.object_step(placed) {
                shift += step - placed.advance;
            }
        }
        exact
    }

    /// The whole-dot device step across an inline object or a `FORMCHECKBOX` form field, when
    /// the device continues right-edge steps across inline objects: across a DrawingML inline
    /// object (`wp:inline`) its width in whole twips and then whole dots, across a check box its
    /// width on the nearest dot, and across a VML picture or OLE object the step of
    /// `decisions::vml_object_step`; `None` for other pieces, and where the steps start again.
    fn object_step(&self, placed: &Placed) -> Option<Length> {
        match placed.piece {
            Piece::BorderPad(pad) => Some(pad),
            Piece::CheckBox { width, .. } => {
                grid::EdgeSteps::inline_object_step(&self.device, width)
                    .map(|_| self.device.snap(width))
            }
            Piece::Object {
                picture, drawing, ..
            } => {
                let drawingml = match (picture, drawing) {
                    (Some(index), _)
                        if self.output.pictures.get(index).is_some_and(|p| p.from_vml) =>
                    {
                        return decisions::vml_object_step(
                            &self.context.quirks,
                            &self.device,
                            placed.advance,
                        );
                    }
                    (Some(index), _) => self.output.pictures.get(index).is_some(),
                    (_, Some(index)) => self
                        .output
                        .drawing(index)
                        .is_some_and(|d| d.extent.is_some()),
                    (None, None) => false,
                };
                drawingml
                    .then(|| grid::EdgeSteps::inline_object_step(&self.device, placed.advance))
                    .flatten()
            }
            _ => None,
        }
    }

    /// Draws the shape and the text box of an inline drawing that starts at `x`, with the
    /// bottom of its room on the baseline, or raised or lowered with its run, in the order of
    /// the text. A drawing that drops stands `drop` lower.
    fn inline_drawing(&mut self, piece: &Piece, x: Length, origin: &Origin) {
        let Piece::Object {
            height,
            raised,
            drawing: Some(index),
            ..
        } = *piece
        else {
            return;
        };
        let Some(drawing) = self.output.drawing(index).cloned() else {
            return;
        };
        if let Some(rule) = drawing.rule {
            let bottom = origin.rule_bottom.unwrap_or(origin.baseline);
            self.horizontal_rule(&drawing, rule, x, bottom);
            return;
        }
        let drop = if drawing.drops {
            origin.drop
        } else {
            Length::ZERO
        };
        let size = Size::of(&drawing.shape);
        // An inline drawing starting its line (`x == origin.x`) keeps `origin.grid_shift`,
        // standing at the exact un-snapped line start just as inline pictures do; after preceding
        // text it continues from the stepped text cursor `x`.
        let exact_x = if x == origin.x {
            x + origin.grid_shift
        } else {
            x
        };
        // A shape with an anchor lock stands inside its outline's room, placed from the room's
        // bottom; another shape that takes such a room stands at its top left corner.
        let (left, top, size) = if let Some((bottom, room)) = origin
            .anchor_bottom
            .filter(|_| drawing.anchor_locked)
            .and_then(|bottom| self.anchor_room(index).map(|room| (bottom, room)))
        {
            // The shape takes the height of its room, and the drawing stays as it is.
            (
                exact_x + room.above,
                bottom.nearest_whole(Length::UNITS_PER_TWIP) - room.below,
                size.with_height(room.height),
            )
        } else {
            let align_shift = self.centered_middle.map_or(Length::ZERO, |middle| {
                self.object_centered_shift(middle, height)
            });
            let baseline = decisions::inline_shape_baseline(
                &self.context.quirks,
                origin.baseline,
                origin.unrounded_baseline,
            );
            let top = baseline + align_shift + drop - height - raised + drawing.top;
            // A VML shape stands on whole twips where the target says so.
            let top = if drawing.drops {
                decisions::vml_shape_top(&self.context.quirks, top)
            } else {
                top
            };
            (exact_x + drawing.left, top, size)
        };
        let items = self.draw_sized((&drawing.shape, size), left, top);
        let shown = self.show_figure(drawing.shape.figure());
        match self.chart_drawn_bounds((&drawing.shape, size), left, top) {
            Some(bounds) if self.cuts_inline_chart() => self.inline_chart(items, bounds),
            _ => self.items.extend(items),
        }
        if let Some(shown) = shown {
            self.items.set_source(shown);
        }
    }

    /// Whether an inline chart on this line shows nothing above or below the box of its line
    /// ([`decisions::inline_chart_cut`]): on a target that cuts such a chart, outside a text box,
    /// a frame and a table cell.
    fn cuts_inline_chart(&self) -> bool {
        let in_box = matches!(
            self.story.as_ref().map(|story| &story.kind),
            Some(crate::layout::StoryKind::TextBox { .. } | crate::layout::StoryKind::Frame { .. })
        );
        decisions::inline_chart_cut(&self.context.quirks) && !in_box && self.column.cell.is_none()
    }

    /// Paints the `items` of an inline chart, which lie in `bounds`, in one group of the page's
    /// items that waits, as an inline picture does, for the band of its paragraph on this page
    /// and column, which cuts the whole chart above and below.
    fn inline_chart(&mut self, items: Vec<Item>, bounds: f_office_units::Edges<Length>) {
        let at = self.items.len();
        self.items.push(Item::Group(Group {
            items,
            clip: None,
            places: GroupPlaces::Page,
            opacity: f_office_paint::Opacity::FULL,
            mask: None,
        }));
        self.items
            .push_paragraph_picture(crate::layout::page_items::ParagraphPictureClip {
                entries: at..at + 1,
                bounds,
                dot_shift: None,
                column: None,
            });
    }

    /// Draws the leader and the marks of the tab `placed`, the line's piece `index`, at `x`. A
    /// tab ends the run before it, so that the run's fill and lines stop at the tab, and the
    /// tab records those of its own run. Returns `true` when `placed` was a tab with a face.
    fn tab(
        &mut self,
        (index, placed, x): (usize, &Placed, Length),
        origin: &Origin,
        (edge_steps, steps): (&mut EdgeGlyphs, &mut Steps),
        run: &mut Option<RunBuilder>,
        marks: &mut rules::LineMarks,
    ) -> bool {
        let (Piece::Tab(Some(face))
        | Piece::LabelTab(Some(face))
        | Piece::PositionTab(Some(face), _)) = placed.piece
        else {
            return false;
        };
        let baseline = origin.baseline;
        let span = (x, placed.advance);
        if let Some(ch) = placed.leader {
            let ends = decisions::drawn_leader_ends(&self.context.quirks, || {
                edge_steps.leader_ends(&self.device, (index, placed, origin), span)
            });
            edge_steps.finish(run.as_mut());
            self.flush_at_text_end(run.take(), origin, (edge_steps, marks));
            self.leader(face, ch, (span, ends), (origin, steps));
        }
        edge_steps.finish(run.as_mut());
        self.flush_at_text_end(run.take(), origin, (edge_steps, marks));
        let band = self
            .centered_middle
            .is_none()
            .then_some(origin.highlight_band)
            .flatten();
        self.tab_marks(face, span, (baseline, band), marks);
        true
    }

    /// Fills a tab's space with leader characters that end where the tab ends, or between the
    /// drawn places `ends` of the text around the tab ([`leader_cells`]). The PDF writer
    /// draws a leader in text objects of [`params::LEADER_OBJECT_GLYPHS`] characters, counted
    /// from its first character. Each object starts at its first character's place, and the
    /// writer steps the characters after it as it steps text. The line's record `steps` gets
    /// each character.
    fn leader(
        &mut self,
        face: FaceIndex,
        ch: char,
        (span, ends): ((Length, Length), Option<(Length, Length)>),
        (origin, steps): (&Origin, &mut Steps),
    ) {
        let Some(glyph) = self.shaper.glyph(face, ch) else {
            return;
        };
        let step = self.leader_step(&glyph);
        if step <= Length::ZERO {
            return;
        }
        let (first, last) = leader_cells(span, ends, step);
        let count = (last - first).max(0);
        let start = step * first;
        let (size, em, stand_in) =
            self.shaper
                .faces()
                .get(face)
                .map_or((Length::ZERO, 1, false), |face| {
                    (
                        face.size,
                        i64::from(face.metrics.units_per_em),
                        face.standing.font,
                    )
                });
        // As in text, a face that stands in for the named font keeps its exact places at a
        // size off the grid.
        let exact_places = stand_in && self.device.snap(size) != size;
        let mut builder = RunBuilder::new(face);
        let mut drawn: Option<Drawn> = None;
        let mut edge_steps = EdgeGlyphs::new(&self.device);
        for (index, exact) in (0..count).map(|i| start + step * i).enumerate() {
            let placed = Placed {
                piece: Piece::Glyph(glyph),
                x: Length::ZERO,
                advance: glyph.advance,
                leader: None,
                tab: None,
            };
            let starts = index % params::LEADER_OBJECT_GLYPHS == 0;
            let previous = drawn.filter(|_| !starts && !exact_places);
            let pdf_steps = drawn_x(&self.device, previous, (exact, step), (size, em));
            let at = edge_steps
                .place_leader(
                    &self.device,
                    (exact, step, size),
                    (starts, glyph.written),
                    Some(&mut builder),
                )
                .unwrap_or(pdf_steps.at);
            drawn = Some(Drawn { at, ..pdf_steps });
            steps.leader(exact, at);
            builder.push((ch, glyph.id, None), at, &placed, false);
            builder.shift_last(glyph.offset);
        }
        edge_steps.finish(Some(&mut builder));
        self.flush(Some(builder), origin, None);
    }

    /// The step of the grid of a tab leader whose character is `glyph`: under
    /// `LeaderSteps::DeviceWidths`, the character's device width at its size in whole dots per
    /// em, a half up, for a face of the target's own on a target that steps glyphs by whole
    /// dots; else the character's advance, rounded to the target's leader step.
    fn leader_step(&self, glyph: &crate::text::Glyph) -> Length {
        let measured = decisions::leader_device_width(&self.context.quirks, || {
            let size = self
                .shaper
                .faces()
                .get(glyph.face)
                .map_or(Length::ZERO, |face| face.size);
            let per_em = self.device.count(size, Rounding::HalfUp);
            self.shaper
                .leader_width(glyph.face, self.shaper.width_glyph(glyph), per_em)
        });
        measured.map_or_else(
            || self.device.leader_step(glyph.advance),
            |dots| self.device.dots(dots),
        )
    }

    /// Draws `run` where the line's text stops, at a piece that is no glyph or at the line's
    /// end, after the runs that wait for the end of a split cluster, whose edges inside it take
    /// their places from the end of the cluster.
    fn flush_at_text_end(
        &mut self,
        mut run: Option<RunBuilder>,
        origin: &Origin,
        (edge_steps, marks): (&mut EdgeGlyphs, &mut rules::LineMarks),
    ) {
        let device = self.device;
        for held in edge_steps.split.end_text(&device, run.as_mut()) {
            self.flush(Some(held), origin, Some(marks));
        }
        self.flush(run, origin, Some(marks));
    }

    /// Notes `glyph`, which lies in text that reads from the right when `right_to_left`, at
    /// its place `at` with its advance, for the line's split clusters, where `run` is the run
    /// that it joins, and draws the runs that waited for its place.
    fn note_split(
        &mut self,
        ((glyph, right_to_left), (at, advance)): ((&crate::text::Glyph, bool), (Length, Length)),
        run: &mut Option<RunBuilder>,
        origin: &Origin,
        (edge_steps, marks): (&mut EdgeGlyphs, &mut rules::LineMarks),
    ) {
        let device = self.device;
        let placed = (glyph, right_to_left);
        for held in edge_steps
            .split
            .placed(&device, placed, (at, advance), run.as_mut())
        {
            self.flush(Some(held), origin, Some(marks));
        }
    }

    fn flush(
        &mut self,
        run: Option<RunBuilder>,
        origin: &Origin,
        marks: Option<&mut rules::LineMarks>,
    ) {
        let Some(mut run) = run else {
            return;
        };
        let Some(face) = self.shaper.faces().get(run.face).copied() else {
            return;
        };
        run.step_edges.0 = origin.lead_end;
        // A run of the label alone shows that part of its paragraph, and any other run the
        // characters of its paragraph's runs; its fills and lines show the language that its
        // text starts with, and its glyphs each their own.
        let label = run.shows_label_alone();
        let shown = (self.items).show_part(label, (run.runs, run.languages.first_language()));
        let languages = std::mem::take(&mut run.languages);
        // On a centered line whose pieces' middles lie on one line, each run moves to its
        // face's place, in whole dots of the device.
        // quirk: CenteredLine::MiddlesShared (src/quirks.rs)
        let baseline = origin.baseline
            + self.centered_middle.map_or(Length::ZERO, |middle| {
                self.centered_shift(middle, run.face, &face)
            });
        let marked = self.marked_span(&run, origin);
        let span = marked.unwrap_or((Length::ZERO, Length::ZERO));
        if let Some(marks) = marks {
            self.record_run_marks(&run, marked, &face, origin, baseline, marks);
            let strikes = rules::strike_lines(&self.device, &face, span, baseline);
            self.items.extend(strikes.into_iter().map(Item::Rect));
        }
        let needs_outlines = face.shadow.is_some()
            || face.glow.is_some()
            || face.reflection.is_some()
            || face.relief.is_some()
            || matches!(
                face.text_fill,
                DrawnTextFill::White | DrawnTextFill::Gradient(_) | DrawnTextFill::Translucent(_)
            );
        let outline_inputs = needs_outlines.then(|| {
            let places = run.device_places(&self.device, &face, baseline);
            let size = self.device.snap(face.size);
            let turn = (self.device).glyph_turn(
                size,
                &face.metrics,
                face.scale,
                face.standing.synthetic_italic,
            );
            (places, size, turn)
        });
        // Reflection, shadow, glow, and legacy relief lie under the run's text.
        if let Some((places, size, turn)) = outline_inputs.as_ref() {
            self.emit_run_effects(&face, (*size, *turn), baseline, places);
        }
        let bold_outline = (face.bold_drawing == BoldDrawing::TextToo)
            .then(|| BoldOutline::of(self.device.snap(face.size)));
        let (filled, emit_glyphs) =
            self.emit_special_text_fill(&face, span, baseline, outline_inputs.as_ref());
        if face.outline_path_fill.is_some() {
            run.use_device_xs();
        }
        let pieces = std::mem::take(&mut run.pieces);
        let advances = std::mem::take(&mut run.advances);
        let horizontal = std::mem::take(&mut run.horizontal);
        let pushed = run.device_xs.first().copied().unwrap_or(Length::ZERO);
        let upright_places = self.upright_places(&run);
        let mut glyphs = run.finish(&self.device, &face, baseline, filled);
        let places = pieces.into_iter().zip(&glyphs.glyphs);
        self.glyph_places
            .extend(places.filter_map(|(piece, glyph)| piece.map(|piece| (piece, glyph.x))));
        apply_relief_shift(&mut glyphs, &face);
        if emit_glyphs && !glyphs.glyphs.is_empty() {
            let emphasis_marks = face
                .emphasis
                .map_or_default(|em| self.build_emphasis_marks(&face, em, &glyphs, &advances));
            // A horizontal run that stands upright is drawn as a whole.
            let languages = if horizontal.is_empty() {
                languages
            } else {
                LanguageParts::default()
            };
            self.emit_languages(
                &face,
                glyphs,
                (&languages, label, shown),
                (&horizontal, &upright_places, pushed, bold_outline),
            );
            self.items.extend(emphasis_marks);
        }
        self.items.set_source(shown);
    }

    /// Emits `glyphs`, the finished glyphs of a run of `face`, as an item for each of their
    /// parts in one language that `languages` holds ([`LanguageParts::cut`]), as the writer ends
    /// a text object where the language of the text changes: each shows the characters of its
    /// part in its language, or the label of their paragraph alone where `label` holds, as a part
    /// of `outside`, the item source outside the run. A run that stays whole keeps the source
    /// that the layout set for it, and so do the items after it. Each item is drawn with
    /// `horizontal`, its glyphs' places of `upright_places`, `pushed` and `bold_outline`
    /// ([`Self::emit_glyph_run`]).
    fn emit_languages(
        &mut self,
        face: &Face,
        glyphs: GlyphRun,
        (languages, label, outside): (&LanguageParts, bool, ItemSource),
        (horizontal, upright_places, pushed, bold_outline): (
            &[HorizontalPlace],
            &[Length],
            Length,
            Option<BoldOutline>,
        ),
    ) {
        let whole = self.items.set_source(outside);
        for piece in languages.cut(glyphs) {
            let upright = if let Some(part) = piece.part {
                self.items.show_part(label, (part.runs, part.language));
                upright_places.get(piece.glyphs).unwrap_or_default()
            } else {
                self.items.set_source(whole);
                upright_places
            };
            let runs = match bold_outline {
                Some(form) => form.runs(piece.run, face),
                None => vec![piece.run],
            };
            for run in runs {
                self.emit_glyph_run(face, run, horizontal, upright, pushed);
            }
            self.items.set_source(outside);
        }
        self.items.set_source(whole);
    }

    /// Emits a finished glyph run onto the page, handling turned frames, color emoji expansion,
    /// and vector-path outlined text placement/sRGB round-trip when `face.outline_path_fill` is
    /// `Some`. `upright_places` holds the places of the glyphs that a turned frame stands upright
    /// ([`Self::upright_places`]).
    fn emit_glyph_run(
        &mut self,
        face: &Face,
        mut glyphs: GlyphRun,
        horizontal: &[HorizontalPlace],
        upright_places: &[Length],
        pushed: Length,
    ) {
        if let Some(fill) = face.outline_path_fill {
            glyphs.color = fill;
        }
        let mut items = Vec::new();
        match (self.east_asian_axis, self.column.within) {
            (Some(axis), Within::TurnedFrame(_, turn, _)) if !horizontal.is_empty() => {
                let width = horizontal.first().map_or(Length::ZERO, |place| place.width);
                let across = decisions::horizontal_across(
                    &self.context.quirks,
                    &self.device,
                    (width, glyphs.size, axis),
                );
                let along = horizontal
                    .first()
                    .map_or(pushed, |place| pushed - place.along + place.baseline);
                let stood = stand_horizontal(glyphs, horizontal, (along, across), turn);
                items.push(Item::Glyphs(stood));
            }
            (Some(axis), Within::TurnedFrame(_, turn, kind)) => {
                let upright_axis = if self.centered_middle.is_some() {
                    let descent = face.scale(i64::from(face.metrics.descent));
                    (face.win_top() - descent).div_toward_zero(2)
                } else {
                    axis
                };
                items.extend(self.stand_upright(
                    glyphs,
                    face,
                    (upright_axis, turn, kind),
                    upright_places,
                ));
            }
            (_, Within::Cell(_, _, CellGlyphs::EastAsianTurned))
                if glyphs.glyphs.iter().any(|glyph| {
                    glyphs
                        .glyph_text(glyph)
                        .and_then(|text| text.chars().next())
                        .is_some_and(|ch| CharacterClass::EastAsianFont.contains(ch))
                }) =>
            {
                let descent = face.scale(i64::from(face.metrics.descent));
                let axis = (face.win_top() - descent).div_toward_zero(2);
                items.extend(self.stand_upright(
                    glyphs,
                    face,
                    (
                        axis,
                        crate::layout::table::DOWN,
                        TurnedGlyphs::EastAsianUpright(Length::ZERO),
                    ),
                    upright_places,
                ));
            }
            _ => items.extend(super::color_emoji::expand_color_glyph_run(
                self.shaper.fonts(),
                face,
                glyphs,
            )),
        }
        if face.outline_path_fill.is_some() && !items.is_empty() {
            self.items.push(Item::Group(Group {
                items,
                clip: None,
                places: GroupPlaces::Own,
                opacity: f_office_paint::Opacity::FULL,
                mask: None,
            }));
        } else {
            self.items.extend(items);
        }
    }

    /// The items that draw `glyphs`, a run of `face` in a line of a turned frame whose axis lies
    /// `axis` above the baseline, turned onto the page by `turn` and with the frame's glyphs of
    /// the kind `kind`: each glyph of the East Asian font side stands upright
    /// ([`upright_east_asian`]), its origin where [`decisions::upright_along`] puts it from its
    /// place on the device's dots in `places`.
    fn stand_upright(
        &self,
        glyphs: GlyphRun,
        face: &Face,
        (axis, turn, kind): (Length, Turn, TurnedGlyphs),
        places: &[Length],
    ) -> Vec<Item> {
        let bold_shift = if face.standing.synthetic_bold {
            self.shaper.upright_bold_shift(face.size)
        } else {
            Length::ZERO
        };
        let fonts = self.shaper.fonts();
        let quirks = &self.context.quirks;
        let device = &self.device;
        let middle = fonts.ideograph_frame(face.font).map(|(bottom, top)| {
            face.scale(i64::from(bottom) + i64::from(top))
                .div_toward_zero(2)
        });
        let across = decisions::upright_across(quirks, device, (glyphs.size, axis, middle));
        let shift = kind.shift();
        upright_east_asian(glyphs, across, turn, |glyph, index| {
            let drawn = decisions::upright_form(quirks, fonts, (face.font, glyph.id));
            let top = fonts
                .vertical_origin_y(face.font, drawn)
                .map_or_else(|| face.win_top(), |v| face.scale(i64::from(v)));
            let place = places.get(index).copied().unwrap_or(glyph.x);
            let top = decisions::upright_along(
                quirks,
                device,
                (face.size, top, bold_shift),
                (glyph.x, place, shift),
            );
            (drawn, top)
        })
        .into_iter()
        .map(Item::Glyphs)
        .collect()
    }

    /// The places on the device's dots of the glyphs of `run`, with the moves of the font's
    /// layout tables, in a turned frame that stands East Asian glyphs upright
    /// ([`TurnedGlyphs::EastAsianUpright`]), from which [`decisions::upright_along`] puts their
    /// pens on the page's dots; none elsewhere.
    fn upright_places(&self, run: &RunBuilder) -> Vec<Length> {
        if !matches!(
            self.column.within,
            Within::TurnedFrame(_, _, TurnedGlyphs::EastAsianUpright(_))
        ) {
            return Vec::new();
        }
        (run.device_xs.iter().zip(&run.rights))
            .map(|(&x, &right)| x + right)
            .collect()
    }

    /// The span of `run`'s fills and lines: its extent, where the steps of the line's glyphs
    /// move its edges ([`RunBuilder::marked`]), or, where the target and the document's
    /// settings draw them under the spaces at the line's end
    /// ([`decisions::trailing_space_underline`]), on to the end of its last space, but no
    /// further than the right edge of the line's room (`origin.room_right`), in a table's cell
    /// too. A run of such spaces alone that starts at that edge or past it has none.
    fn marked_span(&self, run: &RunBuilder, origin: &Origin) -> Option<(Length, Length)> {
        let span = run.marked();
        if !decisions::trailing_space_underline(&self.context.quirks, self.settings.ul_trail_space)
        {
            return span;
        }
        let Some((first, last)) = run.lined_span() else {
            return span;
        };
        let end = last.min(origin.room_right);
        match span {
            Some((start, visible)) => Some((start, visible.max(end))),
            None => (self.device.snap(end) > self.device.snap(first)).then_some((first, end)),
        }
    }

    /// The horizontal span of `run`'s character border together with whether the run carries any
    /// non-trailing glyph: `run.span()` when trailing-space marking is off, or extended over
    /// trailing spaces (`run.lined_span()`) up to `origin.room_right - horiz_pad` when
    /// `w:ulTrailSpace` is active on the target ([`decisions::trailing_space_underline`]).
    fn run_border_span(
        &self,
        run: &RunBuilder,
        origin: &Origin,
        horiz_pad: Length,
    ) -> Option<((Length, Length), bool)> {
        let visible = run.span();
        if !decisions::trailing_space_underline(&self.context.quirks, self.settings.ul_trail_space)
        {
            return visible.map(|span| (span, true));
        }
        let Some((first, last)) = run.lined_span() else {
            return visible.map(|span| (span, true));
        };
        if let Some((start, vis_end)) = visible {
            // When trailing spaces stay in the same run (e.g. hairline `horiz_pad == 0`),
            // `last` is unshifted; clamp its outer right edge to `origin.room_right`.
            let end = last.min(origin.room_right - horiz_pad);
            Some(((start, vis_end.max(end)), true))
        } else {
            // Trailing spaces after the closing `Piece::BorderPad(horiz_pad)` are already
            // shifted right by `horiz_pad`, so `last` is the box's outer right edge.
            let start = first - horiz_pad;
            let end = last.min(origin.room_right) - horiz_pad;
            (self.device.snap(end) > self.device.snap(start)).then_some(((start, end), false))
        }
    }

    /// The unclamped inner `(ascent, descent)` of a non-equation character border in whole device
    /// dots at `face.line_size`: `whole_pixel_heights` (VDMX when present, else rounded win
    /// heights) plus `external_leading_pixels` above and `east_asian_pixel_room` on both sides.
    fn run_border_heights(&self, index: FaceIndex, face: &Face) -> Option<(Length, Length)> {
        let pels = u16::try_from(
            self.device
                .count(face.line_size, crate::grid::Rounding::HalfUp),
        )
        .ok()?;
        let (height, depth) = self.shaper.whole_pixel_heights(index, pels)?;
        let leading = face.external_leading_pixels(pels);
        let ea_room = face.east_asian_pixel_room(height + depth);
        Some((
            self.device.dots(height + leading + ea_room),
            self.device.dots(depth + ea_room),
        ))
    }

    /// Records `run`'s background fill and underline segments over `marked`, the span of its
    /// fills and lines ([`Self::marked_span`]), and its border over its extent into `marks`.
    fn record_run_marks(
        &self,
        run: &RunBuilder,
        marked: Option<(Length, Length)>,
        face: &Face,
        origin: &Origin,
        baseline: Length,
        marks: &mut rules::LineMarks,
    ) {
        let Some(marked) = marked else {
            return;
        };
        let band = self.run_background_band(Some(run), origin, baseline, face);
        marks.push_background(face.background_fill(), marked, band);
        if face.math.outer != crate::props::EquationOuter::FirstBorder
            && let Some(id) = face.border_spec
            && let Some(border) = self.shaper.run_border(id)
        {
            let seg = if face.math.outer.in_equation() {
                run.span().map(|span| {
                    let horiz_pad = self.device.snap(
                        crate::layout::paragraph::box_corners::math_run_border_pad(border),
                    );
                    let (top, bottom) = self
                        .math_run_ink_band(run, face, baseline)
                        .unwrap_or((baseline - face.ascent(), baseline + face.descent()));
                    rules::RunBorderSeg {
                        id,
                        border,
                        span,
                        has_visible: true,
                        top,
                        bottom,
                        horiz_pad,
                        vert_pad: Length::ZERO,
                        clamp: None,
                    }
                })
            } else {
                let pad =
                    crate::layout::paragraph::box_corners::run_border_pad(&self.device, border);
                self.run_border_span(run, origin, pad)
                    .map(|(span, has_visible)| {
                        let (ascent, descent) =
                            self.run_border_heights(run.face, face).unwrap_or_else(|| {
                                let descent = self.device.ceil(face.descent());
                                let ascent = (self.device.snap(face.line_height()) - descent)
                                    .max(Length::ZERO);
                                (ascent, descent)
                            });
                        let raised = if face.ruby_guide.is_guide() {
                            self.device.dots(
                                self.device
                                    .count(face.raised, crate::grid::Rounding::TowardZero),
                            )
                        } else {
                            self.device.shift_dots(face.raised)
                        };
                        let above = (ascent + raised + self.device.snap(face.shadow_room.above))
                            .max(Length::ZERO);
                        let below = (descent - raised + self.device.snap(face.shadow_room.below))
                            .max(Length::ZERO);
                        rules::RunBorderSeg {
                            id,
                            border,
                            span,
                            has_visible,
                            top: baseline - above,
                            bottom: baseline + below,
                            horiz_pad: pad,
                            vert_pad: pad,
                            clamp: origin.highlight_band,
                        }
                    })
            };
            if let Some(seg) = seg {
                marks.push_run_border(seg);
            } else {
                marks.break_run_border();
            }
        } else {
            marks.break_run_border();
        }
        self.record_run_underline(run, face, (marked, baseline), marks);
    }

    /// Records the underline of `run` over `span` into `marks`, or its words' underlines, or a
    /// break where its face has none.
    fn record_run_underline(
        &self,
        run: &RunBuilder,
        face: &Face,
        (span, baseline): ((Length, Length), Length),
        marks: &mut rules::LineMarks,
    ) {
        let kind = face.lines.under;
        if kind == crate::props::Underline::None {
            marks.break_underline();
            return;
        }
        let single = self.single_underline(run.face, face);
        let color = face.underline_color();
        let rise = self.device.face_rise(face);
        if kind == crate::props::Underline::Words {
            record_word_underlines(run, (color, baseline, single, rise), marks);
        } else {
            marks.push_underline(rules::UnderlineSeg {
                kind,
                color,
                span,
                baseline,
                single,
                room: self.underline_room(run.face, face),
                rise,
            });
        }
    }

    /// Emits reflection, shadow, glow, and legacy relief passes that lie behind a run's main text.
    fn emit_run_effects(
        &mut self,
        face: &Face,
        (size, turn): (Length, Option<Turn>),
        baseline: Length,
        places: &[DevicePlace],
    ) {
        let bold = (face.bold_drawing != BoldDrawing::Line).then(|| BoldOutline::of(size));
        let moved: Vec<DevicePlace>;
        let (places, size, line) = match bold {
            Some(form) => {
                moved = places.iter().map(|&place| form.place(place)).collect();
                (moved.as_slice(), form.size, form.line)
            }
            None => (places, size, Length::ZERO),
        };
        let glyphs = (self.shaper.fonts(), face, size, turn);
        if let Some(reflection) = face.reflection {
            let y = baseline - self.device.face_rise(face);
            self.items.extend(shadow_path::reflection_item(
                glyphs,
                reflection,
                (y, line),
                places,
            ));
        }
        match (face.shadow, face.glow) {
            (Some(shadow), Some(glow)) => {
                self.items.extend(shadow_path::shadow_with_glow(
                    glyphs,
                    (shadow, line),
                    glow,
                    places,
                ));
                self.items
                    .extend(shadow_path::glow_item(glyphs, (glow, line), places));
            }
            (Some(shadow), None) => {
                self.items
                    .extend(shadow_path::item(glyphs, (shadow, line), places));
            }
            (None, Some(glow)) => {
                self.items
                    .extend(shadow_path::glow_item(glyphs, (glow, line), places));
            }
            (None, None) => {}
        }
        if let Some(relief) = face.relief {
            self.emit_text_relief(glyphs, relief, places);
        }
    }

    /// Emits the two offset filled glyph-outline passes behind embossed (`w:emboss`) or
    /// imprinted (`w:imprint`) text.
    fn emit_text_relief(
        &mut self,
        glyphs: (&dyn crate::Fonts, &Face, Length, Option<Turn>),
        relief: TextRelief,
        places: &[DevicePlace],
    ) {
        let offset = crate::text::legacy_offset(glyphs.1.size);
        let two = offset * 2;
        let gray = params::LEGACY_TEXT_RELIEF_GRAY;
        let relief_gray = f_office_paint::Rgb {
            r: gray,
            g: gray,
            b: gray,
        };
        let passes = match relief {
            TextRelief::Emboss => [
                ((Length::ZERO, Length::ZERO), relief_gray),
                ((-two, -two), f_office_paint::Rgb::BLACK),
            ],
            TextRelief::Imprint => [
                ((two, two), f_office_paint::Rgb::BLACK),
                ((Length::ZERO, Length::ZERO), relief_gray),
            ],
        };
        for (shift, color) in passes {
            let commands = shadow_path::glyph_outlines(glyphs, shift, places);
            if !commands.is_empty() {
                self.items.push(Item::Path(PathItem {
                    commands,
                    color,
                    fill_rule: FillRule::NonZero,
                }));
            }
        }
    }

    /// Emits any vector path or gradient fill required by `face.text_fill` and returns
    /// `(filled, emit_glyphs)` for the run's `GlyphRun`.
    fn emit_special_text_fill(
        &mut self,
        face: &Face,
        span: (Length, Length),
        baseline: Length,
        outline_inputs: Option<&(Vec<DevicePlace>, Length, Option<Turn>)>,
    ) -> (bool, bool) {
        match face.text_fill {
            DrawnTextFill::Solid => (true, true),
            DrawnTextFill::None => {
                let has_stroke = face.outline.is_some() || face.standing.synthetic_bold;
                (false, has_stroke)
            }
            DrawnTextFill::White => {
                if let Some((places, size, turn)) = outline_inputs {
                    let commands = shadow_path::glyph_outlines(
                        (self.shaper.fonts(), face, *size, *turn),
                        (Length::ZERO, Length::ZERO),
                        places,
                    );
                    if !commands.is_empty() {
                        self.items.push(Item::Path(PathItem {
                            commands,
                            color: f_office_paint::Rgb::WHITE,
                            fill_rule: FillRule::NonZero,
                        }));
                    }
                }
                (false, face.outline.is_some())
            }
            DrawnTextFill::Translucent(opacity) => {
                if let Some((places, size, turn)) = outline_inputs {
                    let commands = shadow_path::glyph_outlines(
                        (self.shaper.fonts(), face, *size, *turn),
                        (Length::ZERO, Length::ZERO),
                        places,
                    );
                    if !commands.is_empty() {
                        let paint = decisions::translucent_paint(
                            &self.context.quirks,
                            (face.color, opacity),
                        );
                        self.items.push(paint.layered_item(Item::Path(PathItem {
                            commands,
                            color: paint.color,
                            fill_rule: FillRule::NonZero,
                        })));
                    }
                }
                (false, face.outline.is_some())
            }
            DrawnTextFill::Gradient(index) => {
                let drawn = outline_inputs.and_then(|(places, size, turn)| {
                    let gradient = self.shaper.text_gradient(index)?;
                    let commands = shadow_path::glyph_outlines(
                        (self.shaper.fonts(), face, *size, *turn),
                        (Length::ZERO, Length::ZERO),
                        places,
                    );
                    if commands.is_empty() {
                        return None;
                    }
                    let corners = (
                        Point {
                            x: span.0,
                            y: baseline - face.ascent(),
                        },
                        Point {
                            x: span.1,
                            y: baseline + face.descent(),
                        },
                    );
                    gradient.fill_path(
                        commands,
                        FillRule::EvenOdd,
                        corners,
                        &self.shaper.theme().shapes.colors,
                    )
                });
                if let Some(item) = drawn {
                    self.items.push(Item::Gradient(item));
                    (false, true)
                } else {
                    (true, true)
                }
            }
        }
    }

    /// The axis of `line` where the turned frame stands the glyphs of the East Asian font side
    /// upright ([`TurnedGlyphs::EastAsianUpright`]): half the largest win ascent less the largest
    /// win descent of its faces above its baseline. The faces of horizontal runs that stand
    /// upright do not count.
    pub(super) fn east_asian_axis(&self, line: &Line) -> Option<Length> {
        let Within::TurnedFrame(_, _, TurnedGlyphs::EastAsianUpright(_)) = self.column.within
        else {
            return None;
        };
        let faces = line.placed.iter().filter_map(|placed| match placed.piece {
            Piece::Glyph(glyph) if glyph.horizontal.is_none() => {
                self.shaper.faces().get(glyph.face)
            }
            _ => None,
        });
        let (top, bottom) = faces.fold((Length::ZERO, Length::ZERO), |(top, bottom), face| {
            let descent = face.scale(i64::from(face.metrics.descent));
            (top.max(face.win_top()), bottom.max(descent))
        });
        Some((top - bottom).div_toward_zero(2))
    }
    /// Builds one regular emphasis-mark [`Item::Glyphs`] per non-whitespace glyph in `run`
    /// for a face carrying `<w:em>` (`DrawnEmphasis`), standing East Asian marks upright with
    /// vertical forms in `EastAsianUpright` turned frames.
    fn build_emphasis_marks(
        &self,
        face: &Face,
        em: crate::text::DrawnEmphasis,
        run: &GlyphRun,
        advances: &[Length],
    ) -> Vec<Item> {
        let size = self.device.snap(em.size);
        let pels = self.device.count(em.size, crate::grid::Rounding::HalfUp);
        let (glyph_id, off_x, dy, mark_turn, top) =
            if let (Some(axis), Within::TurnedFrame(_, turn, kind)) =
                (self.east_asian_axis, self.column.within)
            {
                let upright_axis = if self.centered_middle.is_some() {
                    let descent = face.scale(i64::from(face.metrics.descent));
                    (face.win_top() - descent).div_toward_zero(2)
                } else {
                    axis
                };
                self.vertical_emphasis_geometry(em, pels, (upright_axis, turn, kind))
            } else {
                let ((x_num, x_den), (y_num, y_den)) = em.style.offsets();
                let off_x = self
                    .device
                    .dots(f_office_units::div_round(pels * x_num, x_den));
                let dy = self
                    .device
                    .dots(f_office_units::div_round(pels * y_num, y_den));
                (em.glyph, off_x, dy, None, Length::ZERO)
            };
        let text = em.ch.to_string();
        let text_end = u32::try_from(text.len()).unwrap_or(u32::MAX);
        run.glyphs
            .iter()
            .zip(advances)
            .filter(|(glyph, _)| {
                run.glyph_text(glyph)
                    .is_some_and(|slice| !slice.chars().all(char::is_whitespace))
            })
            .map(|(glyph, &adv)| {
                let x = glyph.x + self.device.snap(adv.div_toward_zero(2)) - off_x + top;
                let y = glyph.y + dy;
                Item::Glyphs(GlyphRun {
                    font: em.font,
                    size,
                    color: face.color,
                    text: text.clone(),
                    glyphs: vec![PaintGlyph {
                        id: glyph_id,
                        x,
                        y,
                        text_start: 0,
                        text_end,
                    }],
                    outline: None,
                    filled: true,
                    effect: false,
                    turn: mark_turn,
                })
            })
            .collect()
    }

    /// Resolves `(glyph_id, along_offset, across_offset, turn, vertical_origin)` for an emphasis
    /// mark in an `EastAsianUpright` turned frame (`tbRl` sections and `eaVert` textboxes).
    ///
    /// Placement derives directly from the mark font's `OS/2` Windows metrics (`win_top`,
    /// `win_desc`), the line's upright column edge (`across`), the horizontal ink-center offset,
    /// and the `1 / EMPHASIS_LINE_ROOM_PARTS` (`1/4`) emphasis-room share:
    /// - Upright East Asian marks (`@Font` vertical form) also receive the unrounded `win_desc`
    ///   across-line shift and `upright_along` vertical origin from `win_top`.
    /// - `Batang` and `MingLiU` (no `vert` form) sit at `across - win_top` before the upright
    ///   `+win_desc` shift (`MingLiU` `U+3002`), with along-line offset `horiz_off_x - win_desc`
    ///   (`Batang`) and `win_top - win_desc` (`MingLiU`).
    /// - `MS Mincho` and `SimSun` (`vert` form) keep their horizontal along-line ink center and
    ///   sit at `-(1/4 + win_desc)` (right of column) and `+(3/4 + win_desc)` (left of column).
    fn vertical_emphasis_geometry(
        &self,
        em: crate::text::DrawnEmphasis,
        pels: i64,
        (axis, turn, kind): (Length, Turn, TurnedGlyphs),
    ) -> (u32, Length, Length, Option<Turn>, Length) {
        use crate::text::EmphasisStyle;
        let upright = CharacterClass::EastAsianFont.contains(em.ch);
        let across =
            decisions::upright_across(&self.context.quirks, &self.device, (em.size, axis, None));
        let ((hx_num, hx_den), _) = em.style.offsets();
        let horiz_off_x = self
            .device
            .dots(f_office_units::div_round(pels * hx_num, hx_den));
        let room_parts = params::EMPHASIS_LINE_ROOM_PARTS;
        let off_x = match em.style {
            EmphasisStyle::SimSunBelow | EmphasisStyle::MsMinchoAbove => horiz_off_x,
            EmphasisStyle::BatangAbove => horiz_off_x - self.device.snap(em.win_desc),
            EmphasisStyle::MingLiuAbove => self.device.snap(em.win_top - em.win_desc),
        };
        let dy = match (em.style, upright) {
            (EmphasisStyle::SimSunBelow, _) => {
                let left_room = self.device.dots(f_office_units::div_round(
                    pels * (room_parts - 1),
                    room_parts,
                ));
                across + left_room + em.win_desc
            }
            (EmphasisStyle::MsMinchoAbove, _) => {
                let right_room = self
                    .device
                    .dots(f_office_units::div_round(pels, room_parts));
                across - right_room - em.win_desc
            }
            (EmphasisStyle::BatangAbove, _) | (EmphasisStyle::MingLiuAbove, false) => {
                across - self.device.snap(em.win_top)
            }
            (EmphasisStyle::MingLiuAbove, true) => {
                across - self.device.snap(em.win_top) + em.win_desc
            }
        };
        if !upright {
            return (em.glyph, off_x, dy, None, Length::ZERO);
        }
        let drawn = decisions::upright_form(
            &self.context.quirks,
            self.shaper.fonts(),
            (em.font, em.glyph),
        );
        let top = decisions::upright_along(
            &self.context.quirks,
            &self.device,
            (em.size, em.win_top, Length::ZERO),
            (Length::ZERO, Length::ZERO, kind.shift()),
        );
        (drawn, off_x, dy, Some(stood_turn(None, turn)), top)
    }
}

/// Shifts a run's main glyphs by `(-d, -d)` for `w:emboss` or `(+d, +d)` for `w:imprint`.
fn apply_relief_shift(glyphs: &mut GlyphRun, face: &Face) {
    let Some(relief) = face.relief else {
        return;
    };
    let offset = crate::text::legacy_offset(face.size);
    let delta = match relief {
        TextRelief::Emboss => -offset,
        TextRelief::Imprint => offset,
    };
    for glyph in &mut glyphs.glyphs {
        glyph.x += delta;
        glyph.y += delta;
    }
}

/// The runs that draw `run` in a turned frame whose lines run down the page, turned onto it by
/// `turn`, with each row of
/// its glyphs of the East Asian font side in a run of its own that stands upright on the page
/// ([`TurnedGlyphs::EastAsianUpright`]): each of those glyphs is turned back and drawn as the
/// glyph that `stand(glyph, index)` gives for the glyph and its index in `run`
/// ([`decisions::upright_form`]), with its origin the length that `stand` gives past its place
/// along the line ([`decisions::upright_along`]), and centred across the line on its axis, so
/// that its side toward the descent lies `across` from the baseline
/// ([`decisions::upright_across`]).
fn upright_east_asian(
    run: GlyphRun,
    across: Length,
    turn: Turn,
    stand: impl Fn(&PaintGlyph, usize) -> (u32, Length),
) -> Vec<GlyphRun> {
    let upright = |glyph: &PaintGlyph| {
        run.glyph_text(glyph)
            .and_then(|text| text.chars().next())
            .is_some_and(|ch| CharacterClass::EastAsianFont.contains(ch))
    };
    if !run.glyphs.iter().any(upright) {
        return vec![run];
    }
    // The upright glyph's origin lies `top_of(glyph)` along the line from the glyph's origin, and
    // its left edge `across` below the baseline, which in a line that runs down the page lies
    // down the frame.
    let stood = Some(stood_turn(run.turn, turn));
    let template = GlyphRun {
        text: String::new(),
        glyphs: Vec::new(),
        ..run.clone()
    };
    let mut first = 0;
    run.glyphs
        .chunk_by(|a, b| upright(a) == upright(b))
        .map(|row| {
            let row_first = first;
            first += row.len();
            let start = row.iter().map(|g| g.text_start).min().unwrap_or(0);
            let end = row.iter().map(|g| g.text_end).max().unwrap_or(start);
            let text = usize::try_from(start)
                .ok()
                .zip(usize::try_from(end).ok())
                .and_then(|(start, end)| run.text.get(start..end))
                .unwrap_or_default()
                .to_owned();
            let stands = row.first().is_some_and(upright);
            let glyphs = row
                .iter()
                .enumerate()
                .map(|(index, glyph)| {
                    let (id, top) = if stands {
                        stand(glyph, row_first + index)
                    } else {
                        (glyph.id, Length::ZERO)
                    };
                    PaintGlyph {
                        id,
                        x: glyph.x + top,
                        y: glyph.y + if stands { across } else { Length::ZERO },
                        text_start: glyph.text_start - start,
                        text_end: glyph.text_end - start,
                    }
                })
                .collect();
            GlyphRun {
                text,
                glyphs,
                turn: if stands { stood } else { run.turn },
                ..template.clone()
            }
        })
        .collect()
}

/// The turn of a glyph of a run turned by `own` in a frame turned onto the page by `turn`, that
/// stands upright on the page: turned back by `turn`'s inverse, which for a quarter turn is its
/// transpose.
fn stood_turn(own: Option<Turn>, turn: Turn) -> Turn {
    let back = Turn {
        xx: turn.xx,
        yx: turn.xy,
        xy: turn.yx,
        yy: turn.yy,
    };
    own.map_or(back, |own| after(back, own))
}

/// The run that draws `run`, a horizontal run of a vertical line in a frame turned onto the page
/// by `turn`, upright on the page as one block: each glyph turned back, with its baseline at
/// `along` on the line, and across the line from the run's left side, which lies `across` from
/// the baseline toward the descent ([`decisions::horizontal_across`]), at its place's distance
/// `places` from it.
fn stand_horizontal(
    run: GlyphRun,
    places: &[HorizontalPlace],
    (along, across): (Length, Length),
    turn: Turn,
) -> GlyphRun {
    let glyphs = run
        .glyphs
        .iter()
        .zip(places)
        .map(|(glyph, place)| PaintGlyph {
            x: along,
            y: glyph.y + across - place.from_left,
            ..glyph.clone()
        })
        .collect();
    GlyphRun {
        glyphs,
        turn: Some(stood_turn(run.turn, turn)),
        ..run
    }
}

/// The pieces that can lie between two drawn glyphs, from the weakest to the strongest: the
/// strongest names the step, and of two tabs the later one, which places the glyph. An aligned
/// tab is as strong as a tab.
const GAP_ORDER: &[Step] = &[Step::Space, Step::Stretched, Step::Object, Step::Tab];

/// The left and right edge on the page of each piece of `line`, in the order of drawing: its
/// left edge is the drawn place of its glyph that `drawn` gives by the piece's index, or else
/// its exact place in `exact`. A piece reaches to the next piece's left edge, and the last
/// piece to its exact right edge.
fn piece_edges(
    line: &Line,
    exact: &[(Length, Length)],
    drawn: Vec<(usize, Length)>,
) -> Vec<(Length, Length)> {
    let mut lefts: Vec<Length> = exact.iter().map(|&(x, _)| x).collect();
    for (index, x) in drawn {
        if let Some(left) = lefts.get_mut(index) {
            *left = x;
        }
    }
    let last = line
        .placed
        .last()
        .zip(exact.last())
        .map(|(placed, &(x, stretch))| x + placed.advance + stretch);
    lefts
        .iter()
        .enumerate()
        .map(|(index, &left)| {
            let right = lefts.get(index + 1).copied().or(last).unwrap_or(left);
            (left, right.max(left))
        })
        .collect()
}

/// The edges of the box of a link over each piece of `line`, in the order of drawing, where the
/// target's PDF writer widens a link's box past the layout places of its characters: from the
/// piece's exact place in `exact` less `pad` to the end of its advance and stretch there and
/// `pad` more.
fn piece_link_edges(line: &Line, exact: &[(Length, Length)], pad: Length) -> Vec<(Length, Length)> {
    (line.placed.iter())
        .zip(exact)
        .map(|(placed, &(x, stretch))| (x - pad, x + placed.advance + stretch + pad))
        .collect()
}

/// What lies before each glyph that a line draws, and what the line records of the glyph, in
/// the order of drawing.
#[derive(Clone, Debug, Default)]
pub(in crate::layout) struct DrawnSteps {
    /// One step for each drawn glyph.
    pub(in crate::layout) steps: Vec<Step>,
    /// The character spacing, place and spaces before of each drawn glyph.
    pub(in crate::layout) glyphs: Vec<crate::layout::DrawnGlyph>,
    /// The exact left and right edge on the page of each piece of the line, in the order of
    /// drawing.
    pub(in crate::layout) edges: Vec<(Length, Length)>,
    /// The left and right edge of the box of a link over each piece of the line, in the order
    /// of drawing; empty where they are the piece's edges in `edges`.
    pub(in crate::layout) link_edges: Vec<(Length, Length)>,
    /// For each piece in the order of drawing, its index in the line's own order; empty when
    /// the two orders are the same.
    pub(in crate::layout) order: Vec<usize>,
}

/// What lies before each glyph that a line draws, gathered while the line is drawn.
#[derive(Clone, Debug, Default)]
struct Steps {
    /// One step and one record for each drawn glyph so far.
    drawn: DrawnSteps,
    /// The spaces placed since the last drawn glyph.
    spaces: u32,
    /// Where the device's steps started again since the last drawn glyph.
    started: crate::layout::StepsStart,
    /// Why the writer started its first text object since the last drawn glyph, if it did.
    object_start: Option<crate::grid::ObjectStart>,
    /// The strongest piece since the last drawn glyph: a tab, then an inline object, then a
    /// space that stretches, then another space.
    gap: Option<Step>,
    /// Whether the last drawn glyph was part of a list label, or `None` before the first.
    previous: Option<bool>,
}

impl Steps {
    /// Adds a placed piece that comes before the next drawn glyph. A space stretches or shrinks
    /// when `stretches` holds.
    fn piece(&mut self, placed: &Placed, stretches: bool) {
        let piece = placed.piece;
        let step = match piece {
            Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..) => match placed.tab {
                Some(TabKind::Center | TabKind::Right | TabKind::Decimal) => Step::AlignedTab,
                Some(TabKind::Left) | None => Step::Tab,
            },
            Piece::Object { .. } => Step::Object,
            Piece::Glyph(glyph) if glyph.ch.is_whitespace() => {
                self.spaces += 1;
                if stretches
                    && (crate::lines::stretches(&piece) || crate::lines::shrinks_space(&piece))
                {
                    Step::Stretched
                } else {
                    Step::Space
                }
            }
            _ => return,
        };
        let rank = |step: Step| {
            let step = if step == Step::AlignedTab {
                Step::Tab
            } else {
                step
            };
            GAP_ORDER.iter().position(|s| *s == step)
        };
        let tab = rank(step) == rank(Step::Tab);
        if self.gap.is_none_or(|gap| tab || rank(step) > rank(gap)) {
            self.gap = Some(step);
        }
    }

    /// Says that the writer started a text object at `glyph` for the `reason` that its text
    /// objects give, where `glyph_run` says that the glyph starts a run of the line's glyphs. A
    /// start for a run is a text buffer's when the glyph starts one, else the line's glyph
    /// run's, else the document run's when the glyph starts one, else a text piece's. Only the
    /// first since the last drawn glyph counts.
    fn object_started(
        &mut self,
        reason: Option<crate::grid::ObjectStart>,
        glyph_run: bool,
        glyph: &crate::text::Glyph,
    ) {
        use crate::grid::ObjectStart;
        let reason = match reason {
            Some(ObjectStart::Run) if glyph.place.starts_buffer => Some(ObjectStart::Buffer),
            Some(ObjectStart::Run) if glyph_run => Some(ObjectStart::GlyphRun),
            Some(ObjectStart::Run) if !glyph.starts_run => Some(ObjectStart::Piece),
            reason => reason,
        };
        self.object_start = self.object_start.or(reason);
    }

    /// Says that the device's steps placed a glyph, a space when `space` holds, and whether it
    /// `started` the steps again.
    fn placed(&mut self, started: bool, space: bool) {
        if started {
            self.started = if space {
                crate::layout::StepsStart::Space(self.spaces)
            } else {
                crate::layout::StepsStart::Glyph
            };
        }
    }

    /// Adds a character of a tab's leader that the line draws from the place `x` on the leader's
    /// grid at the place `place`. It takes none of the spaces, the restart or the tab that the
    /// line records for the glyph after the tab.
    fn leader(&mut self, x: Length, place: Length) {
        self.drawn.steps.push(Step::Leader);
        self.drawn.glyphs.push(crate::layout::DrawnGlyph {
            spacing: Length::ZERO,
            x,
            place,
            spaces: 0,
            started: crate::layout::StepsStart::Stepped,
            checked: None,
            object_start: None,
            start_place: None,
        });
    }

    /// How the device draws the line's last visible glyph, from `trailing`, its piece's index
    /// and trailing-end rule ([`Layout::trailing_space`]), when `glyph`, the piece `index`, is
    /// that glyph: by the trailing space, when it comes right after a glyph or stretched spaces;
    /// or by the line's right edge dot, on a justified East Asian line without stretched spaces.
    fn trailing(
        &self,
        glyph: &crate::text::Glyph,
        index: usize,
        trailing: Option<(usize, TrailingEnd)>,
    ) -> Option<LastGlyph> {
        let (_, end) = trailing.filter(|&(at, _)| at == index)?;
        match (end, self.next_step(glyph)) {
            (TrailingEnd::Space(space), Step::Glyph) => Some(LastGlyph::AfterGlyph(space)),
            (TrailingEnd::Space(space), Step::Stretched) => Some(LastGlyph::AfterStretched(space)),
            (TrailingEnd::EastAsianEnd(end_dot), Step::Glyph) => {
                Some(LastGlyph::EastAsianEnd(end_dot))
            }
            _ => None,
        }
    }

    /// What lies before `glyph`, a drawn glyph that does not show only white space, if it
    /// comes next.
    fn next_step(&self, glyph: &crate::text::Glyph) -> Step {
        match (self.previous, self.gap) {
            (None, _) if glyph.label => Step::Label,
            (None, Some(tab @ (Step::Tab | Step::AlignedTab))) => tab,
            (None, _) => Step::Start,
            (Some(true), _) if !glyph.label => Step::AfterLabel,
            (Some(_), gap) => gap.unwrap_or(Step::Glyph),
        }
    }

    /// Adds a glyph that the line draws from the unrounded place `x` at the place `place` that
    /// its steps give it, with what their edge check found at it and the place that they
    /// rounded to its dot when they started again at it, unless it shows only white space. The first glyph after a tab that starts the line takes the tab's step, since the
    /// tab's stop places it.
    fn glyph(
        &mut self,
        glyph: &crate::text::Glyph,
        (x, place): (Length, Length),
        (checked, start_place): (Option<crate::grid::EdgeCheck>, Option<Length>),
    ) {
        if glyph.ch.is_whitespace() {
            return;
        }
        let step = self.next_step(glyph);
        self.gap = None;
        self.drawn.steps.push(step);
        self.drawn.glyphs.push(crate::layout::DrawnGlyph {
            spacing: glyph.spacing,
            x,
            place,
            spaces: std::mem::take(&mut self.spaces),
            started: std::mem::take(&mut self.started),
            object_start: self.object_start.take(),
            checked,
            start_place,
        });
        self.previous = Some(glyph.label);
    }
}

/// A glyph that a run has drawn: its exact x, the x where it is drawn, its advance, and the
/// character spacing of its text object in steps of the drawn em (`PDF_ADVANCE_STEPS`), which
/// the object's second glyph sets.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct Drawn {
    pub(in crate::layout) exact: Length,
    pub(in crate::layout) at: Length,
    pub(in crate::layout) advance: Length,
    pub(in crate::layout) spacing: Option<i64>,
}

/// How a glyph at the exact `x` with `advance` is drawn after the glyph `previous` of its run,
/// at the nominal `size`. The first glyph of a run keeps its exact place.
///
/// Word's PDFs write each advance as the font's width in thousandths of an em plus a
/// correction. At a size on the device grid the correction has one decimal, so the advance
/// rounds to 1/10,000 em, and kerning and the extra space of justified lines are added as they
/// are. A size off the grid is drawn at the size rounded to the grid. There each step counts
/// the glyph's advance and the kerning or character spacing after it, at the drawn size and
/// rounded to 1/10,000 em, less the glyph's width; the first glyph's gives the text object its
/// character spacing (`Tc`). Each step is the glyph's width, the spacing, and a correction in
/// whole thousandths: the spacing less the glyph's own count, rounded half away from zero. The
/// rounding of one step does not carry to the next, so the glyphs drift from their exact
/// places along the object.
pub(in crate::layout) fn drawn_x(
    device: &Device,
    previous: Option<Drawn>,
    (x, advance): (Length, Length),
    (size, units_per_em): (Length, i64),
) -> Drawn {
    let drawn = device.snap(size);
    let steps = params::PDF_ADVANCE_STEPS;
    let per_step = steps / THOUSANDTHS;
    // The advance in font units, which the advance at the nominal size, rounded to a unit of
    // length, still gives exactly, so that the rounding to steps sees the font's own number.
    // The counts in font units and in steps of the em multiply the lengths in half-EMUs.
    let em = units_per_em.max(1);
    let units =
        |advance: Length| f_office_units::div_round(advance.units() * em, size.units().max(1));
    let width =
        |advance: Length| f_office_units::div_round(units(advance) * THOUSANDTHS, em) * per_step;
    let at = |at, spacing| Drawn {
        exact: x,
        at,
        advance,
        spacing,
    };
    // quirk: GridAdvances::RoundToPdfSteps (src/quirks.rs)
    let Some(p) = previous else {
        return at(x, None);
    };
    let kern = x - p.exact - p.advance;
    if drawn == size {
        let tenths = f_office_units::div_round(p.advance.units() * steps, size.units());
        return at(p.at + (size * tenths).div_round(steps) + kern, None);
    }
    // The distance to this glyph at the drawn size, the advance and the kerning or spacing
    // after it, in steps of the drawn em, less the width in steps. The first glyph's sets the
    // object's character spacing.
    let excess = f_office_units::div_round(
        (units(p.advance) * size.units() + kern.units() * em) * steps,
        em * drawn.units().max(1),
    ) - width(p.advance);
    let spacing = p.spacing.unwrap_or(excess);
    let ideal = spacing - excess;
    let correction = ideal.signum() * f_office_units::div_round(ideal.abs(), per_step) * per_step;
    let step = width(p.advance) + spacing - correction;
    at(p.at + (drawn * step).div_round(steps), Some(spacing))
}

/// Role of a glyph in a footnote or endnote reference mark, own mark, or `FORMDROPDOWN` entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MarkRole {
    #[default]
    None,
    /// First glyph of an auto-numbered footnote or endnote reference (`Piece::Note`,
    /// `Piece::Endnote`).
    NoteRefStart,
    /// Later glyph of an auto-numbered footnote or endnote reference or any glyph of a footnote
    /// or endnote's own mark (`Piece::NoteMarkEnd`, `Piece::EndnoteMarkEnd`).
    NoteMarkGlyph,
    /// First glyph of a `FORMDROPDOWN` form field's entry (`Piece::DropDownEnd`).
    DropDownStart,
    /// Later glyph of a `FORMDROPDOWN` form field's entry (`Piece::DropDownEnd`).
    DropDownGlyph,
}

/// Assigns `first_role` to the first of `count` glyphs ending at `end`, and `rest_role` to any
/// remaining glyphs in that span.
#[derive(Clone, Copy)]
enum OuterMarkKind {
    Bg(crate::props::ShadingFill),
    Border(
        crate::text::RunBorderIndex,
        crate::props::Border,
        Option<crate::props::ShadingFill>,
    ),
}

struct OuterEquationMark {
    kind: OuterMarkKind,
    start: Length,
    end: Length,
    seen_following: bool,
}

impl OuterEquationMark {
    fn extend(&mut self, start: Length, end: Length) {
        self.start = self.start.min(start);
        self.end = self.end.max(end);
    }
}

fn assign_mark_roles(
    line: &Line,
    roles: &mut [MarkRole],
    end: usize,
    count: u16,
    (first_role, rest_role): (MarkRole, MarkRole),
) {
    if count == 0 {
        return;
    }
    let Some(first) = end.checked_sub(usize::from(count)) else {
        return;
    };
    if !matches!(
        line.placed.get(first),
        Some(Placed {
            piece: Piece::Glyph(_),
            ..
        })
    ) {
        return;
    }
    for (offset, role) in roles.get_mut(first..end).into_iter().flatten().enumerate() {
        *role = if offset == 0 { first_role } else { rest_role };
    }
}

/// For each piece of `line`, its role in a footnote or endnote mark or `FORMDROPDOWN` entry.
fn note_mark_starts(line: &Line) -> Vec<MarkRole> {
    let mut roles = vec![MarkRole::None; line.placed.len()];
    for (index, placed) in line.placed.iter().enumerate() {
        match placed.piece {
            Piece::Note(_, count) | Piece::Endnote(count) => {
                assign_mark_roles(
                    line,
                    &mut roles,
                    index,
                    count,
                    (MarkRole::NoteRefStart, MarkRole::NoteMarkGlyph),
                );
            }
            Piece::NoteMarkEnd(count) | Piece::EndnoteMarkEnd(count) => {
                assign_mark_roles(
                    line,
                    &mut roles,
                    index,
                    count,
                    (MarkRole::NoteMarkGlyph, MarkRole::NoteMarkGlyph),
                );
            }
            Piece::DropDownEnd(count) => {
                assign_mark_roles(
                    line,
                    &mut roles,
                    index,
                    count,
                    (MarkRole::DropDownStart, MarkRole::DropDownGlyph),
                );
            }
            _ => {}
        }
    }
    roles
}

/// The characters of the parts of a ligature that wait for the ligature's glyph. A part of a
/// ligature draws nothing, and its character joins the ligature's text. In right-to-left text
/// the line draws the ligature after its parts, so their characters wait for it.
#[derive(Default)]
struct LigatureParts(Vec<char>);

impl LigatureParts {
    /// Takes `glyph` when it is a part of a ligature: in right-to-left text, as `right_to_left`
    /// says, its character waits for the ligature; else it joins the text of the last glyph of
    /// `run`. Whether it took the glyph; a part with no glyph drawn before it in left-to-right
    /// text is drawn as a glyph.
    fn take(
        &mut self,
        glyph: &crate::text::Glyph,
        right_to_left: bool,
        run: Option<&mut RunBuilder>,
    ) -> bool {
        if !glyph.part {
            return false;
        }
        if right_to_left {
            self.0.push(glyph.ch);
            return true;
        }
        run.map(|builder| builder.join(glyph.ch)).is_some()
    }

    /// Peeks the visual-leftmost (reading-order last) waiting character of a right-to-left
    /// ligature, if any.
    fn peek_first(&self) -> Option<char> {
        self.0.first().copied()
    }

    /// Removes and returns the visual-leftmost (reading-order last) waiting character of a
    /// right-to-left ligature when a leading space carries it.
    fn take_first(&mut self) -> Option<char> {
        (!self.0.is_empty()).then(|| self.0.remove(0))
    }

    /// Joins the waiting characters to the text of the glyph that `builder` drew last, the
    /// ligature, after its own character, in the order of the text: the reverse of the order
    /// in which the line drew them.
    fn join_to(&mut self, builder: &mut RunBuilder) {
        for ch in self.0.drain(..).rev() {
            builder.join(ch);
        }
    }
}

/// Pushes `Underline::Words` word segments from `run` into `marks`, inserting breaks for leading,
/// inter-word, and trailing spaces while allowing adjacent runs without intervening spaces to
/// merge into one word underline.
fn record_word_underlines(
    run: &RunBuilder,
    (color, baseline, single, rise): (
        f_office_paint::Rgb,
        Length,
        crate::layout::decisions::SingleUnderline,
        Length,
    ),
    marks: &mut rules::LineMarks,
) {
    if run.words.is_empty() {
        marks.break_underline();
        return;
    }
    if run.starts_with_space {
        marks.break_underline();
    }
    for (index, span) in run.word_spans().into_iter().enumerate() {
        if index > 0 {
            marks.break_underline();
        }
        // An underline of words is one single line, which has no box.
        marks.push_underline(rules::UnderlineSeg {
            kind: crate::props::Underline::Words,
            color,
            span,
            baseline,
            single,
            room: None,
            rise,
        });
    }
    if run.ends_with_space {
        marks.break_underline();
    }
}

struct RunBuilder {
    face: FaceIndex,
    text: String,
    glyphs: Vec<PaintGlyph>,
    /// For each glyph, its place on the device: where it lies when it is pushed, before the
    /// PDF writer moves it to its own place once its text object ends ([`Self::redraw_last`]).
    device_xs: Vec<Length>,
    /// For each glyph, how far the font's layout tables move it to the right of its place in
    /// the line. [`Self::finish`] adds the moves, after the writer's places are final.
    rights: Vec<Length>,
    /// The start of the first and the end of the last of its glyphs that do not trail the
    /// line's last visible one, if it has any.
    extent: Option<(Length, Length)>,
    /// The start of the first and the end of the last of all its glyphs, those that trail the
    /// line's last visible one too, if it has any.
    lined: Option<(Length, Length)>,
    /// The span of each word of those glyphs: of each row of glyphs without white space.
    words: Vec<(Length, Length)>,
    /// Whether the last glyph was part of a word, so that the next one joins it.
    in_word: bool,
    /// Whether the first non-trailing glyph in the run was white space.
    starts_with_space: bool,
    /// Whether the last non-trailing glyph in the run was white space.
    ends_with_space: bool,
    /// For each glyph, its layout advance width (used to center East Asian emphasis marks).
    advances: Vec<Length>,
    /// For each glyph, the index of its piece in the line, or none for a glyph of a tab's
    /// leader.
    pieces: Vec<Option<usize>>,
    /// For each glyph of a horizontal run that stands upright, its place across the line; empty
    /// for a run of other glyphs.
    horizontal: Vec<HorizontalPlace>,
    /// The left and the right edge of its fill and lines where they lie inside a split
    /// cluster, in place of the edges of its extent.
    split: (Option<SplitEdge>, Option<SplitEdge>),
    /// Where the steps of the line's glyphs move the edges of its fill and lines off its
    /// extent: the end of the line's lead, before which they do not start, and the end of the
    /// cell of its last glyph, at the line's next glyph or past it, at which they end, in place
    /// of the end of its last glyph.
    step_edges: (Option<Length>, Option<Length>),
    /// Whether each glyph of the line's pieces that it wrote shows the label of its
    /// paragraph's list level; none before the first.
    labels: Option<bool>,
    /// The runs of its paragraph whose characters the glyphs of the line's pieces that it
    /// wrote show; none before the first glyph of a run.
    runs: Option<RunRange>,
    /// Its glyphs by the language of their text, each language an item of its own once it is
    /// drawn.
    languages: LanguageParts,
}

impl RunBuilder {
    fn new(face: FaceIndex) -> Self {
        Self {
            labels: None,
            runs: None,
            languages: LanguageParts::default(),
            face,
            text: String::new(),
            glyphs: Vec::new(),
            device_xs: Vec::new(),
            rights: Vec::new(),
            extent: None,
            lined: None,
            words: Vec::new(),
            in_word: false,
            starts_with_space: false,
            ends_with_space: false,
            advances: Vec::new(),
            pieces: Vec::new(),
            horizontal: Vec::new(),
            split: (None, None),
            step_edges: (None, None),
        }
    }

    /// Notes whether the next glyph of the line's pieces that it writes shows the label of its
    /// paragraph's list level (`label`).
    const fn note_label(&mut self, label: bool) {
        self.labels = Some(label && !matches!(self.labels, Some(false)));
    }

    /// Whether it wrote glyphs of the line's pieces and each of them shows the label of its
    /// paragraph's list level.
    const fn shows_label_alone(&self) -> bool {
        matches!(self.labels, Some(true))
    }

    /// Notes that the next glyph of the line's pieces that it writes shows a character of the
    /// run `run` of its paragraph, when it shows one of a run and not of the list label.
    fn note_run(&mut self, run: Option<u32>) {
        if let Some(run) = run {
            self.runs = Some(self.runs.map_or(RunRange::one(run), |runs| runs.with(run)));
            self.languages.note_run(run);
        }
    }

    /// Notes that what it writes next for a glyph of the line's pieces, the glyph and the
    /// spaces and marks that the writer puts before it, has the language `language`, when it
    /// has one.
    fn note_language(&mut self, language: Option<LanguageId>) {
        self.languages.note_language(self.glyphs.len(), language);
    }

    /// Whether an edge of its fill and lines lies inside a split cluster whose width on the
    /// device is not known yet.
    const fn waits(&self) -> bool {
        matches!(
            self.split,
            (Some(SplitEdge::After(_)), _) | (_, Some(SplitEdge::After(_)))
        )
    }

    /// Whether the run takes `glyph`: a glyph of its face, which continues its horizontal run
    /// that stands upright where it holds one, else of no such run.
    fn takes(&self, glyph: &crate::text::Glyph) -> bool {
        self.face == glyph.face
            && match glyph.horizontal_part() {
                None => self.horizontal.is_empty(),
                Some(HorizontalPart::Starts) => false,
                Some(HorizontalPart::Continues) => !self.horizontal.is_empty(),
            }
    }

    /// The span of the run's border: its extent, with its edges inside split clusters, when it
    /// has some width.
    fn span(&self) -> Option<(Length, Length)> {
        let (start, end) = self.extent?;
        let (start, end) = (
            SplitEdge::or(self.split.0, start),
            SplitEdge::or(self.split.1, end),
        );
        (end > start).then_some((start, end))
    }

    /// The span of the run's fill and lines: its extent, with its edges where the steps of the
    /// line's glyphs move them and inside split clusters, when it has some width.
    fn marked(&self) -> Option<(Length, Length)> {
        let (start, end) = self.extent?;
        let (start, end) = (
            SplitEdge::or(self.split.0, self.stepped_start(start)),
            SplitEdge::or(self.split.1, self.stepped_end(end)),
        );
        (end > start).then_some((start, end))
    }

    /// The span of the fill and lines of all its glyphs, those that trail the line's last
    /// visible one too, with its edges where the steps of the line's glyphs move them and
    /// inside split clusters where they end its extent, when it has some width.
    fn lined_span(&self) -> Option<(Length, Length)> {
        let (start, end) = self.lined?;
        let start = SplitEdge::or(self.split.0, self.stepped_start(start));
        let end = match self.extent {
            Some((_, last)) if last >= end => SplitEdge::or(self.split.1, self.stepped_end(end)),
            _ => end,
        };
        (end > start).then_some((start, end))
    }

    /// The span of each of its words, where the first starts and the last ends at the run's
    /// edges where the steps of the line's glyphs move them and inside split clusters; the last
    /// word of a run that ends with white space ends at its own last glyph.
    fn word_spans(&self) -> Vec<(Length, Length)> {
        let last = self.words.len().saturating_sub(1);
        let edges = |(index, &(start, end)): (usize, &(Length, Length))| {
            let start = if index == 0 {
                SplitEdge::or(self.split.0, self.stepped_start(start))
            } else {
                start
            };
            let end = if index != last {
                end
            } else if self.ends_with_space {
                SplitEdge::or(self.split.1, end)
            } else {
                SplitEdge::or(self.split.1, self.stepped_end(end))
            };
            (start, end)
        };
        self.words.iter().enumerate().map(edges).collect()
    }

    /// Where the run's fill and lines start that would start at `start`: no earlier than the
    /// end of the line's lead, where the steps of the line's glyphs give one.
    fn stepped_start(&self, start: Length) -> Length {
        self.step_edges.0.map_or(start, |from| start.max(from))
    }

    /// Where the run's fill and lines end that would end at `end`: at the end of the cell of its
    /// last glyph, where the steps of the line's glyphs give one.
    fn stepped_end(&self, end: Length) -> Length {
        self.step_edges.1.unwrap_or(end)
    }

    /// The index of the line's piece of its last glyph that has one.
    fn last_piece(&self) -> Option<usize> {
        self.pieces.iter().rev().find_map(|&piece| piece)
    }

    /// Adds the glyph `id` of the character `ch` at `x`, of the line's piece `piece` (none for a
    /// glyph of a tab's leader), which trails the line's last visible glyph when `trailing`.
    fn push(
        &mut self,
        (ch, id, piece): (char, u32, Option<usize>),
        x: Length,
        placed: &Placed,
        trailing: bool,
    ) {
        self.push_with_text(
            (ch, run_text_char(ch, placed), id, piece),
            x,
            placed,
            trailing,
        );
    }

    /// Like [`Self::push`], with an explicit PDF text character `text_ch` independent of the
    /// layout character `ch` used to widen word and fill spans.
    fn push_with_text(
        &mut self,
        (ch, text_ch, id, piece): (char, char, u32, Option<usize>),
        x: Length,
        placed: &Placed,
        trailing: bool,
    ) {
        self.pieces.push(piece);
        self.advances.push(placed.advance);
        self.device_xs.push(x);
        let text_start = u32::try_from(self.text.len()).unwrap_or(u32::MAX);
        self.text.push(text_ch);
        let text_end = u32::try_from(self.text.len()).unwrap_or(u32::MAX);
        self.glyphs.push(PaintGlyph {
            id,
            x,
            y: Length::ZERO,
            text_start,
            text_end,
        });
        self.rights.push(Length::ZERO);
        self.widen(ch, (x, x + placed.advance), trailing);
    }

    /// Widens the run's extent and its words by a glyph of the character `ch` that covers
    /// `place`, from its start to its end, unless it trails the line's last visible glyph
    /// (`trailing`), and the span of all its glyphs in any case.
    fn widen(&mut self, ch: char, (x, end): (Length, Length), trailing: bool) {
        self.lined = Some(
            self.lined
                .map_or((x, end), |(first, last)| (first.min(x), last.max(end))),
        );
        if !trailing {
            if self.extent.is_none() {
                self.starts_with_space = ch.is_whitespace();
            }
            self.ends_with_space = ch.is_whitespace();
            self.extent = Some(
                self.extent
                    .map_or((x, end), |(first, last)| (first.min(x), last.max(end))),
            );
            match self.words.last_mut() {
                _ if ch.is_whitespace() => {}
                Some((first, last)) if self.in_word => {
                    *first = (*first).min(x);
                    *last = (*last).max(end);
                }
                _ => self.words.push((x, end)),
            }
        }
        self.in_word = !ch.is_whitespace();
    }

    /// Moves the last glyphs to `xs`, one for each.
    fn redraw_last(&mut self, xs: &[Length]) {
        let start = self.glyphs.len().saturating_sub(xs.len());
        for (glyph, &x) in self.glyphs.iter_mut().skip(start).zip(xs) {
            glyph.x = x;
        }
    }

    /// Moves the last glyph from its place in the line by the offset that the font's layout
    /// tables give it, to the right and up. Until [`Self::finish`] a glyph's `y` holds only
    /// the move up, and `rights` holds the move to the right: the end of a text object can
    /// still move the glyph's `x` to where the writer draws it ([`Self::redraw_last`]).
    fn shift_last(&mut self, (right, up): (Length, Length)) {
        if let (Some(last), Some(move_right)) = (self.glyphs.last_mut(), self.rights.last_mut()) {
            *move_right = right;
            last.y = -up;
        }
    }

    /// Adds a character to the text of the last glyph, as the later part of a ligature.
    fn join(&mut self, ch: char) {
        self.text.push(ch);
        let end = u32::try_from(self.text.len()).unwrap_or(u32::MAX);
        if let Some(last) = self.glyphs.last_mut() {
            last.text_end = end;
        }
    }

    /// Replaces each glyph's PDF-writer horizontal coordinate with its exact device coordinate
    /// before [`Self::settle`], for runs whose glyphs the target draws as vector paths without
    /// the text writer's page offset or adjustments.
    fn use_device_xs(&mut self) {
        for (glyph, &x) in self.glyphs.iter_mut().zip(&self.device_xs) {
            glyph.x = x;
        }
    }

    /// Puts the glyphs on the baseline `y` and adds the moves of the font's layout tables to
    /// their final places.
    fn settle(&mut self, y: Length) {
        for (glyph, &right) in self.glyphs.iter_mut().zip(&self.rights) {
            glyph.x += right;
            glyph.y = y + glyph.y;
        }
    }

    /// The glyphs of the run on the device, for a shadow drawn as their paths: each glyph's ID
    /// at its place on the device with the moves of the font's layout tables, on the run's
    /// `baseline` with its rise and its own move down, as [`Self::finish`] places the glyphs
    /// but without the PDF writer's moves.
    fn device_places(&self, device: &Device, face: &Face, baseline: Length) -> Vec<DevicePlace> {
        let y = baseline - device.face_rise(face);
        (self.glyphs.iter().zip(&self.device_xs).zip(&self.rights))
            .map(|((glyph, &x), &right)| DevicePlace {
                glyph: glyph.id,
                x: x + right,
                y: y + glyph.y,
            })
            .collect()
    }

    fn finish(mut self, device: &Device, face: &Face, baseline: Length, filled: bool) -> GlyphRun {
        self.settle(baseline - device.face_rise(face));
        let size = device.snap(face.size);
        // A bold that Word makes itself strokes the glyphs' outlines in the text color, with
        // pointed corners, unless the run has an outline of its own.
        let bold_stroke = face
            .standing
            .synthetic_bold
            .then(|| device.bold_stroke(size))
            .flatten()
            .map(|width| Outline {
                width,
                color: face.color,
                join: Join::Miter,
            });
        GlyphRun {
            font: face.font,
            size,
            color: face.color,
            text: self.text,
            glyphs: self.glyphs,
            outline: face.outline.or(bold_stroke),
            filled,
            effect: face.effect,
            // The glyphs of a scaled run, which lie at the places of the scale, take the
            // target's factor about their origins, and those of a synthetic italic face lean
            // by the target's slant.
            // quirk: ScaledGlyphs (src/quirks.rs)
            turn: device.glyph_turn(
                size,
                &face.metrics,
                face.scale,
                face.standing.synthetic_italic,
            ),
        }
    }
}

/// Whether a glyph starts a text object of its own, where `starts` says that it starts a run or
/// a piece of the text, `rtl` that it lies in right-to-left text, and `before` gives the same
/// two for the glyph before it on the line, in visual order. Inside right-to-left text, the
/// reading order runs from right to left, so that a glyph that starts a run in the text ends
/// one on the line: the glyph after it, on its right, starts the object. A glyph where the
/// line turns from one direction to the other starts one too.
const fn visual_start(starts: bool, rtl: bool, before: Option<(bool, bool)>) -> bool {
    match before {
        Some((true, before_starts)) if rtl => before_starts,
        Some((before_rtl, _)) if before_rtl != rtl => true,
        _ if rtl => false,
        _ => starts,
    }
}

/// The character that a run's text writes for the glyph of `ch` of the piece `placed`: a
/// non-breaking hyphen and the hyphen of an automatic point read as a hyphen-minus in Word's
/// PDFs, and a tatweel of a kashida as a space.
fn run_text_char(ch: char, placed: &Placed) -> char {
    match (ch, &placed.piece) {
        (NON_BREAKING_HYPHEN | LINE_END_HYPHEN, _) => '-',
        (ch, _) if crate::text::operator_break_of(ch).is_some() => '\u{00A0}',
        (_, Piece::Glyph(glyph))
            if matches!(
                glyph.source,
                crate::text::GlyphSource::Kashida | crate::text::GlyphSource::Decomposed
            ) =>
        {
            ' '
        }
        _ => crate::text::typed_math_space_of(ch).unwrap_or(ch),
    }
}

/// The first cell of a tab leader's grid of `step` that the leader draws, and the cell after
/// its last. Leader characters sit on a grid of their step from the page's left edge, and the
/// grid counts whole steps of the lengths in half-EMUs. The cells lie fully inside the tab's
/// exact span `(x, width)`; or, with the tab's dot and the dot of the text after it as `ends`
/// (`LeaderEnds::DrawnText`), fully between them.
fn leader_cells(
    (x, width): (Length, Length),
    ends: Option<(Length, Length)>,
    step: Length,
) -> (i64, i64) {
    let step = step.units();
    match ends {
        None => (
            (x.units() + step - 1).div_euclid(step),
            (x + width).units().div_euclid(step),
        ),
        Some((start, end)) => (
            (start.units() + step - 1).div_euclid(step),
            end.units().div_euclid(step),
        ),
    }
}

/// How far the exact place of the glyph after `placed`, a piece of a line that starts `start`
/// past its column's edge (with the first line's own indent in it), moves before it goes to
/// its dot. After a tab to a left stop, the device lands that glyph as
/// it lands a line's start, the stop's distance from the column's edge through
/// `Device::line_start`, and not the line's start plus the distance from it: the halves of the
/// stop's own conversion less those of the line's start. Zero after any other piece or stop.
fn stop_nudge(device: &Device, start: (Length, Length), placed: &Placed) -> Length {
    if !matches!(placed.piece, Piece::Tab(_) | Piece::LabelTab(_))
        || placed.tab != Some(TabKind::Left)
    {
        return Length::ZERO;
    }
    device.stop_halves(start, placed.x + placed.advance)
}

/// How far the end of `placed`, a tab to a stop of any kind in a piece of a line that starts
/// `start` past its column's edge, moves before it goes to its dot, where a leader ends with no
/// glyph after the tab or after a left stop: the device takes the stop's dot as it takes the
/// place of the glyph after a tab to a left stop ([`stop_nudge`]), also when the stop is a
/// right or a center one. Zero after any other piece.
fn stop_end_nudge(device: &Device, start: (Length, Length), placed: &Placed) -> Length {
    if !matches!(placed.piece, Piece::Tab(_) | Piece::LabelTab(_)) {
        return Length::ZERO;
    }
    device.stop_halves(start, placed.x + placed.advance)
}

/// The exact place where the first `written` pieces of a line end, from their `exact` places
/// ([`exact_places`]): the place of the last one, its advance and what a justified line adds
/// to it, so that the end moves with every space that the line stretches or shrinks before
/// it. `start`, the line's start, for a line of no pieces.
fn written_end(
    line: &Line,
    exact: &[(Length, Length)],
    (start, written): (Length, usize),
) -> Length {
    written
        .checked_sub(1)
        .and_then(|last| line.placed.get(last).zip(exact.get(last)))
        .map_or(start, |(placed, &(x, stretch))| {
            x + placed.advance + stretch
        })
}

/// How far the cell of the piece `last` of `line` reaches past the exact place of the piece
/// `next`: what the next piece gives up before its place, such as the blank half of a
/// compressed opening mark. The cell runs from the piece's exact place in `exact` over its
/// advance and what the line adds after it; zero where it ends at or before the next place.
fn cell_past(line: &Line, exact: &[(Length, Length)], (last, next): (usize, usize)) -> Length {
    let cell_end = exact
        .get(last)
        .zip(line.placed.get(last))
        .map(|(&(x, after), placed)| x + placed.advance + after);
    cell_end
        .zip(exact.get(next))
        .map_or(Length::ZERO, |(end, &(place, _))| {
            (end - place).max(Length::ZERO)
        })
}

/// The exact place of each piece of a line drawn from `origin`, and what a justified line adds
/// to it when it is a space that the line stretches or shrinks: the equal share of its spaces
/// with the piece's departure from it in `departures`.
fn exact_places(
    line: &Line,
    order: VisualOrder<'_>,
    origin: &Origin,
    departures: &[Length],
    faces: crate::text::Faces<'_>,
    apply_narrowing: bool,
) -> Vec<(Length, Length)> {
    let mut extra = Length::ZERO;
    line.placed
        .iter()
        .enumerate()
        .map(|(index, placed)| {
            extra += inner_mark_shrink_leading(line, index, origin.mark_shrink, origin.mark_shares)
                + origin.end_share.before(index);
            let x = origin.x + placed.x + extra;
            // A space that a justified line stretches or shrinks, or an East Asian / distributed
            // glyph carrying a per-gap share (`origin.gap_extra`), trailing punctuation shrink,
            // or justified auto-space adjustment, takes the edge of its adjusted width in the
            // device's steps; on non-whole-dot targets, `WordPerfect` narrowing also enters the
            // exact places here.
            let mut stretch = if apply_narrowing {
                origin.narrowing.map_or(Length::ZERO, |narrowing| {
                    narrowing.at(order.logical_index(index))
                })
            } else {
                Length::ZERO
            };
            if order.is_adjusted(&placed.piece, index, origin.space_extra < Length::ZERO) {
                stretch += origin.space_extra + departures.get(index).copied().unwrap_or_default();
            }
            stretch +=
                inner_mark_shrink_trailing(line, index, origin.mark_shrink, origin.mark_shares);
            if index + 1 < line.placed.len() {
                stretch += origin.gap_extra.before(line, index + 1, faces)
                    + origin.auto_space.before(line, index + 1);
            }
            extra += stretch;
            (x, stretch)
        })
        .collect()
}

/// What each piece of `line` takes beyond the equal share `each` of the line's stretched spaces,
/// where they share the free space by their widths first and the spaces stretch or shrink:
/// nothing for another piece, and nothing at all on a line whose spaces keep their widths. Of the
/// free space n × `each` of the n stretched spaces, the part p, the free space or, where it is
/// larger, the part `STRETCH_BY_WIDTH` of the spaces' summed width W with the free space's sign,
/// goes to the spaces in proportion to their widths, and the rest in equal parts; so a space of
/// width w takes p × (n × w − W) / (n × W) beyond `each`.
///
/// When any stretched space carries pair kerning from a legacy `kern` table (non-zero
/// `legacy_kerning`), each space's Phase-1 target is relative to its unkerned nominal width
/// `w_nom = advance - kern`: `(1 + STRETCH_BY_WIDTH) × w_nom` when stretching and
/// `(1 - JUSTIFIED_SPACE_SHRINK) × w_nom` when shrinking, so negatively kerned spaces have more
/// stretch room and less shrink room and catch up to unkerned spaces at saturation. The cumulative
/// sum of departures up to each space rounds to whole half-EMUs so they sum to 0 over the line.
fn width_departures(
    line: &Line,
    order: VisualOrder<'_>,
    each: Length,
    legacy_kerning: impl FnMut(Piece) -> Length,
) -> Vec<Length> {
    if each == Length::ZERO {
        return Vec::new();
    }
    let rooms = line.stretched_space_rooms(
        each > Length::ZERO,
        |piece, index| order.is_adjusted(piece, index, each < Length::ZERO),
        legacy_kerning,
    );
    let count = i128::try_from(rooms.spaces.len()).unwrap_or(0);
    if count == 0 || rooms.total <= 0 {
        return Vec::new();
    }
    let free_scaled = count * i128::from(each.units()) * rooms.whole;
    let by_width = free_scaled.clamp(-rooms.total, rooms.total);
    let denominator = count * rooms.total * rooms.whole;
    rounded_departures(
        line.placed.len(),
        count,
        rooms.total,
        by_width,
        denominator,
        rooms.spaces.into_iter(),
    )
}

/// Rounds cumulative proportional departures `by_width × (count × weight - total) / denominator`
/// to whole half-EMUs so the returned per-piece departures sum to 0 over the line.
fn rounded_departures(
    placed_len: usize,
    count: i128,
    total: i128,
    by_width: i128,
    denominator: i128,
    weights: impl Iterator<Item = (usize, i128)>,
) -> Vec<Length> {
    let mut departures = vec![Length::ZERO; placed_len];
    let (mut summed, mut before) = (0_i128, 0_i128);
    for (index, weight) in weights {
        summed += count * weight - total;
        let up_to = f_office_units::div_round_i128(by_width * summed, denominator);
        if let Some(slot) = departures.get_mut(index) {
            *slot = i64::try_from(up_to - before).map_or(Length::ZERO, Length::from_units);
        }
        before = up_to;
    }
    departures
}

/// Departures from the equal share `each` (> 0) for a pre-`WIDTH_SHARE_MODE` justified line with
/// East Asian run defaults: stretched spaces water-fill their deficits
/// `avg_width(piece) - advance` below each face's scaled `OS/2` `xAvgCharWidth` from the largest
/// deficit down, never shrinking a space below its current advance, and share any remaining room
/// equally across all stretched spaces. Cumulative departures round to whole half-EMUs and sum to
/// zero over the line.
fn average_width_departures(
    line: &Line,
    order: VisualOrder<'_>,
    each: Length,
    mut avg_width: impl FnMut(Piece) -> Option<Length>,
) -> Vec<Length> {
    if each <= Length::ZERO {
        return Vec::new();
    }
    let spaces: Vec<(usize, i128)> = line
        .placed
        .iter()
        .enumerate()
        .filter(|&(index, placed)| order.is_stretched(&placed.piece, index))
        .map(|(index, placed)| {
            let target = avg_width(placed.piece).unwrap_or(placed.advance);
            (
                index,
                i128::from(target.units()) - i128::from(placed.advance.units()),
            )
        })
        .collect();
    let Some(&(_, first)) = spaces.first() else {
        return Vec::new();
    };
    if spaces.len() <= 1 || spaces.iter().all(|&(_, deficit)| deficit == first) {
        return Vec::new();
    }
    let mut sorted: Vec<i128> = spaces.iter().map(|&(_, deficit)| deficit).collect();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let total = i128::from(each.units()) * i128::try_from(spaces.len()).unwrap_or(0);
    let mut rem = total;
    let mut active = spaces.len();
    let mut anchor = sorted.last().copied().unwrap_or(0);
    for (idx, pair) in sorted.windows(2).enumerate() {
        let [prev, next] = *pair else { continue };
        let drop = prev - next;
        if drop == 0 {
            continue;
        }
        let k = idx + 1;
        let need = drop * i128::try_from(k).unwrap_or(0);
        if rem <= need {
            active = k;
            anchor = prev;
            break;
        }
        rem -= need;
    }
    let active_i128 = i128::try_from(active).unwrap_or(1);
    let each_scaled = i128::from(each.units()) * active_i128;
    let mut departures = vec![Length::ZERO; line.placed.len()];
    let (mut summed, mut before) = (0_i128, 0_i128);
    for (index, deficit) in spaces {
        let extra = if deficit >= anchor {
            (deficit - anchor) * active_i128 + rem
        } else {
            0
        };
        summed += extra - each_scaled;
        let up_to = f_office_units::div_round_i128(summed, active_i128);
        if let Some(slot) = departures.get_mut(index) {
            *slot = i64::try_from(up_to - before).map_or(Length::ZERO, Length::from_units);
        }
        before = up_to;
    }
    departures
}

/// What the edge check of right-edge steps counts beside the share of each stretched space of
/// `line` (`CountedShares::excess`), by piece: nothing for another piece, and nothing at all on
/// a line whose check counts the shares that it spreads.
fn counted_share_excesses(
    line: &Line,
    order: VisualOrder<'_>,
    origin: &Origin,
) -> Vec<Option<(i128, i128)>> {
    let Some(shares) = origin.counted_shares else {
        return Vec::new();
    };
    let shrinking = origin.space_extra < Length::ZERO;
    let mut adjusted: Vec<(usize, usize)> = line
        .placed
        .iter()
        .enumerate()
        .filter(|&(index, placed)| order.is_adjusted(&placed.piece, index, shrinking))
        .map(|(index, _)| (order.logical_index(index), index))
        .collect();
    adjusted.sort_by_key(|&(logical, _)| logical);
    let mut excesses = vec![None; line.placed.len()];
    for (k, &(_, index)) in adjusted.iter().enumerate() {
        if let Some(slot) = excesses.get_mut(index) {
            *slot = Some(shares.excess(i64::try_from(k + 1).unwrap_or(0)));
        }
    }
    excesses
}

/// A stretch of right-to-left text on a line.
struct Stretch {
    /// Its drawn glyphs, from the left.
    glyphs: Vec<StretchGlyph>,
    /// What follows it in reading order.
    next: After,
}

/// What follows a stretch of right-to-left text in reading order.
#[derive(Clone, Copy)]
enum After {
    /// A drawn glyph with this advance, which the device steps so; the flag is true when it is a
    /// trailing space parked after the written text at the end of the paragraph's last line.
    Glyph(Length, DeviceStep, bool),
    /// The paragraph mark, at the end of the paragraph's last line.
    Mark,
    /// A tab or list-label tab at the stretch's visual right edge (before the stretch in reading
    /// order), whose stop anchors the stretch's right edge on the nearest dot.
    Tab,
    /// Something else, or nothing.
    Other,
}

impl After {
    /// Classifies a non-glyph piece that ends a right-to-left stretch on its visual right.
    const fn from_gap(piece: &Piece) -> Self {
        if matches!(
            piece,
            Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
        ) {
            Self::Tab
        } else {
            Self::Other
        }
    }
}

/// A drawn glyph of a stretch of right-to-left text (or an embedded left-to-right run within it).
#[derive(Clone, Copy)]
struct StretchGlyph {
    /// The index of its piece on the line (in visual order).
    piece: usize,
    /// Its index in logical (reading) order.
    logical: usize,
    /// Its resolved UAX 9 bidi level (`>= 1`).
    level: u8,
    /// Its exact place.
    x: Length,
    /// Its advance, with what a justified line adds to it.
    advance: Length,
    /// What a justified line adds to it.
    stretch: Length,
    /// What the device steps in whole dots on its own after it (`Layout::steps_extra`).
    spacing: Length,
    /// Section character-grid pitch stepped on its own (`Glyph::grid_pitch`).
    grid_pitch: Length,
    /// How the device steps it, as it steps a glyph of left-to-right text.
    device: DeviceStep,
    /// Whether the glyph is a pre-Mode-15 breaking dash (`-`, `–`, `—`) in right-to-left text,
    /// placed at the left edge of its stepped slot minus one device dot.
    legacy_dash: bool,
    /// Whether the glyph is a space (`U+0020` or `U+00A0`), so the next non-space glyph in reading
    /// order starts a word.
    is_space: bool,
    /// How far the font's layout tables move it to the right of its step.
    right: Length,
}

/// How the device steps one glyph ([`Layout::device_step`]): its size, its measured device
/// width in dots with its advance alone, whether its steps round without the bias, and what
/// rounding took from its advance.
#[derive(Clone, Copy)]
struct DeviceStep {
    /// The glyph's font size.
    size: Length,
    /// Its device width in dots with its advance at the size, where the target's width is not
    /// the advance rounded.
    measured: Option<(i64, Length)>,
    /// Whether its own step and the step after it round without the bias.
    without_bias: bool,
    /// What rounding to whole half-EMUs took from its advance, as a numerator over a
    /// denominator in half-EMUs.
    rounding: Option<(i64, i64)>,
    /// Its character spacing.
    spacing: Length,
    /// What the edge check and the segment rule count beside its advance, as a numerator over
    /// a denominator in half-EMUs.
    counted_extra: Option<(i64, i64)>,
    /// How much nearer than the limit its right edge, when it ends short of its exact edge,
    /// makes the edge check move it one dot right.
    short_ease: Length,
}

impl DeviceStep {
    /// Tells the device's steps `edge` that the next glyph steps so.
    fn tell(self, edge: &mut grid::EdgeSteps) {
        edge.with_device_width(self.measured);
        edge.without_bias(self.without_bias);
        edge.with_advance_rounding(self.rounding);
        edge.with_character_spacing(self.spacing);
        edge.with_counted_extra(self.counted_extra);
        edge.with_short_ease(self.short_ease);
    }

    /// What the glyph's device width adds to its advance rounded with the bias `bias`, as the
    /// edge check counts its right edge.
    fn widens(self, device: &Device, bias: Length) -> Length {
        self.measured.map_or(Length::ZERO, |(width, alone)| {
            device.dots(width) - device.snap(alone + bias)
        })
    }

    /// The place on the device's steps `edge`, with the numbers `numbers` (the bias, the limit
    /// and the segment), of the glyph whose exact place and advance are `(x, advance)`, at its
    /// size.
    fn place(
        self,
        edge: &mut grid::EdgeSteps,
        device: &Device,
        numbers: (Length, Length, Length),
        (x, advance): (Length, Length),
    ) -> Length {
        edge.at_size(self.size, device.snap(self.size));
        self.tell(edge);
        edge.place(device, numbers, x, advance)
    }
}

/// What comes right before the last visible glyph of a filled justified line, which says how
/// the device draws the glyph.
#[derive(Clone, Copy)]
enum LastGlyph {
    /// The glyph before it, so that the space after it moves it
    /// (`AlignedEnds::OnDots`).
    AfterGlyph(TrailingSpace),
    /// Stretched spaces, so that the space after it moves it under
    /// `SpacedLastGlyph::EdgeLimit`.
    AfterStretched(TrailingSpace),
    /// No stretched spaces on an East Asian justified line: the line's right edge dot moves the
    /// glyph left by one dot when its segment-counted exact right edge exceeds it by more than
    /// the edge-check limit (`AlignedEnds::OnDots`).
    EastAsianEnd(Length),
}

/// How the last visible glyph of a filled justified line is adjusted at the line's right edge.
#[derive(Clone, Copy)]
enum TrailingEnd {
    /// A drawn space follows the last visible glyph on a line with stretched spaces.
    Space(TrailingSpace),
    /// No stretched spaces on an East Asian justified line; holds the snapped right edge dot.
    EastAsianEnd(Length),
}

/// A space after the last visible glyph of a filled justified line: its exact place, which is
/// the exact right edge of the line's text, the line's own right edge, which lies past it by
/// the part of the free space that the equal shares of the spaces leave, its advance, its
/// character spacing, and how the device steps it.
#[derive(Clone, Copy)]
struct TrailingSpace {
    x: Length,
    end: Length,
    edge: Length,
    advance: Length,
    spacing: Length,
    grid_pitch: Length,
    step: DeviceStep,
}

/// The places on the device of the glyphs of a line's right-to-left stretches, by the index of
/// their pieces, and what the edge check found at each as its stretch's steps placed it.
struct RightToLeftPlaces {
    places: Vec<Option<Length>>,
    slot_lefts: Vec<Option<Length>>,
    checks: Vec<Option<crate::grid::EdgeCheck>>,
}

impl RightToLeftPlaces {
    /// No places yet for a line of `count` pieces.
    fn of(count: usize) -> Self {
        Self {
            places: vec![None; count],
            slot_lefts: vec![None; count],
            checks: vec![None; count],
        }
    }

    /// The place of the piece `index`, when its stretch's steps gave one.
    fn place(&self, index: usize) -> Option<Length> {
        self.places.get(index).copied().flatten()
    }

    /// The slot left edge of the piece `index`, when its stretch's steps gave one.
    fn slot_left(&self, index: usize) -> Option<Length> {
        self.slot_lefts.get(index).copied().flatten()
    }

    /// Takes what the edge check found at the piece `index`.
    fn take_check(&mut self, index: usize) -> Option<crate::grid::EdgeCheck> {
        self.checks.get_mut(index).and_then(Option::take)
    }

    /// Gives the piece `index` its place `at` and slot left edge `slot_left`.
    fn place_at(&mut self, index: usize, at: Length, slot_left: Length) {
        if let Some(place) = self.places.get_mut(index) {
            *place = Some(at);
        }
        if let Some(left) = self.slot_lefts.get_mut(index) {
            *left = Some(slot_left);
        }
    }

    /// Keeps what the edge check found at the piece `index`.
    fn check(&mut self, index: usize, check: Option<crate::grid::EdgeCheck>) {
        if let Some(slot) = self.checks.get_mut(index) {
            *slot = check;
        }
    }
}

/// One glyph of a bidi stretch after its reading-order device step.
#[derive(Clone, Copy)]
struct SteppedBidi {
    piece: usize,
    is_rtl: bool,
    at: Length,
    own: Length,
    legacy_dash: bool,
}

/// Tracks per-piece whole-dot space stretch overrides and cumulative exact-x shift for a
/// pre-Mode-15 non-last script-justified LTR line (`LineSteps::WordStartsDeviceSpaces`).
struct DeviceStretchCursor {
    overrides: Vec<Option<Length>>,
    shift: Length,
}

impl DeviceStretchCursor {
    const fn new(overrides: Vec<Option<Length>>) -> Self {
        Self {
            overrides,
            shift: Length::ZERO,
        }
    }

    const fn note_piece(&mut self, piece: &Piece) {
        if matches!(
            piece,
            Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
        ) {
            self.shift = Length::ZERO;
        }
    }

    fn step(
        &mut self,
        index: usize,
        x: Length,
        stretch: Length,
        ltr_stepped: bool,
    ) -> (Length, Length) {
        let step_stretch = self
            .overrides
            .get(index)
            .copied()
            .flatten()
            .unwrap_or(stretch);
        let step_x = x + self.shift;
        if ltr_stepped {
            self.shift += step_stretch - stretch;
        }
        (step_x, step_stretch)
    }
}

/// The whole dots of the room of a pre-Mode-15 non-last script-justified line with the slots
/// `slots`, whose text ends exactly at `exact_end` and whose glyphs, by the device's steps alone,
/// end at the dot `end_dot`: on a line whose gaps between Thai clusters take its room, from that
/// dot to the exact end of its text and what the gaps' equal shares leave of the room
/// (`GapExtra::rest`), less how far that end lies past the line's right edge as Word counts it
/// (`Origin::right_edge_rounding`), a half dot up; on another line, from the dot nearest the
/// exact end of its text and the rest of its spaces' shares.
fn room_dots(
    device: &Device,
    slots: decisions::DeviceSlots,
    origin: &Origin,
    (exact_end, end_dot): (Length, Length),
) -> i64 {
    let at_exact_end = || {
        let target = device.snap(exact_end + origin.space_rest);
        device.count(target - end_dot, Rounding::HalfUp)
    };
    match slots {
        decisions::DeviceSlots::ClusterGaps => {
            let (lost, per) = origin.right_edge_rounding;
            let end = exact_end + origin.space_rest + origin.gap_extra.rest;
            let room = i128::from((end - end_dot).units()) * per - lost;
            device.count_exact(room, per).unwrap_or_else(at_exact_end)
        }
        decisions::DeviceSlots::None | decisions::DeviceSlots::StretchedSpaces => at_exact_end(),
    }
}

/// What the natural device steps of a pre-Mode-15 non-last script-justified line give
/// ([`Layout::measure_ltr_natural_slots`]).
struct NaturalSlots {
    /// Each slot's piece index, the natural dot of the piece after it and its unstretched exact
    /// end.
    slots: Vec<(usize, Length, Length)>,
    /// For each slot, what rounding to whole half-EMUs took from the advances of the glyphs from
    /// the line's first glyph to the piece after it: their exact advances at their sizes, as the
    /// edge check counts them (`Shaper::advance_rounding`), less the advances that they keep.
    drifts: Vec<Exact>,
    /// The natural dot of the line's first glyph, `None` on a line without one.
    start_dot: Option<Length>,
    /// The unstretched exact place of the line's first glyph, `None` on a line without one.
    start_exact: Option<Length>,
    /// The natural device dot of the line's end.
    end_dot: Length,
    /// The exact end of the written line, `None` on a line without pieces.
    exact_end: Option<Length>,
}

/// Distributes `total_dots` (>= 0) whole device dots across the slots of a pre-Mode-15 non-last
/// justified line whose gaps between Thai clusters share its room, by the natural device places
/// of the pieces after them from the line's first glyph at `start_dot`: the slots up to one take
/// `total_dots` times the place of the piece after it over the place of the piece after the last
/// slot, rounded down. Slots of equal widths so take a dot where the even share `k * total_dots /
/// n` of the `k`-th of `n` slots rounded down rises.
fn placed_slot_dots(
    total_dots: i64,
    start_dot: Length,
    slots: &[(usize, Length, Length)],
) -> Vec<i64> {
    let last = slots
        .last()
        .map_or(0, |&(_, after, _)| i128::from((after - start_dot).units()));
    let mut taken = 0_i64;
    slots
        .iter()
        .map(|&(_, after, _)| {
            let place = i128::from((after - start_dot).units());
            let upto = if last > 0 {
                i64::try_from(i128::from(total_dots) * place / last).unwrap_or(total_dots)
            } else {
                total_dots
            };
            let dots = upto - taken;
            taken = upto;
            dots
        })
        .collect()
}

/// Gives back the line's room `total_dots` (below zero) across the slots of a pre-Mode-15
/// non-last justified line whose gaps between Thai clusters share its room, where the device
/// widths of its glyphs take more than its width: in order along the line, the piece after a slot
/// moves one dot left, with every piece after it, where its natural device place, less the dots
/// that the slots before it gave back, would lie more than `ahead` right of its unstretched exact
/// place, both counted from the line's first glyph (`start`: its natural dot and its exact
/// place), until the slots have given back the whole room. The exact place is the piece's place
/// in half-EMUs with the slot's drift, what rounding took from the advances before it, so that a
/// piece exactly `ahead` right of it stays. Where the piece's place lies within the first
/// `segment` of the line, the segment of the device's edge check, its exact place counts as that
/// check counts it there, scaled by the device's exact scale ([`Device::exact_scale`]), so that
/// the piece may lie further ahead the further it lies along the segment. What the line has not
/// given back by its last slot, less one dot, goes one dot each to the last slots, from the last
/// backward: such a line ends one dot right of its room.
fn pulled_slot_dots(
    device: &Device,
    total_dots: i64,
    (start_dot, start_exact): (Length, Length),
    (slots, drifts): (&[(usize, Length, Length)], &[Exact]),
    (ahead, segment): (Length, Length),
) -> Vec<i64> {
    let mut given = 0_i64;
    let mut dots: Vec<i64> = slots
        .iter()
        .enumerate()
        .map(|(k, &(_, after, exact_after))| {
            let place = after - start_dot - device.dots(given);
            let scale = if place < segment {
                device.exact_scale()
            } else {
                (1, 1)
            };
            let drift = drifts.get(k).copied().unwrap_or(Exact::ZERO);
            let exact = (exact_after - start_exact, scale);
            if given + total_dots < 0 && drift.counted_is_below(exact, place - ahead) {
                given += 1;
                -1
            } else {
                0
            }
        })
        .collect();
    let mut rest = -(given + total_dots) - 1;
    for slot in dots.iter_mut().rev() {
        if rest <= 0 {
            break;
        }
        if *slot == 0 {
            *slot = -1;
            rest -= 1;
        }
    }
    dots
}

/// Distributes `total_dots` whole device dots across `spaces.len()` stretched spaces for a
/// pre-Mode-15 non-last script-justified line. When `total_dots >= 0`, distributes evenly via
/// Bresenham floor (`((k+1)*D)/N - (k*D)/N`) for LTR spaces or front-loaded (`D/N + (k < D%N)`)
/// for RTL stretches; when `total_dots < 0`, absorbs the overflow word-by-word in reading order
/// up to each word's positive device-width overshoot.
fn script_justified_space_dots(
    device: &Device,
    total_dots: i64,
    spaces: &[(usize, Length, Length)],
    front_loaded: bool,
) -> Vec<i64> {
    let n = i64::try_from(spaces.len()).unwrap_or(i64::MAX).max(1);
    if total_dots >= 0 {
        if front_loaded {
            let base = total_dots / n;
            let rem = total_dots % n;
            return (0..n).map(|k| base + i64::from(k < rem)).collect();
        }
        return (0..n)
            .map(|k| ((k + 1) * total_dots) / n - (k * total_dots) / n)
            .collect();
    }
    let mut remaining = -total_dots;
    let mut pulled = 0_i64;
    let mut out = Vec::with_capacity(spaces.len());
    for &(_, after_dot, exact_end) in spaces {
        if remaining <= 0 {
            out.push(0);
            continue;
        }
        let cur_dot = after_dot - device.dots(pulled);
        let overshoot = device
            .count(cur_dot - device.snap(exact_end), Rounding::HalfUp)
            .max(0);
        let pull = remaining.min(overshoot);
        out.push(-pull);
        pulled += pull;
        remaining -= pull;
    }
    out
}

/// Places the reading-order `stepped` slots of a bidi stretch into `out` in visual order,
/// walking from `end` leftward by each glyph's stepped slot width (`next_at - at`, using
/// `tail_end` after the reading-order last glyph). When `excess_dots` is non-zero (from a
/// justified right-to-left line whose shifted start exceeds the one-dot tolerance around its far
/// edge), each of the `|excess_dots|` advancing reading-order slots immediately preceding the
/// final advancing slot adjusts its width by `-sign(excess_dots)` device dot so zero-advance
/// combining marks move together with their base glyph. Right-to-left glyphs sit at
/// `slot_right - own` (or `slot_left - 1 dot` for pre-Mode-15 breaking dashes); embedded
/// left-to-right glyphs sit at `slot_left`. Returns where the walk ends, the left end of the
/// stretch's leftmost slot.
fn place_stepped_stretch(
    device: &Device,
    stepped: &[SteppedBidi],
    visual_to_stepped: &[usize],
    (end, tail_end): (Length, Length),
    excess_dots: i64,
    out: &mut RightToLeftPlaces,
) -> Length {
    let slot_width_of = |idx: usize| -> Length {
        let Some(entry) = stepped.get(idx) else {
            return Length::ZERO;
        };
        let next_at = stepped.get(idx + 1).map_or(tail_end, |next| next.at);
        next_at - entry.at
    };
    let adjust_count = usize::try_from(excess_dots.unsigned_abs()).unwrap_or(0);
    let mut adjust_from = stepped.len();
    let mut adjust_end = 0;
    if adjust_count > 0 {
        let mut advancing = (0..stepped.len())
            .rev()
            .filter(|&i| slot_width_of(i) > Length::ZERO);
        if let Some(last_adv) = advancing.next() {
            adjust_end = last_adv;
            if let Some(first_adv) = advancing.take(adjust_count).last() {
                adjust_from = first_adv;
            }
        }
    }
    let adjust_step = -device.dots(excess_dots.signum());
    let mut right = end;
    for &stepped_idx in visual_to_stepped.iter().rev() {
        let Some(&entry) = stepped.get(stepped_idx) else {
            continue;
        };
        let mut slot_width = slot_width_of(stepped_idx);
        if stepped_idx >= adjust_from && stepped_idx < adjust_end && slot_width > Length::ZERO {
            slot_width += adjust_step;
        }
        let left = right - slot_width;
        let place = if entry.is_rtl {
            device.right_to_left_place(
                right,
                (Length::ZERO, entry.own),
                entry.legacy_dash.then_some(slot_width),
            )
        } else {
            left
        };
        out.place_at(entry.piece, place, left);
        right = left;
    }
    right
}

/// The places of a line's glyphs under `GridAdvances::RightEdgeSteps` and the text objects in
/// which the PDF writer draws them, on every line. Word's places continue across runs, since
/// Word places a line's glyphs before it splits them.
/// Whether `ch` ends a word for script-justified word-start snapping (`U+0020` or `U+00A0`).
const fn is_word_space(ch: char) -> bool {
    matches!(ch, ' ' | '\u{00A0}')
}

/// Word-start snapping state for script-justified lines (`lowKashida`, `mediumKashida`,
/// `highKashida`, and `thaiDistribute`).
#[derive(Clone, Copy, Default)]
enum WordSteps {
    /// Normal edge-checked or unchecked stepping; word boundaries do not snap.
    #[default]
    Off,
    /// Last line of a script-justified paragraph: word starts snap forward only, and `ltr` marks
    /// whether the paragraph is left-to-right (so RTL stretches anchor their visual left edge).
    Forward { after_space: bool, ltr: bool },
    /// Non-last justified line of a Mode 15+ script-justified paragraph: word starts snap to the
    /// nearest exact dot in either direction.
    Nearest { after_space: bool },
    /// Non-last justified line of a pre-Mode-15 script-justified paragraph: words step by pure
    /// device widths without word-start snapping, and whole-dot device free space is distributed
    /// directly across stretched spaces.
    DeviceSpaces,
}

impl WordSteps {
    const fn of(line_steps: super::LineSteps, ltr: bool) -> Self {
        match line_steps {
            super::LineSteps::WordStartsForward => Self::Forward {
                after_space: false,
                ltr,
            },
            super::LineSteps::WordStartsNearest => Self::Nearest { after_space: false },
            super::LineSteps::WordStartsDeviceSpaces => Self::DeviceSpaces,
            super::LineSteps::Checked | super::LineSteps::Alone => Self::Off,
        }
    }

    const fn clear_space(&mut self) {
        match self {
            Self::Forward { after_space, .. } | Self::Nearest { after_space } => {
                *after_space = false;
            }
            Self::Off | Self::DeviceSpaces => {}
        }
    }

    const fn step(&mut self, edge: &mut crate::grid::EdgeSteps, is_space: bool) {
        let (after_space, forward) = match self {
            Self::Forward { after_space, .. } => (after_space, true),
            Self::Nearest { after_space } => (after_space, false),
            Self::Off | Self::DeviceSpaces => return,
        };
        if is_space {
            *after_space = true;
        } else if *after_space {
            *after_space = false;
            if forward {
                edge.at_word_start_forward();
            } else {
                edge.at_word_start_nearest();
            }
        }
    }
}

/// Immutable context shared across every piece emitted in one line pass.
struct LineEmitCtx<'a> {
    line: &'a Line,
    order: VisualOrder<'a>,
    origin: &'a Origin,
    exact: &'a [(Length, Length)],
    written: usize,
    spanned: usize,
    to_next: bool,
    trailing: Option<(usize, TrailingEnd)>,
    marks: &'a ObjectMarks,
}

/// Mutable cursors carried across every piece emitted in one line pass.
struct LineEmitState {
    edge_steps: EdgeGlyphs,
    steps: Steps,
    objects: grid::TextObjects,
    device_stretches: DeviceStretchCursor,
    stretches: std::iter::Peekable<std::vec::IntoIter<Stretch>>,
    from_right: RightToLeftPlaces,
    parts: LigatureParts,
    run: Option<RunBuilder>,
    drawn: Option<Drawn>,
    line_marks: rules::LineMarks,
    before: Option<(bool, bool)>,
    ended_before: Option<RunBuilder>,
}

#[derive(Default)]
struct EdgeGlyphs {
    /// The bias, the limit and the segment of the device's steps, or `None` when the target
    /// keeps the PDF writer's steps.
    numbers: Option<(Length, Length, Length)>,
    edge: crate::grid::EdgeSteps,
    objects: crate::grid::TextObjects,
    object: crate::grid::TextObject,
    /// How far right of their steps the line's glyphs lie.
    shift: Length,
    /// The place of the first glyph after the line's written text, a trailing space.
    trails_at: Option<Length>,
    /// Visual right edge of a trailing right-to-left stretch ending at the paragraph mark.
    rtl_mark_end: Option<Length>,
    /// Whether a right-to-left stretch that a space at the end of its paragraph follows in
    /// reading order ends on the nearest dot of its exact end, as at the paragraph mark
    /// ([`Device::ends_right_to_left_before_trailing_space_on_dot`]).
    trailing_space_on_dot: bool,
    /// How the device draws the glyph that comes next, when it is the last visible glyph of a
    /// filled justified line with a space after it ([`LastGlyph`]).
    last_glyph: Option<LastGlyph>,
    /// Whether the glyph before is a list label's, so that the gap after it is the label's
    /// gap: its tab, or the gap of legacy numbering.
    after_label: bool,
    /// Whether the last piece with a width was a tab or a list label's gap that no glyph has
    /// followed yet.
    after_tab: bool,
    /// The text after the line's tabs to right and center stops.
    tabs: TabTexts,
    /// For each piece of the line, its role in a footnote or endnote mark.
    note_marks: Vec<MarkRole>,
    /// For each piece of the line, what the edge check counts beside the share of a stretched
    /// space there ([`counted_share_excesses`]).
    share_excesses: Vec<Option<(i128, i128)>>,
    /// Horizontal scale ratio `(N, A)` (`Device::glyph_scale_ratio`) of the glyph that comes next.
    glyph_x_scale: Option<(i64, i64)>,
    /// Whole-dot `WordPerfect` narrowing subtracted from stepped places after `EdgeSteps`.
    narrowing: Option<super::shift::Narrowing>,
    /// Far (visual left) edge dot of a justified right-to-left line, taken once by the line's
    /// leftmost bidi stretch to absorb excess dots beyond the one-dot tolerance from its actual
    /// unadjusted left edge.
    rtl_far_edge: Option<Length>,
    /// Column-right anchor `(column_right, x_shift)` for snapping `After::Tab` right-to-left
    /// stretch right edges ([`Device::right_to_left_tab_stop`]).
    rtl_tab_anchor: Option<(Length, Length)>,
    /// Word-start snapping state for script-justified lines.
    word_steps: WordSteps,
    /// The `w:fitText` span of the glyph before ([`Layout::step_fit_text_start`]).
    fit_text: Option<std::num::NonZeroU16>,
    /// What the glyph drawn last is, for the first glyph of an equation's math text
    /// ([`Layout::step_equation_space`]).
    before: DrawnBefore,
    /// Where the glyph drawn last stands in an equation's run ([`Layout::step_equation_run`]).
    run: EquationRun,
    /// Delimiter character role of the previous equation glyph ([`Layout::step_equation_run`]).
    prev_math_delimiter: crate::props::MathDelimiter,
    /// `m:phant` edge role of the previous equation glyph.
    prev_phantom_edge: crate::text::PhantomEdge,
    /// `MATH` italic correction carried by the previous equation glyph.
    prev_math_italic: Length,
    /// The line's spaces at its end that the writer writes at its left
    /// ([`Layout::left_end_spaces`]).
    left_ends: LeftEndSpaces,
    /// Action pending for the leading space glyph of a right-to-left text object whose first
    /// visual glyph is a shifted mark or a ligature whose slot left differs from its place.
    rtl_lead: Option<RtlLeadAction>,
    /// The equation that the line's steps go across as one piece of whole dots, while its
    /// glyphs are drawn (`Device::after_text`).
    equation: Option<EquationSteps>,
    /// The line's split clusters and the runs that wait for their ends.
    split: SplitRuns,
    /// The last inline object with a width that the line drew after a glyph: its piece's index
    /// and the dot where the written text before it ends on the device's steps.
    object_start: Option<(usize, Length)>,
    /// Saved base cursors for active stacked scripts (`m:sSubSup`).
    script_bases: Vec<ScriptBaseCursor>,
    /// Transition state carrying the base glyph's `MATH` italic correction across the lead
    /// `Piece::Shift` of a stacked script part to its first glyph.
    script_shift: ScriptShiftState,
}

/// Transition state between a `Piece::ScriptPart` marker, its lead `Piece::Shift`, and the first
/// glyph of the stacked script part.
#[derive(Clone, Copy, Default)]
enum ScriptShiftState {
    #[default]
    None,
    /// Waiting for the lead `Piece::Shift`; holds the base glyph's `MATH` italic correction (`0`
    /// for `m:sub`).
    Pending(Length),
    /// Lead `Piece::Shift` consumed; holds `(lead, base_italic)` for the next glyph.
    Lead(Length, Length),
}

/// Cursor state saved right before a stacked script's subscript and restored before its
/// superscript so both scripts step from the base's last placed glyph.
#[derive(Clone, Copy)]
struct ScriptBaseCursor {
    edge: crate::grid::EdgeSteps,
    before: DrawnBefore,
    run: EquationRun,
    prev_math_delimiter: crate::props::MathDelimiter,
}

/// Candidate for a leading space glyph at the visual-left start of a right-to-left text object.
#[derive(Clone, Copy)]
struct RtlLeadCandidate {
    slot_left: Length,
    ch: char,
    shifted_mark: bool,
    space: StepsEndSpace,
}

/// Pending leading-space action decided in [`EdgeGlyphs::place`] and applied in
/// [`Layout::write_glyph`].
#[derive(Clone, Copy)]
enum RtlLeadAction {
    /// Emit a leading space glyph carrying `ch` at `(at, baseline)`.
    Emit {
        ch: char,
        id: u32,
        at: Length,
        shifted_mark: bool,
    },
    /// `LeftEndSpaces` already emitted the leading space carrying the mark's character; blank
    /// the mark's own PDF text to `' '`.
    BlankMark,
    /// `LeftEndSpaces` already emitted the leading space carrying the ligature's last character;
    /// consume that character from `LigatureParts`.
    TakePart,
}

/// The spaces at the end of a line of a right-to-left paragraph that the PDF writer writes at
/// the line's left, first in the text object of its leftmost glyph, the last glyph of the line's
/// text in reading order, with the face's space that marks where the line's steps end
/// ([`Layout::left_end_spaces`]). They step on in reading order after that glyph, on the
/// device's steps of its stretch: the first one's slot starts where its own step starts, each
/// next one's where the step before ends, and each space lies its own width left of the right
/// end of its slot ([`EdgeGlyphs::place_stretch`]). On a justified line whose spaces stretch or
/// shrink, the first slot ends where the line's left edge gives instead, and the other spaces and
/// the steps end keep their places from it. Every other glyph of the line keeps its place.
#[derive(Default)]
struct LeftEndSpaces {
    /// The visual index of the glyph before which they stand.
    before: Option<usize>,
    /// The spaces, in reading order.
    spaces: Vec<LeftEndSpace>,
    /// Their places in reading order, before the line's shift, once their stretch has its
    /// places.
    places: Vec<Length>,
    /// Whether they went into the text object of the glyph that they stand before.
    pushed: bool,
    /// The face's space that marks where the steps end ([`StepsEndSpace`]).
    steps_end: Option<StepsEndSpace>,
    /// Where the steps end, before the line's shift, once the stretch has its places, and after
    /// it once the space is written there.
    steps_end_place: Option<Length>,
    /// Whether the writer writes the face's space where the steps end.
    steps_end_written: bool,
    /// Character carried by the steps end space when a right-to-left text object starts with a
    /// shifted mark or a ligature whose slot left differs from its place; defaults to `' '`.
    steps_end_char: Option<char>,
    /// On a justified line whose spaces stretch or shrink, where the first space's slot ends on
    /// the page: `params::RIGHT_TO_LEFT_LINE_DOTS` dots right of the dot on which the line's
    /// exact left edge lands, counted from the page's edge (`Device::line_start`). The spaces
    /// and the steps end keep their places from that slot's end.
    edge_end: Option<Length>,
    /// Where the first space's slot ends on the steps, before the line's shift.
    steps_slot_end: Option<Length>,
}

/// The face's space that the writer writes first in the text object of a line's
/// [`LeftEndSpaces`], with an adjustment that takes its width back: at the left end of the last
/// slot of the line's steps in reading order, after the spaces at its end, where that place is
/// not the place of the glyph or space on its right.
#[derive(Clone, Copy)]
struct StepsEndSpace {
    /// The id of its drawn glyph, its advance, its face's size and the target's written width of
    /// its glyph.
    id: u32,
    advance: Length,
    size: Length,
    written: Option<u16>,
}

/// One of [`LeftEndSpaces`].
struct LeftEndSpace {
    /// Its character and the id of its drawn glyph.
    ch: char,
    id: u32,
    /// How the steps of its stretch step it.
    stepped: StretchGlyph,
    /// Its face's size and the target's written width of its glyph.
    size: Length,
    written: Option<u16>,
}

impl LeftEndSpaces {
    /// Whether the line's piece `index` is one of the spaces and stands at the line's left in
    /// place of its own place.
    fn moves(&self, index: usize) -> bool {
        self.pushed && self.spaces.iter().any(|space| space.stepped.piece == index)
    }

    /// Gives the spaces their places from `stepped`, their steps in reading order, and the
    /// steps end space its place where their steps end, where the steps after the last space
    /// reach `after`. `left` is the left end of the slot of the glyph that they stand before,
    /// which the steps reach at `tail` in reading order: the first space's slot starts where its
    /// own step starts, and each next one lies its step further left; with no space, the steps
    /// end at `left`.
    fn place_from(
        &mut self,
        device: &Device,
        (left, tail): (Length, Length),
        (stepped, after): (&[SteppedBidi], Option<Length>),
    ) {
        let mut right = stepped
            .first()
            .map_or(left, |first| left + (tail - first.at));
        self.steps_slot_end = Some(right);
        self.places = stepped
            .iter()
            .zip(
                stepped
                    .iter()
                    .skip(1)
                    .map(|next| Some(next.at))
                    .chain([after]),
            )
            .map(|(entry, next)| {
                let place = device.right_to_left_place(right, (Length::ZERO, entry.own), None);
                right -= next.unwrap_or(entry.at + entry.own) - entry.at;
                place
            })
            .collect();
        self.steps_end_place = Some(right);
    }

    /// Moves the places by `offset`, the line's shift, or onto [`Self::edge_end`] where the line
    /// gives one, and pushes them into `object` from the left, before the glyph that they stand
    /// before, which lies at `place`: the steps end space first, where it does not lie on the
    /// place on its right, then the spaces.
    fn push(
        &mut self,
        device: &Device,
        (place, offset): (Length, Length),
        object: &mut crate::grid::TextObject,
    ) {
        if self.places.len() != self.spaces.len() {
            return;
        }
        // On a line whose spaces stretch, the spaces and the steps end move with the first
        // space's slot onto the end that the line's left edge gives.
        let offset = match (self.edge_end, self.steps_slot_end) {
            (Some(end), Some(on_steps)) => end - on_steps,
            _ => offset,
        };
        for place in &mut self.places {
            *place += offset;
        }
        let first = self.places.last().copied().unwrap_or(place);
        if let (Some(space), Some(at)) =
            (self.steps_end, self.steps_end_place.map(|at| at + offset))
            && at != first
        {
            object.push_at(
                at,
                space.advance,
                (space.size, device.snap(space.size)),
                space.written,
            );
            self.steps_end_place = Some(at);
            self.steps_end_written = true;
        }
        for (space, &at) in self.spaces.iter().zip(&self.places).rev() {
            object.push_at(
                at,
                space.stepped.advance - space.stepped.stretch,
                (space.size, device.snap(space.size)),
                space.written,
            );
        }
        self.pushed = true;
    }

    /// Writes the glyphs that stand before the glyph of the line's piece `index`, of `placed`,
    /// into `builder`, from the left, where they stand before it; each trails the line's last
    /// visible glyph.
    fn write_before(
        &self,
        index: usize,
        (line, placed): (&Line, &Placed),
        builder: &mut RunBuilder,
    ) {
        if self.before != Some(index) {
            return;
        }
        for (ch, id, piece, place) in self.drawn() {
            let of = piece
                .and_then(|piece| line.placed.get(piece))
                .unwrap_or(placed);
            builder.push((ch, id, piece), place, of, true);
        }
    }

    /// The glyphs that stand before the glyph, from the left, once they are pushed: for each,
    /// its character, the id of its drawn glyph, its piece of the line (none for the steps end
    /// space) and its place.
    fn drawn(&self) -> impl Iterator<Item = (char, u32, Option<usize>, Length)> + '_ {
        let steps_end = self
            .steps_end
            .zip(self.steps_end_place)
            .filter(|_| self.steps_end_written)
            .map(|(space, at)| (self.steps_end_char.unwrap_or(' '), space.id, None, at));
        let spaces = self
            .spaces
            .iter()
            .zip(self.places.iter().copied())
            .rev()
            .map(|(space, at)| (space.ch, space.id, Some(space.stepped.piece), at));
        steps_end.into_iter().chain(spaces).filter(|_| self.pushed)
    }
}

/// An equation that the steps of its line go across as one piece of whole dots.
#[derive(Clone, Copy, Debug)]
struct EquationSteps {
    /// The steps as they were before the equation's first glyph.
    before: crate::grid::EdgeSteps,
    /// The exact place and the dot of the equation's first glyph, once placed.
    first: Option<(Length, Length)>,
}

/// Where the glyph drawn last stands in a run of an equation's math text, for the steps of the
/// glyph after it ([`Layout::step_equation_run`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum EquationRun {
    /// The glyph drawn last is no glyph of an equation's math text, or a space of it.
    #[default]
    Outside,
    /// The glyph drawn last starts a run.
    First,
    /// The glyph drawn last is a later glyph of a run whose first glyph lies the given whole dots
    /// from its exact place.
    After(Length),
}

/// What the glyph drawn last on a line is, for the first glyph of an equation's math text after
/// spaces of the equation or after other text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DrawnBefore {
    /// No glyph of the line yet.
    #[default]
    Nothing,
    /// A glyph of text outside an equation.
    Text,
    /// A glyph of normal text (`m:nor`) inside an equation.
    NormalMath,
    /// A glyph of an equation's math text that is not a space.
    Equation,
    /// An automatic space (or typed `U+00A0`) of an equation's math text.
    EquationAutoSpace,
    /// A typed breakable space (`U+0020`, `U+2009`, `U+200A`, `U+2000`, `U+2001`) of an
    /// equation's math text.
    EquationTypedSpace,
}

impl DrawnBefore {
    /// Classifies a glyph for the steps around an equation from its face's math metadata,
    /// whether it is whitespace, and whether it is a typed breakable math space.
    fn of(math: Option<crate::text::MathFace>, whitespace: bool, typed_space: bool) -> Self {
        match (
            math.is_some_and(crate::text::MathFace::is_equation),
            math.is_some_and(|m| m.outer != crate::props::EquationOuter::Outside),
            whitespace,
            typed_space,
        ) {
            (true, _, _, true) => Self::EquationTypedSpace,
            (true, _, true, false) => Self::EquationAutoSpace,
            (true, _, false, false) => Self::Equation,
            (false, true, _, _) => Self::NormalMath,
            (false, false, _, _) => Self::Text,
        }
    }
}

impl EdgeGlyphs {
    /// The state for the line `line` drawn from `origin`, with the text after its tabs to right
    /// and center stops `tabs`.
    fn of_line(
        device: &Device,
        (origin, line, order): (&Origin, &Line, VisualOrder<'_>),
        tabs: TabTexts,
    ) -> Self {
        let mut edge_steps = Self::new(device).right_to_left(origin.right_to_left);
        edge_steps.tabs = tabs;
        edge_steps.note_marks = note_mark_starts(line);
        edge_steps.share_excesses = if origin.line_steps == super::LineSteps::WordStartsDeviceSpaces
        {
            Vec::new()
        } else {
            counted_share_excesses(line, order, origin)
        };
        edge_steps.narrowing = device
            .aligns_on_dots()
            .then_some(origin.narrowing)
            .flatten();
        edge_steps.rtl_far_edge = origin.rtl_far_edge;
        edge_steps.rtl_tab_anchor = origin.rtl_tab_anchor;
        edge_steps.word_steps = WordSteps::of(origin.line_steps, origin.right_to_left.is_none());
        edge_steps.trailing_space_on_dot = device.ends_right_to_left_before_trailing_space_on_dot(
            origin.alignment == super::OriginAlignment::Center,
        );
        edge_steps.edge.hands_on_start(origin.starts_at_indent);
        if origin.line_steps != super::LineSteps::Checked {
            // A limit and a segment as long as the longest length of a file: no glyph of the
            // line ends that far from its exact place.
            let unchecked = Length::from_units(Length::FILE_LIMIT);
            edge_steps.numbers = edge_steps
                .numbers
                .map(|(bias, _, _)| (bias, unchecked, unchecked));
        }
        edge_steps
    }

    /// Updates space-boundary tracking for script-justified lines (`WordStartsForward` /
    /// `WordStartsNearest`), snapping the first non-space glyph after a space.
    const fn step_word_start(&mut self, is_space: bool) {
        self.word_steps.step(&mut self.edge, is_space);
    }

    /// Tells the right-edge steps that the line's piece `index` steps as `step` says, with what
    /// the edge check counts beside the share of a stretched space there.
    fn tell(&mut self, step: DeviceStep, index: usize) {
        step.tell(&mut self.edge);
        // quirk: EdgeShares (src/quirks.rs)
        self.edge
            .with_counted_share(self.share_excesses.get(index).copied().flatten());
    }

    /// Tells the right-edge steps where `device` puts the line's piece `index` when it belongs to
    /// a footnote or endnote mark.
    fn note_mark(&mut self, device: &Device, index: usize) {
        match self.note_marks.get(index).copied().unwrap_or_default() {
            MarkRole::None => {}
            MarkRole::NoteRefStart => self.edge.at_note_ref_start(device),
            MarkRole::NoteMarkGlyph => self.edge.at_note_mark_step(device),
            MarkRole::DropDownStart => self.edge.at_drop_down_start(device),
            MarkRole::DropDownGlyph => self.edge.at_drop_down_glyph(device),
        }
    }

    /// Keeps the place `at` of the first glyph that comes `after` the line's written text.
    fn after_written(&mut self, after: bool, at: Length) {
        if after && self.trails_at.is_none() {
            self.trails_at = Some(at);
        }
    }

    /// The place where the written text of a line ends: the place of the first trailing
    /// space, which the steps give as they give each glyph's, or, with none, the dot that the
    /// steps give the written text's exact end `written` ([`written_end`]). `None` for a line
    /// without a glyph, such as a line of one picture, and on a target that keeps the PDF
    /// writer's steps.
    fn end(&self, device: &Device, written: Length) -> Option<Length> {
        self.numbers?;
        self.trails_at.or_else(|| {
            let end = self
                .rtl_mark_end
                .or_else(|| self.edge.end(device, written))
                .or_else(|| self.tab_end(device, written))?;
            Some(end + self.shift)
        })
    }

    /// The end of a line's written text `written` that ends with a tab or a list label's gap
    /// that no glyph follows: the dot where a glyph after it would lie, under
    /// `AlignedTabEnd::StopDot`; `None` under `Unended`.
    fn tab_end(&self, device: &Device, written: Length) -> Option<Length> {
        if !self.after_tab {
            return None;
        }
        self.edge.tab_end(device, written)
    }

    fn new(device: &Device) -> Self {
        let numbers = match device.advances() {
            crate::grid::Advances::RightEdge {
                bias,
                limit,
                segment,
                ..
            } => Some((bias, limit, segment)),
            crate::grid::Advances::PdfSteps => None,
        };
        Self {
            numbers,
            object: crate::grid::TextObject::of(device),
            ..Self::default()
        }
    }

    /// Drops the horizontal page-start offset on the text object (for turned table cells whose
    /// along-line axis maps to the page's vertical axis, which receives the vertical page offset).
    fn without_start_offset(&mut self) {
        self.object = std::mem::take(&mut self.object).without_start_offset();
    }

    /// The glyphs of a line of a right-to-left paragraph lie `shift` right of their steps (see
    /// [`super::Origin`]).
    fn right_to_left(self, shift: Option<Length>) -> Self {
        Self {
            shift: shift.unwrap_or(Length::ZERO),
            ..self
        }
    }

    /// Keeps the dot at which the text before the inline object `placed` at `(index, x)` ends,
    /// with the object's index, for the end of a line whose written text ends with that object.
    fn note_object_start(&mut self, device: &Device, (index, placed, x): (usize, &Placed, Length)) {
        if matches!(placed.piece, Piece::Object { .. }) && placed.advance != Length::ZERO {
            self.object_start = self.edge.end(device, x).map(|dot| (index, dot));
        }
    }

    /// Keeps the place of the first glyph of the equation that the steps go across, once the
    /// steps placed it: it is the glyph placed last when no later glyph has come.
    fn note_equation_start(&mut self) {
        if let Some(EquationSteps {
            first: first @ None,
            ..
        }) = &mut self.equation
        {
            *first = self.edge.last_placed();
        }
    }

    /// Ends the equation that the steps go across, whose exact end is `end`: the steps go on
    /// from where they were before it, across it as one piece of whole dots
    /// ([`crate::grid::EdgeSteps::over_equation`]).
    fn end_equation(&mut self, device: &Device, end: Length) {
        if let Some(EquationSteps {
            before,
            first: Some(first),
        }) = self.equation.take()
        {
            self.edge = before;
            self.edge.over_equation(device, first, end);
        }
    }

    /// The horizontal position at which a non-glyph piece is drawn: check boxes join any active
    /// aligned-tab segment and continue from the preceding glyph cursor, while other pieces keep
    /// their exact place `x`.
    fn piece_x(&mut self, device: &Device, piece: &Piece, x: Length) -> Length {
        match *piece {
            Piece::CheckBox { width, .. } => self.tabs.check_box(device, &self.edge, x, width),
            _ => x,
        }
    }

    /// Advances the step state across a non-tab gap with a width, restoring any active aligned-tab
    /// segment offset across a check box.
    fn step_non_tab_gap(&mut self, device: &Device, piece: &Piece, object_step: Option<Length>) {
        if let Piece::BorderPad(pad) = *piece {
            self.edge.after_border_pad(device, pad);
            return;
        }
        if let Some(step) = object_step {
            self.edge.after_inline_object(device, step);
        } else {
            self.edge.gap(device);
        }
        if matches!(piece, Piece::CheckBox { .. }) {
            self.edge.with_stop_nudge(self.tabs.offset());
        }
    }

    /// After a `placed` piece that is not a glyph: one with a width ends the text object, and
    /// the next glyph goes to the nearest dot of its exact place. After a tab or the gap after a
    /// list label it starts a segment there; after another piece with a width, such as an inline
    /// object, the device's segment rule says whether it does. A mark without width keeps the
    /// steps of the glyphs around it, except the end of a note's own mark, after which the
    /// device's quirk may start the steps again. Every piece that is not a glyph or check box ends
    /// the text after a tab to a right or a center stop ([`TabTexts`]), and a tab to such a stop
    /// starts one.
    fn gap(
        &mut self,
        device: &Device,
        (index, placed, origin): (usize, &Placed, &Origin),
        object_step: Option<Length>,
        run: Option<&mut RunBuilder>,
    ) {
        let mut run = run;
        if self.handle_script_gap(device, placed, run.as_deref_mut()) {
            return;
        }
        self.tabs.at_piece(&placed.piece, device, &self.edge);
        if placed.advance != Length::ZERO {
            self.step_gap(device, (index, placed, origin), object_step, run);
        } else if matches!(
            placed.piece,
            Piece::NoteMarkEnd(_) | Piece::EndnoteMarkEnd(_)
        ) {
            self.edge.after_note_mark(device);
        } else if matches!(placed.piece, Piece::DropDownEnd(_)) {
            self.edge.after_drop_down(device);
            self.objects.restart();
            self.finish(run);
        }
    }

    /// Updates stepping and tab state across a non-glyph piece with a nonzero advance.
    fn step_gap(
        &mut self,
        device: &Device,
        (index, placed, origin): (usize, &Placed, &Origin),
        object_step: Option<Length>,
        run: Option<&mut RunBuilder>,
    ) {
        let label = std::mem::take(&mut self.after_label);
        self.after_tab = label
            || matches!(
                placed.piece,
                Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
            );
        if self.after_tab {
            self.edge.tab();
            self.edge.with_stop_nudge(
                stop_nudge(device, (origin.start, origin.own), placed) + origin.segment_rest,
            );
        } else {
            self.step_non_tab_gap(device, &placed.piece, object_step);
        }
        self.word_steps.clear_space();
        self.objects.restart();
        self.finish(run);
        self.tabs.after_gap(index, placed);
    }

    /// Takes the pending `(lead, base_italic)` carried into the first glyph of a stacked script.
    fn take_script_lead(&mut self) -> Option<(Length, Length)> {
        match std::mem::take(&mut self.script_shift) {
            ScriptShiftState::Lead(lead, italic) => Some((lead, italic)),
            other => {
                self.script_shift = other;
                None
            }
        }
    }

    /// Consumes a `Piece::ScriptPart` marker or its immediately following lead `Piece::Shift`,
    /// returning `true` when the caller should skip normal gap resetting.
    fn handle_script_gap(
        &mut self,
        device: &Device,
        placed: &Placed,
        run: Option<&mut RunBuilder>,
    ) -> bool {
        if let Piece::ScriptPart(part) = placed.piece {
            match part {
                crate::lines::ScriptPart::Lead(italic) => {
                    self.script_shift = ScriptShiftState::Pending(italic);
                }
                _ => device.on_equation_run(|| self.at_script_part(part)),
            }
            return true;
        }
        if let (ScriptShiftState::Pending(italic), Piece::Shift(lead)) =
            (self.script_shift, placed.piece)
        {
            self.script_shift = ScriptShiftState::Lead(lead, italic);
            if placed.advance != Length::ZERO {
                self.objects.restart();
                self.finish(run);
            }
            return true;
        }
        self.script_shift = ScriptShiftState::None;
        false
    }

    /// Saves, restores, or pops the base cursor across the shifts of a stacked script
    /// (`m:sSubSup`).
    fn at_script_part(&mut self, part: crate::lines::ScriptPart) {
        match part {
            crate::lines::ScriptPart::Save => {
                self.script_bases.push(ScriptBaseCursor {
                    edge: self.edge,
                    before: self.before,
                    run: self.run,
                    prev_math_delimiter: self.prev_math_delimiter,
                });
                self.script_shift = ScriptShiftState::Pending(Length::ZERO);
            }
            crate::lines::ScriptPart::Restore(italic) => {
                if let Some(saved) = self.script_bases.last().copied() {
                    self.edge = saved.edge;
                    self.before = saved.before;
                    self.run = saved.run;
                    self.prev_math_delimiter = saved.prev_math_delimiter;
                    self.prev_math_italic = italic;
                }
                self.script_shift = ScriptShiftState::Pending(italic);
            }
            crate::lines::ScriptPart::End => {
                let _ = self.script_bases.pop();
                self.script_shift = ScriptShiftState::None;
            }
            crate::lines::ScriptPart::Lead(_) => {}
        }
    }

    /// Updates list-label tracking for the next glyph, resetting step and object state at the
    /// boundary between a list label with no trailing gap (`w:suff="nothing"`) and the first body
    /// glyph after it, matching `Suffix::Tab` and `Suffix::Space`.
    fn at_label(&mut self, is_label: bool, run: Option<&mut RunBuilder>) {
        if self.after_label && !is_label {
            self.after_tab = true;
            self.edge.tab();
            self.objects.restart();
            self.finish(run);
        }
        self.after_label = is_label;
    }

    /// Ends the text object, whose glyphs are the last of `run`, and moves them to where the
    /// writer draws them.
    fn finish(&mut self, run: Option<&mut RunBuilder>) {
        if self.object.is_empty() {
            return;
        }
        let drawn = self.object.draw();
        if let Some(run) = run {
            run.redraw_last(&drawn);
        }
    }

    /// The place of a glyph whose exact place, advance and font size are `x`, `advance` and
    /// `size`, of the character `ch` with the font side `glyph_side`, where `starts` says that
    /// it starts a run of the document or of the line and `written` is the target's written
    /// width of the glyph, if any; `None`
    /// when the line keeps the PDF writer's steps. `stretch` is what a justified line adds to a
    /// space, which counts in the device's edge check but not in the written width. A glyph of
    /// right-to-left text takes the place `from_right` that its stretch gives it
    /// ([`Self::place_stretch`]). The glyph is the line's piece `index`, which the device may
    /// place as the first glyph of a footnote's reference mark ([`Self::note_mark`]). The glyph
    /// moves to where the writer draws it once its text object ends.
    fn place(
        &mut self,
        device: &Device,
        (x, advance, size, stretch): (Length, Length, Length, Length),
        ((trailing_space, glyph_ch, writer_ch), glyph_side, starts, written, extra): (
            (bool, char, char),
            FontSide,
            bool,
            Option<u16>,
            crate::grid::GlyphExtra,
        ),
        (index, from_right, per_glyph, rtl_lead): (
            usize,
            Option<Length>,
            bool,
            Option<RtlLeadCandidate>,
        ),
        run: Option<&mut RunBuilder>,
    ) -> Option<Length> {
        let last = self.last_glyph.take();
        self.after_tab = false;
        let numbers = self.numbers?;
        self.note_mark(device, index);
        let drawn = device.snap(size);
        self.edge.at_size(size, drawn);
        let place = if let Some(place) = from_right {
            place
        } else {
            // The character spacing and character-grid pitch that a glyph carries step as a
            // justified space's share does: in whole dots on their own. A glyph carries none on a
            // target that keeps them in the advance.
            // quirk: DeviceAdvance (src/quirks.rs)
            self.edge.with_extra(extra);
            self.step_word_start(is_word_space(glyph_ch));
            if let Some(dot) = self.tabs.take_start(x) {
                self.edge.with_stop_nudge(dot - x);
            }
            let place = self.edge.place(device, numbers, x, advance + stretch);
            if extra != crate::grid::GlyphExtra::NONE {
                self.edge.after_extra(extra);
            }
            place + self.last_glyph_move(device, numbers, last, (x, advance + stretch))
        } + self.shift
            + self
                .narrowing
                .map_or(Length::ZERO, |narrowing| narrowing.before(index));
        self.tabs
            .glyph(place, (x, advance), trailing_space, glyph_ch);
        if self.left_ends.moves(index) {
            // The space stands at the line's left, first in the object of its leftmost glyph.
            return Some(place);
        }
        self.rtl_lead = None;
        let object_started = self
            .objects
            .starts(writer_ch, device.writer_side(glyph_side), starts);
        if object_started {
            self.finish(run);
        }
        if per_glyph {
            self.object.set_per_glyph();
        }
        self.object.set_x_scale(self.glyph_x_scale);
        let had_left_ends = self.left_ends.before == Some(index) && from_right.is_some();
        if self.left_ends.before == Some(index)
            && let Some(stepped) = from_right
        {
            self.left_ends
                .push(device, (place, place - stepped), &mut self.object);
        }
        self.apply_rtl_lead(
            device,
            object_started,
            rtl_lead,
            (place, from_right),
            had_left_ends,
        );
        self.object.push_at(place, advance, (size, drawn), written);
        Some(place)
    }

    /// Emits (or assigns to `LeftEndSpaces`) the leading space glyph that Word for Windows writes
    /// before a shifted zero-advance mark or shifted baseline ligature at the visual-left start
    /// of a right-to-left text object.
    fn apply_rtl_lead(
        &mut self,
        device: &Device,
        object_started: bool,
        rtl_lead: Option<RtlLeadCandidate>,
        (place, from_right): (Length, Option<Length>),
        had_left_ends: bool,
    ) {
        let (Some(lead), Some(stepped)) = (rtl_lead, from_right) else {
            return;
        };
        if !object_started || (had_left_ends && !self.left_ends.spaces.is_empty()) {
            return;
        }
        let lead_at = place + (lead.slot_left - stepped);
        if !lead.shifted_mark && lead_at == place {
            return;
        }
        if had_left_ends && self.left_ends.steps_end_written {
            self.left_ends.steps_end_char = Some(lead.ch);
            self.rtl_lead = Some(if lead.shifted_mark {
                RtlLeadAction::BlankMark
            } else {
                RtlLeadAction::TakePart
            });
            return;
        }
        self.object.push_at(
            lead_at,
            lead.space.advance,
            (lead.space.size, device.snap(lead.space.size)),
            lead.space.written,
        );
        self.rtl_lead = Some(RtlLeadAction::Emit {
            ch: lead.ch,
            id: lead.space.id,
            at: lead_at,
            shifted_mark: lead.shifted_mark,
        });
    }

    /// How far the device draws the last visible glyph of a filled justified line from its
    /// steps' place, dispatching between the East Asian counted-right-edge rule and the
    /// trailing-space rule.
    fn last_glyph_move(
        &self,
        device: &Device,
        numbers: (Length, Length, Length),
        last: Option<LastGlyph>,
        (x, advance): (Length, Length),
    ) -> Length {
        match last {
            Some(LastGlyph::EastAsianEnd(end_dot)) => {
                self.east_asian_end_move(device, numbers.1, end_dot, (x, advance))
            }
            other => self.end_move(device, numbers, other),
        }
    }

    /// Moves the last visible glyph of a filled justified East Asian line without stretched
    /// spaces one dot left when its segment-counted exact right edge lies more than `limit`
    /// past the line's snapped right edge `end_dot`.
    fn east_asian_end_move(
        &self,
        device: &Device,
        limit: Length,
        end_dot: Length,
        (x, advance): (Length, Length),
    ) -> Length {
        let (exact_end, per) = self.edge.counted_right_edge(device, x, advance);
        if exact_end - i128::from(end_dot.units()) * per > i128::from(limit.units()) * per {
            -device.dots(1)
        } else {
            Length::ZERO
        }
    }

    /// How far the device draws the glyph that the steps placed last from its steps' place,
    /// when `last` holds the space after it on a filled justified line: the steps place the
    /// space from the glyph as they will, on a copy of them, and the device moves the glyph by
    /// that place and the line's own right edge ([`Device::trailing_space_move`],
    /// [`Device::justified_end_move`]). Zero without such a space.
    fn end_move(
        &self,
        device: &Device,
        numbers: (Length, Length, Length),
        last: Option<LastGlyph>,
    ) -> Length {
        let (space, after_stretched) = match last {
            Some(LastGlyph::AfterGlyph(space)) => (space, false),
            Some(LastGlyph::AfterStretched(space)) => (space, true),
            Some(LastGlyph::EastAsianEnd(_)) | None => return Length::ZERO,
        };
        let at = || {
            let mut ahead = self.edge;
            ahead.with_extra(
                crate::grid::GlyphExtra::spacing(space.spacing).with_grid_pitch(space.grid_pitch),
            );
            (space.step).place(&mut ahead, device, numbers, (space.x, space.advance))
        };
        device.trailing_space_move(at, (space.end, space.edge), after_stretched)
    }

    /// Steps one glyph of a bidi stretch in reading order at exact position `read`, returning
    /// its stepped entry and recording its edge check in `out`.
    fn step_stretch_glyph(
        &mut self,
        device: &Device,
        numbers: (Length, Length, Length),
        own_steps: bool,
        read: Length,
        glyph: &StretchGlyph,
        out: &mut RightToLeftPlaces,
    ) -> SteppedBidi {
        let is_rtl = glyph.level % 2 == 1;
        // A glyph's own span excludes its trailing extras (character spacing, grid pitch, and
        // justified stretch where `after_extra` adds it separately to `pending`); a right-to-left
        // glyph with room in its line can also take its font-table rightward move into its span.
        let spanned = if is_rtl {
            let moved = if glyph.advance == Length::ZERO {
                Length::ZERO
            } else {
                device.right_to_left_span_move(glyph.right)
            };
            glyph.advance
                - glyph.spacing
                - glyph.grid_pitch
                - moved
                - if own_steps {
                    glyph.stretch
                } else {
                    Length::ZERO
                }
        } else {
            glyph.advance - glyph.spacing - glyph.grid_pitch - glyph.stretch
        };
        let own = device.snap(spanned + numbers.0) + glyph.device.widens(device, numbers.0);
        let mut stepped_device = glyph.device;
        let extra = crate::grid::GlyphExtra::of(glyph.stretch, glyph.spacing)
            .with_grid_pitch(glyph.grid_pitch);
        if is_rtl {
            (stepped_device.measured, stepped_device.without_bias) = device.right_to_left_step(
                &mut self.edge,
                (glyph.device.measured, glyph.device.without_bias),
            );
        }
        self.step_word_start(glyph.is_space);
        self.edge.with_extra(extra);
        self.edge
            .with_counted_share(self.share_excesses.get(glyph.piece).copied().flatten());
        let at = stepped_device.place(&mut self.edge, device, numbers, (read, glyph.advance));
        out.check(glyph.piece, self.edge.take_checked());
        if extra != crate::grid::GlyphExtra::NONE {
            self.edge.after_extra(extra);
        }
        SteppedBidi {
            piece: glyph.piece,
            is_rtl,
            at,
            own,
            legacy_dash: glyph.legacy_dash,
        }
    }

    /// Visual right edge `end` and final reading-order slot end `tail_end` for a stepped bidi
    /// stretch whose final glyph stepped at `(last, width)` with exact end `read` and trailing
    /// extra `pending`.
    fn stretch_ends(
        &self,
        device: &Device,
        numbers: (Length, Length, Length),
        next: After,
        last_stretched: bool,
        (read, last, width, pending): (Length, Length, Length, Length),
    ) -> (Length, Length) {
        let end = match (next, self.word_steps) {
            // On a script-justified last line (`WordSteps::Forward`), the paragraph mark and a
            // trailing space ending the line anchor the stretch at the margin: in an LTR
            // paragraph the stretch is anchored on its visual left and extends rightward to its
            // stepped end; in an RTL paragraph its visual right edge stays at `device.snap(read)`.
            (After::Mark | After::Glyph(_, _, true), WordSteps::Forward { ltr, .. }) => {
                if ltr {
                    last + width + pending
                } else {
                    device.snap(read)
                }
            }
            // A space at the end of the paragraph after the stretch in reading order ends it as
            // the paragraph mark does, on a line that is not centered, where the device says so.
            (After::Glyph(_, _, true), _) if self.trailing_space_on_dot => device.snap(read),
            (After::Glyph(advance, after, _), _) => {
                let mut ahead = self.edge;
                after.place(&mut ahead, device, numbers, (read, advance))
            }
            // The paragraph mark goes to the nearest dot of its exact place.
            (After::Mark, _) => device.snap(read),
            // A tab stop at the stretch's visual right edge snaps from the column's exact right
            // edge on right-edge-anchored RTL lines, invariant to `aligned_start` shifts.
            (After::Tab, _) => device.right_to_left_tab_stop(read, self.rtl_tab_anchor),
            // A stretched space of a right-to-left run in a left-to-right paragraph spans its
            // share on its own (`last + width + pending`), as the step to a glyph after it would
            // count it; otherwise the stretch's visual right edge ends where the line's own steps
            // end (`EdgeSteps::end`), matching `aligned_start`.
            (After::Other, _) => {
                if last_stretched {
                    last + width + pending
                } else {
                    self.edge
                        .end(device, read)
                        .unwrap_or(last + width + pending)
                }
            }
        };
        let tail_end = match (next, self.word_steps) {
            (After::Mark | After::Tab | After::Other, WordSteps::Off) if !last_stretched => self
                .edge
                .end(device, read)
                .unwrap_or(last + width + pending),
            (After::Glyph(..), _) => end,
            _ => last + width + pending,
        };
        (end, tail_end)
    }

    /// Steps one glyph of an RTL stretch with zero space stretch during the natural pre-pass,
    /// returning `(at, own, unstretched_adv)`.
    fn step_rtl_natural_glyph(
        dry_edge: &mut crate::grid::EdgeSteps,
        device: &Device,
        numbers: (Length, Length, Length),
        unstretched_read: Length,
        glyph: &StretchGlyph,
    ) -> (Length, Length, Length) {
        let unstretched_adv = glyph.advance - glyph.stretch;
        let is_rtl = glyph.level % 2 == 1;
        let spanned = if is_rtl {
            let moved_span = if glyph.advance == Length::ZERO {
                Length::ZERO
            } else {
                device.right_to_left_span_move(glyph.right)
            };
            unstretched_adv - glyph.spacing - glyph.grid_pitch - moved_span
        } else {
            unstretched_adv - glyph.spacing - glyph.grid_pitch
        };
        let own = device.snap(spanned + numbers.0) + glyph.device.widens(device, numbers.0);
        let mut stepped_device = glyph.device;
        if is_rtl {
            (stepped_device.measured, stepped_device.without_bias) = device
                .right_to_left_step(dry_edge, (glyph.device.measured, glyph.device.without_bias));
        }
        let extra = crate::grid::GlyphExtra::of(Length::ZERO, glyph.spacing)
            .with_grid_pitch(glyph.grid_pitch);
        dry_edge.with_extra(extra);
        let at = stepped_device.place(
            dry_edge,
            device,
            numbers,
            (unstretched_read, unstretched_adv),
        );
        if extra != crate::grid::GlyphExtra::NONE {
            dry_edge.after_extra(extra);
        }
        (at, own, unstretched_adv)
    }

    /// Computes exact whole-dot space stretch overrides for a pre-Mode-15 script-justified RTL
    /// stretch (`WordSteps::DeviceSpaces`): front-loads `D % N` extra dots in reading order when
    /// `D >= 0`, or absorbs device-grid overflow word-by-word up to each word's positive device
    /// drift when `D < 0`.
    fn rtl_script_justified_stretches(
        &self,
        device: &Device,
        numbers: (Length, Length, Length),
        (first_x, moved): (Length, Length),
        reading: &[(usize, &StretchGlyph)],
    ) -> Vec<Option<Length>> {
        if !matches!(self.word_steps, WordSteps::DeviceSpaces)
            || !reading
                .iter()
                .any(|(_, glyph)| glyph.stretch != Length::ZERO)
        {
            return Vec::new();
        }
        let start_read = first_x + moved;
        let mut dry_edge = self.edge;
        let mut unstretched_read = start_read;
        let mut exact_read = start_read;
        let mut spaces = Vec::new();
        let mut first_at = None;
        let mut last_at = start_read;
        let mut last_own = Length::ZERO;
        for (pos, &(_, glyph)) in reading.iter().enumerate() {
            let (at, own, unstretched_adv) = Self::step_rtl_natural_glyph(
                &mut dry_edge,
                device,
                numbers,
                unstretched_read,
                glyph,
            );
            first_at.get_or_insert(at);
            unstretched_read += unstretched_adv;
            exact_read += glyph.advance;
            last_at = at;
            last_own = own;
            if glyph.stretch != Length::ZERO {
                let mut probe = dry_edge;
                let after_dot = probe.place(device, numbers, unstretched_read, Length::ZERO);
                spaces.push((pos, after_dot, unstretched_read));
            }
        }
        let Some(first_at) = first_at else {
            return Vec::new();
        };
        let pending = dry_edge.pending_extra(device);
        let natural_span = (last_at + last_own + pending) - first_at;
        let start_dot = if moved == Length::ZERO {
            first_at
        } else {
            device.snap(first_x)
        };
        let end_dot = device.snap(exact_read - moved);
        let total_dots = device.count((end_dot - start_dot) - natural_span, Rounding::HalfUp);
        let dots = script_justified_space_dots(device, total_dots, &spaces, true);
        let mut out = vec![None; reading.len()];
        for (&(pos, _, _), &extra_dots) in spaces.iter().zip(&dots) {
            if let Some(slot) = out.get_mut(pos) {
                *slot = Some(device.dots(extra_dots));
            }
        }
        out
    }

    /// Places the glyphs of a bidi stretch (right-to-left text and any embedded left-to-right
    /// runs at bidi level `>= 1` within it), given in visual order from the left, into `out` by
    /// the index of their pieces. The line's steps run in reading order: they sort the stretch's
    /// glyphs by logical index, step each glyph at the exact place that the text before it in
    /// reading order gives (starting from [`Device::right_to_left_origin`] when the stretch
    /// starts the line's steps), and continue on from the stretch's last glyph to the text after
    /// it. Both right-to-left and embedded left-to-right glyphs pass their character spacing,
    /// character-grid pitch, justified shares, and reading-order counted share excesses through
    /// [`crate::grid::GlyphExtra`] and [`crate::grid::EdgeSteps::with_counted_share`]; each
    /// right-to-left glyph steps as [`Device::right_to_left_step`] says and excludes its trailing
    /// character spacing and grid pitch from its own mirrored span, while embedded left-to-right
    /// glyphs keep left-to-right device widths and bias.
    /// The stepped slots are then laid out in visual order from `end` leftward
    /// ([`place_stepped_stretch`]).
    fn place_stretch(&mut self, device: &Device, stretch: &Stretch, out: &mut RightToLeftPlaces) {
        let glyphs = &stretch.glyphs;
        let (Some(numbers), Some(first)) = (self.numbers, glyphs.first()) else {
            return;
        };
        let own_steps = device.ends_right_to_left_at_edge();
        // A stretch that starts the line's steps counts its exact places from where the device
        // says (quirk: RightToLeftCount); the steps go back to its own places after it.
        let moved = self
            .edge
            .when_starting(device.right_to_left_origin(first.x) - first.x);
        let mut step_read = first.x + moved;
        let mut exact_read = first.x + moved;
        let mut reading: Vec<(usize, &StretchGlyph)> = glyphs.iter().enumerate().collect();
        reading.sort_by_key(|&(_, glyph)| glyph.logical);
        let rtl_overrides =
            self.rtl_script_justified_stretches(device, numbers, (first.x, moved), &reading);
        let mut stepped = Vec::with_capacity(reading.len());
        let mut visual_to_stepped = vec![0usize; glyphs.len()];
        for (pos, &(visual_idx, glyph)) in reading.iter().enumerate() {
            let entry = if let Some(over) = rtl_overrides.get(pos).copied().flatten() {
                let adjusted = StretchGlyph {
                    advance: glyph.advance - glyph.stretch + over,
                    stretch: over,
                    ..*glyph
                };
                let e =
                    self.step_stretch_glyph(device, numbers, own_steps, step_read, &adjusted, out);
                step_read += adjusted.advance;
                e
            } else {
                let e = self.step_stretch_glyph(device, numbers, own_steps, step_read, glyph, out);
                step_read += glyph.advance;
                e
            };
            exact_read += glyph.advance;
            if let Some(slot) = visual_to_stepped.get_mut(visual_idx) {
                *slot = stepped.len();
            }
            stepped.push(entry);
        }
        let left_ends = self.step_left_end_spaces(device, (numbers, own_steps), step_read, glyphs);
        self.edge.move_exact(exact_read - step_read - moved);
        exact_read -= moved;
        let Some(last_stepped) = stepped.last() else {
            return;
        };
        let (last, width) = (last_stepped.at, last_stepped.own);
        let pending = self.edge.pending_extra(device);
        let last_stretched = reading
            .last()
            .is_some_and(|(_, glyph)| glyph.stretch != Length::ZERO && glyph.level % 2 == 1);
        let (end, tail_end) = self.stretch_ends(
            device,
            numbers,
            stretch.next,
            last_stretched,
            (exact_read, last, width, pending),
        );
        if matches!(stretch.next, After::Mark) {
            self.rtl_mark_end = Some(end);
        }
        let excess_dots =
            self.rtl_far_edge
                .take()
                .zip(stepped.first())
                .map_or(0, |(far_edge, first)| {
                    let stretch_left = end - (tail_end - first.at);
                    let past = device.count(far_edge - stretch_left, crate::grid::Rounding::HalfUp);
                    past - past.signum()
                });
        let left = place_stepped_stretch(
            device,
            &stepped,
            &visual_to_stepped,
            (end, tail_end),
            excess_dots,
            out,
        );
        if let Some((stepped, after)) = left_ends {
            self.left_ends
                .place_from(device, (left, tail_end), (&stepped, after));
        }
    }

    /// The steps of the line's spaces at its end that stand at its left ([`LeftEndSpaces`]), in
    /// reading order, where the stretch of `glyphs` holds the glyph that they stand before: on
    /// from the stretch's last glyph in reading order, whose exact end is `read`, on a copy of
    /// the line's steps, which go on without them, and the dot where their exact end lies on
    /// the steps. `None` for another stretch.
    fn step_left_end_spaces(
        &mut self,
        device: &Device,
        (numbers, own_steps): ((Length, Length, Length), bool),
        mut read: Length,
        glyphs: &[StretchGlyph],
    ) -> Option<(Vec<SteppedBidi>, Option<Length>)> {
        let holds = self
            .left_ends
            .before
            .is_some_and(|before| glyphs.iter().any(|glyph| glyph.piece == before));
        if !holds {
            return None;
        }
        let (edge, word_steps) = (self.edge, self.word_steps);
        let mut checks = RightToLeftPlaces::of(0);
        let spaces = std::mem::take(&mut self.left_ends.spaces);
        let stepped = spaces
            .iter()
            .map(|space| {
                let glyph = &space.stepped;
                let entry =
                    self.step_stretch_glyph(device, numbers, own_steps, read, glyph, &mut checks);
                read += glyph.advance;
                entry
            })
            .collect();
        let after = (!spaces.is_empty())
            .then(|| self.edge.end(device, read))
            .flatten();
        self.left_ends.spaces = spaces;
        (self.edge, self.word_steps) = (edge, word_steps);
        Some((stepped, after))
    }

    /// What the edge check found at the glyph that comes next, and where its steps start
    /// (`None` unless the glyph is `stepped`, by the line's steps from the left), or `right`,
    /// what the steps of its right-to-left stretch found, for the record of the drawn glyph.
    fn records(
        &mut self,
        stepped: bool,
        right: Option<crate::grid::EdgeCheck>,
    ) -> (Option<crate::grid::EdgeCheck>, Option<Length>) {
        let checked = self.edge.take_checked().filter(|_| stepped).or(right);
        (checked, self.edge.take_start_place().filter(|_| stepped))
    }

    /// The drawn places between which the leader of the tab `placed`, the line's piece `index`
    /// with the exact span `(x, width)`, fills its cells: the dot that the device gives the tab
    /// as it gives a glyph whose exact place and advance are the tab's, after the glyphs before
    /// it and with the edge check, and the dot that the first glyph after the tab takes, as
    /// [`Self::place`] gives it. With no glyph after a tab to a right or a center stop, and
    /// after a tab to a left stop, that dot is the stop's: the device converts the stop's
    /// distance from the column's edge as it converts a line's start ([`stop_end_nudge`]).
    /// `None` where the line keeps the PDF writer's steps.
    fn leader_ends(
        &self,
        device: &Device,
        (index, placed, origin): (usize, &Placed, &Origin),
        (x, width): (Length, Length),
    ) -> Option<(Length, Length)> {
        let numbers = self.numbers?;
        // The tab takes its dot on a copy of the steps: the line's own steps do not place the
        // tab, and the glyph after it starts them again.
        let mut edge = self.edge;
        let start = edge.place(device, numbers, x, width);
        let end = self.tabs.start_of(index).unwrap_or_else(|| {
            let nudge = stop_end_nudge(device, (origin.start, origin.own), placed);
            device.snap(x + width + nudge + origin.segment_rest)
        });
        Some((start + self.shift, end + self.shift))
    }

    /// The place of a leader character, as [`Self::place`] gives it, where `starts` alone
    /// says whether the character starts a text object: the writer's rules for the objects of
    /// text, such as a hyphen-minus drawn alone, do not cut a leader.
    fn place_leader(
        &mut self,
        device: &Device,
        (x, advance, size): (Length, Length, Length),
        (starts, written): (bool, Option<u16>),
        run: Option<&mut RunBuilder>,
    ) -> Option<Length> {
        let numbers = self.numbers?;
        let drawn = device.snap(size);
        self.edge.at_size(size, drawn);
        let place = self.edge.place(device, numbers, x, advance) + self.shift;
        if starts {
            self.finish(run);
        }
        self.object.push_at(place, advance, (size, drawn), written);
        Some(place)
    }
}

/// Line-wide marks from reading-order counting of right-to-left stretches
/// (`Layout::right_to_left_object_marks`), one entry per piece of the line.
struct RtlObjectMarks {
    /// Pieces inside a right-to-left stretch counted in reading order.
    reading_order: Vec<bool>,
    /// Pieces where a visual object starts after a full reading-order object.
    full: Vec<bool>,
    /// Pieces where a visual object starts at the leftmost space of a reading-order leading
    /// space-only object.
    after_spaces: Vec<bool>,
}

impl RtlObjectMarks {
    fn of(len: usize) -> Self {
        Self {
            reading_order: vec![false; len],
            full: vec![false; len],
            after_spaces: vec![false; len],
        }
    }

    fn tell(&self, index: usize, objects: &mut grid::TextObjects) {
        if self.reading_order.get(index) == Some(&true) {
            objects.reading_order_spaces();
        }
        if self.full.get(index) == Some(&true) {
            objects.fill();
        }
        if self.after_spaces.get(index) == Some(&true) {
            objects.after_spaces();
        }
    }
}

/// Where the PDF writer starts text objects on a line beside the starts that the line's drawing
/// finds glyph by glyph (`Layout::object_marks`), one mark for each piece of the line.
struct ObjectMarks {
    /// Reading-order object starts for stretches of right-to-left text.
    rtl: RtlObjectMarks,
    /// The glyphs of the objects that the writer writes glyph by glyph.
    off_baseline: Vec<bool>,
    /// The equation kind of each piece's glyph ([`Device::writer_equation_kind`]), `Open` for a
    /// piece without a glyph.
    kinds: Vec<grid::EquationKind>,
}

impl ObjectMarks {
    /// Whether piece `index` lies in an off-baseline right-to-left text object drawn with
    /// relative `TD` moves from its single `Tm` start (`TextObject::set_per_glyph`).
    fn is_off_baseline(&self, index: usize) -> bool {
        self.off_baseline.get(index) == Some(&true)
    }

    /// Tells the trace's object tracker (`trace`) and the line's object tracker (`drawn`) what
    /// the marks say of piece `index`: both learn the reading-order object starts
    /// ([`RtlObjectMarks::tell`]) and the equation kind of the piece's glyph
    /// ([`grid::TextObjects::equation_kind`]), and `trace` records each glyph of an off-baseline
    /// right-to-left object as its own `TD` start ([`grid::TextObjects::alone_off_baseline`]).
    fn tell(&self, index: usize, trace: &mut grid::TextObjects, drawn: &mut grid::TextObjects) {
        self.rtl.tell(index, trace);
        self.rtl.tell(index, drawn);
        let kind = (self.kinds.get(index).copied()).unwrap_or(grid::EquationKind::Open);
        trace.equation_kind(kind);
        drawn.equation_kind(kind);
        if self.is_off_baseline(index) {
            trace.alone_off_baseline();
        }
    }
}

/// What the count of text objects of [`off_baseline_marks`] takes of a piece of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObjectPiece {
    /// A tab with a face, which ends the line's open run as well as its text object.
    Tab,
    /// Another piece that the line does not draw as a glyph, which ends the text object.
    Gap,
    /// A glyph that the line draws.
    Glyph(ObjectGlyph),
    /// A later part of a ligature, which joins the glyph before it ([`LigatureParts::take`]): in
    /// right-to-left text, as `in_rtl` says, always, and else when a run of the line is open.
    /// A part that joins nothing is drawn as `glyph`.
    Part { in_rtl: bool, glyph: ObjectGlyph },
}

/// What the count of text objects takes of a glyph of a line ([`ObjectPiece::Glyph`] and
/// [`ObjectPiece::Part`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ObjectGlyph {
    /// The glyph's face; a glyph of another face than the one before starts a run of the line.
    face: FaceIndex,
    /// The character and the font side that the writer counts.
    ch: char,
    side: FontSide,
    /// Whether the glyph lies in right-to-left text that the line's steps take so.
    right_to_left: bool,
    /// Whether the glyph starts a run of the document or a text piece.
    text_start: bool,
    /// The language of the glyph's text, when it has one.
    language: Option<LanguageId>,
    /// The glyph's equation kind ([`Device::writer_equation_kind`]).
    equation: grid::EquationKind,
    /// Whether the writer writes the glyph's object glyph by glyph because of it
    /// ([`Device::object_per_glyph`]).
    off: bool,
}

/// The run of the line that the count of text objects of [`off_baseline_marks`] keeps open:
/// its face, which a tab or another face ends, and the language of its text, where the writer
/// ends a text object when it changes, as the line's drawing does.
#[derive(Clone, Copy, Debug, Default)]
struct OpenRun {
    face: Option<FaceIndex>,
    language: Option<LanguageId>,
}

impl OpenRun {
    /// Takes `glyph` into the run, and says whether it starts a run of the line, at another
    /// face than the run's, or the text of another language.
    fn take(&mut self, glyph: &ObjectGlyph) -> bool {
        let same_face = self.face == Some(glyph.face);
        let starts = !same_face || language_parts::changes(self.language, glyph.language);
        self.language = if same_face {
            glyph.language.or(self.language)
        } else {
            glyph.language
        };
        self.face = Some(glyph.face);
        starts
    }
}

/// For each of a line's `pieces`, whether it lies in a text object that the writer writes
/// glyph by glyph because one of its glyphs is `off`: the objects that the writer starts
/// otherwise, as the line's drawing starts them ([`grid::TextObjects::starts`]), where
/// `rtl_marks` supplies reading-order full-object and leading-space starts. A glyph starts a
/// run of the document or of the line at the line's start, after a tab, at another face, at
/// another language, and where [`visual_start`] says so.
fn off_baseline_marks(pieces: &[ObjectPiece], rtl_marks: &RtlObjectMarks) -> Vec<bool> {
    let mut marks = vec![false; pieces.len()];
    let mut objects = grid::TextObjects::default();
    let mut object: Vec<usize> = Vec::new();
    let mut off = false;
    let mut open = OpenRun::default();
    let mut before: Option<(bool, bool)> = None;
    for (index, piece) in pieces.iter().enumerate() {
        let glyph = match *piece {
            ObjectPiece::Tab => {
                open = OpenRun::default();
                objects.restart();
                continue;
            }
            ObjectPiece::Gap => {
                objects.restart();
                continue;
            }
            ObjectPiece::Part { in_rtl, glyph } if in_rtl || open.face.is_some() => {
                off |= glyph.off;
                continue;
            }
            ObjectPiece::Glyph(glyph) | ObjectPiece::Part { glyph, .. } => glyph,
        };
        let starts =
            open.take(&glyph) || visual_start(glyph.text_start, glyph.right_to_left, before);
        before = Some((glyph.right_to_left, glyph.text_start));
        rtl_marks.tell(index, &mut objects);
        objects.equation_kind(glyph.equation);
        if objects.starts(glyph.ch, glyph.side, starts) {
            mark_object(&mut marks, &mut object, std::mem::take(&mut off));
        }
        object.push(index);
        off |= glyph.off;
    }
    mark_object(&mut marks, &mut object, off);
    marks
}

/// Marks each piece of `object`, the pieces of one text object, in `marks` when `off` says
/// that the writer writes each of its glyphs alone, and empties `object` for the next one.
fn mark_object(marks: &mut [bool], object: &mut Vec<usize>, off: bool) {
    for index in object.drain(..) {
        if let Some(mark) = marks.get_mut(index).filter(|_| off) {
            *mark = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use f_office_units::Length;

    use super::{EdgeGlyphs, RunBuilder, stop_nudge};
    use crate::grid::{Device, Exact};
    use crate::lines::{Piece, Placed};
    use crate::text::FaceIndex;

    /// The letters a to e, a space after each of the widths `widths` in turn (the last one
    /// trailing), each letter 50 wide.
    fn spaced_line(widths: [i64; 5]) -> crate::lines::Line {
        crate::lines::Line {
            placed: "a b c d e "
                .chars()
                .enumerate()
                .map(|(index, ch)| Placed {
                    piece: Piece::Glyph(crate::text::Glyph::plain(FaceIndex::nth(0), ch)),
                    x: Length::ZERO,
                    advance: Length::from_units(if ch == ' ' {
                        widths.get(index / 2).copied().unwrap_or(0)
                    } else {
                        50
                    }),
                    leader: None,
                    tab: None,
                })
                .collect(),
            ..crate::lines::Line::default()
        }
    }

    /// The departures of the spaces of a line of [`spaced_line`] from the equal share `each`.
    fn space_departures(
        line: &crate::lines::Line,
        each: i64,
        share: crate::quirks::StretchedSpaceShare,
    ) -> Vec<i64> {
        let quirks = crate::profile::Profile::base().with_variant(share).quirks();
        let found = crate::layout::decisions::width_first_share(&quirks, || {
            super::width_departures(
                line,
                super::VisualOrder::ltr(line),
                Length::from_units(each),
                |_| Length::ZERO,
            )
        })
        .unwrap_or_default();
        (0..line.placed.len())
            .filter(|index| index % 2 == 1)
            .map(|index| found.get(index).map_or(0, |d| d.units()))
            .collect()
    }

    #[test]
    fn a_cell_reaches_past_the_next_place_by_what_the_next_piece_gives_up_before_it() {
        // The letters of a line of `spaced_line`, each 50 wide, the spaces 30 wide.
        let line = spaced_line([30; 5]);
        let at = |x: i64, after: i64| (Length::from_units(x), Length::from_units(after));
        // The letter b at 60 lies 20 before the end of the cell of the space before it, at 80, as
        // a mark that gives up its blank half before its place does: the cell reaches 20 past.
        let pulled = [at(0, 0), at(50, 0), at(60, 0)];
        assert_eq!(
            super::cell_past(&line, &pulled, (1, 2)),
            Length::from_units(20)
        );
        // Where the line's share of its room after the space, 50, lies in the space's cell, the
        // cell ends at the next place and reaches nothing past it.
        let shared = [at(0, 0), at(50, 50), at(130, 0)];
        assert_eq!(super::cell_past(&line, &shared, (1, 2)), Length::ZERO);
        // Where something lies between the cell and the next place outside the cell, such as an
        // automatic space that the device steps on its own, the cell reaches nothing past it.
        let apart = [at(0, 0), at(50, 0), at(90, 0)];
        assert_eq!(super::cell_past(&line, &apart, (1, 2)), Length::ZERO);
    }

    #[test]
    fn legacy_kerned_spaces_target_nominal_stretch_and_shrink_bounds() {
        // Four stretched spaces of nominal width 100 (indices 1, 3, 5, 7) plus a trailing space
        // (index 9): spaces 0 and 2 are unkerned (advance 100), spaces 1 and 3 carry legacy pair
        // kerning of -20 (advance 80).
        let mut line = spaced_line([100, 80, 100, 80, 100]);
        for index in [3, 7] {
            if let Piece::Glyph(ref mut glyph) = line.placed[index].piece {
                glyph.kerning = Length::from_units(-20);
            }
        }
        let run = |each: i64| -> Vec<i64> {
            let found = super::width_departures(
                &line,
                super::VisualOrder::ltr(&line),
                Length::from_units(each),
                |piece| match piece {
                    Piece::Glyph(glyph) => glyph.kerning,
                    _ => Length::ZERO,
                },
            );
            [1, 3, 5, 7, 9]
                .into_iter()
                .map(|index| found.get(index).map_or(0, |d| d.units()))
                .collect()
        };
        // Partial stretch (free = 120, rooms = 50, 70, 50, 70 -> shares 25, 35 -> dep -5, +5).
        assert_eq!(run(30), [-5, 5, -5, 5, 0]);
        // Saturated stretch (free = 400 >= 240 -> shares 90, 110 -> final widths 190 and 190).
        assert_eq!(run(100), [-10, 10, -10, 10, 0]);
        // Partial shrink (free = -24, rooms = 25, 5, 25, 5 -> shares -10, -2 -> dep -4, +4).
        assert_eq!(run(-6), [-4, 4, -4, 4, 0]);
        // Saturated shrink (free = -60 -> shares -25, -5 -> final widths 75 and 75).
        assert_eq!(run(-15), [-10, 10, -10, 10, 0]);
    }

    #[test]
    fn east_asian_gap_spread_and_width_departures_agree_on_legacy_kerned_space_cap() {
        // Four stretched spaces of nominal width 300 (indices 1, 3, 5, 7) plus a trailing space:
        // spaces at 1 and 5 are unkerned (advance 300, stretch room 150), spaces at 3 and 7 carry
        // legacy kerning -60 (advance 240, stretch room 210), and two full-width glyphs at the end
        // (indices 8 and 9) provide one inner full-width gap so East Asian gap spread is active.
        let mut line = spaced_line([300, 240, 300, 240, 300]);
        for index in [3, 7] {
            if let Piece::Glyph(ref mut glyph) = line.placed[index].piece {
                glyph.kerning = Length::from_units(-60);
            }
        }
        if let Piece::Glyph(ref mut glyph) = line.placed[8].piece {
            glyph.ch = '永';
        }
        let second_cjk = line.placed[8];
        line.placed.insert(9, second_cjk);
        let legacy = |piece: Piece| match piece {
            Piece::Glyph(glyph) => glyph.kerning,
            _ => Length::ZERO,
        };
        // Total Phase-1 stretch room is 2 * (150 + 210) = 720 (not 540 from kerned advances).
        let (auto, gap, space_spread) = super::super::shift::east_asian_gap_spread(
            &line,
            Length::from_units(770),
            None,
            crate::text::Faces::EMPTY,
            legacy,
        );
        // 50 units spill past the 720 cap across 1 full-width gap + 4 spaces = 5 Phase-3 shares
        // (10 each), so spaces receive 720 + 4 * 10 = 760 in total.
        assert_eq!(
            (auto, gap.width, space_spread),
            (
                super::super::shift::AutoSpaceSpread::default(),
                Length::from_units(10),
                Some(Length::from_units(760)),
            )
        );
        // At exact Phase-1 saturation (720 total, 180 each), writer departures bring every space
        // to the same 1.5x nominal width (300 + 150 = 450 and 240 + 210 = 450).
        let each = Length::from_units(180);
        let departures =
            super::width_departures(&line, super::VisualOrder::ltr(&line), each, legacy);
        let widths: Vec<i64> = [1, 3, 5, 7]
            .into_iter()
            .map(|i| (line.placed[i].advance + each + departures[i]).units())
            .collect();
        assert_eq!(widths, [450, 450, 450, 450]);
    }

    /// Under `StretchedSpaceShare::WidthFirst`, the stretched spaces of a justified line first
    /// take shares in proportion to their widths, up to half of each width, and then equal
    /// parts, whether they stretch or shrink; the departures from the equal share sum to 0 over
    /// the line. Spaces of one width, `Equal` and the trailing space take none.
    #[test]
    fn shares_the_free_space_by_the_widths_of_the_stretched_spaces_up_to_half_of_each() {
        use crate::quirks::StretchedSpaceShare::{Equal, WidthFirst};
        // Spaces of 100 after a and c, of 200 after b and d, and a trailing space of 200.
        let two = spaced_line([100, 200, 100, 200, 200]);
        // A free space of 4 × 30 = 120, below half of the widths' 600: in proportion, 20 and 40.
        assert_eq!(
            space_departures(&two, 30, WidthFirst),
            [-10, 10, -10, 10, 0]
        );
        // A free space of 4 × 300 = 1,200: half of each width, 50 and 100, then 225 each.
        assert_eq!(
            space_departures(&two, 300, WidthFirst),
            [-25, 25, -25, 25, 0]
        );
        // The sums up to each space round to whole half-EMUs: -2.33, -4.67, -2.33 and 0 give
        // -2, -5, -2 and 0.
        let paired = spaced_line([100, 100, 200, 200, 200]);
        assert_eq!(space_departures(&paired, 7, WidthFirst), [-2, -3, 3, 2, 0]);
        assert_eq!(space_departures(&two, 300, Equal), [0; 5]);
        // Spaces that shrink by 4 × 30 = 120 in all: the narrow spaces shrink 20, the wide 40.
        assert_eq!(
            space_departures(&two, -30, WidthFirst),
            [10, -10, 10, -10, 0]
        );
        // A shrink of 4 × 300 = 1,200: half of each width, then the rest in equal parts.
        assert_eq!(
            space_departures(&two, -300, WidthFirst),
            [25, -25, 25, -25, 0]
        );
        let one = spaced_line([150, 150, 150, 150, 150]);
        assert_eq!(space_departures(&one, 300, WidthFirst), [0; 5]);
    }

    #[test]
    fn pre_mode15_east_asian_water_fills_x_avg_char_width_deficits_first() {
        // Four stretched spaces: two with deficit 200 (avg 400 - adv 200) and two with deficit
        // 100 (avg 200 - adv 100), plus a trailing space.
        let mut line = spaced_line([200, 100, 200, 100, 200]);
        for index in [1, 5] {
            if let Piece::Glyph(ref mut glyph) = line.placed[index].piece {
                glyph.face = FaceIndex::nth(1);
            }
        }
        let avg = |piece: Piece| match piece {
            Piece::Glyph(g) if g.face == FaceIndex::nth(1) => Some(Length::from_units(400)),
            Piece::Glyph(_) => Some(Length::from_units(200)),
            _ => None,
        };
        let deps = |each: i64| -> Vec<i64> {
            let found = super::average_width_departures(
                &line,
                super::VisualOrder::ltr(&line),
                Length::from_units(each),
                avg,
            );
            [1, 3, 5, 7]
                .into_iter()
                .map(|i| found.get(i).copied().unwrap_or_default().units())
                .collect()
        };
        // Partial water-fill: total spread 4 × 30 = 120 <= 2 × 100 goes entirely to the two
        // larger-deficit spaces (+60 each -> departure +30), leaving smaller-deficit spaces at 0
        // (departure -30).
        assert_eq!(deps(30), [30, -30, 30, -30]);
        // Saturated water-fill: total spread 4 × 100 = 400 first gives +100 to each of the two
        // larger-deficit spaces (200 total), then splits the remaining 200 equally (+50 each):
        // shares are [150, 50, 150, 50] -> departures [+50, -50, +50, -50].
        assert_eq!(deps(100), [50, -50, 50, -50]);
        // Non-positive spread takes no departures.
        assert_eq!(deps(0), [0, 0, 0, 0]);
        assert_eq!(deps(-30), [0, 0, 0, 0]);
    }

    #[test]
    fn a_footnote_mark_assigns_roles_by_glyph_count_without_absorbing_preceding_same_face() {
        use crate::lines::{Line, NoteNumber};
        use crate::text::Glyph;
        // Text in face 0, a same-face superscript space in face 1 followed by a two-digit mark
        // in face 1, a custom mark (count 0), then a one-digit mark in face 0: each auto-numbered
        // footnote mark spans only its own glyph count and never absorbs a preceding same-face
        // glyph or custom-mark text.
        let pieces = [
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'a')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(1), ' ')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(1), '1')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(1), '2')),
            Piece::Note(NoteNumber::of_index(0), 2),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), '*')),
            Piece::Note(NoteNumber::of_index(1), 0),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), '3')),
            Piece::Note(NoteNumber::of_index(2), 1),
        ];
        let line = Line {
            placed: pieces
                .iter()
                .map(|&piece| Placed {
                    piece,
                    x: Length::ZERO,
                    advance: Length::ZERO,
                    leader: None,
                    tab: None,
                })
                .collect(),
            ..Line::default()
        };
        let starts = super::note_mark_starts(&line);
        assert_eq!(
            starts,
            [
                super::MarkRole::None,
                super::MarkRole::None,
                super::MarkRole::NoteRefStart,
                super::MarkRole::NoteMarkGlyph,
                super::MarkRole::None,
                super::MarkRole::None,
                super::MarkRole::None,
                super::MarkRole::NoteRefStart,
                super::MarkRole::None,
            ]
        );
    }

    #[test]
    fn endnote_and_footnote_own_marks_assign_start_and_step_roles_by_glyph_count() {
        use crate::lines::Line;
        use crate::text::Glyph;
        let pieces = [
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'a')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'i')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'v')),
            Piece::Endnote(2),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'x')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'i')),
            Piece::EndnoteMarkEnd(2),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), '1')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), '0')),
            Piece::NoteMarkEnd(2),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'D')),
            Piece::Glyph(Glyph::plain(FaceIndex::nth(0), 'C')),
            Piece::DropDownEnd(2),
        ];
        let line = Line {
            placed: pieces
                .iter()
                .map(|&piece| Placed {
                    piece,
                    x: Length::ZERO,
                    advance: Length::ZERO,
                    leader: None,
                    tab: None,
                })
                .collect(),
            ..Line::default()
        };
        assert_eq!(
            super::note_mark_starts(&line),
            [
                super::MarkRole::None,
                super::MarkRole::NoteRefStart,
                super::MarkRole::NoteMarkGlyph,
                super::MarkRole::None,
                super::MarkRole::NoteMarkGlyph,
                super::MarkRole::NoteMarkGlyph,
                super::MarkRole::None,
                super::MarkRole::NoteMarkGlyph,
                super::MarkRole::NoteMarkGlyph,
                super::MarkRole::None,
                super::MarkRole::DropDownStart,
                super::MarkRole::DropDownGlyph,
                super::MarkRole::None,
            ]
        );
    }

    #[test]
    fn the_text_after_a_left_tab_lands_on_the_dot_of_its_stop_past_the_column_edge() {
        use crate::props::TabKind;
        use crate::quirks::LineStartHalves;
        let plain = Device::per_inch(600).unwrap();
        let device = Device::per_inch_with(600, |p| p.with_variant(LineStartHalves::FixedPoint));
        let twips = |t: i64| Length::from_twips(t).unwrap();
        let size = device.dots(1).units();
        // The dot of the glyph after a tab from `from` to `to` twips past the column's edge,
        // on a line that starts `start` twips past it, as the line's origin and the tab place
        // it.
        let landed = |device: Device, kind, (start, from, to): (i64, i64, i64)| {
            let start = twips(start);
            let tab = Placed {
                piece: Piece::Tab(None),
                x: twips(from - start.units() / 1_270),
                advance: twips(to - from),
                leader: None,
                tab: Some(kind),
            };
            let exact = device.line_start(start) + tab.x + tab.advance;
            device
                .snap(exact + stop_nudge(&device, (start, Length::ZERO), &tab))
                .units()
                / size
        };
        // A left stop at 1,458 twips ends at 607.5 dots, which its own conversion takes down;
        // without the quirk the place goes up.
        assert_eq!(landed(device, TabKind::Left, (0, 300, 1_458)), 607);
        assert_eq!(landed(plain, TabKind::Left, (0, 300, 1_458)), 608);
        // From a line's start of 18 twips, which goes down too, to the same stop and to one
        // on a whole dot.
        assert_eq!(landed(device, TabKind::Left, (18, 300, 1_458)), 607);
        assert_eq!(landed(device, TabKind::Left, (18, 300, 1_464)), 610);
        // Another kind of stop keeps the place of the line's start and the distance from it.
        assert_eq!(landed(device, TabKind::Right, (0, 300, 1_458)), 608);
    }

    /// The device with right-edge advances, its edge numbers (bias, limit and segment) and the
    /// step of a 12-point glyph, for the tests of the move of a justified line's last glyph.
    fn end_move_device() -> (Device, (Length, Length, Length), super::DeviceStep) {
        end_move_device_with(crate::profile::Profile::clone)
    }

    /// The device of [`end_move_device`] with some quirks of another variant (`change`).
    fn end_move_device_with(
        change: impl FnOnce(&crate::profile::Profile) -> crate::profile::Profile,
    ) -> (Device, (Length, Length, Length), super::DeviceStep) {
        let u = Length::from_units;
        let numbers = (u(127), u(4_572), u(1_024 * 3_048));
        let advances = crate::grid::Advances::RightEdge {
            bias: numbers.0,
            limit: numbers.1,
            segment: numbers.2,
            point_steps: std::num::NonZeroU32::new(1_024),
            start: f_office_paint::WriterOffset::NONE,
        };
        let device = Device::per_inch_with(600, |p| {
            change(&p.with_variant(crate::quirks::AlignedEnds::OnDots))
        })
        .with_advances(advances);
        let step = super::DeviceStep {
            size: Length::from_points(12).unwrap(),
            measured: None,
            without_bias: false,
            rounding: None,
            spacing: Length::ZERO,
            counted_extra: None,
            short_ease: Length::ZERO,
        };
        (device, numbers, step)
    }

    /// The trailing space of 7,000 half-EMUs at `x` of a line whose right edge is `end`, of a
    /// line that counts its start from the page's left edge.
    fn trailing_space(x: Length, end: Length, step: super::DeviceStep) -> super::TrailingSpace {
        super::TrailingSpace {
            x,
            end,
            edge: Length::ZERO,
            advance: Length::from_units(7_000),
            spacing: Length::ZERO,
            grid_pitch: Length::ZERO,
            step,
        }
    }

    /// The device draws a justified line's last visible glyph by the place that the steps give
    /// its trailing space from the glyph's own place, which the move leaves to the space.
    #[test]
    fn moves_the_last_glyph_by_the_place_that_the_steps_give_its_trailing_space() {
        let u = Length::from_units;
        let (device, numbers, step) = end_move_device();
        // Lines that start 0.49 dots past dot 328, whose first dot lies below the exact place,
        // and 0.51 dots past it, whose first dot lies above it.
        let dot = device.dots(1);
        let mut found = std::collections::BTreeSet::new();
        for start in [dot * 328 + u(1_494), dot * 328 + u(1_554)] {
            for advance in (20_000..60_000).step_by(97).map(u) {
                let mut glyphs = super::EdgeGlyphs::new(&device);
                for k in 0..6 {
                    glyphs
                        .edge
                        .place(&device, numbers, start + advance * k, advance);
                }
                let x = start + advance * 6;
                let space = trailing_space(x, x, step);
                let last = Some(super::LastGlyph::AfterGlyph(space));
                let moved = glyphs.end_move(&device, numbers, last);
                let at = step.place(&mut glyphs.edge, &device, numbers, (space.x, space.advance));
                assert_eq!(moved, device.justified_end_move(at, space.end, space.edge));
                found.insert(moved);
            }
        }
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            [-dot, Length::ZERO, dot]
        );
        let glyphs = super::EdgeGlyphs::new(&device);
        assert_eq!(glyphs.end_move(&device, numbers, None), Length::ZERO);
    }

    /// The device moves a justified line's last visible glyph that stretched spaces come right
    /// before by its trailing space under `SpacedLastGlyph::EdgeLimit` (both left and right),
    /// and leaves it at its steps' place under `SpacedLastGlyph::StepsPlace`.
    #[test]
    fn moves_the_last_glyph_after_stretched_spaces_by_its_trailing_space() {
        use crate::quirks::SpacedLastGlyph;
        let (limited, numbers, step) =
            end_move_device_with(|p| p.with_variant(SpacedLastGlyph::EdgeLimit));
        let stepped = end_move_device_with(|p| p.with_variant(SpacedLastGlyph::StepsPlace)).0;
        let dot = limited.dots(1);
        let u = Length::from_units;
        let check = |start: Length, adv: Length| {
            let mut g = super::EdgeGlyphs::new(&limited);
            for k in 0..6 {
                g.edge.place(&limited, numbers, start + adv * k, adv);
            }
            let x = start + adv * 6;
            let sp = trailing_space(x, x, step);
            let last = Some(super::LastGlyph::AfterStretched(sp));
            assert_eq!(g.end_move(&stepped, numbers, last), Length::ZERO);
            let moved = g.end_move(&limited, numbers, last);
            let at = step.place(&mut g.edge, &limited, numbers, (sp.x, sp.advance));
            assert_eq!(moved, limited.justified_end_move(at, sp.end, sp.edge));
            moved
        };
        let found: std::collections::BTreeSet<_> = [dot * 328 + u(1_494), dot * 328 + u(1_554)]
            .into_iter()
            .flat_map(|s| (20_000..60_000).step_by(997).map(move |a| check(s, u(a))))
            .collect();
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            [-dot, Length::ZERO, dot]
        );
    }

    /// A last glyph at which a segment of the steps starts again moves by its trailing space
    /// too. Each restart goes to the nearest dot of its counted place plus the carry, so over a
    /// few segments of glyphs of varied advances its dot can lie more than a dot right of its
    /// exact place, and the space after it two dots past the line's right edge. The space is
    /// measured from the line's own right edge, the upper dot at an exact half: a line whose
    /// edge lies on a half dot moves its glyph as if the edge lay a dot further right than the
    /// text's exact edge gives.
    #[test]
    fn moves_a_restarted_last_glyph_by_the_line_right_edge() {
        let u = Length::from_units;
        let (device, numbers, step) = end_move_device();
        let dot = device.dots(1);
        let half = dot.div_round(2);
        let mut state: u64 = 1;
        let mut advances = std::iter::repeat_with(move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u(20_000 + i64::try_from((state >> 33) % 60_000).unwrap())
        });
        let mut after_restart = std::collections::BTreeSet::new();
        let mut from_edge = 0;
        for _ in 0..400 {
            let (glyphs, x) = restarted_line(&device, numbers, &mut advances);
            for end in [x, device.snap_half_down(x) + half] {
                let space = trailing_space(x, end, step);
                let last = Some(super::LastGlyph::AfterGlyph(space));
                let moved = glyphs.end_move(&device, numbers, last);
                let mut ahead = glyphs.edge;
                let at = step.place(&mut ahead, &device, numbers, (space.x, space.advance));
                assert_eq!(moved, device.justified_end_move(at, end, Length::ZERO));
                from_edge += i32::from(moved != device.justified_end_move(at, x, Length::ZERO));
                after_restart.insert((end == x, moved));
            }
        }
        assert!(after_restart.contains(&(true, -dot)));
        assert!(from_edge > 0);
    }

    /// The glyphs of a line that starts 0.49 dots past dot 328, with the steps' start handed
    /// on, and goes on with glyphs of `advances` until its steps have started again 8 times past
    /// dot 400, and the line's exact right edge.
    fn restarted_line(
        device: &Device,
        numbers: (Length, Length, Length),
        advances: &mut impl Iterator<Item = Length>,
    ) -> (super::EdgeGlyphs, Length) {
        let dot = device.dots(1);
        let mut glyphs = super::EdgeGlyphs::new(device);
        glyphs.edge.hands_on_start(true);
        let mut x = dot * 328 + Length::from_units(1_494);
        let mut restarts = 0;
        while restarts < 8 {
            let advance = advances.next().unwrap();
            glyphs.edge.place(device, numbers, x, advance);
            x += advance;
            restarts += i32::from(glyphs.edge.started() && x > dot * 400);
        }
        (glyphs, x)
    }

    /// At a line's right edge on an exact half dot, a space two dots past the lower dot lies
    /// one dot past the upper one, which `justified_end_move` takes on a `HalfUp` device.
    #[test]
    fn a_justified_last_glyph_takes_the_upper_dot_of_an_edge_on_a_half_dot() {
        let (device, _, _) = end_move_device();
        let dot = device.dots(1);
        let edge = dot * 500 + dot.div_round(2);
        assert_eq!(
            device.justified_end_move(dot * 502, edge, Length::ZERO),
            Length::ZERO
        );
        assert_eq!(
            device.justified_end_move(dot * 503, edge, Length::ZERO),
            -dot
        );
    }

    #[test]
    fn moves_an_east_asian_justified_last_glyph_when_counted_end_passes_limit() {
        let (device, numbers, _) = end_move_device();
        let dot = device.dots(1);
        let limit = numbers.1;
        let advance = Length::from_units(355_600);
        let mut glyphs = super::EdgeGlyphs::new(&device);
        let x0 = dot * 709;
        glyphs.edge.place(&device, numbers, x0, advance);

        // Derive the exact counted right edge so the boundary test checks `== limit` and
        // `== limit + 1` (including `device.exact_scale()`).
        let (exact_end, per) = glyphs.edge.counted_right_edge(&device, x0, advance);
        let counted_units = i64::try_from((exact_end + per - 1).div_euclid(per)).unwrap();
        let end_at_limit = Length::from_units(counted_units) - limit;
        assert_eq!(
            glyphs.east_asian_end_move(&device, limit, end_at_limit, (x0, advance)),
            Length::ZERO
        );
        // Strictly past end_dot + limit: shifts one dot left.
        let end_past = end_at_limit - Length::from_units(1);
        assert_eq!(
            glyphs.east_asian_end_move(&device, limit, end_past, (x0, advance)),
            -dot
        );
        // Far short of end_dot - limit: never shifts right.
        let end_far_right = Length::from_units(counted_units) + limit + dot;
        assert_eq!(
            glyphs.east_asian_end_move(&device, limit, end_far_right, (x0, advance)),
            Length::ZERO
        );
        // Device without AlignedEnds::OnDots does not report aligns_on_dots().
        let exact = end_move_device_with(|p| p.with_variant(crate::quirks::AlignedEnds::Exact)).0;
        assert!(!exact.aligns_on_dots());
    }

    #[test]
    fn adds_trailing_hang_allowance_to_east_asian_justified_end_dot() {
        let u = Length::from_units;
        let adv = u(355_600);
        let blank = u(177_800);
        let cases = [
            (false, blank, u(0), Length::ZERO),
            (false, blank, u(-1_000), Length::ZERO),
            (false, Length::ZERO, u(10_000), Length::ZERO),
            (false, blank, u(1), blank),
            (false, blank, blank, blank),
            (false, blank, blank + u(1), adv),
            (true, Length::ZERO, u(-10_000), adv),
            (true, blank, u(1), adv),
        ];
        for (hung, mark_blank, over, expected) in cases {
            assert_eq!(
                super::Layout::east_asian_end_hang(hung, adv, mark_blank, over),
                expected
            );
        }
    }

    #[test]
    fn moves_a_justified_last_glyph_with_character_spacing_by_its_trailing_space() {
        use crate::grid::GlyphExtra;
        let u = Length::from_units;
        let (device, numbers, step) = end_move_device();
        let dot = device.dots(1);
        for spacing in [u(-2_540), u(12_700)] {
            let mut found = std::collections::BTreeSet::new();
            for start in [dot * 328 + u(1_494), dot * 328 + u(1_554)] {
                for advance in (20_000..60_000).step_by(251).map(u) {
                    let mut g = super::EdgeGlyphs::new(&device);
                    let full = advance + spacing;
                    for k in 0..6 {
                        g.edge.with_extra(GlyphExtra::spacing(spacing));
                        g.edge.place(&device, numbers, start + full * k, full);
                        g.edge.after_extra(GlyphExtra::spacing(spacing));
                    }
                    let x = start + full * 6;
                    let mut space = trailing_space(x, x, step);
                    space.spacing = spacing;
                    let last = Some(super::LastGlyph::AfterGlyph(space));
                    let moved = g.end_move(&device, numbers, last);
                    let mut ahead = g.edge;
                    ahead.with_extra(GlyphExtra::spacing(spacing));
                    let at = step.place(&mut ahead, &device, numbers, (space.x, space.advance));
                    assert_eq!(moved, device.justified_end_move(at, space.end, space.edge));
                    found.insert(moved);
                }
            }
            assert!(
                found.contains(&-dot) && found.contains(&dot),
                "expected both -dot and +dot moves for spacing={spacing:?}, got {found:?}"
            );
        }
    }

    fn test_glyph(ch: char) -> crate::text::Glyph {
        crate::text::Glyph {
            advance: Length::from_units(100),
            ..crate::text::Glyph::plain(FaceIndex::nth(0), ch)
        }
    }

    /// Each drawn glyph records the place that the device's steps start from, the spaces that
    /// the line places between it and the drawn glyph before, and where the steps started again
    /// among them, which a trace prints.
    #[test]
    fn records_the_place_of_each_drawn_glyph_and_the_spaces_before_it() {
        use crate::layout::StepsStart;
        use crate::lines::Step;
        let mut steps = super::Steps::default();
        for (x, ch) in (0..).step_by(100).zip(['a', ' ', ' ', 'b', ' ', 'c']) {
            let glyph = test_glyph(ch);
            let placed = Placed {
                piece: Piece::Glyph(glyph),
                x: Length::ZERO,
                advance: glyph.advance,
                leader: None,
                tab: None,
            };
            steps.piece(&placed, true);
            // The steps start at the line's first glyph and again at the second space.
            steps.placed(x == 0 || x == 200, ch == ' ');
            steps.glyph(
                &glyph,
                (Length::from_units(x), Length::from_units(x + 7)),
                (None, None),
            );
        }
        let records: Vec<(i64, i64, u32, StepsStart)> = (steps.drawn.glyphs.iter())
            .map(|drawn| {
                (
                    drawn.x.units(),
                    drawn.place.units(),
                    drawn.spaces,
                    drawn.started,
                )
            })
            .collect();
        assert_eq!(
            records,
            [
                (0, 7, 0, StepsStart::Glyph),
                (300, 307, 2, StepsStart::Space(2)),
                (500, 507, 1, StepsStart::Stepped)
            ]
        );
        assert_eq!(
            steps.drawn.steps,
            [Step::Start, Step::Stretched, Step::Stretched]
        );
    }

    /// Each character of a tab's leader gets its own record, in the order of drawing, so that
    /// the records stay one for each drawn glyph, and the glyph after the leader keeps the
    /// spaces and the step that lie before it.
    #[test]
    fn records_each_character_of_a_leader_and_leaves_the_glyph_after_it_its_step() {
        use crate::lines::Step;
        let glyph = test_glyph('a');
        let space = test_glyph(' ');
        let mut steps = super::Steps::default();
        steps.piece(
            &Placed {
                piece: Piece::Glyph(space),
                x: Length::ZERO,
                advance: space.advance,
                leader: None,
                tab: None,
            },
            false,
        );
        for x in [300, 400] {
            steps.leader(Length::from_units(x), Length::from_units(x + 5));
        }
        steps.glyph(
            &glyph,
            (Length::from_units(900), Length::from_units(906)),
            (None, None),
        );
        assert_eq!(steps.drawn.steps, [Step::Leader, Step::Leader, Step::Start]);
        let records: Vec<(i64, i64, u32)> = (steps.drawn.glyphs.iter())
            .map(|drawn| (drawn.x.units(), drawn.place.units(), drawn.spaces))
            .collect();
        assert_eq!(records, [(300, 305, 0), (400, 405, 0), (900, 906, 1)]);
    }

    /// A text object of right-to-left text with a glyph off the baseline is written glyph by
    /// glyph, the run before or after it of other properties stays whole, and two runs that
    /// the writer joins in one object go glyph by glyph together.
    #[test]
    fn writes_glyph_by_glyph_only_the_objects_that_hold_a_glyph_off_the_baseline() {
        use super::{ObjectGlyph, ObjectPiece, RtlObjectMarks, off_baseline_marks};
        // A glyph in right-to-left text, off the baseline or not, starting a run or not.
        let glyph = |ch, off, text_start| {
            ObjectPiece::Glyph(ObjectGlyph {
                face: FaceIndex::nth(0),
                ch,
                side: crate::text::FontSide::Open,
                right_to_left: true,
                text_start,
                language: None,
                equation: crate::grid::EquationKind::Open,
                off,
            })
        };
        let ba = |off, text_start| glyph('\u{0628}', off, text_start);
        // In right-to-left text the glyph after the one that starts a run, the run's first glyph
        // in reading order, which lies at its right end, starts an object: here the fourth
        // glyph, so that the first three pieces are one object and the last two another.
        let line = [
            ba(false, false),
            ba(true, false),
            ba(false, true),
            ba(false, false),
            ba(false, false),
        ];
        assert_eq!(
            off_baseline_marks(&line, &RtlObjectMarks::of(5)),
            [true, true, true, false, false]
        );
        // Without the start of a run, the five glyphs are one object.
        let joined = [line[0], line[1], ba(false, false), line[3], line[4]];
        assert_eq!(
            off_baseline_marks(&joined, &RtlObjectMarks::of(5)),
            [true; 5]
        );
        // A gap ends the object, and the glyphs after it stay whole.
        let gap = [line[0], line[1], ObjectPiece::Gap, line[3], line[4]];
        assert_eq!(
            off_baseline_marks(&gap, &RtlObjectMarks::of(5)),
            [true, true, false, false, false]
        );
        // A later part of a ligature in right-to-left text joins the glyph before it and starts
        // no object of its own, so the object stays the first three glyphs.
        let ObjectPiece::Glyph(facts) = line[3] else {
            unreachable!("the fourth piece is a glyph")
        };
        let part = ObjectPiece::Part {
            in_rtl: true,
            glyph: facts,
        };
        let joined_part = [line[0], line[1], part, line[2], line[3], line[4]];
        assert_eq!(
            off_baseline_marks(&joined_part, &RtlObjectMarks::of(6)),
            [true, true, false, true, false, false]
        );
        // Without a glyph off the baseline nothing goes glyph by glyph.
        let plain = [line[0], line[0], line[2], line[3], line[4]];
        assert_eq!(
            off_baseline_marks(&plain, &RtlObjectMarks::of(5)),
            [false; 5]
        );

        // Under reading-order space marks, a reading-order trailing space (visual left) joins
        // the off-baseline TD object, while a reading-order leading space (visual right) forms
        // its own TJ object and is NOT marked off-baseline.
        let trailing_and_leading = [
            glyph(' ', false, false),
            ba(true, false),
            ba(false, false),
            glyph(' ', false, true),
        ];
        let rtl_marks = RtlObjectMarks {
            reading_order: vec![true; 4],
            full: vec![false; 4],
            after_spaces: vec![false, false, false, true],
        };
        assert_eq!(
            off_baseline_marks(&trailing_and_leading, &rtl_marks),
            [true, true, true, false]
        );
    }

    #[test]
    fn a_glyph_keeps_the_move_of_the_layout_tables_when_its_text_object_is_redrawn() {
        let placed = Placed {
            piece: Piece::Tab(None),
            x: Length::ZERO,
            advance: Length::from_units(100),
            leader: None,
            tab: None,
        };
        let mut run = RunBuilder::new(FaceIndex::nth(0));
        run.push(('a', 1, None), Length::from_units(1000), &placed, false);
        run.push(('b', 2, None), Length::from_units(1100), &placed, false);
        run.shift_last((Length::from_units(-40), Length::from_units(30)));
        // The end of a text object moves its glyphs to where the writer draws them.
        run.redraw_last(&[Length::from_units(1004), Length::from_units(1108)]);
        run.settle(Length::from_units(5000));
        let drawn: Vec<(i64, i64)> = run
            .glyphs
            .iter()
            .map(|glyph| (glyph.x.units(), glyph.y.units()))
            .collect();
        assert_eq!(drawn, [(1004, 5000), (1068, 4970)]);
    }

    #[test]
    fn stretches_logical_post_tab_spaces_on_bidi_reordered_rtl_lines() {
        use super::{Origin, VisualOrder, exact_places};
        use crate::lines::Line;
        use crate::props::TabKind;
        let glyph = |ch| Placed {
            piece: Piece::Glyph(crate::text::Glyph::plain(FaceIndex::nth(0), ch)),
            x: Length::ZERO,
            advance: Length::from_units(100),
            leader: None,
            tab: None,
        };
        let tab = Placed {
            piece: Piece::Tab(None),
            x: Length::ZERO,
            advance: Length::from_units(200),
            leader: None,
            tab: Some(TabKind::Left),
        };
        // Logical order: `[label_a, ' ', label_b, TAB, ' ', w1, ' ', w2]`
        //   indices:          0     1       2       3    4    5   6    7
        // Logical `first_stretched = 5` (after TAB and leading space), `last_visible = Some(7)`.
        // Only logical index 6 (the space between w1 and w2) should stretch.
        // Visual order (RTL): `[w2(7), ' '(6), w1(5), ' '(4), TAB(3), label_b(2), ' '(1), label_a(0)]`
        let visual_line = Line {
            placed: vec![
                glyph('\u{05D1}'),
                glyph(' '),
                glyph('\u{05D0}'),
                glyph(' '),
                tab,
                glyph('\u{05D2}'),
                glyph(' '),
                glyph('\u{05D3}'),
            ],
            ..Line::default()
        };
        let logical = [7, 6, 5, 4, 3, 2, 1, 0];
        let order = VisualOrder {
            rtl: &[true; 8],
            levels: &[1; 8],
            written: 8,
            logical: &logical,
            stretched_bounds: (5, Some(7)),
            end_spaces: 0,
        };
        let origin = Origin {
            space_extra: Length::from_units(50),
            right_to_left: Some(Length::ZERO),
            ..test_origin()
        };
        let stretches: Vec<i64> = exact_places(
            &visual_line,
            order,
            &origin,
            &[],
            crate::text::Faces::EMPTY,
            true,
        )
        .into_iter()
        .map(|(_, stretch)| stretch.units())
        .collect();
        // Only visual index 1 (logical index 6) stretches by 50; the leading space after the
        // tab (visual 3 / logical 4) and the space inside the label (visual 6 / logical 1) do not.
        assert_eq!(stretches, [0, 50, 0, 0, 0, 0, 0, 0]);
        // With `Narrowing` present, `apply_narrowing = false` leaves narrowing out of exact
        // places while `apply_narrowing = true` folds it into exact places.
        let dot = Length::from_units(3_048);
        let (_, narrowing) =
            crate::layout::line::shift::Narrowing::of(&visual_line, dot * 2, dot).unwrap();
        let narrowed = Origin {
            narrowing: Some(narrowing),
            ..origin
        };
        let without_narrowing: Vec<i64> = exact_places(
            &visual_line,
            order,
            &narrowed,
            &[],
            crate::text::Faces::EMPTY,
            false,
        )
        .into_iter()
        .map(|(_, stretch)| stretch.units())
        .collect();
        let with_narrowing: Vec<i64> = exact_places(
            &visual_line,
            order,
            &narrowed,
            &[],
            crate::text::Faces::EMPTY,
            true,
        )
        .into_iter()
        .map(|(_, stretch)| stretch.units())
        .collect();
        assert_eq!(without_narrowing, stretches);
        assert_ne!(with_narrowing, stretches);
    }

    fn test_origin() -> super::Origin {
        super::Origin {
            x: Length::ZERO,
            edge: Length::ZERO,
            start: Length::ZERO,
            own: Length::ZERO,
            baseline: Length::ZERO,
            unrounded_baseline: Length::ZERO,
            grid_shift: Length::ZERO,
            aligned_move: Length::ZERO,
            space_extra: Length::ZERO,
            space_rest: Length::ZERO,
            right_edge_rounding: (0, 1),
            counted_shares: None,
            mark_shrink: crate::layout::line::MarkShrink::None,
            mark_shares: crate::layout::line::MarkShares {
                sides: crate::layout::line::MarkSides::BlankHalf,
                start: crate::layout::line::shift::StartShare::AllAfter,
            },
            end_share: crate::layout::line::EndMarkShare::default(),
            auto_space: crate::layout::line::AutoSpaceSpread::default(),
            gap_extra: crate::layout::line::shift::GapExtra::default(),
            narrowing: None,
            drop: Length::ZERO,
            anchor_bottom: None,
            rule_bottom: None,
            highlight_band: None,
            text_from: (0, 0),
            mark: false,
            right_to_left: None,
            starts_at_indent: false,
            alignment: super::super::OriginAlignment::Other,
            segment_rest: Length::ZERO,
            line_steps: super::super::LineSteps::Checked,
            rtl_far_edge: None,
            rtl_tab_anchor: None,
            room_right: Length::ZERO,
            lead_end: None,
        }
    }

    fn test_stretch_glyph(
        piece: usize,
        logical: usize,
        level: u8,
        x: Length,
        advance: Length,
        device: super::DeviceStep,
    ) -> super::StretchGlyph {
        super::StretchGlyph {
            piece,
            logical,
            level,
            x,
            advance,
            stretch: Length::ZERO,
            spacing: Length::ZERO,
            grid_pitch: Length::ZERO,
            device,
            legacy_dash: false,
            is_space: false,
            right: Length::ZERO,
        }
    }

    #[test]
    fn places_legacy_rtl_dashes_at_stepped_slot_left_minus_one_dot() {
        use super::{After, RightToLeftPlaces, Stretch, StretchGlyph};
        use crate::quirks::RightToLeftSteps;
        let run = |variant: RightToLeftSteps, legacy_dash: bool| {
            let (device, _, step) = end_move_device_with(|p| p.with_variant(variant));
            let dot = device.dots(1);
            // Three glyphs in visual order [left letter, dash, right letter]; reading order visits
            // index 2 -> 1 (dash) -> 0. Each advance is an exact whole number of dots so no edge
            // check fires.
            let adv = dot * 33;
            let base = dot * 1000;
            let stretch = Stretch {
                glyphs: vec![
                    test_stretch_glyph(0, 2, 1, base, adv, step),
                    StretchGlyph {
                        legacy_dash,
                        ..test_stretch_glyph(1, 1, 1, base + adv, adv, step)
                    },
                    test_stretch_glyph(2, 0, 1, base + adv * 2, adv, step),
                ],
                next: After::Mark,
            };
            let mut edge = EdgeGlyphs::new(&device);
            let mut places = RightToLeftPlaces::of(3);
            edge.place_stretch(&device, &stretch, &mut places);
            (
                dot,
                [
                    places.place(0).unwrap(),
                    places.place(1).unwrap(),
                    places.place(2).unwrap(),
                ],
            )
        };
        let (dot, mode_15) = run(RightToLeftSteps::Nearest, false);
        let (_, legacy) = run(RightToLeftSteps::Nearest, true);
        assert_eq!(legacy[0], mode_15[0]);
        assert_eq!(legacy[1], mode_15[1] - dot);
        assert_eq!(legacy[2], mode_15[2]);
        // Under DeviceWidths (non-Windows targets), legacy dashes keep Mode-15 placement.
        let (_, other_off) = run(RightToLeftSteps::DeviceWidths, false);
        let (_, other_on) = run(RightToLeftSteps::DeviceWidths, true);
        assert_eq!(other_on, other_off);
    }

    #[test]
    fn steps_embedded_ltr_inside_rtl_stretch_in_reading_order_and_lays_out_visually() {
        use super::{After, RightToLeftPlaces, Stretch, StretchGlyph};
        use crate::quirks::RightToLeftSteps;
        let (device, _, step) = end_move_device_with(|p| p.with_variant(RightToLeftSteps::Nearest));
        let dot = device.dots(1);
        // Logical order: RTL0(0, +0.4d drift -> 30d), RTL1(1, +0.4d), RTL2(2, +0.4d),
        // LTR0(3, +0.4d -> triggers -1d edge-check move!), LTR1(4, 30d), RTL3(5, 30d).
        // Visual order: [RTL3(5), LTR0(3), LTR1(4), RTL2(2), RTL1(1), RTL0(0)].
        let short = Length::from_units(dot.units() * 30 - dot.units() * 4 / 10);
        let exact = dot * 30;
        let base = dot * 1000;
        let glyph = |piece, logical, level, x, advance| StretchGlyph {
            piece,
            logical,
            level,
            x,
            advance,
            stretch: Length::ZERO,
            spacing: Length::ZERO,
            grid_pitch: Length::ZERO,
            device: step,
            legacy_dash: false,
            is_space: false,
            right: Length::ZERO,
        };
        let stretch = Stretch {
            glyphs: vec![
                glyph(0, 5, 1, base, exact),
                glyph(1, 3, 2, base + exact, short),
                glyph(2, 4, 2, base + exact + short, exact),
                glyph(3, 2, 1, base + exact * 2 + short, short),
                glyph(4, 1, 1, base + exact * 2 + short * 2, short),
                glyph(5, 0, 1, base + exact * 2 + short * 3, short),
            ],
            next: After::Mark,
        };
        let mut edge = EdgeGlyphs::new(&device);
        let mut places = RightToLeftPlaces::of(6);
        edge.place_stretch(&device, &stretch, &mut places);
        let xs: Vec<Length> = (0..6).map(|i| places.place(i).unwrap()).collect();
        // LTR0 (visual 1) triggers -1d edge check from the drift carried out of RTL0..RTL2, so
        // LTR0..LTR1 still spans 30d internally (`xs[2] - xs[1] == 30d`) while the gap between
        // LTR1 (visual 2) and RTL2 (visual 3) shrinks by 1d (`29d`).
        assert_eq!(xs[2] - xs[1], dot * 30);
        assert_eq!(xs[3] - xs[2], dot * 29);
        assert_eq!(xs[1] - xs[0], dot * 30);
        assert_eq!(xs[4] - xs[3], dot * 30);
        assert_eq!(xs[5] - xs[4], dot * 30);
    }

    #[test]
    fn preserves_visual_order_when_adjacent_level_2_pieces_are_parted() {
        use super::{RightToLeftPlaces, SteppedBidi, place_stepped_stretch};
        use crate::quirks::RightToLeftSteps;
        let (device, _, _) = end_move_device_with(|p| p.with_variant(RightToLeftSteps::Nearest));
        let dot = device.dots(1);
        // Logical order: RTL0(0, 40d), DIG0(1, 50d), DIG1(2, 50d), parted space(3, 25d),
        // RTL1(4, 40d). Visual order puts parted space LEFT of DIG0..DIG1:
        // [RTL1(4), space(3), DIG0(1), DIG1(2), RTL0(0)].
        let stepped = [
            SteppedBidi {
                piece: 4,
                is_rtl: true,
                at: Length::ZERO,
                own: dot * 40,
                legacy_dash: false,
            },
            SteppedBidi {
                piece: 2,
                is_rtl: false,
                at: dot * 40,
                own: dot * 50,
                legacy_dash: false,
            },
            SteppedBidi {
                piece: 3,
                is_rtl: false,
                at: dot * 90,
                own: dot * 50,
                legacy_dash: false,
            },
            SteppedBidi {
                piece: 1,
                is_rtl: false,
                at: dot * 140,
                own: dot * 25,
                legacy_dash: false,
            },
            SteppedBidi {
                piece: 0,
                is_rtl: true,
                at: dot * 165,
                own: dot * 40,
                legacy_dash: false,
            },
        ];
        let visual_to_stepped = [4, 3, 1, 2, 0];
        let mut places = RightToLeftPlaces::of(5);
        place_stepped_stretch(
            &device,
            &stepped,
            &visual_to_stepped,
            (dot * 205, dot * 205),
            0,
            &mut places,
        );
        // RTL1 at 0, space at 40, DIG0 at 65, DIG1 at 115, RTL0 at 165.
        assert_eq!(places.place(0), Some(Length::ZERO));
        assert_eq!(places.place(1), Some(dot * 40));
        assert_eq!(places.place(2), Some(dot * 65));
        assert_eq!(places.place(3), Some(dot * 115));
        assert_eq!(places.place(4), Some(dot * 165));
    }

    #[test]
    fn drops_an_inline_vml_shape_on_an_empty_line_of_multiple_spacing() {
        use crate::layout::testing::{NORMAL, lay_out, shape_top};
        let shape = |line: i64, rule: &str| {
            let body = format!(
                r##"<w:p><w:pPr><w:spacing w:line="{line}" w:lineRule="auto" w:after="0"/></w:pPr><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><v:rect style="width:100pt;height:1pt" fillcolor="#000000" stroked="f" {rule}/></w:pict></w:r></w:p>"##
            );
            shape_top(&lay_out(&body, NORMAL, None))
        };
        // With single spacing the shape stands on the baseline, as a horizontal rule does. With
        // spacing of 1.5 lines, the plain shape stands the extra half line of the 10 pt text,
        // 100 twips, lower than the rule.
        assert_eq!(shape(240, ""), shape(240, r#"o:hr="t""#));
        assert_eq!(
            shape(360, "") - shape(360, r#"o:hr="t""#),
            100 * Length::UNITS_PER_TWIP
        );
    }

    #[test]
    fn assigns_counted_share_excesses_in_reading_order_for_rtl_lines() {
        use crate::layout::line::Origin;
        use crate::layout::line::shift::{MarkShrink, Shift};
        use crate::lines::{Line, Piece, Placed};
        use crate::mode::ShareRounding;
        use crate::text::FaceIndex;
        let glyph = |ch| Placed {
            piece: Piece::Glyph(crate::text::Glyph::plain(FaceIndex::nth(0), ch)),
            x: Length::ZERO,
            advance: Length::from_units(100),
            leader: None,
            tab: None,
        };
        // Logical order:  [w0(0), ' '(1), w1(2), ' '(3), w2(4)]
        // Visual (RTL):   [w2(4), ' '(3), w1(2), ' '(1), w0(0)]
        let visual_line = Line {
            placed: vec![
                glyph('\u{05D2}'),
                glyph(' '),
                glyph('\u{05D1}'),
                glyph(' '),
                glyph('\u{05D0}'),
            ],
            ..Line::default()
        };
        let logical = [4, 3, 2, 1, 0];
        let rtl = [true; 5];
        let levels = [1u8; 5];
        let order = super::VisualOrder {
            rtl: &rtl,
            levels: &levels,
            written: 5,
            logical: &logical,
            stretched_bounds: (0, Some(4)),
            end_spaces: 0,
        };
        // Spread of 30_480 half-EMUs over 2 spaces with RemainderFirst gives distinct excesses for
        // the 1st and 2nd space when free rounding shifts the total parts by an odd count.
        let shift = Shift {
            offset: Length::ZERO,
            spread: Length::from_units(129),
        };
        let shares = shift.space_shares(&visual_line, MarkShrink::None);
        let counted = shift
            .counted_shares(
                &visual_line,
                (shares, MarkShrink::None),
                (1, 1),
                ShareRounding::RemainderFirst,
            )
            .unwrap();
        assert_ne!(counted.excess(1), counted.excess(2));
        let origin = Origin {
            space_extra: shares.per_space,
            space_rest: shares.rest,
            counted_shares: Some(counted),
            right_to_left: Some(Length::ZERO),
            ..test_origin()
        };
        let excesses = super::counted_share_excesses(&visual_line, order, &origin);
        // Visual index 3 is logical 1 (1st space in reading order), visual index 1 is logical 3
        // (2nd space in reading order).
        assert_eq!(excesses[3], Some(counted.excess(1)));
        assert_eq!(excesses[1], Some(counted.excess(2)));
        assert_eq!(excesses[0], None);
        assert_eq!(excesses[2], None);
        assert_eq!(excesses[4], None);
    }

    #[test]
    fn checks_rtl_stretched_space_by_its_width_and_share_apart() {
        use super::{After, DeviceStep, EdgeGlyphs, RightToLeftPlaces, Stretch, StretchGlyph};
        use crate::grid::{Advances, Device};
        let dot = Length::from_units(6_350);
        let device = Device::per_inch(288)
            .unwrap()
            .with_advances(Advances::RightEdge {
                bias: Length::ZERO,
                limit: Length::from_units(9_525),
                segment: dot * 1_000,
                point_steps: None,
                start: f_office_paint::WriterOffset::NONE,
            });
        let step = DeviceStep {
            size: Length::from_points(12).unwrap(),
            measured: None,
            without_bias: false,
            rounding: None,
            spacing: Length::ZERO,
            counted_extra: None,
            short_ease: Length::ZERO,
        };
        let u = Length::from_units;
        // Two RTL glyphs of 10.4 dots (66,040) step by 10 dots each (-0.8 dots short), followed
        // in reading order by a stretched space of 2.4 dots + 2.4 dots share (30,480): with
        // `GlyphExtra`, own width (2 dots) and share (2 dots) end 1.6 dots short and move +1 dot.
        let stretch = Stretch {
            glyphs: vec![
                StretchGlyph {
                    stretch: u(15_240),
                    ..test_stretch_glyph(0, 2, 1, Length::ZERO, u(30_480), step)
                },
                test_stretch_glyph(1, 1, 1, u(30_480), u(66_040), step),
                test_stretch_glyph(2, 0, 1, u(96_520), u(66_040), step),
            ],
            next: After::Other,
        };
        let mut edge = EdgeGlyphs::new(&device);
        let mut places = RightToLeftPlaces::of(3);
        edge.place_stretch(&device, &stretch, &mut places);
        let check = places.take_check(0).expect("edge check on stretched space");
        assert_eq!(check.moves, 1);
    }

    #[test]
    fn exact_places_carries_east_asian_gap_extra_as_preceding_glyph_stretch() {
        use crate::layout::line::Origin;
        use crate::layout::line::shift::{GapExtra, GapSpreadMode};
        use crate::lines::{Line, Piece, Placed};
        use crate::text::FaceIndex;

        let adv = Length::from_points(12).unwrap();
        let gap = Length::from_units(1_693);
        let placed = |ch: char, i: i64| Placed {
            piece: Piece::Glyph(crate::text::Glyph::plain(FaceIndex::nth(0), ch)),
            x: adv * i,
            advance: adv,
            leader: None,
            tab: None,
        };
        let line = Line {
            placed: vec![placed('あ', 0), placed('い', 1), placed('う', 2)],
            ..Line::default()
        };
        let origin = Origin {
            gap_extra: GapExtra {
                width: gap,
                mode: GapSpreadMode::EastAsian,
                ..GapExtra::default()
            },
            ..test_origin()
        };
        let logical = [0, 1, 2];
        let rtl = [false; 3];
        let levels = [0u8; 3];
        let order = super::VisualOrder {
            rtl: &rtl,
            levels: &levels,
            written: 3,
            logical: &logical,
            stretched_bounds: (0, Some(2)),
            end_spaces: 0,
        };
        let exact =
            super::exact_places(&line, order, &origin, &[], crate::text::Faces::EMPTY, false);
        assert_eq!(
            exact,
            vec![
                (Length::ZERO, gap),
                (adv + gap, gap),
                ((adv + gap) * 2, Length::ZERO),
            ]
        );
    }

    #[test]
    fn at_label_resets_edge_steps_at_nothing_suffix_boundary() {
        use super::EdgeGlyphs;
        use crate::grid::{Advances, Device};

        let dot = Length::from_units(3_048);
        let device = Device::per_inch(600)
            .unwrap()
            .with_advances(Advances::RightEdge {
                bias: Length::ZERO,
                limit: Length::from_units(4_572),
                segment: dot * 1_024,
                point_steps: None,
                start: f_office_paint::WriterOffset::NONE,
            });
        let numbers = (Length::ZERO, Length::from_units(4_572), dot * 1_024);
        let mut edge = EdgeGlyphs::new(&device);
        let adv = Length::from_units(304_800);
        let _ = edge.edge.place(&device, numbers, Length::ZERO, adv);
        assert!(edge.edge.started());
        edge.at_label(true, None);
        edge.at_label(false, None);
        assert!(!edge.after_label);
        assert!(edge.after_tab);
        // After resetting at the label-to-body boundary, the next glyph starts a fresh segment
        // rather than continuing the label's segment.
        let body_start = Length::from_units(609_600 + 2_000);
        let placed = edge.edge.place(&device, numbers, body_start, adv);
        assert_eq!(placed, device.snap(body_start));
    }

    #[test]
    fn exact_places_splits_mark_shrink_and_carries_auto_space_as_stretch() {
        use crate::layout::line::Origin;
        use crate::layout::line::shift::{AutoSpaceSpread, MarkShrink};
        use crate::lines::{Line, Piece, Placed};
        use crate::text::FaceIndex;

        let adv = Length::from_points(16).unwrap();
        let half = adv.div_toward_zero(2);
        let auto = Length::from_points(4).unwrap();
        let mut g_auto = crate::text::Glyph::plain(FaceIndex::nth(0), '永');
        g_auto.trailing_auto_space = auto;
        let placed = |g: crate::text::Glyph, x: Length, advance: Length| Placed {
            piece: Piece::Glyph(g),
            x,
            advance,
            leader: None,
            tab: None,
        };
        let plain = |ch: char| crate::text::Glyph::plain(FaceIndex::nth(0), ch);
        // Sequence: '永' (0), '「' (1, opening mark), '」' (2, closing mark), '永' with auto_space (3), '1' (4).
        let line = Line {
            placed: vec![
                placed(plain('永'), Length::ZERO, adv),
                placed(plain('「'), adv, adv),
                placed(plain('」'), adv * 2, adv),
                placed(g_auto, adv * 3, adv + auto),
                placed(plain('1'), adv * 4 + auto, half),
            ],
            ..Line::default()
        };
        let shrink = Length::from_units(-50_000);
        let auto_delta = Length::from_units(40_000);
        let origin = Origin {
            mark_shrink: MarkShrink::Uniform(shrink),
            auto_space: AutoSpaceSpread::new(auto_delta, auto),
            ..test_origin()
        };
        let logical = [0, 1, 2, 3, 4];
        let rtl = [false; 5];
        let levels = [0u8; 5];
        let order = super::VisualOrder {
            rtl: &rtl,
            levels: &levels,
            written: 5,
            logical: &logical,
            stretched_bounds: (0, Some(4)),
            end_spaces: 0,
        };
        let exact =
            super::exact_places(&line, order, &origin, &[], crate::text::Faces::EMPTY, false);
        assert_eq!(
            exact,
            vec![
                (Length::ZERO, Length::ZERO),
                (adv + shrink, Length::ZERO),
                (adv * 2 + shrink, shrink),
                (adv * 3 + shrink * 2, auto_delta),
                (adv * 4 + auto + shrink * 2 + auto_delta, Length::ZERO),
            ]
        );
    }

    #[test]
    fn place_stepped_stretch_absorbs_rtl_end_excess_in_trailing_slots() {
        use super::{RightToLeftPlaces, SteppedBidi, place_stepped_stretch};
        use crate::grid::Device;

        let device = Device::per_inch(600).unwrap();
        let dot = device.dots(1);
        let adv = dot * 10;
        let rtl_entry = |piece: usize, step: i64| SteppedBidi {
            piece,
            is_rtl: true,
            at: adv * step,
            own: adv,
            legacy_dash: false,
        };
        // Four RTL glyphs in visual order [0, 1, 2, 3], reading order [3, 2, 1, 0].
        let stepped = [
            rtl_entry(3, 0),
            rtl_entry(2, 1),
            rtl_entry(1, 2),
            rtl_entry(0, 3),
        ];
        let visual_to_stepped = [3, 2, 1, 0];
        let end = adv * 4;

        let run = |excess: i64| -> Vec<Length> {
            let mut out = RightToLeftPlaces::of(4);
            place_stepped_stretch(
                &device,
                &stepped,
                &visual_to_stepped,
                (end, end),
                excess,
                &mut out,
            );
            (0..4).map(|i| out.place(i).unwrap()).collect()
        };

        let base = run(0);
        assert_eq!(base, vec![Length::ZERO, adv, adv * 2, adv * 3]);
        // +1 dot excess: only the reading-order last glyph ([0] visually) moves +1 dot right.
        assert_eq!(run(1), vec![dot, adv, adv * 2, adv * 3]);
        // -1 dot excess: only [0] moves -1 dot left.
        assert_eq!(run(-1), vec![-dot, adv, adv * 2, adv * 3]);
        // +2 dots excess: last two slots shrink by 1 dot each -> [0] +2 dots, [1] +1 dot.
        assert_eq!(run(2), vec![dot * 2, adv + dot, adv * 2, adv * 3]);

        // Embedded LTR run ("123") at the visual left end: reading order [3(RTL), 0('1'), 1('2'), 2('3')].
        let mixed = [
            rtl_entry(3, 0),
            SteppedBidi {
                piece: 0,
                is_rtl: false,
                at: adv,
                own: adv,
                legacy_dash: false,
            },
            SteppedBidi {
                piece: 1,
                is_rtl: false,
                at: adv * 2,
                own: adv,
                legacy_dash: false,
            },
            SteppedBidi {
                piece: 2,
                is_rtl: false,
                at: adv * 3,
                own: adv,
                legacy_dash: false,
            },
        ];
        let mixed_v2s = [1, 2, 3, 0];
        let run_mixed = |excess: i64| -> Vec<Length> {
            let mut out = RightToLeftPlaces::of(4);
            place_stepped_stretch(&device, &mixed, &mixed_v2s, (end, end), excess, &mut out);
            (0..4).map(|i| out.place(i).unwrap()).collect()
        };
        let mixed_base = run_mixed(0);
        // +1 dot excess shrinks '2'->'3' slot: '3' stays fixed, '1' and '2' move +1 dot right.
        assert_eq!(
            run_mixed(1),
            vec![
                mixed_base[0] + dot,
                mixed_base[1] + dot,
                mixed_base[2],
                mixed_base[3]
            ]
        );
        // +2 dots excess shrinks both '1'->'2' and '2'->'3': '3' +0, '2' +1 dot, '1' +2 dots.
        assert_eq!(
            run_mixed(2),
            vec![
                mixed_base[0] + dot * 2,
                mixed_base[1] + dot,
                mixed_base[2],
                mixed_base[3]
            ]
        );
    }

    #[test]
    fn place_stepped_stretch_moves_trailing_zero_advance_combining_marks_with_base() {
        use super::{RightToLeftPlaces, SteppedBidi, place_stepped_stretch};
        use crate::grid::Device;

        let device = Device::per_inch(600).unwrap();
        let dot = device.dots(1);
        let adv = dot * 10;
        let rtl_entry = |piece: usize, step: i64| SteppedBidi {
            piece,
            is_rtl: true,
            at: adv * step,
            own: adv,
            legacy_dash: false,
        };
        // Trailing zero-advance combining mark after the final RTL base letter: reading order
        // [3(base0), 2(base1), 1(base2), 0(mark on base2)]. Both base2 and its mark move +1 dot.
        let voweled = [
            rtl_entry(3, 0),
            rtl_entry(2, 1),
            rtl_entry(1, 2),
            SteppedBidi {
                piece: 0,
                is_rtl: true,
                at: adv * 3,
                own: Length::ZERO,
                legacy_dash: false,
            },
        ];
        let voweled_v2s = [3, 2, 1, 0];
        let voweled_end = adv * 3;
        let run_voweled = |excess: i64| -> Vec<Length> {
            let mut out = RightToLeftPlaces::of(4);
            place_stepped_stretch(
                &device,
                &voweled,
                &voweled_v2s,
                (voweled_end, voweled_end),
                excess,
                &mut out,
            );
            (0..4).map(|i| out.place(i).unwrap()).collect()
        };
        let voweled_base = run_voweled(0);
        assert_eq!(
            run_voweled(1),
            vec![
                voweled_base[0] + dot,
                voweled_base[1] + dot,
                voweled_base[2],
                voweled_base[3],
            ]
        );
    }

    #[test]
    fn classifies_tab_gaps_for_rtl_stretch_after() {
        use super::After;
        use crate::lines::Piece;
        use crate::props::{TabKind, TabStop};

        let pos_tab = Piece::PositionTab(
            None,
            TabStop {
                position: Length::ZERO,
                kind: TabKind::Left,
                leader: None,
            },
        );
        for tab in [Piece::Tab(None), Piece::LabelTab(None), pos_tab] {
            assert!(matches!(After::from_gap(&tab), After::Tab));
        }
        assert!(matches!(
            After::from_gap(&Piece::BorderPad(Length::from_units(100))),
            After::Other
        ));
    }

    #[test]
    fn anchors_rtl_stretch_right_edge_to_tab_stop_dot() {
        use super::{After, RightToLeftPlaces, Stretch, StretchGlyph};
        use crate::quirks::RightToLeftSteps;

        let (device, _, step) = end_move_device_with(|p| p.with_variant(RightToLeftSteps::Nearest));
        let dot = device.dots(1);
        // Three glyphs each 0.35 dot shorter than a whole dot: stepped end (last + width) drifts
        // +1.05 dots right of exact `read` (`530d` vs `529d`). `After::Tab`, `After::Mark`, and
        // `After::Other` (with no pending stretched-space extra) all anchor at `529d`, matching
        // `EdgeSteps::end` rather than the drifted stepped end `530d`.
        let short = Length::from_units(dot.units() * 10 - dot.units() * 35 / 100);
        let base = dot * 500;
        let run = |next: After| -> (Vec<Length>, Option<Length>) {
            let stretch = Stretch {
                glyphs: (0..3)
                    .map(|i| StretchGlyph {
                        piece: i,
                        logical: 2 - i,
                        level: 1,
                        x: base + short * i64::try_from(i).unwrap(),
                        advance: short,
                        stretch: Length::ZERO,
                        spacing: Length::ZERO,
                        grid_pitch: Length::ZERO,
                        device: step,
                        legacy_dash: false,
                        is_space: false,
                        right: Length::ZERO,
                    })
                    .collect(),
                next,
            };
            let mut edge = EdgeGlyphs::new(&device);
            let mut places = RightToLeftPlaces::of(3);
            edge.place_stretch(&device, &stretch, &mut places);
            let xs = (0..3).map(|i| places.place(i).unwrap()).collect();
            (xs, edge.end(&device, base + short * 3))
        };

        let (at_tab, _) = run(After::Tab);
        let (at_mark, _) = run(After::Mark);
        let (at_other, line_end) = run(After::Other);
        assert_eq!(at_tab, at_mark);
        assert_eq!(at_other, at_mark);
        assert_eq!(at_tab[2] + dot * 10, device.snap(base + short * 3));
        assert_eq!(Some(at_other[2] + dot * 10), line_end);
    }

    #[test]
    fn ends_rtl_stretch_before_a_trailing_space_on_the_nearest_dot_where_the_device_says_so() {
        use super::{After, RightToLeftPlaces, Stretch};
        use crate::quirks::RightToLeftSteps;

        let (device, _, step) = end_move_device_with(|p| p.with_variant(RightToLeftSteps::Nearest));
        let dot = device.dots(1);
        // Three glyphs each 0.35 dot shorter than 10 dots: the steps of the space after them in
        // reading order put it 1.05 dots right of their exact end, at `530d`, and the nearest
        // dot of that end is `529d`, where the paragraph mark puts the stretch's edge.
        let short = Length::from_units(dot.units() * 10 - dot.units() * 35 / 100);
        let space = Length::from_units(dot.units() * 5 - dot.units() * 35 / 100);
        let base = dot * 500;
        let run = |next: After, on_dot: bool| -> Vec<Length> {
            let stretch = Stretch {
                glyphs: (0..3)
                    .map(|i| {
                        let x = base + short * i64::try_from(i).unwrap();
                        test_stretch_glyph(i, 2 - i, 1, x, short, step)
                    })
                    .collect(),
                next,
            };
            let mut edge = EdgeGlyphs::new(&device);
            edge.trailing_space_on_dot = on_dot;
            let mut places = RightToLeftPlaces::of(3);
            edge.place_stretch(&device, &stretch, &mut places);
            (0..3).map(|i| places.place(i).unwrap()).collect()
        };

        let at_mark = run(After::Mark, false);
        let on_dot = run(After::Glyph(space, step, true), true);
        let at_steps = run(After::Glyph(space, step, true), false);
        assert_eq!(on_dot, at_mark);
        assert_eq!(on_dot[2] + dot * 10, device.snap(base + short * 3));
        assert_eq!(at_steps[2], on_dot[2] + dot);
        // A space that does not end the paragraph keeps its steps' place under both.
        assert_eq!(
            run(After::Glyph(space, step, false), true),
            run(After::Glyph(space, step, false), false)
        );
    }

    #[test]
    fn keeps_pending_extra_end_for_after_other_ending_with_stretched_space() {
        use super::{After, RightToLeftPlaces, Stretch, StretchGlyph};
        use crate::quirks::{RightToLeftJustifiedLine, RightToLeftSteps};

        let (device, _, step) = end_move_device_with(|p| {
            p.with_variant(RightToLeftSteps::Nearest)
                .with_variant(RightToLeftJustifiedLine::EndsAtEdge)
        });
        let dot = device.dots(1);
        let short = Length::from_units(dot.units() * 10 - dot.units() * 35 / 100);
        // Trailing reading-order glyph (piece 0, logical 2) carries a stretched-space share
        // (`pending = 2d`), so `last + width + pending = 532d`, while `device.snap(read) = 531d`.
        // `After::Other` keeps `last + width + pending`, 1 dot right of `After::Mark`.
        let stretch_share = Length::from_units(dot.units() * 2 + dot.units() / 10);
        let base = dot * 500;
        let run = |next: After| -> Vec<Length> {
            let stretch = Stretch {
                glyphs: vec![
                    StretchGlyph {
                        stretch: stretch_share,
                        ..test_stretch_glyph(0, 2, 1, base, short + stretch_share, step)
                    },
                    test_stretch_glyph(1, 1, 1, base + short + stretch_share, short, step),
                    test_stretch_glyph(2, 0, 1, base + short * 2 + stretch_share, short, step),
                ],
                next,
            };
            let mut edge = EdgeGlyphs::new(&device);
            let mut places = RightToLeftPlaces::of(3);
            edge.place_stretch(&device, &stretch, &mut places);
            (0..3).map(|i| places.place(i).unwrap()).collect()
        };

        let at_other = run(After::Other);
        let at_mark = run(After::Mark);
        assert_eq!(at_other[2], at_mark[2] + dot);
    }

    #[test]
    fn uses_edge_steps_end_for_rtl_tail_end_on_edge_checked_boundaries() {
        use super::{After, RightToLeftPlaces, Stretch};
        use crate::quirks::RightToLeftSteps;

        let (device, _, step) = end_move_device_with(|p| p.with_variant(RightToLeftSteps::Nearest));
        let dot = device.dots(1);
        // Three glyphs (RTL logical 0, embedded LTR logical 1..2), each 0.35 dot shorter than
        // 10 dots so `last + width` drifts +1.05 dots past `EdgeSteps::end`. Visually from left:
        // [LTR1 (piece 0, logical 1), LTR2 (piece 1, logical 2), RTL0 (piece 2, logical 0)].
        let short = Length::from_units(dot.units() * 10 - dot.units() * 35 / 100);
        let base = dot * 500;
        let stretch = |next: After| Stretch {
            glyphs: vec![
                test_stretch_glyph(0, 1, 2, base, short, step),
                test_stretch_glyph(1, 2, 2, base + short, short, step),
                test_stretch_glyph(2, 0, 1, base + short * 2, short, step),
            ],
            next,
        };
        let place = |next: After, word_steps: super::WordSteps| -> Vec<Length> {
            let mut edge = EdgeGlyphs::new(&device);
            edge.word_steps = word_steps;
            let mut places = RightToLeftPlaces::of(3);
            edge.place_stretch(&device, &stretch(next), &mut places);
            (0..3).map(|i| places.place(i).unwrap()).collect()
        };

        // Under edge-checked stepping (`WordSteps::Off`) with `pending == 0`, `tail_end` snaps to
        // `EdgeSteps::end` (529d instead of 530d), shortening the final LTR slot from 10d to 9d so
        // both embedded LTR glyphs sit 1 dot further right than under `WordSteps::Forward`.
        let at_mark = place(After::Mark, super::WordSteps::Off);
        let at_tab = place(After::Tab, super::WordSteps::Off);
        let at_other = place(After::Other, super::WordSteps::Off);
        let script_justified = place(
            After::Mark,
            super::WordSteps::Forward {
                after_space: false,
                ltr: false,
            },
        );
        assert_eq!(at_tab, at_mark);
        assert_eq!(at_other, at_mark);
        assert_eq!(at_mark[0], script_justified[0] + dot);
        assert_eq!(at_mark[1], script_justified[1] + dot);
        assert_eq!(at_mark[2], script_justified[2]);
    }

    #[test]
    fn reports_after_mark_rtl_stretch_end_from_edge_glyphs_end() {
        use super::{After, RightToLeftPlaces, Stretch};
        use crate::quirks::{RightToLeftCount, RightToLeftSteps};

        let (device, _, step) = end_move_device_with(|p| {
            p.with_variant(RightToLeftSteps::Nearest)
                .with_variant(RightToLeftCount::RightEnd)
        });
        let dot = device.dots(1);
        // Starting at +0.45 dot with three 9.75-dot glyphs (29.25d total): under `RightEnd`,
        // `EdgeSteps::end` rounds `500d + 29.25d` to `529d`, while `device.snap(read)` rounds
        // `500.45d + 29.25d = 529.70d` to `530d` (1 dot apart).
        let short = Length::from_units(dot.units() * 10 - dot.units() * 25 / 100);
        let base = Length::from_units(dot.units() * 500 + dot.units() * 45 / 100);
        let stretch = |next: After| Stretch {
            glyphs: vec![
                test_stretch_glyph(0, 2, 1, base, short, step),
                test_stretch_glyph(1, 1, 1, base + short, short, step),
                test_stretch_glyph(2, 0, 1, base + short * 2, short, step),
            ],
            next,
        };
        let written = base + short * 3;
        let run = |next: After| -> (Length, Option<Length>) {
            let mut edge = EdgeGlyphs::new(&device);
            let mut places = RightToLeftPlaces::of(3);
            edge.place_stretch(&device, &stretch(next), &mut places);
            (
                places.place(2).unwrap() + dot * 10,
                edge.end(&device, written),
            )
        };

        // Both `After::Mark` and `After::Other` report the stretch's own visual right edge from
        // `EdgeGlyphs::end`, so `aligned_start` aligns the drawn right edge cleanly to the margin.
        let (mark_right, mark_end) = run(After::Mark);
        let (other_right, other_end) = run(After::Other);
        assert_eq!(mark_end, Some(mark_right));
        assert_eq!(other_end, Some(other_right));
        assert_ne!(mark_right, other_right);
    }

    #[test]
    fn writes_a_tatweel_of_a_kashida_as_a_space_and_a_tatweel_of_the_text_as_itself() {
        let face = FaceIndex::nth(0);
        let mut builder = RunBuilder::new(face);
        for source in [
            crate::text::GlyphSource::Text,
            crate::text::GlyphSource::Kashida,
        ] {
            let glyph = crate::text::Glyph {
                source,
                ..crate::text::Glyph::plain(face, '\u{0640}')
            };
            let placed = Placed {
                piece: Piece::Glyph(glyph),
                x: Length::ZERO,
                advance: glyph.advance,
                leader: None,
                tab: None,
            };
            builder.push((glyph.ch, glyph.id, Some(0)), Length::ZERO, &placed, false);
        }
        assert_eq!(builder.text, "\u{0640} ");
        assert_eq!(builder.glyphs.len(), 2);
    }

    #[test]
    fn writes_a_decomposed_arabic_mark_as_a_space_without_breaking_word_spans() {
        let face = FaceIndex::nth(0);
        let mut builder = RunBuilder::new(face);
        for (ch, source) in [
            ('ن', crate::text::GlyphSource::Text),
            ('ن', crate::text::GlyphSource::Decomposed),
            ('ي', crate::text::GlyphSource::Text),
        ] {
            let glyph = crate::text::Glyph {
                source,
                advance: if source == crate::text::GlyphSource::Decomposed {
                    Length::ZERO
                } else {
                    Length::from_units(10_000)
                },
                ..crate::text::Glyph::plain(face, ch)
            };
            let placed = Placed {
                piece: Piece::Glyph(glyph),
                x: Length::ZERO,
                advance: glyph.advance,
                leader: None,
                tab: None,
            };
            builder.push((glyph.ch, glyph.id, Some(0)), Length::ZERO, &placed, false);
        }
        assert_eq!(builder.text, "ن ي");
        assert!(!builder.starts_with_space);
        assert!(!builder.ends_with_space);
        assert_eq!(builder.words.len(), 1);
    }

    #[test]
    fn ligature_parts_pops_visual_leftmost_character_first() {
        use super::LigatureParts;
        let mut parts = LigatureParts::default();
        let part_a = crate::text::Glyph {
            part: true,
            ..crate::text::Glyph::plain(FaceIndex::nth(0), 'ا')
        };
        assert!(parts.take(&part_a, true, None));
        assert_eq!(parts.peek_first(), Some('ا'));
        assert_eq!(parts.take_first(), Some('ا'));
        assert_eq!(parts.peek_first(), None);
    }

    #[test]
    fn rtl_object_start_leading_space_triggers_for_shifted_marks_only_at_object_start() {
        use super::{RtlLeadAction, RtlLeadCandidate, StepsEndSpace};
        let device = end_move_device_with(|p| {
            p.with_variant(crate::quirks::RightToLeftEndSpaceObject::LeftmostObject)
        })
        .0;
        let dot = device.dots(1);
        let size = Length::from_units(11 * Length::UNITS_PER_POINT);
        let space = StepsEndSpace {
            id: 3,
            advance: dot * 20,
            size,
            written: None,
        };

        // Shifted zero-advance mark at RTL object start emits leading space when slot_left == place.
        let mut edge = EdgeGlyphs::new(&device);
        let lead = RtlLeadCandidate {
            slot_left: dot * 100,
            ch: 'ي',
            shifted_mark: true,
            space,
        };
        let at = edge.place(
            &device,
            (dot * 100, Length::ZERO, size, Length::ZERO),
            (
                (false, 'ي', 'ي'),
                crate::text::FontSide::ComplexScript,
                true,
                None,
                crate::grid::GlyphExtra::NONE,
            ),
            (0, Some(dot * 100), true, Some(lead)),
            None,
        );
        assert_eq!(at, Some(dot * 100));
        assert!(matches!(
            edge.rtl_lead,
            Some(RtlLeadAction::Emit {
                ch: 'ي',
                id: 3,
                shifted_mark: true,
                ..
            })
        ));

        // Mid-object shifted mark (starts = false) does NOT emit a leading space.
        let _ = edge.place(
            &device,
            (dot * 100, Length::ZERO, size, Length::ZERO),
            (
                (false, 'ي', 'ي'),
                crate::text::FontSide::ComplexScript,
                false,
                None,
                crate::grid::GlyphExtra::NONE,
            ),
            (1, Some(dot * 100), true, Some(lead)),
            None,
        );
        assert!(edge.rtl_lead.is_none());
    }

    #[test]
    fn rtl_object_start_leading_space_triggers_for_ligatures_only_when_slot_left_differs() {
        use super::{RtlLeadAction, RtlLeadCandidate, StepsEndSpace};
        let device = end_move_device_with(|p| {
            p.with_variant(crate::quirks::RightToLeftEndSpaceObject::LeftmostObject)
        })
        .0;
        let dot = device.dots(1);
        let size = Length::from_units(11 * Length::UNITS_PER_POINT);
        let space = StepsEndSpace {
            id: 3,
            advance: dot * 20,
            size,
            written: None,
        };

        let mut edge_same = EdgeGlyphs::new(&device);
        let lig_same = RtlLeadCandidate {
            slot_left: dot * 100,
            ch: 'ا',
            shifted_mark: false,
            space,
        };
        let _ = edge_same.place(
            &device,
            (dot * 100, dot * 50, size, Length::ZERO),
            (
                (false, 'ل', 'ل'),
                crate::text::FontSide::ComplexScript,
                true,
                None,
                crate::grid::GlyphExtra::NONE,
            ),
            (0, Some(dot * 100), false, Some(lig_same)),
            None,
        );
        assert!(edge_same.rtl_lead.is_none());

        let mut edge_diff = EdgeGlyphs::new(&device);
        let lig_diff = RtlLeadCandidate {
            slot_left: dot * 101,
            ch: 'ا',
            shifted_mark: false,
            space,
        };
        let _ = edge_diff.place(
            &device,
            (dot * 100, dot * 50, size, Length::ZERO),
            (
                (false, 'ل', 'ل'),
                crate::text::FontSide::ComplexScript,
                true,
                None,
                crate::grid::GlyphExtra::NONE,
            ),
            (0, Some(dot * 100), false, Some(lig_diff)),
            None,
        );
        assert!(matches!(
            edge_diff.rtl_lead,
            Some(RtlLeadAction::Emit {
                ch: 'ا',
                id: 3,
                shifted_mark: false,
                ..
            })
        ));
    }

    #[test]
    fn script_justified_space_dots_distributes_ltr_bresenham_and_rtl_front_loaded() {
        let device = Device::per_inch(600).unwrap();
        let dummy = vec![(0, Length::ZERO, Length::ZERO); 5];
        // LTR: Bresenham floor `((k+1)*D)/N - (k*D)/N` for D=17, N=5 -> [3, 3, 4, 3, 4]
        let ltr = super::script_justified_space_dots(&device, 17, &dummy, false);
        assert_eq!(ltr, vec![3, 3, 4, 3, 4]);
        assert_eq!(ltr.iter().sum::<i64>(), 17);
        // RTL: front-loaded `D/N + (k < D%N)` for D=17, N=5 -> [4, 4, 3, 3, 3]
        let rtl = super::script_justified_space_dots(&device, 17, &dummy, true);
        assert_eq!(rtl, vec![4, 4, 3, 3, 3]);
        assert_eq!(rtl.iter().sum::<i64>(), 17);
        // Zero free dots: all zeros in both directions.
        assert_eq!(
            super::script_justified_space_dots(&device, 0, &dummy, false),
            vec![0; 5]
        );
        assert_eq!(
            super::script_justified_space_dots(&device, 0, &dummy, true),
            vec![0; 5]
        );
    }

    #[test]
    fn placed_slot_dots_spread_the_room_by_the_places_after_the_slots() {
        let device = Device::per_inch(600).unwrap();
        let slots = |widths: &[i64]| {
            let mut at = 0;
            widths
                .iter()
                .enumerate()
                .map(|(index, width)| {
                    at += width;
                    (index, device.dots(at), Length::ZERO)
                })
                .collect::<Vec<_>>()
        };
        // Slots of equal widths take a dot where the even share of the k-th rounded down rises.
        let even = super::placed_slot_dots(14, Length::ZERO, &slots(&[51; 75]));
        let rises: Vec<usize> = (1..)
            .zip(&even)
            .filter(|(_, d)| **d == 1)
            .map(|(k, _)| k)
            .collect();
        assert_eq!(&rises[..4], &[6, 11, 17, 22]);
        assert_eq!(even.iter().sum::<i64>(), 14);
        // Slots of other widths take them by the places of the pieces after them: with the places
        // 100, 110 and 120, 2 dots go to the first and the last slot, where the count would give
        // them to the second and the last.
        let placed = super::placed_slot_dots(2, Length::ZERO, &slots(&[100, 10, 10]));
        assert_eq!(placed, vec![1, 0, 1]);
        // The places count from the line's first glyph.
        let from = super::placed_slot_dots(2, device.dots(50), &slots(&[150, 10, 10]));
        assert_eq!(from, vec![1, 0, 1]);
        assert_eq!(
            super::placed_slot_dots(0, Length::ZERO, &slots(&[5, 5])),
            vec![0, 0]
        );
    }

    /// The slots of `count` glyphs 57 dots wide on the device and about 56.4 dots exact: each
    /// lies 0.6 dot further ahead of its exact place than the one before it.
    fn ahead_slots(device: &Device, count: i64) -> Vec<(usize, Length, Length)> {
        (1..=count)
            .map(|k| {
                let index = usize::try_from(k).unwrap();
                (index, device.dots(57 * k), Length::from_units(171_907 * k))
            })
            .collect()
    }

    /// The limit of 3.5 dots with no first segment, the same along the whole line.
    fn limits_without_segment() -> (Length, Length) {
        (Length::from_units(10_668), Length::ZERO)
    }

    /// The pulls of a line of `count` slots of [`ahead_slots`] that starts at zero with the room
    /// `total` in dots.
    fn pulled_ahead(device: &Device, total: i64, count: i64) -> Vec<i64> {
        super::pulled_slot_dots(
            device,
            total,
            (Length::ZERO, Length::ZERO),
            (&ahead_slots(device, count), &[]),
            limits_without_segment(),
        )
    }

    #[test]
    fn room_dots_count_a_line_on_a_half_dot_to_its_right_edge_in_whole_parts() {
        use crate::layout::decisions::DeviceSlots;
        use crate::layout::line::shift::GapExtra;
        let device = Device::per_inch(600).unwrap();
        let twips = |n: i64| Length::from_units(n * Length::UNITS_PER_TWIP);
        // A column of 9,360 twips at the page's left edge, and a line with a left indent of 12
        // twips (5 dots) whose right edge lies `edge` twips past the column's edge, on a half
        // dot, whose text ends 3 half-EMUs before it, of which its gaps' equal shares leave
        // `rest`, and whose glyphs end on the dot `end`, 2.5 dots before that edge.
        let room = |(edge, end): (i64, i64), rest: i64| {
            let start = twips(12);
            let width = twips(edge) - start;
            let origin = super::Origin {
                gap_extra: GapExtra {
                    rest: Length::from_units(rest),
                    ..GapExtra::default()
                },
                right_edge_rounding: super::super::right_edge_parts_rounding(
                    twips(9_360),
                    start,
                    width,
                ),
                ..test_origin()
            };
            let text_end = twips(edge) - Length::from_units(3);
            super::room_dots(
                &device,
                DeviceSlots::ClusterGaps,
                &origin,
                (text_end, device.dots(end)),
            )
        };
        // The right indent of 18 twips, 3,686.4 parts of 1/4,096 pt, rounds to 3,686: the edge
        // counts 0.4 part further right, and the room rounds up.
        assert_eq!(room((9_342, 3_890), 3), 3);
        // Where the shares leave nothing and the text ends short of the edge, as beside the slot
        // of a trailing combining mark, the room ends about half a half-EMU before its half dot.
        assert_eq!(room((9_342, 3_890), 0), 2);
        // The right indent of 6 twips, 1,228.8 parts, rounds to 1,229: the edge counts 0.2 part
        // further left, and the room rounds down.
        assert_eq!(room((9_354, 3_895), 3), 2);
        // The stretched spaces of a line justified with kashidas count from the dot nearest the
        // exact end of its text, a half dot up.
        let kashida = super::room_dots(
            &device,
            DeviceSlots::StretchedSpaces,
            &test_origin(),
            (twips(9_354), device.dots(3_895)),
        );
        assert_eq!(kashida, 3);
    }

    #[test]
    fn pulled_slot_dots_give_back_the_room_where_a_glyph_lies_too_far_ahead() {
        let device = Device::per_inch(600).unwrap();
        // The 6th glyph lies 3.6 dots ahead and moves back; the 8th and the 10th then lie 3.8 and
        // 4.0 dots ahead and move back too, until the line has given back its 3 dots.
        let three = pulled_ahead(&device, -3, 20);
        let at: Vec<usize> = (1..)
            .zip(&three)
            .filter(|(_, d)| **d == -1)
            .map(|(k, _)| k)
            .collect();
        assert_eq!(at, vec![6, 8, 10]);
        assert_eq!(three.iter().sum::<i64>(), -3);
        // A smaller room stops the pulls sooner, at the same places.
        let one = pulled_ahead(&device, -1, 20);
        assert_eq!(one.iter().position(|d| *d == -1), Some(5));
        assert_eq!(one.iter().sum::<i64>(), -1);
    }

    #[test]
    fn pulled_slot_dots_give_the_rest_less_one_dot_to_the_last_slots() {
        let device = Device::per_inch(600).unwrap();
        // What the line has not given back by its last slot, less one dot, goes to the last free
        // slots, from the last backward: the 6th, 8th and 10th glyphs give back 3 of 5 dots, and
        // the 9th one more.
        assert_eq!(
            pulled_ahead(&device, -5, 10),
            vec![0, 0, 0, 0, 0, -1, 0, -1, -1, -1]
        );
        // A line one dot short of its room by its last slot keeps it.
        assert_eq!(
            pulled_ahead(&device, -4, 10),
            vec![0, 0, 0, 0, 0, -1, 0, -1, 0, -1]
        );
    }

    #[test]
    fn pulled_slot_dots_count_the_places_from_the_first_glyph() {
        let device = Device::per_inch(600).unwrap();
        // The places count from the line's first glyph, on the device and exact.
        let moved: Vec<_> = ahead_slots(&device, 20)
            .into_iter()
            .map(|(index, after, exact)| {
                (
                    index,
                    after + device.dots(7),
                    exact + Length::from_units(20_000),
                )
            })
            .collect();
        let from = super::pulled_slot_dots(
            &device,
            -3,
            (device.dots(7), Length::from_units(20_000)),
            (&moved, &[]),
            limits_without_segment(),
        );
        assert_eq!(from, pulled_ahead(&device, -3, 20));
    }

    #[test]
    fn pulled_slot_dots_scale_the_exact_places_within_the_first_segment() {
        let device =
            Device::per_inch(600)
                .unwrap()
                .with_advances(crate::grid::Advances::RightEdge {
                    bias: Length::ZERO,
                    limit: Length::ZERO,
                    segment: Length::ZERO,
                    point_steps: std::num::NonZeroU32::new(1_024),
                    start: f_office_paint::WriterOffset::NONE,
                });
        // Within the first segment of 1,024 dots, the exact place counts scaled by 12,801/12,800:
        // a glyph 3.52 dots ahead of it at 57 dots still lies more than 3.5 dots ahead, and at
        // 900 dots, where the scale adds 0.07 dots, it does not. Past the segment it does again.
        let limits = (Length::from_units(10_668), device.dots(1_024));
        let pulled = |at: i64| {
            let slots = [(
                1,
                device.dots(at),
                device.dots(at) - Length::from_units(10_729),
            )];
            let origin = (Length::ZERO, Length::ZERO);
            super::pulled_slot_dots(&device, -1, origin, (&slots, &[]), limits)
        };
        assert_eq!(pulled(57), vec![-1]);
        assert_eq!(pulled(900), vec![0]);
        assert_eq!(pulled(1_100), vec![-1]);
    }

    #[test]
    fn pulled_slot_dots_count_the_exact_places_with_their_drift() {
        let device = Device::per_inch(600).unwrap();
        let ahead = Length::from_units(10_668);
        // One slot whose piece lies one half-EMU more than 3.5 dots ahead of its exact place in
        // whole half-EMUs.
        let at = device.dots(100);
        let slots = [(1, at, at - ahead - Length::from_units(1))];
        let limits = (ahead, Length::ZERO);
        let pulled = |drift: Exact| {
            super::pulled_slot_dots(
                &device,
                -1,
                (Length::ZERO, Length::ZERO),
                (&slots, &[drift]),
                limits,
            )
        };
        assert_eq!(pulled(Exact::ZERO), vec![-1]);
        assert_eq!(pulled(Exact::new(3, 4)), vec![-1]);
        // A drift of one half-EMU puts it exactly 3.5 dots ahead, where it stays, and so does a
        // larger one.
        assert_eq!(pulled(Exact::new(1, 1)), vec![0]);
        assert_eq!(pulled(Exact::new(5, 4)), vec![0]);
    }

    #[test]
    fn script_justified_space_dots_absorbs_negative_device_overflow_word_by_word() {
        let device = Device::per_inch(600).unwrap();
        // Three words with cumulative natural device overshoots +3d, +5d, +7d (+3, +2, +2 per word).
        let spaces = vec![
            (1, device.dots(103), device.dots(100)),
            (2, device.dots(205), device.dots(200)),
            (3, device.dots(307), device.dots(300)),
        ];
        // Overflow D = -5d: first space absorbs 3d, second absorbs 2d, third absorbs 0d.
        assert_eq!(
            super::script_justified_space_dots(&device, -5, &spaces, false),
            vec![-3, -2, 0]
        );
        // Overflow D = -4d: first absorbs 3d, second absorbs 1d, third absorbs 0d.
        assert_eq!(
            super::script_justified_space_dots(&device, -4, &spaces, false),
            vec![-3, -1, 0]
        );
        // Overflow D = -9d exceeds total overshoot (+7d): capped at each word's overshoot.
        assert_eq!(
            super::script_justified_space_dots(&device, -9, &spaces, false),
            vec![-3, -2, -2]
        );
    }

    #[test]
    fn place_stretch_anchors_after_tab_from_column_right_and_absorbs_far_edge_excess() {
        use super::{After, DeviceStep, EdgeGlyphs, RightToLeftPlaces, Stretch};
        use crate::quirks::{LineStartHalves, RightToLeftLineEdge};

        let device = Device::per_inch_with(600, |p| {
            p.with_variant(RightToLeftLineEdge::FromColumnRight)
                .with_variant(LineStartHalves::FixedPoint)
        })
        .with_advances(crate::grid::Advances::RightEdge {
            bias: Length::ZERO,
            limit: Length::from_units(4_000),
            segment: Length::from_units(10_000_000),
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        let step = DeviceStep {
            size: Length::from_points(12).unwrap(),
            measured: None,
            without_bias: false,
            rounding: None,
            spacing: Length::ZERO,
            counted_extra: None,
            short_ease: Length::ZERO,
        };
        let dot = device.dots(1);
        let adv = dot * 10;
        let col_right = dot * 400;
        // Exact unshifted tab stop at 340d (60d left of col_right); aligned_start shifted x by +2d
        // (e.g., from a label after the tab), so `first.x` sits at 302d and `read` at 342d.
        let x_shift = dot * 2;
        let first_x = dot * 300 + x_shift;
        let glyphs = (0..4)
            .map(|i| {
                test_stretch_glyph(
                    i,
                    3 - i,
                    1,
                    first_x + adv * i64::try_from(i).unwrap(),
                    adv,
                    step,
                )
            })
            .collect();
        let stretch = Stretch {
            glyphs,
            next: After::Tab,
        };
        let mut edge = EdgeGlyphs::new(&device);
        edge.rtl_tab_anchor = Some((col_right, x_shift));
        // Far edge lies at 298d while unadjusted stretch_left lands at 340d - 40d = 300d
        // (past = -2d -> excess = -1d, moving visual [0] left by 1d to 299d).
        edge.rtl_far_edge = Some(dot * 298);
        let mut out = RightToLeftPlaces::of(4);
        edge.place_stretch(&device, &stretch, &mut out);
        // Visual [3] anchors at 340d - 10d = 330d (unaffected by +2d x_shift); visual [0] absorbs
        // excess = -1d and moves from 300d to 299d.
        assert_eq!(out.place(3), Some(dot * 330));
        assert_eq!(out.place(2), Some(dot * 320));
        assert_eq!(out.place(1), Some(dot * 310));
        assert_eq!(out.place(0), Some(dot * 299));
    }

    fn embedded_ltr_test_device() -> (Device, super::DeviceStep) {
        use super::DeviceStep;
        use crate::quirks::RightToLeftJustifiedLine;

        let device = Device::per_inch_with(600, |p| {
            p.with_variant(RightToLeftJustifiedLine::EndsAtEdge)
        })
        .with_advances(crate::grid::Advances::RightEdge {
            bias: Length::ZERO,
            limit: Length::from_units(4_000),
            segment: Length::from_units(10_000_000),
            point_steps: None,
            start: f_office_paint::WriterOffset::NONE,
        });
        let step = DeviceStep {
            size: Length::from_points(12).unwrap(),
            measured: None,
            without_bias: false,
            rounding: None,
            spacing: Length::ZERO,
            counted_extra: None,
            short_ease: Length::ZERO,
        };
        (device, step)
    }

    #[test]
    fn place_stretch_excludes_extra_from_embedded_ltr_own_span() {
        use super::{After, EdgeGlyphs, RightToLeftPlaces, Stretch};

        let (device, step) = embedded_ltr_test_device();
        let dot = device.dots(1);

        // Case 1: Embedded LTR trailing stretched/shrunk space at reading end (`After::Other`).
        // Visual order: [0] LTR 'a' (10d, logical 1), [1] LTR space (10d + stretch, logical 2),
        // [2] RTL glyph (10d, logical 0). Total exact span = 30d + stretch.
        for stretch_dots in [2_i64, -4_i64] {
            let s = dot * stretch_dots;
            let first_x = dot * 100;
            let ltr_a = test_stretch_glyph(0, 1, 2, first_x, dot * 10, step);
            let mut ltr_sp = test_stretch_glyph(1, 2, 2, first_x + dot * 10, dot * 10 + s, step);
            ltr_sp.stretch = s;
            ltr_sp.is_space = true;
            let rtl_g = test_stretch_glyph(2, 0, 1, first_x + dot * 20 + s, dot * 10, step);
            let stretch = Stretch {
                glyphs: vec![ltr_a, ltr_sp, rtl_g],
                next: After::Other,
            };
            let mut edge = EdgeGlyphs::new(&device);
            let mut out = RightToLeftPlaces::of(3);
            edge.place_stretch(&device, &stretch, &mut out);
            // Rightmost RTL glyph lands at (100 + 30 + stretch_dots) - 10 = 120 + stretch_dots
            // (counting stretch once, not twice), while LTR 'a' stays at 100d.
            assert_eq!(out.place(2), Some(dot * (120 + stretch_dots)));
            assert_eq!(out.place(0), Some(dot * 100));
        }

        // Case 2: Embedded LTR glyph with non-zero w:spacing at reading end (`After::Other`).
        let spacing = dot * 3;
        let first_x = dot * 100;
        let mut ltr_end = test_stretch_glyph(0, 1, 2, first_x, dot * 10 + spacing, step);
        ltr_end.spacing = spacing;
        let mut rtl_first =
            test_stretch_glyph(1, 0, 1, first_x + dot * 10 + spacing, dot * 10, step);
        rtl_first.spacing = Length::ZERO;
        let stretch = Stretch {
            glyphs: vec![ltr_end, rtl_first],
            next: After::Other,
        };
        let mut edge = EdgeGlyphs::new(&device);
        let mut out = RightToLeftPlaces::of(2);
        edge.place_stretch(&device, &stretch, &mut out);
        // Total span is 10d + 13d = 23d -> RTL glyph at 123d - 10d = 113d (not 116d!).
        assert_eq!(out.place(1), Some(dot * 113));
        assert_eq!(out.place(0), Some(dot * 100));
    }

    #[test]
    fn place_stretch_uses_edge_steps_end_for_fractional_embedded_ltr_spacing() {
        use super::{After, EdgeGlyphs, RightToLeftPlaces, Stretch};

        let (device, step) = embedded_ltr_test_device();
        let dot = device.dots(1);

        // Fractional-dot w:spacing on trailing embedded LTR glyphs uses `EdgeSteps::end`
        // rather than `last + width + pending` on both `After::Other` and `After::Mark`, so
        // accumulated sub-dot spacing drift does not shift the stretch by 1 dot.
        let frac_sp = Length::from_units(1_000); // 1/3 of a 600-dpi dot (3_048 units/dot) -> 0d each
        let mut glyphs = Vec::new();
        let mut cur_x = dot * 100;
        for i in 0..4_usize {
            let mut g = test_stretch_glyph(i, i + 1, 2, cur_x, dot * 10 + frac_sp, step);
            g.spacing = frac_sp;
            cur_x += dot * 10 + frac_sp;
            glyphs.push(g);
        }
        // Visual last is the RTL prefix (logical 0); total exact span = 50d + 4_000u = 51.312d -> 51d.
        glyphs.push(test_stretch_glyph(4, 0, 1, cur_x, dot * 10, step));
        for next in [After::Other, After::Mark] {
            let stretch = Stretch {
                glyphs: glyphs.clone(),
                next,
            };
            let mut edge = EdgeGlyphs::new(&device);
            let mut out = RightToLeftPlaces::of(5);
            edge.place_stretch(&device, &stretch, &mut out);
            // EdgeSteps::end rounds 100d + 50d + 4_000u = 151.312d -> 151d; RTL glyph lands at
            // 151d - 10d = 141d and first LTR glyph stays at 100d (no 1-dot drift).
            assert_eq!(out.place(4), Some(dot * 141));
            assert_eq!(out.place(0), Some(dot * 100));
        }
    }

    #[test]
    fn outlined_run_keeps_device_places_and_srgb_colors_under_theme_outline() {
        use crate::grid::Advances;
        use crate::layout::testing::{Fake, NORMAL, on_base_with, pass_on};
        use crate::numbering::Numbering;
        use crate::quirks::TextOutlineColor;
        use crate::text::ShaperSettings;
        use f_office_paint::{GlyphRun, GroupPlaces, Item, Offset, Rgb, Writer, WriterOffset};

        fn find_own_outlined(items: &[Item]) -> Option<&GlyphRun> {
            items.iter().find_map(|item| match item {
                Item::Group(group) if group.places == GroupPlaces::Own => {
                    group.items.iter().find_map(|inner| match inner {
                        Item::Glyphs(run) if run.outline.is_some() => Some(run),
                        _ => None,
                    })
                }
                _ => None,
            })
        }

        let shift = WriterOffset::EveryPage(Offset::Share {
            share: 100,
            bias: 2_540,
            step: 1,
        });
        let (mut device, quirks) = on_base_with(|p| p.with_variant(TextOutlineColor::Theme));
        device = device.with_advances(Advances::RightEdge {
            bias: Length::ZERO,
            limit: Length::from_units(10_000),
            segment: Length::from_units(10_000_000),
            point_steps: None,
            start: shift,
        });
        let shaper = ShaperSettings::base_with(|p| p.with_variant(TextOutlineColor::Theme));
        let w14 = "http://schemas.microsoft.com/office/word/2010/wordml";
        let body = format!(
            concat!(
                r#"<w:p><w:r><w:rPr><w:color w:val="F7CAAC"/><w:sz w:val="96"/>"#,
                r#"<w14:textOutline xmlns:w14="{w14}" w14:w="11112"><w14:solidFill><w14:srgbClr w14:val="ED7D31"/></w14:solidFill></w14:textOutline>"#,
                r#"</w:rPr><w:t>Sample</w:t></w:r></w:p>"#,
                r#"<w:p><w:r><w:rPr><w:color w:val="F7CAAC"/><w:sz w:val="96"/></w:rPr><w:t>Sample</w:t></w:r></w:p>"#,
            ),
            w14 = w14
        );
        let mut list = pass_on(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            (device, quirks, crate::layout::EarlierPass::default()),
            &(&Fake, shaper),
        )
        .list;
        let own_y_before = find_own_outlined(list.pages()[0].items())
            .expect("outlined run")
            .glyphs[0]
            .y;
        Writer::new(Length::from_units(1))
            .unwrap()
            .with_horizontal_offset(shift)
            .with_vertical_offset(shift)
            .finish(&mut list);
        let items = list.pages()[0].items();
        let own_run = find_own_outlined(items).expect("outlined run wrapped in GroupPlaces::Own");
        assert_eq!(own_run.glyphs[0].x, Length::from_points(72).unwrap());
        assert_eq!(own_run.glyphs[0].y, own_y_before);
        assert_eq!(
            own_run.color,
            Rgb {
                r: 246,
                g: 202,
                b: 172
            }
        );
        assert_eq!(
            own_run.outline.unwrap().color,
            Rgb {
                r: 237,
                g: 124,
                b: 48
            }
        );
        let plain_run = items
            .iter()
            .find_map(|item| match item {
                Item::Glyphs(run) if run.outline.is_none() => Some(run),
                _ => None,
            })
            .expect("plain top-level GlyphRun");
        assert!(plain_run.glyphs[0].x > Length::from_points(72).unwrap());
        assert_eq!(
            plain_run.color,
            Rgb {
                r: 247,
                g: 202,
                b: 172
            }
        );
    }

    #[test]
    fn drawn_before_distinguishes_normal_math_from_outside_text() {
        use super::DrawnBefore;
        use crate::props::EquationOuter;
        use crate::text::{MathFace, MathRole};

        let outside = MathFace {
            role: MathRole::Plain,
            outer: EquationOuter::Outside,
            ..MathFace::default()
        };
        let normal_math = MathFace {
            role: MathRole::Plain,
            outer: EquationOuter::Inside,
            ..MathFace::default()
        };
        let equation = MathFace {
            role: MathRole::Equation,
            outer: EquationOuter::Inside,
            ..MathFace::default()
        };

        // Sentinels for typed Unicode math spaces (other than U+00A0) have `whitespace = false`
        // under `char::is_whitespace` yet still classify as `EquationTypedSpace`.
        for (math, whitespace, typed, expected) in [
            (None, false, false, DrawnBefore::Text),
            (Some(outside), false, false, DrawnBefore::Text),
            (Some(outside), true, true, DrawnBefore::Text),
            (Some(normal_math), false, false, DrawnBefore::NormalMath),
            (Some(normal_math), true, true, DrawnBefore::NormalMath),
            (Some(equation), false, false, DrawnBefore::Equation),
            (Some(equation), true, false, DrawnBefore::EquationAutoSpace),
            (Some(equation), true, true, DrawnBefore::EquationTypedSpace),
            (Some(equation), false, true, DrawnBefore::EquationTypedSpace),
        ] {
            assert_eq!(DrawnBefore::of(math, whitespace, typed), expected);
        }
    }

    /// Proportional East Asian test font: ideographs and `「` are 1000 UPM while `の` (`U+306E`)
    /// is 900 UPM, so `takes_half_cell` is true for `の` and false for ideographs (`漢`).
    struct ProportionalEa;

    impl crate::Fonts for ProportionalEa {
        fn face(
            &self,
            family: &f_office_fonts::FamilyName,
            bold: bool,
            italic: bool,
        ) -> Option<crate::ChosenFace> {
            let mut chosen = crate::layout::testing::Fake.face(family, bold, italic)?;
            chosen.metrics.east_asian = true;
            Some(chosen)
        }
        fn glyph(&self, font: f_office_fonts::FontId, ch: char) -> Option<u32> {
            crate::layout::testing::Fake.glyph(font, ch)
        }
        fn advance(&self, _font: f_office_fonts::FontId, glyph: u32) -> Option<u16> {
            match char::from_u32(glyph) {
                Some('\u{306E}') => Some(900),
                Some(ch) if ch > '\u{00FF}' => Some(1000),
                _ => Some(500),
            }
        }
    }

    #[test]
    fn half_cell_proportional_kana_steps_grid_pitch_once_not_doubled() {
        use crate::body::Body;
        use crate::grid::{Advances, Device};
        use crate::layout::testing::{NORMAL, base_context, on_base_with, parse, sections_of};
        use crate::layout::{Context, Layout, Stories};
        use crate::mode::{CompatibilityMode, ModeRules};
        use crate::ns::W;
        use crate::quirks::DeviceAdvance;
        use crate::reader::PartReader;
        use crate::styles::{FontTable, FullWidthSpacing, Settings, Styles, Theme};
        use crate::text::{Shaper, ShaperSettings};
        use f_office_paint::{Item, WriterOffset};

        let (base_device, quirks) =
            on_base_with(|p| p.with_variant(DeviceAdvance::ExtrasOnTheirOwn));
        let device =
            Device::per_inch_with(600, |p| p.with_variant(DeviceAdvance::ExtrasOnTheirOwn))
                .with_advances(Advances::RightEdge {
                    bias: Length::ZERO,
                    limit: Length::from_units(Length::FILE_LIMIT),
                    segment: base_device.dots(1_024),
                    point_steps: None,
                    start: WriterOffset::NONE,
                });
        let dot = device.dots(1);
        let mode_rules = ModeRules::of(CompatibilityMode::read(Some(15)));
        let settings = Settings {
            mode_rules,
            full_width_spacing: FullWidthSpacing::Twice,
            ..Settings::default()
        };
        let shaper_settings = ShaperSettings::of(&settings, &quirks, device.dot_size());
        let styles_doc = parse(&format!(
            r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault/><w:pPrDefault/></w:docDefaults>{NORMAL}</w:styles>"#
        ));
        let styles = Styles::read(
            &mut PartReader::new(&styles_doc),
            styles_doc.root().unwrap(),
        );
        let (theme, table) = (Theme::default(), FontTable::default());

        let first_step = |text: &str, char_space: i32| -> i64 {
            let body_doc = parse(&format!(
                concat!(
                    r#"<w:body xmlns:w="{W}">"#,
                    r#"<w:p><w:pPr><w:snapToGrid w:val="0"/><w:jc w:val="left"/></w:pPr>"#,
                    r#"<w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#,
                    r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/>"#,
                    r#"<w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/>"#,
                    r#"<w:docGrid w:type="linesAndChars" w:linePitch="286" w:charSpace="{char_space}"/>"#,
                    r#"</w:sectPr></w:body>"#,
                ),
                W = W,
                text = text,
                char_space = char_space
            ));
            let body = Body::read(
                &mut PartReader::new(&body_doc),
                body_doc.root().unwrap(),
                (
                    crate::reader::settings::ReaderSettings::of(&quirks),
                    mode_rules,
                ),
            );
            let sections = sections_of(&body, &Stories::default());
            let context = Context {
                device,
                quirks,
                ..base_context(&styles, &settings)
            };
            let stories = context.for_stories();
            let list = Layout::new(
                (&context, &stories),
                &sections,
                Shaper::new(&ProportionalEa, &theme, &table, &shaper_settings),
            )
            .run_with_wraps(&body)
            .list;
            let xs: Vec<Length> = list.pages()[0]
                .items()
                .iter()
                .flat_map(|item| match item {
                    Item::Glyphs(run) => run.glyphs.iter().map(|g| g.x).collect::<Vec<_>>(),
                    _ => Vec::new(),
                })
                .collect();
            assert_eq!(xs.len(), 2);
            (xs[1] - xs[0]).units() / dot.units()
        };

        // 10 pt at 600 DPI: 漢 = 83.33d (own step 83d), の = 75.00d (own step 75d).
        // charSpace = +3686 (+0.90 pt = +7.50d full, +0.45 pt = +3.75d half):
        //   の (half cell, single):  75 + trunc(3.75)     = 78d (not 75 + 2*trunc(1.875) = 77d!)
        //   漢 (full cell, doubled): 83 + 2 * trunc(3.75) = 89d
        assert_eq!(first_step("のの", 3686), 78);
        assert_eq!(first_step("漢の", 3686), 89);

        // charSpace = -1434 (-0.35 pt = -2.92d full, -0.175 pt = -1.46d half):
        //   の (half cell, single):  75 + trunc(-1.46)     = 74d (not 75 + 2*trunc(-0.73) = 75d!)
        //   漢 (full cell, doubled): 83 + 2 * trunc(-1.46) = 81d
        assert_eq!(first_step("のの", -1434), 74);
        assert_eq!(first_step("漢の", -1434), 81);
    }
}
