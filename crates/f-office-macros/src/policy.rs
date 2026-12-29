//! What a macro may ask of its host.

/// What a use of a member of a host's object reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Effect {
    /// It reads the document and changes nothing.
    Read,
    /// It changes the document, or its selection.
    EditDocument,
    /// It reaches past the document, such as a dialog, another document or the application's
    /// settings.
    Outside,
}

/// The macro policy: what a macro may ask of its host. No policy opens the computer to a macro:
/// the engine itself has no file, process or network, whatever the policy is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Policy {
    /// No macro runs. An inspection stays possible.
    #[default]
    Disabled,
    /// A macro reads the document only.
    SafeReadOnly,
    /// A macro reads and changes the document.
    DocumentOnly,
    /// A macro uses everything that the host offers.
    Trusted,
}

impl Policy {
    /// Whether a macro runs at all.
    #[must_use]
    pub const fn runs_macros(self) -> bool {
        !matches!(self, Self::Disabled)
    }

    /// Whether a macro may do what has `effect`.
    #[must_use]
    pub const fn allows(self, effect: Effect) -> bool {
        match self {
            Self::Disabled => false,
            Self::SafeReadOnly => matches!(effect, Effect::Read),
            Self::DocumentOnly => matches!(effect, Effect::Read | Effect::EditDocument),
            Self::Trusted => true,
        }
    }
}
