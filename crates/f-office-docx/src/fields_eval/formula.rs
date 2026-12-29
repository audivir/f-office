//! Recursive-descent parser and evaluator for Word `=` field formulas.
//!
//! Evaluates Word field expressions with fixed-point decimal arithmetic:
//! - Unary `+`/`-` binds tighter than `^` (`=-2^2` evaluates to `4`).
//! - Postfix `%` divides by `100` (`=100+10%` evaluates to `100.1`).
//! - `INT(x)` truncates toward zero (`INT(-2.3) = -2`).
//! - `ROUND(x, n)` rounds half away from zero (`ROUND(-2.5, 0) = -3`).
//! - `MOD(a, b)` keeps the dividend sign (`MOD(-10, 3) = -1`).

use std::collections::HashMap;
use std::fmt;

use super::decimal::{ArithmeticError, FormulaDecimal, ParsedLiteral};
use super::picture::{format_default, format_picture_inner};
use crate::configuration::NumberSeparators;
use crate::params::{
    ALPHABET_LETTERS, MAX_FORMULA_CELL_INDEX, MAX_FORMULA_DEPTH, MAX_FORMULA_NODES,
};

/// 0-based table cell coordinate `(row, col)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct CellAddr {
    /// 0-based row index (`1` in A1 notation is `row = 0`).
    pub row: usize,
    /// 0-based column index (`A` in A1 notation is `col = 0`).
    pub col: usize,
}

impl CellAddr {
    /// Creates a 0-based cell coordinate `(row, col)`.
    #[must_use]
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

/// Directional table range keywords accepted inside aggregate functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Direction {
    /// Contiguous numeric cells above the formula cell.
    Above,
    /// Contiguous numeric cells below the formula cell.
    Below,
    /// Contiguous numeric cells to the left of the formula cell.
    Left,
    /// Contiguous numeric cells to the right of the formula cell.
    Right,
}

/// Explicit table range reference (`A1:B3`, `A:B`, or `1:3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellRangeSpec {
    /// Rectangular cell range `start:end` (inclusive, normalized).
    Rect {
        /// Top-left cell coordinate.
        start: CellAddr,
        /// Bottom-right cell coordinate.
        end: CellAddr,
    },
    /// Whole-column range `A:C` (0-based inclusive).
    Cols {
        /// First 0-based column.
        start: usize,
        /// Last 0-based column.
        end: usize,
    },
    /// Whole-row range `1:3` (0-based inclusive).
    Rows {
        /// First 0-based row.
        start: usize,
        /// Last 0-based row.
        end: usize,
    },
}

/// Typed formula evaluation error.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FormulaError {
    /// Malformed syntax or unexpected token.
    Syntax,
    /// Division or modulo by zero.
    ZeroDivide,
    /// Reference to an undefined bookmark (uppercase name).
    UndefinedBookmark(String),
    /// Invalid or out-of-bounds cell/range reference.
    InvalidReference,
    /// Cyclic formula dependency in a table.
    Cycle,
    /// Expression exceeded the maximum nesting depth (`MAX_FORMULA_DEPTH`).
    DepthLimit,
    /// Expression exceeded the maximum AST node count (`MAX_FORMULA_NODES`).
    NodeLimit,
    /// Numeric value overflowed fixed-point bounds.
    Overflow,
    /// Wrong argument count, unsupported function, or invalid domain.
    InvalidArguments,
}

impl FormulaError {
    /// Returns the Word-compatible error string for display in cached field results.
    #[must_use]
    pub fn word_message(&self) -> String {
        match self {
            Self::Syntax => "!Syntax Error".to_owned(),
            Self::ZeroDivide => "!Zero Divide".to_owned(),
            Self::UndefinedBookmark(name) => format!("!Undefined Bookmark, {name}"),
            Self::InvalidReference => "!Invalid Reference".to_owned(),
            Self::Cycle => "!Formula Cycle".to_owned(),
            Self::DepthLimit | Self::NodeLimit => "!Expression Too Complex".to_owned(),
            Self::Overflow => "!Number Overflow".to_owned(),
            Self::InvalidArguments => "!Invalid Arguments".to_owned(),
        }
    }
}

impl fmt::Display for FormulaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.word_message())
    }
}

impl std::error::Error for FormulaError {}

impl From<ArithmeticError> for FormulaError {
    fn from(err: ArithmeticError) -> Self {
        match err {
            ArithmeticError::ZeroDivide => Self::ZeroDivide,
            ArithmeticError::Overflow => Self::Overflow,
            ArithmeticError::Domain => Self::InvalidArguments,
        }
    }
}

