//! Setup: the first start, in the brand's look, as the splash screen before it.
//! Four steps, each with good defaults, so any of them can be passed: how it looks,
//! what is on this computer, who commits, and where to begin. Help > Run Setup Again
//! shows it once more, from the settings as they are.

use daedalus_platform::git;
use daedalus_platform::settings::SYSTEM_THEME;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align2, Color32, CornerRadius, Id, Key, Modal, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, pos2,
    vec2,
};

use crate::brand::{Maze, wordmark};
use crate::dialogs::{error, preview};
use crate::ext::Dialog;
use crate::ide::Ide;
use crate::splash::{GROUND, LINE, RAISED, SOFT};
use crate::widgets::{check, field};
use crate::{icons, theme};

const STEPS: [&str; 4] = ["Look", "Tools", "Git", "Start"];

/// What a step says under its title.
const ABOUT: [&str; 4] = [
    "Colours and size. Settings can change them at any time.",
    "What the IDE found on this computer, and what it brings itself.",
    "The name and e-mail Git writes into your commits.",
    "Make a project, open one, or take one from a Git repository.",
];

pub struct Setup {
    step: usize,
    /// Git's settings as they were, and as they will be written when Setup ends.
    was: git::Identity,
    now: git::Identity,
    git: Option<String>,
    /// The settings as they were when Setup began: Skip puts them back.
    settings_were: daedalus_platform::settings::Settings,
    /// The plugins that were off when Setup began: a change needs a restart.
    plugins_were: Vec<String>,
    error: String,
    /// The first field of a step takes the keyboard once.
    first: bool,
}

impl Setup {
    pub fn new(ide: &Ide) -> Self {
        let was = git::identity(&ide.env, None);
        Self {
            step: 0,
            now: was.clone(),
            was,
            git: git::version(&ide.env),
            settings_were: ide.settings.clone(),
            plugins_were: ide.settings.disabled_plugins.clone(),
            error: String::new(),
            first: true,
        }
    }

    fn plugins_changed(&self, ide: &Ide) -> bool {
        let mut a = self.plugins_were.clone();
        let mut b = ide.settings.disabled_plugins.clone();
        a.sort();
        b.sort();
        a != b
    }

    /// Ends Setup: Git's settings are written, the look is applied, and it is not shown
    /// at the next start. `false` if Git's settings could not be written.
    fn finish(&mut self, ide: &mut Ide) -> bool {
        if self.git.is_some()
            && self.now != self.was
            && let Err(e) = git::set_identity(&ide.env, None, &self.was, &self.now)
        {
            self.error = e;
            self.step = 2;
            return false;
        }
        ide.settings.started = true;
        ide.apply_look();
        ide.save_settings();
        true
    }

    /// Ends Setup with the settings as they were when it began: nothing chosen in it is
    /// kept, and Git's settings are not written.
    fn skip(&mut self, ide: &mut Ide) {
        ide.settings = self.settings_were.clone();
        ide.settings.started = true;
        ide.apply_look();
        ide.save_settings();
    }
}

/// Text as the site writes its headings: light, in capitals, a little apart.
fn heading(ui: &Ui, at: egui::Pos2, text: &str, size: f32, color: Color32) -> egui::Vec2 {
    let mut job = LayoutJob::default();
    job.append(
        &text.to_uppercase(),
        0.0,
        TextFormat {
            font_id: theme::brand(size),
            color,
            extra_letter_spacing: size * 0.035,
            ..TextFormat::default()
        },
    );
    let g = ui.painter().layout_job(job);
    let size = g.size();
    ui.painter().galley(at, g, color);
    size
}

/// A button as the brand site draws it: a pill, the main one white.
fn pill(ui: &mut Ui, text: &str, main: bool) -> egui::Response {
    let g = ui
        .painter()
        .layout_no_wrap(text.to_owned(), theme::medium(13.5), Color32::WHITE);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 40.0, 38.0), Sense::click());
    let (fill, ink, edge) = if main {
        let fill = if resp.hovered() { SOFT } else { Color32::WHITE };
        (fill, GROUND, Stroke::NONE)
    } else {
        let fill = if resp.hovered() { RAISED } else { Color32::TRANSPARENT };
        (fill, Color32::WHITE, Stroke::new(1.0, LINE))
    };
    ui.painter()
        .rect(r, CornerRadius::same(19), fill, edge, StrokeKind::Inside);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            r.expand(3.0),
            CornerRadius::same(22),
            Stroke::new(1.5, theme::GOLD),
            StrokeKind::Inside,
        );
    }
    ui.painter()
        .text(r.center(), Align2::CENTER_CENTER, text, theme::medium(13.5), ink);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

