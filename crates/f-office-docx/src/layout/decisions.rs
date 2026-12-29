//! The layout's target decisions. Each function takes the parts of one question of the layout
//! and the resolved quirks, and gives the whole answer, so that the rest of the layout reads no
//! quirk.

use f_office_drawingml::color::on_white;
use f_office_drawingml::shape::CompoundLine;
use f_office_drawingml::theme::ShapeTheme;
use f_office_fonts::FontId;
use f_office_paint::{Group, GroupPlaces, Item, Opacity, Point, Rgb};
use f_office_units::{Edges, Length, div_round};

use std::borrow::Cow;
use std::cmp::Reverse;
use std::ops::Range;

use crate::Fonts;
use crate::body::{BarSide, Content, RubyAlign, Run};
use crate::chart::{Columns, LineJoin, PlotRule, SliceOutline};
use crate::dates::{DateTime, PROPERTY_DATE_PICTURE};
use crate::grid::{Device, LineRounding, Rounding, in_fixed_points};
use crate::lines::{
    CompoundSymbols, EndSpaceFit, JoinedSpaces, LeadingBreaks, LineBreaking, LineStartMark,
    LoneMarkStart, OpeningWithoutHalf, Piece, SplitStart, UnhungMarkLead, UnhungMarkWord,
    VinculumOf,
};
use crate::mode::ModeRules;
use crate::params;
use crate::props::{
    Align, Anchor, Border, DashStyle, HtmlAutoSpacing, Kashidas, LineSpacing, ParaProps, RunProps,
    XAlign,
};
use crate::quirks::AutoSpaceShrink;
use crate::quirks::BarStructureDots;
use crate::quirks::CellTableAnchors;
use crate::quirks::CellUpwardWraps;
use crate::quirks::ClosingDashStart;
use crate::quirks::ContextAfterTable;
use crate::quirks::EmDashCompound;
use crate::quirks::EndnoteSeparatorKeep;
use crate::quirks::EquationEndItalic;
use crate::quirks::GridBand;
use crate::quirks::GridMultipleLine;
use crate::quirks::GridSingleLine;
use crate::quirks::GridStepsTop;
use crate::quirks::LetterJoins;
use crate::quirks::LoneMarkHang;
use crate::quirks::MarkupPaper;
use crate::quirks::NestedPartFoot;
use crate::quirks::NestedPartTop;
use crate::quirks::PropertyDateZone;
use crate::quirks::RadicalBarStructures;
use crate::quirks::RunLineSpan;
use crate::quirks::SmallGapBorders;
use crate::quirks::StartMarkShare;
use crate::quirks::StoryMarginArea;
use crate::quirks::TopLinePunct;
use crate::quirks::UnhungMarkCompound;
use crate::quirks::UnhungMarkReach;
use crate::quirks::{BalloonShape, BalloonSteps, CommentBracket, CommentLabel, FormatBalloons};
use crate::text_map::{BreakText, BreakTexts, LinkPlaces, TextRules};

use super::line::height::{StepsBand, WholeDots};
use super::line::shift::StartShare;
use super::output::BodyArea;
use crate::quirks::AlignedCheckBoxEnd;
use crate::quirks::AlignedDrawingPicture;
use crate::quirks::AlignedObjectEnd;
use crate::quirks::CellBoxLines;
use crate::quirks::CellClipStart;
use crate::quirks::ChartAreaLine;
use crate::quirks::CheckBoxCross;
use crate::quirks::CheckBoxHeight;
use crate::quirks::CheckBoxStrokes;
use crate::quirks::CheckBoxTop;
use crate::quirks::DepthShades;
use crate::quirks::EastAsianDefaultUse;
use crate::quirks::FixedTableColumns;
use crate::quirks::GapTableWidths;
use crate::quirks::ImpliedPercentWhole;
use crate::quirks::ImpliedTableWidth;
use crate::quirks::ImpliedWidthSpacing;
use crate::quirks::InlineChartClip;
use crate::quirks::InlinePictureClip;
use crate::quirks::InlineTableWraps;
use crate::quirks::LeftLineRoom;
use crate::quirks::LinkBoxes;
use crate::quirks::MarkShrinkBefore15;
use crate::quirks::MarkShrinkSwitch;
use crate::quirks::NarrowBaseText;
use crate::quirks::NarrowedPercentTwips;
use crate::quirks::NestedCellFill;
use crate::quirks::NestedPercentWidth;
use crate::quirks::OpeningHalfAfterTab;
use crate::quirks::OutsideCellDrawings;
use crate::quirks::OverfullLineSide;
use crate::quirks::PercentCellRounding;
use crate::quirks::PercentRest;
use crate::quirks::PlainRowClosing;
use crate::quirks::RightToLeftCheckBoxPlace;
use crate::quirks::RightToLeftTableLineDots;
use crate::quirks::SpacedBoxPieces;
use crate::quirks::SpacedBoxSides;
use crate::quirks::SpacedOutlineOrder;
use crate::quirks::SpacedOutlinePieces;
use crate::quirks::TurnedWrapBox;
use crate::quirks::TwipsAskRows;
use crate::quirks::VmlObjectSteps;
use crate::quirks::WidenedPercentTwips;
use crate::quirks::{
    AlignedEffectTop, AlignedTextPastEnd, AreaShare, BandHeight, BetweenBorders, BlockedLines,
    BorderSides, BottomBorderSpaceAfter, BoxCorners, BoxLastLine, BoxOutlineLeft, BoxTextTop,
    CellLineConflicts, ColumnBalanceBefore15, ColumnSeparator, ColumnTopSpace, ColumnWidths,
    ContinuousSectionEnd, DeletedTableTop, FittedBoxHeight, FootBorderRoom, FrameFittedWidth,
    FrameLastBox, FrameLastLine, FrameLeft, FrameTop, FrameTwips, FromLine, HeaderTwips,
    HiddenHeaderFooterEnd, HiddenMarkBorders, KashidaJustification, LastPageBalance,
    LeadingBreakBorders, LeadingBreakSpace, LineWrapBand, LonePageBreakBorders, LowMultipleFoot,
    MovedBoxTop, MultipleBottomBorder, MultipleTopBorder, PageBreakBeforeSpace, PageBreakEnd,
    PolygonPlace, PolygonWrap, RestartSide, RightToLeftEdge, RightToLeftEndSpace,
    RightToLeftSectionColumns, SeenKashidas, SeparatorSpaceAfter, ShareSize, SmartArtLowSpacing,
    SpaceAfterFill, StepEnd, StyleRefNoBreakSpace, StyleRefTrailingSpaces, TabPastEndBefore15,
    TableJoints, TableJunctionSquares, TextBoxClip, TextBoxColumns, TextEquationBreaks,
    TurnedAcrossDots, UnsetCellMargins, UprightAcross, UprightAlong, UprightForms, VmlAlignedBox,
    VmlBoxOutline, WidowForecast, WordPerfectJustification, WrapEdgeMove,
};
use crate::quirks::{
    AlignedPageLines, AlignedTabOverrun, AlignmentWithNotes, AutomaticHyphenation, BookmarkText,
    BorderDashes, CantSplitPageRows, CarriedMergeMove, CellBreak, CellClip, CellDrawingBounds,
    CellEndListSpace, CellFillRows, CellFillSides, CellFrames, CellLineFills, CellPaintOrder,
    CellTextRoom, CellTopBand, CenteredLine, CenteredMultiple, ChartAxisOrder, ChartAxisRoom,
    ChartDataLabels, ChartDisplayUnits, ChartLabelWrap, ChartLineClip, ChartShadows,
    ChartSliceOutline, ChartUnitLabel, CheckBoxSide, ColumnEdgeHalves, ColumnStretchShares,
    CommentFill, ComputedFieldDecorations, ComputedFieldFormat, ControlObjects, DashedTableJoints,
    EastAsianUnderline, EastAsianUnderlineForm, EdgeShares, EmfFrameSpan, ExactPageRowTop,
    ExactRowMargin, FaceRoomSpacing, FirstLineLeastWidth, FitRoomPlace, FixedAutoSpacing,
    FloatingBreakTop, FloatingOffsetCodes, FloatingOffsetText, FloatingTableBreaks,
    FloatingTableLeft, FloatingTableOverlap, FloatingTableTop, FloatingTableUpward,
    FloatingTableWrap, FrameOffsetCodes, GrownDelimiters, HalfLineText, HeaderFooterBreak,
    HorizontalRuleRoom, HyperlinkObjects, IndentLineRoom, InlineShapeBaseline, JoinedUnderline,
    LabelAloneRise, LaterPartWidows, LeaderEnds, LeaderSteps, LeadingPageBreak, LeftStopPastEnd,
    LineFitUnit, ListLabelDescent, LoweredPictureAscent, MarkFace, MathBarDots, MergedCellFill,
    MergedCellLines, MergedContentPages, MergedTopRoom, MetafileTopAscent, MixedRunNumbers,
    NestedRowMinimum, NoBreakSpaceShare, NonBreakingHyphenSpaces, NoteReferenceBreak, ObjectAscent,
    ObjectLineMultiple, OwnRowAlignment, OwnRowSpacing, PageBorderCorners, PageBorderDashes,
    PageBorderGaps, PageBorderSurround, PagePartJunctions, ParagraphBorderDashes,
    ParagraphPartFrames, PartTopBand, PatternFills, PercentSpanLeast, PictureLinePlace,
    PictureShadows, Quirks, RaisedRunSpacing, RemovedTextObjects, RowBelowHeaders, RowEndBorders,
    RowLineRoom, RowPageBreaks, ShapeShadows, SoftBreakLine, SpacedColumns, SpacedMergeBox,
    SpacedTableBreaks, SpanBoundsOrder, SpanLeastWidth, SpanShareRounding, SpanWidest,
    SpanWidestAllowance, SplitMergeAlign, SplitPartBelowHeaders, SplitPartFoot, SplitRowFills,
    StretchedSpaceShare, StyleRegionBorders, TallObjectAscent, TallObjectBaseline, ThaiDeviceSlots,
    TouchingTables, TranslucentPaint, TurnedLineRoom, TurnedPicture, UnderlineRoom, UnderlineSize,
    UnderlinedObjectRoom, UnnamedEastAsianBreaks, VmlObjectSize, VmlPictureRoom, VmlShapeTop,
    WmfForm, WmfShapeEdges, WrapEdgeDot, ZeroRevision,
};
use crate::quirks::{ChartBoxSteps, ChartManualPlotMoves, ChartPlaces};
use crate::quirks::{CombineLayout, HorizontalRuns};
use crate::quirks::{NestedEdgeHalves, NestedRightToLeftLineDots, SpacedLineOrigin};
use crate::reader::settings::PlotRules;
use crate::styles::{
    Justification, OutsidePageBorder, Settings, SoftBreakLines, UnnamedLeastWidth,
};
use crate::text::EastAsianDefault;

#[cfg(test)]
mod tests;

/// The parts of a table cell that place its text column.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct CellParts {
    /// The x of the grid line on the cell's left.
    pub(in crate::layout) left: Length,
    /// The x of the grid line on the cell's right.
    pub(in crate::layout) right: Length,
    /// The cell's left and right margins.
    pub(in crate::layout) margins: (Length, Length),
    /// Whether the cell, the table or its style sets the left margin, or the target gives a left
    /// margin that none of them sets its default.
    pub(in crate::layout) left_margin_set: bool,
    /// The widths of the lines drawn on the cell's left and right.
    pub(in crate::layout) lines: (Length, Length),
    /// The width of the cell's own left border before neighbor border collapse.
    pub(in crate::layout) own_left_line: Length,
    /// In a table with cell spacing, where the cell's own box lies.
    pub(in crate::layout) gaps: Option<CellGaps>,
    /// Whether the cell's text is upright, without a text direction.
    pub(in crate::layout) upright: bool,
    /// What the cell's upright text start loses to the half twip of the table's place.
    pub(in crate::layout) text_rest: Length,
    /// Whether the cell's table lays out in the edge-aligned mode, from mode 15.
    pub(in crate::layout) edge_aligned: bool,
}

/// In a table with cell spacing, the gaps from the grid lines on the left and the right of a
/// cell to the outer edges of its own box, and the table's cell spacing.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct CellGaps {
    pub(in crate::layout) left: Length,
    pub(in crate::layout) right: Length,
    pub(in crate::layout) spacing: Length,
}

/// The room of a cell's text: where its lines start, what lies between the cell's left edge and
/// that start, and how wide the lines are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct CellRoom {
    /// The x where the cell's lines start.
    pub(in crate::layout) left: Length,
    /// The part of the text edge inside the cell's edge that the device sums as a part of its
    /// own: the cell's left margin, or what stands for it; none in a row with cell spacing where
    /// the target takes the text edge as one length (`SpacedCellEdge::OneLength`).
    pub(in crate::layout) inner: Length,
    /// The width of the cell's lines.
    pub(in crate::layout) width: Length,
}

/// The room of a cell's text: between the grid lines, inside the cell margins. With cell
/// spacing, the edges of the cell are the middles of its box's lines, or as the quirk
/// `SpacedCellText` says. Without any left margin, the text starts after the left line, unless
/// the target gives an unset side margin its default (`UnsetCellMargins::DefaultSides`). Under
/// `CellTextRoom::CombinedBorderMinimum`, a collapsed cell whose left margin is set has separate
/// border minima for its left start and its line width, and a margin less than half the left
/// line leaves the text half the line right of the exact grid line; before the edge-aligned mode,
/// upright text takes that half rounded down to a whole twip under `HalfLineText::DownToTwip`.
/// Only upright text starts from the table's place on a whole twip; turned text keeps the exact
/// place, and so does the text that starts half the left line right of it. In a row with cell
/// spacing, the margin is a part of the text edge's sum of its own, or under
/// `SpacedCellEdge::OneLength` a share of the one length of the text edge.
pub(in crate::layout) fn cell_text_room(quirks: &Quirks, cell: &CellParts) -> CellRoom {
    let (left_margin, right_margin) = cell.margins;
    let (left_line, right_line) = cell.lines;
    let (left, right, gap) = match cell.gaps {
        Some(gaps) => {
            // quirk: SpacedCellText::InsideLines (src/quirks.rs)
            let (left_room, total_lines) = quirks.spaced_cell_text.side_rooms(
                (left_line, right_line),
                left_margin,
                gaps.spacing,
            );
            (
                cell.left + gaps.left + left_room,
                cell.right - gaps.right - (total_lines - left_room),
                left_margin,
            )
        }
        None if cell.left_margin_set => (cell.left, cell.right, left_margin),
        None => (cell.left, cell.right, left_line),
    };
    let minimum = cell.gaps.is_none()
        && cell.left_margin_set
        && quirks.cell_text_room == CellTextRoom::CombinedBorderMinimum;
    let half_left = cell.own_left_line.div_toward_zero(2);
    let half_room = match quirks.half_line_text {
        // quirk: HalfLineText::DownToTwip (src/quirks.rs)
        HalfLineText::DownToTwip if cell.upright && !cell.edge_aligned => {
            half_left.toward_zero_whole(Length::UNITS_PER_TWIP)
        }
        HalfLineText::Exact | HalfLineText::DownToTwip => half_left,
    };
    let gap = if minimum { gap.max(half_room) } else { gap };
    let on_half_line = minimum && left_margin < half_left;
    let width = if minimum {
        let margins = left_margin + right_margin;
        let lines = Length::from_units(i64::midpoint(left_line.units(), right_line.units()));
        right - left - margins.max(lines)
    } else {
        right - right_margin - left - gap
    };
    let inner = gap;
    let rest = if cell.upright && !on_half_line {
        cell.text_rest
    } else {
        Length::ZERO
    };
    CellRoom {
        left: left + inner + rest,
        // quirk: SpacedCellEdge::OneLength (src/quirks.rs)
        inner: quirks.spaced_cell_edge.own_part(cell.gaps.is_some(), inner),
        width,
    }
}

/// How the paragraphs of a document with the settings `settings` read automatic spacing on a
/// target with the quirks `quirks`: as fixed values where the settings ask for them and the
/// target follows the compatibility option, else as HTML user agents space paragraphs.
pub(in crate::layout) fn html_auto_spacing(
    settings: &crate::styles::Settings,
    quirks: &Quirks,
) -> HtmlAutoSpacing {
    // quirk: FixedAutoSpacing::OptionFollowed (src/quirks.rs)
    if settings.html_auto_spacing == HtmlAutoSpacing::Fixed
        && quirks.fixed_auto_spacing == FixedAutoSpacing::OptionFollowed
    {
        HtmlAutoSpacing::Fixed
    } else {
        HtmlAutoSpacing::Html
    }
}

/// Puts a framed paragraph of a table cell (`in_cell`), with the resolved properties `props`,
/// in the cell's flow on a target whose table cells hold no frames (`CellFrames::InFlow`).
pub(in crate::layout) fn cell_frame(quirks: &Quirks, in_cell: bool, props: &mut ParaProps) {
    // quirk: CellFrames::InFlow (src/quirks.rs)
    if in_cell && quirks.cell_frames == CellFrames::InFlow {
        props.plain_cell_frame();
    }
}

/// Which face a paragraph mark or manual line break takes under [`mark_face`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum MarkFaceKind {
    /// The ASCII font at `w:sz`.
    Ascii,
    /// The ASCII font at `w:szCs` (or the default size when `w:szCs` is absent), for a mark or
    /// manual line break in a right-to-left (`w:bidi`) paragraph without `w:rtl` or `w:cs`.
    ComplexSize,
    /// The complex script font at `w:szCs`, for properties with `w:rtl` or `w:cs`.
    Complex,
}

/// The face of a paragraph mark or manual line break whose properties use complex formatting
/// (`complex_formatting`) or lie in a right-to-left (`w:bidi`) paragraph (`bidi`), passed to
/// `face` as a [`MarkFaceKind`]: under `MarkFace::ComplexFormatting`, the complex script face when
/// `w:rtl` or `w:cs` is set, the ASCII font at `w:szCs` when `w:bidi` is set without `w:rtl` or
/// `w:cs`, and the ASCII face otherwise; always the ASCII face under `MarkFace::Ascii`.
pub(in crate::layout) fn mark_face<T>(
    quirks: &Quirks,
    complex_formatting: bool,
    bidi: bool,
    face: impl FnOnce(MarkFaceKind) -> T,
) -> T {
    // quirk: MarkFace::ComplexFormatting (src/quirks.rs)
    let enabled = quirks.mark_face == MarkFace::ComplexFormatting;
    let kind = match (enabled && complex_formatting, enabled && bidi) {
        (true, _) => MarkFaceKind::Complex,
        (false, true) => MarkFaceKind::ComplexSize,
        (false, false) => MarkFaceKind::Ascii,
    };
    face(kind)
}

/// Whether the content `content` between joined texts starts a text object of the writer at
/// the text after it, which is still measured with the text before it: a field mark always,
/// and the edge of a hyperlink, of a content control or of removed text on a target whose
/// writer starts a text object there.
pub(in crate::layout) fn starts_text_object(quirks: &Quirks, content: &Content) -> bool {
    match content {
        Content::FieldMark => true,
        // quirk: HyperlinkObjects (src/quirks.rs)
        Content::HyperlinkEdge => quirks.hyperlink_objects == HyperlinkObjects::StartsObject,
        // quirk: ControlObjects (src/quirks.rs)
        Content::ControlEdge => quirks.control_objects == ControlObjects::StartsObject,
        // quirk: RemovedTextObjects (src/quirks.rs)
        Content::RemovedEdge => quirks.removed_text_objects == RemovedTextObjects::StartsObject,
        _ => false,
    }
}

/// Whether a content `content` that is not text ends the text that waits for the next run:
/// every content but a bookmark's start on a target that measures the text on both sides of it
/// as one (`BookmarkText::Joins`).
pub(in crate::layout) fn ends_text(quirks: &Quirks, content: &Content) -> bool {
    // quirk: BookmarkText (src/quirks.rs)
    !(matches!(content, Content::Bookmark(_)) && quirks.bookmark_text == BookmarkText::Joins)
}

/// Whether a delimiter of an equation that grows around content that is not line high draws
/// the glyph variants that reach the content (`GrownDelimiters::Variant`); on the other targets
/// it draws its base glyphs, and the marks around it place nothing.
pub(in crate::layout) fn grows_delimiters(quirks: &Quirks) -> bool {
    // quirk: GrownDelimiters::Variant (src/quirks.rs)
    quirks.grown_delimiters == GrownDelimiters::Variant
}

/// The rules of the automatic hyphenation of a paragraph, which `rules` gives, on a target
/// that hyphenates a language; `None` where it hyphenates none (`AutomaticHyphenation::Off`).
pub(in crate::layout) fn hyphenation<T>(
    quirks: &Quirks,
    rules: impl FnOnce() -> Option<T>,
) -> Option<T> {
    // quirk: AutomaticHyphenation::Off (src/quirks.rs)
    match quirks.automatic_hyphenation {
        AutomaticHyphenation::Off => None,
        AutomaticHyphenation::EnglishFrenchSpanish => rules(),
    }
}

/// The language by which the target hyphenates the words of a run of the language tag `tag`,
/// or `None` where it hyphenates no word of that language.
pub(in crate::layout) fn hyphenation_language(
    quirks: &Quirks,
    proofing_languages: Option<&[f_office_hyphenate::Language]>,
    tag: &str,
) -> Option<f_office_hyphenate::Language> {
    // quirk: AutomaticHyphenation::EnglishFrenchSpanish (src/quirks.rs)
    quirks
        .automatic_hyphenation
        .language_with_proofing(proofing_languages, tag)
}

/// How the writer reads the revision IDs of runs, when it compares those of a run with those
/// of the run before ([`Self::read`]).
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct RevisionReading(ZeroRevision);

impl RevisionReading {
    /// The reading of the IDs as they are written, for text that no other text joins.
    pub(in crate::layout) const AS_WRITTEN: Self = Self(ZeroRevision::AnId);

    /// The target's reading.
    pub(in crate::layout) const fn of(quirks: &Quirks) -> Self {
        Self(quirks.zero_revision)
    }

    /// The reading of a variant of the quirk, for tests.
    #[cfg(test)]
    pub(in crate::layout) const fn with(zero: ZeroRevision) -> Self {
        Self(zero)
    }

    /// The revision IDs of a run, the session that added it, the one that last formatted it, the
    /// one that deleted it, and the accepted insertion that held it, as the writer reads them:
    /// with an ID of zero as an ID, or as none (`ZeroRevision::NoId`).
    pub(in crate::layout) fn read(self, revisions: [Option<u32>; 4]) -> [Option<u32>; 4] {
        // quirk: ZeroRevision (src/quirks.rs)
        self.0.read(revisions)
    }
}

/// The share of a turned cell's font size by which the target grows each of the cell's lines,
/// `part` over `whole` (`TurnedLineRoom::SizeShare` and `GrownEastAsianRoom`). `None` where its
/// lines keep their size.
pub(in crate::layout) fn turned_line_room(quirks: &Quirks) -> Option<(i64, i64)> {
    match quirks.turned_line_room {
        TurnedLineRoom::Upright => None,
        // quirk: TurnedLineRoom::SizeShare (src/quirks.rs)
        TurnedLineRoom::SizeShare | TurnedLineRoom::GrownEastAsianRoom => {
            Some(params::TURNED_LINE_ROOM)
        }
    }
}

/// Whether a font made for East Asian text in a turned frame's line takes its East Asian room
/// of its own line grown by the share of [`turned_line_room`]
/// (`TurnedLineRoom::GrownEastAsianRoom`), or keeps the room of its upright line.
pub(in crate::layout) const fn grows_east_asian_room(quirks: &Quirks) -> bool {
    match quirks.turned_line_room {
        TurnedLineRoom::Upright | TurnedLineRoom::SizeShare => false,
        // quirk: TurnedLineRoom::GrownEastAsianRoom (src/quirks.rs)
        TurnedLineRoom::GrownEastAsianRoom => true,
    }
}

/// The faces of a line's list labels, which `labels` gives, that size the line's descent as
/// the faces of its text do on a target that counts them (`ListLabelDescent::Counted`). `None`
/// where a label's descent stays out of a line that holds text
/// (`ListLabelDescent::LeftOutOfLine`).
pub(in crate::layout) fn counted_labels<T>(
    quirks: &Quirks,
    labels: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.list_label_descent {
        // quirk: ListLabelDescent::LeftOutOfLine (src/quirks.rs)
        ListLabelDescent::LeftOutOfLine => None,
        ListLabelDescent::Counted => Some(labels()),
    }
}

/// The rise of a list label above the paragraph mark's ascent on a line that holds nothing
/// but the label, which `scaled` gives, on a target whose multiple spacing scales it with the
/// rest of the line (`LabelAloneRise::Scaled`). `None` where it comes on top of the line
/// unscaled (`LabelAloneRise::Unscaled`).
pub(in crate::layout) fn scaled_label_rise<T>(
    quirks: &Quirks,
    scaled: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.label_alone_rise {
        LabelAloneRise::Unscaled => None,
        // quirk: LabelAloneRise::Scaled (src/quirks.rs)
        LabelAloneRise::Scaled => Some(scaled()),
    }
}

/// The baseline below its line's top of a line whose tallest item is an inline picture of a
/// lowered run, which `whole_dots` gives, on a target where it lies whole dots below the dot of
/// the line's top (`LoweredPictureAscent::WholeDots`). `None` where the line keeps the exact one.
pub(in crate::layout) fn lowered_picture_ascent<T>(
    quirks: &Quirks,
    whole_dots: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.lowered_picture_ascent {
        LoweredPictureAscent::Exact => None,
        // quirk: LoweredPictureAscent::WholeDots (src/quirks.rs)
        LoweredPictureAscent::WholeDots => Some(whole_dots()),
    }
}

/// The ascent of a line of automatic spacing that the objects of its runs that are not raised
/// give, which `ascent` gives, on a target where such an object's part above the baseline can
/// become the line's ascent (`ObjectAscent::Ascent`). `None` where the line keeps its own.
pub(in crate::layout) fn object_ascent<T>(
    quirks: &Quirks,
    ascent: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.object_ascent {
        ObjectAscent::SingleLine => None,
        // quirk: ObjectAscent::Ascent (src/quirks.rs)
        ObjectAscent::Ascent => ascent(),
    }
}

/// Whether an underlined inline object alone on its line and taller than its font line keeps room
/// below the baseline for its underline (`UnderlinedObjectRoom::FontDescent`).
pub(in crate::layout) fn underlined_object_room(quirks: &Quirks) -> bool {
    match quirks.underlined_object_room {
        UnderlinedObjectRoom::None => false,
        // quirk: UnderlinedObjectRoom::FontDescent (src/quirks.rs)
        UnderlinedObjectRoom::FontDescent => true,
    }
}

/// Evaluates `value`, a horizontal rule's drawing on a line of its own, where the rule takes
/// its share of its room on a line of its own (`HorizontalRuleRoom::OwnLine`), and returns
/// `None` where it is the inline shape that its style writes (`HorizontalRuleRoom::AsWritten`).
pub(in crate::layout) fn rule_on_own_line<T>(
    quirks: &Quirks,
    value: impl FnOnce() -> T,
) -> Option<T> {
    // quirk: HorizontalRuleRoom::OwnLine (src/quirks.rs)
    matches!(quirks.horizontal_rule_room, HorizontalRuleRoom::OwnLine).then(value)
}

/// Evaluates `value` where the quirk sizes inline object lines and their multiple spacing by
/// the objects' runs (`ObjectLineMultiple::ObjectRun`), and returns `None` where the paragraph
/// mark sizes the line (`ObjectLineMultiple::Mark`).
pub(in crate::layout) fn object_line_multiple<T>(
    quirks: &Quirks,
    value: impl FnOnce() -> Option<T>,
) -> Option<T> {
    // quirk: ObjectLineMultiple::ObjectRun (src/quirks.rs)
    matches!(quirks.object_line_multiple, ObjectLineMultiple::ObjectRun)
        .then(value)
        .flatten()
}

/// The face room `room` of a line of automatic multiple spacing above single spacing, which
/// comes on top of the line unscaled on a target that spaces it once
/// (`FaceRoomSpacing::Once`). `None` where the spacing scales it.
pub(in crate::layout) fn face_room_once<T>(quirks: &Quirks, room: T) -> Option<T> {
    match quirks.face_room_spacing {
        FaceRoomSpacing::Scaled => None,
        // quirk: FaceRoomSpacing::Once (src/quirks.rs)
        FaceRoomSpacing::Once => Some(room),
    }
}

/// The shift room `room` of the raised and lowered runs of a line of automatic multiple spacing
/// above single spacing, which comes on top of the line unscaled on a target that spaces it
/// once (`RaisedRunSpacing::Once`). `None` where the spacing scales it.
pub(in crate::layout) fn raised_room_once<T>(quirks: &Quirks, room: T) -> Option<T> {
    match quirks.raised_run_spacing {
        RaisedRunSpacing::Scaled => None,
        // quirk: RaisedRunSpacing::Once (src/quirks.rs)
        RaisedRunSpacing::Once => Some(room),
    }
}

/// How a document under `compressPunctuation` shrinks punctuation marks and handles a trailing
/// mark's blank right part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum PunctuationShrink {
    /// Lines of every alignment shrink their marks and let a trailing mark's blank right part
    /// hang (before `TRAILING_PUNCTUATION_TRIM_MODE` under `MarkShrinkBefore15::EveryLine`).
    EveryLine,
    /// Only justified lines shrink, and a trailing mark's blank right part hangs (from
    /// `TRAILING_PUNCTUATION_TRIM_MODE`).
    JustifiedWithEndBlank,
    /// Only justified lines shrink, without hanging a trailing mark's blank right part (before
    /// `TRAILING_PUNCTUATION_TRIM_MODE` under `MarkShrinkBefore15::JustifiedLines`).
    JustifiedOnly,
}

/// How `quirks` and `rules` handle `compressPunctuation` mark shrinking and trailing blank parts.
pub(in crate::layout) fn punctuation_shrink(
    quirks: &Quirks,
    rules: ModeRules,
) -> PunctuationShrink {
    if !rules.trims_trailing_closing_punctuation() {
        return PunctuationShrink::JustifiedWithEndBlank;
    }
    // quirk: MarkShrinkBefore15::EveryLine (src/quirks.rs)
    match quirks.mark_shrink_before_15 {
        MarkShrinkBefore15::JustifiedLines => PunctuationShrink::JustifiedOnly,
        MarkShrinkBefore15::EveryLine => PunctuationShrink::EveryLine,
    }
}

/// Whether a line of every alignment shrinks its punctuation marks under `compressPunctuation`,
/// by at most half an em in all, in a document of the compatibility mode whose `rules` are given:
/// before mode 15 under `MarkShrinkBefore15::EveryLine`, and never from mode 15, where only a
/// justified line shrinks them.
pub(in crate::layout) fn shrinks_marks_of_every_line(quirks: &Quirks, rules: ModeRules) -> bool {
    punctuation_shrink(quirks, rules) == PunctuationShrink::EveryLine
}

/// What a mark that starts the text of a line, and that its script splits between its two sides,
/// counts when a line under compressed punctuation from mode 15 decides whether its marks shrink
/// so that it takes one more word, in a document of the compatibility mode whose `rules` are
/// given: as much as [`start_mark_share`] lets it give.
pub(in crate::layout) fn split_start(quirks: &Quirks, rules: ModeRules) -> SplitStart {
    if start_mark_share(quirks, rules) == StartShare::RightQuarter {
        SplitStart::RightQuarter
    } else {
        SplitStart::Whole
    }
}

/// Where an opening mark gives no blank half to a line with compressed punctuation, when the line
/// decides whether its marks shrink so that it takes one more word: where it starts the line,
/// and under `OpeningHalfAfterTab::LikeLineStart` also where it stands first after the line's
/// last tab.
pub(in crate::layout) fn opening_without_half(quirks: &Quirks) -> OpeningWithoutHalf {
    // quirk: OpeningHalfAfterTab::LikeLineStart (src/quirks.rs)
    match quirks.opening_half_after_tab {
        OpeningHalfAfterTab::Counts => OpeningWithoutHalf::LineStart,
        OpeningHalfAfterTab::LikeLineStart => OpeningWithoutHalf::LineOrTabStart,
    }
}

/// Which symbols of the East Asian side join the digits and other glyphs after them that are not
/// full-width cells into one word, when a line under compressed punctuation before mode 15 decides
/// whether it takes the symbol: every such symbol, or under `EmDashCompound::EndsWord` every one
/// but the em dash, after which such a line may end before digits.
pub(in crate::layout) fn compound_symbols(quirks: &Quirks) -> CompoundSymbols {
    // quirk: EmDashCompound::EndsWord (src/quirks.rs)
    match quirks.em_dash_compound {
        EmDashCompound::Joins => CompoundSymbols::All,
        EmDashCompound::EndsWord => CompoundSymbols::ExceptEmDash,
    }
}

/// Whether a mark that hangs in its script and is a symbol of the East Asian side that is not a
/// full-width cell, such as a closing curly quote, ends its word in a paragraph that hangs no mark,
/// such as one in a table cell, when a line under compressed punctuation before mode 15 decides
/// whether it takes the mark: under `UnhungMarkCompound::EndsWord` it does, as where the
/// paragraph hangs it, so that a line may end after it before an opening curly quote; otherwise it
/// joins the glyphs after it that are not full-width cells, as the other such symbols do.
pub(in crate::layout) fn unhung_mark_word(quirks: &Quirks) -> UnhungMarkWord {
    // quirk: UnhungMarkCompound::EndsWord (src/quirks.rs)
    match quirks.unhung_mark_compound {
        UnhungMarkCompound::Joins => UnhungMarkWord::Joins,
        UnhungMarkCompound::EndsWord => UnhungMarkWord::Ends,
    }
}

/// Where the line before a full-width mark that is a word of its own may end when the mark hangs
/// past the margin under compressed punctuation before mode 15: as far past the width as the
/// line's marks can shrink, or under `LoneMarkHang::WithinWidth` within the width, so that the
/// mark hangs only where it starts within the line.
pub(in crate::layout) fn lone_mark_start(quirks: &Quirks) -> LoneMarkStart {
    // quirk: LoneMarkHang::WithinWidth (src/quirks.rs)
    match quirks.lone_mark_hang {
        LoneMarkHang::AfterShrink => LoneMarkStart::AfterShrink,
        LoneMarkHang::WithinWidth => LoneMarkStart::WithinWidth,
    }
}

/// The lead of a full-width mark that would hang in its script, in a paragraph whose own
/// `w:overflowPunct` is `overflow_punct`, when the line decides how far past its width it takes
/// the mark under compressed punctuation before mode 15: none, as where the paragraph hangs it,
/// or, under `UnhungMarkReach::HalfBefore` where the paragraph turns hanging off, half its em, as
/// that of any full-width character. A paragraph that hangs no mark for another reason, such as
/// one in a table cell, keeps no lead.
pub(in crate::layout) fn unhung_mark_lead(quirks: &Quirks, overflow_punct: bool) -> UnhungMarkLead {
    // quirk: UnhungMarkReach::HalfBefore (src/quirks.rs)
    match quirks.unhung_mark_reach {
        UnhungMarkReach::HalfBefore if !overflow_punct => UnhungMarkLead::AsCharacter,
        UnhungMarkReach::WholeMark | UnhungMarkReach::HalfBefore => UnhungMarkLead::AsHanging,
    }
}

/// What an opening mark that starts a line does with its blank left half, in a paragraph whose
/// `w:topLinePunct` is `top_line_punct` and whose `w:bidi` is `right_to_left`, in a document
/// whose defaults declare `default` in their East Asian font slot: under
/// `TopLinePunct::HalfBefore`, a left-to-right paragraph that compresses the punctuation at the
/// start of its lines gives it up, so that the line starts half the mark's advance before its
/// place, when that slot names a font made for East Asian text, by a theme slot or by its name,
/// whether the document uses it or not; every other paragraph keeps it.
pub(in crate::layout) fn line_start_mark(
    quirks: &Quirks,
    top_line_punct: bool,
    right_to_left: bool,
    default: EastAsianDefault,
) -> LineStartMark {
    // quirk: TopLinePunct::HalfBefore (src/quirks.rs)
    match quirks.top_line_mark {
        TopLinePunct::HalfBefore
            if top_line_punct && !right_to_left && default != EastAsianDefault::None =>
        {
            LineStartMark::GivesHalf
        }
        TopLinePunct::Ignored | TopLinePunct::HalfBefore => LineStartMark::KeepsHalf,
    }
}

