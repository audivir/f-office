//! Office Math (`m:oMath` and `m:oMathPara`) reader: a two-phase pipeline that first parses
//! OMML elements into typed [`atoms::ParsedEquation`] / [`atoms::MathPart`] trees with no spacing
//! decisions (Phase 1, this module), and then runs one linear spacing-and-emission pass over those
//! atoms ([`spacing`], Phase 2) to produce [`Run`]s.

use f_office_xml::enumeration::{Values, another, own};
use f_office_xml::{Document, NodeId};

use f_office_units::Length;

use crate::body::{
    BarSide, BaseBox, BorderBoxFlags, CellJustification, ColumnSpacing, Content, DEFAULT_ACCENT,
    DEFAULT_GROUP_CHR, GridKind, GroupChrPlacement, LimitSide, MatrixBase, MatrixMark,
    MatrixSettings, PhantomZeros, PreBaseBoxes, RowSpacing, Run, RunWrapper, ScriptMark,
    read_break, read_symbol_char,
};
use crate::ns::{M, W};
use crate::on_off;
use crate::props::{
    Alignment, FontRef, LIMIT_LOCATION, Limit, LimitPlace, MathScript, MathStep, MathStyle,
    RunProps,
};
use crate::reader::PartReader;
use crate::reader::settings::NaryPart;
use crate::warnings::Feature;

mod atoms;
mod classes;
mod spacing;

pub(crate) use atoms::ParsedEquation;
pub(crate) use classes::{drops_italic_correction, ordinary};
pub(crate) use spacing::{EquationChain, emit_equation};

use atoms::{
    AccentAtom, BarAtom, BorderBoxAtom, ChangeSpan, ControlStyle, DelimiterAtom, EquationKind,
    FractionAtom, FractionKind, FunctionAtom, GridAtom, GroupChrAtom, LetterStyle, Letters,
    LimitAtom, MathAlphabet, MathBoxAtom, MathItem, MathPart, MathRunAtom, NaryAtom, NaryLayout,
    PhantomAtom, PreScriptAtom, RadicalAtom, ScriptAtom, ScriptChild, ScriptParts, ScriptedPart,
    StructureAtom, StructureKind, SubSupParts, math_props, run_with_style,
};
use classes::operator_class;

/// The font that Word draws equations in.
pub(crate) const MATH_FONT: &str = "Cambria Math";

/// The space on each side of a binary operator: 4/18 em, the width of the no-break space
/// (`U+00A0`) in Cambria Math (454 of 2048 font units, where 4/18 em is 455.11).
pub(crate) const OPERATOR_SPACE: char = '\u{00A0}';

/// The extra space on each side of a relation, over [`OPERATOR_SPACE`]: 1/18 em, the hair space
/// (`U+200A`, 114 units of Cambria Math where 1/18 em is 113.78), making 5/18 em in all.
pub(crate) const HAIR_SPACE: char = '\u{200A}';

/// The thin space (`U+2009`, 341 units of Cambria Math, 3/18 em) that Word puts around an n-ary
/// operator, between a function's name and its argument, around fractions, and after punctuation.
pub(crate) const THIN_SPACE: char = '\u{2009}';

/// The half-em en quad (`U+2000`, EN QUAD, 1/2 em) inserted in text style when a comma in a math
/// run is followed by exactly two ASCII spaces before more content.
pub(crate) const EN_QUAD: char = '\u{2000}';

/// The one-em quad (`U+2001`, EM QUAD, 1 em); two quads form the 2 em clause space inserted in
/// display style when a comma in a math run is followed by exactly two ASCII spaces before more
/// content.
pub(crate) const EM_QUAD: char = '\u{2001}';

/// The prime, which Word draws for an apostrophe of a math run that is not normal text, with
/// the glyph of its script level.
const PRIME: char = '\u{2032}';

/// The sign that starts the equation number of a row of an equation array.
pub(crate) const NUMBER_SIGN: char = '#';

/// The fraction slash (`U+2044`) drawn between the numerator and the denominator of a linear or
/// skewed fraction.
const FRACTION_SLASH: &str = "\u{2044}";

/// Default grouping character when `m:chr` is omitted and `m:pos="top"`: top curly bracket (`⏞`).
const DEFAULT_TOP_GROUP_CHR: char = '\u{23DE}';

/// Parses an equation (`m:oMath`) or display container (`m:oMathPara`) into a [`ParsedEquation`]
/// ready for Phase 2 spacing and emission ([`emit_equation`]).
pub(crate) fn parse(reader: &mut PartReader, node: NodeId, script: MathScript) -> ParsedEquation {
    let script = script
        .with_small_frac(reader.small_frac())
        .with_binary_break(reader.math_display().binary_break);
    let kind = if reader.doc.is(node, M, "oMath") {
        EquationKind::Inline
    } else {
        EquationKind::Container
    };
    let mut part = parse_part(reader, node, script, None, false);
    place_border_edges(&mut part);
    apply_equation_style(&mut part);
    ParsedEquation { kind, script, part }
}

/// Reads a standalone equation (`m:oMath`) or display (`m:oMathPara`) into `runs`.
pub(crate) fn read(
    reader: &mut PartReader,
    node: NodeId,
    (script, _, _): (MathScript, bool, Option<NodeId>),
    runs: &mut Vec<Run>,
) {
    let parsed = parse(reader, node, script);
    let mut chain = EquationChain::default();
    emit_equation(&parsed, &mut chain, None, runs);
}

/// Reads the parts `nodes` of an equation into `runs` as an equation of their own in a line of
/// text.
pub(crate) fn read_parts(
    reader: &mut PartReader,
    nodes: &[NodeId],
    script: MathScript,
    runs: &mut Vec<Run>,
) {
    let script = script
        .with_small_frac(reader.small_frac())
        .with_binary_break(reader.math_display().binary_break);
    let size = first_math_child_size(reader, nodes);
    let mut part = MathPart::default();
    parse_children_into(reader, (nodes, size), (script, None, false), &mut part);
    place_border_edges(&mut part);
    apply_equation_style(&mut part);
    let parsed = ParsedEquation {
        kind: EquationKind::Inline,
        script,
        part,
    };
    emit_equation(&parsed, &mut EquationChain::default(), None, runs);
}

/// The justification of a single `m:oMathPara` (or `m:mathPr/m:defJc`, defaulting to
/// `centerGroup`, for a bare `m:oMath` or when `m:jc` is omitted).
pub(crate) fn math_para_justification(reader: &mut PartReader, node: NodeId) -> (Alignment, bool) {
    let default = reader.math_display().def_jc.to_justification();
    let doc = reader.doc;
    if !doc.is(node, M, "oMathPara") {
        return default;
    }
    doc.child(node, M, "oMathParaPr")
        .and_then(|props| doc.child(props, M, "jc"))
        .and_then(|jc| reader.enumeration_in(jc, (Some(M), "val"), DISPLAY_JUSTIFICATION))
        .unwrap_or(default)
}

/// The alignment of a paragraph that holds a display of equations: the justification of its
/// `m:oMathPara` (`m:oMathParaPr/m:jc`), falling back to `m:mathPr/m:defJc` (`centerGroup` by
/// default). The second element is `true` for `centerGroup`.
pub(crate) fn display_alignment(reader: &mut PartReader, paragraph: NodeId) -> (Alignment, bool) {
    let default = reader.math_display().def_jc.to_justification();
    reader
        .doc
        .child(paragraph, M, "oMathPara")
        .map_or(default, |display| math_para_justification(reader, display))
}

/// `ST_Jc` of OMML, the justification of a display (`m:oMathParaPr/m:jc`): left and right at
/// the indents, center centered per line, and centerGroup (the default), which centers the
/// display's widest line as a block and left-aligns all lines of the group to it.
const DISPLAY_JUSTIFICATION: &Values<(Alignment, bool)> = &Values::new(&[
    own("left", (Alignment::Start, false)),
    own("right", (Alignment::End, false)),
    own("center", (Alignment::Center, false)),
    another("centerGroup", (Alignment::Center, true)),
]);

/// Whether a paragraph's content is one or more equations (`m:oMath` or `m:oMathPara`) and
/// nothing else but non-content children ([`no_content`]).
pub fn holds_only_equations(doc: &Document, paragraph: NodeId) -> bool {
    let mut equations = 0;
    for child in doc.child_elements(paragraph) {
        if doc.is(child, M, "oMath") || doc.is(child, M, "oMathPara") {
            equations += 1;
        } else if !no_content(doc, child) {
            return false;
        }
    }
    equations > 0
}

#[derive(Clone, Copy)]
enum BreakChildKind {
    Equation {
        lead_br: bool,
        trail_br: bool,
    },
    Other {
        br_back: bool,
        br_fwd: bool,
        empty: bool,
    },
}

fn classify_break_child(doc: &Document, child: NodeId) -> BreakChildKind {
    if doc.is(child, M, "oMath") || doc.is(child, M, "oMathPara") {
        BreakChildKind::Equation {
            lead_br: equation_edge_break(doc, child, false),
            trail_br: equation_edge_break(doc, child, true),
        }
    } else {
        BreakChildKind::Other {
            br_back: has_edge_break(doc, child, true),
            br_fwd: has_edge_break(doc, child, false),
            empty: no_content(doc, child),
        }
    }
}

fn mark_clear_before(kinds: &[BreakChildKind], alone: &mut [bool], has_list: bool) {
    let mut state_before = !has_list;
    for (&kind, slot) in kinds.iter().zip(alone) {
        match kind {
            BreakChildKind::Equation { lead_br, trail_br } => {
                *slot = lead_br || state_before;
                if trail_br {
                    state_before = true;
                }
            }
            BreakChildKind::Other { br_back, empty, .. } => {
                if br_back {
                    state_before = true;
                } else if !empty {
                    state_before = false;
                }
            }
        }
    }
}

fn mark_clear_after(kinds: &[BreakChildKind], alone: &mut [bool]) {
    let mut state_after = true;
    for (&kind, slot) in kinds.iter().zip(alone).rev() {
        match kind {
            BreakChildKind::Equation { lead_br, trail_br } => {
                *slot = *slot && (trail_br || state_after);
                if lead_br {
                    state_after = true;
                }
            }
            BreakChildKind::Other { br_fwd, empty, .. } => {
                if br_fwd {
                    state_after = true;
                } else if !empty {
                    state_after = false;
                }
            }
        }
    }
}

