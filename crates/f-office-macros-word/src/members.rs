//! The members of Word's objects that the host knows, and what each reaches.

use f_office_macros::{Effect, HostError, InvokeKind};

/// A kind of object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Application,
    Document,
    Selection,
    Range,
    Font,
    Paragraphs,
    Paragraph,
}

impl Class {
    /// Its name in Word's object model.
    const fn name(self) -> &'static str {
        match self {
            Self::Application => "Application",
            Self::Document => "Document",
            Self::Selection => "Selection",
            Self::Range => "Range",
            Self::Font => "Font",
            Self::Paragraphs => "Paragraphs",
            Self::Paragraph => "Paragraph",
        }
    }

    /// The member that an object of the class stands for where a macro names none.
    const fn default_member(self) -> &'static str {
        match self {
            Self::Range => "Text",
            Self::Paragraphs => "Item",
            _ => "",
        }
    }
}

/// What the host does for a use of a member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    ActiveDocument,
    Selection,
    DocumentRange,
    Content,
    IsReadOnly,
    Close,
    Start,
    End,
    Text,
    SetText,
    Font,
    Bold,
    SetBold,
    Italic,
    SetItalic,
    Underline,
    SetUnderline,
    Size,
    SetSize,
    Name,
    SetName,
    SelectionRange,
    Select,
    Duplicate,
    Collapse,
    SetStart,
    SetEnd,
    Move,
    IsEqual,
    IsInside,
    InsertBefore,
    InsertAfter,
    InsertParagraphBefore,
    InsertParagraphAfter,
    Paragraphs,
    Count,
    Item,
    Last,
    Items,
    ParagraphRange,
}

/// How a macro uses a member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    /// It takes the member's value. VBA writes a property and a method with a result alike.
    Get,
    /// It assigns a value.
    Let,
    /// It calls the member for what it does.
    Call,
}

impl Access {
    const fn takes(self, kind: InvokeKind) -> bool {
        match self {
            Self::Get => matches!(kind, InvokeKind::PropertyGet | InvokeKind::Method),
            Self::Let => matches!(kind, InvokeKind::PropertyLet),
            Self::Call => matches!(kind, InvokeKind::Method),
        }
    }
}

/// One use of a member that the host knows.
#[derive(Debug)]
pub(crate) struct Member {
    class: Class,
    name: &'static str,
    access: Access,
    pub(crate) action: Action,
    pub(crate) effect: Effect,
    /// The names of its arguments, in order.
    pub(crate) parameters: &'static [&'static str],
}

const fn member(class: Class, name: &'static str, access: Access, action: Action) -> Member {
    Member {
        class,
        name,
        access,
        action,
        effect: match access {
            Access::Get => Effect::Read,
            Access::Let | Access::Call => Effect::EditDocument,
        },
        parameters: match access {
            Access::Let => &["Value"],
            Access::Get | Access::Call => &[],
        },
    }
}

/// A use of a member of a range that moves the range or compares it, and leaves the document and
/// its selection as they are.
const fn of_place(
    name: &'static str,
    access: Access,
    action: Action,
    parameters: &'static [&'static str],
) -> Member {
    Member {
        effect: Effect::Read,
        parameters,
        ..member(Class::Range, name, access, action)
    }
}

/// The paragraphs of a `class` object, or with an index the one of that number.
const fn paragraphs_of(class: Class) -> Member {
    Member {
        parameters: INDEX,
        ..member(class, "Paragraphs", Access::Get, Action::Paragraphs)
    }
}

const PLACES: &[&str] = &["Start", "End"];
const INDEX: &[&str] = &["Index"];

