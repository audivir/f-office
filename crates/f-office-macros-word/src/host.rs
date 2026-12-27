//! Word's objects on a document editor.

use std::collections::BTreeMap;

use f_office_docs::editor::{
    DocumentEditor, RangeError, RangeId, SourceHost, TriState, Utf16Range,
};
use f_office_macros::{
    Effect, HandleTable, Host, HostError, HostHandle, HostValue, InvokeKind, NamedArgument,
    SessionOptions, TypeLibraries,
};

use crate::arguments::{Arguments, place, switch, text};
use crate::members::{Action, Class, Member, find};

/// Word's `wdUndefined`, the value of a property that differs inside a range.
const UNDEFINED: i32 = 9_999_999;

/// The name of the document module of a Word project, which stands for the document.
const DOCUMENT_MODULE: &str = "ThisDocument";

/// An object that a macro holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Object {
    Application,
    Document,
    Selection,
    Range(RangeId),
    /// The font of a range, which follows the range as the macro moves it.
    Font(RangeId),
}

impl Object {
    const fn class(self) -> Class {
        match self {
            Self::Application => Class::Application,
            Self::Document => Class::Document,
            Self::Selection => Class::Selection,
            Self::Range(_) => Class::Range,
            Self::Font(_) => Class::Font,
        }
    }

    /// The range of the document that the object needs.
    const fn range(self) -> Option<RangeId> {
        match self {
            Self::Range(range) | Self::Font(range) => Some(range),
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
    /// which no macro runs.
    #[must_use]
    pub fn session_options(&self) -> SessionOptions {
        let roots = [
            "Application",
            "ActiveDocument",
            DOCUMENT_MODULE,
            "Selection",
        ];
        SessionOptions {
            libraries: TypeLibraries::Word,
            session_id: self.objects.session_id(),
            roots: roots.map(str::to_owned).to_vec(),
            documents: vec![(DOCUMENT_MODULE.to_owned(), self.document)],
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
            Action::Text | Action::SetText | Action::Font | Action::Bold | Action::SetBold => {
                let range = object.range().ok_or(HostError::StaleHandle)?;
                self.act_on_range(range, member.action, arguments.at(0))
            }
        }
    }

    /// Does `action`, an action of the text of `range`, with `value`.
    fn act_on_range(
        &mut self,
        range: RangeId,
        action: Action,
        value: &HostValue,
    ) -> Result<HostValue, HostError> {
        match action {
            Action::SetText => {
                let text = text("Range.Text", value)?;
                self.editor.set_range_text(range, &text).map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::SetBold => {
                let bold = switch("Font.Bold", value)?;
                self.editor.set_range_bold(range, bold).map_err(error)?;
                Ok(HostValue::Empty)
            }
            Action::Bold => {
                let bold = self.editor.range_bold(range).map_err(error)?;
                Ok(HostValue::Long(match bold {
                    TriState::On => -1,
                    TriState::Off => 0,
                    _ => UNDEFINED,
                }))
            }
            Action::Font => Ok(self.hold(Object::Font(range))),
            _ => {
                let units = self.editor.range_text(range).map_err(error)?;
                Ok(HostValue::Text(String::from_utf16_lossy(&units)))
            }
        }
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

/// The place `units` as a `Long`.
fn long(units: usize) -> Result<HostValue, HostError> {
    i32::try_from(units).map(HostValue::Long).map_err(|_| {
        HostError::InvalidArguments("the document is longer than a Long counts".to_owned())
    })
}

/// A runtime error of VBA.
fn vba(number: i32, message: &str) -> HostError {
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
