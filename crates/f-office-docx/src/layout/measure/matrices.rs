//! The matrices of equations (`m:m`): once every cell of a matrix is measured, its cells stand
//! in columns, each as wide as its widest cell, and its rows stand one under another.

use std::ops::Range;

use f_office_units::Length;

use super::gap_minimums::{boxed, exact_box, lift_row, move_part_exactly};
use super::structures::{close_italic_box, last_italic_correction};
use crate::body::{
    CellJustification, ColumnSpacing, GridKind, MatrixBase, MatrixMark, MatrixSettings,
};
use crate::grid::{Device, RowInk};
use crate::lines::{Piece, advance};
use crate::params;
use crate::props::{MathStyle, RunProps};
use crate::text::{FaceIndex, Shaper};

/// A matrix whose end is still to come: its settings, the face of its marks, which gives its
/// size and its font's line, the style of its part, the `MathLeading` of its font at the size
/// of its rows' line and at the size of its equation, its cells so far, and the row and the
/// column of the next cell.
pub(in crate::layout) struct OpenMatrix {
    settings: MatrixSettings,
    face: Option<FaceIndex>,
    style: MathStyle,
    leading: Option<Length>,
    equation_leading: Option<Length>,
    cells: Vec<Cell>,
    row: usize,
    column: usize,
    room: Option<ColumnRoom>,
}

/// The room of the text column for the lines of a paragraph: its width, and the indents of the
/// lines at its left and right, over which an equation array that fills the column goes on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct ColumnRoom {
    pub(in crate::layout) width: Length,
    pub(in crate::layout) left: Length,
    pub(in crate::layout) right: Length,
}

/// A cell of a matrix: its row, its place in the row, and the index of the shift before its
/// first piece among a paragraph's pieces.
struct Cell {
    row: usize,
    place: CellPlace,
    at: usize,
}

/// Where a cell of a matrix stands in its row.
#[derive(Clone, Copy)]
enum CellPlace {
    /// In a column of the matrix, by the column's justification.
    Column(usize, CellJustification),
    /// In the middle of the first pair of columns of an aligned equation array, as a row without
    /// an alignment point.
    FirstPair,
    /// After the columns, as the equation number of the row.
    Number,
}

/// Places a mark of a matrix in a paragraph's `pieces`, with the properties `props` of its run.
/// Each cell starts with a shift, which the matrix's end sets.
pub(in crate::layout) fn mark(
    (shaper, device): (&mut Shaper, Device),
    (open, pieces): (&mut Vec<OpenMatrix>, &mut Vec<Piece>),
    mark: MatrixMark,
    (props, room): (&RunProps, Option<ColumnRoom>),
) {
    match mark {
        MatrixMark::Start(settings) => {
            close_italic_box(shaper, pieces);
            let face = shaper.face(props, true);
            let style = props
                .math_script
                .map_or(MathStyle::Text, crate::props::MathScript::style);
            let equation_leading = shaper.equation_leading(props);
            let leading = if in_smaller_part(style) {
                face.and_then(|face| shaper.own_size_leading(face))
            } else {
                equation_leading
            };
            open.push(OpenMatrix {
                settings,
                face,
                style,
                leading,
                equation_leading,
                cells: Vec::new(),
                row: 0,
                column: 0,
                room,
            });
        }
        MatrixMark::Row => {
            if let Some(matrix) = open.last_mut() {
                matrix.row += 1;
                matrix.column = 0;
            }
        }
        MatrixMark::Cell(justification) => {
            if let Some(matrix) = open.last_mut() {
                matrix.start_column(shaper, justification, pieces);
            }
        }
        MatrixMark::HiddenSign(sign) => {
            pieces.extend(
                open.last()
                    .and_then(|matrix| matrix.hidden_sign(shaper, sign)),
            );
        }
        MatrixMark::Number => {
            if let Some(matrix) = open.last_mut() {
                matrix.start_cell(CellPlace::Number, pieces);
                pieces.extend(matrix.hidden_sign(shaper, crate::math::NUMBER_SIGN));
            }
        }
        MatrixMark::End => {
            if let Some(matrix) = open.pop() {
                end((shaper, device), pieces, &matrix);
                pieces.extend(line_strut(shaper, &matrix));
            }
        }
    }
}

impl OpenMatrix {
    /// The room of the text column that the matrix fills, if it does.
    fn array_room(&self) -> Option<ColumnRoom> {
        self.room.filter(|_| self.settings.fills_column)
    }

