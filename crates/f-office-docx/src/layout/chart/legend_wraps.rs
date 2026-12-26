//! A legend in the box of its manual layout whose widest entry does not fit in the box, where
//! the target's quirk `ChartPlotArea` is `FontLines`. Each name breaks at its spaces into lines
//! that fit in one column of the box, and a word that does not fit on a line of its own breaks
//! between its characters. A name keeps the lines that the box's height holds, and its last kept
//! line ends in an ellipsis when lines are left out. The rows are equal parts of the box's
//! height, one for each of the first entries that the legend shows; the other entries are left
//! out. Each key stands above its row's middle by half the lines of the tallest shown name after
//! its first line, at [`CHART_LEGEND_BOX_WRAP_LINE`] of the win line, and each name's lines
//! follow its first line one single line apart. The shown entries take one row when they fit in
//! it, each as wide as its widest line without an ellipsis, half its key's side and
//! [`CHART_LEGEND_BOX_WRAP_ENTRY`], and else one column.

use f_office_paint::Item;
use f_office_units::{Edges, Length};

use super::labels::ChartText;
use super::legend::{Keys, ShownLegendEntry, centered_key, column_left, legend_entries};
use super::wrap::{WrapOutcome, WrapRules, wrap_text};
use super::{LabelLines, legend_entry_props};
use crate::chart::{Columns, LegendPlace};
use crate::layout::Layout;
use crate::params::{
    CHART_LEGEND_BOX_ENTRY, CHART_LEGEND_BOX_WRAP_COUNT, CHART_LEGEND_BOX_WRAP_ENTRY,
    CHART_LEGEND_BOX_WRAP_KEY, CHART_LEGEND_BOX_WRAP_LINE, CHART_LEGEND_BOX_WRAP_ROOM,
    CHART_LEGEND_KEY, CHART_SIDE_LEGEND_WIDEST,
};

/// The character that ends the last kept line of a name whose other lines the box leaves out.
const ELLIPSIS: char = '\u{2026}';

/// The names of a legend at the left or the right at its automatic place
/// ([`Layout::side_names`]).
pub(super) struct SideNames {
    /// The lines of each shown entry's name.
    names: Vec<Vec<String>>,
    /// The width of the widest line.
    pub(super) widest: Length,
}

impl SideNames {
    /// How many lines the name of the most lines takes, at least one.
    pub(super) fn most_lines(&self) -> usize {
        self.names.iter().map(Vec::len).max().unwrap_or(1).max(1)
    }

    /// What the lines after the first of the name of the most lines add to each row
    /// ([`further_lines`]).
    pub(super) fn further_lines(&self, lines: LabelLines) -> Option<Length> {
        further_lines(i64::try_from(self.most_lines()).ok()?, lines)
    }
}

/// The height of the lines after the first of a name of `count` lines, at
/// [`CHART_LEGEND_BOX_WRAP_LINE`] of the win line of `lines` each.
fn further_lines(count: i64, lines: LabelLines) -> Option<Length> {
    lines.of_line(
        count
            .saturating_sub(1)
            .checked_mul(CHART_LEGEND_BOX_WRAP_LINE)?,
    )
}

/// Whether a legend whose names are `names` and whose keys are `kind` with the side `side`
/// breaks its names into lines in the box `edges`: when its entries do not fit in one row of
/// the box ([`CHART_LEGEND_BOX_ENTRY`]), and its widest entry's drawn width, from its key to its
/// name's end, half a key's side and [`CHART_LEGEND_BOX_WRAP_ROOM`] pass the box's width.
pub(super) fn wraps(
    names: &[ChartText],
    (kind, side): (Keys, Length),
    edges: Edges<Length>,
) -> bool {
    let width = edges.right - edges.left;
    let lead = kind.lead(side);
    let counted = names.iter().fold(Length::ZERO, |sum, name| {
        sum + lead + name.width() + CHART_LEGEND_BOX_ENTRY
    });
    let widest = names
        .iter()
        .map(|name| lead + name.width())
        .max()
        .unwrap_or(Length::ZERO);
    counted > width && widest + side.div_toward_zero(2) + CHART_LEGEND_BOX_WRAP_ROOM > width
}

