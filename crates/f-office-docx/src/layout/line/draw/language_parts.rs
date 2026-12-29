//! The parts of a run of a line's glyphs in each language of their text.
//!
//! The writer ends a text object where the language of the text changes, and the glyphs of each
//! language are an item of their own, which shows the characters in that language. The run's
//! fills and lines, such as its strikethrough and a fill that spans its glyphs, go on across the
//! change. So a run of the line keeps its glyphs together and notes where each language starts,
//! and only its finished glyphs are cut into an item for each part.

use std::ops::Range;

use f_office_paint::{Glyph, GlyphRun};

use crate::item_sources::{LanguageId, RunRange};

/// The glyphs of a run of a line in one language, from its glyph `first`, with the runs of its
/// paragraph whose characters they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LanguagePart {
    /// The first glyph of the part, counted among the glyphs of the run.
    pub(super) first: usize,
    /// The language of the part's glyphs; none while no glyph of the part has one.
    pub(super) language: Option<LanguageId>,
    /// The runs of the paragraph whose characters the part's glyphs show; none before the
    /// first glyph of a run.
    pub(super) runs: Option<RunRange>,
}

/// The glyphs of one part of a finished run of a line ([`LanguageParts::cut`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LanguagePiece {
    /// The part, or none where the run stays whole.
    pub(super) part: Option<LanguagePart>,
    /// The range of the part's glyphs among those of the run.
    pub(super) glyphs: Range<usize>,
    /// A run of those glyphs, with their text alone.
    pub(super) run: GlyphRun,
}

/// The parts of a run of a line by the language of its glyphs: a part starts at a glyph whose
/// language is not that of the part before it, and a glyph that has no language stays in the
/// part before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LanguageParts(Vec<LanguagePart>);

impl LanguageParts {
    /// Notes that the glyph `index` of the run, which is about to be written, has the language
    /// `language`, when it has one: it starts a new part where the part before it names another.
    pub(super) fn note_language(&mut self, index: usize, language: Option<LanguageId>) {
        let Some(language) = language else {
            return;
        };
        match self.0.last_mut() {
            Some(part) if part.language.is_none() => part.language = Some(language),
            Some(part) if part.language == Some(language) => {}
            last => {
                let first = if last.is_some() { index } else { 0 };
                self.0.push(LanguagePart {
                    first,
                    language: Some(language),
                    runs: None,
                });
            }
        }
    }

    /// Notes that the glyph about to be written shows a character of the run `run` of its
    /// paragraph.
    pub(super) fn note_run(&mut self, run: u32) {
        match self.0.last_mut() {
            Some(part) => {
                part.runs = Some(part.runs.map_or(RunRange::one(run), |runs| runs.with(run)));
            }
            None => self.0.push(LanguagePart {
                first: 0,
                language: None,
                runs: Some(RunRange::one(run)),
            }),
        }
    }

    /// Whether a glyph of the language `language` starts a part: where the last part and the
    /// glyph both name a language, and not the same one.
    pub(super) fn changes(&self, language: Option<LanguageId>) -> bool {
        changes(self.0.last().and_then(|part| part.language), language)
    }

    /// The language of the first part, which the run's fills and lines show.
    pub(super) fn first_language(&self) -> Option<LanguageId> {
        self.0.first().and_then(|part| part.language)
    }

    /// The glyphs of `run`, the finished run whose parts these are, cut where its parts start,
    /// in the order of the glyphs. A part without glyphs is left out. A run of one part, or
    /// whose parts' texts do not follow one another, stays whole, with no part.
    pub(super) fn cut(&self, run: GlyphRun) -> Vec<LanguagePiece> {
        let parts = self.ranges(run.glyphs.len());
        let texts = (parts.len() > 1)
            .then(|| texts_in_order(&run, &parts))
            .flatten();
        let Some(texts) = texts else {
            let glyphs = 0..run.glyphs.len();
            return vec![LanguagePiece {
                part: None,
                glyphs,
                run,
            }];
        };
        (parts.into_iter().zip(texts))
            .map(|((part, glyphs), text)| LanguagePiece {
                part: Some(part),
                run: piece_of(&run, glyphs.clone(), text),
                glyphs,
            })
            .collect()
    }

