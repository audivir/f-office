//! Script glyphs from the `ssty` feature (script style) of the `GSUB` table: the glyphs that a
//! math font draws in place of a glyph in a script and in a script of a script; flattened
//! accents from its `flac` feature, the glyphs that it draws for an accent over a tall base; and
//! vertical alternates from its `vert` feature, the glyphs that it draws in a vertical line.

use std::collections::{BTreeMap, HashMap};

use skrifa::raw::tables::gsub::{
    AlternateSubst, AlternateSubstFormat1, ExtensionSubtable, Gsub, SingleSubst, SubstitutionLookup,
};
use skrifa::raw::types::{BigEndian, Tag};
use skrifa::raw::{ReadError, TableProvider};

use crate::ligature::{DEFAULT, LATIN, feature_lookups, lookups_of};
use crate::{FontDb, FontId};

const MATH: Tag = Tag::new(b"math");
const SSTY: Tag = Tag::new(b"ssty");
const FLAC: Tag = Tag::new(b"flac");
const DTLS: Tag = Tag::new(b"dtls");
const VERT: Tag = Tag::new(b"vert");
const LOCL: Tag = Tag::new(b"locl");
const ARAB: Tag = Tag::new(b"arab");
const FARSI: Tag = Tag::new(b"FAR ");
const PNUM: Tag = Tag::new(b"pnum");
const TNUM: Tag = Tag::new(b"tnum");
const LNUM: Tag = Tag::new(b"lnum");
const ONUM: Tag = Tag::new(b"onum");

const MASK_PNUM: u8 = 1 << 0;
const MASK_TNUM: u8 = 1 << 1;
const MASK_LNUM: u8 = 1 << 2;
const MASK_ONUM: u8 = 1 << 3;

/// OpenType figure spacing feature (`w14:numSpacing`, [MS-DOCX] 2.4.18).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NumberSpacing {
    /// Use the font's default figure spacing (neither `pnum` nor `tnum`).
    #[default]
    Default,
    /// Proportional figures (`pnum`).
    Proportional,
    /// Tabular figures (`tnum`).
    Tabular,
}

/// OpenType figure form feature (`w14:numForm`, [MS-DOCX] 2.4.19).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NumberForm {
    /// Use the font's default figure form (neither `lnum` nor `onum`).
    #[default]
    Default,
    /// Lining figures (`lnum`).
    Lining,
    /// Old-style figures (`onum`).
    OldStyle,
}

/// The `GSUB` single-substitution lookups for `pnum`, `tnum`, `lnum`, and `onum` in lookup order,
/// each tagged with the bitmask of features that invoke it.
#[derive(Debug, Default)]
pub(crate) struct FigureGlyphs(Vec<(u8, Lookup)>);

impl FigureGlyphs {
    /// Reads the figure-form single-substitution lookups of the default language of the Latin
    /// script, or of the default script when the font has no Latin script, in lookup order.
    pub(crate) fn read(gsub: Result<Gsub<'_>, ReadError>) -> Self {
        gsub.and_then(|gsub| figure_lookups(&gsub))
            .unwrap_or_default()
    }

    /// Applies the active figure features (`spacing`, `form`) in `GSUB` lookup order; returns
    /// `None` when no lookup changes `glyph`.
    fn apply(&self, glyph: u32, spacing: NumberSpacing, form: NumberForm) -> Option<u32> {
        let mask = match spacing {
            NumberSpacing::Default => 0,
            NumberSpacing::Proportional => MASK_PNUM,
            NumberSpacing::Tabular => MASK_TNUM,
        } | match form {
            NumberForm::Default => 0,
            NumberForm::Lining => MASK_LNUM,
            NumberForm::OldStyle => MASK_ONUM,
        };
        if mask == 0 {
            return None;
        }
        let mut current = glyph;
        for (bits, lookup) in &self.0 {
            if (bits & mask) != 0
                && let Some(Substitute::Single(substitute)) = lookup.get(&current)
            {
                current = *substitute;
            }
        }
        (current != glyph).then_some(current)
    }
}

