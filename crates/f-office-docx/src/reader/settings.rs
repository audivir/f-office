//! The reader's settings: what a target changes in what a package reads as. Each method makes a
//! whole decision of the reader from the resolved quirks, so that the rest of the reader reads
//! no quirk.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::num::NonZeroU16;
use std::rc::Rc;

use f_office_drawingml::shape::quarter_turns;
use f_office_paint::InkConversion;
use f_office_units::Length;
use f_office_units::scale::{FULL_TURN, QUARTER_TURN};
use f_office_xml::{Document, NodeId};

use crate::authors::{
    AuthorMarkup, AuthorOrder, AuthorPalette, ChangeLine, ChangeMark, InlineChange,
};
use crate::body::{BufferOnly, NoteId, ParagraphIds, Section, Updates};
use crate::chart::{
    AutomaticTitle, BarColorMode, BarStacking, CategoryCrossing, ChartGroup, Columns, ComboSecond,
    Crossing, Decimal, LabelFormat, LabelPlace, MissingFlags, PieExplosion, PlotRule,
    PointLabelDefaults, ValueCrossing, without_languages,
};
use crate::configuration::{NumberSeparators, Region};
use crate::numbering::{Form, Format};
use crate::params::{
    A4_PAGE_SIZE, AUTHOR_COLORS, BALLOON_FILL, BALLOON_LINE, BUILT_IN_LIST_INDENT,
    CHART_EARLY_WORD_VIEW, CHART_STYLED_TITLE_SIZE, FIRST_LEVEL_OCTET, FNV_32, LIST_LEVELS,
    MOVE_COLOR, ORDERED_AUTHOR_COLORS, ORDERED_AUTHOR_FILLS, SMALLEST_PAGE_SIDE,
    UNNUMBERED_LEVEL_OCTETS, VML_PICTURE_SCALE_STEPS, VML_ROOM_PIXELS_PER_INCH,
};
use crate::picture::Shape;
use crate::properties::SavingApplication;
use crate::props::{
    Color, Gap, LimitDefaults, LimitPlace, LineSpacing, LineStyle, ListLevel, ParaProps, WHITE,
};
use crate::quirks::{
    ArtPageBorders, AuthorColors, AutomaticHyphenation, BodyFieldResults, BuiltInList,
    ChartAutomaticTitle, ChartBarVaryColors, ChartBlankPoints, ChartColumns3D, ChartDeletedAxis,
    ChartHorizontalBars, ChartLabelKeys, ChartLowLabels, ChartMarkerLooks, ChartMissingFlags,
    ChartPieExplosion, ChartPies, ChartPies3D, ChartPlotArea, ChartPointLabels, ChartScatter,
    ChartStyleLook, ChartTitlePlaceholder, ChartTitleText, ChartViewAngles, ContinuousSectionEnd,
    ElementsInText, FourComponentInks, HeaderFieldResults, HiddenLimits, InsertionRevision,
    LargeGapBorders, LettersReference, ListLevelReading, Markup, MoveMarks, NaryLimitDefaults,
    NumberForms, OwnSeparatorSpacing, PageWithoutSection, ParagraphsInText, Quirks, RepeatedNoteId,
    SavedDateWithoutPicture, ShadingOverride, SmallPageSides, SnapToCharsGrid, TemplateTheme,
    TocLinkStyle, UnlistedEndnoteSeparator, VerticalSection, VmlPictureRoom, VmlPreviewRoom,
    VmlTextPath, ZeroFontSize,
};
use crate::reader::PartReader;
use crate::styles::{NoteSeparators, Styles, TemplateStyles, Theme};
use crate::warnings::{ChartReason, Feature};

/// The reader's settings of a target, made from its resolved quirks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReaderSettings {
    built_in_list: BuiltInList,
    insertion_revision: InsertionRevision,
    toc_link_style: TocLinkStyle,
    four_component_inks: FourComponentInks,
    template_theme: TemplateTheme,
    number_formats: NumberFormats,
    vml_sizes: VmlSizes,
    font_sizes: FontSizes,
    text_children: TextChildren,
    border_styles: BorderStyles,
    own_shadings: OwnShadings,
    page_without_section: PageWithoutSection,
    small_page_sides: SmallPageSides,
    snap_to_chars_grid: SnapToCharsGrid,
    vertical_section: VerticalSection,
    repeated_note_id: RepeatedNoteId,
    body_field_results: BodyFieldResults,
    letters_reference: LettersReference,
    header_field_results: HeaderFieldResults,
    automatic_hyphenation: AutomaticHyphenation,
    continuous_section_end: ContinuousSectionEnd,
    markup: Markup,
    markup_mode: Option<crate::revisions::MarkupMode>,
    text_store: crate::TextStore,
    list_levels: ListLevels,
    plot_rules: PlotRules,
    own_separator_spacing: OwnSeparatorSpacing,
    unlisted_endnote_separator: UnlistedEndnoteSeparator,
    saved_date_without_picture: SavedDateWithoutPicture,
    nary_limits: NaryLimits,
    author_colors: AuthorColors,
    move_marks: MoveMarks,
}

/// Word's built-in list as a target numbers with it: decimal labels such as "1." and a tab,
/// each level showing its own number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BuiltIn {
    /// How far each level's text lies right of the one before, from the first level's step,
    /// with the label hung that far left of it; `None` for levels without an indent.
    pub(crate) indent_step: Option<Length>,
    /// Whether the built-in list also numbers the lists that a numbering part does not define,
    /// as instances that share its counters. Without it, only a package without a numbering
    /// part numbers with the built-in list.
    pub(crate) for_undefined: bool,
}