/// Outcome of evaluating and formatting a single Word `=` formula.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FormulaResult {
    /// Evaluated numeric value (`None` when an aggregate like `AVERAGE` over an empty range
    /// produces an empty result).
    pub value: Option<FormulaDecimal>,
    /// Formatted display string ready to write back into the field's cached result run.
    pub formatted: String,
}

/// Parsed representation of a Word `= expr [\# picture]` formula instruction.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParsedFormula {
    pub(crate) expr: Expr,
    pub(crate) picture: Option<String>,
    pub(crate) max_literal_decimals: u32,
}

/// Lookup context supplied while evaluating a [`ParsedFormula`].
pub trait FormulaContext {
    /// Resolves a bookmark name (case-insensitive) to a numeric value, if defined.
    fn bookmark(&self, name: &str) -> Option<FormulaDecimal>;

    /// Returns `true` when this formula is evaluated inside a table cell.
    fn in_table(&self) -> bool {
        false
    }

    /// Resolves a single cell reference `addr` inside a table (returns `Ok(None)` for an empty
    /// or non-numeric cell, or `Err(Cycle)` if cyclic).
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError`] on cyclic dependencies or out-of-bounds table access.
    fn cell_value(&mut self, _addr: CellAddr) -> Result<Option<FormulaDecimal>, FormulaError> {
        Err(FormulaError::InvalidReference)
    }

    /// Resolves a directional keyword (`ABOVE`, `BELOW`, `LEFT`, `RIGHT`) relative to the current
    /// table cell.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError`] when called outside a table or on cyclic dependencies.
    fn direction_values(
        &mut self,
        _direction: Direction,
    ) -> Result<Vec<FormulaDecimal>, FormulaError> {
        Err(FormulaError::InvalidReference)
    }

    /// Resolves an explicit cell range (`A1:B3`, `A:B`, `1:3`) inside the current table.
    ///
    /// # Errors
    ///
    /// Returns [`FormulaError`] when called outside a table or on cyclic dependencies.
    fn range_values(&mut self, _range: CellRangeSpec) -> Result<Vec<FormulaDecimal>, FormulaError> {
        Err(FormulaError::InvalidReference)
    }
}

/// Simple standalone context backed by a map of bookmark names to numeric values.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct BookmarkContext {
    bookmarks: HashMap<crate::bookmark::BookmarkKey, FormulaDecimal>,
}

impl BookmarkContext {
    /// Creates an empty bookmark map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts a bookmark value (stored case-insensitively).
    pub fn insert(&mut self, name: impl AsRef<str>, value: FormulaDecimal) {
        self.bookmarks
            .insert(crate::bookmark::BookmarkKey::new(name.as_ref()), value);
    }

    /// Inserts a bookmark parsed from visible text using `separators`.
    pub fn insert_text(&mut self, name: impl AsRef<str>, text: &str, separators: NumberSeparators) {
        if let Some(value) = FormulaDecimal::parse_cell_value(text, separators) {
            self.insert(name, value);
        }
    }
}

impl FormulaContext for BookmarkContext {
    fn bookmark(&self, name: &str) -> Option<FormulaDecimal> {
        self.bookmarks
            .get(&crate::bookmark::BookmarkKey::new(name))
            .copied()
    }
}

/// Parses a Word `= expr [\# picture]` formula instruction string.
///
/// # Errors
///
/// Returns [`FormulaError`] when the string does not start with `=`, has syntax errors, or
/// exceeds `MAX_FORMULA_DEPTH` or `MAX_FORMULA_NODES`.
pub fn parse_formula(
    instruction: &str,
    separators: NumberSeparators,
) -> Result<ParsedFormula, FormulaError> {
    let trimmed = instruction.trim();
    let rest = trimmed.strip_prefix('=').ok_or(FormulaError::Syntax)?;
    let (expr_src, picture) = split_formula_switches(rest);
    let tokens = tokenize(expr_src, separators)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        nodes: 0,
    };
    let expr = parser.parse_comparison(0)?;
    if parser.peek().is_some() {
        return Err(FormulaError::Syntax);
    }
    let max_literal_decimals = collect_max_decimals(&expr);
    Ok(ParsedFormula {
        expr,
        picture,
        max_literal_decimals,
    })
}