/// Computes, in O(N) time for every direct child element of `paragraph`, whether that child is
/// an equation (`m:oMathPara` or `m:oMath`) with no non-equation content sibling in its own
/// `w:br`-delimited line segment of `paragraph` (including when the equation itself begins or
/// ends with an internal `m:r/w:br`). When `has_list` is true, an explicit `w:br` is required
/// before the equation so a list label on the paragraph's first line keeps an equation beside it
/// inline.
///
/// The returned `Vec<bool>` is indexed by direct child element position in
/// `doc.child_elements(paragraph)` (`false` for non-equation children).
pub(crate) fn alone_on_break_segments(
    doc: &Document,
    paragraph: NodeId,
    has_list: bool,
) -> Vec<bool> {
    let kinds: Vec<BreakChildKind> = doc
        .child_elements(paragraph)
        .map(|child| classify_break_child(doc, child))
        .collect();
    let mut alone = vec![false; kinds.len()];
    mark_clear_before(&kinds, &mut alone, has_list);
    mark_clear_after(&kinds, &mut alone);
    alone
}

fn has_edge_break(doc: &Document, child: NodeId, backward: bool) -> bool {
    if doc.is(child, W, "br") {
        return true;
    }
    if !doc.is(child, W, "r") {
        return false;
    }
    let mut parts = doc.child_elements(child).filter(|&c| {
        !(doc.is(c, W, "rPr")
            || doc.is(c, W, "lastRenderedPageBreak")
            || (doc.is(c, W, "t") && doc.text_content(c).is_empty()))
    });
    let edge = if backward { parts.last() } else { parts.next() };
    edge.is_some_and(|c| doc.is(c, W, "br"))
}

/// Whether `eq` (`m:oMath` or `m:oMathPara`) ends (when `trailing`) or begins (when `!trailing`)
/// with a `w:br` inside an `m:r`.
fn equation_edge_break(doc: &Document, eq: NodeId, trailing: bool) -> bool {
    let omath = if doc.is(eq, M, "oMathPara") {
        let mut children = doc.child_elements(eq).filter(|&c| doc.is(c, M, "oMath"));
        if trailing {
            children.last()
        } else {
            children.next()
        }
    } else if doc.is(eq, M, "oMath") {
        Some(eq)
    } else {
        None
    };
    let Some(omath) = omath else {
        return false;
    };
    let mut parts = doc
        .child_elements(omath)
        .filter(|&c| !doc.is(c, M, "oMathPr") && !no_content(doc, c));
    let Some(edge) = (if trailing { parts.last() } else { parts.next() }) else {
        return false;
    };
    if !doc.is(edge, M, "r") {
        return false;
    }
    let mut run_parts = doc.child_elements(edge).filter(|&c| {
        !(doc.is(c, M, "rPr")
            || doc.is(c, W, "rPr")
            || doc.is(c, W, "lastRenderedPageBreak")
            || (doc.is(c, M, "t") && doc.text_content(c).is_empty()))
    });
    let part = if trailing {
        run_parts.last()
    } else {
        run_parts.next()
    };
    part.is_some_and(|c| doc.is(c, W, "br"))
}

fn no_content(doc: &Document, child: NodeId) -> bool {
    if doc
        .attribute(child, Some(crate::ns::NOTE), "indent_del")
        .is_some()
        || doc
            .attribute(child, Some(crate::ns::NOTE), "autofit_del")
            .is_some()
    {
        return true;
    }
    let marker = doc.element(child).is_some_and(|e| {
        doc.is(child, W, e.name.local)
            && matches!(
                e.name.local,
                "pPr"
                    | "bookmarkStart"
                    | "bookmarkEnd"
                    | "commentRangeStart"
                    | "commentRangeEnd"
                    | "proofErr"
                    | "permStart"
                    | "permEnd"
                    | "moveFromRangeStart"
                    | "moveFromRangeEnd"
                    | "moveToRangeStart"
                    | "moveToRangeEnd"
                    | "customXmlMoveFromRangeStart"
                    | "customXmlMoveFromRangeEnd"
                    | "customXmlMoveToRangeStart"
                    | "customXmlMoveToRangeEnd"
            )
    });
    marker
        || (doc.is(child, W, "r")
            && doc.child_elements(child).all(|c| {
                doc.is(c, W, "rPr")
                    || doc.is(c, W, "lastRenderedPageBreak")
                    || doc.is(c, W, "br")
                    || (doc.is(c, W, "t") && doc.text_content(c).is_empty())
            }))
}

/// The structures of an equation (ECMA-376 Part 1, 22.1.2).
const STRUCTURES: [&str; 19] = [
    "acc",
    "bar",
    "borderBox",
    "box",
    "d",
    "eqArr",
    "f",
    "func",
    "groupChr",
    "limLow",
    "limUpp",
    "m",
    "nary",
    "phant",
    "rad",
    "sPre",
    "sSub",
    "sSubSup",
    "sSup",
];

/// The equation-level control size carried from the first drawing child of `m:oMath`.
#[derive(Clone, Copy)]
enum EquationSize {
    None,
    Inherited(Option<i64>),
}

fn entered(
    reader: &mut PartReader,
    (child, name, eq_size): (NodeId, &str, EquationSize),
    outer: MathScript,
) -> MathScript {
    let doc = reader.doc;
    if !STRUCTURES.contains(&name) {
        return match eq_size {
            EquationSize::Inherited(size) if outer.in_no_structure() => {
                outer.with_equation_size(size)
            }
            _ => outer,
        };
    }
    let size = if outer.in_no_structure() {
        if let EquationSize::Inherited(size) = eq_size {
            size
        } else if let Some(inherited) = outer.equation_size() {
            inherited.half_points()
        } else {
            let settings = doc.child(child, M, &format!("{name}Pr"));
            control_size(reader, settings)
        }
    } else {
        let settings = doc.child(child, M, &format!("{name}Pr"));
        control_size(reader, settings)
    };
    outer.in_structure(size)
}

fn first_math_child_size(reader: &mut PartReader, children: &[NodeId]) -> EquationSize {
    let doc = reader.doc;
    let Some(first) = children.iter().copied().find(|&child| {
        let name = doc.element(child).map_or("", |e| e.name.local);
        if !doc.is(child, M, name) {
            return false;
        }
        if name == "r" {
            doc.child_elements(child).any(|t| {
                (doc.is(t, M, "t") && !doc.text_content(t).is_empty()) || doc.is(t, W, "sym")
            })
        } else {
            STRUCTURES.contains(&name)
        }
    }) else {
        return EquationSize::None;
    };
    let name = doc.element(first).map_or("", |e| e.name.local);
    let size = if name == "r" {
        doc.child(first, W, "rPr")
            .and_then(|rpr| RunProps::read(reader, rpr).size)
    } else {
        let settings = doc.child(first, M, &format!("{name}Pr"));
        control_size(reader, settings)
    };
    EquationSize::Inherited(size)
}

fn equation_size(reader: &mut PartReader, node: NodeId, children: &[NodeId]) -> EquationSize {
    let doc = reader.doc;
    if doc.is(node, M, "oMath") {
        return first_math_child_size(reader, children);
    }
    if doc.is(node, M, "oMathPara") {
        for &child in children {
            if doc.is(child, M, "oMath") {
                let inner: Vec<NodeId> = doc.child_elements(child).collect();
                let found = first_math_child_size(reader, &inner);
                if matches!(found, EquationSize::Inherited(_)) {
                    return found;
                }
            }
        }
    }
    EquationSize::None
}

// ---------------------------------------------------------------------------
// Phase 1: Pure OMML -> MathPart parser (no spacing decisions, no lookahead)
// ---------------------------------------------------------------------------

fn parse_part(
    reader: &mut PartReader,
    node: NodeId,
    outer: MathScript,
    enclosing: Option<Fences<'_>>,
    script_base: bool,
) -> MathPart {
    let outer = apply_arg_size(reader.doc, node, outer);
    let mut part = MathPart::default();
    parse_part_into(reader, node, (outer, enclosing, script_base), &mut part);
    part
}

/// Propagates a character style (`w:rStyle`) from the equation's first drawing child when that
/// child carries no direct `w:sz`, so layout resolves the outermost control size and inner control
/// marks through that character style.
fn apply_equation_style(part: &mut MathPart) {
    let Some((first_size, first_style)) = first_item_size_and_style(part) else {
        return;
    };
    if first_size.is_some() {
        return;
    }
    apply_equation_style_in(part, first_style.as_deref());
}

fn first_item_size_and_style(part: &MathPart) -> Option<(Option<i64>, Option<String>)> {
    for item in &part.items {
        match item {
            MathItem::MathRun(run) => return Some((run.props.size, run.style.clone())),
            MathItem::NormalRun(run) => return Some((run.props.size, run.style.clone())),
            MathItem::Structure(s) => return Some((s.control.props.size, s.control.style.clone())),
            MathItem::Equation(eq, _) | MathItem::FallbackRow(eq, _) => {
                if let Some(found) = first_item_size_and_style(eq) {
                    return Some(found);
                }
            }
            MathItem::Break(_) | MathItem::Edge => {}
        }
    }
    None
}

fn apply_equation_style_in(part: &mut MathPart, style: Option<&str>) {
    for item in &mut part.items {
        match item {
            MathItem::MathRun(run) => set_eq_style(&mut run.props, style),
            MathItem::NormalRun(run) => set_eq_style(&mut run.props, style),
            MathItem::Structure(s) => {
                if s.control.props.size.is_none() {
                    s.control.style = style.map(str::to_owned);
                }
                set_eq_style(&mut s.control.props, style);
                for inner in s.kind.parts_mut() {
                    apply_equation_style_in(inner, style);
                }
            }
            MathItem::Equation(eq, _) | MathItem::FallbackRow(eq, _) => {
                apply_equation_style_in(eq, style);
            }
            MathItem::Break(_) | MathItem::Edge => {}
        }
    }
}

fn set_eq_style(props: &mut RunProps, style: Option<&str>) {
    if let Some(style_id) = style
        && matches!(
            props.math_space_size.as_deref(),
            Some(crate::props::MathSpaceSize::ParagraphDefault)
        )
    {
        props.math_space_size =
            Some(crate::props::MathSpaceSize::CharacterStyle(style_id.into()).boxed());
    }
}