/// Whether justified lines spread their room over the gaps between ideographs and compress
/// their punctuation, as lines of East Asian text, under document defaults that declare
/// `default` in their East Asian font slot: a theme slot always does, a font made for East
/// Asian text named by its name does under `EastAsianDefaultUse::Always`, and under
/// `EastAsianDefaultUse::InDocument` only when the document uses it (`in_use`); defaults that
/// name no such font never do.
pub(in crate::layout) fn justifies_east_asian(
    quirks: &Quirks,
    default: EastAsianDefault,
    in_use: bool,
) -> bool {
    match default {
        EastAsianDefault::None => false,
        EastAsianDefault::ThemeSlot => true,
        EastAsianDefault::LiteralEastAsian | EastAsianDefault::LiteralNonEastAsianCharset => {
            // quirk: EastAsianDefaultUse::InDocument (src/quirks.rs)
            match quirks.east_asian_default_use {
                EastAsianDefaultUse::Always => true,
                EastAsianDefaultUse::InDocument => in_use,
            }
        }
    }
}

/// Whether the blank halves of a line's punctuation marks may shrink so that the line takes one
/// more word: under `w:characterSpacingControl` `compressPunctuation` with the compatibility
/// option `w:useFELayout` (`with_east_asian_layout`), or under the spacing control alone
/// (`spacing_control`), as `MarkShrinkSwitch` says.
pub(in crate::layout) fn shrinks_marks(
    quirks: &Quirks,
    with_east_asian_layout: crate::styles::Punctuation,
    spacing_control: crate::styles::Punctuation,
) -> bool {
    let switch = match quirks.mark_shrink_switch {
        MarkShrinkSwitch::WithEastAsianLayout => with_east_asian_layout,
        // quirk: MarkShrinkSwitch::SpacingControlAlone (src/quirks.rs)
        MarkShrinkSwitch::SpacingControlAlone => spacing_control,
    };
    switch == crate::styles::Punctuation::Compressed
}

/// Whether the automatic spaces between East Asian text and Latin letters or digits of a
/// justified line may shrink so that the line takes one more word, as far as they would under
/// `compressPunctuation`, where the line's punctuation marks keep their width, in a document of
/// the compatibility mode whose `rules` are given: never under `AutoSpaceShrink::WithMarks`,
/// and under `AutoSpaceShrink::AnySpacingControl` where only justified lines shrink their marks
/// ([`PunctuationShrink::JustifiedWithEndBlank`], from compatibility mode 15).
pub(in crate::layout) fn shrinks_auto_space_alone(quirks: &Quirks, rules: ModeRules) -> bool {
    match quirks.auto_space_shrink {
        AutoSpaceShrink::WithMarks => false,
        // quirk: AutoSpaceShrink::AnySpacingControl (src/quirks.rs)
        AutoSpaceShrink::AnySpacingControl => {
            punctuation_shrink(quirks, rules) == PunctuationShrink::JustifiedWithEndBlank
        }
    }
}

/// Whether the fills and lines of the runs of a line follow the steps of the line's glyphs, on
/// a line that holds text that reads from the right when `right_to_left`: under
/// `RunLineSpan::Steps`, on a line of text that reads from the left only, a run's fills and
/// lines run on to the place of the line's next glyph where another run follows, and they start
/// no earlier than the end of the line's lead; else they span the places and advances of the
/// run's glyphs.
pub(in crate::layout) fn run_marks_follow_steps(quirks: &Quirks, right_to_left: bool) -> bool {
    match quirks.run_line_span {
        RunLineSpan::Advances => false,
        // quirk: RunLineSpan::Steps (src/quirks.rs)
        RunLineSpan::Steps => !right_to_left,
    }
}

/// Where a compressed punctuation mark that is the first piece of its line, and whose script
/// gives up half of a mark's share on each side of it inside the line, gives up its share, in a
/// document of the compatibility mode whose `rules` are given: all of it after the mark, or under
/// `StartMarkShare::HalfBefore` before mode 15 half of it before the mark, past the line's start,
/// as inside the line, and from mode 15 the share of its right blank quarter alone after it.
pub(in crate::layout) fn start_mark_share(quirks: &Quirks, rules: ModeRules) -> StartShare {
    match quirks.start_mark_share {
        StartMarkShare::AllAfter => StartShare::AllAfter,
        // quirk: StartMarkShare::HalfBefore (src/quirks.rs)
        StartMarkShare::HalfBefore => {
            if punctuation_shrink(quirks, rules) == PunctuationShrink::JustifiedWithEndBlank {
                StartShare::RightQuarter
            } else {
                StartShare::HalfBefore
            }
        }
    }
}

/// What the target's line breaking does with tabs and footnote references, in a document of the
/// compatibility mode whose `rules` are given: the text after an aligned tab that would end past
/// its limit ends there (`AlignedTabOverrun::EndsAtAreaEnd`), a footnote reference's mark is
/// text of its word (`NoteReferenceBreak::AsText`), and a tab to a custom left stop past the
/// line's end goes to that end (`LeftStopPastEnd::ToLineEnd`) from the mode of Word 2013 only,
/// and to its stop in an older mode on every target. In an older mode, a line runs on past its
/// end after a tab to a stop past it, and a tab after text at a right or decimal stop keeps its
/// next stop past the end (`TabPastEndBefore15::RunsOn`). A paragraph that starts with page breaks
/// and holds text after them starts its first line after them (`LeadingPageBreak::AfterBreak`):
/// after the first of them from the mode of Word 2013, after all of them in an older mode.
pub(in crate::layout) fn line_breaking(
    quirks: &Quirks,
    rules: ModeRules,
    wrap_trail_spaces: crate::styles::CompatFlag,
) -> LineBreaking {
    let past_end_mode = rules.moves_tab_to_left_stop_past_end();
    LineBreaking {
        // quirk: AlignedTabOverrun::EndsAtAreaEnd (src/quirks.rs)
        ends_aligned_text: match quirks.aligned_tab_overrun {
            AlignedTabOverrun::RunsPast => false,
            AlignedTabOverrun::EndsAtAreaEnd => true,
        },
        // quirk: NoteReferenceBreak::AsText (src/quirks.rs)
        note_reference_in_word: match quirks.note_reference_break {
            NoteReferenceBreak::After => false,
            NoteReferenceBreak::AsText => true,
        },
        // quirk: LeftStopPastEnd::ToLineEnd (src/quirks.rs)
        left_stops_to_line_end: past_end_mode
            && match quirks.left_stop_past_end {
                LeftStopPastEnd::ToStop => false,
                LeftStopPastEnd::ToLineEnd => true,
            },
        // quirk: LeadingPageBreak::AfterBreak (src/quirks.rs)
        leading_breaks: match quirks.leading_page_break {
            LeadingPageBreak::OnBreakLine => LeadingBreaks::None,
            LeadingPageBreak::AfterBreak if rules.starts_after_first_leading_break() => {
                LeadingBreaks::First
            }
            LeadingPageBreak::AfterBreak => LeadingBreaks::All,
        },
        page_break_mark: crate::lines::PageBreakMark::Dropped,
        dash_break: crate::lines::DashBreak::All,
        overflow_object_spaces: overflow_object_spaces(past_end_mode),
        trail_spaces: trail_spaces(past_end_mode, wrap_trail_spaces),
        // quirk: TabPastEndBefore15::RunsOn (src/quirks.rs)
        past_end_tabs: match quirks.tab_past_end_before_15 {
            TabPastEndBefore15::RunsOn if !past_end_mode => crate::lines::PastEndTabs::RunOn,
            TabPastEndBefore15::RunsOn | TabPastEndBefore15::EndsAtStop => {
                crate::lines::PastEndTabs::EndAtStop
            }
        },
        past_end_text: past_end_text(quirks, past_end_mode),
        fit_width: fit_width(quirks),
        // A paragraph's frame gives its alignment (`Measurer::frame_with`).
        text_main_places: text_main_places(quirks, rules, false),
    }
}

/// Which places of the main rank end a line of text that an equation fills, when a later place
/// of the low rank fits too, in a paragraph whose lines are `justified` or not: where the place
/// leaves little room, by the size of the equation's text before the mode
/// `TEXT_EQUATION_LINE_ROOM_MODE`, and from it by the spaces that a justified line stretches or
/// by the column.
pub(in crate::layout) fn text_main_places(
    quirks: &Quirks,
    rules: ModeRules,
    justified: bool,
) -> crate::lines::TextMainPlaces {
    use crate::lines::TextMainPlaces;
    match quirks.text_equation_breaks {
        TextEquationBreaks::AnyRoom => TextMainPlaces::AnyRoom,
        // quirk: TextEquationBreaks::LittleRoom (src/quirks.rs)
        TextEquationBreaks::LittleRoom => {
            if !rules.measures_text_equation_room_by_line() {
                TextMainPlaces::EquationSize
            } else if justified {
                TextMainPlaces::SpaceWidths
            } else {
                TextMainPlaces::ColumnShare
            }
        }
    }
}

/// How a line's fit takes its width and its tabs' stops: lengths of whole twips at their nearest
/// whole parts of a point where the target's fit counts in those parts
/// (`LineFitUnit::Whole4096ths`), and as they are otherwise.
fn fit_width(quirks: &Quirks) -> crate::lines::FitWidth {
    match quirks.line_fit_unit {
        LineFitUnit::HalfEmus => crate::lines::FitWidth::Exact,
        // quirk: LineFitUnit::Whole4096ths (src/quirks.rs)
        LineFitUnit::Whole4096ths => crate::lines::FitWidth::NearestPart,
    }
}

/// Which characters make a run of white space beside them a joined space run, in a paragraph
/// where such runs `hold` (from `JOINED_SPACE_MODE`, or with East Asian line breaking): a
/// no-break space on every target, and a non-breaking hyphen too where the target's quirk says
/// so (`NonBreakingHyphenSpaces::Join`).
pub(in crate::layout) fn joined_spaces(quirks: &Quirks, hold: bool) -> JoinedSpaces {
    if !hold {
        return JoinedSpaces::None;
    }
    // quirk: NonBreakingHyphenSpaces::Join (src/quirks.rs)
    match quirks.non_breaking_hyphen_spaces {
        NonBreakingHyphenSpaces::Break => JoinedSpaces::NoBreakSpace,
        NonBreakingHyphenSpaces::Join => JoinedSpaces::NoBreakSpaceAndHyphen,
    }
}

/// What a line does with text at an aligned stop at or past its end that would end past it,
/// when a tab follows the text: from mode 15, the line breaks in the text where the target's
/// quirk says so.
fn past_end_text(quirks: &Quirks, past_end_mode: bool) -> crate::lines::PastEndText {
    // quirk: AlignedTextPastEnd::Breaks (src/quirks.rs)
    match quirks.aligned_text_past_end {
        AlignedTextPastEnd::Breaks if past_end_mode => crate::lines::PastEndText::Breaks,
        AlignedTextPastEnd::Breaks | AlignedTextPastEnd::StaysWhole => {
            crate::lines::PastEndText::StaysWhole
        }
    }
}

/// What a line does with the spaces after an object that overflows it: from the mode of Word 2013
/// (`past_end_mode`) they stay on the line, and in an older mode they wrap.
fn overflow_object_spaces(past_end_mode: bool) -> crate::lines::OverflowObjectSpaces {
    if past_end_mode {
        crate::lines::OverflowObjectSpaces::Keep
    } else {
        crate::lines::OverflowObjectSpaces::Wrap
    }
}

/// What a line does with its trailing spaces: they wrap in an older mode when the document's
/// compatibility flag `wrap_trail_spaces` is on, and hang past the line's end otherwise.
fn trail_spaces(
    past_end_mode: bool,
    wrap_trail_spaces: crate::styles::CompatFlag,
) -> crate::lines::TrailSpaces {
    if !past_end_mode && wrap_trail_spaces == crate::styles::CompatFlag::On {
        crate::lines::TrailSpaces::Wrap
    } else {
        crate::lines::TrailSpaces::Hang
    }
}

/// The letter joints that a justified line lengthens with tatweels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum KashidaJoints {
    /// One joint of each of its last words that can take a kashida.
    LastWords,
    /// Every joint after a seen, sheen, sad or dad first, then the joints before an alef or a
    /// heh that ends a joined group.
    SeensThenFinals,
}

/// The letter joints that a justified line of a paragraph with the kashidas `kashidas`
/// lengthens with tatweels, where the paragraph is aligned `lowKashida`: below
/// `KASHIDA_WORDS_MODE`, one of each of its last words where the target does so
/// (`KashidaJustification::LastWords`); from it, those after a seen, sheen, sad or dad where the
/// target does so, then those before an alef or a heh that ends a joined group
/// (`SeenKashidas::SeenAndFinalJoints`). `None` where the line widens its spaces only.
pub(in crate::layout) fn kashida_joints(
    quirks: &Quirks,
    settings: &Settings,
    kashidas: Option<Kashidas>,
) -> Option<KashidaJoints> {
    if kashidas != Some(Kashidas::Low) {
        return None;
    }
    if settings.mode_rules.lengthens_last_words() {
        return match quirks.kashida_justification {
            KashidaJustification::SpacesOnly => None,
            // quirk: KashidaJustification::LastWords (src/quirks.rs)
            KashidaJustification::LastWords => Some(KashidaJoints::LastWords),
        };
    }
    match quirks.seen_kashidas {
        SeenKashidas::SpacesOnly => None,
        // quirk: SeenKashidas::SeenAndFinalJoints (src/quirks.rs)
        SeenKashidas::SeenAndFinalJoints => Some(KashidaJoints::SeensThenFinals),
    }
}

/// The justification that the justified lines of a document take: that of `WordPerfect` where
/// the settings ask for it, the compatibility mode does not shrink the spaces of justified
/// lines, and the target follows the option (`WordPerfectJustification::ShrinksLine`); else
/// Word's own.
pub(in crate::layout) fn justification(quirks: &Quirks, settings: &Settings) -> Justification {
    // quirk: WordPerfectJustification::ShrinksLine (src/quirks.rs)
    let follows = match quirks.word_perfect_justification {
        WordPerfectJustification::Ignored => false,
        WordPerfectJustification::ShrinksLine => true,
    };
    if follows
        && settings.justification == Justification::WordPerfect
        && !settings.mode_rules.shrinks_justified_spaces()
    {
        Justification::WordPerfect
    } else {
        Justification::Word
    }
}

/// The piece that a page or column break of a header or footer outside table cells becomes: a
/// text-wrapping break of the face `face` of its run, where the target starts no page or column
/// at it (`HeaderFooterBreak::EndsLine`); `None` where it starts a page or column of the story,
/// as in the body.
pub(in crate::layout) fn header_footer_break(
    quirks: &Quirks,
    face: impl FnOnce() -> Option<crate::text::FaceIndex>,
) -> Option<Piece> {
    match quirks.header_footer_break {
        HeaderFooterBreak::Paginates => None,
        // quirk: HeaderFooterBreak::EndsLine (src/quirks.rs)
        HeaderFooterBreak::EndsLine => Some(Piece::LineBreak(face())),
    }
}

/// The baseline that an inline drawing that is not a picture stands on, of a line whose page
/// rounds its baseline to `rounded` for the text from the exact baseline `exact`: the exact one
/// where the target stands such a drawing there as it does a picture
/// (`InlineShapeBaseline::Exact`), else the rounded one.
pub(in crate::layout) fn inline_shape_baseline(
    quirks: &Quirks,
    rounded: Length,
    exact: Length,
) -> Length {
    match quirks.inline_shape_baseline {
        InlineShapeBaseline::Rounded => rounded,
        // quirk: InlineShapeBaseline::Exact (src/quirks.rs)
        InlineShapeBaseline::Exact => exact,
    }
}

/// The ascent and the descent of the box whose rules of single spacing place the text of a line
/// of single spacing whose height a taller inline object sets, which `parts` gives, on a target
/// where such a line takes those rules with the object's height as its ascent
/// (`TallObjectBaseline::SingleBox`). `None` where the line's exact baseline rounds once.
pub(in crate::layout) fn tall_object_box(
    quirks: &Quirks,
    parts: impl FnOnce() -> Option<(Length, Length)>,
) -> Option<(Length, Length)> {
    match quirks.tall_object_baseline {
        TallObjectBaseline::Rounded => None,
        // quirk: TallObjectBaseline::SingleBox (src/quirks.rs)
        TallObjectBaseline::SingleBox => parts(),
    }
}

/// How the page puts the text of a line beside an inline object of the height `height` taller
/// than its text, which the rules of a single line's box do not place, where `applies` says
/// that the line is such a line: whole dots below the rounded top of its box, from the object's
/// height in whole dots of its nearest whole part of `params::HEIGHT_PARTS_PER_POINT`, as the
/// target's `TallObjectAscent` says. `None` where the line's exact baseline rounds once
/// (`TallObjectAscent::Rounded`), the line is not such a line, or the dots do not fit in an
/// `i64`.
pub(in crate::layout) fn tall_object_ascent(
    quirks: &Quirks,
    device: &Device,
    height: Length,
    applies: impl FnOnce() -> bool,
) -> Option<WholeDots> {
    match quirks.tall_object_ascent {
        TallObjectAscent::Rounded => return None,
        // quirk: TallObjectAscent::HeldSpaces (src/quirks.rs)
        TallObjectAscent::HeldSpaces => {}
    }
    if !applies() {
        return None;
    }
    // The height in parts, as the fraction `exact / point`, to the nearest whole part, a half up.
    let exact = i128::from(height.units()) * i128::from(params::HEIGHT_PARTS_PER_POINT);
    let point = i128::from(Length::UNITS_PER_POINT);
    let parts = (exact * 2 + point).div_euclid(point * 2);
    let dots = device.dots(device.count_exact(
        parts * i128::from(Length::UNITS_PER_POINT),
        i128::from(params::HEIGHT_PARTS_PER_POINT),
    )?);
    Some(WholeDots::Held(dots))
}

/// The target's rules for the text of the text map: how it shows page and column breaks
/// ([`break_texts`]), and where the boxes of its links lie and its links go ([`link_places`]).
pub(crate) const fn text_rules(quirks: &Quirks) -> TextRules {
    TextRules {
        breaks: break_texts(quirks),
        links: link_places(quirks),
    }
}

/// Where the boxes of the links over a story's text reach up, what the box of a custom note mark
/// covers and where a link to a note or a bookmark goes: over the space before of a paragraph's
/// first line, over the mark's first character and to the corner of the target's box at whole
/// points, or of a box at the column's left for a bookmark at the start of a paragraph, with
/// the boxes' pad (`LinkBoxes::LayoutPlaces`); or on the line's box, over the whole mark and to
/// the start of the target's line.
const fn link_places(quirks: &Quirks) -> LinkPlaces {
    match quirks.link_boxes {
        LinkBoxes::GlyphEdges => LinkPlaces::LineStarts,
        // quirk: LinkBoxes::LayoutPlaces (src/quirks.rs)
        LinkBoxes::LayoutPlaces => LinkPlaces::TargetCorners {
            pad: params::LINK_BOX_PAD,
        },
    }
}

/// How far the box of a link annotation reaches past the layout places of the linked
/// characters on each side, before the first and after the end of their advances
/// (`LinkBoxes::LayoutPlaces`); none where it covers their drawn glyphs.
pub(in crate::layout) const fn link_box_pad(quirks: &Quirks) -> Option<Length> {
    match quirks.link_boxes {
        LinkBoxes::GlyphEdges => None,
        // quirk: LinkBoxes::LayoutPlaces (src/quirks.rs)
        LinkBoxes::LayoutPlaces => Some(params::LINK_BOX_PAD),
    }
}

/// How the text of a story shows page and column breaks in a table cell and in a header or a
/// footer outside table cells: in a cell, no text where such a break does nothing
/// (`CellBreak::Ignored`, as [`cell_breaks`] takes it out); in a header or a footer, a line end
/// where it ends its line as a text-wrapping break does (`HeaderFooterBreak::EndsLine`, as
/// [`header_footer_break`] makes it); else as in the body's flow.
const fn break_texts(quirks: &Quirks) -> BreakTexts {
    let cell = match quirks.cell_break {
        CellBreak::EndsLine => BreakText::Flow,
        // quirk: CellBreak::Ignored (src/quirks.rs)
        CellBreak::Ignored => BreakText::Nothing,
    };
    let header_footer = match quirks.header_footer_break {
        HeaderFooterBreak::Paginates => BreakText::Flow,
        // quirk: HeaderFooterBreak::EndsLine (src/quirks.rs)
        HeaderFooterBreak::EndsLine => BreakText::LineEnd,
    };
    BreakTexts {
        cell,
        header_footer,
    }
}

/// Takes the page and column breaks out of the pieces of a paragraph in a table cell, on a
/// target where such a break does nothing (`CellBreak::Ignored`). When a leading page or column
/// break precedes the paragraph's content (at `offset`) and `on_leading` is `Some`, drops the
/// paragraph's list label (`..offset`) and runs `on_leading` so the caller clears leading
/// `space_before` and first-line/hanging indent. Where it ends its line, the pieces stay as they
/// are.
pub(in crate::layout) fn cell_breaks(
    quirks: &Quirks,
    pieces: &mut Vec<Piece>,
    offset: usize,
    on_leading: Option<impl FnOnce()>,
) {
    match quirks.cell_break {
        CellBreak::EndsLine => {}
        // quirk: CellBreak::Ignored (src/quirks.rs)
        CellBreak::Ignored => {
            let leading = pieces
                .get(offset..)
                .unwrap_or_default()
                .iter()
                .find(|piece| {
                    !matches!(
                        piece,
                        Piece::Anchor(_) | Piece::DisplayLine(_) | Piece::Strut(_)
                    )
                })
                .is_some_and(|piece| matches!(piece, Piece::PageBreak | Piece::ColumnBreak));
            if leading && let Some(action) = on_leading {
                pieces.drain(..offset);
                action();
            }
            pieces.retain(|piece| !matches!(piece, Piece::PageBreak | Piece::ColumnBreak));
        }
    }
}

/// The items `shadow` of a shape's outer shadow, where the target draws such shadows
/// (`ShapeShadows::Picture`); `None` where it does not, and the layout warns of the shadow.
pub(in crate::layout) fn shape_shadow<T>(quirks: &Quirks, shadow: impl FnOnce() -> T) -> Option<T> {
    match quirks.shape_shadows {
        ShapeShadows::Unknown => None,
        // quirk: ShapeShadows::Picture (src/quirks.rs)
        ShapeShadows::Picture => Some(shadow()),
    }
}

/// The pictures `pictures` of a shape's pattern fills, where the target draws them
/// (`PatternFills::Tiled`); `None` where it does not, and the layout warns of an area's pattern
/// fill and leaves the area without a fill.
pub(in crate::layout) fn pattern_fills<T>(
    quirks: &Quirks,
    pictures: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.pattern_fills {
        PatternFills::LeftOut => None,
        // quirk: PatternFills::Tiled (src/quirks.rs)
        PatternFills::Tiled => Some(pictures()),
    }
}

/// Whether the target draws a chart's effect pictures — outer shadows and 2-D shape bevels —
/// (`ChartShadows::Picture`); where it does not, they are left out.
pub(in crate::layout) const fn chart_shadows(quirks: &Quirks) -> bool {
    match quirks.chart_shadows {
        ChartShadows::Unknown => false,
        // quirk: ChartShadows::Picture (src/quirks.rs)
        ChartShadows::Picture => true,
    }
}

/// A solid paint as the target draws it: the color that its items take, and the opacity at
/// which they lie over what is under them ([`translucent_paint`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct SolidPaint {
    /// The color of the paint's items.
    pub(in crate::layout) color: Rgb,
    /// The opacity at which the paint's items lie over what is under them, as one layer: a
    /// whole where they hide it.
    pub(in crate::layout) opacity: Opacity,
}

impl SolidPaint {
    /// An opaque paint of `color`.
    pub(in crate::layout) const fn opaque(color: Rgb) -> Self {
        Self {
            color,
            opacity: Opacity::FULL,
        }
    }

    /// The color that the paint shows over white, for a drawing that mixes its colors itself,
    /// such as the picture of a 3-D chart.
    pub(in crate::layout) fn over_white(self) -> Rgb {
        on_white(self.color, self.opacity)
    }

    /// `items`, which take this paint's color, each laid over what is under it at the paint's
    /// opacity ([`Self::layered_item`]): each item is one paint, as each letter of a text path
    /// is one fill of Word's PDF.
    pub(in crate::layout) fn layered(self, items: Vec<Item>) -> Vec<Item> {
        items
            .into_iter()
            .map(|item| self.layered_item(item))
            .collect()
    }

    /// One item that takes this paint's color, laid over what is under it at the paint's
    /// opacity: as it is at a whole, and below it in a group of the page's items, without a
    /// clip, at the opacity. A group of opacity none shows nothing.
    pub(in crate::layout) fn layered_item(self, item: Item) -> Item {
        if self.opacity >= Opacity::FULL {
            return item;
        }
        Item::Group(Group {
            items: vec![item],
            clip: None,
            places: GroupPlaces::Page,
            opacity: self.opacity,
            mask: None,
        })
    }
}

/// How the target paints the solid color `rgb` at the opacity `alpha`, such as a shape's fill
/// with an `a:alpha`: under `TranslucentPaint::Layered` in its own color, laid over what is under
/// it at its opacity; under `OnWhite` in its mix with white at that opacity, opaque.
pub(in crate::layout) fn translucent_paint(
    quirks: &Quirks,
    (rgb, alpha): (Rgb, Opacity),
) -> SolidPaint {
    match quirks.translucent_paint {
        TranslucentPaint::OnWhite => SolidPaint::opaque(on_white(rgb, alpha)),
        // quirk: TranslucentPaint::Layered (src/quirks.rs)
        TranslucentPaint::Layered => SolidPaint {
            color: rgb,
            opacity: alpha,
        },
    }
}

/// The items `shadow` of a picture's outer shadow, the shadow of its frame, where the target
/// draws such shadows (`PictureShadows::Frame`); `None` where it does not, and the layout
/// warns of the shadow.
pub(in crate::layout) fn picture_shadow<T>(
    quirks: &Quirks,
    shadow: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.picture_shadows {
        PictureShadows::Unknown => None,
        // quirk: PictureShadows::Frame (src/quirks.rs)
        PictureShadows::Frame => Some(shadow()),
    }
}

/// The picture `picture` of a turned cell's text, where it stays upright on the page
/// (`TurnedPicture::Upright`). `None` where it turns with the cell's frame.
pub(in crate::layout) fn upright_picture<T>(quirks: &Quirks, picture: T) -> Option<T> {
    match quirks.turned_picture {
        TurnedPicture::InFrame => None,
        // quirk: TurnedPicture::Upright (src/quirks.rs)
        TurnedPicture::Upright => Some(picture),
    }
}

/// The shares of a line's free space that the edge check of right-edge steps counts, which
/// `counted` gives, on a target whose edge check counts Word's shares (`EdgeShares::ExactFree`).
/// `None` where it counts the spread steps alone.
pub(in crate::layout) fn counted_edge_shares<T>(
    quirks: &Quirks,
    counted: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.edge_shares {
        EdgeShares::Spread => None,
        // quirk: EdgeShares::ExactFree (src/quirks.rs)
        EdgeShares::ExactFree => counted(),
    }
}

/// The wrap edge `edge` from which a line beside a drawing on its left counts its start, on a
/// target that counts it from the wrap edge's own dot (`WrapEdgeDot::WrapEdge`). `None` where
/// the line counts from its column's dot and the distance.
pub(in crate::layout) fn wrap_edge<T>(quirks: &Quirks, edge: Option<T>) -> Option<T> {
    match quirks.wrap_edge_dot {
        WrapEdgeDot::ColumnAndDistance => None,
        // quirk: WrapEdgeDot::WrapEdge (src/quirks.rs)
        WrapEdgeDot::WrapEdge => edge,
    }
}

/// The centered line that `centered` gives, on a target that shares the middles of the pieces
/// of a centered line (`CenteredLine::MiddlesShared`). `None` where they stay on one baseline.
pub(in crate::layout) fn shared_middles<T>(
    quirks: &Quirks,
    centered: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.centered_line {
        CenteredLine::OnBaseline => None,
        // quirk: CenteredLine::MiddlesShared (src/quirks.rs)
        CenteredLine::MiddlesShared => centered(),
    }
}

/// The face of a centered line of multiple spacing that `face` gives, on a target that rounds
/// the middle of such a line (`CenteredMultiple::MiddleRounded`). `None` where the line keeps
/// the baseline of its box.
pub(in crate::layout) fn rounded_middle<T>(
    quirks: &Quirks,
    face: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.centered_multiple {
        CenteredMultiple::OnBaseline => None,
        // quirk: CenteredMultiple::MiddleRounded (src/quirks.rs)
        CenteredMultiple::MiddleRounded => face(),
    }
}

/// The step of a tab leader's grid in whole dots, the leader character's device width that
/// `width` gives, on a target that steps a leader so (`LeaderSteps::DeviceWidths`). `None` where
/// the leader steps by its character's advance rounded to the target's leader step.
pub(in crate::layout) fn leader_device_width<T>(
    quirks: &Quirks,
    width: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.leader_steps {
        LeaderSteps::Advance => None,
        // quirk: LeaderSteps::DeviceWidths (src/quirks.rs)
        LeaderSteps::DeviceWidths => width(),
    }
}

/// The drawn places between which a tab leader fills its grid's cells, which `ends` gives, on
/// a target whose leaders follow the drawn text around the tab (`LeaderEnds::DrawnText`).
/// `None` where a leader fills the cells inside the tab's exact span.
pub(in crate::layout) fn drawn_leader_ends<T>(
    quirks: &Quirks,
    ends: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.leader_ends {
        LeaderEnds::ExactSpan => None,
        // quirk: LeaderEnds::DrawnText (src/quirks.rs)
        LeaderEnds::DrawnText => ends(),
    }
}

/// The departures from the equal share of a justified line's stretched spaces that
/// `departures` gives, where the target shares the free space by the spaces' widths first
/// (`StretchedSpaceShare::WidthFirst`). `None` where each space takes the same share.
pub(in crate::layout) fn width_first_share<T>(
    quirks: &Quirks,
    departures: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.stretched_space_share {
        StretchedSpaceShare::Equal => None,
        // quirk: StretchedSpaceShare::WidthFirst (src/quirks.rs)
        StretchedSpaceShare::WidthFirst => Some(departures()),
    }
}

/// Whether a justified line stretches and shrinks the no-break spaces of a document as plain
/// spaces, in a compatibility mode that `rules` give, where `east_asian_defaults` says that the
/// run defaults are the template's or name a font made for East Asian text
/// (`NoBreakSpaceShare::EastAsianDefaults`).
pub(in crate::layout) fn no_break_spaces_stretch(
    quirks: &Quirks,
    rules: ModeRules,
    east_asian_defaults: bool,
) -> bool {
    match quirks.no_break_space_share {
        NoBreakSpaceShare::None => false,
        // quirk: NoBreakSpaceShare::EastAsianDefaults (src/quirks.rs)
        NoBreakSpaceShare::EastAsianDefaults => {
            rules.may_stretch_no_break_spaces() && east_asian_defaults
        }
    }
}

/// The slots of a justified line of a paragraph aligned `thaiDistribute` or justified with
/// kashidas, but its last, before compatibility mode 15, that take the line's room in whole dots,
/// and how the dots go to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum DeviceSlots {
    /// No piece: the gaps between Thai clusters keep their shares rounded.
    None,
    /// The stretched spaces, the dots going to them evenly by their count.
    StretchedSpaces,
    /// The gaps between Thai clusters that share the room, the dots going to them by the device
    /// places of the glyphs after them.
    ClusterGaps,
}

/// The slots of such a line, where `thai_gaps` says whether the line's gaps between Thai
/// clusters share its room: its stretched spaces on another line, and on such a line the gaps
/// where the target spreads the room over them (`ThaiDeviceSlots::ClusterGaps`), or no piece
/// where their shares keep their rounding.
pub(in crate::layout) const fn device_slots(quirks: &Quirks, thai_gaps: bool) -> DeviceSlots {
    if !thai_gaps {
        return DeviceSlots::StretchedSpaces;
    }
    match quirks.thai_device_slots {
        ThaiDeviceSlots::StretchedSpaces => DeviceSlots::None,
        // quirk: ThaiDeviceSlots::ClusterGaps (src/quirks.rs)
        ThaiDeviceSlots::ClusterGaps => DeviceSlots::ClusterGaps,
    }
}

/// The parts of the left edge of a later column of the page that `parts` gives, on a target
/// that takes the edge by its parts (`ColumnEdgeHalves::ColumnParts`). `None` where it takes
/// the whole edge.
pub(in crate::layout) fn column_edge_parts<T>(
    quirks: &Quirks,
    parts: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.column_edge_halves {
        ColumnEdgeHalves::WholeEdge => None,
        // quirk: ColumnEdgeHalves::ColumnParts (src/quirks.rs)
        ColumnEdgeHalves::ColumnParts => parts(),
    }
}

/// The side of a drawn check box between the middles of its strokes, from the side
/// `three_strokes` that leaves three strokes of room in its cell: one `dot` less on a target of
/// `CheckBoxSide::ThreeStrokesAndDot`.
pub(in crate::layout) fn check_box_side(
    quirks: &Quirks,
    three_strokes: Length,
    dot: Length,
) -> Length {
    match quirks.check_box_side {
        CheckBoxSide::ThreeStrokes => three_strokes,
        // quirk: CheckBoxSide::ThreeStrokesAndDot (src/quirks.rs)
        CheckBoxSide::ThreeStrokesAndDot => three_strokes - dot,
    }
}

/// How a vinculum takes whole dots of its thickness: a border box's line the nearest dot, and
/// the bar of a radical or of a bar structure as its target's `MathBarDots` says, the nearest
/// dot or the nearest 1/64 of a dot and then the nearest dot.
pub(in crate::layout) const fn vinculum_rounding(quirks: &Quirks, of: VinculumOf) -> LineRounding {
    match (of, quirks.math_bar_dots) {
        (VinculumOf::BorderBox, _)
        | (VinculumOf::Radical | VinculumOf::Bar, MathBarDots::Nearest) => LineRounding::Nearest,
        // quirk: MathBarDots::SixtyFourths (src/quirks.rs)
        (VinculumOf::Radical | VinculumOf::Bar, MathBarDots::SixtyFourths) => {
            LineRounding::SixtyFourths
        }
    }
}

/// The top above its own baseline and the thickness with which the device draws the bar of a
/// bar structure (`m:bar`) on the side `side` of its base, whose place in the layout is its top
/// and its thickness `layout`: there, or, under `BarStructureDots::GlyphBoxes`, from the lowest
/// and the highest point `(low, high)` of the boxes of its base's glyphs above that baseline
/// and the gap and the thickness `(gap, rule)` with which the device draws it, the gap on its
/// nearest dot: an overbar's bottom on the nearest dot of the base's top and the gap, and its
/// top the drawn thickness above that; an underbar's top on the nearest dot of the base's
/// bottom less the gap.
pub(in crate::layout) fn bar_drawn(
    quirks: &Quirks,
    device: &Device,
    (side, layout): (BarSide, (Length, Length)),
    ((low, high), (gap, rule)): ((Length, Length), (Length, Length)),
) -> (Length, Length) {
    match (quirks.bar_structure_dots, side) {
        (BarStructureDots::Exact, _) => layout,
        // quirk: BarStructureDots::GlyphBoxes (src/quirks.rs)
        (BarStructureDots::GlyphBoxes, BarSide::Top) => {
            let drawn = device.line_thickness(rule, vinculum_rounding(quirks, VinculumOf::Bar));
            (device.snap(high + device.snap(gap)) + drawn, rule)
        }
        // quirk: BarStructureDots::GlyphBoxes (src/quirks.rs)
        (BarStructureDots::GlyphBoxes, BarSide::Bottom) => {
            (device.snap(low - device.snap(gap)), rule)
        }
    }
}

/// What a radical around a bar structure takes of the structure's bar: its ink, or the box of
/// the structure, the ink with the white space above an overbar and below an underbar.
#[derive(Clone, Copy)]
pub(in crate::layout) enum BarExtent {
    Ink,
    Box,
}

