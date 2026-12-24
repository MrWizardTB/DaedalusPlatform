//! New Project: a list of what a project can start from (an empty folder, the
//! plugins' templates and frameworks), grouped and searchable, and beside it the
//! chosen one: what it is, its choices, the folder it makes and the commands that
//! run in the Terminal once it is open.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use daedalus_platform::ext::{Generator, GeneratorMore, ProjectInfo, Starter};
use daedalus_platform::project;
use egui::{Align2, Color32, Id, Key, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2};

use crate::dialogs::{Folder, buttons, choice, entered, error, focus_once, modal, name_label};
use crate::ext::Dialog;
use crate::ide::Ide;
use crate::widgets::{Look, button, check, field, icon_button, row};
use crate::{icons, theme};

/// What New Project makes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    /// A folder and nothing else.
    Empty,
    /// One of the registry's templates, by index.
    Template(usize),
    /// One of the generators, by index: it runs in the Terminal.
    Generator(usize),
}

/// The section of the list of the IDE's own starts, and of frameworks no plugin
/// put in a section.
const FIRST: &str = "New Project";
const FRAMEWORKS: &str = "Frameworks";

#[derive(Clone)]
pub struct NewProject {
    name: String,
    pub(crate) place: String,
    start: Start,
    /// The package manager that runs a generator, or installs a starter's packages.
    manager: &'static str,
    /// For a framework the IDE can set up: run its generator (the default) or let
    /// Daedalus write the project.
    by_generator: bool,
    /// What runs in the Terminal, in the new folder, one command a line: the
    /// generator's (or the install), and the user's own before and after it.
    commands: String,
    /// The generator's line as it is in `commands`, to follow the name and choices.
    line: String,
    /// What `commands` was made for (see [`NewProject::key`]).
    commands_for: String,
    /// The generator's line was changed by hand: the choices no longer change it.
    edited: bool,
    /// The choices made for each generator, by its id and then the option's id
    /// ("version" for the version): switching frameworks keeps them.
    chosen: BTreeMap<String, BTreeMap<String, String>>,
    /// The words the list is narrowed to.
    search: String,
    /// The first of the list as it is narrowed: Enter in the search chooses it.
    top: Option<Start>,
    /// The versions of the runtime found on the computer (a name and the folder of
    /// its programs), looked for once the dialog is shown; and the one chosen.
    runtimes: Option<Vec<(String, PathBuf)>>,
    programs: Option<PathBuf>,
    git: bool,
    first: bool,
    error: String,
    /// For a template: one sentence about the project, and who makes it.
    description: String,
    author: String,
}

/// May a package be called this? Generators name the project after its folder.
fn package_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 214
        && !name.starts_with(['.', '_', '-'])
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
}

/// A label in a column of its own, and its control beside it.
fn labeled<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(150.0, 28.0), Sense::hover());
        crate::widgets::text(
            ui.painter(),
            pos2(r.left(), r.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::ui(13.0),
            theme::p().text,
            r.width() - 6.0,
        );
        add(ui)
    })
    .inner
}

impl NewProject {
    pub fn new(ide: &Ide) -> Self {
        let recent = ide
            .memory
            .recent
            .first()
            .and_then(|p| p.parent())
            .filter(|p| p.is_dir() && *p != ide.env.home);
        let place = recent.map_or_else(|| ide.env.home.join("Projects"), Path::to_path_buf);
        let mut name = "my-project".to_string();
        let mut n = 2;
        while place.join(&name).exists() {
            name = format!("my-project-{n}");
            n += 1;
        }
        let manager = ide
            .registry
            .package_managers
            .iter()
            // The one chosen in Settings, if it is installed; else the first installed.
            .find(|m| m.id == ide.settings.package_manager && ide.env.find(m.id).is_some())
            .or_else(|| {
                ide.registry
                    .package_managers
                    .iter()
                    .find(|m| ide.env.find(m.id).is_some())
            })
            .or(ide.registry.package_managers.first())
            .map_or("", |m| m.id);
        Self {
            name,
            place: place.to_string_lossy().into_owned(),
            start: Start::Empty,
            manager,
            by_generator: true,
            commands: String::new(),
            line: String::new(),
            commands_for: String::new(),
            edited: false,
            chosen: BTreeMap::new(),
            search: String::new(),
            top: None,
            runtimes: None,
            programs: None,
            git: true,
            first: true,
            error: String::new(),
            description: String::new(),
            author: daedalus_platform::git::identity(&ide.env, None).name,
        }
    }