/// Evaluates a parsed formula against `ctx` and formats the result using `separators`.
///
/// # Errors
///
/// Returns [`FormulaError`] on division by zero, undefined bookmarks, cycles, or overflow.
pub fn evaluate_parsed(
    parsed: &ParsedFormula,
    ctx: &mut dyn FormulaContext,
    separators: NumberSeparators,
) -> Result<FormulaResult, FormulaError> {
    let eval = eval_expr(&parsed.expr, ctx)?;
    match eval {
        EvalValue::Empty => Ok(FormulaResult {
            value: None,
            formatted: String::new(),
        }),
        EvalValue::Number(value) => {
            let formatted = match parsed.picture.as_deref() {
                Some(pic) => format_picture_inner(value, pic, separators)?,
                None => format_default(value, parsed.max_literal_decimals, separators)?,
            };
            Ok(FormulaResult {
                value: Some(value),
                formatted,
            })
        }
    }
}

/// Parses and evaluates a Word `= expr [\# picture]` instruction string in one step.
///
/// # Errors
///
/// Returns [`FormulaError`] on syntax errors, evaluation errors, or exceeded limits.
pub fn evaluate_formula(
    instruction: &str,
    ctx: &mut dyn FormulaContext,
    separators: NumberSeparators,
) -> Result<FormulaResult, FormulaError> {
    let parsed = parse_formula(instruction, separators)?;
    evaluate_parsed(&parsed, ctx, separators)
}

/// Parses an A1-style cell reference (e.g. `A1`, `AA12`) into a 0-based [`CellAddr`].
#[must_use]
pub fn parse_cell_addr(text: &str) -> Option<CellAddr> {
    let split = text.bytes().take_while(u8::is_ascii_alphabetic).count();
    if split == 0 || split == text.len() {
        return None;
    }
    let col_str = text.get(..split)?;
    let row_str = text.get(split..)?;
    let col = parse_col_index(col_str)?;
    let row = parse_row_index(row_str)?;
    Some(CellAddr { row, col })
}

fn parse_col_index(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let base = usize::try_from(ALPHABET_LETTERS).ok()?;
    let mut acc: usize = 0;
    for b in text.bytes() {
        let upper = b.to_ascii_uppercase();
        let digit = usize::from(upper.checked_sub(b'A')?) + 1;
        acc = acc.checked_mul(base)?.checked_add(digit)?;
        if acc > MAX_FORMULA_CELL_INDEX {
            return None;
        }
    }
    acc.checked_sub(1)
}

fn parse_row_index(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val: usize = text.parse().ok()?;
    if val == 0 || val > MAX_FORMULA_CELL_INDEX {
        return None;
    }
    Some(val - 1)
}

fn split_formula_switches(src: &str) -> (&str, Option<String>) {
    let mut in_double = false;
    let mut in_single = false;
    let mut expr_end = src.len();
    let mut switch_start = None;
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'"' && !in_single {
            in_double = !in_double;
        } else if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'\\' && !in_double && !in_single {
            expr_end = i;
            switch_start = Some(i);
            break;
        }
        i += 1;
    }
    let expr_part = src.get(..expr_end).unwrap_or(src).trim();
    let picture = switch_start.and_then(|start| extract_picture_switch(src.get(start..)?));
    (expr_part, picture)
}

fn extract_picture_switch(switches: &str) -> Option<String> {
    let mut rest = switches;
    while let Some(bs) = rest.find('\\') {
        let after_bs = rest.get(bs + 1..)?;
        let mut chars = after_bs.chars();
        let flag = chars.next()?;
        let after_flag = chars.as_str().trim_start();
        let (arg, tail) = read_switch_arg(after_flag);
        if flag == '#' {
            return Some(arg);
        }
        rest = tail;
    }
    None
}

