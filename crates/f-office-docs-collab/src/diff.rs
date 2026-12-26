//! The shortest edit of one sequence into another, by the greedy algorithm of Myers' "An O(ND)
//! Difference Algorithm and Its Variations" (1986): the items that the two keep in common stay,
//! and the others are deleted and inserted. The common ends are cut first, and a middle whose
//! edit is longer than a limit is replaced whole, so that the work stays small. The stretches in
//! which two sequences of the same length differ come from here too.

use std::ops::Range;

/// The stretches of `target`, each from its first item to the end of its last, whose items
/// differ from the items of `current` at the same index and hold one value.
pub(crate) fn differing_stretches<T: PartialEq>(
    current: &[T],
    target: &[T],
) -> Vec<(usize, usize)> {
    let differs = |index: usize| current.get(index) != target.get(index);
    let mut stretches = Vec::new();
    let mut index = 0;
    while index < target.len() {
        if !differs(index) {
            index += 1;
            continue;
        }
        let start = index;
        while index < target.len() && target.get(index) == target.get(start) && differs(index) {
            index += 1;
        }
        stretches.push((start, index));
    }
    stretches
}

/// The longest edit, in items deleted and inserted, that the search looks for before it
/// replaces the middle whole.
const MAX_EDIT: usize = 2048;

/// One change of an edit script: `delete` items of the old sequence from `old` give way to the
/// items `insert` of the new sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) old: usize,
    pub(crate) delete: usize,
    pub(crate) insert: Range<usize>,
}

/// The changes that make `new` of `old`, in the order of `old`, none of which touch.
pub(crate) fn diff<T: PartialEq>(old: &[T], new: &[T]) -> Vec<Change> {
    let prefix = old
        .iter()
        .zip(new)
        .take_while(|(left, right)| left == right)
        .count();
    let old_rest = old.get(prefix..).unwrap_or_default();
    let new_rest = new.get(prefix..).unwrap_or_default();
    let suffix = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let old_middle = old_rest.get(..old_rest.len() - suffix).unwrap_or_default();
    let new_middle = new_rest.get(..new_rest.len() - suffix).unwrap_or_default();
    if old_middle.is_empty() && new_middle.is_empty() {
        return Vec::new();
    }
    let changes = if old_middle.is_empty() || new_middle.is_empty() {
        None
    } else {
        middle(old_middle, new_middle)
    };
    changes
        .unwrap_or_else(|| {
            vec![Change {
                old: 0,
                delete: old_middle.len(),
                insert: 0..new_middle.len(),
            }]
        })
        .into_iter()
        .map(|change| Change {
            old: change.old + prefix,
            delete: change.delete,
            insert: change.insert.start + prefix..change.insert.end + prefix,
        })
        .collect()
}

/// The furthest place on the diagonal `k` of a step's furthest places `furthest`, which hold
/// the diagonals from `-offset + 1` on.
fn furthest_on(furthest: &[isize], k: isize, offset: isize) -> isize {
    usize::try_from(k + offset)
        .ok()
        .and_then(|index| furthest.get(index))
        .copied()
        .unwrap_or(0)
}

/// Whether the step `d` reaches the diagonal `k` by a move down, an insertion, rather than a
/// move right, a deletion.
fn moves_down(furthest: &[isize], (k, d): (isize, isize), offset: isize) -> bool {
    k == -d
        || (k != d && furthest_on(furthest, k - 1, offset) < furthest_on(furthest, k + 1, offset))
}

/// The changes of the shortest edit of `old` into `new`; `None` when it is longer than
/// [`MAX_EDIT`].
fn middle<T: PartialEq>(old: &[T], new: &[T]) -> Option<Vec<Change>> {
    let ends = (
        isize::try_from(old.len()).ok()?,
        isize::try_from(new.len()).ok()?,
    );
    let limit = isize::try_from((old.len() + new.len()).min(MAX_EDIT)).ok()?;
    let offset = limit + 1;
    let mut furthest = vec![0isize; usize::try_from(2 * limit + 3).ok()?];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for depth in 0..=limit {
        trace.push(furthest.clone());
        for diagonal in (-depth..=depth).step_by(2) {
            let (old_at, new_at) = reached(old, new, &furthest, (diagonal, depth), offset);
            if let Some(slot) = usize::try_from(diagonal + offset)
                .ok()
                .and_then(|index| furthest.get_mut(index))
            {
                *slot = old_at;
            }
            if old_at >= ends.0 && new_at >= ends.1 {
                return Some(backtrack(&trace, ends, depth, offset));
            }
        }
    }
    None
}

/// The item `at` of `items`, if it has one.
fn item<T>(items: &[T], at: isize) -> Option<&T> {
    usize::try_from(at).ok().and_then(|at| items.get(at))
}

/// The furthest places of the old and the new sequence that the step `depth` reaches on the
/// diagonal `diagonal`: one move from the furthest place of the step before, `furthest`, then on
/// along the items that both sequences share there.
fn reached<T: PartialEq>(
    old: &[T],
    new: &[T],
    furthest: &[isize],
    (diagonal, depth): (isize, isize),
    offset: isize,
) -> (isize, isize) {
    let mut old_at = if moves_down(furthest, (diagonal, depth), offset) {
        furthest_on(furthest, diagonal + 1, offset)
    } else {
        furthest_on(furthest, diagonal - 1, offset) + 1
    };
    let mut new_at = old_at - diagonal;
    while item(old, old_at).is_some() && item(old, old_at) == item(new, new_at) {
        old_at += 1;
        new_at += 1;
    }
    (old_at, new_at)
}

