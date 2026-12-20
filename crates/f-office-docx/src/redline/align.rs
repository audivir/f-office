//! The alignments of the redline: of two sequences of keys, by their common head and tail, then
//! by the keys that each of them holds once (Patience), and then by the longest common
//! subsequence of each gap between those; of two sequences of items that are alike, by their
//! common head and tail of equal keys and then by the order-keeping pairs of the most total
//! likeness, in which a pair of equal keys weighs more than any other.
//!
//! Both bound their work. The keys that each sequence holds once split a gap again at most
//! [`MAX_DEPTH`] times; they split a gap of items that are alike only when its table of the
//! likeness would exceed [`MAX_CELLS`] cells, and a gap whose table would still exceed it takes
//! a greedy pass instead.

use std::collections::HashMap;
use std::hash::Hash;

/// The most cells of the table of one gap.
pub(super) const MAX_CELLS: usize = 250_000;

/// The most times that the keys held once split a gap.
const MAX_DEPTH: usize = 8;

/// The weight that a pair of items of equal keys has beyond their likeness, so that an item
/// that stays as it was pairs before edited items unless it would keep apart more of them.
const EQUAL_KEYS: u32 = 1000;

/// How the middle of a gap aligns: by equal keys only, or by the likeness of two items, which
/// takes the places of the items in the whole sequences.
#[derive(Clone, Copy)]
enum Leaf<'w> {
    Equal,
    Alike(&'w dyn Fn(usize, usize) -> Option<u32>),
}

/// The pairs `(i, j)` of equal keys `a[i] == b[j]` of an alignment of `a` with `b`, both
/// indices rising.
pub(super) fn align<K: Eq + Hash>(a: &[K], b: &[K]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    align_gap(a, b, (0, 0), 0, Leaf::Equal, &mut out);
    out
}

/// The pairs `(i, j)` of an alignment of the items of the keys `a` with those of the keys `b`,
/// both indices rising: the items of equal keys at the head and the tail, and between them the
/// pairs of the most total weight, where `likeness(i, j)` is how alike two items are and none
/// for two that may not pair, and a pair of equal keys weighs [`EQUAL_KEYS`] more.
pub(super) fn align_alike<K: Eq + Hash>(
    a: &[K],
    b: &[K],
    likeness: &dyn Fn(usize, usize) -> Option<u32>,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    align_gap(a, b, (0, 0), 0, Leaf::Alike(likeness), &mut out);
    out
}

/// Aligns the gap `a` with `b`, which start at the places `at` of the whole sequences: their
/// common head and tail, and the middle between them, `depth` splits deep.
fn align_gap<K: Eq + Hash>(
    a: &[K],
    b: &[K],
    at: (usize, usize),
    depth: usize,
    leaf: Leaf<'_>,
    out: &mut Vec<(usize, usize)>,
) {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    out.extend((0..head).map(|k| (at.0 + k, at.1 + k)));
    let (a, b) = (
        a.get(head..).unwrap_or_default(),
        b.get(head..).unwrap_or_default(),
    );
    let tail = (a.iter().rev().zip(b.iter().rev()))
        .take_while(|(x, y)| x == y)
        .count();
    let a_mid = a.get(..a.len() - tail).unwrap_or_default();
    let b_mid = b.get(..b.len() - tail).unwrap_or_default();
    let at = (at.0 + head, at.1 + head);
    middle(a_mid, b_mid, at, depth, leaf, out);
    out.extend((0..tail).map(|k| (at.0 + a_mid.len() + k, at.1 + b_mid.len() + k)));
}

/// Aligns `a` with `b`, which share neither head nor tail, by the keys that each holds once,
/// and each gap between those as a gap of its own; by the leaf's own alignment when they share
/// no such key, the gap lies [`MAX_DEPTH`] splits deep, or its items are alike and its table
/// fits [`MAX_CELLS`].
fn middle<K: Eq + Hash>(
    a: &[K],
    b: &[K],
    at: (usize, usize),
    depth: usize,
    leaf: Leaf<'_>,
    out: &mut Vec<(usize, usize)>,
) {
    if a.is_empty() || b.is_empty() {
        return;
    }
    let splits = depth < MAX_DEPTH
        && match leaf {
            Leaf::Equal => true,
            Leaf::Alike(_) => a.len().saturating_mul(b.len()) > MAX_CELLS,
        };
    let anchors = if splits {
        unique_common(a, b)
    } else {
        Vec::new()
    };
    if anchors.is_empty() {
        let pairs = match leaf {
            Leaf::Equal => subsequence(a, b),
            Leaf::Alike(likeness) => heaviest(a.len(), b.len(), |i, j| {
                let weight = likeness(at.0 + i, at.1 + j);
                if a.get(i) == b.get(j) {
                    Some(weight.unwrap_or(0) + EQUAL_KEYS)
                } else {
                    weight
                }
            }),
        };
        out.extend((pairs.into_iter()).map(|(i, j)| (at.0 + i, at.1 + j)));
        return;
    }
    let (mut i, mut j) = (0, 0);
    for (ai, aj) in anchors
        .into_iter()
        .chain(std::iter::once((a.len(), b.len())))
    {
        let gap_a = a.get(i..ai).unwrap_or_default();
        let gap_b = b.get(j..aj).unwrap_or_default();
        align_gap(gap_a, gap_b, (at.0 + i, at.1 + j), depth + 1, leaf, out);
        if ai < a.len() {
            out.push((at.0 + ai, at.1 + aj));
        }
        (i, j) = (ai + 1, aj + 1);
    }
}

