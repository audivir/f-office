//! Fields (`w:fldChar`, `w:instrText`, `w:fldSimple`): the stored results that layout shows,
//! and the fields that layout computes itself, such as page numbers and dates.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::contents::{any_content, visit_contents_mut};
use super::eq_field::{self, StyledChunk};
use super::field_code::{
    self, ADVANCE_LEFT, ADVANCE_RIGHT, CHAR_FORMAT, FORM_DROP_DOWN, FORM_TEXT, FORMAT,
    MERGE_FORMAT, PAGE_POSITION, PICTURE, REF_FULL, REF_LINK, REF_PATTERN, REF_RELATIVE,
    STYLE_LAST, STYLE_NUMBER,
};
use super::links::{Hyperlink, LinkMark};
use super::runs::text_of_runs;
use super::{
    Block, Bookmarked, CodePart, CodeRun, Content, DateField, DocProperty, DropDownMark,
    FileNameField, IfField, NumberRef, PageRef, Paragraph, Run, StyleRef, TextCase, all_paragraphs,
    paragraphs_mut,
};
use crate::params::{MAX_FIELD_DEPTH, TEXT_BUFFER_MARK_LENGTH};
use crate::props::{CodeFormat, RunProps};
use crate::reader::PartReader;
use crate::warnings::Limit;
use f_office_units::Length;

#[cfg(test)]
mod tests;

/// The kind of a field that layout computes itself. `saved` is the date and time picture of a
/// `SAVEDATE` or `PRINTDATE` field without its own, or none where such a field keeps its stored
/// result.
fn computed_field(code: &str, saved: Option<&str>) -> Option<Content> {
    let date = |default: &str| {
        Content::Date(Box::new(DateField {
            picture: picture_switch(code).unwrap_or_else(|| default.to_owned()),
            stored: String::new(),
        }))
    };
    match field_code::kind(code)?.to_ascii_uppercase().as_str() {
        "PAGE" => Some(Content::PageNumber),
        "NUMPAGES" => Some(Content::PageCount),
        "DATE" => Some(date(crate::dates::DATE_PICTURE)),
        "TIME" => Some(date(crate::dates::TIME_PICTURE)),
        // Word saves and prints the document when it makes the PDF, so these show that time
        // too. Without a picture, they take `saved`.
        "SAVEDATE" | "PRINTDATE" => match picture_switch(code) {
            Some(_) => Some(date(crate::dates::DATE_PICTURE)),
            None => saved.map(date),
        },
        "DOCPROPERTY" => property_name(code).map(|name| {
            Content::DocProperty(Box::new(DocProperty {
                name,
                picture: picture_switch(code),
                stored: String::new(),
            }))
        }),
        "FILENAME" => file_name_case(code).map(|case| {
            Content::FileName(Box::new(FileNameField {
                case,
                stored: String::new(),
            }))
        }),
        "STYLEREF" => style_ref(code).map(|s| Content::StyleRef(Box::new(s))),
        "PAGEREF" => page_ref(code).map(|p| Content::PageRef(Box::new(p))),
        "REF" => number_ref(code).map(|field| Content::NumberRef(Box::new(field))),
        "IF" => Some(Content::If(Box::new(IfField {
            parts: Vec::new(),
            stored: String::new(),
        }))),
        "ADVANCE" => advance(code).map(Content::Advance),
        _ => None,
    }
}

/// The move of an `ADVANCE` field whose switches are `\r` and `\l`, in any case, each with a
/// number of points: the sum of the moves to the right less those to the left. A field with
/// another switch, such as `\x`, `\y`, `\d` or `\u`, or with a switch without a number, moves
/// nothing.
fn advance(code: &str) -> Option<Length> {
    let mut words = field_code::words_after_kind(code);
    let mut by = Length::ZERO;
    let mut any = false;
    while let Some(word) = words.next() {
        let sign = if ADVANCE_RIGHT.is(word) {
            1
        } else if ADVANCE_LEFT.is(word) {
            -1
        } else {
            return None;
        };
        let thousandths = f_office_units::measure::decimal_thousandths(words.next()?)?;
        let units = f_office_units::checked_div_round(
            thousandths.checked_mul(sign * Length::UNITS_PER_POINT)?,
            f_office_units::scale::THOUSANDTHS,
        )?;
        by = by.checked_add(Length::from_units(units))?;
        any = true;
    }
    any.then_some(by)
}

/// Number switches of a `REF` field (`\n`, `\r`, `\w`), or none for a field that shows its
/// bookmark's text. Other switches keep the stored result. The bookmark is a word argument, and
/// the switches read only in their own case.
fn number_ref(code: &str) -> Option<NumberRef> {
    use crate::numbering::ReferenceKind;
    let kinds = [
        (REF_PATTERN, ReferenceKind::Pattern),
        (REF_RELATIVE, ReferenceKind::Relative),
        (REF_FULL, ReferenceKind::Full),
    ];
    let mut words = field_code::words_after_kind(code);
    let bookmark = field_code::word_argument(words.next()?);
    if bookmark.is_empty() || bookmark.starts_with('\\') {
        return None;
    }
    let (mut kind, mut recased) = (None, false);
    while let Some(word) = words.next() {
        if let Some((_, of)) = kinds.iter().find(|(switch, _)| switch.is(word)) {
            kind = Some(*of);
            continue;
        }
        // The link of `\h`, and the format switches that only format the result, leave the number
        // as it is.
        let keeps_number = REF_LINK.is(word)
            || (FORMAT.is(word)
                && words.next().is_some_and(|format| {
                    let cased = TextCase::of(format).is_some();
                    recased |= cased;
                    cased || field_code::is_format(format, &[MERGE_FORMAT, CHAR_FORMAT])
                }));
        if !keeps_number {
            return None;
        }
    }
    // Only the case of a bookmark's text is known.
    if kind.is_some() && recased {
        return None;
    }
    Some(NumberRef {
        bookmark: bookmark.to_owned(),
        kind,
        stored: String::new(),
        code: None,
    })
}

/// The case of the name that a `FILENAME` field shows: that of its format switch `\* Upper`,
/// `Lower`, `FirstCap` or `Caps`, or the name as it is without one or with `\* MERGEFORMAT` or
/// `\* CHARFORMAT`. None for a field with the path switch `\p`, whose folder F-Office does not
/// know, or with another switch, which keeps its stored result.
fn file_name_case(code: &str) -> Option<TextCase> {
    let mut case = TextCase::AsIs;
    let mut words = field_code::words_after_kind(code);
    while let Some(word) = words.next() {
        if !FORMAT.is(word) {
            return None;
        }
        let format = words.next().unwrap_or_default();
        if let Some(named) = TextCase::of(format) {
            case = named;
        } else if !field_code::is_format(format, &[CHAR_FORMAT, MERGE_FORMAT]) {
            return None;
        }
    }
    Some(case)
}

/// The name of the property that a `DOCPROPERTY` field shows: its first argument, a quoted
/// argument, also when the code does not close its quote.
fn property_name(code: &str) -> Option<String> {
    let name = field_code::quoted_argument(field_code::after_kind(code)).text;
    (!name.is_empty() && !name.starts_with('\\')).then(|| name.to_owned())
}

/// A `PAGEREF` field with its bookmark. A field with the `\p` switch, which shows "above" or
/// "below" instead of a number, keeps its stored result.
fn page_ref(code: &str) -> Option<PageRef> {
    let mut words = field_code::words_after_kind(code);
    let bookmark = field_code::word_argument(words.next()?);
    if bookmark.is_empty() || bookmark.starts_with('\\') {
        return None;
    }
    if words.any(|word| PAGE_POSITION.is(word)) {
        return None;
    }
    Some(PageRef {
        bookmark: bookmark.to_owned(),
        stored: String::new(),
        code: None,
    })
}

