//! Shared line-wrapping helpers for chart labels (category labels, data labels, legend entries,
//! and chart / axis titles).

use std::collections::VecDeque;

use f_office_units::Length;

use crate::character_class::CharacterClass;
use crate::kinsoku::{Kinsoku, breaks_between_cells};
use crate::props::EastAsianLanguage;

/// How [`wrap_text`] handles an unbreakable token wider than the line limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Overwide {
    /// Fail the wrap with [`WrapOutcome::Wider`] (used when over-wide upright labels fall back to
    /// turned labels or stay unwrapped).
    Fail,
    /// Keep the over-wide token intact on its own line.
    Keep,
    /// Break the over-wide token between characters into maximal fitting pieces (at least one
    /// character each), letting subsequent tokens append onto the last piece.
    SplitChars,
}

/// Where [`wrap_text`] splits a label into breakable pieces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BreakMode {
    /// Break at ASCII spaces only.
    Spaces,
    /// Break at ASCII spaces and after internal ASCII hyphens (`'-'` with bytes on both sides).
    SpacesAndHyphens,
    /// Split on embedded `'\n'` paragraphs first (stripping trailing `'\r'`, and trailing `' '`
    /// when keeping empty tokens), then break at ASCII spaces.
    NewlinesAndSpaces,
    /// Split on embedded `'\n'` paragraphs first (stripping trailing `'\r'`), then break at ASCII
    /// spaces and after internal ASCII hyphens (`'-'` with bytes on both sides).
    NewlinesSpacesAndHyphens,
}

/// Whether [`wrap_text`] keeps empty tokens from consecutive, leading, or trailing spaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EmptyTokens {
    /// Keep empty tokens (preserving consecutive/trailing spaces on single-line labels).
    Keep,
    /// Skip empty tokens.
    Skip,
}

/// Fast-path handling before tokenizing a label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WholeFit {
    /// Always tokenize and pack.
    Tokenize,
    /// Return the full text unchanged when it already fits within the limit.
    KeepIfFits,
    /// Return an empty line list for `""`, and otherwise keep the full text when it fits.
    EmptyNoneOrKeepIfFits,
}

/// Wrapping rules for plain-text chart labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WrapRules {
    /// Break opportunities (`'\n'`, `' '`, internal `'-'`).
    pub breaks: BreakMode,
    /// Empty-token handling between spaces.
    pub empty_tokens: EmptyTokens,
    /// Fast-path whole-label fit and empty-input handling.
    pub whole_fit: WholeFit,
    /// Policy for a single unbreakable token wider than the line limit.
    pub overwide: Overwide,
}

impl WrapRules {
    /// Column/line automatic category labels and data labels: break at `'\n'` and spaces, keep
    /// space runs, preserve trailing spaces on single-line labels, and report
    /// [`WrapOutcome::Wider`] when a non-empty word exceeds the limit.
    pub(super) const CATEGORY_OR_DATA: Self = Self {
        breaks: BreakMode::NewlinesAndSpaces,
        empty_tokens: EmptyTokens::Keep,
        whole_fit: WholeFit::Tokenize,
        overwide: Overwide::Fail,
    };

    /// Data labels in their own room: break at spaces and after internal hyphens (`'-'`), and
    /// split over-wide tokens between characters.
    pub(super) const DATA_LABEL: Self = Self {
        breaks: BreakMode::SpacesAndHyphens,
        empty_tokens: EmptyTokens::Keep,
        whole_fit: WholeFit::KeepIfFits,
        overwide: Overwide::SplitChars,
    };

    /// Horizontal bar left-edge category labels: fast-fit whole text, break at spaces and after
    /// internal hyphens (`'-'`), return no lines for empty text, and keep over-wide tokens intact.
    pub(super) const LEFT_CATEGORY: Self = Self {
        breaks: BreakMode::SpacesAndHyphens,
        empty_tokens: EmptyTokens::Keep,
        whole_fit: WholeFit::EmptyNoneOrKeepIfFits,
        overwide: Overwide::Keep,
    };

    /// Wrapped legend entry names: fast-fit whole text, break at spaces, skip empty tokens, and
    /// split over-wide words between characters.
    pub(super) const LEGEND_NAME: Self = Self {
        breaks: BreakMode::Spaces,
        empty_tokens: EmptyTokens::Skip,
        whole_fit: WholeFit::KeepIfFits,
        overwide: Overwide::SplitChars,
    };

    /// Vertical (`-90°`) category labels, and those beside a placed box of horizontal bars: fast-fit whole text, break at spaces and after internal
    /// hyphens (`'-'`), return no lines for empty text, and split over-wide tokens between
    /// characters.
    pub(super) const VERTICAL_CATEGORY: Self = Self {
        breaks: BreakMode::SpacesAndHyphens,
        empty_tokens: EmptyTokens::Keep,
        whole_fit: WholeFit::EmptyNoneOrKeepIfFits,
        overwide: Overwide::SplitChars,
    };

    /// Data-table category headers: fast-fit single-paragraph text, break at `'\n'`, spaces, and
    /// internal hyphens (`'-'`), return no lines for empty text, and split over-wide tokens
    /// between characters.
    pub(super) const DATA_TABLE_HEADER: Self = Self {
        breaks: BreakMode::NewlinesSpacesAndHyphens,
        empty_tokens: EmptyTokens::Keep,
        whole_fit: WholeFit::EmptyNoneOrKeepIfFits,
        overwide: Overwide::SplitChars,
    };
}