    /// The sign `ch` between two cells of a row, which is not drawn, but makes its row as high as
    /// itself.
    fn hidden_sign(&self, shaper: &mut Shaper, ch: char) -> Option<Piece> {
        let glyph = self.face.and_then(|face| shaper.hidden_glyph(face, ch));
        glyph.map(Piece::Glyph)
    }

    /// Starts the next cell in a column of the current row by `justification`, after `pieces`.
    fn start_column(
        &mut self,
        shaper: &mut Shaper,
        justification: CellJustification,
        pieces: &mut Vec<Piece>,
    ) {
        let aligned = self.settings.aligned;
        let place = if aligned && justification == CellJustification::Center {
            CellPlace::FirstPair
        } else {
            CellPlace::Column(self.column, justification)
        };
        self.column += 1;
        self.start_cell(place, pieces);
        if aligned && self.column > 1 {
            pieces.extend(self.hidden_sign(shaper, '&'));
        }
    }

    /// Starts the next cell of the current row at `place`, after `pieces`.
    fn start_cell(&mut self, place: CellPlace, pieces: &mut Vec<Piece>) {
        self.cells.push(Cell {
            row: self.row,
            place,
            at: pieces.len(),
        });
        pieces.push(Piece::Shift(Length::ZERO));
    }
}

/// The strut that gives the line of `matrix` the room of the equation's font, as its text does
/// beside a matrix. A matrix in a raised, lowered or smaller part of a line has none.
fn line_strut(shaper: &Shaper, matrix: &OpenMatrix) -> Option<Piece> {
    let index = matrix.face?;
    let face = shaper.faces().get(index)?;
    let on_line = face.rise == Length::ZERO && !in_smaller_part(matrix.style);
    on_line.then_some(Piece::Strut(index))
}

/// Whether a part of `style` is drawn smaller than its equation: a script, or a part of a
/// fraction inside a line.
const fn in_smaller_part(style: MathStyle) -> bool {
    matches!(style, MathStyle::Script | MathStyle::ScriptScript)
}

/// The line of the rows of `matrix`, of size `size`, whose font gives the line `line`: in a
/// smaller part, an equation array's rows take the share of their size that the part's style
/// gives, and the rows of a matrix, or of an array elsewhere, take `line`.
fn rows_line(matrix: &OpenMatrix, size: Length, line: Length) -> Length {
    match (matrix.style, matrix.settings.kind) {
        (MathStyle::Script, GridKind::EquationArray) => at(size, params::MATH_ARRAY_SCRIPT_PITCH),
        (MathStyle::ScriptScript, GridKind::EquationArray) => {
            at(size, params::MATH_ARRAY_SCRIPT_SCRIPT_PITCH)
        }
        _ => line,
    }
}

/// Places the cells of the matrix `matrix`, which are the last of `pieces`, and ends the matrix
/// after its widest row. A centered matrix in a raised or lowered part, such as a numerator,
/// stands on the axis above that part's baseline. In a smaller part its rows' line and the gap
/// that their ink keeps are those of the rows' own size. The ink of a row that sets the rows'
/// distance and the matrix's place lies where the device takes it ([`Device::matrix_row_ink`]).
/// Each row takes the room of its ink on the line, with the `MathLeading` at the equation's
/// size above it.
fn end((shaper, device): (&mut Shaper, Device), pieces: &mut Vec<Piece>, matrix: &OpenMatrix) {
    let Some(face) = matrix.face.and_then(|face| shaper.faces().get(face)) else {
        return;
    };
    let line = if in_smaller_part(matrix.style) {
        face.own_size_line_height()
    } else {
        face.line_height()
    };
    let (size, base) = (face.size, device.shift_dots(face.rise));
    let line = rows_line(matrix, size, line);
    let gap =
        face.scale(i64::from(face.metrics.typo_line_gap)) + matrix.leading.unwrap_or(Length::ZERO);
    let ranges: Vec<Range<usize>> = matrix
        .cells
        .iter()
        .enumerate()
        .map(|(k, cell)| {
            let next = matrix.cells.get(k + 1).map_or(pieces.len(), |next| next.at);
            cell.at + 1..next
        })
        .collect();
    place_columns(shaper, pieces, (matrix, &ranges), size);
    let rows = row_ranges(&matrix.cells, &ranges);
    let inks: Vec<Option<(Length, Length)>> = rows
        .iter()
        .map(|range| {
            let row = pieces.get(range.clone()).unwrap_or(&[]);
            match device.matrix_row_ink() {
                RowInk::Drawn => boxed(shaper, &device, row),
                RowInk::Exact => exact_box(shaper, row),
            }
        })
        .collect();
    let (settings, spacing) = (shaper.settings(), matrix.settings.rows);
    let baselines = baselines(|need| settings.row_pitch(spacing, line, need), gap, &inks);
    let by = match matrix.settings.base {
        MatrixBase::Top => Length::ZERO,
        MatrixBase::Bottom => -baselines.last().copied().unwrap_or(Length::ZERO),
        MatrixBase::Center => base + centered(size, &baselines, &inks),
    };
    for (range, baseline) in rows.into_iter().zip(baselines) {
        if let Some(row) = pieces.get_mut(range) {
            let leading = matrix.equation_leading.unwrap_or(Length::ZERO);
            let exact = by + baseline;
            lift_row((shaper, device), row, exact, leading);
            // A row measured at the exact places of its glyphs takes the room of its ink there
            // on the line too: its rest from the nearest dot joins its glyphs' shift rests.
            if device.matrix_row_ink() == RowInk::Exact {
                let rest = exact - device.snap(exact);
                move_part_exactly(shaper, row, (Length::ZERO, rest, Length::ZERO));
            }
        }
    }
}