fn rpr_style(doc: &Document, rpr: NodeId) -> Option<String> {
    doc.child(rpr, W, "rStyle")
        .and_then(|s| doc.attribute(s, Some(W), "val"))
        .map(str::to_owned)
}

/// Puts the edges of the run borders ([`MathItem::Edge`]) into the equation `part` and the parts
/// inside it, after the border of the equation's first item. An isolated equation inside it
/// (`m:oMath`) takes the border of its own first item.
fn place_border_edges(part: &mut MathPart) {
    let bordered = part.items.first().is_some_and(has_active_border);
    place_edges_in(part, bordered);
}

/// Puts an edge of the equation ([`MathItem::Edge`]) between two items of `part` and of each part
/// inside it where a run border that shows or frames the run starts or stops, unless the
/// equation's first item carries such a border (`bordered`). Then the run borders leave the
/// spacing as it is.
fn place_edges_in(part: &mut MathPart, bordered: bool) {
    for item in &mut part.items {
        match item {
            MathItem::Equation(equation, _) => place_border_edges(equation),
            MathItem::FallbackRow(row, _) => place_edges_in(row, bordered),
            MathItem::Structure(structure) => {
                for inner in structure.kind.parts_mut() {
                    place_edges_in(inner, bordered);
                }
            }
            _ => {}
        }
    }
    if bordered {
        return;
    }
    let mut before: Option<Option<crate::props::RunBorderSpec>> = None;
    for item in std::mem::take(&mut part.items) {
        let border = active_border(&item);
        if before.is_some_and(|before| before != border) {
            part.items.push(MathItem::Edge);
        }
        before = Some(border);
        part.items.push(item);
    }
}

/// The active run border of `item` (from a run's own properties or a structure's `m:ctrlPr`), or
/// `None` when the item carries no active border.
fn active_border(item: &MathItem) -> Option<crate::props::RunBorderSpec> {
    let props = match item {
        MathItem::MathRun(run) => &run.props,
        MathItem::NormalRun(run) => &run.props,
        MathItem::Structure(structure) => &structure.control.props,
        _ => return None,
    };
    props.border.as_deref().copied().filter(|spec| spec.active)
}

/// Whether `item` carries an active run border: a run's own or a structure's control properties'
/// (`m:ctrlPr`).
fn has_active_border(item: &MathItem) -> bool {
    active_border(item).is_some()
}

/// Applies negative `<m:argPr><m:argSz m:val="..."/>` script-level reductions on an OMML argument.
fn apply_arg_size(doc: &Document, node: NodeId, script: MathScript) -> MathScript {
    let drop = doc
        .child(node, M, "argPr")
        .and_then(|props| doc.child(props, M, "argSz"))
        .and_then(|sz| doc.attribute(sz, Some(M), "val"))
        .and_then(|val| val.parse::<i32>().ok())
        .filter(|&val| val < 0)
        .and_then(|val| u8::try_from(-val).ok())
        .map_or(0, |drop| drop.min(2));
    if drop > 0 {
        script.with_arg_sz_drop(drop)
    } else {
        script
    }
}

