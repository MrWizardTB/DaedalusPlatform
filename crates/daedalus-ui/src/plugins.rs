//! The Plugins page, as in WebStorm: the plugins that come with the IDE and those
//! installed from disk, what each adds, turning them off and on, running their
//! actions, and installing and uninstalling. The work of installing and uninstalling
//! is `daedalus_platform::plugins::{install, uninstall}`; this page only asks for it.

use std::path::{Path, PathBuf};

use daedalus_platform::env::Env;
use daedalus_platform::ext::{Launch, ServerSpec};
use daedalus_platform::plugins::{self, install};
use egui::{Align2, Color32, Id, Rect, RichText, ScrollArea, Sense, Ui, pos2, vec2};

use crate::dialogs::{Confirm, Folder};
use crate::ext::{Dialog, Extensions, Plugin};
use crate::ide::{Ide, Tone};
use crate::widgets::{self, Look, button, field, row};
use crate::{icons, theme};

// ---- what a plugin is ---------------------------------------------------------

/// One plugin, and what it adds, read when the IDE starts.
#[derive(Clone)]
pub struct PluginInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Its own version, for an installed plugin.
    pub version: Option<String>,
    pub author: String,
    /// Where an installed plugin is; `None` for one that comes with the IDE.
    pub folder: Option<PathBuf>,
    /// It was on when the IDE started.
    pub loaded: bool,
    pub logo: Option<&'static [u8]>,
    pub category: &'static str,
    pub credits: &'static str,
    /// The names of its pages in the settings.
    pub settings: Vec<&'static str>,
    pub languages: Vec<&'static str>,
    pub servers: Vec<ServerInfo>,
    /// Id and title.
    pub windows: Vec<(&'static str, &'static str)>,
    pub runs: Vec<&'static str>,
    pub generators: Vec<&'static str>,
    /// Id and name of each of its actions.
    pub actions: Vec<(String, String)>,
    pub themes: usize,
    pub icon_packs: usize,
}

#[derive(Clone)]
pub struct ServerInfo {
    pub name: &'static str,
    launch: fn(&Env) -> Option<Launch>,
    missing: &'static str,
}

impl ServerInfo {
    fn of(s: &ServerSpec) -> Self {
        Self {
            name: s.name,
            launch: s.launch,
            missing: s.missing,
        }
    }
}

/// Where a language server comes from on this computer.
#[derive(Clone, PartialEq)]
enum Found {
    WithTheIde,
    Here(String),
    Missing(&'static str),
}

impl PluginInfo {
    /// What `plugin` adds, read by letting it register into a list of its own.
    pub fn read(plugin: &dyn Plugin, loaded: bool) -> Self {
        let mut x = Extensions::default();
        plugin.register(&mut x);
        Self {
            id: plugin.id(),
            name: plugin.name(),
            description: plugin.description(),
            version: plugin.version().map(String::from),
            author: plugin.author().to_string(),
            folder: plugin.folder().map(Path::to_path_buf),
            loaded,
            logo: plugin.logo(),
            category: plugin.category(),
            credits: plugin.credits(),
            settings: x.settings.iter().map(|s| s.name).collect(),
            languages: x.core.languages.iter().map(|l| l.name).collect(),
            servers: x.core.servers.iter().map(ServerInfo::of).collect(),
            windows: x.windows.iter().map(|w| (w.id(), w.title())).collect(),
            runs: x.core.run_types.iter().map(|r| r.name()).collect(),
            generators: x.core.generators.iter().map(|g| g.name).collect(),
            actions: x.actions.iter().map(|a| (a.id.clone(), a.name.clone())).collect(),
            themes: x.core.themes.len(),
            icon_packs: x.core.icon_packs.len(),
        }
    }