/// A `STYLEREF` field with its style, a quoted argument that the code closes, and its `\l`
/// and `\n` switches. `\* CHARFORMAT` and `\* MERGEFORMAT` only format the result. A field
/// with any other switch, such as `\r` for the number in its context, keeps its stored result.
/// Whether the paragraph number of `\n` updates is the target's ([`Updates::updates`]).
fn style_ref(code: &str) -> Option<StyleRef> {
    let argument = field_code::quoted_argument(field_code::after_kind(code));
    let (style, switches) = (argument.text, argument.rest);
    if argument.unclosed || style.is_empty() {
        return None;
    }
    let (mut last, mut number) = (false, false);
    let mut switches = switches.split_whitespace();
    while let Some(switch) = switches.next() {
        if STYLE_LAST.is(switch) {
            last = true;
        } else if STYLE_NUMBER.is(switch) {
            number = true;
        } else if FORMAT.is(switch) {
            let format = switches.next().unwrap_or_default();
            if !field_code::is_format(format, &[CHAR_FORMAT, MERGE_FORMAT]) {
                return None;
            }
        } else {
            return None;
        }
    }
    Some(StyleRef {
        style: style.to_owned(),
        last,
        number,
        stored: String::new(),
    })
}

/// The argument of a field code's date and time picture switch (`\@`), an escaped argument after
/// the first `\@` anywhere in the code.
pub(super) fn picture_switch(code: &str) -> Option<String> {
    PICTURE.after_first(code).map(field_code::escaped_argument)
}

/// Whether `blocks` hold a `NUMPAGES`, `PAGEREF` or paragraph-number `REF` field, which need
/// the pages of an earlier pass: in a table cell, in the text box of a floating or inline
/// drawing or of a part of its group, and in the code of an `IF` field too.
#[must_use]
pub fn refers_to_pages(blocks: &[Block]) -> bool {
    any_content(blocks, &mut |content| {
        matches!(
            content,
            Content::PageCount | Content::PageRef(_) | Content::NumberRef(_)
        )
    })
}

/// Whether `blocks` hold both a `PAGEREF` field and a paragraph-number `REF` field, in the same
/// places as [`refers_to_pages`].
#[must_use]
pub fn refers_to_pages_and_numbers(blocks: &[Block]) -> bool {
    let (mut pages, mut numbers) = (false, false);
    any_content(blocks, &mut |content| {
        pages |= matches!(content, Content::PageRef(_));
        numbers |= matches!(content, Content::NumberRef(_));
        pages && numbers
    })
}

/// Whether `blocks` hold a `STYLEREF` field, whose text depends on the page: in the same places
/// as [`refers_to_pages`].
#[must_use]
pub fn refers_to_styles(blocks: &[Block]) -> bool {
    any_content(blocks, &mut |content| {
        matches!(content, Content::StyleRef(_))
    })
}

/// The styles that the `STYLEREF` fields of `blocks` name, by the name or the ID that each field
/// gives, in the same places as [`refers_to_styles`].
pub(crate) fn named_styles(blocks: &[Block]) -> Vec<String> {
    let mut names = Vec::new();
    any_content(blocks, &mut |content| {
        if let Content::StyleRef(field) = content {
            names.push(field.style.clone());
        }
        false
    });
    names
}

/// Gives the `DOCPROPERTY` fields of the main document their stored results, also in table
/// cells and in the text boxes of floating and inline drawings and of the parts of their
/// groups. Word updates these fields in headers and footers when it prints, but not in the
/// body.
pub(super) fn keep_stored_properties(blocks: &mut [Block]) {
    // The stored result becomes the run's text, so it leaves the run's buffer-only characters.
    for run in paragraphs_mut(blocks)
        .into_iter()
        .flat_map(|paragraph| paragraph.runs.iter_mut())
    {
        let stored: usize = run
            .content
            .iter()
            .map(|content| match content {
                Content::DocProperty(property) => property.stored.encode_utf16().count(),
                _ => 0,
            })
            .sum();
        run.buffer_only.characters = run.buffer_only.characters.saturating_sub(stored);
    }
    visit_contents_mut(blocks, &mut |content| {
        if let Content::DocProperty(property) = content {
            let stored = std::mem::take(&mut property.stored);
            *content = Content::Text(stored);
        }
    });
}

/// Which fields of a story Word updates when it prints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Updates {
    /// The fields that layout computes, except an `IF` field with a stored result, which keeps
    /// it, as in the body and in notes.
    #[default]
    Computed,
    /// The computed body fields, including unlocked REF paragraph numbers.
    References,
    /// The fields that layout computes, also an `IF` field with a stored result, as in a header
    /// or footer.
    Live,
    /// As `Live`, and also the paragraph number of a `STYLEREF` field (`\n`).
    LiveNumbers,
    /// Only the fields without a stored result: a field with one shows it.
    WithoutResult,
    /// The fields whose value comes from the pages, `IF` fields, and the other fields without a
    /// stored result: any other field with one shows it.
    PageFields,
}

impl Updates {
    /// The direction of a page number or page count that Word computes, as `w:rtl` of a run
    /// says it; none for another value, which keeps the direction of its own run. In a header
    /// or footer the number keeps the UAX 9 class of its digits, as in a run with `w:rtl`,
    /// whatever the runs of the field say. Elsewhere it has the direction of the run of the
    /// field's code, `code_rtl`. A stored result that Word shows is no value of this function.
    fn result_direction(self, value: &Content, code_rtl: Option<bool>) -> Option<bool> {
        if !matches!(value, Content::PageNumber | Content::PageCount) {
            return None;
        }
        match self {
            Self::Live | Self::LiveNumbers | Self::PageFields => Some(true),
            Self::Computed | Self::References | Self::WithoutResult => code_rtl,
        }
    }

    /// Whether Word updates a `FILENAME` field in the story: in a header or footer, and never
    /// in the body, also where the field has no stored result.
    const fn updates_file_name(self) -> bool {
        matches!(self, Self::Live | Self::LiveNumbers)
    }

    /// Whether Word updates a field whose value is `value`, and which has a stored result when
    /// `stored` holds.
    fn updates(self, value: &Content, stored: bool) -> bool {
        if matches!(value, Content::NumberRef(_)) {
            return self == Self::References;
        }
        if matches!(value, Content::StyleRef(field) if field.number) {
            return self == Self::LiveNumbers;
        }
        let field_if = matches!(value, Content::If(_));
        match self {
            Self::Live | Self::LiveNumbers => true,
            Self::Computed | Self::References => !field_if,
            Self::WithoutResult => !stored && !field_if,
            Self::PageFields => {
                let on_page = matches!(
                    value,
                    Content::PageNumber
                        | Content::PageCount
                        | Content::PageRef(_)
                        | Content::StyleRef(_)
                );
                on_page || field_if || !stored
            }
        }
    }
}

/// The case-folded names of the bookmarks whose text a shown `REF` field in `blocks` will update
/// under `updates`; empty when `updates` does not update references or no such field exists.
pub(super) fn referenced_bookmarks(
    blocks: &[Block],
    updates: Updates,
) -> HashSet<crate::bookmark::BookmarkKey> {
    if updates != Updates::References {
        return HashSet::new();
    }
    let read = read_fields(all_paragraphs(blocks).into_iter().flat_map(|p| &p.runs));
    read.iter()
        .filter(|field| field.result && !field.locked && !field.nested)
        .filter_map(|field| text_bookmark(&field.code))
        .map(|name| crate::bookmark::BookmarkKey::new(&name))
        .collect()
}

