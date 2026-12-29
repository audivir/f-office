//! Vertical line alignment (`w:textAlignment`, ECMA-376 Part 1, 17.3.1.39) across `top`,
//! `center`, and `bottom` on a target that shares alignment lines across a line's pieces
//! (`CenteredLine::MiddlesShared`), and single-face rounded-middle placement under `center`
//! (`CenteredMultiple::MiddleRounded`).

use f_office_units::Length;
use f_office_units::scale::LINE;

use crate::grid::Rounding;
use crate::layout::{Layout, TurnedGlyphs, Within, decisions};
use crate::lines::{Line, Piece};
use crate::props::{LineSpacing, ParaProps, TextAlignment};
use crate::text::{Face, FaceIndex, MathRoom};

/// Shared vertical reference line for an aligned line's pieces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CenteredAnchor {
    /// Pieces' win lines share one middle: the baseline of `face` moves by
    /// `snap(tallest / 2 - top) + dots(ceil((ascent - descent) / 2))`, with the face's whole pixel
    /// heights.
    Middle {
        /// The tallest win line of the line's pieces (or the exact line's alignment box height).
        tallest: Length,
        /// The highest win top above the line's baseline (or the exact line's alignment box top).
        top: Length,
    },
    /// Pieces' win tops share one line `top` above the line's baseline: the baseline of `face`
    /// moves by `dots(ascent) - snap(top)`.
    Top {
        /// How far above the line's baseline the shared top line lies.
        top: Length,
    },
    /// Pieces' bottom anchors share one line `bottom` below the line's baseline: the baseline of
    /// `face` moves by `bottom - dots(bottom_anchor(descent, east_asian))`.
    Bottom {
        /// How far below the line's baseline the shared bottom anchor lies (`0` on exact lines,
        /// otherwise the bottom anchor of the tallest piece on the line).
        bottom: Length,
    },
}

/// What an aligned line's pieces share, from which each piece's baseline shift follows
/// ([`Layout::centered_shift`], [`Layout::object_centered_shift`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct CenteredMiddle {
    anchor: CenteredAnchor,
    /// Whether the line contains a vertically structured equation element (fraction, script,
    /// large operator, bar, or radical), locking base-level math runs to the equation baseline.
    lock_math: bool,
}

/// How far below a face's baseline its `bottom` alignment anchor lies, in whole device dots.
/// Non-East-Asian faces anchor at half their pixel descent (`floor(descent / 2)`); East Asian
/// faces anchor at three quarters of their pixel descent (`round_half_up(3 * descent / 4)`).
pub(in crate::layout) fn bottom_anchor(descent: i64, east_asian: bool) -> i64 {
    if east_asian {
        let (num, den) = crate::params::EAST_ASIAN_BOTTOM_ANCHOR;
        (num * descent + den / 2).div_euclid(den)
    } else {
        descent.div_euclid(2)
    }
}

