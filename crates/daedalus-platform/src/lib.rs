//! The Daedalus Platform without its windows.
//!
//! It knows no language and no tool by name. Everything of that kind comes
//! from a plugin through [`ext`]; `tests/architecture.rs` checks it.

pub mod clone;
pub mod editorconfig;
pub mod env;
pub mod ext;
pub mod git;
pub mod history;
pub mod jobs;
pub mod lsp;
pub mod plugins;
pub mod process;
pub mod project;
pub mod search;
pub mod settings;
pub mod syntax;
pub mod themes;
pub mod vt;
pub mod windows;

pub use daedalus_text as text;