impl ReaderSettings {
    /// The reader's settings under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            built_in_list: quirks.built_in_list,
            insertion_revision: quirks.insertion_revision,
            toc_link_style: quirks.toc_link_style,
            four_component_inks: quirks.four_component_inks,
            template_theme: quirks.template_theme,
            number_formats: NumberFormats::of(quirks),
            vml_sizes: VmlSizes::of(quirks),
            font_sizes: FontSizes::of(quirks),
            text_children: TextChildren::of(quirks),
            border_styles: BorderStyles::of(quirks),
            own_shadings: OwnShadings::of(quirks),
            page_without_section: quirks.page_without_section,
            small_page_sides: quirks.small_page_sides,
            snap_to_chars_grid: quirks.snap_to_chars_grid,
            vertical_section: quirks.vertical_section,
            repeated_note_id: quirks.repeated_note_id,
            body_field_results: quirks.body_field_results,
            letters_reference: quirks.letters_reference,
            header_field_results: quirks.header_field_results,
            automatic_hyphenation: quirks.automatic_hyphenation,
            continuous_section_end: quirks.continuous_section_end,
            markup: quirks.markup,
            markup_mode: None,
            text_store: crate::TextStore::PackageMarkup,
            list_levels: ListLevels::of(quirks),
            plot_rules: PlotRules::of(quirks),
            own_separator_spacing: quirks.own_separator_spacing,
            unlisted_endnote_separator: quirks.unlisted_endnote_separator,
            saved_date_without_picture: quirks.saved_date_without_picture,
            nary_limits: NaryLimits::of(quirks),
            author_colors: quirks.author_colors,
            move_marks: quirks.move_marks,
        }
    }

    /// The reader's settings of the test device, with its quirk `BuiltInList` as
    /// `built_in_list`, as the tests choose it.
    #[cfg(test)]
    pub(crate) fn with_built_in_list(built_in_list: BuiltInList) -> Self {
        Self {
            built_in_list,
            ..Self::base()
        }
    }

    /// The reader's settings of the test device, as the tests start from them.
    #[cfg(test)]
    pub(crate) fn base() -> Self {
        Self::of(&crate::grid::base_quirks())
    }

    /// The settings with the quirks `AuthorColors` as `colors` and `MoveMarks` as `moves`, as
    /// the tests choose them.
    #[cfg(test)]
    pub(crate) const fn with_author_marks(self, colors: AuthorColors, moves: MoveMarks) -> Self {
        Self {
            author_colors: colors,
            move_marks: moves,
            ..self
        }
    }

    /// The settings with the quirk `InsertionRevision` as `insertions`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_insertions(self, insertions: InsertionRevision) -> Self {
        Self {
            insertion_revision: insertions,
            ..self
        }
    }

    /// The settings with the quirk `BodyFieldResults` as `value`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_body_results(self, value: BodyFieldResults) -> Self {
        Self {
            body_field_results: value,
            ..self
        }
    }

    /// The settings with the quirk `SavedDateWithoutPicture` as `value`, as the tests choose
    /// it.
    #[cfg(test)]
    pub(crate) const fn with_saved_dates(self, value: SavedDateWithoutPicture) -> Self {
        Self {
            saved_date_without_picture: value,
            ..self
        }
    }

    /// The settings with the quirk `HeaderFieldResults` as `value`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_header_results(self, value: HeaderFieldResults) -> Self {
        Self {
            header_field_results: value,
            ..self
        }
    }

    /// The settings with the quirk `ContinuousSectionEnd` as `value`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_section_ends(self, value: ContinuousSectionEnd) -> Self {
        Self {
            continuous_section_end: value,
            ..self
        }
    }

    /// The settings with the quirk `PageWithoutSection` as `value`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_page(self, value: PageWithoutSection) -> Self {
        Self {
            page_without_section: value,
            ..self
        }
    }

    /// The settings with the quirk `SmallPageSides` as `value`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_small_page_sides(self, value: SmallPageSides) -> Self {
        Self {
            small_page_sides: value,
            ..self
        }
    }

    /// The settings with the quirk `SnapToCharsGrid` as `value`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_snap_to_chars_grid(self, value: SnapToCharsGrid) -> Self {
        Self {
            snap_to_chars_grid: value,
            ..self
        }
    }

    /// The settings with the quirk `VerticalSection` as `value`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_vertical_section(self, value: VerticalSection) -> Self {
        Self {
            vertical_section: value,
            ..self
        }
    }

    /// The settings with the quirk `RepeatedNoteId` as `value`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_repeated_notes(self, value: RepeatedNoteId) -> Self {
        Self {
            repeated_note_id: value,
            ..self
        }
    }

    /// Word's built-in list on the target. Under `BuiltInList::ForUndefined`, it numbers the
    /// lists that a part does not define, and each level hangs its label by
    /// `BUILT_IN_LIST_INDENT` left of its text, which lies one step further right for each
    /// level. Under `WithoutPart`, it numbers only a package without a numbering part, and its
    /// levels have no indent.
    pub(crate) const fn built_in_list(self) -> BuiltIn {
        match self.built_in_list {
            BuiltInList::WithoutPart => BuiltIn {
                indent_step: None,
                for_undefined: false,
            },
            // quirk: BuiltInList::ForUndefined (src/quirks.rs)
            BuiltInList::ForUndefined => BuiltIn {
                indent_step: Some(BUILT_IN_LIST_INDENT),
                for_undefined: true,
            },
        }
    }

    /// How the target writes numbers in the formats of `ST_NumberFormat`.
    pub(crate) const fn number_formats(self) -> NumberFormats {
        self.number_formats
    }

    /// How the target sizes an inline VML shape.
    pub(crate) const fn vml_sizes(self) -> VmlSizes {
        self.vml_sizes
    }

    /// How the target reads a run's font size.
    pub(crate) const fn font_sizes(self) -> FontSizes {
        self.font_sizes
    }

    /// How the target reads the elements that a run's text element holds.
    pub(crate) const fn text_children(self) -> TextChildren {
        self.text_children
    }

    /// How the reader reads the line style of a border side.
    pub(crate) const fn border_styles(self) -> BorderStyles {
        self.border_styles
    }

    /// How the reader reads a shading that can replace an inherited fill.
    pub(crate) const fn own_shadings(self) -> OwnShadings {
        self.own_shadings
    }

    /// Where the target places the limits of an n-ary operator.
    pub(crate) const fn nary_limits(self) -> NaryLimits {
        self.nary_limits
    }

    /// How the target reads a paragraph's list level.
    pub(crate) const fn list_levels(self) -> ListLevels {
        self.list_levels
    }

    /// Which charts the target draws, and the rule that places each one's plot area.
    pub(crate) const fn plot_rules(self) -> PlotRules {
        self.plot_rules
    }

    /// These settings for a document that `saving_application` saved, whose chart parts read a
    /// missing flag as [`PlotRules::missing_flags`] says.
    pub(crate) const fn with_saving_application(
        self,
        saving_application: SavingApplication,
    ) -> Self {
        Self {
            plot_rules: self.plot_rules.with_saving_application(saving_application),
            ..self
        }
    }

    /// How the document's chart parts read a chart flag that they do not write.
    pub(crate) const fn missing_chart_flags(self) -> MissingFlags {
        self.plot_rules.missing_flags()
    }

    /// These settings with the decimal and group separators of the machine's numbers,
    /// `separators`, which chart labels in their number formats write.
    pub(crate) const fn with_number_separators(self, separators: Option<NumberSeparators>) -> Self {
        Self {
            plot_rules: PlotRules {
                separators,
                ..self.plot_rules
            },
            ..self
        }
    }

    /// These settings with the region of the machine, which gives the dates of chart labels their
    /// names and order; `en-US` when the profile gives none.
    pub(crate) const fn with_region(self, region: Option<Region>) -> Self {
        Self {
            plot_rules: PlotRules {
                region: match region {
                    Some(region) => region,
                    None => Region::EnUs,
                },
                ..self.plot_rules
            },
            ..self
        }
    }

    /// The section of a body without section properties: the page that the target gives such a
    /// document, US Letter under `PageWithoutSection::Letter` and A4 (`A4_PAGE_SIZE`) under
    /// `A4`, with the defaults of a section that says nothing.
    pub(crate) fn template_section(self) -> Section {
        let section = Section::default();
        match self.page_without_section {
            PageWithoutSection::Letter => section,
            // quirk: PageWithoutSection::A4 (src/quirks.rs)
            PageWithoutSection::A4 => {
                let (width, height) = A4_PAGE_SIZE;
                Section {
                    width,
                    height,
                    ..section
                }
            }
        }
    }

    /// The character cells `cells` of a section whose grid snaps characters, as the target
    /// lays them out: kept under `SnapToCharsGrid::LinesAndCells`, none under `NoGrid`, where
    /// the section lays out as one without a grid.
    pub(crate) const fn snap_grid_cells(self, cells: Option<Length>) -> Option<Length> {
        match self.snap_to_chars_grid {
            SnapToCharsGrid::NoGrid => None,
            // quirk: SnapToCharsGrid::LinesAndCells (src/quirks.rs)
            SnapToCharsGrid::LinesAndCells => cells,
        }
    }

    /// Whether the target lays out a section whose text runs down the page (`w:textDirection`
    /// `tbRl`) on a turned page: under `VerticalSection::TurnedPage`, and not under `Across`,
    /// where the section lays out upright.
    pub(crate) const fn turns_pages(self) -> bool {
        match self.vertical_section {
            VerticalSection::Across => false,
            // quirk: VerticalSection::TurnedPage (src/quirks.rs)
            VerticalSection::TurnedPage => true,
        }
    }

    /// The smallest page side that the target prints, to which it raises a smaller side:
    /// `SMALLEST_PAGE_SIDE` under `SmallPageSides::Raised`, none under `AsWritten`.
    pub(crate) const fn smallest_page_side(self) -> Option<Length> {
        match self.small_page_sides {
            SmallPageSides::AsWritten => None,
            // quirk: SmallPageSides::Raised (src/quirks.rs)
            SmallPageSides::Raised => Some(SMALLEST_PAGE_SIDE),
        }
    }

    /// The paragraph properties of the note separator that Word draws itself when the
    /// settings list no separators. Under `OwnSeparatorSpacing::Inherited` it has none of its
    /// own, so it takes all of `Normal` and the defaults; under `Plain` it has no space before
    /// or after and single lines, and takes the rest from them.
    pub(crate) fn own_separator_props(self) -> ParaProps {
        match self.own_separator_spacing {
            OwnSeparatorSpacing::Inherited => ParaProps::default(),
            // quirk: OwnSeparatorSpacing::Plain (src/quirks.rs)
            OwnSeparatorSpacing::Plain => ParaProps {
                before: Some(Length::ZERO),
                after: Some(Length::ZERO),
                line: Some(LineSpacing::SINGLE),
                ..ParaProps::default()
            },
        }
    }

    /// Which separators stand above the endnotes, where the settings list the special endnotes
    /// or not (`listed`): the endnotes part's own where they list them; where they list none,
    /// still the endnotes part's under `UnlistedEndnoteSeparator::Written`, and Word's own under
    /// `Own`.
    pub(crate) const fn endnote_separators(self, listed: NoteSeparators) -> NoteSeparators {
        match self.unlisted_endnote_separator {
            UnlistedEndnoteSeparator::Written => NoteSeparators::Listed,
            // quirk: UnlistedEndnoteSeparator::Own (src/quirks.rs)
            UnlistedEndnoteSeparator::Own => listed,
        }
    }

    /// Files the normal note `story` of the number `id` in `notes`, and whether a note of that
    /// number was there: under `RepeatedNoteId::LaterReplaces` the later note replaces it, and
    /// under `FirstStays` the first one stays.
    pub(crate) fn file_note<T>(self, notes: &mut HashMap<NoteId, T>, id: NoteId, story: T) -> bool {
        match self.repeated_note_id {
            RepeatedNoteId::LaterReplaces => notes.insert(id, story).is_some(),
            // quirk: RepeatedNoteId::FirstStays (src/quirks.rs)
            RepeatedNoteId::FirstStays => match notes.entry(id) {
                Entry::Vacant(entry) => {
                    entry.insert(story);
                    false
                }
                Entry::Occupied(_) => true,
            },
        }
    }

    /// Which paragraphs that refer to the letters of an equation are displays, as the quirk
    /// `LettersReference` says.
    pub(crate) const fn letters_reference(self) -> LettersReference {
        self.letters_reference
    }

    /// The fields that Word updates in the body, as the quirk `BodyFieldResults` says.
    pub(crate) const fn body_updates(self) -> Updates {
        // quirk: BodyFieldResults (src/quirks.rs)
        match self.body_field_results {
            BodyFieldResults::ComputesFields => Updates::Computed,
            BodyFieldResults::ComputesFieldsAndReferences => Updates::References,
            BodyFieldResults::ShowsStoredResults => Updates::WithoutResult,
        }
    }

    /// The fields that Word updates in a header or footer, as the quirk `HeaderFieldResults`
    /// says.
    pub(crate) const fn header_updates(self) -> Updates {
        // quirk: HeaderFieldResults (src/quirks.rs)
        match self.header_field_results {
            HeaderFieldResults::ComputesFields => Updates::Live,
            HeaderFieldResults::ComputesFieldsAndNumbers => Updates::LiveNumbers,
            HeaderFieldResults::ComputesPageFields => Updates::PageFields,
        }
    }

    /// The date and time picture of a `SAVEDATE` or `PRINTDATE` field without its own, as the
    /// quirk `SavedDateWithoutPicture` says; none where such a field keeps its stored result.
    pub(crate) const fn saved_date_picture(self) -> Option<&'static str> {
        match self.saved_date_without_picture {
            // quirk: SavedDateWithoutPicture::KeepsStoredResult (src/quirks.rs)
            SavedDateWithoutPicture::KeepsStoredResult => None,
            // quirk: SavedDateWithoutPicture::DateAndTime (src/quirks.rs)
            SavedDateWithoutPicture::DateAndTime => Some(crate::dates::SAVED_DATE_PICTURE),
        }
    }

    /// Warns through `reader` that the settings ask for automatic hyphenation, when `asked`, on
    /// a target that hyphenates no language (`AutomaticHyphenation::Off`) and so keeps every
    /// word whole.
    pub(crate) fn check_hyphenation(self, reader: &mut PartReader, asked: bool) {
        // quirk: AutomaticHyphenation::Off (src/quirks.rs)
        if asked && self.automatic_hyphenation == AutomaticHyphenation::Off {
            reader.feature_not_supported(Feature::AutoHyphenation);
        }
    }

    /// The languages whose words the target hyphenates under the configured `proofing`
    /// languages, as the quirk `AutomaticHyphenation` says: none where it hyphenates nothing.
    pub(crate) fn hyphenated_languages(
        self,
        proofing: Option<&[f_office_hyphenate::Language]>,
    ) -> &[f_office_hyphenate::Language] {
        // quirk: AutomaticHyphenation::EnglishFrenchSpanish (src/quirks.rs)
        self.automatic_hyphenation.languages(proofing)
    }

    /// Whether the empty paragraph that ends a section of `columns` columns before a continuous
    /// section keeps its part in the spacing without a line, after a paragraph of its section:
    /// under `ContinuousSectionEnd::KeepsSpacesWithoutLine`, in a section of one column.
    pub(crate) fn keeps_end_spaces(self, columns: usize) -> bool {
        // quirk: ContinuousSectionEnd::KeepsSpacesWithoutLine (src/quirks.rs)
        self.continuous_section_end == ContinuousSectionEnd::KeepsSpacesWithoutLine && columns <= 1
    }

    /// Marks `props`, of an empty paragraph that ends a section before a continuous section on
    /// the same page and keeps its line, to stay on its page also where its line has no room at
    /// the page's foot (`SectionEndFoot::Stays`).
    pub(crate) fn keep_end_on_page(props: &mut Rc<ParaProps>) {
        // quirk: SectionEndFoot::Stays (src/quirks.rs)
        Rc::make_mut(props).internal.set_section_end_stays();
    }

    /// Overrides the effective markup display mode for this layout pass.
    pub(crate) const fn with_markup_mode(mut self, mode: crate::revisions::MarkupMode) -> Self {
        self.markup_mode = Some(mode);
        self
    }

    /// These settings for a document whose text `store` holds.
    pub(crate) const fn with_text_store(mut self, store: crate::TextStore) -> Self {
        self.text_store = store;
        self
    }

    /// What holds the document's text.
    pub(crate) const fn text_store(self) -> crate::TextStore {
        self.text_store
    }

    /// Resolves the active [`crate::revisions::MarkupMode`], defaulting to the target profile's `Markup` quirk
    /// when not explicitly overridden.
    pub(crate) fn effective_markup_mode(self) -> crate::revisions::MarkupMode {
        if let Some(mode) = self.markup_mode {
            return mode;
        }
        // quirk: Markup (src/quirks.rs)
        if self.markup == Markup::PrintsMarkupArea {
            crate::revisions::MarkupMode::AllMarkup
        } else {
            crate::revisions::MarkupMode::NoMarkup
        }
    }

    /// The markup colors of a document's authors. Under `AuthorColors::InOrderMet`, when the
    /// target prints the markup (`MarkupMode::AllMarkup`), they take the document's author order,
    /// which `read` reads; otherwise the reader reads no order.
    pub(crate) fn author_palette(self, read: impl FnOnce() -> AuthorOrder) -> AuthorPalette {
        let order = match self.author_colors {
            // quirk: AuthorColors::InOrderMet (src/quirks.rs)
            AuthorColors::InOrderMet if self.prints_comments() => read(),
            AuthorColors::ByName | AuthorColors::InOrderMet => AuthorOrder::default(),
        };
        AuthorPalette::new(self, order)
    }

    /// The colors of the markup of `author`, whom the document's author order numbers
    /// `number`. Under `AuthorColors::ByName`, its tracked changes take one of
    /// `AUTHOR_COLORS` by an FNV-1a hash of its name, and its balloons `BALLOON_LINE` and
    /// `BALLOON_FILL`. Under `InOrderMet`, the color of `ORDERED_AUTHOR_COLORS` at `number`
    /// marks its changes and lines its balloons, and the fill of `ORDERED_AUTHOR_FILLS` at
    /// `number` fills them, from the first again after the last.
    pub(crate) fn author_markup(self, author: &str, number: usize) -> AuthorMarkup {
        match self.author_colors {
            AuthorColors::ByName => {
                let (basis, prime) = FNV_32;
                let hash = author.bytes().fold(basis, |hash, byte| {
                    (hash ^ u32::from(byte)).wrapping_mul(prime)
                });
                let index = usize::try_from(hash).unwrap_or(0) % AUTHOR_COLORS.len();
                AuthorMarkup {
                    text: AUTHOR_COLORS.get(index).copied().unwrap_or_default(),
                    line: BALLOON_LINE,
                    fill: BALLOON_FILL,
                }
            }
            // quirk: AuthorColors::InOrderMet (src/quirks.rs)
            AuthorColors::InOrderMet => {
                let index = number % ORDERED_AUTHOR_COLORS.len();
                let color = ORDERED_AUTHOR_COLORS
                    .get(index)
                    .copied()
                    .unwrap_or_default();
                AuthorMarkup {
                    text: color,
                    line: color,
                    fill: ORDERED_AUTHOR_FILLS.get(index).copied().unwrap_or_default(),
                }
            }
        }
    }

    /// The color and the line of the runs of the tracked change `change` of an author whose
    /// markup is `markup`: the author's color, a line through removed text and under added
    /// text. Under `MoveMarks::DoubleLinesInGreen`, a move's text takes `MOVE_COLOR` with two
    /// lines through where it left and two lines under where it arrived.
    pub(crate) const fn change_mark(
        self,
        change: InlineChange,
        markup: AuthorMarkup,
    ) -> ChangeMark {
        match (self.move_marks, change) {
            // quirk: MoveMarks::DoubleLinesInGreen (src/quirks.rs)
            (MoveMarks::DoubleLinesInGreen, InlineChange::MovedAway) => ChangeMark {
                color: MOVE_COLOR,
                line: ChangeLine::DoubleThrough,
            },
            (MoveMarks::DoubleLinesInGreen, InlineChange::MovedHere) => ChangeMark {
                color: MOVE_COLOR,
                line: ChangeLine::DoubleUnder,
            },
            (MoveMarks::AsChanges | MoveMarks::DoubleLinesInGreen, _) => ChangeMark {
                color: markup.text,
                line: if change.removed() {
                    ChangeLine::Through
                } else {
                    ChangeLine::Under
                },
            },
        }
    }

    /// Whether the layout prints comments in balloons (`MarkupMode::AllMarkup`).
    pub(crate) fn prints_comments(self) -> bool {
        self.effective_markup_mode() == crate::revisions::MarkupMode::AllMarkup
    }

    /// Projects tracked changes of `doc` according to the active [`crate::revisions::MarkupMode`] before reading.
    pub(crate) fn accept_revisions(self, doc: &mut Document) {
        self.accept_revisions_from(doc, crate::revisions::WaitingDeletion::default());
    }

    /// [`Self::accept_revisions`] for `doc`, a window of a larger part, whose walks over its
    /// tracked changes start where the deleted characters `waiting` wait for a run.
    pub(crate) fn accept_revisions_from(
        self,
        doc: &mut Document,
        waiting: crate::revisions::WaitingDeletion,
    ) {
        match self.effective_markup_mode() {
            crate::revisions::MarkupMode::NoMarkup => {
                crate::revisions::accept_from(doc, self, waiting);
            }
            crate::revisions::MarkupMode::SimpleMarkup => {
                crate::revisions::accept_simple(doc, self, waiting);
            }
            crate::revisions::MarkupMode::Original => crate::revisions::reject(doc),
            crate::revisions::MarkupMode::AllMarkup => {}
        }
    }

    /// Whether [`Self::accept_revisions`] accepts the tracked changes, whose walks then carry
    /// deleted characters from one element to the next.
    pub(crate) fn accepts_revisions(self) -> bool {
        matches!(
            self.effective_markup_mode(),
            crate::revisions::MarkupMode::NoMarkup | crate::revisions::MarkupMode::SimpleMarkup
        )
    }

    /// The buffer-only characters of a run, `only`, that the text buffers count: under
    /// `FieldBuffer::MarksAndCode`, the marks and the code of the fields that the run held, and
    /// those of the field that Word makes of a hyperlink with the characters of its address, as
    /// `target` counts the target of a relationship.
    pub(crate) fn buffer_only(only: &BufferOnly, target: &dyn Fn(&str) -> usize) -> usize {
        only.characters + only.relationship.as_deref().map_or(0, target)
    }

    /// What makes the insertion of `author` at `date` one revision with another, as the quirk
    /// `InsertionRevision` says: its author, and its date to the minute under
    /// `AuthorAndMinute`.
    pub(crate) fn revision_key<'a>(
        self,
        author: &'a str,
        date: Option<&'a str>,
    ) -> (&'a str, Option<&'a str>) {
        // quirk: InsertionRevision (src/quirks.rs)
        self.insertion_revision.key(author, date)
    }

    /// Prepares the links of the tables of contents in the part `part`, whose XML is `doc`,
    /// before runs lose their XML context. Under `TocLinkStyle::OmitsSelectedStyle`, a link's
    /// runs leave out the character style that the TOC selects (`crate::toc_links::prepare`);
    /// under `TocLinkStyle::KeepsSelectedStyle`, they stay as written.
    pub(crate) fn prepare_toc_links(
        self,
        doc: &mut Document,
        (part, ids): (&str, &ParagraphIds),
        styles: &Styles,
    ) {
        // quirk: TocLinkStyle (src/quirks.rs)
        match self.toc_link_style {
            TocLinkStyle::OmitsSelectedStyle => {
                crate::toc_links::prepare(doc, (part, ids), styles);
            }
            TocLinkStyle::KeepsSelectedStyle => {}
        }
    }

    /// How the inks of a JPEG file of four components convert to colors on the target.
    pub(crate) const fn ink_conversion(self) -> InkConversion {
        // quirk: FourComponentInks (src/quirks.rs)
        match self.four_component_inks {
            FourComponentInks::ThroughEmbeddedProfile => InkConversion::EmbeddedProfile,
            FourComponentInks::ThroughInkTable => InkConversion::InkTable,
        }
    }

    /// Gives `styles` the styles of the default template where the settings link them,
    /// `template` being the settings' `w:linkStyles`, as `LinkedStyles::Template` says.
    pub(crate) fn link_template_styles(template: TemplateStyles, styles: &mut Styles) {
        // quirk: LinkedStyles::Template (src/quirks.rs)
        if template == TemplateStyles::Linked {
            styles.take_template();
        }
    }

    /// The theme of a document without a theme part: the Latin fonts and the color scheme of
    /// the theme of the target's default template, as the quirk `TemplateTheme` names them.
    pub(crate) fn template_theme(self) -> Theme {
        // quirk: TemplateTheme (src/quirks.rs)
        let theme = self.template_theme;
        Theme::of_template(theme.minor(), theme.major(), theme.colors())
    }
}

