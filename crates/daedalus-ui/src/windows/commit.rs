//! What changed since the last commit, and the commits before.

use std::collections::HashSet;
use std::path::PathBuf;

use daedalus_platform::git::{self, FileChange, Kind, RepoState};
use egui::{Align2, Id, Rect, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2};

use crate::dialogs::Confirm;
use crate::ext::{Side, ToolWindow};
use crate::ide::{Ide, Tone};
use crate::shell::file_icon;
use crate::theme;
use crate::widgets::{Look, area, button, check, check_box, empty, icon_button, menu_item, row, text};

fn color(k: Kind) -> egui::Color32 {
    let p = theme::p();
    match k {
        Kind::Modified | Kind::Renamed => p.blue,
        Kind::Added => p.green,
        Kind::Deleted => p.dim,
        Kind::Untracked | Kind::Conflict => p.red,
    }
}

fn dir_of(path: &std::path::Path, root: &std::path::Path) -> String {
    path.parent()
        .and_then(|d| d.strip_prefix(root).ok())
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[derive(Default)]
pub struct Commit {
    /// Files that stay out of the commit.
    out: HashSet<PathBuf>,
    selected: Option<PathBuf>,
    amend: bool,
    busy: bool,
}

impl Commit {
    fn show_change(ide: &mut Ide, c: &FileChange) {
        let old = git::head_text(&c.path).unwrap_or_default();
        let new = match ide.editor_of(&c.path) {
            Some(e) => e.buffer.rope().to_string(),
            None => daedalus_platform::project::read_text(&c.path).unwrap_or_default(),
        };
        let name = c.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        ide.show_diff(
            &format!("{name} (changes)"),
            &c.path,
            &old,
            &new,
            "Last commit",
            "Your version",
        );
    }

    fn undo(ide: &mut Ide, g: &RepoState, c: &FileChange) {
        let (root, path, new) = (
            g.root.clone(),
            c.path.clone(),
            matches!(c.kind, Kind::Untracked | Kind::Added),
        );
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let text = if new {
            format!("{name} is new. It will be deleted; you can bring it back from the message that follows.")
        } else {
            format!("Your changes in {name} since the last commit will be lost.")
        };
        ide.dialogs.push(Box::new(Confirm {
            title: format!("Undo the changes in {name}?"),
            text,
            button: "Undo Changes".into(),
            danger: true,
            then: Box::new(move |ide| {
                let rel = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().into_owned();
                if new {
                    ide.git_run(&["rm", "--cached", "--quiet", "--ignore-unmatch", "--", &rel], "");
                    ide.delete(&path);
                } else {
                    if let Some(i) = ide.tabs.iter().position(|t| t.path.as_ref() == Some(&path)) {
                        ide.save_now(i);
                    }
                    ide.git_run(&["checkout", "HEAD", "--", &rel], "");
                }
            }),
        }));
    }

    fn commit(&mut self, ide: &mut Ide, g: &RepoState, push: bool) {
        ide.save_all();
        let files: Vec<PathBuf> = g
            .changes
            .iter()
            .map(|c| c.path.clone())
            .filter(|p| !self.out.contains(p))
            .collect();
        let (env, g, message, amend) = (
            ide.env.clone(),
            g.clone(),
            ide.commit_message.trim().to_string(),
            self.amend,
        );
        self.busy = true;
        self.amend = false;
        ide.jobs.run(
            move || git::commit(&env, &g, &files, &message, amend),
            move |ide, r| {
                match r {
                    Ok(_) => {
                        let first = ide.commit_message.lines().next().unwrap_or_default().to_string();
                        ide.commit_message.clear();
                        ide.note(Tone::Good, "Committed", &first);
                        if push {
                            ide.run_action("push");
                        }
                    }
                    Err(e) => ide.note(Tone::Error, "Nothing was committed", &explain_commit_error(&e)),
                }
                ide.committed = true;
                ide.reload_changed();
                ide.files_changed();
            },
        );
    }
}

impl ToolWindow for Commit {
    fn id(&self) -> &'static str {
        "commit"
    }
    fn title(&self) -> &'static str {
        "Commit"
    }
    fn icon(&self) -> &'static str {
        "commit"
    }
    fn side(&self) -> Side {
        Side::Left
    }
    fn keys(&self) -> &'static str {
        "Alt+0"
    }

    fn header(&mut self, _ui: &mut Ui, _ide: &mut Ide) {}

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        if std::mem::take(&mut ide.committed) {
            self.busy = false;
        }
        let Some(g) = ide.git.clone() else {
            empty(
                ui,
                "This project has no Git repository",
                "Git keeps every version of your files.",
            );
            ui.add_space(130.0);
            ui.vertical_centered(|ui| {
                if button(ui, "Create Git Repository", Look::Main).clicked() {
                    ide.run_action("git-init");
                }
            });
            return;
        };
        let all = ui.available_rect_before_wrap();
        let foot_height = 172.0_f32.min(all.height() * 0.6);
        let foot = Rect::from_min_max(pos2(all.left(), all.bottom() - foot_height), all.max);
        let list = Rect::from_min_max(all.min, pos2(all.right(), foot.top()));
        self.out.retain(|o| g.changes.iter().any(|c| c.path == *o));
        // As in WebStorm: the actions on the changes in a row of their own over the list.
        let tools = Rect::from_min_size(list.min, vec2(list.width(), 32.0));
        let list = Rect::from_min_max(pos2(list.left(), tools.bottom()), list.max);
        let chosen = self
            .selected
            .as_ref()
            .and_then(|s| g.changes.iter().find(|c| &c.path == s))
            .cloned();
        area(ui, "tools", tools, |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, "refresh", "Refresh", false).clicked() {
                    ide.refresh_git();
                }
                let some = chosen.is_some();
                let can_undo = chosen.as_ref().is_some_and(|c| c.kind != Kind::Conflict);
                ui.add_enabled_ui(can_undo, |ui| {
                    if icon_button(ui, "undo", "Undo the Changes…", false).clicked()
                        && let Some(c) = &chosen
                    {
                        Self::undo(ide, &g, c);
                    }
                });
                ui.add_enabled_ui(some, |ui| {
                    if icon_button(ui, "diff", "Show Changes", false).clicked()
                        && let Some(c) = &chosen
                    {
                        Self::show_change(ide, c);
                    }
                });
            });
        });
        area(ui, "changes", list, |ui| {
            if let Some(b) = g.busy {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("A {b} is not finished. Solve the red files, then commit."))
                                .color(p.yellow),
                        )
                        .wrap(),
                    );
                });
            }
            if g.changes.is_empty() {
                empty(ui, "No changes", "Files you change are listed here.");
                return;
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            let (r, resp) = row(ui, 28.0, false, "Changes");
            let every = self.out.is_empty();
            check_box(
                ui.painter(),
                Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(16.0, 16.0)),
                every,
            );
            let n = g.changes.len();
            let t = ui.painter().text(
                pos2(r.left() + 40.0, r.center().y),
                Align2::LEFT_CENTER,
                "Changes",
                theme::semibold(13.0),
                p.text,
            );
            ui.painter().text(
                t.right_center() + vec2(8.0, 0.0),
                Align2::LEFT_CENTER,
                format!("{n} file{}", if n == 1 { "" } else { "s" }),
                theme::ui(12.0),
                p.dim,
            );
            if resp.clicked() {
                self.out = if every {
                    g.changes.iter().map(|c| c.path.clone()).collect()
                } else {
                    HashSet::new()
                };
            }
            ScrollArea::vertical()
                .auto_shrink(false)
                .show_rows(ui, 26.0, n, |ui, range| {
                    for c in &g.changes[range] {
                        let name = c.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        let on = self.selected.as_ref() == Some(&c.path);
                        let (r, resp) = row(ui, 26.0, on, &name);
                        let b = Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(16.0, 16.0));
                        let tick = ui.interact(b.expand(4.0), resp.id.with("tick"), Sense::click());
                        check_box(ui.painter(), b, !self.out.contains(&c.path));
                        if tick.clicked() && !self.out.remove(&c.path) {
                            self.out.insert(c.path.clone());
                        }
                        file_icon(ui.painter(), ide, Some(&c.path), pos2(r.left() + 46.0, r.center().y));
                        let t = text(
                            ui.painter(),
                            pos2(r.left() + 60.0, r.center().y),
                            Align2::LEFT_CENTER,
                            &name,
                            theme::ui(13.0),
                            color(c.kind),
                            r.width() * 0.7,
                        );
                        if c.kind == Kind::Deleted {
                            ui.painter().hline(t.x_range(), t.center().y, Stroke::new(1.0, p.dim));
                        }
                        text(
                            ui.painter(),
                            pos2(t.right() + 8.0, r.center().y),
                            Align2::LEFT_CENTER,
                            &dir_of(&c.path, &g.root),
                            theme::ui(12.0),
                            p.dim,
                            r.right() - t.right() - 20.0,
                        );
                        if resp.clicked() {
                            self.selected = Some(c.path.clone());
                            Self::show_change(ide, c);
                        }
                        resp.context_menu(|ui| {
                            if menu_item(ui, "diff", "Show Changes", "", true).clicked() {
                                Self::show_change(ide, c);
                                ui.close();
                            }
                            if menu_item(ui, "file", "Open the File", "", c.path.is_file()).clicked() {
                                ide.open(&c.path);
                                ui.close();
                            }
                            if menu_item(ui, "refresh", "Undo the Changes…", "", c.kind != Kind::Conflict).clicked() {
                                Self::undo(ide, &g, c);
                                ui.close();
                            }
                        });
                    }
                });
        });
        ui.painter()
            .hline(foot.x_range(), foot.top() + 0.5, Stroke::new(1.0, p.line));
        area(ui, "message", foot.shrink2(vec2(12.0, 10.0)), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if check(ui, &mut self.amend, "Amend")
                .on_hover_text("Change the last commit")
                .changed()
                && self.amend
                && ide.commit_message.trim().is_empty()
            {
                ide.commit_message = git::log(&g.root, 1)
                    .first()
                    .map(|c| c.message.clone())
                    .unwrap_or_default();
            }
            let id = Id::unique("commit message");
            let h = (ui.available_height() - 38.0).max(30.0);
            // The message is written on the editor's ground, in the code's letters, as in WebStorm.
            egui::Frame::new()
                .fill(p.editor)
                .corner_radius(crate::theme::R_FIELD)
                .inner_margin(8)
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .max_height(h - 18.0)
                        .min_scrolled_height(h - 18.0)
                        .show(ui, |ui| {
                            let r = ui.add_sized(
                                vec2(ui.available_width(), h - 18.0),
                                egui::TextEdit::multiline(&mut ide.commit_message)
                                    .id(id)
                                    .font(theme::mono(13.0))
                                    .hint_text(RichText::new("What did you change, and why?").color(p.faint))
                                    .frame(egui::Frame::NONE),
                            );
                            if ide.layout.focus == "commit" {
                                r.request_focus();
                            }
                        });
                });
            ui.horizontal(|ui| {
                let some = g.changes.iter().any(|c| !self.out.contains(&c.path)) || self.amend;
                let ok = some && !ide.commit_message.trim().is_empty() && !self.busy;
                ui.add_enabled_ui(ok, |ui| {
                    let keys = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
                    if button(ui, if self.amend { "Amend" } else { "Commit" }, Look::Main).clicked() || (keys && ok) {
                        self.commit(ide, &g, false);
                    }
                    if button(ui, "Commit and Push", Look::Plain).clicked() {
                        self.commit(ide, &g, true);
                    }
                });
            });
        });
    }
}