fn figure_lookups(gsub: &Gsub<'_>) -> Result<FigureGlyphs, ReadError> {
    let scripts = gsub.script_list()?;
    let features = gsub.feature_list()?;
    let mut by_index: BTreeMap<u16, u8> = BTreeMap::new();
    for (tag, bit) in [
        (PNUM, MASK_PNUM),
        (TNUM, MASK_TNUM),
        (LNUM, MASK_LNUM),
        (ONUM, MASK_ONUM),
    ] {
        for index in feature_lookups(&scripts, &features, tag, &[LATIN, DEFAULT])? {
            *by_index.entry(index).or_insert(0) |= bit;
        }
    }
    let list = gsub.lookup_list()?;
    let mut lookups = Vec::new();
    for (index, bits) in by_index {
        let mut map = Lookup::new();
        read_lookup(&list.lookups().get(usize::from(index))?, &mut map)?;
        if !map.is_empty() {
            lookups.push((bits, map));
        }
    }
    Ok(FigureGlyphs(lookups))
}

/// One lookup of the `ssty` feature: each glyph that it covers maps to the glyphs that it can
/// take, the alternates of an alternate substitution in the font's order, or the one glyph of a
/// single substitution.
type Lookup = HashMap<u32, Substitute>;

#[derive(Debug)]
enum Substitute {
    /// A single substitution, the same glyph at every level.
    Single(u32),
    /// An alternate substitution: the alternate at the index of the level, from 1.
    Alternates(Vec<u32>),
}

/// The level of a part of an equation that takes the font's script glyphs: a script, or a
/// script of a script. The `ssty` feature takes the value 1 for a script and 2 for a script of
/// a script, which is the index of the alternate, from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScriptLevel {
    /// A script, in script style.
    Script,
    /// A script of a script, in script-script style.
    ScriptOfScript,
}

impl ScriptLevel {
    /// The index of the alternate that an alternate substitution takes, from 0.
    fn alternate(self) -> usize {
        match self {
            Self::Script => 0,
            Self::ScriptOfScript => 1,
        }
    }
}

/// The lookups of the `ssty` feature, or of the `flac`, `dtls` or `vert` feature, in lookup
/// order.
#[derive(Debug, Default)]
pub(crate) struct ScriptGlyphs(Vec<Lookup>);

impl ScriptGlyphs {
    /// Reads the single and alternate lookups of the `ssty` feature of the default language of
    /// the math script, or of the default script when the font has no math script, inside
    /// extension lookups too. A font without a `GSUB` table or with a malformed one has none.
    pub(crate) fn read(gsub: Result<Gsub<'_>, ReadError>) -> Self {
        gsub.and_then(|gsub| feature(&gsub, SSTY))
            .unwrap_or_default()
    }

    /// Reads the lookups of the feature `tag`, such as `flac`, as [`Self::read`] reads those of
    /// `ssty`.
    fn read_feature(gsub: Result<Gsub<'_>, ReadError>, tag: Tag) -> Self {
        gsub.and_then(|gsub| feature(&gsub, tag))
            .unwrap_or_default()
    }

    /// Reads the lookups of every record of the feature `tag` in the feature list, whichever
    /// script and language take it, as [`Self::read`] reads those of `ssty`.
    fn read_every_record(gsub: Result<Gsub<'_>, ReadError>, tag: Tag) -> Self {
        gsub.and_then(|gsub| every_record(&gsub, tag))
            .unwrap_or_default()
    }

    /// The glyph in place of `glyph` at `level`, after each lookup in turn, as `GSUB` applies
    /// them; `None` when no lookup changes it. An alternate substitution takes the alternate of
    /// the level, and changes nothing when it has fewer.
    fn apply(&self, glyph: u32, level: ScriptLevel) -> Option<u32> {
        let index = level.alternate();
        let mut current = glyph;
        for lookup in &self.0 {
            current = match lookup.get(&current) {
                Some(Substitute::Single(substitute)) => *substitute,
                Some(Substitute::Alternates(alternates)) => {
                    alternates.get(index).copied().unwrap_or(current)
                }
                None => current,
            };
        }
        (current != glyph).then_some(current)
    }
}

fn feature(gsub: &Gsub<'_>, tag: Tag) -> Result<ScriptGlyphs, ReadError> {
    let indices = feature_lookups(
        &gsub.script_list()?,
        &gsub.feature_list()?,
        tag,
        &[MATH, DEFAULT],
    )?;
    lookups_at(gsub, indices)
}