    pub fn installed(&self) -> bool {
        self.folder.is_some()
    }
}

/// A plugin's logo: its own picture, or the first letters of its name on a colour.
/// A plugin that is off is shown faded.
pub fn logo(ui: &Ui, info: &PluginInfo, rect: Rect, on: bool) {
    let p = ui.painter();
    let px = (rect.width() * p.pixels_per_point()).round() as u32;
    let own = || {
        let file = info.folder.as_ref()?.join("logo.svg");
        icons::file_texture(ui.ctx(), &file, px)
    };
    if let Some(svg) = info.logo {
        icons::draw(p, info.id, svg, rect, None);
    } else if let Some(t) = own() {
        p.image(
            t.id(),
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        crate::shell::badge(p, rect, info.name);
    }
    if !on {
        p.rect_filled(
            rect.expand(0.5),
            rect.width() * 0.22,
            theme::p().popup.gamma_multiply(0.6),
        );
    }
}

fn find(env: &Env, s: &ServerInfo) -> Found {
    match (s.launch)(env) {
        None => Found::Missing(s.missing),
        Some(l) => {
            // The server is the IDE's own if its program or its script lives in the
            // IDE's folder; paths are compared as they really are.
            let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            let ours = env.bundled("").is_some_and(|b| {
                let mut paths = l.args.iter().map(PathBuf::from).chain([l.program.clone()]);
                // As written (a build from source links its folders) or as they really are.
                paths.any(|p| p.is_absolute() && (p.starts_with(&b) || real(&p).starts_with(real(&b))))
            });
            if ours {
                Found::WithTheIde
            } else {
                Found::Here(env.short(&l.program))
            }
        }
    }
}

// ---- turning on and off, and restarting ---------------------------------------

fn enabled(ide: &Ide, id: &str) -> bool {
    !ide.settings.disabled_plugins.iter().any(|d| d == id)
}

fn set_enabled(ide: &mut Ide, id: &str, on: bool) {
    ide.settings.disabled_plugins.retain(|d| d != id);
    if !on {
        ide.settings.disabled_plugins.push(id.into());
    }
    ide.save_settings();
}

/// Something about the plugins changed since the IDE started that only a restart
/// makes so: one turned off or on in the settings, installed or uninstalled.
pub fn changed(ide: &Ide) -> bool {
    let mut now = ide.settings.disabled_plugins.clone();
    let mut then = ide.disabled_at_start.clone();
    now.sort();
    then.sort();
    !ide.plugins_added.is_empty() || !ide.plugins_removed.is_empty() || now != then
}

/// Closes the IDE as Exit does (open files are saved first), then starts it again.
pub fn restart(ide: &mut Ide) {
    ide.quit = true;
    ide.restart = true;
}

/// The same program again, with the project that was open, once this one has closed.
/// Plugins chosen on the command line are not passed on: the settings count again.
pub(crate) fn start_again(env: &Env, project: Option<&Path>) {
    let Ok(me) = std::env::current_exe() else { return };
    let args: Vec<String> = project.map(|p| p.to_string_lossy().into_owned()).into_iter().collect();
    let launch = Launch {
        program: me,
        args,
        ..Launch::default()
    };
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    let _ = daedalus_platform::process::command(env, &launch, &home).spawn();
}

// ---- installing ---------------------------------------------------------------

/// Archives a plugin can come in, besides a folder.
const ARCHIVES: &[&str] = &[".zip", ".tar.gz", ".tgz"];

/// Asks for a plugin's folder or archive, then shows what it adds before installing.
fn begin_install(ide: &mut Ide) {
    let from = ide.env.home.clone();
    ide.dialogs.push(Box::new(Folder::folder_or_file(
        "Install Plugin from Disk",
        "Open",
        &from,
        ARCHIVES,
        |ide, path| {
            let built_in: Vec<&str> = ide.plugins.iter().filter(|p| !p.installed()).map(|p| p.id).collect();
            match install::stage(&ide.env.config, Path::new(path), &built_in) {
                Ok(staged) => ide.dialogs.push(Box::new(InstallPlugin { staged: Some(staged) })),
                Err(why) => ide.note(Tone::Error, "The plugin was not installed", &why),
            }
        },
    )));
}

/// What a plugin adds and the commands it can run, before it is installed.
struct InstallPlugin {
    staged: Option<install::Staged>,
}

impl Dialog for InstallPlugin {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let Some(staged) = &self.staged else { return false };
        let p = theme::p();
        let m = &staged.plugin.manifest;
        let (mut yes, mut no) = (false, false);
        let title = format!("Install {}", m.name);
        let keep = crate::dialogs::modal(ui, "install plugin", 520.0, &title, |ui| {
            let what = match &staged.replaces {
                Some(was) => format!("Version {} in place of {was}", m.version),
                None => format!("Version {}", m.version),
            };
            let by = if m.author.is_empty() {
                String::new()
            } else {
                format!(", by {}", m.author)
            };
            ui.label(RichText::new(format!("{what}{by}")).color(p.dim));
            if !m.description.is_empty() {
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(&m.description).color(p.text)).wrap());
            }
            if !m.actions.is_empty() {
                ui.add_space(10.0);
                ui.label(
                    RichText::new("Commands it can run")
                        .font(theme::medium(13.0))
                        .color(p.text),
                );
                ui.label(
                    RichText::new("Each runs in the Terminal, in the project's folder, only when you choose it.")
                        .color(p.dim)
                        .font(theme::ui(12.0)),
                );
                for a in &m.actions {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&a.name).color(p.text));
                        ui.label(RichText::new(&a.command).font(theme::mono(12.0)).color(p.dim));
                    });
                }
            }
            let (t, i) = (staged.plugin.themes.len(), staged.plugin.icon_packs.len());
            if t + i > 0 {
                ui.add_space(8.0);
                ui.label(RichText::new(format!("{} and {}", count(t, "theme"), count(i, "icon pack"))).color(p.dim));
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new("It counts from the next start.")
                    .color(p.faint)
                    .font(theme::ui(12.0)),
            );
            crate::dialogs::buttons(ui, |ui| {
                yes = button(ui, "Install", Look::Main).clicked();
                no = button(ui, "Cancel", Look::Plain).clicked();
            });
        });
        if yes && let Some(staged) = self.staged.take() {
            let name = staged.plugin.manifest.name.clone();
            match staged.commit(&ide.env.config) {
                Ok(done) => {
                    let id = done.manifest.id.clone();
                    ide.plugins_removed.retain(|r| r != &id);
                    ide.plugins_added.retain(|(a, _, _)| a != &id);
                    // One already running comes back as the new version: not listed twice.
                    if !ide.plugins.iter().any(|p| p.id == id) {
                        ide.plugins_added
                            .push((id, name.clone(), done.manifest.version.clone()));
                    }
                    let text = format!(
                        "{name} {} is in {}. Restart the IDE to use it.",
                        done.manifest.version,
                        ide.env.short(&done.folder)
                    );
                    ide.note(Tone::Good, "The plugin is installed", &text);
                }
                Err(why) => ide.note(Tone::Error, "The plugin was not installed", &why),
            }
            return false;
        }
        if (no || !keep)
            && let Some(staged) = self.staged.take()
        {
            staged.cancel();
            return false;
        }
        true
    }
}