type Changed = Vec<(FileChange, String, String)>;

/// The history of the repository.
#[derive(Default)]
pub struct Log {
    list: Vec<git::Commit>,
    /// The state of the repository the list was read for.
    read: Option<(String, usize, u64)>,
    selected: Option<String>,
    files: Changed,
}

fn when(time: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let ago = (now - time).max(0);
    let n = |v: i64, s: &str| format!("{v} {s}{} ago", if v == 1 { "" } else { "s" });
    match ago {
        0..60 => "just now".into(),
        60..3600 => n(ago / 60, "minute"),
        3600..86400 => n(ago / 3600, "hour"),
        86400..2_592_000 => n(ago / 86400, "day"),
        _ => {
            // Days since 1970 to a date (Howard Hinnant's method).
            let z = time.div_euclid(86400) + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z.rem_euclid(146_097);
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
            format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
        }
    }
}

impl ToolWindow for Log {
    fn id(&self) -> &'static str {
        "log"
    }
    fn title(&self) -> &'static str {
        "Git"
    }
    fn icon(&self) -> &'static str {
        "branch"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn keys(&self) -> &'static str {
        "Alt+9"
    }
    fn available(&self, ide: &Ide) -> bool {
        ide.git.is_some()
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        let Some(g) = ide.git.clone() else { return };
        let key = (g.branch.clone(), g.ahead, ide.tree_version);
        if self.read.as_ref() != Some(&key) {
            self.read = Some(key);
            self.list = git::log(&g.root, 1000);
        }
        let all = ui.available_rect_before_wrap();
        ui.painter().rect_filled(all, 0.0, p.editor);
        if self.list.is_empty() {
            empty(ui, "No commits yet", "");
            return;
        }
        let split = (all.width() * 0.66).round();
        let left = Rect::from_min_max(all.min, pos2(all.left() + split, all.bottom()));
        let right = Rect::from_min_max(pos2(left.right() + 1.0, all.top()), all.max);
        ui.painter()
            .vline(left.right() + 0.5, all.y_range(), Stroke::new(1.0, p.line));
        area(ui, "commits", left, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical()
                .auto_shrink(false)
                .show_rows(ui, 27.0, self.list.len(), |ui, range| {
                    for (i, c) in self.list.iter().enumerate().take(range.end).skip(range.start) {
                        let on = self.selected.as_ref() == Some(&c.id);
                        let (r, resp) = row(ui, 27.0, on, &c.summary);
                        let y = r.center().y;
                        let x = r.left() + 22.0;
                        let line = Stroke::new(2.0, p.accent);
                        if i > 0 {
                            ui.painter().vline(x, r.top()..=y, line);
                        }
                        if !c.parents.is_empty() {
                            ui.painter().vline(x, y..=r.bottom(), line);
                        }
                        ui.painter().circle(
                            pos2(x, y),
                            4.0,
                            if c.parents.len() > 1 { p.editor } else { p.accent },
                            line,
                        );
                        let end = text(
                            ui.painter(),
                            pos2(r.right() - 14.0, y),
                            Align2::RIGHT_CENTER,
                            &when(c.time),
                            theme::ui(12.0),
                            p.dim,
                            130.0,
                        )
                        .left();
                        let who = text(
                            ui.painter(),
                            pos2(r.right() - 130.0, y),
                            Align2::RIGHT_CENTER,
                            &c.author,
                            theme::ui(12.0),
                            p.dim,
                            140.0,
                        )
                        .left();
                        let mut at = x + 16.0;
                        for name in c.refs.iter().take(3) {
                            let g = ui.painter().layout_no_wrap(name.clone(), theme::ui(11.5), p.link);
                            let b = Rect::from_min_size(pos2(at, y - 9.0), vec2(g.size().x + 12.0, 18.0));
                            ui.painter().rect_filled(b, 4.0, p.selected_idle);
                            ui.painter().galley(b.center() - g.size() / 2.0, g, p.link);
                            at = b.right() + 6.0;
                        }
                        text(
                            ui.painter(),
                            pos2(at, y),
                            Align2::LEFT_CENTER,
                            &c.summary,
                            theme::ui(13.0),
                            p.text,
                            who.min(end) - at - 14.0,
                        );
                        if resp.clicked() {
                            self.selected = Some(c.id.clone());
                            self.files = git::commit_files(&g.root, &c.id);
                        }
                        resp.context_menu(|ui| {
                            if menu_item(ui, "copy", "Copy the Number", "", true).clicked() {
                                ui.copy_text(c.id.clone());
                                ui.close();
                            }
                        });
                    }
                });
        });
        area(ui, "commit", right, |ui| {
            let Some(c) = self.list.iter().find(|c| Some(&c.id) == self.selected.as_ref()) else {
                empty(ui, "Choose a commit to see what it changed", "");
                return;
            };
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(&c.message).wrap().selectable(true));
                        ui.label(RichText::new(format!("{}  {}  {}", &c.id[..8], c.author, when(c.time))).color(p.dim));
                    });
                ui.spacing_mut().item_spacing.y = 0.0;
                for (f, old, new) in &self.files {
                    let name = f.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let (r, resp) = row(ui, 26.0, false, &name);
                    file_icon(ui.painter(), ide, Some(&f.path), pos2(r.left() + 22.0, r.center().y));
                    let t = text(
                        ui.painter(),
                        pos2(r.left() + 36.0, r.center().y),
                        Align2::LEFT_CENTER,
                        &name,
                        theme::ui(13.0),
                        color(f.kind),
                        r.width() * 0.7,
                    );
                    text(
                        ui.painter(),
                        pos2(t.right() + 8.0, r.center().y),
                        Align2::LEFT_CENTER,
                        &dir_of(&f.path, &g.root),
                        theme::ui(12.0),
                        p.dim,
                        r.right() - t.right() - 20.0,
                    );
                    if resp.clicked() {
                        let short = &c.id[..8];
                        ide.show_diff(&format!("{name} ({short})"), &f.path, old, new, "Before", short);
                    }
                }
            });
        });
    }
}

/// Git's own words, and for the error everybody meets first, what to do about it.
fn explain_commit_error(e: &str) -> String {
    if e.contains("Author identity unknown") || e.contains("Please tell me who you are") {
        return "Git does not know your name yet. In the Terminal (Alt+F12), run\n\
                git config --global user.name \"Your Name\"\n\
                git config --global user.email \"you@example.com\"\n\
                and commit again."
            .to_string();
    }
    e.to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn old_commits_show_their_date() {
        assert_eq!(super::when(951_782_400), "2000-02-29");
        assert_eq!(super::when(0), "1970-01-01");
    }

    #[test]
    fn a_missing_name_says_what_to_do() {
        let said = super::explain_commit_error("Author identity unknown\n\n*** Please tell me who you are.");
        assert!(said.contains("git config --global user.name"));
        assert_eq!(super::explain_commit_error("other"), "other");
    }
}
