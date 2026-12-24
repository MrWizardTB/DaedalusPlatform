//! The frame of an open project: toolbar, stripes, tool windows, tabs and
//! status bar.

use std::path::Path;
use std::time::{Duration, Instant};

use daedalus_platform::ext::RunConfig;
use daedalus_platform::project;
use daedalus_platform::text::search::fuzzy;
use egui::emath::GuiRounding as _;
use egui::{Align2, Color32, CursorIcon, Painter, Popup, Rect, Response, Sense, Stroke, Ui, pos2, vec2};

use crate::ext::{Side, ToolWindow};
use crate::ide::{Content, Ide, Tone};
use crate::{brand, code, diff, editor, icons, run, theme, widgets};

const BAR: f32 = 42.0;
const STRIPE: f32 = 42.0;
const STATUS: f32 = 27.0;
pub const HEAD: f32 = 38.0;

pub fn show(ui: &mut Ui, ide: &mut Ide, windows: &mut [Box<dyn ToolWindow>], screen: Rect) {
    let p = theme::p();
    // Opening a tool window (Terminal, Commit, Run…) ends Zen mode, so it can be seen.
    let l = &ide.layout;
    if ide.zen && !(l.left.is_empty() && l.right.is_empty() && l.bottom.is_empty()) {
        ide.set_zen(false);
    }
    if ide.zen {
        zen(ui, ide, screen);
        return;
    }
    ui.painter().rect_filled(screen, 0.0, p.panel);
    let line = Stroke::new(1.0, p.line);
    let bar = Rect::from_min_max(screen.min, pos2(screen.right(), screen.top() + BAR));
    let status = Rect::from_min_max(pos2(screen.left(), screen.bottom() - STATUS), screen.max);
    let mid = Rect::from_min_max(bar.left_bottom(), status.right_top());
    widgets::area(ui, "toolbar", bar, |ui| {
        // The toolbar may have colours of its own (Light with Dark Toolbar).
        let _bar = theme::on(theme::Surface::Toolbar);
        theme::restyle(ui);
        ui.painter().rect_filled(bar, 0.0, theme::p().panel);
        // With the IDE's own title bar, the toolbar moves the window and ends in its buttons.
        let rest = crate::chrome::title_bar(ui, ide, bar);
        toolbar(ui, ide, rest);
    });
    widgets::area(ui, "status", status, |ui| status_bar(ui, ide, status));
    ui.painter().hline(screen.x_range(), bar.bottom() - 0.5, line);
    ui.painter().hline(screen.x_range(), status.top() + 0.5, line);

    let left = Rect::from_min_max(mid.min, pos2(mid.left() + STRIPE, mid.bottom()));
    let right = Rect::from_min_max(pos2(mid.right() - STRIPE, mid.top()), mid.max);
    // A click outside every tool window means work in the editor; the window that
    // gets the click takes it back below.
    if ui.input(|i| i.pointer.any_pressed()) && !ui.rect_contains_pointer(left) && !ui.rect_contains_pointer(right) {
        ide.active_window = "";
    }
    widgets::area(ui, "left stripe", left, |ui| stripe(ui, ide, windows, left, true));
    widgets::area(ui, "right stripe", right, |ui| stripe(ui, ide, windows, right, false));
    ui.painter().vline(left.right() + 0.5, mid.y_range(), line);
    ui.painter().vline(right.left() - 0.5, mid.y_range(), line);

    let mut work = Rect::from_min_max(
        pos2(left.right() + 1.0, mid.top()),
        pos2(right.left() - 1.0, mid.bottom()),
    );
    if !ide.layout.bottom.is_empty() {
        let most = work.height() - 160.0;
        let h = ide
            .layout
            .bottom_size
            .clamp(90.0, most.max(90.0))
            .round_to_pixels(ui.pixels_per_point());
        let r = Rect::from_min_max(pos2(work.left(), work.bottom() - h), work.max);
        work.max.y = r.top() - 1.0;
        let id = ide.layout.bottom;
        tool_window(ui, ide, windows, id, r);
        let s = Rect::from_min_max(pos2(r.left(), work.bottom()), pos2(r.right(), r.top()));
        ui.painter().rect_filled(s, 0.0, p.line);
        widgets::splitter(ui, "bottom", s, false, false, &mut ide.layout.bottom_size, 90.0..=most);
    }
    if !ide.layout.left.is_empty() {
        let most = (work.width() - 300.0).max(180.0);
        let w = ide
            .layout
            .left_size
            .clamp(180.0, most)
            .round_to_pixels(ui.pixels_per_point());
        let r = Rect::from_min_max(work.min, pos2(work.left() + w, work.bottom()));
        work.min.x = r.right() + 1.0;
        let id = ide.layout.left;
        tool_window(ui, ide, windows, id, r);
        let s = Rect::from_min_max(r.right_top(), pos2(work.left(), r.bottom()));
        ui.painter().rect_filled(s, 0.0, p.line);
        widgets::splitter(ui, "left", s, true, true, &mut ide.layout.left_size, 180.0..=most);
    }
    if !ide.layout.right.is_empty() {
        let most = (work.width() - 260.0).max(200.0);
        let w = ide
            .layout
            .right_size
            .clamp(200.0, most)
            .round_to_pixels(ui.pixels_per_point());
        let r = Rect::from_min_max(pos2(work.right() - w, work.top()), work.max);
        work.max.x = r.left() - 1.0;
        let id = ide.layout.right;
        tool_window(ui, ide, windows, id, r);
        let s = Rect::from_min_max(work.right_top(), r.left_bottom());
        ui.painter().rect_filled(s, 0.0, p.line);
        widgets::splitter(ui, "right", s, true, false, &mut ide.layout.right_size, 200.0..=most);
    }
    widgets::area(ui, "work", work, |ui| editors(ui, ide, work));
    files_dropped(ui, ide);
}

/// Zen mode: only the code, in a calm column in the middle of the screen.
fn zen(ui: &mut Ui, ide: &mut Ide, screen: Rect) {
    let p = theme::p();
    ui.painter().rect_filled(screen, 0.0, p.editor);
    let top = Rect::from_min_size(screen.min, vec2(screen.width(), 32.0));
    widgets::area(ui, "zen top", top, |ui| crate::chrome::strip(ui, ide, top, ""));
    let work = Rect::from_center_size(screen.center(), vec2(screen.width().min(1080.0), screen.height()))
        .shrink2(vec2(0.0, 32.0));
    widgets::area(ui, "work", work, |ui| editors(ui, ide, work));
    // The way out is always in sight, quietly, left of the window's buttons.
    let buttons = if crate::chrome::ours(ide) { 132.0 } else { 0.0 };
    let out = Rect::from_min_size(
        pos2(screen.right() - 150.0 - buttons, screen.top() + 5.0),
        vec2(142.0, 22.0),
    );
    widgets::area(ui, "zen out", out, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::link(ui, "Exit Zen Mode").clicked() {
                ide.run_action("zen");
            }
        });
    });
    files_dropped(ui, ide);
}

/// Letters on a colour that always is the same for the same name.
/// Where a project keeps its own logo: an SVG file in its settings folder, which goes
/// with the code.
pub fn logo_path(folder: &std::path::Path) -> std::path::PathBuf {
    folder.join(project::SETTINGS_DIR).join("icon.svg")
}

/// A project's logo if it has one that can be drawn, else the coloured letters.
pub fn project_badge(p: &Painter, rect: Rect, folder: &std::path::Path) {
    let file = logo_path(folder);
    let changed = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    if let Some(at) = changed {
        let px = (rect.width() * p.ctx().pixels_per_point()).round() as u32;
        let id = egui::Id::unique(("project logo", &file, at, px));
        let texture = p.ctx().data(|d| d.get_temp::<Option<egui::TextureHandle>>(id));
        let texture = texture.unwrap_or_else(|| {
            let made = std::fs::read_to_string(&file)
                .ok()
                .and_then(|text| crate::svgview::draw(&text, [px, px]).ok())
                .map(|(i, _)| {
                    p.ctx()
                        .load_texture(file.to_string_lossy(), i, egui::TextureOptions::LINEAR)
                });
            p.ctx().data_mut(|d| d.insert_temp(id, made.clone()));
            made
        });
        if let Some(t) = texture {
            // A logo that is not square keeps its shape, in the middle of the square.
            let [w, h] = t.resolution().map(|n| n as f32);
            let k = (rect.width() / w).min(rect.height() / h);
            let at = Rect::from_center_size(rect.center(), egui::vec2(w * k, h * k));
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            p.image(t.id(), at, uv, Color32::WHITE);
            return;
        }
    }
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    badge(p, rect, &name);
}

