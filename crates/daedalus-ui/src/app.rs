//! Starts an IDE, and draws each frame.

use std::path::PathBuf;

use daedalus_platform::env::Env;
use egui::{Event, IconData, Key, Rect, Ui, ViewportCommand, vec2};

use crate::ext::{Extensions, Product, ToolWindow};
use crate::ide::{Ide, Setup, WindowInfo};
use crate::keys::{DoubleShift, Shortcut, after_typing};
use crate::{actions, dialogs, icons, shell, theme, welcome, windows};

pub struct App {
    ide: Ide,
    windows: Vec<Box<dyn ToolWindow>>,
    shift: DoubleShift,
    title: String,
    was_focused: bool,
    /// Seconds since the start, for the splash.
    splash: Option<f64>,
    /// Input for the next frame.
    later: Vec<Event>,
}

/// Runs the IDE until its window closes.
pub fn launch(product: Product) -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("{} {}", product.name, product.version);
            return Ok(());
        }
        Some("--help" | "-h") => {
            println!(
                "{} {}\n\nUsage: {} [folder or file]",
                product.name,
                product.version,
                args_name()
            );
            return Ok(());
        }
        _ => {}
    }
    let open = args
        .first()
        .filter(|a| !a.starts_with('-'))
        .and_then(|a| PathBuf::from(a).canonicalize().ok());
    let icon = icons::rasterize(product.tile, (128, 128), false).map(|i| IconData {
        rgba: i.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect(),
        width: 128,
        height: 128,
    });
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(product.name)
        .with_app_id(product.name.to_lowercase().replace(' ', "-"))
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([760.0, 480.0]);
    if let Some(i) = icon {
        viewport = viewport.with_icon(i);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let name = product.name;
    eframe::run_native(
        name,
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, product, open)))),
    )
    .map_err(|e| e.to_string())
}

