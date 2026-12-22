//! The Plugins page: what the IDE is made of, what each plugin adds, whether its
//! language servers are there, and turning plugins off and on. Plugins come with the
//! IDE; there is no marketplace.

use daedalus_platform::env::Env;
use daedalus_platform::ext::{Launch, ServerSpec};
use egui::{Align2, Id, RichText, ScrollArea, Sense, Ui, pos2, vec2};

use crate::ext::{Dialog, Extensions, Plugin};
use crate::ide::Ide;
use crate::widgets::{self, Look, button, check, field, row};
use crate::{icons, theme};

/// One plugin, and what it adds, read when the IDE starts.
#[derive(Clone)]
pub struct PluginInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// It was on when the IDE started.
    pub loaded: bool,
    pub languages: Vec<&'static str>,
    pub servers: Vec<ServerInfo>,
    pub windows: Vec<&'static str>,
    pub runs: Vec<&'static str>,
    pub generators: Vec<&'static str>,
    pub actions: usize,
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
            loaded,
            languages: x.core.languages.iter().map(|l| l.name).collect(),
            servers: x.core.servers.iter().map(ServerInfo::of).collect(),
            windows: x.windows.iter().map(|w| w.title()).collect(),
            runs: x.core.run_types.iter().map(|r| r.name()).collect(),
            generators: x.core.generators.iter().map(|g| g.name).collect(),
            actions: x.actions.len(),
        }
    }
}