pub fn badge(p: &Painter, rect: Rect, name: &str) {
    const COLORS: [u32; 7] = [0xd9774b, 0x5b7bff, 0x3f9b6c, 0xb0619a, 0xb08a2e, 0x3a93a8, 0xc2575c];
    let n = name
        .bytes()
        .fold(7usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    let c = COLORS[n % COLORS.len()];
    let [_, r, g, b] = c.to_be_bytes();
    p.rect_filled(rect, 5.0, Color32::from_rgb(r, g, b));
    let size = rect.height() * 0.5;
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        project::initials(name),
        theme::semibold(size),
        Color32::WHITE,
    );
}

// ---- toolbar ----------------------------------------------------------------

/// Words with an arrow that open a menu.
fn drop_button(ui: &mut Ui, icon: impl FnOnce(&Painter, Rect), label: &str, strong: bool, most: f32) -> Response {
    let p = theme::p();
    let font = if strong { theme::medium(13.5) } else { theme::ui(13.0) };
    let mut job = egui::text::LayoutJob::simple_singleline(label.into(), font, p.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width(most);
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 62.0, 30.0), Sense::click());
    if resp.hovered() || Popup::is_id_open(ui.ctx(), Popup::default_response_id(&resp)) {
        ui.painter().rect_filled(r, 6.0, p.hover);
    }
    if resp.has_focus() {
        ui.painter()
            .rect_stroke(r, 6.0, Stroke::new(1.5, p.focus), egui::StrokeKind::Inside);
    }
    icon(
        ui.painter(),
        Rect::from_center_size(pos2(r.left() + 18.0, r.center().y), vec2(20.0, 20.0)),
    );
    ui.painter().galley(
        pos2(r.left() + 35.0, r.center().y - g.size().y / 2.0),
        g.clone(),
        p.text,
    );
    icons::mono(
        ui.painter(),
        "chevron-down",
        pos2(r.left() + 35.0 + g.size().x + 13.0, r.center().y),
        12.0,
        p.dim,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

fn toolbar(ui: &mut Ui, ide: &mut Ide, bar: Rect) {
    let p = theme::p();
    let narrow = bar.width() < 1000.0;
    let mark = Rect::from_center_size(pos2(bar.left() + 22.0, bar.center().y), vec2(24.0, 24.0));
    icons::draw(ui.painter(), "tile small", ide.tile_small, mark, None);
    let lead = Rect::from_min_max(
        bar.min + vec2(44.0, 6.0),
        pos2(bar.center().x + if narrow { 60.0 } else { 160.0 }, bar.bottom() - 6.0),
    );
    widgets::area(ui, "lead", lead, |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let r = widgets::icon_button_sized(ui, "menu", "Main menu", false, 30.0, Some(p.dim));
            widgets::menu_of(&r, |ui| main_menu(ui, ide));
            let Some(project) = ide.project.clone() else { return };
            let root = project.root.clone();
            let r = drop_button(ui, |p, r| project_badge(p, r, &root), &project.name, true, 200.0);
            widgets::menu_of(&r, |ui| projects_menu(ui, ide));
            if let Some(g) = &ide.git {
                let mut label = g.branch.clone();
                if g.ahead > 0 {
                    label.push_str(&format!(" ↑{}", g.ahead));
                }
                if g.behind > 0 {
                    label.push_str(&format!(" ↓{}", g.behind));
                }
                let r = drop_button(
                    ui,
                    |q, r| icons::mono(q, "branch", r.center(), 16.0, p.dim),
                    &label,
                    true,
                    180.0,
                );
                widgets::menu_of(&r, |ui| git_menu(ui, ide));
            }
        });
    });
    let tail = Rect::from_min_max(pos2(lead.right(), bar.top() + 6.0), bar.max - vec2(8.0, 6.0));
    widgets::area(ui, "tail", tail, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let tip = |ide: &Ide, name: &str, id: &str| format!("{name}  {}", ide.keys_of(id));
            if widgets::icon_button_sized(
                ui,
                "settings",
                &tip(ide, "Settings", "settings"),
                false,
                30.0,
                Some(p.dim),
            )
            .clicked()
            {
                ide.run_action("settings");
            }
            if widgets::icon_button_sized(ui, "search", "Search Everywhere  Shift Shift", false, 30.0, Some(p.dim))
                .clicked()
            {
                ide.run_action("search");
            }
            ui.add_space(3.0);
            let (l, _) = ui.allocate_exact_size(vec2(9.0, 18.0), Sense::hover());
            ui.painter().vline(l.center().x, l.y_range(), Stroke::new(1.0, p.edge));
            ui.add_space(3.0);
            let r = widgets::icon_button_sized(ui, "more", "More", false, 30.0, Some(p.dim));
            widgets::menu_of(&r, |ui| {
                for id in ["run-file", "stop", "edit-runs"] {
                    action_item(ui, ide, id);
                }
            });
            // Always in their places, so that nothing moves when a run starts or ends:
            // Stop is there, greyed, when nothing runs.
            let current = run::chosen(ide);
            let file = ide.runs.selected == run::CURRENT_FILE;
            let running = current.as_ref().is_some_and(|c| ide.runs.is_running(&c.name));
            let any = ide.runs.any();
            ui.add_enabled_ui(any, |ui| {
                let c = if any { p.red } else { p.faint };
                if widgets::icon_button_sized(ui, "stop-square", &tip(ide, "Stop", "stop"), false, 30.0, Some(c))
                    .clicked()
                {
                    match current.as_ref().filter(|_| running) {
                        Some(c) => ide.runs.stop(&c.name.clone()),
                        None => ide.run_action("stop"),
                    }
                }
            });
            if ide.registry.run_types.iter().any(|t| t.debugs()) {
                let on = current.as_ref().is_some_and(|c| run::can_debug(ide, c));
                ui.add_enabled_ui(on, |ui| {
                    if widgets::icon_button_sized(ui, "bug", &tip(ide, "Debug", "debug"), false, 30.0, Some(p.green))
                        .clicked()
                    {
                        ide.run_action("debug");
                    }
                });
            }
            // One that runs several at once starts another instead.
            let again = running && !current.as_ref().is_some_and(|c| c.parallel);
            let icon = if again { "rerun" } else { "play" };
            let name = if again { "Rerun" } else { "Run" };
            ui.add_enabled_ui(current.is_some(), |ui| {
                if widgets::icon_button_sized(ui, icon, &tip(ide, name, "run"), false, 30.0, Some(p.green)).clicked() {
                    ide.run_action("run");
                }
            });
            let kind = current
                .as_ref()
                .and_then(|c| ide.registry.run_type(&c.kind))
                .map_or("package", |t| t.icon());
            let label = if file {
                "Current File".to_string()
            } else {
                current
                    .as_ref()
                    .map_or("Add Configuration…", |c| c.name.as_str())
                    .to_string()
            };
            let r = drop_button(
                ui,
                |q, r| icons::color(q, kind, r.center(), 16.0, p.dim),
                &label,
                true,
                if narrow { 110.0 } else { 220.0 },
            );
            widgets::menu_of(&r, |ui| runs_menu(ui, ide));
        });
    });
}

/// An action as a line in a menu.
pub fn action_item(ui: &mut Ui, ide: &mut Ide, id: &str) {
    let Some(a) = ide.actions.iter().find(|a| a.id == id).cloned() else {
        return;
    };
    let on = (a.enabled)(ide);
    let keys = ide.keys_of(id);
    if widgets::menu_item(ui, a.icon, a.name.trim_start_matches('-'), &keys, on).clicked() {
        (a.run)(ide);
        ui.close();
    }
}