/// Wrapped lines of one label together with the widest measured line width.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct WrappedLines {
    /// Wrapped line strings, in top-to-bottom order.
    pub lines: Vec<String>,
    /// Widest measured width among [`Self::lines`] (`Length::ZERO` when empty), with
    /// [`Self::tail`].
    pub widest: Length,
    /// The part of [`Self::widest`] behind the widest line that only spaces take: the lines
    /// center before it.
    pub tail: Length,
}

/// Outcome of [`wrap_text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WrapOutcome {
    /// Wrapped lines and their widest measured width.
    Lines(WrappedLines),
    /// A token alone exceeded the limit under [`Overwide::Fail`].
    Wider,
}

/// One wrapped line of a space-preserving category label together with its trimmed width,
/// trailing/break space count, and whether an explicit `'\n'` ended its paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SpacedLine {
    /// Line text without trailing spaces.
    pub text: String,
    /// Measured width of [`Self::text`].
    pub width: Length,
    /// Number of ASCII spaces following this line (break spaces on a soft wrap, or trailing
    /// spaces at the end of a paragraph).
    pub trail_spaces: usize,
    /// Whether an explicit `'\n'` immediately followed this line's paragraph.
    pub newline_after: bool,
}

/// Outcome of [`wrap_spaced_paragraphs`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SpacedWrap {
    /// Wrapped lines across all paragraphs of the label.
    Lines(Vec<SpacedLine>),
    /// A non-empty word exceeded the limit under [`Overwide::Fail`].
    Wider,
}

/// Wraps `text` paragraph by paragraph on `'\n'` and ASCII space runs (preserving consecutive
/// internal spaces when testing line fit without spawning blank lines when a space run alone
/// exceeds `limit`). Returns `None` only when `measure` fails.
pub(super) fn wrap_spaced_paragraphs(
    text: &str,
    limit: Length,
    overwide: Overwide,
    mut measure: impl FnMut(&str) -> Option<Length>,
) -> Option<SpacedWrap> {
    let paras: Vec<&str> = text.split('\n').collect();
    let last_para = paras.len().saturating_sub(1);
    let mut out = Vec::new();
    for (idx, para) in paras.into_iter().enumerate() {
        let clean = para.trim_end_matches('\r');
        let newline_after = idx < last_para;
        if !pack_space_runs(
            clean,
            limit,
            overwide,
            newline_after,
            &mut measure,
            &mut out,
        )? {
            return Some(SpacedWrap::Wider);
        }
    }
    Some(SpacedWrap::Lines(out))
}

/// Leftward centering shift when a category label ends with a trailing ASCII space: Word centers
/// each line on its trimmed width relative to the widest trimmed line, then centers the outer
/// bounding box (including trailing/break spaces on every line, plus half an em for an explicit
/// newline after trailing spaces) on the category middle.
pub(super) fn trailing_space_shift(
    text: &str,
    lines: &[SpacedLine],
    space_w: Length,
    em_w: Length,
) -> Option<Length> {
    Some(trailing_space_room(text, lines, space_w, em_w)?.div_toward_zero(2))
}

/// The room that the spaces behind the lines of a label take beyond its widest trimmed line, when
/// the label ends with an ASCII space: the lines center on their trimmed widths, and the box
/// around them holds the spaces behind each.
fn trailing_space_room(
    text: &str,
    lines: &[SpacedLine],
    space_w: Length,
    em_w: Length,
) -> Option<Length> {
    if !text.ends_with(' ') || lines.is_empty() {
        return Some(Length::ZERO);
    }
    let max_trimmed = lines.iter().map(|l| l.width).max().unwrap_or(Length::ZERO);
    let half_max = max_trimmed.div_toward_zero(2);
    let mut box_right = half_max;
    for line in lines {
        let trail = space_w.checked_mul(i64::try_from(line.trail_spaces).ok()?)?;
        let nl_extra = if line.newline_after && line.trail_spaces > 0 {
            em_w.div_toward_zero(2)
        } else {
            Length::ZERO
        };
        let right = line.width.div_toward_zero(2) + trail + nl_extra;
        box_right = box_right.max(right);
    }
    Some((box_right - half_max).max(Length::ZERO))
}

/// Non-empty paragraph split into leading spaces, words with their preceding space counts, and
/// trailing spaces.
struct SpaceRuns<'a> {
    leading: usize,
    words: Vec<(&'a str, usize)>,
    trailing: usize,
}

/// Splits `para` into [`SpaceRuns`], or `None` when `para` is empty or contains only ASCII spaces.
fn split_space_runs(para: &str) -> Option<SpaceRuns<'_>> {
    let trimmed_start = para.trim_start_matches(' ');
    if trimmed_start.is_empty() {
        return None;
    }
    let leading = para.len() - trimmed_start.len();
    let mut words = Vec::new();
    let mut rest = trimmed_start;
    let mut spaces_before = 0;
    while !rest.is_empty() {
        let word_end = rest.find(' ').unwrap_or(rest.len());
        let (word, after_word) = rest.split_at(word_end);
        words.push((word, spaces_before));
        let next = after_word.trim_start_matches(' ');
        spaces_before = after_word.len() - next.len();
        rest = next;
    }
    Some(SpaceRuns {
        leading,
        words,
        trailing: spaces_before,
    })
}