impl Layout<'_> {
    /// The keys and the lines of the names of the legend of `chart` at `place` in the box
    /// `edges` whose widest entry does not fit ([`wraps`]). Each name's lines ([`name_lines`])
    /// fit in the box's width less half a key's side, [`CHART_LEGEND_BOX_WRAP_ROOM`] and the
    /// key's lead, and the box's height cuts them ([`cut_lines`]) to the most lines whose single
    /// lines after the first and one win line fit in it. The legend shows the most first entries
    /// whose rows fit ([`shown_entries`]). Each shown entry counts as wide as its widest drawn
    /// line, without the ellipsis of a cut line, and stands in one row or one column
    /// ([`wrapped_keys`]), raised as in its row; a column counts as wide as the widest of every
    /// entry's name, the hidden ones too. Each name's first line stands by its key as in
    /// one line, and its other lines follow one single line apart. `None` when a name has no text
    /// or is shaped in more than one face.
    pub(super) fn wrapped_legend(
        &mut self,
        chart: &Columns,
        place: LegendPlace,
        (kind, side, lines): (Keys, Length, LabelLines),
        edges: Edges<Length>,
    ) -> Option<Vec<Item>> {
        let lead = kind.lead(side);
        let width = edges.right - edges.left;
        let room = width - side.div_toward_zero(2) - CHART_LEGEND_BOX_WRAP_ROOM - lead;
        let entries = legend_entries(chart);
        let (names, widest) =
            self.wrapped_names(chart, &entries, (room, kept_lines(lines, edges)?, lead))?;
        let counts: Vec<usize> = names.iter().map(Vec::len).collect();
        let keys = entry_keys((&counts, &widest), (side, lines), place, edges)?;
        let mut items = self.legend_box_items(chart, edges);
        items.extend(self.broken_items(
            chart,
            entries.into_iter().zip(names).zip(keys),
            (kind, side, lines),
        )?);
        Some(items)
    }

    /// The key and the lines of the name of each of `entries` with its lines and its key's place:
    /// the first line stands by the key, and the others follow one single line apart.
    fn broken_items<'a>(
        &mut self,
        chart: &Columns,
        entries: impl Iterator<Item = ((ShownLegendEntry<'a>, Vec<ChartText>), (Length, Length))>,
        (kind, side, lines): (Keys, Length, LabelLines),
    ) -> Option<Vec<Item>> {
        let lead = kind.lead(side);
        let default_down = lines.value_baseline()?;
        let has_entry_styles = !chart.legend_text.entries.is_empty();
        let mut items = Vec::new();
        for ((entry, name), (left, middle)) in entries {
            self.push_legend_key(
                chart,
                (entry.raw_index, entry.fill),
                (left, middle),
                (kind, side, lines.size),
                &mut items,
            )?;
            let down = if has_entry_styles {
                self.lines_of(&legend_entry_props(chart, entry.style))?
                    .value_baseline()?
            } else {
                default_down
            };
            let color = self.label_color(
                entry
                    .style
                    .and_then(|s| s.fill.as_ref())
                    .or(chart.legend_fill.as_ref()),
            );
            let mut baseline = middle + down;
            for line in name {
                if !line.is_empty() {
                    line.push_items(left + lead, baseline, color, &mut items)?;
                }
                baseline += lines.single_line;
            }
        }
        Some(items)
    }

    /// The names of the entries of a legend at the left or the right of a chart in `frame`, at its
    /// automatic place. Word gives such a legend at most a part of the frame's width
    /// ([`CHART_SIDE_LEGEND_WIDEST`]), and breaks the names that do not fit in it as in a box so
    /// wide ([`wraps`]). `None` when the legend shows no entry or an entry has no name.
    pub(super) fn side_names(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<SideNames> {
        let kind = Keys::of(chart);
        let side = lines.of_line(CHART_LEGEND_KEY)?;
        let room = (frame.right - frame.left).div_toward_zero(CHART_SIDE_LEGEND_WIDEST)
            - side.div_toward_zero(2)
            - CHART_LEGEND_BOX_WRAP_ROOM
            - kind.lead(side);
        let (mut names, mut widest) = (Vec::new(), None);
        for entry in legend_entries(chart) {
            let props = legend_entry_props(chart, entry.style);
            let mut measure = |text: &str| Some(self.text_width(&props, text));
            let texts = name_lines(entry.name.as_deref()?, room, &mut measure)?;
            let width = widest_line(&texts, false, &mut measure)?;
            widest = widest.max(Some(width));
            names.push(texts);
        }
        Some(SideNames {
            names,
            widest: widest?,
        })
    }

    /// The keys at `keys` and the broken names `broken` of a legend at the left or the right at
    /// its automatic place. A name without text shows its key alone. `None` when a name is
    /// shaped in more than one face.
    pub(super) fn side_legend_items(
        &mut self,
        chart: &Columns,
        broken: SideNames,
        keys: &[(Length, Length)],
        numbers: (Keys, Length, LabelLines),
    ) -> Option<Vec<Item>> {
        let entries = legend_entries(chart);
        let mut names = Vec::with_capacity(entries.len());
        for (entry, texts) in entries.iter().zip(broken.names) {
            let props = legend_entry_props(chart, entry.style);
            names.push(
                texts
                    .iter()
                    .filter(|text| !text.is_empty())
                    .map(|text| self.chart_text(&props, text))
                    .collect::<Option<_>>()?,
            );
        }
        let entries = entries.into_iter().zip(names).zip(keys.iter().copied());
        self.broken_items(chart, entries, numbers)
    }

    /// The lines of each entry of `entries` in its legend face (applying any per-entry `<c:txPr>`
    /// override), broken into lines that fit in `room` ([`name_lines`]) and cut to the first
    /// `most` ([`cut_lines`]), with each entry's width: its key's `lead` and its widest line,
    /// without the ellipsis of a cut line ([`widest_line`]). `None` when a name has no text or is
    /// shaped in more than one face.
    fn wrapped_names(
        &mut self,
        chart: &Columns,
        entries: &[ShownLegendEntry<'_>],
        (room, most, lead): (Length, usize, Length),
    ) -> Option<(Vec<Vec<ChartText>>, Vec<Length>)> {
        let mut lines: Vec<Vec<ChartText>> = Vec::new();
        let mut widest: Vec<Length> = Vec::new();
        for entry in entries {
            let props = legend_entry_props(chart, entry.style);
            let mut measure = |text: &str| Some(self.chart_text(&props, text)?.width());
            let (texts, cut) = cut_lines(
                name_lines(entry.name.as_deref()?, room, &mut measure)?,
                most,
                room,
                &mut measure,
            )?;
            widest.push(lead + widest_line(&texts, cut, &mut measure)?);
            lines.push(
                texts
                    .iter()
                    .map(|text| self.chart_text(&props, text))
                    .collect::<Option<_>>()?,
            );
        }
        Some((lines, widest))
    }
}

/// The most lines of a name that the box `edges` keeps with the lines `lines`: the box's height
/// less one win line, in whole single lines toward zero, and one more; 0 when that is below
/// zero. `None` when the single line is zero.
fn kept_lines(lines: LabelLines, edges: Edges<Length>) -> Option<usize> {
    let most = (edges.bottom - edges.top - lines.line)
        .units()
        .checked_div(lines.single_line.units())?
        .saturating_add(1);
    Some(usize::try_from(most).unwrap_or(0))
}

/// The widest of `texts` by `measure`, the last one without its ellipsis when `cut`. `None` when
/// `measure` gives no width.
fn widest_line(
    texts: &[String],
    cut: bool,
    mut measure: impl FnMut(&str) -> Option<Length>,
) -> Option<Length> {
    let mut width = Length::ZERO;
    for (index, text) in texts.iter().enumerate() {
        let kept = match text.strip_suffix(ELLIPSIS) {
            Some(kept) if cut && index + 1 == texts.len() => kept,
            _ => text.as_str(),
        };
        width = width.max(measure(kept)?);
    }
    Some(width)
}

/// The left edge and the middle of each key of the shown entries ([`shown_entries`],
/// [`wrapped_keys`]) of a legend with broken names whose names take `counts` lines and whose
/// entries are `widest` wide, whose keys' side is `side` and whose lines are `lines`, at `place`
/// in the box `edges`: the shown entries count by their own widths, and a column by the widest of
/// every entry. `None` when the legend has no entry.
fn entry_keys(
    (counts, widest): (&[usize], &[Length]),
    (side, lines): (Length, LabelLines),
    place: LegendPlace,
    edges: Edges<Length>,
) -> Option<Vec<(Length, Length)>> {
    let (shown, raise) = shown_entries(counts, lines, edges)?;
    let drawn = widest.get(..shown)?;
    let every = widest.iter().copied().max()?;
    wrapped_keys((drawn, every, side, raise), place, edges)
}

/// The left edge and the middle of each key of the shown entries of a legend with broken names,
/// whose widest drawn lines are `drawn`, whose widest line of every name, shown or hidden, is
/// `every`, whose keys' side is `side` and whose keys stand `raise` above their rows' middles, at
/// `place` in the box `edges`. When their counted widths, each
/// entry's drawn width, half its key's side and [`CHART_LEGEND_BOX_WRAP_ENTRY`], fit in the box,
/// they stand in one row: the box's width beyond the counted widths makes equal spaces before,
/// between and after them, and each key stands half its side and [`CHART_LEGEND_BOX_WRAP_KEY`]
/// right of its entry's start. Else they stand in one column, one in each equal part of the box's
/// height, centered by `every`: at the left and the right as in a legend grid of one column
/// ([`column_left`]), and at the top and the bottom in a column as wide as the box
/// ([`centered_key`]).
fn wrapped_keys(
    (drawn, every, side, raise): (&[Length], Length, Length, Length),
    place: LegendPlace,
    edges: Edges<Length>,
) -> Option<Vec<(Length, Length)>> {
    let half = side.div_toward_zero(2);
    let counted = drawn.iter().fold(Length::ZERO, |sum, &width| {
        sum + width + half + CHART_LEGEND_BOX_WRAP_ENTRY
    });
    let (width, height) = (edges.right - edges.left, edges.bottom - edges.top);
    if counted <= width {
        let space = (width - counted).div_toward_zero(i64::try_from(drawn.len()).ok()? + 1);
        let middle = edges.top + height.div_toward_zero(2) - raise;
        let mut start = edges.left + space;
        let mut keys = Vec::with_capacity(drawn.len());
        for &entry in drawn {
            keys.push((start + half + CHART_LEGEND_BOX_WRAP_KEY, middle));
            start = start + entry + half + CHART_LEGEND_BOX_WRAP_ENTRY + space;
        }
        return Some(keys);
    }
    let left = match place {
        LegendPlace::Left | LegendPlace::Right | LegendPlace::TopRight => {
            column_left(place, edges, (1, every, side))?.0
        }
        LegendPlace::Top | LegendPlace::Bottom => {
            edges.left + centered_key(place, width, (every, side))
        }
    };
    let row = (edges.bottom - edges.top).div_toward_zero(i64::try_from(drawn.len()).ok()?);
    let top = edges.top + row.div_toward_zero(2) - raise;
    (0..drawn.len())
        .map(|index| Some((left, top + row.checked_mul(i64::try_from(index).ok()?)?)))
        .collect()
}

/// How many of the first entries a legend with broken names shows, and how far its keys stand
/// above their rows' middles, when its names take `counts` lines, its lines are `lines` and its
/// box is `edges`. Each key stands above its row's middle by the lines after the first of the
/// tallest name of the legend, the hidden entries' names too, at [`CHART_LEGEND_BOX_WRAP_LINE`]
/// of the win line, halved, and each row counts [`CHART_LEGEND_BOX_WRAP_COUNT`] of the win line
/// for each line of that name, at every place of the legend. The legend shows the most entries,
/// and at least one, whose rows count at most the box's height. `None` when `counts` is empty.
fn shown_entries(
    counts: &[usize],
    lines: LabelLines,
    edges: Edges<Length>,
) -> Option<(usize, Length)> {
    let room = edges.bottom - edges.top;
    let tallest = i64::try_from(*counts.iter().max()?).ok()?;
    let raise = further_lines(tallest, lines)?.div_toward_zero(2);
    Some((shown_rows(counts.len(), tallest, lines, room)?, raise))
}

/// How many of the first `rows` rows of a legend in a box `room` high it shows, when each row
/// counts [`CHART_LEGEND_BOX_WRAP_COUNT`] of the win line of `lines` for each of `tallest` lines:
/// the most rows whose counts add up to at most `room`, and at least one.
pub(super) fn shown_rows(
    rows: usize,
    tallest: i64,
    lines: LabelLines,
    room: Length,
) -> Option<usize> {
    let (share, whole) = CHART_LEGEND_BOX_WRAP_COUNT;
    let mut shown = 1;
    for count in 2..=rows {
        let counted = i64::try_from(count)
            .ok()?
            .checked_mul(tallest)?
            .checked_mul(share)?;
        if lines.line.checked_mul(counted)?.div_toward_zero(whole) > room {
            break;
        }
        shown = count;
    }
    Some(shown)
}

/// `lines` cut to their first `most`, and at least one, and whether lines are left out. When
/// they are, the last kept line loses characters at its end until its `measure` with an
/// ellipsis after it is at most `room`, keeps at least one, and ends with the ellipsis. `None`
/// when `measure` gives no width.
fn cut_lines(
    mut lines: Vec<String>,
    most: usize,
    room: Length,
    mut measure: impl FnMut(&str) -> Option<Length>,
) -> Option<(Vec<String>, bool)> {
    if lines.len() <= most.max(1) {
        return Some((lines, false));
    }
    lines.truncate(most.max(1));
    let last = lines.last_mut()?;
    let mut kept: Vec<char> = last.chars().collect();
    loop {
        let text: String = kept.iter().chain([&ELLIPSIS]).collect();
        if kept.len() <= 1 || measure(&text)? <= room {
            *last = text;
            return Some((lines, true));
        }
        kept.pop();
    }
}

/// `text` broken into lines whose `measure` is at most `room`. The text stays whole when it
/// fits; else each line takes the next word while the line with it fits, a word that does not
/// fit on the line starts the next one, and a word that does not fit on a line of its own
/// breaks between its characters into pieces of the most characters that fit, and at least
/// one, whose last piece takes the next words that fit after it. `None` when `measure` gives
/// no width.
fn name_lines(
    text: &str,
    room: Length,
    measure: impl FnMut(&str) -> Option<Length>,
) -> Option<Vec<String>> {
    let WrapOutcome::Lines(wrapped) = wrap_text(text, room, WrapRules::LEGEND_NAME, measure)?
    else {
        return None;
    };
    Some(wrapped.lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `count` points.
    fn pt(count: i64) -> Length {
        Length::from_points(count).unwrap_or(Length::ZERO)
    }

    /// A measure of one point for each character.
    fn points(text: &str) -> Option<Length> {
        Length::from_points(i64::try_from(text.chars().count()).ok()?)
    }

    #[test]
    fn keeps_a_name_that_fits_whole() {
        let lines = name_lines("North  Coast", pt(12), points);
        assert_eq!(lines, Some(vec!["North  Coast".to_owned()]));
    }

    #[test]
    fn breaks_a_name_at_its_spaces_into_lines_that_fit() {
        let lines = name_lines("East River Valley", pt(10), points);
        assert_eq!(
            lines,
            Some(vec!["East River".to_owned(), "Valley".to_owned()])
        );
    }

    #[test]
    fn breaks_a_word_that_does_not_fit_alone_between_its_characters() {
        let lines = name_lines("North Coast Region", pt(3), points);
        assert_eq!(
            lines,
            Some(
                ["Nor", "th", "Coa", "st", "Reg", "ion"]
                    .map(str::to_owned)
                    .to_vec()
            )
        );
    }

    #[test]
    fn lets_the_next_word_follow_the_last_piece_of_a_broken_word() {
        let lines = name_lines("Southern Ex", pt(6), points);
        assert_eq!(lines, Some(vec!["Southe".to_owned(), "rn Ex".to_owned()]));
    }

    #[test]
    fn gives_each_piece_at_least_one_character() {
        let lines = name_lines("Ab", Length::ZERO, points);
        assert_eq!(lines, Some(vec!["A".to_owned(), "b".to_owned()]));
    }

    /// A box of `height` points from the top of the page.
    fn tall(height: i64) -> Edges<Length> {
        Edges {
            top: Length::ZERO,
            right: pt(30),
            bottom: pt(height),
            left: Length::ZERO,
        }
    }

    /// Lines of a win line of `line` points and a single line of `single` points.
    fn lines_of(line: i64, single: i64) -> LabelLines {
        LabelLines {
            size: pt(10),
            line: pt(line),
            top: pt(8),
            dot_top: pt(8),
            single_top: pt(8),
            single_line: pt(single),
            taller_line: pt(single),
        }
    }

    #[test]
    fn shows_every_entry_whose_rows_fit_in_the_box() {
        // Each line of a win line of 10 pt counts 8.713 pt: four rows of names of 5 lines count
        // 174.26 pt, which a box of 175 pt holds, and one of 174 pt does not. A name of 5 lines
        // raises its key 19.8 pt, 502,920 units of 1/25,400 pt.
        let shown = shown_entries(&[5, 5, 5, 5], lines_of(10, 12), tall(175));
        assert_eq!(shown, Some((4, Length::from_units(502_920))));
        let shown = shown_entries(&[5, 5, 5, 5], lines_of(10, 12), tall(174));
        assert_eq!(shown.map(|(count, _)| count), Some(3));
    }

    #[test]
    fn counts_the_rows_by_the_tallest_name_also_when_it_is_hidden() {
        // The last name of 4 lines makes each row count 4 lines, 34.85 pt, and raises each key
        // 14.85 pt, 377,190 units of 1/25,400 pt: a box of 69 pt shows one entry, and one of
        // 70 pt two, though the first three names of one line would fit in either.
        let shown = shown_entries(&[1, 1, 1, 4], lines_of(10, 12), tall(69));
        assert_eq!(shown, Some((1, Length::from_units(377_190))));
        let shown = shown_entries(&[1, 1, 1, 4], lines_of(10, 12), tall(70));
        assert_eq!(shown.map(|(count, _)| count), Some(2));
    }

    #[test]
    fn centers_a_column_by_the_widest_line_of_every_name() {
        let edges = Edges {
            left: pt(0),
            top: pt(0),
            right: pt(40),
            bottom: pt(60),
        };
        let drawn = [pt(30), pt(30)];
        let place = |every| {
            let keys = wrapped_keys(
                (&drawn, every, pt(4), Length::ZERO),
                LegendPlace::Bottom,
                edges,
            );
            keys.and_then(|keys| keys.first().map(|key| key.0))
        };
        let (shown, hidden) = (place(pt(30)), place(pt(36)));
        assert_eq!(
            shown.zip(hidden).map(|(shown, hidden)| shown - hidden),
            Some(pt(3))
        );
    }

    #[test]
    fn shows_the_first_entry_when_its_row_does_not_fit() {
        let shown = shown_entries(&[9], lines_of(10, 10), tall(60));
        assert_eq!(shown.map(|(count, _)| count), Some(1));
    }

    /// `texts` as owned lines.
    fn owned(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|&text| text.to_owned()).collect()
    }

    #[test]
    fn keeps_lines_that_the_box_holds() {
        let lines = cut_lines(owned(&["East", "River"]), 2, pt(3), points);
        assert_eq!(lines, Some((owned(&["East", "River"]), false)));
    }

    #[test]
    fn ends_the_last_kept_line_with_an_ellipsis() {
        let lines = cut_lines(owned(&["Nor", "th", "Coa", "st"]), 2, pt(3), points);
        assert_eq!(lines, Some((owned(&["Nor", "th\u{2026}"]), true)));
    }

    #[test]
    fn shortens_the_last_kept_line_to_fit_with_the_ellipsis() {
        let lines = cut_lines(owned(&["Distri", "ct"]), 1, pt(4), points);
        assert_eq!(lines, Some((owned(&["Dis\u{2026}"]), true)));
        let lines = cut_lines(owned(&["Ab", "c"]), 0, Length::ZERO, points);
        assert_eq!(lines, Some((owned(&["A\u{2026}"]), true)));
    }
}