fn main_menu(ui: &mut Ui, ide: &mut Ide) {
    let list = ide.actions.clone();
    let mut tops: Vec<&str> = vec![
        "File", "Edit", "View", "Navigate", "Code", "Run", "Git", "Tools", "Help",
    ];
    for a in list.iter() {
        let top = a.menu.split('/').next().unwrap_or_default();
        if !top.is_empty() && !tops.contains(&top) {
            tops.insert(tops.len() - 1, top);
        }
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.set_max_width(210.0);
    for top in tops {
        let mine: Vec<_> = list.iter().filter(|a| a.menu.split('/').next() == Some(top)).collect();
        if mine.is_empty() {
            continue;
        }
        sub_menu(ui, top, |ui| {
            for (i, a) in mine.iter().filter(|a| !a.menu.contains('/')).enumerate() {
                if i > 0 && a.name.starts_with('-') {
                    widgets::menu_line(ui);
                }
                action_item(ui, ide, &a.id);
            }
            let mut subs: Vec<&str> = mine
                .iter()
                .filter_map(|a| a.menu.split_once('/').map(|m| m.1))
                .collect();
            subs.dedup();
            for s in subs {
                widgets::menu_line(ui);
                sub_menu(ui, s, |ui| {
                    for a in mine.iter().filter(|a| a.menu.ends_with(&format!("/{s}"))) {
                        action_item(ui, ide, &a.id);
                    }
                });
            }
        });
    }
}

fn sub_menu(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    let r = widgets::menu_item(ui, "", name, "", true);
    icons::mono(
        ui.painter(),
        "chevron-right",
        pos2(r.rect.right() - 14.0, r.rect.center().y),
        12.0,
        theme::p().dim,
    );
    egui::containers::menu::SubMenu::default().show(ui, &r, |ui| {
        ui.set_max_width(330.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
    });
}

fn projects_menu(ui: &mut Ui, ide: &mut Ide) {
    ui.spacing_mut().item_spacing.y = 0.0;
    for id in ["new-project", "open", "close-project"] {
        action_item(ui, ide, id);
    }
    let here = ide.project.as_ref().map(|p| p.root.clone());
    let recent: Vec<_> = ide
        .memory
        .recent
        .iter()
        .filter(|r| Some(*r) != here.as_ref() && r.is_dir())
        .take(10)
        .cloned()
        .collect();
    if !recent.is_empty() {
        widgets::menu_line(ui);
        label(ui, "Recent Projects");
    }
    for path in recent {
        let p = theme::p();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(320.0), 42.0), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, 5.0, p.selected);
        }
        project_badge(
            ui.painter(),
            Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(24.0, 24.0)),
            &path,
        );
        ui.painter().text(
            pos2(r.left() + 42.0, r.center().y - 8.0),
            Align2::LEFT_CENTER,
            &name,
            theme::ui(13.0),
            p.text,
        );
        widgets::text(
            ui.painter(),
            pos2(r.left() + 42.0, r.center().y + 9.0),
            Align2::LEFT_CENTER,
            &ide.env.short(&path),
            theme::ui(12.0),
            p.dim,
            r.width() - 50.0,
        );
        if resp.clicked() {
            ide.open_project(&path);
            ui.close();
        }
    }
}

pub fn label(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(180.0, 24.0), Sense::hover());
    ui.painter().text(
        pos2(r.left() + 10.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        theme::medium(12.0),
        theme::p().dim,
    );
}

fn git_menu(ui: &mut Ui, ide: &mut Ide) {
    ui.spacing_mut().item_spacing.y = 0.0;
    // As in WebStorm: a field on top narrows the actions and branches as you type.
    let id = egui::Id::unique("branch search");
    // A popup that was not drawn a moment ago was just opened: it starts empty, with the keyboard.
    let pass = ui.ctx().cumulative_pass_nr();
    let fresh = ui
        .data(|d| d.get_temp::<u64>(id.with("pass")))
        .is_none_or(|last| pass > last + 2);
    let mut query: String = if fresh {
        String::new()
    } else {
        ui.data(|d| d.get_temp(id)).unwrap_or_default()
    };
    let field = widgets::field(
        ui,
        id.with("field"),
        &mut query,
        "Search for branches and actions",
        300.0,
    );
    if fresh {
        field.request_focus();
    }
    ui.data_mut(|d| {
        d.insert_temp(id, query.clone());
        d.insert_temp(id.with("pass"), pass);
    });
    ui.add_space(4.0);
    let fits = |name: &str| fuzzy(query.trim(), name).is_some();
    let names: Vec<(String, String)> = ide
        .actions
        .iter()
        .map(|a| (a.id.clone(), a.name.trim_start_matches('-').to_string()))
        .collect();
    for id in ["pull", "commit", "push", "fetch", "branch"] {
        if names.iter().any(|(i, n)| i == id && fits(n)) {
            action_item(ui, ide, id);
        }
    }
    let Some(g) = ide.git.clone() else { return };
    // Enter in the field switches to the first branch that fits.
    let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if entered && !query.trim().is_empty() {
        let first = [false, true]
            .into_iter()
            .flat_map(|remote| g.branches.iter().filter(move |b| b.1 == remote))
            .find(|b| b.0 != g.branch && fits(&b.0));
        if let Some((name, remote)) = first {
            let to = if *remote {
                name.split_once('/').map_or(name.as_str(), |x| x.1)
            } else {
                name
            };
            ide.git_run(&["switch", to], &format!("Now on {to}"));
            ui.close();
            return;
        }
    }
    egui::ScrollArea::vertical()
        .max_height(360.0)
        .min_scrolled_height(360.0)
        .show(ui, |ui| {
            for remote in [false, true] {
                // As in WebStorm, the server's branches are listed even when they are here too:
                // each has its own menu (Compare, Delete on the server…).
                let list: Vec<_> = g
                    .branches
                    .iter()
                    .filter(|b| b.1 == remote && fits(&b.0))
                    .take(60)
                    .collect();
                if list.is_empty() {
                    continue;
                }
                widgets::menu_line(ui);
                label(ui, if remote { "Remote" } else { "Local" });
                for (name, _) in list {
                    let here = *name == g.branch;
                    // The branch in use is marked, not greyed out: it is the one thing to find here.
                    let hint = if here { "current" } else { "" };
                    let r = widgets::menu_item(ui, if here { "check" } else { "branch" }, name, hint, true);
                    if !here {
                        icons::mono(
                            ui.painter(),
                            "chevron-right",
                            pos2(r.rect.right() - 14.0, r.rect.center().y),
                            12.0,
                            theme::p().dim,
                        );
                    }
                    // As in WebStorm: each branch has its own menu, opened by pointing or clicking.
                    egui::containers::menu::SubMenu::default().show(ui, &r, |ui| {
                        ui.set_max_width(330.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        branch_menu(ui, ide, &g, name, remote);
                    });
                }
            }
        });
}

/// What can be done with one branch, from the branch popup.
fn branch_menu(ui: &mut Ui, ide: &mut Ide, g: &daedalus_platform::git::RepoState, name: &str, remote: bool) {
    let here = name == g.branch;
    let cur = g.branch.clone();
    let (server, short) = name.split_once('/').filter(|_| remote).unwrap_or(("", name));
    let item = |ui: &mut Ui, icon: &str, text: &str| widgets::menu_item(ui, icon, text, "", true).clicked();
    let mut chose = false;
    if !here && item(ui, "", "Checkout") {
        // A branch of the server is checked out as a local one that follows it.
        ide.git_run(&["switch", short], &format!("Now on {short}"));
        chose = true;
    }
    if item(ui, "add", &format!("New Branch from '{name}'…")) {
        let from = name.to_string();
        ide.dialogs.push(Box::new(crate::dialogs::Ask::new(
            "New Branch",
            &format!("Name of the new branch, from {from}"),
            "",
            "Create",
            move |i, new| i.git_run(&["switch", "-c", new, &from], &format!("Now on {new}")),
        )));
        chose = true;
    }
    if !here {
        widgets::menu_line(ui);
        if item(ui, "diff", &format!("Compare with '{cur}'")) {
            let compare = crate::dialogs::Compare::new(ide, name, &cur);
            ide.dialogs.push(Box::new(compare));
            chose = true;
        }
        if g.has_commits && item(ui, "", &format!("Merge '{name}' into '{cur}'")) {
            ide.git_run(&["merge", "--no-edit", name], &format!("{name} is merged into {cur}"));
            chose = true;
        }
        if g.has_commits && item(ui, "", &format!("Rebase '{cur}' onto '{name}'")) {
            ide.git_run(&["rebase", name], &format!("{cur} is rebased onto {name}"));
            chose = true;
        }
    }
    widgets::menu_line(ui);
    if !remote {
        // Push goes to the server the other branches came from.
        let to = g
            .branches
            .iter()
            .find_map(|(b, r)| r.then(|| b.split_once('/').map(|x| x.0)).flatten());
        if let Some(to) = to
            && item(ui, "", "Push")
        {
            ide.git_run(&["push", "-u", to, name], &format!("{name} is pushed to {to}"));
            chose = true;
        }
        if item(ui, "rename", "Rename…") {
            let old = name.to_string();
            ide.dialogs.push(Box::new(crate::dialogs::Ask::new(
                "Rename Branch",
                &format!("New name of {old}"),
                &old.clone(),
                "Rename",
                move |i, new| i.git_run(&["branch", "-m", &old, new], &format!("{old} is now {new}")),
            )));
            chose = true;
        }
    }
    if !here && item(ui, "delete", "Delete") {
        delete_branch(ide, name, remote, server, short);
        chose = true;
    }
    if chose {
        ui.close();
    }
}

/// Deletes a branch after asking; a local one not merged yet is asked about once more.
fn delete_branch(ide: &mut Ide, name: &str, remote: bool, server: &str, short: &str) {
    let (name, server, short) = (name.to_string(), server.to_string(), short.to_string());
    let text = if remote {
        format!("{short} will be deleted on {server}, for everyone who uses it.")
    } else {
        format!("The branch {name} will be deleted here. Its commits stay if another branch has them.")
    };
    ide.dialogs.push(Box::new(crate::dialogs::Confirm {
        title: format!("Delete {name}?"),
        text,
        button: "Delete".into(),
        danger: true,
        then: Box::new(move |ide| {
            if remote {
                ide.git_run(&["push", &server, "--delete", &short], &format!("{name} is deleted"));
                return;
            }
            let Some((root, cur)) = ide.git.as_ref().map(|g| (g.root.clone(), g.branch.clone())) else {
                return;
            };
            let (env, b, name) = (ide.env.clone(), name.clone(), name.clone());
            ide.jobs.run(
                move || daedalus_platform::git::run(&env, &root, &["branch", "-d", &b]),
                move |ide, r| {
                    match r {
                        Ok(_) => ide.note(Tone::Good, &format!("{name} is deleted"), ""),
                        // As in WebStorm: commits only on this branch are not lost without asking.
                        Err(e) if e.contains("not fully merged") => {
                            let n = name.clone();
                            ide.dialogs.push(Box::new(crate::dialogs::Confirm {
                                title: format!("{name} is not merged"),
                                text: format!(
                                    "{name} has commits that are not in {cur}. If no other branch has them, deleting it loses them."
                                ),
                                button: "Delete Anyway".into(),
                                danger: true,
                                then: Box::new(move |ide| {
                                    ide.git_run(&["branch", "-D", &n], &format!("{n} is deleted"));
                                }),
                            }));
                        }
                        Err(e) => ide.note(Tone::Error, "Git could not do that", &e),
                    }
                    ide.reload_changed();
                    ide.files_changed();
                },
            );
        }),
    }));
}

fn runs_menu(ui: &mut Ui, ide: &mut Ide) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let file = run::current_file(ide);
    if file.is_some() || ide.runs.selected == run::CURRENT_FILE {
        let icon = file
            .as_ref()
            .and_then(|c| ide.registry.run_type(&c.kind))
            .map_or("file", |t| t.icon());
        if run_row(
            ui,
            ide,
            icon,
            "Current File",
            file.as_ref(),
            false,
            ide.runs.selected == run::CURRENT_FILE,
        ) {
            ide.runs.selected = run::CURRENT_FILE.into();
            ide.remember();
            ui.close();
        }
        widgets::menu_line(ui);
    }
    let configs = ide.runs.configs.clone();
    egui::ScrollArea::vertical()
        .max_height(420.0)
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            let mut line = false;
            for c in &configs {
                // Temporary ones after a line, as in the list of the dialog.
                if c.temporary && !line {
                    widgets::menu_line(ui);
                    line = true;
                }
                let icon = ide.registry.run_type(&c.kind).map_or("", |t| t.icon());
                if run_row(
                    ui,
                    ide,
                    icon,
                    &c.name,
                    Some(c),
                    c.temporary,
                    c.name == ide.runs.selected,
                ) {
                    ide.runs.selected.clone_from(&c.name);
                    ide.remember();
                    ui.close();
                }
            }
        });
    if configs.is_empty() {
        label(ui, "Nothing to run was found yet");
    }
    widgets::menu_line(ui);
    if ide.runs.current().is_some_and(|c| c.temporary) {
        action_item(ui, ide, "save-run");
    }
    action_item(ui, ide, "edit-runs");
}