fn parse_part_into(
    reader: &mut PartReader,
    node: NodeId,
    (outer, enclosing, script_base): (MathScript, Option<Fences<'_>>, bool),
    part: &mut MathPart,
) {
    let doc = reader.doc;
    let children: Vec<NodeId> = doc.child_elements(node).collect();
    let eq_size = if outer.equation_size().is_none() {
        equation_size(reader, node, &children)
    } else {
        EquationSize::None
    };
    parse_children_into(
        reader,
        (&children, eq_size),
        (outer, enclosing, script_base),
        part,
    );
}

fn parse_children_into(
    reader: &mut PartReader,
    (children, eq_size): (&[NodeId], EquationSize),
    (outer, enclosing, script_base): (MathScript, Option<Fences<'_>>, bool),
    part: &mut MathPart,
) {
    let doc = reader.doc;
    for (index, &child) in children.iter().enumerate() {
        let local = doc.element(child).map_or("", |e| e.name.local);
        if !doc.is(child, M, local) {
            parse_outside_math(reader, child, outer, part);
            continue;
        }
        let script = entered(reader, (child, local, eq_size), outer);
        parse_math_child(
            reader,
            (children, index, child, local),
            (script, enclosing, script_base),
            part,
        );
    }
}

fn parse_math_child(
    reader: &mut PartReader,
    (children, index, child, name): (&[NodeId], usize, NodeId, &str),
    (script, enclosing, script_base): (MathScript, Option<Fences<'_>>, bool),
    part: &mut MathPart,
) {
    match name {
        "r" => parse_run(reader, child, script, script_base && index == 0, part),
        // Multiple `m:oMath` children of `m:oMathPara` flow inline unless an explicit `<w:br/>`
        // inside an `<m:r>` breaks the line.
        "oMath" => {
            let eq = parse_part(reader, child, script, None, false);
            part.items.push(MathItem::Equation(Box::new(eq), script));
        }
        name if name.ends_with("Pr") => {}
        _ => {
            if let Some(structure) =
                parse_structure(reader, (children, index, child, name), (script, enclosing))
            {
                part.items.push(MathItem::Structure(Box::new(structure)));
            } else {
                warn_of_a_row(reader, name);
                let row = parse_part(reader, child, script, None, false);
                part.items
                    .push(MathItem::FallbackRow(Box::new(row), script));
            }
        }
    }
}

fn parse_structure(
    reader: &mut PartReader,
    (children, index, child, name): (&[NodeId], usize, NodeId, &str),
    (script, enclosing): (MathScript, Option<Fences<'_>>),
) -> Option<StructureAtom> {
    let doc = reader.doc;
    match name {
        "sSup" | "sSub" => Some(parse_script_structure(reader, child, name, script)),
        "sSubSup" => Some(parse_sub_superscript(reader, child, script)),
        "sPre" => Some(parse_pre_scripts(reader, child, script)),
        "f" => Some(parse_fraction(reader, child, script)),
        "m" => Some(parse_matrix(reader, child, script)),
        "eqArr" => Some(parse_equation_array(reader, child, script)),
        "d" => {
            let nested = enclosing.is_some_and(|outer| beside_same(doc, (children, index), outer));
            Some(parse_delimiter(reader, child, nested, script))
        }
        "nary" => Some(parse_nary(reader, child, script)),
        "func" => Some(parse_function(reader, child, script)),
        "phant" => Some(parse_phantom(reader, child, script)),
        "rad" => Some(parse_radical(reader, child, script)),
        "acc" => Some(parse_accent(reader, child, script)),
        "bar" => Some(parse_bar(reader, child, script)),
        "borderBox" => Some(parse_border_box(reader, child, script)),
        "groupChr" => Some(parse_group_chr(reader, child, script)),
        "limLow" => Some(parse_limit(reader, child, LimitSide::Lower, script)),
        "limUpp" => Some(parse_limit(reader, child, LimitSide::Upper, script)),
        "box" => Some(parse_math_box(reader, child, script)),
        _ => None,
    }
}

fn parse_outside_math(
    reader: &mut PartReader,
    node: NodeId,
    script: MathScript,
    part: &mut MathPart,
) {
    let doc = reader.doc;
    let local = doc.element(node).map_or("", |e| e.name.local);
    let in_w = doc.is(node, W, local);
    match RunWrapper::of(local) {
        Some(wrapper) if in_w => {
            let start = part.items.len();
            parse_part_into(reader, node, (script, None, false), part);
            let end = part.items.len();
            if let RunWrapper::Change(change) = wrapper
                && end > start
            {
                let author = doc.attribute(node, Some(W), "author").unwrap_or("");
                part.changes.push(ChangeSpan {
                    start,
                    end,
                    mark: reader.change_mark(change, author),
                });
            }
        }
        _ if (in_w && draws_nothing(local)) || doc.children(node).is_empty() => {}
        _ => reader.feature_not_supported(Feature::MathElement),
    }
}

fn draws_nothing(local: &str) -> bool {
    matches!(
        local,
        "sdtPr" | "sdtEndPr" | "customXmlPr" | "smartTagPr" | "proofErr" | "permStart" | "permEnd"
    ) || ["Start", "End"].iter().any(|end| {
        local
            .strip_suffix(end)
            .is_some_and(|start| start == "bookmark" || start.ends_with("Range"))
    })
}

fn warn_of_a_row(reader: &mut PartReader, name: &str) {
    if STRUCTURES.contains(&name) {
        reader.feature_not_supported(Feature::MathStructure);
    }
}

enum MathRunPart {
    Text(String),
    Break(Content),
    Symbol(char, Option<String>),
}

fn read_math_run_parts(reader: &mut PartReader, node: NodeId) -> Vec<MathRunPart> {
    let doc = reader.doc;
    let mut parts: Vec<MathRunPart> = Vec::new();
    for child in doc.child_elements(node) {
        if doc.is(child, M, "t") {
            let chunk = doc.text_content(child);
            if chunk.is_empty() {
                continue;
            }
            if let Some(MathRunPart::Text(prev)) = parts.last_mut() {
                prev.push_str(&chunk);
            } else {
                parts.push(MathRunPart::Text(chunk));
            }
        } else if doc.is(child, W, "br") {
            parts.push(MathRunPart::Break(read_break(reader, child)));
        } else if doc.is(child, W, "cr") {
            parts.push(MathRunPart::Break(Content::LineBreak));
        } else if doc.is(child, W, "sym")
            && let Some((ch, font)) = read_symbol_char(reader, child)
        {
            parts.push(MathRunPart::Symbol(ch, font));
        }
    }
    parts
}

fn parse_run(
    reader: &mut PartReader,
    node: NodeId,
    script: MathScript,
    unary_leading_sign: bool,
    part: &mut MathPart,
) {
    let parts = read_math_run_parts(reader, node);
    if parts.is_empty() {
        return;
    }
    let doc = reader.doc;
    let math = doc.child(node, M, "rPr");
    let normal = math.and_then(|p| doc.child(p, M, "nor")).is_some();
    let style = math
        .and_then(|p| doc.child(p, M, "sty"))
        .and_then(|s| reader.enumeration_or(s, (Some(M), "val"), LETTER_STYLE, "p"))
        .unwrap_or(LetterStyle::Italic);
    let alphabet = math
        .and_then(|p| doc.child(p, M, "scr"))
        .and_then(|s| reader.enumeration_or(s, (Some(M), "val"), MATH_ALPHABET, "roman"))
        .unwrap_or(MathAlphabet::Roman);
    let rpr = doc.child(node, W, "rPr");
    let run_style = rpr.and_then(|r| rpr_style(doc, r));
    let mut props = rpr.map_or_default(|r| RunProps::read(reader, r));
    if normal {
        props.math = Some(false);
    } else {
        apply_math_run_font(&mut props, style);
    }
    props.math_space_size = script
        .equation_size()
        .map(crate::props::MathSpaceSize::boxed);
    if script.is_scaled() {
        props.math_script = Some(script.without_outermost());
    }
    for (idx, piece) in parts.into_iter().enumerate() {
        match piece {
            MathRunPart::Break(br) => {
                part.items.push(MathItem::Break(Box::new(run_with_style(
                    run_style.clone(),
                    props.clone(),
                    br,
                ))));
            }
            MathRunPart::Symbol(ch, font) => {
                let mut sym_props = props.clone();
                sym_props.math = Some(true);
                sym_props.italic = None;
                if let Some(font) = font {
                    let font = Some(FontRef::Name(font));
                    sym_props.font_ascii.clone_from(&font);
                    sym_props.font_hansi = font;
                }
                part.items.push(MathItem::NormalRun(Box::new(run_with_style(
                    run_style.clone(),
                    sym_props,
                    Content::Text(ch.to_string()),
                ))));
            }
            MathRunPart::Text(text) if normal => {
                part.items.push(MathItem::NormalRun(Box::new(run_with_style(
                    run_style.clone(),
                    props.clone(),
                    Content::Text(text),
                ))));
            }
            MathRunPart::Text(text) => {
                part.items.push(MathItem::MathRun(Box::new(MathRunAtom {
                    text,
                    letters: Letters { alphabet, style },
                    style: run_style.clone(),
                    props: props.clone(),
                    script,
                    unary_leading_sign: unary_leading_sign && idx == 0,
                })));
            }
        }
    }
}

fn make_control(
    reader: &mut PartReader,
    settings: Option<NodeId>,
    script: MathScript,
) -> ControlStyle {
    let doc = reader.doc;
    let style = settings
        .and_then(|p| doc.child(p, M, "ctrlPr"))
        .and_then(|c| doc.child(c, W, "rPr"))
        .and_then(|rpr| rpr_style(doc, rpr));
    ControlStyle {
        style,
        props: control_props(reader, settings, script),
        script,
    }
}

fn flag(doc: &Document, props: Option<NodeId>, name: &str) -> Option<bool> {
    let setting = props.and_then(|p| doc.child(p, M, name))?;
    Some(on_off::element(doc, setting, M))
}

fn parse_math_box(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let props = doc.child(node, M, "boxPr");
    let op_emu = flag(doc, props, "opEmu").unwrap_or(false);
    let diff = flag(doc, props, "diff").unwrap_or(false);
    if props.and_then(|p| doc.child(p, M, "brk")).is_some() {
        reader.feature_not_supported(Feature::MathStructure);
    }
    let control = make_control(reader, props, script);
    let content = parse_part(reader, node, script, None, false);
    StructureAtom {
        control,
        kind: StructureKind::MathBox(MathBoxAtom {
            op_emu,
            diff,
            content,
        }),
    }
}

fn parse_border_box(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "borderBoxPr");
    let flags = border_box_flags(doc, settings);
    let control = make_control(reader, settings, script);
    let content = doc
        .child(node, M, "e")
        .map(|c| parse_part(reader, c, script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::BorderBox(BorderBoxAtom { flags, content }),
    }
}

fn border_box_flags(doc: &Document, settings: Option<NodeId>) -> BorderBoxFlags {
    let on = |name: &str| flag(doc, settings, name).unwrap_or(false);
    let mut flags = BorderBoxFlags::EMPTY;
    for (name, bit) in [
        ("hideTop", BorderBoxFlags::TOP),
        ("hideBot", BorderBoxFlags::BOTTOM),
        ("hideLeft", BorderBoxFlags::LEFT),
        ("hideRight", BorderBoxFlags::RIGHT),
    ] {
        if !on(name) {
            flags = flags.with(bit);
        }
    }
    for (name, bit) in [
        ("strikeH", BorderBoxFlags::STRIKE_H),
        ("strikeV", BorderBoxFlags::STRIKE_V),
        ("strikeBLTR", BorderBoxFlags::STRIKE_BLTR),
        ("strikeTLBR", BorderBoxFlags::STRIKE_TLBR),
    ] {
        if on(name) {
            flags = flags.with(bit);
        }
    }
    flags
}

fn parse_function(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "funcPr");
    let control = make_control(reader, settings, script);
    let name = doc
        .child(node, M, "fName")
        .map(|n| parse_part(reader, n, script, None, false));
    let argument = doc
        .child(node, M, "e")
        .map(|a| parse_part(reader, a, script, None, true));
    StructureAtom {
        control,
        kind: StructureKind::Function(FunctionAtom { name, argument }),
    }
}

fn parse_phantom(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let content = doc
        .child(node, M, "e")
        .map(|c| parse_part(reader, c, script, None, false));
    let props = doc.child(node, M, "phantPr");
    let on = |name: &str, default: bool| flag(doc, props, name).unwrap_or(default);
    StructureAtom {
        control: make_control(reader, props, script),
        kind: StructureKind::Phantom(PhantomAtom {
            content,
            shown: on("show", true),
            zeros: PhantomZeros {
                width: on("zeroWid", false),
                ascent: on("zeroAsc", false),
                descent: on("zeroDesc", false),
            },
            transparent: on("transp", false),
        }),
    }
}

fn parse_radical(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "radPr");
    let has_degree = !flag(doc, settings, "degHide").unwrap_or(false);
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let degree_script = step(MathStep::Degree);
    let degree_node = doc.child(node, M, "deg");
    let degree = has_degree
        .then_some(degree_node)
        .flatten()
        .map(|d| parse_part(reader, d, degree_script, None, false));
    let element_script = script.cramped();
    let hidden_degree = (!has_degree).then_some(degree_node).flatten().filter(|_| {
        reader
            .nary_limits()
            .hidden_content((false, true), false)
            .1
            .is_some()
    });
    let element = parse_part_after(
        reader,
        &[hidden_degree],
        doc.child(node, M, "e"),
        (element_script, false),
    );
    StructureAtom {
        control,
        kind: StructureKind::Radical(RadicalAtom {
            has_degree,
            degree,
            degree_script,
            element,
            element_script,
        }),
    }
}

fn parse_accent(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "accPr");
    let character = settings
        .and_then(|props| doc.child(props, M, "chr"))
        .map_or_else(
            || DEFAULT_ACCENT.to_string(),
            |chr| doc.attribute(chr, Some(M), "val").unwrap_or("").to_owned(),
        );
    let control = make_control(reader, settings, script);
    let base_script = if character.is_empty() {
        script
    } else {
        script.cramped()
    };
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, base_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::Accent(AccentAtom {
            character,
            base,
            base_script,
        }),
    }
}

fn parse_delimiter(
    reader: &mut PartReader,
    node: NodeId,
    nested: bool,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let props = doc.child(node, M, "dPr");
    let character = |name: &str, default: &str| -> String {
        props
            .and_then(|p| doc.child(p, M, name))
            .and_then(|c| doc.attribute(c, Some(M), "val"))
            .unwrap_or(default)
            .to_owned()
    };
    let (open, separator, close) = (
        character("begChr", "("),
        character("sepChr", "|"),
        character("endChr", ")"),
    );
    let element_nodes: Vec<NodeId> = doc
        .child_elements(node)
        .filter(|n| doc.is(*n, M, "e"))
        .collect();
    let elem_script = if element_nodes.len() > 1 {
        script.in_text_style()
    } else {
        script
    };
    // Elements in a larger style than the delimiter's characters, such as elements in text
    // style around characters in script style, are taller than a line at the characters' size,
    // so the delimiter grows around them.
    let larger = elem_script.style().script_level() != script.style().script_level();
    let base = !flag(doc, props, "grow").unwrap_or(true)
        || (!larger && element_nodes.iter().all(|&e| line_high(doc, e)) && !nests(doc, node));
    let match_shape = props
        .and_then(|p| doc.child(p, M, "shp"))
        .and_then(|c| doc.attribute(c, Some(M), "val"))
        == Some("match");
    let enclosing = (!base).then(|| fences(doc, node));
    let control = make_control(reader, props, script);
    let elements = element_nodes
        .into_iter()
        .map(|e| parse_part(reader, e, elem_script, enclosing, false))
        .collect();
    StructureAtom {
        control,
        kind: StructureKind::Delimiter(DelimiterAtom {
            open,
            separator,
            close,
            base,
            match_shape,
            nested,
            elem_script,
            elements,
        }),
    }
}

type Fences<'a> = (&'a str, &'a str);

fn fences(doc: &Document, node: NodeId) -> Fences<'_> {
    let character = |name: &str, default: &'static str| {
        doc.child(node, M, "dPr")
            .and_then(|props| doc.child(props, M, name))
            .and_then(|c| doc.attribute(c, Some(M), "val"))
            .unwrap_or(default)
    };
    (character("begChr", "("), character("endChr", ")"))
}

fn nests(doc: &Document, node: NodeId) -> bool {
    let outer = fences(doc, node);
    doc.child_elements(node)
        .filter(|n| doc.is(*n, M, "e"))
        .any(|e| {
            let children: Vec<NodeId> = doc.child_elements(e).collect();
            children.iter().enumerate().any(|(index, &child)| {
                doc.is(child, M, "d") && beside_same(doc, (&children, index), outer)
            })
        })
}

fn beside_same(doc: &Document, (children, index): (&[NodeId], usize), outer: Fences) -> bool {
    let Some(&node) = children.get(index) else {
        return false;
    };
    let inner = fences(doc, node);
    let properties = |nodes: &[NodeId]| {
        nodes
            .iter()
            .all(|&n| doc.element(n).is_some_and(|e| e.name.local.ends_with("Pr")))
    };
    (!outer.0.is_empty() && inner.0 == outer.0 && properties(children.get(..index).unwrap_or(&[])))
        || (!outer.1.is_empty()
            && inner.1 == outer.1
            && properties(children.get(index + 1..).unwrap_or(&[])))
}

