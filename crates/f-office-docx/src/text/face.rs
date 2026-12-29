//! Faces at their sizes, and the glyphs measured with them.

use std::num::NonZeroU16;

use f_office_fonts::FontId;
use f_office_paint::{Opacity, Outline, Rgb};
use f_office_units::Length;

use super::SingleLine;
use crate::FaceMetrics;
use crate::item_sources::LanguageId;
use crate::props::{
    BidiLanguageClass, EastAsianLanguage, EastAsianScript, ShadingFill, ShadingPattern, Strike,
    Underline,
};
use crate::table_slot::TableSlot;
use f_office_units::div_round;

/// One font face at one size with the run settings that painting needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Face {
    /// The font in the database.
    pub font: FontId,
    /// Its metrics.
    pub metrics: FaceMetrics,
    /// The nominal font size.
    pub size: Length,
    /// The font size that the line height uses. For a superscript or subscript, it is the
    /// full size before the reduction.
    pub line_size: Length,
    /// The target's rule for the single line of the font ([`SingleLine`]).
    pub single_line: SingleLine,
    /// The text color.
    pub color: Rgb,
    /// The lines that painting adds to the run.
    pub lines: RunLines,
    /// The fill behind the run's text: its highlight, or else its shading.
    pub background: Option<Rgb>,
    /// The tiled stripe or cross shading pattern behind the run's text (`w:rPr/w:shd`), when no
    /// highlight covers it.
    pub(crate) background_pattern: Option<ShadingPattern>,
    /// Whether [`Self::background`] came from `w:highlight` or `w:rPr/w:shd`: shading insets
    /// vertically inside an inline character border, while highlight keeps the full line band.
    pub(crate) background_source: BackgroundSource,
    /// How far the baseline of a superscript, or of raised text, moves up (positive) or down
    /// (negative).
    pub rise: Length,
    /// The part of `rise` that comes from raised or lowered text (`w:position`), which moves
    /// the run's ascent and descent in its line too.
    pub raised: Length,
    /// Whether this face belongs to a phonetic guide's guide text (`w:ruby/w:rt`): its raise
    /// scales under multiple line spacing and truncates toward zero to whole device dots when
    /// drawn.
    pub(crate) ruby_guide: RubyGuide,
    /// Where the run lies in an equation, for its line and its drawing.
    pub math: MathFace,
    /// The line along the outline of each glyph, if any.
    pub outline: Option<Outline>,
    /// The sRGB-rounded fill color of a `w14:textOutline` run that the target draws as vector
    /// paths at exact device coordinates (`GroupPlaces::Own`), without the text writer's page
    /// offsets or adjustments.
    pub(crate) outline_path_fill: Option<Rgb>,
    /// What of a synthetic bold run the target draws with the outline of the bold itself.
    pub(crate) bold_drawing: BoldDrawing,
    /// How each glyph's interior is filled (`w14:textFill`).
    pub text_fill: DrawnTextFill,
    /// Whether the run has an effect that F-Office does not draw, such as a reflection.
    pub effect: bool,
    /// The room that the shadow of the run's text takes in its line.
    pub shadow_room: ShadowRoom,
    /// The shadow of the run's text that the target draws as the filled paths of its glyphs,
    /// if any.
    pub shadow: Option<DrawnShadow>,
    /// The glow around the run's text (`w14:glow`) that the target draws as an effect picture
    /// under the text, if any.
    pub glow: Option<DrawnGlow>,
    /// The reflection under the run's text (`w14:reflection`) that the target draws as an effect
    /// picture under the text, if any.
    pub reflection: Option<DrawnReflection>,
    /// Legacy WordprocessingML embossed or imprinted text relief (`w:emboss` or `w:imprint`).
    pub relief: Option<TextRelief>,
    /// Whether the run's pairs of glyphs are kerned.
    pub kerned: bool,
    /// The East Asian script of the run's language (`w:lang w:eastAsia`, or the document's
    /// `w:themeFontLang`), used for East Asian punctuation kerning (`lines::kerned_pair`).
    pub east_asian_script: Option<EastAsianScript>,
    /// Whether the run turns standard ligatures on in a document of a mode that joins them.
    pub ligatures: bool,
    /// The run's character scale in percent (`w:w`), if any, with which some targets draw its
    /// glyphs ([`crate::grid::Device::glyph_turn`]).
    pub scale: Option<i64>,
    /// Whether the run carries an active character border (`w:rPr/w:bdr` with a visible line
    /// style or `w:frame="1"`), so each space starts its own PDF text object.
    pub(crate) border: RunBorder,
    /// Vertical room added above and below a non-blank run by its character border (`w:rPr/w:bdr`).
    pub(crate) border_room: Length,
    /// Interned character border specification in [`super::Shaper::run_border`], when set to a
    /// visible border or `w:val="none"` with positive `w:space`.
    pub(crate) border_spec: Option<RunBorderIndex>,
    /// Which unit balanced spaces and East Asian auto-space use for this face.
    pub(crate) balance_width: BalanceWidth,
    /// The advance of the corner bracket `「` in an East Asian face that has it, in font units:
    /// the characters of this advance take a whole cell of a character grid and balanced
    /// character spacing twice, and the kana and signs of another take half
    /// ([`super::Shaper::takes_half_cell`]).
    pub(crate) corner_bracket: Option<u16>,
    /// Layout units per em of the synthetic bold face (own face if synthetic bold, else the run's
    /// East Asian face if synthetic bold) whose half font unit widens half-em balanced spaces
    /// under `w:balanceSingleByteDoubleByteWidth`, or `None` when neither is synthetic bold.
    pub(crate) balance_bold_upm: Option<u16>,
    /// The symbol font of a `w:sym` run inside an equation (`props.math == Some(true)`), which
    /// draws in its symbol font without triggering italic correction on a preceding slanted glyph.
    pub(crate) math_symbol: Option<super::SymbolFont>,
    /// Whether color-font glyphs (`COLR`/`CPAL`, `CBDT`/`CBLC`, `sbix`) render in color or fall
    /// back to monochrome outlines in [`Self::color`].
    pub(crate) color_emoji: ColorEmojiMode,
    /// Resolved East Asian emphasis mark (`w:rPr/w:em`) drawn over or under each non-whitespace
    /// glyph of this face, if any.
    pub(crate) emphasis: Option<DrawnEmphasis>,
    /// How the face stands in for the one that the run asks for.
    pub standing: Standing,
}

/// Which of Word's four emphasis-mark font geometries places a [`DrawnEmphasis`] mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum EmphasisStyle {
    /// `SimSun` `U+FF0E` below the baseline (`zh-CN` `dot`, all `underDot`).
    SimSunBelow,
    /// `MS Mincho` `U+3001`/`U+FF0E` above the baseline (`comma`, `ja-JP`/default `dot`).
    MsMinchoAbove,
    /// `Batang` `U+02DA`/`U+02D9` above the baseline (non-`zh-TW` `circle`, `ko-KR` `dot`).
    BatangAbove,
    /// `MingLiU` `U+2027`/`U+3002` above the baseline (`zh-TW` `dot`, `zh-TW` `circle`).
    MingLiuAbove,
}

impl EmphasisStyle {
    /// Measured `(x_offset_share, y_offset_share)` as `(num, den)` of the mark's device pel size.
    pub(crate) const fn offsets(self) -> ((i64, i64), (i64, i64)) {
        match self {
            Self::SimSunBelow => (
                crate::params::EMPHASIS_SIMSUN_X,
                crate::params::EMPHASIS_SIMSUN_Y,
            ),
            Self::MsMinchoAbove => (
                crate::params::EMPHASIS_MINCHO_X,
                crate::params::EMPHASIS_MINCHO_Y,
            ),
            Self::BatangAbove => (
                crate::params::EMPHASIS_BATANG_X,
                crate::params::EMPHASIS_BATANG_Y,
            ),
            Self::MingLiuAbove => (
                crate::params::EMPHASIS_MINGLIU_X,
                crate::params::EMPHASIS_MINGLIU_Y,
            ),
        }
    }
}

/// Resolved East Asian emphasis mark attached to a [`Face`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DrawnEmphasis {
    /// Font used to draw the emphasis mark glyph.
    pub(crate) font: FontId,
    /// Glyph ID of [`Self::ch`] in [`Self::font`].
    pub(crate) glyph: u32,
    /// Unicode character of the emphasis mark.
    pub(crate) ch: char,
    /// Font size at which the mark glyph is drawn.
    pub(crate) size: Length,
    /// Offset geometry for this mark font.
    pub(crate) style: EmphasisStyle,
    /// Whether this mark expands line room below the baseline (`underDot` or `zh-CN`) rather
    /// than above.
    pub(crate) expands_below: bool,
    /// Scaled `usWinAscent` (`script_top`) of [`Self::font`] at [`Self::size`].
    pub(crate) win_top: Length,
    /// Scaled `usWinDescent` (`descent`) of [`Self::font`] at [`Self::size`].
    pub(crate) win_desc: Length,
}

/// Whether a [`Face`] belongs to a phonetic guide's guide text (`w:ruby/w:rt`) or a stacked
/// warichu row (`w:eastAsianLayout w:combine="1"`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum RubyGuide {
    /// Ordinary text or the base text of a phonetic guide.
    #[default]
    None,
    /// Guide text (`w:rt`) placed over a phonetic guide's base text.
    Guide,
    /// Half-size row of a stacked two-in-one warichu block.
    Warichu,
}

impl RubyGuide {
    /// `Guide` when `guide` is true, `Warichu` when `warichu` is true, else `None`.
    #[must_use]
    pub(crate) const fn of_run(guide: bool, warichu: bool) -> Self {
        if guide {
            Self::Guide
        } else if warichu {
            Self::Warichu
        } else {
            Self::None
        }
    }

    /// Whether this face is phonetic guide text (`w:ruby/w:rt`).
    #[must_use]
    pub(crate) const fn is_guide(self) -> bool {
        matches!(self, Self::Guide)
    }

    /// Whether this face is a stacked warichu row (`w:eastAsianLayout w:combine="1"`).
    #[must_use]
    pub(crate) const fn is_warichu(self) -> bool {
        matches!(self, Self::Warichu)
    }

    /// Whether the face's raise is part of its stacked line extent rather than a shift added by
    /// `shift_room` under multiple spacing.
    #[must_use]
    pub(crate) const fn is_stacked(self) -> bool {
        matches!(self, Self::Guide | Self::Warichu)
    }
}

/// Whether OpenType color glyphs render in color or as monochrome outlines for a [`Face`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum ColorEmojiMode {
    /// Render OpenType color layers/bitmaps (default/automatic run color).
    #[default]
    Color,
    /// Render monochrome outlines in the run's explicit fill/outline color.
    Monochrome,
}

