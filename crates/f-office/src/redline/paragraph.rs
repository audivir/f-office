//! The comparison of two paired paragraphs: the steps of their tokens ([`steps`]) written into
//! the runs of the original as deletions, insertions and changes of format, their own
//! properties, the text boxes of their aligned pictures and shapes, which compare as stories of
//! their own, and the notes of their note references.

use std::collections::HashSet;
use std::ops::Range;

use f_office_xml::NodeId;

use super::W_NS;
use super::compare::{Compare, Note, children_markup, needed};
use super::inline::{Step, steps};
use super::marked::{Mark, Marker, declaration, in_run, tags};
use super::runs::{RunPlan, Spot};
use super::story::{
    Atom, Format, Kind, OTHER_PARAGRAPH_PROPERTIES, Paragraph, Token, run_properties,
};
use super::write::Action;

impl Compare<'_, '_, '_> {
    /// Compares the paired paragraphs `old` and `new`; the paragraph mark of `old` changes as
    /// `mark` when given: a mark that goes keeps the properties of `old`, and one that comes
    /// takes those of `new`.
    pub(super) fn paragraph(&mut self, old: &Paragraph, new: &Paragraph, mark: Option<Mark>) {
        let steps = steps(&old.tokens, &new.tokens);
        self.anchors(old, new, &steps);
        if steps.iter().any(|step| !matches!(step, Step::Same(..))) {
            self.runs(old, new, &steps);
        }
        let markup = match mark {
            Some(Mark::Deleted) => {
                let ppr = self.old.doc().child(old.node, W_NS, "pPr");
                let mut marker = self.marker_old();
                let change = marker.marks.empty(marker.names, "del");
                marker.with_mark(ppr, &change)
            }
            Some(mark) => {
                let change = (self.shared.marks).empty(&self.names, mark.local());
                self.properties_markup(old, new, Some(&change))
            }
            None if old.properties != new.properties => self.properties_markup(old, new, None),
            None => return,
        };
        self.put_properties(old.node, markup);
    }

    /// Puts the properties `markup` in place of those of the original's paragraph `paragraph`.
    fn put_properties(&mut self, paragraph: NodeId, markup: String) {
        match self.old.doc().child(paragraph, W_NS, "pPr") {
            Some(ppr) => self.edits.replace(ppr, markup),
            None => self.edits.first(paragraph, &markup),
        }
    }

    /// The properties of the revised paragraph `new` for the original paragraph `old`, with a
    /// record of the original's own when they differ, and the properties of its mark, with the
    /// change `mark` of the mark first when given, and of its section.
    pub(super) fn properties_markup(
        &mut self,
        old: &Paragraph,
        new: &Paragraph,
        mark: Option<&str>,
    ) -> String {
        let (old_doc, new_doc) = (self.old.doc(), self.new.doc());
        let ppr = old_doc.child(old.node, W_NS, "pPr");
        let new_ppr = new_doc.child(new.node, W_NS, "pPr");
        let own = base_properties(self.new.part, new_ppr);
        let child = |local: &str| ppr.and_then(|ppr| old_doc.child(ppr, W_NS, local));
        let mut tail = match (mark, child("rPr")) {
            (Some(change), rpr) => self.marker_old().mark_properties(rpr, change),
            (None, rpr) => rpr.map_or_default(|rpr| self.marker_old().copy(rpr)),
        };
        if let Some(sect_pr) = child("sectPr") {
            tail.push_str(&self.marker_old().copy(sect_pr));
        }
        let record = if old.properties == new.properties {
            String::new()
        } else {
            self.properties_record(old)
        };
        let declarations: String = (new_ppr
            .map_or_default(|node| needed(new_doc, node, &self.scope, false)))
        .iter()
        .map(declaration)
        .collect();
        let w = &self.names.prefix;
        let (open, close) = ppr.map_or_else(
            || (format!("<{w}pPr>"), format!("</{w}pPr>")),
            |ppr| tags(self.old.part, ppr),
        );
        let open = match open.strip_suffix('>') {
            Some(head) => format!("{head}{declarations}>"),
            None => open,
        };
        format!("{open}{own}{tail}{record}{close}")
    }

    /// The properties of the revised paragraph `new` as they are, with a record of the original
    /// paragraph `old`'s own (`w:pPrChange`), for the paragraph that takes the mark of `old`.
    pub(super) fn revised_properties(&mut self, old: &Paragraph, new: &Paragraph) -> String {
        let record = self.properties_record(old);
        let Some(ppr) = self.new.doc().child(new.node, W_NS, "pPr") else {
            let w = &self.names.prefix;
            return format!("<{w}pPr>{record}</{w}pPr>");
        };
        let (open, close) = tags(self.new.part, ppr);
        let inner: String = (self.new.doc().children(ppr).iter())
            .filter_map(|&child| super::markup::slice(self.new.part, child))
            .collect();
        format!("{open}{inner}{record}{close}")
    }

    /// The record of the own properties of the original paragraph `old` (`w:pPrChange`).
    fn properties_record(&mut self, old: &Paragraph) -> String {
        let ppr = self.old.doc().child(old.node, W_NS, "pPr");
        let saved = base_properties(self.old.part, ppr);
        let w = self.names.prefix.clone();
        (self.shared.marks).wrap(
            &self.names,
            "pPrChange",
            &format!("<{w}pPr>{saved}</{w}pPr>"),
        )
    }

    /// Compares the text boxes of each aligned element of `old` and `new`, and pairs the notes
    /// of their aligned note references; records the notes of the references that go and the
    /// content controls that go.
    fn anchors(&mut self, old: &Paragraph, new: &Paragraph, steps: &[Step]) {
        for step in steps {
            match *step {
                Step::Same(i, j) => {
                    if let (Some(a), Some(b)) = (old.tokens.get(i), new.tokens.get(j)) {
                        self.aligned_anchor(a, b);
                    }
                }
                Step::Del(i) => {
                    if let Some(token) = old.tokens.get(i) {
                        self.gone(token);
                    }
                }
                Step::Format(..) | Step::Ins(_) => {}
            }
        }
    }

    /// Records what the original's token `token` takes away: the note of its reference, and
    /// the content control that it starts.
    fn gone(&mut self, token: &Token) {
        let doc = self.old.doc();
        if let Some((endnote, old)) = token.note(doc) {
            self.notes.push(Note::Deleted { endnote, old });
        }
        if token.kind == Kind::Start
            && let Some(container) = token.container()
            && doc.is(container, W_NS, "sdt")
        {
            self.dropped.push(container);
        }
    }

    /// Compares the text boxes of the aligned tokens `a` and `b`, and pairs their notes.
    fn aligned_anchor(&mut self, a: &Token, b: &Token) {
        if a.kind != Kind::Anchor {
            return;
        }
        let (old_doc, new_doc) = (self.old.doc(), self.new.doc());
        if let (Some((endnote, one)), Some((_, two))) = (a.note(old_doc), b.note(new_doc)) {
            self.notes.push(Note::Paired {
                endnote,
                old: one,
                new: two,
            });
        }
        let boxes: Vec<(NodeId, NodeId)> =
            a.boxes(old_doc).into_iter().zip(b.boxes(new_doc)).collect();
        for (one, two) in boxes {
            let old_blocks = self.old.source.blocks(one);
            let new_blocks = self.new.source.blocks(two);
            self.blocks(&old_blocks, &new_blocks, one, false);
        }
    }

    /// Writes the steps `steps` of the tokens of `old` to those of `new` into the runs of
    /// `old`.
    fn runs(&mut self, old: &Paragraph, new: &Paragraph, steps: &[Step]) {
        let mut plan = RunPlan::default();
        let mut previous: Option<Atom> = None;
        for chunk in chunks(steps) {
            match steps.get(chunk.start).copied() {
                Some(Step::Ins(_)) => {
                    let tokens: Vec<&Token> = (steps.get(chunk.clone()).unwrap_or_default().iter())
                        .filter_map(|step| match *step {
                            Step::Ins(j) => new.tokens.get(j),
                            _ => None,
                        })
                        .collect();
                    let next = next_atom(old, steps.get(chunk.end..).unwrap_or_default());
                    let at = (previous.as_ref(), next.as_ref());
                    self.insert(&tokens, at, (old.node, new.node), &mut plan);
                }
                Some(step) => previous = self.step(old, new, step, &mut plan).or(previous),
                None => {}
            }
        }
        self.write_runs(old, &plan);
    }

    /// Plans the step `step` of an original token, which stays, changes its format or goes;
    /// gives the token's last atom.
    fn step(
        &mut self,
        old: &Paragraph,
        new: &Paragraph,
        step: Step,
        plan: &mut RunPlan,
    ) -> Option<Atom> {
        let i = match step {
            Step::Same(i, _) => i,
            Step::Format(i, j) => {
                self.format(old.tokens.get(i)?, new.tokens.get(j)?, plan);
                i
            }
            Step::Del(i) => {
                mark_token(old.tokens.get(i)?, &Action::Delete, plan);
                i
            }
            Step::Ins(_) => return None,
        };
        old.tokens.get(i)?.atoms.last().cloned()
    }

    /// Plans the change of the format of the original token `token` to that of the revised
    /// token `revised`.
    fn format(&mut self, token: &Token, revised: &Token, plan: &mut RunPlan) {
        let mut cuts: Vec<(Range<usize>, &Format)> = Vec::new();
        let mut offset = 0;
        for format in &revised.formats {
            cuts.push((offset..offset + format.len, format));
            offset += format.len;
        }
        let mut at = 0;
        for atom in &token.atoms {
            if let Atom::Text { run, node, range } = atom {
                let own = run_properties(self.old.doc(), *run);
                for (cut, format) in &cuts {
                    let from = cut.start.max(at);
                    let to = cut.end.min(at + range.len());
                    if from < to && own != format.properties {
                        let piece = (range.start + from - at)..(range.start + to - at);
                        let properties = self.new_properties(*run, format.run);
                        plan.text(*node, piece, Action::Format(properties));
                    }
                }
                at += range.len();
            }
        }
    }

    /// The properties of the revised run `new_run` for the original run `run`, with a record
    /// of the run's own.
    fn new_properties(&mut self, run: NodeId, new_run: NodeId) -> String {
        let w = self.names.prefix.clone();
        let old_rpr = self.old.doc().child(run, W_NS, "rPr");
        let new_rpr = self.new.doc().child(new_run, W_NS, "rPr");
        let saved = children_markup(self.old.part, old_rpr, "rPrChange");
        let own = children_markup(self.new.part, new_rpr, "rPrChange");
        let declarations: String = (new_rpr
            .map_or_default(|node| needed(self.new.doc(), node, &self.scope, false)))
        .iter()
        .map(declaration)
        .collect();
        let record = (self.shared.marks).wrap(
            &self.names,
            "rPrChange",
            &format!("<{w}rPr>{saved}</{w}rPr>"),
        );
        format!("<{w}rPr{declarations}>{own}{record}</{w}rPr>")
    }

    /// Plans the insertion of the revised tokens `tokens` of the revised paragraph `paragraphs.1`
    /// after the original atom `previous`, else before the atom `next`, else last in the
    /// original paragraph `paragraphs.0`.
    fn insert(
        &mut self,
        tokens: &[&Token],
        (previous, next): (Option<&Atom>, Option<&Atom>),
        (paragraph, revised): (NodeId, NodeId),
        plan: &mut RunPlan,
    ) {
        let declarations = needed(self.new.doc(), revised, &self.scope, true);
        let mut marker = Marker {
            part: self.new.part,
            names: &self.names,
            marks: &mut self.shared.marks,
            declarations: &declarations,
            subs: None,
        };
        let markup = marker.runs(tokens, Mark::Inserted);
        if markup.is_empty() {
            return;
        }
        let markup = self.carried(markup);
        match (previous, next) {
            (Some(atom), _) => self.place(atom, true, &markup, plan),
            (None, Some(atom)) => self.place(atom, false, &markup, plan),
            (None, None) => self.edits.last(paragraph, &markup),
        }
    }

    /// Plans `markup` after the atom `atom` when `after`, else before it.
    fn place(&mut self, atom: &Atom, after: bool, markup: &str, plan: &mut RunPlan) {
        match (atom, after) {
            (Atom::Text { node, range, .. }, true) => {
                plan.insert(*node, Spot::Text(range.end), markup);
            }
            (Atom::Text { node, range, .. }, false) => {
                plan.insert(*node, Spot::Text(range.start), markup);
            }
            (Atom::Element { run: Some(_), node }, true) => plan.insert(*node, Spot::After, markup),
            (Atom::Element { run: Some(_), node }, false) => {
                plan.insert(*node, Spot::Before, markup);
            }
            (Atom::Element { run: None, node }, true) => self.edits.after(*node, markup),
            (Atom::Element { run: None, node }, false) => self.edits.before(*node, markup),
            (Atom::Start { content, .. }, true) => self.edits.first(*content, markup),
            (Atom::Start { container, .. }, false) => self.edits.before(*container, markup),
            (Atom::End { container, .. }, true) => self.edits.after(*container, markup),
            (Atom::End { content, .. }, false) => self.edits.last(*content, markup),
        }
    }

    /// Writes the runs of `old` that `plan` changes again, and marks its other elements that
    /// go.
    fn write_runs(&mut self, old: &Paragraph, plan: &RunPlan) {
        let doc = self.old.doc();
        let mut seen: HashSet<NodeId> = HashSet::new();
        let mut runs: Vec<NodeId> = Vec::new();
        for atom in old.tokens.iter().flat_map(|token| &token.atoms) {
            match atom {
                Atom::Text { run, .. } | Atom::Element { run: Some(run), .. } => {
                    if seen.insert(*run) {
                        runs.push(*run);
                    }
                }
                Atom::Element { run: None, node } => {
                    if plan.action(*node) == Some(&Action::Delete) {
                        let copied = self.marker_old().copy(*node);
                        let markup = in_run(doc, *node, &self.names, &copied);
                        let deleted = self.shared.marks.wrap(&self.names, "del", &markup);
                        self.edits.replace(*node, deleted);
                    }
                }
                Atom::Start { .. } | Atom::End { .. } => {}
            }
        }
        for run in runs {
            if plan.touches(doc, run) {
                self.edits.run(run, plan.pieces(doc, run));
            }
        }
    }
}

