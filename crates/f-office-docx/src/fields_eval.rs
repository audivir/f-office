//! Opt-in Word field evaluation (`=` formulas, numeric picture switches, and table grids).
//!
//! Default `Document::open` read and render never overwrites cached Word field results. This
//! module provides deterministic, pure-Rust, fixed-point evaluation for edit-time field refresh.

mod decimal;
pub(crate) use decimal::mul_div_u128_round_half_away;
mod formula;
mod picture;
mod seq;
mod table;
mod toc;

#[cfg(test)]
mod tests;

pub use decimal::FormulaDecimal;
pub use formula::{
    BookmarkContext, CellAddr, CellRangeSpec, Direction, FormulaContext, FormulaError,
    FormulaResult, ParsedFormula, evaluate_formula, evaluate_parsed, parse_cell_addr,
    parse_formula,
};
pub use picture::format_numeric_picture;
pub use seq::{ParsedSeqField, SeqFormat, SeqTracker, parse_seq_field};
pub use table::{
    TableFormulaCell, TableFormulaEvaluation, TableFormulaGrid, evaluate_table_formulas,
};
pub use toc::{ParsedTocField, TocKind, parse_toc_field};
pub(crate) use toc::{TocEntrySpec, render_toc_xml};
