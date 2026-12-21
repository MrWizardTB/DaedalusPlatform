//! The first screen: recent projects, and how to begin.

use egui::{Align2, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};

use crate::ide::Ide;
use crate::{icons, shell, theme, widgets};

pub fn show(ui: &mut Ui, ide: &mut Ide, screen: Rect) {
    let p = theme::p();
    ui.painter().rect_filled(screen, 0.0, p.editor);
    let side = Rect::from_min_max(screen.min, pos2(screen.left() + 250.0, screen.bottom()));
    ui.painter().rect_filled(side, 0.0, p.panel);
    ui.painter()
        .vline(side.right(), side.y_range(), Stroke::new(1.0, p.line));
    let tile = Rect::from_min_size(side.min + vec2(22.0, 22.0), vec2(40.0, 40.0));
    icons::draw(ui.painter(), "tile", ide.tile, tile, None);
    let t = tile.right_center() + vec2(12.0, 0.0);
    ui.painter().text(
        t - vec2(0.0, 9.0),
        Align2::LEFT_CENTER,
        ide.name,
        theme::semibold(15.0),
        p.text,
    );
    ui.painter().text(
        t + vec2(0.0, 10.0),
        Align2::LEFT_CENTER,
        ide.version,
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
            for (icon, name, id) in [
                ("folder", "Projects", ""),
                ("settings", "Settings", "settings"),
                ("keyboard", "Shortcuts", "shortcuts"),
            ] {
                let (r, resp) = widgets::row(ui, 32.0, id.is_empty(), name);
                icons::mono(ui.painter(), icon, pos2(r.left() + 24.0, r.center().y), 16.0, p.text);
                ui.painter().text(
                    pos2(r.left() + 42.0, r.center().y),
                    Align2::LEFT_CENTER,
                    name,
                    theme::ui(13.0),
                    p.text,
                );
                if resp.clicked() && !id.is_empty() {
                    ide.run_action(id);
                }
            }
        },
    );
    let main = Rect::from_min_max(pos2(side.right(), screen.top()), screen.max).shrink2(vec2(40.0, 34.0));
    widgets::area(ui, "projects", main, |ui| {
        let empty = ide.memory.recent.is_empty();
        if empty {
            first(ui, ide, main);
            return;
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Projects").font(theme::semibold(20.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(ui, "New Project", widgets::Look::Main).clicked() {
                    ide.run_action("new-project");
                }
                if widgets::button(ui, "Open", widgets::Look::Plain).clicked() {
                    ide.run_action("open");
                }
            });
        });
        ui.add_space(16.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for path in ide.memory.recent.clone() {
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
    let tile = Rect::from_center_size(pos2(c.x, c.y - 130.0), vec2(96.0, 96.0));
    icons::draw(ui.painter(), "tile", ide.tile, tile, None);
    ui.painter().text(
        pos2(c.x, c.y - 48.0),
        Align2::CENTER_CENTER,
        format!("Welcome to {}", ide.name),
        theme::semibold(24.0),
        p.text,
    );
    ui.painter().text(
        pos2(c.x, c.y - 18.0),
        Align2::CENTER_CENTER,
        ide.about,
        theme::ui(14.0),
        p.dim,
    );
    let row = Rect::from_center_size(pos2(c.x, c.y + 34.0), vec2(240.0, 30.0));
    widgets::area(ui, "first", row, |ui| {
        ui.horizontal(|ui| {
            if widgets::button(ui, "New Project", widgets::Look::Main).clicked() {
                ide.run_action("new-project");
            }
            if widgets::button(ui, "Open Folder", widgets::Look::Plain).clicked() {
                ide.run_action("open");
            }
        });
    });
}
