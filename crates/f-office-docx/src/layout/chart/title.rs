//! The text of a drawn chart's own title where the target's quirk
//! `ChartPlotArea` is `FontLines` and the reader keeps the title's text. Each paragraph of the
//! chart's title goes on as many lines as its width needs: a line holds the most whole words
//! that are not wider than a share of the frame's width less a length. Each line stands
//! centered on the frame in the title's face at its size, below the frame's top, or, for a
//! title at the corner of its manual layout, centered on its widest line in a box at that
//! corner. The lines of a mixed-format title serve the titles beside its axes too.

use f_office_paint::{Item, Rgb};
use f_office_units::scale::{DRAWING_WHOLE, THOUSANDTHS};
use f_office_units::{Edges, Length};

use crate::chart::{
    AxisTitle, LayoutCorner, LayoutMode, Title, TitleParagraph, TitleRun, TitleText,
};
use crate::grid::{Device, Rounding, TextObject};
use crate::layout::{Layout, decisions};
use crate::params::{
    CHART_TEXT_UNIT, CHART_TITLE_CORNER_LEFT, CHART_TITLE_CORNER_TOP, CHART_TITLE_LINE_INSET,
    CHART_TITLE_LINE_SHARE, CHART_TITLE_LINE_TOP, CHART_TITLE_START_ROOM, CHART_TITLE_START_SHARE,
    CHART_TRENDLINE_SCRIPT_SCALE,
};
use crate::props::RunProps;

use super::downward::DownwardLetters;
use super::labels::{ChartText, LineDots, RunSteps};
use super::wrap::{WordBreaks, wrap_word_spans};
use super::{ONE, share};