/// Replaces each `PAGE` and `NUMPAGES` field with the number that layout computes, and drops
/// the field's stored result. Other fields keep their stored result. Fields may nest, and a
/// field may span paragraphs. `updates` says which fields Word updates in the story. A field
/// that begins while [`MAX_FIELD_DEPTH`] fields are open is read as content of the field around
/// it, with a warning of `reader`.
pub(super) fn resolve_fields(reader: &mut PartReader, blocks: &mut [Block], updates: Updates) {
    resolve_fields_asking(reader, blocks, updates, &HashMap::new());
}

/// [`resolve_fields`] with the pre-collected `bookmarked` runs of the bookmarks referenced by
/// `REF` fields.
pub(super) fn resolve_fields_with(
    reader: &mut PartReader,
    blocks: &mut [Block],
    updates: Updates,
    bookmarked: &HashMap<crate::bookmark::BookmarkKey, Bookmarked>,
) {
    resolve_fields_asking(reader, blocks, updates, bookmarked);
}

/// [`resolve_fields`], and whether the value of a field depended on which bookmarks the story
/// has, which `blocks` alone give: a reader that resolves part of a story's blocks alone knows
/// from it whether the other blocks matter.
pub(super) fn resolve_fields_asking(
    reader: &mut PartReader,
    blocks: &mut [Block],
    updates: Updates,
    bookmarked: &HashMap<crate::bookmark::BookmarkKey, Bookmarked>,
) -> bool {
    let mut bookmarks = BookmarkNames::default();
    any_content(blocks, &mut |content| {
        if let Content::Bookmark(name) = content {
            bookmarks
                .names
                .insert(crate::bookmark::BookmarkKey::new(name));
        }
        false
    });
    let mut paragraphs = paragraphs_mut(blocks);
    let references = if updates == Updates::References && !bookmarked.is_empty() {
        updated_references(paragraphs.iter().flat_map(|p| &p.runs), bookmarked)
    } else {
        UpdatedReferences::default()
    };
    set_referring_displays(reader, &mut paragraphs, &references);
    let mut fields = Fields {
        references: references.runs,
        stored: stored_results(paragraphs.iter().flat_map(|p| &p.runs)),
        bookmarks,
        updates,
        saved_date: reader.saved_date_picture(),
        ..Fields::default()
    };
    let mut index = 0usize;
    for paragraph in &mut paragraphs {
        resolve_paragraph_runs(&mut fields, &mut paragraph.runs, &mut index);
        // A paragraph mark that falls inside an open field's code (between `begin` and `separate`
        // or `end`) is hidden with the field code.
        if fields.in_code() {
            let props = std::rc::Rc::make_mut(&mut paragraph.props);
            props.mark.hidden = Some(true);
            props.internal.set_field_code_mark();
        }
    }
    // The run that shows a check box keeps the format of the field's code run too, which is
    // known only after that run: layout gives it to the box where the target says so.
    let formats: BTreeMap<usize, &CodeFormat> = fields
        .check_boxes
        .iter()
        .filter_map(|(run, field)| fields.check_box_formats.get(field).map(|f| (*run, f)))
        .collect();
    if !formats.is_empty() {
        for (index, run) in paragraphs
            .iter_mut()
            .flat_map(|p| p.runs.iter_mut())
            .enumerate()
        {
            if let Some(format) = formats.get(&index)
                && run.code_format.is_none()
            {
                run.code_format = Some(Box::new((*format).clone()));
            }
        }
    }
    reader.limit_reached_times(Limit::FieldDepth, fields.too_deep);
    fields.bookmarks.asked.get()
}

/// The names of the bookmarks of a story, with whether the value of a field asked for one.
#[derive(Default)]
struct BookmarkNames {
    names: HashSet<crate::bookmark::BookmarkKey>,
    asked: std::cell::Cell<bool>,
}

impl BookmarkNames {
    /// Whether the story has a bookmark named `name`; notes that a value asked.
    fn contains(&self, name: &str) -> bool {
        self.asked.set(true);
        self.names
            .contains(&crate::bookmark::BookmarkKey::new(name))
    }
}

/// Resolves all field markers across a paragraph's runs, splicing any multi-run `EQ` field
/// expansions in place while keeping the story-wide run index aligned for check-box formats.
fn resolve_paragraph_runs(fields: &mut Fields, runs: &mut Vec<Run>, index: &mut usize) {
    let mut i = 0usize;
    while let Some(run) = runs.get_mut(i) {
        let extra = resolve_run(fields, *index, run);
        *index += 1;
        if extra.is_empty() {
            i += 1;
        } else {
            let added = extra.len();
            *index += added;
            let at = i + 1;
            runs.splice(at..at, extra);
            i += 1 + added;
        }
    }
}

/// Resolves all field markers and content inside a single run, updating `fields`, and returns
/// any additional runs emitted after it (e.g. styled runs expanded from an `EQ` field).
fn resolve_run(fields: &mut Fields, index: usize, run: &mut Run) -> Vec<Run> {
    fields.run = index;
    let content = std::mem::take(&mut run.content);
    // A simple field (`w:fldSimple`) has no run of its code: its marker holds the code
    // and the separator together. Outside a header or footer its result keeps the
    // direction of its own run.
    let simple = simple_field_start(run, &content);
    fields.run_rtl = (!simple).then(|| run.props.rtl.unwrap_or(false));
    fields.result_rtl = None;
    let codes = content
        .iter()
        .any(|item| matches!(item, Content::FieldCode(_)));
    fields.run_code = (!simple && codes).then(|| CodeRun {
        style: run.style.clone(),
        props: run.props.clone(),
    });
    fields.run_eq_style = (!simple).then(|| (run.style.clone(), run.props.clone()));
    fields.result_format = None;
    fields.eq_inserts.clear();
    // The marks and the code of the fields leave the run's content but stay in Word's text,
    // and so does the stored result that a computed value replaces.
    run.buffer_only.characters += crate::buffers::field_characters(&content);
    let before = fields.open_marks();
    for item in content {
        fields.push(item, &mut run.content);
    }
    run.links.append(&mut fields.links);
    let after = fields.open_marks();
    run.buffer_only.open += after;
    run.buffer_only.held += before.min(after);
    run.buffer_only.characters = run
        .buffer_only
        .characters
        .saturating_sub(std::mem::take(&mut fields.shown_code_characters));
    run.buffer_only.characters += std::mem::take(&mut fields.stored_characters);
    // A run that shows a page number or page count that Word computes has the direction
    // of `Updates::result_direction`.
    if fields.result_rtl.is_some() {
        run.props.field_rtl = fields.result_rtl;
    }
    if std::mem::take(&mut fields.form_text) {
        run.props.form_text = Some(true);
    }
    // A run that shows a page number or page count keeps the format of the field's code run,
    // which layout gives it where the target says so.
    run.code_format = fields
        .result_format
        .take()
        .map(Box::new)
        .or(run.code_format.take());
    let inserts = std::mem::take(&mut fields.eq_inserts);
    if inserts.is_empty() {
        return Vec::new();
    }
    split_run_with_eq(run, inserts)
}

