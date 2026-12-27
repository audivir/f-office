//! Where the text after a tab to a right, center, or decimal stop starts on a device that starts
//! an aligned line on a dot.

use f_office_units::Length;

use super::Origin;
use crate::grid::{Device, EdgeSteps, Rounding};
use crate::layout::Layout;
use crate::lines::{Line, Piece, Placed, decimal_stops_before, following_width};
use crate::props::TabKind;

/// Which kind of aligned tab stop a [`TabText`] tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabAlign {
    Right,
    Center,
    Decimal,
}

/// The text after a tab to a right, center, or decimal stop, as a drawing of its line places it.
#[derive(Clone, Copy, Debug)]
pub(super) struct TabText {
    /// The index of the tab's piece in its line.
    tab: usize,
    /// The alignment kind of the stop.
    align: TabAlign,
    /// Whether a decimal segment has seen an ASCII digit in its prefix.
    decimal_seen_digit: bool,
    /// Whether a decimal segment has already reached its alignment boundary and locked its end.
    decimal_done: bool,
    /// The dot and the exact place of the text's first glyph or check box.
    first: Option<(Length, Length)>,
    /// The exact right edge of the text's last glyph that is not a space.
    visible_end: Option<Length>,
    /// The dot where the text's last check box ends when no non-space glyph follows it.
    box_end: Option<Length>,
    /// The dot of the first space after the text's last visible glyph or check box.
    trails: Option<Length>,
    /// The dot where the text's written end lies (or the decimal point's dot for a decimal tab).
    end: Option<Length>,
}

/// What a drawing of a line does with the text after its tabs to right, center, and decimal stops.
#[derive(Debug)]
pub(super) enum TabTexts {
    /// Draws the line as its exact places give it, and keeps where the text after each such
    /// tab starts and ends.
    Find {
        open: Option<TabText>,
        found: Vec<TabText>,
    },
    /// Puts the first piece after each tab of `starts`, by its piece's index, on the dot
    /// that it names, and carries the resulting shift across any check boxes in the segment.
    Place {
        starts: Vec<(usize, Length)>,
        pending: Option<Length>,
        offset: Length,
    },
}

impl Default for TabTexts {
    fn default() -> Self {
        Self::Place {
            starts: Vec::new(),
            pending: None,
            offset: Length::ZERO,
        }
    }
}

/// Whether `placed` is a tab to a right, center, or decimal stop that moved the text after it.
fn aligned_tab(placed: &Placed) -> Option<TabAlign> {
    if !matches!(
        placed.piece,
        Piece::Tab(_) | Piece::LabelTab(_) | Piece::PositionTab(..)
    ) || placed.advance <= Length::ZERO
    {
        return None;
    }
    match placed.tab {
        Some(TabKind::Right) => Some(TabAlign::Right),
        Some(TabKind::Center) => Some(TabAlign::Center),
        Some(TabKind::Decimal) => Some(TabAlign::Decimal),
        _ => None,
    }
}

impl TabTexts {
    /// After the piece `placed` at `index`, which has a width and ends the text before it:
    /// opens the text after it when it is a tab to a right, center, or decimal stop, or says where
    /// that text's first piece goes. A check box stays inside the open aligned-tab segment.
    pub(super) fn after_gap(&mut self, index: usize, placed: &Placed) {
        if matches!(placed.piece, Piece::CheckBox { .. }) {
            return;
        }
        match self {
            Self::Find { open, .. } => {
                *open = aligned_tab(placed).map(|align| TabText {
                    tab: index,
                    align,
                    decimal_seen_digit: false,
                    decimal_done: false,
                    first: None,
                    visible_end: None,
                    box_end: None,
                    trails: None,
                    end: None,
                });
            }
            Self::Place {
                starts,
                pending,
                offset,
            } => {
                *pending = starts
                    .iter()
                    .find(|(tab, _)| *tab == index)
                    .map(|&(_, dot)| dot);
                *offset = Length::ZERO;
            }
        }
    }

    /// The dot that the first piece after the tab of the line's piece `tab` goes to, when
    /// [`Self::Place`] places the text after it.
    pub(super) fn start_of(&self, tab: usize) -> Option<Length> {
        match self {
            Self::Place { starts, .. } => starts
                .iter()
                .find(|&&(index, _)| index == tab)
                .map(|&(_, dot)| dot),
            Self::Find { .. } => None,
        }
    }

