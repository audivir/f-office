//! The two machines that the unit tests of the layout lay out for: the target, and the plain test
//! device, a stand-in on which places are easy to count by hand. The test device is no target: it
//! is the target with a printer of 300 dots per inch and an override's layer ([`overrides`]).

use super::layer::Off;
use super::{Error, Layer, OffOr, Overrides, Profile, Setting, Target};
use crate::configuration::Configuration;

/// A machine that a test lays out for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    /// The plain test device.
    TestDevice,
    /// The default target.
    Word,
}

impl Machine {
    /// The two machines.
    pub fn all() -> impl Iterator<Item = Self> {
        [Self::TestDevice, Self::Word].into_iter()
    }

    /// The configuration of the machine.
    #[must_use]
    pub fn configuration(self) -> Configuration {
        match self {
            Self::TestDevice => configuration(),
            Self::Word => Configuration::of(Target::default()),
        }
    }

    /// The override of the machine, to which a test adds the quirks that it names.
    #[must_use]
    pub fn overrides(self) -> Overrides {
        match self {
            Self::TestDevice => overrides(),
            Self::Word => Overrides::default(),
        }
    }

    /// The profile of the machine.
    ///
    /// # Errors
    ///
    /// Returns an error when the profile does not read.
    pub fn profile(self) -> Result<Profile, Error> {
        Profile::resolve(&self.configuration(), &self.overrides())
    }
}

impl std::fmt::Display for Machine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TestDevice => "the test device",
            Self::Word => "the target",
        })
    }
}

/// The configuration of the test device: the target's, with a printer whose dot is
/// [`crate::grid::DOT`], 300 to the inch.
#[must_use]
pub fn configuration() -> Configuration {
    let mut configuration = Configuration::of(Target::default());
    configuration.printer.dots_per_inch =
        u32::try_from(f_office_units::Length::UNITS_PER_INCH / crate::grid::DOT)
            .ok()
            .and_then(std::num::NonZeroU32::new);
    configuration
}

