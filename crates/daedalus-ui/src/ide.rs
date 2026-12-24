//! The state of a running IDE, and what can be done with it. The windows
//! draw it; only the functions here change it.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use daedalus_platform::env::Env;
use daedalus_platform::ext::Registry;
use daedalus_platform::git::{self, RepoState};
use daedalus_platform::jobs::Jobs;
use daedalus_platform::project::{self, Project};
use daedalus_platform::settings::{Memory, Settings};
use daedalus_platform::syntax::Syntaxes;
use daedalus_platform::text::{Caret, Carets};
use daedalus_platform::{history, lsp, search};

use crate::code::Code;
use crate::debug::Debug;
use crate::diff::DiffView;
use crate::editor::Editor;
use crate::ext::{Action, Completer, Corner, Dialog, Preview, SettingsPage, Side};
use crate::keys::Keymap;
use crate::run::Runs;
use crate::theme;

pub enum Content {
    Editor(Box<Editor>),
    Diff(Box<DiffView>),
    Picture(Box<crate::picture::Picture>),
    /// A file that cannot be shown as text, and why.
    Message(String),
    /// A second view of a file open in the other pane of a split.
    Mirror(Box<Mirror>),
    /// Only while it is being drawn.
    Away,
}

/// The second view of a file shown in both panes: the tab `of` holds the text.
/// The editor holds the view of whichever of the two tabs was chosen last; the
/// other view waits here (`swapped` says which is which).
pub struct Mirror {
    pub of: u64,
    pub view: crate::editor::View,
    pub swapped: bool,
}

/// The editor area in two panes, side by side or one over the other. Each tab is
/// in one of them ([`Tab::pane`]); the pane of the chosen tab has the focus.
pub struct Split {
    /// One over the other.
    pub down: bool,
    /// How much of the area the first pane has.
    pub share: f32,
    /// The tab shown in the pane without the focus.
    pub other: u64,
    /// The tab chosen when the views were last put right.
    last: u64,
}

pub struct Tab {
    pub id: u64,
    pub title: String,
    pub path: Option<PathBuf>,
    pub content: Content,
    /// Pinned tabs stay at the front and are kept when others are closed.
    pub pinned: bool,
    /// The pane of a split it is in: 0 the first, 1 the second.
    pub pane: u8,
}

/// Moves the tab at `i`, just pinned or unpinned, to the edge of the pinned
/// ones at the front. Returns where it is now.
pub fn pin_move<T>(tabs: &mut Vec<T>, i: usize, pinned: impl Fn(&T) -> bool) -> usize {
    let t = tabs.remove(i);
    let to = tabs.iter().take_while(|t| pinned(t)).count();
    tabs.insert(to, t);
    to
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Good,
    Warning,
    Error,
}

/// Its words, and what they do.
pub type NoteAction = (String, Rc<dyn Fn(&mut Ide)>);

/// A message with things to do about it.
#[derive(Clone)]
pub struct Note {
    pub title: String,
    pub text: String,
    pub tone: Tone,
    pub actions: Vec<NoteAction>,
    pub at: SystemTime,
    pub since: Instant,
    /// Shown over the window until then.
    pub balloon: bool,
}

/// The tool windows that are open, and how large they are.
pub struct Layout {
    pub left: &'static str,
    pub right: &'static str,
    pub bottom: &'static str,
    pub left_size: f32,
    pub right_size: f32,
    pub bottom_size: f32,
    /// Gets the keyboard when it is drawn next.
    pub focus: &'static str,
}

#[derive(Clone, Copy)]
pub struct WindowInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub side: Side,
    pub keys: &'static str,
}

/// The found places of a usage search or a text search.
#[derive(Default)]
pub struct Found {
    pub title: String,
    pub hits: Vec<search::Hit>,
    pub busy: bool,
}

pub struct Ide {
    pub name: &'static str,
    pub version: &'static str,
    /// Where its releases are: see `Product::releases`.
    pub releases: &'static str,
    /// Whether this run has looked for a newer version yet.
    pub updates_asked: bool,
    pub about: &'static str,
    pub tile: &'static [u8],
    pub tile_small: &'static [u8],
    pub ctx: egui::Context,
    pub env: Env,
    pub settings: Settings,
    /// The settings as they were last read or saved: what this window changed since is
    /// what it saves, on top of what other windows saved.
    pub settings_base: Settings,
    /// When the settings file was last read or written by this window.
    pub settings_time: Option<std::time::SystemTime>,
    pub memory: Memory,
    pub registry: Arc<Registry>,
    pub syntaxes: Arc<Syntaxes>,
    pub actions: Rc<Vec<Action>>,
    pub keymap: Keymap,
    pub windows: Vec<WindowInfo>,
    pub corners: Vec<Corner>,
    pub completers: Vec<Completer>,
    pub previews: Vec<Preview>,
    pub settings_pages: Vec<SettingsPage>,
    pub ticks: Vec<fn(&mut Ide)>,
    pub editor_hooks: Vec<crate::ext::EditorHook>,
    pub colors: Vec<crate::ext::ColorFinder>,
    pub pictures: Vec<crate::ext::PictureFinder>,
    /// What plugins keep from frame to frame, one value of each type: see `part`.
    parts: HashMap<TypeId, Box<dyn Any>>,
    /// The themes to choose from.
    pub looks: crate::looks::Looks,
    /// Every plugin, and what it adds.
    pub plugins: Vec<crate::plugins::PluginInfo>,
    /// The plugins chosen on the command line, for this run only.
    pub plugin_choice: daedalus_platform::plugins::Selection,
    /// The plugins turned off in the settings when the IDE started.
    pub disabled_at_start: Vec<String>,
    /// Plugins installed since the IDE started (id, name and version), and those
    /// uninstalled (id): they come and go at the next start.
    pub plugins_added: Vec<(String, String, String)>,
    pub plugins_removed: Vec<String>,
    pub jobs: Jobs<Ide>,