    /// The dot that the next glyph at exact place `x` goes to, when it is the first piece after
    /// a tab whose text [`Self::Place`] places, recording the resulting shift for any check box
    /// later in the same segment.
    pub(super) fn take_start(&mut self, x: Length) -> Option<Length> {
        match self {
            Self::Place {
                pending, offset, ..
            } => {
                let dot = pending.take()?;
                *offset = dot - x;
                Some(dot)
            }
            Self::Find { .. } => None,
        }
    }

    /// The active shift (`start_dot - first_x`) of the current aligned-tab segment, to restore
    /// after a check box gap.
    pub(super) const fn offset(&self) -> Length {
        match self {
            Self::Place { offset, .. } => *offset,
            Self::Find { .. } => Length::ZERO,
        }
    }

    /// Records a check box at exact place `x` of `width` inside an open aligned-tab segment (in
    /// [`Self::Find`]), or shifts it to the segment's dot-aligned place (in [`Self::Place`]).
    pub(super) fn check_box(
        &mut self,
        device: &Device,
        edge: &EdgeSteps,
        x: Length,
        width: Length,
    ) -> Length {
        match self {
            Self::Find {
                open: Some(text), ..
            } => {
                if !text.decimal_done {
                    let at = edge.end(device, x).unwrap_or_else(|| device.snap(x));
                    text.first.get_or_insert((at, x));
                    text.visible_end = None;
                    text.box_end = Some(at + device.snap(width));
                    text.trails = None;
                }
                x
            }
            Self::Find { open: None, .. } => x,
            Self::Place {
                pending, offset, ..
            } => {
                if let Some(dot) = pending.take() {
                    *offset = dot - x;
                }
                edge.end(device, x).unwrap_or(x + *offset)
            }
        }
    }

    /// Keeps the glyph at the dot `at`, whose exact place and advance are `x` and `advance`,
    /// in the open text, where `space` says that it is a trailing space character
    /// (`U+0020`, `U+2002`, `U+2003`, `U+2005`, or `U+3000`) that the width a stop takes leaves
    /// out at the text's end ([`following_width`]), and `ch` is the glyph's character for decimal
    /// boundary scanning ([`decimal_stops_before`]).
    pub(super) fn glyph(
        &mut self,
        at: Length,
        (x, advance): (Length, Length),
        space: bool,
        ch: char,
    ) {
        let Self::Find {
            open: Some(text), ..
        } = self
        else {
            return;
        };
        if text.decimal_done {
            return;
        }
        if text.align == TabAlign::Decimal && decimal_stops_before(ch, &mut text.decimal_seen_digit)
        {
            text.decimal_done = true;
            if text.first.is_none() {
                text.first = Some((at, x));
                text.end = Some(at);
            } else {
                text.end = text.trails.or(text.box_end).or(Some(at));
            }
            return;
        }
        text.first.get_or_insert((at, x));
        if !space {
            text.visible_end = Some(x + advance);
            text.box_end = None;
            text.trails = None;
        } else if (text.visible_end.is_some() || text.box_end.is_some()) && text.trails.is_none() {
            text.trails = Some(at);
        }
    }

    /// Ends the open text at a tab or break, keeps it open across glyphs, check boxes, and
    /// zero-width marks, and drops dot-based re-alignment for a segment containing inline
    /// objects, rules, or math shifts whose width does not come from glyph steps alone (except
    /// after a decimal segment has already reached its `.`).
    pub(super) fn at_piece(&mut self, piece: &Piece, device: &Device, edge: &EdgeSteps) {
        match piece {
            Piece::Glyph(_)
            | Piece::CheckBox { .. }
            | Piece::Note(_, _)
            | Piece::Endnote(_)
            | Piece::NoteMarkEnd(_)
            | Piece::EndnoteMarkEnd(_)
            | Piece::DropDownEnd(_)
            | Piece::ScriptPart(_)
            | Piece::Comment(_)
            | Piece::Anchor(_)
            | Piece::DisplayLine(_)
            | Piece::MathStrut(_) => {}
            Piece::Tab(_)
            | Piece::LabelTab(_)
            | Piece::PositionTab(..)
            | Piece::LineBreak(_)
            | Piece::PageBreak
            | Piece::ColumnBreak
            | Piece::Strut(_)
            | Piece::Bidi(_)
            | Piece::Clear => {
                self.close(device, edge);
                if let Self::Place { offset, .. } = self {
                    *offset = Length::ZERO;
                }
            }
            Piece::BorderPad(_)
            | Piece::Shift(_)
            | Piece::Advance(_)
            | Piece::Object { .. }
            | Piece::Rule { .. }
            | Piece::Bar { .. }
            | Piece::Vinculum { .. }
            | Piece::Diagonal { .. } => {
                if let Self::Find { open, .. } = self {
                    if open.is_some_and(|text| text.decimal_done) {
                        self.close(device, edge);
                    } else {
                        *open = None;
                    }
                }
                if let Self::Place { offset, .. } = self {
                    *offset = Length::ZERO;
                }
            }
        }
    }

