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
            // The field takes what the buttons leave, at most 260 points.
            let labels = ["New Project", "Open", "Clone Repository"];
            let buttons: f32 = labels
                .iter()
                .map(|l| {
                    let w = ui
                        .painter()
                        .layout_no_wrap((*l).into(), theme::ui(13.0), p.text)
                        .size()
                        .x;
                    (w + 28.0).max(72.0) + ui.spacing().item_spacing.x
                })
                .sum();
            let width = (ui.available_width() - buttons - 16.0).clamp(120.0, 260.0);
            let hint = if width < 170.0 { "Search" } else { "Search projects" };
            widgets::field(ui, id.with("field"), &mut words, hint, width);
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
                shell::project_badge(
                    ui.painter(),
                    Rect::from_min_size(pos2(r.left() + 18.0, r.center().y - 15.0), vec2(30.0, 30.0)),
                    &path,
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
                // As in WebStorm: a menu behind the dots, and the same on a right click.
                let dots = Rect::from_center_size(pos2(r.right() - 26.0, r.center().y), vec2(26.0, 26.0));
                let more = ui.interact(dots, resp.id.with("more"), Sense::click());
                let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&more));
                if resp.hovered() || more.hovered() || open {
                    if more.hovered() || open {
                        ui.painter().rect_filled(dots, 6.0, p.pressed);
                    }
                    icons::mono(ui.painter(), "more", dots.center(), 16.0, p.dim);
                }
                let more = more.on_hover_text("More");
                widgets::menu_of(&more, |ui| project_menu(ui, ide, &path, there));
                resp.context_menu(|ui| project_menu(ui, ide, &path, there));
                if resp.clicked() && !more.clicked() {
                    ide.open_project(&path);
                }
            }
        });
    });
}

/// What can be done with a project of the list.
fn project_menu(ui: &mut Ui, ide: &mut Ide, path: &std::path::Path, there: bool) {
    let has_logo = shell::logo_path(path).is_file();
    if widgets::menu_item(ui, "image", "Change Project Logo…", "", there).clicked() {
        let folder = path.to_path_buf();
        let chooser = crate::dialogs::Folder::file("Choose a Project Logo", "Use", path, ".svg", move |ide, file| {
            set_logo(ide, &folder, std::path::Path::new(file));
        });
        ide.dialogs.push(Box::new(chooser));
        ui.close();
    }
    if has_logo && widgets::menu_item(ui, "delete", "Remove Project Logo", "", true).clicked() {
        if let Err(e) = std::fs::remove_file(shell::logo_path(path)) {
            ide.note(crate::ide::Tone::Error, "The logo was not removed", &e.to_string());
        }
        ui.close();
    }
    ui.separator();
    if widgets::menu_item(ui, "folder-open", "Show in Files", "", there).clicked() {
        if let Err(e) = daedalus_platform::process::open_with_system(path) {
            ide.note(crate::ide::Tone::Error, "The folder was not opened", &e);
        }
        ui.close();
    }
    if widgets::menu_item(ui, "copy", "Copy Path", "", true).clicked() {
        ui.copy_text(path.to_string_lossy().into_owned());
        ui.close();
    }
    ui.separator();
    if widgets::menu_item(ui, "close", "Remove from Recent Projects", "", true).clicked() {
        ide.memory.forget(path);
        ide.remember();
        ui.close();
    }
}

/// Copies an SVG file into the project as its logo, once it is sure it can be drawn.
pub fn set_logo(ide: &mut Ide, project: &std::path::Path, file: &std::path::Path) {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let checked = std::fs::read_to_string(file)
        .map_err(|e| e.to_string())
        .and_then(|text| crate::svgview::draw(&text, [64, 64]).map(|_| text));
    let to = shell::logo_path(project);
    let written = checked.and_then(|text| {
        let dir = to.parent().unwrap_or(project);
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        daedalus_platform::project::write_file(&to, &text)
    });
    match written {
        Ok(()) => {
            let project_name = project.file_name().unwrap_or_default().to_string_lossy();
            let inside = format!("{}/icon.svg", daedalus_platform::project::SETTINGS_DIR);
            ide.note(
                crate::ide::Tone::Info,
                "The project has a logo",
                &format!("{name} is the logo of {project_name}, kept in the project as {inside}."),
            );
        }
        Err(e) => ide.note(
            crate::ide::Tone::Error,
            "The logo was not used",
            &format!("{name}: {e}"),
        ),
    }
}

fn first(ui: &mut Ui, ide: &mut Ide, main: Rect) {
    let p = theme::p();
    let c = main.center() - vec2(0.0, 40.0);
    // The brand, as the splash shows it: the tile, the drawn name, the product under it.
    let tile = Rect::from_center_size(pos2(c.x, c.y - 168.0), vec2(56.0, 56.0));
    icons::draw(ui.painter(), "tile", ide.tile, tile, None);
    let mark_h = 22.0;
    let w = crate::brand::wordmark_width(mark_h);
    crate::brand::wordmark(ui.painter(), pos2(c.x - w / 2.0, tile.bottom() + 20.0), mark_h, p.text);
    let product = crate::brand::product_name(ui.painter(), ide.name, 32.0, p.text);
    let at = pos2(c.x - product.size().x / 2.0, tile.bottom() + 20.0 + mark_h + 6.0);
    ui.painter().galley(at, product, p.text);
    for (n, line) in [
        ide.about,
        "Create a new project, open a folder you already have, or clone a repository.",
    ]
    .into_iter()
    .enumerate()
    {
        ui.painter().text(
            pos2(c.x, c.y + 4.0 + n as f32 * 24.0),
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
        let square = Rect::from_center_size(pos2(x, c.y + 100.0), vec2(54.0, 54.0));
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