fn line_high(doc: &Document, node: NodeId) -> bool {
    doc.child_elements(node).all(|child| {
        let name = doc.element(child).map_or("", |e| e.name.local);
        if !doc.is(child, M, name) || name == "r" || name.ends_with("Pr") {
            return true;
        }
        matches!(name, "d" | "func" | "e" | "fName")
            && line_high(doc, child)
            && !(name == "d" && nests(doc, child))
    })
}

fn parse_nary(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let props = doc.child(node, M, "naryPr");
    let operator = props
        .and_then(|p| doc.child(p, M, "chr"))
        .and_then(|c| doc.attribute(c, Some(M), "val"))
        .unwrap_or("\u{222B}")
        .to_owned();
    let hidden = |hide: &str| flag(doc, props, hide).unwrap_or(false);
    let (lower_hidden, upper_hidden) = (hidden("subHide"), hidden("supHide"));
    let limit = |hidden: bool, name: &str| doc.child(node, M, name).filter(|_| !hidden);
    let (lower_node, upper_node) = (limit(lower_hidden, "sub"), limit(upper_hidden, "sup"));
    let element_node = doc.child(node, M, "e");
    let (lower_goes, upper_goes) = reader.nary_limits().hidden_content(
        (lower_hidden, upper_hidden),
        doc.child(node, M, "sup").is_some(),
    );
    // The hidden limits whose content `part` takes, in their order.
    let into = |part: NaryPart| {
        [(lower_goes, "sub"), (upper_goes, "sup")]
            .map(|(goes, name)| doc.child(node, M, name).filter(|_| goes == Some(part)))
    };
    let grows = element_node.is_some() && flag(doc, props, "grow").unwrap_or(false);
    let outermost = script.style() == MathStyle::Display;
    let bare = lower_node.is_none() && upper_node.is_none();
    let und_ovr = outermost && !bare && over_and_under(reader, props, &operator);
    let layout = if outermost && bare {
        NaryLayout::DisplayBare
    } else if und_ovr {
        NaryLayout::DisplayOverUnder
    } else if outermost {
        NaryLayout::DisplayBeside
    } else {
        NaryLayout::Inline {
            drops: integral(&operator),
        }
    };
    let control = make_control(reader, props, script);
    let step = steps_in(reader, props, script);
    let (lower_script, upper_script) = nary_limit_scripts(
        &step,
        &operator,
        (
            outermost,
            und_ovr,
            lower_node.is_some() && upper_node.is_some(),
        ),
    );
    let sub = lower_node.map(|n| ScriptedPart {
        part: parse_part(reader, n, lower_script, None, false),
        script: lower_script,
    });
    let sup = upper_node.map(|n| ScriptedPart {
        part: parse_part_after(
            reader,
            &into(NaryPart::UpperLimit),
            Some(n),
            (upper_script, false),
        )
        .unwrap_or_default(),
        script: upper_script,
    });
    let element = parse_part_after(
        reader,
        &into(NaryPart::Element),
        element_node,
        (script, true),
    );
    StructureAtom {
        control,
        kind: StructureKind::Nary(NaryAtom {
            operator,
            sub,
            sup,
            element,
            grows,
            layout,
        }),
    }
}

/// The part `own` of an n-ary operator at `script`, after the content of the hidden limits
/// `moved` that the target moves into it, as [`parse_part`] reads a part with `script_base`.
/// `None` when the operator has neither the part nor a hidden limit that moves into it.
fn parse_part_after(
    reader: &mut PartReader,
    moved: &[Option<NodeId>],
    own: Option<NodeId>,
    (script, script_base): (MathScript, bool),
) -> Option<MathPart> {
    let mut nodes = moved.iter().flatten().copied().chain(own).peekable();
    nodes.peek()?;
    let mut part = MathPart::default();
    for node in nodes {
        let outer = apply_arg_size(reader.doc, node, script);
        parse_part_into(reader, node, (outer, None, script_base), &mut part);
    }
    Some(part)
}

fn nary_limit_scripts(
    step: &impl Fn(MathStep) -> MathScript,
    operator: &str,
    (outermost, und_ovr, stacked): (bool, bool, bool),
) -> (MathScript, MathScript) {
    if und_ovr {
        let limit = Limit {
            operator: operator.chars().next().unwrap_or('\u{2211}'),
            beside: false,
        };
        (
            step(MathStep::LowerLimit(limit)),
            step(MathStep::UpperLimit(limit)),
        )
    } else if outermost {
        let limit = Limit {
            operator: operator.chars().next().unwrap_or('\u{222B}'),
            beside: true,
        };
        (
            step(MathStep::LowerLimit(limit)),
            step(MathStep::UpperLimit(limit)),
        )
    } else {
        let upper = if stacked {
            MathStep::SuperscriptBesideSubscript
        } else {
            MathStep::Superscript
        };
        (step(MathStep::Subscript), step(upper))
    }
}

/// Whether the limits of the operator `operator` with the properties `props` stand over and
/// under it in a display: at its own place (`m:limLoc`), else at the default of its kind that
/// the target takes.
fn over_and_under(reader: &mut PartReader, props: Option<NodeId>, operator: &str) -> bool {
    let doc = reader.doc;
    let own = props
        .and_then(|p| doc.child(p, M, "limLoc"))
        .and_then(|l| reader.enumeration_or(l, (Some(M), "val"), LIMIT_LOCATION, "subSup"));
    let place = reader
        .nary_limits()
        .place(own, integral(operator), reader.math_display().limits);
    place == LimitPlace::OverAndUnder
}

fn integral(operator: &str) -> bool {
    operator
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '\u{222B}'..='\u{2233}' | '\u{2A0B}'..='\u{2A1C}'))
}

const FRACTION_KIND: &Values<FractionKind> = &Values::new(&[
    own("bar", FractionKind::Bar),
    own("skw", FractionKind::Skewed),
    own("lin", FractionKind::Linear),
    own("noBar", FractionKind::NoBar),
]);

fn parse_fraction(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "fPr");
    let kind = settings
        .and_then(|p| doc.child(p, M, "type"))
        .and_then(|t| reader.enumeration_or(t, (Some(M), "val"), FRACTION_KIND, "lin"))
        .unwrap_or(FractionKind::Bar);
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let (num_script, den_script) = match kind {
        FractionKind::Bar => (step(MathStep::Numerator), step(MathStep::Denominator)),
        FractionKind::NoBar => (step(MathStep::StackTop), step(MathStep::StackBottom)),
        FractionKind::Linear => (script, script),
        FractionKind::Skewed => (script, script.cramped()),
    };
    let num = doc
        .child(node, M, "num")
        .map(|n| parse_part(reader, n, num_script, None, false));
    let den = doc
        .child(node, M, "den")
        .map(|d| parse_part(reader, d, den_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::Fraction(FractionAtom {
            kind,
            num,
            den,
            num_script,
            den_script,
        }),
    }
}

const BAR_SIDE: &Values<BarSide> =
    &Values::new(&[own("top", BarSide::Top), own("bot", BarSide::Bottom)]);

fn parse_bar(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "barPr");
    let side = settings
        .and_then(|props| doc.child(props, M, "pos"))
        .and_then(|pos| reader.enumeration_in(pos, (Some(M), "val"), BAR_SIDE))
        .unwrap_or_default();
    let control = make_control(reader, settings, script);
    let base_script = match side {
        BarSide::Top => script.cramped(),
        BarSide::Bottom => script,
    };
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, base_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::Bar(BarAtom {
            side,
            base,
            base_script,
        }),
    }
}

fn group_chr_placement(reader: &mut PartReader, settings: Option<NodeId>) -> GroupChrPlacement {
    let doc = reader.doc;
    let position = settings
        .and_then(|props| doc.child(props, M, "pos"))
        .and_then(|pos| reader.enumeration_in(pos, (Some(M), "val"), BAR_SIDE))
        .unwrap_or(BarSide::Bottom);
    let vertical_align = settings
        .and_then(|props| doc.child(props, M, "vertJc"))
        .and_then(|jc| reader.enumeration_in(jc, (Some(M), "val"), BAR_SIDE))
        .unwrap_or(BarSide::Top);
    GroupChrPlacement {
        position,
        vertical_align,
    }
}

const fn default_group_chr(position: BarSide) -> char {
    match position {
        BarSide::Bottom => DEFAULT_GROUP_CHR,
        BarSide::Top => DEFAULT_TOP_GROUP_CHR,
    }
}

fn parse_group_chr(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "groupChrPr");
    let placement = group_chr_placement(reader, settings);
    let mut character = settings
        .and_then(|props| doc.child(props, M, "chr"))
        .map_or_else(
            || default_group_chr(placement.position).to_string(),
            |chr| doc.attribute(chr, Some(M), "val").unwrap_or("").to_owned(),
        );
    if placement.position == BarSide::Top && character == "\u{23DF}" {
        character = DEFAULT_TOP_GROUP_CHR.to_string();
    }
    let chr_on_baseline = placement.position == placement.vertical_align;
    let single_op = if chr_on_baseline {
        single_operator_char(&character)
    } else {
        None
    };
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let base_script = if chr_on_baseline && !character.is_empty() {
        step(MathStep::Limit {
            lower: placement.position == BarSide::Top,
        })
    } else {
        script
    };
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, base_script, None, false));
    StructureAtom {
        control,
        kind: StructureKind::GroupChr(GroupChrAtom {
            placement,
            character,
            single_op,
            base,
            base_script,
        }),
    }
}

fn single_operator_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let ch = shown(chars.next()?);
    if chars.next().is_some() {
        return None;
    }
    operator_class(ch).map(|_| ch)
}

fn parse_limit(
    reader: &mut PartReader,
    node: NodeId,
    side: LimitSide,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let props_name = match side {
        LimitSide::Lower => "limLowPr",
        LimitSide::Upper => "limUppPr",
    };
    let settings = doc.child(node, M, props_name);
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, script, None, false));
    let lim = doc.child(node, M, "lim").map(|l| {
        let lim_script = step(MathStep::Limit {
            lower: side == LimitSide::Lower,
        });
        (parse_part(reader, l, lim_script, None, false), lim_script)
    });
    StructureAtom {
        control,
        kind: StructureKind::Limit(LimitAtom { side, base, lim }),
    }
}

