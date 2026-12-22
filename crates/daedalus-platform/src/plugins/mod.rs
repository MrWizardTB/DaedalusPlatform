//! Plugins the user installs: folders in `<config>/plugins/<id>`, each with a
//! `plugin.toml`. They are data, not code: commands to run in the Terminal, themes and
//! icon packs. The plugins that are part of the program are registered by the
//! product; this module knows only the installed ones.
//!
//! - [`manifest`]: what a `plugin.toml` says, and whether it is right.
//! - [`installed`]: the plugins in the folder, and what each brings.
//! - [`install`]: from a folder or an archive, checked in a staging folder first.
//! - [`uninstall`]: removing an installed plugin's folder.
//! - [`selection`]: which plugins run, from the settings and the command line.

pub mod install;
pub mod installed;
pub mod manifest;
pub mod selection;
pub mod uninstall;

use std::path::{Path, PathBuf};

pub use installed::{Installed, installed};
pub use manifest::{ActionDef, Manifest};
pub use selection::Selection;

/// The name of a plugin's description file, at the top of its folder.
pub const MANIFEST: &str = "plugin.toml";

/// The folder of the installed plugins.
pub fn dir(config: &Path) -> PathBuf {
    config.join("plugins")
}

/// The folder of the installed plugin `id`. `id` must be valid ([`manifest::valid_id`]),
/// so the folder is always a child of [`dir`].
pub fn folder(config: &Path, id: &str) -> Option<PathBuf> {
    manifest::valid_id(id).ok()?;
    Some(dir(config).join(id))
}
