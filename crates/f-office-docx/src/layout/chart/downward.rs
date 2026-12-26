//! Category labels and axis titles that read downward: turned 90 degrees clockwise, with their East Asian letters
//! turned too or upright (`a:bodyPr` with `vert="eaVert"`).

use f_office_paint::{Glyph, GlyphRun, Item, Rgb, Turn};
use f_office_units::Length;

use super::categories::DOWNWARD;
use super::labels::ChartText;
use crate::character_class::CharacterClass;
use crate::chart::{CategoryRotation, Columns};
use crate::layout::{Layout, decisions};
use crate::props::RunProps;

/// How the East Asian letters of a label that reads downward stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DownwardLetters {
    /// Turned with the line, as every other letter.
    Turned,
    /// Upright, one below the other.
    Upright,
}

impl DownwardLetters {
    /// How the letters of the category labels of `chart` stand, or `None` for labels that do not
    /// read downward.
    pub(super) fn of(chart: &Columns) -> Option<Self> {
        match chart.axis_forms.category_rotation {
            CategoryRotation::Downward => Some(Self::Turned),
            CategoryRotation::Stacked => Some(Self::Upright),
            CategoryRotation::Auto
            | CategoryRotation::Upright
            | CategoryRotation::Diagonal
            | CategoryRotation::Vertical => None,
        }
    }

    /// Whether a glyph that draws `text` stands upright.
    fn stands(self, text: &str) -> bool {
        self == Self::Upright
            && (text.chars().next()).is_some_and(|ch| CharacterClass::EastAsianFont.contains(ch))
    }
}

impl Layout<'_> {
    /// The text of a category label of `chart` in the look `props`, with the advances that its
    /// letters take along its line: an upright letter of a label that reads downward takes the
    /// advance height of its glyph, where the face has one.
    pub(super) fn category_text(
        &mut self,
        chart: &Columns,
        props: &RunProps,
        text: &str,
    ) -> Option<ChartText> {
        self.downward_text(DownwardLetters::of(chart), props, text)
    }

    /// The text `text` in the look `props` with the advances that its letters take along a line
    /// that reads downward with its letters as `letters` says, or as they are without it.
    pub(super) fn downward_text(
        &mut self,
        letters: Option<DownwardLetters>,
        props: &RunProps,
        text: &str,
    ) -> Option<ChartText> {
        let mut shaped = self.chart_text(props, text)?;
        let Some(letters) = letters else {
            return Some(shaped);
        };
        let fonts = self.shaper.fonts();
        for run in &mut shaped.runs {
            for ((id, shown), advance) in run.glyphs.iter().zip(&mut run.advances) {
                let heights = fonts.vertical_advance(run.font, *id);
                let widths = fonts.advance(run.font, *id).filter(|width| *width > 0);
                if let (true, Some(height), Some(width)) = (letters.stands(shown), heights, widths)
                {
                    *advance = advance
                        .checked_mul(i64::from(height))?
                        .div_toward_zero(i64::from(width));
                }
            }
        }
        Some(shaped)
    }

    /// Appends the items of the line `text` that reads downward from `(x, y)`, `x` its turned
    /// baseline and `y` its start, in `color` with its letters as `letters` says. An upright
    /// letter takes its advance height along the line ([`Self::category_text`]), its left side the face's win descent left of the
    /// turned baseline and its own baseline the face's win top below its place.
    pub(super) fn push_downward_items(
        &self,
        text: ChartText,
        (x, y): (Length, Length),
        (letters, color): (DownwardLetters, Rgb),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let mut down = y + text.lead;
        for run in text.runs {
            let (font, size, cell) = (run.font, run.size, run.cell);
            let mut part = Part::new(None);
            for ((id, shown), advance) in run.glyphs.into_iter().zip(run.advances) {
                let upright = letters.stands(&shown);
                let turn = (!upright).then_some(DOWNWARD);
                if turn != part.turn {
                    part.finish((font, size, color), items);
                    part = Part::new(turn);
                }
                if upright {
                    let fonts = self.shaper.fonts();
                    let form = decisions::upright_form(&self.context.quirks, fonts, (font, id));
                    part.push(form, &shown, (x - cell.descent, down + cell.top))?;
                } else {
                    part.push(id, &shown, (x, down))?;
                }
                down += advance;
            }
            part.finish((font, size, color), items);
        }
        Some(())
    }
}

/// Glyphs of a run that stand the same way.
struct Part {
    /// Their turn, or `None` for upright ones.
    turn: Option<Turn>,
    /// The text that they draw.
    text: String,
    /// The glyphs.
    glyphs: Vec<Glyph>,
}

impl Part {
    /// A part of the turn `turn` without glyphs.
    const fn new(turn: Option<Turn>) -> Self {
        Self {
            turn,
            text: String::new(),
            glyphs: Vec::new(),
        }
    }

    /// Adds the glyph `id` that draws `shown` at `(x, y)`.
    fn push(&mut self, id: u32, shown: &str, (x, y): (Length, Length)) -> Option<()> {
        let text_start = u32::try_from(self.text.len()).ok()?;
        self.text.push_str(shown);
        self.glyphs.push(Glyph {
            id,
            x,
            y,
            text_start,
            text_end: u32::try_from(self.text.len()).ok()?,
        });
        Some(())
    }

    /// Appends the part's item in the font and the size of its run and in `color`, unless it has
    /// no glyphs.
    fn finish(
        self,
        (font, size, color): (f_office_fonts::FontId, Length, Rgb),
        items: &mut Vec<Item>,
    ) {
        if self.glyphs.is_empty() {
            return;
        }
        items.push(Item::Glyphs(GlyphRun {
            font,
            size,
            color,
            text: self.text,
            glyphs: self.glyphs,
            outline: None,
            filled: true,
            effect: false,
            turn: self.turn,
        }));
    }
}