    fn generator<'a>(&self, ide: &'a Ide) -> Option<&'a Generator> {
        let Start::Generator(i) = self.start else { return None };
        ide.registry.generators.get(i)
    }

    /// What the plugin says of the generator besides its command: options, versions.
    fn more<'a>(ide: &'a Ide, g: &Generator) -> Option<&'a GeneratorMore> {
        ide.registry.generator_more.iter().find(|m| m.id == g.id)
    }

    /// The generator's choices as they are now: the defaults, and what was chosen.
    fn choices(&self, ide: &Ide, g: &Generator) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        if let Some(m) = Self::more(ide, g) {
            for o in &m.options {
                out.insert(o.id.to_string(), o.default.to_string());
            }
            out.insert("version".into(), m.versions.first().copied().unwrap_or("latest").into());
        }
        // Whether the project gets a Git repository: a generator that makes one
        // anyway is told.
        out.insert("git".into(), self.git.to_string());
        if let Some(c) = self.chosen.get(g.id) {
            out.extend(c.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        out
    }

    /// The generator's arguments for a package manager, with the choices made.
    fn args(&self, ide: &Ide, manager: &str) -> Option<Vec<String>> {
        let g = self.generator(ide)?;
        let name = self.name.trim();
        match Self::more(ide, g) {
            Some(m) => (m.command)(manager, name, &self.choices(ide, g)),
            None => (g.command)(manager, name),
        }
    }

    /// The generator's arguments, if it can run with the chosen manager.
    fn generator_line(&self, ide: &Ide) -> Option<(&'static str, Vec<String>)> {
        let g = self.generator(ide)?;
        Some((g.name, self.args(ide, self.manager)?))
    }

    /// What the project starts from, for the commands remembered with it.
    fn key(&self, ide: &Ide) -> String {
        match self.start {
            Start::Empty => "empty".into(),
            Start::Template(i) => ide.registry.templates.get(i).map_or("", |t| t.id).into(),
            Start::Generator(i) => ide.registry.generators.get(i).map_or("", |g| g.id).into(),
        }
    }

    /// The command New Project puts first: the generator's, or the install of the
    /// packages Daedalus wrote; nothing for an empty project or a template.
    fn default_line(&self, ide: &Ide) -> String {
        if self.starter(ide).is_some() {
            return format!("{} install", self.manager);
        }
        match self.generator_line(ide) {
            Some((_, args)) => format!("{} {}", self.manager, args.join(" ")),
            None => String::new(),
        }
    }

    /// Keeps `commands` in step with the choices: the generator's line follows the
    /// name, the package manager and the options; the lines the user wrote stay, and
    /// so does the generator's line once the user changed it.
    fn sync_commands(&mut self, ide: &Ide) {
        let key = self.key(ide);
        let line = self.default_line(ide);
        if key != self.commands_for {
            // Another start: the user's lines remembered with it, around its command.
            let [before, after] = ide.memory.commands.get(&key).cloned().unwrap_or_default();
            let mut all = before;
            if !line.is_empty() {
                all.push(line.clone());
            }
            all.extend(after);
            self.commands = all.join("\n");
            self.commands_for = key;
            self.edited = false;
        } else if line != self.line {
            let mut lines: Vec<String> = self.commands.lines().map(str::to_string).collect();
            match lines
                .iter()
                .position(|l| !self.line.is_empty() && l.trim() == self.line)
            {
                Some(i) if line.is_empty() => {
                    lines.remove(i);
                }
                Some(i) => lines[i] = line.clone(),
                // There was no generator's line: it comes first.
                None if self.line.is_empty() && !line.is_empty() => lines.insert(0, line.clone()),
                // The user changed it: theirs stays.
                None if !self.line.is_empty() => self.edited = true,
                None => {}
            }
            self.commands = lines.join("\n");
        }
        self.line = line;
    }

    /// The user's own lines, before and after the generator's, to offer next time.
    fn remember_commands(&self, ide: &mut Ide) {
        let lines: Vec<String> = self
            .commands
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        let at = lines.iter().position(|l| *l == self.line);
        let (before, after) = match at {
            Some(i) => (lines[..i].to_vec(), lines[i + 1..].to_vec()),
            None if self.line.is_empty() => (Vec::new(), lines),
            // The generator's own line was changed: nothing to tell apart.
            None => return,
        };
        let key = self.key(ide);
        if before.is_empty() && after.is_empty() {
            ide.memory.commands.remove(&key);
        } else {
            ide.memory.commands.insert(key, [before, after]);
        }
    }

    /// The generator, when it is the one to make the project.
    fn command(&self, ide: &Ide) -> Option<(&'static str, Vec<String>)> {
        self.starter(ide).is_none().then(|| self.generator_line(ide)).flatten()
    }

    /// The IDE's own setup of the framework, when it is the one to make the project.
    fn starter(&self, ide: &Ide) -> Option<Starter> {
        self.generator(ide)?.starter.filter(|_| !self.by_generator)
    }

    fn info(&self) -> ProjectInfo {
        ProjectInfo::new(self.name.trim(), &self.description, &self.author)
    }

    fn make(&self, ide: &mut Ide) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
            return Err("Give the project a name without slashes.".into());
        }
        let generator = self.command(ide);
        let starter = self.starter(ide);
        let made = self.generator(ide).map(|g| g.made);
        if matches!(self.start, Start::Generator(_)) {
            if !package_name_ok(name) {
                return Err("The package is named after the project: use small letters, digits and - only.".into());
            }
            if generator.is_none() && starter.is_none() {
                return Err(
                    "That package manager cannot run this generator with these choices. Choose another.".into(),
                );
            }
        }
        // The package manager, when the commands still use it.
        if !self.line.is_empty()
            && self.commands.lines().any(|l| l.trim() == self.line)
            && ide.env.find(self.manager).is_none()
        {
            let get = ide.registry.package_managers.iter().find(|m| m.id == self.manager);
            return Err(format!(
                "{} is not installed. {}",
                self.manager,
                get.map_or("", |m| m.get)
            ));
        }
        let root = PathBuf::from(&self.place).join(name);
        if root.exists() && std::fs::read_dir(&root).is_ok_and(|mut d| d.next().is_some()) {
            return Err("There is already something in that folder.".into());
        }
        std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        let template = match self.start {
            Start::Template(i) => ide.registry.templates.get(i).cloned(),
            _ => None,
        };
        let info = self.info();
        let files = match (&template, &starter) {
            (Some(t), _) => (t.files)(&info),
            (None, Some(s)) => (s.files)(&info, self.manager),
            _ => Vec::new(),
        };
        for (path, text) in files {
            let to = root.join(path);
            if let Some(d) = to.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            project::write_file(&to, &text)?;
        }
        // A generator wants the folder empty: Git comes after it, if it made a project.
        if self.git && generator.is_none() {
            let env = ide.env.clone();
            daedalus_platform::git::run(&env, &root, &["init", "-b", "main"]).ok();
        }
        // The user's own new project: nothing to be afraid of.
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        ide.memory.project(&root).trusted = true;
        // A runtime other than the one found first stays the project's.
        let programs = self.chosen_programs();
        ide.memory.project(&root).programs = programs.clone();
        self.remember_commands(ide);
        // What runs once the project is open, in this window or a new one.
        let mut open = Vec::new();
        if let Some(t) = template.filter(|t| !t.open.is_empty()) {
            open.push(PathBuf::from(t.open));
        }
        if let Some(s) = starter {
            open.push(PathBuf::from(s.open));
        }
        let title = match (&generator, &starter) {
            (Some((title, _)), _) => (*title).to_string(),
            (None, Some(_)) => format!("Set up {name}"),
            _ => "Commands".to_string(),
        };
        let setup = daedalus_platform::windows::Setup {
            open,
            title,
            script: {
                let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
                let mut s = String::new();
                // The new window puts it first too; the commands get it from the start.
                if let Some(dir) = &programs {
                    s.push_str(&format!("export PATH={}:\"$PATH\"\n", quote(&dir.to_string_lossy())));
                }
                if generator.is_some()
                    && let Some(m) = self.generator(ide).and_then(|g| Self::more(ide, g))
                {
                    for (k, v) in m.vars {
                        s.push_str(&format!("export {k}={}\n", quote(v)));
                    }
                }
                s + &crate::run::script(&self.commands)
            },
            git_when: made.filter(|_| self.git && generator.is_some()).unwrap_or("").into(),
        };
        setup.save(&ide.env.config, &root)?;
        ide.open_project(&root);
        Ok(())
    }

    /// The sections of the list, in order: the IDE's own starts, then the plugins'.
    fn sections(ide: &Ide) -> Vec<&'static str> {
        let mut out = vec![FIRST];
        for g in &ide.registry.generators {
            let s = Self::more(ide, g).map_or(FRAMEWORKS, |m| m.section);
            if !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// The list on the left: the empty project and templates, then frameworks by
    /// section; only what fits the search.
    fn list(&mut self, ui: &mut Ui, ide: &Ide) {
        let p = theme::p();
        let words = self.search.trim().to_lowercase();
        let fits = |name: &str, about: &str| {
            words.is_empty() || name.to_lowercase().contains(&words) || about.to_lowercase().contains(&words)
        };
        let mut items: Vec<(&'static str, Start, &'static str, &'static str)> = Vec::new();
        if fits("Empty Project", "folder") {
            items.push((FIRST, Start::Empty, "folder", "Empty Project"));
        }
        for (i, t) in ide.registry.templates.iter().enumerate() {
            if fits(t.name, t.description) {
                items.push((FIRST, Start::Template(i), t.icon, t.name));
            }
        }
        for (i, g) in ide.registry.generators.iter().enumerate() {
            if fits(g.name, g.description) {
                let s = Self::more(ide, g).map_or(FRAMEWORKS, |m| m.section);
                items.push((s, Start::Generator(i), g.icon, g.name));
            }
        }
        self.top = Self::sections(ide)
            .into_iter()
            .find_map(|s| items.iter().find(|it| it.0 == s))
            .map(|it| it.1);
        if items.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("    Nothing found").color(p.faint));
            return;
        }
        for section in Self::sections(ide) {
            let here: Vec<_> = items.iter().filter(|it| it.0 == section).collect();
            if here.is_empty() {
                continue;
            }
            if section != FIRST {
                ui.add_space(8.0);
            }
            ui.label(
                RichText::new(format!("   {section}"))
                    .color(p.faint)
                    .font(theme::ui(12.0)),
            );
            ui.add_space(1.0);
            for (_, start, icon, name) in here {
                let (r, resp) = row(ui, 30.0, self.start == *start, name);
                icons::color(ui.painter(), icon, pos2(r.left() + 22.0, r.center().y), 17.0, p.dim);
                ui.painter().text(
                    pos2(r.left() + 40.0, r.center().y),
                    Align2::LEFT_CENTER,
                    *name,
                    theme::ui(13.0),
                    p.text,
                );
                if resp.clicked() {
                    self.start = *start;
                    self.error.clear();
                }
            }
        }
    }

    /// What is chosen, at the top of the page: its logo, name, what it is and where
    /// to read about it.
    fn header(&self, ui: &mut Ui, ide: &Ide, width: f32) {
        let p = theme::p();
        let (icon, name, about, site) = match self.start {
            Start::Empty => ("folder", "Empty Project", "A folder and nothing else.", None),
            Start::Template(i) => ide
                .registry
                .templates
                .get(i)
                .map_or(("folder", "", "", None), |t| (t.icon, t.name, t.description, None)),
            Start::Generator(i) => ide.registry.generators.get(i).map_or(("folder", "", "", None), |g| {
                (g.icon, g.name, g.description, Some(g.site))
            }),
        };
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
            ui.painter()
                .rect(r, 10.0, p.hover, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            icons::color(ui.painter(), icon, r.center(), 26.0, p.dim);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.set_width(width - 56.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).font(theme::semibold(16.0)).color(p.text));
                    if let (Some(site), Start::Generator(_)) = (site, self.start) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if crate::widgets::link(ui, &format!("About {name}")).clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(site));
                            }
                        });
                    }
                });
                ui.add(egui::Label::new(RichText::new(about).color(p.dim)).wrap());
            });
        });
    }

    /// Who makes a framework's project: Daedalus, with the framework set up, or the
    /// framework's own generator, with its questions.
    fn how(&mut self, ui: &mut Ui, ide: &Ide, s: Starter) {
        let p = theme::p();
        name_label(ui, "Set up by");
        let name = self.generator(ide).map_or("", |g| g.name);
        for (by_generator, title, about) in [
            (true, format!("{name}'s generator"), s.generator.to_string()),
            (false, "Daedalus".to_string(), s.about.to_string()),
        ] {
            let on = self.by_generator == by_generator;
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
            let c = pos2(r.left() + 8.0, r.center().y);
            ui.painter()
                .circle_stroke(c, 6.0, Stroke::new(1.0, if on { p.accent } else { p.field_edge }));
            if on {
                ui.painter().circle_filled(c, 3.5, p.accent);
            }
            crate::widgets::focus_ring(ui, &resp, r.expand(1.0), theme::R_ROW);
            let gal = ui.painter().layout_no_wrap(title.clone(), theme::ui(13.0), p.text);
            let w = gal.size().x;
            ui.painter()
                .galley(pos2(r.left() + 22.0, r.center().y - gal.size().y / 2.0), gal, p.text);
            crate::widgets::text(
                ui.painter(),
                pos2(r.left() + 30.0 + w, r.center().y),
                Align2::LEFT_CENTER,
                &about,
                theme::ui(12.0),
                p.faint,
                r.width() - w - 34.0,
            );
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &title));
            if resp.clicked() {
                self.by_generator = by_generator;
                self.error.clear();
            }
        }
    }

    /// The generator's own choices and its version, as the plugin gives them.
    fn options(&mut self, ui: &mut Ui, ide: &Ide) {
        let Some(g) = self.generator(ide) else { return };
        let Some(m) = Self::more(ide, g) else { return };
        if m.options.is_empty() && m.versions.len() < 2 {
            return;
        }
        name_label(ui, "Options");
        let now = self.choices(ide, g);
        let mut set = Vec::new();
        for o in &m.options {
            let had = now.get(o.id).cloned().unwrap_or_default();
            if o.values.is_empty() {
                let mut on = had == "true";
                if check(ui, &mut on, o.label).changed() {
                    set.push((o.id.to_string(), on.to_string()));
                }
            } else {
                let mut v: &str = o.values.iter().find(|(v, _)| *v == had).map_or(o.default, |(v, _)| v);
                let was = v;
                labeled(ui, o.label, |ui| choice(ui, &mut v, o.values));
                if v != was {
                    set.push((o.id.to_string(), v.to_string()));
                }
            }
        }
        if m.versions.len() > 1 {
            let had = now.get("version").cloned().unwrap_or_default();
            let shown: Vec<(&str, String)> = m
                .versions
                .iter()
                .map(|v| {
                    (
                        *v,
                        if *v == "latest" {
                            "Latest".to_string()
                        } else {
                            (*v).to_string()
                        },
                    )
                })
                .collect();
            let all: Vec<(&str, &str)> = shown.iter().map(|(v, s)| (*v, s.as_str())).collect();
            let mut v: &str = m.versions.iter().find(|v| **v == had).copied().unwrap_or("latest");
            let was = v;
            labeled(ui, "Version", |ui| choice(ui, &mut v, &all));
            if v != was {
                set.push(("version".into(), v.to_string()));
            }
        }
        if !set.is_empty() {
            let mine = self.chosen.entry(g.id.to_string()).or_default();
            mine.extend(set);
            self.error.clear();
        }
    }

    /// The runtime chosen, when it is not the one found first (that one is on the
    /// PATH anyway).
    fn chosen_programs(&self) -> Option<PathBuf> {
        let first = self.runtimes.as_ref()?.first()?;
        self.programs.clone().filter(|p| *p != first.1)
    }

    /// The runtime the project is made with, when there are several on the computer.
    fn runtime(&mut self, ui: &mut Ui, ide: &Ide) {
        let Some(r) = ide.registry.runtimes.first() else { return };
        let found = self.runtimes.get_or_insert_with(|| (r.find)(&ide.env));
        if found.is_empty() {
            return;
        }
        let names: Vec<(String, String)> = found
            .iter()
            .enumerate()
            .map(|(i, (name, dir))| (i.to_string(), format!("{name}  {}", ide.env.short(dir))))
            .collect();
        let all: Vec<(&str, &str)> = names.iter().map(|(i, n)| (i.as_str(), n.as_str())).collect();
        let at = self
            .programs
            .as_ref()
            .and_then(|p| found.iter().position(|f| f.1 == *p))
            .unwrap_or(0)
            .to_string();
        let mut v: &str = all.iter().find(|a| a.0 == at).map_or("0", |a| a.0);
        let was = v;
        labeled(ui, r.name, |ui| choice(ui, &mut v, &all));
        if v != was
            && let Some(f) = v.parse::<usize>().ok().and_then(|i| found.get(i))
        {
            self.programs = Some(f.1.clone());
        }
    }

    /// The package managers: the ones not installed, or that cannot run this generator
    /// with these choices, say why.
    fn managers(&mut self, ui: &mut Ui, ide: &Ide) {
        let p = theme::p();
        let Some(g) = self.generator(ide) else { return };
        name_label(ui, "Package manager");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for m in &ide.registry.package_managers {
                let installed = ide.env.find(m.id).is_some();
                let runs = self.starter(ide).is_some() || self.args(ide, m.id).is_some();
                let on = self.manager == m.id;
                let ink = if installed && runs { p.text } else { p.faint };
                let gal = ui.painter().layout_no_wrap(m.name.into(), theme::ui(13.0), ink);
                let sense = if installed && runs {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let (r, resp) = ui.allocate_exact_size(vec2(gal.size().x + 26.0, 28.0), sense);
                let edge = if on {
                    Stroke::new(1.5, p.accent)
                } else {
                    Stroke::new(1.0, p.field_edge)
                };
                let fill = if on {
                    p.selected
                } else if resp.hovered() && installed && runs {
                    p.hover
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter()
                    .rect(r, theme::R_PILL, fill, edge, egui::StrokeKind::Inside);
                crate::widgets::focus_ring(ui, &resp, r.expand(3.0), theme::R_PILL);
                ui.painter().galley(r.center() - gal.size() / 2.0, gal, ink);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, installed && runs, on, m.name));
                let resp = if !installed {
                    resp.on_hover_text(format!("{} is not installed. {}", m.name, m.get))
                } else if !runs {
                    resp.on_hover_text(format!(
                        "{} cannot run {} with these choices. Choose another.",
                        m.name, g.name
                    ))
                } else {
                    resp
                };
                if resp.clicked() {
                    self.manager = m.id;
                    self.error.clear();
                }
            }
        });
    }

    /// The new folder as it will be: the files Daedalus writes, or roughly what the
    /// generator makes.
    fn preview(&self, ui: &mut Ui, ide: &Ide, width: f32) {
        let p = theme::p();
        let info = self.info();
        let (mut paths, rough): (Vec<String>, bool) = match self.start {
            Start::Empty => (Vec::new(), false),
            Start::Template(i) => (
                ide.registry
                    .templates
                    .get(i)
                    .map(|t| (t.files)(&info).into_iter().map(|f| f.0).collect())
                    .unwrap_or_default(),
                false,
            ),
            Start::Generator(_) => match (self.starter(ide), self.generator(ide)) {
                (Some(s), _) => ((s.files)(&info, self.manager).into_iter().map(|f| f.0).collect(), false),
                (None, Some(g)) => (
                    Self::more(ide, g)
                        .map(|m| m.makes.iter().map(|s| (*s).to_string()).collect())
                        .unwrap_or_else(|| vec![g.made.to_string()]),
                    true,
                ),
                _ => (Vec::new(), false),
            },
        };
        if paths.is_empty() {
            return;
        }
        // As wide as the fields, which keep a little room on their right.
        let width = width - 16.0;
        name_label(ui, "Folder");
        paths.sort();
        paths.dedup();
        // Folders once, above what is in them.
        let mut lines: Vec<(usize, String, bool)> = vec![(0, format!("{}/", info.name), true)];
        let mut shown: Vec<String> = Vec::new();
        for path in &paths {
            let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
            for d in 1..parts.len() {
                let dir = parts[..d].join("/");
                if !shown.contains(&dir) {
                    lines.push((d, format!("{}/", parts[d - 1]), true));
                    shown.push(dir);
                }
            }
            if let Some(last) = parts.last() {
                let folder = path.ends_with('/');
                lines.push((parts.len(), format!("{last}{}", if folder { "/" } else { "" }), folder));
            }
        }
        const MOST: usize = 14;
        let more = lines.len().saturating_sub(MOST);
        lines.truncate(MOST);
        let h = lines.len() as f32 * 18.0 + 14.0 + if more > 0 { 18.0 } else { 0.0 };
        let (r, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
        ui.painter().rect(
            r,
            6.0,
            theme::theme().editor.editor,
            Stroke::new(1.0, p.line),
            egui::StrokeKind::Inside,
        );
        let mut y = r.top() + 7.0;
        for (depth, name, folder) in &lines {
            let x = r.left() + 10.0 + *depth as f32 * 16.0;
            icons::mono(
                ui.painter(),
                if *folder { "folder" } else { "file" },
                pos2(x + 7.0, y + 9.0),
                13.0,
                p.faint,
            );
            ui.painter().text(
                pos2(x + 20.0, y + 9.0),
                Align2::LEFT_CENTER,
                name,
                theme::mono(12.5),
                if *folder { p.text } else { p.dim },
            );
            y += 18.0;
        }
        if more > 0 {
            ui.painter().text(
                pos2(r.left() + 30.0, y + 9.0),
                Align2::LEFT_CENTER,
                format!("and {more} more"),
                theme::ui(12.0),
                p.faint,
            );
        }
        if rough {
            ui.label(
                RichText::new("Roughly: the generator decides what it makes.")
                    .color(p.faint)
                    .font(theme::ui(12.0)),
            );
        }
    }

    /// The commands that run in the Terminal once the project is open.
    fn commands(&mut self, ui: &mut Ui, ide: &Ide, width: f32) {
        let p = theme::p();
        ui.horizontal(|ui| {
            name_label(ui, "Commands");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, "copy", "Copy the commands, to run them by hand", false).clicked() {
                    ui.ctx().copy_text(self.commands.clone());
                }
            });
        });
        let rows = self.commands.lines().count().clamp(2, 6);
        let id = Id::unique("project commands");
        let hint = "Commands of your own, one a line";
        if crate::widgets::code_field(ui, id, &mut self.commands, hint, width, rows).changed() {
            self.error.clear();
        }
        let how = if self.edited {
            "You changed the generator's command: the choices above no longer change it."
        } else if self.starter(ide).is_some() {
            "Daedalus writes the project; then these run in the Terminal, in the new folder, one after the other, and stop at the first that fails."
        } else if self.generator_line(ide).is_some() {
            "They run in the Terminal, in the new folder, one after the other, and stop at the first that fails. Answer the generator's questions there."
        } else {
            "Run in the Terminal, in the new folder, once it is open; one after the other, stopping at the first that fails."
        };
        ui.add(egui::Label::new(RichText::new(how).color(p.faint).font(theme::ui(12.0))).wrap());
    }
}