/// How the reader writes numbers in the formats of `ST_NumberFormat` on a target, made from its
/// resolved quirks. Without a target, as for a reader of a part outside a document, numbers
/// take decimal digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NumberFormats {
    forms: NumberForms,
}

impl Default for NumberFormats {
    fn default() -> Self {
        Self {
            forms: NumberForms::Digits,
        }
    }
}

impl NumberFormats {
    /// The number formats of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            forms: quirks.number_forms,
        }
    }

    /// The number formats of a target whose quirk `NumberForms` is `forms`, as the tests choose
    /// it.
    #[cfg(test)]
    pub(crate) const fn with_forms(forms: NumberForms) -> Self {
        Self { forms }
    }

    /// The format in which the target writes numbers of the format `format`: under
    /// `NumberForms::Digits`, a format of [`Form`] or `ordinalText` is decimal, but a number in
    /// dashes keeps its format.
    pub(crate) fn format(self, format: Format) -> Format {
        // quirk: NumberForms::Digits (src/quirks.rs)
        match (self.forms, format) {
            (NumberForms::Digits, Format::Signs(form)) if form != Form::InDashes => Format::Decimal,
            (NumberForms::Digits, Format::OrdinalText) => Format::Decimal,
            _ => format,
        }
    }
}

/// The placeholder text of a chart's title without text in Word's English interface.
const ENGLISH_CHART_TITLE: &str = "Chart Title";