impl Layout<'_> {
    /// The lines of the chart's title `title` in the frame `frame`, or `None` when F-Office does
    /// not draw its text ([`Title::text`]) or does not break it ([`Self::title_lines`]). Each
    /// line is centered by the sum of its advances in the title's face at its size: on the
    /// frame, or on the title's widest line at the corner of its manual layout
    /// ([`corner_place`]). The first baseline lies the face's single line, less its win
    /// descent, below the line's top: [`CHART_TITLE_LINE_TOP`] below the frame's top, or
    /// [`CHART_TITLE_CORNER_TOP`] below the corner. Each further line lies one single line
    /// lower. An empty line draws nothing and keeps its place.
    pub(super) fn chart_title(&mut self, title: &Title, frame: Edges<Length>) -> Option<Vec<Item>> {
        let text = title.text.as_ref()?;
        if let Some(styled) = text.styled_lines.as_deref() {
            return self.styled_chart_title(title, styled, frame);
        }
        let lines = self.title_lines(title, frame)?;
        let props = title_props(title.size, text);
        let face = self.shaper.face(&props, true)?;
        let face = self.shaper.faces().get(face)?;
        let line = face.line_height();
        let descent = face.win_line() - face.win_top();
        let color = self.label_color(text.fill.as_ref());
        let (middle, top) = match title.corner {
            None => (None, frame.top + CHART_TITLE_LINE_TOP),
            Some(corner) => {
                let (middle, top) = corner_place(frame, corner, &lines, line)?;
                (Some(middle), top)
            }
        };
        let mut box_top = top;
        let mut items = Vec::with_capacity(lines.len());
        for shaped in lines {
            let (line_top, height) = title_line(shaped.iter(), (line - descent, line));
            if let Some(shaped) = shaped {
                let mut reached = LineDots::default();
                let shaped = self.boxed_steps(shaped, &mut reached);
                let start = self.title_start((frame, middle), shaped.width(), &reached);
                let place = (start, box_top + self.boxed_top(line_top));
                self.push_title_text(shaped, (place, middle.is_none()), color, &mut items)?;
            }
            box_top += height;
        }
        Some(items)
    }

    /// Lays out a mixed-format chart title whose styled paragraphs are `paragraphs`.
    fn styled_chart_title(
        &mut self,
        title: &Title,
        paragraphs: &[TitleParagraph],
        frame: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let lines = self.styled_title_lines(title, paragraphs, frame)?;
        let widest = lines.iter().map(|l| l.width).max().unwrap_or_default();
        let block_h: Length = lines.iter().map(|l| l.height).sum();
        let (middle, top) = match title.corner {
            None => (None, frame.top + CHART_TITLE_LINE_TOP),
            Some(corner) => {
                let (middle, top) = corner_place_width(frame, corner, widest, block_h)?;
                (Some(middle), top)
            }
        };
        let mut box_top = top;
        let mut items = Vec::with_capacity(lines.len());
        for line in lines {
            let (line_top, height) = title_line(
                line.runs.iter().map(|run| &run.text),
                (line.height - line.descent, line.height),
            );
            let baseline = box_top + self.boxed_top(line_top);
            let (line, reached) = self.title_line_steps(line);
            let mut cursor = self.title_start((frame, middle), line.width, &reached);
            for run in line.runs {
                let width = run.text.width();
                let place = (cursor, baseline - run.y_lift);
                self.push_title_text(run.text, (place, middle.is_none()), run.color, &mut items)?;
                cursor += width;
            }
            box_top += height;
        }
        Some(items)
    }

    /// Where a line of the chart's title starts in the frame `frame`, whose glyphs step by `width`
    /// and reach `line`: half of it before the middle `middle` that the title's place in the file
    /// gives, or before that of the frame.
    ///
    /// A target that steps it by whole dots rounds the start once ([`rounded_start`]).
    fn title_start(
        &self,
        (frame, middle): (Edges<Length>, Option<Length>),
        width: Length,
        line: &LineDots,
    ) -> Length {
        let middle = middle.unwrap_or((frame.left + frame.right).div_toward_zero(2));
        middle - self.boxed_half(width, line)
            + self.start_move(frame, width, CHART_TITLE_START_SHARE)
    }

    /// How far right of half its dots before its middle a level text box `width` wide starts in a
    /// chart of the frame `frame`, whatever its middle, on a target that steps it by whole dots:
    /// what the one rounding of its start ([`rounded_start`]) moves it, by the chart's width counted
    /// `share` times, [`CHART_TITLE_START_SHARE`] or
    /// [`CHART_LABEL_START_SHARE`](crate::params::CHART_LABEL_START_SHARE).
    pub(super) fn start_move(&self, frame: Edges<Length>, width: Length, share: i64) -> Length {
        if !decisions::chart_boxes_on_dots(&self.context.quirks) {
            return Length::ZERO;
        }
        let half = width.div_toward_zero(2);
        let dots = self.device.dots(self.device.count(half, Rounding::Up));
        rounded_start(&self.device, (frame.right - frame.left, share), width) + dots - half
    }

    /// The text `text` of a text box of its own, as a title or a data label, with the steps that
    /// the target takes: whole dots ([`ChartText::on_dots`]), or its advances.
    /// `line` counts how far the line reaches before the text and after it.
    pub(super) fn boxed_steps(&self, text: ChartText, line: &mut LineDots) -> ChartText {
        if decisions::chart_boxes_on_dots(&self.context.quirks) {
            text.on_dots(&self.device, line, |run, glyph, advance| {
                self.boxed_glyph_dots(run, glyph, advance)
            })
        } else {
            text
        }
    }

    /// The whole dots by which the glyph `glyph` of the run `run` of such a text steps, whose
    /// advance with its kerning is `advance` at the size in the markup: the width that the
    /// instructions of its font give it at the drawn size, and the kerning in whole dots; for a
    /// font without them, the nearest dots to both together.
    fn boxed_glyph_dots(&self, run: &RunSteps, glyph: u32, advance: Length) -> Length {
        let per_em = self.device.count(run.size, Rounding::HalfUp);
        let units = self.shaper.font_advance(run.font, glyph).unwrap_or(0);
        let kerning = advance - run.advance(units);
        match self.shaper.hinted_advance(run.font, glyph, per_em) {
            Some(width) => self.device.dots(width) + self.device.snap(run.drawn(kerning)),
            None => self.device.snap(run.drawn(advance)),
        }
    }

    /// The line `line` of a title with the steps of each of its runs ([`Self::boxed_steps`]) and
    /// their width, and how far it reaches.
    pub(super) fn title_line_steps(
        &self,
        mut line: StyledTitleLine,
    ) -> (StyledTitleLine, LineDots) {
        let mut reached = LineDots::default();
        if decisions::chart_boxes_on_dots(&self.context.quirks) {
            line.runs = (line.runs.into_iter())
                .map(|run| ShapedTitleRun {
                    text: self.boxed_steps(run.text, &mut reached),
                    ..run
                })
                .collect();
            line.width = line.runs.iter().map(|run| run.text.width()).sum();
        }
        (line, reached)
    }

    /// How far a line `width` wide of such a text starts before its middle: half its width; on a
    /// target that steps it by whole dots, rounded up to whole dots and less what the half of its
    /// width by the advances loses ([`LineDots::half_rest`]), where the line reaches `line`.
    pub(super) fn boxed_half(&self, width: Length, line: &LineDots) -> Length {
        let half = width.div_toward_zero(2);
        if decisions::chart_boxes_on_dots(&self.context.quirks) {
            self.device.dots(self.device.count(half, Rounding::Up)) - line.half_rest()
        } else {
            half
        }
    }

    /// How far the baseline of a line of such a text lies below the line's top, `exact` by its
    /// face: the nearest whole dots on a target that steps it by whole dots.
    pub(super) fn boxed_top(&self, exact: Length) -> Length {
        if decisions::chart_boxes_on_dots(&self.context.quirks) {
            self.device.snap(exact)
        } else {
            exact
        }
    }

    /// Appends the items of the text `text` of the chart's title from `start` on `baseline`: on the
    /// steps of the target's writer ([`Self::on_writer_steps`]) where `exact` says that the title
    /// has no place of its own in the file.
    fn push_title_text(
        &self,
        text: ChartText,
        ((start, baseline), exact): ((Length, Length), bool),
        color: Rgb,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let first = items.len();
        text.push_items(start, baseline, color, items)?;
        if exact {
            self.on_writer_steps(items.get_mut(first..).unwrap_or_default());
        }
        Some(())
    }

    /// Puts the glyphs of the level runs `items` on the steps of the target's writer, where its
    /// text steps by whole dots ([`TextObject::written_reaches`]): the chart's title and the
    /// category names of a non-3-D chart.
    pub(super) fn on_writer_steps(&self, items: &mut [Item]) {
        if !decisions::chart_boxes_on_dots(&self.context.quirks) {
            return;
        }
        let writer = TextObject::of(&self.device);
        for item in items {
            let Item::Glyphs(run) = item else { continue };
            let Some(x) = run.glyphs.first().map(|glyph| glyph.x) else {
                continue;
            };
            let dots: Vec<_> = (run.glyphs.iter())
                .map(|glyph| self.device.snap(glyph.x - x))
                .collect();
            let steps = (dots.iter().skip(1).zip(&dots)).map(|(&next, &dot)| next - dot);
            let reaches = writer.written_reaches(x, steps.chain([Length::ZERO]));
            for (glyph, reach) in run.glyphs.iter_mut().zip(reaches.unwrap_or_default()) {
                glyph.x = x + reach;
            }
        }
    }

    /// Total height of the chart's title `title` in `frame`, measured in each line's own face and
    /// style (`bold`/`italic`), including any taller complex-script line growth. Falls back to
    /// `fallback_font` when the target does not draw the title's text (`title.text` is `None`).
    pub(super) fn title_block_height(
        &mut self,
        title: &Title,
        fallback_font: &crate::props::FontRef,
        frame: Edges<Length>,
    ) -> Option<Length> {
        if let Some(styled) = title
            .text
            .as_ref()
            .and_then(|text| text.styled_lines.as_deref())
            && let Some(lines) = self.styled_title_lines(title, styled, frame)
        {
            return lines.iter().try_fold(Length::ZERO, |acc, line| {
                let (_, height) = title_line(
                    line.runs.iter().map(|run| &run.text),
                    (line.height - line.descent, line.height),
                );
                acc.checked_add(height)
            });
        }
        let line = match title.text.as_ref() {
            Some(text) => self.line_of(&title_props(title.size, text))?,
            None => self.line_of(&RunProps {
                font_ascii: Some(fallback_font.clone()),
                font_hansi: Some(fallback_font.clone()),
                ..RunProps::of_size(title.size)
            })?,
        };
        let growth = self.title_growth(title, frame).unwrap_or(Length::ZERO);
        Some(line.checked_mul(self.title_line_count(title, frame)?)? + growth)
    }

    /// How much taller the lines of the title's text are than lines of its face: for each line
    /// of Arabic or Hebrew letters, the growth of its line by the faces that draw it
    /// ([`title_line`]).
    fn title_growth(&mut self, title: &Title, frame: Edges<Length>) -> Option<Length> {
        let text = title.text.as_ref()?;
        let props = title_props(title.size, text);
        let face = self.shaper.face(&props, true)?;
        let face = self.shaper.faces().get(face)?;
        let (line, descent) = (face.line_height(), face.win_line() - face.win_top());
        let lines = self.title_lines(title, frame)?;
        Some(
            lines
                .iter()
                .map(|shaped| title_line(shaped.iter(), (line - descent, line)).1 - line)
                .sum(),
        )
    }

    /// The number of lines of the title `title` in the frame `frame`: the lines of its text as
    /// [`Self::title_lines`] (or [`Self::styled_title_lines`]) breaks them, or the number that
    /// the reader gives ([`Title::lines`]) when F-Office does not draw its text.
    pub(super) fn title_line_count(&mut self, title: &Title, frame: Edges<Length>) -> Option<i64> {
        let count = if let Some(styled) = title
            .text
            .as_ref()
            .and_then(|text| text.styled_lines.as_deref())
        {
            self.styled_title_lines(title, styled, frame)
                .map_or(title.lines, |lines| lines.len())
        } else {
            self.title_lines(title, frame)
                .map_or(title.lines, |lines| lines.len())
        };
        i64::try_from(count).ok()
    }

    /// Lays out mixed-format chart title paragraphs in `frame` with greedy word wrapping.
    fn styled_title_lines(
        &mut self,
        title: &Title,
        paragraphs: &[TitleParagraph],
        frame: Edges<Length>,
    ) -> Option<Vec<StyledTitleLine>> {
        let limit = (frame.right - frame.left)
            .checked_mul(CHART_TITLE_LINE_SHARE)?
            .div_toward_zero(THOUSANDTHS)
            - CHART_TITLE_LINE_INSET;
        let look = TitleLook {
            default_font: &title.font,
            letters: None,
            breaks: WordBreaks::AtSpaces,
        };
        let mut out = Vec::with_capacity(paragraphs.len());
        for para in paragraphs {
            self.wrap_styled_paragraph(para, look, limit, &mut out)?;
        }
        Some(out)
    }

    /// Shapes one mixed-format paragraph, wrapping at ASCII spaces when wider than `limit`.
    fn wrap_styled_paragraph(
        &mut self,
        para: &TitleParagraph,
        look: TitleLook<'_>,
        limit: Length,
        out: &mut Vec<StyledTitleLine>,
    ) -> Option<()> {
        let (full, run_of_byte) = flatten_runs(&para.runs);
        let trimmed = full.trim_end_matches(' ');
        if trimmed.is_empty() {
            let (height, descent) = self.paragraph_empty_metrics(para, look.default_font)?;
            out.push(StyledTitleLine {
                runs: Vec::new(),
                width: Length::ZERO,
                height,
                descent,
            });
            return Some(());
        }
        let whole = self.shape_styled_range(
            para,
            (&full, &run_of_byte),
            (0, trimmed.len(), full.len()),
            look,
        )?;
        if whole.width <= limit {
            out.push(whole);
            return Some(());
        }
        let spans = wrap_word_spans(trimmed, limit, look.breaks, |s, e| {
            self.measure_styled_slice(para, (trimmed, &run_of_byte), (s, e), look.letters)
        })?;
        for (line_start, line_end, next_start) in spans {
            let metric_end = next_start.unwrap_or(full.len());
            out.push(self.shape_styled_range(
                para,
                (&full, &run_of_byte),
                (line_start, line_end, metric_end),
                look,
            )?);
        }
        Some(())
    }

    /// Appends the lines of the mixed-format paragraph `para` of an axis title in `look`: one line
    /// with its trailing spaces, or more when it is wider than `limit` without them.
    pub(super) fn push_styled_paragraph(
        &mut self,
        para: &TitleParagraph,
        look: TitleLook<'_>,
        limit: Length,
        out: &mut Vec<StyledTitleLine>,
    ) -> Option<()> {
        let (full, run_of_byte) = flatten_runs(&para.runs);
        let trimmed = full.trim_end_matches(' ');
        let bare = (0, trimmed.len());
        let width = self.measure_styled_slice(para, (trimmed, &run_of_byte), bare, look.letters)?;
        if width > limit {
            return self.wrap_styled_paragraph(para, look, limit, out);
        }
        let all = (0, trimmed.len(), full.len());
        out.push(self.shape_styled_range(para, (&full, &run_of_byte), all, look)?);
        Some(())
    }

    /// Computes total advance width of `text[start..end]` across contiguous same-run slices.
    fn measure_styled_slice(
        &mut self,
        para: &TitleParagraph,
        (text, run_of_byte): (&str, &[usize]),
        (start, end): (usize, usize),
        letters: Option<DownwardLetters>,
    ) -> Option<Length> {
        let mut total = Length::ZERO;
        let mut pos = start;
        while pos < end {
            let run_idx = *run_of_byte.get(pos)?;
            let mut seg_end = pos + 1;
            while seg_end < end && run_of_byte.get(seg_end) == Some(&run_idx) {
                seg_end += 1;
            }
            let run = para.runs.get(run_idx)?;
            let (props, _) = styled_run_drawn_props(run);
            total += self
                .downward_text(letters, &props, text.get(pos..seg_end)?)?
                .width();
            pos = seg_end;
        }
        Some(total)
    }

    /// Shapes visible slices in `full[start..draw_end]` and computes line-box metrics across
    /// `full[start..metric_end]` (so trailing break spaces contribute to this line's height).
    fn shape_styled_range(
        &mut self,
        para: &TitleParagraph,
        (full, run_of_byte): (&str, &[usize]),
        (start, draw_end, metric_end): (usize, usize, usize),
        look: TitleLook<'_>,
    ) -> Option<StyledTitleLine> {
        let mut runs = Vec::new();
        let mut width = Length::ZERO;
        let mut pos = start;
        while pos < draw_end {
            let run_idx = *run_of_byte.get(pos)?;
            let mut seg_end = pos + 1;
            while seg_end < draw_end && run_of_byte.get(seg_end) == Some(&run_idx) {
                seg_end += 1;
            }
            let run = para.runs.get(run_idx)?;
            let (props, y_lift) = styled_run_drawn_props(run);
            let shaped = self.downward_text(look.letters, &props, full.get(pos..seg_end)?)?;
            width += shaped.width();
            runs.push(ShapedTitleRun {
                text: shaped,
                color: self.label_color(run.fill.as_ref()),
                y_lift,
            });
            pos = seg_end;
        }
        let (height, descent) =
            self.range_line_metrics(para, run_of_byte, (start, metric_end), look.default_font)?;
        Some(StyledTitleLine {
            runs,
            width,
            height,
            descent,
        })
    }

    /// Returns `(line_height, descent)` of the run with the largest single-line height overlapping
    /// `run_of_byte[start..end]`, falling back to `para`'s default metrics when empty.
    fn range_line_metrics(
        &mut self,
        para: &TitleParagraph,
        run_of_byte: &[usize],
        (start, end): (usize, usize),
        default_font: &crate::props::FontRef,
    ) -> Option<(Length, Length)> {
        let mut best: Option<(Length, Length)> = None;
        let mut pos = start;
        while pos < end {
            let run_idx = *run_of_byte.get(pos)?;
            let run = para.runs.get(run_idx)?;
            let (line_height, descent) = self.face_line_metrics(&styled_run_props(run))?;
            if best.is_none_or(|(b_height, _)| line_height > b_height) {
                best = Some((line_height, descent));
            }
            pos += 1;
            while pos < end && run_of_byte.get(pos) == Some(&run_idx) {
                pos += 1;
            }
        }
        match best {
            Some(metrics) => Some(metrics),
            None => self.paragraph_empty_metrics(para, default_font),
        }
    }

    /// Returns `(line_height, descent)` for a blank or space-only styled paragraph.
    fn paragraph_empty_metrics(
        &mut self,
        para: &TitleParagraph,
        default_font: &crate::props::FontRef,
    ) -> Option<(Length, Length)> {
        let mut best: Option<(Length, Length)> = None;
        for run in &para.runs {
            let (line_height, descent) = self.face_line_metrics(&styled_run_props(run))?;
            if best.is_none_or(|(b_height, _)| line_height > b_height) {
                best = Some((line_height, descent));
            }
        }
        match best {
            Some(metrics) => Some(metrics),
            None => self.face_line_metrics(&empty_paragraph_props(para, default_font)),
        }
    }

    /// Returns `(line_height, win_descent)` of the shaped face for `props`.
    fn face_line_metrics(&mut self, props: &RunProps) -> Option<(Length, Length)> {
        let face = self.shaper.face(props, true)?;
        let face = self.shaper.faces().get(face)?;
        Some((face.line_height(), face.win_line() - face.win_top()))
    }

    /// The lines of the title's text in the frame `frame`, each shaped, or `None` for an empty
    /// or space-only line: each paragraph (with trailing spaces trimmed) goes on one line when the
    /// sum of its advances is at most [`CHART_TITLE_LINE_SHARE`] of the frame's width less
    /// [`CHART_TITLE_LINE_INSET`], else broken at its spaces so that each line holds the most
    /// whole words that fit that width (preserving leading spaces on line 0 and internal
    /// consecutive spaces). `None` when F-Office does not draw the text, when a line does not
    /// shape in one face, or when a word alone is wider than the limit.
    fn title_lines(
        &mut self,
        title: &Title,
        frame: Edges<Length>,
    ) -> Option<Vec<Option<ChartText>>> {
        let text = title.text.as_ref()?;
        let props = title_props(title.size, text);
        let limit = (frame.right - frame.left)
            .checked_mul(CHART_TITLE_LINE_SHARE)?
            .div_toward_zero(THOUSANDTHS)
            - CHART_TITLE_LINE_INSET;
        let mut lines = Vec::with_capacity(text.lines.len());
        for paragraph in &text.lines {
            let trimmed = paragraph.trim_end_matches(' ');
            if trimmed.is_empty() {
                lines.push(None);
                continue;
            }
            let whole = self.chart_text(&props, trimmed)?;
            if whole.width() <= limit {
                lines.push(Some(whole));
                continue;
            }
            for broken in self.broken_lines(&props, trimmed, limit)? {
                lines.push(Some(broken));
            }
        }
        Some(lines)
    }

    /// The paragraph `paragraph` (already stripped of trailing spaces) in `props` broken at its
    /// ASCII spaces: each line holds the most whole words whose sum of advances is at most
    /// `limit`, preserving any leading spaces on the first line and consecutive spaces between
    /// words on the same line, or `None` when a word alone is wider than `limit`.
    fn broken_lines(
        &mut self,
        props: &RunProps,
        paragraph: &str,
        limit: Length,
    ) -> Option<Vec<ChartText>> {
        let spans = wrap_word_spans(paragraph, limit, WordBreaks::AtSpaces, |s, e| {
            self.chart_text(props, paragraph.get(s..e)?)
                .map(|shaped| shaped.width())
        })?;
        spans
            .into_iter()
            .map(|(s, e, _)| self.chart_text(props, paragraph.get(s..e)?))
            .collect()
    }
}