fn count(n: usize, what: &str) -> String {
    match n {
        0 => format!("no {what}s"),
        1 => format!("1 {what}"),
        _ => format!("{n} {what}s"),
    }
}

// ---- uninstalling -------------------------------------------------------------

/// Asks first, then removes the plugin's folder; its theme or icon pack, if in use,
/// gives way to the built-in ones.
fn begin_uninstall(ide: &mut Ide, info: &PluginInfo) {
    let (id, name) = (info.id, info.name);
    ide.dialogs.push(Box::new(Confirm {
        title: format!("Uninstall {name}?"),
        text: "Its folder is deleted. It goes at the next start.".into(),
        button: "Uninstall".into(),
        danger: true,
        then: Box::new(move |ide| match plugins::uninstall::uninstall(&ide.env.config, id) {
            Ok(()) => {
                ide.settings.disabled_plugins.retain(|d| d != id);
                let mine = format!("{id}/");
                if ide.settings.theme.starts_with(&mine) {
                    ide.settings.theme = "dark".into();
                }
                if ide.settings.scheme.starts_with(&mine) {
                    ide.settings.scheme = String::new();
                }
                if ide.settings.icons.starts_with(&mine) {
                    ide.settings.icons = String::new();
                }
                ide.save_settings();
                ide.apply_look();
                ide.plugins_added.retain(|(a, _, _)| a != id);
                if ide.plugins.iter().any(|p| p.id == id) {
                    ide.plugins_removed.push(id.to_string());
                }
                ide.note(
                    Tone::Good,
                    "The plugin is uninstalled",
                    &format!("{name} goes when the IDE starts again."),
                );
            }
            Err(why) => ide.note(Tone::Error, "The plugin was not uninstalled", &why),
        }),
    }));
}