/// Which charts a target draws and the rule that places each one's plot area, made from its
/// resolved quirks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlotRules {
    area: ChartPlotArea,
    automatic_title: ChartAutomaticTitle,
    style_look: ChartStyleLook,
    title_text: ChartTitleText,
    title_placeholder: ChartTitlePlaceholder,
    scatter: ChartScatter,
    horizontal_bars: ChartHorizontalBars,
    pies: ChartPies,
    pies_3d: ChartPies3D,
    columns_3d: ChartColumns3D,
    marker_looks: ChartMarkerLooks,
    deleted_axis: ChartDeletedAxis,
    low_labels: ChartLowLabels,
    blank_points: ChartBlankPoints,
    pie_explosion: ChartPieExplosion,
    point_labels: ChartPointLabels,
    label_keys: ChartLabelKeys,
    missing_flags: ChartMissingFlags,
    view_angles: ChartViewAngles,
    /// The application that saved the document, which the quirks `ChartMissingFlags` and
    /// `ChartViewAngles` read; [`SavingApplication::Other`] until the reading names the
    /// document's.
    saving_application: SavingApplication,
    bar_vary_colors: ChartBarVaryColors,
    /// The decimal and group separators of the machine's numbers, or `None` when the profile
    /// gives none.
    separators: Option<NumberSeparators>,
    /// The region of the machine.
    region: Region,
}

