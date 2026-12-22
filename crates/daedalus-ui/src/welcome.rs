//! The first screen: recent projects, and how to begin.

use egui::{Align2, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};

use crate::ide::Ide;
use crate::{icons, shell, theme, widgets};

pub fn show(ui: &mut Ui, ide: &mut Ide, screen: Rect) {
    let p = theme::p();
    ui.painter().rect_filled(screen, 0.0, p.editor);
    // As in WebStorm: one ground, and a line between the list of places and the page.
    let side = Rect::from_min_max(screen.min, pos2(screen.left() + 250.0, screen.bottom()));
    ui.painter()
        .vline(side.right(), side.y_range(), Stroke::new(1.0, p.line));
    let tile = Rect::from_min_size(side.min + vec2(22.0, 22.0), vec2(40.0, 40.0));
    icons::draw(ui.painter(), "tile", ide.tile, tile, None);
    let t = tile.right_center() + vec2(12.0, 0.0);
    crate::brand::wordmark(ui.painter(), t - vec2(0.0, 19.0), 20.0, p.text);
    ui.painter().text(
        t + vec2(0.0, 10.0),
        Align2::LEFT_CENTER,
        format!("{} {}", ide.name.trim_start_matches("Daedalus "), ide.version),
        theme::ui(12.0),
        p.dim,
    );
    widgets::area(
        ui,
        "side",
        Rect::from_min_max(
            pos2(side.left() + 8.0, tile.bottom() + 24.0),
            side.max - vec2(8.0, 14.0),
        ),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            // Projects and Plugins are pages here; Shortcuts opens its window.
            let now: &str = ui.data_mut(|d| d.get_temp(page_id()).unwrap_or(""));
            for (name, id) in [("Projects", ""), ("Plugins", "plugins"), ("Shortcuts", "shortcuts")] {
                let page = id.is_empty() || id == "plugins";
                let (r, resp) = widgets::row(ui, 32.0, page && id == now, name);
                ui.painter().text(
                    pos2(r.left() + 16.0, r.center().y),
                    Align2::LEFT_CENTER,
                    name,
                    theme::ui(13.0),
                    p.text,
                );
                if resp.clicked() && page {
                    ui.data_mut(|d| d.insert_temp(page_id(), id));
                } else if resp.clicked() {
                    ide.run_action(id);
                }
            }
        },
    );
    // Settings, as a gear at the foot of the list.
    let gear = Rect::from_min_size(pos2(side.left() + 12.0, side.bottom() - 42.0), vec2(30.0, 30.0));
    widgets::area(ui, "gear", gear, |ui| {
        if widgets::icon_button_sized(ui, "settings", "Settings  Ctrl+Alt+S", false, 30.0, None).clicked() {
            ide.run_action("settings");
        }
    });
    let main = Rect::from_min_max(pos2(side.right(), screen.top()), screen.max).shrink2(vec2(40.0, 34.0));
    if ui.data_mut(|d| d.get_temp::<&str>(page_id())) == Some("plugins") {
        widgets::area(ui, "plugins", main, |ui| {
            ui.label(egui::RichText::new("Plugins").font(theme::semibold(20.0)).color(p.text));
            ui.add_space(10.0);
            crate::plugins::page(ui, ide, main.height() - 90.0);
            ui.label(
                egui::RichText::new("Plugins come with the IDE. There is no marketplace yet.")
                    .color(p.faint)
                    .font(theme::ui(12.0)),
            );
        });
        return;
    }
    widgets::area(ui, "projects", main, |ui| {
        let empty = ide.memory.recent.is_empty();
        if empty {
            first(ui, ide, main);
            return;
        }
        // As in WebStorm: a field that narrows the list, then the buttons.
        let id = egui::Id::unique("welcome project search");
        let mut words: String = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
        ui.horizontal(|ui| {
            widgets::field(ui, id.with("field"), &mut words, "Search projects", 260.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(ui, "New Project", widgets::Look::Main).clicked() {
                    ide.run_action("new-project");
                }
                if widgets::button(ui, "Open", widgets::Look::Plain).clicked() {
                    ide.run_action("open");
                }
                if widgets::button(ui, "Clone Repository", widgets::Look::Plain).clicked() {
                    ide.run_action("clone");
                }
            });
        });
        ui.data_mut(|d| d.insert_temp(id, words.clone()));
        ui.add_space(16.0);
        let wanted = words.trim().to_lowercase();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let list: Vec<_> = ide
                .memory
                .recent
                .iter()
                .filter(|p| wanted.is_empty() || p.to_string_lossy().to_lowercase().contains(&wanted))
                .cloned()
                .collect();
            if list.is_empty() {
                widgets::empty(ui, "No project fits", "Search looks in the names and folders.");
            }
            for path in list {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let there = path.is_dir();
                let (r, resp) = widgets::row(ui, 52.0, false, &name);
                shell::badge(
                    ui.painter(),
                    Rect::from_min_size(pos2(r.left() + 18.0, r.center().y - 15.0), vec2(30.0, 30.0)),
                    &name,
                );
                let x = r.left() + 62.0;
                let c = if there { p.text } else { p.faint };
                ui.painter().text(
                    pos2(x, r.center().y - 9.0),
                    Align2::LEFT_CENTER,
                    &name,
                    theme::medium(14.0),
                    c,
                );
                let note = if there {
                    ide.env.short(&path)
                } else {
                    format!("{} – not found", ide.env.short(&path))
                };
                widgets::text(
                    ui.painter(),
                    pos2(x, r.center().y + 10.0),
                    Align2::LEFT_CENTER,
                    &note,
                    theme::ui(12.0),
                    p.dim,
                    r.width() - 120.0,
                );
                let close = Rect::from_center_size(pos2(r.right() - 26.0, r.center().y), vec2(26.0, 26.0));
                let forget = ui.interact(close, resp.id.with("forget"), Sense::click());
                if resp.hovered() || forget.hovered() {
                    if forget.hovered() {
                        ui.painter().rect_filled(close, 6.0, p.pressed);
                    }
                    icons::mono(ui.painter(), "close", close.center(), 14.0, p.dim);
                }
                if forget.on_hover_text("Remove from this list").clicked() {
                    ide.memory.recent.retain(|q| *q != path);
                    ide.remember();
                } else if resp.clicked() {
                    ide.open_project(&path);
                }
            }
        });
    });
}