/// A row of the configurations' menu: chosen when clicked, with Run, Debug and Stop
/// at its right. Whether it was chosen.
fn run_row(
    ui: &mut Ui,
    ide: &mut Ide,
    icon: &str,
    name: &str,
    c: Option<&RunConfig>,
    faint: bool,
    chosen: bool,
) -> bool {
    let p = theme::p();
    let width = ui.available_width().clamp(300.0, 360.0);
    let (rect, r) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    let hot = r.hovered() || ui.rect_contains_pointer(rect);
    if hot {
        ui.painter().rect_filled(rect, 5.0, p.selected);
    } else if chosen {
        ui.painter().rect_filled(rect, 5.0, p.hover);
    }
    if !icon.is_empty() {
        icons::color(
            ui.painter(),
            icon,
            pos2(rect.left() + 15.0, rect.center().y),
            16.0,
            p.dim,
        );
    }
    let running = c.is_some_and(|c| ide.runs.is_running(&c.name));
    if running {
        // A green dot on its icon, as on the tab of a run.
        ui.painter()
            .circle_filled(pos2(rect.left() + 21.0, rect.center().y + 5.0), 3.0, p.green);
    }
    widgets::text(
        ui.painter(),
        pos2(rect.left() + 30.0, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        theme::ui(13.0),
        if faint { p.dim } else { p.text },
        width - 120.0,
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, name));
    if let Some(c) = c.filter(|_| hot) {
        let c = c.clone();
        let buttons = Rect::from_min_max(pos2(rect.right() - 92.0, rect.top() + 1.0), rect.max - vec2(4.0, 1.0));
        widgets::area(ui, ("run row", name), buttons, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if running && widgets::icon_button_sized(ui, "stop-square", "Stop", false, 24.0, Some(p.red)).clicked()
                {
                    ide.runs.stop(&c.name);
                    ui.close();
                }
                if run::can_debug(ide, &c)
                    && widgets::icon_button_sized(ui, "bug", "Debug", false, 24.0, Some(p.green)).clicked()
                {
                    start_from_menu(ide, c.clone(), true);
                    ui.close();
                }
                let (icon, tip) = if running && !c.parallel {
                    ("rerun", "Rerun")
                } else {
                    ("play", "Run")
                };
                if widgets::icon_button_sized(ui, icon, tip, false, 24.0, Some(p.green)).clicked() {
                    start_from_menu(ide, c.clone(), false);
                    ui.close();
                }
            });
        });
    }
    r.clicked()
}

fn start_from_menu(ide: &mut Ide, c: RunConfig, debug: bool) {
    if c.temporary || !ide.runs.configs.iter().any(|o| o.name == c.name) {
        run::start_temporary(ide, c, debug);
    } else {
        ide.runs.selected.clone_from(&c.name);
        ide.remember();
        run::start(ide, c, debug);
    }
}

// ---- stripes and tool windows -----------------------------------------------