impl PlotRules {
    /// The plot rules of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            area: quirks.chart_plot_area,
            automatic_title: quirks.chart_automatic_title,
            style_look: quirks.chart_style_look,
            title_text: quirks.chart_title_text,
            title_placeholder: quirks.chart_title_placeholder,
            scatter: quirks.chart_scatter,
            horizontal_bars: quirks.chart_horizontal_bars,
            pies: quirks.chart_pies,
            pies_3d: quirks.chart_pies_3d,
            columns_3d: quirks.chart_columns_3d,
            marker_looks: quirks.chart_marker_looks,
            deleted_axis: quirks.chart_deleted_axis,
            low_labels: quirks.chart_low_labels,
            blank_points: quirks.chart_blank_points,
            pie_explosion: quirks.chart_pie_explosion,
            point_labels: quirks.chart_point_labels,
            label_keys: quirks.chart_label_keys,
            missing_flags: quirks.chart_missing_flags,
            view_angles: quirks.chart_view_angles,
            saving_application: SavingApplication::Other,
            bar_vary_colors: quirks.chart_bar_vary_colors,
            separators: None,
            region: Region::EnUs,
        }
    }

    /// The plot rules of a target whose quirk `ChartPlotArea` is `area`, and whose automatic
    /// titles are not known, as the tests choose it.
    #[cfg(test)]
    pub(crate) fn with_area(area: ChartPlotArea) -> Self {
        Self {
            area,
            automatic_title: ChartAutomaticTitle::Unknown,
            style_look: ChartStyleLook::Unknown,
            title_text: ChartTitleText::Unknown,
            title_placeholder: ChartTitlePlaceholder::Unknown,
            scatter: ChartScatter::Unknown,
            horizontal_bars: ChartHorizontalBars::Unknown,
            pies: ChartPies::Unknown,
            pies_3d: ChartPies3D::Unknown,
            columns_3d: ChartColumns3D::Unknown,
            marker_looks: ChartMarkerLooks::Unknown,
            deleted_axis: ChartDeletedAxis::Unknown,
            low_labels: ChartLowLabels::Unknown,
            blank_points: ChartBlankPoints::Unknown,
            pie_explosion: ChartPieExplosion::Unknown,
            point_labels: ChartPointLabels::Unknown,
            label_keys: ChartLabelKeys::Unknown,
            missing_flags: ChartMissingFlags::Unknown,
            view_angles: ChartViewAngles::Unknown,
            saving_application: SavingApplication::Other,
            bar_vary_colors: ChartBarVaryColors::Unknown,
            separators: Some(NumberSeparators::default()),
            region: Region::EnUs,
        }
    }

    /// The region of the machine.
    pub(crate) const fn region(self) -> Region {
        self.region
    }

    /// These rules with the quirk `ChartAutomaticTitle` at `automatic_title`, as the tests
    /// choose it.
    #[cfg(test)]
    pub(crate) const fn with_automatic_title(self, automatic_title: ChartAutomaticTitle) -> Self {
        Self {
            automatic_title,
            ..self
        }
    }

    /// These rules with the quirk `ChartStyleLook` at `style_look`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_style_look(self, style_look: ChartStyleLook) -> Self {
        Self { style_look, ..self }
    }

    /// These rules with the quirk `ChartTitleText` at `title_text`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_title_text(self, title_text: ChartTitleText) -> Self {
        Self { title_text, ..self }
    }

    /// These rules with the quirk `ChartTitlePlaceholder` at `title_placeholder`, as the tests
    /// choose it.
    #[cfg(test)]
    pub(crate) const fn with_title_placeholder(
        self,
        title_placeholder: ChartTitlePlaceholder,
    ) -> Self {
        Self {
            title_placeholder,
            ..self
        }
    }

    /// These rules with the quirk `ChartScatter` at `scatter`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_scatter(self, scatter: ChartScatter) -> Self {
        Self { scatter, ..self }
    }

    /// These rules with the quirk `ChartHorizontalBars` at `horizontal_bars`, as the tests choose
    /// it.
    #[cfg(test)]
    pub(crate) const fn with_horizontal_bars(self, horizontal_bars: ChartHorizontalBars) -> Self {
        Self {
            horizontal_bars,
            ..self
        }
    }

    /// These rules with the quirk `ChartPies` at `pies`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_pies(self, pies: ChartPies) -> Self {
        Self { pies, ..self }
    }

    /// These rules with the quirk `ChartPies3D` at `pies_3d`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_pies_3d(self, pies_3d: ChartPies3D) -> Self {
        Self { pies_3d, ..self }
    }

    /// These rules with the quirk `ChartColumns3D` at `columns_3d`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_columns_3d(self, columns_3d: ChartColumns3D) -> Self {
        Self { columns_3d, ..self }
    }

    /// These rules with the quirk `ChartMarkerLooks` at `marker_looks`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_marker_looks(self, marker_looks: ChartMarkerLooks) -> Self {
        Self {
            marker_looks,
            ..self
        }
    }

    /// These rules with the quirk `ChartDeletedAxis` at `deleted_axis`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_deleted_axis(self, deleted_axis: ChartDeletedAxis) -> Self {
        Self {
            deleted_axis,
            ..self
        }
    }

    /// These rules with the quirk `ChartLowLabels` at `low_labels`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_low_labels(self, low_labels: ChartLowLabels) -> Self {
        Self { low_labels, ..self }
    }

    /// These rules with the quirk `ChartBlankPoints` at `blank_points`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_blank_points(self, blank_points: ChartBlankPoints) -> Self {
        Self {
            blank_points,
            ..self
        }
    }

    /// Whether the target draws a chart of columns, horizontal bars, lines or a pie with a
    /// blank point, as its `c:dispBlanksAs` says: never under `ChartBlankPoints::Unknown`,
    /// always under `AsDisplayed`.
    pub(crate) const fn draws_blank_points(self) -> bool {
        match self.blank_points {
            ChartBlankPoints::Unknown => false,
            // quirk: ChartBlankPoints::AsDisplayed (src/quirks.rs)
            ChartBlankPoints::AsDisplayed => true,
        }
    }

    /// These rules with the quirk `ChartPointLabels` at `point_labels`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_point_labels(self, point_labels: ChartPointLabels) -> Self {
        Self {
            point_labels,
            ..self
        }
    }

    /// What a point label takes where it writes no separator or no number format of its own:
    /// its labels' separator, and else their default where the target joins its parts so, else
    /// ", "; and its labels' format for its percent where the target writes it so, else a whole
    /// percent.
    pub(crate) const fn point_label_defaults(self) -> PointLabelDefaults {
        match self.point_labels {
            ChartPointLabels::Unknown => PointLabelDefaults {
                separator: Some(", "),
                labels_format: false,
            },
            // quirk: ChartPointLabels::FromLabels (src/quirks.rs)
            ChartPointLabels::FromLabels => PointLabelDefaults {
                separator: None,
                labels_format: true,
            },
        }
    }

    /// Whether the labels that show the legend key are drawn, where their series' kind draws
    /// square keys (`square_keys`: a bar or column series, a pie or a doughnut): under
    /// `ChartLabelKeys::Squares`, those, and under `Unknown` none, so that every label of their
    /// series is left out.
    pub(crate) const fn draws_label_keys(self, square_keys: bool) -> bool {
        match self.label_keys {
            ChartLabelKeys::Unknown => false,
            // quirk: ChartLabelKeys::Squares (src/quirks.rs)
            ChartLabelKeys::Squares => square_keys,
        }
    }

    /// Whether a data label, a series' labels or a point's own label, that shows a part that
    /// its chart does not have is drawn without that part: the bubble size
    /// (`c:showBubbleSize`), which no drawn chart has, and the percent (`c:showPercent`) outside
    /// a pie or a doughnut. Under `ChartLabelKeys::Squares` it is; under `Unknown` the series'
    /// labels are left out.
    pub(crate) const fn draws_without_absent_parts(self) -> bool {
        match self.label_keys {
            ChartLabelKeys::Unknown => false,
            // quirk: ChartLabelKeys::Squares (src/quirks.rs)
            ChartLabelKeys::Squares => true,
        }
    }

    /// How the document's chart parts read a chart flag that they do not write: under
    /// `ChartMissingFlags::BySavingApplication`, as off in a document that Word 2007 or an
    /// earlier Word saved and as on in every other, and under `Unknown` as F-Office read it
    /// before, which each flag's reader keeps.
    pub(crate) const fn missing_flags(self) -> MissingFlags {
        match self.missing_flags {
            ChartMissingFlags::Unknown => MissingFlags::Unknown,
            // quirk: ChartMissingFlags::BySavingApplication (src/quirks.rs)
            ChartMissingFlags::BySavingApplication => match self.saving_application {
                SavingApplication::EarlyWord => MissingFlags::Off,
                SavingApplication::Other => MissingFlags::On,
            },
        }
    }

    /// The tilt and the turn in degrees that a 3-D column chart of the document takes when its
    /// `c:view3D` does not write them or writes them without a value: under
    /// `ChartViewAngles::BySavingApplication`, Word's default view in a document that Word 2007
    /// or an earlier Word saved and 0 in every other, and under `Unknown` 0.
    pub(crate) const fn missing_view_degrees(self) -> (i64, i64) {
        match self.view_angles {
            ChartViewAngles::Unknown => (0, 0),
            // quirk: ChartViewAngles::BySavingApplication (src/quirks.rs)
            ChartViewAngles::BySavingApplication => match self.saving_application {
                SavingApplication::EarlyWord => CHART_EARLY_WORD_VIEW,
                SavingApplication::Other => (0, 0),
            },
        }
    }

    /// These rules for a document that `saving_application` saved.
    pub(crate) const fn with_saving_application(
        self,
        saving_application: SavingApplication,
    ) -> Self {
        Self {
            saving_application,
            ..self
        }
    }

    /// These rules with the quirk `ChartMissingFlags` at `missing_flags`, as the tests choose
    /// it.
    #[cfg(test)]
    pub(crate) const fn with_missing_flags(self, missing_flags: ChartMissingFlags) -> Self {
        Self {
            missing_flags,
            ..self
        }
    }

    /// These rules with the quirk `ChartViewAngles` at `view_angles`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_view_angles(self, view_angles: ChartViewAngles) -> Self {
        Self {
            view_angles,
            ..self
        }
    }

    /// These rules with the quirk `ChartLabelKeys` at `label_keys`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_label_keys(self, label_keys: ChartLabelKeys) -> Self {
        Self { label_keys, ..self }
    }

    /// These rules with the quirk `ChartPieExplosion` at `pie_explosion`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_pie_explosion(self, pie_explosion: ChartPieExplosion) -> Self {
        Self {
            pie_explosion,
            ..self
        }
    }

    /// The resolved pie slice explosions a target draws for `series` and per-slice `slices`, or
    /// `ChartReason::PieExplosion` when any slice is pulled out on a target that does not draw
    /// pulled-out pie slices.
    pub(crate) fn pie_explosion(
        self,
        series: u32,
        slices: Vec<u32>,
    ) -> Result<PieExplosion, ChartReason> {
        let pulled = series > 0 || slices.iter().any(|&e| e > 0);
        if !pulled {
            return Ok(PieExplosion { series: 0, slices });
        }
        match self.pie_explosion {
            ChartPieExplosion::Unknown => Err(ChartReason::PieExplosion),
            // quirk: ChartPieExplosion::PulledOut (src/quirks.rs)
            ChartPieExplosion::PulledOut => Ok(PieExplosion { series, slices }),
        }
    }

    /// These rules with the quirk `ChartBarVaryColors` at `bar_vary_colors`, as the tests choose
    /// it.
    #[cfg(test)]
    pub(crate) const fn with_bar_vary_colors(self, bar_vary_colors: ChartBarVaryColors) -> Self {
        Self {
            bar_vary_colors,
            ..self
        }
    }

    /// How a bar or column group assigns style colors for `series_count` series when
    /// `uniform_colors` is `true` (`c:varyColors` off) or `false` (`c:varyColors` omitted or on).
    pub(crate) const fn bar_color_mode(
        self,
        uniform_colors: bool,
        series_count: usize,
    ) -> BarColorMode {
        if uniform_colors {
            return BarColorMode::BySeries;
        }
        match self.bar_vary_colors {
            ChartBarVaryColors::Unknown => BarColorMode::None,
            // quirk: ChartBarVaryColors::Varied (src/quirks.rs)
            ChartBarVaryColors::Varied => {
                if series_count == 1 {
                    BarColorMode::ByCategory
                } else {
                    BarColorMode::BySeries
                }
            }
        }
    }

    /// The drawn chart group for a doughnut (`c:doughnutChart`) starting at `first_angle` degrees
    /// with `hole_size` percent inner hole (`0` when `c:holeSize` is omitted) and per-ring slice
    /// outlines `ring_outlines`.
    pub(crate) fn doughnut_group(
        first_angle: i64,
        hole_size: u32,
        ring_outlines: Vec<Vec<Option<f_office_drawingml::shape::ShapeLook>>>,
    ) -> ChartGroup {
        // quirk: ChartDoughnuts::Annulus (src/quirks.rs)
        ChartGroup::Doughnut {
            first_angle,
            hole_size,
            ring_outlines,
        }
    }

    /// The drawn chart group for a shared-axis column + line/area combination chart.
    pub(crate) fn combo_group(
        (gap, overlap, stacking): (i64, i64, BarStacking),
        (bar_count, bars_on_secondary): (usize, bool),
        second: ComboSecond,
    ) -> ChartGroup {
        // quirk: ChartComboCharts::SharedAxes (src/quirks.rs)
        ChartGroup::Combo {
            gap,
            overlap,
            stacking,
            bar_count,
            second,
            bars_on_secondary,
        }
    }

    /// Resolves where the category and value axes cross from the written `(category, value)`
    /// axis crossings, or `None` when the target does not draw them (`ChartReason::SetCrossing`).
    pub(crate) fn axis_crossings(
        category: Crossing,
        value: Crossing,
        allow_extended: bool,
    ) -> Option<(CategoryCrossing, ValueCrossing)> {
        // quirk: ChartAxisCrossings::Set (src/quirks.rs)
        let one = Decimal {
            digits: 1,
            exponent: 0,
        };
        let val_cross = match value {
            Crossing::AutoZero | Crossing::Min => ValueCrossing::Start,
            Crossing::At(Some(at)) if at <= one => ValueCrossing::Start,
            Crossing::At(Some(at)) if allow_extended => ValueCrossing::At(at),
            Crossing::Max if allow_extended => ValueCrossing::Max,
            Crossing::Max | Crossing::At(_) => return None,
        };
        let cat_cross = match category {
            Crossing::AutoZero => CategoryCrossing::AutoZero,
            Crossing::Min => CategoryCrossing::Min,
            Crossing::Max if allow_extended => CategoryCrossing::Max,
            Crossing::At(Some(at)) => CategoryCrossing::At(at),
            Crossing::Max | Crossing::At(None) => return None,
        };
        Some((cat_cross, val_cross))
    }

    /// Whether the target draws a chart of columns, horizontal bars or lines whose value axis
    /// is deleted, with the plot area in the room of its labels: never under
    /// `ChartDeletedAxis::Unknown`, always under `PlotRoom`.
    pub(crate) const fn draws_deleted_axis(self) -> bool {
        match self.deleted_axis {
            ChartDeletedAxis::Unknown => false,
            // quirk: ChartDeletedAxis::PlotRoom (src/quirks.rs)
            ChartDeletedAxis::PlotRoom => true,
        }
    }

    /// Whether the target draws a chart of columns or lines whose category labels stand at the
    /// value axis' lowest value, below the plot area: never under `ChartLowLabels::Unknown`,
    /// always under `BelowPlot`.
    pub(crate) const fn draws_low_labels(self) -> bool {
        match self.low_labels {
            ChartLowLabels::Unknown => false,
            // quirk: ChartLowLabels::BelowPlot (src/quirks.rs)
            ChartLowLabels::BelowPlot => true,
        }
    }

    /// The label format in which the target writes chart labels of the format code `code`
    /// (`General` where the part writes none), or `None` for a format that it does not write.
    /// Under `ChartLabelFormats::Codes`, with the machine's separators, General writes a value
    /// in the few characters of the label's place `place` ([`LabelFormat::general`]) and each
    /// other code that [`LabelFormat::code`] reads writes it as the code says, both in the digits
    /// of the language that the code names ([`without_languages`]). A code of the machine's own
    /// time gives the time of its region ([`LabelFormat::region_time`]). Without separators, none is written.
    pub(crate) fn label_format(self, code: &str, place: LabelPlace) -> Option<LabelFormat> {
        let general = |code: &str| code.eq_ignore_ascii_case("General");
        // quirk: ChartLabelFormats::Codes (src/quirks.rs)
        let separators = self.separators?;
        if let Some(time) = LabelFormat::region_time(code, self.region) {
            return Some(time);
        }
        let (code, digits) = without_languages(code);
        let format = if general(&code) {
            LabelFormat::general(separators, place)
        } else {
            LabelFormat::code(&code, separators)?
        };
        format.in_digits(digits)
    }

    /// These rules with the machine's separators `separators`, as the tests choose them.
    #[cfg(test)]
    pub(crate) const fn with_separators(self, separators: Option<NumberSeparators>) -> Self {
        Self { separators, ..self }
    }

    /// Whether the target draws a marker that leaves out its symbol or a part of its look with
    /// the chart style's, and a marker whose outline is `a:noFill` without an outline: never
    /// under `ChartMarkerLooks::Unknown`, always under `StyleParts`.
    pub(crate) const fn fills_marker_looks(self) -> bool {
        match self.marker_looks {
            ChartMarkerLooks::Unknown => false,
            // quirk: ChartMarkerLooks::StyleParts (src/quirks.rs)
            ChartMarkerLooks::StyleParts => true,
        }
    }

    /// Whether the target draws a chart whose plot area holds a scatter group of straight lines
    /// and markers, as the line chart of its y values with its x values on a value axis across
    /// the bottom: never under `ChartScatter::Unknown`, always under `Drawn`.
    pub(crate) const fn draws_scatter(self) -> bool {
        match self.scatter {
            ChartScatter::Unknown => false,
            // quirk: ChartScatter::Drawn (src/quirks.rs)
            ChartScatter::Drawn => true,
        }
    }

    /// Whether the target draws a chart whose plot area holds a clustered group of horizontal
    /// bars, as its column chart twin turned: never under `ChartHorizontalBars::Unknown`, always
    /// under `Turned`.
    pub(crate) const fn draws_horizontal_bars(self) -> bool {
        match self.horizontal_bars {
            ChartHorizontalBars::Unknown => false,
            // quirk: ChartHorizontalBars::Turned (src/quirks.rs)
            ChartHorizontalBars::Turned => true,
        }
    }

    /// Whether the target draws a chart whose plot area holds a pie group, as the circle that
    /// its plot area holds: never under `ChartPies::Unknown`, always under `Inscribed`.
    pub(crate) const fn draws_pies(self) -> bool {
        match self.pies {
            ChartPies::Unknown => false,
            // quirk: ChartPies::Inscribed (src/quirks.rs)
            ChartPies::Inscribed => true,
        }
    }

    /// Whether the target draws a chart whose plot area holds a 3-D pie group, as one picture
    /// of its plot area: never under `ChartPies3D::Unknown`, always under `Picture`.
    pub(crate) const fn draws_pies_3d(self) -> bool {
        match self.pies_3d {
            ChartPies3D::Unknown => false,
            // quirk: ChartPies3D::Picture (src/quirks.rs)
            ChartPies3D::Picture => true,
        }
    }

    /// Whether the target draws a chart whose plot area holds a 3-D bar group of columns seen
    /// with right-angle axes, boxes or clustered columns of the other shapes, as one picture of
    /// its floor, walls and columns: never under `ChartColumns3D::Unknown`, always under
    /// `Picture`.
    pub(crate) const fn draws_columns_3d(self) -> bool {
        match self.columns_3d {
            ChartColumns3D::Unknown => false,
            // quirk: ChartColumns3D::Picture (src/quirks.rs)
            ChartColumns3D::Picture => true,
        }
    }

    /// Whether the target draws the text of a chart's own title, with the size, bold and face
    /// that its first run, its rich text's paragraph default, its own text properties or the
    /// chart's text write, and a bold title of 10 pt where none writes them: never under
    /// `ChartTitleText::Unknown`, always under `Drawn`.
    pub(crate) const fn draws_title_text(self) -> bool {
        match self.title_text {
            ChartTitleText::Unknown => false,
            // quirk: ChartTitleText::Drawn (src/quirks.rs)
            ChartTitleText::Drawn => true,
        }
    }

    /// The default size of a chart's own title that writes none when the chart space's text writes
    /// no size either: [`CHART_STYLED_TITLE_SIZE`] (18 pt) when the chart names
    /// its style in Word's form (`styled`, `<c14:style>`) or when Word 2007 or earlier saved the
    /// document (`SavingApplication::EarlyWord`), else `fallback`.
    pub(crate) const fn default_title_size(self, styled: bool, fallback: Length) -> Length {
        if styled || matches!(self.saving_application, SavingApplication::EarlyWord) {
            CHART_STYLED_TITLE_SIZE
        } else {
            fallback
        }
    }

    /// The text of a chart's own title that has no text of its own, in a chart whose series are
    /// as `series` says and whose first series caches the name `name`: none under
    /// `ChartTitlePlaceholder::Unknown`; under `English` the name in a chart of one named
    /// series, none when that series caches no name, and else [`ENGLISH_CHART_TITLE`].
    pub(crate) fn title_placeholder(
        self,
        series: AutomaticTitle,
        name: Option<&str>,
    ) -> Option<String> {
        match self.title_placeholder {
            ChartTitlePlaceholder::Unknown => None,
            // quirk: ChartTitlePlaceholder::English (src/quirks.rs)
            ChartTitlePlaceholder::English if series.series == 1 && series.named => {
                name.map(str::to_owned)
            }
            ChartTitlePlaceholder::English => Some(ENGLISH_CHART_TITLE.to_owned()),
        }
    }

    /// Whether the target draws the style look of chart style 2 for the elements without
    /// properties of a chart that names no chart style or style 2: never under
    /// `ChartStyleLook::Unknown`, always under `StyleTwo`.
    pub(crate) const fn draws_style_look(self) -> bool {
        match self.style_look {
            ChartStyleLook::Unknown => false,
            // quirk: ChartStyleLook::StyleTwo (src/quirks.rs)
            ChartStyleLook::StyleTwo => true,
        }
    }

    /// Whether the target is known to show no automatic title in a chart as `title` says, a
    /// chart that has no title of its own and does not delete its automatic title: never under
    /// `ChartAutomaticTitle::Unknown`, and under `OnlySeriesName` unless the chart has one
    /// named series and writes `c:autoTitleDeleted`.
    pub(crate) fn hides_automatic_title(self, title: AutomaticTitle) -> bool {
        match self.automatic_title {
            ChartAutomaticTitle::Unknown => false,
            // quirk: ChartAutomaticTitle::OnlySeriesName (src/quirks.rs)
            ChartAutomaticTitle::OnlySeriesName => {
                title.series > 1 || !title.named || !title.marked
            }
        }
    }

    /// The rule that places the plot area of `chart` on the target, or why the target does not
    /// draw it: the rule of Word's default chart under `ChartPlotArea::DefaultChart`
    /// ([`Columns::default_chart_rule`]), and that of the labels' font lines under `FontLines`
    /// ([`Columns::font_lines_rule`]).
    pub(crate) fn rule(self, chart: &Columns) -> Result<PlotRule, ChartReason> {
        match self.area {
            // quirk: ChartPlotArea::DefaultChart (src/quirks.rs)
            ChartPlotArea::DefaultChart => chart.default_chart_rule(),
            // quirk: ChartPlotArea::FontLines (src/quirks.rs)
            ChartPlotArea::FontLines => chart.font_lines_rule(),
        }
    }
}

