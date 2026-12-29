//! Font tracking, on-the-fly glyph CID assignment, subsetting, and streaming Type0/CIDFont
//! emission.

use std::collections::HashMap;
use std::io::Write;

use f_office_fonts::{FontDb, FontId};
use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
use pdf_writer::{Chunk, Filter, Finish, Name, Rect, Ref, Str};
use read_fonts::TableProvider;
use skrifa::FontRef;
use subsetter::GlyphRemapper;

use crate::Error;
use crate::outline_font;
use crate::stream::{StreamPdf, deflate};

/// Adobe-Identity-0 character collection used for CID fonts.
const IDENTITY_SYSTEM_INFO: SystemInfo<'static> = SystemInfo {
    registry: Str(b"Adobe"),
    ordering: Str(b"Identity"),
    supplement: 0,
};

/// Tracks fonts referenced across all streamed pages and emits one subsetted CID font at a time
/// at the end of the document.
pub(crate) struct UsedFonts<'a> {
    db: &'a FontDb,
    /// Lookup from `FontId` into `order`.
    index_by_id: HashMap<FontId, usize>,
    /// Deterministic insertion order of used fonts.
    order: Vec<UsedFont>,
}

/// Per-font state accumulated while pages stream.
pub(crate) struct UsedFont {
    id: FontId,
    /// Pre-allocated PDF object reference for the Type0 font dictionary.
    type0_ref: Ref,
    /// Units per em from the font's `head` table.
    units_per_em: f32,
    /// Right edge of the font's bounding box in font units (`head.xMax`).
    right_edge: Option<i16>,
    /// Whether the font program is CFF, which draws for each code the glyph of the same number.
    is_cff: bool,
    /// On-the-fly original GID -> subset GID remapper (GID 0 is always `.notdef`).
    remapper: GlyphRemapper,
    /// The codes that the content streams write for the font's glyphs.
    codes: GlyphCodes,
}

/// What [`UsedFont::record_glyph`] returns for a single glyph occurrence.
pub(crate) struct MappedGlyph {
    /// The 16-bit code (CID) to write into the content stream.
    pub(crate) cid: u16,
    /// Whether this occurrence's text differs from the text of its code in `/ToUnicode` and
    /// therefore needs an `/ActualText` marked-content span.
    pub(crate) needs_actual_text: bool,
}

/// The codes of a font in a PDF, as Word for Windows writes them: each code draws one glyph and
/// writes one text in `/ToUnicode`, so that a glyph that the document writes with two texts,
/// such as a mark that stands for a letter in one place and for a space in another, has a code
/// for each. The `/CIDToGIDMap` gives each code its glyph.
struct GlyphCodes {
    /// Each code, in order from code 0, which draws `.notdef`.
    entries: Vec<GlyphCode>,
    /// The codes of each original glyph, in the order of their first use.
    of_glyph: HashMap<u16, Vec<u16>>,
}

/// One code of a font: the glyph that it draws and the text that it writes.
struct GlyphCode {
    /// The glyph's ID in the font file, for its width in `/W`.
    glyph: u16,
    /// The glyph's ID in the subset, for `/CIDToGIDMap`.
    subset: u16,
    /// The text, or `None` for code 0 until a glyph writes a text with it.
    text: Option<String>,
}

impl GlyphCodes {
    /// The codes of a font that has drawn nothing yet: code 0 for `.notdef`.
    fn new() -> Self {
        Self {
            entries: vec![GlyphCode {
                glyph: 0,
                subset: 0,
                text: None,
            }],
            of_glyph: HashMap::from([(0, vec![0])]),
        }
    }