    pub project: Option<Project>,
    /// Without trust nothing of the project is run or read by tools.
    pub trusted: bool,
    /// Every file worth finding.
    pub files: Arc<Vec<PathBuf>>,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub split: Option<Split>,
    pub next_id: u64,
    pub layout: Layout,
    /// The tool window one works in: its stripe button is in the product's colour.
    /// Empty while one works in the editor.
    pub active_window: &'static str,
    pub git: Option<RepoState>,
    git_busy: bool,
    git_again: bool,
    pub code: Code,
    pub runs: Runs,
    /// What the last run of tests found.
    pub tests: crate::tests::Tests,
    pub debug: Debug,
    pub notes: Vec<Note>,
    pub dialogs: Vec<Box<dyn Dialog>>,
    /// Files Settings writes on OK or Apply, as they will be (see `settings_pages`).
    pub settings_files: std::collections::BTreeMap<PathBuf, String>,
    pub found: Found,
    pub bookmarks: Vec<(PathBuf, usize)>,
    /// Goes up when files came or went, so the tree reads them again.
    pub tree_version: u64,
    /// The tree shows and selects this file next.
    pub reveal: Option<PathBuf>,
    pub expanded: Vec<PathBuf>,
    back: Vec<(PathBuf, usize)>,
    forward: Vec<(PathBuf, usize)>,
    pub focus_editor: bool,
    /// Zen mode: the whole screen is the editor, nothing else is shown.
    pub zen: bool,
    /// The tool windows that were open before Zen mode.
    zen_windows: [&'static str; 3],
    /// Where text was last changed, for Last Edit Location.
    pub last_edit: Option<(PathBuf, usize)>,
    /// The tab shown and its text's version, to notice any change: typed, or made by an action.
    pub edit_seen: Option<(u64, u64)>,
    /// Symbols of the whole project for Search Everywhere: the query, what the
    /// servers answered so far, and a count that grows with each answer.
    pub live_symbols: (String, Vec<(String, lsp::Location, u64)>, u64),
    /// How many servers were asked for `live_symbols`: one more that is ready asks again.
    pub live_symbols_asked: usize,
    pub commit_message: String,
    /// A commit just ended, well or not.
    pub committed: bool,
    pub quit: bool,
    /// Start again once the window has closed (plugins turned on or off).
    pub restart: bool,
    /// A look for changed files is under way.
    pub watching: bool,
    /// Files in the order they were looked at.
    pub seen: Vec<PathBuf>,
    /// Files whose tabs were closed, the last one last: for Reopen Closed Tab.
    pub closed: Vec<PathBuf>,
}

pub struct Setup {
    pub name: &'static str,
    pub version: &'static str,
    pub releases: &'static str,
    pub about: &'static str,
    pub tile: &'static [u8],
    pub tile_small: &'static [u8],
    pub registry: Registry,
    pub actions: Vec<Action>,
    pub windows: Vec<WindowInfo>,
    pub corners: Vec<Corner>,
    pub completers: Vec<Completer>,
    pub previews: Vec<Preview>,
    pub settings_pages: Vec<SettingsPage>,
    pub ticks: Vec<fn(&mut Ide)>,
    pub editor_hooks: Vec<crate::ext::EditorHook>,
    pub colors: Vec<crate::ext::ColorFinder>,
    pub pictures: Vec<crate::ext::PictureFinder>,
    pub plugins: Vec<crate::plugins::PluginInfo>,
}

fn settings_time(config: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(config.join("settings.toml"))
        .and_then(|m| m.modified())
        .ok()
}

impl Ide {
    /// What New Project left for this project: its files open, its commands in the
    /// Terminal. In whichever window opens it.
    fn run_setup(&mut self) {
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        let Some(s) = daedalus_platform::windows::Setup::take(&self.env.config, &root) else {
            return;
        };
        for f in &s.open {
            self.open(&root.join(f));
        }
        if s.script.trim().is_empty() {
            return;
        }
        let Some(sh) = self.env.find("sh") else {
            self.note(Tone::Error, "The commands did not run", "No shell (sh) was found.");
            return;
        };
        let when = (!s.git_when.is_empty()).then_some(s.git_when.as_str());
        crate::run::run_script(self, &s.title, &sh, &s.script, &root, when);
    }

    pub fn new(ctx: egui::Context, env: Env, s: Setup) -> Self {
        let settings = Settings::load(&env.config);
        let read_at = settings_time(&env.config);
        let memory = Memory::load(&env.config);
        let wake = ctx.clone();
        let syntaxes = Syntaxes::new(&s.registry);
        let keymap = Keymap::new(&s.actions, &settings.keymap);
        let looks = crate::looks::Looks::new(&s.registry, &env.config);
        let mut ide = Self {
            name: s.name,
            version: s.version,
            releases: s.releases,
            updates_asked: false,
            about: s.about,
            tile: s.tile,
            tile_small: s.tile_small,
            ctx,
            env,
            settings_base: settings.clone(),
            settings_time: read_at,
            settings,
            memory,
            registry: Arc::new(s.registry),
            syntaxes: Arc::new(syntaxes),
            actions: Rc::new(s.actions),
            keymap,
            windows: s.windows,
            corners: s.corners,
            completers: s.completers,
            previews: s.previews,
            settings_pages: s.settings_pages,
            ticks: s.ticks,
            editor_hooks: s.editor_hooks,
            colors: s.colors,
            pictures: s.pictures,
            parts: HashMap::new(),
            looks,
            plugins: s.plugins,
            plugin_choice: daedalus_platform::plugins::Selection::default(),
            disabled_at_start: Vec::new(),
            plugins_added: Vec::new(),
            plugins_removed: Vec::new(),
            jobs: Jobs::new(move || wake.request_repaint()),
            project: None,
            trusted: false,
            files: Arc::default(),
            tabs: Vec::new(),
            active: 0,
            split: None,
            next_id: 1,
            layout: Layout {
                left: "project",
                right: "",
                bottom: "",
                left_size: 292.0,
                right_size: 320.0,
                bottom_size: 232.0,
                focus: "",
            },
            active_window: "",
            git: None,
            git_busy: false,
            git_again: false,
            code: Code::default(),
            runs: Runs::default(),
            tests: crate::tests::Tests::default(),
            debug: Debug::default(),
            notes: Vec::new(),
            dialogs: Vec::new(),
            settings_files: std::collections::BTreeMap::new(),
            found: Found::default(),
            bookmarks: Vec::new(),
            tree_version: 0,
            reveal: None,
            expanded: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            focus_editor: false,
            zen: false,
            zen_windows: ["", "", ""],
            last_edit: None,
            edit_seen: None,
            live_symbols: (String::new(), Vec::new(), 0),
            live_symbols_asked: 0,
            commit_message: String::new(),
            committed: false,
            quit: false,
            restart: false,
            watching: false,
            seen: Vec::new(),
            closed: Vec::new(),
        };
        ide.apply_look();
        daedalus_platform::windows::register(&ide.env.config, None);
        let home = ide.env.home.clone();
        ide.jobs.run(
            move || Env::shell_path(&home),
            |ide, path| {
                ide.env.add_path(path);
                // A server may only be found now.
                ide.code.retry_missing();
            },
        );
        ide
    }

    // ---- settings -----------------------------------------------------------

    /// Puts the chosen theme, colours and size in use. Mistakes in a theme are told
    /// once, and what cannot be used is left as the built-in Dark.
    pub fn apply_look(&mut self) {
        self.follow_file_settings();
        let s = &self.settings;
        let system_dark = self.ctx.system_theme() != Some(egui::Theme::Light);
        let (t, problems) = self
            .looks
            .make(&s.theme, &s.scheme, &s.accent, &s.code_colors, system_dark);
        theme::set(&self.ctx, t);
        theme::set_ui_size(&self.ctx, self.settings.ui_font_size);
        self.ctx.set_zoom_factor(self.settings.zoom);
        self.apply_fonts();
        self.apply_icons();
        if problems != self.looks.told {
            self.looks.told = problems.clone();
            if !problems.is_empty() {
                self.note(
                    Tone::Warning,
                    "Some colours of the theme are not used",
                    &problems.join("\n"),
                );
            }
        }
    }

    /// Puts the chosen fonts in use, once the fonts of the computer are known. A font
    /// that cannot be read is told once, and the bundled one is used.
    pub fn apply_fonts(&mut self) {
        let s = &self.settings;
        let want = (s.editor_font.clone(), s.editor_fallback.clone(), s.ui_font.clone());
        if want == self.looks.fonts_now {
            return;
        }
        let Some(families) = self.looks.families.clone() else {
            self.find_fonts();
            return;
        };
        let (chosen, problems) = crate::fonts::choose(&families, &want.0, &want.1, &want.2);
        theme::set_fonts(&self.ctx, &chosen);
        self.looks.fonts_now = want;
        if problems != self.looks.fonts_told {
            self.looks.fonts_told = problems.clone();
            if !problems.is_empty() {
                self.note(Tone::Warning, "The bundled font is used", &problems.join("\n"));
            }
        }
    }