/// What a radical (`m:rad`) takes of the bar of a bar structure (`m:bar`) in its element when it
/// measures the element for its root sign, at the bar's place in the layout: the bar's ink; or,
/// by the target's `RadicalBarStructures`, the box of the structure, with the white space above
/// an overbar and below an underbar.
pub(in crate::layout) const fn radical_bar_structures(quirks: &Quirks) -> BarExtent {
    match quirks.radical_bar_structures {
        RadicalBarStructures::Ink => BarExtent::Ink,
        // quirk: RadicalBarStructures::Boxes (src/quirks.rs)
        RadicalBarStructures::Boxes => BarExtent::Box,
    }
}

/// The top of the cell, `cell` high, of a drawn check box whose face has the ascent `ascent`,
/// on a line whose baseline lies at `baseline`: the ascent above the baseline, on the device's
/// dots; or, on a target of `CheckBoxTop::PixelDescent`, the cell's height above the face's
/// depth in whole pixels at the device's pixels per em of its size (`pixel_depth`) below the
/// baseline's dot, where the face gives one.
pub(in crate::layout) fn check_box_top(
    quirks: &Quirks,
    device: &Device,
    (baseline, ascent, cell): (Length, Length, Length),
    pixel_depth: Option<i64>,
) -> Length {
    let hung = device.snap(baseline - ascent);
    match quirks.check_box_top {
        CheckBoxTop::Ascent => hung,
        // quirk: CheckBoxTop::PixelDescent (src/quirks.rs)
        CheckBoxTop::PixelDescent => pixel_depth.map_or(hung, |depth| {
            device.snap(baseline) + device.dots(depth) - cell
        }),
    }
}

/// The ends of the strokes of the cross in the square of a checked check box, whose strokes'
/// middles have their top left corner at `corner`, the width `width` and the height `height`:
/// none on a target of `CheckBoxCross::Omitted`; on a target of `CheckBoxCross::Diagonals`, the
/// square's two diagonals, the first from the top left down to the bottom right and the second
/// from the top right down to the bottom left, each from one device dot past its first corner,
/// across and down, to one device dot past its last.
pub(in crate::layout) fn check_box_cross(
    quirks: &Quirks,
    device: &Device,
    (corner, (width, height)): (Point, (Length, Length)),
) -> Option<[(Point, Point); 2]> {
    match quirks.check_box_cross {
        CheckBoxCross::Omitted => None,
        // quirk: CheckBoxCross::Diagonals (src/quirks.rs)
        CheckBoxCross::Diagonals => {
            let dot = device.dots(1);
            let (near, right, bottom) = (-dot, width + dot, height + dot);
            let at = |across: Length, down: Length| Point {
                x: corner.x + across,
                y: corner.y + down,
            };
            Some([
                (at(near, near), at(right, bottom)),
                (at(right, near), at(near, bottom)),
            ])
        }
    }
}

/// How the strokes `width` wide of a check box's square or cross reach the writer: as filled
/// bars and outlines, `None`, on a target of `CheckBoxStrokes::Outlines`; as their middle lines
/// in a group whose places say that the writer places and then strokes them, on a target of
/// `CheckBoxStrokes::MiddleLines`.
pub(in crate::layout) fn check_box_strokes(quirks: &Quirks, width: Length) -> Option<GroupPlaces> {
    match quirks.check_box_strokes {
        CheckBoxStrokes::Outlines => None,
        // quirk: CheckBoxStrokes::MiddleLines (src/quirks.rs)
        CheckBoxStrokes::MiddleLines => Some(GroupPlaces::MiddleLines { width }),
    }
}

/// The top of the middle of the top stroke of a check box's square, whose strokes are `stroke`
/// wide and whose side puts that middle at `top`, on a line whose baseline lies at `baseline`:
/// `top` on a target of `CheckBoxHeight::Side`; on a target of `CheckBoxHeight::PixelLineTop`,
/// no higher than half a stroke below the face's line top in whole pixels, `line_top` above the
/// baseline's dot, where the face gives one. The square's bottom stays, so a lower top makes it
/// less high than wide.
pub(in crate::layout) fn check_box_square_top(
    quirks: &Quirks,
    device: &Device,
    (baseline, top, stroke): (Length, Length, Length),
    line_top: Option<i64>,
) -> Length {
    match quirks.check_box_height {
        CheckBoxHeight::Side => top,
        // quirk: CheckBoxHeight::PixelLineTop (src/quirks.rs)
        CheckBoxHeight::PixelLineTop => line_top.map_or(top, |pixels| {
            let limit = device.snap(baseline) - device.dots(pixels) + stroke.div_toward_zero(2);
            top.max(limit)
        }),
    }
}

/// The end of the written text of a centered or right-aligned line that holds a check box form
/// field and no glyph, whose last check box starts at `x` in a room `width` wide: none on a
/// target of `AlignedCheckBoxEnd::Unended`, where the line keeps its exact start; on a target of
/// `AlignedCheckBoxEnd::BoxStep`, the dot of the box's start plus the room's width on the
/// nearest dot, the step that the device takes across a check box.
pub(in crate::layout) fn aligned_check_box_end(
    quirks: &Quirks,
    device: &Device,
    (x, width): (Length, Length),
) -> Option<Length> {
    match quirks.aligned_check_box_end {
        AlignedCheckBoxEnd::Unended => None,
        // quirk: AlignedCheckBoxEnd::BoxStep (src/quirks.rs)
        AlignedCheckBoxEnd::BoxStep => Some(device.snap(x) + device.snap(width)),
    }
}

/// The end of the written text of a centered or right-aligned line whose last written piece is
/// an inline object `width` wide that follows a glyph, where the written text before the object
/// ends on the dot `before`: none on a target of `AlignedObjectEnd::Unended`, where the line
/// keeps its exact start; on a target of `AlignedObjectEnd::ObjectStep`, `before` plus the
/// object's whole-dot width: `step`, the step that the device's steps take across a DrawingML
/// picture, where they take one, else the width on the nearest dot.
pub(in crate::layout) fn aligned_object_end(
    quirks: &Quirks,
    device: &Device,
    (before, width, step): (Length, Length, Option<Length>),
) -> Option<Length> {
    match quirks.aligned_object_end {
        AlignedObjectEnd::Unended => None,
        // quirk: AlignedObjectEnd::ObjectStep (src/quirks.rs)
        AlignedObjectEnd::ObjectStep => Some(before + step.unwrap_or_else(|| device.snap(width))),
    }
}

/// The whole-dot step that the device's steps of a line's glyphs take across an inline VML
/// picture or OLE object `width` wide, where they go on across inline objects
/// (`GridAdvances::RightEdgeSteps` with segments that continue across them): none on a target
/// of `VmlObjectSteps::Restarted`, where they start again after it; on a target of
/// `VmlObjectSteps::NearestDotStep`, the width on the nearest dot.
pub(in crate::layout) fn vml_object_step(
    quirks: &Quirks,
    device: &Device,
    width: Length,
) -> Option<Length> {
    match quirks.vml_object_steps {
        VmlObjectSteps::Restarted => None,
        // quirk: VmlObjectSteps::NearestDotStep (src/quirks.rs)
        VmlObjectSteps::NearestDotStep => {
            crate::grid::EdgeSteps::inline_object_step(device, width).map(|_| device.snap(width))
        }
    }
}

/// How far an inline picture of a centered or right-aligned line that the device moved by
/// `moved` from its exact start stands from its place in the moved line: back by `moved` for a
/// DrawingML picture (not `from_vml`) on a target of `AlignedDrawingPicture::ExactPlace`, so that
/// it keeps its place in the line laid out from the exact start, and zero for every other
/// picture and target.
pub(in crate::layout) fn aligned_picture_shift(
    quirks: &Quirks,
    (moved, from_vml): (Length, bool),
) -> Length {
    match quirks.aligned_drawing_picture {
        // quirk: AlignedDrawingPicture::ExactPlace (src/quirks.rs)
        AlignedDrawingPicture::ExactPlace if !from_vml => -moved,
        AlignedDrawingPicture::WithLine | AlignedDrawingPicture::ExactPlace => Length::ZERO,
    }
}

/// Where a line of a right-to-left paragraph draws the square of a check box whose room starts
/// at `x` and is `width` wide: from the room's right end on a target of
/// `RightToLeftCheckBoxPlace::PastRoom`, and else from its left end, as in a left-to-right
/// paragraph.
pub(in crate::layout) fn right_to_left_check_box_x(
    quirks: &Quirks,
    x: Length,
    width: Length,
) -> Length {
    match quirks.right_to_left_check_box_place {
        RightToLeftCheckBoxPlace::InRoom => x,
        // quirk: RightToLeftCheckBoxPlace::PastRoom (src/quirks.rs)
        RightToLeftCheckBoxPlace::PastRoom => x + width,
    }
}

/// The document's setting `lines` for the lines that end in a soft line break, where the target
/// follows it (`SoftBreakLine::OptionFollowed`). `None` where it justifies such lines.
pub(in crate::layout) fn followed_soft_break_lines(
    quirks: &Quirks,
    lines: SoftBreakLines,
) -> Option<SoftBreakLines> {
    match quirks.soft_break_line {
        SoftBreakLine::Justified => None,
        // quirk: SoftBreakLine::OptionFollowed (src/quirks.rs)
        SoftBreakLine::OptionFollowed => Some(lines),
    }
}

/// How far an overfull line of a right-to-left paragraph moves across its room from the room's
/// left edge, when its spaces take none of its free space `free` (below zero): not at all
/// (`OverfullLineSide::LeftEdge`), or by `free`, so that it ends at the room's right edge
/// (`OverfullLineSide::StartSide`).
pub(in crate::layout) fn overfull_right_to_left_offset(quirks: &Quirks, free: Length) -> Length {
    match quirks.overfull_line_side {
        OverfullLineSide::LeftEdge => Length::ZERO,
        // quirk: OverfullLineSide::StartSide (src/quirks.rs)
        OverfullLineSide::StartSide => free,
    }
}

/// The VML rectangle `shape` with an anchor lock, on a target where such a rectangle takes the
/// room of its outline on its line (`VmlObjectSize::TakesAnchorStrokeRoom`, and
/// `TakesStrokeRoom`, under which every outlined shape does). `None` where it takes the room of
/// its style's size.
pub(in crate::layout) fn anchor_stroke_room<T>(quirks: &Quirks, shape: T) -> Option<T> {
    match quirks.vml_object_size {
        VmlObjectSize::TakesStyleSize => None,
        // quirk: VmlObjectSize::TakesAnchorStrokeRoom (src/quirks.rs)
        VmlObjectSize::TakesAnchorStrokeRoom | VmlObjectSize::TakesStrokeRoom => Some(shape),
    }
}

/// The area between the margins from which a floating drawing of a header, a footer or the
/// body counts on a page whose section has its margins at `margins` (with no footnotes) and
/// whose body takes `body`: the body's area where the target says so
/// (`StoryMarginArea::BodyArea`), else the section's margins.
pub(in crate::layout) fn story_margin_area(
    quirks: &Quirks,
    margins: BodyArea,
    body: BodyArea,
) -> BodyArea {
    match quirks.story_margin_area {
        StoryMarginArea::SectionMargins => margins,
        // quirk: StoryMarginArea::BodyArea (src/quirks.rs)
        StoryMarginArea::BodyArea => body,
    }
}

/// The ascent and the descent of a single line on a section's line grid of `pitch`, each
/// rounded to the device's dots on its own, from which the line takes its place in its steps,
/// and how the top of its steps and their height round to the device ([`GridTies`]), where the
/// target says so (`GridSingleLine::PartsRounded`). `None` where the line lies in the middle of
/// its steps from its own height and baseline.
pub(in crate::layout) fn grid_single_parts(
    quirks: &Quirks,
    device: &Device,
    (ascent, descent): (Length, Length),
    pitch: Length,
) -> Option<((Length, Length), GridTies)> {
    match quirks.grid_single_line {
        GridSingleLine::Middle => None,
        // quirk: GridSingleLine::PartsRounded (src/quirks.rs)
        GridSingleLine::PartsRounded => Some(grid_parts(quirks, device, (ascent, descent), pitch)),
    }
}

/// The ascent and the descent of a line of automatic spacing other than single spacing on a
/// section's line grid of `pitch`, each rounded to the device's dots on its own, and how the top
/// of its steps and their height round to the device, as [`grid_single_parts`] gives them for a
/// single line, where the target places such a line as a single line in its steps
/// (`GridMultipleLine::PartsRounded`). `None` where its single line lies in the middle of its
/// steps from its exact ascent and descent.
pub(in crate::layout) fn grid_multiple_parts(
    quirks: &Quirks,
    device: &Device,
    (ascent, descent): (Length, Length),
    pitch: Length,
) -> Option<((Length, Length), GridTies)> {
    match quirks.grid_multiple_line {
        GridMultipleLine::Middle => None,
        // quirk: GridMultipleLine::PartsRounded (src/quirks.rs)
        GridMultipleLine::PartsRounded => {
            Some(grid_parts(quirks, device, (ascent, descent), pitch))
        }
    }
}

/// How far above and below the drawn baseline of a line of a section's line grid that is not of
/// exact spacing, in whole dots, the band of its run highlights and run shading reaches: its text
/// band, `text_above` above it and `text_below` below it, on a target of `GridBand::TextBand` and
/// for a line without a place of its text in its steps (`band`). On a target of
/// `GridBand::CenteredText`, the band starts at the nearest dot of the exact top of its single
/// text centered in its steps, or at the top of its text band where that is higher, and it ends
/// as far below the text band's bottom as the line's box at its place, `box_height` in whole
/// dots, is taller than its steps' whole dots.
pub(in crate::layout) fn grid_band_edges(
    quirks: &Quirks,
    (text_above, text_below): (Length, Length),
    band: Option<StepsBand>,
    box_height: Length,
) -> (Length, Length) {
    match (quirks.grid_band, band) {
        // quirk: GridBand::CenteredText (src/quirks.rs)
        (GridBand::CenteredText, Some(band)) => (
            band.above.max(text_above),
            text_below + (box_height - band.height).max(Length::ZERO),
        ),
        (GridBand::TextBand | GridBand::CenteredText, _) => (text_above, text_below),
    }
}

/// How the top of a line's steps on a line grid and their height round to the device's dots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum GridTies {
    /// The top and the height each take the nearest dot of their exact places, a half as the
    /// rounding says, whatever rests the cursor carries.
    Pitch(Rounding),
    /// The height takes the nearest dot of its exact length, a half as the rounding says. Where
    /// the cursor has a twips rest, the top lies the dots of the line's own space before and its
    /// steps part below the dot of the line's box top, the place above that space, which takes
    /// the dot nearest to the sum that the device adds down the page there, a half down the
    /// page; where it has none, as the height.
    FixedPointSum(Rounding),
}

impl GridTies {
    /// How a place halfway between two dots rounds from the pitch.
    pub(in crate::layout) const fn pitch(self) -> Rounding {
        match self {
            Self::Pitch(pitch) | Self::FixedPointSum(pitch) => pitch,
        }
    }
}

/// The ascent and the descent of a line on a line grid of `pitch`, each rounded to the device's
/// dots, and how the top of its steps and their height round ([`GridTies`]): from the pitch, to
/// the nearest dot, a half down the page where the points in binary fixed point hold the pitch
/// exactly, else a half up, as from a pitch cut toward zero; and the top, where the target says
/// so (`GridStepsTop::FixedPointSum`), from the sum that the device adds down the page at the
/// top of the line's box, above its own space before, in a table cell with the move of the
/// cell's text for its vertical alignment.
fn grid_parts(
    quirks: &Quirks,
    device: &Device,
    (ascent, descent): (Length, Length),
    pitch: Length,
) -> ((Length, Length), GridTies) {
    let rounding = if in_fixed_points(pitch) {
        Rounding::HalfUp
    } else {
        Rounding::HalfDown
    };
    let ties = match quirks.grid_steps_top {
        GridStepsTop::PitchTies => GridTies::Pitch(rounding),
        // quirk: GridStepsTop::FixedPointSum (src/quirks.rs)
        GridStepsTop::FixedPointSum => GridTies::FixedPointSum(rounding),
    };
    ((device.snap(ascent), device.snap(descent)), ties)
}

/// The outlined inline VML shape `shape`, on a target where each outlined rectangle, oval and
/// rounded rectangle, with or without an anchor lock, takes the room of its outline across and
/// down on lines with or without text (`VmlObjectSize::TakesStrokeRoom`). `None` where only a
/// rectangle with an anchor lock on a line without text does, or no shape.
pub(in crate::layout) fn outline_stroke_room<T>(quirks: &Quirks, shape: T) -> Option<T> {
    match quirks.vml_object_size {
        VmlObjectSize::TakesStyleSize | VmlObjectSize::TakesAnchorStrokeRoom => None,
        // quirk: VmlObjectSize::TakesStrokeRoom (src/quirks.rs)
        VmlObjectSize::TakesStrokeRoom => Some(shape),
    }
}

/// The top at which an inline VML shape without an anchor lock stands, from its exact `top` on
/// its line: that top under `VmlShapeTop::Exact`, or that top rounded to the nearest whole
/// twip, a half up, under `VmlShapeTop::NearestTwip`.
pub(in crate::layout) fn vml_shape_top(quirks: &Quirks, top: Length) -> Length {
    match quirks.vml_shape_top {
        VmlShapeTop::Exact => top,
        // quirk: VmlShapeTop::NearestTwip (src/quirks.rs)
        VmlShapeTop::NearestTwip => top.nearest_whole(Length::UNITS_PER_TWIP),
    }
}

/// The run's character style and direct properties for layout ([`Run::character_style`],
/// [`Run::direct_props`]): a computed field's value and a check box take the format of the
/// field's code run where the target says so (`ComputedFieldFormat::CodeRun`), and a page number
/// or page count drops its underline, strikethrough and highlight where it says so
/// (`ComputedFieldDecorations::Dropped`).
pub(crate) fn run_format<'r>(
    quirks: &Quirks,
    run: &'r Run,
) -> (Option<&'r str>, Cow<'r, RunProps>) {
    // quirk: ComputedFieldFormat::CodeRun (src/quirks.rs)
    let code_format = match quirks.computed_field_format {
        ComputedFieldFormat::ResultRun => false,
        ComputedFieldFormat::CodeRun => true,
    };
    // quirk: ComputedFieldDecorations::Dropped (src/quirks.rs)
    let page_decorations = match quirks.computed_field_decorations {
        ComputedFieldDecorations::Drawn => true,
        ComputedFieldDecorations::Dropped => false,
    };
    (
        run.character_style(code_format),
        run.direct_props(code_format, page_decorations),
    )
}

/// What the shape of a table takes from the target: how its first cell sets its grid, how wide
/// the columns of a table with cell spacing are, which room the line between two rows takes,
/// what a merged cell takes over its rows, and which borders its outer cells and its style
/// regions give. It keeps the target's quirks, and each method gives one decision.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct TableRules(Quirks);

/// How a whole number of twips is shared out among columns in proportion to their weights, so
/// that the shares add up to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum TwipShares {
    /// Each share cut down to whole twips, and the twips that are left given one per column from
    /// the last.
    DownFromLast,
    /// Each share cut down to whole twips, and the twips that are left given one per column from
    /// the first.
    DownFromFirst,
    /// Each share rounded to the nearest twip, a half up, and the total less the sum of the
    /// rounded shares given out, or taken back, one twip per column from the first.
    NearestFromFirst,
    /// Each share cut down to whole twips, and the twips that are left given one per column to
    /// the largest fractions first, the first column first among equal fractions.
    LargestRemainder,
    /// Each edge between two columns at the nearest twip of the sum of the shares before it, a
    /// half up, but the edge before the last column, the sum's twips rounded up: the last column
    /// takes its share cut down to whole twips.
    NearestEdgesLastDown,
    /// Each edge between two columns at the sum of the shares before it cut down to whole twips,
    /// but the edge before the last column, at the nearest twip of its sum, a half up.
    DownEdgesLastNearest,
    /// The weights, percents in fiftieths, first scaled so that they add up to the total's
    /// share of the table's width in whole fiftieths (100% where the total is the table's width),
    /// each to the nearest whole fiftieth, a half up; then each share the nearest twip of its
    /// scaled percent of the table's width, a half up, and the total less the sum of the shares
    /// given out, or taken back, one twip per column from the first.
    WholeFiftieths,
    /// As `WholeFiftieths`, but where the scaled percents add up to less than the total's
    /// fiftieths, the fiftieths that they lack first given one per column from the first; where
    /// they add up to more, they are kept.
    FiftiethsMadeUpFromFirst,
    /// As `WholeFiftieths`, but where the shares add up to less than the total, the twips that
    /// they lack given one per column of the whole table from the first, the columns that take
    /// no share among them; where they add up to more, the twips too many taken back one per
    /// column from the first. Where the columns that share are the whole table, as
    /// `WholeFiftieths`.
    WholeFiftiethsSpareToAll,
}

/// `each` with `residual` twips given out, or taken back where it is below zero, one twip per
/// column from the first, as many times over as the residual needs.
pub(in crate::layout) fn spread_from_first(each: Vec<i64>, residual: i64) -> Vec<i64> {
    let count = i64::try_from(each.len()).unwrap_or(i64::MAX).max(1);
    let (rounds, rest) = (residual.abs() / count, residual.abs() % count);
    each.into_iter()
        .zip(0_i64..)
        .map(|(width, j)| width + residual.signum() * (rounds + i64::from(j < rest)))
        .collect()
}

/// Whether the line `line` wins over `other` where two cells meet under
/// `CellLineConflicts::Weighed`: the heavier by [`cell_line_weight`], of one weight the style
/// later in the order of `ST_Border`, and of one style the darker color by [`darkness`]. Lines
/// that weigh and look the same come in no order.
fn weighs_more(line: &Border, other: &Border) -> bool {
    let order = |side: &Border| {
        (
            cell_line_weight(side),
            side.line_style_name(),
            Reverse(darkness(side.color.drawn())),
        )
    };
    order(line) > order(other)
}

/// The weight of a line where two cells meet: its width as the file writes it (`w:sz`) times
/// its style's number (`CELL_LINE_NUMBERS`), and `DASHED_CELL_LINE_WEIGHT` eighths of a point
/// for a style whose number is 0, `dotted` and `dashed`, whatever its width.
fn cell_line_weight(line: &Border) -> Length {
    match line.line_style_name().cell_line_number() {
        0 => Length::from_eighth_points(params::DASHED_CELL_LINE_WEIGHT).unwrap_or(Length::ZERO),
        number => line.line_width() * number,
    }
}

/// Whether the drawn color `color` of a line is darker than `other`, by the order of
/// [`darkness`].
pub(in crate::layout) fn darker(color: Rgb, other: Rgb) -> bool {
    darkness(color) < darkness(other)
}

/// The order of the darkness of a line's drawn color, darker first: red plus blue plus twice
/// green, then blue plus twice green, then green.
fn darkness(Rgb { r, g, b }: Rgb) -> (u16, u16, u8) {
    let (r, g16, b) = (u16::from(r), u16::from(g), u16::from(b));
    (r + b + 2 * g16, b + 2 * g16, g)
}

/// What a column of a table of automatic layout asks for from its cells read so far, from the
/// first row down (`TableRules::column_ask`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct ColumnAsk {
    /// The width that its cells that ask for a width ask for, if any has.
    pub(in crate::layout) twips: Option<Length>,
    /// The largest width of its cells that ask for nothing that widens what it asks for.
    pub(in crate::layout) widening: Length,
}

/// A cell of one column, as what it asks of its column (`TableRules::column_ask`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum AskedCell {
    /// A cell that asks for this width.
    Twips(Length),
    /// A cell that asks for nothing, whose content is this wide.
    Nothing(Length),
}

/// Where the rows of a table take their alignment from (`TableRules::row_alignment_source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum RowAlignmentSource {
    /// Every row lies at the table's alignment.
    Table,
    /// The own alignment of the table's first row (`w:jc` of `w:trPr`) places the whole table,
    /// in the place of the table's.
    FirstRow,
    /// Each row lies at its own alignment (`w:jc` of `w:trPr`, else of `w:tblPrEx`), which
    /// F-Office does not do yet.
    EachRow,
}

/// What a cell over several columns asks for (`TableRules::span_text`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SpanAsk {
    /// A width in twips (`w:tcW w:type="dxa"`).
    Twips,
    /// A percent of the table's width (`w:tcW w:type="pct"`).
    Percent,
    /// No width.
    Nothing,
}

/// How the widest line of the text of a cell over several columns counts toward its columns'
/// widest widths (`TableRules::span_text`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SpanText {
    /// Where it passes what the columns ask for together, it grows their widest widths and what
    /// the columns that only cells over several columns fill ask for, each column by its share
    /// of the excess, rounded as the share says.
    Grows(SpanShare),
    /// As `Grows`, and it also counts in the columns that ask for a width, as the text of a cell
    /// of one column that asks for none does.
    GrowsAsked(SpanShare),
    /// It counts nowhere: the width that the cell asks for counts in its place.
    Nowhere,
}

/// How each column of a cell over several columns rounds its share of the cell's least width
/// and of the widest line of its text beyond what the columns ask for together
/// (`TableRules::span_share`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SpanShare {
    /// A share of the widest line to the nearest unit of the display list, and the shares of the
    /// least width in whole twips, the twips left to the largest fractions.
    Nearest,
    /// Each share to the nearest twip, a half up; the twips that the shares lack go one per
    /// column from the first, and twips that they pass the whole by stay.
    NearestTwip,
}

/// In which order the bounds of the cells over several columns count in their columns
/// (`TableRules::span_order`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SpanOrder {
    /// The widest lines of the text of all cells, then their least widths.
    WidestFirst,
    /// Each cell in turn, in the order of the rows and from the left in a row: the width in
    /// twips that it asks for, where some of its columns ask for no width, then its least width,
    /// then the widest line of its text.
    InRowOrder,
}

/// How the least width of a cell over several columns counts in its columns' least widths
/// (`TableRules::span_least`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SpanLeast {
    /// It counts: where it passes what the columns ask for together, their least widths grow to
    /// hold it.
    Counts,
    /// Each column takes what it asks for as its least width, and nothing passes it.
    AskedWidths,
}

/// How the least width of a cell over several columns that all ask for a percent counts in their
/// least widths, where it passes them together (`TableRules::percent_least`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum PercentLeast {
    /// Where it passes what the columns ask for together, each takes its share in proportion to
    /// its percent, rounded up; where it passes only their least widths, they take what they lack
    /// from what they ask for beyond them.
    WhatTheyLack,
    /// Where the columns hold the cell together (each its percent width or its own least width)
    /// or the cell passes the room's cap, it counts in no least width before the columns are fit:
    /// such a cell that passes its columns' least widths spreads over them by their percents, and
    /// its shares widen the fitted columns (`TableRules::percent_span_payers`). For every other
    /// cell, each column takes its share in proportion to its percent, rounded up; where at least
    /// one column, at its widest as the cells of the rows before leave it, is narrower than its
    /// share, the twips by which the shares pass the cell's least width are taken back from the
    /// last column. A column whose own least width passes its share grows from that share by its
    /// least width less its exact share, rounded up, except a column whose least width is only the
    /// least content width of a column with no cell over it alone: it takes its share and keeps
    /// that floor where the share is narrower, without growing past it.
    RoundedSharesOrAfterTheFit,
}

/// The columns of a table that pay for a column that widens to its share of a cell over several
/// columns that all ask for a percent (`TableRules::percent_span_payers`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::layout) struct ShortfallPayers {
    /// The columns that pay first, each down to its own floor in turn.
    pub(in crate::layout) in_order: Range<usize>,
    /// The columns that pay what is left in equal parts, each down to its own floor.
    pub(in crate::layout) equally: Range<usize>,
}

/// Where the clip of a table cell opens among the cell's content (`TableRules::clip_opening`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum ClipOpening {
    /// At its first block: the clip holds all that the cell draws.
    FirstBlock,
    /// After the cell's lead, the nested tables before its first paragraph, which lie outside
    /// every clip of the cell.
    AfterLead,
}

impl TableRules {
    /// The rules of the target whose resolved quirks are `quirks`.
    pub(in crate::layout) const fn of(quirks: &Quirks) -> Self {
        Self(*quirks)
    }

    /// Of two lines where two cells meet, `own` of the cell that lays out the line and `other`
    /// of the cell beside it, the line that the table draws: `other` where it is wider
    /// (`CellLineConflicts::Wider`), or where it weighs more by [`weighs_more`]
    /// (`CellLineConflicts::Weighed`); else `own`.
    pub(in crate::layout) fn meeting_line(self, own: Border, other: Border) -> Border {
        let other_wins = match self.0.cell_line_conflicts {
            CellLineConflicts::Wider => other.width > own.width,
            // quirk: CellLineConflicts::Weighed (src/quirks.rs)
            CellLineConflicts::Weighed => weighs_more(&other, &own),
        };
        if other_wins { other } else { own }
    }

    /// The cell spacing `spacing` of a table of fixed layout, where its columns take the widths
    /// of their cells with the spacing beside them (`SpacedColumns::CellWidths`). `None` where
    /// they keep the grid's widths.
    pub(in crate::layout) fn cell_width_spacing<T>(self, spacing: Option<T>) -> Option<T> {
        match self.0.spaced_columns {
            SpacedColumns::Grid => None,
            // quirk: SpacedColumns::CellWidths (src/quirks.rs)
            SpacedColumns::CellWidths => spacing,
        }
    }

    /// Where the rows of a table in a document of the rules `rules` take their alignment from:
    /// the table's alone (`OwnRowAlignment::Ignored`), or, where the target takes the mode's
    /// rule (`OwnRowAlignment::ByMode`), the first row's own from `FIRST_ROW_ALIGNMENT_MODE` on
    /// and each row's own before it.
    pub(in crate::layout) fn row_alignment_source(self, rules: ModeRules) -> RowAlignmentSource {
        match self.0.own_row_alignment {
            OwnRowAlignment::Ignored => RowAlignmentSource::Table,
            // quirk: OwnRowAlignment::ByMode (src/quirks.rs)
            OwnRowAlignment::ByMode if rules.takes_first_row_alignment() => {
                RowAlignmentSource::FirstRow
            }
            OwnRowAlignment::ByMode => RowAlignmentSource::EachRow,
        }
    }

    /// How the least width of a cell over several columns counts in its columns' least widths,
    /// where it passes what the columns ask for together by `beyond` (less than zero where it
    /// lies below): it counts (`SpanLeastWidth::Spread`), or, where the target leaves a small
    /// excess out (`Allowance`), the columns take their asked widths where it passes them by
    /// `SPAN_LEAST_WIDTH_ALLOWANCE` or less and it counts where it passes them by more.
    pub(in crate::layout) fn span_least(self, beyond: Length) -> SpanLeast {
        match self.0.span_least_width {
            // quirk: SpanLeastWidth::Allowance (src/quirks.rs)
            SpanLeastWidth::Allowance
                if beyond > Length::ZERO && beyond <= params::SPAN_LEAST_WIDTH_ALLOWANCE =>
            {
                SpanLeast::AskedWidths
            }
            SpanLeastWidth::Spread | SpanLeastWidth::Allowance => SpanLeast::Counts,
        }
    }

    /// How the least width of a cell over several columns that all ask for a percent counts in
    /// their least widths, where it passes them together: in proportion to their percents,
    /// rounded up, where it passes what they ask for together, else as what they lack
    /// (`PercentSpanLeast::WhatTheyLack`); or, for a cell that its columns hold or that passes
    /// the room's cap, not before the fit, which the cell's shares widen afterwards, and for
    /// every other cell each column's share rounded up, with the twips that the shares pass the
    /// cell's least width by taken back from the last column in a cell where a column at its
    /// widest so far is narrower than its share (`SharesPaidRightThenLeft`).
    pub(in crate::layout) const fn percent_least(self) -> PercentLeast {
        match self.0.percent_span_least {
            PercentSpanLeast::WhatTheyLack => PercentLeast::WhatTheyLack,
            // quirk: PercentSpanLeast::SharesPaidRightThenLeft (src/quirks.rs)
            PercentSpanLeast::SharesPaidRightThenLeft => PercentLeast::RoundedSharesOrAfterTheFit,
        }
    }

    /// The columns that pay when column `short` of a table of automatic layout of `count`
    /// columns widens after the fit to its share of the least width of a cell over several
    /// columns that all ask for a percent and waits for the fit
    /// (`PercentLeast::RoundedSharesOrAfterTheFit`): the columns after `short` to the table's end
    /// in order, as moving its right edge takes them, and then the columns before it in equal
    /// parts (`PercentSpanLeast::SharesPaidRightThenLeft`). `None` where every such cell counts
    /// in its columns' least widths before the fit instead.
    pub(in crate::layout) fn percent_span_payers(
        self,
        short: usize,
        count: usize,
    ) -> Option<ShortfallPayers> {
        match self.0.percent_span_least {
            PercentSpanLeast::WhatTheyLack => None,
            // quirk: PercentSpanLeast::SharesPaidRightThenLeft (src/quirks.rs)
            PercentSpanLeast::SharesPaidRightThenLeft => Some(ShortfallPayers {
                in_order: short + 1..count.max(short + 1),
                equally: 0..short,
            }),
        }
    }

    /// How the widest line of the text of a cell over several columns that asks for `ask`
    /// counts toward its columns' widest widths: it grows them (`SpanWidest::Text`), or, where
    /// the target counts the cell as a cell of one column (`AsCells`), it counts nowhere in a
    /// cell that asks for twips, and also in the columns that ask for a width in a cell that
    /// asks for nothing; a cell that asks for a percent keeps `Text`'s rule. Where it grows
    /// them, each column's share of its excess is rounded as `span_share` says.
    pub(in crate::layout) fn span_text(self, ask: SpanAsk) -> SpanText {
        let share = self.span_share();
        match (self.0.span_widest, ask) {
            (SpanWidest::Text, _) | (SpanWidest::AsCells, SpanAsk::Percent) => {
                SpanText::Grows(share)
            }
            // quirk: SpanWidest::AsCells (src/quirks.rs)
            (SpanWidest::AsCells, SpanAsk::Twips) => SpanText::Nowhere,
            (SpanWidest::AsCells, SpanAsk::Nothing) => SpanText::GrowsAsked(share),
        }
    }

    /// In which order the bounds of the cells over several columns count in their columns: the
    /// widest lines of the text of all cells, then their least widths
    /// (`SpanBoundsOrder::WidestFirst`); or each cell in turn in the order of the rows, with its
    /// width in twips, its least width and its widest line (`InRowOrder`), where a least width
    /// that passes what the columns ask for together raises their widths before the widest line
    /// is shared in proportion to them.
    pub(in crate::layout) const fn span_order(self) -> SpanOrder {
        match self.0.span_bounds_order {
            SpanBoundsOrder::WidestFirst => SpanOrder::WidestFirst,
            // quirk: SpanBoundsOrder::InRowOrder (src/quirks.rs)
            SpanBoundsOrder::InRowOrder => SpanOrder::InRowOrder,
        }
    }

    /// How each column of a cell over several columns rounds its share of the cell's least
    /// width, of the widest line of its text and of the width in twips that it asks for: the
    /// widest line's to the nearest unit of the display list and the others in whole twips by the
    /// largest fractions (`SpanShareRounding::Unit`), or each to the nearest twip, with the twips
    /// that the shares lack given one per column from the first and those that they pass the
    /// whole by kept (`NearestTwip`).
    pub(in crate::layout) const fn span_share(self) -> SpanShare {
        match self.0.span_share_rounding {
            SpanShareRounding::Unit => SpanShare::Nearest,
            // quirk: SpanShareRounding::NearestTwip (src/quirks.rs)
            SpanShareRounding::NearestTwip => SpanShare::NearestTwip,
        }
    }

    /// How far the widest line of a cell over several columns may pass what its columns ask for
    /// together and leave them as they are: not at all (`SpanWidestAllowance::Spreads`), or by
    /// `SPAN_LEAST_WIDTH_ALLOWANCE`, as its least width may (`Allowance`).
    pub(in crate::layout) const fn span_text_allowance(self) -> Length {
        match self.0.span_widest_allowance {
            SpanWidestAllowance::Spreads => Length::ZERO,
            // quirk: SpanWidestAllowance::Allowance (src/quirks.rs)
            SpanWidestAllowance::Allowance => params::SPAN_LEAST_WIDTH_ALLOWANCE,
        }
    }

