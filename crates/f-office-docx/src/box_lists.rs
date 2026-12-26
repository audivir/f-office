//! The list counters with which the text boxes of a story start.
//!
//! Word keeps the text of all text boxes of the body in one story of its own, first the boxes of
//! the older markup (VML) and then the others, each in the order of their anchors, and that of
//! the boxes of the headers and footers in another. Its lists count
//! through each of them from the start, apart from the text that anchors the boxes. So the
//! first box that uses a list of the body starts it at its first number, and the next box goes
//! on from there, wherever the boxes stand on the pages.

use std::rc::Rc;

use crate::body::{Block, Content};
use crate::floating::{BoxText, DrawingMarkup, Floating};
use crate::numbering::{ListCounters, Numbering};
use crate::story_lists::ListCount;
use crate::styles::Styles;

/// The markups of the text boxes, in the order in which their boxes count.
pub(crate) const MARKUPS: [DrawingMarkup; 2] = [DrawingMarkup::Vml, DrawingMarkup::DrawingMl];

/// The count of the lists through the text boxes of the body, or of all headers and footers.
#[derive(Clone, Debug)]
pub(crate) struct BoxLists(ListCount);

impl BoxLists {
    /// The count before the first box of a story, for the list definitions of `numbering`.
    pub(crate) fn of(numbering: &Numbering) -> Self {
        Self(ListCount::from_start(numbering, Rc::default()))
    }

    /// Gives each text box that `blocks` anchor the counters with which it starts, and counts its
    /// paragraphs: first the boxes of the older markup, then the others, each in the order of
    /// the text.
    pub(crate) fn count(&mut self, blocks: &mut [Block], styles: &Styles) {
        for markup in MARKUPS {
            self.count_of(markup, blocks, styles);
        }
    }

    /// Counts the text boxes of `markup` that `blocks` anchor.
    pub(crate) fn count_of(
        &mut self,
        markup: DrawingMarkup,
        blocks: &mut [Block],
        styles: &Styles,
    ) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    for content in paragraph.runs.iter_mut().flat_map(|run| &mut run.content) {
                        match content {
                            Content::Floating(drawing) if drawing.written_in == markup => {
                                self.drawing(drawing, styles);
                            }
                            Content::Drawing(inline)
                                if inline.shape.written_in == markup
                                    && holds_text(&inline.shape) =>
                            {
                                self.drawing(&mut Rc::make_mut(inline).shape, styles);
                            }
                            _ => {}
                        }
                    }
                }
                Block::Table(table) => {
                    for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                        self.count_of(markup, &mut cell.blocks, styles);
                    }
                }
            }
        }
    }

    /// Counts the text box of `drawing`, then those of the parts of its group.
    fn drawing(&mut self, drawing: &mut Floating, styles: &Styles) {
        if drawing.box_text == BoxText::Paragraphs && !drawing.blocks.is_empty() {
            drawing.list_start = Some(self.0.reached());
            self.0.count(&drawing.blocks, styles);
        }
        for (_, _, part) in &mut drawing.parts {
            self.drawing(part, styles);
        }
    }
}

/// Whether `drawing` or a part of its group holds a text box of paragraphs.
fn holds_text(drawing: &Floating) -> bool {
    (drawing.box_text == BoxText::Paragraphs && !drawing.blocks.is_empty())
        || drawing.parts.iter().any(|(_, _, part)| holds_text(part))
}

/// The counters with which each text box that `block` anchors starts, in the order of the text.
/// A block whose boxes start otherwise after an edit before it is laid out again.
pub(crate) fn starts(block: &Block) -> Vec<Rc<ListCounters>> {
    let mut out = Vec::new();
    push_starts(std::slice::from_ref(block), &mut out);
    out
}

fn push_starts(blocks: &[Block], out: &mut Vec<Rc<ListCounters>>) {
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                for content in paragraph.runs.iter().flat_map(|run| &run.content) {
                    match content {
                        Content::Floating(drawing) => push_drawing_starts(drawing, out),
                        Content::Drawing(inline) => push_drawing_starts(&inline.shape, out),
                        _ => {}
                    }
                }
            }
            Block::Table(table) => {
                for cell in table.rows.iter().flat_map(|row| &row.cells) {
                    push_starts(&cell.blocks, out);
                }
            }
        }
    }
}

fn push_drawing_starts(drawing: &Floating, out: &mut Vec<Rc<ListCounters>>) {
    out.extend(drawing.list_start.clone());
    for (_, _, part) in &drawing.parts {
        push_drawing_starts(part, out);
    }
}