/// Splits `run.content` at each recorded `EQ` expansion offset, keeping the prefix in `run`
/// and returning all expanded `EQ` runs and trailing fragments in order.
fn split_run_with_eq(run: &mut Run, inserts: Vec<(usize, Vec<Run>)>) -> Vec<Run> {
    let all = std::mem::take(&mut run.content);
    let mut iter = all.into_iter();
    let mut cursor = 0usize;
    let mut extra = Vec::new();
    let mut first = true;
    for (at, eq_runs) in inserts {
        let take = at.saturating_sub(cursor);
        let segment: Vec<Content> = iter.by_ref().take(take).collect();
        cursor += segment.len();
        if first {
            run.content = segment;
            first = false;
        } else if !segment.is_empty() {
            extra.push(run.part(run.props.clone(), segment));
        }
        extra.extend(eq_runs);
    }
    let tail: Vec<Content> = iter.collect();
    if !tail.is_empty() {
        extra.push(run.part(run.props.clone(), tail));
    }
    extra
}

/// Whether `run`, with its `content`, is the marker that the reader of runs writes for the start
/// of a simple field (`w:fldSimple`): a run without a style or direct properties that holds the
/// field's start, its lock, if any, its code and its separator. A complex field whose code and
/// separator share one run of the file, with its end or without it, has that run as its code
/// run.
fn simple_field_start(run: &Run, content: &[Content]) -> bool {
    run.style.is_none()
        && run.props == RunProps::default()
        && matches!(
            content,
            [
                Content::FieldBegin,
                Content::FieldCode(_),
                Content::FieldSeparate
            ] | [
                Content::FieldBegin,
                Content::FieldLock,
                Content::FieldCode(_),
                Content::FieldSeparate
            ]
        )
}

/// The text of each field's stored result, by the order in which the fields begin. The text of
/// a nested field counts for the innermost field.
fn stored_results<'r>(runs: impl Iterator<Item = &'r Run>) -> Vec<String> {
    let mut stored = Vec::new();
    // The index of each open field, and whether its result has begun.
    let mut open: Vec<(usize, bool)> = Vec::new();
    for item in runs.flat_map(|run| &run.content) {
        match item {
            Content::FieldBegin => {
                open.push((stored.len(), false));
                stored.push(String::new());
            }
            Content::FieldSeparate => {
                if let Some(field) = open.last_mut() {
                    field.1 = true;
                }
            }
            Content::FieldEnd => {
                open.pop();
            }
            Content::Text(text) => {
                let result = open
                    .last()
                    .filter(|field| field.1)
                    .and_then(|field| stored.get_mut(field.0));
                if let Some(result) = result {
                    result.push_str(text);
                }
            }
            _ => {}
        }
    }
    stored
}

/// A field on the way through [`updated_references`].
#[derive(Default)]
struct ReadField<'r> {
    index: usize,
    code: String,
    locked: bool,
    /// Whether the stored result has begun.
    result: bool,
    /// Whether the field or its result holds another field.
    nested: bool,
    /// The run of the code that holds the first letter of the field's kind.
    kind_run: Option<CodeRun>,
    /// The text of the stored result by its runs.
    stored: Vec<(&'r Run, &'r str)>,
}

impl<'r> ReadField<'r> {
    /// Takes the content `item` of `run`, which lies in the field and in no field inside it.
    fn read(&mut self, run: &'r Run, item: &'r Content) {
        match item {
            Content::FieldLock => self.locked = true,
            Content::FieldCode(code) => {
                if self.kind_run.is_none() && !code.trim().is_empty() {
                    self.kind_run = Some(CodeRun {
                        style: run.style.clone(),
                        props: run.props.clone(),
                    });
                }
                self.code.push_str(code);
            }
            Content::FieldSeparate => self.result = true,
            Content::Text(text) if self.result => self.stored.push((run, text)),
            _ => {}
        }
    }
}

/// The runs that each `REF` field of text shows when Word updates it, by the order in which the
/// fields begin: a copy of what the bookmark holds, with its direct formatting. With
/// `\* MERGEFORMAT` the text has the formatting of the stored result, and with
/// `\* CHARFORMAT` that of the field's code. A case switch, such as `\* Upper`, changes the
/// letters. A field whose stored result is the same, and a locked one, keep that result.
fn updated_references<'r>(
    runs: impl Iterator<Item = &'r Run>,
    texts: &HashMap<crate::bookmark::BookmarkKey, Bookmarked>,
) -> UpdatedReferences {
    let read = read_fields(runs);
    let mut updated = UpdatedReferences::default();
    let shown = |field: &&ReadField<'_>| field.result && !field.locked && !field.nested;
    for field in read.iter().filter(shown) {
        let held = text_bookmark(&field.code)
            .and_then(|name| texts.get(&crate::bookmark::BookmarkKey::new(&name)));
        if let Some(held) = held {
            updated.add(field, held);
        }
    }
    updated
}

/// The fields of `runs`, in the order in which they end.
fn read_fields<'r>(runs: impl Iterator<Item = &'r Run>) -> Vec<ReadField<'r>> {
    let mut read: Vec<ReadField<'r>> = Vec::new();
    let mut open: Vec<ReadField<'r>> = Vec::new();
    let mut begun = 0usize;
    for run in runs {
        for item in &run.content {
            match item {
                Content::FieldBegin => {
                    if let Some(outer) = open.last_mut() {
                        outer.nested = true;
                    }
                    open.push(ReadField {
                        index: begun,
                        ..ReadField::default()
                    });
                    begun += 1;
                }
                Content::FieldEnd => read.extend(open.pop()),
                item => {
                    if let Some(field) = open.last_mut() {
                        field.read(run, item);
                    }
                }
            }
        }
    }
    read
}

/// The bookmark whose text the `REF` field of the code `code` shows, or none for another field and
/// for a reference to a number.
fn text_bookmark(code: &str) -> Option<String> {
    match computed_field(code, None)? {
        Content::NumberRef(reference) if reference.kind.is_none() => Some(reference.bookmark),
        _ => None,
    }
}

/// The references to the texts of bookmarks that Word updates, by the order in which the fields
/// begin.
#[derive(Default)]
struct UpdatedReferences {
    /// The runs that each shows in place of its stored result, where they differ.
    runs: BTreeMap<usize, Vec<Run>>,
    /// What each reference to a part of an equation leaves in its paragraph.
    equations: BTreeMap<usize, EquationReference>,
}

impl UpdatedReferences {
    /// Adds the reference `field` to a bookmark that holds `held`.
    fn add(&mut self, field: &ReadField<'_>, held: &Bookmarked) {
        if held.runs.iter().any(|run| run.props.math == Some(true)) {
            let kind = match result_format(&field.code) {
                Some(ResultFormat::Code) if held.letters.is_some() => EquationReference::Letters,
                Some(ResultFormat::Code) => EquationReference::Text,
                Some(ResultFormat::Stored) | None => EquationReference::Equation,
            };
            self.equations.insert(field.index, kind);
        }
        if let Some(runs) = updated_reference(field, held) {
            self.runs.insert(field.index, runs);
        }
    }
}

/// What a reference to a part of an equation leaves in its paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EquationReference {
    /// The part, as an equation of its own.
    Equation,
    /// The letters of a part with a structure, such as a fraction, in the format of the field's
    /// code (`\* CHARFORMAT`).
    Letters,
    /// The text of a part of runs alone, in the format of the field's code.
    Text,
}

/// Sets the paragraphs of `paragraphs` whose only equations are the letters of references as
/// displays, where the target does so ([`LettersReference`]).
fn set_referring_displays(
    reader: &PartReader,
    paragraphs: &mut [&mut Paragraph],
    references: &UpdatedReferences,
) {
    if references.equations.is_empty() {
        return;
    }
    let alignment = reader.math_display().def_jc.to_justification();
    let mut begun = 0usize;
    for paragraph in paragraphs {
        let (letters, equations) =
            referring_letters(&paragraph.runs, &references.equations, &mut begun);
        if !equations && reader.letters_reference().sets_a_display(&letters) {
            std::rc::Rc::make_mut(&mut paragraph.props).set_as_display(alignment);
        }
    }
}