/// The lookups of the feature `locl` in the Persian language of the Arabic script, none in a font
/// without that language.
fn persian(gsub: &Gsub<'_>) -> Result<ScriptGlyphs, ReadError> {
    let scripts = gsub.script_list()?;
    let mut records = scripts.script_records().iter();
    let Some(record) = records.find(|record| record.script_tag() == ARAB) else {
        return Ok(ScriptGlyphs::default());
    };
    let script = record.script(scripts.offset_data())?;
    let mut languages = script.lang_sys_records().iter();
    let Some(language) = languages.find(|record| record.lang_sys_tag() == FARSI) else {
        return Ok(ScriptGlyphs::default());
    };
    let language = language.lang_sys(script.offset_data())?;
    let indices = lookups_of(&language, &gsub.feature_list()?, LOCL)?;
    lookups_at(gsub, indices)
}

fn every_record(gsub: &Gsub<'_>, tag: Tag) -> Result<ScriptGlyphs, ReadError> {
    let features = gsub.feature_list()?;
    let mut indices: Vec<u16> = Vec::new();
    for record in features.feature_records() {
        if record.feature_tag() == tag {
            let feature = record.feature(features.offset_data())?;
            indices.extend(feature.lookup_list_indices().iter().map(BigEndian::get));
        }
    }
    indices.sort_unstable();
    indices.dedup();
    lookups_at(gsub, indices)
}

/// The single and alternate lookups at `indices` of the lookup list, in that order.
fn lookups_at(gsub: &Gsub<'_>, indices: Vec<u16>) -> Result<ScriptGlyphs, ReadError> {
    let list = gsub.lookup_list()?;
    let mut lookups = Vec::new();
    for index in indices {
        let mut map = Lookup::new();
        read_lookup(&list.lookups().get(usize::from(index))?, &mut map)?;
        if !map.is_empty() {
            lookups.push(map);
        }
    }
    Ok(ScriptGlyphs(lookups))
}