impl Dialog for Setup {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        // The brand's ground is dark whatever the IDE will look like: its fields and
        // boxes are drawn dark here, and the chosen colours come when Setup ends.
        if theme::theme().id != "dark" {
            theme::set_dark(ui.ctx(), true);
        }
        let screen = ui.ctx().content_rect();
        let mut open = true;
        let mut then: Option<&'static str> = None;
        let mut restart = false;
        Modal::new(Id::unique("setup"))
            .frame(egui::Frame::NONE.fill(GROUND))
            .backdrop_color(GROUND)
            .show(ui.ctx(), |ui| {
                let (all, _) = ui.allocate_exact_size(screen.size(), Sense::hover());
                // The window's own title bar is under Setup: its buttons and the space that
                // moves the window are drawn here too.
                crate::chrome::title_bar(ui, ide, Rect::from_min_size(all.min, vec2(all.width(), 36.0)));
                // Wide enough: the steps and the maze on the left, as on the splash.
                let side = if all.width() >= 820.0 { 300.0 } else { 0.0 };
                if side > 0.0 {
                    self.side(ui, ide, Rect::from_min_size(all.min, vec2(side, all.height())));
                }
                let left = all.left() + side + if side > 0.0 { 56.0 } else { 28.0 };
                let right = (all.right() - 28.0).min(left + 640.0);
                let mut y = all.top() + 48.0;
                if side == 0.0 {
                    let words = format!("Step {} of {}", self.step + 1, STEPS.len());
                    ui.painter()
                        .text(pos2(left, y), Align2::LEFT_TOP, words, theme::ui(12.5), SOFT);
                    y += 26.0;
                }
                let h = heading(ui, pos2(left, y), STEPS[self.step], 34.0, Color32::WHITE).y;
                y += h + 8.0;
                let about = ui
                    .painter()
                    .layout(ABOUT[self.step].to_owned(), theme::ui(14.0), SOFT, right - left);
                y += about.size().y;
                ui.painter().galley(pos2(left, y - about.size().y), about, SOFT);
                y += 26.0;
                let foot = all.bottom() - 84.0;
                let body = Rect::from_min_max(pos2(left, y), pos2(right, foot - 12.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
                ScrollArea::vertical()
                    .id_salt(("setup step", self.step))
                    .show(&mut child, |ui| {
                        ui.set_width(body.width());
                        ui.spacing_mut().item_spacing.y = 8.0;
                        match self.step {
                            0 => self.look(ui, ide),
                            1 => self.tools(ui, ide),
                            2 => self.identity(ui),
                            _ => {
                                let (t, r) = self.start(ui, ide);
                                then = t;
                                restart |= r;
                            }
                        }
                    });
                // The foot: Skip on the left, Back and Next on the right.
                ui.painter().hline(left..=right, foot, Stroke::new(1.0, LINE));
                let bar = Rect::from_min_max(pos2(left, foot + 20.0), pos2(right, foot + 58.0));
                let mut row = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(bar)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                row.spacing_mut().item_spacing.x = 10.0;
                let last = self.step + 1 == STEPS.len();
                if !last {
                    let next = pill(&mut row, "Next", true);
                    let enter = row.input(|i| i.key_pressed(Key::Enter));
                    if next.clicked() || (enter && !row.ctx().egui_wants_keyboard_input()) {
                        self.step += 1;
                        self.first = true;
                    }
                } else if self.plugins_changed(ide) {
                    // Plugins come and go only with a start: Finish is the restart.
                    restart |= pill(&mut row, "Finish and restart", true).clicked();
                } else if pill(&mut row, "Finish", true).clicked() && self.finish(ide) {
                    open = false;
                }
                if self.step > 0 && pill(&mut row, "Back", false).clicked() {
                    self.step -= 1;
                    self.first = true;
                }
                let mut skip = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(bar)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                let s = skip.add(
                    egui::Label::new(RichText::new("Skip setup").font(theme::ui(13.0)).color(SOFT))
                        .sense(Sense::click()),
                );
                if s.hovered() {
                    skip.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if s.on_hover_text("Keep the settings as they are; Setup is under Help")
                    .clicked()
                {
                    self.skip(ide);
                    open = false;
                }
            });
        // The step that ends Setup with an action: it runs once Setup has closed.
        if let Some(id) = then
            && self.finish(ide)
        {
            ide.run_action(id);
            return false;
        }
        if restart && self.finish(ide) {
            crate::plugins::restart(ide);
            return false;
        }
        if !open {
            return false;
        }
        true
    }
}

impl Setup {
    /// The brand, the steps, and the maze whose thread goes as far as the steps.
    fn side(&mut self, ui: &mut Ui, ide: &Ide, r: Rect) {
        let p = ui.painter();
        p.rect_filled(r, 0.0, Color32::from_rgb(0x1b, 0x1c, 0x1f));
        p.vline(r.right(), r.y_range(), Stroke::new(1.0, LINE));
        let o = r.min + vec2(40.0, 44.0);
        icons::draw(p, "tile", ide.tile, Rect::from_min_size(o, vec2(40.0, 40.0)), None);
        wordmark(p, o + vec2(0.0, 58.0), 20.0, Color32::WHITE);
        let product = ide.name.trim_start_matches("Daedalus").trim();
        heading(ui, o + vec2(-1.0, 86.0), product, 26.0, Color32::WHITE);
        let p = ui.painter();
        // The steps, one under the other: done, now, to come.
        let mut y = o.y + 150.0;
        for (i, name) in STEPS.iter().enumerate() {
            let c = pos2(o.x + 11.0, y);
            if i < self.step {
                p.circle_filled(c, 11.0, RAISED);
                icons::mono(p, "check", c, 13.0, Color32::WHITE);
            } else if i == self.step {
                p.circle_stroke(c, 10.5, Stroke::new(1.5, theme::GOLD));
                p.text(
                    c,
                    Align2::CENTER_CENTER,
                    (i + 1).to_string(),
                    theme::medium(12.0),
                    Color32::WHITE,
                );
            } else {
                p.circle_stroke(c, 10.5, Stroke::new(1.0, LINE));
                p.text(c, Align2::CENTER_CENTER, (i + 1).to_string(), theme::ui(12.0), SOFT);
            }
            let color = if i == self.step { Color32::WHITE } else { SOFT };
            p.text(pos2(o.x + 34.0, y), Align2::LEFT_CENTER, *name, theme::ui(14.0), color);
            y += 40.0;
        }
        // The thread finds its way as the steps go: gold is kept for the thread.
        use std::sync::LazyLock;
        static MAZE: LazyLock<Maze> = LazyLock::new(|| Maze::new(11, 11, 7));
        let side = (r.width() - 80.0).min(r.bottom() - y - 60.0);
        if side > 100.0 {
            let maze = Rect::from_min_size(pos2(o.x, r.bottom() - 40.0 - side), vec2(side, side));
            let goal = self.step as f32 / (STEPS.len() - 1) as f32;
            let t = ui.ctx().animate_value_with_time(Id::unique("setup thread"), goal, 0.6);
            MAZE.draw_with(ui.painter(), maze, Stroke::new(1.5, RAISED), 2.5, ease(t));
        }
    }

    fn look(&mut self, ui: &mut Ui, ide: &mut Ide) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            // Two cards side by side, as wide as the page lets them be.
            let w = ((ui.available_width() - 16.0) / 2.0).min(236.0);
            for (dark, which, name) in [(true, "dark", "Dark"), (false, "light", "Light")] {
                let (r, resp) = ui.allocate_exact_size(vec2(w, w * 150.0 / 236.0), Sense::click());
                if resp.gained_focus() {
                    resp.scroll_to_me(None);
                }
                let system_is = ui.ctx().system_theme() != Some(egui::Theme::Light);
                let on = ide.settings.theme == which || (ide.settings.theme == SYSTEM_THEME && system_is == dark);
                preview(ui, r, &theme::built_in(which, None));
                let edge = if on {
                    Stroke::new(2.0, Color32::WHITE)
                } else {
                    Stroke::new(1.0, LINE)
                };
                ui.painter().rect_stroke(r, 10.0, edge, StrokeKind::Inside);
                if resp.has_focus() {
                    ui.painter()
                        .rect_stroke(r.expand(4.0), 13.0, Stroke::new(1.5, theme::GOLD), StrokeKind::Inside);
                }
                let ink = if dark {
                    Color32::from_rgb(0xdf, 0xe1, 0xe5)
                } else {
                    theme::INK
                };
                ui.painter().text(
                    pos2(r.left() + 12.0, r.bottom() - 13.0),
                    Align2::LEFT_CENTER,
                    name,
                    theme::medium(13.0),
                    ink,
                );
                // The chosen one carries a mark that shows on a light card as on a dark one.
                if on {
                    let c = pos2(r.right() - 16.0, r.bottom() - 14.0);
                    ui.painter().circle(c, 9.0, GROUND, Stroke::new(1.0, Color32::WHITE));
                    icons::mono(ui.painter(), "check", c, 12.0, Color32::WHITE);
                }
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
                if resp.clicked() {
                    ide.settings.theme = which.into();
                }
            }
        });
        let mut follow = ide.settings.theme == SYSTEM_THEME;
        if check(ui, &mut follow, "Follow the colours of the system").changed() {
            let dark_now = ui.ctx().system_theme() != Some(egui::Theme::Light);
            ide.settings.theme = if follow {
                SYSTEM_THEME
            } else if dark_now {
                "dark"
            } else {
                "light"
            }
            .into();
        }
        ui.add_space(14.0);
        ui.label(RichText::new("Size of the whole window").color(SOFT));
        let was = ide.settings.zoom;
        pills(
            ui,
            &mut ide.settings.zoom,
            &[(1.0, "100 %"), (1.1, "110 %"), (1.25, "125 %"), (1.5, "150 %")],
        );
        // The size shows at once, so it can be judged on this page.
        if ide.settings.zoom != was {
            ui.ctx().set_zoom_factor(ide.settings.zoom);
        }
    }

    fn tools(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let dot = |ui: &mut Ui, ok: bool, name: &str, state: &str| {
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 20.0), Sense::hover());
                let green = Color32::from_rgb(0x5f, 0xb8, 0x65);
                ui.painter()
                    .circle_filled(r.center(), 4.0, if ok { green } else { LINE });
                ui.label(RichText::new(name).color(Color32::WHITE));
                ui.add(egui::Label::new(RichText::new(state).color(SOFT).font(theme::ui(13.0))).wrap());
            });
        };
        ui.label(
            RichText::new("Version control")
                .font(theme::medium(14.0))
                .color(Color32::WHITE),
        );
        match &self.git {
            Some(v) => dot(ui, true, "Git", v),
            None => dot(ui, false, "Git", "Not installed. Version control needs it: git-scm.com"),
        }
        let managers = ide.registry.package_managers.clone();
        if !managers.is_empty() {
            ui.add_space(10.0);
            ui.label(
                RichText::new("Package managers")
                    .font(theme::medium(14.0))
                    .color(Color32::WHITE),
            );
            let found: Vec<bool> = managers.iter().map(|m| ide.env.find(m.id).is_some()).collect();
            for (m, f) in managers.iter().zip(&found) {
                let state = if *f {
                    "Found".to_string()
                } else {
                    format!("Not installed. {}", m.get)
                };
                dot(ui, *f, m.name, &state);
            }
            ui.add_space(4.0);
            ui.label(RichText::new("New projects use").color(SOFT));
            let mut now: &'static str = managers
                .iter()
                .zip(&found)
                .find(|(m, f)| m.id == ide.settings.package_manager && **f)
                .map(|(m, _)| m)
                .or_else(|| managers.iter().zip(&found).find(|(_, f)| **f).map(|(m, _)| m))
                .map_or("", |m| m.id);
            let was = now;
            // Only one that is installed can make projects.
            let all: Vec<(&'static str, &str)> = managers
                .iter()
                .zip(&found)
                .filter(|(_, f)| **f)
                .map(|(m, _)| (m.id, m.name))
                .collect();
            pills(ui, &mut now, &all);
            if now != was {
                ide.settings.package_manager = now.to_string();
            }
        }
        ui.add_space(10.0);
        ui.label(RichText::new("Plugins").font(theme::medium(14.0)).color(Color32::WHITE));
        for info in ide.plugins.clone() {
            let mut on = !ide.settings.disabled_plugins.iter().any(|d| d == info.id);
            if check(ui, &mut on, info.name).changed() {
                ide.settings.disabled_plugins.retain(|d| d != info.id);
                if !on {
                    ide.settings.disabled_plugins.push(info.id.into());
                }
            }
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                ui.add(egui::Label::new(RichText::new(info.description).color(SOFT).font(theme::ui(12.5))).wrap());
            });
        }
        if self.plugins_changed(ide) {
            ui.label(RichText::new("A change of plugins counts from the next start.").color(Color32::WHITE));
        }
    }

    fn identity(&mut self, ui: &mut Ui) {
        if self.git.is_none() {
            ui.label(RichText::new("Git is not installed, so there is nothing to set here.").color(SOFT));
            return;
        }
        let name = Id::unique("setup git name");
        crate::dialogs::focus_once(ui, name, &mut self.first);
        ui.label(RichText::new("Name").color(SOFT));
        field(ui, name, &mut self.now.name, "Your Name", 380.0);
        ui.label(RichText::new("E-mail").color(SOFT));
        field(
            ui,
            Id::unique("setup git email"),
            &mut self.now.email,
            "you@example.com",
            380.0,
        );
        ui.add(
            egui::Label::new(
                RichText::new("For every repository on this computer (git config --global). Written when you finish.")
                    .color(SOFT)
                    .font(theme::ui(12.5)),
            )
            .wrap(),
        );
        error(ui, &self.error);
    }

    /// The last step. Returns the action to run after Setup, or a restart.
    fn start(&mut self, ui: &mut Ui, ide: &Ide) -> (Option<&'static str>, bool) {
        if self.plugins_changed(ide) {
            ui.label(
                RichText::new("Plugins were turned on or off. The IDE starts again to use them when you finish.")
                    .color(Color32::WHITE),
            );
            return (None, false);
        }
        let mut then = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let w = ((ui.available_width() - 28.0) / 3.0).min(150.0);
            for (icon, name, id) in [
                ("add", "New Project", "new-project"),
                ("folder", "Open", "open"),
                ("branch", "Clone Repository", "clone"),
            ] {
                let (r, resp) = ui.allocate_exact_size(vec2(w, 112.0), Sense::click());
                let fill = if resp.hovered() {
                    RAISED
                } else {
                    Color32::from_rgb(0x20, 0x21, 0x24)
                };
                ui.painter()
                    .rect(r, 14.0, fill, Stroke::new(1.0, LINE), StrokeKind::Inside);
                if resp.has_focus() {
                    ui.painter()
                        .rect_stroke(r.expand(4.0), 17.0, Stroke::new(1.5, theme::GOLD), StrokeKind::Inside);
                }
                icons::mono(
                    ui.painter(),
                    icon,
                    pos2(r.center().x, r.top() + 42.0),
                    26.0,
                    Color32::WHITE,
                );
                ui.painter().text(
                    pos2(r.center().x, r.bottom() - 26.0),
                    Align2::CENTER_CENTER,
                    name,
                    theme::ui(13.5),
                    Color32::WHITE,
                );
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                if resp.clicked() {
                    then = Some(id);
                }
            }
        });
        ui.add_space(18.0);
        ui.label(
            RichText::new("Keys to remember")
                .font(theme::medium(14.0))
                .color(Color32::WHITE),
        );
        for (name, keys) in [
            ("Search Everywhere", "Shift Shift".to_string()),
            ("Find Action", ide.keys_of("find-action")),
            ("Go to File", ide.keys_of("find-file")),
            ("Settings", ide.keys_of("settings")),
        ] {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            let p = ui.painter();
            p.text(
                pos2(r.left(), r.center().y),
                Align2::LEFT_CENTER,
                name,
                theme::ui(13.0),
                SOFT,
            );
            p.text(
                pos2(r.left() + 180.0, r.center().y),
                Align2::LEFT_CENTER,
                keys,
                theme::medium(13.0),
                Color32::WHITE,
            );
        }
        (then, false)
    }
}