/// The place of each key that `keys` holds once, by the key.
fn held_once<K: Eq + Hash>(keys: &[K]) -> HashMap<&K, Option<usize>> {
    let mut seen: HashMap<&K, Option<usize>> = HashMap::new();
    for (index, key) in keys.iter().enumerate() {
        seen.entry(key)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(index));
    }
    seen
}

/// The longest rising chain of the pairs of the keys that each of `a` and `b` holds once.
fn unique_common<K: Eq + Hash>(a: &[K], b: &[K]) -> Vec<(usize, usize)> {
    let in_a = held_once(a);
    let in_b = held_once(b);
    let mut pairs: Vec<(usize, usize)> = (in_a.iter())
        .filter_map(|(key, i)| Some(((*i)?, in_b.get(key).copied().flatten()?)))
        .collect();
    pairs.sort_unstable();
    rising_chain(&pairs)
}

/// The longest chain of `pairs`, sorted by their first index, whose second indices rise.
fn rising_chain(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; pairs.len()];
    for (index, &(_, second)) in pairs.iter().enumerate() {
        let at = tails.partition_point(|&tail| pairs.get(tail).is_some_and(|p| p.1 < second));
        if let Some(slot) = before.get_mut(index) {
            *slot = at.checked_sub(1).and_then(|k| tails.get(k).copied());
        }
        match tails.get_mut(at) {
            Some(slot) => *slot = index,
            None => tails.push(index),
        }
    }
    let mut chain = Vec::new();
    let mut at = tails.last().copied();
    while let Some(index) = at {
        chain.extend(pairs.get(index).copied());
        at = before.get(index).copied().flatten();
    }
    chain.reverse();
    chain
}

/// The longest common subsequence of `a` and `b`, or a greedy match beyond [`MAX_CELLS`].
fn subsequence<K: Eq>(a: &[K], b: &[K]) -> Vec<(usize, usize)> {
    heaviest(a.len(), b.len(), |i, j| (a.get(i) == b.get(j)).then_some(1))
}

/// The pairs `(i, j)` of `n` items with `m` items, both indices rising, whose total weight is
/// the most, where `weight(i, j)` is the weight of a pair and none for a pair that may not be:
/// by a table when it holds no more than [`MAX_CELLS`] cells, else by a greedy pass.
fn heaviest(
    n: usize,
    m: usize,
    weight: impl Fn(usize, usize) -> Option<u32>,
) -> Vec<(usize, usize)> {
    if n == 0 || m == 0 {
        return Vec::new();
    }
    if n.saturating_mul(m) > MAX_CELLS {
        return greedy(n, m, weight);
    }
    let weights: Vec<Option<u32>> = (0..n * m).map(|at| weight(at / m, at % m)).collect();
    let weight = |i: usize, j: usize| weights.get(i * m + j).copied().flatten();
    let table = Totals::of(n, m, &weight);
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let here = table.get(i, j);
        let takes = weight(i, j).is_some_and(|w| u64::from(w) + table.get(i + 1, j + 1) == here);
        if takes {
            out.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if table.get(i + 1, j) == here {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// The table of the most total weight of the pairs of the items from `i` and from `j` on, by
/// rows of `m + 1` cells.
struct Totals {
    cells: Vec<u64>,
    cols: usize,
}

impl Totals {
    fn of(n: usize, m: usize, weight: &dyn Fn(usize, usize) -> Option<u32>) -> Self {
        let cols = m + 1;
        let mut table = Self {
            cells: vec![0u64; (n + 1) * cols],
            cols,
        };
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                let take = weight(i, j).map_or(0, |w| u64::from(w) + table.get(i + 1, j + 1));
                let best = take.max(table.get(i + 1, j)).max(table.get(i, j + 1));
                if let Some(slot) = table.cells.get_mut(i * cols + j) {
                    *slot = best;
                }
            }
        }
        table
    }

    /// The most total weight of the pairs of the items from `i` and from `j` on.
    fn get(&self, i: usize, j: usize) -> u64 {
        self.cells.get(i * self.cols + j).copied().unwrap_or(0)
    }
}

/// Pairs each of `n` items in order with the heaviest of the `m` items after the last pair.
fn greedy(n: usize, m: usize, weight: impl Fn(usize, usize) -> Option<u32>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    for i in 0..n {
        let best = (from..m)
            .filter_map(|j| Some((j, weight(i, j)?)))
            .max_by_key(|&(j, w)| (w, std::cmp::Reverse(j)));
        if let Some((j, _)) = best {
            out.push((i, j));
            from = j + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests;
