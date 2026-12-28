//! Floating drawings anchored in the body of a section on a turned page, which stand upright on
//! the page while the body's text turns.

use f_office_units::{Edges, Length};

use crate::body::Section;
use crate::floating::{DrawingMarkup, Floating, PageArea, Position, Relative, Wrap};
use crate::item_sources::ShownParagraph;
use crate::layout::Layout;
use crate::params::WRAP_POLYGON_WHOLE;

use super::{Areas, Size, areas, place, sized};

impl Layout<'_> {
    /// The page of the section on a turned page whose body the layout fills, outside a table
    /// cell, a header, a footer and every other story: a floating drawing anchored there stands
    /// upright on that page. `None` elsewhere.
    pub(super) fn upright_page(&self) -> Option<Section> {
        let body = self.page.is_none() && self.story.is_none() && self.column.cell.is_none();
        (body && self.section.turned_page).then(|| self.section_of(self.section_index))
    }

    /// Places the floating drawing `drawing`, anchored in a paragraph whose top, with its space
    /// before, lies `paragraph` down the turned frame of the section on the turned page `page`,
    /// upright on the page, and draws it there. The page and its margins place it as on an
    /// upright page. Across, the column places it from the side of the page where the frame's
    /// paragraph top lies, its right side on the page, to the right margin; down, the paragraph
    /// and the line place it from the side of the page where the frame's column starts, its top
    /// margin. The records of its text's lines wait until the page's body has turned. The
    /// frame's text keeps out of its wrap where it lies on the page
    /// ([`Self::keep_upright_wrap`]). The paragraph `anchor` is the anchor of its items.
    pub(super) fn place_upright(
        &mut self,
        drawing: &Floating,
        (paragraph, para_order): (Length, usize),
        page: &Section,
        anchor: ShownParagraph,
    ) {
        let frame = std::mem::replace(&mut self.section, *page);
        let corner = (page.width - paragraph, self.column.left);
        let (size, x, y) = self.upright_geometry(drawing, corner);
        let height = self.drawn_height(drawing, size, (x, y));
        let lines = self.output.placed.len();
        let whole = (page.width, page.height);
        self.show_floating((drawing, size), (x, y), whole, Some(anchor));
        let own = self.output.placed.split_off(lines);
        self.upright_lines.extend(own);
        self.section = frame;
        self.keep_upright_wrap(
            drawing,
            (x, y, size, height),
            (paragraph, para_order),
            page.width,
        );
    }

    /// The size and the top left corner on the page of `drawing`, which stands upright on the
    /// page of the layout's section: across from `across_start`, the right side on the page of the
    /// anchoring paragraph's top, and down from `down_start`, the top of its column
    /// ([`Self::place_upright`]).
    fn upright_geometry(
        &mut self,
        drawing: &Floating,
        (across_start, down_start): (Length, Length),
    ) -> (Size, Length, Length) {
        let s = self.section;
        let horizontal = areas(s.width, s.left, s.right);
        let vertical = areas(s.height, s.top, s.bottom);
        let quirks = &self.context.quirks;
        let (size, inset) = sized(quirks, drawing, &horizontal, &vertical);
        let size = self.fitted(drawing, size);
        let effect = self.aligned_effect(drawing, size);
        let across = Position {
            align: drawing
                .h
                .align
                .map(|align| align.on_page(self.current_page_is_even())),
            ..drawing.h
        };
        let (across, horizontal) =
            upright_across(across, horizontal, (across_start, s.width - s.right));
        let vml = drawing.written_in == DrawingMarkup::Vml;
        let quirks = &self.context.quirks;
        let x = place(
            quirks,
            across,
            (size.width, effect.left, effect.right),
            inset.0,
            &horizontal,
            across_start,
            vml,
        );
        let place_height = if drawing.v.align.is_some() {
            self.drawn_height(drawing, size, (x, Length::ZERO))
        } else {
            size.height
        };
        let y = place(
            &self.context.quirks,
            drawing.v,
            (place_height, effect.top, effect.bottom),
            inset.1,
            &vertical,
            down_start,
            vml,
        );
        (size, x, y)
    }

    /// Keeps the text of the turned frame out of the wrap of `drawing`, which stands upright on
    /// a page `width` wide with its box of `size` at `x` and `y` on it and `height` high once
    /// drawn: the box turns back into the frame with its wrap, the page's left side of it to the
    /// frame's bottom, its top to the frame's left, its right to the frame's top and its bottom
    /// to the frame's right, so that the lines of the frame keep out of it where it lies on the
    /// page.
    fn keep_upright_wrap(
        &mut self,
        drawing: &Floating,
        (x, y, size, height): (Length, Length, Size, Length),
        (paragraph, para_order): (Length, usize),
        width: Length,
    ) {
        let Some(wrap) = drawing.wrap.map(turned_wrap) else {
            return;
        };
        // Down the frame, the drawing follows the text where the column places it across the
        // page.
        let follows = if drawing.h.from == Relative::Column {
            Relative::Paragraph
        } else {
            Relative::Area(PageArea::Page)
        };
        let turned = Floating {
            wrap: Some(wrap),
            outline: drawing
                .outline
                .iter()
                .map(|&point| turned_point(point))
                .collect(),
            polygon_bounds: drawing.polygon_bounds.map(turned_bounds),
            h: Position::default(),
            v: Position {
                from: follows,
                ..Position::default()
            },
            ..drawing.clone()
        };
        let frame_size = Size::new(height, size.width);
        self.record_floating_wrap(
            &turned,
            (y, width - x - size.width, frame_size, size.width, paragraph),
            (None, None),
            (para_order, false, None),
        );
    }
}