    /// How a table of automatic layout shares the width that it fits its columns to out among
    /// them where their widest widths add up to less, each in proportion to its widest width:
    /// each share cut down to whole twips with the twips left to the largest fractions
    /// (`ColumnStretchShares::LargestFractions`), or each to the nearest twip with the twips
    /// left given or taken back one per column from the first (`NearestFromFirst`).
    pub(in crate::layout) const fn stretch_shares(self) -> TwipShares {
        match self.0.column_stretch_shares {
            ColumnStretchShares::LargestFractions => TwipShares::LargestRemainder,
            // quirk: ColumnStretchShares::NearestFromFirst (src/quirks.rs)
            ColumnStretchShares::NearestFromFirst => TwipShares::NearestFromFirst,
        }
    }

    /// The cell spacing of a row whose own spacing is `own` (from `w:trPr`, else `w:tblPrEx`) in
    /// a table whose spacing is `table`: the table's (`OwnRowSpacing::Ignored`), or the row's own
    /// where it has one (`OwnRowSpacing::EachRow`).
    pub(in crate::layout) fn row_spacing<T>(self, own: Option<T>, table: Option<T>) -> Option<T> {
        match self.0.own_row_spacing {
            OwnRowSpacing::Ignored => table,
            // quirk: OwnRowSpacing::EachRow (src/quirks.rs)
            OwnRowSpacing::EachRow => own.or(table),
        }
    }

    /// The table's own top and bottom lines, `lines`, with which each page's part of a table
    /// with cell spacing opens at a page's top and closes at a page's foot where the table goes
    /// on to another page, as a table of its own (`SpacedTableBreaks::AroundPagePart`); either
    /// is `None` where the table has no such line. `None` where the target draws the table's
    /// outline around the whole table only.
    pub(in crate::layout) fn page_part_lines(
        self,
        lines: (Option<Border>, Option<Border>),
    ) -> Option<(Option<Border>, Option<Border>)> {
        match self.0.spaced_table_breaks {
            SpacedTableBreaks::AroundTable => None,
            // quirk: SpacedTableBreaks::AroundPagePart (src/quirks.rs)
            SpacedTableBreaks::AroundPagePart => Some(lines),
        }
    }

    /// Whether a part of a row that splits that a page's foot ends draws below it the line of a
    /// row that ends a page, as below the table's last row, and keeps that line's room
    /// (`SplitPartFoot::PageFoot`), rather than the row's own bottom line.
    pub(in crate::layout) fn split_parts_page_foot(self) -> bool {
        match self.0.split_part_foot {
            SplitPartFoot::RowBottom => false,
            // quirk: SplitPartFoot::PageFoot (src/quirks.rs)
            SplitPartFoot::PageFoot => true,
        }
    }

    /// Whether two tables in the flow whose second follows the first with no paragraph between
    /// them lay out as one table where they take the same table style
    /// (`TouchingTables::OneStyleJoined`), rather than as two tables.
    pub(in crate::layout) fn joins_touching_tables(self) -> bool {
        match self.0.touching_tables {
            TouchingTables::Apart => false,
            // quirk: TouchingTables::OneStyleJoined (src/quirks.rs)
            TouchingTables::OneStyleJoined => true,
        }
    }

    /// Whether a paragraph with `w:pageBreakBefore` at the start of a table row after the first
    /// puts that row on a new page (`RowPageBreaks::RowStarts`), rather than only at the start
    /// of the table.
    pub(in crate::layout) fn breaks_before_rows(self) -> bool {
        match self.0.row_page_breaks {
            RowPageBreaks::FirstRowOnly => false,
            // quirk: RowPageBreaks::RowStarts (src/quirks.rs)
            RowPageBreaks::RowStarts => true,
        }
    }

    /// The margin of a left or right side of a cell that no cell, row, table or table style
    /// sets, where the target gives such a side the default margin and places the cell as one
    /// whose margins are set (`UnsetCellMargins::DefaultSides`). `None` where the side has no
    /// margin and the text starts after the cell's left line.
    pub(in crate::layout) fn unset_side_margin(self) -> Option<Length> {
        match self.0.unset_cell_margins {
            UnsetCellMargins::AfterLeftLine => None,
            // quirk: UnsetCellMargins::DefaultSides (src/quirks.rs)
            UnsetCellMargins::DefaultSides => Some(params::UNSET_SIDE_MARGIN),
        }
    }

    /// A table's first cell `cell`, with cell spacing (`spaced`) or without, where an explicit
    /// indent, or a floating table's frame edge, fixes the start of that cell's text: with
    /// spacing under `TableIndent::SpacedTextStart` only. `None` where the indent fixes the grid
    /// instead.
    pub(in crate::layout) fn fixed_text_start<T>(self, cell: T, spaced: bool) -> Option<T> {
        // quirk: TableIndent::SpacedTextStart (src/quirks.rs)
        self.0.table_indent.fixes_text_start(spaced).then_some(cell)
    }

    /// The alignment across of a floating table that its alignment across `aligned`
    /// (`w:tblpXSpec`) or its offset across `offset` (`w:tblpX`) gives: the alignment, else, where
    /// the target reads an offset of 0, -4, -8, -12 or -16 twips as an alignment
    /// (`FloatingOffsetCodes::Alignments`), the alignment of that offset, an absent offset
    /// counting as 0. `None` for a table placed at an offset.
    pub(in crate::layout) fn across_align(
        self,
        aligned: Option<Align>,
        offset: Option<Length>,
    ) -> Option<Align> {
        aligned.or_else(|| match self.0.floating_offset_codes {
            FloatingOffsetCodes::Offsets => None,
            // quirk: FloatingOffsetCodes::Alignments (src/quirks.rs)
            FloatingOffsetCodes::Alignments => offset_code_align(offset.unwrap_or(Length::ZERO)),
        })
    }

    /// The indent `indent` of a floating table placed at an offset across, or aligned at the
    /// start of its frame, before the edge-aligned mode, where the target starts the table's
    /// first cell's text where an explicit indent of the place plus that indent would start it
    /// (`FloatingOffsetText::AtPlace`). `None` where a set indent starts that text at the place
    /// and the first grid line lies there without one (`FloatingOffsetText::IndentSet`).
    pub(in crate::layout) fn offset_indent<T>(self, indent: impl FnOnce() -> T) -> Option<T> {
        match self.0.floating_offset_text {
            FloatingOffsetText::IndentSet => None,
            // quirk: FloatingOffsetText::AtPlace (src/quirks.rs)
            FloatingOffsetText::AtPlace => Some(indent()),
        }
    }

    /// Half the first cell's left line in whole twips, `whole`, where an explicit indent or a
    /// floating table's frame edge fixes the first cell's text start, or where the text beside a
    /// floating table at its frame's start wraps from half that line in, and the target rounds
    /// that half up to a whole twip (`IndentLineRoom::UpToTwip`). `None` where it takes exactly
    /// half the line.
    pub(in crate::layout) fn whole_twip_line_half<T>(self, whole: impl FnOnce() -> T) -> Option<T> {
        match self.0.indent_line_room {
            IndentLineRoom::Exact => None,
            // quirk: IndentLineRoom::UpToTwip (src/quirks.rs)
            IndentLineRoom::UpToTwip => Some(whole()),
        }
    }

    /// The widths in whole twips of the percent columns of a table of automatic layout that also
    /// has other columns, in their order, whose preferred widths take `fiftieths` of a whole of
    /// `whole` each of the table's `table_twips`: each share rounded to the nearest twip, a half
    /// up, and where the target keeps the rounded total of the shares
    /// (`PercentCellRounding::SpreadFromFirst`), that total less the sum of the rounded shares
    /// given out one twip per column from the first.
    pub(in crate::layout) fn percent_twips(
        self,
        table_twips: i64,
        fiftieths: &[i64],
        whole: i64,
    ) -> Vec<i64> {
        let share = |part: i64| div_round(table_twips.saturating_mul(part), whole);
        let each: Vec<i64> = fiftieths.iter().map(|&part| share(part)).collect();
        match self.0.percent_cell_rounding {
            PercentCellRounding::EachCell => each,
            // quirk: PercentCellRounding::SpreadFromFirst (src/quirks.rs)
            PercentCellRounding::SpreadFromFirst => {
                let residual = share(fiftieths.iter().sum()) - each.iter().sum::<i64>();
                spread_from_first(each, residual)
            }
        }
    }

    /// The widths that `fit` gives the other columns of a table of automatic layout with a
    /// preferred width beside its percent columns, as the columns of a table without percent
    /// columns share the table's width, where the target shares the rest so
    /// (`PercentRest::AsWithoutPercent`). `None` where each column takes its part of the rest in
    /// proportion to what it asks for.
    pub(in crate::layout) fn rest_without_percent<T>(
        self,
        fit: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        match self.0.percent_rest {
            PercentRest::ByAsked => None,
            // quirk: PercentRest::AsWithoutPercent (src/quirks.rs)
            PercentRest::AsWithoutPercent => fit(),
        }
    }

    /// How much of the room of its columns the outer left line of a left-to-right table of
    /// automatic layout takes from mode 15: `exact`, the half by which its first column edge lies
    /// right of its indent, or `whole`, that half rounded up to whole twips as the right line's
    /// half is, where the target rounds it so (`LeftLineRoom::UpToTwip`).
    pub(in crate::layout) fn left_line_room(self, exact: Length, whole: Length) -> Length {
        match self.0.left_line_room {
            LeftLineRoom::Exact => exact,
            // quirk: LeftLineRoom::UpToTwip (src/quirks.rs)
            LeftLineRoom::UpToTwip => whole,
        }
    }

    /// How the columns of a table of automatic layout whose every column asks for a percent, the
    /// percents adding up to less than 100%, share its width in whole twips.
    pub(in crate::layout) fn widened_percent_twips(self) -> TwipShares {
        match self.0.widened_percent_twips {
            WidenedPercentTwips::DownFromLast => TwipShares::DownFromLast,
            // quirk: WidenedPercentTwips::DownFromFirst (src/quirks.rs)
            WidenedPercentTwips::DownFromFirst => TwipShares::DownFromFirst,
            // quirk: WidenedPercentTwips::NearestFromFirst (src/quirks.rs)
            WidenedPercentTwips::NearestFromFirst => TwipShares::NearestFromFirst,
            // quirk: WidenedPercentTwips::LargestRemainder (src/quirks.rs)
            WidenedPercentTwips::LargestRemainder => TwipShares::LargestRemainder,
            // quirk: WidenedPercentTwips::NearestEdgesLastDown (src/quirks.rs)
            WidenedPercentTwips::NearestEdgesLastDown => TwipShares::NearestEdgesLastDown,
            // quirk: WidenedPercentTwips::DownEdgesLastNearest (src/quirks.rs)
            WidenedPercentTwips::DownEdgesLastNearest => TwipShares::DownEdgesLastNearest,
            // quirk: WidenedPercentTwips::WholeFiftieths (src/quirks.rs)
            WidenedPercentTwips::WholeFiftieths => TwipShares::WholeFiftieths,
            // quirk: WidenedPercentTwips::FiftiethsMadeUpFromFirst (src/quirks.rs)
            WidenedPercentTwips::FiftiethsMadeUpFromFirst => TwipShares::FiftiethsMadeUpFromFirst,
        }
    }

    /// How the percent columns of a table of automatic layout share the rest of the table's
    /// width beside the least widths of its other columns, where they ask for more than that
    /// rest, in whole twips.
    pub(in crate::layout) fn narrowed_percent_twips(self) -> TwipShares {
        match self.0.narrowed_percent_twips {
            NarrowedPercentTwips::LargestRemainder => TwipShares::LargestRemainder,
            // quirk: NarrowedPercentTwips::WholeFiftiethsSpareToAll (src/quirks.rs)
            NarrowedPercentTwips::WholeFiftiethsSpareToAll => TwipShares::WholeFiftiethsSpareToAll,
        }
    }

    /// What a column of a table of automatic layout that asked for `ask` asks for after its
    /// next cell down, `cell`: a cell that asks for a width keeps the larger width, and where
    /// the target counts the cells that ask for nothing only below the column's first such cell
    /// (`TwipsAskRows::BelowFirstTwips`), that first cell sets the widening back to none; a
    /// cell that asks for nothing widens it to its content's width.
    pub(in crate::layout) fn column_ask(self, ask: ColumnAsk, cell: AskedCell) -> ColumnAsk {
        match cell {
            AskedCell::Twips(width) => match (ask.twips, self.0.twips_ask_rows) {
                // quirk: TwipsAskRows::BelowFirstTwips (src/quirks.rs)
                (None, TwipsAskRows::BelowFirstTwips) => ColumnAsk {
                    twips: Some(width),
                    widening: Length::ZERO,
                },
                (twips, _) => ColumnAsk {
                    twips: Some(twips.map_or(width, |twips| twips.max(width))),
                    ..ask
                },
            },
            AskedCell::Nothing(width) => ColumnAsk {
                widening: ask.widening.max(width),
                ..ask
            },
        }
    }

    /// The preferred width that a table of automatic layout without one takes, from its implied
    /// width `implied` (`None` for a table without percent cells): none, so that it is as wide
    /// as its columns (`ImpliedTableWidth::Columns`), or its implied width (`Implied`).
    pub(in crate::layout) const fn implied_table_width(
        self,
        implied: Option<Length>,
    ) -> Option<Length> {
        match self.0.implied_table_width {
            ImpliedTableWidth::Columns => None,
            // quirk: ImpliedTableWidth::Implied (src/quirks.rs)
            ImpliedTableWidth::Implied => implied,
        }
    }

    /// The largest width that a table in a cell, of automatic layout without a width in twips,
    /// gives the cell that holds it: `asked`, the sum of the widths that its columns ask for
    /// (`NestedPercentWidth::AskedWidths`), or, where its cells ask for a percent, its implied
    /// width with no room to cap it, which `implied` gives (`Implied`).
    pub(in crate::layout) fn nested_percent_width(
        self,
        asked: Length,
        implied: impl FnOnce() -> Option<Length>,
    ) -> Length {
        match self.0.nested_percent_width {
            NestedPercentWidth::AskedWidths => asked,
            // quirk: NestedPercentWidth::Implied (src/quirks.rs)
            NestedPercentWidth::Implied => implied().unwrap_or(asked),
        }
    }

    /// The whole, in fiftieths of a percent, that a table's percents are of when it takes its
    /// implied width and every column asks for a percent, the percents summing to `sum`, less
    /// than `full` (100%): `sum` (`ImpliedPercentWhole::SumOfPercents`) or `full`
    /// (`HundredPercent`).
    pub(in crate::layout) const fn all_percent_whole(self, sum: i64, full: i64) -> i64 {
        match self.0.implied_percent_whole {
            ImpliedPercentWhole::SumOfPercents => sum,
            // quirk: ImpliedPercentWhole::HundredPercent (src/quirks.rs)
            ImpliedPercentWhole::HundredPercent => full,
        }
    }

    /// Where the clip of a cell in a row of exact height, when `exact` holds, or in another row
    /// opens among the cell's content: at its first block (`CellClipStart::FirstBlock`, and
    /// `FirstParagraph` in a row of exact height), or after its lead (`FirstParagraph`).
    pub(in crate::layout) const fn clip_opening(self, exact: bool) -> ClipOpening {
        match self.0.cell_clip_start {
            CellClipStart::FirstBlock => ClipOpening::FirstBlock,
            // quirk: CellClipStart::FirstParagraph (src/quirks.rs)
            CellClipStart::FirstParagraph if exact => ClipOpening::FirstBlock,
            CellClipStart::FirstParagraph => ClipOpening::AfterLead,
        }
    }

    /// The shading that a cell of a nested table takes from `held`, the shading of the cell
    /// that holds its table, where its own shading and its table style give it none: `held`
    /// (`NestedCellFill::HoldingCell`), or none (`OwnOnly`).
    pub(in crate::layout) fn held_shading<T>(self, held: Option<T>) -> Option<T> {
        match self.0.nested_cell_fill {
            NestedCellFill::OwnOnly => None,
            // quirk: NestedCellFill::HoldingCell (src/quirks.rs)
            NestedCellFill::HoldingCell => held,
        }
    }

    /// How much of a column's spacing part `spacing` a table's implied width counts outside the
    /// column's percent, to add back once for the table: none, the spacing part staying in the
    /// column's widths (`ImpliedWidthSpacing::InColumns`), or all of it (`OutsidePercents`).
    pub(in crate::layout) const fn implied_outside_spacing(self, spacing: Length) -> Length {
        match self.0.implied_width_spacing {
            ImpliedWidthSpacing::InColumns => Length::ZERO,
            // quirk: ImpliedWidthSpacing::OutsidePercents (src/quirks.rs)
            ImpliedWidthSpacing::OutsidePercents => spacing,
        }
    }

    /// Whether a table of fixed layout with an explicit width takes its columns from what the
    /// parts of its rows ask for, with column floors and the rounding residual given one twip to
    /// each column from the first on (`FixedTableColumns::RowNeeds`), rather than from its saved
    /// grid and the cells of one column.
    pub(in crate::layout) fn fixed_columns_from_rows(self) -> bool {
        match self.0.fixed_table_columns {
            FixedTableColumns::SavedGrid => false,
            // quirk: FixedTableColumns::RowNeeds (src/quirks.rs)
            FixedTableColumns::RowNeeds => true,
        }
    }

    /// Whether the vertical lines of a right-to-left table in the text at its leading edge lie on
    /// the device grid as the mirror of a table from the left, from the grid line at its far end
    /// (`RightToLeftTableLineDots::FromTrailingLineInColumnParts`), rather than as in a table
    /// from the left (`AsFromLeft`).
    pub(in crate::layout) const fn mirrors_right_to_left_line_dots(self) -> bool {
        match self.0.right_to_left_table_line_dots {
            RightToLeftTableLineDots::AsFromLeft => false,
            // quirk: RightToLeftTableLineDots::FromTrailingLineInColumnParts (src/quirks.rs)
            RightToLeftTableLineDots::FromTrailingLineInColumnParts => true,
        }
    }

    /// How far the target draws the outline and the cells' boxes of a left-aligned table with
    /// cell spacing whose cells run from left to right from their exact places
    /// ([`SpacedLineOrigin`]): by what the rounding to its line dot moves the edge (`rounding`,
    /// the exact edge less its dot), or not at all.
    pub(in crate::layout) fn spaced_line_shift(self, rounding: Option<Length>) -> Length {
        match self.0.spaced_line_origin {
            SpacedLineOrigin::ExactEdge => Length::ZERO,
            // quirk: SpacedLineOrigin::LineDot (src/quirks.rs)
            SpacedLineOrigin::LineDot => -rounding.unwrap_or(Length::ZERO),
        }
    }

    /// Whether a left-aligned right-to-left table nested in a cell lays its vertical lines on the
    /// device grid as the mirror of a table from the left, from mode 15 from an origin left of
    /// its far grid line by half the line between cells ([`NestedRightToLeftLineDots`]), rather
    /// than as in a table from the left.
    pub(in crate::layout) const fn mirrors_nested_line_dots(self) -> bool {
        match self.0.nested_right_to_left_line_dots {
            NestedRightToLeftLineDots::AsFromLeft => false,
            // quirk: NestedRightToLeftLineDots::MirroredFromInsideHalf (src/quirks.rs)
            NestedRightToLeftLineDots::MirroredFromInsideHalf => true,
        }
    }

    /// The dot that the column edge of a table nested in a cell takes as the dot from which the
    /// table draws its vertical lines ([`NestedEdgeHalves`]): the dot of the cell's text edge,
    /// which the cell's text lines start from (`text_dot`, `None` outside an upright cell), or
    /// `None` where the target takes it as the column edge of a table in the text without the
    /// halves of `TableEdgeHalves`.
    pub(in crate::layout) fn nested_edge_dot(
        self,
        text_dot: impl FnOnce() -> Option<Length>,
    ) -> Option<Length> {
        match self.0.nested_edge_halves {
            NestedEdgeHalves::HalfDown => None,
            // quirk: NestedEdgeHalves::CellTextParts (src/quirks.rs)
            NestedEdgeHalves::CellTextParts => text_dot(),
        }
    }

    /// What `lines` gives from the cells of a right-to-left table, how far it lies from its place
    /// from the edge-aligned mode on, where the target places it by the lines of its first and
    /// last cell (`RightToLeftEdge::LeadingAndInside`): in the text at its leading edge, in by
    /// half the first cell's line at the leading edge plus half the last cell's line that the
    /// file calls left; floating at an offset, left by half the last cell's line alone. `None`
    /// where it lies by half the line between its first two cells, as a table from the left
    /// does.
    pub(in crate::layout) fn leading_and_inside<T>(self, lines: impl FnOnce() -> T) -> Option<T> {
        match self.0.right_to_left_edge {
            RightToLeftEdge::BetweenCells => None,
            // quirk: RightToLeftEdge::LeadingAndInside (src/quirks.rs)
            RightToLeftEdge::LeadingAndInside => Some(lines()),
        }
    }

    /// What `from_cells` gives from the bottom lines of every cell above a cell below several
    /// cells, the room of the line between the two rows or the parts in which it is drawn, where
    /// each cell above draws its own bottom line along its width (`RowLineRoom::CellsAbove`).
    /// `None` where the cell takes the line of the cell above its first grid column.
    pub(in crate::layout) fn cells_above<T>(self, from_cells: impl FnOnce() -> T) -> Option<T> {
        match self.0.row_line_room {
            RowLineRoom::FirstColumn => None,
            // quirk: RowLineRoom::CellsAbove (src/quirks.rs)
            RowLineRoom::CellsAbove => Some(from_cells()),
        }
    }

    /// The room `room` of the line above a cell that goes on with a merged cell, which its row
    /// takes where the target gives it the room of the undrawn line (`MergedTopRoom::UndrawnLine`).
    /// `None` where it takes no room.
    pub(in crate::layout) fn merged_top_room<T>(self, room: T) -> Option<T> {
        match self.0.merged_top_room {
            MergedTopRoom::NoRoom => None,
            // quirk: MergedTopRoom::UndrawnLine (src/quirks.rs)
            MergedTopRoom::UndrawnLine => Some(room),
        }
    }

    /// The lines that `sides` gives the own box of a cell in a table with cell spacing, where
    /// the target draws each side that the cell does not set with the table's inside line of
    /// that side's direction, at the table's edges as well (`SpacedBoxSides::InsideLines`).
    /// `None` where such a side at the table's edge takes the table's line of that side.
    pub(in crate::layout) fn inside_box_sides<T>(self, sides: impl FnOnce() -> T) -> Option<T> {
        match self.0.spaced_box_sides {
            SpacedBoxSides::TableLines => None,
            // quirk: SpacedBoxSides::InsideLines (src/quirks.rs)
            SpacedBoxSides::InsideLines => Some(sides()),
        }
    }

    /// The fill that `first` gives a cell that goes on with a merged cell, from the merged
    /// cell's first cell, where the target draws that fill over all its rows
    /// (`MergedCellFill::FirstCell`). `None` where each row draws its own.
    pub(in crate::layout) fn first_cell_fill<T>(self, first: impl FnOnce() -> T) -> Option<T> {
        match self.0.merged_cell_fill {
            MergedCellFill::EachRow => None,
            // quirk: MergedCellFill::FirstCell (src/quirks.rs)
            MergedCellFill::FirstCell => Some(first()),
        }
    }

    /// Whether the cell is its row's first and last cell, which `ends` gives, where the row's
    /// end cells take the table's outer borders too (`RowEndBorders::RowEnds`). `None` where
    /// only the cells at the grid's edges take them.
    pub(in crate::layout) fn row_end_cells<T>(self, ends: impl FnOnce() -> T) -> Option<T> {
        match self.0.row_end_borders {
            RowEndBorders::GridEdges => None,
            // quirk: RowEndBorders::RowEnds (src/quirks.rs)
            RowEndBorders::RowEnds => Some(ends()),
        }
    }

    /// The sides that `blocks` gives a cell from a style region's borders, drawn around the
    /// region's block of cells, where the target draws them so (`StyleRegionBorders::Blocks`).
    /// `None` where each cell takes the region's borders.
    pub(in crate::layout) fn block_sides<T>(self, blocks: impl FnOnce() -> T) -> Option<T> {
        match self.0.style_region_borders {
            StyleRegionBorders::EachCell => None,
            // quirk: StyleRegionBorders::Blocks (src/quirks.rs)
            StyleRegionBorders::Blocks => Some(blocks()),
        }
    }
}

/// The content `merges` of the merged cells that a row ends or keeps open, which the target
/// aligns in their part on the page (`SplitMergeAlign::PagePart`). `None` where it aligns them
/// in their whole cell.
pub(in crate::layout) fn page_part_merges<T>(quirks: &Quirks, merges: T) -> Option<T> {
    match quirks.split_merge_align {
        SplitMergeAlign::WholeCell => None,
        // quirk: SplitMergeAlign::PagePart (src/quirks.rs)
        SplitMergeAlign::PagePart => Some(merges),
    }
}

/// The cell margin that a row of an exact height adds to it, of a cell's `top` and `bottom`
/// margins (`ExactRowMargin`).
pub(in crate::layout) fn exact_row_margin<T>(quirks: &Quirks, (top, bottom): (T, T)) -> T {
    match quirks.exact_row_margin {
        // quirk: ExactRowMargin (src/quirks.rs)
        ExactRowMargin::AddsTopMargin => top,
        ExactRowMargin::AddsBottomMargin => bottom,
    }
}

/// What `above` gives a row below header rows that repeat, which takes the room of the line
/// between it and the last header row where the target says so (`RowBelowHeaders::LastHeader`).
/// `None` where it keeps the room of the row before it in the table.
pub(in crate::layout) fn last_header_above<T>(
    quirks: &Quirks,
    above: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.row_below_headers {
        RowBelowHeaders::RowBefore => None,
        // quirk: RowBelowHeaders::LastHeader (src/quirks.rs)
        RowBelowHeaders::LastHeader => Some(above()),
    }
}

/// What `page_top` gives the part of a split row on a later page below the header rows that
/// repeat there, which takes the room of the line of a row that starts a page where the target
/// says so (`SplitPartBelowHeaders::PageTop`). `None` where it keeps the room of the line between
/// it and the row before it, as a row that moves whole there does.
pub(in crate::layout) fn split_part_page_top<T>(
    quirks: &Quirks,
    page_top: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.split_part_below_headers {
        SplitPartBelowHeaders::RowBefore => None,
        // quirk: SplitPartBelowHeaders::PageTop (src/quirks.rs)
        SplitPartBelowHeaders::PageTop => Some(page_top()),
    }
}

/// How a row with `w:cantSplit` lays out on a page that it starts and does not fit on, in a table
/// whose rows with it stay whole elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum CantSplitPage {
    /// It splits there, below the header rows that repeat there, which repeat above each part.
    SplitsBelowHeaders,
    /// It splits there, and the header rows repeat above it, or above a part of it on a later
    /// page, only where the rest of the row fits below them.
    HeadersGiveWay,
    /// It stays whole where it starts and runs over the page's foot.
    StaysWhole,
}

/// How such a row lays out, where `splits` says whether the document's mode splits it
/// (`CANT_SPLIT_PAGE_ROWS_MODE`): below the header rows in every mode, or where the target lets
/// the header rows give way to it (`CantSplitPageRows::HeadersGiveWay`), giving way from that
/// mode and staying whole below it.
pub(in crate::layout) const fn cant_split_page(quirks: &Quirks, splits: bool) -> CantSplitPage {
    match quirks.cant_split_page_rows {
        CantSplitPageRows::SplitsBelowHeaders => CantSplitPage::SplitsBelowHeaders,
        // quirk: CantSplitPageRows::HeadersGiveWay (src/quirks.rs)
        CantSplitPageRows::HeadersGiveWay if splits => CantSplitPage::HeadersGiveWay,
        CantSplitPageRows::HeadersGiveWay => CantSplitPage::StaysWhole,
    }
}

/// The left and right x of a cell's fill that `inside` gives inside its side lines, where the
/// target fills a cell so (`CellFillSides::InsideLines`). `None` where it fills between the
/// grid lines.
pub(in crate::layout) fn fill_inside_lines<T>(
    quirks: &Quirks,
    inside: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.cell_fill_sides {
        CellFillSides::GridLines => None,
        // quirk: CellFillSides::InsideLines (src/quirks.rs)
        CellFillSides::InsideLines => Some(inside()),
    }
}

/// The second fills of a filled cell, one over each of its text lines, which `lines` gives,
/// where the target fills the cell again over each line after its own fill
/// (`CellLineFills::EachLine`). None where it fills the cell once.
pub(in crate::layout) fn cell_line_fills<T>(
    quirks: &Quirks,
    lines: impl FnOnce() -> Vec<T>,
) -> Vec<T> {
    match quirks.cell_line_fills {
        CellLineFills::CellOnly => Vec::new(),
        // quirk: CellLineFills::EachLine (src/quirks.rs)
        CellLineFills::EachLine => lines(),
    }
}

/// A cell fill's top or bottom at `place`: moved to the nearest device dot by `snap` where the
/// target puts it there (`CellFillRows::WholeDots`), else the place itself.
pub(in crate::layout) fn fill_row_edge(
    quirks: &Quirks,
    place: Length,
    snap: impl FnOnce(Length) -> Length,
) -> Length {
    match quirks.cell_fill_rows {
        CellFillRows::Exact => place,
        // quirk: CellFillRows::WholeDots (src/quirks.rs)
        CellFillRows::WholeDots => snap(place),
    }
}

/// The fill of the band of a filled cell's top margin, for a cell that continues a merged region
/// from the row above (`merged_above`) or not: where the target paints the band of such a cell
/// in the cell's own fill (`PartTopBand::OwnFill`), `own`, which may be none; else the fill that
/// the cell draws, `drawn`, which is the region's first cell's where the region takes it.
pub(in crate::layout) fn top_band_fill<T>(
    quirks: &Quirks,
    merged_above: bool,
    drawn: Option<T>,
    own: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.part_top_band {
        // quirk: PartTopBand::OwnFill (src/quirks.rs)
        PartTopBand::OwnFill if merged_above => own(),
        PartTopBand::RegionFill | PartTopBand::OwnFill => drawn,
    }
}

/// Where a filled cell's fill starts in a row whose lines start at `top` and whose content
/// starts at `inner`: at `top` for a cell that continues a merged region from the row above
/// (`merged_above`), which draws no line there, where it is on the same page as the cell above
/// it (`joined_above`), and also at the top of a page where the target fills it so
/// (`PartTopBand::RegionFill`); else at `inner`, below the row's top line, as a cell of its own.
pub(in crate::layout) fn fill_top(
    quirks: &Quirks,
    (merged_above, joined_above): (bool, bool),
    (top, inner): (Length, Length),
) -> Length {
    let from_top = match quirks.part_top_band {
        PartTopBand::RegionFill => merged_above,
        // quirk: PartTopBand::OwnFill (src/quirks.rs)
        PartTopBand::OwnFill => joined_above,
    };
    if from_top { top } else { inner }
}

/// The bands of the top margins of a part of a row that splits between pages, `bands`, where the
/// target paints them as in a whole row (`PartTopBand::OwnFill`). `None` where a part paints
/// none.
pub(in crate::layout) fn part_top_bands<T>(quirks: &Quirks, bands: T) -> Option<T> {
    match quirks.part_top_band {
        PartTopBand::RegionFill => None,
        // quirk: PartTopBand::OwnFill (src/quirks.rs)
        PartTopBand::OwnFill => Some(bands),
    }
}

/// The top and the bottom of the band of a filled cell's top margin, for a cell that continues
/// a merged region from the row above (`merged_above`) on the same page (`joined_above`) or
/// not: `below_margin`, from the content's top down by the margin, for a cell that continues no
/// region, or, where the target paints it from the cell's top line
/// (`CellTopBand::FromLineEdge`), `from_line`, from the line's drawn lower edge, for each cell
/// that has a top line of its own, also one that continues a region at the top of a page, and
/// else `below_margin` for a cell that joins no cell above. `None` where the target paints no
/// band.
pub(in crate::layout) fn top_band_rows(
    quirks: &Quirks,
    (merged_above, joined_above): (bool, bool),
    below_margin: impl FnOnce() -> Option<(Length, Length)>,
    from_line: impl FnOnce() -> Option<(Length, Length)>,
) -> Option<(Length, Length)> {
    match quirks.cell_top_band {
        CellTopBand::BelowMargin => (!merged_above).then(below_margin).flatten(),
        // quirk: CellTopBand::FromLineEdge (src/quirks.rs)
        CellTopBand::FromLineEdge if joined_above => None,
        CellTopBand::FromLineEdge => match from_line() {
            Some((top, bottom)) => (top < bottom).then_some((top, bottom)),
            None => below_margin(),
        },
    }
}

/// The open merged cell `open` whose lines move from its aligned top, each by its own place,
/// where the target moves them so (`MergedCellLines::FromAlignedTop`). `None` where they move
/// as one block.
pub(in crate::layout) fn lines_from_aligned_top<T>(quirks: &Quirks, open: T) -> Option<T> {
    match quirks.merged_cell_lines {
        MergedCellLines::MovedAsBlock => None,
        // quirk: MergedCellLines::FromAlignedTop (src/quirks.rs)
        MergedCellLines::FromAlignedTop => Some(open),
    }
}

/// The room `room` of a centered or bottom-aligned page, which the next pass lays the page out
/// at the move of, so that each line takes the dot of its own moved place, where the target
/// places such a page's lines so (`AlignedPageLines::FromAlignedTop`). `None` where the page,
/// laid out from its top, moves down as one.
pub(in crate::layout) fn page_laid_out_at_move<T>(quirks: &Quirks, room: T) -> Option<T> {
    match quirks.aligned_page_lines {
        AlignedPageLines::MovedAsBlock => None,
        // quirk: AlignedPageLines::FromAlignedTop (src/quirks.rs)
        AlignedPageLines::FromAlignedTop => Some(room),
    }
}

/// The list `list` of a cell's last paragraph whose automatic space after stays at the cell's
/// end, where the target keeps it (`CellEndListSpace::Kept`). `None` where it drops it.
pub(in crate::layout) fn kept_list_space<T>(quirks: &Quirks, list: Option<T>) -> Option<T> {
    match quirks.cell_end_list_space {
        CellEndListSpace::Dropped => None,
        // quirk: CellEndListSpace::Kept (src/quirks.rs)
        CellEndListSpace::Kept => list,
    }
}

/// Whether a row of a nested table fits by its minimum height, which `fits` gives, where such
/// a row moves whole when its minimum does not fit, as a row of the body does
/// (`NestedRowMinimum::MovesWhole`). `None` where it splits wherever it stands.
pub(in crate::layout) fn whole_nested_rows<T>(
    quirks: &Quirks,
    fits: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.nested_row_minimum {
        NestedRowMinimum::Splits => None,
        // quirk: NestedRowMinimum::MovesWhole (src/quirks.rs)
        NestedRowMinimum::MovesWhole => Some(fits()),
    }
}

/// How far below the top of the line that closes a part of a table in a cell, whose room is
/// `room`, the cell's part that a page ends there ends: that room, where the line is drawn as at
/// the foot of a page of the body (`NestedPartFoot::BelowLine`). `None` where the cell's part
/// ends at the top of the bottom lines of the inner table's last row on the page.
pub(in crate::layout) fn nested_part_foot(quirks: &Quirks, room: Length) -> Option<Length> {
    match quirks.nested_part_foot {
        NestedPartFoot::OnLine => None,
        // quirk: NestedPartFoot::BelowLine (src/quirks.rs)
        NestedPartFoot::BelowLine => Some(room),
    }
}

/// What lies above a row of a table in a cell, or a later part of such a row that splits, that
/// starts the cell's part on a later page: `start`, the lines of a row that starts a page, where
/// the target draws them there (`NestedPartTop::TableTop`). `None` where the row meets the row
/// before it.
pub(in crate::layout) fn nested_part_top<T>(
    quirks: &Quirks,
    start: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.nested_part_top {
        NestedPartTop::RowBefore => None,
        // quirk: NestedPartTop::TableTop (src/quirks.rs)
        NestedPartTop::TableTop => Some(start()),
    }
}

