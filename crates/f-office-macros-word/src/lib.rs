//! Word's object model for macros (**Word host**): the objects that a macro of a Word document
//! sees, such as `ActiveDocument` and its ranges, on a [`DocumentEditor`], which edits the
//! document without a view.
//!
//! [`run_macro`] runs one macro on a document, with every edit of it in one step of the history.
//! [`WordHost`] is the host by itself, for a caller that keeps a session open.
//!
//! The host knows few members so far, each from what Word did in recorded runs or from
//! Microsoft's public documentation. A macro that uses another member stops there, and
//! `On Error` does not see it: the host never answers with a guess.
//!
//! The macro engine holds text as UTF-8, so that half of a character of two UTF-16 units, which a
//! range can hold in Word, reaches a macro as U+FFFD. Its length is right, and its value is not.
//!
//! [`DocumentEditor`]: f_office_docs::editor::DocumentEditor

mod arguments;
mod host;
mod members;
mod run;
#[cfg(test)]
mod tests;

pub use host::WordHost;
pub use run::{MacroRun, RunOptions, run_macro};
