pub mod answers;
pub mod artifacts;
mod assembly;
mod bug_report;
mod capabilities;
#[cfg(test)]
mod captures;
pub mod commands;
mod dashboard;
pub mod diagrams;
pub mod document;
mod documents;
pub mod field;
mod forms;
mod frame;
mod full_screen;
mod gallery;
mod grid;
mod held;
pub mod input;
pub mod link;
pub mod machine;
pub mod machines;
mod markdown;
pub mod motion;
pub mod overview;
mod pane;
mod picker;
pub mod platform;
mod restart;
pub mod session;
mod session_menu;
pub mod settings;
mod setup;
mod shortcuts;
pub mod slides;
pub mod strings;
pub mod svg;
mod switcher;
mod syntax;
mod tabs;
pub mod terminal;
mod text_input;
mod theme;
pub mod ui;
mod updates;
mod viewer;
pub mod window;

/// The notices of the language definitions that colour code.
pub fn syntax_notices() -> String {
    two_face::acknowledgement::listing().to_md()
}
