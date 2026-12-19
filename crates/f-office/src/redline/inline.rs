//! The comparison of two paired paragraphs by their tokens ([`super::story::Token`]).
//!
//! The tokens that divide a paragraph (its elements and the edges of its containers) align
//! first, and the text between each pair of them aligns apart, so that a change never crosses
//! a tab, a field, a note's reference or the edge of a content control. A container stays only
//! when both of its edges align with the edges of one container of the revised paragraph;
//! nothing inside a container that does not stay aligns, so that it goes and comes whole. The
//! steps of the text keep whole words, and a change split by no more than [`MAX_BRIDGE`] short
//! words, spaces and marks becomes one deletion and one insertion, as a reader reads an edited
//! phrase. A token of the same text with other run properties is a change of its format.

use std::collections::HashMap;
use std::ops::Range;

use super::align::align;
use super::story::{Kind, Token};

/// The most tokens between two changes that join them into one change.
const MAX_BRIDGE: usize = 3;

/// The short words that join two changes around them, in lower case.
const BRIDGE_WORDS: [&str; 16] = [
    "a", "an", "and", "as", "at", "be", "by", "for", "in", "is", "of", "on", "or", "the", "to",
    "with",
];

/// One step of the comparison of the tokens of an original paragraph with those of a revised
/// one, by their indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// The token stays.
    Same(usize, usize),
    /// The token stays with the format of the revised token.
    Format(usize, usize),
    /// The original's token goes.
    Del(usize),
    /// The revised paragraph's token comes.
    Ins(usize),
}

impl Step {
    const fn is_change(self) -> bool {
        matches!(self, Self::Del(_) | Self::Ins(_))
    }
}

/// The nesting of the tokens of one paragraph: the start of the innermost container that holds
/// each token, and the other edge of each edge.
struct Nesting {
    holder: Vec<Option<usize>>,
    partner: Vec<Option<usize>>,
}

impl Nesting {
    fn of(tokens: &[Token]) -> Self {
        let mut holder = Vec::with_capacity(tokens.len());
        let mut partner = vec![None; tokens.len()];
        let mut open: Vec<usize> = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            if token.kind == Kind::End
                && let Some(start) = open.pop()
            {
                if let Some(slot) = partner.get_mut(start) {
                    *slot = Some(index);
                }
                if let Some(slot) = partner.get_mut(index) {
                    *slot = Some(start);
                }
            }
            holder.push(open.last().copied());
            if token.kind == Kind::Start {
                open.push(index);
            }
        }
        Self { holder, partner }
    }

    fn holder(&self, index: usize) -> Option<usize> {
        self.holder.get(index).copied().flatten()
    }

    fn partner(&self, index: usize) -> Option<usize> {
        self.partner.get(index).copied().flatten()
    }
}

/// The aligned dividers of two paragraphs, each pair by the indices of its tokens, both ways.
struct Pairs {
    list: Vec<(usize, usize)>,
    forth: HashMap<usize, usize>,
    back: HashMap<usize, usize>,
}

impl Pairs {
    fn of(list: Vec<(usize, usize)>) -> Self {
        Self {
            forth: list.iter().copied().collect(),
            back: list.iter().map(|&(i, j)| (j, i)).collect(),
            list,
        }
    }

    /// Whether the original token `i` pairs with the revised token `j`, or both are none.
    fn joins(&self, i: Option<usize>, j: Option<usize>) -> bool {
        match (i, j) {
            (None, None) => true,
            (Some(i), Some(j)) => self.forth.get(&i) == Some(&j),
            _ => false,
        }
    }
}

/// The steps from the tokens `old` to the tokens `new`, in the order of both.
pub(super) fn steps(old: &[Token], new: &[Token]) -> Vec<Step> {
    let nesting = (Nesting::of(old), Nesting::of(new));
    let pairs = dividers(old, new, &nesting);
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    for &(a, b) in &pairs.list {
        segment((old, new), &nesting, &pairs, (i..a, j..b), &mut out);
        out.push(same(old, new, a, b));
        (i, j) = (a + 1, b + 1);
    }
    segment(
        (old, new),
        &nesting,
        &pairs,
        (i..old.len(), j..new.len()),
        &mut out,
    );
    out
}

/// The aligned dividers of `old` and `new`: the elements and edges of the same keys in order,
/// each in containers that pair, and each edge with its other edge.
fn dividers(old: &[Token], new: &[Token], nesting: &(Nesting, Nesting)) -> Pairs {
    let at = |tokens: &[Token]| -> Vec<usize> {
        (tokens.iter().enumerate())
            .filter(|(_, token)| token.kind.divides())
            .map(|(index, _)| index)
            .collect()
    };
    let (old_at, new_at) = (at(old), at(new));
    let keys = |tokens: &[Token], at: &[usize]| -> Vec<String> {
        (at.iter())
            .filter_map(|&index| tokens.get(index).map(|token| token.key.clone()))
            .collect()
    };
    let mut list: Vec<(usize, usize)> = (align(&keys(old, &old_at), &keys(new, &new_at)))
        .into_iter()
        .filter_map(|(a, b)| Some((*old_at.get(a)?, *new_at.get(b)?)))
        .collect();
    loop {
        let pairs = Pairs::of(list);
        let kept: Vec<(usize, usize)> = (pairs.list.iter().copied())
            .filter(|&(i, j)| balanced(&pairs, nesting, i, j))
            .collect();
        if kept.len() == pairs.list.len() {
            return pairs;
        }
        list = kept;
    }
}

/// Whether the aligned dividers `i` and `j` lie in containers that pair, and are edges whose
/// other edges pair too, or no edges.
fn balanced(pairs: &Pairs, (old, new): &(Nesting, Nesting), i: usize, j: usize) -> bool {
    pairs.joins(old.holder(i), new.holder(j)) && pairs.joins(old.partner(i), new.partner(j))
}

