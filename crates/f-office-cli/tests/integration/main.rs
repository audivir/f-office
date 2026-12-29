//! The integration tests of `f-office-cli`, in one test program. Each module was a test program of
//! its own, and each linked the engine again in every build of the tests.

mod desktop_bridge;
mod desktop_launcher;
mod program_files;
mod serve_cli_integration;
mod updater_integration;