/// How far the content of a merged cell that a row carries to the next page moves there, for
/// its exact move `exact`: that move, or that move rounded to the device's dots
/// (`CarriedMergeMove::ToDot`).
pub(in crate::layout) fn carried_merge_move(
    quirks: &Quirks,
    device: &Device,
    exact: Length,
) -> Length {
    match quirks.carried_merge_move {
        CarriedMergeMove::Exact => exact,
        // quirk: CarriedMergeMove::ToDot (src/quirks.rs)
        CarriedMergeMove::ToDot => device.snap(exact),
    }
}

/// The alignment that the offset across `offset` names where small offsets stand for alignments
/// ([`XAlign::of_offset_code`]), for an offset of whole twips; else `None`.
fn offset_code_align(offset: Length) -> Option<Align> {
    let whole = offset.units() % Length::UNITS_PER_TWIP == 0;
    whole
        .then(|| XAlign::of_offset_code(offset.units() / Length::UNITS_PER_TWIP))
        .flatten()
        .map(XAlign::align)
}

/// The alignment across of a frame that its alignment across `aligned` (`w:xAlign`) or its
/// offset across `offset` (`w:x`) gives: the alignment, else, where the target reads an offset
/// of 0, -4, -8, -12 or -16 twips as an alignment (`FrameOffsetCodes::Alignments`), the
/// alignment of that offset. `None` for a frame placed at an offset or without one.
pub(in crate::layout) fn frame_across_align(
    quirks: &Quirks,
    aligned: Option<Align>,
    offset: Option<Length>,
) -> Option<Align> {
    aligned.or_else(|| match quirks.frame_offset_codes {
        FrameOffsetCodes::Offsets => None,
        // quirk: FrameOffsetCodes::Alignments (src/quirks.rs)
        FrameOffsetCodes::Alignments => offset.and_then(offset_code_align),
    })
}

/// How far a floating table placed at an offset across lies left of that offset: one twip
/// under `FloatingTableLeft::TwipLeft`, else none.
pub(in crate::layout) fn floating_table_shift_left(quirks: &Quirks) -> Length {
    match quirks.floating_table_left {
        // quirk: FloatingTableLeft::TwipLeft (src/quirks.rs)
        FloatingTableLeft::TwipLeft => Length::from_units(Length::UNITS_PER_TWIP),
        FloatingTableLeft::AtOffset => Length::ZERO,
    }
}

/// How far the text beside a floating table keeps from the table's outer grid line on one side,
/// with the table's distance from the text there `distance`: the distance alone under
/// `FloatingTableWrap::GridLines`; under `FloatingTableWrap::OuterEdges` the reach of the
/// table's lines past that grid line, `reach`, and the distance, at least
/// `params::FLOATING_TABLE_LEAST_DISTANCE`.
pub(in crate::layout) fn floating_wrap_room(
    quirks: &Quirks,
    reach: Length,
    distance: Length,
) -> Length {
    match quirks.floating_table_wrap {
        FloatingTableWrap::GridLines => distance,
        // quirk: FloatingTableWrap::OuterEdges (src/quirks.rs)
        FloatingTableWrap::OuterEdges => {
            reach + distance.max(params::FLOATING_TABLE_LEAST_DISTANCE)
        }
    }
}

/// Whether a row of an exact height that starts a page below no row of its table grows by the
/// room of its top line there less the room of the line that it meets below the row before it on
/// one page: not under `ExactPageRowTop::WithinHeight`, and so under
/// `ExactPageRowTop::LineRoomAdded`.
pub(in crate::layout) fn grows_exact_page_row(quirks: &Quirks) -> bool {
    match quirks.exact_page_row_top {
        ExactPageRowTop::WithinHeight => false,
        // quirk: ExactPageRowTop::LineRoomAdded (src/quirks.rs)
        ExactPageRowTop::LineRoomAdded => true,
    }
}

/// Whether a floating table of the body moves off an earlier floating table of its page whose box
/// with distances its own box overlaps, where one of the two may not overlap other floating
/// tables: not under `FloatingTableOverlap::AtPlace`, and right, left or down past it under
/// `FloatingTableOverlap::Moved`.
pub(in crate::layout) fn moves_overlapping_table(quirks: &Quirks) -> bool {
    match quirks.floating_table_overlap {
        FloatingTableOverlap::AtPlace => false,
        // quirk: FloatingTableOverlap::Moved (src/quirks.rs)
        FloatingTableOverlap::Moved => true,
    }
}

/// Whether a floating table that hangs on the text in the body at the offset down `down`, with
/// the top distance `above`, wraps the lines before it, in the edge-aligned mode (`edge_mode`)
/// or before it: where `down` lies below 0 under `FloatingTableUpward::BelowZero`, and under
/// `FloatingTableUpward::BelowTopDistance` where it lies below `above`, and before the
/// edge-aligned mode is not 0.
pub(in crate::layout) fn wraps_upward(
    quirks: &Quirks,
    down: Length,
    above: Length,
    edge_mode: bool,
) -> bool {
    match quirks.floating_table_upward {
        FloatingTableUpward::BelowZero => down < Length::ZERO,
        // quirk: FloatingTableUpward::BelowTopDistance (src/quirks.rs)
        FloatingTableUpward::BelowTopDistance => {
            down < Length::ZERO || (down < above && (edge_mode || down != Length::ZERO))
        }
    }
}

/// How far a floating table placed from `anchor` at an offset down lies above that offset: one
/// twip from the page or the margin under `FloatingTableTop::TwipHigher`, else none.
pub(in crate::layout) fn floating_table_rise(quirks: &Quirks, anchor: Anchor) -> Length {
    match (quirks.floating_table_top, anchor) {
        // quirk: FloatingTableTop::TwipHigher (src/quirks.rs)
        (FloatingTableTop::TwipHigher, Anchor::Page | Anchor::Margin) => {
            Length::from_units(Length::UNITS_PER_TWIP)
        }
        _ => Length::ZERO,
    }
}

/// Whether a floating table breaks across pages, which `breaks` gives from where it stands, on
/// a target whose floating tables break so (`FloatingTableBreaks::AcrossPages`). `None` where
/// they stay whole.
pub(in crate::layout) fn floating_breaks<T>(
    quirks: &Quirks,
    breaks: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.floating_table_breaks {
        FloatingTableBreaks::Whole => None,
        // quirk: FloatingTableBreaks::AcrossPages (src/quirks.rs)
        FloatingTableBreaks::AcrossPages => Some(breaks()),
    }
}

/// What `part` gives for a floating table of the body placed from the page or the margin whose
/// rows break across pages, on a target whose first part of such a table holds the rows of its
/// part in the flow, moved to the table's top (`FloatingBreakTop::FlowPartOnPage`). `None` on a
/// target whose table starts at its offset with the rows that fit below it.
pub(in crate::layout) fn floating_flow_part<T>(
    quirks: &Quirks,
    part: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.floating_break_top {
        FloatingBreakTop::AtOffset => None,
        // quirk: FloatingBreakTop::FlowPartOnPage (src/quirks.rs)
        FloatingBreakTop::FlowPartOnPage => Some(part()),
    }
}

/// The fit room of a line ([`super::line::height::LineBox::fit_room`]), which `room` measures,
/// on a target whose paragraphs take room below their last line for the faces of their lines'
/// fit (`FitRoomPlace::BelowParagraph`); else none.
pub(in crate::layout) fn fit_room(quirks: &Quirks, room: impl FnOnce() -> Length) -> Length {
    match quirks.fit_room_place {
        FitRoomPlace::Ignored => Length::ZERO,
        // quirk: FitRoomPlace::BelowParagraph (src/quirks.rs)
        FitRoomPlace::BelowParagraph => room(),
    }
}

/// The left edge of a floating drawing anchored in a table cell, `width` wide, that its place
/// puts at `x`: where the target keeps a drawing that wraps text inside its cell
/// (`CellDrawingBounds::InsideCell`) and the drawing `wraps`, moved inside the cell's `sides`,
/// the inner edges of its side lines, its left edge winning when it is wider than the cell;
/// else `x`.
pub(in crate::layout) fn cell_drawing_left(
    quirks: &Quirks,
    (x, width): (Length, Length),
    (sides, wraps): ((Length, Length), bool),
) -> Length {
    match quirks.cell_drawing_bounds {
        // quirk: CellDrawingBounds::InsideCell (src/quirks.rs)
        CellDrawingBounds::InsideCell if wraps => x.min(sides.1 - width).max(sides.0),
        CellDrawingBounds::Unbounded | CellDrawingBounds::InsideCell => x,
    }
}

/// The top of a floating drawing anchored in a table cell that its place puts at `y`: where
/// the target keeps a drawing that wraps text inside its cell
/// (`CellDrawingBounds::InsideCell`) and the drawing `wraps`, not above the cell's text top
/// `cell_top`; else `y`.
pub(in crate::layout) fn cell_drawing_top(
    quirks: &Quirks,
    y: Length,
    (cell_top, wraps): (Length, bool),
) -> Length {
    match quirks.cell_drawing_bounds {
        // quirk: CellDrawingBounds::InsideCell (src/quirks.rs)
        CellDrawingBounds::InsideCell if wraps => y.max(cell_top),
        CellDrawingBounds::Unbounded | CellDrawingBounds::InsideCell => y,
    }
}

/// Whether a floating drawing anchored in a table cell and aligned down from the margins lies
/// at the cell's text top whatever its alignment (`CellDrawingBounds::InsideCell`), rather
/// than aligned in the area of the margins.
pub(in crate::layout) const fn aligns_at_cell_top(quirks: &Quirks) -> bool {
    match quirks.cell_drawing_bounds {
        CellDrawingBounds::Unbounded => false,
        // quirk: CellDrawingBounds::InsideCell (src/quirks.rs)
        CellDrawingBounds::InsideCell => true,
    }
}

/// Where a floating drawing anchored in a table cell but laid out outside the cell counts its
/// place down from when it follows its paragraph, in a row whose top first lay at `row_top`:
/// that top on the nearest whole twip where the target lays such a drawing out in the flow that
/// holds the table (`OutsideCellDrawings::RowFlow`); `None` where it counts from its paragraph.
pub(in crate::layout) const fn outside_cell_origin(
    quirks: &Quirks,
    row_top: Length,
) -> Option<Length> {
    match quirks.outside_cell_drawings {
        OutsideCellDrawings::CellFlow => None,
        // quirk: OutsideCellDrawings::RowFlow (src/quirks.rs)
        OutsideCellDrawings::RowFlow => Some(row_top.nearest_whole(Length::UNITS_PER_TWIP)),
    }
}

/// The wrap `wrap` of a floating drawing anchored in a table cell but laid out outside the cell,
/// which is a square or top and bottom wrap, where the target gives it to the rows of the table
/// and to the flow after it (`OutsideCellDrawings::RowFlow`); `None` where it stays the cell's.
pub(in crate::layout) fn row_wrap<T>(quirks: &Quirks, wrap: T) -> Option<T> {
    match quirks.outside_cell_drawings {
        OutsideCellDrawings::CellFlow => None,
        // quirk: OutsideCellDrawings::RowFlow (src/quirks.rs)
        OutsideCellDrawings::RowFlow => Some(wrap),
    }
}

/// Whether a floating drawing that wraps text and is anchored in a table cell takes the cell's
/// second pass, which lays the cell out again with the drawing's wrap in place where the wrap
/// reaches above the anchoring paragraph, so that the cell's earlier lines keep out of it: where
/// its place down follows the text (`follows_text`, from its paragraph or its line), and on a
/// target that keeps every line of the cell out (`CellUpwardWraps::AnyPlace`) wherever its place
/// down counts from.
pub(in crate::layout) const fn cell_upward_wrap(quirks: &Quirks, follows_text: bool) -> bool {
    match quirks.cell_upward_wraps {
        CellUpwardWraps::FollowingText => follows_text,
        // quirk: CellUpwardWraps::AnyPlace (src/quirks.rs)
        CellUpwardWraps::AnyPlace => true,
    }
}

/// Whether a floating table in a table cell whose place down counts from the page or the margin,
/// or names no anchor down, floats in the cell as a table that hangs on the text does, with its
/// offset down counted from the top of the cell's text (`CellTableAnchors::CellTop`); where not,
/// it stays in the cell's flow.
pub(in crate::layout) const fn cell_table_from_top(quirks: &Quirks) -> bool {
    match quirks.cell_table_anchors {
        CellTableAnchors::TextOnly => false,
        // quirk: CellTableAnchors::CellTop (src/quirks.rs)
        CellTableAnchors::CellTop => true,
    }
}

/// Whether contextual spacing compares the paragraph right after a table that does not float, in
/// the body or in a table cell, with the row-end mark of the table's last row, which has the
/// default paragraph style (`ContextAfterTable::RowMark`), so that such a paragraph of the default
/// style loses its space before; where not, the paragraph after a table of the body keeps its space
/// before, and one after a table nested in a cell compares with the paragraph before the cell.
pub(in crate::layout) const fn row_mark_after_table(quirks: &Quirks) -> bool {
    match quirks.context_after_table {
        ContextAfterTable::Ignored => false,
        // quirk: ContextAfterTable::RowMark (src/quirks.rs)
        ContextAfterTable::RowMark => true,
    }
}

/// What a square or top and bottom wrap of a floating drawing, a text box or a frame that starts
/// below the top of an inline table of the body, inside its height, moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum WrapsInsideTable {
    /// Nothing: only a wrap that covers the table's top moves the table.
    Nothing,
    /// Each row that the wrap meets, across beside it or down below it, while the rows above it
    /// stay.
    Rows,
    /// The whole table, as a floating table's wrap does.
    Table,
}

/// What a wrap that starts inside the height of an inline table of the body moves, in a
/// document whose floating drawings take the layout of compatibility mode 15 where `modern`:
/// nothing where only a wrap that covers the table's top moves it (`InlineTableWraps::AtTop`),
/// else the rows that it meets before mode 15 and the whole table from it
/// (`InlineTableWraps::InsideHeight`).
pub(in crate::layout) const fn wraps_inside_table(
    quirks: &Quirks,
    modern: bool,
) -> WrapsInsideTable {
    match quirks.inline_table_wraps {
        InlineTableWraps::AtTop => WrapsInsideTable::Nothing,
        // quirk: InlineTableWraps::InsideHeight (src/quirks.rs)
        InlineTableWraps::InsideHeight if modern => WrapsInsideTable::Table,
        InlineTableWraps::InsideHeight => WrapsInsideTable::Rows,
    }
}

/// The box that the wrap of a floating drawing turned by an odd number of quarter turns keeps
/// text out of, from its frame before the turn, `(left, top, width, height)`: the turned box,
/// about the frame's center with its width and height swapped (`TurnedWrapBox::Turned`).
/// `None` where the wrap keeps to the frame (`TurnedWrapBox::Frame`).
pub(in crate::layout) const fn turned_wrap_box(
    quirks: &Quirks,
    (left, top, width, height): (Length, Length, Length, Length),
) -> Option<(Length, Length, Length, Length)> {
    match quirks.turned_wrap_box {
        TurnedWrapBox::Frame => None,
        // quirk: TurnedWrapBox::Turned (src/quirks.rs)
        TurnedWrapBox::Turned => Some((
            Length::from_units(left.units() + (width.units() - height.units()) / 2),
            Length::from_units(top.units() + (height.units() - width.units()) / 2),
            height,
            width,
        )),
    }
}

/// The column whose width gives the widths of an inline table of the body that the wraps of the
/// page move across into the gap `gap` from its own column `own`: its own column, so that it
/// keeps its widths there (`GapTableWidths::Column`), or the gap (`GapTableWidths::Gap`).
pub(in crate::layout) const fn gap_table_column<'c>(
    quirks: &Quirks,
    (own, gap): (&'c super::Column, &'c super::Column),
) -> &'c super::Column {
    match quirks.gap_table_widths {
        GapTableWidths::Gap => gap,
        // quirk: GapTableWidths::Column (src/quirks.rs)
        GapTableWidths::Column => own,
    }
}

/// The cells `cells` whose content the target clips inside their lines
/// (`CellClip::InsideLines`). `None` where it draws their content unclipped.
pub(in crate::layout) fn clipped_cells<T>(quirks: &Quirks, cells: T) -> Option<T> {
    match quirks.cell_clip {
        CellClip::Unclipped => None,
        // quirk: CellClip::InsideLines (src/quirks.rs)
        CellClip::InsideLines => Some(cells),
    }
}

/// Whether the target nests the lines of two sides of a page border of several lines where they
/// meet, so that each line turns the corner (`PageBorderCorners::Nested`); else each side's lines
/// run through the corner square.
pub(in crate::layout) fn nested_page_corners(quirks: &Quirks) -> bool {
    match quirks.page_border_corners {
        PageBorderCorners::Crossed => false,
        // quirk: PageBorderCorners::Nested (src/quirks.rs)
        PageBorderCorners::Nested => true,
    }
}

/// The top and the bottom edge from which a page border measured from the text counts the space
/// of its top and its bottom side, each as its distance from the page's top: the top and the
/// bottom margin `margins`; or (`PageBorderSurround::Surrounds`) the header's and the footer's
/// edge `shown`, where the page shows a header or a footer, so that the border surrounds it, and
/// the margin where it shows none; where the settings put the header or the footer outside the
/// border (`outside`), the top or the end of the page's body `body`.
pub(in crate::layout) fn page_border_text_edges(
    quirks: &Quirks,
    outside: OutsidePageBorder,
    margins: (Length, Length),
    (shown, body): ((Option<Length>, Option<Length>), (Length, Length)),
) -> (Length, Length) {
    match quirks.page_border_surround {
        PageBorderSurround::Margins => margins,
        // quirk: PageBorderSurround::Surrounds (src/quirks.rs)
        PageBorderSurround::Surrounds => (
            if outside.header {
                body.0
            } else {
                shown.0.unwrap_or(margins.0)
            },
            if outside.footer {
                body.1
            } else {
                shown.1.unwrap_or(margins.1)
            },
        ),
    }
}

/// The dashes `dash` of a page border's side, which the target draws in pieces where it draws
/// the sides of the dash styles `dotted`, `dashed`, `dotDash` and `dotDotDash` as their dashes,
/// with the part of each end that lies in the band of the side that it meets drawn whole
/// (`PageBorderDashes::CornerPieces`). `None` where it draws them solid, and for
/// `dashSmallGap`, whose page borders no target draws as dashes.
pub(in crate::layout) fn page_border_dash(
    quirks: &Quirks,
    dash: Option<DashStyle>,
) -> Option<DashStyle> {
    match quirks.page_border_dashes {
        PageBorderDashes::DrawsSolid => None,
        // quirk: PageBorderDashes::CornerPieces (src/quirks.rs)
        PageBorderDashes::CornerPieces => dash.filter(|dash| *dash != DashStyle::SmallGap),
    }
}

/// Whether the target paints each gap between the lines of a page border's side white and draws
/// the side's parts from its outer edge in (`PageBorderGaps::White`); else the gaps stay empty.
pub(in crate::layout) fn white_page_border_gaps(quirks: &Quirks) -> bool {
    match quirks.page_border_gaps {
        PageBorderGaps::Empty => false,
        // quirk: PageBorderGaps::White (src/quirks.rs)
        PageBorderGaps::White => true,
    }
}

/// The dashes `dash` of a paragraph border's line, which the target draws where it draws the
/// lines of a dash style as their dashes, a side line in its pieces at the box's corners
/// (`ParagraphBorderDashes::BoxPieces`), and those of `dashSmallGap` where it draws that style
/// so ([`small_gap_dash`]). `None` where it draws them solid.
pub(in crate::layout) fn paragraph_dash(
    quirks: &Quirks,
    dash: Option<DashStyle>,
) -> Option<DashStyle> {
    match quirks.paragraph_border_dashes {
        ParagraphBorderDashes::DrawsSolid => None,
        // quirk: ParagraphBorderDashes::BoxPieces (src/quirks.rs)
        ParagraphBorderDashes::BoxPieces => small_gap_dash(quirks, dash),
    }
}

/// The dashes `dash` of a border line, without those of `dashSmallGap` where the target draws
/// that style solid (`SmallGapBorders::DrawsSolid`); where it draws them as dashes fixed to the
/// page (`SmallGapBorders::PageDashes`), `dash` itself.
pub(in crate::layout) fn small_gap_dash(
    quirks: &Quirks,
    dash: Option<DashStyle>,
) -> Option<DashStyle> {
    match quirks.small_gap_borders {
        SmallGapBorders::DrawsSolid => dash.filter(|dash| *dash != DashStyle::SmallGap),
        // quirk: SmallGapBorders::PageDashes (src/quirks.rs)
        SmallGapBorders::PageDashes => dash,
    }
}

/// The frame that `frame` makes of a paragraph whose side lines and shading the target draws on
/// each part of it that a page or a column holds, a part before the last from its top down to
/// the bottom of its last line of text (`ParagraphPartFrames::EachPart`). `None` where it draws
/// them on the paragraph's last part only.
pub(in crate::layout) fn part_frame<T>(quirks: &Quirks, frame: impl FnOnce() -> T) -> Option<T> {
    match quirks.paragraph_part_frames {
        ParagraphPartFrames::LastPart => None,
        // quirk: ParagraphPartFrames::EachPart (src/quirks.rs)
        ParagraphPartFrames::EachPart => Some(frame()),
    }
}

/// The dashes `dash` of a table's border line, which the target draws where it draws the lines
/// of a dash style as their dashes (`BorderDashes::DashesCellPieces`), and those of
/// `dashSmallGap` where it draws that style so ([`small_gap_dash`]). `None` where it draws them
/// solid.
pub(in crate::layout) fn table_dash(quirks: &Quirks, dash: Option<DashStyle>) -> Option<DashStyle> {
    match quirks.border_dashes {
        BorderDashes::DrawsSolid => None,
        // quirk: BorderDashes::DashesCellPieces (src/quirks.rs)
        BorderDashes::DashesCellPieces => small_gap_dash(quirks, dash),
    }
}

/// The cuts `cuts` of a table's dashed lines across where they pass from one cell to the next
/// with no line down between them, which the target makes so that the dashes start again in
/// each cell (`BorderDashes::DashesCellPieces`). `None` where it draws the lines solid.
pub(in crate::layout) fn cell_dash_cuts<T>(quirks: &Quirks, cuts: T) -> Option<T> {
    match quirks.border_dashes {
        BorderDashes::DrawsSolid => None,
        // quirk: BorderDashes::DashesCellPieces (src/quirks.rs)
        BorderDashes::DashesCellPieces => Some(cuts),
    }
}

/// How much further left the pieces of a dashed line below a table's last row start, where no
/// line down meets them, and the squares at its passes, than on the lines between rows
/// (`ClosingDashStart::Early`, [`params::CLOSING_DASH_LEAD`]); `None` where they start alike.
pub(in crate::layout) fn closing_dash_lead(quirks: &Quirks) -> Option<Length> {
    match quirks.closing_dash_start {
        ClosingDashStart::AtLine => None,
        // quirk: ClosingDashStart::Early (src/quirks.rs)
        ClosingDashStart::Early => Some(params::CLOSING_DASH_LEAD),
    }
}

/// The limit `later` of the later parts of a cell that splits over pages, which the target
/// applies once the cell has a later part (`LaterPartWidows::Applied`). `None` where it ignores
/// it.
pub(in crate::layout) fn later_part_limit<T>(quirks: &Quirks, later: T) -> Option<T> {
    match quirks.later_part_widows {
        LaterPartWidows::Ignored => None,
        // quirk: LaterPartWidows::Applied (src/quirks.rs)
        LaterPartWidows::Applied => Some(later),
    }
}

/// Whether the content of a merged cell goes on page by page, cut on each page at the bottom of
/// the merged cell's rows there (`MergedContentPages::EachPage`), rather than whole on the next
/// page.
pub(in crate::layout) fn merged_content_pages(quirks: &Quirks) -> bool {
    match quirks.merged_content_pages {
        MergedContentPages::NextPage => false,
        // quirk: MergedContentPages::EachPage (src/quirks.rs)
        MergedContentPages::EachPage => true,
    }
}

/// The edges `part` of a part of a row that splits between pages, which the target fills as
/// a whole row (`SplitRowFills::EachPart`). `None` where it leaves the parts unfilled.
pub(in crate::layout) fn split_part_fills<T>(quirks: &Quirks, part: T) -> Option<T> {
    match quirks.split_row_fills {
        SplitRowFills::Unfilled => None,
        // quirk: SplitRowFills::EachPart (src/quirks.rs)
        SplitRowFills::EachPart => Some(part),
    }
}

/// The index of the cell of a row, or of a part of a row that splits, before whose content
/// the fills of the row's cell `cell` lie (`CellPaintOrder`): its own, where the target paints
/// each cell's fill and then its content in turn, or the first cell's, where it paints the
/// fills of the whole row first.
pub(in crate::layout) const fn cell_fills_entry(quirks: &Quirks, cell: usize) -> usize {
    match quirks.cell_paint_order {
        CellPaintOrder::RowFillsFirst => 0,
        // quirk: CellPaintOrder::EachCellInTurn (src/quirks.rs)
        CellPaintOrder::EachCellInTurn => cell,
    }
}

/// Whether the target cuts the line below a page's last row and the lines of each part of a
/// row that splits at their junctions, as a whole row's lines are (`PagePartJunctions::Cut`);
/// else it draws them whole.
pub(in crate::layout) fn page_part_junctions(quirks: &Quirks) -> bool {
    match quirks.page_part_junctions {
        PagePartJunctions::Whole => false,
        // quirk: PagePartJunctions::Cut (src/quirks.rs)
        PagePartJunctions::Cut => true,
    }
}

/// Whether each single side line of a cell's own box in a table whose cell spacing is zero
/// keeps its dot width and puts its inner edge the cell's margin, in whole dots, outside the
/// content's edge on the dots (`CellBoxLines::InnerEdges`); else each edge of the box goes
/// toward the inside of the box.
pub(in crate::layout) fn cell_box_inner_edges(quirks: &Quirks) -> bool {
    match quirks.cell_box_lines {
        CellBoxLines::Inward => false,
        // quirk: CellBoxLines::InnerEdges (src/quirks.rs)
        CellBoxLines::InnerEdges => true,
    }
}

/// Whether a table with cell spacing paints, beside each row, the line above the table or its
/// part and its left and right lines from the row's top down to the row's text top before the
/// lines of the row's cells, and the rest of its own lines after them
/// (`SpacedOutlineOrder::RowTopFirst`); else all of its own lines come after the cells' lines.
pub(in crate::layout) fn spaced_outline_top_first(quirks: &Quirks) -> bool {
    match quirks.spaced_outline_order {
        SpacedOutlineOrder::AfterCells => false,
        // quirk: SpacedOutlineOrder::RowTopFirst (src/quirks.rs)
        SpacedOutlineOrder::RowTopFirst => true,
    }
}

/// Whether the own box of a cell in a table with cell spacing is painted in pieces with a square
/// at each corner, so that the top and bottom lines' color shows there
/// (`SpacedBoxPieces::CornerSquares`); else each of its lines is painted whole, the side lines
/// last.
pub(in crate::layout) fn spaced_box_corner_squares(quirks: &Quirks) -> bool {
    match quirks.spaced_box_pieces {
        SpacedBoxPieces::WholeLines => false,
        // quirk: SpacedBoxPieces::CornerSquares (src/quirks.rs)
        SpacedBoxPieces::CornerSquares => true,
    }
}

/// Whether a table with cell spacing draws a cell merged down over several rows (`w:vMerge`) as
/// one box (`SpacedMergeBox::OneBox`): each row's part of it that the region goes on from runs
/// down to the next row's top, its fill with it, without a bottom line, and each part that goes
/// on from the row above starts at its row's top; else each row's part is a box of its own
/// (`SpacedMergeBox::EachRow`).
pub(in crate::layout) fn spaced_merge_one_box(quirks: &Quirks) -> bool {
    match quirks.spaced_merge_box {
        SpacedMergeBox::EachRow => false,
        // quirk: SpacedMergeBox::OneBox (src/quirks.rs)
        SpacedMergeBox::OneBox => true,
    }
}

/// Whether a table with cell spacing draws the sides of a line of the style `inset` or `outset`
/// in two shades, its own outline as the line's style says and each cell's own box the reverse
/// (`DepthShades::SpacedTables`); else every side in the line's color.
pub(in crate::layout) fn depth_shades(quirks: &Quirks) -> bool {
    match quirks.depth_shades {
        DepthShades::OneColor => false,
        // quirk: DepthShades::SpacedTables (src/quirks.rs)
        DepthShades::SpacedTables => true,
    }
}

/// Whether a table with cell spacing paints its own lines in pieces with a square at each corner
/// of its outline, so that the line above's or below's color shows there
/// (`SpacedOutlinePieces::CornerSquares`); else each of its lines is painted whole.
pub(in crate::layout) fn spaced_outline_corner_squares(quirks: &Quirks) -> bool {
    match quirks.spaced_outline_pieces {
        SpacedOutlinePieces::WholeLines => false,
        // quirk: SpacedOutlinePieces::CornerSquares (src/quirks.rs)
        SpacedOutlinePieces::CornerSquares => true,
    }
}

/// What `cut` gives an inline picture to show nothing outside of, on a target that cuts such a
/// picture (`InlinePictureClip::LineBox`): the box of its line, or the text area of the text box
/// or the frame that holds its line. `None` where the picture shows whole.
pub(in crate::layout) fn inline_picture_cut<T>(
    quirks: &Quirks,
    cut: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.inline_picture_clip {
        InlinePictureClip::Unknown => None,
        // quirk: InlinePictureClip::LineBox (src/quirks.rs)
        InlinePictureClip::LineBox => cut(),
    }
}

/// Whether a chart paints the line of its area after the rest of the chart
/// (`ChartAreaLine::Last`); else the line follows the area's fill.
pub(in crate::layout) fn chart_area_line_last(quirks: &Quirks) -> bool {
    match quirks.chart_area_line {
        ChartAreaLine::WithFill => false,
        // quirk: ChartAreaLine::Last (src/quirks.rs)
        ChartAreaLine::Last => true,
    }
}

/// Whether a chart's text in a text box of its own, as a title, an axis title or a data label,
/// steps from glyph to glyph by whole device dots (`ChartBoxSteps::WholeDots`); else it steps by
/// its advances at the size in the markup.
pub(in crate::layout) fn chart_boxes_on_dots(quirks: &Quirks) -> bool {
    match quirks.chart_box_steps {
        ChartBoxSteps::Advances => false,
        // quirk: ChartBoxSteps::WholeDots (src/quirks.rs)
        ChartBoxSteps::WholeDots => true,
    }
}

/// The items `items` of a chart as the target's PDF writer places them, by `written` where it
/// leaves the chart's rectangles in their places and moves its text (`ChartPlaces::Written`).
pub(in crate::layout) fn placed_chart_items<T>(
    quirks: &Quirks,
    items: T,
    written: impl FnOnce(T) -> T,
) -> T {
    match quirks.chart_places {
        ChartPlaces::AsPage => items,
        // quirk: ChartPlaces::Written (src/quirks.rs)
        ChartPlaces::Written => written(items),
    }
}

/// Whether an inline chart outside a text box, a frame and a table cell shows nothing above or
/// below the box of its line, the box that cuts an inline picture
/// (`InlineChartClip::LineBox`); else it shows whole.
pub(in crate::layout) fn inline_chart_cut(quirks: &Quirks) -> bool {
    match quirks.inline_chart_clip {
        InlineChartClip::Whole => false,
        // quirk: InlineChartClip::LineBox (src/quirks.rs)
        InlineChartClip::LineBox => true,
    }
}

/// Half-dot (`+0.06 pt` at 600 DPI) offset added to legacy VML metafile (`Emf`/`Wmf`) form
/// placements under `VmlPictureRoom::NaturalScale`, else zero.
pub(in crate::layout) fn vml_metafile_shift(quirks: &Quirks, half_dot: Length) -> Length {
    match quirks.vml_picture_room {
        VmlPictureRoom::AsWritten => Length::ZERO,
        // quirk: VmlPictureRoom::NaturalScale (src/quirks.rs)
        VmlPictureRoom::NaturalScale => half_dot,
    }
}

/// The line around a picture that `line` gives, on a target that draws it wholly outside the
/// picture's box (`PictureLinePlace::Outside`). `None` where the picture has no line.
pub(in crate::layout) fn picture_line<T>(
    quirks: &Quirks,
    line: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.picture_line_place {
        PictureLinePlace::Undrawn => None,
        // quirk: PictureLinePlace::Outside (src/quirks.rs)
        PictureLinePlace::Outside => line(),
    }
}

/// Resolves the `FrameSpan` used for EMF playback (including an EMF embedded inside a WMF via
/// `META_ESCAPE_ENHANCED_METAFILE` / `WMFC`).
fn emf_span(quirks: &Quirks, from_vml: bool) -> f_office_emf::FrameSpan {
    match quirks.emf_frame_span {
        EmfFrameSpan::Frame => f_office_emf::FrameSpan::Frame,
        // quirk: EmfFrameSpan::InclusivePlainDrawingMl (src/quirks.rs)
        EmfFrameSpan::InclusivePlainDrawingMl => {
            if from_vml {
                f_office_emf::FrameSpan::WholePixels
            } else {
                f_office_emf::FrameSpan::InclusivePlain
            }
        }
    }
}

/// Plays an SVG picture into `frame` using the target's `EmfFrameSpan` rule: under
/// `EmfFrameSpan::InclusivePlainDrawingMl`, SVG pictures export through a 600 DPI US Letter EMF
/// Form `XObject` whose bounding box rounds up to whole HIMETRIC units plus one device dot and
/// shifts the canvas inward by 3 HIMETRIC on the left and top.
pub(in crate::layout) fn play_svg(
    quirks: &Quirks,
    bytes: &[u8],
    frame: f_office_svg::Frame,
    opts: &f_office_svg::PlayOptions,
    get_fonts: impl FnOnce(&f_office_svg::SvgTextNeeds) -> Option<f_office_svg::SvgFonts>,
) -> Result<f_office_svg::Warned<Vec<f_office_svg::Drawing>>, f_office_svg::SvgError> {
    let frame = match emf_span(quirks, false) {
        f_office_emf::FrameSpan::InclusivePlain => {
            super::svg::svg_emf_inset_frame(bytes, frame).unwrap_or(frame)
        }
        f_office_emf::FrameSpan::Frame | f_office_emf::FrameSpan::WholePixels => frame,
    };
    f_office_svg::play_with_fonts(bytes, frame, opts, get_fonts)
}

/// Plays an EMF picture into `frame` using the target's `EmfFrameSpan` rule: under
/// `EmfFrameSpan::InclusivePlainDrawingMl`, DrawingML EMF pictures holding plain GDI records
/// without text, palette creation or realization, or an `EMF+` dual comment map `rclFrame`
/// plus one reference-device pixel on both axes; in VML pictures and all other EMF pictures, a
/// box of the frame's span and one pixel holds the span on its nearest whole number of pixels,
/// a half rounded down, and one, except for GDI records that stand in for `EMF+` records that
/// draw, which keep the span alone.
pub(in crate::layout) fn play_emf(
    quirks: &Quirks,
    from_vml: bool,
    bytes: &[u8],
    frame: f_office_emf::Frame,
) -> Option<f_office_emf::Warned<Vec<f_office_emf::Drawing>>> {
    crate::metafile::play_emf(bytes, frame, emf_span(quirks, from_vml))
}

/// Plays a WMF picture into `frame`, passing the target's `EmfFrameSpan` rule for any embedded
/// `WMFC` EMF stream carried in `META_ESCAPE_ENHANCED_METAFILE`. Under
/// `WmfForm::ScreenForm`, a VML picture carrying a color effect ignores any embedded `WMFC` EMF
/// stream and draws its outer WMF records onto a form whose pixel size equals the placeable
/// bounding box's logical units `(w, h)`, spanning `(w + 1, h + 1)` units from the top-left
/// corner ([`vml_color_share`]); otherwise the window of a VML picture's file fills its share
/// of the frame on `screen` ([`screen_form_share`]), unless the file's only drawing is one
/// bitmap over its whole window, which fills the frame; the window of a DrawingML picture's file
/// fills its own share ([`own_size_share`]), also when its only drawing is one bitmap. The
/// file's boxes put their edges as `WmfShapeEdges` says ([`shape_edges`]).
pub(in crate::layout) fn play_wmf(
    quirks: &Quirks,
    screen: Option<crate::configuration::ScreenPixels>,
    (from_vml, has_color_effect): (bool, bool),
    bytes: &[u8],
    frame: f_office_emf::Frame,
) -> Option<f_office_emf::Warned<Vec<f_office_emf::Drawing>>> {
    play_wmf_checked(quirks, screen, (from_vml, has_color_effect), bytes, frame)
        .map(|(played, _)| played)
}