/// Source of [`Face::background`]: run shading (`w:rPr/w:shd`) or run highlight (`w:highlight`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum BackgroundSource {
    /// Run shading (`w:rPr/w:shd`), or no background.
    #[default]
    Shading,
    /// Run highlight (`w:highlight`).
    Highlight,
}

impl Face {
    /// The drawn fill behind the run's text: solid highlight/shading or tiled shading pattern.
    pub(crate) const fn background_fill(&self) -> Option<ShadingFill> {
        if let Some(color) = self.background {
            Some(ShadingFill::Solid(color))
        } else if let Some(pattern) = self.background_pattern {
            Some(ShadingFill::Pattern(pattern))
        } else {
            None
        }
    }
}

/// Which width unit balanced spaces and East Asian auto-space use for a [`Face`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum BalanceWidth {
    /// Scaled `OS/2` `xAvgCharWidth` (non-East-Asian face without an East Asian fallback slot).
    #[default]
    AverageWidth,
    /// Half-em (and quarter-em auto-space) East Asian unit (the face itself is East Asian or the
    /// run's resolved East Asian font is an East Asian face).
    HalfEm,
}

/// Index of an interned inline character border (`w:rPr/w:bdr`) in [`super::Shaper`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RunBorderIndex(TableSlot);

impl RunBorderIndex {
    /// Creates an index for slot `slot` (0-based), returning `None` if it exceeds `u16::MAX - 1`.
    pub(crate) fn from_slot(slot: usize) -> Option<Self> {
        TableSlot::of(slot).map(Self)
    }

    /// The 0-based slot in [`super::Shaper`].
    pub(crate) const fn slot(self) -> usize {
        self.0.index()
    }
}

/// Whether a run carries an active character border (`w:rPr/w:bdr` with a visible line style or
/// `w:frame="1"`), under which Word writes each space as its own PDF text object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum RunBorder {
    /// No active character border.
    #[default]
    None,
    /// Active character border (visible style or `w:frame="1"`).
    Active,
}

/// How a run's glyph interiors are filled (`w14:textFill`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DrawnTextFill {
    /// Normal opaque solid fill in [`Face::color`].
    #[default]
    Solid,
    /// No interior fill (`w14:noFill` or hollow `w:outline`): hollow when outlined, hidden when not.
    None,
    /// Opaque white interior fill (`#FFFFFF`) masking a shadow behind `w:outline` + `w:shadow`.
    White,
    /// Translucent solid fill in [`Face::color`] at this opacity (`0 < opacity < FULL`).
    Translucent(Opacity),
    /// Linear gradient fill interned in [`super::Shaper::text_gradient`].
    Gradient(usize),
}

/// The room that the shadow of a run's text takes in its line, past the face's own ascent and
/// descent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ShadowRoom {
    /// The room above the ascent.
    pub above: Length,
    /// The room below the descent.
    pub below: Length,
}

impl ShadowRoom {
    /// Whether the room is none.
    #[must_use]
    pub fn is_none(self) -> bool {
        self == Self::default()
    }
}

/// How the target draws a run's text shadow: as one filled path of its glyphs' outlines, or as an
/// effect picture of its glyphs' outlines (with an optional blur, opacity and outline stroke).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShadowForm {
    /// One filled path of the glyphs' outlines (sharp, opaque, no outline).
    Paths,
    /// One effect picture of the glyphs' outlines, blurred by `blur`, at `opacity`, and stroked
    /// by `outline_width` (zero when the run has no outline).
    Picture {
        /// The scaled blur radius, zero for a sharp shadow.
        blur: Length,
        /// The opacity of the shadow (`100% - w14:alpha`).
        opacity: f_office_paint::Opacity,
        /// The width of the line along the glyphs' outlines (`w14:textOutline`), zero when none.
        outline_width: Length,
    },
}

/// The shadow of a run's text that the target draws before the text: how far it lies right of and
/// below the glyphs, its color and its form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DrawnShadow {
    /// How far right of the glyphs it lies, below 0 when it lies left of them.
    pub across: Length,
    /// How far below the glyphs it lies, below 0 when it lies above them.
    pub down: Length,
    /// Its color.
    pub color: Rgb,
    /// Whether the target draws it as filled paths or as an effect picture.
    pub form: ShadowForm,
}

/// What of a run the target draws with the outline of the bold that it makes itself, where it
/// draws paths or pictures of the glyphs, and what as text with a line along the glyphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BoldDrawing {
    /// Nothing: the run is not of a synthetic bold face, or the target only strokes its text.
    #[default]
    Line,
    /// The shadow, the glow and the reflection of the text, which itself keeps its line.
    Effects,
    /// Also the text: the run has a line of its own that the target draws as a path
    /// (`w14:textOutline`), or a 3-D format that shows (`w14:props3d`).
    TextToo,
}

/// Legacy WordprocessingML embossed or imprinted relief (`w:emboss`, `w:imprint`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextRelief {
    /// Raised relief (`w:emboss`): `#999999` at `(0, 0)`, `#000000` at `(-2d, -2d)`, main at `(-d, -d)`.
    Emboss,
    /// Engraved relief (`w:imprint`): `#000000` at `(+2d, +2d)`, `#999999` at `(0, 0)`, main at `(+d, +d)`.
    Imprint,
}

/// The glow around a run's text (`w14:glow`) that the target draws as an effect picture under
/// the text: its scaled radius, color, and opacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DrawnGlow {
    /// The scaled glow radius.
    pub radius: Length,
    /// Its color.
    pub color: Rgb,
    /// Its opacity (`100% - w14:alpha`).
    pub opacity: Opacity,
}

/// The reflection under a run's text (`w14:reflection`) drawn as an effect picture under the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DrawnReflection {
    /// Mirror pivot below the run's baseline (`dist * descent / REFLECTION_DIST_SCALE`).
    pub pivot: Length,
    /// Scaled blur radius (`blurRad * line_size / TEXT_SHADOW_SIZE`).
    pub blur: Length,
    /// Start of the opacity fade below the run's baseline.
    pub fade_start: Length,
    /// End of the opacity fade below the run's baseline.
    pub fade_end: Length,
    /// Starting opacity at `fade_start`.
    pub start_opacity: Opacity,
    /// Ending opacity at `fade_end`.
    pub end_opacity: Opacity,
    /// Width of the run's outline stroke (`w14:textOutline`), zero when none.
    pub outline_width: Length,
}

/// Whether a run is math text inside an equation (`m:oMath`, excluding `m:nor` normal text).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathRole {
    /// Outside an equation, or normal text (`m:nor`) inside one.
    #[default]
    Plain,
    /// A math run inside an equation.
    Equation,
}

/// Where a run lies in an equation, as far as its line and its drawing need.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MathFace {
    /// Whether the run is math text inside an equation (`m:oMath`, excluding `m:nor` normal text).
    pub role: MathRole,
    /// Role of this run relative to an `m:oMath` equation (including `m:nor` normal text) for
    /// character borders, highlights, and shading.
    pub(crate) outer: crate::props::EquationOuter,
    /// Whether the run lies in a part of a stacked fraction, or in a limit over or under an
    /// n-ary operator. Such a run takes its line at its own size, and the room that it needs
    /// above the line's text comes on top of the line, unscaled by multiple spacing.
    pub in_fraction: bool,
    /// Whether the run is an n-ary operator that a display draws with the larger variant of
    /// its glyph from the math font's `MATH` table.
    pub large: bool,
    /// Whether the run is an n-ary operator glyph (`m:nary`), whose `MATH` italic correction is
    /// used only to position its limits, not as trailing advance before following runs.
    pub(crate) operator: MathOperatorKind,
    /// Whether this math run's full size matches the equation's outermost control size.
    pub(crate) size_match: MathSizeMatch,
    /// The equation's outermost control size for automatic math spaces outside script style;
    /// zero in script style, outside an equation, or when unset.
    pub(crate) space_size: Length,
    /// The level of the run's script glyphs, a script or a script of a script; none where the
    /// run keeps its base glyphs.
    pub script_level: Option<f_office_fonts::ScriptLevel>,
    /// How the line gives the run its room.
    pub room: MathRoom,
    /// Whether the run is the text of a phantom that is not shown, which takes its room in the
    /// line and draws nothing.
    pub phantom: bool,
    /// Role of a base-height delimiter character (`m:d` begin, end, or separator character),
    /// for horizontal device stepping at math-object edges.
    pub delimiter: crate::props::MathDelimiter,
    /// The run's shift rest: the sum of the shifts of the parts that hold it less that sum
    /// rounded to the nearest dot, which places its glyphs. A move that keeps a gap at a bar
    /// sets it to the part's exact place less its drawn place, and a glyph that stands at a
    /// place of its own in whole dots has none.
    pub shift_rest: Length,
    /// Whether the run stands where the shifts of the parts that hold it put it, or at a place of
    /// its own in whole dots ([`Self::stand_at_own_place`]).
    pub place: MathPlace,
    /// The whole dots by which the device draws the run's glyphs, and the bars and lines that
    /// stand on them, above the place that the layout gives them: where the parts of an equation
    /// take their shift at their base's size rounded up to whole dots (`MathShiftSize`), the sum
    /// of those shifts, as the target rounds them, less the exact sum to the nearest dot, and
    /// none elsewhere. A gap rule's move keeps it. The room of the line and every measure of the
    /// layout keep the run's own rise.
    pub drawn_lift: Length,
    /// The room that the run gives its line and the structures around it, where it lies in a
    /// phantom that keeps no room above or below its baseline.
    pub room_limit: RoomLimit,
}

/// Whether a math face belongs to an n-ary operator glyph (`m:nary`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum MathOperatorKind {
    /// Any non-n-ary math glyph (ordinary run, script, delimiter, radical, etc.).
    #[default]
    Ordinary,
    /// An n-ary operator glyph (`m:nary`), whose `MATH` italic correction places its limits
    /// rather than padding its advance before upright runs or box boundaries.
    Nary,
}

/// Whether a math run's full size matches the equation's outermost control size.
/// When it differs, Word suppresses `MATH` italic correction (before upright glyphs, at structure
/// boundaries, and on superscript bases), matching its suppression of `ssty` script glyphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum MathSizeMatch {
    /// Run size matches the equation's outermost control size (or outside an equation).
    #[default]
    Matched,
    /// Run size differs from the equation's outermost control size.
    OffEquationSize,
}

/// Where the room of a run of an equation ends, as a phantom that keeps no room above its
/// baseline (`m:zeroAsc`) or none below it (`m:zeroDesc`) ends the room of the runs of its
/// content: the heights above the run's own baseline, up positive, beyond which the run gives
/// no room, by its font's lines or by its ink. Other runs have no limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RoomLimit {
    /// The height above which the run gives no room.
    pub top: Option<Length>,
    /// The height below which the run gives no room.
    pub bottom: Option<Length>,
}