// ---- the page -----------------------------------------------------------------

/// What the page remembers between frames.
#[derive(Clone, Default)]
struct View {
    words: String,
    chosen: Option<&'static str>,
    /// The servers of the chosen plugin, found when it was chosen.
    found: Vec<(&'static str, Found)>,
}

/// The whole page, in a rectangle of the Welcome page, a dialog or Settings. `true`
/// when something on it asks for the window it is in to close, to run an action.
pub fn page(ui: &mut Ui, ide: &mut Ide, height: f32) -> bool {
    let id = Id::unique("plugins page");
    let mut v: View = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
    if v.chosen.is_none_or(|c| !ide.plugins.iter().any(|p| p.id == c)) {
        v.chosen = ide.plugins.first().map(|p| p.id);
        v.found.clear();
    }
    let width = ui.available_width();
    // Narrow (a large size, or inside Settings): the list over the plugin, not beside it.
    let narrow = width < 560.0;
    let list_width = if narrow {
        width
    } else {
        (width * 0.36).clamp(220.0, 290.0)
    };
    let list_height = if narrow {
        (height * 0.32).clamp(90.0, 160.0)
    } else {
        height - 38.0
    };
    let mut close = false;
    // A fixed height: the window keeps its size and place whichever plugin is chosen.
    let layout = if narrow {
        egui::Layout::top_down(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    };
    ui.allocate_ui_with_layout(vec2(width, height), layout, |ui| {
        ui.set_min_height(height);
        ui.vertical(|ui| {
            ui.set_width(list_width);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                field(ui, id.with("search"), &mut v.words, "Search plugins", list_width - 34.0);
                gear(ui, ide);
            });
            ui.add_space(6.0);
            list(ui, ide, &mut v, list_height);
        });
        ui.add_space(if narrow { 10.0 } else { 18.0 });
        let tall = if narrow {
            (height - list_height - 60.0).max(80.0)
        } else {
            height
        };
        ui.vertical(|ui| {
            let Some(info) = ide.plugins.iter().find(|p| Some(p.id) == v.chosen).cloned() else {
                return;
            };
            if v.found.is_empty() && !info.servers.is_empty() {
                v.found = info.servers.iter().map(|s| (s.name, find(&ide.env, s))).collect();
            }
            ScrollArea::vertical()
                .id_salt("plugin page")
                .max_height(tall)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    close = details(ui, ide, &info, &v.found);
                });
        });
    });
    ui.data_mut(|d| d.insert_temp(id, v));
    close
}

