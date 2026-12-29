//! Thai text in a face with and without a Thai script in its layout tables.

use write_fonts::FontBuilder;
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::glyf::{GlyfLocaBuilder, Glyph};
use write_fonts::tables::gsub::{Gsub, SubstitutionLookupList};
use write_fonts::tables::head::{Flags, Head};
use write_fonts::tables::hhea::Hhea;
use write_fonts::tables::hmtx::{Hmtx, LongMetric};
use write_fonts::tables::layout::{FeatureList, LangSys, Script, ScriptList, ScriptRecord};
use write_fonts::tables::loca::LocaFormat;
use write_fonts::tables::maxp::Maxp;
use write_fonts::tables::os2::Os2;
use write_fonts::tables::post::Post;
use write_fonts::types::{FWord, GlyphId, Tag};

use super::{ShapeContext, ShapeDirection, ShapeRequest, ShapedScript};
use crate::FontDb;

/// The characters of the test face, glyph 1 first: ko kai, SARA AA, SARA AM, MAI THO and
/// NIKHAHIT.
const CHARACTERS: [char; 5] = ['\u{0E01}', '\u{0E32}', '\u{0E33}', '\u{0E49}', '\u{0E4D}'];

/// The glyphs of the characters of [`CHARACTERS`].
const KO: u32 = 1;
const SARA_AA: u32 = 2;
const SARA_AM: u32 = 3;
const MAI_THO: u32 = 4;
const NIKHAHIT: u32 = 5;

/// A face of the glyphs of [`CHARACTERS`], with no outlines, whose `GSUB` table holds the one
/// script `script`, with no feature and no lookup.
fn face(script: [u8; 4]) -> Vec<u8> {
    let count = u16::try_from(CHARACTERS.len() + 1).unwrap();
    let mut outlines = GlyfLocaBuilder::new();
    for _ in 0..count {
        outlines.add_glyph(&Glyph::Empty).unwrap();
    }
    let (glyf, loca, format) = outlines.build();
    let metric = LongMetric {
        advance: 500,
        side_bearing: 0,
    };
    let mappings = (1..)
        .zip(CHARACTERS)
        .map(|(glyph, ch)| (ch, GlyphId::new(glyph)));
    let scripts = ScriptList::new(vec![ScriptRecord::new(
        Tag::new(&script),
        Script::new(Some(LangSys::new(Vec::new())), Vec::new()),
    )]);
    let gsub = Gsub::new(
        scripts,
        FeatureList::new(Vec::new()),
        SubstitutionLookupList::new(Vec::new()),
    );
    let head = Head {
        flags: Flags::from_bits_truncate(0x001B),
        units_per_em: 1000,
        index_to_loc_format: i16::from(format == LocaFormat::Long),
        ..Head::default()
    };
    let hhea = Hhea {
        ascender: FWord::new(800),
        descender: FWord::new(-200),
        number_of_h_metrics: count,
        ..Hhea::default()
    };
    let mut builder = FontBuilder::new();
    builder.add_table(&head).unwrap();
    builder.add_table(&hhea).unwrap();
    builder.add_table(&Maxp::new(count)).unwrap();
    builder
        .add_table(&Hmtx::new(vec![metric; usize::from(count)], Vec::new()))
        .unwrap();
    builder
        .add_table(&Cmap::from_mappings(mappings).unwrap())
        .unwrap();
    builder.add_table(&glyf).unwrap();
    builder.add_table(&loca).unwrap();
    builder.add_table(&Os2::default()).unwrap();
    builder.add_table(&Post::default()).unwrap();
    builder.add_table(&gsub).unwrap();
    builder.build()
}

/// The glyphs of ko kai, MAI THO and SARA AM in the test face of `script`.
fn glyphs(script: [u8; 4]) -> Vec<u32> {
    let mut db = FontDb::new();
    let id = db.add_font(face(script)).unwrap()[0];
    let request = ShapeRequest {
        text: "\u{0E01}\u{0E49}\u{0E33}",
        script: ShapedScript::Thai,
        direction: ShapeDirection::LeftToRight,
        language: None,
        context: ShapeContext::default(),
    };
    db.shape(id, &request)
        .unwrap()
        .iter()
        .map(|glyph| glyph.glyph)
        .collect()
}

#[test]
fn shapes_thai_text_in_a_face_without_a_thai_script_by_the_face_alone() {
    // The face has no rule on SARA AM, so its glyph stays after the tone mark.
    assert_eq!(glyphs(*b"latn"), [KO, MAI_THO, SARA_AM]);
}

#[test]
fn splits_sara_am_in_a_face_with_a_thai_script() {
    // Thai shaping splits SARA AM into NIKHAHIT and SARA AA, and moves the NIKHAHIT before the
    // tone mark.
    assert_eq!(glyphs(*b"thai"), [KO, NIKHAHIT, MAI_THO, SARA_AA]);
}