fn stripe(ui: &mut Ui, ide: &mut Ide, windows: &[Box<dyn ToolWindow>], rect: Rect, left: bool) {
    let p = theme::p();
    let mut top = rect.top() + 7.0;
    let mut low = rect.bottom() - 7.0;
    // The bottom group hangs from the lower end, in its own order.
    let place = |w: &dyn ToolWindow, top: &mut f32, low: &mut f32| {
        let y = if w.side() == Side::Bottom {
            *low -= 36.0;
            *low + 2.0
        } else {
            *top += 36.0;
            *top - 36.0
        };
        Rect::from_min_size(pos2(rect.center().x - 16.0, y), vec2(32.0, 32.0))
    };
    let mine = |w: &dyn ToolWindow| {
        if left {
            w.side() != Side::Right
        } else {
            w.side() == Side::Right
        }
    };
    let list: Vec<_> = windows
        .iter()
        .filter(|w| mine(w.as_ref()) && w.available(ide))
        .collect();
    let (mut low_ones, high): (Vec<_>, Vec<_>) = list.into_iter().partition(|w| w.side() == Side::Bottom);
    // As in WebStorm: Git is the lowest of all.
    if let Some(i) = low_ones.iter().position(|w| w.id() == "log") {
        let git = low_ones.remove(i);
        low_ones.push(git);
    }
    let first_group = high
        .iter()
        .take_while(|w| matches!(w.id(), "project" | "commit"))
        .count();
    for (n, w) in high.into_iter().chain(low_ones.into_iter().rev()).enumerate() {
        // A line under Project and Commit, before the other windows.
        if left && n == first_group && first_group > 0 && w.side() != Side::Bottom {
            let y = top + 2.0;
            ui.painter().hline(
                rect.center().x - 11.0..=rect.center().x + 11.0,
                y,
                Stroke::new(1.0, p.edge),
            );
            top += 7.0;
        }
        let r = place(w.as_ref(), &mut top, &mut low);
        let on = [ide.layout.left, ide.layout.right, ide.layout.bottom].contains(&w.id());
        // The window with the focus is in the product's colour; one that is only open, grey.
        let focused = on && ide.active_window == w.id();
        let resp = ui.interact(r, ui.scope_id().with(w.id()), Sense::click());
        if focused {
            ui.painter().rect_filled(r, 7.0, p.accent);
        } else if on || resp.hovered() {
            ui.painter().rect_filled(r, 7.0, if on { p.pressed } else { p.hover });
        }
        let ink = if focused {
            p.on_accent
        } else if on || resp.hovered() {
            p.text
        } else {
            p.dim
        };
        icons::mono(ui.painter(), w.icon(), r.center(), 18.0, ink);
        if w.alert(ide) {
            ui.painter()
                .circle_filled(r.right_top() + vec2(-8.0, 8.0), 3.5, p.accent);
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, w.title()));
        let tip = format!("{}  {}", w.title(), ide.keys_of(&format!("window-{}", w.id())));
        if resp.on_hover_text(tip.trim_end()).clicked() {
            ide.toggle_window(w.id());
        }
    }
}

fn tool_window(ui: &mut Ui, ide: &mut Ide, windows: &mut [Box<dyn ToolWindow>], id: &str, rect: Rect) {
    let p = theme::p();
    let Some(w) = windows.iter_mut().find(|w| w.id() == id) else {
        return;
    };
    widgets::area(ui, ("window", id), rect, |ui| {
        ui.painter().rect_filled(rect, 0.0, p.panel);
        let head = Rect::from_min_size(rect.min, vec2(rect.width(), HEAD));
        let t = ui.painter().text(
            pos2(head.left() + 13.0, head.center().y),
            Align2::LEFT_CENTER,
            w.title(),
            theme::semibold(13.0),
            p.text,
        );
        let mut buttons = 0.0;
        widgets::area(
            ui,
            "buttons",
            Rect::from_min_max(pos2(t.right() + 8.0, head.top()), head.max - vec2(8.0, 0.0)),
            |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if widgets::icon_button(ui, "minus", "Hide  Shift+Escape", false).clicked() {
                        ide.toggle_window(w.id());
                    }
                    w.header(ui, ide);
                    buttons = ui.min_rect().width();
                });
            },
        );
        let tabs = Rect::from_min_max(
            pos2(t.right() + 10.0, head.top()),
            pos2(head.right() - buttons - 14.0, head.bottom()),
        );
        widgets::area(ui, "tabs", tabs, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                w.tabs(ui, ide);
            });
        });
        let body = Rect::from_min_max(head.left_bottom(), rect.max);
        widgets::area(ui, "body", body, |ui| w.ui(ui, ide));
        if ui.input(|i| i.pointer.any_pressed()) && ui.rect_contains_pointer(rect) {
            ide.active_window = w.id();
        }
    });
    if ide.layout.focus == id {
        ide.layout.focus = "";
    }
}

/// A tab in the head of a tool window. Returns if it was chosen, and closed.
pub fn window_tab(ui: &mut Ui, icon: &str, title: &str, on: bool, running: bool) -> (bool, bool) {
    let p = theme::p();
    let g = ui
        .painter()
        .layout_no_wrap(title.chars().take(34).collect(), theme::ui(13.0), p.text);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 60.0, HEAD), Sense::click());
    if on {
        ui.painter()
            .rect_filled(r, 0.0, p.editor.gamma_multiply(if p.dark { 0.35 } else { 0.9 }));
        ui.painter()
            .hline(r.x_range(), r.bottom() - 1.5, Stroke::new(3.0, p.accent));
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 0.0, p.hover);
    }
    icons::color(ui.painter(), icon, pos2(r.left() + 18.0, r.center().y), 14.0, p.dim);
    if running {
        ui.painter()
            .circle_filled(pos2(r.left() + 24.0, r.center().y + 5.0), 3.0, p.green);
    }
    ui.painter()
        .galley(pos2(r.left() + 31.0, r.center().y - g.size().y / 2.0), g, p.text);
    let close = Rect::from_center_size(pos2(r.right() - 15.0, r.center().y), vec2(18.0, 18.0));
    let c = ui.interact(close, resp.id.with("close"), Sense::click());
    if c.hovered() {
        ui.painter().rect_filled(close, 4.0, p.pressed);
    }
    if c.hovered() || resp.hovered() || on {
        icons::mono(ui.painter(), "close", close.center(), 12.0, p.dim);
    }
    (resp.clicked(), c.clicked() || resp.middle_clicked())
}

// ---- tabs and editors -------------------------------------------------------

fn editors(ui: &mut Ui, ide: &mut Ide, rect: Rect) {
    let p = theme::p();
    ui.painter().rect_filled(rect, 0.0, p.editor);
    if ide.tabs.is_empty() {
        nothing_open(ui, ide, rect);
        return;
    }
    ide.settle_views();
    let Some(split) = &ide.split else {
        pane(ui, ide, rect, 0);
        return;
    };
    // Two panes, with a line between them that moves.
    let (down, share) = (split.down, split.share);
    let whole = if down { rect.height() } else { rect.width() };
    let mut first = (whole * share).round_to_pixels(ui.pixels_per_point());
    let (a, line, b) = if down {
        let y = rect.top() + first;
        (
            Rect::from_min_max(rect.min, pos2(rect.right(), y - 0.5)),
            Rect::from_min_max(pos2(rect.left(), y - 0.5), pos2(rect.right(), y + 0.5)),
            Rect::from_min_max(pos2(rect.left(), y + 0.5), rect.max),
        )
    } else {
        let x = rect.left() + first;
        (
            Rect::from_min_max(rect.min, pos2(x - 0.5, rect.bottom())),
            Rect::from_min_max(pos2(x - 0.5, rect.top()), pos2(x + 0.5, rect.bottom())),
            Rect::from_min_max(pos2(x + 0.5, rect.top()), rect.max),
        )
    };
    widgets::area(ui, "pane 0", a, |ui| pane(ui, ide, a, 0));
    widgets::area(ui, "pane 1", b, |ui| pane(ui, ide, b, 1));
    ui.painter().rect_filled(line, 0.0, p.line);
    let most = (whole - 160.0).max(160.0);
    widgets::splitter(ui, "split", line, !down, true, &mut first, 160.0..=most);
    if let Some(s) = &mut ide.split {
        s.share = first / whole.max(1.0);
    }
}