impl RoomLimit {
    /// The part of the extent from `low` to `high`, heights above the run's own baseline, to
    /// which the run gives room; none when no part is left.
    #[must_use]
    pub fn of(self, (low, high): (Length, Length)) -> Option<(Length, Length)> {
        let high = self.top.map_or(high, |top| high.min(top));
        let low = self.bottom.map_or(low, |bottom| low.max(bottom));
        (low <= high).then_some((low, high))
    }

    /// The tighter of the two limits on each side, as for a phantom inside another one.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let tighter =
            |a: Option<Length>, b: Option<Length>, pick: fn(Length, Length) -> Length| match (a, b)
            {
                (Some(a), Some(b)) => Some(pick(a, b)),
                (one, None) | (None, one) => one,
            };
        Self {
            top: tighter(self.top, other.top, Length::min),
            bottom: tighter(self.bottom, other.bottom, Length::max),
        }
    }
}

impl MathFace {
    /// Makes the run stand at `place`, a place of its own in whole dots or one that only its
    /// drawing has, which keeps no shift rest.
    pub fn stand_at_own_place(&mut self, place: MathPlace) {
        self.shift_rest = Length::ZERO;
        self.place = place;
    }

    /// Whether the run is math text inside an equation (`m:oMath`, excluding `m:nor`).
    pub fn is_equation(self) -> bool {
        self.role == MathRole::Equation
    }

    /// Whether the run belongs to a vertically positioned equation structure (fraction, script,
    /// large operator, ink-sized math element, or phantom) rather than a flat baseline math run.
    pub fn has_structure(self) -> bool {
        self.in_fraction
            || self.large
            || self.script_level.is_some()
            || self.room != MathRoom::Lines
            || self.phantom
    }
}

/// Where a run of an equation stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathPlace {
    /// Where the shifts of the parts that hold it put it, with their shift rest.
    #[default]
    Shifted,
    /// Where the shifts of the parts that hold it put it, raised by a shift of its own that puts
    /// the middle of its glyph's ink on the math axis, with the shift rest of both: a delimiter
    /// of base glyphs and an n-ary operator inside a line.
    OnAxis,
    /// At a place of its own in whole dots, which keeps no shift rest: a delimiter that grows,
    /// also one that keeps its base glyph, the slash of a linear or skewed fraction, an accent
    /// over its base and the parts of a vertical assembly.
    Own,
    /// At a place of its own, as [`Self::Own`], and then carried by a gap rule's move of the part
    /// that holds it, with the shift rest of that move.
    Carried,
    /// At the place that the layout gives it from its row, drawn at a place of its own in whole
    /// dots, which keeps no shift rest: a radical's root sign and its bar.
    DrawnOwn,
}

impl MathPlace {
    /// Where a run that stands at this place stands once a gap rule's move of the part that
    /// holds it carries it: a run at a place of its own in the layout is then carried, and every
    /// other run keeps its place.
    #[must_use]
    pub const fn carried(self) -> Self {
        match self {
            Self::Own => Self::Carried,
            other => other,
        }
    }
}

/// What a glyph of a part of a stacked fraction does in the gap rule that moves the part away
/// from the fraction's bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapRowRole {
    /// It can give the part its own row, and the rule measures its ink at its exact place from
    /// that row.
    Row,
    /// It gives no row, and the rule measures its ink at its exact place from the row.
    OnRow,
    /// It gives no row, and the rule measures its ink where the device draws it.
    Drawn,
}

/// How a line gives a run of an equation its room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathRoom {
    /// The room of its font's lines.
    #[default]
    Lines,
    /// For a part of a fraction of an inline equation in a font without a `MATH` table, room
    /// below the line as far as the ink of its glyphs, and not as far as its font's descent.
    InkBelow,
    /// For a display's n-ary operator drawn with the larger variant of its glyph, for a run
    /// in a limit over or under it, for a part of a fraction of an inline equation, and on a
    /// target whose quirk variant is `DisplayFractionRoom::Ink` for a part of a fraction of a
    /// display, the room of its ink, with the math font's `MathLeading` (`leading`, at the size
    /// of the equation) above it, and not the room of its font's lines. Only for a font with a
    /// `MATH` table.
    Ink {
        /// The space above the ink.
        leading: Length,
    },
    /// On a target whose quirk variant is `ScriptRoom::Ink`, for a superscript or a subscript of
    /// an inline equation outside a fraction: the room of its font's lines on the line's
    /// baseline, as `Lines` gives, and also the room of its ink as drawn, raised or lowered with
    /// the script (`Face::rise`), with the math font's `MathLeading` (`leading`, at the size of
    /// the equation) above it. In a font without a `MATH` table, such as a run of normal text,
    /// `leading` is that of the equation's math font.
    LinesAndInk {
        /// The space above the ink.
        leading: Length,
    },
}

/// How a face stands in for the face that a run asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Standing {
    /// Whether the face stands in for a bold face that its family does not have.
    pub synthetic_bold: bool,
    /// Whether the face is an upright face that stands in for an italic face: its family has
    /// no italic face, or the target draws the run's characters in the upright face of an
    /// italic run.
    pub synthetic_italic: bool,
    /// Whether the face stands in for the font that the run names, which the fonts of the
    /// layout do not hold under that name.
    pub font: bool,
}

/// The lines that painting adds to a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RunLines {
    /// The kind of line under the text, in the form that the target draws.
    pub under: Underline,
    /// Explicit underline color (`w:u w:color` / `w:themeColor`), or `None` to use [`Face::color`].
    pub under_color: Option<Rgb>,
    /// The line through the text, in the form that the target draws.
    pub through: Strike,
    /// A bar in the margin beside each of the run's lines, which marks a tracked change.
    pub change_bar: bool,
}

impl Face {
    /// The rise at which the device draws the run's glyphs: its rise and its drawn lift.
    #[must_use]
    pub fn drawn_rise(&self) -> Length {
        self.rise + self.math.drawn_lift
    }

    /// The color in which this face's underline paints: its explicit underline color when set,
    /// else its text color.
    #[must_use]
    pub const fn underline_color(&self) -> Rgb {
        match self.lines.under_color {
            Some(color) => color,
            None => self.color,
        }
    }
    /// Scales a value in font units to the nominal size.
    #[must_use]
    pub fn scale(&self, font_units: impl Into<i64>) -> Length {
        self.scale_to(font_units, self.size)
    }

    /// How much a shrinkable space of advance `advance` in this face may shrink under pre-mode-15
    /// `compressPunctuation`: down to a quarter of its horizontally scaled (`w:w`) face size.
    #[must_use]
    pub(crate) fn pre_mode15_space_shrink(&self, advance: Length) -> Length {
        let scaled_size = match self.scale {
            Some(percent) if percent > 0 && percent != f_office_units::scale::PERCENT => {
                Length::from_units(
                    i64::try_from(
                        i128::from(self.size.units()) * i128::from(percent)
                            / i128::from(f_office_units::scale::PERCENT),
                    )
                    .unwrap_or(self.size.units()),
                )
            }
            _ => self.size,
        };
        let floor = scaled_size.div_toward_zero(crate::params::EAST_ASIAN_SPACING_PARTS);
        (advance - floor).max(Length::ZERO)
    }

    /// Scales a value in font units to the size `size`, to the nearest half-EMU.
    #[must_use]
    pub(crate) fn scale_to(&self, font_units: impl Into<i64>, size: Length) -> Length {
        let em = i64::from(self.metrics.units_per_em.max(1));
        Length::from_units(div_round(font_units.into() * size.units(), em))
    }

    /// The single line height: the font's own line ([`Self::own_line`]), at the line size, or
    /// its device pixel line height when the rule sizes lines on the device.
    #[must_use]
    pub fn line_height(&self) -> Length {
        self.single_line
            .device_line_height(&self.metrics, self.line_size)
            .unwrap_or_else(|| self.single_line.line_height(&self.metrics, self.line_size))
    }

    /// The single line height at the face's own size, which a script or a fraction's part
    /// draws smaller than its line size ([`Self::line_height`]) when its line is that of the
    /// full size.
    #[must_use]
    pub fn own_size_line_height(&self) -> Length {
        self.single_line.line_height(&self.metrics, self.size)
    }

    /// The part of the line below the baseline: the face's descent, at the line size.
    #[must_use]
    pub fn descent(&self) -> Length {
        let em = i64::from(self.metrics.units_per_em.max(1)) * f_office_units::scale::PERCENT;
        let hundredths = i64::from(self.metrics.descent) * f_office_units::scale::PERCENT
            + self.single_line.east_asian_room_hundredths(&self.metrics);
        Length::from_units(div_round(hundredths * self.line_size.units(), em))
    }

    /// The font's single line in font units, by the target's rule ([`SingleLine::of_metrics`]).
    fn own_line(&self) -> i64 {
        self.single_line.of_metrics(&self.metrics)
    }

    /// The room that the line of a font made for East Asian text gets above and below its
    /// text: 0.15 of its own line each, in font units.
    fn east_asian_extra(&self) -> i64 {
        self.single_line.east_asian_room(&self.metrics)
    }

    /// The room that the line of a font made for East Asian text gets above its text and below it,
    /// each, at the face's size, or `None` for another font:
    /// [`crate::params::EAST_ASIAN_LINE_EXTRA`] of its win line, not rounded to font units.
    #[must_use]
    pub(crate) fn east_asian_side(&self) -> Option<Length> {
        let side = (self.win_line())
            .checked_mul(crate::params::EAST_ASIAN_LINE_EXTRA)?
            .div_toward_zero(f_office_units::scale::PERCENT);
        (self.east_asian_extra() > 0).then_some(side)
    }

    /// The room that a line of a turned frame gives the face above and below its text beyond
    /// that of an upright line and beyond the share `share` of its size (a numerator and a
    /// denominator) by which every turned line is taller: for a font made for East Asian text,
    /// its East Asian room taken of its own line grown by that share, less the room of its own
    /// line, at the line size; 0 for another font. Gives it as a length and, where it is a whole
    /// number of them, in parts of `params::HEIGHT_PARTS_PER_POINT` of a point.
    #[must_use]
    pub(crate) fn turned_east_asian_room(
        &self,
        (part, whole): (i64, i64),
    ) -> (Length, Option<i64>) {
        let em = i64::from(self.metrics.units_per_em.max(1));
        let grown = self.own_line() + div_round(em * part, whole.max(1));
        let units = SingleLine::east_asian_room_of(&self.metrics, grown) - self.east_asian_extra();
        let per_part = em * Length::UNITS_PER_POINT;
        let scaled = units * self.line_size.units() * crate::params::HEIGHT_PARTS_PER_POINT;
        let parts = (scaled % per_part == 0).then_some(scaled / per_part);
        (self.scale_to(units, self.line_size), parts)
    }

