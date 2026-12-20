//! Two tables in the flow that touch, the second right after the first with no paragraph
//! between them, laid out as one table: the rows of both in a grid of the column lines of both,
//! each row with its own table's lines, cell margins, alignment and fill of the gaps between
//! cells, under the first table's properties.

use std::num::NonZeroUsize;

use f_office_units::Length;

use crate::table::{
    Margins, Row, Side, Table, TableAlignment, TableBorders, TableProps, TableShading,
};

/// Adds the rows of `next`, a table in the flow that touches `whole` and takes the same table
/// style, whose table properties are `style`, to `whole`. The grid of `whole` becomes the grid
/// of the column lines of both, `next`'s lines placed from its indent less that of `whole`, and
/// each row's columns before, in and after its cells are those of the joined grid between its
/// own lines. The rows of `next` set for themselves the properties of `next` that differ from
/// those of `whole`: the lines, the cell margins, the alignment and the fill of the gaps between
/// cells, a side or a margin that `next` leaves unset taking no line, or the margin of a side
/// that nothing sets, `unset_side` at the left and right. Where the lines of `next` start left
/// of those of `whole`, the joined table's indent starts there. Without a grid in either table,
/// the rows keep their columns.
pub(in crate::layout) fn join(
    whole: &mut Table,
    next: &Table,
    style: &TableProps,
    unset_side: Option<Length>,
) {
    let first = over(style, &whole.props);
    let second = over(style, &next.props);
    let own = exceptions(&first, &second, unset_side);
    let mut rows: Vec<Row> = next
        .rows
        .iter()
        .map(|row| {
            let mut row = row.clone();
            let mut set = own.clone();
            set.apply(&row.exceptions);
            row.exceptions = set;
            row
        })
        .collect();
    if !whole.grid.is_empty() && !next.grid.is_empty() {
        let shift = indent(&second) - indent(&first);
        let firsts = lines(&whole.grid, Length::ZERO);
        let seconds = lines(&next.grid, shift);
        let joined = merged(&firsts, &seconds);
        for row in &mut whole.rows {
            remap(row, &firsts, &joined);
        }
        for row in &mut rows {
            remap(row, &seconds, &joined);
        }
        if let Some(&start) = joined.first()
            && start < Length::ZERO
        {
            whole.props.indent = Some(indent(&first) + start);
        }
        whole.grid = joined
            .windows(2)
            .filter_map(|pair| match pair {
                [a, b] => Some(*b - *a),
                _ => None,
            })
            .collect();
    }
    whole.rows.extend(rows);
}

/// The table properties `props` over those of its table style `style`.
fn over(style: &TableProps, props: &TableProps) -> TableProps {
    let mut out = style.clone();
    out.apply(props);
    out
}

/// The indent of a table of the properties `props`, none being zero.
fn indent(props: &TableProps) -> Length {
    props.indent.unwrap_or(Length::ZERO)
}

/// The places of the column lines of `grid` from `start`.
fn lines(grid: &[Length], start: Length) -> Vec<Length> {
    std::iter::once(start)
        .chain(grid.iter().scan(start, |x, &width| {
            *x += width;
            Some(*x)
        }))
        .collect()
}

/// The column lines of two grids in one grid, in order: each place as often as the grid that
/// has it most often has it, so that a column of no width of either grid stays a column.
fn merged(one: &[Length], other: &[Length]) -> Vec<Length> {
    let mut joined = Vec::with_capacity(one.len() + other.len());
    let (mut a, mut b) = (one.iter().peekable(), other.iter().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (Some(x), Some(y)) if x == y => {
                joined.push(*x);
                a.next();
                b.next();
            }
            (Some(x), Some(y)) if x < y => {
                joined.push(*x);
                a.next();
            }
            (Some(x), None) => {
                joined.push(*x);
                a.next();
            }
            (_, Some(y)) => {
                joined.push(*y);
                b.next();
            }
            (None, None) => return joined,
        }
    }
}

/// Gives `row`, whose columns are those between the column lines `own`, the columns of the
/// grid of the column lines `joined` between the same lines: the line of a column is the line
/// of `joined` at the same place, the second of two lines at one place the second there. A
/// column of the row past its own last line stays one column past the joined line there.
fn remap(row: &mut Row, own: &[Length], joined: &[Length]) {
    let last = own.len().saturating_sub(1);
    let place = |column: usize| {
        let at = column.min(last);
        let line = own.get(at).copied().unwrap_or(Length::ZERO);
        let earlier = own.partition_point(|&x| x < line);
        joined.partition_point(|&x| x < line) + at.saturating_sub(earlier) + (column - at)
    };
    let mut column = row.grid_before;
    row.grid_before = place(column);
    for cell in &mut row.cells {
        let end = column + cell.span.get();
        cell.span = NonZeroUsize::new(place(end) - place(column)).unwrap_or(cell.span);
        column = end;
    }
    row.grid_after = place(column + row.grid_after) - place(column);
}

/// The table properties that the rows of a table of the properties `second` set for themselves
/// in a table of the properties `first`: those of `second` that differ from those of `first`.
fn exceptions(first: &TableProps, second: &TableProps, unset_side: Option<Length>) -> TableProps {
    let shading =
        (first.shading, first.shading_pattern) != (second.shading, second.shading_pattern);
    TableProps {
        borders: borders(&first.borders, &second.borders),
        margins: margins(&first.margins, &second.margins, unset_side),
        alignment: (first.alignment != second.alignment)
            .then(|| second.alignment.unwrap_or(TableAlignment::Start)),
        cell_spacing: second
            .cell_spacing
            .filter(|_| first.cell_spacing != second.cell_spacing),
        shading: shading.then(|| second.shading.unwrap_or(TableShading::Clear)),
        shading_pattern: second.shading_pattern.filter(|_| shading),
        ..TableProps::default()
    }
}

/// The sides of the lines `second` that differ from those of `first`, a side that `second`
/// leaves unset drawing no line.
fn borders(first: &TableBorders, second: &TableBorders) -> TableBorders {
    let side =
        |one: Option<Side>, other: Option<Side>| (one != other).then(|| other.unwrap_or(Side::Nil));
    TableBorders {
        top: side(first.top, second.top),
        left: side(first.left, second.left),
        bottom: side(first.bottom, second.bottom),
        right: side(first.right, second.right),
        inside_h: side(first.inside_h, second.inside_h),
        inside_v: side(first.inside_v, second.inside_v),
        ..TableBorders::default()
    }
}

/// The cell margins `second` that differ from those of `first`, a margin that `second` leaves
/// unset taking zero above and below and `unset_side`, or zero, at the sides.
fn margins(first: &Margins, second: &Margins, unset_side: Option<Length>) -> Margins {
    let side = |one: Option<Length>, other: Option<Length>, unset: Option<Length>| {
        (one != other).then(|| other.or(unset).unwrap_or(Length::ZERO))
    };
    Margins {
        top: side(first.top, second.top, None),
        left: side(first.left, second.left, unset_side),
        bottom: side(first.bottom, second.bottom, None),
        right: side(first.right, second.right, unset_side),
    }
}
