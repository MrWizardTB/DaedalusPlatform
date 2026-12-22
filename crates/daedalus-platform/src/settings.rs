//! What the user chose, and what the IDE remembers between starts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::project::write_file;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The first-start pages were finished.
    pub started: bool,
    pub theme: ThemeChoice,
    /// 1.0 is the normal size of the whole window.
    pub zoom: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub line_numbers: bool,
    pub indent_guides: bool,
    /// The first lines of the blocks the screen is in stay at its top.
    pub sticky_lines: bool,
    pub inlay_hints: bool,
    /// Who wrote the line of the caret, and when.
    pub line_authors: bool,
    pub format_on_save: bool,
    pub trim_on_save: bool,
    pub final_newline: bool,
    /// Saves by itself when the window loses the focus and before a run.
    pub autosave: bool,
    pub reopen_project: bool,
    /// The splash screen while the IDE starts.
    pub splash: bool,
    /// The window manager's own title bar instead of the IDE's, which holds the
    /// window's buttons in its toolbar.
    pub system_title_bar: bool,
    pub shell: String,
    /// The package manager New Project offers first; empty is the first one installed.
    pub package_manager: String,
    pub disabled_plugins: Vec<String>,
    /// Shortcuts the user changed, by action.
    pub keymap: BTreeMap<String, String>,
    /// Settings of plugins, by "plugin.key".
    pub plugin: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            started: false,
            theme: ThemeChoice::Dark,
            zoom: 1.0,
            font_size: 13.0,
            line_height: 1.6,
            line_numbers: true,
            indent_guides: true,
            sticky_lines: true,
            inlay_hints: true,
            line_authors: true,
            format_on_save: false,
            trim_on_save: false,
            final_newline: true,
            autosave: true,
            reopen_project: true,
            splash: true,
            system_title_bar: false,
            shell: String::new(),
            package_manager: String::new(),
            disabled_plugins: Vec::new(),
            keymap: BTreeMap::new(),
            plugin: BTreeMap::new(),
        }
    }
}

/// Not a choice, only memory: safe to lose.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// Newest first.
    pub recent: Vec<PathBuf>,
    /// The project that was open when the IDE closed.
    pub last: Option<PathBuf>,
    pub projects: BTreeMap<String, ProjectMemory>,
    /// The size of the window, in points, and whether it filled the screen.
    pub window: Option<[f32; 2]>,
    pub maximized: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectMemory {
    pub open: Vec<PathBuf>,
    /// Open files whose tabs are pinned.
    pub pinned: Vec<PathBuf>,
    pub active: Option<PathBuf>,
    pub carets: BTreeMap<String, usize>,
    pub expanded: Vec<PathBuf>,
    pub run: String,
    pub bookmarks: Vec<(PathBuf, usize)>,
    pub breakpoints: Vec<(PathBuf, usize)>,
    /// The windows open on the left, right and at the bottom.
    pub windows: Option<[String; 3]>,
    /// The user agreed that tools may read and run this project's files.
    pub trusted: bool,
}

const SETTINGS: &str = "settings.toml";
const MEMORY: &str = "memory.toml";

fn load<T: Default + serde::de::DeserializeOwned>(path: &Path) -> T {
    let Ok(text) = std::fs::read_to_string(path) else {
        return T::default();
    };
    toml::from_str(&text).unwrap_or_else(|_| {
        // Kept for the user to look at; the IDE starts with the defaults.
        std::fs::rename(path, path.with_extension("broken.toml")).ok();
        T::default()
    })
}

fn save<T: Serialize>(value: &T, path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    write_file(path, &toml::to_string_pretty(value).map_err(|e| e.to_string())?)
}

impl Settings {
    pub fn load(config: &Path) -> Self {
        let mut s: Self = load(&config.join(SETTINGS));
        s.zoom = s.zoom.clamp(0.7, 2.5);
        s.font_size = s.font_size.clamp(8.0, 40.0);
        s.line_height = s.line_height.clamp(1.1, 2.5);
        s
    }

    pub fn save(&self, config: &Path) -> Result<(), String> {
        save(self, &config.join(SETTINGS))
    }
}

impl Memory {
    pub fn load(config: &Path) -> Self {
        load(&config.join(MEMORY))
    }

    pub fn save(&self, config: &Path) -> Result<(), String> {
        save(self, &config.join(MEMORY))
    }

    pub fn opened(&mut self, root: &Path) {
        self.recent.retain(|p| p != root);
        self.recent.insert(0, root.to_path_buf());
        self.recent.truncate(30);
        self.last = Some(root.to_path_buf());
    }

    pub fn project(&mut self, root: &Path) -> &mut ProjectMemory {
        self.projects.entry(root.to_string_lossy().into_owned()).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_and_broken_ones_are_kept_aside() {
        let d = crate::project::test_dir("settings");
        let mut s = Settings {
            zoom: 1.25,
            ..Settings::default()
        };
        s.keymap.insert("run".into(), "Shift+F10".into());
        s.save(&d).expect("saved");
        assert_eq!(Settings::load(&d), s);
        std::fs::write(d.join(SETTINGS), "zoom = [").expect("w");
        assert_eq!(Settings::load(&d), Settings::default());
        assert!(d.join("settings.broken.toml").exists());
        std::fs::write(d.join(SETTINGS), "zoom = 90.0\nnew_thing = 1").expect("w");
        assert!((Settings::load(&d).zoom - 2.5).abs() < 0.01);
        let mut m = Memory::default();
        m.opened(Path::new("/a"));
        m.opened(Path::new("/b"));
        m.opened(Path::new("/a"));
        m.project(Path::new("/a")).trusted = true;
        m.save(&d).expect("saved");
        assert_eq!(Memory::load(&d), m);
        assert_eq!(m.recent.len(), 2);
        std::fs::remove_dir_all(d).ok();
    }
}