/// The ⚙ menu beside the search: installing, and the plugins folder.
fn gear(ui: &mut Ui, ide: &mut Ide) {
    let r = widgets::icon_button(ui, "settings", "Install and manage plugins", false);
    egui::Popup::menu(&r).frame(widgets::popup_frame()).show(|ui| {
        if widgets::menu_item(ui, "folder", "Install Plugin from Disk…", "", true).clicked() {
            begin_install(ide);
            ui.close();
        }
        if widgets::menu_item(ui, "folder-open", "Open Plugins Folder", "", true).clicked() {
            let dir = plugins::dir(&ide.env.config);
            if let Err(why) = std::fs::create_dir_all(&dir)
                .map_err(|e| e.to_string())
                .and_then(|()| daedalus_platform::process::open_with_system(&dir))
            {
                ide.note(Tone::Error, "The folder was not opened", &why);
            }
            ui.close();
        }
    });
}

/// The plugins that come with the IDE, then those installed, as WebStorm lists them.
fn list(ui: &mut Ui, ide: &mut Ide, v: &mut View, height: f32) {
    let p = theme::p();
    let words = v.words.trim().to_lowercase();
    let fits = |info: &PluginInfo| {
        words.is_empty()
            || format!("{} {} {}", info.name, info.description, info.languages.join(" "))
                .to_lowercase()
                .contains(&words)
    };
    ScrollArea::vertical()
        .id_salt("plugins list")
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            // Those that come with the IDE by kind, in the order the edition lists them;
            // then those installed from disk.
            let mut kinds: Vec<&'static str> = Vec::new();
            for i in ide.plugins.iter().filter(|i| !i.installed()) {
                if !kinds.contains(&i.category) {
                    kinds.push(i.category);
                }
            }
            let groups = kinds
                .into_iter()
                .map(|k| (k, Some(k)))
                .chain([("Installed from Disk", None)]);
            for (title, kind) in groups {
                let installed = kind.is_none();
                let group: Vec<PluginInfo> = ide
                    .plugins
                    .iter()
                    .filter(|i| i.installed() == installed && kind.is_none_or(|k| i.category == k) && fits(i))
                    .cloned()
                    .collect();
                if !installed && group.is_empty() {
                    continue;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(title).font(theme::medium(12.0)).color(p.dim));
                });
                // Installed since the start: shown, to come at the next one.
                let added: Vec<(String, String, String)> = if installed {
                    ide.plugins_added.clone()
                } else {
                    Vec::new()
                };
                for (_, name, version) in &added {
                    let (r, _) = row(ui, 44.0, false, name);
                    let tile = Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(28.0, 28.0));
                    crate::shell::badge(ui.painter(), tile, name);
                    ui.painter()
                        .rect_filled(tile.expand(0.5), 6.0, theme::p().popup.gamma_multiply(0.6));
                    ui.painter().text(
                        pos2(r.left() + 48.0, r.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        name,
                        theme::medium(13.0),
                        p.dim,
                    );
                    ui.painter().text(
                        pos2(r.left() + 44.0, r.center().y + 9.0),
                        Align2::LEFT_CENTER,
                        format!("Version {version}, after a restart"),
                        theme::ui(12.0),
                        p.faint,
                    );
                }
                if group.is_empty() && added.is_empty() {
                    let none = if installed && words.is_empty() {
                        "None yet. Install one from disk with the ⚙ menu."
                    } else {
                        "None found."
                    };
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new(none).font(theme::ui(12.0)).color(p.faint));
                    });
                    continue;
                }
                for info in group {
                    let on = enabled(ide, info.id);
                    let (r, resp) = row(ui, 44.0, v.chosen == Some(info.id), info.name);
                    let tint = if on { p.dim } else { p.faint };
                    let tile = Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(28.0, 28.0));
                    logo(ui, &info, tile, on);
                    widgets::text(
                        ui.painter(),
                        pos2(r.left() + 48.0, r.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        info.name,
                        theme::medium(13.0),
                        if on { p.text } else { p.dim },
                        r.width() - 60.0,
                    );
                    let gone = ide.plugins_removed.iter().any(|r| r == info.id);
                    let second = match (&info.version, on) {
                        _ if gone => "Uninstalled, goes after a restart".to_string(),
                        (_, false) => "Disabled".to_string(),
                        (Some(ver), true) => format!("Version {ver}"),
                        (None, true) => "Enabled".to_string(),
                    };
                    ui.painter().text(
                        pos2(r.left() + 48.0, r.center().y + 9.0),
                        Align2::LEFT_CENTER,
                        second,
                        theme::ui(12.0),
                        tint,
                    );
                    if resp.clicked() && v.chosen != Some(info.id) {
                        v.chosen = Some(info.id);
                        v.found.clear();
                    }
                }
            }
        });
}