/// What a token of a segment aligns by: its key in the container that holds it, as a pair of
/// both paragraphs or a container of one, or nothing for an edge.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key<'t> {
    Text(Holder, &'t str),
    Edge(bool, usize),
}

/// The container that holds a token of a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Holder {
    Top,
    /// A container of both paragraphs, by its start in the original.
    Paired(usize),
    /// A container of one paragraph, the original when true, by its start.
    Alone(bool, usize),
}

/// The keys of the tokens `range` of one paragraph, the original when `original`.
fn segment_keys<'t>(
    tokens: &'t [Token],
    range: &Range<usize>,
    nesting: &Nesting,
    pairs: &Pairs,
    original: bool,
) -> Vec<Key<'t>> {
    let holder = |index: usize| match nesting.holder(index) {
        None => Holder::Top,
        Some(start) => {
            let paired = if original {
                pairs.forth.get(&start).map(|_| start)
            } else {
                pairs.back.get(&start).copied()
            };
            paired.map_or(Holder::Alone(original, start), Holder::Paired)
        }
    };
    (range.clone())
        .filter_map(|index| {
            let token = tokens.get(index)?;
            Some(if matches!(token.kind, Kind::Start | Kind::End) {
                Key::Edge(original, index)
            } else {
                Key::Text(holder(index), &token.key)
            })
        })
        .collect()
}

/// The step of the aligned tokens `i` and `j`: the same, or a change of format.
fn same(old: &[Token], new: &[Token], i: usize, j: usize) -> Step {
    match (old.get(i), new.get(j)) {
        (Some(one), Some(two)) if one.kind.is_text() && !one.formatted_as(two) => {
            Step::Format(i, j)
        }
        _ => Step::Same(i, j),
    }
}

/// Pushes the steps of the tokens `ranges` of `old` and of `new`, which hold no aligned
/// divider.
fn segment(
    (old, new): (&[Token], &[Token]),
    (old_nesting, new_nesting): &(Nesting, Nesting),
    pairs: &Pairs,
    (range_old, range_new): (Range<usize>, Range<usize>),
    out: &mut Vec<Step>,
) {
    let old_keys = segment_keys(old, &range_old, old_nesting, pairs, true);
    let new_keys = segment_keys(new, &range_new, new_nesting, pairs, false);
    let aligned = align(&old_keys, &new_keys);
    let mut steps = Vec::new();
    let (mut i, mut j) = (range_old.start, range_new.start);
    let ends = std::iter::once((range_old.end, range_new.end));
    for (a, b) in (aligned.into_iter())
        .map(|(a, b)| (range_old.start + a, range_new.start + b))
        .chain(ends)
    {
        steps.extend((i..a).map(Step::Del));
        steps.extend((j..b).map(Step::Ins));
        if a < range_old.end && b < range_new.end {
            steps.push(same(old, new, a, b));
        }
        (i, j) = (a + 1, b + 1);
    }
    out.extend(joined(old, steps));
}

/// The steps `steps` of one segment with each run of steps that stay between two changes
/// joined into the changes when it is short and holds only bridging tokens: its tokens go and
/// come again, with the deletions of the joined change before its insertions.
fn joined(old: &[Token], steps: Vec<Step>) -> Vec<Step> {
    let mut groups: Vec<Vec<Step>> = Vec::new();
    for step in steps {
        match groups.last_mut() {
            Some(group)
                if group
                    .first()
                    .is_some_and(|first| first.is_change() == step.is_change()) =>
            {
                group.push(step);
            }
            _ => groups.push(vec![step]),
        }
    }
    let mut out: Vec<Vec<Step>> = Vec::new();
    let mut groups = groups.into_iter().peekable();
    while let Some(group) = groups.next() {
        let joins = !out.is_empty()
            && groups.peek().is_some()
            && group.first().is_some_and(|first| !first.is_change())
            && bridging(old, &group);
        if joins
            && let Some(before) = out.pop()
            && let Some(after) = groups.next()
        {
            out.push(change_of(&before, &group, &after));
        } else {
            out.push(group);
        }
    }
    out.into_iter().flatten().collect()
}

/// Whether the steps `group`, which all stay, are few and hold only spaces, marks and short
/// words.
fn bridging(old: &[Token], group: &[Step]) -> bool {
    group.len() <= MAX_BRIDGE
        && group.iter().all(|step| {
            let (Step::Same(i, _) | Step::Format(i, _)) = *step else {
                return false;
            };
            old.get(i).is_some_and(bridges)
        })
}

/// Whether the token `token` may join two changes around it.
fn bridges(token: &Token) -> bool {
    match token.kind {
        Kind::Space | Kind::Mark => true,
        Kind::Word => BRIDGE_WORDS.contains(&token.text.to_lowercase().as_str()),
        Kind::Anchor | Kind::Start | Kind::End => false,
    }
}

/// One change of the steps of `parts`: each original token that they hold goes, then each
/// revised one comes, in order.
fn change_of(before: &[Step], group: &[Step], after: &[Step]) -> Vec<Step> {
    let all = || before.iter().chain(group).chain(after).copied();
    let gone = all().filter_map(|step| match step {
        Step::Same(i, _) | Step::Format(i, _) | Step::Del(i) => Some(Step::Del(i)),
        Step::Ins(_) => None,
    });
    let come = all().filter_map(|step| match step {
        Step::Same(_, j) | Step::Format(_, j) | Step::Ins(j) => Some(Step::Ins(j)),
        Step::Del(_) => None,
    });
    gone.chain(come).collect()
}

#[cfg(test)]
mod tests;