impl Layout<'_> {
    /// How far below the line's baseline the baseline of a piece of `face` (`index`) goes under
    /// `middle`, in whole dots of the device (negative is above). Uses `VDMX` pixel heights when
    /// present at the face's unscaled pel height, else rounded `OS/2` win heights. Equation pieces
    /// keep their internal vertical layout on the line's baseline.
    pub(in crate::layout) fn centered_shift(
        &self,
        middle: CenteredMiddle,
        index: FaceIndex,
        face: &Face,
    ) -> Length {
        if face.math.has_structure() || (middle.lock_math && face.math.is_equation()) {
            return Length::ZERO;
        }
        let pels = self.device.count(face.line_size, Rounding::HalfUp);
        let pels_u16 = u16::try_from(pels).ok();
        match middle.anchor {
            CenteredAnchor::Middle { tallest, top } => match pels_u16
                .and_then(|pels| self.shaper.whole_pixel_heights(index, pels))
            {
                Some((ascent, descent)) => {
                    self.device.snap(tallest.div_round(2) - top)
                        + self.device.dots((ascent - descent + 1).div_euclid(2))
                }
                None => self.device.snap(
                    (tallest + face.line_win_top() - face.line_win_descent()).div_round(2) - top,
                ),
            },
            CenteredAnchor::Top { top } => {
                let pixels = pels_u16.and_then(|pels| self.shaper.whole_pixel_heights(index, pels));
                match pixels {
                    Some((ascent, _)) => self.device.dots(ascent) - self.device.snap(top),
                    None => self.device.snap(face.line_win_top() - top),
                }
            }
            CenteredAnchor::Bottom { bottom } => {
                let pixels = pels_u16.and_then(|pels| self.shaper.whole_pixel_heights(index, pels));
                let descent = pixels.map_or_else(
                    || self.device.count(face.line_win_descent(), Rounding::HalfUp),
                    |(_, descent)| descent,
                );
                bottom
                    - self
                        .device
                        .dots(bottom_anchor(descent, face.metrics.east_asian))
            }
        }
    }

    /// How far below the line's baseline an inline object of height `height` (sitting on the
    /// baseline with zero descent) shifts under `middle` (negative is above).
    pub(in crate::layout) fn object_centered_shift(
        &self,
        middle: CenteredMiddle,
        height: Length,
    ) -> Length {
        match middle.anchor {
            CenteredAnchor::Middle { tallest, top } => {
                self.device.snap((tallest + height).div_round(2) - top)
            }
            CenteredAnchor::Top { top } => self.device.snap(height - top),
            CenteredAnchor::Bottom { bottom } => bottom,
        }
    }
}

/// A line whose pieces shift from the line's baseline under `w:textAlignment`, along with
/// optional ascent growth and descent override for the line box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct Centered {
    pub(in crate::layout) middle: CenteredMiddle,
    /// Signed change in line ascent above the baseline when vertical alignment shifts pieces
    /// whose top extent (`ascent - shift`) grows or shrinks past the unaligned line top.
    /// `Length::ZERO` on exact-height lines and on lines with structured equations.
    pub(in crate::layout) ascent_delta: Length,
    /// Updated line descent below the baseline when vertical alignment shifts the deepest
    /// non-label piece higher or lower (`max(descent + shift)`). `None` when the line keeps its
    /// unaligned descent (including all exact-height lines and lines with structured equations).
    pub(in crate::layout) descent: Option<Length>,
    /// Where the middle that the pieces of a `center` line of text share lies in the line's box,
    /// which the page rounds. `None` under another alignment and on a line of another height rule
    /// or with a piece that is not unshifted text.
    pub(in crate::layout) face: Option<CenteredFace>,
}

/// The face of a centered line of automatic multiple spacing above single spacing whose pieces
/// are glyphs of one win line and one pixel line, which places the line's baseline
/// (`CenteredMultiple::MiddleRounded`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct CenteredFace {
    /// How far the middle of the face's win line lies above its baseline: half its win top
    /// less its descent.
    pub(in crate::layout) middle: Length,
    /// Distance from the middle of the face's win line to the line's bottom: half its win top
    /// plus its descent (including any symmetric turned-frame descent growth).
    pub(in crate::layout) half: Length,
    /// How far the baseline lies below the middle of the face's pixel line on the device: half
    /// its pixel ascent less its pixel descent at the pel height, rounded up to whole dots.
    pub(in crate::layout) pixels: Length,
}

/// Vertical metrics of one aligned piece on a line.
struct AlignedPiece {
    /// Win top above the baseline (or inline object height / math ink height above the baseline).
    win_top: Length,
    /// Extra room above `win_top` carried by the piece (line gap, East Asian room, and positive
    /// `w:position` raise).
    above_win_top: Length,
    /// Win descent below the baseline without East Asian extra line room (`0` for objects).
    win_descent: Length,
    /// Full descent below the baseline including East Asian extra line room (`0` for objects).
    line_descent: Length,
    /// Bottom alignment anchor below the baseline in whole device dots.
    bottom: Length,
    /// Whether this piece is a list label (excluded from line-bottom descent).
    label: bool,
    /// Whether this piece belongs to an equation (stays fixed on the line baseline).
    math: bool,
    /// When the piece is plain unshifted non-equation text, its `(win_top, line_descent)` key so
    /// single-face `center` lines defer to [`Layout::centered_face`].
    plain_key: Option<(Length, Length)>,
    /// Whether this piece is text on the line's baseline ([`unshifted_text`]): no object, no
    /// equation, and neither raised, lowered nor a row of two lines in one.
    unshifted: bool,
}