/// Packs one paragraph's space-separated words into `out`; returns `Some(false)` when an over-wide
/// word fails under [`Overwide::Fail`].
fn pack_space_runs(
    para: &str,
    limit: Length,
    overwide: Overwide,
    newline_after: bool,
    measure: &mut impl FnMut(&str) -> Option<Length>,
    out: &mut Vec<SpacedLine>,
) -> Option<bool> {
    let Some(SpaceRuns {
        leading,
        words,
        trailing,
    }) = split_space_runs(para)
    else {
        out.push(SpacedLine {
            text: String::new(),
            width: Length::ZERO,
            trail_spaces: para.len(),
            newline_after,
        });
        return Some(true);
    };
    let start_idx = out.len();
    for (word_idx, (word, spaces)) in words.into_iter().enumerate() {
        if word_idx > 0 && try_append_spaced(out.last_mut(), word, spaces, limit, measure)? {
            continue;
        }
        if out.len() > start_idx
            && let Some(prev) = out.last_mut()
        {
            prev.trail_spaces = spaces;
        }
        let text = if word_idx == 0 && leading > 0 {
            format!("{}{word}", " ".repeat(leading))
        } else {
            word.to_owned()
        };
        let width = measure(&text)?;
        if overwide == Overwide::Fail && width > limit {
            return Some(false);
        }
        out.push(SpacedLine {
            text,
            width,
            trail_spaces: 0,
            newline_after: false,
        });
    }
    if let Some(last) = out.last_mut() {
        last.trail_spaces = trailing;
        last.newline_after = newline_after;
    }
    Some(true)
}

/// Tries to append `spaces` spaces and `word` onto `last` if it stays within `limit`.
fn try_append_spaced(
    last: Option<&mut SpacedLine>,
    word: &str,
    spaces: usize,
    limit: Length,
    measure: &mut impl FnMut(&str) -> Option<Length>,
) -> Option<bool> {
    let Some(last) = last else {
        return Some(false);
    };
    let joined = format!("{}{}{word}", last.text, " ".repeat(spaces));
    let width = measure(&joined)?;
    if width <= limit {
        last.text = joined;
        last.width = width;
        return Some(true);
    }
    Some(false)
}

/// Result of the fast-path whole-label fit check before tokenizing.
enum EarlyFit {
    /// Text did not short-circuit and should be tokenized.
    Miss,
    /// Text short-circuited directly to an outcome.
    Hit(WrapOutcome),
}

/// Fast-path whole-label fit before tokenizing, honoring [`WholeFit`] and embedded newlines.
fn try_whole_fit(
    text: &str,
    limit: Length,
    rules: WrapRules,
    measure: &mut impl FnMut(&str) -> Option<Length>,
) -> Option<EarlyFit> {
    if rules.whole_fit == WholeFit::EmptyNoneOrKeepIfFits && text.is_empty() {
        return Some(EarlyFit::Hit(WrapOutcome::Lines(WrappedLines::default())));
    }
    let has_newline_break = matches!(
        rules.breaks,
        BreakMode::NewlinesAndSpaces | BreakMode::NewlinesSpacesAndHyphens
    ) && text.contains('\n');
    if rules.whole_fit == WholeFit::Tokenize || has_newline_break {
        return Some(EarlyFit::Miss);
    }
    let whole = measure(text)?;
    Some(if whole <= limit {
        EarlyFit::Hit(WrapOutcome::Lines(WrappedLines {
            lines: vec![text.to_owned()],
            widest: whole,
            tail: Length::ZERO,
        }))
    } else {
        EarlyFit::Miss
    })
}

/// Wraps plain-text `text` into lines whose `measure` is at most `limit` under `rules`, returning
/// the lines together with their widest measured width so callers never re-measure them. Returns
/// `None` only when `measure` fails.
pub(super) fn wrap_text(
    text: &str,
    limit: Length,
    rules: WrapRules,
    mut measure: impl FnMut(&str) -> Option<Length>,
) -> Option<WrapOutcome> {
    if let EarlyFit::Hit(early) = try_whole_fit(text, limit, rules, &mut measure)? {
        return Some(early);
    }
    if rules.breaks == BreakMode::NewlinesSpacesAndHyphens {
        return wrap_newline_hyphen_paragraphs(text, limit, rules, &mut measure);
    }
    if rules.breaks == BreakMode::NewlinesAndSpaces {
        let SpacedWrap::Lines(mut spaced) =
            wrap_spaced_paragraphs(text, limit, rules.overwide, &mut measure)?
        else {
            return Some(WrapOutcome::Wider);
        };
        if !text.contains('\n')
            && let [only] = spaced.as_mut_slice()
            && only.trail_spaces > 0
        {
            let with_trail = format!("{}{}", only.text, " ".repeat(only.trail_spaces));
            let w = measure(&with_trail)?;
            if w <= limit {
                only.text = with_trail;
                only.width = w;
            }
        }
        let widest = spaced.iter().map(|l| l.width).max().unwrap_or(Length::ZERO);
        let lines = spaced.into_iter().map(|l| l.text).collect();
        return Some(WrapOutcome::Lines(WrappedLines {
            lines,
            widest,
            tail: Length::ZERO,
        }));
    }
    let WrapOutcome::Lines(packed) = pack_paragraph(text, limit, rules, &mut measure)? else {
        return Some(WrapOutcome::Wider);
    };
    if rules.breaks != BreakMode::SpacesAndHyphens || packed.lines.len() < 2 {
        return Some(WrapOutcome::Lines(packed));
    }
    Some(WrapOutcome::Lines(with_tail(text, &packed, &mut measure)?))
}

