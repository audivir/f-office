//! Legacy `EQ` overstrike (`\o`) and vertical shift (`\s\up`, `\s\do`) fields.
//!
//! Word renders `EQ` fields directly from their instruction runs (ignoring any stored result
//! after a field separator) and preserves each character's own `<w:rPr>` run properties across
//! `<w:instrText>` splits.

use f_office_units::Length;

use super::{Content, OverstrikeAlign, OverstrikeMark, Run};
use crate::props::RunProps;

/// Default vertical shift in points when `\s\up` or `\s\do` omits its numeric argument.
const DEFAULT_SHIFT_POINTS: i64 = 2;

/// One `<w:instrText>` run collected from an `EQ` field's code, carrying its character style
/// and direct run properties.
#[derive(Clone, Debug)]
pub(super) struct StyledChunk {
    pub(super) text: String,
    pub(super) style: Option<String>,
    pub(super) props: RunProps,
}

/// Whether a field whose accumulated code is `existing` and next chunk is `next` can still be
/// an `EQ` field (used to avoid allocating styled code chunks for unrelated fields).
pub(super) fn may_be_eq(existing: &str, next: &str) -> bool {
    let mut chars = existing
        .chars()
        .chain(next.chars())
        .skip_while(|c| c.is_whitespace());
    let Some(c0) = chars.next() else {
        return true;
    };
    if !c0.eq_ignore_ascii_case(&'e') {
        return false;
    }
    let Some(c1) = chars.next() else {
        return true;
    };
    if !c1.eq_ignore_ascii_case(&'q') {
        return false;
    }
    chars
        .next()
        .is_none_or(|c2| c2.is_whitespace() || c2 == '\\')
}

/// Parses an `EQ` field composed of `\o` (overstrike) and `\s\up`/`\s\do` (vertical shift)
/// instructions into synthetic runs ready for layout. Returns `None` if the code is not an
/// `EQ` field or uses any unsupported `EQ` switch.
pub(super) fn parse_eq_runs(chunks: &[StyledChunk]) -> Option<Vec<Run>> {
    let mut stream = Vec::new();
    for (idx, chunk) in chunks.iter().enumerate() {
        for ch in chunk.text.chars() {
            stream.push((ch, idx));
        }
    }
    let mut parser = Parser {
        stream: &stream,
        pos: 0,
    };
    parser.skip_ws();
    if !parser.eat_keyword_ci("eq") {
        return None;
    }
    // `EQ` must be followed by whitespace or a switch backslash.
    if !parser
        .peek_char()
        .is_some_and(|c| c.is_whitespace() || c == '\\')
    {
        return None;
    }
    parser.skip_ws();
    parser.parse_body(chunks)
}

struct Parser<'a> {
    stream: &'a [(char, usize)],
    pos: usize,
}