/// One pane of the editor area: its tabs and the tab shown in it.
fn pane(ui: &mut Ui, ide: &mut Ide, rect: Rect, pane: u8) {
    let p = theme::p();
    let head = Rect::from_min_size(rect.min, vec2(rect.width(), if ide.zen { 0.0 } else { HEAD }));
    if !ide.zen {
        ui.painter().rect_filled(head, 0.0, p.editor);
        ui.painter().hline(
            head.x_range(),
            head.bottom() - 0.5,
            Stroke::new(1.0, if p.dark { p.panel } else { p.line }),
        );
        widgets::area(ui, "tabs", head, |ui| tabs(ui, ide, head, pane));
    }
    let mut body = Rect::from_min_max(head.left_bottom(), rect.max);
    if !ide.trusted {
        let bar = Rect::from_min_size(body.min, vec2(body.width(), 34.0));
        body.min.y = bar.bottom();
        ui.painter().rect_filled(bar, 0.0, theme::mix(p.panel, p.yellow, 0.16));
        widgets::area(ui, "safe mode", bar.shrink2(vec2(12.0, 5.0)), |ui| {
            ui.horizontal(|ui| {
                ui.label("Safe mode: nothing of this project is run, and there is no code help.");
                if widgets::link(ui, "Trust this project").clicked() {
                    ide.dialogs.push(Box::new(crate::dialogs::Trust));
                }
            });
        });
    }
    // The last tab may have been closed by its own button just now.
    if ide.tabs.is_empty() {
        nothing_open(ui, ide, rect);
        return;
    }
    if ide.split.is_none() {
        ide.active = ide.active.min(ide.tabs.len() - 1);
    }
    ide.settle_views();
    let Some(at) = ide.shown_in(pane) else { return };
    // A click in the pane without the focus gives it the focus.
    let focused = ide.focused_pane() == pane;
    if !focused && ui.rect_contains_pointer(body) && ui.input(|i| i.pointer.any_pressed()) {
        ide.active = at;
        ide.settle_views();
    }
    let focused = ide.focused_pane() == pane;
    let asked = ide.focus_editor;
    ide.focus_editor = asked && focused;
    show_tab(ui, ide, at, body);
    if !focused {
        ide.focus_editor = asked;
    }
}

/// Draws the tab at `at`. The view of a file shown in both panes that the editor
/// does not hold just now is put in it while it is drawn.
fn show_tab(ui: &mut Ui, ide: &mut Ide, at: usize, body: Rect) {
    let id = ide.tabs[at].id;
    let text = ide.text_of(at);
    let text_id = ide.tabs[text].id;
    // Where the view to draw is: the tab of a second view at `m`, if it is not in the editor.
    let wait = ide.tabs.iter().position(|t| match &t.content {
        Content::Mirror(m) if m.of == text_id => (t.id == id) != m.swapped,
        _ => false,
    });
    let wait_id = wait.map(|m| ide.tabs[m].id);
    let mut content = std::mem::replace(&mut ide.tabs[text].content, Content::Away);
    let mut mirror = wait.map(|m| std::mem::replace(&mut ide.tabs[m].content, Content::Away));
    let swap = |content: &mut Content, mirror: &mut Option<Content>| {
        if let (Content::Editor(e), Some(Content::Mirror(m))) = (content, mirror) {
            e.swap_view(&mut m.view);
        }
    };
    swap(&mut content, &mut mirror);
    widgets::area(ui, ("tab", id), body, |ui| match &mut content {
        Content::Editor(e) => {
            // The code in the colour scheme's colours, which may not be the theme's.
            let _code = theme::on(theme::Surface::Editor);
            theme::restyle(ui);
            if crate::svgview::is_svg(&e.path) {
                crate::svgview::show(ui, e, ide, body);
            } else {
                editor::show(ui, e, ide, body);
            }
            let now = (text_id, e.buffer.version());
            if ide.edit_seen.is_some_and(|(t, v)| t == text_id && v != now.1) {
                ide.last_edit = Some((e.path.clone(), e.carets.primary().head));
            }
            ide.edit_seen = Some(now);
        }
        Content::Diff(d) => {
            let _code = theme::on(theme::Surface::Editor);
            theme::restyle(ui);
            diff::show(ui, d, ide, body);
        }
        Content::Picture(p) => p.show(ui, body),
        Content::Message(m) => widgets::empty(ui, m, ""),
        Content::Mirror(_) | Content::Away => {}
    });
    swap(&mut content, &mut mirror);
    // The tabs may have moved while it was drawn: they are found by id.
    if let (Some(m), Some(i)) = (mirror, wait_id)
        && let Some(t) = ide.tabs.iter_mut().find(|t| t.id == i)
    {
        t.content = m;
    }
    if let Some(t) = ide.tabs.iter_mut().find(|t| t.id == text_id) {
        t.content = content;
    }
}

fn tabs(ui: &mut Ui, ide: &mut Ide, head: Rect, pane: u8) {
    let p = theme::p();
    let mut close = None;
    let mut choose = None;
    let mut swap = None;
    let mut pin = None;
    let mut split_do = None;
    let room = Rect::from_min_max(head.min, pos2(head.right() - 104.0, head.bottom()));
    widgets::area(ui, "row", room, |ui| {
        egui::ScrollArea::horizontal()
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    // Two files of the same name show their folder.
                    let titles: Vec<String> = ide
                        .tabs
                        .iter()
                        .map(|t| {
                            // A second view of the same file is not another file.
                            let twice = ide.tabs.iter().any(|o| o.title == t.title && o.path != t.path);
                            match t.path.as_deref().and_then(Path::parent).and_then(Path::file_name) {
                                Some(d) if twice => format!("{}/{}", d.to_string_lossy(), t.title),
                                _ => t.title.clone(),
                            }
                        })
                        .collect();
                    let shown = ide.shown_in(pane);
                    let focused = ide.split.is_none() || ide.focused_pane() == pane;
                    for (i, title) in titles.iter().enumerate() {
                        let t = &ide.tabs[i];
                        if t.pane != pane {
                            continue;
                        }
                        let on = Some(i) == shown;
                        let g = ui.painter().layout_no_wrap(title.clone(), theme::ui(13.5), p.text);
                        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 64.0, HEAD), Sense::click_and_drag());
                        if resp.hovered() && !on {
                            ui.painter().rect_filled(r, 0.0, p.hover);
                        }
                        if on {
                            // In the pane without the focus, the tab shown is marked in grey.
                            let ink = if focused { p.accent } else { p.dim };
                            ui.painter().hline(r.x_range(), r.bottom() - 1.5, Stroke::new(3.0, ink));
                        }
                        let c = pos2(r.left() + 20.0, r.center().y);
                        match &t.content {
                            Content::Diff(_) => icons::mono(ui.painter(), "diff", c, 16.0, p.dim),
                            _ => file_icon(ui.painter(), ide, t.path.as_deref(), c),
                        }
                        let color = if on { p.text } else { theme::mix(p.text, p.dim, 0.35) };
                        ui.painter().galley_with_override_text_color(
                            pos2(r.left() + 34.0, r.center().y - g.size().y / 2.0),
                            g,
                            color,
                        );
                        let x = Rect::from_center_size(pos2(r.right() - 17.0, r.center().y + 0.5), vec2(18.0, 18.0));
                        let c = ui.interact(x, resp.id.with("close"), Sense::click());
                        let dirty =
                            matches!(&ide.tabs[ide.text_of(i)].content, Content::Editor(e) if e.buffer.is_dirty());
                        if c.hovered() {
                            ui.painter().rect_filled(x, 4.0, p.pressed);
                        }
                        if t.pinned {
                            // A pinned tab shows its pin; clicking it unpins.
                            let ink = if dirty && !c.hovered() { p.text } else { p.dim };
                            icons::mono(ui.painter(), "pin", x.center(), 14.0, ink);
                        } else if dirty && !c.hovered() {
                            ui.painter().circle_filled(x.center(), 3.5, p.dim);
                        } else if on || resp.hovered() || c.hovered() {
                            icons::mono(ui.painter(), "close", x.center(), 12.0, p.dim);
                        }
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, title));
                        if on && ui.input(|i| i.time) > 0.0 && ide.focus_editor {
                            resp.scroll_to_me(None);
                        }
                        if resp.dragged()
                            && let Some(q) = resp.interact_pointer_pos()
                        {
                            // Tabs move only among their own kind, pinned or not, in their pane.
                            let near = |o: usize| ide.tabs[o].pane == pane;
                            let before = (0..i).rev().find(|&o| near(o));
                            let after = (i + 1..titles.len()).find(|&o| near(o));
                            let same = |o: usize| ide.tabs[o].pinned == t.pinned;
                            if q.x < r.left()
                                && let Some(o) = before.filter(|&o| same(o))
                            {
                                swap = Some((i, o));
                            } else if q.x > r.right()
                                && let Some(o) = after.filter(|&o| same(o))
                            {
                                swap = Some((i, o));
                            }
                        }
                        if c.clicked() && t.pinned {
                            pin = Some(i);
                        } else if c.clicked() || resp.middle_clicked() {
                            close = Some(vec![i]);
                        } else if resp.clicked() || resp.drag_started() {
                            choose = Some(i);
                        }
                        if let Some(path) = &t.path {
                            let c = resp.clone().on_hover_text(ide.env.short(path));
                            c.context_menu(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                let n = titles.len();
                                // Closing many keeps the pinned ones, and the tabs of the other pane.
                                let loose = |o: &usize| !ide.tabs[*o].pinned && ide.tabs[*o].pane == pane;
                                for (name, which) in [
                                    ("Close", vec![i]),
                                    ("Close Others", (0..n).filter(|o| *o != i).filter(loose).collect()),
                                    ("Close to the Right", (i + 1..n).filter(loose).collect()),
                                    ("Close All", (0..n).filter(loose).collect()),
                                ] {
                                    if widgets::menu_item(ui, "", name, "", !which.is_empty()).clicked() {
                                        close = Some(which);
                                        ui.close();
                                    }
                                }
                                widgets::menu_line(ui);
                                let name = if t.pinned { "Unpin Tab" } else { "Pin Tab" };
                                if widgets::menu_item(ui, "pin", name, "", true).clicked() {
                                    pin = Some(i);
                                    ui.close();
                                }
                                if widgets::menu_item(ui, "copy", "Copy Path", "", true).clicked() {
                                    ui.copy_text(path.to_string_lossy().into_owned());
                                    ui.close();
                                }
                                widgets::menu_line(ui);
                                for (id, name) in [
                                    ("split-right", "Split Right"),
                                    ("split-down", "Split Down"),
                                    ("move-to-other-pane", "Move to Opposite Group"),
                                    ("unsplit", "Unsplit"),
                                ] {
                                    let can = id != "unsplit" || ide.split.is_some();
                                    if widgets::menu_item(ui, "", name, "", can).clicked() {
                                        split_do = Some((i, id));
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                });
            });
    });
    if let Some((i, what)) = split_do {
        ide.active = i;
        ide.settle_views();
        match what {
            "split-right" => ide.split(false),
            "split-down" => ide.split(true),
            "move-to-other-pane" => ide.move_to_other_pane(),
            _ => ide.unsplit(),
        }
    } else if let Some(i) = pin {
        ide.toggle_pin(i);
    } else if let Some((a, b)) = swap {
        ide.tabs.swap(a, b);
        ide.active = b;
    } else if let Some(i) = choose {
        ide.active = i;
        ide.focus_editor = true;
    }
    if let Some(mut list) = close {
        list.sort_unstable();
        for i in list.into_iter().rev() {
            ide.close_tab(i);
        }
    }
}