    /// Puts the chosen icon pack in use: the user's, else the theme's, else none.
    pub fn apply_icons(&mut self) {
        let mut pack = self.settings.icons.clone();
        if pack.is_empty() {
            let theme = &self.settings.theme;
            let named = self
                .looks
                .get(theme)
                .and_then(|c| c.file.as_ref().ok())
                .map(|f| f.icons.clone())
                .unwrap_or_default();
            if !named.is_empty() {
                pack = if self.registry.icon_packs.iter().any(|p| p.id == named) {
                    named
                } else {
                    format!("folder:{named}")
                };
            }
        }
        if pack == self.looks.pack_now {
            return;
        }
        self.looks.pack_now = pack.clone();
        match crate::looks::pack_icons(&pack, &self.registry, &self.env.config) {
            Ok(files) => {
                let broken = crate::icons::use_pack(&files);
                if !broken.is_empty() {
                    let text = format!(
                        "These cannot be drawn, so the built-in ones are used: {}",
                        broken.join(", ")
                    );
                    self.note(Tone::Warning, "Some icons of the pack are not used", &text);
                }
            }
            Err(e) => {
                crate::icons::use_pack(&[]);
                self.note(Tone::Warning, "The icon pack cannot be read", &e);
            }
        }
    }

    /// Looks for the fonts of the computer and of the fonts folder, away from the window.
    pub fn find_fonts(&mut self) {
        if self.looks.looking {
            return;
        }
        self.looks.looking = true;
        let config = self.env.config.clone();
        self.jobs.run(
            move || crate::fonts::scan(&config),
            |ide, (families, broken)| {
                ide.looks.looking = false;
                ide.looks.families = Some(Arc::new(families));
                if !broken.is_empty() {
                    let files: Vec<String> = broken.iter().map(|f| format!("{f} cannot be read.")).collect();
                    ide.note(
                        Tone::Warning,
                        "Some files of the fonts folder are left out",
                        &files.join("\n"),
                    );
                }
                // Read again: a font may have changed, though its name did not.
                ide.looks.fonts_now = Default::default();
                ide.apply_fonts();
            },
        );
    }

    /// Every open file, after its project's `.editorconfig` changed.
    pub fn read_styles_again(&mut self) {
        for t in &mut self.tabs {
            if let Content::Editor(e) = &mut t.content {
                e.read_style_again();
            }
        }
    }

    /// File types and left-out names as Settings says: open files whose language
    /// changes are opened again as the new one.
    pub fn follow_file_settings(&mut self) {
        let types: Vec<(String, String)> = self.settings.file_types.clone().into_iter().collect();
        let same = self.registry.user_types.read().is_ok_and(|t| *t == types);
        let ignored_before = daedalus_platform::project::list_ignored();
        daedalus_platform::project::set_ignored(&self.settings.ignored);
        if !same {
            if let Ok(mut t) = self.registry.user_types.write() {
                *t = types;
            }
            for t in &mut self.tabs {
                let Some(path) = t.path.clone() else { continue };
                if let Content::Editor(e) = &mut t.content {
                    let now = self.registry.language_of(&path).map(|l| l.id);
                    if e.language.as_ref().map(|l| l.id) != now {
                        self.code.closed(&path);
                        e.renamed(&path, &self.registry, &self.syntaxes);
                    }
                }
            }
        }
        if !same || ignored_before != self.settings.ignored {
            self.files_changed();
        }
    }

    /// The live templates Tab makes: the user's own first, then the plugins' that are on.
    pub fn live_templates(&self) -> Vec<daedalus_platform::ext::LiveTemplate> {
        let s = &self.settings;
        let mut all = s.live_templates.clone();
        all.extend(
            self.registry
                .live_templates
                .iter()
                .filter(|t| !s.templates_off.contains(&t.key()))
                .cloned(),
        );
        all
    }

    pub fn save_settings(&mut self) {
        match self.settings.save_changes(&self.settings_base, &self.env.config) {
            Ok(merged) => {
                // What another window changed meanwhile shows here too.
                let others = merged != self.settings;
                self.settings = merged.clone();
                self.settings_base = merged;
                self.settings_time = settings_time(&self.env.config);
                if others {
                    self.apply_look();
                }
            }
            Err(e) => self.note(Tone::Error, "The settings were not saved", &e),
        }
        self.keymap = Keymap::new(&self.actions, &self.settings.keymap);
    }

    /// Another window saved its settings: this one takes them.
    pub fn settings_from_disk(&mut self) {
        let now = settings_time(&self.env.config);
        if now == self.settings_time {
            return;
        }
        self.settings_time = now;
        let read = Settings::load(&self.env.config);
        if read != self.settings {
            self.settings = read.clone();
            self.settings_base = read;
            self.keymap = Keymap::new(&self.actions, &self.settings.keymap);
            self.apply_look();
        }
    }

    pub fn remember(&mut self) {
        if let Some(root) = self.project.as_ref().map(|p| p.root.clone()) {
            let mut carets = std::collections::BTreeMap::new();
            let (mut open, mut pinned) = (Vec::new(), Vec::new());
            for t in &self.tabs {
                if let (Some(p), Content::Editor(e)) = (&t.path, &t.content) {
                    if t.pinned {
                        pinned.push(p.clone());
                    }
                    open.push(p.clone());
                    carets.insert(p.to_string_lossy().into_owned(), e.carets.primary().head);
                }
            }
            let active = self.tabs.get(self.active).and_then(|t| t.path.clone());
            let windows = [self.layout.left, self.layout.right, self.layout.bottom].map(str::to_string);
            let run = self.runs.selected.clone();
            let trusted = self.trusted;
            let breakpoints = self
                .debug
                .breakpoints
                .iter()
                .map(|b| (b.file.clone(), b.line))
                .collect();
            let (expanded, bookmarks) = (self.expanded.clone(), self.bookmarks.clone());
            let m = self.memory.project(&root);
            m.open = open;
            m.pinned = pinned;
            m.active = active;
            m.carets = carets;
            m.expanded = expanded;
            m.bookmarks = bookmarks;
            m.breakpoints = breakpoints;
            m.windows = Some(windows);
            m.run = run;
            m.trusted = trusted;
        }
        self.memory.save(&self.env.config).ok();
    }

    // ---- messages -----------------------------------------------------------

    /// A plugin's own state in this window, made the first time it is asked for.
    pub fn part<T: Default + 'static>(&mut self) -> &mut T {
        self.parts
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut()
            .expect("kept by its own type")
    }

    pub fn note(&mut self, tone: Tone, title: &str, text: &str) {
        self.note_with(tone, title, text, Vec::new());
    }

    pub fn note_with(&mut self, tone: Tone, title: &str, text: &str, actions: Vec<NoteAction>) {
        // The same message twice is one message.
        self.notes.retain(|n| n.title != title || n.text != text);
        self.notes.push(Note {
            title: title.into(),
            text: text.trim().chars().take(1500).collect(),
            tone,
            actions,
            at: SystemTime::now(),
            since: Instant::now(),
            balloon: true,
        });
        if self.notes.len() > 100 {
            self.notes.remove(0);
        }
    }

    // ---- projects -----------------------------------------------------------

    /// Opens a project: in this window, or a new one, as the user chose. A project that
    /// another window has open comes to the front there instead.
    pub fn open_project(&mut self, root: &Path) {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        if self.project.as_ref().is_some_and(|p| p.root == root) {
            return;
        }
        if let Some(pid) = daedalus_platform::windows::window_with(&self.env.config, &root) {
            if !crate::desktop::raise_window_of(pid) {
                self.note(
                    Tone::Info,
                    "The project is open in another window",
                    &self.env.short(&root),
                );
            }
            return;
        }
        if self.project.is_none() {
            return self.open_project_here(&root);
        }
        match self.settings.open_project_in.as_str() {
            "this" => self.open_project_here(&root),
            "new" => self.open_in_new_window(&root),
            _ => self.dialogs.push(Box::new(crate::dialogs::OpenWhere::new(&root))),
        }
    }

    /// In a window of its own: another program, which outlives this one.
    pub fn open_in_new_window(&mut self, root: &Path) {
        // What the new window reads (trust, recent projects) is on disk first.
        self.memory.opened(root);
        self.remember();
        if let Err(e) = daedalus_platform::process::start_window(&[root.as_os_str().to_owned()]) {
            self.note(Tone::Error, "The project was not opened", &e);
        }
    }