/// The lines `packed` of the broken name `text` without the spaces behind them, and with the room
/// that these take ([`trailing_space_room`]).
fn with_tail(
    text: &str,
    packed: &WrappedLines,
    measure: &mut impl FnMut(&str) -> Option<Length>,
) -> Option<WrappedLines> {
    let mut rest = text;
    let mut spaced = Vec::with_capacity(packed.lines.len());
    for line in &packed.lines {
        let bare = line.trim_end_matches(' ');
        let behind = rest.strip_prefix(bare)?;
        rest = behind.trim_start_matches(' ');
        spaced.push(SpacedLine {
            text: bare.to_owned(),
            width: measure(bare)?,
            trail_spaces: behind.len() - rest.len(),
            newline_after: false,
        });
    }
    let tail = trailing_space_room(text, &spaced, measure(" ")?, Length::ZERO)?;
    let widest = spaced.iter().map(|line| line.width).max()?;
    Some(WrappedLines {
        lines: spaced.into_iter().map(|line| line.text).collect(),
        widest: widest + tail,
        tail,
    })
}

/// Splits `text` on `'\n'` (stripping trailing `'\r'`) and packs each paragraph using `rules`.
fn wrap_newline_hyphen_paragraphs(
    text: &str,
    limit: Length,
    rules: WrapRules,
    measure: &mut impl FnMut(&str) -> Option<Length>,
) -> Option<WrapOutcome> {
    let mut lines = Vec::new();
    let mut widest = Length::ZERO;
    for raw in text.split('\n') {
        let para = raw.trim_end_matches('\r');
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let WrapOutcome::Lines(packed) = pack_paragraph(para, limit, rules, measure)? else {
            return Some(WrapOutcome::Wider);
        };
        widest = widest.max(packed.widest);
        lines.extend(packed.lines);
    }
    Some(WrapOutcome::Lines(WrappedLines {
        lines,
        widest,
        tail: Length::ZERO,
    }))
}

/// Splits one paragraph into `(piece, space_before)` tokens according to `rules`.
fn paragraph_tokens(para: &str, rules: WrapRules) -> Vec<(&str, bool)> {
    let mut tokens = Vec::new();
    for (word_idx, word) in para.split(' ').enumerate() {
        if rules.empty_tokens == EmptyTokens::Skip && word.is_empty() {
            continue;
        }
        if !matches!(
            rules.breaks,
            BreakMode::SpacesAndHyphens | BreakMode::NewlinesSpacesAndHyphens
        ) {
            tokens.push((word, true));
            continue;
        }
        let mut rest = word;
        let mut space_before = word_idx > 0;
        while let Some(pos) = rest.find('-') {
            if pos > 0 && pos + 1 < rest.len() {
                let (head, tail) = rest.split_at(pos + 1);
                tokens.push((head, space_before));
                rest = tail;
                space_before = false;
            } else {
                break;
            }
        }
        tokens.push((rest, space_before));
    }
    tokens
}

/// Greedily packs one paragraph's tokens into lines of width at most `limit`.
fn pack_paragraph(
    para: &str,
    limit: Length,
    rules: WrapRules,
    measure: &mut impl FnMut(&str) -> Option<Length>,
) -> Option<WrapOutcome> {
    let mut rows: Vec<(String, Length)> = Vec::new();
    for (piece, space_before) in paragraph_tokens(para, rules) {
        if try_append(&mut rows, piece, space_before, limit, measure)? {
            continue;
        }
        let piece_w = if piece.is_empty() {
            Length::ZERO
        } else {
            measure(piece)?
        };
        match rules.overwide {
            Overwide::Fail => {
                if !piece.is_empty() && piece_w > limit {
                    return Some(WrapOutcome::Wider);
                }
                rows.push((piece.to_owned(), piece_w));
            }
            Overwide::Keep => rows.push((piece.to_owned(), piece_w)),
            Overwide::SplitChars if piece_w <= limit => rows.push((piece.to_owned(), piece_w)),
            Overwide::SplitChars => {
                rows.extend(split_overwide_chars(piece, limit, measure)?);
            }
        }
    }
    let widest = rows.iter().map(|(_, w)| *w).max().unwrap_or(Length::ZERO);
    let lines = rows.into_iter().map(|(line, _)| line).collect();
    Some(WrapOutcome::Lines(WrappedLines {
        lines,
        widest,
        tail: Length::ZERO,
    }))
}

/// Attempts to append `piece` onto the last line in `rows` if it still fits within `limit`, or if
/// it is empty: a space more at the end of the line.
fn try_append(
    rows: &mut [(String, Length)],
    piece: &str,
    space_before: bool,
    limit: Length,
    measure: &mut impl FnMut(&str) -> Option<Length>,
) -> Option<bool> {
    let Some((last, last_w)) = rows.last_mut() else {
        return Some(false);
    };
    let joined = if space_before {
        format!("{last} {piece}")
    } else {
        format!("{last}{piece}")
    };
    let joined_w = measure(&joined)?;
    // A space that does not fit hangs at the end of its line, which it widens.
    if joined_w <= limit || piece.is_empty() {
        *last = joined;
        *last_w = joined_w;
        return Some(true);
    }
    Some(false)
}