    /// Each part that holds glyphs of a run of `count` glyphs, with the range of its glyphs.
    fn ranges(&self, count: usize) -> Vec<(LanguagePart, Range<usize>)> {
        let ends = (self.0.iter().skip(1))
            .map(|next| next.first)
            .chain(std::iter::once(count));
        (self.0.iter().zip(ends))
            .filter_map(|(part, end)| {
                let end = end.min(count);
                let start = part.first.min(end);
                (start < end).then_some((*part, start..end))
            })
            .collect()
    }
}

/// Whether text of the language `next` after text of the language `open` changes the language:
/// where both name a language, and not the same one.
pub(super) fn changes(open: Option<LanguageId>, next: Option<LanguageId>) -> bool {
    matches!((open, next), (Some(open), Some(next)) if open != next)
}

/// The range of `run`'s text that each of `parts` shows, when each holds whole characters and
/// each lies after the one before it.
fn texts_in_order(
    run: &GlyphRun,
    parts: &[(LanguagePart, Range<usize>)],
) -> Option<Vec<Range<usize>>> {
    let texts = (parts.iter())
        .map(|(_, glyphs)| text_of(run, glyphs.clone()))
        .collect::<Option<Vec<_>>>()?;
    let in_order = texts
        .windows(2)
        .all(|pair| matches!(pair, [before, after] if before.end <= after.start));
    in_order.then_some(texts)
}

/// The range of `run`'s text that its glyphs `glyphs` show, from the first character of any of
/// them to the last, when it holds whole characters.
fn text_of(run: &GlyphRun, glyphs: Range<usize>) -> Option<Range<usize>> {
    let glyphs = run.glyphs.get(glyphs)?;
    let start = glyphs.iter().map(|glyph| glyph.text_start).min()?;
    let end = glyphs.iter().map(|glyph| glyph.text_end).max()?;
    let range = usize::try_from(start).ok()?..usize::try_from(end).ok()?;
    run.text.get(range.clone()).map(|_| range)
}

/// A run of `run`'s glyphs `glyphs`, which show its text `text`, with that text alone.
fn piece_of(run: &GlyphRun, glyphs: Range<usize>, text: Range<usize>) -> GlyphRun {
    let offset = u32::try_from(text.start).unwrap_or(u32::MAX);
    let glyphs = (run.glyphs.get(glyphs).unwrap_or_default().iter())
        .map(|glyph| Glyph {
            text_start: glyph.text_start.saturating_sub(offset),
            text_end: glyph.text_end.saturating_sub(offset),
            ..glyph.clone()
        })
        .collect();
    GlyphRun {
        text: run.text.get(text).unwrap_or_default().to_owned(),
        glyphs,
        ..run.clone()
    }
}

#[cfg(test)]
mod tests {
    use f_office_fonts::FontId;
    use f_office_paint::{Glyph, GlyphRun, Rgb};
    use f_office_units::Length;

    use super::{LanguagePart, LanguageParts, LanguagePiece, changes};
    use crate::item_sources::{LanguageId, RunRange};
    use crate::table_slot::TableSlot;

    fn language(index: usize) -> Option<LanguageId> {
        TableSlot::of(index).map(LanguageId::new)
    }

    /// A run of a glyph for each character of `text`, each a byte.
    fn run_of(text: &str) -> GlyphRun {
        let glyphs = (0..text.len())
            .map(|index| {
                let at = u32::try_from(index).unwrap();
                Glyph {
                    id: at + 1,
                    x: Length::from_units(i64::from(at) * 100),
                    y: Length::ZERO,
                    text_start: at,
                    text_end: at + 1,
                }
            })
            .collect();
        GlyphRun {
            font: FontId::from_index(0),
            size: Length::from_units(1000),
            color: Rgb::BLACK,
            text: text.to_owned(),
            glyphs,
            outline: None,
            filled: true,
            effect: false,
            turn: None,
        }
    }

