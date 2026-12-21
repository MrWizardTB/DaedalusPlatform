//! Notes to do something later, from the whole project.

use std::path::PathBuf;
use std::sync::Arc;

use daedalus_platform::search::{self, Hit};
use daedalus_platform::text::search::Options;
use egui::{Align2, ScrollArea, Ui, pos2};

use super::code::head;
use crate::dialogs::hit_text;
use crate::ext::{Side, ToolWindow};
use crate::ide::Ide;
use crate::theme;
use crate::widgets::{empty, icon_button, row};

const WORDS: [&str; 4] = ["TODO", "FIXME", "HACK", "XXX"];

#[derive(Default)]
pub struct Todo {
    hits: Vec<Hit>,
    /// The state of the project it was read for.
    read: Option<u64>,
}

/// The search runs on its own thread, and its result waits here.
type Ready = Arc<std::sync::Mutex<Option<Vec<Hit>>>>;

fn find(files: &[PathBuf]) -> Vec<Hit> {
    let o = Options {
        case: true,
        words: true,
    };
    let mut all: Vec<Hit> = WORDS
        .iter()
        .flat_map(|w| search::in_files(files, w, o, &Arc::default()))
        .collect();
    all.sort_by(|a, b| (&a.path, a.line, a.start).cmp(&(&b.path, b.line, b.start)));
    all.dedup_by(|b, a| a.path == b.path && a.line == b.line);
    all
}

impl ToolWindow for Todo {
    fn id(&self) -> &'static str {
        "todo"
    }
    fn title(&self) -> &'static str {
        "TODO"
    }
    fn icon(&self) -> &'static str {
        "check"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }

    fn header(&mut self, ui: &mut Ui, _: &mut Ide) {
        if icon_button(ui, "refresh", "Look again", false).clicked() {
            self.read = None;
        }
    }

    fn tabs(&mut self, ui: &mut Ui, _: &mut Ide) {
        let n = self.hits.len();
        let s = format!("{n} note{}", if n == 1 { "" } else { "s" });
        ui.label(egui::RichText::new(s).color(theme::p().dim));
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        ui.painter().rect_filled(ui.available_rect_before_wrap(), 0.0, p.editor);
        let id = egui::Id::unique("todo result");
        let ready: Ready = ui.data_mut(|d| d.get_temp_mut_or_default::<Ready>(id).clone());
        if let Some(hits) = ready.lock().ok().and_then(|mut r| r.take()) {
            self.hits = hits;
        }
        let state = ide.tree_version ^ (ide.files.len() as u64) << 32;
        if self.read != Some(state) {
            self.read = Some(state);
            let files = ide.files.clone();
            ide.jobs.run(
                move || find(&files),
                move |_, hits| {
                    if let Ok(mut r) = ready.lock() {
                        *r = Some(hits);
                    }
                },
            );
        }
        if self.hits.is_empty() {
            empty(
                ui,
                "Nothing is left to do",
                "Lines with TODO, FIXME, HACK or XXX are listed here.",
            );
            return;
        }
        let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
        let mut open = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for list in self.hits.chunk_by(|a, b| a.path == b.path).take(2000) {
                head(ui, ide, &list[0].path, &root, list.len());
                for h in list {
                    let (r, resp) = row(ui, 26.0, false, &h.text);
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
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
            }
        });
        if let Some((path, l, c)) = open {
            ide.open_at(&path, l, c);
        }
    }
}

/// The open file as it will look, for the kinds that plugins can show.
pub struct Preview;

impl ToolWindow for Preview {
    fn id(&self) -> &'static str {
        "preview"
    }
    fn title(&self) -> &'static str {
        "Preview"
    }
    fn icon(&self) -> &'static str {
        "image"
    }
    fn side(&self) -> Side {
        Side::Right
    }
    fn available(&self, ide: &Ide) -> bool {
        !ide.previews.is_empty()
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let found = ide.editor().and_then(|e| {
            let id = e.language.as_ref()?.id;
            let f = ide.previews.iter().find(|p| p.languages.contains(&id))?;
            Some((f.ui, e.buffer.rope().to_string(), e.path.clone()))
        });
        let Some((show, text, path)) = found else {
            empty(ui, "Nothing to preview", "Open a file that can be shown here.");
            return;
        };
        ScrollArea::vertical().id_salt(path).auto_shrink(false).show(ui, |ui| {
            egui::Frame::new().inner_margin(16).show(ui, |ui| show(ui, ide, &text));
        });
    }
}
