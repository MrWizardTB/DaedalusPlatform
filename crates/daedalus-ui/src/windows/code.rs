//! Structure, bookmarks, problems and found places.

use std::path::{Path, PathBuf};

use daedalus_platform::lsp::Severity;
use egui::{Align2, ScrollArea, Ui, pos2, vec2};

use crate::code;
use crate::dialogs::hit_text;
use crate::ext::{Side, ToolWindow};
use crate::ide::{Content, Ide};
use crate::shell::file_icon;
use crate::widgets::{empty, icon_button, row, text};
use crate::{icons, theme};

/// What the open file consists of.
pub struct Structure;

impl ToolWindow for Structure {
    fn id(&self) -> &'static str {
        "structure"
    }
    fn title(&self) -> &'static str {
        "Structure"
    }
    fn icon(&self) -> &'static str {
        "structure"
    }
    fn side(&self) -> Side {
        Side::Left
    }
    fn keys(&self) -> &'static str {
        "Alt+7"
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        let Some(e) = ide.editor() else {
            empty(ui, "No file is open", "");
            return;
        };
        if e.outline.is_empty() {
            empty(ui, "Nothing to list in this file", "");
            return;
        }
        let head = e.carets.primary().head;
        // The innermost thing around the caret.
        let here = e.outline.iter().rposition(|i| i.range.contains(&head));
        let mut to = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, 25.0, e.outline.len(), |ui, range| {
                for (i, item) in e.outline.iter().enumerate().take(range.end).skip(range.start) {
                    let (r, resp) = row(ui, 25.0, here == Some(i), &item.name);
                    let x = r.left() + 22.0 + item.depth as f32 * 16.0;
                    icons::color(ui.painter(), item.kind.icon(), pos2(x, r.center().y), 16.0, p.dim);
                    text(
                        ui.painter(),
                        pos2(x + 14.0, r.center().y),
                        Align2::LEFT_CENTER,
                        &item.name,
                        theme::ui(13.0),
                        p.text,
                        r.right() - x - 26.0,
                    );
                    if resp.clicked() {
                        to = Some(item.at);
                    }
                }
            });
        if let Some(at) = to {
            ide.push_place();
            if let Some(e) = ide.editor_mut() {
                e.go_to(at);
            }
            ide.focus_editor = true;
        }
    }
}

pub struct Bookmarks;

impl ToolWindow for Bookmarks {
    fn id(&self) -> &'static str {
        "bookmarks"
    }
    fn title(&self) -> &'static str {
        "Bookmarks"
    }
    fn icon(&self) -> &'static str {
        "bookmark"
    }
    fn side(&self) -> Side {
        Side::Left
    }
    fn keys(&self) -> &'static str {
        "Alt+2"
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        if ide.bookmarks.is_empty() {
            let keys = ide.keys_of("bookmark");
            empty(ui, "No bookmarks", &format!("{keys} marks the line of the caret."));
            return;
        }
        let p = theme::p();
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (i, (path, line)) in ide.bookmarks.clone().into_iter().enumerate() {
                let name = format!(
                    "{}:{}",
                    path.file_name().unwrap_or_default().to_string_lossy(),
                    line + 1
                );
                let (r, resp) = row(ui, 27.0, false, &name);
                icons::mono(
                    ui.painter(),
                    "bookmark",
                    pos2(r.left() + 22.0, r.center().y),
                    15.0,
                    p.link,
                );
                let t = text(
                    ui.painter(),
                    pos2(r.left() + 36.0, r.center().y),
                    Align2::LEFT_CENTER,
                    &name,
                    theme::ui(13.0),
                    p.text,
                    r.width() - 80.0,
                );
                let code = ide
                    .editor_of(&path)
                    .map(|e| e.buffer.line_text(line).trim().to_string())
                    .unwrap_or_default();
                text(
                    ui.painter(),
                    pos2(t.right() + 10.0, r.center().y),
                    Align2::LEFT_CENTER,
                    &code,
                    theme::mono(12.0),
                    p.dim,
                    r.right() - t.right() - 50.0,
                );
                let b = egui::Rect::from_center_size(pos2(r.right() - 22.0, r.center().y), vec2(20.0, 20.0));
                let x = ui
                    .interact(b, resp.id.with("remove"), egui::Sense::click())
                    .on_hover_text("Remove");
                if x.hovered() || resp.hovered() {
                    icons::mono(ui.painter(), "close", b.center(), 12.0, p.dim);
                }
                if x.clicked() {
                    ide.bookmarks.remove(i);
                    break;
                }
                if resp.clicked() {
                    ide.open_at(&path, line, 0);
                }
            }
        });
    }
}

/// Severity, message, who says it, line and column.
type Line = (Severity, String, String, usize, usize);

/// What the language servers say about the open files.
pub struct Problems;

