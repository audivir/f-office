//! Page breaks before table rows. A table whose first paragraph has `w:pageBreakBefore` starts
//! a new page, and on a target that breaks before rows
//! ([`TableRules::breaks_before_rows`]) so does a later row whose first paragraph has it, below
//! the header rows that repeat there. Only the first paragraph of a row's first cell counts.

use super::merges::Merges;
use super::row_starts::RowVia;
use super::{Shape, Table};
use crate::body::Block;
use crate::layout::Layout;
use crate::layout::decisions::TableRules;
use crate::table::Row;

impl Layout<'_> {
    /// Whether the first paragraph of `row`, in its first cell or in a table nested at the
    /// start of that cell, has a page break before it (`w:pageBreakBefore`).
    fn row_starts_with_page_break(&self, row: &Row) -> bool {
        match row.cells.first().and_then(|cell| cell.blocks.first()) {
            Some(Block::Paragraph(paragraph)) => {
                self.styles
                    .paragraph_properties_without_list_level(&paragraph.props, None)
                    .flags()
                    .page_break_before
            }
            Some(Block::Table(nested)) => self.breaks_before_table(nested),
            _ => false,
        }
    }

    /// Whether the table's first paragraph, in its first cell or in a table nested at the
    /// start of that cell, has a page break before it (`w:pageBreakBefore`).
    pub(super) fn breaks_before_table(&self, table: &Table) -> bool {
        table
            .rows
            .first()
            .is_some_and(|row| self.row_starts_with_page_break(row))
    }

    /// Starts a page before a table of the body whose first paragraph has a page break before
    /// it, as that paragraph would outside a table, unless the page holds no line yet.
    pub(super) fn break_page_before_table(&mut self, table: &Table) {
        if self.column.cell.is_none()
            && ((self.breaks_before_table(table) && !self.page_has_no_line())
                || (self.blocks_section_footnotes_on_page()
                    && super::super::notes::table_has_footnote(table)))
        {
            self.new_page();
            self.previous = None;
        }
    }

    /// Whether row `index` of `shape`'s table, a row after the first, starts a new page by the
    /// page break before its first paragraph, on a target that breaks before rows. From the
    /// mode of [`crate::mode::ModeRules::kept_rows_hold_row_breaks`], a row above that is kept
    /// with it by its own `w:keepNext` holds it on its page, and the page break counts for
    /// nothing.
    pub(super) fn breaks_before_row(&self, shape: &Shape, index: usize) -> bool {
        let Some(above) = index.checked_sub(1) else {
            return false;
        };
        let starts = TableRules::of(&self.context.quirks).breaks_before_rows()
            && shape
                .grid
                .table
                .rows
                .get(index)
                .is_some_and(|row| self.row_starts_with_page_break(row));
        let held = self.settings.mode_rules.kept_rows_hold_row_breaks()
            && self.row_kept_by_paragraph(shape, above);
        starts && !held
    }

    /// Moves row `index` of `shape`'s table of the body to the next page before it is laid out,
    /// where it starts a new page by the page break before its first paragraph
    /// ([`Self::breaks_before_row`]) and the page holds a line. The header rows repeat at the top
    /// of that page.
    pub(super) fn break_page_before_row(
        &mut self,
        shape: &mut Shape,
        index: usize,
        merges: &mut Merges,
    ) {
        if merges.paginate
            && self.column.cell.is_none()
            && !self.page_has_no_line()
            && self.breaks_before_row(shape, index)
        {
            merges.cut_turned();
            self.row_to_next_page(shape, (index, self.y), merges, RowVia::Break);
        }
    }
}