    /// The language of a piece's part, or none where the run stays whole, the range of its
    /// glyphs and its text.
    type Summary = (Option<Option<LanguageId>>, std::ops::Range<usize>, String);

    /// The [`Summary`] of each piece of `pieces`.
    fn summary(pieces: &[LanguagePiece]) -> Vec<Summary> {
        (pieces.iter())
            .map(|piece| {
                let language = piece.part.map(|part| part.language);
                (language, piece.glyphs.clone(), piece.run.text.clone())
            })
            .collect()
    }

    #[test]
    fn a_glyph_of_another_language_starts_a_part_and_one_of_none_stays() {
        let mut parts = LanguageParts::default();
        parts.note_run(0);
        parts.note_language(0, language(0));
        parts.note_language(1, None);
        assert!(!parts.changes(None));
        assert!(!parts.changes(language(0)));
        assert!(parts.changes(language(1)));
        parts.note_language(2, language(1));
        parts.note_run(1);
        assert_eq!(parts.first_language(), language(0));
        assert_eq!(
            parts.0,
            vec![
                LanguagePart {
                    first: 0,
                    language: language(0),
                    runs: Some(RunRange::one(0)),
                },
                LanguagePart {
                    first: 2,
                    language: language(1),
                    runs: Some(RunRange::one(1)),
                },
            ]
        );
    }

    #[test]
    fn the_first_language_names_the_glyphs_written_before_it() {
        let mut parts = LanguageParts::default();
        parts.note_run(3);
        parts.note_language(2, language(4));
        assert_eq!(parts.0.len(), 1);
        assert_eq!(parts.first_language(), language(4));
        assert!(!changes(None, language(4)));
        assert!(!changes(language(4), None));
    }

    #[test]
    fn cuts_the_glyphs_and_the_text_where_each_part_starts() {
        let mut parts = LanguageParts::default();
        parts.note_language(0, language(0));
        parts.note_language(3, language(1));
        let pieces = parts.cut(run_of("abcde"));
        assert_eq!(
            summary(&pieces),
            vec![
                (Some(language(0)), 0..3, "abc".to_owned()),
                (Some(language(1)), 3..5, "de".to_owned()),
            ]
        );
        let starts: Vec<_> = (pieces.iter())
            .map(|piece| {
                piece
                    .run
                    .glyphs
                    .iter()
                    .map(|glyph| glyph.text_start)
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(starts, vec![vec![0, 1, 2], vec![0, 1]]);
    }

    #[test]
    fn keeps_a_run_of_one_part_whole() {
        let mut parts = LanguageParts::default();
        parts.note_language(0, language(0));
        let whole = run_of("abc");
        let pieces = parts.cut(whole.clone());
        assert_eq!(
            pieces,
            vec![LanguagePiece {
                part: None,
                glyphs: 0..3,
                run: whole,
            }]
        );
    }

    #[test]
    fn keeps_a_run_whole_whose_parts_share_text() {
        let mut parts = LanguageParts::default();
        parts.note_language(0, language(0));
        parts.note_language(1, language(1));
        let mut run = run_of("ab");
        // The first glyph shows both characters, as a ligature does.
        if let Some(first) = run.glyphs.first_mut() {
            first.text_end = 2;
        }
        let pieces = parts.cut(run.clone());
        assert_eq!(summary(&pieces), vec![(None, 0..2, "ab".to_owned())]);
    }

    #[test]
    fn leaves_out_a_part_without_glyphs() {
        let mut parts = LanguageParts::default();
        parts.note_language(0, language(0));
        parts.note_language(2, language(1));
        parts.note_language(2, language(2));
        let pieces = parts.cut(run_of("abcd"));
        assert_eq!(
            summary(&pieces),
            vec![
                (Some(language(0)), 0..2, "ab".to_owned()),
                (Some(language(2)), 2..4, "cd".to_owned()),
            ]
        );
    }
}