/// The place across of a drawing that stands upright on a turned page, and the areas that it
/// counts from: the column counts from the anchoring paragraph's side of the page, `column`'s
/// start, to its end, and takes the place of the margins; every other place counts as on an
/// upright page.
fn upright_across(
    across: Position,
    horizontal: Areas,
    column: (Length, Length),
) -> (Position, Areas) {
    if across.from != Relative::Column {
        return (across, horizontal);
    }
    (
        Position {
            from: Relative::Area(PageArea::Margin),
            ..across
        },
        Areas {
            text: column,
            ..horizontal
        },
    )
}

/// The wrap of a drawing on a turned page as the turned frame keeps it: each side of the page
/// turns to the side of the frame that [`Layout::keep_upright_wrap`] names, so that the space
/// left and right of the box on the page keeps the frame's lines above and below it.
fn turned_wrap(wrap: Wrap) -> Wrap {
    match wrap {
        Wrap::TopAndBottom {
            above,
            below,
            beside: (left, right),
        } => Wrap::TopAndBottom {
            above: right,
            below: left,
            beside: (above, below),
        },
        Wrap::Beside {
            distances,
            sides,
            polygon,
        } => Wrap::Beside {
            distances: turned_edges(distances),
            sides,
            polygon: polygon.map(turned_edges),
        },
    }
}

/// The edges `edges` of a box on a turned page as the turned frame sees them.
const fn turned_edges<T: Copy>(edges: Edges<T>) -> Edges<T> {
    Edges {
        left: edges.top,
        top: edges.right,
        right: edges.bottom,
        bottom: edges.left,
    }
}

/// A point of a wrap polygon, in 21,600ths of its box from the top left corner on the page, as
/// the turned frame sees it.
const fn turned_point((x, y): (i64, i64)) -> (i64, i64) {
    (y, WRAP_POLYGON_WHOLE - x)
}

/// The bounds of a wrap polygon, in 21,600ths of its box, as the turned frame sees them.
const fn turned_bounds(bounds: Edges<i64>) -> Edges<i64> {
    Edges {
        left: bounds.top,
        top: WRAP_POLYGON_WHOLE - bounds.right,
        right: bounds.bottom,
        bottom: WRAP_POLYGON_WHOLE - bounds.left,
    }
}