/// How the reader reads a paragraph's list level on a target, made from its resolved quirks.
/// Without a target, as for a reader of a part outside a document, the value is the level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ListLevels {
    reading: ListLevelReading,
}

impl Default for ListLevels {
    fn default() -> Self {
        Self {
            reading: ListLevelReading::AsWritten,
        }
    }
}

impl ListLevels {
    /// The list levels of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            reading: quirks.list_level_reading,
        }
    }

    /// The list levels of a target whose quirk `ListLevelReading` is `reading`, as the tests
    /// choose it.
    #[cfg(test)]
    pub(crate) const fn with_reading(reading: ListLevelReading) -> Self {
        Self { reading }
    }

    /// The list level of the value of `node`'s `w:val`, read through `reader`: missing when the
    /// value does not read. Under `ListLevelReading::AsWritten`, a negative value is missing;
    /// under `ByOctet`, the value's octet reads through Word's table ([`octet_level`]).
    pub(crate) fn read(self, reader: &mut PartReader, node: NodeId) -> Option<ListLevel> {
        match self.reading {
            ListLevelReading::AsWritten => reader
                .number(node, "val", crate::numbers::NOT_NEGATIVE)
                .map(ListLevel::At),
            // quirk: ListLevelReading::ByOctet (src/quirks.rs)
            ListLevelReading::ByOctet => reader
                .number::<i64>(node, "val", crate::numbers::ANY)
                .map(octet_level),
        }
    }
}

/// The list level that a value names when its octet, the value modulo 256, reads through
/// Word's table: an octet below the count of levels names that level, the octets of
/// `UNNUMBERED_LEVEL_OCTETS` none, `FIRST_LEVEL_OCTET` the first level, and every other octet
/// the deepest level.
fn octet_level(value: i64) -> ListLevel {
    let [octet, ..] = value.to_le_bytes();
    let [first_unnumbered, last_unnumbered] = UNNUMBERED_LEVEL_OCTETS;
    match usize::from(octet) {
        index if index < LIST_LEVELS => ListLevel::At(index),
        _ if (first_unnumbered..=last_unnumbered).contains(&octet) => ListLevel::Unnumbered,
        _ if octet == FIRST_LEVEL_OCTET => ListLevel::FIRST,
        _ => ListLevel::At(LIST_LEVELS - 1),
    }
}

/// The steps of a whole in which an inline VML picture scales a size to its CSS size:
/// `VML_PICTURE_SCALE_STEPS`.
fn scale_steps() -> Option<NonZeroU16> {
    u16::try_from(VML_PICTURE_SCALE_STEPS)
        .ok()
        .and_then(NonZeroU16::new)
}

/// How the reader reads the line style of a border side on a target, made from its resolved
/// quirks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BorderStyles {
    large_gaps: LargeGapBorders,
    art: ArtPageBorders,
}