impl AlignedPiece {
    fn win_height(&self) -> Length {
        self.win_top + self.win_descent
    }

    fn east_asian_extra(&self) -> Length {
        (self.line_descent - self.win_descent).max(Length::ZERO)
    }

    /// Geometric vertical shift of this piece relative to the unaligned baseline (negative is up,
    /// positive is down), using `OS/2` win metrics without `VDMX` pixel rounding.
    fn geometric_shift(&self, middle: CenteredMiddle) -> Length {
        if self.math {
            return Length::ZERO;
        }
        match middle.anchor {
            CenteredAnchor::Top { top } => self.win_top - top,
            CenteredAnchor::Middle { tallest, top } => {
                (tallest + self.win_top - self.win_descent).div_round(2) - top
            }
            CenteredAnchor::Bottom { bottom } => bottom - self.bottom,
        }
    }

    fn shifted_bottom(
        &self,
        middle: CenteredMiddle,
        at_least: bool,
        device: &crate::grid::Device,
    ) -> Length {
        if self.math {
            return self.line_descent;
        }
        match middle.anchor {
            CenteredAnchor::Middle { tallest, top } if at_least => {
                let s = device.snap(tallest.div_round(2) - top);
                device.snap(self.win_height().div_round(2)) + s + self.east_asian_extra()
            }
            _ => self.line_descent + self.geometric_shift(middle),
        }
    }
}

