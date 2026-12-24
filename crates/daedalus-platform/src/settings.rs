//! What the user chose, and what the IDE remembers between starts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::project::write_file;

/// The theme that follows the system: Dark or Light.
pub const SYSTEM_THEME: &str = "system";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The first-start pages were finished.
    pub started: bool,
    /// The theme's id: a built-in one ("dark", "light", …), "system", a plugin's,
    /// or a file of the themes folder as "file:<name>".
    pub theme: String,
    /// The colours of the editor, a theme's id; empty is the theme's own.
    pub scheme: String,
    /// Colours of code the user changed, by kind ("keyword" = "#cc7832").
    pub code_colors: BTreeMap<String, String>,
    /// The product's colour for what is selected, as "#rrggbb"; empty is the theme's.
    pub accent: String,
    /// The editor's font, a family installed or in the fonts folder; empty is the
    /// bundled one.
    pub editor_font: String,
    /// Where the editor's font lacks a letter (Greek, CJK, signs), it comes from this
    /// one first; empty goes straight to the bundled fonts.
    pub editor_fallback: String,
    /// The font of menus and windows; empty is the bundled one.
    pub ui_font: String,
    pub ui_font_size: f32,
    /// An icon pack: a folder of the icons folder or a plugin's; empty is the built-in.
    pub icons: String,
    /// 1.0 is the normal size of the whole window.
    pub zoom: f32,
    pub font_size: f32,
    pub line_height: f32,
    /// Signs such as `=>` and `!=` drawn as one, in fonts that have them.
    pub ligatures: bool,
    /// Long lines go on in the next row instead of past the right edge.
    pub soft_wrap: bool,
    /// Spaces and tabs shown as dots and arrows.
    pub show_whitespace: bool,
    /// A line's worst error or warning written after its end.
    pub problems_at_line_end: bool,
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
    /// Once a day, whether the product's release page has a newer version.
    pub check_updates: bool,
    /// When that was last looked at, in seconds since 1970.
    pub updates_checked: u64,
    pub reopen_project: bool,
    /// Where a project opens while another is open: "ask", "this" or "new" (window).
    pub open_project_in: String,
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
    /// Editor › Code Editing: brackets and quotes closed as they are typed.
    pub pair_brackets: bool,
    pub pair_quotes: bool,
    /// A bracket or quote typed over a selection goes around it.
    pub surround_selection: bool,
    /// Home goes to the first letter of the line, then to its start.
    pub smart_home: bool,
    /// Tab makes a live template or an abbreviation into code.
    pub tab_expands: bool,
    /// Editor › Inlay Hints, by kind.
    pub hint_types: bool,
    pub hint_parameters: bool,
    pub hint_other: bool,
    /// Editor › Code Style: one level of indentation where neither .editorconfig nor
    /// the file says: "" (as the file is written), "2", "4", "8" or "tab".
    pub indent: String,
    /// Editor › File Types: name patterns ("*.mdx") and the language they open as.
    pub file_types: BTreeMap<String, String>,
    /// Names left out of the Project window and searches ("dist", "*.log").
    pub ignored: Vec<String>,
    /// Editor › File Encodings: the line separator of new files, "lf" or "crlf".
    pub line_separator: String,
    /// New UTF-8 files start with a byte-order mark.
    pub bom: bool,
    /// Editor › Live Templates: the user's own.
    pub live_templates: Vec<crate::ext::LiveTemplate>,
    /// The plugins' templates turned off, as "group/abbreviation".
    pub templates_off: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            started: false,
            theme: "dark".into(),
            scheme: String::new(),
            code_colors: BTreeMap::new(),
            accent: String::new(),
            editor_font: String::new(),
            editor_fallback: String::new(),
            ui_font: String::new(),
            ui_font_size: 13.0,
            icons: String::new(),
            zoom: 1.0,
            font_size: 13.0,
            line_height: 1.6,
            ligatures: false,
            soft_wrap: false,
            show_whitespace: false,
            problems_at_line_end: true,
            line_numbers: true,
            indent_guides: true,
            sticky_lines: true,
            inlay_hints: true,
            line_authors: true,
            format_on_save: false,
            trim_on_save: false,
            final_newline: true,
            autosave: true,
            check_updates: true,
            updates_checked: 0,
            reopen_project: true,
            open_project_in: "ask".into(),
            splash: true,
            system_title_bar: false,
            shell: String::new(),
            package_manager: String::new(),
            disabled_plugins: Vec::new(),
            keymap: BTreeMap::new(),
            plugin: BTreeMap::new(),
            pair_brackets: true,
            pair_quotes: true,
            surround_selection: true,
            smart_home: true,
            tab_expands: true,
            hint_types: true,
            hint_parameters: true,
            hint_other: true,
            indent: String::new(),
            file_types: BTreeMap::new(),
            ignored: Vec::new(),
            line_separator: "lf".into(),
            bom: false,
            live_templates: Vec::new(),
            templates_off: Vec::new(),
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
    /// The user's own commands in New Project, before and after the generator's, by
    /// what the project starts from (a generator's or template's id, or "empty").
    pub commands: BTreeMap<String, [Vec<String>; 2]>,
    /// The groups and pages of Settings that are folded: "Editor", "Editor/Code Style".
    pub settings_closed: Vec<String>,
    /// What this window did, newest first: the rest of the recent projects may come
    /// from other windows, and saving keeps them.
    #[serde(skip)]
    pub opened_here: Vec<PathBuf>,
    #[serde(skip)]
    pub forgotten_here: Vec<PathBuf>,
    /// The projects whose memory this window changed.
    #[serde(skip)]
    pub touched: std::collections::BTreeSet<String>,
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
    /// The folder of programs chosen for the project (New Project's runtime), which
    /// comes first on the PATH of everything run in it.
    pub programs: Option<PathBuf>,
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
        s.ui_font_size = s.ui_font_size.clamp(10.0, 20.0);
        if s.theme.is_empty() {
            s.theme = "dark".into();
        }
        s
    }

    pub fn save(&self, config: &Path) -> Result<(), String> {
        save(self, &config.join(SETTINGS))
    }

    /// Saves what changed since `base` on top of the settings on disk now, so that two
    /// windows never undo each other's changes. Returns the settings as saved, with
    /// what other windows changed.
    pub fn save_changes(&self, base: &Settings, config: &Path) -> Result<Settings, String> {
        let table = |s: &Settings| match toml::Value::try_from(s) {
            Ok(toml::Value::Table(t)) => Ok(t),
            Ok(_) => Err("settings are a table".to_string()),
            Err(e) => Err(e.to_string()),
        };
        let (mine, before) = (table(self)?, table(base)?);
        let mut now = table(&Settings::load(config))?;
        for (k, v) in &mine {
            if before.get(k) != Some(v) {
                now.insert(k.clone(), v.clone());
            }
        }
        let merged: Settings = toml::Value::Table(now).try_into().map_err(|e| e.to_string())?;
        merged.save(config)?;
        Ok(merged)
    }
}