    /// The code that draws `glyph`, the subset's glyph `subset`, with `text`. A code of the glyph
    /// that writes `text`, or no text yet, serves. Otherwise a new code, when `own` lets a glyph
    /// have more than one code or the glyph has none, while the 16-bit codes last; otherwise the
    /// glyph's first code, whose text then needs `/ActualText`. `None` when a new glyph finds no
    /// code left.
    fn code(&mut self, (glyph, subset): (u16, u16), text: &str, own: bool) -> Option<MappedGlyph> {
        if let Some(cid) = self.serving(glyph, text) {
            return Some(MappedGlyph {
                cid,
                needs_actual_text: false,
            });
        }
        let first = self
            .of_glyph
            .get(&glyph)
            .and_then(|codes| codes.first().copied());
        let added = if own || first.is_none() {
            self.add((glyph, subset), text)
        } else {
            None
        };
        added.or(first).map(|cid| MappedGlyph {
            cid,
            needs_actual_text: added.is_none(),
        })
    }

    /// The code of `glyph` that writes `text`, or that writes no text yet and from now on
    /// writes `text`.
    fn serving(&mut self, glyph: u16, text: &str) -> Option<u16> {
        let entries = &mut self.entries;
        let cid = self.of_glyph.get(&glyph)?.iter().copied().find(|&cid| {
            entries
                .get(usize::from(cid))
                .is_some_and(|code| code.text.as_deref().is_none_or(|own| own == text))
        })?;
        if let Some(code) = entries.get_mut(usize::from(cid)) {
            code.text.get_or_insert_with(|| text.to_owned());
        }
        Some(cid)
    }

    /// A new code that draws `glyph` with `text`, or `None` when the 16-bit codes are used up.
    fn add(&mut self, (glyph, subset): (u16, u16), text: &str) -> Option<u16> {
        let cid = u16::try_from(self.entries.len()).ok()?;
        self.entries.push(GlyphCode {
            glyph,
            subset,
            text: Some(text.to_owned()),
        });
        self.of_glyph.entry(glyph).or_default().push(cid);
        Some(cid)
    }

    /// Whether each code draws the subset's glyph of its own number, so that the predefined
    /// `/Identity` map gives every code its glyph.
    fn identity(&self) -> bool {
        self.entries
            .iter()
            .enumerate()
            .all(|(cid, code)| usize::from(code.subset) == cid)
    }

    /// The `/CIDToGIDMap` stream's bytes: the subset's glyph of each code, two bytes big-endian.
    fn glyph_map(&self) -> Vec<u8> {
        self.entries
            .iter()
            .flat_map(|code| code.subset.to_be_bytes())
            .collect()
    }
}

impl<'a> UsedFonts<'a> {
    /// Creates a new font tracker backed by `db`.
    pub(crate) fn new(db: &'a FontDb) -> Self {
        Self {
            db,
            index_by_id: HashMap::new(),
            order: Vec::new(),
        }
    }

    /// Returns the font database.
    pub(crate) fn db(&self) -> &'a FontDb {
        self.db
    }

    /// Validates that `id` exists in `db` and is readable without registering it for embedding.
    pub(crate) fn validate(&self, id: FontId) -> Result<(), Error> {
        let (data, index) = self.db.data(id).ok_or(Error::UnknownFont(id))?;
        let font = FontRef::from_index(data, index).map_err(|_| Error::UnreadableFont(id))?;
        let units = font
            .head()
            .map_err(|_| Error::UnreadableFont(id))?
            .units_per_em();
        if units == 0 {
            return Err(Error::UnreadableFont(id));
        }
        Ok(())
    }

    /// Ensures `id` is registered and validated against `db`, allocating its Type0 `Ref` on first
    /// use, and returns a mutable handle to its state.
    pub(crate) fn get_or_register<W: Write>(
        &mut self,
        id: FontId,
        pdf: &mut StreamPdf<'_, W>,
    ) -> Result<&mut UsedFont, Error> {
        if let Some(&idx) = self.index_by_id.get(&id) {
            return self.order.get_mut(idx).ok_or(Error::UnknownFont(id));
        }
        let (data, index) = self.db.data(id).ok_or(Error::UnknownFont(id))?;
        let font = FontRef::from_index(data, index).map_err(|_| Error::UnreadableFont(id))?;
        let units_per_em = f32::from(
            font.head()
                .map_err(|_| Error::UnreadableFont(id))?
                .units_per_em(),
        );
        if units_per_em <= 0.0 {
            return Err(Error::UnreadableFont(id));
        }
        let right_edge = outline_font::right_edge(data, index);
        let is_cff = font.cff().is_ok();
        let type0_ref = pdf.alloc();
        let mut remapper = GlyphRemapper::new();
        remapper.remap(0);
        let idx = self.order.len();
        self.order.push(UsedFont {
            id,
            type0_ref,
            units_per_em,
            right_edge,
            is_cff,
            remapper,
            codes: GlyphCodes::new(),
        });
        self.index_by_id.insert(id, idx);
        self.order.get_mut(idx).ok_or(Error::UnknownFont(id))
    }

    /// Subsets and streams every used font into `pdf`, one font at a time.
    pub(crate) fn emit_all<W: Write>(&self, pdf: &mut StreamPdf<'_, W>) -> Result<(), Error> {
        for used in &self.order {
            emit_font(self.db, used, pdf)?;
        }
        Ok(())
    }
}