impl BorderStyles {
    /// The border styles of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            large_gaps: quirks.large_gap_borders,
            art: quirks.art_page_borders,
        }
    }

    /// The border styles of a target whose quirk `LargeGapBorders` is `large_gaps`, as the
    /// tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_large_gaps(large_gaps: LargeGapBorders) -> Self {
        Self {
            large_gaps,
            art: ArtPageBorders::NotDrawn,
        }
    }

    /// Whether the target draws a page border's side of an art style, such as `apples`, with its
    /// pictures (`ArtPageBorders::Pictures`), so that the reader keeps the side's style, size,
    /// space and color; under `NotDrawn` the side has no line, with a warning that its style is
    /// not supported.
    pub(crate) const fn draws_art(self) -> bool {
        match self.art {
            // quirk: ArtPageBorders::NotDrawn (src/quirks.rs)
            ArtPageBorders::NotDrawn => false,
            // quirk: ArtPageBorders::Pictures (src/quirks.rs)
            ArtPageBorders::Pictures => true,
        }
    }

    /// The line style as which the target draws a border side of the style `style`: a large
    /// gap style, such as `thinThickLargeGap`, as its lines and gaps under
    /// `LargeGapBorders::Parts` and as one line, a `single` line, under `OneLine`; every other
    /// style as it is.
    pub(crate) const fn drawn(self, style: LineStyle) -> LineStyle {
        match (self.large_gaps, style) {
            // quirk: LargeGapBorders::OneLine (src/quirks.rs)
            (
                LargeGapBorders::OneLine,
                LineStyle::ThinThick(Gap::Large)
                | LineStyle::ThickThin(Gap::Large)
                | LineStyle::ThinThickThin(Gap::Large),
            ) => LineStyle::Single,
            _ => style,
        }
    }
}

/// How the reader reads a run's font size on a target, made from its resolved quirks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FontSizes {
    zero: ZeroFontSize,
}

impl FontSizes {
    /// The sizes of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            zero: quirks.zero_font_size,
        }
    }

    /// The sizes of a target whose quirk `ZeroFontSize` is `zero`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_zero(zero: ZeroFontSize) -> Self {
        Self { zero }
    }

    /// The size in half points of a run whose size reads as `half_points`: the smallest size
    /// for a size of 0 where the target lays it out at that size, and the size as read
    /// otherwise.
    pub(crate) const fn size(self, half_points: i64) -> i64 {
        match self.zero {
            ZeroFontSize::DefaultSize => half_points,
            // quirk: ZeroFontSize::SmallestSize (src/quirks.rs)
            ZeroFontSize::SmallestSize => {
                if half_points == 0 {
                    crate::params::SMALLEST_FONT_SIZE
                } else {
                    half_points
                }
            }
        }
    }
}

/// How the reader reads a shading (`w:shd`) that can replace the fill that its element would
/// inherit, on a target, made from its resolved quirks: the shading of a paragraph's, a run's or
/// a table cell's own, of a style and of a table style's region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OwnShadings {
    without_fill: ShadingOverride,
}

impl OwnShadings {
    /// The shadings of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            without_fill: quirks.shading_override,
        }
    }

    /// The shadings of a target whose quirk `ShadingOverride` is `without_fill`, as the tests
    /// choose it.
    #[cfg(test)]
    pub(crate) const fn with(without_fill: ShadingOverride) -> Self {
        Self { without_fill }
    }

    /// What a shading whose pattern is not `nil` and that gives no fill of its own reads as,
    /// where its foreground is a color of its own when `own_color` holds: nothing, so that the
    /// inherited fill stays (`ShadingOverride::FillOnly`); else an automatic fill, which draws
    /// none, or white under a color of its own (`ShadingOverride::AnyShading`).
    pub(crate) const fn without_fill(self, own_color: bool) -> Option<Color> {
        match self.without_fill {
            ShadingOverride::FillOnly => None,
            // quirk: ShadingOverride::AnyShading (src/quirks.rs)
            ShadingOverride::AnyShading => Some(if own_color {
                Color::Rgb(WHITE)
            } else {
                Color::Auto
            }),
        }
    }
}

/// How the reader reads the elements that a run's text element (`w:t`) holds, on a target, made
/// from its resolved quirks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TextChildren {
    elements: ElementsInText,
    paragraphs: ParagraphsInText,
}

/// What an element that a run's text element holds gives the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextChild {
    /// The text of the element and its descendants, as part of the text element's text.
    Text,
    /// The run content that the element names, in its place between the pieces of the text
    /// element's text, as the run reads it when the element is the run's own child.
    RunContent,
    /// Nothing.
    LeftOut,
    /// The end of a paragraph in its place, with the content before it, whose properties are the
    /// element's paragraph properties applied over the outer paragraph's.
    Paragraph,
}

impl TextChildren {
    /// The reading of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            elements: quirks.elements_in_text,
            paragraphs: quirks.paragraphs_in_text,
        }
    }

    /// The reading of a target whose quirks `ElementsInText` and `ParagraphsInText` are
    /// `elements` and `paragraphs`, as the tests choose them.
    #[cfg(test)]
    pub(crate) const fn with(elements: ElementsInText, paragraphs: ParagraphsInText) -> Self {
        Self {
            elements,
            paragraphs,
        }
    }

    /// What an element of the main namespace with the local name `local` (`main`), or of
    /// another namespace, gives the run when a text element holds it.
    pub(crate) fn child(self, local: &str, main: bool) -> TextChild {
        if main && local == "p" {
            return match self.paragraphs {
                ParagraphsInText::InText => TextChild::Text,
                // quirk: ParagraphsInText::EndsParagraph (src/quirks.rs)
                ParagraphsInText::EndsParagraph => TextChild::Paragraph,
            };
        }
        match self.elements {
            ElementsInText::Descendants => TextChild::Text,
            // quirk: ElementsInText::RunContent (src/quirks.rs)
            ElementsInText::RunContent => match (main, local) {
                (true, "t") => TextChild::Text,
                (true, "tab") => TextChild::LeftOut,
                _ => TextChild::RunContent,
            },
        }
    }
}

/// How the reader sizes an inline VML shape, and whether it reads a VML text path, on a target,
/// made from its resolved quirks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct VmlSizes {
    picture: VmlPictureRoom,
    preview: VmlPreviewRoom,
    text_path: VmlTextPath,
}

/// What holds an inline VML picture, for its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VmlHolder {
    /// A `w:pict`, or a `w:object` without an `o:OLEObject`.
    Picture,
    /// A `w:object` with an `o:OLEObject`: the picture is the preview of an embedded object,
    /// with the object's original size (`w:dxaOrig`, `w:dyaOrig`), across and down, when it
    /// gives both.
    EmbeddedObject {
        /// The object's original size, across and down.
        original: Option<(Length, Length)>,
    },
}

/// The kind of an inline VML shape without a picture, for its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineVmlKind {
    /// A horizontal rule (`o:hr`).
    HorizontalRule,
    /// Another shape with a line, with or without an anchor lock (`w10:anchorlock`).
    Outlined,
    /// A shape without a line that is no horizontal rule, with or without an anchor lock or a
    /// text box.
    Plain,
}

/// The size at which an inline VML shape is drawn and the room that it takes on its line, each
/// as its width and its height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InlineVml {
    /// The size at which the shape is drawn, from the room's top left corner.
    pub(crate) drawn: (Length, Length),
    /// The room that the shape takes on its line: its width across and its height above the
    /// baseline.
    pub(crate) room: (Length, Length),
}

impl VmlSizes {
    /// The sizes of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            picture: quirks.vml_picture_room,
            preview: quirks.vml_preview_room,
            text_path: quirks.vml_text_path,
        }
    }

    /// The sizes of a target whose quirk `VmlPictureRoom` is `picture`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_picture(picture: VmlPictureRoom) -> Self {
        Self {
            picture,
            preview: VmlPreviewRoom::AsWritten,
            text_path: VmlTextPath::ShapeLook,
        }
    }

    /// The sizes of a target whose quirk `VmlPreviewRoom` is `preview`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_preview(preview: VmlPreviewRoom) -> Self {
        Self {
            picture: VmlPictureRoom::AsWritten,
            preview,
            text_path: VmlTextPath::ShapeLook,
        }
    }

    /// The sizes of a target whose quirk `VmlTextPath` is `text_path`, as the tests choose it.
    #[cfg(test)]
    pub(crate) const fn with_text_path(text_path: VmlTextPath) -> Self {
        Self {
            picture: VmlPictureRoom::AsWritten,
            preview: VmlPreviewRoom::AsWritten,
            text_path,
        }
    }

    /// The steps of a whole in which an inline VML picture that `holder` holds scales its
    /// image's natural size to its CSS size once the reader attaches the image, or `None` when
    /// it keeps its CSS size (the quirk `VmlPictureRoom`). Under `NaturalScale`, a picture takes
    /// the scale in whole steps of `VML_PICTURE_SCALE_STEPS`; the preview of an embedded object
    /// keeps its CSS size under each variant.
    pub(crate) fn picture_scale(self, holder: VmlHolder) -> Option<NonZeroU16> {
        match (self.picture, holder) {
            (VmlPictureRoom::NaturalScale, VmlHolder::Picture) => scale_steps(),
            (VmlPictureRoom::AsWritten, _) | (_, VmlHolder::EmbeddedObject { .. }) => None,
        }
    }

    /// Whether a floating shape of the type 136 draws the line of its `v:textpath` in place of
    /// its look (the quirk `VmlTextPath`): under `InkAligned` it does, and the layout aligns
    /// the box that holds its turned letters on whole pixels; under `ShapeLook` the reader
    /// reads no text path.
    pub(crate) fn reads_text_paths(self) -> bool {
        match self.text_path {
            VmlTextPath::InkAligned => true,
            VmlTextPath::ShapeLook => false,
        }
    }

    /// The steps of a whole in which the preview of an embedded object scales its object's
    /// original size to its CSS size, or `None` when it keeps its CSS size (the quirk
    /// `VmlPreviewRoom`). Under `OriginalScale`, a preview takes the scale in whole steps of
    /// `VML_PICTURE_SCALE_STEPS`.
    pub(crate) fn preview_scale(self) -> Option<NonZeroU16> {
        match self.preview {
            VmlPreviewRoom::OriginalScale => scale_steps(),
            VmlPreviewRoom::AsWritten => None,
        }
    }

    /// The drawn size and the room of an inline VML shape of the kind `kind` without a picture
    /// whose CSS style gives `width` and `height`. Under `InlineVmlSize::PixelRoom`, a plain
    /// shape is drawn at each size in the nearest twip, a half up, and takes as its room the
    /// larger of that and the size in the nearest whole pixel of `VML_ROOM_PIXELS_PER_INCH`, a
    /// half up. Other inline VML kinds keep their declared CSS size.
    pub(crate) fn inline((width, height): (Length, Length), kind: InlineVmlKind) -> InlineVml {
        let as_written = InlineVml {
            drawn: (width, height),
            room: (width, height),
        };
        if kind != InlineVmlKind::Plain {
            return as_written;
        }
        // quirk: InlineVmlSize::PixelRoom (src/quirks.rs)
        let nearest = |value: Length, step: i64| value.div_round(step) * step;
        let pixel = Length::UNITS_PER_INCH / VML_ROOM_PIXELS_PER_INCH;
        let drawn = |value: Length| nearest(value, Length::UNITS_PER_TWIP);
        let room = |value: Length| drawn(value).max(nearest(value, pixel));
        InlineVml {
            drawn: (drawn(width), drawn(height)),
            room: (room(width), room(height)),
        }
    }
}