const MATRIX_BASE: &Values<MatrixBase> = &Values::new(&[
    own("top", MatrixBase::Top),
    own("center", MatrixBase::Center),
    own("bot", MatrixBase::Bottom),
]);

const CELL_JUSTIFICATION: &Values<CellJustification> = &Values::new(&[
    own("left", CellJustification::Left),
    own("center", CellJustification::Center),
    own("right", CellJustification::Right),
    another("inside", CellJustification::Center),
    another("outside", CellJustification::Center),
]);

fn parse_matrix(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings_node = doc.child(node, M, "mPr");
    let columns = column_justifications(reader, settings_node);
    let control = make_control(reader, settings_node, script);
    let settings = matrix_settings(reader, settings_node);
    let row_nodes: Vec<Vec<(CellJustification, NodeId)>> = doc
        .child_elements(node)
        .filter(|n| doc.is(*n, M, "mr"))
        .map(|row| {
            doc.child_elements(row)
                .filter(|n| doc.is(*n, M, "e"))
                .enumerate()
                .map(|(column, cell)| (columns.get(column).copied().unwrap_or_default(), cell))
                .collect()
        })
        .collect();
    let rows = row_nodes
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(jc, cell)| (jc, parse_part(reader, cell, script, None, false)))
                .collect()
        })
        .collect();
    StructureAtom {
        control,
        kind: StructureKind::Grid(GridAtom {
            settings,
            placeholder_empty: true,
            aligned: false,
            rows,
            numbers: Vec::new(),
        }),
    }
}

fn parse_equation_array(
    reader: &mut PartReader,
    node: NodeId,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let settings_node = doc.child(node, M, "eqArrPr");
    let row_nodes: Vec<NodeId> = doc
        .child_elements(node)
        .filter(|n| doc.is(*n, M, "e"))
        .collect();
    let aligned = row_nodes.iter().any(|&row| has_alignment_amp(doc, row));
    let control = make_control(reader, settings_node, script);
    let mut settings = matrix_settings(reader, settings_node);
    settings.kind = GridKind::EquationArray;
    settings.aligned = aligned;
    settings.fills_column = flag(doc, settings_node, "maxDist").unwrap_or(false);
    let (rows, numbers) = row_nodes
        .into_iter()
        .map(|row| {
            // a row without an alignment point stands in the middle of the first pair of columns.
            let jc = if has_alignment_amp(doc, row) {
                CellJustification::Right
            } else {
                CellJustification::Center
            };
            let mut part = parse_part(reader, row, script, None, false);
            join_ampersands(&mut part);
            hide_lone_normal_signs(&mut part);
            let (equation, number) = split_at_number(part);
            (vec![(jc, equation)], number)
        })
        .unzip();
    StructureAtom {
        control,
        kind: StructureKind::Grid(GridAtom {
            settings,
            placeholder_empty: false,
            aligned,
            rows,
            numbers,
        }),
    }
}

/// Moves each `&` that ends a math run of a row of an equation array to the start of the math run
/// after it, so that the operator after an alignment point has the spacing that it has when one
/// run holds both. Runs with a tracked change among them stay as they are.
fn join_ampersands(part: &mut MathPart) {
    if !part.changes.is_empty() {
        return;
    }
    let mut ampersands = String::new();
    for index in 0..part.items.len() {
        if let Some(MathItem::MathRun(run)) = part.items.get_mut(index) {
            run.text.insert_str(0, &std::mem::take(&mut ampersands));
        }
        let Some([MathItem::MathRun(run), MathItem::MathRun(_)]) =
            part.items.get_mut(index..index + 2)
        else {
            continue;
        };
        let kept = run.text.trim_end_matches('&').len();
        ampersands = run.text.split_off(kept);
    }
    part.items
        .retain(|item| !matches!(item, MathItem::MathRun(run) if run.text.is_empty()));
}

/// Hides each run of normal text (`m:nor`) of a row of an equation array that is a lone `#` or
/// `&`, without normal text beside it, which is not drawn.
fn hide_lone_normal_signs(part: &mut MathPart) {
    let is_normal: Vec<bool> = (part.items.iter())
        .map(|item| matches!(item, MathItem::NormalRun(_)))
        .collect();
    let normal = |index: Option<usize>| {
        index.is_some_and(|index| is_normal.get(index).copied().unwrap_or(false))
    };
    for (index, item) in part.items.iter_mut().enumerate() {
        if normal(index.checked_sub(1)) || normal(Some(index + 1)) {
            continue;
        }
        let MathItem::NormalRun(run) = item else {
            continue;
        };
        let sign = match spacing::run_text(run) {
            Some("#") => '#',
            Some("&") => '&',
            _ => continue,
        };
        run.content = vec![Content::Matrix(MatrixMark::HiddenSign(sign))];
    }
}

/// Splits a row of an equation array after its first `#` into the equation, which ends in the
/// `#`, and the equation number, without any further `#`. A `#` of normal text (`m:nor`) splits
/// nothing.
fn split_at_number(part: MathPart) -> (MathPart, Option<MathPart>) {
    let Some((at, before, after)) = (part.items.iter().enumerate()).find_map(|(at, item)| {
        let MathItem::MathRun(run) = item else {
            return None;
        };
        let (before, after) = run.text.split_at_checked(run.text.find(NUMBER_SIGN)? + 1)?;
        Some((
            at,
            run_piece(run, before, true),
            run_piece(run, after, false),
        ))
    }) else {
        return (part, None);
    };
    let mut equation = part;
    let cut = at + 1;
    let pieces = 1 + usize::from(after.is_some());
    equation
        .items
        .splice(at..=at, before.into_iter().chain(after));
    let mut number = MathPart {
        items: equation.items.split_off(cut),
        changes: Vec::new(),
    };
    for item in &mut number.items {
        if let MathItem::MathRun(run) = item {
            run.text.retain(|ch| ch != NUMBER_SIGN);
        }
    }
    // a change around the split run holds both of its pieces.
    let moved = |index: usize| {
        if index > at {
            index + pieces - 1
        } else {
            index
        }
    };
    for ChangeSpan { start, end, mark } in std::mem::take(&mut equation.changes) {
        let (start, end) = (moved(start), moved(end));
        for (part, start, end) in [
            (&mut equation, start, end.min(cut)),
            (
                &mut number,
                start.saturating_sub(cut),
                end.saturating_sub(cut),
            ),
        ] {
            if start < end {
                part.changes.push(ChangeSpan { start, end, mark });
            }
        }
    }
    (equation, Some(number))
}

/// The part `text` of the math run `run`, at its start (`first`) or after it, unless it is empty.
fn run_piece(run: &MathRunAtom, text: &str, first: bool) -> Option<MathItem> {
    (!text.is_empty()).then(|| {
        MathItem::MathRun(Box::new(MathRunAtom {
            text: text.to_owned(),
            letters: run.letters,
            style: run.style.clone(),
            props: run.props.clone(),
            script: run.script,
            unary_leading_sign: run.unary_leading_sign && first,
        }))
    })
}

fn is_normal_run(doc: &Document, run: NodeId) -> bool {
    doc.child(run, M, "rPr")
        .and_then(|p| doc.child(p, M, "nor"))
        .is_some()
}

fn has_alignment_amp(doc: &Document, row: NodeId) -> bool {
    doc.child_elements(row)
        .filter(|&n| doc.is(n, M, "r") && !is_normal_run(doc, n))
        .flat_map(|r| doc.child_elements(r))
        .filter(|&t| doc.is(t, M, "t"))
        .any(|t| doc.text_content(t).contains('&'))
}

/// A rule of the spacing of a matrix's rows (`m:rSpRule`) or columns (`m:cGpRule`), by its value.
#[derive(Clone, Copy)]
enum SpacingRule {
    Single,
    OneAndAHalf,
    Double,
    Exactly,
    Halves,
}

const SPACING_RULES: [SpacingRule; 5] = [
    SpacingRule::Single,
    SpacingRule::OneAndAHalf,
    SpacingRule::Double,
    SpacingRule::Exactly,
    SpacingRule::Halves,
];

fn matrix_settings(reader: &mut PartReader, settings: Option<NodeId>) -> MatrixSettings {
    let doc = reader.doc;
    let setting = |name: &str| settings.and_then(|p| doc.child(p, M, name));
    let base = setting("baseJc")
        .and_then(|n| reader.enumeration_in(n, (Some(M), "val"), MATRIX_BASE))
        .unwrap_or_default();
    let number = |reader: &mut PartReader, name: &str| {
        setting(name)
            .and_then(|n| reader.or_missing_in(n, (Some(M), "val"), crate::numbers::decimal))
    };
    let rule = |reader: &mut PartReader, name: &str| {
        number(reader, name)
            .and_then(|value| usize::try_from(value).ok())
            .and_then(|value| SPACING_RULES.get(value).copied())
    };
    let distance = number(reader, "rSp").unwrap_or(0).max(0);
    let rows = match rule(reader, "rSpRule") {
        Some(SpacingRule::OneAndAHalf) => RowSpacing::OneAndAHalf,
        Some(SpacingRule::Double) => RowSpacing::Double,
        Some(SpacingRule::Exactly) => {
            Length::from_twips(distance).map_or(RowSpacing::Single, RowSpacing::Exactly)
        }
        Some(SpacingRule::Halves) => RowSpacing::HalfLines(distance),
        Some(SpacingRule::Single) | None => RowSpacing::Single,
    };
    let gap = number(reader, "cGp").unwrap_or(0).max(0);
    let columns = match rule(reader, "cGpRule") {
        Some(SpacingRule::OneAndAHalf) => ColumnSpacing::OneAndAHalf,
        Some(SpacingRule::Double) => ColumnSpacing::Double,
        Some(SpacingRule::Exactly) => {
            Length::from_twips(gap).map_or(ColumnSpacing::Single, ColumnSpacing::Exactly)
        }
        Some(SpacingRule::Halves) => ColumnSpacing::HalfEms(gap),
        Some(SpacingRule::Single) | None => ColumnSpacing::Single,
    };
    let column_width = number(reader, "cSp")
        .and_then(|twips| Length::from_twips(twips.max(0)))
        .unwrap_or(Length::ZERO);
    MatrixSettings {
        kind: GridKind::Matrix,
        base,
        rows,
        columns,
        column_width,
        aligned: false,
        fills_column: false,
    }
}