    /// The room that a font made for East Asian text gets below a line of `line` whole pixels,
    /// in whole pixels: [`crate::params::EAST_ASIAN_LINE_EXTRA`] of the line, rounded to the
    /// nearest pixel; 0 for another font.
    #[must_use]
    pub(crate) fn east_asian_pixel_room(&self, line: i64) -> i64 {
        if self.east_asian_extra() == 0 {
            return 0;
        }
        div_round(
            line * crate::params::EAST_ASIAN_LINE_EXTRA,
            f_office_units::scale::PERCENT,
        )
    }

    /// The external leading of the face's single line in whole pixels at `pels` pixels per em:
    /// what [`SingleLine::of_metrics`] adds beyond `script_top + descent`, rounded to the nearest
    /// pixel (0 for East Asian fonts whose single line drops the `hhea` gap, fonts with
    /// `USE_TYPO_METRICS`, and when `w:compat/w:noLeading` is active).
    #[must_use]
    pub(crate) fn external_leading_pixels(&self, pels: u16) -> i64 {
        let win = i64::from(self.metrics.script_top) + i64::from(self.metrics.descent);
        let extra = (self.own_line() - win).max(0);
        if extra == 0 {
            return 0;
        }
        div_round(
            extra * i64::from(pels),
            i64::from(self.metrics.units_per_em.max(1)),
        )
    }

    /// The face's win line at its size: the top of the font without a line gap
    /// ([`FaceMetrics::script_top`](crate::FaceMetrics::script_top)) and its descent, which
    /// is `usWinAscent` plus `usWinDescent` for a font that does not set `USE_TYPO_METRICS`.
    #[must_use]
    pub fn win_line(&self) -> Length {
        self.scale(i64::from(self.metrics.script_top) + i64::from(self.metrics.descent))
    }

    /// The face's taller line at its size: the taller of its `hhea` line with its line gap and
    /// its win line ([`FaceMetrics::line_top`](crate::FaceMetrics::line_top) and its descent),
    /// without the room that a font made for East Asian text gets above and below its text.
    #[must_use]
    pub(crate) fn taller_line(&self) -> Length {
        self.scale(i64::from(self.metrics.line_top) + i64::from(self.metrics.descent))
    }

    /// The top of the face's taller line at its size: its taller line ([`Self::taller_line`])
    /// less its win descent, which is `usWinAscent` and the part of the `hhea` line with its
    /// line gap that is taller than the win line, for a font that does not set
    /// `USE_TYPO_METRICS`.
    #[must_use]
    pub(crate) fn line_top(&self) -> Length {
        self.scale(i64::from(self.metrics.line_top))
    }

    /// The top of the face without a line gap at its size
    /// ([`FaceMetrics::script_top`](crate::FaceMetrics::script_top)), `usWinAscent` for a
    /// font that does not set `USE_TYPO_METRICS`.
    #[must_use]
    pub fn win_top(&self) -> Length {
        self.scale(i64::from(self.metrics.script_top))
    }

    /// The descent of the face's win line at its size (`usWinDescent` for a font that does not
    /// set `USE_TYPO_METRICS`), without the East Asian single-line room.
    #[must_use]
    pub(crate) fn win_descent(&self) -> Length {
        self.scale(i64::from(self.metrics.descent))
    }

    /// The top of the face's win line at its unscaled line size (`face.line_size`), which equals
    /// [`Self::win_top`] for non-script runs and preserves the base run size for super/subscripts.
    #[must_use]
    pub(crate) fn line_win_top(&self) -> Length {
        self.scale_to(i64::from(self.metrics.script_top), self.line_size)
    }

    /// The descent of the face's win line at its unscaled line size (`face.line_size`), without
    /// the East Asian single-line room.
    #[must_use]
    pub(crate) fn line_win_descent(&self) -> Length {
        self.scale_to(i64::from(self.metrics.descent), self.line_size)
    }

    /// The face's ascent and descent at the line size, as [`Self::ascent`] and
    /// [`Self::descent`] give them, in whole parts of `params::HEIGHT_PARTS_PER_POINT` of a point
    /// instead of half-EMUs, for a face whose units per em divide
    /// `params::WHOLE_HEIGHT_UNITS_PER_EM` (such as 256, 1,024 and 2,048) whose run is neither
    /// raised nor lowered and whose shadow takes no room; `None` for another face, or where the
    /// parts are not whole, which a size in half points never gives, or where the line's height
    /// rounds down to dots.
    #[must_use]
    pub fn whole_line(&self) -> Option<(i64, i64)> {
        if !crate::params::WHOLE_HEIGHT_UNITS_PER_EM
            .is_multiple_of(self.metrics.layout_units_per_em())
            || self.raised != Length::ZERO
            || !self.shadow_room.is_none()
        {
            return None;
        }
        let per_part = i64::from(self.metrics.units_per_em)
            * Length::UNITS_PER_POINT
            * f_office_units::scale::PERCENT;
        let scaled = (i64::from(self.metrics.descent) * f_office_units::scale::PERCENT
            + self.single_line.east_asian_room_hundredths(&self.metrics))
            * self.line_size.units()
            * crate::params::HEIGHT_PARTS_PER_POINT;
        let line = self
            .single_line
            .whole_line_parts(&self.metrics, self.line_size)?;
        let descent = (scaled % per_part == 0).then_some(scaled / per_part)?;
        Some((line - descent, descent))
    }

    /// The part of the line above the baseline.
    #[must_use]
    pub fn ascent(&self) -> Length {
        self.line_height() - self.descent()
    }

    /// The part of the line above the baseline that the run needs, raised or lowered with
    /// its text, with the room of its shadow.
    #[must_use]
    pub fn raised_ascent(&self) -> Length {
        self.shifted_ascent() + self.shadow_room.above
    }

    /// The part of the line below the baseline that the run needs, raised or lowered with
    /// its text, with the room of its shadow.
    #[must_use]
    pub fn raised_descent(&self) -> Length {
        self.shifted_descent() + self.shadow_room.below
    }

    /// The part of the line above the baseline that a non-whitespace run needs, including its
    /// character border room (`w:rPr/w:bdr`).
    #[must_use]
    pub(crate) fn bordered_ascent(&self) -> Length {
        if self.border_room > Length::ZERO {
            self.raised_ascent().max(Length::ZERO) + self.border_room
        } else {
            self.raised_ascent()
        }
    }

    /// The part of the line below the baseline that a non-whitespace run needs, including its
    /// character border room (`w:rPr/w:bdr`).
    #[must_use]
    pub(crate) fn bordered_descent(&self) -> Length {
        if self.border_room > Length::ZERO {
            self.raised_descent().max(Length::ZERO) + self.border_room
        } else {
            self.raised_descent()
        }
    }

    /// The part of the line above the baseline that the run needs, raised or lowered with
    /// its text, without the room of its shadow, and none above its room limit.
    #[must_use]
    pub fn shifted_ascent(&self) -> Length {
        if self.ruby_guide.is_warichu() {
            return self.ascent();
        }
        let ascent = self.ascent() + self.raised;
        self.math
            .room_limit
            .top
            .map_or(ascent, |top| ascent.min(self.rise + top))
    }

    /// The part of the line below the baseline that the run needs, raised or lowered with
    /// its text, without the room of its shadow, and none below its room limit.
    #[must_use]
    pub fn shifted_descent(&self) -> Length {
        if self.ruby_guide.is_warichu() {
            return self.descent();
        }
        let descent = self.descent() - self.raised;
        self.math
            .room_limit
            .bottom
            .map_or(descent, |bottom| descent.min(-(self.rise + bottom)))
    }
}

/// Whether a glyph without `w:rtl` uses a non-default `w:eastAsia` font (other than Word's
/// default `Times New Roman`), used for Word's RTL-unit punctuation/space reordering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum UnitEastAsia {
    /// Default (`Times New Roman`, unnamed, or inside a `w:rtl` run).
    #[default]
    Default,
    /// Non-default `w:eastAsia` font on a run without `w:rtl`.
    NonDefault,
}

/// The inherited direction of a run, separate from complex script formatting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunDirection {
    /// No RTL characteristics apply.
    #[default]
    LeftToRight,
    /// The run has RTL characteristics, with the class of its bidi language.
    RightToLeft(BidiLanguageClass),
}

impl RunDirection {
    /// The direction of a run that has `w:rtl` when `rtl`, with the class of its bidi
    /// language; a run without a bidi language has the first class.
    #[must_use]
    pub fn of(rtl: bool, class: Option<BidiLanguageClass>) -> Self {
        if rtl {
            Self::RightToLeft(class.unwrap_or_default())
        } else {
            Self::LeftToRight
        }
    }

    /// This direction with the class `class` of the bidi language, for a run with `w:rtl`.
    #[must_use]
    pub fn with_class(self, class: Option<BidiLanguageClass>) -> Self {
        match self {
            Self::LeftToRight => self,
            Self::RightToLeft(_) => Self::RightToLeft(class.unwrap_or_default()),
        }
    }

    /// The class of the bidi language of a run with `w:rtl`; none for another run.
    #[must_use]
    pub fn class(self) -> Option<BidiLanguageClass> {
        match self {
            Self::LeftToRight => None,
            Self::RightToLeft(class) => Some(class),
        }
    }
}

/// The side of the border between a run's font slots (East Asian, High ANSI, complex script and
/// ASCII/other) that a character lies on (its font side). The PDF writer of a target with
/// `FontSideChange::StartsObject` starts a text object where the side changes, also when both
/// slots resolve to one face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontSide {
    /// A character that the run's East Asian font draws.
    EastAsian,
    /// A character that the run's High ANSI font draws when the run's ASCII and High ANSI font
    /// slots differ.
    HighAnsi,
    /// A character of a run without complex script formatting that the run's complex script
    /// font draws apart from its ASCII neutrals (when the run's East Asian font is not Word's
    /// default `Times New Roman`, or comes from Word's template below `ARABIC_NEUTRAL_MODE`).
    ComplexScript,
    /// A character that the run's other fonts draw (or its ASCII font, including U+0020 spaces,
    /// when its ASCII and High ANSI slots differ, or when they lie next to the run's complex
    /// script text whose neutrals leave).
    Other,
    /// A space (when ASCII and High ANSI slots match and no split complex script text lies next
    /// to it), a complex script character whose neutrals stay, every character of a run with
    /// complex script formatting, or another character that no rule puts on a side.
    #[default]
    Open,
}

/// The index of a face in a shaper's faces ([`super::Shaper::faces`]), which only the shaper
/// makes, when it first uses the face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceIndex(pub(super) usize);

#[cfg(test)]
impl FaceIndex {
    /// The face that a shaper used `n`-th, from 0, for a test that names faces by their order.
    pub(crate) const fn nth(n: usize) -> Self {
        Self(n)
    }
}

impl Glyph {
    /// Whether the glyph draws nothing and only carries the fills and lines of a run that lies
    /// wholly in a split cluster ([`SplitGlyph::MarksOnly`]).
    #[must_use]
    pub(crate) const fn marks_only(&self) -> bool {
        matches!(self.split, Some(SplitGlyph::MarksOnly(_)))
    }