/// What the servers found in the file, in the editor's top right corner, as in WebStorm.
/// A click opens the Problems window.
pub fn inspection(ui: &mut Ui, ide: &mut Ide, ed: &crate::editor::Editor, body: Rect) {
    let p = theme::p();
    let (errors, warnings) = ed.problem_count();
    let ready = code_ready(ide, &ed.path);
    let mut parts: Vec<(&str, Color32, String)> = Vec::new();
    if errors + warnings == 0 || ready == Some(false) {
        match ready {
            Some(true) => parts.push(("check", p.green, String::new())),
            Some(false) => parts.push(("clock", p.dim, String::new())),
            None => {}
        }
    }
    if warnings > 0 {
        parts.push(("warning", p.yellow, warnings.to_string()));
    }
    if errors > 0 {
        parts.push(("error", p.red, errors.to_string()));
    }
    let at = egui::Id::unique(("problem counts", &ed.path, ed.view));
    if parts.is_empty() {
        ui.data_mut(|d| d.remove::<Rect>(at));
        return;
    }
    // Left of the scroll bar, on the first line.
    let font = theme::ui(12.5);
    let end = body.right() - 22.0;
    let y = body.top() + 14.0;
    let width: f32 = parts
        .iter()
        .map(|(_, _, n)| {
            let w = if n.is_empty() {
                0.0
            } else {
                ui.painter().layout_no_wrap(n.clone(), font.clone(), p.dim).size().x + 4.0
            };
            w + 20.0
        })
        .sum();
    let r = Rect::from_min_max(pos2(end - width - 2.0, y - 10.0), pos2(end + 6.0, y + 10.0));
    let resp = ui.interact(r, ui.scope_id().with("inspection"), Sense::click());
    // The editor covers the letters under it (with the line's own ground) on its next
    // frame, before its scroll bar.
    if ui.data(|d| d.get_temp::<Rect>(at)) != Some(r) {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(at, r));
    if resp.hovered() {
        ui.painter().rect_filled(r, theme::R_ROW, p.hover);
    }
    let mut x = end;
    for (icon, color, n) in parts {
        if !n.is_empty() {
            x = ui
                .painter()
                .text(pos2(x, y), Align2::RIGHT_CENTER, n, font.clone(), p.dim)
                .left()
                - 4.0;
        }
        icons::color(ui.painter(), icon, pos2(x - 7.0, y), 14.0, color);
        x -= 20.0;
    }
    let tip = match ready {
        Some(false) => "Reading the project…".to_string(),
        _ if errors + warnings == 0 => "No problems found".into(),
        _ => format!("{errors} errors, {warnings} warnings  F2 goes to the next"),
    };
    if resp.on_hover_text(tip).clicked() {
        ide.toggle_window("problems");
    }
}

/// Is the code help of a file there? `None` if there is none for it.
fn code_ready(ide: &Ide, path: &Path) -> Option<bool> {
    ide.code.status(path).and_then(|s| match s.state {
        code::ServerState::Ready => Some(true),
        code::ServerState::Starting => Some(false),
        _ => None,
    })
}

pub fn file_icon(q: &Painter, ide: &Ide, path: Option<&Path>, at: egui::Pos2) {
    let p = theme::p();
    match path.and_then(|p| ide.registry.icon_of(p)) {
        Some(i) => icons::file(q, i.key, i.light, i.dark, Rect::from_center_size(at, vec2(16.0, 16.0))),
        None => icons::mono(q, "file", at, 16.0, p.dim),
    }
}

fn nothing_open(ui: &Ui, ide: &Ide, rect: Rect) {
    let p = theme::p();
    let c = rect.center();
    let mark = Rect::from_center_size(pos2(c.x, c.y - 120.0), vec2(72.0, 72.0));
    let mut q = ui.painter().clone();
    q.set_opacity(0.4);
    brand::mark(&q, mark, p.dark);
    let mut y = c.y - 40.0;
    for (name, keys) in [
        ("Search Everywhere", "Shift Shift".to_string()),
        ("Go to File", ide.keys_of("find-file")),
        ("Recent Files", ide.keys_of("recent")),
        ("Find in Files", ide.keys_of("find-in-files")),
        ("Terminal", ide.keys_of("window-terminal")),
    ] {
        ui.painter()
            .text(pos2(c.x - 8.0, y), Align2::RIGHT_CENTER, name, theme::ui(14.0), p.dim);
        ui.painter()
            .text(pos2(c.x + 8.0, y), Align2::LEFT_CENTER, keys, theme::ui(14.0), p.link);
        y += 28.0;
    }
}

fn files_dropped(ui: &Ui, ide: &mut Ide) {
    let dropped = ui.input(|i| i.raw.dropped_files.clone());
    for f in dropped.into_iter().map(|f| f.path().to_path_buf()) {
        if f.is_dir() {
            ide.open_project(&f);
        } else {
            ide.open(&f);
        }
    }
}

// ---- status bar -------------------------------------------------------------