/// Adds the substitutions of each single and alternate subtable of a lookup with 16-bit glyph
/// IDs, inside extension subtables too, after those of its earlier subtables, because the
/// subtables of a lookup are tried in order until one applies. Other lookup types add none.
fn read_lookup(lookup: &SubstitutionLookup<'_>, map: &mut Lookup) -> Result<(), ReadError> {
    match lookup {
        SubstitutionLookup::Single(lookup) => {
            for subtable in lookup.subtables().iter() {
                read_single(&subtable?, map)?;
            }
        }
        SubstitutionLookup::Alternate(lookup) => {
            for subtable in lookup.subtables().iter() {
                read_alternates(&subtable?, map)?;
            }
        }
        SubstitutionLookup::Extension(lookup) => {
            for subtable in lookup.subtables().iter() {
                match subtable? {
                    ExtensionSubtable::Single(extension) => {
                        read_single(&extension.extension()?, map)?;
                    }
                    ExtensionSubtable::Alternate(extension) => {
                        read_alternates(&extension.extension()?, map)?;
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn read_single(table: &SingleSubst<'_>, map: &mut Lookup) -> Result<(), ReadError> {
    match table {
        SingleSubst::Format1(table) => {
            let delta = i64::from(table.delta_glyph_id());
            for glyph in table.coverage()?.iter() {
                let from = glyph.to_u32();
                // The sum is taken modulo 65536, as the specification says.
                let to = (i64::from(from) + delta).rem_euclid(65_536);
                if let Ok(to) = u32::try_from(to) {
                    map.entry(from).or_insert(Substitute::Single(to));
                }
            }
        }
        SingleSubst::Format2(table) => {
            let substitutes = table.substitute_glyph_ids();
            for (glyph, substitute) in table.coverage()?.iter().zip(substitutes) {
                map.entry(glyph.to_u32())
                    .or_insert(Substitute::Single(u32::from(substitute.get().to_u16())));
            }
        }
        // Formats 3 and 4 use 24-bit glyph IDs, which are not implemented here.
        _ => {}
    }
    Ok(())
}

fn read_alternates(table: &AlternateSubst<'_>, map: &mut Lookup) -> Result<(), ReadError> {
    // Format 2 uses 24-bit glyph IDs, which are not implemented here.
    if let AlternateSubst::Format1(table) = table {
        read_alternates_16(table, map)?;
    }
    Ok(())
}

fn read_alternates_16(
    table: &AlternateSubstFormat1<'_>,
    map: &mut Lookup,
) -> Result<(), ReadError> {
    let sets = table.alternate_sets();
    for (index, glyph) in table.coverage()?.iter().enumerate() {
        let alternates = sets
            .get(index)?
            .alternate_glyph_ids()
            .iter()
            .map(|g| u32::from(g.get().to_u16()))
            .collect();
        map.entry(glyph.to_u32())
            .or_insert(Substitute::Alternates(alternates));
    }
    Ok(())
}

impl FontDb {
    /// Returns the script glyph of a glyph: the glyph that the font's `ssty` feature puts in its
    /// place at `level`. The lookups come from the default language of the math script, or of
    /// the default script, and apply in lookup order; an alternate substitution takes the first
    /// alternate for a script and the second for a script of a script.
    ///
    /// Returns `None` for an unknown face, a font without the feature, and a glyph that the
    /// feature does not change.
    #[must_use]
    pub fn script_glyph(&self, id: FontId, glyph: u32, level: ScriptLevel) -> Option<u32> {
        let face = self.face(id)?;
        let font = face.font()?;
        face.script_glyphs
            .get_or_init(|| ScriptGlyphs::read(font.tables().gsub()))
            .apply(glyph, level)
    }

    /// Returns the flattened form of an accent's glyph: the glyph that the font's `flac`
    /// feature puts in its place, over a base taller than the `MATH` table's
    /// `FlattenedAccentBaseHeight`. The lookups come as for [`Self::script_glyph`].
    ///
    /// Returns `None` for an unknown face, a font without the feature, and a glyph that the
    /// feature does not change.
    #[must_use]
    pub fn flattened_accent(&self, id: FontId, glyph: u32) -> Option<u32> {
        let face = self.face(id)?;
        let font = face.font()?;
        face.flattened_accents
            .get_or_init(|| ScriptGlyphs::read_feature(font.tables().gsub(), FLAC))
            .apply(glyph, ScriptLevel::Script)
    }

    /// Returns the dotless form of a letter's glyph: the glyph that the font's `dtls` feature
    /// puts in its place, under an accent. The lookups come as for [`Self::script_glyph`].
    ///
    /// Returns `None` for an unknown face, a font without the feature, and a glyph that the
    /// feature does not change.
    #[must_use]
    pub fn dotless_form(&self, id: FontId, glyph: u32) -> Option<u32> {
        let face = self.face(id)?;
        let font = face.font()?;
        face.dotless_forms
            .get_or_init(|| ScriptGlyphs::read_feature(font.tables().gsub(), DTLS))
            .apply(glyph, ScriptLevel::Script)
    }

    /// Returns the Persian form of a glyph: the glyph that the font's `locl` feature puts in its
    /// place for the Persian language of the Arabic script.
    ///
    /// Returns `None` for an unknown face, a font without the feature, and a glyph that the
    /// feature does not change.
    #[must_use]
    pub fn persian_form(&self, id: FontId, glyph: u32) -> Option<u32> {
        let face = self.face(id)?;
        let font = face.font()?;
        face.persian_forms
            .get_or_init(|| {
                let gsub = font.tables().gsub();
                gsub.and_then(|gsub| persian(&gsub)).unwrap_or_default()
            })
            .apply(glyph, ScriptLevel::Script)
    }

    /// Returns the vertical alternate of a glyph: the glyph that the font's `vert` feature puts
    /// in its place in a vertical line. The lookups come from every record of the feature, of
    /// every script and language, and apply in lookup order.
    ///
    /// Returns `None` for an unknown face, a font without the feature, and a glyph that the
    /// feature does not change.
    #[must_use]
    pub fn vertical_alternate(&self, id: FontId, glyph: u32) -> Option<u32> {
        let face = self.face(id)?;
        let font = face.font()?;
        face.vertical_alternates
            .get_or_init(|| ScriptGlyphs::read_every_record(font.tables().gsub(), VERT))
            .apply(glyph, ScriptLevel::Script)
    }

    /// Returns the figure-form substitute of `glyph` under `spacing` (`pnum`/`tnum`) and `form`
    /// (`lnum`/`onum`), applying all active lookups in `GSUB` lookup order from the default
    /// language of the Latin script (or the default script).
    ///
    /// Returns `None` for an unknown face, when both features are `Default`, or when no active
    /// lookup substitutes `glyph`.
    #[must_use]
    pub fn figure_glyph(
        &self,
        id: FontId,
        glyph: u32,
        spacing: NumberSpacing,
        form: NumberForm,
    ) -> Option<u32> {
        let face = self.face(id)?;
        let font = face.font()?;
        face.figure_glyphs
            .get_or_init(|| FigureGlyphs::read(font.tables().gsub()))
            .apply(glyph, spacing, form)
    }
}

#[cfg(test)]
mod tests;
