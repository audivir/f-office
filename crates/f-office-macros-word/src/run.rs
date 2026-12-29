//! One run of a macro on a document.

use f_office_docs::editor::{DocumentEditor, SourceHost};
use f_office_macros::{CancelToken, Engine, Limits, MacroError, Outcome, Policy, SessionOptions};

use crate::host::WordHost;

/// The number of the session of [`run_macro`]. Each run has an engine of its own, so that no two
/// sessions meet.
const SESSION: u64 = 1;

/// How [`run_macro`] runs a macro. With the default policy it runs none.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct RunOptions {
    /// What the macro may ask of Word's objects.
    pub policy: Policy,
    /// The bounds of the run.
    pub limits: Limits,
    /// The switch that stops the run.
    pub cancel: CancelToken,
}

/// What a run of a macro left.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MacroRun {
    /// How the macro ended, or why the engine gave no end.
    pub outcome: Result<Outcome, MacroError>,
    /// Whether the macro edited the document, also when it then stopped in the middle of its
    /// work. One undo of the editor takes all of its edits back.
    pub edited: bool,
    /// Whether the macro closed the document without a save, so that Word would have dropped its
    /// edits.
    pub closed: bool,
}

/// Runs the public procedure `entry` of the macros in `file` with the texts `arguments` on the
/// document of `editor`, which is the document of `file` or a later version of it. The edits of
/// the macro are one step of the history.
pub fn run_macro<S: SourceHost>(
    engine: &Engine,
    file: &[u8],
    editor: &mut DocumentEditor<S>,
    entry: &str,
    arguments: &[&str],
    options: RunOptions,
) -> MacroRun {
    let before = editor.revision();
    let mut closed = false;
    let outcome = editor.transaction(|editor| {
        let mut host = WordHost::new(editor, SESSION);
        let options = SessionOptions {
            policy: options.policy,
            limits: options.limits,
            cancel: options.cancel,
            ..host.session_options()
        };
        let outcome = engine
            .open_office(file, &mut host, &options)
            .and_then(|mut session| session.call(entry, arguments));
        closed = host.is_closed();
        outcome
    });
    MacroRun {
        outcome,
        edited: editor.revision() != before,
        closed,
    }
}