/// What the page remembers between frames.
#[derive(Clone, Default)]
struct View {
    words: String,
    chosen: Option<&'static str>,
    /// The servers of the chosen plugin, found when it was chosen.
    found: Vec<(&'static str, Found)>,
}

fn find(env: &Env, s: &ServerInfo) -> Found {
    match (s.launch)(env) {
        None => Found::Missing(s.missing),
        Some(l) => {
            // The server is the IDE's own if its program or its script lives in the
            // IDE's folder; paths are compared as they really are.
            let real = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            let ours = env.bundled("").is_some_and(|b| {
                let mut paths = l.args.iter().map(std::path::PathBuf::from).chain([l.program.clone()]);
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

/// Plugins switched since the IDE started: a restart makes it so.
pub fn changed(ide: &Ide) -> bool {
    ide.plugins
        .iter()
        .any(|p| p.loaded == ide.settings.disabled_plugins.iter().any(|d| d == p.id))
}

/// Closes the IDE as Exit does (unsaved files are asked about), then starts it again.
pub fn restart(ide: &mut Ide) {
    ide.quit = true;
    ide.restart = true;
}

/// The same program again, with the project that was open, once this one has closed.
pub(crate) fn start_again(env: &Env, project: Option<&std::path::Path>) {
    let Ok(me) = std::env::current_exe() else { return };
    let args: Vec<String> = project.map(|p| p.to_string_lossy().into_owned()).into_iter().collect();
    let launch = Launch {
        program: me,
        args,
        ..Launch::default()
    };
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let _ = daedalus_platform::process::command(env, &launch, &home).spawn();
}

/// The whole page, in a rectangle of the Welcome page, a dialog or Settings.
pub fn page(ui: &mut Ui, ide: &mut Ide, height: f32) {
    let p = theme::p();
    let id = Id::unique("plugins page");
    let mut v: View = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
    if v.chosen.is_none() {
        v.chosen = ide.plugins.first().map(|p| p.id);
        v.found.clear();
    }
    let width = ui.available_width();
    // Narrow (a large size, or inside Settings): the list over the plugin, not beside it.
    let narrow = width < 560.0;
    let list_width = if narrow {
        width
    } else {
        (width * 0.38).clamp(200.0, 280.0)
    };
    let list_height = if narrow {
        (height * 0.3).clamp(80.0, 140.0)
    } else {
        height - 40.0
    };
    let list = |ui: &mut Ui, ide: &mut Ide, v: &mut View| {
        ui.vertical(|ui| {
            ui.set_width(list_width);
            field(ui, id.with("search"), &mut v.words, "Search plugins", list_width);
            ui.add_space(6.0);
            let words = v.words.trim().to_lowercase();
            ScrollArea::vertical()
                .id_salt("plugins list")
                .max_height(list_height)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for info in ide.plugins.clone() {
                        let text = format!("{} {} {}", info.name, info.description, info.languages.join(" "));
                        if !words.is_empty() && !text.to_lowercase().contains(&words) {
                            continue;
                        }
                        let on = !ide.settings.disabled_plugins.iter().any(|d| d == info.id);
                        let (r, resp) = row(ui, 44.0, v.chosen == Some(info.id), info.name);
                        icons::mono(ui.painter(), "plugin", pos2(r.left() + 24.0, r.center().y), 18.0, p.dim);
                        ui.painter().text(
                            pos2(r.left() + 44.0, r.center().y - 8.0),
                            Align2::LEFT_CENTER,
                            info.name,
                            theme::medium(13.0),
                            p.text,
                        );
                        ui.painter().text(
                            pos2(r.left() + 44.0, r.center().y + 9.0),
                            Align2::LEFT_CENTER,
                            if on { "Enabled" } else { "Disabled" },
                            theme::ui(12.0),
                            if on { p.dim } else { p.faint },
                        );
                        if resp.clicked() && v.chosen != Some(info.id) {
                            v.chosen = Some(info.id);
                            v.found.clear();
                        }
                    }
                });
        });
    };
    let chosen = |ui: &mut Ui, ide: &mut Ide, v: &mut View, tall: f32| {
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
                .show(ui, |ui| {
                    details(ui, ide, &info, &v.found);
                });
        });
    };
    // A fixed height: the window keeps its place whichever plugin is chosen.
    let layout = if narrow {
        egui::Layout::top_down(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    };
    ui.allocate_ui_with_layout(vec2(width, height), layout, |ui| {
        ui.set_min_height(height);
        list(ui, ide, &mut v);
        if narrow {
            ui.add_space(10.0);
            chosen(ui, ide, &mut v, (height - list_height - 60.0).max(80.0));
        } else {
            ui.add_space(16.0);
            chosen(ui, ide, &mut v, height);
        }
    });
    ui.data_mut(|d| d.insert_temp(id, v));
}

fn details(ui: &mut Ui, ide: &mut Ide, info: &PluginInfo, found: &[(&'static str, Found)]) {
    let p = theme::p();
    ui.label(RichText::new(info.name).font(theme::semibold(17.0)).color(p.text));
    ui.label(
        RichText::new(format!("Version {}, comes with {}", ide.version, ide.name))
            .font(theme::ui(12.0))
            .color(p.faint),
    );
    ui.add_space(4.0);
    let mut on = !ide.settings.disabled_plugins.iter().any(|d| d == info.id);
    if check(ui, &mut on, "Enabled").changed() {
        ide.settings.disabled_plugins.retain(|d| d != info.id);
        if !on {
            ide.settings.disabled_plugins.push(info.id.into());
        }
        ide.save_settings();
    }
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(info.description).color(p.dim)).wrap());
    if changed(ide) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("A change counts from the next start.").color(p.dim));
            if button(ui, "Restart", Look::Main).clicked() {
                restart(ide);
            }
        });
    }
    let list = |ui: &mut Ui, title: &str, items: &[&str]| {
        if items.is_empty() {
            return;
        }
        ui.add_space(10.0);
        ui.label(RichText::new(title).font(theme::medium(13.0)).color(p.text));
        ui.add(egui::Label::new(RichText::new(items.join(", ")).color(p.dim)).wrap());
    };
    list(ui, "Languages", &info.languages);
    if !found.is_empty() {
        ui.add_space(10.0);
        ui.label(
            RichText::new("Language servers")
                .font(theme::medium(13.0))
                .color(p.text),
        );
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
    list(ui, "Tool windows", &info.windows);
    list(ui, "Run configurations", &info.runs);
    list(ui, "New projects", &info.generators);
    if info.actions > 0 {
        ui.add_space(10.0);
        let n = info.actions;
        let words = if n == 1 {
            "1 action".to_string()
        } else {
            format!("{n} actions")
        };
        ui.label(
            RichText::new(format!("{words} in the menus and Search Everywhere"))
                .color(p.dim)
                .font(theme::ui(12.5)),
        );
    }
}

/// Tools > Plugins: the page in a window of its own.
#[derive(Default)]
pub struct Plugins;

impl Dialog for Plugins {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 32.0).min(820.0);
        let height = (screen.height() - 200.0).clamp(240.0, 520.0);
        let mut close = false;
        let keep = crate::dialogs::modal(ui, "plugins", width, "Plugins", |ui| {
            page(ui, ide, height);
            ui.label(
                RichText::new("Plugins come with the IDE. There is no marketplace yet.")
                    .color(theme::p().faint)
                    .font(theme::ui(12.0)),
            );
            crate::dialogs::buttons(ui, |ui| close = widgets::button(ui, "Close", Look::Plain).clicked());
        });
        keep && !close
    }
}
