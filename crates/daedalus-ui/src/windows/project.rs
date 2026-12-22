//! The files of the project as a tree.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use daedalus_platform::git::Kind;
use daedalus_platform::project::{self, Entry};
use egui::{Align2, Event, Id, Key, Rect, ScrollArea, Sense, Ui, pos2, vec2};

use crate::dialogs::{self, Ask, Confirm};
use crate::ext::{Side, ToolWindow};
use crate::ide::{Ide, Tone};
use crate::shell::file_icon;
use crate::widgets::{icon_button, menu_item, menu_line, text};
use crate::{icons, theme};

const ROW: f32 = 25.0;

#[derive(Default)]
pub struct Tree {
    /// Folders that were read, until something changed.
    read: HashMap<PathBuf, Vec<Entry>>,
    version: u64,
    selected: Option<PathBuf>,
    /// Copied with Ctrl+C.
    copied: Option<PathBuf>,
    scroll_to: bool,
    states: HashMap<PathBuf, Kind>,
}

struct Row {
    path: PathBuf,
    name: String,
    dir: bool,
    depth: usize,
}

impl Tree {
    fn rows(&mut self, dir: &Path, depth: usize, ide: &Ide, out: &mut Vec<Row>) {
        if !self.read.contains_key(dir) {
            self.read.insert(dir.to_path_buf(), project::list(dir));
        }
        let list = self.read.get(dir).cloned().unwrap_or_default();
        for e in list {
            if e.name == ".git" {
                continue;
            }
            let open = e.dir && ide.expanded.contains(&e.path);
            out.push(Row {
                path: e.path.clone(),
                name: e.name,
                dir: e.dir,
                depth,
            });
            if open {
                self.rows(&e.path, depth + 1, ide, out);
            }
        }
    }