/// Sets the shift before each cell of `matrix`, whose pieces lie in `ranges`, so that the cell
/// stands in its column by its justification, and ends the matrix where the widest cell of its
/// last column ends, which leaves out the room of a wider last column after its cells. A
/// cell is as wide as its advances and the italic correction of its last glyph, and a column
/// as its widest cell, at least the matrix's least width; the columns stand the gap of the
/// rule of their spacing apart, an em of the matrix's `size` by default.
fn place_columns(
    shaper: &Shaper,
    pieces: &mut Vec<Piece>,
    (matrix, ranges): (&OpenMatrix, &[Range<usize>]),
    size: Length,
) {
    for range in ranges {
        if let Some(cell) = pieces.get_mut(range.clone()) {
            close_italic_box(shaper, cell);
        }
    }
    let advances: Vec<Length> = ranges
        .iter()
        .map(|range| sum(pieces.get(range.clone()).unwrap_or(&[])))
        .collect();
    let widths: Vec<Length> = ranges
        .iter()
        .zip(&advances)
        .map(|(range, advance)| {
            *advance + last_italic_correction(shaper, pieces.get(range.clone()).unwrap_or(&[]))
        })
        .collect();
    let columns = Columns::of(matrix, &widths, size);
    let room = matrix.array_room();
    let mut end = Length::ZERO;
    // an array that fills the column starts at its edge, not at the indent of the line.
    let mut pen = room.map_or(Length::ZERO, |room| room.left);
    for ((cell, width), advance) in matrix.cells.iter().zip(&widths).zip(&advances) {
        let Some((place, last)) = columns.place(cell.place, *width) else {
            continue;
        };
        if let Some(piece) = pieces.get_mut(cell.at) {
            *piece = Piece::Shift(place - pen);
        }
        pen = place + *advance;
        if last {
            end = end.max(place + *width);
        }
    }
    if let Some(room) = room {
        end = end.max(room.width) - room.right;
    }
    pieces.push(Piece::Shift(end - pen));
}

/// The columns of a matrix: the start and the width of each, and the start of the equation
/// numbers after them.
struct Columns {
    starts: Vec<Length>,
    widths: Vec<Length>,
    numbers: Length,
    /// The start and the width of the room in which the rows of [`CellPlace::FirstPair`] stand.
    first_pair: (Length, Length),
}

impl Columns {
    /// The columns of `matrix`, whose cells are `widths` wide, at its `size`: spread over the
    /// text column when the matrix fills it, with the equation numbers after them.
    fn of(matrix: &OpenMatrix, widths: &[Length], size: Length) -> Self {
        let (mut starts, columns) = columns(matrix, widths, size);
        // the first pair of columns stands in the middle of a wider row without an alignment
        // point.
        let pair: Length = columns.iter().take(2).copied().sum();
        let row = widest_first_pair(matrix, widths);
        let wider = row.map_or(Length::ZERO, |row| (row - pair).max(Length::ZERO));
        let lead = wider.div_toward_zero(2);
        for (index, start) in starts.iter_mut().enumerate() {
            *start += if index < 2 { lead } else { wider };
        }
        let numbers = (matrix.cells.iter().zip(widths))
            .filter(|(cell, _)| matches!(cell.place, CellPlace::Number))
            .map(|(_, width)| *width)
            .max();
        let numbers = match (matrix.array_room(), starts.last(), columns.last()) {
            (Some(room), ..) => {
                let room = (room.width, wider, numbers);
                spread_columns(&mut starts, &columns, room)
            }
            (None, Some(&start), Some(&width)) => start + width + (wider - lead),
            _ => Length::ZERO,
        };
        let first = starts.first().map_or(Length::ZERO, |start| *start - lead);
        Self {
            starts,
            widths: columns,
            numbers,
            first_pair: (first, row.unwrap_or(Length::ZERO)),
        }
    }