fn column_justifications(
    reader: &mut PartReader,
    settings: Option<NodeId>,
) -> Vec<CellJustification> {
    let doc = reader.doc;
    let Some(columns) = settings.and_then(|p| doc.child(p, M, "mcs")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for column in doc.child_elements(columns).filter(|n| doc.is(*n, M, "mc")) {
        let props = doc.child(column, M, "mcPr");
        let setting = |name: &str| props.and_then(|p| doc.child(p, M, name));
        let count = setting("count")
            .and_then(|n| reader.or_missing_in(n, (Some(M), "val"), crate::numbers::decimal))
            .unwrap_or(1)
            .clamp(1, crate::params::MATH_MATRIX_COLUMNS);
        let justification = setting("mcJc")
            .and_then(|n| reader.enumeration_in(n, (Some(M), "val"), CELL_JUSTIFICATION))
            .unwrap_or_default();
        let count = usize::try_from(count).unwrap_or(1);
        out.extend(std::iter::repeat_n(justification, count));
    }
    out
}

fn parse_sub_superscript(
    reader: &mut PartReader,
    node: NodeId,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "sSubSupPr");
    let control = make_control(reader, settings, script);
    let align_scripts = flag(doc, settings, "alnScr").unwrap_or(false);
    let step = steps_in(reader, settings, script);
    let start = base_box(doc, node).map(ScriptMark::BoxStart);
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, script, None, true));
    let lower_node = doc.child(node, M, "sub");
    let upper_node = doc.child(node, M, "sup");
    let stacked = lower_node.is_some() && upper_node.is_some();
    let sub = lower_node.map(|n| {
        let s = step(MathStep::Subscript);
        ScriptedPart {
            part: parse_part(reader, n, s, None, false),
            script: s,
        }
    });
    let upper = if stacked {
        MathStep::SuperscriptBesideSubscript
    } else {
        MathStep::Superscript
    };
    let sup = upper_node.map(|n| {
        let s = step(upper);
        ScriptedPart {
            part: parse_part(reader, n, s, None, false),
            script: s,
        }
    });
    StructureAtom {
        control,
        kind: StructureKind::Script(ScriptAtom {
            box_start: start,
            parts: ScriptParts::SubSup(Box::new(SubSupParts {
                base,
                sub,
                sup,
                align_scripts,
            })),
        }),
    }
}

fn parse_script_structure(
    reader: &mut PartReader,
    node: NodeId,
    local: &str,
    script: MathScript,
) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, &format!("{local}Pr"));
    let upper = if doc.child(node, M, "sub").is_some() {
        MathStep::SuperscriptBesideSubscript
    } else {
        MathStep::Superscript
    };
    let size = control_size(reader, settings);
    let start = base_box(doc, node).map(ScriptMark::BoxStart);
    let control = make_control(reader, settings, script);
    let mut children = Vec::new();
    for child in doc.child_elements(node) {
        if doc.is(child, M, "sup") {
            let s = script.inside(upper, size);
            children.push(ScriptChild::Sup(
                parse_part(reader, child, s, None, false),
                s,
            ));
        } else if doc.is(child, M, "sub") {
            let s = script.inside(MathStep::Subscript, size);
            children.push(ScriptChild::Sub(
                parse_part(reader, child, s, None, false),
                s,
            ));
        } else if doc.is(child, M, "e") {
            children.push(ScriptChild::Base(parse_part(
                reader, child, script, None, true,
            )));
        }
    }
    StructureAtom {
        control,
        kind: StructureKind::Script(ScriptAtom {
            box_start: start,
            parts: ScriptParts::Single(children),
        }),
    }
}

fn parse_pre_scripts(reader: &mut PartReader, node: NodeId, script: MathScript) -> StructureAtom {
    let doc = reader.doc;
    let settings = doc.child(node, M, "sPrePr");
    let control = make_control(reader, settings, script);
    let step = steps_in(reader, settings, script);
    let base_box = pre_base_box(doc, node);
    let lower_script = step(MathStep::Subscript);
    let upper_script = step(MathStep::SuperscriptBesideSubscript);
    let sub = doc
        .child(node, M, "sub")
        .map(|n| parse_part(reader, n, lower_script, None, false));
    let sup = doc
        .child(node, M, "sup")
        .map(|n| parse_part(reader, n, upper_script, None, false));
    let base = doc
        .child(node, M, "e")
        .map(|b| parse_part(reader, b, script, None, true));
    StructureAtom {
        control,
        kind: StructureKind::PreScript(PreScriptAtom {
            base_box,
            sub,
            sub_script: lower_script,
            sup,
            sup_script: upper_script,
            base,
        }),
    }
}

/// The kind of box that the base (`m:e`) of the script structure `node` is, or may be
/// ([`BaseBox`]), for the scripts after it: when it holds a structure that is a box, or ends in
/// delimiters or in a run of normal text; none for a base that is no box.
fn base_box(doc: &Document, node: NodeId) -> Option<BaseBox> {
    let elements = base_elements(doc, node)?;
    if holds_box(doc, &elements) {
        return Some(BaseBox::Structure);
    }
    match elements.last() {
        Some(&("d", _)) => Some(BaseBox::Delimited),
        Some(&("r", run)) if is_normal_run(doc, run) => Some(BaseBox::NormalText),
        _ => None,
    }
}

/// The kinds of box that the base (`m:e`) of the pre-script structure `node` may be
/// ([`PreBaseBoxes`]): one by a structure that is a box in it or by delimiters that end it, and
/// one by a first run of normal text, beside which the pre-scripts stand.
fn pre_base_box(doc: &Document, node: NodeId) -> PreBaseBoxes {
    let Some(elements) = base_elements(doc, node) else {
        return PreBaseBoxes::default();
    };
    let by_content = if holds_box(doc, &elements) {
        Some(BaseBox::Structure)
    } else if matches!(elements.last(), Some(&("d", _))) {
        Some(BaseBox::Delimited)
    } else {
        None
    };
    let normal_first = matches!(elements.first(), Some(&("r", run)) if is_normal_run(doc, run));
    PreBaseBoxes {
        by_content,
        normal_first,
    }
}

/// The math elements of the base (`m:e`) of the script structure `node`, with their names,
/// without its properties.
fn base_elements(doc: &Document, node: NodeId) -> Option<Vec<(&str, NodeId)>> {
    let base = doc.child(node, M, "e")?;
    Some(
        doc.child_elements(base)
            .filter_map(|child| {
                let name = doc.element(child).map_or("", |e| e.name.local);
                (doc.is(child, M, name) && !name.ends_with("Pr")).then_some((name, child))
            })
            .collect(),
    )
}

/// Whether one of a base's `elements` is a structure that makes the base a box: a radical, a
/// fraction, a script structure or a bar over its content.
fn holds_box(doc: &Document, elements: &[(&str, NodeId)]) -> bool {
    elements.iter().any(|&(name, child)| match name {
        "rad" | "f" | "sSub" | "sSup" | "sSubSup" | "sPre" => true,
        "bar" => overbar(doc, child),
        _ => false,
    })
}

fn overbar(doc: &Document, node: NodeId) -> bool {
    doc.child(node, M, "barPr")
        .and_then(|props| doc.child(props, M, "pos"))
        .and_then(|pos| doc.attribute(pos, Some(M), "val"))
        == Some("top")
}

fn control_size(reader: &mut PartReader, settings: Option<NodeId>) -> Option<i64> {
    let doc = reader.doc;
    settings
        .and_then(|p| doc.child(p, M, "ctrlPr"))
        .and_then(|c| doc.child(c, W, "rPr"))
        .and_then(|rpr| RunProps::read(reader, rpr).size)
}

fn steps_in(
    reader: &mut PartReader,
    settings: Option<NodeId>,
    script: MathScript,
) -> impl Fn(MathStep) -> MathScript + use<> {
    let size = control_size(reader, settings);
    move |step| script.inside(step, size)
}

fn control_props(
    reader: &mut PartReader,
    settings: Option<NodeId>,
    script: MathScript,
) -> RunProps {
    let doc = reader.doc;
    let mut props = settings
        .and_then(|p| doc.child(p, M, "ctrlPr"))
        .and_then(|c| doc.child(c, W, "rPr"))
        .map_or_default(|rpr| RunProps::read(reader, rpr));
    if !script.in_no_structure() {
        props.size = script.outermost_size();
    }
    props.apply(&math_props(script));
    props
}

fn apply_math_run_font(props: &mut RunProps, style: LetterStyle) {
    let default = || FontRef::Name(MATH_FONT.to_owned());
    let own_other = |slot: &Option<FontRef>| {
        slot.as_ref().is_some_and(
            |font| !matches!(font, FontRef::Name(name) if name.eq_ignore_ascii_case(MATH_FONT)),
        )
    };
    let has_slot = props.font_ascii.is_some() || props.font_hansi.is_some();
    if !has_slot {
        props.font_ascii = Some(default());
        props.font_hansi = Some(default());
    }
    let may_use_other = own_other(&props.font_ascii)
        || own_other(&props.font_hansi)
        || (has_slot && (props.font_ascii.is_none() || props.font_hansi.is_none()));
    props.math = Some(true);
    if may_use_other {
        if matches!(style, LetterStyle::Bold | LetterStyle::BoldItalic) {
            props.bold = Some(true);
        }
        if matches!(style, LetterStyle::Italic | LetterStyle::BoldItalic) {
            props.italic = Some(true);
        }
    }
}

/// The character that Word shows for `ch` in an equation: the asterisk operator for an asterisk,
/// the minus sign for a hyphen or en/em dash, and the prime for an apostrophe.
fn shown(ch: char) -> char {
    match ch {
        '*' => '\u{2217}',
        '-' | '\u{2013}' | '\u{2014}' => '\u{2212}',
        '\'' => PRIME,
        other => other,
    }
}

