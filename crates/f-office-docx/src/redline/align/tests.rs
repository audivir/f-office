//! Tests of the alignments of the redline.

use super::{align, align_alike, heaviest};
use crate::params::REDLINE_MAX_ALIGN_CELLS;

fn keys(text: &str) -> Vec<&str> {
    text.split(' ').collect()
}

#[test]
fn aligns_the_common_head_and_tail_and_the_keys_held_once() {
    let a = keys("a b c d e");
    let b = keys("a x c y e");
    assert_eq!(align(&a, &b), [(0, 0), (2, 2), (4, 4)]);
}

#[test]
fn aligns_a_moved_key_once_by_the_longest_rising_chain() {
    let a = keys("one two three four");
    let b = keys("two three four one");
    assert_eq!(align(&a, &b), [(1, 0), (2, 1), (3, 2)]);
}

#[test]
fn aligns_repeated_keys_by_their_longest_common_subsequence() {
    let a = keys("x x y x");
    let b = keys("x y x x");
    let pairs = align(&a, &b);
    assert_eq!(pairs.len(), 3);
    assert!(pairs.iter().all(|&(i, j)| a[i] == b[j]));
    assert!(pairs.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1));
}

#[test]
fn pairs_the_items_of_the_most_total_weight_in_order() {
    let weights = [[Some(5), Some(1)], [Some(9), Some(4)]];
    let weight = |i: usize, j: usize| weights[i][j];
    assert_eq!(heaviest(2, 2, weight), [(0, 0), (1, 1)]);
    let crossing = [[None, Some(7)], [Some(7), None]];
    assert_eq!(heaviest(2, 2, |i, j| crossing[i][j]).len(), 1);
}

#[test]
fn a_gap_beyond_the_cells_of_a_table_pairs_greedily_in_order() {
    let n = REDLINE_MAX_ALIGN_CELLS / 100 + 1;
    let pairs = heaviest(n, 101, |i, j| (i == j).then_some(1));
    assert_eq!(pairs.len(), 101);
    assert!(pairs.iter().all(|&(i, j)| i == j));
}

#[test]
fn a_long_sequence_aligns_quickly() {
    let a: Vec<u32> = (0..20_000).collect();
    let mut b = a.clone();
    b.retain(|key| key % 97 != 0);
    b.insert(5_000, 1_000_000);
    let started = std::time::Instant::now();
    let pairs = align(&a, &b);
    assert_eq!(pairs.len(), b.len() - 1);
    assert!(started.elapsed().as_secs() < 2, "{:?}", started.elapsed());
}

#[test]
fn a_moved_item_does_not_keep_apart_the_alike_items_around_it() {
    let a = keys("head moved one two three");
    let b = keys("head one2 two2 three2 moved");
    let alike = |i: usize, j: usize| {
        let (x, y) = (a[i].trim_end_matches('2'), b[j].trim_end_matches('2'));
        (x == y).then_some(900)
    };
    assert_eq!(
        align_alike(&a, &b, &alike),
        [(0, 0), (2, 1), (3, 2), (4, 3)]
    );
}

#[test]
fn an_item_that_stays_pairs_before_one_edited_item_that_crosses_it() {
    let a = keys("stays edited");
    let b = keys("edited2 stays");
    let alike = |i: usize, j: usize| (a[i] == b[j].trim_end_matches('2')).then_some(900);
    assert_eq!(align_alike(&a, &b, &alike), [(0, 1)]);
}