/// Where the reader places the limits of an n-ary operator (`m:nary`) on a target, made from its
/// resolved quirks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NaryLimits {
    defaults: NaryLimitDefaults,
    hidden: HiddenLimits,
}

impl NaryLimits {
    /// The settings of a target under the resolved quirks `quirks`.
    pub(crate) const fn of(quirks: &Quirks) -> Self {
        Self {
            defaults: quirks.nary_limit_defaults,
            hidden: quirks.hidden_limits,
        }
    }

    /// The settings of a target whose quirks `NaryLimitDefaults` and `HiddenLimits` are
    /// `defaults` and `hidden`, as the tests choose them.
    #[cfg(test)]
    pub(crate) const fn with(defaults: NaryLimitDefaults, hidden: HiddenLimits) -> Self {
        Self { defaults, hidden }
    }

    /// Where the limits of an operator in a display stand: at the operator's own place `own`
    /// (`m:limLoc`) when it has one, else at the default of its kind, an integral's (`integral`)
    /// or every other operator's. The defaults are fixed, or those that the document gives
    /// (`document`, from `m:intLim` and `m:naryLim`).
    pub(crate) const fn place(
        self,
        own: Option<LimitPlace>,
        integral: bool,
        document: LimitDefaults,
    ) -> LimitPlace {
        if let Some(own) = own {
            return own;
        }
        let defaults = match self.defaults {
            NaryLimitDefaults::Fixed => LimitDefaults::UNSET,
            // quirk: NaryLimitDefaults::Settings (src/quirks.rs)
            NaryLimitDefaults::Settings => document,
        };
        if integral {
            defaults.integrals
        } else {
            defaults.others
        }
    }

    /// The part of the operator that takes the content of its hidden lower limit and of its
    /// hidden upper limit (`m:subHide`, `m:supHide`), with `hidden` the limits that the operator
    /// hides (lower, upper) and `upper` whether it has an upper limit (`m:sup`). `None` for a
    /// limit that is shown, and for one whose content the target leaves out, so that it takes no
    /// room and draws nothing. Else the content goes to the next part of the operator that is
    /// shown, in the order lower limit, upper limit, element: a limit that is not hidden counts
    /// as shown also when it is empty, and the element always counts as shown.
    pub(crate) const fn hidden_content(
        self,
        (lower_hidden, upper_hidden): (bool, bool),
        upper: bool,
    ) -> (Option<NaryPart>, Option<NaryPart>) {
        match self.hidden {
            HiddenLimits::Dropped => (None, None),
            // quirk: HiddenLimits::NextPart (src/quirks.rs)
            HiddenLimits::NextPart => {
                let lower = if !lower_hidden {
                    None
                } else if upper && !upper_hidden {
                    Some(NaryPart::UpperLimit)
                } else {
                    Some(NaryPart::Element)
                };
                let upper = if upper_hidden {
                    Some(NaryPart::Element)
                } else {
                    None
                };
                (lower, upper)
            }
        }
    }
}

/// A part of an n-ary operator that takes the content of a hidden limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NaryPart {
    /// The upper limit (`m:sup`).
    UpperLimit,
    /// The element (`m:e`).
    Element,
}

/// The drawn size of a picture whose frame (`wp:extent`) is `frame` and whose shape's drawn
/// extent (`pic:spPr/a:xfrm/a:ext`) is `drawn`, fitted inside `frame` cut to whole twips.
pub(crate) fn fitted_picture_size(
    frame: (Length, Length),
    drawn: Option<(Length, Length)>,
) -> (Length, Length) {
    // quirk: PictureAspect::DrawnExtent (src/quirks.rs)
    drawn.map_or_else(
        || crate::picture::fit_to_twips(frame.0, frame.1),
        |drawn| crate::picture::fit_aspect_to_twips(frame, drawn),
    )
}

/// How a picture whose shape is mirrored across and down (`flips`) and then rotated
/// clockwise by `rotation`, in 60,000ths of a degree, stands about the centre of its frame:
/// upright, turned, or rotated by an angle that has no turn in range.
pub(crate) fn turned_shape(rotation: i64, flips: [bool; 2]) -> Shape {
    if let Some(quarters) = quarter_turns(rotation) {
        return crate::picture::turn(quarters, flips).map_or(Shape::Upright, Shape::Turned);
    }
    // quirk: PictureTurns::SwappedBox (src/quirks.rs)
    crate::picture::any_turn(rotation, flips).map_or(Shape::OtherAngle, Shape::Turned)
}

/// The box, across and down, of a picture whose frame is `size` and whose shape is rotated
/// by `rotation`: the frame, or, on a target that turns the box with the picture
/// (`PictureTurns::SwappedBox`), the frame with its width and height swapped where the
/// nearest whole quarter turn of the rotation, a half to the next one, is odd.
pub(crate) const fn turned_box(
    (width, height): (Length, Length),
    rotation: i64,
) -> (Length, Length) {
    // quirk: PictureTurns::SwappedBox (src/quirks.rs)
    let nearest = (rotation.rem_euclid(FULL_TURN) + QUARTER_TURN / 2) / QUARTER_TURN;
    if nearest % 2 == 1 {
        (height, width)
    } else {
        (width, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_the_content_of_a_hidden_limit_to_the_next_part_that_is_shown() {
        let next = NaryLimits::with(NaryLimitDefaults::Fixed, HiddenLimits::NextPart);
        let (upper, element) = (Some(NaryPart::UpperLimit), Some(NaryPart::Element));
        assert_eq!(next.hidden_content((false, false), true), (None, None));
        assert_eq!(next.hidden_content((true, false), true), (upper, None));
        // Without an upper limit, or with a hidden one, the lower limit's content goes on to
        // the element.
        assert_eq!(next.hidden_content((true, false), false), (element, None));
        assert_eq!(next.hidden_content((true, true), true), (element, element));
        assert_eq!(next.hidden_content((false, true), true), (None, element));
        let dropped = NaryLimits::with(NaryLimitDefaults::Fixed, HiddenLimits::Dropped);
        assert_eq!(dropped.hidden_content((true, true), true), (None, None));
    }

    /// A length of `milli` thousandths of a point.
    fn points(milli: i64) -> Length {
        Length::from_units(milli * Length::UNITS_PER_POINT / 1_000)
    }

    #[test]
    fn rooms_an_inline_vml_shape_in_the_nearest_pixel_when_that_is_larger() {
        // (CSS size, drawn, room), as Word for Windows drew the designs' rectangles.
        for (size, drawn, room) in [
            (20_000, 20_000, 20_250),
            (20_270, 20_250, 20_250),
            (20_300, 20_300, 20_300),
            (20_330, 20_350, 20_350),
            (20_360, 20_350, 20_350),
            (20_390, 20_400, 20_400),
            (20_600, 20_600, 20_600),
            (20_625, 20_650, 21_000),
            (20_650, 20_650, 21_000),
            (80_125, 80_150, 80_250),
            (80_650, 80_650, 81_000),
        ] {
            let sized = VmlSizes::inline((points(size), points(size)), InlineVmlKind::Plain);
            assert_eq!(sized.drawn, (points(drawn), points(drawn)), "{size}");
            assert_eq!(sized.room, (points(room), points(room)), "{size}");
        }
    }

    #[test]
    fn keeps_the_size_of_the_other_kinds() {
        let size = (points(20_625), points(20_270));
        let kept = InlineVml {
            drawn: size,
            room: size,
        };
        for kind in [InlineVmlKind::HorizontalRule, InlineVmlKind::Outlined] {
            assert_eq!(VmlSizes::inline(size, kind), kept);
        }
    }

    #[test]
    fn swapped_box_swaps_from_45_to_below_135_degrees() {
        const DEGREE: i64 = 60_000;
        let frame = (points(108_000), points(54_000));
        let swapped = (frame.1, frame.0);
        for (rotation, expected) in [
            (0, frame),
            (45 * DEGREE - 1, frame),
            (45 * DEGREE, swapped),
            (90 * DEGREE, swapped),
            (135 * DEGREE - 1, swapped),
            (135 * DEGREE, frame),
            (225 * DEGREE, swapped),
            (315 * DEGREE, frame),
            (-90 * DEGREE, swapped),
        ] {
            assert_eq!(turned_box(frame, rotation), expected, "{rotation}");
        }
    }

    #[test]
    fn turns_a_picture_by_any_angle() {
        const DEGREE: i64 = 60_000;
        assert!(matches!(turned_shape(0, [false; 2]), Shape::Upright));
        assert!(matches!(
            turned_shape(90 * DEGREE, [false; 2]),
            Shape::Turned(_)
        ));
        let Shape::Turned(turn) = turned_shape(30 * DEGREE, [true, false]) else {
            panic!("a picture turned by 30 degrees stays upright or is left out");
        };
        // Mirrored across, then turned clockwise by 30 degrees: the millionths next to the
        // cosine 0.866025 and the sine 0.5 whose length lies nearest one.
        assert_eq!(
            (turn.xx, turn.yx, turn.xy, turn.yy),
            (-866_026, -499_999, -499_999, 866_026)
        );
    }
}
