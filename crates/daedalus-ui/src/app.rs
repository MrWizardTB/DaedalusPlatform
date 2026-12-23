//! Starts an IDE, and draws each frame.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use daedalus_platform::env::Env;
use daedalus_platform::plugins::Selection;
use daedalus_platform::settings::{Memory, Settings};
use egui::{Event, IconData, Key, Ui, ViewportCommand, vec2};

use crate::ext::{Extensions, Product, ToolWindow};
use crate::ide::{Ide, Setup, WindowInfo};
use crate::keys::{DoubleShift, Shortcut, after_typing};
use crate::{actions, chrome, icons, shell, splash, theme, welcome, windows};

pub struct App {
    /// While it starts, under the splash.
    boot: Option<Boot>,
    run: Option<Running>,
    /// Input for the next frame.
    later: Vec<Event>,
}

struct Running {
    ide: Ide,
    windows: Vec<Box<dyn ToolWindow>>,
    shift: DoubleShift,
    title: String,
    was_focused: bool,
    /// Whether the window manager draws the title bar now.
    decorated: bool,
    /// The window was made to fit the screen it is on.
    fitted: bool,
}

/// The start, one step a frame, so the splash can show how far it has come.
struct Boot {
    product: Product,
    open: Option<PathBuf>,
    /// The plugins chosen on the command line.
    choice: Selection,
    started: Instant,
    /// The splash is shown; without it the steps all run in the first frame.
    splash: bool,
    step: usize,
    x: Option<Extensions>,
    plugins: Vec<crate::plugins::PluginInfo>,
    windows: Vec<Box<dyn ToolWindow>>,
    ide: Option<Ide>,
}

/// The splash stays at least this long, so it can be read; the start itself takes
/// about 0.2 s.
const SPLASH_AT_LEAST: Duration = Duration::from_millis(1100);

/// Runs the IDE until its window closes.
pub fn launch(mut product: Product) -> Result<(), String> {
    // Before any window: one scale for every monitor, so a window that crosses from
    // one to another keeps its size and does not shake.
    crate::desktop::one_scale_everywhere();
    let all: Vec<String> = std::env::args().skip(1).collect();
    // Options and the folder in any order; the plugin options hold for this run only.
    let (choice, args) = Selection::parse(&all)?;
    let has = |names: &[&str]| args.iter().any(|a| names.contains(&a.as_str()));
    if has(&["--version", "-V"]) {
        println!("{} {}", product.name, product.version);
        return Ok(());
    }
    if has(&["--help", "-h"]) {
        println!(
            "{} {}\n\nUsage: {} [options] [folder or file]\n\n\
             Options:\n  \
             --plugins a,b          Run with only these plugins, this time\n  \
             --disable-plugin a,b   Run without these plugins, this time\n  \
             --list-plugins         List the plugins and whether they are on\n  \
             --version              Print the version",
            product.name,
            product.version,
            args_name()
        );
        return Ok(());
    }
    let config = Env::new(product.folder).config;
    // The installed plugins join those of the program; one cannot take a built-in id.
    for p in daedalus_platform::plugins::installed(&config).into_iter().flatten() {
        if !product.plugins.iter().any(|b| b.id() == p.manifest.id) {
            product
                .plugins
                .push(Box::new(crate::installed_plugin::InstalledPlugin::new(p)));
        }
    }
    let known: Vec<&str> = product.plugins.iter().map(|p| p.id()).collect();
    choice.check(&known)?;
    if has(&["--list-plugins"]) {
        let off = Settings::load(&config).disabled_plugins;
        for p in &product.plugins {
            let from = p
                .version()
                .map_or_else(|| "comes with the IDE".to_string(), |v| format!("{v}, installed"));
            let state = if choice.runs(p.id(), &off) { "on" } else { "off" };
            println!("{:<20} {:<24} {state:<4} {from}", p.id(), p.name());
        }
        return Ok(());
    }
    let open = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .and_then(|a| PathBuf::from(a).canonicalize().ok());
    let icon = icons::rasterize(product.tile, (128, 128), false).map(|i| IconData {
        rgba: i.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect(),
        width: 128,
        height: 128,
    });
    let settings = Settings::load(&config);
    let memory = Memory::load(&config);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(product.name)
        .with_app_id(product.name.to_lowercase().replace(' ', "-"));
    // The splash is a small window without a frame; it grows into the IDE.
    viewport = if settings.splash {
        viewport.with_inner_size(splash::SIZE).with_decorations(false)
    } else {
        viewport
            .with_inner_size(memory.window.unwrap_or(WINDOW))
            .with_min_inner_size(SMALLEST)
            .with_decorations(settings.system_title_bar)
            .with_maximized(memory.maximized)
    };
    if let Some(i) = icon {
        viewport = viewport.with_icon(i);
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    let name = product.name;
    eframe::run_native(
        name,
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, product, open, choice)))),
    )
    .map_err(|e| e.to_string())
}