    /// Whether this glyph participates as a full-width East Asian character in East Asian line
    /// breaking and justified inter-character gap spread: any character in
    /// [`crate::character_class::CharacterClass::FullWidthCell`] or the Supplementary Ideographic
    /// Plane, or any BMP non-halfwidth, non-whitespace, non-soft-hyphen, non-PUA character routed
    /// to [`FontSide::EastAsian`].
    #[must_use]
    pub(crate) fn is_east_asian_cell(&self) -> bool {
        crate::character_class::CharacterClass::FullWidthCell.contains(self.ch)
            || ('\u{20000}'..='\u{2FFFF}').contains(&self.ch)
            || (self.side == FontSide::EastAsian
                && self.ch <= '\u{FFFF}'
                && !crate::character_class::is_halfwidth_east_asian(self.ch)
                && !self.ch.is_whitespace()
                && self.ch != '\u{00AD}'
                && !('\u{E000}'..='\u{F8FF}').contains(&self.ch))
    }

    /// Which part of a horizontal run that stands upright the glyph is; none for a glyph of no
    /// such run.
    #[must_use]
    pub(crate) fn horizontal_part(&self) -> Option<HorizontalPart> {
        self.horizontal.map(|horizontal| horizontal.part)
    }
}

#[cfg(test)]
impl Glyph {
    /// A glyph of the face `face` that shows `ch`, for tests: the glyph ID 1 and an advance of
    /// 10 half-EMUs, left to right, with no offset, spacing or written width, and not in a list
    /// label.
    pub(crate) fn plain(face: FaceIndex, ch: char) -> Self {
        Self {
            face,
            ch,
            id: 1,
            advance: Length::from_units(10),
            offset: (Length::ZERO, Length::ZERO),
            spacing: Length::ZERO,
            run_spacing: Length::ZERO,
            kerning: Length::ZERO,
            auto_space: Length::ZERO,
            trailing_auto_space: Length::ZERO,
            auto_space_at_end: AutoSpaceAtEnd::Shrinks,
            cell_lead: Length::ZERO,
            cell_trail: Length::ZERO,
            split: None,
            ea_space_shrink: Length::ZERO,
            grid_pitch: Length::ZERO,
            counted: Length::ZERO,
            fit_difference: Length::ZERO,
            fit_rounding: 0,
            fit_face: None,
            written: None,
            part: false,
            label: false,
            space: SpaceKind::Free,
            starts_run: false,
            no_break_space_width: NoBreakSpaceWidth::PlainSpace,
            left_out_before: LeftOutBefore::Nothing,
            direction: RunDirection::LeftToRight,
            side: FontSide::Open,
            place: TextPlace::default(),
            sizing: LineSizing::ByFace,
            punctuation_half: PunctuationHalf::Open,
            east_asian_language: None,
            unit_mirror: None,
            math_marks: MathGlyphMarks::default(),
            math_italic: Length::ZERO,
            run_border: None,
            fit_text: None,
            phonetic_guide: PhoneticGuide::Outside,
            equation_text: EquationText::Outside,
            slash_break: SlashBreak::None,
            shaped_break: ShapedBreak::None,
            gap_island: GapIsland::None,
            symbol_source: None,
            unsticky_ea_face: None,
            source: GlyphSource::Text,
            horizontal: None,
            unit_east_asia: UnitEastAsia::Default,
        }
    }
}

/// Where a glyph of a line comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GlyphSource {
    /// It shows characters of the document's text.
    #[default]
    Text,
    /// It is a tatweel (U+0640) of a kashida, which a justified line adds to lengthen a letter
    /// joint. Word writes its text in a PDF as a space.
    Kashida,
    /// It is an extra glyph produced when the shaping of Arabic or Thai text decomposes a cluster
    /// into more glyphs than characters, such as a detached dot mark of an Arabic ligature or the
    /// NIKHAHIT of a Thai SARA AM. Word writes its text in a PDF as a space while layout keeps its
    /// cluster character.
    Decomposed,
}

/// The faces that a shaper has used so far, read by their face indices.
#[derive(Clone, Copy, Debug)]
pub struct Faces<'s>(pub(super) &'s [Face]);

impl<'s> Faces<'s> {
    /// An empty face table for unit tests without face metrics.
    #[cfg(test)]
    pub(crate) const EMPTY: Self = Self(&[]);

    /// Wraps a slice of faces for unit tests.
    #[cfg(test)]
    pub(crate) const fn from_slice(faces: &'s [Face]) -> Self {
        Self(faces)
    }

    /// The face at `index`, or none for an index of another shaper beyond its faces.
    #[must_use]
    pub fn get(self, index: FaceIndex) -> Option<&'s Face> {
        self.0.get(index.0)
    }
}

/// How a line treats a space glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpaceKind {
    /// A space that a line may break at and that a justified line stretches or shrinks.
    #[default]
    Free,
    /// A space typed in an equation's math run: a line does not break at it, and a justified
    /// line neither stretches nor shrinks it. It sizes its line as a space does.
    Equation,
    /// The space after a binary operator or a relation at the top level of an equation in a
    /// line, a no-break space after a hair space for a relation: a line may break after it, and
    /// all of it hangs past the line's end there, but a justified line neither stretches nor
    /// shrinks it. Its rank says whether the line takes it only where it holds no other place
    /// that fits.
    Operator {
        /// The rank of the place.
        rank: OperatorRank,
        /// The size of the run that holds it, the size of the equation's text at the place, in
        /// half points, at most `u16::MAX`: Word's sizes stop at 3,276 half points.
        half_points: u16,
        /// Whether half of this break space stays in the line's width when a typed space stands
        /// between a math structure and the breaking operator.
        keep: OperatorBreakKeep,
    },
    /// A no-break space that a justified line stretches or shrinks as a free space, where the
    /// target gives it a plain space's share: a line does not break at it.
    NoBreak,
    /// A continuation glyph of a math glyph assembly (such as a stretched accent or grouping
    /// character) whose text is a space (`U+0020`) so PDF text extraction does not repeat the
    /// character: a line does not break at it, a justified line does not stretch it, and its ink
    /// still sizes the line.
    Assembly,
    /// A fixed space that neither breaks words nor strips or hangs at line end, such as a
    /// Unicode space (`U+2002`, `U+2003`, `U+2005`, `U+3000`) under non-Korean East Asian
    /// `w:wordWrap w:val="0"`. It sizes its line as a space does.
    Fixed,
    /// An en space (`U+2002`) inside a `FORMTEXT` form field result, Word's visible form blank:
    /// a fixed space that also sizes its line as any other glyph does.
    FormBlank,
    /// A space widened under `w:balanceSingleByteDoubleByteWidth` that stands alone between two
    /// East Asian characters (or in pre-mode-15): a line may break at it and strip or hang it at
    /// line end, and a justified or distributed line treats it as an East Asian cell rather than a
    /// word space (neither stretching nor shrinking it, nor excluding it from Mode-15 Phase-2.5
    /// gap lead).
    Balanced,
    /// A space widened under mode 15+ `w:balanceSingleByteDoubleByteWidth` that is not isolated
    /// between two East Asian characters (such as consecutive spaces or a space adjacent to Latin
    /// or digits): a line may break at it and strip or hang it at line end, and a justified line
    /// neither stretches it in Phase 1 nor shrinks it, while Mode-15 distributed alignment
    /// (`w:jc="distribute"`) still excludes it from Phase-2.5 gap lead as a word space.
    BalancedWord,
    /// A native half-em East Asian space under mode 15+ `w:balanceSingleByteDoubleByteWidth`
    /// that is not isolated between two East Asian characters: a line may break at it and strip
    /// or hang it at line end, and a justified line stretches it when expanding (`spread > 0`),
    /// but never shrinks it during line breaking or on overfull lines.
    BalancedStretch,
    /// A space that shrinks on overfull justified lines and during line breaking, but on positive
    /// justified expansion (`spread > 0`) shares Phase-3 full-width gap spread rather than Phase-1
    /// space stretch: a native half-em East Asian space before mode 15 under `w:useFELayout`
    /// without `w:balanceSingleByteDoubleByteWidth`, or an ordinary space immediately beside an
    /// inline equation (`m:oMath`) in a document with an East Asian default font.
    BalancedShrink,
    /// A plain space immediately before or after an auto-numbered footnote/endnote mark in a
    /// document with an East Asian default font: a line may break at it and strip or hang it at
    /// line end, and a justified line neither stretches nor shrinks it, while the adjacent mark
    /// itself receives its own Phase-3 East Asian gap shares on each side.
    InlineEdge,
    /// A space code (`U+F020` or `U+0020`) in a symbol font (`Symbol`, `Wingdings`, `Wingdings 2`,
    /// `Wingdings 3`, `Webdings`) whose extracted text is `' '`: an ordinary symbol glyph that
    /// neither breaks words, strips or hangs at line end, nor stretches under justification, and
    /// sizes its line by its face.
    Symbol,
}

/// The rank of a place where a line of an equation may break at an operator
/// ([`SpaceKind::Operator`]): a line ends at a place of the low rank only where it holds no
/// place of the main rank that fits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OperatorRank {
    /// A place at a binary operator or a relation.
    #[default]
    Main,
    /// A place at the multiplication sign `×`, the slash `/` or the backslash `\`.
    Low,
}

/// How much of an operator break space stays in a wrapped line's width when a typed math space
/// separates a math structure from the breaking operator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OperatorBreakKeep {
    /// All of the operator break space hangs past the line's end.
    #[default]
    None,
    /// Half of the operator break space stays in the width of the line ending at this break
    /// (`m:brkBin` `before` after a math structure and a typed space).
    HalfBefore,
    /// Half of the operator break space adds to the width of the line starting after this break
    /// (`m:brkBin` `after` before a typed space and a math structure).
    HalfAfter,
}

impl SpaceKind {
    /// Whether a space of this kind is fixed: a [`Self::Fixed`], [`Self::FormBlank`], or
    /// [`Self::Symbol`] space.
    #[must_use]
    pub(crate) const fn is_fixed(self) -> bool {
        matches!(self, Self::Fixed | Self::FormBlank | Self::Symbol)
    }

    /// Whether a line may break at and strip/hang a space of this kind.
    #[must_use]
    pub(crate) const fn is_breakable(self) -> bool {
        matches!(
            self,
            Self::Free
                | Self::Balanced
                | Self::BalancedWord
                | Self::BalancedStretch
                | Self::BalancedShrink
                | Self::InlineEdge
        )
    }
}

/// What the shaper left out of a run's text right before a glyph's character, in reading
/// order, that the PDF writer's text objects ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeftOutBefore {
    /// Nothing that the writer asks.
    #[default]
    Nothing,
    /// A format character: U+200B to U+200F, U+202A to U+202E or U+FEFF.
    FormatCharacter,
}