impl Dialog for NewProject {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let mut done = false;
        let mut browse = false;
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 32.0).min(1040.0);
        let side = if width > 820.0 { 260.0 } else { 220.0 };
        let page = (width - 40.0 - side - 16.0 - 8.0).max(240.0);
        // The same height whatever is chosen, so the window holds still.
        let tall = (screen.height() - 230.0).clamp(220.0, 600.0);
        self.sync_commands(ide);
        let sid = Id::unique("new project search");
        let mut picked = false;
        let keep = modal(ui, "new project", width, "New Project", |ui| {
            let p = theme::p();
            // Exactly this tall whatever is in it, so nothing below moves.
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
            let builder = egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::left_to_right(egui::Align::Min));
            ui.scope_builder(builder, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(side);
                    let r = field(ui, sid, &mut self.search, "Find a framework", side);
                    if r.changed() {
                        self.error.clear();
                    }
                    // Enter there chooses the first of the list, and goes on to the name.
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        picked = true;
                    }
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    // What is left of the column's height, however tall the field is.
                    let left = ui.available_height().max(60.0);
                    ScrollArea::vertical()
                        .id_salt("starters")
                        .max_height(left)
                        .min_scrolled_height(left)
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.list(ui, ide));
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_width(page);
                    ScrollArea::vertical()
                        .id_salt("new project page")
                        .max_height(tall)
                        .min_scrolled_height(tall)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let w = page - 14.0;
                            ui.set_width(w);
                            self.header(ui, ide, w);
                            ui.add_space(6.0);
                            name_label(ui, "Name");
                            let id = Id::unique("project name");
                            focus_once(ui, id, &mut self.first);
                            if field(ui, id, &mut self.name, "", w).changed() {
                                self.error.clear();
                            }
                            name_label(ui, "Location");
                            ui.horizontal(|ui| {
                                field(ui, Id::unique("project place"), &mut self.place, "", w - 34.0);
                                browse = icon_button(ui, "folder-open", "Choose a folder", false).clicked();
                            });
                            let full = PathBuf::from(&self.place).join(self.name.trim());
                            ui.label(
                                RichText::new(format!("It will be created in {}", ide.env.short(&full)))
                                    .color(p.faint)
                                    .font(theme::ui(12.0)),
                            );
                            if let Some(s) = self.generator(ide).and_then(|g| g.starter) {
                                self.how(ui, ide, s);
                            }
                            // Daedalus's own setup has no generator's options.
                            if self.starter(ide).is_none() {
                                self.options(ui, ide);
                            }
                            if matches!(self.start, Start::Template(_)) || self.starter(ide).is_some() {
                                name_label(ui, "Description");
                                field(
                                    ui,
                                    Id::unique("project about"),
                                    &mut self.description,
                                    "One sentence about it",
                                    w,
                                );
                                name_label(ui, "Author");
                                field(ui, Id::unique("project author"), &mut self.author, "Your name", w);
                            }
                            if matches!(self.start, Start::Generator(_)) {
                                self.runtime(ui, ide);
                            }
                            self.managers(ui, ide);
                            ui.add_space(2.0);
                            check(ui, &mut self.git, "Create Git repository");
                            self.preview(ui, ide, w);
                            self.commands(ui, ide, w);
                            error(ui, &self.error);
                        });
                });
            });
            // Enter makes a new line in the commands; Ctrl+Enter creates from there too.
            // Enter in the search chooses the first of the list.
            let in_commands = ui.memory(|m| m.has_focus(Id::unique("project commands")));
            let ctrl_enter = ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
            if picked {
                if let Some(t) = self.top {
                    self.start = t;
                }
                ui.memory_mut(|m| m.request_focus(Id::unique("project name")));
            }
            buttons(ui, |ui| {
                done = button(ui, "Create", Look::Main).clicked()
                    || (entered(ui) && !in_commands && !picked)
                    || (ctrl_enter && !picked)
            });
        });
        if browse {
            let from = PathBuf::from(&self.place);
            let from = from
                .ancestors()
                .find(|p| p.is_dir())
                .unwrap_or(&ide.env.home)
                .to_path_buf();
            // This dialog comes back, with the chosen folder or as it was.
            let mut back = self.clone();
            back.first = false;
            let kept = back.clone();
            ide.dialogs.push(Box::new(
                Folder::new("Location", "Choose", &from, move |ide, p| {
                    let mut n = back.clone();
                    n.place = p.into();
                    ide.dialogs.push(Box::new(n));
                })
                .on_cancel(move |ide| ide.dialogs.push(Box::new(kept.clone()))),
            ));
            return false;
        }
        if done {
            match self.make(ide) {
                Ok(()) => return false,
                Err(e) => self.error = e,
            }
        }
        keep
    }
}