/// The chosen plugin: what it is, its buttons, and what it adds. `true` to close the
/// window the page is in, to run one of its actions.
fn details(ui: &mut Ui, ide: &mut Ide, info: &PluginInfo, found: &[(&'static str, Found)]) -> bool {
    let p = theme::p();
    let mut close = false;
    let on = enabled(ide, info.id);
    // The logo beside its name and where it comes from, as the Marketplace shows them.
    let top = ui.cursor().min;
    let tile = Rect::from_min_size(top, vec2(44.0, 44.0));
    ui.allocate_rect(tile, Sense::hover());
    logo(ui, info, tile, on);
    let mut header = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(
        top + vec2(56.0, 0.0),
        pos2(ui.max_rect().right(), top.y + 44.0),
    )));
    header.label(RichText::new(info.name).font(theme::semibold(17.0)).color(p.text));
    let by = if info.author.is_empty() {
        String::new()
    } else {
        format!(", by {}", info.author)
    };
    let origin = match (&info.version, &info.folder) {
        (Some(ver), Some(_)) => format!("Version {ver}, installed from disk{by}"),
        _ => format!("Version {}, comes with {}", ide.version, ide.name),
    };
    header.label(RichText::new(origin).font(theme::ui(12.0)).color(p.faint));
    ui.add_space(10.0);
    let gone = ide.plugins_removed.iter().any(|r| r == info.id);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if !gone && button(ui, if on { "Disable" } else { "Enable" }, Look::Plain).clicked() {
            set_enabled(ide, info.id, !on);
        }
        if gone {
            ui.label(RichText::new("Uninstalled. It goes when the IDE starts again.").color(p.dim));
        } else if let Some(folder) = &info.folder {
            if button(ui, "Uninstall", Look::Plain).clicked() {
                begin_uninstall(ide, info);
            }
            if widgets::icon_button(ui, "folder-open", "Show in Files", false).clicked()
                && let Err(why) = daedalus_platform::process::open_with_system(folder)
            {
                ide.note(Tone::Error, "The folder was not opened", &why);
            }
        }
    });
    if !ide.plugin_choice.is_empty() {
        ui.add_space(4.0);
        let state = if info.loaded { "on" } else { "off" };
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "This start was told which plugins to run: this one is {state} until the IDE starts again."
                ))
                .font(theme::ui(12.0))
                .color(p.dim),
            )
            .wrap(),
        );
    }
    if changed(ide) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Changes to plugins count from the next start.").color(p.dim));
            if button(ui, "Restart", Look::Main).clicked() {
                restart(ide);
            }
        });
    }
    ui.add_space(8.0);
    ui.add(egui::Label::new(RichText::new(info.description).color(p.dim)).wrap());

    let heading = |ui: &mut Ui, title: &str| {
        ui.add_space(12.0);
        ui.label(RichText::new(title).font(theme::medium(13.0)).color(p.text));
        ui.add_space(2.0);
    };
    // What can be done with it now: its actions and its windows.
    if !info.actions.is_empty() {
        heading(ui, "Actions");
        if !info.loaded {
            ui.label(
                RichText::new("Enable it and restart to run them.")
                    .font(theme::ui(12.0))
                    .color(p.faint),
            );
        }
        for (action, full) in &info.actions {
            // On its own plugin's page an action needs no "Plugin: " before its name.
            let name = full.strip_prefix(&format!("{}: ", info.name)).unwrap_or(full);
            let can = info.loaded
                && ide
                    .actions
                    .iter()
                    .find(|a| &a.id == action)
                    .is_some_and(|a| (a.enabled)(ide));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(can, |ui| {
                    if widgets::icon_button(ui, "run", &format!("Run {name}"), false).clicked() {
                        // The window closes first, so what the action opens is seen.
                        let id = action.clone();
                        ide.jobs.post().send(move |ide| ide.run_action(&id));
                        close = true;
                    }
                });
                let keys = ide.keys_of(action);
                ui.label(RichText::new(name).color(if can { p.text } else { p.dim }));
                if !keys.is_empty() {
                    ui.label(RichText::new(keys).font(theme::ui(12.0)).color(p.faint));
                }
            });
        }
    }
    if !info.windows.is_empty() {
        heading(ui, "Tool windows");
        for (window, title) in &info.windows {
            ui.horizontal(|ui| {
                let can = info.loaded && ide.project.is_some();
                ui.add_enabled_ui(can, |ui| {
                    if widgets::icon_button(ui, "layout", &format!("Open {title}"), false).clicked() {
                        let w = *window;
                        ide.jobs.post().send(move |ide| ide.show_window(w));
                        close = true;
                    }
                });
                ui.label(RichText::new(*title).color(if can { p.text } else { p.dim }));
            });
        }
    }
    if !info.settings.is_empty() {
        heading(ui, "Settings");
        for name in &info.settings {
            ui.horizontal(|ui| {
                ui.add_enabled_ui(info.loaded, |ui| {
                    if widgets::icon_button(ui, "settings", &format!("Open {name} in the settings"), false).clicked() {
                        let name = *name;
                        ide.jobs
                            .post()
                            .send(move |ide| ide.dialogs.push(Box::new(crate::dialogs::Settings::page(name))));
                        close = true;
                    }
                });
                ui.label(RichText::new(*name).color(if info.loaded { p.text } else { p.dim }));
            });
        }
    }
    let list = |ui: &mut Ui, title: &str, items: &[&str]| {
        if items.is_empty() {
            return;
        }
        heading(ui, title);
        ui.add(egui::Label::new(RichText::new(items.join(", ")).color(p.dim)).wrap());
    };
    list(ui, "Languages", &info.languages);
    if !found.is_empty() {
        heading(ui, "Language servers");
        for (name, f) in found {
            let (state, color) = match f {
                Found::WithTheIde => ("Comes with the IDE".to_string(), p.green),
                Found::Here(at) => (format!("Found: {at}"), p.green),
                Found::Missing(how) => (format!("Not installed. {how}"), p.faint),
            };
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, color);
                ui.label(RichText::new(*name).color(p.text));
                ui.add(egui::Label::new(RichText::new(state).color(p.dim).font(theme::ui(12.5))).wrap());
            });
        }
    }
    list(ui, "Run configurations", &info.runs);
    list(ui, "New projects", &info.generators);
    if info.themes + info.icon_packs > 0 {
        heading(ui, "Looks");
        ui.label(
            RichText::new(format!(
                "{} and {}, in Settings › Appearance",
                count(info.themes, "theme"),
                count(info.icon_packs, "icon pack")
            ))
            .color(p.dim),
        );
    }
    close
}

/// Tools > Plugins: the page in a window of its own.
#[derive(Default)]
pub struct Plugins;

impl Dialog for Plugins {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 32.0).min(860.0);
        let height = (screen.height() - 190.0).clamp(240.0, 540.0);
        let mut close = false;
        let keep = crate::dialogs::modal(ui, "plugins", width, "Plugins", |ui| {
            close = page(ui, ide, height);
            crate::dialogs::buttons(ui, |ui| close |= widgets::button(ui, "Close", Look::Plain).clicked());
        });
        keep && !close
    }
}
