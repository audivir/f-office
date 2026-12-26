//! The edge-case rows of the editor's v1 UI contract (section 6 of the contract note), one
//! `#[gpui::test]` each, named as the row names it, and the places of the text that the editor's
//! chrome reads, such as the link at the caret. Each test opens a document that the edit session
//! builds, works the editor through its keys, its pointer and the platform's text input, and
//! reads the session's document and selection.

mod clipboard;
mod command_contract;
mod delete_and_backspace;
mod desktop_rig;
#[path = "../common/documents.rs"]
mod documents;
mod enter_and_tab;
mod frames;
mod i18n;
mod links;
mod new_tables;
mod page_menu;
mod pictures;
mod pointer_and_caret;
mod pointer_shapes;
mod presence;
mod refusals;
mod room_presence;
mod shell_sync;
mod stateful_fuzzer;
mod support;
mod table_lines;
mod tail_reflow;
mod typing;
#[path = "../common/window.rs"]
mod window;
mod word_tables;
mod zoom;