/// Whether a glyph sizes the line that holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineSizing {
    /// It sizes its line by its face.
    #[default]
    ByFace,
    /// Sizes the line by its face metrics without expanding ascent/descent for its character
    /// border (a contiguous same-face bordered run that starts with leading whitespace).
    ByFaceNoBorderRoom,
    /// It sizes no line by its face: an en or em space that its slot's face lacks and a
    /// substitute face draws, and a glyph of a horizontal run that stands upright, whose width
    /// gives its line room instead ([`Glyph::horizontal`]).
    Nothing,
}

/// How a no-break space (`U+00A0`) chooses its advance under `FixedSpaceWidths::DashWidths` and
/// `w:balanceSingleByteDoubleByteWidth`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoBreakSpaceWidth {
    /// Continues a non-East-Asian text object in the same face: takes `U+0020`'s advance and may
    /// widen under `w:balanceSingleByteDoubleByteWidth`.
    #[default]
    PlainSpace,
    /// Standalone (at the start of a text object without a preceding matching tab, after an East
    /// Asian glyph, or after a face change): under East Asian run defaults keeps its own `U+00A0`
    /// glyph advance and does not widen under `w:balanceSingleByteDoubleByteWidth`.
    OwnGlyph,
}

/// What the automatic space after the last glyph of a word gives to a line that would end with
/// the word, when the line shrinks to take it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoSpaceAtEnd {
    /// Up to half of itself, as an automatic space inside the line does.
    #[default]
    Shrinks,
    /// Nothing: the glyph's run is kerned and its face is GPOS-kerned
    /// (`f_office_fonts::KerningSource::Gpos`).
    GivesNothing,
}

/// One measured glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    /// The index of its face in [`super::Shaper::faces`].
    pub face: FaceIndex,
    /// The character that it shows.
    pub ch: char,
    /// The glyph ID in the font.
    pub id: u32,
    /// The advance width at the nominal size.
    pub advance: Length,
    /// Where the glyph's origin lies from its place in the line, to the right and up, at the
    /// nominal size: the place that the font's layout tables give a mark over its letter, or
    /// a letter that joins the next one at another height. Zero for every other glyph.
    pub offset: (Length, Length),
    /// The character spacing of its run that `advance` holds, at the nominal size, which the
    /// device steps on its own, on a target that keeps the spacing apart from the glyph's own
    /// width; else zero.
    ///
    /// quirk: `DeviceAdvance` (src/quirks.rs)
    pub spacing: Length,
    /// The run's written character spacing (`w:spacing`), at the nominal size, before any
    /// full-width doubling or device rounding; zero when the run sets no character spacing.
    pub run_spacing: Length,
    /// The pair kerning with the next glyph that `advance` holds, at the nominal size, which the
    /// device steps in whole dots on its own where the target steps the kerned run so; else
    /// zero.
    ///
    /// quirk: `KernedDeviceWidths::OwnWithKerningOnItsOwn` (src/quirks.rs)
    pub kerning: Length,
    /// The East Asian / Latin or digit auto-space (`w:autoSpaceDE` / `w:autoSpaceDN`) that
    /// `advance` holds, which the device steps in whole dots on its own under
    /// `EastAsianAutoSpace::AverageWidthHalf`; else zero.
    ///
    /// quirk: `EastAsianAutoSpace::AverageWidthHalf` (src/quirks.rs)
    pub auto_space: Length,
    /// The East Asian / Latin or digit auto-space (`w:autoSpaceDE` / `w:autoSpaceDN`) added to
    /// `advance` after this glyph, which is dropped when a line ends at this glyph.
    pub trailing_auto_space: Length,
    /// What `trailing_auto_space` gives to a line that would end at this glyph.
    pub auto_space_at_end: AutoSpaceAtEnd,
    /// Space-shrink room under pre-mode-15 `compressPunctuation`: `(advance - scaled_size / 4).max(0)`
    /// for shrinkable spaces when active, else zero.
    pub ea_space_shrink: Length,
    /// The section character-grid pitch (`w:docGrid/@w:charSpace`) that `advance` holds, which
    /// the device steps in whole dots truncated toward zero on its own under
    /// `DeviceAdvance::ExtrasOnTheirOwn`; else zero.
    ///
    /// quirk: `DeviceAdvance` (src/quirks.rs)
    pub grid_pitch: Length,
    /// The room of its character cells before the glyph, on a section whose grid snaps
    /// characters to cells (`Section::char_cells`), where it starts a stretch of glyphs that
    /// are not full-width cells: `advance` holds it, and the glyph lies that far right of its
    /// place, in whole dots. The device steps it in whole dots on its own. Zero for every other
    /// glyph.
    pub(crate) cell_lead: Length,
    /// The room of its character cells after the glyph, on a section whose grid snaps
    /// characters to cells, where it ends a stretch of glyphs that are not full-width cells:
    /// `advance` holds it, and the device steps it in whole dots on its own. Zero for every
    /// other glyph.
    pub(crate) cell_trail: Length,
    /// What the glyph has of a split cluster, a cluster whose characters lie in more than one
    /// run, which the run of its first character draws: on each glyph of a run's last cluster
    /// when characters of the next run lie in it, and on a glyph that only carries the fills
    /// and lines of a run that lies wholly in such a cluster ([`SplitGlyph`]). `None` for every
    /// other glyph.
    ///
    /// quirk: `LetterJoins::DrawingDifferences` (src/quirks.rs)
    pub(crate) split: Option<SplitGlyph>,
    /// What line breaking counts beside `advance` when it tests whether the glyph fits, at the
    /// nominal size: one font unit of a synthetic bold face, the font size over its units per
    /// em, a space too, except a later part of a ligature, on a target that counts it; else
    /// zero.
    ///
    /// quirk: `SyntheticBoldWidth::CountsAFontUnit` (src/quirks.rs)
    pub counted: Length,
    /// What line breaking counts beside `advance` and `counted` when it tests whether the glyph
    /// fits, at the nominal size, and what the line's alignment does not count: for an other
    /// character of a missing complex script font that keeps the letters' face, the advance of
    /// the same character in the face of the missing font's Latin text less its own advance;
    /// else zero.
    ///
    /// quirk: `MissingComplexOthers::LatinFallback` (src/quirks.rs)
    pub fit_difference: Length,
    /// What line breaking counts beside `advance` for the glyph's own advance and its character
    /// spacing when it tests whether the glyph fits, as a numerator over
    /// `params::ADVANCE_PARTS_PER_POINT` in half-EMUs: on a target whose line fit counts in
    /// those parts of a point, the own advance (the font's advance at the size, or the width of
    /// a balanced space) cut down to whole parts less that advance rounded to whole half-EMUs,
    /// which `advance` holds, and for each cell that takes the run's spacing, what a spacing of
    /// whole twips gains at its nearest whole part, a half up; else zero.
    ///
    /// quirk: `LineFitUnit::Whole4096ths` (src/quirks.rs)
    pub fit_rounding: i64,
    /// The face that the line's fit measures the glyph's line with, beside the faces that draw
    /// the line: for an other character of a missing complex script font that keeps the
    /// letters' face, the face of the missing font's Latin text; on the glyph after a direction
    /// mark (U+200E, U+200F), which draws nothing, or before it at the end of its run, the face
    /// that the mark's run gives the mark as a character, the face of the missing font's Latin
    /// text where the run's other characters keep the letters' face; else `None`. A line whose
    /// fit faces make it taller than its own faces adds the room by which they do below its
    /// paragraph, without moving a line of it (its fit room).
    ///
    /// quirk: `MissingComplexOthers::LatinFallback` (src/quirks.rs)
    pub fit_face: Option<FaceIndex>,
    /// The width in whole thousandths of an em that the target's PDF writer writes for the
    /// glyph, where the writer does not round its placed advance: the target's rule of written
    /// widths from the glyph's advance in font units where it differs from that rounding of
    /// the glyph's own advance, or its own advance rounded when kerning or character spacing
    /// changed its advance.
    pub written: Option<u16>,
    /// Whether the glyph is a later part of the ligature before it. A part has no advance and
    /// draws nothing, and its character joins the ligature's text.
    pub part: bool,
    /// Whether the glyph belongs to a list label, whose descent does not size its line.
    pub label: bool,
    /// How a line treats the glyph where it is a space.
    pub space: SpaceKind,
    /// Whether the glyph is the first glyph of a run of the document (`w:r`).
    pub starts_run: bool,
    /// Whether this no-break space (`U+00A0`) continues a non-East-Asian text object in the same
    /// face or stands alone with its own glyph advance.
    pub no_break_space_width: NoBreakSpaceWidth,
    /// What the shaper left out of its run's text right before the glyph's character, in
    /// reading order.
    pub left_out_before: LeftOutBefore,
    /// Whether the run's inherited direction is RTL, separate from complex script formatting.
    pub direction: RunDirection,
    /// The side of the border between its run's East Asian font and its other fonts that its
    /// character lies on.
    pub side: FontSide,
    /// Where its character lies in the text that Word cuts into pieces.
    pub place: TextPlace,
    /// Whether it sizes its line.
    pub sizing: LineSizing,
    /// Whether East Asian punctuation kerning already closed up this glyph's blank half.
    pub punctuation_half: PunctuationHalf,
    /// The run's resolved `w:lang w:eastAsia` setting (without `w:themeFontLang` fallback), used
    /// for per-run kinsoku and hanging punctuation.
    pub east_asian_language: Option<EastAsianLanguage>,
    /// For a bracket of a run without `w:rtl` whose text holds a right-to-left letter and
    /// whose East Asian font is Times New Roman, the mirrored glyph that the bracket takes where
    /// it resolves right to left in a left-to-right unit; else none.
    ///
    /// quirk: `MixedRunNumbers::UnitOrder` (src/quirks.rs)
    pub unit_mirror: Option<MirroredGlyph>,
    /// Whether this glyph has already received its trailing `MathItalicsCorrectionInfo` advance
    /// (at the end of a math script), and whether it belongs to an `m:phant` element's content.
    /// Packed into one byte so [`Glyph`] and `Piece` do not grow.
    pub(crate) math_marks: MathGlyphMarks,
    /// The `MATH` table italic correction added to `advance` at the nominal size (for example
    /// after an italic letter before an upright delimiter or structure); zero when none was added.
    pub(crate) math_italic: Length,
    /// Inline character border identity and dot-snapped per-side horizontal padding (`pad`) for
    /// line breaking and edge padding, populated after shaping when the glyph's face carries
    /// [`Face::border_spec`].
    pub(crate) run_border: Option<(RunBorderIndex, Length)>,
    /// Per-paragraph fitted-span group identifier (`w:rPr/w:fitText`), preventing line breaks,
    /// hyphenation, and justification stretch inside a fitted span.
    pub(crate) fit_text: Option<NonZeroU16>,
    /// Whether the glyph is a letter of the base text or the guide text of a phonetic guide
    /// (`w:ruby`), which a line never splits.
    pub(crate) phonetic_guide: PhoneticGuide,
    /// Whether the glyph is text of an equation, whose parts a line never splits.
    pub(crate) equation_text: EquationText,
    /// Whether a line of an equation may break right before or after the glyph, a slash or a
    /// backslash of the equation's top level.
    pub(crate) slash_break: SlashBreak,
    /// Line-break and cluster-boundary hint emitted during complex-script shaping.
    pub(crate) shaped_break: ShapedBreak,
    /// Whether this glyph belongs to an inline East Asian gap-spread island (such as an
    /// auto-numbered footnote or endnote mark under an East Asian default font) whose outer
    /// boundaries receive Phase-3 East Asian gap spread on justified lines.
    pub(crate) gap_island: GapIsland,
    /// Original source character before symbol-font text remapping (`SymbolText`), when it
    /// differs from `ch`, so East Asian auto-space classifies the glyph by its source codepoint.
    pub(crate) symbol_source: Option<char>,
    /// Whether this glyph comes from a run without `w:rtl` whose resolved `w:eastAsia` font is
    /// not Word's default (`Times New Roman`), used for Word's RTL-unit punctuation/space order.
    pub(crate) unit_east_asia: UnitEastAsia,
    /// Fresh (non-sticky) East Asian fallback face when this glyph inherited a sticky fallback
    /// face from the preceding glyph that differs from the top-of-chain fallback; used to reset
    /// sticky fallback at the start of a wrapped line.
    pub(crate) unsticky_ea_face: Option<FaceIndex>,
    /// Where the glyph comes from: the document's text, or a kashida that a justified line adds.
    pub(crate) source: GlyphSource,
    /// Which part of a horizontal run that stands upright in its vertical line the glyph is,
    /// and its step across the line; none for a glyph of no such run.
    pub(crate) horizontal: Option<HorizontalGlyph>,
}

