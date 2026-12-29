//! Word's objects on a document editor.

use std::collections::BTreeMap;

use f_office_docs::editor::{
    DocumentEditor, RangeError, RangeId, RangeSide, SourceHost, TriState, Utf16Range,
};
use f_office_macros::{
    Effect, HandleTable, Host, HostError, HostHandle, HostValue, InvokeKind, NamedArgument,
    SessionOptions, TypeLibraries,
};

use crate::arguments::{
    Arguments, UNDEFINED, half_points, is_toggle, place, side, switch, text, underline,
    underline_number,
};
use crate::members::{Action, Class, Member, find};

/// `wdUndefined` as a font's size, which is a `Single`.
const UNDEFINED_SIZE: f32 = 9_999_999.0;

/// An object that a macro holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Object {
    Application,
    Document,
    Selection,
    Range(RangeId),
    /// The font of a range, which follows the range as the macro moves it.
    Font(RangeId),
    /// The paragraphs that a range touches.
    Paragraphs(RangeId),
    /// The paragraph that holds an empty range.
    Paragraph(RangeId),
}

impl Object {
    const fn class(self) -> Class {
        match self {
            Self::Application => Class::Application,
            Self::Document => Class::Document,
            Self::Selection => Class::Selection,
            Self::Range(_) => Class::Range,
            Self::Font(_) => Class::Font,
            Self::Paragraphs(_) => Class::Paragraphs,
            Self::Paragraph(_) => Class::Paragraph,
        }
    }

    /// The range of the document that the object needs.
    const fn range(self) -> Option<RangeId> {
        match self {
            Self::Range(range)
            | Self::Font(range)
            | Self::Paragraphs(range)
            | Self::Paragraph(range) => Some(range),
            Self::Application | Self::Document | Self::Selection => None,
        }
    }
}

/// The objects of Word that a macro sees, on the document of `editor` (**Word host**). Its roots
/// are `Application`, `ActiveDocument`, `ThisDocument`, which is the same object, and
/// `Selection`. When the host is dropped, the editor holds none of the macro's ranges any more.
#[derive(Debug)]
pub struct WordHost<'e, S: SourceHost> {
    editor: &'e mut DocumentEditor<S>,
    objects: HandleTable<Object>,
    application: HostHandle,
    document: HostHandle,
    selection: HostHandle,
    /// The objects of the macro that need each range of the editor.
    ranges: BTreeMap<RangeId, usize>,
    closed: bool,
}

impl<'e, S: SourceHost> WordHost<'e, S> {
    /// The objects of the document of `editor`, for the macro session `session_id`.
    #[must_use]
    pub fn new(editor: &'e mut DocumentEditor<S>, session_id: u64) -> Self {
        let mut objects = HandleTable::new(session_id);
        Self {
            editor,
            application: objects.insert(Object::Application),
            document: objects.insert(Object::Document),
            selection: objects.insert(Object::Selection),
            objects,
            ranges: BTreeMap::new(),
            closed: false,
        }
    }

    /// What a macro session on this host starts from. Its policy is still the default, under
    /// which no macro runs. It names no document module, because a project can give that module
    /// any name. A session that raises events adds the module's own name with
    /// [`Self::document`].
    #[must_use]
    pub fn session_options(&self) -> SessionOptions {
        let roots = ["Application", "ActiveDocument", "ThisDocument", "Selection"];
        SessionOptions {
            libraries: TypeLibraries::Word,
            session_id: self.objects.session_id(),
            roots: roots.map(str::to_owned).to_vec(),
            ..SessionOptions::default()
        }
    }

    /// The document of the host, as the source of the events that a macro handles.
    #[must_use]
    pub const fn document(&self) -> HostHandle {
        self.document
    }

    /// The editor of the document.
    #[must_use]
    pub const fn editor(&self) -> &DocumentEditor<S> {
        self.editor
    }

    /// Whether the macro closed the document without a save. The editor still has the document,
    /// with the macro's edits, which Word would have dropped.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    /// The use of `member` of the object `receiver`.
    fn member(
        &self,
        receiver: HostHandle,
        member: &str,
        kind: InvokeKind,
    ) -> Result<(Object, &'static Member), HostError> {
        let object = *self.objects.get(receiver)?;
        Ok((object, find(object.class(), member, kind)?))
    }