/// The top and the height of a line of a chart's title from the top and the height of the
/// title's face (`face`): a line that holds Arabic or Hebrew letters takes the larger top and
/// the larger descent of the face and of the faces that draw its texts
/// ([`TextHeights::with_lines`](super::labels::TextHeights::with_lines)), and another line
/// those of the face.
fn title_line<'a>(
    texts: impl IntoIterator<Item = &'a ChartText>,
    face: (Length, Length),
) -> (Length, Length) {
    texts
        .into_iter()
        .filter_map(|text| text.heights)
        .fold(face, |line, heights| heights.with_lines(line))
}

/// The middle of a title's widest line and the top of its first line, for a title of the
/// shaped lines `lines` at the corner `corner` of its manual layout in the frame `frame`. The
/// title's box starts at the corner, or further left when its widest line, with
/// [`CHART_TITLE_CORNER_LEFT`] on each side, would end past the frame's right edge; the widest
/// line starts [`CHART_TITLE_CORNER_LEFT`] right of the box's left. The line's top lies
/// [`CHART_TITLE_CORNER_TOP`] below the corner.
fn corner_place(
    frame: Edges<Length>,
    corner: LayoutCorner,
    lines: &[Option<ChartText>],
    line_height: Length,
) -> Option<(Length, Length)> {
    let widest = lines
        .iter()
        .flatten()
        .map(ChartText::width)
        .max()
        .unwrap_or_default();
    let block_h = line_height.checked_mul(i64::try_from(lines.len().max(1)).ok()?)?;
    corner_place_width(frame, corner, widest, block_h)
}