/// For each reference of a paragraph of `runs` that leaves the letters of an equation
/// ([`EquationReference::Letters`]), whether it begins the paragraph, and whether the paragraph
/// holds an equation too. `begun` counts the fields of the story before it, and `references` are
/// by that count.
fn referring_letters(
    runs: &[Run],
    references: &BTreeMap<usize, EquationReference>,
    begun: &mut usize,
) -> (Vec<bool>, bool) {
    let (mut letters, mut equations) = (Vec::new(), false);
    let (mut depth, mut first) = (0usize, true);
    for (run, item) in runs
        .iter()
        .flat_map(|run| run.content.iter().map(move |item| (run, item)))
    {
        match item {
            Content::Bookmark(_) => continue,
            Content::FieldBegin => {
                match references.get(begun) {
                    Some(EquationReference::Letters) if depth == 0 => letters.push(first),
                    Some(EquationReference::Equation) if depth == 0 => equations = true,
                    _ => {}
                }
                *begun += 1;
                depth += 1;
            }
            Content::FieldEnd => depth = depth.saturating_sub(1),
            _ => equations |= depth == 0 && run.props.math == Some(true),
        }
        first = false;
    }
    (letters, equations)
}

/// The runs of the reference `field` to a bookmark that holds `bookmarked`, or none where they are
/// those of its stored result.
fn updated_reference(field: &ReadField<'_>, bookmarked: &Bookmarked) -> Option<Vec<Run>> {
    let held = bookmarked.runs.as_slice();
    let case = text_case(&field.code);
    let in_equation = held.iter().any(|run| run.props.math == Some(true));
    let formatted = |style: &Option<String>, props: &RunProps| {
        let text = bookmarked
            .letters
            .clone()
            .unwrap_or_else(|| text_of_runs(held));
        vec![Run {
            style: style.clone(),
            props: props.clone(),
            content: vec![Content::Text(case.apply(&text))],
            ..Run::default()
        }]
    };
    let shown = match result_format(&field.code) {
        Some(ResultFormat::Stored) => {
            if bookmarked.letters.is_some() {
                return None;
            }
            let (first, _) = field.stored.first()?;
            let text = case.apply(&text_of_runs(held));
            let stored_text: String = field.stored.iter().map(|&(_, t)| t).collect();
            if text == stored_text {
                return None;
            }
            vec![Run {
                style: first.style.clone(),
                props: first.props.clone(),
                content: vec![Content::Text(text)],
                ..Run::default()
            }]
        }
        Some(ResultFormat::Code) => {
            let code = field.kind_run.clone().unwrap_or_default();
            formatted(&code.style, &code.props)
        }
        None if in_equation => held.to_vec(),
        None => in_case(held, case),
    };
    (!same_as_stored(&shown, &field.stored)).then_some(shown)
}

/// Whether `shown` has the same text and formatting as `stored`.
fn same_as_stored(shown: &[Run], stored: &[(&Run, &str)]) -> bool {
    let texts: Option<Vec<(&Run, &str)>> = shown
        .iter()
        .map(|run| match run.content.as_slice() {
            [Content::Text(text)] => Some((run, text.as_str())),
            _ => None,
        })
        .collect();
    texts.is_some_and(|texts| joined(texts.into_iter()) == joined(stored.iter().copied()))
}

/// The runs `held` of text in the case `case`, each with its formatting: a word may go on from one
/// run to the next.
fn in_case(held: &[Run], case: TextCase) -> Vec<Run> {
    let mut runs = held.to_vec();
    let (mut started, mut inside) = (false, false);
    for item in runs.iter_mut().flat_map(|run| &mut run.content) {
        let Content::Text(text) = item else { continue };
        let words = text.chars().any(|ch| !ch.is_whitespace());
        let rest = match case {
            TextCase::FirstCap if started => text.len(),
            TextCase::Caps if inside => text.find(char::is_whitespace).unwrap_or(text.len()),
            _ => 0,
        };
        started |= words;
        inside = text.chars().last().map_or(inside, |ch| !ch.is_whitespace());
        let changed = case.apply(&text.split_off(rest));
        text.push_str(&changed);
    }
    runs
}

/// The text of `runs` by its formatting, with neighbors of the same formatting as one.
fn joined<'r>(
    runs: impl Iterator<Item = (&'r Run, &'r str)>,
) -> Vec<(Option<&'r str>, &'r RunProps, String)> {
    let mut joined: Vec<(Option<&str>, &RunProps, String)> = Vec::new();
    for (run, text) in runs {
        match joined.last_mut() {
            Some((style, props, before))
                if *style == run.style.as_deref() && *props == &run.props =>
            {
                before.push_str(text);
            }
            _ => joined.push((run.style.as_deref(), &run.props, text.to_owned())),
        }
    }
    joined
}

/// `runs` as the text of the hyperlink that the field code `code` makes, if it makes one.
fn linked_runs(mut runs: Vec<Run>, code: &str) -> Vec<Run> {
    if let Some(link) = Hyperlink::of_code(code) {
        let edge = |mark| Run {
            links: vec![mark],
            ..Run::default()
        };
        runs.insert(0, edge(LinkMark::Start(Box::new(link))));
        runs.push(edge(LinkMark::End));
    }
    runs
}

/// The fields that are open at a point of a story.
#[derive(Default)]
struct Fields {
    /// The fields that are open, the innermost last: at most [`MAX_FIELD_DEPTH`].
    open: Vec<Field>,
    /// How many fields are open inside the innermost field of `open` when `open` holds
    /// [`MAX_FIELD_DEPTH`] fields. The reader does not read them as fields
    /// ([`Fields::push_too_deep`]).
    too_deep_open: usize,
    /// How many fields of the story began while [`MAX_FIELD_DEPTH`] fields were open, for the
    /// warning.
    too_deep: u32,
    /// The stored result of each field of the story, by the order in which they begin.
    stored: Vec<String>,
    /// The names of the bookmarks of the story.
    bookmarks: BookmarkNames,
    /// The runs that each reference to a bookmark's text shows in place of its stored result
    /// ([`updated_references`]), by the order in which the fields begin.
    references: BTreeMap<usize, Vec<Run>>,
    /// The characters of the stored results that computed values replaced in the current run.
    stored_characters: usize,
    /// The characters of `MACROBUTTON`/`GOTOBUTTON` field codes that became visible display text
    /// in the current run (leaving `buffer_only.characters`).
    shown_code_characters: usize,
    /// How many fields have begun so far.
    begun: usize,
    /// Which fields Word updates in the story when it prints.
    updates: Updates,
    /// The date and time picture of a `SAVEDATE` or `PRINTDATE` field without its own, or
    /// none where such a field keeps its stored result.
    saved_date: Option<&'static str>,
    /// Whether the run that is being read has `w:rtl`; none for the marker of a simple
    /// field, which is no run of the file.
    run_rtl: Option<bool>,
    /// For the run that is being read, when it shows a page number or page count that Word
    /// computes: the direction of that number, as `w:rtl` of a run says it.
    result_rtl: Option<bool>,
    /// The run that is being read, when it holds a field's code; none for the marker of a
    /// simple field.
    run_code: Option<CodeRun>,
    /// For the run that is being read, when it shows a page number or page count: the format of the
    /// field's code run, from [`Field::value_format`].
    result_format: Option<CodeFormat>,
    /// Whether the run that is being read shows text of the result of a text form field.
    form_text: bool,
    /// The index of the run that is being read, in the order of the story's runs.
    run: usize,
    /// For each check box that shows, the index of the run that holds it and of its field.
    check_boxes: Vec<(usize, usize)>,
    /// The format of the first run of the code of each check box field that has ended, by
    /// the field's index.
    check_box_formats: BTreeMap<usize, CodeFormat>,
    /// The marks of the hyperlinks that start or end in the run that is being read: the result
    /// of a field that links starts at its separator and ends at its end.
    links: Vec<LinkMark>,
    /// The style and properties of the current run for `EQ` instruction chunks; `None` for the
    /// synthetic marker run of `<w:fldSimple>`.
    run_eq_style: Option<(Option<String>, RunProps)>,
    /// Multi-run `EQ` expansions emitted during the current `resolve_run`, paired with the
    /// content index in `run.content` where each expansion belongs.
    eq_inserts: Vec<(usize, Vec<Run>)>,
}

