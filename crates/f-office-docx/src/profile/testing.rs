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
const QUIRKS: [(&str, &str); 88] = [
    ("AlignedEnds", "Exact"),
    ("AlignedTabEnd", "Unended"),
    ("ArabicStretchNeutrals", "SameFace"),
    ("AreaShare", "AsWritten"),
    ("ArtPageBorders", "NotDrawn"),
    ("AtLeastSpaceAfter", "Outside"),
    ("AutomaticHyphenation", "Off"),
    ("BlockedLines", "BelowBox"),
    ("BorderDashes", "DrawsSolid"),
    ("BorderSpace", "Outside"),
    ("BorderWidthUnit", "EighthPoints"),
    ("BoxCorners", "Crossed"),
    ("BoxLastLine", "Spaced"),
    ("CellBoxLines", "Inward"),
    ("CellClip", "Unclipped"),
    ("CellDrawingBounds", "Unbounded"),
    ("CellLineFills", "CellOnly"),
    ("CellSpaceAfter", "Outside"),
    ("CellTextRoom", "Margins"),
    ("CenteredLine", "OnBaseline"),
    ("CenteredMultiple", "OnBaseline"),
    ("ChartLineClip", "Unknown"),
    ("CheckBoxSide", "ThreeStrokes"),
    ("CheckBoxStrokes", "Outlines"),
    ("ComputedFieldFormat", "ResultRun"),
    ("ContinuousSectionEnd", "OnlyBlockKeepsLine"),
    ("DeviceAdvance", "ExactAdvances"),
    ("ExactBaseline", "RoundedBottom"),
    ("ExactRowMargin", "AddsTopMargin"),
    ("FloatingTableLeft", "AtOffset"),
    ("FloatingTableTop", "AtOffset"),
    ("FloatingTableWrap", "GridLines"),
    ("FourComponentInks", "ThroughEmbeddedProfile"),
    ("FrameLeft", "AtOffset"),
    ("FrameTop", "AtOffset"),
    ("GapTableWidths", "Gap"),
    ("GridAdvances", "RoundToPdfSteps"),
    ("GridMultipleLine", "Middle"),
    ("GridStepsTop", "PitchTies"),
    ("HalfLineText", "Exact"),
    ("InvisibleCharacters", "TakeNoRoom"),
    ("LeadingFont", "ScriptsOnly"),
    ("LineHeightUnit", "HalfEmus"),
    ("LineStartHalves", "Up"),
    ("MergedCellFill", "EachRow"),
    ("MergedCellLines", "MovedAsBlock"),
    ("MirroredBracketText", "Mirrored"),
    ("MissingFontFallback", "ByTheme"),
    ("MissingFontSets", "Charset"),
    ("MultipleBaseline", "RoundedAscent"),
    ("OffPageObjects", "Drawn"),
    ("OwnRowAlignment", "Ignored"),
    ("OwnRowSpacing", "Ignored"),
    ("OwnSeparatorSpacing", "Inherited"),
    ("PageBorderCorners", "Crossed"),
    ("PageBorderDashes", "DrawsSolid"),
    ("PageBorderGaps", "Empty"),
    ("PageBorderLines", "Nearest"),
    ("PagePartJunctions", "Whole"),
    ("PageWithoutSection", "Letter"),
    ("PlainRowClosing", "DrawnWidth"),
    ("PolygonWrap", "Bounds"),
    ("RepeatedNoteId", "LaterReplaces"),
    ("RightToLeftCheckBoxPlace", "InRoom"),
    ("RightToLeftEdge", "BetweenCells"),
    ("RootSignPlace", "Nearest"),
    ("ScriptRoom", "FontLines"),
    ("ShapedGlyphText", "LowestMappedCharacter"),
    ("ShareSize", "Exact"),
    ("SingleBaseline", "CutDescent"),
    ("SpacedCellText", "LineMiddles"),
    ("SplitPartBelowHeaders", "RowBefore"),
    ("TableEdgeHalves", "BelowOrExact"),
    ("TableIndent", "FirstMargin"),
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
    ("UnlistedEndnoteSeparator", "Written"),
    ("UnsetCellMargins", "AfterLeftLine"),
    ("VerticalSection", "Across"),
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