/// How far right of half its width before its middle a line `line` wide of a level text box starts
/// in a chart `chart` wide. Its start lies whole dots of `device` from there and from as many
/// [`CHART_TEXT_UNIT`]s left as `share` times the twentieths of a point of the chart's width: at
/// the last such place that is no more than [`CHART_TITLE_START_ROOM`] right of the exact one.
pub(super) fn rounded_start(
    device: &Device,
    (chart, share): (Length, i64),
    line: Length,
) -> Length {
    let twips = chart.units() / Length::UNITS_PER_TWIP;
    let beside = CHART_TEXT_UNIT * (twips * share) + line.div_toward_zero(2);
    let dots = device.count(beside + CHART_TITLE_START_ROOM, Rounding::Down);
    device.dots(dots) - beside
}

/// Manual corner or factor-offset `(middle_x, top_y)` for a title whose widest line has advance
/// `widest` and total line-box height `block_h`.
fn corner_place_width(
    frame: Edges<Length>,
    corner: LayoutCorner,
    widest: Length,
    block_h: Length,
) -> Option<(Length, Length)> {
    let half_w = widest.div_toward_zero(2);
    let max_start = frame.right - widest - CHART_TITLE_CORNER_LEFT - CHART_TITLE_CORNER_LEFT;
    let dx = share(frame.right - frame.left, corner.x, ONE)?;
    let middle = match corner.modes[0] {
        LayoutMode::Edge => {
            let start = (frame.left + dx).min(max_start);
            start + CHART_TITLE_CORNER_LEFT + half_w
        }
        LayoutMode::Factor => {
            let auto_mid = (frame.left + frame.right).div_toward_zero(2);
            (auto_mid + dx).min(max_start + CHART_TITLE_CORNER_LEFT + half_w)
        }
    };
    let dy = share(frame.bottom - frame.top, corner.y, ONE)?;
    let top = match corner.modes[1] {
        LayoutMode::Edge => frame.top + dy + CHART_TITLE_CORNER_TOP,
        LayoutMode::Factor => match corner.h {
            Some(h) => {
                let auto_cy = frame.top + CHART_TITLE_LINE_TOP + block_h.div_toward_zero(2);
                let box_h = share(frame.bottom - frame.top, h, ONE)?;
                auto_cy + dy - box_h.div_toward_zero(2) + CHART_TITLE_CORNER_TOP
            }
            None => frame.top + CHART_TITLE_LINE_TOP + dy,
        },
    };
    Some((middle, top))
}