    pub fn open_project_here(&mut self, root: &Path) {
        let project = match Project::open(root) {
            Ok(p) => p,
            Err(e) => {
                self.memory.forget(root);
                self.note(Tone::Error, "The project was not opened", &e);
                return;
            }
        };
        if self.project.is_some() && !self.close_project() {
            return;
        }
        self.memory.opened(&project.root);
        let m = self.memory.project(&project.root).clone();
        self.trusted = m.trusted;
        // The runtime the project was made with comes first for all it runs.
        self.env.put_first(m.programs.clone());
        self.expanded = if m.expanded.is_empty() {
            vec![project.root.clone()]
        } else {
            m.expanded
        };
        self.bookmarks = m.bookmarks;
        self.runs.selected = m.run;
        for (file, line) in &m.breakpoints {
            self.debug.toggle(file, *line);
        }
        if let Some(w) = m.windows {
            let find = |id: &str| self.windows.iter().find(|w| w.id == id).map_or("", |w| w.id);
            // What runs is gone, so its window stays closed.
            (self.layout.left, self.layout.right, self.layout.bottom) = (find(&w[0]), find(&w[1]), "");
        }
        self.project = Some(project);
        for p in m.open.iter().filter(|p| p.is_file()) {
            self.open(p);
            let at = m.carets.get(&*p.to_string_lossy()).copied();
            if let (Some(at), Some(e)) = (at, self.editor_mut()) {
                e.go_to(at);
            }
            if m.pinned.contains(p) {
                self.toggle_pin(self.active);
            }
        }
        if let Some(i) = self.tabs.iter().position(|t| t.path.is_some() && t.path == m.active) {
            self.active = i;
        }
        self.back.clear();
        self.forward.clear();
        self.files_changed();
        self.remember();
        daedalus_platform::windows::register(&self.env.config, self.project.as_ref().map(|p| p.root.as_path()));
        self.run_setup();
        if !self.trusted {
            self.dialogs.push(Box::new(crate::dialogs::Trust));
        }
    }

    /// `false` if something is unsaved and the user must decide first.
    pub fn close_project(&mut self) -> bool {
        self.save_all();
        if self
            .tabs
            .iter()
            .any(|t| matches!(&t.content, Content::Editor(e) if e.buffer.is_dirty()))
        {
            self.note(Tone::Error, "The project stays open", "A file could not be saved.");
            return false;
        }
        self.remember();
        self.runs.stop_all();
        self.code.restart();
        self.debug = Debug::default();
        self.tabs.clear();
        self.active = 0;
        self.project = None;
        self.env.put_first(None);
        self.git = None;
        self.files = Arc::default();
        self.found = Found::default();
        self.seen.clear();
        self.commit_message.clear();
        self.set_zen(false);
        self.last_edit = None;
        self.closed.clear();
        daedalus_platform::windows::register(&self.env.config, None);
        true
    }

    /// Zen mode on or off. Tool windows close while it is on and come back after.
    pub fn set_zen(&mut self, on: bool) {
        if on == self.zen {
            return;
        }
        self.zen = on;
        let l = &mut self.layout;
        if on {
            self.zen_windows = [l.left, l.right, l.bottom];
            (l.left, l.right, l.bottom) = ("", "", "");
        } else {
            // A window opened meanwhile stays; the others come back.
            for (slot, was) in [&mut l.left, &mut l.right, &mut l.bottom]
                .into_iter()
                .zip(self.zen_windows)
            {
                if slot.is_empty() {
                    *slot = was;
                }
            }
        }
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        self.focus_editor = true;
    }

    pub fn trust(&mut self) {
        self.trusted = true;
        self.remember();
        self.files_changed();
    }

    /// Reads the file list, the run configurations and Git again.
    pub fn files_changed(&mut self) {
        self.tree_version += 1;
        self.code.look_again();
        let Some(p) = self.project.clone() else { return };
        let registry = self.registry.clone();
        self.jobs.run(
            move || {
                let files = search::files(&p.root, &registry.generated_dirs);
                let runs = p.runs(&registry);
                (p, files, runs)
            },
            |ide, (p, files, runs)| {
                if ide.project.as_ref() == Some(&p) {
                    ide.files = Arc::new(files);
                    ide.set_runs(runs);
                }
            },
        );
        self.refresh_git();
    }

    pub fn refresh_git(&mut self) {
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        if self.git_busy {
            self.git_again = true;
            return;
        }
        self.git_busy = true;
        self.jobs.run(
            move || (git::state(&root), root),
            |ide, (state, root)| {
                ide.git_busy = false;
                if ide.project.as_ref().is_some_and(|p| p.root == root) {
                    let head = |g: &Option<RepoState>| g.as_ref().map(|g| (g.branch.clone(), g.ahead, g.has_commits));
                    let moved = head(&ide.git) != head(&state);
                    ide.git = state;
                    if moved {
                        for t in &mut ide.tabs {
                            if let Content::Editor(e) = &mut t.content {
                                e.head = None;
                                e.blame = None;
                            }
                        }
                    }
                }
                if std::mem::take(&mut ide.git_again) {
                    ide.refresh_git();
                }
            },
        );
    }

    /// Runs `git` off the UI thread and says how it went.
    pub fn git_run(&mut self, args: &[&str], done: &str) {
        let Some(root) = self.git.as_ref().map(|g| g.root.clone()) else {
            return;
        };
        let (env, args, done) = (
            self.env.clone(),
            args.iter().map(|a| (*a).to_string()).collect::<Vec<_>>(),
            done.to_string(),
        );
        self.save_all();
        self.jobs.run(
            move || git::run(&env, &root, &args.iter().map(String::as_str).collect::<Vec<_>>()),
            move |ide, r| {
                match r {
                    Ok(_) if done.is_empty() => {}
                    Ok(_) => ide.note(Tone::Good, &done, ""),
                    Err(e) => ide.note(Tone::Error, "Git could not do that", &e),
                }
                ide.reload_changed();
                ide.files_changed();
            },
        );
    }

    // ---- tabs and files -----------------------------------------------------

    /// The editor of the chosen tab; for a second view, the editor of its file.
    pub fn editor(&self) -> Option<&Editor> {
        match self.tabs.get(self.text_of(self.active)).map(|t| &t.content) {
            Some(Content::Editor(e)) => Some(e),
            _ => None,
        }
    }

    pub fn editor_mut(&mut self) -> Option<&mut Editor> {
        self.settle_views();
        let at = self.text_of(self.active);
        match self.tabs.get_mut(at).map(|t| &mut t.content) {
            Some(Content::Editor(e)) => Some(e),
            _ => None,
        }
    }

    /// The tab that holds the text shown in tab `i`: itself, or for a second view
    /// the tab of its file.
    pub fn text_of(&self, i: usize) -> usize {
        match self.tabs.get(i).map(|t| &t.content) {
            Some(Content::Mirror(m)) => self.tabs.iter().position(|t| t.id == m.of).unwrap_or(i),
            _ => i,
        }
    }

    // ---- the split ----------------------------------------------------------

    /// The pane of the chosen tab.
    pub fn focused_pane(&self) -> u8 {
        self.tabs.get(self.active).map_or(0, |t| t.pane)
    }

    /// The tab shown in `pane`.
    pub fn shown_in(&self, pane: u8) -> Option<usize> {
        if self.focused_pane() == pane {
            return (self.active < self.tabs.len()).then_some(self.active);
        }
        let other = self.split.as_ref()?.other;
        self.tabs.iter().position(|t| t.id == other)
    }