/// The run whose formatting a format switch gives the whole result of a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResultFormat {
    /// The run of the stored result (`\* MERGEFORMAT`).
    Stored,
    /// The run of the code that holds the first letter of the field's kind (`\* CHARFORMAT`).
    Code,
}

/// The arguments of the format switches `\*` of the code `code`, in order.
fn formats(code: &str) -> impl Iterator<Item = &str> {
    let mut words = field_code::words_after_kind(code);
    std::iter::from_fn(move || {
        words.find(|word| FORMAT.is(word))?;
        words.next()
    })
}

/// The run that the code `code` names for its result's formatting; the last switch counts.
fn result_format(code: &str) -> Option<ResultFormat> {
    let named = formats(code).filter_map(|format| {
        if field_code::is_format(format, &[MERGE_FORMAT]) {
            Some(ResultFormat::Stored)
        } else {
            field_code::is_format(format, &[CHAR_FORMAT]).then_some(ResultFormat::Code)
        }
    });
    named.last()
}

/// The case that the code `code` gives its result; the last switch counts.
fn text_case(code: &str) -> TextCase {
    formats(code)
        .filter_map(TextCase::of)
        .last()
        .unwrap_or_default()
}

/// Whether the result of the code `code` keeps the formatting of its stored result.
fn merges_format(code: &str) -> bool {
    result_format(code) == Some(ResultFormat::Stored)
}

/// Whether content shows as it is inside the open fields `open`: it lies in no field's hidden
/// code and in no stored result that a computed value replaces.
fn shows(open: &[Field]) -> bool {
    open.iter().all(|field| {
        matches!(field.state, FieldState::Kept)
            || (matches!(field.state, FieldState::Code) && field.button.in_display())
    })
}

/// An open field.
struct Field {
    code: String,
    /// The code in order, with the values of the fields nested in it.
    parts: Vec<CodePart>,
    /// The order in which the field begins in its story.
    index: usize,
    state: FieldState,
    /// Streaming `MACROBUTTON`/`GOTOBUTTON` display-text parser over this field's code.
    button: field_code::ButtonField,
    /// Whether the field is a check box form field, which shows its box and no result.
    check_box: bool,
    /// The entry that the field shows when it is a drop-down form field.
    drop_down: Option<String>,
    /// The lock flag of this field's start.
    locked: bool,
    /// Whether the first run of the field's code has `w:rtl`; none before the code.
    code_rtl: Option<bool>,
    /// The first run of the field's code; none before the code.
    code_run: Option<CodeRun>,
    /// Whether the field links and its shown result has started, so that its end ends a
    /// hyperlink's text.
    linked: bool,
    /// Styled instruction chunks collected while the field may be an `EQ` field.
    eq_chunks: Vec<StyledChunk>,
    /// Synthetic runs parsed from an `EQ` field at its separator, to emit at its end while
    /// ignoring any stored result.
    eq_runs: Option<Vec<Run>>,
}

enum FieldState {
    /// Before the separator.
    Code,
    /// In the stored result, which is shown.
    Kept,
    /// In the stored result of a computed field, before its first content, which takes the
    /// computed value with that content's run properties.
    Pending(Box<Content>),
    /// In the stored result of a computed field, after the value.
    Replaced,
}

impl Field {
    /// Whether the field is a text form field.
    fn is_form_text(&self) -> bool {
        field_code::kind(&self.code).is_some_and(|kind| kind.eq_ignore_ascii_case(FORM_TEXT))
    }

    /// Whether the field is a drop-down form field (`FORMDROPDOWN`).
    fn is_form_drop_down(&self) -> bool {
        field_code::kind(&self.code).is_some_and(|kind| kind.eq_ignore_ascii_case(FORM_DROP_DOWN))
    }

    /// The format that the computed `value` of the field takes from its code run: for a page
    /// number, page count, `STYLEREF` or `FILENAME` field, when the code has no
    /// `\* MERGEFORMAT`, and for a reference to a number when it has `\* CHARFORMAT`. Word for
    /// Windows lays out and draws the value with the size, face, weight, slant, color and
    /// character style of the code run, and with `\* MERGEFORMAT` with those of the run of the
    /// stored result. A simple field has no code run: its value takes none of these, as from a
    /// code run without properties.
    fn value_format(&self, value: &Content) -> Option<CodeFormat> {
        let formatted = matches!(
            value,
            Content::PageNumber | Content::PageCount | Content::StyleRef(_) | Content::FileName(_)
        ) || (matches!(value, Content::NumberRef(_))
            && result_format(&self.code) == Some(ResultFormat::Code));
        if !formatted || merges_format(&self.code) {
            return None;
        }
        let code = self.code_run.clone().unwrap_or_default();
        Some(CodeFormat::of(&code.props).with_style(code.style))
    }

    /// The state of the field after its separator: a check box or button field shows no stored
    /// result, a computed field waits for its value's place, and any other field keeps its stored
    /// result.
    fn result_state(&self, value: Option<Content>) -> FieldState {
        if self.check_box || self.button.is_button() {
            FieldState::Replaced
        } else {
            value.map_or(FieldState::Kept, |value| {
                FieldState::Pending(Box::new(value))
            })
        }
    }

    /// The value of the field when layout computes it, with the field's stored result of
    /// `stored` where the value keeps it, such as a date's. `updates` says which fields Word
    /// updates in the story, `saved` is the picture of a save or print date without its own
    /// ([`computed_field`]), and `bookmarks` holds the names of the story's bookmarks. Call it
    /// once, when the field's code ends: the value of an `IF` field takes the parts of the
    /// code, which nothing reads after the code.
    fn take_value(
        &mut self,
        stored: &[String],
        (updates, saved): (Updates, Option<&str>),
        bookmarks: &BookmarkNames,
    ) -> Option<Content> {
        if let Some(entry) = self.drop_down.take()
            && self.is_form_drop_down()
        {
            return Some(Content::Text(entry));
        }
        let mut value = computed_field(&self.code, saved)?;
        if let Content::NumberRef(field) = &value {
            // A field of text keeps its stored result unless its bookmark is missing, where
            // Word shows its error text instead.
            let text_shown = field.kind.is_none() && bookmarks.contains(&field.bookmark);
            if text_shown || self.locked || updates != Updates::References {
                return None;
            }
        }
        if self.locked && matches!(value, Content::StyleRef(_)) {
            return None;
        }
        // A locked `FILENAME` field, or one that the story does not update, shows its stored
        // result, or nothing where it has none.
        if matches!(value, Content::FileName(_)) && (self.locked || !updates.updates_file_name()) {
            return None;
        }
        let stored = || stored.get(self.index).cloned().unwrap_or_default();
        match &mut value {
            Content::Date(date) => date.stored = stored(),
            Content::DocProperty(property) => property.stored = stored(),
            Content::FileName(file_name) => file_name.stored = stored(),
            Content::StyleRef(style_ref) => style_ref.stored = stored(),
            Content::PageRef(page_ref) => {
                page_ref.stored = stored();
                page_ref.code.clone_from(&self.code_run);
            }
            Content::NumberRef(reference) => {
                reference.stored = stored();
                reference.code.clone_from(&self.code_run);
            }
            Content::If(field_if) => {
                field_if.parts = std::mem::take(&mut self.parts);
                field_if.stored = stored();
            }
            _ => {}
        }
        Some(value)
    }
}