/// The quirks of the test device that differ from the target's, by their names. Each is one that
/// some test's numbers need: a test of another variant names it itself. A test that is written
/// for the target takes [`Machine::Word`], so this list only shrinks.
const QUIRKS: [(&str, &str); 133] = [
    ("AlignedEnds", "Exact"),
    ("AlignedLineEdge", "FromLineStart"),
    ("AlignedTabEnd", "Unended"),
    ("ArabicStretchNeutrals", "SameFace"),
    ("AreaShare", "AsWritten"),
    ("ArtPageBorders", "NotDrawn"),
    ("AtLeastSpaceAfter", "Outside"),
    ("AutomaticHyphenation", "Off"),
    ("BalloonShape", "Square"),
    ("BlockedLines", "BelowBox"),
    ("BorderDashes", "DrawsSolid"),
    ("BorderSpace", "Outside"),
    ("BorderTextEdge", "Exact"),
    ("BorderWidthUnit", "EighthPoints"),
    ("BoxCorners", "Crossed"),
    ("BoxLastLine", "Spaced"),
    ("CantSplitPageRows", "SplitsBelowHeaders"),
    ("CellBoxLines", "Inward"),
    ("CellClip", "Unclipped"),
    ("CellDrawingBounds", "Unbounded"),
    ("CellFillRows", "Exact"),
    ("CellLineFills", "CellOnly"),
    ("CellSpaceAfter", "Outside"),
    ("CellTextRoom", "Margins"),
    ("CenteredLine", "OnBaseline"),
    ("CenteredMultiple", "OnBaseline"),
    ("CharGridRightIndent", "Kept"),
    ("ChartBoxSteps", "Advances"),
    ("ChartLineClip", "Unknown"),
    ("CheckBoxSide", "ThreeStrokes"),
    ("CheckBoxStrokes", "Outlines"),
    ("ColumnBalanceBefore15", "SmallestStep"),
    ("CommentFill", "LineBox"),
    ("CompoundTableLines", "EachLine"),
    ("ComputedFieldFormat", "ResultRun"),
    ("ContinuousSectionEnd", "OnlyBlockKeepsLine"),
    ("DeviceAdvance", "ExactAdvances"),
    ("EastAsianUnderlineForm", "Box"),
    ("ExactBaseline", "RoundedBottom"),
    ("ExactRowMargin", "AddsTopMargin"),
    ("ExactSpacedBottom", "SumRounded"),
    ("FirstLineIndentHalves", "Summed"),
    ("FloatingTableLeft", "AtOffset"),
    ("FloatingTableTop", "AtOffset"),
    ("FloatingTableWrap", "GridLines"),
    ("FooterHalves", "AwayFromTop"),
    ("FourComponentInks", "ThroughEmbeddedProfile"),
    ("FractionBarEdges", "Nearest"),
    ("FrameLeft", "AtOffset"),
    ("FrameTop", "AtOffset"),
    ("GapTableWidths", "Gap"),
    ("GridAdvances", "RoundToPdfSteps"),
    ("GridMultipleLine", "Middle"),
    ("GridStepsTop", "PitchTies"),
    ("HalfLineText", "Exact"),
    ("HeaderHalves", "TowardTop"),
    ("HorizontalRuleRoom", "AsWritten"),
    ("InkRoomShift", "Drawn"),
    ("InlineTableWraps", "AtTop"),
    ("InvisibleCharacters", "TakeNoRoom"),
    ("LeadingFont", "ScriptsOnly"),
    ("LineHeightUnit", "HalfEmus"),
    ("LineStartHalves", "Up"),
    ("MarkupPaper", "PageInSteps"),
    ("MergedCellFill", "EachRow"),
    ("MergedCellLines", "MovedAsBlock"),
    ("MirroredBracketText", "Mirrored"),
    ("MissingComplexFont", "Arial"),
    ("MissingComplexOthers", "LettersFace"),
    ("MissingFontFallback", "ByTheme"),
    ("MissingFontSets", "Charset"),
    ("MultipleBaseline", "RoundedAscent"),
    ("MultipleTopBorder", "ByTopBorderPlace"),
    ("NarrowBaseText", "DistributeSpace"),
    ("OffPageObjects", "Drawn"),
    ("OwnRowAlignment", "Ignored"),
    ("OwnRowSpacing", "Ignored"),
    ("OwnSeparatorSpacing", "Inherited"),
    ("PageBorderCorners", "Crossed"),
    ("PageBorderDashes", "DrawsSolid"),
    ("PageBorderEdges", "Nearest"),
    ("PageBorderGaps", "Empty"),
    ("PageBorderLines", "Nearest"),
    ("PagePartJunctions", "Whole"),
    ("PageWithoutSection", "Letter"),
    ("PatternFills", "LeftOut"),
    ("PicturePageBorders", "OneLine"),
    ("PictureTurns", "Unknown"),
    ("PlainRowClosing", "DrawnWidth"),
    ("PolygonWrap", "Bounds"),
    ("RepeatedNoteId", "LaterReplaces"),
    ("RightToLeftCheckBoxPlace", "InRoom"),
    ("RightToLeftEdge", "BetweenCells"),
    ("RootSignPlace", "Nearest"),
    ("ScaledSteps", "DrawnSize"),
    ("ScriptRoom", "FontLines"),
    ("SectionEndFoot", "Moves"),
    ("ShapedGlyphText", "LowestMappedCharacter"),
    ("ShareSize", "Exact"),
    ("ShiftDots", "HalfUp"),
    ("SingleBaseline", "CutDescent"),
    ("SpacedBoxPieces", "WholeLines"),
    ("SpacedBoxSides", "TableLines"),
    ("SpacedCellText", "LineMiddles"),
    ("SpacedOutlinePieces", "WholeLines"),
    ("SpanShareRounding", "Unit"),
    ("SplitPartBelowHeaders", "RowBefore"),
    ("SubstituteFaces", "EastAsianList"),
    ("SyntheticBoldWidth", "WidensByFiftieth"),
    ("TableEdgeHalves", "BelowOrExact"),
    ("TableIndent", "FirstMargin"),
    ("TableJunctionSquares", "Crossing"),
    ("TableLines", "RoundsStarts"),
    ("TextBoxClip", "Overflow"),
    ("TextOutlineColor", "Yellow"),
    ("TextShadows", "Unknown"),
    ("ThemeEastAsian", "RunLanguage"),
    ("ThreeDBorders", "OneLine"),
    ("TopBorderPlace", "Nearest"),
    ("TopHalves", "AwayFromTop"),
    ("TouchingTables", "Apart"),
    ("TurnedAcrossDots", "FrameDots"),
    ("TwipLengthUnit", "HalfEmus"),
    ("UnderlineForms", "AllSingle"),
    ("UnderlineRoom", "Unbounded"),
    ("UnderlineSize", "Exact"),
    ("UnlistedEndnoteSeparator", "Written"),
    ("UnsetCellMargins", "AfterLeftLine"),
    ("VerticalPlacements", "Exact"),
    ("VerticalSection", "Across"),
    ("VmlObjectSize", "TakesStyleSize"),
    ("VmlShapeTop", "Exact"),
    ("WrapEdgeDot", "ColumnAndDistance"),
];

/// The override of the test device: [`QUIRKS`], a tab leader with the exact advance, and a writer
/// that writes numbers with all their digits.
#[must_use]
pub fn overrides() -> Overrides {
    let off = || {
        Some(Setting {
            value: OffOr::Off(Off::Off),
        })
    };
    let mut layer = Layer::default();
    layer.layout.leader_steps_per_inch = off();
    layer.writer.digits = off();
    layer.writer.picture_digits = off();
    let layer = (QUIRKS.iter()).fold(layer, |layer, (quirk, variant)| {
        layer.with_quirk(quirk, variant)
    });
    Overrides::default().with_layer("test", layer)
}
