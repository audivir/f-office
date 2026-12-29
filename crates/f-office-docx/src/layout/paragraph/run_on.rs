//! Run-on paragraphs. A paragraph that shows something and whose paragraph mark is hidden, a
//! run-on lead, does not end at its mark: when the paragraph after it shows more than spaces,
//! that paragraph's text goes on on the lead's last line, and the two lay out as one run-on
//! paragraph. The run-on paragraph starts with the lead's space before, list label, and indents
//! and alignment on its first line, and ends with the line spacing and the space after of the
//! paragraph that the lead runs on into. From compatibility mode 15 on, its other lines take the
//! lead's indents and alignment too; before it, they take those of that paragraph.

use std::rc::Rc;

use crate::body::Paragraph;
use crate::numbering::Label;
use crate::props::{ParaProps, RunProps};

use super::super::{Layout, Resolved};

/// Where a paragraph stands among run-on paragraphs.
#[derive(Clone)]
pub(in crate::layout) enum RunOn {
    /// The paragraph lays out alone.
    Alone,
    /// The paragraph is a run-on lead: it lays out at the start of the run-on paragraph after
    /// it, and takes no room of its own.
    Lead,
    /// The paragraph ends a run-on paragraph, whose leads lay out with it.
    Joined(Box<Joined>),
}

/// What a run-on paragraph keeps of its leads.
#[derive(Clone)]
pub(in crate::layout) struct Joined {
    /// The properties of the first line where they differ from those of the other lines: the
    /// paragraph's properties with the indents and the alignment of its first lead, when only
    /// the first line takes them.
    first_line: Option<ParaProps>,
    /// For each lead, the index of the run after its last run in the run-on paragraph, and the
    /// run properties of its paragraph style, which its runs start from.
    bases: Vec<(usize, RunProps)>,
    /// The properties of the first lead's paragraph mark, which its list label takes, shown.
    label_mark: RunProps,
    /// The leads and the paragraph itself as the document has them, each with its list label:
    /// the record of styled text notes them one by one.
    parts: Vec<(Paragraph, Option<Label>)>,
}

impl Resolved {
    /// Returns `self`, or a clone with paragraph indents cleared when `dropped` is true (a
    /// display equation whose unbreakable part outgrew its indents).
    pub(in crate::layout) fn without_indents_if(
        &self,
        dropped: bool,
    ) -> std::borrow::Cow<'_, Self> {
        if !dropped {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut copy = self.clone();
        super::super::Layout::clear_indents(std::rc::Rc::make_mut(&mut copy.props));
        std::borrow::Cow::Owned(copy)
    }

    /// Whether the paragraph is a run-on lead, which takes no room of its own.
    pub(in crate::layout) fn runs_on(&self) -> bool {
        matches!(self.run_on, RunOn::Lead)
    }

    /// The properties of the first line of a run-on paragraph, where they differ from those of
    /// its other lines.
    pub(in crate::layout) fn first_line_props(&self) -> Option<&ParaProps> {
        match &self.run_on {
            RunOn::Joined(joined) => joined.first_line.as_ref(),
            RunOn::Alone | RunOn::Lead => None,
        }
    }

    /// The properties of a line of the paragraph, its first when `first`, where `props` are the
    /// paragraph's: the first line of a run-on paragraph can take the indents and the alignment
    /// of its lead.
    pub(in crate::layout) fn line_props<'a>(
        &'a self,
        props: &'a ParaProps,
        first: bool,
    ) -> &'a ParaProps {
        self.first_line_props().filter(|_| first).unwrap_or(props)
    }

    /// For each run-on lead of the paragraph, the index of the run after its last run, and the
    /// run properties that its runs start from.
    pub(in crate::layout) fn lead_bases(&self) -> &[(usize, RunProps)] {
        match &self.run_on {
            RunOn::Joined(joined) => &joined.bases,
            RunOn::Alone | RunOn::Lead => &[],
        }
    }

    /// The properties of the mark that the list label of a run-on paragraph takes: its first
    /// lead's.
    pub(in crate::layout) fn label_mark(&self) -> Option<&RunProps> {
        match &self.run_on {
            RunOn::Joined(joined) => Some(&joined.label_mark),
            RunOn::Alone | RunOn::Lead => None,
        }
    }
}

/// The run properties that the run at `place` of a paragraph starts from: those of the
/// paragraph style of the run-on lead that holds it, from `bases`, or else `own`.
pub(in crate::layout) fn run_base<'a>(
    own: &'a RunProps,
    bases: &'a [(usize, RunProps)],
    place: usize,
) -> &'a RunProps {
    bases
        .iter()
        .find(|(end, _)| place < *end)
        .map_or(own, |(_, base)| base)
}