fn record_eq_chunk(
    field: &mut Field,
    code: &str,
    run_eq_style: Option<&(Option<String>, RunProps)>,
) {
    if eq_field::may_be_eq(&field.code, code) {
        let (style, props) = run_eq_style
            .cloned()
            .unwrap_or_else(|| (None, RunProps::default()));
        field.eq_chunks.push(StyledChunk {
            text: code.to_owned(),
            style,
            props,
        });
    } else {
        field.eq_chunks.clear();
    }
}

impl Fields {
    /// The marks of the open fields in Word's text: the start of each, and the separator of
    /// each that is in its result.
    fn open_marks(&self) -> usize {
        self.open
            .iter()
            .map(|field| match field.state {
                FieldState::Code => TEXT_BUFFER_MARK_LENGTH,
                FieldState::Kept | FieldState::Pending(_) | FieldState::Replaced => {
                    2 * TEXT_BUFFER_MARK_LENGTH
                }
            })
            .sum()
    }

    /// The innermost open field that is still in its hidden code (not button display text).
    fn coding(&mut self) -> Option<&mut Field> {
        self.open
            .iter_mut()
            .rev()
            .find(|field| matches!(field.state, FieldState::Code) && !field.button.in_display())
    }

    fn push(&mut self, item: Content, out: &mut Vec<Content>) {
        let begins_too_deep =
            matches!(item, Content::FieldBegin) && self.open.len() >= MAX_FIELD_DEPTH;
        if begins_too_deep || self.too_deep_open > 0 {
            self.push_too_deep(item, out);
            return;
        }
        match item {
            Content::FieldBegin => {
                if let Some(parent) = self
                    .open
                    .last_mut()
                    .filter(|f| matches!(f.state, FieldState::Code))
                {
                    parent.button.enter_display();
                }
                self.open.push(Field {
                    code: String::new(),
                    parts: Vec::new(),
                    index: self.begun,
                    state: FieldState::Code,
                    button: field_code::ButtonField::default(),
                    check_box: false,
                    drop_down: None,
                    locked: false,
                    code_rtl: None,
                    code_run: None,
                    linked: false,
                    eq_chunks: Vec::new(),
                    eq_runs: None,
                });
                self.begun += 1;
            }
            Content::FieldLock => {
                self.lock();
            }
            Content::FieldCode(code) => self.code(code, out),
            Content::CheckBox(_) => self.check_box(item, out),
            Content::DropDown(entry) => {
                if let Some(field) = self.open.last_mut() {
                    field.drop_down = Some(entry);
                }
            }
            Content::FieldSeparate => self.separate(out),
            Content::FieldEnd => self.end(out),
            other => self.result(other, out),
        }
    }

    /// Takes an item of a field that begins while [`MAX_FIELD_DEPTH`] fields are open, or of a
    /// field inside one. The reader does not read such a field as a field: it leaves out its
    /// marks and the text of its code, and reads its other content, such as its stored result,
    /// as content of the field around it.
    fn push_too_deep(&mut self, item: Content, out: &mut Vec<Content>) {
        match item {
            Content::FieldBegin => {
                self.too_deep_open += 1;
                self.too_deep = self.too_deep.saturating_add(1);
                // The field keeps its place in the order of the story's fields, by which the
                // later fields find their stored results.
                self.begun += 1;
            }
            Content::FieldEnd => self.too_deep_open = self.too_deep_open.saturating_sub(1),
            Content::FieldLock
            | Content::DropDown(_)
            | Content::FieldCode(_)
            | Content::FieldSeparate => {}
            other => self.result(other, out),
        }
    }

    /// Adds the text of a field code to the innermost open field when that field is in its
    /// code, or to the code of an outer field. For `MACROBUTTON` and `GOTOBUTTON`, the display
    /// text after argument 1 emits directly into the current run so each code run keeps its own
    /// formatting.
    fn code(&mut self, code: String, out: &mut Vec<Content>) {
        let in_own_code = self
            .open
            .last()
            .is_some_and(|field| matches!(field.state, FieldState::Code));
        if in_own_code {
            let run_rtl = self.run_rtl;
            let Some(field) = self.open.last_mut() else {
                return;
            };
            field.code_rtl = field.code_rtl.or(run_rtl);
            if field.code_run.is_none() || (field.code.trim().is_empty() && !code.trim().is_empty())
            {
                field.code_run.clone_from(&self.run_code);
            }
            record_eq_chunk(field, &code, self.run_eq_style.as_ref());
            let display = field.button.push(&code).map(std::borrow::Cow::into_owned);
            field.code.push_str(&code);
            field.parts.push(CodePart::Text(code));
            if let Some(text) = display {
                self.emit_button_display(text, out);
            }
        } else if self
            .open
            .iter()
            .any(|f| matches!(f.state, FieldState::Code))
        {
            // Some files write the stored result of a field nested in a code (including inside
            // `MACROBUTTON`/`GOTOBUTTON` display text) as instruction text.
            let len = code.encode_utf16().count();
            let before = out.len();
            self.result(Content::Text(code), out);
            if !self.in_code() && out.len() > before {
                self.shown_code_characters += len;
            }
        }
    }

    fn emit_button_display(&mut self, text: String, out: &mut Vec<Content>) {
        let Some((field, outer)) = self.open.split_last_mut() else {
            return;
        };
        if shows(outer) {
            if field.button.take_first_mark() {
                out.push(Content::FieldMark);
            }
            self.shown_code_characters += text.encode_utf16().count();
            out.push(Content::Text(text));
        } else if let Some(outer_coding) = outer
            .iter_mut()
            .rev()
            .find(|f| matches!(f.state, FieldState::Code) && !f.button.in_display())
        {
            outer_coding.parts.push(CodePart::Text(text));
        }
    }

    /// Ends the code of the innermost field: it keeps its stored result or waits for its
    /// computed value's place.
    fn separate(&mut self, out: &mut Vec<Content>) {
        // An `IF` field with a stored result shows that result, except in a header or
        // footer. Where Word updates only the fields without a stored result, every
        // field with one shows it.
        let updates = self.updates;
        if let Some(field) = self.open.last_mut() {
            if let Some(runs) = self.references.remove(&field.index) {
                // The reference depends on the bookmark's text, which another block may hold.
                self.bookmarks.asked.set(true);
                field.eq_runs = Some(linked_runs(runs, &field.code));
                field.state = FieldState::Replaced;
            } else if !field.eq_chunks.is_empty()
                && let Some(runs) = eq_field::parse_eq_runs(&field.eq_chunks)
            {
                field.eq_runs = Some(runs);
                field.state = FieldState::Replaced;
            } else {
                let stored = self
                    .stored
                    .get(field.index)
                    .is_some_and(|text| !text.is_empty());
                if field.button.is_button() && stored {
                    self.stored_characters += self
                        .stored
                        .get(field.index)
                        .map_or(0, |text| text.encode_utf16().count());
                }
                let value = field
                    .take_value(&self.stored, (updates, self.saved_date), &self.bookmarks)
                    .filter(|value| updates.updates(value, stored));
                field.state = field.result_state(value);
            }
        }
        // A field result that the story shows, stored or computed, starts a text
        // object.
        // The shown result of a field that links is a hyperlink's text.
        if let Some((field, outer)) = self.open.split_last_mut()
            && matches!(field.state, FieldState::Kept | FieldState::Pending(_))
            && shows(outer)
        {
            out.push(Content::FieldMark);
            if let Some(link) = Hyperlink::of_code(&field.code) {
                field.linked = true;
                self.links.push(LinkMark::Start(Box::new(link)));
            }
        }
    }