impl UsedFont {
    /// Returns the pre-allocated Type0 font PDF object reference.
    pub(crate) const fn type0_ref(&self) -> Ref {
        self.type0_ref
    }

    /// Returns units per em for this font.
    pub(crate) const fn units_per_em(&self) -> f32 {
        self.units_per_em
    }

    /// Returns the font's right edge (`head.xMax`) in font units, if available.
    pub(crate) const fn right_edge(&self) -> Option<i16> {
        self.right_edge
    }

    /// Adds `orig_gid` to the subset and gives the code that draws it with `text` in
    /// `/ToUnicode`: a code of its own for each text of the glyph. A CFF font program draws for
    /// each code the glyph of the same number, so a glyph of a CFF font keeps one code, and a
    /// second text of it needs `/ActualText`.
    pub(crate) fn record_glyph(&mut self, orig_gid: u32, text: &str) -> Result<MappedGlyph, Error> {
        let glyph = u16::try_from(orig_gid).map_err(|_| Error::UnknownGlyph {
            font: self.id,
            glyph: orig_gid,
        })?;
        let subset = self.remapper.remap(glyph);
        self.codes
            .code((glyph, subset), text, !self.is_cff)
            .ok_or_else(|| Error::Write("a font of the PDF needs more than 65,536 codes".into()))
    }
}

/// Emits one subsetted font (`FontFile`, `FontDescriptor`, `ToUnicode` `CMap`, `CIDFont`,
/// `Type0Font`) directly to `pdf`.
fn emit_font<W: Write>(
    db: &FontDb,
    used: &UsedFont,
    pdf: &mut StreamPdf<'_, W>,
) -> Result<(), Error> {
    let (raw_data, raw_index) = db.data(used.id).ok_or(Error::UnknownFont(used.id))?;
    let stripped = outline_font::without_color_tables(raw_data, raw_index);
    let (font_bytes, face_index) = match stripped.as_deref() {
        Some(clean) => (clean, 0_u32),
        None => (raw_data.as_ref(), raw_index),
    };
    let subset_bytes = subsetter::subset(font_bytes, face_index, &used.remapper)
        .map_err(|err| Error::Write(format!("failed to subset font: {err:?}")))?;
    let parsed =
        FontRef::from_index(font_bytes, face_index).map_err(|_| Error::UnreadableFont(used.id))?;
    let is_cff = used.is_cff;
    let metrics = extract_metrics(&parsed, used.units_per_em);
    let base_name = subset_font_name(used.id);

    let font_file_ref = emit_font_file(&subset_bytes, is_cff, pdf)?;
    let descriptor_ref = emit_descriptor(&base_name, &metrics, font_file_ref, is_cff, pdf)?;
    let cmap_ref = emit_to_unicode(&used.codes, pdf)?;
    let cid_ref = emit_cid_font(db, used, (&base_name, descriptor_ref, is_cff), pdf)?;

    let mut chunk = Chunk::new();
    chunk
        .type0_font(used.type0_ref)
        .base_font(Name(base_name.as_bytes()))
        .encoding_predefined(Name(b"Identity-H"))
        .descendant_font(cid_ref)
        .to_unicode(cmap_ref);
    pdf.emit(used.type0_ref, &chunk)
}