impl Parser<'_> {
    fn parse_body(&mut self, chunks: &[StyledChunk]) -> Option<Vec<Run>> {
        let mut runs = Vec::new();
        let mut has_switch = false;
        while !self.at_end() {
            if self.peek_char() == Some('\\') {
                self.parse_switch(chunks, Length::ZERO, true, &mut runs)?;
                has_switch = true;
            } else {
                let plain = self.take_plain_until_backslash();
                push_styled_chars(chunks, &plain, Length::ZERO, &mut runs);
            }
        }
        has_switch.then_some(runs)
    }

    fn take_plain_until_backslash(&mut self) -> Vec<(char, usize)> {
        let mut plain = Vec::new();
        while let Some((ch, idx)) = self.peek() {
            if ch == '\\' {
                break;
            }
            plain.push((ch, idx));
            self.pos += 1;
        }
        plain
    }

    fn at_end(&self) -> bool {
        self.pos >= self.stream.len()
    }

    fn peek(&self) -> Option<(char, usize)> {
        self.stream.get(self.pos).copied()
    }

    fn peek_char(&self) -> Option<char> {
        self.peek().map(|(ch, _)| ch)
    }

    fn skip_ws(&mut self) {
        while self.peek_char().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn eat_char(&mut self, expected: char) -> bool {
        if self.peek_char() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_keyword_ci(&mut self, word: &str) -> bool {
        let start = self.pos;
        for target in word.chars() {
            let Some(ch) = self.peek_char() else {
                self.pos = start;
                return false;
            };
            if !ch.eq_ignore_ascii_case(&target) {
                self.pos = start;
                return false;
            }
            self.pos += 1;
        }
        true
    }

    fn parse_switch(
        &mut self,
        chunks: &[StyledChunk],
        shift: Length,
        allow_overstrike: bool,
        runs: &mut Vec<Run>,
    ) -> Option<()> {
        if !self.eat_char('\\') {
            return None;
        }
        let kind = self.peek_char()?;
        if allow_overstrike && kind.eq_ignore_ascii_case(&'o') {
            self.pos += 1;
            self.parse_overstrike(chunks, shift, runs)
        } else if kind.eq_ignore_ascii_case(&'s') {
            self.pos += 1;
            self.parse_shift(chunks, shift, runs)
        } else {
            None
        }
    }

    fn parse_overstrike(
        &mut self,
        chunks: &[StyledChunk],
        shift: Length,
        runs: &mut Vec<Run>,
    ) -> Option<()> {
        let mut align = OverstrikeAlign::Center;
        loop {
            self.skip_ws();
            if self.peek_char() != Some('\\') {
                break;
            }
            self.pos += 1;
            align = self.parse_overstrike_align()?;
        }
        if !self.eat_char('(') {
            return None;
        }
        runs.push(mark_run(Content::Overstrike(OverstrikeMark::Start(align))));
        let mut first = true;
        loop {
            if !first {
                runs.push(mark_run(Content::Overstrike(OverstrikeMark::Item)));
            }
            first = false;
            self.parse_argument(chunks, shift, true, runs)?;
            if self.eat_char(',') {
                continue;
            }
            if self.eat_char(')') {
                break;
            }
            return None;
        }
        runs.push(mark_run(Content::Overstrike(OverstrikeMark::End)));
        Some(())
    }

    fn parse_overstrike_align(&mut self) -> Option<OverstrikeAlign> {
        if self.eat_keyword_ci("ac") {
            Some(OverstrikeAlign::Center)
        } else if self.eat_keyword_ci("al") {
            Some(OverstrikeAlign::Left)
        } else if self.eat_keyword_ci("ar") {
            Some(OverstrikeAlign::Right)
        } else if self.eat_keyword_ci("ad") {
            Some(OverstrikeAlign::Distribute)
        } else {
            None
        }
    }

    fn parse_shift(
        &mut self,
        chunks: &[StyledChunk],
        base_shift: Length,
        runs: &mut Vec<Run>,
    ) -> Option<()> {
        let mut delta = Length::ZERO;
        let mut any = false;
        loop {
            self.skip_ws();
            if self.peek_char() != Some('\\') {
                break;
            }
            self.pos += 1;
            let sign = if self.eat_keyword_ci("up") {
                1
            } else if self.eat_keyword_ci("do") {
                -1
            } else {
                return None;
            };
            self.skip_ws();
            let points = self.parse_shift_amount()?;
            let units = points
                .checked_mul(sign)?
                .checked_mul(Length::UNITS_PER_POINT)?;
            // Multiple `\up`/`\do` switches on one `\s` replace the previous shift rather than
            // summing (verified on Word for Windows).
            delta = Length::from_units(units);
            any = true;
        }
        if !any || !self.eat_char('(') {
            return None;
        }
        let total = base_shift.checked_add(delta)?;
        self.parse_argument(chunks, total, false, runs)?;
        self.eat_char(')').then_some(())
    }

    /// Parses an optional signed whole-point shift amount, defaulting to
    /// [`DEFAULT_SHIFT_POINTS`] when `(` or `\` immediately follows. Non-integer shifts (such
    /// as decimals) are rejected, matching Word's `EQ \s` parser.
    fn parse_shift_amount(&mut self) -> Option<i64> {
        let start = self.pos;
        let mut raw = String::new();
        if self.peek_char() == Some('-') || self.peek_char() == Some('+') {
            raw.push(self.peek_char()?);
            self.pos += 1;
        }
        while let Some(ch) = self.peek_char() {
            if ch.is_ascii_digit() {
                raw.push(ch);
                self.pos += 1;
            } else {
                break;
            }
        }
        if raw.is_empty() {
            return Some(DEFAULT_SHIFT_POINTS);
        }
        let Ok(value) = raw.parse::<i64>() else {
            self.pos = start;
            return None;
        };
        Some(value)
    }

    /// Consumes a `\,`, `\(`, `\)`, or `\\` escape if one stands at `self.pos`.
    fn eat_escape(&mut self) -> Option<(char, usize)> {
        let (esc, esc_idx) = self.stream.get(self.pos + 1).copied()?;
        if matches!(esc, ',' | '(' | ')' | '\\') {
            self.pos += 2;
            Some((esc, esc_idx))
        } else {
            None
        }
    }

    /// Parses one argument inside `(...)`, stopping at `,` (when `stop_at_comma`) or `)` at
    /// nesting depth 0. Allows nested `\s` switches and `\,`/`\(`/`)`/`\\` escapes.
    fn parse_argument(
        &mut self,
        chunks: &[StyledChunk],
        shift: Length,
        stop_at_comma: bool,
        runs: &mut Vec<Run>,
    ) -> Option<()> {
        let mut plain = Vec::new();
        let mut depth = 0usize;
        while let Some((ch, idx)) = self.peek() {
            if depth == 0 && (ch == ')' || (stop_at_comma && ch == ',')) {
                break;
            }
            if ch == '\\' {
                if let Some(escaped) = self.eat_escape() {
                    plain.push(escaped);
                    continue;
                }
                push_styled_chars(chunks, &plain, shift, runs);
                plain.clear();
                self.parse_switch(chunks, shift, false, runs)?;
                continue;
            }
            depth = match ch {
                '(' => depth + 1,
                ')' => depth.saturating_sub(1),
                _ => depth,
            };
            plain.push((ch, idx));
            self.pos += 1;
        }
        push_styled_chars(chunks, &plain, shift, runs);
        Some(())
    }
}

fn mark_run(content: Content) -> Run {
    Run {
        content: vec![content],
        ..Run::default()
    }
}

fn push_styled_chars(
    chunks: &[StyledChunk],
    chars: &[(char, usize)],
    shift: Length,
    runs: &mut Vec<Run>,
) {
    let mut i = 0;
    while let Some(&(_, chunk_idx)) = chars.get(i) {
        let mut text = String::new();
        while let Some(&(ch, idx)) = chars.get(i) {
            if idx != chunk_idx {
                break;
            }
            text.push(ch);
            i += 1;
        }
        if let Some(chunk) = chunks.get(chunk_idx) {
            let mut props = chunk.props.clone();
            if shift != Length::ZERO {
                let base = props.position.unwrap_or(Length::ZERO);
                props.position = Some(base + shift);
            }
            runs.push(Run {
                style: chunk.style.clone(),
                props,
                content: vec![Content::Text(text)],
                ..Run::default()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(points: i64) -> Length {
        Length::from_points(points).unwrap()
    }

    fn chunk(text: &str, half_points: Option<i64>, pos: Option<Length>) -> StyledChunk {
        let props = RunProps {
            size: half_points,
            position: pos,
            ..RunProps::default()
        };
        StyledChunk {
            text: text.to_owned(),
            style: None,
            props,
        }
    }

    #[test]
    fn parses_enclose_characters_preserving_per_arg_rpr() {
        let chunks = vec![
            chunk(" eq \\o\\ac(", Some(24), None),
            chunk("○", Some(24), None),
            chunk(",", Some(24), None),
            chunk("印", Some(16), Some(pt(1))),
            chunk(")", Some(24), None),
        ];
        let runs = parse_eq_runs(&chunks).expect("parses eq \\o\\ac");
        let summary: Vec<(&[Content], Option<i64>, Option<Length>)> = runs
            .iter()
            .map(|r| (r.content.as_slice(), r.props.size, r.props.position))
            .collect();
        let expected = [
            (
                vec![Content::Overstrike(OverstrikeMark::Start(
                    OverstrikeAlign::Center,
                ))],
                None,
                None,
            ),
            (vec![Content::Text("○".to_owned())], Some(24), None),
            (vec![Content::Overstrike(OverstrikeMark::Item)], None, None),
            (vec![Content::Text("印".to_owned())], Some(16), Some(pt(1))),
            (vec![Content::Overstrike(OverstrikeMark::End)], None, None),
        ];
        let expected_refs: Vec<(&[Content], Option<i64>, Option<Length>)> = expected
            .iter()
            .map(|(c, s, p)| (c.as_slice(), *s, *p))
            .collect();
        assert_eq!(summary, expected_refs);
    }

    #[test]
    fn parses_nested_shift_and_adds_to_existing_position() {
        let chunks = vec![
            chunk("eq \\o \\al(\\s \\up 24(A),\\s \\up-8(", None, None),
            chunk("B", None, Some(pt(2))),
            chunk("),\\s\\do(C))", None, None),
        ];
        let runs = parse_eq_runs(&chunks).expect("parses stacked \\s\\up/\\do");
        let texts: Vec<(&str, Option<Length>)> = runs
            .iter()
            .filter_map(|r| match r.content.as_slice() {
                [Content::Text(t)] => Some((t.as_str(), r.props.position)),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                ("A", Some(pt(24))),
                ("B", Some(pt(-6))),
                ("C", Some(pt(-2))),
            ]
        );
    }

    #[test]
    fn rejects_unsupported_eq_switches_and_decimal_shifts() {
        let frac = vec![chunk("eq \\f(1,2)", None, None)];
        assert!(parse_eq_runs(&frac).is_none());
        let plain = vec![chunk("PAGE", None, None)];
        assert!(parse_eq_runs(&plain).is_none());
        let decimal = vec![chunk("eq \\s\\up 4.5(TOP)", None, None)];
        assert!(parse_eq_runs(&decimal).is_none());
        let replaced = vec![chunk("eq \\s\\up 8\\do 2(SIX)", None, None)];
        let runs = parse_eq_runs(&replaced).expect("last \\s switch replaces previous");
        assert_eq!(runs[0].props.position, Some(pt(-2)));
    }
}