    /// Ends the innermost field and shows a computed value that has not taken its place yet.
    fn end(&mut self, out: &mut Vec<Content>) {
        let ended = self.open.pop();
        if let Some(field) = ended.as_ref().filter(|field| field.check_box)
            && let Some(code) = &field.code_run
        {
            self.check_box_formats
                .insert(field.index, CodeFormat::of(&code.props).with_own_color());
        }
        let shown = shows(&self.open);
        let mut linked = false;
        if let Some(field) = ended {
            linked = field.linked;
            linked |= self.show_value(field, shown, out);
        }
        if linked {
            self.links.push(LinkMark::End);
        }
        // The text after a field's end starts a text object.
        if shown {
            out.push(Content::FieldMark);
        }
    }

    /// Shows the computed value of `field`, which has just ended, when the value has not taken
    /// its place yet: a field without a separator, or with an empty result, still shows its
    /// value. In the code of another field, the value becomes part of that code. `shown` says
    /// whether the content around the field shows. It says whether the value of a field
    /// without a separator starts a hyperlink's text, which the field's end ends.
    fn take_eq_runs(&mut self, field: &mut Field, shown: bool, out: &mut Vec<Content>) -> bool {
        let eq_runs = field.eq_runs.take().or_else(|| {
            (matches!(field.state, FieldState::Code) && !field.eq_chunks.is_empty())
                .then(|| eq_field::parse_eq_runs(&field.eq_chunks))
                .flatten()
        });
        let Some(eq_runs) = eq_runs else {
            return false;
        };
        if shown && self.coding().is_none() {
            out.push(Content::FieldMark);
            self.eq_inserts.push((out.len(), eq_runs));
        }
        true
    }

    fn show_value(&mut self, mut field: Field, shown: bool, out: &mut Vec<Content>) -> bool {
        if self.take_eq_runs(&mut field, shown, out) {
            return false;
        }
        let without_separator = matches!(field.state, FieldState::Code);
        let value = match std::mem::replace(&mut field.state, FieldState::Replaced) {
            FieldState::Code => field.take_value(
                &self.stored,
                (self.updates, self.saved_date),
                &self.bookmarks,
            ),
            FieldState::Pending(value) => Some(*value),
            FieldState::Kept | FieldState::Replaced => None,
        };
        let Some(value) = value else {
            return false;
        };
        let value_format = field.value_format(&value);
        if let Some(outer) = self.coding() {
            outer.parts.push(CodePart::Field(value));
            return false;
        }
        let direction = self.updates.result_direction(&value, field.code_rtl);
        self.result_rtl = direction.or(self.result_rtl);
        self.result_format = value_format.or(self.result_format.take());
        // The value of a field without a separator is its result, which starts a text object,
        // and a hyperlink's text when the field links.
        let mut linked = false;
        if without_separator && shown {
            out.push(Content::FieldMark);
            if let Some(link) = Hyperlink::of_code(&field.code) {
                self.links.push(LinkMark::Start(Box::new(link)));
                linked = true;
            }
        }
        if field.is_form_drop_down() && matches!(value, Content::Text(_)) {
            out.push(Content::DropDownMark(DropDownMark::Start));
            out.push(value);
            out.push(Content::DropDownMark(DropDownMark::End));
        } else {
            out.push(value);
        }
        linked
    }

    /// Retains the lock of the innermost field.
    fn lock(&mut self) {
        if let Some(field) = self.open.last_mut() {
            field.locked = true;
        }
    }

    /// Shows the box of a check box form field in the run that starts the field, unless the
    /// field lies in the code of another field, and marks the field.
    fn check_box(&mut self, item: Content, out: &mut Vec<Content>) {
        let nested = self
            .open
            .iter()
            .rev()
            .skip(1)
            .any(|field| matches!(field.state, FieldState::Code));
        if let Some(field) = self.open.last_mut() {
            field.check_box = true;
            if !nested {
                self.check_boxes.push((self.run, field.index));
                out.push(item);
            }
        }
    }

    /// Whether content now lies in the hidden code of an open field, before its separator (and
    /// not in the display text of a `MACROBUTTON` or `GOTOBUTTON` field).
    fn in_code(&self) -> bool {
        self.open
            .iter()
            .any(|field| matches!(field.state, FieldState::Code) && !field.button.in_display())
    }

    fn enter_button_display_for_non_text(&mut self, item: &Content) {
        if !matches!(item, Content::Text(_))
            && let Some(last) = self
                .open
                .last_mut()
                .filter(|f| matches!(f.state, FieldState::Code))
        {
            last.button.enter_display();
        }
    }

    /// Shows content of a stored result, or replaces it with a computed value. Content in the
    /// code of a field shows nothing, and its text, such as a non-breaking hyphen in a switch,
    /// belongs to the code.
    fn result(&mut self, item: Content, out: &mut Vec<Content>) {
        // A bookmark keeps its place, also in a field's code or in a result that a computed
        // value replaces.
        if matches!(item, Content::Bookmark(_)) {
            out.push(item);
            return;
        }
        self.enter_button_display_for_non_text(&item);
        if self.in_code() {
            self.code_content(item, out);
            return;
        }
        let updates = self.updates;
        let replacing = self
            .open
            .iter_mut()
            .find(|f| matches!(f.state, FieldState::Pending(_) | FieldState::Replaced));
        let Some(field) = replacing else {
            if matches!(item, Content::Text(_)) && self.open.iter().any(Field::is_form_text) {
                self.form_text = true;
            }
            out.push(item);
            return;
        };
        if let FieldState::Pending(value) =
            std::mem::replace(&mut field.state, FieldState::Replaced)
        {
            self.stored_characters += self
                .stored
                .get(field.index)
                .map_or(0, |text| text.encode_utf16().count());
            let direction = updates.result_direction(&value, field.code_rtl);
            self.result_rtl = direction.or(self.result_rtl);
            self.result_format = field.value_format(&value).or(self.result_format.take());
            if field.is_form_drop_down() && matches!(*value, Content::Text(_)) {
                out.push(Content::DropDownMark(DropDownMark::Start));
                out.push(*value);
                out.push(Content::DropDownMark(DropDownMark::End));
            } else {
                out.push(*value);
            }
        }
    }

    /// Takes content that lies in the code of a field. Text of the code itself joins the
    /// code. Inside the stored result of a field nested in the code, the stored text, or the
    /// computed value in its place, becomes part of the outer code.
    fn code_content(&mut self, item: Content, out: &mut Vec<Content>) {
        let Some(last) = self.open.last_mut() else {
            return;
        };
        let part = match &mut last.state {
            FieldState::Code => {
                if let Content::Text(text) = item {
                    self.code(text, out);
                }
                return;
            }
            FieldState::Kept => match item {
                Content::Text(text) => CodePart::Text(text),
                _ => return,
            },
            FieldState::Pending(_) => {
                let FieldState::Pending(value) =
                    std::mem::replace(&mut last.state, FieldState::Replaced)
                else {
                    return;
                };
                CodePart::Field(*value)
            }
            FieldState::Replaced => return,
        };
        if let Some(field) = self.coding() {
            field.parts.push(part);
        }
    }
}
