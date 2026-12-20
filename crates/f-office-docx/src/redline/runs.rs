//! The plan of the runs of one paired paragraph: the action of each piece of a run that does not
//! stay, and the new content before or after a piece, from which the writer writes each run
//! again as the runs of its pieces ([`super::write::Piece`]).

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use f_office_xml::{Document as XmlDoc, NodeId, XmlPart};

use super::story::is_marker;
use super::text;
use super::write::{Action, Piece};
use crate::ns::W;

/// The place of new content at a piece of a run: a place in the text of a `w:t` element as the
/// layout reads it, or before or after another child of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Spot {
    Text(usize),
    Before,
    After,
}

/// What the runs of one paragraph become.
#[derive(Default)]
pub(super) struct RunPlan {
    /// The actions of ranges of the text of `w:t` elements as the layout reads it, by the
    /// element.
    texts: HashMap<NodeId, Vec<(Range<usize>, Action)>>,
    /// The actions of the other children of runs.
    elements: HashMap<NodeId, Action>,
    /// New content at places of the children of runs.
    new: BTreeMap<(NodeId, Spot), String>,
}

impl RunPlan {
    /// Gives the range `range` of the text of the `w:t` element `node` the action `action`.
    pub(super) fn text(&mut self, node: NodeId, range: Range<usize>, action: Action) {
        self.texts.entry(node).or_default().push((range, action));
    }

    /// Gives the child `node` of a run the action `action`.
    pub(super) fn element(&mut self, node: NodeId, action: Action) {
        self.elements.insert(node, action);
    }

    /// The action of the child `node` of a run that is no `w:t`.
    pub(super) fn action(&self, node: NodeId) -> Option<&Action> {
        self.elements.get(&node)
    }

    /// Puts `markup` at the place `spot` of the child `node` of a run, after what the plan put
    /// there before.
    pub(super) fn insert(&mut self, node: NodeId, spot: Spot, markup: &str) {
        self.new.entry((node, spot)).or_default().push_str(markup);
    }

    /// Whether the plan changes the run `run`.
    pub(super) fn touches(&self, doc: &XmlDoc, run: NodeId) -> bool {
        doc.child_elements(run).any(|child| {
            self.texts.contains_key(&child)
                || self.elements.contains_key(&child)
                || self
                    .new
                    .range((child, Spot::Text(0))..=(child, Spot::After))
                    .next()
                    .is_some()
        })
    }

    /// The pieces of the run `run` of the part as read as the plan writes it.
    pub(super) fn pieces(&self, part: &XmlPart, run: NodeId) -> Vec<Piece> {
        let doc = part.original();
        let mut out = Vec::new();
        for &child in doc.children(run) {
            if doc.is(child, W, "rPr") {
                continue;
            }
            if doc.is(child, W, "t") {
                self.text_pieces(part, child, &mut out);
                continue;
            }
            self.push_new(child, Spot::Before, &mut out);
            let held = self.elements.get(&child).cloned();
            let follows = doc.element(child).is_none() || is_marker(doc, child);
            let action = held.unwrap_or(if follows {
                Action::Follow
            } else {
                Action::Keep
            });
            out.push(Piece::Child {
                node: child,
                range: None,
                action,
            });
            self.push_new(child, Spot::After, &mut out);
        }
        out
    }

    fn push_new(&self, node: NodeId, spot: Spot, out: &mut Vec<Piece>) {
        if let Some(markup) = self.new.get(&(node, spot)) {
            out.push(Piece::New(markup.clone()));
        }
    }

    /// Pushes the pieces of the `w:t` element `node`: each range of its text of one action
    /// between two places of new content, and the new content at each place. An element whose
    /// text reads as nothing is one piece that takes the action of the piece before it.
    fn text_pieces(&self, part: &XmlPart, node: NodeId, out: &mut Vec<Piece>) {
        let len = text::read(part, node).text.len();
        let ranges = self.texts.get(&node).map_or_default(Vec::as_slice);
        let action_at = |at: usize| {
            (ranges.iter())
                .find(|(range, _)| range.start <= at && at < range.end)
                .map_or(Action::Keep, |(_, action)| action.clone())
        };
        let mut cuts: Vec<usize> = vec![0, len];
        cuts.extend(
            ranges
                .iter()
                .flat_map(|(range, _)| [range.start, range.end]),
        );
        cuts.extend(
            (self.new.range((node, Spot::Text(0))..(node, Spot::Before))).filter_map(
                |((_, spot), _)| match spot {
                    Spot::Text(at) => Some(*at),
                    Spot::Before | Spot::After => None,
                },
            ),
        );
        cuts.retain(|&at| at <= len);
        cuts.sort_unstable();
        cuts.dedup();
        let mut held: Option<(Range<usize>, Action)> = None;
        for pair in cuts.windows(2) {
            let (Some(&from), Some(&to)) = (pair.first(), pair.get(1)) else {
                continue;
            };
            let new = self.new.get(&(node, Spot::Text(from)));
            let action = action_at(from);
            let joins = new.is_none() && held.as_ref().is_some_and(|(_, last)| *last == action);
            if let (Some((range, _)), true) = (&mut held, joins) {
                range.end = to;
            } else {
                push_text(node, held.take(), out);
                if let Some(markup) = new {
                    out.push(Piece::New(markup.clone()));
                }
                held = Some((from..to, action));
            }
        }
        push_text(node, held, out);
        if let Some(markup) = self.new.get(&(node, Spot::Text(len))).filter(|_| len > 0) {
            out.push(Piece::New(markup.clone()));
        }
        if len == 0 {
            out.push(Piece::Child {
                node,
                range: Some(0..0),
                action: Action::Follow,
            });
            self.push_new(node, Spot::Text(0), out);
        }
    }
}

/// Pushes the piece of the range `held` of the text of the `w:t` element `node`, if any.
fn push_text(node: NodeId, held: Option<(Range<usize>, Action)>, out: &mut Vec<Piece>) {
    if let Some((range, action)) = held.filter(|(range, _)| !range.is_empty()) {
        out.push(Piece::Child {
            node,
            range: Some(range),
            action,
        });
    }
}