    /// Refuses the use of an object of a closed document. Word says of its ranges that they were
    /// deleted, which a macro can handle; what it says of the others is not known.
    fn check_open(&self, object: Object) -> Result<(), HostError> {
        match object {
            _ if !self.closed => Ok(()),
            Object::Range(_) | Object::Font(_) => Err(vba(5825, "Object has been deleted.")),
            _ => Err(HostError::StaleHandle),
        }
    }

    fn act(
        &mut self,
        object: Object,
        member: &Member,
        arguments: &Arguments,
    ) -> Result<HostValue, HostError> {
        match member.action {
            Action::ActiveDocument => Ok(HostValue::Object(self.document)),
            Action::Selection => Ok(HostValue::Object(self.selection)),
            Action::IsReadOnly => Ok(HostValue::Bool(self.editor.is_read_only())),
            Action::DocumentRange => self.document_range(arguments),
            Action::Content => self.whole(),
            Action::Close => self.close(arguments),
            Action::SelectionRange => {
                let bounds = self.editor.selection_bounds().map_err(error)?;
                self.range(bounds)
            }
            Action::Select => {
                let bounds = bounds("Selection.SetRange", arguments)?;
                self.editor.select(bounds).map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::Start => long(self.bounds_of(object)?.start),
            Action::End => long(self.bounds_of(object)?.end),
            Action::Paragraphs => self.paragraphs(object, arguments.at(0)),
            action => {
                let range = object.range().ok_or(HostError::StaleHandle)?;
                self.act_on_range(range, action, arguments)
            }
        }
    }

    /// Does `action`, an action of `range` or of its font, with `arguments`.
    fn act_on_range(
        &mut self,
        range: RangeId,
        action: Action,
        arguments: &Arguments,
    ) -> Result<HostValue, HostError> {
        let value = arguments.at(0);
        match action {
            Action::SetText => {
                let text = text("Range.Text", value)?;
                self.editor.set_range_text(range, &text).map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::Count
            | Action::Item
            | Action::Last
            | Action::Items
            | Action::ParagraphRange => self.act_on_paragraphs(range, action, value),
            Action::Underline
            | Action::SetUnderline
            | Action::Size
            | Action::SetSize
            | Action::Name
            | Action::SetName => self.act_on_font(range, action, value),
            Action::SetBold => {
                let bold = self.switch_of("Font.Bold", value, range, DocumentEditor::range_bold)?;
                self.editor.set_range_bold(range, bold).map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::SetItalic => {
                let italic =
                    self.switch_of("Font.Italic", value, range, DocumentEditor::range_italic)?;
                self.editor.set_range_italic(range, italic).map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::Bold => self.editor.range_bold(range).map(state).map_err(error),
            Action::Italic => self.editor.range_italic(range).map(state).map_err(error),
            Action::Font => Ok(self.hold(Object::Font(range))),
            Action::InsertBefore => {
                self.insert(range, RangeSide::Start, &text("Range.InsertBefore", value)?)
            }
            Action::InsertAfter => {
                self.insert(range, RangeSide::End, &text("Range.InsertAfter", value)?)
            }
            Action::InsertParagraphBefore => self.insert(range, RangeSide::Start, "\r"),
            Action::InsertParagraphAfter => self.insert(range, RangeSide::End, "\r"),
            Action::Duplicate => {
                let copy = self.editor.duplicate_range(range).map_err(error)?;
                Ok(self.hold(Object::Range(copy)))
            }
            Action::Collapse => {
                let side = side("Range.Collapse", value)?;
                self.editor.collapse_range(range, side).map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::Move => {
                let [start, end] = [arguments.at(0), arguments.at(1)]
                    .map(|value| place("Range.SetRange", value).map(Option::unwrap_or_default));
                self.move_to(range, start?, end?)
            }
            Action::SetStart => {
                let start = place("Range.Start", value)?.unwrap_or_default();
                let end = self.editor.range_bounds(range).map_err(error)?.end;
                self.move_to(range, start, end.max(start))
            }
            Action::SetEnd => {
                let end = place("Range.End", value)?.unwrap_or_default();
                let start = self.editor.range_bounds(range).map_err(error)?.start;
                self.move_to(range, start.min(end), end)
            }
            Action::IsEqual | Action::IsInside => {
                let one = self.editor.range_bounds(range).map_err(error)?;
                let other = self.other_range(value)?;
                // Word has an empty range at the end of another range not in it.
                let is_inside = other.start <= one.start
                    && one.end <= other.end
                    && (one.start < other.end || one == other);
                Ok(HostValue::Bool(match action {
                    Action::IsEqual => one == other,
                    _ => is_inside,
                }))
            }
            _ => {
                let units = self.editor.range_text(range).map_err(error)?;
                Ok(HostValue::Text(String::from_utf16_lossy(&units)))
            }
        }
    }

    /// Does `action`, a use of the underline, the size or the name of the font of `range`, with
    /// the new value `value`.
    fn act_on_font(
        &mut self,
        range: RangeId,
        action: Action,
        value: &HostValue,
    ) -> Result<HostValue, HostError> {
        match action {
            Action::SetUnderline => {
                let underline = underline("Font.Underline", value)?;
                self.editor
                    .set_range_underline(range, underline)
                    .map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::SetSize => {
                let size = half_points("Font.Size", value)?;
                self.editor
                    .set_range_font_size(range, size)
                    .map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::SetName => {
                let name = text("Font.Name", value)?;
                self.editor.set_range_font(range, &name).map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::Underline => {
                let underline = self.editor.range_underline(range).map_err(error)?;
                let number = underline.map_or(Some(UNDEFINED), underline_number);
                number.map(HostValue::Long).ok_or_else(|| {
                    HostError::InvalidArguments("the underline has no number".to_owned())
                })
            }
            Action::Size => match self.editor.range_font_size(range).map_err(error)? {
                None => Ok(HostValue::Single(UNDEFINED_SIZE)),
                Some(half_points) => u16::try_from(half_points)
                    .map(|half_points| HostValue::Single(f32::from(half_points) / 2.0))
                    .map_err(|_| {
                        HostError::InvalidArguments("the font is larger than Word's".to_owned())
                    }),
            },
            _ => self.font_name(range),
        }
    }

    /// The name of the font of `range`, which is empty when it differs inside the range. Text
    /// that names no font ends the macro, as the name that Word gives it is not known.
    fn font_name(&mut self, range: RangeId) -> Result<HostValue, HostError> {
        if let Some(name) = self.editor.range_font(range).map_err(error)? {
            return Ok(HostValue::Text(name));
        }
        self.at_first_unit(range, DocumentEditor::range_font)?
            .map(|_| HostValue::Text(String::new()))
            .ok_or_else(|| HostError::InvalidArguments("the text names no font".to_owned()))
    }

    /// `Paragraphs` of `object`: the paragraphs that it touches, or with the index `index` one
    /// of them.
    fn paragraphs(&mut self, object: Object, index: &HostValue) -> Result<HostValue, HostError> {
        let range = match object.range() {
            Some(range) => self.editor.duplicate_range(range),
            None => self
                .editor
                .text_units()
                .and_then(|end| self.editor.track_range(Utf16Range { start: 0, end })),
        }
        .map_err(error)?;
        if *index == HostValue::Missing {
            return Ok(self.hold(Object::Paragraphs(range)));
        }
        let item = self.act_on_paragraphs(range, Action::Item, index);
        self.editor.release_range(range);
        item
    }

    /// Does `action`, a use of the paragraphs that `range` touches, with the index `index`.
    fn act_on_paragraphs(
        &mut self,
        range: RangeId,
        action: Action,
        index: &HostValue,
    ) -> Result<HostValue, HostError> {
        let paragraphs = self.editor.range_paragraphs(range).map_err(error)?;
        let one = match action {
            Action::Count => return long(paragraphs.len()),
            Action::Items => {
                let items = paragraphs.into_iter().map(|bounds| self.paragraph(bounds));
                return items.collect::<Result<_, _>>().map(HostValue::Array);
            }
            Action::Item => place("Paragraphs.Item", index)?
                .and_then(|number| number.checked_sub(1))
                .and_then(|index| paragraphs.get(index)),
            _ => paragraphs.last(),
        };
        let bounds = *one.ok_or_else(|| {
            vba(
                5941,
                "The requested member of the collection does not exist.",
            )
        })?;
        match action {
            Action::ParagraphRange => self.range(bounds),
            _ => self.paragraph(bounds),
        }
    }

    /// A new object of the paragraph at `bounds`.
    fn paragraph(&mut self, bounds: Utf16Range) -> Result<HostValue, HostError> {
        let start = Utf16Range {
            end: bounds.start,
            ..bounds
        };
        let range = self.editor.track_range(start).map_err(error)?;
        Ok(self.hold(Object::Paragraph(range)))
    }

    /// Puts `text` in at the `side` of `range`, which then holds it too.
    fn insert(
        &mut self,
        range: RangeId,
        side: RangeSide,
        text: &str,
    ) -> Result<HostValue, HostError> {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        self.editor
            .insert_at_range(range, side, &text)
            .map_err(|reason| match reason {
                RangeError::Protected => vba(
                    4605,
                    "This method or property is not available because the document is locked for \
                     editing.",
                ),
                other => error(other),
            })?;
        Ok(HostValue::Empty)
    }

    /// Moves `range` to the text from `start` to `end`. As in Word, the lower place is the start,
    /// a place past the text is its end, and a range does not start there but before the end of
    /// the last paragraph.
    fn move_to(
        &mut self,
        range: RangeId,
        start: usize,
        end: usize,
    ) -> Result<HostValue, HostError> {
        let [start, end] = [start.min(end), start.max(end)];
        let moved = match self.editor.move_range(range, Utf16Range { start, end }) {
            Err(RangeError::OutOfRange) => {
                let units = self.editor.text_units().map_err(error)?;
                let bounds = if start < units {
                    Utf16Range { start, end: units }
                } else {
                    let last = units.saturating_sub(1);
                    Utf16Range {
                        start: last,
                        end: last,
                    }
                };
                self.editor.move_range(range, bounds)
            }
            moved => moved,
        };
        moved.map_err(error)?;
        Ok(HostValue::Empty)
    }

    /// The switch that `value` gives for `what`, where `wdToggle` is the other state than that
    /// of the first character of `range`, which `state` reads.
    fn switch_of(
        &mut self,
        what: &str,
        value: &HostValue,
        range: RangeId,
        state: fn(&DocumentEditor<S>, RangeId) -> Result<TriState, RangeError>,
    ) -> Result<bool, HostError> {
        if !is_toggle(value) {
            return switch(what, value);
        }
        Ok(self.at_first_unit(range, state)? != TriState::On)
    }

    /// What `read` reads of the first character of `range`.
    fn at_first_unit<V>(
        &mut self,
        range: RangeId,
        read: fn(&DocumentEditor<S>, RangeId) -> Result<V, RangeError>,
    ) -> Result<V, HostError> {
        let start = self.editor.range_bounds(range).map_err(error)?.start;
        let first = Utf16Range {
            start,
            end: start + 1,
        };
        let first = self.editor.track_range(first).map_err(error)?;
        let value = read(self.editor, first);
        self.editor.release_range(first);
        value.map_err(error)
    }

    /// Where the range that a macro gives as the argument `value` lies.
    fn other_range(&self, value: &HostValue) -> Result<Utf16Range, HostError> {
        if let HostValue::Object(handle) = value
            && let Object::Range(range) = *self.objects.get(*handle)?
        {
            return self.editor.range_bounds(range).map_err(error);
        }
        Err(HostError::InvalidArguments(
            "a range compares with a Range object only".to_owned(),
        ))
    }

    /// `Document.Range`: the text between two places, or without places the whole document.
    fn document_range(&mut self, arguments: &Arguments) -> Result<HostValue, HostError> {
        if arguments.are_missing_from(0) {
            return self.whole();
        }
        self.range(bounds("Document.Range", arguments)?)
    }

    /// The whole text of the document, with the end of its last paragraph.
    fn whole(&mut self) -> Result<HostValue, HostError> {
        let end = self.editor.text_units().map_err(error)?;
        self.range(Utf16Range { start: 0, end })
    }

    fn close(&mut self, arguments: &Arguments) -> Result<HostValue, HostError> {
        let drops_edits = matches!(switch("Document.Close", arguments.at(0)), Ok(false));
        if !drops_edits || !arguments.are_missing_from(1) {
            return Err(HostError::InvalidArguments(
                "Document.Close takes wdDoNotSaveChanges only".to_owned(),
            ));
        }
        self.closed = true;
        Ok(HostValue::Empty)
    }

    /// A new range object at `bounds`.
    fn range(&mut self, bounds: Utf16Range) -> Result<HostValue, HostError> {
        let range = self.editor.track_range(bounds).map_err(error)?;
        Ok(self.hold(Object::Range(range)))
    }

    /// Where the selection or the range `object` lies.
    fn bounds_of(&self, object: Object) -> Result<Utf16Range, HostError> {
        match object.range() {
            Some(range) => self.editor.range_bounds(range),
            None => self.editor.selection_bounds(),
        }
        .map_err(error)
    }

    /// Gives `object` to the macro, and keeps its range while the macro holds it.
    fn hold(&mut self, object: Object) -> HostValue {
        if let Some(range) = object.range() {
            *self.ranges.entry(range).or_default() += 1;
        }
        HostValue::Object(self.objects.insert(object))
    }

    /// Notes that the macro holds `object` no longer. The last object of a range takes the range
    /// with it.
    fn let_go(&mut self, object: Object) {
        let Some(range) = object.range() else {
            return;
        };
        let Some(holders) = self.ranges.get_mut(&range) else {
            return;
        };
        *holders -= 1;
        if *holders == 0 {
            self.ranges.remove(&range);
            self.editor.release_range(range);
        }
    }
}

impl<S: SourceHost> Host for WordHost<'_, S> {
    fn get_root(&mut self, name: &str) -> Result<HostHandle, HostError> {
        let (handle, object) = match name.to_ascii_lowercase().as_str() {
            "application" => return Ok(self.application),
            "activedocument" | "thisdocument" => (self.document, Object::Document),
            "selection" => (self.selection, Object::Selection),
            _ => return Err(HostError::UnknownRoot(name.to_owned())),
        };
        self.check_open(object)?;
        Ok(handle)
    }

    /// The effect of a member that the host knows. For another the host does nothing, and
    /// [`Self::invoke`] says that it does not know it.
    fn effect(&self, receiver: HostHandle, member: &str, kind: InvokeKind) -> Effect {
        self.member(receiver, member, kind)
            .map_or(Effect::Read, |(_, member)| member.effect)
    }

    fn invoke(
        &mut self,
        receiver: HostHandle,
        member: &str,
        kind: InvokeKind,
        arguments: &[HostValue],
    ) -> Result<HostValue, HostError> {
        self.invoke_named(receiver, member, kind, arguments, &[])
    }

    fn invoke_named(
        &mut self,
        receiver: HostHandle,
        name: &str,
        kind: InvokeKind,
        arguments: &[HostValue],
        named: &[NamedArgument],
    ) -> Result<HostValue, HostError> {
        let (object, member) = self.member(receiver, name, kind)?;
        self.check_open(object)?;
        let arguments = Arguments::new(name, member.parameters, arguments, named)?;
        self.act(object, member, &arguments)
    }

    fn release_handle(&mut self, handle: HostHandle) {
        if [self.application, self.document, self.selection].contains(&handle) {
            return;
        }
        if let Some(object) = self.objects.remove(handle) {
            self.let_go(object);
        }
    }
}

impl<S: SourceHost> Drop for WordHost<'_, S> {
    fn drop(&mut self) {
        for range in self.ranges.keys() {
            self.editor.release_range(*range);
        }
    }
}

/// The two places that the first two of `arguments` give to `what`.
fn bounds(what: &str, arguments: &Arguments) -> Result<Utf16Range, HostError> {
    let places = [arguments.at(0), arguments.at(1)].map(|value| place(what, value));
    match places {
        [Ok(Some(start)), Ok(Some(end))] => Ok(Utf16Range { start, end }),
        [Err(refused), _] | [_, Err(refused)] => Err(refused),
        _ => Err(error(RangeError::OutOfRange)),
    }
}

/// Word's number for `state`: `True`, `False` or `wdUndefined`.
const fn state(state: TriState) -> HostValue {
    HostValue::Long(match state {
        TriState::On => -1,
        TriState::Off => 0,
        _ => UNDEFINED,
    })
}

/// The place `units` as a `Long`.
fn long(units: usize) -> Result<HostValue, HostError> {
    i32::try_from(units).map(HostValue::Long).map_err(|_| {
        HostError::InvalidArguments("the document is longer than a Long counts".to_owned())
    })
}

/// A runtime error of VBA.
pub(crate) fn vba(number: i32, message: &str) -> HostError {
    HostError::Vba {
        number,
        message: message.to_owned(),
    }
}

/// What a macro sees of `reason`: Word's own error where Word has one for it, and else the end of
/// the macro.
fn error(reason: RangeError) -> HostError {
    match reason {
        RangeError::OutOfRange => vba(4608, "Value out of range"),
        RangeError::Protected => vba(
            6124,
            "You are not allowed to edit this selection because it is protected.",
        ),
        other => HostError::InvalidArguments(other.to_string()),
    }
}