impl Layout<'_> {
    /// Whether the layout is currently inside a turned frame whose East Asian glyphs stand
    /// upright (`tbRlV`, `eaVert`, or vertical `tbRl` sections), where `w:textAlignment="auto"`
    /// resolves to `center`.
    fn is_east_asian_upright_frame(&self) -> bool {
        matches!(
            self.column.within,
            Within::TurnedFrame(_, _, TurnedGlyphs::EastAsianUpright(_))
        )
    }

    /// The effective vertical text alignment of `props` in the current frame: explicit values
    /// win; `auto` (or unset) resolves to `center` inside an East Asian upright vertical frame
    /// (`tbRlV`, `eaVert`, vertical `tbRl`) and stays `auto` elsewhere.
    fn effective_text_alignment(&self, props: &ParaProps) -> TextAlignment {
        match props.text_alignment.as_ref().map(|set| set.value) {
            Some(a) if a != TextAlignment::Auto => a,
            _ if self.is_east_asian_upright_frame() => TextAlignment::Center,
            _ => TextAlignment::Auto,
        }
    }

    /// The vertical alignment of `line` in a paragraph of the properties `props`, where the
    /// target shares alignment lines across pieces (`CenteredLine::MiddlesShared`):
    ///
    /// - `auto` (outside East Asian upright vertical frames) and `baseline` keep pieces on one
    ///   baseline (`None`).
    /// - For exact line spacing (`LineSpacing::Exact(h)`), `top`, `center`, and `bottom` shift
    ///   each piece relative to the exact reference box (`top`/`center` honor `w:spaceForUL`,
    ///   while `bottom` anchors at `0` below the exact baseline regardless of `w:spaceForUL`).
    /// - For automatic, at-least, and document-grid lines, `top`, `center`, and `bottom` align
    ///   all glyphs (Latin and East Asian, raised/lowered, super/subscript), inline objects, and
    ///   text beside inline equations to the line's shared top, middle, or tallest-piece bottom
    ///   anchor. Single-face plain `center` lines return `None` so [`Layout::centered_face`]
    ///   places their rounded middle without changing line-box rounding.
    pub(in crate::layout) fn centered_line(
        &self,
        line: &Line,
        props: &ParaProps,
    ) -> Option<Centered> {
        let alignment = self.effective_text_alignment(props);
        if !alignment.off_baseline() {
            return None;
        }
        let rule = props.line.unwrap_or(LineSpacing::Auto(LINE));
        decisions::shared_middles(&self.context.quirks, || {
            let lock_math = self.has_structured_math(line);
            if let LineSpacing::Exact(height) = rule {
                return self.exact_centered(alignment, height, lock_math);
            }
            self.aligned_line(line, alignment, rule, lock_math)
        })
    }

    /// Whether `line` holds any vertically structured equation piece (fraction, script, large
    /// operator, vinculum, bar, or diagonal), locking base-level math runs to the math baseline.
    fn has_structured_math(&self, line: &Line) -> bool {
        line.placed
            .iter()
            .filter(|p| !super::height::is_blank(p))
            .any(|p| match p.piece {
                Piece::Glyph(glyph) => self
                    .shaper
                    .faces()
                    .get(glyph.face)
                    .is_some_and(|face| face.math.has_structure()),
                Piece::Vinculum { .. } | Piece::Bar { .. } | Piece::Diagonal { .. } => true,
                _ => false,
            })
    }

    /// Applies any ascent or descent change from [`Self::centered_line`] to a line's unaligned
    /// `(ascent, descent, whole_single)`, returning the updated triple and the unscaled single-line
    /// height delta to add once under `Auto(n)` multiple spacing (`n > LINE`).
    pub(in crate::layout) fn apply_centered_metrics(
        &self,
        line: &Line,
        props: &ParaProps,
        (ascent, descent, whole_single): (Length, Length, Option<i64>),
    ) -> (Length, Length, Option<i64>, Length) {
        self.centered_line(line, props).map_or(
            (ascent, descent, whole_single, Length::ZERO),
            |centered| {
                let new_ascent = (ascent + centered.ascent_delta).max(Length::ZERO);
                let new_descent = centered.descent.unwrap_or(descent);
                let rule = props.line.unwrap_or(LineSpacing::Auto(LINE));
                let once = matches!(rule, LineSpacing::Auto(n) if n > LINE)
                    .then_some((new_ascent + new_descent) - (ascent + descent))
                    .unwrap_or(Length::ZERO);
                let whole = (centered.ascent_delta == Length::ZERO && centered.descent.is_none())
                    .then_some(whole_single)
                    .flatten();
                (new_ascent, new_descent, whole, once)
            },
        )
    }

    /// Alignment shift for an exact-height line of `height` under `top`, `center`, or `bottom`.
    fn exact_centered(
        &self,
        alignment: TextAlignment,
        height: Length,
        lock_math: bool,
    ) -> Option<Centered> {
        let top = if self.settings.space_for_ul == crate::styles::CompatFlag::On {
            let (part, whole) = crate::params::EXACT_BASELINE;
            let baseline = (height * part).div_round(whole);
            baseline - (height - baseline)
        } else {
            Length::ZERO
        };
        let anchor = match alignment {
            TextAlignment::Center => CenteredAnchor::Middle { tallest: top, top },
            TextAlignment::Top => CenteredAnchor::Top { top },
            TextAlignment::Bottom => CenteredAnchor::Bottom {
                bottom: Length::ZERO,
            },
            TextAlignment::Auto | TextAlignment::Baseline => return None,
        };
        Some(Centered {
            middle: CenteredMiddle { anchor, lock_math },
            ascent_delta: Length::ZERO,
            descent: None,
            face: None,
        })
    }

    /// Vertical metrics for a math glyph piece using its equation ink box.
    fn math_glyph_piece(&self, glyph: &crate::text::Glyph, face: &Face) -> AlignedPiece {
        let (win_top, win_descent) = match face.math.room {
            MathRoom::Ink { leading } => self.shaper.ink(glyph).map_or_else(
                || (face.line_win_top(), face.line_win_descent()),
                |(low, high)| {
                    (
                        (high + face.raised + leading).max(Length::ZERO),
                        (-(low + face.raised)).max(Length::ZERO),
                    )
                },
            ),
            MathRoom::LinesAndInk { leading } => self.shaper.ink(glyph).map_or_else(
                || (face.line_win_top(), face.line_win_descent()),
                |(low, high)| {
                    (
                        (high + face.rise + leading).max(Length::ZERO),
                        (-(low + face.rise)).max(Length::ZERO),
                    )
                },
            ),
            MathRoom::Lines | MathRoom::InkBelow => (face.line_win_top(), face.line_win_descent()),
        };
        let desc_dots = self.device.count(win_descent, Rounding::HalfUp);
        AlignedPiece {
            win_top,
            above_win_top: Length::ZERO,
            win_descent,
            line_descent: win_descent,
            bottom: self.device.dots(bottom_anchor(desc_dots, false)),
            label: glyph.label,
            math: true,
            plain_key: None,
            unshifted: false,
        }
    }

    /// Collects alignment metrics for one non-blank piece on a line.
    fn aligned_piece(&self, piece: &Piece, lock_math: bool) -> Option<AlignedPiece> {
        match *piece {
            Piece::Glyph(glyph) => {
                let face = self.shaper.faces().get(glyph.face)?;
                if face.math.has_structure() || (lock_math && face.math.is_equation()) {
                    return Some(self.math_glyph_piece(&glyph, face));
                }
                let win_top = face.line_win_top();
                let above_win_top =
                    (face.ascent() - win_top).max(Length::ZERO) + face.raised.max(Length::ZERO);
                let win_descent = face.line_win_descent();
                let line_descent = face.descent();
                let desc_dots = self.device.count(win_descent, Rounding::HalfUp);
                let bottom = self
                    .device
                    .dots(bottom_anchor(desc_dots, face.metrics.east_asian));
                Some(AlignedPiece {
                    win_top,
                    above_win_top,
                    win_descent,
                    line_descent,
                    bottom,
                    label: glyph.label,
                    math: false,
                    plain_key: Some((win_top, line_descent)),
                    unshifted: unshifted_text(face),
                })
            }
            Piece::Object { height, raised, .. } => {
                let win_top = height + raised.max(Length::ZERO);
                let win_descent = (-raised).max(Length::ZERO);
                Some(AlignedPiece {
                    win_top,
                    above_win_top: Length::ZERO,
                    win_descent,
                    line_descent: win_descent,
                    bottom: Length::ZERO,
                    label: false,
                    math: false,
                    plain_key: None,
                    unshifted: false,
                })
            }
            Piece::Vinculum {
                face,
                top,
                thickness,
                beyond: (above, below),
                ..
            } => {
                let rise = self
                    .shaper
                    .faces()
                    .get(face)
                    .map_or(Length::ZERO, |f| self.device.shift_dots(f.rise));
                let win_top = (top + rise + above).max(Length::ZERO);
                let win_descent = (thickness - top - rise + below).max(Length::ZERO);
                let desc_dots = self.device.count(win_descent, Rounding::HalfUp);
                Some(AlignedPiece {
                    win_top,
                    above_win_top: Length::ZERO,
                    win_descent,
                    line_descent: win_descent,
                    bottom: self.device.dots(bottom_anchor(desc_dots, false)),
                    label: false,
                    math: true,
                    plain_key: None,
                    unshifted: false,
                })
            }
            _ => None,
        }
    }

    /// Gathers all non-blank aligned pieces on `line`, folding equation glyphs and vincula into
    /// one combined math box.
    fn collect_aligned_pieces(&self, line: &Line, lock_math: bool) -> Vec<AlignedPiece> {
        let mut pieces = Vec::new();
        let mut math_box: Option<(Length, Length)> = None;
        for placed in line.placed.iter().filter(|p| !super::height::is_blank(p)) {
            let Some(piece) = self.aligned_piece(&placed.piece, lock_math) else {
                continue;
            };
            if piece.math {
                let (top, descent) = math_box.unwrap_or((Length::ZERO, Length::ZERO));
                math_box = Some((top.max(piece.win_top), descent.max(piece.win_descent)));
            } else {
                pieces.push(piece);
            }
        }
        if let Some((win_top, win_descent)) = math_box {
            let desc_dots = self.device.count(win_descent, Rounding::HalfUp);
            pieces.push(AlignedPiece {
                win_top,
                above_win_top: Length::ZERO,
                win_descent,
                line_descent: win_descent,
                bottom: self.device.dots(bottom_anchor(desc_dots, false)),
                label: false,
                math: true,
                plain_key: None,
                unshifted: false,
            });
        }
        pieces
    }

    /// Computes the shifted ascent delta and shifted non-label descent for a non-exact aligned
    /// line without structured math.
    fn aligned_box_deltas(
        &self,
        pieces: &[AlignedPiece],
        middle: CenteredMiddle,
        rule: LineSpacing,
    ) -> (Length, Option<Length>) {
        if pieces.iter().any(|p| p.math) {
            return (Length::ZERO, None);
        }
        let baseline_top = pieces
            .iter()
            .map(|p| p.win_top + p.above_win_top)
            .max()
            .unwrap_or(Length::ZERO);
        let shifted_top = pieces
            .iter()
            .map(|p| (p.win_top + p.above_win_top) - p.geometric_shift(middle))
            .max()
            .unwrap_or(baseline_top);
        let ascent_delta = shifted_top - baseline_top;

        let at_least = matches!(rule, LineSpacing::AtLeast(_));
        let has_non_label = pieces.iter().any(|p| !p.label);
        let non_label = |p: &&AlignedPiece| !has_non_label || !p.label;
        let baseline_descent = pieces
            .iter()
            .filter(non_label)
            .map(|p| p.line_descent)
            .max()
            .unwrap_or(Length::ZERO);
        let shifted_descent = pieces
            .iter()
            .filter(non_label)
            .map(|p| p.shifted_bottom(middle, at_least, &self.device))
            .max()
            .unwrap_or(Length::ZERO)
            .max(Length::ZERO);
        let descent = (shifted_descent != baseline_descent).then_some(shifted_descent);
        (ascent_delta, descent)
    }

    /// Shared-line alignment for non-exact lines under `top`, `center`, or `bottom`.
    fn aligned_line(
        &self,
        line: &Line,
        alignment: TextAlignment,
        rule: LineSpacing,
        lock_math: bool,
    ) -> Option<Centered> {
        let pieces = self.collect_aligned_pieces(line, lock_math);
        let first = pieces.first()?;
        // Single-face plain lines keep their line box and shading band unchanged (`center` is
        // placed by `centered_face` / `centered_baseline`).
        if first.plain_key.is_some() && pieces.iter().all(|p| p.plain_key == first.plain_key) {
            return None;
        }
        let top = pieces.iter().map(|p| p.win_top).max()?;
        let tallest = pieces.iter().map(AlignedPiece::win_height).max()?;
        let tallest_bottom = pieces
            .iter()
            .max_by_key(|p| (p.win_height(), p.bottom))
            .map(|p| p.bottom)?;
        let anchor = match alignment {
            TextAlignment::Top => CenteredAnchor::Top { top },
            TextAlignment::Center => CenteredAnchor::Middle { tallest, top },
            TextAlignment::Bottom => CenteredAnchor::Bottom {
                bottom: tallest_bottom,
            },
            TextAlignment::Auto | TextAlignment::Baseline => return None,
        };
        let middle = CenteredMiddle { anchor, lock_math };
        let (ascent_delta, descent) = self.aligned_box_deltas(&pieces, middle, rule);
        let face = match anchor {
            CenteredAnchor::Middle { tallest, top } if pieces.iter().all(|p| p.unshifted) => {
                let below = descent.or_else(|| {
                    let text = pieces.iter().filter(|p| !p.label);
                    text.map(|p| p.line_descent).max()
                });
                let above = top - tallest.div_round(2);
                below.map(|below| CenteredFace {
                    middle: above,
                    half: below + above,
                    // The shift of each piece takes this off again (`centered_shift`).
                    pixels: -self.device.snap(tallest.div_round(2) - top),
                })
            }
            _ => None,
        };
        Some(Centered {
            middle,
            ascent_delta,
            descent,
            face,
        })
    }
}