/// How the paragraphs of a mixed-format title are shaped and broken.
#[derive(Clone, Copy)]
pub(super) struct TitleLook<'a> {
    /// The font of a paragraph without runs.
    pub(super) default_font: &'a crate::props::FontRef,
    /// How the East Asian letters of a title that reads downward stand, or `None` for a title
    /// whose letters all turn with it.
    pub(super) letters: Option<DownwardLetters>,
    /// Where its lines may break.
    pub(super) breaks: WordBreaks,
}

/// One shaped run within a [`StyledTitleLine`].
pub(super) struct ShapedTitleRun {
    pub(super) text: ChartText,
    pub(super) color: Rgb,
    /// Perpendicular baseline shift: positive lifts toward ascent, negative lowers toward descent.
    pub(super) y_lift: Length,
}

/// One laid-out line of a mixed-format chart or axis title.
pub(super) struct StyledTitleLine {
    pub(super) runs: Vec<ShapedTitleRun>,
    pub(super) width: Length,
    pub(super) height: Length,
    pub(super) descent: Length,
}

impl StyledTitleLine {
    /// The line of an axis title with the larger top and the larger descent of its own and of the
    /// faces that draw its Arabic, Hebrew or East Asian letters.
    pub(super) fn grown(self) -> Self {
        let face = (self.height - self.descent, self.height);
        let (top, height) = (self.runs.iter())
            .filter_map(|run| run.text.heights.or(run.text.east_asian))
            .fold(face, |line, heights| heights.with_lines(line));
        Self {
            height,
            descent: height - top,
            ..self
        }
    }
}