    /// Splits the editor area, with the chosen file in both panes, or turns a split
    /// the other way. There are two panes at most.
    pub fn split(&mut self, down: bool) {
        if let Some(s) = &mut self.split {
            s.down = down;
            return;
        }
        let at = self.text_of(self.active);
        let Some(t) = self.tabs.get(at) else { return };
        let (of, title, path) = (t.id, t.title.clone(), t.path.clone());
        let Content::Editor(e) = &t.content else {
            // What is not text is moved over, if something stays behind.
            if self.tabs.len() > 1 {
                self.split = Some(Split {
                    down,
                    share: 0.5,
                    other: 0,
                    last: of,
                });
                self.move_to_other_pane();
            }
            return;
        };
        let id = self.next_id;
        let view = crate::editor::View::of(e, id);
        self.split = Some(Split {
            down,
            share: 0.5,
            other: of,
            last: of,
        });
        self.next_id += 1;
        self.tabs.insert(
            at + 1,
            Tab {
                id,
                title,
                path,
                content: Content::Mirror(Box::new(Mirror {
                    of,
                    view,
                    swapped: false,
                })),
                pinned: false,
                pane: 1,
            },
        );
        self.active = at + 1;
        self.settle_views();
        self.focus_editor = true;
    }

    /// Moves the chosen tab to the other pane, splitting if there is none.
    pub fn move_to_other_pane(&mut self) {
        let Some(t) = self.tabs.get(self.active) else { return };
        let to = 1 - t.pane;
        let id = t.id;
        if self.split.is_none() {
            if self.tabs.len() < 2 {
                return;
            }
            self.split = Some(Split {
                down: false,
                share: 0.5,
                other: 0,
                last: id,
            });
        }
        // A second view going where its file is shown is not needed.
        let file = match &self.tabs[self.active].content {
            Content::Mirror(m) => Some(m.of),
            _ => self.tabs.iter().find_map(|o| match &o.content {
                Content::Mirror(m) if m.of == id => Some(o.id),
                _ => None,
            }),
        };
        if let Some(f) = file
            && self.tabs.iter().any(|o| o.id == f && o.pane == to)
        {
            if let Some(i) = self.tabs.iter().position(|o| o.id == f) {
                let mirror = if matches!(self.tabs[self.active].content, Content::Mirror(_)) {
                    self.active
                } else {
                    i
                };
                self.active = if mirror == i { self.active } else { i };
                self.drop_mirror(mirror);
            }
        } else {
            self.tabs[self.active].pane = to;
        }
        if let Some(s) = &mut self.split {
            s.last = 0;
        }
        self.settle_views();
        self.focus_editor = true;
    }

    /// Puts all the tabs in one pane again.
    pub fn unsplit(&mut self) {
        let chosen = self.tabs.get(self.text_of(self.active)).map(|t| t.id);
        while let Some(i) = self.tabs.iter().position(|t| matches!(t.content, Content::Mirror(_))) {
            self.drop_mirror(i);
        }
        for t in &mut self.tabs {
            t.pane = 0;
        }
        self.split = None;
        if let Some(i) = self.tabs.iter().position(|t| Some(t.id) == chosen) {
            self.active = i;
        }
    }

    /// Takes away the second view at `i`, its file's editor keeping its own view.
    fn drop_mirror(&mut self, i: usize) {
        let Some(Tab {
            content: Content::Mirror(m),
            ..
        }) = self.tabs.get_mut(i)
        else {
            return;
        };
        let (of, swapped) = (m.of, m.swapped);
        let mut view = std::mem::take(&mut m.view);
        if swapped && let Some(Content::Editor(e)) = self.tabs.iter_mut().find(|t| t.id == of).map(|t| &mut t.content) {
            e.swap_view(&mut view);
        }
        let id = self.tabs[i].id;
        self.tabs.remove(i);
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if let Some(s) = &mut self.split
            && s.other == id
        {
            s.other = of;
        }
    }