/// The placement plan of a WMF file under the target's [`WmfForm`] rule.
#[derive(Debug, PartialEq)]
struct WmfPlacement {
    share: Option<(f_office_emf::WindowShare, Option<f_office_emf::ScreenGrid>)>,
    skip_wmfc: bool,
    vml_bbox_px: Option<(u64, u64)>,
}

/// Resolves the VML metafile half-dot shift for a VML WMF picture: returns `Length::ZERO` when
/// its only drawing is one bitmap covering its window within one logical unit on every edge
/// (scanned from record headers without playing or decoding the file), or `base_shift` otherwise.
pub(in crate::layout) fn vml_wmf_shift(
    quirks: &Quirks,
    screen: Option<crate::configuration::ScreenPixels>,
    has_color_effect: bool,
    bytes: &[u8],
    base_shift: Length,
) -> Length {
    let WmfPlacement {
        share, skip_wmfc, ..
    } = wmf_placement(quirks, screen, true, has_color_effect, bytes);
    if share.is_some() && f_office_emf::single_bitmap_covers_window(bytes, skip_wmfc) {
        Length::ZERO
    } else {
        base_shift
    }
}

fn wmf_placement(
    quirks: &Quirks,
    screen: Option<crate::configuration::ScreenPixels>,
    from_vml: bool,
    has_color_effect: bool,
    bytes: &[u8],
) -> WmfPlacement {
    match quirks.wmf_form {
        WmfForm::WholeBox => WmfPlacement {
            share: None,
            skip_wmfc: false,
            vml_bbox_px: None,
        },
        // quirk: WmfForm::ScreenForm (src/quirks.rs)
        WmfForm::ScreenForm => {
            if from_vml && has_color_effect {
                WmfPlacement {
                    share: vml_color_share(bytes),
                    skip_wmfc: true,
                    vml_bbox_px: None,
                }
            } else if from_vml {
                screen
                    .and_then(|screen| screen_form_share(screen, bytes))
                    .unwrap_or(WmfPlacement {
                        share: None,
                        skip_wmfc: false,
                        vml_bbox_px: None,
                    })
            } else {
                WmfPlacement {
                    share: screen.and_then(|screen| own_size_share(screen, bytes)),
                    skip_wmfc: false,
                    vml_bbox_px: None,
                }
            }
        }
    }
}

/// Like [`play_wmf`], also returning `true` when a VML WMF file's only drawing is one bitmap
/// whose destination rectangle lies within one logical unit of its window on every edge, so the
/// target draws it directly as an image over the frame without the VML metafile half-dot shift.
pub(in crate::layout) fn play_wmf_checked(
    quirks: &Quirks,
    screen: Option<crate::configuration::ScreenPixels>,
    (from_vml, has_color_effect): (bool, bool),
    bytes: &[u8],
    frame: f_office_emf::Frame,
) -> Option<(f_office_emf::Warned<Vec<f_office_emf::Drawing>>, bool)> {
    let span = emf_span(quirks, from_vml);
    let whole = f_office_emf::WindowShare::WHOLE;
    let WmfPlacement {
        share,
        skip_wmfc,
        vml_bbox_px,
    } = wmf_placement(quirks, screen, from_vml, has_color_effect, bytes);
    let (share, on_screen) = share.map_or((None, false), |share| {
        let (share, on_screen) = shape_edges(quirks, share);
        (Some(share), on_screen)
    });
    let play = |window| {
        if skip_wmfc {
            crate::metafile::play_wmf_outer(bytes, frame, span, window)
        } else {
            crate::metafile::play_wmf(bytes, frame, span, window)
        }
    };
    let Some(share) = share else {
        return play(whole).map(|played| (played, false));
    };
    if from_vml && f_office_emf::single_bitmap_covers_window(bytes, skip_wmfc) {
        // One bitmap within one logical unit of the window on every edge: play directly over the
        // whole frame once, skipping the form play.
        let mut over_frame = play(whole)?;
        if snap_single_bitmap_to_frame(&mut over_frame.value, bytes, frame) {
            return Some((over_frame, true));
        }
    }
    let mut played = play(share)?;
    if on_screen && let Some(bbox_px) = vml_bbox_px {
        snap_vml_wmf_images(&mut played.value, frame, bbox_px);
    }
    Some((played, false))
}

/// If `drawings` contains a single unturned, unclipped image within one logical unit of `frame`
/// on every edge, snaps it to `frame` and returns `true`.
fn snap_single_bitmap_to_frame(
    drawings: &mut [f_office_emf::Drawing],
    bytes: &[u8],
    frame: f_office_emf::Frame,
) -> bool {
    let logical_unit = |side: Length, extent: Option<u32>| {
        let Some(extent) = extent.filter(|&e| e > 0) else {
            return Length::from_units(1);
        };
        let step = (side.units().abs() + i64::from(extent) - 1) / i64::from(extent);
        Length::from_units(step.max(1).saturating_add(1))
    };
    let size = f_office_emf::placeable_size(bytes);
    let tol_x = logical_unit(frame.width, size.map(|s| s.across));
    let tol_y = logical_unit(frame.height, size.map(|s| s.down));
    let near =
        |first: Length, second: Length, tol: Length| first - second <= tol && second - first <= tol;
    if let [f_office_emf::Drawing::Item(f_office_paint::Item::Image(image))] = drawings
        && image.turn.is_none()
        && image.clip.is_none()
        && near(image.x, frame.x, tol_x)
        && near(image.y, frame.y, tol_y)
        && near(image.x + image.width, frame.x + frame.width, tol_x)
        && near(image.y + image.height, frame.y + frame.height, tol_y)
    {
        image.x = frame.x;
        image.y = frame.y;
        image.width = frame.width;
        image.height = frame.height;
        return true;
    }
    false
}

/// The share of a WMF file's window, under `WmfShapeEdges::ScreenSteps` drawn on the pixels of
/// its screen grid, and whether it uses screen steps.
fn shape_edges(
    quirks: &Quirks,
    (share, grid): (f_office_emf::WindowShare, Option<f_office_emf::ScreenGrid>),
) -> (f_office_emf::WindowShare, bool) {
    match quirks.wmf_shape_edges {
        WmfShapeEdges::Exact => (share, false),
        // quirk: WmfShapeEdges::ScreenSteps (src/quirks.rs)
        WmfShapeEdges::ScreenSteps => (grid.map_or(share, |grid| share.on_screen(grid)), true),
    }
}

/// The grid of a window that spans `pixels` whole pixels of the screen, across and down, from
/// the screen's pixel `start`, in `WMF_SCREEN_STEPS_PER_PIXEL` steps a pixel.
fn screen_grid(pixels: (u64, u64), start: (i64, i64)) -> Option<f_office_emf::ScreenGrid> {
    f_office_emf::ScreenGrid::new(
        (u32::try_from(pixels.0).ok()?, u32::try_from(pixels.1).ok()?),
        start,
        params::WMF_SCREEN_STEPS_PER_PIXEL,
    )
}

/// The share of a picture's box, across and down, that the window of a VML WMF file carrying a
/// color effect fills under `WmfForm::ScreenForm`: the form's pixel dimensions match the
/// placeable bounding box's logical units `(w, h)`, and its viewport spans `(w + 1, h + 1)`
/// units from the top-left corner.
fn vml_color_share(
    file: &[u8],
) -> Option<(f_office_emf::WindowShare, Option<f_office_emf::ScreenGrid>)> {
    let size = f_office_emf::placeable_size(file)?;
    let (w, h) = (u64::from(size.across), u64::from(size.down));
    let share = f_office_emf::WindowShare::new((w.checked_add(1)?, w), (h.checked_add(1)?, h))?;
    Some((share, screen_grid((w, h), (0, 0))))
}

/// Snaps each unturned, unclipped image edge in a VML WMF form's drawings to the nearest
/// `1 / WMF_SCREEN_STEPS_PER_PIXEL` step of the form's `(P + 1)` screen-pixel `/BBox`.
fn snap_vml_wmf_images(
    drawings: &mut [f_office_emf::Drawing],
    frame: f_office_emf::Frame,
    (bbox_w, bbox_h): (u64, u64),
) {
    let snap_edge = |pos: Length, origin: Length, span: Length, bbox_px: u64| {
        let steps = i128::from(bbox_px) * i128::from(params::WMF_SCREEN_STEPS_PER_PIXEL);
        let span_u = i128::from(span.units());
        if span_u <= 0 || steps <= 0 {
            return pos;
        }
        let rel = i128::from(pos.units() - origin.units());
        let scaled = rel * steps;
        let rounded = if scaled >= 0 {
            (2 * scaled + span_u) / (2 * span_u)
        } else {
            (2 * scaled - span_u) / (2 * span_u)
        };
        let snapped = if rounded >= 0 {
            (rounded * span_u + steps / 2) / steps
        } else {
            (rounded * span_u - steps / 2) / steps
        };
        i64::try_from(snapped).map_or(pos, |u| origin + Length::from_units(u))
    };
    for drawing in drawings {
        match drawing {
            f_office_emf::Drawing::Item(f_office_paint::Item::Image(image))
                if image.turn.is_none() && image.clip.is_none() =>
            {
                let left = snap_edge(image.x, frame.x, frame.width, bbox_w);
                let top = snap_edge(image.y, frame.y, frame.height, bbox_h);
                let right = snap_edge(image.x + image.width, frame.x, frame.width, bbox_w);
                let bottom = snap_edge(image.y + image.height, frame.y, frame.height, bbox_h);
                if right > left && bottom > top {
                    image.x = left;
                    image.y = top;
                    image.width = right - left;
                    image.height = bottom - top;
                }
            }
            f_office_emf::Drawing::Clipped(clipped) => {
                snap_vml_wmf_images(&mut clipped.drawings, frame, (bbox_w, bbox_h));
            }
            _ => {}
        }
    }
}

/// The share of a picture's box, across and down, that the window of a WMF file with a
/// placeable header fills on `screen` under `WmfForm::ScreenForm`, and the `(P + 1)` screen-pixel
/// form `/BBox` when its grid fits. On each side, the file's
/// own size is held in whole steps of `WMF_SIZE_STEPS_PER_MILLIMETER`, rounded down; that size
/// in pixels of the screen, rounded to the nearest whole pixel, is what the window fills, and
/// the size itself fills the box. A file without a placeable header, or a side of less than half
/// a pixel, has none. The window's grid starts at the screen's pixel 0.
fn screen_form_share(
    screen: crate::configuration::ScreenPixels,
    file: &[u8],
) -> Option<WmfPlacement> {
    use f_office_units::scale::{TENTHS_OF_MM_PER_INCH, TENTHS_OF_MM_PER_MM};
    let size = f_office_emf::placeable_size(file)?;
    let steps_per_inch = u64::try_from(TENTHS_OF_MM_PER_INCH).ok()?
        * params::WMF_SIZE_STEPS_PER_MILLIMETER
        / u64::try_from(TENTHS_OF_MM_PER_MM).ok()?;
    let share_of =
        |units: u32, (pixels, millimeters): (std::num::NonZeroU32, std::num::NonZeroU32)| {
            let held = u64::from(units) * steps_per_inch / u64::from(size.units_per_inch);
            let pixels = u64::from(pixels.get());
            let screen_steps = u64::from(millimeters.get()) * params::WMF_SIZE_STEPS_PER_MILLIMETER;
            // The held size in pixels, held * pixels / screen_steps, to the nearest whole pixel; the
            // share is that whole number over the held size in pixels.
            let whole = (2 * held * pixels + screen_steps) / (2 * screen_steps);
            (whole, (whole * screen_steps, held * pixels))
        };
    let [across, down] = screen.sides();
    let (pixels_across, extent_across) = share_of(size.across, across);
    let (pixels_down, extent_down) = share_of(size.down, down);
    let share = f_office_emf::WindowShare::new(extent_across, extent_down)?;
    let grid = screen_grid((pixels_across, pixels_down), (0, 0));
    let vml_bbox_px = grid
        .is_some()
        .then(|| pixels_across.checked_add(1).zip(pixels_down.checked_add(1)))
        .flatten();
    Some(WmfPlacement {
        share: Some((share, grid)),
        skip_wmfc: false,
        vml_bbox_px,
    })
}

/// The share of a picture's box, across and down, that the window of the WMF file of a DrawingML
/// picture fills on `screen` under `WmfForm::ScreenForm`, and where the window starts. On each
/// side, the file's own size, its placeable header's bounding box over its units an inch, is n
/// pixels of the screen; the window fills n rounded to the nearest whole pixel, a half up, while
/// the n pixels fill the box. The box starts at the bounding box's origin held in whole steps of
/// `WMF_SIZE_STEPS_PER_MILLIMETER`, rounded to the nearest, a half down, and the window at the
/// origin's exact place on the screen rounded to the nearest whole pixel, a half up, so that the
/// window starts the difference of the two right of or below the box's corner, unless the file
/// creates a palette, whose window starts at the box's corner. A file without a placeable header,
/// or a side of less than half a pixel, has none. The window's grid starts at the pixel at which
/// the window starts, or at the screen's pixel 0 for a file that creates a palette.
fn own_size_share(
    screen: crate::configuration::ScreenPixels,
    file: &[u8],
) -> Option<(f_office_emf::WindowShare, Option<f_office_emf::ScreenGrid>)> {
    use f_office_units::scale::{TENTHS_OF_MM_PER_INCH, TENTHS_OF_MM_PER_MM};
    let size = f_office_emf::placeable_size(file)?;
    let tenths_per_inch = u64::try_from(TENTHS_OF_MM_PER_INCH).ok()?;
    let tenths_per_mm = u64::try_from(TENTHS_OF_MM_PER_MM).ok()?;
    let steps_per_inch = tenths_per_inch * params::WMF_SIZE_STEPS_PER_MILLIMETER / tenths_per_mm;
    let window_on =
        |units: u32,
         origin: i16,
         (pixels, millimeters): (std::num::NonZeroU32, std::num::NonZeroU32)| {
            let pixels = u64::from(pixels.get());
            // The own size in pixels is own / span: the size in tenths of a millimeter times the
            // screen's pixels, over the screen's tenths of a millimeter.
            let own = u64::from(units) * tenths_per_inch * pixels;
            let span =
                u64::from(size.units_per_inch) * tenths_per_mm * u64::from(millimeters.get());
            let whole = (2 * own + span) / (2 * span);
            // The origin's exact place in pixels, origin * tenths_per_inch * pixels / span, to the
            // nearest whole pixel, a half up.
            let span_signed = i64::try_from(span).ok()?;
            let exact = i64::from(origin) * i64::try_from(tenths_per_inch * pixels).ok()?;
            let start = (2 * exact + span_signed).div_euclid(2 * span_signed);
            // The origin held in steps, origin * steps_per_inch / units_per_inch, to the nearest
            // whole step, a half down.
            let units_per_inch = i64::from(size.units_per_inch);
            let held = -(units_per_inch
                - 2 * i64::from(origin) * i64::try_from(steps_per_inch).ok()?)
            .div_euclid(2 * units_per_inch);
            // The window's start in pixels from the box's corner, over the screen's steps, and as a
            // share of the box's n pixels.
            let screen_steps = u64::from(millimeters.get()) * params::WMF_SIZE_STEPS_PER_MILLIMETER;
            let moved =
                start * i64::try_from(screen_steps).ok()? - held * i64::try_from(pixels).ok()?;
            Some((
                (whole, start),
                (whole * span, own),
                (moved * span_signed, screen_steps * own),
            ))
        };
    let [across, down] = screen.sides();
    let ((pixels_across, at_across), extent_across, start_across) =
        window_on(size.across, size.left, across)?;
    let ((pixels_down, at_down), extent_down, start_down) = window_on(size.down, size.top, down)?;
    let share = f_office_emf::WindowShare::new(extent_across, extent_down)?;
    let pixels = (pixels_across, pixels_down);
    if f_office_emf::creates_palette(file) {
        // A file that creates a palette starts its window at the box's corner.
        return Some((share, screen_grid(pixels, (0, 0))));
    }
    let share = share.starting_at(start_across, start_down)?;
    Some((share, screen_grid(pixels, (at_across, at_down))))
}

/// The distance from the reference point of a line of metafile text aligned at its top down to
/// its baseline: `font_units`, the face's ascent in font units at the em on the page
/// (`MetafileTopAscent::FontUnits`), or `logical_pixels`, its pixel ascent at the font's size
/// in whole logical units times the logical unit (`MetafileTopAscent::LogicalPixels`), where
/// the font has an em height and the face pixel heights at that size.
pub(in crate::layout) fn metafile_top_ascent(
    quirks: &Quirks,
    font_units: impl FnOnce() -> i64,
    logical_pixels: impl FnOnce() -> Option<i64>,
) -> i64 {
    match quirks.metafile_top_ascent {
        MetafileTopAscent::FontUnits => font_units(),
        // quirk: MetafileTopAscent::LogicalPixels (src/quirks.rs)
        MetafileTopAscent::LogicalPixels => logical_pixels().unwrap_or_else(font_units),
    }
}

/// The single underline of a run, in whole dots of the device: its top above the baseline (below
/// 0 under it) and its thickness, and the top above the baseline of its **form**, the line
/// before it rose into its room ([`underline_room`]), from which the box of a double underline
/// takes its form. The form is the line's top where the line did not rise. A line whose double,
/// thick and heavy kinds come from the line itself rather than from the box carries the
/// **gap** between the two lines of its double underline, before it is rounded up to whole dots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct SingleUnderline {
    /// The line's top above the baseline and its thickness.
    pub(in crate::layout) line: (Length, Length),
    /// The top above the baseline of the line before it rose into its room.
    pub(in crate::layout) form: Length,
    /// The gap between the two lines of the double underline that the line itself gives, or
    /// `None` where the box gives them.
    pub(in crate::layout) gap: Option<Length>,
}

impl SingleUnderline {
    /// A line that did not rise: its form is its own top.
    const fn kept((above, thickness): (Length, Length)) -> Self {
        Self {
            line: (above, thickness),
            form: above,
            gap: None,
        }
    }
}

/// Whether a run's underline, strike lines, highlight and shading run under the spaces at the
/// end of a line, after its last visible glyph, up to the right edge of the line's room, when
/// the document's compatibility option `w:ulTrailSpace` is `setting`: never on a target of
/// `TrailingSpaceUnderline::Never`, and under the setting on a target of
/// `TrailingSpaceUnderline::BySetting`.
pub(in crate::layout) fn trailing_space_underline(
    quirks: &Quirks,
    setting: crate::styles::CompatFlag,
) -> bool {
    match quirks.trailing_space_underline {
        crate::quirks::TrailingSpaceUnderline::Never => false,
        // quirk: TrailingSpaceUnderline::BySetting (src/quirks.rs)
        crate::quirks::TrailingSpaceUnderline::BySetting => {
            setting == crate::styles::CompatFlag::On
        }
    }
}

/// The single underline of a run of a face of `size`, which is made for East Asian text when
/// `east_asian` holds, in whole dots of `device`. On a target with
/// `EastAsianUnderline::PixelDescent`, an East Asian face's line lies a share of its pixel
/// depth below the baseline, from `pixel_depth`, the face's depth below the baseline in whole
/// pixels at a size in pixels per em, and is a part of the size thick in whole twips, to the
/// nearest dot. On a target with `EastAsianUnderlineForm::SingleLine`, such a line also carries
/// that thickness in whole twips as the gap of its double underline ([`SingleUnderline::gap`]).
/// Every other line, and an East Asian one at a size that the face has no depth for, comes from the face's `post` underline through `post`: at the exact size (`None`,
/// `UnderlineSize::Exact`) or at the device's size in whole pixels per em
/// (`UnderlineSize::WholePixels`), and it rises into its room ([`underline_room`]), its form
/// staying where the `post` underline puts it.
pub(in crate::layout) fn single_underline(
    quirks: &Quirks,
    device: &Device,
    (size, east_asian): (Length, bool),
    post: impl FnOnce(Option<u16>) -> (Length, Length),
    pixel_depth: impl Fn(u16) -> Option<i64>,
) -> SingleUnderline {
    let pels = u16::try_from(device.count(size, Rounding::HalfUp)).ok();
    if east_asian && quirks.east_asian_underline == EastAsianUnderline::PixelDescent {
        // quirk: EastAsianUnderline::PixelDescent (src/quirks.rs)
        if let Some(descent) = pels.and_then(&pixel_depth) {
            let (line, exact) = east_asian_underline(device, size, descent);
            return SingleUnderline {
                gap: match quirks.east_asian_underline_form {
                    EastAsianUnderlineForm::Box => None,
                    // quirk: EastAsianUnderlineForm::SingleLine (src/quirks.rs)
                    EastAsianUnderlineForm::SingleLine => Some(exact),
                },
                ..SingleUnderline::kept(line)
            };
        }
    }
    let (above, thickness) = post(match quirks.underline_size {
        UnderlineSize::Exact => None,
        // quirk: UnderlineSize::WholePixels (src/quirks.rs)
        UnderlineSize::WholePixels => pels,
    });
    match underline_room(quirks, device, size, &pixel_depth) {
        // The line rises until its bottom lies no lower than the room's end.
        Some(room) => SingleUnderline {
            line: (above.max(thickness - room), thickness),
            form: above,
            gap: None,
        },
        None => SingleUnderline::kept((above, thickness)),
    }
}

/// The single underline of an East Asian face of `size` whose depth below the baseline in whole
/// pixels at the device's size is `descent`: a share of the depth below the baseline, and a
/// part of the size thick in whole twips, to the nearest dot; with that thickness in whole
/// twips before it is rounded to dots.
fn east_asian_underline(device: &Device, size: Length, descent: i64) -> ((Length, Length), Length) {
    let (share, parts) = params::EAST_ASIAN_UNDERLINE_DESCENT_SHARE;
    let below =
        f_office_units::div_round(descent * share, parts) + params::EAST_ASIAN_UNDERLINE_DROP;
    let twip = Length::UNITS_PER_TWIP;
    let twips =
        f_office_units::div_round(size.units(), params::EAST_ASIAN_UNDERLINE_SIZE_PARTS * twip);
    let thickness = Length::from_units(twips * twip);
    (
        (
            -device.dots(below),
            device.line_thickness(thickness, LineRounding::Nearest),
        ),
        thickness,
    )
}

/// The depth below the baseline, in whole dots of `device`, to which the single underline from
/// the `post` table of a run of a face of `size` and the box of its double underline may reach,
/// and the thick and heavy lines in the box, or `None` where the target lets each lie wherever
/// its form puts it (`UnderlineRoom::Unbounded`). On a target of `UnderlineRoom::PixelDepth` it is the face's
/// depth below the baseline in whole pixels at the device's size, from `pixel_depth`; a size
/// beyond the pixel sizes has none.
pub(in crate::layout) fn underline_room(
    quirks: &Quirks,
    device: &Device,
    size: Length,
    pixel_depth: impl FnOnce(u16) -> Option<i64>,
) -> Option<Length> {
    match quirks.underline_room {
        UnderlineRoom::Unbounded => None,
        // quirk: UnderlineRoom::PixelDepth (src/quirks.rs)
        UnderlineRoom::PixelDepth => u16::try_from(device.count(size, Rounding::HalfUp))
            .ok()
            .and_then(pixel_depth)
            .map(|depth| device.dots(depth)),
    }
}

/// The two lines of a double, thick or heavy underline across runs whose single underlines
/// differ: on a target of `JoinedUnderline::RunLines`, those that `run_lines` gives from each
/// run's own two lines, and on every other target those that `weighted_line` gives from one line
/// of the runs' width-weighted single line, form, gap and room.
pub(in crate::layout) fn joined_underline<T>(
    quirks: &Quirks,
    (run_lines, weighted_line): (impl FnOnce() -> T, impl FnOnce() -> T),
) -> T {
    match quirks.joined_underline {
        JoinedUnderline::WeightedLine => weighted_line(),
        // quirk: JoinedUnderline::RunLines (src/quirks.rs)
        JoinedUnderline::RunLines => run_lines(),
    }
}

/// The rule that places the plot area of the drawn chart `chart` on the target, or `None` where
/// the target does not draw it ([`PlotRules::rule`]).
pub(in crate::layout) fn chart_plot_rule(quirks: &Quirks, chart: &Columns) -> Option<PlotRule> {
    // quirk: ChartPlotArea (src/quirks.rs)
    PlotRules::of(quirks).rule(chart).ok()
}

/// Whether a manual plot area moves up for labels turned 45 degrees that hang from an axis inside it
/// (`ChartManualPlotMoves::ForTurnedLabels`); else it stays where the file writes it.
pub(in crate::layout) fn chart_manual_plot_moves(quirks: &Quirks) -> bool {
    match quirks.chart_manual_plot_moves {
        ChartManualPlotMoves::Never => false,
        // quirk: ChartManualPlotMoves::ForTurnedLabels (src/quirks.rs)
        ChartManualPlotMoves::ForTurnedLabels => true,
    }
}

/// The value axis and the plot area of a chart whose plot area comes from its labels' lines,
/// from `fitted`, the axis of its values and its plot area: on a target whose automatic axis
/// takes as many units as the labels' lines leave room for (`ChartAxisRoom::LabelLines`),
/// those that `roomed` gives for `fitted`, and `fitted` elsewhere.
pub(in crate::layout) fn chart_axis_room<T>(
    quirks: &Quirks,
    fitted: T,
    roomed: impl FnOnce(T) -> Option<T>,
) -> Option<T> {
    match quirks.chart_axis_room {
        ChartAxisRoom::Values => Some(fitted),
        // quirk: ChartAxisRoom::LabelLines (src/quirks.rs)
        ChartAxisRoom::LabelLines => roomed(fitted),
    }
}

/// How a target strokes the outline `outline` of a pie's slice, whose line resolves against
/// `theme`: under `ChartSliceOutline::RoundJoins`, a single line of one solid color, with no
/// dash, a width above 0 and a round join or none, is stroked in its paint
/// ([`translucent_paint`]) at its width with round joins; every other outline is left out, and so
/// is every outline under `Unknown`. A slice without an outline has no stroke.
pub(in crate::layout) fn slice_stroke(
    quirks: &Quirks,
    outline: Option<&SliceOutline>,
    theme: &ShapeTheme,
) -> SliceStroke {
    let Some(outline) = outline else {
        return SliceStroke::None;
    };
    match quirks.chart_slice_outline {
        ChartSliceOutline::Unknown => SliceStroke::LeftOut,
        // quirk: ChartSliceOutline::RoundJoins (src/quirks.rs)
        ChartSliceOutline::RoundJoins => {
            let round = matches!(outline.join, LineJoin::Unwritten | LineJoin::Round);
            let single = outline.look.compound == CompoundLine::Single;
            match outline.look.line(theme) {
                Some((rgb, alpha, width))
                    if round
                        && single
                        && outline.solid_fill
                        && !outline.dashed
                        && width > Length::ZERO =>
                {
                    SliceStroke::Round {
                        paint: translucent_paint(quirks, (rgb, alpha)),
                        width,
                    }
                }
                _ => SliceStroke::LeftOut,
            }
        }
    }
}

/// How a pie's slice is outlined ([`slice_stroke`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SliceStroke {
    /// The slice has no outline.
    None,
    /// Stroked along the slice's edge in `paint`, `width` wide, with round joins.
    Round {
        /// The line's paint.
        paint: SolidPaint,
        /// The line's width.
        width: Length,
    },
    /// The slice has an outline that the target does not draw.
    LeftOut,
}

/// The values that the chart `chart` shows: under `ChartDisplayUnits::Divided`, a chart whose
/// value axis writes display units shows the values of each series divided by the unit of the
/// axis that it stands on ([`Columns::in_display_units`]); under `Unknown`, and where a quotient
/// leaves the range of a decimal, it shows its whole values, and the units are left out. A chart
/// without display units shows its values.
pub(in crate::layout) fn chart_units(quirks: &Quirks, chart: &Columns) -> ChartUnits {
    if !chart.writes_display_units() {
        return ChartUnits::Whole;
    }
    match quirks.chart_display_units {
        ChartDisplayUnits::Unknown => ChartUnits::LeftOut,
        // quirk: ChartDisplayUnits::Divided (src/quirks.rs)
        ChartDisplayUnits::Divided => chart
            .in_display_units()
            .map_or(ChartUnits::LeftOut, |divided| {
                ChartUnits::Divided(Box::new(divided))
            }),
    }
}

/// Whether the items of the chart `shown`, laid out in the display units of its value axes,
/// hold the label of each unit that it shows: under `ChartUnitLabel::TopOfAxis`, enables
/// drawing every supported display unit label ([`Columns::unit_label`] on the primary left value
/// axis and [`crate::chart::SecondaryValueAxis::unit_label`] on a secondary right value axis, alone or beside
/// an axis title) on an automatic plot area ([`Columns::label_units_at_top`]); under `Unknown`,
/// and in every other form, the labels are left out. A chart that shows no label holds every one.
pub(in crate::layout) fn chart_unit_label(quirks: &Quirks, shown: &mut Columns) -> bool {
    if !shown.shows_unit_label() {
        return true;
    }
    match quirks.chart_unit_label {
        ChartUnitLabel::Unknown => false,
        // quirk: ChartUnitLabel::TopOfAxis (src/quirks.rs)
        ChartUnitLabel::TopOfAxis => shown.label_units_at_top(),
    }
}

/// The widest line of the text of a data label whose left and right insets together are `sides`,
/// in a chart frame `frame_width` wide: under `ChartLabelWrap::FifthOfFrame`, a fifth
/// ([`params::CHART_LABEL_WRAP_PARTS`]) of the frame's width less `sides`; under `Unknown`,
/// none, and the label breaks only where its text holds a line break.
pub(in crate::layout) fn chart_label_wrap(
    quirks: &Quirks,
    frame_width: Length,
    sides: Length,
) -> Option<Length> {
    match quirks.chart_label_wrap {
        ChartLabelWrap::Unknown => None,
        // quirk: ChartLabelWrap::FifthOfFrame (src/quirks.rs)
        ChartLabelWrap::FifthOfFrame => {
            Some(frame_width.div_toward_zero(params::CHART_LABEL_WRAP_PARTS) - sides)
        }
    }
}

/// The values that a chart shows ([`chart_units`]).
#[derive(Debug, PartialEq, Eq)]
pub(in crate::layout) enum ChartUnits {
    /// Its values: the chart writes no display units.
    Whole,
    /// The same chart with its values in the display units of its value axes.
    Divided(Box<Columns>),
    /// Its whole values, although it writes display units, which the target does not draw.
    LeftOut,
}

/// Whether a chart of lines or of scatter points paints the line of its axis across the bottom
/// before its series' lines and markers (`ChartAxisOrder::BeforeLines`), rather than after
/// them as a column chart does.
pub(in crate::layout) const fn chart_axis_before_lines(quirks: &Quirks) -> bool {
    match quirks.chart_axis_order {
        ChartAxisOrder::Unknown => false,
        // quirk: ChartAxisOrder::BeforeLines (src/quirks.rs)
        ChartAxisOrder::BeforeLines => true,
    }
}

/// Whether a line chart's series lines show only inside the clip of a scatter chart's series
/// lines (`ChartLineClip::PlotArea`), rather than unclipped.
pub(in crate::layout) const fn chart_line_clip(quirks: &Quirks) -> bool {
    match quirks.chart_line_clip {
        ChartLineClip::Unknown => false,
        // quirk: ChartLineClip::PlotArea (src/quirks.rs)
        ChartLineClip::PlotArea => true,
    }
}

/// The data labels that show a drawn clustered column chart's values, which `drawn` places at the
/// outer end of their bars, on a target that draws them (`ChartDataLabels::OuterEnd`); `None`
/// where the target leaves them out, and the chart is drawn without them, with a warning.
pub(in crate::layout) fn chart_data_labels<T>(
    quirks: &Quirks,
    drawn: impl FnOnce() -> Option<T>,
) -> Option<T> {
    match quirks.chart_data_labels {
        ChartDataLabels::LeftOut => None,
        // quirk: ChartDataLabels::OuterEnd (src/quirks.rs)
        ChartDataLabels::OuterEnd => drawn(),
    }
}

/// Whether a drawing placed down from its line (`from_line`, which is evaluated only there)
/// waits for that line, where the target counts it from the line's top
/// (`FromLine::LineTop`). `None` where it counts from the paragraph's top.
pub(in crate::layout) fn line_top_drawing<T>(
    quirks: &Quirks,
    from_line: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.from_line {
        // quirk: FromLine::LineTop (src/quirks.rs)
        FromLine::LineTop => Some(from_line()),
        FromLine::ParagraphTop => None,
    }
}

/// The height of a drawing of `height` that the band of its wrap takes below the drawing's top:
/// all of it, or the whole twips of it (`BandHeight::WholeTwips`).
pub(in crate::layout) fn band_height(quirks: &Quirks, height: Length) -> Length {
    match quirks.band_height {
        BandHeight::Exact => height,
        // quirk: BandHeight::WholeTwips (src/quirks.rs)
        BandHeight::WholeTwips => height.toward_zero_whole(Length::UNITS_PER_TWIP),
    }
}

/// The wrap polygon `polygon` of a drawing beside which a line without room goes down in steps
/// of its height, where the target steps it (`BlockedLines::LineSteps`). `None` where the line
/// goes below the drawing's box.
pub(in crate::layout) fn stepped_lines<T>(quirks: &Quirks, polygon: T) -> Option<T> {
    match quirks.blocked_lines {
        BlockedLines::BelowBox => None,
        // quirk: BlockedLines::LineSteps (src/quirks.rs)
        BlockedLines::LineSteps => Some(polygon),
    }
}

/// The outline `outline` of a tight or through wrap's polygon that is not a rectangle, which a
/// line meets on its band where the target follows it (`PolygonWrap::Outline`). `None` where
/// the line meets the polygon's bounds.
pub(in crate::layout) fn wrap_outline<T>(quirks: &Quirks, outline: T) -> Option<T> {
    match quirks.polygon_wrap {
        PolygonWrap::Bounds => None,
        // quirk: PolygonWrap::Outline (src/quirks.rs)
        PolygonWrap::Outline => Some(outline),
    }
}

/// The height of the band down from a line's top over which it meets wraps beside which text
/// flows: its height `height`, or under automatic multiple spacing above single spacing its
/// single line `single` where the target tests that (`LineWrapBand::SingleLine`).
pub(in crate::layout) fn line_wrap_band(
    quirks: &Quirks,
    (height, single): (Length, Length),
) -> Length {
    match quirks.line_wrap_band {
        LineWrapBand::WholeLine => height,
        // quirk: LineWrapBand::SingleLine (src/quirks.rs)
        LineWrapBand::SingleLine => single.min(height),
    }
}

/// Whether a wrap on a line's left moves the line's start to the wrap edge where the edge plus
/// the part of the start that the line keeps past it lies right of its own start: under
/// `WrapEdgeMove::KeptPastStart`, and for a frame or a floating table below compatibility mode
/// 15 (`whole`, which keeps its whole start past the edge) on every target. Otherwise only an
/// edge right of the line's own start moves it.
pub(in crate::layout) const fn kept_start_moves(quirks: &Quirks, whole: bool) -> bool {
    match quirks.wrap_edge_move {
        WrapEdgeMove::EdgePastStart => whole,
        // quirk: WrapEdgeMove::KeptPastStart (src/quirks.rs)
        WrapEdgeMove::KeptPastStart => true,
    }
}

/// The grid in half-EMUs on which the drawing's width and height, cut toward zero, and the
/// corners of a tight or through wrap's polygon, toward zero from their shares of them, lie: none
/// where the corners lie at their exact shares, or the twip where the target puts them on whole
/// twips (`PolygonPlace::TwipCorners`).
pub(in crate::layout) const fn polygon_grid(quirks: &Quirks) -> Option<i64> {
    match quirks.polygon_place {
        PolygonPlace::Exact => None,
        // quirk: PolygonPlace::TwipCorners (src/quirks.rs)
        PolygonPlace::TwipCorners => Some(Length::UNITS_PER_TWIP),
    }
}