/// The window's first size, and the smallest it can be.
const WINDOW: [f32; 2] = [1440.0, 900.0];
const SMALLEST: [f32; 2] = [760.0, 480.0];
/// How much of the screen a window may take that is larger than it.
const FIT: f32 = 0.94;

/// A window larger than its screen (the default size, or one remembered from a larger
/// screen) is made to fit, in the middle. `true` once it was looked at.
fn fit(ui: &Ui) -> bool {
    let (monitor, inner, maximized) = ui.input(|i| {
        (
            i.viewport().monitor_size,
            i.viewport().inner_rect,
            i.viewport().maximized,
        )
    });
    let (Some(m), Some(inner)) = (monitor, inner) else {
        return false;
    };
    if maximized != Some(true) && (inner.width() > m.x || inner.height() > m.y) {
        let size = inner.size().min(m * FIT);
        ui.send_viewport_cmd(ViewportCommand::InnerSize(size));
        ui.send_viewport_cmd(ViewportCommand::OuterPosition(((m - size) / 2.0).to_pos2()));
    }
    true
}

fn args_name() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, product: Product, open: Option<PathBuf>, choice: Selection) -> Self {
        theme::install(&cc.egui_ctx, product.accent);
        // Shortcuts for the size are ours, so the setting remembers it.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let splash = Settings::load(&Env::new(product.folder).config).splash;
        Self {
            boot: Some(Boot {
                product,
                open,
                choice,
                started: Instant::now(),
                splash,
                step: 0,
                x: None,
                plugins: Vec::new(),
                windows: Vec::new(),
                ide: None,
            }),
            run: None,
            later: Vec::new(),
        }
    }
}

impl Boot {
    /// The steps, by what the splash says while each runs.
    const STEPS: [&str; 4] = [
        "Starting",
        "Loading plugins",
        "Starting the editor",
        "Opening the project",
    ];

    /// Runs the next step. Returns the IDE when the last is done.
    fn next(&mut self, ctx: &egui::Context) -> Option<Running> {
        match self.step {
            // The first frame only shows the splash.
            0 => {}
            1 => self.load_plugins(),
            2 => self.start_ide(ctx),
            3 => self.open_project(),
            _ => {
                if self.splash && self.started.elapsed() < SPLASH_AT_LEAST {
                    // The bar moves with the clock until then.
                    ctx.request_repaint();
                    return None;
                }
                let ide = self.ide.take()?;
                // The window was made with the system's title bar only without the splash.
                let decorated = !self.splash && ide.settings.system_title_bar;
                return Some(Running {
                    ide,
                    windows: std::mem::take(&mut self.windows),
                    shift: DoubleShift::default(),
                    title: String::new(),
                    was_focused: true,
                    decorated,
                    fitted: false,
                });
            }
        }
        self.step += 1;
        ctx.request_repaint();
        None
    }

    fn load_plugins(&mut self) {
        let env = Env::new(self.product.folder);
        let off = Settings::load(&env.config).disabled_plugins;
        let choice = self.choice.clone();
        let mut x = Extensions {
            actions: actions::all(),
            windows: windows::all(),
            ..Extensions::default()
        };
        for p in &self.product.plugins {
            let on = choice.runs(p.id(), &off);
            self.plugins.push(crate::plugins::PluginInfo::read(p.as_ref(), on));
            if on {
                p.register(&mut x);
            }
        }
        self.x = Some(x);
    }

    fn start_ide(&mut self, ctx: &egui::Context) {
        let Some(mut x) = self.x.take() else { return };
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
        let product = &self.product;
        let mut env = Env::new(product.folder);
        env.add_bundled_path(&x.core.bundled_path);
        let mut ide = Ide::new(
            ctx.clone(),
            env,
            Setup {
                name: product.name,
                version: product.version,
                releases: product.releases,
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
                ticks: x.ticks,
                editor_hooks: x.editor_hooks,
                colors: x.colors,
                pictures: x.pictures,
                plugins: std::mem::take(&mut self.plugins),
            },
        );
        self.windows = x.windows;
        ide.plugin_choice = self.choice.clone();
        ide.disabled_at_start = ide.settings.disabled_plugins.clone();
        self.ide = Some(ide);
    }