    /// Ends the open text at a piece that ends its width or at the line's end, where `edge`
    /// holds the steps of its glyphs: its written end is the locked decimal dot, the place of its
    /// first trailing space, its last check box's end dot, or the dot that the steps give its
    /// exact end.
    pub(super) fn close(&mut self, device: &Device, edge: &EdgeSteps) {
        let Self::Find { open, found } = self else {
            return;
        };
        let Some(mut text) = open.take() else {
            return;
        };
        if text.end.is_none() {
            text.end = text
                .trails
                .or(text.box_end)
                .or_else(|| edge.end(device, text.visible_end?));
        }
        found.push(text);
    }

    /// The starts of the texts that a drawing found on `line`, drawn from `origin`: a text
    /// after a right or decimal stop ends (or puts its `.`) on the stop's dot, and a text after a
    /// center stop starts half of its width in dots, rounded down, left of it. The stop's dot is
    /// the dot of its distance from the column's edge, with the halves of `Device::line_start`.
    fn starts(self, device: &Device, line: &Line, origin: &Origin) -> Vec<(usize, Length)> {
        let Self::Find { found, .. } = self else {
            return Vec::new();
        };
        found
            .into_iter()
            .filter_map(|text| {
                let (first_dot, first_x) = text.first?;
                let end = text.end? - first_dot;
                let tab = line.placed.get(text.tab)?;
                let after: Vec<Piece> = line
                    .placed
                    .get(text.tab + 1..)?
                    .iter()
                    .map(|placed| placed.piece)
                    .collect();
                let decimal = (text.align == TabAlign::Decimal).then_some('.');
                let width = following_width(&after, decimal);
                let part = match text.align {
                    TabAlign::Center => width.div_toward_zero(2),
                    TabAlign::Right | TabAlign::Decimal => width,
                };
                let distance = tab.x + tab.advance + part;
                let stop = device.snap(
                    first_x + part + device.stop_halves((origin.start, origin.own), distance),
                );
                let back = match text.align {
                    TabAlign::Center => device.dots(device.count(end, Rounding::Down) / 2),
                    TabAlign::Right | TabAlign::Decimal => end,
                };
                Some((text.tab, stop - back))
            })
            .collect()
    }
}

impl Layout<'_> {
    /// How a drawing of `line` from `origin` places the text after its tabs to right and center
    /// stops. On a target that starts an aligned line on a dot, Word places such a text as it
    /// places an aligned line: from a dot, and then whole dots right, so that its written end
    /// lies on the stop's dot after a right stop, and its start half of its written width,
    /// rounded down, left of the stop's dot after a center stop. A line of a right-to-left
    /// paragraph or with an inline drawing keeps the exact places.
    pub(super) fn tab_texts(
        &mut self,
        line: &Line,
        order: super::draw::VisualOrder<'_>,
        origin: &Origin,
    ) -> TabTexts {
        let boxed = line.placed.iter().any(|placed| {
            matches!(
                placed.piece,
                Piece::Object {
                    drawing: Some(_),
                    ..
                }
            )
        });
        if !self.device.aligns_on_dots()
            || boxed
            || origin.right_to_left.is_some()
            || !line
                .placed
                .iter()
                .any(|placed| aligned_tab(placed).is_some())
        {
            return TabTexts::default();
        }
        let drawn = self.items.len();
        let find = TabTexts::Find {
            open: None,
            found: Vec::new(),
        };
        let (_, _, found) = self.emit_with(line, order, origin, find);
        self.items.cut(drawn);
        TabTexts::Place {
            starts: found.starts(&self.device, line, origin),
            pending: None,
            offset: Length::ZERO,
        }
    }
}