/// How far a line without room beside a tight or through wrap goes down from its own top in
/// steps of `step`, when the wrap's bottom lies `room` below that top: the least whole number of
/// steps that reaches the bottom, or that passes it where a step on the bottom still meets the
/// wrap (`StepEnd::PastBottom`).
pub(in crate::layout) fn step_end(quirks: &Quirks, room: Length, step: Length) -> Length {
    match quirks.step_end {
        StepEnd::AtBottom => room.up_to_whole(step.units()),
        // quirk: StepEnd::PastBottom (src/quirks.rs)
        StepEnd::PastBottom => (room + Length::from_units(1)).up_to_whole(step.units()),
    }
}

/// Whether a paragraph forecasts its widow break again from a line where a drawing beside it
/// breaks the rest of its lines again (`WidowForecast::AsWrapped`); otherwise the forecast of
/// the paragraph's start, from the lines at the column's whole width, stays.
pub(in crate::layout) fn widows_as_wrapped(quirks: &Quirks) -> bool {
    match quirks.widow_forecast {
        WidowForecast::WholeWidth => false,
        // quirk: WidowForecast::AsWrapped (src/quirks.rs)
        WidowForecast::AsWrapped => true,
    }
}

/// The text `text` of a text box, cut inside its outline by `cut` where the target cuts it
/// (`TextBoxClip::InsideOutline`), and as it is where the text overflows.
pub(in crate::layout) fn outline_clip<T>(quirks: &Quirks, text: T, cut: impl FnOnce(T) -> T) -> T {
    match quirks.text_box_clip {
        // quirk: TextBoxClip::InsideOutline (src/quirks.rs)
        TextBoxClip::InsideOutline => cut(text),
        TextBoxClip::Overflow => text,
    }
}

/// The section `section` of a text box's text, without its columns where the target lays out a
/// box's text in one column (`TextBoxColumns::OneColumn`).
pub(in crate::layout) fn text_box_section(
    quirks: &Quirks,
    mut section: crate::body::Section,
) -> crate::body::Section {
    // quirk: TextBoxColumns::OneColumn (src/quirks.rs)
    if quirks.text_box_columns == TextBoxColumns::OneColumn {
        section.columns = crate::body::Columns::default();
    }
    section
}

/// How a target lays out SmartArt shape text (`dsp:txBody`) with automatic line spacing below or
/// above single spacing.
#[derive(Clone, Copy, Debug)]
pub(in crate::layout) struct SmartArtSpacing {
    full_descent: bool,
}

impl SmartArtSpacing {
    /// Reads the target's SmartArt line-spacing rule from `quirks`.
    pub(in crate::layout) fn of(quirks: &Quirks) -> Self {
        let full_descent = match quirks.smartart_low_spacing {
            // quirk: SmartArtLowSpacing::ScaledAscent (src/quirks.rs)
            SmartArtLowSpacing::ScaledAscent => false,
            // quirk: SmartArtLowSpacing::FullDescent (src/quirks.rs)
            SmartArtLowSpacing::FullDescent => true,
        };
        Self { full_descent }
    }

    /// The baseline offset below its top of a SmartArt line with automatic spacing below single
    /// spacing: `height - descent` under `FullDescent`, or `baseline` under `ScaledAscent`.
    pub(in crate::layout) fn low_baseline(
        self,
        (height, descent): (Length, Length),
        baseline: Length,
    ) -> Length {
        if self.full_descent {
            height - descent
        } else {
            baseline
        }
    }

    /// The baseline offset below its top of a SmartArt line with automatic spacing above single
    /// spacing under `FullDescent`:
    /// `min(ascent, part/whole * single) + part/whole * (height - single)` for
    /// [`params::SMARTART_TALL_BASELINE_SHARE`], or `None` under `ScaledAscent`.
    pub(in crate::layout) fn tall_baseline(
        self,
        (ascent, descent, height): (Length, Length, Length),
    ) -> Option<Length> {
        if !self.full_descent {
            return None;
        }
        let (part, whole) = params::SMARTART_TALL_BASELINE_SHARE;
        let single = ascent + descent;
        let base = ascent.min(Length::from_units(single.units() * part / whole));
        let extra = Length::from_units((height - single).units() * part / whole);
        Some(base + extra)
    }

    /// Where a SmartArt shape's text ends: at the bottom of its last line's text
    /// (`top + unrounded_baseline + descent`) when that line has automatic spacing above single
    /// spacing under `FullDescent`, or `fallback` otherwise.
    pub(in crate::layout) fn text_end(
        self,
        last: Option<&super::PlacedLine>,
        fallback: Length,
    ) -> Length {
        if self.full_descent
            && let Some(last) = last
            && matches!(
                last.spacing,
                crate::props::LineSpacing::Auto(n) if n > f_office_units::scale::LINE
            )
        {
            last.top + last.unrounded_baseline + last.descent
        } else {
            fallback
        }
    }
}

/// How far the last line of a DrawingML text box's text moves down from the place of its spacing,
/// from `lines`, the records of the box's lines, and the box's exact top `box_top`, its `height`
/// and its bottom inset `bottom`: none under `BoxLastLine::Spaced`, and under
/// `BoxLastLine::RoomBelow` the [`room_below_drop`] of the lines above the box's text bottom,
/// which runs to the box's text top ([`box_text_top`]) with the height cut to whole twips, less
/// the bottom inset.
pub(in crate::layout) fn box_last_line_drop(
    quirks: &Quirks,
    device: &Device,
    lines: &[super::PlacedLine],
    (box_top, height, bottom): (Length, Length, Length),
) -> Length {
    match quirks.box_last_line {
        BoxLastLine::Spaced => Length::ZERO,
        // quirk: BoxLastLine::RoomBelow (src/quirks.rs)
        BoxLastLine::RoomBelow => {
            let text_bottom = box_text_top(quirks, box_top)
                + height.down_to_whole(Length::UNITS_PER_TWIP)
                - bottom;
            room_below_drop(device, lines, text_bottom, Room::Exact)
        }
    }
}

/// How far the last line of a frame with a height moves down from the place of its spacing,
/// from `lines`, the records of the frame's lines, and `height_bottom`, the frame's top plus its
/// height `w:h`, exact or at least, or `None` for a frame without a height: none under
/// `FrameLastLine::Spaced` or for such a frame, and under `FrameLastLine::RoomOnDots` the
/// [`room_below_drop`] of the lines above that bottom on the dots: none where they reach below
/// it, and no move down where less than a dot of room lies below the line on the dots.
pub(in crate::layout) fn frame_last_line_drop(
    quirks: &Quirks,
    device: &Device,
    lines: &[super::PlacedLine],
    height_bottom: Option<Length>,
) -> Length {
    match (quirks.frame_last_line, height_bottom) {
        // quirk: FrameLastLine::RoomOnDots (src/quirks.rs)
        (FrameLastLine::RoomOnDots, Some(bottom)) => {
            room_below_drop(device, lines, bottom, Room::OnDots)
        }
        _ => Length::ZERO,
    }
}

/// How far the last of `lines`, the records of the lines of a box of text that ends at
/// `text_bottom`, moves down from the place of its spacing by the room below it: none unless
/// every line lies outside tables, in single spacing ([`takes_single`]) without space before or
/// after, the last line is of the form [`super::BaselineForm::SingleTop`] or
/// [`super::BaselineForm::SingleBottom`] and room lies below it. The last line then sits below
/// its rounded top (the exact top rounded to the nearest dot) by the larger of its exact ascent,
/// rounded, and its bottom less its rounded descent: its bottom lies the rounded sum of its exact
/// height and the room below it less that room rounded below its top. Under [`Room::OnDots`],
/// a line moves down only where the room on the dots is at least a dot too.
fn room_below_drop(
    device: &Device,
    lines: &[super::PlacedLine],
    text_bottom: Length,
    counted: Room,
) -> Length {
    let Some(line) = lines.last() else {
        return Length::ZERO;
    };
    let single = line.ascent + line.descent;
    let room = text_bottom - (line.top + single);
    let single_spaced = |line: &super::PlacedLine| {
        line.area == super::LineArea::OutsideTables
            && takes_single(line.spacing, line.ascent + line.descent)
            && line.before == Length::ZERO
            && line.after == Length::ZERO
    };
    if !lines.iter().all(single_spaced) || room < Length::ZERO {
        return Length::ZERO;
    }
    // Where the spacing puts the baseline below the line's rounded top, and the line's bottom on
    // the dots.
    let (spaced, dots_bottom) = match line.baseline_form {
        super::BaselineForm::SingleTop => (
            device.rounded_down_baseline((line.ascent, line.descent), single, false),
            device.snap(line.top) + device.snap(single),
        ),
        super::BaselineForm::SingleBottom => (
            line.top + line.baseline - device.snap(line.top),
            device.snap(line.top + single),
        ),
        _ => return Length::ZERO,
    };
    let line_bottom = device.snap(single + room) - device.snap(room);
    let offset = device
        .snap(line.ascent)
        .max(line_bottom - device.snap(line.descent));
    let drop = offset - spaced;
    if counted == Room::OnDots && device.snap(text_bottom) - dots_bottom < device.dots(1) {
        return drop.min(Length::ZERO);
    }
    drop
}

/// Which room below a last line [`room_below_drop`] asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Room {
    /// Room below the line's exact bottom.
    Exact,
    /// Room below the line's exact bottom, and at least a dot between the line's bottom on the
    /// dots and the bottom of the box of text rounded to the nearest dot for a line that the
    /// room moves down.
    OnDots,
}

/// Whether a line of the spacing `spacing` whose single height is `single` is a single line:
/// one whole line of automatic spacing, or at-least spacing whose minimum is at most `single`,
/// which leaves the line its single height.
fn takes_single(spacing: LineSpacing, single: Length) -> bool {
    match spacing {
        LineSpacing::AtLeast(minimum) => minimum <= single,
        _ => spacing == LineSpacing::SINGLE,
    }
}

/// How far inside the left and right edges of a DrawingML text box its text keeps its side
/// insets, from `half_outline`, the exact half of the outline's width: that half rounded to the
/// nearest whole twip (exact half twips rounding down) under `BoxOutlineLeft::WholeTwipsHalf`.
pub(in crate::layout) fn box_outline_left(quirks: &Quirks, half_outline: Length) -> Length {
    match quirks.box_outline_left {
        // quirk: BoxOutlineLeft::WholeTwipsHalf (src/quirks.rs)
        BoxOutlineLeft::WholeTwipsHalf => nearest_twip_half_down(half_outline),
        BoxOutlineLeft::ExactHalf => half_outline,
    }
}

/// The share of an area of the page, in thousandths of a percent, that a drawing's place or
/// size takes from the share `share` that its file gives: the share as written under
/// `AreaShare::AsWritten`, or that share cut toward zero to whole tenths of a percent under
/// `AreaShare::WholeTenths`.
pub(in crate::layout) fn area_share(quirks: &Quirks, share: i64) -> i64 {
    match quirks.area_share {
        AreaShare::AsWritten => share,
        // quirk: AreaShare::WholeTenths (src/quirks.rs)
        AreaShare::WholeTenths => share - share % params::AREA_SHARE_STEP,
    }
}

/// Whether a floating drawing that is aligned across and placed down by an offset, in a
/// compatibility mode below 15, lies the top of its effect extent below the offset's place: only
/// a VML shape with an active shadow (`vml_shadow`) under `AlignedEffectTop::VmlShadows`, and
/// every drawing under `AlignedEffectTop::AllDrawings`.
pub(in crate::layout) const fn aligned_effect_top(quirks: &Quirks, vml_shadow: bool) -> bool {
    match quirks.aligned_effect_top {
        AlignedEffectTop::VmlShadows => vml_shadow,
        // quirk: AlignedEffectTop::AllDrawings (src/quirks.rs)
        AlignedEffectTop::AllDrawings => true,
    }
}

/// The extents around a floating VML drawing of the written `width` and `height` that an
/// alignment aligns together with it, from its effect extents `effect`: those extents under
/// `VmlAlignedBox::Side`, or under `VmlAlignedBox::PixelBox` the right and the bottom extents
/// grown, where they are smaller, to the room from the width and the height to the drawing's
/// pixel box: each in the nearest whole pixel of `VML_ALIGNED_PIXELS_PER_INCH`, a half up, when
/// that is larger. The drawing stays at the box's left and top.
pub(in crate::layout) fn vml_aligned_extents(
    quirks: &Quirks,
    effect: Edges<Length>,
    (width, height): (Length, Length),
) -> Edges<Length> {
    match quirks.vml_aligned_box {
        VmlAlignedBox::Side => effect,
        // quirk: VmlAlignedBox::PixelBox (src/quirks.rs)
        VmlAlignedBox::PixelBox => {
            let pixel = Length::UNITS_PER_INCH / params::VML_ALIGNED_PIXELS_PER_INCH;
            let room = |side: Length| (side.nearest_whole(pixel) - side).max(Length::ZERO);
            Edges {
                right: effect.right.max(room(width)),
                bottom: effect.bottom.max(room(height)),
                ..effect
            }
        }
    }
}

/// The width or the height of a drawing from `part`, the part of an area of the page that its
/// share takes: that part under `ShareSize::Exact`, or the nearest whole twip to it under
/// `ShareSize::NearestTwip`.
pub(in crate::layout) fn share_size(quirks: &Quirks, part: Length) -> Length {
    match quirks.share_size {
        ShareSize::Exact => part,
        // quirk: ShareSize::NearestTwip (src/quirks.rs)
        ShareSize::NearestTwip => part.nearest_whole(Length::UNITS_PER_TWIP),
    }
}

/// `length` rounded to the nearest whole twip, an exact half twip down; none for no length.
fn nearest_twip_half_down(length: Length) -> Length {
    if length <= Length::ZERO {
        Length::ZERO
    } else {
        Length::from_units(length.units() + Length::UNITS_PER_TWIP / 2 - 1)
            .down_to_whole(Length::UNITS_PER_TWIP)
    }
}

/// The top that the text of a DrawingML text box counts its top inset from, from the box's
/// exact top `box_top`: that top rounded to the nearest whole twip under
/// `BoxTextTop::NearestTwipTop`.
pub(in crate::layout) fn box_text_top(quirks: &Quirks, box_top: Length) -> Length {
    match quirks.box_text_top {
        // quirk: BoxTextTop::NearestTwipTop (src/quirks.rs)
        BoxTextTop::NearestTwipTop => box_top.nearest_whole(Length::UNITS_PER_TWIP),
        BoxTextTop::ExactTop => box_top,
    }
}

/// How far below the top edge of a DrawingML text box its text starts, from its top `inset`
/// and `half_outline`, the exact half of the outline's width, which lies inside the edge: their
/// sum rounded to the nearest whole twip, an exact half twip down, under
/// `BoxTextTop::NearestTwipTop`, and else their exact sum.
pub(in crate::layout) fn box_top_inset(
    quirks: &Quirks,
    inset: Length,
    half_outline: Length,
) -> Length {
    match quirks.box_text_top {
        // quirk: BoxTextTop::NearestTwipTop (src/quirks.rs)
        BoxTextTop::NearestTwipTop => nearest_twip_half_down(inset + half_outline),
        BoxTextTop::ExactTop => inset + half_outline,
    }
}

/// The height of a text box that fits its text, from `exact`, its exact height from its top to
/// the end of its text and its bottom inset with the insets capped at `declared`, the box's
/// height in the file: under `FittedBoxHeight::WholeTwips`, the height `text` of its text
/// rounded to the nearest whole twip, a half up, and its insets above and below the text, `top`
/// and `bottom` with the part of the outline inside each edge, each rounded to the nearest whole
/// twip with an exact half down. The two insets together stay at most `declared`, as in `exact`.
pub(in crate::layout) fn fitted_box_height(
    quirks: &Quirks,
    exact: Length,
    text: Length,
    (top, bottom): (Length, Length),
    declared: Length,
) -> Length {
    match quirks.fitted_box_height {
        FittedBoxHeight::Exact => exact,
        // quirk: FittedBoxHeight::WholeTwips (src/quirks.rs)
        FittedBoxHeight::WholeTwips => {
            let insets = nearest_twip_half_down(top) + nearest_twip_half_down(bottom);
            text.nearest_whole(Length::UNITS_PER_TWIP) + insets
                - (insets - declared).max(Length::ZERO)
        }
    }
}

/// The insets of a VML text box's text from the edges of its box, from its own `insets` and
/// the width of its `outline`: inside the outline under `VmlBoxOutline::InsideRoundedHalf`,
/// half the width rounded up to whole twips at the left and top and the rest at the right and
/// bottom, and else from the outline's middle.
pub(in crate::layout) fn vml_box_insets(
    quirks: &Quirks,
    insets: Edges<Length>,
    outline: Length,
) -> Edges<Length> {
    match quirks.vml_box_outline {
        // quirk: VmlBoxOutline::InsideRoundedHalf (src/quirks.rs)
        VmlBoxOutline::InsideRoundedHalf => {
            let lead = outline
                .up_to_whole(2 * Length::UNITS_PER_TWIP)
                .div_toward_zero(2);
            let rest = outline - lead;
            Edges {
                top: insets.top + lead,
                right: insets.right + rest,
                bottom: insets.bottom + rest,
                left: insets.left + lead,
            }
        }
        VmlBoxOutline::Middle => insets,
    }
}

/// How far a frame placed at an offset across lies left of that offset: a twip under
/// `FrameLeft::TwipLeft`.
pub(in crate::layout) fn frame_shift_left(quirks: &Quirks) -> Length {
    match quirks.frame_left {
        // quirk: FrameLeft::TwipLeft (src/quirks.rs)
        FrameLeft::TwipLeft => Length::from_units(Length::UNITS_PER_TWIP),
        FrameLeft::AtOffset => Length::ZERO,
    }
}

/// The bottom down to which the box of a frame's last paragraph reaches when the frame's
/// paragraphs end above it: under `FrameLastBox::ToFrameBottom`, `height_bottom`, the frame's top
/// plus its height, for a frame with a height, exact or at least; none under
/// `FrameLastBox::ToLastLine`, where the box ends below the paragraph's last line.
pub(in crate::layout) fn frame_last_box_bottom(
    quirks: &Quirks,
    height_bottom: Option<Length>,
) -> Option<Length> {
    match quirks.frame_last_box {
        // quirk: FrameLastBox::ToFrameBottom (src/quirks.rs)
        FrameLastBox::ToFrameBottom => height_bottom,
        FrameLastBox::ToLastLine => None,
    }
}

/// How far a frame placed from `anchor` at an offset down lies above that offset: one twip from
/// the page or the margin under `FrameTop::TwipHigher`, else none.
pub(in crate::layout) fn frame_rise(quirks: &Quirks, anchor: Anchor) -> Length {
    match (quirks.frame_top, anchor) {
        // quirk: FrameTop::TwipHigher (src/quirks.rs)
        (FrameTop::TwipHigher, Anchor::Page | Anchor::Margin) => {
            Length::from_units(Length::UNITS_PER_TWIP)
        }
        _ => Length::ZERO,
    }
}

/// Whether the cursor starts its twips rest at the top of a frame, as at the body's top at the
/// top margin: under `FrameTwips::FromTop`, where the top lies at whole twips from the page's
/// top ([`super::line::height::twips_rest`]); never under `FrameTwips::Unstarted`.
pub(in crate::layout) fn frame_starts_twips(quirks: &Quirks) -> bool {
    match quirks.frame_twips {
        // quirk: FrameTwips::FromTop (src/quirks.rs)
        FrameTwips::FromTop => true,
        FrameTwips::Unstarted => false,
    }
}

/// Whether the cursor starts its twips rest at a header's top, the header distance from the
/// page's top, and the body below a header that reaches past the top margin goes on with the
/// rest at the header's end: under `HeaderTwips::FromDistance`; never under
/// `HeaderTwips::Unstarted`.
pub(in crate::layout) fn header_starts_twips(quirks: &Quirks) -> bool {
    match quirks.header_twips_rest {
        // quirk: HeaderTwips::FromDistance (src/quirks.rs)
        HeaderTwips::FromDistance => true,
        HeaderTwips::Unstarted => false,
    }
}

/// How much wider than its line a frame without a width that holds one line is: half a twip
/// under `FrameFittedWidth::HalfTwipWider`.
pub(in crate::layout) fn frame_fitted_room(quirks: &Quirks) -> Length {
    match quirks.frame_fitted_width {
        // quirk: FrameFittedWidth::HalfTwipWider (src/quirks.rs)
        FrameFittedWidth::HalfTwipWider => params::FRAME_FITTED_ROOM,
        FrameFittedWidth::Line => Length::ZERO,
    }
}

/// The text of a `STYLEREF` field taken from the page, `text`, as the target shows it: a
/// no-break space as a plain space (`StyleRefNoBreakSpace::Plain`), and without the spaces at
/// its end (`StyleRefTrailingSpaces::Dropped`).
pub(in crate::layout) fn style_ref_text(quirks: &Quirks, text: String) -> String {
    let text = match quirks.style_ref_no_break_space {
        StyleRefNoBreakSpace::Kept => text,
        // quirk: StyleRefNoBreakSpace (src/quirks.rs)
        StyleRefNoBreakSpace::Plain => text.replace('\u{a0}', " "),
    };
    match quirks.style_ref_trailing_spaces {
        StyleRefTrailingSpaces::Kept => text,
        // quirk: StyleRefTrailingSpaces (src/quirks.rs)
        StyleRefTrailingSpaces::Dropped => text.trim_end_matches(' ').to_owned(),
    }
}

/// The advance added by `w:autoSpaceDE` / `w:autoSpaceDN` and the portion stepped on its own in
/// whole dots by the layout device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::layout) struct AutoSpace {
    /// Width added to the glyph's advance.
    pub advance: Length,
    /// Width stepped in whole dots on its own by the layout device, or zero when summed into the
    /// glyph's advance before rounding.
    pub extra: Length,
}

/// The space that `w:autoSpaceDE` or `w:autoSpaceDN` adds to the first glyph of an East Asian /
/// Latin or East Asian / digit pair for a face of `size` and `metrics` under `quirks`, where
/// `extra_pitch` is the sum of any active `w:docGrid/@w:charSpace` pitch and the run's full-cell
/// `w:spacing` pitch (`2 * w:spacing` when `w:balanceSingleByteDoubleByteWidth` is set, else
/// `w:spacing`), and `balanced` is whether `w:balanceSingleByteDoubleByteWidth` is set with a
/// half-em balance unit.
pub(in crate::layout) fn east_asian_auto_space(
    quirks: &Quirks,
    size: Length,
    extra_pitch: Length,
    metrics: &crate::FaceMetrics,
    balanced: bool,
) -> AutoSpace {
    let quarter = (size + extra_pitch)
        .max(Length::ZERO)
        .div_toward_zero(crate::params::EAST_ASIAN_SPACING_PARTS);
    // quirk: EastAsianAutoSpace (src/quirks.rs)
    match quirks.east_asian_auto_space {
        crate::quirks::EastAsianAutoSpace::QuarterEm => AutoSpace {
            advance: quarter,
            extra: Length::ZERO,
        },
        crate::quirks::EastAsianAutoSpace::AverageWidthHalf => {
            let width = if !balanced && !metrics.east_asian && metrics.average_width > 0 {
                let em = i64::from(metrics.units_per_em.max(1));
                let scaled = Length::from_units(f_office_units::div_round(
                    i64::from(metrics.average_width) * size.units(),
                    em,
                ));
                (scaled.div_toward_zero(2)
                    + extra_pitch.div_toward_zero(crate::params::EAST_ASIAN_SPACING_PARTS))
                .max(Length::ZERO)
            } else {
                quarter
            };
            AutoSpace {
                advance: width,
                extra: width,
            }
        }
    }
}

/// Where the first word of a paragraph without a label counts from in the paragraph's least width
/// in a cell, in a document of the rules `mode_rules`, where its first line starts at
/// `first_start` and its later lines at `start` (the left indent): from the first line's start
/// in every mode (`FirstLineLeastWidth::Counted`), or, before `FIRST_LINE_LEAST_WIDTH_MODE`
/// (`ByMode`), from the left indent where the first line starts right of it.
pub(in crate::layout) fn least_width_first_start(
    quirks: &Quirks,
    mode_rules: ModeRules,
    first_start: Length,
    start: Length,
) -> Length {
    match quirks.first_line_least_width {
        // quirk: FirstLineLeastWidth::ByMode (src/quirks.rs)
        FirstLineLeastWidth::ByMode if !mode_rules.counts_first_line_in_least_width() => {
            first_start.min(start)
        }
        FirstLineLeastWidth::Counted | FirstLineLeastWidth::ByMode => first_start,
    }
}

/// Where a paragraph that names no East Asian language, in a document whose settings name none,
/// breaks between East Asian characters as where only the settings name one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum UnnamedBreaks {
    /// Nowhere: a run of East Asian characters stays one word.
    Nowhere,
    /// In its least width in a cell, while its lines keep such a run whole.
    LeastWidth,
    /// In its lines and its least width in a cell.
    Everywhere,
}

/// Where a paragraph that names no East Asian language, in a document whose settings name none,
/// breaks between East Asian characters as where only the settings name one: nowhere
/// (`UnnamedEastAsianBreaks::Whole`), or (`ByDefaults`) everywhere where the document's run
/// defaults name an East Asian font in their East Asian slot (`east_asian_default`), else in its
/// least width where the settings' `w:useFELayout` asks for it (`least_width`).
pub(in crate::layout) fn unnamed_east_asian_breaks(
    quirks: &Quirks,
    east_asian_default: bool,
    least_width: UnnamedLeastWidth,
) -> UnnamedBreaks {
    match quirks.unnamed_east_asian_breaks {
        UnnamedEastAsianBreaks::Whole => UnnamedBreaks::Nowhere,
        // quirk: UnnamedEastAsianBreaks::ByDefaults (src/quirks.rs)
        UnnamedEastAsianBreaks::ByDefaults if east_asian_default => UnnamedBreaks::Everywhere,
        UnnamedEastAsianBreaks::ByDefaults => match least_width {
            UnnamedLeastWidth::Breaks => UnnamedBreaks::LeastWidth,
            UnnamedLeastWidth::Whole => UnnamedBreaks::Nowhere,
        },
    }
}

/// The extra right indent added by `w:adjustRightInd` to a top-level body paragraph under
/// `w:docGrid w:type="linesAndChars"` (`CharGridRightIndent::SnapColumn`), or `None` when the target
/// leaves the written right indent unchanged (`CharGridRightIndent::Kept`).
pub(in crate::layout) fn grid_right_indent(
    quirks: &Quirks,
    mode_rules: ModeRules,
    column: Length,
    grid_step: Length,
) -> Option<Length> {
    match quirks.char_grid_right_indent {
        crate::quirks::CharGridRightIndent::Kept => None,
        // quirk: CharGridRightIndent::SnapColumn (src/quirks.rs)
        crate::quirks::CharGridRightIndent::SnapColumn => Some(
            if mode_rules.adjusts_grid_right_indent()
                && column > Length::ZERO
                && grid_step > Length::ZERO
            {
                let twips = (column.units() % grid_step.units()) / Length::UNITS_PER_TWIP;
                Length::from_units(twips * Length::UNITS_PER_TWIP)
            } else {
                Length::ZERO
            },
        ),
    }
}

/// Which spaces of a paragraph `w:balanceSingleByteDoubleByteWidth` balances when
/// `w:wordWrap w:val="0"` is not already balancing every plain space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum SpaceBalance {
    /// Do not balance spaces.
    None,
    /// Balance consecutive, leading, after-break/tab, and East-Asian-adjacent spaces, using
    /// average-width fallback for non-East-Asian runs (`w:balanceSingleByteDoubleByteWidth`).
    /// When `width_share_mode` (mode 15+) is true, native half-em spaces that are not isolated
    /// between two East Asian characters become `SpaceKind::BalancedStretch` (stretching on
    /// positive expansion without shrinking) rather than `SpaceKind::Balanced`.
    ConsecutiveAndLeading { width_share_mode: bool },
    /// Without `w:balanceSingleByteDoubleByteWidth`, before mode 15 under `w:useFELayout`:
    /// native half-em East Asian font spaces in balanced positions become
    /// `SpaceKind::BalancedShrink` (suppressing Phase-1 positive stretch while still shrinking on
    /// overfull lines and during line breaking).
    PreMode15Native,
    /// Balance only spaces beside East Asian characters (when `w:useFELayout` is also set).
    BesideEastAsian,
}

/// Chooses how [`super::measure`] balances spaces from `quirks`, `settings`, the document default
/// East Asian slot (`default_kind`, `has_default_ea_font`), whether the body holds East Asian
/// text (`has_east_asian_text`), and mode/layout flags (`fe_layout_balances`, `width_share_mode`).
pub(in crate::layout) fn space_balance(
    quirks: &Quirks,
    settings: &crate::styles::Settings,
    default_kind: crate::text::EastAsianDefault,
    has_default_ea_font: bool,
    has_east_asian_text: bool,
    (fe_layout_balances, width_share_mode): (bool, bool),
) -> SpaceBalance {
    let fallback = if fe_layout_balances {
        SpaceBalance::BesideEastAsian
    } else {
        SpaceBalance::None
    };
    // quirk: EastAsianAutoSpace (src/quirks.rs)
    if quirks.east_asian_auto_space != crate::quirks::EastAsianAutoSpace::AverageWidthHalf {
        return fallback;
    }
    if settings.full_width_spacing != crate::styles::FullWidthSpacing::Twice {
        let pre_mode15_fe =
            settings.gap_spread == crate::styles::GapSpread::Spread && !width_share_mode;
        if pre_mode15_fe
            && (default_kind == crate::text::EastAsianDefault::ThemeSlot
                || (matches!(
                    default_kind,
                    crate::text::EastAsianDefault::LiteralEastAsian
                        | crate::text::EastAsianDefault::LiteralNonEastAsianCharset
                ) && has_east_asian_text))
        {
            return SpaceBalance::PreMode15Native;
        }
        return fallback;
    }
    match default_kind {
        crate::text::EastAsianDefault::ThemeSlot
        | crate::text::EastAsianDefault::LiteralEastAsian => {
            SpaceBalance::ConsecutiveAndLeading { width_share_mode }
        }
        crate::text::EastAsianDefault::LiteralNonEastAsianCharset if has_east_asian_text => {
            SpaceBalance::ConsecutiveAndLeading { width_share_mode }
        }
        crate::text::EastAsianDefault::LiteralNonEastAsianCharset => SpaceBalance::None,
        crate::text::EastAsianDefault::None if has_default_ea_font => SpaceBalance::None,
        crate::text::EastAsianDefault::None => fallback,
    }
}

/// The paragraph mark `hidden` of a header's or footer's last paragraph, whose space after the
/// target drops where the mark is hidden (`HiddenHeaderFooterEnd::DropsSpaceAfter`). `None`
/// where the paragraph keeps its space after.
pub(in crate::layout) fn dropped_end_space<T>(quirks: &Quirks, hidden: T) -> Option<T> {
    match quirks.hidden_header_footer_end {
        HiddenHeaderFooterEnd::KeepsSpaceAfter => None,
        // quirk: HiddenHeaderFooterEnd::DropsSpaceAfter (src/quirks.rs)
        HiddenHeaderFooterEnd::DropsSpaceAfter => Some(hidden),
    }
}

/// The space before `space` of a paragraph with a page break before it, of which the target
/// keeps the part above the space after of the paragraph before the break
/// (`PageBreakBeforeSpace::AboveSpaceAfter`). `None` where it keeps all of it.
pub(in crate::layout) fn space_above_after<T>(quirks: &Quirks, space: T) -> Option<T> {
    match quirks.page_break_before_space {
        PageBreakBeforeSpace::KeepsSpaceBefore => None,
        // quirk: PageBreakBeforeSpace::AboveSpaceAfter (src/quirks.rs)
        PageBreakBeforeSpace::AboveSpaceAfter => Some(space),
    }
}

/// The space that the first line of a paragraph keeps above it after the page breaks that
/// start the paragraph, at the top of the page where the line starts, in the compatibility
/// modes before Word 2013, from `own`, the part of the paragraph's space before that is larger
/// than the space after of the paragraph before the breaks: all of `own`
/// (`LeadingBreakSpace::AboveSpaceAfter`), or none where the space stays above the line of the
/// first break (`LeadingBreakSpace::AboveBreak`).
pub(in crate::layout) fn leading_break_space(quirks: &Quirks, own: Length) -> Length {
    match quirks.leading_break_space {
        LeadingBreakSpace::AboveBreak => Length::ZERO,
        // quirk: LeadingBreakSpace::AboveSpaceAfter (src/quirks.rs)
        LeadingBreakSpace::AboveSpaceAfter => own,
    }
}

/// The first paragraph of the first endnote, `start`, that the endnotes' separator keeps with
/// it at the foot of a page, where the target moves the separator to the next page when the
/// lines of that paragraph that may stand at a page's foot do not fit below it
/// (`EndnoteSeparatorKeep::WithFirstLines`), and `None` where the separator stays alone at
/// the foot whenever it fits (`EndnoteSeparatorKeep::Alone`).
pub(in crate::layout) fn kept_note_start<T>(quirks: &Quirks, start: T) -> Option<T> {
    match quirks.endnote_separator_keep {
        EndnoteSeparatorKeep::Alone => None,
        // quirk: EndnoteSeparatorKeep::WithFirstLines (src/quirks.rs)
        EndnoteSeparatorKeep::WithFirstLines => Some(start),
    }
}

/// The room `room` below the body of a page of a section with vertical alignment, in which the
/// body moves down, where `holds_notes` says whether the page holds footnotes: on every page
/// where the target aligns every page (`AlignmentWithNotes::AlignsPage`), and `None` on a page
/// with footnotes where the target keeps its body at the top margin
/// (`AlignmentWithNotes::TopWithNotes`).
pub(in crate::layout) fn aligned_room<T>(quirks: &Quirks, holds_notes: bool, room: T) -> Option<T> {
    match quirks.alignment_with_notes {
        // quirk: AlignmentWithNotes::AlignsPage (src/quirks.rs)
        AlignmentWithNotes::AlignsPage => Some(room),
        // quirk: AlignmentWithNotes::TopWithNotes (src/quirks.rs)
        AlignmentWithNotes::TopWithNotes => (!holds_notes).then_some(room),
    }
}

/// The text of a `DOCPROPERTY` field that shows the custom date property `date`, a time in UTC,
/// with the field's date and time picture `picture`, on a machine whose time zone lies
/// `zone_minutes` east of UTC: the time itself where the target writes it in UTC
/// (`PropertyDateZone::Utc`), whose field without a picture keeps its stored result (`None`), and
/// its local date at midnight where the target writes that (`PropertyDateZone::LocalDate`), as
/// `d/M/yyyy` without a picture.
pub(in crate::layout) fn property_date(
    quirks: &Quirks,
    zone_minutes: i32,
    date: DateTime,
    picture: Option<&str>,
) -> Option<String> {
    match quirks.property_date_zone {
        // quirk: PropertyDateZone::Utc (src/quirks.rs)
        PropertyDateZone::Utc => picture.map(|picture| date.write(picture)),
        // quirk: PropertyDateZone::LocalDate (src/quirks.rs)
        PropertyDateZone::LocalDate => Some(
            date.local_date(zone_minutes)
                .write(picture.unwrap_or(PROPERTY_DATE_PICTURE)),
        ),
    }
}

/// How the columns of a section share its lines where they are balanced, in a document of the
/// compatibility mode whose `rules` are given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum ColumnBalance {
    /// The limit grows by the smallest height of the section, a line or a space before,
    /// rounded up to whole points, and the last column holds the space after of its last
    /// paragraph below the limit.
    SmallestStep,
    /// The limit grows by the mean height of a line. The first column takes its first line in
    /// any case, a later column takes no line that ends below the limit, and the last column's
    /// space after reaches no lower than the limit.
    MeanLine,
}