/// The chunks of `steps`: each run of insertions as one chunk, and each other step as one.
fn chunks(steps: &[Step]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let inserts = matches!(step, Step::Ins(_));
        let joins = inserts
            && out.last().is_some_and(|last| {
                last.end == index && matches!(steps.get(last.start), Some(Step::Ins(_)))
            });
        match out.last_mut() {
            Some(last) if joins => last.end = index + 1,
            _ => out.push(index..index + 1),
        }
    }
    out
}

/// Gives each atom of the original token `token` the action `action`.
fn mark_token(token: &Token, action: &Action, plan: &mut RunPlan) {
    for atom in &token.atoms {
        match atom {
            Atom::Text { node, range, .. } => plan.text(*node, range.clone(), action.clone()),
            Atom::Element { node, .. } => plan.element(*node, action.clone()),
            Atom::Start { .. } | Atom::End { .. } => {}
        }
    }
}

/// The first atom of the original tokens of the steps `steps`.
fn next_atom(paragraph: &Paragraph, steps: &[Step]) -> Option<Atom> {
    steps.iter().find_map(|step| match *step {
        Step::Same(i, _) | Step::Format(i, _) | Step::Del(i) => {
            paragraph.tokens.get(i)?.atoms.first().cloned()
        }
        Step::Ins(_) => None,
    })
}

/// The paragraph's own properties among the properties `ppr` of `part`: all but the properties
/// of its mark, its section and a record of a change.
fn base_properties(part: &f_office_xml::XmlPart, ppr: Option<NodeId>) -> String {
    let doc = part.original();
    (ppr.into_iter())
        .flat_map(|node| doc.children(node).iter().copied())
        .filter(|&child| {
            !OTHER_PARAGRAPH_PROPERTIES
                .iter()
                .any(|local| doc.is(child, W_NS, local))
        })
        .filter_map(|child| super::markup::slice(part, child))
        .collect()
}