/// Breaks an over-wide token `word` between characters into maximal pieces of width at most
/// `limit` (at least one character each), returning each piece with its measured width.
fn split_overwide_chars(
    word: &str,
    limit: Length,
    measure: &mut impl FnMut(&str) -> Option<Length>,
) -> Option<Vec<(String, Length)>> {
    let mut pieces = Vec::new();
    let mut piece = String::new();
    let mut piece_w = Length::ZERO;
    for character in word.chars() {
        let mut longer = piece.clone();
        longer.push(character);
        let longer_w = measure(&longer)?;
        if !piece.is_empty() && longer_w > limit {
            let single = character.to_string();
            let single_w = measure(&single)?;
            pieces.push((std::mem::replace(&mut piece, single), piece_w));
            piece_w = single_w;
        } else {
            piece = longer;
            piece_w = longer_w;
        }
    }
    pieces.push((piece, piece_w));
    Some(pieces)
}

/// Truncates `wrapped` to at most `max_lines` lines, appending `'\u{2026}'` to the last kept
/// line and updating [`WrappedLines::widest`] to the widest pre-ellipsis line width. Fits the
/// ellipsis within `limit` by dropping whole trailing space- or hyphen-separated tokens first,
/// falling back to character trimming only when a single token plus ellipsis still exceeds
/// `limit`. Does nothing if `wrapped.lines.len() <= max_lines`.
pub(super) fn truncate_with_ellipsis(
    wrapped: &mut WrappedLines,
    max_lines: usize,
    limit: Length,
    mut measure: impl FnMut(&str) -> Option<Length>,
) -> Option<()> {
    if wrapped.lines.len() <= max_lines || max_lines == 0 {
        return Some(());
    }
    wrapped.lines.truncate(max_lines);
    if let Some(last) = wrapped.lines.last_mut() {
        *last = cut_with_ellipsis(last, limit, &mut measure)?;
    }
    let mut widest = Length::ZERO;
    for line in &wrapped.lines {
        let bare = line.strip_suffix('\u{2026}').unwrap_or(line);
        if !bare.is_empty() {
            widest = widest.max(measure(bare)?);
        }
    }
    wrapped.widest = widest;
    wrapped.tail = Length::ZERO;
    Some(())
}

/// The start of `text` cut short with `'\u{2026}'` so that it fits within `limit`: the trailing
/// spaces left out, then whole trailing space- or hyphen-separated tokens dropped while the
/// start with the ellipsis is wider than `limit`, then single characters once one token is
/// left. The ellipsis alone when nothing fits.
pub(super) fn cut_with_ellipsis(
    text: &str,
    limit: Length,
    mut measure: impl FnMut(&str) -> Option<Length>,
) -> Option<String> {
    let mut base = text.trim_end_matches(' ').to_owned();
    loop {
        let candidate = format!("{base}\u{2026}");
        if base.is_empty() || measure(&candidate)? <= limit {
            return Some(candidate);
        }
        if let Some(shorter) = drop_last_token(&base) {
            base = shorter.to_owned();
        } else {
            base.pop();
        }
    }
}

/// Drops the last space- or internal-hyphen-separated token from `text` (preserving a hyphen
/// before the dropped suffix), or returns `None` when `text` is a single unbreakable token.
fn drop_last_token(text: &str) -> Option<&str> {
    let trimmed = text.trim_end_matches(' ');
    let bytes = trimmed.as_bytes();
    for (i, &byte) in bytes.iter().enumerate().skip(1).rev() {
        if byte == b' ' {
            return trimmed.get(..i).map(|head| head.trim_end_matches(' '));
        }
        if byte == b'-' && i + 1 < bytes.len() {
            return trimmed.get(..=i);
        }
    }
    None
}

/// Returns `(start, end)` byte ranges of every non-`' '` word in `text`.
fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while bytes.get(i) == Some(&b' ') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes.get(i) != Some(&b' ') {
            i += 1;
        }
        if start < i {
            spans.push((start, i));
        }
    }
    spans
}

/// Where [`wrap_word_spans`] breaks a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WordBreaks {
    /// At spaces only.
    AtSpaces,
    /// At spaces, beside an East Asian letter, and inside a word that is wider than a line. The
    /// marks that may not start or end a line in the text's language keep their letter
    /// ([`Kinsoku::of_chart_text`]).
    BesideLetters(Option<EastAsianLanguage>),
}

/// The pieces of `text` that stay on one line under `breaks`, as byte ranges.
fn pieces(text: &str, breaks: WordBreaks) -> Vec<(usize, usize)> {
    let words = word_spans(text);
    let WordBreaks::BesideLetters(language) = breaks else {
        return words;
    };
    let kinsoku = Kinsoku::of_chart_text(language);
    let mut pieces = Vec::new();
    for (mut start, end) in words {
        let word = text.get(start..end).unwrap_or_default();
        let base = start;
        let nexts = word.char_indices().skip(1);
        for (before, (at, after)) in word.chars().zip(nexts) {
            if breaks_beside(before, after, kinsoku) {
                pieces.push((start, base + at));
                start = base + at;
            }
        }
        pieces.push((start, end));
    }
    pieces
}

/// Whether a line of a title may break between `before` and `after` under the rule `kinsoku`.
fn breaks_beside(before: char, after: char, kinsoku: Kinsoku) -> bool {
    let wide = |ch| CharacterClass::FullWidthCell.contains(ch);
    breaks_between_cells(before, wide(before), after, wide(after), Some(kinsoku))
}