/// How the target balances columns in a document of the compatibility mode whose `rules` are
/// given: by the mean height of a line before the mode of Word 2013
/// (`ColumnBalanceBefore15::MeanLine`), and by the smallest height from it on every target.
pub(in crate::layout) fn column_balance(quirks: &Quirks, rules: ModeRules) -> ColumnBalance {
    match quirks.column_balance_before_15 {
        // quirk: ColumnBalanceBefore15::MeanLine (src/quirks.rs)
        ColumnBalanceBefore15::MeanLine if !rules.balances_by_smallest_step() => {
            ColumnBalance::MeanLine
        }
        ColumnBalanceBefore15::MeanLine | ColumnBalanceBefore15::SmallestStep => {
            ColumnBalance::SmallestStep
        }
    }
}

/// The marks `marks` of the first layout of a section of balanced columns that starts on an
/// earlier page, from which its last page is balanced, where the target balances that page
/// (`LastPageBalance::LastPage`). `None` where only a section on one page is balanced.
pub(in crate::layout) fn balanced_last_page<T>(quirks: &Quirks, marks: T) -> Option<T> {
    match quirks.last_page_balance {
        LastPageBalance::OnePage => None,
        // quirk: LastPageBalance::LastPage (src/quirks.rs)
        LastPageBalance::LastPage => Some(marks),
    }
}

/// Whether the own space before of a paragraph that goes on at the top of the next column
/// goes there, where `at_page_top` says whether that column's top is the top of its page and
/// the target leaves the space out there as at the top of a page
/// (`ColumnTopSpace::GoesAtPageTop`).
pub(in crate::layout) fn column_top_space_goes(quirks: &Quirks, at_page_top: bool) -> bool {
    match quirks.column_top_space {
        ColumnTopSpace::Stays => false,
        // quirk: ColumnTopSpace::GoesAtPageTop (src/quirks.rs)
        ColumnTopSpace::GoesAtPageTop => at_page_top,
    }
}

/// What a table in the flow whose rows all go does at the top of a page, for the space before
/// of the paragraph after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum DeletedTableAtTop {
    /// It is a table without height, after which the paragraph keeps its space before.
    Table,
    /// It is not there: the paragraph has the space before that it would have without it.
    Absent,
    /// It is not there, and the paragraph has no space before, as after a page break.
    TakesSpace,
}

/// What a table in the flow whose rows all go does at the top of a page in a document of the
/// rules `rules`: a table without height (`DeletedTableTop::AsTable`), or, where the target
/// takes the mode's rule (`DeletedTableTop::ByMode`), nothing from the mode of
/// `DELETED_TABLE_TOP_MODE` on and the space before of the paragraph after it before that mode.
pub(in crate::layout) fn deleted_table_at_top(
    quirks: &Quirks,
    rules: ModeRules,
) -> DeletedTableAtTop {
    match quirks.deleted_table_top {
        DeletedTableTop::AsTable => DeletedTableAtTop::Table,
        // quirk: DeletedTableTop::ByMode (src/quirks.rs)
        DeletedTableTop::ByMode if rules.deleted_table_keeps_top_space() => {
            DeletedTableAtTop::Absent
        }
        DeletedTableTop::ByMode => DeletedTableAtTop::TakesSpace,
    }
}

/// Whether the paragraph that a run of paragraphs that show nothing and whose marks are hidden
/// joins, in a document of the rules `rules`, draws the border lines of the run's first
/// paragraph when it has a border or a fill of its own: never where the run's borders go
/// (`HiddenMarkBorders::Dropped`), and from the mode of `HIDDEN_MARK_BORDERS_MODE` on where the
/// target takes the mode's rule (`HiddenMarkBorders::ByMode`).
pub(in crate::layout) fn joins_hidden_mark_borders(quirks: &Quirks, rules: ModeRules) -> bool {
    match quirks.hidden_mark_borders {
        HiddenMarkBorders::Dropped => false,
        // quirk: HiddenMarkBorders::ByMode (src/quirks.rs)
        HiddenMarkBorders::ByMode => rules.joins_hidden_mark_borders(),
    }
}

/// Whether the top border line of a paragraph of the line spacing `line` lies from the rounded
/// text edge with the first term of its room alone: on automatic multiple spacing other than
/// single where the target places it so (`MultipleTopBorder::FromTextEdge`).
pub(in crate::layout) fn multiple_top_from_text_edge(quirks: &Quirks, line: LineSpacing) -> bool {
    // quirk: MultipleTopBorder::FromTextEdge (src/quirks.rs)
    quirks.multiple_top_border == MultipleTopBorder::FromTextEdge
        && matches!(line, LineSpacing::Auto(n) if n != f_office_units::scale::LINE)
}

/// Whether the bottom border line of a paragraph of the line spacing `line` lies from the
/// rounded text edge with the part that the spacing adds below the text in its room: on
/// automatic multiple spacing above single where the target places it so
/// (`MultipleBottomBorder::FromTextEdge`).
pub(in crate::layout) fn multiple_bottom_from_text_edge(
    quirks: &Quirks,
    line: LineSpacing,
) -> bool {
    // quirk: MultipleBottomBorder::FromTextEdge (src/quirks.rs)
    quirks.multiple_bottom_border == MultipleBottomBorder::FromTextEdge
        && matches!(line, LineSpacing::Auto(n) if n > f_office_units::scale::LINE)
}

/// Whether the space after that follows a paragraph of single or at-least spacing joins its
/// border's space and width in the place of its bottom line from the rounded text edge, where
/// the target places it so (`BottomBorderSpaceAfter::Joined`).
pub(in crate::layout) fn bottom_border_space_after_joined(quirks: &Quirks) -> bool {
    // quirk: BottomBorderSpaceAfter::Joined (src/quirks.rs)
    quirks.bottom_border_space_after == BottomBorderSpaceAfter::Joined
}

/// Whether the letters of two neighbouring runs with the properties `before` and `after`, which
/// are not measured as one text, join across their border: never under `LetterJoins::OneText`,
/// and under `DrawingDifferences` where the runs draw the same glyphs, only coloured, placed or
/// marked in another way ([`RunProps::draws_same_glyphs`]).
pub(crate) fn letters_join(quirks: &Quirks, before: &RunProps, after: &RunProps) -> bool {
    match quirks.letter_joins {
        LetterJoins::OneText => false,
        LetterJoins::DrawingDifferences => before.draws_same_glyphs(after),
    }
}

/// Gives the last glyph of an equation that ends its paragraph its italic correction, by
/// `correct`, where the target adds it also when no glyph follows (`EquationEndItalic::Always`);
/// under `Followed` the glyph keeps its advance.
pub(crate) fn correct_equation_end(quirks: &Quirks, correct: impl FnOnce()) {
    // quirk: EquationEndItalic (src/quirks.rs)
    match quirks.equation_end_italic {
        EquationEndItalic::Followed => {}
        EquationEndItalic::Always => correct(),
    }
}

/// Gives a paragraph's resolved properties `props` the borders that it takes side by side, each
/// side from the nearest level of the cascade that names it, where the target takes them so
/// (`BorderSides::EachSide`); under `WholeElement` they keep the whole `w:pBdr` of the nearest
/// level that has one.
pub(crate) fn take_border_sides(quirks: &Quirks, props: &mut ParaProps) {
    // quirk: BorderSides::EachSide (src/quirks.rs)
    if quirks.border_sides == BorderSides::EachSide {
        props.take_border_sides();
    }
}

/// Drops the side between the paragraphs of a group from a paragraph's resolved properties
/// `props` where the target does not draw it (`BetweenBorders::Dropped`), and returns whether it
/// dropped a line; under `Drawn` the side stays.
pub(in crate::layout) fn drop_between_border(quirks: &Quirks, props: &mut ParaProps) -> bool {
    match quirks.between_borders {
        BetweenBorders::Dropped => props.drop_between_border(),
        // quirk: BetweenBorders::Drawn (src/quirks.rs)
        BetweenBorders::Drawn => false,
    }
}

/// The room below its text that the last line of a paragraph whose bottom border is `bottom`
/// needs at the foot of a page: the border's space and width where the target keeps the line
/// only with its border (`FootBorderRoom::Fits`), and none where the border may hang.
pub(in crate::layout) fn foot_border_room(quirks: &Quirks, bottom: Option<Border>) -> Length {
    match (quirks.foot_border_room, bottom) {
        // quirk: FootBorderRoom::Fits (src/quirks.rs)
        (FootBorderRoom::Fits, Some(border)) => border.space + border.total_width(),
        (FootBorderRoom::Fits, None) | (FootBorderRoom::Hangs, _) => Length::ZERO,
    }
}

/// How far below its top a line of automatic spacing below single spacing, off a document grid,
/// of height `height` must end above the end of the body to stay at the foot of a page: its box
/// (`LowMultipleFoot::Box`), so that its text may reach below that end, or none, where it needs
/// its whole single line, as a line of single spacing (`LowMultipleFoot::SingleLine`).
pub(in crate::layout) fn low_multiple_foot(quirks: &Quirks, height: Length) -> Option<Length> {
    match quirks.low_multiple_foot {
        // quirk: LowMultipleFoot::Box (src/quirks.rs)
        LowMultipleFoot::Box => Some(height),
        LowMultipleFoot::SingleLine => None,
    }
}

/// Whether a paragraph whose last line ends with a page break closes on the page of the break,
/// under that line (`PageBreakEnd::BreakPage`), so that the page that the break starts begins
/// after the paragraph's end; else the break starts that page before the paragraph closes.
pub(in crate::layout) fn ends_before_page_break(quirks: &Quirks) -> bool {
    // quirk: PageBreakEnd::BreakPage (src/quirks.rs)
    quirks.page_break_end == PageBreakEnd::BreakPage
}

/// Whether a paragraph that widow control or keep lines together moves whole to the next page
/// takes its top border with it (`MovedBoxTop::WithParagraph`); else the border stays at the
/// foot of the page that the paragraph leaves.
pub(in crate::layout) fn top_moves_with_paragraph(quirks: &Quirks) -> bool {
    // quirk: MovedBoxTop::WithParagraph (src/quirks.rs)
    quirks.moved_box_top == MovedBoxTop::WithParagraph
}

/// Whether a paragraph of the body that holds a page break and nothing else draws none of its
/// border lines, ends the border group of the paragraph before it and lets the paragraph after
/// it go on with its group (`LonePageBreakBorders::Dropped`); else it draws its borders as any
/// paragraph does.
pub(in crate::layout) fn lone_page_break_drops_borders(quirks: &Quirks) -> bool {
    // quirk: LonePageBreakBorders::Dropped (src/quirks.rs)
    quirks.lone_page_break_borders == LonePageBreakBorders::Dropped
}

/// Where the fill `above` of a shaded paragraph and the fill of the shaded paragraph of the
/// same border group right after it, on the same page and in the same column, meet, when the
/// space after of the paragraph above ends at `space_end`, or the line between them starts
/// there: where the target fills the space between them (`SpaceAfterFill::ToNextFill`), at
/// `space_end`, the fill above reaching down to there and the next fill up to there over its
/// own space before, or from below the line, when `space_end` lies no higher than the bottom
/// of the fill above; else none, and each fill stays at its own lines.
pub(in crate::layout) fn next_fill_reach(
    quirks: &Quirks,
    above: &f_office_paint::Rect,
    space_end: Length,
) -> Option<Length> {
    // quirk: SpaceAfterFill::ToNextFill (src/quirks.rs)
    (quirks.space_after_fill == SpaceAfterFill::ToNextFill && space_end >= above.y + above.height)
        .then_some(space_end)
}

/// Whether a paragraph of the body whose first line holds a page break alone, and that goes on
/// after it, starts its box on the next line and draws none of its border lines on the line of
/// the break (`LeadingBreakBorders::AfterBreakLine`); else its box starts on the line of the
/// break, as on any paragraph.
pub(in crate::layout) fn box_after_leading_break(quirks: &Quirks) -> bool {
    // quirk: LeadingBreakBorders::AfterBreakLine (src/quirks.rs)
    quirks.leading_break_borders == LeadingBreakBorders::AfterBreakLine
}

/// Whether the target stacks the lines and gaps of a side of a paragraph's box out from its
/// inner edge in whole dots and joins its sides with its top and bottom lines at the corners as
/// the sides of a page border join (`BoxCorners::Nested`); else each line of a side lies at its
/// own offset and runs through the corners.
pub(in crate::layout) fn nested_box_corners(quirks: &Quirks) -> bool {
    // quirk: BoxCorners::Nested (src/quirks.rs)
    quirks.box_corners == BoxCorners::Nested
}

/// Whether the lines of a table's sides nest or meet with one side over at a joint where a side
/// has more than one line (`TableJoints::Nested`); else each line runs through the joint.
pub(in crate::layout) fn nested_table_joints(quirks: &Quirks) -> bool {
    // quirk: TableJoints::Nested (src/quirks.rs)
    quirks.table_joints == TableJoints::Nested
}

/// Whether a dashed side of a table's lines meets a side of more than one line at a joint with
/// one side over, and a dashed line across runs on through the bottom-left corner where such a
/// side down ends (`DashedTableJoints::Joined`); else the dashed side crosses the other.
pub(in crate::layout) fn joined_dashed_table_joints(quirks: &Quirks) -> bool {
    match quirks.dashed_table_joints {
        DashedTableJoints::Crossed => false,
        // quirk: DashedTableJoints::Joined (src/quirks.rs)
        DashedTableJoints::Joined => true,
    }
}

/// Whether the junction square where a table's single solid lines meet takes the color of the
/// line that owns the joint, and the width of the line across where the line across owns a joint
/// that it runs on through, and a row draws its top line with its squares in place before its
/// lines down (`TableJunctionSquares::Owned`); else the square is the box where the two lines
/// cross, in the color of the line across, drawn after the row's lines.
pub(in crate::layout) fn owned_junction_squares(quirks: &Quirks) -> bool {
    // quirk: TableJunctionSquares::Owned (src/quirks.rs)
    quirks.table_junction_squares == TableJunctionSquares::Owned
}

/// Whether the line that closes a table below a plain last row starts its width rounded to the
/// nearest dot, a half up, above its end (`PlainRowClosing::NearestWidth`); else its width in
/// whole dots, as every other closing line.
pub(in crate::layout) fn plain_row_closing_rounds(quirks: &Quirks) -> bool {
    match quirks.plain_row_closing {
        PlainRowClosing::DrawnWidth => false,
        // quirk: PlainRowClosing::NearestWidth (src/quirks.rs)
        PlainRowClosing::NearestWidth => true,
    }
}

/// The blocks `blocks` of a section whose hidden continuous section end keeps its spaces
/// without a line, where the target keeps them
/// (`ContinuousSectionEnd::KeepsSpacesWithoutLine`). `None` where only a block keeps the line.
pub(in crate::layout) fn spaced_section_end<T>(quirks: &Quirks, blocks: T) -> Option<T> {
    match quirks.continuous_section_end {
        ContinuousSectionEnd::OnlyBlockKeepsLine => None,
        // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
        ContinuousSectionEnd::KeepsSpacesWithoutLine => Some(blocks),
    }
}

/// The turn `turn` of a turned cell whose lines may lie on the page's dots, where the target
/// puts them there (`TurnedAcrossDots::PageDots`). `None` where they lie on the frame's dots.
pub(in crate::layout) fn page_dots_turn<T>(quirks: &Quirks, turn: T) -> Option<T> {
    match quirks.turned_across_dots {
        TurnedAcrossDots::FrameDots => None,
        // quirk: TurnedAcrossDots::PageDots (src/quirks.rs)
        TurnedAcrossDots::PageDots => Some(turn),
    }
}

/// How far across its line an East Asian glyph of a run of `size` that a turned frame stands
/// upright lies from the baseline toward the descent, where the line's axis lies `axis` above
/// the baseline: half the size less the axis, at that exact distance, or in whole dots of the
/// drawn size (`UprightAcross::DrawnDots`), where the middle `middle` of the frame of the face's
/// ideographs ([`crate::Fonts::ideograph_frame`]) takes the axis's place.
pub(in crate::layout) fn upright_across(
    quirks: &Quirks,
    device: &Device,
    (size, axis, middle): (Length, Length, Option<Length>),
) -> Length {
    match quirks.upright_across {
        UprightAcross::Exact => size.div_toward_zero(2) - axis,
        // quirk: UprightAcross::DrawnDots (src/quirks.rs)
        UprightAcross::DrawnDots => {
            let drawn = device.snap(size);
            let axis = drawn_axis(device, (size, middle.unwrap_or(axis)));
            device.snap(drawn.div_toward_zero(2)) - device.snap(axis)
        }
    }
}

/// How far along its line the origin of an East Asian glyph of a run of `size` that a turned
/// frame stands upright lies past `x`, the glyph's place on the line, where the glyph's
/// vertical origin scaled to the size is `top`, a synthetic bold face moves it `bold` further
/// along, its place on the device's dots is `place` and the frame's dots lie `shift` before the
/// page's along the line ([`super::TurnedGlyphs::EastAsianUpright`]): `top` and `bold` past it,
/// or with `UprightAlong::DrawnDots` the vertical origin at the drawn size and `bold` together,
/// rounded to the nearest dot with a half up, past the pen, which lies on the page's dot of the
/// glyph's place on the device.
pub(in crate::layout) fn upright_along(
    quirks: &Quirks,
    device: &Device,
    (size, top, bold): (Length, Length, Length),
    (x, place, shift): (Length, Length, Length),
) -> Length {
    match quirks.upright_along {
        UprightAlong::Exact => top + bold,
        // quirk: UprightAlong::DrawnDots (src/quirks.rs)
        UprightAlong::DrawnDots => {
            let offset = drawn_axis(device, (size, top)) + bold;
            place + shift - x + device.dots(device.count(offset, Rounding::HalfUp))
        }
    }
}

/// The axis `axis` of a line, above its baseline, at the drawn size of a run of `size`: scaled
/// by the size in whole dots over the size.
fn drawn_axis(device: &Device, (size, axis): (Length, Length)) -> Length {
    let drawn = device.snap(size);
    axis.checked_mul(drawn.units())
        .and_then(|scaled| scaled.checked_div_round(size.units()))
        .unwrap_or(axis)
}

/// Whether a horizontal run (`w:eastAsianLayout` with `w:vert` on) of a vertical line whose
/// East Asian glyphs stand upright stands upright as one block (`HorizontalRuns::Upright`), or
/// turns with the line.
pub(in crate::layout) fn stands_horizontal_runs(quirks: &Quirks) -> bool {
    match quirks.horizontal_runs {
        HorizontalRuns::Turned => false,
        // quirk: HorizontalRuns::Upright (src/quirks.rs)
        HorizontalRuns::Upright => true,
    }
}

/// Whether two-in-one combined text (`w:eastAsianLayout` with `w:combine="1"`) stacks into two
/// half-size rows with optional full-size brackets (`CombineLayout::Stacked`).
pub(in crate::layout) fn stacks_warichu(quirks: &Quirks) -> bool {
    match quirks.combine_layout {
        CombineLayout::Flat => false,
        // quirk: CombineLayout::Stacked (src/quirks.rs)
        CombineLayout::Stacked => true,
    }
}

/// The alignment by which a phonetic guide's base text that is narrower than its guide text
/// spreads over the guide's span: `distributeSpace` whatever the guide declares
/// (`NarrowBaseText::DistributeSpace`), or the guide's own alignment `align`.
pub(in crate::layout) fn narrow_base_align(quirks: &Quirks, align: RubyAlign) -> RubyAlign {
    match quirks.narrow_base_text {
        NarrowBaseText::DistributeSpace => RubyAlign::DistributeSpace,
        // quirk: NarrowBaseText::GuideAlignment (src/quirks.rs)
        NarrowBaseText::GuideAlignment => align,
    }
}

/// How far across its line the left side of a horizontal run that stands upright lies from the
/// baseline toward the descent, where the run is `width` wide, its glyphs are of `size` and the
/// line's axis lies `axis` above the baseline: half the width less the axis, at that exact
/// distance, or each in whole dots, the axis at the run's drawn size, as for an upright East
/// Asian glyph (`UprightAcross::DrawnDots`).
pub(in crate::layout) fn horizontal_across(
    quirks: &Quirks,
    device: &Device,
    (width, size, axis): (Length, Length, Length),
) -> Length {
    match quirks.upright_across {
        UprightAcross::Exact => width.div_toward_zero(2) - axis,
        // quirk: UprightAcross::DrawnDots (src/quirks.rs)
        UprightAcross::DrawnDots => {
            device.snap(width.div_toward_zero(2)) - device.snap(drawn_axis(device, (size, axis)))
        }
    }
}

/// The glyph that an East Asian glyph `glyph` of `font` draws where a turned frame stands it
/// upright: its own, or the face's vertical alternate where the face gives one
/// (`UprightForms::VerticalAlternates`).
pub(in crate::layout) fn upright_form(
    quirks: &Quirks,
    fonts: &dyn Fonts,
    (font, glyph): (FontId, u32),
) -> u32 {
    match quirks.upright_forms {
        UprightForms::CharacterMap => glyph,
        // quirk: UprightForms::VerticalAlternates (src/quirks.rs)
        UprightForms::VerticalAlternates => fonts.vertical_alternate(font, glyph).unwrap_or(glyph),
    }
}

/// The width of each of a section's equal columns from the exact width `exact`: the exact
/// width, or its whole twips (`ColumnWidths::WholeTwips`).
pub(in crate::layout) fn equal_column_width(quirks: &Quirks, exact: Length) -> Length {
    match quirks.column_widths {
        ColumnWidths::Exact => exact,
        // quirk: ColumnWidths::WholeTwips (src/quirks.rs)
        ColumnWidths::WholeTwips => exact.toward_zero_whole(Length::UNITS_PER_TWIP),
    }
}

/// How many of the spaces at the end of a line of a left-to-right paragraph keep the
/// right-to-left level of their runs, from the first: those in runs with `w:rtl` right after
/// the line's written text, where the target keeps them on a line that also holds text of a run
/// without `w:rtl` (`RightToLeftEndSpace::RunLevelBesideLeftToRight`; `beside_left_to_right`
/// says whether it does, and is asked only there), and none where they lie at the line's visual
/// end. The kept spaces then count as the line's written text
/// ([`crate::lines::Line::written_end_spaces`]). `in_right_to_left_runs` says for each space at
/// the line's end, in the line's order, whether its run has `w:rtl`.
pub(in crate::layout) fn kept_end_spaces(
    quirks: &Quirks,
    beside_left_to_right: impl FnOnce() -> bool,
    in_right_to_left_runs: impl IntoIterator<Item = bool>,
) -> usize {
    match quirks.right_to_left_end_space {
        RightToLeftEndSpace::ParagraphLevel => 0,
        // quirk: RightToLeftEndSpace::RunLevelBesideLeftToRight (src/quirks.rs)
        RightToLeftEndSpace::RunLevelBesideLeftToRight => {
            if beside_left_to_right() {
                in_right_to_left_runs
                    .into_iter()
                    .take_while(|&right_to_left| right_to_left)
                    .count()
            } else {
                0
            }
        }
    }
}

/// Which spaces at the end of a word count in the word's fit, in a paragraph that is right to
/// left when `bidi`: beside left-to-right text, those that keep the right-to-left level of their
/// runs ([`kept_end_spaces`]) and, beside a left-to-right letter, those between right-to-left
/// letters.
pub(in crate::layout) const fn end_space_fit(quirks: &Quirks, bidi: bool) -> EndSpaceFit {
    // quirk: RightToLeftEndSpace::RunLevelBesideLeftToRight (src/quirks.rs)
    if !bidi
        && matches!(
            quirks.right_to_left_end_space,
            RightToLeftEndSpace::RunLevelBesideLeftToRight
        )
    {
        EndSpaceFit::WithRightToLeftSpaces
    } else {
        EndSpaceFit::WithoutSpaces
    }
}

/// The columns of a right-to-left section at the mirrors of their places (`mirrored`, which is
/// evaluated only there), where the target mirrors them
/// (`RightToLeftSectionColumns::FromRight`). `None` where they keep their places.
pub(in crate::layout) fn mirrored_columns<T>(
    quirks: &Quirks,
    mirrored: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.right_to_left_section_columns {
        RightToLeftSectionColumns::FromLeft => None,
        // quirk: RightToLeftSectionColumns::FromRight (src/quirks.rs)
        RightToLeftSectionColumns::FromRight => Some(mirrored()),
    }
}

/// The lines between the text columns of a page (`lines`, which is evaluated only there), where
/// the target draws them (`ColumnSeparator::SpaceMiddle`). `None` where it draws none.
pub(in crate::layout) fn column_separators<T>(
    quirks: &Quirks,
    lines: impl FnOnce() -> T,
) -> Option<T> {
    match quirks.column_separator {
        ColumnSeparator::NotDrawn => None,
        // quirk: ColumnSeparator::SpaceMiddle (src/quirks.rs)
        ColumnSeparator::SpaceMiddle => Some(lines()),
    }
}

/// The side of the page being filled for a section that restarts its page numbers, from the
/// rule that the target follows: by the page's place in the document (`by_place`), or by the
/// number of the page before it (`by_number`, `RestartSide::PreviousNumber`). Only the rule
/// that the target follows is evaluated.
pub(in crate::layout) fn restart_side<T>(
    quirks: &Quirks,
    by_place: impl FnOnce() -> T,
    by_number: impl FnOnce() -> T,
) -> T {
    match quirks.restart_side {
        RestartSide::Place => by_place(),
        // quirk: RestartSide::PreviousNumber (src/quirks.rs)
        RestartSide::PreviousNumber => by_number(),
    }
}

/// The last paragraph `last` of a written footnote separator whose space after the target keeps
/// below the separator (`SeparatorSpaceAfter::Kept`). `None` where the separator drops it.
pub(in crate::layout) fn kept_separator_space<T>(quirks: &Quirks, last: T) -> Option<T> {
    match quirks.separator_space_after {
        SeparatorSpaceAfter::Dropped => None,
        // quirk: SeparatorSpaceAfter::Kept (src/quirks.rs)
        SeparatorSpaceAfter::Kept => Some(last),
    }
}

/// Whether the runs without `w:rtl` side by side that hold a right-to-left letter are one
/// left-to-right unit of their line, in place of a numeric token that stands left to right in
/// them (`layout::bidi`).
pub(in crate::layout) const fn mixed_run_units(quirks: &Quirks) -> bool {
    match quirks.mixed_run_numbers {
        MixedRunNumbers::LeftToRight => false,
        // quirk: MixedRunNumbers::UnitOrder (src/quirks.rs)
        MixedRunNumbers::UnitOrder => true,
    }
}

/// How a print with markup fits a page on its paper (`MarkupPaper`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum MarkupFit {
    /// On the page itself, at a scale in whole steps within a margin.
    PageInSteps,
    /// Filling the width of the paper `form` (its width and height), at the exact scale,
    /// centered on its height.
    FormWidth { form: (Length, Length) },
}

/// How a print with markup fits a page `size` of a section of `orientation` on its paper:
/// the page itself, or under `MarkupPaper::FormWidth` the paper form that the class rule
/// (`params::PAPER_FORM_CLASS_RULE`) gives the page, whose sides count in the device's dots of
/// `dots_per_inch`.
pub(in crate::layout) fn markup_fit(
    quirks: &Quirks,
    size: (Length, Length),
    orientation: f_office_paint::Orientation,
    dots_per_inch: i64,
) -> MarkupFit {
    match quirks.markup_paper {
        MarkupPaper::PageInSteps => MarkupFit::PageInSteps,
        // quirk: MarkupPaper::FormWidth (src/quirks.rs)
        MarkupPaper::FormWidth => MarkupFit::FormWidth {
            form: params::PAPER_FORM_CLASS_RULE.paper(size, orientation, dots_per_inch),
        },
    }
}

/// Where a print with markup places its round balloons, right of the right edge of the text
/// column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct RoundPlaces {
    /// The start of the gray markup area.
    pub(in crate::layout) gray_start: Length,
    /// The left of a balloon's line, at its middle.
    pub(in crate::layout) left: Length,
    /// The width of a balloon from the middle of its left line to the middle of its right one.
    pub(in crate::layout) width: Length,
    /// The width of the text of a balloon.
    pub(in crate::layout) text_width: Length,
    /// The distance from the middle of a balloon's bottom line to the middle of the top line of
    /// the balloon stacked below it.
    pub(in crate::layout) gap: Length,
    /// The room between the bottom of a balloon's last line and the middle of its bottom line.
    pub(in crate::layout) bottom: Length,
    /// The radius of a balloon's corners at the middle of its line.
    pub(in crate::layout) radius: Length,
    /// The family of the text "..." of the button of a balloon that shows only a part of its
    /// text.
    pub(in crate::layout) button_face: &'static str,
    /// The strokes of the connectors and the change marks.
    pub(in crate::layout) strokes: RoundStrokes,
}

/// The strokes of the connectors of round balloons and of the change marks at their ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum RoundStrokes {
    /// Squares, and lines about the marks, of fixed sizes on the paper.
    Paper,
    /// Dashes, and lines about the marks, of the device's dots on the page.
    PageDots,
}

/// The places of the round balloons, joined to their anchors by dotted connectors, of a print
/// with markup, or none where the target draws square balloons of one-dot lines with solid
/// connectors (`BalloonShape`).
pub(in crate::layout) const fn round_balloons(quirks: &Quirks) -> Option<RoundPlaces> {
    match quirks.balloon_shape {
        BalloonShape::Square => None,
        // quirk: BalloonShape::Round (src/quirks.rs)
        BalloonShape::Round => Some(RoundPlaces {
            gray_start: params::ROUND_MARKUP_GRAY_START,
            left: params::ROUND_BALLOON_LEFT,
            width: params::ROUND_BALLOON_WIDTH,
            text_width: params::ROUND_BALLOON_TEXT_WIDTH,
            gap: params::ROUND_BALLOON_GAP,
            // the room above a balloon's first line.
            bottom: Length::from_units(params::BALLOON_TOP * crate::grid::DOT),
            radius: params::ROUND_BALLOON_RADIUS,
            button_face: SEGOE_UI,
            strokes: RoundStrokes::Paper,
        }),
        // quirk: BalloonShape::RoundOnDots (src/quirks.rs)
        BalloonShape::RoundOnDots => Some(RoundPlaces {
            gray_start: Length::from_units(params::MARKUP_GRAY_START * crate::grid::DOT),
            left: Length::from_units(params::BALLOON_START * crate::grid::DOT),
            width: Length::from_units(params::BALLOON_WIDTH * crate::grid::DOT),
            text_width: Length::from_units(
                (params::BALLOON_WIDTH - 2 * params::BALLOON_PADDING) * crate::grid::DOT,
            ),
            gap: Length::from_units(params::DOTTED_BALLOON_GAP * crate::grid::DOT),
            bottom: Length::from_units(params::DOTTED_BALLOON_BOTTOM * crate::grid::DOT),
            radius: Length::from_units(params::DOTTED_BALLOON_RADIUS * crate::grid::DOT),
            button_face: comment_label(quirks).family,
            strokes: RoundStrokes::PageDots,
        }),
    }
}

/// How the words that Word writes itself in a balloon step on a page that the paper shrinks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum WordsSteps {
    /// As the text of the body, on the page.
    Page,
    /// By whole dots of the paper, at the size on it in whole twips.
    PaperDots,
    /// By whole dots of 1/600 inch of the page.
    FineDots,
}

/// How the words that Word writes itself in a balloon step (`BalloonSteps`).
pub(in crate::layout) const fn words_steps(quirks: &Quirks) -> WordsSteps {
    match quirks.balloon_steps {
        BalloonSteps::Page => WordsSteps::Page,
        // quirk: BalloonSteps::Paper (src/quirks.rs)
        BalloonSteps::Paper => WordsSteps::PaperDots,
        // quirk: BalloonSteps::FinePage (src/quirks.rs)
        BalloonSteps::FinePage => WordsSteps::FineDots,
    }
}

/// The family of the text of a tracked change of formatting's balloon in a print with all
/// markup, where the document has no balloon text style, or none where the target shows no such
/// balloon (`FormatBalloons`).
pub(in crate::layout) const fn format_balloon_font(quirks: &Quirks) -> Option<&'static str> {
    match quirks.format_balloons {
        FormatBalloons::Hidden => None,
        // quirk: FormatBalloons::Shown (src/quirks.rs)
        FormatBalloons::Shown => Some(comment_label(quirks).family),
    }
}

/// The family of Word for Windows's own text in balloons where the document has no balloon
/// text style.
const SEGOE_UI: &str = "Segoe UI";

/// How the label of a comment's balloon is written where the document has no balloon text
/// style (`CommentLabel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) struct CommentLabelForm {
    /// The family of the label, which is bold, and of the label of a deleted cell's balloon.
    pub(in crate::layout) family: &'static str,
    /// Whether the label is a label of the comment's first paragraph, whose descent stays out
    /// of its line as a list label's does, rather than a run of its text.
    pub(in crate::layout) label: bool,
}

/// How the label of a comment's balloon in a print with markup is written (`CommentLabel`).
pub(in crate::layout) const fn comment_label(quirks: &Quirks) -> CommentLabelForm {
    match quirks.comment_label {
        CommentLabel::TimesText => CommentLabelForm {
            family: "Times New Roman",
            label: false,
        },
        // quirk: CommentLabel::SegoeLabel (src/quirks.rs)
        CommentLabel::SegoeLabel => CommentLabelForm {
            family: SEGOE_UI,
            label: true,
        },
    }
}

/// The fill of a comment's range on a line of a print with all markup (`CommentFill`), whose
/// box reaches from `top` to `bottom`, whose spacing is `spacing` and whose text's box about
/// the baseline that it draws on reaches from `text.0` to `text.1`: the fill's top and bottom,
/// and whether it reaches over the spaces at the line's end.
pub(in crate::layout) fn comment_fill(
    quirks: &Quirks,
    (top, bottom): (Length, Length),
    spacing: LineSpacing,
    text: (Length, Length),
) -> ((Length, Length), bool) {
    match quirks.comment_fill {
        CommentFill::LineBox => ((top, bottom), true),
        // quirk: CommentFill::TextBox (src/quirks.rs)
        CommentFill::TextBox => match spacing {
            LineSpacing::Exact(_) => ((top, bottom), false),
            LineSpacing::Auto(_) | LineSpacing::AtLeast(_) => (text, false),
        },
    }
}

/// The bar of a comment's bracket on a line of a print with all markup (`CommentBracket`): its
/// shape, and its top and bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::layout) enum BracketBar {
    /// A bar one device dot wide from `top` to `bottom`, the line's box, inside the edges of
    /// the range's fill.
    LineBoxDot { top: Length, bottom: Length },
    /// A bar from `top` to `bottom` outside the edges of the range's fill, as wide as a line of
    /// the paper, with a serif at each end that slants into the range.
    PixelBar { top: Length, bottom: Length },
}

/// The bar of a comment's bracket on a line of a print with all markup (`CommentBracket`),
/// whose box reaches from `top` to `bottom` and which draws on the baseline `base`. `pixels`
/// gives the line's largest height above that baseline and its largest depth below it in whole
/// pixels of the layout device, over its runs, where the bar follows them; a line with no run
/// whose face gives them takes its box's.
pub(in crate::layout) fn comment_bracket(
    quirks: &Quirks,
    (top, bottom): (Length, Length),
    base: Length,
    pixels: impl FnOnce() -> Option<(Length, Length)>,
) -> BracketBar {
    match quirks.comment_bracket {
        CommentBracket::LineBoxDot => BracketBar::LineBoxDot { top, bottom },
        // quirk: CommentBracket::PixelBar (src/quirks.rs)
        CommentBracket::PixelBar => {
            let (above, below) = pixels().unwrap_or((base - top, bottom - base));
            BracketBar::PixelBar {
                top: base - above + params::BRACKET_TOP_INSET,
                bottom: base + below - params::BRACKET_BOTTOM_INSET,
            }
        }
    }
}

/// The `(start, end)` indents of a display equation in a right-to-left paragraph outside a table
/// cell: mirrored as text (`DisplayEquationIndents::Mirrored`), or kept on the sides of their
/// names (`DisplayEquationIndents::AsWritten`).
pub(in crate::layout) const fn display_equation_side_indents(
    quirks: &Quirks,
    (left, right): (Length, Length),
) -> (Length, Length) {
    match quirks.display_equation_indents {
        crate::quirks::DisplayEquationIndents::Mirrored => (left, right),
        // quirk: DisplayEquationIndents::AsWritten (src/quirks.rs)
        crate::quirks::DisplayEquationIndents::AsWritten => (right, left),
    }
}