    fn open_project(&mut self) {
        let Some(ide) = self.ide.as_mut() else { return };
        match self.open.take() {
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
        // Last, so it comes first: the project's own questions (Trust) follow Setup.
        if !ide.settings.started {
            let setup = crate::setup::Setup::new(ide);
            ide.dialogs.push(Box::new(setup));
        }
    }

    fn draw(&self, ui: &Ui) {
        // The splash is drawn at its own size; the IDE's zoom comes with its window.
        if ui.ctx().zoom_factor() != 1.0 {
            ui.ctx().set_zoom_factor(1.0);
        }
        let p = &self.product;
        // Never ahead of the steps that really ran, nor of the clock: the start takes a
        // fifth of a second, and the bar would only flash.
        let n = Self::STEPS.len() as f32;
        let real = (self.step as f32 / n).min(1.0);
        let clock = self.started.elapsed().as_secs_f32() / SPLASH_AT_LEAST.as_secs_f32();
        let done = real.min(clock);
        let step = Self::STEPS.get((done * n) as usize).copied().unwrap_or("Ready");
        let words = splash::Words {
            name: p.name,
            version: p.version,
            about: p.about,
            tile: p.tile,
            step,
        };
        splash::draw(ui.painter(), ui.ctx().content_rect(), &words, done);
    }
}

/// From the splash's small window to the IDE's: its size, its place in the middle of
/// the screen, and its title bar.
fn grow(ui: &Ui, ide: &Ide) {
    // Sizes are kept in pixels of the screen; commands are in points of now.
    let zoom = ui.ctx().zoom_factor();
    let mut size = egui::Vec2::from(ide.memory.window.unwrap_or(WINDOW)) / zoom;
    // Never larger than the screen: a small laptop gets the IDE whole. A size that
    // fits is kept as it was.
    if let Some(m) = ui.input(|i| i.viewport().monitor_size)
        && (size.x > m.x || size.y > m.y)
    {
        size = size.min(m * FIT);
    }
    ui.send_viewport_cmd(ViewportCommand::MinInnerSize(egui::Vec2::from(SMALLEST) / zoom));
    ui.send_viewport_cmd(ViewportCommand::InnerSize(size));
    if let Some(m) = ui.input(|i| i.viewport().monitor_size) {
        let at = ((m - size) / 2.0).max(egui::Vec2::ZERO);
        ui.send_viewport_cmd(ViewportCommand::OuterPosition(at.to_pos2()));
    }
    if ide.memory.maximized {
        ui.send_viewport_cmd(ViewportCommand::Maximized(true));
    }
}

impl Running {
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
            .is_some_and(|e| ui.memory(|m| m.has_focus(egui::Id::unique(("editor", &e.path, e.view)))));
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

    fn ui(&mut self, ui: &mut Ui) {
        if !self.fitted {
            self.fitted = fit(ui);
        }
        // "Use the system title bar", when it was changed, or as the splash grows.
        if self.decorated != self.ide.settings.system_title_bar {
            self.decorated = self.ide.settings.system_title_bar;
            ui.send_viewport_cmd(ViewportCommand::Decorations(self.decorated));
        }
        // The window's size for the next start, and to come back to from maximized.
        let (size, full) = ui.input(|i| (i.viewport().inner_rect, i.viewport().maximized.unwrap_or(false)));
        self.ide.memory.maximized = full;
        if let Some(r) = size.filter(|_| !full) {
            let zoom = ui.ctx().zoom_factor();
            self.ide.memory.window = Some([(r.width() * zoom).round(), (r.height() * zoom).round()]);
        }
        chrome::edges(ui, &self.ide);
        self.ide.tick();
        for tick in self.ide.ticks.clone() {
            tick(&mut self.ide);
        }
        self.keys(ui);
        let focused = ui.input(|i| i.focused);
        if focused != self.was_focused {
            self.was_focused = focused;
            if focused {
                self.ide.settings_from_disk();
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
        } else if chrome::ours(ide) {
            // As WebStorm's welcome window: a title bar over the page.
            let top = egui::Rect::from_min_size(screen.min, vec2(screen.width(), 36.0));
            ui.painter().rect_filled(top, 0.0, theme::p().editor);
            let title = format!("Welcome to {}", ide.name);
            crate::widgets::area(ui, "welcome title bar", top, |ui| chrome::strip(ui, ide, top, &title));
            let page = egui::Rect::from_min_max(top.left_bottom(), screen.max);
            welcome::show(ui, ide, page);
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
                ide.restart = false;
                ui.send_viewport_cmd(ViewportCommand::CancelClose);
            } else {
                ide.remember();
                daedalus_platform::windows::unregister(&ide.env.config);
                // What a dialog still does (a clone) stops now, not with the process.
                ide.dialogs.clear();
                if ide.restart {
                    crate::plugins::start_again(&ide.env, ide.memory.last.as_deref());
                }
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
        if let Some(boot) = &mut self.boot {
            if boot.splash {
                boot.draw(ui);
            }
            // Without the splash, every step runs in this one frame.
            let mut ready = None;
            for _ in 0..=Boot::STEPS.len() {
                ready = boot.next(ui.ctx());
                if ready.is_some() || boot.splash {
                    break;
                }
            }
            let Some(mut run) = ready else { return };
            if boot.splash {
                grow(ui, &run.ide);
                run.ide.apply_look();
            }
            self.boot = None;
            self.run = Some(run);
        }
        if let Some(run) = &mut self.run {
            run.ui(ui);
        }
    }
}