impl ToolWindow for Problems {
    fn id(&self) -> &'static str {
        "problems"
    }
    fn title(&self) -> &'static str {
        "Problems"
    }
    fn icon(&self) -> &'static str {
        "warning"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn keys(&self) -> &'static str {
        "Alt+6"
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 0.0, p.editor);
        let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
        let mut list: Vec<(PathBuf, usize, Vec<Line>)> = Vec::new();
        for (i, t) in ide.tabs.iter().enumerate() {
            let Content::Editor(e) = &t.content else { continue };
            let mut found: Vec<_> = e
                .all_problems()
                .filter(|d| d.severity != Severity::Hint)
                .map(|d| {
                    let (l, c) = e.buffer.line_col(d.range.start.at(&e.buffer));
                    (
                        d.severity,
                        d.message.lines().next().unwrap_or_default().to_string(),
                        format!("{} {}", d.source, d.code).trim().to_string(),
                        l,
                        c,
                    )
                })
                .collect();
            found.sort_by_key(|f| (f.0, f.3));
            if !found.is_empty() {
                list.push((e.path.clone(), usize::from(i != ide.active), found));
            }
        }
        // The file one works on comes first.
        list.sort_by_key(|l| l.1);
        if list.is_empty() {
            let hint = if ide.trusted {
                "The open files are checked while you type."
            } else {
                "In safe mode files are not checked."
            };
            empty(ui, "No problems found", hint);
            return;
        }
        let mut open = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(4.0);
            for (path, _, found) in &list {
                head(ui, ide, path, &root, found.len());
                for (sev, message, source, l, c) in found {
                    let (r, resp) = row(ui, 26.0, false, message);
                    let icon = match sev {
                        Severity::Error => "error",
                        Severity::Warning => "warning",
                        _ => "info",
                    };
                    icons::color(
                        ui.painter(),
                        icon,
                        pos2(r.left() + 40.0, r.center().y),
                        15.0,
                        code::color(*sev),
                    );
                    let t = text(
                        ui.painter(),
                        pos2(r.left() + 54.0, r.center().y),
                        Align2::LEFT_CENTER,
                        message,
                        theme::ui(13.0),
                        p.text,
                        r.width() - 240.0,
                    );
                    let t = text(
                        ui.painter(),
                        pos2(t.right() + 10.0, r.center().y),
                        Align2::LEFT_CENTER,
                        &format!(":{}", l + 1),
                        theme::ui(12.0),
                        p.dim,
                        60.0,
                    );
                    text(
                        ui.painter(),
                        pos2(t.right() + 10.0, r.center().y),
                        Align2::LEFT_CENTER,
                        source,
                        theme::ui(12.0),
                        p.faint,
                        160.0,
                    );
                    if resp.clicked() {
                        open = Some((path.clone(), *l, *c));
                    }
                }
            }
        });
        if let Some((p, l, c)) = open {
            ide.open_at(&p, l, c);
        }
    }
}

pub fn head(ui: &mut Ui, ide: &Ide, path: &Path, root: &Path, n: usize) -> bool {
    let p = theme::p();
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (r, resp) = row(ui, 27.0, false, &name);
    file_icon(ui.painter(), ide, Some(path), pos2(r.left() + 22.0, r.center().y));
    let t = text(
        ui.painter(),
        pos2(r.left() + 36.0, r.center().y),
        Align2::LEFT_CENTER,
        &name,
        theme::medium(13.0),
        p.text,
        r.width() * 0.5,
    );
    let dir = path
        .parent()
        .and_then(|d| d.strip_prefix(root).ok())
        .unwrap_or(Path::new(""))
        .to_string_lossy();
    let sub = format!("{n}  {dir}");
    text(
        ui.painter(),
        pos2(t.right() + 10.0, r.center().y),
        Align2::LEFT_CENTER,
        &sub,
        theme::ui(12.0),
        p.dim,
        r.right() - t.right() - 20.0,
    );
    resp.clicked()
}

/// Usages and text searches.
pub struct Find;

impl ToolWindow for Find {
    fn id(&self) -> &'static str {
        "find"
    }
    fn title(&self) -> &'static str {
        "Find"
    }
    fn icon(&self) -> &'static str {
        "search"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn keys(&self) -> &'static str {
        "Alt+3"
    }
    fn available(&self, ide: &Ide) -> bool {
        !ide.found.title.is_empty()
    }

    fn header(&mut self, ui: &mut Ui, ide: &mut Ide) {
        if icon_button(ui, "delete", "Clear", false).clicked() {
            ide.found = Default::default();
            ide.toggle_window("find");
        }
    }

    fn tabs(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let n = ide.found.hits.len();
        let s = if ide.found.busy {
            "searching…".into()
        } else {
            format!("{n} place{}", if n == 1 { "" } else { "s" })
        };
        ui.label(egui::RichText::new(format!("{}  {s}", ide.found.title)).color(theme::p().dim));
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        ui.painter().rect_filled(ui.available_rect_before_wrap(), 0.0, p.editor);
        if ide.found.hits.is_empty() {
            empty(
                ui,
                if ide.found.busy {
                    "Searching…"
                } else {
                    "Nothing found"
                },
                "",
            );
            return;
        }
        let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
        let hits = std::mem::take(&mut ide.found.hits);
        // A line for each file, then its places.
        let mut lines: Vec<(usize, Option<usize>)> = Vec::new();
        let mut from = 0;
        while from < hits.len() {
            let n = hits[from..].iter().take_while(|h| h.path == hits[from].path).count();
            lines.push((from, Some(n)));
            lines.extend((from..from + n).map(|i| (i, None)));
            from += n;
        }
        let mut open = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, 27.0, lines.len(), |ui, range| {
                for (i, count) in &lines[range] {
                    let h = &hits[*i];
                    if let Some(n) = count {
                        head(ui, ide, &h.path, &root, *n);
                        continue;
                    }
                    let (r, resp) = row(ui, 27.0, false, &h.text);
                    ui.painter().text(
                        pos2(r.left() + 72.0, r.center().y),
                        Align2::RIGHT_CENTER,
                        (h.line + 1).to_string(),
                        theme::mono(12.0),
                        p.line_number,
                    );
                    hit_text(ui, h, pos2(r.left() + 84.0, r.center().y), r.width() - 100.0);
                    if resp.clicked() {
                        open = Some((h.path.clone(), h.line, h.start));
                    }
                }
            });
        ide.found.hits = hits;
        if let Some((p, l, c)) = open {
            ide.open_at(&p, l, c);
        }
    }
}