    /// Where a cell `width` wide starts at its `place`, and whether nothing of its row can come
    /// after it.
    fn place(&self, place: CellPlace, width: Length) -> Option<(Length, bool)> {
        let (index, justification) = match place {
            CellPlace::Column(index, justification) => (index, justification),
            CellPlace::FirstPair => {
                let (start, room) = self.first_pair;
                let start = start + (room - width).div_toward_zero(2);
                return Some((start, self.widths.len() <= 2));
            }
            CellPlace::Number => return Some((self.numbers, true)),
        };
        let (start, column) = (*self.starts.get(index)?, *self.widths.get(index)?);
        let start = match justification {
            CellJustification::Left => start,
            CellJustification::Center => start + (column - width).div_toward_zero(2),
            CellJustification::Right => start + column - width,
        };
        Some((start, index + 1 == self.widths.len()))
    }
}

/// The width of the widest row of an aligned equation array in its first pair of columns, or none
/// when each row has an alignment point.
fn widest_first_pair(matrix: &OpenMatrix, widths: &[Length]) -> Option<Length> {
    let mut rows: Vec<Length> = Vec::new();
    let mut unaligned = false;
    for (cell, width) in matrix.cells.iter().zip(widths) {
        if rows.len() <= cell.row {
            rows.resize(cell.row + 1, Length::ZERO);
        }
        unaligned |= matches!(cell.place, CellPlace::FirstPair);
        if matches!(
            cell.place,
            CellPlace::FirstPair | CellPlace::Column(0 | 1, _)
        ) && let Some(row) = rows.get_mut(cell.row)
        {
            *row += *width;
        }
    }
    rows.into_iter().max().filter(|_| unaligned)
}

/// Spreads the columns of an equation array, of the widths `columns` and `wider` more
/// room beside the first pair, over the `width` of the text column, and gives where its equation numbers, `numbers` wide, start. The free room goes
/// in equal gaps before, between and after the aligned pairs of columns. The numbers end at the
/// right edge, in the last gap when they take at most half of it. Else the pairs spread over
/// the room left of the numbers. Numbers without a width (`Some` zero) are one more pair.
fn spread_columns(
    starts: &mut [Length],
    columns: &[Length],
    (width, wider, numbers): (Length, Length, Option<Length>),
) -> Length {
    let used = columns.iter().copied().sum::<Length>() + wider;
    let pairs = columns.len().div_ceil(2) + usize::from(numbers == Some(Length::ZERO));
    let gaps = i64::try_from(pairs + 1).unwrap_or(i64::MAX);
    let numbers = numbers.unwrap_or(Length::ZERO);
    let gap_in = |room: Length| (room - used).max(Length::ZERO).div_toward_zero(gaps);
    let mut gap = gap_in(width);
    if numbers * 2 > gap {
        gap = gap_in(width - numbers);
    }
    let mut before = Length::ZERO;
    for (index, start) in starts.iter_mut().enumerate() {
        if index % 2 == 0 {
            before += gap;
        }
        *start += before;
    }
    (width - numbers).max(used + before)
}

/// The start and the width of each column of `matrix`, whose cells are `widths` wide, at its
/// `size`.
fn columns(matrix: &OpenMatrix, widths: &[Length], size: Length) -> (Vec<Length>, Vec<Length>) {
    let mut columns: Vec<Length> = Vec::new();
    for (cell, width) in matrix.cells.iter().zip(widths) {
        let CellPlace::Column(index, _) = cell.place else {
            continue;
        };
        if columns.len() <= index {
            columns.resize(index + 1, matrix.settings.column_width);
        }
        if let Some(column) = columns.get_mut(index) {
            *column = (*column).max(*width);
        }
    }
    let gap = if matrix.settings.aligned {
        Length::ZERO
    } else {
        column_gap(matrix.settings.columns, size)
    };
    let mut starts = Vec::with_capacity(columns.len());
    let mut x = Length::ZERO;
    for width in &columns {
        starts.push(x);
        x += *width + gap;
    }
    (starts, columns)
}