/// The changes of the edit that the search found in `depth` steps to the ends `ends` of the
/// old and the new sequence, read back from the furthest places before each step, `trace`.
fn backtrack(
    trace: &[Vec<isize>],
    ends: (isize, isize),
    depth: isize,
    offset: isize,
) -> Vec<Change> {
    // Each step back gives one deleted or inserted item at its place of the old and the new
    // sequence; runs of them become changes.
    let mut moves: Vec<(usize, usize, bool)> = Vec::new();
    let (mut old_at, mut new_at) = ends;
    for step in (1..=depth).rev() {
        let Some(furthest) = usize::try_from(step).ok().and_then(|step| trace.get(step)) else {
            break;
        };
        let diagonal = old_at - new_at;
        let down = moves_down(furthest, (diagonal, step), offset);
        let previous_diagonal = if down { diagonal + 1 } else { diagonal - 1 };
        let previous_old = furthest_on(furthest, previous_diagonal, offset);
        let previous_new = previous_old - previous_diagonal;
        if let (Ok(at_old), Ok(at_new)) =
            (usize::try_from(previous_old), usize::try_from(previous_new))
        {
            moves.push((at_old, at_new, down));
        }
        old_at = previous_old;
        new_at = previous_new;
    }
    moves.reverse();
    let mut changes: Vec<Change> = Vec::new();
    for (at_x, at_y, inserted) in moves {
        let extend = changes
            .last_mut()
            .filter(|last| last.old + last.delete == at_x && last.insert.end == at_y);
        match (extend, inserted) {
            (Some(last), true) => last.insert.end += 1,
            (Some(last), false) => last.delete += 1,
            (None, true) => changes.push(Change {
                old: at_x,
                delete: 0,
                insert: at_y..at_y + 1,
            }),
            (None, false) => changes.push(Change {
                old: at_x,
                delete: 1,
                insert: at_y..at_y,
            }),
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::{Change, diff};

    /// `old` with the changes `changes` made, which must give `new`.
    fn applied(old: &str, new: &str, changes: &[Change]) -> String {
        let old: Vec<char> = old.chars().collect();
        let new: Vec<char> = new.chars().collect();
        let mut out = String::new();
        let mut at = 0;
        for change in changes {
            assert!(change.old >= at, "the changes are in order and apart");
            out.extend(&old[at..change.old]);
            out.extend(&new[change.insert.clone()]);
            at = change.old + change.delete;
        }
        out.extend(&old[at..]);
        out
    }

    /// The number of items that `changes` delete and insert.
    fn size(changes: &[Change]) -> usize {
        changes
            .iter()
            .map(|change| change.delete + change.insert.len())
            .sum()
    }

    /// The number of items of the shortest edit of `old` into `new`, from the length of their
    /// longest common subsequence.
    fn shortest(old: &[char], new: &[char]) -> usize {
        let mut table = vec![vec![0usize; new.len() + 1]; old.len() + 1];
        for (i, left) in old.iter().enumerate() {
            for (j, right) in new.iter().enumerate() {
                table[i + 1][j + 1] = if left == right {
                    table[i][j] + 1
                } else {
                    table[i][j + 1].max(table[i + 1][j])
                };
            }
        }
        old.len() + new.len() - 2 * table[old.len()][new.len()]
    }

    #[test]
    fn an_edit_keeps_what_both_texts_share() {
        let cases = [
            ("", "", 0),
            ("abc", "abc", 0),
            ("abc", "", 3),
            ("", "abc", 3),
            ("abcdef", "abXdef", 2),
            ("kitten", "sitting", 5),
            ("abcabba", "cbabac", 5),
            ("aaaa", "aa", 2),
            ("abab", "baba", 2),
        ];
        for (old, new, edit) in cases {
            let left: Vec<char> = old.chars().collect();
            let right: Vec<char> = new.chars().collect();
            let changes = diff(&left, &right);
            assert_eq!(applied(old, new, &changes), new, "{old} -> {new}");
            assert_eq!(size(&changes), edit, "{old} -> {new}");
        }
    }

    #[test]
    fn one_typed_character_is_one_change() {
        let old: Vec<char> = "hello world".chars().collect();
        let new: Vec<char> = "hello, world".chars().collect();
        assert_eq!(
            diff(&old, &new),
            [Change {
                old: 5,
                delete: 0,
                insert: 5..6
            }]
        );
    }

    #[test]
    fn random_texts_give_edits_that_make_the_new_text() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut text = || -> String {
            let length = next() % 30;
            (0..length)
                .map(|_| char::from(b'a' + u8::try_from(next() % 3).unwrap()))
                .collect()
        };
        for _ in 0..500 {
            let left = text();
            let right = text();
            let changes = diff(
                &left.chars().collect::<Vec<_>>(),
                &right.chars().collect::<Vec<_>>(),
            );
            assert_eq!(applied(&left, &right, &changes), right);
            let (old, new): (Vec<char>, Vec<char>) =
                (left.chars().collect(), right.chars().collect());
            assert_eq!(size(&changes), shortest(&old, &new), "{left} -> {right}");
        }
    }
}