    fn menu(&mut self, ui: &mut Ui, ide: &mut Ide, path: &Path, dir: bool, root: bool) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let folder = if dir {
            path.to_path_buf()
        } else {
            path.parent().unwrap_or(path).to_path_buf()
        };
        if menu_item(ui, "file", "New File…", &ide.keys_of("new-file"), true).clicked() {
            dialogs::new_file(ide, Some(folder.clone()), false);
            ui.close();
        }
        if menu_item(ui, "folder", "New Folder…", "", true).clicked() {
            dialogs::new_file(ide, Some(folder.clone()), true);
            ui.close();
        }
        menu_line(ui);
        if menu_item(ui, "copy", "Copy", "Ctrl+C", !root).clicked() {
            self.copied = Some(path.into());
            ui.close();
        }
        if menu_item(ui, "", "Paste", "Ctrl+V", self.copied.is_some()).clicked() {
            self.paste(ide, &folder);
            ui.close();
        }
        if menu_item(ui, "", "Copy Path", "", true).clicked() {
            ui.copy_text(path.to_string_lossy().into_owned());
            ui.close();
        }
        if let Some(p) = &ide.project
            && !root
            && menu_item(ui, "", "Copy Path in the Project", "", true).clicked()
        {
            ui.copy_text(p.relative(path).to_string_lossy().into_owned());
            ui.close();
        }
        menu_line(ui);
        if menu_item(ui, "rename", "Rename…", &ide.keys_of("rename"), !root).clicked() {
            rename(ide, path);
            ui.close();
        }
        if menu_item(ui, "delete", "Delete…", "Delete", !root).clicked() {
            delete(ide, path);
            ui.close();
        }
        menu_line(ui);
        if !dir
            && let Some(run) = ide.runs.for_file(path, ide)
            && menu_item(ui, "play", &format!("Run '{}'", run.name), "", ide.trusted).clicked()
        {
            crate::run::start_temporary(ide, run, false);
            ui.close();
        }
        if menu_item(ui, "terminal", "Open in Terminal", "", ide.trusted).clicked() {
            crate::run::new_shell(ide, Some(folder));
            ide.show_window("terminal");
            ui.close();
        }
        if menu_item(ui, "refresh", "Reload from Disk", "", true).clicked() {
            ide.files_changed();
            ui.close();
        }
    }

    fn paste(&self, ide: &mut Ide, to: &Path) {
        let Some(from) = &self.copied else { return };
        if to.starts_with(from) && from.is_dir() {
            ide.note(Tone::Warning, "A folder cannot go into itself", "");
            return;
        }
        let name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (stem, end) = match name.rfind('.').filter(|i| *i > 0 && from.is_file()) {
            Some(i) => (name[..i].to_string(), name[i..].to_string()),
            None => (name.clone(), String::new()),
        };
        let mut target = to.join(&name);
        let mut n = 1;
        while target.exists() {
            target = to.join(if n == 1 {
                format!("{stem} copy{end}")
            } else {
                format!("{stem} copy {n}{end}")
            });
            n += 1;
        }
        match project::copy(from, &target) {
            Ok(()) => ide.reveal = Some(target),
            Err(e) => ide.note(Tone::Error, "It was not copied", &e.to_string()),
        }
        ide.files_changed();
    }

    fn keys(&mut self, ui: &Ui, ide: &mut Ide, rows: &[Row]) {
        let at = rows.iter().position(|r| Some(&r.path) == self.selected.as_ref());
        let events = ui.input(|i| i.events.clone());
        for e in events {
            let row = at.map(|i| &rows[i]);
            match e {
                Event::Copy => self.copied = row.filter(|r| r.depth > 0).map(|r| r.path.clone()),
                Event::Paste(_) => {
                    if let Some(r) = row {
                        let to = if r.dir {
                            r.path.clone()
                        } else {
                            r.path.parent().unwrap_or(&r.path).to_path_buf()
                        };
                        self.paste(ide, &to);
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.any() || key == Key::F6 => {
                    let mut go = |i: usize| {
                        self.selected = rows.get(i).map(|r| r.path.clone());
                        self.scroll_to = true;
                    };
                    let i = at.unwrap_or(0);
                    match key {
                        Key::ArrowDown => go((i + 1).min(rows.len() - 1)),
                        Key::ArrowUp => go(i.saturating_sub(1)),
                        Key::Home => go(0),
                        Key::End => go(rows.len() - 1),
                        Key::ArrowRight => {
                            if let Some(r) = row.filter(|r| r.dir) {
                                if ide.expanded.contains(&r.path) {
                                    go(i + 1)
                                } else {
                                    ide.expanded.push(r.path.clone())
                                }
                            }
                        }
                        Key::ArrowLeft => {
                            if let Some(r) = row {
                                if ide.expanded.contains(&r.path) {
                                    ide.expanded.retain(|p| *p != r.path);
                                } else if let Some(up) = rows[..i].iter().rposition(|o| o.depth < r.depth) {
                                    go(up);
                                }
                            }
                        }
                        Key::Enter => {
                            if let Some(r) = row {
                                if r.dir { toggle(ide, &r.path) } else { ide.open(&r.path) }
                            }
                        }
                        Key::Delete => {
                            if let Some(r) = row.filter(|r| r.depth > 0) {
                                delete(ide, &r.path);
                            }
                        }
                        Key::F2 | Key::F6 => {
                            if let Some(r) = row.filter(|r| r.depth > 0) {
                                rename(ide, &r.path);
                            }
                        }
                        Key::Escape => ide.focus_editor = true,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

fn toggle(ide: &mut Ide, path: &Path) {
    if ide.expanded.iter().any(|p| p == path) {
        ide.expanded.retain(|p| p != path);
    } else {
        ide.expanded.push(path.into());
    }
}

fn rename(ide: &mut Ide, path: &Path) {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let path = path.to_path_buf();
    ide.dialogs.push(Box::new(Ask::new(
        "Rename",
        "New name",
        &name,
        "Rename",
        move |ide, new| match project::rename(&path, new) {
            Ok(to) => {
                ide.moved(&path, &to);
                ide.reveal = Some(to);
            }
            Err(e) => ide.note(Tone::Error, "It was not renamed", &e),
        },
    )));
}

fn delete(ide: &mut Ide, path: &Path) {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let what = if path.is_dir() { "and everything in it " } else { "" };
    let path = path.to_path_buf();
    ide.dialogs.push(Box::new(Confirm {
        title: format!("Delete {name}?"),
        text: format!(
            "{name} {what}will be removed from the project. You can bring it back from the message that follows."
        ),
        button: "Delete".into(),
        danger: true,
        then: Box::new(move |ide| ide.delete(&path)),
    }));
}

impl ToolWindow for Tree {
    fn id(&self) -> &'static str {
        "project"
    }
    fn title(&self) -> &'static str {
        "Project"
    }
    fn icon(&self) -> &'static str {
        "folder"
    }
    fn side(&self) -> Side {
        Side::Left
    }
    fn keys(&self) -> &'static str {
        "Alt+1"
    }

    fn header(&mut self, ui: &mut Ui, ide: &mut Ide) {
        if icon_button(ui, "collapse", "Collapse all", false).clicked()
            && let Some(p) = &ide.project
        {
            ide.expanded = vec![p.root.clone()];
        }
        if icon_button(ui, "target", "Show the open file", false).clicked() {
            ide.reveal = ide.active_path();
        }
        if icon_button(ui, "add", "New file", false).clicked() {
            let dir = self.selected.clone().map(|p| {
                if p.is_dir() {
                    p
                } else {
                    p.parent().unwrap_or(&p).to_path_buf()
                }
            });
            dialogs::new_file(ide, dir, false);
        }
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let Some(proj) = ide.project.clone() else { return };
        let p = theme::p();
        if self.version != ide.tree_version {
            self.version = ide.tree_version;
            self.read.clear();
        }
        self.states = ide
            .git
            .iter()
            .flat_map(|g| g.changes.iter().map(|c| (c.path.clone(), c.kind)))
            .collect();
        if let Some(path) = ide.reveal.take() {
            for a in path.ancestors().skip(1).take_while(|a| a.starts_with(&proj.root)) {
                if !ide.expanded.iter().any(|e| e == a) {
                    ide.expanded.push(a.to_path_buf());
                }
            }
            self.selected = Some(path);
            self.scroll_to = true;
        }
        let mut rows = vec![Row {
            path: proj.root.clone(),
            name: proj.name.clone(),
            dir: true,
            depth: 0,
        }];
        if ide.expanded.contains(&proj.root) {
            self.rows(&proj.root, 1, ide, &mut rows);
        }
        let area = ui.available_rect_before_wrap();
        let id = Id::unique("project tree");
        let ground = ui.interact(area, id, Sense::click());
        if ide.layout.focus == "project" || ground.clicked() {
            ground.request_focus();
        }
        let focused = ui.memory(|m| m.has_focus(id));
        if focused {
            let all = egui::EventFilter {
                vertical_arrows: true,
                horizontal_arrows: true,
                escape: true,
                ..Default::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, all));
            self.keys(ui, ide, &rows);
        }
        let row = crate::widgets::whole(ui, ROW);
        ScrollArea::vertical().auto_shrink(false).show_viewport(ui, |ui, view| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_height(rows.len() as f32 * row + 40.0);
            let top = ui.min_rect().top();
            let left = ui.min_rect().left();
            let width = ui.available_width();
            if std::mem::take(&mut self.scroll_to)
                && let Some(i) = rows.iter().position(|r| Some(&r.path) == self.selected.as_ref())
            {
                let y = top + i as f32 * row;
                ui.scroll_to_rect(Rect::from_min_size(pos2(left, y), vec2(width, row)), None);
            }
            let first = (view.top() / row).max(0.0) as usize;
            let last = ((view.bottom() / row) as usize + 1).min(rows.len());
            for (i, r) in rows.iter().enumerate().take(last).skip(first) {
                let rect = Rect::from_min_size(pos2(left, top + i as f32 * row), vec2(width, row));
                let resp = ui.interact(rect, id.with(&r.path), Sense::click());
                let on = self.selected.as_ref() == Some(&r.path);
                let inner = rect.shrink2(vec2(7.0, 0.0));
                if on {
                    ui.painter()
                        .rect_filled(inner, 5.0, if focused { p.selected } else { p.selected_idle });
                } else if resp.hovered() || resp.context_menu_opened() {
                    ui.painter().rect_filled(inner, 5.0, p.hover);
                }
                let mut x = rect.left() + 21.0 + r.depth as f32 * 18.5;
                let y = rect.center().y;
                let generated = r.dir && ide.registry.is_generated(&r.name);
                if r.dir {
                    let open = ide.expanded.contains(&r.path);
                    icons::mono(
                        ui.painter(),
                        if open { "chevron-down" } else { "chevron-right" },
                        pos2(x, y),
                        13.0,
                        p.dim,
                    );
                }
                x += 19.0;
                if r.dir {
                    icons::mono(
                        ui.painter(),
                        if generated { "archive" } else { "folder" },
                        pos2(x, y),
                        16.0,
                        if generated { p.faint } else { p.dim },
                    );
                } else {
                    file_icon(ui.painter(), ide, Some(&r.path), pos2(x, y));
                }
                x += 13.0;
                let color = if generated {
                    p.dim
                } else {
                    ide.file_color(&r.path, &self.states)
                };
                let font = if r.depth == 0 {
                    theme::semibold(13.5)
                } else {
                    theme::ui(13.5)
                };
                let t = text(
                    ui.painter(),
                    pos2(x, y),
                    Align2::LEFT_CENTER,
                    &r.name,
                    font,
                    color,
                    rect.right() - x - 12.0,
                );
                if r.depth == 0 {
                    text(
                        ui.painter(),
                        pos2(t.right() + 12.0, y),
                        Align2::LEFT_CENTER,
                        &ide.env.short(&r.path),
                        theme::ui(13.0),
                        p.dim,
                        rect.right() - t.right() - 24.0,
                    );
                }
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, on, &r.name));
                if resp.clicked() || resp.secondary_clicked() {
                    self.selected = Some(r.path.clone());
                    ui.memory_mut(|m| m.request_focus(id));
                }
                let arrow = resp
                    .interact_pointer_pos()
                    .is_some_and(|q| r.dir && q.x < rect.left() + 30.0 + r.depth as f32 * 18.5);
                if resp.double_clicked() || (resp.clicked() && arrow) {
                    if r.dir {
                        toggle(ide, &r.path);
                    } else {
                        ide.open(&r.path);
                    }
                }
                resp.context_menu(|ui| self.menu(ui, ide, &r.path, r.dir, r.depth == 0));
            }
        });
    }
}