/// Extracted OpenType metrics scaled to 1000 units per em for the PDF `FontDescriptor`.
struct DescriptorMetrics {
    bbox: Rect,
    ascent: f32,
    descent: f32,
    cap_height: f32,
    italic_angle: f32,
}

fn extract_metrics(font: &FontRef<'_>, units_per_em: f32) -> DescriptorMetrics {
    let scale = 1000.0 / units_per_em;
    let bbox = font
        .head()
        .map_or(Rect::new(0.0, 0.0, 1000.0, 1000.0), |h| {
            Rect::new(
                f32::from(h.x_min()) * scale,
                f32::from(h.y_min()) * scale,
                f32::from(h.x_max()) * scale,
                f32::from(h.y_max()) * scale,
            )
        });
    let (ascent, descent) = font.hhea().map_or((800.0, -200.0), |h| {
        (
            f32::from(h.ascender().to_i16()) * scale,
            f32::from(h.descender().to_i16()) * scale,
        )
    });
    let cap_height = font
        .os2()
        .ok()
        .and_then(|os2| os2.s_cap_height())
        .map_or(ascent, |h| f32::from(h) * scale);
    let italic_angle = font.post().map_or(0.0, |p| p.italic_angle().to_f32());
    DescriptorMetrics {
        bbox,
        ascent,
        descent,
        cap_height,
        italic_angle,
    }
}

/// Builds a deterministic PostScript subset font name (`AAAAAA+F{n}`).
fn subset_font_name(id: FontId) -> String {
    let idx = id.index();
    let mut tag = [b'A'; 6];
    let mut value = idx;
    for slot in tag.iter_mut().rev() {
        let letter = u8::try_from(value % 26).unwrap_or(0);
        *slot = b'A' + letter;
        value /= 26;
    }
    let prefix = std::str::from_utf8(&tag).unwrap_or("AAAAAA");
    format!("{prefix}+F{idx}")
}

/// Emits the compressed `FontFile2` (TrueType) or `FontFile3` (CFF) stream.
fn emit_font_file<W: Write>(
    subset_bytes: &[u8],
    is_cff: bool,
    pdf: &mut StreamPdf<'_, W>,
) -> Result<Ref, Error> {
    let file_ref = pdf.alloc();
    if is_cff {
        let sub_font = FontRef::from_index(subset_bytes, 0)
            .map_err(|_| Error::Write("subset CFF font unreadable".into()))?;
        let cff_table = sub_font
            .cff()
            .map_err(|_| Error::Write("subset missing CFF table".into()))?;
        let compressed = deflate(cff_table.offset_data().as_bytes())?;
        let mut chunk = Chunk::new();
        let mut stream = chunk.stream(file_ref, &compressed);
        stream.filter(Filter::FlateDecode);
        stream.pair(Name(b"Subtype"), Name(b"CIDFontType0C"));
        stream.finish();
        pdf.emit(file_ref, &chunk)?;
    } else {
        let compressed = deflate(subset_bytes)?;
        let mut chunk = Chunk::new();
        let mut stream = chunk.stream(file_ref, &compressed);
        stream.filter(Filter::FlateDecode);
        stream.pair(
            Name(b"Length1"),
            i32::try_from(subset_bytes.len()).unwrap_or(i32::MAX),
        );
        stream.finish();
        pdf.emit(file_ref, &chunk)?;
    }
    Ok(file_ref)
}

/// Emits the `FontDescriptor` dictionary.
fn emit_descriptor<W: Write>(
    base_name: &str,
    metrics: &DescriptorMetrics,
    font_file_ref: Ref,
    is_cff: bool,
    pdf: &mut StreamPdf<'_, W>,
) -> Result<Ref, Error> {
    let desc_ref = pdf.alloc();
    let mut chunk = Chunk::new();
    let mut desc = chunk.font_descriptor(desc_ref);
    desc.name(Name(base_name.as_bytes()))
        .flags(FontFlags::SYMBOLIC)
        .bbox(metrics.bbox)
        .italic_angle(metrics.italic_angle)
        .ascent(metrics.ascent)
        .descent(metrics.descent)
        .cap_height(metrics.cap_height)
        .stem_v(80.0);
    if is_cff {
        desc.font_file3(font_file_ref);
    } else {
        desc.font_file2(font_file_ref);
    }
    desc.finish();
    pdf.emit(desc_ref, &chunk)?;
    Ok(desc_ref)
}

