//! Whether a document uses the East Asian font that its default run properties name, which
//! decides on some targets whether its justified lines justify as lines of East Asian text.

use crate::body::{Block, Content, Paragraph};
use crate::floating::Floating;
use crate::styles::TableStyle;
use crate::text::EastAsianDefault;

use super::{Layout, decisions};

impl Layout<'_> {
    /// Records in the shaper, for the layout of the body and of its stories, whether the
    /// document uses the East Asian font of its defaults, which declare `default` in their East
    /// Asian font slot, where the target's justification depends on it. `blocks` are the body's.
    pub(super) fn record_east_asian_default_use(
        &mut self,
        default: EastAsianDefault,
        blocks: &[Block],
    ) {
        let quirks = &self.context.quirks;
        let depends = decisions::justifies_east_asian(quirks, default, false)
            != decisions::justifies_east_asian(quirks, default, true);
        let in_use = !depends || self.uses_east_asian_default(blocks);
        self.shaper.set_east_asian_default_in_use(in_use);
    }

    /// Whether the document uses the East Asian font that its default run properties name: the
    /// font table has an entry for it with no character set or one other than the Western `00`,
    /// or a run of the body `blocks`, of a header or a footer, of a footnote, an endnote or the
    /// separators of their part, of a comment, or of a text box in them takes it as its East
    /// Asian font, whatever its text. A paragraph's mark does not count, and neither does the
    /// separator that the layout draws for a document without a notes part.
    fn uses_east_asian_default(&self, blocks: &[Block]) -> bool {
        self.shaper
            .table_names_east_asian_default(self.styles.default_run())
            || std::iter::once(blocks)
                .chain(self.story_blocks())
                .any(|blocks| self.blocks_use_east_asian_default(blocks, None))
    }

    /// The blocks of the headers and footers of the sections, of the footnotes and endnotes and,
    /// where the document has their part, their separators, and of the comments.
    fn story_blocks(&self) -> impl Iterator<Item = &[Block]> {
        let parts = (self.sections.iter())
            .flat_map(|section| [&section.headers, &section.footers])
            .flat_map(|stories| [&stories.default, &stories.first, &stories.even])
            .flatten()
            .map(|story| &*story.blocks);
        let notes = [&*self.context.notes, &*self.context.endnotes]
            .into_iter()
            .flat_map(|notes| {
                let written = !notes.part.as_str().is_empty();
                [
                    notes.separator.as_slice(),
                    notes.continuation.as_slice(),
                    notes.continuation_notice.as_slice(),
                ]
                .into_iter()
                .filter(move |_| written)
                .chain(notes.by_id.values().map(Vec::as_slice))
            });
        let comments =
            (self.context.comments.by_id.values()).map(|comment| comment.blocks.as_slice());
        parts.chain(notes).chain(comments)
    }

    /// Whether a run of `blocks`, in a cell whose table style gives `cell`, takes the East Asian
    /// font of the defaults.
    fn blocks_use_east_asian_default(&self, blocks: &[Block], cell: Option<&TableStyle>) -> bool {
        blocks.iter().any(|block| match block {
            Block::Paragraph(paragraph) => self.paragraph_uses_east_asian_default(paragraph, cell),
            Block::Table(table) => {
                let style = self.styles.table(table.props.style.as_deref());
                (style.cell_styles(table).iter()).any(|(_, _, cell, cell_style)| {
                    self.blocks_use_east_asian_default(&cell.blocks, Some(cell_style))
                })
            }
        })
    }

    /// Whether a run of `paragraph`, in a cell whose table style gives `cell`, or of a text box
    /// in it takes the East Asian font of the defaults.
    fn paragraph_uses_east_asian_default(
        &self,
        paragraph: &Paragraph,
        cell: Option<&TableStyle>,
    ) -> bool {
        let defaults = self.styles.default_run();
        let (_, base) = self
            .styles
            .paragraph(paragraph.props.style.as_deref(), cell);
        paragraph.runs.iter().any(|run| {
            let props = crate::cascade::run(self.styles, &self.context.quirks, run, &base);
            self.shaper.takes_east_asian_default(&props, defaults)
                || (run.content.iter()).any(|content| match content {
                    Content::Drawing(drawing) => {
                        self.drawing_uses_east_asian_default(&drawing.shape)
                    }
                    Content::Floating(floating) => self.drawing_uses_east_asian_default(floating),
                    _ => false,
                })
        })
    }

    /// Whether a run of the text of `drawing` or of the parts of its group, at every depth,
    /// takes the East Asian font of the defaults.
    fn drawing_uses_east_asian_default(&self, drawing: &Floating) -> bool {
        self.blocks_use_east_asian_default(&drawing.blocks, None)
            || (drawing.parts.iter()).any(|(_, _, part)| self.drawing_uses_east_asian_default(part))
    }
}