/// A Latin letter, digit or Greek letter of a math run in the run's alphabet (`m:scr`) and
/// style (`m:sty`): its character of the Mathematical Alphanumeric Symbols block, or of the
/// Letterlike Symbols block where Word draws that one, such as the italic small h or the
/// double-struck capital R. An alphabet without the style's form of the character takes the
/// form of the first of the style's fallbacks ([`LetterStyle::fallbacks`]) that it has, such as
/// the script letters for italic script letters; where it has none of them, such as the script
/// alphabet for digits and Greek letters, the character stays as it is. Plain roman letters are
/// the characters themselves.
fn letter(ch: char, letters: Letters) -> char {
    letters
        .style
        .fallbacks()
        .iter()
        .find_map(|&style| alphabet_form(ch, letters.alphabet, style))
        .unwrap_or(ch)
}

/// The form of `ch` in `alphabet` and `style`, when the block has one.
fn alphabet_form(ch: char, alphabet: MathAlphabet, style: LetterStyle) -> Option<char> {
    let forms = ALPHABET_FORMS
        .iter()
        .find(|forms| forms.alphabet == alphabet && forms.style == style)?;
    let after = |first: char, start: char| {
        char::from_u32(u32::from(first) + (u32::from(ch) - u32::from(start)))
    };
    let form = match ch {
        'A'..='Z' => after(forms.latin.0, 'A'),
        'a'..='z' => after(forms.latin.1, 'a'),
        '0'..='9' => after(forms.digits?, '0'),
        _ => greek(ch, forms.greek?),
    }?;
    Some(
        LETTERLIKE
            .iter()
            .find(|&&(free, _)| free == form)
            .map_or(form, |&(_, letterlike)| letterlike),
    )
}

/// The forms of one alphabet in one style in the Mathematical Alphanumeric Symbols block: its
/// first capital and first small Latin letter, its first digit and its Greek letters, where the
/// block has them.
struct AlphabetForms {
    alphabet: MathAlphabet,
    style: LetterStyle,
    latin: (char, char),
    digits: Option<char>,
    greek: Option<&'static GreekForms>,
}

/// The alphabets and styles that the block has, all but the plain roman letters, which are the
/// characters themselves.
const ALPHABET_FORMS: [AlphabetForms; 13] = [
    AlphabetForms {
        alphabet: MathAlphabet::Roman,
        style: LetterStyle::Bold,
        latin: ('\u{1D400}', '\u{1D41A}'),
        digits: Some('\u{1D7CE}'),
        greek: Some(&BOLD_GREEK),
    },
    AlphabetForms {
        alphabet: MathAlphabet::Roman,
        style: LetterStyle::Italic,
        latin: ('\u{1D434}', '\u{1D44E}'),
        digits: None,
        greek: Some(&ITALIC_GREEK),
    },
    AlphabetForms {
        alphabet: MathAlphabet::Roman,
        style: LetterStyle::BoldItalic,
        latin: ('\u{1D468}', '\u{1D482}'),
        digits: None,
        greek: Some(&BOLD_ITALIC_GREEK),
    },
    AlphabetForms {
        alphabet: MathAlphabet::Script,
        style: LetterStyle::Plain,
        latin: ('\u{1D49C}', '\u{1D4B6}'),
        digits: None,
        greek: None,
    },
    AlphabetForms {
        alphabet: MathAlphabet::Script,
        style: LetterStyle::Bold,
        latin: ('\u{1D4D0}', '\u{1D4EA}'),
        digits: None,
        greek: None,
    },
    AlphabetForms {
        alphabet: MathAlphabet::Fraktur,
        style: LetterStyle::Plain,
        latin: ('\u{1D504}', '\u{1D51E}'),
        digits: None,
        greek: None,
    },
    AlphabetForms {
        alphabet: MathAlphabet::Fraktur,
        style: LetterStyle::Bold,
        latin: ('\u{1D56C}', '\u{1D586}'),
        digits: None,
        greek: None,
    },
    AlphabetForms {
        alphabet: MathAlphabet::DoubleStruck,
        style: LetterStyle::Plain,
        latin: ('\u{1D538}', '\u{1D552}'),
        digits: Some('\u{1D7D8}'),
        greek: None,
    },
    AlphabetForms {
        alphabet: MathAlphabet::SansSerif,
        style: LetterStyle::Plain,
        latin: ('\u{1D5A0}', '\u{1D5BA}'),
        digits: Some('\u{1D7E2}'),
        greek: None,
    },
    AlphabetForms {
        alphabet: MathAlphabet::SansSerif,
        style: LetterStyle::Bold,
        latin: ('\u{1D5D4}', '\u{1D5EE}'),
        digits: Some('\u{1D7EC}'),
        greek: Some(&SANS_BOLD_GREEK),
    },
    AlphabetForms {
        alphabet: MathAlphabet::SansSerif,
        style: LetterStyle::Italic,
        latin: ('\u{1D608}', '\u{1D622}'),
        digits: None,
        greek: None,
    },
    AlphabetForms {
        alphabet: MathAlphabet::SansSerif,
        style: LetterStyle::BoldItalic,
        latin: ('\u{1D63C}', '\u{1D656}'),
        digits: None,
        greek: Some(&SANS_BOLD_ITALIC_GREEK),
    },
    AlphabetForms {
        alphabet: MathAlphabet::Monospace,
        style: LetterStyle::Plain,
        latin: ('\u{1D670}', '\u{1D68A}'),
        digits: Some('\u{1D7F6}'),
        greek: None,
    },
];

/// The places of Latin letters that the Mathematical Alphanumeric Symbols block leaves free,
/// each with the letter of the Letterlike Symbols block that stands for it, and the script small
/// l, which Word draws as the letterlike script small l.
const LETTERLIKE: [(char, char); 25] = [
    ('\u{1D455}', '\u{210E}'),
    ('\u{1D4C1}', '\u{2113}'),
    ('\u{1D49D}', '\u{212C}'),
    ('\u{1D4A0}', '\u{2130}'),
    ('\u{1D4A1}', '\u{2131}'),
    ('\u{1D4A3}', '\u{210B}'),
    ('\u{1D4A4}', '\u{2110}'),
    ('\u{1D4A7}', '\u{2112}'),
    ('\u{1D4A8}', '\u{2133}'),
    ('\u{1D4AD}', '\u{211B}'),
    ('\u{1D4BA}', '\u{212F}'),
    ('\u{1D4BC}', '\u{210A}'),
    ('\u{1D4C4}', '\u{2134}'),
    ('\u{1D506}', '\u{212D}'),
    ('\u{1D50B}', '\u{210C}'),
    ('\u{1D50C}', '\u{2111}'),
    ('\u{1D515}', '\u{211C}'),
    ('\u{1D51D}', '\u{2128}'),
    ('\u{1D53A}', '\u{2102}'),
    ('\u{1D53F}', '\u{210D}'),
    ('\u{1D545}', '\u{2115}'),
    ('\u{1D547}', '\u{2119}'),
    ('\u{1D548}', '\u{211A}'),
    ('\u{1D549}', '\u{211D}'),
    ('\u{1D551}', '\u{2124}'),
];

const GREEK_VARIANTS: [char; 6] = [
    '\u{03F5}', '\u{03D1}', '\u{03F0}', '\u{03D5}', '\u{03F1}', '\u{03D6}',
];

/// The Greek letters of one alphabet and style: the first capital, the nabla, the first small
/// letter, the partial differential and the first of the variant forms ([`GREEK_VARIANTS`]).
struct GreekForms {
    capitals: char,
    nabla: char,
    small: char,
    partial: char,
    variants: char,
}

const BOLD_GREEK: GreekForms = GreekForms {
    capitals: '\u{1D6A8}',
    nabla: '\u{1D6C1}',
    small: '\u{1D6C2}',
    partial: '\u{1D6DB}',
    variants: '\u{1D6DC}',
};

const ITALIC_GREEK: GreekForms = GreekForms {
    capitals: '\u{1D6E2}',
    nabla: '\u{1D6FB}',
    small: '\u{1D6FC}',
    partial: '\u{1D715}',
    variants: '\u{1D716}',
};

const BOLD_ITALIC_GREEK: GreekForms = GreekForms {
    capitals: '\u{1D71C}',
    nabla: '\u{1D735}',
    small: '\u{1D736}',
    partial: '\u{1D74F}',
    variants: '\u{1D750}',
};

const SANS_BOLD_GREEK: GreekForms = GreekForms {
    capitals: '\u{1D756}',
    nabla: '\u{1D76F}',
    small: '\u{1D770}',
    partial: '\u{1D789}',
    variants: '\u{1D78A}',
};

const SANS_BOLD_ITALIC_GREEK: GreekForms = GreekForms {
    capitals: '\u{1D790}',
    nabla: '\u{1D7A9}',
    small: '\u{1D7AA}',
    partial: '\u{1D7C3}',
    variants: '\u{1D7C4}',
};

/// The form of the Greek letter, nabla or partial differential `ch` among `forms`.
fn greek(ch: char, forms: &GreekForms) -> Option<char> {
    let after = |first: char, steps: u32| char::from_u32(u32::from(first) + steps);
    let from = |first: char, start: char| after(first, u32::from(ch) - u32::from(start));
    match ch {
        '\u{0391}'..='\u{03A1}' | '\u{03A3}'..='\u{03A9}' => from(forms.capitals, '\u{0391}'),
        '\u{2207}' => Some(forms.nabla),
        '\u{03B1}'..='\u{03C9}' => from(forms.small, '\u{03B1}'),
        '\u{2202}' => Some(forms.partial),
        _ => {
            let place = GREEK_VARIANTS.iter().position(|&v| v == ch)?;
            after(forms.variants, u32::try_from(place).ok()?)
        }
    }
}

const LETTER_STYLE: &Values<LetterStyle> = &Values::new(&[
    own("p", LetterStyle::Plain),
    own("b", LetterStyle::Bold),
    own("i", LetterStyle::Italic),
    own("bi", LetterStyle::BoldItalic),
]);

const MATH_ALPHABET: &Values<MathAlphabet> = &Values::new(&[
    own("roman", MathAlphabet::Roman),
    own("script", MathAlphabet::Script),
    own("fraktur", MathAlphabet::Fraktur),
    own("double-struck", MathAlphabet::DoubleStruck),
    own("sans-serif", MathAlphabet::SansSerif),
    own("monospace", MathAlphabet::Monospace),
]);

#[cfg(test)]
mod tests;