/// Concatenates the texts of `runs` and returns a parallel per-byte run index vector.
fn flatten_runs(runs: &[TitleRun]) -> (String, Vec<usize>) {
    let total: usize = runs.iter().map(|r| r.text.len()).sum();
    let mut full = String::with_capacity(total);
    let mut map = Vec::with_capacity(total);
    for (idx, run) in runs.iter().enumerate() {
        full.push_str(&run.text);
        map.resize(full.len(), idx);
    }
    (full, map)
}

/// The run properties of a styled title paragraph `para` without runs: the title's default
/// font `default_font` at the paragraph's default size.
fn empty_paragraph_props(para: &TitleParagraph, default_font: &crate::props::FontRef) -> RunProps {
    RunProps {
        font_ascii: Some(default_font.clone()),
        font_hansi: Some(default_font.clone()),
        ..RunProps::of_size(para.default_size)
    }
}

/// The looks of the title text `text` with the texts that the layout measures in each, for
/// [`super::chart_text_looks`]: the runs of its styled paragraphs in their own looks, with the
/// look of an empty paragraph in the title's default font `default_font`, or its lines in the
/// title's look at the size `size`.
pub(super) fn title_text_looks(
    text: &TitleText,
    default_font: &crate::props::FontRef,
    size: Length,
    visit: &mut dyn FnMut(&RunProps, Option<&str>),
) {
    let Some(paragraphs) = text.styled_lines.as_deref() else {
        let props = title_props(size, text);
        visit(&props, None);
        for line in &text.lines {
            visit(&props, Some(line));
        }
        return;
    };
    for para in paragraphs {
        visit(&empty_paragraph_props(para, default_font), None);
        for run in &para.runs {
            let base = styled_run_props(run);
            visit(&base, None);
            let (drawn, _) = styled_run_drawn_props(run);
            if run.baseline != 0 {
                visit(&drawn, None);
            }
            visit(&drawn, Some(&run.text));
        }
    }
}