impl Memory {
    pub fn load(config: &Path) -> Self {
        load(&config.join(MEMORY))
    }

    /// Saves this window's memory on top of what other windows saved meanwhile: its
    /// recent projects first, theirs after; the projects it changed; its size.
    pub fn save(&self, config: &Path) -> Result<(), String> {
        let disk = Self::load(config);
        save(&self.merged(disk), &config.join(MEMORY))
    }

    fn merged(&self, disk: Memory) -> Memory {
        let mut recent = self.opened_here.clone();
        // Only what this window opened is its own; the rest is as other windows left it,
        // so a project removed in one does not come back from the list another read.
        for p in &disk.recent {
            if !recent.contains(p) && !self.forgotten_here.contains(p) {
                recent.push(p.clone());
            }
        }
        recent.truncate(30);
        let mut projects = disk.projects;
        for key in &self.touched {
            if let Some(m) = self.projects.get(key) {
                projects.insert(key.clone(), m.clone());
            }
        }
        for (key, m) in &self.projects {
            projects.entry(key.clone()).or_insert_with(|| m.clone());
        }
        let mut commands = disk.commands;
        commands.extend(self.commands.clone());
        Memory {
            commands,
            recent,
            last: self.last.clone().or(disk.last),
            projects,
            window: self.window.or(disk.window),
            maximized: self.maximized,
            settings_closed: self.settings_closed.clone(),
            opened_here: Vec::new(),
            forgotten_here: Vec::new(),
            touched: Default::default(),
        }
    }