/// Choices as the brand draws them: pills with a thin edge, the chosen one white.
fn pills<T: PartialEq + Copy>(ui: &mut Ui, now: &mut T, all: &[(T, &str)]) {
    const EDGE: Color32 = Color32::from_rgb(0x5d, 0x60, 0x68);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (v, name) in all {
            let on = *now == *v;
            let ink = if on { GROUND } else { SOFT };
            let g = ui.painter().layout_no_wrap((*name).into(), theme::ui(13.5), ink);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 36.0, 34.0), Sense::click());
            let (fill, edge) = match () {
                () if on => (Color32::WHITE, Color32::WHITE),
                () if resp.hovered() => (RAISED, EDGE),
                () => (GROUND, EDGE),
            };
            ui.painter().rect(
                r,
                CornerRadius::same(17),
                fill,
                Stroke::new(1.0, edge),
                StrokeKind::Inside,
            );
            if resp.has_focus() {
                ui.painter().rect_stroke(
                    r.expand(3.0),
                    CornerRadius::same(20),
                    Stroke::new(2.0, theme::GOLD),
                    StrokeKind::Outside,
                );
            }
            ui.painter().galley(r.center() - g.size() / 2.0, g, ink);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *name));
            if resp.clicked() {
                *now = *v;
            }
        }
    });
}