/// The looks of the axis title `title` with its texts ([`title_text_looks`]).
pub(super) fn axis_title_looks(title: &AxisTitle, visit: &mut dyn FnMut(&RunProps, Option<&str>)) {
    title_text_looks(&title.text, &title.text.font, title.size, visit);
}

/// Returns `(drawn_size, baseline_lift)` for a chart text run with base size `base` and OOXML
/// `a:rPr/@baseline` shift `baseline` (in thousandths of a percent).
///
/// Non-zero `baseline` scales the drawn glyph size to `2/3` of `base`
/// ([`CHART_TRENDLINE_SCRIPT_SCALE`]) and shifts the baseline perpendicular to the reading
/// direction by `base * baseline / DRAWING_WHOLE` (positive lifts toward ascent, negative lowers
/// toward descent). Line-box height keeps the unscaled `base` size.
pub(super) fn script_run_size_and_lift(base: Length, baseline: i64) -> (Length, Length) {
    if baseline == 0 {
        return (base, Length::ZERO);
    }
    let (scale_num, scale_den) = CHART_TRENDLINE_SCRIPT_SCALE;
    let scaled_units = (i128::from(base.units()) * i128::from(scale_num)
        + i128::from(scale_den) / 2)
        / i128::from(scale_den);
    let lift_units = (i128::from(base.units()) * i128::from(baseline)) / i128::from(DRAWING_WHOLE);
    let drawn = i64::try_from(scaled_units).map_or(base, Length::from_units);
    let lift = i64::try_from(lift_units).map_or(Length::ZERO, Length::from_units);
    (drawn, lift)
}