/// Greedily packs the words of `text`, or their pieces under `breaks`, into lines whose
/// `measure(start, end)` is at most `limit`, preserving leading spaces on the first line and
/// consecutive spaces between words on the same line. Returns `(line_start, line_end,
/// next_start)` byte indices for each line, or `None` if `text` has no words, `measure` fails, or
/// a word exceeds `limit` and may not break.
pub(super) fn wrap_word_spans(
    text: &str,
    limit: Length,
    breaks: WordBreaks,
    mut measure: impl FnMut(usize, usize) -> Option<Length>,
) -> Option<Vec<(usize, usize, Option<usize>)>> {
    let mut left: VecDeque<(usize, usize)> = pieces(text, breaks).into();
    if left.is_empty() {
        return None;
    }
    let mut lines: Vec<(usize, usize, Option<usize>)> = Vec::new();
    while let Some(piece) = left.pop_front() {
        let line_start = if lines.is_empty() { 0 } else { piece.0 };
        let mut fits = |end| Some(measure(line_start, end)? <= limit);
        let mut line_end = first_part(text, piece, breaks, &mut fits)?;
        if line_end < piece.1 {
            left.push_front((line_end, piece.1));
        }
        while let Some(&(_, next_end)) = left.front() {
            if !fits(next_end)? {
                break;
            }
            line_end = next_end;
            left.pop_front();
        }
        lines.push((line_start, line_end, left.front().map(|&(start, _)| start)));
    }
    Some(lines)
}