/// A glyph of a horizontal run (`w:eastAsianLayout` with `w:vert` on) that stands upright in
/// its vertical line as one block: which part of the run it is, and its step across the line to
/// the next glyph of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HorizontalGlyph {
    /// Which part of the run the glyph is.
    pub(crate) part: HorizontalPart,
    /// The glyph's step across the line to the next glyph of its run: its advance as the run's
    /// text measures it, with the run's character spacing, the glyph's pair kerning and the pitch
    /// of the section's grid of characters.
    pub(crate) across: Length,
}

/// Which part of a horizontal run (`w:eastAsianLayout` with `w:vert` on) a glyph is, where the
/// run stands upright in its vertical line as one block: its glyphs side by side across the
/// line, on one baseline along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HorizontalPart {
    /// The run's first glyph, which takes the run's length along the line as its advance.
    Starts,
    /// A later glyph of the run, which takes no advance along the line.
    Continues,
}

impl HorizontalPart {
    /// Whether the glyph `next` continues the horizontal run of the glyph `before`.
    pub(crate) fn continues(before: &Glyph, next: &Glyph) -> bool {
        before.horizontal.is_some() && next.horizontal_part() == Some(Self::Continues)
    }
}

/// Whether a glyph is a letter of a phonetic guide (`w:ruby`), of its base text or its guide
/// text, which a line never splits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PhoneticGuide {
    /// The glyph stands outside any phonetic guide.
    #[default]
    Outside,
    /// The glyph is a letter of a phonetic guide.
    Inside,
}

/// Whether a glyph is text of an equation (`m:oMath`): a part of an equation between two places
/// where its line may break stays whole on its line, also where it is wider than the line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EquationText {
    /// The glyph is text outside any equation.
    #[default]
    Outside,
    /// The glyph is text of an equation.
    Inside,
    /// The glyph is a typed breakable math space (`U+0020`, `U+2009`, `U+200A`, `U+2000`,
    /// `U+2001`) inside an equation.
    TypedSpace,
}

/// Where a line of an equation may break at a slash `/` or a backslash `\` of its top level,
/// which takes no space of an operator: right before it in a display that breaks before its
/// operators, and right after it elsewhere, at a place of the low rank ([`OperatorRank::Low`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SlashBreak {
    /// No line breaks at the glyph.
    #[default]
    None,
    /// A line may break right before the glyph.
    Before,
    /// A line may break right after the glyph.
    After,
}

/// Whether a glyph belongs to an inline East Asian gap-spread island whose outer boundaries
/// receive Phase-3 East Asian gap spread on justified lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GapIsland {
    /// Ordinary glyph.
    #[default]
    None,
    /// Glyph of an auto-numbered footnote or endnote mark under an East Asian default font.
    NoteMark,
    /// Glyph of an inline equation (`m:oMath`) under an East Asian default font.
    Equation,
}

/// The characters of a split cluster that a run holds: of the cluster's `chars` characters, in
/// the order of reading, those from `from` up to `to`.
///
/// On the device, the cluster's width is its whole dots from the place of its glyph furthest
/// left to the place of the glyph right after it. Each of its characters takes that width
/// divided by the count of its characters, in whole dots rounded down, and its first character
/// also takes the dots that the division leaves; the characters lie in the order of reading,
/// from the left on text that reads from the left, from the right on text that reads from the
/// right. A run's fills and lines cover the dots of its characters.
///
/// quirk: `LetterJoins::DrawingDifferences` (src/quirks.rs)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SplitPart {
    /// The characters of the cluster.
    pub(crate) chars: u16,
    /// The characters of the cluster before the run's first one.
    pub(crate) from: u16,
    /// The characters of the cluster up to the run's last one.
    pub(crate) to: u16,
}

impl SplitPart {
    /// Whether characters of a later run lie in the cluster.
    #[must_use]
    pub(crate) const fn goes_on(self) -> bool {
        self.to < self.chars
    }
}

/// What a glyph has of a split cluster ([`Glyph::split`]).
///
/// quirk: `LetterJoins::DrawingDifferences` (src/quirks.rs)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SplitGlyph {
    /// A glyph of the cluster, which its run draws: the run holds the cluster's first
    /// characters, `part`.
    Drawn(SplitPart),
    /// A glyph that draws nothing and takes no room, at the cluster's end, and only carries the
    /// fills and lines of a run whose characters, `part`, lie wholly in the cluster that the
    /// run before draws.
    MarksOnly(SplitPart),
}

impl SplitGlyph {
    /// The characters of the cluster that the glyph's run holds.
    #[must_use]
    pub(crate) const fn part(self) -> SplitPart {
        match self {
            Self::Drawn(part) | Self::MarksOnly(part) => part,
        }
    }
}

/// Line-break and cluster-boundary role of a glyph produced by complex-script shaping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ShapedBreak {
    /// Ordinary glyph with no special shaped break hint.
    #[default]
    None,
    /// Word-boundary break opportunity before this glyph (from dictionary/LSTM segmentation of
    /// scripts without inter-word spaces).
    Before,
    /// Non-initial glyph of a multi-glyph shaped cluster; overflow word splitting keeps it
    /// attached to the preceding glyph of its cluster.
    Continuation,
}

/// Whether dictionary/LSTM word-boundary line breaking is enabled for one Southeast Asian script.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SeaBreakState {
    #[default]
    Off,
    On,
}

/// Southeast Asian scripts enabled for dictionary/LSTM word-boundary line breaking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SeaLineBreak {
    thai: SeaBreakState,
    lao: SeaBreakState,
    khmer: SeaBreakState,
    myanmar: SeaBreakState,
}

impl SeaLineBreak {
    /// No Southeast Asian word-boundary line breaking enabled.
    pub(crate) const NONE: Self = Self {
        thai: SeaBreakState::Off,
        lao: SeaBreakState::Off,
        khmer: SeaBreakState::Off,
        myanmar: SeaBreakState::Off,
    };

    /// Enables the Southeast Asian script corresponding to BCP-47 tag `tag`, if any.
    pub(crate) fn add_tag(&mut self, tag: &str) {
        let primary = tag.trim().split(['-', '_']).next().unwrap_or("");
        if primary.eq_ignore_ascii_case("th") {
            self.thai = SeaBreakState::On;
        } else if primary.eq_ignore_ascii_case("lo") {
            self.lao = SeaBreakState::On;
        } else if primary.eq_ignore_ascii_case("km") {
            self.khmer = SeaBreakState::On;
        } else if primary.eq_ignore_ascii_case("my") {
            self.myanmar = SeaBreakState::On;
        }
    }

    /// Whether `script` should emit dictionary/LSTM line-break opportunities.
    #[must_use]
    pub(crate) const fn allows(self, script: f_office_fonts::ShapedScript) -> bool {
        matches!(
            match script {
                f_office_fonts::ShapedScript::Thai => self.thai,
                f_office_fonts::ShapedScript::Lao => self.lao,
                f_office_fonts::ShapedScript::Khmer => self.khmer,
                f_office_fonts::ShapedScript::Myanmar => self.myanmar,
                _ => SeaBreakState::Off,
            },
            SeaBreakState::On
        )
    }
}

/// Single-byte combination of a math glyph's trailing italic correction state and `m:phant` edge
/// role, keeping `size_of::<Glyph>()` unchanged with no bit-mask literals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MathGlyphMarks {
    #[default]
    Pending,
    PendingInside,
    PendingEnter,
    PendingExit,
    PendingBoth,
    Applied,
    AppliedInside,
    AppliedEnter,
    AppliedExit,
    AppliedBoth,
}

impl MathGlyphMarks {
    pub(crate) const fn trailing_italic(self) -> TrailingItalic {
        match self {
            Self::Pending
            | Self::PendingInside
            | Self::PendingEnter
            | Self::PendingExit
            | Self::PendingBoth => TrailingItalic::Pending,
            Self::Applied
            | Self::AppliedInside
            | Self::AppliedEnter
            | Self::AppliedExit
            | Self::AppliedBoth => TrailingItalic::Applied,
        }
    }

    pub(crate) const fn set_trailing_applied(&mut self) {
        *self = Self::from_parts(TrailingItalic::Applied, self.phantom_edge());
    }

    pub(crate) const fn phantom_edge(self) -> PhantomEdge {
        match self {
            Self::Pending | Self::Applied => PhantomEdge::None,
            Self::PendingInside | Self::AppliedInside => PhantomEdge::Inside,
            Self::PendingEnter | Self::AppliedEnter => PhantomEdge::Enter,
            Self::PendingExit | Self::AppliedExit => PhantomEdge::Exit,
            Self::PendingBoth | Self::AppliedBoth => PhantomEdge::Both,
        }
    }

    pub(crate) const fn set_phantom_edge(&mut self, edge: PhantomEdge) {
        *self = Self::from_parts(self.trailing_italic(), edge);
    }