fn args_name() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, product: Product, open: Option<PathBuf>) -> Self {
        theme::install(&cc.egui_ctx, product.accent);
        // Shortcuts for the size are ours, so the setting remembers it.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let env = Env::new(product.folder);
        let off = daedalus_platform::settings::Settings::load(&env.config).disabled_plugins;
        let mut x = Extensions {
            actions: actions::all(),
            windows: windows::all(),
            ..Extensions::default()
        };
        let mut plugins = Vec::new();
        for p in &product.plugins {
            plugins.push((p.id(), p.name(), p.description()));
            if !off.iter().any(|o| o == p.id()) {
                p.register(&mut x);
            }
        }
        let infos: Vec<WindowInfo> = x
            .windows
            .iter()
            .map(|w| WindowInfo {
                id: w.id(),
                title: w.title(),
                icon: w.icon(),
                side: w.side(),
                keys: w.keys(),
            })
            .collect();
        for w in &infos {
            let id = w.id;
            let mut a = crate::ext::Action::new(
                &format!("window-{id}"),
                w.title,
                "View/Tool Windows",
                w.keys,
                move |i| i.toggle_window(id),
            );
            a = a.when(|i| i.project.is_some()).icon(w.icon);
            x.actions.push(a);
        }
        let mut ide = Ide::new(
            cc.egui_ctx.clone(),
            env,
            Setup {
                name: product.name,
                version: product.version,
                about: product.about,
                tile: product.tile,
                tile_small: product.tile_small,
                registry: x.core,
                actions: x.actions,
                windows: infos,
                corners: x.corners,
                completers: x.completers,
                previews: x.previews,
                settings_pages: x.settings,
                plugins,
            },
        );
        if !ide.settings.started {
            ide.dialogs.push(Box::new(dialogs::FirstStart::default()));
        }
        match open {
            Some(p) if p.is_dir() => ide.open_project(&p),
            Some(p) => {
                if let Some(dir) = p.parent() {
                    ide.open_project(dir);
                    ide.open(&p);
                }
            }
            None => {
                if let Some(p) = ide
                    .memory
                    .last
                    .clone()
                    .filter(|p| ide.settings.reopen_project && p.is_dir())
                {
                    ide.open_project(&p);
                }
            }
        }
        Self {
            ide,
            windows: x.windows,
            shift: DoubleShift::default(),
            title: String::new(),
            was_focused: true,
            splash: Some(0.0),
            later: Vec::new(),
        }
    }

    /// Finds the shortcut of every key that was pressed.
    fn keys(&mut self, ui: &Ui) {
        let (events, mods, time) = ui.input(|i| (i.events.clone(), i.modifiers, i.time));
        if self.shift.see(&events, mods, time) && self.ide.dialogs.is_empty() {
            self.ide.run_action("search");
        }
        if !self.ide.dialogs.is_empty() || egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        let in_editor = self
            .ide
            .editor()
            .is_some_and(|e| ui.memory(|m| m.has_focus(egui::Id::unique(("editor", &e.path)))));
        let typing = ui.ctx().text_edit_focused();
        let in_console =
            ui.memory(|m| m.focused()).is_some() && !in_editor && !typing && self.ide.layout.bottom == "terminal";
        for e in events {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = e
            else {
                continue;
            };
            let s = Shortcut::of(key, modifiers);
            for i in self.ide.keymap.find(s) {
                let a = self.ide.actions[i].clone();
                // A text field and a shell keep the keys they know.
                let own = (typing || in_console)
                    && (a.in_editor
                        || matches!(
                            key,
                            Key::A | Key::Z | Key::C | Key::D | Key::E | Key::K | Key::R | Key::T | Key::W
                        ) && !s.shift
                            && !s.alt);
                if own || (a.in_editor && !in_editor && !a.id.starts_with("find")) || !(a.enabled)(&self.ide) {
                    continue;
                }
                (a.run)(&mut self.ide);
                ui.input_mut(|i| {
                    let pressed = |e: &Event| matches!(e, Event::Key { key: k, pressed: true, .. } if *k == key);
                    if let Some(n) = i.events.iter().position(pressed) {
                        i.events.remove(n);
                        // The letter of an Alt shortcut must not be typed as well.
                        if s.alt && matches!(i.events.get(n), Some(Event::Text(_))) {
                            i.events.remove(n);
                        }
                    }
                });
                break;
            }
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let mut events = std::mem::take(&mut self.later);
        events.append(&mut input.events);
        self.later = after_typing(&mut events);
        input.events = events;
        if !self.later.is_empty() {
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.ide.tick();
        self.keys(ui);
        let focused = ui.input(|i| i.focused);
        if focused != self.was_focused {
            self.was_focused = focused;
            if focused {
                self.ide.reload_changed();
                self.ide.files_changed();
            } else if self.ide.settings.autosave {
                self.ide.save_all();
            }
        }
        let screen = ui.max_rect();
        let ide = &mut self.ide;
        if ide.project.is_some() {
            shell::show(ui, ide, &mut self.windows, screen);
        } else {
            welcome::show(ui, ide, screen);
        }
        shell::balloons(ui, ide, screen);
        // Only the newest dialog; it may open another one.
        if let Some(mut d) = ide.dialogs.pop() {
            let at = ide.dialogs.len();
            if d.show(ui, ide) {
                ide.dialogs.insert(at.min(ide.dialogs.len()), d);
            } else if ide.dialogs.is_empty() {
                ide.focus_editor = true;
            }
        }
        if let Some(t) = &mut self.splash {
            *t += f64::from(ui.input(|i| i.stable_dt.min(0.05)));
            if *t > 1.5 {
                self.splash = None;
            } else {
                splash(ui, ide, screen, *t as f32);
                ui.request_repaint();
            }
        }
        let title = match &ide.project {
            Some(p) => match ide.active_path() {
                Some(f) => format!("{} – {} – {}", p.name, p.relative(&f).display(), ide.name),
                None => format!("{} – {}", p.name, ide.name),
            },
            None => ide.name.to_string(),
        };
        if title != self.title {
            ui.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if ide.quit {
            ui.send_viewport_cmd(ViewportCommand::Close);
        }
        if ui.input(|i| i.viewport().close_requested()) {
            ide.memory.last = ide.project.as_ref().map(|p| p.root.clone());
            if ide.project.is_some() && !ide.close_project() {
                ide.quit = false;
                ui.send_viewport_cmd(ViewportCommand::CancelClose);
            } else {
                ide.remember();
            }
        }
    }
}

/// The maze of the brand, with the thread that finds the way in.
fn splash(ui: &Ui, ide: &Ide, screen: Rect, t: f32) {
    use std::sync::LazyLock;
    static MAZE: LazyLock<crate::brand::Maze> = LazyLock::new(|| crate::brand::Maze::new(35, 21, 7));
    let fade = ((1.5 - t) / 0.25).clamp(0.0, 1.0);
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("splash"));
    let mut p = ui.painter().clone().with_layer_id(layer);
    p.set_opacity(fade);
    p.rect_filled(screen, 0.0, theme::NIGHT);
    let accent = theme::p().accent;
    MAZE.draw(&p, screen.expand(20.0), accent, (t / 1.05).powf(0.8));
    let c = screen.center();
    let card = Rect::from_center_size(c, vec2(430.0, 170.0));
    p.rect_filled(card, 14.0, theme::NIGHT);
    let tile = Rect::from_min_size(card.min + vec2(34.0, 43.0), vec2(84.0, 84.0));
    icons::draw(&p, "tile", ide.tile, tile, None);
    crate::brand::wordmark(&p, tile.right_top() + vec2(24.0, 10.0), 36.0, theme::STONE);
    let what = ide.name.trim_start_matches("Daedalus ").to_string();
    p.text(
        tile.right_top() + vec2(24.0, 70.0),
        egui::Align2::LEFT_CENTER,
        format!("{what} {}", ide.version),
        theme::ui(15.0),
        theme::mix(theme::STONE, theme::NIGHT, 0.25),
    );
}