/// Converts a [`TitleRun`] into its unscaled [`RunProps`] for line-box metrics.
fn styled_run_props(run: &TitleRun) -> RunProps {
    let (caps, small_caps, small_caps_form) = run.caps.run_caps();
    RunProps {
        font_ascii: Some(run.font.clone()),
        font_hansi: Some(run.font.clone()),
        font_cs: run.complex.font.clone().map(Box::new),
        lang: run.complex.lang.as_deref().map(Box::from),
        bold: run.bold.then_some(true),
        italic: run.italic.then_some(true),
        caps,
        small_caps,
        small_caps_form,
        kern: Some(run.kern),
        ..RunProps::of_size(run.size)
    }
}

/// Converts a [`TitleRun`] into its drawn [`RunProps`] and perpendicular baseline shift `y_lift`,
/// scaling non-zero `baseline` runs to `2/3` of their base size via [`script_run_size_and_lift`].
fn styled_run_drawn_props(run: &TitleRun) -> (RunProps, Length) {
    let mut props = styled_run_props(run);
    if run.baseline == 0 {
        return (props, Length::ZERO);
    }
    let (drawn, y_lift) = script_run_size_and_lift(run.size, run.baseline);
    props.set_exact_size(drawn);
    (props, y_lift)
}

/// The run properties of a title's text `text` at the size `size`: its font, bold, italic and capitals as it says.
pub(super) fn title_props(size: Length, text: &TitleText) -> RunProps {
    let (caps, small_caps, small_caps_form) = text.caps.run_caps();
    RunProps {
        font_ascii: Some(text.font.clone()),
        font_hansi: Some(text.font.clone()),
        font_cs: text.complex.font.clone().map(Box::new),
        lang: text.complex.lang.as_deref().map(Box::from),
        bold: text.bold.then_some(true),
        italic: text.italic.then_some(true),
        caps,
        small_caps,
        small_caps_form,
        kern: Some(text.kern),
        ..RunProps::of_size(size)
    }
}