    /// Keeps the split right after tabs were chosen, opened or closed: the editor of
    /// a file in both panes holds the view of the chosen one, the pane without the
    /// focus shows the tab chosen in it last, and an empty pane goes away.
    pub fn settle_views(&mut self) {
        let Some(s) = &self.split else { return };
        let Some(now) = self.tabs.get(self.active) else {
            self.unsplit();
            return;
        };
        let (now_id, pane) = (now.id, now.pane);
        let last = s.last;
        let mut other = s.other;
        // Focus moved to the other pane: what had it is shown in the pane left.
        if let Some(l) = self.tabs.iter().find(|t| t.id == last)
            && l.pane != pane
        {
            other = last;
        }
        if !self.tabs.iter().any(|t| t.id == other && t.pane != pane) {
            match self.tabs.iter().find(|t| t.pane != pane) {
                Some(t) => other = t.id,
                None => {
                    self.unsplit();
                    return;
                }
            }
        }
        if let Some(s) = &mut self.split {
            (s.other, s.last) = (other, now_id);
        }
        // Each second view: its editor holds the view of the chosen one of the two.
        let mirrors: Vec<(usize, u64, bool)> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match &t.content {
                Content::Mirror(m) => Some((i, m.of, m.swapped)),
                _ => None,
            })
            .collect();
        for (i, of, swapped) in mirrors {
            let want = self.tabs[i].id == now_id;
            if want != swapped {
                self.swap_mirror(i, of);
            }
        }
    }

    /// Changes over the view held by the editor of `of` and the one waiting in the
    /// second view at `i`.
    pub fn swap_mirror(&mut self, i: usize, of: u64) {
        let Some(at) = self.tabs.iter().position(|t| t.id == of) else {
            return;
        };
        let mut content = std::mem::replace(&mut self.tabs[i].content, Content::Away);
        if let (Content::Mirror(m), Content::Editor(e)) = (&mut content, &mut self.tabs[at].content) {
            e.swap_view(&mut m.view);
            m.swapped = !m.swapped;
        }
        self.tabs[i].content = content;
    }

    pub fn editor_of(&mut self, path: &Path) -> Option<&mut Editor> {
        self.tabs.iter_mut().find_map(|t| match &mut t.content {
            Content::Editor(e) if e.path == path => Some(&mut **e),
            _ => None,
        })
    }

    pub fn active_path(&self) -> Option<PathBuf> {
        self.tabs.get(self.active).and_then(|t| t.path.clone())
    }

    /// Opens a file in a tab, or shows the tab it has.
    pub fn open(&mut self, path: &Path) {
        self.push_place();
        self.saw(path);
        // A file open in both panes is shown in the pane with the focus.
        let pane = self.focused_pane();
        let open = |t: &Tab| t.path.as_deref() == Some(path) && !matches!(t.content, Content::Diff(_));
        if let Some(i) =
            (self.tabs.iter().position(|t| open(t) && t.pane == pane)).or_else(|| self.tabs.iter().position(open))
        {
            self.active = i;
            self.focus_editor = true;
            return;
        }
        let picture = crate::picture::Picture::open(path);
        let content = match project::read_text(path) {
            _ if picture.is_some() => picture.map_or(Content::Away, |p| Content::Picture(Box::new(p))),
            Ok(text) => {
                let mut e = Editor::new(path, &text, &self.registry, &self.syntaxes);
                e.buffer.set_bom(project::has_bom(path));
                Content::Editor(Box::new(e))
            }
            Err(e) => Content::Message(e),
        };
        let title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.add_tab(title, Some(path.to_path_buf()), content);
        self.focus_editor = true;
    }

    fn saw(&mut self, path: &Path) {
        self.seen.retain(|p| p != path);
        self.seen.push(path.to_path_buf());
        if self.seen.len() > 60 {
            self.seen.remove(0);
        }
    }

    pub fn add_tab(&mut self, title: String, path: Option<PathBuf>, content: Content) {
        let id = self.next_id;
        self.next_id += 1;
        let first_free = self.tabs.iter().take_while(|t| t.pinned).count();
        let at = if self.tabs.is_empty() {
            0
        } else {
            (self.active + 1).min(self.tabs.len()).max(first_free)
        };
        self.tabs.insert(
            at,
            Tab {
                id,
                title,
                path,
                content,
                pinned: false,
                pane: self.focused_pane(),
            },
        );
        self.active = at;
    }

    /// Goes back to where text was last changed.
    pub fn go_to_last_edit(&mut self) {
        let Some((path, at)) = self.last_edit.clone() else {
            return;
        };
        if !path.is_file() {
            return;
        }
        self.open(&path);
        if let Some(e) = self.editor_mut() {
            e.go_to(at.min(e.buffer.rope().len_chars()));
        }
        self.focus_editor = true;
    }

    /// Pins or unpins a tab; the tab shown stays shown.
    pub fn toggle_pin(&mut self, i: usize) {
        let Some(t) = self.tabs.get_mut(i) else { return };
        t.pinned = !t.pinned;
        let shown = self.tabs.get(self.active).map(|t| t.id);
        pin_move(&mut self.tabs, i, |t| t.pinned);
        if let Some(i) = self.tabs.iter().position(|t| Some(t.id) == shown) {
            self.active = i;
        }
        self.remember();
    }

    /// Opens a file at a line and column (from 0).
    pub fn open_at(&mut self, path: &Path, line: usize, col: usize) {
        self.open(path);
        if let Some(e) = self.editor_mut() {
            let at = e.buffer.pos(line, col);
            e.go_to(at);
        }
    }

    pub fn open_location(&mut self, l: &lsp::Location) {
        self.open(&l.path);
        if let Some(e) = self.editor_mut() {
            let at = l.range.start.at(&e.buffer);
            e.go_to(at);
        }
    }

    pub fn show_diff(&mut self, title: &str, path: &Path, old: &str, new: &str, left: &str, right: &str) {
        let view = DiffView::new(path, old, new, left, right, &self.registry, &self.syntaxes);
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| matches!(t.content, Content::Diff(_)) && t.title == title)
        {
            self.tabs[i].content = Content::Diff(Box::new(view));
            self.active = i;
        } else {
            self.add_tab(title.into(), Some(path.to_path_buf()), Content::Diff(Box::new(view)));
        }
    }

    /// Closes a tab; its file is saved first.
    /// Opens the file of the tab closed last, if it is not open again already.
    pub fn reopen_closed(&mut self) {
        while let Some(p) = self.closed.pop() {
            let open = self.tabs.iter().any(|t| t.path.as_ref() == Some(&p));
            if !open && p.is_file() {
                self.open(&p);
                return;
            }
        }
    }

    pub fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if matches!(self.tabs[i].content, Content::Mirror(_)) {
            self.drop_mirror(i);
            self.settle_views();
            self.focus_editor = true;
            return;
        }
        if !self.save_tab(i) {
            return;
        }
        // A file shown in the other pane too stays open there.
        let id = self.tabs[i].id;
        if let Some(m) = self
            .tabs
            .iter()
            .position(|t| matches!(&t.content, Content::Mirror(m) if m.of == id))
        {
            let Content::Mirror(mut mirror) = std::mem::replace(&mut self.tabs[m].content, Content::Away) else {
                return;
            };
            let mut text = std::mem::replace(&mut self.tabs[i].content, Content::Away);
            if let Content::Editor(e) = &mut text
                && !mirror.swapped
            {
                e.swap_view(&mut mirror.view);
            }
            self.tabs[m].content = text;
            self.tabs.remove(i);
            if self.active > i || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
            self.settle_views();
            self.focus_editor = true;
            return;
        }
        let t = self.tabs.remove(i);
        if let (Some(p), Content::Editor(_)) = (&t.path, &t.content) {
            self.code.closed(p);
            self.closed.retain(|c| c != p);
            self.closed.push(p.clone());
        }
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        // The tab chosen next is in the pane of the one closed, if any is left there.
        if self.split.is_some()
            && self.tabs.get(self.active).is_some_and(|n| n.pane != t.pane)
            && let Some(n) = (0..self.tabs.len())
                .rev()
                .find(|&n| self.tabs[n].pane == t.pane && n < i.max(1))
                .or_else(|| self.tabs.iter().position(|n| n.pane == t.pane))
        {
            self.active = n;
        }
        self.settle_views();
        self.focus_editor = true;
    }

    /// `false` if it could not be saved.
    fn save_tab(&mut self, i: usize) -> bool {
        // A second view's text is in the tab of its file.
        let i = self.text_of(i);
        let s = &self.settings;
        let (mut trim, mut newline) = (s.trim_on_save, s.final_newline);
        let Some(Tab {
            content: Content::Editor(e),
            ..
        }) = self.tabs.get_mut(i)
        else {
            return true;
        };
        if !e.buffer.is_dirty() {
            return true;
        }
        // The project's .editorconfig says it for its files.
        let style = daedalus_platform::editorconfig::style_of(&e.path);
        trim = style.flag("trim_trailing_whitespace").unwrap_or(trim);
        newline = style.flag("insert_final_newline").unwrap_or(newline);
        match style.get("end_of_line") {
            Some("crlf") => e.buffer.set_crlf(true),
            Some("lf") => e.buffer.set_crlf(false),
            _ => {}
        }
        e.tidy_for_save(trim, newline, &self.syntaxes);
        let path = e.path.clone();
        // What was there before the first change is a version too.
        if let Ok(old) = project::read_text(&path) {
            history::keep(&self.env.data, &path, &old);
        }
        history::keep(&self.env.data, &path, &e.buffer.rope().to_string());
        match project::write_file(&path, &e.buffer.to_disk()) {
            Ok(()) => {
                e.buffer.mark_saved();
                e.disk_time = project::modified(&path);
                self.code.saved(&path);
                if path
                    .file_name()
                    .is_some_and(|n| n == daedalus_platform::editorconfig::FILE)
                {
                    self.read_styles_again();
                }
                true
            }
            Err(err) => {
                self.note(Tone::Error, "The file was not saved", &err);
                false
            }
        }
    }

    pub fn save(&mut self) {
        if self.settings.format_on_save && self.editor().is_some() && crate::code::can_format(self) {
            crate::code::format(self, true);
            return;
        }
        self.save_now(self.active);
    }

    pub fn save_now(&mut self, i: usize) {
        self.save_tab(i);
        self.after_save();
    }

    fn after_save(&mut self) {
        self.refresh_git();
        // A saved file may hold run configurations.
        let Some(p) = self.project.clone() else { return };
        let registry = self.registry.clone();
        self.jobs.run(
            move || (p.runs(&registry), p),
            |ide, (runs, p)| {
                if ide.project.as_ref() == Some(&p) {
                    ide.set_runs(runs);
                }
            },
        );
    }

    /// The configurations read from the project, and why its file of them could not
    /// be read, said once.
    pub fn set_runs(&mut self, (configs, problem): (Vec<daedalus_platform::ext::RunConfig>, Option<String>)) {
        if problem.is_some() && problem != self.runs.problem {
            self.note(
                Tone::Error,
                "The run configurations could not be read",
                &format!(
                    "{}. Until it is corrected, they are not saved.",
                    problem.as_deref().unwrap_or_default()
                ),
            );
        }
        self.runs.problem = problem;
        self.runs.set_configs(configs);
    }

    pub fn save_all(&mut self) {
        let mut any = false;
        for i in 0..self.tabs.len() {
            if matches!(&self.tabs[i].content, Content::Editor(e) if e.buffer.is_dirty()) {
                any = true;
                self.save_tab(i);
            }
        }
        if any {
            self.after_save();
        }
    }

    /// Takes over files that another program changed.
    pub fn reload_changed(&mut self) {
        let mut lost = Vec::new();
        for t in &mut self.tabs {
            let Content::Editor(e) = &mut t.content else { continue };
            let now = project::modified(&e.path);
            if now == e.disk_time {
                continue;
            }
            e.disk_time = now;
            if now.is_none() {
                continue;
            }
            let Ok(text) = project::read_text(&e.path) else {
                continue;
            };
            if !e.buffer.is_dirty() {
                e.set_text(&text, &self.syntaxes);
                e.buffer.set_bom(project::has_bom(&e.path));
                e.buffer.mark_saved();
            } else if text != e.buffer.to_disk().trim_start_matches('\u{feff}') {
                lost.push(e.path.clone());
            }
        }
        for path in lost {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let p = path.clone();
            let load = Rc::new(move |ide: &mut Self| {
                let syntaxes = ide.syntaxes.clone();
                if let (Ok(text), Some(e)) = (project::read_text(&p), ide.editor_of(&p)) {
                    e.set_text(&text, &syntaxes);
                    e.buffer.set_bom(project::has_bom(&p));
                    e.buffer.mark_saved();
                }
            });
            self.note_with(
                Tone::Warning,
                &format!("{name} was changed by another program"),
                "Your version is in the editor and will replace it when you save.",
                vec![("Load the version on disk".into(), load)],
            );
        }
    }

    /// A file or folder got a new name: tabs and bookmarks follow it.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        let follow = |p: &Path| {
            p.strip_prefix(from).ok().map(|r| {
                if r.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(r)
                }
            })
        };
        for t in &mut self.tabs {
            let Some(new) = t.path.as_deref().and_then(follow) else {
                continue;
            };
            if let Some(old) = t.path.replace(new.clone()) {
                self.code.closed(&old);
            }
            t.title = new.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if let Content::Editor(e) = &mut t.content {
                e.renamed(&new, &self.registry, &self.syntaxes);
            }
        }
        for b in &mut self.bookmarks {
            if let Some(n) = follow(&b.0) {
                b.0 = n;
            }
        }
        for e in &mut self.expanded {
            if let Some(n) = follow(e) {
                *e = n;
            }
        }
        self.files_changed();
    }

    /// Moves a file to the IDE's trash. The message can bring it back.
    pub fn delete(&mut self, path: &Path) {
        for i in (0..self.tabs.len()).rev() {
            if self.tabs[i].path.as_deref().is_some_and(|p| p.starts_with(path)) {
                self.close_tab(i);
            }
        }
        match project::to_trash(path, &self.env.data.join("trash")) {
            Ok(kept) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let back = path.to_path_buf();
                let undo = Rc::new(move |ide: &mut Self| {
                    if back.exists()
                        || std::fs::rename(&kept, &back)
                            .or_else(|_| project::copy(&kept, &back))
                            .is_err()
                    {
                        ide.note(
                            Tone::Error,
                            "It was not brought back",
                            &format!("It is kept in {}", kept.display()),
                        );
                    }
                    ide.files_changed();
                });
                self.note_with(
                    Tone::Info,
                    &format!("{name} was deleted"),
                    "",
                    vec![("Bring back".into(), undo)],
                );
            }
            Err(e) => self.note(Tone::Error, "It was not deleted", &e),
        }
        self.files_changed();
    }

    // ---- going back and forward ---------------------------------------------

    fn place(&self) -> Option<(PathBuf, usize)> {
        self.editor().map(|e| (e.path.clone(), e.carets.primary().head))
    }

    /// Remembers where the caret is before it jumps.
    pub fn push_place(&mut self) {
        if let Some(p) = self.place()
            && self.back.last() != Some(&p)
        {
            self.back.push(p);
            self.forward.clear();
            if self.back.len() > 200 {
                self.back.remove(0);
            }
        }
    }

    /// Where the caret was before its last jumps, newest first, each line once;
    /// with the code of that line, read from the open tab or else from the disk.
    pub fn recent_places(&self) -> Vec<(PathBuf, usize, usize, String)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (path, at) in self.back.iter().rev().chain(self.forward.iter()) {
            let open = self.tabs.iter().find_map(|t| match &t.content {
                Content::Editor(e) if &e.path == path => Some(&e.buffer),
                _ => None,
            });
            let read;
            let buffer = match open {
                Some(b) => b,
                None => {
                    let Ok(text) = std::fs::read_to_string(path) else {
                        continue;
                    };
                    read = daedalus_platform::text::Buffer::new(&text);
                    &read
                }
            };
            let (line, col) = buffer.line_col(*at);
            if seen.insert((path.clone(), line)) {
                out.push((path.clone(), line, col, buffer.line_text(line)));
            }
            if out.len() >= 50 {
                break;
            }
        }
        out
    }

    pub fn go_back(&mut self, forward: bool) {
        let here = self.place();
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        while let Some(p) = from.pop() {
            if Some(&p) == here.as_ref() || !p.0.is_file() {
                continue;
            }
            to.extend(here);
            let keep = (std::mem::take(&mut self.back), std::mem::take(&mut self.forward));
            self.open(&p.0);
            if let Some(e) = self.editor_mut() {
                e.go_to(p.1);
            }
            (self.back, self.forward) = keep;
            return;
        }
    }

    // ---- tool windows -------------------------------------------------------

    fn slot(&mut self, side: Side) -> &mut &'static str {
        match side {
            Side::Left => &mut self.layout.left,
            Side::Right => &mut self.layout.right,
            Side::Bottom => &mut self.layout.bottom,
        }
    }

    pub fn show_window(&mut self, id: &'static str) {
        if let Some(side) = self.windows.iter().find(|w| w.id == id).map(|w| w.side) {
            *self.slot(side) = id;
            self.layout.focus = id;
            self.active_window = id;
        }
    }

    pub fn toggle_window(&mut self, id: &'static str) {
        let Some(side) = self.windows.iter().find(|w| w.id == id).map(|w| w.side) else {
            return;
        };
        let slot = self.slot(side);
        if *slot == id {
            *slot = "";
            self.focus_editor = true;
        } else {
            self.show_window(id);
        }
    }

    // ---- actions ------------------------------------------------------------

    pub fn run_action(&mut self, id: &str) {
        let a = self.actions.iter().find(|a| a.id == id).cloned();
        if let Some(a) = a.filter(|a| (a.enabled)(self)) {
            (a.run)(self);
        }
    }

    pub fn keys_of(&self, id: &str) -> String {
        self.actions
            .iter()
            .position(|a| a.id == id)
            .map(|i| self.keymap.text(i))
            .unwrap_or_default()
    }

    pub fn toggle_bookmark(&mut self) {
        let Some((path, line)) = self.editor().map(|e| (e.path.clone(), e.line())) else {
            return;
        };
        match self.bookmarks.iter().position(|b| b.0 == path && b.1 == line) {
            Some(i) => {
                self.bookmarks.remove(i);
            }
            None => self.bookmarks.push((path, line)),
        }
    }

    /// Changes several files: open ones in their editor, others on disk.
    pub fn apply_edits(&mut self, all: Vec<(PathBuf, Vec<lsp::TextEdit>)>) {
        let syntaxes = self.syntaxes.clone();
        let mut failed = Vec::new();
        let mut on_disk = false;
        for (path, edits) in all {
            if let Some(e) = self.editor_of(&path) {
                e.apply(&edits, &syntaxes);
                continue;
            }
            // Only files of this project.
            let ours = self.project.as_ref().is_some_and(|p| path.starts_with(&p.root));
            let done = if ours {
                project::read_text(&path).and_then(|t| {
                    let mut b = daedalus_platform::text::Buffer::new(&t);
                    let mut c = Carets::one(Caret::at(0));
                    let edits = lsp::to_edits(&b, &edits);
                    b.apply(edits, &mut c, daedalus_platform::text::EditKind::Other);
                    project::write_file(&path, &b.to_disk())
                })
            } else {
                Err(format!("{} is not in this project", path.display()))
            };
            on_disk = true;
            failed.extend(done.err());
        }
        if !failed.is_empty() {
            self.note(Tone::Error, "Not every file was changed", &failed.join("\n"));
        }
        if on_disk {
            self.refresh_git();
        }
    }

    /// Called every frame.
    pub fn tick(&mut self) {
        for then in self.jobs.ready() {
            then(self);
        }
        crate::code::tick(self);
        crate::updates::tick(self);
        crate::tests::tick(self);
        if let Some(p) = self.active_path().filter(|p| self.seen.last() != Some(p)) {
            self.saw(&p);
        }
        crate::run::tick(self);
        if !self.watching && self.project.is_some() {
            self.watching = true;
            crate::run::watch(self);
        }
        for t in &mut self.tabs {
            let Content::Editor(e) = &mut t.content else { continue };
            if e.head.is_none() {
                e.head = Some(git::head_text(&e.path));
                e.marks_version = None;
            }
            if e.blame.is_none() && self.settings.line_authors {
                e.blame = Some(None);
                if matches!(e.head, Some(Some(_))) {
                    let (env, path) = (self.env.clone(), e.path.clone());
                    self.jobs.run(
                        move || (git::blame(&env, &path), path),
                        |ide, (blame, path)| {
                            if let Some(e) = ide.editor_of(&path) {
                                e.blame = Some(blame);
                            }
                        },
                    );
                }
            }
            for (from, by) in e.shifts.drain(..) {
                let marks = self.bookmarks.iter_mut().filter(|b| b.0 == e.path).map(|b| &mut b.1);
                let breaks = self
                    .debug
                    .breakpoints
                    .iter_mut()
                    .filter(|b| b.file == e.path)
                    .map(|b| &mut b.line);
                marks.chain(breaks).for_each(|l| crate::editor::move_line(l, from, by));
            }
        }
    }

    /// Colour of a file by its state in Git.
    pub fn file_color(&self, path: &Path, colors: &HashMap<PathBuf, git::Kind>) -> egui::Color32 {
        let p = theme::p();
        match colors.get(path) {
            Some(git::Kind::Modified | git::Kind::Renamed) => p.blue,
            Some(git::Kind::Added) => p.green,
            Some(git::Kind::Untracked | git::Kind::Conflict) => p.red,
            _ => p.text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Content, Ide, Setup, pin_move};
    use daedalus_platform::env::Env;
    use daedalus_platform::text::Caret;

    /// An IDE whose folders are all in a temp folder of its own, with two files.
    fn ide(name: &str) -> (Ide, std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("daedalus-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut env = Env::default();
        (env.config, env.data, env.cache, env.home) =
            (root.join("config"), root.join("data"), root.join("cache"), root.clone());
        let setup = Setup {
            name: "Test",
            version: "0",
            releases: "",
            about: "",
            tile: &[],
            tile_small: &[],
            registry: Default::default(),
            actions: Vec::new(),
            windows: Vec::new(),
            corners: Vec::new(),
            completers: Vec::new(),
            previews: Vec::new(),
            settings_pages: Vec::new(),
            ticks: Vec::new(),
            editor_hooks: Vec::new(),
            colors: Vec::new(),
            pictures: Vec::new(),
            plugins: Vec::new(),
        };
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
        std::fs::write(&b, "bee\n").unwrap();
        (Ide::new(egui::Context::default(), env, setup), a, b)
    }

    fn caret(i: &mut Ide) -> usize {
        i.editor_mut().unwrap().carets.primary().head
    }

    #[test]
    fn a_file_split_has_two_views_of_one_text() {
        let (mut i, a, _) = ide("split-views");
        i.open(&a);
        i.split(false);
        assert_eq!((i.tabs.len(), i.focused_pane()), (2, 1));
        assert!(matches!(i.tabs[i.active].content, Content::Mirror(_)));
        // Each view has its own caret; the text is one.
        i.editor_mut().unwrap().carets = daedalus_platform::text::Carets::one(Caret::at(8));
        i.active = 0;
        assert_eq!(caret(&mut i), 0);
        i.active = 1;
        assert_eq!(caret(&mut i), 8);
        let e = i.editor_mut().unwrap();
        let mut at = e.carets.clone();
        let edit = daedalus_platform::text::Edit::new(0..0, "zero\n");
        e.buffer
            .apply(vec![edit], &mut at, daedalus_platform::text::EditKind::Other);
        i.active = 0;
        assert!(i.editor().unwrap().buffer.rope().to_string().starts_with("zero"));
        // Each frame puts the split right: the pane left shows the second view.
        i.settle_views();
        assert_eq!(i.split.as_ref().map(|s| s.other), Some(i.tabs[1].id));
    }

    #[test]
    fn a_view_keeps_its_place_when_the_other_writes_above_it() {
        let (mut i, a, _) = ide("split-follow");
        i.open(&a);
        i.split(false);
        // The second view on "three", with it selected.
        i.editor_mut().unwrap().carets = daedalus_platform::text::Carets::one(Caret::select(8, 13));
        // The first view writes a line at the top.
        i.active = 0;
        let e = i.editor_mut().unwrap();
        let mut at = e.carets.clone();
        let edit = daedalus_platform::text::Edit::new(0..0, "zero\n");
        e.buffer
            .apply(vec![edit], &mut at, daedalus_platform::text::EditKind::Other);
        // Back in the second view, the same word is selected.
        i.active = 1;
        let e = i.editor_mut().unwrap();
        let c = e.carets.primary();
        assert_eq!(e.buffer.slice(c.range()), "three");
    }

    #[test]
    fn closing_a_file_shown_twice_keeps_the_other_view() {
        let (mut i, a, _) = ide("split-close");
        i.open(&a);
        i.split(true);
        i.editor_mut().unwrap().carets = daedalus_platform::text::Carets::one(Caret::at(4));
        // The file's own tab goes; the second view becomes the file's tab, with its caret.
        i.close_tab(0);
        assert_eq!(i.tabs.len(), 1);
        assert!(matches!(i.tabs[0].content, Content::Editor(_)));
        assert_eq!(caret(&mut i), 4);
        // Nothing is left in the first pane: the split is gone.
        assert!(i.split.is_none());
        assert_eq!(i.tabs[0].pane, 0);
    }

    #[test]
    fn tabs_open_in_the_pane_with_the_focus_and_unsplit_brings_them_back() {
        let (mut i, a, b) = ide("split-open");
        i.open(&a);
        i.split(false);
        i.open(&b);
        assert_eq!(i.tabs[i.active].pane, 1);
        // Opening a file shown in both panes shows the one in the pane with the focus.
        i.open(&a);
        assert!(matches!(i.tabs[i.active].content, Content::Mirror(_)));
        i.move_to_other_pane();
        assert_eq!(i.tabs.len(), 2, "a second view moved next to its file is not needed");
        i.unsplit();
        assert!(i.split.is_none());
        assert!(
            i.tabs
                .iter()
                .all(|t| t.pane == 0 && !matches!(t.content, Content::Mirror(_)))
        );
        assert_eq!(i.tabs.len(), 2);
    }

    #[test]
    fn pinned_tabs_stay_together_at_the_front() {
        // (name, pinned)
        let mut tabs = vec![("a", true), ("b", false), ("c", false), ("d", false)];
        tabs[2].1 = true;
        assert_eq!(pin_move(&mut tabs, 2, |t| t.1), 1);
        assert_eq!(tabs, [("a", true), ("c", true), ("b", false), ("d", false)]);
        tabs[0].1 = false;
        assert_eq!(pin_move(&mut tabs, 0, |t| t.1), 1);
        assert_eq!(tabs, [("c", true), ("a", false), ("b", false), ("d", false)]);
    }
}