/// The gap between two columns of a matrix whose size is `em`, by the rule of its columns'
/// spacing: the rule of the rows' spacing with the em in place of the line.
fn column_gap(spacing: ColumnSpacing, em: Length) -> Length {
    match spacing {
        ColumnSpacing::Single => em,
        ColumnSpacing::OneAndAHalf => {
            let (times, parts) = params::MATH_MATRIX_ONE_AND_A_HALF;
            (em * times).div_round(parts)
        }
        ColumnSpacing::Double => em * 2,
        ColumnSpacing::Exactly(gap) => gap,
        ColumnSpacing::HalfEms(halves) => (em * halves).div_round(2),
    }
}

/// The sum of the advances of `pieces`.
fn sum(pieces: &[Piece]) -> Length {
    pieces.iter().map(advance).sum()
}

/// `size` times the share `(units, em)`, to the nearest half-EMU.
fn at(size: Length, (units, em): (i64, i64)) -> Length {
    (size * units).div_round(em)
}

/// The range of the pieces of each row of a matrix, from the shift before its first cell to the
/// end of its last cell, given the cells and the range of each cell's pieces.
fn row_ranges(cells: &[Cell], ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut rows: Vec<Range<usize>> = Vec::new();
    for (cell, range) in cells.iter().zip(ranges) {
        match rows.get_mut(cell.row) {
            Some(row) => row.end = range.end,
            None => rows.push(cell.at..range.end),
        }
    }
    rows
}

/// The baseline of each row of a matrix above the first row's: each row stands under the row
/// before it by `pitch` of what their ink needs, the ink below the upper row's baseline, the ink
/// above the lower row's baseline and the gap `gap` between them, or of nothing when one of the
/// two rows has no ink.
fn baselines(
    pitch: impl Fn(Length) -> Length,
    gap: Length,
    inks: &[Option<(Length, Length)>],
) -> Vec<Length> {
    let mut baseline = Length::ZERO;
    let mut out = Vec::with_capacity(inks.len());
    for (k, row) in inks.iter().enumerate() {
        if k > 0 {
            let above = inks.get(k - 1).copied().flatten();
            let need = match (above, *row) {
                (Some((low, _)), Some((_, high))) => high - low + gap,
                _ => Length::ZERO,
            };
            baseline -= pitch(need);
        }
        out.push(baseline);
    }
    out
}

/// How far a matrix whose rows have the baselines `baselines` moves so that the middle of its
/// ink lies on the math axis at its `size`; with no ink, the middle of its first and last
/// baselines.
fn centered(size: Length, baselines: &[Length], inks: &[Option<(Length, Length)>]) -> Length {
    let drawn = baselines
        .iter()
        .zip(inks)
        .filter_map(|(baseline, row)| row.map(|(low, high)| (*baseline + low, *baseline + high)))
        .reduce(|(low, high), (l, h)| (low.min(l), high.max(h)));
    let (low, high) = drawn.unwrap_or_else(|| {
        let last = baselines.last().copied().unwrap_or(Length::ZERO);
        (last, Length::ZERO)
    });
    at(size, params::MATH_AXIS_HEIGHT) - (low + high).div_toward_zero(2)
}

#[cfg(test)]
mod tests {
    use super::{
        Cell, CellPlace, OpenMatrix, baselines, column_gap, columns, rows_line, spread_columns,
    };
    use crate::body::{CellJustification, ColumnSpacing, GridKind, MatrixSettings, RowSpacing};
    use crate::props::MathStyle;
    use f_office_units::Length;

    fn pt(points: i64) -> Length {
        Length::from_points(points).unwrap()
    }

    #[test]
    fn stands_each_row_its_pitch_of_the_ink_and_the_gap_below_the_last() {
        let gap = pt(4);
        // A row reaching 1 pt below its baseline over one reaching 5 pt above its own needs
        // 1 + 5 + 4 pt, one reaching 6 pt below over one reaching 9 pt above 6 + 9 + 4 pt, and
        // a row without ink nothing.
        let inks = [
            Some((pt(-1), pt(5))),
            Some((pt(-6), pt(5))),
            Some((pt(-1), pt(9))),
            None,
        ];
        let needs = baselines(|need| need, gap, &inks);
        assert_eq!(needs, [pt(0), pt(-10), pt(-29), pt(-29)]);
        let line = baselines(|need| pt(14).max(need), gap, &inks);
        assert_eq!(line, [pt(0), pt(-14), pt(-33), pt(-47)]);
    }