fn status_bar(ui: &mut Ui, ide: &mut Ide, bar: Rect) {
    let p = theme::p();
    let font = theme::ui(12.0);
    let y = bar.center().y;
    // From the right: each piece takes its place.
    let mut x = bar.right() - 12.0;
    let mut piece = |ui: &mut Ui, id: &str, icon: Option<(&str, Color32)>, text: &str, tip: &str| -> Response {
        let g = ui.painter().layout_no_wrap(text.into(), font.clone(), p.dim);
        let w = g.size().x + if icon.is_some() { 18.0 } else { 0.0 };
        let r = Rect::from_min_max(pos2(x - w, bar.top()), pos2(x, bar.bottom()));
        x -= w + 17.0;
        let resp = ui.interact(r.expand2(vec2(6.0, 0.0)), ui.scope_id().with(id), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r.expand2(vec2(6.0, -2.0)), 4.0, p.hover);
        }
        let mut at = r.left();
        if let Some((i, c)) = icon {
            icons::color(ui.painter(), i, pos2(at + 7.0, y), 14.0, c);
            at += 18.0;
        }
        ui.painter().galley(pos2(at, y - g.size().y / 2.0), g, p.dim);
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, if text.is_empty() { tip } else { text })
        });
        if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
    };
    // Notifications have their place on the right stripe, as in the IDEs people know.
    let path = ide.active_path();
    if let Some(s) = path.as_ref().and_then(|p| ide.code.status(p)) {
        let (icon, c, tip) = match &s.state {
            code::ServerState::Ready => (
                "check",
                p.green,
                "Code help is ready. Click to start it again.".to_string(),
            ),
            code::ServerState::Starting => ("clock", p.dim, "Reading the project…".into()),
            code::ServerState::Missing => ("warning", p.yellow, "Not installed".into()),
            code::ServerState::Stopped(why) => ("warning", p.yellow, format!("{why}\nClick to start it again.")),
        };
        let name = s.name;
        if piece(ui, "server", Some((icon, c)), name, &tip).clicked() {
            ide.code.restart();
        }
    }
    if let Some(e) = ide.editor() {
        let indent = if e.rules.indent == "\t" {
            "Tab".to_string()
        } else {
            format!("{} spaces", e.rules.indent.len())
        };
        let ending = if e.buffer.crlf() { "CRLF" } else { "LF" };
        let encoding = if e.buffer.bom() { "UTF-8 BOM" } else { "UTF-8" };
        let head = e.carets.primary();
        let (l, c) = e.buffer.line_col(head.head);
        let mut place = format!("{}:{}", l + 1, c + 1);
        if e.carets.count() > 1 {
            place = format!("{} carets", e.carets.count());
        } else if head.has_selection() {
            place = format!("{place} ({} chars)", head.range().len());
        }
        let r = piece(ui, "indent", None, &indent, "Indentation");
        Popup::menu(&r).frame(widgets::popup_frame()).show(|ui| {
            for (name, value) in [("2 spaces", "  "), ("4 spaces", "    "), ("Tab", "\t")] {
                if widgets::menu_item(ui, if name == indent { "check" } else { "" }, name, "", true).clicked() {
                    if let Some(e) = ide.editor_mut() {
                        e.rules.indent = value.into();
                        e.indent_decided = Some(value.into());
                    }
                    ui.close();
                }
            }
        });
        piece(ui, "encoding", None, encoding, "Files are read and written as UTF-8");
        let r = piece(ui, "ending", None, ending, "Line endings");
        Popup::menu(&r).frame(widgets::popup_frame()).show(|ui| {
            for (name, crlf) in [("LF", false), ("CRLF", true)] {
                if widgets::menu_item(ui, if name == ending { "check" } else { "" }, name, "", true).clicked() {
                    if let Some(e) = ide.editor_mut() {
                        e.buffer.set_crlf(crlf);
                    }
                    ui.close();
                }
            }
        });
        if piece(ui, "place", None, &place, "Go to line").clicked() {
            ide.run_action("go-to-line");
        }
    }
    let end = x;
    let Some(project) = &ide.project else { return };
    // As in WebStorm's new interface: the path of the file, then the code around the caret.
    let mut parts: Vec<(String, Option<usize>)> = vec![(project.name.clone(), None)];
    if let Some(f) = &path {
        parts.extend(
            project
                .relative(f)
                .iter()
                .map(|s| (s.to_string_lossy().into_owned(), None)),
        );
    }
    if let Some(e) = ide.editor() {
        let head = e.carets.primary().head;
        parts.extend(
            e.outline
                .iter()
                .filter(|i| i.range.contains(&head) || i.range.end == head)
                .map(|i| {
                    let call = matches!(
                        i.kind,
                        daedalus_platform::syntax::ItemKind::Function | daedalus_platform::syntax::ItemKind::Method
                    );
                    let name: String = i.name.chars().take(48).collect();
                    let name = if call && !name.contains('(') {
                        format!("{name}()")
                    } else {
                        name
                    };
                    (name, Some(i.at))
                }),
        );
    }
    let mut at = bar.left() + 11.0;
    let mut go = None;
    for (i, (s, place)) in parts.iter().enumerate() {
        if i > 0 {
            icons::mono(ui.painter(), "chevron-right", pos2(at + 6.0, y), 11.0, p.faint);
            at += 13.0;
        }
        if at > end - 60.0 {
            break;
        }
        let r = widgets::text(
            ui.painter(),
            pos2(at, y),
            Align2::LEFT_CENTER,
            s,
            font.clone(),
            p.dim,
            end - at,
        );
        if let Some(to) = place {
            let resp = ui.interact(r.expand(3.0), ui.scope_id().with(("crumb", i)), Sense::click());
            if resp.hovered() {
                ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, p.dim));
            }
            if resp.on_hover_text("Go there").clicked() {
                go = Some(*to);
            }
        }
        at = r.right() + 1.0;
    }
    if let Some(to) = go {
        ide.push_place();
        if let Some(e) = ide.editor_mut() {
            e.go_to(to);
        }
        ide.focus_editor = true;
    }
}

// ---- messages over the window -----------------------------------------------

pub fn tone(t: Tone) -> (&'static str, Color32) {
    let p = theme::p();
    match t {
        Tone::Info => ("info", p.blue),
        Tone::Good => ("success", p.green),
        Tone::Warning => ("warning", p.yellow),
        Tone::Error => ("error", p.red),
    }
}

pub fn balloons(ui: &mut Ui, ide: &mut Ide, screen: Rect) {
    let p = theme::p();
    let mut bottom = screen.bottom() - STATUS - 12.0;
    let now: Vec<usize> = (0..ide.notes.len())
        .rev()
        .filter(|i| ide.notes[*i].balloon)
        .take(4)
        .collect();
    for i in now {
        let n = ide.notes[i].clone();
        let life = Duration::from_secs(if n.actions.is_empty() && n.tone != Tone::Error {
            6
        } else {
            15
        });
        let right = screen.right() - STRIPE - 12.0;
        let id = egui::Id::unique(("balloon", n.since));
        let mut done = false;
        let shown = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(pos2(right, bottom))
            .show(ui.ctx(), |ui| {
                widgets::popup_frame()
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(330.0);
                        ui.horizontal_top(|ui| {
                            let (icon, color) = tone(n.tone);
                            let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                            icons::color(ui.painter(), icon, r.center(), 16.0, color);
                            ui.vertical(|ui| {
                                ui.set_width(268.0);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.add(
                                    egui::Label::new(egui::RichText::new(&n.title).font(theme::semibold(13.0))).wrap(),
                                );
                                if !n.text.is_empty() {
                                    let short: String = n
                                        .text
                                        .lines()
                                        .take(4)
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                        .chars()
                                        .take(260)
                                        .collect();
                                    ui.add(egui::Label::new(egui::RichText::new(short).color(p.dim)).wrap());
                                }
                                if !n.actions.is_empty() {
                                    ui.horizontal(|ui| {
                                        for (name, act) in &n.actions {
                                            if widgets::link(ui, name).clicked() {
                                                act(ide);
                                                done = true;
                                            }
                                        }
                                    });
                                }
                            });
                            let r = Rect::from_min_size(
                                pos2(ui.max_rect().right() - 18.0, ui.min_rect().top()),
                                vec2(18.0, 18.0),
                            );
                            let c = ui
                                .interact(r, id.with("close"), Sense::click())
                                .on_hover_cursor(CursorIcon::Default);
                            icons::mono(
                                ui.painter(),
                                "close",
                                r.center(),
                                12.0,
                                if c.hovered() { p.text } else { p.faint },
                            );
                            done |= c.clicked();
                        });
                    });
            });
        bottom = shown.response.rect.top() - 8.0;
        let over = ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|q| shown.response.rect.contains(q));
        // Counted from when it is first seen: a note of the start is not gone before the window shows.
        let seen: Instant = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id.with("seen"), Instant::now));
        if done || (seen.elapsed() > life && !over) {
            if let Some(m) = ide.notes.iter_mut().find(|m| m.since == n.since) {
                m.balloon = false;
            }
        } else {
            ui.request_repaint_after(Duration::from_secs(1));
        }
    }
}