fn first(ui: &mut Ui, ide: &mut Ide, main: Rect) {
    let p = theme::p();
    let c = main.center();
    ui.painter().text(
        pos2(c.x, c.y - 110.0),
        Align2::CENTER_CENTER,
        format!("Welcome to {}", ide.name),
        theme::semibold(24.0),
        p.text,
    );
    for (n, line) in [
        ide.about,
        "Create a new project, open a folder you already have, or clone a repository.",
    ]
    .into_iter()
    .enumerate()
    {
        ui.painter().text(
            pos2(c.x, c.y - 66.0 + n as f32 * 24.0),
            Align2::CENTER_CENTER,
            line,
            theme::ui(14.0),
            p.dim,
        );
    }
    // Square tiles with the action under them, as in WebStorm.
    let tiles = [
        ("add", "New Project", "new-project"),
        ("folder", "Open", "open"),
        ("branch", "Clone Repository", "clone"),
    ];
    let step = 120.0;
    let left = c.x - step * (tiles.len() as f32 - 1.0) / 2.0;
    for (n, (icon, name, action)) in tiles.into_iter().enumerate() {
        let x = left + n as f32 * step;
        let square = Rect::from_center_size(pos2(x, c.y + 30.0), vec2(54.0, 54.0));
        let whole = Rect::from_min_max(square.min - vec2(26.0, 0.0), square.max + vec2(26.0, 34.0));
        let resp = ui.interact(whole, ui.scope_id().with(("tile", action)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        ui.painter()
            .rect_filled(square, theme::R_CARD, if resp.hovered() { p.pressed } else { p.panel });
        icons::mono(ui.painter(), icon, square.center(), 20.0, p.accent);
        widgets::focus_ring(ui, &resp, square.expand(2.0), theme::R_CARD + 2.0);
        ui.painter().text(
            pos2(x, square.bottom() + 18.0),
            Align2::CENTER_CENTER,
            name,
            theme::ui(14.0),
            p.text,
        );
        if resp.clicked() {
            ide.run_action(action);
        }
    }
}

/// Which page of the Welcome window is shown.
fn page_id() -> egui::Id {
    egui::Id::unique("welcome page")
}