/// Emits the `/ToUnicode` `CMap` stream mapping each code (including code 0 if a glyph wrote a
/// text with it) to its Unicode text.
fn emit_to_unicode<W: Write>(codes: &GlyphCodes, pdf: &mut StreamPdf<'_, W>) -> Result<Ref, Error> {
    let cmap_ref = pdf.alloc();
    let mut cmap = UnicodeCmap::new(Name(b"FOfficeUnicode"), IDENTITY_SYSTEM_INFO);
    let texts = codes
        .entries
        .iter()
        .enumerate()
        .filter_map(|(cid, code)| Some((u16::try_from(cid).ok()?, code.text.as_deref()?)));
    for (cid, text) in texts {
        let mut chars = text.chars();
        if let Some(first) = chars.next() {
            if chars.next().is_none() {
                cmap.pair(cid, first);
            } else {
                cmap.pair_with_multiple(cid, text.chars());
            }
        }
    }
    let raw = cmap.finish();
    let compressed = deflate(raw.as_slice())?;
    let mut chunk = Chunk::new();
    let mut stream = chunk.cmap(cmap_ref, &compressed);
    stream.filter(Filter::FlateDecode);
    stream.finish();
    pdf.emit(cmap_ref, &chunk)?;
    Ok(cmap_ref)
}

/// Emits the descendant `CIDFont` dictionary with `/W` widths in thousandths of an em.
fn emit_cid_font<W: Write>(
    db: &FontDb,
    used: &UsedFont,
    (base_name, descriptor_ref, is_cff): (&str, Ref, bool),
    pdf: &mut StreamPdf<'_, W>,
) -> Result<Ref, Error> {
    let cid_ref = pdf.alloc();
    let widths: Vec<f32> = used
        .codes
        .entries
        .iter()
        .map(|code| {
            db.advance(used.id, u32::from(code.glyph))
                .map_or(0.0, |adv| f32::from(adv) / used.units_per_em * 1000.0)
        })
        .collect();
    let glyph_map = (!is_cff && !used.codes.identity())
        .then(|| emit_glyph_map(&used.codes, pdf))
        .transpose()?;
    let mut chunk = Chunk::new();
    let mut cid = chunk.cid_font(cid_ref);
    cid.subtype(if is_cff {
        CidFontType::Type0
    } else {
        CidFontType::Type2
    })
    .base_font(Name(base_name.as_bytes()))
    .system_info(IDENTITY_SYSTEM_INFO)
    .font_descriptor(descriptor_ref)
    .default_width(0.0);
    match glyph_map {
        Some(map_ref) => {
            cid.cid_to_gid_map_stream(map_ref);
        }
        None if !is_cff => {
            cid.cid_to_gid_map_predefined(Name(b"Identity"));
        }
        None => {}
    }
    if !widths.is_empty() {
        cid.widths().consecutive(0, widths);
    }
    cid.finish();
    pdf.emit(cid_ref, &chunk)?;
    Ok(cid_ref)
}

/// Emits the compressed `/CIDToGIDMap` stream that gives each code its glyph in the subset.
fn emit_glyph_map<W: Write>(codes: &GlyphCodes, pdf: &mut StreamPdf<'_, W>) -> Result<Ref, Error> {
    let map_ref = pdf.alloc();
    let compressed = deflate(&codes.glyph_map())?;
    let mut chunk = Chunk::new();
    let mut stream = chunk.stream(map_ref, &compressed);
    stream.filter(Filter::FlateDecode);
    stream.finish();
    pdf.emit(map_ref, &chunk)?;
    Ok(map_ref)
}