/// Every use of a member that the host knows.
const MEMBERS: [Member; 43] = [
    member(
        Class::Application,
        "ActiveDocument",
        Access::Get,
        Action::ActiveDocument,
    ),
    member(
        Class::Application,
        "Selection",
        Access::Get,
        Action::Selection,
    ),
    Member {
        parameters: PLACES,
        ..member(Class::Document, "Range", Access::Get, Action::DocumentRange)
    },
    member(Class::Document, "Content", Access::Get, Action::Content),
    paragraphs_of(Class::Document),
    member(Class::Document, "ReadOnly", Access::Get, Action::IsReadOnly),
    // The document leaves the application, with every edit that no save kept.
    Member {
        effect: Effect::Outside,
        parameters: &["SaveChanges", "OriginalFormat", "RouteDocument"],
        ..member(Class::Document, "Close", Access::Call, Action::Close)
    },
    member(Class::Selection, "Start", Access::Get, Action::Start),
    member(Class::Selection, "End", Access::Get, Action::End),
    member(
        Class::Selection,
        "Range",
        Access::Get,
        Action::SelectionRange,
    ),
    Member {
        parameters: PLACES,
        ..member(Class::Selection, "SetRange", Access::Call, Action::Select)
    },
    member(Class::Range, "Start", Access::Get, Action::Start),
    member(Class::Range, "End", Access::Get, Action::End),
    of_place("Start", Access::Let, Action::SetStart, &["Value"]),
    of_place("End", Access::Let, Action::SetEnd, &["Value"]),
    member(Class::Range, "Text", Access::Get, Action::Text),
    member(Class::Range, "Text", Access::Let, Action::SetText),
    member(Class::Range, "Font", Access::Get, Action::Font),
    member(Class::Range, "Duplicate", Access::Get, Action::Duplicate),
    of_place("Collapse", Access::Call, Action::Collapse, &["Direction"]),
    of_place("SetRange", Access::Call, Action::Move, PLACES),
    of_place("IsEqual", Access::Get, Action::IsEqual, &["Range"]),
    of_place("InRange", Access::Get, Action::IsInside, &["Range"]),
    Member {
        parameters: &["Text"],
        ..member(
            Class::Range,
            "InsertBefore",
            Access::Call,
            Action::InsertBefore,
        )
    },
    Member {
        parameters: &["Text"],
        ..member(
            Class::Range,
            "InsertAfter",
            Access::Call,
            Action::InsertAfter,
        )
    },
    member(
        Class::Range,
        "InsertParagraphBefore",
        Access::Call,
        Action::InsertParagraphBefore,
    ),
    member(
        Class::Range,
        "InsertParagraphAfter",
        Access::Call,
        Action::InsertParagraphAfter,
    ),
    paragraphs_of(Class::Range),
    member(Class::Paragraphs, "Count", Access::Get, Action::Count),
    Member {
        parameters: INDEX,
        ..member(Class::Paragraphs, "Item", Access::Get, Action::Item)
    },
    member(Class::Paragraphs, "Last", Access::Get, Action::Last),
    // What `For Each` goes through.
    member(Class::Paragraphs, "_NewEnum", Access::Get, Action::Items),
    member(
        Class::Paragraph,
        "Range",
        Access::Get,
        Action::ParagraphRange,
    ),
    member(Class::Font, "Bold", Access::Get, Action::Bold),
    member(Class::Font, "Bold", Access::Let, Action::SetBold),
    member(Class::Font, "Italic", Access::Get, Action::Italic),
    member(Class::Font, "Italic", Access::Let, Action::SetItalic),
    member(Class::Font, "Underline", Access::Get, Action::Underline),
    member(Class::Font, "Underline", Access::Let, Action::SetUnderline),
    member(Class::Font, "Size", Access::Get, Action::Size),
    member(Class::Font, "Size", Access::Let, Action::SetSize),
    member(Class::Font, "Name", Access::Get, Action::Name),
    member(Class::Font, "Name", Access::Let, Action::SetName),
];

/// The use of the member `name` of a `class` object as `kind`, whatever the case of its letters.
/// An object without a member stands for its default member, such as a range for its text.
///
/// # Errors
///
/// Returns [`HostError::UnknownMember`] with the full name for a use that the host does not know.
pub(crate) fn find(
    class: Class,
    name: &str,
    kind: InvokeKind,
) -> Result<&'static Member, HostError> {
    let name = if name.is_empty() {
        class.default_member()
    } else {
        name
    };
    let uses = |member: &&Member| {
        member.class == class && member.name.eq_ignore_ascii_case(name) && member.access.takes(kind)
    };
    MEMBERS.iter().find(uses).ok_or_else(|| {
        let verb = match kind {
            InvokeKind::PropertyLet | InvokeKind::PropertySet => "assigning ",
            InvokeKind::Method | InvokeKind::PropertyGet => "",
        };
        HostError::UnknownMember(format!("{verb}{}.{name}", class.name()))
    })
}