impl Layout<'_> {
    /// The face of `line` in a paragraph of the properties `props`, where the target rounds the
    /// middle of a centered line (`CenteredMultiple::MiddleRounded`), the paragraph's text
    /// alignment is `center`, its spacing is automatic at or above single spacing or at-least,
    /// no inline object is taller than the line's single line (`excess`), and the line's pieces
    /// besides spaces and tabs are glyphs of unshifted non-equation faces of one win line and
    /// one pixel line. `None` elsewhere, and on a line without such glyphs: the line keeps the
    /// baseline of its box.
    pub(in crate::layout) fn centered_face(
        &self,
        line: &Line,
        props: &ParaProps,
        excess: Length,
        on_grid: bool,
        turned_descent: Length,
    ) -> Option<CenteredFace> {
        let rule = props.line.unwrap_or(LineSpacing::Auto(LINE));
        let supported = matches!(rule, LineSpacing::Auto(n) if n >= LINE)
            || matches!(rule, LineSpacing::AtLeast(_));
        let explicit_center =
            props.text_alignment.as_ref().map(|set| set.value) == Some(TextAlignment::Center);
        if (on_grid && !explicit_center)
            || self.effective_text_alignment(props) != TextAlignment::Center
            || !supported
            || excess > Length::ZERO
        {
            return None;
        }
        decisions::rounded_middle(&self.context.quirks, || {
            if let Some(shared) = self.centered_line(line, props) {
                return shared.face.map(|face| CenteredFace {
                    half: face.half + turned_descent,
                    ..face
                });
            }
            let mut found = None;
            for placed in line.placed.iter().filter(|p| !super::height::is_blank(p)) {
                let Piece::Glyph(glyph) = placed.piece else {
                    return None;
                };
                let face = self.shaper.faces().get(glyph.face)?;
                if !unshifted_text(face) {
                    return None;
                }
                let own = (
                    face.win_top(),
                    face.win_descent(),
                    face.descent(),
                    self.pixel_shift(glyph.face, face)?,
                );
                if found.is_some_and(|seen| seen != own) {
                    return None;
                }
                found = Some(own);
            }
            let (top, win_descent, descent, pixels) = found?;
            let middle = (top - win_descent).div_round(2);
            Some(CenteredFace {
                middle,
                half: descent + turned_descent + middle,
                pixels: self.device.dots(pixels),
            })
        })
    }

    /// The pixel ascent and descent of `face` (`index`) at the device's pel height: the size in
    /// dots, rounded to the nearest. The pixel heights are the font's `VDMX` heights there, or
    /// else its win top and descent at that pel height, each rounded to the nearest pixel.
    fn pixel_heights(&self, index: FaceIndex, face: &Face) -> Option<(i64, i64)> {
        let pels = self.device.count(face.size, Rounding::HalfUp);
        self.shaper
            .whole_pixel_heights(index, u16::try_from(pels).ok()?)
    }

    /// Half the pixel ascent less the pixel descent of `face`, the face `index`, rounded up to
    /// whole dots, at the device's pel height.
    fn pixel_shift(&self, index: FaceIndex, face: &Face) -> Option<i64> {
        let (ascent, descent) = self.pixel_heights(index, face)?;
        Some((ascent - descent + 1).div_euclid(2))
    }
}

/// Whether a piece of `face` is at its own line size, neither raised nor lowered, outside
/// equations.
fn unshifted_text(face: &Face) -> bool {
    face.size == face.line_size
        && face.rise == Length::ZERO
        && face.raised == Length::ZERO
        && !face.math.has_structure()
}

#[cfg(test)]
mod tests;