fn read_switch_arg(s: &str) -> (String, &str) {
    if let Some(after_open) = s.strip_prefix('"') {
        let mut out = String::new();
        let mut escaped = false;
        for (idx, ch) in after_open.char_indices() {
            if escaped {
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                let tail = after_open.get(idx + 1..).unwrap_or_default();
                return (out, tail);
            } else {
                out.push(ch);
            }
        }
        (out, "")
    } else {
        let end = s
            .find(|c: char| c.is_whitespace() || c == '\\')
            .unwrap_or(s.len());
        let token = s.get(..end).unwrap_or(s);
        let tail = s.get(end..).unwrap_or_default();
        (token.to_owned(), tail)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LexToken {
    Number(ParsedLiteral, String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Percent,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LParen,
    RParen,
    ArgSep,
    Colon,
}

fn tokenize(src: &str, separators: NumberSeparators) -> Result<Vec<LexToken>, FormulaError> {
    let dec = separators.decimal();
    let arg_sep = if dec == ',' { ';' } else { ',' };
    let mut tokens = Vec::new();
    let mut chars = src.char_indices().peekable();

    while let Some(&(idx, ch)) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
        } else if ch.is_ascii_digit() || (ch == dec && peek_next_digit(src, idx + ch.len_utf8())) {
            tokens.push(scan_number(src, idx, dec, &mut chars)?);
        } else if ch.is_alphabetic() || ch == '_' {
            tokens.push(scan_ident(src, idx, &mut chars)?);
        } else {
            chars.next();
            tokens.push(scan_operator(ch, arg_sep, &mut chars)?);
        }
    }
    Ok(tokens)
}

fn scan_number(
    src: &str,
    start: usize,
    dec: char,
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
) -> Result<LexToken, FormulaError> {
    let mut end = start;
    let mut seen_dec = false;
    while let Some(&(j, c)) = chars.peek() {
        if c.is_ascii_digit() {
            end = j + c.len_utf8();
            chars.next();
        } else if c == dec && !seen_dec {
            seen_dec = true;
            end = j + c.len_utf8();
            chars.next();
        } else {
            break;
        }
    }
    let slice = src.get(start..end).ok_or(FormulaError::Syntax)?;
    let parsed = FormulaDecimal::parse_literal(slice, dec).ok_or(FormulaError::Overflow)?;
    Ok(LexToken::Number(parsed, slice.to_owned()))
}

fn scan_ident(
    src: &str,
    start: usize,
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
) -> Result<LexToken, FormulaError> {
    let mut end = start;
    while let Some(&(j, c)) = chars.peek() {
        if c.is_alphanumeric() || c == '_' {
            end = j + c.len_utf8();
            chars.next();
        } else {
            break;
        }
    }
    let ident = src.get(start..end).ok_or(FormulaError::Syntax)?;
    Ok(LexToken::Ident(ident.to_owned()))
}

fn scan_operator(
    ch: char,
    arg_sep: char,
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
) -> Result<LexToken, FormulaError> {
    if ch == arg_sep {
        return Ok(LexToken::ArgSep);
    }
    match ch {
        '+' => Ok(LexToken::Plus),
        '-' => Ok(LexToken::Minus),
        '*' => Ok(LexToken::Star),
        '/' => Ok(LexToken::Slash),
        '^' => Ok(LexToken::Caret),
        '%' => Ok(LexToken::Percent),
        '(' => Ok(LexToken::LParen),
        ')' => Ok(LexToken::RParen),
        ':' => Ok(LexToken::Colon),
        '=' => Ok(LexToken::Eq),
        '<' => match chars.peek().map(|&(_, c)| c) {
            Some('>') => {
                chars.next();
                Ok(LexToken::Ne)
            }
            Some('=') => {
                chars.next();
                Ok(LexToken::Le)
            }
            _ => Ok(LexToken::Lt),
        },
        '>' => match chars.peek().map(|&(_, c)| c) {
            Some('=') => {
                chars.next();
                Ok(LexToken::Ge)
            }
            _ => Ok(LexToken::Gt),
        },
        _ => Err(FormulaError::Syntax),
    }
}

fn peek_next_digit(src: &str, offset: usize) -> bool {
    src.get(offset..)
        .and_then(|s| s.chars().next())
        .is_some_and(|c| c.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnaryOp {
    Plus,
    Minus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Expr {
    Number(ParsedLiteral),
    Unary {
        op: UnaryOp,
        inner: Box<Expr>,
    },
    Percent(Box<Expr>),
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Ident(String),
    Direction(Direction),
    CellRange(CellRangeSpec),
    Call {
        name: String,
        args: Vec<Expr>,
    },
}

struct Parser<'a> {
    tokens: &'a [LexToken],
    pos: usize,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a LexToken> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&'a LexToken> {
        self.tokens.get(self.pos.checked_add(offset)?)
    }

    fn bump(&mut self) -> Option<&'a LexToken> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    fn alloc_node(&mut self) -> Result<(), FormulaError> {
        self.nodes += 1;
        if self.nodes > MAX_FORMULA_NODES {
            return Err(FormulaError::NodeLimit);
        }
        Ok(())
    }

    fn check_depth(depth: usize) -> Result<usize, FormulaError> {
        let next = depth + 1;
        if next > MAX_FORMULA_DEPTH {
            return Err(FormulaError::DepthLimit);
        }
        Ok(next)
    }

    fn parse_comparison(&mut self, depth: usize) -> Result<Expr, FormulaError> {
        let next = Self::check_depth(depth)?;
        let mut left = self.parse_additive(next)?;
        while let Some(op) = match self.peek() {
            Some(LexToken::Eq) => Some(BinaryOp::Eq),
            Some(LexToken::Ne) => Some(BinaryOp::Ne),
            Some(LexToken::Lt) => Some(BinaryOp::Lt),
            Some(LexToken::Le) => Some(BinaryOp::Le),
            Some(LexToken::Gt) => Some(BinaryOp::Gt),
            Some(LexToken::Ge) => Some(BinaryOp::Ge),
            _ => None,
        } {
            self.bump();
            self.alloc_node()?;
            let right = self.parse_additive(next)?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_additive(&mut self, depth: usize) -> Result<Expr, FormulaError> {
        let next = Self::check_depth(depth)?;
        let mut left = self.parse_multiplicative(next)?;
        while let Some(op) = match self.peek() {
            Some(LexToken::Plus) => Some(BinaryOp::Add),
            Some(LexToken::Minus) => Some(BinaryOp::Sub),
            _ => None,
        } {
            self.bump();
            self.alloc_node()?;
            let right = self.parse_multiplicative(next)?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self, depth: usize) -> Result<Expr, FormulaError> {
        let next = Self::check_depth(depth)?;
        let mut left = self.parse_power(next)?;
        while let Some(op) = match self.peek() {
            Some(LexToken::Star) => Some(BinaryOp::Mul),
            Some(LexToken::Slash) => Some(BinaryOp::Div),
            _ => None,
        } {
            self.bump();
            self.alloc_node()?;
            let right = self.parse_power(next)?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    /// Unary binds tighter than `^` so `=-2^2` evaluates to `(-2)^2 = 4` (verified on Word).
    fn parse_power(&mut self, depth: usize) -> Result<Expr, FormulaError> {
        let next = Self::check_depth(depth)?;
        let base = self.parse_unary(next)?;
        if matches!(self.peek(), Some(LexToken::Caret)) {
            self.bump();
            self.alloc_node()?;
            let exp = self.parse_power(next)?;
            return Ok(Expr::Binary {
                op: BinaryOp::Pow,
                left: Box::new(base),
                right: Box::new(exp),
            });
        }
        Ok(base)
    }

    fn parse_unary(&mut self, depth: usize) -> Result<Expr, FormulaError> {
        let next = Self::check_depth(depth)?;
        match self.peek() {
            Some(LexToken::Plus) => {
                self.bump();
                self.alloc_node()?;
                let inner = self.parse_unary(next)?;
                Ok(Expr::Unary {
                    op: UnaryOp::Plus,
                    inner: Box::new(inner),
                })
            }
            Some(LexToken::Minus) => {
                self.bump();
                self.alloc_node()?;
                let inner = self.parse_unary(next)?;
                Ok(Expr::Unary {
                    op: UnaryOp::Minus,
                    inner: Box::new(inner),
                })
            }
            _ => self.parse_postfix(next),
        }
    }

    fn parse_postfix(&mut self, depth: usize) -> Result<Expr, FormulaError> {
        let mut expr = self.parse_primary(depth)?;
        while matches!(self.peek(), Some(LexToken::Percent)) {
            self.bump();
            self.alloc_node()?;
            expr = Expr::Percent(Box::new(expr));
        }
        Ok(expr)
    }

    fn parse_primary(&mut self, depth: usize) -> Result<Expr, FormulaError> {
        let next = Self::check_depth(depth)?;
        if let Some(range) = self.try_parse_range()? {
            return Ok(range);
        }
        match self.bump() {
            Some(LexToken::Number(lit, _)) => {
                self.alloc_node()?;
                Ok(Expr::Number(*lit))
            }
            Some(LexToken::LParen) => {
                let inner = self.parse_comparison(next)?;
                if !matches!(self.bump(), Some(LexToken::RParen)) {
                    return Err(FormulaError::Syntax);
                }
                Ok(inner)
            }
            Some(LexToken::Ident(name)) => {
                let name = name.clone();
                if matches!(self.peek(), Some(LexToken::LParen)) {
                    let args = self.parse_call_args(next)?;
                    return Ok(Expr::Call {
                        name: name.to_ascii_uppercase(),
                        args,
                    });
                }
                self.alloc_node()?;
                Ok(parse_direction(&name).map_or(Expr::Ident(name), Expr::Direction))
            }
            _ => Err(FormulaError::Syntax),
        }
    }

    fn parse_call_args(&mut self, depth: usize) -> Result<Vec<Expr>, FormulaError> {
        self.bump();
        self.alloc_node()?;
        let mut args = Vec::new();
        if !matches!(self.peek(), Some(LexToken::RParen)) {
            loop {
                args.push(self.parse_comparison(depth)?);
                if matches!(self.peek(), Some(LexToken::ArgSep)) {
                    self.bump();
                } else {
                    break;
                }
            }
        }
        if !matches!(self.bump(), Some(LexToken::RParen)) {
            return Err(FormulaError::Syntax);
        }
        Ok(args)
    }

    fn try_parse_range(&mut self) -> Result<Option<Expr>, FormulaError> {
        if !matches!(self.peek_at(1), Some(LexToken::Colon)) {
            return Ok(None);
        }
        match (self.peek(), self.peek_at(2)) {
            (Some(LexToken::Ident(lhs)), Some(LexToken::Ident(rhs))) => {
                let range = if let (Some(a), Some(b)) = (parse_cell_addr(lhs), parse_cell_addr(rhs))
                {
                    CellRangeSpec::Rect {
                        start: CellAddr {
                            row: a.row.min(b.row),
                            col: a.col.min(b.col),
                        },
                        end: CellAddr {
                            row: a.row.max(b.row),
                            col: a.col.max(b.col),
                        },
                    }
                } else if let (Some(c1), Some(c2)) = (parse_col_index(lhs), parse_col_index(rhs)) {
                    CellRangeSpec::Cols {
                        start: c1.min(c2),
                        end: c1.max(c2),
                    }
                } else {
                    return Err(FormulaError::InvalidReference);
                };
                self.pos += 2 + 1;
                self.alloc_node()?;
                Ok(Some(Expr::CellRange(range)))
            }
            (Some(LexToken::Number(_, lhs)), Some(LexToken::Number(_, rhs))) => {
                let r1 = parse_row_index(lhs).ok_or(FormulaError::InvalidReference)?;
                let r2 = parse_row_index(rhs).ok_or(FormulaError::InvalidReference)?;
                self.pos += 2 + 1;
                self.alloc_node()?;
                Ok(Some(Expr::CellRange(CellRangeSpec::Rows {
                    start: r1.min(r2),
                    end: r1.max(r2),
                })))
            }
            _ => Err(FormulaError::InvalidReference),
        }
    }
}

fn parse_direction(name: &str) -> Option<Direction> {
    if name.eq_ignore_ascii_case("ABOVE") {
        Some(Direction::Above)
    } else if name.eq_ignore_ascii_case("BELOW") {
        Some(Direction::Below)
    } else if name.eq_ignore_ascii_case("LEFT") {
        Some(Direction::Left)
    } else if name.eq_ignore_ascii_case("RIGHT") {
        Some(Direction::Right)
    } else {
        None
    }
}

fn collect_max_decimals(expr: &Expr) -> u32 {
    match expr {
        Expr::Number(lit) => lit.fractional_digits,
        Expr::Unary { inner, .. } | Expr::Percent(inner) => collect_max_decimals(inner),
        Expr::Binary { left, right, .. } => {
            collect_max_decimals(left).max(collect_max_decimals(right))
        }
        Expr::Call { args, .. } => args
            .iter()
            .map(collect_max_decimals)
            .max()
            .unwrap_or_default(),
        Expr::Ident(_) | Expr::Direction(_) | Expr::CellRange(_) => 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvalValue {
    Number(FormulaDecimal),
    Empty,
}

impl EvalValue {
    fn as_number(self) -> FormulaDecimal {
        match self {
            Self::Number(v) => v,
            Self::Empty => FormulaDecimal::ZERO,
        }
    }
}

fn eval_expr(expr: &Expr, ctx: &mut dyn FormulaContext) -> Result<EvalValue, FormulaError> {
    match expr {
        Expr::Number(lit) => Ok(EvalValue::Number(lit.value)),
        Expr::Unary { op, inner } => {
            let val = eval_expr(inner, ctx)?.as_number();
            match op {
                UnaryOp::Plus => Ok(EvalValue::Number(val)),
                UnaryOp::Minus => Ok(EvalValue::Number(val.checked_neg()?)),
            }
        }
        Expr::Percent(inner) => {
            let val = eval_expr(inner, ctx)?.as_number();
            Ok(EvalValue::Number(val.div_percent()?))
        }
        Expr::Binary { op, left, right } => {
            let l = eval_expr(left, ctx)?.as_number();
            let r = eval_expr(right, ctx)?.as_number();
            let res = match op {
                BinaryOp::Add => l.checked_add(r)?,
                BinaryOp::Sub => l.checked_sub(r)?,
                BinaryOp::Mul => l.checked_mul(r)?,
                BinaryOp::Div => l.checked_div(r)?,
                BinaryOp::Pow => l.checked_pow(r)?,
                BinaryOp::Eq => bool_dec(l == r),
                BinaryOp::Ne => bool_dec(l != r),
                BinaryOp::Lt => bool_dec(l < r),
                BinaryOp::Le => bool_dec(l <= r),
                BinaryOp::Gt => bool_dec(l > r),
                BinaryOp::Ge => bool_dec(l >= r),
            };
            Ok(EvalValue::Number(res))
        }
        Expr::Ident(name) => eval_ident(name, ctx).map(EvalValue::Number),
        Expr::Direction(_) | Expr::CellRange(_) => Err(FormulaError::Syntax),
        Expr::Call { name, args } => eval_call(name, args, ctx),
    }
}

fn eval_ident(name: &str, ctx: &mut dyn FormulaContext) -> Result<FormulaDecimal, FormulaError> {
    if name.eq_ignore_ascii_case("TRUE") {
        return Ok(FormulaDecimal::ONE);
    }
    if name.eq_ignore_ascii_case("FALSE") {
        return Ok(FormulaDecimal::ZERO);
    }
    if ctx.in_table()
        && let Some(addr) = parse_cell_addr(name)
    {
        return Ok(ctx.cell_value(addr)?.unwrap_or(FormulaDecimal::ZERO));
    }
    if let Some(val) = ctx.bookmark(name) {
        return Ok(val);
    }
    Err(FormulaError::UndefinedBookmark(name.to_ascii_uppercase()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AggregateKind {
    Sum,
    Average,
    Count,
    Min,
    Max,
    Product,
}

impl AggregateKind {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "SUM" => Some(Self::Sum),
            "AVERAGE" => Some(Self::Average),
            "COUNT" => Some(Self::Count),
            "MIN" => Some(Self::Min),
            "MAX" => Some(Self::Max),
            "PRODUCT" => Some(Self::Product),
            _ => None,
        }
    }
}

fn eval_call(
    name: &str,
    args: &[Expr],
    ctx: &mut dyn FormulaContext,
) -> Result<EvalValue, FormulaError> {
    if let Some(kind) = AggregateKind::from_name(name) {
        return eval_aggregate(kind, args, ctx);
    }
    match name {
        "ABS" => {
            let arg = single_arg(args)?;
            let val = eval_expr(arg, ctx)?.as_number();
            Ok(EvalValue::Number(val.checked_abs()?))
        }
        "INT" => {
            let arg = single_arg(args)?;
            let val = eval_expr(arg, ctx)?.as_number();
            Ok(EvalValue::Number(val.trunc()))
        }
        "SIGN" => {
            let arg = single_arg(args)?;
            let val = eval_expr(arg, ctx)?.as_number();
            Ok(EvalValue::Number(val.signum()))
        }
        "ROUND" => {
            let (first, second) = two_args(args)?;
            let val = eval_expr(first, ctx)?.as_number();
            let places_dec = eval_expr(second, ctx)?.as_number();
            let places =
                i32::try_from(places_dec.trunc_i128()).map_err(|_| FormulaError::Overflow)?;
            Ok(EvalValue::Number(val.round_places(places)?))
        }
        "MOD" => {
            let (first, second) = two_args(args)?;
            let a = eval_expr(first, ctx)?.as_number();
            let b = eval_expr(second, ctx)?.as_number();
            Ok(EvalValue::Number(a.checked_rem(b)?))
        }
        "IF" => {
            let (cond, then_expr, else_expr) = three_args(args)?;
            let cond_val = eval_expr(cond, ctx)?.as_number();
            if cond_val.is_zero() {
                eval_expr(else_expr, ctx)
            } else {
                eval_expr(then_expr, ctx)
            }
        }
        "AND" => {
            if args.is_empty() {
                return Err(FormulaError::InvalidArguments);
            }
            for arg in args {
                if eval_expr(arg, ctx)?.as_number().is_zero() {
                    return Ok(EvalValue::Number(FormulaDecimal::ZERO));
                }
            }
            Ok(EvalValue::Number(FormulaDecimal::ONE))
        }
        "OR" => {
            if args.is_empty() {
                return Err(FormulaError::InvalidArguments);
            }
            for arg in args {
                if !eval_expr(arg, ctx)?.as_number().is_zero() {
                    return Ok(EvalValue::Number(FormulaDecimal::ONE));
                }
            }
            Ok(EvalValue::Number(FormulaDecimal::ZERO))
        }
        "NOT" => {
            let arg = single_arg(args)?;
            let val = eval_expr(arg, ctx)?.as_number();
            Ok(EvalValue::Number(bool_dec(val.is_zero())))
        }
        "DEFINED" => {
            let arg = single_arg(args)?;
            let defined = match arg {
                Expr::Ident(bm) => ctx.bookmark(bm).is_some(),
                _ => eval_expr(arg, ctx).is_ok(),
            };
            Ok(EvalValue::Number(bool_dec(defined)))
        }
        "TRUE" if args.is_empty() => Ok(EvalValue::Number(FormulaDecimal::ONE)),
        "FALSE" if args.is_empty() => Ok(EvalValue::Number(FormulaDecimal::ZERO)),
        _ => Err(FormulaError::InvalidArguments),
    }
}

fn collect_aggregate_values(
    args: &[Expr],
    ctx: &mut dyn FormulaContext,
) -> Result<Vec<FormulaDecimal>, FormulaError> {
    let mut values = Vec::new();
    for arg in args {
        match arg {
            Expr::Direction(dir) => values.extend(ctx.direction_values(*dir)?),
            Expr::CellRange(range) => values.extend(ctx.range_values(*range)?),
            Expr::Ident(ident) if ctx.in_table() && parse_cell_addr(ident).is_some() => {
                if let Some(addr) = parse_cell_addr(ident)
                    && let Some(val) = ctx.cell_value(addr)?
                {
                    values.push(val);
                }
            }
            other => values.push(eval_expr(other, ctx)?.as_number()),
        }
    }
    Ok(values)
}

fn eval_aggregate(
    kind: AggregateKind,
    args: &[Expr],
    ctx: &mut dyn FormulaContext,
) -> Result<EvalValue, FormulaError> {
    let values = collect_aggregate_values(args, ctx)?;
    match kind {
        AggregateKind::Sum => {
            let mut acc = FormulaDecimal::ZERO;
            for v in values {
                acc = acc.checked_add(v)?;
            }
            Ok(EvalValue::Number(acc))
        }
        AggregateKind::Average => {
            if values.is_empty() {
                return Ok(EvalValue::Empty);
            }
            let mut acc = FormulaDecimal::ZERO;
            for &v in &values {
                acc = acc.checked_add(v)?;
            }
            let count = i64::try_from(values.len()).map_err(|_| FormulaError::Overflow)?;
            Ok(EvalValue::Number(
                acc.checked_div(FormulaDecimal::from_i64(count))?,
            ))
        }
        AggregateKind::Count => {
            let count = i64::try_from(values.len()).map_err(|_| FormulaError::Overflow)?;
            Ok(EvalValue::Number(FormulaDecimal::from_i64(count)))
        }
        AggregateKind::Min => Ok(EvalValue::Number(
            values.into_iter().min().unwrap_or(FormulaDecimal::ZERO),
        )),
        AggregateKind::Max => Ok(EvalValue::Number(
            values.into_iter().max().unwrap_or(FormulaDecimal::ZERO),
        )),
        AggregateKind::Product => {
            if values.is_empty() {
                return Ok(EvalValue::Number(FormulaDecimal::ZERO));
            }
            let mut acc = FormulaDecimal::ONE;
            for v in values {
                acc = acc.checked_mul(v)?;
            }
            Ok(EvalValue::Number(acc))
        }
    }
}

fn single_arg(args: &[Expr]) -> Result<&Expr, FormulaError> {
    match args {
        [a] => Ok(a),
        _ => Err(FormulaError::InvalidArguments),
    }
}

fn two_args(args: &[Expr]) -> Result<(&Expr, &Expr), FormulaError> {
    match args {
        [a, b] => Ok((a, b)),
        _ => Err(FormulaError::InvalidArguments),
    }
}

fn three_args(args: &[Expr]) -> Result<(&Expr, &Expr, &Expr), FormulaError> {
    match args {
        [a, b, c] => Ok((a, b, c)),
        _ => Err(FormulaError::InvalidArguments),
    }
}

const fn bool_dec(value: bool) -> FormulaDecimal {
    if value {
        FormulaDecimal::ONE
    } else {
        FormulaDecimal::ZERO
    }
}