/// The end of the part of the piece `text[start..end]` that opens a line: the whole piece when it
/// `fits`, else its most characters that do, at least one, or `None` when `breaks` keeps it whole.
fn first_part(
    text: &str,
    (start, end): (usize, usize),
    breaks: WordBreaks,
    mut fits: impl FnMut(usize) -> Option<bool>,
) -> Option<usize> {
    if fits(end)? {
        return Some(end);
    }
    if breaks == WordBreaks::AtSpaces {
        return None;
    }
    let piece = text.get(start..end)?;
    let mut ends = piece.char_indices().skip(1).map(|(at, _)| start + at);
    let mut found = ends.next().unwrap_or(end);
    for next in ends {
        if !fits(next)? {
            break;
        }
        found = next;
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(count: i64) -> Length {
        Length::from_points(count).unwrap_or(Length::ZERO)
    }

    fn chars_pt(text: &str) -> Option<Length> {
        Length::from_points(i64::try_from(text.chars().count()).ok()?)
    }

    #[test]
    fn breaks_titles_beside_letters_and_inside_words() {
        let lines = |text: &str, limit, breaks| {
            wrap_word_spans(text, pt(limit), breaks, |s, e| chars_pt(&text[s..e]))
                .unwrap()
                .into_iter()
                .map(|(start, end, _)| text[start..end].to_owned())
                .collect::<Vec<_>>()
        };
        let [free, chinese] = ["en-US", "zh-CN"]
            .map(|lang| WordBreaks::BesideLetters(Some(EastAsianLanguage::of(lang))));
        assert_eq!(lines("降水（毫米）、气", 5, free), ["降水（毫米", "）、气"]);
        assert_eq!(
            lines("降水（毫米）、气", 5, chinese),
            ["降水（毫", "米）、气"]
        );
        assert_eq!(lines("森林面積Ha", 5, free), ["森林面積", "Ha"]);
        // Small kana start no line in a run without a language, and do in Chinese.
        let none = WordBreaks::BesideLetters(None);
        assert_eq!(lines("売上高ァィ", 3, none), ["売上", "高ァィ"]);
        assert_eq!(lines("売上高ァィ", 3, chinese), ["売上高", "ァィ"]);
        // A word that is wider alone breaks, and its end takes the words that follow.
        assert_eq!(lines("a northern b", 7, free), ["a", "norther", "n b"]);
    }

    #[test]
    fn wraps_category_and_data_labels_with_newlines_and_overwide_failure() {
        assert_eq!(
            wrap_text(
                "Alpha Beta\nGamma  ",
                pt(10),
                WrapRules::CATEGORY_OR_DATA,
                chars_pt
            ),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["Alpha Beta".into(), "Gamma".into()],
                widest: pt(10),
                tail: Length::ZERO,
            }))
        );
        // Single-line trailing space is preserved when it fits.
        assert_eq!(
            wrap_text("Q1 ", pt(4), WrapRules::CATEGORY_OR_DATA, chars_pt),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["Q1 ".into()],
                widest: pt(3),
                tail: Length::ZERO,
            }))
        );
        // Word wider than box triggers Overwide::Fail.
        assert_eq!(
            wrap_text("Longword ok", pt(4), WrapRules::CATEGORY_OR_DATA, chars_pt),
            Some(WrapOutcome::Wider)
        );
    }

    #[test]
    fn breaks_data_labels_after_hyphens_and_inside_wide_words() {
        let lines = |text| match wrap_text(text, pt(8), WrapRules::DATA_LABEL, chars_pt) {
            Some(WrapOutcome::Lines(wrapped)) => wrapped.lines,
            other => panic!("{other:?}"),
        };
        assert_eq!(lines("60 units"), ["60 units"]);
        assert_eq!(lines("60 units sold"), ["60 units", "sold"]);
        assert_eq!(lines("60-metric-tons"), ["60-", "metric-", "tons"]);
        assert_eq!(lines("60,000.00"), ["60,000.0", "0"]);
        assert_eq!(lines("-8 of all"), ["-8 of", "all"]);
        assert_eq!(lines(" 60,000.00"), ["", "60,000.0", "0"]);
    }

    #[test]
    fn wraps_spaced_paragraphs_and_computes_trailing_space_shift() {
        let SpacedWrap::Lines(wrapped) = wrap_spaced_paragraphs(
            "Superwide  ok\r\nNext  line",
            pt(6),
            Overwide::Keep,
            chars_pt,
        )
        .unwrap() else {
            panic!("expected wrapped lines");
        };
        let texts: Vec<&str> = wrapped.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["Superwide", "ok", "Next", "line"]);

        // Consecutive spaces exceed the limit and wrap cleanly without spawning blank lines.
        let SpacedWrap::Lines(no_trail) =
            wrap_spaced_paragraphs("VI                  2020", pt(10), Overwide::Keep, chars_pt)
                .unwrap()
        else {
            panic!("expected 2 lines");
        };
        assert_eq!(
            (
                no_trail.len(),
                no_trail[0].text.as_str(),
                no_trail[0].trail_spaces,
                no_trail[1].text.as_str(),
                trailing_space_shift("VI                  2020", &no_trail, pt(1), pt(4)),
            ),
            (2, "VI", 18, "2020", Some(Length::ZERO))
        );

        // Trailing space activates bounding-box shift using every line's trailing/break spaces.
        let SpacedWrap::Lines(with_trail) =
            wrap_spaced_paragraphs("I            2022 ", pt(10), Overwide::Keep, chars_pt).unwrap()
        else {
            panic!("expected 2 lines");
        };
        // line0: width=1, trail=12 -> right = 0.5 + 12 = 12.5; max_trimmed=4 -> half_max=2;
        // shift = (12.5 - 2) / 2 = 5.25 (integer div_toward_zero on exact lengths).
        let shift = trailing_space_shift("I            2022 ", &with_trail, pt(2), pt(8)).unwrap();
        assert_eq!(
            (
                with_trail[0].trail_spaces,
                with_trail[1].trail_spaces,
                shift,
            ),
            (
                12,
                1,
                (pt(1).div_toward_zero(2) + pt(24) - pt(2)).div_toward_zero(2)
            )
        );
    }

    #[test]
    fn wraps_left_category_at_spaces_and_internal_hyphens() {
        assert_eq!(
            wrap_text("", pt(6), WrapRules::LEFT_CATEGORY, chars_pt),
            Some(WrapOutcome::Lines(WrappedLines::default()))
        );
        assert_eq!(
            wrap_text(
                "Alpha-Beta-Gamma",
                pt(11),
                WrapRules::LEFT_CATEGORY,
                chars_pt
            ),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["Alpha-Beta-".into(), "Gamma".into()],
                widest: pt(11),
                tail: Length::ZERO,
            }))
        );
        // Leading/trailing hyphen is not an internal break; overwide piece stays intact.
        assert_eq!(
            wrap_text("-LongToken-", pt(5), WrapRules::LEFT_CATEGORY, chars_pt),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["-LongToken-".into()],
                widest: pt(11),
                tail: Length::ZERO,
            }))
        );
    }

    #[test]
    fn wraps_legend_names_with_fast_fit_and_character_splitting() {
        assert_eq!(
            wrap_text("North  Coast", pt(12), WrapRules::LEGEND_NAME, chars_pt),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["North  Coast".into()],
                widest: pt(12),
                tail: Length::ZERO,
            }))
        );
        assert_eq!(
            wrap_text("Southern Ex", pt(6), WrapRules::LEGEND_NAME, chars_pt),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["Southe".into(), "rn Ex".into()],
                widest: pt(6),
                tail: Length::ZERO,
            }))
        );
        assert_eq!(
            wrap_text("Ab", Length::ZERO, WrapRules::LEGEND_NAME, chars_pt),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["A".into(), "b".into()],
                widest: pt(1),
                tail: Length::ZERO,
            }))
        );
    }

    #[test]
    fn wraps_title_word_spans_preserving_leading_and_internal_spaces() {
        let text = "  Foo  Bar Baz";
        let spans = wrap_word_spans(text, pt(10), WordBreaks::AtSpaces, |s, e| {
            chars_pt(&text[s..e])
        })
        .unwrap();
        let pieces: Vec<&str> = spans.iter().map(|&(s, e, _)| &text[s..e]).collect();
        assert_eq!(pieces, vec!["  Foo  Bar", "Baz"]);
        assert_eq!(spans[0].2, Some(11));
        assert_eq!(spans[1].2, None);
        assert_eq!(
            wrap_word_spans("Overwide ok", pt(4), WordBreaks::AtSpaces, |s, e| chars_pt(
                &"Overwide ok"[s..e]
            )),
            None
        );
    }

    #[test]
    fn hangs_the_spaces_at_the_end_of_a_name_on_its_line() {
        let wrapped = |name: &str, limit| {
            let outcome = wrap_text(name, pt(limit), WrapRules::VERTICAL_CATEGORY, chars_pt);
            let Some(WrapOutcome::Lines(lines)) = outcome else {
                panic!("no lines for {name}")
            };
            (lines.lines, lines.widest)
        };
        // The name fits, one space more fits or not, and the name stays on one line.
        for limit in [7, 8, 9] {
            assert_eq!(
                wrapped("Kharkiv  ", limit),
                (vec!["Kharkiv  ".into()], pt(9))
            );
        }
        let lines = vec!["Region of".into(), "north".into()];
        assert_eq!(wrapped("Region of north   ", 9), (lines, pt(10)));
        // Spaces between two words hang too, and take no room in a name that ends without one.
        let lines = vec!["Lviv".into(), "city".into()];
        assert_eq!(wrapped("Lviv    city", 5), (lines, pt(4)));
    }

    #[test]
    fn wraps_vertical_category_at_spaces_hyphens_and_chars() {
        assert_eq!(
            wrap_text("", pt(8), WrapRules::VERTICAL_CATEGORY, chars_pt),
            Some(WrapOutcome::Lines(WrappedLines::default()))
        );
        assert_eq!(
            wrap_text(
                "Tanger-Tetouan-Al Hoceima",
                pt(17),
                WrapRules::VERTICAL_CATEGORY,
                chars_pt
            ),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["Tanger-Tetouan-Al".into(), "Hoceima".into()],
                widest: pt(17),
                tail: Length::ZERO,
            }))
        );
        assert_eq!(
            wrap_text(
                "Superlongunbreakableword",
                pt(10),
                WrapRules::VERTICAL_CATEGORY,
                chars_pt
            ),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec!["Superlongu".into(), "nbreakable".into(), "word".into()],
                widest: pt(10),
                tail: Length::ZERO,
            }))
        );
    }

    #[test]
    fn wraps_data_table_header_at_newlines_spaces_hyphens_and_chars() {
        assert_eq!(
            wrap_text(
                "Line One\nNorth-South-East\nSuperlongword",
                pt(10),
                WrapRules::DATA_TABLE_HEADER,
                chars_pt
            ),
            Some(WrapOutcome::Lines(WrappedLines {
                lines: vec![
                    "Line One".into(),
                    "North-".into(),
                    "South-East".into(),
                    "Superlongw".into(),
                    "ord".into(),
                ],
                widest: pt(10),
                tail: Length::ZERO,
            }))
        );
    }

    #[test]
    fn truncates_with_ellipsis_at_word_hyphen_and_char_boundaries() {
        // Fits on max_lines without truncation: untouched.
        let mut fits = WrappedLines {
            lines: vec!["Alpha".into(), "Beta".into()],
            widest: pt(5),
            tail: Length::ZERO,
        };
        truncate_with_ellipsis(&mut fits, 2, pt(10), chars_pt).unwrap();
        assert_eq!(fits.lines, vec!["Alpha", "Beta"]);

        // Word-boundary trim so pre-ellipsis + '…' stays <= limit, widest ignores '…'.
        let mut word_trim = WrappedLines {
            lines: vec!["2 Regional Transport".into(), "Event".into()],
            widest: pt(20),
            tail: Length::ZERO,
        };
        truncate_with_ellipsis(&mut word_trim, 1, pt(20), chars_pt).unwrap();
        assert_eq!(word_trim.lines, vec!["2 Regional\u{2026}"]);
        assert_eq!(word_trim.widest, pt(10));

        // Trailing hyphen is dropped with its word, internal hyphen is kept.
        let mut hyphen_trim = WrappedLines {
            lines: vec!["Alpha-Beta-Gamma".into(), "Delta".into()],
            widest: pt(16),
            tail: Length::ZERO,
        };
        truncate_with_ellipsis(&mut hyphen_trim, 1, pt(16), chars_pt).unwrap();
        assert_eq!(hyphen_trim.lines, vec!["Alpha-Beta-\u{2026}"]);
        assert_eq!(hyphen_trim.widest, pt(11));

        // Single overwide token falls back to character trimming.
        let mut char_trim = WrappedLines {
            lines: vec!["Superlong".into(), "tail".into()],
            widest: pt(9),
            tail: Length::ZERO,
        };
        truncate_with_ellipsis(&mut char_trim, 1, pt(6), chars_pt).unwrap();
        assert_eq!(char_trim.lines, vec!["Super\u{2026}"]);
        assert_eq!(char_trim.widest, pt(5));
    }

    #[test]
    fn keeps_the_room_of_the_spaces_behind_a_broken_name() {
        let wrap = |text: &str| match wrap_text(text, pt(6), WrapRules::VERTICAL_CATEGORY, chars_pt)
        {
            Some(WrapOutcome::Lines(wrapped)) => wrapped,
            other => panic!("expected lines, found {other:?}"),
        };
        // The space at the break counts when the name ends with a space, and not without it.
        let ended = wrap("North of ");
        assert_eq!(ended.lines, ["North", "of"]);
        assert_eq!((ended.widest, ended.tail), (pt(6), pt(1)));
        let plain = wrap("North of");
        assert_eq!((plain.widest, plain.tail), (pt(5), Length::ZERO));
        // Spaces behind a short line stay inside the box of the widest one.
        let short = wrap("Of North ");
        assert_eq!((short.widest, short.tail), (pt(6), pt(1)));
        let inside = wrap("Of Norths  a ");
        assert_eq!(inside.lines, ["Of", "Norths", "a"]);
        assert_eq!((inside.widest, inside.tail), (pt(8), pt(2)));
    }
}