    const fn from_parts(italic: TrailingItalic, edge: PhantomEdge) -> Self {
        match (italic, edge) {
            (TrailingItalic::Pending, PhantomEdge::None) => Self::Pending,
            (TrailingItalic::Pending, PhantomEdge::Inside) => Self::PendingInside,
            (TrailingItalic::Pending, PhantomEdge::Enter) => Self::PendingEnter,
            (TrailingItalic::Pending, PhantomEdge::Exit) => Self::PendingExit,
            (TrailingItalic::Pending, PhantomEdge::Both) => Self::PendingBoth,
            (TrailingItalic::Applied, PhantomEdge::None) => Self::Applied,
            (TrailingItalic::Applied, PhantomEdge::Inside) => Self::AppliedInside,
            (TrailingItalic::Applied, PhantomEdge::Enter) => Self::AppliedEnter,
            (TrailingItalic::Applied, PhantomEdge::Exit) => Self::AppliedExit,
            (TrailingItalic::Applied, PhantomEdge::Both) => Self::AppliedBoth,
        }
    }
}

/// Whether a math glyph's trailing italic correction has already been applied to its advance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TrailingItalic {
    /// Not yet applied; cross-run and structure passes may apply it.
    #[default]
    Pending,
    /// Already applied by script layout; do not apply again.
    Applied,
}

/// Whether a glyph belongs to an `m:phant` element's content (and whether it starts or ends it).
/// Empty-slot placeholders (`spacing.rs`) stay [`Self::None`], so only real `m:phant` glyphs are
/// stepped when unshown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PhantomEdge {
    #[default]
    None,
    /// Interior glyph inside an `m:phant` (neither first nor last).
    Inside,
    /// First glyph inside an `m:phant`: snaps directly to `snap(x + shift)` on entry.
    Enter,
    /// Last glyph inside an `m:phant`: clamps forward after stepping its italic correction on exit.
    Exit,
    /// Single-glyph `m:phant`: both enters and exits a phantom boundary.
    Both,
}

impl PhantomEdge {
    pub(crate) const fn in_phantom(self) -> bool {
        matches!(self, Self::Inside | Self::Enter | Self::Exit | Self::Both)
    }

    pub(crate) const fn is_enter(self) -> bool {
        matches!(self, Self::Enter | Self::Both)
    }

    pub(crate) const fn is_exit(self) -> bool {
        matches!(self, Self::Exit | Self::Both)
    }

    pub(crate) const fn with_inside(self) -> Self {
        match self {
            Self::None => Self::Inside,
            other => other,
        }
    }

    pub(crate) const fn with_enter(self) -> Self {
        match self {
            Self::Exit | Self::Both => Self::Both,
            Self::None | Self::Inside | Self::Enter => Self::Enter,
        }
    }

    pub(crate) const fn with_exit(self) -> Self {
        match self {
            Self::Enter | Self::Both => Self::Both,
            Self::None | Self::Inside | Self::Exit => Self::Exit,
        }
    }
}

/// The mirrored glyph that a bracket takes in place of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MirroredGlyph {
    /// The glyph ID of the mirrored bracket in the bracket's face.
    pub id: u32,
    /// The character that the target writes for it (`MirroredBracketText`).
    pub ch: char,
}

/// State of a punctuation glyph's compressible blank half after East Asian punctuation kerning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PunctuationHalf {
    /// The glyph keeps its full unkerned advance and any compressible blank half it carries.
    #[default]
    Open,
    /// Kerning with the following opening bracket took `Length` from this glyph's advance, while
    /// this glyph's own blank half remains open (full em is `advance + Length`).
    OpenShortened(Length),
    /// Punctuation kerning already removed this glyph's blank half without shortening this glyph's
    /// own advance (for example, the second opening bracket in a pair of opening brackets).
    Closed,
    /// Punctuation kerning already removed this glyph's blank half and shortened its advance by
    /// `taken` (for example, the closing mark before an opening bracket). `reopen` records whether
    /// this glyph's own blank half was open before that pair so un-kerning at a line break restores
    /// [`Self::Open`] vs [`Self::Closed`].
    ClosedShortened { taken: Length, reopen: bool },
    /// The glyph carries no blank half: a stop ([`crate::lines::stop_mark`]) of a run whose
    /// East Asian language is not East Asian, which names no script to say where the stop's
    /// blank part lies.
    Absent,
}

impl PunctuationHalf {
    /// Whether this glyph still carries a blank half for punctuation compression: one that it
    /// has and that kerning has not closed.
    #[must_use]
    pub const fn is_open(self) -> bool {
        !matches!(
            self,
            Self::Closed | Self::ClosedShortened { .. } | Self::Absent
        )
    }

    /// Whether East Asian punctuation kerning shortened this glyph's advance by half an em.
    #[must_use]
    pub const fn is_shortened(self) -> bool {
        matches!(self, Self::OpenShortened(_) | Self::ClosedShortened { .. })
    }

    /// The kerning reduction to restore when this glyph ends a line. When `restore_closed` is
    /// `false` (pre-mode-15 `compressPunctuation`), [`Self::ClosedShortened`] keeps its half-em
    /// reduction while [`Self::OpenShortened`] still restores its advance.
    #[must_use]
    pub const fn taken_at_line_end(self, restore_closed: bool) -> Length {
        match self {
            Self::OpenShortened(taken) => taken,
            Self::ClosedShortened { taken, .. } if restore_closed => taken,
            _ => Length::ZERO,
        }
    }

    /// The state this glyph returns to when a line break separates it from the following mark it
    /// was kerned against.
    #[must_use]
    pub const fn unshorten_at_line_end(self, restore_closed: bool) -> Self {
        match self {
            Self::OpenShortened(_) => Self::Open,
            Self::ClosedShortened { reopen: true, .. } if restore_closed => Self::Open,
            Self::ClosedShortened { reopen: false, .. } if restore_closed => Self::Closed,
            other => other,
        }
    }

    /// Scales any recorded kerning reduction by `f` when horizontal character scaling (`w:w`)
    /// scales the glyph's advance and `auto_space`.
    pub fn scale_taken(&mut self, f: impl FnOnce(Length) -> Length) {
        if let Self::OpenShortened(taken) | Self::ClosedShortened { taken, .. } = self {
            *taken = f(*taken);
        }
    }

    /// Records the half of a character-grid pitch (`w:charSpace`) withheld when a shortened mark
    /// takes half of the grid pitch instead of the full pitch, keeping [`Self::full_em`] equal to
    /// the full gridded cell.
    pub fn add_grid_pitch(&mut self, pitch: Length) {
        if let Self::OpenShortened(taken) | Self::ClosedShortened { taken, .. } = self {
            *taken += pitch - pitch.div_toward_zero(2);
        }
    }

    /// The glyph's full-width em before any half-em taken by kerning a following mark.
    #[must_use]
    pub fn full_em(self, advance: Length) -> Length {
        match self {
            Self::OpenShortened(taken) | Self::ClosedShortened { taken, .. } => advance + taken,
            Self::Open | Self::Closed | Self::Absent => advance,
        }
    }
}

/// Where a glyph's character lies in its paragraph's text, in UTF-16 code units. Word cuts the
/// text into pieces of [`crate::mode::ModeRules::text_piece_length`] characters, which it
/// counts from the start of each run
/// and from the first character of the paragraph on each page, and the PDF writer starts a
/// text object at each piece.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextPlace {
    /// From the start of its run.
    pub in_run: u32,
    /// From the start of its font-side span within the run (resets on font-side changes under
    /// `FontSideChange::StartsObject`, without moving 512-character chunk boundaries).
    pub in_side: u32,
    /// From the start of its paragraph.
    pub in_paragraph: u32,
    /// Whether the character starts a run that starts a text buffer. Only the trace of the test
    /// tools reads it.
    pub starts_buffer: bool,
    /// The index of its run among the runs of its paragraph, from 0; none for a glyph of a list
    /// label. Only the text map reads it, to find where a hyperlink's text and a bookmark lie.
    pub run: Option<u32>,
    /// The language that its run gives the character, in the layout's language table: the
    /// run's language for the kind of the character (Latin, East Asian or complex script), or
    /// the region's language where the run names none; none for a glyph that no run's text
    /// gives.
    pub language: Option<LanguageId>,
}

impl TextPlace {
    /// Whether the character starts a piece of `length` characters, when the paragraph's part
    /// on the page starts at `page_from` and its part in the current column or below a drop cap
    /// on the same page starts at `part_from`.
    ///
    /// Word keeps 512-character chunk boundaries (`OLD_MODE_TEXT_PIECE_LENGTH`) counted from
    /// the start of the run or from `page_from`, and restarts `length`-character piece counting
    /// at each 512-character boundary as well as at `part_from` and at font-side transitions
    /// (`in_side`) within a chunk.
    #[must_use]
    pub fn starts_piece(self, (page_from, part_from): (u32, u32), length: usize) -> bool {
        let on_page = self.in_run.min(self.in_paragraph.saturating_sub(page_from));
        let Ok(on_page) = usize::try_from(on_page) else {
            return false;
        };
        if on_page == 0 {
            return false;
        }
        let in_chunk = on_page % crate::params::OLD_MODE_TEXT_PIECE_LENGTH.max(1);
        if in_chunk == 0 {
            return true;
        }
        let in_local = self
            .in_side
            .min(self.in_paragraph.saturating_sub(part_from));
        let Ok(in_local) = usize::try_from(in_local) else {
            return false;
        };
        let count = in_chunk.min(in_local);
        count > 0 && count % length.max(1) == 0
    }
}

#[cfg(test)]
impl Face {
    /// Constructs a minimal [`Face`] with `size` and `units_per_em = 1_000` for unit tests.
    pub(crate) fn for_tests(size: Length) -> Self {
        Self {
            font: FontId::from_index(0),
            metrics: FaceMetrics {
                units_per_em: 1_000,
                ..FaceMetrics::default()
            },
            size,
            line_size: size,
            single_line: SingleLine::of(crate::quirks::LineHeight::TakesHheaLine),
            color: Rgb::BLACK,
            lines: RunLines::default(),
            background: None,
            background_pattern: None,
            background_source: BackgroundSource::Shading,
            rise: Length::ZERO,
            raised: Length::ZERO,
            ruby_guide: RubyGuide::None,
            math: MathFace::default(),
            outline: None,
            outline_path_fill: None,
            bold_drawing: BoldDrawing::Line,
            text_fill: DrawnTextFill::Solid,
            effect: false,
            shadow_room: ShadowRoom::default(),
            shadow: None,
            glow: None,
            reflection: None,
            relief: None,
            kerned: false,
            east_asian_script: None,
            ligatures: false,
            scale: None,
            border: RunBorder::None,
            border_room: Length::ZERO,
            border_spec: None,
            emphasis: None,
            balance_width: BalanceWidth::AverageWidth,
            corner_bracket: None,
            balance_bold_upm: None,
            math_symbol: None,
            color_emoji: ColorEmojiMode::Color,
            standing: Standing::default(),
        }
    }
}
