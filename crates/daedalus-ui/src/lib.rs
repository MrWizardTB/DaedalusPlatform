//! The windows of the Daedalus Platform: one frame, one editor and one set
//! of tool windows for every Daedalus IDE.
//!
//! An IDE is a [`ext::Product`]: a name, a tile, a colour and its plugins.
//! It calls [`launch`]. What a plugin can add is in [`ext`] and
//! `daedalus_platform::ext`.

mod actions;
mod app;
pub mod brand;
mod chrome;
pub mod code;
pub mod console;
pub mod debug;
pub mod desktop;
pub mod dialogs;
pub mod diff;
pub mod editor;
pub mod ext;
pub mod fonts;
pub mod icons;
pub mod ide;
mod installed_plugin;
pub mod keys;
pub mod looks;
pub mod markdown;
mod new_project;
mod picture;
pub mod plugins;
pub mod run;
pub mod settings_pages;
mod setup;
mod shell;
mod splash;
pub mod svgview;
pub mod tests;
pub mod theme;
pub mod updates;
mod welcome;
pub mod widgets;
mod windows;

pub use app::launch;
pub use daedalus_platform as platform;
pub use eframe;
pub use egui;
pub use shell::label as shell_label;