    pub fn opened(&mut self, root: &Path) {
        self.recent.retain(|p| p != root);
        self.recent.insert(0, root.to_path_buf());
        self.recent.truncate(30);
        self.opened_here.retain(|p| p != root);
        self.opened_here.insert(0, root.to_path_buf());
        self.forgotten_here.retain(|p| p != root);
        self.last = Some(root.to_path_buf());
    }

    /// Off the recent projects, in every window.
    pub fn forget(&mut self, root: &Path) {
        self.recent.retain(|p| p != root);
        self.opened_here.retain(|p| p != root);
        if !self.forgotten_here.iter().any(|p| p == root) {
            self.forgotten_here.push(root.to_path_buf());
        }
    }

    pub fn project(&mut self, root: &Path) -> &mut ProjectMemory {
        let key = root.to_string_lossy().into_owned();
        self.touched.insert(key.clone());
        self.projects.entry(key).or_default()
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
        // Settings of 1.0.2, when the theme was one of three words, still load.
        std::fs::write(d.join(SETTINGS), "theme = \"light\"\nzoom = 1.1").expect("w");
        assert_eq!(Settings::load(&d).theme, "light");
        std::fs::write(d.join(SETTINGS), "zoom = 90.0\nnew_thing = 1").expect("w");
        assert!((Settings::load(&d).zoom - 2.5).abs() < 0.01);
        let mut m = Memory::default();
        m.opened(Path::new("/a"));
        m.opened(Path::new("/b"));
        m.opened(Path::new("/a"));
        m.project(Path::new("/a")).trusted = true;
        m.save(&d).expect("saved");
        let back = Memory::load(&d);
        assert_eq!((&back.recent, &back.projects), (&m.recent, &m.projects));
        assert_eq!(m.recent.len(), 2);
        std::fs::remove_dir_all(d).ok();
    }

    /// Three windows, each its own program, change settings and open projects; what
    /// each did is kept, whichever saves last.
    #[test]
    fn windows_do_not_undo_each_other() {
        let d = crate::project::test_dir("windows");
        Settings::default().save(&d).expect("saved");
        let base = Settings::load(&d);
        let (mut a, mut b, mut c) = (base.clone(), base.clone(), base.clone());
        a.zoom = 1.25;
        b.theme = "light".into();
        c.font_size = 16.0;
        let a = a.save_changes(&base, &d).expect("a");
        let b = b.save_changes(&base, &d).expect("b");
        // The last one saves with the settings it read at the start.
        let c = c.save_changes(&base, &d).expect("c");
        let now = Settings::load(&d);
        assert_eq!((now.zoom, now.theme.as_str(), now.font_size), (1.25, "light", 16.0));
        assert_eq!(c, now, "the window gets what the others changed");
        assert!(a.theme == "dark" && b.zoom == 1.25);

        let (mut x, mut y, mut z) = (Memory::load(&d), Memory::load(&d), Memory::load(&d));
        x.opened(Path::new("/shop"));
        x.project(Path::new("/shop")).trusted = true;
        x.save(&d).expect("x");
        y.opened(Path::new("/blog"));
        y.save(&d).expect("y");
        z.opened(Path::new("/api"));
        z.save(&d).expect("z");
        // A window that read the list with /shop in it.
        let mut late = Memory::load(&d);
        // The first window closes last, with only its own project in memory.
        x.save(&d).expect("x again");
        let m = Memory::load(&d);
        assert_eq!(
            m.recent,
            [Path::new("/shop"), Path::new("/api"), Path::new("/blog")].map(PathBuf::from)
        );
        assert!(m.projects["/shop"].trusted);
        // Removed in one window: gone, even when another saves its older list.
        y.forget(Path::new("/shop"));
        y.save(&d).expect("y forgets");
        z.save(&d).expect("z");
        late.window = Some([1000.0, 700.0]);
        late.save(&d).expect("late");
        let m = Memory::load(&d);
        assert!(!m.recent.contains(&PathBuf::from("/shop")), "{:?}", m.recent);
        std::fs::remove_dir_all(d).ok();
    }
}