impl Layout<'_> {
    /// Joins each run of run-on leads of `paragraphs` to the paragraph after it, and gives the
    /// run-on paragraphs by their index: each holds the runs of its leads and then its own, and
    /// layout reads it in place of the paragraph there. Each lead's entry of `resolved` then
    /// says that it takes no room, and the joined paragraph's entry has the properties of the
    /// run-on paragraph.
    pub(in crate::layout) fn join_run_ons(
        &self,
        paragraphs: &[&Paragraph],
        resolved: &mut [Resolved],
    ) -> Vec<(usize, Paragraph)> {
        let leads: Vec<bool> = (0..paragraphs.len())
            .map(|index| self.runs_on_next(paragraphs, resolved, index))
            .collect();
        let mut joined = Vec::new();
        let mut first = None;
        for (index, &lead) in leads.iter().enumerate() {
            if lead
                || (first.is_some()
                    && super::paragraph_at(paragraphs, resolved, index)
                        .is_some_and(|(paragraph, r)| self.is_empty_hidden_mark(paragraph, r)))
            {
                first.get_or_insert(index);
                continue;
            }
            if let Some(first) = first.take()
                && let Some(paragraph) = self.join_run_on(paragraphs, resolved, (first, index))
            {
                joined.push((index, paragraph));
            }
        }
        joined
    }

    /// Whether the paragraph at `index` is a run-on lead: it shows something and its mark is
    /// hidden, the paragraph after it (skipping empty paragraphs whose marks are hidden) shows
    /// more than spaces, and neither is in a frame.
    fn runs_on_next(&self, paragraphs: &[&Paragraph], resolved: &[Resolved], index: usize) -> bool {
        let Some((lead, lead_resolved)) = super::paragraph_at(paragraphs, resolved, index) else {
            return false;
        };
        if !self.mark_hidden(lead_resolved)
            || self.runs_show_nothing(lead, lead_resolved, false)
            || lead_resolved.props.frame.is_some()
        {
            return false;
        }
        let mut next_index = index + 1;
        while let Some((mid, mid_resolved)) = super::paragraph_at(paragraphs, resolved, next_index)
        {
            if self.is_empty_hidden_mark(mid, mid_resolved) {
                next_index += 1;
            } else {
                break;
            }
        }
        let Some((next, next_resolved)) = super::paragraph_at(paragraphs, resolved, next_index)
        else {
            return false;
        };
        !self.runs_show_nothing(next, next_resolved, true) && next_resolved.props.frame.is_none()
    }

    /// Joins the run-on leads at `first..index` to the paragraph at `index`, and gives the
    /// run-on paragraph.
    fn join_run_on(
        &self,
        paragraphs: &[&Paragraph],
        resolved: &mut [Resolved],
        (first, index): (usize, usize),
    ) -> Option<Paragraph> {
        let parts = paragraphs.get(first..=index)?;
        let (lead_props, lead_label, lead_shift, label_mark) = {
            let lead = resolved.get(first)?;
            let mut label_mark = self.mark_props(&lead.run, &lead.props);
            label_mark.hidden = None;
            (
                ParaProps::clone(&lead.props),
                lead.label.clone(),
                lead.label_shift,
                label_mark,
            )
        };
        let mut labels = Vec::new();
        let mut bases = Vec::new();
        let mut end = 0;
        for (paragraph, lead) in parts.iter().zip(resolved.get_mut(first..index)?) {
            end += paragraph.runs.len();
            bases.push((end, RunProps::clone(&lead.run)));
            labels.push(lead.label.as_deref().cloned());
            lead.run_on = RunOn::Lead;
        }
        let own = resolved.get_mut(index)?;
        labels.push(own.label.take().map(|label| *label));
        // The run-on paragraph starts with its lead's space before and ends with its own line
        // spacing and space after.
        let mut whole = ParaProps::clone(&own.props);
        whole.before = lead_props.before;
        whole.before_lines = lead_props.before_lines;
        whole.before_auto = lead_props.before_auto;
        whole.page_break_before = lead_props.page_break_before;
        // A paragraph mark hidden inside a field code joins onto the following paragraph while
        // keeping the following paragraph's indentation, alignment, and tab stops. A vanished
        // style-separator mark takes those from the lead paragraph instead.
        let (props, first_line) = if lead_props.flags().field_code_mark {
            (whole, None)
        } else {
            let mut opening = whole.clone();
            opening.indent_left = lead_props.indent_left;
            opening.indent_right = lead_props.indent_right;
            opening.indent_first = lead_props.indent_first;
            opening.alignment = lead_props.alignment;
            opening.kashidas = lead_props.kashidas;
            opening.tabs = lead_props.tabs;
            if self.settings.mode_rules.lead_sets_every_line() {
                (opening, None)
            } else {
                let differs = opening != whole;
                (whole, differs.then_some(opening))
            }
        };
        own.props = Rc::new(props);
        own.label = lead_label;
        own.label_shift = lead_shift;
        own.run_on = RunOn::Joined(Box::new(Joined {
            first_line,
            bases,
            label_mark,
            parts: parts.iter().map(|&part| part.clone()).zip(labels).collect(),
        }));
        let last = parts.last()?;
        Some(Paragraph {
            id: last.id,
            props: last.props.clone(),
            runs: parts
                .iter()
                .flat_map(|part| part.runs.iter().cloned())
                .collect(),
            source: last.source.clone(),
        })
    }

    /// Notes the paragraph `paragraph` in the record of styled text for one of its lines, the
    /// first when `first`. A run-on paragraph notes its leads on its first line, each as the
    /// document has it, and then the paragraph itself as the document has it.
    pub(in crate::layout) fn note_styled_parts(
        &mut self,
        paragraph: &Paragraph,
        resolved: &Resolved,
        first: bool,
    ) {
        let RunOn::Joined(joined) = &resolved.run_on else {
            self.note_styled(paragraph, resolved.label.as_deref());
            return;
        };
        let count = joined.parts.len();
        for (index, (part, label)) in joined.parts.iter().enumerate() {
            if first || index + 1 == count {
                self.note_styled(part, label.as_ref());
            }
        }
    }
}