    #[test]
    fn makes_each_column_as_wide_as_its_widest_cell_and_its_least_width_an_em_apart() {
        let cell = |row, column| Cell {
            row,
            place: CellPlace::Column(column, CellJustification::Center),
            at: 0,
        };
        let matrix = OpenMatrix {
            settings: MatrixSettings {
                kind: GridKind::Matrix,
                base: crate::body::MatrixBase::Center,
                rows: RowSpacing::Single,
                columns: ColumnSpacing::Single,
                column_width: pt(8),
                aligned: false,
                fills_column: false,
            },
            face: None,
            style: MathStyle::Text,
            leading: None,
            equation_leading: None,
            cells: vec![cell(0, 0), cell(0, 1), cell(1, 0), cell(1, 1)],
            row: 0,
            column: 0,
            room: None,
        };
        let widths = [pt(5), pt(20), pt(12), pt(3)];
        let (starts, columns) = columns(&matrix, &widths, pt(10));
        assert_eq!(columns, [pt(12), pt(20)]);
        assert_eq!(starts, [pt(0), pt(22)]);
    }

    #[test]
    fn spreads_the_columns_over_the_room_that_a_wide_number_leaves() {
        let spread = |columns: &[Length], numbers| {
            let mut starts = vec![Length::ZERO; columns.len()];
            for index in 1..columns.len() {
                starts[index] = starts[index - 1] + columns[index - 1];
            }
            let number =
                spread_columns(&mut starts, columns, (pt(100), Length::ZERO, Some(numbers)));
            (starts, number)
        };
        // A number of half the gap of 30 pt keeps the equation in the middle of the column. A
        // wider one moves it to the middle of the room left of the number.
        assert_eq!(spread(&[pt(40)], pt(15)), (vec![pt(30)], pt(85)));
        assert_eq!(spread(&[pt(40)], pt(20)), (vec![pt(20)], pt(80)));
        // Two aligned pairs stand in equal gaps, and the columns of a pair stay together.
        assert_eq!(
            spread(&[pt(10), pt(5), pt(20), pt(5)], pt(1)),
            (vec![pt(20), pt(30), pt(55), pt(75)], pt(99))
        );
        // An empty number takes the place of one more pair.
        assert_eq!(spread(&[pt(40)], Length::ZERO), (vec![pt(20)], pt(100)));
        // Without room, the number follows the equation.
        assert_eq!(spread(&[pt(95)], pt(15)), (vec![pt(0)], pt(95)));
    }

    #[test]
    fn stands_the_columns_the_gap_of_the_rule_of_their_spacing_apart() {
        // At 10 pt: an em, one and a half ems, two ems, exactly 18 pt or nothing, and three
        // half ems.
        let gaps = [
            ColumnSpacing::Single,
            ColumnSpacing::OneAndAHalf,
            ColumnSpacing::Double,
            ColumnSpacing::Exactly(pt(18)),
            ColumnSpacing::Exactly(Length::ZERO),
            ColumnSpacing::HalfEms(3),
        ]
        .map(|spacing| column_gap(spacing, pt(10)));
        assert_eq!(gaps, [10, 15, 20, 18, 0, 15].map(pt));
    }

    #[test]
    fn sets_the_rows_of_an_array_in_a_smaller_part_closer_than_a_line_of_their_size() {
        let open = |style, kind| OpenMatrix {
            settings: MatrixSettings {
                kind,
                base: crate::body::MatrixBase::Center,
                rows: RowSpacing::Single,
                columns: ColumnSpacing::Single,
                column_width: Length::ZERO,
                aligned: false,
                fills_column: false,
            },
            face: None,
            style,
            leading: None,
            equation_leading: None,
            cells: Vec::new(),
            row: 0,
            column: 0,
            room: None,
        };
        // Rows of 2048 EMU: an array's rows stand 1695 and 1726 EMU apart at the script and
        // scriptscript sizes, and a matrix's and an array's on the line keep the line.
        let (size, line) = (Length::from_units(2048), Length::from_units(2403));
        let array = |style| rows_line(&open(style, GridKind::EquationArray), size, line);
        assert_eq!(array(MathStyle::Script), Length::from_units(1695));
        assert_eq!(array(MathStyle::ScriptScript), Length::from_units(1726));
        assert_eq!(array(MathStyle::Text), line);
        let matrix = open(MathStyle::Script, GridKind::Matrix);
        assert_eq!(rows_line(&matrix, size, line), line);
    }
}
